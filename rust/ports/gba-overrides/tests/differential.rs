//! Differential tests for the GBA override database against `src/gba/overrides.c`.
//!
//! The C oracle compiles the original `overrides.c` and mGBA's configuration/inih stack. Every
//! test drives both implementations with the same inputs and compares every resulting field:
//! the shipped table, INI parsing, `find`, `find_config`, `save`, `apply` and
//! `apply_defaults` (including the Pokémon ROM-hack path).

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;

use gba_overrides::{
    Config, Gba, HW_EREADER, HW_GB_PLAYER_DETECTION, HW_GYRO, HW_LIGHT_SENSOR, HW_NO_OVERRIDE,
    HW_RTC, HW_RUMBLE, HW_TILT, IDLE_LOOP_DETECT, IDLE_LOOP_IGNORE, IDLE_LOOP_NONE,
    IDLE_LOOP_REMOVE, IniConfig, Override, SHIPPED, SaveType, UnlCartType, apply, apply_defaults,
    find, find_config, save,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct COverride {
    id: [u8; 4],
    savetype: i32,
    hardware: i32,
    idle_loop: u32,
    vba_bug_compat: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGbaInit {
    savedata_type: i32,
    devices: u32,
    vba_bug_compat: i32,
    idle_optimization: i32,
    idle_loop: u32,

    hw_read_write: i32,
    hw_write_latch: i32,
    hw_pin_state: i32,
    hw_direction: i32,

    rtc_control: i32,
    rtc_bytes_remaining: i32,
    rtc_bits_read: i32,
    rtc_bits: i32,
    rtc_command_active: i32,
    rtc_sck_edge: i32,
    rtc_sio_output: i32,
    rtc_command: u32,
    rtc_time: [u8; 7],
    rtc_last_latch: i64,
    rtc_offset: i64,

    gyro_sample: u16,
    gyro_edge: i32,

    light_counter: u32,
    light_sample: i32,
    light_edge: i32,

    tilt_x: u16,
    tilt_y: u16,
    tilt_state: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CGbaState {
    savedata_type: i32,
    vba_bug_compat: i32,
    devices: u32,

    hw_read_write: i32,
    hw_write_latch: i32,
    hw_pin_state: i32,
    hw_direction: i32,

    rtc_control: i32,
    rtc_bytes_remaining: i32,
    rtc_bits_read: i32,
    rtc_bits: i32,
    rtc_command_active: i32,
    rtc_sck_edge: i32,
    rtc_sio_output: i32,
    rtc_command: u32,
    rtc_time: [u8; 7],
    rtc_last_latch: i64,
    rtc_offset: i64,

    gyro_sample: u16,
    gyro_edge: i32,

    light_counter: u32,
    light_sample: i32,
    light_edge: i32,

    tilt_x: u16,
    tilt_y: u16,
    tilt_state: i32,

    idle_loop: u32,
    idle_optimization: i32,
    rtc_reads: u32,
    ereader_inits: u32,
}

unsafe extern "C" {
    fn oracle_config_new() -> *mut c_void;
    fn oracle_config_free(config: *mut c_void);
    fn oracle_config_clear(config: *mut c_void);
    fn oracle_config_parse(config: *mut c_void, text: *const c_char, len: usize) -> i32;
    fn oracle_config_set(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: *const c_char,
    );
    fn oracle_config_get(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
    ) -> *const c_char;

    fn oracle_find(config: *const c_void, input: *const COverride, output: *mut COverride) -> i32;
    fn oracle_find_config(
        config: *const c_void,
        input: *const COverride,
        output: *mut COverride,
    ) -> i32;
    fn oracle_save(config: *mut c_void, input: *const COverride);

    fn oracle_gba_new() -> *mut c_void;
    fn oracle_gba_free(gba: *mut c_void);
    fn oracle_gba_init(gba: *mut c_void, init: *const CGbaInit);
    fn oracle_gba_set_rom(gba: *mut c_void, rom: *const u8, size: usize);
    fn oracle_gba_set_crc(gba: *mut c_void, crc: u32);
    fn oracle_gba_set_unl(gba: *mut c_void, unl_type: i32);
    fn oracle_apply(gba: *mut c_void, input: *const COverride);
    fn oracle_apply_defaults(gba: *mut c_void, config: *const c_void);
    fn oracle_gba_get_state(gba: *mut c_void, state: *mut CGbaState);
}

fn c_string(text: &str) -> CString {
    CString::new(text).expect("test strings contain no NUL")
}

struct CConfig {
    ptr: *mut c_void,
}

impl CConfig {
    fn new() -> Self {
        Self {
            ptr: unsafe { oracle_config_new() },
        }
    }

    fn clear(&mut self) {
        unsafe { oracle_config_clear(self.ptr) };
    }

    fn parse(&mut self, text: &str) -> bool {
        let text = c_string(text);
        unsafe { oracle_config_parse(self.ptr, text.as_ptr(), text.as_bytes().len()) != 0 }
    }

    fn set(&mut self, section: &str, key: &str, value: Option<&str>) {
        let section = c_string(section);
        let key = c_string(key);
        let value = value.map(c_string);
        unsafe {
            oracle_config_set(
                self.ptr,
                section.as_ptr(),
                key.as_ptr(),
                value.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            )
        };
    }

    fn get(&self, section: &str, key: &str) -> Option<String> {
        let section = c_string(section);
        let key = c_string(key);
        let value = unsafe { oracle_config_get(self.ptr, section.as_ptr(), key.as_ptr()) };
        if value.is_null() {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(value) }
                    .to_str()
                    .expect("config values are UTF-8")
                    .to_owned(),
            )
        }
    }
}

impl Drop for CConfig {
    fn drop(&mut self) {
        unsafe { oracle_config_free(self.ptr) };
    }
}

struct CGba {
    ptr: *mut c_void,
}

impl CGba {
    fn new() -> Self {
        Self {
            ptr: unsafe { oracle_gba_new() },
        }
    }

    fn init(&mut self, init: &CGbaInit) {
        unsafe { oracle_gba_init(self.ptr, init) };
    }

    fn set_rom(&mut self, rom: Option<&[u8]>) {
        match rom {
            Some(rom) => unsafe { oracle_gba_set_rom(self.ptr, rom.as_ptr(), rom.len()) },
            None => unsafe { oracle_gba_set_rom(self.ptr, ptr::null(), 0) },
        }
    }

    fn set_crc(&mut self, crc: u32) {
        unsafe { oracle_gba_set_crc(self.ptr, crc) };
    }

    fn set_unl(&mut self, unl_type: UnlCartType) {
        unsafe { oracle_gba_set_unl(self.ptr, unl_type as i32) };
    }

    fn state(&self) -> CGbaState {
        let mut state = CGbaState::default();
        unsafe { oracle_gba_get_state(self.ptr, &mut state) };
        state
    }
}

impl Drop for CGba {
    fn drop(&mut self) {
        unsafe { oracle_gba_free(self.ptr) };
    }
}

fn c_override(override_: &Override) -> COverride {
    COverride {
        id: override_.id,
        savetype: override_.save_type as i32,
        hardware: override_.hardware,
        idle_loop: override_.idle_loop,
        vba_bug_compat: override_.vba_bug_compat as i32,
    }
}

fn rust_override(override_: &COverride) -> Override {
    Override {
        id: override_.id,
        save_type: SaveType::from_raw(override_.savetype).expect("valid savedata type"),
        hardware: override_.hardware,
        idle_loop: override_.idle_loop,
        vba_bug_compat: override_.vba_bug_compat != 0,
    }
}

fn section_name(id: [u8; 4]) -> String {
    format!(
        "override.{}",
        std::str::from_utf8(&id).expect("test game codes are ASCII")
    )
}

fn shipped_ids() -> Vec<[u8; 4]> {
    SHIPPED.iter().map(|entry| entry.id).collect()
}

/// The GBA core side of the trait, mirroring the oracle's stubs.
#[derive(Clone, Debug)]
struct TestGba {
    savedata_type: i32,
    vba_bug_compat: bool,
    devices: u32,
    hw_read_write: i32,
    hw_write_latch: i32,
    hw_pin_state: i32,
    hw_direction: i32,
    rtc_control: i32,
    rtc_bytes_remaining: i32,
    rtc_bits_read: i32,
    rtc_bits: i32,
    rtc_command_active: bool,
    rtc_sck_edge: bool,
    rtc_sio_output: bool,
    rtc_command: u32,
    rtc_time: [u8; 7],
    rtc_last_latch: i64,
    rtc_offset: i64,
    gyro_sample: u16,
    gyro_edge: bool,
    light_counter: u32,
    light_sample: i32,
    light_edge: bool,
    tilt_x: u16,
    tilt_y: u16,
    tilt_state: i32,
    idle_loop: u32,
    idle_optimization: i32,
    rtc_reads: u32,
    ereader_inits: u32,
    rom: Option<Vec<u8>>,
    crc: u32,
    unl: UnlCartType,
}

impl TestGba {
    fn from_init(init: &CGbaInit) -> Self {
        Self {
            savedata_type: init.savedata_type,
            vba_bug_compat: init.vba_bug_compat != 0,
            devices: init.devices,
            hw_read_write: init.hw_read_write,
            hw_write_latch: init.hw_write_latch & 0xFF,
            hw_pin_state: init.hw_pin_state & 0xFF,
            hw_direction: init.hw_direction & 0xFF,
            rtc_control: init.rtc_control & 0xFF,
            rtc_bytes_remaining: init.rtc_bytes_remaining,
            rtc_bits_read: init.rtc_bits_read,
            rtc_bits: init.rtc_bits,
            rtc_command_active: init.rtc_command_active != 0,
            rtc_sck_edge: init.rtc_sck_edge != 0,
            rtc_sio_output: init.rtc_sio_output != 0,
            rtc_command: init.rtc_command,
            rtc_time: init.rtc_time,
            rtc_last_latch: init.rtc_last_latch,
            rtc_offset: init.rtc_offset,
            gyro_sample: init.gyro_sample,
            gyro_edge: init.gyro_edge != 0,
            light_counter: init.light_counter & 0xFFF,
            light_sample: init.light_sample & 0xFF,
            light_edge: init.light_edge != 0,
            tilt_x: init.tilt_x,
            tilt_y: init.tilt_y,
            tilt_state: init.tilt_state,
            idle_loop: init.idle_loop,
            idle_optimization: init.idle_optimization,
            rtc_reads: 0,
            ereader_inits: 0,
            rom: None,
            crc: 0,
            unl: UnlCartType::None,
        }
    }

    fn set_rom(&mut self, rom: Option<Vec<u8>>) {
        self.rom = rom;
    }

    fn state(&self) -> CGbaState {
        CGbaState {
            savedata_type: self.savedata_type,
            vba_bug_compat: self.vba_bug_compat as i32,
            devices: self.devices,
            hw_read_write: self.hw_read_write,
            hw_write_latch: self.hw_write_latch,
            hw_pin_state: self.hw_pin_state,
            hw_direction: self.hw_direction,
            rtc_control: self.rtc_control,
            rtc_bytes_remaining: self.rtc_bytes_remaining,
            rtc_bits_read: self.rtc_bits_read,
            rtc_bits: self.rtc_bits,
            rtc_command_active: self.rtc_command_active as i32,
            rtc_sck_edge: self.rtc_sck_edge as i32,
            rtc_sio_output: self.rtc_sio_output as i32,
            rtc_command: self.rtc_command,
            rtc_time: self.rtc_time,
            rtc_last_latch: self.rtc_last_latch,
            rtc_offset: self.rtc_offset,
            gyro_sample: self.gyro_sample,
            gyro_edge: self.gyro_edge as i32,
            light_counter: self.light_counter,
            light_sample: self.light_sample,
            light_edge: self.light_edge as i32,
            tilt_x: self.tilt_x,
            tilt_y: self.tilt_y,
            tilt_state: self.tilt_state,
            idle_loop: self.idle_loop,
            idle_optimization: self.idle_optimization,
            rtc_reads: self.rtc_reads,
            ereader_inits: self.ereader_inits,
        }
    }
}

impl Gba for TestGba {
    fn clear_hardware(&mut self) {
        self.devices = HW_NO_OVERRIDE as u32 | (self.devices & HW_GB_PLAYER_DETECTION as u32);
        self.hw_read_write = 0;
        self.hw_write_latch = 0;
        self.hw_pin_state = 0;
        self.hw_direction = 0;
    }

    fn hardware_devices(&self) -> u32 {
        self.devices
    }

    fn set_hardware_devices(&mut self, devices: u32) {
        self.devices = devices;
    }

    fn init_rtc(&mut self) {
        self.devices |= HW_RTC as u32;
        self.rtc_bytes_remaining = 0;
        self.rtc_bits_read = 0;
        self.rtc_bits = 0;
        self.rtc_command_active = false;
        self.rtc_sck_edge = true;
        self.rtc_sio_output = true;
        self.rtc_command = 0;
        self.rtc_control = 0x40;
        self.rtc_time = [0; 7];
        self.rtc_last_latch = 0;
        self.rtc_offset = 0;
    }

    fn rtc_read(&mut self) {
        self.rtc_reads += 1;
    }

    fn init_gyro(&mut self) {
        self.devices |= HW_GYRO as u32;
        self.gyro_sample = 0;
        self.gyro_edge = false;
    }

    fn init_rumble(&mut self) {
        self.devices |= HW_RUMBLE as u32;
    }

    fn init_light(&mut self) {
        self.devices |= HW_LIGHT_SENSOR as u32;
        self.light_counter = 0;
        self.light_edge = false;
        self.light_sample = 0xFF;
    }

    fn init_tilt(&mut self) {
        self.devices |= HW_TILT as u32;
        self.tilt_x = 0xFFF;
        self.tilt_y = 0xFFF;
        self.tilt_state = 0;
    }

    fn init_ereader(&mut self) {
        self.devices |= HW_EREADER as u32;
        self.ereader_inits += 1;
    }

    fn force_savedata(&mut self, save_type: SaveType) {
        let raw = save_type as i32;
        if self.savedata_type == raw {
            return;
        }
        if self.savedata_type != SaveType::AutoDetect as i32 {
            self.savedata_type = SaveType::AutoDetect as i32;
        }
        match save_type {
            SaveType::Flash512 | SaveType::Flash1m | SaveType::Eeprom | SaveType::Eeprom512 => {
                self.savedata_type = raw;
            }
            SaveType::Sram => {
                if self.savedata_type == SaveType::AutoDetect as i32 {
                    self.savedata_type = SaveType::Sram as i32;
                }
            }
            SaveType::Sram512 => {
                if self.savedata_type == SaveType::AutoDetect as i32 {
                    self.savedata_type = SaveType::Sram512 as i32;
                }
            }
            SaveType::ForceNone => self.savedata_type = SaveType::ForceNone as i32,
            SaveType::AutoDetect => {}
        }
    }

    fn set_vba_bug_compat(&mut self, value: bool) {
        self.vba_bug_compat = value;
    }

    fn set_idle_loop(&mut self, value: u32) {
        self.idle_loop = value;
    }

    fn idle_optimization(&self) -> i32 {
        self.idle_optimization
    }

    fn set_idle_optimization(&mut self, value: i32) {
        self.idle_optimization = value;
    }

    fn rom_crc32(&self) -> u32 {
        self.crc
    }

    fn unl_cart_type(&self) -> UnlCartType {
        self.unl
    }

    fn rom(&self) -> Option<&[u8]> {
        self.rom.as_deref()
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn u32(&mut self) -> u32 {
        self.next_u64() as u32
    }

    fn below(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % bound as u64) as u32
        }
    }

    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len() as u32) as usize]
    }
}

fn random_id(rng: &mut Rng) -> [u8; 4] {
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut id = [0u8; 4];
    for byte in &mut id {
        *byte = alphabet[rng.below(alphabet.len() as u32) as usize];
    }
    id
}

fn random_override(rng: &mut Rng, id: [u8; 4]) -> Override {
    let save_type = SaveType::from_raw(rng.below(8) as i32 - 1).expect("valid type");
    let hardware = match rng.below(4) {
        0 => HW_NO_OVERRIDE,
        1 => 0,
        _ => rng.u32() as i32,
    };
    Override {
        id,
        save_type,
        hardware,
        idle_loop: if rng.below(4) == 0 {
            IDLE_LOOP_NONE
        } else {
            rng.u32()
        },
        vba_bug_compat: rng.boolean(),
    }
}

fn random_init(rng: &mut Rng) -> CGbaInit {
    CGbaInit {
        savedata_type: rng.below(8) as i32 - 1,
        devices: rng.u32(),
        vba_bug_compat: rng.boolean() as i32,
        idle_optimization: match rng.below(5) {
            0 => IDLE_LOOP_IGNORE,
            1 => IDLE_LOOP_REMOVE,
            2 => IDLE_LOOP_DETECT,
            _ => rng.u32() as i32,
        },
        idle_loop: rng.u32(),
        hw_read_write: rng.u32() as i32,
        hw_write_latch: rng.u32() as i32,
        hw_pin_state: rng.u32() as i32,
        hw_direction: rng.u32() as i32,
        rtc_control: rng.u32() as i32,
        rtc_bytes_remaining: rng.u32() as i32,
        rtc_bits_read: rng.u32() as i32,
        rtc_bits: rng.u32() as i32,
        rtc_command_active: rng.boolean() as i32,
        rtc_sck_edge: rng.boolean() as i32,
        rtc_sio_output: rng.boolean() as i32,
        rtc_command: rng.u32(),
        rtc_time: {
            let mut time = [0u8; 7];
            for byte in &mut time {
                *byte = rng.u32() as u8;
            }
            time
        },
        rtc_last_latch: rng.next_u64() as i64,
        rtc_offset: rng.next_u64() as i64,
        gyro_sample: rng.u32() as u16,
        gyro_edge: rng.boolean() as i32,
        light_counter: rng.u32(),
        light_sample: rng.u32() as i32,
        light_edge: rng.boolean() as i32,
        tilt_x: rng.u32() as u16,
        tilt_y: rng.u32() as u16,
        tilt_state: rng.u32() as i32,
    }
}

const SAVE_TYPES: &[&str] = &[
    "SRAM",
    "sram",
    "Sram",
    "SRAM512",
    "EEPROM",
    "eeprom512",
    "FLASH512",
    "flash1m",
    "NONE",
    "none",
    "AUTODETECT",
    "",
    "FLASH",
    " SRAM ",
    "SRAM ",
];

const HARDWARE_VALUES: &[&str] = &[
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "8",
    "16",
    "64",
    "128",
    "255",
    "0x7E",
    "0x8001",
    "0xFFFFFFFF",
    "4294967295",
    "-1",
    " 5",
    "5 ",
    "0x",
    "08",
    "+7",
    "7x",
    "",
];

const IDLE_LOOP_VALUES: &[&str] = &[
    "8038810",
    "0x80008C6",
    "FFFFFFFF",
    "ffffffff",
    "-1",
    "+8038810",
    " 8038810",
    "8038810 ",
    "",
    "xyz",
    "0x",
    "0000000000000001",
    "123456789",
];

fn fill_configs(
    rng: &mut Rng,
    c_config: &mut CConfig,
    rust_config: &mut IniConfig,
    sections: &[String],
) {
    let keys: [(&str, &[&str]); 3] = [
        ("savetype", SAVE_TYPES),
        ("hardware", HARDWARE_VALUES),
        ("idleLoop", IDLE_LOOP_VALUES),
    ];
    for section in sections {
        for (key, values) in keys {
            if rng.below(4) == 0 {
                c_config.set(section, key, None);
                rust_config.set(section.as_bytes(), key, None);
            } else {
                let value = *rng.pick(values);
                c_config.set(section, key, Some(value));
                rust_config.set(section.as_bytes(), key, Some(value));
            }
        }
    }
}

/// The shipped table must match `_overrides` in the C source exactly and in order, and lookups
/// of every entry must agree with the original.
#[test]
fn shipped_table_matches_original() {
    let source = include_str!("../../../../src/gba/overrides.c");
    let source_ids: Vec<[u8; 4]> = source
        .lines()
        .filter_map(|line| {
            let rest = line.trim_start().strip_prefix("{ \"")?;
            let bytes = rest.as_bytes();
            if bytes.len() < 5 || bytes[4] != b'"' {
                return None;
            }
            Some([bytes[0], bytes[1], bytes[2], bytes[3]])
        })
        .collect();
    assert_eq!(source_ids.len(), 104, "C table entry count");
    assert_eq!(
        source_ids,
        SHIPPED.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        "Rust table must mirror the C table in order"
    );

    for entry in SHIPPED {
        let input = c_override(entry);
        let mut output = COverride::default();
        let found = unsafe { oracle_find(ptr::null(), &input, &mut output) };
        assert_eq!(found, 1, "oracle find {:?}", entry.id);
        assert_eq!(output, input, "oracle entry {:?}", entry.id);

        let mut rust = Override::new(entry.id);
        assert!(find(None, &mut rust));
        assert_eq!(rust, *entry, "rust entry {:?}", entry.id);

        let mut rust = Override::new(entry.id);
        assert!(!find_config(None, &mut rust));
        assert_eq!(rust, Override::new(entry.id));
        let mut output = COverride::default();
        let found = unsafe { oracle_find_config(ptr::null(), &input, &mut output) };
        assert_eq!(found, 0);
        assert_eq!(output, input);
    }

    // Misses keep the default override and the requested ID.
    for id in [*b"ZZZZ", *b"AAAA", *b"2GBX", *b"TCHJ", *b"AXVX"] {
        let mut rust = Override::new(id);
        assert!(!find(None, &mut rust));
        assert_eq!(rust.save_type, SaveType::AutoDetect);
        assert_eq!(rust.hardware, HW_NO_OVERRIDE);
        assert_eq!(rust.idle_loop, IDLE_LOOP_NONE);
        assert!(!rust.vba_bug_compat);

        let input = c_override(&Override::new(id));
        let mut output = COverride::default();
        let found = unsafe { oracle_find(ptr::null(), &input, &mut output) };
        assert_eq!(found, 0);
        assert_eq!(rust_override(&output), rust);
    }

    // Classic NES Series fallback.
    for id in [*b"FABC", *b"F000", *b"FZZZ"] {
        let mut rust = Override::new(id);
        assert!(find(None, &mut rust));
        assert_eq!(rust.save_type, SaveType::Eeprom);
        assert_eq!(rust.hardware, HW_NO_OVERRIDE);
        assert_eq!(rust.idle_loop, IDLE_LOOP_NONE);

        let input = c_override(&Override::new(id));
        let mut output = COverride::default();
        let found = unsafe { oracle_find(ptr::null(), &input, &mut output) };
        assert_eq!(found, 1);
        assert_eq!(rust_override(&output), rust);
    }
}

/// The checked-in `overrides.ini` is exactly what `GBAOverrideSave` emits for the shipped table,
/// and both parsers read it identically.
#[test]
fn real_overrides_ini_parses_like_original() {
    let text = include_str!("data/overrides.ini");
    let mut rust_config = IniConfig::new();
    assert!(rust_config.parse(text), "rust INI parse");
    let mut c_config = CConfig::new();
    assert!(c_config.parse(text), "C INI parse");

    let keys = ["savetype", "hardware", "idleLoop"];
    for entry in SHIPPED {
        let section = section_name(entry.id);
        for key in keys {
            assert_eq!(
                c_config.get(&section, key),
                rust_config.get(section.as_bytes(), key).map(str::to_owned),
                "raw value {section}/{key}"
            );
        }

        let mut rust = Override::new(entry.id);
        let found_rust = find_config(Some(&rust_config), &mut rust);
        let input = c_override(&Override::new(entry.id));
        let mut output = COverride::default();
        let found_c = unsafe { oracle_find_config(c_config.ptr, &input, &mut output) } != 0;
        assert_eq!(found_rust, found_c, "find_config found {section}");
        assert_eq!(rust, rust_override(&output), "find_config fields {section}");
        assert_eq!(rust, *entry, "fixture must reproduce the table {section}");

        // Saving the real table entry must agree between both implementations. (The original
        // writes idleLoop in decimal while lookup parses hex, so the saved form is not expected
        // to reproduce the fixture byte for byte; both sides must merely agree.)
        let saved_c = CConfig::new();
        let mut saved_rust = IniConfig::new();
        unsafe { oracle_save(saved_c.ptr, &c_override(entry)) };
        save(&mut saved_rust, entry);
        for key in keys {
            assert_eq!(
                saved_c.get(&section, key),
                saved_rust.get(section.as_bytes(), key).map(str::to_owned),
                "saved table {section}/{key}"
            );
        }
        let mut rust = Override::new(entry.id);
        let found_rust = find_config(Some(&saved_rust), &mut rust);
        let mut output = COverride::default();
        let found_c = unsafe {
            oracle_find_config(
                saved_c.ptr,
                &c_override(&Override::new(entry.id)),
                &mut output,
            )
        } != 0;
        assert_eq!(found_rust, found_c, "reloaded saved table found {section}");
        assert_eq!(
            rust,
            rust_override(&output),
            "reloaded saved table {section}"
        );

        // And the full GBAOverrideFind path agrees.
        let mut rust = Override::new(entry.id);
        let found_rust = find(Some(&rust_config), &mut rust);
        let mut output = COverride::default();
        let found_c = unsafe { oracle_find(c_config.ptr, &input, &mut output) } != 0;
        assert_eq!(found_rust, found_c);
        assert_eq!(rust, rust_override(&output));
        assert_eq!(rust, *entry);
    }
}

/// Random configurations, `savetype` spellings, `strtoul` edge cases and save round trips.
#[test]
fn find_find_config_and_save_differential() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    let mut c_config = CConfig::new();
    let mut rust_config = IniConfig::new();
    let mut saved_c = CConfig::new();
    let mut saved_rust = IniConfig::new();

    for iteration in 0..600u32 {
        c_config.clear();
        rust_config.clear();

        let mut sections = vec![section_name(random_id(&mut rng))];
        let extra = rng.below(3);
        for _ in 0..extra {
            sections.push(section_name(*rng.pick(&shipped_ids())));
        }
        fill_configs(&mut rng, &mut c_config, &mut rust_config, &sections);

        let id = random_id(&mut rng);
        let mut rust = random_override(&mut rng, id);
        let rust_before = rust;
        let rust_found = find(Some(&rust_config), &mut rust);
        let mut output = COverride::default();
        let input = c_override(&rust_before);
        let c_found = unsafe { oracle_find(c_config.ptr, &input, &mut output) } != 0;
        assert_eq!(rust_found, c_found, "find found iteration {iteration}");
        assert_eq!(
            rust,
            rust_override(&output),
            "find fields iteration {iteration}"
        );

        // No configuration at all.
        let mut rust = rust_before;
        let rust_found = find(None, &mut rust);
        let mut output = COverride::default();
        let c_found = unsafe { oracle_find(ptr::null(), &input, &mut output) } != 0;
        assert_eq!(rust_found, c_found);
        assert_eq!(rust, rust_override(&output));

        // find_config with and without a configuration.
        let mut rust = rust_before;
        let rust_found = find_config(Some(&rust_config), &mut rust);
        let mut output = COverride::default();
        let c_found = unsafe { oracle_find_config(c_config.ptr, &input, &mut output) } != 0;
        assert_eq!(
            rust_found, c_found,
            "find_config found iteration {iteration}"
        );
        assert_eq!(
            rust,
            rust_override(&output),
            "find_config fields iteration {iteration}"
        );

        let mut rust = rust_before;
        let rust_found = find_config(None, &mut rust);
        assert!(!rust_found);
        let mut output = COverride::default();
        let c_found = unsafe { oracle_find_config(ptr::null(), &input, &mut output) } != 0;
        assert!(!c_found);
        assert_eq!(rust, rust_before);
        assert_eq!(output, input);

        // Save: both implementations must write the same section, and re-reading it must agree.
        saved_c.clear();
        saved_rust.clear();
        save(&mut saved_rust, &rust_before);
        unsafe { oracle_save(saved_c.ptr, &input) };
        let section = section_name(rust_before.id);
        for key in ["savetype", "hardware", "idleLoop"] {
            assert_eq!(
                saved_c.get(&section, key),
                saved_rust.get(section.as_bytes(), key).map(str::to_owned),
                "save {section}/{key} iteration {iteration}"
            );
        }

        let mut rust = Override::new(rust_before.id);
        let rust_found = find_config(Some(&saved_rust), &mut rust);
        let mut output = COverride::default();
        let c_found = unsafe {
            oracle_find_config(
                saved_c.ptr,
                &c_override(&Override::new(input.id)),
                &mut output,
            )
        } != 0;
        assert_eq!(
            rust_found, c_found,
            "saved find_config iteration {iteration}"
        );
        assert_eq!(
            rust,
            rust_override(&output),
            "saved find_config fields iteration {iteration}"
        );
    }
}

/// `apply` must produce an identical core state for arbitrary overrides and starting states.
#[test]
fn apply_differential() {
    let mut rng = Rng::new(0xD1B5_4A32_D192_ED03);
    let mut c_gba = CGba::new();
    for iteration in 0..1200u32 {
        let init = random_init(&mut rng);
        let id = random_id(&mut rng);
        let override_ = random_override(&mut rng, id);
        c_gba.init(&init);
        let mut rust_gba = TestGba::from_init(&init);

        unsafe { oracle_apply(c_gba.ptr, &c_override(&override_)) };
        apply(&mut rust_gba, &override_);

        assert_eq!(
            rust_gba.state(),
            c_gba.state(),
            "apply iteration {iteration}: override {override_:?} init {init:?}"
        );
    }
}

fn pokemon_crcs() -> &'static [u32] {
    &[
        0x4881F3F8, 0x8C4D3108, 0x1F1C08FB, 0x34C9DF89, 0xA3FDCCB1, 0xA0AEC80A, 0x1A81EEDF,
        0x3B2056E9, 0x5DC668F6, 0x73A72167, 0x84EE4776, 0x9F08064E, 0xBB640DF7, 0xDD88761C,
        0x61641576, 0xAEAC73E6, 0xF0815EE7,
    ]
}

fn make_rom(rng: &mut Rng, scenario: u32) -> Vec<u8> {
    let len = 0x200 + rng.below(0x400) as usize;
    let mut rom = vec![0u8; len];
    for byte in &mut rom {
        *byte = rng.u32() as u8;
    }
    // Keep the random fill from accidentally matching a Pokémon title or code.
    for byte in &mut rom[0xAC..0xB0] {
        *byte = b'A';
    }
    rom[0x108..0x11C].fill(b'A');

    match scenario {
        0 => {
            rom[0xAC..0xB0].copy_from_slice(b"BPRE");
        }
        1 => {
            rom[0x108..0x108 + 20].copy_from_slice(b"pokemon red version\0");
        }
        2 => {
            rom[0x108..0x108 + 24].copy_from_slice(b"pokemon emerald version\0");
        }
        3 => {
            rom[0xAC..0xB0].copy_from_slice(b"AXVE");
        }
        4 => {
            // Near miss: no terminating NUL inside the compared range.
            rom[0x108..0x108 + 20].copy_from_slice(b"pokemon red versionX");
        }
        5 => {
            rom[0xAC..0xB0].copy_from_slice(b"AXVX");
        }
        6 => {
            rom[0xAC..0xB0].copy_from_slice(b"FXYZ");
        }
        _ => {
            let id = random_id(rng);
            rom[0xAC..0xB0].copy_from_slice(&id);
        }
    }
    rom
}

/// `apply_defaults` must agree for every cartridge/header/Pokémon-hack/configuration path.
#[test]
fn apply_defaults_differential() {
    let mut rng = Rng::new(0xC0FF_EE00_1234_5678);
    let mut c_gba = CGba::new();
    let mut c_config = CConfig::new();
    let mut rust_config = IniConfig::new();

    for iteration in 0..1000u32 {
        let init = random_init(&mut rng);
        c_gba.init(&init);
        let mut rust_gba = TestGba::from_init(&init);

        let has_rom = rng.below(20) != 0;
        if has_rom {
            let scenario = rng.below(8);
            let rom = make_rom(&mut rng, scenario);
            let crc = if rng.below(3) == 0 {
                *rng.pick(pokemon_crcs())
            } else {
                rng.u32()
            };
            let unl = match rng.below(6) {
                0 => UnlCartType::Vfame,
                1 => UnlCartType::Multicart,
                _ => UnlCartType::None,
            };
            c_gba.set_rom(Some(&rom));
            c_gba.set_crc(crc);
            c_gba.set_unl(unl);
            rust_gba.set_rom(Some(rom));
            rust_gba.crc = crc;
            rust_gba.unl = unl;
        } else {
            c_gba.set_rom(None);
            rust_gba.set_rom(None);
        }

        c_config.clear();
        rust_config.clear();
        let use_config = rng.below(2) == 0;
        if use_config {
            let mut sections = vec![section_name(*rng.pick(&shipped_ids()))];
            // Cover the ROM's own section too, read from the Rust side's copy.
            if let Some(rom) = rust_gba.rom()
                && rom.len() >= 0xB0
            {
                let mut id = [0u8; 4];
                id.copy_from_slice(&rom[0xAC..0xB0]);
                let section = section_name(id);
                if !sections.contains(&section) {
                    sections.push(section);
                }
            }
            fill_configs(&mut rng, &mut c_config, &mut rust_config, &sections);
        }

        unsafe {
            oracle_apply_defaults(
                c_gba.ptr,
                if use_config {
                    c_config.ptr
                } else {
                    ptr::null()
                },
            )
        };
        apply_defaults(
            &mut rust_gba,
            if use_config { Some(&rust_config) } else { None },
        );

        assert_eq!(
            rust_gba.state(),
            c_gba.state(),
            "apply_defaults iteration {iteration}: init {init:?}"
        );
    }
}

/// The INI loader must match the inih-based `ConfigurationReadVFile` for comments, whitespace,
/// BOMs, continuations, duplicates, long lines and malformed input.
#[test]
fn ini_parser_differential() {
    let mut rng = Rng::new(0x0BAD_CAFE_DEAD_BEEF);
    let mut rust_config = IniConfig::new();
    let mut c_config = CConfig::new();

    let sections = [
        "override.ABCD",
        "override.FXYZ",
        "override.BPRE",
        "other",
        "",
        "Overrides",
        "override.2GBP",
    ];
    let keys = ["savetype", "hardware", "idleLoop", "foo", "bar", ""];
    let values = [
        "SRAM",
        "flash1m",
        "0x1F",
        "8038810",
        "hello world",
        "a;b",
        "a ; b",
        "x=y",
        "x:y",
        "  spaced  ",
        "#hash",
        "trailing\t",
        "",
        "0xFFFFFFFF",
        "-1",
    ];

    for iteration in 0..800u32 {
        let mut text = String::new();
        if rng.below(4) == 0 {
            // Keep the first line comfortably longer than the three BOM bytes.
            text.push('\u{feff}');
        }
        let line_count = 1 + rng.below(24);
        for _ in 0..line_count {
            match rng.below(11) {
                0 => text.push_str("; comment\n"),
                1 => text.push_str("# comment\r\n"),
                2 => text.push('\n'),
                3 => {
                    let section = rng.pick(&sections);
                    text.push_str(&format!("[{section}]\n"));
                }
                4 => {
                    let section = rng.pick(&sections);
                    text.push_str(&format!(" [ {section} ] ; trailing\n"));
                }
                5 => {
                    // Continuation of the previous key, possibly with no previous key yet.
                    let value = rng.pick(&values);
                    text.push_str(&format!("    {value}\n"));
                }
                6 => text.push_str("missing separator\n"),
                7 => {
                    let key = rng.pick(&keys);
                    let value = rng.pick(&values);
                    let separator = if rng.boolean() { '=' } else { ':' };
                    text.push_str(&format!("{key}{separator}{value}\n"));
                }
                8 => {
                    let key = rng.pick(&keys);
                    let value = rng.pick(&values);
                    text.push_str(&format!("  {key}  =  {value}  \n"));
                }
                9 => {
                    let key = rng.pick(&keys);
                    let value = rng.pick(&values);
                    text.push_str(&format!("{key}={value};inline\n"));
                }
                _ => {
                    // Split across the 199-byte read chunk boundary.
                    let key = rng.pick(&keys);
                    let padding = "a".repeat(230);
                    text.push_str(&format!("{key}={padding}\n"));
                }
            }
        }

        let rust_ok = rust_config.parse(&text);
        let c_ok = c_config.parse(&text);
        assert_eq!(
            rust_ok, c_ok,
            "parse status iteration {iteration}: {text:?}"
        );

        for section in sections {
            for key in keys {
                assert_eq!(
                    c_config.get(section, key),
                    rust_config.get(section.as_bytes(), key).map(str::to_owned),
                    "iteration {iteration} section {section:?} key {key:?}\n{text:?}"
                );
            }
        }
    }

    // Explicitly malformed fixtures: parsing fails, partial contents still match.
    for text in [
        "missing separator\n",
        "[unterminated\n",
        "[a] ; comment ]\n",
        "key=value\nbroken line\nkey2=value2\n",
    ] {
        assert_eq!(rust_config.parse(text), c_config.parse(text));
    }
}

/// Pokémon ROM hacks are keyed by CRC32: known checksums fall through to the normal table path,
/// unknown ones get the FLASH1M + RTC + VBA-compat defaults.
#[test]
fn apply_defaults_pokemon_crc_differential() {
    let mut rng = Rng::new(0x51ED_270B_2C1B_3E45);
    let mut c_gba = CGba::new();
    let mut rom = vec![0u8; 0x400];
    rom[0x108..0x108 + 20].copy_from_slice(b"pokemon red version\0");
    rom[0xAC..0xB0].copy_from_slice(b"BPRE");

    let unknown = 0x1234_5678;
    for (index, &crc) in pokemon_crcs().iter().chain([unknown].iter()).enumerate() {
        let known = index < pokemon_crcs().len();
        let init = random_init(&mut rng);
        c_gba.init(&init);
        c_gba.set_rom(Some(&rom));
        c_gba.set_crc(crc);
        c_gba.set_unl(UnlCartType::None);

        let mut rust = TestGba::from_init(&init);
        rust.set_rom(Some(rom.clone()));
        rust.crc = crc;
        rust.unl = UnlCartType::None;

        unsafe { oracle_apply_defaults(c_gba.ptr, ptr::null()) };
        apply_defaults(&mut rust, None);

        let state = rust.state();
        assert_eq!(state, c_gba.state(), "pokemon crc {crc:#010X}");
        if known {
            assert_eq!(state.rtc_reads, 0, "known CRC {crc:#010X}");
            assert_eq!(state.devices & HW_RTC as u32, 0);
            assert_eq!(state.vba_bug_compat, 0);
            assert_eq!(state.savedata_type, SaveType::Flash1m as i32);
        } else {
            assert_eq!(state.rtc_reads, 1, "unknown CRC {crc:#010X}");
            assert_eq!(state.devices & HW_RTC as u32, HW_RTC as u32);
            assert_eq!(state.vba_bug_compat, 1);
            assert_eq!(state.savedata_type, SaveType::Flash1m as i32);
        }
    }
}
