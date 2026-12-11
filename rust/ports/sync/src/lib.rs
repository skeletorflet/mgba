#![forbid(unsafe_code)]
//! Rust port of mGBA's core synchronisation primitives from `src/core/sync.c` and
//! `src/core/lockstep.c`.
//!
//! [`CoreSync`] mirrors `struct mCoreSync`: a video frame gate and an audio high-water gate,
//! each protected by its own [`Mutex`] and driven by [`Condvar`]s. The C operations are
//! preserved one for one ([`CoreSync::post_frame`], [`CoreSync::wait_frame_start`],
//! [`CoreSync::produce_audio`], ...), but the two operations that C implements as a lock
//! acquired in one call and released in a later one return an explicit guard instead of
//! relying on a mutex pointer:
//!
//! * [`CoreSync::wait_frame_start`] returns a [`FrameStart`] token that must be passed to
//!   [`CoreSync::wait_frame_end`], like the C pair that leaves `videoFrameMutex` locked in
//!   between. The token exposes whether a frame was ready.
//! * [`CoreSync::lock_audio`] returns an [`AudioLock`] that is moved into
//!   [`CoreSync::produce_audio`], [`CoreSync::consume_audio`] or
//!   [`CoreSync::unlock_audio`], like the C functions that unlock `audioBufferMutex`
//!   themselves.
//!
//! The C struct's fields stay visible through [`CoreSync::video_frame_pending`],
//! [`CoreSync::video_frame_wait`], [`CoreSync::audio_wait`],
//! [`CoreSync::audio_high_water`] and [`CoreSync::fps_target`], with matching setters.
//! Passing a null `mCoreSync*` in C maps to not calling the operation at all.
//!
//! [`AudioBuffer`] is the owned replacement for the `struct mAudioBuffer*` argument of
//! `mCoreSyncProduceAudio`. It keeps the C ring-buffer arithmetic (`mAudioBufferAvailable`
//! counts frames, writes force-drop the oldest frames) but owns its sample storage: there are
//! no pointers, and the buffer can be shared between the producer and the audio callback
//! because its ring state is behind a mutex.
//!
//! [`Lockstep`] mirrors `struct mLockstep` as public state plus an optional callback object
//! ([`LockstepCallbacks`]) that stands in for the C function pointers, with the object's own
//! state replacing `context`. [`LockstepUser`] is the `struct mLockstepUser` callback
//! contract; defaults model the C callbacks being `NULL`. `mLockstepThreadUser` itself is not
//! ported because its callbacks call into the core thread scheduler, a separate unit.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// `_defaultFPSTarget` from `sync.c`: the target used when the options leave it at zero.
pub const DEFAULT_FPS_TARGET: f32 = 60.0;

/// The `mCoreOptions` values `mCoreSyncLoadCoreOpts` reads.
///
/// The other `mCoreOptions` fields are not used by synchronisation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoreSyncOptions {
    /// `mCoreOptions::audioSync`.
    pub audio_sync: bool,
    /// `mCoreOptions::videoSync`.
    pub video_sync: bool,
    /// `mCoreOptions::fpsTarget`; zero selects [`DEFAULT_FPS_TARGET`].
    pub fps_target: f32,
}

/// The video half of `struct mCoreSync`.
#[derive(Debug)]
struct VideoState {
    pending: i32,
    wait: bool,
}

/// The audio half of `struct mCoreSync`.
#[derive(Debug)]
struct AudioState {
    wait: bool,
    high_water: usize,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // C mutexes have no poisoning concept; a panic elsewhere must not turn every later
    // synchronisation call into another panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Safe port of `struct mCoreSync`.
///
/// The struct is `Send + Sync`; cores and render/audio threads share it by reference.
pub struct CoreSync {
    video_frame_mutex: Mutex<VideoState>,
    video_frame_available_cond: Condvar,
    video_frame_required_cond: Condvar,

    audio_buffer_mutex: Mutex<AudioState>,
    audio_required_cond: Condvar,

    fps_target: std::sync::atomic::AtomicU32,
}

impl CoreSync {
    /// A zeroed sync object with initialised synchronisation primitives.
    ///
    /// This is the equivalent of calling `MutexInit`/`ConditionInit` on a zeroed
    /// `struct mCoreSync`, as `mCoreThreadStart` does before `mCoreSyncLoadCoreOpts`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            video_frame_mutex: Mutex::new(VideoState {
                pending: 0,
                wait: false,
            }),
            video_frame_available_cond: Condvar::new(),
            video_frame_required_cond: Condvar::new(),
            audio_buffer_mutex: Mutex::new(AudioState {
                wait: false,
                high_water: 0,
            }),
            audio_required_cond: Condvar::new(),
            fps_target: std::sync::atomic::AtomicU32::new(0f32.to_bits()),
        }
    }

    /// `mCoreSyncLoadCoreOpts`.
    pub fn load_core_opts(&mut self, opts: &CoreSyncOptions) {
        let video = self
            .video_frame_mutex
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        video.wait = opts.video_sync;

        let audio = self
            .audio_buffer_mutex
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        audio.wait = opts.audio_sync;
        audio.high_water = 512;

        self.fps_target.store(
            if opts.fps_target != 0.0 {
                opts.fps_target
            } else {
                DEFAULT_FPS_TARGET
            }
            .to_bits(),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// `videoFramePending`.
    #[must_use]
    pub fn video_frame_pending(&self) -> i32 {
        lock(&self.video_frame_mutex).pending
    }

    /// Overwrites `videoFramePending`.
    ///
    /// The C struct has a public field, so callers that need to seed or inspect the counter
    /// can do the same here without touching the mutex.
    pub fn set_video_frame_pending(&self, pending: i32) {
        lock(&self.video_frame_mutex).pending = pending;
    }

    /// `videoFrameWait`.
    #[must_use]
    pub fn video_frame_wait(&self) -> bool {
        lock(&self.video_frame_mutex).wait
    }

    /// `audioWait`.
    #[must_use]
    pub fn audio_wait(&self) -> bool {
        lock(&self.audio_buffer_mutex).wait
    }

    /// Overwrites `audioWait`.
    pub fn set_audio_wait(&self, wait: bool) {
        lock(&self.audio_buffer_mutex).wait = wait;
    }

    /// `audioHighWater`.
    #[must_use]
    pub fn audio_high_water(&self) -> usize {
        lock(&self.audio_buffer_mutex).high_water
    }

    /// Overwrites `audioHighWater`.
    pub fn set_audio_high_water(&self, high_water: usize) {
        lock(&self.audio_buffer_mutex).high_water = high_water;
    }

    /// `fpsTarget`.
    #[must_use]
    pub fn fps_target(&self) -> f32 {
        f32::from_bits(self.fps_target.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Overwrites `fpsTarget`.
    pub fn set_fps_target(&self, fps: f32) {
        self.fps_target
            .store(fps.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }

    /// `mCoreSyncPostFrame`.
    ///
    /// Publishes one pending frame. With video sync enabled this blocks until the consumer
    /// clears the pending frame and calls [`CoreSync::wait_frame_end`].
    pub fn post_frame(&self) {
        let mut video = lock(&self.video_frame_mutex);
        video.pending = video.pending.wrapping_add(1);
        loop {
            self.video_frame_available_cond.notify_all();
            if video.wait {
                video = self
                    .video_frame_required_cond
                    .wait(video)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            if !(video.wait && video.pending != 0) {
                break;
            }
        }
    }

    /// `mCoreSyncForceFrame`: wakes a consumer without publishing a frame.
    pub fn force_frame(&self) {
        let _video = lock(&self.video_frame_mutex);
        self.video_frame_available_cond.notify_all();
    }

    /// `mCoreSyncWaitFrameStart`.
    ///
    /// Acquires the video mutex and returns a token that releases it in
    /// [`CoreSync::wait_frame_end`], mirroring the C pair. The token's
    /// [`FrameStart::ready`] is the C return value: `false` means no frame was pending (or
    /// the 50 ms wait timed out), while the mutex still has to be released by the caller.
    pub fn wait_frame_start(&self) -> FrameStart<'_> {
        let mut video = lock(&self.video_frame_mutex);
        let ready;
        if !video.wait && video.pending == 0 {
            ready = false;
        } else if video.wait {
            self.video_frame_required_cond.notify_all();
            let (next, timeout) = self
                .video_frame_available_cond
                .wait_timeout(video, std::time::Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner);
            video = next;
            if timeout.timed_out() {
                ready = false;
            } else {
                video.pending = 0;
                ready = true;
            }
        } else {
            video.pending = 0;
            ready = true;
        }
        FrameStart { ready, video }
    }

    /// `mCoreSyncWaitFrameEnd`: wakes the producer and releases the video mutex.
    pub fn wait_frame_end(&self, frame: FrameStart<'_>) {
        self.video_frame_required_cond.notify_all();
        drop(frame);
    }

    /// `mCoreSyncSetVideoSync`.
    pub fn set_video_sync(&self, wait: bool) {
        let mut video = lock(&self.video_frame_mutex);
        if wait != video.wait {
            video.wait = wait;
            self.video_frame_available_cond.notify_all();
        }
    }

    /// `mCoreSyncLockAudio`: acquires the audio mutex for writing or consuming a buffer.
    pub fn lock_audio(&self) -> AudioLock<'_> {
        AudioLock {
            state: lock(&self.audio_buffer_mutex),
        }
    }

    /// `mCoreSyncUnlockAudio`: releases the audio mutex without waking anyone.
    pub fn unlock_audio(&self, audio: AudioLock<'_>) {
        drop(audio);
    }

    /// `mCoreSyncConsumeAudio`: wakes a producer waiting on the high-water mark, then releases
    /// the audio mutex.
    pub fn consume_audio(&self, audio: AudioLock<'_>) {
        self.audio_required_cond.notify_all();
        drop(audio);
    }

    /// `mCoreSyncProduceAudio`.
    ///
    /// The caller must hold the audio lock, which this operation releases when it returns
    /// (successfully or not). What counts as "produced" is identical to C: the buffer's
    /// capacity is the initial previous value, its available frame count is the new value,
    /// and every wakeup shifts the previous value forward. The result is whether the last
    /// value differs from the one before it, not whether the wait succeeded.
    pub fn produce_audio(&self, audio: AudioLock<'_>, buffer: &AudioBuffer) -> bool {
        let mut state = audio.state;
        let mut produced = buffer.capacity();
        let mut produced_new = buffer.available();

        while state.wait && state.high_water != 0 && produced_new >= state.high_water {
            state = self
                .audio_required_cond
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
            produced = produced_new;
            produced_new = buffer.available();
        }

        produced_new != produced
    }
}

impl Default for CoreSync {
    fn default() -> Self {
        Self::new()
    }
}

/// The video mutex held between [`CoreSync::wait_frame_start`] and
/// [`CoreSync::wait_frame_end`].
///
/// While this token is alive, calling another [`CoreSync`] operation that takes the video
/// mutex on the same thread deadlocks, just as locking `videoFrameMutex` twice would in C.
#[must_use = "the video mutex stays locked until the token is passed to wait_frame_end"]
pub struct FrameStart<'a> {
    ready: bool,
    video: MutexGuard<'a, VideoState>,
}

impl FrameStart<'_> {
    /// The C `mCoreSyncWaitFrameStart` return value.
    #[must_use]
    pub fn ready(&self) -> bool {
        self.ready
    }

    /// `videoFramePending` while the video mutex is held.
    #[must_use]
    pub fn pending(&self) -> i32 {
        self.video.pending
    }
}

/// The audio mutex held between [`CoreSync::lock_audio`] and one of
/// [`CoreSync::produce_audio`], [`CoreSync::consume_audio`] or [`CoreSync::unlock_audio`].
///
/// While this token is alive, calling another [`CoreSync`] operation that takes the audio
/// mutex on the same thread deadlocks, just as locking `audioBufferMutex` twice would in C.
#[must_use = "the audio mutex stays locked until the token is consumed"]
pub struct AudioLock<'a> {
    state: MutexGuard<'a, AudioState>,
}

impl AudioLock<'_> {
    /// `audioWait` while the audio mutex is held.
    #[must_use]
    pub fn wait_enabled(&self) -> bool {
        self.state.wait
    }

    /// Overwrites `audioWait` while the audio mutex is held.
    pub fn set_wait_enabled(&mut self, wait: bool) {
        self.state.wait = wait;
    }

    /// `audioHighWater` while the audio mutex is held.
    #[must_use]
    pub fn high_water(&self) -> usize {
        self.state.high_water
    }

    /// Overwrites `audioHighWater` while the audio mutex is held.
    pub fn set_high_water(&mut self, high_water: usize) {
        self.state.high_water = high_water;
    }
}

/// Ring state of an [`AudioBuffer`].
#[derive(Debug)]
struct AudioBufferInner {
    data: Vec<i16>,
    read: usize,
    size: usize,
}

/// Owned port of `struct mAudioBuffer`.
///
/// Frames are interleaved by channel in a fixed-capacity ring. All counts are frames, the
/// same unit as `mAudioBufferAvailable`/`mAudioBufferCapacity`. Like the C buffer, writes use
/// `mAudioBufferWrite`'s force semantics: the oldest frames (and any excess prefix of the
/// input) are dropped rather than rejecting the write.
pub struct AudioBuffer {
    capacity: usize,
    channels: usize,
    inner: Mutex<AudioBufferInner>,
}

impl AudioBuffer {
    /// `mAudioBufferInit`.
    ///
    /// # Panics
    ///
    /// Panics when `channels` is zero, which the C code would divide by.
    #[must_use]
    pub fn new(capacity: usize, channels: usize) -> Self {
        assert!(channels != 0, "audio buffer needs at least one channel");
        let samples = capacity
            .checked_mul(channels)
            .expect("audio buffer size overflow");
        Self {
            capacity,
            channels,
            inner: Mutex::new(AudioBufferInner {
                data: vec![0; samples],
                read: 0,
                size: 0,
            }),
        }
    }

    /// `mAudioBufferCapacity`, in frames.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// `mAudioBufferAvailable`, in frames.
    #[must_use]
    pub fn available(&self) -> usize {
        lock(&self.inner).size
    }

    /// Number of interleaved channels.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// `mAudioBufferFull`.
    #[must_use]
    pub fn full(&self) -> bool {
        self.available() == self.capacity
    }

    /// `mAudioBufferClear`.
    pub fn clear(&self) {
        let mut inner = lock(&self.inner);
        inner.read = 0;
        inner.size = 0;
    }

    /// `mAudioBufferWrite`, returning the number of frames written.
    ///
    /// `samples` is interleaved; a trailing partial frame is ignored.
    pub fn write(&self, samples: &[i16]) -> usize {
        let channels = self.channels;
        let capacity = self.capacity;
        let frames = samples.len() / channels;
        if frames == 0 || capacity == 0 {
            return 0;
        }

        // WriteForce trims the input to its last `capacity` frames.
        let skipped = frames.saturating_sub(capacity);
        let mut inner = lock(&self.inner);
        for frame in skipped..frames {
            if inner.size == capacity {
                inner.read = (inner.read + 1) % capacity;
                inner.size -= 1;
            }
            let write = (inner.read + inner.size) % capacity;
            let dst = write * channels;
            let src = frame * channels;
            inner.data[dst..dst + channels].copy_from_slice(&samples[src..src + channels]);
            inner.size += 1;
        }
        frames - skipped
    }

    /// `mAudioBufferRead`, returning the number of frames read.
    ///
    /// `samples` is overwritten with interleaved frames; a trailing partial frame in the
    /// destination is left alone.
    pub fn read(&self, samples: &mut [i16]) -> usize {
        let channels = self.channels;
        let mut inner = lock(&self.inner);
        let frames = (samples.len() / channels).min(inner.size);
        for frame in 0..frames {
            let read = inner.read;
            let src = read * channels;
            let dst = frame * channels;
            samples[dst..dst + channels].copy_from_slice(&inner.data[src..src + channels]);
            inner.read = (read + 1) % self.capacity;
            inner.size -= 1;
        }
        frames
    }
}

/// `enum mLockstepPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum LockstepPhase {
    /// `TRANSFER_IDLE`.
    Idle = 0,
    /// `TRANSFER_STARTING`.
    Starting = 1,
    /// `TRANSFER_STARTED`.
    Started = 2,
    /// `TRANSFER_FINISHING`.
    Finishing = 3,
    /// `TRANSFER_FINISHED`.
    Finished = 4,
}

impl LockstepPhase {
    /// The raw C enum value.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }

    /// Converts a raw C enum value, or `None` when it is outside the enum.
    #[must_use]
    pub const fn from_i32(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Idle),
            1 => Some(Self::Starting),
            2 => Some(Self::Started),
            3 => Some(Self::Finishing),
            4 => Some(Self::Finished),
            _ => None,
        }
    }
}

/// The callback pointers of `struct mLockstep`, grouped into one object.
///
/// The object itself is the C `context`: any state a callback needs lives in the
/// implementation. Defaults model a `NULL` C function pointer: `signal`/`wait` answer
/// `false`, the cycle queries answer `0`, and the rest do nothing.
#[allow(unused_variables)]
pub trait LockstepCallbacks {
    /// `lock`: called by [`Lockstep::lock`] when present.
    fn lock(&mut self) {}

    /// `unlock`: called by [`Lockstep::unlock`] when present.
    fn unlock(&mut self) {}

    /// `signal`: reports whether the players in `mask` were signalled.
    fn signal(&mut self, mask: u32) -> bool {
        false
    }

    /// `wait`: reports whether the players in `mask` were reached.
    fn wait(&mut self, mask: u32) -> bool {
        false
    }

    /// `addCycles`.
    fn add_cycles(&mut self, id: i32, cycles: i32) {}

    /// `useCycles`.
    fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
        0
    }

    /// `unusedCycles`.
    fn unused_cycles(&mut self, id: i32) -> i32 {
        0
    }

    /// `unload`.
    fn unload(&mut self, id: i32) {}
}

/// Safe port of `struct mLockstep`.
///
/// The C state fields are public, and `callbacks` replaces the `lock`/`unlock`/`signal`/...
/// function-pointer block plus `context`.
pub struct Lockstep {
    /// `attached`.
    pub attached: i32,
    /// `transferActive`.
    pub transfer_active: LockstepPhase,
    /// `transferCycles`.
    pub transfer_cycles: i32,
    /// `transferId`, which the C struct only carries in debug builds.
    pub transfer_id: i32,
    /// The callback object, or `None` for all-NULL function pointers.
    pub callbacks: Option<Box<dyn LockstepCallbacks>>,
}

impl Lockstep {
    /// `mLockstepInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            attached: 0,
            transfer_active: LockstepPhase::Idle,
            transfer_cycles: 0,
            transfer_id: 0,
            callbacks: None,
        }
    }

    /// `mLockstepDeinit`: the C function has no work to do.
    pub fn deinit(&mut self) {}

    /// Installs (or clears) the callback object.
    pub fn set_callbacks(&mut self, callbacks: Option<Box<dyn LockstepCallbacks>>) {
        self.callbacks = callbacks;
    }

    /// `mLockstepLock`: calls the `lock` callback when one is installed.
    pub fn lock(&mut self) {
        if let Some(callbacks) = &mut self.callbacks {
            callbacks.lock();
        }
    }

    /// `mLockstepUnlock`: calls the `unlock` callback when one is installed.
    pub fn unlock(&mut self) {
        if let Some(callbacks) = &mut self.callbacks {
            callbacks.unlock();
        }
    }

    /// `lockstep->signal`.
    pub fn signal(&mut self, mask: u32) -> bool {
        match &mut self.callbacks {
            Some(callbacks) => callbacks.signal(mask),
            None => false,
        }
    }

    /// `lockstep->wait`.
    pub fn wait(&mut self, mask: u32) -> bool {
        match &mut self.callbacks {
            Some(callbacks) => callbacks.wait(mask),
            None => false,
        }
    }

    /// `lockstep->addCycles`.
    pub fn add_cycles(&mut self, id: i32, cycles: i32) {
        if let Some(callbacks) = &mut self.callbacks {
            callbacks.add_cycles(id, cycles);
        }
    }

    /// `lockstep->useCycles`.
    pub fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
        match &mut self.callbacks {
            Some(callbacks) => callbacks.use_cycles(id, cycles),
            None => 0,
        }
    }

    /// `lockstep->unusedCycles`.
    pub fn unused_cycles(&mut self, id: i32) -> i32 {
        match &mut self.callbacks {
            Some(callbacks) => callbacks.unused_cycles(id),
            None => 0,
        }
    }

    /// `lockstep->unload`.
    pub fn unload(&mut self, id: i32) {
        if let Some(callbacks) = &mut self.callbacks {
            callbacks.unload(id);
        }
    }
}

impl Default for Lockstep {
    fn default() -> Self {
        Self::new()
    }
}

/// The callbacks of `struct mLockstepUser`.
///
/// `requested_id` returning `None` and the default `player_id_changed` model the C callbacks
/// being `NULL`. The C call sites invoke `sleep`/`wake` unconditionally, so implementations
/// must provide them.
pub trait LockstepUser {
    /// `sleep`.
    fn sleep(&mut self);

    /// `wake`.
    fn wake(&mut self);

    /// `requestedId`; `None` is a `NULL` callback.
    fn requested_id(&mut self) -> Option<i32> {
        None
    }

    /// `playerIdChanged`.
    fn player_id_changed(&mut self, id: i32) {
        let _ = id;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct Recorder {
        events: Rc<RefCell<Vec<&'static str>>>,
    }

    impl LockstepCallbacks for Recorder {
        fn lock(&mut self) {
            self.events.borrow_mut().push("lock");
        }

        fn unlock(&mut self) {
            self.events.borrow_mut().push("unlock");
        }

        fn signal(&mut self, mask: u32) -> bool {
            self.events.borrow_mut().push("signal");
            mask == 0x2
        }

        fn wait(&mut self, mask: u32) -> bool {
            self.events.borrow_mut().push("wait");
            mask == 0x4
        }

        fn add_cycles(&mut self, id: i32, cycles: i32) {
            assert_eq!((id, cycles), (1, 7));
            self.events.borrow_mut().push("add");
        }

        fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
            assert_eq!((id, cycles), (2, 9));
            self.events.borrow_mut().push("use");
            7
        }

        fn unused_cycles(&mut self, id: i32) -> i32 {
            assert_eq!(id, 3);
            self.events.borrow_mut().push("unused");
            5
        }

        fn unload(&mut self, id: i32) {
            assert_eq!(id, 3);
            self.events.borrow_mut().push("unload");
        }
    }

    #[test]
    fn lockstep_state_defaults_match_init() {
        let lockstep = Lockstep::new();
        assert_eq!(lockstep.attached, 0);
        assert_eq!(lockstep.transfer_active, LockstepPhase::Idle);
        assert_eq!(lockstep.transfer_cycles, 0);
        assert_eq!(lockstep.transfer_id, 0);
        assert!(lockstep.callbacks.is_none());
    }

    #[test]
    fn lockstep_dispatches_every_callback() {
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut lockstep = Lockstep::new();
        lockstep.callbacks = Some(Box::new(Recorder {
            events: Rc::clone(&events),
        }));

        lockstep.lock();
        assert!(!lockstep.signal(0x1));
        assert!(lockstep.signal(0x2));
        assert!(!lockstep.wait(0x3));
        assert!(lockstep.wait(0x4));
        lockstep.add_cycles(1, 7);
        assert_eq!(lockstep.use_cycles(2, 9), 7);
        assert_eq!(lockstep.unused_cycles(3), 5);
        lockstep.unload(3);
        lockstep.unlock();

        assert_eq!(
            *events.borrow(),
            [
                "lock", "signal", "signal", "wait", "wait", "add", "use", "unused", "unload",
                "unlock"
            ]
        );
    }

    #[test]
    fn lockstep_without_callbacks_uses_null_defaults() {
        let mut lockstep = Lockstep::new();
        lockstep.lock();
        lockstep.unlock();
        assert!(!lockstep.signal(0xF));
        assert!(!lockstep.wait(0xF));
        lockstep.add_cycles(0, 1);
        assert_eq!(lockstep.use_cycles(0, 1), 0);
        assert_eq!(lockstep.unused_cycles(0), 0);
        lockstep.unload(0);

        lockstep.set_callbacks(None);
        assert!(!lockstep.signal(0));
    }

    #[test]
    fn lockstep_phases_round_trip_through_the_c_values() {
        for (phase, value) in [
            (LockstepPhase::Idle, 0),
            (LockstepPhase::Starting, 1),
            (LockstepPhase::Started, 2),
            (LockstepPhase::Finishing, 3),
            (LockstepPhase::Finished, 4),
        ] {
            assert_eq!(phase.as_i32(), value);
            assert_eq!(LockstepPhase::from_i32(value), Some(phase));
        }
        assert_eq!(LockstepPhase::from_i32(5), None);
    }

    #[derive(Default)]
    struct User {
        sleeps: u32,
        wakes: u32,
        requested: Option<i32>,
        changed: Vec<i32>,
    }

    impl LockstepUser for User {
        fn sleep(&mut self) {
            self.sleeps += 1;
        }

        fn wake(&mut self) {
            self.wakes += 1;
        }

        fn requested_id(&mut self) -> Option<i32> {
            self.requested
        }

        fn player_id_changed(&mut self, id: i32) {
            self.changed.push(id);
        }
    }

    #[test]
    fn user_callbacks_run() {
        let mut user = User {
            requested: Some(2),
            ..User::default()
        };
        user.sleep();
        user.sleep();
        assert_eq!(user.sleeps, 2);
        user.wake();
        assert_eq!(user.wakes, 1);
        assert_eq!(user.requested_id(), Some(2));
        user.player_id_changed(3);
        assert_eq!(user.changed, [3]);
    }

    #[test]
    fn user_defaults_model_null_optional_callbacks() {
        struct Minimal {
            slept: bool,
        }

        impl LockstepUser for Minimal {
            fn sleep(&mut self) {
                self.slept = true;
            }

            fn wake(&mut self) {}
        }

        let mut user = Minimal { slept: false };
        assert_eq!(user.requested_id(), None);
        user.player_id_changed(1);
        user.sleep();
        assert!(user.slept);
    }

    #[test]
    fn audio_buffer_ring_matches_frame_counts() {
        let buffer = AudioBuffer::new(4, 2);
        assert_eq!(buffer.capacity(), 4);
        assert_eq!(buffer.available(), 0);
        assert!(!buffer.full());

        let samples: Vec<i16> = (0..12).collect();
        assert_eq!(buffer.write(&samples), 4);
        assert_eq!(buffer.available(), 4);
        assert!(buffer.full());

        let mut out = [0i16; 4];
        assert_eq!(buffer.read(&mut out), 2);
        assert_eq!(out, [4, 5, 6, 7]);
        assert_eq!(buffer.available(), 2);

        // A forced write larger than the ring keeps its last `capacity` frames.
        assert_eq!(buffer.write(&samples), 4);
        assert_eq!(buffer.available(), 4);
        let mut out = [0i16; 8];
        assert_eq!(buffer.read(&mut out), 4);
        assert_eq!(out, [4, 5, 6, 7, 8, 9, 10, 11]);
        assert_eq!(buffer.available(), 0);
    }
}
