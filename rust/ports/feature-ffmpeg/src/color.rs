//! mGBA colour formats and their FFmpeg pixel-format equivalents.

use ffmpeg_sys_next::AVPixelFormat;

/// Picks the little- or big-endian variant, like FFmpeg's `AV_PIX_FMT_NE`.
const fn native(little: AVPixelFormat, big: AVPixelFormat) -> AVPixelFormat {
    if cfg!(target_endian = "little") {
        little
    } else {
        big
    }
}

pub(crate) const fn rgb555() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_RGB555LE,
        AVPixelFormat::AV_PIX_FMT_RGB555BE,
    )
}

pub(crate) const fn bgr555() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_BGR555LE,
        AVPixelFormat::AV_PIX_FMT_BGR555BE,
    )
}

pub(crate) const fn rgb565() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_RGB565LE,
        AVPixelFormat::AV_PIX_FMT_RGB565BE,
    )
}

pub(crate) const fn bgr565() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_BGR565LE,
        AVPixelFormat::AV_PIX_FMT_BGR565BE,
    )
}

/// `AV_PIX_FMT_RGB32`: `NE(ARGB, BGRA)`.
pub(crate) const fn rgb32() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_BGRA,
        AVPixelFormat::AV_PIX_FMT_ARGB,
    )
}

/// `AV_PIX_FMT_BGR32`: `NE(ABGR, RGBA)`.
pub(crate) const fn bgr32() -> AVPixelFormat {
    native(
        AVPixelFormat::AV_PIX_FMT_RGBA,
        AVPixelFormat::AV_PIX_FMT_ABGR,
    )
}

/// The `mColorFormat` values that have a direct FFmpeg pixel format.
///
/// The names and mapping match `mColorFormatToFFmpegPixFmt` in
/// `src/feature/ffmpeg/ffmpeg-common.h`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorFormat {
    /// `mCOLOR_XRGB8`: X in the high byte, then R, G, B.
    Xrgb8,
    /// `mCOLOR_XBGR8`: X in the high byte, then B, G, R.
    Xbgr8,
    /// `mCOLOR_RGBX8`: R, G, B, then X in the low byte.
    Rgbx8,
    /// `mCOLOR_BGRX8`: B, G, R, then X in the low byte.
    Bgrx8,
    /// `mCOLOR_ARGB8`: A, R, G, B.
    Argb8,
    /// `mCOLOR_ABGR8`: A, B, G, R.
    Abgr8,
    /// `mCOLOR_RGBA8`: R, G, B, A.
    Rgba8,
    /// `mCOLOR_BGRA8`: B, G, R, A.
    Bgra8,
    /// `mCOLOR_RGB5`: 5 bits per channel, RGB555.
    Rgb5,
    /// `mCOLOR_BGR5`: 5 bits per channel, BGR555.
    Bgr5,
    /// `mCOLOR_RGB565`: 5/6/5 bits, RGB565.
    Rgb565,
    /// `mCOLOR_BGR565`: 5/6/5 bits, BGR565.
    Bgr565,
    /// `mCOLOR_RGB8`: packed 24-bit RGB.
    Rgb8,
    /// `mCOLOR_BGR8`: packed 24-bit BGR.
    Bgr8,
    /// `mCOLOR_L8`: 8-bit luminance.
    L8,
}

impl ColorFormat {
    /// Number of bytes per pixel, matching `mColorFormatBytes` in mGBA.
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgb5 | Self::Bgr5 | Self::Rgb565 | Self::Bgr565 => 2,
            Self::Rgb8 | Self::Bgr8 => 3,
            Self::L8 => 1,
            Self::Xrgb8
            | Self::Xbgr8
            | Self::Rgbx8
            | Self::Bgrx8
            | Self::Argb8
            | Self::Abgr8
            | Self::Rgba8
            | Self::Bgra8 => 4,
        }
    }

    /// The FFmpeg pixel format used by the C original.
    #[must_use]
    pub const fn pixel_format(self) -> AVPixelFormat {
        match self {
            Self::Xrgb8 => AVPixelFormat::AV_PIX_FMT_0RGB,
            Self::Xbgr8 => AVPixelFormat::AV_PIX_FMT_0BGR,
            Self::Rgbx8 => AVPixelFormat::AV_PIX_FMT_RGB0,
            Self::Bgrx8 => AVPixelFormat::AV_PIX_FMT_BGR0,
            Self::Argb8 => AVPixelFormat::AV_PIX_FMT_ARGB,
            Self::Abgr8 => AVPixelFormat::AV_PIX_FMT_ABGR,
            Self::Rgba8 => AVPixelFormat::AV_PIX_FMT_RGBA,
            Self::Bgra8 => AVPixelFormat::AV_PIX_FMT_BGRA,
            Self::Rgb5 => rgb555(),
            Self::Bgr5 => bgr555(),
            Self::Rgb565 => rgb565(),
            Self::Bgr565 => bgr565(),
            Self::Rgb8 => AVPixelFormat::AV_PIX_FMT_RGB24,
            Self::Bgr8 => AVPixelFormat::AV_PIX_FMT_BGR24,
            Self::L8 => AVPixelFormat::AV_PIX_FMT_GRAY8,
        }
    }
}
