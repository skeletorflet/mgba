//! Differential tests against the C original in `src/core/rewind.c`.
//!
//! The oracle compiles the real context, savestate and fast-patch code into the test binary.
//! Both implementations drive an identical fake core through the same random append/restore
//! sequence; frame counts, ring positions, both internal snapshots and every state the core
//! reloads are compared byte for byte.
//!
//! State sizes are kept multiples of 16. The C rewind buffer stores deltas with
//! `diffPatchFast`/`_fastApplyPatch`, whose byte-tail path uses a word index as a byte offset:
//! for a state size that is not a multiple of 16 it computes an underflowed `memcpy` length
//! and corrupts the heap. There is no defined C behaviour to compare against those sizes, so
//! [`arbitrary_state_sizes_round_trip`] checks the Rust buffer directly instead.

use std::ffi::c_void;
use std::slice;

use rewind::{CoreState, Rewind};

unsafe extern "C" {
    fn oracle_core_new(seed: u32, state_size: usize) -> *mut c_void;
    fn oracle_core_free(core: *mut c_void);
    fn oracle_core_advance(core: *mut c_void);
    fn oracle_core_frame(core: *mut c_void) -> u32;
    fn oracle_core_loaded(core: *mut c_void, size: *mut usize) -> *const u8;
    fn oracle_core_load_calls(core: *mut c_void) -> i32;

    fn oracle_rewind_new(entries: usize) -> *mut c_void;
    fn oracle_rewind_free(context: *mut c_void);
    fn oracle_rewind_append(context: *mut c_void, core: *mut c_void);
    fn oracle_rewind_restore(context: *mut c_void, core: *mut c_void, count: u32) -> i32;
    fn oracle_rewind_info(
        context: *mut c_void,
        current: *mut usize,
        size: *mut usize,
        capacity: *mut usize,
        frame_counter: *mut i32,
    );
    fn oracle_rewind_state(
        context: *mut c_void,
        which: i32,
        data: *mut *const u8,
        size: *mut usize,
    );
}

/// `struct mCoreRewindContext`.
struct OracleRewind(*mut c_void);

impl OracleRewind {
    fn new(entries: usize) -> Self {
        let context = unsafe { oracle_rewind_new(entries) };
        assert!(!context.is_null());
        Self(context)
    }

    fn append(&mut self, core: &mut OracleCore) {
        unsafe { oracle_rewind_append(self.0, core.0) };
    }

    fn restore(&mut self, core: &mut OracleCore, count: u32) -> bool {
        unsafe { oracle_rewind_restore(self.0, core.0, count) != 0 }
    }

    fn info(&self) -> (usize, usize, usize, i32) {
        let (mut current, mut size, mut capacity, mut counter) = (0, 0, 0, 0);
        unsafe {
            oracle_rewind_info(self.0, &mut current, &mut size, &mut capacity, &mut counter);
        }
        (current, size, capacity, counter)
    }

    /// `which` is 0 for `previousState` and 1 for `currentState`.
    fn state(&self, which: i32) -> Vec<u8> {
        let mut data: *const u8 = std::ptr::null();
        let mut size = 0;
        unsafe { oracle_rewind_state(self.0, which, &mut data, &mut size) };
        if size == 0 {
            Vec::new()
        } else {
            // SAFETY: the oracle points at its VFileMemChunk buffer, which stays alive until
            // the next append/restore.
            unsafe { slice::from_raw_parts(data, size) }.to_vec()
        }
    }
}

impl Drop for OracleRewind {
    fn drop(&mut self) {
        unsafe { oracle_rewind_free(self.0) };
    }
}

/// The oracle's fake `struct mCore`.
struct OracleCore(*mut c_void);

impl OracleCore {
    fn new(seed: u32, state_size: usize) -> Self {
        let core = unsafe { oracle_core_new(seed, state_size) };
        assert!(!core.is_null());
        Self(core)
    }

    fn advance(&mut self) {
        unsafe { oracle_core_advance(self.0) };
    }

    fn frame(&self) -> u32 {
        unsafe { oracle_core_frame(self.0) }
    }

    fn loaded(&self) -> Vec<u8> {
        let mut size = 0;
        let data = unsafe { oracle_core_loaded(self.0, &mut size) };
        if size == 0 {
            Vec::new()
        } else {
            // SAFETY: the oracle points at its internal loaded-state copy.
            unsafe { slice::from_raw_parts(data, size) }.to_vec()
        }
    }

    fn load_calls(&self) -> i32 {
        unsafe { oracle_core_load_calls(self.0) }
    }
}

impl Drop for OracleCore {
    fn drop(&mut self) {
        unsafe { oracle_core_free(self.0) };
    }
}

/// The Rust-side fake core, matching `tests/support/oracle.c` exactly.
struct FakeCore {
    state_size: usize,
    seed: u32,
    frame: u32,
    loaded: Vec<u8>,
    load_calls: i32,
}

impl FakeCore {
    fn new(seed: u32, state_size: usize) -> Self {
        Self {
            state_size,
            seed,
            frame: 0,
            loaded: Vec::new(),
            load_calls: 0,
        }
    }

    fn advance(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }
}

/// Snapshot layout shared with the C oracle.
fn fill_state(seed: u32, frame: u32, state: &mut [u8]) {
    for (i, byte) in state.iter_mut().enumerate() {
        *byte = ((i as u32)
            .wrapping_mul(37)
            .wrapping_add(seed)
            .wrapping_add(frame.wrapping_mul(13))
            & 0xFF) as u8;
    }
    for (i, byte) in state.iter_mut().take(4).enumerate() {
        *byte = (frame >> (8 * i)) as u8;
    }
}

impl CoreState for FakeCore {
    fn state_size(&self) -> usize {
        self.state_size
    }

    fn save_state(&mut self, state: &mut [u8]) {
        assert_eq!(state.len(), self.state_size);
        fill_state(self.seed, self.frame, state);
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        assert_eq!(state.len(), self.state_size);
        let mut frame = 0u32;
        for (i, byte) in state.iter().take(4).enumerate() {
            frame |= u32::from(*byte) << (8 * i);
        }
        self.frame = frame;
        self.loaded.clear();
        self.loaded.extend_from_slice(state);
        self.load_calls += 1;
        true
    }
}

#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            self.next_u32() as usize % bound
        }
    }
}

fn compare(
    rewind: &Rewind,
    core: &FakeCore,
    c_rewind: &OracleRewind,
    c_core: &OracleCore,
    context: &str,
) {
    let (current, size, capacity, counter) = c_rewind.info();
    assert_eq!(rewind.current(), current, "{context}: current ring index");
    assert_eq!(rewind.size(), size, "{context}: rewindable frames");
    assert_eq!(rewind.capacity(), capacity, "{context}: capacity");
    assert_eq!(
        rewind.rewind_frame_counter(),
        counter,
        "{context}: rewind frame counter"
    );

    let c_previous = c_rewind.state(0);
    let c_current = c_rewind.state(1);
    assert_eq!(
        rewind.previous_state(),
        c_previous.as_slice(),
        "{context}: previous snapshot"
    );
    assert_eq!(
        rewind.current_state(),
        c_current.as_slice(),
        "{context}: current snapshot"
    );

    assert_eq!(core.frame, c_core.frame(), "{context}: core frame");
    assert_eq!(
        core.loaded.as_slice(),
        c_core.loaded().as_slice(),
        "{context}: restored snapshot"
    );
    assert_eq!(
        core.load_calls,
        c_core.load_calls(),
        "{context}: load call count"
    );
}

fn drive(
    rewind: &mut Rewind,
    core: &mut FakeCore,
    c_rewind: &mut OracleRewind,
    c_core: &mut OracleCore,
    rng: &mut Rng,
    steps: usize,
) {
    for step in 0..steps {
        let context = format!("step {step}");
        if rng.range(10) < 6 {
            core.advance();
            c_core.advance();
            rewind.append(core);
            c_rewind.append(c_core);
        } else {
            let count = rng.range(rewind.capacity() + 4) as u32;
            let rust_restored = rewind.restore(core, count);
            let c_restored = c_rewind.restore(c_core, count);
            assert_eq!(
                rust_restored, c_restored,
                "{context}: restore({count}) result"
            );
        }
        compare(rewind, core, c_rewind, c_core, &context);
    }
}

#[test]
fn random_sequences_match_c() {
    for &entries in &[1usize, 2, 3, 4, 5, 8, 17, 40] {
        // See the module comment: the C fast-patch tail path is undefined unless the state
        // size is a multiple of 16.
        for &state_size in &[0usize, 16, 32, 48, 64, 128, 256, 512, 1024] {
            for seed in 0u32..3 {
                let seed = seed.wrapping_mul(0x9E37_79B9);
                let mut rewind = Rewind::new(entries);
                let mut core = FakeCore::new(seed, state_size);
                let mut c_rewind = OracleRewind::new(entries);
                let mut c_core = OracleCore::new(seed, state_size);
                let mut rng =
                    Rng::new((u64::from(seed) << 32) ^ ((entries as u64) << 8) ^ state_size as u64);

                drive(
                    &mut rewind,
                    &mut core,
                    &mut c_rewind,
                    &mut c_core,
                    &mut rng,
                    200,
                );
            }
        }
    }
}

#[test]
fn reset_matches_a_fresh_context() {
    for &(entries, state_size) in &[(1usize, 0usize), (3, 32), (7, 64)] {
        let mut rewind = Rewind::new(entries);
        let mut core = FakeCore::new(0x1234_5678, state_size);
        let mut c_rewind = OracleRewind::new(entries);
        let mut c_core = OracleCore::new(0x1234_5678, state_size);
        let mut rng = Rng::new(entries as u64 ^ (state_size as u64) << 16);

        drive(
            &mut rewind,
            &mut core,
            &mut c_rewind,
            &mut c_core,
            &mut rng,
            80,
        );

        rewind.reset();
        let fresh_c = OracleRewind::new(entries);
        assert_eq!(rewind.size(), 0);
        assert_eq!(rewind.current(), 0);
        assert!(rewind.previous_state().is_empty());
        assert!(rewind.current_state().is_empty());
        compare(&rewind, &core, &fresh_c, &c_core, "after reset");

        let mut fresh_c = fresh_c;
        drive(
            &mut rewind,
            &mut core,
            &mut fresh_c,
            &mut c_core,
            &mut rng,
            120,
        );
    }
}

#[test]
fn empty_buffer_cannot_rewind() {
    let mut rewind = Rewind::new(4);
    let mut core = FakeCore::new(7, 32);
    let mut c_rewind = OracleRewind::new(4);
    let mut c_core = OracleCore::new(7, 32);

    assert!(rewind.is_empty());
    assert_eq!(rewind.capacity(), 4);
    assert!(!rewind.restore(&mut core, 1));
    assert_eq!(
        rewind.restore(&mut core, 1),
        c_rewind.restore(&mut c_core, 1)
    );
    assert_eq!(core.load_calls, 0);
    compare(&rewind, &core, &c_rewind, &c_core, "empty");
}

#[test]
fn zero_capacity_retains_no_frames() {
    let mut rewind = Rewind::new(0);
    let mut core = FakeCore::new(1, 16);
    for _ in 0..3 {
        core.advance();
        rewind.append(&mut core);
    }

    assert_eq!(rewind.capacity(), 0);
    assert_eq!(rewind.current(), 0);
    assert!(rewind.is_empty());
    assert!(!rewind.restore(&mut core, 1));
    assert_eq!(core.load_calls, 0);

    let mut expected = vec![0; 16];
    fill_state(core.seed, core.frame, &mut expected);
    assert_eq!(rewind.current_state(), expected.as_slice());
}

#[test]
fn zero_capacity_matches_c_for_a_single_append() {
    let mut rewind = Rewind::new(0);
    let mut core = FakeCore::new(1, 16);
    let mut c_rewind = OracleRewind::new(0);
    let mut c_core = OracleCore::new(1, 16);

    core.advance();
    c_core.advance();
    rewind.append(&mut core);
    c_rewind.append(&mut c_core);
    compare(&rewind, &core, &c_rewind, &c_core, "zero capacity");
}

#[test]
fn restore_zero_loads_newest_snapshot() {
    let mut rewind = Rewind::new(4);
    let mut core = FakeCore::new(11, 32);
    let mut c_rewind = OracleRewind::new(4);
    let mut c_core = OracleCore::new(11, 32);

    for _ in 0..3 {
        core.advance();
        c_core.advance();
        rewind.append(&mut core);
        c_rewind.append(&mut c_core);
    }
    let newest = rewind.current_state().to_vec();

    let rust_restored = rewind.restore(&mut core, 0);
    let c_restored = c_rewind.restore(&mut c_core, 0);
    assert_eq!(rust_restored, c_restored);
    assert!(rust_restored);
    assert_eq!(core.loaded, newest);
    compare(&rewind, &core, &c_rewind, &c_core, "restore(0)");
}

#[test]
fn rewinding_past_the_oldest_state_exhausts_the_buffer() {
    let mut rewind = Rewind::new(5);
    let mut core = FakeCore::new(3, 64);
    let mut c_rewind = OracleRewind::new(5);
    let mut c_core = OracleCore::new(3, 64);

    for _ in 0..9 {
        core.advance();
        c_core.advance();
        rewind.append(&mut core);
        c_rewind.append(&mut c_core);
    }
    assert_eq!(rewind.size(), 5);

    for round in 1..=6 {
        let count = 3;
        let rust_restored = rewind.restore(&mut core, count);
        let c_restored = c_rewind.restore(&mut c_core, count);
        assert_eq!(rust_restored, c_restored, "restore round {round}");
        compare(&rewind, &core, &c_rewind, &c_core, "restore round");
    }
    assert!(rewind.is_empty());
    assert!(!rewind.restore(&mut core, 1));
}

#[test]
fn arbitrary_state_sizes_round_trip() {
    for &entries in &[1usize, 2, 5, 17] {
        for &state_size in &[0usize, 1, 3, 5, 17, 33, 100, 255] {
            let mut rewind = Rewind::new(entries);
            let mut core = FakeCore::new(0xABCD_EF01, state_size);

            let appends = entries + 4;
            let mut snapshots = Vec::with_capacity(appends);
            for _ in 0..appends {
                core.advance();
                let mut expected = vec![0; state_size];
                fill_state(core.seed, core.frame, &mut expected);
                snapshots.push(expected);
                rewind.append(&mut core);
                assert_eq!(rewind.current_state(), snapshots.last().unwrap().as_slice());
            }

            if state_size == 0 {
                assert!(rewind.is_empty());
                assert!(!rewind.restore(&mut core, 1));
                assert_eq!(core.load_calls, 0);
                continue;
            }

            let available = appends - 1;
            assert_eq!(rewind.size(), available.min(entries));
            let mut next = snapshots.len() - 1;
            while rewind.restore(&mut core, 1) {
                next -= 1;
                assert_eq!(
                    core.loaded, snapshots[next],
                    "entries={entries} size={state_size}"
                );
            }
            assert_eq!(next, appends - available.min(entries) - 1);

            // Appending after a rewind branches from the restored frame.
            core.advance();
            let mut expected = vec![0; state_size];
            fill_state(core.seed, core.frame, &mut expected);
            rewind.append(&mut core);
            assert_eq!(rewind.current_state(), expected.as_slice());
        }
    }
}
