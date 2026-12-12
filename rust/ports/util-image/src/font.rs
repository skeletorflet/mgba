//! Font loading, metrics and text drawing.
//!
//! The C implementation (`src/util/image/font.c`) is gated on FreeType, which is not part of this
//! repository or the Windows toolchain, so this module renders through [`ab_glyph`] instead. The
//! public shapes match the C API: sizes are in 1/64 point (`mFONT_FRACT_BITS`), metrics are 1/64
//! pixel fixed point, and alignment values match `enum mAlignment`.
//!
//! Rasterization is not byte-identical to FreeType's hinting and coverage; callers that only need
//! layout get the same advance/box semantics, and rendered text is a faithful coverage mask.

use std::error::Error;
use std::fmt;
use std::path::Path;

use ab_glyph::{Font as _, FontVec, Glyph, PxScale, PxScaleFont, ScaleFont, point};

use crate::geometry::Size;
use crate::painter::Painter;

/// `mFONT_FRACT_BITS`: sizes and metrics use 26.6 fixed point.
pub const FONT_FRACT_BITS: u32 = 6;

/// Screen resolution the C implementation passes to `FT_Set_Char_Size`.
const DPI: f32 = 100.0;

/// Metrics of one line, matching `struct mTextRunMetrics` (1/64 pixel units).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextRunMetrics {
    pub height: i32,
    pub baseline: i32,
    pub width: i32,
}

/// Text alignment, matching `enum mAlignment`.
///
/// The C enum doubles as a bit mask: combine a horizontal and a vertical alignment with
/// [`Alignment::or`]. A vertical value of 0 (e.g. [`Alignment::LEFT`] alone) means bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Alignment(pub u32);

impl Alignment {
    pub const LEFT: Self = Self(0x01);
    pub const HCENTER: Self = Self(0x02);
    pub const RIGHT: Self = Self(0x03);

    pub const TOP: Self = Self(0x10);
    pub const VCENTER: Self = Self(0x20);
    pub const BOTTOM: Self = Self(0x30);
    pub const BASELINE: Self = Self(0x40);

    pub const HORIZONTAL_MASK: u32 = 0x03;
    pub const VERTICAL_MASK: u32 = 0x70;

    pub const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn horizontal(self) -> u32 {
        self.0 & Self::HORIZONTAL_MASK
    }

    pub const fn vertical(self) -> u32 {
        self.0 & Self::VERTICAL_MASK
    }
}

impl Default for Alignment {
    fn default() -> Self {
        Self::LEFT
    }
}

impl std::ops::BitOr for Alignment {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// Font loading failures.
#[derive(Debug)]
pub enum FontError {
    Io(std::io::Error),
    InvalidFont,
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "could not read font: {error}"),
            Self::InvalidFont => f.write_str("invalid font data"),
        }
    }
}

impl Error for FontError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::InvalidFont => None,
        }
    }
}

impl From<std::io::Error> for FontError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// A loaded font, matching `struct mFont`.
pub struct Font {
    face: FontVec,
    em_height: u32,
}

impl Font {
    /// Loads a font file, mirroring `mFontOpen`.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, FontError> {
        Self::from_bytes(std::fs::read(path)?)
    }

    /// Loads font data from memory, mirroring `mFontOpenVF` over a mapped VFile.
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, FontError> {
        let face = FontVec::try_from_vec(data).map_err(|_| FontError::InvalidFont)?;
        Ok(Self {
            face,
            em_height: 8 << FONT_FRACT_BITS,
        })
    }

    /// Current em size in 1/64 point, mirroring `mFontSize`.
    pub fn size(&self) -> u32 {
        self.em_height
    }

    /// Sets the em size in 1/64 point, mirroring `mFontSetSize`.
    ///
    /// The C function uses `FT_Set_Char_Size` at 100 DPI; this port computes the equivalent
    /// pixel scale from the font's ascent/descent and units per em.
    pub fn set_size(&mut self, pt: u32) {
        self.em_height = pt;
    }

    fn px_scale(&self) -> PxScale {
        let pt = self.em_height as f32 / (1u32 << FONT_FRACT_BITS) as f32;
        let px_per_em = pt * DPI / 72.0;
        let height = self.face.height_unscaled();
        let units_per_em = self.face.units_per_em().unwrap_or(1000.0);
        PxScale::from(px_per_em * height / units_per_em)
    }

    fn scaled(&self) -> PxScaleFont<&FontVec> {
        self.face.as_scaled(self.px_scale())
    }

    fn ascender_fixed(&self) -> i64 {
        (f64::from(self.scaled().ascent()) * f64::from(1u32 << FONT_FRACT_BITS)) as i64
    }

    fn line_advance_fixed(&self) -> i64 {
        let scaled = self.scaled();
        (f64::from(scaled.height() + scaled.line_gap()) * f64::from(1u32 << FONT_FRACT_BITS)) as i64
    }

    /// Width of `text` up to its first newline, in 1/64 pixel units.
    pub fn span_width(&self, text: &str) -> i32 {
        self.run_metrics(text).1.width
    }

    /// Measures one line, mirroring `mFontRunMetrics`.
    ///
    /// Returns the text after the first newline (without the newline), or `None` for the last
    /// line. Width is measured up to the newline, like the C function.
    pub fn run_metrics<'a>(&self, text: &'a str) -> (Option<&'a str>, TextRunMetrics) {
        let scaled = self.scaled();
        let ascent = f64::from(scaled.ascent());
        let descent = f64::from(scaled.descent());
        let fixed = f64::from(1u32 << FONT_FRACT_BITS);
        let height = ((ascent - descent) * fixed) as i32;
        let baseline = (-descent * fixed) as i32;

        let mut width = 0i64;
        let mut last: Option<ab_glyph::GlyphId> = None;
        for (index, character) in text.char_indices() {
            if character == '\n' {
                return (
                    Some(&text[index + character.len_utf8()..]),
                    TextRunMetrics {
                        height,
                        baseline,
                        width: width as i32,
                    },
                );
            }
            let id = scaled.glyph_id(character);
            if let Some(previous) = last {
                width += (f64::from(scaled.kern(previous, id)) * fixed) as i64;
            }
            width += (f64::from(scaled.h_advance(id)) * fixed) as i64;
            last = Some(id);
        }
        (
            None,
            TextRunMetrics {
                height,
                baseline,
                width: width as i32,
            },
        )
    }

    /// Measures a multi-line text box, mirroring `mFontTextBoxSize`.
    ///
    /// A trailing newline measures the empty line after it, matching the do/while in C.
    pub fn text_box_size(&self, text: &str, line_spacing: i32) -> Size {
        let mut width = 0;
        let mut height = 0;
        let mut rest = Some(text);
        loop {
            let current = rest.expect("loop only continues with a remainder");
            let (next, metrics) = self.run_metrics(current);
            width = width.max(metrics.width);
            height += metrics.height + line_spacing;
            match next {
                Some(next) => rest = Some(next),
                None => break,
            }
        }
        Size { width, height }
    }

    fn draw_text_run<'a>(
        &self,
        painter: &mut Painter<'_>,
        text: &'a str,
        x: i64,
        y: i64,
        alignment: Alignment,
        stroke: bool,
    ) -> Option<&'a str> {
        let scaled = self.scaled();
        let metrics = self.run_metrics(text).1;
        let mut x = match alignment.horizontal() {
            value if value == Alignment::HCENTER.0 => x - i64::from(metrics.width >> 1),
            value if value == Alignment::RIGHT.0 => x - i64::from(metrics.width),
            _ => x,
        };
        let mut last: Option<ab_glyph::GlyphId> = None;
        let fixed = f64::from(1u32 << FONT_FRACT_BITS);

        for (index, character) in text.char_indices() {
            if character == '\n' {
                return Some(&text[index + character.len_utf8()..]);
            }
            let id = scaled.glyph_id(character);
            if let Some(previous) = last {
                x += (f64::from(scaled.kern(previous, id)) * fixed) as i64;
            }
            let glyph = Glyph {
                id,
                scale: scaled.scale,
                position: point(0.0, 0.0),
            };
            let Some(outlined) = scaled.outline_glyph(glyph) else {
                last = None;
                continue;
            };
            let bounds = outlined.px_bounds();
            let left = bounds.min.x.floor() as i64;
            let top = bounds.min.y.floor() as i64;
            let width = bounds.width() as u32;
            let height = bounds.height() as u32;
            if width != 0 && height != 0 {
                let mut mask = vec![0u8; (width * height) as usize];
                outlined.draw(|dx, dy, coverage| {
                    let index = dy as usize * width as usize + dx as usize;
                    mask[index] = (coverage * 255.0).round().clamp(0.0, 255.0) as u8;
                });
                if let Some(mask) = crate::image::Image::from_parts(
                    width,
                    height,
                    width,
                    crate::format::ColorFormat::L8,
                    mask,
                    None,
                    0,
                ) {
                    let origin_x = (x >> FONT_FRACT_BITS) + left;
                    let origin_y = (y >> FONT_FRACT_BITS) + top;
                    if stroke {
                        let radius = i64::from(painter.stroke_width);
                        for dy in -radius..=radius {
                            for dx in -radius..=radius {
                                if dx * dx + dy * dy > radius * radius {
                                    continue;
                                }
                                painter.draw_mask(
                                    &mask,
                                    (origin_x + dx) as i32,
                                    (origin_y + dy) as i32,
                                );
                            }
                        }
                    } else {
                        painter.draw_mask(&mask, origin_x as i32, origin_y as i32);
                    }
                }
            }
            x += (f64::from(scaled.h_advance(id)) * fixed) as i64;
            last = Some(id);
        }
        None
    }
}

impl Painter<'_> {
    pub(crate) fn font_draw_text(&mut self, text: &str, x: i32, y: i32, alignment: Alignment) {
        let Some(font) = self.font else {
            return;
        };
        let size = font.text_box_size(text, 0);
        let x = i64::from(x) << FONT_FRACT_BITS;
        let mut y = i64::from(y) << FONT_FRACT_BITS;
        let ascender = font.ascender_fixed();
        match alignment.vertical() {
            value if value == Alignment::TOP.0 => y += ascender,
            value if value == Alignment::BASELINE.0 => {}
            value if value == Alignment::VCENTER.0 => {
                y += ascender - i64::from(size.height / 2);
            }
            _ => y += ascender - i64::from(size.height),
        }

        if self.stroke_width != 0 {
            let fill_color = self.fill_color;
            self.fill_color = self.stroke_color;
            let mut line_y = y;
            let mut rest = text;
            while let Some(next) = font.draw_text_run(
                self,
                rest,
                x + i64::from(self.stroke_width),
                line_y,
                alignment,
                true,
            ) {
                rest = next;
                line_y += font.line_advance_fixed();
            }
            self.fill_color = fill_color;
        }

        let mut line_y = y;
        let mut rest = text;
        while let Some(next) = font.draw_text_run(self, rest, x, line_y, alignment, false) {
            rest = next;
            line_y += font.line_advance_fixed();
        }
    }
}
