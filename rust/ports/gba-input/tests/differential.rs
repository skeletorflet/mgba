//! Differential tests for `src/gba/input.c`.
//!
//! One test dumps the C `GBAInputInfo` and compares the name, key ids in order, key values,
//! `GBA_KEY_MAX`/`GBA_KEY_NONE` and the hat directions with the Rust table. Another initializes
//! a real `mInputMap` from it and checks that the fresh map has no bindings and that binding
//! GBA key indices behaves like [`gba_input::input_map`].

use std::ffi::{CStr, c_char, c_void};

use gba_input::{
    GBA_KEY_MAX, GBA_KEY_NONE, GbaKey, HAT, KEY_IDS, PLATFORM_NAME, input_map, key_id,
    platform_info,
};

const SDLK: u32 = u32::from_be_bytes(*b"SDLK");

unsafe extern "C" {
    fn oracle_gba_platform_name() -> *const c_char;
    fn oracle_gba_key_count() -> i32;
    fn oracle_gba_key_id(index: i32) -> *const c_char;
    fn oracle_gba_hat_up() -> i32;
    fn oracle_gba_hat_right() -> i32;
    fn oracle_gba_hat_down() -> i32;
    fn oracle_gba_hat_left() -> i32;
    fn oracle_gba_key_values() -> *const i32;
    fn oracle_gba_key_none() -> i32;
    fn oracle_gba_key_max() -> i32;
    fn oracle_gba_map_new() -> *mut c_void;
    fn oracle_gba_map_free(handle: *mut c_void);
    fn oracle_gba_map_num_maps(handle: *mut c_void) -> i32;
    fn oracle_gba_map_info_is_global(handle: *mut c_void) -> i32;
    fn oracle_gba_map_platform_name(handle: *mut c_void) -> *const c_char;
    fn oracle_gba_map_bind_key(handle: *mut c_void, type_: u32, key: i32, input: i32);
    fn oracle_gba_map_key(handle: *mut c_void, type_: u32, key: i32) -> i32;
    fn oracle_gba_map_key_bits(handle: *mut c_void, type_: u32, bits: u32, offset: u32) -> i32;
    fn oracle_gba_map_query_binding(handle: *mut c_void, type_: u32, input: i32) -> i32;
}

fn c_string(value: *const c_char) -> String {
    assert!(!value.is_null(), "oracle returned a null string");
    // SAFETY: the oracle only returns pointers to NUL-terminated static or owned strings that
    // outlive the call.
    unsafe { CStr::from_ptr(value) }
        .to_str()
        .expect("oracle string is UTF-8")
        .to_owned()
}

/// Owns one C `mInputMap` initialized from `GBAInputInfo`.
struct OracleMap(*mut c_void);

impl OracleMap {
    fn new() -> Self {
        // SAFETY: the oracle allocates and initializes the map.
        let handle = unsafe { oracle_gba_map_new() };
        assert!(!handle.is_null(), "oracle_gba_map_new failed");
        Self(handle)
    }
}

impl Drop for OracleMap {
    fn drop(&mut self) {
        // SAFETY: the handle came from `oracle_gba_map_new` and is freed once.
        unsafe { oracle_gba_map_free(self.0) };
    }
}

#[test]
fn platform_name_matches() {
    // SAFETY: the oracle returns the static `GBAInputInfo.platformName`.
    let name = c_string(unsafe { oracle_gba_platform_name() });
    assert_eq!(name, PLATFORM_NAME);
    assert_eq!(platform_info().platform_name, PLATFORM_NAME);
}

#[test]
fn key_table_matches_in_order() {
    // SAFETY: the oracle returns `GBAInputInfo.nKeys`.
    assert_eq!(unsafe { oracle_gba_key_count() }, GBA_KEY_MAX as i32);
    // SAFETY: the oracle returns the `GBA_KEY_MAX` value from the C header.
    assert_eq!(unsafe { oracle_gba_key_max() }, GBA_KEY_MAX as i32);
    // SAFETY: the oracle returns `GBA_KEY_NONE`.
    assert_eq!(unsafe { oracle_gba_key_none() }, GBA_KEY_NONE);

    for (index, key) in GbaKey::ALL.into_iter().enumerate() {
        // SAFETY: `index` is within `GBAInputInfo.nKeys`.
        let c_key = c_string(unsafe { oracle_gba_key_id(index as i32) });
        assert_eq!(c_key, KEY_IDS[index], "key id at index {index}");
        assert_eq!(key_id(key), c_key, "Rust key id at index {index}");
    }

    // SAFETY: a negative index returns NULL.
    assert!(unsafe { oracle_gba_key_id(-1) }.is_null());
    // SAFETY: an index at `nKeys` returns NULL.
    assert!(unsafe { oracle_gba_key_id(GBA_KEY_MAX as i32) }.is_null());

    assert_eq!(platform_info().key_ids, KEY_IDS);
    assert_eq!(platform_info().n_keys(), GBA_KEY_MAX);
}

#[test]
fn key_values_and_bits_match() {
    // SAFETY: the oracle returns a static array of `GBA_KEY_MAX` ints.
    let values = unsafe {
        let pointer = oracle_gba_key_values();
        assert!(!pointer.is_null());
        std::slice::from_raw_parts(pointer, GBA_KEY_MAX)
    };

    for (index, key) in GbaKey::ALL.into_iter().enumerate() {
        assert_eq!(values[index], key as i32, "key value at index {index}");
        assert_eq!(key.index(), index);
        assert_eq!(key.mask(), 1u16 << index);
    }
}

#[test]
fn hat_matches() {
    // SAFETY: all four getters read static fields of `GBAInputInfo`.
    let (up, right, down, left) = unsafe {
        (
            oracle_gba_hat_up(),
            oracle_gba_hat_right(),
            oracle_gba_hat_down(),
            oracle_gba_hat_left(),
        )
    };
    assert_eq!(HAT, gba_input::HatBindings::new(up, right, down, left));
    let info = platform_info();
    assert_eq!(info.hat.up, GbaKey::Up as i32);
    assert_eq!(info.hat.right, GbaKey::Right as i32);
    assert_eq!(info.hat.down, GbaKey::Down as i32);
    assert_eq!(info.hat.left, GbaKey::Left as i32);
    assert_eq!((up, right, down, left), (6, 4, 7, 5));
}

#[test]
fn init_leaves_no_bindings() {
    let oracle = OracleMap::new();
    // SAFETY: `oracle.0` is a valid map initialized by the oracle.
    unsafe {
        assert_eq!(oracle_gba_map_num_maps(oracle.0), 0);
        assert_eq!(oracle_gba_map_info_is_global(oracle.0), 1);
        assert_eq!(
            c_string(oracle_gba_map_platform_name(oracle.0)),
            PLATFORM_NAME
        );
    }

    let map = input_map();
    assert_eq!(*map.info(), platform_info());

    for key in GbaKey::ALL {
        // SAFETY: `oracle.0` is a valid map.
        let c_binding = unsafe { oracle_gba_map_query_binding(oracle.0, SDLK, key as i32) };
        assert_eq!(c_binding, GBA_KEY_NONE, "C default binding for {key:?}");
        assert_eq!(
            map.query_binding(SDLK, key as i32),
            GBA_KEY_NONE,
            "Rust default binding for {key:?}"
        );
        // SAFETY: `oracle.0` is a valid map.
        let c_key = unsafe { oracle_gba_map_key(oracle.0, SDLK, key as i32) };
        assert_eq!(c_key, GBA_KEY_NONE);
        assert_eq!(map.key(SDLK, key as i32), GBA_KEY_NONE);
    }

    // SAFETY: `oracle.0` is a valid map; no key is bound yet.
    assert_eq!(unsafe { oracle_gba_map_key_bits(oracle.0, SDLK, 0x3FF, 0) }, 0);
    assert_eq!(map.key_bits(SDLK, 0x3FF, 0), 0);
}

#[test]
fn bindings_match() {
    let oracle = OracleMap::new();
    let mut map = input_map();

    // Bind every GBA input to a distinct keyboard code, indexed in table order.
    for (index, key) in GbaKey::ALL.into_iter().enumerate() {
        let keyboard = 0x100 + index as i32;
        // SAFETY: `oracle.0` is a valid map.
        unsafe { oracle_gba_map_bind_key(oracle.0, SDLK, keyboard, key.index() as i32) };
        map.bind_key(SDLK, keyboard, key.index() as i32);
    }

    for (index, key) in GbaKey::ALL.into_iter().enumerate() {
        let keyboard = 0x100 + index as i32;
        // SAFETY: `oracle.0` is a valid map.
        let c_key = unsafe { oracle_gba_map_key(oracle.0, SDLK, keyboard) };
        assert_eq!(c_key, key as i32);
        assert_eq!(map.key(SDLK, keyboard), key as i32);

        let bits = 1u32;
        // SAFETY: `oracle.0` is a valid map.
        let c_bits = unsafe { oracle_gba_map_key_bits(oracle.0, SDLK, bits, keyboard as u32) };
        assert_eq!(c_bits, 1i32 << key.index());
        assert_eq!(map.key_bits(SDLK, bits, keyboard as u32), c_bits);

        // SAFETY: `oracle.0` is a valid map.
        let c_binding = unsafe { oracle_gba_map_query_binding(oracle.0, SDLK, key as i32) };
        assert_eq!(c_binding, keyboard);
        assert_eq!(map.query_binding(SDLK, key as i32), keyboard);
    }
}
