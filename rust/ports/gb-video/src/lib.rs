#![forbid(unsafe_code)]
//! Rust port of mGBA's GB video unit, from `src/gb/video.c`.
//!
//! [`Video`] owns the LCD position/state machine, the two scheduler events (`modeEvent` and
//! `frameEvent`), the palettes and the SGB command assembler. [`VideoHost`] replaces the
//! `struct GB*` the C unit dereferences: the I/O page, the model, VRAM and OAM storage, the CPU
//! cycle offset and execution state, IRQ/frame hooks, the CGB HDMA trigger from mode 3 and the
//! SGB multi-controller registers. [`VideoRenderer`] is the rendering seam; the C file's dummy
//! renderer is ported as [`DummyRenderer`].
//!
//! Timing follows the C scheduler exactly: [`Video::tick`] advances a master clock and drains due
//! events in `(when, priority)` order, mode event priority 8 before frame event priority 9, and
//! passes the scheduler's lateness to the callbacks. Events scheduled with a negative delay (the
//! frame event is rescheduled at `-cyclesLate` when VBlank starts) and callbacks that reschedule
//! themselves behave like `mTimingTick`.
//!
//! Out of scope, by construction:
//!
//! - VRAM and OAM live in the host, as in [`VideoHost`], because `video.c` only allocates them for
//!   the machine. `GBVideoSwitchBank` therefore records the bank number; the host applies it.
//! - `video.c` forwards `SCY`/`SCX`/`WY`/`WX` to the renderer through `io.c`; [`Video::write_io`]
//!   models that video-register dispatch. The individual functions keep the C contract of not
//!   storing LCDC/STAT/LYC themselves.
//! - The renderer cache (`mCacheSet`) is not modelled; the dummy renderer's cache calls are the
//!   only place it appears in `video.c`, and the differential oracle keeps it `NULL`.
//! - SGB character/map/palette/attribute RAM lives in [`SgbMemory`] instead of the C renderer
//!   struct, because the renderer seam here is a value. Its reset contents, offsets and command
//!   handling match `GBVideoReset` and `GBVideoWriteSGBPacket`. [`Video::write_sgb_packet`] raises
//!   [`Video::sgb_transfer_pending`] for transfer commands so the machine can mirror the renderer's
//!   captured RAM back into [`Video::sgb`]; in C both units share the same buffers.
//! - Pixel output is only observable where the C renderer is deterministic: the dummy renderer
//!   draws nothing, so the differential tests compare the exact `drawRange`/`finishScanline`/
//!   `finishFrame` call stream rather than pixels.
//! - The CGB BG/OBJ attribute maps are VRAM bytes consumed by renderers, not by `video.c`; this
//!   unit maintains what selects them (VRAM bank, CGB palettes and the mode-3 write gate). The
//!   CPU-side VRAM/OAM access restrictions by mode live in `gb-memory`, which reads
//!   [`Video::mode`] and [`Video::vram_current_bank`]; `_cleanOAM`'s ten-sprite scanline limit is
//!   ported here.

mod sgb_data;

use sgb_data::{DEFAULT_BORDER_CHARDATA, DEFAULT_BORDER_PALETTE, DEFAULT_BORDER_TILEMAP};

/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: i32 = 160;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: i32 = 144;
/// `GB_VIDEO_VBLANK_PIXELS`.
pub const GB_VIDEO_VBLANK_PIXELS: i32 = 10;
/// `GB_VIDEO_VERTICAL_TOTAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_TOTAL_PIXELS: i32 = 154;
/// `GB_VIDEO_MODE_2_LENGTH`.
pub const GB_VIDEO_MODE_2_LENGTH: i32 = 80;
/// `GB_VIDEO_MODE_3_LENGTH_BASE`.
pub const GB_VIDEO_MODE_3_LENGTH_BASE: i32 = 172;
/// `GB_VIDEO_MODE_0_LENGTH_BASE`.
pub const GB_VIDEO_MODE_0_LENGTH_BASE: i32 = 204;
/// `GB_VIDEO_HORIZONTAL_LENGTH`.
pub const GB_VIDEO_HORIZONTAL_LENGTH: i32 = 456;
/// `GB_VIDEO_TOTAL_LENGTH`.
pub const GB_VIDEO_TOTAL_LENGTH: i32 = 70224;
/// `GB_VIDEO_MAX_OBJ`.
pub const GB_VIDEO_MAX_OBJ: usize = 40;
/// `GB_VIDEO_MAX_LINE_OBJ`.
pub const GB_VIDEO_MAX_LINE_OBJ: usize = 10;
/// `SGB_SIZE_CHAR_RAM`.
pub const SGB_SIZE_CHAR_RAM: usize = 0x2000;
/// `SGB_SIZE_MAP_RAM`.
pub const SGB_SIZE_MAP_RAM: usize = 0x1000;
/// `SGB_SIZE_PAL_RAM`.
pub const SGB_SIZE_PAL_RAM: usize = 0x1000;
/// `SGB_SIZE_ATF_RAM`.
pub const SGB_SIZE_ATF_RAM: usize = 0x1000;

/// `GB_SIZE_VRAM`: both CGB banks.
pub const GB_SIZE_VRAM: usize = 0x4000;
/// `GB_SIZE_VRAM_BANK0`.
pub const GB_SIZE_VRAM_BANK0: usize = 0x2000;
/// `GB_SIZE_OAM`.
pub const GB_SIZE_OAM: usize = 0xA0;
/// Size of `GBVideo::palette`.
pub const GB_VIDEO_PALETTE_ENTRIES: usize = 64;
/// Size of `GBVideo::dmgPalette`.
pub const GB_VIDEO_DMG_PALETTE_ENTRIES: usize = 12;

/// `GB_IRQ_VBLANK`.
pub const GB_IRQ_VBLANK: u8 = 0x0;
/// `GB_IRQ_LCDSTAT`.
pub const GB_IRQ_LCDSTAT: u8 = 0x1;

/// `SM83_CORE_FETCH`, tested by `_updateFrameCount`.
pub const SM83_CORE_FETCH: i32 = 3;

/// `GB_REG_IF`.
pub const GB_REG_IF: u8 = 0x0F;
/// `GB_REG_LCDC`.
pub const GB_REG_LCDC: u8 = 0x40;
/// `GB_REG_STAT`.
pub const GB_REG_STAT: u8 = 0x41;
/// `GB_REG_SCY`.
pub const GB_REG_SCY: u8 = 0x42;
/// `GB_REG_SCX`.
pub const GB_REG_SCX: u8 = 0x43;
/// `GB_REG_LY`.
pub const GB_REG_LY: u8 = 0x44;
/// `GB_REG_LYC`.
pub const GB_REG_LYC: u8 = 0x45;
/// `GB_REG_BGP`.
pub const GB_REG_BGP: u8 = 0x47;
/// `GB_REG_OBP0`.
pub const GB_REG_OBP0: u8 = 0x48;
/// `GB_REG_OBP1`.
pub const GB_REG_OBP1: u8 = 0x49;
/// `GB_REG_WY`.
pub const GB_REG_WY: u8 = 0x4A;
/// `GB_REG_WX`.
pub const GB_REG_WX: u8 = 0x4B;
/// `GB_REG_VBK`.
pub const GB_REG_VBK: u8 = 0x4F;
/// `GB_REG_HDMA5`.
pub const GB_REG_HDMA5: u8 = 0x55;
/// `GB_REG_BCPS`.
pub const GB_REG_BCPS: u8 = 0x68;
/// `GB_REG_BCPD`.
pub const GB_REG_BCPD: u8 = 0x69;
/// `GB_REG_OCPS`.
pub const GB_REG_OCPS: u8 = 0x6A;
/// `GB_REG_OCPD`.
pub const GB_REG_OCPD: u8 = 0x6B;

/// `modeEvent` priority (`struct mTimingEvent::priority`).
pub const MODE_EVENT_PRIORITY: u32 = 8;
/// `frameEvent` priority.
pub const FRAME_EVENT_PRIORITY: u32 = 9;

/// `enum GBModel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GbModel(pub u8);

impl GbModel {
    /// `GB_MODEL_AUTODETECT`.
    pub const AUTODETECT: Self = Self(0xFF);
    /// `GB_MODEL_DMG`.
    pub const DMG: Self = Self(0x00);
    /// `GB_MODEL_SGB`.
    pub const SGB: Self = Self(0x20);
    /// `GB_MODEL_MGB`.
    pub const MGB: Self = Self(0x40);
    /// `GB_MODEL_SGB2`.
    pub const SGB2: Self = Self(0x60);
    /// `GB_MODEL_CGB`.
    pub const CGB: Self = Self(0x80);
    /// `GB_MODEL_SCGB`.
    pub const SCGB: Self = Self(0xA0);
    /// `GB_MODEL_AGB`.
    pub const AGB: Self = Self(0xC0);

    /// `gb->model >= GB_MODEL_CGB`.
    #[must_use]
    pub const fn is_cgb(self) -> bool {
        self.0 >= Self::CGB.0
    }

    /// `gb->model & GB_MODEL_SGB`.
    #[must_use]
    pub const fn has_sgb(self) -> bool {
        self.0 & Self::SGB.0 != 0
    }
}

/* ---- register bitfields ---- */

/// `GBRegisterLCDCIsBgEnable`.
#[must_use]
pub const fn lcdc_bg_enable(value: u8) -> bool {
    value & 0x01 != 0
}
/// `GBRegisterLCDCIsObjEnable`.
#[must_use]
pub const fn lcdc_obj_enable(value: u8) -> bool {
    value & 0x02 != 0
}
/// `GBRegisterLCDCIsObjSize`.
#[must_use]
pub const fn lcdc_obj_size(value: u8) -> bool {
    value & 0x04 != 0
}
/// `GBRegisterLCDCIsTileMap`.
#[must_use]
pub const fn lcdc_tile_map(value: u8) -> bool {
    value & 0x08 != 0
}
/// `GBRegisterLCDCIsTileData`.
#[must_use]
pub const fn lcdc_tile_data(value: u8) -> bool {
    value & 0x10 != 0
}
/// `GBRegisterLCDCIsWindow`.
#[must_use]
pub const fn lcdc_window(value: u8) -> bool {
    value & 0x20 != 0
}
/// `GBRegisterLCDCIsWindowTileMap`.
#[must_use]
pub const fn lcdc_window_tile_map(value: u8) -> bool {
    value & 0x40 != 0
}
/// `GBRegisterLCDCIsEnable`.
#[must_use]
pub const fn lcdc_enable(value: u8) -> bool {
    value & 0x80 != 0
}

/// `GBRegisterSTATGetMode`.
#[must_use]
pub const fn stat_mode(value: u8) -> u8 {
    value & 0x03
}
/// `GBRegisterSTATSetMode`.
#[must_use]
pub const fn stat_set_mode(value: u8, mode: u8) -> u8 {
    (value & !0x03) | (mode & 0x03)
}
/// `GBRegisterSTATIsLYC`.
#[must_use]
pub const fn stat_lyc(value: u8) -> bool {
    value & 0x04 != 0
}
/// `GBRegisterSTATSetLYC`.
#[must_use]
pub const fn stat_set_lyc(value: u8, lyc: bool) -> u8 {
    if lyc { value | 0x04 } else { value & !0x04 }
}
/// `GBRegisterSTATClearLYC`.
#[must_use]
pub const fn stat_clear_lyc(value: u8) -> u8 {
    value & !0x04
}
/// `GBRegisterSTATIsHblankIRQ`.
#[must_use]
pub const fn stat_hblank_irq(value: u8) -> bool {
    value & 0x08 != 0
}
/// `GBRegisterSTATIsVblankIRQ`.
#[must_use]
pub const fn stat_vblank_irq(value: u8) -> bool {
    value & 0x10 != 0
}
/// `GBRegisterSTATIsOAMIRQ`.
#[must_use]
pub const fn stat_oam_irq(value: u8) -> bool {
    value & 0x20 != 0
}
/// `GBRegisterSTATIsLYCIRQ`.
#[must_use]
pub const fn stat_lyc_irq(value: u8) -> bool {
    value & 0x40 != 0
}

/// `_statIRQAsserted`.
#[must_use]
pub const fn stat_irq_asserted(stat: u8) -> bool {
    if stat_lyc_irq(stat) && stat_lyc(stat) {
        return true;
    }
    match stat_mode(stat) {
        0 => stat_hblank_irq(stat),
        1 => stat_vblank_irq(stat),
        2 => stat_oam_irq(stat),
        _ => false,
    }
}

/// `GBObjAttributes` bit names from `internal/gb/video.h`.
pub mod obj_attributes {
    /// `CGBPalette` field mask and shift.
    pub const CGB_PALETTE_MASK: u8 = 0x07;
    /// `Bank`.
    pub const BANK: u8 = 0x08;
    /// `Palette`.
    pub const PALETTE: u8 = 0x10;
    /// `XFlip`.
    pub const X_FLIP: u8 = 0x20;
    /// `YFlip`.
    pub const Y_FLIP: u8 = 0x40;
    /// `Priority`.
    pub const PRIORITY: u8 = 0x80;
}

/// `enum GBSGBCommand`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SgbCommand {
    /// `SGB_PAL01`.
    Pal01 = 0,
    /// `SGB_PAL23`.
    Pal23 = 1,
    /// `SGB_PAL03`.
    Pal03 = 2,
    /// `SGB_PAL12`.
    Pal12 = 3,
    /// `SGB_ATTR_BLK`.
    AttrBlk = 4,
    /// `SGB_ATTR_LIN`.
    AttrLin = 5,
    /// `SGB_ATTR_DIV`.
    AttrDiv = 6,
    /// `SGB_ATTR_CHR`.
    AttrChr = 7,
    /// `SGB_SOUND`.
    Sound = 8,
    /// `SGB_SOU_TRN`.
    SouTrn = 9,
    /// `SGB_PAL_SET`.
    PalSet = 10,
    /// `SGB_PAL_TRN`.
    PalTrn = 11,
    /// `SGB_ATRC_EN`.
    AtrcEn = 12,
    /// `SGB_TEST_EN`.
    TestEn = 13,
    /// `SGB_PICON_EN`.
    PiconEn = 14,
    /// `SGB_DATA_SND`.
    DataSnd = 15,
    /// `SGB_DATA_TRN`.
    DataTrn = 16,
    /// `SGB_MLT_REQ`.
    MltReq = 17,
    /// `SGB_JUMP`.
    Jump = 18,
    /// `SGB_CHR_TRN`.
    ChrTrn = 19,
    /// `SGB_PCT_TRN`.
    PctTrn = 20,
    /// `SGB_ATTR_TRN`.
    AttrTrn = 21,
    /// `SGB_ATTR_SET`.
    AttrSet = 22,
    /// `SGB_MASK_EN`.
    MaskEn = 23,
    /// `SGB_OBJ_TRN`.
    ObjTrn = 24,
}

/// `_endMode0`..`_endMode3`, the callback installed in `modeEvent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeEvent {
    /// `_endMode0`.
    EndMode0,
    /// `_endMode1`.
    EndMode1,
    /// `_endMode2`.
    EndMode2,
    /// `_endMode3`.
    EndMode3,
}

/// The machine the video unit runs on.
///
/// The timing seam is [`cycle_delta`](Self::cycle_delta): [`Video`] owns the master clock and the
/// two event deadlines, like the timer port, and reproduces `mTimingSchedule` against that clock.
pub trait VideoHost {
    /// `gb->model`.
    fn model(&self) -> GbModel;

    /// Reads `memory.io[register]`.
    fn read_io(&self, register: u8) -> u8;
    /// Writes `memory.io[register]`.
    fn write_io(&mut self, register: u8, value: u8);

    /// The full `video.vram` array, both banks.
    fn vram(&self) -> &[u8];
    /// The full `video.vram` array, both banks.
    fn vram_mut(&mut self) -> &mut [u8];
    /// `video.oam.raw`.
    fn oam(&self) -> &[u8];
    /// `video.oam.raw`.
    fn oam_mut(&mut self) -> &mut [u8];

    /// `mTiming::relativeCycles`, the CPU's offset from the scheduler master clock.
    fn cycle_delta(&self) -> i32;
    /// `cpu->executionState`.
    fn execution_state(&self) -> i32;
    /// `gb->doubleSpeed`, 0 or 1.
    fn double_speed(&self) -> u32;

    /// `GBUpdateIRQs`.
    fn update_irqs(&mut self);
    /// `GBFrameStarted`.
    fn frame_started(&mut self);
    /// `GBFrameEnded`.
    fn frame_ended(&mut self);
    /// `GBInterrupt` (`mTimingInterrupt`).
    fn interrupt(&mut self);
    /// `mCoreSyncPostFrame`.
    fn post_frame(&mut self);

    /// `memory.isHdma`.
    fn is_hdma(&self) -> bool {
        false
    }
    /// The mode-3 HDMA restart: `hdmaRemaining = 0x10`, `cpuBlocked = true`, deschedule and
    /// reschedule `hdmaEvent` at 0.
    fn hdma_mode3(&mut self) {}

    /// `gb->sgbCurrentController`.
    fn sgb_current_controller(&self) -> u8 {
        0
    }
    /// Writes `gb->sgbCurrentController`.
    fn set_sgb_current_controller(&mut self, _value: u8) {}
    /// `gb->sgbControllers`.
    fn sgb_controllers(&self) -> u8 {
        0
    }
    /// Writes `gb->sgbControllers`.
    fn set_sgb_controllers(&mut self, _value: u8) {}
}

/// The rendering seam used by `video.c`.
///
/// Palette indices are signed in C (`int index`); they become [`i32`] here.
pub trait VideoRenderer {
    /// `init`.
    fn init(&mut self, _model: GbModel, _borders: bool) {}
    /// `deinit`.
    fn deinit(&mut self) {}
    /// `writeVideoRegister`; returns the value the I/O block stores.
    fn write_video_register(&mut self, _address: u16, value: u8) -> u8 {
        value
    }
    /// `writeSGBPacket`.
    fn write_sgb_packet(&mut self, _data: &[u8]) {}
    /// `writeVRAM`.
    fn write_vram(&mut self, _address: u16) {}
    /// `writeOAM`.
    fn write_oam(&mut self, _oam: u16) {}
    /// `writePalette`.
    fn write_palette(&mut self, _index: i32, _value: u16) {}
    /// `drawRange`.
    fn draw_range(&mut self, _start_x: i32, _end_x: i32, _y: i32) {}
    /// `finishScanline`.
    fn finish_scanline(&mut self, _y: i32) {}
    /// `finishFrame`.
    fn finish_frame(&mut self) {}
    /// `enableSGBBorder`.
    fn enable_sgb_border(&mut self, _enable: bool) {}
    /// `sgbRenderMode`, which lives in the C renderer struct.
    fn set_sgb_render_mode(&mut self, _mode: i32) {}
}

/// `GBVideoDummyRenderer`: only forwards palette values (the cache is not modelled).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DummyRenderer;

impl VideoRenderer for DummyRenderer {}

/// The SGB RAM `GBVideoReset` maintains in the renderer struct in C.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SgbMemory {
    /// `renderer->sgbCharRam`.
    pub char_ram: Option<Vec<u8>>,
    /// `renderer->sgbMapRam`.
    pub map_ram: Option<Vec<u8>>,
    /// `renderer->sgbPalRam`.
    pub pal_ram: Option<Vec<u8>>,
    /// `renderer->sgbAttributeFiles`.
    pub attribute_files: Option<Vec<u8>>,
    /// `renderer->sgbAttributes`.
    pub attributes: Option<Vec<u8>>,
    /// `renderer->sgbRenderMode`.
    pub render_mode: i32,
}

impl SgbMemory {
    /// The SGB half of `GBVideoReset`: allocate or clear each block and install the default
    /// border tilemap/chardata and palette.
    pub fn reset(&mut self) {
        let char_ram = self
            .char_ram
            .get_or_insert_with(|| vec![0; SGB_SIZE_CHAR_RAM]);
        char_ram.fill(0);
        char_ram[..DEFAULT_BORDER_CHARDATA.len()].copy_from_slice(&DEFAULT_BORDER_CHARDATA);

        let map_ram = self
            .map_ram
            .get_or_insert_with(|| vec![0; SGB_SIZE_MAP_RAM]);
        map_ram.fill(0);
        map_ram[..DEFAULT_BORDER_TILEMAP.len()].copy_from_slice(&DEFAULT_BORDER_TILEMAP);
        for (i, entry) in DEFAULT_BORDER_PALETTE.iter().enumerate() {
            let offset = 0x800 + i * 2;
            map_ram[offset..offset + 2].copy_from_slice(&entry.to_le_bytes());
        }

        self.pal_ram
            .get_or_insert_with(|| vec![0; SGB_SIZE_PAL_RAM])
            .fill(0);
        self.attribute_files
            .get_or_insert_with(|| vec![0; SGB_SIZE_ATF_RAM])
            .fill(0);
        let attributes = self.attributes.get_or_insert_with(|| vec![0; 90 * 45]);
        attributes.fill(0);
    }

    /// The non-SGB half of `GBVideoReset`: free every SGB block.
    pub fn clear(&mut self) {
        self.char_ram = None;
        self.map_ram = None;
        self.pal_ram = None;
        self.attribute_files = None;
        self.attributes = None;
    }

    fn read_pal_ram(&self, offset: usize) -> u16 {
        match &self.pal_ram {
            Some(ram) if offset + 1 < ram.len() => {
                u16::from_le_bytes([ram[offset], ram[offset + 1]])
            }
            _ => 0,
        }
    }
}

/// The state `GBVideoSerialize` stores for the video unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerializedVideo {
    /// `state->video.x`.
    pub x: i16,
    /// `state->video.ly`.
    pub ly: i16,
    /// `state->video.frameCounter`.
    pub frame_counter: u32,
    /// `state->video.dotCounter`.
    pub dot_clock: i32,
    /// `state->video.vramCurrentBank`.
    pub vram_current_bank: u8,
    /// `GBSerializedVideoFlags::BcpIncrement`.
    pub bcp_increment: bool,
    /// `GBSerializedVideoFlags::OcpIncrement`.
    pub ocp_increment: bool,
    /// `GBSerializedVideoFlags::Mode`.
    pub mode: u8,
    /// `GBSerializedVideoFlags::NotModeEventScheduled`.
    pub not_mode_event_scheduled: bool,
    /// `GBSerializedVideoFlags::NotFrameEventScheduled`.
    pub not_frame_event_scheduled: bool,
    /// `state->video.bcpIndex`.
    pub bcp_index: u16,
    /// `state->video.ocpIndex`.
    pub ocp_index: u16,
    /// `state->video.palette`.
    pub palette: [u16; GB_VIDEO_PALETTE_ENTRIES],
    /// `state->video.nextMode`, relative to the current time.
    pub next_mode: u32,
    /// `state->video.nextFrame`, relative to the current time.
    pub next_frame: u32,
}

impl SerializedVideo {
    /// The packed `GBSerializedVideoFlags` byte.
    #[must_use]
    pub fn flags(&self) -> u8 {
        let mut flags = u8::from(self.bcp_increment) | (u8::from(self.ocp_increment) << 1);
        flags |= (self.mode & 0x03) << 2;
        flags |= u8::from(self.not_mode_event_scheduled) << 4;
        flags |= u8::from(self.not_frame_event_scheduled) << 5;
        flags
    }
}

/// The GB video unit (`struct GBVideo`).
pub struct Video<R = DummyRenderer> {
    renderer: R,

    /// `video->x`.
    pub x: i32,
    /// `video->ly`.
    pub ly: i32,
    /// `video->stat`.
    pub stat: u8,
    /// `video->mode`.
    pub mode: i32,
    /// `video->dotClock`.
    pub dot_clock: i32,
    /// `video->objMax`.
    pub obj_max: i32,

    /// `video->bcpIndex`.
    pub bcp_index: i32,
    /// `video->bcpIncrement`.
    pub bcp_increment: bool,
    /// `video->ocpIndex`.
    pub ocp_index: i32,
    /// `video->ocpIncrement`.
    pub ocp_increment: bool,

    /// `video->sgbCommandHeader`.
    pub sgb_command_header: u8,
    /// `video->sgbBufferIndex`.
    pub sgb_buffer_index: i32,
    /// `video->sgbPacketBuffer`.
    pub sgb_packet_buffer: [u8; 128],

    /// `video->dmgPalette`.
    pub dmg_palette: [u16; GB_VIDEO_DMG_PALETTE_ENTRIES],
    /// `video->palette`.
    pub palette: [u16; GB_VIDEO_PALETTE_ENTRIES],

    /// `video->sgbBorders`.
    pub sgb_borders: bool,

    /// Set when an SGB transfer command (`PAL_TRN`, `CHR_TRN`, `PCT_TRN` or `ATTR_TRN`) has been
    /// assembled and handed to the renderer, whose scanlines capture the transferred RAM. The
    /// machine drains the renderer's copy and clears the flag through
    /// [`Video::take_sgb_transfer_pending`]. In C the video unit and the renderer share the same
    /// buffers, so this handshake has no C counterpart.
    pub sgb_transfer_pending: bool,

    /// `video->frameCounter`.
    pub frame_counter: u32,
    /// `video->frameskip`.
    pub frameskip: i32,
    /// `video->frameskipCounter`.
    pub frameskip_counter: i32,

    /// `video->vramCurrentBank`; the host owns the two banks.
    pub vram_current_bank: i32,
    /// SGB RAM that lives in the renderer struct in C.
    pub sgb: SgbMemory,

    /// `modeEvent.callback`, `None` while `GBVideoInit` has not installed one.
    mode_event: Option<ModeEvent>,
    mode_when: i32,
    mode_scheduled: bool,
    frame_when: i32,
    frame_scheduled: bool,
    master_cycles: i32,
}

impl<R: VideoRenderer> Video<R> {
    /// `GBVideoInit`: default DMG palettes, border flag, no event callback installed.
    pub fn new(renderer: R) -> Self {
        Self {
            renderer,
            x: 0,
            ly: 0,
            stat: 0,
            mode: 0,
            dot_clock: 0,
            obj_max: 0,
            bcp_index: 0,
            bcp_increment: false,
            ocp_index: 0,
            ocp_increment: false,
            sgb_command_header: 0,
            sgb_buffer_index: 0,
            sgb_packet_buffer: [0; 128],
            dmg_palette: [
                0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5, 0x294A, 0x0000, 0x7FFF, 0x56B5,
                0x294A, 0x0000,
            ],
            palette: [0; GB_VIDEO_PALETTE_ENTRIES],
            sgb_borders: true,
            sgb_transfer_pending: false,
            frame_counter: 0,
            frameskip: 0,
            frameskip_counter: 0,
            vram_current_bank: 0,
            sgb: SgbMemory::default(),
            mode_event: None,
            mode_when: 0,
            mode_scheduled: false,
            frame_when: 0,
            frame_scheduled: false,
            master_cycles: 0,
        }
    }

    /// The renderer, e.g. for `renderer->writeVideoRegister` in the I/O dispatch.
    pub fn renderer_mut(&mut self) -> &mut R {
        &mut self.renderer
    }

    /// The renderer.
    pub fn renderer(&self) -> &R {
        &self.renderer
    }

    /// The SGB character/map/palette/attribute RAM the machine and the renderer mirror.
    #[must_use]
    pub fn sgb(&self) -> &SgbMemory {
        &self.sgb
    }

    /// The SGB RAM, mutably, for a renderer that captured a transfer.
    pub fn sgb_mut(&mut self) -> &mut SgbMemory {
        &mut self.sgb
    }

    /// Whether an SGB transfer command was dispatched and its captured RAM is still unread.
    #[must_use]
    pub fn sgb_transfer_pending(&self) -> bool {
        self.sgb_transfer_pending
    }

    /// Consumes the transfer-command flag, exactly as the machine does once it has drained the
    /// renderer's SGB RAM.
    pub fn take_sgb_transfer_pending(&mut self) -> bool {
        core::mem::take(&mut self.sgb_transfer_pending)
    }

    /// The installed `modeEvent.callback`.
    #[must_use]
    pub fn mode_event(&self) -> Option<ModeEvent> {
        self.mode_event
    }

    /// The scheduler master clock (`mTiming::masterCycles`).
    #[must_use]
    pub fn master_cycles(&self) -> i32 {
        self.master_cycles
    }

    /// Sets the scheduler master clock, for tests and deserialization harnesses.
    pub fn set_master_cycles(&mut self, cycles: i32) {
        self.master_cycles = cycles;
    }

    /// `mTimingCurrentTime`: master clock plus the host's CPU offset.
    #[must_use]
    pub fn current_time(&self, host: &impl VideoHost) -> i32 {
        self.master_cycles.wrapping_add(host.cycle_delta())
    }

    /// Absolute deadline of `modeEvent`, valid even when descheduled.
    #[must_use]
    pub fn mode_when(&self) -> i32 {
        self.mode_when
    }

    /// Absolute deadline of `frameEvent`, valid even when descheduled.
    #[must_use]
    pub fn frame_when(&self) -> i32 {
        self.frame_when
    }

    /// `mTimingIsScheduled(&modeEvent)`.
    #[must_use]
    pub fn mode_scheduled(&self) -> bool {
        self.mode_scheduled
    }

    /// `mTimingIsScheduled(&frameEvent)`.
    #[must_use]
    pub fn frame_scheduled(&self) -> bool {
        self.frame_scheduled
    }

    /// `mTimingSchedule(timing, &modeEvent, when)`.
    pub fn schedule_mode(&mut self, host: &impl VideoHost, when: i32) {
        self.mode_when = when.wrapping_add(self.current_time(host));
        self.mode_scheduled = true;
    }

    /// `mTimingDeschedule(timing, &modeEvent)`.
    pub fn deschedule_mode(&mut self) {
        self.mode_scheduled = false;
    }

    /// `mTimingSchedule(timing, &frameEvent, when)`.
    pub fn schedule_frame(&mut self, host: &impl VideoHost, when: i32) {
        self.frame_when = when.wrapping_add(self.current_time(host));
        self.frame_scheduled = true;
    }

    /// `mTimingDeschedule(timing, &frameEvent)`.
    pub fn deschedule_frame(&mut self) {
        self.frame_scheduled = false;
    }

    /// `mTimingNextEvent` over the two video events: cycles until the next one, or [`i32::MAX`].
    #[must_use]
    pub fn next_event_time(&self, host: &impl VideoHost) -> i32 {
        let now = self.current_time(host);
        let mut next = i32::MAX;
        if self.mode_scheduled {
            next = self.mode_when.wrapping_sub(now);
        }
        if self.frame_scheduled {
            let delta = self.frame_when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        }
        next
    }

    /// Advances the master clock by `cycles` and drains every due event in scheduler order.
    ///
    /// Returns the cycle distance to the next pending event (or `i32::MAX` when none is queued);
    /// callbacks receive `cyclesLate = masterCycles - event.when`, exactly like `mTimingTick`.
    pub fn tick(&mut self, host: &mut impl VideoHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles);
        loop {
            let mode_delta = if self.mode_scheduled {
                self.mode_when.wrapping_sub(self.master_cycles)
            } else {
                i32::MAX
            };
            let frame_delta = if self.frame_scheduled {
                self.frame_when.wrapping_sub(self.master_cycles)
            } else {
                i32::MAX
            };
            let mode_due = mode_delta <= 0;
            let frame_due = frame_delta <= 0;
            if !mode_due && !frame_due {
                break;
            }
            // Priorities 8 (mode) and 9 (frame): at equal deadlines mode fires first.
            let fire_frame = !mode_due || (frame_due && frame_delta < mode_delta);
            if fire_frame {
                let when = self.frame_when;
                self.frame_scheduled = false;
                let late = self.master_cycles.wrapping_sub(when) as u32;
                self.update_frame_count(host, late);
            } else {
                let when = self.mode_when;
                self.mode_scheduled = false;
                let late = self.master_cycles.wrapping_sub(when) as u32;
                if let Some(event) = self.mode_event {
                    self.end_mode(host, event, late);
                }
            }
        }
        self.next_event_time(host)
    }

    fn end_mode(&mut self, host: &mut impl VideoHost, event: ModeEvent, cycles_late: u32) {
        match event {
            ModeEvent::EndMode0 => self.end_mode0(host, cycles_late),
            ModeEvent::EndMode1 => self.end_mode1(host, cycles_late),
            ModeEvent::EndMode2 => self.end_mode2(host, cycles_late),
            ModeEvent::EndMode3 => self.end_mode3(host, cycles_late),
        }
    }

    /// `GBVideoReset`.
    ///
    /// `video->renderer->vram`/`oam` aliases are the host's; everything else is reproduced,
    /// including the scheduler side effect: `frameEvent` is scheduled at
    /// `GB_VIDEO_TOTAL_LENGTH << 1` and `modeEvent` is left untouched.
    pub fn reset(&mut self, host: &mut impl VideoHost) {
        self.ly = 0;
        self.x = 0;
        self.mode = 0;
        self.stat = 0;

        self.frame_counter = 0;
        self.frameskip_counter = 0;

        self.switch_bank(host, 0);
        host.vram_mut().fill(0);
        host.oam_mut().fill(0);
        self.palette.fill(0);

        if host.model().has_sgb() {
            self.sgb.reset();
            self.sgb_command_header = 0;
            self.sgb_buffer_index = 0;
        } else {
            self.sgb.clear();
        }
        self.sgb_transfer_pending = false;

        self.palette[0..4].copy_from_slice(&self.dmg_palette[0..4]);
        self.palette[8 * 4..8 * 4 + 4].copy_from_slice(&self.dmg_palette[4..8]);
        self.palette[9 * 4..9 * 4 + 4].copy_from_slice(&self.dmg_palette[8..12]);

        self.renderer.deinit();
        self.renderer.init(host.model(), self.sgb_borders);

        for index in [
            0usize,
            1,
            2,
            3,
            8 * 4,
            8 * 4 + 1,
            8 * 4 + 2,
            8 * 4 + 3,
            9 * 4,
            9 * 4 + 1,
            9 * 4 + 2,
            9 * 4 + 3,
        ] {
            self.renderer
                .write_palette(index as i32, self.palette[index]);
        }

        self.schedule_frame(host, GB_VIDEO_TOTAL_LENGTH << 1);
    }

    /// `GBVideoDeinit`: deinitializes the renderer and drops the SGB blocks. VRAM is the host's.
    pub fn deinit(&mut self) {
        self.renderer.deinit();
        self.sgb.clear();
    }

    /// `GBVideoAssociateRenderer`: deinitializes the old renderer, installs and initializes the
    /// new one. The SGB RAM now lives in [`Video::sgb`], so it is retained across the swap.
    pub fn associate_renderer(&mut self, host: &impl VideoHost, renderer: R) -> R {
        self.renderer.deinit();
        let old = core::mem::replace(&mut self.renderer, renderer);
        self.renderer.init(host.model(), self.sgb_borders);
        old
    }

    /// `GBVideoSkipBIOS`.
    pub fn skip_bios(&mut self, host: &mut impl VideoHost) {
        self.mode = 1;
        self.mode_event = Some(ModeEvent::EndMode1);

        let next = if host.model().is_cgb() {
            for (i, entry) in self.palette.iter_mut().take(0x40).enumerate() {
                *entry = 0x7FFF;
                self.renderer.write_palette(i as i32, *entry);
            }
            self.ly = GB_VIDEO_VERTICAL_PIXELS;
            host.write_io(GB_REG_LY, self.ly as u8);
            self.stat = stat_clear_lyc(self.stat);
            20
        } else {
            self.ly = GB_VIDEO_VERTICAL_TOTAL_PIXELS;
            host.write_io(GB_REG_LY, 0);
            56
        };
        self.stat = stat_set_mode(self.stat, self.mode as u8);

        let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_VBLANK);
        host.write_io(GB_REG_IF, irq);
        host.update_irqs();
        host.write_io(GB_REG_STAT, self.stat);
        self.deschedule_mode();
        self.schedule_mode(host, next << 1);
    }

    /// `_endMode0`.
    fn end_mode0(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        if self.frameskip_counter <= 0 {
            self.renderer.finish_scanline(self.ly);
        }
        let lyc = host.read_io(GB_REG_LYC);
        let next;
        self.ly += 1;
        host.write_io(GB_REG_LY, self.ly as u8);
        let old_stat = self.stat;
        if self.ly < GB_VIDEO_VERTICAL_PIXELS {
            next = GB_VIDEO_MODE_2_LENGTH;
            self.mode = 2;
            self.mode_event = Some(ModeEvent::EndMode2);
        } else {
            next = GB_VIDEO_HORIZONTAL_LENGTH;
            self.mode = 1;
            self.mode_event = Some(ModeEvent::EndMode1);

            self.deschedule_frame();
            self.schedule_frame(host, -(cycles_late as i32));

            if !stat_irq_asserted(old_stat) && stat_oam_irq(self.stat) {
                let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
                host.write_io(GB_REG_IF, irq);
            }
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_VBLANK);
            host.write_io(GB_REG_IF, irq);
        }
        self.stat = stat_set_mode(self.stat, self.mode as u8);
        if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
        }

        // LYC stat is delayed 1 T-cycle
        let old_stat = self.stat;
        self.stat = stat_set_lyc(self.stat, i32::from(lyc) == self.ly);
        if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
        }

        host.update_irqs();
        host.write_io(GB_REG_STAT, self.stat);
        self.schedule_mode(host, (next << 1).wrapping_sub(cycles_late as i32));
    }

    /// `_endMode1`.
    fn end_mode1(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        if !lcdc_enable(host.read_io(GB_REG_LCDC)) {
            return;
        }
        let lyc = host.read_io(GB_REG_LYC);
        self.ly += 1;
        let next;
        if self.ly == GB_VIDEO_VERTICAL_TOTAL_PIXELS + 1 {
            self.ly = 0;
            host.write_io(GB_REG_LY, self.ly as u8);
            next = GB_VIDEO_MODE_2_LENGTH;
            self.mode = 2;
            self.mode_event = Some(ModeEvent::EndMode2);
        } else if self.ly == GB_VIDEO_VERTICAL_TOTAL_PIXELS {
            host.write_io(GB_REG_LY, 0);
            next = GB_VIDEO_HORIZONTAL_LENGTH - 8;
        } else if self.ly == GB_VIDEO_VERTICAL_TOTAL_PIXELS - 1 {
            host.write_io(GB_REG_LY, self.ly as u8);
            next = 8;
        } else {
            host.write_io(GB_REG_LY, self.ly as u8);
            next = GB_VIDEO_HORIZONTAL_LENGTH;
        }

        let old_stat = self.stat;
        self.stat = stat_set_mode(self.stat, self.mode as u8);
        self.stat = stat_set_lyc(
            self.stat,
            i32::from(lyc) == i32::from(host.read_io(GB_REG_LY)),
        );
        if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
            host.update_irqs();
        }
        host.write_io(GB_REG_STAT, self.stat);
        self.schedule_mode(host, (next << 1).wrapping_sub(cycles_late as i32));
    }

    /// `_endMode2`.
    fn end_mode2(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        self.clean_oam(host, self.ly);
        self.x = -i32::from(host.read_io(GB_REG_SCX) & 7);
        self.dot_clock = self
            .current_time(host)
            .wrapping_sub(cycles_late as i32)
            .wrapping_add(10)
            .wrapping_sub(self.x << 1);
        let next = GB_VIDEO_MODE_3_LENGTH_BASE + self.obj_max * 6 - self.x;
        self.mode = 3;
        self.mode_event = Some(ModeEvent::EndMode3);
        let old_stat = self.stat;
        self.stat = stat_set_mode(self.stat, self.mode as u8);
        if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
            host.update_irqs();
        }
        host.write_io(GB_REG_STAT, self.stat);
        self.schedule_mode(host, (next << 1).wrapping_sub(cycles_late as i32));
    }

    /// `_endMode3`.
    fn end_mode3(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        self.process_dots(host, cycles_late);
        if self.ly < GB_VIDEO_VERTICAL_PIXELS
            && host.is_hdma()
            && host.read_io(GB_REG_HDMA5) != 0xFF
        {
            host.hdma_mode3();
        }
        self.mode = 0;
        self.mode_event = Some(ModeEvent::EndMode0);
        let old_stat = self.stat;
        self.stat = stat_set_mode(self.stat, self.mode as u8);
        if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
            host.update_irqs();
        }
        host.write_io(GB_REG_STAT, self.stat);
        let next = GB_VIDEO_MODE_0_LENGTH_BASE
            - self.obj_max * 6
            - i32::from(host.read_io(GB_REG_SCX) & 7);
        self.schedule_mode(host, (next << 1).wrapping_sub(cycles_late as i32));
    }

    /// `_updateFrameCount`.
    fn update_frame_count(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        let _ = cycles_late;
        if host.execution_state() != SM83_CORE_FETCH {
            self.schedule_frame(
                host,
                (4 - ((host.execution_state() + 1) & 3)) * (2 - host.double_speed() as i32),
            );
            return;
        }
        if !lcdc_enable(host.read_io(GB_REG_LCDC)) {
            self.schedule_frame(host, GB_VIDEO_TOTAL_LENGTH << 1);
        }

        self.frameskip_counter -= 1;
        if self.frameskip_counter < 0 {
            self.renderer.finish_frame();
            self.frameskip_counter = self.frameskip;
        }
        host.frame_ended();
        host.post_frame();
        self.frame_counter += 1;
        host.interrupt();

        host.frame_started();
    }

    /// `_cleanOAM`: counts the first ten sprites intersecting scanline `y`.
    fn clean_oam(&mut self, host: &impl VideoHost, y: i32) {
        let sprite_height = if lcdc_obj_size(host.read_io(GB_REG_LCDC)) {
            16
        } else {
            8
        };
        let oam = host.oam();
        let mut o = 0;
        let mut i = 0;
        while i < GB_VIDEO_MAX_OBJ && o < GB_VIDEO_MAX_LINE_OBJ {
            let oy = i32::from(oam[i * 4]);
            if y >= oy - 16 && y < oy - 16 + sprite_height {
                o += 1;
            }
            i += 1;
        }
        self.obj_max = o as i32;
    }

    /// `GBVideoProcessDots`.
    pub fn process_dots(&mut self, host: &mut impl VideoHost, cycles_late: u32) {
        if self.mode != 3 {
            return;
        }
        let mut old_x = self.x;
        self.x = self
            .current_time(host)
            .wrapping_sub(cycles_late as i32)
            .wrapping_sub(self.dot_clock)
            >> 1;
        if self.x > GB_VIDEO_HORIZONTAL_PIXELS {
            self.x = GB_VIDEO_HORIZONTAL_PIXELS;
        } else if self.x < 0 {
            return;
        }
        if old_x < 0 {
            old_x = 0;
        }
        if self.frameskip_counter <= 0 {
            self.renderer.draw_range(old_x, self.x, self.ly);
        }
    }

    /// `GBVideoWriteLCDC`. The caller stores `value` in `memory.io[GB_REG_LCDC]`.
    pub fn write_lcdc(&mut self, host: &mut impl VideoHost, value: u8) {
        let old_lcdc = host.read_io(GB_REG_LCDC);
        if !lcdc_enable(old_lcdc) && lcdc_enable(value) {
            self.mode = 2;
            self.mode_event = Some(ModeEvent::EndMode2);
            let next = GB_VIDEO_MODE_2_LENGTH - 5;
            self.deschedule_mode();
            self.schedule_mode(host, next << 1);

            self.ly = 0;
            host.write_io(GB_REG_LY, 0);
            let old_stat = self.stat;
            self.stat = stat_set_mode(self.stat, 0);
            self.stat = stat_set_lyc(self.stat, self.ly == i32::from(host.read_io(GB_REG_LYC)));
            if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
                let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
                host.write_io(GB_REG_IF, irq);
                host.update_irqs();
            }
            host.write_io(GB_REG_STAT, self.stat);
            self.renderer.write_palette(0, self.palette[0]);

            self.deschedule_frame();
        }
        if lcdc_enable(old_lcdc) && !lcdc_enable(value) {
            self.mode = 0;
            self.stat = stat_set_mode(self.stat, 0);
            host.write_io(GB_REG_STAT, self.stat);
            self.ly = 0;
            host.write_io(GB_REG_LY, 0);
            self.renderer.write_palette(0, self.dmg_palette[0]);

            self.deschedule_mode();
            self.deschedule_frame();
            self.schedule_frame(host, GB_VIDEO_TOTAL_LENGTH << 1);
        }
        host.write_io(GB_REG_STAT, self.stat);
    }

    /// `GBVideoWriteSTAT`. The caller stores `video->stat` in `memory.io[GB_REG_STAT]`.
    pub fn write_stat(&mut self, host: &mut impl VideoHost, value: u8) {
        let old_stat = self.stat;
        self.stat = (self.stat & 0x7) | (value & 0x78);
        if !lcdc_enable(host.read_io(GB_REG_LCDC)) || host.model().is_cgb() {
            return;
        }
        // Writing to STAT on a DMG selects all STAT IRQ types for one cycle.
        if !stat_irq_asserted(old_stat) && (self.mode < 2 || stat_lyc(self.stat)) {
            let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
            host.write_io(GB_REG_IF, irq);
            host.update_irqs();
        }
    }

    /// `GBVideoWriteLYC`.
    pub fn write_lyc(&mut self, host: &mut impl VideoHost, value: u8) {
        let old_stat = self.stat;
        if lcdc_enable(host.read_io(GB_REG_LCDC)) {
            self.stat = stat_set_lyc(self.stat, i32::from(value) == self.ly);
            if !stat_irq_asserted(old_stat) && stat_irq_asserted(self.stat) {
                let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_LCDSTAT);
                host.write_io(GB_REG_IF, irq);
                host.update_irqs();
            }
        }
        host.write_io(GB_REG_STAT, self.stat);
    }

    /// `GBVideoWritePalette`.
    pub fn write_palette(&mut self, host: &mut impl VideoHost, address: u8, value: u8) {
        if host.model() < GbModel::SGB {
            match address {
                GB_REG_BGP => {
                    for (i, entry) in self.palette[..4].iter_mut().enumerate() {
                        *entry = self.dmg_palette[usize::from((value >> (i * 2)) & 3)];
                    }
                    self.write_palette_range(0, 4);
                }
                GB_REG_OBP0 => {
                    for (i, entry) in self.palette[8 * 4..8 * 4 + 4].iter_mut().enumerate() {
                        *entry = self.dmg_palette[usize::from((value >> (i * 2)) & 3) + 4];
                    }
                    self.write_palette_range(8 * 4, 4);
                }
                GB_REG_OBP1 => {
                    for (i, entry) in self.palette[9 * 4..9 * 4 + 4].iter_mut().enumerate() {
                        *entry = self.dmg_palette[usize::from((value >> (i * 2)) & 3) + 8];
                    }
                    self.write_palette_range(9 * 4, 4);
                }
                _ => {}
            }
        } else if host.model().is_cgb() {
            match address {
                GB_REG_BCPD => {
                    let index = (self.bcp_index >> 1) as usize;
                    if self.mode != 3 {
                        if self.bcp_index & 1 != 0 {
                            self.palette[index] =
                                (self.palette[index] & 0x00FF) | (u16::from(value) << 8);
                        } else {
                            self.palette[index] = (self.palette[index] & 0xFF00) | u16::from(value);
                        }
                        self.renderer
                            .write_palette(index as i32, self.palette[index]);
                    }
                    if self.bcp_increment {
                        self.bcp_index += 1;
                        self.bcp_index &= 0x3F;
                        let index_reg = GB_REG_BCPS;
                        let index_value = (host.read_io(index_reg) & 0x80) | self.bcp_index as u8;
                        host.write_io(index_reg, index_value);
                    }
                    host.write_io(
                        GB_REG_BCPD,
                        (self.palette[(self.bcp_index >> 1) as usize] >> (8 * (self.bcp_index & 1)))
                            as u8,
                    );
                }
                GB_REG_OCPD => {
                    let index = 8 * 4 + (self.ocp_index >> 1) as usize;
                    if self.mode != 3 {
                        if self.ocp_index & 1 != 0 {
                            self.palette[index] =
                                (self.palette[index] & 0x00FF) | (u16::from(value) << 8);
                        } else {
                            self.palette[index] = (self.palette[index] & 0xFF00) | u16::from(value);
                        }
                        self.renderer
                            .write_palette(index as i32, self.palette[index]);
                    }
                    if self.ocp_increment {
                        self.ocp_index += 1;
                        self.ocp_index &= 0x3F;
                        let index_reg = GB_REG_OCPS;
                        let index_value = (host.read_io(index_reg) & 0x80) | self.ocp_index as u8;
                        host.write_io(index_reg, index_value);
                    }
                    host.write_io(
                        GB_REG_OCPD,
                        (self.palette[8 * 4 + (self.ocp_index >> 1) as usize]
                            >> (8 * (self.ocp_index & 1))) as u8,
                    );
                }
                _ => {}
            }
        } else {
            self.renderer
                .write_video_register(u16::from(address), value);
        }
    }

    fn write_palette_range(&mut self, start: usize, count: usize) {
        for (offset, &entry) in self.palette[start..start + count].iter().enumerate() {
            self.renderer.write_palette((start + offset) as i32, entry);
        }
    }

    /// `GBVideoSwitchBank`. The host owns the banks, so this records only the number.
    pub fn switch_bank(&mut self, _host: &mut impl VideoHost, value: u8) {
        self.vram_current_bank = i32::from(value & 1);
    }

    /// `GBVideoSetPalette`.
    pub fn set_palette(&mut self, index: usize, color: u32) {
        if index >= GB_VIDEO_DMG_PALETTE_ENTRIES {
            return;
        }
        self.dmg_palette[index] = rgb8_to_rgb5(color);
    }

    /// `GBVideoDisableCGB`.
    pub fn disable_cgb(&mut self, host: &impl VideoHost) {
        self.dmg_palette[0] = self.palette[0];
        self.dmg_palette[1] = self.palette[1];
        self.dmg_palette[2] = self.palette[2];
        self.dmg_palette[3] = self.palette[3];
        self.dmg_palette[4] = self.palette[8 * 4];
        self.dmg_palette[5] = self.palette[8 * 4 + 1];
        self.dmg_palette[6] = self.palette[8 * 4 + 2];
        self.dmg_palette[7] = self.palette[8 * 4 + 3];
        self.dmg_palette[8] = self.palette[9 * 4];
        self.dmg_palette[9] = self.palette[9 * 4 + 1];
        self.dmg_palette[10] = self.palette[9 * 4 + 2];
        self.dmg_palette[11] = self.palette[9 * 4 + 3];
        self.renderer.deinit();
        self.renderer.init(host.model(), self.sgb_borders);
    }

    /// `GBVideoWriteSGBPacket`.
    pub fn write_sgb_packet(&mut self, host: &mut impl VideoHost, data: &[u8; 16]) {
        if self.sgb_command_header & 7 == 0 {
            self.sgb_buffer_index = 0;
            if (data[0] >> 3) > SgbCommand::ObjTrn as u8 {
                self.sgb_command_header = 0;
                return;
            }
            self.sgb_command_header = data[0];
        }
        self.sgb_command_header = self.sgb_command_header.wrapping_sub(1);
        let offset = (self.sgb_buffer_index << 4) as usize;
        let Some(slot) = self.sgb_packet_buffer.get_mut(offset..offset + 16) else {
            self.sgb_command_header = 0;
            return;
        };
        slot.copy_from_slice(data);
        self.sgb_buffer_index += 1;
        if self.sgb_command_header & 7 != 0 {
            return;
        }

        match self.sgb_command_header >> 3 {
            0 => self.sgb_pal01(),
            1 => self.sgb_pal23(),
            2 => self.sgb_pal03(),
            3 => self.sgb_pal12(),
            10 => self.sgb_pal_set(),
            17 => {
                if (self.sgb_packet_buffer[1] & 0x3) == 2 {
                    let current = host.sgb_current_controller().wrapping_add(1);
                    host.set_sgb_current_controller(current);
                }
                let controllers = self.sgb_packet_buffer[1] & 0x3;
                host.set_sgb_controllers(controllers);
                let current = host.sgb_current_controller() & host.sgb_controllers();
                host.set_sgb_current_controller(current);
                return;
            }
            23 => {
                self.sgb.render_mode = i32::from(self.sgb_packet_buffer[1] & 0x3);
                self.renderer.set_sgb_render_mode(self.sgb.render_mode);
            }
            11 | 19 | 20 | 21 => self.sgb_transfer_pending = true,
            4 | 5 | 6 | 7 | 12 | 22 => {}
            _ => return,
        }
        self.renderer.write_sgb_packet(&self.sgb_packet_buffer);
    }

    fn sgb_pal01(&mut self) {
        let buffer = &self.sgb_packet_buffer;
        self.palette[0] = u16::from_le_bytes([buffer[1], buffer[2]]);
        self.palette[1] = u16::from_le_bytes([buffer[3], buffer[4]]);
        self.palette[2] = u16::from_le_bytes([buffer[5], buffer[6]]);
        self.palette[3] = u16::from_le_bytes([buffer[7], buffer[8]]);

        self.palette[4] = self.palette[0];
        self.palette[5] = u16::from_le_bytes([buffer[9], buffer[10]]);
        self.palette[6] = u16::from_le_bytes([buffer[11], buffer[12]]);
        self.palette[7] = u16::from_le_bytes([buffer[13], buffer[14]]);

        self.palette[8] = self.palette[0];
        self.palette[12] = self.palette[0];

        for index in [0, 1, 2, 3, 4, 5, 6, 7, 8, 12] {
            self.renderer
                .write_palette(index, self.palette[index as usize]);
        }
    }

    fn sgb_pal23(&mut self) {
        let buffer = &self.sgb_packet_buffer;
        self.palette[9] = u16::from_le_bytes([buffer[3], buffer[4]]);
        self.palette[10] = u16::from_le_bytes([buffer[5], buffer[6]]);
        self.palette[11] = u16::from_le_bytes([buffer[7], buffer[8]]);

        self.palette[13] = u16::from_le_bytes([buffer[9], buffer[10]]);
        self.palette[14] = u16::from_le_bytes([buffer[11], buffer[12]]);
        self.palette[15] = u16::from_le_bytes([buffer[13], buffer[14]]);
        for index in [9, 10, 11, 13, 14, 15] {
            self.renderer
                .write_palette(index, self.palette[index as usize]);
        }
    }

    fn sgb_pal03(&mut self) {
        let buffer = &self.sgb_packet_buffer;
        self.palette[0] = u16::from_le_bytes([buffer[1], buffer[2]]);
        self.palette[1] = u16::from_le_bytes([buffer[3], buffer[4]]);
        self.palette[2] = u16::from_le_bytes([buffer[5], buffer[6]]);
        self.palette[3] = u16::from_le_bytes([buffer[7], buffer[8]]);

        self.palette[4] = self.palette[0];
        self.palette[8] = self.palette[0];

        self.palette[12] = self.palette[0];
        self.palette[13] = u16::from_le_bytes([buffer[9], buffer[10]]);
        self.palette[14] = u16::from_le_bytes([buffer[11], buffer[12]]);
        self.palette[15] = u16::from_le_bytes([buffer[13], buffer[14]]);
        for index in [0, 1, 2, 3, 4, 8, 12, 13, 14, 15] {
            self.renderer
                .write_palette(index, self.palette[index as usize]);
        }
    }

    fn sgb_pal12(&mut self) {
        let buffer = &self.sgb_packet_buffer;
        self.palette[5] = u16::from_le_bytes([buffer[3], buffer[4]]);
        self.palette[6] = u16::from_le_bytes([buffer[5], buffer[6]]);
        self.palette[7] = u16::from_le_bytes([buffer[7], buffer[8]]);

        self.palette[9] = u16::from_le_bytes([buffer[9], buffer[10]]);
        self.palette[10] = u16::from_le_bytes([buffer[11], buffer[12]]);
        self.palette[11] = u16::from_le_bytes([buffer[13], buffer[14]]);
        for index in [5, 6, 7, 9, 10, 11] {
            self.renderer
                .write_palette(index, self.palette[index as usize]);
        }
    }

    fn sgb_pal_set(&mut self) {
        for i in 0..4 {
            let entry = u16::from(self.sgb_packet_buffer[2 + i * 2]) << 8
                | u16::from(self.sgb_packet_buffer[1 + i * 2]);
            if entry >= 0x200 {
                continue;
            }
            let base = usize::from(entry) * 8;
            for j in 0..4 {
                let index = i * 4 + j;
                self.palette[index] = self.sgb.read_pal_ram(base + j * 2);
                self.renderer
                    .write_palette(index as i32, self.palette[index]);
            }
        }
    }

    /// `GBVideoSerialize`.
    #[must_use]
    pub fn serialize(&self, host: &impl VideoHost) -> SerializedVideo {
        let now = self.current_time(host);
        SerializedVideo {
            x: self.x as i16,
            ly: self.ly as i16,
            frame_counter: self.frame_counter,
            dot_clock: self.dot_clock,
            vram_current_bank: self.vram_current_bank as u8,
            bcp_increment: self.bcp_increment,
            ocp_increment: self.ocp_increment,
            mode: self.mode as u8 & 0x03,
            not_mode_event_scheduled: !self.mode_scheduled,
            not_frame_event_scheduled: !self.frame_scheduled,
            bcp_index: self.bcp_index as u16,
            ocp_index: self.ocp_index as u16,
            palette: self.palette,
            next_mode: self.mode_when.wrapping_sub(now) as u32,
            next_frame: self.frame_when.wrapping_sub(now) as u32,
        }
    }

    /// `GBVideoDeserialize`.
    pub fn deserialize(
        &mut self,
        host: &mut impl VideoHost,
        state: &SerializedVideo,
        vram: &[u8],
        oam: &[u8],
    ) {
        self.x = i32::from(state.x);
        self.ly = i32::from(state.ly);
        self.frame_counter = state.frame_counter;
        self.dot_clock = state.dot_clock;
        self.vram_current_bank = i32::from(state.vram_current_bank);

        self.bcp_increment = state.bcp_increment;
        self.ocp_increment = state.ocp_increment;
        self.mode = i32::from(state.mode & 0x03);
        self.bcp_index = i32::from(state.bcp_index) & 0x3F;
        self.ocp_index = i32::from(state.ocp_index) & 0x3F;

        self.mode_event = match self.mode {
            0 => Some(ModeEvent::EndMode0),
            1 => Some(ModeEvent::EndMode1),
            2 => Some(ModeEvent::EndMode2),
            _ => Some(ModeEvent::EndMode3),
        };

        if !state.not_mode_event_scheduled {
            self.schedule_mode(host, state.next_mode as i32);
        } else {
            self.mode_when = (state.next_mode as i32).wrapping_add(self.current_time(host));
            self.mode_scheduled = false;
        }
        if !state.not_frame_event_scheduled {
            self.schedule_frame(host, state.next_frame as i32);
        } else {
            self.frame_when = (state.next_frame as i32).wrapping_add(self.current_time(host));
            self.frame_scheduled = false;
        }

        self.renderer.deinit();
        self.renderer.init(host.model(), self.sgb_borders);
        self.sgb_transfer_pending = false;

        self.palette = state.palette;
        for (index, &entry) in self.palette.iter().enumerate() {
            self.renderer.write_palette(index as i32, entry);
        }

        host.vram_mut().copy_from_slice(vram);
        host.oam_mut().copy_from_slice(oam);

        self.clean_oam(host, self.ly);
        self.switch_bank(host, state.vram_current_bank);
    }

    /// The `io.c` dispatch for the video registers (`LCDC`, `STAT`, `LYC`, `SCY`, `SCX`, `WY`,
    /// `WX`, the palettes, `VBK`, `BCPS`/`BCPD` and `OCPS`/`OCPD`).
    ///
    /// `video.c` itself expects the caller to store `LCDC`, `STAT` and `LYC`; this helper performs
    /// the store exactly as `GBIOWrite` does, including the early returns for `BCPD`/`OCPD`.
    pub fn write_io(&mut self, host: &mut impl VideoHost, address: u8, mut value: u8) {
        match address {
            GB_REG_LCDC => {
                self.process_dots(host, 0);
                value = self
                    .renderer
                    .write_video_register(u16::from(address), value);
                self.write_lcdc(host, value);
                host.write_io(address, value);
            }
            GB_REG_LYC => {
                self.write_lyc(host, value);
                host.write_io(address, value);
            }
            GB_REG_SCY | GB_REG_SCX | GB_REG_WY | GB_REG_WX => {
                self.process_dots(host, 0);
                value = self
                    .renderer
                    .write_video_register(u16::from(address), value);
                host.write_io(address, value);
            }
            GB_REG_BGP | GB_REG_OBP0 | GB_REG_OBP1 => {
                self.process_dots(host, 0);
                self.write_palette(host, address, value);
                host.write_io(address, value);
            }
            GB_REG_STAT => {
                self.write_stat(host, value);
                host.write_io(address, self.stat);
            }
            GB_REG_VBK => {
                if host.model().is_cgb() {
                    self.switch_bank(host, value);
                    host.write_io(address, value);
                }
            }
            GB_REG_BCPS => {
                if host.model().is_cgb() {
                    self.bcp_index = i32::from(value & 0x3F);
                    self.bcp_increment = value & 0x80 != 0;
                    let palette = self.palette[(self.bcp_index >> 1) as usize];
                    host.write_io(GB_REG_BCPD, (palette >> (8 * (self.bcp_index & 1))) as u8);
                    host.write_io(address, value);
                }
            }
            GB_REG_BCPD => {
                if !host.model().is_cgb() {
                    return;
                }
                self.write_palette(host, address, value);
            }
            GB_REG_OCPS => {
                if host.model().is_cgb() {
                    self.ocp_index = i32::from(value & 0x3F);
                    self.ocp_increment = value & 0x80 != 0;
                    let palette = self.palette[8 * 4 + (self.ocp_index >> 1) as usize];
                    host.write_io(GB_REG_OCPD, (palette >> (8 * (self.ocp_index & 1))) as u8);
                    host.write_io(address, value);
                }
            }
            GB_REG_OCPD => {
                if !host.model().is_cgb() {
                    return;
                }
                self.write_palette(host, address, value);
            }
            _ => {}
        }
    }
}

/// `M_RGB8_TO_RGB5`.
#[must_use]
pub const fn rgb8_to_rgb5(color: u32) -> u16 {
    (((color & 0xF8) << 7) | ((color & 0xF800) >> 6) | ((color & 0xF80000) >> 19)) as u16
}
