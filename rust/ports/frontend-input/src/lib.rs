//! Input mapping for mGBA frontends, ported from `src/platform/sdl/sdl-events.c`.
//!
//! The crate owns the parts of the SDL frontend that are independent of SDL itself:
//!
//! - [`Mapper::new_gba`] binds the default GBA keyboard map, game controller buttons and the left
//!   stick, exactly as `mSDLInitBindingsGBA` does for SDL 2.
//! - [`Mapper::apply`] turns keyboard, controller button, axis and hat events into emulated key
//!   bits, with the C axis dead-zone and clear-before-set behaviour.
//! - [`Hotkeys::classify`] reproduces `_mSDLHandleKeypress`: Tab audio wait, backquote rewind,
//!   pause, frame advance, reset, fullscreen, savestate slots and the debugger/screenshot keys.
//! - [`input_key_sources`] exposes dense key-name tables for the GUI remap menu, so bindings can
//!   be shown and rebound with `feature_gui::remap`.
//!
//! Bindings live in [`core_input::InputMap`] under the same map ids the SDL frontend uses
//! ([`BINDING_KEY`], [`BINDING_CONTROLLER`], [`BINDING_BUTTON`]), so loaded/saved configuration
//! sections keep mGBA's layout.
//!
//! Keyboard bindings use a dense [`Key`] index rather than raw SDL keycodes (see [`keys`]);
//! [`Key::sdl_keycode`] converts back. Controller buttons and axes keep SDL's enum numbering.
//! An mGBA configuration written by the SDL frontend stores SDL keycodes in the keyboard section,
//! so migrate those values through [`Key::from_sdl_keycode`]; this crate's own files store the
//! dense index.
//!
//! What is not covered: joystick tilt/gyro (`mSDLRotation`), rumble, screensaver handling and the
//! joystick hotplug bookkeeping. Those are SDL device concerns, not input-mapping semantics. The
//! SDL 1 fallback that binds axes 0/1 and hat 0 under [`BINDING_BUTTON`] is available through
//! [`Mapper::bind_legacy_defaults`].

#![forbid(unsafe_code)]

pub use core_input::{Configuration, HatBindings, InputAxis, InputMap, PlatformInfo};

pub mod gamepad;
pub mod hotkey;
pub mod keys;

pub use gamepad::{Axis, Button, hat};
pub use hotkey::{Action, Hotkeys};
pub use keys::{Key, modifier, sdl_key};

/// `SDL_BINDING_KEY`: keyboard bindings (`"SDLK"`).
pub const BINDING_KEY: u32 = 0x5344_4C4B;
/// `SDL_BINDING_BUTTON`: legacy joystick bindings (`"SDLB"`).
pub const BINDING_BUTTON: u32 = 0x5344_4C42;
/// `SDL_BINDING_CONTROLLER`: SDL game controller bindings (`"SDLC"`).
pub const BINDING_CONTROLLER: u32 = 0x5344_4C43;

/// The keyboard binding map id.
#[must_use]
pub const fn keyboard_binding() -> u32 {
    BINDING_KEY
}

/// Emulated GBA input slots, matching `enum GBAKey` and the `GBKey` low bits.
pub mod gba {
    /// `GBA_KEY_A`.
    pub const A: i32 = 0;
    /// `GBA_KEY_B`.
    pub const B: i32 = 1;
    /// `GBA_KEY_SELECT`.
    pub const SELECT: i32 = 2;
    /// `GBA_KEY_START`.
    pub const START: i32 = 3;
    /// `GBA_KEY_RIGHT`.
    pub const RIGHT: i32 = 4;
    /// `GBA_KEY_LEFT`.
    pub const LEFT: i32 = 5;
    /// `GBA_KEY_UP`.
    pub const UP: i32 = 6;
    /// `GBA_KEY_DOWN`: also `GB_KEY_DOWN`.
    pub const DOWN: i32 = 7;
    /// `GBA_KEY_R`.
    pub const R: i32 = 8;
    /// `GBA_KEY_L`.
    pub const L: i32 = 9;
    /// `GBA_KEY_MAX`.
    pub const MAX: usize = 10;

    /// Input slot names in `GBAInputInfo.keyId` order.
    pub const NAMES: [&str; MAX] = [
        "A", "B", "Select", "Start", "Right", "Left", "Up", "Down", "R", "L",
    ];

    /// Bit for a slot, matching `1 << key`.
    #[must_use]
    pub const fn bit(key: i32) -> u32 {
        1u32.wrapping_shl(key as u32)
    }
}

/// `GBAInputInfo`, including the SDL 1 hat bindings.
#[must_use]
pub fn gba_platform_info() -> PlatformInfo {
    PlatformInfo::new("gba", gba::NAMES).with_hat(HatBindings::new(
        gba::UP,
        gba::RIGHT,
        gba::DOWN,
        gba::LEFT,
    ))
}

/// Default keyboard bindings from `mSDLInitBindingsGBA` (SDL 2 branch).
pub const DEFAULT_KEYBOARD: &[(Key, i32)] = &[
    (Key::X, gba::A),
    (Key::Z, gba::B),
    (Key::A, gba::L),
    (Key::S, gba::R),
    (Key::Return, gba::START),
    (Key::Backspace, gba::SELECT),
    (Key::Up, gba::UP),
    (Key::Down, gba::DOWN),
    (Key::Left, gba::LEFT),
    (Key::Right, gba::RIGHT),
];

/// Default game controller button bindings from `mSDLInitBindingsGBA` (SDL 2 branch).
pub const DEFAULT_CONTROLLER_BUTTONS: &[(Button, i32)] = &[
    (Button::A, gba::A),
    (Button::B, gba::B),
    (Button::LEFT_SHOULDER, gba::L),
    (Button::RIGHT_SHOULDER, gba::R),
    (Button::START, gba::START),
    (Button::BACK, gba::SELECT),
    (Button::DPAD_UP, gba::UP),
    (Button::DPAD_DOWN, gba::DOWN),
    (Button::DPAD_LEFT, gba::LEFT),
    (Button::DPAD_RIGHT, gba::RIGHT),
];

/// Default game controller axis bindings from `mSDLInitBindingsGBA` (SDL 2 branch).
pub const DEFAULT_CONTROLLER_AXES: &[(Axis, InputAxis)] = &[
    (
        Axis::LEFT_X,
        InputAxis::new(gba::RIGHT, gba::LEFT, 0x4000, -0x4000),
    ),
    (
        Axis::LEFT_Y,
        InputAxis::new(gba::DOWN, gba::UP, 0x4000, -0x4000),
    ),
];

/// Default hat bindings from `GBAInputInfo.hat`, used by the SDL 1 branch.
pub const DEFAULT_HAT: HatBindings = HatBindings::new(gba::UP, gba::RIGHT, gba::DOWN, gba::LEFT);

/// SDL 1 default axes (`button` map, axes 0 and 1).
pub const LEGACY_AXES: &[(Axis, InputAxis)] = DEFAULT_CONTROLLER_AXES;

/// A game controller event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GamepadEvent {
    /// A button changed state.
    Button {
        /// SDL-numbered button.
        button: Button,
        /// Whether it was pressed.
        down: bool,
    },
    /// An axis moved.
    Axis {
        /// SDL-numbered axis.
        axis: Axis,
        /// SDL-style value: `-32768..=32767`.
        value: i16,
    },
    /// A hat changed direction.
    Hat {
        /// Hat index.
        hat: i32,
        /// [`hat`] direction bits.
        direction: u32,
    },
}

/// A frontend input event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// A keyboard key.
    Key {
        /// Key.
        key: Key,
        /// [`modifier`] bits.
        modifiers: u16,
        /// Whether it was pressed.
        down: bool,
    },
    /// A game controller event.
    Gamepad(GamepadEvent),
}

/// The result of applying one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// Frontend action for keyboard events.
    pub action: Action,
    /// Emulated input index for button/axis events, or `-1`.
    pub binding: i32,
    /// Key bits added.
    pub pressed: u32,
    /// Key bits removed.
    pub released: u32,
}

impl Applied {
    const fn none() -> Self {
        Self {
            action: Action::None,
            binding: -1,
            pressed: 0,
            released: 0,
        }
    }
}

/// One key source for the GUI remap menu, shaped like `struct GUIInputKeys`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputKeySource {
    /// Source name.
    pub name: String,
    /// Binding map id.
    pub id: u32,
    /// Key names indexed by the stored binding; `None` mirrors a null C entry.
    pub key_names: Vec<Option<String>>,
}

/// The keyboard source: every [`Key`] in binding-index order.
#[must_use]
pub fn keyboard_key_source() -> InputKeySource {
    InputKeySource {
        name: "Keyboard".to_owned(),
        id: BINDING_KEY,
        key_names: keys::all().map(|key| Some(key.name().to_owned())).collect(),
    }
}

/// The controller source: every [`BUTTON_NAMES`][gamepad::BUTTON_NAMES] entry in SDL order.
#[must_use]
pub fn controller_key_source() -> InputKeySource {
    InputKeySource {
        name: "Controller".to_owned(),
        id: BINDING_CONTROLLER,
        key_names: gamepad::BUTTON_NAMES
            .iter()
            .map(|name| Some((*name).to_owned()))
            .collect(),
    }
}

/// Both remappable input sources, in the order an SDL frontend would offer them.
#[must_use]
pub fn input_key_sources() -> [InputKeySource; 2] {
    [keyboard_key_source(), controller_key_source()]
}

/// A GBA input map with the SDL frontend's defaults.
pub struct Mapper {
    map: InputMap,
    hotkeys: Hotkeys,
}

impl Default for Mapper {
    fn default() -> Self {
        Self::new_gba()
    }
}

impl Mapper {
    /// An empty GBA map (no bindings).
    #[must_use]
    pub fn empty_gba() -> Self {
        Self {
            map: InputMap::new(gba_platform_info()),
            hotkeys: Hotkeys::default(),
        }
    }

    /// The GBA map with `mSDLInitBindingsGBA`'s SDL 2 defaults.
    #[must_use]
    pub fn new_gba() -> Self {
        let mut mapper = Self::empty_gba();
        bind_defaults(&mut mapper.map);
        mapper
    }

    /// Uses a different keyboard-shortcut modifier (for example [`Hotkeys::GUI`] on macOS).
    #[must_use]
    pub const fn with_hotkeys(mut self, hotkeys: Hotkeys) -> Self {
        self.hotkeys = hotkeys;
        self
    }

    /// The underlying binding map.
    #[must_use]
    pub fn map(&self) -> &InputMap {
        &self.map
    }

    /// The mutable binding map, for remapping and configuration round-trips.
    pub fn map_mut(&mut self) -> &mut InputMap {
        &mut self.map
    }

    /// The active shortcut modifier.
    #[must_use]
    pub const fn hotkeys(&self) -> Hotkeys {
        self.hotkeys
    }

    /// Re-applies the SDL 2 defaults, replacing existing bindings.
    pub fn reset_defaults(&mut self) {
        self.map = InputMap::new(gba_platform_info());
        bind_defaults(&mut self.map);
    }

    /// Adds the SDL 1 fallback bindings: axes 0/1 and hat 0 under [`BINDING_BUTTON`].
    pub fn bind_legacy_defaults(&mut self) {
        for (axis, description) in LEGACY_AXES {
            self.map.bind_axis(BINDING_BUTTON, axis.get(), description);
        }
        self.map.bind_hat(BINDING_BUTTON, 0, &DEFAULT_HAT);
    }

    /// Loads keyboard, controller and legacy button bindings from a configuration.
    ///
    /// This is `mSDLPlayerLoadConfig` plus the `mSDLJoystickLoad` map loads; the joystick-specific
    /// tilt and gyro custom values are not input mappings and are not handled here.
    pub fn load_config(&mut self, config: &Configuration) {
        self.map.load(BINDING_KEY, config);
        self.map.load(BINDING_CONTROLLER, config);
        self.map.load(BINDING_BUTTON, config);
    }

    /// Saves all three binding maps.
    pub fn save_config(&self, config: &mut Configuration) {
        self.map.save(BINDING_KEY, config);
        self.map.save(BINDING_CONTROLLER, config);
        self.map.save(BINDING_BUTTON, config);
    }

    /// Applies one event, updating `keys` (the emulated key bitfield).
    pub fn apply(&self, event: &InputEvent, keys: &mut u32) -> Applied {
        match *event {
            InputEvent::Key {
                key,
                modifiers,
                down,
            } => self.apply_key(key, modifiers, down, keys),
            InputEvent::Gamepad(GamepadEvent::Button { button, down }) => {
                self.apply_button(button, down, keys)
            }
            InputEvent::Gamepad(GamepadEvent::Axis { axis, value }) => {
                self.apply_axis(BINDING_CONTROLLER, axis, value, keys)
            }
            InputEvent::Gamepad(GamepadEvent::Hat { hat, direction }) => {
                self.apply_hat(BINDING_CONTROLLER, hat, direction, keys)
            }
        }
    }

    /// Keyboard path of `_mSDLHandleKeypress`.
    pub fn apply_key(&self, key: Key, modifiers: u16, down: bool, keys: &mut u32) -> Applied {
        let action = self.hotkeys.classify(&self.map, key, modifiers, down);
        if let Action::Emulated { key: binding, down } = action {
            let bit = gba::bit(binding);
            let mut result = Applied {
                action,
                binding,
                ..Applied::none()
            };
            if down {
                *keys |= bit;
                result.pressed = bit;
            } else {
                *keys &= !bit;
                result.released = bit;
            }
            return result;
        }
        Applied {
            action,
            ..Applied::none()
        }
    }

    /// Controller button path of `_mSDLHandleControllerButton`.
    pub fn apply_button(&self, button: Button, down: bool, keys: &mut u32) -> Applied {
        let binding = self.map.key(BINDING_CONTROLLER, button.get());
        if binding < 0 {
            return Applied::none();
        }
        let bit = gba::bit(binding);
        let mut result = Applied {
            binding,
            ..Applied::none()
        };
        if down {
            *keys |= bit;
            result.pressed = bit;
        } else {
            *keys &= !bit;
            result.released = bit;
        }
        result
    }

    /// Axis path of `_mSDLHandleControllerAxis`: clear every key bound to the axis except the one
    /// the new value selects, then add that one.
    pub fn apply_axis(&self, type_: u32, axis: Axis, value: i16, keys: &mut u32) -> Applied {
        let clear = !(self.map.clear_axis(type_, axis.get(), -1) as u32);
        let binding = self.map.map_axis(type_, axis.get(), value);
        let new = if binding < 0 { 0 } else { gba::bit(binding) };
        let released = clear & !new;
        *keys &= !released;
        *keys |= new;
        Applied {
            binding,
            pressed: new,
            released,
            ..Applied::none()
        }
    }

    /// Hat path of `_mSDLHandleJoyHat`: clear the keys for directions no longer held and add the
    /// ones for the new direction.
    pub fn apply_hat(&self, type_: u32, hat: i32, direction: u32, keys: &mut u32) -> Applied {
        let all = self.map.map_hat(type_, hat, u32::MAX) as u32;
        if all == 0 {
            return Applied::none();
        }
        let new = self.map.map_hat(type_, hat, direction) as u32;
        let released = all ^ new;
        *keys &= !released;
        *keys |= new;
        Applied {
            pressed: new,
            released,
            ..Applied::none()
        }
    }
}

/// Applies `mSDLInitBindingsGBA`'s SDL 2 bindings to `map`.
pub fn bind_defaults(map: &mut InputMap) {
    for &(key, input) in DEFAULT_KEYBOARD {
        map.bind_key(BINDING_KEY, key.index(), input);
    }
    for &(button, input) in DEFAULT_CONTROLLER_BUTTONS {
        map.bind_key(BINDING_CONTROLLER, button.get(), input);
    }
    for (axis, description) in DEFAULT_CONTROLLER_AXES {
        map.bind_axis(BINDING_CONTROLLER, axis.get(), description);
    }
}
