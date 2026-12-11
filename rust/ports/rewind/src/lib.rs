#![forbid(unsafe_code)]
//! Rust port of mGBA's rewind buffer from `src/core/rewind.c`.
//!
//! The C context owns two `VFileMemChunk` state snapshots and a vector of `PatchFast` XOR
//! deltas. This port owns the snapshots as [`Vec<u8>`] and keeps a compact run list of XOR
//! bytes for each delta; the delta encoding itself is internal, while the ring arithmetic,
//! frame counts and restored state bytes match the C original exactly.
//!
//! A rewind buffer holds `entries` deltas. Every [`Rewind::append`] saves a state into the
//! older of the two snapshots, then stores the difference from the previous state in the slot
//! after the current one (wrapping at the end). [`Rewind::restore`] walks the ring backwards,
//! reconstructing each earlier snapshot from the newer one with the stored XOR delta, and
//! finally loads the snapshot the core should resume from.
//!
//! The C build's `onThread` diffing mode only changes *when* `_rewindDiff` runs; the buffer
//! math is identical, so this port is synchronous. The C `mCoreRewindContextDeinit` maps to
//! dropping the [`Rewind`] value.
//!
//! States are opaque to the buffer, so the core is abstracted behind [`CoreState`] (the same
//! `stateSize`/`saveState`/`loadState` boundary the other core ports use). The C
//! `mCoreSaveStateNamed`/`mCoreLoadStateNamed` extdata payloads are not part of the rewind
//! buffer and therefore not part of the trait.
//!
//! The C fast-patch byte-tail logic is only well defined when the state size is a multiple of
//! 16; other sizes make it underflow a `memcpy`, so the differential tests compare against the
//! C original at multiples of 16 and exercise other sizes against this port directly.

/// The core operations the rewind buffer needs.
///
/// These mirror the `stateSize`, `saveState` and `loadState` entries of `struct mCore`.
pub trait CoreState {
    /// `core->stateSize`: the exact size of a state snapshot.
    fn state_size(&self) -> usize;

    /// `core->saveState`: fills all of `state` with the current state.
    ///
    /// The C return value is ignored by the rewind buffer.
    fn save_state(&mut self, state: &mut [u8]);

    /// `core->loadState`: restores a state snapshot.
    ///
    /// The rewind buffer ignores the result, as the C original does.
    fn load_state(&mut self, state: &[u8]) -> bool;
}

/// One XOR delta between two adjacent snapshots.
///
/// Runs are stored in ascending, non-overlapping order and their XOR bytes are concatenated in
/// `bytes`. A run only covers bytes that differed when the delta was taken; everything else is
/// copied from the newer snapshot during restoration.
#[derive(Default)]
struct Patch {
    runs: Vec<Run>,
    bytes: Vec<u8>,
}

struct Run {
    offset: usize,
    length: usize,
}

impl Patch {
    fn clear(&mut self) {
        self.runs.clear();
        self.bytes.clear();
    }

    /// `diffPatchFast`: XOR the two snapshots and retain the differing byte runs.
    fn diff(&mut self, previous: &[u8], current: &[u8]) {
        debug_assert_eq!(previous.len(), current.len());
        self.clear();

        let mut offset = 0;
        while offset < previous.len() {
            if previous[offset] == current[offset] {
                offset += 1;
                continue;
            }
            let start = offset;
            while offset < previous.len() && previous[offset] != current[offset] {
                offset += 1;
            }
            self.runs.push(Run {
                offset: start,
                length: offset - start,
            });
            self.bytes.extend(
                previous[start..offset]
                    .iter()
                    .zip(&current[start..offset])
                    .map(|(a, b)| a ^ b),
            );
        }
    }

    /// `applyPatch`: XOR the delta into `dst`, which already holds the newer snapshot.
    ///
    /// Like the C patch application, an out-of-range run stops the application where it is.
    fn apply(&self, dst: &mut [u8]) {
        let mut bytes = 0;
        for run in &self.runs {
            let end = run.offset + run.length;
            if end > dst.len() {
                return;
            }
            let xor = &self.bytes[bytes..bytes + run.length];
            for (byte, mask) in dst[run.offset..end].iter_mut().zip(xor) {
                *byte ^= *mask;
            }
            bytes += run.length;
        }
    }
}

/// Port of `struct mCoreRewindContext`.
pub struct Rewind {
    patches: Vec<Patch>,
    current: usize,
    size: usize,
    previous_state: Vec<u8>,
    current_state: Vec<u8>,
    rewind_frame_counter: i32,
}

impl Rewind {
    /// `mCoreRewindContextInit`: allocates `entries` delta slots.
    ///
    /// A zero capacity keeps the two snapshots but never retains a rewindable frame; the C
    /// original indexes the empty patch vector in that case, which this port does not need to
    /// reproduce.
    pub fn new(entries: usize) -> Self {
        Self {
            patches: (0..entries).map(|_| Patch::default()).collect(),
            current: 0,
            size: 0,
            previous_state: Vec::new(),
            current_state: Vec::new(),
            rewind_frame_counter: 0,
        }
    }

    /// Empties the buffer, as a fresh `mCoreRewindContextInit` would.
    pub fn reset(&mut self) {
        self.current = 0;
        self.size = 0;
        self.previous_state.clear();
        self.current_state.clear();
        self.rewind_frame_counter = 0;
        for patch in &mut self.patches {
            patch.clear();
        }
    }

    /// `mCoreRewindAppend`: snapshots `core` and records the delta from the previous snapshot.
    pub fn append<C: CoreState>(&mut self, core: &mut C) {
        // Save into the older snapshot, then rotate it to be the newer one.
        let mut next_state = std::mem::take(&mut self.previous_state);
        next_state.clear();
        next_state.resize(core.state_size(), 0);
        core.save_state(&mut next_state);

        self.previous_state = std::mem::take(&mut self.current_state);
        self.current_state = next_state;

        self.diff();
    }

    /// `_rewindDiff`: stores the delta from `previous_state` to `current_state`.
    fn diff(&mut self) {
        let mut size = self.previous_state.len();
        if size == 0 {
            // We are appending the first state.
            return;
        }

        if self.patches.is_empty() {
            // No delta slots: nothing is rewindable.
            self.current = 0;
            return;
        }

        self.current += 1;
        if self.size < self.patches.len() {
            self.size += 1;
        }
        if self.current >= self.patches.len() {
            self.current = 0;
        }

        let current_size = self.current_state.len();
        if current_size > size {
            self.previous_state.resize(current_size, 0);
            size = current_size;
        } else if size > current_size {
            self.current_state.truncate(size);
        }

        self.patches[self.current].diff(&self.previous_state[..size], &self.current_state[..size]);
    }

    /// `mCoreRewindRestore`: rewinds up to `count` states and loads the result into `core`.
    ///
    /// Returns `false` without touching the core when the buffer is empty. A `count` of zero
    /// still reloads the newest snapshot and returns `true` if one is available, matching C.
    pub fn restore<C: CoreState>(&mut self, core: &mut C, count: u32) -> bool {
        if self.size == 0 {
            return false;
        }

        let mut remaining = count;
        while remaining != 0 && self.size != 0 {
            if self.current == 0 {
                self.current = self.patches.len();
            }
            self.current -= 1;

            if self.size > 1 {
                let patch = &self.patches[self.current];
                let size = self.previous_state.len().min(self.current_state.len());
                let (source, target) = (&self.previous_state, &mut self.current_state);
                target[..size].copy_from_slice(&source[..size]);
                patch.apply(&mut target[..size]);
            }

            std::mem::swap(&mut self.previous_state, &mut self.current_state);
            remaining -= 1;
            self.size -= 1;
        }

        core.load_state(&self.current_state);
        true
    }

    /// Number of snapshots available to rewind through (`mCoreRewindContext::size`).
    pub fn size(&self) -> usize {
        self.size
    }

    /// Whether rewind has any snapshot available.
    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    /// Number of delta slots (`mCoreRewindContext::patchMemory` length).
    pub fn capacity(&self) -> usize {
        self.patches.len()
    }

    /// Index of the delta slot holding the newest difference (`mCoreRewindContext::current`).
    pub fn current(&self) -> usize {
        self.current
    }

    /// The snapshot from before the newest one (`mCoreRewindContext::previousState`).
    pub fn previous_state(&self) -> &[u8] {
        &self.previous_state
    }

    /// The newest snapshot (`mCoreRewindContext::currentState`).
    pub fn current_state(&self) -> &[u8] {
        &self.current_state
    }

    /// `mCoreRewindContext::rewindFrameCounter`, owned by the caller in the C API.
    pub fn rewind_frame_counter(&self) -> i32 {
        self.rewind_frame_counter
    }

    /// Sets `mCoreRewindContext::rewindFrameCounter`.
    pub fn set_rewind_frame_counter(&mut self, counter: i32) {
        self.rewind_frame_counter = counter;
    }
}
