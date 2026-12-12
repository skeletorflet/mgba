//! The libretro C ABI: types, constants and callback aliases from `libretro.h`.
//!
//! Only the subset the core uses is declared. The layouts match `libretro.h` (C `bool` is one
//! byte, `size_t` is `usize`, `unsigned` is `c_uint`); the exported entry points live in
//! [`crate::api`].

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_void};

/// `RETRO_API_VERSION`.
pub const RETRO_API_VERSION: u32 = 1;

/// `RETRO_DEVICE_JOYPAD`.
pub const RETRO_DEVICE_JOYPAD: u32 = 1;
/// `RETRO_DEVICE_ID_JOYPAD_B`.
pub const RETRO_DEVICE_ID_JOYPAD_B: u32 = 0;
/// `RETRO_DEVICE_ID_JOYPAD_SELECT`.
pub const RETRO_DEVICE_ID_JOYPAD_SELECT: u32 = 2;
/// `RETRO_DEVICE_ID_JOYPAD_START`.
pub const RETRO_DEVICE_ID_JOYPAD_START: u32 = 3;
/// `RETRO_DEVICE_ID_JOYPAD_UP`.
pub const RETRO_DEVICE_ID_JOYPAD_UP: u32 = 4;
/// `RETRO_DEVICE_ID_JOYPAD_DOWN`.
pub const RETRO_DEVICE_ID_JOYPAD_DOWN: u32 = 5;
/// `RETRO_DEVICE_ID_JOYPAD_LEFT`.
pub const RETRO_DEVICE_ID_JOYPAD_LEFT: u32 = 6;
/// `RETRO_DEVICE_ID_JOYPAD_RIGHT`.
pub const RETRO_DEVICE_ID_JOYPAD_RIGHT: u32 = 7;
/// `RETRO_DEVICE_ID_JOYPAD_A`.
pub const RETRO_DEVICE_ID_JOYPAD_A: u32 = 8;
/// `RETRO_DEVICE_ID_JOYPAD_L`.
pub const RETRO_DEVICE_ID_JOYPAD_L: u32 = 10;
/// `RETRO_DEVICE_ID_JOYPAD_R`.
pub const RETRO_DEVICE_ID_JOYPAD_R: u32 = 11;
/// `RETRO_DEVICE_ID_JOYPAD_MASK`.
pub const RETRO_DEVICE_ID_JOYPAD_MASK: u32 = 256;

/// `RETRO_ENVIRONMENT_EXPERIMENTAL`.
pub const RETRO_ENVIRONMENT_EXPERIMENTAL: u32 = 0x10000;
/// `RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY`.
pub const RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY: u32 = 9;
/// `RETRO_ENVIRONMENT_SET_PIXEL_FORMAT`.
pub const RETRO_ENVIRONMENT_SET_PIXEL_FORMAT: u32 = 10;
/// `RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS`.
pub const RETRO_ENVIRONMENT_SET_INPUT_DESCRIPTORS: u32 = 11;
/// `RETRO_ENVIRONMENT_GET_VARIABLE`.
pub const RETRO_ENVIRONMENT_GET_VARIABLE: u32 = 15;
/// `RETRO_ENVIRONMENT_SET_VARIABLES`.
pub const RETRO_ENVIRONMENT_SET_VARIABLES: u32 = 16;
/// `RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE`.
pub const RETRO_ENVIRONMENT_GET_VARIABLE_UPDATE: u32 = 17;
/// `RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY`.
pub const RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY: u32 = 31;
/// `RETRO_ENVIRONMENT_SET_SYSTEM_AV_INFO`.
pub const RETRO_ENVIRONMENT_SET_SYSTEM_AV_INFO: u32 = 32;
/// `RETRO_ENVIRONMENT_SET_MEMORY_MAPS`.
pub const RETRO_ENVIRONMENT_SET_MEMORY_MAPS: u32 = 36 | RETRO_ENVIRONMENT_EXPERIMENTAL;
/// `RETRO_ENVIRONMENT_GET_INPUT_BITMASKS`.
pub const RETRO_ENVIRONMENT_GET_INPUT_BITMASKS: u32 = 51 | RETRO_ENVIRONMENT_EXPERIMENTAL;

/// `enum retro_pixel_format`.
pub const RETRO_PIXEL_FORMAT_0RGB1555: u32 = 0;
/// `RETRO_PIXEL_FORMAT_XRGB8888`.
pub const RETRO_PIXEL_FORMAT_XRGB8888: u32 = 1;
/// `RETRO_PIXEL_FORMAT_RGB565`.
pub const RETRO_PIXEL_FORMAT_RGB565: u32 = 2;

/// `RETRO_MEMORY_SAVE_RAM`.
pub const RETRO_MEMORY_SAVE_RAM: u32 = 0;
/// `RETRO_MEMORY_RTC`.
pub const RETRO_MEMORY_RTC: u32 = 1;

/// `RETRO_REGION_NTSC`.
pub const RETRO_REGION_NTSC: u32 = 0;

/// `RETRO_MEMDESC_CONST`.
pub const RETRO_MEMDESC_CONST: u64 = 1 << 0;

/// `retro_environment_t`.
pub type retro_environment_t = Option<extern "C" fn(cmd: u32, data: *mut c_void) -> bool>;
/// `retro_video_refresh_t`.
pub type retro_video_refresh_t =
    Option<extern "C" fn(data: *const c_void, width: u32, height: u32, pitch: usize)>;
/// `retro_audio_sample_t`.
pub type retro_audio_sample_t = Option<extern "C" fn(left: i16, right: i16)>;
/// `retro_audio_sample_batch_t`.
pub type retro_audio_sample_batch_t =
    Option<extern "C" fn(data: *const i16, frames: usize) -> usize>;
/// `retro_input_poll_t`.
pub type retro_input_poll_t = Option<extern "C" fn()>;
/// `retro_input_state_t`.
pub type retro_input_state_t =
    Option<extern "C" fn(port: u32, device: u32, index: u32, id: u32) -> i16>;

/// `struct retro_system_info`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct retro_system_info {
    pub library_name: *const c_char,
    pub library_version: *const c_char,
    pub valid_extensions: *const c_char,
    pub need_fullpath: bool,
    pub block_extract: bool,
}

/// `struct retro_game_geometry`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_game_geometry {
    pub base_width: u32,
    pub base_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub aspect_ratio: f32,
}

/// `struct retro_system_timing`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_system_timing {
    pub fps: f64,
    pub sample_rate: f64,
}

/// `struct retro_system_av_info`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_system_av_info {
    pub geometry: retro_game_geometry,
    pub timing: retro_system_timing,
}

/// `struct retro_game_info`.
#[repr(C)]
pub struct retro_game_info {
    pub path: *const c_char,
    pub data: *const c_void,
    pub size: usize,
    pub meta: *const c_char,
}

/// `struct retro_variable`.
#[repr(C)]
pub struct retro_variable {
    pub key: *const c_char,
    pub value: *const c_char,
}

/// `struct retro_input_descriptor`.
#[repr(C)]
pub struct retro_input_descriptor {
    pub port: u32,
    pub device: u32,
    pub index: u32,
    pub id: u32,
    pub description: *const c_char,
}

/// `struct retro_memory_descriptor`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct retro_memory_descriptor {
    pub flags: u64,
    pub ptr: *mut c_void,
    pub offset: usize,
    pub start: usize,
    pub select: usize,
    pub disconnect: usize,
    pub len: usize,
    pub addrspace: *const c_char,
}

/// `struct retro_memory_map`.
#[repr(C)]
pub struct retro_memory_map {
    pub descriptors: *const retro_memory_descriptor,
    pub num_descriptors: u32,
}
