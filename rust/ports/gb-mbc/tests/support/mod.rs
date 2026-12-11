#![allow(dead_code)]

use gb_mbc::{
    CameraImage, ColorFormat, GBTAMA6_RTC_PAGE, GbxMetadata, Mbc, MbcHost, MbcState, MbcType,
};
use std::ffi::{c_int, c_void};

#[repr(C)]
pub struct OracleMachine {
    _private: [u8; 0],
}

/// Mirror of `struct OracleSnapshot` in `tests/support/oracle.c`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OracleSnapshot {
    pub mbc_type: i32,
    pub current_bank: i32,
    pub current_bank0: i32,
    pub current_bank1: i32,
    pub sram_current_bank: i32,
    pub current_sram_bank1: i32,
    pub rom_bank_offset: i64,
    pub rom_bank0_offset: i64,
    pub rom_bank1_offset: i64,
    pub rom_bank_in_sram: i32,
    pub rom_bank1_in_sram: i32,
    pub sram_bank_offset: i64,
    pub sram_bank1_offset: i64,
    pub sram_size: i64,
    pub sram_access: i32,
    pub direct_sram_access: i32,
    pub rtc_access: i32,
    pub active_rtc_reg: i32,
    pub rtc_latched: i32,
    pub rtc_regs: [u8; 5],
    pub rtc_last_latch: i64,
    pub last_rumble: i32,
    pub cart_bus_decay: i32,
    pub mbc_read_bank0: i32,
    pub mbc_read_bank1: i32,
    pub mbc_read_high: i32,
    pub mbc_write_high: i32,
    pub mbc1_mode: i32,
    pub mbc1_stride: i32,
    pub mbc1_bank_lo: u8,
    pub mbc1_bank_hi: u8,
    pub mbc6_flash0: i32,
    pub mbc6_flash1: i32,
    pub mbc7_state: i32,
    pub mbc7_sr_bits: i32,
    pub mbc7_sr: u16,
    pub mbc7_address: u8,
    pub mbc7_writable: u8,
    pub mbc7_access: u8,
    pub mbc7_latch: u8,
    pub mbc7_eeprom: u8,
    pub mmm01_locked: i32,
    pub mmm01_bank0: i32,
    pub pocket_cam_registers_active: i32,
    pub pocket_cam_registers: [u8; 0x36],
    pub tama5_reg: i32,
    pub tama5_disabled: i32,
    pub tama5_registers: [u8; 8],
    pub tama5_timer_page: [u8; 16],
    pub tama5_alarm_page: [u8; 16],
    pub tama5_free_page0: [u8; 16],
    pub tama5_free_page1: [u8; 16],
    pub huc3_index: i32,
    pub huc3_value: i32,
    pub huc3_mode: i32,
    pub huc3_registers: [u8; 256],
    pub m161_locked: i32,
    pub m161_bank: i32,
    pub nt_old_swapped: i32,
    pub nt_old_base_bank: i32,
    pub nt_old_bank_count: i32,
    pub nt_old_rumble: i32,
    pub nt_new_split_mode: i32,
    pub pkjd_reg: [u8; 2],
    pub bbd_data_swap_mode: i32,
    pub bbd_bank_swap_mode: i32,
    pub sachen_locked: i32,
    pub sachen_transition: i32,
    pub sachen_mask: u8,
    pub sachen_unmasked_bank: u8,
    pub sachen_base_bank: u8,
    pub sintax_mode: i32,
    pub sintax_bank_no: i32,
    pub sintax_rom_bank_xor: i32,
    pub sintax_xor_values: [u8; 4],
}

impl Default for OracleSnapshot {
    fn default() -> Self {
        // SAFETY: the snapshot is plain-old-data and all-zero is a valid value.
        unsafe { std::mem::zeroed() }
    }
}

unsafe extern "C" {
    pub fn oracle_create(
        rom: *const u8,
        rom_len: usize,
        gbx_mbc: i32,
        gbx_rom_size: u32,
        gbx_ram_size: u32,
        mapper_vars: *const u8,
    ) -> *mut OracleMachine;
    pub fn oracle_destroy(machine: *mut OracleMachine);
    pub fn oracle_init(machine: *mut OracleMachine);
    pub fn oracle_reset(machine: *mut OracleMachine);
    pub fn oracle_set_rtc(machine: *mut OracleMachine, time: i64);
    pub fn oracle_set_rtc_present(machine: *mut OracleMachine, present: c_int);
    pub fn oracle_set_rumble_present(machine: *mut OracleMachine, present: c_int);
    pub fn oracle_set_camera_present(machine: *mut OracleMachine, present: c_int);
    pub fn oracle_set_rotation_present(machine: *mut OracleMachine, present: c_int);
    pub fn oracle_set_rotation(machine: *mut OracleMachine, x: i32, y: i32);
    pub fn oracle_set_camera_image(
        machine: *mut OracleMachine,
        data: *const c_void,
        stride: usize,
        format: c_int,
    );
    pub fn oracle_set_time(machine: *mut OracleMachine, time: i32);
    pub fn oracle_set_pc(machine: *mut OracleMachine, pc: u16);
    pub fn oracle_active_region_calls(machine: *const OracleMachine) -> c_int;
    pub fn oracle_rtc_samples(machine: *const OracleMachine) -> c_int;
    pub fn oracle_rumble_calls(machine: *const OracleMachine) -> c_int;
    pub fn oracle_rumble_last_enable(machine: *const OracleMachine) -> c_int;
    pub fn oracle_rumble_last_since(machine: *const OracleMachine) -> u32;
    pub fn oracle_camera_start_requests(machine: *const OracleMachine) -> c_int;
    pub fn oracle_rotation_samples(machine: *const OracleMachine) -> c_int;
    pub fn oracle_write(machine: *mut OracleMachine, address: u16, value: u8);
    pub fn oracle_read(machine: *mut OracleMachine, address: u16) -> u8;
    pub fn oracle_bank_byte(machine: *mut OracleMachine, which: c_int, index: u32) -> u8;
    pub fn oracle_snapshot(machine: *mut OracleMachine, out: *mut OracleSnapshot);
    pub fn oracle_type_from_gbx(fourcc: *const u8) -> c_int;
    pub fn oracle_crc32(data: *const u8, size: usize) -> u32;
    pub fn oracle_sram_size(machine: *mut OracleMachine) -> usize;
    pub fn oracle_sram_byte(machine: *mut OracleMachine, index: usize) -> u8;
}

pub struct FakeHost {
    pub rom: Vec<u8>,
    pub sram: Vec<u8>,
    pub sram_size: usize,
    pub rtc: Option<i64>,
    pub rtc_samples: u32,
    pub rumble_present: bool,
    pub rumble_log: Vec<(bool, u32)>,
    pub now: i32,
    pub pc: u16,
    pub active_region_calls: u32,
    pub camera_present: bool,
    pub camera_start_requests: u32,
    pub camera_image: Option<(Vec<u8>, usize, ColorFormat)>,
    pub rotation: Option<(i32, i32)>,
    pub rotation_samples: u32,
    pub alarm_calls: u32,
    pub metadata: GbxMetadata,
}

impl FakeHost {
    pub fn new(rom: Vec<u8>, metadata: GbxMetadata) -> Self {
        Self {
            rom,
            sram: Vec::new(),
            sram_size: 0,
            rtc: Some(0),
            rtc_samples: 0,
            rumble_present: true,
            rumble_log: Vec::new(),
            now: 0,
            pc: 0,
            active_region_calls: 0,
            camera_present: true,
            camera_start_requests: 0,
            camera_image: None,
            rotation: Some((0, 0)),
            rotation_samples: 0,
            alarm_calls: 0,
            metadata,
        }
    }
}

impl MbcHost for FakeHost {
    fn rom(&self) -> &[u8] {
        &self.rom
    }

    fn sram(&self) -> &[u8] {
        &self.sram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.sram
    }

    fn sram_size(&self) -> usize {
        self.sram_size
    }

    fn resize_sram(&mut self, size: usize) {
        if !self.sram.is_empty() && size <= self.sram_size {
            return;
        }
        if size > self.sram.len() {
            self.sram.resize(size, 0xFF);
        }
        if self.sram_size < size {
            self.sram_size = size;
        }
    }

    fn force_sram_size(&mut self, size: usize) {
        self.sram_size = size;
        self.resize_sram(size);
    }

    fn rtc_unix_time(&mut self) -> Option<i64> {
        let time = self.rtc?;
        self.rtc_samples += 1;
        Some(time)
    }

    fn has_rumble(&self) -> bool {
        self.rumble_present
    }

    fn set_rumble(&mut self, enable: bool, since_last: u32) {
        self.rumble_log.push((enable, since_last));
    }

    fn current_time(&self) -> i32 {
        self.now
    }

    fn cpu_pc(&self) -> u16 {
        self.pc
    }

    fn set_active_region(&mut self) {
        self.active_region_calls += 1;
    }

    fn has_camera(&self) -> bool {
        self.camera_present
    }

    fn start_camera_request(&mut self) {
        self.camera_start_requests += 1;
    }

    fn request_camera_image(&mut self) -> Option<CameraImage<'_>> {
        if !self.camera_present {
            return None;
        }
        self.camera_image
            .as_ref()
            .map(|(data, stride, format)| CameraImage {
                data,
                stride: *stride,
                format: *format,
            })
    }

    fn rotation_tilt_x(&mut self) -> Option<i32> {
        self.rotation.map(|(x, _)| x)
    }

    fn rotation_tilt_y(&mut self) -> Option<i32> {
        self.rotation.map(|(_, y)| y)
    }

    fn has_rotation(&self) -> bool {
        self.rotation.is_some()
    }

    fn sample_rotation(&mut self) {
        self.rotation_samples += 1;
    }

    fn alarm(&mut self) {
        self.alarm_calls += 1;
    }

    fn gbx_metadata(&self) -> GbxMetadata {
        self.metadata
    }
}

fn offset(value: Option<usize>) -> i64 {
    value.map_or(-1, |value| value as i64)
}

#[allow(clippy::field_reassign_with_default)]
pub fn rust_snapshot(mbc: &Mbc, host: &FakeHost) -> OracleSnapshot {
    let mut out = OracleSnapshot::default();
    out.mbc_type = mbc.mbc_type as i32;
    out.current_bank = mbc.current_bank;
    out.current_bank0 = mbc.current_bank0;
    out.current_bank1 = mbc.current_bank1;
    out.sram_current_bank = mbc.sram_current_bank;
    out.current_sram_bank1 = mbc.current_sram_bank1;
    out.rom_bank_offset = offset(mbc.rom_bank_offset);
    out.rom_bank0_offset = offset(mbc.rom_bank0_offset);
    out.rom_bank1_offset = offset(mbc.rom_bank1_offset);
    out.rom_bank_in_sram = mbc.rom_bank_in_sram as i32;
    out.rom_bank1_in_sram = mbc.rom_bank1_in_sram as i32;
    out.sram_bank_offset = offset(mbc.sram_bank_offset);
    out.sram_bank1_offset = offset(mbc.sram_bank1_offset);
    out.sram_size = host.sram_size as i64;
    out.sram_access = mbc.sram_access as i32;
    out.direct_sram_access = mbc.direct_sram_access as i32;
    out.rtc_access = mbc.rtc_access as i32;
    out.active_rtc_reg = mbc.active_rtc_reg;
    out.rtc_latched = mbc.rtc_latched as i32;
    out.rtc_regs = mbc.rtc_regs;
    out.rtc_last_latch = mbc.rtc_last_latch;
    out.last_rumble = mbc.last_rumble;
    out.cart_bus_decay = mbc.cart_bus_decay;
    out.mbc_read_bank0 = mbc.mbc_read_bank0 as i32;
    out.mbc_read_bank1 = mbc.mbc_read_bank1 as i32;
    out.mbc_read_high = mbc.mbc_read_high as i32;
    out.mbc_write_high = mbc.mbc_write_high as i32;
    match &mbc.state {
        MbcState::Mbc1(state) => {
            out.mbc1_mode = state.mode;
            out.mbc1_stride = state.multicart_stride;
            out.mbc1_bank_lo = state.bank_lo;
            out.mbc1_bank_hi = state.bank_hi;
        }
        MbcState::Mbc6(state) => {
            out.mbc6_flash0 = state.flash_bank0 as i32;
            out.mbc6_flash1 = state.flash_bank1 as i32;
        }
        MbcState::Mbc7(state) => {
            out.mbc7_state = state.state as i32;
            out.mbc7_sr_bits = state.sr_bits;
            out.mbc7_sr = state.sr;
            out.mbc7_address = state.address;
            out.mbc7_writable = state.writable as u8;
            out.mbc7_access = state.access;
            out.mbc7_latch = state.latch;
            out.mbc7_eeprom = state.eeprom;
        }
        MbcState::Mmm01(state) => {
            out.mmm01_locked = state.locked as i32;
            out.mmm01_bank0 = state.current_bank0;
        }
        MbcState::PocketCam(state) => {
            out.pocket_cam_registers_active = state.registers_active as i32;
            out.pocket_cam_registers = state.registers;
        }
        MbcState::Tama5(state) => {
            out.tama5_reg = state.reg as i32;
            out.tama5_disabled = state.disabled as i32;
            out.tama5_registers = state.registers;
            out.tama5_timer_page = state.rtc_timer_page;
            out.tama5_alarm_page = state.rtc_alarm_page;
            out.tama5_free_page0 = state.rtc_free_page0;
            out.tama5_free_page1 = state.rtc_free_page1;
        }
        MbcState::HuC3(state) => {
            out.huc3_index = state.index as i32;
            out.huc3_value = state.value as i32;
            out.huc3_mode = state.mode as i32;
            out.huc3_registers = state.registers;
        }
        MbcState::M161(state) => {
            out.m161_locked = state.locked as i32;
            out.m161_bank = state.bank as i32;
        }
        MbcState::NtOld(state) => {
            out.nt_old_swapped = state.swapped as i32;
            out.nt_old_base_bank = state.base_bank as i32;
            out.nt_old_bank_count = state.bank_count as i32;
            out.nt_old_rumble = state.rumble as i32;
        }
        MbcState::NtNew(state) => {
            out.nt_new_split_mode = state.split_mode as i32;
        }
        MbcState::Pkjd(state) => {
            out.pkjd_reg = state.reg;
        }
        MbcState::Bbd(state) => {
            out.bbd_data_swap_mode = state.data_swap_mode;
            out.bbd_bank_swap_mode = state.bank_swap_mode;
        }
        MbcState::Sachen(state) => {
            out.sachen_locked = state.locked;
            out.sachen_transition = state.transition;
            out.sachen_mask = state.mask;
            out.sachen_unmasked_bank = state.unmasked_bank;
            out.sachen_base_bank = state.base_bank;
        }
        MbcState::Sintax(state) => {
            out.sintax_mode = state.mode as i32;
            out.sintax_bank_no = state.bank_no as i32;
            out.sintax_rom_bank_xor = state.rom_bank_xor as i32;
            out.sintax_xor_values = state.xor_values;
        }
        MbcState::None => {}
    }
    out
}

pub struct Fixture {
    pub machine: *mut OracleMachine,
    pub mbc: Mbc,
    pub host: FakeHost,
}

impl Fixture {
    pub fn new(rom: Vec<u8>, metadata: GbxMetadata) -> Self {
        let machine = unsafe {
            oracle_create(
                rom.as_ptr(),
                rom.len(),
                metadata.mbc as i32,
                metadata.rom_size,
                metadata.ram_size,
                metadata.mapper_vars.as_ptr(),
            )
        };
        let host = FakeHost::new(rom, metadata);
        Self {
            machine,
            mbc: Mbc::new(),
            host,
        }
    }

    pub fn reset(&mut self) {
        unsafe { oracle_reset(self.machine) };
        self.mbc.reset(&mut self.host);
    }

    pub fn init(&mut self) {
        unsafe { oracle_init(self.machine) };
        self.mbc.init(&mut self.host);
    }

    pub fn set_rtc(&mut self, time: i64) {
        unsafe { oracle_set_rtc(self.machine, time) };
        self.host.rtc = Some(time);
    }

    pub fn set_rtc_present(&mut self, present: bool) {
        unsafe { oracle_set_rtc_present(self.machine, present as c_int) };
        self.host.rtc = if present { Some(0) } else { None };
        self.host.rtc_samples = 0;
    }

    pub fn set_rumble_present(&mut self, present: bool) {
        unsafe { oracle_set_rumble_present(self.machine, present as c_int) };
        self.host.rumble_present = present;
    }

    pub fn set_rotation(&mut self, x: i32, y: i32) {
        unsafe { oracle_set_rotation(self.machine, x, y) };
        self.host.rotation = Some((x, y));
    }

    pub fn set_rotation_present(&mut self, present: bool) {
        unsafe { oracle_set_rotation_present(self.machine, present as c_int) };
        self.host.rotation = if present { Some((0, 0)) } else { None };
    }

    pub fn set_camera_present(&mut self, present: bool) {
        unsafe { oracle_set_camera_present(self.machine, present as c_int) };
        self.host.camera_present = present;
    }

    pub fn set_camera_image(&mut self, data: Vec<u8>, stride: usize, format: ColorFormat) {
        unsafe {
            oracle_set_camera_image(
                self.machine,
                data.as_ptr() as *const c_void,
                stride,
                color_format_value(format),
            )
        };
        self.host.camera_image = Some((data, stride, format));
    }

    pub fn set_time(&mut self, time: i32) {
        unsafe { oracle_set_time(self.machine, time) };
        self.host.now = time;
    }

    pub fn set_pc(&mut self, pc: u16) {
        unsafe { oracle_set_pc(self.machine, pc) };
        self.host.pc = pc;
    }

    pub fn write(&mut self, address: u16, value: u8) {
        unsafe { oracle_write(self.machine, address, value) };
        self.mbc.write(&mut self.host, address, value);
    }

    pub fn read(&mut self, address: u16) -> u8 {
        let expected = unsafe { oracle_read(self.machine, address) };
        let actual = self.mbc.read(&mut self.host, address);
        assert_eq!(expected, actual, "read mismatch at {address:04X}");
        actual
    }

    pub fn assert(&self, context: &str) {
        let mut expected = OracleSnapshot::default();
        unsafe { oracle_snapshot(self.machine, &mut expected) };
        let actual = rust_snapshot(&self.mbc, &self.host);
        assert_eq!(expected, actual, "snapshot mismatch: {context}");
        assert_eq!(
            unsafe { oracle_active_region_calls(self.machine) },
            self.host.active_region_calls as i32,
            "active-region calls mismatch: {context}"
        );
        assert_eq!(
            unsafe { oracle_rtc_samples(self.machine) },
            self.host.rtc_samples as i32,
            "RTC sample count mismatch: {context}"
        );
        assert_eq!(
            unsafe { oracle_camera_start_requests(self.machine) },
            self.host.camera_start_requests as i32,
            "camera start requests mismatch: {context}"
        );
        assert_eq!(
            unsafe { oracle_rotation_samples(self.machine) },
            self.host.rotation_samples as i32,
            "rotation samples mismatch: {context}"
        );
        assert_eq!(
            unsafe { oracle_rumble_calls(self.machine) },
            self.host.rumble_log.len() as i32,
            "rumble call count mismatch: {context}"
        );
        if let Some((enable, since_last)) = self.host.rumble_log.last() {
            assert_eq!(
                unsafe { oracle_rumble_last_enable(self.machine) },
                *enable as i32,
                "rumble enable mismatch: {context}"
            );
            assert_eq!(
                unsafe { oracle_rumble_last_since(self.machine) },
                *since_last,
                "rumble interval mismatch: {context}"
            );
        }
    }

    pub fn assert_sram(&self, context: &str) {
        let expected = unsafe { oracle_sram_size(self.machine) };
        assert_eq!(
            expected, self.host.sram_size,
            "sram size mismatch: {context}"
        );
        let len = self.host.sram.len().min(expected);
        for i in 0..len {
            let c = unsafe { oracle_sram_byte(self.machine, i) };
            assert_eq!(c, self.host.sram[i], "sram[{i:04X}] mismatch: {context}");
        }
    }

    pub fn assert_banks(&mut self, context: &str) {
        for which in 0..5 {
            let expected = unsafe { oracle_bank_byte(self.machine, which, 0) };
            let actual = match which {
                0 => self
                    .mbc
                    .rom_bank0_offset
                    .map_or(0xFF, |offset| *self.host.rom.get(offset).unwrap_or(&0xFF)),
                1 => self.mbc.bank_byte(&self.host, 0),
                2 => self.mbc.bank1_byte(&self.host, 0),
                3 => self
                    .mbc
                    .sram_bank_offset
                    .map_or(0xFF, |offset| *self.host.sram.get(offset).unwrap_or(&0xFF)),
                4 => self
                    .mbc
                    .sram_bank1_offset
                    .map_or(0xFF, |offset| *self.host.sram.get(offset).unwrap_or(&0xFF)),
                _ => unreachable!(),
            };
            assert_eq!(expected, actual, "bank {which} mismatch: {context}");
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_destroy(self.machine) };
    }
}

/// `enum mColorFormat` bit values.
pub fn color_format_value(format: ColorFormat) -> c_int {
    match format {
        ColorFormat::Xbgr8 => 0x00001,
        ColorFormat::Xrgb8 => 0x00002,
        ColorFormat::Bgrx8 => 0x00004,
        ColorFormat::Rgbx8 => 0x00008,
        ColorFormat::Abgr8 => 0x00010,
        ColorFormat::Argb8 => 0x00020,
        ColorFormat::Bgra8 => 0x00040,
        ColorFormat::Rgba8 => 0x00080,
        ColorFormat::Rgb5 => 0x00100,
        ColorFormat::Bgr5 => 0x00200,
        ColorFormat::Rgb565 => 0x00400,
        ColorFormat::Bgr565 => 0x00800,
        ColorFormat::Argb5 => 0x01000,
        ColorFormat::Abgr5 => 0x02000,
        ColorFormat::Rgba5 => 0x04000,
        ColorFormat::Bgra5 => 0x08000,
        ColorFormat::L8 => 0x40000,
    }
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn range(&mut self, range: u32) -> u32 {
        (self.next() % range as u64) as u32
    }

    pub fn next_u8(&mut self) -> u8 {
        self.next() as u8
    }
}

/// Builds a synthetic ROM with a plausible cartridge header.
pub fn build_rom(len: usize) -> Vec<u8> {
    let mut rom = vec![0u8; len];
    for (i, byte) in rom.iter_mut().enumerate() {
        *byte = (i.wrapping_mul(37).wrapping_add(11)) as u8;
    }
    rom
}

pub fn metadata(mbc: MbcType, rom_size: u32, ram_size: u32) -> GbxMetadata {
    GbxMetadata {
        mbc,
        rom_size,
        ram_size,
        mapper_vars: [0; 32],
    }
}

/// The TAMA5 page byte, for tests that inspect the initialised pages.
pub const TAMA5_PAGE: usize = GBTAMA6_RTC_PAGE;
