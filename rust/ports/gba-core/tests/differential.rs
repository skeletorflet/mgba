//! Differential tests against `src/gba/core.c`.
//!
//! The C oracle compiles the real `core.c` plus the real timing/hash/patch helpers. The GBA
//! machine below it is the seam described in the crate documentation: `tests/support/oracle.c`
//! supplies the `gba.c`/`arm.c` lifecycle and records the calls. The tests compare what
//! `core.c` itself owns: initialization, configuration, ROM/BIOS loading decisions, reset and
//! boot selection, keys, memory-block/register views, state orchestration, channel toggles,
//! frame-loop termination, savedata cloning, checksums and patch application.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::Mutex;

use gba_core::vfs::MemoryFile;
use gba_core::{
    ChecksumType, CoreConfig, CoreOptions, ExtraState, GbaCore, Override, PlatformKind,
    RegisterKind, StateExtdata, is_bios, is_mb, is_rom,
};
use gba_io::Io;
use gba_overrides::SaveType;

static ORACLE_LOCK: Mutex<()> = Mutex::new(());

unsafe extern "C" {
    fn gcor_trace_reset();
    fn gcor_core_create() -> *mut c_void;
    fn gcor_core_init(core: *mut c_void) -> bool;
    fn gcor_core_deinit(core: *mut c_void);
    fn gcor_gprs(core: *mut c_void, index: usize) -> i32;

    fn gcor_config_set(config: *mut c_void, key: *const c_char, value: *const c_char);
    fn gcor_core_config(core: *mut c_void) -> *mut c_void;
    fn gcor_set_options(
        core: *mut c_void,
        volume: c_int,
        mute: bool,
        frameskip: c_int,
        use_bios: bool,
        skip_bios: bool,
        bios: *const c_char,
    );
    fn gcor_load_config(core: *mut c_void);
    fn gcor_reload_config_option(core: *mut c_void, option: *const c_char);

    fn gcor_reset(core: *mut c_void);
    fn gcor_run_frame(core: *mut c_void);
    fn gcor_run_loop(core: *mut c_void);
    fn gcor_step(core: *mut c_void);

    fn gcor_vfile(data: *const c_void, size: usize) -> *mut c_void;
    fn gcor_vfile_close(vf: *mut c_void);

    fn gcor_load_rom(core: *mut c_void, vf: *mut c_void) -> bool;
    fn gcor_load_bios(core: *mut c_void, vf: *mut c_void) -> bool;
    fn gcor_load_patch(core: *mut c_void, vf: *mut c_void) -> bool;
    fn gcor_rom_size(core: *mut c_void) -> usize;
    fn gcor_checksum(core: *mut c_void, type_: c_int, out: *mut c_void);
    fn gcor_is_rom(core: *mut c_void, vf: *mut c_void) -> bool;

    fn gcor_memory_block_count(core: *mut c_void, blocks: *mut *const c_void) -> usize;
    #[allow(clippy::too_many_arguments)]
    fn gcor_memory_block(
        core: *mut c_void,
        index: usize,
        id: *mut c_int,
        internal: *mut *const c_char,
        short_name: *mut *const c_char,
        long_name: *mut *const c_char,
        start: *mut u32,
        end: *mut u32,
        size: *mut u32,
        flags: *mut u32,
        max_segment: *mut u16,
        segment_start: *mut u32,
    );
    fn gcor_get_memory_block(core: *mut c_void, id: usize, size: *mut usize) -> *mut c_void;

    fn gcor_register_count(core: *mut c_void) -> usize;
    fn gcor_register(
        core: *mut c_void,
        index: usize,
        name: *mut *const c_char,
        width: *mut u8,
        mask: *mut u32,
        kind: *mut c_int,
    );
    fn gcor_read_register(core: *mut c_void, name: *const c_char, value: *mut i32) -> bool;
    fn gcor_write_register(core: *mut c_void, name: *const c_char, value: i32) -> bool;

    fn gcor_get_game_info(
        core: *mut c_void,
        title: *mut c_char,
        system: *mut c_char,
        code: *mut c_char,
        maker: *mut c_char,
        version: *mut u8,
    );

    fn gcor_state_size(core: *mut c_void) -> usize;
    fn gcor_save_state(core: *mut c_void, state: *mut c_void) -> bool;
    fn gcor_load_state(core: *mut c_void, state: *const c_void) -> bool;
    fn gcor_save_extra_state(core: *mut c_void, extdata: *mut c_void) -> bool;
    fn gcor_load_extra_state(core: *mut c_void, extdata: *const c_void) -> bool;
    fn gcor_state_extdata_new() -> *mut c_void;
    fn gcor_state_extdata_free(extdata: *mut c_void);
    fn gcor_extdata_item(extdata: *mut c_void, tag: u32, size: *mut usize) -> *const u8;
    fn gcor_extdata_count(extdata: *mut c_void) -> usize;
    fn gcor_set_renderer_state(id: u32, data: *const c_void, size: usize);
    fn gcor_set_sio_driver_state(core: *mut c_void, id: u32, data: *const c_void, size: usize);

    fn gcor_force_savedata_type(core: *mut c_void, type_: c_int);
    fn gcor_savedata_type(core: *mut c_void) -> c_int;
    fn gcor_savedata_size(core: *mut c_void) -> usize;
    fn gcor_savedata_write(core: *mut c_void, offset: usize, value: u8);
    fn gcor_savedata_read(core: *mut c_void, offset: usize) -> u8;
    fn gcor_savedata_clone(core: *mut c_void, data: *mut *mut c_void) -> usize;
    fn gcor_savedata_restore_ex(
        core: *mut c_void,
        data: *const c_void,
        size: usize,
        writeback: bool,
    ) -> bool;

    fn gcor_frame_counter(core: *mut c_void) -> u32;
    fn gcor_frame_counter_core(core: *mut c_void) -> u32;
    fn gcor_master_cycles(core: *mut c_void) -> u32;
    fn gcor_keys_active(core: *mut c_void) -> u16;
    fn gcor_keys_last(core: *mut c_void) -> u16;
    fn gcor_io(core: *mut c_void, address: u32) -> u16;
    fn gcor_key_set(core: *mut c_void, keys: u32);
    fn gcor_key_add(core: *mut c_void, keys: u32);
    fn gcor_key_clear(core: *mut c_void, keys: u32);
    fn gcor_key_get(core: *mut c_void) -> u32;
    fn gcor_set_io(core: *mut c_void, address: u32, value: u16);

    fn gcor_idle_optimization(core: *mut c_void) -> c_int;
    fn gcor_allow_opposing(core: *mut c_void) -> bool;
    fn gcor_vba_bug_compat(core: *mut c_void) -> bool;
    fn gcor_master_volume(core: *mut c_void) -> c_int;
    fn gcor_frameskip(core: *mut c_void) -> c_int;
    fn gcor_hardware_devices(core: *mut c_void) -> u32;

    fn gcor_base_video_size(core: *mut c_void, width: *mut u32, height: *mut u32);
    fn gcor_current_video_size(core: *mut c_void, width: *mut u32, height: *mut u32);
    fn gcor_video_scale(core: *mut c_void) -> u32;
    fn gcor_screen_regions(
        core: *mut c_void,
        x: *mut i32,
        y: *mut i32,
        width: *mut i32,
        height: *mut i32,
    ) -> usize;
    fn gcor_platform(core: *mut c_void) -> c_int;
    fn gcor_supports_feature(core: *mut c_void, feature: c_int) -> bool;
    fn gcor_audio_sample_rate(core: *mut c_void) -> u32;
    fn gcor_audio_buffer_size(core: *mut c_void) -> usize;

    fn gcor_list_video_layers(core: *mut c_void) -> usize;
    fn gcor_list_audio_channels(core: *mut c_void) -> usize;
    fn gcor_channel_name(core: *mut c_void, video: bool, index: usize) -> *const c_char;
    fn gcor_enable_video_layer(core: *mut c_void, id: usize, enable: bool);
    fn gcor_enable_audio_channel(core: *mut c_void, id: usize, enable: bool);
    fn gcor_adjust_video_layer(core: *mut c_void, id: usize, x: i32, y: i32);
    fn gcor_video_layer_disabled(core: *mut c_void, id: usize) -> c_int;
    fn gcor_audio_channel_disabled(core: *mut c_void, id: usize) -> c_int;
    fn gcor_renderer_offset(core: *mut c_void, id: usize, y: bool) -> i32;
    fn gcor_set_video_buffer(core: *mut c_void, buffer: *mut u32, stride: usize);

    fn gcor_trace_reset_calls() -> u32;
    fn gcor_trace_skip_bios_calls() -> u32;
    fn gcor_trace_run_loop_calls() -> u32;
    fn gcor_trace_run_calls() -> u32;
    fn gcor_trace_serialize_calls() -> u32;
    fn gcor_trace_deserialize_calls() -> u32;
    fn gcor_trace_override_apply_calls() -> u32;
    fn gcor_trace_last_rom_result() -> c_int;
    fn gcor_trace_rom_crc32() -> u32;

    fn gcor_set_override(core: *mut c_void, override_: *const c_void);
    fn gcor_host_free(pointer: *mut c_void);
}

struct CcCore(*mut c_void);

impl CcCore {
    fn new() -> Self {
        unsafe {
            gcor_trace_reset();
            let core = gcor_core_create();
            assert!(!core.is_null());
            assert!(gcor_core_init(core));
            Self(core)
        }
    }

    fn ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for CcCore {
    fn drop(&mut self) {
        unsafe {
            gcor_core_deinit(self.0);
        }
    }
}

fn cstr(value: &str) -> CString {
    CString::new(value).expect("no interior NUL")
}

fn rust_core() -> GbaCore {
    let mut core = GbaCore::new();
    assert!(core.init());
    core
}

fn make_rom(size: usize) -> Vec<u8> {
    let mut rom = vec![0u8; size];
    rom[3] = 0xEA;
    rom[0xB2] = 0x96;
    rom[0xA0..0xAC].copy_from_slice(b"TESTGAME\0\0\0\0");
    rom[0xAC..0xB0].copy_from_slice(b"ATST");
    rom[0xB0..0xB2].copy_from_slice(b"01");
    rom[0xBC] = 1;
    rom
}

fn make_bios() -> Vec<u8> {
    let mut bios = vec![0u8; 0x4000];
    for index in 0..7 {
        bios[4 * index + 3] = 0xEA;
    }
    bios
}

fn load_c_rom(core: *mut c_void, rom: &[u8]) {
    unsafe {
        let vf = gcor_vfile(rom.as_ptr().cast(), rom.len());
        assert!(gcor_load_rom(core, vf));
    }
}

fn load_c_bios(core: *mut c_void, bios: &[u8]) {
    unsafe {
        let vf = gcor_vfile(bios.as_ptr().cast(), bios.len());
        assert!(gcor_load_bios(core, vf));
    }
}

fn prepare_rom(core: &mut GbaCore, rom: &[u8]) {
    assert!(core.load_rom(&mut MemoryFile::new(rom.to_vec())));
}

#[test]
fn construction_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let rust = rust_core();

        assert_eq!(gcor_platform(core.ptr()), 0);
        assert!(!gcor_supports_feature(core.ptr(), 1));
        assert_eq!(rust.platform(), PlatformKind::Gba);
        assert!(!rust.supports_feature(1));

        let mut width = 0;
        let mut height = 0;
        gcor_base_video_size(core.ptr(), &mut width, &mut height);
        assert_eq!((width, height), (240, 160));
        assert_eq!(rust.base_video_size(), (240, 160));
        gcor_current_video_size(core.ptr(), &mut width, &mut height);
        assert_eq!((width, height), (240, 160));
        assert_eq!(rust.current_video_size(), (240, 160));
        assert_eq!(gcor_video_scale(core.ptr()), 1);
        assert_eq!(rust.video_scale(), 1);

        let mut x = 0;
        let mut y = 0;
        let mut w = 0;
        let mut h = 0;
        assert_eq!(
            gcor_screen_regions(core.ptr(), &mut x, &mut y, &mut w, &mut h),
            1
        );
        assert_eq!((x, y, w, h), (0, 0, 240, 160));
        let region = rust.screen_regions()[0];
        assert_eq!(
            (region.x, region.y, region.width, region.height),
            (0, 0, 240, 160)
        );

        assert_eq!(gcor_register_count(core.ptr()), rust.list_registers().len());
        assert_eq!(rust.list_registers().len(), 23);
        assert_eq!(gcor_audio_sample_rate(core.ptr()), rust.audio_sample_rate());
        assert_eq!(gcor_audio_buffer_size(core.ptr()), rust.audio_buffer_size());

        let host = rust.system().unwrap().host();
        assert_eq!(gcor_idle_optimization(core.ptr()), host.idle_optimization);
        assert_eq!(
            gcor_allow_opposing(core.ptr()),
            host.allow_opposing_directions
        );
        assert!(!gcor_vba_bug_compat(core.ptr()));
        assert!(!host.vba_bug_compat);
        assert_eq!(gcor_frame_counter_core(core.ptr()), rust.frame_counter());
        assert_eq!(
            gcor_master_cycles(core.ptr()) as i32,
            rust.system().unwrap().current_time()
        );
    }
}

#[test]
fn config_and_options_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();

        gcor_set_options(core.ptr(), 0x80, false, 2, false, false, std::ptr::null());
        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("idleOptimization").as_ptr(),
            cstr("ignore").as_ptr(),
        );
        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("allowOpposingDirections").as_ptr(),
            cstr("0").as_ptr(),
        );
        gcor_load_config(core.ptr());

        let mut config = CoreConfig::new(Some("gba"));
        config.set_value("idleOptimization", Some("ignore"));
        config.set_value("allowOpposingDirections", Some("0"));
        rust.set_options(CoreOptions {
            volume: 0x80,
            frameskip: 2,
            ..Default::default()
        });
        rust.load_config(&config);

        assert_eq!(gcor_master_volume(core.ptr()), 0x80);
        assert_eq!(rust.system().unwrap().host().master_volume(), 0x80);
        assert_eq!(gcor_idle_optimization(core.ptr()), -1);
        assert_eq!(rust.system().unwrap().host().idle_optimization, -1);
        assert!(!gcor_allow_opposing(core.ptr()));
        assert!(!rust.system().unwrap().host().allow_opposing_directions);
        assert_eq!(gcor_frameskip(core.ptr()), 2);
        assert_eq!(rust.system().unwrap().frameskip(), 2);

        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("mute").as_ptr(),
            cstr("1").as_ptr(),
        );
        gcor_reload_config_option(core.ptr(), cstr("mute").as_ptr());
        let mut muted = CoreConfig::new(Some("gba"));
        muted.set_value("mute", Some("1"));
        rust.reload_config_option(Some("mute"), Some(&muted));
        assert_eq!(gcor_master_volume(core.ptr()), 0);
        assert_eq!(rust.system().unwrap().host().master_volume(), 0);

        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("frameskip").as_ptr(),
            cstr("5").as_ptr(),
        );
        gcor_reload_config_option(core.ptr(), cstr("frameskip").as_ptr());
        let mut skip = CoreConfig::new(Some("gba"));
        skip.set_value("frameskip", Some("5"));
        rust.reload_config_option(Some("frameskip"), Some(&skip));
        assert_eq!(gcor_frameskip(core.ptr()), 5);
        assert_eq!(rust.system().unwrap().frameskip(), 5);

        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("gba.forceGbp").as_ptr(),
            cstr("1").as_ptr(),
        );
        gcor_config_set(
            gcor_core_config(core.ptr()),
            cstr("vbaBugCompat").as_ptr(),
            cstr("0").as_ptr(),
        );
        gcor_reset(core.ptr());
        let mut force = CoreConfig::new(Some("gba"));
        force.set_value("gba.forceGbp", Some("1"));
        force.set_value("vbaBugCompat", Some("0"));
        rust.load_config(&force);
        rust.reset();
        assert_ne!(gcor_hardware_devices(core.ptr()) & 0x40, 0);
        assert_ne!(rust.system().unwrap().host().hardware_devices & 0x40, 0);
        assert!(!gcor_vba_bug_compat(core.ptr()));
        assert!(!rust.system().unwrap().host().vba_bug_compat);
    }
}

#[test]
fn memory_blocks_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        load_c_rom(core.ptr(), &rom);
        prepare_rom(&mut rust, &rom);

        for savedata in 1..=6 {
            gcor_force_savedata_type(core.ptr(), savedata);
            rust.system_mut()
                .unwrap()
                .host_mut()
                .force_savedata(gba_savedata::SavedataType::from_raw(savedata));

            let mut blocks_ptr = std::ptr::null();
            let count = gcor_memory_block_count(core.ptr(), &mut blocks_ptr);
            let rust_blocks = rust.list_memory_blocks();
            assert_eq!(count, rust_blocks.len());
            assert_eq!(count, 12);
            for (index, block) in rust_blocks.iter().enumerate() {
                let mut id = 0;
                let mut internal = std::ptr::null();
                let mut short_name = std::ptr::null();
                let mut long_name = std::ptr::null();
                let mut start = 0;
                let mut end = 0;
                let mut size = 0;
                let mut flags = 0;
                let mut max_segment = 0;
                let mut segment_start = 0;
                gcor_memory_block(
                    core.ptr(),
                    index,
                    &mut id,
                    &mut internal,
                    &mut short_name,
                    &mut long_name,
                    &mut start,
                    &mut end,
                    &mut size,
                    &mut flags,
                    &mut max_segment,
                    &mut segment_start,
                );
                assert_eq!(id, block.id, "block {index} type {savedata}");
                assert_eq!(
                    CStr::from_ptr(internal).to_str().unwrap(),
                    block.internal_name
                );
                assert_eq!(
                    CStr::from_ptr(short_name).to_str().unwrap(),
                    block.short_name
                );
                assert_eq!(CStr::from_ptr(long_name).to_str().unwrap(), block.long_name);
                assert_eq!(start, block.start);
                assert_eq!(end, block.end);
                assert_eq!(size, block.size as u32);
                assert_eq!(flags, block.flags.0);
                assert_eq!(max_segment, block.max_segment);
                assert_eq!(segment_start, block.segment_start);
            }

            assert_eq!(gcor_savedata_type(core.ptr()), savedata);
            assert_eq!(
                gcor_savedata_size(core.ptr()),
                rust.system().unwrap().savedata_size()
            );
        }

        for id in [0usize, 2, 3, 5, 6, 7, 8] {
            let mut size = 0;
            let pointer = gcor_get_memory_block(core.ptr(), id, &mut size);
            let (data, rust_size) = rust.get_memory_block(id).expect("block");
            assert!(!pointer.is_null(), "block {id}");
            assert_eq!(size, rust_size, "block {id}");
            if id == 0 {
                assert_eq!(size, 0x4000);
            } else if id == 8 {
                assert_eq!(size, rust.system().unwrap().host().rom_size);
            }
            assert!(!data.is_empty());
        }
    }
}

#[test]
fn rom_bios_checksums_and_info_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        assert!(is_rom(&mut MemoryFile::new(rom.clone())));
        let vf = gcor_vfile(rom.as_ptr().cast(), rom.len());
        assert!(gcor_is_rom(core.ptr(), vf));
        gcor_vfile_close(vf);
        load_c_rom(core.ptr(), &rom);
        assert_eq!(gcor_trace_last_rom_result(), 1);
        assert_eq!(gcor_rom_size(core.ptr()), 0x1000);
        prepare_rom(&mut rust, &rom);
        assert_eq!(rust.rom_size(), 0x1000);

        for (type_, c_type) in [
            (ChecksumType::Crc32, 0),
            (ChecksumType::Md5, 1),
            (ChecksumType::Sha1, 2),
        ] {
            let mut out = [0u8; 20];
            gcor_checksum(core.ptr(), c_type, out.as_mut_ptr().cast());
            let rust_out = rust.checksum(type_);
            assert_eq!(&out[..rust_out.len()], &rust_out[..], "checksum {c_type}");
        }
        assert_eq!(
            gcor_trace_rom_crc32(),
            rust.system().unwrap().host().rom_crc32
        );

        let mut title = [0u8; 17];
        let mut system = [0u8; 4];
        let mut code = [0u8; 5];
        let mut maker = [0u8; 3];
        let mut version = 0;
        gcor_get_game_info(
            core.ptr(),
            title.as_mut_ptr().cast(),
            system.as_mut_ptr().cast(),
            code.as_mut_ptr().cast(),
            maker.as_mut_ptr().cast(),
            &mut version,
        );
        let info = rust.game_info();
        assert_eq!(info.title[..12], rom[0xA0..0xAC]);
        assert_eq!(&title[..12], &info.title[..12]);
        assert_eq!(&system[..3], b"AGB");
        assert_eq!(&code[..4], b"ATST");
        assert_eq!(&maker[..2], b"01");
        assert_eq!(version, 1);

        let bios = make_bios();
        assert!(is_bios(&mut MemoryFile::new(bios.clone())));
        assert!(!is_rom(&mut MemoryFile::new(bios.clone())));
        load_c_bios(core.ptr(), &bios);
        assert!(rust.load_bios(&mut MemoryFile::new(bios), 0));

        let mut mb = make_rom(0x200);
        mb[0xC0..0xC4].copy_from_slice(&0xEA00_0064u32.to_le_bytes());
        assert!(is_mb(&mut MemoryFile::new(mb.clone())));
        let vf = gcor_vfile(mb.as_ptr().cast(), mb.len());
        assert!(gcor_is_rom(core.ptr(), vf));
        gcor_vfile_close(vf);
    }
}

#[test]
fn reset_and_boot_paths_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        gcor_reset(core.ptr());
        rust.reset();
        assert_eq!(gcor_trace_reset_calls(), 1);
        assert_eq!(gcor_trace_skip_bios_calls(), 0);
        assert_eq!(gcor_keys_last(core.ptr()), 0x400);
        assert_eq!(rust.system().unwrap().host().keys_last, 0x400);

        let rom = make_rom(0x1000);
        load_c_rom(core.ptr(), &rom);
        prepare_rom(&mut rust, &rom);

        gcor_reset(core.ptr());
        rust.reset();
        assert_eq!(gcor_trace_skip_bios_calls(), 0);
        assert_eq!(
            rust.system().unwrap().host().cpu.state.regs.gprs[15] as u32,
            gcor_pc(core.ptr())
        );

        let bios = make_bios();
        load_c_bios(core.ptr(), &bios);
        assert!(rust.load_bios(&mut MemoryFile::new(bios), 0));
        gcor_reset(core.ptr());
        rust.reset();
        assert_eq!(gcor_trace_skip_bios_calls(), 1);
        assert_eq!(gcor_pc(core.ptr()), 0x0800_0004);
        assert_eq!(
            rust.system().unwrap().host().cpu.state.regs.gprs[15] as u32,
            0x0800_0004
        );
        assert_eq!(gcor_io(core.ptr(), 0x300), 1);
        assert_eq!(rust.system().unwrap().host().io.io()[0x180], 1);
        assert_eq!(gcor_io(core.ptr(), 0x006), 0x7E);
        assert_eq!(rust.system().unwrap().host().io.io()[0x003], 0x7E);
    }
}

#[test]
fn skip_bios_option_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        gcor_set_options(core.ptr(), 0x100, false, 0, false, true, std::ptr::null());
        load_c_rom(core.ptr(), &rom);
        gcor_reset(core.ptr());
        rust.set_options(CoreOptions {
            skip_bios: true,
            ..Default::default()
        });
        prepare_rom(&mut rust, &rom);
        rust.reset();
        assert_eq!(gcor_trace_skip_bios_calls(), 1);
        assert_eq!(gcor_pc(core.ptr()), 0x0800_0004);
        assert_eq!(
            rust.system().unwrap().host().cpu.state.regs.gprs[15] as u32,
            0x0800_0004
        );
    }
}

#[test]
fn keys_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        gcor_key_set(core.ptr(), 0x0001);
        rust.set_keys(0x0001);
        assert_eq!(gcor_key_get(core.ptr()), 1);
        assert_eq!(rust.keys(), 1);
        assert_eq!(gcor_keys_active(core.ptr()), 1);
        assert_eq!(rust.system().unwrap().host().keys_active, 1);

        gcor_key_add(core.ptr(), 0x0002);
        rust.add_keys(0x0002);
        assert_eq!(gcor_key_get(core.ptr()), 3);
        assert_eq!(rust.keys(), 3);
        gcor_key_clear(core.ptr(), 0x0002);
        rust.clear_keys(0x0002);
        assert_eq!(gcor_key_get(core.ptr()), 1);
        assert_eq!(rust.keys(), 1);
        assert_eq!(
            gcor_keys_last(core.ptr()),
            rust.system().unwrap().host().keys_last
        );
    }
}

#[test]
fn keypad_irq_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();

        // The keyirq test ROM drives KEYCNT in both OR and AND modes and checks the
        // edge-triggered IRQ. Walk the same configurations and key transitions through both
        // machines; `GBATestKeypadIRQ` owns `keysLast` and the IF bit.
        for keycnt in [
            0x4001u16, 0xC001, 0x4003, 0xC003, 0xC3FF, 0x0001, 0x4000, 0xC000,
        ] {
            gcor_set_io(core.ptr(), 0x132, keycnt);
            rust.system_mut().unwrap().host_mut().io.io_mut()[0x132 >> 1] = keycnt;

            for keys in [0u32, 1, 3, 2, 1, 0, 3, 0] {
                gcor_key_set(core.ptr(), keys);
                rust.set_keys(keys);

                // A `KEYINPUT` read is state-neutral in `io.c`: it refreshes `keysActive` from
                // the key callback and leaves `keysLast` to the keypad IRQ logic.
                let value = Io::read(rust.system_mut().unwrap().host_mut(), 0x130);
                assert_eq!(value, 0x3FF ^ keys as u16);

                let host = rust.system().unwrap().host();
                assert_eq!(
                    gcor_keys_last(core.ptr()),
                    host.keys_last,
                    "keycnt={keycnt:#06X} keys={keys:#06X}"
                );
                assert_eq!(
                    gcor_io(core.ptr(), 0x202),
                    host.io.io()[0x202 >> 1],
                    "keycnt={keycnt:#06X} keys={keys:#06X}"
                );
            }
        }
    }
}

#[test]
fn registers_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        gcor_reset(core.ptr());
        rust.reset();

        for name in ["r0", "r5", "sp", "lr", "pc", "cpsr"] {
            let mut value = 0;
            let read = gcor_read_register(core.ptr(), cstr(name).as_ptr(), &mut value);
            let rust_value = rust.read_register(name);
            assert_eq!(read, rust_value.is_some(), "{name}");
            assert_eq!(value, rust_value.unwrap(), "{name}");
        }

        assert!(gcor_write_register(
            core.ptr(),
            cstr("r5").as_ptr(),
            0x1234_5678
        ));
        assert!(rust.write_register("r5", 0x1234_5678));
        let mut value = 0;
        assert!(gcor_read_register(
            core.ptr(),
            cstr("r5").as_ptr(),
            &mut value
        ));
        assert_eq!(value, 0x1234_5678);
        assert_eq!(rust.read_register("r5"), Some(0x1234_5678));

        assert!(gcor_write_register(
            core.ptr(),
            cstr("pc").as_ptr(),
            0x0800_0101
        ));
        assert!(rust.write_register("pc", 0x0800_0101));
        assert_eq!(
            gcor_pc(core.ptr()),
            rust.system().unwrap().host().cpu.state.regs.gprs[15] as u32
        );

        assert!(!gcor_write_register(core.ptr(), cstr("zz").as_ptr(), 1));
        assert!(!rust.write_register("zz", 1));

        assert_eq!(gcor_register_count(core.ptr()), rust.list_registers().len());
        for index in 0..rust.list_registers().len() {
            let mut name = std::ptr::null();
            let mut width = 0;
            let mut mask = 0;
            let mut kind = 0;
            gcor_register(
                core.ptr(),
                index,
                &mut name,
                &mut width,
                &mut mask,
                &mut kind,
            );
            let info = rust.list_registers()[index];
            assert_eq!(CStr::from_ptr(name).to_str().unwrap(), info.name);
            assert_eq!(width, info.width);
            assert_eq!(mask, info.mask);
            assert_eq!(kind, if info.kind == RegisterKind::Gpr { 0 } else { 2 });
        }
    }
}

#[test]
fn run_frames_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        gcor_set_options(core.ptr(), 0x100, false, 0, false, true, std::ptr::null());
        load_c_rom(core.ptr(), &rom);
        gcor_reset(core.ptr());
        rust.set_options(CoreOptions {
            skip_bios: true,
            ..Default::default()
        });
        prepare_rom(&mut rust, &rom);
        rust.reset();

        let start_c = gcor_frame_counter(core.ptr());
        let start_rust = rust.frame_counter();
        assert_eq!(start_c, start_rust);
        for frame in 1..=3 {
            gcor_run_frame(core.ptr());
            rust.run_frame();
            assert_eq!(gcor_frame_counter(core.ptr()), start_c + frame);
            assert_eq!(rust.frame_counter(), start_rust + frame);
        }
        assert!(gcor_master_cycles(core.ptr()) > 0);
        assert!(rust.system().unwrap().current_time() > 0);
        assert!(gcor_trace_run_loop_calls() >= 3);

        gcor_run_loop(core.ptr());
        rust.run_loop();
        gcor_step(core.ptr());
        rust.step();
        assert!(gcor_trace_run_calls() >= 1);
    }
}

#[test]
fn state_size_and_round_trip() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        gcor_set_options(core.ptr(), 0x100, false, 0, false, true, std::ptr::null());
        load_c_rom(core.ptr(), &rom);
        gcor_reset(core.ptr());
        rust.set_options(CoreOptions {
            skip_bios: true,
            ..Default::default()
        });
        prepare_rom(&mut rust, &rom);
        rust.reset();

        let state_size = gcor_state_size(core.ptr());
        assert_eq!(state_size, rust.state_size());
        assert_eq!(state_size, 0x61000);

        let mut c_state = vec![0u8; state_size];
        assert!(gcor_save_state(core.ptr(), c_state.as_mut_ptr().cast()));
        assert_eq!(gcor_trace_serialize_calls(), 1);
        let version = u32::from_le_bytes(c_state[..4].try_into().unwrap());
        let rust_state = rust.save_state();
        assert_eq!(rust_state.len(), state_size);
        assert_eq!(
            version,
            u32::from_le_bytes(rust_state[..4].try_into().unwrap())
        );
        assert!(gcor_load_state(core.ptr(), c_state.as_ptr().cast()));
        assert_eq!(gcor_trace_deserialize_calls(), 1);

        rust.system_mut().unwrap().host_mut().wram[0x1234] = 0x5A;
        rust.system_mut().unwrap().host_mut().clock.master_cycles = 0x12345;
        let saved = rust.save_state();
        rust.system_mut().unwrap().host_mut().wram[0x1234] = 0;
        rust.system_mut().unwrap().host_mut().clock.master_cycles = 0;
        assert!(rust.load_state(&saved));
        assert_eq!(rust.system().unwrap().host().wram[0x1234], 0x5A);
        assert_eq!(rust.system().unwrap().host().clock.master_cycles, 0x12345);
        assert!(!rust.load_state(&[]));
    }
}

#[test]
fn extra_state_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();

        let renderer_data = [1u8, 2, 3, 4];
        gcor_set_renderer_state(0x1111, renderer_data.as_ptr().cast(), renderer_data.len());
        let sio_data = [9u8, 8, 7];
        gcor_set_sio_driver_state(core.ptr(), 0x2222, sio_data.as_ptr().cast(), sio_data.len());

        let extdata = gcor_state_extdata_new();
        assert!(gcor_save_extra_state(core.ptr(), extdata));
        assert_eq!(gcor_extdata_count(extdata), 2);
        let mut size = 0;
        let item = gcor_extdata_item(extdata, 0x40, &mut size);
        assert_eq!(size, 4 + renderer_data.len());
        let item = std::slice::from_raw_parts(item, size);
        assert_eq!(u32::from_le_bytes(item[..4].try_into().unwrap()), 0x1111);
        assert_eq!(&item[4..], &renderer_data);

        struct MockState {
            id: u32,
            data: Vec<u8>,
            loaded: usize,
        }
        impl ExtraState for MockState {
            fn id(&self) -> u32 {
                self.id
            }
            fn save_state(&self) -> Vec<u8> {
                self.data.clone()
            }
            fn load_state(&mut self, state: &[u8]) -> bool {
                self.loaded = state.len();
                true
            }
        }

        rust.set_video_logger(Some(Box::new(MockState {
            id: 0x1111,
            data: renderer_data.to_vec(),
            loaded: 0,
        })));
        rust.set_sio_driver_state(Some(Box::new(MockState {
            id: 0x2222,
            data: sio_data.to_vec(),
            loaded: 0,
        })));
        let mut rust_ext = StateExtdata::default();
        rust.save_extra_state(&mut rust_ext);
        let item = rust_ext.get(0x40).expect("renderer item");
        assert_eq!(u32::from_le_bytes(item[..4].try_into().unwrap()), 0x1111);
        assert_eq!(&item[4..], &renderer_data);
        let item = rust_ext.get(0x41).expect("sio item");
        assert_eq!(u32::from_le_bytes(item[..4].try_into().unwrap()), 0x2222);
        assert_eq!(&item[4..], &sio_data);

        assert!(gcor_load_extra_state(core.ptr(), extdata.cast()));
        gcor_state_extdata_free(extdata);
        assert!(rust.load_extra_state(&rust_ext));
    }
}

#[test]
fn savedata_clone_and_restore() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        gcor_force_savedata_type(core.ptr(), 1);
        rust.system_mut()
            .unwrap()
            .host_mut()
            .force_savedata(gba_savedata::SavedataType::Sram);
        for offset in 0..0x8000 {
            let value = (offset as u8).wrapping_mul(3);
            gcor_savedata_write(core.ptr(), offset, value);
        }
        rust.system_mut().unwrap().host_mut().save = (0..0x8000u32)
            .map(|offset| (offset as u8).wrapping_mul(3))
            .collect();

        let mut c_data = std::ptr::null_mut();
        let c_size = gcor_savedata_clone(core.ptr(), &mut c_data);
        assert_eq!(c_size, 0x8000);
        let c_slice = std::slice::from_raw_parts(c_data.cast::<u8>(), c_size);
        let rust_data = rust.savedata_clone().expect("clone");
        assert_eq!(c_slice, &rust_data[..]);

        assert!(gcor_savedata_restore_ex(
            core.ptr(),
            c_slice.as_ptr().cast(),
            c_size,
            true
        ));
        assert!(rust.savedata_restore(c_slice, true));
        assert_eq!(rust.system().unwrap().host().save, c_slice.to_vec());
        assert_eq!(gcor_savedata_read(core.ptr(), 0x123), c_slice[0x123]);
        gcor_host_free(c_data.cast());
    }
}

#[test]
fn channels_and_layers_match_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        assert_eq!(
            gcor_list_video_layers(core.ptr()),
            rust.list_video_layers().len()
        );
        assert_eq!(
            gcor_list_audio_channels(core.ptr()),
            rust.list_audio_channels().len()
        );
        assert_eq!(rust.list_video_layers().len(), 8);
        assert_eq!(rust.list_audio_channels().len(), 6);
        for index in 0..rust.list_video_layers().len() {
            let name = CStr::from_ptr(gcor_channel_name(core.ptr(), true, index))
                .to_str()
                .unwrap();
            assert_eq!(name, rust.list_video_layers()[index].internal_name);
        }
        for index in 0..rust.list_audio_channels().len() {
            let name = CStr::from_ptr(gcor_channel_name(core.ptr(), false, index))
                .to_str()
                .unwrap();
            assert_eq!(name, rust.list_audio_channels()[index].internal_name);
        }

        // Associate the software renderer before comparing its layer offsets.
        let mut buffer = vec![0u32; 240 * 160];
        gcor_set_video_buffer(core.ptr(), buffer.as_mut_ptr(), 240);
        gcor_reset(core.ptr());
        rust.set_video_buffer(buffer.clone(), 240);
        rust.reset();

        for id in 0..8 {
            gcor_enable_video_layer(core.ptr(), id, false);
            rust.enable_video_layer(id, false);
            assert_eq!(
                gcor_video_layer_disabled(core.ptr(), id),
                i32::from(rust.renderer_state().disable_state(id))
            );
        }
        for id in 0..6 {
            gcor_enable_audio_channel(core.ptr(), id, false);
            rust.enable_audio_channel(id, false);
            assert_eq!(
                gcor_audio_channel_disabled(core.ptr(), id),
                i32::from(rust.audio_channel_disabled(id))
            );
        }

        for (id, x, y) in [(0usize, 3, 4), (4, -1, 7), (5, 9, -2)] {
            gcor_adjust_video_layer(core.ptr(), id, x, y);
            rust.adjust_video_layer(id, x, y);
            assert_eq!(gcor_renderer_offset(core.ptr(), id, false), x);
            assert_eq!(gcor_renderer_offset(core.ptr(), id, true), y);
        }
    }
}

#[test]
fn patch_application_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let rom = make_rom(0x1000);
        load_c_rom(core.ptr(), &rom);
        prepare_rom(&mut rust, &rom);

        let mut patch = Vec::new();
        patch.extend_from_slice(b"PATCH");
        patch.extend_from_slice(&[0x00, 0x00, 0x10]);
        patch.extend_from_slice(&[0x00, 0x02]);
        patch.extend_from_slice(&[0xAA, 0xBB]);
        patch.extend_from_slice(b"EOF");

        let vf = gcor_vfile(patch.as_ptr().cast(), patch.len());
        assert!(gcor_load_patch(core.ptr(), vf));
        gcor_vfile_close(vf);
        assert!(rust.load_patch(&mut MemoryFile::new(patch)));

        let mut size = 0;
        let pointer = gcor_get_memory_block(core.ptr(), 8, &mut size);
        assert_eq!(size, rust.system().unwrap().host().rom_size);
        assert_eq!(size, 16 * 1024 * 1024);
        let c_rom = std::slice::from_raw_parts(pointer.cast::<u8>(), 0x1000);
        let rust_rom = &rust.system().unwrap().host().rom;
        assert_eq!(c_rom[0x10], 0xAA);
        assert_eq!(c_rom[0x11], 0xBB);
        assert_eq!(c_rom, &rust_rom[..0x1000]);
    }
}

#[test]
fn override_application_matches_c() {
    let _guard = ORACLE_LOCK.lock().expect("lock");
    unsafe {
        let core = CcCore::new();
        let mut rust = rust_core();
        let c_override = COverride {
            id: *b"ATST",
            save_type: 4,
            hardware: 0x10,
            idle_loop: 0x0800_0100,
            vba_bug_compat: true,
        };
        gcor_set_override(core.ptr(), (&c_override as *const COverride).cast());
        let mut override_ = Override::new(*b"ATST");
        override_.save_type = SaveType::Eeprom;
        override_.hardware = 0x10;
        override_.idle_loop = 0x0800_0100;
        override_.vba_bug_compat = true;
        rust.set_override(override_);
        gcor_reset(core.ptr());
        rust.reset();
        assert_eq!(gcor_trace_override_apply_calls(), 1);
        assert_eq!(
            gcor_savedata_type(core.ptr()),
            rust.system().unwrap().savedata_type().raw()
        );
        assert_eq!(
            gcor_hardware_devices(core.ptr()),
            rust.system().unwrap().host().hardware_devices
        );
        assert!(gcor_vba_bug_compat(core.ptr()));
        assert!(rust.system().unwrap().host().vba_bug_compat);
    }
}

#[repr(C)]
struct COverride {
    id: [u8; 4],
    save_type: i32,
    hardware: c_int,
    idle_loop: u32,
    vba_bug_compat: bool,
}

unsafe fn gcor_pc(core: *mut c_void) -> u32 {
    unsafe { gcor_gprs(core, 15) as u32 }
}
