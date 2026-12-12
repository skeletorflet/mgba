//! Rust port of mGBA's FFmpeg feature (`src/feature/ffmpeg`).
//!
//! | C unit | Port |
//! | --- | --- |
//! | `ffmpeg-encoder.c` | [`Encoder`] |
//! | `ffmpeg-decoder.c` | [`Decoder`] |
//! | `ffmpeg-scale.c` | [`scale`] / [`Scaler`] |
//! | `ffmpeg-common.h` | [`ColorFormat`] |
//!
//! The crate binds the vendored shared FFmpeg SDK dynamically through
//! `ffmpeg-sys-next` (no static FFmpeg code is linked; `libavcodec`, `libavutil`,
//! `libavformat` and `libswscale` are resolved from `vendor/ffmpeg/bin` at run time).
//! `FFMPEG_DIR` is set in `.cargo/config.toml` to `../../vendor/ffmpeg` and resolves
//! relative to this crate, so the build must be invoked from the crate directory:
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
//! [`Encoder::new`] applies the C initializer's defaults (FLAC audio, `libx264` video,
//! Matroska, 240x160, GBA frame timing). An LGPL FFmpeg build has no `libx264`; the
//! default is then dropped, exactly as `FFmpegEncoderSetVideo` would fail, and
//! [`Encoder::set_video`] must be called before [`Encoder::open`]. FFV1 is built in and
//! is the lossless choice used by the tests.
//!
//! Codec configuration follows the C branches: pixel formats are chosen from
//! `avcodec_get_supported_config` with the C priority table; H.264 in MP4/M4V/MOV forces
//! YUV 4:2:0; FFV1 gets `coder=range_tab`, `context=1`, GOP 128 and level 3; PNG and
//! ZMBV set their compression levels; libx264/libvpx/libvpx-vp9/libx265/libwebp_anim get
//! the same private options. `video_bitrate == 0` selects the lossless path for libx264
//! (`qp=0`, YUV 4:4:4), a negative bitrate selects `crf`, and a positive bitrate is
//! stored in `AVCodecContext::bit_rate`.
//!
//! Frames are converted from [`EncoderConfig::input_format`] to the codec format with
//! `SWS_POINT` and submitted with `avcodec_send_frame`; every available packet is
//! received and written with `av_interleaved_write_frame`. [`Encoder::close`] drains the
//! encoder, writes the trailer and releases the context.
//!
//! # Decoder
//!
//! [`Decoder::open`] takes a path and [`Decoder::open_bytes`] an in-memory buffer. The
//! best video stream is opened, frames are received one at a time through
//! [`Decoder::read`], and [`Decoder::copy_frame`] converts the last frame to any
//! [`ColorFormat`] using a reused swscale context. Decoding drains the codec at EOF so
//! delayed frames are not lost.
//!
//! # Deliberate omissions
//!
//! - **Audio** is not encoded or decoded: `FFmpegEncoder`'s audio codec, resampler,
//!   AAC ADTS bitstream filter and `FFmpegDecoder`'s audio stream are not ported. The
//!   configuration fields remain in [`EncoderConfig`] for parity, and
//!   [`Encoder::verify_container`] still validates the audio codec name and container
//!   support exactly like the C function, but no audio stream is written.
//! - The `mAVStream` callback table (`videoDimensionsChanged`, `postVideoFrame`,
//!   `audioRateChanged`, ...) becomes methods and return values.
//! - The PAL8 `split`/`palettegen`/`paletteuse` filter graph is not ported; codecs whose
//!   best supported format is PAL8 (for example GIF) are rejected with
//!   [`Error::UnsupportedPixelFormat`] instead of silently producing a different file.
//! - `FFmpegEncoderSetAudio`'s sample-format/sample-rate negotiation and the FLAC/vorbis/
//!   AAC rate workarounds are not implemented because nothing consumes them.
//! - Decoder audio packets are skipped rather than queued for an audio output.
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
mod scale;

pub use ffmpeg_sys_next as ffi;

pub use color::ColorFormat;
pub use decoder::Decoder;
pub use encoder::{
    Encoder, EncoderConfig, GBA_ARM7TDMI_FREQUENCY, GBA_HEIGHT, GBA_WIDTH, VIDEO_TOTAL_LENGTH,
};
pub use error::{Error, Result};
pub use scale::{Scaler, quality_flags, scale};
