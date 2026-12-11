//! `mColor` arithmetic from `include/mgba-util/image.h`.
//!
//! The crate is built with the library's default configuration (`COLOR_16_BIT` undefined), so a
//! pixel is a 32-bit XBGR8 value: `0x00BBGGRR`. Every conversion here mirrors the C preprocessor
//! branch that the oracle build compiles.

/// `M_COLOR_RED`.
pub const M_COLOR_RED: u32 = 0x0000_00FF;
/// `M_COLOR_GREEN`.
pub const M_COLOR_GREEN: u32 = 0x0000_FF00;
/// `M_COLOR_BLUE`.
pub const M_COLOR_BLUE: u32 = 0x00FF_0000;
/// `M_COLOR_ALPHA`.
pub const M_COLOR_ALPHA: u32 = 0xFF00_0000;
/// `M_COLOR_WHITE`.
pub const M_COLOR_WHITE: u32 = 0x00FF_FFFF;
/// `BYTES_PER_PIXEL`.
pub const BYTES_PER_PIXEL: usize = 4;

/// `mColorFrom555` for the 32-bit `mColor` build.
#[must_use]
pub const fn from_555(value: u16) -> u32 {
    let value = value as u32;
    let color =
        ((value & 0x1F) << 3) | (((value >> 5) & 0x1F) << 11) | (((value >> 10) & 0x1F) << 19);
    color | ((color >> 5) & 0x00_07_07_07)
}

/// `mColorMix5Bit` for the 32-bit `mColor` build.
///
/// The three channels are mixed independently, each with saturation at 0xFF.
#[must_use]
pub const fn mix5bit(weight_a: i32, color_a: u32, weight_b: i32, color_b: u32) -> u32 {
    let mut c = 0u32;

    let a = color_a & 0xFF;
    let b = color_b & 0xFF;
    c |= (((a as i32 * weight_a + b as i32 * weight_b) / 16) as u32) & 0x1FF;
    if c & 0x0000_0100 != 0 {
        c = 0x0000_00FF;
    }

    let a = color_a & 0xFF00;
    let b = color_b & 0xFF00;
    c |= (((a as i32 * weight_a + b as i32 * weight_b) / 16) as u32) & 0x1_FF00;
    if c & 0x0001_0000 != 0 {
        c = (c & 0x0000_00FF) | 0x0000_FF00;
    }

    let a = color_a & 0xFF_0000;
    let b = color_b & 0xFF_0000;
    c |= (((a as i32 * weight_a + b as i32 * weight_b) / 16) as u32) & 0x01FF_0000;
    if c & 0x0100_0000 != 0 {
        c = (c & 0x0000_FFFF) | 0x00FF_0000;
    }

    c
}
