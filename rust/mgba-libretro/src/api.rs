//! The exported libretro C entry points.
//!
//! # Threading
//!
//! A libretro core is a single instance driven by one frontend thread; the C mGBA core makes the
//! same assumption for its file-static state. Every entry point here borrows [`HOST`] for the
//! duration of its own call and never re-enters the frontend callbacks with a borrow live, except
//! for the callbacks it invokes directly (video, audio, input, environment), which the frontend
//! documents as re-entrant.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::{null, null_mut};
use std::sync::LazyLock;

use crate::ffi::*;
use crate::{Core, GlobalCell, Options, PixelFormat};

/// The core option subset, advertised through `RETRO_ENVIRONMENT_SET_VARIABLES`.
///
/// Key/default pairs; the value strings are the libretro `"Label; A|B"` form.
pub static VARIABLES: &[(&CStr, &CStr)] = &[
    (
        c"mgba_gb_model",
        c"Game Boy Model; Autodetect|Game Boy|Super Game Boy|Game Boy Color|Super Game Boy Color|Game Boy Advance",
    ),
    (c"mgba_use_bios", c"Use BIOS File if Found; ON|OFF"),
    (c"mgba_skip_bios", c"Skip BIOS Intro; OFF|ON"),
    (c"mgba_sgb_borders", c"Use Super Game Boy Borders; ON|OFF"),
    (
        c"mgba_audio_low_pass_filter",
        c"Audio Filter; disabled|enabled",
    ),
    (
        c"mgba_audio_low_pass_range",
        c"Audio Filter Level; 5|10|15|20|25|30|35|40|45|50|55|60|65|70|75|80|85|90|95",
    ),
    (
        c"mgba_allow_opposing_directions",
        c"Allow Opposing Directional Input; no|yes",
    ),
];

/// The GBA key index for each libretro joypad id: A, B, Select, Start, Right, Left, Up, Down,
/// R, L (the same order as `keymap[]` in the C core).
const KEYMAP: [u32; 10] = [
    RETRO_DEVICE_ID_JOYPAD_A,
    RETRO_DEVICE_ID_JOYPAD_B,
    RETRO_DEVICE_ID_JOYPAD_SELECT,
    RETRO_DEVICE_ID_JOYPAD_START,
    RETRO_DEVICE_ID_JOYPAD_RIGHT,
    RETRO_DEVICE_ID_JOYPAD_LEFT,
    RETRO_DEVICE_ID_JOYPAD_UP,
    RETRO_DEVICE_ID_JOYPAD_DOWN,
    RETRO_DEVICE_ID_JOYPAD_R,
    RETRO_DEVICE_ID_JOYPAD_L,
];

struct Host {
    env: retro_environment_t,
    video: retro_video_refresh_t,
    audio_sample: retro_audio_sample_t,
    audio_batch: retro_audio_sample_batch_t,
    input_poll: retro_input_poll_t,
    input_state: retro_input_state_t,
    use_bitmasks: bool,
    format: PixelFormat,
    core: Option<Core>,
    av: retro_system_av_info,
    options: Options,
    system_dir: Option<String>,
    save_dir: Option<String>,
    frame_counter: u64,
    keys: u32,
    audio_rate: u32,
}

impl Host {
    fn new() -> Self {
        Self {
            env: None,
            video: None,
            audio_sample: None,
            audio_batch: None,
            input_poll: None,
            input_state: None,
            use_bitmasks: false,
            format: PixelFormat::Rgb565,
            core: None,
            av: default_av(),
            options: Options::default(),
            system_dir: None,
            save_dir: None,
            frame_counter: 0,
            keys: 0,
            audio_rate: 32_768,
        }
    }
}

static HOST: GlobalCell<Option<Host>> = GlobalCell::new(None);

/// The one core instance, created on first use.
///
/// # Safety
///
/// Libretro drives the core from a single frontend thread; no other `HOST` reference may be live.
unsafe fn host() -> &'static mut Host {
    let slot = unsafe { HOST.get() };
    if slot.is_none() {
        *slot = Some(Host::new());
    }
    slot.as_mut().expect("host was just created")
}

fn default_av() -> retro_system_av_info {
    retro_system_av_info {
        geometry: retro_game_geometry {
            base_width: 240,
            base_height: 160,
            max_width: 240,
            max_height: 160,
            aspect_ratio: 240.0 / 160.0,
        },
        timing: retro_system_timing {
            fps: 16_777_216.0 / 280_896.0,
            sample_rate: 32_768.0,
        },
    }
}

static LIBRARY_VERSION: LazyLock<CString> = LazyLock::new(|| {
    CString::new(env!("CARGO_PKG_VERSION")).expect("the crate version has no NUL")
});

fn library_version() -> &'static CStr {
    LIBRARY_VERSION.as_c_str()
}

fn get_variable(env: retro_environment_t, key: &CStr) -> Option<String> {
    let env = env?;
    let mut variable = retro_variable {
        key: key.as_ptr(),
        value: null(),
    };
    let found = env(
        RETRO_ENVIRONMENT_GET_VARIABLE,
        (&raw mut variable).cast::<c_void>(),
    );
    if !found || variable.value.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(variable.value) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn get_directory(env: retro_environment_t, command: u32) -> Option<String> {
    let env = env?;
    let mut path: *const c_char = null();
    let found = env(command, (&raw mut path).cast::<c_void>());
    if !found || path.is_null() {
        return None;
    }
    Some(
        unsafe { CStr::from_ptr(path) }
            .to_string_lossy()
            .into_owned(),
    )
}

fn read_options(env: retro_environment_t) -> Options {
    let mut options = Options::default();
    if let Some(value) = get_variable(env, c"mgba_gb_model") {
        options.gb_model = value;
    }
    if let Some(value) = get_variable(env, c"mgba_use_bios") {
        options.use_bios = value == "ON";
    }
    if let Some(value) = get_variable(env, c"mgba_skip_bios") {
        options.skip_bios = value == "ON";
    }
    if let Some(value) = get_variable(env, c"mgba_sgb_borders") {
        options.sgb_borders = value == "ON";
    }
    if let Some(value) = get_variable(env, c"mgba_audio_low_pass_filter") {
        options.audio_low_pass_filter = value == "enabled";
    }
    if let Some(value) = get_variable(env, c"mgba_audio_low_pass_range")
        && let Ok(percent) = value.parse()
    {
        options.audio_low_pass_range = percent;
    }
    if let Some(value) = get_variable(env, c"mgba_allow_opposing_directions") {
        options.allow_opposing_directions = value == "yes";
    }
    options
}

fn poll_input(poll: retro_input_poll_t, state: retro_input_state_t, bitmasks: bool) -> u32 {
    let Some(state) = state else {
        return 0;
    };
    if let Some(poll) = poll {
        poll();
    }
    let mut keys = 0;
    if bitmasks {
        let mask = state(0, RETRO_DEVICE_JOYPAD, 0, RETRO_DEVICE_ID_JOYPAD_MASK) as u16;
        for (index, &id) in KEYMAP.iter().enumerate() {
            keys |= u32::from((mask >> id) & 1) << index;
        }
    } else {
        for (index, &id) in KEYMAP.iter().enumerate() {
            keys |= u32::from(state(0, RETRO_DEVICE_JOYPAD, 0, id) != 0) << index;
        }
    }
    keys
}

fn build_av(core: &Core) -> retro_system_av_info {
    let (width, height) = core.dimensions();
    let (max_width, max_height) = core.max_dimensions();
    retro_system_av_info {
        geometry: retro_game_geometry {
            base_width: width,
            base_height: height,
            max_width,
            max_height,
            aspect_ratio: width as f32 / height as f32,
        },
        timing: retro_system_timing {
            fps: core.fps(),
            sample_rate: f64::from(core.audio_rate()),
        },
    }
}

fn advertise_memory_maps(host: &mut Host) {
    let Some(env) = host.env else {
        return;
    };
    let Some(core) = host.core.as_mut() else {
        return;
    };
    let regions = core.memory_regions();
    let mut descriptors: Vec<retro_memory_descriptor> = regions
        .iter()
        .map(|region| retro_memory_descriptor {
            flags: region.flags,
            ptr: region.ptr.cast::<c_void>(),
            offset: region.offset,
            start: region.start,
            select: region.select,
            disconnect: 0,
            len: region.len,
            addrspace: null(),
        })
        .collect();
    let mut map = retro_memory_map {
        descriptors: descriptors.as_mut_ptr(),
        num_descriptors: descriptors.len() as u32,
    };
    let _ = env(
        RETRO_ENVIRONMENT_SET_MEMORY_MAPS,
        (&raw mut map).cast::<c_void>(),
    );
}

fn apply_live_options(host: &mut Host) {
    let env = host.env;
    let allow =
        get_variable(env, c"mgba_allow_opposing_directions").is_some_and(|value| value == "yes");
    let filter =
        get_variable(env, c"mgba_audio_low_pass_filter").is_some_and(|value| value == "enabled");
    let range = get_variable(env, c"mgba_audio_low_pass_range")
        .and_then(|value| value.parse().ok())
        .unwrap_or(60);
    if let Some(core) = host.core.as_mut() {
        core.set_allow_opposing_directions(allow);
        core.set_audio_low_pass(filter, range);
    }
}

fn audio_rate_changed(host: &mut Host) {
    let Some(core) = host.core.as_ref() else {
        return;
    };
    let rate = core.audio_rate();
    if rate == host.audio_rate {
        return;
    }
    host.audio_rate = rate;
    host.av = build_av(core);
    let Some(env) = host.env else {
        return;
    };
    let mut info = host.av;
    let _ = env(
        RETRO_ENVIRONMENT_SET_SYSTEM_AV_INFO,
        (&raw mut info).cast::<c_void>(),
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_api_version() -> u32 {
    RETRO_API_VERSION
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_environment(env: retro_environment_t) {
    let host = unsafe { host() };
    host.env = env;
    let Some(env) = env else {
        return;
    };
    let mut variables: Vec<retro_variable> = VARIABLES
        .iter()
        .map(|(key, value)| retro_variable {
            key: key.as_ptr(),
            value: value.as_ptr(),
        })
        .collect();
    variables.push(retro_variable {
        key: null(),
        value: null(),
    });
    let _ = env(
        RETRO_ENVIRONMENT_SET_VARIABLES,
        variables.as_mut_ptr().cast::<c_void>(),
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_video_refresh(video: retro_video_refresh_t) {
    unsafe { host() }.video = video;
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_audio_sample(audio: retro_audio_sample_t) {
    unsafe { host() }.audio_sample = audio;
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_audio_sample_batch(audio: retro_audio_sample_batch_t) {
    unsafe { host() }.audio_batch = audio;
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_input_poll(poll: retro_input_poll_t) {
    unsafe { host() }.input_poll = poll;
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_input_state(state: retro_input_state_t) {
    unsafe { host() }.input_state = state;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_info(info: *mut retro_system_info) {
    if info.is_null() {
        return;
    }
    unsafe {
        info.write(retro_system_info {
            library_name: c"mGBA".as_ptr(),
            library_version: library_version().as_ptr(),
            valid_extensions: c"gba|gb|gbc|sgb".as_ptr(),
            need_fullpath: false,
            block_extract: false,
        });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_get_system_av_info(info: *mut retro_system_av_info) {
    if info.is_null() {
        return;
    }
    let av = unsafe { host() }.av;
    unsafe { info.write(av) };
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_init() {
    let host = unsafe { host() };
    host.core = None;
    host.format = PixelFormat::Rgb565;

    let Some(env) = host.env else {
        return;
    };

    let mut format = RETRO_PIXEL_FORMAT_RGB565;
    if !env(
        RETRO_ENVIRONMENT_SET_PIXEL_FORMAT,
        (&raw mut format).cast::<c_void>(),
    ) {
        host.format = PixelFormat::Xrgb8888;
        let mut format = RETRO_PIXEL_FORMAT_XRGB8888;
        let _ = env(
            RETRO_ENVIRONMENT_SET_PIXEL_FORMAT,
            (&raw mut format).cast::<c_void>(),
        );
    }

    let mut descriptors = [
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_A, c"A"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_B, c"B"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_SELECT, c"Select"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_START, c"Start"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_RIGHT, c"Right"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_LEFT, c"Left"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_UP, c"Up"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_DOWN, c"Down"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_R, c"R"),
        input_descriptor(RETRO_DEVICE_ID_JOYPAD_L, c"L"),
        input_descriptor(0, c""),
    ];
    let _ = env(
        RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS,
        descriptors.as_mut_ptr().cast::<c_void>(),
    );

    host.use_bitmasks = env(RETRO_ENVIRONMENT_GET_INPUT_BITMASKS, null_mut());
}

const fn input_descriptor(id: u32, description: &'static CStr) -> retro_input_descriptor {
    retro_input_descriptor {
        port: 0,
        device: RETRO_DEVICE_JOYPAD,
        index: 0,
        id,
        description: description.as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_deinit() {
    let host = unsafe { host() };
    host.core = None;
    host.frame_counter = 0;
    host.keys = 0;
    host.audio_rate = 32_768;
    host.av = default_av();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_load_game(game: *const retro_game_info) -> bool {
    if game.is_null() {
        return false;
    }
    let host = unsafe { host() };
    let game = unsafe { &*game };
    let rom = if !game.data.is_null() && game.size != 0 {
        unsafe { std::slice::from_raw_parts(game.data.cast::<u8>(), game.size) }.to_vec()
    } else if !game.path.is_null() {
        let path = unsafe { CStr::from_ptr(game.path) }.to_string_lossy();
        match std::fs::read(path.as_ref()) {
            Ok(bytes) => bytes,
            Err(_) => return false,
        }
    } else {
        return false;
    };

    let env = host.env;
    host.system_dir = get_directory(env, RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY);
    host.save_dir = get_directory(env, RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY);
    host.options = read_options(env);

    let system_dir = host.system_dir.clone();
    let loaded = Core::load(rom, &host.options, host.format, system_dir.as_deref());
    let Ok(core) = loaded else {
        return false;
    };
    host.keys = 0;
    host.av = build_av(&core);
    host.audio_rate = core.audio_rate();
    host.frame_counter = 0;
    host.core = Some(core);
    advertise_memory_maps(host);
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_load_game_special(
    _game_type: u32,
    _info: *const retro_game_info,
    _num_info: usize,
) -> bool {
    false
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_unload_game() {
    let host = unsafe { host() };
    host.core = None;
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_reset() {
    let host = unsafe { host() };
    if let Some(core) = host.core.as_mut() {
        core.reset();
    }
    advertise_memory_maps(host);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_run() {
    let host = unsafe { host() };
    let input_poll = host.input_poll;
    let input_state = host.input_state;
    let use_bitmasks = host.use_bitmasks;
    let keys = poll_input(input_poll, input_state, use_bitmasks);
    host.keys = keys;

    let Some(core) = host.core.as_mut() else {
        return;
    };
    core.set_keys(keys);
    core.run_frame();
    host.frame_counter = host.frame_counter.wrapping_add(1);

    let video = host.video;
    let frame = core.frame();
    if let Some(video) = video {
        video(
            frame.data().as_ptr().cast::<c_void>(),
            frame.width() as u32,
            frame.height() as u32,
            frame.pitch(),
        );
    }
    if let Some(audio) = host.audio_batch
        && !core.audio().is_empty()
    {
        audio(core.audio().as_ptr(), core.audio().len() / 2);
    }

    let mut updated = false;
    if let Some(env) = host.env
        && env(
            RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE,
            (&raw mut updated).cast::<c_void>(),
        )
        && updated
    {
        apply_live_options(host);
    }
    audio_rate_changed(host);
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize_size() -> usize {
    let host = unsafe { host() };
    host.core.as_mut().map_or(0, |core| core.save_state().len())
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_serialize(data: *mut c_void, size: usize) -> bool {
    if data.is_null() {
        return false;
    }
    let host = unsafe { host() };
    let Some(core) = host.core.as_mut() else {
        return false;
    };
    let state = core.save_state();
    if size < state.len() {
        return false;
    }
    unsafe { std::ptr::copy_nonoverlapping(state.as_ptr(), data.cast::<u8>(), state.len()) };
    true
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_unserialize(data: *const c_void, size: usize) -> bool {
    if data.is_null() || size == 0 {
        return false;
    }
    let host = unsafe { host() };
    let Some(core) = host.core.as_mut() else {
        return false;
    };
    let state = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) };
    core.load_state(state)
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_cheat_reset() {
    if let Some(core) = unsafe { host() }.core.as_mut() {
        core.cheat_reset();
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn retro_cheat_set(_index: u32, enabled: bool, code: *const c_char) {
    if code.is_null() {
        return;
    }
    let code = unsafe { CStr::from_ptr(code) }.to_string_lossy();
    if let Some(core) = unsafe { host() }.core.as_mut() {
        core.cheat_set(enabled, &code);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_region() -> u32 {
    RETRO_REGION_NTSC
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_set_controller_port_device(_port: u32, _device: u32) {}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_data(id: u32) -> *mut c_void {
    if id != RETRO_MEMORY_SAVE_RAM {
        return null_mut();
    }
    let host = unsafe { host() };
    host.core
        .as_mut()
        .and_then(|core| core.save_ram())
        .map_or(null_mut(), |(pointer, _)| pointer.cast::<c_void>())
}

#[unsafe(no_mangle)]
pub extern "C" fn retro_get_memory_size(id: u32) -> usize {
    if id != RETRO_MEMORY_SAVE_RAM {
        return 0;
    }
    let host = unsafe { host() };
    host.core
        .as_mut()
        .and_then(|core| core.save_ram())
        .map_or(0, |(_, size)| size)
}

/// The key mask of the last frame, for the integration harness.
#[must_use]
pub fn current_keys() -> u32 {
    unsafe { host() }.keys
}

/// The number of decoded cheat operations, for the integration harness.
#[must_use]
pub fn cheat_operations() -> usize {
    unsafe { host() }
        .core
        .as_ref()
        .map_or(0, Core::cheat_operations)
}

/// The configured save directory reported by the frontend, for the integration harness.
#[must_use]
pub fn save_directory() -> Option<String> {
    unsafe { host() }.save_dir.clone()
}

/// One address-space read, for the integration harness.
#[must_use]
pub fn read_u8(address: u32) -> Option<u8> {
    unsafe { host() }
        .core
        .as_mut()
        .map(|core| core.bus_read8(address))
}
