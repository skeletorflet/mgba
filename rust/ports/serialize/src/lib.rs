#![forbid(unsafe_code)]
//! Rust port of mGBA's savestate serialization: the extdata container from
//! `src/core/serialize.c` and the core save/load flow from `mCoreSaveStateNamed` and
//! `mCoreLoadStateNamed`.
//!
//! The C unit keeps state in raw pointers and `struct VFile` function tables. This port uses
//! owned [`Vec<u8>`] buffers and the [`mgba_util::vfs::VFile`] trait, and abstracts the core
//! behind [`CoreState`].
//!
//! The savestate layout, identical to the C original:
//!
//! ```text
//! [ core state, stateSize bytes ]
//! [ tag u32 LE | size i32 LE | offset i64 LE ]   one per item, ascending tag
//! [ 0 | 0 | 0 ]                                  sentinel header
//! [ item payloads in the same ascending tag order ]
//! ```
//!
//! There is no magic or version field in this container; unknown tags are skipped while
//! reading and truncated/corrupted headers make deserialization fail. All integers are little
//! endian.
//!
//! The PNG savestate path requires `USE_PNG` in C and is not part of this port, matching the
//! C build used by the oracle.

mod core;
mod extdata;

pub use core::{
    CoreState, PROJECT_NAME, PROJECT_VERSION, SAVESTATE_ALL, SAVESTATE_CHEATS, SAVESTATE_METADATA,
    SAVESTATE_RTC, SAVESTATE_SAVEDATA, SAVESTATE_SCREENSHOT, extract_extdata, extract_state,
    load_state_named, save_state_named,
};
pub use extdata::{
    EXTDATA_CHEATS, EXTDATA_MAX, EXTDATA_META_CREATOR, EXTDATA_META_TIME, EXTDATA_NONE,
    EXTDATA_RTC, EXTDATA_SAVEDATA, EXTDATA_SCREENSHOT, EXTDATA_SCREENSHOT_DIMENSIONS,
    EXTDATA_SUBSYSTEM_MAX, EXTDATA_SUBSYSTEM_START, StateExtdata, StateExtdataItem,
};
