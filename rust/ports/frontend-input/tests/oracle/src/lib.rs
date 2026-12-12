//! Link shim for the C oracle built by `build.rs`.
//!
//! The differential tests import these declarations; the C symbols live in the archive the build
//! script compiles (`tests/support/oracle.c` plus `sdl-events.c` and its dependencies).

use core::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Observed {
    pub audio_wait: i32,
    pub rewinding: i32,
    pub fullscreen: i32,
    pub window_updated: i32,
    pub frame_callback: i32,
    pub pause_count: i32,
    pub unpause_count: i32,
    pub toggle_count: i32,
    pub reset_count: i32,
    pub load_slot: i32,
    pub save_slot: i32,
    pub screenshot_count: i32,
    pub debugger_count: i32,
    pub end_count: i32,
}

unsafe extern "C" {
    pub fn oracle_sdl_new() -> *mut c_void;
    pub fn oracle_sdl_free(handle: *mut c_void);
    pub fn oracle_sdl_query_key(handle: *mut c_void, input: i32) -> i32;
    pub fn oracle_sdl_query_controller(handle: *mut c_void, input: i32) -> i32;
    pub fn oracle_sdl_query_button(handle: *mut c_void, input: i32) -> i32;
    pub fn oracle_sdl_map_key(handle: *mut c_void, type_: i32, key: i32) -> i32;
    pub fn oracle_sdl_map_axis(handle: *mut c_void, type_: i32, axis: i32, value: i32) -> i32;
    pub fn oracle_sdl_map_hat(handle: *mut c_void, type_: i32, hat: i32, direction: i32) -> i32;
    pub fn oracle_sdl_query_axis(
        handle: *mut c_void,
        type_: i32,
        axis: i32,
        high: *mut i32,
        low: *mut i32,
        dead_high: *mut i32,
        dead_low: *mut i32,
    ) -> i32;
    pub fn oracle_sdl_query_hat(
        handle: *mut c_void,
        type_: i32,
        hat: i32,
        up: *mut i32,
        right: *mut i32,
        down: *mut i32,
        left: *mut i32,
    ) -> i32;
    pub fn oracle_sdl_bind_key(handle: *mut c_void, type_: i32, key: i32, input: i32);
    pub fn oracle_sdl_bind_axis(
        handle: *mut c_void,
        type_: i32,
        axis: i32,
        high: i32,
        low: i32,
        dead_high: i32,
        dead_low: i32,
    );
    pub fn oracle_sdl_bind_hat(
        handle: *mut c_void,
        type_: i32,
        hat: i32,
        up: i32,
        right: i32,
        down: i32,
        left: i32,
    );
    pub fn oracle_sdl_key(handle: *mut c_void, keycode: i32, modifiers: i32, down: i32);
    pub fn oracle_sdl_button(handle: *mut c_void, button: i32, down: i32);
    pub fn oracle_sdl_axis(handle: *mut c_void, axis: i32, value: i32);
    pub fn oracle_sdl_observe(handle: *mut c_void, out: *mut Observed);
    pub fn oracle_sdl_keys(handle: *mut c_void) -> u32;
    pub fn oracle_sdl_set_keys(handle: *mut c_void, keys: u32);
}
