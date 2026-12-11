//! Differential tests against `src/core/core.c` and `src/core/serialize.c`.
//!
//! The C original is compiled into the test binary by `build.rs` with a fake core whose
//! function table is instrumented by `tests/support/oracle.c`. The Rust side implements the
//! same [`Core`] trait and compares return values, option/config state and raw bytes.

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use core_config::{CoreConfig, CoreOptions};
use core_core::{
    Core, CoreFilter, CoreMemoryBlock, CoreRegisterInfo, CoreRegistry, M_CORE_MEMORY_MAPPED,
    M_CORE_MEMORY_READ, M_CORE_MEMORY_VIRTUAL, M_CORE_MEMORY_WRITE, Platform, RegisterType,
    RtcSourceState, SAVESTATE_CHEATS, SAVESTATE_RTC, SAVESTATE_SAVEDATA, calculate_framerate_ratio,
    get_memory_block, get_memory_block_info, get_memory_block_masked, get_register_info,
    init_config, load_file, load_foreign_config, load_save_file, load_state_named, preload_file,
    save_state_named, set_rtc, take_screenshot_vf,
};
use core_interface::RtcCustom;
use mgba_util::vfs::{MemoryFile, VFile};
use serialize::StateExtdata;

#[repr(C)]
#[derive(Debug)]
struct OracleConfigResult {
    audio_buffers: usize,
    fps_target_bits: u32,
    log_level: i32,
    width: i32,
    load_config_called: i32,
    load_config_sample_rate: u32,
    audio_buffer_set: usize,
    bios: [c_char; 64],
    cheat_autosave: [c_char; 32],
    cheat_autoload: [c_char; 32],
    save_player_id: [c_char; 32],
}

impl Default for OracleConfigResult {
    fn default() -> Self {
        Self {
            audio_buffers: 0,
            fps_target_bits: 0,
            log_level: 0,
            width: 0,
            load_config_called: 0,
            load_config_sample_rate: 0,
            audio_buffer_set: 0,
            bios: [0; 64],
            cheat_autosave: [0; 32],
            cheat_autoload: [0; 32],
            save_player_id: [0; 32],
        }
    }
}

unsafe extern "C" {
    fn oracle_core_new(platform: i32) -> *mut c_void;
    fn oracle_core_free(handle: *mut c_void);
    fn oracle_core_init_config(handle: *mut c_void, port: *const c_char);
    fn oracle_config_set_int(handle: *mut c_void, key: *const c_char, value: i32);
    fn oracle_config_table_value(
        handle: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        out: *mut c_char,
        capacity: i32,
    ) -> i32;
    fn oracle_load_foreign_config(
        handle: *mut c_void,
        keys: *const *const c_char,
        values: *const *const c_char,
        n: i32,
        out: *mut OracleConfigResult,
    );
    fn oracle_mem_block_copy(
        handle: *mut c_void,
        start: u32,
        mask: u32,
        out: *mut u8,
        cap: u32,
        size_out: *mut u32,
    ) -> i32;
    fn oracle_mem_block_info(
        handle: *mut c_void,
        address: u32,
        id: *mut u32,
        start: *mut u32,
        size: *mut u32,
        flags: *mut u32,
    ) -> i32;
    fn oracle_register_lookup(
        handle: *mut c_void,
        name: *const c_char,
        width: *mut u32,
        mask: *mut u32,
        type_out: *mut i32,
    ) -> i32;
    fn oracle_register_alias_count(handle: *mut c_void, name: *const c_char) -> i32;
    fn oracle_register_alias(
        handle: *mut c_void,
        name: *const c_char,
        index: i32,
        out: *mut c_char,
        capacity: i32,
    ) -> i32;
    fn oracle_core_set_timing(handle: *mut c_void, frequency: i32, frame_cycles: i32);
    fn oracle_framerate_ratio(handle: *mut c_void, desired: f64) -> f64;
    fn oracle_set_rtc(handle: *mut c_void, source: *mut c_void);
    fn oracle_rtc_override(handle: *mut c_void) -> i32;
    fn oracle_rtc_custom_is(handle: *mut c_void, source: *mut c_void) -> i32;
    fn oracle_take_screenshot_vf(handle: *mut c_void, size_out: *mut u32) -> i32;
    fn oracle_find_vf(data: *const u8, size: u32) -> i32;
    fn oracle_is_compatible(data: *const u8, size: u32) -> i32;
    fn oracle_create(platform: i32) -> i32;
    fn oracle_find_path(path: *const c_char) -> i32;
    fn oracle_load_file(handle: *mut c_void, path: *const c_char) -> i32;
    fn oracle_preload_file(handle: *mut c_void, path: *const c_char) -> i32;
    fn oracle_load_save_file(handle: *mut c_void, path: *const c_char, temporary: i32) -> i32;
    fn oracle_core_loaded_kind(handle: *mut c_void) -> i32;
    fn oracle_core_loaded_size(handle: *mut c_void) -> u32;
    fn oracle_core_loaded_bytes(handle: *mut c_void, out: *mut u8, cap: u32) -> u32;
    fn oracle_core_unloaded(handle: *mut c_void) -> i32;
    fn oracle_core_set_state(handle: *mut c_void, data: *const u8, size: u32);
    fn oracle_core_set_load_state_result(handle: *mut c_void, result: i32);
    fn oracle_core_get_state(handle: *mut c_void, out: *mut u8, cap: u32) -> u32;
    fn oracle_core_extra_flags(handle: *mut c_void) -> i32;
    fn oracle_save_state_named(
        handle: *mut c_void,
        flags: i32,
        out: *mut u8,
        cap: u32,
        size_out: *mut u32,
    ) -> i32;
    fn oracle_load_state_named(handle: *mut c_void, flags: i32, data: *const u8, size: u32) -> i32;
}

fn c_string(value: &str) -> CString {
    CString::new(value).expect("no NUL in test string")
}

fn c_string_value<const N: usize>(value: &[c_char; N]) -> String {
    unsafe { CStr::from_ptr(value.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// The Rust mirror of the oracle's fake core.
struct FakeCore {
    platform: Platform,
    config: CoreConfig,
    options: CoreOptions,
    rtc: RtcSourceState,
    memory: Vec<u8>,
    blocks: Vec<CoreMemoryBlock>,
    registers: Vec<CoreRegisterInfo>,
    frequency: i32,
    frame_cycles: i32,
    audio_buffer_set: usize,
    load_config_called: bool,
    load_config_sample_rate: u32,
    loaded: Vec<u8>,
    loaded_kind: u8,
    load_rom_result: bool,
    unloaded: bool,
    state: Vec<u8>,
    load_state_result: bool,
    extra_saved: bool,
    extra_loaded: bool,
}

impl FakeCore {
    fn new(platform: Platform) -> Self {
        let options = CoreOptions {
            width: 123,
            log_level: 7,
            ..CoreOptions::default()
        };
        Self {
            platform,
            config: CoreConfig::new(None),
            options,
            rtc: RtcSourceState::default(),
            memory: (0..0x100).map(|i| (i * 7 + 3) as u8).collect(),
            blocks: vec![
                CoreMemoryBlock {
                    id: 0,
                    internal_name: "bios".to_owned(),
                    short_name: "BIOS".to_owned(),
                    long_name: "BIOS block".to_owned(),
                    start: 0x10,
                    end: 0x30,
                    size: 0x20,
                    flags: M_CORE_MEMORY_READ | M_CORE_MEMORY_WRITE | M_CORE_MEMORY_MAPPED,
                    max_segment: 0,
                    segment_start: 0,
                },
                CoreMemoryBlock {
                    id: 1,
                    internal_name: "wram".to_owned(),
                    short_name: "WRAM".to_owned(),
                    long_name: "Work RAM".to_owned(),
                    start: 0x40,
                    end: 0x60,
                    size: 0x20,
                    flags: M_CORE_MEMORY_READ | M_CORE_MEMORY_MAPPED | M_CORE_MEMORY_VIRTUAL,
                    max_segment: 0,
                    segment_start: 0,
                },
                CoreMemoryBlock {
                    id: 2,
                    internal_name: "rom".to_owned(),
                    short_name: "ROM".to_owned(),
                    long_name: "Read-only block".to_owned(),
                    start: 0x80,
                    end: 0xA0,
                    size: 0x20,
                    flags: M_CORE_MEMORY_READ,
                    max_segment: 0,
                    segment_start: 0,
                },
            ],
            registers: vec![
                CoreRegisterInfo {
                    name: "r0".to_owned(),
                    aliases: vec!["zero".to_owned(), "z0".to_owned()],
                    width: 32,
                    mask: 0xFFFF_FFFF,
                    r#type: RegisterType::Gpr,
                },
                CoreRegisterInfo {
                    name: "pc".to_owned(),
                    aliases: Vec::new(),
                    width: 32,
                    mask: 0xFFFF_FFFE,
                    r#type: RegisterType::Gpr,
                },
            ],
            frequency: 0x40_0000,
            frame_cycles: 280_896,
            audio_buffer_set: 0,
            load_config_called: false,
            load_config_sample_rate: 0,
            loaded: Vec::new(),
            loaded_kind: 0,
            load_rom_result: true,
            unloaded: false,
            state: Vec::new(),
            load_state_result: false,
            extra_saved: false,
            extra_loaded: false,
        }
    }

    fn read_all(vf: &mut dyn VFile, cap: usize) -> Vec<u8> {
        let mut data = Vec::new();
        let mut buffer = [0u8; 64];
        let _ = vf.seek(SeekFrom::Start(0));
        while let Ok(read) = vf.read(&mut buffer) {
            if read == 0 || data.len() >= cap {
                break;
            }
            let n = read.min(cap - data.len());
            data.extend_from_slice(&buffer[..n]);
            if n < read {
                break;
            }
        }
        data
    }
}

impl Core for FakeCore {
    fn platform(&self) -> Platform {
        self.platform
    }

    fn config(&self) -> &CoreConfig {
        &self.config
    }

    fn config_mut(&mut self) -> &mut CoreConfig {
        &mut self.config
    }

    fn options(&self) -> &CoreOptions {
        &self.options
    }

    fn options_mut(&mut self) -> &mut CoreOptions {
        &mut self.options
    }

    fn rtc(&mut self) -> &mut RtcSourceState {
        &mut self.rtc
    }

    fn set_audio_buffer_size(&mut self, samples: usize) {
        self.audio_buffer_set = samples;
    }

    fn load_config(&mut self, config: &CoreConfig) {
        self.load_config_called = true;
        self.load_config_sample_rate = config.get_uint_value("sampleRate").unwrap_or(0);
    }

    fn is_rom(&mut self, vf: &mut dyn VFile) -> bool {
        let mut buffer = [0u8; 3];
        if vf.seek(SeekFrom::Start(0)).is_err() {
            return false;
        }
        if vf.read(&mut buffer).ok() != Some(3) {
            return false;
        }
        &buffer == b"GBA" || &buffer == b"GB!"
    }

    fn load_rom(&mut self, mut vf: Box<dyn VFile>) -> bool {
        self.loaded_kind = 1;
        self.loaded = Self::read_all(vf.as_mut(), 64);
        self.load_rom_result
    }

    fn unload_rom(&mut self) {
        self.unloaded = true;
    }

    fn load_save(&mut self, _vf: Box<dyn VFile>) -> bool {
        self.loaded_kind = 2;
        true
    }

    fn load_temporary_save(&mut self, _vf: Box<dyn VFile>) -> bool {
        self.loaded_kind = 3;
        true
    }

    fn list_memory_blocks(&self) -> &[CoreMemoryBlock] {
        &self.blocks
    }

    fn memory_block(&mut self, id: usize) -> Option<&mut [u8]> {
        let block = self.blocks.get(id)?.clone();
        let start = block.start as usize;
        let end = start + block.size as usize;
        self.memory.get_mut(start..end)
    }

    fn list_registers(&self) -> &[CoreRegisterInfo] {
        &self.registers
    }

    fn frequency(&self) -> i32 {
        self.frequency
    }

    fn frame_cycles(&self) -> i32 {
        self.frame_cycles
    }

    fn state_size(&self) -> usize {
        self.state.len()
    }

    fn save_state(&mut self, state: &mut [u8]) {
        let n = state.len().min(self.state.len());
        state[..n].copy_from_slice(&self.state[..n]);
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        let n = state.len().min(self.state.len());
        self.state[..n].copy_from_slice(&state[..n]);
        self.load_state_result
    }

    fn save_extra_state(&mut self, _extdata: &mut StateExtdata) {
        self.extra_saved = true;
    }

    fn load_extra_state(&mut self, _extdata: &StateExtdata) {
        self.extra_loaded = true;
    }
}

struct MarkerFilter {
    platform: Platform,
    magic: &'static [u8],
}

impl CoreFilter for MarkerFilter {
    fn platform(&self) -> Platform {
        self.platform
    }

    fn is_rom(&self, vf: &mut dyn VFile) -> bool {
        let mut buffer = [0u8; 3];
        if vf.seek(SeekFrom::Start(0)).is_err() {
            return false;
        }
        if vf.read(&mut buffer).ok() != Some(3) {
            return false;
        }
        &buffer[..] == self.magic
    }

    fn create(&self) -> Box<dyn Core> {
        Box::new(FakeCore::new(self.platform))
    }
}

fn registry() -> CoreRegistry {
    let mut registry = CoreRegistry::new();
    registry.register(Box::new(MarkerFilter {
        platform: Platform::Gba,
        magic: b"GBA",
    }));
    registry.register(Box::new(MarkerFilter {
        platform: Platform::Gb,
        magic: b"GB!",
    }));
    registry
}

fn vf_bytes(bytes: &[u8]) -> MemoryFile {
    MemoryFile::from_bytes(bytes)
}

fn core_code(core: Option<Box<dyn Core>>) -> i32 {
    match core.map(|core| core.platform()) {
        Some(Platform::Gba) => 1,
        Some(Platform::Gb) => 2,
        Some(Platform::None) => 3,
        None => 0,
    }
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_path(tag: &str) -> PathBuf {
    let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "mgba-core-core-{}-{tag}-{id}.bin",
        std::process::id()
    ))
}

#[test]
fn find_vf_and_create_dispatch() {
    let registrations = registry();
    let samples: &[&[u8]] = &[
        b"GBA0123", b"GB!456", b"", b"GB", b"GBA", b"XYZ", b"GB!", b"GBC",
    ];

    for sample in samples {
        let c = unsafe { oracle_find_vf(sample.as_ptr(), sample.len() as u32) };
        let mut file = vf_bytes(sample);
        let rust = core_code(registrations.find_vf(&mut file));
        assert_eq!(c, rust, "find_vf for {sample:?}");

        let c = unsafe { oracle_is_compatible(sample.as_ptr(), sample.len() as u32) };
        let mut file = vf_bytes(sample);
        let rust = match registrations.is_compatible(&mut file) {
            Platform::None => -1,
            Platform::Gba => 0,
            Platform::Gb => 1,
        };
        assert_eq!(c, rust, "is_compatible for {sample:?}");
    }

    for platform in [-1i32, 0, 1, 2] {
        let c = unsafe { oracle_create(platform) };
        let rust = match platform {
            -1 => core_code(registrations.create(Platform::None)),
            0 => core_code(registrations.create(Platform::Gba)),
            1 => core_code(registrations.create(Platform::Gb)),
            // No enum value matches an unknown platform, so C walks off the table.
            _ => 0,
        };
        assert_eq!(c, rust, "create for {platform}");
    }

    for (tag, content) in [
        ("gba", b"GBA\x01\x02\x03".as_slice()),
        ("gb", b"GB!\x04".as_slice()),
        ("none", b"nope".as_slice()),
    ] {
        let path = temp_path(tag);
        fs::write(&path, content).expect("write temp ROM");
        let c_path = c_string(path.to_str().expect("utf-8 temp path"));
        let c = unsafe { oracle_find_path(c_path.as_ptr()) };
        let rust = core_code(registrations.find_path(&path));
        assert_eq!(c, rust, "find_path for {tag}");
        fs::remove_file(path).ok();
    }
}

#[test]
fn init_config_writes_the_port_section() {
    let c_core = unsafe { oracle_core_new(0) };
    let c_port = c_string("portx");
    unsafe { oracle_core_init_config(c_core, c_port.as_ptr()) };
    let key = c_string("probe");
    unsafe { oracle_config_set_int(c_core, key.as_ptr(), 42) };
    let section = c_string("ports.portx");
    let mut buffer = [0 as c_char; 16];
    let length = unsafe {
        oracle_config_table_value(
            c_core,
            section.as_ptr(),
            key.as_ptr(),
            buffer.as_mut_ptr(),
            16,
        )
    };
    assert_eq!(length, 2);
    assert_eq!(c_string_value(&buffer), "42");

    let mut core = FakeCore::new(Platform::Gba);
    init_config(&mut core, Some("portx"));
    core.config_mut().set_int_value("probe", 42);
    assert_eq!(
        core.config()
            .configuration()
            .get(Some("ports.portx"), "probe"),
        Some("42")
    );

    unsafe { oracle_core_free(c_core) };
}

#[test]
fn foreign_config_maps_options_and_copies_keys() {
    let c_core_original = unsafe { oracle_core_new(0) };
    let keys = [
        "audioBuffers",
        "sampleRate",
        "fpsTarget",
        "bios",
        "useBios",
        "logLevel",
        "width",
        "cheatAutosave",
        "cheatAutoload",
        "savePlayerId",
    ];
    let values = [
        "32",
        "48000",
        "59.7",
        "gba_bios.bin",
        "1",
        "3",
        "640",
        "0",
        "1",
        "2",
    ];
    let c_keys: Vec<CString> = keys.iter().map(|key| c_string(key)).collect();
    let c_values: Vec<CString> = values.iter().map(|value| c_string(value)).collect();
    let key_ptrs: Vec<*const c_char> = c_keys.iter().map(|key| key.as_ptr()).collect();
    let value_ptrs: Vec<*const c_char> = c_values.iter().map(|value| value.as_ptr()).collect();
    let mut c_result = OracleConfigResult::default();
    unsafe {
        oracle_load_foreign_config(
            c_core_original,
            key_ptrs.as_ptr(),
            value_ptrs.as_ptr(),
            keys.len() as i32,
            &mut c_result,
        )
    };

    let mut core = FakeCore::new(Platform::Gba);
    let mut source = CoreConfig::new(None);
    for (key, value) in keys.iter().zip(values) {
        source.set_value(key, Some(value));
    }
    load_foreign_config(&mut core, &source);

    assert_eq!(c_result.audio_buffers, 32);
    assert_eq!(core.options().audio_buffers, 32);
    assert_eq!(c_result.fps_target_bits, 59.7f32.to_bits());
    assert_eq!(core.options().fps_target, 59.7);
    assert_eq!(c_result.log_level, 3);
    assert_eq!(core.options().log_level, 3);
    assert_eq!(c_result.width, 640);
    assert_eq!(core.options().width, 640);
    assert_eq!(c_result.load_config_called, 1);
    assert!(core.load_config_called);
    assert_eq!(c_result.load_config_sample_rate, 48000);
    assert_eq!(core.load_config_sample_rate, 48000);
    assert_eq!(c_result.audio_buffer_set, 32);
    assert_eq!(core.audio_buffer_set, 32);
    assert_eq!(c_string_value(&c_result.bios), "gba_bios.bin");
    assert_eq!(core.options().bios.as_deref(), Some("gba_bios.bin"));
    assert_eq!(c_string_value(&c_result.cheat_autosave), "0");
    assert_eq!(core.config().get_value("cheatAutosave"), Some("0"));
    assert_eq!(c_string_value(&c_result.cheat_autoload), "1");
    assert_eq!(core.config().get_value("cheatAutoload"), Some("1"));
    assert_eq!(c_string_value(&c_result.save_player_id), "2");
    assert_eq!(core.config().get_value("savePlayerId"), Some("2"));

    // A zero audioBuffers skips setAudioBufferSize, and keys absent from the source are not
    // copied into the core's configuration.
    let c_core = unsafe { oracle_core_new(0) };
    let c_keys: Vec<CString> = ["audioBuffers", "sampleRate"]
        .iter()
        .map(|key| c_string(key))
        .collect();
    let c_values: Vec<CString> = ["0", "44100"].iter().map(|value| c_string(value)).collect();
    let key_ptrs: Vec<*const c_char> = c_keys.iter().map(|key| key.as_ptr()).collect();
    let value_ptrs: Vec<*const c_char> = c_values.iter().map(|value| value.as_ptr()).collect();
    let mut c_result = OracleConfigResult::default();
    unsafe {
        oracle_load_foreign_config(
            c_core,
            key_ptrs.as_ptr(),
            value_ptrs.as_ptr(),
            2,
            &mut c_result,
        )
    };

    let mut core = FakeCore::new(Platform::Gba);
    let mut source = CoreConfig::new(None);
    source.set_value("audioBuffers", Some("0"));
    source.set_value("sampleRate", Some("44100"));
    load_foreign_config(&mut core, &source);
    assert_eq!(c_result.audio_buffers, 0);
    assert_eq!(c_result.audio_buffer_set, 0);
    assert_eq!(core.options().audio_buffers, 0);
    assert_eq!(core.audio_buffer_set, 0);
    assert_eq!(c_result.load_config_sample_rate, 44100);
    assert_eq!(core.load_config_sample_rate, 44100);
    assert_eq!(c_string_value(&c_result.cheat_autosave), "");
    assert_eq!(core.config().get_value("cheatAutosave"), None);
    assert_eq!(core.options().width, 123);
    assert_eq!(core.options().log_level, 7);

    unsafe { oracle_core_free(c_core) };
    unsafe { oracle_core_free(c_core_original) };
}

#[test]
fn memory_blocks_match() {
    let c_core = unsafe { oracle_core_new(0) };
    let mut core = FakeCore::new(Platform::Gba);
    let mut c_buffer = [0u8; 64];
    let cases = [
        (0x10u32, M_CORE_MEMORY_MAPPED),
        (0x18, M_CORE_MEMORY_MAPPED),
        (0x2F, M_CORE_MEMORY_MAPPED),
        (0x30, M_CORE_MEMORY_MAPPED),
        (0x10, M_CORE_MEMORY_WRITE),
        (0x10, M_CORE_MEMORY_VIRTUAL),
        (0x45, M_CORE_MEMORY_MAPPED),
        (0x45, M_CORE_MEMORY_WRITE),
        (0x80, M_CORE_MEMORY_MAPPED),
        (0xFF, M_CORE_MEMORY_MAPPED),
        (0, M_CORE_MEMORY_MAPPED),
    ];

    for (start, mask) in cases {
        let mut c_size = 0u32;
        let c_ok = unsafe {
            oracle_mem_block_copy(
                c_core,
                start,
                mask,
                c_buffer.as_mut_ptr(),
                c_buffer.len() as u32,
                &mut c_size,
            )
        };
        let mut size = 0usize;
        let rust = get_memory_block_masked(&mut core, start, &mut size, mask);
        assert_eq!(
            c_ok,
            i32::from(rust.is_some()),
            "block presence at {start:#x}"
        );
        assert_eq!(c_size as usize, size, "block size at {start:#x}");
        if let Some(rust) = rust {
            assert_eq!(&c_buffer[..size], rust, "block bytes at {start:#x}");
        }
    }

    let mut size = 0usize;
    assert_eq!(
        get_memory_block(&mut core, 0x18, &mut size).map(|data| data.len()),
        Some(0x18)
    );
    let mut c_size = 0u32;
    let c_ok = unsafe {
        oracle_mem_block_copy(
            c_core,
            0x18,
            M_CORE_MEMORY_MAPPED,
            c_buffer.as_mut_ptr(),
            c_buffer.len() as u32,
            &mut c_size,
        )
    };
    assert_eq!(c_ok, 1);
    assert_eq!(c_size, 0x18);

    for address in [0x10u32, 0x18, 0x2F, 0x30, 0x40, 0x45, 0x80, 0xFF, 0] {
        let mut id = 0u32;
        let mut start = 0u32;
        let mut size = 0u32;
        let mut flags = 0u32;
        let c_ok = unsafe {
            oracle_mem_block_info(c_core, address, &mut id, &mut start, &mut size, &mut flags)
        };
        let rust = get_memory_block_info(&core, address);
        assert_eq!(
            c_ok,
            i32::from(rust.is_some()),
            "info presence at {address:#x}"
        );
        if let Some(rust) = rust {
            assert_eq!(id as usize, rust.id);
            assert_eq!(start, rust.start);
            assert_eq!(size, rust.size);
            assert_eq!(flags, rust.flags);
        }
    }

    unsafe { oracle_core_free(c_core) };
}

#[test]
fn registers_match() {
    let c_core = unsafe { oracle_core_new(0) };
    let core = FakeCore::new(Platform::Gba);

    for name in ["r0", "pc", "sp", "R0", ""] {
        let c_name = c_string(name);
        let mut width = 0u32;
        let mut mask = 0u32;
        let mut c_type = 0i32;
        let c_ok = unsafe {
            oracle_register_lookup(c_core, c_name.as_ptr(), &mut width, &mut mask, &mut c_type)
        };
        let rust = get_register_info(&core, name);
        assert_eq!(c_ok, i32::from(rust.is_some()), "lookup {name:?}");
        if let Some(rust) = rust {
            assert_eq!(width, rust.width);
            assert_eq!(mask, rust.mask);
            assert_eq!(c_type, rust.r#type as i32);
        }

        let c_count = unsafe { oracle_register_alias_count(c_core, c_name.as_ptr()) };
        let rust_count = rust.map_or(0, |info| info.aliases.len());
        assert_eq!(c_count as usize, rust_count, "alias count for {name:?}");
        for index in 0..rust_count {
            let mut buffer = [0 as c_char; 16];
            let length = unsafe {
                oracle_register_alias(
                    c_core,
                    c_name.as_ptr(),
                    index as i32,
                    buffer.as_mut_ptr(),
                    16,
                )
            };
            assert_eq!(length as usize, rust.unwrap().aliases[index].len());
            assert_eq!(c_string_value(&buffer), rust.unwrap().aliases[index]);
        }
    }

    unsafe { oracle_core_free(c_core) };
}

#[test]
fn framerate_ratio_matches() {
    let c_core = unsafe { oracle_core_new(0) };

    for (frequency, cycles, desired) in [
        (0x40_0000, 280_896, 60.0f64),
        (0x40_0000, 280_896, 59.7275005696),
        (0x40_0000, 123_456, 30.0),
        (1, 1, 1.0),
        (i32::MAX, 1, 1.0),
        (0x400000, 0, 60.0),
        (-1, 7, 12.5),
    ] {
        unsafe { oracle_core_set_timing(c_core, frequency, cycles) };
        let mut core = FakeCore::new(Platform::Gba);
        core.frequency = frequency;
        core.frame_cycles = cycles;
        let c = unsafe { oracle_framerate_ratio(c_core, desired) };
        let rust = calculate_framerate_ratio(&core, desired);
        assert_eq!(
            c.to_bits(),
            rust.to_bits(),
            "ratio for {frequency:#x}/{cycles}/{desired}"
        );
    }

    unsafe { oracle_core_free(c_core) };
}

struct DummyRtc;

impl RtcCustom for DummyRtc {}

#[test]
fn set_rtc_marks_the_custom_override() {
    let c_core = unsafe { oracle_core_new(0) };
    let sentinel = 0x1234usize as *mut c_void;
    unsafe { oracle_set_rtc(c_core, sentinel) };
    assert_eq!(unsafe { oracle_rtc_override(c_core) }, 0x1000);
    assert_eq!(unsafe { oracle_rtc_custom_is(c_core, sentinel) }, 1);

    unsafe { oracle_set_rtc(c_core, std::ptr::null_mut()) };
    assert_eq!(unsafe { oracle_rtc_override(c_core) }, 0x1000);
    assert_eq!(
        unsafe { oracle_rtc_custom_is(c_core, std::ptr::null_mut()) },
        1
    );

    let mut core = FakeCore::new(Platform::Gba);
    set_rtc(&mut core, Some(Box::new(DummyRtc)));
    assert_eq!(
        core.rtc.r#override,
        core_interface::RtcOverride::Custom(0x1000)
    );
    assert!(core.rtc.custom.is_some());
    set_rtc(&mut core, None);
    assert_eq!(
        core.rtc.r#override,
        core_interface::RtcOverride::Custom(0x1000)
    );
    assert!(core.rtc.custom.is_none());

    unsafe { oracle_core_free(c_core) };
}

#[test]
fn screenshot_vf_matches_the_no_png_build() {
    let c_core = unsafe { oracle_core_new(0) };
    let mut c_size = 0u32;
    let c = unsafe { oracle_take_screenshot_vf(c_core, &mut c_size) };

    let mut core = FakeCore::new(Platform::Gba);
    let mut vf = MemoryFile::new();
    let rust = take_screenshot_vf(&mut core, &mut vf);
    assert_eq!(c, i32::from(rust));
    assert_eq!(c, 0);
    assert_eq!(c_size, 0);
    assert!(vf.as_slice().is_empty());

    unsafe { oracle_core_free(c_core) };
}

#[test]
fn rom_and_save_loading_matches() {
    let c_core = unsafe { oracle_core_new(0) };
    let content = b"GBA\x01\x02\x03\x04";
    let path = temp_path("load");
    fs::write(&path, content).expect("write ROM");

    let mut core = FakeCore::new(Platform::Gba);
    let c_path = c_string(path.to_str().expect("utf-8 path"));
    let c = unsafe { oracle_load_file(c_core, c_path.as_ptr()) };
    let rust = load_file(&mut core, &path);
    assert_eq!(c, 1);
    assert!(rust);
    assert_eq!(unsafe { oracle_core_loaded_kind(c_core) }, 1);
    assert_eq!(core.loaded_kind, 1);
    assert_eq!(
        unsafe { oracle_core_loaded_size(c_core) },
        content.len() as u32
    );
    assert_eq!(core.loaded, content);
    assert_eq!(unsafe { oracle_core_unloaded(c_core) }, 1);
    assert!(core.unloaded);

    let c_core = unsafe { oracle_core_new(0) };
    let mut core = FakeCore::new(Platform::Gba);
    let c = unsafe { oracle_preload_file(c_core, c_path.as_ptr()) };
    let rust = preload_file(&mut core, &path, None);
    assert_eq!(c, 1);
    assert!(rust);
    assert_eq!(core.loaded_kind, 1);
    assert_eq!(core.loaded, content);
    let mut c_buffer = [0u8; 64];
    let c_size = unsafe { oracle_core_loaded_bytes(c_core, c_buffer.as_mut_ptr(), 64) };
    assert_eq!(c_size as usize, core.loaded.len());
    assert_eq!(&c_buffer[..core.loaded.len()], core.loaded.as_slice());
    unsafe { oracle_core_free(c_core) };

    let bad = temp_path("bad");
    fs::write(&bad, b"nope").expect("write bad ROM");
    let c_core = unsafe { oracle_core_new(0) };
    let mut core = FakeCore::new(Platform::Gba);
    let c_bad = c_string(bad.to_str().expect("utf-8 path"));
    let c = unsafe { oracle_load_file(c_core, c_bad.as_ptr()) };
    let rust = load_file(&mut core, &bad);
    assert_eq!(c, 0);
    assert!(!rust);
    assert_eq!(core.loaded_kind, 0);
    assert_eq!(unsafe { oracle_core_loaded_kind(c_core) }, 0);
    unsafe { oracle_core_free(c_core) };
    fs::remove_file(bad).ok();

    for temporary in [0, 1] {
        let save = temp_path("save");
        let c_core = unsafe { oracle_core_new(0) };
        let mut core = FakeCore::new(Platform::Gba);
        let c_save = c_string(save.to_str().expect("utf-8 path"));
        let c = unsafe { oracle_load_save_file(c_core, c_save.as_ptr(), temporary) };
        let rust = load_save_file(&mut core, &save, temporary != 0);
        assert_eq!(c, 1);
        assert!(rust);
        assert!(save.exists(), "save file was created");
        assert_eq!(core.loaded_kind, if temporary != 0 { 3 } else { 2 });
        assert_eq!(
            unsafe { oracle_core_loaded_kind(c_core) },
            i32::from(core.loaded_kind)
        );
        unsafe { oracle_core_free(c_core) };
        fs::remove_file(save).ok();
    }

    fs::remove_file(path).ok();
}

fn state_pattern() -> Vec<u8> {
    (0..16).map(|i| (i * 5 + 1) as u8).collect()
}

#[test]
fn state_save_load_matches() {
    let state = state_pattern();

    for flags in [0u32, SAVESTATE_SAVEDATA | SAVESTATE_CHEATS | SAVESTATE_RTC] {
        let c_core = unsafe { oracle_core_new(0) };
        unsafe { oracle_core_set_state(c_core, state.as_ptr(), state.len() as u32) };
        let mut c_buffer = [0u8; 128];
        let mut c_size = 0u32;
        let c = unsafe {
            oracle_save_state_named(
                c_core,
                flags as i32,
                c_buffer.as_mut_ptr(),
                c_buffer.len() as u32,
                &mut c_size,
            )
        };

        let mut core = FakeCore::new(Platform::Gba);
        core.state = state.clone();
        let mut vf = MemoryFile::new();
        let rust = save_state_named(&mut core, &mut vf, flags);
        assert_eq!(c, 1);
        assert!(rust);
        assert_eq!(c_size as usize, vf.as_slice().len());
        assert_eq!(&c_buffer[..c_size as usize], vf.as_slice());
        assert_eq!(unsafe { oracle_core_extra_flags(c_core) } & 1, 1);
        assert!(core.extra_saved);

        unsafe { oracle_core_free(c_core) };
    }

    let c_core = unsafe { oracle_core_new(0) };
    unsafe {
        oracle_core_set_state(c_core, state.as_ptr(), state.len() as u32);
        oracle_core_set_load_state_result(c_core, 1);
    }
    let mut c_buffer = [0u8; 128];
    let mut c_size = 0u32;
    unsafe {
        oracle_save_state_named(
            c_core,
            0,
            c_buffer.as_mut_ptr(),
            c_buffer.len() as u32,
            &mut c_size,
        )
    };
    let saved_bytes = c_buffer[..c_size as usize].to_vec();

    let mut core = FakeCore::new(Platform::Gba);
    core.state = vec![0; state.len()];
    core.load_state_result = true;
    let mut vf = MemoryFile::from_bytes(&saved_bytes);
    let rust = load_state_named(&mut core, &mut vf, 0);
    let c = unsafe {
        oracle_load_state_named(c_core, 0, saved_bytes.as_ptr(), saved_bytes.len() as u32)
    };
    assert_eq!(c, 1);
    assert!(rust);
    assert_eq!(core.state, state);
    let mut c_state = [0u8; 64];
    let c_len = unsafe { oracle_core_get_state(c_core, c_state.as_mut_ptr(), 64) };
    assert_eq!(c_len as usize, state.len());
    assert_eq!(&c_state[..state.len()], state.as_slice());
    assert_eq!(unsafe { oracle_core_extra_flags(c_core) } & 2, 2);
    assert!(core.extra_loaded);

    let mut core = FakeCore::new(Platform::Gba);
    core.state = vec![0; state.len()];
    core.load_state_result = false;
    let mut vf = MemoryFile::from_bytes(&saved_bytes);
    let rust = load_state_named(&mut core, &mut vf, 0);
    unsafe {
        oracle_core_set_load_state_result(c_core, 0);
    }
    let c = unsafe {
        oracle_load_state_named(c_core, 0, saved_bytes.as_ptr(), saved_bytes.len() as u32)
    };
    assert_eq!(c, 0);
    assert!(!rust);

    let short = &saved_bytes[..saved_bytes.len() - 1];
    let mut core = FakeCore::new(Platform::Gba);
    core.state = vec![0; state.len()];
    let mut vf = MemoryFile::from_bytes(short);
    assert!(!load_state_named(&mut core, &mut vf, 0));
    assert_eq!(
        unsafe { oracle_load_state_named(c_core, 0, short.as_ptr(), short.len() as u32) },
        0
    );

    unsafe { oracle_core_free(c_core) };
}
