//! Port of `src/feature/ffmpeg/ffmpeg-encoder.c`.
//!
//! [`Encoder`] mirrors `struct FFmpegEncoder`: the same default codecs, container,
//! dimensions, frame-rate handling and frame-skip divisor, the same pixel-format
//! selection table, and the same `avcodec_send_frame`/`avcodec_receive_packet` loop.
//!
//! Only video is encoded. The C type also owns an audio codec, resampler and
//! bitstream filter; those fields are preserved in [`EncoderConfig`] so the same
//! configuration can be expressed, but no audio frames are written and therefore no
//! audio stream is created (see the crate documentation for the full omission list).

use std::ffi::{CStr, CString, c_int, c_void};
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{
    AVCodec, AVCodecContext, AVCodecID, AVFormatContext, AVFrame, AVPacket, AVPixelFormat, AVStream,
};

use crate::color::ColorFormat;
use crate::error::{Error, Result};
use crate::scale::Scaler;

/// GBA horizontal pixels, `GBA_VIDEO_HORIZONTAL_PIXELS`.
pub const GBA_WIDTH: u32 = 240;
/// GBA vertical pixels, `GBA_VIDEO_VERTICAL_PIXELS`.
pub const GBA_HEIGHT: u32 = 160;
/// `VIDEO_TOTAL_LENGTH`: GBA cycles per frame.
pub const VIDEO_TOTAL_LENGTH: u32 = 280_896;
/// `GBA_ARM7TDMI_FREQUENCY`: GBA cycles per second.
pub const GBA_ARM7TDMI_FREQUENCY: u32 = 0x0100_0000;

/// Pixel formats the C encoder prefers, in ascending priority.
const PIXEL_PRIORITIES: &[(AVPixelFormat, i32)] = &[
    (crate::color::rgb555(), 0),
    (crate::color::bgr555(), 0),
    (crate::color::rgb565(), 1),
    (crate::color::bgr565(), 1),
    (AVPixelFormat::AV_PIX_FMT_RGB24, 2),
    (AVPixelFormat::AV_PIX_FMT_BGR24, 2),
    (AVPixelFormat::AV_PIX_FMT_BGR0, 3),
    (AVPixelFormat::AV_PIX_FMT_RGB0, 3),
    (AVPixelFormat::AV_PIX_FMT_0BGR, 3),
    (AVPixelFormat::AV_PIX_FMT_0RGB, 3),
    (crate::color::rgb32(), 4),
    (crate::color::bgr32(), 4),
    (AVPixelFormat::AV_PIX_FMT_YUV444P, 5),
    (AVPixelFormat::AV_PIX_FMT_YUV422P, 6),
    (AVPixelFormat::AV_PIX_FMT_YUV420P, 7),
    (AVPixelFormat::AV_PIX_FMT_PAL8, 8),
];

/// Configuration fields carried by `struct FFmpegEncoder`.
///
/// The defaults match `FFmpegEncoderInit`: FLAC audio at 0 bit/s, `libx264` video at
/// 0 bit/s, Matroska, 240x160 at 280896/16777216 seconds per frame, and looping off.
/// The input colour format is mGBA's native 32-bit layout (`mCOLOR_XBGR8`); 16-bit
/// builds configured with `COLOR_16_BIT;COLOR_5_6_5` used [`ColorFormat::Rgb565`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderConfig {
    /// Audio encoder name; retained for parity, audio is not written.
    pub audio_codec: Option<String>,
    /// Audio bitrate in bit/s; retained for parity.
    pub audio_bitrate: u32,
    /// Video encoder name.
    pub video_codec: Option<String>,
    /// Video bitrate in bit/s. `0` selects the codec's lossless path where the C code
    /// supports one, and a negative value selects constant quality (`crf`) where the
    /// C code supports it.
    pub video_bitrate: i32,
    /// Container short name (`matroska`, `mp4`, `gif`, ...).
    pub container: Option<String>,
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
    /// Input width in pixels.
    pub input_width: u32,
    /// Input height in pixels.
    pub input_height: u32,
    /// Input frame duration and clock, as passed to `FFmpegEncoderSetInputFrameRate`.
    pub input_frame_rate: (u32, u32),
    /// Input audio sample rate in Hz; retained for parity.
    pub input_sample_rate: u32,
    /// Container looping flag.
    pub looping: bool,
    /// Stored frame-skip divisor (the C `frameskip` field, i.e. the setter argument + 1).
    pub frameskip: u32,
    /// Input pixel layout.
    pub input_format: ColorFormat,
}

impl Default for EncoderConfig {
    fn default() -> Self {
        Self {
            audio_codec: Some("flac".into()),
            audio_bitrate: 0,
            video_codec: Some("libx264".into()),
            video_bitrate: 0,
            container: Some("matroska".into()),
            width: GBA_WIDTH,
            height: GBA_HEIGHT,
            input_width: GBA_WIDTH,
            input_height: GBA_HEIGHT,
            input_frame_rate: (VIDEO_TOTAL_LENGTH, GBA_ARM7TDMI_FREQUENCY),
            input_sample_rate: 0x1_0000,
            looping: false,
            frameskip: 1,
            input_format: ColorFormat::Xbgr8,
        }
    }
}

/// Video encoder state, corresponding to `struct FFmpegEncoder`.
pub struct Encoder {
    config: EncoderConfig,
    pix_format: Option<AVPixelFormat>,
    format: *mut AVFormatContext,
    video: *mut AVCodecContext,
    video_stream: *mut AVStream,
    frame: *mut AVFrame,
    packet: *mut AVPacket,
    scaler: Option<Scaler>,
    current_video_frame: i64,
    skip_residue: i32,
    video_opened: bool,
    header_written: bool,
}

// SAFETY: the raw pointers are owned by the encoder and are never shared; moving the
// encoder to another thread does not duplicate them. FFmpeg contexts may be used from
// a different thread as long as access stays exclusive.
unsafe impl Send for Encoder {}

impl Encoder {
    /// Creates an encoder with the C initializer's defaults.
    ///
    /// Like `FFmpegEncoderInit`, the default codecs and container are looked up. If the
    /// linked FFmpeg build omits one (an LGPL build has no `libx264`, for example), that
    /// field is left unset and [`Encoder::open`] reports it until a replacement is chosen
    /// with [`Encoder::set_video`].
    #[must_use]
    pub fn new() -> Self {
        let mut encoder = Self {
            config: EncoderConfig::default(),
            pix_format: None,
            format: ptr::null_mut(),
            video: ptr::null_mut(),
            video_stream: ptr::null_mut(),
            frame: ptr::null_mut(),
            packet: ptr::null_mut(),
            scaler: None,
            current_video_frame: 0,
            skip_residue: 0,
            video_opened: false,
            header_written: false,
        };
        if encoder.set_video(Some("libx264"), 0, 0).is_err() {
            encoder.config.video_codec = None;
            encoder.pix_format = None;
        }
        if encoder.set_audio(Some("flac"), 0).is_err() {
            encoder.config.audio_codec = None;
        }
        if encoder.set_container(Some("matroska")).is_err() {
            encoder.config.container = None;
        }
        encoder
    }

    /// The current configuration fields.
    #[must_use]
    pub fn config(&self) -> &EncoderConfig {
        &self.config
    }

    /// Whether an output context is currently open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.format.is_null()
    }

    /// The pixel format selected for the video encoder, if any.
    #[must_use]
    pub fn video_pixel_format(&self) -> Option<AVPixelFormat> {
        self.pix_format
    }

    /// Port of `FFmpegEncoderSetAudio`.
    ///
    /// The codec name is validated against the linked encoders, but the sample-format and
    /// sample-rate negotiation (`FFmpegEncoderSetAudio`'s second half) and the encoder
    /// itself are not ported: audio is never written.
    pub fn set_audio(&mut self, codec: Option<&str>, bitrate: u32) -> Result<()> {
        if let Some(name) = codec
            && find_encoder(name).is_none()
        {
            return Err(Error::CodecNotFound(name.into()));
        }
        self.config.audio_codec = codec.map(ToOwned::to_owned);
        self.config.audio_bitrate = bitrate;
        Ok(())
    }

    /// Port of `FFmpegEncoderSetVideo`.
    ///
    /// Selects one of the pixel formats the codec advertises, using the C priority
    /// table, and stores the frame-skip divisor as the C setter does (`frameskip + 1`).
    pub fn set_video(&mut self, codec: Option<&str>, bitrate: i32, frameskip: i32) -> Result<()> {
        if frameskip < 0 {
            return Err(Error::InvalidFrameskip);
        }
        let Some(name) = codec else {
            self.config.video_codec = None;
            self.pix_format = None;
            return Ok(());
        };
        let Some(codec) = find_encoder(name) else {
            return Err(Error::CodecNotFound(name.into()));
        };
        let Some(pix_format) = select_pixel_format(codec) else {
            return Err(Error::UnsupportedPixelFormat(name.into()));
        };
        if bitrate < 0 && !has_private_option(codec, c"crf") {
            return Err(Error::UnsupportedOption {
                codec: name.into(),
                option: "crf",
            });
        }
        self.config.video_codec = Some(name.into());
        self.config.video_bitrate = bitrate;
        self.config.frameskip = (frameskip as u32).saturating_add(1);
        self.pix_format = Some(pix_format);
        Ok(())
    }

    /// Port of `FFmpegEncoderSetContainer`.
    pub fn set_container(&mut self, container: Option<&str>) -> Result<()> {
        let Some(name) = container else {
            self.config.container = None;
            return Ok(());
        };
        if guess_format(name).is_none() {
            return Err(Error::ContainerNotFound(name.into()));
        }
        self.config.container = Some(name.into());
        Ok(())
    }

    /// Port of `FFmpegEncoderSetDimensions`. Zero values fall back to the GBA size.
    pub fn set_dimensions(&mut self, width: u32, height: u32) {
        self.config.width = if width > 0 { width } else { GBA_WIDTH };
        self.config.height = if height > 0 { height } else { GBA_HEIGHT };
    }

    /// Sets the dimensions of incoming frames, corresponding to `videoDimensionsChanged`.
    ///
    /// Unlike the output size this may be called while the encoder is open; the scale
    /// context is rebuilt for the new size.
    pub fn set_input_dimensions(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidDimensions { width, height });
        }
        self.config.input_width = width;
        self.config.input_height = height;
        if self.is_open() {
            self.rebuild_scaler()?;
        }
        Ok(())
    }

    /// Sets the input pixel layout and rebuilds the scale context when open.
    pub fn set_input_format(&mut self, format: ColorFormat) -> Result<()> {
        self.config.input_format = format;
        if self.is_open() {
            self.rebuild_scaler()?;
        }
        Ok(())
    }

    /// Port of `FFmpegEncoderSetInputFrameRate`.
    ///
    /// `numerator` is the frame duration in `denominator` units, matching the C call
    /// `FFmpegEncoderSetInputFrameRate(VIDEO_TOTAL_LENGTH, GBA_ARM7TDMI_FREQUENCY)`.
    pub fn set_input_frame_rate(&mut self, numerator: u32, denominator: u32) -> Result<()> {
        if numerator == 0 || denominator == 0 {
            return Err(Error::InvalidFrameRate);
        }
        let (numerator, denominator) = reduce_fraction(numerator, denominator);
        self.config.input_frame_rate = (numerator, denominator);
        if !self.video.is_null() {
            let frame_cycles = i32::try_from(numerator)
                .ok()
                .and_then(|n| n.checked_mul(self.config.frameskip as i32))
                .ok_or(Error::InvalidFrameRate)?;
            // SAFETY: `video` is a live encoder context.
            unsafe {
                (*self.video).framerate = ffi::AVRational {
                    num: i32::try_from(denominator).map_err(|_| Error::InvalidFrameRate)?,
                    den: frame_cycles,
                };
            }
        }
        Ok(())
    }

    /// Port of `FFmpegEncoderSetInputSampleRate`; stored for parity.
    pub fn set_input_sample_rate(&mut self, sample_rate: u32) {
        self.config.input_sample_rate = sample_rate;
    }

    /// Port of `FFmpegEncoderSetLooping`.
    pub fn set_looping(&mut self, looping: bool) {
        self.config.looping = looping;
    }

    /// Port of `FFmpegEncoderVerifyContainer`.
    #[must_use]
    pub fn verify_container(&self) -> bool {
        let Some(container) = self.config.container.as_deref() else {
            return false;
        };
        let Ok(container) = CString::new(container) else {
            return false;
        };
        // SAFETY: `container` is a valid C string for the duration of the call.
        let oformat = unsafe { ffi::av_guess_format(container.as_ptr(), ptr::null(), ptr::null()) };
        if oformat.is_null() {
            return false;
        }
        let acodec = self.config.audio_codec.as_deref().and_then(find_encoder);
        let vcodec = self.config.video_codec.as_deref().and_then(find_encoder);
        if (self.config.audio_codec.is_some() && acodec.is_none())
            || (self.config.video_codec.is_some() && vcodec.is_none())
            || (acodec.is_none() && vcodec.is_none())
        {
            return false;
        }
        // SAFETY: both codec pointers and `oformat` were checked above.
        unsafe {
            if let Some(codec) = acodec
                && ffi::avformat_query_codec(oformat, (*codec).id, ffi::FF_COMPLIANCE_EXPERIMENTAL)
                    == 0
            {
                return false;
            }
            if let Some(codec) = vcodec
                && ffi::avformat_query_codec(oformat, (*codec).id, ffi::FF_COMPLIANCE_EXPERIMENTAL)
                    == 0
            {
                return false;
            }
        }
        true
    }

    /// Port of `FFmpegEncoderOpen`: allocates the output context and video stream,
    /// configures the codec exactly like the C code, then opens the file and writes the
    /// container header.
    pub fn open<P: AsRef<Path>>(&mut self, path: P) -> Result<()> {
        if self.is_open() {
            return Err(Error::AlreadyOpen);
        }
        let path = path.as_ref().to_str().ok_or(Error::InvalidPath)?;
        let path = CString::new(path).map_err(|_| Error::InvalidPath)?;

        let Some(video_codec_name) = self.config.video_codec.clone() else {
            return Err(Error::NoVideoCodec);
        };
        let vcodec = find_encoder(&video_codec_name)
            .ok_or_else(|| Error::CodecNotFound(video_codec_name.clone()))?;
        if !self.verify_container() {
            return Err(match self.config.container.clone() {
                Some(container) => Error::ContainerNotFound(container),
                None => Error::ContainerNotFound("(none)".into()),
            });
        }
        let container = self
            .config
            .container
            .clone()
            .ok_or_else(|| Error::ContainerNotFound("(none)".into()))?;
        let oformat =
            guess_format(&container).ok_or_else(|| Error::ContainerNotFound(container.clone()))?;
        let pix_format = self
            .pix_format
            .ok_or_else(|| Error::UnsupportedPixelFormat(video_codec_name.clone()))?;

        let (numerator, denominator) = self.config.input_frame_rate;
        let frameskip = i32::try_from(self.config.frameskip)
            .ok()
            .filter(|&value| value > 0)
            .ok_or(Error::InvalidFrameskip)?;
        let frame_cycles = i32::try_from(numerator)
            .ok()
            .and_then(|n| n.checked_mul(frameskip))
            .ok_or(Error::InvalidFrameRate)?;
        let denominator = i32::try_from(denominator).map_err(|_| Error::InvalidFrameRate)?;
        let time_base = ffi::AVRational {
            num: frame_cycles,
            den: denominator,
        };
        let frame_rate = ffi::AVRational {
            num: denominator,
            den: frame_cycles,
        };
        let width = i32::try_from(self.config.width).map_err(|_| Error::InvalidDimensions {
            width: self.config.width,
            height: self.config.height,
        })?;
        let height = i32::try_from(self.config.height).map_err(|_| Error::InvalidDimensions {
            width: self.config.width,
            height: self.config.height,
        })?;

        self.current_video_frame = 0;
        self.skip_residue = 0;

        let mut format = ptr::null_mut();
        // SAFETY: `path` is a valid C string, `oformat` comes from `av_guess_format`, and
        // `format` points to writable storage for the new context.
        let result = unsafe {
            ffi::avformat_alloc_output_context2(&mut format, oformat, ptr::null(), path.as_ptr())
        };
        if result < 0 {
            return Err(Error::code("avformat_alloc_output_context2", result));
        }
        self.format = format;

        // SAFETY: `format` is a freshly allocated output context.
        let stream = unsafe { ffi::avformat_new_stream(format, ptr::null()) };
        if stream.is_null() {
            self.close_quiet();
            return Err(Error::NullPointer("AVStream"));
        }
        self.video_stream = stream;
        // SAFETY: `vcodec` was found above.
        let video = unsafe { ffi::avcodec_alloc_context3(vcodec) };
        if video.is_null() {
            self.close_quiet();
            return Err(Error::NullPointer("AVCodecContext"));
        }
        self.video = video;

        let mut pix_format = pix_format;
        // SAFETY: `video` and `stream` are live, freshly allocated structures.
        unsafe {
            (*video).bit_rate = if self.config.video_bitrate >= 0 {
                i64::from(self.config.video_bitrate)
            } else {
                0
            };
            (*video).width = width;
            (*video).height = height;
            (*video).time_base = time_base;
            (*video).framerate = frame_rate;
            (*stream).time_base = time_base;
            (*stream).avg_frame_rate = frame_rate;
            (*video).pix_fmt = pix_format;
            (*video).gop_size = 60;
            (*video).max_b_frames = 3;
            if (*(*format).oformat).flags & ffi::AVFMT_GLOBALHEADER != 0 {
                (*video).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as c_int;
            }
        }

        let codec_name = codec_name(vcodec);
        let codec_id = unsafe { (*video).codec_id };
        let quicktime = container_is_quicktime(&container);

        if codec_id == AVCodecID::AV_CODEC_ID_H264 && quicktime {
            // QuickTime and a few other muxers require YUV 4:2:0.
            pix_format = AVPixelFormat::AV_PIX_FMT_YUV420P;
        }
        if codec_id == AVCodecID::AV_CODEC_ID_FFV1 {
            // SAFETY: `priv_data` belongs to the video context.
            unsafe {
                opt_set_str((*video).priv_data, c"coder", c"range_tab");
                opt_set_int((*video).priv_data, c"context", 1);
                (*video).gop_size = 128;
                (*video).level = 3;
            }
        }
        if codec_id == AVCodecID::AV_CODEC_ID_PNG {
            unsafe {
                (*video).compression_level = 8;
            }
        }
        if codec_id == AVCodecID::AV_CODEC_ID_ZMBV {
            unsafe {
                (*video).compression_level = 5;
                pix_format = AVPixelFormat::AV_PIX_FMT_BGR0;
            }
        }
        if codec_name == "libx264" || codec_name == "libx264rgb" {
            // SAFETY: `priv_data` belongs to the video context.
            unsafe {
                let preset = if u64::from(self.config.width) * u64::from(self.config.height)
                    > 1_000_000
                {
                    c"superfast"
                } else if u64::from(self.config.width) * u64::from(self.config.height) > 500_000 {
                    c"veryfast"
                } else {
                    c"faster"
                };
                opt_set_str((*video).priv_data, c"preset", preset);
                opt_set_str((*video).priv_data, c"tune", c"zerolatency");
            }
            if self.config.video_bitrate == 0 {
                unsafe {
                    opt_set_str((*video).priv_data, c"qp", c"0");
                }
                if codec_name == "libx264" {
                    pix_format = AVPixelFormat::AV_PIX_FMT_YUV444P;
                }
            } else if self.config.video_bitrate < 0 {
                unsafe {
                    opt_set_int(
                        (*video).priv_data,
                        c"crf",
                        i64::from(-self.config.video_bitrate),
                    );
                }
            }
        } else if self.config.video_bitrate < 0 {
            let constant_quality = matches!(codec_name, "libvpx" | "libvpx-vp9" | "libx265");
            if !constant_quality {
                self.close_quiet();
                return Err(Error::UnsupportedOption {
                    codec: codec_name.into(),
                    option: "crf",
                });
            }
            unsafe {
                opt_set_int(
                    (*video).priv_data,
                    c"crf",
                    i64::from(-self.config.video_bitrate),
                );
            }
        }
        if codec_name.starts_with("libvpx") {
            unsafe {
                opt_set_int((*video).priv_data, c"cpu-used", 2);
                opt_set_str((*video).priv_data, c"deadline", c"realtime");
            }
        }
        if codec_name == "libvpx-vp9" && self.config.video_bitrate == 0 {
            unsafe {
                opt_set_int((*video).priv_data, c"lossless", 1);
                opt_set_int((*video).priv_data, c"crf", 0);
                (*video).gop_size = 120;
                pix_format = AVPixelFormat::AV_PIX_FMT_GBRP;
            }
        }
        if codec_name == "libwebp_anim" && self.config.video_bitrate == 0 {
            unsafe {
                opt_set_str((*video).priv_data, c"lossless", c"1");
                pix_format = crate::color::rgb32();
            }
        }
        if pix_format == AVPixelFormat::AV_PIX_FMT_PAL8 {
            // The C code inserts a split/palettegen/paletteuse filter graph here. The
            // filter graph is not ported, so refuse instead of silently changing output.
            self.close_quiet();
            return Err(Error::UnsupportedPixelFormat(codec_name.into()));
        }
        unsafe {
            (*video).pix_fmt = pix_format;
        }

        let mut options = strict_dictionary();
        // SAFETY: `video` and `vcodec` are live; the dictionary is owned by us.
        let result = unsafe { ffi::avcodec_open2(video, vcodec, &mut options) };
        unsafe { ffi::av_dict_free(&mut options) };
        if result < 0 {
            self.close_quiet();
            return Err(Error::code("avcodec_open2", result));
        }
        self.video_opened = true;
        self.pix_format = Some(pix_format);

        // SAFETY: `video` is open.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            self.close_quiet();
            return Err(Error::NullPointer("AVFrame"));
        }
        self.frame = frame;
        // SAFETY: `frame` is freshly allocated and `video` is open.
        unsafe {
            (*frame).format = pix_format as c_int;
            (*frame).width = width;
            (*frame).height = height;
            (*frame).pts = 0;
        }
        if let Err(error) = self.rebuild_scaler() {
            self.close_quiet();
            return Err(error);
        }
        // SAFETY: `frame` has dimensions and a format; allocate its buffers.
        let result = unsafe { ffi::av_frame_get_buffer(frame, 32) };
        if result < 0 {
            self.close_quiet();
            return Err(Error::code("av_frame_get_buffer", result));
        }
        // SAFETY: `stream` and `video` are live.
        let result = unsafe { ffi::avcodec_parameters_from_context((*stream).codecpar, video) };
        if result < 0 {
            self.close_quiet();
            return Err(Error::code("avcodec_parameters_from_context", result));
        }
        // SAFETY: the packet is allocated once and kept empty between submits.
        let packet = unsafe { ffi::av_packet_alloc() };
        if packet.is_null() {
            self.close_quiet();
            return Err(Error::NullPointer("AVPacket"));
        }
        self.packet = packet;

        match container.as_str() {
            "gif" => {
                opt_set_str(
                    unsafe { (*format).priv_data },
                    c"loop",
                    if self.config.looping { c"0" } else { c"-1" },
                );
            }
            "apng" => {
                opt_set_str(
                    unsafe { (*format).priv_data },
                    c"plays",
                    if self.config.looping { c"0" } else { c"1" },
                );
            }
            "webp" => {
                opt_set_str(
                    unsafe { (*format).priv_data },
                    c"loop",
                    if self.config.looping { c"0" } else { c"1" },
                );
            }
            _ => {}
        }

        // SAFETY: `format` is a live output context and `path` is a valid C string.
        let result =
            unsafe { ffi::avio_open(&mut (*format).pb, path.as_ptr(), ffi::AVIO_FLAG_WRITE) };
        if result < 0 {
            self.close_quiet();
            return Err(Error::code("avio_open", result));
        }
        let mut options = strict_dictionary();
        // SAFETY: the output context is live and the file is open.
        let result = unsafe { ffi::avformat_write_header(format, &mut options) };
        unsafe { ffi::av_dict_free(&mut options) };
        if result < 0 {
            self.close_quiet();
            return Err(Error::code("avformat_write_header", result));
        }
        self.header_written = true;
        Ok(())
    }

    /// Writes one input frame, honouring the frame-skip divisor.
    ///
    /// `pixels` is a packed image in [`EncoderConfig::input_format`] and `stride` is in
    /// bytes per row. It is scaled into the encoder's pixel format with `SWS_POINT`,
    /// then submitted through `avcodec_send_frame`/`avcodec_receive_packet`.
    pub fn write_frame(&mut self, pixels: &[u8], stride: usize) -> Result<()> {
        if self.format.is_null()
            || self.video.is_null()
            || self.video_stream.is_null()
            || self.frame.is_null()
        {
            return Err(Error::NotOpen);
        }
        if self.config.frameskip == 0 {
            return Err(Error::InvalidFrameskip);
        }
        self.skip_residue = (self.skip_residue + 1) % self.config.frameskip as i32;
        if self.skip_residue != 0 {
            return Ok(());
        }
        let frame = self.frame;
        // SAFETY: the frame is allocated and owned by us.
        let result = unsafe { ffi::av_frame_make_writable(frame) };
        if result < 0 {
            return Err(Error::code("av_frame_make_writable", result));
        }
        // SAFETY: `video` and `video_stream` are open and live.
        unsafe {
            let pts = if (*self.video).codec_id == AVCodecID::AV_CODEC_ID_WEBP {
                // WebP rescales internally in the reference implementation.
                self.current_video_frame
            } else {
                ffi::av_rescale_q(
                    self.current_video_frame,
                    (*self.video).time_base,
                    (*self.video_stream).time_base,
                )
            };
            (*frame).pts = pts;
        }
        self.current_video_frame += 1;
        let scaler = self.scaler.as_mut().ok_or(Error::NotOpen)?;
        scaler.run_to_frame(pixels, stride, frame)?;
        self.submit_frame(frame)?;
        Ok(())
    }

    /// Flushes the encoder, writes the container trailer and releases every resource.
    ///
    /// Idempotent; dropping an encoder performs the same cleanup.
    pub fn close(&mut self) -> Result<()> {
        let mut error = None;
        if self.video_opened
            && !self.video.is_null()
            && let Err(flush_error) = self.flush()
        {
            error = Some(flush_error);
        }
        if !self.format.is_null() {
            // SAFETY: `format` is a live output context.
            unsafe {
                if self.header_written && !(*self.format).pb.is_null() {
                    let result = ffi::av_write_trailer(self.format);
                    if result < 0 && error.is_none() {
                        error = Some(Error::code("av_write_trailer", result));
                    }
                }
                if !(*self.format).pb.is_null() {
                    ffi::avio_closep(&mut (*self.format).pb);
                }
            }
        }
        // SAFETY: each pointer is either null or owned by this encoder, and is cleared
        // immediately after being freed.
        unsafe {
            if !self.frame.is_null() {
                ffi::av_frame_free(&mut self.frame);
            }
            if !self.packet.is_null() {
                ffi::av_packet_free(&mut self.packet);
            }
            if !self.video.is_null() {
                ffi::avcodec_free_context(&mut self.video);
            }
            if !self.format.is_null() {
                ffi::avformat_free_context(self.format);
                self.format = ptr::null_mut();
            }
        }
        self.video_stream = ptr::null_mut();
        self.scaler = None;
        self.video_opened = false;
        self.header_written = false;
        match error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn close_quiet(&mut self) {
        let _ = self.close();
    }

    fn rebuild_scaler(&mut self) -> Result<()> {
        let Some(pix_format) = self.pix_format else {
            return Err(Error::NoVideoCodec);
        };
        self.scaler = Some(Scaler::new_packed_to_raw(
            self.config.input_format,
            self.config.input_width,
            self.config.input_height,
            pix_format,
            self.config.width,
            self.config.height,
            0,
        )?);
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        if self.video.is_null() {
            return Ok(());
        }
        // SAFETY: the codec is open; a null frame drains it.
        let result = unsafe { ffi::avcodec_send_frame(self.video, ptr::null()) };
        if result < 0 && !is_eagain(result) && result != ffi::AVERROR_EOF {
            return Err(Error::code("avcodec_send_frame", result));
        }
        self.drain_packets()?;
        Ok(())
    }

    fn submit_frame(&mut self, frame: *mut AVFrame) -> Result<()> {
        if self.video.is_null() {
            return Err(Error::NotOpen);
        }
        // SAFETY: `video` is an open encoder and `frame` is either null (drain) or a
        // live frame owned by this encoder.
        let result = unsafe { ffi::avcodec_send_frame(self.video, frame) };
        if result < 0 && !is_eagain(result) && result != ffi::AVERROR_EOF {
            return Err(Error::code("avcodec_send_frame", result));
        }
        self.drain_packets()?;
        Ok(())
    }

    fn drain_packets(&mut self) -> Result<()> {
        if self.packet.is_null() || self.format.is_null() || self.video_stream.is_null() {
            return Ok(());
        }
        loop {
            // SAFETY: `video` and the packet are live and the packet is empty.
            let result = unsafe { ffi::avcodec_receive_packet(self.video, self.packet) };
            if result == ffi::AVERROR_EOF || is_eagain(result) {
                return Ok(());
            }
            if result < 0 {
                return Err(Error::code("avcodec_receive_packet", result));
            }
            // SAFETY: a packet was produced by the encoder.
            unsafe {
                (*self.packet).stream_index = (*self.video_stream).index;
            }
            // SAFETY: the packet and output context are live.
            let result = unsafe { ffi::av_interleaved_write_frame(self.format, self.packet) };
            // av_interleaved_write_frame consumes the packet; blank it either way.
            unsafe { ffi::av_packet_unref(self.packet) };
            if result < 0 {
                return Err(Error::code("av_interleaved_write_frame", result));
            }
        }
    }
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        self.close_quiet();
    }
}

fn find_encoder(name: &str) -> Option<*const AVCodec> {
    let name = CString::new(name).ok()?;
    // SAFETY: `name` is a valid C string for the duration of the call.
    let codec = unsafe { ffi::avcodec_find_encoder_by_name(name.as_ptr()) };
    (!codec.is_null()).then_some(codec)
}

fn guess_format(name: &str) -> Option<*const ffi::AVOutputFormat> {
    let name = CString::new(name).ok()?;
    // SAFETY: `name` is a valid C string for the duration of the call.
    let format = unsafe { ffi::av_guess_format(name.as_ptr(), ptr::null(), ptr::null()) };
    (!format.is_null()).then_some(format)
}

fn codec_name(codec: *const AVCodec) -> &'static str {
    // SAFETY: `codec` is a live codec descriptor and its name is static data.
    unsafe { CStr::from_ptr((*codec).name) }
        .to_str()
        .unwrap_or("")
}

fn select_pixel_format(codec: *const AVCodec) -> Option<AVPixelFormat> {
    let mut supported: *const c_void = ptr::null();
    // SAFETY: `codec` is a live descriptor; `supported` is writable storage.
    let result = unsafe {
        ffi::avcodec_get_supported_config(
            ptr::null(),
            codec,
            ffi::AVCodecConfig::AV_CODEC_CONFIG_PIX_FORMAT,
            0,
            &mut supported,
            ptr::null_mut(),
        )
    };
    if result < 0 || supported.is_null() {
        return None;
    }
    let formats = supported.cast::<AVPixelFormat>();
    let mut best = AVPixelFormat::AV_PIX_FMT_NONE;
    let mut priority = i32::MAX;
    let mut index = 0;
    loop {
        // SAFETY: the list is NUL (AV_PIX_FMT_NONE)-terminated.
        let format = unsafe { *formats.add(index) };
        if format == AVPixelFormat::AV_PIX_FMT_NONE {
            break;
        }
        for &(candidate, candidate_priority) in PIXEL_PRIORITIES {
            if candidate == format && candidate_priority < priority {
                priority = candidate_priority;
                best = format;
            }
        }
        index += 1;
    }
    (best != AVPixelFormat::AV_PIX_FMT_NONE).then_some(best)
}

fn has_private_option(codec: *const AVCodec, name: &CStr) -> bool {
    // SAFETY: `codec` is a live descriptor. `priv_class` is the AVClass pointer that
    // av_opt_find expects as a fake object (a pointer to the AVClass pointer).
    unsafe {
        !ffi::av_opt_find(
            std::ptr::addr_of!((*codec).priv_class) as *mut c_void,
            name.as_ptr(),
            ptr::null(),
            0,
            ffi::AV_OPT_SEARCH_FAKE_OBJ,
        )
        .is_null()
    }
}

fn opt_set_str(object: *mut c_void, name: &CStr, value: &CStr) {
    if object.is_null() {
        return;
    }
    // SAFETY: `object` is an AVOptions-enabled object owned by the caller.
    let _ = unsafe { ffi::av_opt_set(object, name.as_ptr(), value.as_ptr(), 0) };
}

fn opt_set_int(object: *mut c_void, name: &CStr, value: i64) {
    if object.is_null() {
        return;
    }
    // SAFETY: `object` is an AVOptions-enabled object owned by the caller.
    let _ = unsafe { ffi::av_opt_set_int(object, name.as_ptr(), value, 0) };
}

fn strict_dictionary() -> *mut ffi::AVDictionary {
    let mut dictionary: *mut ffi::AVDictionary = ptr::null_mut();
    // SAFETY: `dictionary` is writable storage for the new dictionary.
    let _ = unsafe { ffi::av_dict_set(&mut dictionary, c"strict".as_ptr(), c"-2".as_ptr(), 0) };
    dictionary
}

fn container_is_quicktime(container: &str) -> bool {
    ["mp4", "m4v", "mov"]
        .iter()
        .any(|name| container.eq_ignore_ascii_case(name))
}

fn is_eagain(code: i32) -> bool {
    code == ffi::AVERROR(libc::EAGAIN)
}

fn reduce_fraction(mut numerator: u32, mut denominator: u32) -> (u32, u32) {
    let divisor = gcd(numerator, denominator);
    if divisor > 1 {
        numerator /= divisor;
        denominator /= divisor;
    }
    (numerator, denominator)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}
