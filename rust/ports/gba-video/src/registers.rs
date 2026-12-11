//! Video I/O register addresses and bit layouts.
//!
//! Addresses are byte offsets into the GBA I/O block, exactly the `GBA_REG_*` values in
//! `include/mgba/internal/gba/io.h` (the C I/O array is indexed by `address >> 1`). The bit
//! helpers mirror the `DECL_BITFIELD` accessors in `include/mgba/internal/gba/video.h`; raw
//! words are used so the differential tests can compare them directly.

/// `DISPCNT`: display control.
pub const DISPCNT: u16 = 0x000;
/// `STEREOCNT`: stereo display control.
pub const STEREOCNT: u16 = 0x002;
/// `DISPSTAT`: display status and interrupt control.
pub const DISPSTAT: u16 = 0x004;
/// `VCOUNT`: current scanline (read-only).
pub const VCOUNT: u16 = 0x006;
/// `BG0CNT`: background 0 control.
pub const BG0CNT: u16 = 0x008;
/// `BG1CNT`: background 1 control.
pub const BG1CNT: u16 = 0x00A;
/// `BG2CNT`: background 2 control.
pub const BG2CNT: u16 = 0x00C;
/// `BG3CNT`: background 3 control.
pub const BG3CNT: u16 = 0x00E;
/// `BG0HOFS`: background 0 horizontal scroll.
pub const BG0HOFS: u16 = 0x010;
/// `BG0VOFS`: background 0 vertical scroll.
pub const BG0VOFS: u16 = 0x012;
/// `BG1HOFS`: background 1 horizontal scroll.
pub const BG1HOFS: u16 = 0x014;
/// `BG1VOFS`: background 1 vertical scroll.
pub const BG1VOFS: u16 = 0x016;
/// `BG2HOFS`: background 2 horizontal scroll.
pub const BG2HOFS: u16 = 0x018;
/// `BG2VOFS`: background 2 vertical scroll.
pub const BG2VOFS: u16 = 0x01A;
/// `BG3HOFS`: background 3 horizontal scroll.
pub const BG3HOFS: u16 = 0x01C;
/// `BG3VOFS`: background 3 vertical scroll.
pub const BG3VOFS: u16 = 0x01E;
/// `BG2PA`: background 2 affine parameter A.
pub const BG2PA: u16 = 0x020;
/// `BG2PB`: background 2 affine parameter B.
pub const BG2PB: u16 = 0x022;
/// `BG2PC`: background 2 affine parameter C.
pub const BG2PC: u16 = 0x024;
/// `BG2PD`: background 2 affine parameter D.
pub const BG2PD: u16 = 0x026;
/// `BG2X_LO`: background 2 reference X, low half.
pub const BG2X_LO: u16 = 0x028;
/// `BG2X_HI`: background 2 reference X, high half.
pub const BG2X_HI: u16 = 0x02A;
/// `BG2Y_LO`: background 2 reference Y, low half.
pub const BG2Y_LO: u16 = 0x02C;
/// `BG2Y_HI`: background 2 reference Y, high half.
pub const BG2Y_HI: u16 = 0x02E;
/// `BG3PA`: background 3 affine parameter A.
pub const BG3PA: u16 = 0x030;
/// `BG3PB`: background 3 affine parameter B.
pub const BG3PB: u16 = 0x032;
/// `BG3PC`: background 3 affine parameter C.
pub const BG3PC: u16 = 0x034;
/// `BG3PD`: background 3 affine parameter D.
pub const BG3PD: u16 = 0x036;
/// `BG3X_LO`: background 3 reference X, low half.
pub const BG3X_LO: u16 = 0x038;
/// `BG3X_HI`: background 3 reference X, high half.
pub const BG3X_HI: u16 = 0x03A;
/// `BG3Y_LO`: background 3 reference Y, low half.
pub const BG3Y_LO: u16 = 0x03C;
/// `BG3Y_HI`: background 3 reference Y, high half.
pub const BG3Y_HI: u16 = 0x03E;
/// `WIN0H`: window 0 horizontal bounds.
pub const WIN0H: u16 = 0x040;
/// `WIN1H`: window 1 horizontal bounds.
pub const WIN1H: u16 = 0x042;
/// `WIN0V`: window 0 vertical bounds.
pub const WIN0V: u16 = 0x044;
/// `WIN1V`: window 1 vertical bounds.
pub const WIN1V: u16 = 0x046;
/// `WININ`: window 0/1 layer enables.
pub const WININ: u16 = 0x048;
/// `WINOUT`: outside/obj-window layer enables.
pub const WINOUT: u16 = 0x04A;
/// `MOSAIC`: mosaic control.
pub const MOSAIC: u16 = 0x04C;
/// `BLDCNT`: blend control.
pub const BLDCNT: u16 = 0x050;
/// `BLDALPHA`: alpha blend coefficients.
pub const BLDALPHA: u16 = 0x052;
/// `BLDY`: brightness blend coefficient.
pub const BLDY: u16 = 0x054;

/// First audio register; the `io.c` video fast path stops here.
pub(crate) const SOUND1CNT_LO: u16 = 0x060;

/// Number of 16-bit words in the I/O block (`GBA_SIZE_IO >> 1`).
pub const IO_WORDS: usize = 0x200;

/// Whether `address` is one the `io.c` fast path sends straight to the renderer.
///
/// This is the `address < GBA_REG_SOUND1CNT_LO && (address > VCOUNT || address < DISPSTAT)`
/// condition. `DISPSTAT` and `VCOUNT` are handled by the video unit itself.
#[must_use]
pub const fn is_video_register(address: u16) -> bool {
    address < SOUND1CNT_LO && (address > VCOUNT || address < DISPSTAT)
}

/// `GBARegisterDISPCNTGetMode`.
#[must_use]
pub const fn dispcnt_mode(dispcnt: u16) -> u16 {
    dispcnt & 0x7
}

/// `GBARegisterDISPCNTIsCgb`.
#[must_use]
pub const fn dispcnt_cgb(dispcnt: u16) -> bool {
    dispcnt & 0x0008 != 0
}

/// `GBARegisterDISPCNTIsFrameSelect`.
#[must_use]
pub const fn dispcnt_frame_select(dispcnt: u16) -> bool {
    dispcnt & 0x0010 != 0
}

/// `GBARegisterDISPCNTIsHblankIntervalFree`.
#[must_use]
pub const fn dispcnt_hblank_interval_free(dispcnt: u16) -> bool {
    dispcnt & 0x0020 != 0
}

/// `GBARegisterDISPCNTGetObjCharacterMapping`.
#[must_use]
pub const fn dispcnt_obj_character_mapping(dispcnt: u16) -> u16 {
    (dispcnt >> 6) & 0x1
}

/// `GBARegisterDISPCNTIsForcedBlank`.
#[must_use]
pub const fn dispcnt_forced_blank(dispcnt: u16) -> bool {
    dispcnt & 0x0080 != 0
}

/// `GBARegisterDISPCNTIsBgNEnable` for `bg` in 0-3.
#[must_use]
pub const fn dispcnt_bg_enable(dispcnt: u16, bg: u16) -> bool {
    dispcnt & (0x0100 << bg) != 0
}

/// `GBARegisterDISPCNTIsObjEnable`.
#[must_use]
pub const fn dispcnt_obj_enable(dispcnt: u16) -> bool {
    dispcnt & 0x1000 != 0
}

/// `GBARegisterDISPSTATIsInVblank`.
#[must_use]
pub const fn dispstat_in_vblank(dispstat: u16) -> bool {
    dispstat & 0x0001 != 0
}

/// `GBARegisterDISPSTATIsInHblank`.
#[must_use]
pub const fn dispstat_in_hblank(dispstat: u16) -> bool {
    dispstat & 0x0002 != 0
}

/// `GBARegisterDISPSTATIsVcounter`.
#[must_use]
pub const fn dispstat_vcounter(dispstat: u16) -> bool {
    dispstat & 0x0004 != 0
}

/// `GBARegisterDISPSTATIsVblankIRQ`.
#[must_use]
pub const fn dispstat_vblank_irq(dispstat: u16) -> bool {
    dispstat & 0x0008 != 0
}

/// `GBARegisterDISPSTATIsHblankIRQ`.
#[must_use]
pub const fn dispstat_hblank_irq(dispstat: u16) -> bool {
    dispstat & 0x0010 != 0
}

/// `GBARegisterDISPSTATIsVcounterIRQ`.
#[must_use]
pub const fn dispstat_vcounter_irq(dispstat: u16) -> bool {
    dispstat & 0x0020 != 0
}

/// `GBARegisterDISPSTATGetVcountSetting`.
#[must_use]
pub const fn dispstat_vcount_setting(dispstat: u16) -> u16 {
    dispstat >> 8
}

/// `GBARegisterDISPSTATFillInVblank`.
#[must_use]
pub const fn dispstat_fill_in_vblank(dispstat: u16) -> u16 {
    dispstat | 0x0001
}

/// `GBARegisterDISPSTATClearInVblank`.
#[must_use]
pub const fn dispstat_clear_in_vblank(dispstat: u16) -> u16 {
    dispstat & !0x0001
}

/// `GBARegisterDISPSTATFillInHblank`.
#[must_use]
pub const fn dispstat_fill_in_hblank(dispstat: u16) -> u16 {
    dispstat | 0x0002
}

/// `GBARegisterDISPSTATClearInHblank`.
#[must_use]
pub const fn dispstat_clear_in_hblank(dispstat: u16) -> u16 {
    dispstat & !0x0002
}

/// `GBARegisterDISPSTATFillVcounter`.
#[must_use]
pub const fn dispstat_fill_vcounter(dispstat: u16) -> u16 {
    dispstat | 0x0004
}

/// `GBARegisterDISPSTATClearVcounter`.
#[must_use]
pub const fn dispstat_clear_vcounter(dispstat: u16) -> u16 {
    dispstat & !0x0004
}

/// `GBARegisterBGCNTIs256Color`.
#[must_use]
pub const fn bgcnt_256_color(bgcnt: u16) -> bool {
    bgcnt & 0x0080 != 0
}

/// `GBARegisterBGCNTGetPriority`.
#[must_use]
pub const fn bgcnt_priority(bgcnt: u16) -> u16 {
    bgcnt & 0x3
}

/// `GBARegisterBGCNTGetCharBase`.
#[must_use]
pub const fn bgcnt_char_base(bgcnt: u16) -> u16 {
    (bgcnt >> 2) & 0x3
}

/// `GBARegisterBGCNTGetScreenBase`.
#[must_use]
pub const fn bgcnt_screen_base(bgcnt: u16) -> u16 {
    (bgcnt >> 8) & 0x1F
}

/// `GBARegisterBGCNTGetSize`.
#[must_use]
pub const fn bgcnt_size(bgcnt: u16) -> u16 {
    bgcnt >> 14
}

/// `GBARegisterBLDCNTGetEffect`.
#[must_use]
pub const fn bldcnt_effect(bldcnt: u16) -> u16 {
    (bldcnt >> 6) & 0x3
}
