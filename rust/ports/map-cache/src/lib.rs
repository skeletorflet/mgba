#![forbid(unsafe_code)]
//! Rust ports of mGBA's tile cache and map cache.
//!
//! The module mirrors `src/core/tile-cache.c` and `src/core/map-cache.c`, including the
//! bitfield configurations from the corresponding headers. Integration tests link the C
//! originals as an oracle and compare state and pixels on generated inputs.

pub mod map_cache;
pub mod tile_cache;

/// Packed 0xAABBGGRR color, matching `mColor` when `COLOR_16_BIT` is not defined.
pub type MColor = u32;

/// Converts a 15-bit BGR555 value the way `mColorFrom555` does by default.
#[must_use]
pub fn color_from_555(value: u16) -> MColor {
    let value = u32::from(value);
    let color =
        ((value & 0x1F) << 3) | (((value >> 5) & 0x1F) << 11) | (((value >> 10) & 0x1F) << 19);
    color | ((color >> 5) & 0x00_07_07_07)
}
