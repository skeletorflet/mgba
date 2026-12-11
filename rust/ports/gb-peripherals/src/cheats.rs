#![forbid(unsafe_code)]
//! GB cheat formats, from `src/gb/cheats.c`.
//!
//! The `cheats` crate already carries the shared `mCheatSet`/`mCheatDevice` machinery, including
//! the GB parser for `src/gb/cheats.c` (`cheats::gb`). This module is the GB entry point for the
//! peripheral crate: it re-exports the parser and the device types, and adds [``create_device``]
//! for the `GBCheatDeviceCreate` factory (a GB-configured `mCheatDevice`).
//!
//! Parsed GB codes are `CHEAT_ASSIGN` entries of width 1; Game Genie codes additionally produce
//! entries in the set's ROM patch list, with the same address nibble shuffle, `ROR`-based
//! checksum and default third operand as the C parser.

pub use cheats::gb;
pub use cheats::gb::{GbCheatSet, cheat_type};
pub use cheats::{
    Cheat, CheatDevice, CheatPatch, CheatSet, CheatSetData, CheatType, Memory, MemoryBlock,
};

/// `GBCheatDeviceCreate`: a cheat device whose `createSet` builds GB sets.
#[must_use]
pub fn create_device() -> CheatDevice {
    CheatDevice::gb()
}

/// `GBCheatSetCreate`: creates one GB cheat set.
#[must_use]
pub fn create_set(name: Option<&str>) -> CheatSet {
    gb::new(name)
}
