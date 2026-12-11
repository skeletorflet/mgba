//! Differential tests for the RTC and rumble parts of `src/core/interface.c`.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use core_interface::{
    CoreClock, RTC_CUSTOM_START, RtcCustom, RtcGenericSource, RtcGenericState, RtcOverride,
    RumbleIntegrator,
};

unsafe extern "C" {
    fn oracle_rtc_new() -> *mut c_void;
    fn oracle_rtc_free(handle: *mut c_void);
    fn oracle_rtc_set_clock(handle: *mut c_void, frames: u32, cycles: i32, frequency: i32);
    fn oracle_rtc_set_override(handle: *mut c_void, raw: i32);
    fn oracle_rtc_set_value(handle: *mut c_void, value: i64);
    fn oracle_rtc_get_override(handle: *mut c_void) -> i32;
    fn oracle_rtc_get_value(handle: *mut c_void) -> i64;
    fn oracle_rtc_unix_time(handle: *mut c_void) -> i64;
    fn oracle_rtc_sample(handle: *mut c_void);
    fn oracle_rtc_serialize(handle: *mut c_void, out: *mut u8, capacity: i32) -> i32;
    fn oracle_rtc_deserialize(handle: *mut c_void, data: *const u8, size: i32) -> i32;
    fn oracle_custom_attach(handle: *mut c_void, attach: i32);
    fn oracle_custom_set_sample(handle: *mut c_void, present: i32);
    fn oracle_custom_set_unix_time(handle: *mut c_void, present: i32, value: i64);
    fn oracle_custom_set_serialize(handle: *mut c_void, present: i32, payload: *const u8, size: i32);
    fn oracle_custom_set_deserialize(handle: *mut c_void, present: i32, result: i32);
    fn oracle_custom_sample_count(handle: *mut c_void) -> i32;
    fn oracle_custom_deserialize_count(handle: *mut c_void) -> i32;
    fn oracle_custom_deserialized_size(handle: *mut c_void) -> i32;
    fn oracle_custom_deserialized(handle: *mut c_void, out: *mut u8, capacity: i32) -> i32;

    fn oracle_rumble_new() -> *mut c_void;
    fn oracle_rumble_free(handle: *mut c_void);
    fn oracle_rumble_reset(handle: *mut c_void, enable: i32);
    fn oracle_rumble_set_rumble(handle: *mut c_void, enable: i32, since_last: u32);
    fn oracle_rumble_integrate(handle: *mut c_void, period: u32);
    fn oracle_rumble_module_reset(handle: *mut c_void);
    fn oracle_rumble_state(handle: *mut c_void) -> i32;
    fn oracle_rumble_time_on(handle: *mut c_void) -> u32;
    fn oracle_rumble_total_time(handle: *mut c_void) -> u32;
    fn oracle_rumble_level_count(handle: *mut c_void) -> i32;
    fn oracle_rumble_level_bits(handle: *mut c_void, index: i32) -> u32;
}

struct RtcOracle(*mut c_void);

impl RtcOracle {
    fn new() -> Self {
        let raw = unsafe { oracle_rtc_new() };
        assert!(!raw.is_null(), "oracle_rtc_new failed");
        Self(raw)
    }

    fn serialize(&self) -> Vec<u8> {
        let mut buffer = vec![0u8; 256];
        let size =
            unsafe { oracle_rtc_serialize(self.0, buffer.as_mut_ptr(), buffer.len() as i32) };
        assert!(size >= 0 && size as usize <= buffer.len(), "oracle size {size}");
        buffer.truncate(size as usize);
        buffer
    }

    fn deserialize(&self, bytes: &[u8]) -> bool {
        unsafe { oracle_rtc_deserialize(self.0, bytes.as_ptr(), bytes.len() as i32) != 0 }
    }
}

impl Drop for RtcOracle {
    fn drop(&mut self) {
        unsafe { oracle_rtc_free(self.0) };
    }
}

struct RumbleOracle(*mut c_void);

impl RumbleOracle {
    fn new() -> Self {
        let raw = unsafe { oracle_rumble_new() };
        assert!(!raw.is_null(), "oracle_rumble_new failed");
        Self(raw)
    }

    fn levels(&self) -> Vec<f32> {
        let count = unsafe { oracle_rumble_level_count(self.0) };
        (0..count)
            .map(|index| {
                f32::from_bits(unsafe { oracle_rumble_level_bits(self.0, index) })
            })
            .collect()
    }
}

impl Drop for RumbleOracle {
    fn drop(&mut self) {
        unsafe { oracle_rumble_free(self.0) };
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }

    fn signed(&mut self, magnitude: i64) -> i64 {
        let wide = (i64::from(self.next()) << 32) | i64::from(self.next());
        wide % magnitude - magnitude / 2
    }
}

struct FakeCore {
    frames: Cell<u32>,
    cycles: i32,
    frequency: i32,
}

impl FakeCore {
    fn new(frames: u32, cycles: i32, frequency: i32) -> Self {
        Self {
            frames: Cell::new(frames),
            cycles,
            frequency,
        }
    }
}

impl CoreClock for FakeCore {
    fn frame_counter(&self) -> u32 {
        self.frames.get()
    }

    fn frame_cycles(&self) -> i32 {
        self.cycles
    }

    fn frequency(&self) -> i32 {
        self.frequency
    }
}

#[derive(Default)]
struct CustomState {
    samples: u32,
    unix_time: Option<i64>,
    serialize: Option<Vec<u8>>,
    deserialize_result: bool,
    deserialized: Vec<Vec<u8>>,
}

#[derive(Clone, Default)]
struct TestCustom(Rc<RefCell<CustomState>>);

impl RtcCustom for TestCustom {
    fn sample(&mut self) {
        self.0.borrow_mut().samples += 1;
    }

    fn unix_time(&mut self) -> Option<i64> {
        self.0.borrow().unix_time
    }

    fn serialize(&mut self) -> Option<Vec<u8>> {
        self.0.borrow().serialize.clone()
    }

    fn deserialize(&mut self, payload: &[u8]) -> bool {
        let mut state = self.0.borrow_mut();
        state.deserialized.push(payload.to_vec());
        state.deserialize_result
    }
}

#[test]
fn override_raw_round_trip() {
    for raw in [0, 1, 2, 3, 4, 5, 0xFFF, RTC_CUSTOM_START, RTC_CUSTOM_START + 7, -1, i32::MIN] {
        let value = RtcOverride::from_raw(raw);
        assert_eq!(value.to_raw(), raw);
        assert_eq!(value.is_custom(), !(0..=3).contains(&raw));
    }
}

#[test]
fn state_bytes_round_trip() {
    let state = RtcGenericState {
        r#type: -5,
        padding: 7,
        value: i64::MIN,
    };
    let bytes = state.to_bytes();
    assert_eq!(bytes.len(), RtcGenericState::SIZE);
    assert_eq!(RtcGenericState::from_bytes(&bytes), Some(state));
    assert_eq!(RtcGenericState::from_bytes(&bytes[..15]), None);
    assert_eq!(RtcGenericState::from_bytes(&[]), None);
}

#[test]
fn fixed_override_matches_c() {
    let oracle = RtcOracle::new();
    let values = [
        0i64,
        1,
        999,
        1000,
        1500,
        -1,
        -999,
        -1000,
        -1500,
        i64::MAX,
        i64::MIN,
    ];
    for value in values {
        let core = FakeCore::new(0, 280896, 16777216);
        let mut rtc = RtcGenericSource::new(&core);
        rtc.r#override = RtcOverride::Fixed;
        rtc.value = value;

        unsafe {
            oracle_rtc_set_override(oracle.0, 1);
            oracle_rtc_set_value(oracle.0, value);
            assert_eq!(
                rtc.unix_time(),
                oracle_rtc_unix_time(oracle.0),
                "value {value}"
            );
        }
    }
}

#[test]
fn fake_epoch_override_matches_c() {
    let oracle = RtcOracle::new();
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    for step in 0..500 {
        let frames = rng.next();
        let cycles = (rng.next() % 1_000_000) as i32 + 1;
        let frequency = (rng.next() % 200_000_000) as i32 + 1;
        let value = rng.signed(1_000_000_000_000);

        let core = FakeCore::new(frames, cycles, frequency);
        let mut rtc = RtcGenericSource::new(&core);
        rtc.r#override = RtcOverride::FakeEpoch;
        rtc.value = value;

        unsafe {
            oracle_rtc_set_clock(oracle.0, frames, cycles, frequency);
            oracle_rtc_set_override(oracle.0, 2);
            oracle_rtc_set_value(oracle.0, value);
            assert_eq!(
                rtc.unix_time(),
                oracle_rtc_unix_time(oracle.0),
                "step {step}: frames {frames} cycles {cycles} frequency {frequency} value {value}"
            );
        }
    }
}

#[test]
fn custom_unix_time_priority_matches_c() {
    let oracle = RtcOracle::new();
    let state = Rc::new(RefCell::new(CustomState {
        unix_time: Some(777),
        ..Default::default()
    }));
    let mut custom = TestCustom(Rc::clone(&state));
    let core = FakeCore::new(12, 280896, 16777216);
    let mut rtc = RtcGenericSource::with_custom(&core, &mut custom);

    unsafe {
        oracle_custom_attach(oracle.0, 1);
        oracle_custom_set_unix_time(oracle.0, 1, 777);

        // Built-in overrides never consult the custom source.
        for (raw, rust_override, value) in [
            (1, RtcOverride::Fixed, 5000i64),
            (2, RtcOverride::FakeEpoch, 5000),
            (RTC_CUSTOM_START, RtcOverride::Custom(RTC_CUSTOM_START), 5000),
        ] {
            rtc.r#override = rust_override;
            rtc.value = value;
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_set_value(oracle.0, value);
            assert_eq!(
                rtc.unix_time(),
                oracle_rtc_unix_time(oracle.0),
                "override {raw}"
            );
        }

        // The custom source wins for custom overrides.
        rtc.r#override = RtcOverride::Custom(RTC_CUSTOM_START + 1);
        oracle_rtc_set_override(oracle.0, RTC_CUSTOM_START + 1);
        assert_eq!(rtc.unix_time(), 777);
        assert_eq!(oracle_rtc_unix_time(oracle.0), 777);
    }
}

#[test]
fn sample_only_forwards_to_custom() {
    let oracle = RtcOracle::new();
    let state = Rc::new(RefCell::new(CustomState::default()));
    let mut custom = TestCustom(Rc::clone(&state));
    let core = FakeCore::new(0, 280896, 16777216);
    let mut rtc = RtcGenericSource::with_custom(&core, &mut custom);

    unsafe {
        oracle_custom_attach(oracle.0, 1);
        oracle_custom_set_sample(oracle.0, 1);

        for (raw, rust_override) in [
            (0, RtcOverride::NoOverride),
            (1, RtcOverride::Fixed),
            (2, RtcOverride::FakeEpoch),
            (3, RtcOverride::WallclockOffset),
        ] {
            rtc.r#override = rust_override;
            rtc.sample();
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_sample(oracle.0);
            assert_eq!(state.borrow().samples, 0, "built-in override {raw}");
            assert_eq!(oracle_custom_sample_count(oracle.0), 0);
        }

        for raw in [RTC_CUSTOM_START, RTC_CUSTOM_START + 3] {
            rtc.r#override = RtcOverride::Custom(raw);
            rtc.sample();
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_sample(oracle.0);
        }
        assert_eq!(state.borrow().samples, 2);
        assert_eq!(oracle_custom_sample_count(oracle.0), 2);

        // A custom override with no installed sample callback does nothing.
        struct SilentCustom;
        impl RtcCustom for SilentCustom {}
        let mut silent = SilentCustom;
        let mut silent_rtc = RtcGenericSource::with_custom(&core, &mut silent);
        silent_rtc.r#override = RtcOverride::Custom(RTC_CUSTOM_START);
        silent_rtc.sample();
        oracle_custom_set_sample(oracle.0, 0);
        oracle_rtc_sample(oracle.0);
        assert_eq!(state.borrow().samples, 2);
        assert_eq!(oracle_custom_sample_count(oracle.0), 2);
    }
}

#[test]
fn serialize_builtin_state_matches_c() {
    let oracle = RtcOracle::new();
    let mut rng = Rng(0xDEAD_BEEF_CAFE_1234);
    let raws = [0i32, 1, 2, 3, 5, -1, 0xFFF];
    for step in 0..200 {
        let raw = raws[step % raws.len()];
        let value = rng.signed(1 << 40);
        let core = FakeCore::new(0, 0, 1);
        let mut rtc = RtcGenericSource::new(&core);
        rtc.r#override = RtcOverride::from_raw(raw);
        rtc.value = value;

        let rust_bytes = rtc.serialize();
        unsafe {
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_set_value(oracle.0, value);
        }
        assert_eq!(rust_bytes, oracle.serialize(), "raw {raw} value {value}");
        assert_eq!(rust_bytes.len(), RtcGenericState::SIZE);
    }
}

#[test]
fn serialize_and_deserialize_custom_payload_matches_c() {
    let oracle = RtcOracle::new();
    let mut rng = Rng(0x5EED_1234_5678_9ABC);
    for step in 0..100 {
        let size = (rng.next() % 9) as usize;
        let payload: Vec<u8> = (0..size).map(|_| rng.next() as u8).collect();
        let raw = RTC_CUSTOM_START + (rng.next() % 4) as i32;
        let value = rng.signed(1 << 40);

        let state = Rc::new(RefCell::new(CustomState {
            serialize: Some(payload.clone()),
            deserialize_result: true,
            ..Default::default()
        }));
        let mut custom = TestCustom(Rc::clone(&state));
        let core = FakeCore::new(0, 0, 1);
        let mut rtc = RtcGenericSource::with_custom(&core, &mut custom);
        rtc.r#override = RtcOverride::Custom(raw);
        rtc.value = value;

        let rust_bytes = rtc.serialize();
        unsafe {
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_set_value(oracle.0, value);
            oracle_custom_attach(oracle.0, 1);
            oracle_custom_set_serialize(oracle.0, 1, payload.as_ptr(), payload.len() as i32);
        }
        let c_bytes = oracle.serialize();
        assert_eq!(rust_bytes, c_bytes, "step {step}: payload {payload:?}");
        assert_eq!(rust_bytes.len(), RtcGenericState::SIZE + payload.len());

        // Feed the C-produced item into both sides.
        rtc.r#override = RtcOverride::NoOverride;
        rtc.value = 5;
        assert!(rtc.deserialize(&c_bytes));
        assert_eq!(rtc.r#override, RtcOverride::Custom(raw));
        assert_eq!(rtc.value, value);
        assert_eq!(state.borrow().deserialized.last(), Some(&payload));

        unsafe {
            oracle_rtc_set_override(oracle.0, 0);
            oracle_rtc_set_value(oracle.0, 5);
            oracle_custom_set_deserialize(oracle.0, 1, 1);
        }
        assert!(oracle.deserialize(&rust_bytes));
        unsafe {
            assert_eq!(oracle_rtc_get_override(oracle.0), raw);
            assert_eq!(oracle_rtc_get_value(oracle.0), value);
            let mut received = vec![0u8; 64];
            let received_size =
                oracle_custom_deserialized(oracle.0, received.as_mut_ptr(), received.len() as i32);
            assert_eq!(received_size as usize, payload.len());
            assert_eq!(&received[..payload.len()], &payload[..]);
        }

        // Without a serialize callback the item is just the header.
        let empty_state = Rc::new(RefCell::new(CustomState::default()));
        let mut empty_custom = TestCustom(Rc::clone(&empty_state));
        let core = FakeCore::new(0, 0, 1);
        let mut empty_rtc = RtcGenericSource::with_custom(&core, &mut empty_custom);
        empty_rtc.r#override = RtcOverride::Custom(raw);
        empty_rtc.value = value;
        unsafe {
            oracle_custom_set_serialize(oracle.0, 0, payload.as_ptr(), 0);
            oracle_rtc_set_override(oracle.0, raw);
            oracle_rtc_set_value(oracle.0, value);
        }
        assert_eq!(empty_rtc.serialize().len(), RtcGenericState::SIZE);
        assert_eq!(oracle.serialize().len(), RtcGenericState::SIZE);
    }
}

#[test]
fn deserialize_rejects_short_items() {
    let oracle = RtcOracle::new();
    let core = FakeCore::new(0, 0, 1);
    let mut rtc = RtcGenericSource::new(&core);
    for len in 0..RtcGenericState::SIZE {
        let bytes = vec![0u8; len];
        assert!(!rtc.deserialize(&bytes), "length {len}");
        assert!(!oracle.deserialize(&bytes), "length {len}");
    }
}

#[test]
fn deserialize_custom_without_source_fails() {
    let oracle = RtcOracle::new();
    let core = FakeCore::new(0, 0, 1);
    let mut rtc = RtcGenericSource::new(&core);
    rtc.r#override = RtcOverride::Fixed;
    rtc.value = 9;

    let state = RtcGenericState {
        r#type: RTC_CUSTOM_START,
        padding: 0,
        value: 123,
    };
    let bytes = state.to_bytes();
    assert!(!rtc.deserialize(&bytes));
    assert_eq!(rtc.r#override, RtcOverride::Fixed);
    assert_eq!(rtc.value, 9);

    unsafe {
        oracle_custom_attach(oracle.0, 0);
        oracle_rtc_set_override(oracle.0, 1);
        oracle_rtc_set_value(oracle.0, 9);
    }
    assert!(!oracle.deserialize(&bytes));
    unsafe {
        assert_eq!(oracle_rtc_get_override(oracle.0), 1);
        assert_eq!(oracle_rtc_get_value(oracle.0), 9);
    }
}

#[test]
fn deserialize_custom_failure_keeps_state() {
    let oracle = RtcOracle::new();
    let state = Rc::new(RefCell::new(CustomState {
        deserialize_result: false,
        ..Default::default()
    }));
    let mut custom = TestCustom(Rc::clone(&state));
    let core = FakeCore::new(0, 0, 1);
    let mut rtc = RtcGenericSource::with_custom(&core, &mut custom);
    rtc.r#override = RtcOverride::Fixed;
    rtc.value = 9;

    let header = RtcGenericState {
        r#type: RTC_CUSTOM_START + 1,
        padding: 0,
        value: 123,
    }
    .to_bytes();
    let mut bytes = header.to_vec();
    bytes.extend_from_slice(&[1, 2, 3]);

    assert!(!rtc.deserialize(&bytes));
    assert_eq!(rtc.r#override, RtcOverride::Fixed);
    assert_eq!(rtc.value, 9);
    assert_eq!(state.borrow().deserialized, vec![vec![1, 2, 3]]);

    unsafe {
        oracle_custom_attach(oracle.0, 1);
        oracle_custom_set_deserialize(oracle.0, 1, 0);
        oracle_rtc_set_override(oracle.0, 1);
        oracle_rtc_set_value(oracle.0, 9);
    }
    assert!(!oracle.deserialize(&bytes));
    unsafe {
        assert_eq!(oracle_rtc_get_override(oracle.0), 1);
        assert_eq!(oracle_rtc_get_value(oracle.0), 9);
        assert_eq!(oracle_custom_deserialize_count(oracle.0), 1);
        assert_eq!(oracle_custom_deserialized_size(oracle.0), 3);
        let mut received = [0u8; 3];
        oracle_custom_deserialized(oracle.0, received.as_mut_ptr(), 3);
        assert_eq!(received, [1, 2, 3]);
    }
}

#[test]
fn deserialize_below_custom_start_restores_state() {
    let oracle = RtcOracle::new();
    let core = FakeCore::new(0, 0, 1);
    let mut rtc = RtcGenericSource::new(&core);
    let state = RtcGenericState {
        r#type: 5,
        padding: 0,
        value: -4242,
    };
    let bytes = state.to_bytes();
    assert!(rtc.deserialize(&bytes));
    assert_eq!(rtc.r#override, RtcOverride::Custom(5));
    assert_eq!(rtc.value, -4242);

    unsafe {
        oracle_rtc_set_override(oracle.0, 0);
        oracle_rtc_set_value(oracle.0, 0);
    }
    assert!(oracle.deserialize(&bytes));
    unsafe {
        assert_eq!(oracle_rtc_get_override(oracle.0), 5);
        assert_eq!(oracle_rtc_get_value(oracle.0), -4242);
    }
}

#[test]
fn rumble_integrator_matches_c() {
    let oracle = RumbleOracle::new();
    let levels = Rc::new(RefCell::new(Vec::new()));
    let captured = Rc::clone(&levels);
    let mut rust =
        RumbleIntegrator::with_rumble_callback(move |level| captured.borrow_mut().push(level));

    let mut rng = Rng(0xABCD_1234_5678_9F01);
    for step in 0..2000 {
        let enable = rng.bool();
        match rng.next() % 4 {
            0 => {
                rust.reset(enable);
                unsafe { oracle_rumble_reset(oracle.0, i32::from(enable)) };
            }
            1 => {
                let since_last = rng.next();
                rust.set_rumble(enable, since_last);
                unsafe { oracle_rumble_set_rumble(oracle.0, i32::from(enable), since_last) };
            }
            2 => {
                let period = rng.next();
                rust.integrate(period);
                unsafe { oracle_rumble_integrate(oracle.0, period) };
            }
            _ => {
                rust.integrate(0);
                unsafe { oracle_rumble_integrate(oracle.0, 0) };
            }
        }

        unsafe {
            assert_eq!(rust.state, oracle_rumble_state(oracle.0) != 0, "step {step}");
            assert_eq!(rust.time_on, oracle_rumble_time_on(oracle.0), "step {step}");
            assert_eq!(
                rust.total_time,
                oracle_rumble_total_time(oracle.0),
                "step {step}"
            );
        }

        let rust_levels = levels.borrow();
        let c_levels = oracle.levels();
        assert_eq!(rust_levels.len(), c_levels.len(), "step {step}");
        for (rust_level, c_level) in rust_levels.iter().zip(&c_levels) {
            assert_eq!(
                rust_level.to_bits(),
                c_level.to_bits(),
                "step {step}: {rust_level} vs {c_level}"
            );
        }
    }

    assert!(!levels.borrow().is_empty());
}

#[test]
fn rumble_module_reset_matches_c() {
    let oracle = RumbleOracle::new();
    let mut rust = RumbleIntegrator::new();

    rust.set_rumble(true, 100);
    unsafe { oracle_rumble_set_rumble(oracle.0, 1, 100) };
    rust.set_rumble(false, 50);
    unsafe { oracle_rumble_set_rumble(oracle.0, 0, 50) };
    rust.set_rumble(true, 30);
    unsafe { oracle_rumble_set_rumble(oracle.0, 1, 30) };
    assert_ne!(rust.total_time, 0);

    rust.reset_disabled();
    unsafe { oracle_rumble_module_reset(oracle.0) };

    unsafe {
        assert_eq!(rust.state, oracle_rumble_state(oracle.0) != 0);
        assert_eq!(rust.time_on, oracle_rumble_time_on(oracle.0));
        assert_eq!(rust.total_time, oracle_rumble_total_time(oracle.0));
        assert_eq!(oracle_rumble_level_count(oracle.0), 0);
    }
    assert!(!rust.state);
    assert_eq!(rust.time_on, 0);
    assert_eq!(rust.total_time, 0);
}

#[test]
fn rumble_without_callback_is_safe() {
    let mut integrator = RumbleIntegrator::new();
    integrator.integrate(100);
    integrator.set_rumble(true, 25);
    integrator.integrate(100);
    assert!(integrator.state);
    assert_eq!(integrator.time_on, 0);
    assert_eq!(integrator.total_time, 0);
}
