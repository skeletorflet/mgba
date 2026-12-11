//! Savestate save/load flow, from `src/core/serialize.c` and `include/mgba/core/serialize.h`.
//!
//! The C functions take a concrete `struct mCore`; the parts that only need the state buffer,
//! the extra-state extdata and the extdata container are expressed through [`CoreState`].
//! The PNG screenshot path is compiled out (`USE_PNG` undefined), matching the C build used by
//! the oracle.

use std::io::SeekFrom;
use std::time::{SystemTime, UNIX_EPOCH};

use mgba_util::vfs::VFile;

use crate::extdata::{EXTDATA_META_CREATOR, EXTDATA_META_TIME, StateExtdata};

/// `SAVESTATE_SCREENSHOT`.
pub const SAVESTATE_SCREENSHOT: u32 = 1;
/// `SAVESTATE_SAVEDATA`.
pub const SAVESTATE_SAVEDATA: u32 = 2;
/// `SAVESTATE_CHEATS`.
pub const SAVESTATE_CHEATS: u32 = 4;
/// `SAVESTATE_RTC`.
pub const SAVESTATE_RTC: u32 = 8;
/// `SAVESTATE_METADATA`.
pub const SAVESTATE_METADATA: u32 = 16;
/// `SAVESTATE_ALL`.
pub const SAVESTATE_ALL: u32 = 31;

/// `projectName`, configured from `version.cmake` like the C `version.c`.
pub const PROJECT_NAME: &str = env!("MGBA_PROJECT_NAME");
/// `projectVersion`, configured from `version.cmake` like the C `version.c`.
pub const PROJECT_VERSION: &str = env!("MGBA_PROJECT_VERSION");

/// The core operations `mCoreSaveStateNamed` and `mCoreLoadStateNamed` need.
///
/// This is the abstraction boundary the ticket for this port draws: a core owns its state
/// buffer and decides which extra-state items go in the extdata set. The remaining
/// flag-driven payloads in the C functions (savedata cloning/restoration, cheat devices, RTC
/// sources and screenshot uploads) are concrete-core entry points and are not part of this
/// trait; their payload tags remain accessible through [`StateExtdata`].
pub trait CoreState {
    /// `core->stateSize`: the size of the opaque state blob.
    fn state_size(&self) -> usize;

    /// `core->saveState`: fills the whole buffer with the current state.
    ///
    /// The C return value is ignored by the savestate code.
    fn save_state(&mut self, state: &mut [u8]);

    /// `core->loadState`: restores from a state blob and reports success.
    fn load_state(&mut self, state: &[u8]) -> bool;

    /// `core->saveExtraState`: adds implementation-specific extdata items.
    ///
    /// The C return value is ignored by the savestate code.
    fn save_extra_state(&mut self, extdata: &mut StateExtdata);

    /// `core->loadExtraState`: consumes implementation-specific extdata items.
    ///
    /// The C return value is ignored by the savestate code.
    fn load_extra_state(&mut self, extdata: &StateExtdata);
}

/// `mCoreSaveStateNamed`'s `SAVESTATE_METADATA` items: creation time and creator string.
fn put_metadata(extdata: &mut StateExtdata) {
    if let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) {
        let usec = elapsed.as_micros() as u64;
        extdata.put(EXTDATA_META_TIME, usec.to_le_bytes().to_vec());
    }

    // snprintf(creator, sizeof(creator), "%s %s", projectName, projectVersion): the C buffer
    // caps the text at 255 bytes and the stored item includes its NUL terminator.
    let mut creator = format!("{PROJECT_NAME} {PROJECT_VERSION}").into_bytes();
    creator.truncate(255);
    creator.push(0);
    extdata.put(EXTDATA_META_CREATOR, creator);
}

/// `mCoreSaveStateNamed`: writes the core state and its extdata bundle at the start of `vf`.
///
/// The state is written at offset 0 after truncating the file to its size, then the extdata
/// container is appended. The C code returns `true` even when serializing extdata fails, which
/// is reproduced here.
///
/// Only [`SAVESTATE_METADATA`] adds items here. The C code also fetches savedata, cheat and RTC
/// payloads through concrete-core entry points (`savedataClone`, `cheatDevice`,
/// `rtc.serialize`) that [`CoreState`] does not model, so those bits do not change this
/// function's output; core-specific extra state still flows through
/// [`CoreState::save_extra_state`]. The container itself is available directly through
/// [`StateExtdata::serialize`].
pub fn save_state_named(core: &mut dyn CoreState, vf: &mut dyn VFile, flags: u32) -> bool {
    let mut extdata = StateExtdata::new();
    let state_size = core.state_size();

    core.save_extra_state(&mut extdata);
    if flags & SAVESTATE_METADATA != 0 {
        put_metadata(&mut extdata);
    }

    let _ = vf.truncate(state_size as u64);
    if vf.seek(SeekFrom::Start(0)).is_err() {
        return false;
    }
    let mut state = vec![0u8; state_size];
    core.save_state(&mut state);
    if vf.write(&state).ok() != Some(state_size) {
        return false;
    }
    if vf.seek(SeekFrom::Start(state_size as u64)).is_err() {
        return false;
    }
    let _ = extdata.serialize(vf);
    true
}

/// `mCoreExtractState`: reads the state blob at offset 0, then deserializes the extdata that
/// follows it into `extdata` when provided.
///
/// Returns `None` when the file is shorter than the core's state size. Extdata deserialization
/// failures do not discard the state, exactly as in C.
#[must_use]
pub fn extract_state(
    core: &dyn CoreState,
    vf: &mut dyn VFile,
    extdata: Option<&mut StateExtdata>,
) -> Option<Vec<u8>> {
    let state_size = core.state_size();
    let mut state = vec![0u8; state_size];
    // The C code ignores the seek result and reads wherever the file is positioned.
    let _ = vf.seek(SeekFrom::Start(0));
    if vf.read(&mut state).ok() != Some(state_size) {
        return None;
    }
    if let Some(extdata) = extdata {
        extdata.deserialize(vf);
    }
    Some(state)
}

/// `mCoreExtractExtdata`: deserializes the extdata container that follows the core state.
pub fn extract_extdata(
    core: &dyn CoreState,
    vf: &mut dyn VFile,
    extdata: &mut StateExtdata,
) -> bool {
    let state_size = core.state_size();
    // The C code ignores the seek result.
    let _ = vf.seek(SeekFrom::Start(state_size as u64));
    extdata.deserialize(vf)
}

/// `mCoreLoadStateNamed`'s state and extdata flow: extract, load the state, then hand the
/// extra-state bundle to the core.
///
/// Returns the result of `core->loadState`; a missing or short state fails before the core is
/// called. `flags` mirrors the C signature, but the screenshot, savedata, cheat and RTC
/// consumers it controls are concrete-core entry points outside [`CoreState`], so it does not
/// change this function's behavior.
pub fn load_state_named(core: &mut dyn CoreState, vf: &mut dyn VFile, _flags: u32) -> bool {
    let mut extdata = StateExtdata::new();
    let Some(state) = extract_state(core, vf, Some(&mut extdata)) else {
        return false;
    };
    let success = core.load_state(&state);
    core.load_extra_state(&extdata);
    success
}
