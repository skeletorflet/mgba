//! Differential tests for `src/core/input.c`.
//!
//! A [`Fixture`] keeps one C `mInputMap` and one Rust [`InputMap`] on the same platform/key
//! list, plus mirrored configurations, and asserts that every operation returns the same
//! value and leaves the same map and configuration state.

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;

use core_input::{
    Configuration, HatBindings, InputAxis, InputMap, PlatformInfo, get_custom_value,
    get_preferred_device_serial, get_preferred_device_type, set_custom_value,
    set_preferred_device_serial, set_preferred_device_type,
};

const SDLK: u32 = 0x5344_4C4B;
const SDLC: u32 = 0x5344_4C43;
const OTHER: u32 = 0x0102_0304;

unsafe extern "C" {
    fn oracle_input_new(
        platform: *const c_char,
        keys: *const *const c_char,
        n_keys: i32,
        hat_up: i32,
        hat_right: i32,
        hat_down: i32,
        hat_left: i32,
    ) -> *mut c_void;
    fn oracle_input_free(handle: *mut c_void);
    fn oracle_input_bind_key(handle: *mut c_void, type_: u32, key: i32, input: i32);
    fn oracle_input_unbind_key(handle: *mut c_void, type_: u32, input: i32);
    fn oracle_input_unbind_all_keys(handle: *mut c_void, type_: u32);
    fn oracle_input_key(handle: *mut c_void, type_: u32, key: i32) -> i32;
    fn oracle_input_key_bits(handle: *mut c_void, type_: u32, bits: u32, offset: u32) -> i32;
    fn oracle_input_query_binding(handle: *mut c_void, type_: u32, input: i32) -> i32;
    fn oracle_input_bind_axis(
        handle: *mut c_void,
        type_: u32,
        axis: i32,
        high: i32,
        low: i32,
        dead_high: i32,
        dead_low: i32,
    );
    fn oracle_input_unbind_axis(handle: *mut c_void, type_: u32, axis: i32);
    fn oracle_input_unbind_all_axes(handle: *mut c_void, type_: u32);
    fn oracle_input_map_axis(handle: *mut c_void, type_: u32, axis: i32, value: i32) -> i32;
    fn oracle_input_map_axis_bit(handle: *mut c_void, type_: u32, axis: i32, value: i32) -> i32;
    fn oracle_input_clear_axis(handle: *mut c_void, type_: u32, axis: i32, keys: i32) -> i32;
    fn oracle_input_query_axis(
        handle: *mut c_void,
        type_: u32,
        axis: i32,
        high: *mut i32,
        low: *mut i32,
        dead_high: *mut i32,
        dead_low: *mut i32,
    ) -> i32;
    fn oracle_input_enumerate_axes(
        handle: *mut c_void,
        type_: u32,
        axes: *mut i32,
        high: *mut i32,
        low: *mut i32,
        dead_high: *mut i32,
        dead_low: *mut i32,
        max: i32,
    ) -> i32;
    fn oracle_input_bind_hat(
        handle: *mut c_void,
        type_: u32,
        id: i32,
        up: i32,
        right: i32,
        down: i32,
        left: i32,
    );
    fn oracle_input_query_hat(
        handle: *mut c_void,
        type_: u32,
        id: i32,
        up: *mut i32,
        right: *mut i32,
        down: *mut i32,
        left: *mut i32,
    ) -> i32;
    fn oracle_input_map_hat(handle: *mut c_void, type_: u32, id: i32, direction: i32) -> i32;
    fn oracle_input_unbind_hat(handle: *mut c_void, type_: u32, id: i32);
    fn oracle_input_unbind_all_hats(handle: *mut c_void, type_: u32);
    fn oracle_input_config_read(handle: *mut c_void, text: *const c_void, size: usize) -> i32;
    fn oracle_input_config_write(handle: *mut c_void, out: *mut c_char, capacity: usize) -> i32;
    fn oracle_input_load(handle: *mut c_void, type_: u32) -> i32;
    fn oracle_input_save(handle: *mut c_void, type_: u32) -> i32;
    fn oracle_input_profile_load(handle: *mut c_void, type_: u32, profile: *const c_char) -> i32;
    fn oracle_input_profile_save(handle: *mut c_void, type_: u32, profile: *const c_char) -> i32;
    fn oracle_input_get_preferred_type(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        player: i32,
        out: *mut c_char,
        capacity: usize,
    ) -> i32;
    fn oracle_input_get_preferred_serial(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        player: i32,
        out: *mut c_char,
        capacity: usize,
    ) -> i32;
    fn oracle_input_set_preferred_type(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        player: i32,
        value: *const c_char,
    );
    fn oracle_input_set_preferred_serial(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        player: i32,
        value: *const c_char,
    );
    fn oracle_input_get_custom(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        key: *const c_char,
        profile: *const c_char,
        out: *mut c_char,
        capacity: usize,
    ) -> i32;
    fn oracle_input_set_custom(
        handle: *mut c_void,
        platform: *const c_char,
        type_: u32,
        key: *const c_char,
        value: *const c_char,
        profile: *const c_char,
    );
}

struct Fixture {
    handle: *mut c_void,
    info: PlatformInfo,
    map: InputMap,
    config: Configuration,
}

const KEYS: [&str; 6] = ["A", "B", "Select", "Start", "tiltX", "gyroY"];

impl Fixture {
    fn new(platform: &str, keys: &[&str]) -> Self {
        let platform_c = CString::new(platform).unwrap();
        let keys_c: Vec<CString> = keys.iter().map(|key| CString::new(*key).unwrap()).collect();
        let key_ptrs: Vec<*const c_char> = keys_c.iter().map(|key| key.as_ptr()).collect();
        let handle = unsafe {
            oracle_input_new(
                platform_c.as_ptr(),
                key_ptrs.as_ptr(),
                key_ptrs.len() as i32,
                -1,
                -1,
                -1,
                -1,
            )
        };
        assert!(!handle.is_null(), "oracle_input_new failed");
        let info = PlatformInfo::new(platform, keys.iter().copied());
        Self {
            handle,
            map: InputMap::new(info.clone()),
            info,
            config: Configuration::new(),
        }
    }

    fn keys(&self) -> &[String] {
        &self.info.key_ids
    }

    fn bind_key(&mut self, type_: u32, key: i32, input: i32) {
        unsafe { oracle_input_bind_key(self.handle, type_, key, input) };
        self.map.bind_key(type_, key, input);
        self.assert_bindings(type_);
    }

    fn unbind_key(&mut self, type_: u32, input: i32) {
        unsafe { oracle_input_unbind_key(self.handle, type_, input) };
        self.map.unbind_key(type_, input);
        self.assert_bindings(type_);
    }

    fn unbind_all_keys(&mut self, type_: u32) {
        unsafe { oracle_input_unbind_all_keys(self.handle, type_) };
        self.map.unbind_all_keys(type_);
        self.assert_bindings(type_);
    }

    fn key(&self, type_: u32, key: i32) -> i32 {
        let expected = unsafe { oracle_input_key(self.handle, type_, key) };
        let actual = self.map.key(type_, key);
        assert_eq!(actual, expected, "key({type_:#x}, {key})");
        actual
    }

    fn key_bits(&self, type_: u32, bits: u32, offset: u32) -> i32 {
        let expected = unsafe { oracle_input_key_bits(self.handle, type_, bits, offset) };
        let actual = self.map.key_bits(type_, bits, offset);
        assert_eq!(
            actual, expected,
            "key_bits({type_:#x}, {bits:#x}, {offset})"
        );
        actual
    }

    fn query_binding(&self, type_: u32, input: i32) -> i32 {
        let expected = unsafe { oracle_input_query_binding(self.handle, type_, input) };
        let actual = self.map.query_binding(type_, input);
        assert_eq!(actual, expected, "query_binding({type_:#x}, {input})");
        actual
    }

    fn bind_axis(&mut self, type_: u32, axis: i32, description: InputAxis) {
        unsafe {
            oracle_input_bind_axis(
                self.handle,
                type_,
                axis,
                description.high_direction,
                description.low_direction,
                i32::from(description.dead_high),
                i32::from(description.dead_low),
            );
        }
        self.map.bind_axis(type_, axis, &description);
        self.assert_axis(type_, axis);
    }

    fn unbind_axis(&mut self, type_: u32, axis: i32) {
        unsafe { oracle_input_unbind_axis(self.handle, type_, axis) };
        self.map.unbind_axis(type_, axis);
        self.assert_axis(type_, axis);
    }

    fn map_axis(&self, type_: u32, axis: i32, value: i16) -> i32 {
        let expected = unsafe { oracle_input_map_axis(self.handle, type_, axis, i32::from(value)) };
        let actual = self.map.map_axis(type_, axis, value);
        assert_eq!(actual, expected, "map_axis({type_:#x}, {axis}, {value})");
        actual
    }

    fn map_axis_bit(&self, type_: u32, axis: i32, value: i16) -> i32 {
        let expected =
            unsafe { oracle_input_map_axis_bit(self.handle, type_, axis, i32::from(value)) };
        let actual = self.map.map_axis_bit(type_, axis, value);
        assert_eq!(
            actual, expected,
            "map_axis_bit({type_:#x}, {axis}, {value})"
        );
        actual
    }

    fn clear_axis(&self, type_: u32, axis: i32, keys: i32) -> i32 {
        let expected = unsafe { oracle_input_clear_axis(self.handle, type_, axis, keys) };
        let actual = self.map.clear_axis(type_, axis, keys);
        assert_eq!(
            actual, expected,
            "clear_axis({type_:#x}, {axis}, {keys:#x})"
        );
        actual
    }

    fn assert_axis(&self, type_: u32, axis: i32) {
        let mut high = 0;
        let mut low = 0;
        let mut dead_high = 0;
        let mut dead_low = 0;
        let present = unsafe {
            oracle_input_query_axis(
                self.handle,
                type_,
                axis,
                &mut high,
                &mut low,
                &mut dead_high,
                &mut dead_low,
            )
        } != 0;
        let actual = self.map.query_axis(type_, axis);
        assert_eq!(actual.is_some(), present, "query_axis({type_:#x}, {axis})");
        if let Some(actual) = actual {
            assert_eq!(actual.high_direction, high);
            assert_eq!(actual.low_direction, low);
            assert_eq!(i32::from(actual.dead_high), dead_high);
            assert_eq!(i32::from(actual.dead_low), dead_low);
        } else {
            assert_eq!(high, 0);
        }
    }

    fn assert_axes(&self, type_: u32) {
        let mut axes = [0i32; 64];
        let mut high = [0i32; 64];
        let mut low = [0i32; 64];
        let mut dead_high = [0i32; 64];
        let mut dead_low = [0i32; 64];
        let count = unsafe {
            oracle_input_enumerate_axes(
                self.handle,
                type_,
                axes.as_mut_ptr(),
                high.as_mut_ptr(),
                low.as_mut_ptr(),
                dead_high.as_mut_ptr(),
                dead_low.as_mut_ptr(),
                axes.len() as i32,
            )
        };
        let mut actual = Vec::new();
        self.map.enumerate_axes(type_, |axis, description| {
            actual.push((axis, *description));
        });
        assert_eq!(actual.len(), count as usize, "axis count for {type_:#x}");
        for (index, (axis, description)) in actual.iter().enumerate() {
            assert_eq!(*axis, axes[index], "axis order for {type_:#x}");
            assert_eq!(description.high_direction, high[index]);
            assert_eq!(description.low_direction, low[index]);
            assert_eq!(i32::from(description.dead_high), dead_high[index]);
            assert_eq!(i32::from(description.dead_low), dead_low[index]);
        }
    }

    fn bind_hat(&mut self, type_: u32, id: i32, bindings: HatBindings) {
        unsafe {
            oracle_input_bind_hat(
                self.handle,
                type_,
                id,
                bindings.up,
                bindings.right,
                bindings.down,
                bindings.left,
            );
        }
        self.map.bind_hat(type_, id, &bindings);
        self.assert_hat(type_, id);
    }

    fn unbind_hat(&mut self, type_: u32, id: i32) {
        unsafe { oracle_input_unbind_hat(self.handle, type_, id) };
        self.map.unbind_hat(type_, id);
        self.assert_hat(type_, id);
    }

    fn unbind_all_hats(&mut self, type_: u32) {
        unsafe { oracle_input_unbind_all_hats(self.handle, type_) };
        self.map.unbind_all_hats(type_);
    }

    fn map_hat(&self, type_: u32, id: i32, direction: u32) -> i32 {
        let expected = unsafe { oracle_input_map_hat(self.handle, type_, id, direction as i32) };
        let actual = self.map.map_hat(type_, id, direction);
        assert_eq!(actual, expected, "map_hat({type_:#x}, {id}, {direction})");
        actual
    }

    fn assert_hat(&self, type_: u32, id: i32) {
        let mut up = 0;
        let mut right = 0;
        let mut down = 0;
        let mut left = 0;
        let present = unsafe {
            oracle_input_query_hat(
                self.handle,
                type_,
                id,
                &mut up,
                &mut right,
                &mut down,
                &mut left,
            )
        } != 0;
        let actual = self.map.query_hat(type_, id);
        assert_eq!(actual.is_some(), present, "query_hat({type_:#x}, {id})");
        if let Some(actual) = actual {
            assert_eq!(actual, HatBindings::new(up, right, down, left));
        }
    }

    fn config_read(&mut self, ini: &str) -> bool {
        let expected =
            unsafe { oracle_input_config_read(self.handle, ini.as_ptr().cast(), ini.len()) } != 0;
        let actual = self.config.read_str(ini);
        assert_eq!(actual, expected, "config read");
        expected
    }

    fn load(&mut self, type_: u32) -> bool {
        let expected = unsafe { oracle_input_load(self.handle, type_) } != 0;
        let actual = self.map.load(type_, &self.config);
        assert_eq!(actual, expected, "load({type_:#x})");
        expected
    }

    fn save(&mut self, type_: u32) {
        unsafe { oracle_input_save(self.handle, type_) };
        self.map.save(type_, &mut self.config);
        self.assert_config();
    }

    fn profile_load(&mut self, type_: u32, profile: &str) -> bool {
        let profile_c = CString::new(profile).unwrap();
        let expected =
            unsafe { oracle_input_profile_load(self.handle, type_, profile_c.as_ptr()) } != 0;
        let actual = self.map.load_profile(type_, &self.config, profile);
        assert_eq!(actual, expected, "profile_load({type_:#x}, {profile})");
        expected
    }

    fn profile_save(&mut self, type_: u32, profile: &str) {
        let profile_c = CString::new(profile).unwrap();
        unsafe { oracle_input_profile_save(self.handle, type_, profile_c.as_ptr()) };
        self.map.save_profile(type_, &mut self.config, profile);
        self.assert_config();
    }

    fn assert_config(&self) {
        let mut buffer = vec![0 as c_char; 1 << 16];
        let length =
            unsafe { oracle_input_config_write(self.handle, buffer.as_mut_ptr(), buffer.len()) };
        assert!(length >= 0);
        let expected = unsafe { CStr::from_ptr(buffer.as_ptr()) }
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            self.config.write_string(),
            expected,
            "configuration bytes differ"
        );
        assert_eq!(self.config.write_string().len(), length as usize);
    }

    fn assert_all(&self, type_: u32) {
        for input in -2..self.keys().len() as i32 + 2 {
            self.query_binding(type_, input);
        }
        for key in [-2, -1, 0, 1, 65, 66, 1000] {
            self.key(type_, key);
        }
        self.key_bits(type_, 0xFFFF_FFFF, 0);
        self.key_bits(type_, 0x00FF_00FF, 4);
        self.assert_axes(type_);
        for id in 0..6 {
            self.assert_hat(type_, id);
        }
    }

    fn assert_bindings(&self, type_: u32) {
        for input in -2..self.keys().len() as i32 + 2 {
            self.query_binding(type_, input);
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_input_free(self.handle) };
    }
}

fn c_string(value: Option<&str>) -> Option<String> {
    value.map(str::to_owned)
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, low: i32, high: i32) -> i32 {
        let span = (high - low + 1) as u64;
        low + (self.next() % span) as i32
    }

    fn pick_type(&mut self) -> u32 {
        [SDLK, SDLC, OTHER][(self.next() % 3) as usize]
    }
}

#[test]
fn fixed_bindings_and_queries_match() {
    let mut fixture = Fixture::new("gba", &KEYS);
    fixture.bind_key(SDLK, 65, 0);
    fixture.bind_key(SDLK, 66, 1);
    fixture.bind_key(SDLK, -1, 2);
    fixture.bind_key(SDLC, 200, 4);
    fixture.bind_key(SDLK, 0, -1);
    fixture.bind_key(SDLK, 0, KEYS.len() as i32);
    assert_eq!(fixture.key(SDLK, 65), 0);
    assert_eq!(fixture.key(SDLK, -1), 2);
    fixture.bind_key(SDLK, 7, 0);
    fixture.bind_key(SDLK, 8, 1);
    assert_eq!(fixture.key_bits(SDLK, 0b11, 7), 0b11);
    fixture.unbind_key(SDLK, 0);
    fixture.unbind_all_keys(SDLK);
    fixture.assert_all(SDLK);
    fixture.assert_all(SDLC);
    fixture.assert_all(OTHER);
    fixture.save(SDLK);
    fixture.save(SDLC);
}

#[test]
fn axes_match_and_follow_table_order() {
    let mut fixture = Fixture::new("gba", &KEYS);
    for axis in 0..40 {
        fixture.bind_axis(
            SDLK,
            axis,
            InputAxis::new(
                axis % 5,
                (axis + 2) % 5,
                (axis * 100) as i16,
                -(axis * 37) as i16,
            ),
        );
    }
    fixture.assert_axes(SDLK);
    fixture.save(SDLK);

    assert_eq!(fixture.map_axis(SDLK, 39, 5000), 4);
    assert_eq!(fixture.map_axis(SDLK, 39, -5000), 1);
    assert_eq!(fixture.map_axis(SDLK, 39, 0), -1);
    assert_eq!(fixture.map_axis_bit(SDLK, 39, 5000), 16);
    assert_eq!(fixture.clear_axis(SDLK, 39, 0xFF), 0xED);

    for axis in 0..40 {
        fixture.unbind_axis(SDLK, axis);
    }
    fixture.assert_axes(SDLK);
    fixture.save(SDLK);

    fixture.bind_axis(SDLK, 1, InputAxis::new(2, 3, 10, -10));
    fixture.bind_axis(SDLK, 2, InputAxis::new(2, 3, 20, -20));
    assert_eq!(
        fixture.map.query_axis(SDLK, 1),
        Some(&InputAxis::new(-1, -1, 10, -10))
    );
    fixture.assert_axes(SDLK);
}

#[test]
fn unbind_all_axes_leaves_queries_empty() {
    let mut fixture = Fixture::new("gba", &KEYS);
    for axis in 0..20 {
        fixture.bind_axis(SDLK, axis, InputAxis::new(1, 2, 0, 0));
    }
    unsafe { oracle_input_unbind_all_axes(fixture.handle, SDLK) };
    fixture.map.unbind_all_axes(SDLK);
    for axis in -2..24 {
        fixture.assert_axis(SDLK, axis);
    }
    assert_eq!(fixture.map_axis(SDLK, 3, 100), -1);
}

#[test]
fn hats_and_directions_match() {
    let mut fixture = Fixture::new("gba", &KEYS);
    fixture.bind_hat(SDLK, 0, HatBindings::new(0, 1, 2, 3));
    fixture.bind_hat(SDLK, 2, HatBindings::new(-1, 4, -1, 5));
    fixture.assert_hat(SDLK, 0);
    fixture.assert_hat(SDLK, 1);
    fixture.assert_hat(SDLK, 2);
    for direction in 0..=31 {
        fixture.map_hat(SDLK, 0, direction);
        fixture.map_hat(SDLK, 1, direction);
        fixture.map_hat(SDLK, 2, direction);
        fixture.map_hat(SDLK, 5, direction);
    }
    assert_eq!(fixture.map_hat(SDLK, 0, 15), 0b1111);
    assert_eq!(fixture.map_hat(SDLK, 2, 15), 0b110000);
    fixture.unbind_hat(SDLK, 0);
    fixture.assert_hat(SDLK, 0);
    fixture.unbind_all_hats(SDLK);
    fixture.assert_hat(SDLK, 2);
    fixture.save(SDLK);
}

#[test]
fn random_map_operations_match() {
    let mut fixture = Fixture::new("gba", &KEYS);
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let type_ = rng.pick_type();
        let n_keys = KEYS.len() as i32;
        match rng.next() % 14 {
            0 => {
                let key = rng.range(-3, n_keys * 2);
                let input = rng.range(-2, n_keys + 1);
                fixture.bind_key(type_, key, input);
            }
            1 => {
                let input = rng.range(-2, n_keys + 1);
                fixture.unbind_key(type_, input);
            }
            2 => fixture.unbind_all_keys(type_),
            3 => {
                let key = rng.range(-3, n_keys * 2);
                fixture.key(type_, key);
            }
            4 => {
                let bits = rng.next() as u32;
                let offset = (rng.next() % 40) as u32;
                fixture.key_bits(type_, bits, offset);
            }
            5 => {
                let axis = rng.range(-2, 40);
                let high = rng.range(-1, n_keys - 1);
                let low = rng.range(-1, n_keys - 1);
                let dead_high = rng.range(-2000, 2000) as i16;
                let dead_low = rng.range(-2000, 2000) as i16;
                fixture.bind_axis(type_, axis, InputAxis::new(high, low, dead_high, dead_low));
            }
            6 => {
                let axis = rng.range(-2, 40);
                fixture.unbind_axis(type_, axis);
            }
            7 => {
                let axis = rng.range(-2, 40);
                let value = rng.next() as i16;
                fixture.map_axis(type_, axis, value);
                fixture.map_axis_bit(type_, axis, value);
            }
            8 => {
                let axis = rng.range(-2, 40);
                let keys = rng.next() as i32;
                fixture.clear_axis(type_, axis, keys);
            }
            9 => {
                let axis = rng.range(-2, 40);
                fixture.assert_axis(type_, axis);
            }
            10 => {
                let id = rng.range(0, 5);
                let up = rng.range(-2, n_keys + 1);
                let right = rng.range(-2, n_keys + 1);
                let down = rng.range(-2, n_keys + 1);
                let left = rng.range(-2, n_keys + 1);
                fixture.bind_hat(type_, id, HatBindings::new(up, right, down, left));
            }
            11 => {
                let id = rng.range(0, 6);
                let direction = rng.next() as u32 & 0x1F;
                fixture.map_hat(type_, id, direction);
                fixture.assert_hat(type_, id);
            }
            12 => {
                let id = rng.range(0, 5);
                fixture.unbind_hat(type_, id);
            }
            _ => {
                let id = rng.range(0, 6);
                fixture.assert_hat(type_, id);
            }
        }
        if rng.next().is_multiple_of(211) {
            fixture.save(type_);
        }
        if rng.next().is_multiple_of(97) {
            fixture.assert_all(type_);
        }
    }
    for type_ in [SDLK, SDLC, OTHER] {
        fixture.assert_axes(type_);
        fixture.save(type_);
    }
}

const INI: &str = "\
[gba.input.SDLK]
keyA=65
keyB=66
keySelect=10x
keyStart=
keytiltX=99999999999999999
keygyroY=-7
axisAValue=12
axisAAxis=+3
axisBValue=-8
axisBAxis=-2
axisSelectValue=abc
axisSelectAxis=+7
axisStartValue=
axisStartAxis=x
axisStartAxis=+
axisgyroYValue=-500
axisgyroYAxis=-4294967290
keyUnknown=1
hat0Up=0
hat0Right=-1
hat0Down=2
hat0Left=3
hat1Up=100
hat1Right=101
hat1Down=102
hat1Left=103

[gba.input.SDLC]
keyA=200
axisAValue=3
axisAAxis=+1

[gba.input.]
keyA=1
axisBValue=5
axisBAxis=-1

[gba.input-profile.profile1]
keyA=90
keyB=91
axisAValue=4
axisAAxis=+2
hat0Up=9

[gba.input-profile.empty]
keyUnknown=2
";

#[test]
fn load_and_save_match_bytes() {
    let mut fixture = Fixture::new("gba", &KEYS);
    assert!(fixture.config_read(INI));
    for type_ in [SDLK, SDLC, 0, OTHER] {
        let loaded = fixture.load(type_);
        assert_eq!(loaded, type_ != OTHER);
        fixture.assert_all(type_);
        fixture.save(type_);
    }

    // A second load overwrites bindings from the same section.
    assert!(fixture.load(SDLK));
    fixture.assert_all(SDLK);
    fixture.save(SDLK);

    // Missing sections are not loaded.
    assert!(!fixture.load(0x1234_5678));
}

#[test]
fn hostiles_and_partial_hats_match() {
    let ini = "\
[gba.input.SDLK]
keyA= 65
keyB=+66
keySelect=6 6
keyStart=-0
axisAValue=100
axisAAxis=-5
axisBValue=200
axisBAxis=+5
axisSelectValue=-2147483648
axisSelectAxis=  3
axisStartValue=2147483647
axisStartAxis=+2147483648
axisgyroYValue=0x10
axisgyroYAxis=+
hat1Up=7
hat1Right=8
hat1Down=9
hat1Left=10
";
    let mut fixture = Fixture::new("gba", &KEYS);
    assert!(fixture.config_read(ini));
    assert!(fixture.load(SDLK));
    fixture.assert_all(SDLK);
    fixture.assert_hat(SDLK, 0);
    fixture.assert_hat(SDLK, 1);
    fixture.save(SDLK);
}

#[test]
fn profiles_match() {
    let mut fixture = Fixture::new("gba", &KEYS);
    assert!(fixture.config_read(INI));
    assert!(fixture.profile_load(SDLK, "profile1"));
    fixture.assert_all(SDLK);
    fixture.assert_hat(SDLK, 0);
    fixture.profile_save(SDLK, "profile1");
    fixture.profile_save(SDLC, "profile2");

    assert!(!fixture.profile_load(SDLK, "missing"));
    assert!(fixture.profile_load(SDLK, "empty"));
    fixture.assert_all(SDLK);
}

#[test]
fn device_and_custom_values_match() {
    let ini = "\
[gba.input.SDLK]
device0=keyboard
deviceSerial1=ABC123
tiltAxisX=7

[gba.input-profile.profile1]
tiltAxisX=9
tiltAxisY=10
";
    let mut fixture = Fixture::new("gba", &KEYS);
    assert!(fixture.config_read(ini));

    let mut buffer = vec![0 as c_char; 256];
    let platform = CString::new("gba").unwrap();
    let key = CString::new("tiltAxisX").unwrap();
    let profile = CString::new("profile1").unwrap();

    let length = unsafe {
        oracle_input_get_preferred_type(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            0,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    assert_eq!(
        get_preferred_device_type(&fixture.config, "gba", SDLK, 0),
        c_string(
            (length >= 0).then(|| unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_str().unwrap())
        )
        .as_deref()
    );
    assert_eq!(
        get_preferred_device_type(&fixture.config, "gba", SDLK, 1),
        None
    );

    let length = unsafe {
        oracle_input_get_preferred_serial(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            1,
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    assert_eq!(
        get_preferred_device_serial(&fixture.config, "gba", SDLK, 1),
        Some(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_str().unwrap())
    );
    assert_eq!(length, 6);
    assert_eq!(
        get_preferred_device_serial(&fixture.config, "gba", SDLK, 0),
        None
    );

    let length = unsafe {
        oracle_input_get_custom(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            key.as_ptr(),
            profile.as_ptr(),
            buffer.as_mut_ptr(),
            buffer.len(),
        )
    };
    assert_eq!(
        get_custom_value(&fixture.config, "gba", SDLK, "tiltAxisX", Some("profile1")),
        Some(unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_str().unwrap())
    );
    assert_eq!(length, 1);
    assert_eq!(
        get_custom_value(&fixture.config, "gba", SDLK, "tiltAxisX", Some("missing")),
        Some("7")
    );
    assert_eq!(
        get_custom_value(&fixture.config, "gba", SDLK, "tiltAxisX", None),
        Some("7")
    );

    set_preferred_device_type(&mut fixture.config, "gba", SDLK, 2, "controller");
    let value = CString::new("controller").unwrap();
    unsafe {
        oracle_input_set_preferred_type(fixture.handle, platform.as_ptr(), SDLK, 2, value.as_ptr());
    }
    let mut check = vec![0 as c_char; 256];
    let length = unsafe {
        oracle_input_get_preferred_type(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            2,
            check.as_mut_ptr(),
            check.len(),
        )
    };
    assert_eq!(
        get_preferred_device_type(&fixture.config, "gba", SDLK, 2),
        Some(unsafe { CStr::from_ptr(check.as_ptr()) }.to_str().unwrap())
    );
    assert_eq!(length, 10);

    set_preferred_device_serial(&mut fixture.config, "gba", SDLK, 2, "SER");
    let value = CString::new("SER").unwrap();
    unsafe {
        oracle_input_set_preferred_serial(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            2,
            value.as_ptr(),
        );
    }
    assert_eq!(
        get_preferred_device_serial(&fixture.config, "gba", SDLK, 2),
        Some("SER")
    );

    set_custom_value(
        &mut fixture.config,
        "gba",
        SDLK,
        "tiltAxisX",
        "11",
        Some("p2"),
    );
    let key2 = CString::new("tiltAxisX").unwrap();
    let value2 = CString::new("11").unwrap();
    let profile2 = CString::new("p2").unwrap();
    unsafe {
        oracle_input_set_custom(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            key2.as_ptr(),
            value2.as_ptr(),
            profile2.as_ptr(),
        );
    }
    assert_eq!(
        get_custom_value(&fixture.config, "gba", SDLK, "tiltAxisX", Some("p2")),
        Some("11")
    );
    fixture.assert_config();

    set_custom_value(&mut fixture.config, "gba", SDLK, "tiltAxisX", "12", None);
    unsafe {
        oracle_input_set_custom(
            fixture.handle,
            platform.as_ptr(),
            SDLK,
            key2.as_ptr(),
            CString::new("12").unwrap().as_ptr(),
            ptr::null(),
        );
    }
    fixture.assert_config();
    assert_eq!(
        get_custom_value(&fixture.config, "gba", SDLK, "tiltAxisX", None),
        Some("12")
    );
}

#[test]
fn empty_key_list_and_unknown_types_match() {
    let mut fixture = Fixture::new("gb", &[]);
    fixture.bind_key(SDLK, 0, 0);
    fixture.bind_key(SDLK, 0, -1);
    fixture.query_binding(SDLK, 0);
    fixture.key(SDLK, 0);
    fixture.key_bits(SDLK, 0xF, 0);
    fixture.bind_axis(SDLK, 0, InputAxis::new(-1, -1, 0, 0));
    fixture.map_axis(SDLK, 0, 100);
    fixture.save(SDLK);
    fixture.assert_all(SDLK);
    assert!(!fixture.load(SDLK));
    assert!(fixture.config_read("[gb.input.SDLK]\nkeyA=5\n"));
    assert!(fixture.load(SDLK));
    fixture.save(SDLK);
}

#[test]
fn long_names_are_truncated_like_snprintf() {
    let long_platform = "p".repeat(200);
    let long_key = "a".repeat(80);
    let mut fixture = Fixture::new(&long_platform, &[long_key.as_str()]);
    let ini = format!("[{}]\nkey{}={}\n", "p".repeat(127), "a".repeat(28), 65);
    assert!(fixture.config_read(&ini));
    assert!(fixture.load(SDLK));
    assert_eq!(fixture.query_binding(SDLK, 0), 65);
    fixture.save(SDLK);
}
