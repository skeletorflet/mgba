//! Behavioural tests driven by a fake event source.
//!
//! These exercise what the differential tests cannot: the SDL 2 build has no hat events, and a
//! synthetic source can feed a precise sequence of buttons, axes and hats through [`Mapper`].

use feature_gui::remap::{GuiInputKeys, RemapMenu};
use frontend_input::gamepad::{Axis, Button, hat};
use frontend_input::keys::{Key, all, modifier};
use frontend_input::{
    Action, Applied, BINDING_BUTTON, BINDING_CONTROLLER, BINDING_KEY, Configuration, DEFAULT_HAT,
    GamepadEvent, Hotkeys, InputEvent, InputMap, Mapper, PlatformInfo, gba, input_key_sources,
};

/// A scripted event source: the frontend side of the input seam.
struct FakeSource {
    events: Vec<InputEvent>,
}

impl FakeSource {
    fn new(events: Vec<InputEvent>) -> Self {
        Self { events }
    }

    fn pump(&self, mapper: &Mapper, keys: &mut u32) -> Vec<Applied> {
        self.events
            .iter()
            .map(|event| mapper.apply(event, keys))
            .collect()
    }
}

fn button(button: Button, down: bool) -> InputEvent {
    InputEvent::Gamepad(GamepadEvent::Button { button, down })
}

fn axis(axis: Axis, value: i16) -> InputEvent {
    InputEvent::Gamepad(GamepadEvent::Axis { axis, value })
}

fn hat_event(hat_index: i32, direction: u32) -> InputEvent {
    InputEvent::Gamepad(GamepadEvent::Hat {
        hat: hat_index,
        direction,
    })
}

fn press(mapper: &Mapper, key: Key, modifiers: u16, keys: &mut u32) -> Action {
    mapper.apply_key(key, modifiers, true, keys).action
}

#[test]
fn fake_sources_drive_default_gamepad_bindings() {
    let mapper = Mapper::new_gba();
    let source = FakeSource::new(vec![
        button(Button::A, true),
        button(Button::B, true),
        button(Button::LEFT_SHOULDER, true),
        button(Button::RIGHT_SHOULDER, true),
        button(Button::START, true),
        button(Button::BACK, true),
        button(Button::DPAD_UP, true),
        button(Button::DPAD_RIGHT, true),
        button(Button::A, false),
        button(Button::DPAD_UP, false),
        button(Button::DPAD_RIGHT, false),
    ]);
    let mut keys = 0u32;
    let applied = source.pump(&mapper, &mut keys);
    assert_eq!(
        keys,
        gba::bit(gba::B)
            | gba::bit(gba::L)
            | gba::bit(gba::R)
            | gba::bit(gba::START)
            | gba::bit(gba::SELECT)
    );
    assert_eq!(applied[0].binding, gba::A);
    assert_eq!(applied[0].pressed, gba::bit(gba::A));
    assert_eq!(applied[8].binding, gba::A);
    assert_eq!(applied[8].released, gba::bit(gba::A));
}

#[test]
fn game_boy_uses_the_low_eight_bits() {
    // `enum GBKey` matches the first eight `GBAKey` slots, so a Game Boy frontend masks with 0xFF.
    let mapper = Mapper::new_gba();
    let mut keys = 0u32;
    for button in [
        Button::A,
        Button::B,
        Button::BACK,
        Button::START,
        Button::DPAD_RIGHT,
        Button::DPAD_LEFT,
        Button::DPAD_UP,
        Button::DPAD_DOWN,
    ] {
        mapper.apply_button(button, true, &mut keys);
    }
    assert_eq!(keys & 0xFF, 0xFF);
    mapper.apply_button(Button::LEFT_SHOULDER, true, &mut keys);
    mapper.apply_button(Button::RIGHT_SHOULDER, true, &mut keys);
    assert_eq!(keys & 0xFF, 0xFF);
    assert_eq!(keys & 0x300, 0x300);
}

#[test]
fn axis_thresholds_and_clear_before_set() {
    let mapper = Mapper::new_gba();
    let mut keys = 0u32;

    // Dead zones are strict inequalities around +/-0x4000.
    let cases = [
        (i16::MIN, gba::LEFT),
        (-0x4001, gba::LEFT),
        (-0x4000, -1),
        (-1, -1),
        (0, -1),
        (0x4000, -1),
        (0x4001, gba::RIGHT),
        (i16::MAX, gba::RIGHT),
    ];
    for (value, expected) in cases {
        let applied = mapper.apply_axis(BINDING_CONTROLLER, Axis::LEFT_X, value, &mut keys);
        assert_eq!(applied.binding, expected, "LEFT_X value {value}");
        let expected_mask = if expected < 0 { 0 } else { gba::bit(expected) };
        assert_eq!(keys, expected_mask, "LEFT_X value {value}");
    }

    // LEFT_Y is inverted relative to LEFT_X: negative is up. It only clears its own directions,
    // so the RIGHT held on LEFT_X survives.
    for (value, expected) in [(-0x4001, gba::UP), (0x4001, gba::DOWN)] {
        let applied = mapper.apply_axis(BINDING_CONTROLLER, Axis::LEFT_Y, value, &mut keys);
        assert_eq!(applied.binding, expected);
        assert_eq!(keys, gba::bit(expected) | gba::bit(gba::RIGHT));
    }

    // Moving through neutral releases the previous direction before the new one is added.
    keys = 0;
    let source = FakeSource::new(vec![
        axis(Axis::LEFT_X, i16::MAX),
        axis(Axis::LEFT_X, 0),
        axis(Axis::LEFT_X, i16::MIN),
        axis(Axis::LEFT_X, 0),
        axis(Axis::LEFT_Y, i16::MAX),
    ]);
    let applied = source.pump(&mapper, &mut keys);
    assert_eq!(applied[0].pressed, gba::bit(gba::RIGHT));
    // The C clears both directions of the axis and then adds the selected one, so the released
    // mask names both keys even when only one of them was held.
    assert_eq!(
        applied[1].released,
        gba::bit(gba::RIGHT) | gba::bit(gba::LEFT)
    );
    assert_eq!(applied[2].pressed, gba::bit(gba::LEFT));
    assert_eq!(applied[2].released, gba::bit(gba::RIGHT));
    assert_eq!(
        applied[3].released,
        gba::bit(gba::RIGHT) | gba::bit(gba::LEFT)
    );
    assert_eq!(applied[4].pressed, gba::bit(gba::DOWN));
    assert_eq!(keys, gba::bit(gba::DOWN));
}

#[test]
fn hats_resolve_each_direction_and_clear_stale_ones() {
    let mut mapper = Mapper::new_gba();
    mapper
        .map_mut()
        .bind_hat(BINDING_CONTROLLER, 0, &DEFAULT_HAT);
    let source = FakeSource::new(vec![
        hat_event(0, hat::UP),
        hat_event(0, hat::UP | hat::RIGHT),
        hat_event(0, hat::RIGHT),
        hat_event(0, hat::DOWN | hat::LEFT),
        hat_event(0, hat::NEUTRAL),
    ]);
    let mut keys = 0u32;
    let applied = source.pump(&mapper, &mut keys);
    assert_eq!(applied[0].pressed, gba::bit(gba::UP));
    assert_eq!(applied[1].pressed, gba::bit(gba::UP) | gba::bit(gba::RIGHT));
    assert_eq!(
        applied[2].released,
        gba::bit(gba::UP) | gba::bit(gba::DOWN) | gba::bit(gba::LEFT)
    );
    assert_eq!(
        applied[3].pressed,
        gba::bit(gba::DOWN) | gba::bit(gba::LEFT)
    );
    assert_eq!(
        applied[3].released,
        gba::bit(gba::UP) | gba::bit(gba::RIGHT)
    );
    assert_eq!(
        applied[4].released,
        gba::bit(gba::UP) | gba::bit(gba::RIGHT) | gba::bit(gba::DOWN) | gba::bit(gba::LEFT)
    );
    assert_eq!(keys, 0);

    // An unbound hat is ignored.
    let applied = mapper.apply_hat(BINDING_CONTROLLER, 7, hat::UP, &mut keys);
    assert_eq!(applied.pressed, 0);
    assert_eq!(applied.released, 0);
}

#[test]
fn legacy_sdl1_defaults_bind_axes_and_hat() {
    let mut mapper = Mapper::new_gba();
    mapper.bind_legacy_defaults();
    let mut keys = 0u32;
    let applied = mapper.apply_axis(BINDING_BUTTON, Axis::LEFT_X, i16::MAX, &mut keys);
    assert_eq!(applied.binding, gba::RIGHT);
    assert_eq!(keys, gba::bit(gba::RIGHT));
    let applied = mapper.apply_hat(BINDING_BUTTON, 0, hat::LEFT, &mut keys);
    assert_eq!(applied.pressed, gba::bit(gba::LEFT));
    assert_eq!(mapper.map().query_hat(BINDING_BUTTON, 0), Some(DEFAULT_HAT));
}

#[test]
fn hotkeys_follow_the_c_order_and_modifier_quirk() {
    let mut mapper = Mapper::new_gba();
    let mut keys = 0u32;

    assert_eq!(
        press(&mapper, Key::Tab, 0, &mut keys),
        Action::AudioWait(false)
    );
    assert_eq!(
        press(&mapper, Key::Tab, modifier::CTRL, &mut keys),
        Action::AudioWait(false)
    );
    assert_eq!(
        mapper.apply_key(Key::Tab, 0, false, &mut keys).action,
        Action::AudioWait(true)
    );
    assert_eq!(
        press(&mapper, Key::Backquote, 0, &mut keys),
        Action::Rewind(true)
    );
    assert_eq!(
        mapper.apply_key(Key::Backquote, 0, false, &mut keys).action,
        Action::Rewind(false)
    );
    assert_eq!(press(&mapper, Key::Backslash, 0, &mut keys), Action::Pause);
    assert_eq!(
        press(&mapper, Key::F, modifier::CTRL, &mut keys),
        Action::ToggleFullscreen
    );
    assert_eq!(
        press(&mapper, Key::P, modifier::CTRL, &mut keys),
        Action::TogglePause
    );
    assert_eq!(
        press(&mapper, Key::N, modifier::CTRL, &mut keys),
        Action::FrameAdvance
    );
    assert_eq!(
        press(&mapper, Key::R, modifier::CTRL, &mut keys),
        Action::Reset
    );
    assert_eq!(press(&mapper, Key::F1, 0, &mut keys), Action::LoadState(1));
    assert_eq!(press(&mapper, Key::F9, 0, &mut keys), Action::LoadState(9));
    assert_eq!(
        press(&mapper, Key::F1, modifier::SHIFT, &mut keys),
        Action::SaveState(1)
    );
    assert_eq!(
        press(&mapper, Key::F9, modifier::LSHIFT, &mut keys),
        Action::SaveState(9)
    );
    assert_eq!(press(&mapper, Key::F10, 0, &mut keys), Action::None);
    assert_eq!(press(&mapper, Key::F11, 0, &mut keys), Action::Debugger);
    assert_eq!(press(&mapper, Key::F12, 0, &mut keys), Action::Screenshot);

    // The C test is `modifiers & GUI_MOD != 0 && modifiers & GUI_MOD == modifiers`, so any
    // other modifier - including a lock - stops the shortcut from matching.
    assert_eq!(
        press(&mapper, Key::P, modifier::CTRL | modifier::SHIFT, &mut keys),
        Action::None
    );
    assert_eq!(
        press(&mapper, Key::P, modifier::CTRL | modifier::NUM, &mut keys),
        Action::None
    );
    assert_eq!(
        press(&mapper, Key::P, modifier::SHIFT, &mut keys),
        Action::None
    );

    // macOS uses Command instead of Control.
    mapper = mapper.with_hotkeys(Hotkeys::GUI);
    assert_eq!(
        press(&mapper, Key::P, modifier::GUI, &mut keys),
        Action::TogglePause
    );
    assert_eq!(
        press(&mapper, Key::P, modifier::CTRL, &mut keys),
        Action::None
    );

    // Num Lock does not stop an emulated key.
    mapper = mapper.with_hotkeys(Hotkeys::CTRL);
    let applied = mapper.apply_key(Key::X, modifier::NUM, true, &mut keys);
    assert_eq!(
        applied.action,
        Action::Emulated {
            key: gba::A,
            down: true
        }
    );
    assert_eq!(keys & gba::bit(gba::A), gba::bit(gba::A));
}

#[test]
fn a_bound_key_is_never_a_hotkey() {
    let mut mapper = Mapper::new_gba();
    mapper
        .map_mut()
        .bind_key(BINDING_KEY, Key::Tab.index(), gba::START);
    let mut keys = 0u32;
    let applied = mapper.apply_key(Key::Tab, 0, true, &mut keys);
    assert_eq!(
        applied.action,
        Action::Emulated {
            key: gba::START,
            down: true
        }
    );
    assert_eq!(keys, gba::bit(gba::START));
}

#[test]
fn remap_sources_are_dense_and_match_the_gui_shape() {
    let sources = input_key_sources();
    let keyboard = &sources[0];
    assert_eq!(keyboard.id, BINDING_KEY);
    assert_eq!(keyboard.name, "Keyboard");
    assert_eq!(keyboard.key_names.len(), Key::COUNT);
    assert_eq!(
        keyboard.key_names[Key::A.index() as usize].as_deref(),
        Some("A")
    );
    assert_eq!(
        keyboard.key_names[Key::Backquote.index() as usize].as_deref(),
        Some("`")
    );

    let controller = &sources[1];
    assert_eq!(controller.id, BINDING_CONTROLLER);
    assert_eq!(controller.name, "Controller");
    assert_eq!(controller.key_names.len(), Button::COUNT);
    for button in 0..Button::COUNT as i32 {
        let expected = Button::from_sdl(button).expect("in range").name();
        assert_eq!(
            controller.key_names[button as usize].as_deref(),
            Some(expected)
        );
    }
}

#[test]
fn gui_remap_menu_rebinds_keyboard_and_controller() {
    let sources = input_key_sources();
    let keyboard = GuiInputKeys {
        name: sources[0].name.clone(),
        id: sources[0].id,
        key_names: sources[0].key_names.clone(),
    };
    let controller = GuiInputKeys {
        name: sources[1].name.clone(),
        id: sources[1].id,
        key_names: sources[1].key_names.clone(),
    };

    let mut mapper = Mapper::new_gba();
    let mut interface = InputMap::new(PlatformInfo::new("gui", Vec::<String>::new()));

    let mut menu = RemapMenu::new(mapper.map(), &interface, &keyboard);
    let a = menu.index_of("A").expect("A row");
    let b = menu.index_of("B").expect("B row");
    assert_eq!(menu.items[a].state, Key::X.index() as u32 + 1);
    menu.items[a].state = Key::Q.index() as u32 + 1;
    menu.items[b].state = 0; // "Unmapped"
    let report = menu.apply(mapper.map_mut(), &mut interface);
    assert!(
        report
            .game_changes
            .contains(&(gba::A as usize, Key::Q.index()))
    );
    assert!(report.game_changes.contains(&(gba::B as usize, -1)));
    assert_eq!(
        mapper.map().query_binding(BINDING_KEY, gba::A),
        Key::Q.index()
    );
    assert_eq!(mapper.map().query_binding(BINDING_KEY, gba::B), -1);

    let mut keys = 0u32;
    mapper.apply_key(Key::Q, 0, true, &mut keys);
    assert_eq!(keys, gba::bit(gba::A));
    mapper.apply_key(Key::X, 0, true, &mut keys);
    assert_eq!(keys, gba::bit(gba::A), "X is no longer bound to A");

    // The same menu can retarget the controller map. Button B now presses GBA A.
    let mut menu = RemapMenu::new(mapper.map(), &interface, &controller);
    let row = menu.index_of("A").expect("game A row");
    assert_eq!(menu.items[row].state, Button::A.get() as u32 + 1);
    menu.items[row].state = Button::B.get() as u32 + 1;
    menu.apply(mapper.map_mut(), &mut interface);
    assert_eq!(
        mapper.map().query_binding(BINDING_CONTROLLER, gba::A),
        Button::B.get()
    );
    keys = 0;
    mapper.apply_button(Button::B, true, &mut keys);
    assert_eq!(keys, gba::bit(gba::A));
}

#[test]
fn configuration_round_trip_preserves_bindings() {
    let mut mapper = Mapper::new_gba();
    mapper.bind_legacy_defaults();
    let mut config = Configuration::new();
    mapper.save_config(&mut config);
    let text = config.write_string();
    assert!(text.contains("[gba.input.SDLK]"), "{text}");
    assert!(text.contains("[gba.input.SDLC]"), "{text}");

    let mut loaded = Mapper::empty_gba();
    let mut from_text = Configuration::new();
    assert!(from_text.read_str(&text));
    loaded.load_config(&from_text);

    for input in 0..gba::MAX as i32 {
        assert_eq!(
            loaded.map().query_binding(BINDING_KEY, input),
            mapper.map().query_binding(BINDING_KEY, input)
        );
        assert_eq!(
            loaded.map().query_binding(BINDING_CONTROLLER, input),
            mapper.map().query_binding(BINDING_CONTROLLER, input)
        );
    }
    for axis in 0..Axis::COUNT as i32 {
        assert_eq!(
            loaded.map().query_axis(BINDING_CONTROLLER, axis),
            mapper.map().query_axis(BINDING_CONTROLLER, axis)
        );
        assert_eq!(
            loaded.map().query_axis(BINDING_BUTTON, axis),
            mapper.map().query_axis(BINDING_BUTTON, axis)
        );
    }
    assert_eq!(loaded.map().query_hat(BINDING_BUTTON, 0), Some(DEFAULT_HAT));
}

#[test]
fn every_named_key_round_trips_through_sdl() {
    for key in all() {
        assert_eq!(
            Key::from_sdl_keycode(key.sdl_keycode()),
            Some(key),
            "key {key:?}"
        );
        assert!(!key.name().is_empty());
    }
}
