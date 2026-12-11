//! GB I/O register addresses, masks and names.
//!
//! Addresses match `enum GBIORegisters` in `include/mgba/internal/gb/io.h`. The I/O page is
//! `GB_SIZE_IO` (128) bytes; `IE` is not part of the page and lives in `GBMemory::ie`, but its
//! address is `0xFF` and `GBIORead`/`GBIOWrite` special-case it.

/// `GB_SIZE_IO`: size of `memory.io`.
pub const IO_SIZE: usize = 0x80;

/// `GB_REG_MAX`.
pub const REG_MAX: usize = 0x100;

/// `GB_REG_JOYP`.
pub const GB_REG_JOYP: u8 = 0x00;
/// `GB_REG_SB`.
pub const GB_REG_SB: u8 = 0x01;
/// `GB_REG_SC`.
pub const GB_REG_SC: u8 = 0x02;

/// `GB_REG_DIV`.
pub const GB_REG_DIV: u8 = 0x04;
/// `GB_REG_TIMA`.
pub const GB_REG_TIMA: u8 = 0x05;
/// `GB_REG_TMA`.
pub const GB_REG_TMA: u8 = 0x06;
/// `GB_REG_TAC`.
pub const GB_REG_TAC: u8 = 0x07;

/// `GB_REG_IF`.
pub const GB_REG_IF: u8 = 0x0F;
/// `GB_REG_IE`.
pub const GB_REG_IE: u8 = 0xFF;

/// `GB_REG_NR10`.
pub const GB_REG_NR10: u8 = 0x10;
/// `GB_REG_NR11`.
pub const GB_REG_NR11: u8 = 0x11;
/// `GB_REG_NR12`.
pub const GB_REG_NR12: u8 = 0x12;
/// `GB_REG_NR13`.
pub const GB_REG_NR13: u8 = 0x13;
/// `GB_REG_NR14`.
pub const GB_REG_NR14: u8 = 0x14;
/// `GB_REG_NR21`.
pub const GB_REG_NR21: u8 = 0x16;
/// `GB_REG_NR22`.
pub const GB_REG_NR22: u8 = 0x17;
/// `GB_REG_NR23`.
pub const GB_REG_NR23: u8 = 0x18;
/// `GB_REG_NR24`.
pub const GB_REG_NR24: u8 = 0x19;
/// `GB_REG_NR30`.
pub const GB_REG_NR30: u8 = 0x1A;
/// `GB_REG_NR31`.
pub const GB_REG_NR31: u8 = 0x1B;
/// `GB_REG_NR32`.
pub const GB_REG_NR32: u8 = 0x1C;
/// `GB_REG_NR33`.
pub const GB_REG_NR33: u8 = 0x1D;
/// `GB_REG_NR34`.
pub const GB_REG_NR34: u8 = 0x1E;
/// `GB_REG_NR41`.
pub const GB_REG_NR41: u8 = 0x20;
/// `GB_REG_NR42`.
pub const GB_REG_NR42: u8 = 0x21;
/// `GB_REG_NR43`.
pub const GB_REG_NR43: u8 = 0x22;
/// `GB_REG_NR44`.
pub const GB_REG_NR44: u8 = 0x23;
/// `GB_REG_NR50`.
pub const GB_REG_NR50: u8 = 0x24;
/// `GB_REG_NR51`.
pub const GB_REG_NR51: u8 = 0x25;
/// `GB_REG_NR52`.
pub const GB_REG_NR52: u8 = 0x26;

/// `GB_REG_WAVE_0`.
pub const GB_REG_WAVE_0: u8 = 0x30;
/// `GB_REG_WAVE_1`.
pub const GB_REG_WAVE_1: u8 = 0x31;
/// `GB_REG_WAVE_2`.
pub const GB_REG_WAVE_2: u8 = 0x32;
/// `GB_REG_WAVE_3`.
pub const GB_REG_WAVE_3: u8 = 0x33;
/// `GB_REG_WAVE_4`.
pub const GB_REG_WAVE_4: u8 = 0x34;
/// `GB_REG_WAVE_5`.
pub const GB_REG_WAVE_5: u8 = 0x35;
/// `GB_REG_WAVE_6`.
pub const GB_REG_WAVE_6: u8 = 0x36;
/// `GB_REG_WAVE_7`.
pub const GB_REG_WAVE_7: u8 = 0x37;
/// `GB_REG_WAVE_8`.
pub const GB_REG_WAVE_8: u8 = 0x38;
/// `GB_REG_WAVE_9`.
pub const GB_REG_WAVE_9: u8 = 0x39;
/// `GB_REG_WAVE_A`.
pub const GB_REG_WAVE_A: u8 = 0x3A;
/// `GB_REG_WAVE_B`.
pub const GB_REG_WAVE_B: u8 = 0x3B;
/// `GB_REG_WAVE_C`.
pub const GB_REG_WAVE_C: u8 = 0x3C;
/// `GB_REG_WAVE_D`.
pub const GB_REG_WAVE_D: u8 = 0x3D;
/// `GB_REG_WAVE_E`.
pub const GB_REG_WAVE_E: u8 = 0x3E;
/// `GB_REG_WAVE_F`.
pub const GB_REG_WAVE_F: u8 = 0x3F;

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
/// `GB_REG_DMA`.
pub const GB_REG_DMA: u8 = 0x46;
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

/// `GB_REG_KEY0`.
pub const GB_REG_KEY0: u8 = 0x4C;
/// `GB_REG_KEY1`.
pub const GB_REG_KEY1: u8 = 0x4D;
/// `GB_REG_VBK`.
pub const GB_REG_VBK: u8 = 0x4F;
/// `GB_REG_BANK`.
pub const GB_REG_BANK: u8 = 0x50;
/// `GB_REG_HDMA1`.
pub const GB_REG_HDMA1: u8 = 0x51;
/// `GB_REG_HDMA2`.
pub const GB_REG_HDMA2: u8 = 0x52;
/// `GB_REG_HDMA3`.
pub const GB_REG_HDMA3: u8 = 0x53;
/// `GB_REG_HDMA4`.
pub const GB_REG_HDMA4: u8 = 0x54;
/// `GB_REG_HDMA5`.
pub const GB_REG_HDMA5: u8 = 0x55;
/// `GB_REG_RP`.
pub const GB_REG_RP: u8 = 0x56;
/// `GB_REG_BCPS`.
pub const GB_REG_BCPS: u8 = 0x68;
/// `GB_REG_BCPD`.
pub const GB_REG_BCPD: u8 = 0x69;
/// `GB_REG_OCPS`.
pub const GB_REG_OCPS: u8 = 0x6A;
/// `GB_REG_OCPD`.
pub const GB_REG_OCPD: u8 = 0x6B;
/// `GB_REG_OPRI`.
pub const GB_REG_OPRI: u8 = 0x6C;
/// `GB_REG_SVBK`.
pub const GB_REG_SVBK: u8 = 0x70;
/// `GB_REG_PSWX`.
pub const GB_REG_PSWX: u8 = 0x72;
/// `GB_REG_PSWY`.
pub const GB_REG_PSWY: u8 = 0x73;
/// `GB_REG_PSW`.
pub const GB_REG_PSW: u8 = 0x74;
/// `GB_REG_UNK75`.
pub const GB_REG_UNK75: u8 = 0x75;
/// `GB_REG_PCM12`.
pub const GB_REG_PCM12: u8 = 0x76;
/// `GB_REG_PCM34`.
pub const GB_REG_PCM34: u8 = 0x77;

/// `GB_IRQ_VBLANK`.
pub const GB_IRQ_VBLANK: u8 = 0x0;
/// `GB_IRQ_LCDSTAT`.
pub const GB_IRQ_LCDSTAT: u8 = 0x1;
/// `GB_IRQ_TIMER`.
pub const GB_IRQ_TIMER: u8 = 0x2;
/// `GB_IRQ_SIO`.
pub const GB_IRQ_SIO: u8 = 0x3;
/// `GB_IRQ_KEYPAD`.
pub const GB_IRQ_KEYPAD: u8 = 0x4;

/// `GB_MODEL_AUTODETECT`.
pub const GB_MODEL_AUTODETECT: u32 = 0xFF;
/// `GB_MODEL_DMG`.
pub const GB_MODEL_DMG: u32 = 0x00;
/// `GB_MODEL_SGB`.
pub const GB_MODEL_SGB: u32 = 0x20;
/// `GB_MODEL_MGB`.
pub const GB_MODEL_MGB: u32 = 0x40;
/// `GB_MODEL_SGB2`.
pub const GB_MODEL_SGB2: u32 = 0x60;
/// `GB_MODEL_CGB`.
pub const GB_MODEL_CGB: u32 = 0x80;
/// `GB_MODEL_SCGB`.
pub const GB_MODEL_SCGB: u32 = 0xA0;
/// `GB_MODEL_AGB`.
pub const GB_MODEL_AGB: u32 = 0xC0;

/// `GB_AUDIO_DMG` (also `GB_AUDIO_MGB`).
pub const GB_AUDIO_DMG: u32 = 0;
/// `GB_AUDIO_CGB`.
pub const GB_AUDIO_CGB: u32 = 1;
/// `GB_AUDIO_AGB`.
pub const GB_AUDIO_AGB: u32 = 2;
/// `GB_AUDIO_GBA`.
pub const GB_AUDIO_GBA: u32 = 3;

/// `gb->model >= GB_MODEL_CGB`.
#[must_use]
pub const fn model_is_cgb(model: u32) -> bool {
    model >= GB_MODEL_CGB
}

/// `gb->model & GB_MODEL_SGB`.
#[must_use]
pub const fn model_has_sgb(model: u32) -> bool {
    model & GB_MODEL_SGB != 0
}

/// `gb->model & GB_MODEL_CGB`.
#[must_use]
pub const fn model_has_cgb(model: u32) -> bool {
    model & GB_MODEL_CGB != 0
}

/// `_registerMask`: read-only bits ORed into a register read.
#[must_use]
pub const fn register_mask(address: u8) -> u8 {
    match address {
        GB_REG_SC => 0x7E, // TODO: GBC differences
        GB_REG_IF => 0xE0,
        GB_REG_TAC => 0xF8,
        GB_REG_NR10 => 0x80,
        GB_REG_NR11 => 0x3F,
        GB_REG_NR12 => 0x00,
        GB_REG_NR13 => 0xFF,
        GB_REG_NR14 => 0xBF,
        GB_REG_NR21 => 0x3F,
        GB_REG_NR22 => 0x00,
        GB_REG_NR23 => 0xFF,
        GB_REG_NR24 => 0xBF,
        GB_REG_NR30 => 0x7F,
        GB_REG_NR31 => 0xFF,
        GB_REG_NR32 => 0x9F,
        GB_REG_NR33 => 0xFF,
        GB_REG_NR34 => 0xBF,
        GB_REG_NR41 => 0xFF,
        GB_REG_NR42 => 0x00,
        GB_REG_NR43 => 0x00,
        GB_REG_NR44 => 0xBF,
        GB_REG_NR50 => 0x00,
        GB_REG_NR51 => 0x00,
        GB_REG_NR52 => 0x70,
        GB_REG_STAT => 0x80,
        GB_REG_KEY1 => 0x7E,
        GB_REG_VBK => 0xFE,
        GB_REG_OCPS => 0x40,
        GB_REG_BCPS => 0x40,
        GB_REG_OPRI => 0xFE,
        GB_REG_SVBK => 0xF8,
        GB_REG_UNK75 => 0x8F,
        GB_REG_IE => 0xE0,
        _ => 0x00,
    }
}

/// `GBIORegisterNames`; empty entries are registers with no name in the C table.
pub const REGISTER_NAMES: [&str; REG_MAX] = {
    let mut names = [""; REG_MAX];
    names[GB_REG_JOYP as usize] = "JOYP";
    names[GB_REG_SB as usize] = "SB";
    names[GB_REG_SC as usize] = "SC";
    names[GB_REG_DIV as usize] = "DIV";
    names[GB_REG_TIMA as usize] = "TIMA";
    names[GB_REG_TMA as usize] = "TMA";
    names[GB_REG_TAC as usize] = "TAC";
    names[GB_REG_IF as usize] = "IF";
    names[GB_REG_NR10 as usize] = "NR10";
    names[GB_REG_NR11 as usize] = "NR11";
    names[GB_REG_NR12 as usize] = "NR12";
    names[GB_REG_NR13 as usize] = "NR13";
    names[GB_REG_NR14 as usize] = "NR14";
    names[GB_REG_NR21 as usize] = "NR21";
    names[GB_REG_NR22 as usize] = "NR22";
    names[GB_REG_NR23 as usize] = "NR23";
    names[GB_REG_NR24 as usize] = "NR24";
    names[GB_REG_NR30 as usize] = "NR30";
    names[GB_REG_NR31 as usize] = "NR31";
    names[GB_REG_NR32 as usize] = "NR32";
    names[GB_REG_NR33 as usize] = "NR33";
    names[GB_REG_NR34 as usize] = "NR34";
    names[GB_REG_NR41 as usize] = "NR41";
    names[GB_REG_NR42 as usize] = "NR42";
    names[GB_REG_NR43 as usize] = "NR43";
    names[GB_REG_NR44 as usize] = "NR44";
    names[GB_REG_NR50 as usize] = "NR50";
    names[GB_REG_NR51 as usize] = "NR51";
    names[GB_REG_NR52 as usize] = "NR52";
    names[GB_REG_LCDC as usize] = "LCDC";
    names[GB_REG_STAT as usize] = "STAT";
    names[GB_REG_SCY as usize] = "SCY";
    names[GB_REG_SCX as usize] = "SCX";
    names[GB_REG_LY as usize] = "LY";
    names[GB_REG_LYC as usize] = "LYC";
    names[GB_REG_DMA as usize] = "DMA";
    names[GB_REG_BGP as usize] = "BGP";
    names[GB_REG_OBP0 as usize] = "OBP0";
    names[GB_REG_OBP1 as usize] = "OBP1";
    names[GB_REG_WY as usize] = "WY";
    names[GB_REG_WX as usize] = "WX";
    names[GB_REG_KEY0 as usize] = "KEY0";
    names[GB_REG_KEY1 as usize] = "KEY1";
    names[GB_REG_VBK as usize] = "VBK";
    names[GB_REG_BANK as usize] = "BANK";
    names[GB_REG_HDMA1 as usize] = "HDMA1";
    names[GB_REG_HDMA2 as usize] = "HDMA2";
    names[GB_REG_HDMA3 as usize] = "HDMA3";
    names[GB_REG_HDMA4 as usize] = "HDMA4";
    names[GB_REG_HDMA5 as usize] = "HDMA5";
    names[GB_REG_RP as usize] = "RP";
    names[GB_REG_BCPS as usize] = "BCPS";
    names[GB_REG_BCPD as usize] = "BCPD";
    names[GB_REG_OCPS as usize] = "OCPS";
    names[GB_REG_OCPD as usize] = "OCPD";
    names[GB_REG_OPRI as usize] = "OPRI";
    names[GB_REG_SVBK as usize] = "SVBK";
    names[GB_REG_IE as usize] = "IE";
    names
};

/// The audio registers the I/O block writes while the PSG is off.
#[must_use]
pub const fn is_wave_register(address: u8) -> bool {
    address >= GB_REG_WAVE_0 && address <= GB_REG_WAVE_F
}
