//! Keyboard actions reproduced from `_mSDLHandleKeypress` in `src/platform/sdl/sdl-events.c`.
//!
//! The C frontend first looks a key up in the game binding map, then treats a few keys as frontend
//! commands. The same order is kept here: a key that is bound to an emulated button is never a
//! hotkey, and Num Lock / Caps Lock do not stop emulated keys. The modifier test for the
//! `Ctrl`/`Cmd` shortcuts is copied literally, including its quirk that any other modifier (even a
//! lock) stops the shortcut from matching.

use core_input::InputMap;

use crate::keys::{Key, modifier, sdl_key};
use crate::{BINDING_KEY, keyboard_binding};

/// A frontend action produced by a key event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    /// The key is bound to an emulated input and the binding map consumed it.
    Emulated {
        /// Emulated input index.
        key: i32,
        /// Whether the event was a press.
        down: bool,
    },
    /// Tab: `audioWait` follows the key state.
    AudioWait(bool),
    /// Backquote: rewind while held.
    Rewind(bool),
    /// Backslash: pause after the current frame.
    Pause,
    /// Ctrl/Cmd+N: pause after the current frame (same as Backslash).
    FrameAdvance,
    /// Ctrl/Cmd+P: toggle pause.
    TogglePause,
    /// Ctrl/Cmd+R: reset.
    Reset,
    /// Ctrl/Cmd+F: toggle fullscreen.
    ToggleFullscreen,
    /// F1-F9: load a savestate slot (1-9).
    LoadState(u8),
    /// Shift+F1-F9: save a savestate slot (1-9).
    SaveState(u8),
    /// F12: screenshot (`USE_PNG` builds).
    Screenshot,
    /// F11: enter the debugger (`ENABLE_DEBUGGERS` builds).
    Debugger,
    /// Nothing to do.
    #[default]
    None,
}

/// The modifier bits that trigger the `Ctrl`/`Cmd` shortcuts.
///
/// SDL's frontend uses `KMOD_GUI` on macOS and `KMOD_CTRL` everywhere else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkeys {
    /// `KMOD_CTRL` or `KMOD_GUI`.
    pub gui_modifier: u16,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self::CTRL
    }
}

impl Hotkeys {
    /// The non-Apple default: Control.
    pub const CTRL: Self = Self {
        gui_modifier: modifier::CTRL,
    };

    /// The macOS default: Command.
    pub const GUI: Self = Self {
        gui_modifier: modifier::GUI,
    };

    /// Uses a custom modifier mask.
    #[must_use]
    pub const fn with_modifier(gui_modifier: u16) -> Self {
        Self { gui_modifier }
    }

    /// Classifies a key event without mutating the binding map.
    ///
    /// `map` is the keyboard binding map (`BINDING_KEY`) and is only read.
    #[must_use]
    pub fn classify(&self, map: &InputMap, key: Key, modifiers: u16, down: bool) -> Action {
        if modifiers & !modifier::LOCKS == 0 {
            let binding = map.key(BINDING_KEY, key.index());
            if binding >= 0 {
                return Action::Emulated { key: binding, down };
            }
        }
        // The C checks the keycode, not the binding, after the map lookup.
        let code = key.sdl_keycode();
        if code == sdl_key::TAB {
            return Action::AudioWait(!down);
        }
        if code == sdl_key::BACKQUOTE {
            return Action::Rewind(down);
        }
        if !down {
            return Action::None;
        }
        match code {
            sdl_key::F11 => return Action::Debugger,
            sdl_key::F12 => return Action::Screenshot,
            sdl_key::BACKSLASH => return Action::Pause,
            _ => {}
        }
        if modifiers & self.gui_modifier != 0 && modifiers & self.gui_modifier == modifiers {
            match code {
                c if c == 'f' as i32 => return Action::ToggleFullscreen,
                c if c == 'p' as i32 => return Action::TogglePause,
                c if c == 'n' as i32 => return Action::FrameAdvance,
                c if c == 'r' as i32 => return Action::Reset,
                _ => {}
            }
        }
        if modifiers & modifier::SHIFT != 0 {
            state_slot(code).map_or(Action::None, Action::SaveState)
        } else {
            state_slot(code).map_or(Action::None, Action::LoadState)
        }
    }

    /// The emulated key a keyboard key is bound to, or `-1`.
    #[must_use]
    pub fn emulated_key(map: &InputMap, key: Key) -> i32 {
        map.key(keyboard_binding(), key.index())
    }
}

/// F1-F9 map to savestate slots 1-9; F10-F12 are not state slots.
fn state_slot(code: i32) -> Option<u8> {
    let first = sdl_key::F1;
    let last = sdl_key::F9;
    if code >= first && code <= last {
        Some((code - first + 1) as u8)
    } else {
        None
    }
}
