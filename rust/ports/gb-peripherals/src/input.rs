#![forbid(unsafe_code)]
//! Rust port of mGBA's GB input map, from `src/gb/input.c`.
//!
//! The C unit is a single exported [`GBInputInfo`] table: the platform name, the eight key
//! identifiers in `enum GBKey` order, and the D-pad hat bindings. The table is what the input
//! mapper reads, so the port exposes the same values as a constant.

/// `GB_KEY_A`.
pub const GB_KEY_A: usize = 0;
/// `GB_KEY_B`.
pub const GB_KEY_B: usize = 1;
/// `GB_KEY_SELECT`.
pub const GB_KEY_SELECT: usize = 2;
/// `GB_KEY_START`.
pub const GB_KEY_START: usize = 3;
/// `GB_KEY_RIGHT`.
pub const GB_KEY_RIGHT: usize = 4;
/// `GB_KEY_LEFT`.
pub const GB_KEY_LEFT: usize = 5;
/// `GB_KEY_UP`.
pub const GB_KEY_UP: usize = 6;
/// `GB_KEY_DOWN`.
pub const GB_KEY_DOWN: usize = 7;
/// `GB_KEY_MAX`.
pub const GB_KEY_MAX: usize = 8;

/// `struct mInputHatBindings`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HatBindings {
    /// `up` key index.
    pub up: i32,
    /// `right` key index.
    pub right: i32,
    /// `down` key index.
    pub down: i32,
    /// `left` key index.
    pub left: i32,
}

/// `struct mInputPlatformInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputPlatformInfo {
    /// `platformName`.
    pub platform_name: &'static str,
    /// `keyId`, `nKeys` entries.
    pub key_id: &'static [&'static str],
    /// `nKeys`.
    pub n_keys: usize,
    /// `hat`.
    pub hat: HatBindings,
}

/// `GBInputInfo`.
pub const GB_INPUT_INFO: InputPlatformInfo = InputPlatformInfo {
    platform_name: "gb",
    key_id: &["A", "B", "Select", "Start", "Right", "Left", "Up", "Down"],
    n_keys: GB_KEY_MAX,
    hat: HatBindings {
        up: GB_KEY_UP as i32,
        left: GB_KEY_LEFT as i32,
        down: GB_KEY_DOWN as i32,
        right: GB_KEY_RIGHT as i32,
    },
};
