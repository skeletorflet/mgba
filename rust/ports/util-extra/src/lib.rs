#![forbid(unsafe_code)]
//! Ports of the remaining mGBA `src/util` units that were still C-only.
//!
//! Each module mirrors one C unit, with owned Rust data instead of caller-managed
//! buffers and pointers:
//!
//! - [`audio_resampler`]: `mAudioResampler`, plus the frame ring buffer it consumes.
//! - [`convolve`]: `ConvolutionKernel` and the packed/clamped convolution kernels.
//! - [`geometry`]: rectangle union, intersection and centering.
//! - [`interpolator`]: windowed-sinc and cosine interpolation.
//! - [`memory`]: zeroed mapped memory and its explicit free.
//! - [`text_codec`]: TBL-based text codecs, GBK decoding and UTF conversions.
//! - [`elf`]: ELF32 header, program header, section and string-table access.
//!
//! Arithmetic keeps the C expressions unchanged, including the `float` `M_PI` from
//! `mgba-util/common.h` and the truncating double-to-integer conversions, so results can
//! be compared against the compiled C for arbitrary inputs.

pub mod audio_buffer;
pub mod audio_resampler;
pub mod convolve;
pub mod elf;
pub mod geometry;
pub mod interpolator;
pub mod memory;
pub mod text_codec;

pub use audio_buffer::AudioBuffer;
pub use audio_resampler::{InterpolatorType, Resampler};
pub use convolve::{
    ConvolutionKernel, convolve_1d_pad0_packed_s32, convolve_2d_clamp_channels8,
    convolve_2d_clamp_packed8,
};
pub use elf::{Elf, ProgramHeader, SectionHeader};
pub use geometry::{Rectangle, Size};
pub use interpolator::{CosineInterpolator, Interpolator, SampleSource, SincInterpolator};
pub use memory::MappedMemory;
pub use text_codec::{TextCodec, TextCodecError, TextCodecIterator};
