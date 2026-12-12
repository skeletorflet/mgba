#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA e-Reader cartridge: `src/gba/cart/ereader.c`.
//!
//! [`Ereader`] is `struct GBACartEReader`: the two control registers in the cartridge flash
//! window, the serial command state machine the game clocks through them, the 40-byte data
//! window, and the dot-code buffer the data window is sampled from. [`Ereader::scan`] is
//! `GBACartEReaderScan`: it turns an e-Reader card image into that dot-code buffer, and
//! [`Ereader::queue_card`] is `GBACartEReaderQueueCard`, the host seam a frontend uses to hand
//! a raw card image to the next scan.
//!
//! The card image decoder is the host-side half of the C file: [`scan::Scan`] is
//! `struct EReaderScan`, the pipeline behind `EReaderScanLoadImage*`, `EReaderScanCard` and
//! `EReaderScanSaveRaw`. [`dotcode`] renders the raw or binary card images back into dot-code
//! images, mirroring `tools/make-dotcode.py`, so a caller can test the scanner end to end.
//!
//! The crate accepts the raw dot-code block stream (`2076`, `2112`, `2912`, `1308`, `1344`,
//! `1872`, `5456` or `3520` bytes), exactly the input `GBACartEReaderScan` accepts.
//!
//! ### Deliberate divergences
//!
//! The C original has two unchecked accesses the Rust port cannot reproduce safely
//! (`DECISIONS.md` ADR-005): a data-window read at `0x40088` walks past the 44-halfword buffer
//! into the next struct member, and the dot sampler indexes the mapped buffer without a bounds
//! check. The port reads the data window as the contiguous `data`/`serial` storage the C layout
//! produces and returns zero outside it; the dot sampler returns zero for out-of-range dots.
//! No emulator-visible path depends on either access.

pub mod dotcode;
pub mod scan;

/// `HW_EREADER`.
pub const HW_EREADER: u32 = 128;
/// `GBA_IRQ_GAMEPAK`.
pub const GBA_IRQ_GAMEPAK: u8 = 0xD;

/// `EREADER_DOTCODE_STRIDE`.
pub const EREADER_DOTCODE_STRIDE: usize = 1420;
/// `EREADER_DOTCODE_SIZE`.
pub const EREADER_DOTCODE_SIZE: usize = EREADER_DOTCODE_STRIDE * 40;
/// `EREADER_CARDS_MAX`.
pub const EREADER_CARDS_MAX: usize = 16;
/// `EREADER_BLOCK_SIZE`: bytes the data window exposes.
pub const EREADER_BLOCK_SIZE: usize = 40;

/// `EReaderControl0.Data` (bit 0).
pub const CONTROL0_DATA: u8 = 1 << 0;
/// `EReaderControl0.Clock` (bit 1).
pub const CONTROL0_CLOCK: u8 = 1 << 1;
/// `EReaderControl0.Direction` (bit 2).
pub const CONTROL0_DIRECTION: u8 = 1 << 2;
/// `EReaderControl0.LedEnable` (bit 3).
pub const CONTROL0_LED_ENABLE: u8 = 1 << 3;
/// `EReaderControl0.Scan` (bit 4).
pub const CONTROL0_SCAN: u8 = 1 << 4;
/// `EReaderControl0.Phi` (bit 5).
pub const CONTROL0_PHI: u8 = 1 << 5;
/// `EReaderControl0.PowerEnable` (bit 6).
pub const CONTROL0_POWER_ENABLE: u8 = 1 << 6;

/// `EReaderControl1.Scanline` (bit 1).
pub const CONTROL1_SCANLINE: u8 = 1 << 1;
/// `EReaderControl1.Unk1` (bit 4).
pub const CONTROL1_UNK1: u8 = 1 << 4;
/// `EReaderControl1.Voltage` (bit 5).
pub const CONTROL1_VOLTAGE: u8 = 1 << 5;

/// `EREADER_SERIAL_INACTIVE`.
pub const SERIAL_INACTIVE: u8 = 0;
/// `EREADER_SERIAL_STARTING`.
pub const SERIAL_STARTING: u8 = 1;
/// `EREADER_SERIAL_BIT_0`.
pub const SERIAL_BIT_0: u8 = 2;
/// `EREADER_SERIAL_END_BIT`.
pub const SERIAL_END_BIT: u8 = 10;

/// `EREADER_COMMAND_IDLE`.
pub const COMMAND_IDLE: u8 = 0;
/// `EREADER_COMMAND_WRITE_DATA`.
pub const COMMAND_WRITE_DATA: u8 = 1;
/// `EREADER_COMMAND_SET_INDEX`.
pub const COMMAND_SET_INDEX: u8 = 0x22;
/// `EREADER_COMMAND_READ_DATA`.
pub const COMMAND_READ_DATA: u8 = 0x23;

/// Size of [`Ereader::save_state`]'s layout.
pub const STATE_SIZE: usize = 200;

/// `EReaderControl0IsData`.
#[must_use]
pub const fn control0_is_data(value: u8) -> bool {
    value & CONTROL0_DATA != 0
}
/// `EReaderControl0IsClock`.
#[must_use]
pub const fn control0_is_clock(value: u8) -> bool {
    value & CONTROL0_CLOCK != 0
}
/// `EReaderControl0IsDirection`.
#[must_use]
pub const fn control0_is_direction(value: u8) -> bool {
    value & CONTROL0_DIRECTION != 0
}
/// `EReaderControl0IsLedEnable`.
#[must_use]
pub const fn control0_is_led_enable(value: u8) -> bool {
    value & CONTROL0_LED_ENABLE != 0
}
/// `EReaderControl0IsScan`.
#[must_use]
pub const fn control0_is_scan(value: u8) -> bool {
    value & CONTROL0_SCAN != 0
}
/// `EReaderControl0GetData`.
#[must_use]
pub const fn control0_get_data(value: u8) -> u8 {
    value & CONTROL0_DATA
}
/// `EReaderControl0SetData`.
#[must_use]
pub const fn control0_set_data(value: u8, data: u8) -> u8 {
    (value & !CONTROL0_DATA) | (data & CONTROL0_DATA)
}
/// `EReaderControl0ClearData`.
#[must_use]
pub const fn control0_clear_data(value: u8) -> u8 {
    value & !CONTROL0_DATA
}
/// `EReaderControl1IsScanline`.
#[must_use]
pub const fn control1_is_scanline(value: u8) -> bool {
    value & CONTROL1_SCANLINE != 0
}
/// `EReaderControl1FillScanline`.
#[must_use]
pub const fn control1_fill_scanline(value: u8) -> u8 {
    value | CONTROL1_SCANLINE
}

pub(crate) const NYBBLE_5BIT: [[u8; 5]; 16] = [
    [0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1],
    [0, 0, 0, 1, 0],
    [1, 0, 0, 1, 0],
    [0, 0, 1, 0, 0],
    [0, 0, 1, 0, 1],
    [0, 0, 1, 1, 0],
    [1, 0, 1, 1, 0],
    [0, 1, 0, 0, 0],
    [0, 1, 0, 0, 1],
    [0, 1, 0, 1, 0],
    [1, 0, 1, 0, 0],
    [0, 1, 1, 0, 0],
    [0, 1, 1, 0, 1],
    [1, 0, 0, 0, 1],
    [1, 0, 0, 0, 0],
];

const CALIBRATION_TEMPLATE: [u8; 83] = [
    0x43, 0x61, 0x72, 0x64, 0x2d, 0x45, 0x20, 0x52, 0x65, 0x61, 0x64, 0x65, 0x72, 0x20, 0x32, 0x30,
    0x30, 0x31, 0x00, 0x00, 0xcf, 0x72, 0x2f, 0x37, 0x3a, 0x3a, 0x3a, 0x38, 0x33, 0x30, 0x30, 0x37,
    0x3a, 0x39, 0x37, 0x35, 0x33, 0x2f, 0x2f, 0x34, 0x36, 0x36, 0x37, 0x36, 0x34, 0x31, 0x2d, 0x30,
    0x32, 0x34, 0x35, 0x35, 0x34, 0x30, 0x2a, 0x2d, 0x2d, 0x2f, 0x31, 0x32, 0x31, 0x2f, 0x29, 0x2a,
    0x2c, 0x2b, 0x2c, 0x2e, 0x2e, 0x2d, 0x18, 0x2d, 0x8f, 0x03, 0x00, 0x00, 0xc0, 0xfd, 0x77, 0x00,
    0x00, 0x00, 0x01,
];

pub(crate) const ADDRESS_CODES: [u16; 54] = [
    1023, 1174, 2628, 3373, 4233, 6112, 6450, 7771, 8826, 9491, 11201, 11432, 12556, 13925, 14519,
    16350, 16629, 18332, 18766, 20007, 21379, 21738, 23096, 23889, 24944, 26137, 26827, 28578,
    29190, 30063, 31677, 31956, 33410, 34283, 35641, 35920, 37364, 38557, 38991, 40742, 41735,
    42094, 43708, 44501, 45169, 46872, 47562, 48803, 49544, 50913, 51251, 53082, 54014, 54679,
];

const DUMMY_HEADER_STRIP: [[u8; 0x10]; 2] = [
    [
        0x00, 0x30, 0x01, 0x01, 0x00, 0x01, 0x05, 0x10, 0x00, 0x00, 0x10, 0x13, 0x00, 0x00, 0x02,
        0x00,
    ],
    [
        0x00, 0x30, 0x01, 0x02, 0x00, 0x01, 0x08, 0x10, 0x00, 0x00, 0x10, 0x12, 0x00, 0x00, 0x01,
        0x00,
    ],
];

const DUMMY_HEADER_FIXED: [u8; 0x16] = [
    0x00, 0x00, 0x10, 0x00, 0x00, 0x19, 0x00, 0x00, 0x00, 0x08, 0x4e, 0x49, 0x4e, 0x54, 0x45, 0x4e,
    0x44, 0x4f, 0x00, 0x22, 0x00, 0x09,
];

pub(crate) const BLOCK_HEADER: [[u8; 0x18]; 2] = [
    [
        0x00, 0x02, 0x00, 0x01, 0x40, 0x10, 0x00, 0x1c, 0x10, 0x6f, 0x40, 0xda, 0x39, 0x25, 0x8e,
        0xe0, 0x7b, 0xb5, 0x98, 0xb6, 0x5b, 0xcf, 0x7f, 0x72,
    ],
    [
        0x00, 0x03, 0x00, 0x19, 0x40, 0x10, 0x00, 0x2c, 0x0e, 0x88, 0xed, 0x82, 0x50, 0x67, 0xfb,
        0xd1, 0x43, 0xee, 0x03, 0xc6, 0xc6, 0x2b, 0x2c, 0x93,
    ],
];

const RS_POW: [u8; 256] = [
    0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x87, 0x89, 0x95, 0xad, 0xdd, 0x3d, 0x7a, 0xf4,
    0x6f, 0xde, 0x3b, 0x76, 0xec, 0x5f, 0xbe, 0xfb, 0x71, 0xe2, 0x43, 0x86, 0x8b, 0x91, 0xa5, 0xcd,
    0x1d, 0x3a, 0x74, 0xe8, 0x57, 0xae, 0xdb, 0x31, 0x62, 0xc4, 0x0f, 0x1e, 0x3c, 0x78, 0xf0, 0x67,
    0xce, 0x1b, 0x36, 0x6c, 0xd8, 0x37, 0x6e, 0xdc, 0x3f, 0x7e, 0xfc, 0x7f, 0xfe, 0x7b, 0xf6, 0x6b,
    0xd6, 0x2b, 0x56, 0xac, 0xdf, 0x39, 0x72, 0xe4, 0x4f, 0x9e, 0xbb, 0xf1, 0x65, 0xca, 0x13, 0x26,
    0x4c, 0x98, 0xb7, 0xe9, 0x55, 0xaa, 0xd3, 0x21, 0x42, 0x84, 0x8f, 0x99, 0xb5, 0xed, 0x5d, 0xba,
    0xf3, 0x61, 0xc2, 0x03, 0x06, 0x0c, 0x18, 0x30, 0x60, 0xc0, 0x07, 0x0e, 0x1c, 0x38, 0x70, 0xe0,
    0x47, 0x8e, 0x9b, 0xb1, 0xe5, 0x4d, 0x9a, 0xb3, 0xe1, 0x45, 0x8a, 0x93, 0xa1, 0xc5, 0x0d, 0x1a,
    0x34, 0x68, 0xd0, 0x27, 0x4e, 0x9c, 0xbf, 0xf9, 0x75, 0xea, 0x53, 0xa6, 0xcb, 0x11, 0x22, 0x44,
    0x88, 0x97, 0xa9, 0xd5, 0x2d, 0x5a, 0xb4, 0xef, 0x59, 0xb2, 0xe3, 0x41, 0x82, 0x83, 0x81, 0x85,
    0x8d, 0x9d, 0xbd, 0xfd, 0x7d, 0xfa, 0x73, 0xe6, 0x4b, 0x96, 0xab, 0xd1, 0x25, 0x4a, 0x94, 0xaf,
    0xd9, 0x35, 0x6a, 0xd4, 0x2f, 0x5e, 0xbc, 0xff, 0x79, 0xf2, 0x63, 0xc6, 0x0b, 0x16, 0x2c, 0x58,
    0xb0, 0xe7, 0x49, 0x92, 0xa3, 0xc1, 0x05, 0x0a, 0x14, 0x28, 0x50, 0xa0, 0xc7, 0x09, 0x12, 0x24,
    0x48, 0x90, 0xa7, 0xc9, 0x15, 0x2a, 0x54, 0xa8, 0xd7, 0x29, 0x52, 0xa4, 0xcf, 0x19, 0x32, 0x64,
    0xc8, 0x17, 0x2e, 0x5c, 0xb8, 0xf7, 0x69, 0xd2, 0x23, 0x46, 0x8c, 0x9f, 0xb9, 0xf5, 0x6d, 0xda,
    0x33, 0x66, 0xcc, 0x1f, 0x3e, 0x7c, 0xf8, 0x77, 0xee, 0x5b, 0xb6, 0xeb, 0x51, 0xa2, 0xc3, 0x00,
];

const RS_REV: [u8; 256] = [
    0xff, 0x00, 0x01, 0x63, 0x02, 0xc6, 0x64, 0x6a, 0x03, 0xcd, 0xc7, 0xbc, 0x65, 0x7e, 0x6b, 0x2a,
    0x04, 0x8d, 0xce, 0x4e, 0xc8, 0xd4, 0xbd, 0xe1, 0x66, 0xdd, 0x7f, 0x31, 0x6c, 0x20, 0x2b, 0xf3,
    0x05, 0x57, 0x8e, 0xe8, 0xcf, 0xac, 0x4f, 0x83, 0xc9, 0xd9, 0xd5, 0x41, 0xbe, 0x94, 0xe2, 0xb4,
    0x67, 0x27, 0xde, 0xf0, 0x80, 0xb1, 0x32, 0x35, 0x6d, 0x45, 0x21, 0x12, 0x2c, 0x0d, 0xf4, 0x38,
    0x06, 0x9b, 0x58, 0x1a, 0x8f, 0x79, 0xe9, 0x70, 0xd0, 0xc2, 0xad, 0xa8, 0x50, 0x75, 0x84, 0x48,
    0xca, 0xfc, 0xda, 0x8a, 0xd6, 0x54, 0x42, 0x24, 0xbf, 0x98, 0x95, 0xf9, 0xe3, 0x5e, 0xb5, 0x15,
    0x68, 0x61, 0x28, 0xba, 0xdf, 0x4c, 0xf1, 0x2f, 0x81, 0xe6, 0xb2, 0x3f, 0x33, 0xee, 0x36, 0x10,
    0x6e, 0x18, 0x46, 0xa6, 0x22, 0x88, 0x13, 0xf7, 0x2d, 0xb8, 0x0e, 0x3d, 0xf5, 0xa4, 0x39, 0x3b,
    0x07, 0x9e, 0x9c, 0x9d, 0x59, 0x9f, 0x1b, 0x08, 0x90, 0x09, 0x7a, 0x1c, 0xea, 0xa0, 0x71, 0x5a,
    0xd1, 0x1d, 0xc3, 0x7b, 0xae, 0x0a, 0xa9, 0x91, 0x51, 0x5b, 0x76, 0x72, 0x85, 0xa1, 0x49, 0xeb,
    0xcb, 0x7c, 0xfd, 0xc4, 0xdb, 0x1e, 0x8b, 0xd2, 0xd7, 0x92, 0x55, 0xaa, 0x43, 0x0b, 0x25, 0xaf,
    0xc0, 0x73, 0x99, 0x77, 0x96, 0x5c, 0xfa, 0x52, 0xe4, 0xec, 0x5f, 0x4a, 0xb6, 0xa2, 0x16, 0x86,
    0x69, 0xc5, 0x62, 0xfe, 0x29, 0x7d, 0xbb, 0xcc, 0xe0, 0xd3, 0x4d, 0x8c, 0xf2, 0x1f, 0x30, 0xdc,
    0x82, 0xab, 0xe7, 0x56, 0xb3, 0x93, 0x40, 0xd8, 0x34, 0xb0, 0xef, 0x26, 0x37, 0x0c, 0x11, 0x44,
    0x6f, 0x78, 0x19, 0x9a, 0x47, 0x74, 0xa7, 0xc1, 0x23, 0x53, 0x89, 0xfb, 0x14, 0x5d, 0xf8, 0x97,
    0x2e, 0x4b, 0xb9, 0x60, 0x0f, 0xed, 0x3e, 0xe5, 0xf6, 0x87, 0xa5, 0x17, 0x3a, 0xa3, 0x3c, 0xb7,
];

const RS_GG: [u8; 16] = [
    0x00, 0x4b, 0xeb, 0xd5, 0xef, 0x4c, 0x71, 0x00, 0xf4, 0x00, 0x71, 0x4c, 0xef, 0xd5, 0xeb, 0x4b,
];

/// `struct GBACartEReader`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ereader {
    /// The 44-halfword data window.
    pub data: [u16; 44],
    /// The 92-byte serial register file.
    pub serial: [u8; 92],
    /// `registerUnk`.
    pub register_unk: u16,
    /// `registerReset`.
    pub register_reset: u16,
    /// `registerControl0`.
    pub register_control0: u8,
    /// `registerControl1`.
    pub register_control1: u8,
    /// `registerLed`.
    pub register_led: u16,

    /// `state` (`EREADER_SERIAL_*`).
    pub state: u8,
    /// `command` (`EREADER_COMMAND_*`, or the last byte written while idle).
    pub command: u8,
    /// `activeRegister`.
    pub active_register: u8,
    /// `byte`: the serial shift register.
    pub byte: u8,

    /// `scanX`.
    pub scan_x: i32,
    /// `scanY`.
    pub scan_y: i32,
    /// `dots`: the decoded dot-code image, present once a card is scanned.
    pub dots: Option<Box<[u8]>>,

    cards: [Option<Vec<u8>>; EREADER_CARDS_MAX],
    pending_irqs: Vec<(u8, u32)>,
}

impl Default for Ereader {
    fn default() -> Self {
        Self {
            data: [0; 44],
            serial: [0; 92],
            register_unk: 0,
            register_reset: 0,
            register_control0: 0,
            register_control1: 0,
            register_led: 0,
            state: 0,
            command: 0,
            active_register: 0,
            byte: 0,
            scan_x: 0,
            scan_y: 0,
            dots: None,
            cards: [const { None }; EREADER_CARDS_MAX],
            pending_irqs: Vec::new(),
        }
    }
}

impl Ereader {
    /// `GBAMemoryInit`'s e-Reader half: no dot buffer and no queued cards.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `GBACartEReaderInit`.
    ///
    /// Sets `HW_EREADER` in the cartridge device word, resets the registers and, when the save
    /// medium still has the erased `0xFF` marker at `0xD000`/`0xE000`, installs the calibration
    /// template in that 4 KiB page.
    pub fn init(&mut self, save: &mut [u8], devices: &mut u32) {
        *devices |= HW_EREADER;
        self.reset();
        for base in [0xD000, 0xE000] {
            if save.get(base).copied() == Some(0xFF) {
                let end = (base + 0x1000).min(save.len());
                save[base..end].fill(0);
                let copy = CALIBRATION_TEMPLATE.len().min(end - base);
                save[base..base + copy].copy_from_slice(&CALIBRATION_TEMPLATE[..copy]);
            }
        }
    }

    /// `GBACartEReaderDeinit`: drops the dot buffer and queued cards.
    pub fn deinit(&mut self) {
        self.dots = None;
        self.cards = [const { None }; EREADER_CARDS_MAX];
    }

    /// `_eReaderReset`.
    pub fn reset(&mut self) {
        self.data.fill(0);
        self.register_unk = 0;
        self.register_reset = 4;
        self.register_control0 = 0;
        self.register_control1 = 0x80;
        self.register_led = 0;
        self.state = 0;
        self.active_register = 0;
    }

    /// `GBACartEReaderWrite`.
    pub fn write(&mut self, address: u32, value: u16) {
        let address = address & 0x700FF;
        match address >> 17 {
            0 => self.register_unk = value & 0xF,
            1 => {
                self.register_reset = (value & 0x8A) | 4;
                if value & 2 != 0 {
                    self.reset();
                }
            }
            _ => {}
        }
    }

    /// `GBACartEReaderWriteFlash`.
    pub fn write_flash(&mut self, address: u32, value: u8) {
        match address & 0xFFFF {
            0xFFB0 => self.write_control0(value),
            0xFFB1 => self.write_control1(value),
            0xFFB2 => {
                self.register_led &= 0xFF00;
                self.register_led |= u16::from(value);
            }
            0xFFB3 => {
                self.register_led &= 0x00FF;
                self.register_led |= u16::from(value) << 8;
            }
            _ => {}
        }
    }

    /// `GBACartEReaderRead`.
    #[must_use]
    pub fn read(&self, address: u32) -> u16 {
        let address = address & 0x700FF;
        match address >> 17 {
            0 => self.register_unk,
            1 => self.register_reset,
            2 => {
                if address > 0x40088 {
                    return 0;
                }
                let offset = (address & 0xFE) as usize;
                u16::from_le_bytes([self.read_data_byte(offset), self.read_data_byte(offset + 1)])
            }
            _ => 0,
        }
    }

    /// `GBACartEReaderReadFlash`.
    #[must_use]
    pub fn read_flash(&self, address: u32) -> u8 {
        match address & 0xFFFF {
            0xFFB0 => self.register_control0,
            0xFFB1 => self.register_control1,
            _ => 0,
        }
    }

    /// The C `LOAD_16(..., ereader->data)` reads from the `data` pointer; for the one address
    /// past the array (`0x40088`) it lands in the adjacent `serial` member.
    fn read_data_byte(&self, offset: usize) -> u8 {
        let data_bytes = self.data.len() * 2;
        if offset < data_bytes {
            self.data[offset / 2].to_le_bytes()[offset % 2]
        } else if offset - data_bytes < self.serial.len() {
            self.serial[offset - data_bytes]
        } else {
            0
        }
    }

    /// `_eReaderWriteControl0`.
    fn write_control0(&mut self, value: u8) {
        let mut control = value & 0x7F;
        let old_control = self.register_control0;
        if self.state == SERIAL_INACTIVE {
            if control0_is_clock(old_control)
                && control0_is_data(old_control)
                && !control0_is_data(control)
            {
                self.state = SERIAL_STARTING;
            }
        } else if control0_is_clock(old_control)
            && !control0_is_data(old_control)
            && control0_is_data(control)
        {
            self.state = SERIAL_INACTIVE;
        } else if self.state == SERIAL_STARTING {
            if control0_is_clock(old_control)
                && !control0_is_data(old_control)
                && !control0_is_clock(control)
            {
                self.state = SERIAL_BIT_0;
                self.command = COMMAND_IDLE;
            }
        } else if control0_is_clock(old_control) && !control0_is_clock(control) {
            if control0_is_direction(control) {
                let shift = 7 - (self.state - SERIAL_BIT_0);
                self.byte |= control0_get_data(control) << shift;
                self.state += 1;
                if self.state == SERIAL_END_BIT {
                    self.finish_serial_byte();
                }
            } else if self.command == COMMAND_READ_DATA {
                let active = self.active_register & 0x7F;
                let bit = if active < 0x5A {
                    self.serial[usize::from(active)] >> (7 - (self.state - SERIAL_BIT_0))
                } else {
                    0
                };
                control = control0_set_data(control, bit & 1);
                self.state += 1;
                if self.state == SERIAL_END_BIT {
                    self.active_register = self.active_register.wrapping_add(1);
                }
            }
        } else if !control0_is_direction(control) {
            control = control0_clear_data(control);
        }
        self.register_control0 = control;
        if !control0_is_scan(old_control) && control0_is_scan(control) {
            if self.scan_x > 0 {
                self.scan_card();
            }
            self.scan_x = 0;
            self.scan_y = 0;
        } else if control0_is_led_enable(control)
            && control0_is_scan(control)
            && !control1_is_scanline(self.register_control1)
        {
            self.read_data();
        }
    }

    fn finish_serial_byte(&mut self) {
        match self.command {
            COMMAND_IDLE => self.command = self.byte,
            COMMAND_SET_INDEX => {
                self.active_register = self.byte;
                self.command = COMMAND_WRITE_DATA;
            }
            COMMAND_WRITE_DATA => {
                let active = self.active_register & 0x7F;
                match active {
                    0 | 0x57..=0x5A => {}
                    _ => {
                        if active <= 0x5A {
                            self.serial[usize::from(active)] = self.byte;
                        }
                    }
                }
                self.active_register = self.active_register.wrapping_add(1);
            }
            _ => {}
        }
        self.state = SERIAL_BIT_0;
        self.byte = 0;
    }

    /// `_eReaderWriteControl1`.
    fn write_control1(&mut self, value: u8) {
        let control = (value & 0x32) | 0x80;
        self.register_control1 = control;
        if control0_is_scan(self.register_control0) && !control1_is_scanline(control) {
            self.scan_y += 1;
            let rows = i32::from(self.serial[0x15]) | (i32::from(self.serial[0x14]) << 8);
            if self.scan_y == rows {
                self.scan_y = 0;
                if self.scan_x < 4050 {
                    self.scan_x += 210;
                }
            }
            self.read_data();
        }
    }

    /// `_eReaderReadData`: latch 40 bytes of the current dot-code column into the data window.
    fn read_data(&mut self) {
        let mut block = [0u16; EREADER_BLOCK_SIZE / 2];
        if self.dots.is_none() {
            self.scan_card();
        }
        let y = self.scan_y - 10;
        if (0..120).contains(&y)
            && let Some(dots) = self.dots.as_deref()
        {
            let origin = EREADER_DOTCODE_STRIDE * (y / 3) as usize + 16;
            for (i, word) in block.iter_mut().enumerate() {
                let x = self.scan_x + i as i32 * 16;
                let mut value = 0u16;
                for k in 0..16 {
                    let index = origin as isize + ((x + k) / 3) as isize;
                    let dot = if index >= 0 {
                        dots.get(index as usize).copied().unwrap_or(0)
                    } else {
                        0
                    };
                    let shift = if k < 8 { 8 + k } else { k - 8 };
                    value |= u16::from(dot & 1) << shift;
                }
                *word = value;
            }
        }
        block.reverse();
        self.data[..block.len()].copy_from_slice(&block);
        self.register_control1 = control1_fill_scanline(self.register_control1);
        if control0_is_led_enable(self.register_control0) {
            let led = self.register_led.wrapping_mul(2).min(0x4000);
            self.pending_irqs
                .push((GBA_IRQ_GAMEPAK, (-i32::from(led)) as u32));
        }
    }

    /// `_eReaderScanCard`: consume the first queued card, if any.
    fn scan_card(&mut self) {
        if let Some(dots) = self.dots.as_deref_mut() {
            dots.fill(0);
        }
        let card = self.cards.iter_mut().find_map(Option::take);
        if let Some(card) = card {
            self.scan(&card);
        }
    }

    /// `GBACartEReaderQueueCard`: hand a raw card image to the next scan.
    ///
    /// Returns `false` when the C implementation's 16-entry queue is full and the card is
    /// dropped.
    pub fn queue_card(&mut self, data: &[u8]) -> bool {
        let Some(slot) = self.cards.iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(data.to_vec());
        true
    }

    /// `GBACartEReaderScan`: decode a raw card image into the dot-code buffer.
    pub fn scan(&mut self, data: &[u8]) {
        if self.dots.is_none() {
            self.dots = Some(vec![0; EREADER_DOTCODE_SIZE].into_boxed_slice());
        }
        self.scan_x = -24;
        let dots = self
            .dots
            .as_deref_mut()
            .expect("dot buffer was just allocated");
        dots.fill(0);

        let mut block_rs = [[0u8; 0x10]; 44];
        let mut block0 = [0u8; 0x30];
        let mut parsed = false;
        let mut bitmap = false;
        let mut reduced_header = false;
        let (blocks, base) = match data.len() {
            2076 => {
                block0[..0x10].copy_from_slice(&DUMMY_HEADER_STRIP[1]);
                reduced_header = true;
                parsed = true;
                (28, 25)
            }
            2112 => {
                parsed = true;
                (28, 25)
            }
            2912 => (28, 25),
            1308 => {
                block0[..0x10].copy_from_slice(&DUMMY_HEADER_STRIP[0]);
                reduced_header = true;
                parsed = true;
                (18, 1)
            }
            1344 => {
                parsed = true;
                (18, 1)
            }
            1872 => (18, 1),
            5456 => {
                bitmap = true;
                (124, 0)
            }
            3520 => {
                bitmap = true;
                (80, 0)
            }
            _ => return,
        };

        if bitmap {
            for i in 0..40 {
                let line = (i + 2) * blocks;
                let origin = EREADER_DOTCODE_STRIDE * i + 200;
                for x in 0..blocks {
                    let mut byte = data[line + x];
                    if x == 123 {
                        byte &= 0xE0;
                    }
                    for bit in 0..8 {
                        dots[origin + x * 8 + bit] = (byte >> (7 - bit)) & 1;
                    }
                }
            }
            return;
        }

        for i in 0..=blocks {
            let origin = 35 * i + 200;
            anchor(&mut dots[origin..]);
            anchor(&mut dots[origin + EREADER_DOTCODE_STRIDE * 35..]);
            address(&mut dots[origin..], base + i);
        }

        if parsed {
            if reduced_header {
                block0[0x10..0x10 + DUMMY_HEADER_FIXED.len()].copy_from_slice(&DUMMY_HEADER_FIXED);
                block0[0x0D] = data[0];
                block0[0x0C] = data[1];
                block0[0x10] = data[2];
                block0[0x11] = data[3];
                block0[0x26] = data[4];
                block0[0x27] = data[5];
                block0[0x28] = data[6];
                block0[0x29] = data[7];
                block0[0x2A] = data[8];
                block0[0x2B] = data[9];
                block0[0x2C] = data[10];
                block0[0x2D] = data[11];
                for byte in &data[..12] {
                    block0[0x2E] ^= byte;
                }
                let mut data_checksum = 0u32;
                for i in 1..(data.len() + 36) / 48 {
                    let block = &data[i * 48 - 36..i * 48 - 36 + 48];
                    reed_solomon(block, &mut block_rs[i]);
                    let mut fragment_checksum = 0u32;
                    for j in (0..0x30).step_by(2) {
                        fragment_checksum ^= u32::from(block[j]);
                        fragment_checksum ^= u32::from(block[j + 1]);
                        let halfword = u16::from_be_bytes([block[j], block[j + 1]]);
                        data_checksum = data_checksum.wrapping_add(u32::from(halfword));
                    }
                    block0[0x2F] = block0[0x2F].wrapping_add(fragment_checksum as u8);
                }
                block0[0x13] = (!data_checksum >> 8) as u8;
                block0[0x14] = (!data_checksum) as u8;
                for i in 0..0x2F {
                    block0[0x2F] = block0[0x2F].wrapping_add(block0[i]);
                }
                block0[0x2F] = !block0[0x2F];
                reed_solomon(&block0, &mut block_rs[0]);
            } else {
                for i in 0..data.len() / 48 {
                    reed_solomon(&data[i * 48..i * 48 + 48], &mut block_rs[i]);
                }
            }
        }

        let mut block_id = 0usize;
        let mut byte_offset = 0usize;
        for i in 0..blocks {
            let origin = 35 * i + 200;
            alignment(&mut dots[origin + EREADER_DOTCODE_STRIDE * 2..]);
            alignment(&mut dots[origin + EREADER_DOTCODE_STRIDE * 37..]);

            let mut parsed_block_data = [0u8; 104];
            let block_data = if parsed {
                let header = &BLOCK_HEADER[usize::from(data.len() != 1344)];
                parsed_block_data[0] = header[(2 * i) % 0x18];
                parsed_block_data[1] = header[(2 * i) % 0x18 + 1];
                for byte in parsed_block_data.iter_mut().skip(2) {
                    if byte_offset >= 0x40 {
                        break;
                    }
                    if byte_offset >= 0x30 {
                        *byte = block_rs[block_id][byte_offset - 0x30];
                    } else if !reduced_header {
                        *byte = data[block_id * 0x30 + byte_offset];
                    } else if block_id > 0 {
                        *byte = data[block_id * 0x30 + byte_offset - 36];
                    } else {
                        *byte = block0[byte_offset];
                    }
                    block_id += 1;
                    if block_id * 0x30 >= data.len() {
                        block_id = 0;
                        byte_offset += 1;
                    }
                }
                &parsed_block_data[..]
            } else {
                &data[i * 104..i * 104 + 104]
            };

            let mut block = [0u8; 1040];
            for (b, byte) in block_data.iter().enumerate() {
                let high = NYBBLE_5BIT[usize::from(byte >> 4)];
                let low = NYBBLE_5BIT[usize::from(byte & 0xF)];
                block[b * 10..b * 10 + 5].copy_from_slice(&high);
                block[b * 10 + 5..b * 10 + 10].copy_from_slice(&low);
            }

            let mut b = 0;
            for y in 0..3 {
                let offset = origin + EREADER_DOTCODE_STRIDE * (4 + y) + 7;
                dots[offset..offset + 26].copy_from_slice(&block[b..b + 26]);
                b += 26;
            }
            for y in 0..26 {
                let offset = origin + EREADER_DOTCODE_STRIDE * (7 + y) + 3;
                dots[offset..offset + 34].copy_from_slice(&block[b..b + 34]);
                b += 34;
            }
            for y in 0..3 {
                let offset = origin + EREADER_DOTCODE_STRIDE * (33 + y) + 7;
                dots[offset..offset + 26].copy_from_slice(&block[b..b + 26]);
                b += 26;
            }
        }
    }

    /// Drains one pending `GBARaiseIRQ` call: `(irq, cyclesLate)`.
    pub fn pop_irq(&mut self) -> Option<(u8, u32)> {
        if self.pending_irqs.is_empty() {
            None
        } else {
            Some(self.pending_irqs.remove(0))
        }
    }

    /// The pending `GBARaiseIRQ` calls, in order.
    #[must_use]
    pub fn pending_irqs(&self) -> &[(u8, u32)] {
        &self.pending_irqs
    }

    /// Snapshots the emulator-visible state into [`STATE_SIZE`] bytes.
    ///
    /// The C original does not serialize `struct GBACartEReader` at all (`// TODO: Serialize
    /// these`); this layout exists for hosts that want to preserve the device. It covers the
    /// registers, data window, serial file, state machine and scan cursor. The dot buffer and
    /// queued cards are host scanner input and are not included.
    pub fn save_state(&self, out: &mut [u8]) -> bool {
        if out.len() < STATE_SIZE {
            return false;
        }
        out[0] = self.register_control0;
        out[1] = self.register_control1;
        out[2..4].copy_from_slice(&self.register_led.to_le_bytes());
        out[4..6].copy_from_slice(&self.register_unk.to_le_bytes());
        out[6..8].copy_from_slice(&self.register_reset.to_le_bytes());
        for (index, word) in self.data.iter().enumerate() {
            out[8 + index * 2..10 + index * 2].copy_from_slice(&word.to_le_bytes());
        }
        out[96..188].copy_from_slice(&self.serial);
        out[188] = self.state;
        out[189] = self.command;
        out[190] = self.active_register;
        out[191] = self.byte;
        out[192..196].copy_from_slice(&self.scan_x.to_le_bytes());
        out[196..200].copy_from_slice(&self.scan_y.to_le_bytes());
        true
    }

    /// Restores a snapshot written by [`Self::save_state`].
    pub fn load_state(&mut self, data: &[u8]) -> bool {
        if data.len() < STATE_SIZE {
            return false;
        }
        self.register_control0 = data[0];
        self.register_control1 = data[1];
        self.register_led = u16::from_le_bytes([data[2], data[3]]);
        self.register_unk = u16::from_le_bytes([data[4], data[5]]);
        self.register_reset = u16::from_le_bytes([data[6], data[7]]);
        for (index, word) in self.data.iter_mut().enumerate() {
            *word = u16::from_le_bytes([data[8 + index * 2], data[9 + index * 2]]);
        }
        self.serial.copy_from_slice(&data[96..188]);
        self.state = data[188];
        self.command = data[189];
        self.active_register = data[190];
        self.byte = data[191];
        self.scan_x = i32::from_le_bytes(data[192..196].try_into().expect("fixed size"));
        self.scan_y = i32::from_le_bytes(data[196..200].try_into().expect("fixed size"));
        true
    }
}

fn anchor(origin: &mut [u8]) {
    for (row, cols) in [
        (0usize, 1usize..=3usize),
        (1, 0..=4),
        (2, 0..=4),
        (3, 0..=4),
        (4, 1..=3),
    ] {
        for col in cols {
            origin[EREADER_DOTCODE_STRIDE * row + col] = 1;
        }
    }
}

fn alignment(origin: &mut [u8]) {
    for col in [8, 10, 12, 14, 16, 18, 21, 23, 25, 27, 29, 31] {
        origin[col] = 1;
    }
}

fn address(origin: &mut [u8], index: usize) {
    origin[EREADER_DOTCODE_STRIDE * 7 + 2] = 1;
    let addr = ADDRESS_CODES[index];
    for i in 0..16 {
        origin[EREADER_DOTCODE_STRIDE * (16 + i) + 2] = ((addr >> (15 - i)) & 1) as u8;
    }
}

pub(crate) fn reed_solomon(input: &[u8], output: &mut [u8; 0x10]) {
    let mut buffer = [0u8; 64];
    for (i, byte) in input[..48].iter().enumerate() {
        buffer[63 - i] = *byte;
    }
    for i in 0..48 {
        let z = RS_REV[usize::from(buffer[63 - i] ^ buffer[15])];
        for j in (0..=15).rev() {
            let mut x = if j != 0 { buffer[j - 1] } else { 0 };
            if z != 0xFF {
                let y = u16::from(RS_GG[j]);
                if y != 0xFF {
                    let y = y + u16::from(z);
                    let y = if y >= 0xFF { y - 0xFF } else { y };
                    x ^= RS_POW[usize::from(y)];
                }
            }
            buffer[j] = x;
        }
    }
    for i in 0..16 {
        output[15 - i] = !buffer[i];
    }
}
