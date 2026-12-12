//! Keyboard events mapped through the ported `frontend-input` bindings.
//!
//! The default map is `mSDLInitBindingsGBA` (X = A, Z = B, A = L, S = R, Enter = Start,
//! Backspace = Select, arrows = d-pad) and the hotkeys are `_mSDLHandleKeypress`: Ctrl+P
//! toggles pause, Ctrl+R resets, F1-F9 load a state slot, Shift+F1-F9 save one, F12 takes a
//! screenshot.

use eframe::egui;
use frontend_input::{Action, BINDING_CONTROLLER, BINDING_KEY, InputEvent, InputMap, Key, Mapper};

use crate::settings::Settings;

/// The ported mapper plus the emulated key bitfield it maintains.
pub struct Input {
    mapper: Mapper,
    keys: u32,
}

impl Input {
    /// Creates the mapper with the SDL 2 defaults.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mapper: Mapper::new_gba(),
            keys: 0,
        }
    }

    /// Creates the mapper with the persisted remapped bindings applied over the SDL defaults.
    #[must_use]
    pub fn with_settings(settings: &Settings) -> Self {
        let mut input = Self::new();
        apply_settings(&mut input.mapper, settings);
        input
    }

    /// The current emulated key bitfield.
    #[must_use]
    pub const fn keys(&self) -> u32 {
        self.keys
    }

    /// The binding map, for the remap window.
    #[must_use]
    pub fn map(&self) -> &InputMap {
        self.mapper.map()
    }

    /// The binding map, mutably, so the remap window can save into it.
    pub fn map_mut(&mut self) -> &mut InputMap {
        self.mapper.map_mut()
    }

    /// Applies one input event, updating the emulated key bitfield.
    pub fn apply(&mut self, event: &InputEvent) -> frontend_input::Applied {
        self.mapper.apply(event, &mut self.keys)
    }

    /// Releases every emulated key.
    pub fn release_all(&mut self) {
        self.keys = 0;
    }

    /// Applies this frame's keyboard events, returning the frontend actions they produced.
    ///
    /// Keys are not fed to the emulator while a widget (a text field, for example) wants
    /// keyboard input, and every key is released when the window loses focus.
    pub fn events(&mut self, ctx: &egui::Context) -> Vec<Action> {
        let mut actions = Vec::new();
        let focused = ctx.input(|input| input.focused);
        if !focused {
            self.release_all();
            return actions;
        }
        if ctx.egui_wants_keyboard_input() {
            return actions;
        }
        ctx.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::Key {
                        key,
                        pressed,
                        repeat,
                        modifiers,
                        ..
                    } => {
                        if *repeat {
                            continue;
                        }
                        // Ctrl+Z / Ctrl+Backspace rewind while held; the window reads their
                        // key state directly so a modifier released first cannot leave the
                        // hold latched. Plain Backspace stays the emulated Select button.
                        if *pressed
                            && modifiers.command
                            && matches!(key, egui::Key::Z | egui::Key::Backspace)
                        {
                            continue;
                        }
                        let Some(key) = map_key(*key) else {
                            continue;
                        };
                        let modifiers = map_modifiers(*modifiers);
                        let applied = self.mapper.apply(
                            &InputEvent::Key {
                                key,
                                modifiers,
                                down: *pressed,
                            },
                            &mut self.keys,
                        );
                        if applied.action != Action::None {
                            actions.push(applied.action);
                        }
                    }
                    egui::Event::WindowFocused(false) => self.release_all(),
                    _ => {}
                }
            }
        });
        actions
    }
}

impl Default for Input {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-button autofire, mirroring `CoreController::setAutofire`/`updateAutofire`.
///
/// Qt advances a per-key frame counter while the toggle is on, wraps it at `2 * period`
/// and reports the key pressed while the counter is at or past `period`, so every enabled
/// button pulses for `period` frames and rests for `period` frames.
#[derive(Clone, Debug)]
pub struct Autofire {
    mask: u32,
    period: u32,
    status: [u32; 32],
    active: u32,
}

impl Autofire {
    /// Creates the model; `period` is clamped to `1..=60` frames and only the ten game
    /// keys are addressable.
    #[must_use]
    pub fn new(mask: u32, period: u32) -> Self {
        Self {
            mask: mask & 0x3FF,
            period: period.clamp(1, 60),
            status: [0; 32],
            active: 0,
        }
    }

    /// The enabled key mask.
    #[must_use]
    pub const fn mask(&self) -> u32 {
        self.mask
    }

    /// Replaces the key mask, restarting the counters of the keys that changed.
    pub fn set_mask(&mut self, mask: u32) {
        let mask = mask & 0x3FF;
        let changed = self.mask ^ mask;
        for (key, status) in self.status.iter_mut().enumerate() {
            if changed & (1 << key) != 0 {
                *status = 0;
            }
        }
        self.mask = mask;
    }

    /// Changes the half-period, restarting every counter.
    pub fn set_period(&mut self, period: u32) {
        let period = period.clamp(1, 60);
        if period != self.period {
            self.period = period;
            self.status = [0; 32];
            self.active = 0;
        }
    }

    /// Advances one emulated frame and returns the keys currently pulsing.
    pub fn advance(&mut self) -> u32 {
        let mut active = 0u32;
        let wrap = 2 * self.period;
        for (key, status) in self.status.iter_mut().enumerate() {
            if self.mask & (1 << key) == 0 {
                continue;
            }
            *status += 1;
            if *status >= wrap {
                *status = 0;
            } else if *status >= self.period {
                active |= 1 << key;
            }
        }
        self.active = active;
        active
    }

    /// ORs the pulsing keys into a frame's key mask.
    #[must_use]
    pub const fn apply(&self, keys: u32) -> u32 {
        keys | self.active
    }
}

/// Exercises the autofire pulse pattern (period 1 alternates, period 2 is two on/two off).
pub fn smoke() -> Result<(), String> {
    let mut autofire = Autofire::new(1 << frontend_input::gba::A, 1);
    if autofire.advance() & 1 == 0 {
        return Err("autofire period 1 started inactive".to_owned());
    }
    if autofire.advance() & 1 != 0 {
        return Err("autofire period 1 did not alternate off".to_owned());
    }
    if autofire.apply(0b10) != 0b10 {
        return Err("autofire overrode a held key while inactive".to_owned());
    }
    autofire.set_period(2);
    let observed: Vec<bool> = (0..4).map(|_| autofire.advance() & 1 != 0).collect();
    if observed != [false, true, true, false] {
        return Err(format!(
            "autofire period 2 pulsed {observed:?}, expected [false, true, true, false]"
        ));
    }
    autofire.set_mask(1 << frontend_input::gba::B);
    if autofire.advance() & (1 << frontend_input::gba::B) != 0 {
        return Err("autofire did not restart the counter for a newly enabled key".to_owned());
    }
    if autofire.advance() & (1 << frontend_input::gba::B) == 0 {
        return Err("autofire never pulsed the newly enabled key".to_owned());
    }
    if autofire.mask() != 1 << frontend_input::gba::B {
        return Err("autofire kept the old key mask".to_owned());
    }
    Ok(())
}

/// Applies persisted keyboard and controller bindings over a mapper's defaults.
pub fn apply_settings(mapper: &mut Mapper, settings: &Settings) {
    for &(slot, key) in &settings.keyboard_bindings {
        mapper.map_mut().bind_key(BINDING_KEY, key, slot);
    }
    for &(slot, button) in &settings.controller_bindings {
        mapper.map_mut().bind_key(BINDING_CONTROLLER, button, slot);
    }
}

/// Reads every game-action binding out of a map as `slot:binding` pairs.
#[must_use]
pub fn bindings(map: &InputMap, type_: u32) -> Vec<(i32, i32)> {
    (0..map.info().n_keys() as i32)
        .map(|slot| (slot, map.query_binding(type_, slot)))
        .collect()
}

/// Maps an egui key to the dense `frontend-input` key index.
#[must_use]
pub fn map_key(key: egui::Key) -> Option<Key> {
    use egui::Key as E;
    Some(match key {
        E::ArrowDown => Key::Down,
        E::ArrowLeft => Key::Left,
        E::ArrowRight => Key::Right,
        E::ArrowUp => Key::Up,
        E::Escape => Key::Escape,
        E::Tab => Key::Tab,
        E::Backspace => Key::Backspace,
        E::Enter => Key::Return,
        E::Space => Key::Space,
        E::Insert => Key::Insert,
        E::Delete => Key::Delete,
        E::Home => Key::Home,
        E::End => Key::End,
        E::PageUp => Key::PageUp,
        E::PageDown => Key::PageDown,
        E::Comma => Key::Comma,
        E::Backslash => Key::Backslash,
        E::Slash => Key::Slash,
        E::Backtick => Key::Backquote,
        E::Minus => Key::Minus,
        E::Period => Key::Period,
        E::Plus | E::Equals => Key::Equals,
        E::Semicolon => Key::Semicolon,
        E::Quote => Key::Quote,
        E::OpenBracket => Key::LeftBracket,
        E::CloseBracket => Key::RightBracket,
        E::Num0 => Key::Num0,
        E::Num1 => Key::Num1,
        E::Num2 => Key::Num2,
        E::Num3 => Key::Num3,
        E::Num4 => Key::Num4,
        E::Num5 => Key::Num5,
        E::Num6 => Key::Num6,
        E::Num7 => Key::Num7,
        E::Num8 => Key::Num8,
        E::Num9 => Key::Num9,
        E::A => Key::A,
        E::B => Key::B,
        E::C => Key::C,
        E::D => Key::D,
        E::E => Key::E,
        E::F => Key::F,
        E::G => Key::G,
        E::H => Key::H,
        E::I => Key::I,
        E::J => Key::J,
        E::K => Key::K,
        E::L => Key::L,
        E::M => Key::M,
        E::N => Key::N,
        E::O => Key::O,
        E::P => Key::P,
        E::Q => Key::Q,
        E::R => Key::R,
        E::S => Key::S,
        E::T => Key::T,
        E::U => Key::U,
        E::V => Key::V,
        E::W => Key::W,
        E::X => Key::X,
        E::Y => Key::Y,
        E::Z => Key::Z,
        E::F1 => Key::F1,
        E::F2 => Key::F2,
        E::F3 => Key::F3,
        E::F4 => Key::F4,
        E::F5 => Key::F5,
        E::F6 => Key::F6,
        E::F7 => Key::F7,
        E::F8 => Key::F8,
        E::F9 => Key::F9,
        E::F10 => Key::F10,
        E::F11 => Key::F11,
        E::F12 => Key::F12,
        _ => return None,
    })
}

/// Converts egui modifiers to SDL-style `KMOD_*` bits.
#[must_use]
pub fn map_modifiers(modifiers: egui::Modifiers) -> u16 {
    use frontend_input::keys::modifier;
    let mut bits = 0;
    if modifiers.shift {
        bits |= modifier::LSHIFT;
    }
    if modifiers.ctrl {
        bits |= modifier::LCTRL;
    }
    if modifiers.alt {
        bits |= modifier::LALT;
    }
    if modifiers.command {
        bits |= modifier::LGUI;
    }
    bits
}
