//! Port of `src/feature/ffmpeg/ffmpeg-decoder.c`.
//!
//! [`Decoder`] opens a container by path or from an in-memory byte buffer, selects the
//! best video stream, decodes frames with `avcodec_send_packet`/`avcodec_receive_frame`
//! and exposes the decoded size, pixel format and a reusable conversion hook.
//!
//! Differences from the C unit, all deliberate:
//! - Audio decoding is not ported, so only the best video stream is opened.
//! - At end of file the decoder is drained (`send_packet(NULL)`) before returning
//!   `false`, so frames that a codec buffers (H.264 with B-frames, for example) are not
//!   lost. The C loop stops at `av_read_frame` EOF.
//! - A packet the decoder cannot accept yet is retained and retried instead of dropped.
//! - In-memory input uses a custom `AVIOContext` over a seekable cursor.
//! - The `mAVStream` callbacks are replaced by returns and [`Decoder::copy_frame`].

use std::ffi::{CStr, CString, c_int, c_void};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{AVCodecContext, AVFormatContext, AVFrame, AVPacket, AVPixelFormat};

use crate::color::ColorFormat;
use crate::error::{Error, Result};
use crate::scale::Scaler;

/// Size of the custom `AVIOContext` buffer used for in-memory input.
const AVIO_BUFFER_SIZE: usize = 4096;

/// Decoded video state, corresponding to `struct FFmpegDecoder`.
pub struct Decoder {
    input: Input,
    state: VideoState,
    stream_index: i32,
    scaler: Option<Scaler>,
    width: u32,
    height: u32,
    pixel_format: AVPixelFormat,
    has_frame: bool,
    packet_pending: bool,
    draining: bool,
    done: bool,
    frames_decoded: u64,
}

// SAFETY: every raw pointer is owned by this decoder and access is exclusive; moving the
// decoder to another thread does not duplicate ownership.
unsafe impl Send for Decoder {}

impl Decoder {
    /// Opens a container from a filesystem path.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let path = path.as_ref().to_str().ok_or(Error::InvalidPath)?;
        let path = CString::new(path).map_err(|_| Error::InvalidPath)?;
        let input = Input::open_path(&path)?;
        Self::from_input(input)
    }

    /// Opens a container from memory.
    ///
    /// The bytes are moved into a seekable cursor, so formats that need to seek during
    /// probing (Matroska and MP4 included) work exactly as they do from a file.
    pub fn open_bytes(bytes: impl Into<Vec<u8>>) -> Result<Self> {
        let input = Input::open_bytes(bytes.into())?;
        Self::from_input(input)
    }

    fn from_input(input: Input) -> Result<Self> {
        // SAFETY: `input` owns a live format context.
        let stream_index = unsafe {
            ffi::av_find_best_stream(
                input.context,
                ffi::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            )
        };
        if stream_index < 0 {
            return Err(Error::NoVideoStream);
        }
        let state = VideoState::open(&input, stream_index)?;
        // SAFETY: `state.video` is a live decoder context.
        let pixel_format = unsafe { (*state.video).pix_fmt };
        Ok(Self {
            input,
            state,
            stream_index,
            scaler: None,
            width: 0,
            height: 0,
            pixel_format,
            has_frame: false,
            packet_pending: false,
            draining: false,
            done: false,
            frames_decoded: 0,
        })
    }

    /// Width of the most recently decoded frame, or `0` before the first frame.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Height of the most recently decoded frame, or `0` before the first frame.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Pixel format of the most recently decoded frame (the decoder's format before the
    /// first frame).
    #[must_use]
    pub fn pixel_format(&self) -> AVPixelFormat {
        self.pixel_format
    }

    /// Name of [`Decoder::pixel_format`].
    #[must_use]
    pub fn pixel_format_name(&self) -> &'static str {
        // SAFETY: av_get_pix_fmt_name returns a pointer to static storage or null.
        let name = unsafe { ffi::av_get_pix_fmt_name(self.pixel_format) };
        if name.is_null() {
            return "none";
        }
        // SAFETY: the name is a NUL-terminated static string.
        unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("none")
    }

    /// Number of frames returned by [`Decoder::read`] so far.
    #[must_use]
    pub fn frames_decoded(&self) -> u64 {
        self.frames_decoded
    }

    /// Raw pointer to the most recently decoded frame, for advanced FFmpeg interop.
    ///
    /// The frame is owned by the decoder and invalidated by the next call to
    /// [`Decoder::read`].
    #[must_use]
    pub fn current_frame(&self) -> Option<*const AVFrame> {
        self.has_frame.then_some(self.state.frame as *const _)
    }

    /// Decodes the next video frame.
    ///
    /// Returns `Ok(true)` when [`Decoder::current_frame`] holds a new frame, and
    /// `Ok(false)` once the input is exhausted (after draining the decoder).
    pub fn read(&mut self) -> Result<bool> {
        if self.done {
            return Ok(false);
        }
        loop {
            // SAFETY: the decoder context and frame are live and owned here.
            let result = unsafe { ffi::avcodec_receive_frame(self.state.video, self.state.frame) };
            if result == 0 {
                // SAFETY: avcodec_receive_frame produced a video frame, whose format
                // is always a valid AVPixelFormat discriminant.
                unsafe {
                    self.width = u32::try_from((*self.state.frame).width).unwrap_or(0);
                    self.height = u32::try_from((*self.state.frame).height).unwrap_or(0);
                    self.pixel_format =
                        std::mem::transmute::<i32, AVPixelFormat>((*self.state.frame).format);
                }
                self.has_frame = true;
                self.frames_decoded += 1;
                return Ok(true);
            }
            if result == ffi::AVERROR_EOF {
                self.done = true;
                return Ok(false);
            }
            if !is_eagain(result) {
                return Err(Error::code("avcodec_receive_frame", result));
            }
            if self.draining {
                // Everything has been received; avoid spinning if a decoder reports
                // EAGAIN after it was sent EOF.
                self.done = true;
                return Ok(false);
            }
            if self.packet_pending {
                // SAFETY: the packet is live and was produced by av_read_frame.
                let result =
                    unsafe { ffi::avcodec_send_packet(self.state.video, self.state.packet) };
                if result == 0 {
                    // SAFETY: the decoder copied/refed what it needed.
                    unsafe { ffi::av_packet_unref(self.state.packet) };
                    self.packet_pending = false;
                    continue;
                }
                if is_eagain(result) {
                    // Loop back to receive; the decoder needs space first.
                    continue;
                }
                return Err(Error::code("avcodec_send_packet", result));
            }
            // SAFETY: the format context and packet are live.
            let result = unsafe { ffi::av_read_frame(self.input.context, self.state.packet) };
            if result >= 0 {
                // SAFETY: a packet was produced.
                if unsafe { (*self.state.packet).stream_index } == self.stream_index {
                    self.packet_pending = true;
                } else {
                    // SAFETY: skip non-video packets.
                    unsafe { ffi::av_packet_unref(self.state.packet) };
                }
                continue;
            }
            if result == ffi::AVERROR_EOF {
                // SAFETY: the decoder is live; a null packet starts draining.
                let result = unsafe { ffi::avcodec_send_packet(self.state.video, ptr::null()) };
                if result < 0 && !is_eagain(result) && result != ffi::AVERROR_EOF {
                    return Err(Error::code("avcodec_send_packet", result));
                }
                self.draining = true;
                continue;
            }
            return Err(Error::code("av_read_frame", result));
        }
    }

    /// Converts the current decoded frame to a packed mGBA colour format.
    ///
    /// This is the replacement for the C decoder's `sws_scale` to `AV_PIX_FMT_BGR32`
    /// plus `postVideoFrame` callback. The scale context is reused until the decoded
    /// size or format changes.
    pub fn copy_frame(
        &mut self,
        format: ColorFormat,
        output: &mut [u8],
        output_stride: usize,
    ) -> Result<()> {
        if !self.has_frame {
            return Err(Error::NoFrame);
        }
        let width = self.width;
        let height = self.height;
        let src_format = self.pixel_format;
        let dst_format = format.pixel_format();
        let matches = self.scaler.as_ref().is_some_and(|scaler| {
            scaler.matches(src_format, width, height, dst_format, width, height)
        });
        if !matches {
            self.scaler = Some(Scaler::new_raw_to_packed(
                src_format, width, height, format, width, height, 0,
            )?);
        }
        let scaler = self.scaler.as_mut().ok_or(Error::NoFrame)?;
        scaler.run_from_frame(self.state.frame, output, output_stride)
    }
}

/// Owning wrapper around `AVFormatContext`, plus the custom `AVIOContext` when the input
/// came from memory.
struct Input {
    context: *mut AVFormatContext,
    _io: Option<CustomIo>,
}

// SAFETY: the pointers are uniquely owned by `Input`.
unsafe impl Send for Input {}

impl Input {
    fn open_path(path: &CString) -> Result<Self> {
        let mut context = ptr::null_mut();
        // SAFETY: `path` is a valid C string; `context` is writable storage.
        let result = unsafe {
            ffi::avformat_open_input(&mut context, path.as_ptr(), ptr::null(), ptr::null_mut())
        };
        if result < 0 {
            return Err(Error::code("avformat_open_input", result));
        }
        // SAFETY: `context` was just opened.
        let result = unsafe { ffi::avformat_find_stream_info(context, ptr::null_mut()) };
        if result < 0 {
            // SAFETY: `context` is live and owned by this function.
            unsafe { ffi::avformat_close_input(&mut context) };
            return Err(Error::code("avformat_find_stream_info", result));
        }
        Ok(Self { context, _io: None })
    }

    fn open_bytes(bytes: Vec<u8>) -> Result<Self> {
        let cursor = Box::into_raw(Box::new(Cursor::new(bytes)));
        // SAFETY: av_malloc returns either null or a 4096-byte allocation.
        let buffer = unsafe { ffi::av_malloc(AVIO_BUFFER_SIZE) }.cast::<u8>();
        if buffer.is_null() {
            // SAFETY: `cursor` came from `Box::into_raw` and has not been shared.
            unsafe { drop(Box::from_raw(cursor)) };
            return Err(Error::NullPointer("AVIO buffer"));
        }
        // SAFETY: the callbacks match FFmpeg's AVIO signatures and `cursor` is passed as
        // the opaque pointer they cast back to `Cursor<Vec<u8>>`.
        let io = unsafe {
            ffi::avio_alloc_context(
                buffer,
                AVIO_BUFFER_SIZE as c_int,
                0,
                cursor.cast::<c_void>(),
                Some(read_packet),
                None,
                Some(seek),
            )
        };
        if io.is_null() {
            // SAFETY: avio_alloc_context failed, so it did not take the buffer.
            unsafe {
                ffi::av_free(buffer.cast::<c_void>());
                drop(Box::from_raw(cursor));
            }
            return Err(Error::NullPointer("AVIOContext"));
        }
        let mut context = unsafe { ffi::avformat_alloc_context() };
        if context.is_null() {
            let mut io = io;
            // SAFETY: `io` is owned here; the cursor is still separate.
            unsafe {
                ffi::avio_context_free(&mut io);
                drop(Box::from_raw(cursor));
            }
            return Err(Error::NullPointer("AVFormatContext"));
        }
        // SAFETY: `context` is freshly allocated and writable.
        unsafe {
            (*context).pb = io;
            (*context).flags |= ffi::AVFMT_FLAG_CUSTOM_IO;
        }
        // SAFETY: the custom IO is installed on the context.
        let result = unsafe {
            ffi::avformat_open_input(&mut context, ptr::null(), ptr::null(), ptr::null_mut())
        };
        if result < 0 {
            // avformat_open_input frees the format context on failure; the AVIO context
            // and its opaque cursor remain ours.
            let mut io = io;
            // SAFETY: `io` is owned here and the cursor is separate.
            unsafe {
                ffi::avio_context_free(&mut io);
                drop(Box::from_raw(cursor));
            }
            return Err(Error::code("avformat_open_input", result));
        }
        // SAFETY: `context` is a live custom-IO format context.
        let result = unsafe { ffi::avformat_find_stream_info(context, ptr::null_mut()) };
        if result < 0 {
            let mut context = context;
            // SAFETY: close the format context first, then the custom IO.
            unsafe {
                ffi::avformat_close_input(&mut context);
                let mut io = io;
                ffi::avio_context_free(&mut io);
                drop(Box::from_raw(cursor));
            }
            return Err(Error::code("avformat_find_stream_info", result));
        }
        Ok(Self {
            context,
            _io: Some(CustomIo {
                context: io,
                opaque: cursor,
            }),
        })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        if !self.context.is_null() {
            // SAFETY: the context is owned by this input and freed exactly once.
            unsafe { ffi::avformat_close_input(&mut self.context) };
        }
        // `self.io` drops afterwards, closing the custom AVIOContext.
    }
}

/// Owning wrapper around the custom `AVIOContext` and its opaque cursor.
struct CustomIo {
    context: *mut ffi::AVIOContext,
    opaque: *mut Cursor<Vec<u8>>,
}

// SAFETY: the pointers are uniquely owned by `CustomIo`.
unsafe impl Send for CustomIo {}

impl Drop for CustomIo {
    fn drop(&mut self) {
        if !self.context.is_null() {
            // SAFETY: the AVIO context is owned by this wrapper.
            unsafe { ffi::avio_context_free(&mut self.context) };
        }
        if !self.opaque.is_null() {
            // SAFETY: the cursor was created with `Box::into_raw` for the AVIO opaque
            // pointer and is dropped exactly once, after the AVIO context that used it.
            unsafe { drop(Box::from_raw(self.opaque)) };
        }
    }
}

/// Owning decoder context, frame and packet.
struct VideoState {
    video: *mut AVCodecContext,
    frame: *mut AVFrame,
    packet: *mut AVPacket,
}

// SAFETY: the pointers are uniquely owned by `VideoState`.
unsafe impl Send for VideoState {}

impl VideoState {
    fn open(input: &Input, stream_index: i32) -> Result<Self> {
        // SAFETY: `stream_index` came from av_find_best_stream on this context.
        let stream = unsafe { *(*input.context).streams.add(stream_index as usize) };
        if stream.is_null() {
            return Err(Error::NoVideoStream);
        }
        // SAFETY: `stream` is a live stream.
        let video = unsafe { ffi::avcodec_alloc_context3(ptr::null()) };
        if video.is_null() {
            return Err(Error::NullPointer("AVCodecContext"));
        }
        // SAFETY: `stream.codecpar` describes this stream; `video` is writable.
        let result = unsafe { ffi::avcodec_parameters_to_context(video, (*stream).codecpar) };
        if result < 0 {
            let mut video = video;
            // SAFETY: `video` is owned here.
            unsafe { ffi::avcodec_free_context(&mut video) };
            return Err(Error::code("avcodec_parameters_to_context", result));
        }
        // SAFETY: `video` holds the stream's codec id.
        let codec = unsafe { ffi::avcodec_find_decoder((*video).codec_id) };
        if codec.is_null() {
            let codec_id = unsafe { (*video).codec_id } as i32;
            let mut video = video;
            // SAFETY: `video` is owned here.
            unsafe { ffi::avcodec_free_context(&mut video) };
            return Err(Error::CodecNotFound(format!(
                "decoder for codec id {codec_id}"
            )));
        }
        // SAFETY: `video` and `codec` are live.
        let result = unsafe { ffi::avcodec_open2(video, codec, ptr::null_mut()) };
        if result < 0 {
            let mut video = video;
            // SAFETY: `video` is owned here.
            unsafe { ffi::avcodec_free_context(&mut video) };
            return Err(Error::code("avcodec_open2", result));
        }
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            let mut video = video;
            // SAFETY: `video` is owned here.
            unsafe { ffi::avcodec_free_context(&mut video) };
            return Err(Error::NullPointer("AVFrame"));
        }
        let packet = unsafe { ffi::av_packet_alloc() };
        if packet.is_null() {
            let mut video = video;
            let mut frame = frame;
            // SAFETY: both pointers are owned here.
            unsafe {
                ffi::av_frame_free(&mut frame);
                ffi::avcodec_free_context(&mut video);
            }
            return Err(Error::NullPointer("AVPacket"));
        }
        Ok(Self {
            video,
            frame,
            packet,
        })
    }
}

impl Drop for VideoState {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by this state.
        unsafe {
            if !self.packet.is_null() {
                ffi::av_packet_free(&mut self.packet);
            }
            if !self.frame.is_null() {
                ffi::av_frame_free(&mut self.frame);
            }
            if !self.video.is_null() {
                ffi::avcodec_free_context(&mut self.video);
            }
        }
    }
}

unsafe extern "C" fn read_packet(
    opaque: *mut c_void,
    buffer: *mut u8,
    buffer_size: c_int,
) -> c_int {
    if opaque.is_null() || buffer.is_null() || buffer_size <= 0 {
        return ffi::AVERROR_EOF;
    }
    // SAFETY: `opaque` is the `Cursor<Vec<u8>>` installed by `Input::open_bytes`.
    let cursor = unsafe { &mut *opaque.cast::<Cursor<Vec<u8>>>() };
    // SAFETY: FFmpeg supplies a writable buffer of `buffer_size` bytes.
    let buffer = unsafe { std::slice::from_raw_parts_mut(buffer, buffer_size as usize) };
    match cursor.read(buffer) {
        Ok(0) => ffi::AVERROR_EOF,
        Ok(read) => c_int::try_from(read).unwrap_or(c_int::MAX),
        Err(_) => ffi::AVERROR(libc::EIO),
    }
}

unsafe extern "C" fn seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    if opaque.is_null() {
        return -1;
    }
    // SAFETY: `opaque` is the `Cursor<Vec<u8>>` installed by `Input::open_bytes`.
    let cursor = unsafe { &mut *opaque.cast::<Cursor<Vec<u8>>>() };
    let whence = whence & !ffi::AVSEEK_FORCE;
    if whence & ffi::AVSEEK_SIZE != 0 {
        return i64::try_from(cursor.get_ref().len()).unwrap_or(i64::MAX);
    }
    let position = match whence {
        libc::SEEK_SET => SeekFrom::Start(u64::try_from(offset).unwrap_or(0)),
        libc::SEEK_CUR => SeekFrom::Current(offset),
        libc::SEEK_END => SeekFrom::End(offset),
        _ => return -1,
    };
    match cursor.seek(position) {
        Ok(position) => i64::try_from(position).unwrap_or(i64::MAX),
        Err(_) => -1,
    }
}

fn is_eagain(code: i32) -> bool {
    code == ffi::AVERROR(libc::EAGAIN)
}
