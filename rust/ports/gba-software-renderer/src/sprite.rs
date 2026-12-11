//! Sprite handling: OAM cleanup, sprite rasterization and sprite composition, ported from
//! `src/gba/renderers/common.c` and `src/gba/renderers/software-obj.c`.

use crate::pixel::{Palette, blend_no_objwin, blend_objwin};
use crate::registers as reg;
use crate::renderer::{
    BASE_TILE, FLAG_OBJWIN, FLAG_ORDER_MASK, FLAG_PRIORITY, FLAG_REBLEND,
    FLAG_TARGET_1, FLAG_TARGET_2, FLAG_UNWRITTEN, GBA_VIDEO_HORIZONTAL_PIXELS,
    GBA_VIDEO_VERTICAL_PIXELS, OFFSET_PRIORITY, Renderer, RendererHost, load16,
};
use crate::BlendEffect;

/// `GBAVideoObjSizes`, indexed by shape/size.
pub const GBA_VIDEO_OBJ_SIZES: [[i32; 2]; 16] = [
    [8, 8],
    [16, 16],
    [32, 32],
    [64, 64],
    [16, 8],
    [32, 8],
    [32, 16],
    [64, 32],
    [8, 16],
    [8, 32],
    [16, 32],
    [32, 64],
    [0, 0],
    [0, 0],
    [0, 0],
    [0, 0],
];

/// `struct GBAObj`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Obj {
    /// Attribute 0.
    pub a: u16,
    /// Attribute 1.
    pub b: u16,
    /// Attribute 2.
    pub c: u16,
    /// Attribute 3 (unused by the renderer).
    pub d: u16,
}

/// `struct GBAVideoRendererSprite`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sprite {
    /// `obj`.
    pub obj: Obj,
    /// `y`.
    pub y: i16,
    /// `endY`.
    pub end_y: i16,
    /// `cycles`.
    pub cycles: i16,
    /// `index`.
    pub index: i8,
}

/// `GBAVideoRendererCleanOAM`.
pub(crate) fn clean_oam(oam: &[u16], sprites: &mut [Sprite; 128], offset_y: i32) -> usize {
    let mut oam_max = 0;
    for i in 0..128 {
        let obj = Obj {
            a: oam[i * 4],
            b: oam[i * 4 + 1],
            c: oam[i * 4 + 2],
            d: oam[i * 4 + 3],
        };
        if reg::obj_transformed(obj.a) || !reg::obj_disabled(obj.a) {
            let size_index = (reg::obj_shape(obj.a) * 4 + reg::obj_size(obj.b)) as usize;
            let mut width = GBA_VIDEO_OBJ_SIZES[size_index][0];
            let mut height = GBA_VIDEO_OBJ_SIZES[size_index][1];
            let x = ((reg::obj_x(obj.b) << 23) as i32) >> 23;
            let cycles = if reg::obj_transformed(obj.a) {
                height <<= reg::obj_double_size(obj.a);
                width <<= reg::obj_double_size(obj.a);
                let mut c = 8 + width * 2;
                if x < 0 {
                    c += x;
                }
                c
            } else {
                let mut c = width - 2;
                if x < 0 {
                    if x + width < 0 {
                        continue;
                    }
                    c += x >> 1;
                }
                c
            };
            let attr_y = reg::obj_y(obj.a) as i32;
            if attr_y >= GBA_VIDEO_VERTICAL_PIXELS as i32
                && attr_y + height < crate::renderer::VIDEO_VERTICAL_TOTAL_PIXELS
            {
                continue;
            }
            let attr_x = reg::obj_x(obj.b) as i32;
            if attr_x >= 240 && attr_x + width < 512 {
                continue;
            }
            let mut y = attr_y + offset_y;
            if y + height > 256 {
                y -= 256;
            }
            sprites[oam_max] = Sprite {
                obj,
                y: y as i16,
                end_y: (y + height) as i16,
                cycles: cycles as i16,
                index: i as i8,
            };
            oam_max += 1;
        }
    }
    oam_max
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SpritePixelMode {
    Normal,
    NormalObjwin,
    Objwin,
}

#[derive(Clone, Copy)]
struct SpriteDraw<'a> {
    vram: &'a [u8],
    is_256: bool,
    mode: SpritePixelMode,
    char_base: u32,
    mask_lo: u32,
    mask_hi: u32,
    stride: i32,
    flags: u32,
    palette: Palette,
    palette_base: usize,
    objwin: Palette,
    objwin_base: usize,
}

impl SpriteDraw<'_> {
    fn x_base(&self, local_x: i32) -> u32 {
        if self.is_256 {
            (local_x & !7)
                .wrapping_mul(8)
                .wrapping_add(local_x & 6) as u32
        } else {
            (local_x & !7)
                .wrapping_mul(4)
                .wrapping_add((local_x >> 1) & 2) as u32
        }
    }

    fn y_base(&self, local_y: i32) -> u32 {
        let row_bytes = if self.is_256 { 8 } else { 4 };
        (local_y & !7)
            .wrapping_mul(self.stride)
            .wrapping_add((local_y & 7).wrapping_mul(row_bytes))
            .wrapping_add(self.mask_hi as i32) as u32
    }

    fn pixel(&self, renderer: &mut Renderer, local_x: i32, out_x: usize, y_base: u32) {
        // The C original can step out of bounds for a transformed+mosaic sprite whose end
        // condition is rounded past the scanline; that state is undefined behaviour there.
        if out_x >= GBA_VIDEO_HORIZONTAL_PIXELS {
            return;
        }
        let address = BASE_TILE
            + (((y_base.wrapping_add((self.x_base(local_x).wrapping_add(self.char_base)) & self.mask_lo))
                & 0x7FFE) as usize);
        let word = load16(self.vram, address);
        let tile_data = if self.is_256 {
            u32::from((word >> ((local_x & 1) << 3)) & 0xFF)
        } else {
            u32::from((word >> ((local_x & 3) << 2)) & 0xF)
        };
        let current = renderer.sprite_layer[out_x];
        match self.mode {
            SpritePixelMode::Normal => {
                if current & FLAG_ORDER_MASK > self.flags {
                    if tile_data != 0 {
                        renderer.sprite_layer[out_x] = renderer
                            .palette(self.palette, self.palette_base + tile_data as usize)
                            | self.flags;
                    } else if current != FLAG_UNWRITTEN {
                        renderer.sprite_layer[out_x] = (current
                            & !(FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1))
                            | (self.flags & (FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1));
                    }
                }
            }
            SpritePixelMode::NormalObjwin => {
                if current & FLAG_ORDER_MASK > self.flags {
                    if tile_data != 0 {
                        let color = if renderer.row[out_x] & FLAG_OBJWIN != 0 {
                            renderer.palette(self.objwin, self.objwin_base + tile_data as usize)
                        } else {
                            renderer.palette(self.palette, self.palette_base + tile_data as usize)
                        };
                        renderer.sprite_layer[out_x] = color | self.flags;
                    } else if current != FLAG_UNWRITTEN {
                        renderer.sprite_layer[out_x] = (current
                            & !(FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1))
                            | (self.flags & (FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1));
                    }
                }
            }
            SpritePixelMode::Objwin => {
                if tile_data != 0 {
                    renderer.row[out_x] |= FLAG_OBJWIN;
                } else if current != FLAG_UNWRITTEN && current & FLAG_ORDER_MASK > self.flags {
                    renderer.sprite_layer[out_x] = (current
                        & !(FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1))
                        | (self.flags & (FLAG_ORDER_MASK | FLAG_REBLEND | FLAG_TARGET_1));
                }
            }
        }
    }
}

impl Renderer {
    /// `GBAVideoSoftwareRendererPreprocessSpriteLayer`.
    pub(crate) fn preprocess_sprite_layer<H: RendererHost + ?Sized>(&mut self, host: &H, y: i32) -> i32 {
        let mut sprite_layers = 0;
        if reg::dispcnt_obj_enable(self.dispcnt) && !self.disable_obj {
            if self.oam_dirty {
                self.oam_max = clean_oam(host.oam(), &mut self.sprites, i32::from(self.obj_offset_y));
                self.oam_dirty = false;
            }
            let mosaic_v = reg::mosaic_obj_v(self.mosaic) as i32 + 1;
            let mosaic_y = y - (y % mosaic_v);
            let mut last_index = 0;
            for i in 0..self.oam_max {
                let sprite = self.sprites[i];
                let mut local_y = y;
                self.end = 0;
                self.sprite_cycles_remaining -= 2 * (i32::from(sprite.index) - last_index);
                last_index = i32::from(sprite.index);
                if self.sprite_cycles_remaining <= 0 {
                    break;
                }
                if y < i32::from(sprite.y) || y >= i32::from(sprite.end_y) {
                    continue;
                }
                if reg::obj_mosaic(sprite.obj.a) && mosaic_v > 1 {
                    local_y = mosaic_y;
                    if local_y < i32::from(sprite.y) && i32::from(sprite.y) < GBA_VIDEO_VERTICAL_PIXELS as i32
                    {
                        local_y = i32::from(sprite.y);
                    }
                    if local_y >= (i32::from(sprite.end_y) & 0xFF) {
                        local_y = i32::from(sprite.end_y) - 1;
                    }
                }
                for w in 0..self.n_windows {
                    self.current_window = self.windows[w].control;
                    self.start = self.end;
                    self.end = i32::from(self.windows[w].end_x);
                    if !reg::window_control_obj_enable(self.current_window.packed)
                        && !reg::dispcnt_objwin_enable(self.dispcnt)
                    {
                        continue;
                    }
                    let drawn = self.preprocess_sprite(host, &sprite, sprite.index as usize, local_y);
                    sprite_layers |= i32::from(drawn) << reg::obj_priority(sprite.obj.c);
                }
                self.sprite_cycles_remaining -= i32::from(sprite.cycles);
            }
        }
        sprite_layers
    }

    /// `GBAVideoSoftwareRendererPreprocessSprite`.
    pub(crate) fn preprocess_sprite<H: RendererHost + ?Sized>(
        &mut self,
        host: &H,
        sprite: &Sprite,
        index: usize,
        y: i32,
    ) -> bool {
        let size_index = (reg::obj_shape(sprite.obj.a) * 4 + reg::obj_size(sprite.obj.b)) as usize;
        let width = GBA_VIDEO_OBJ_SIZES[size_index][0];
        let height = GBA_VIDEO_OBJ_SIZES[size_index][1];
        let start = self.start;
        let end = self.end;

        let mut flags = reg::obj_priority(sprite.obj.c) << OFFSET_PRIORITY;
        let target1 = (reg::window_control_blend_enable(self.current_window.packed)
            && self.target1_obj
            && self.blend_effect == BlendEffect::Alpha)
            || reg::obj_mode(sprite.obj.a) == reg::OBJ_MODE_SEMITRANSPARENT;
        if target1 {
            flags |= FLAG_TARGET_1;
        }
        if reg::obj_mode(sprite.obj.a) == reg::OBJ_MODE_OBJWIN {
            flags |= FLAG_OBJWIN;
        }
        if flags & FLAG_OBJWIN != 0
            && (self.current_window.priority < self.objwin.priority || self.disable_objwin)
        {
            return false;
        }
        let x = (((reg::obj_x(sprite.obj.b) << 23) as i32) >> 23) + i32::from(self.obj_offset_x);

        let mapping = reg::dispcnt_obj_character_mapping(self.dispcnt);
        let align = u32::from(reg::obj_256_color(sprite.obj.a) && !mapping);
        let char_base = (reg::obj_tile(sprite.obj.c) & !align) * 0x20;
        let mask_lo = if mapping { 0x7FFE } else { 0x3FE };
        let mask_hi = if mapping { 0 } else { char_base & 0x7C00 };

        if reg::dispcnt_mode(self.dispcnt) >= 3 && reg::obj_tile(sprite.obj.c) < 512 {
            return false;
        }

        // The original compares `GBAWindowControlGetBlendEnable(objwin)` (0 or 1) with
        // `GBAWindowControlIsBlendEnable(currentWindow)` (0 or 0x20), so it is only false when
        // both windows have blending off.
        let objwin_slow_path = reg::dispcnt_objwin_enable(self.dispcnt)
            && u8::from(reg::window_control_blend_enable(self.objwin.packed))
                != (self.current_window.packed & 0x20);
        let mut variant = self.target1_obj
            && reg::window_control_blend_enable(self.current_window.packed)
            && matches!(
                self.blend_effect,
                BlendEffect::Brighten | BlendEffect::Darken
            );
        if reg::obj_mode(sprite.obj.a) == reg::OBJ_MODE_SEMITRANSPARENT
            || (self.target1_obj && self.blend_effect == BlendEffect::Alpha)
            || objwin_slow_path
        {
            let mut target2 = self.target2_bd;
            for bg in &self.bg {
                target2 |= bg.target2 && bg.enabled != 0;
            }
            if target2 {
                self.force_target1 = true;
                flags |= FLAG_REBLEND;
                variant = false;
            } else {
                flags &= !FLAG_TARGET_1;
            }
        }

        let highlight = self.highlight_amount != 0 && self.highlight_obj[index];
        let mut palette = if highlight {
            Palette::Highlight
        } else {
            Palette::Normal
        };
        let mut objwin_palette = palette;
        if variant {
            palette = if highlight {
                Palette::HighlightVariant
            } else {
                Palette::Variant
            };
            if reg::window_control_blend_enable(self.objwin.packed) {
                objwin_palette = palette;
            }
        }
        let mut palette_base = 0x100;
        let mut objwin_base = 0x100;

        let mut in_y = y - (reg::obj_y(sprite.obj.a) as i32 + i32::from(self.obj_offset_y));
        let stride = if mapping {
            width >> usize::from(!reg::obj_256_color(sprite.obj.a))
        } else {
            0x80
        };

        let is_256 = reg::obj_256_color(sprite.obj.a);

        if reg::obj_transformed(sprite.obj.a) {
            let total_width = width << reg::obj_double_size(sprite.obj.a);
            let total_height = height << reg::obj_double_size(sprite.obj.a);
            let mat_index = reg::obj_mat_index(sprite.obj.b) as usize;
            let oam = host.oam();
            let mat = [
                oam[mat_index * 16 + 3] as i16 as i32,
                oam[mat_index * 16 + 7] as i16 as i32,
                oam[mat_index * 16 + 11] as i16 as i32,
                oam[mat_index * 16 + 15] as i16 as i32,
            ];
            let (mat_a, mat_b, mat_c, mat_d) = (mat[0], mat[1], mat[2], mat[3]);

            if in_y < 0 {
                in_y += 256;
            }
            let mut out_x = if x >= start { x } else { start };
            let mut condition = x + total_width;
            let in_x = out_x - x;
            if end < condition {
                condition = end;
            }
            let mut mosaic_h = 1;
            if reg::obj_mosaic(sprite.obj.a) {
                mosaic_h = reg::mosaic_obj_h(self.mosaic) as i32 + 1;
                if condition != end && condition % mosaic_h != 0 {
                    condition += mosaic_h - condition % mosaic_h;
                }
            }

            let centered_x = in_x - 1 - (total_width >> 1);
            let centered_y = in_y - (total_height >> 1);
            let mut x_accum = mat_a
                .wrapping_mul(centered_x)
                .wrapping_add(mat_b.wrapping_mul(centered_y))
                .wrapping_add(width << 7);
            let mut y_accum = mat_c
                .wrapping_mul(centered_x)
                .wrapping_add(mat_d.wrapping_mul(centered_y))
                .wrapping_add(height << 7);

            if mat_a != 0 {
                if (x_accum >> 8) < 0 {
                    let diff_x = x_accum.wrapping_neg().wrapping_sub(1);
                    let dx = diff_x / mat_a;
                    x_accum = x_accum.wrapping_add(mat_a.wrapping_mul(dx));
                    y_accum = y_accum.wrapping_add(mat_c.wrapping_mul(dx));
                    out_x = out_x.wrapping_add(dx);
                } else if (x_accum >> 8) >= width {
                    let diff_x = (width << 8).wrapping_sub(x_accum);
                    let dx = diff_x / mat_a;
                    x_accum = x_accum.wrapping_add(mat_a.wrapping_mul(dx));
                    y_accum = y_accum.wrapping_add(mat_c.wrapping_mul(dx));
                    out_x = out_x.wrapping_add(dx);
                }
            }
            if mat_c != 0 {
                if (y_accum >> 8) < 0 {
                    let diff_y = y_accum.wrapping_neg().wrapping_sub(1);
                    let dy = diff_y / mat_c;
                    x_accum = x_accum.wrapping_add(mat_a.wrapping_mul(dy));
                    y_accum = y_accum.wrapping_add(mat_c.wrapping_mul(dy));
                    out_x = out_x.wrapping_add(dy);
                } else if (y_accum >> 8) >= height {
                    let diff_y = (height << 8).wrapping_sub(y_accum);
                    let dy = diff_y / mat_c;
                    x_accum = x_accum.wrapping_add(mat_a.wrapping_mul(dy));
                    y_accum = y_accum.wrapping_add(mat_c.wrapping_mul(dy));
                    out_x = out_x.wrapping_add(dy);
                }
            }

            if out_x < start || out_x >= condition {
                return false;
            }

            if !is_256 {
                palette_base += (reg::obj_palette(sprite.obj.c) << 4) as usize;
                if objwin_slow_path {
                    objwin_base += (reg::obj_palette(sprite.obj.c) << 4) as usize;
                }
            }

            let draw = SpriteDraw {
                vram: host.vram(),
                is_256,
                mode: SpritePixelMode::Normal,
                char_base,
                mask_lo,
                mask_hi,
                stride,
                flags,
                palette,
                palette_base,
                objwin: objwin_palette,
                objwin_base,
            };

            let width_mask = !((width as u32) - 1);
            let height_mask = !((height as u32) - 1);
            if flags & FLAG_OBJWIN != 0 {
                let mode = SpritePixelMode::Objwin;
                let draw = SpriteDraw { mode, ..draw };
                self.run_transformed_loop(&draw, mat, out_x, condition, x_accum, y_accum, width_mask, height_mask);
            } else if mosaic_h > 1 {
                if objwin_slow_path {
                    let mode = SpritePixelMode::NormalObjwin;
                    let draw = SpriteDraw { mode, ..draw };
                    self.run_transformed_mosaic_loop(&draw, mat, out_x, condition, x_accum, y_accum, width_mask, height_mask, mosaic_h);
                } else {
                    self.run_transformed_mosaic_loop(&draw, mat, out_x, condition, x_accum, y_accum, width_mask, height_mask, mosaic_h);
                }
            } else if objwin_slow_path {
                let mode = SpritePixelMode::NormalObjwin;
                let draw = SpriteDraw { mode, ..draw };
                self.run_transformed_loop(&draw, mat, out_x, condition, x_accum, y_accum, width_mask, height_mask);
            } else {
                self.run_transformed_loop(&draw, mat, out_x, condition, x_accum, y_accum, width_mask, height_mask);
            }
        } else {
            let out_x = if x >= start { x } else { start };
            let mut condition = x + width;
            let mut mosaic_h = 1;
            if reg::obj_mosaic(sprite.obj.a) {
                mosaic_h = reg::mosaic_obj_h(self.mosaic) as i32 + 1;
                if condition % mosaic_h != 0 {
                    condition += mosaic_h - condition % mosaic_h;
                }
            }
            if reg::obj_y(sprite.obj.a) as i32 + height - 256 >= 0 {
                in_y += 256;
            }
            if reg::obj_vflip(sprite.obj.b) {
                in_y = height - in_y - 1;
            }
            if end < condition {
                condition = end;
            }
            let mut in_x = out_x - x;
            let mut x_offset = 1;
            if reg::obj_hflip(sprite.obj.b) {
                in_x = width - in_x - 1;
                x_offset = -1;
            }

            if !is_256 {
                palette_base += (reg::obj_palette(sprite.obj.c) << 4) as usize;
                if objwin_slow_path {
                    objwin_base += (reg::obj_palette(sprite.obj.c) << 4) as usize;
                }
            }

            let draw = SpriteDraw {
                vram: host.vram(),
                is_256,
                mode: SpritePixelMode::Normal,
                char_base,
                mask_lo,
                mask_hi,
                stride,
                flags,
                palette,
                palette_base,
                objwin: objwin_palette,
                objwin_base,
            };

            if flags & FLAG_OBJWIN != 0 {
                let mode = SpritePixelMode::Objwin;
                let draw = SpriteDraw { mode, ..draw };
                self.run_normal_loop(&draw, in_y, out_x, condition, in_x, x_offset);
            } else if mosaic_h > 1 {
                if objwin_slow_path {
                    let mode = SpritePixelMode::NormalObjwin;
                    let draw = SpriteDraw { mode, ..draw };
                    self.run_mosaic_loop(&draw, in_y, out_x, condition, in_x, x_offset, mosaic_h, width);
                } else {
                    self.run_mosaic_loop(&draw, in_y, out_x, condition, in_x, x_offset, mosaic_h, width);
                }
            } else if objwin_slow_path {
                let mode = SpritePixelMode::NormalObjwin;
                let draw = SpriteDraw { mode, ..draw };
                self.run_normal_loop(&draw, in_y, out_x, condition, in_x, x_offset);
            } else {
                self.run_normal_loop(&draw, in_y, out_x, condition, in_x, x_offset);
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn run_normal_loop(
        &mut self,
        draw: &SpriteDraw<'_>,
        in_y: i32,
        mut out_x: i32,
        condition: i32,
        mut in_x: i32,
        x_offset: i32,
    ) {
        let y_base = draw.y_base(in_y);
        while out_x < condition {
            draw.pixel(self, in_x, out_x as usize, y_base);
            out_x += 1;
            in_x += x_offset;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_mosaic_loop(
        &mut self,
        draw: &SpriteDraw<'_>,
        in_y: i32,
        mut out_x: i32,
        condition: i32,
        mut in_x: i32,
        x_offset: i32,
        mosaic_h: i32,
        width: i32,
    ) {
        let y_base = draw.y_base(in_y);
        while out_x < condition {
            let mut local_x = in_x - x_offset * (out_x % mosaic_h);
            if local_x < 0 {
                local_x = 0;
            } else if local_x > width - 1 {
                local_x = width - 1;
            }
            draw.pixel(self, local_x, out_x as usize, y_base);
            out_x += 1;
            in_x += x_offset;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_transformed_loop(
        &mut self,
        draw: &SpriteDraw<'_>,
        mat: [i32; 4],
        mut out_x: i32,
        condition: i32,
        mut x_accum: i32,
        mut y_accum: i32,
        width_mask: u32,
        height_mask: u32,
    ) {
        while out_x < condition {
            x_accum = x_accum.wrapping_add(mat[0]);
            y_accum = y_accum.wrapping_add(mat[2]);
            let local_x = x_accum >> 8;
            let local_y = y_accum >> 8;
            if (local_x as u32) & width_mask != 0 || (local_y as u32) & height_mask != 0 {
                break;
            }
            let y_base = draw.y_base(local_y);
            draw.pixel(self, local_x, out_x as usize, y_base);
            out_x += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_transformed_mosaic_loop(
        &mut self,
        draw: &SpriteDraw<'_>,
        mat: [i32; 4],
        mut out_x: i32,
        condition: i32,
        mut x_accum: i32,
        mut y_accum: i32,
        width_mask: u32,
        height_mask: u32,
        mosaic_h: i32,
    ) {
        let mut local_x = x_accum >> 8;
        let mut local_y = y_accum >> 8;
        while out_x < condition {
            x_accum = x_accum.wrapping_add(mat[0]);
            y_accum = y_accum.wrapping_add(mat[2]);
            if out_x % mosaic_h == 0 {
                local_x = x_accum >> 8;
                local_y = y_accum >> 8;
            }
            if (local_x as u32) & width_mask != 0 || (local_y as u32) & height_mask != 0 {
                out_x += 1;
                continue;
            }
            let y_base = draw.y_base(local_y);
            draw.pixel(self, local_x, out_x as usize, y_base);
            out_x += 1;
        }
    }

    /// `GBAVideoSoftwareRendererPostprocessSprite`.
    pub(crate) fn postprocess_sprite(&mut self, priority: u32) {
        let flags = if self.target2_obj { FLAG_TARGET_2 } else { 0 };
        let blda = self.blda;
        let bldb = self.bldb;
        let objwin_slow_path = reg::dispcnt_objwin_enable(self.dispcnt);
        if objwin_slow_path {
            let objwin_disable = !reg::window_control_obj_enable(self.objwin.packed);
            let objwin_only =
                !objwin_disable && !reg::window_control_obj_enable(self.current_window.packed);
            if objwin_disable && !reg::window_control_obj_enable(self.current_window.packed) {
                return;
            }
            let mut x = self.start;
            if objwin_disable {
                while x < self.end {
                    let color = self.sprite_layer[x as usize] & !FLAG_OBJWIN;
                    let current = self.row[x as usize];
                    if (color & FLAG_UNWRITTEN) != FLAG_UNWRITTEN
                        && current & FLAG_OBJWIN == 0
                        && (color & FLAG_PRIORITY) >> OFFSET_PRIORITY == priority
                    {
                        let mut pixel = self.row[x as usize];
                        blend_objwin(blda, bldb, &mut pixel, color | flags, current);
                        self.row[x as usize] = pixel;
                    }
                    x += 1;
                }
                return;
            } else if objwin_only {
                while x < self.end {
                    let color = self.sprite_layer[x as usize] & !FLAG_OBJWIN;
                    let current = self.row[x as usize];
                    if (color & FLAG_UNWRITTEN) != FLAG_UNWRITTEN
                        && current & FLAG_OBJWIN != 0
                        && (color & FLAG_PRIORITY) >> OFFSET_PRIORITY == priority
                    {
                        let mut pixel = self.row[x as usize];
                        blend_objwin(blda, bldb, &mut pixel, color | flags, current);
                        self.row[x as usize] = pixel;
                    }
                    x += 1;
                }
                return;
            } else {
                while x < self.end {
                    let color = self.sprite_layer[x as usize] & !FLAG_OBJWIN;
                    let current = self.row[x as usize];
                    if (color & FLAG_UNWRITTEN) != FLAG_UNWRITTEN
                        && (color & FLAG_PRIORITY) >> OFFSET_PRIORITY == priority
                    {
                        let mut pixel = self.row[x as usize];
                        blend_objwin(blda, bldb, &mut pixel, color | flags, current);
                        self.row[x as usize] = pixel;
                    }
                    x += 1;
                }
                return;
            }
        } else if !reg::window_control_obj_enable(self.current_window.packed) {
            return;
        }
        let mut x = self.start;
        while x < self.end {
            let color = self.sprite_layer[x as usize] & !FLAG_OBJWIN;
            let current = self.row[x as usize];
            if (color & FLAG_UNWRITTEN) != FLAG_UNWRITTEN
                && (color & FLAG_PRIORITY) >> OFFSET_PRIORITY == priority
            {
                let mut pixel = self.row[x as usize];
                blend_no_objwin(blda, bldb, &mut pixel, color | flags, current);
                self.row[x as usize] = pixel;
            }
            x += 1;
        }
    }
}
