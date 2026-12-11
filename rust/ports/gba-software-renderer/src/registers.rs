//! Bitfield accessors and register addresses, ported from `mgba/internal/gba/io.h` and
//! `mgba/internal/gba/video.h`.

/// `GBA_REG_DISPCNT`.
pub const REG_DISPCNT: u32 = 0x000;
/// `GBA_REG_STEREOCNT`.
pub const REG_STEREOCNT: u32 = 0x002;
/// `GBA_REG_BG0CNT`.
pub const REG_BG0CNT: u32 = 0x008;
/// `GBA_REG_BG1CNT`.
pub const REG_BG1CNT: u32 = 0x00A;
/// `GBA_REG_BG2CNT`.
pub const REG_BG2CNT: u32 = 0x00C;
/// `GBA_REG_BG3CNT`.
pub const REG_BG3CNT: u32 = 0x00E;
/// `GBA_REG_BG0HOFS`.
pub const REG_BG0HOFS: u32 = 0x010;
/// `GBA_REG_BG0VOFS`.
pub const REG_BG0VOFS: u32 = 0x012;
/// `GBA_REG_BG1HOFS`.
pub const REG_BG1HOFS: u32 = 0x014;
/// `GBA_REG_BG1VOFS`.
pub const REG_BG1VOFS: u32 = 0x016;
/// `GBA_REG_BG2HOFS`.
pub const REG_BG2HOFS: u32 = 0x018;
/// `GBA_REG_BG2VOFS`.
pub const REG_BG2VOFS: u32 = 0x01A;
/// `GBA_REG_BG3HOFS`.
pub const REG_BG3HOFS: u32 = 0x01C;
/// `GBA_REG_BG3VOFS`.
pub const REG_BG3VOFS: u32 = 0x01E;
/// `GBA_REG_BG2PA`.
pub const REG_BG2PA: u32 = 0x020;
/// `GBA_REG_BG2PB`.
pub const REG_BG2PB: u32 = 0x022;
/// `GBA_REG_BG2PC`.
pub const REG_BG2PC: u32 = 0x024;
/// `GBA_REG_BG2PD`.
pub const REG_BG2PD: u32 = 0x026;
/// `GBA_REG_BG2X_LO`.
pub const REG_BG2X_LO: u32 = 0x028;
/// `GBA_REG_BG2X_HI`.
pub const REG_BG2X_HI: u32 = 0x02A;
/// `GBA_REG_BG2Y_LO`.
pub const REG_BG2Y_LO: u32 = 0x02C;
/// `GBA_REG_BG2Y_HI`.
pub const REG_BG2Y_HI: u32 = 0x02E;
/// `GBA_REG_BG3PA`.
pub const REG_BG3PA: u32 = 0x030;
/// `GBA_REG_BG3PB`.
pub const REG_BG3PB: u32 = 0x032;
/// `GBA_REG_BG3PC`.
pub const REG_BG3PC: u32 = 0x034;
/// `GBA_REG_BG3PD`.
pub const REG_BG3PD: u32 = 0x036;
/// `GBA_REG_BG3X_LO`.
pub const REG_BG3X_LO: u32 = 0x038;
/// `GBA_REG_BG3X_HI`.
pub const REG_BG3X_HI: u32 = 0x03A;
/// `GBA_REG_BG3Y_LO`.
pub const REG_BG3Y_LO: u32 = 0x03C;
/// `GBA_REG_BG3Y_HI`.
pub const REG_BG3Y_HI: u32 = 0x03E;
/// `GBA_REG_WIN0H`.
pub const REG_WIN0H: u32 = 0x040;
/// `GBA_REG_WIN1H`.
pub const REG_WIN1H: u32 = 0x042;
/// `GBA_REG_WIN0V`.
pub const REG_WIN0V: u32 = 0x044;
/// `GBA_REG_WIN1V`.
pub const REG_WIN1V: u32 = 0x046;
/// `GBA_REG_WININ`.
pub const REG_WININ: u32 = 0x048;
/// `GBA_REG_WINOUT`.
pub const REG_WINOUT: u32 = 0x04A;
/// `GBA_REG_MOSAIC`.
pub const REG_MOSAIC: u32 = 0x04C;
/// `GBA_REG_BLDCNT`.
pub const REG_BLDCNT: u32 = 0x050;
/// `GBA_REG_BLDALPHA`.
pub const REG_BLDALPHA: u32 = 0x052;
/// `GBA_REG_BLDY`.
pub const REG_BLDY: u32 = 0x054;

/// `GBA_REG(SOUND1CNT_LO)`: the number of I/O halfwords the scanline cache tracks.
pub const IO_SCANLINE_WORDS: usize = (0x060 >> 1) as usize;

/// `GBARegisterDISPCNTGetMode`.
#[must_use]
pub const fn dispcnt_mode(value: u16) -> u8 {
    (value & 0x7) as u8
}

/// `GBARegisterDISPCNTIsFrameSelect`.
#[must_use]
pub const fn dispcnt_frame_select(value: u16) -> bool {
    value & 0x10 != 0
}

/// `GBARegisterDISPCNTIsHblankIntervalFree`.
#[must_use]
pub const fn dispcnt_hblank_interval_free(value: u16) -> bool {
    value & 0x20 != 0
}

/// `GBARegisterDISPCNTIsObjCharacterMapping`.
#[must_use]
pub const fn dispcnt_obj_character_mapping(value: u16) -> bool {
    value & 0x40 != 0
}

/// `GBARegisterDISPCNTIsForcedBlank`.
#[must_use]
pub const fn dispcnt_forced_blank(value: u16) -> bool {
    value & 0x80 != 0
}

/// `GBARegisterDISPCNTIsBgNEnable`.
#[must_use]
pub const fn dispcnt_bg_enable(value: u16, background: usize) -> bool {
    value & (0x0100 << background) != 0
}

/// `GBARegisterDISPCNTIsObjEnable`.
#[must_use]
pub const fn dispcnt_obj_enable(value: u16) -> bool {
    value & 0x1000 != 0
}

/// `GBARegisterDISPCNTIsWin0Enable`.
#[must_use]
pub const fn dispcnt_win0_enable(value: u16) -> bool {
    value & 0x2000 != 0
}

/// `GBARegisterDISPCNTIsWin1Enable`.
#[must_use]
pub const fn dispcnt_win1_enable(value: u16) -> bool {
    value & 0x4000 != 0
}

/// `GBARegisterDISPCNTIsObjwinEnable`.
#[must_use]
pub const fn dispcnt_objwin_enable(value: u16) -> bool {
    value & 0x8000 != 0
}

/// `GBARegisterBGCNTGetPriority`.
#[must_use]
pub const fn bgcnt_priority(value: u16) -> u32 {
    (value & 0x3) as u32
}

/// `GBARegisterBGCNTGetCharBase`.
#[must_use]
pub const fn bgcnt_char_base(value: u16) -> u32 {
    ((value >> 2) & 0x3) as u32
}

/// `GBARegisterBGCNTGetMosaic`.
#[must_use]
pub const fn bgcnt_mosaic(value: u16) -> bool {
    value & 0x40 != 0
}

/// `GBARegisterBGCNTGet256Color`.
#[must_use]
pub const fn bgcnt_256_color(value: u16) -> bool {
    value & 0x80 != 0
}

/// `GBARegisterBGCNTGetScreenBase`.
#[must_use]
pub const fn bgcnt_screen_base(value: u16) -> u32 {
    ((value >> 8) & 0x1F) as u32
}

/// `GBARegisterBGCNTGetOverflow`.
#[must_use]
pub const fn bgcnt_overflow(value: u16) -> bool {
    value & 0x2000 != 0
}

/// `GBARegisterBGCNTGetSize`.
#[must_use]
pub const fn bgcnt_size(value: u16) -> u32 {
    ((value >> 14) & 0x3) as u32
}

/// `GBARegisterBLDCNTGetTarget1BgN`.
#[must_use]
pub const fn bldcnt_target1_bg(value: u16, background: usize) -> bool {
    value & (1 << background) != 0
}

/// `GBARegisterBLDCNTGetTarget1Obj`.
#[must_use]
pub const fn bldcnt_target1_obj(value: u16) -> bool {
    value & 0x10 != 0
}

/// `GBARegisterBLDCNTGetTarget1Bd`.
#[must_use]
pub const fn bldcnt_target1_bd(value: u16) -> bool {
    value & 0x20 != 0
}

/// `GBARegisterBLDCNTGetEffect`.
#[must_use]
pub const fn bldcnt_effect(value: u16) -> u8 {
    ((value >> 6) & 0x3) as u8
}

/// `GBARegisterBLDCNTGetTarget2BgN`.
#[must_use]
pub const fn bldcnt_target2_bg(value: u16, background: usize) -> bool {
    value & (0x0100 << background) != 0
}

/// `GBARegisterBLDCNTGetTarget2Obj`.
#[must_use]
pub const fn bldcnt_target2_obj(value: u16) -> bool {
    value & 0x1000 != 0
}

/// `GBARegisterBLDCNTGetTarget2Bd`.
#[must_use]
pub const fn bldcnt_target2_bd(value: u16) -> bool {
    value & 0x2000 != 0
}

/// `GBAWindowControlIsBgNEnable`.
#[must_use]
pub const fn window_control_bg_enable(value: u8, background: usize) -> bool {
    value & (1 << background) != 0
}

/// `GBAWindowControlIsObjEnable`.
#[must_use]
pub const fn window_control_obj_enable(value: u8) -> bool {
    value & 0x10 != 0
}

/// `GBAWindowControlIsBlendEnable`.
#[must_use]
pub const fn window_control_blend_enable(value: u8) -> bool {
    value & 0x20 != 0
}

/// `GBAMosaicControlGetBgH`.
#[must_use]
pub const fn mosaic_bg_h(value: u16) -> u32 {
    (value & 0xF) as u32
}

/// `GBAMosaicControlGetBgV`.
#[must_use]
pub const fn mosaic_bg_v(value: u16) -> u32 {
    ((value >> 4) & 0xF) as u32
}

/// `GBAMosaicControlGetObjH`.
#[must_use]
pub const fn mosaic_obj_h(value: u16) -> u32 {
    ((value >> 8) & 0xF) as u32
}

/// `GBAMosaicControlGetObjV`.
#[must_use]
pub const fn mosaic_obj_v(value: u16) -> u32 {
    ((value >> 12) & 0xF) as u32
}

/// `GBAObjAttributesAGetY`.
#[must_use]
pub const fn obj_y(value: u16) -> u32 {
    (value & 0xFF) as u32
}

/// `GBAObjAttributesAIsTransformed`.
#[must_use]
pub const fn obj_transformed(value: u16) -> bool {
    value & 0x0100 != 0
}

/// `GBAObjAttributesAIsDisable`.
#[must_use]
pub const fn obj_disabled(value: u16) -> bool {
    value & 0x0200 != 0
}

/// `GBAObjAttributesAGetDoubleSize`.
#[must_use]
pub const fn obj_double_size(value: u16) -> u32 {
    ((value >> 9) & 1) as u32
}

/// `GBAObjAttributesAGetMode`.
#[must_use]
pub const fn obj_mode(value: u16) -> u8 {
    ((value >> 10) & 0x3) as u8
}

/// `GBAObjAttributesAIsMosaic`.
#[must_use]
pub const fn obj_mosaic(value: u16) -> bool {
    value & 0x1000 != 0
}

/// `GBAObjAttributesAIs256Color`.
#[must_use]
pub const fn obj_256_color(value: u16) -> bool {
    value & 0x2000 != 0
}

/// `GBAObjAttributesAGetShape`.
#[must_use]
pub const fn obj_shape(value: u16) -> u32 {
    ((value >> 14) & 0x3) as u32
}

/// `GBAObjAttributesBGetX`.
#[must_use]
pub const fn obj_x(value: u16) -> u32 {
    (value & 0x1FF) as u32
}

/// `GBAObjAttributesBGetMatIndex`.
#[must_use]
pub const fn obj_mat_index(value: u16) -> u32 {
    ((value >> 9) & 0x1F) as u32
}

/// `GBAObjAttributesBIsHFlip`.
#[must_use]
pub const fn obj_hflip(value: u16) -> bool {
    value & 0x1000 != 0
}

/// `GBAObjAttributesBIsVFlip`.
#[must_use]
pub const fn obj_vflip(value: u16) -> bool {
    value & 0x2000 != 0
}

/// `GBAObjAttributesBGetSize`.
#[must_use]
pub const fn obj_size(value: u16) -> u32 {
    ((value >> 14) & 0x3) as u32
}

/// `GBAObjAttributesCGetTile`.
#[must_use]
pub const fn obj_tile(value: u16) -> u32 {
    (value & 0x3FF) as u32
}

/// `GBAObjAttributesCGetPriority`.
#[must_use]
pub const fn obj_priority(value: u16) -> u32 {
    ((value >> 10) & 0x3) as u32
}

/// `GBAObjAttributesCGetPalette`.
#[must_use]
pub const fn obj_palette(value: u16) -> u32 {
    ((value >> 12) & 0xF) as u32
}

/// `OBJ_MODE_SEMITRANSPARENT`.
pub const OBJ_MODE_SEMITRANSPARENT: u8 = 1;
/// `OBJ_MODE_OBJWIN`.
pub const OBJ_MODE_OBJWIN: u8 = 2;
