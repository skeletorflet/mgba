//! Keyboard and game-controller bindings, ported from `sdl-events.c`.
//!
//! The binding table is the ported [`core_input::InputMap`] initialised with `GBAInputInfo`, so
//! key/axis/hat lookups and the saved-configuration layout are the same code the C frontend
//! uses. SDL keycodes, controller buttons and controller axes are the raw integer ids the C
//! `mInputBindKey`/`mInputBindAxis` calls store.

use core_input::{InputAxis, InputMap};
use gba_input::{GbaKey, input_map};
use sdl2::controller::{Axis, Button};
use sdl2::keyboard::{Keycode, Mod};

/// `SDL_BINDING_KEY`.
pub const SDL_BINDING_KEY: u32 = 0x5344_4C4B;
/// `SDL_BINDING_BUTTON`/`SDL_BINDING_CONTROLLER` (the SDL2 code only uses the controller id).
pub const SDL_BINDING_CONTROLLER: u32 = 0x5344_4C43;

/// The keyboard and controller map the C frontend installs in `mSDLInitBindingsGBA`.
pub struct Bindings {
    map: InputMap,
}

impl Default for Bindings {
    fn default() -> Self {
        Self::new()
    }
}

impl Bindings {
    #[must_use]
    pub fn new() -> Self {
        let mut map: InputMap = input_map();
        for (key, input) in [
            (Keycode::X, GbaKey::A),
            (Keycode::Z, GbaKey::B),
            (Keycode::A, GbaKey::L),
            (Keycode::S, GbaKey::R),
            (Keycode::RETURN, GbaKey::Start),
            (Keycode::BACKSPACE, GbaKey::Select),
            (Keycode::UP, GbaKey::Up),
            (Keycode::DOWN, GbaKey::Down),
            (Keycode::LEFT, GbaKey::Left),
            (Keycode::RIGHT, GbaKey::Right),
        ] {
            map.bind_key(SDL_BINDING_KEY, key.into_i32(), input as i32);
        }
        for (button, input) in [
            (Button::A, GbaKey::A),
            (Button::B, GbaKey::B),
            (Button::LeftShoulder, GbaKey::L),
            (Button::RightShoulder, GbaKey::R),
            (Button::Start, GbaKey::Start),
            (Button::Back, GbaKey::Select),
            (Button::DPadUp, GbaKey::Up),
            (Button::DPadDown, GbaKey::Down),
            (Button::DPadLeft, GbaKey::Left),
            (Button::DPadRight, GbaKey::Right),
        ] {
            map.bind_key(SDL_BINDING_CONTROLLER, button as i32, input as i32);
        }
        map.bind_axis(
            SDL_BINDING_CONTROLLER,
            Axis::LeftX as i32,
            &InputAxis::new(GbaKey::Right as i32, GbaKey::Left as i32, 0x4000, -0x4000),
        );
        map.bind_axis(
            SDL_BINDING_CONTROLLER,
            Axis::LeftY as i32,
            &InputAxis::new(GbaKey::Down as i32, GbaKey::Up as i32, 0x4000, -0x4000),
        );
        Self { map }
    }

    /// The key mask a keyboard key maps to, if it is a game key.
    #[must_use]
    pub fn game_key(&self, keycode: Keycode) -> Option<u32> {
        let key = self.map.key(SDL_BINDING_KEY, keycode.into());
        (key >= 0).then(|| 1u32 << key)
    }

    /// The key mask a controller button maps to, if it is a game key.
    #[must_use]
    pub fn game_button(&self, button: Button) -> Option<u32> {
        let key = self.map.key(SDL_BINDING_CONTROLLER, button as i32);
        (key >= 0).then(|| 1u32 << key)
    }

    /// The `(clear, set)` masks a controller axis update applies, matching `_mSDLHandleControllerAxis`.
    #[must_use]
    pub fn game_axis(&self, axis: Axis, value: i16) -> (u32, u32) {
        let clear = !self.map.clear_axis(SDL_BINDING_CONTROLLER, axis as i32, -1) as u32;
        let set = self
            .map
            .map_axis_bit(SDL_BINDING_CONTROLLER, axis as i32, value) as u32;
        (clear & !set, set)
    }
}

/// A frontend action a key event requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// A game key went down (`true`) or up (`false`); the payload is the input mask.
    Game { mask: u32, pressed: bool },
    /// Ctrl+P: toggle pause.
    TogglePause,
    /// Ctrl+N: pause and advance exactly one frame.
    StepFrame,
    /// Ctrl+R: reset the machine.
    Reset,
    /// Ctrl+F: toggle desktop fullscreen.
    ToggleFullscreen,
    /// Shift+F1..F9: save the numbered slot.
    SaveState(u8),
    /// F1..F9: load the numbered slot.
    LoadState(u8),
    /// F12: write a PNG screenshot.
    Screenshot,
    /// `m`: toggle mute.
    ToggleMute,
    /// `=`/keypad `+`: increase the speed multiplier.
    SpeedUp,
    /// `-`/keypad `-`: decrease the speed multiplier.
    SpeedDown,
    /// `0`: back to 1x.
    SpeedReset,
    /// Tab held: stop feeding the audio queue, like the C `sync.audioWait`.
    AudioHold(bool),
    /// Backslash: pause after the current frame (the C `_pauseAfterFrame`).
    PauseAfterFrame,
    /// Backquote held: rewind through the core's rewind buffer (`mCoreThreadSetRewinding`).
    Rewind(bool),
    /// F11: enter the command-line debugger (`mDebuggerEnter(DEBUGGER_ENTER_MANUAL)`).
    Debugger,
}

/// Maps one key event to a game input or a frontend action.
///
/// Game keys are only mapped while no modifier is held, matching `_mSDLHandleKeypress`'s
/// `if (!(modifiers & ~(KMOD_NUM | KMOD_CAPS)))` gate; the remaining combinations are the
/// hotkeys `sdl-events.c` handles plus the frontend's mute/speed additions.
#[must_use]
pub fn classify(
    keycode: Keycode,
    modifiers: Mod,
    pressed: bool,
    bindings: &Bindings,
) -> Option<KeyAction> {
    let plain = modifiers & !(Mod::NUMMOD | Mod::CAPSMOD) == Mod::NOMOD;
    if plain && let Some(mask) = bindings.game_key(keycode) {
        return Some(KeyAction::Game { mask, pressed });
    }

    if keycode == Keycode::TAB {
        return Some(KeyAction::AudioHold(pressed));
    }
    if keycode == Keycode::BACKQUOTE {
        return Some(KeyAction::Rewind(pressed));
    }
    if !pressed {
        return None;
    }

    let shift = modifiers.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let gui = modifiers.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD)
        && modifiers & !(Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::NUMMOD | Mod::CAPSMOD) == Mod::NOMOD;

    if gui {
        match keycode {
            Keycode::F => return Some(KeyAction::ToggleFullscreen),
            Keycode::P => return Some(KeyAction::TogglePause),
            Keycode::N => return Some(KeyAction::StepFrame),
            Keycode::R => return Some(KeyAction::Reset),
            _ => {}
        }
    }

    let slot = |keycode: Keycode| -> Option<u8> {
        let first = Keycode::F1.into_i32();
        let index = keycode.into_i32() - first;
        (0..9)
            .contains(&index)
            .then(|| u8::try_from(index + 1).ok())
            .flatten()
    };
    if let Some(slot) = slot(keycode) {
        return Some(if shift {
            KeyAction::SaveState(slot)
        } else {
            KeyAction::LoadState(slot)
        });
    }

    Some(match keycode {
        Keycode::BACKSLASH => KeyAction::PauseAfterFrame,
        Keycode::F11 => KeyAction::Debugger,
        Keycode::F12 => KeyAction::Screenshot,
        Keycode::M => KeyAction::ToggleMute,
        Keycode::EQUALS | Keycode::KP_PLUS => KeyAction::SpeedUp,
        Keycode::MINUS | Keycode::KP_MINUS => KeyAction::SpeedDown,
        Keycode::NUM_0 | Keycode::KP_0 => KeyAction::SpeedReset,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(key: Keycode, modifiers: Mod, pressed: bool) -> Option<KeyAction> {
        classify(key, modifiers, pressed, &Bindings::new())
    }

    #[test]
    fn keyboard_game_keys_match_sdl_events() {
        let bindings = Bindings::new();
        for (key, expected) in [
            (Keycode::X, GbaKey::A),
            (Keycode::Z, GbaKey::B),
            (Keycode::A, GbaKey::L),
            (Keycode::S, GbaKey::R),
            (Keycode::RETURN, GbaKey::Start),
            (Keycode::BACKSPACE, GbaKey::Select),
            (Keycode::UP, GbaKey::Up),
            (Keycode::DOWN, GbaKey::Down),
            (Keycode::LEFT, GbaKey::Left),
            (Keycode::RIGHT, GbaKey::Right),
        ] {
            assert_eq!(
                bindings.game_key(key),
                Some(1u32 << expected as u32),
                "{key:?}"
            );
        }
        assert_eq!(bindings.game_key(Keycode::Q), None);
    }

    #[test]
    fn game_keys_ignore_modifiers() {
        assert_eq!(
            action(Keycode::X, Mod::NOMOD, true),
            Some(KeyAction::Game {
                mask: 1 << GbaKey::A as u32,
                pressed: true
            })
        );
        assert_eq!(action(Keycode::X, Mod::LSHIFTMOD, true), None);
        assert_eq!(action(Keycode::X, Mod::LCTRLMOD, true), None);
    }

    #[test]
    fn hotkeys_match_sdl_events() {
        assert_eq!(
            action(Keycode::F, Mod::LCTRLMOD, true),
            Some(KeyAction::ToggleFullscreen)
        );
        assert_eq!(
            action(Keycode::F, Mod::RCTRLMOD, true),
            Some(KeyAction::ToggleFullscreen)
        );
        assert_eq!(action(Keycode::F, Mod::NOMOD, true), None);
        assert_eq!(
            action(Keycode::P, Mod::LCTRLMOD, true),
            Some(KeyAction::TogglePause)
        );
        assert_eq!(
            action(Keycode::N, Mod::LCTRLMOD, true),
            Some(KeyAction::StepFrame)
        );
        assert_eq!(
            action(Keycode::R, Mod::LCTRLMOD, true),
            Some(KeyAction::Reset)
        );
        assert_eq!(
            action(Keycode::BACKSLASH, Mod::NOMOD, true),
            Some(KeyAction::PauseAfterFrame)
        );
        assert_eq!(
            action(Keycode::TAB, Mod::NOMOD, true),
            Some(KeyAction::AudioHold(true))
        );
        assert_eq!(
            action(Keycode::TAB, Mod::NOMOD, false),
            Some(KeyAction::AudioHold(false))
        );
        assert_eq!(
            action(Keycode::F12, Mod::NOMOD, true),
            Some(KeyAction::Screenshot)
        );
        assert_eq!(
            action(Keycode::F11, Mod::NOMOD, true),
            Some(KeyAction::Debugger)
        );
        assert_eq!(
            action(Keycode::BACKQUOTE, Mod::NOMOD, true),
            Some(KeyAction::Rewind(true))
        );
        assert_eq!(
            action(Keycode::BACKQUOTE, Mod::NOMOD, false),
            Some(KeyAction::Rewind(false))
        );
    }

    #[test]
    fn state_slots_use_shift() {
        assert_eq!(
            action(Keycode::F3, Mod::NOMOD, true),
            Some(KeyAction::LoadState(3))
        );
        assert_eq!(
            action(Keycode::F3, Mod::LSHIFTMOD, true),
            Some(KeyAction::SaveState(3))
        );
        assert_eq!(action(Keycode::F10, Mod::NOMOD, true), None);
        assert_eq!(action(Keycode::F1, Mod::NOMOD, false), None);
    }

    #[test]
    fn extra_frontend_keys() {
        assert_eq!(
            action(Keycode::M, Mod::NOMOD, true),
            Some(KeyAction::ToggleMute)
        );
        assert_eq!(
            action(Keycode::EQUALS, Mod::NOMOD, true),
            Some(KeyAction::SpeedUp)
        );
        assert_eq!(
            action(Keycode::MINUS, Mod::NOMOD, true),
            Some(KeyAction::SpeedDown)
        );
        assert_eq!(
            action(Keycode::NUM_0, Mod::NOMOD, true),
            Some(KeyAction::SpeedReset)
        );
    }

    #[test]
    fn controller_buttons_and_axes_match_sdl_events() {
        let bindings = Bindings::new();
        for (button, expected) in [
            (Button::A, GbaKey::A),
            (Button::B, GbaKey::B),
            (Button::LeftShoulder, GbaKey::L),
            (Button::RightShoulder, GbaKey::R),
            (Button::Start, GbaKey::Start),
            (Button::Back, GbaKey::Select),
            (Button::DPadUp, GbaKey::Up),
            (Button::DPadDown, GbaKey::Down),
            (Button::DPadLeft, GbaKey::Left),
            (Button::DPadRight, GbaKey::Right),
        ] {
            assert_eq!(bindings.game_button(button), Some(1 << expected as u32));
        }
        assert_eq!(bindings.game_button(Button::X), None);

        let (clear, set) = bindings.game_axis(Axis::LeftX, 0x7FFF);
        assert_eq!(set, 1 << GbaKey::Right as u32);
        assert_eq!(clear, 1 << GbaKey::Left as u32);
        let (_, set) = bindings.game_axis(Axis::LeftX, -0x7FFF);
        assert_eq!(set, 1 << GbaKey::Left as u32);
        let (_, set) = bindings.game_axis(Axis::LeftX, 0);
        assert_eq!(set, 0);
        let (_, set) = bindings.game_axis(Axis::LeftY, 0x7FFF);
        assert_eq!(set, 1 << GbaKey::Down as u32);
    }
}
