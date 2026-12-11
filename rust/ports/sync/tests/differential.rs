//! Differential and behavioural tests against the C originals.
//!
//! The oracle compiles `src/core/sync.c` with the real platform mutex/condition primitives
//! and `src/core/lockstep.c` with the core-thread adapter removed. Every scenario below runs
//! the same script against both implementations and compares the observable values: counters,
//! flags, operation results and the frame counts left in an audio buffer.
//!
//! Video waits and audio high-water waits are genuinely threaded. The scripts synchronise on
//! a posted frame or on the producer acquiring the audio lock, so the compared outcome is
//! deterministic even though thread scheduling varies: the producer's own wait is what makes
//! the values independent of that scheduling.

use std::cell::RefCell;
use std::ffi::{c_uint, c_void};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sync::{AudioBuffer, CoreSync, CoreSyncOptions, Lockstep, LockstepCallbacks, LockstepUser};

unsafe extern "C" {
    fn oracle_sync_new() -> *mut c_void;
    fn oracle_sync_free(sync: *mut c_void);
    fn oracle_sync_load_core_opts(
        sync: *mut c_void,
        audio_sync: i32,
        video_sync: i32,
        fps_target: f32,
    );
    fn oracle_sync_pending(sync: *mut c_void) -> i32;
    fn oracle_sync_set_pending(sync: *mut c_void, pending: i32);
    fn oracle_sync_video_wait(sync: *mut c_void) -> i32;
    fn oracle_sync_set_video_wait(sync: *mut c_void, wait: i32);
    fn oracle_sync_audio_wait(sync: *mut c_void) -> i32;
    fn oracle_sync_set_audio_wait(sync: *mut c_void, wait: i32);
    fn oracle_sync_audio_high_water(sync: *mut c_void) -> usize;
    fn oracle_sync_set_audio_high_water(sync: *mut c_void, high_water: usize);
    fn oracle_sync_fps_target(sync: *mut c_void) -> f32;
    fn oracle_sync_set_fps_target(sync: *mut c_void, fps_target: f32);
    fn oracle_sync_post_frame(sync: *mut c_void);
    fn oracle_sync_force_frame(sync: *mut c_void);
    fn oracle_sync_wait_frame_start(sync: *mut c_void) -> i32;
    fn oracle_sync_wait_frame_end(sync: *mut c_void);
    fn oracle_sync_set_video_sync(sync: *mut c_void, wait: i32);
    fn oracle_sync_lock_audio(sync: *mut c_void);
    fn oracle_sync_unlock_audio(sync: *mut c_void);
    fn oracle_sync_consume_audio(sync: *mut c_void);
    fn oracle_sync_produce_audio(sync: *mut c_void, buffer: *mut c_void) -> i32;

    fn oracle_audio_new(capacity: usize, channels: c_uint) -> *mut c_void;
    fn oracle_audio_free(buffer: *mut c_void);
    fn oracle_audio_capacity(buffer: *mut c_void) -> usize;
    fn oracle_audio_available(buffer: *mut c_void) -> usize;
    fn oracle_audio_write(buffer: *mut c_void, samples: *const i16, frames: usize) -> usize;
    fn oracle_audio_read(buffer: *mut c_void, samples: *mut i16, frames: usize) -> usize;

    fn oracle_lockstep_new() -> *mut c_void;
    fn oracle_lockstep_free(lockstep: *mut c_void);
    fn oracle_lockstep_attached(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_phase(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_set(lockstep: *mut c_void, attached: i32, phase: i32, cycles: i32);
    fn oracle_lockstep_cycles(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_transfer_id(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_phase_constant(index: i32) -> i32;

    fn oracle_lockstep_ops_new(
        signal_result: i32,
        wait_result: i32,
        use_result: i32,
        unused_result: i32,
    ) -> *mut c_void;
    fn oracle_lockstep_lock(lockstep: *mut c_void);
    fn oracle_lockstep_unlock(lockstep: *mut c_void);
    fn oracle_lockstep_signal(lockstep: *mut c_void, mask: c_uint) -> i32;
    fn oracle_lockstep_wait(lockstep: *mut c_void, mask: c_uint) -> i32;
    fn oracle_lockstep_add_cycles(lockstep: *mut c_void, id: i32, cycles: i32);
    fn oracle_lockstep_use_cycles(lockstep: *mut c_void, id: i32, cycles: i32) -> i32;
    fn oracle_lockstep_unused_cycles(lockstep: *mut c_void, id: i32) -> i32;
    fn oracle_lockstep_unload(lockstep: *mut c_void, id: i32);
    fn oracle_lockstep_ops_locks(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_unlocks(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_signals(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_waits(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_adds(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_uses(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_unused(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_unloads(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_last_mask(lockstep: *mut c_void) -> c_uint;
    fn oracle_lockstep_ops_last_id(lockstep: *mut c_void) -> i32;
    fn oracle_lockstep_ops_last_cycles(lockstep: *mut c_void) -> i32;

    fn oracle_user_new(has_requested_id: i32, requested_id: i32) -> *mut c_void;
    fn oracle_user_free(user: *mut c_void);
    fn oracle_user_sleep(user: *mut c_void);
    fn oracle_user_wake(user: *mut c_void);
    fn oracle_user_requested_id(user: *mut c_void) -> i32;
    fn oracle_user_player_id_changed(user: *mut c_void, id: i32);
    fn oracle_user_sleeps(user: *mut c_void) -> i32;
    fn oracle_user_wakes(user: *mut c_void) -> i32;
    fn oracle_user_requested_calls(user: *mut c_void) -> i32;
    fn oracle_user_changed_calls(user: *mut c_void) -> i32;
    fn oracle_user_last_changed_id(user: *mut c_void) -> i32;
}

/// `mCoreSync` allocated and initialised by the oracle.
struct OracleSync(*mut c_void);

impl OracleSync {
    fn new() -> Self {
        let sync = unsafe { oracle_sync_new() };
        assert!(!sync.is_null());
        Self(sync)
    }

    fn load_core_opts(&self, opts: &CoreSyncOptions) {
        unsafe {
            oracle_sync_load_core_opts(
                self.0,
                i32::from(opts.audio_sync),
                i32::from(opts.video_sync),
                opts.fps_target,
            );
        }
    }

    fn pending(&self) -> i32 {
        unsafe { oracle_sync_pending(self.0) }
    }

    fn set_pending(&self, pending: i32) {
        unsafe { oracle_sync_set_pending(self.0, pending) };
    }

    fn video_wait(&self) -> bool {
        unsafe { oracle_sync_video_wait(self.0) != 0 }
    }

    fn set_video_wait(&self, wait: bool) {
        unsafe { oracle_sync_set_video_wait(self.0, i32::from(wait)) };
    }

    fn audio_wait(&self) -> bool {
        unsafe { oracle_sync_audio_wait(self.0) != 0 }
    }

    fn set_audio_wait(&self, wait: bool) {
        unsafe { oracle_sync_set_audio_wait(self.0, i32::from(wait)) };
    }

    fn audio_high_water(&self) -> usize {
        unsafe { oracle_sync_audio_high_water(self.0) }
    }

    fn set_audio_high_water(&self, high_water: usize) {
        unsafe { oracle_sync_set_audio_high_water(self.0, high_water) };
    }

    fn fps_target(&self) -> f32 {
        unsafe { oracle_sync_fps_target(self.0) }
    }

    fn set_fps_target(&self, fps_target: f32) {
        unsafe { oracle_sync_set_fps_target(self.0, fps_target) };
    }

    fn post_frame(&self) {
        unsafe { oracle_sync_post_frame(self.0) };
    }

    fn force_frame(&self) {
        unsafe { oracle_sync_force_frame(self.0) };
    }

    fn wait_frame_start(&self) -> bool {
        unsafe { oracle_sync_wait_frame_start(self.0) != 0 }
    }

    fn wait_frame_end(&self) {
        unsafe { oracle_sync_wait_frame_end(self.0) };
    }

    fn set_video_sync(&self, wait: bool) {
        unsafe { oracle_sync_set_video_sync(self.0, i32::from(wait)) };
    }

    fn lock_audio(&self) {
        unsafe { oracle_sync_lock_audio(self.0) };
    }

    fn unlock_audio(&self) {
        unsafe { oracle_sync_unlock_audio(self.0) };
    }

    fn consume_audio(&self) {
        unsafe { oracle_sync_consume_audio(self.0) };
    }

    fn produce_audio(&self, buffer: &OracleAudio) -> bool {
        unsafe { oracle_sync_produce_audio(self.0, buffer.0) != 0 }
    }
}

impl Drop for OracleSync {
    fn drop(&mut self) {
        unsafe { oracle_sync_free(self.0) };
    }
}

// The C implementation synchronises every shared field with its own mutexes and conditions;
// only scenarios that hold the corresponding lock share these values across threads.
unsafe impl Send for OracleSync {}
unsafe impl Sync for OracleSync {}

/// `mAudioBuffer` allocated by the oracle.
struct OracleAudio(*mut c_void);

impl OracleAudio {
    fn new(capacity: usize, channels: usize) -> Self {
        let buffer = unsafe { oracle_audio_new(capacity, channels as c_uint) };
        assert!(!buffer.is_null());
        Self(buffer)
    }

    fn capacity(&self) -> usize {
        unsafe { oracle_audio_capacity(self.0) }
    }

    fn available(&self) -> usize {
        unsafe { oracle_audio_available(self.0) }
    }

    fn write(&self, samples: &[i16], frames: usize) -> usize {
        unsafe { oracle_audio_write(self.0, samples.as_ptr(), frames) }
    }

    fn read(&self, samples: &mut [i16], frames: usize) -> usize {
        unsafe { oracle_audio_read(self.0, samples.as_mut_ptr(), frames) }
    }
}

impl Drop for OracleAudio {
    fn drop(&mut self) {
        unsafe { oracle_audio_free(self.0) };
    }
}

// The audio buffer's ring state is protected by the mCoreSync audio mutex in every threaded
// scenario (the same discipline C callers follow).
unsafe impl Send for OracleAudio {}
unsafe impl Sync for OracleAudio {}

/// Wait until a polled field reaches `expected`, failing the test instead of hanging forever.
fn wait_until(mut poll: impl FnMut() -> i32, expected: i32, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while poll() != expected {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::hint::spin_loop();
    }
}

fn samples(count: usize) -> Vec<i16> {
    (0..count).map(|i| i as i16).collect()
}

/* --- video ----------------------------------------------------------------------------- */

#[derive(Debug, PartialEq, Eq)]
struct VideoWaitOutcome {
    pending_after_post: i32,
    ready: bool,
    pending_after_end: i32,
    second_ready: bool,
}

fn c_video_wait_sequence() -> VideoWaitOutcome {
    let sync = Arc::new(OracleSync::new());
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: true,
        fps_target: 0.0,
    });
    let producer = {
        let sync = Arc::clone(&sync);
        thread::spawn(move || sync.post_frame())
    };

    let poll_sync = Arc::clone(&sync);
    wait_until(|| poll_sync.pending(), 1, "the C producer to post a frame");
    let pending_after_post = sync.pending();
    let ready = sync.wait_frame_start();
    sync.wait_frame_end();
    producer.join().unwrap();

    let pending_after_end = sync.pending();
    let second_ready = sync.wait_frame_start();
    sync.wait_frame_end();
    VideoWaitOutcome {
        pending_after_post,
        ready,
        pending_after_end,
        second_ready,
    }
}

fn rust_video_wait_sequence() -> VideoWaitOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: true,
        fps_target: 0.0,
    });
    let sync = Arc::new(sync);
    let producer = {
        let sync = Arc::clone(&sync);
        thread::spawn(move || sync.post_frame())
    };

    let poll_sync = Arc::clone(&sync);
    wait_until(
        || poll_sync.video_frame_pending(),
        1,
        "the Rust producer to post a frame",
    );
    let pending_after_post = sync.video_frame_pending();
    let frame = sync.wait_frame_start();
    let ready = frame.ready();
    sync.wait_frame_end(frame);
    producer.join().unwrap();

    let pending_after_end = sync.video_frame_pending();
    let frame = sync.wait_frame_start();
    let second_ready = frame.ready();
    sync.wait_frame_end(frame);
    VideoWaitOutcome {
        pending_after_post,
        ready,
        pending_after_end,
        second_ready,
    }
}

#[test]
fn video_wait_sequence_matches_c() {
    assert_eq!(c_video_wait_sequence(), rust_video_wait_sequence());
}

#[derive(Debug, PartialEq, Eq)]
struct VideoNoWaitOutcome {
    pending_after_posts: i32,
    first_ready: bool,
    pending_after_first: i32,
    second_ready: bool,
    pending_after_second: i32,
    forced_ready: bool,
    pending_after_force: i32,
}

fn c_video_no_wait_sequence() -> VideoNoWaitOutcome {
    let sync = OracleSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    sync.post_frame();
    sync.post_frame();
    let pending_after_posts = sync.pending();

    let first_ready = sync.wait_frame_start();
    sync.wait_frame_end();
    let pending_after_first = sync.pending();

    let second_ready = sync.wait_frame_start();
    sync.wait_frame_end();
    let pending_after_second = sync.pending();

    sync.force_frame();
    let forced_ready = sync.wait_frame_start();
    sync.wait_frame_end();
    let pending_after_force = sync.pending();

    VideoNoWaitOutcome {
        pending_after_posts,
        first_ready,
        pending_after_first,
        second_ready,
        pending_after_second,
        forced_ready,
        pending_after_force,
    }
}

fn rust_video_no_wait_sequence() -> VideoNoWaitOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    sync.post_frame();
    sync.post_frame();
    let pending_after_posts = sync.video_frame_pending();

    let frame = sync.wait_frame_start();
    let first_ready = frame.ready();
    sync.wait_frame_end(frame);
    let pending_after_first = sync.video_frame_pending();

    let frame = sync.wait_frame_start();
    let second_ready = frame.ready();
    sync.wait_frame_end(frame);
    let pending_after_second = sync.video_frame_pending();

    sync.force_frame();
    let frame = sync.wait_frame_start();
    let forced_ready = frame.ready();
    sync.wait_frame_end(frame);
    let pending_after_force = sync.video_frame_pending();

    VideoNoWaitOutcome {
        pending_after_posts,
        first_ready,
        pending_after_first,
        second_ready,
        pending_after_second,
        forced_ready,
        pending_after_force,
    }
}

#[test]
fn video_no_wait_sequence_matches_c() {
    assert_eq!(c_video_no_wait_sequence(), rust_video_no_wait_sequence());
}

#[derive(Debug, PartialEq, Eq)]
struct VideoFlagsOutcome {
    video_wait: bool,
    audio_wait: bool,
    high_water: usize,
    fps_bits: u32,
    pending: i32,
    video_wait_after_toggle: bool,
    high_water_after_toggle: usize,
    fps_bits_after_toggle: u32,
}

fn c_video_flags_sequence() -> VideoFlagsOutcome {
    let sync = OracleSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: true,
        video_sync: true,
        fps_target: 59.7275,
    });
    let video_wait = sync.video_wait();
    let audio_wait = sync.audio_wait();
    let high_water = sync.audio_high_water();
    let fps_bits = sync.fps_target().to_bits();
    sync.set_pending(17);
    let pending = sync.pending();

    sync.set_video_wait(false);
    sync.set_audio_wait(false);
    sync.set_audio_high_water(4096);
    sync.set_fps_target(120.0);
    VideoFlagsOutcome {
        video_wait,
        audio_wait,
        high_water,
        fps_bits,
        pending,
        video_wait_after_toggle: sync.video_wait(),
        high_water_after_toggle: sync.audio_high_water(),
        fps_bits_after_toggle: sync.fps_target().to_bits(),
    }
}

fn rust_video_flags_sequence() -> VideoFlagsOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: true,
        video_sync: true,
        fps_target: 59.7275,
    });
    let video_wait = sync.video_frame_wait();
    let audio_wait = sync.audio_wait();
    let high_water = sync.audio_high_water();
    let fps_bits = sync.fps_target().to_bits();
    sync.set_video_frame_pending(17);
    let pending = sync.video_frame_pending();

    sync.set_video_sync(false);
    sync.set_audio_wait(false);
    sync.set_audio_high_water(4096);
    sync.set_fps_target(120.0);
    VideoFlagsOutcome {
        video_wait,
        audio_wait,
        high_water,
        fps_bits,
        pending,
        video_wait_after_toggle: sync.video_frame_wait(),
        high_water_after_toggle: sync.audio_high_water(),
        fps_bits_after_toggle: sync.fps_target().to_bits(),
    }
}

#[test]
fn video_and_audio_flags_match_c() {
    assert_eq!(c_video_flags_sequence(), rust_video_flags_sequence());
}

#[derive(Debug, PartialEq, Eq)]
struct VideoToggleOutcome {
    ready: bool,
    pending_after: i32,
    video_wait: bool,
}

fn c_video_toggle_sequence() -> VideoToggleOutcome {
    let sync = Arc::new(OracleSync::new());
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: true,
        fps_target: 0.0,
    });
    let producer = {
        let sync = Arc::clone(&sync);
        thread::spawn(move || sync.post_frame())
    };

    let poll_sync = Arc::clone(&sync);
    wait_until(|| poll_sync.pending(), 1, "the C producer to block");
    sync.set_video_sync(false);

    let ready = sync.wait_frame_start();
    sync.wait_frame_end();
    producer.join().unwrap();
    VideoToggleOutcome {
        ready,
        pending_after: sync.pending(),
        video_wait: sync.video_wait(),
    }
}

fn rust_video_toggle_sequence() -> VideoToggleOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: true,
        fps_target: 0.0,
    });
    let sync = Arc::new(sync);
    let producer = {
        let sync = Arc::clone(&sync);
        thread::spawn(move || sync.post_frame())
    };

    let poll_sync = Arc::clone(&sync);
    wait_until(
        || poll_sync.video_frame_pending(),
        1,
        "the Rust producer to block",
    );
    sync.set_video_sync(false);

    let frame = sync.wait_frame_start();
    let ready = frame.ready();
    sync.wait_frame_end(frame);
    producer.join().unwrap();
    VideoToggleOutcome {
        ready,
        pending_after: sync.video_frame_pending(),
        video_wait: sync.video_frame_wait(),
    }
}

#[test]
fn video_sync_toggle_releases_blocked_producer() {
    assert_eq!(c_video_toggle_sequence(), rust_video_toggle_sequence());
}

#[test]
fn load_core_opts_defaults_match_c() {
    let c = OracleSync::new();
    c.load_core_opts(&CoreSyncOptions::default());
    let mut rust = CoreSync::new();
    rust.load_core_opts(&CoreSyncOptions::default());

    assert_eq!(c.fps_target().to_bits(), rust.fps_target().to_bits());
    assert_eq!(c.fps_target(), 60.0);
    assert_eq!(c.audio_high_water(), rust.audio_high_water());
    assert_eq!(c.audio_high_water(), 512);
    assert_eq!(c.video_wait(), rust.video_frame_wait());
    assert_eq!(c.audio_wait(), rust.audio_wait());
}

/* --- audio ----------------------------------------------------------------------------- */

#[derive(Debug, PartialEq, Eq)]
struct AudioSingleOutcome {
    capacity: usize,
    write: usize,
    available_after_write: usize,
    first: bool,
    read: usize,
    available_after_read: usize,
    second: bool,
    full_write: usize,
    available_full: usize,
    full: bool,
}

fn c_audio_single_sequence() -> AudioSingleOutcome {
    let sync = OracleSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    let buffer = OracleAudio::new(1024, 1);
    let capacity = buffer.capacity();
    let input = samples(1024);
    let write = buffer.write(&input[..600], 600);
    let available_after_write = buffer.available();

    sync.lock_audio();
    let first = sync.produce_audio(&buffer);

    let mut output = [0i16; 200];
    let read = buffer.read(&mut output, 200);
    let available_after_read = buffer.available();

    sync.lock_audio();
    let second = sync.produce_audio(&buffer);

    let full_write = buffer.write(&input, 1024);
    let available_full = buffer.available();
    sync.lock_audio();
    let full = sync.produce_audio(&buffer);

    AudioSingleOutcome {
        capacity,
        write,
        available_after_write,
        first,
        read,
        available_after_read,
        second,
        full_write,
        available_full,
        full,
    }
}

fn rust_audio_single_sequence() -> AudioSingleOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    let buffer = AudioBuffer::new(1024, 1);
    let capacity = buffer.capacity();
    let input = samples(1024);
    let write = buffer.write(&input[..600]);
    let available_after_write = buffer.available();

    let first = sync.produce_audio(sync.lock_audio(), &buffer);

    let mut output = [0i16; 200];
    let read = buffer.read(&mut output);
    let available_after_read = buffer.available();

    let second = sync.produce_audio(sync.lock_audio(), &buffer);

    let full_write = buffer.write(&input);
    let available_full = buffer.available();
    let full = sync.produce_audio(sync.lock_audio(), &buffer);

    AudioSingleOutcome {
        capacity,
        write,
        available_after_write,
        first,
        read,
        available_after_read,
        second,
        full_write,
        available_full,
        full,
    }
}

#[test]
fn audio_single_thread_sequence_matches_c() {
    assert_eq!(c_audio_single_sequence(), rust_audio_single_sequence());
}

#[derive(Debug, PartialEq, Eq)]
struct AudioUnlockOutcome {
    read: usize,
    available: usize,
    high_water: usize,
}

fn c_audio_unlock_sequence() -> AudioUnlockOutcome {
    let sync = OracleSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    let buffer = OracleAudio::new(16, 1);
    buffer.write(&samples(8), 8);

    sync.lock_audio();
    let mut output = [0i16; 4];
    let read = buffer.read(&mut output, 4);
    sync.unlock_audio();

    AudioUnlockOutcome {
        read,
        available: buffer.available(),
        high_water: sync.audio_high_water(),
    }
}

fn rust_audio_unlock_sequence() -> AudioUnlockOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: false,
        video_sync: false,
        fps_target: 0.0,
    });
    let buffer = AudioBuffer::new(16, 1);
    buffer.write(&samples(8));

    let audio = sync.lock_audio();
    let mut output = [0i16; 4];
    let read = buffer.read(&mut output);
    sync.unlock_audio(audio);

    AudioUnlockOutcome {
        read,
        available: buffer.available(),
        high_water: sync.audio_high_water(),
    }
}

#[test]
fn audio_plain_lock_unlock_matches_c() {
    assert_eq!(c_audio_unlock_sequence(), rust_audio_unlock_sequence());
}

#[derive(Debug, PartialEq, Eq)]
struct AudioWaitOutcome {
    capacity: usize,
    high_water: usize,
    produced: bool,
    read: usize,
    available_after: usize,
}

fn c_audio_wait_sequence() -> AudioWaitOutcome {
    let sync = Arc::new(OracleSync::new());
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: true,
        video_sync: false,
        fps_target: 0.0,
    });
    let buffer = Arc::new(OracleAudio::new(1024, 1));
    let input = samples(1024);
    buffer.write(&input[..600], 600);

    let started = Arc::new(AtomicBool::new(false));
    let producer = {
        let sync = Arc::clone(&sync);
        let buffer = Arc::clone(&buffer);
        let started = Arc::clone(&started);
        thread::spawn(move || {
            sync.lock_audio();
            started.store(true, Ordering::SeqCst);
            sync.produce_audio(&buffer)
        })
    };

    while !started.load(Ordering::SeqCst) {
        thread::yield_now();
    }
    sync.lock_audio();
    let mut output = [0i16; 200];
    let read = buffer.read(&mut output, 200);
    sync.consume_audio();

    let produced = producer.join().unwrap();
    AudioWaitOutcome {
        capacity: buffer.capacity(),
        high_water: sync.audio_high_water(),
        produced,
        read,
        available_after: buffer.available(),
    }
}

fn rust_audio_wait_sequence() -> AudioWaitOutcome {
    let mut sync = CoreSync::new();
    sync.load_core_opts(&CoreSyncOptions {
        audio_sync: true,
        video_sync: false,
        fps_target: 0.0,
    });
    let sync = Arc::new(sync);
    let buffer = Arc::new(AudioBuffer::new(1024, 1));
    buffer.write(&samples(600));

    let started = Arc::new(AtomicBool::new(false));
    let producer = {
        let sync = Arc::clone(&sync);
        let buffer = Arc::clone(&buffer);
        let started = Arc::clone(&started);
        thread::spawn(move || {
            let audio = sync.lock_audio();
            started.store(true, Ordering::SeqCst);
            sync.produce_audio(audio, &buffer)
        })
    };

    while !started.load(Ordering::SeqCst) {
        thread::yield_now();
    }
    let audio = sync.lock_audio();
    let mut output = [0i16; 200];
    let read = buffer.read(&mut output);
    sync.consume_audio(audio);

    let produced = producer.join().unwrap();
    AudioWaitOutcome {
        capacity: buffer.capacity(),
        high_water: sync.audio_high_water(),
        produced,
        read,
        available_after: buffer.available(),
    }
}

#[test]
fn audio_high_water_wait_matches_c() {
    assert_eq!(c_audio_wait_sequence(), rust_audio_wait_sequence());
}

#[test]
fn audio_wait_disabled_never_blocks_and_returns_change() {
    let sync = CoreSync::new();
    let buffer = AudioBuffer::new(64, 2);
    let frames = samples(32 * 2);
    assert_eq!(buffer.write(&frames), 32);
    let produced = sync.produce_audio(sync.lock_audio(), &buffer);
    assert!(produced);
    assert_eq!(buffer.available(), 32);
}

/* --- lockstep -------------------------------------------------------------------------- */

#[derive(Debug, PartialEq, Eq)]
struct LockstepStateOutcome {
    attached: i32,
    phase: i32,
    cycles: i32,
    transfer_id: i32,
    phase_constants: [i32; 5],
}

#[test]
fn lockstep_state_matches_c() {
    let c = unsafe { oracle_lockstep_new() };
    assert!(!c.is_null());
    let mut rust = Lockstep::new();

    let c_outcome = unsafe {
        oracle_lockstep_set(c, 3, sync::LockstepPhase::Starting.as_i32(), 1234);
        LockstepStateOutcome {
            attached: oracle_lockstep_attached(c),
            phase: oracle_lockstep_phase(c),
            cycles: oracle_lockstep_cycles(c),
            transfer_id: oracle_lockstep_transfer_id(c),
            phase_constants: [
                oracle_lockstep_phase_constant(0),
                oracle_lockstep_phase_constant(1),
                oracle_lockstep_phase_constant(2),
                oracle_lockstep_phase_constant(3),
                oracle_lockstep_phase_constant(4),
            ],
        }
    };
    unsafe { oracle_lockstep_free(c) };

    rust.attached = 3;
    rust.transfer_active = sync::LockstepPhase::Starting;
    rust.transfer_cycles = 1234;
    let rust_outcome = LockstepStateOutcome {
        attached: rust.attached,
        phase: rust.transfer_active.as_i32(),
        cycles: rust.transfer_cycles,
        transfer_id: rust.transfer_id,
        phase_constants: [
            sync::LockstepPhase::Idle.as_i32(),
            sync::LockstepPhase::Starting.as_i32(),
            sync::LockstepPhase::Started.as_i32(),
            sync::LockstepPhase::Finishing.as_i32(),
            sync::LockstepPhase::Finished.as_i32(),
        ],
    };
    assert_eq!(c_outcome, rust_outcome);

    // mLockstepInit leaves attached and the transfer phase idle and clears the callbacks.
    let fresh = unsafe { oracle_lockstep_new() };
    let fresh_attached = unsafe { oracle_lockstep_attached(fresh) };
    let fresh_phase = unsafe { oracle_lockstep_phase(fresh) };
    let fresh_id = unsafe { oracle_lockstep_transfer_id(fresh) };
    unsafe {
        oracle_lockstep_lock(fresh);
        oracle_lockstep_unlock(fresh);
        oracle_lockstep_free(fresh);
    }
    let rust_fresh = Lockstep::new();
    assert_eq!(
        (fresh_attached, fresh_phase, fresh_id),
        (
            rust_fresh.attached,
            rust_fresh.transfer_active.as_i32(),
            rust_fresh.transfer_id
        )
    );
}

#[derive(Debug, PartialEq, Eq)]
struct OpsOutcome {
    locks: i32,
    unlocks: i32,
    signals: i32,
    waits: i32,
    adds: i32,
    uses: i32,
    unused_calls: i32,
    unloads: i32,
    last_mask: u32,
    last_id: i32,
    last_cycles: i32,
    signal: bool,
    wait: bool,
    used: i32,
    unused: i32,
}

#[derive(Default)]
struct MockOpsState {
    locks: i32,
    unlocks: i32,
    signals: i32,
    waits: i32,
    adds: i32,
    uses: i32,
    unused_calls: i32,
    unloads: i32,
    last_mask: u32,
    last_id: i32,
    last_cycles: i32,
    signal_result: bool,
    wait_result: bool,
    use_result: i32,
    unused_result: i32,
}

struct MockOps {
    state: Rc<RefCell<MockOpsState>>,
}

impl LockstepCallbacks for MockOps {
    fn lock(&mut self) {
        self.state.borrow_mut().locks += 1;
    }

    fn unlock(&mut self) {
        self.state.borrow_mut().unlocks += 1;
    }

    fn signal(&mut self, mask: u32) -> bool {
        let mut state = self.state.borrow_mut();
        state.signals += 1;
        state.last_mask = mask;
        state.signal_result
    }

    fn wait(&mut self, mask: u32) -> bool {
        let mut state = self.state.borrow_mut();
        state.waits += 1;
        state.last_mask = mask;
        state.wait_result
    }

    fn add_cycles(&mut self, id: i32, cycles: i32) {
        let mut state = self.state.borrow_mut();
        state.adds += 1;
        state.last_id = id;
        state.last_cycles = cycles;
    }

    fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
        let mut state = self.state.borrow_mut();
        state.uses += 1;
        state.last_id = id;
        state.last_cycles = cycles;
        state.use_result
    }

    fn unused_cycles(&mut self, id: i32) -> i32 {
        let mut state = self.state.borrow_mut();
        state.unused_calls += 1;
        state.last_id = id;
        state.unused_result
    }

    fn unload(&mut self, id: i32) {
        let mut state = self.state.borrow_mut();
        state.unloads += 1;
        state.last_id = id;
    }
}

#[test]
fn lockstep_callback_dispatch_matches_c() {
    let c = unsafe { oracle_lockstep_ops_new(1, 0, 7, 5) };
    assert!(!c.is_null());

    let c_outcome = unsafe {
        oracle_lockstep_lock(c);
        let signal = oracle_lockstep_signal(c, 2) != 0;
        let wait = oracle_lockstep_wait(c, 4) != 0;
        oracle_lockstep_add_cycles(c, 1, 7);
        let used = oracle_lockstep_use_cycles(c, 2, 9);
        let unused = oracle_lockstep_unused_cycles(c, 3);
        oracle_lockstep_unload(c, 3);
        oracle_lockstep_unlock(c);
        OpsOutcome {
            locks: oracle_lockstep_ops_locks(c),
            unlocks: oracle_lockstep_ops_unlocks(c),
            signals: oracle_lockstep_ops_signals(c),
            waits: oracle_lockstep_ops_waits(c),
            adds: oracle_lockstep_ops_adds(c),
            uses: oracle_lockstep_ops_uses(c),
            unused_calls: oracle_lockstep_ops_unused(c),
            unloads: oracle_lockstep_ops_unloads(c),
            last_mask: oracle_lockstep_ops_last_mask(c),
            last_id: oracle_lockstep_ops_last_id(c),
            last_cycles: oracle_lockstep_ops_last_cycles(c),
            signal,
            wait,
            used,
            unused,
        }
    };
    unsafe { oracle_lockstep_free(c) };

    let rust_state = Rc::new(RefCell::new(MockOpsState {
        signal_result: true,
        wait_result: false,
        use_result: 7,
        unused_result: 5,
        ..MockOpsState::default()
    }));
    let mut rust_lockstep = Lockstep::new();
    rust_lockstep.set_callbacks(Some(Box::new(MockOps {
        state: Rc::clone(&rust_state),
    })));

    rust_lockstep.lock();
    let signal = rust_lockstep.signal(2);
    let wait = rust_lockstep.wait(4);
    rust_lockstep.add_cycles(1, 7);
    let used = rust_lockstep.use_cycles(2, 9);
    let unused = rust_lockstep.unused_cycles(3);
    rust_lockstep.unload(3);
    rust_lockstep.unlock();

    let rust_state = rust_state.borrow();
    let rust_outcome = OpsOutcome {
        locks: rust_state.locks,
        unlocks: rust_state.unlocks,
        signals: rust_state.signals,
        waits: rust_state.waits,
        adds: rust_state.adds,
        uses: rust_state.uses,
        unused_calls: rust_state.unused_calls,
        unloads: rust_state.unloads,
        last_mask: rust_state.last_mask,
        last_id: rust_state.last_id,
        last_cycles: rust_state.last_cycles,
        signal,
        wait,
        used,
        unused,
    };
    assert_eq!(c_outcome, rust_outcome);
}

#[derive(Debug, PartialEq, Eq)]
struct UserOutcome {
    sleeps: i32,
    wakes: i32,
    requested_calls: i32,
    requested_id: i32,
    changed_calls: i32,
    last_changed_id: i32,
}

#[derive(Default)]
struct MockUser {
    sleeps: i32,
    wakes: i32,
    requested_calls: i32,
    requested_id: i32,
    changed_calls: i32,
    last_changed_id: i32,
}

impl LockstepUser for MockUser {
    fn sleep(&mut self) {
        self.sleeps += 1;
    }

    fn wake(&mut self) {
        self.wakes += 1;
    }

    fn requested_id(&mut self) -> Option<i32> {
        self.requested_calls += 1;
        Some(self.requested_id)
    }

    fn player_id_changed(&mut self, id: i32) {
        self.changed_calls += 1;
        self.last_changed_id = id;
    }
}

#[test]
fn lockstep_user_callbacks_match_c() {
    let c = unsafe { oracle_user_new(1, 2) };
    assert!(!c.is_null());
    let c_outcome = unsafe {
        oracle_user_sleep(c);
        oracle_user_sleep(c);
        oracle_user_wake(c);
        let requested_id = oracle_user_requested_id(c);
        oracle_user_player_id_changed(c, 3);
        UserOutcome {
            sleeps: oracle_user_sleeps(c),
            wakes: oracle_user_wakes(c),
            requested_calls: oracle_user_requested_calls(c),
            requested_id,
            changed_calls: oracle_user_changed_calls(c),
            last_changed_id: oracle_user_last_changed_id(c),
        }
    };
    unsafe { oracle_user_free(c) };

    let mut rust = MockUser {
        requested_id: 2,
        ..MockUser::default()
    };
    rust.sleep();
    rust.sleep();
    rust.wake();
    let requested_id = rust.requested_id();
    rust.player_id_changed(3);
    let rust_outcome = UserOutcome {
        sleeps: rust.sleeps,
        wakes: rust.wakes,
        requested_calls: rust.requested_calls,
        requested_id: requested_id.unwrap(),
        changed_calls: rust.changed_calls,
        last_changed_id: rust.last_changed_id,
    };
    assert_eq!(c_outcome, rust_outcome);

    // A NULL requestedId callback is never invoked and callers fall back to a default; the
    // Rust default is `None`, and the optional callback is otherwise a no-op.
    let c = unsafe { oracle_user_new(0, 0) };
    let absent = unsafe {
        let requested = oracle_user_requested_id(c);
        let calls = oracle_user_requested_calls(c);
        oracle_user_free(c);
        (requested, calls)
    };
    assert_eq!(absent, (i32::MIN, 0));
    let mut minimal = MinimalUser;
    assert_eq!(minimal.requested_id(), None);
    minimal.player_id_changed(1);
}

struct MinimalUser;

impl LockstepUser for MinimalUser {
    fn sleep(&mut self) {}

    fn wake(&mut self) {}
}
