//! Rust port of mGBA's image utilities.
//!
//! This crate replaces four C units:
//!
//! - `src/util/image.c`: [`Image`] (owned pixels with stride, depth, palette and format),
//!   the [`ColorFormat`] conversions, blitting/compositing, and the [`Painter`] rasterizer.
//! - `src/util/image/png-io.c`: PNG encoding/decoding through the [`png`] crate.
//! - `src/util/image/font.c`: [`Font`] loading, metrics and text drawing. The C unit requires
//!   FreeType; this port uses [`ab_glyph`], so glyph coverage is not byte-identical.
//! - `src/util/image/export.c`: [`export::palette_export_riff`] and
//!   [`export::palette_export_act`].
//!
//! # Differential oracle
//!
//! `build.rs` compiles `image.c`, `png-io.c` and `export.c` unmodified against the repository's
//! vendored libpng and zlib, so PNG and pixel behavior are compared with real C output. The C
//! rasterizer paths are compared bit for bit, including source/destination strides, negative
//! offsets, palette lookups and the painter's state effects.
//!
//! # Known deviations
//!
//! - PNG byte streams differ (different deflate encoder and filter heuristic); decoded pixels and
//!   color types match. The tests cross-decode in both directions.
//! - The C PNG loader writes packed rows for sub-8-bit palette/grayscale images into a
//!   one-byte-per-pixel destination, leaving gaps; this port expands those rows.
//! - `image/font.c` is not compiled (no FreeType); font metrics use the same 26.6 fixed-point
//!   units and alignment values, but rasterization uses `ab_glyph`. Stroked text is approximated
//!   by dilating the glyph coverage instead of FreeType's stroker.
//! - Invalid inputs C leaves undefined are handled safely: out-of-bounds pixel access is a no-op
//!   or zero, a zero-depth format is not drawable, and allocation failures return `None`.

#![forbid(unsafe_code)]

pub mod export;
pub mod font;
pub mod format;
pub mod geometry;
pub mod image;
pub mod painter;
pub mod png_io;

pub use export::{palette_export_act, palette_export_riff};
pub use font::{Alignment, FONT_FRACT_BITS, Font, FontError, TextRunMetrics};
pub use format::{ColorFormat, b8, convert_color, g8, mix_argb8, r8};
pub use geometry::{Rectangle, Size, intersection};
pub use image::Image;
pub use painter::Painter;
pub use png_io::{PngError, decode_png, encode_png, encode_png_to_vec, is_png};
