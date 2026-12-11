//! Register, attribute and model definitions used by the renderer.
//!
//! The bit helpers mirror the `DECL_BITFIELD` accessors in `include/mgba/internal/gb/video.h`;
//! the register offsets mirror `src/gb/io.h` (they are I/O-space offsets, `0x40..=0x4B`, not full
//! addresses, exactly as `GBVideoWritePalette` passes them).

/// `GBModel`, the `enum GBModel` bitfield of `include/mgba/gb/interface.h`.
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

    /// `model & GB_MODEL_SGB`.
    #[must_use]
    pub const fn is_sgb(self) -> bool {
        self.0 & 0x20 != 0
    }

    /// `model & GB_MODEL_CGB`.
    #[must_use]
    pub const fn is_cgb(self) -> bool {
        self.0 & 0x80 != 0
    }

    /// `(model & (GB_MODEL_SGB | GB_MODEL_CGB)) == GB_MODEL_SGB`.
    #[must_use]
    pub const fn is_sgb_only(self) -> bool {
        self.0 & (0x20 | 0x80) == 0x20
    }
}

/// `GB_REG_LCDC`.
pub const GB_REG_LCDC: u16 = 0x40;
/// `GB_REG_SCY`.
pub const GB_REG_SCY: u16 = 0x42;
/// `GB_REG_SCX`.
pub const GB_REG_SCX: u16 = 0x43;
/// `GB_REG_BGP`.
pub const GB_REG_BGP: u16 = 0x47;
/// `GB_REG_OBP0`.
pub const GB_REG_OBP0: u16 = 0x48;
/// `GB_REG_OBP1`.
pub const GB_REG_OBP1: u16 = 0x49;
/// `GB_REG_WY`.
pub const GB_REG_WY: u16 = 0x4A;
/// `GB_REG_WX`.
pub const GB_REG_WX: u16 = 0x4B;

/// `GBRegisterLCDC::BgEnable` (bit 0).
#[must_use]
pub const fn lcdc_bg_enable(value: u8) -> bool {
    value & 0x01 != 0
}
/// `GBRegisterLCDC::ObjEnable` (bit 1).
#[must_use]
pub const fn lcdc_obj_enable(value: u8) -> bool {
    value & 0x02 != 0
}
/// `GBRegisterLCDC::ObjSize` (bit 2).
#[must_use]
pub const fn lcdc_obj_size(value: u8) -> bool {
    value & 0x04 != 0
}
/// `GBRegisterLCDC::TileMap` (bit 3).
#[must_use]
pub const fn lcdc_tile_map(value: u8) -> bool {
    value & 0x08 != 0
}
/// `GBRegisterLCDC::TileData` (bit 4).
#[must_use]
pub const fn lcdc_tile_data(value: u8) -> bool {
    value & 0x10 != 0
}
/// `GBRegisterLCDC::Window` (bit 5).
#[must_use]
pub const fn lcdc_window(value: u8) -> bool {
    value & 0x20 != 0
}
/// `GBRegisterLCDC::WindowTileMap` (bit 6).
#[must_use]
pub const fn lcdc_window_tile_map(value: u8) -> bool {
    value & 0x40 != 0
}
/// `GBRegisterLCDC::Enable` (bit 7).
#[must_use]
pub const fn lcdc_enable(value: u8) -> bool {
    value & 0x80 != 0
}

/// `GBObjAttributes::CGBPalette` (bits 0..2).
#[must_use]
pub const fn obj_cgb_palette(attr: u8) -> u8 {
    attr & 0x07
}
/// `GBObjAttributes::Bank` (bit 3).
#[must_use]
pub const fn obj_bank(attr: u8) -> bool {
    attr & 0x08 != 0
}
/// `GBObjAttributes::Palette` (bit 4).
#[must_use]
pub const fn obj_palette(attr: u8) -> u8 {
    (attr >> 4) & 1
}
/// `GBObjAttributes::XFlip` (bit 5).
#[must_use]
pub const fn obj_x_flip(attr: u8) -> bool {
    attr & 0x20 != 0
}
/// `GBObjAttributes::YFlip` (bit 6).
#[must_use]
pub const fn obj_y_flip(attr: u8) -> bool {
    attr & 0x40 != 0
}
/// `GBObjAttributes::Priority` (bit 7).
#[must_use]
pub const fn obj_priority(attr: u8) -> bool {
    attr & 0x80 != 0
}

/// `SGBBgAttributes::Tile` (bits 0..9).
#[must_use]
pub const fn sgb_bg_tile(attr: u16) -> u16 {
    attr & 0x03FF
}
/// `SGBBgAttributes::Palette` (bits 10..12).
#[must_use]
pub const fn sgb_bg_palette(attr: u16) -> u16 {
    (attr >> 10) & 0x7
}
/// `SGBBgAttributes::Priority` (bit 13).
#[must_use]
pub const fn sgb_bg_priority(attr: u16) -> bool {
    attr & 0x2000 != 0
}
/// `SGBBgAttributes::XFlip` (bit 14).
#[must_use]
pub const fn sgb_bg_x_flip(attr: u16) -> bool {
    attr & 0x4000 != 0
}
/// `SGBBgAttributes::YFlip` (bit 15).
#[must_use]
pub const fn sgb_bg_y_flip(attr: u16) -> bool {
    attr & 0x8000 != 0
}

/// `enum GBSGBCommand` (`include/mgba/internal/gb/gb.h`).
pub mod sgb {
    /// `SGB_PAL01`.
    pub const PAL01: u8 = 0;
    /// `SGB_PAL23`.
    pub const PAL23: u8 = 1;
    /// `SGB_PAL03`.
    pub const PAL03: u8 = 2;
    /// `SGB_PAL12`.
    pub const PAL12: u8 = 3;
    /// `SGB_ATTR_BLK`.
    pub const ATTR_BLK: u8 = 4;
    /// `SGB_ATTR_LIN`.
    pub const ATTR_LIN: u8 = 5;
    /// `SGB_ATTR_DIV`.
    pub const ATTR_DIV: u8 = 6;
    /// `SGB_ATTR_CHR`.
    pub const ATTR_CHR: u8 = 7;
    /// `SGB_SOUND`.
    pub const SOUND: u8 = 8;
    /// `SGB_SOU_TRN`.
    pub const SOU_TRN: u8 = 9;
    /// `SGB_PAL_SET`.
    pub const PAL_SET: u8 = 10;
    /// `SGB_PAL_TRN`.
    pub const PAL_TRN: u8 = 11;
    /// `SGB_ATRC_EN`.
    pub const ATRC_EN: u8 = 12;
    /// `SGB_TEST_EN`.
    pub const TEST_EN: u8 = 13;
    /// `SGB_PICON_EN`.
    pub const PICON_EN: u8 = 14;
    /// `SGB_DATA_SND`.
    pub const DATA_SND: u8 = 15;
    /// `SGB_DATA_TRN`.
    pub const DATA_TRN: u8 = 16;
    /// `SGB_MLT_REQ`.
    pub const MLT_REQ: u8 = 17;
    /// `SGB_JUMP`.
    pub const JUMP: u8 = 18;
    /// `SGB_CHR_TRN`.
    pub const CHR_TRN: u8 = 19;
    /// `SGB_PCT_TRN`.
    pub const PCT_TRN: u8 = 20;
    /// `SGB_ATTR_TRN`.
    pub const ATTR_TRN: u8 = 21;
    /// `SGB_ATTR_SET`.
    pub const ATTR_SET: u8 = 22;
    /// `SGB_MASK_EN`.
    pub const MASK_EN: u8 = 23;
    /// `SGB_OBJ_TRN`.
    pub const OBJ_TRN: u8 = 24;
}
