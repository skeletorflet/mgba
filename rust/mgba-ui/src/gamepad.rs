//! Game controller input for the window, backed by `gilrs`.
//!
//! Gamepad events are translated to SDL's game controller layout and fed through
//! [`frontend_input::Mapper`], the same mapping code the SDL frontend uses, so the default
//! bindings match `mSDLInitBindingsGBA` (A/B, the shoulders, Start/Back, the D-pad and the left
//! stick). The same module as `mgba-pure` adds the GUI's release path: losing window focus or
//! unplugging the active pad drops every emulated key it held.

use frontend_input::gamepad::{Axis as EmuAxis, Button as EmuButton};
use frontend_input::{BINDING_CONTROLLER, BINDING_KEY, GamepadEvent, InputEvent, Mapper};
use gilrs::{Axis, Button, EventType, GamepadId, Gilrs};

use crate::settings::Binding;

/// Translates a gilrs button to the SDL game controller layout.
///
/// Triggers (`LeftTrigger2`/`RightTrigger2`) and the extra `C`/`Z` buttons have no SDL
/// equivalent here and are ignored; the first two triggers map to the shoulder buttons.
#[must_use]
pub fn controller_button(button: Button) -> Option<EmuButton> {
    Some(match button {
        Button::South => EmuButton::A,
        Button::East => EmuButton::B,
        Button::West => EmuButton::X,
        Button::North => EmuButton::Y,
        Button::Select => EmuButton::BACK,
        Button::Mode => EmuButton::GUIDE,
        Button::Start => EmuButton::START,
        Button::LeftThumb => EmuButton::LEFT_STICK,
        Button::RightThumb => EmuButton::RIGHT_STICK,
        Button::LeftTrigger => EmuButton::LEFT_SHOULDER,
        Button::RightTrigger => EmuButton::RIGHT_SHOULDER,
        Button::DPadUp => EmuButton::DPAD_UP,
        Button::DPadDown => EmuButton::DPAD_DOWN,
        Button::DPadLeft => EmuButton::DPAD_LEFT,
        Button::DPadRight => EmuButton::DPAD_RIGHT,
        Button::C | Button::Z | Button::LeftTrigger2 | Button::RightTrigger2 | Button::Unknown => {
            return None;
        }
    })
}

/// Translates a gilrs axis and its `-1.0..=1.0` value to the SDL game controller layout.
///
/// gilrs reports stick Y axes positive upwards, while SDL's game controller axes are positive
/// downwards (`SDL_xinputjoystick.c` negates XInput's Y); the Y axes are flipped here so the
/// default bindings match mGBA.
#[must_use]
pub fn controller_axis(axis: Axis, value: f32) -> Option<(EmuAxis, i16)> {
    let scaled = (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
    Some(match axis {
        Axis::LeftStickX => (EmuAxis::LEFT_X, scaled),
        Axis::LeftStickY => (EmuAxis::LEFT_Y, scaled.wrapping_neg()),
        Axis::RightStickX => (EmuAxis::RIGHT_X, scaled),
        Axis::RightStickY => (EmuAxis::RIGHT_Y, scaled.wrapping_neg()),
        Axis::LeftZ => (EmuAxis::TRIGGER_LEFT, scaled),
        Axis::RightZ => (EmuAxis::TRIGGER_RIGHT, scaled),
        Axis::DPadX | Axis::DPadY | Axis::Unknown => return None,
    })
}

/// The live gamepad connection and the emulated key state it drives.
pub struct Gamepad {
    gilrs: Gilrs,
    mapper: Mapper,
    keys: u32,
    active: Option<GamepadId>,
    capture: bool,
    captured: Option<i32>,
}

impl Gamepad {
    /// Opens the game input library. Succeeds with no pads connected.
    pub fn open() -> Result<Self, String> {
        let gilrs = Gilrs::new().map_err(|error| format!("cannot open gamepad input: {error}"))?;
        let active = gilrs.gamepads().next().map(|(id, _)| id);
        Ok(Self {
            gilrs,
            mapper: Mapper::new_gba(),
            keys: 0,
            active,
            capture: false,
            captured: None,
        })
    }

    /// Applies persisted game bindings over the SDL defaults.
    pub fn apply_bindings(&mut self, keyboard: &[Binding], controller: &[Binding]) {
        for &(slot, key) in keyboard {
            self.mapper.map_mut().bind_key(BINDING_KEY, key, slot);
        }
        for &(slot, button) in controller {
            self.mapper
                .map_mut()
                .bind_key(BINDING_CONTROLLER, button, slot);
        }
    }

    /// Waits for the next controller button and returns its SDL number instead of pressing it.
    pub fn start_capture(&mut self) {
        self.capture = true;
        self.captured = None;
    }

    /// Takes the button captured by [`Gamepad::start_capture`], if one arrived.
    pub fn take_capture(&mut self) -> Option<i32> {
        self.captured.take()
    }

    /// The name of the active pad, if one is connected.
    #[must_use]
    pub fn name(&self) -> Option<String> {
        self.active
            .map(|id| self.gilrs.gamepad(id).name().to_owned())
    }

    /// Releases every key the pad holds (focus loss, or before the window closes).
    pub fn release(&mut self) {
        self.keys = 0;
    }

    /// Drains pending events and returns the emulated key bits.
    pub fn poll(&mut self) -> u32 {
        while let Some(event) = self.gilrs.next_event() {
            self.handle(event.id, event.event);
        }
        if self.active.is_none() {
            self.active = self.gilrs.gamepads().next().map(|(id, _)| id);
        }
        self.keys
    }

    fn handle(&mut self, id: GamepadId, event: gilrs::EventType) {
        match event {
            EventType::Connected => {
                if self.active.is_none() {
                    self.active = Some(id);
                }
            }
            EventType::Disconnected => {
                if self.active == Some(id) {
                    self.active = None;
                    self.keys = 0;
                }
            }
            _ if self.active != Some(id) => {}
            EventType::ButtonPressed(button, _) => self.apply_button(button, true),
            EventType::ButtonReleased(button, _) => self.apply_button(button, false),
            EventType::AxisChanged(axis, value, _) => {
                if let Some((axis, value)) = controller_axis(axis, value) {
                    self.mapper.apply(
                        &InputEvent::Gamepad(GamepadEvent::Axis { axis, value }),
                        &mut self.keys,
                    );
                }
            }
            EventType::ButtonChanged(_, _, _)
            | EventType::ButtonRepeated(_, _)
            | EventType::Dropped
            | EventType::ForceFeedbackEffectCompleted => {}
            _ => {}
        }
    }

    fn apply_button(&mut self, button: Button, down: bool) {
        if down && self.capture {
            if let Some(button) = controller_button(button) {
                self.captured = Some(button.get());
                self.capture = false;
            }
            return;
        }
        if let Some(button) = controller_button(button) {
            self.mapper.apply(
                &InputEvent::Gamepad(GamepadEvent::Button { button, down }),
                &mut self.keys,
            );
        }
    }
}
