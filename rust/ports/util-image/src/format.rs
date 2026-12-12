//! Color formats and the color conversion primitives from `include/mgba-util/image.h`.
//!
//! The numeric values match `enum mColorFormat`; [`ColorFormat::Any`] keeps the C sentinel of
//! `-1`. Colors are little-endian packed, so e.g. `ColorFormat::Rgba8` stores the bytes
//! `R, G, B, A` in memory and represents them as `A << 24 | B << 16 | G << 8 | R`.

/// Pixel layout of an [`Image`](crate::Image), matching `enum mColorFormat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ColorFormat {
    Xbgr8 = 0x00001,
    Xrgb8 = 0x00002,
    Bgrx8 = 0x00004,
    Rgbx8 = 0x00008,
    Abgr8 = 0x00010,
    Argb8 = 0x00020,
    Bgra8 = 0x00040,
    Rgba8 = 0x00080,
    Rgb5 = 0x00100,
    Bgr5 = 0x00200,
    Rgb565 = 0x00400,
    Bgr565 = 0x00800,
    Argb5 = 0x01000,
    Abgr5 = 0x02000,
    Rgba5 = 0x04000,
    Bgra5 = 0x08000,
    Rgb8 = 0x10000,
    Bgr8 = 0x20000,
    L8 = 0x40000,
    Pal8 = 0x80000,
    /// `mCOLOR_ANY`: only valid where a format is still to be chosen.
    Any = -1,
}

impl ColorFormat {
    /// Bytes per pixel, mirroring `mColorFormatBytes`.
    pub const fn bytes(self) -> usize {
        match self {
            Self::Xbgr8
            | Self::Xrgb8
            | Self::Bgrx8
            | Self::Rgbx8
            | Self::Abgr8
            | Self::Argb8
            | Self::Bgra8
            | Self::Rgba8 => 4,
            Self::Rgb5
            | Self::Bgr5
            | Self::Rgb565
            | Self::Bgr565
            | Self::Argb5
            | Self::Abgr5
            | Self::Rgba5
            | Self::Bgra5 => 2,
            Self::Rgb8 | Self::Bgr8 => 3,
            Self::L8 | Self::Pal8 => 1,
            Self::Any => 0,
        }
    }

    /// Whether the format carries an alpha channel, mirroring `mColorFormatHasAlpha`.
    pub const fn has_alpha(self) -> bool {
        match self {
            Self::Xbgr8
            | Self::Xrgb8
            | Self::Bgrx8
            | Self::Rgbx8
            | Self::Rgb5
            | Self::Bgr5
            | Self::Rgb565
            | Self::Bgr565
            | Self::Rgb8
            | Self::Bgr8
            | Self::L8 => false,
            Self::Abgr8
            | Self::Argb8
            | Self::Bgra8
            | Self::Rgba8
            | Self::Argb5
            | Self::Abgr5
            | Self::Rgba5
            | Self::Bgra5
            | Self::Pal8 => true,
            Self::Any => false,
        }
    }

    /// Converts a raw `mColorFormat` value, returning `None` for values the C enum cannot hold.
    pub const fn from_raw(raw: i32) -> Option<Self> {
        Some(match raw {
            0x00001 => Self::Xbgr8,
            0x00002 => Self::Xrgb8,
            0x00004 => Self::Bgrx8,
            0x00008 => Self::Rgbx8,
            0x00010 => Self::Abgr8,
            0x00020 => Self::Argb8,
            0x00040 => Self::Bgra8,
            0x00080 => Self::Rgba8,
            0x00100 => Self::Rgb5,
            0x00200 => Self::Bgr5,
            0x00400 => Self::Rgb565,
            0x00800 => Self::Bgr565,
            0x01000 => Self::Argb5,
            0x02000 => Self::Abgr5,
            0x04000 => Self::Rgba5,
            0x08000 => Self::Bgra5,
            0x10000 => Self::Rgb8,
            0x20000 => Self::Bgr8,
            0x40000 => Self::L8,
            0x80000 => Self::Pal8,
            -1 => Self::Any,
            _ => return None,
        })
    }
}

/// `M_R8`: 5-bit channel to 8-bit, by replicating the top bits.
pub const fn r8(color: u16) -> u8 {
    ((((color & 0x1F) as u32) * 0x21) >> 2) as u8
}

/// `M_G8`.
pub const fn g8(color: u16) -> u8 {
    (((((color >> 5) & 0x1F) as u32) * 0x21) >> 2) as u8
}

/// `M_B8`.
pub const fn b8(color: u16) -> u8 {
    (((((color >> 10) & 0x1F) as u32) * 0x21) >> 2) as u8
}

/// Converts a color between two formats, mirroring `mColorConvert`.
pub fn convert_color(color: u32, from: ColorFormat, to: ColorFormat) -> u32 {
    if from == to {
        return color;
    }

    let r;
    let g;
    let b;
    let mut a = 0xFFu32;

    match from {
        ColorFormat::Argb8 => {
            a = color >> 24;
            r = (color >> 16) & 0xFF;
            g = (color >> 8) & 0xFF;
            b = color & 0xFF;
        }
        ColorFormat::Xrgb8 | ColorFormat::Rgb8 => {
            r = (color >> 16) & 0xFF;
            g = (color >> 8) & 0xFF;
            b = color & 0xFF;
        }
        ColorFormat::Abgr8 => {
            a = color >> 24;
            b = (color >> 16) & 0xFF;
            g = (color >> 8) & 0xFF;
            r = color & 0xFF;
        }
        ColorFormat::Xbgr8 | ColorFormat::Bgr8 => {
            b = (color >> 16) & 0xFF;
            g = (color >> 8) & 0xFF;
            r = color & 0xFF;
        }
        ColorFormat::Rgba8 => {
            a = color & 0xFF;
            r = (color >> 24) & 0xFF;
            g = (color >> 16) & 0xFF;
            b = (color >> 8) & 0xFF;
        }
        ColorFormat::Rgbx8 => {
            r = (color >> 24) & 0xFF;
            g = (color >> 16) & 0xFF;
            b = (color >> 8) & 0xFF;
        }
        ColorFormat::Bgra8 => {
            a = color & 0xFF;
            b = (color >> 24) & 0xFF;
            g = (color >> 16) & 0xFF;
            r = (color >> 8) & 0xFF;
        }
        ColorFormat::Bgrx8 => {
            b = (color >> 24) & 0xFF;
            g = (color >> 16) & 0xFF;
            r = (color >> 8) & 0xFF;
        }
        ColorFormat::Argb5 => {
            a = (color >> 15) * 0xFF;
            r = (((color >> 10) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x1F) * 0x21) >> 2;
            b = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Rgb5 => {
            r = (((color >> 10) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x1F) * 0x21) >> 2;
            b = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Abgr5 => {
            a = (color >> 15) * 0xFF;
            b = (((color >> 10) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x1F) * 0x21) >> 2;
            r = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Bgr5 => {
            b = (((color >> 10) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x1F) * 0x21) >> 2;
            r = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Rgba5 => {
            a = (color & 1) * 0xFF;
            r = (((color >> 11) & 0x1F) * 0x21) >> 2;
            g = (((color >> 6) & 0x1F) * 0x21) >> 2;
            b = (((color >> 1) & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Bgra5 => {
            a = (color & 1) * 0xFF;
            b = (((color >> 11) & 0x1F) * 0x21) >> 2;
            g = (((color >> 6) & 0x1F) * 0x21) >> 2;
            r = (((color >> 1) & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Rgb565 => {
            r = (((color >> 11) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x3F) * 0x41) >> 4;
            b = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::Bgr565 => {
            b = (((color >> 11) & 0x1F) * 0x21) >> 2;
            g = (((color >> 5) & 0x3F) * 0x41) >> 4;
            r = ((color & 0x1F) * 0x21) >> 2;
        }
        ColorFormat::L8 => {
            r = color;
            g = color;
            b = color;
        }
        ColorFormat::Pal8 | ColorFormat::Any => return 0,
    }

    let mut color = 0u32;
    match to {
        ColorFormat::Xrgb8 => {
            color |= 0xFF << 24;
            color |= r << 16;
            color |= g << 8;
            color |= b;
        }
        ColorFormat::Argb8 => {
            color |= a << 24;
            color |= r << 16;
            color |= g << 8;
            color |= b;
        }
        ColorFormat::Rgb8 => {
            color |= r << 16;
            color |= g << 8;
            color |= b;
        }
        ColorFormat::Xbgr8 => {
            color |= 0xFF << 24;
            color |= b << 16;
            color |= g << 8;
            color |= r;
        }
        ColorFormat::Abgr8 => {
            color |= a << 24;
            color |= b << 16;
            color |= g << 8;
            color |= r;
        }
        ColorFormat::Bgr8 => {
            color |= b << 16;
            color |= g << 8;
            color |= r;
        }
        ColorFormat::Rgbx8 => {
            color |= 0xFF;
            color |= r << 24;
            color |= g << 16;
            color |= b << 8;
        }
        ColorFormat::Rgba8 => {
            color |= a;
            color |= r << 24;
            color |= g << 16;
            color |= b << 8;
        }
        ColorFormat::Bgrx8 => {
            color |= 0xFF;
            color |= b << 24;
            color |= g << 16;
            color |= r << 8;
        }
        ColorFormat::Bgra8 => {
            color |= a;
            color |= b << 24;
            color |= g << 16;
            color |= r << 8;
        }
        ColorFormat::Argb5 => {
            color |= u32::from(a != 0) << 15;
            color |= (r >> 3) << 10;
            color |= (g >> 3) << 5;
            color |= b >> 3;
        }
        ColorFormat::Rgb5 => {
            color |= (r >> 3) << 10;
            color |= (g >> 3) << 5;
            color |= b >> 3;
        }
        ColorFormat::Abgr5 => {
            color |= u32::from(a != 0) << 15;
            color |= (b >> 3) << 10;
            color |= (g >> 3) << 5;
            color |= r >> 3;
        }
        ColorFormat::Bgr5 => {
            color |= (b >> 3) << 10;
            color |= (g >> 3) << 5;
            color |= r >> 3;
        }
        ColorFormat::Rgba5 => {
            color |= u32::from(a != 0);
            color |= (r >> 3) << 11;
            color |= (g >> 3) << 6;
            color |= (b >> 3) << 1;
        }
        ColorFormat::Bgra5 => {
            color |= u32::from(a != 0);
            color |= (b >> 3) << 11;
            color |= (g >> 3) << 6;
            color |= (r >> 3) << 1;
        }
        ColorFormat::Rgb565 => {
            color |= (r >> 3) << 11;
            color |= (g >> 2) << 5;
            color |= b >> 3;
        }
        ColorFormat::Bgr565 => {
            color |= (b >> 3) << 11;
            color |= (g >> 2) << 5;
            color |= r >> 3;
        }
        ColorFormat::L8 => {
            // sRGB primaries in fixed point, fudged to saturate at 0xFFFF.
            color = (55 * r + 184 * g + 18 * b) >> 8;
        }
        ColorFormat::Pal8 | ColorFormat::Any => return 0,
    }
    color
}

/// Combines two premultiplied-style ARGB8 colors, mirroring `mColorMixARGB8`.
pub fn mix_argb8(color_a: u32, color_b: u32) -> u32 {
    let alpha_a = color_a >> 24;
    if alpha_a == 0 {
        return color_b;
    }
    let alpha_b = color_b >> 24;
    let alpha = alpha_a * 0xFF + alpha_b * (0xFF - alpha_a);

    let channel = |shift: u32| {
        let mut value = ((color_a >> shift) & 0xFF) * alpha_a * 0xFF;
        value += ((color_b >> shift) & 0xFF) * alpha_b * (0xFF - alpha_a);
        value /= alpha;
        if value > 0xFF { 0xFF } else { value }
    };

    let mut color = channel(0);
    color |= channel(8) << 8;
    color |= channel(16) << 16;
    let alpha = alpha / 0xFF;
    color |= if alpha > 0xFF { 0xFF } else { alpha } << 24;
    color
}

/// Multiplies two ARGB8 colors channel-wise, mirroring the painter's mask multiply.
pub(crate) fn multiply_argb8(color_a: u32, color_b: u32) -> u32 {
    let channel = |shift: u32| {
        let mut value = ((color_a >> shift) & 0xFF) * ((color_b >> shift) & 0xFF);
        value /= 0xFF;
        if value > 0xFF { 0xFF } else { value }
    };
    channel(0) | channel(8) << 8 | channel(16) << 16 | channel(24) << 24
}
