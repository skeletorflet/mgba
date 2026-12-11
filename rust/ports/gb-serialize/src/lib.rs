#![forbid(unsafe_code)]
//! Rust port of mGBA's top-level GB savestate serializer (`src/gb/serialize.c`).
//!
//! [`Savestate`] is a 0x11800-byte buffer with the exact layout of `struct GBSerializedState`.
//! [`serialize`] writes the fields the top-level unit owns and hands the opaque subunit segments
//! to a [`GbState`] host; [`deserialize`] performs the same validation as the C original and
//! replays its restore order through a [`RestoreTarget`].
//!
//! The version magic is `0x00400003`. States from versions 2 and later carry the Super Game Boy
//! block; older states are accepted with that model bit cleared, and states newer than version 3
//! are rejected. Reserved space that neither the top-level unit nor a subunit writes is left
//! untouched, exactly like the C implementation.

mod serialize;
mod state;

pub use serialize::{GbState, LoadError, RestoreTarget, deserialize, serialize};
pub use state::{
    AudioStyle, CpuFlags, CpuState, DMG_SM83_FREQUENCY, GB_MAX_SAMPLES, GB_MODEL_CGB, GB_MODEL_SGB,
    GB_REG_BANK, GB_SIZE_HRAM, GB_SIZE_IO, GB_SIZE_OAM, GB_SIZE_VRAM, GB_SIZE_WORKING_RAM,
    GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS, GB_VIDEO_VERTICAL_TOTAL_PIXELS,
    SAVESTATE_MAGIC, SAVESTATE_VERSION, SGB_ATTRIBUTE_BUFFER_SIZE, SGB_ATTRIBUTES_SIZE,
    SGB_PACKET_CHUNK, SGB_PACKET_SIZE, SGB_SIZE_ATF_RAM, SGB_SIZE_CHAR_RAM, SGB_SIZE_MAP_RAM,
    SGB_SIZE_PAL_RAM, SM83_CORE_FETCH, STATE_SIZE, Savestate, Segment, SgbFlags, SgbSource,
    StateSizeError, VideoFlags, offsets,
};
