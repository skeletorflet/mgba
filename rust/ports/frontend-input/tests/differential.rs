//! Differential tests against `src/platform/sdl/sdl-events.c`.
//!
//! The C file is compiled with a fake SDL 2 header; `mSDLInitBindingsGBA`, `mSDLHandleEvent` and
//! the input map run for real. The oracle records the side effects the event handlers produce
//! (key bits, audio wait, rewind, pause/reset/savestate/debugger counters), which are compared
//! with [`Mapper`] and [`Hotkeys`].
//!
//! The C event handling uses frontend-global state, so every test takes `ORACLE_LOCK`.

use std::ffi::c_void;
use std::sync::Mutex;

use frontend_input::gamepad::{Axis, Button};
use frontend_input::keys::{Key, all, modifier, sdl_key};
use frontend_input::{
    Action, BINDING_BUTTON, BINDING_CONTROLLER, BINDING_KEY, DEFAULT_CONTROLLER_AXES,
    DEFAULT_CONTROLLER_BUTTONS, DEFAULT_KEYBOARD, InputAxis, Mapper, gba,
};

static ORACLE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ORACLE_LOCK
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

use frontend_input_oracle::{
    Observed, oracle_sdl_axis, oracle_sdl_bind_axis, oracle_sdl_bind_hat, oracle_sdl_bind_key,
    oracle_sdl_button, oracle_sdl_free, oracle_sdl_key, oracle_sdl_keys, oracle_sdl_map_axis,
    oracle_sdl_map_hat, oracle_sdl_map_key, oracle_sdl_new, oracle_sdl_observe,
    oracle_sdl_query_axis, oracle_sdl_query_button, oracle_sdl_query_controller,
    oracle_sdl_query_hat, oracle_sdl_query_key, oracle_sdl_set_keys,
};

struct Oracle(*mut c_void);

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { oracle_sdl_new() };
        assert!(!handle.is_null(), "oracle allocation failed");
        Self(handle)
    }

    fn key(&self, key: Key, modifiers: u16, down: bool) {
        unsafe {
            oracle_sdl_key(
                self.0,
                key.sdl_keycode(),
                i32::from(modifiers),
                i32::from(down),
            );
        }
    }

    fn button(&self, button: Button, down: bool) {
        unsafe { oracle_sdl_button(self.0, button.get(), i32::from(down)) };
    }

    fn axis(&self, axis: Axis, value: i16) {
        unsafe { oracle_sdl_axis(self.0, axis.get(), i32::from(value)) };
    }

    fn observed(&self) -> Observed {
        let mut observed = Observed::default();
        unsafe { oracle_sdl_observe(self.0, &mut observed) };
        observed
    }

    fn keys(&self) -> u32 {
        unsafe { oracle_sdl_keys(self.0) }
    }

    fn set_keys(&self, keys: u32) {
        unsafe { oracle_sdl_set_keys(self.0, keys) };
    }

    fn query_key(&self, input: i32) -> i32 {
        unsafe { oracle_sdl_query_key(self.0, input) }
    }

    fn query_controller(&self, input: i32) -> i32 {
        unsafe { oracle_sdl_query_controller(self.0, input) }
    }

    fn query_button(&self, input: i32) -> i32 {
        unsafe { oracle_sdl_query_button(self.0, input) }
    }

    fn map_key(&self, type_: u32, key: i32) -> i32 {
        unsafe { oracle_sdl_map_key(self.0, type_ as i32, key) }
    }

    fn map_axis(&self, type_: u32, axis: i32, value: i16) -> i32 {
        unsafe { oracle_sdl_map_axis(self.0, type_ as i32, axis, i32::from(value)) }
    }

    fn map_hat(&self, type_: u32, hat: i32, direction: i32) -> i32 {
        unsafe { oracle_sdl_map_hat(self.0, type_ as i32, hat, direction) }
    }

    fn query_axis(&self, type_: u32, axis: i32) -> Option<InputAxis> {
        let (mut high, mut low, mut dead_high, mut dead_low) = (0, 0, 0, 0);
        let found = unsafe {
            oracle_sdl_query_axis(
                self.0,
                type_ as i32,
                axis,
                &mut high,
                &mut low,
                &mut dead_high,
                &mut dead_low,
            )
        };
        (found != 0).then_some(InputAxis::new(high, low, dead_high as i16, dead_low as i16))
    }

    fn query_hat(&self, type_: u32, hat: i32) -> Option<[i32; 4]> {
        let (mut up, mut right, mut down, mut left) = (0, 0, 0, 0);
        let found = unsafe {
            oracle_sdl_query_hat(
                self.0,
                type_ as i32,
                hat,
                &mut up,
                &mut right,
                &mut down,
                &mut left,
            )
        };
        (found != 0).then_some([up, right, down, left])
    }

    fn bind_key(&self, type_: u32, key: i32, input: i32) {
        unsafe { oracle_sdl_bind_key(self.0, type_ as i32, key, input) };
    }

    fn bind_axis(&self, type_: u32, axis: i32, description: &InputAxis) {
        unsafe {
            oracle_sdl_bind_axis(
                self.0,
                type_ as i32,
                axis,
                description.high_direction,
                description.low_direction,
                i32::from(description.dead_high),
                i32::from(description.dead_low),
            );
        }
    }

    fn bind_hat(&self, type_: u32, hat: i32, up: i32, right: i32, down: i32, left: i32) {
        unsafe { oracle_sdl_bind_hat(self.0, type_ as i32, hat, up, right, down, left) };
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_sdl_free(self.0) };
    }
}

fn action_matches(action: Action, observed: &Observed) -> bool {
    // `pause_count`/`unpause_count` are deliberately not checked: pause-after-frame shortcuts use
    // a pause/unpause pair, while their distinguishing signal is `frame_callback`.
    let state = observed.audio_wait == 0
        && observed.rewinding == 0
        && observed.fullscreen == 0
        && observed.window_updated == 0
        && observed.frame_callback == 0;
    let quiet = observed.toggle_count == 0
        && observed.reset_count == 0
        && observed.screenshot_count == 0
        && observed.debugger_count == 0
        && observed.end_count == 0
        && observed.load_slot == 0
        && observed.save_slot == 0;
    match action {
        Action::Emulated { .. } | Action::None => quiet && state,
        Action::AudioWait(wait) => {
            quiet
                && observed.audio_wait == i32::from(wait)
                && observed.rewinding == 0
                && observed.fullscreen == 0
                && observed.window_updated == 0
                && observed.frame_callback == 0
        }
        Action::Rewind(rewind) => {
            quiet
                && observed.audio_wait == 0
                && observed.rewinding == i32::from(rewind)
                && observed.fullscreen == 0
                && observed.window_updated == 0
                && observed.frame_callback == 0
        }
        Action::Pause | Action::FrameAdvance => {
            quiet
                && observed.audio_wait == 0
                && observed.rewinding == 0
                && observed.fullscreen == 0
                && observed.window_updated == 0
                && observed.frame_callback == 1
        }
        Action::TogglePause => {
            observed.toggle_count == 1
                && observed.reset_count == 0
                && observed.screenshot_count == 0
                && observed.debugger_count == 0
                && observed.end_count == 0
                && observed.load_slot == 0
                && observed.save_slot == 0
                && state
        }
        Action::Reset => {
            observed.reset_count == 1
                && observed.toggle_count == 0
                && observed.screenshot_count == 0
                && observed.debugger_count == 0
                && observed.end_count == 0
                && observed.load_slot == 0
                && observed.save_slot == 0
                && state
        }
        Action::ToggleFullscreen => {
            quiet
                && observed.audio_wait == 0
                && observed.rewinding == 0
                && observed.fullscreen == 1
                && observed.window_updated == 1
                && observed.frame_callback == 0
        }
        Action::LoadState(slot) => {
            observed.load_slot == i32::from(slot)
                && observed.save_slot == 0
                && observed.toggle_count == 0
                && observed.reset_count == 0
                && observed.screenshot_count == 0
                && observed.debugger_count == 0
                && observed.end_count == 0
                && state
        }
        Action::SaveState(slot) => {
            observed.save_slot == i32::from(slot)
                && observed.load_slot == 0
                && observed.toggle_count == 0
                && observed.reset_count == 0
                && observed.screenshot_count == 0
                && observed.debugger_count == 0
                && observed.end_count == 0
                && state
        }
        Action::Screenshot => {
            observed.screenshot_count == 1
                && observed.toggle_count == 0
                && observed.reset_count == 0
                && observed.debugger_count == 0
                && observed.end_count == 0
                && observed.load_slot == 0
                && observed.save_slot == 0
                && state
        }
        Action::Debugger => {
            observed.debugger_count == 1
                && observed.toggle_count == 0
                && observed.reset_count == 0
                && observed.screenshot_count == 0
                && observed.end_count == 0
                && observed.load_slot == 0
                && observed.save_slot == 0
                && state
        }
    }
}

#[test]
fn default_tables_match_c() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mapper = Mapper::new_gba();

    for (slot, _) in DEFAULT_KEYBOARD.iter().enumerate() {
        let c = oracle.query_key(slot as i32);
        let rust = mapper.map().query_binding(BINDING_KEY, slot as i32);
        assert_eq!(
            Key::from_index(rust).map(Key::sdl_keycode),
            Some(c),
            "keyboard slot {slot} ({}) does not match the C table",
            gba::NAMES[slot]
        );
    }
    for input in 0..gba::MAX as i32 {
        let c = oracle.query_key(input);
        let rust = mapper.map().query_binding(BINDING_KEY, input);
        assert_eq!(
            Key::from_index(rust).map(Key::sdl_keycode),
            Some(c),
            "keyboard input {input}"
        );
    }

    for key in all() {
        let c = oracle.map_key(BINDING_KEY, key.sdl_keycode());
        let rust = mapper.map().key(BINDING_KEY, key.index());
        assert_eq!(rust, c, "keyboard key {key:?}");
    }
    for button in 0..Button::COUNT as i32 {
        let c = oracle.query_controller(button);
        let rust = mapper.map().query_binding(BINDING_CONTROLLER, button);
        assert_eq!(rust, c, "controller button {button}");
    }
    for &(button, input) in DEFAULT_CONTROLLER_BUTTONS {
        assert_eq!(oracle.map_key(BINDING_CONTROLLER, button.get()), input);
    }

    for axis in 0..Axis::COUNT as i32 {
        let c = oracle.query_axis(BINDING_CONTROLLER, axis);
        let rust = mapper.map().query_axis(BINDING_CONTROLLER, axis).copied();
        assert_eq!(rust, c, "controller axis {axis}");
    }
    for (axis, description) in DEFAULT_CONTROLLER_AXES {
        assert_eq!(
            oracle.query_axis(BINDING_CONTROLLER, axis.get()),
            Some(*description)
        );
    }

    for hat in -1..3 {
        assert_eq!(oracle.query_hat(BINDING_BUTTON, hat), None);
        assert_eq!(mapper.map().query_hat(BINDING_BUTTON, hat), None);
    }
    assert_eq!(oracle.query_button(0), -1);
    assert_eq!(mapper.map().query_binding(BINDING_BUTTON, 0), -1);
}

#[test]
fn keyboard_events_match_c() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mapper = Mapper::new_gba();
    let mut rust_keys = 0u32;

    let modifier_sets = [
        0,
        modifier::SHIFT,
        modifier::CTRL,
        modifier::CTRL | modifier::SHIFT,
        modifier::NUM,
        modifier::CAPS,
        modifier::NUM | modifier::CAPS,
        modifier::CTRL | modifier::NUM,
        modifier::ALT,
        modifier::GUI,
    ];
    for key in all() {
        for &modifiers in &modifier_sets {
            for down in [true, false] {
                oracle.key(key, modifiers, down);
                let action = mapper.apply_key(key, modifiers, down, &mut rust_keys);
                assert_eq!(
                    oracle.keys(),
                    rust_keys,
                    "key {key:?} modifiers {modifiers:#06x} down {down}: key bits"
                );
                assert!(
                    action_matches(action.action, &oracle.observed()),
                    "key {key:?} modifiers {modifiers:#06x} down {down}: action {action:?} vs {:?}",
                    oracle.observed()
                );

                let c_binding = if modifiers & !modifier::LOCKS == 0 {
                    oracle.map_key(BINDING_KEY, key.sdl_keycode())
                } else {
                    -1
                };
                match action.action {
                    Action::Emulated { key: binding, .. } => {
                        assert_eq!(binding, c_binding, "emulated binding for {key:?}");
                    }
                    _ => assert_eq!(c_binding, -1, "C bound {key:?} but no emulated action"),
                }
            }
        }
    }
}

#[test]
fn controller_buttons_match_c() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mapper = Mapper::new_gba();
    let mut rust_keys = 0u32;

    for raw in 0..Button::COUNT as i32 {
        let button = Button::from_sdl(raw).expect("button in range");
        for down in [true, false] {
            oracle.button(button, down);
            let applied = mapper.apply_button(button, down, &mut rust_keys);
            assert_eq!(oracle.keys(), rust_keys, "button {raw} down {down}");
            assert_eq!(
                applied.binding,
                oracle.map_key(BINDING_CONTROLLER, raw),
                "button {raw} binding"
            );
        }
    }
    oracle.set_keys(rust_keys);
}

#[test]
fn controller_axes_match_c() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mapper = Mapper::new_gba();
    let mut rust_keys = 0u32;

    let values = [
        i16::MIN,
        i16::MIN + 1,
        -0x4001,
        -0x4000,
        -1,
        0,
        1,
        0x4000,
        0x4001,
        i16::MAX,
    ];
    for raw in 0..Axis::COUNT as i32 {
        let axis = Axis::from_sdl(raw).expect("axis in range");
        for value in values {
            oracle.axis(axis, value);
            let applied = mapper.apply_axis(BINDING_CONTROLLER, axis, value, &mut rust_keys);
            assert_eq!(
                oracle.keys(),
                rust_keys,
                "axis {raw} value {value}: key bits"
            );
            assert_eq!(
                applied.binding,
                oracle.map_axis(BINDING_CONTROLLER, raw, value),
                "axis {raw} value {value}: binding"
            );
        }
        // Sweep across both dead zones to exercise the clear-before-set path.
        for value in [
            i16::MIN,
            0,
            i16::MAX,
            0,
            i16::MIN,
            -0x4000,
            0x4000,
            i16::MAX,
            0,
        ] {
            oracle.axis(axis, value);
            mapper.apply_axis(BINDING_CONTROLLER, axis, value, &mut rust_keys);
            assert_eq!(oracle.keys(), rust_keys, "axis {raw} sweep {value}");
        }
    }
}

#[test]
fn hat_and_axis_map_match_c_where_bound() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mut mapper = Mapper::new_gba();

    // The SDL 2 build has no hat events, so bind the GBA hat manually on both sides and compare
    // the map itself. Event resolution is covered behaviourally in `behavior.rs`.
    oracle.bind_hat(BINDING_BUTTON, 0, gba::UP, gba::RIGHT, gba::DOWN, gba::LEFT);
    mapper
        .map_mut()
        .bind_hat(BINDING_BUTTON, 0, &frontend_input::DEFAULT_HAT);
    assert_eq!(
        oracle.query_hat(BINDING_BUTTON, 0),
        Some([gba::UP, gba::RIGHT, gba::DOWN, gba::LEFT])
    );
    assert_eq!(
        mapper.map().query_hat(BINDING_BUTTON, 0),
        Some(frontend_input::DEFAULT_HAT)
    );
    for direction in 0..16 {
        assert_eq!(
            oracle.map_hat(BINDING_BUTTON, 0, direction),
            mapper.map().map_hat(BINDING_BUTTON, 0, direction as u32),
            "hat direction {direction}"
        );
    }

    // Rebind an axis and compare the mapping for the full value range.
    let description = InputAxis::new(gba::A, gba::B, 0x2000, -0x2000);
    oracle.bind_axis(BINDING_CONTROLLER, Axis::RIGHT_X.get(), &description);
    mapper
        .map_mut()
        .bind_axis(BINDING_CONTROLLER, Axis::RIGHT_X.get(), &description);
    for value in [i16::MIN, -0x2001, -0x2000, 0, 0x2000, 0x2001, i16::MAX] {
        assert_eq!(
            oracle.map_axis(BINDING_CONTROLLER, Axis::RIGHT_X.get(), value),
            mapper
                .map()
                .map_axis(BINDING_CONTROLLER, Axis::RIGHT_X.get(), value),
            "rebound axis value {value}"
        );
    }
}

#[test]
fn remapped_keyboard_and_buttons_match_c() {
    let _guard = lock();
    let oracle = Oracle::new();
    let mut mapper = Mapper::new_gba();
    let mut rust_keys = 0u32;

    oracle.bind_key(BINDING_KEY, Key::C.sdl_keycode(), gba::START);
    mapper
        .map_mut()
        .bind_key(BINDING_KEY, Key::C.index(), gba::START);
    assert_eq!(oracle.query_key(gba::START), Key::C.sdl_keycode());
    assert_eq!(
        mapper.map().query_binding(BINDING_KEY, gba::START),
        Key::C.index()
    );

    oracle.bind_key(BINDING_CONTROLLER, Button::Y.get(), gba::L);
    mapper
        .map_mut()
        .bind_key(BINDING_CONTROLLER, Button::Y.get(), gba::L);

    for (key, down) in [(Key::C, true), (Key::C, false)] {
        oracle.key(key, 0, down);
        let applied = mapper.apply_key(key, 0, down, &mut rust_keys);
        assert_eq!(oracle.keys(), rust_keys);
        assert_eq!(applied.binding, gba::START);
    }
    for down in [true, false] {
        oracle.button(Button::Y, down);
        let applied = mapper.apply_button(Button::Y, down, &mut rust_keys);
        assert_eq!(oracle.keys(), rust_keys);
        assert_eq!(applied.binding, gba::L);
    }
}

#[test]
fn sdl_keycode_table_matches_c_constants() {
    // The fake SDL header and `keys::sdl_key` must agree on the codes the oracle was built with.
    assert_eq!(Key::X.sdl_keycode(), 'x' as i32);
    assert_eq!(Key::Return.sdl_keycode(), sdl_key::RETURN);
    assert_eq!(Key::Up.sdl_keycode(), sdl_key::UP);
    assert_eq!(Key::Backquote.sdl_keycode(), sdl_key::BACKQUOTE);
    assert_eq!(Key::F9.sdl_keycode(), sdl_key::F9);
    assert_eq!(Key::from_sdl_keycode('z' as i32), Some(Key::Z));
    assert_eq!(Key::from_sdl_keycode(sdl_key::UP), Some(Key::Up));
    assert_eq!(Key::from_sdl_keycode(0x7FFF_FFFF), None);
    assert_eq!(frontend_input::keys::all().count(), 80);
}
