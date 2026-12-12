//! Port of `src/feature/ffmpeg/ffmpeg-decoder.c`.
//!
//! [`Decoder`] opens a container by path or from an in-memory byte buffer, selects the
//! best video and audio stream, decodes both with
//! `avcodec_send_packet`/`avcodec_receive_frame`, and exposes the decoded size, pixel
//! format, audio rate/channel count/sample format and reusable conversion hooks.
//!
//! The C decoder allocates a video and an audio codec context for the first stream of
//! each type; this port selects the best stream of each type and decodes both, keeping
//! decoded frames in per-stream queues so [`Decoder::read`] and [`Decoder::read_audio`]
//! can be called in any order. A single demuxer reads each packet once and hands it to
//! the matching decoder, so audio and video stay interleaved; frames for a stream the
//! caller does not drain stay queued (the C code discarded audio packets instead).
//!
//! Further differences from the C unit, all deliberate:
//! - At end of file each codec is drained (`send_packet(NULL)`) before the stream
//!   reports end, so frames that a codec buffers (H.264 with B-frames, for example) are
//!   not lost. The C loop stops at `av_read_frame` EOF.
//! - A packet the decoder cannot accept yet is retained and retried instead of dropped.
//! - In-memory input uses a custom `AVIOContext` over a seekable cursor.
//! - The `mAVStream` callbacks are replaced by returns and [`Decoder::copy_frame`] /
//!   [`Decoder::copy_audio`]. The C audio path was a no-op (`// TODO`).
//! - Audio is exposed as interleaved `f32` at its native rate and channel count through
//!   a [`Resampler`]; the native sample format remains available from
//!   [`Decoder::audio_sample_format`].

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_int, c_void};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{
    AVCodecContext, AVFormatContext, AVFrame, AVPacket, AVPixelFormat, AVSampleFormat,
};

use crate::color::ColorFormat;
use crate::error::{Error, Result};
use crate::resample::{AudioFormat, Resampler};
use crate::scale::Scaler;

/// Size of the custom `AVIOContext` buffer used for in-memory input.
const AVIO_BUFFER_SIZE: usize = 4096;

/// Decoded media state, corresponding to `struct FFmpegDecoder`.
pub struct Decoder {
    input: Input,
    demux_packet: Packet,
    video: Option<VideoState>,
    audio: Option<AudioState>,
    video_index: i32,
    audio_index: i32,
    video_frames: VecDeque<Frame>,
    audio_frames: VecDeque<Frame>,
    current_video: Option<Frame>,
    current_audio: Option<Frame>,
    scaler: Option<Scaler>,
    audio_resampler: Option<Resampler>,
    width: u32,
    height: u32,
    pixel_format: AVPixelFormat,
    audio_rate: u32,
    audio_channels: u32,
    audio_format: AVSampleFormat,
    demux_eof: bool,
    video_eof: bool,
    audio_eof: bool,
    frames_decoded: u64,
    audio_frames_decoded: u64,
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
        let video_index = unsafe {
            ffi::av_find_best_stream(
                input.context,
                ffi::AVMediaType::AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            )
        };
        // SAFETY: same live format context.
        let audio_index = unsafe {
            ffi::av_find_best_stream(
                input.context,
                ffi::AVMediaType::AVMEDIA_TYPE_AUDIO,
                -1,
                -1,
                ptr::null_mut(),
                0,
            )
        };
        if video_index < 0 && audio_index < 0 {
            return Err(Error::NoStreams);
        }
        let video = if video_index >= 0 {
            Some(VideoState::open(&input, video_index)?)
        } else {
            None
        };
        let audio = if audio_index >= 0 {
            Some(AudioState::open(&input, audio_index)?)
        } else {
            None
        };
        let pixel_format = video
            .as_ref()
            // SAFETY: the video state holds a live decoder context.
            .map_or(AVPixelFormat::AV_PIX_FMT_NONE, |state| unsafe {
                (*state.video).pix_fmt
            });
        let (audio_rate, audio_channels, audio_format) = match &audio {
            // SAFETY: the audio state holds a live decoder context.
            Some(state) => unsafe {
                (
                    u32::try_from((*state.audio).sample_rate).unwrap_or(0),
                    u32::try_from((*state.audio).ch_layout.nb_channels).unwrap_or(0),
                    (*state.audio).sample_fmt,
                )
            },
            None => (0, 0, AVSampleFormat::AV_SAMPLE_FMT_NONE),
        };
        let demux_packet = Packet::new()?;
        Ok(Self {
            input,
            demux_packet,
            video,
            audio,
            video_index,
            audio_index,
            video_frames: VecDeque::new(),
            audio_frames: VecDeque::new(),
            current_video: None,
            current_audio: None,
            scaler: None,
            audio_resampler: None,
            width: 0,
            height: 0,
            pixel_format,
            audio_rate,
            audio_channels,
            audio_format,
            demux_eof: false,
            video_eof: video_index < 0,
            audio_eof: audio_index < 0,
            frames_decoded: 0,
            audio_frames_decoded: 0,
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

    /// Number of video frames returned by [`Decoder::read`] so far.
    #[must_use]
    pub fn frames_decoded(&self) -> u64 {
        self.frames_decoded
    }

    /// Raw pointer to the most recently decoded video frame, for advanced FFmpeg interop.
    ///
    /// The frame is owned by the decoder and invalidated by the next call to
    /// [`Decoder::read`].
    #[must_use]
    pub fn current_frame(&self) -> Option<*const AVFrame> {
        self.current_video.as_ref().map(Frame::as_ptr)
    }

    /// Decodes the next video frame.
    ///
    /// Returns `Ok(true)` when [`Decoder::current_frame`] holds a new frame, and
    /// `Ok(false)` once the video stream is exhausted (after draining the decoder) or
    /// when the input has no video stream.
    pub fn read(&mut self) -> Result<bool> {
        loop {
            if let Some(frame) = self.video_frames.pop_front() {
                self.set_current_video(frame);
                return Ok(true);
            }
            if self.video_eof {
                return Ok(false);
            }
            self.pump()?;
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
        let Some(frame) = self.current_video.as_ref() else {
            return Err(Error::NoFrame);
        };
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
        scaler.run_from_frame(frame.as_ptr(), output, output_stride)
    }

    /// Whether the input has an audio stream this decoder opened.
    #[must_use]
    pub fn has_audio(&self) -> bool {
        self.audio.is_some()
    }

    /// Sample rate of the most recently decoded audio frame, or of the audio codec
    /// before the first frame. `0` when the input has no audio.
    #[must_use]
    pub fn audio_sample_rate(&self) -> u32 {
        self.audio_rate
    }

    /// Channel count of the most recently decoded audio frame, or of the audio codec
    /// before the first frame. `0` when the input has no audio.
    #[must_use]
    pub fn audio_channels(&self) -> u32 {
        self.audio_channels
    }

    /// Native sample format of the most recently decoded audio frame (not the `f32`
    /// format [`Decoder::copy_audio`] produces).
    #[must_use]
    pub fn audio_sample_format(&self) -> AVSampleFormat {
        self.audio_format
    }

    /// Name of [`Decoder::audio_sample_format`].
    #[must_use]
    pub fn audio_sample_format_name(&self) -> &'static str {
        AudioFormat::new(self.audio_rate, self.audio_channels, self.audio_format).format_name()
    }

    /// Number of audio samples per channel in the current audio frame.
    #[must_use]
    pub fn audio_samples(&self) -> usize {
        // SAFETY: a queued frame is a live FFmpeg frame.
        self.current_audio
            .as_ref()
            .map_or(0, |frame| unsafe { (*frame.as_ptr()).nb_samples.max(0) as usize })
    }

    /// Presentation timestamp of the current audio frame.
    #[must_use]
    pub fn audio_pts(&self) -> i64 {
        // SAFETY: a queued frame is a live FFmpeg frame.
        self.current_audio
            .as_ref()
            .map_or(0, |frame| unsafe { (*frame.as_ptr()).pts })
    }

    /// Number of audio frames returned by [`Decoder::read_audio`] so far.
    #[must_use]
    pub fn audio_frames_decoded(&self) -> u64 {
        self.audio_frames_decoded
    }

    /// Raw pointer to the most recently decoded audio frame.
    ///
    /// The frame is owned by the decoder and invalidated by the next call to
    /// [`Decoder::read_audio`].
    #[must_use]
    pub fn current_audio_frame(&self) -> Option<*const AVFrame> {
        self.current_audio.as_ref().map(Frame::as_ptr)
    }

    /// Decodes the next audio frame.
    ///
    /// Returns `Ok(true)` when a new frame is available through
    /// [`Decoder::current_audio_frame`], and `Ok(false)` once the audio stream is
    /// exhausted or when the input has no audio stream. Video frames decoded along the
    /// way are queued for [`Decoder::read`].
    pub fn read_audio(&mut self) -> Result<bool> {
        loop {
            if let Some(frame) = self.audio_frames.pop_front() {
                self.set_current_audio(frame);
                return Ok(true);
            }
            if self.audio_eof {
                return Ok(false);
            }
            self.pump()?;
        }
    }

    /// Converts the current audio frame to interleaved `f32` samples.
    ///
    /// `output` must hold `channels * audio_samples()` values; the result is
    /// `[left, right, left, right, ...]` at the frame's native sample rate and channel
    /// count. Returns the number of samples per channel written. The resampler is reused
    /// while the decoded format stays the same.
    pub fn copy_audio(&mut self, output: &mut [f32]) -> Result<usize> {
        let Some(frame) = self.current_audio.as_ref() else {
            return Err(Error::NoFrame);
        };
        let frame = frame.as_ptr();
        let channels = self.audio_channels as usize;
        let rate = self.audio_rate;
        // SAFETY: a queued frame is a live FFmpeg frame.
        let samples = unsafe { (*frame).nb_samples.max(0) as usize };
        let required = samples.saturating_mul(channels);
        if output.len() < required {
            return Err(Error::BufferTooSmall {
                required,
                actual: output.len(),
            });
        }
        let input = AudioFormat::new(rate, self.audio_channels, self.audio_format);
        let target = AudioFormat::new(rate, self.audio_channels, AVSampleFormat::AV_SAMPLE_FMT_FLT);
        if self
            .audio_resampler
            .as_ref()
            .is_none_or(|resampler| !resampler.matches(input, target))
        {
            self.audio_resampler = Some(Resampler::new(input, target)?);
        }
        let resampler = self.audio_resampler.as_mut().ok_or(Error::NoFrame)?;
        let required_bytes = required.saturating_mul(std::mem::size_of::<f32>());
        // SAFETY: `output` holds at least `required` f32 samples and the frame is live.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(output.as_mut_ptr().cast::<u8>(), required_bytes) };
        // SAFETY: `frame` is the live current audio frame.
        unsafe { resampler.convert_frame_to(frame, bytes, samples) }
    }

    fn set_current_video(&mut self, frame: Frame) {
        let pointer = frame.as_ptr();
        // SAFETY: a queued frame is a live FFmpeg video frame.
        unsafe {
            self.width = u32::try_from((*pointer).width).unwrap_or(0);
            self.height = u32::try_from((*pointer).height).unwrap_or(0);
            self.pixel_format =
                std::mem::transmute::<i32, AVPixelFormat>((*pointer).format);
        }
        self.current_video = Some(frame);
        self.frames_decoded += 1;
    }

    fn set_current_audio(&mut self, frame: Frame) {
        let pointer = frame.as_ptr();
        // SAFETY: a queued frame is a live FFmpeg audio frame.
        unsafe {
            if (*pointer).sample_rate > 0 {
                self.audio_rate = u32::try_from((*pointer).sample_rate).unwrap_or(0);
            }
            if (*pointer).ch_layout.nb_channels > 0 {
                self.audio_channels =
                    u32::try_from((*pointer).ch_layout.nb_channels).unwrap_or(0);
            }
            self.audio_format = std::mem::transmute::<i32, AVSampleFormat>((*pointer).format);
        }
        self.current_audio = Some(frame);
        self.audio_frames_decoded += 1;
    }

    /// Reads and dispatches one packet, or flushes the codecs at end of file.
    fn pump(&mut self) -> Result<()> {
        if self.demux_eof {
            return self.drain();
        }
        if self.video.as_ref().is_some_and(|state| state.pending) {
            return self.resend_video();
        }
        if self.audio.as_ref().is_some_and(|state| state.pending) {
            return self.resend_audio();
        }
        // SAFETY: the format context and scratch packet are live.
        let result = unsafe { ffi::av_read_frame(self.input.context, self.demux_packet.packet) };
        if result < 0 {
            if result == ffi::AVERROR_EOF {
                self.demux_eof = true;
                return Ok(());
            }
            return Err(Error::code("av_read_frame", result));
        }
        // SAFETY: a packet was produced.
        let index = unsafe { (*self.demux_packet.packet).stream_index };
        if index == self.video_index {
            self.dispatch_video()
        } else if index == self.audio_index {
            self.dispatch_audio()
        } else {
            // SAFETY: the packet belongs to a stream this decoder does not use.
            unsafe { ffi::av_packet_unref(self.demux_packet.packet) };
            Ok(())
        }
    }

    fn dispatch_video(&mut self) -> Result<()> {
        let Some(state) = self.video.as_mut() else {
            // SAFETY: the packet is owned here.
            unsafe { ffi::av_packet_unref(self.demux_packet.packet) };
            return Ok(());
        };
        // SAFETY: both packets are live and the scratch packet is full.
        unsafe { ffi::av_packet_move_ref(state.packet.packet, self.demux_packet.packet) };
        self.send_video()
    }

    fn dispatch_audio(&mut self) -> Result<()> {
        let Some(state) = self.audio.as_mut() else {
            // SAFETY: the packet is owned here.
            unsafe { ffi::av_packet_unref(self.demux_packet.packet) };
            return Ok(());
        };
        // SAFETY: both packets are live and the scratch packet is full.
        unsafe { ffi::av_packet_move_ref(state.packet.packet, self.demux_packet.packet) };
        self.send_audio()
    }

    fn send_video(&mut self) -> Result<()> {
        let Some(state) = self.video.as_mut() else {
            return Ok(());
        };
        // SAFETY: the decoder and its packet are live.
        let result = unsafe { ffi::avcodec_send_packet(state.video, state.packet.packet) };
        if result == 0 {
            state.pending = false;
            // SAFETY: the decoder copied what it needed from the packet.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return self.receive_video();
        }
        if is_eagain(result) {
            state.pending = true;
            self.receive_video()?;
            if self.video.as_ref().is_some_and(|state| state.pending) {
                self.resend_video()?;
            }
            return Ok(());
        }
        if result == ffi::AVERROR_EOF {
            self.video_eof = true;
            return Ok(());
        }
        Err(Error::code("avcodec_send_packet", result))
    }

    fn send_audio(&mut self) -> Result<()> {
        let Some(state) = self.audio.as_mut() else {
            return Ok(());
        };
        // SAFETY: the decoder and its packet are live.
        let result = unsafe { ffi::avcodec_send_packet(state.audio, state.packet.packet) };
        if result == 0 {
            state.pending = false;
            // SAFETY: the decoder copied what it needed from the packet.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return self.receive_audio();
        }
        if is_eagain(result) {
            state.pending = true;
            self.receive_audio()?;
            if self.audio.as_ref().is_some_and(|state| state.pending) {
                self.resend_audio()?;
            }
            return Ok(());
        }
        if result == ffi::AVERROR_EOF {
            self.audio_eof = true;
            return Ok(());
        }
        Err(Error::code("avcodec_send_packet", result))
    }

    fn resend_video(&mut self) -> Result<()> {
        let Some(state) = self.video.as_mut() else {
            return Ok(());
        };
        // SAFETY: the decoder and its retained packet are live.
        let result = unsafe { ffi::avcodec_send_packet(state.video, state.packet.packet) };
        if result == 0 {
            state.pending = false;
            // SAFETY: the decoder copied what it needed from the packet.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return self.receive_video();
        }
        if is_eagain(result) {
            // Drop the packet rather than spin; C ignores this failure too.
            state.pending = false;
            // SAFETY: the packet is owned here.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return Ok(());
        }
        if result == ffi::AVERROR_EOF {
            self.video_eof = true;
            return Ok(());
        }
        Err(Error::code("avcodec_send_packet", result))
    }

    fn resend_audio(&mut self) -> Result<()> {
        let Some(state) = self.audio.as_mut() else {
            return Ok(());
        };
        // SAFETY: the decoder and its retained packet are live.
        let result = unsafe { ffi::avcodec_send_packet(state.audio, state.packet.packet) };
        if result == 0 {
            state.pending = false;
            // SAFETY: the decoder copied what it needed from the packet.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return self.receive_audio();
        }
        if is_eagain(result) {
            // Drop the packet rather than spin; C ignores this failure too.
            state.pending = false;
            // SAFETY: the packet is owned here.
            unsafe { ffi::av_packet_unref(state.packet.packet) };
            return Ok(());
        }
        if result == ffi::AVERROR_EOF {
            self.audio_eof = true;
            return Ok(());
        }
        Err(Error::code("avcodec_send_packet", result))
    }

    fn receive_video(&mut self) -> Result<()> {
        let Some(state) = self.video.as_mut() else {
            return Ok(());
        };
        loop {
            // SAFETY: the decoder and its work frame are live.
            let result = unsafe { ffi::avcodec_receive_frame(state.video, state.frame) };
            if result == 0 {
                let frame = Frame::new_ref(state.frame)?;
                // SAFETY: the work frame is owned here.
                unsafe { ffi::av_frame_unref(state.frame) };
                self.video_frames.push_back(frame);
                continue;
            }
            if result == ffi::AVERROR_EOF {
                self.video_eof = true;
                return Ok(());
            }
            if is_eagain(result) {
                return Ok(());
            }
            return Err(Error::code("avcodec_receive_frame", result));
        }
    }

    fn receive_audio(&mut self) -> Result<()> {
        let Some(state) = self.audio.as_mut() else {
            return Ok(());
        };
        loop {
            // SAFETY: the decoder and its work frame are live.
            let result = unsafe { ffi::avcodec_receive_frame(state.audio, state.frame) };
            if result == 0 {
                let frame = Frame::new_ref(state.frame)?;
                // SAFETY: the work frame is owned here.
                unsafe { ffi::av_frame_unref(state.frame) };
                self.audio_frames.push_back(frame);
                continue;
            }
            if result == ffi::AVERROR_EOF {
                self.audio_eof = true;
                return Ok(());
            }
            if is_eagain(result) {
                return Ok(());
            }
            return Err(Error::code("avcodec_receive_frame", result));
        }
    }

    /// Flushes both codecs after `av_read_frame` reports end of file.
    fn drain(&mut self) -> Result<()> {
        if !self.video_eof && self.video.is_some() {
            self.drain_video()?;
        }
        if !self.audio_eof && self.audio.is_some() {
            self.drain_audio()?;
        }
        Ok(())
    }

    fn drain_video(&mut self) -> Result<()> {
        if self
            .video
            .as_ref()
            .is_some_and(|state| state.pending)
        {
            // The decoder still holds the last packet; free space first.
            self.receive_video()?;
            if let Some(state) = self.video.as_mut() {
                state.pending = false;
                // SAFETY: the retained packet is owned here.
                unsafe { ffi::av_packet_unref(state.packet.packet) };
            }
        }
        let Some(state) = self.video.as_mut() else {
            self.video_eof = true;
            return Ok(());
        };
        // SAFETY: a null packet starts the decoder drain.
        let result = unsafe { ffi::avcodec_send_packet(state.video, ptr::null()) };
        if result < 0 && result != ffi::AVERROR_EOF && !is_eagain(result) {
            return Err(Error::code("avcodec_send_packet", result));
        }
        self.receive_video()?;
        if !self.video_eof {
            // FFmpeg signals EOF after the flush; there is no input left to retry with.
            self.video_eof = true;
        }
        Ok(())
    }

    fn drain_audio(&mut self) -> Result<()> {
        if self
            .audio
            .as_ref()
            .is_some_and(|state| state.pending)
        {
            self.receive_audio()?;
            if let Some(state) = self.audio.as_mut() {
                state.pending = false;
                // SAFETY: the retained packet is owned here.
                unsafe { ffi::av_packet_unref(state.packet.packet) };
            }
        }
        let Some(state) = self.audio.as_mut() else {
            self.audio_eof = true;
            return Ok(());
        };
        // SAFETY: a null packet starts the decoder drain.
        let result = unsafe { ffi::avcodec_send_packet(state.audio, ptr::null()) };
        if result < 0 && result != ffi::AVERROR_EOF && !is_eagain(result) {
            return Err(Error::code("avcodec_send_packet", result));
        }
        self.receive_audio()?;
        if !self.audio_eof {
            self.audio_eof = true;
        }
        Ok(())
    }
}

/// Owning wrapper around a reference to an FFmpeg frame.
struct Frame {
    frame: *mut AVFrame,
}

// SAFETY: the frame is uniquely owned by this wrapper.
unsafe impl Send for Frame {}

impl Frame {
    fn new_ref(source: *const AVFrame) -> Result<Self> {
        // SAFETY: av_frame_alloc returns either null or an owned frame.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        // SAFETY: `source` is a live frame and `frame` is writable.
        let result = unsafe { ffi::av_frame_ref(frame, source) };
        if result < 0 {
            let mut frame = frame;
            // SAFETY: `frame` is owned here.
            unsafe { ffi::av_frame_free(&mut frame) };
            return Err(Error::code("av_frame_ref", result));
        }
        Ok(Self { frame })
    }

    fn as_ptr(&self) -> *const AVFrame {
        self.frame
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if !self.frame.is_null() {
            // SAFETY: the frame is owned by this wrapper and freed exactly once.
            unsafe { ffi::av_frame_free(&mut self.frame) };
        }
    }
}

/// Owning wrapper around an `AVPacket`.
struct Packet {
    packet: *mut AVPacket,
}

// SAFETY: the packet is uniquely owned by this wrapper.
unsafe impl Send for Packet {}

impl Packet {
    fn new() -> Result<Self> {
        // SAFETY: av_packet_alloc returns either null or an owned packet.
        let packet = unsafe { ffi::av_packet_alloc() };
        if packet.is_null() {
            return Err(Error::NullPointer("AVPacket"));
        }
        Ok(Self { packet })
    }
}

impl Drop for Packet {
    fn drop(&mut self) {
        if !self.packet.is_null() {
            // SAFETY: the packet is owned by this wrapper and freed exactly once.
            unsafe { ffi::av_packet_free(&mut self.packet) };
        }
    }
}

/// Video codec context, work frame and retained packet, corresponding to the video half
/// of `struct FFmpegDecoder`.
struct VideoState {
    video: *mut AVCodecContext,
    frame: *mut AVFrame,
    packet: Packet,
    pending: bool,
}

// SAFETY: the pointers are uniquely owned by `VideoState`.
unsafe impl Send for VideoState {}

impl VideoState {
    fn open(input: &Input, stream_index: i32) -> Result<Self> {
        // SAFETY: `stream_index` came from av_find_best_stream on this context.
        let stream = unsafe { *(*input.context).streams.add(stream_index as usize) };
        if stream.is_null() {
            return Err(Error::NoStreams);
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
        // SAFETY: av_frame_alloc returns either null or an owned frame.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            let mut video = video;
            // SAFETY: `video` is owned here.
            unsafe { ffi::avcodec_free_context(&mut video) };
            return Err(Error::NullPointer("AVFrame"));
        }
        let packet = match Packet::new() {
            Ok(packet) => packet,
            Err(error) => {
                let mut video = video;
                let mut frame = frame;
                // SAFETY: both pointers are owned here.
                unsafe {
                    ffi::av_frame_free(&mut frame);
                    ffi::avcodec_free_context(&mut video);
                }
                return Err(error);
            }
        };
        Ok(Self {
            video,
            frame,
            packet,
            pending: false,
        })
    }
}

impl Drop for VideoState {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by this state.
        unsafe {
            if !self.frame.is_null() {
                ffi::av_frame_free(&mut self.frame);
            }
            if !self.video.is_null() {
                ffi::avcodec_free_context(&mut self.video);
            }
        }
    }
}

/// Audio codec context, work frame and retained packet, corresponding to the audio half
/// of `struct FFmpegDecoder`.
struct AudioState {
    audio: *mut AVCodecContext,
    frame: *mut AVFrame,
    packet: Packet,
    pending: bool,
}

// SAFETY: the pointers are uniquely owned by `AudioState`.
unsafe impl Send for AudioState {}

impl AudioState {
    fn open(input: &Input, stream_index: i32) -> Result<Self> {
        // SAFETY: `stream_index` came from av_find_best_stream on this context.
        let stream = unsafe { *(*input.context).streams.add(stream_index as usize) };
        if stream.is_null() {
            return Err(Error::NoStreams);
        }
        // SAFETY: `stream` is a live stream.
        let audio = unsafe { ffi::avcodec_alloc_context3(ptr::null()) };
        if audio.is_null() {
            return Err(Error::NullPointer("AVCodecContext"));
        }
        // SAFETY: `stream.codecpar` describes this stream; `audio` is writable.
        let result = unsafe { ffi::avcodec_parameters_to_context(audio, (*stream).codecpar) };
        if result < 0 {
            let mut audio = audio;
            // SAFETY: `audio` is owned here.
            unsafe { ffi::avcodec_free_context(&mut audio) };
            return Err(Error::code("avcodec_parameters_to_context", result));
        }
        // SAFETY: `audio` holds the stream's codec id.
        let codec = unsafe { ffi::avcodec_find_decoder((*audio).codec_id) };
        if codec.is_null() {
            let codec_id = unsafe { (*audio).codec_id } as i32;
            let mut audio = audio;
            // SAFETY: `audio` is owned here.
            unsafe { ffi::avcodec_free_context(&mut audio) };
            return Err(Error::CodecNotFound(format!(
                "audio decoder for codec id {codec_id}"
            )));
        }
        // SAFETY: `audio` and `codec` are live.
        let result = unsafe { ffi::avcodec_open2(audio, codec, ptr::null_mut()) };
        if result < 0 {
            let mut audio = audio;
            // SAFETY: `audio` is owned here.
            unsafe { ffi::avcodec_free_context(&mut audio) };
            return Err(Error::code("avcodec_open2", result));
        }
        // SAFETY: av_frame_alloc returns either null or an owned frame.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            let mut audio = audio;
            // SAFETY: `audio` is owned here.
            unsafe { ffi::avcodec_free_context(&mut audio) };
            return Err(Error::NullPointer("AVFrame"));
        }
        let packet = match Packet::new() {
            Ok(packet) => packet,
            Err(error) => {
                let mut audio = audio;
                let mut frame = frame;
                // SAFETY: both pointers are owned here.
                unsafe {
                    ffi::av_frame_free(&mut frame);
                    ffi::avcodec_free_context(&mut audio);
                }
                return Err(error);
            }
        };
        Ok(Self {
            audio,
            frame,
            packet,
            pending: false,
        })
    }
}

impl Drop for AudioState {
    fn drop(&mut self) {
        // SAFETY: each pointer is either null or owned by this state.
        unsafe {
            if !self.frame.is_null() {
                ffi::av_frame_free(&mut self.frame);
            }
            if !self.audio.is_null() {
                ffi::avcodec_free_context(&mut self.audio);
            }
        }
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
