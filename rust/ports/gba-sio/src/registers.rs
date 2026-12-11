//! Register layouts shared by `include/mgba/internal/gba/sio.h` and
//! `include/mgba/internal/gba/io.h`.

/// Number of GBA link ports (`MAX_GBAS`).
pub const MAX_GBAS: usize = 4;

/// `GBA_IRQ_SIO`, raised by the serial unit when a transfer finishes with IRQ enabled.
pub const GBA_IRQ_SIO: u8 = 0x7;

/// `RCNT_INITIAL` (`-0x8000`), which selects GPIO mode after a reset.
pub const RCNT_INITIAL: u16 = 0x8000;

/// A serial transfer mode (`enum GBASIOMode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SioMode {
    /// 8-bit normal (UART-less) transfer.
    Normal8,
    /// 32-bit normal transfer, used by the multiboot protocol.
    Normal32,
    /// Multiplayer transfer.
    Multi,
    /// UART transfer (unimplemented by the C unit).
    Uart,
    /// General-purpose I/O.
    Gpio,
    /// Joybus.
    JoyBus,
}

impl SioMode {
    /// Maps the four mode-selection bits `((RCNT & 0xC000) | (SIOCNT & 0x3000)) >> 12` to a
    /// mode exactly like `_switchMode`.
    #[must_use]
    pub const fn from_bits(bits: u16) -> Self {
        if bits < 8 {
            match bits & 0x3 {
                0 => Self::Normal8,
                1 => Self::Normal32,
                2 => Self::Multi,
                _ => Self::Uart,
            }
        } else if bits & 0xC == 0xC {
            Self::JoyBus
        } else {
            Self::Gpio
        }
    }

    /// The `enum GBASIOMode` value this mode was built from.
    #[must_use]
    pub const fn bits(self) -> u16 {
        match self {
            Self::Normal8 => 0,
            Self::Normal32 => 1,
            Self::Multi => 2,
            Self::Uart => 3,
            Self::Gpio => 8,
            Self::JoyBus => 12,
        }
    }

    /// The name `_modeName` reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal8 => "NORMAL8",
            Self::Normal32 => "NORMAL32",
            Self::Multi => "MULTI",
            Self::Uart => "UART",
            Self::Gpio => "GPIO",
            Self::JoyBus => "JOYBUS",
        }
    }
}

/// A register in the SIO page of the GBA I/O block.
///
/// `SIOMULTI0`/`SIOMULTI1` alias `SIODATA32_LO`/`SIODATA32_HI`, and `SIOMLT_SEND` aliases
/// `SIODATA8`; aliases share one I/O word, which is why the enum names the addresses rather than
/// the transfer roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SioRegister {
    /// `SIOMULTI0` (`0x120`), also `SIODATA32_LO`.
    Siomulti0,
    /// `SIOMULTI1` (`0x122`), also `SIODATA32_HI`.
    Siomulti1,
    /// `SIOMULTI2` (`0x124`).
    Siomulti2,
    /// `SIOMULTI3` (`0x126`).
    Siomulti3,
    /// `SIOMLT_SEND` (`0x12A`), also `SIODATA8`.
    SiomltSend,
    /// `JOYCNT` (`0x140`).
    Joycnt,
    /// `JOY_RECV_LO` (`0x150`).
    JoyRecvLo,
    /// `JOY_RECV_HI` (`0x152`).
    JoyRecvHi,
    /// `JOY_TRANS_LO` (`0x154`).
    JoyTransLo,
    /// `JOY_TRANS_HI` (`0x156`).
    JoyTransHi,
    /// `JOYSTAT` (`0x158`).
    Joystat,
}

impl SioRegister {
    /// The byte offset of the register in the I/O block.
    #[must_use]
    pub const fn address(self) -> u16 {
        match self {
            Self::Siomulti0 => 0x120,
            Self::Siomulti1 => 0x122,
            Self::Siomulti2 => 0x124,
            Self::Siomulti3 => 0x126,
            Self::SiomltSend => 0x12A,
            Self::Joycnt => 0x140,
            Self::JoyRecvLo => 0x150,
            Self::JoyRecvHi => 0x152,
            Self::JoyTransLo => 0x154,
            Self::JoyTransHi => 0x156,
            Self::Joystat => 0x158,
        }
    }

    /// The `memory.io` index (`address >> 1`).
    #[must_use]
    pub const fn index(self) -> usize {
        (self.address() >> 1) as usize
    }
}

/// Reads one bit (`GBASIOxxxIsFoo`).
pub(crate) const fn get(word: u16, bit: u32) -> bool {
    word & (1 << bit) != 0
}

/// Writes one bit (`GBASIOxxxSetFoo` / `Fill` / `Clear`).
pub(crate) const fn set(word: u16, bit: u32, on: bool) -> u16 {
    if on {
        word | (1 << bit)
    } else {
        word & !(1 << bit)
    }
}

/// Reads an `EXT_BITS` field.
pub(crate) const fn get_n(word: u16, start: u32, size: u32) -> u16 {
    (word >> start) & ((1 << size) - 1)
}

/// Writes an `INS_BITS` field.
pub(crate) const fn set_n(word: u16, start: u32, size: u32, value: u16) -> u16 {
    let mask = ((1 << size) - 1) << start;
    (word & !mask) | ((value << start) & mask)
}
