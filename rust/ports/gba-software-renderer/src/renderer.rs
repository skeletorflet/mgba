//! The renderer state, register writes and the scanline pipeline, ported from
//! `src/gba/renderers/video-software.c` and `software-private.h`.

use crate::color::{brighten, darken, from_555, mix5bit, M_COLOR_WHITE};
use crate::pixel::Palette;
use crate::registers as reg;
use crate::sprite::Sprite;

/// Visible scanline width (`GBA_VIDEO_HORIZONTAL_PIXELS`).
pub const GBA_VIDEO_HORIZONTAL_PIXELS: usize = 240;
/// Visible scanline count (`GBA_VIDEO_VERTICAL_PIXELS`).
pub const GBA_VIDEO_VERTICAL_PIXELS: usize = 160;
/// Total scanlines per frame (`VIDEO_VERTICAL_TOTAL_PIXELS`).
pub const VIDEO_VERTICAL_TOTAL_PIXELS: i32 = 228;
/// `ENABLED_MAX`.
pub const ENABLED_MAX: i32 = 4;
/// `MAX_WINDOW`.
pub const MAX_WINDOW: usize = 5;
/// `OBJ_HBLANK_FREE_LENGTH`.
pub const OBJ_HBLANK_FREE_LENGTH: i32 = 954;
/// `OBJ_LENGTH`.
pub const OBJ_LENGTH: i32 = 1210;
/// `BASE_TILE`: byte offset of the OBJ tile region.
pub const BASE_TILE: usize = 0x1_0000;
/// `SOFTWARE_MAGIC`.
pub const SOFTWARE_MAGIC: u32 = 0x6E72_7773;
/// `OFFSET_PRIORITY`.
pub const OFFSET_PRIORITY: u32 = 30;
/// `OFFSET_INDEX`.
pub const OFFSET_INDEX: u32 = 28;

/// `FLAG_PRIORITY`.
pub const FLAG_PRIORITY: u32 = 0xC000_0000;
/// `FLAG_INDEX`.
pub const FLAG_INDEX: u32 = 0x3000_0000;
/// `FLAG_IS_BACKGROUND`.
pub const FLAG_IS_BACKGROUND: u32 = 0x0800_0000;
/// `FLAG_UNWRITTEN`.
pub const FLAG_UNWRITTEN: u32 = 0xFC00_0000;
/// `FLAG_REBLEND`.
pub const FLAG_REBLEND: u32 = 0x0400_0000;
/// `FLAG_TARGET_1`.
pub const FLAG_TARGET_1: u32 = 0x0200_0000;
/// `FLAG_TARGET_2` (the same bit as `FLAG_OBJWIN`).
pub const FLAG_TARGET_2: u32 = 0x0100_0000;
/// `FLAG_OBJWIN`.
pub const FLAG_OBJWIN: u32 = 0x0100_0000;
/// `FLAG_ORDER_MASK`.
pub const FLAG_ORDER_MASK: u32 = 0xF800_0000;

/// `IS_WRITABLE`.
#[must_use]
pub const fn is_writable(pixel: u32) -> bool {
    pixel & 0xFE00_0000 != 0
}

/// `enum GBAVideoBlendEffect`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BlendEffect {
    /// `BLEND_NONE`.
    #[default]
    None,
    /// `BLEND_ALPHA`.
    Alpha,
    /// `BLEND_BRIGHTEN`.
    Brighten,
    /// `BLEND_DARKEN`.
    Darken,
}

impl BlendEffect {
    fn from_bits(bits: u8) -> Self {
        match bits {
            1 => Self::Alpha,
            2 => Self::Brighten,
            3 => Self::Darken,
            _ => Self::None,
        }
    }
}

/// `struct WindowControl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowControl {
    /// `packed`.
    pub packed: u8,
    /// `priority`.
    pub priority: i8,
}

/// `struct GBAVideoWindowRegion`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowRegion {
    /// `end`.
    pub end: u8,
    /// `start`.
    pub start: u8,
}

/// `struct Window`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// `endX`.
    pub end_x: u8,
    /// `control`.
    pub control: WindowControl,
}

/// One of the two hardware windows (`winN`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowN {
    /// Horizontal bounds.
    pub h: WindowRegion,
    /// Vertical bounds.
    pub v: WindowRegion,
    /// Window control bits.
    pub control: WindowControl,
    /// `offsetX`.
    pub offset_x: i16,
    /// Vertical offset applied while stepping.
    pub offset_y: i16,
    /// Whether the window is currently inside its vertical range.
    pub on: bool,
}

/// `struct GBAVideoSoftwareBackground`.
#[derive(Clone, Copy, Debug)]
pub struct Background {
    /// `index`.
    pub index: u32,
    /// `enabled`: `ENABLED_MAX` when fully enabled, a countdown while transitioning.
    pub enabled: i32,
    /// `priority`.
    pub priority: u32,
    /// `charBase` in bytes.
    pub char_base: u32,
    /// `mosaic`.
    pub mosaic: bool,
    /// `multipalette`.
    pub multipalette: bool,
    /// `screenBase` in bytes.
    pub screen_base: u32,
    /// `overflow`.
    pub overflow: bool,
    /// `size`.
    pub size: u32,
    /// `target1`.
    pub target1: bool,
    /// `target2`.
    pub target2: bool,
    /// `x`.
    pub x: u16,
    /// `y`.
    pub y: u16,
    /// `refx`.
    pub refx: i32,
    /// `refy`.
    pub refy: i32,
    /// `dx`.
    pub dx: i16,
    /// `dmx`.
    pub dmx: i16,
    /// `dy`.
    pub dy: i16,
    /// `dmy`.
    pub dmy: i16,
    /// `sx`.
    pub sx: i32,
    /// `sy`.
    pub sy: i32,
    /// `yCache`.
    pub y_cache: i32,
    /// `mapCache`.
    pub map_cache: [u16; 64],
    /// `flags`.
    pub flags: u32,
    /// `objwinFlags`.
    pub objwin_flags: u32,
    /// `objwinForceEnable`.
    pub objwin_force_enable: bool,
    /// `objwinOnly`.
    pub objwin_only: bool,
    /// `variant`.
    pub variant: bool,
    /// `offsetX`.
    pub offset_x: i32,
    /// `offsetY`.
    pub offset_y: i32,
    /// `highlight`.
    pub highlight: bool,
}

impl Default for Background {
    fn default() -> Self {
        Self {
            index: 0,
            enabled: 0,
            priority: 0,
            char_base: 0,
            mosaic: false,
            multipalette: false,
            screen_base: 0,
            overflow: false,
            size: 0,
            target1: false,
            target2: false,
            x: 0,
            y: 0,
            refx: 0,
            refy: 0,
            dx: 256,
            dmx: 0,
            dy: 0,
            dmy: 256,
            sx: 0,
            sy: 0,
            y_cache: -1,
            map_cache: [0; 64],
            flags: 0,
            objwin_flags: 0,
            objwin_force_enable: false,
            objwin_only: false,
            variant: false,
            offset_x: 0,
            offset_y: 0,
            highlight: false,
        }
    }
}

/// Per-scanline cache used by the dirty-scanline optimization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanlineCache {
    /// `io`.
    pub io: [u16; reg::IO_SCANLINE_WORDS],
    /// `scale`.
    pub scale: [[i32; 2]; 2],
    /// `windowOn`.
    pub window_on: [bool; 2],
}

impl Default for ScanlineCache {
    fn default() -> Self {
        Self {
            io: [0; reg::IO_SCANLINE_WORDS],
            scale: [[0; 2]; 2],
            window_on: [false; 2],
        }
    }
}

/// Memory the renderer reads but does not own: VRAM, palette RAM and OAM.
///
/// `vram` is byte-addressed and at least `0x18000` bytes; `palette` has at least 512
/// halfwords; `oam` has at least 512 halfwords (the raw view of `union GBAOAM`).
pub trait RendererHost {
    fn vram(&self) -> &[u8];
    fn palette(&self) -> &[u16];
    fn oam(&self) -> &[u16];
}

/// `struct GBAVideoSoftwareRenderer`.
pub struct Renderer {
    /// `outputBuffer`: 240x160 native pixels.
    pub output_buffer: Vec<u32>,
    /// `outputBufferStride`, in pixels.
    pub output_buffer_stride: usize,
    /// `temporaryBuffer` (host-owned; unused by the ported paths).
    pub temporary_buffer: Option<Vec<u32>>,

    /// `dispcnt`.
    pub dispcnt: u16,
    /// `row` (working scanline).
    pub(crate) row: [u32; GBA_VIDEO_HORIZONTAL_PIXELS],
    /// `spriteLayer`.
    pub(crate) sprite_layer: [u32; GBA_VIDEO_HORIZONTAL_PIXELS],
    /// `spriteCyclesRemaining`.
    pub(crate) sprite_cycles_remaining: i32,

    /// `target1Obj`.
    pub(crate) target1_obj: bool,
    /// `target1Bd`.
    pub(crate) target1_bd: bool,
    /// `target2Obj`.
    pub(crate) target2_obj: bool,
    /// `target2Bd`.
    pub(crate) target2_bd: bool,
    /// `blendDirty`.
    pub(crate) blend_dirty: bool,
    /// `blendEffect`.
    pub(crate) blend_effect: BlendEffect,
    /// `normalPalette`.
    pub(crate) normal_palette: [u32; 512],
    /// `variantPalette`.
    pub(crate) variant_palette: [u32; 512],
    /// `highlightPalette`.
    pub(crate) highlight_palette: [u32; 512],
    /// `highlightVariantPalette`.
    pub(crate) highlight_variant_palette: [u32; 512],

    /// `blda`.
    pub(crate) blda: u16,
    /// `bldb`.
    pub(crate) bldb: u16,
    /// `bldy`.
    pub(crate) bldy: u16,

    /// `mosaic`.
    pub(crate) mosaic: u16,
    /// `stereo`.
    pub(crate) stereo: bool,

    /// `winN`.
    pub(crate) win_n: [WindowN; 2],
    /// `winout`.
    pub(crate) winout: WindowControl,
    /// `objwin`.
    pub(crate) objwin: WindowControl,
    /// `currentWindow`.
    pub(crate) current_window: WindowControl,

    /// `nWindows`.
    pub(crate) n_windows: usize,
    /// `windows`.
    pub(crate) windows: [Window; MAX_WINDOW],

    /// `bg`.
    pub(crate) bg: [Background; 4],

    /// `forceTarget1`.
    pub(crate) force_target1: bool,
    /// `oamDirty`.
    pub(crate) oam_dirty: bool,
    /// `oamMax`.
    pub(crate) oam_max: usize,
    /// `sprites`.
    pub(crate) sprites: [Sprite; 128],
    /// `objOffsetX`.
    pub obj_offset_x: i16,
    /// `objOffsetY`.
    pub obj_offset_y: i16,

    /// `scanlineDirty`.
    pub(crate) scanline_dirty: [u32; 5],
    /// `nextIo`.
    pub(crate) next_io: [u16; reg::IO_SCANLINE_WORDS],
    /// `cache`.
    pub(crate) cache: [ScanlineCache; GBA_VIDEO_VERTICAL_PIXELS],
    /// `nextY`.
    pub(crate) next_y: i32,

    /// `start`.
    pub(crate) start: i32,
    /// `end`.
    pub(crate) end: i32,

    /// `lastHighlightAmount`.
    pub(crate) last_highlight_amount: u8,

    /// `d.disableBG`.
    pub disable_bg: [bool; 4],
    /// `d.disableOBJ`.
    pub disable_obj: bool,
    /// `d.disableWIN`.
    pub disable_win: [bool; 2],
    /// `d.disableOBJWIN`.
    pub disable_objwin: bool,
    /// `d.highlightBG`.
    pub highlight_bg: [bool; 4],
    /// `d.highlightOBJ`.
    pub highlight_obj: [bool; 128],
    /// `d.highlightColor`.
    pub highlight_color: u32,
    /// `d.highlightAmount`.
    pub highlight_amount: u8,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

/// Little-endian 16-bit load from VRAM at a byte address.
pub(crate) fn load16(vram: &[u8], address: usize) -> u16 {
    u16::from_le_bytes([vram[address], vram[address + 1]])
}

/// Little-endian 32-bit load from VRAM at a byte address.
pub(crate) fn load32(vram: &[u8], address: usize) -> u32 {
    u32::from_le_bytes([
        vram[address],
        vram[address + 1],
        vram[address + 2],
        vram[address + 3],
    ])
}

/// Big-endian 32-bit load (`LOAD_32BE`).
pub(crate) fn load32_be(vram: &[u8], address: usize) -> u32 {
    u32::from_be_bytes([
        vram[address],
        vram[address + 1],
        vram[address + 2],
        vram[address + 3],
    ])
}

impl Renderer {
    /// `GBAVideoSoftwareRendererCreate`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            output_buffer: vec![0; GBA_VIDEO_HORIZONTAL_PIXELS * GBA_VIDEO_VERTICAL_PIXELS],
            output_buffer_stride: GBA_VIDEO_HORIZONTAL_PIXELS,
            temporary_buffer: None,
            dispcnt: 0,
            row: [0; GBA_VIDEO_HORIZONTAL_PIXELS],
            sprite_layer: [0; GBA_VIDEO_HORIZONTAL_PIXELS],
            sprite_cycles_remaining: 0,
            target1_obj: false,
            target1_bd: false,
            target2_obj: false,
            target2_bd: false,
            blend_dirty: false,
            blend_effect: BlendEffect::None,
            normal_palette: [0; 512],
            variant_palette: [0; 512],
            highlight_palette: [0; 512],
            highlight_variant_palette: [0; 512],
            blda: 0,
            bldb: 0,
            bldy: 0,
            mosaic: 0,
            stereo: false,
            win_n: [WindowN::default(); 2],
            winout: WindowControl::default(),
            objwin: WindowControl::default(),
            current_window: WindowControl::default(),
            n_windows: 0,
            windows: [Window::default(); MAX_WINDOW],
            bg: [Background::default(); 4],
            force_target1: false,
            oam_dirty: false,
            oam_max: 0,
            sprites: [Sprite::default(); 128],
            obj_offset_x: 0,
            obj_offset_y: 0,
            scanline_dirty: [0; 5],
            next_io: [0; reg::IO_SCANLINE_WORDS],
            cache: [ScanlineCache::default(); GBA_VIDEO_VERTICAL_PIXELS],
            next_y: 0,
            start: 0,
            end: 0,
            last_highlight_amount: 0,
            disable_bg: [false; 4],
            disable_obj: false,
            disable_win: [false; 2],
            disable_objwin: false,
            highlight_bg: [false; 4],
            highlight_obj: [false; 128],
            highlight_color: M_COLOR_WHITE,
            highlight_amount: 0,
        }
    }

    /// `GBAVideoSoftwareRendererInit`.
    pub fn init<H: RendererHost + ?Sized>(&mut self, host: &H) {
        self.reset(host);
        for y in 0..GBA_VIDEO_VERTICAL_PIXELS {
            let base = self.output_buffer_stride * y;
            self.output_buffer[base..base + GBA_VIDEO_HORIZONTAL_PIXELS].fill(M_COLOR_WHITE);
        }
    }

    /// `_GBACoreAdjustVideoLayer`: offsets one layer and invalidates every cached scanline.
    ///
    /// `id` is the `GBA_LAYER_*` index (`0..=3` backgrounds, `4` objects, `5..=6` the two
    /// hardware windows); an out-of-range id is ignored exactly like the C switch's `default`.
    pub fn set_layer_offset(&mut self, id: usize, x: i32, y: i32) {
        match id {
            0..=3 => {
                self.bg[id].offset_x = x;
                self.bg[id].offset_y = y;
            }
            4 => {
                self.obj_offset_x = x as i16;
                self.obj_offset_y = y as i16;
                self.oam_dirty = true;
            }
            5 | 6 => {
                self.win_n[id - 5].offset_x = x as i16;
                self.win_n[id - 5].offset_y = y as i16;
            }
            _ => return,
        }
        self.scanline_dirty.fill(u32::MAX);
    }

    /// `GBA_LAYER_OBJ`: moves every sprite by `(x, y)`.
    pub fn set_obj_offset(&mut self, x: i32, y: i32) {
        self.set_layer_offset(4, x, y);
    }

    /// `GBA_LAYER_WIN0 + index`: moves one hardware window by `(x, y)`.
    pub fn set_window_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < self.win_n.len() {
            self.set_layer_offset(5 + index, x, y);
        }
    }

    /// `GBA_LAYER_BG0 + index`: moves one background by `(x, y)`.
    pub fn set_bg_offset(&mut self, index: usize, x: i32, y: i32) {
        if index < self.bg.len() {
            self.set_layer_offset(index, x, y);
        }
    }

    /// `GBAVideoSoftwareRendererReset`.
    pub fn reset<H: RendererHost + ?Sized>(&mut self, host: &H) {
        self.dispcnt = 0x0080;
        self.target1_obj = false;
        self.target1_bd = false;
        self.target2_obj = false;
        self.target2_bd = false;
        self.blend_effect = BlendEffect::None;
        let palette = host.palette();
        let mut i = 0;
        while i < 1024 {
            let entry = palette[i >> 1];
            self.write_palette(i as u32, entry);
            i += 2;
        }
        self.blend_dirty = false;
        self.update_palettes();

        self.blda = 0;
        self.bldb = 0;
        self.bldy = 0;

        self.win_n[0] = WindowN {
            control: WindowControl { packed: 0, priority: 0 },
            ..WindowN::default()
        };
        self.win_n[1] = WindowN {
            control: WindowControl { packed: 0, priority: 1 },
            ..WindowN::default()
        };
        self.objwin = WindowControl { packed: 0, priority: 2 };
        self.winout = WindowControl { packed: 0, priority: 3 };
        self.oam_dirty = true;
        self.oam_max = 0;

        self.mosaic = 0;
        self.stereo = false;
        self.next_y = 0;

        self.obj_offset_x = 0;
        self.obj_offset_y = 0;

        self.scanline_dirty = [u32::MAX; 5];
        self.cache = [ScanlineCache::default(); GBA_VIDEO_VERTICAL_PIXELS];
        self.next_io = [0; reg::IO_SCANLINE_WORDS];

        self.last_highlight_amount = 0;

        for (i, bg) in self.bg.iter_mut().enumerate() {
            *bg = Background {
                index: i as u32,
                dx: 256,
                dmy: 256,
                y_cache: -1,
                ..Background::default()
            };
        }
    }

    /// `GBAVideoSoftwareRendererDeinit`: nothing to release.
    pub fn deinit(&mut self) {}

    /// `GBAVideoSoftwareRendererId`.
    #[must_use]
    pub fn renderer_id(&self) -> u32 {
        SOFTWARE_MAGIC
    }

    /// `GBAVideoSoftwareRendererLoadState`: unimplemented in the original.
    pub fn load_state(&mut self, _state: &[u8]) -> bool {
        false
    }

    /// `GBAVideoSoftwareRendererSaveState`: unimplemented in the original.
    #[must_use]
    pub fn save_state(&self) -> Option<Vec<u8>> {
        None
    }

    /// Looks up a native colour in one of the palette tables.
    pub(crate) fn palette(&self, kind: Palette, index: usize) -> u32 {
        match kind {
            Palette::Normal => self.normal_palette[index],
            Palette::Variant => self.variant_palette[index],
            Palette::Highlight => self.highlight_palette[index],
            Palette::HighlightVariant => self.highlight_variant_palette[index],
        }
    }

    fn mark_dirty_scanline(&mut self, y: i32) {
        let y = y as usize;
        self.scanline_dirty[y >> 5] |= 1 << (y & 0x1F);
    }

    fn clean_scanline(&mut self, y: i32) {
        let y = y as usize;
        self.scanline_dirty[y >> 5] &= !(1 << (y & 0x1F));
    }

    /// `GBAVideoSoftwareRendererWriteVideoRegister`.
    pub fn write_video_register(&mut self, address: u32, value: u16) -> u16 {
        let mut value = value;
        match address {
            reg::REG_DISPCNT => {
                value &= 0xFFF7;
                self.dispcnt = value;
                self.update_dispcnt();
            }
            reg::REG_STEREOCNT => {
                self.stereo = value & 1 != 0;
            }
            reg::REG_BG0CNT => {
                value &= 0xDFFF;
                self.write_bgcnt(0, value);
            }
            reg::REG_BG1CNT => {
                value &= 0xDFFF;
                self.write_bgcnt(1, value);
            }
            reg::REG_BG2CNT => {
                self.write_bgcnt(2, value);
            }
            reg::REG_BG3CNT => {
                self.write_bgcnt(3, value);
            }
            reg::REG_BG0HOFS => {
                value &= 0x01FF;
                self.bg[0].x = value;
            }
            reg::REG_BG0VOFS => {
                value &= 0x01FF;
                self.bg[0].y = value;
            }
            reg::REG_BG1HOFS => {
                value &= 0x01FF;
                self.bg[1].x = value;
            }
            reg::REG_BG1VOFS => {
                value &= 0x01FF;
                self.bg[1].y = value;
            }
            reg::REG_BG2HOFS => {
                value &= 0x01FF;
                self.bg[2].x = value;
            }
            reg::REG_BG2VOFS => {
                value &= 0x01FF;
                self.bg[2].y = value;
            }
            reg::REG_BG3HOFS => {
                value &= 0x01FF;
                self.bg[3].x = value;
            }
            reg::REG_BG3VOFS => {
                value &= 0x01FF;
                self.bg[3].y = value;
            }
            reg::REG_BG2PA => {
                self.bg[2].dx = value as i16;
            }
            reg::REG_BG2PB => {
                self.bg[2].dmx = value as i16;
            }
            reg::REG_BG2PC => {
                self.bg[2].dy = value as i16;
            }
            reg::REG_BG2PD => {
                self.bg[2].dmy = value as i16;
            }
            reg::REG_BG2X_LO => {
                write_bgx_lo(&mut self.bg[2], value);
                if self.bg[2].sx != self.cache[self.next_y as usize].scale[0][0] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG2X_HI => {
                write_bgx_hi(&mut self.bg[2], value);
                if self.bg[2].sx != self.cache[self.next_y as usize].scale[0][0] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG2Y_LO => {
                write_bgy_lo(&mut self.bg[2], value);
                if self.bg[2].sy != self.cache[self.next_y as usize].scale[0][1] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG2Y_HI => {
                write_bgy_hi(&mut self.bg[2], value);
                if self.bg[2].sy != self.cache[self.next_y as usize].scale[0][1] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG3PA => {
                self.bg[3].dx = value as i16;
            }
            reg::REG_BG3PB => {
                self.bg[3].dmx = value as i16;
            }
            reg::REG_BG3PC => {
                self.bg[3].dy = value as i16;
            }
            reg::REG_BG3PD => {
                self.bg[3].dmy = value as i16;
            }
            reg::REG_BG3X_LO => {
                write_bgx_lo(&mut self.bg[3], value);
                if self.bg[3].sx != self.cache[self.next_y as usize].scale[1][0] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG3X_HI => {
                write_bgx_hi(&mut self.bg[3], value);
                if self.bg[3].sx != self.cache[self.next_y as usize].scale[1][0] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG3Y_LO => {
                write_bgy_lo(&mut self.bg[3], value);
                if self.bg[3].sy != self.cache[self.next_y as usize].scale[1][1] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BG3Y_HI => {
                write_bgy_hi(&mut self.bg[3], value);
                if self.bg[3].sy != self.cache[self.next_y as usize].scale[1][1] {
                    self.mark_dirty_scanline(self.next_y);
                }
            }
            reg::REG_BLDCNT => {
                self.write_bldcnt(value);
                value &= 0x3FFF;
            }
            reg::REG_BLDALPHA => {
                self.blda = value & 0x1F;
                if self.blda > 0x10 {
                    self.blda = 0x10;
                }
                self.bldb = (value >> 8) & 0x1F;
                if self.bldb > 0x10 {
                    self.bldb = 0x10;
                }
                value &= 0x1F1F;
            }
            reg::REG_BLDY => {
                value &= 0x1F;
                if value > 0x10 {
                    value = 0x10;
                }
                if self.bldy != value {
                    self.bldy = value;
                    self.blend_dirty = true;
                }
            }
            reg::REG_WIN0H => {
                self.win_n[0].h.end = value as u8;
                self.win_n[0].h.start = (value >> 8) as u8;
                if self.win_n[0].h.start > 240 && self.win_n[0].h.start > self.win_n[0].h.end {
                    self.win_n[0].h.start = 0;
                }
                if self.win_n[0].h.end > 240 {
                    self.win_n[0].h.end = 240;
                    if self.win_n[0].h.start > 240 {
                        self.win_n[0].h.start = 240;
                    }
                }
            }
            reg::REG_WIN1H => {
                self.win_n[1].h.end = value as u8;
                self.win_n[1].h.start = (value >> 8) as u8;
                if self.win_n[1].h.start > 240 && self.win_n[1].h.start > self.win_n[1].h.end {
                    self.win_n[1].h.start = 0;
                }
                if self.win_n[1].h.end > 240 {
                    self.win_n[1].h.end = 240;
                    if self.win_n[1].h.start > 240 {
                        self.win_n[1].h.start = 240;
                    }
                }
            }
            reg::REG_WIN0V => {
                self.win_n[0].v.end = value as u8;
                self.win_n[0].v.start = (value >> 8) as u8;
            }
            reg::REG_WIN1V => {
                self.win_n[1].v.end = value as u8;
                self.win_n[1].v.start = (value >> 8) as u8;
            }
            reg::REG_WININ => {
                value &= 0x3F3F;
                self.win_n[0].control.packed = value as u8;
                self.win_n[1].control.packed = (value >> 8) as u8;
            }
            reg::REG_WINOUT => {
                value &= 0x3F3F;
                self.winout.packed = value as u8;
                self.objwin.packed = (value >> 8) as u8;
            }
            reg::REG_MOSAIC => {
                self.mosaic = value;
            }
            _ => {}
        }
        let io_index = (address >> 1) as usize;
        if io_index < reg::IO_SCANLINE_WORDS {
            self.next_io[io_index] = value;
            let next_y = self.next_y as usize;
            if self.cache[next_y].io[io_index] != value {
                self.cache[next_y].io[io_index] = value;
                self.mark_dirty_scanline(self.next_y);
            }
        }
        value
    }

    /// `GBAVideoSoftwareRendererWriteVRAM`.
    pub fn write_vram(&mut self, _address: u32) {
        self.scanline_dirty = [u32::MAX; 5];
        for bg in &mut self.bg {
            bg.y_cache = -1;
        }
    }

    /// `GBAVideoSoftwareRendererWriteOAM`.
    pub fn write_oam(&mut self, _oam: u32) {
        self.oam_dirty = true;
        self.scanline_dirty = [u32::MAX; 5];
    }

    /// `GBAVideoSoftwareRendererWritePalette`.
    pub fn write_palette(&mut self, address: u32, value: u16) {
        let color = from_555(value);
        let index = (address >> 1) as usize;
        self.normal_palette[index] = color;
        match self.blend_effect {
            BlendEffect::Brighten => {
                self.variant_palette[index] = brighten(color, self.bldy as i32);
            }
            BlendEffect::Darken => {
                self.variant_palette[index] = darken(color, self.bldy as i32);
            }
            _ => {}
        }
        let highlight_amount = (self.highlight_amount >> 4) as i32;
        if highlight_amount != 0 {
            self.highlight_palette[index] = mix5bit(
                0x10 - highlight_amount,
                self.normal_palette[index],
                highlight_amount,
                self.highlight_color,
            );
            self.highlight_variant_palette[index] = mix5bit(
                0x10 - highlight_amount,
                self.variant_palette[index],
                highlight_amount,
                self.highlight_color,
            );
        } else {
            self.highlight_palette[index] = self.normal_palette[index];
            self.highlight_variant_palette[index] = self.variant_palette[index];
        }
        self.scanline_dirty = [u32::MAX; 5];
    }

    fn write_bgcnt(&mut self, index: usize, value: u16) {
        let bg = &mut self.bg[index];
        bg.priority = reg::bgcnt_priority(value);
        bg.char_base = reg::bgcnt_char_base(value) << 14;
        bg.mosaic = reg::bgcnt_mosaic(value);
        bg.multipalette = reg::bgcnt_256_color(value);
        bg.screen_base = reg::bgcnt_screen_base(value) << 11;
        bg.overflow = reg::bgcnt_overflow(value);
        bg.size = reg::bgcnt_size(value);
        bg.y_cache = -1;
        self.update_flags(index);
    }

    fn write_bldcnt(&mut self, value: u16) {
        let old_effect = self.blend_effect;
        for (i, bg) in self.bg.iter_mut().enumerate() {
            bg.target1 = reg::bldcnt_target1_bg(value, i);
            bg.target2 = reg::bldcnt_target2_bg(value, i);
        }
        self.blend_effect = BlendEffect::from_bits(reg::bldcnt_effect(value));
        self.target1_obj = reg::bldcnt_target1_obj(value);
        self.target1_bd = reg::bldcnt_target1_bd(value);
        self.target2_obj = reg::bldcnt_target2_obj(value);
        self.target2_bd = reg::bldcnt_target2_bd(value);
        if old_effect != self.blend_effect {
            self.blend_dirty = true;
        }
    }

    fn update_dispcnt(&mut self) {
        for i in 0..4 {
            self.enable_bg(i, reg::dispcnt_bg_enable(self.dispcnt, i));
        }
    }

    fn enable_bg(&mut self, index: usize, active: bool) {
        let was_active = self.bg[index].enabled;
        if !active {
            if self.next_y == 0 || (was_active > 0 && was_active < ENABLED_MAX) {
                self.bg[index].enabled = 0;
            } else if was_active == ENABLED_MAX {
                self.bg[index].enabled = -2;
            }
        } else if was_active == 0 && active {
            if self.next_y == 0 {
                self.bg[index].enabled = ENABLED_MAX;
            } else if reg::dispcnt_mode(self.dispcnt) > 2 {
                self.bg[index].enabled = 2;
            } else {
                self.bg[index].enabled = 1;
            }
        } else if was_active < 0 && active {
            self.bg[index].enabled = ENABLED_MAX;
        }
    }

    pub(crate) fn update_flags(&mut self, index: usize) {
        let background = &self.bg[index];
        let mut flags =
            (background.priority << OFFSET_PRIORITY) | (background.index << OFFSET_INDEX) | FLAG_IS_BACKGROUND;
        if background.target2 {
            flags |= FLAG_TARGET_2;
        }
        let mut objwin_flags = flags;
        if self.blend_effect == BlendEffect::Alpha {
            if self.blda == 0x10 && self.bldb == 0 {
                flags &= !FLAG_TARGET_2;
                objwin_flags &= !FLAG_TARGET_2;
            } else if background.target1 {
                if reg::window_control_blend_enable(self.current_window.packed) {
                    flags |= FLAG_TARGET_1;
                }
                if reg::window_control_blend_enable(self.objwin.packed) {
                    objwin_flags |= FLAG_TARGET_1;
                }
            }
        }
        let variant = background.target1
            && reg::window_control_blend_enable(self.current_window.packed)
            && matches!(self.blend_effect, BlendEffect::Brighten | BlendEffect::Darken);
        let bg = &mut self.bg[index];
        bg.flags = flags;
        bg.objwin_flags = objwin_flags;
        bg.variant = variant;
    }

    fn step_window(&mut self, y: i32) {
        for win in &mut self.win_n {
            if y == i32::from(win.v.start) + i32::from(win.offset_y) {
                win.on = true;
            }
            if y == i32::from(win.v.end) + i32::from(win.offset_y) {
                win.on = false;
            }
        }
    }

    fn prepare_window(&mut self) {
        let objwin_slow_path = reg::dispcnt_objwin_enable(self.dispcnt);
        if objwin_slow_path {
            for i in 0..4 {
                self.bg[i].objwin_force_enable = reg::window_control_bg_enable(self.objwin.packed, i)
                    && reg::window_control_bg_enable(self.current_window.packed, i);
                self.bg[i].objwin_only = !reg::window_control_bg_enable(self.objwin.packed, i);
            }
        }
        match reg::dispcnt_mode(self.dispcnt) {
            0 => {
                if self.bg[0].enabled == ENABLED_MAX {
                    self.update_flags(0);
                }
                if self.bg[1].enabled == ENABLED_MAX {
                    self.update_flags(1);
                }
                if self.bg[3].enabled == ENABLED_MAX {
                    self.update_flags(3);
                }
                if self.bg[2].enabled == ENABLED_MAX {
                    self.update_flags(2);
                }
            }
            2 => {
                if self.bg[3].enabled == ENABLED_MAX {
                    self.update_flags(3);
                }
                if self.bg[2].enabled == ENABLED_MAX {
                    self.update_flags(2);
                }
            }
            3..=5 => {
                if self.bg[2].enabled == ENABLED_MAX {
                    self.update_flags(2);
                }
            }
            _ => {
                if self.bg[0].enabled == ENABLED_MAX {
                    self.update_flags(0);
                }
                if self.bg[1].enabled == ENABLED_MAX {
                    self.update_flags(1);
                }
                if self.bg[2].enabled == ENABLED_MAX {
                    self.update_flags(2);
                }
            }
        }
    }

    /// `GBAVideoSoftwareRendererPreprocessBuffer`.
    pub(crate) fn preprocess_buffer(&mut self) {
        for x in (0..GBA_VIDEO_HORIZONTAL_PIXELS).step_by(4) {
            self.sprite_layer[x] = FLAG_UNWRITTEN;
            self.sprite_layer[x + 1] = FLAG_UNWRITTEN;
            self.sprite_layer[x + 2] = FLAG_UNWRITTEN;
            self.sprite_layer[x + 3] = FLAG_UNWRITTEN;
        }

        self.windows[0].end_x = GBA_VIDEO_HORIZONTAL_PIXELS as u8;
        self.n_windows = 1;
        if reg::dispcnt_win0_enable(self.dispcnt)
            || reg::dispcnt_win1_enable(self.dispcnt)
            || reg::dispcnt_objwin_enable(self.dispcnt)
        {
            self.windows[0].control = self.winout;
            if reg::dispcnt_win1_enable(self.dispcnt) && !self.disable_win[1] && self.win_n[1].on {
                self.break_window(self.win_n[1]);
            }
            if reg::dispcnt_win0_enable(self.dispcnt) && !self.disable_win[0] && self.win_n[0].on {
                self.break_window(self.win_n[0]);
            }
        } else {
            self.windows[0].control.packed = 0xFF;
        }

        self.update_dispcnt();

        if self.last_highlight_amount != self.highlight_amount {
            self.last_highlight_amount = self.highlight_amount;
            if self.last_highlight_amount != 0 {
                self.blend_dirty = true;
            }
        }

        if self.blend_dirty {
            self.update_palettes();
            self.blend_dirty = false;
        }
        self.force_target1 = false;

        let mut x = 0;
        for w in 0..self.n_windows {
            let backdrop = self.backdrop_for_window(w);
            let end = self.windows[w].end_x as usize;
            // The original writes up to three leading pixels to reach 4-pixel alignment, even
            // when that crosses this window's own end. Those pixels belong to the next window.
            while x & 3 != 0 {
                self.row[x] = backdrop;
                x += 1;
            }
            while x + 3 < end {
                self.row[x] = backdrop;
                self.row[x + 1] = backdrop;
                self.row[x + 2] = backdrop;
                self.row[x + 3] = backdrop;
                x += 4;
            }
            while x < end {
                self.row[x] = backdrop;
                x += 1;
            }
        }

        for i in 0..4 {
            self.bg[i].highlight = self.highlight_bg[i];
        }
    }

    fn backdrop_for_window(&self, w: usize) -> u32 {
        let mut backdrop = FLAG_UNWRITTEN | FLAG_PRIORITY | FLAG_IS_BACKGROUND;
        if !self.target1_bd
            || self.blend_effect == BlendEffect::None
            || self.blend_effect == BlendEffect::Alpha
            || !reg::window_control_blend_enable(self.windows[w].control.packed)
        {
            backdrop |= self.normal_palette[0];
        } else {
            backdrop |= self.variant_palette[0];
        }
        backdrop
    }

    fn break_window(&mut self, win: WindowN) {
        if win.h.end > 240 || win.h.end < win.h.start {
            let mut splits = [win; 2];
            splits[0].h.start = 0;
            splits[1].h.end = 240;
            self.break_window_inner(splits[0]);
            self.break_window_inner(splits[1]);
        } else {
            self.break_window_inner(win);
        }
    }

    fn break_window_inner(&mut self, win: WindowN) {
        let mut start_x = 0u8;
        if win.h.end == 0 {
            return;
        }
        let mut active_window = 0;
        while active_window < self.n_windows {
            if win.h.start < self.windows[active_window].end_x {
                let old_window = self.windows[active_window];
                if win.h.start > start_x {
                    let next_window = self.n_windows;
                    self.n_windows += 1;
                    if next_window < MAX_WINDOW {
                        let mut n = next_window;
                        while n > active_window {
                            self.windows[n] = self.windows[n - 1];
                            n -= 1;
                        }
                    }
                    self.windows[active_window].end_x = win.h.start;
                    active_window += 1;
                }
                self.windows[active_window].control = win.control;
                self.windows[active_window].end_x = win.h.end;
                if win.h.end >= old_window.end_x {
                    active_window += 1;
                    while self.n_windows > active_window + 1
                        && win.h.end >= self.windows[active_window].end_x
                    {
                        self.windows[active_window] = self.windows[active_window + 1];
                        self.n_windows -= 1;
                    }
                } else {
                    active_window += 1;
                    let next_window = self.n_windows;
                    self.n_windows += 1;
                    if next_window < MAX_WINDOW {
                        let mut n = next_window;
                        while n > active_window {
                            self.windows[n] = self.windows[n - 1];
                            n -= 1;
                        }
                    }
                    self.windows[active_window] = old_window;
                }
                break;
            }
            start_x = self.windows[active_window].end_x;
            active_window += 1;
        }
    }

    /// `GBAVideoSoftwareRendererPostprocessBuffer`.
    pub(crate) fn postprocess_buffer(&mut self) {
        if (self.force_target1
            || self.bg[0].target1
            || self.bg[1].target1
            || self.bg[2].target1
            || self.bg[3].target1)
            && self.target2_bd
        {
            let mut x = 0;
            for w in 0..self.n_windows {
                let backdrop = self.backdrop_for_window(w) & 0x00FF_FFFF;
                let end = self.windows[w].end_x as usize;
                while x < end {
                    let color = self.row[x];
                    if color & FLAG_TARGET_1 != 0 {
                        self.row[x] = mix5bit(self.bldb as i32, backdrop, self.blda as i32, color);
                    }
                    x += 1;
                }
            }
        }
        if self.force_target1
            && matches!(
                self.blend_effect,
                BlendEffect::Darken | BlendEffect::Brighten
            )
        {
            let mut x = 0;
            for w in 0..self.n_windows {
                let end = self.windows[w].end_x as usize;
                let mut mask = FLAG_REBLEND | FLAG_IS_BACKGROUND;
                let mut match_flags = FLAG_REBLEND;
                let obj_blend = reg::window_control_blend_enable(self.objwin.packed);
                let win_blend = reg::window_control_blend_enable(self.windows[w].control.packed);
                if reg::dispcnt_objwin_enable(self.dispcnt) && obj_blend != win_blend {
                    mask |= FLAG_OBJWIN;
                    if obj_blend {
                        match_flags |= FLAG_OBJWIN;
                    }
                } else if !win_blend {
                    x = end;
                    continue;
                }
                while x < end {
                    let color = self.row[x];
                    if color & mask == match_flags {
                        self.row[x] = if self.blend_effect == BlendEffect::Darken {
                            darken(color, self.bldy as i32)
                        } else {
                            brighten(color, self.bldy as i32)
                        };
                    }
                    x += 1;
                }
            }
        }
    }

    /// `_updatePalettes`.
    pub(crate) fn update_palettes(&mut self) {
        if self.blend_effect == BlendEffect::Brighten {
            let bldy = self.bldy as i32;
            for i in 0..512 {
                self.variant_palette[i] = brighten(self.normal_palette[i], bldy);
            }
        } else if self.blend_effect == BlendEffect::Darken {
            let bldy = self.bldy as i32;
            for i in 0..512 {
                self.variant_palette[i] = darken(self.normal_palette[i], bldy);
            }
        } else {
            self.variant_palette = self.normal_palette;
        }
        let highlight_amount = (self.highlight_amount >> 4) as i32;
        if highlight_amount != 0 {
            for i in 0..512 {
                self.highlight_palette[i] = mix5bit(
                    0x10 - highlight_amount,
                    self.normal_palette[i],
                    highlight_amount,
                    self.highlight_color,
                );
                self.highlight_variant_palette[i] = mix5bit(
                    0x10 - highlight_amount,
                    self.variant_palette[i],
                    highlight_amount,
                    self.highlight_color,
                );
            }
        }
    }

    pub(crate) fn layer_enabled(&self, index: usize, priority: u32) -> bool {
        !self.disable_bg[index]
            && self.bg[index].enabled == ENABLED_MAX
            && (reg::window_control_bg_enable(self.current_window.packed, index)
                || (reg::dispcnt_objwin_enable(self.dispcnt)
                    && reg::window_control_bg_enable(self.objwin.packed, index)))
            && self.bg[index].priority == priority
    }

    /// `GBAVideoSoftwareRendererDrawScanline`.
    pub fn draw_scanline<H: RendererHost + ?Sized>(&mut self, host: &H, y: i32) {
        self.next_y = if y == GBA_VIDEO_VERTICAL_PIXELS as i32 - 1 {
            0
        } else {
            y + 1
        };

        let yd = y as usize;
        let mut dirty = self.scanline_dirty[yd >> 5] & (1 << (yd & 0x1F)) != 0;
        if self.next_io != self.cache[yd].io {
            self.cache[yd].io = self.next_io;
            dirty = true;
        }

        if reg::dispcnt_mode(self.dispcnt) != 0
            && (self.cache[yd].scale[0][0] != self.bg[2].sx
                || self.cache[yd].scale[0][1] != self.bg[2].sy
                || self.cache[yd].scale[1][0] != self.bg[3].sx
                || self.cache[yd].scale[1][1] != self.bg[3].sy)
        {
            dirty = true;
        }
        self.cache[yd].scale[0][0] = self.bg[2].sx;
        self.cache[yd].scale[0][1] = self.bg[2].sy;
        self.cache[yd].scale[1][0] = self.bg[3].sx;
        self.cache[yd].scale[1][1] = self.bg[3].sy;

        self.step_window(y);
        if self.cache[yd].window_on[0] != self.win_n[0].on
            || self.cache[yd].window_on[1] != self.win_n[1].on
        {
            dirty = true;
        }
        self.cache[yd].window_on[0] = self.win_n[0].on;
        self.cache[yd].window_on[1] = self.win_n[1].on;

        if !dirty {
            if reg::dispcnt_mode(self.dispcnt) != 0 {
                if self.bg[2].enabled == ENABLED_MAX {
                    self.bg[2].sx += i32::from(self.bg[2].dmx);
                    self.bg[2].sy += i32::from(self.bg[2].dmy);
                }
                if self.bg[3].enabled == ENABLED_MAX {
                    self.bg[3].sx += i32::from(self.bg[3].dmx);
                    self.bg[3].sy += i32::from(self.bg[3].dmy);
                }
            }
            return;
        }

        self.clean_scanline(y);

        if reg::dispcnt_forced_blank(self.dispcnt) {
            let base = self.output_buffer_stride * yd;
            self.output_buffer[base..base + GBA_VIDEO_HORIZONTAL_PIXELS].fill(M_COLOR_WHITE);
            return;
        }

        self.preprocess_buffer();
        self.sprite_cycles_remaining = if reg::dispcnt_hblank_interval_free(self.dispcnt) {
            OBJ_HBLANK_FREE_LENGTH
        } else {
            OBJ_LENGTH
        };
        let sprite_layers = self.preprocess_sprite_layer(host, y);

        self.end = 0;
        for w in 0..self.n_windows {
            self.start = self.end;
            self.end = i32::from(self.windows[w].end_x);
            self.current_window = self.windows[w].control;
            self.prepare_window();
            for priority in 0..4u32 {
                if sprite_layers & (1 << priority) != 0 {
                    self.postprocess_sprite(priority);
                }
                if self.layer_enabled(0, priority) && reg::dispcnt_mode(self.dispcnt) < 2 {
                    self.draw_background_mode0(host, 0, y);
                }
                if self.layer_enabled(1, priority) && reg::dispcnt_mode(self.dispcnt) < 2 {
                    self.draw_background_mode0(host, 1, y);
                }
                if self.layer_enabled(2, priority) {
                    match reg::dispcnt_mode(self.dispcnt) {
                        0 => self.draw_background_mode0(host, 2, y),
                        1 | 2 => self.draw_background_mode2(host, 2, y),
                        3 => self.draw_background_mode3(host, 2, y),
                        4 => self.draw_background_mode4(host, 2, y),
                        5 => self.draw_background_mode5(host, 2, y),
                        _ => {}
                    }
                }
                if self.layer_enabled(3, priority) {
                    match reg::dispcnt_mode(self.dispcnt) {
                        0 => self.draw_background_mode0(host, 3, y),
                        2 => self.draw_background_mode2(host, 3, y),
                        _ => {}
                    }
                }
            }
        }

        self.postprocess_buffer();

        if reg::dispcnt_mode(self.dispcnt) != 0 {
            if self.bg[2].enabled == ENABLED_MAX {
                self.bg[2].sx += i32::from(self.bg[2].dmx);
                self.bg[2].sy += i32::from(self.bg[2].dmy);
            }
            if self.bg[3].enabled == ENABLED_MAX {
                self.bg[3].sx += i32::from(self.bg[3].dmx);
                self.bg[3].sy += i32::from(self.bg[3].dmy);
            }
        }

        for i in 0..4 {
            if self.bg[i].enabled != 0 && self.bg[i].enabled < ENABLED_MAX {
                self.bg[i].enabled += 1;
                self.mark_dirty_scanline(y);
            }
        }

        let base = self.output_buffer_stride * yd;
        if self.stereo {
            let red_blue = crate::color::M_COLOR_RED | crate::color::M_COLOR_BLUE;
            for x in (0..GBA_VIDEO_HORIZONTAL_PIXELS).step_by(4) {
                let source = [
                    self.row[x],
                    self.row[x + 1],
                    self.row[x + 2],
                    self.row[x + 3],
                ];
                self.output_buffer[base + x] =
                    (source[0] & red_blue) | (source[1] & crate::color::M_COLOR_GREEN);
                self.output_buffer[base + x + 1] =
                    (source[1] & red_blue) | (source[0] & crate::color::M_COLOR_GREEN);
                self.output_buffer[base + x + 2] =
                    (source[2] & red_blue) | (source[3] & crate::color::M_COLOR_GREEN);
                self.output_buffer[base + x + 3] =
                    (source[3] & red_blue) | (source[2] & crate::color::M_COLOR_GREEN);
            }
        } else {
            self.output_buffer[base..base + GBA_VIDEO_HORIZONTAL_PIXELS]
                .copy_from_slice(&self.row);
        }
    }

    /// `GBAVideoSoftwareRendererFinishFrame`.
    pub fn finish_frame(&mut self) {
        self.next_y = 0;
        self.temporary_buffer = None;
        self.bg[2].sx = self.bg[2].refx;
        self.bg[2].sy = self.bg[2].refy;
        self.bg[3].sx = self.bg[3].refx;
        self.bg[3].sy = self.bg[3].refy;

        for bg in &mut self.bg {
            if bg.enabled > 0 {
                bg.enabled = ENABLED_MAX;
            }
        }

        for win in &mut self.win_n {
            if i32::from(win.v.end) >= GBA_VIDEO_VERTICAL_PIXELS as i32
                && i32::from(win.v.end) < VIDEO_VERTICAL_TOTAL_PIXELS
            {
                win.on = false;
            }
            if i32::from(win.v.start) >= GBA_VIDEO_VERTICAL_PIXELS as i32
                && i32::from(win.v.start) < VIDEO_VERTICAL_TOTAL_PIXELS
                && win.v.start > win.v.end
            {
                win.on = true;
            }
        }
    }

    /// `GBAVideoSoftwareRendererGetPixels`: returns `(stride, pixels)`.
    #[must_use]
    pub fn get_pixels(&self) -> (usize, &[u32]) {
        (self.output_buffer_stride, &self.output_buffer)
    }

    /// `GBAVideoSoftwareRendererPutPixels`.
    pub fn put_pixels(&mut self, stride: usize, pixels: &[u32]) {
        for i in 0..GBA_VIDEO_VERTICAL_PIXELS {
            let dst = self.output_buffer_stride * i;
            let src = stride * i;
            self.output_buffer[dst..dst + GBA_VIDEO_HORIZONTAL_PIXELS]
                .copy_from_slice(&pixels[src..src + GBA_VIDEO_HORIZONTAL_PIXELS]);
        }
    }
}

fn write_bgx_lo(bg: &mut Background, value: u16) {
    bg.refx = ((bg.refx as u32 & 0xFFFF_0000) | u32::from(value)) as i32;
    bg.sx = bg.refx;
}

fn write_bgx_hi(bg: &mut Background, value: u16) {
    bg.refx = ((bg.refx as u32 & 0x0000_FFFF) | (u32::from(value) << 16)) as i32;
    bg.refx = (bg.refx << 4) >> 4;
    bg.sx = bg.refx;
}

fn write_bgy_lo(bg: &mut Background, value: u16) {
    bg.refy = ((bg.refy as u32 & 0xFFFF_0000) | u32::from(value)) as i32;
    bg.sy = bg.refy;
}

fn write_bgy_hi(bg: &mut Background, value: u16) {
    bg.refy = ((bg.refy as u32 & 0x0000_FFFF) | (u32::from(value) << 16)) as i32;
    bg.refy = (bg.refy << 4) >> 4;
    bg.sy = bg.refy;
}
