//! Keyboard keys and SDL-compatible keycodes.
//!
//! mGBA's SDL frontend stores raw SDL keycodes in the [`crate::keyboard_binding`] map. This crate
//! has no SDL dependency, so it uses a dense [`Key`] index instead; [`Key::sdl_keycode`] returns
//! the SDL 2 keycode mGBA would have stored (`SDLK_x` is `'x'`, the arrows are
//! `0x4000_0000 | scancode`). A dense index is what the GUI remap menu needs: its `validStates`
//! array is indexed by the stored binding, so sparse SDL keycodes cannot be described.

/// SDL-style modifier bits, matching `SDL_Keymod` in SDL 2.
pub mod modifier {
    /// `KMOD_LSHIFT`.
    pub const LSHIFT: u16 = 0x0001;
    /// `KMOD_RSHIFT`.
    pub const RSHIFT: u16 = 0x0002;
    /// `KMOD_LCTRL`.
    pub const LCTRL: u16 = 0x0040;
    /// `KMOD_RCTRL`.
    pub const RCTRL: u16 = 0x0080;
    /// `KMOD_LALT`.
    pub const LALT: u16 = 0x0100;
    /// `KMOD_RALT`.
    pub const RALT: u16 = 0x0200;
    /// `KMOD_LGUI`.
    pub const LGUI: u16 = 0x0400;
    /// `KMOD_RGUI`.
    pub const RGUI: u16 = 0x0800;
    /// `KMOD_NUM`.
    pub const NUM: u16 = 0x1000;
    /// `KMOD_CAPS`.
    pub const CAPS: u16 = 0x2000;
    /// `KMOD_CTRL`.
    pub const CTRL: u16 = LCTRL | RCTRL;
    /// `KMOD_SHIFT`.
    pub const SHIFT: u16 = LSHIFT | RSHIFT;
    /// `KMOD_ALT`.
    pub const ALT: u16 = LALT | RALT;
    /// `KMOD_GUI`.
    pub const GUI: u16 = LGUI | RGUI;
    /// The modifier bits that do not turn a key into a hotkey (`KMOD_NUM | KMOD_CAPS`).
    pub const LOCKS: u16 = NUM | CAPS;
}

/// SDL 2 keycodes (`SDL_Keycode`) for the keys this crate understands.
pub mod sdl_key {
    /// SDL's `SDLK_SCANCODE_MASK`.
    pub const SCANCODE_MASK: i32 = 0x4000_0000;
    pub const RETURN: i32 = 0x0D;
    pub const ESCAPE: i32 = 0x1B;
    pub const BACKSPACE: i32 = 0x08;
    pub const TAB: i32 = 0x09;
    pub const SPACE: i32 = 0x20;
    pub const BACKQUOTE: i32 = 0x60;
    pub const BACKSLASH: i32 = 0x5C;
    pub const UP: i32 = SCANCODE_MASK | 0x52;
    pub const DOWN: i32 = SCANCODE_MASK | 0x51;
    pub const LEFT: i32 = SCANCODE_MASK | 0x50;
    pub const RIGHT: i32 = SCANCODE_MASK | 0x4F;
    pub const INSERT: i32 = SCANCODE_MASK | 0x49;
    pub const HOME: i32 = SCANCODE_MASK | 0x4A;
    pub const PAGEUP: i32 = SCANCODE_MASK | 0x4B;
    pub const DELETE: i32 = SCANCODE_MASK | 0x4C;
    pub const END: i32 = SCANCODE_MASK | 0x4D;
    pub const PAGEDOWN: i32 = SCANCODE_MASK | 0x4E;
    pub const F1: i32 = SCANCODE_MASK | 0x3A;
    pub const F2: i32 = SCANCODE_MASK | 0x3B;
    pub const F3: i32 = SCANCODE_MASK | 0x3C;
    pub const F4: i32 = SCANCODE_MASK | 0x3D;
    pub const F5: i32 = SCANCODE_MASK | 0x3E;
    pub const F6: i32 = SCANCODE_MASK | 0x3F;
    pub const F7: i32 = SCANCODE_MASK | 0x40;
    pub const F8: i32 = SCANCODE_MASK | 0x41;
    pub const F9: i32 = SCANCODE_MASK | 0x42;
    pub const F10: i32 = SCANCODE_MASK | 0x43;
    pub const F11: i32 = SCANCODE_MASK | 0x44;
    pub const F12: i32 = SCANCODE_MASK | 0x45;
    pub const LCTRL: i32 = SCANCODE_MASK | 0xE0;
    pub const LSHIFT: i32 = SCANCODE_MASK | 0xE1;
    pub const LALT: i32 = SCANCODE_MASK | 0xE2;
    pub const RCTRL: i32 = SCANCODE_MASK | 0xE4;
    pub const RSHIFT: i32 = SCANCODE_MASK | 0xE5;
    pub const RALT: i32 = SCANCODE_MASK | 0xE6;
}

/// A keyboard key, stored in the binding map as a dense index.
///
/// The index is the value written to configuration files by [`crate::Mapper::save_config`]; it
/// is stable and deliberately differs from SDL keycodes so that the remap menu can name every
/// state. Use [`Key::sdl_keycode`] or [`Key::from_sdl_keycode`] to cross the SDL boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u8);

macro_rules! keys {
    ($($index:literal => $name:ident, $label:literal, $sdl:expr;)*) => {
        #[allow(non_upper_case_globals)]
        impl Key {
            $(pub const $name: Key = Key($index);)*

            /// Number of known keys.
            pub const COUNT: usize = 0 $(+ { stringify!($name); 1 })*;

            /// The key at a binding index, if it is one this crate names.
            #[must_use]
            pub const fn from_index(index: i32) -> Option<Key> {
                if index >= 0 && index < Self::COUNT as i32 {
                    Some(Key(index as u8))
                } else {
                    None
                }
            }

            /// The binding index stored in the map.
            #[must_use]
            pub const fn index(self) -> i32 {
                self.0 as i32
            }

            /// The SDL 2 keycode mGBA's SDL frontend would store for this key.
            #[must_use]
            pub const fn sdl_keycode(self) -> i32 {
                match self {
                    $(Key::$name => $sdl,)*
                    Key(_) => -1,
                }
            }

            /// The display name used by the remap menu.
            #[must_use]
            pub const fn name(self) -> &'static str {
                match self {
                    $(Key::$name => $label,)*
                    Key(_) => "",
                }
            }
        }

        /// An iterator over every named key, in binding-index order.
        pub fn all() -> impl Iterator<Item = Key> {
            (0..Key::COUNT as i32).filter_map(Key::from_index)
        }
    };
}

keys! {
    0 => A, "A", 'a' as i32;
    1 => B, "B", 'b' as i32;
    2 => C, "C", 'c' as i32;
    3 => D, "D", 'd' as i32;
    4 => E, "E", 'e' as i32;
    5 => F, "F", 'f' as i32;
    6 => G, "G", 'g' as i32;
    7 => H, "H", 'h' as i32;
    8 => I, "I", 'i' as i32;
    9 => J, "J", 'j' as i32;
    10 => K, "K", 'k' as i32;
    11 => L, "L", 'l' as i32;
    12 => M, "M", 'm' as i32;
    13 => N, "N", 'n' as i32;
    14 => O, "O", 'o' as i32;
    15 => P, "P", 'p' as i32;
    16 => Q, "Q", 'q' as i32;
    17 => R, "R", 'r' as i32;
    18 => S, "S", 's' as i32;
    19 => T, "T", 't' as i32;
    20 => U, "U", 'u' as i32;
    21 => V, "V", 'v' as i32;
    22 => W, "W", 'w' as i32;
    23 => X, "X", 'x' as i32;
    24 => Y, "Y", 'y' as i32;
    25 => Z, "Z", 'z' as i32;
    26 => Num0, "0", '0' as i32;
    27 => Num1, "1", '1' as i32;
    28 => Num2, "2", '2' as i32;
    29 => Num3, "3", '3' as i32;
    30 => Num4, "4", '4' as i32;
    31 => Num5, "5", '5' as i32;
    32 => Num6, "6", '6' as i32;
    33 => Num7, "7", '7' as i32;
    34 => Num8, "8", '8' as i32;
    35 => Num9, "9", '9' as i32;
    36 => Up, "Up", sdl_key::UP;
    37 => Down, "Down", sdl_key::DOWN;
    38 => Left, "Left", sdl_key::LEFT;
    39 => Right, "Right", sdl_key::RIGHT;
    40 => Return, "Enter", sdl_key::RETURN;
    41 => Backspace, "Backspace", sdl_key::BACKSPACE;
    42 => Tab, "Tab", sdl_key::TAB;
    43 => Space, "Space", sdl_key::SPACE;
    44 => Escape, "Escape", sdl_key::ESCAPE;
    45 => Backquote, "`", sdl_key::BACKQUOTE;
    46 => Backslash, "\\", sdl_key::BACKSLASH;
    47 => Minus, "-", '-' as i32;
    48 => Equals, "=", '=' as i32;
    49 => LeftBracket, "[", '[' as i32;
    50 => RightBracket, "]", ']' as i32;
    51 => Semicolon, ";", ';' as i32;
    52 => Quote, "'", '\'' as i32;
    53 => Comma, ",", ',' as i32;
    54 => Period, ".", '.' as i32;
    55 => Slash, "/", '/' as i32;
    56 => F1, "F1", sdl_key::F1;
    57 => F2, "F2", sdl_key::F2;
    58 => F3, "F3", sdl_key::F3;
    59 => F4, "F4", sdl_key::F4;
    60 => F5, "F5", sdl_key::F5;
    61 => F6, "F6", sdl_key::F6;
    62 => F7, "F7", sdl_key::F7;
    63 => F8, "F8", sdl_key::F8;
    64 => F9, "F9", sdl_key::F9;
    65 => F10, "F10", sdl_key::F10;
    66 => F11, "F11", sdl_key::F11;
    67 => F12, "F12", sdl_key::F12;
    68 => LeftShift, "Left Shift", sdl_key::LSHIFT;
    69 => RightShift, "Right Shift", sdl_key::RSHIFT;
    70 => LeftCtrl, "Left Ctrl", sdl_key::LCTRL;
    71 => RightCtrl, "Right Ctrl", sdl_key::RCTRL;
    72 => LeftAlt, "Left Alt", sdl_key::LALT;
    73 => RightAlt, "Right Alt", sdl_key::RALT;
    74 => Home, "Home", sdl_key::HOME;
    75 => End, "End", sdl_key::END;
    76 => PageUp, "Page Up", sdl_key::PAGEUP;
    77 => PageDown, "Page Down", sdl_key::PAGEDOWN;
    78 => Insert, "Insert", sdl_key::INSERT;
    79 => Delete, "Delete", sdl_key::DELETE;
}

impl Key {
    /// Translates an SDL 2 keycode into a [`Key`], if this crate names it.
    #[must_use]
    pub const fn from_sdl_keycode(code: i32) -> Option<Key> {
        match code {
            sdl_key::RETURN => Some(Key::Return),
            sdl_key::ESCAPE => Some(Key::Escape),
            sdl_key::BACKSPACE => Some(Key::Backspace),
            sdl_key::TAB => Some(Key::Tab),
            sdl_key::SPACE => Some(Key::Space),
            sdl_key::BACKQUOTE => Some(Key::Backquote),
            sdl_key::BACKSLASH => Some(Key::Backslash),
            sdl_key::UP => Some(Key::Up),
            sdl_key::DOWN => Some(Key::Down),
            sdl_key::LEFT => Some(Key::Left),
            sdl_key::RIGHT => Some(Key::Right),
            sdl_key::INSERT => Some(Key::Insert),
            sdl_key::HOME => Some(Key::Home),
            sdl_key::PAGEUP => Some(Key::PageUp),
            sdl_key::DELETE => Some(Key::Delete),
            sdl_key::END => Some(Key::End),
            sdl_key::PAGEDOWN => Some(Key::PageDown),
            sdl_key::F1 => Some(Key::F1),
            sdl_key::F2 => Some(Key::F2),
            sdl_key::F3 => Some(Key::F3),
            sdl_key::F4 => Some(Key::F4),
            sdl_key::F5 => Some(Key::F5),
            sdl_key::F6 => Some(Key::F6),
            sdl_key::F7 => Some(Key::F7),
            sdl_key::F8 => Some(Key::F8),
            sdl_key::F9 => Some(Key::F9),
            sdl_key::F10 => Some(Key::F10),
            sdl_key::F11 => Some(Key::F11),
            sdl_key::F12 => Some(Key::F12),
            sdl_key::LCTRL => Some(Key::LeftCtrl),
            sdl_key::LSHIFT => Some(Key::LeftShift),
            sdl_key::LALT => Some(Key::LeftAlt),
            sdl_key::RCTRL => Some(Key::RightCtrl),
            sdl_key::RSHIFT => Some(Key::RightShift),
            sdl_key::RALT => Some(Key::RightAlt),
            other => ascii_key(other),
        }
    }
}

const fn ascii_key(code: i32) -> Option<Key> {
    match code {
        x if x >= 'a' as i32 && x <= 'z' as i32 => Key::from_index(x - 'a' as i32),
        x if x >= '0' as i32 && x <= '9' as i32 => {
            Key::from_index(Key::Num0.index() + (x - '0' as i32))
        }
        x if x == '-' as i32 => Some(Key::Minus),
        x if x == '=' as i32 => Some(Key::Equals),
        x if x == '[' as i32 => Some(Key::LeftBracket),
        x if x == ']' as i32 => Some(Key::RightBracket),
        x if x == ';' as i32 => Some(Key::Semicolon),
        x if x == '\'' as i32 => Some(Key::Quote),
        x if x == ',' as i32 => Some(Key::Comma),
        x if x == '.' as i32 => Some(Key::Period),
        x if x == '/' as i32 => Some(Key::Slash),
        _ => None,
    }
}
