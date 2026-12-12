//! Game controller layout, using SDL 2's `SDL_GameControllerButton` / `SDL_GameControllerAxis`
//! numbering so the default tables and configuration files match mGBA's SDL frontend.

/// Number of `SDL_GameControllerButton` values (`SDL_CONTROLLER_BUTTON_MAX`).
pub const BUTTON_COUNT: usize = 21;
/// Number of `SDL_GameControllerAxis` values (`SDL_CONTROLLER_AXIS_MAX`).
pub const AXIS_COUNT: usize = 6;

/// A game controller button, numbered like `SDL_GameControllerButton`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Button(u8);

/// A game controller axis, numbered like `SDL_GameControllerAxis`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Axis(u8);

macro_rules! enum_like {
    ($type:ident, $count:expr, $($index:literal => $name:ident;)*) => {
        impl $type {
            $(pub const $name: $type = $type($index);)*

            /// Number of values in the SDL enum.
            pub const COUNT: usize = $count;

            /// The SDL enum value.
            #[must_use]
            pub const fn get(self) -> i32 {
                self.0 as i32
            }

            /// From an SDL enum value, if in range.
            #[must_use]
            pub const fn from_sdl(value: i32) -> Option<Self> {
                if value >= 0 && value < Self::COUNT as i32 {
                    Some(Self(value as u8))
                } else {
                    None
                }
            }
        }
    };
}

enum_like!(Button, BUTTON_COUNT,
    0 => A;
    1 => B;
    2 => X;
    3 => Y;
    4 => BACK;
    5 => GUIDE;
    6 => START;
    7 => LEFT_STICK;
    8 => RIGHT_STICK;
    9 => LEFT_SHOULDER;
    10 => RIGHT_SHOULDER;
    11 => DPAD_UP;
    12 => DPAD_DOWN;
    13 => DPAD_LEFT;
    14 => DPAD_RIGHT;
    15 => MISC1;
    16 => PADDLE1;
    17 => PADDLE2;
    18 => PADDLE3;
    19 => PADDLE4;
    20 => TOUCHPAD;
);

enum_like!(Axis, AXIS_COUNT,
    0 => LEFT_X;
    1 => LEFT_Y;
    2 => RIGHT_X;
    3 => RIGHT_Y;
    4 => TRIGGER_LEFT;
    5 => TRIGGER_RIGHT;
);

/// Generic button names in SDL enum order, matching `buttonNamesGeneric` in `sdl-events.c`.
pub const BUTTON_NAMES: [&str; BUTTON_COUNT] = [
    "A",
    "B",
    "X",
    "Y",
    "Select",
    "Guide",
    "Start",
    "LS",
    "RS",
    "LB",
    "RB",
    "D\u{2191}",
    "D\u{2193}",
    "D\u{2190}",
    "D\u{2192}",
    "Misc",
    "P1",
    "P2",
    "P3",
    "P4",
    "Touch",
];

/// Axis names in SDL enum order, matching `mSDLAxisName` for a generic controller.
pub const AXIS_NAMES: [&str; AXIS_COUNT] = ["X", "Y", "RX", "RY", "LT", "RT"];

impl Button {
    /// The generic name for this button.
    #[must_use]
    pub fn name(self) -> &'static str {
        BUTTON_NAMES[self.0 as usize]
    }
}

impl Axis {
    /// The generic name for this axis.
    #[must_use]
    pub fn name(self) -> &'static str {
        AXIS_NAMES[self.0 as usize]
    }
}

/// A hat direction bit, matching `enum mInputHat` in `mgba/core/input.h`.
pub mod hat {
    /// `M_INPUT_HAT_UP`.
    pub const UP: u32 = 1;
    /// `M_INPUT_HAT_RIGHT`.
    pub const RIGHT: u32 = 2;
    /// `M_INPUT_HAT_DOWN`.
    pub const DOWN: u32 = 4;
    /// `M_INPUT_HAT_LEFT`.
    pub const LEFT: u32 = 8;
    /// `M_INPUT_HAT_NEUTRAL`.
    pub const NEUTRAL: u32 = 0;

    /// Translates a pair of (`hat0X`, `hat0Y`) directions, as reported by SDL's `SDL_JoyHatEvent`
    /// value, into the direction bitfield.
    #[must_use]
    pub const fn from_xy(x: i8, y: i8) -> u32 {
        let mut value = NEUTRAL;
        if y > 0 {
            value |= UP;
        } else if y < 0 {
            value |= DOWN;
        }
        if x > 0 {
            value |= RIGHT;
        } else if x < 0 {
            value |= LEFT;
        }
        value
    }
}
