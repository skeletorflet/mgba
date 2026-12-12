#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA cartridge hardware: `src/gba/cart/gpio.c`, `matrix.c`,
//! `unlicensed.c` and `vfame.c`.
//!
//! The crate owns three independent units, mirroring the three fields the C core keeps in
//! `struct GBAMemory`:
//!
//! * [`Hardware`] is `struct GBACartridgeHardware`: the four-bit GPIO pin protocol, the RTC
//!   command state machine, and the gyroscope, rumble, light-sensor and tilt devices.
//! * [`Matrix`] is `struct GBAMatrix`: the mapping command registers and the 16-entry page map
//!   that copies cartridge pages into the ROM window.
//! * [`UnlCart`] is `struct GBAUnlCart`: Vast Fame SRAM/ROM mode reordering and the bootleg
//!   multicart bank switch.
//!
//! Everything the C code reaches through `gba->p` (the host clock, the sensor sources, the
//! scheduler time and the rumble sink) is behind [`Host`]. The GPIO register window is not
//! stored: the caller passes the three halfwords the C `gpioBase` points at
//! ([`Hardware::gpio_write`]), because in the emulator those live inside the cartridge ROM.
//!
//! The serialized layout matches `struct GBASerializedState`: [`Hardware::serialize`] fills the
//! `hw` block (`0x38` bytes, including the legacy GB Player SIO fields), [`Matrix::serialize`]
//! and [`UnlCart::serialize`] fill the `matrix` block and the `matrix2`/`multicart`/`vfame`
//! union. Logging and the e-Reader are not part of the port; the e-Reader stays in C.

use core::fmt;

/// `GBA_LUX_LEVELS`: the ten luminance thresholds the Boktai games compare against.
pub const GBA_LUX_LEVELS: [i32; 10] = [5, 11, 18, 27, 42, 62, 84, 109, 139, 183];

/// `GPIO_REG_DATA`.
pub const GPIO_REG_DATA: u32 = 0xC4;
/// `GPIO_REG_DIRECTION`.
pub const GPIO_REG_DIRECTION: u32 = 0xC6;
/// `GPIO_REG_CONTROL`.
pub const GPIO_REG_CONTROL: u32 = 0xC8;

/// `HW_RTC`: real-time clock.
pub const HW_RTC: u32 = 1;
/// `HW_RUMBLE`.
pub const HW_RUMBLE: u32 = 2;
/// `HW_LIGHT_SENSOR`.
pub const HW_LIGHT_SENSOR: u32 = 4;
/// `HW_GYRO`.
pub const HW_GYRO: u32 = 8;
/// `HW_TILT`.
pub const HW_TILT: u32 = 16;
/// `HW_GB_PLAYER`.
pub const HW_GB_PLAYER: u32 = 32;
/// `HW_GB_PLAYER_DETECTION`.
pub const HW_GB_PLAYER_DETECTION: u32 = 64;
/// `HW_EREADER`.
pub const HW_EREADER: u32 = 128;
/// `HW_GPIO`: every device behind the four GPIO pins.
pub const HW_GPIO: u32 = HW_RTC | HW_RUMBLE | HW_LIGHT_SENSOR | HW_GYRO | HW_TILT;
/// `HW_NO_OVERRIDE`: the hardware override sentinel kept in `hw.devices`.
pub const HW_NO_OVERRIDE: u32 = 0x8000;

/// `RTC_RESET` command.
pub const RTC_RESET: u32 = 0;
/// `RTC_DATETIME` command.
pub const RTC_DATETIME: u32 = 2;
/// `RTC_FORCE_IRQ` command.
pub const RTC_FORCE_IRQ: u32 = 3;
/// `RTC_CONTROL` command.
pub const RTC_CONTROL: u32 = 4;
/// `RTC_TIME` command.
pub const RTC_TIME: u32 = 6;

/// `RTC_BYTES`: data bytes per command.
pub const RTC_BYTES: [i32; 8] = [0, 0, 7, 0, 1, 0, 3, 0];

/// `RTC_CONTROL` bit 6: 24-hour mode.
pub const RTC_CONTROL_HOUR24: u8 = 0x40;
/// `RTC_CONTROL` bit 3: minute IRQ.
pub const RTC_CONTROL_MIN_IRQ: u8 = 0x08;
/// `RTC_CONTROL` bit 7: power off.
pub const RTC_CONTROL_POWEROFF: u8 = 0x80;

/// Size of `struct GBASerializedState::hw`.
pub const HARDWARE_STATE_SIZE: usize = 0x38;
/// Size of the `matrix` block (`GBAMatrixSerialize`).
pub const MATRIX_STATE_SIZE: usize = 0x10;
/// Size of the cartridge union (`matrix2`/`multicart`/`vfame`).
pub const CARTRIDGE_STATE_SIZE: usize = 0x48;
/// Size of `struct GBASavedataRTCBuffer`.
pub const RTC_SAVE_BUFFER_SIZE: usize = 16;

/// `GBA_MATRIX_MAPPINGS_MAX`.
pub const GBA_MATRIX_MAPPINGS_MAX: usize = 16;
/// `GBA_SIZE_SRAM`.
pub const GBA_SIZE_SRAM: usize = 0x8000;
/// `GBA_SIZE_ROM0`.
pub const GBA_SIZE_ROM0: usize = 0x0200_0000;
/// `MULTI_SETTLE`: cycles the multicart waits after a bank-register write.
pub const MULTI_SETTLE: i32 = 300;
/// `MULTI_BLOCK`.
pub const MULTI_BLOCK: usize = 0x8_0000;
/// `MULTI_BANK`.
pub const MULTI_BANK: usize = 0x200_0000;
/// `DIGIMON_SAPPHIRE_CHINESE_CRC32`.
pub const DIGIMON_SAPPHIRE_CHINESE_CRC32: u32 = 0x793A_328F;

/// `struct timespec`-free local calendar time: the `struct tm` fields the RTC reads.
///
/// `year` follows C's `tm_year` (years since 1900), `month` is `tm_mon` (0-11) and `weekday`
/// is `tm_wday` (0 = Sunday). The C code calls `localtime_r`; hosts can therefore supply a
/// local-time calendar through [`Host::local_time`]. The default is UTC.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalTime {
    /// `tm_year`: years since 1900.
    pub year: i32,
    /// `tm_mon`: months since January (0-11).
    pub month: i32,
    /// `tm_mday`: day of the month (1-31).
    pub day: i32,
    /// `tm_hour`.
    pub hour: i32,
    /// `tm_min`.
    pub minute: i32,
    /// `tm_sec`.
    pub second: i32,
    /// `tm_wday`: days since Sunday (0-6).
    pub weekday: i32,
}

/// Converts a Unix timestamp to UTC calendar fields (`localtime_r` with `TZ=UTC`).
#[must_use]
pub fn utc_local_time(unix: i64) -> LocalTime {
    let days = unix.div_euclid(86_400);
    let seconds = unix.rem_euclid(86_400);
    // Civil-from-days, after Howard Hinnant.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    LocalTime {
        year: (year - 1900) as i32,
        month: (month - 1) as i32,
        day: day as i32,
        hour: (seconds / 3_600) as i32,
        minute: (seconds % 3_600 / 60) as i32,
        second: (seconds % 60) as i32,
        weekday: (days + 4).rem_euclid(7) as i32,
    }
}

/// Converts UTC calendar fields back to a Unix timestamp (the inverse of [`utc_local_time`]).
#[must_use]
pub fn unix_from_local_time(time: LocalTime) -> i64 {
    let year = i64::from(time.year) + 1900;
    let month = i64::from(time.month) + 1;
    let day = i64::from(time.day);
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    days * 86_400
        + i64::from(time.hour) * 3_600
        + i64::from(time.minute) * 60
        + i64::from(time.second)
}

/// `_rtcBCD`: binary to packed BCD, truncated to a byte.
#[must_use]
pub const fn rtc_bcd(value: u32) -> u8 {
    let counter = value % 10;
    let value = value / 10;
    (counter + ((value % 10) << 4)) as u8
}

/// `_unBCD`: packed BCD to binary.
#[must_use]
pub const fn rtc_unbcd(value: u8) -> u8 {
    (value >> 4) * 10 + (value & 0xF)
}

/// The host the cartridge hardware reaches through `gba->p`.
pub trait Host {
    /// `gba->vbaBugCompat`.
    fn vba_bug_compat(&self) -> bool;
    /// The current RTC source time in Unix seconds, after its `sample` hook (`time(0)` when the
    /// C core has no source).
    fn unix_time(&mut self) -> i64;
    /// The calendar the RTC uses. The C core calls `localtime_r`; the default is UTC.
    fn local_time(&self, unix: i64) -> LocalTime {
        utc_local_time(unix)
    }
    /// `mTimingCurrentTime(&gba->timing)`.
    fn current_time(&self) -> i32;
    /// `rumble->setRumble(rumble, enable, currentTime - gba->lastRumble)`.
    ///
    /// `now` is `mTimingCurrentTime`; the host keeps `gba->lastRumble` and computes the interval
    /// it forwards to the rumble sink.
    fn set_rumble(&mut self, enable: bool, now: i32);
    /// Whether `gba->rumble` is non-null (`_rumbleReadPins` returns early without a sink).
    fn has_rumble(&self) -> bool {
        true
    }
    /// `rotationSource->sample` + `readGyroZ`, or `None` when no source is attached.
    fn gyro_z(&mut self) -> Option<i32>;
    /// `rotationSource->sample` + `readTiltX`/`readTiltY`, or `None`.
    fn tilt(&mut self) -> Option<(i32, i32)>;
    /// `luminanceSource->sample` + `readLuminance`, or `None`.
    fn luminance(&mut self) -> Option<u8>;
}

/// `struct GBARTC`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rtc {
    /// `bytesRemaining`.
    pub bytes_remaining: i32,
    /// `bitsRead`.
    pub bits_read: i32,
    /// `bits`.
    pub bits: u32,
    /// `commandActive`.
    pub command_active: bool,
    /// `sckEdge`.
    pub sck_edge: bool,
    /// `sioOutput`.
    pub sio_output: bool,
    /// `command`.
    pub command: u32,
    /// `control`.
    pub control: u8,
    /// `time`.
    pub time: [u8; 7],
    /// `lastLatch`.
    pub last_latch: i64,
    /// `offset`.
    pub offset: i64,
}

impl Rtc {
    /// The command nibble (`RTCCommandDataGetCommand`).
    #[must_use]
    pub const fn command_code(&self) -> u32 {
        (self.command >> 4) & 0x7
    }

    /// `RTCCommandDataGetMagic`.
    #[must_use]
    pub const fn command_magic(&self) -> u32 {
        self.command & 0xF
    }

    /// `RTCCommandDataIsReading`.
    #[must_use]
    pub const fn command_is_reading(&self) -> bool {
        self.command & 0x80 != 0
    }

    /// `GBAHardwareInitRTC`'s RTC half.
    pub fn init(&mut self) {
        self.bytes_remaining = 0;
        self.bits_read = 0;
        self.bits = 0;
        self.command_active = false;
        self.sck_edge = true;
        self.sio_output = true;
        self.command = 0;
        self.control = 0x40;
        self.time = [0; 7];
        self.last_latch = 0;
        self.offset = 0;
    }

    /// `_rtcUpdateClock`.
    pub fn update_clock(&mut self, host: &mut dyn Host) {
        let time = host.unix_time();
        self.last_latch = time;
        let time = time - self.offset;
        let date = host.local_time(time);
        self.time[0] = rtc_bcd((date.year - 100) as u32);
        self.time[1] = rtc_bcd((date.month + 1) as u32);
        self.time[2] = rtc_bcd(date.day as u32);
        self.time[3] = rtc_bcd(date.weekday as u32);
        if self.control & RTC_CONTROL_HOUR24 != 0 {
            self.time[4] = rtc_bcd(date.hour as u32);
        } else {
            self.time[4] = rtc_bcd((date.hour % 12) as u32);
        }
        self.time[5] = rtc_bcd(date.minute as u32);
        self.time[6] = rtc_bcd(date.second as u32);
    }

    /// `GBASavedataRTCBuffer` bytes for `GBASavedataRTCWrite`.
    #[must_use]
    pub fn save_buffer(&self) -> [u8; RTC_SAVE_BUFFER_SIZE] {
        let mut buffer = [0u8; RTC_SAVE_BUFFER_SIZE];
        buffer[..7].copy_from_slice(&self.time);
        buffer[7] = self.control;
        buffer[8..].copy_from_slice(&(self.last_latch as u64).to_le_bytes());
        buffer
    }

    /// `GBASavedataRTCRead`'s state half: restores the time/control snapshot and recomputes the
    /// offset between the saved latch and the stored calendar. Returns whether a full buffer was
    /// supplied.
    pub fn read_save_buffer(&mut self, buffer: &[u8]) -> bool {
        let Some(buffer) = buffer.get(..RTC_SAVE_BUFFER_SIZE) else {
            return false;
        };
        self.time.copy_from_slice(&buffer[..7]);
        // Older FlashGBX wrote 0x01, which is not a valid control value.
        if buffer[7] != 1 {
            self.control = buffer[7];
        }
        self.last_latch = u64::from_le_bytes(buffer[8..16].try_into().expect("fixed size")) as i64;
        let date = LocalTime {
            year: i32::from(rtc_unbcd(self.time[0])) + 100,
            month: i32::from(rtc_unbcd(self.time[1])) - 1,
            day: i32::from(rtc_unbcd(self.time[2])),
            hour: i32::from(rtc_unbcd(self.time[4])),
            minute: i32::from(rtc_unbcd(self.time[5])),
            second: i32::from(rtc_unbcd(self.time[6])),
            weekday: 0,
        };
        self.offset = self.last_latch.wrapping_sub(unix_from_local_time(date));
        true
    }

    /// `_rtcOutput`: the SIO bit for the byte being clocked out.
    fn output(&self) -> u8 {
        let output_byte = match self.command_code() {
            RTC_CONTROL => self.control,
            RTC_DATETIME | RTC_TIME => {
                let index = 7 - self.bytes_remaining;
                if (0..7).contains(&index) {
                    self.time[index as usize]
                } else {
                    0xFF
                }
            }
            _ => 0xFF,
        };
        (output_byte >> (self.bits_read & 0x1F)) & 1
    }
}

/// `struct GBACartridgeHardware`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hardware {
    /// `devices`.
    pub devices: u32,
    /// `readWrite` (`enum GPIODirection`).
    pub read_write: bool,
    /// `writeLatch`.
    pub write_latch: u8,
    /// `pinState`.
    pub pin_state: u8,
    /// `direction`.
    pub direction: u8,
    /// `rtc`.
    pub rtc: Rtc,
    /// `gyroSample`.
    pub gyro_sample: u16,
    /// `gyroEdge`.
    pub gyro_edge: bool,
    /// `lightCounter` (12 bits).
    pub light_counter: u16,
    /// `lightSample`.
    pub light_sample: u8,
    /// `lightEdge`.
    pub light_edge: bool,
    /// `tiltX`.
    pub tilt_x: u16,
    /// `tiltY`.
    pub tilt_y: u16,
    /// `tiltState`.
    pub tilt_state: i32,
}

impl Default for Hardware {
    fn default() -> Self {
        Self {
            // `GBAHardwareInit` ends with `GBAHardwareClear`.
            devices: HW_NO_OVERRIDE,
            read_write: false,
            write_latch: 0,
            pin_state: 0,
            direction: 0,
            rtc: Rtc::default(),
            gyro_sample: 0,
            gyro_edge: false,
            light_counter: 0,
            light_sample: 0,
            light_edge: false,
            tilt_x: 0,
            tilt_y: 0,
            tilt_state: 0,
        }
    }
}

/// The legacy GB Player SIO state `GBAHardwareSerialize` stores in `hw.flags2`/`sioNextEvent`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SioState {
    /// `sio.gbp.inputsPosted` (2 bits).
    pub gbp_inputs_posted: u8,
    /// `sio.gbp.txPosition` (4 bits).
    pub gbp_tx_position: u8,
    /// `sio.completeEvent.when - mTimingCurrentTime`.
    pub next_event: i32,
}

impl Hardware {
    /// `GBAHardwareInit` for a host without a GPIO window.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `GBAHardwareClear`.
    pub fn clear(&mut self) {
        self.devices = HW_NO_OVERRIDE | (self.devices & HW_GB_PLAYER_DETECTION);
        self.read_write = false;
        self.write_latch = 0;
        self.pin_state = 0;
        self.direction = 0;
    }

    /// `GBAHardwareReset`.
    pub fn reset(&mut self) {
        self.read_write = false;
        self.write_latch = 0;
        self.pin_state = 0;
        self.direction = 0;
        self.light_counter = 0;
        self.light_edge = false;
        self.light_sample = 0xFF;
        self.gyro_sample = 0;
        self.gyro_edge = false;
        self.tilt_x = 0xFFF;
        self.tilt_y = 0xFFF;
        self.tilt_state = 0;
    }

    /// `GBAHardwareInitRTC`.
    pub fn init_rtc(&mut self) {
        self.devices |= HW_RTC;
        self.rtc.init();
    }

    /// `GBAHardwareInitGyro`.
    pub fn init_gyro(&mut self) {
        self.devices |= HW_GYRO;
        self.gyro_sample = 0;
        self.gyro_edge = false;
    }

    /// `GBAHardwareInitRumble`.
    pub fn init_rumble(&mut self) {
        self.devices |= HW_RUMBLE;
    }

    /// `GBAHardwareInitLight`.
    pub fn init_light(&mut self) {
        self.devices |= HW_LIGHT_SENSOR;
        self.light_counter = 0;
        self.light_edge = false;
        self.light_sample = 0xFF;
    }

    /// `GBAHardwareInitTilt`.
    pub fn init_tilt(&mut self) {
        self.devices |= HW_TILT;
        self.tilt_x = 0xFFF;
        self.tilt_y = 0xFFF;
        self.tilt_state = 0;
    }

    /// Whether the cartridge exposes the GPIO window at all (`hw.devices & HW_GPIO`).
    #[must_use]
    pub const fn has_gpio(&self) -> bool {
        self.devices & HW_GPIO != 0
    }

    /// `GBAHardwareGPIOWrite`.
    ///
    /// `gpio_base` is the three-halfword window the C `gpioBase` points at, or `None` when the
    /// cartridge has no window (multiboot or a bootleg multicart).
    pub fn gpio_write(
        &mut self,
        address: u32,
        value: u16,
        host: &mut dyn Host,
        gpio_base: Option<&mut [u8]>,
    ) {
        let mut base = gpio_base;
        if base.is_none() {
            return;
        }
        match address {
            GPIO_REG_DATA => {
                self.write_latch = (value & 0xF) as u8;
                if !host.vba_bug_compat() {
                    self.pin_state &= !self.direction;
                    self.pin_state |= self.write_latch & self.direction;
                } else {
                    self.pin_state = self.write_latch;
                }
                self.read_pins(host, &mut base);
            }
            GPIO_REG_DIRECTION => {
                self.direction = (value & 0xF) as u8;
                if !host.vba_bug_compat() {
                    self.pin_state &= !self.direction;
                    self.pin_state |= self.write_latch & self.direction;
                    self.read_pins(host, &mut base);
                }
            }
            GPIO_REG_CONTROL => {
                self.read_write = value & 1 != 0;
            }
            _ => {}
        }
        self.store_pins(&mut base);
    }

    /// `_readPins`.
    fn read_pins(&mut self, host: &mut dyn Host, base: &mut Option<&mut [u8]>) {
        if self.devices & HW_RTC != 0 {
            self.rtc_read_pins(host, base);
        }
        if self.devices & HW_GYRO != 0 {
            self.gyro_read_pins(host, base);
        }
        if self.devices & HW_RUMBLE != 0 {
            self.rumble_read_pins(host);
        }
        if self.devices & HW_LIGHT_SENSOR != 0 {
            self.light_read_pins(host, base);
        }
    }

    /// `_outputPins`.
    fn output_pins(&mut self, pins: u8, base: &mut Option<&mut [u8]>) {
        self.pin_state &= self.direction;
        self.pin_state |= pins & !self.direction & 0xF;
        if self.read_write
            && let Some(window) = base.as_deref_mut()
            && window.len() >= 2
        {
            window[..2].copy_from_slice(&u16::from(self.pin_state).to_le_bytes());
        }
    }

    /// Stores the three GPIO halfwords, or zeroes them when the window is write-only.
    fn store_pins(&self, base: &mut Option<&mut [u8]>) {
        let Some(window) = base.as_deref_mut() else {
            return;
        };
        if window.len() < 6 {
            return;
        }
        if self.read_write {
            window[0..2].copy_from_slice(&u16::from(self.pin_state).to_le_bytes());
            window[2..4].copy_from_slice(&u16::from(self.direction).to_le_bytes());
            window[4..6].copy_from_slice(&u16::from(self.read_write as u8).to_le_bytes());
        } else {
            window[..6].fill(0);
        }
    }

    /// `_rtcReadPins`.
    fn rtc_read_pins(&mut self, host: &mut dyn Host, base: &mut Option<&mut [u8]>) {
        // P: 0 - SCK | 1 - SIO | 2 - CS | 3 - Unused. CS rising starts a transfer; SCK rising
        // shifts a bit in while writing, falling shifts a bit out while reading.
        self.output_pins(self.pin_state & 2, base);

        if self.pin_state & 4 == 0 {
            self.rtc.bits_read = 0;
            self.rtc.bytes_remaining = 0;
            self.rtc.command_active = false;
            self.rtc.command = 0;
            self.rtc.sck_edge = true;
            self.rtc.sio_output = true;
            self.output_pins(2, base);
            return;
        }

        if !self.rtc.command_active {
            self.output_pins(2, base);
            if self.pin_state & 1 == 0 {
                let bit = u32::from((self.pin_state & 2) >> 1);
                let shift = self.rtc.bits_read & 0x1F;
                self.rtc.bits &= !(1u32 << shift);
                self.rtc.bits |= bit << shift;
            }
            if !self.rtc.sck_edge && self.pin_state & 1 != 0 {
                self.rtc.bits_read += 1;
                if self.rtc.bits_read == 8 {
                    self.rtc_begin_command(host);
                }
            }
        } else if !self.rtc.command_is_reading() {
            self.output_pins(2, base);
            if self.pin_state & 1 == 0 {
                let bit = u32::from((self.pin_state & 2) >> 1);
                let shift = self.rtc.bits_read & 0x1F;
                self.rtc.bits &= !(1u32 << shift);
                self.rtc.bits |= bit << shift;
            }
            if !self.rtc.sck_edge && self.pin_state & 1 != 0 {
                let shift = self.rtc.bits_read & 0x1F;
                if ((self.rtc.bits >> shift) & 1) ^ u32::from((self.pin_state & 2) >> 1) != 0 {
                    self.rtc.bits &= !(1u32 << shift);
                }
                self.rtc.bits_read += 1;
                if self.rtc.bits_read == 8 {
                    self.rtc_process_byte();
                }
            }
        } else {
            if self.rtc.sck_edge && self.pin_state & 1 == 0 {
                self.rtc.sio_output = self.rtc.output() != 0;
                self.rtc.bits_read += 1;
                if self.rtc.bits_read == 8 {
                    self.rtc.bytes_remaining -= 1;
                    if self.rtc.bytes_remaining <= 0 {
                        self.rtc.bytes_remaining = RTC_BYTES[self.rtc.command_code() as usize];
                    }
                    self.rtc.bits_read = 0;
                }
            }
            let output = u8::from(self.rtc.sio_output) << 1;
            self.output_pins(output, base);
        }

        self.rtc.sck_edge = self.pin_state & 1 != 0;
    }

    /// `_rtcBeginCommand`.
    fn rtc_begin_command(&mut self, host: &mut dyn Host) {
        if self.rtc.command_magic_from_bits() == 0x06 {
            let command = self.rtc.bits;
            self.rtc.command = command;
            self.rtc.bytes_remaining = RTC_BYTES[self.rtc.command_code() as usize];
            self.rtc.command_active = true;
            match self.rtc.command_code() {
                RTC_RESET => self.rtc.control = 0,
                RTC_DATETIME | RTC_TIME => self.rtc.update_clock(host),
                _ => {}
            }
        }
        self.rtc.bits = 0;
        self.rtc.bits_read = 0;
    }

    /// `_rtcProcessByte`.
    fn rtc_process_byte(&mut self) {
        if self.rtc.command_code() == RTC_CONTROL {
            self.rtc.control = self.rtc.bits as u8;
        }
        self.rtc.bits = 0;
        self.rtc.bits_read = 0;
        self.rtc.bytes_remaining -= 1;
        if self.rtc.bytes_remaining <= 0 {
            self.rtc.bytes_remaining = RTC_BYTES[self.rtc.command_code() as usize];
        }
    }

    /// `_gyroReadPins`.
    fn gyro_read_pins(&mut self, host: &mut dyn Host, base: &mut Option<&mut [u8]>) {
        let Some(sample) = host.gyro_z() else {
            return;
        };
        let mut do_output = self.gyro_edge && self.pin_state & 2 == 0;
        if self.pin_state & 1 != 0 {
            // Normalize to ~12 bits, focused on 0x700.
            self.gyro_sample = ((sample >> 21) + 0x700) as u16;
            do_output = true;
        }
        if do_output {
            let bit = self.gyro_sample >> 15;
            self.gyro_sample <<= 1;
            self.output_pins((bit << 2) as u8, base);
        }
        self.gyro_edge = self.pin_state & 2 != 0;
    }

    /// `_rumbleReadPins`.
    fn rumble_read_pins(&mut self, host: &mut dyn Host) {
        if !host.has_rumble() {
            return;
        }
        let now = host.current_time();
        host.set_rumble(self.pin_state & 8 != 0, now);
    }

    /// `_lightReadPins`.
    fn light_read_pins(&mut self, host: &mut dyn Host, base: &mut Option<&mut [u8]>) {
        if self.pin_state & 4 != 0 {
            // Boktai chip select.
            return;
        }
        if self.pin_state & 2 != 0 {
            self.light_counter = 0;
            self.light_edge = true;
            self.light_sample = host.luminance().unwrap_or(0xFF);
        }
        if self.pin_state & 1 != 0 && self.light_edge {
            self.light_counter = self.light_counter.wrapping_add(1) & 0xFFF;
        }
        self.light_edge = self.pin_state & 1 == 0;

        let send_bit = self.light_counter >= u16::from(self.light_sample);
        self.output_pins(((send_bit as u8) << 3) | (self.pin_state & 0x7), base);
    }

    /// `GBAHardwareTiltWrite`.
    pub fn tilt_write(&mut self, address: u32, value: u8, host: &mut dyn Host) {
        match address {
            0x8000 if value == 0x55 => self.tilt_state = 1,
            0x8100 if value == 0xAA && self.tilt_state == 1 => {
                self.tilt_state = 0;
                let Some((x, y)) = host.tilt() else {
                    return;
                };
                // Normalize to ~12 bits, focused on 0x3A0.
                self.tilt_x = (0x3A0 - (x >> 22)) as u16;
                self.tilt_y = (0x3A0 - (y >> 22)) as u16;
            }
            _ => {}
        }
    }

    /// `GBAHardwareTiltRead`.
    #[must_use]
    pub fn tilt_read(&self, address: u32) -> u8 {
        match address {
            0x8200 => self.tilt_x as u8,
            0x8300 => ((self.tilt_x >> 8) & 0xF) as u8 | 0x80,
            0x8400 => self.tilt_y as u8,
            0x8500 => ((self.tilt_y >> 8) & 0xF) as u8,
            _ => 0xFF,
        }
    }

    /// `GBAHardwareSerialize`: fills the `0x38`-byte `hw` block.
    pub fn serialize(&self, hw: &mut [u8], sio: SioState) {
        let hw = &mut hw[..HARDWARE_STATE_SIZE];
        hw[0] = self.pin_state;
        hw[1] = self.write_latch;
        hw[2] = self.direction;
        hw[3] = u8::from(self.rtc.sio_output);
        hw[4..8].copy_from_slice(&self.rtc.bytes_remaining.to_le_bytes());
        hw[0xC..0x10].copy_from_slice(&self.rtc.bits_read.to_le_bytes());
        hw[0x10..0x14].copy_from_slice(&self.rtc.bits.to_le_bytes());
        hw[0x14..0x18].copy_from_slice(&(self.rtc.command_active as i32).to_le_bytes());
        hw[0x18..0x1C].copy_from_slice(&self.rtc.command.to_le_bytes());
        hw[0x1C] = self.rtc.control;
        hw[0x20..0x27].copy_from_slice(&self.rtc.time);
        hw[0x27] = self.devices as u8;
        hw[0x28..0x2A].copy_from_slice(&self.gyro_sample.to_le_bytes());
        hw[0x2A..0x2C].copy_from_slice(&self.tilt_x.to_le_bytes());
        hw[0x2C..0x2E].copy_from_slice(&self.tilt_y.to_le_bytes());

        let mut flags1 = 0u16;
        flags1 |= u16::from(self.read_write as u8);
        flags1 |= u16::from(self.gyro_edge as u8) << 1;
        flags1 |= u16::from(self.light_edge as u8) << 2;
        flags1 |= u16::from(self.rtc.sck_edge as u8) << 3;
        flags1 |= (self.light_counter & 0xFFF) << 4;
        hw[0x2E..0x30].copy_from_slice(&flags1.to_le_bytes());
        hw[0x30] = self.light_sample;

        let flags2 = (self.tilt_state as u8 & 0x3)
            | ((sio.gbp_inputs_posted & 0x3) << 2)
            | ((sio.gbp_tx_position & 0xF) << 4);
        hw[0x31] = flags2;
        hw[0x34..0x38].copy_from_slice(&sio.next_event.to_le_bytes());
    }

    /// `GBAHardwareDeserialize`: consumes the `0x38`-byte `hw` block and returns the legacy GB
    /// Player SIO fields for the caller to restore.
    pub fn deserialize(&mut self, hw: &[u8], gpio_base: Option<&mut [u8]>) -> SioState {
        let hw = &hw[..HARDWARE_STATE_SIZE];
        let flags1 = u16::from_le_bytes([hw[0x2E], hw[0x2F]]);
        let flags2 = hw[0x31];

        self.read_write = flags1 & 1 != 0;
        self.write_latch = hw[1] & 0xF;
        self.pin_state = hw[0] & 0xF;
        self.direction = hw[2] & 0xF;
        self.devices = u32::from(hw[0x27]);

        if self.devices & HW_GPIO != 0
            && let Some(window) = gpio_base
            && window.len() >= 6
        {
            if self.read_write {
                window[0..2].copy_from_slice(&u16::from(self.pin_state).to_le_bytes());
                window[2..4].copy_from_slice(&u16::from(self.direction).to_le_bytes());
                window[4..6].copy_from_slice(&1u16.to_le_bytes());
            } else {
                window[..6].fill(0);
            }
        }

        self.rtc.sio_output = hw[3] & 1 != 0;
        self.rtc.bytes_remaining =
            i32::from_le_bytes(hw[4..8].try_into().expect("fixed size"));
        self.rtc.bits_read = i32::from_le_bytes(hw[0xC..0x10].try_into().expect("fixed size"));
        self.rtc.bits = u32::from_le_bytes(hw[0x10..0x14].try_into().expect("fixed size"));
        self.rtc.command_active =
            i32::from_le_bytes(hw[0x14..0x18].try_into().expect("fixed size")) != 0;
        self.rtc.sck_edge = flags1 & (1 << 3) != 0;
        self.rtc.command = u32::from_le_bytes(hw[0x18..0x1C].try_into().expect("fixed size"));
        self.rtc.control = hw[0x1C];
        self.rtc.time.copy_from_slice(&hw[0x20..0x27]);
        self.gyro_sample = u16::from_le_bytes([hw[0x28], hw[0x29]]);
        self.gyro_edge = flags1 & (1 << 1) != 0;
        self.tilt_x = u16::from_le_bytes([hw[0x2A], hw[0x2B]]);
        self.tilt_y = u16::from_le_bytes([hw[0x2C], hw[0x2D]]);
        self.tilt_state = i32::from(flags2 & 0x3);
        self.light_counter = (flags1 >> 4) & 0xFFF;
        self.light_sample = hw[0x30];
        self.light_edge = flags1 & (1 << 2) != 0;

        SioState {
            gbp_inputs_posted: (flags2 >> 2) & 0x3,
            gbp_tx_position: (flags2 >> 4) & 0xF,
            next_event: i32::from_le_bytes(hw[0x34..0x38].try_into().expect("fixed size")),
        }
    }
}

impl Rtc {
    /// `RTCCommandDataGetMagic` applied to the byte being shifted in (`hw->rtc.bits`).
    fn command_magic_from_bits(&self) -> u32 {
        self.bits & 0xF
    }
}

/// `struct GBAMatrix`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Matrix {
    /// `cmd`.
    pub cmd: u32,
    /// `paddr`.
    pub paddr: u32,
    /// `vaddr`.
    pub vaddr: u32,
    /// `size`.
    pub size: u32,
    /// `mappings`.
    pub mappings: [u32; GBA_MATRIX_MAPPINGS_MAX],
}

impl Matrix {
    /// `GBAMatrixReset`.
    pub fn reset(&mut self, source: Option<&[u8]>, rom: &mut [u8]) {
        self.mappings = [0; GBA_MATRIX_MAPPINGS_MAX];
        self.size = 0x1000;
        self.paddr = 0;
        self.vaddr = 0;
        self.remap(source, rom);
        self.paddr = 0x200;
        self.vaddr = 0x1000;
        self.remap(source, rom);
    }

    /// `GBAMatrixWrite`.
    pub fn write(&mut self, address: u32, value: u32, source: Option<&[u8]>, rom: &mut [u8]) {
        match address {
            0x0 => {
                self.cmd = value;
                match value {
                    0x01 | 0x11 => self.remap(source, rom),
                    _ => {}
                }
            }
            0x4 => self.paddr = value & 0x03FF_FFFF,
            0x8 => self.vaddr = value & 0x007F_FFFF,
            0xC => {
                if value == 0 {
                    return;
                }
                self.size = value.wrapping_shl(9);
            }
            _ => {}
        }
    }

    /// `GBAMatrixWrite16`.
    pub fn write16(&mut self, address: u32, value: u16, source: Option<&[u8]>, rom: &mut [u8]) {
        let merged = |field: u32| u32::from(value) | (field & 0xFFFF_0000);
        match address {
            0x0 => self.write(address, merged(self.cmd), source, rom),
            0x4 => self.write(address, merged(self.paddr), source, rom),
            0x8 => self.write(address, merged(self.vaddr), source, rom),
            0xC => self.write(address, merged(self.size), source, rom),
            _ => {}
        }
    }

    /// `_remapMatrix`: fills the page map and copies pages into the ROM window.
    ///
    /// `source` is the cartridge file when it differs from the ROM window (a ROM larger than
    /// 32 MiB, or a mirrored 1 MiB image). `None` means the window itself is the source, which
    /// is what the pristine mapping amounts to in C.
    pub fn remap(&mut self, source: Option<&[u8]>, rom: &mut [u8]) {
        if self.vaddr & 0xFFFF_E1FF != 0 {
            return;
        }
        if self.size & 0xFFFF_E1FF != 0 {
            return;
        }
        if self.vaddr.wrapping_add(self.size).wrapping_sub(1) & 0xFFFF_E000 != 0 {
            return;
        }
        let start = (self.vaddr >> 9) as usize;
        let pages = ((self.size >> 9) as usize) & (GBA_MATRIX_MAPPINGS_MAX - 1);
        for index in 0..pages {
            self.mappings[(start + index) & (GBA_MATRIX_MAPPINGS_MAX - 1)] =
                self.paddr.wrapping_add((index as u32) << 9);
        }

        let destination = self.vaddr as usize;
        let available = rom.len().saturating_sub(destination);
        let length = (self.size as usize).min(available);
        if length == 0 {
            return;
        }
        match source {
            Some(source) => {
                let start = self.paddr as usize;
                let length = length.min(source.len().saturating_sub(start));
                if length != 0 {
                    rom[destination..destination + length]
                        .copy_from_slice(&source[start..start + length]);
                }
            }
            None => {
                let start = self.paddr as usize;
                let available = rom.len().saturating_sub(start);
                let length = length.min(available);
                if length != 0 {
                    rom.copy_within(start..start + length, destination);
                }
            }
        }
    }

    /// `GBAMatrixSerialize`.
    pub fn serialize(&self, matrix: &mut [u8], cartridge: &mut [u8]) {
        let matrix = &mut matrix[..MATRIX_STATE_SIZE];
        matrix[0..4].copy_from_slice(&self.cmd.to_le_bytes());
        matrix[4..8].copy_from_slice(&self.paddr.to_le_bytes());
        matrix[8..12].copy_from_slice(&self.vaddr.to_le_bytes());
        matrix[12..16].copy_from_slice(&self.size.to_le_bytes());
        for (index, mapping) in self.mappings.iter().enumerate() {
            let base = index * 4;
            cartridge[base..base + 4].copy_from_slice(&mapping.to_le_bytes());
        }
    }

    /// `GBAMatrixDeserialize`.
    pub fn deserialize(
        &mut self,
        matrix: &[u8],
        cartridge: &[u8],
        source: Option<&[u8]>,
        rom: &mut [u8],
    ) {
        self.size = 0x200;
        for index in 0..GBA_MATRIX_MAPPINGS_MAX {
            let base = index * 4;
            self.mappings[index] =
                u32::from_le_bytes(cartridge[base..base + 4].try_into().expect("fixed size"));
            self.paddr = self.mappings[index];
            self.vaddr = (index as u32) << 9;
            self.remap(source, rom);
        }
        let matrix = &matrix[..MATRIX_STATE_SIZE];
        self.cmd = u32::from_le_bytes(matrix[0..4].try_into().expect("fixed size"));
        self.paddr = u32::from_le_bytes(matrix[4..8].try_into().expect("fixed size"));
        self.vaddr = u32::from_le_bytes(matrix[8..12].try_into().expect("fixed size"));
        self.size = u32::from_le_bytes(matrix[12..16].try_into().expect("fixed size"));
    }
}

/// `enum GBAVFameCartType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VfameCartType {
    /// `VFAME_STANDARD`.
    #[default]
    Standard,
    /// `VFAME_GEORGE`.
    George,
    /// `VFAME_ALTERNATE`.
    Alternate,
}

impl VfameCartType {
    /// Converts the raw C enum value.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::George,
            2 => Self::Alternate,
            _ => Self::Standard,
        }
    }

    /// The raw C enum value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        match self {
            Self::Standard => 0,
            Self::George => 1,
            Self::Alternate => 2,
        }
    }
}

/// `enum GBAUnlCartType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnlCartType {
    /// `GBA_UNL_CART_NONE`.
    #[default]
    None,
    /// `GBA_UNL_CART_VFAME`.
    Vfame,
    /// `GBA_UNL_CART_MULTICART`.
    Multicart,
}

impl UnlCartType {
    /// Converts the raw C enum value.
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            1 => Self::Vfame,
            2 => Self::Multicart,
            _ => Self::None,
        }
    }

    /// The raw C enum value.
    #[must_use]
    pub const fn raw(self) -> i32 {
        match self {
            Self::None => 0,
            Self::Vfame => 1,
            Self::Multicart => 2,
        }
    }
}

/// `struct GBAVFameCart`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Vfame {
    /// `cartType`.
    pub cart_type: VfameCartType,
    /// `sramMode`.
    pub sram_mode: i32,
    /// `romMode`.
    pub rom_mode: i32,
    /// `writeSequence`.
    pub write_sequence: [u8; 5],
    /// `acceptingModeChange`.
    pub accepting_mode_change: bool,
}

impl Default for Vfame {
    fn default() -> Self {
        Self {
            cart_type: VfameCartType::Standard,
            sram_mode: 0,
            rom_mode: 0,
            write_sequence: [0; 5],
            accepting_mode_change: false,
        }
    }
}

/// `struct GBAMulticart`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Multicart {
    /// `fullSize`.
    pub full_size: usize,
    /// Byte offset of the current 512 KiB page window inside the cartridge file.
    pub window_offset: usize,
    /// Current `romSize`.
    pub window_size: usize,
    /// `bank`.
    pub bank: u8,
    /// `offset`.
    pub offset: u8,
    /// `size`.
    pub size: u8,
    /// `sramActive`.
    pub sram_active: bool,
    /// `locked`.
    pub locked: bool,
    /// `unk`.
    pub unk: u8,
    /// `settle.when`: the absolute deadline of the settling event.
    pub settle_when: i32,
    /// Whether `settle` is armed (`mTimingIsScheduled`).
    pub settle_scheduled: bool,
}

/// `struct GBAUnlCart`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnlCart {
    /// `type`.
    pub typ: UnlCartType,
    /// `vfame`.
    pub vfame: Vfame,
    /// `multi`.
    pub multi: Multicart,
}

const VFAME_INIT_SEQUENCE: [u8; 16] = [
    0xB4, 0x00, 0x9F, 0xE5, 0x99, 0x10, 0xA0, 0xE3, 0x00, 0x10, 0xC0, 0xE5, 0xAC, 0x00, 0x9F,
    0xE5,
];
const VFAME_LORD_TITLE: [u8; 16] = [
    0, b'L', b'O', b'R', b'D', 0, b'W', b'O', b'R', b'D', 0, 0, b'A', b'K', b'I', b'J',
];
const VFAME_GEORGE_TITLE: &[u8; 12] = b"George Sango";
const MODE_CHANGE_START_SEQUENCE: [u8; 5] = [0x99, 0x02, 0x05, 0x02, 0x03];
const MODE_CHANGE_END_SEQUENCE: [u8; 5] = [0x99, 0x03, 0x62, 0x02, 0x56];

const ADDRESS_REORDERING: [[[u8; 16]; 3]; 3] = [
    [
        [15, 14, 9, 1, 8, 10, 7, 3, 5, 11, 4, 0, 13, 12, 2, 6],
        [15, 7, 13, 5, 11, 6, 0, 9, 12, 2, 10, 14, 3, 1, 8, 4],
        [15, 0, 3, 12, 2, 4, 14, 13, 1, 8, 6, 7, 9, 5, 11, 10],
    ],
    [
        [15, 7, 13, 1, 11, 10, 14, 9, 12, 2, 4, 0, 3, 5, 8, 6],
        [15, 14, 3, 12, 8, 4, 0, 13, 5, 11, 6, 7, 9, 1, 2, 10],
        [15, 0, 9, 5, 2, 6, 7, 3, 1, 8, 10, 14, 13, 12, 11, 4],
    ],
    [
        [15, 0, 13, 5, 8, 4, 7, 3, 1, 2, 10, 14, 9, 12, 11, 6],
        [15, 7, 9, 1, 2, 6, 14, 13, 12, 11, 4, 0, 3, 5, 8, 10],
        [15, 14, 3, 12, 11, 10, 0, 9, 5, 8, 6, 7, 13, 1, 2, 4],
    ],
];

const VALUE_REORDERING: [[[u8; 8]; 3]; 3] = [
    [
        [5, 4, 3, 2, 1, 0, 7, 6],
        [3, 2, 1, 0, 7, 6, 5, 4],
        [1, 0, 7, 6, 5, 4, 3, 2],
    ],
    [
        [3, 0, 7, 2, 1, 4, 5, 6],
        [1, 4, 3, 0, 5, 6, 7, 2],
        [5, 2, 1, 6, 7, 0, 3, 4],
    ],
    [
        [5, 4, 7, 2, 1, 0, 3, 6],
        [1, 2, 3, 0, 5, 6, 7, 4],
        [3, 0, 1, 6, 7, 4, 5, 2],
    ],
];

impl Vfame {
    /// `GBAVFameDetect`.
    pub fn detect(&mut self, rom: &[u8], rom_size: usize, crc32: u32) -> bool {
        if rom_size == 0x0200_0000 {
            return false;
        }
        let mut detected = false;
        if rom.get(0x15C..0x16C) == Some(&VFAME_INIT_SEQUENCE[..])
            || rom.get(0xA0..0xB0) == Some(&VFAME_LORD_TITLE[..])
        {
            detected = true;
            self.cart_type = VfameCartType::Standard;
        }
        if rom.get(0xA0..0xAC) == Some(&VFAME_GEORGE_TITLE[..]) {
            detected = true;
            self.cart_type = VfameCartType::George;
        } else if crc32 == DIGIMON_SAPPHIRE_CHINESE_CRC32 {
            detected = true;
            self.cart_type = VfameCartType::Alternate;
        }
        if detected {
            self.sram_mode = -1;
            self.rom_mode = -1;
            self.accepting_mode_change = false;
        }
        detected
    }

    /// `GBAVFameModifyRomAddress`.
    #[must_use]
    pub fn modify_rom_address(&self, address: u32, rom_size: usize) -> u32 {
        if self.rom_mode == -1 && address & 0x0100_0000 == 0 {
            // Uninitialised ROM mode mirrors the first 512 KiB.
            address & 0x7FFFF
        } else if is_in_mirrored_area(address, rom_size) {
            address - 0x80_0000
        } else {
            address
        }
    }

    /// `GBAVFameSramWrite`.
    pub fn sram_write(&mut self, address: u32, value: u8, sram: &mut [u8]) {
        // FFF8->FFFC enables or disables mode changes.
        if (0xFFF8..=0xFFFC).contains(&address) {
            self.write_sequence[(address - 0xFFF8) as usize] = value;
            if address == 0xFFFC {
                if self.write_sequence == MODE_CHANGE_START_SEQUENCE {
                    self.accepting_mode_change = true;
                }
                if self.write_sequence == MODE_CHANGE_END_SEQUENCE {
                    self.accepting_mode_change = false;
                }
            }
        }

        if self.accepting_mode_change {
            if address == 0xFFFE {
                self.sram_mode = i32::from(value);
            } else if address == 0xFFFD {
                self.rom_mode = i32::from(value);
            }
        }

        if self.sram_mode == -1 {
            // Uninitialised SRAM mode cannot be written.
            return;
        }

        let address = self.modify_sram_address(address, self.sram_mode) as usize & 0x7FFF;
        let value = self.modify_sram_value(value, self.sram_mode);
        if let Some(slot) = sram.get_mut(address) {
            *slot = value;
        }
    }

    fn modify_sram_address(&self, address: u32, mode: i32) -> u32 {
        let mode = mode & 0x3;
        if mode == 0 {
            return address;
        }
        reorder_bits(
            address,
            &ADDRESS_REORDERING[self.cart_type.raw() as usize][(mode - 1) as usize],
            16,
        )
    }

    fn modify_sram_value(&self, value: u8, mode: i32) -> u8 {
        let reorder_type = (mode & 0xF) >> 2;
        let mut value = if reorder_type != 0 {
            reorder_bits(
                u32::from(value),
                &VALUE_REORDERING[self.cart_type.raw() as usize][(reorder_type - 1) as usize],
                8,
            ) as u8
        } else {
            value
        };
        if mode & 0x80 != 0 {
            value ^= 0xAA;
        }
        value
    }
}

/// `GBAVFameGetPatternValue`.
#[must_use]
pub fn vfame_pattern_value(address: u32, bits: u32) -> u32 {
    match bits {
        8 => {
            if address & 1 != 0 {
                get_pattern_value(address) & 0xFF
            } else {
                (get_pattern_value(address) & 0xFF00) >> 8
            }
        }
        16 => get_pattern_value(address),
        32 => get_pattern_value(address)
            .wrapping_shl(2)
            .wrapping_add(get_pattern_value(address.wrapping_add(2))),
        _ => 0,
    }
}

fn get_pattern_value(address: u32) -> u32 {
    let address = address & 0x1F_FFFF;
    let value = match address & 0x1F_0000 {
        0x00_0000 | 0x01_0000 => (address >> 1) & 0xFFFF,
        0x02_0000 => address & 0xFFFF,
        0x03_0000 => (address & 0xFFFF).wrapping_add(1),
        0x04_0000 => 0xFFFF - (address & 0xFFFF),
        0x05_0000 => (0xFFFF - (address & 0xFFFF)).wrapping_sub(1),
        0x06_0000 => (address & 0xFFFF) ^ 0xAAAA,
        0x07_0000 => ((address & 0xFFFF) ^ 0xAAAA).wrapping_add(1),
        0x08_0000 => (address & 0xFFFF) ^ 0x5555,
        0x09_0000 => ((address & 0xFFFF) ^ 0x5555).wrapping_sub(1),
        0x0A_0000 | 0x0B_0000 => pattern_right_shift2(address),
        0x0C_0000 | 0x0D_0000 => 0xFFFF - pattern_right_shift2(address),
        0x0E_0000 | 0x0F_0000 => pattern_right_shift2(address) ^ 0xAAAA,
        0x10_0000 | 0x11_0000 => pattern_right_shift2(address) ^ 0x5555,
        0x12_0000 => 0xFFFF - ((address & 0xFFFF) >> 1),
        0x13_0000 => (0xFFFF - ((address & 0xFFFF) >> 1)).wrapping_sub(0x8000),
        0x14_0000 | 0x15_0000 => ((address >> 1) & 0xFFFF) ^ 0xAAAA,
        0x16_0000 | 0x17_0000 => ((address >> 1) & 0xFFFF) ^ 0x5555,
        0x18_0000 | 0x19_0000 => ((address >> 1) & 0xFFFF) ^ 0xF0F0,
        0x1A_0000 | 0x1B_0000 => ((address >> 1) & 0xFFFF) ^ 0x0F0F,
        0x1C_0000 | 0x1D_0000 => ((address >> 1) & 0xFFFF) ^ 0xFF00,
        0x1E_0000 | 0x1F_0000 => ((address >> 1) & 0xFFFF) ^ 0x00FF,
        _ => unreachable!(),
    };
    value & 0xFFFF
}

fn pattern_right_shift2(address: u32) -> u32 {
    let mut value = address & 0xFFFF;
    value >>= 2;
    if address & 3 == 2 {
        value += 0x8000;
    }
    if address & 0x10000 != 0 {
        value += 0x4000;
    }
    value
}

fn is_in_mirrored_area(address: u32, rom_size: usize) -> bool {
    let address = address & 0x01FF_FFFF;
    // Known 4 MiB games mirror at 0x800000; 8 MiB Digimon does not.
    if rom_size != 0x40_0000 {
        return false;
    }
    if address < 0x80_0000 {
        return false;
    }
    if address >= 0x80_0000 + rom_size as u32 {
        return false;
    }
    true
}

/// `_reorderBits`.
fn reorder_bits(value: u32, reordering: &[u8], reorder_length: usize) -> u32 {
    let mut retval = value;
    for x in (1..=reorder_length).rev() {
        let reorder_place = u32::from(reordering[reorder_length - x]);
        let val = (value & (1 << reorder_place)) >> reorder_place;
        let destination = (x - 1) as u32;
        if val == 1 {
            retval |= 1 << destination;
        } else {
            retval &= !(1 << destination);
        }
    }
    retval
}

impl UnlCart {
    /// `GBAUnlCartInit`.
    pub fn init(&mut self) {
        *self = Self::default();
    }

    /// `GBAUnlCartDetect`. Returns whether the bootleg multicart path was taken; the caller then
    /// makes the ROM file the backing store, initialises SRAM and clears the GPIO window.
    pub fn detect(&mut self, rom: &[u8], rom_size: usize, file_size: usize, crc32: u32) -> bool {
        if rom.is_empty() {
            return false;
        }
        if self.vfame.detect(rom, rom_size, crc32) {
            self.typ = UnlCartType::Vfame;
            return false;
        }
        let id = rom.get(0xAC..0xB2);
        if (id == Some(&b"AXVJ01"[..]) || id == Some(&b"BI3P52"[..]))
            && file_size >= 0x0400_0000
        {
            // Bootleg multicart.
            self.typ = UnlCartType::Multicart;
            self.multi = Multicart {
                full_size: file_size,
                window_offset: 0,
                window_size: rom_size,
                ..Multicart::default()
            };
            return true;
        }
        false
    }

    /// `GBAUnlCartReset`. Returns `(window_offset, window_size)` when the multicart reset changed
    /// the ROM window.
    pub fn reset(&mut self) -> Option<(usize, usize)> {
        if self.typ != UnlCartType::Multicart {
            return None;
        }
        self.multi.bank = 0;
        self.multi.offset = 0;
        self.multi.size = 0;
        self.multi.locked = false;
        self.multi.window_offset = 0;
        self.multi.window_size = GBA_SIZE_ROM0;
        Some((0, GBA_SIZE_ROM0))
    }

    /// `GBAUnlCartUnload`: drops the backing store.
    pub fn unload(&mut self) {
        if self.typ == UnlCartType::Multicart {
            self.multi.window_offset = 0;
            self.multi.window_size = 0;
            self.multi.full_size = 0;
        }
    }

    /// `GBAUnlCartWriteSRAM`.
    pub fn write_sram(&mut self, address: u32, value: u8, sram: &mut [u8], now: i32) {
        match self.typ {
            UnlCartType::Vfame => {
                self.vfame.sram_write(address, value, sram);
                return;
            }
            UnlCartType::Multicart => {
                let multi = &mut self.multi;
                match address {
                    2 => {
                        if !multi.locked {
                            multi.bank = value >> 4;
                            multi.reschedule(now);
                        }
                    }
                    3 => {
                        if !multi.locked {
                            multi.offset = value;
                            multi.reschedule(now);
                            if multi.offset & 0x80 != 0 {
                                multi.locked = true;
                            }
                        }
                    }
                    4 => {
                        multi.size = 0x40 - (value & 0x3F);
                        if !multi.locked {
                            multi.reschedule(now);
                        }
                    }
                    5 => {
                        if value == 0 && multi.sram_active {
                            multi.sram_active = false;
                        } else if value == 1 && !multi.sram_active {
                            multi.sram_active = true;
                        }
                    }
                    6 => multi.unk = value,
                    _ => {}
                }
            }
            UnlCartType::None => {}
        }
        if let Some(slot) = sram.get_mut(address as usize & (GBA_SIZE_SRAM - 1)) {
            *slot = value;
        }
    }

    /// `GBAUnlCartWriteROM`: the C code only logs the unimplemented multicart write.
    pub fn write_rom(&mut self, _address: u32, _value: u16) {}

    /// Whether the settling event is due (`mTimingIsScheduled` plus the deadline).
    pub fn settle_due(&mut self, now: i32) -> bool {
        if self.typ != UnlCartType::Multicart || !self.multi.settle_scheduled {
            return false;
        }
        if now.wrapping_sub(self.multi.settle_when) < 0 {
            return false;
        }
        self.multi.settle_scheduled = false;
        true
    }

    /// `_multicartSettle`: the new `(byte_offset, size)` window, or `None` when out of bounds.
    pub fn settle(&mut self) -> Option<(usize, usize)> {
        if self.typ != UnlCartType::Multicart {
            return None;
        }
        let multi = &self.multi;
        let offset = multi.bank as usize * (MULTI_BANK >> 2)
            + (multi.offset & 0x3F) as usize * (MULTI_BLOCK >> 2);
        let size = multi.size as usize * MULTI_BLOCK;
        if offset * 4 >= multi.full_size || offset * 4 + size > multi.full_size {
            return None;
        }
        let byte_offset = offset * 4;
        self.multi.window_offset = byte_offset;
        self.multi.window_size = size;
        Some((byte_offset, size))
    }

    /// `GBAUnlCartSerialize`: writes `hw.unlCartFlags` and the cartridge union.
    pub fn serialize(&self, hw: &mut [u8], cartridge: &mut [u8]) {
        let mut flags = 0u16;
        match self.typ {
            UnlCartType::None => return,
            UnlCartType::Vfame => {
                flags = flags | 1 | ((self.vfame.cart_type.raw() as u16) << 5);
                cartridge[0..2].copy_from_slice(&(self.vfame.sram_mode as u16).to_le_bytes());
                cartridge[2..4].copy_from_slice(&(self.vfame.rom_mode as u16).to_le_bytes());
                cartridge[4..9].copy_from_slice(&self.vfame.write_sequence);
                cartridge[9] = u8::from(self.vfame.accepting_mode_change);
            }
            UnlCartType::Multicart => {
                flags |= 2;
                let multi = &self.multi;
                cartridge[0] = multi.bank;
                cartridge[1] = multi.offset;
                cartridge[2] = multi.size;
                cartridge[3] = u8::from(multi.sram_active);
                cartridge[4] = multi.unk;
                cartridge[5] = (multi.window_size / MULTI_BLOCK) as u8;
                let offset = (multi.window_offset / MULTI_BLOCK) as u16;
                cartridge[6..8].copy_from_slice(&offset.to_le_bytes());
                cartridge[8..12].copy_from_slice(&multi.settle_when.to_le_bytes());
                // The C code seeds the multicart flags with the *unl cart* flags, so bit 1 is
                // already set by `GBA_UNL_CART_MULTICART` (2) and `locked` is effectively always
                // set. Reproduce that exactly.
                let mut multi_flags = u32::from(flags);
                multi_flags = (multi_flags & !0x2) | (u32::from(multi.locked) << 1);
                if multi.settle_scheduled {
                    multi_flags |= 1;
                }
                cartridge[12..16].copy_from_slice(&multi_flags.to_le_bytes());
            }
        }
        hw[0x32..0x34].copy_from_slice(&flags.to_le_bytes());
    }

    /// `GBAUnlCartDeserialize`. Returns the restored multicart ROM window, when the state can be
    /// applied.
    pub fn deserialize(
        &mut self,
        hw: &[u8],
        cartridge: &[u8],
        now: i32,
        full_size: usize,
    ) -> Option<(usize, usize)> {
        let flags = u16::from_le_bytes([hw[0x32], hw[0x33]]);
        let typ = UnlCartType::from_raw(i32::from(flags & 0x1F));
        if typ != self.typ {
            return None;
        }
        match typ {
            UnlCartType::None => None,
            UnlCartType::Vfame => {
                self.vfame.sram_mode = i32::from(i16::from_le_bytes([cartridge[0], cartridge[1]]));
                self.vfame.rom_mode = i32::from(i16::from_le_bytes([cartridge[2], cartridge[3]]));
                self.vfame.write_sequence.copy_from_slice(&cartridge[4..9]);
                self.vfame.accepting_mode_change = cartridge[9] != 0;
                None
            }
            UnlCartType::Multicart => {
                self.multi.bank = cartridge[0];
                self.multi.offset = cartridge[1];
                self.multi.size = cartridge[2];
                self.multi.sram_active = cartridge[3] != 0;
                self.multi.unk = cartridge[4];
                let size = cartridge[5] as usize * MULTI_BLOCK;
                let offset = u16::from_le_bytes([cartridge[6], cartridge[7]]) as usize * MULTI_BLOCK;
                self.multi.full_size = full_size;
                let mut window = None;
                if offset >= full_size || offset + size > full_size {
                    // Corrupted state: the C code warns and keeps the current window.
                } else {
                    self.multi.window_offset = offset;
                    self.multi.window_size = size;
                    window = Some((offset, size));
                }
                let multi_flags = u32::from_le_bytes(
                    cartridge[12..16].try_into().expect("fixed size"),
                );
                self.multi.locked = multi_flags & 0x2 != 0;
                if multi_flags & 1 != 0 {
                    let when = i32::from_le_bytes(
                        cartridge[8..12].try_into().expect("fixed size"),
                    );
                    // C passes the serialized absolute deadline to `mTimingSchedule` as a delay.
                    self.multi.settle_when = now.wrapping_add(when);
                    self.multi.settle_scheduled = true;
                }
                window
            }
        }
    }
}

impl Multicart {
    fn reschedule(&mut self, now: i32) {
        self.settle_when = now.wrapping_add(MULTI_SETTLE);
        self.settle_scheduled = true;
    }
}

impl fmt::Display for UnlCartType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "none",
            Self::Vfame => "vfame",
            Self::Multicart => "multicart",
        })
    }
}
