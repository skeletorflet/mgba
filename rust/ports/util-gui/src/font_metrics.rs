//! Port of `src/util/gui/font-metrics.c` and the text measurement half of
//! `src/util/gui/font.c`.
//!
//! The tables are the bitmap-font metrics every platform backend shares. The Switch and Wii
//! backends render them at 2x, with a 24 pixel line height; [`GLYPH_SCALE`] and
//! [`GLYPH_HEIGHT`] pin the same geometry so menu layout is reproducible without a platform.
//!
//! Measurements mirror `GUIFontSpanCountWidth`: `\u{1}` followed by a byte below `GUI_ICON_MAX`
//! contributes the icon width, and every other codepoint contributes a glyph advance. The
//! `util-image` [`Size`] type is reused for icon metrics so callers share one geometry type.

use util_image::Size;

use crate::GuiIcon;

include!(concat!(env!("OUT_DIR"), "/font_metrics_tables.rs"));

/// `GLYPH_HEIGHT` from the bitmap backends.
pub const GLYPH_HEIGHT: u32 = 24;

/// Scale applied to the bitmap metric tables (`2` in the Switch/Wii backends).
pub const GLYPH_SCALE: i32 = 2;

/// `struct GUIFontGlyphMetric.padding`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Padding {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// `struct GUIFontGlyphMetric`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GlyphMetric {
    pub width: i32,
    pub height: i32,
    pub padding: Padding,
}

/// `struct GUIIconMetric`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IconMetric {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// `GUIFontHeight` from the bitmap backends.
pub const fn font_height() -> u32 {
    GLYPH_HEIGHT
}

/// `GUIFontGlyphWidth` from the bitmap backends.
pub fn glyph_width(glyph: u32) -> u32 {
    let glyph = if glyph > 0x7F { u32::from(b'?') } else { glyph };
    (DEFAULT_GLYPH_METRICS[glyph as usize].width * GLYPH_SCALE) as u32
}

/// `GUIFontIconMetrics` from the bitmap backends.
pub fn icon_metrics(icon: GuiIcon) -> Size {
    let metric = DEFAULT_ICON_METRICS[icon.index() as usize];
    Size {
        width: metric.width * GLYPH_SCALE,
        height: metric.height * GLYPH_SCALE,
    }
}

/// `GUIFontIconMetrics` for a raw index; values at or past `GUI_ICON_MAX` have zero size.
pub fn icon_metrics_index(index: u32) -> Size {
    GuiIcon::from_index(index).map_or(Size::default(), icon_metrics)
}

/// `GUIFontSpanWidth` over the default metrics.
pub fn span_width(text: &str) -> u32 {
    span_count_width(text, text.len())
}

/// `GUIFontSpanCountWidth` over the default metrics.
pub fn span_count_width(text: &str, len: usize) -> u32 {
    measure(text, len, &glyph_width, &|icon| {
        icon_metrics_index(icon).width as u32
    })
}

/// Measures a span with caller-provided glyph and icon advances.
pub(crate) fn measure(
    text: &str,
    len: usize,
    glyph_width: &dyn Fn(u32) -> u32,
    icon_width: &dyn Fn(u32) -> u32,
) -> u32 {
    let bytes = text.as_bytes();
    let limit = len.min(bytes.len());
    let mut position = 0;
    let mut width = 0;
    while position < limit {
        let character = decode_utf8(bytes, &mut position, limit);
        if character == 1 {
            let icon = decode_utf8(bytes, &mut position, limit);
            if icon < GuiIcon::COUNT {
                width += icon_width(icon);
            }
        } else {
            width += glyph_width(character);
        }
    }
    width
}

/// Decodes one UTF-8 codepoint, following `utf8Char`.
///
/// `limit` is the remaining byte count the C caller would track separately; reading stops there
/// and returns `0`, which is also what the C helper does when its length reaches zero.
pub(crate) fn decode_utf8(bytes: &[u8], position: &mut usize, limit: usize) -> u32 {
    if *position >= limit || *position >= bytes.len() {
        return 0;
    }
    let byte = bytes[*position];
    *position += 1;
    if byte & 0x80 == 0 {
        return u32::from(byte);
    }

    let count: usize = match byte {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return 0xFFFD,
    };
    let mask: u8 = match count {
        2 => 0x1F,
        3 => 0x0F,
        _ => 0x07,
    };
    let mut character = u32::from(byte & mask);
    if limit.saturating_sub(*position) + 1 < count {
        *position = limit;
        return 0xFFFD;
    }
    for _ in 1..count {
        if *position >= limit || *position >= bytes.len() {
            *position = limit;
            return 0xFFFD;
        }
        let continuation = bytes[*position];
        *position += 1;
        if continuation & 0xC0 != 0x80 {
            return 0;
        }
        character = (character << 6) | u32::from(continuation & 0x3F);
    }
    character
}
