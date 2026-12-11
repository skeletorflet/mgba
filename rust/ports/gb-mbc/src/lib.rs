#![forbid(unsafe_code)]
//! Rust port of mGBA's Game Boy memory bank controllers.
//!
//! This is a translation of `src/gb/mbc.c` plus the mapper translation units under
//! `src/gb/mbc/`. The C code reaches into `struct GB` for the cartridge ROM, cartridge RAM,
//! CPU, RTC source, rumble device, rotation sensor, camera and timing; here all of that is
//! expressed by the [`MbcHost`] trait. The controller itself ([`Mbc`]) owns only the register
//! state and the selected bank offsets, exactly like `struct GBMemory` does.
//!
//! Bank selection arithmetic, register decode order, RTC latching and the unsupported-mapper
//! fallbacks match the C implementation, including its truncation and wrapping behaviour.
//!
//! Save files are the host's business. The VFile plumbing in the C unit
//! (`GBMBCRTCRead`/`GBMBCRTCWrite` and `_GBMBCAppendSaveSuffix`) is represented by pure
//! buffer helpers ([`Mbc::rtc_save_read`], [`Mbc::rtc_save_write`], [`Mbc::huc3_save_read`],
//! [`Mbc::huc3_save_write`], [`Mbc::tama5_save_read`], [`Mbc::tama5_save_write`]); hosting the
//! bytes and appending the suffix belongs to the [`MbcHost`] implementation.
//!
//! [`Mbc::read`] and [`Mbc::write`] mirror the mapper-relevant branches of `GBLoad8`/`GBStore8`.
//! VRAM and work RAM are not part of the controller and are reported as `0xFF` by `read`.

use std::time::{SystemTime, UNIX_EPOCH};

mod huc3;
mod licensed;
mod pocket_cam;
mod tama5;
mod unlicensed;

pub use huc3::HuC3State;
pub use licensed::{M161State, Mbc1State, Mbc6State, Mbc7State, Mmm01State};
pub use pocket_cam::PocketCamState;
pub use tama5::Tama5State;
pub use unlicensed::{BbdState, NtNewState, NtOldState, PkjdState, SachenState, SintaxState};

/// The cartridge header logo CRC mGBA uses to find a second cartridge footer.
pub const GB_LOGO_HASH: u32 = 0x4619_5417;

pub const GB_SIZE_CART_BANK0: usize = 0x4000;
pub const GB_SIZE_CART_HALFBANK: usize = 0x2000;
pub const GB_SIZE_EXTERNAL_RAM: usize = 0x2000;
pub const GB_SIZE_EXTERNAL_RAM_HALFBANK: usize = 0x1000;
pub const GB_SIZE_MBC6_FLASH: usize = 0x100000;

const GB_BASE_CART_BANK1: u16 = 0x4000;
const GB_BASE_VRAM: u16 = 0x8000;

/// `enum GBMemoryBankControllerType` from `mgba/gb/interface.h`.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MbcType {
    AutoDetect = -1,
    None = 0,
    Mbc1 = 1,
    Mbc2 = 2,
    Mbc3 = 3,
    Mbc5 = 5,
    Mbc6 = 6,
    Mbc7 = 7,
    Mmm01 = 0x10,
    HuC1 = 0x11,
    HuC3 = 0x12,
    PocketCam = 0x13,
    Tama5 = 0x14,
    M161 = 0x15,
    Mbc3Rtc = 0x103,
    Mbc5Rumble = 0x105,
    UnlWisdomTree = 0x200,
    UnlPkjd = 0x203,
    UnlNtOld1 = 0x210,
    UnlNtOld2 = 0x211,
    UnlNtNew = 0x212,
    UnlBbd = 0x220,
    UnlHitek = 0x221,
    UnlLiCheng = 0x222,
    UnlGgb81 = 0x223,
    UnlSachenMmc1 = 0x230,
    UnlSachenMmc2 = 0x231,
    UnlSintax = 0x240,
}

impl MbcType {
    pub fn from_raw(raw: i32) -> Option<Self> {
        Some(match raw {
            -1 => MbcType::AutoDetect,
            0 => MbcType::None,
            1 => MbcType::Mbc1,
            2 => MbcType::Mbc2,
            3 => MbcType::Mbc3,
            5 => MbcType::Mbc5,
            6 => MbcType::Mbc6,
            7 => MbcType::Mbc7,
            0x10 => MbcType::Mmm01,
            0x11 => MbcType::HuC1,
            0x12 => MbcType::HuC3,
            0x13 => MbcType::PocketCam,
            0x14 => MbcType::Tama5,
            0x15 => MbcType::M161,
            0x103 => MbcType::Mbc3Rtc,
            0x105 => MbcType::Mbc5Rumble,
            0x200 => MbcType::UnlWisdomTree,
            0x203 => MbcType::UnlPkjd,
            0x210 => MbcType::UnlNtOld1,
            0x211 => MbcType::UnlNtOld2,
            0x212 => MbcType::UnlNtNew,
            0x220 => MbcType::UnlBbd,
            0x221 => MbcType::UnlHitek,
            0x222 => MbcType::UnlLiCheng,
            0x223 => MbcType::UnlGgb81,
            0x230 => MbcType::UnlSachenMmc1,
            0x231 => MbcType::UnlSachenMmc2,
            0x240 => MbcType::UnlSintax,
            _ => return None,
        })
    }
}

/// `struct GBXMetadata`, reduced to the fields the mapper code reads.
#[derive(Clone, Copy, Debug)]
pub struct GbxMetadata {
    pub mbc: MbcType,
    pub rom_size: u32,
    pub ram_size: u32,
    pub mapper_vars: [u8; 32],
}

impl Default for GbxMetadata {
    fn default() -> Self {
        // Zero-initialised `struct GBXMetadata`.
        Self {
            mbc: MbcType::None,
            rom_size: 0,
            ram_size: 0,
            mapper_vars: [0; 32],
        }
    }
}

/// `enum GBMBC7MachineState`.
pub const GBMBC7_STATE_IDLE: u8 = 0;
pub const GBMBC7_STATE_READ_COMMAND: u8 = 1;
pub const GBMBC7_STATE_DO: u8 = 2;
pub const GBMBC7_STATE_EEPROM_EWDS: u8 = 0x10;
pub const GBMBC7_STATE_EEPROM_WRAL: u8 = 0x11;
pub const GBMBC7_STATE_EEPROM_ERAL: u8 = 0x12;
pub const GBMBC7_STATE_EEPROM_EWEN: u8 = 0x13;
pub const GBMBC7_STATE_EEPROM_WRITE: u8 = 0x14;
pub const GBMBC7_STATE_EEPROM_READ: u8 = 0x18;
pub const GBMBC7_STATE_EEPROM_ERASE: u8 = 0x1C;

/// `enum GBTAMA5Register`.
pub const GBTAMA5_BANK_LO: usize = 0x0;
pub const GBTAMA5_BANK_HI: usize = 0x1;
pub const GBTAMA5_WRITE_LO: usize = 0x4;
pub const GBTAMA5_WRITE_HI: usize = 0x5;
pub const GBTAMA5_ADDR_HI: usize = 0x6;
pub const GBTAMA5_ADDR_LO: usize = 0x7;
pub const GBTAMA5_MAX: usize = 0x8;
pub const GBTAMA5_ACTIVE: u8 = 0xA;
pub const GBTAMA5_READ_LO: u8 = 0xC;
pub const GBTAMA5_READ_HI: u8 = 0xD;

/// `enum GBTAMA6RTCRegister`.
pub const GBTAMA6_RTC_PA0_SECOND_1: usize = 0x0;
pub const GBTAMA6_RTC_PA0_SECOND_10: usize = 0x1;
pub const GBTAMA6_RTC_PA0_MINUTE_1: usize = 0x2;
pub const GBTAMA6_RTC_PA0_MINUTE_10: usize = 0x3;
pub const GBTAMA6_RTC_PA0_HOUR_1: usize = 0x4;
pub const GBTAMA6_RTC_PA0_HOUR_10: usize = 0x5;
pub const GBTAMA6_RTC_PA0_WEEK: usize = 0x6;
pub const GBTAMA6_RTC_PA0_DAY_1: usize = 0x7;
pub const GBTAMA6_RTC_PA0_DAY_10: usize = 0x8;
pub const GBTAMA6_RTC_PA0_MONTH_1: usize = 0x9;
pub const GBTAMA6_RTC_PA0_MONTH_10: usize = 0xA;
pub const GBTAMA6_RTC_PA0_YEAR_1: usize = 0xB;
pub const GBTAMA6_RTC_PA0_YEAR_10: usize = 0xC;
pub const GBTAMA6_RTC_PA1_MINUTE_1: usize = 0x2;
pub const GBTAMA6_RTC_PA1_MINUTE_10: usize = 0x3;
pub const GBTAMA6_RTC_PA1_HOUR_1: usize = 0x4;
pub const GBTAMA6_RTC_PA1_HOUR_10: usize = 0x5;
pub const GBTAMA6_RTC_PA1_WEEK: usize = 0x6;
pub const GBTAMA6_RTC_PA1_DAY_1: usize = 0x7;
pub const GBTAMA6_RTC_PA1_DAY_10: usize = 0x8;
pub const GBTAMA6_RTC_PA1_24_HOUR: usize = 0xA;
pub const GBTAMA6_RTC_PA1_LEAP_YEAR: usize = 0xB;
pub const GBTAMA6_RTC_PAGE: usize = 0xD;
pub const GBTAMA6_RTC_TEST: usize = 0xE;
pub const GBTAMA6_RTC_RESET: usize = 0xF;
pub const GBTAMA6_RTC_MAX: usize = 0x10;

/// `enum GBTAMA6Command`.
pub const GBTAMA6_DISABLE_TIMER: u8 = 0x0;
pub const GBTAMA6_ENABLE_TIMER: u8 = 0x1;
pub const GBTAMA6_MINUTE_WRITE: u8 = 0x4;
pub const GBTAMA6_HOUR_WRITE: u8 = 0x5;
pub const GBTAMA6_MINUTE_READ: u8 = 0x6;
pub const GBTAMA6_HOUR_READ: u8 = 0x7;
pub const GBTAMA6_DISABLE_ALARM: u8 = 0x10;
pub const GBTAMA6_ENABLE_ALARM: u8 = 0x11;

/// `enum GBHuC3Register`.
pub const GBHUC3_RTC_MINUTES_LO: usize = 0x10;
pub const GBHUC3_RTC_MINUTES_MI: usize = 0x11;
pub const GBHUC3_RTC_MINUTES_HI: usize = 0x12;
pub const GBHUC3_RTC_DAYS_LO: usize = 0x13;
pub const GBHUC3_RTC_DAYS_MI: usize = 0x14;
pub const GBHUC3_RTC_DAYS_HI: usize = 0x15;
pub const GBHUC3_RTC_ENABLE: usize = 0x16;
pub const GBHUC3_SPEAKER_TONE: usize = 0x26;
pub const GBHUC3_SPEAKER_ENABLE: usize = 0x27;

/// `enum GBHuC3Mode`.
pub const GBHUC3_MODE_SRAM_RO: u8 = 0x0;
pub const GBHUC3_MODE_SRAM_RW: u8 = 0xA;
pub const GBHUC3_MODE_IN: u8 = 0xB;
pub const GBHUC3_MODE_OUT: u8 = 0xC;
pub const GBHUC3_MODE_COMMIT: u8 = 0xD;

/// `enum GBHuC3Command`.
pub const GBHUC3_CMD_LATCH: u8 = 0x0;
pub const GBHUC3_CMD_SET_RTC: u8 = 0x1;
pub const GBHUC3_CMD_RO: u8 = 0x2;
pub const GBHUC3_CMD_TONE: u8 = 0xE;

/// `enum GBSachenLockMode`.
pub const GB_SACHEN_LOCKED_DMG: i32 = 0;
pub const GB_SACHEN_LOCKED_CGB: i32 = 1;
pub const GB_SACHEN_UNLOCKED: i32 = 2;

/// A colour layout the Pocket Cam can consume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorFormat {
    Xbgr8,
    Xrgb8,
    Argb8,
    Abgr8,
    Bgrx8,
    Rgbx8,
    Rgba8,
    Bgra8,
    Bgr5,
    Rgb5,
    Argb5,
    Abgr5,
    Bgr565,
    Rgb565,
    Bgra5,
    Rgba5,
    L8,
}

/// An image handed to the Pocket Cam by the host, mirroring `mImageSource::requestImage`.
#[derive(Clone, Copy, Debug)]
pub struct CameraImage<'a> {
    pub data: &'a [u8],
    /// Pixel stride, in pixels.
    pub stride: usize,
    pub format: ColorFormat,
}

/// The machine around the mapper: ROM/RAM storage, RTC, rumble, timing and sensors.
///
/// Every method has a conservative default so a host only needs to override what it models.
pub trait MbcHost {
    fn rom(&self) -> &[u8];
    fn sram(&self) -> &[u8];
    fn sram_mut(&mut self) -> &mut [u8];
    fn sram_size(&self) -> usize;
    fn resize_sram(&mut self, size: usize);

    /// Forces the logical SRAM size before resizing, matching the unlicensed NT-old path that
    /// assigns `gb->sramSize` directly and then calls `GBResizeSram`.
    fn force_sram_size(&mut self, size: usize) {
        self.resize_sram(size);
    }

    /// Samples the RTC (if the source requests it) and returns Unix seconds.
    ///
    /// `None` means no RTC source is attached, in which case the port falls back to the
    /// wall clock exactly like the C code does with `time(0)`.
    fn rtc_unix_time(&mut self) -> Option<i64> {
        None
    }

    fn has_rumble(&self) -> bool {
        false
    }

    fn set_rumble(&mut self, _enable: bool, _since_last: u32) {}

    fn current_time(&self) -> i32 {
        0
    }

    fn cpu_pc(&self) -> u16 {
        0
    }

    fn set_active_region(&mut self) {}

    fn has_camera(&self) -> bool {
        false
    }

    fn start_camera_request(&mut self) {}

    fn request_camera_image(&mut self) -> Option<CameraImage<'_>> {
        None
    }

    fn rotation_tilt_x(&mut self) -> Option<i32> {
        None
    }

    fn rotation_tilt_y(&mut self) -> Option<i32> {
        None
    }

    fn has_rotation(&self) -> bool {
        false
    }

    fn sample_rotation(&mut self) {}

    fn alarm(&mut self) {}

    fn gbx_metadata(&self) -> GbxMetadata {
        GbxMetadata::default()
    }
}

/// The per-mapper register file, mirroring `union GBMBCState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MbcState {
    #[default]
    None,
    Mbc1(Mbc1State),
    Mbc6(Mbc6State),
    Mbc7(Mbc7State),
    Mmm01(Mmm01State),
    PocketCam(PocketCamState),
    Tama5(Tama5State),
    HuC3(HuC3State),
    M161(M161State),
    NtOld(NtOldState),
    NtNew(NtNewState),
    Pkjd(PkjdState),
    Bbd(BbdState),
    Sachen(SachenState),
    Sintax(SintaxState),
}

/// GB memory bank controller state and bank selection.
#[derive(Clone, Copy, Debug)]
pub struct Mbc {
    pub mbc_type: MbcType,
    pub state: MbcState,

    pub current_bank: i32,
    pub current_bank0: i32,
    pub current_bank1: i32,

    /// Byte offset of `romBank` into ROM (or SRAM for MBC6 flash chips); `None` is a null
    /// pointer in the C struct.
    pub rom_bank_offset: Option<usize>,
    pub rom_bank_in_sram: bool,
    /// Byte offset of `romBase`.
    pub rom_bank0_offset: Option<usize>,
    /// Byte offset of `romBank1` into ROM (or SRAM for MBC6 flash chips).
    pub rom_bank1_offset: Option<usize>,
    pub rom_bank1_in_sram: bool,

    pub sram_bank_offset: Option<usize>,
    pub sram_bank1_offset: Option<usize>,
    pub sram_current_bank: i32,
    pub current_sram_bank1: i32,

    pub sram_access: bool,
    pub direct_sram_access: bool,

    pub rtc_access: bool,
    pub active_rtc_reg: i32,
    pub rtc_latched: bool,
    pub rtc_regs: [u8; 5],
    pub rtc_last_latch: i64,

    pub last_rumble: i32,
    pub cart_bus: u8,
    pub cart_bus_pc: u16,
    pub cart_bus_decay: i32,

    pub mbc_read_bank0: bool,
    pub mbc_read_bank1: bool,
    pub mbc_read_high: bool,
    pub mbc_write_high: bool,
}

impl Default for Mbc {
    fn default() -> Self {
        Self::new()
    }
}

impl Mbc {
    pub fn new() -> Self {
        Self {
            mbc_type: MbcType::AutoDetect,
            state: MbcState::None,
            current_bank: 0,
            current_bank0: 0,
            current_bank1: 0,
            rom_bank_offset: None,
            rom_bank_in_sram: false,
            rom_bank0_offset: Some(0),
            rom_bank1_offset: None,
            rom_bank1_in_sram: false,
            sram_bank_offset: None,
            sram_bank1_offset: None,
            sram_current_bank: 0,
            current_sram_bank1: 0,
            sram_access: false,
            direct_sram_access: false,
            rtc_access: false,
            active_rtc_reg: 0,
            rtc_latched: false,
            rtc_regs: [0; 5],
            rtc_last_latch: 0,
            last_rumble: 0,
            cart_bus: 0,
            cart_bus_pc: 0,
            cart_bus_decay: 0,
            mbc_read_bank0: false,
            mbc_read_bank1: false,
            mbc_read_high: false,
            mbc_write_high: false,
        }
    }

    /// `GBMBCInit`: detects the mapper, sizes SRAM and installs the register handlers.
    pub fn init<H: MbcHost>(&mut self, host: &mut H) {
        let metadata = host.gbx_metadata();
        let mut sram_size = 0usize;
        let rom_len = host.rom().len();

        if rom_len != 0 {
            let cart_off = {
                let rom = host.rom();
                let mut off = 0x100;
                if rom.len() >= 0x8000 {
                    let footer = rom.len() - 0x7F00;
                    let logo_end = footer + 0x34;
                    if crc32(&rom[footer + 4..logo_end]) == GB_LOGO_HASH {
                        let cart_type = rom.get(footer + 0x47).copied().unwrap_or(0);
                        if (0x0B..=0x0D).contains(&cart_type) {
                            off = footer;
                        }
                    }
                }
                off
            };
            let cart_type = host.rom().get(cart_off + 0x47).copied().unwrap_or(0);
            let cart_ram_size = host.rom().get(cart_off + 0x49).copied().unwrap_or(0);

            if metadata.rom_size != 0 {
                sram_size = metadata.ram_size as usize;
                self.mbc_type = metadata.mbc;
            } else {
                sram_size = match cart_ram_size {
                    0 => 0,
                    3 => 0x8000,
                    4 => 0x2_0000,
                    5 => 0x1_0000,
                    _ => 0x2000,
                };
            }
            if self.mbc_type == MbcType::AutoDetect {
                self.mbc_type = detect_unlicensed(host.rom());
            }
            if self.mbc_type == MbcType::AutoDetect {
                self.mbc_type = match cart_type {
                    0 | 8 | 9 => MbcType::None,
                    1..=3 => MbcType::Mbc1,
                    5 | 6 => MbcType::Mbc2,
                    0x0B..=0x0D => MbcType::Mmm01,
                    0x0F | 0x10 => MbcType::Mbc3Rtc,
                    0x11..=0x13 => MbcType::Mbc3,
                    0x1C..=0x1E => MbcType::Mbc5Rumble,
                    0x20 => MbcType::Mbc6,
                    0x22 => MbcType::Mbc7,
                    0xFC => MbcType::PocketCam,
                    0xFD => MbcType::Tama5,
                    0xFE => MbcType::HuC3,
                    0xFF => MbcType::HuC1,
                    // Default falls through to MBC5 in the C switch.
                    _ => MbcType::Mbc5,
                };
            }
        } else {
            self.mbc_type = MbcType::None;
        }

        self.cart_bus_decay = 4;
        self.mbc_read_bank0 = false;
        self.mbc_read_bank1 = false;
        self.mbc_read_high = false;
        self.mbc_write_high = false;
        self.direct_sram_access = true;
        match self.mbc_type {
            MbcType::Mbc1 => {
                let stride = if metadata.mapper_vars[0] != 0 {
                    metadata.mapper_vars[0] as i32
                } else if host.rom().len() >= GB_SIZE_CART_BANK0 * 0x31 && is_multicart(host.rom())
                {
                    4
                } else {
                    5
                };
                self.ensure_mbc1().multicart_stride = stride;
            }
            MbcType::Mbc2 => {
                self.direct_sram_access = false;
                sram_size = 0x100;
            }
            MbcType::Mbc6 => {
                self.direct_sram_access = false;
                if sram_size == 0 {
                    sram_size = GB_SIZE_EXTERNAL_RAM;
                }
                sram_size += GB_SIZE_MBC6_FLASH;
            }
            MbcType::Mbc7 => {
                sram_size = 0x100;
            }
            MbcType::PocketCam => {
                if sram_size == 0 {
                    sram_size = GB_SIZE_EXTERNAL_RAM;
                }
                if host.has_camera() {
                    host.start_camera_request();
                }
            }
            MbcType::Tama5 => {
                let state = self.ensure_tama5();
                state.rtc_alarm_page[GBTAMA6_RTC_PAGE] = 1;
                state.rtc_free_page0[GBTAMA6_RTC_PAGE] = 2;
                state.rtc_free_page1[GBTAMA6_RTC_PAGE] = 3;
                sram_size = 0x20;
            }
            MbcType::Mbc3Rtc => {
                self.rtc_regs = [0; 5];
            }
            MbcType::UnlBbd => {
                self.mbc_read_bank1 = true;
            }
            MbcType::UnlHitek => {
                let state = self.ensure_bbd();
                state.data_swap_mode = 7;
                state.bank_swap_mode = 7;
                self.mbc_read_bank1 = true;
            }
            MbcType::UnlGgb81 => {
                self.mbc_read_bank1 = true;
            }
            MbcType::UnlSachenMmc1 => {
                self.mbc_read_bank0 = true;
                self.mbc_read_bank1 = true;
            }
            MbcType::UnlSachenMmc2 => {
                self.mbc_read_bank0 = true;
                self.mbc_read_bank1 = true;
                self.mbc_read_high = true;
                self.mbc_write_high = true;
                if sram_size != 0 {
                    self.sram_access = true;
                }
            }
            MbcType::UnlSintax => {
                self.mbc_read_bank1 = true;
                if sram_size != 0 {
                    self.sram_access = true;
                }
            }
            _ => {}
        }
        // The per-type state is created lazily; make sure the active mapper has one.
        self.ensure_state_for_type();

        self.current_bank = 1;
        self.sram_current_bank = 0;
        self.sram_access = false;
        self.rtc_access = false;
        self.active_rtc_reg = 0;
        self.rtc_latched = false;
        self.rtc_last_latch = 0;
        let now = host.rtc_unix_time().unwrap_or_else(unix_now);
        self.rtc_last_latch = now;
        self.rtc_regs = [0; 5];

        host.resize_sram(sram_size);
    }

    /// `GBMBCReset`.
    pub fn reset<H: MbcHost>(&mut self, host: &mut H) {
        self.current_bank0 = 0;
        self.rom_bank_offset = Some(GB_SIZE_CART_BANK0);
        self.cart_bus = 0xFF;
        self.cart_bus_pc = 0;
        self.cart_bus_decay = 1;
        self.last_rumble = 0;

        self.state = MbcState::None;
        self.init(host);
        match self.mbc_type {
            MbcType::Mbc1 => {
                let state = self.ensure_mbc1();
                state.mode = 0;
                state.bank_lo = 1;
            }
            MbcType::Mbc6 => {
                self.switch_half_bank(host, 0, 2);
                self.switch_half_bank(host, 1, 3);
                self.switch_sram_half_bank(host, 0, 0);
                self.switch_sram_half_bank(host, 0, 1);
            }
            MbcType::Mmm01 => {
                let banks = host.rom().len() / GB_SIZE_CART_BANK0;
                self.switch_bank0(host, banks.wrapping_sub(2) as i32);
                self.switch_bank(host, banks.wrapping_sub(1) as i32);
            }
            MbcType::UnlSintax => {
                self.ensure_sintax().mode = 0xF;
            }
            _ => {}
        }
        self.sram_bank_offset = if host.sram().is_empty() {
            None
        } else {
            Some(0)
        };
    }

    /// `GBMBCSwitchBank`.
    pub fn switch_bank<H: MbcHost>(&mut self, host: &mut H, bank: i32) {
        let rom_size = host.rom().len();
        let mut bank = bank;
        let mut bank_start = bank.wrapping_mul(GB_SIZE_CART_BANK0 as i32) as usize;
        if bank_start.wrapping_add(GB_SIZE_CART_BANK0) > rom_size {
            if rom_size == 0 {
                return;
            }
            bank_start &= to_pow2(rom_size as u32) as usize - 1;
            if bank_start.wrapping_add(GB_SIZE_CART_BANK0) > rom_size {
                return;
            }
            bank = (bank_start / GB_SIZE_CART_BANK0) as i32;
        }
        self.rom_bank_offset = Some(bank_start);
        self.rom_bank_in_sram = false;
        self.current_bank = bank;
        if host.cpu_pc() < GB_BASE_VRAM {
            host.set_active_region();
        }
    }

    /// `GBMBCSwitchBank0`.
    pub fn switch_bank0<H: MbcHost>(&mut self, host: &mut H, bank: i32) {
        let rom_size = host.rom().len();
        let mut bank = bank;
        let mut bank_start = bank.wrapping_mul(GB_SIZE_CART_BANK0 as i32) as usize;
        if bank_start.wrapping_add(GB_SIZE_CART_BANK0) > rom_size {
            if rom_size == 0 {
                return;
            }
            bank_start &= to_pow2(rom_size as u32) as usize - 1;
            if bank_start.wrapping_add(GB_SIZE_CART_BANK0) > rom_size {
                return;
            }
            bank = (bank_start / GB_SIZE_CART_BANK0) as i32;
        }
        self.rom_bank0_offset = Some(bank_start);
        self.current_bank0 = bank;
        if host.cpu_pc() < GB_BASE_CART_BANK1 {
            host.set_active_region();
        }
    }

    /// `GBMBCSwitchHalfBank`.
    pub fn switch_half_bank<H: MbcHost>(&mut self, host: &mut H, half: u8, bank: i32) {
        let rom_size = host.rom().len();
        let mut bank = bank;
        let mut bank_start = bank.wrapping_mul(GB_SIZE_CART_HALFBANK as i32) as usize;
        let mut is_flash = false;
        if self.mbc_type == MbcType::Mbc6 {
            let state = self.ensure_mbc6();
            is_flash = if half != 0 {
                state.flash_bank1
            } else {
                state.flash_bank0
            };
        }
        if is_flash {
            if bank_start.wrapping_add(GB_SIZE_CART_HALFBANK) > GB_SIZE_MBC6_FLASH {
                bank_start &= GB_SIZE_MBC6_FLASH - 1;
                bank = (bank_start / GB_SIZE_CART_HALFBANK) as i32;
            }
            let flash_base =
                (host.sram_size() as u32).wrapping_sub(GB_SIZE_MBC6_FLASH as u32) as usize;
            bank_start = bank_start.wrapping_add(flash_base);
        } else {
            if bank_start.wrapping_add(GB_SIZE_CART_HALFBANK) > rom_size {
                if rom_size == 0 {
                    return;
                }
                bank_start &= to_pow2(rom_size as u32) as usize - 1;
                if bank_start.wrapping_add(GB_SIZE_CART_HALFBANK) > rom_size {
                    return;
                }
                bank = (bank_start / GB_SIZE_CART_HALFBANK) as i32;
                if bank == 0 {
                    bank += 1;
                }
            }
        }
        if half == 0 {
            self.rom_bank_offset = Some(bank_start);
            self.rom_bank_in_sram = is_flash;
            self.current_bank = bank;
        } else {
            self.rom_bank1_offset = Some(bank_start);
            self.rom_bank1_in_sram = is_flash;
            self.current_bank1 = bank;
        }
        if host.cpu_pc() < GB_BASE_VRAM {
            host.set_active_region();
        }
    }

    /// `GBMBCSwitchSramBank`.
    pub fn switch_sram_bank<H: MbcHost>(&mut self, host: &mut H, bank: i32) {
        let sram_size = host.sram_size();
        let mut bank = bank;
        let mut bank_start = bank.wrapping_mul(GB_SIZE_EXTERNAL_RAM as i32) as usize;
        if bank_start.wrapping_add(GB_SIZE_EXTERNAL_RAM) > sram_size {
            if sram_size == 0 {
                return;
            }
            if sram_size < GB_SIZE_EXTERNAL_RAM {
                bank = 0;
            } else {
                bank_start &= to_pow2(sram_size as u32) as usize - 1;
                if bank_start.wrapping_add(GB_SIZE_EXTERNAL_RAM) > sram_size {
                    bank = 0;
                } else {
                    bank = (bank_start / GB_SIZE_EXTERNAL_RAM) as i32;
                }
            }
        }
        self.sram_bank_offset = Some(bank_start);
        self.sram_current_bank = bank;
    }

    /// `GBMBCSwitchSramHalfBank`.
    pub fn switch_sram_half_bank<H: MbcHost>(&mut self, host: &mut H, half: u8, bank: i32) {
        let sram_size_raw = host.sram_size() as u32;
        let sram_size = sram_size_raw.wrapping_sub(GB_SIZE_MBC6_FLASH as u32) as i64;
        let mut bank = bank;
        let mut bank_start = bank.wrapping_mul(GB_SIZE_EXTERNAL_RAM_HALFBANK as i32) as i64;
        if bank_start.wrapping_add(GB_SIZE_EXTERNAL_RAM_HALFBANK as i64) > sram_size {
            if sram_size <= 0 {
                return;
            }
            if sram_size < GB_SIZE_EXTERNAL_RAM_HALFBANK as i64 {
                bank = 0;
            } else {
                bank_start &= to_pow2(sram_size_raw) as i64 - 1;
                if bank_start.wrapping_add(GB_SIZE_EXTERNAL_RAM_HALFBANK as i64)
                    > sram_size_raw as i64
                {
                    bank = 0;
                } else {
                    bank = (bank_start / GB_SIZE_EXTERNAL_RAM_HALFBANK as i64) as i32;
                }
            }
        }
        if half == 0 {
            self.sram_bank_offset = Some(bank_start as usize);
            self.sram_current_bank = bank;
        } else {
            self.sram_bank1_offset = Some(bank_start as usize);
            self.current_sram_bank1 = bank;
        }
    }

    /// Mirrors the mapper-relevant part of `GBLoad8`.
    pub fn read<H: MbcHost>(&mut self, host: &mut H, address: u16) -> u8 {
        let addr = address as usize;
        match address >> 12 {
            0x0..=0x3 => {
                if addr >= host.rom().len() {
                    0xFF
                } else if self.mbc_read_bank0 {
                    self.mbc_read(host, address)
                } else {
                    bank_at_opt(
                        host,
                        self.rom_bank0_offset,
                        false,
                        address as usize & 0x3FFF,
                    )
                }
            }
            0x4..=0x7 => {
                let upper_half = address >= 0x6000;
                let split = self.mbc_type == MbcType::Mbc6
                    || (self.mbc_type == MbcType::UnlNtNew
                        && matches!(self.state, MbcState::NtNew(s) if s.split_mode));
                if upper_half && split {
                    bank_at_opt(
                        host,
                        self.rom_bank1_offset,
                        self.rom_bank1_in_sram,
                        address as usize & 0x1FFF,
                    )
                } else if addr >= host.rom().len() {
                    0xFF
                } else if self.mbc_read_bank1 {
                    self.mbc_read(host, address)
                } else {
                    bank_at_opt(
                        host,
                        self.rom_bank_offset,
                        self.rom_bank_in_sram,
                        addr & 0x3FFF,
                    )
                }
            }
            0x8 | 0x9 => 0xFF,
            0xA | 0xB => {
                if self.rtc_access {
                    self.rtc_regs
                        .get(self.active_rtc_reg as usize)
                        .copied()
                        .unwrap_or(0)
                } else if self.has_mbc_read() {
                    self.mbc_read(host, address)
                } else if self.sram_access && !host.sram().is_empty() {
                    sram_bank_at(host, self.sram_bank_offset, addr & 0x1FFF)
                } else if self.mbc_type == MbcType::HuC3 {
                    0x01
                } else {
                    0xFF
                }
            }
            0xC..=0xE => {
                if self.mbc_read_high {
                    let _ = self.mbc_read(host, address);
                }
                0xFF
            }
            _ => 0xFF,
        }
    }

    /// Mirrors the mapper-relevant part of `GBStore8`.
    pub fn write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match address >> 12 {
            0x0..=0x7 => self.mbc_write(host, address, value),
            0x8 | 0x9 => {}
            0xA | 0xB => {
                if self.rtc_access {
                    if let Some(reg) = self.rtc_regs.get_mut(self.active_rtc_reg as usize) {
                        *reg = value;
                    }
                } else if self.sram_access && !host.sram().is_empty() && self.direct_sram_access {
                    sram_bank_set(
                        host,
                        self.sram_bank_offset,
                        (address as usize) & 0x1FFF,
                        value,
                    );
                } else {
                    self.mbc_write(host, address, value);
                }
            }
            0xC..=0xE if self.mbc_write_high => self.mbc_write(host, address, value),
            0xC..=0xE => {}
            _ => {}
        }
    }

    fn mbc_write<H: MbcHost>(&mut self, host: &mut H, address: u16, value: u8) {
        match self.mbc_type {
            MbcType::None => {}
            MbcType::Mbc1 => self.mbc1_write(host, address, value),
            MbcType::Mbc2 => self.mbc2_write(host, address, value),
            MbcType::Mbc3 | MbcType::Mbc3Rtc => self.mbc3_write(host, address, value),
            MbcType::Mbc5 | MbcType::Mbc5Rumble => self.mbc5_write(host, address, value),
            MbcType::Mbc6 => self.mbc6_write(host, address, value),
            MbcType::Mbc7 => self.mbc7_write(host, address, value),
            MbcType::Mmm01 => self.mmm01_write(host, address, value),
            MbcType::HuC1 => self.huc1_write(host, address, value),
            MbcType::HuC3 => self.huc3_write(host, address, value),
            MbcType::PocketCam => self.pocket_cam_write(host, address, value),
            MbcType::Tama5 => self.tama5_write(host, address, value),
            MbcType::M161 => self.m161_write(host, address, value),
            MbcType::UnlWisdomTree => self.wisdom_tree_write(host, address, value),
            MbcType::UnlPkjd => self.pkjd_write(host, address, value),
            MbcType::UnlNtOld1 => self.nt_old1_write(host, address, value),
            MbcType::UnlNtOld2 => self.nt_old2_write(host, address, value),
            MbcType::UnlNtNew => self.nt_new_write(host, address, value),
            MbcType::UnlBbd => self.bbd_write(host, address, value),
            MbcType::UnlHitek => self.hitek_write(host, address, value),
            MbcType::UnlLiCheng => self.li_cheng_write(host, address, value),
            MbcType::UnlGgb81 => self.ggb81_write(host, address, value),
            MbcType::UnlSachenMmc1 | MbcType::UnlSachenMmc2 => {
                self.sachen_write(host, address, value)
            }
            MbcType::UnlSintax => self.sintax_write(host, address, value),
            MbcType::AutoDetect => {}
        }
    }

    fn has_mbc_read(&self) -> bool {
        matches!(
            self.mbc_type,
            MbcType::Mbc2
                | MbcType::Mbc6
                | MbcType::Mbc7
                | MbcType::PocketCam
                | MbcType::Tama5
                | MbcType::HuC3
                | MbcType::UnlPkjd
                | MbcType::UnlBbd
                | MbcType::UnlHitek
                | MbcType::UnlGgb81
                | MbcType::UnlSachenMmc1
                | MbcType::UnlSachenMmc2
                | MbcType::UnlSintax
        )
    }

    fn mbc_read<H: MbcHost>(&mut self, host: &mut H, address: u16) -> u8 {
        match self.mbc_type {
            MbcType::Mbc2 => self.mbc2_read(host, address),
            MbcType::Mbc6 => self.mbc6_read(host, address),
            MbcType::Mbc7 => self.mbc7_read(host, address),
            MbcType::PocketCam => self.pocket_cam_read(host, address),
            MbcType::Tama5 => self.tama5_read(host, address),
            MbcType::HuC3 => self.huc3_read(host, address),
            MbcType::UnlPkjd => self.pkjd_read(host, address),
            MbcType::UnlBbd => self.bbd_read(host, address),
            MbcType::UnlHitek => self.hitek_read(host, address),
            MbcType::UnlGgb81 => self.ggb81_read(host, address),
            MbcType::UnlSachenMmc1 => self.sachen_mmc1_read(host, address),
            MbcType::UnlSachenMmc2 => self.sachen_mmc2_read(host, address),
            MbcType::UnlSintax => self.sintax_read(host, address),
            _ => 0xFF,
        }
    }

    /// Byte at `romBank + index`, using the same null/invalid fallback as a guarded read.
    pub fn bank_byte<H: MbcHost>(&self, host: &H, index: usize) -> u8 {
        bank_at_opt(host, self.rom_bank_offset, self.rom_bank_in_sram, index)
    }

    /// Byte at `romBank1 + index`.
    pub fn bank1_byte<H: MbcHost>(&self, host: &H, index: usize) -> u8 {
        bank_at_opt(host, self.rom_bank1_offset, self.rom_bank1_in_sram, index)
    }

    pub fn mbc1_state(&self) -> Option<&Mbc1State> {
        match &self.state {
            MbcState::Mbc1(s) => Some(s),
            _ => None,
        }
    }

    pub fn mbc6_state(&self) -> Option<&Mbc6State> {
        match &self.state {
            MbcState::Mbc6(s) => Some(s),
            _ => None,
        }
    }

    pub fn mbc7_state(&self) -> Option<&Mbc7State> {
        match &self.state {
            MbcState::Mbc7(s) => Some(s),
            _ => None,
        }
    }

    pub fn mmm01_state(&self) -> Option<&Mmm01State> {
        match &self.state {
            MbcState::Mmm01(s) => Some(s),
            _ => None,
        }
    }

    pub fn pocket_cam_state(&self) -> Option<&PocketCamState> {
        match &self.state {
            MbcState::PocketCam(s) => Some(s),
            _ => None,
        }
    }

    pub fn tama5_state(&self) -> Option<&Tama5State> {
        match &self.state {
            MbcState::Tama5(s) => Some(s),
            _ => None,
        }
    }

    pub fn huc3_state(&self) -> Option<&HuC3State> {
        match &self.state {
            MbcState::HuC3(s) => Some(s),
            _ => None,
        }
    }

    pub fn m161_state(&self) -> Option<&M161State> {
        match &self.state {
            MbcState::M161(s) => Some(s),
            _ => None,
        }
    }

    pub fn nt_old_state(&self) -> Option<&NtOldState> {
        match &self.state {
            MbcState::NtOld(s) => Some(s),
            _ => None,
        }
    }

    pub fn nt_new_state(&self) -> Option<&NtNewState> {
        match &self.state {
            MbcState::NtNew(s) => Some(s),
            _ => None,
        }
    }

    pub fn pkjd_state(&self) -> Option<&PkjdState> {
        match &self.state {
            MbcState::Pkjd(s) => Some(s),
            _ => None,
        }
    }

    pub fn bbd_state(&self) -> Option<&BbdState> {
        match &self.state {
            MbcState::Bbd(s) => Some(s),
            _ => None,
        }
    }

    pub fn sachen_state(&self) -> Option<&SachenState> {
        match &self.state {
            MbcState::Sachen(s) => Some(s),
            _ => None,
        }
    }

    pub fn sintax_state(&self) -> Option<&SintaxState> {
        match &self.state {
            MbcState::Sintax(s) => Some(s),
            _ => None,
        }
    }

    fn ensure_state_for_type(&mut self) {
        match self.mbc_type {
            MbcType::Mbc1 => {
                self.ensure_mbc1();
            }
            MbcType::Mbc6 => {
                self.ensure_mbc6();
            }
            MbcType::Mbc7 => {
                self.ensure_mbc7();
            }
            MbcType::Mmm01 => {
                self.ensure_mmm01();
            }
            MbcType::PocketCam => {
                self.ensure_pocket_cam();
            }
            MbcType::Tama5 => {
                self.ensure_tama5();
            }
            MbcType::HuC3 => {
                self.ensure_huc3();
            }
            MbcType::M161 => {
                self.ensure_m161();
            }
            MbcType::UnlNtOld1 | MbcType::UnlNtOld2 => {
                self.ensure_nt_old();
            }
            MbcType::UnlNtNew => {
                self.ensure_nt_new();
            }
            MbcType::UnlPkjd => {
                self.ensure_pkjd();
            }
            MbcType::UnlBbd | MbcType::UnlHitek | MbcType::UnlGgb81 => {
                self.ensure_bbd();
            }
            MbcType::UnlSachenMmc1 | MbcType::UnlSachenMmc2 => {
                self.ensure_sachen();
            }
            MbcType::UnlSintax => {
                self.ensure_sintax();
            }
            _ => {}
        }
    }

    fn ensure_mbc1(&mut self) -> &mut Mbc1State {
        if !matches!(self.state, MbcState::Mbc1(_)) {
            self.state = MbcState::Mbc1(Mbc1State::default());
        }
        match &mut self.state {
            MbcState::Mbc1(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_mbc6(&mut self) -> &mut Mbc6State {
        if !matches!(self.state, MbcState::Mbc6(_)) {
            self.state = MbcState::Mbc6(Mbc6State::default());
        }
        match &mut self.state {
            MbcState::Mbc6(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_mbc7(&mut self) -> &mut Mbc7State {
        if !matches!(self.state, MbcState::Mbc7(_)) {
            self.state = MbcState::Mbc7(Mbc7State::default());
        }
        match &mut self.state {
            MbcState::Mbc7(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_mmm01(&mut self) -> &mut Mmm01State {
        if !matches!(self.state, MbcState::Mmm01(_)) {
            self.state = MbcState::Mmm01(Mmm01State::default());
        }
        match &mut self.state {
            MbcState::Mmm01(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_pocket_cam(&mut self) -> &mut PocketCamState {
        if !matches!(self.state, MbcState::PocketCam(_)) {
            self.state = MbcState::PocketCam(PocketCamState::default());
        }
        match &mut self.state {
            MbcState::PocketCam(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_tama5(&mut self) -> &mut Tama5State {
        if !matches!(self.state, MbcState::Tama5(_)) {
            self.state = MbcState::Tama5(Tama5State::default());
        }
        match &mut self.state {
            MbcState::Tama5(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_huc3(&mut self) -> &mut HuC3State {
        if !matches!(self.state, MbcState::HuC3(_)) {
            self.state = MbcState::HuC3(HuC3State::default());
        }
        match &mut self.state {
            MbcState::HuC3(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_m161(&mut self) -> &mut M161State {
        if !matches!(self.state, MbcState::M161(_)) {
            self.state = MbcState::M161(M161State::default());
        }
        match &mut self.state {
            MbcState::M161(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_nt_old(&mut self) -> &mut NtOldState {
        if !matches!(self.state, MbcState::NtOld(_)) {
            self.state = MbcState::NtOld(NtOldState::default());
        }
        match &mut self.state {
            MbcState::NtOld(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_nt_new(&mut self) -> &mut NtNewState {
        if !matches!(self.state, MbcState::NtNew(_)) {
            self.state = MbcState::NtNew(NtNewState::default());
        }
        match &mut self.state {
            MbcState::NtNew(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_pkjd(&mut self) -> &mut PkjdState {
        if !matches!(self.state, MbcState::Pkjd(_)) {
            self.state = MbcState::Pkjd(PkjdState::default());
        }
        match &mut self.state {
            MbcState::Pkjd(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_bbd(&mut self) -> &mut BbdState {
        if !matches!(self.state, MbcState::Bbd(_)) {
            self.state = MbcState::Bbd(BbdState::default());
        }
        match &mut self.state {
            MbcState::Bbd(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_sachen(&mut self) -> &mut SachenState {
        if !matches!(self.state, MbcState::Sachen(_)) {
            self.state = MbcState::Sachen(SachenState::default());
        }
        match &mut self.state {
            MbcState::Sachen(s) => s,
            _ => unreachable!(),
        }
    }

    fn ensure_sintax(&mut self) -> &mut SintaxState {
        if !matches!(self.state, MbcState::Sintax(_)) {
            self.state = MbcState::Sintax(SintaxState::default());
        }
        match &mut self.state {
            MbcState::Sintax(s) => s,
            _ => unreachable!(),
        }
    }
}

/// `GBMBCFromGBX`.
pub fn mbc_from_gbx(fourcc: [u8; 4]) -> MbcType {
    const TABLE: [([u8; 4], MbcType); 34] = [
        (*b"ROM\x00", MbcType::None),
        (*b"MBC1", MbcType::Mbc1),
        (*b"MBC2", MbcType::Mbc2),
        (*b"MBC3", MbcType::Mbc3),
        (*b"MBC5", MbcType::Mbc5),
        (*b"MBC6", MbcType::Mbc6),
        (*b"MBC7", MbcType::Mbc7),
        (*b"MB1M", MbcType::Mbc1),
        (*b"MMM1", MbcType::Mmm01),
        (*b"CAMR", MbcType::PocketCam),
        (*b"HUC1", MbcType::HuC1),
        (*b"HUC3", MbcType::HuC3),
        (*b"TAM5", MbcType::Tama5),
        (*b"M161", MbcType::M161),
        (*b"BBD\x00", MbcType::UnlBbd),
        (*b"HITK", MbcType::UnlHitek),
        (*b"SNTX", MbcType::UnlSintax),
        (*b"NTO1", MbcType::UnlNtOld1),
        (*b"NTO2", MbcType::UnlNtOld2),
        (*b"NTN\x00", MbcType::UnlNtNew),
        (*b"LICH", MbcType::UnlLiCheng),
        (*b"LBMC", MbcType::AutoDetect),
        (*b"LIBA", MbcType::AutoDetect),
        (*b"PKJD", MbcType::UnlPkjd),
        (*b"WISD", MbcType::UnlWisdomTree),
        (*b"SAM1", MbcType::UnlSachenMmc1),
        (*b"SAM2", MbcType::UnlSachenMmc2),
        (*b"ROCK", MbcType::AutoDetect),
        (*b"NGHK", MbcType::AutoDetect),
        (*b"GB81", MbcType::UnlGgb81),
        (*b"TPP1", MbcType::AutoDetect),
        (*b"VF01", MbcType::AutoDetect),
        (*b"SKL8", MbcType::AutoDetect),
        (*b"\x00\x00\x00\x00", MbcType::AutoDetect),
    ];
    for (id, mbc) in TABLE {
        if id == fourcc {
            return mbc;
        }
    }
    MbcType::AutoDetect
}

pub(crate) fn to_pow2(bits: u32) -> u32 {
    if bits == 0 {
        return 0;
    }
    let lz = (bits - 1).leading_zeros();
    1u32 << (32 - lz)
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn gb_is_rom(chunk: &[u8]) -> bool {
    const KNOWN_HEADER: [u8; 4] = [0xCE, 0xED, 0x66, 0x66];
    const KNOWN_HEADER_SACHEN: [u8; 4] = [0x7C, 0xE7, 0xC0, 0x00];
    if chunk.len() < 0x200 {
        return false;
    }
    let header = &chunk[0x100..0x200];
    if header[4..8] == KNOWN_HEADER || header[4..8] == KNOWN_HEADER_SACHEN {
        return true;
    }
    if header[0x04] == KNOWN_HEADER[0]
        && header[0x44] == KNOWN_HEADER[1]
        && header[0x14] == KNOWN_HEADER[2]
        && header[0x54] == KNOWN_HEADER[3]
    {
        return true;
    }
    if header[0x04] == KNOWN_HEADER_SACHEN[0]
        && header[0x44] == KNOWN_HEADER_SACHEN[1]
        && header[0x14] == KNOWN_HEADER_SACHEN[2]
        && header[0x54] == KNOWN_HEADER_SACHEN[3]
    {
        return true;
    }
    let footer = &chunk[chunk.len() - 16..];
    let size = u32::from_be_bytes([footer[0], footer[1], footer[2], footer[3]]);
    let version = u32::from_be_bytes([footer[4], footer[5], footer[6], footer[7]]);
    footer[12..16] == *b"GBX!" && size == 0x40 && version == 1
}

fn is_multicart(rom: &[u8]) -> bool {
    let first = &rom[GB_SIZE_CART_BANK0 * 0x10..GB_SIZE_CART_BANK0 * 0x10 + 1024];
    if !gb_is_rom(first) {
        return false;
    }
    let second = &rom[GB_SIZE_CART_BANK0 * 0x20..GB_SIZE_CART_BANK0 * 0x20 + 1024];
    if !gb_is_rom(second) {
        let third = &rom[GB_SIZE_CART_BANK0 * 0x30..GB_SIZE_CART_BANK0 * 0x30 + 1024];
        return gb_is_rom(third);
    }
    true
}

fn is_wisdom_tree(rom: &[u8]) -> bool {
    if rom.len() < 0x14E {
        return false;
    }
    let mut i = 0x134;
    while i < 0x14C {
        if u32::from_le_bytes([rom[i], rom[i + 1], rom[i + 2], rom[i + 3]]) != 0 {
            return false;
        }
        i += 4;
    }
    let mut i = 0xF0;
    while i < 0x100 {
        if u32::from_le_bytes([rom[i], rom[i + 1], rom[i + 2], rom[i + 3]]) != 0 {
            return false;
        }
        i += 4;
    }
    if rom[0x14D] != 0xE7 {
        return false;
    }
    if rom.len() <= 11 {
        return false;
    }
    let mut i = 0x300;
    while i < rom.len() - 11 {
        if &rom[i..i + 6] == b"WISDOM" && &rom[i + 7..i + 11] == b"TREE" {
            return true;
        }
        i += 1;
    }
    false
}

fn detect_unlicensed(rom: &[u8]) -> MbcType {
    let cart_type = rom.get(0x147).copied().unwrap_or(0);
    if cart_type == 0 && is_wisdom_tree(rom) {
        return MbcType::UnlWisdomTree;
    }

    let secondary_logo = crc32(rom.get(0x184..0x1B4).unwrap_or(&[]));
    match secondary_logo {
        0x4FDA_B691 => return MbcType::UnlHitek,
        0xC7D8_C1DF | 0x6D1E_A662 => {
            // Garou
            if rom.get(0x7FFF).copied().unwrap_or(0) != 0x01 {
                return MbcType::UnlBbd;
            }
        }
        0x79F3_4594 | 0x7E8C_539B => return MbcType::UnlGgb81,
        0x20D0_92E2 | 0xD2B5_7657 => {
            if cart_type == 0x01 {
                return MbcType::UnlLiCheng;
            }
            let rom_size = rom.get(0x148).copied().unwrap_or(0) as u32;
            if 0x8000u32.wrapping_shl(rom_size) != rom.len() as u32 {
                return MbcType::UnlLiCheng;
            }
        }
        0x6C1D_CF2D | 0x99E3_449D if rom.get(0x7FFF).copied().unwrap_or(0) != 0x01 => {
            return MbcType::UnlSintax;
        }
        0x6C1D_CF2D | 0x99E3_449D => {}
        _ => {}
    }

    if rom.get(0x104).copied() == Some(0xCE)
        && rom.get(0x144).copied() == Some(0xED)
        && rom.get(0x114).copied() == Some(0x66)
    {
        return MbcType::UnlSachenMmc1;
    }
    if rom.get(0x184).copied() == Some(0xCE)
        && rom.get(0x1C4).copied() == Some(0xED)
        && rom.get(0x194).copied() == Some(0x66)
    {
        return MbcType::UnlSachenMmc2;
    }
    MbcType::AutoDetect
}

pub(crate) fn rom_at<H: MbcHost>(host: &H, offset: usize, index: usize) -> u8 {
    host.rom()
        .get(offset.wrapping_add(index))
        .copied()
        .unwrap_or(0xFF)
}

pub(crate) fn sram_at<H: MbcHost>(host: &H, offset: usize, index: usize) -> u8 {
    host.sram()
        .get(offset.wrapping_add(index))
        .copied()
        .unwrap_or(0xFF)
}

pub(crate) fn sram_set<H: MbcHost>(host: &mut H, offset: usize, index: usize, value: u8) {
    if let Some(byte) = host.sram_mut().get_mut(offset.wrapping_add(index)) {
        *byte = value;
    }
}

pub(crate) fn bank_at<H: MbcHost>(host: &H, offset: usize, in_sram: bool, index: usize) -> u8 {
    if in_sram {
        sram_at(host, offset, index)
    } else {
        rom_at(host, offset, index)
    }
}

pub(crate) fn bank_at_opt<H: MbcHost>(
    host: &H,
    offset: Option<usize>,
    in_sram: bool,
    index: usize,
) -> u8 {
    match offset {
        Some(offset) => bank_at(host, offset, in_sram, index),
        None => 0xFF,
    }
}

pub(crate) fn sram_bank_at<H: MbcHost>(host: &H, offset: Option<usize>, index: usize) -> u8 {
    match offset {
        Some(offset) => sram_at(host, offset, index),
        None => 0xFF,
    }
}

pub(crate) fn sram_bank_set<H: MbcHost>(
    host: &mut H,
    offset: Option<usize>,
    index: usize,
    value: u8,
) {
    if let Some(offset) = offset {
        sram_set(host, offset, index, value);
    }
}
