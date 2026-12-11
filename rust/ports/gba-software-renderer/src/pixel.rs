//! Pixel compositing primitives, ported from `software-private.h` and the per-mode
//! `COMPOSITE_*` / `BACKGROUND_DRAW_PIXEL_*` macros.

use crate::Renderer;
use crate::renderer::{FLAG_IS_BACKGROUND, FLAG_OBJWIN, FLAG_REBLEND, FLAG_TARGET_1, FLAG_TARGET_2};

/// Which of the four palette tables a pixel fetch reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Palette {
    Normal,
    Variant,
    Highlight,
    HighlightVariant,
}

/// The per-background state the `COMPOSITE_*` macros close over.
pub(crate) struct CompositeCtx {
    pub flags: u32,
    pub objwin_flags: u32,
    pub objwin_only: bool,
    pub objwin_force_enable: bool,
    pub palette: Palette,
    pub objwin_palette: Palette,
    pub objwin_slow: bool,
}

/// `_compositeBlendObjwin`.
fn composite_blend_objwin(
    blda: u16,
    bldb: u16,
    pixel: &mut u32,
    color: u32,
    current: u32,
) {
    let color = if color >= current {
        if current & FLAG_TARGET_1 != 0 && color & FLAG_TARGET_2 != 0 {
            crate::color::mix5bit(blda as i32, current, bldb as i32, color)
        } else {
            current & (0x00FF_FFFF | FLAG_REBLEND | FLAG_OBJWIN)
        }
    } else {
        (color & !FLAG_TARGET_2) | (current & FLAG_OBJWIN)
    };
    *pixel = color;
}

/// `_compositeBlendNoObjwin`.
fn composite_blend_no_objwin(blda: u16, bldb: u16, pixel: &mut u32, color: u32, current: u32) {
    let color = if color >= current {
        if current & FLAG_TARGET_1 != 0 && color & FLAG_TARGET_2 != 0 {
            crate::color::mix5bit(blda as i32, current, bldb as i32, color)
        } else {
            current & (0x00FF_FFFF | FLAG_REBLEND | FLAG_OBJWIN)
        }
    } else {
        color & !FLAG_TARGET_2
    };
    *pixel = color;
}

/// `_compositeNoBlendObjwin`.
fn composite_no_blend_objwin(pixel: &mut u32, color: u32, current: u32) {
    *pixel = if color < current {
        color | (current & FLAG_OBJWIN)
    } else {
        current & (0x00FF_FFFF | FLAG_REBLEND | FLAG_OBJWIN)
    };
}

/// `_compositeNoBlendNoObjwin`.
fn composite_no_blend_no_objwin(pixel: &mut u32, color: u32, current: u32) {
    *pixel = if color >= current {
        current & (0x00FF_FFFF | FLAG_REBLEND | FLAG_OBJWIN)
    } else {
        color
    };
}

fn composite(
    objwin: bool,
    blend: bool,
    blda: u16,
    bldb: u16,
    pixel: &mut u32,
    color: u32,
    current: u32,
) {
    match (blend, objwin) {
        (true, true) => composite_blend_objwin(blda, bldb, pixel, color, current),
        (true, false) => composite_blend_no_objwin(blda, bldb, pixel, color, current),
        (false, true) => composite_no_blend_objwin(pixel, color, current),
        (false, false) => composite_no_blend_no_objwin(pixel, color, current),
    }
}

/// `BACKGROUND_DRAW_PIXEL_16` including the `COMPOSITE_16_*` body.
pub(crate) fn background_pixel_16(
    renderer: &mut Renderer,
    ctx: &CompositeCtx,
    index: usize,
    palette_data: u32,
    pixel_data: u32,
) {
    if pixel_data == 0 {
        return;
    }
    let current = renderer.row[index];
    if !crate::renderer::is_writable(current) {
        return;
    }
    let palette_index = (palette_data | pixel_data) as usize;
    let blda = renderer.blda;
    let bldb = renderer.bldb;
    let blend = ctx.flags & FLAG_TARGET_2 != 0;

    if ctx.objwin_slow {
        if !(ctx.objwin_force_enable || ((current & FLAG_OBJWIN) == 0) == ctx.objwin_only) {
            return;
        }
        let (color, merged_flags) = if current & FLAG_OBJWIN != 0 {
            (renderer.palette(ctx.objwin_palette, palette_index), ctx.objwin_flags)
        } else if (current & (FLAG_IS_BACKGROUND | FLAG_REBLEND)) == FLAG_REBLEND {
            (renderer.palette(Palette::Normal, palette_index), ctx.flags)
        } else {
            (renderer.palette(ctx.palette, palette_index), ctx.flags)
        };
        composite(
            true,
            blend,
            blda,
            bldb,
            &mut renderer.row[index],
            color | merged_flags,
            current,
        );
    } else {
        let color = if (current & (FLAG_IS_BACKGROUND | FLAG_REBLEND)) == FLAG_REBLEND {
            renderer.palette(Palette::Normal, palette_index)
        } else {
            renderer.palette(ctx.palette, palette_index)
        };
        composite(
            false,
            blend,
            blda,
            bldb,
            &mut renderer.row[index],
            color | ctx.flags,
            current,
        );
    }
}

/// `BACKGROUND_DRAW_PIXEL_256` including the `COMPOSITE_256_*` body.
pub(crate) fn background_pixel_256(
    renderer: &mut Renderer,
    ctx: &CompositeCtx,
    index: usize,
    pixel_data: u32,
) {
    if pixel_data == 0 {
        return;
    }
    let current = renderer.row[index];
    if !crate::renderer::is_writable(current) {
        return;
    }
    let palette_index = pixel_data as usize;
    let blda = renderer.blda;
    let bldb = renderer.bldb;
    let blend = ctx.flags & FLAG_TARGET_2 != 0;

    if ctx.objwin_slow {
        if !(ctx.objwin_force_enable || ((current & FLAG_OBJWIN) == 0) == ctx.objwin_only) {
            return;
        }
        let (color, merged_flags) = if current & FLAG_OBJWIN != 0 {
            (renderer.palette(ctx.objwin_palette, palette_index), ctx.objwin_flags)
        } else if (current & (FLAG_IS_BACKGROUND | FLAG_REBLEND)) == FLAG_REBLEND {
            (renderer.palette(Palette::Normal, palette_index), ctx.flags)
        } else {
            (renderer.palette(ctx.palette, palette_index), ctx.flags)
        };
        composite(
            true,
            blend,
            blda,
            bldb,
            &mut renderer.row[index],
            color | merged_flags,
            current,
        );
    } else {
        let color = if (current & (FLAG_IS_BACKGROUND | FLAG_REBLEND)) == FLAG_REBLEND {
            renderer.palette(Palette::Normal, palette_index)
        } else {
            renderer.palette(ctx.palette, palette_index)
        };
        composite(
            false,
            blend,
            blda,
            bldb,
            &mut renderer.row[index],
            color | ctx.flags,
            current,
        );
    }
}

/// `_compositeBlendObjwin` exposed to the sprite postprocessor.
pub(crate) fn blend_objwin(blda: u16, bldb: u16, pixel: &mut u32, color: u32, current: u32) {
    composite_blend_objwin(blda, bldb, pixel, color, current);
}

/// `_compositeBlendNoObjwin` exposed to the sprite postprocessor.
pub(crate) fn blend_no_objwin(blda: u16, bldb: u16, pixel: &mut u32, color: u32, current: u32) {
    composite_blend_no_objwin(blda, bldb, pixel, color, current);
}

