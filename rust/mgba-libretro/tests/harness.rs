//! Integration harness: drives the exported libretro entry points like a frontend.
//!
//! Loads the cinema ROMs, runs frames, and checks geometry, non-blank video, audio sample flow,
//! save-state size round-trips, input mapping and the memory maps the core advertises for both
//! the Game Boy and Game Boy Advance paths.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::ptr::null;
use std::sync::{LazyLock, Mutex};

use mgba_libretro::api;
use mgba_libretro::api::*;
use mgba_libretro::ffi::*;

struct Frontend {
    variables: Vec<(CString, CString)>,
    pixel_format: u32,
    input_mask: u16,
    polls: u32,
    input_queries: u32,
    video: Option<VideoFrame>,
    audio_frames: usize,
    memory_maps: u32,
    memory_ptr_non_null: bool,
    av: Option<retro_system_av_info>,
    input_bitmasks: bool,
    variables_advertised: usize,
    reject_rgb565: bool,
}

struct VideoFrame {
    width: u32,
    height: u32,
    pitch: usize,
    data: Vec<u8>,
}

impl Frontend {
    const fn new() -> Self {
        Self {
            variables: Vec::new(),
            pixel_format: u32::MAX,
            input_mask: 0,
            polls: 0,
            input_queries: 0,
            video: None,
            audio_frames: 0,
            memory_maps: 0,
            memory_ptr_non_null: false,
            av: None,
            input_bitmasks: false,
            variables_advertised: 0,
            reject_rgb565: false,
        }
    }

    fn set_variable(&mut self, key: &str, value: &str) {
        let key = CString::new(key).expect("key");
        let value = CString::new(value).expect("value");
        self.variables.retain(|(existing, _)| existing != &key);
        self.variables.push((key, value));
    }

    fn nonzero(&self) -> usize {
        self.video.as_ref().map_or(0, |frame| {
            frame.data.iter().filter(|&&byte| byte != 0).count()
        })
    }
}

static FRONTEND: Mutex<Frontend> = Mutex::new(Frontend::new());
static SAVE_DIR: LazyLock<CString> =
    LazyLock::new(|| CString::new("C:\\mgba-libretro-saves").expect("path"));

fn frontend() -> std::sync::MutexGuard<'static, Frontend> {
    FRONTEND.lock().expect("frontend mutex")
}

extern "C" fn environment(command: u32, data: *mut c_void) -> bool {
    let mut fe = frontend();
    match command {
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT => {
            if data.is_null() {
                return false;
            }
            fe.pixel_format = unsafe { *data.cast::<u32>() };
            !(fe.reject_rgb565 && fe.pixel_format == RETRO_PIXEL_FORMAT_RGB565)
        }
        RETRO_ENVIRONMENT_SET_VARIABLES => {
            if data.is_null() {
                return false;
            }
            let mut count = 0;
            let mut entry = data.cast::<retro_variable>();
            loop {
                let value = unsafe { &*entry };
                if value.key.is_null() {
                    break;
                }
                count += 1;
                entry = unsafe { entry.add(1) };
            }
            fe.variables_advertised = count;
            true
        }
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS => !data.is_null(),
        RETRO_ENVIRONMENT_GET_INPUT_BITMASKS => {
            fe.input_bitmasks = true;
            true
        }
        RETRO_ENVIRONMENT_GET_VARIABLE => {
            let variable = unsafe { &mut *data.cast::<retro_variable>() };
            if variable.key.is_null() {
                return false;
            }
            let key = unsafe { CStr::from_ptr(variable.key) };
            match fe
                .variables
                .iter()
                .find(|(candidate, _)| candidate.as_c_str() == key)
            {
                Some((_, value)) => {
                    variable.value = value.as_ptr();
                    true
                }
                None => false,
            }
        }
        RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE => {
            if data.is_null() {
                return false;
            }
            unsafe { *data.cast::<bool>() = false };
            true
        }
        RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY => false,
        RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY => {
            if data.is_null() {
                return false;
            }
            unsafe { *data.cast::<*const c_char>() = SAVE_DIR.as_ptr() };
            true
        }
        RETRO_ENVIRONMENT_SET_MEMORY_MAPS => {
            if data.is_null() {
                return false;
            }
            let map = unsafe { &*data.cast::<retro_memory_map>() };
            fe.memory_maps = map.num_descriptors;
            fe.memory_ptr_non_null =
                !map.descriptors.is_null() && unsafe { !(*map.descriptors).ptr.is_null() };
            true
        }
        RETRO_ENVIRONMENT_SET_SYSTEM_AV_INFO => {
            if data.is_null() {
                return false;
            }
            fe.av = Some(unsafe { *data.cast::<retro_system_av_info>() });
            true
        }
        _ => false,
    }
}

extern "C" fn video_refresh(data: *const c_void, width: u32, height: u32, pitch: usize) {
    if data.is_null() || pitch == 0 {
        return;
    }
    let len = pitch * height as usize;
    let pixels = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), len) };
    let mut fe = frontend();
    fe.video = Some(VideoFrame {
        width,
        height,
        pitch,
        data: pixels.to_vec(),
    });
}

extern "C" fn audio_batch(data: *const i16, frames: usize) -> usize {
    if !data.is_null() && frames != 0 {
        // Touch the samples so a host bug (dangling pointer, wrong frame count) trips the test.
        let samples = unsafe { std::slice::from_raw_parts(data, frames * 2) };
        let energy: u64 = samples
            .iter()
            .map(|sample| u64::from(sample.unsigned_abs()))
            .sum();
        frontend().audio_frames += frames;
        std::hint::black_box(energy);
    }
    frames
}

extern "C" fn audio_sample(_left: i16, _right: i16) {}

extern "C" fn input_poll() {
    frontend().polls += 1;
}

extern "C" fn input_state(_port: u32, _device: u32, _index: u32, id: u32) -> i16 {
    let mut fe = frontend();
    fe.input_queries += 1;
    let mask = u32::from(fe.input_mask);
    if id == RETRO_DEVICE_ID_JOYPAD_MASK {
        mask as i16
    } else {
        i16::from((mask >> id) & 1 != 0)
    }
}

fn game_info(data: &[u8]) -> retro_game_info {
    retro_game_info {
        path: null(),
        data: data.as_ptr().cast::<c_void>(),
        size: data.len(),
        meta: null(),
    }
}

fn av_info() -> retro_system_av_info {
    let mut info = retro_system_av_info::default();
    unsafe { retro_get_system_av_info(&raw mut info) };
    info
}

fn cinema(path: &str) -> Vec<u8> {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    root.pop();
    root.pop();
    root.push("cinema");
    root.push(path);
    std::fs::read(&root).unwrap_or_else(|error| panic!("cannot read {}: {error}", root.display()))
}

fn run_frames(frames: usize) {
    for _ in 0..frames {
        retro_run();
    }
}

#[test]
fn libretro_core_runs_gb_and_gba() {
    // A frontend that always accepts RGB565 and advertises no system directory.
    {
        let mut fe = frontend();
        fe.set_variable("mgba_use_bios", "OFF");
        fe.set_variable("mgba_skip_bios", "OFF");
        fe.set_variable("mgba_gb_model", "Autodetect");
    }

    retro_set_environment(Some(environment));
    retro_set_video_refresh(Some(video_refresh));
    retro_set_audio_sample(Some(audio_sample));
    retro_set_audio_sample_batch(Some(audio_batch));
    retro_set_input_poll(Some(input_poll));
    retro_set_input_state(Some(input_state));
    retro_set_controller_port_device(0, RETRO_DEVICE_JOYPAD);

    assert_eq!(retro_api_version(), RETRO_API_VERSION);
    retro_init();

    {
        let fe = frontend();
        assert_eq!(fe.pixel_format, RETRO_PIXEL_FORMAT_RGB565);
        assert!(fe.input_bitmasks);
        assert_eq!(fe.variables_advertised, api::VARIABLES.len());
    }

    let mut info = retro_system_info {
        library_name: null(),
        library_version: null(),
        valid_extensions: null(),
        need_fullpath: true,
        block_extract: true,
    };
    unsafe { retro_get_system_info(&raw mut info) };
    let extensions = unsafe { CStr::from_ptr(info.valid_extensions) }
        .to_str()
        .expect("extensions");
    assert_eq!(extensions, "gba|gb|gbc|sgb");
    assert!(!info.need_fullpath);
    let name = unsafe { CStr::from_ptr(info.library_name) }
        .to_str()
        .expect("name");
    assert_eq!(name, "mGBA");
    assert_eq!(retro_get_region(), RETRO_REGION_NTSC);
    assert!(!retro_load_game_special(0, null(), 0));

    // ---- Game Boy -------------------------------------------------------
    let gb = cinema("gb/acid/dmg-acid2/test.gb");
    let game = game_info(&gb);
    assert!(unsafe { retro_load_game(&raw const game) });
    assert_eq!(
        api::save_directory().as_deref(),
        Some("C:\\mgba-libretro-saves")
    );

    let av = av_info();
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (160, 144)
    );
    assert_eq!((av.geometry.max_width, av.geometry.max_height), (256, 224));
    assert_eq!(av.timing.sample_rate, 131_072.0);
    assert!(
        (av.timing.fps - 59.7275).abs() < 0.01,
        "fps {}",
        av.timing.fps
    );

    {
        let fe = frontend();
        assert!(fe.memory_maps >= 8, "GB memory maps: {}", fe.memory_maps);
        assert!(fe.memory_ptr_non_null);
    }

    // Start is held; the core must report it (GB Start is key bit 3).
    frontend().input_mask = 1 << RETRO_DEVICE_ID_JOYPAD_START;
    run_frames(20);
    assert_eq!(api::current_keys(), 1 << 3);
    assert!(frontend().polls >= 20);
    assert!(frontend().input_queries >= 20);

    {
        let fe = frontend();
        let video = fe.video.as_ref().expect("GB video frame");
        assert_eq!((video.width, video.height), (160, 144));
        assert_eq!(video.pitch, 160 * 2);
        assert!(fe.nonzero() > 1000, "GB nonzero bytes: {}", fe.nonzero());
        assert!(
            fe.audio_frames > 10_000,
            "GB audio frames: {}",
            fe.audio_frames
        );
    }

    let state_size = retro_serialize_size();
    assert!(state_size > 0, "GB state size");
    let mut state = vec![0u8; state_size];
    assert!(retro_serialize(
        state.as_mut_ptr().cast::<c_void>(),
        state.len()
    ));
    assert!(!retro_serialize(
        state.as_mut_ptr().cast::<c_void>(),
        state_size / 2
    ));
    run_frames(3);
    assert!(retro_unserialize(
        state.as_ptr().cast::<c_void>(),
        state.len()
    ));
    assert_eq!(retro_serialize_size(), state_size);

    // A malformed state must be rejected.
    assert!(!retro_unserialize(state.as_ptr().cast::<c_void>(), 4));
    retro_reset();
    run_frames(2);
    assert!(
        frontend()
            .video
            .as_ref()
            .is_some_and(|frame| frame.height == 144)
    );

    retro_unload_game();

    // Save-RAM exposure: `ramg-mbc3` has cartridge RAM.
    let ramg = cinema("gb/ramg-mbc3/test.gb");
    let game = game_info(&ramg);
    assert!(unsafe { retro_load_game(&raw const game) });
    let save_size = retro_get_memory_size(RETRO_MEMORY_SAVE_RAM);
    let save_data = retro_get_memory_data(RETRO_MEMORY_SAVE_RAM);
    assert!(save_size > 0, "GB save RAM size");
    assert!(!save_data.is_null(), "GB save RAM pointer");
    assert_eq!(retro_get_memory_size(RETRO_MEMORY_RTC), 0);
    unsafe { *save_data.cast::<u8>() = 0x5A };
    assert_eq!(unsafe { *save_data.cast::<u8>() }, 0x5A);
    retro_unload_game();

    // ---- Game Boy Advance ----------------------------------------------
    let gba = cinema("gba/blend/disabled-bg-semitrans-blend/test.gba");
    let game = game_info(&gba);
    assert!(unsafe { retro_load_game(&raw const game) });

    let av = av_info();
    assert_eq!(
        (av.geometry.base_width, av.geometry.base_height),
        (240, 160)
    );
    assert_eq!((av.geometry.max_width, av.geometry.max_height), (240, 160));
    assert_eq!(av.timing.sample_rate, 32_768.0);
    assert!(
        (av.timing.fps - 59.7275).abs() < 0.01,
        "fps {}",
        av.timing.fps
    );

    {
        let fe = frontend();
        assert!(fe.memory_maps >= 9, "GBA memory maps: {}", fe.memory_maps);
        assert!(fe.memory_ptr_non_null);
    }

    frontend().audio_frames = 0;
    frontend().input_mask = 0;
    run_frames(6);
    {
        let fe = frontend();
        let video = fe.video.as_ref().expect("GBA video frame");
        assert_eq!((video.width, video.height), (240, 160));
        assert_eq!(video.pitch, 240 * 2);
        assert!(fe.nonzero() > 1000, "GBA nonzero bytes: {}", fe.nonzero());
        assert!(
            fe.audio_frames > 1_000,
            "GBA audio frames: {}",
            fe.audio_frames
        );
    }

    // A+B+Right: retro ids 8, 0 and 7 map to core key bits 0, 1 and 4.
    frontend().input_mask = (1 << RETRO_DEVICE_ID_JOYPAD_A)
        | (1 << RETRO_DEVICE_ID_JOYPAD_B)
        | (1 << RETRO_DEVICE_ID_JOYPAD_RIGHT);
    retro_run();
    assert_eq!(api::current_keys(), 0b1_0011);
    frontend().input_mask = 0;

    let state_size = retro_serialize_size();
    assert!(state_size > 0, "GBA state size");
    let mut state = vec![0u8; state_size];
    assert!(retro_serialize(
        state.as_mut_ptr().cast::<c_void>(),
        state.len()
    ));
    run_frames(4);
    assert!(retro_unserialize(
        state.as_ptr().cast::<c_void>(),
        state.len()
    ));
    assert_eq!(retro_serialize_size(), state_size);
    run_frames(1);

    // CodeBreaker byte write at the top of EWRAM, applied on the next frame.
    const TARGET: u32 = 0x0203_FFFF;
    assert_eq!(api::read_u8(TARGET), Some(0));
    let code = CString::new(format!("3{:07X} 0042", TARGET & 0x0FFF_FFFF)).expect("cheat");
    unsafe { retro_cheat_set(0, true, code.as_ptr()) };
    assert!(api::cheat_operations() > 0);
    retro_run();
    assert_eq!(api::read_u8(TARGET), Some(0x42), "cheat write");
    retro_cheat_reset();
    assert_eq!(api::cheat_operations(), 0);

    retro_reset();
    run_frames(2);
    assert!(
        frontend()
            .video
            .as_ref()
            .is_some_and(|frame| frame.height == 160)
    );

    retro_unload_game();
    assert_eq!(retro_serialize_size(), 0);
    retro_deinit();

    // A frontend that rejects RGB565 must get XRGB8888 frames with a 4-byte pitch.
    frontend().reject_rgb565 = true;
    retro_init();
    assert_eq!(frontend().pixel_format, RETRO_PIXEL_FORMAT_XRGB8888);
    let game = game_info(&gba);
    assert!(unsafe { retro_load_game(&raw const game) });
    run_frames(4);
    {
        let fe = frontend();
        let video = fe.video.as_ref().expect("XRGB8888 frame");
        assert_eq!((video.width, video.height), (240, 160));
        assert_eq!(video.pitch, 240 * 4);
        assert!(
            fe.nonzero() > 1000,
            "XRGB8888 nonzero bytes: {}",
            fe.nonzero()
        );
    }
    retro_unload_game();
    frontend().reject_rgb565 = false;
    retro_deinit();
}

#[test]
fn cheat_line_parses() {
    let mut set = gba_cheats::GbaCheatSet::new(None);
    assert!(set.add_line("3203FFFF 0042", gba_cheats::cheat_type::AUTODETECT));
    assert!(
        !set.data.list.is_empty(),
        "operations: {}",
        set.data.list.len()
    );
    assert_eq!(
        mgba_libretro::cheats::gba_lines("3203FFFF 0042"),
        vec!["3203FFFF 0042"]
    );
}
