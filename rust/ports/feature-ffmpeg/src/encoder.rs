//! Port of `src/feature/ffmpeg/ffmpeg-encoder.c`.
//!
//! [`Encoder`] mirrors `struct FFmpegEncoder`: the same default codecs, container,
//! dimensions, frame-rate handling and frame-skip divisor, the same pixel-format
//! selection table, and the same `avcodec_send_frame`/`avcodec_receive_packet` loop.
//!
//! Audio follows `FFmpegEncoderSetAudio` and the audio half of `FFmpegEncoderOpen`:
//! the sample format is negotiated from the codec's supported list with the C
//! priority table, the sample rate follows the C negotiated-rate rules (including the
//! FLAC/Vorbis/AAC workarounds), the stream is stereo, and [`Encoder::write_audio_frame`]
//! buffers interleaved 16-bit samples exactly like `_ffmpegPostAudioFrame`: a
//! [`Resampler`] converts the input rate to the encoder rate and format, whole encoder
//! frames are submitted to `avcodec_send_frame`, every packet is received, and AAC in
//! MP4/M4V/MOV is filtered through `aac_adtstoasc`. Audio and video packets are both
//! written with `av_interleaved_write_frame`, and [`Encoder::close`] drains the audio
//! encoder before the video encoder and the trailer.

use std::ffi::{CStr, CString, c_int, c_void};
use std::path::Path;
use std::ptr;

use ffmpeg_sys_next as ffi;
use ffmpeg_sys_next::{
    AVBSFContext, AVCodec, AVCodecContext, AVCodecID, AVFormatContext, AVFrame, AVPacket,
    AVPixelFormat, AVSampleFormat, AVStream,
};

use crate::color::ColorFormat;
use crate::error::{Error, Result};
use crate::resample::{AudioFormat, Resampler};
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

/// Sample formats the C encoder prefers, in ascending priority.
const SAMPLE_PRIORITIES: &[(AVSampleFormat, i32)] = &[
    (AVSampleFormat::AV_SAMPLE_FMT_S16, 0),
    (AVSampleFormat::AV_SAMPLE_FMT_S16P, 1),
    (AVSampleFormat::AV_SAMPLE_FMT_S32, 2),
    (AVSampleFormat::AV_SAMPLE_FMT_S32P, 2),
    (AVSampleFormat::AV_SAMPLE_FMT_FLT, 3),
    (AVSampleFormat::AV_SAMPLE_FMT_FLTP, 3),
    (AVSampleFormat::AV_SAMPLE_FMT_DBL, 4),
    (AVSampleFormat::AV_SAMPLE_FMT_DBLP, 4),
];

/// Configuration fields carried by `struct FFmpegEncoder`.
///
/// The defaults match `FFmpegEncoderInit`: FLAC audio at 0 bit/s, `libx264` video at
/// 0 bit/s, Matroska, 240x160 at 280896/16777216 seconds per frame, and looping off.
/// The input colour format is mGBA's native 32-bit layout (`mCOLOR_XBGR8`); 16-bit
/// builds configured with `COLOR_16_BIT;COLOR_5_6_5` used [`ColorFormat::Rgb565`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncoderConfig {
    /// Audio encoder name.
    pub audio_codec: Option<String>,
    /// Audio bitrate in bit/s.
    pub audio_bitrate: u32,
    /// Negotiated audio sample rate in Hz (the C `sampleRate` field).
    pub audio_sample_rate: u32,
    /// Negotiated audio sample format (the C `sampleFormat` field).
    pub audio_sample_format: AVSampleFormat,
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
    /// Input audio sample rate in Hz (the C `isampleRate` field).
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
            audio_sample_rate: 0x1_0000,
            audio_sample_format: AVSampleFormat::AV_SAMPLE_FMT_S16,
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

/// Encoder state, corresponding to `struct FFmpegEncoder`.
pub struct Encoder {
    config: EncoderConfig,
    pix_format: Option<AVPixelFormat>,
    format: *mut AVFormatContext,
    audio: *mut AVCodecContext,
    audio_stream: *mut AVStream,
    audio_frame: *mut AVFrame,
    audio_packet: *mut AVPacket,
    resampler: Option<Resampler>,
    absf: *mut AVBSFContext,
    audio_buffer: Vec<i16>,
    audio_buffer_size: usize,
    current_audio_sample: usize,
    current_audio_frame: i64,
    audio_opened: bool,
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
            audio: ptr::null_mut(),
            audio_stream: ptr::null_mut(),
            audio_frame: ptr::null_mut(),
            audio_packet: ptr::null_mut(),
            resampler: None,
            absf: ptr::null_mut(),
            audio_buffer: Vec::new(),
            audio_buffer_size: 0,
            current_audio_sample: 0,
            current_audio_frame: 0,
            audio_opened: false,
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
        if encoder.set_audio(Some("flac"), 0).is_err() {
            encoder.config.audio_codec = None;
        }
        if encoder.set_video(Some("libx264"), 0, 0).is_err() {
            encoder.config.video_codec = None;
            encoder.pix_format = None;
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
    /// Looks the encoder up by name, picks the best supported sample format with the C
    /// priority table (S16/S16P, then S32, then float, then double), and negotiates the
    /// encoder sample rate from the codec's supported list. Codecs without a list fall
    /// back to the C workarounds: FLAC subtracts the input rate's remainder modulo 10
    /// above 65535 Hz, Vorbis is limited to 48 kHz, and AAC is forced to 48 kHz.
    ///
    /// A codec the linked SDK does not provide (a decoder-only build, or a codec left
    /// out of an LGPL build) surfaces as [`Error::CodecNotFound`], exactly where
    /// `avcodec_find_encoder_by_name` returns null in C.
    pub fn set_audio(&mut self, codec: Option<&str>, bitrate: u32) -> Result<()> {
        let Some(name) = codec else {
            self.config.audio_codec = None;
            return Ok(());
        };
        let codec = find_encoder(name).ok_or_else(|| Error::CodecNotFound(name.into()))?;
        let formats = supported_sample_formats(codec)?;
        if formats.is_null() {
            return Err(Error::UnsupportedSampleFormat(name.into()));
        }
        let mut sample_format = AVSampleFormat::AV_SAMPLE_FMT_NONE;
        let mut priority = i32::MAX;
        let mut index = 0;
        loop {
            // SAFETY: the list is NUL (AV_SAMPLE_FMT_NONE)-terminated.
            let format = unsafe { *formats.add(index) };
            if format == AVSampleFormat::AV_SAMPLE_FMT_NONE {
                break;
            }
            for &(candidate, candidate_priority) in SAMPLE_PRIORITIES {
                if candidate == format && candidate_priority < priority {
                    priority = candidate_priority;
                    sample_format = format;
                }
            }
            index += 1;
        }
        if sample_format == AVSampleFormat::AV_SAMPLE_FMT_NONE {
            return Err(Error::UnsupportedSampleFormat(name.into()));
        }

        let input_sample_rate = self.config.input_sample_rate;
        let mut sample_rate = input_sample_rate;
        let rates = supported_sample_rates(codec)?;
        if !rates.is_null() {
            let mut selected = false;
            let mut highest = 0_u32;
            let mut index = 0;
            loop {
                // SAFETY: the list is zero-terminated.
                let rate = unsafe { *rates.add(index) };
                if rate <= 0 {
                    break;
                }
                let rate = u32::try_from(rate).unwrap_or(u32::MAX);
                highest = highest.max(rate);
                if rate < input_sample_rate {
                    index += 1;
                    continue;
                }
                if !selected || sample_rate > rate {
                    sample_rate = rate;
                    selected = true;
                }
                index += 1;
            }
            if !selected {
                // No rate at or above the input rate; use the highest supported one.
                sample_rate = highest;
            }
        } else {
            // SAFETY: `codec` is a live descriptor.
            match unsafe { (*codec).id } {
                AVCodecID::AV_CODEC_ID_FLAC => {
                    // FLAC doesn't support > 65535 Hz unless it's divisible by 10.
                    if sample_rate >= 65535 {
                        sample_rate -= input_sample_rate % 10;
                    }
                }
                AVCodecID::AV_CODEC_ID_VORBIS => {
                    // Vorbis doesn't support > 48000 Hz but doesn't say so.
                    if sample_rate > 48000 {
                        sample_rate = 48000;
                    }
                }
                AVCodecID::AV_CODEC_ID_AAC => {
                    // AAC doesn't support 32768 Hz (it rounds to 32000).
                    sample_rate = 48000;
                }
                _ => {}
            }
        }

        self.config.audio_codec = Some(name.into());
        self.config.audio_bitrate = bitrate;
        self.config.audio_sample_rate = sample_rate;
        self.config.audio_sample_format = sample_format;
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

    /// Port of `FFmpegEncoderSetInputSampleRate`.
    ///
    /// While the encoder is open this rebuilds the resampler for the new input rate,
    /// like the C function, so the encoder output rate stays fixed.
    ///
    /// The old resampler is flushed first: the C code frees it and leaks the buffered
    /// input (and keeps a stale sample index), while this port emits the tail (padding
    /// the partial input frame with silence) before switching rates.
    pub fn set_input_sample_rate(&mut self, sample_rate: u32) -> Result<()> {
        self.config.input_sample_rate = sample_rate;
        if self.resampler.is_some() && !self.audio_frame.is_null() {
            self.flush_resampler()?;
            self.open_resampler()?;
        }
        Ok(())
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

    /// Port of `FFmpegEncoderOpen`: allocates the output context and the configured
    /// streams, configures the codecs exactly like the C code, then opens the file and
    /// writes the container header.
    ///
    /// Either stream may be omitted by setting its codec to `None`; opening with neither
    /// is [`Error::NoCodec`]. The audio stream is created first, as in C.
    pub fn open<P: AsRef<Path>>(&mut self, path: P) -> Result<()> {
        if self.is_open() {
            return Err(Error::AlreadyOpen);
        }
        let path = path.as_ref().to_str().ok_or(Error::InvalidPath)?;
        let path = CString::new(path).map_err(|_| Error::InvalidPath)?;

        let audio_codec_name = self.config.audio_codec.clone();
        let video_codec_name = self.config.video_codec.clone();
        if audio_codec_name.is_none() && video_codec_name.is_none() {
            return Err(Error::NoCodec);
        }
        let acodec = match audio_codec_name.as_deref() {
            Some(name) => Some(find_encoder(name).ok_or_else(|| Error::CodecNotFound(name.into()))?),
            None => None,
        };
        let vcodec = match video_codec_name.as_deref() {
            Some(name) => Some(find_encoder(name).ok_or_else(|| Error::CodecNotFound(name.into()))?),
            None => None,
        };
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

        self.current_audio_sample = 0;
        self.current_audio_frame = 0;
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

        if let Some(acodec) = acodec
            && let Err(error) = self.open_audio_stream(acodec, &container)
        {
            self.close_quiet();
            return Err(error);
        }
        if let Some(vcodec) = vcodec
            && let Err(error) = self.open_video_stream(vcodec, &container)
        {
            self.close_quiet();
            return Err(error);
        }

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

    /// Creates and opens the audio stream, frame, resampler and (for AAC in QuickTime
    /// containers) the `aac_adtstoasc` bitstream filter.
    fn open_audio_stream(&mut self, acodec: *const AVCodec, container: &str) -> Result<()> {
        let format = self.format;
        // SAFETY: `format` is a freshly allocated output context.
        let stream = unsafe { ffi::avformat_new_stream(format, ptr::null()) };
        if stream.is_null() {
            return Err(Error::NullPointer("AVStream"));
        }
        self.audio_stream = stream;
        // SAFETY: `acodec` was found by name above.
        let audio = unsafe { ffi::avcodec_alloc_context3(acodec) };
        if audio.is_null() {
            return Err(Error::NullPointer("AVCodecContext"));
        }
        self.audio = audio;

        let sample_rate =
            i32::try_from(self.config.audio_sample_rate).map_err(|_| Error::InvalidAudioFormat {
                sample_rate: self.config.audio_sample_rate,
                channels: 2,
            })?;
        // SAFETY: `audio` and `stream` are live, freshly allocated structures.
        unsafe {
            (*audio).bit_rate = i64::from(self.config.audio_bitrate);
            (*audio).ch_layout = stereo_layout();
            (*audio).sample_rate = sample_rate;
            (*audio).sample_fmt = self.config.audio_sample_format;
            if (*(*format).oformat).flags & ffi::AVFMT_GLOBALHEADER != 0 {
                (*audio).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as c_int;
            }
        }

        let mut options = strict_dictionary();
        // SAFETY: `audio` and `acodec` are live; the dictionary is owned by us.
        let result = unsafe { ffi::avcodec_open2(audio, acodec, &mut options) };
        unsafe { ffi::av_dict_free(&mut options) };
        if result < 0 {
            return Err(Error::code("avcodec_open2", result));
        }
        self.audio_opened = true;

        // SAFETY: `audio` is open.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
            return Err(Error::NullPointer("AVFrame"));
        }
        self.audio_frame = frame;
        // SAFETY: `frame` is freshly allocated and `audio` is open.
        let frame_size = unsafe {
            if (*audio).frame_size <= 0 {
                // The C code forces a frame size of one sample for codecs that do not
                // report one.
                (*audio).frame_size = 1;
            }
            (*audio).frame_size
        };
        unsafe {
            (*frame).nb_samples = frame_size;
            (*frame).format = (*audio).sample_fmt as c_int;
            (*frame).pts = 0;
            (*frame).ch_layout = stereo_layout();
        }
        self.open_resampler()?;
        // SAFETY: `frame` has a format, channel layout and sample count.
        let result = unsafe { ffi::av_frame_get_buffer(frame, 0) };
        if result < 0 {
            return Err(Error::code("av_frame_get_buffer", result));
        }

        // SAFETY: `audio` is open.
        if unsafe { (*audio).codec_id } == AVCodecID::AV_CODEC_ID_AAC
            && container_is_quicktime(container)
        {
            // MP4 does not support the raw ADTS AAC the encoder emits.
            let filter = unsafe { ffi::av_bsf_get_by_name(c"aac_adtstoasc".as_ptr()) };
            if filter.is_null() {
                return Err(Error::NullPointer("aac_adtstoasc"));
            }
            let mut absf: *mut AVBSFContext = ptr::null_mut();
            // SAFETY: `filter` is a live filter descriptor and `absf` is writable.
            let result = unsafe { ffi::av_bsf_alloc(filter, &mut absf) };
            if result < 0 {
                return Err(Error::code("av_bsf_alloc", result));
            }
            self.absf = absf;
            // SAFETY: `absf` was allocated and `audio` is open.
            let result = unsafe { ffi::avcodec_parameters_from_context((*absf).par_in, audio) };
            if result < 0 {
                return Err(Error::code("avcodec_parameters_from_context", result));
            }
            // SAFETY: the filter parameters are filled in.
            let result = unsafe { ffi::av_bsf_init(absf) };
            if result < 0 {
                return Err(Error::code("av_bsf_init", result));
            }
        }

        // SAFETY: `stream` and `audio` are live.
        let result = unsafe { ffi::avcodec_parameters_from_context((*stream).codecpar, audio) };
        if result < 0 {
            return Err(Error::code("avcodec_parameters_from_context", result));
        }
        // SAFETY: the packet is allocated once and kept empty between submits.
        let packet = unsafe { ffi::av_packet_alloc() };
        if packet.is_null() {
            return Err(Error::NullPointer("AVPacket"));
        }
        self.audio_packet = packet;
        Ok(())
    }

    /// Creates and opens the video stream and frame, mirroring the C code's video half.
    fn open_video_stream(&mut self, vcodec: *const AVCodec, container: &str) -> Result<()> {
        let format = self.format;
        let Some(video_codec_name) = self.config.video_codec.clone() else {
            return Err(Error::NoCodec);
        };
        let mut pix_format = self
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

        // SAFETY: `format` is a freshly allocated output context.
        let stream = unsafe { ffi::avformat_new_stream(format, ptr::null()) };
        if stream.is_null() {
            return Err(Error::NullPointer("AVStream"));
        }
        self.video_stream = stream;
        // SAFETY: `vcodec` was found by name above.
        let video = unsafe { ffi::avcodec_alloc_context3(vcodec) };
        if video.is_null() {
            return Err(Error::NullPointer("AVCodecContext"));
        }
        self.video = video;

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
        let quicktime = container_is_quicktime(container);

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
            return Err(Error::code("avcodec_open2", result));
        }
        self.video_opened = true;
        self.pix_format = Some(pix_format);

        // SAFETY: `video` is open.
        let frame = unsafe { ffi::av_frame_alloc() };
        if frame.is_null() {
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
        self.rebuild_scaler()?;
        // SAFETY: `frame` has dimensions and a format; allocate its buffers.
        let result = unsafe { ffi::av_frame_get_buffer(frame, 32) };
        if result < 0 {
            return Err(Error::code("av_frame_get_buffer", result));
        }
        // SAFETY: `stream` and `video` are live.
        let result = unsafe { ffi::avcodec_parameters_from_context((*stream).codecpar, video) };
        if result < 0 {
            return Err(Error::code("avcodec_parameters_from_context", result));
        }
        // SAFETY: the packet is allocated once and kept empty between submits.
        let packet = unsafe { ffi::av_packet_alloc() };
        if packet.is_null() {
            return Err(Error::NullPointer("AVPacket"));
        }
        self.packet = packet;
        Ok(())
    }

    /// Opens (or re-opens) the input-to-encoder resampler and sample buffer.
    fn open_resampler(&mut self) -> Result<()> {
        let frame = self.audio_frame;
        if frame.is_null() {
            return Err(Error::NotOpen);
        }
        // SAFETY: `frame` is a live encoder frame.
        let nb_samples = unsafe { (*frame).nb_samples };
        if nb_samples <= 0 {
            return Err(Error::InvalidAudioFormat {
                sample_rate: self.config.audio_sample_rate,
                channels: 2,
            });
        }
        let input_rate = self.config.input_sample_rate;
        let output_rate = self.config.audio_sample_rate;
        let input_rate = i32::try_from(input_rate).map_err(|_| Error::InvalidAudioFormat {
            sample_rate: self.config.input_sample_rate,
            channels: 2,
        })?;
        let output_rate = i32::try_from(output_rate).map_err(|_| Error::InvalidAudioFormat {
            sample_rate: self.config.audio_sample_rate,
            channels: 2,
        })?;
        // SAFETY: only integer arithmetic; both rates were checked above.
        let scaled = unsafe {
            ffi::av_rescale_q(
                i64::from(nb_samples),
                ffi::AVRational {
                    num: 1,
                    den: output_rate,
                },
                ffi::AVRational {
                    num: 1,
                    den: input_rate,
                },
            )
        };
        if scaled <= 0 {
            return Err(Error::InvalidAudioFormat {
                sample_rate: self.config.audio_sample_rate,
                channels: 2,
            });
        }
        let input_samples = usize::try_from(scaled).map_err(|_| Error::BufferTooSmall {
            required: usize::MAX,
            actual: 0,
        })?;
        let resampler = Resampler::new(
            AudioFormat::new(
                u32::try_from(input_rate).unwrap_or(0),
                2,
                AVSampleFormat::AV_SAMPLE_FMT_S16,
            ),
            AudioFormat::new(
                u32::try_from(output_rate).unwrap_or(0),
                2,
                self.config.audio_sample_format,
            ),
        )?;
        // The C buffer is `scaled * 4` bytes of interleaved 16-bit stereo.
        self.audio_buffer_size = input_samples.saturating_mul(4);
        self.audio_buffer = vec![0; input_samples.saturating_mul(2)];
        self.current_audio_sample = 0;
        self.resampler = Some(resampler);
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

    /// Port of `_ffmpegPostAudioFrame`: queues one interleaved stereo sample.
    ///
    /// Samples accumulate in the resampler input buffer until it holds a full encoder
    /// frame's worth of input; the buffer is then converted with the resampler and the
    /// resulting frame is encoded. Returns `true` when at least one packet was written.
    ///
    /// The C code replaces a zero left sample with one while the AAC bitstream filter is
    /// active ("AVBSF doesn't like silence"); that workaround is kept.
    pub fn write_audio_frame(&mut self, left: i16, right: i16) -> Result<bool> {
        if self.format.is_null() || self.config.audio_codec.is_none() {
            return Ok(false);
        }
        if self.audio_frame.is_null() || self.audio.is_null() {
            return Err(Error::NotOpen);
        }
        let left = if !self.absf.is_null() && left == 0 {
            1
        } else {
            left
        };
        if self.audio_buffer.is_empty()
            || self.current_audio_sample * 2 + 1 >= self.audio_buffer.len()
        {
            return Err(Error::NotOpen);
        }
        self.audio_buffer[self.current_audio_sample * 2] = left;
        self.audio_buffer[self.current_audio_sample * 2 + 1] = right;
        self.current_audio_sample += 1;
        if self.current_audio_sample * 4 < self.audio_buffer_size {
            return Ok(false);
        }
        self.current_audio_sample = 0;

        let frame = self.audio_frame;
        // SAFETY: `frame` is a live encoder frame owned by this encoder.
        let result = unsafe { ffi::av_frame_make_writable(frame) };
        if result < 0 {
            return Err(Error::code("av_frame_make_writable", result));
        }
        // SAFETY: the codec is open and `frame` is allocated.
        let nb_samples = unsafe { (*frame).nb_samples };
        if nb_samples <= 0 {
            return Err(Error::InvalidAudioFormat {
                sample_rate: self.config.audio_sample_rate,
                channels: 2,
            });
        }
        let input_samples = self.audio_buffer_size / 4;
        let input = bytes_of(&self.audio_buffer, self.audio_buffer_size);
        let resampler = self.resampler.as_mut().ok_or(Error::NotOpen)?;
        if resampler.out_samples(1)? < nb_samples as usize {
            // Not enough room for a whole encoder frame; buffer this input instead.
            resampler.buffer(input, input_samples)?;
            return Ok(false);
        }
        // SAFETY: `frame` is a live encoder frame allocated for this resampler.
        let samples = unsafe { resampler.convert_to_frame(input, input_samples, frame)? };
        // SAFETY: `frame` is a live encoder frame.
        unsafe {
            (*frame).pts = self.current_audio_frame;
        }
        self.current_audio_frame += samples as i64;
        self.submit_audio_frame(frame)
    }

    /// Queues a whole interleaved stereo buffer, one sample pair per callback.
    ///
    /// The slice must hold an even number of `i16` values: `[left, right, left, right,
    /// ...]`, matching the two arguments of `mAVStream::postAudioFrame`.
    pub fn write_audio(&mut self, interleaved: &[i16]) -> Result<()> {
        if !interleaved.len().is_multiple_of(2) {
            return Err(Error::InvalidAudioBuffer {
                length: interleaved.len(),
            });
        }
        for pair in interleaved.as_chunks::<2>().0 {
            self.write_audio_frame(pair[0], pair[1])?;
        }
        Ok(())
    }

    /// The negotiated encoder sample rate, or `None` when no audio codec is set.
    #[must_use]
    pub fn audio_sample_rate(&self) -> Option<u32> {
        self.config
            .audio_codec
            .as_ref()
            .map(|_| self.config.audio_sample_rate)
    }

    /// The negotiated encoder sample format, or `None` when no audio codec is set.
    #[must_use]
    pub fn audio_sample_format(&self) -> Option<AVSampleFormat> {
        self.config
            .audio_codec
            .as_ref()
            .map(|_| self.config.audio_sample_format)
    }

    /// Flushes the encoder, writes the container trailer and releases every resource.
    ///
    /// Idempotent; dropping an encoder performs the same cleanup.
    pub fn close(&mut self) -> Result<()> {
        let mut error = None;
        if self.audio_opened && !self.audio.is_null() {
            // The C close path only drains the codec, which drops whatever input the
            // resampler still buffers (up to one encoder frame). Flush it first so the
            // tail of the recording is not lost.
            if let Err(flush_error) = self.flush_resampler() {
                error = Some(flush_error);
            } else if let Err(flush_error) = self.flush_audio() {
                error = Some(flush_error);
            }
        }
        if self.video_opened
            && !self.video.is_null()
            && let Err(flush_error) = self.flush()
        {
            error = error.or(Some(flush_error));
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
            if !self.audio_frame.is_null() {
                ffi::av_frame_free(&mut self.audio_frame);
            }
            if !self.audio_packet.is_null() {
                ffi::av_packet_free(&mut self.audio_packet);
            }
            if !self.audio.is_null() {
                ffi::avcodec_free_context(&mut self.audio);
            }
            if !self.absf.is_null() {
                ffi::av_bsf_free(&mut self.absf);
            }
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
        self.audio_stream = ptr::null_mut();
        self.video_stream = ptr::null_mut();
        self.resampler = None;
        self.audio_buffer = Vec::new();
        self.audio_buffer_size = 0;
        self.current_audio_sample = 0;
        self.scaler = None;
        self.audio_opened = false;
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
            return Err(Error::UnsupportedPixelFormat(
                self.config.video_codec.clone().unwrap_or_default(),
            ));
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

    fn flush_resampler(&mut self) -> Result<()> {
        let frame = self.audio_frame;
        if frame.is_null() || self.resampler.is_none() {
            return Ok(());
        }
        // SAFETY: `frame` is a live encoder frame owned by this encoder.
        let capacity = unsafe { (*frame).nb_samples };
        if capacity <= 0 {
            return Ok(());
        }
        if self.current_audio_sample > 0 {
            // Pad the partial input buffer with silence so the encoder still receives a
            // whole frame; codecs such as FLAC reject short non-final frames.
            let total = self.audio_buffer.len() / 2;
            self.audio_buffer[self.current_audio_sample * 2..].fill(0);
            self.current_audio_sample = 0;
            let input = bytes_of(&self.audio_buffer, self.audio_buffer_size);
            // SAFETY: `frame` is a live encoder frame owned by this encoder.
            let result = unsafe { ffi::av_frame_make_writable(frame) };
            if result < 0 {
                return Err(Error::code("av_frame_make_writable", result));
            }
            let samples = {
                let resampler = self.resampler.as_mut().ok_or(Error::NotOpen)?;
                // SAFETY: `frame` is the live encoder work frame.
                unsafe { resampler.convert_to_frame(input, total, frame)? }
            };
            if samples > 0 {
                self.submit_audio_padded(frame, samples)?;
            }
        }
        loop {
            // SAFETY: `frame` is a live encoder frame owned by this encoder.
            let result = unsafe { ffi::av_frame_make_writable(frame) };
            if result < 0 {
                return Err(Error::code("av_frame_make_writable", result));
            }
            let samples = {
                let resampler = self.resampler.as_mut().ok_or(Error::NotOpen)?;
                // SAFETY: `frame` is the live encoder work frame.
                unsafe { resampler.flush_to_frame(frame)? }
            };
            if samples == 0 {
                return Ok(());
            }
            self.submit_audio_padded(frame, samples)?;
        }
    }

    /// Submits the work frame, filling unused sample slots with silence.
    fn submit_audio_padded(&mut self, frame: *mut AVFrame, samples: usize) -> Result<()> {
        // SAFETY: `frame` is a live encoder work frame with an allocated buffer.
        let capacity = unsafe { (*frame).nb_samples };
        let capacity = usize::try_from(capacity).map_err(|_| Error::BufferTooSmall {
            required: usize::MAX,
            actual: samples,
        })?;
        if samples > capacity {
            return Err(Error::BufferTooSmall {
                required: samples,
                actual: capacity,
            });
        }
        if samples < capacity {
            let offset = i32::try_from(samples).map_err(|_| Error::BufferTooSmall {
                required: usize::MAX,
                actual: samples,
            })?;
            let silence = i32::try_from(capacity - samples).map_err(|_| Error::BufferTooSmall {
                required: usize::MAX,
                actual: capacity - samples,
            })?;
            // SAFETY: `frame` is allocated for `capacity` samples per channel in its
            // format; `av_samples_set_silence` writes only inside that allocation.
            unsafe {
                let format = std::mem::transmute::<i32, AVSampleFormat>((*frame).format);
                let result = ffi::av_samples_set_silence(
                    (*frame).extended_data,
                    offset,
                    silence,
                    2,
                    format,
                );
                if result < 0 {
                    return Err(Error::code("av_samples_set_silence", result));
                }
            }
        }
        // SAFETY: `frame` is a live encoder frame.
        unsafe {
            (*frame).pts = self.current_audio_frame;
        }
        self.current_audio_frame += i64::try_from(capacity).unwrap_or(i64::MAX);
        self.submit_audio_frame(frame).map(|_| ())
    }

    fn flush_audio(&mut self) -> Result<()> {
        if self.audio.is_null() {
            return Ok(());
        }
        let mut attempts = 0;
        loop {
            // SAFETY: the codec is open; a null frame drains it.
            let result = unsafe { ffi::avcodec_send_frame(self.audio, ptr::null()) };
            if result == 0 {
                break;
            }
            if is_eagain(result) && attempts < 2 {
                attempts += 1;
                self.drain_audio_packets()?;
                continue;
            }
            if result == ffi::AVERROR_EOF {
                return Ok(());
            }
            return Err(Error::code("avcodec_send_frame", result));
        }
        self.drain_audio_packets()?;
        Ok(())
    }

    fn submit_audio_frame(&mut self, frame: *mut AVFrame) -> Result<bool> {
        if self.audio.is_null() {
            return Err(Error::NotOpen);
        }
        let mut written = 0;
        let mut attempts = 0;
        loop {
            // SAFETY: `audio` is an open encoder and `frame` is either null (drain) or a
            // live frame owned by this encoder.
            let result = unsafe { ffi::avcodec_send_frame(self.audio, frame) };
            if result == 0 {
                break;
            }
            if is_eagain(result) && attempts < 2 {
                attempts += 1;
                written += self.drain_audio_packets()?;
                continue;
            }
            if result == ffi::AVERROR_EOF {
                return Ok(written > 0);
            }
            return Err(Error::code("avcodec_send_frame", result));
        }
        written += self.drain_audio_packets()?;
        Ok(written > 0)
    }

    fn drain_audio_packets(&mut self) -> Result<usize> {
        if self.audio_packet.is_null() || self.format.is_null() || self.audio_stream.is_null() {
            return Ok(0);
        }
        let mut written = 0;
        loop {
            // SAFETY: `audio` and the packet are live and the packet is empty.
            let result = unsafe { ffi::avcodec_receive_packet(self.audio, self.audio_packet) };
            if result == ffi::AVERROR_EOF || is_eagain(result) {
                return Ok(written);
            }
            if result < 0 {
                return Err(Error::code("avcodec_receive_packet", result));
            }
            // SAFETY: the packet was produced by the encoder; `write_audio_packet`
            // rescales its timestamps and hands it to the muxer or bitstream filter.
            unsafe {
                let time_base = (*self.audio).time_base;
                let stream_time_base = (*self.audio_stream).time_base;
                (*self.audio_packet).pts =
                    ffi::av_rescale_q((*self.audio_packet).pts, time_base, stream_time_base);
                (*self.audio_packet).dts = (*self.audio_packet).pts;
            }
            self.write_audio_packet()?;
            written += 1;
        }
    }

    fn write_audio_packet(&mut self) -> Result<()> {
        let packet = self.audio_packet;
        if !self.absf.is_null() {
            // SAFETY: the filter is initialized and takes ownership of the packet.
            let result = unsafe { ffi::av_bsf_send_packet(self.absf, packet) };
            if result < 0 {
                // SAFETY: the packet is owned here; the filter did not take it.
                unsafe { ffi::av_packet_unref(packet) };
                return Err(Error::code("av_bsf_send_packet", result));
            }
            loop {
                // SAFETY: the filter is initialized and `packet` is empty.
                let result = unsafe { ffi::av_bsf_receive_packet(self.absf, packet) };
                if result == ffi::AVERROR_EOF || is_eagain(result) {
                    return Ok(());
                }
                if result < 0 {
                    return Err(Error::code("av_bsf_receive_packet", result));
                }
                // SAFETY: a filtered packet is held in `packet`.
                let result = unsafe {
                    (*packet).stream_index = (*self.audio_stream).index;
                    ffi::av_interleaved_write_frame(self.format, packet)
                };
                unsafe { ffi::av_packet_unref(packet) };
                if result < 0 {
                    return Err(Error::code("av_interleaved_write_frame", result));
                }
            }
        }
        // SAFETY: the packet was produced by the encoder.
        unsafe {
            (*packet).stream_index = (*self.audio_stream).index;
        }
        // SAFETY: the packet and output context are live.
        let result = unsafe { ffi::av_interleaved_write_frame(self.format, packet) };
        // av_interleaved_write_frame consumes the packet; blank it either way.
        unsafe { ffi::av_packet_unref(packet) };
        if result < 0 {
            return Err(Error::code("av_interleaved_write_frame", result));
        }
        Ok(())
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

fn supported_sample_formats(codec: *const AVCodec) -> Result<*const AVSampleFormat> {
    let mut configs: *const c_void = ptr::null();
    // SAFETY: `codec` is a live descriptor; `configs` is writable storage.
    let result = unsafe {
        ffi::avcodec_get_supported_config(
            ptr::null(),
            codec,
            ffi::AVCodecConfig::AV_CODEC_CONFIG_SAMPLE_FORMAT,
            0,
            &mut configs,
            ptr::null_mut(),
        )
    };
    if result < 0 {
        return Err(Error::code("avcodec_get_supported_config", result));
    }
    Ok(configs.cast::<AVSampleFormat>())
}

fn supported_sample_rates(codec: *const AVCodec) -> Result<*const c_int> {
    let mut configs: *const c_void = ptr::null();
    // SAFETY: `codec` is a live descriptor; `configs` is writable storage.
    let result = unsafe {
        ffi::avcodec_get_supported_config(
            ptr::null(),
            codec,
            ffi::AVCodecConfig::AV_CODEC_CONFIG_SAMPLE_RATE,
            0,
            &mut configs,
            ptr::null_mut(),
        )
    };
    if result < 0 {
        return Err(Error::code("avcodec_get_supported_config", result));
    }
    Ok(configs.cast::<c_int>())
}

/// `AV_CHANNEL_LAYOUT_STEREO`.
fn stereo_layout() -> ffi::AVChannelLayout {
    ffi::AVChannelLayout {
        order: ffi::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE,
        nb_channels: 2,
        u: ffi::AVChannelLayout__bindgen_ty_1 {
            mask: ffi::AV_CH_LAYOUT_STEREO,
        },
        opaque: ptr::null_mut(),
    }
}

fn bytes_of(samples: &[i16], bytes: usize) -> &[u8] {
    let len = bytes.min(std::mem::size_of_val(samples));
    // SAFETY: `i16` is plain data and `len` bytes lie inside `samples`.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast::<u8>(), len) }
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
