//! Rust port of mGBA's FFmpeg feature (`src/feature/ffmpeg`).
//!
//! | C unit | Port |
//! | --- | --- |
//! | `ffmpeg-encoder.c` | [`Encoder`] / [`Resampler`] |
//! | `ffmpeg-decoder.c` | [`Decoder`] |
//! | `ffmpeg-scale.c` | [`scale`] / [`Scaler`] |
//! | `ffmpeg-common.h` | [`ColorFormat`] |
//!
//! The crate binds the vendored shared FFmpeg SDK dynamically through
//! `ffmpeg-sys-next` (no static FFmpeg code is linked; `libavcodec`, `libavutil`,
//! `libavformat`, `libswresample` and `libswscale` are resolved from
//! `vendor/ffmpeg/bin` at run time). `FFMPEG_DIR` is set in `.cargo/config.toml` to
//! `../../vendor/ffmpeg` and resolves relative to this crate, so the build must be
//! invoked from the crate directory:
//!
//! ```text
//! cd rust/ports/feature-ffmpeg
//! PATH="$PWD/../../vendor/ffmpeg/bin:$PATH" cargo test
//! PATH="$PWD/../../vendor/ffmpeg/bin:$PATH" cargo clippy --all-targets -- -D warnings
//! ```
//!
//! On PowerShell:
//!
//! ```text
//! cd rust/ports/feature-ffmpeg
//! $env:PATH = "$PWD\..\..\vendor\ffmpeg\bin;$env:PATH"
//! cargo test
//! ```
//!
//! `ffmpeg-sys-next` generates bindings with bindgen, which needs `libclang` at build
//! time. If LLVM is not installed system-wide, point `LIBCLANG_PATH` at the directory
//! containing `libclang.dll` (the `libclang` Python wheel ships one under
//! `clang/native`). That is a build-time-only requirement; it is not needed to run the
//! tests once the test binaries are built.
//!
//! # Encoder
//!
//! [`Encoder::new`] applies the C initializer's defaults (FLAC audio at the input rate,
//! `libx264` video, Matroska, 240x160, GBA frame timing). An LGPL FFmpeg build has no
//! `libx264`; the default is then dropped, exactly as `FFmpegEncoderSetVideo` would
//! fail, and [`Encoder::set_video`] must be called before [`Encoder::open`]. FFV1 is
//! built in and is the lossless choice used by the tests.
//!
//! Video codec configuration follows the C branches: pixel formats are chosen from
//! `avcodec_get_supported_config` with the C priority table; H.264 in MP4/M4V/MOV forces
//! YUV 4:2:0; FFV1 gets `coder=range_tab`, `context=1`, GOP 128 and level 3; PNG and
//! ZMBV set their compression levels; libx264/libvpx/libvpx-vp9/libx265/libwebp_anim get
//! the same private options. `video_bitrate == 0` selects the lossless path for libx264
//! (`qp=0`, YUV 4:4:4), a negative bitrate selects `crf`, and a positive bitrate is
//! stored in `AVCodecContext::bit_rate`.
//!
//! Audio follows `FFmpegEncoderSetAudio`: [`Encoder::set_audio`] picks the best sample
//! format from the codec's advertised list using the C priority table (S16, then S32,
//! then float, then double) and negotiates the encoder sample rate from the codec's
//! supported rates. When a codec advertises none, it applies the C workarounds: FLAC
//! subtracts the input rate modulo 10 above 65535 Hz, Vorbis is capped at 48 kHz, and
//! AAC is forced to 48 kHz. The stream is stereo, as in C. [`Encoder::write_audio_frame`]
//! (or [`Encoder::write_audio`] for a batch) buffers interleaved 16-bit samples and,
//! once the buffer holds an encoder frame's worth of input, resamples with
//! [`Resampler`] and encodes it; AAC in MP4/M4V/MOV is passed through the
//! `aac_adtstoasc` bitstream filter. [`Encoder::set_input_sample_rate`] rebuilds the
//! resampler while the encoder is open, so the encoder rate stays fixed.
//!
//! Frames are converted from [`EncoderConfig::input_format`] to the codec format with
//! `SWS_POINT`; audio and video packets are both written with
//! `av_interleaved_write_frame`. [`Encoder::close`] flushes the resampler, drains the
//! audio encoder, drains the video encoder, writes the trailer and releases the
//! context. The resampler flush is an addition: the C close path drops up to one
//! encoder frame of buffered input. The flush pads the final partial input frame with
//! silence instead, because codecs such as FLAC reject short non-final frames, so a
//! recording can end with less than one frame of silence.
//!
//! Codecs available depend on the linked SDK, not on this port. The vendored build is
//! an LGPLv3 configuration: it provides the built-in AAC, FLAC, native Vorbis and Opus
//! encoders plus `libvorbis`, `libopus` and `libmp3lame`, but omits the GPL
//! `libx264`/`libx265`, and `libvpx`/`libwebp_anim`. [`Encoder::set_audio`] returns
//! [`Error::CodecNotFound`] for anything missing, and the audio tests skip codecs the
//! build lacks. A minimal LGPL build without the native AAC encoder is handled the same
//! way; no codec is emulated.
//!
//! # Decoder
//!
//! [`Decoder::open`] takes a path and [`Decoder::open_bytes`] an in-memory buffer. The
//! best video and audio streams are opened; [`Decoder::read`] returns video frames and
//! [`Decoder::copy_frame`] converts the last one to any [`ColorFormat`] using a reused
//! swscale context. [`Decoder::read_audio`] returns audio frames,
//! [`Decoder::audio_sample_rate`], [`Decoder::audio_channels`] and
//! [`Decoder::audio_sample_format`] expose their native format, and
//! [`Decoder::copy_audio`] converts the current frame to interleaved `f32` at its native
//! rate and channel count through a reused [`Resampler`]. Both codecs are drained at
//! EOF so delayed frames are not lost.
//!
//! One demuxer feeds both decoders, so packets are read once and decoded frames are
//! queued per stream; a caller that never drains one stream keeps its frames buffered
//! (the C decoder discarded audio packets instead of decoding them).
//!
//! # Resampler
//!
//! [`resample`] builds a `SwrContext`, converts packed audio once and frees it, while
//! [`Resampler`] keeps the context for reuse. Both cover rate, channel-count and sample
//! format conversion with FFmpeg's default channel layout for the requested channel
//! count (stereo is therefore `AV_CHANNEL_LAYOUT_STEREO`, as in C). Conversion works on
//! packed buffers; the frame-plane methods are `unsafe` because they take raw
//! `AVFrame` pointers, mirroring FFmpeg's own contract.
//!
//! # Deliberate omissions
//!
//! - The `mAVStream` callback table (`videoDimensionsChanged`, `postVideoFrame`,
//!   `audioRateChanged`, ...) becomes methods and return values.
//! - The PAL8 `split`/`palettegen`/`paletteuse` filter graph is not ported; codecs whose
//!   best supported format is PAL8 (for example GIF) are rejected with
//!   [`Error::UnsupportedPixelFormat`] instead of silently producing a different file.
//!
//! # Error mapping
//!
//! C boolean setters/open return `Result<(), Error>`; `verify_container` stays a `bool`;
//! `open` on an already-open encoder is [`Error::AlreadyOpen`]; writing while closed is
//! [`Error::NotOpen`] instead of being silently ignored. FFmpeg's negative
//! `AVERROR` codes are kept in [`Error::Ffmpeg`].

mod color;
mod decoder;
mod encoder;
mod error;
mod resample;
mod scale;

pub use ffmpeg_sys_next as ffi;

pub use color::ColorFormat;
pub use decoder::Decoder;
pub use encoder::{
    Encoder, EncoderConfig, GBA_ARM7TDMI_FREQUENCY, GBA_HEIGHT, GBA_WIDTH, VIDEO_TOTAL_LENGTH,
};
pub use error::{Error, Result};
pub use resample::{AudioFormat, Resampler, resample};
pub use scale::{Scaler, quality_flags, scale};
