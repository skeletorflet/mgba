#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA input platform info, from `src/gba/input.c`.
//!
//! The C table `GBAInputInfo` is pure data: the platform name, the key ids in `enum GBAKey`
//! order, and the hat directions. [`KEY_IDS`] keeps that order and [`GbaKey`] keeps every
//! numeric value, so a key index doubles as its `KEYINPUT` register bit (active low).
//!
//! `mInputMapInit` only records the platform info and leaves every map absent; the C defines
//! no bindings here and neither does the port. [`input_map`] is the init equivalent, and a
//! fresh map reports [`GBA_KEY_NONE`] for every key until bindings are added.

pub use core_input::{HatBindings, InputMap, PlatformInfo};

/// `GBAInputInfo.platformName`.
pub const PLATFORM_NAME: &str = "gba";

/// `enum GBAKey`, in the C declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i32)]
pub enum GbaKey {
    A = 0,
    B = 1,
    Select = 2,
    Start = 3,
    Right = 4,
    Left = 5,
    Up = 6,
    Down = 7,
    R = 8,
    L = 9,
}

impl GbaKey {
    /// `GBA_KEY_MAX`: the number of keys, and so the number of `KEYINPUT` bits.
    pub const COUNT: usize = 10;
    /// `GBA_KEY_NONE`, the input index a map reports for an unbound key.
    pub const NONE: i32 = -1;
    /// Every key in table order.
    pub const ALL: [Self; Self::COUNT] = [
        Self::A,
        Self::B,
        Self::Select,
        Self::Start,
        Self::Right,
        Self::Left,
        Self::Up,
        Self::Down,
        Self::R,
        Self::L,
    ];

    /// The `KEYINPUT` bit position, which is also the key's input index.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// The `KEYINPUT` bit mask for this key.
    #[must_use]
    pub const fn mask(self) -> u16 {
        1u16 << self.index()
    }
}

/// `GBA_KEY_MAX`.
pub const GBA_KEY_MAX: usize = GbaKey::COUNT;
/// `GBA_KEY_NONE`.
pub const GBA_KEY_NONE: i32 = GbaKey::NONE;

/// `GBAInputInfo.keyId`, in the same order as [`GbaKey::ALL`].
pub const KEY_IDS: [&str; GBA_KEY_MAX] = [
    "A", "B", "Select", "Start", "Right", "Left", "Up", "Down", "R", "L",
];

/// `GBAInputInfo.hat`, with each direction bound to its key index.
pub const HAT: HatBindings = HatBindings::new(
    GbaKey::Up as i32,
    GbaKey::Right as i32,
    GbaKey::Down as i32,
    GbaKey::Left as i32,
);

/// The name of a key, matching `GBAInputInfo.keyId[key]`.
#[must_use]
pub fn key_id(key: GbaKey) -> &'static str {
    KEY_IDS[key.index()]
}

/// `GBAInputInfo` as the input-map platform info.
#[must_use]
pub fn platform_info() -> PlatformInfo {
    PlatformInfo::new(PLATFORM_NAME, KEY_IDS).with_hat(HAT)
}

/// C `mInputMapInit(&map, &GBAInputInfo)`.
#[must_use]
pub fn input_map() -> InputMap {
    InputMap::new(platform_info())
}
