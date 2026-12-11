//! The software renderer, ported from `src/gb/renderers/software.c`.
//!
//! [`Renderer`] owns the frame buffer, the scanline buffer and every piece of register-derived
//! state. [`VideoMemory`](crate::VideoMemory) supplies the machine-owned buffers (VRAM, OAM and
//! the SGB RAMs), which the renderer reads and writes in place, exactly like the C struct's raw
//! pointers.
//!
//! The scanline surface mirrors the C callbacks: the video unit reports partial scanlines through
//! [`Renderer::draw_range`] as dots advance, closes a line with
//! [`Renderer::finish_scanline`], and ends a frame with [`Renderer::finish_frame`].
//! [`Renderer::draw_scanline`] is a convenience wrapper that draws a full 160-dot line.
//!
//! # Frame buffer
//!
//! The owned buffer is 256x224, the SGB layout (`SGB_VIDEO_HORIZONTAL_PIXELS` by
//! `SGB_VIDEO_VERTICAL_PIXELS`), with a row stride of 256. Without SGB borders the 160x144 screen
//! lives at the top-left corner, matching the C renderer writing at `stride * y`; with borders it
//! lives at (48, 40), matching `sgbOffset = stride * 40 + 48`. [`Renderer::get_pixels`] returns
//! the buffer and stride exactly like the C `getPixels` callback.
//!
//! # Seams
//!
//! - The `mCacheSet` pointer (`renderer->d.cache`) is not modelled here; the C software path only
//!   forwards writes to it, and the cache-set port lives in [`crate::cache`].
//! - `temporaryBuffer` is never allocated, matching every path this port reaches.
//! - The C code does not bounds-check scanline coordinates; this port guards the owned frame
//!   buffer and returns early for an out-of-range `y` instead of writing out of bounds.

use crate::color::{M_COLOR_WHITE, from_555, mix5bit};
use crate::memory::{GB_SIZE_VRAM_BANK0, GbObj, VideoMemory};
use crate::registers::{
    GB_REG_BGP, GB_REG_LCDC, GB_REG_OBP0, GB_REG_OBP1, GB_REG_SCX, GB_REG_SCY, GB_REG_WX,
    GB_REG_WY, GbModel, lcdc_bg_enable, lcdc_enable, lcdc_obj_enable, lcdc_obj_size,
    lcdc_tile_data, lcdc_tile_map, lcdc_window, lcdc_window_tile_map, obj_bank, obj_cgb_palette,
    obj_palette, obj_priority, obj_x_flip, obj_y_flip, sgb, sgb_bg_palette, sgb_bg_tile,
    sgb_bg_x_flip, sgb_bg_y_flip,
};

/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: usize = 160;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: usize = 144;
/// `GB_VIDEO_MAX_OBJ`.
pub const GB_VIDEO_MAX_OBJ: usize = 40;
/// `GB_VIDEO_MAX_LINE_OBJ`.
pub const GB_VIDEO_MAX_LINE_OBJ: usize = 10;
/// `GB_BASE_MAP`.
pub const GB_BASE_MAP: usize = 0x1800;
/// `GB_SIZE_MAP`.
pub const GB_SIZE_MAP: usize = 0x0400;
/// `SGB_VIDEO_HORIZONTAL_PIXELS`.
pub const SGB_VIDEO_HORIZONTAL_PIXELS: usize = 256;
/// `SGB_VIDEO_VERTICAL_PIXELS`.
pub const SGB_VIDEO_VERTICAL_PIXELS: usize = 224;

/// `GB_VIDEO_HORIZONTAL_PIXELS + 8`, the C `row` length.
const ROW_LEN: usize = GB_VIDEO_HORIZONTAL_PIXELS + 8;
/// Owned frame buffer width.
pub const OUTPUT_WIDTH: usize = SGB_VIDEO_HORIZONTAL_PIXELS;
/// Owned frame buffer height.
pub const OUTPUT_HEIGHT: usize = SGB_VIDEO_VERTICAL_PIXELS;
/// Owned frame buffer stride.
pub const OUTPUT_STRIDE: usize = OUTPUT_WIDTH;

const PAL_BG: u16 = 0;
const PAL_OBJ: u16 = 0x20;
const PAL_HIGHLIGHT: u16 = 0x80;
const PAL_HIGHLIGHT_BG: u16 = PAL_HIGHLIGHT | PAL_BG;
const PAL_HIGHLIGHT_OBJ: u16 = PAL_HIGHLIGHT | PAL_OBJ;
const PAL_SGB_BORDER: u16 = 0x40;
const OBJ_PRIORITY: u16 = 0x100;
const OBJ_PRIO_MASK: u16 = 0x0FF;

/// `struct GBVideoRendererSprite`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sprite {
    obj: GbObj,
    index: u8,
}

/// `struct GBVideoSoftwareRenderer`, with the machine memory factored out.
///
/// Fields mirror the C struct one-for-one where they affect behaviour. The `struct
/// GBVideoRenderer` flags the machine sets (`disable*`, `highlight*`, `sgbRenderMode`) are public
/// so a frontend can drive them exactly as it drives the C struct.
pub struct Renderer<M: VideoMemory = crate::OwnedMemory> {
    memory: M,

    output: Vec<u32>,
    stride: usize,

    #[allow(clippy::struct_field_names)]
    row: [u16; ROW_LEN],
    palette: [u32; 192],
    lookup: [u8; 192],

    scy: u8,
    scx: u8,
    wy: u8,
    wx: u8,
    current_wy: u8,
    current_wx: u8,
    last_y: i32,
    last_x: i32,
    has_window: bool,

    lcdc: u8,
    model: GbModel,

    obj: [Sprite; GB_VIDEO_MAX_LINE_OBJ],
    obj_max: usize,

    obj_offset_x: i16,
    obj_offset_y: i16,
    offset_scx: i16,
    offset_scy: i16,
    offset_wx: i16,
    offset_wy: i16,

    sgb_transfer: i32,
    sgb_packet: [u8; 128],
    sgb_command_header: u8,
    sgb_borders: bool,
    sgb_border_mask: [u32; 18],
    sgb_transfer_dirty: bool,

    last_highlight_amount: u8,

    /// `renderer->disableBG`.
    pub disable_bg: bool,
    /// `renderer->disableOBJ`.
    pub disable_obj: bool,
    /// `renderer->disableWIN`.
    pub disable_win: bool,

    /// `renderer->highlightBG`.
    pub highlight_bg: bool,
    /// `renderer->highlightWIN`.
    pub highlight_win: bool,
    /// `renderer->highlightOBJ`.
    pub highlight_obj: [bool; GB_VIDEO_MAX_OBJ],
    /// `renderer->highlightColor`.
    pub highlight_color: u32,
    /// `renderer->highlightAmount`.
    pub highlight_amount: u8,

    /// `renderer->sgbRenderMode`.
    pub sgb_render_mode: i32,
}

impl<M: VideoMemory> Renderer<M> {
    /// `GBVideoSoftwareRendererCreate` followed by `GBVideoSoftwareRendererInit`.
    #[must_use]
    pub fn new(model: GbModel, sgb_borders: bool, memory: M) -> Self {
        let mut renderer = Self {
            memory,
            output: vec![0; OUTPUT_WIDTH * OUTPUT_HEIGHT],
            stride: OUTPUT_STRIDE,
            row: [0; ROW_LEN],
            palette: [0; 192],
            lookup: [0; 192],
            scy: 0,
            scx: 0,
            wy: 0,
            wx: 0,
            current_wy: 0,
            current_wx: 0,
            last_y: 0,
            last_x: 0,
            has_window: false,
            lcdc: 0,
            model: GbModel::DMG,
            obj: [Sprite::default(); GB_VIDEO_MAX_LINE_OBJ],
            obj_max: 0,
            obj_offset_x: 0,
            obj_offset_y: 0,
            offset_scx: 0,
            offset_scy: 0,
            offset_wx: 0,
            offset_wy: 0,
            sgb_transfer: 0,
            sgb_packet: [0; 128],
            sgb_command_header: 0,
            sgb_borders: false,
            sgb_border_mask: [0; 18],
            sgb_transfer_dirty: false,
            last_highlight_amount: 0,
            disable_bg: false,
            disable_obj: false,
            disable_win: false,
            highlight_bg: false,
            highlight_win: false,
            highlight_obj: [false; GB_VIDEO_MAX_OBJ],
            highlight_color: M_COLOR_WHITE,
            highlight_amount: 0,
            sgb_render_mode: 0,
        };
        renderer.init(model, sgb_borders);
        renderer
    }

    /// `GBVideoSoftwareRendererInit`.
    pub fn init(&mut self, model: GbModel, sgb_borders: bool) {
        self.lcdc = 0;
        self.scy = 0;
        self.scx = 0;
        self.wy = 0;
        self.current_wy = 0;
        self.current_wx = 0;
        self.last_y = GB_VIDEO_VERTICAL_PIXELS as i32;
        self.last_x = 0;
        self.has_window = false;
        self.wx = 0;
        self.model = model;
        self.sgb_transfer = 0;
        self.sgb_command_header = 0;
        self.sgb_borders = sgb_borders;
        self.obj_offset_x = 0;
        self.obj_offset_y = 0;
        self.offset_scx = 0;
        self.offset_scy = 0;
        self.offset_wx = 0;
        self.offset_wy = 0;

        for (i, entry) in self.lookup.iter_mut().enumerate() {
            *entry = i as u8;
        }

        self.palette = [0; 192];
        self.sgb_border_mask = [0; 18];
        self.sgb_transfer_dirty = false;
        self.last_highlight_amount = 0;
    }

    /// The machine memory backing this renderer.
    #[must_use]
    pub fn memory(&self) -> &M {
        &self.memory
    }

    /// The machine memory backing this renderer, mutably.
    pub fn memory_mut(&mut self) -> &mut M {
        &mut self.memory
    }

    /// The active model.
    #[must_use]
    pub const fn model(&self) -> GbModel {
        self.model
    }

    /// Whether SGB borders are enabled.
    #[must_use]
    pub const fn sgb_borders(&self) -> bool {
        self.sgb_borders
    }

    /// `writeVideoRegister`; returns the value to store, like the C callback.
    pub fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        let was_window = self.in_window();
        let wy = self.wy;
        match address {
            GB_REG_LCDC => {
                self.lcdc = value;
                let now = self.in_window();
                self.update_window(was_window, now, wy);
            }
            GB_REG_SCY => self.scy = value,
            GB_REG_SCX => self.scx = value,
            GB_REG_WY => {
                self.wy = value;
                let now = self.in_window();
                self.update_window(was_window, now, wy);
            }
            GB_REG_WX => {
                self.wx = value;
                let now = self.in_window();
                self.update_window(was_window, now, wy);
            }
            GB_REG_BGP => {
                self.lookup[0] = value & 3;
                self.lookup[1] = (value >> 2) & 3;
                self.lookup[2] = (value >> 4) & 3;
                self.lookup[3] = (value >> 6) & 3;
                self.lookup[PAL_HIGHLIGHT_BG as usize] = 0x80 | (value & 3);
                self.lookup[PAL_HIGHLIGHT_BG as usize + 1] = 0x80 | ((value >> 2) & 3);
                self.lookup[PAL_HIGHLIGHT_BG as usize + 2] = 0x80 | ((value >> 4) & 3);
                self.lookup[PAL_HIGHLIGHT_BG as usize + 3] = 0x80 | ((value >> 6) & 3);
            }
            GB_REG_OBP0 => {
                self.lookup[PAL_OBJ as usize] = value & 3;
                self.lookup[PAL_OBJ as usize + 1] = (value >> 2) & 3;
                self.lookup[PAL_OBJ as usize + 2] = (value >> 4) & 3;
                self.lookup[PAL_OBJ as usize + 3] = (value >> 6) & 3;
                self.lookup[PAL_HIGHLIGHT_OBJ as usize] = 0x80 | (value & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 1] = 0x80 | ((value >> 2) & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 2] = 0x80 | ((value >> 4) & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 3] = 0x80 | ((value >> 6) & 3);
            }
            GB_REG_OBP1 => {
                self.lookup[PAL_OBJ as usize + 4] = value & 3;
                self.lookup[PAL_OBJ as usize + 5] = (value >> 2) & 3;
                self.lookup[PAL_OBJ as usize + 6] = (value >> 4) & 3;
                self.lookup[PAL_OBJ as usize + 7] = (value >> 6) & 3;
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 4] = 0x80 | (value & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 5] = 0x80 | ((value >> 2) & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 6] = 0x80 | ((value >> 4) & 3);
                self.lookup[PAL_HIGHLIGHT_OBJ as usize + 7] = 0x80 | ((value >> 6) & 3);
            }
            _ => {}
        }
        value
    }

    /// `writePalette`.
    pub fn write_palette(&mut self, index: i32, value: u16) {
        assert!(
            (0..192).contains(&index),
            "palette index {index} out of range"
        );
        let mut color = from_555(value);
        if self.model.is_sgb() {
            if index >= PAL_SGB_BORDER as i32 && index & 0xF == 0 {
                color = self.palette[0];
            } else if !self.model.is_cgb() {
                if index < 0x10 && index != 0 && index & 3 == 0 {
                    color = self.palette[0];
                } else if index > PAL_HIGHLIGHT as i32
                    && index < PAL_HIGHLIGHT_OBJ as i32
                    && index & 3 == 0
                {
                    color = self.palette[PAL_HIGHLIGHT_BG as usize];
                }
            }
        }
        if self.model == GbModel::AGB {
            let mut r = u32::from(value & 0x1F);
            let mut g = u32::from((value >> 5) & 0x1F);
            let mut b = u32::from((value >> 10) & 0x1F);
            r *= r;
            g *= g;
            b *= b;
            r >>= 2;
            r += r >> 4;
            g >>= 2;
            g += g >> 4;
            b >>= 2;
            b += b >> 4;
            color = r | (g << 8) | (b << 16);
        }
        let idx = index as usize;
        self.palette[idx] = color;
        if idx < PAL_SGB_BORDER as usize && (idx < PAL_OBJ as usize || idx & 3 != 0) {
            self.palette[idx + PAL_HIGHLIGHT as usize] = mix5bit(
                0x10 - i32::from(self.last_highlight_amount),
                color,
                i32::from(self.last_highlight_amount),
                self.highlight_color,
            );
        }

        if self.model.is_sgb() && index == 0 && lcdc_enable(self.lcdc) {
            if !self.model.is_cgb() {
                for i in [0x04, 0x08, 0x0C, 0x40, 0x50, 0x60, 0x70] {
                    self.write_palette(i, value);
                }
            }
            if self.sgb_borders && self.sgb_render_mode == 0 {
                self.regenerate_sgb_border();
            }
        }
    }

    /// `writeVRAM`: the C software renderer only forwards to the cache-set.
    pub fn write_vram(&mut self, _address: u16) {}

    /// `writeOAM`: nothing to do, matching the C callback.
    pub fn write_oam(&mut self, _oam: u16) {}

    /// `writeSGBPacket`.
    pub fn write_sgb_packet(&mut self, data: &[u8]) {
        assert!(data.len() >= 128, "SGB packets are 128 bytes");
        self.sgb_packet.copy_from_slice(&data[..128]);
        self.sgb_command_header = data[0];
        self.sgb_transfer = 0;

        match self.sgb_command_header >> 3 {
            sgb::PAL_SET => {
                self.sgb_packet[1] = data[9];
                if data[9] & 0x80 != 0 {
                    self.load_attribute_file();
                }
            }
            sgb::ATTR_SET => self.load_attribute_file(),
            sgb::ATTR_BLK => {
                let sets = self.sgb_packet[1];
                let mut i = 2usize;
                let mut sets = u32::from(sets);
                while i < usize::from(self.sgb_command_header & 7) << 4 && sets != 0 {
                    self.parse_attr_block(i);
                    i += 6;
                    sets -= 1;
                }
            }
            sgb::ATTR_LIN => {
                let sets = self.sgb_packet[1];
                let mut i = 2usize;
                let mut sets = u32::from(sets);
                while i < usize::from(self.sgb_command_header & 7) << 4 && sets != 0 {
                    self.parse_attr_line(i);
                    i += 1;
                    sets -= 1;
                }
            }
            sgb::ATTR_DIV => self.parse_attr_div(),
            sgb::ATTR_CHR => self.parse_attr_char(),
            sgb::ATRC_EN | sgb::MASK_EN if self.sgb_borders && self.sgb_render_mode == 0 => {
                self.regenerate_sgb_border();
            }
            _ => {}
        }
    }

    /// `GBVideoSoftwareRendererDrawRange`: draws the pixels `[start_x, end_x)` of line `y`.
    pub fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.last_y = y;
        self.last_x = end_x;
        if start_x >= end_x {
            return;
        }

        let mut maps = GB_BASE_MAP;
        if lcdc_tile_map(self.lcdc) {
            maps += GB_SIZE_MAP;
        }
        if self.disable_bg {
            fill_row(&mut self.row, start_x, end_x, 0);
        }
        if lcdc_bg_enable(self.lcdc) || self.model >= GbModel::CGB {
            let wy = i32::from(self.wy) + i32::from(self.current_wy);
            let wx = i32::from(self.wx) + i32::from(self.current_wx) - 7;
            if lcdc_window(self.lcdc) && wy == y && wx <= end_x {
                self.has_window = true;
            }
            if lcdc_window(self.lcdc) && self.has_window && wx <= end_x && !self.disable_win {
                if wx > 0 && !self.disable_bg {
                    Self::draw_background(
                        &self.memory,
                        self.lcdc,
                        self.model,
                        &mut self.row,
                        maps,
                        start_x,
                        wx,
                        i32::from(self.scx) - i32::from(self.offset_scx),
                        i32::from(self.scy) + y - i32::from(self.offset_scy),
                        self.highlight_bg,
                    );
                }

                let mut window_maps = GB_BASE_MAP;
                if lcdc_window_tile_map(self.lcdc) {
                    window_maps += GB_SIZE_MAP;
                }
                Self::draw_background(
                    &self.memory,
                    self.lcdc,
                    self.model,
                    &mut self.row,
                    window_maps,
                    wx,
                    end_x,
                    -wx - i32::from(self.offset_wx),
                    y - wy - i32::from(self.offset_wy),
                    self.highlight_win,
                );
            } else if !self.disable_bg {
                Self::draw_background(
                    &self.memory,
                    self.lcdc,
                    self.model,
                    &mut self.row,
                    maps,
                    start_x,
                    end_x,
                    i32::from(self.scx) - i32::from(self.offset_scx),
                    i32::from(self.scy) + y - i32::from(self.offset_scy),
                    self.highlight_bg,
                );
            }
        } else if !self.disable_bg {
            fill_row(&mut self.row, start_x, end_x, 0);
        }

        if start_x == 0 {
            self.clean_oam(y);
        }
        if lcdc_obj_enable(self.lcdc) && !self.disable_obj {
            for i in 0..self.obj_max {
                let obj = self.obj[i];
                Self::draw_obj(
                    &self.memory,
                    self.lcdc,
                    self.model,
                    &obj,
                    self.highlight_obj[usize::from(obj.index)],
                    self.obj_offset_x,
                    self.obj_offset_y,
                    &mut self.row,
                    start_x,
                    end_x,
                    y,
                );
            }
        }

        let highlight_amount = ((u32::from(self.highlight_amount) + 6) >> 4) as u8;
        if self.last_highlight_amount != highlight_amount {
            self.last_highlight_amount = highlight_amount;
            let weight_a = 0x10 - i32::from(highlight_amount);
            let weight_b = i32::from(highlight_amount);
            for i in 0..PAL_SGB_BORDER as usize {
                if i >= PAL_OBJ as usize && i & 3 == 0 {
                    continue;
                }
                self.palette[i + PAL_HIGHLIGHT as usize] =
                    mix5bit(weight_a, self.palette[i], weight_b, self.highlight_color);
            }
        }

        let Ok(y) = usize::try_from(y) else {
            return;
        };
        if y >= GB_VIDEO_VERTICAL_PIXELS {
            return;
        }
        let sgb_offset = if self.model.is_sgb() && self.sgb_borders {
            self.stride * 40 + 48
        } else {
            0
        };
        let base = self.stride * y + sgb_offset;

        let sgb_pixels = self.model.is_sgb_only();
        let start_x = start_x.max(0) as usize;
        let end_x = usize::try_from(end_x)
            .unwrap_or(0)
            .min(GB_VIDEO_HORIZONTAL_PIXELS);

        match self.sgb_render_mode {
            0 => {
                let mut x = start_x;
                let mut p = if sgb_pixels {
                    self.sgb_attribute_pixel(x, y)
                } else {
                    0
                };
                let aligned = ((start_x + 7) & !7).min(end_x);
                while x < aligned {
                    self.output[base + x] = self.resolve(p, self.row[x]);
                    x += 1;
                }
                let full_end = end_x & !7;
                while x + 7 < full_end {
                    if sgb_pixels {
                        p = self.sgb_attribute_pixel(x, y);
                    }
                    for k in 0..8 {
                        self.output[base + x + k] = self.resolve(p, self.row[x + k]);
                    }
                    x += 8;
                }
                if sgb_pixels {
                    p = self.sgb_attribute_pixel(x, y);
                }
                while x < end_x {
                    self.output[base + x] = self.resolve(p, self.row[x]);
                    x += 1;
                }

                let mask = self.sgb_border_mask[y >> 3];
                if mask != 0 {
                    let local_y = y & 7;
                    let map_ram = self.memory.sgb_map_ram();
                    let char_ram = self.memory.sgb_char_ram();
                    let mut x = start_x;
                    while x < end_x {
                        if mask & (1u32 << (x >> 3)) != 0 {
                            let map_data = load16le(map_ram, (x >> 2) + 12 + (y & !7) * 8 + 320);
                            if sgb_bg_tile(map_data) < 0x100 {
                                let y_flip = if sgb_bg_y_flip(map_data) { 7 } else { 0 };
                                let tile_base = (usize::from(sgb_bg_tile(map_data)) * 16
                                    + (local_y ^ y_flip))
                                    * 2;
                                let tile_data = [
                                    char_ram[tile_base],
                                    char_ram[tile_base + 0x01],
                                    char_ram[tile_base + 0x10],
                                    char_ram[tile_base + 0x11],
                                ];
                                let palette_base = sgb_bg_palette(map_data) * 0x10;
                                let flip = if sgb_bg_x_flip(map_data) { 7 } else { 0 };
                                for i in (0..8).rev() {
                                    let color_selector = tile_data[0] >> i & 0x1
                                        | (tile_data[1] >> i & 0x1) << 1
                                        | (tile_data[2] >> i & 0x1) << 2
                                        | (tile_data[3] >> i & 0x1) << 3;
                                    if color_selector != 0 {
                                        let selector =
                                            (palette_base | u16::from(color_selector)) as usize;
                                        self.output[base + ((x + 7 - i) ^ flip)] =
                                            self.palette[selector];
                                    }
                                }
                            }
                        }
                        x += 8;
                    }
                }
            }
            1 => {}
            2 => {
                for x in start_x..end_x {
                    self.output[base + x] = 0;
                }
            }
            3 => {
                let color = self.palette[0];
                for x in start_x..end_x {
                    self.output[base + x] = color;
                }
            }
            _ => {}
        }
    }

    /// Draws a full scanline: `drawRange(0, 160, y)` followed by `finishScanline(y)`.
    pub fn draw_scanline(&mut self, y: i32) {
        self.draw_range(0, GB_VIDEO_HORIZONTAL_PIXELS as i32, y);
        self.finish_scanline(y);
    }

    /// `finishScanline`.
    pub fn finish_scanline(&mut self, y: i32) {
        self.last_x = 0;
        self.current_wx = 0;

        if self.sgb_transfer != 1 {
            return;
        }
        let offset = 2 * ((y & 7) + (y >> 3) * GB_VIDEO_HORIZONTAL_PIXELS as i32);
        if offset >= 0x1000 {
            return;
        }
        let offset = offset as usize;
        let bank_base = match self.sgb_command_header >> 3 {
            // `SGB_SIZE_CHAR_RAM / 2 * (packet[1] & 1)`.
            sgb::CHR_TRN if self.sgb_packet[1] & 1 != 0 => crate::memory::SGB_SIZE_CHAR_RAM / 2,
            _ => 0,
        };
        let kind = self.sgb_command_header >> 3;
        if !matches!(
            kind,
            sgb::PAL_TRN | sgb::CHR_TRN | sgb::PCT_TRN | sgb::ATTR_TRN
        ) {
            return;
        }
        let mut i = 0;
        let mut wrote = false;
        while i < GB_VIDEO_HORIZONTAL_PIXELS {
            if offset + (i << 1) + 1 >= 0x1000 {
                break;
            }
            let mut hi = 0u8;
            let mut lo = 0u8;
            for (k, shift) in [
                (0usize, 6u32),
                (1, 5),
                (2, 4),
                (3, 3),
                (4, 2),
                (5, 1),
                (6, 0),
            ] {
                hi |= ((self.row[i + k] & 0x2) as u8) << shift;
                lo |= ((self.row[i + k] & 0x1) as u8) << (shift + 1);
            }
            hi |= (self.row[i + 7] & 0x2) as u8 >> 1;
            lo |= (self.row[i + 7] & 0x1) as u8;

            let address = bank_base + offset + (i << 1);
            match kind {
                sgb::PAL_TRN => {
                    self.memory.sgb_pal_ram_mut()[address] = lo;
                    self.memory.sgb_pal_ram_mut()[address + 1] = hi;
                }
                sgb::CHR_TRN => {
                    self.memory.sgb_char_ram_mut()[address] = lo;
                    self.memory.sgb_char_ram_mut()[address + 1] = hi;
                }
                sgb::PCT_TRN => {
                    self.memory.sgb_map_ram_mut()[address] = lo;
                    self.memory.sgb_map_ram_mut()[address + 1] = hi;
                }
                _ => {
                    self.memory.sgb_attribute_files_mut()[address] = lo;
                    self.memory.sgb_attribute_files_mut()[address + 1] = hi;
                }
            }
            wrote = true;
            i += 8;
        }
        self.sgb_transfer_dirty |= wrote;
    }

    /// Whether an SGB transfer command is still capturing its RAM. The C renderer counts the
    /// capture frames in `sgbTransfer` and clears `sgbCommandHeader` once the fifth frame ends.
    #[must_use]
    pub fn sgb_transfer_active(&self) -> bool {
        self.sgb_command_header != 0
            && matches!(
                self.sgb_command_header >> 3,
                sgb::PAL_TRN | sgb::CHR_TRN | sgb::PCT_TRN | sgb::ATTR_TRN
            )
    }

    /// Reports and clears whether [`finish_scanline`](Self::finish_scanline) wrote SGB RAM since
    /// the last call, so a machine that mirrors the renderer's buffers can copy only on change.
    pub fn take_sgb_transfer_dirty(&mut self) -> bool {
        core::mem::take(&mut self.sgb_transfer_dirty)
    }

    /// `finishFrame`.
    pub fn finish_frame(&mut self) {
        if !lcdc_enable(self.lcdc) {
            self.clear_screen();
        }
        if self.model.is_sgb() {
            match self.sgb_command_header >> 3 {
                sgb::PAL_SET | sgb::ATTR_SET => {
                    if self.sgb_packet[1] & 0x40 != 0 {
                        self.sgb_render_mode = 0;
                        if self.sgb_borders {
                            self.regenerate_sgb_border();
                        }
                    }
                }
                sgb::PAL_TRN | sgb::CHR_TRN | sgb::PCT_TRN | sgb::ATRC_EN | sgb::MASK_EN => {
                    if self.sgb_borders && self.sgb_render_mode == 0 {
                        self.regenerate_sgb_border();
                    }
                    self.bump_sgb_transfer();
                }
                sgb::ATTR_TRN => self.bump_sgb_transfer(),
                _ => {}
            }
        }
        self.last_y = GB_VIDEO_VERTICAL_PIXELS as i32;
        self.last_x = 0;
        self.current_wy = 0;
        self.current_wx = 0;
        self.has_window = false;
    }

    /// `enableSGBBorder`.
    pub fn enable_sgb_border(&mut self, enable: bool) {
        if !self.model.is_sgb() {
            return;
        }
        if enable == self.sgb_borders {
            return;
        }
        self.sgb_borders = enable;
        if self.sgb_borders && self.sgb_render_mode == 0 {
            self.regenerate_sgb_border();
        }
    }

    /// `getPixels`: the frame buffer and its row stride.
    #[must_use]
    pub fn get_pixels(&self) -> (&[u32], usize) {
        (&self.output, self.stride)
    }

    /// `putPixels`.
    pub fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        for y in 0..GB_VIDEO_VERTICAL_PIXELS {
            let src = &pixels[stride * y..stride * y + GB_VIDEO_HORIZONTAL_PIXELS];
            let dst =
                &mut self.output[self.stride * y..self.stride * y + GB_VIDEO_HORIZONTAL_PIXELS];
            dst.copy_from_slice(src);
        }
    }

    fn bump_sgb_transfer(&mut self) {
        self.sgb_transfer += 1;
        if self.sgb_transfer == 5 {
            self.sgb_command_header = 0;
        }
    }

    fn load_attribute_file(&mut self) {
        let set = usize::from(self.sgb_packet[1] & 0x3F);
        if set > 0x2C {
            return;
        }
        let mut block = [0u8; 90];
        block.copy_from_slice(&self.memory.sgb_attribute_files()[set * 90..set * 90 + 90]);
        self.memory.sgb_attributes_mut()[..90].copy_from_slice(&block);
    }

    fn parse_attr_block(&mut self, start: usize) {
        let mut block = [0u8; 6];
        block.copy_from_slice(&self.sgb_packet[start..start + 6]);
        let x0 = u32::from(block[2]);
        let x1 = u32::from(block[4]);
        let y0 = u32::from(block[3]);
        let y1 = u32::from(block[5]);
        let p_in = i32::from(block[1] & 3);
        let p_perim = i32::from((block[1] >> 2) & 3);
        let p_out = i32::from((block[1] >> 4) & 3);

        for y in 0..GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
            for x in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                if y > y0 && y < y1 && x > x0 && x < x1 {
                    if block[0] & 1 != 0 {
                        self.set_attribute(x, y, p_in);
                    }
                } else if y < y0 || y > y1 || x < x0 || x > x1 {
                    if block[0] & 4 != 0 {
                        self.set_attribute(x, y, p_out);
                    }
                } else if block[0] & 2 != 0 {
                    self.set_attribute(x, y, p_perim);
                } else if block[0] & 1 != 0 {
                    self.set_attribute(x, y, p_in);
                } else if block[0] & 4 != 0 {
                    self.set_attribute(x, y, p_out);
                }
            }
        }
    }

    fn parse_attr_line(&mut self, start: usize) {
        let byte = self.sgb_packet[start];
        let line = u32::from(byte & 0x1F);
        let pal = i32::from((byte >> 5) & 3);

        if byte & 0x80 != 0 {
            if line > GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                return;
            }
            for x in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                self.set_attribute(x, line, pal);
            }
        } else {
            if line > GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                return;
            }
            for y in 0..GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                self.set_attribute(line, y, pal);
            }
        }
    }

    fn parse_attr_div(&mut self) {
        let p_after = i32::from(self.sgb_packet[1] & 3);
        let p_before = i32::from((self.sgb_packet[1] >> 2) & 3);
        let p_div = i32::from((self.sgb_packet[1] >> 4) & 3);
        let mut attr_x = u32::from(self.sgb_packet[2]);
        if self.sgb_packet[1] & 0x40 != 0 {
            let limit = GB_VIDEO_VERTICAL_PIXELS as u32 / 8;
            if attr_x > limit {
                attr_x = limit;
            }
            let mut j = 0u32;
            while j < attr_x {
                for i in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                    self.set_attribute(i, j, p_before);
                }
                j += 1;
            }
            if attr_x < limit {
                for i in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                    self.set_attribute(i, attr_x, p_div);
                }
            }
            while j < limit {
                for i in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                    self.set_attribute(i, j, p_after);
                }
                j += 1;
            }
        } else {
            let limit = GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8;
            if attr_x > limit {
                attr_x = limit;
            }
            let mut j = 0u32;
            while j < attr_x {
                // The C loop bounds this inner pass by the horizontal tile count, not the
                // vertical one; keep the quirk for bit-exactness.
                for i in 0..GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                    self.set_attribute(j, i, p_before);
                }
                j += 1;
            }
            if attr_x < limit {
                for i in 0..GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                    self.set_attribute(attr_x, i, p_div);
                }
            }
            while j < limit {
                for i in 0..GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                    self.set_attribute(j, i, p_after);
                }
                j += 1;
            }
        }
    }

    fn parse_attr_char(&mut self) {
        let mut attr_x = u32::from(self.sgb_packet[1]);
        let mut attr_y = u32::from(self.sgb_packet[2]);
        if attr_x >= GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
            attr_x = 0;
        }
        if attr_y >= GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
            attr_y = 0;
        }
        let mut sets = u32::from(self.sgb_packet[3]) | (u32::from(self.sgb_packet[4]) << 8);
        let attr_direction = self.sgb_packet[5];
        let mut i = 6usize;
        while i < usize::from(self.sgb_command_header & 7) << 4 && sets != 0 {
            for j in 0..4 {
                if sets == 0 {
                    break;
                }
                let p = self.sgb_packet[i] >> (6 - j * 2);
                self.set_attribute(attr_x, attr_y, i32::from(p & 3));
                if attr_direction != 0 {
                    attr_y += 1;
                    if attr_y >= GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                        attr_y = 0;
                        attr_x += 1;
                    }
                    if attr_x >= GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                        attr_x = 0;
                    }
                } else {
                    attr_x += 1;
                    if attr_x >= GB_VIDEO_HORIZONTAL_PIXELS as u32 / 8 {
                        attr_x = 0;
                        attr_y += 1;
                    }
                    if attr_y >= GB_VIDEO_VERTICAL_PIXELS as u32 / 8 {
                        attr_y = 0;
                    }
                }
                sets -= 1;
            }
            i += 1;
        }
    }

    fn set_attribute(&mut self, x: u32, y: u32, palette: i32) {
        let index = ((x >> 2) + 5 * y) as usize;
        let attributes = self.memory.sgb_attributes_mut();
        let shift = 2 * (3 - (x & 3));
        let mut p = attributes[index];
        p &= !(3u8 << shift);
        p |= (palette as u8) << shift;
        attributes[index] = p;
    }

    fn sgb_attribute_pixel(&self, x: usize, y: usize) -> u16 {
        let mut p = u16::from(self.memory.sgb_attributes()[(x >> 5) + 5 * (y >> 3)]);
        p >>= 6 - ((x / 4) & 0x6);
        p &= 3;
        p <<= 2;
        p
    }

    fn resolve(&self, p: u16, row: u16) -> u32 {
        self.palette[(p | u16::from(self.lookup[usize::from(row & OBJ_PRIO_MASK)])) as usize]
    }

    fn in_window(&self) -> bool {
        lcdc_window(self.lcdc) && GB_VIDEO_HORIZONTAL_PIXELS as i32 + 7 > i32::from(self.wx)
    }

    fn update_window(&mut self, before: bool, after: bool, old_wy: u8) {
        if self.last_y >= GB_VIDEO_VERTICAL_PIXELS as i32 || !(after || before) {
            return;
        }
        if !self.has_window
            && self.last_x == GB_VIDEO_HORIZONTAL_PIXELS as i32
            && self.last_y != i32::from(old_wy)
        {
            return;
        }
        if self.last_y >= i32::from(old_wy) {
            if !after {
                self.current_wy = self.current_wy.wrapping_sub(self.last_y as u8);
                self.has_window = true;
            } else if !before {
                if !self.has_window {
                    self.current_wy = (self.last_y - i32::from(self.wy)) as u8;
                    if self.last_y >= i32::from(self.wy) && self.last_x > i32::from(self.wx) {
                        self.current_wy = self.current_wy.wrapping_add(1);
                    }
                } else {
                    self.current_wy = self.current_wy.wrapping_add(self.last_y as u8);
                }
            } else if self.wy != old_wy {
                self.current_wy = self.current_wy.wrapping_add(old_wy.wrapping_sub(self.wy));
                self.has_window = true;
            }
        }
    }

    fn clear_screen(&mut self) {
        if self.model.is_sgb() {
            return;
        }
        let color = self.palette[0];
        for y in 0..GB_VIDEO_VERTICAL_PIXELS {
            let start = self.stride * y;
            self.output[start..start + GB_VIDEO_HORIZONTAL_PIXELS].fill(color);
        }
    }

    fn regenerate_sgb_border(&mut self) {
        for i in 0..0x40usize {
            let color = load16le(self.memory.sgb_map_ram(), 0x800 + i * 2);
            self.write_palette((i + PAL_SGB_BORDER as usize) as i32, color);
        }

        for y in 0..SGB_VIDEO_VERTICAL_PIXELS {
            let local_y = y & 7;
            if local_y == 0 && (40..184).contains(&y) {
                self.sgb_border_mask[(y - 40) >> 3] = 0;
            }
            for x in (0..SGB_VIDEO_HORIZONTAL_PIXELS).step_by(8) {
                let map_data = load16le(self.memory.sgb_map_ram(), (x >> 2) + (y & !7) * 8);
                if sgb_bg_tile(map_data) >= 0x100 {
                    continue;
                }

                if (48..208).contains(&x) && (40..184).contains(&y) {
                    if local_y == 0 {
                        // C reads eight uint32 words starting at word `tile * 8`, i.e. the
                        // 32 bytes of a 4bpp SGB tile.
                        let tile_base = usize::from(sgb_bg_tile(map_data)) * 32;
                        let char_ram = self.memory.sgb_char_ram();
                        let bits = char_ram[tile_base..tile_base + 32]
                            .iter()
                            .any(|&byte| byte != 0);
                        if bits {
                            self.sgb_border_mask[(y - 40) >> 3] |= 1 << ((x - 48) >> 3);
                        }
                    }
                    continue;
                }

                let y_flip = if sgb_bg_y_flip(map_data) { 7 } else { 0 };
                let tile_base = (usize::from(sgb_bg_tile(map_data)) * 16 + (local_y ^ y_flip)) * 2;
                let char_ram = self.memory.sgb_char_ram();
                let tile_data = [
                    char_ram[tile_base],
                    char_ram[tile_base + 0x01],
                    char_ram[tile_base + 0x10],
                    char_ram[tile_base + 0x11],
                ];

                let base = y * self.stride + x;
                let palette_base = sgb_bg_palette(map_data) * 0x10;

                let x_flip = if sgb_bg_x_flip(map_data) { 7 } else { 0 };
                for i in (0..8usize).rev() {
                    let color_selector = tile_data[0] >> i & 0x1
                        | (tile_data[1] >> i & 0x1) << 1
                        | (tile_data[2] >> i & 0x1) << 2
                        | (tile_data[3] >> i & 0x1) << 3;
                    let selector = (palette_base | u16::from(color_selector)) as usize;
                    self.output[(base + 7 - i) ^ x_flip] = self.palette[selector];
                }
            }
        }
    }

    fn clean_oam(&mut self, y: i32) {
        let sprite_height = if lcdc_obj_size(self.lcdc) { 16 } else { 8 };
        let oam = self.memory.oam();
        let mut o = 0usize;
        let mut ids = [0i16; GB_VIDEO_MAX_LINE_OBJ];
        for i in 0..GB_VIDEO_MAX_OBJ {
            if o >= GB_VIDEO_MAX_LINE_OBJ {
                break;
            }
            let oy = i32::from(oam[i * 4]);
            if y < oy - 16 || y >= oy - 16 + sprite_height {
                continue;
            }
            ids[o] = (i16::from(oam[i * 4 + 1]) << 7) | i as i16;
            o += 1;
        }
        self.obj_max = o;
        if self.model < GbModel::CGB {
            let mut ids2 = [0i16; GB_VIDEO_MAX_LINE_OBJ];
            let mut min = -1i16;
            for entry in ids2.iter_mut().take(o) {
                let mut min2 = 0x7FFFi16;
                for &id in ids.iter().take(o) {
                    if id > min && id < min2 {
                        min2 = id;
                    }
                }
                min = min2;
                *entry = min;
            }
            ids = ids2;
        }
        for i in 0..o {
            let id = (ids[i] & 0x7F) as usize;
            self.obj[i] = Sprite {
                obj: GbObj {
                    y: oam[id * 4],
                    x: oam[id * 4 + 1],
                    tile: oam[id * 4 + 2],
                    attr: oam[id * 4 + 3],
                },
                index: id as u8,
            };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_background(
        memory: &M,
        lcdc: u8,
        model: GbModel,
        row: &mut [u16; ROW_LEN],
        maps: usize,
        start_x: i32,
        end_x: i32,
        sx: i32,
        sy: i32,
        highlight: bool,
    ) {
        let tile_data_unsigned = lcdc_tile_data(lcdc);
        let mut data_base = 0usize;
        if !tile_data_unsigned {
            data_base += 0x1000;
        }
        let top_y = (((sy >> 3) & 0x1F) * 0x20) as usize;
        let bottom_y = (sy & 7) as usize;
        let start_x = start_x.max(0);
        let vram = memory.vram();
        let cgb = model >= GbModel::CGB;
        let bg_enable = lcdc_bg_enable(lcdc);

        let mut x = start_x;
        let remainder = (start_x + sx) & 7;
        if remainder != 0 {
            let start_x2 = start_x + 8 - remainder;
            while x < start_x2 {
                let top_x = (((x + sx) >> 3) & 0x1F) as usize;
                let map_byte = vram[maps + top_x + top_y];
                let bg_tile = if tile_data_unsigned {
                    i32::from(map_byte)
                } else {
                    i32::from(map_byte as i8)
                };
                let mut p = if highlight { PAL_HIGHLIGHT_BG } else { PAL_BG };
                let mut data = data_base;
                let mut local_y = bottom_y;
                let mut bottom_x = 7 - ((x + sx) & 7);
                if cgb {
                    let attrs = vram[maps + GB_SIZE_VRAM_BANK0 + top_x + top_y];
                    p |= u16::from(obj_cgb_palette(attrs)) * 4;
                    if obj_priority(attrs) && bg_enable {
                        p |= OBJ_PRIORITY;
                    }
                    if obj_bank(attrs) {
                        data += GB_SIZE_VRAM_BANK0;
                    }
                    if obj_y_flip(attrs) {
                        local_y = 7 - bottom_y;
                    }
                    if obj_x_flip(attrs) {
                        bottom_x = 7 - bottom_x;
                    }
                }
                let address = data as i32 + (bg_tile * 8 + local_y as i32) * 2;
                let lower = vram[address as usize];
                let upper = vram[address as usize + 1];
                let upper = upper >> bottom_x;
                let lower = lower >> bottom_x;
                row[x as usize] = p | ((u16::from(upper) & 1) << 1) | (u16::from(lower) & 1);
                x += 1;
            }
        }

        while x < end_x {
            let top_x = (((x + sx) >> 3) & 0x1F) as usize;
            let map_byte = vram[maps + top_x + top_y];
            let bg_tile = if tile_data_unsigned {
                i32::from(map_byte)
            } else {
                i32::from(map_byte as i8)
            };
            let mut p = if highlight { PAL_HIGHLIGHT_BG } else { PAL_BG };
            let mut data = data_base;
            let mut local_y = bottom_y;
            let mut flipped = false;
            let attrs = if cgb {
                let attrs = vram[maps + GB_SIZE_VRAM_BANK0 + top_x + top_y];
                p |= u16::from(obj_cgb_palette(attrs)) * 4;
                if obj_priority(attrs) && bg_enable {
                    p |= OBJ_PRIORITY;
                }
                if obj_bank(attrs) {
                    data += GB_SIZE_VRAM_BANK0;
                }
                if obj_y_flip(attrs) {
                    local_y = 7 - bottom_y;
                }
                flipped = obj_x_flip(attrs);
                Some(attrs)
            } else {
                None
            };
            let _ = attrs;
            let address = data as i32 + (bg_tile * 8 + local_y as i32) * 2;
            let lower = vram[address as usize];
            let upper = vram[address as usize + 1];
            for k in 0..8i32 {
                let column = x + k;
                let mut bottom_x = 7 - ((column + sx) & 7);
                if flipped {
                    bottom_x = 7 - bottom_x;
                }
                let upper = upper >> bottom_x;
                let lower = lower >> bottom_x;
                row[column as usize] = p | ((u16::from(upper) & 1) << 1) | (u16::from(lower) & 1);
            }
            x += 8;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_obj(
        memory: &M,
        lcdc: u8,
        model: GbModel,
        obj: &Sprite,
        highlight: bool,
        obj_offset_x: i16,
        obj_offset_y: i16,
        row: &mut [u16; ROW_LEN],
        start_x: i32,
        end_x: i32,
        y: i32,
    ) {
        let obj_x = i32::from(obj.obj.x) + i32::from(obj_offset_x);
        let ix = obj_x - 8;
        if end_x < ix || start_x >= ix + 8 {
            return;
        }
        let mut end_x = end_x;
        let mut start_x = start_x;
        if obj_x < end_x {
            end_x = obj_x;
        }
        if obj_x - 8 > start_x {
            start_x = obj_x - 8;
        }
        if start_x < 0 {
            start_x = 0;
        }

        let mut data = 0usize;
        let size16 = lcdc_obj_size(lcdc);
        let obj_y = i32::from(obj.obj.y) + i32::from(obj_offset_y);
        let mut tile_offset: i32 = 0;
        let bottom_y;
        if obj_y_flip(obj.obj.attr) {
            bottom_y = 7 - ((y - obj_y - 16) & 7);
            if size16 && y - obj_y < -8 {
                tile_offset += 1;
            }
        } else {
            bottom_y = (y - obj_y - 16) & 7;
            if size16 && y - obj_y >= -8 {
                tile_offset += 1;
            }
        }
        if size16 && obj.obj.tile & 1 != 0 {
            tile_offset -= 1;
        }

        let priority = obj_priority(obj.obj.attr);
        let mut mask = if priority { 0x63u16 } else { 0x60 };
        let mut mask2 = if priority { 0 } else { OBJ_PRIORITY | 3 };
        let mut p = if highlight {
            PAL_HIGHLIGHT_OBJ
        } else {
            PAL_OBJ
        };
        if model >= GbModel::CGB {
            p |= u16::from(obj_cgb_palette(obj.obj.attr)) * 4;
            if obj_bank(obj.obj.attr) {
                data += GB_SIZE_VRAM_BANK0;
            }
            if !lcdc_bg_enable(lcdc) {
                mask = 0x60;
                mask2 = OBJ_PRIORITY | 3;
            }
        } else {
            p |= (u16::from(obj_palette(obj.obj.attr)) + 8) * 4;
        }

        let vram = memory.vram();
        let obj_tile = i32::from(obj.obj.tile) + tile_offset;
        let address = data as i32 + (obj_tile * 8 + bottom_y) * 2;
        let lower = vram[address as usize];
        let upper = vram[address as usize + 1];
        let x_flip = obj_x_flip(obj.obj.attr);

        for x in start_x..end_x {
            let mut bottom_x = 7 - ((x - obj_x) & 7);
            if x_flip {
                bottom_x = 7 - bottom_x;
            }
            let bit = 1u8 << bottom_x;
            if (upper | lower) & bit == 0 {
                continue;
            }
            let current = row[x as usize];
            if current & mask == 0 && (current & mask2) <= OBJ_PRIORITY {
                row[x as usize] = p
                    | (((u16::from(upper) >> bottom_x) & 1) << 1)
                    | ((u16::from(lower) >> bottom_x) & 1);
            }
        }
    }
}

fn fill_row(row: &mut [u16; ROW_LEN], start_x: i32, end_x: i32, value: u16) {
    let start = start_x.max(0) as usize;
    let end = usize::try_from(end_x).unwrap_or(0).min(ROW_LEN);
    if start < end {
        row[start..end].fill(value);
    }
}

fn load16le(buffer: &[u8], address: usize) -> u16 {
    u16::from(buffer[address]) | (u16::from(buffer[address + 1]) << 8)
}
