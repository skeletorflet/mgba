//! Colour conversion and blending, ported from `mgba-util/image.h`.
//!
//! The renderer is built for the default native `mColor` (`u32`, XBGR8 with the high byte
//! unused). The C oracle is compiled with the same configuration.

/// `M_COLOR_RED`.
pub const M_COLOR_RED: u32 = 0x0000_00FF;
/// `M_COLOR_GREEN`.
pub const M_COLOR_GREEN: u32 = 0x0000_FF00;
/// `M_COLOR_BLUE`.
pub const M_COLOR_BLUE: u32 = 0x00FF_0000;
/// `M_COLOR_WHITE`.
pub const M_COLOR_WHITE: u32 = 0x00FF_FFFF;

/// `mColorFrom555`.
#[must_use]
pub const fn from_555(value: u16) -> u32 {
    let color = (((value & 0x1F) as u32) << 3)
        | ((((value >> 5) & 0x1F) as u32) << 11)
        | ((((value >> 10) & 0x1F) as u32) << 19);
    color | ((color >> 5) & 0x0007_0707)
}

/// `mColorMix5Bit`.
#[must_use]
pub const fn mix5bit(weight_a: i32, color_a: u32, weight_b: i32, color_b: u32) -> u32 {
    let mut c = 0;
    let a = color_a & 0xFF;
    let b = color_b & 0xFF;
    c |= (((a as i32 * weight_a + b as i32 * weight_b) / 16) as u32) & 0x1FF;
    if c & 0x0000_0100 != 0 {
        c = 0x0000_00FF;
    }

    let a = color_a & 0xFF00;
    let b = color_b & 0xFF00;
    c |= ((((a as i32) * weight_a + (b as i32) * weight_b) / 16) as u32) & 0x1_FF00;
    if c & 0x0001_0000 != 0 {
        c = (c & 0x0000_00FF) | 0x0000_FF00;
    }

    let a = color_a & 0xFF_0000;
    let b = color_b & 0xFF_0000;
    c |= ((((a as i32) * weight_a + (b as i32) * weight_b) / 16) as u32) & 0x1FF_0000;
    if c & 0x0100_0000 != 0 {
        c = (c & 0x0000_FFFF) | 0x00FF_0000;
    }
    c
}

/// `_brighten`.
#[must_use]
pub const fn brighten(color: u32, y: i32) -> u32 {
    let mut c = 0;
    let a = color & 0xFF;
    c |= (a as i32 + (((0xFF - a) as i32) * y) / 16) as u32 & 0xFF;

    let a = color & 0xFF00;
    c |= (a as i32 + (((0xFF00 - a) as i32) * y) / 16) as u32 & 0xFF00;

    let a = color & 0xFF_0000;
    c |= (a as i32 + (((0xFF_0000 - a) as i32) * y) / 16) as u32 & 0xFF_0000;
    c
}

/// `_darken`.
#[must_use]
pub const fn darken(color: u32, y: i32) -> u32 {
    let mut c = 0;
    let a = color & 0xFF;
    c |= (a as i32 - ((a as i32 * y) / 16)) as u32 & 0xFF;

    let a = color & 0xFF00;
    c |= (a as i32 - ((a as i32 * y) / 16)) as u32 & 0xFF00;

    let a = color & 0xFF_0000;
    c |= (a as i32 - ((a as i32 * y) / 16)) as u32 & 0xFF_0000;
    c
}
