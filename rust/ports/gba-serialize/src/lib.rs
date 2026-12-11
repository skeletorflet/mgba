#![forbid(unsafe_code)]
//! Rust port of mGBA's top-level GBA savestate serializer (`src/gba/serialize.c`).
//!
//! [`Savestate`] is a 0x61000-byte buffer with the exact layout of `struct GBASerializedState`.
//! [`serialize`] writes the fields the top-level unit owns and hands the opaque subunit segments
//! to a [`GbaState`] host; [`deserialize`] performs the same validation as the C original and
//! replays its restore order through a [`RestoreTarget`].
//!
//! The version magic is `0x0100000B`. Older versions are accepted, newer versions are rejected.
//! Reserved space that neither the top-level unit nor a subunit writes is left untouched, exactly
//! like the C implementation.

mod serialize;
mod state;

pub use serialize::{GbaState, LoadError, RestoreTarget, deserialize, serialize};
pub use state::{
    CartridgeInfo, CpuState, GBA_ARM7TDMI_FREQUENCY, GBA_BIOS_CHECKSUM, GBA_SIZE_BIOS,
    GBA_SIZE_ROM0, MiscFlags, SAVESTATE_MAGIC, SAVESTATE_VERSION, STATE_SIZE, Savestate, Segment,
    StateSizeError, WORD_SIZE_ARM, WORD_SIZE_THUMB, offsets,
};
