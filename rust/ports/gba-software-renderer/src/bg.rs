//! Background rasterizers for modes 0-5, ported from `software-mode0.c` and
//! `software-bg.c`.

use crate::color::{brighten, darken, from_555};
use crate::pixel::{
    CompositeCtx, Palette, background_pixel_16, background_pixel_256, blend_no_objwin,
    blend_objwin,
};
use crate::registers as reg;
use crate::renderer::{
    Background, BlendEffect, FLAG_OBJWIN, GBA_VIDEO_HORIZONTAL_PIXELS,
    GBA_VIDEO_VERTICAL_PIXELS, Renderer, RendererHost, is_writable, load16, load32, load32_be,
};

pub(crate) fn prepare_palettes(renderer: &Renderer, bg: &Background) -> (Palette, Palette, bool) {
    let highlight = renderer.highlight_amount != 0 && bg.highlight;
    let mut palette = if highlight {
        Palette::Highlight
    } else {
        Palette::Normal
    };
    let mut objwin_palette = if highlight {
        Palette::Highlight
    } else {
        Palette::Normal
    };
    if bg.variant {
        palette = if highlight {
            Palette::HighlightVariant
        } else {
            Palette::Variant
        };
    }
    let objwin_slow = reg::dispcnt_objwin_enable(renderer.dispcnt);
    if objwin_slow
        && bg.target1
        && reg::window_control_blend_enable(renderer.objwin.packed)
        && matches!(
            renderer.blend_effect,
            BlendEffect::Brighten | BlendEffect::Darken
        )
    {
        objwin_palette = Palette::Variant;
        if highlight {
            palette = Palette::HighlightVariant;
        }
    }
    (palette, objwin_palette, objwin_slow)
}

fn composite_ctx(renderer: &Renderer, bg: &Background) -> CompositeCtx {
    let (palette, objwin_palette, objwin_slow) = prepare_palettes(renderer, bg);
    CompositeCtx {
        flags: bg.flags,
        objwin_flags: bg.objwin_flags,
        objwin_only: bg.objwin_only,
        objwin_force_enable: bg.objwin_force_enable,
        palette,
        objwin_palette,
        objwin_slow,
    }
}

fn map_tile(map: u16) -> u32 {
    u32::from(map & 0x03FF)
}

fn map_hflip(map: u16) -> bool {
    map & 0x0400 != 0
}

fn map_vflip(map: u16) -> bool {
    map & 0x0800 != 0
}

fn map_palette(map: u16) -> u32 {
    u32::from((map >> 12) & 0xF)
}

impl Renderer {
    fn text_select_character(
        bg: &Background,
        local_x: i32,
        y_base: u32,
        vram: &[u8],
    ) -> u16 {
        let mut x_base = (local_x as u32) & 0xF8;
        if bg.size & 1 != 0 {
            x_base += ((local_x as u32) & 0x100) << 5;
        }
        let screen_base = y_base + (x_base >> 3);
        load16(vram, (screen_base as usize) << 1)
    }

    fn mode0_local_y(in_y: i32, map: u16) -> i32 {
        let mut local_y = in_y & 7;
        if map_vflip(map) {
            local_y = 7 - local_y;
        }
        local_y
    }

    fn mode0_draw16(
        &mut self,
        ctx: &CompositeCtx,
        index: usize,
        tile_data: &mut u32,
        palette_data: u32,
    ) {
        let pixel_data = *tile_data & 0xF;
        background_pixel_16(self, ctx, index, palette_data, pixel_data);
        *tile_data >>= 4;
    }

    fn mode0_draw256(&mut self, ctx: &CompositeCtx, index: usize, tile_data: &mut u32) {
        let pixel_data = *tile_data & 0xFF;
        background_pixel_256(self, ctx, index, pixel_data);
        *tile_data >>= 8;
    }

    /// `GBAVideoSoftwareRendererDrawBackgroundMode0`.
    pub(crate) fn draw_background_mode0<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        index: usize,
        y: i32,
    ) {
        let mut bg = self.bg[index];
        let vram = host.vram();
        let ctx = composite_ctx(self, &bg);

        let in_x = (self.start + i32::from(bg.x) - bg.offset_x) & 0x1FF;
        let mut length = self.end - self.start;
        let mut mosaic_y = y;
        if bg.mosaic {
            let mosaic_v = reg::mosaic_bg_v(self.mosaic) as i32 + 1;
            mosaic_y -= mosaic_y % mosaic_v;
        }
        let in_y = mosaic_y + i32::from(bg.y) - bg.offset_y;

        let mut y_base = (in_y as u32) & 0xF8;
        if bg.size == 2 {
            y_base += (in_y as u32) & 0x100;
        } else if bg.size == 3 {
            y_base += ((in_y as u32) & 0x100) << 1;
        }
        y_base = (bg.screen_base >> 1) + (y_base << 2);

        let bpp256 = bg.multipalette;

        let mut local_x = 0;
        for tile_x in 0..64 {
            let map_data = Self::text_select_character(&bg, local_x, y_base, vram);
            bg.map_cache[tile_x] = map_data;
            local_x += 8;
        }
        let y_cache = in_y >> 3;
        bg.y_cache = y_cache;

        let mut out_x = self.start;
        let tile_end = ((length + in_x) >> 3) - (in_x >> 3);

        let mosaic_h = reg::mosaic_bg_h(self.mosaic) as i32;
        if bg.mosaic && mosaic_h != 0 {
            let period = mosaic_h + 1;
            let mosaic_wait = (period - out_x + GBA_VIDEO_HORIZONTAL_PIXELS as i32 * period) % period;
            if bpp256 {
                self.mode0_mosaic256(&bg, &ctx, vram, y_base, in_x, in_y, out_x, period, mosaic_wait, length);
            } else {
                self.mode0_mosaic16(&bg, &ctx, vram, y_base, in_x, in_y, out_x, period, mosaic_wait, length);
            }
            self.bg[index] = bg;
            return;
        }

        let mut tile_x = 0i32;
        if in_x & 7 != 0 {
            let mod8 = in_x & 7;
            local_x = tile_x * 8 + in_x;
            let map_data = Self::text_select_character(&bg, local_x, y_base, vram);
            let local_y = Self::mode0_local_y(in_y, map_data);
            let mut end = out_x + 0x8 - mod8;
            if end > self.end {
                end = self.end;
            }
            if end <= out_x {
                self.bg[index] = bg;
                return;
            }
            if bpp256 {
                self.mode0_suffix256(&bg, &ctx, vram, map_data, local_y, out_x, end, in_x);
                out_x = end;
            } else {
                self.mode0_suffix16(&bg, &ctx, vram, map_data, local_y, out_x, end, mod8);
                out_x = end;
            }
            if tile_x < tile_end {
                tile_x += 1;
            } else if tile_x > tile_end {
                self.bg[index] = bg;
                return;
            }
            length -= end - self.start;
        }

        let mut pixel_index = out_x;
        let mut local_x_tiles = (tile_x * 8 + in_x) & 0x1FF;
        out_x += (tile_end - tile_x) * 8;

        if bpp256 {
            self.mode0_tiles256(
                &bg,
                &ctx,
                vram,
                &mut tile_x,
                tile_end,
                &mut local_x_tiles,
                in_y,
                &mut pixel_index,
            );
        } else {
            self.mode0_tiles16(
                &bg,
                &ctx,
                vram,
                &mut tile_x,
                tile_end,
                &mut local_x_tiles,
                in_y,
                &mut pixel_index,
            );
        }

        if length & 7 != 0 {
            let mod8 = length & 7;
            local_x = tile_x * 8 + in_x;
            let map_data = Self::text_select_character(&bg, local_x, y_base, vram);
            let local_y = Self::mode0_local_y(in_y, map_data);
            if bpp256 {
                if !self.mode0_prefix256(&bg, &ctx, vram, map_data, local_y, out_x, mod8) {
                    self.bg[index] = bg;
                    return;
                }
            } else {
                self.mode0_prefix16(&bg, &ctx, vram, map_data, local_y, out_x, mod8);
            }
        }

        self.bg[index] = bg;
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_suffix16(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        map_data: u16,
        local_y: i32,
        out_x: i32,
        end: i32,
        mod8: i32,
    ) {
        let char_base =
            bg.char_base + (map_tile(map_data) << 5) + ((local_y as u32) << 2);
        let palette_data = map_palette(map_data) << 4;
        let mut tile_data = load32(vram, char_base as usize);
        if !map_hflip(map_data) {
            tile_data >>= 4 * mod8;
            let mut ox = out_x;
            while ox < end {
                self.mode0_draw16(ctx, ox as usize, &mut tile_data, palette_data);
                ox += 1;
            }
        } else {
            let mut ox = end - 1;
            while ox >= self.start {
                self.mode0_draw16(ctx, ox as usize, &mut tile_data, palette_data);
                ox -= 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_suffix256(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        map_data: u16,
        local_y: i32,
        out_x: i32,
        end: i32,
        in_x: i32,
    ) {
        let char_base =
            bg.char_base + (map_tile(map_data) << 6) + ((local_y as u32) << 3);
        let end2 = end - 4;
        let mut tile_data;
        if !map_hflip(map_data) {
            let mut ox = out_x;
            let mut shift = in_x & 0x3;
            if char_base < 0x1_0000 && end2 > ox {
                tile_data = load32(vram, char_base as usize);
                tile_data >>= 8 * shift;
                shift = 0;
                while ox < end2 {
                    self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                    ox += 1;
                }
            }
            if char_base < 0x1_0000 {
                tile_data = load32(vram, char_base as usize + 4);
                tile_data >>= 8 * shift;
                while ox < end {
                    self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                    ox += 1;
                }
            }
        } else {
            let start = out_x;
            let mut ox = end - 1;
            let mut char_base = char_base;
            if char_base < 0x1_0000 && end2 > start {
                tile_data = load32(vram, char_base as usize);
                while ox >= end2 {
                    self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                    ox -= 1;
                }
                char_base += 4;
            }
            if char_base < 0x1_0000 {
                tile_data = load32(vram, char_base as usize);
                while ox >= self.start {
                    self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                    ox -= 1;
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_prefix16(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        map_data: u16,
        local_y: i32,
        mut out_x: i32,
        mod8: i32,
    ) {
        let char_base =
            bg.char_base + (map_tile(map_data) << 5) + ((local_y as u32) << 2);
        let mut tile_data = load32(vram, char_base as usize);
        let palette_data = map_palette(map_data) << 4;
        if !map_hflip(map_data) {
            if out_x < self.start {
                tile_data >>= 4 * (self.start - out_x) as u32;
                out_x = self.start;
            }
            while out_x < self.end {
                self.mode0_draw16(ctx, out_x as usize, &mut tile_data, palette_data);
                out_x += 1;
            }
        } else {
            tile_data >>= 4 * (0x8 - mod8) as u32;
            let end = (self.end - 8).max(-1);
            let mut ox = self.end - 1;
            while ox > end {
                self.mode0_draw16(ctx, ox as usize, &mut tile_data, palette_data);
                ox -= 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_prefix256(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        map_data: u16,
        local_y: i32,
        mut out_x: i32,
        mod8: i32,
    ) -> bool {
        let mut char_base =
            bg.char_base + (map_tile(map_data) << 6) + ((local_y as u32) << 3);
        if char_base >= 0x1_0000 {
            return false;
        }
        let end = mod8 - 4;
        let mut tile_data;
        if !map_hflip(map_data) {
            if end > 0 {
                tile_data = load32(vram, char_base as usize);
                while out_x < self.end - end {
                    self.mode0_draw256(ctx, out_x as usize, &mut tile_data);
                    out_x += 1;
                }
                char_base += 4;
            }
            tile_data = load32(vram, char_base as usize);
            while out_x < self.end {
                self.mode0_draw256(ctx, out_x as usize, &mut tile_data);
                out_x += 1;
            }
        } else {
            let mut shift = (8 - mod8) & 0x3;
            let start = out_x;
            let mut ox = self.end - 1;
            if end > 0 {
                tile_data = load32(vram, char_base as usize);
                tile_data >>= 8 * shift;
                while ox >= start + 4 {
                    self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                    ox -= 1;
                }
                shift = 0;
            }
            tile_data = load32(vram, char_base as usize + 4);
            tile_data >>= 8 * shift;
            while ox >= start {
                self.mode0_draw256(ctx, ox as usize, &mut tile_data);
                ox -= 1;
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_tiles16(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        tile_x: &mut i32,
        tile_end: i32,
        local_x: &mut i32,
        in_y: i32,
        pixel_index: &mut i32,
    ) {
        while *tile_x < tile_end {
            let map_data = bg.map_cache[((*local_x >> 3) & 0x3F) as usize];
            *local_x += 8;
            let local_y = Self::mode0_local_y(in_y, map_data);
            let palette_data = map_palette(map_data) << 4;
            let char_base =
                bg.char_base + (map_tile(map_data) << 5) + ((local_y as u32) << 2);
            if char_base >= 0x1_0000 {
                *pixel_index += 8;
                *tile_x += 1;
                continue;
            }
            let mut tile_data = if !map_hflip(map_data) {
                load32(vram, char_base as usize)
            } else {
                let word = load32_be(vram, char_base as usize);
                ((word & 0xF0F0_F0F0) >> 4) | ((word & 0x0F0F_0F0F) << 4)
            };
            if tile_data != 0 {
                for k in 0..8 {
                    self.mode0_draw16(ctx, (*pixel_index + k) as usize, &mut tile_data, palette_data);
                }
            }
            *pixel_index += 8;
            *tile_x += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_tiles256(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        tile_x: &mut i32,
        tile_end: i32,
        local_x: &mut i32,
        in_y: i32,
        pixel_index: &mut i32,
    ) {
        while *tile_x < tile_end {
            let map_data = bg.map_cache[((*local_x >> 3) & 0x3F) as usize];
            *local_x += 8;
            let local_y = Self::mode0_local_y(in_y, map_data);
            let char_base =
                bg.char_base + (map_tile(map_data) << 6) + ((local_y as u32) << 3);
            if char_base >= 0x1_0000 {
                *pixel_index += 8;
                *tile_x += 1;
                continue;
            }
            if !map_hflip(map_data) {
                let mut tile_data = load32(vram, char_base as usize);
                if tile_data != 0 {
                    for k in 0..4 {
                        self.mode0_draw256(ctx, (*pixel_index + k) as usize, &mut tile_data);
                    }
                }
                *pixel_index += 4;
                let mut tile_data = load32(vram, char_base as usize + 4);
                if tile_data != 0 {
                    for k in 0..4 {
                        self.mode0_draw256(ctx, (*pixel_index + k) as usize, &mut tile_data);
                    }
                }
                *pixel_index += 4;
            } else {
                let mut tile_data = load32(vram, char_base as usize + 4);
                if tile_data != 0 {
                    for k in [3, 2, 1, 0] {
                        self.mode0_draw256(ctx, (*pixel_index + k) as usize, &mut tile_data);
                    }
                }
                *pixel_index += 4;
                let mut tile_data = load32(vram, char_base as usize);
                if tile_data != 0 {
                    for k in [3, 2, 1, 0] {
                        self.mode0_draw256(ctx, (*pixel_index + k) as usize, &mut tile_data);
                    }
                }
                *pixel_index += 4;
            }
            *tile_x += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_mosaic16(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        y_base: u32,
        mut in_x: i32,
        in_y: i32,
        out_x_start: i32,
        period: i32,
        mut mosaic_wait: i32,
        mut length: i32,
    ) {
        let mut x = in_x & 7;
        let mut out_x = out_x_start;
        let tile_x = 0;
        let mut carry_data = 0u32;
        let mut palette_data = 0u32;

        if mosaic_wait != 0 {
            let mut base_x = x - (period - mosaic_wait);
            let map_data;
            if base_x < 0 {
                let disturb_x = (16 + base_x) >> 3;
                in_x -= disturb_x << 3;
                let local_x = tile_x * 8 + in_x;
                map_data = Self::text_select_character(bg, local_x, y_base, vram);
                base_x -= disturb_x << 3;
                in_x += disturb_x << 3;
            } else {
                let local_x = tile_x * 8 + in_x;
                map_data = Self::text_select_character(bg, local_x, y_base, vram);
            }
            let local_y = Self::mode0_local_y(in_y, map_data);
            let char_base =
                bg.char_base + (map_tile(map_data) << 5) + ((local_y as u32) << 2);
            if char_base >= 0x1_0000 {
                carry_data = 0;
            } else {
                palette_data = map_palette(map_data) << 4;
                let mut tile_data = load32(vram, char_base as usize);
                if !map_hflip(map_data) {
                    tile_data >>= ((4 * base_x) as u32) & 31;
                } else {
                    tile_data >>= ((4 * (7 - base_x)) as u32) & 31;
                }
                tile_data &= 0xF;
                tile_data |= tile_data << 4;
                tile_data |= tile_data << 8;
                tile_data |= tile_data << 16;
                carry_data = tile_data;
            }
        }

        let mut local_x = tile_x * 8 + in_x;
        while length != 0 {
            let map_data = bg.map_cache[((local_x >> 3) & 0x3F) as usize];
            local_x += 8;
            let local_y = Self::mode0_local_y(in_y, map_data);
            let char_base =
                bg.char_base + (map_tile(map_data) << 5) + ((local_y as u32) << 2);
            let mut tile_data = carry_data;
            while x < 8 && length != 0 {
                if mosaic_wait == 0 {
                    if char_base >= 0x1_0000 {
                        carry_data = 0;
                    } else {
                        palette_data = map_palette(map_data) << 4;
                        tile_data = load32(vram, char_base as usize);
                        if !map_hflip(map_data) {
                            tile_data >>= (4 * x) as u32;
                        } else {
                            tile_data >>= (4 * (7 - x)) as u32;
                        }
                        tile_data &= 0xF;
                        tile_data |= tile_data << 4;
                        tile_data |= tile_data << 8;
                        tile_data |= tile_data << 16;
                        carry_data = tile_data;
                    }
                    mosaic_wait = period;
                }
                mosaic_wait -= 1;
                self.mode0_draw16(ctx, out_x as usize, &mut tile_data, palette_data);
                out_x += 1;
                x += 1;
                length -= 1;
            }
            x = 0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode0_mosaic256(
        &mut self,
        bg: &Background,
        ctx: &CompositeCtx,
        vram: &[u8],
        y_base: u32,
        mut in_x: i32,
        in_y: i32,
        out_x_start: i32,
        period: i32,
        mut mosaic_wait: i32,
        mut length: i32,
    ) {
        let mut x = in_x & 7;
        let mut out_x = out_x_start;
        let tile_x = 0;
        let mut carry_data = 0u32;

        if mosaic_wait != 0 {
            let base_x = x - (period - mosaic_wait);
            let map_data = if base_x < 0 {
                let disturb_x = (16 + base_x) >> 3;
                in_x -= disturb_x << 3;
                let map = Self::text_select_character(bg, tile_x * 8 + in_x, y_base, vram);
                in_x += disturb_x << 3;
                map
            } else {
                Self::text_select_character(bg, tile_x * 8 + in_x, y_base, vram)
            };
            let local_y = Self::mode0_local_y(in_y, map_data);
            let char_base = bg.char_base + (map_tile(map_data) << 6) + ((local_y as u32) << 3);
            if char_base >= 0x1_0000 {
                carry_data = 0;
            } else {
                carry_data = Self::mosaic256_load(vram, char_base, x, map_data);
            }
        }

        let mut local_x = tile_x * 8 + in_x;
        while length != 0 {
            let map_data = bg.map_cache[((local_x >> 3) & 0x3F) as usize];
            local_x += 8;
            let local_y = Self::mode0_local_y(in_y, map_data);
            let char_base =
                bg.char_base + (map_tile(map_data) << 6) + ((local_y as u32) << 3);
            let mut tile_data = carry_data;
            while x < 8 && length != 0 {
                if mosaic_wait == 0 {
                    if char_base >= 0x1_0000 {
                        carry_data = 0;
                    } else {
                        tile_data = Self::mosaic256_load(vram, char_base, x, map_data);
                        carry_data = tile_data;
                    }
                    mosaic_wait = period;
                }
                tile_data |= tile_data << 8;
                mosaic_wait -= 1;
                self.mode0_draw256(ctx, out_x as usize, &mut tile_data);
                out_x += 1;
                x += 1;
                length -= 1;
            }
            x = 0;
        }
    }

    fn mosaic256_load(vram: &[u8], char_base: u32, x: i32, map_data: u16) -> u32 {
        let mut tile_data;
        if !map_hflip(map_data) {
            if x >= 4 {
                tile_data = load32(vram, char_base as usize + 4);
                tile_data >>= ((x - 4) * 8) as u32;
            } else {
                tile_data = load32(vram, char_base as usize);
                tile_data >>= (x * 8) as u32;
            }
        } else if x >= 4 {
            tile_data = load32(vram, char_base as usize);
            tile_data >>= ((7 - x) * 8) as u32;
        } else {
            tile_data = load32(vram, char_base as usize + 4);
            tile_data >>= ((3 - x) * 8) as u32;
        }
        tile_data & 0xFF
    }

    /// `GBAVideoSoftwareRendererDrawBackgroundMode2`.
    pub(crate) fn draw_background_mode2<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        index: usize,
        y: i32,
    ) {
        let bg = self.bg[index];
        let vram = host.vram();
        let init = bitmap_init(self, &bg, y);
        let ctx = composite_ctx(self, &bg);
        let size_adjusted = 0x8000i32 << bg.size;
        let mask = size_adjusted - 1;
        let screen_base = bg.screen_base as usize;
        let char_base = bg.char_base as usize;

        let mut x = init.x;
        let mut y_coord = init.y;
        let mut mosaic_h = init.mosaic_h;
        let mut mosaic_wait = init.mosaic_wait;
        let mut local_x = init.local_x;
        let mut local_y = init.local_y;
        let mut map_data = 0u8;
        let mut pixel_data = 0u8;

        let mut read_pixel = |l_x: i32, l_y: i32, map_data: &mut u8, pixel_data: &mut u8| {
            *map_data = vram[screen_base
                + ((l_x >> 11) as usize)
                + ((((l_y >> 7) & 0x7F0) as usize) << bg.size)];
            *pixel_data = vram[char_base
                + ((*map_data as usize) << 6)
                + (((l_y & 0x700) >> 5) as usize)
                + (((l_x & 0x700) >> 8) as usize)];
        };

        if bg.overflow {
            if mosaic_h > 1 {
                local_x = init.local_x & mask;
                local_y = init.local_y & mask;
                read_pixel(local_x, local_y, &mut map_data, &mut pixel_data);
                self.mode2_loop(
                    &ctx,
                    true,
                    bg.overflow,
                    mask,
                    i32::from(bg.dx),
                    i32::from(bg.dy),
                    &mut x,
                    &mut y_coord,
                    &mut local_x,
                    &mut local_y,
                    &mut mosaic_h,
                    &mut mosaic_wait,
                    &mut map_data,
                    &mut pixel_data,
                    &mut read_pixel,
                );
            } else {
                self.mode2_loop(
                    &ctx,
                    false,
                    bg.overflow,
                    mask,
                    i32::from(bg.dx),
                    i32::from(bg.dy),
                    &mut x,
                    &mut y_coord,
                    &mut local_x,
                    &mut local_y,
                    &mut mosaic_h,
                    &mut mosaic_wait,
                    &mut map_data,
                    &mut pixel_data,
                    &mut read_pixel,
                );
            }
        } else if mosaic_h > 1 {
            if (x | y_coord) & !mask == 0 {
                local_x = init.local_x & mask;
                local_y = init.local_y & mask;
                read_pixel(local_x, local_y, &mut map_data, &mut pixel_data);
            }
            self.mode2_loop(
                &ctx,
                true,
                bg.overflow,
                mask,
                i32::from(bg.dx),
                i32::from(bg.dy),
                &mut x,
                &mut y_coord,
                &mut local_x,
                &mut local_y,
                &mut mosaic_h,
                &mut mosaic_wait,
                &mut map_data,
                &mut pixel_data,
                &mut read_pixel,
            );
        } else {
            self.mode2_loop(
                &ctx,
                false,
                bg.overflow,
                mask,
                i32::from(bg.dx),
                i32::from(bg.dy),
                &mut x,
                &mut y_coord,
                &mut local_x,
                &mut local_y,
                &mut mosaic_h,
                &mut mosaic_wait,
                &mut map_data,
                &mut pixel_data,
                &mut read_pixel,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn mode2_loop(
        &mut self,
        ctx: &CompositeCtx,
        mosaic: bool,
        overflow: bool,
        mask: i32,
        dx: i32,
        dy: i32,
        x: &mut i32,
        y: &mut i32,
        local_x: &mut i32,
        local_y: &mut i32,
        mosaic_h: &mut i32,
        mosaic_wait: &mut i32,
        map_data: &mut u8,
        pixel_data: &mut u8,
        read_pixel: &mut impl FnMut(i32, i32, &mut u8, &mut u8),
    ) {
        for out_x in self.start..self.end {
            *x += dx;
            *y += dy;
            let mut skip = false;
            if mosaic {
                if *mosaic_wait == 0 {
                    if !overflow && (*x | *y) & !mask != 0 {
                        skip = true;
                    } else {
                        *local_x = *x & mask;
                        *local_y = *y & mask;
                        read_pixel(*local_x, *local_y, map_data, pixel_data);
                        *mosaic_wait = *mosaic_h;
                    }
                } else {
                    *mosaic_wait -= 1;
                }
            } else if !overflow && (*x | *y) & !mask != 0 {
                skip = true;
            } else {
                *local_x = *x & mask;
                *local_y = *y & mask;
                read_pixel(*local_x, *local_y, map_data, pixel_data);
            }
            if skip {
                continue;
            }
            if *pixel_data != 0 && is_writable(self.row[out_x as usize]) {
                background_pixel_256(self, ctx, out_x as usize, u32::from(*pixel_data));
            }
        }
    }

    /// `GBAVideoSoftwareRendererDrawBackgroundMode3`.
    pub(crate) fn draw_background_mode3<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        index: usize,
        y: i32,
    ) {
        let bg = self.bg[index];
        let vram = host.vram();
        let init = bitmap_init(self, &bg, y);
        let mut color = self.normal_palette[0];
        if init.mosaic_wait != 0
            && init.local_x >= 0
            && init.local_y >= 0
            && (init.local_x >> 8) < GBA_VIDEO_HORIZONTAL_PIXELS as i32
            && (init.local_y >> 8) < GBA_VIDEO_VERTICAL_PIXELS as i32
        {
            let address = ((init.local_x >> 8) + (init.local_y >> 8) * 240) << 1;
            color = from_555(load16(vram, address as usize));
        }
        let mut x = init.x;
        let mut y_coord = init.y;
        let mut mosaic_wait = init.mosaic_wait;
        let mosaic_h = init.mosaic_h;
        for out_x in self.start..self.end {
            x += i32::from(bg.dx);
            y_coord += i32::from(bg.dy);
            if (x < 0
                || y_coord < 0
                || (x >> 8) >= GBA_VIDEO_HORIZONTAL_PIXELS as i32
                || (y_coord >> 8) >= GBA_VIDEO_VERTICAL_PIXELS as i32)
                && mosaic_wait == 0
            {
                continue;
            }
            let local_x = x;
            let local_y = y_coord;
            if mosaic_wait == 0 {
                let address = ((local_x >> 8) + (local_y >> 8) * 240) << 1;
                color = from_555(load16(vram, address as usize));
                mosaic_wait = mosaic_h;
            } else {
                mosaic_wait -= 1;
            }
            self.mode3_composite(&bg, out_x as usize, color, &init);
        }
    }

    fn mode3_composite(
        &mut self,
        bg: &Background,
        out_x: usize,
        color: u32,
        init: &BitmapInit,
    ) {
        let current = self.row[out_x];
        // Modes 3 and 5 use `!=` here, unlike the COMPOSITE_* macros used elsewhere.
        if !init.objwin_slow || ((current & FLAG_OBJWIN) == 0) != bg.objwin_only {
            let mut merged_flags = bg.flags;
            if current & FLAG_OBJWIN != 0 {
                merged_flags = bg.objwin_flags;
            }
            let color = if !bg.variant {
                color
            } else if self.blend_effect == BlendEffect::Brighten {
                brighten(color, i32::from(self.bldy))
            } else if self.blend_effect == BlendEffect::Darken {
                darken(color, i32::from(self.bldy))
            } else {
                return;
            };
            let mut pixel = current;
            blend_objwin(self.blda, self.bldb, &mut pixel, color | merged_flags, current);
            self.row[out_x] = pixel;
        }
    }

    /// `GBAVideoSoftwareRendererDrawBackgroundMode4`.
    pub(crate) fn draw_background_mode4<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        index: usize,
        y: i32,
    ) {
        let bg = self.bg[index];
        let vram = host.vram();
        let init = bitmap_init(self, &bg, y);
        let (palette, objwin_palette, objwin_slow) = prepare_palettes(self, &bg);
        let offset = if reg::dispcnt_frame_select(self.dispcnt) {
            0xA000
        } else {
            0
        };
        let mut color = 0u8;
        if init.mosaic_wait != 0
            && init.local_x >= 0
            && init.local_y >= 0
            && (init.local_x >> 8) < GBA_VIDEO_HORIZONTAL_PIXELS as i32
            && (init.local_y >> 8) < GBA_VIDEO_VERTICAL_PIXELS as i32
        {
            color = vram[offset
                + (init.local_x >> 8) as usize
                + (init.local_y >> 8) as usize * GBA_VIDEO_HORIZONTAL_PIXELS];
        }
        let mut x = init.x;
        let mut y_coord = init.y;
        let mut mosaic_wait = init.mosaic_wait;
        let mosaic_h = init.mosaic_h;
        for out_x in self.start..self.end {
            x += i32::from(bg.dx);
            y_coord += i32::from(bg.dy);
            if (x < 0
                || y_coord < 0
                || (x >> 8) >= GBA_VIDEO_HORIZONTAL_PIXELS as i32
                || (y_coord >> 8) >= GBA_VIDEO_VERTICAL_PIXELS as i32)
                && mosaic_wait == 0
            {
                continue;
            }
            let local_x = x;
            let local_y = y_coord;
            if mosaic_wait == 0 {
                color = vram[offset
                    + (local_x >> 8) as usize
                    + (local_y >> 8) as usize * GBA_VIDEO_HORIZONTAL_PIXELS];
                mosaic_wait = mosaic_h;
            } else {
                mosaic_wait -= 1;
            }
            let current = self.row[out_x as usize];
            if color != 0 && is_writable(current) {
                if !objwin_slow {
                    let mut pixel = current;
                    blend_no_objwin(
                        self.blda,
                        self.bldb,
                        &mut pixel,
                        self.palette(palette, color as usize) | bg.flags,
                        current,
                    );
                    self.row[out_x as usize] = pixel;
                } else if bg.objwin_force_enable
                    || ((current & FLAG_OBJWIN) == 0) == bg.objwin_only
                {
                    let kind = if current & FLAG_OBJWIN != 0 {
                        objwin_palette
                    } else {
                        palette
                    };
                    let mut merged_flags = bg.flags;
                    if current & FLAG_OBJWIN != 0 {
                        merged_flags = bg.objwin_flags;
                    }
                    let mut pixel = current;
                    blend_objwin(
                        self.blda,
                        self.bldb,
                        &mut pixel,
                        self.palette(kind, color as usize) | merged_flags,
                        current,
                    );
                    self.row[out_x as usize] = pixel;
                }
            }
        }
    }

    /// `GBAVideoSoftwareRendererDrawBackgroundMode5`.
    pub(crate) fn draw_background_mode5<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        index: usize,
        y: i32,
    ) {
        let bg = self.bg[index];
        let vram = host.vram();
        let init = bitmap_init(self, &bg, y);
        let offset = if reg::dispcnt_frame_select(self.dispcnt) {
            0xA000
        } else {
            0
        };
        let mut color = self.normal_palette[0];
        if init.mosaic_wait != 0
            && init.local_x >= 0
            && init.local_y >= 0
            && (init.local_x >> 8) < 160
            && (init.local_y >> 8) < 128
        {
            let address = offset + (init.local_x >> 8) * 2 + (init.local_y >> 8) * 320;
            color = from_555(load16(vram, address as usize));
        }
        let mut x = init.x;
        let mut y_coord = init.y;
        let mut mosaic_wait = init.mosaic_wait;
        let mosaic_h = init.mosaic_h;
        for out_x in self.start..self.end {
            x += i32::from(bg.dx);
            y_coord += i32::from(bg.dy);
            if (x < 0 || y_coord < 0 || (x >> 8) >= 160 || (y_coord >> 8) >= 128)
                && mosaic_wait == 0
            {
                continue;
            }
            let local_x = x;
            let local_y = y_coord;
            if mosaic_wait == 0 {
                let address = offset + (local_x >> 8) * 2 + (local_y >> 8) * 320;
                color = from_555(load16(vram, address as usize));
                mosaic_wait = mosaic_h;
            } else {
                mosaic_wait -= 1;
            }
            self.mode3_composite(&bg, out_x as usize, color, &init);
        }
    }
}

pub(crate) struct BitmapInit {
    pub x: i32,
    pub y: i32,
    pub mosaic_h: i32,
    pub mosaic_wait: i32,
    pub local_x: i32,
    pub local_y: i32,
    pub objwin_slow: bool,
}

fn bitmap_init(renderer: &Renderer, bg: &Background, in_y: i32) -> BitmapInit {
    let mut x = bg.sx + (renderer.start - 1) * i32::from(bg.dx);
    let mut y = bg.sy + (renderer.start - 1) * i32::from(bg.dy);
    let mut mosaic_h = 0;
    let mut mosaic_wait = 0;
    let mut local_x = 0;
    let mut local_y = 0;
    if bg.mosaic {
        let mosaic_v = reg::mosaic_bg_v(renderer.mosaic) as i32 + 1;
        mosaic_h = reg::mosaic_bg_h(renderer.mosaic) as i32 + 1;
        mosaic_wait = (mosaic_h - renderer.start + 240 * mosaic_h) % mosaic_h;
        let start_x = renderer.start - (renderer.start % mosaic_h);
        mosaic_h -= 1;
        local_x = -(in_y % mosaic_v) * i32::from(bg.dmx);
        local_y = -(in_y % mosaic_v) * i32::from(bg.dmy);
        x += local_x;
        y += local_y;
        local_x += bg.sx + start_x * i32::from(bg.dx);
        local_y += bg.sy + start_x * i32::from(bg.dy);
    }
    let (_, _, objwin_slow) = prepare_palettes(renderer, bg);
    BitmapInit {
        x,
        y,
        mosaic_h,
        mosaic_wait,
        local_x,
        local_y,
        objwin_slow,
    }
}
