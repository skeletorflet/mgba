//! GBA I/O register addresses, word indices and masks.
//!
//! Addresses are byte offsets into the I/O block, matching `enum GBAIORegisters` in
//! `include/mgba/internal/gba/io.h`. The block itself is 512 halfwords (`memory.io`).

/// Size of the I/O block in bytes (`GBA_SIZE_IO`).
pub const IO_SIZE: u32 = 0x400;

/// Number of halfwords in the I/O block.
pub const IO_WORDS: usize = 0x200;

/// Last normal I/O register (`GBA_REG_MAX`).
pub const REG_MAX: u32 = 0x20A;

// Video.
pub const DISPCNT: u32 = 0x000;
pub const STEREOCNT: u32 = 0x002;
pub const DISPSTAT: u32 = 0x004;
pub const VCOUNT: u32 = 0x006;
pub const BG0CNT: u32 = 0x008;
pub const BG1CNT: u32 = 0x00A;
pub const BG2CNT: u32 = 0x00C;
pub const BG3CNT: u32 = 0x00E;
pub const BG0HOFS: u32 = 0x010;
pub const BG0VOFS: u32 = 0x012;
pub const BG1HOFS: u32 = 0x014;
pub const BG1VOFS: u32 = 0x016;
pub const BG2HOFS: u32 = 0x018;
pub const BG2VOFS: u32 = 0x01A;
pub const BG3HOFS: u32 = 0x01C;
pub const BG3VOFS: u32 = 0x01E;
pub const BG2PA: u32 = 0x020;
pub const BG2PB: u32 = 0x022;
pub const BG2PC: u32 = 0x024;
pub const BG2PD: u32 = 0x026;
pub const BG2X_LO: u32 = 0x028;
pub const BG2X_HI: u32 = 0x02A;
pub const BG2Y_LO: u32 = 0x02C;
pub const BG2Y_HI: u32 = 0x02E;
pub const BG3PA: u32 = 0x030;
pub const BG3PB: u32 = 0x032;
pub const BG3PC: u32 = 0x034;
pub const BG3PD: u32 = 0x036;
pub const BG3X_LO: u32 = 0x038;
pub const BG3X_HI: u32 = 0x03A;
pub const BG3Y_LO: u32 = 0x03C;
pub const BG3Y_HI: u32 = 0x03E;
pub const WIN0H: u32 = 0x040;
pub const WIN1H: u32 = 0x042;
pub const WIN0V: u32 = 0x044;
pub const WIN1V: u32 = 0x046;
pub const WININ: u32 = 0x048;
pub const WINOUT: u32 = 0x04A;
pub const MOSAIC: u32 = 0x04C;
pub const BLDCNT: u32 = 0x050;
pub const BLDALPHA: u32 = 0x052;
pub const BLDY: u32 = 0x054;

// Sound.
pub const SOUND1CNT_LO: u32 = 0x060;
pub const SOUND1CNT_HI: u32 = 0x062;
pub const SOUND1CNT_X: u32 = 0x064;
pub const SOUND2CNT_LO: u32 = 0x068;
pub const SOUND2CNT_HI: u32 = 0x06C;
pub const SOUND3CNT_LO: u32 = 0x070;
pub const SOUND3CNT_HI: u32 = 0x072;
pub const SOUND3CNT_X: u32 = 0x074;
pub const SOUND4CNT_LO: u32 = 0x078;
pub const SOUND4CNT_HI: u32 = 0x07C;

// Byte-lane addresses used by `GBAIOWrite8`.
pub const SOUND1CNT_HI_1: u32 = SOUND1CNT_HI + 1;
pub const SOUND1CNT_X_1: u32 = SOUND1CNT_X + 1;
pub const SOUND2CNT_LO_1: u32 = SOUND2CNT_LO + 1;
pub const SOUND2CNT_HI_1: u32 = SOUND2CNT_HI + 1;
pub const SOUND3CNT_HI_1: u32 = SOUND3CNT_HI + 1;
pub const SOUND3CNT_X_1: u32 = SOUND3CNT_X + 1;
pub const SOUND4CNT_LO_1: u32 = SOUND4CNT_LO + 1;
pub const SOUND4CNT_HI_1: u32 = SOUND4CNT_HI + 1;
pub const SOUNDCNT_LO: u32 = 0x080;
pub const SOUNDCNT_HI: u32 = 0x082;
pub const SOUNDCNT_X: u32 = 0x084;
pub const SOUNDBIAS: u32 = 0x088;
pub const WAVE_RAM0_LO: u32 = 0x090;
pub const WAVE_RAM0_HI: u32 = 0x092;
pub const WAVE_RAM1_LO: u32 = 0x094;
pub const WAVE_RAM1_HI: u32 = 0x096;
pub const WAVE_RAM2_LO: u32 = 0x098;
pub const WAVE_RAM2_HI: u32 = 0x09A;
pub const WAVE_RAM3_LO: u32 = 0x09C;
pub const WAVE_RAM3_HI: u32 = 0x09E;
pub const FIFO_A_LO: u32 = 0x0A0;
pub const FIFO_A_HI: u32 = 0x0A2;
pub const FIFO_B_LO: u32 = 0x0A4;
pub const FIFO_B_HI: u32 = 0x0A6;

// DMA.
pub const DMA0SAD_LO: u32 = 0x0B0;
pub const DMA0SAD_HI: u32 = 0x0B2;
pub const DMA0DAD_LO: u32 = 0x0B4;
pub const DMA0DAD_HI: u32 = 0x0B6;
pub const DMA0CNT_LO: u32 = 0x0B8;
pub const DMA0CNT_HI: u32 = 0x0BA;
pub const DMA1SAD_LO: u32 = 0x0BC;
pub const DMA1SAD_HI: u32 = 0x0BE;
pub const DMA1DAD_LO: u32 = 0x0C0;
pub const DMA1DAD_HI: u32 = 0x0C2;
pub const DMA1CNT_LO: u32 = 0x0C4;
pub const DMA1CNT_HI: u32 = 0x0C6;
pub const DMA2SAD_LO: u32 = 0x0C8;
pub const DMA2SAD_HI: u32 = 0x0CA;
pub const DMA2DAD_LO: u32 = 0x0CC;
pub const DMA2DAD_HI: u32 = 0x0CE;
pub const DMA2CNT_LO: u32 = 0x0D0;
pub const DMA2CNT_HI: u32 = 0x0D2;
pub const DMA3SAD_LO: u32 = 0x0D4;
pub const DMA3SAD_HI: u32 = 0x0D6;
pub const DMA3DAD_LO: u32 = 0x0D8;
pub const DMA3DAD_HI: u32 = 0x0DA;
pub const DMA3CNT_LO: u32 = 0x0DC;
pub const DMA3CNT_HI: u32 = 0x0DE;

// Timers.
pub const TM0CNT_LO: u32 = 0x100;
pub const TM0CNT_HI: u32 = 0x102;
pub const TM1CNT_LO: u32 = 0x104;
pub const TM1CNT_HI: u32 = 0x106;
pub const TM2CNT_LO: u32 = 0x108;
pub const TM2CNT_HI: u32 = 0x10A;
pub const TM3CNT_LO: u32 = 0x10C;
pub const TM3CNT_HI: u32 = 0x10E;

// SIO (several aliases share one I/O word).
pub const SIODATA32_LO: u32 = 0x120;
pub const SIOMULTI0: u32 = 0x120;
pub const SIODATA32_HI: u32 = 0x122;
pub const SIOMULTI1: u32 = 0x122;
pub const SIOMULTI2: u32 = 0x124;
pub const SIOMULTI3: u32 = 0x126;
pub const SIOCNT: u32 = 0x128;
pub const SIOMLT_SEND: u32 = 0x12A;
pub const SIODATA8: u32 = 0x12A;
pub const RCNT: u32 = 0x134;
pub const JOYCNT: u32 = 0x140;
pub const JOY_RECV_LO: u32 = 0x150;
pub const JOY_RECV_HI: u32 = 0x152;
pub const JOY_TRANS_LO: u32 = 0x154;
pub const JOY_TRANS_HI: u32 = 0x156;
pub const JOYSTAT: u32 = 0x158;

// Keypad.
pub const KEYINPUT: u32 = 0x130;
pub const KEYCNT: u32 = 0x132;

// Interrupts and misc.
pub const IE: u32 = 0x200;
pub const IF: u32 = 0x202;
pub const WAITCNT: u32 = 0x204;
pub const IME: u32 = 0x208;
pub const POSTFLG: u32 = 0x300;
pub const HALTCNT: u32 = 0x301;
pub const EXWAITCNT_LO: u32 = 0x800;
pub const EXWAITCNT_HI: u32 = 0x802;
pub const INTERNAL_EXWAITCNT_LO: u32 = 0x210;
pub const INTERNAL_EXWAITCNT_HI: u32 = 0x212;
pub const INTERNAL_MAX: u32 = 0x214;
pub const DEBUG_STRING: u32 = 0xFFF600;
pub const DEBUG_FLAGS: u32 = 0xFFF700;
pub const DEBUG_ENABLE: u32 = 0xFFF780;

/// `RCNT_INITIAL`.
pub const RCNT_INITIAL: u16 = 0x8000;

/// `JOYSTAT_TRANS`.
pub const JOYSTAT_TRANS: u16 = 8;
/// `JOYSTAT_RECV`.
pub const JOYSTAT_RECV: u16 = 2;

/// `GBA_IRQ_VCOUNTER`.
pub const GBA_IRQ_VCOUNTER: u8 = 0x2;

/// `GBA_IRQ_KEYPAD`.
pub const GBA_IRQ_KEYPAD: u8 = 0xC;

/// The halfword index of a byte address (`address >> 1`).
#[must_use]
pub const fn index(address: u32) -> usize {
    (address >> 1) as usize
}

/// `GBAIOIsReadConstant`: registers whose reads do not disable idle-loop removal.
#[must_use]
pub const fn is_read_constant(address: u32) -> bool {
    matches!(
        address,
        BG0CNT
            | BG1CNT
            | BG2CNT
            | BG3CNT
            | WININ
            | WINOUT
            | BLDCNT
            | BLDALPHA
            | SOUND1CNT_LO
            | SOUND1CNT_HI
            | SOUND1CNT_X
            | SOUND2CNT_LO
            | SOUND2CNT_HI
            | SOUND3CNT_LO
            | SOUND3CNT_HI
            | SOUND3CNT_X
            | SOUND4CNT_LO
            | SOUND4CNT_HI
            | SOUNDCNT_LO
            | SOUNDCNT_HI
            | TM0CNT_HI
            | TM1CNT_HI
            | TM2CNT_HI
            | TM3CNT_HI
            | KEYINPUT
            | KEYCNT
            | IE
    )
}
