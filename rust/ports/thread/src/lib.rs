#![forbid(unsafe_code)]
//! Rust port of mGBA's core thread scheduler from `src/core/thread.c`.
//!
//! [`CoreThread`] owns the scheduler state machine: start, pause, resume, reset, interrupt,
//! crash, end and join, with the same state values, request bits and callback ordering as the
//! C original. Every state access is protected by a [`Mutex`] and the two condition variables
//! from the C struct; the worker runs on a [`std::thread`].
//!
//! The C function pointers and `context` pointers are replaced by traits:
//!
//! * [`Core`] is the emulated machine. The thread calls [`Core::reset`] at start and on a
//!   reset request, and [`Core::run_loop`] for as long as the state is `Running`. The
//!   per-frame notifications that C delivered through `struct mCoreCallbacks` are passed to
//!   [`Core::run_loop`] as a [`CoreEvents`] object.
//! * [`CoreEvents`] is the reverse seam: the core reports frame starts/ends, crashes, sleep
//!   and shutdown, and can request a core-initiated wait. The thread's implementation of this
//!   trait is what runs the rewind buffer and the user callbacks.
//! * [`Hooks`] replaces `startCallback`, `resetCallback`, `cleanCallback`, `frameCallback`,
//!   `sleepCallback`, `pauseCallback` and `unpauseCallback`, plus `userData` (the hook object
//!   owns its own state).
//! * [`Logger`] replaces `struct mThreadLogger`. Logging at [`LogLevel::Fatal`] marks the
//!   thread as crashed before the message is delegated, exactly like `_mCoreLog`.
//!
//! `mCoreThreadRunFunction` becomes [`CoreThread::run_function`]; the C function pointer takes
//! the thread context, so the Rust closure receives a [`CoreThread`] handle.
//!
//! Synchronisation and the rewind buffer are the already-ported `sync` and `rewind` crates:
//! `mCoreSyncLoadCoreOpts`/`mCoreSyncLockAudio`/`mCoreSyncProduceAudio` map to [`CoreSync`],
//! and `struct mCoreRewindContext` maps to [`Rewind`]. `mCoreThreadGet` becomes
//! [`CoreThread::current`], using a thread-local `Weak` rather than a raw TLS slot.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};

pub use rewind::CoreState;
use rewind::Rewind;
use sync::{AudioBuffer, CoreSync, CoreSyncOptions};

/// `mTHREAD_REQ_PAUSE`: user-set pause.
const REQ_PAUSE: u32 = 1;
/// `mTHREAD_REQ_WAIT`: core-set pause.
const REQ_WAIT: u32 = 2;
/// `mTHREAD_REQ_RESET`.
const REQ_RESET: u32 = 4;
/// `mTHREAD_REQ_RUN_ON`.
const REQ_RUN_ON: u32 = 8;
/// `mTHREAD_REQ_CRASHED`.
const REQ_CRASHED: u32 = 16;
/// `mTHREAD_REQ_REWIND_EMPTY`.
const REQ_REWIND_EMPTY: u32 = 32;

/// The bits `_mCoreThreadRun` preserves when it consumes a batch of requests.
const RETAINED_REQUESTS: u32 = REQ_PAUSE | REQ_WAIT | REQ_CRASHED | REQ_REWIND_EMPTY;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // The C primitives have no poisoning concept: a panic in a hook must not turn every later
    // scheduler operation into another panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `enum mCoreThreadState`.
///
/// The discriminants and their ordering are part of the C state machine: the run loop compares
/// states against `mTHREAD_EXITING`, `mTHREAD_MIN_WAITING` and `mTHREAD_MAX_WAITING`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i32)]
pub enum State {
    /// `mTHREAD_INITIALIZED`.
    Initialized = -1,
    /// `mTHREAD_RUNNING`.
    Running = 0,
    /// `mTHREAD_REQUEST`.
    Request = 1,
    /// `mTHREAD_INTERRUPTED`.
    Interrupted = 2,
    /// `mTHREAD_PAUSED`.
    Paused = 3,
    /// `mTHREAD_CRASHED`.
    Crashed = 4,
    /// `mTHREAD_INTERRUPTING`.
    Interrupting = 5,
    /// `mTHREAD_EXITING`.
    Exiting = 6,
    /// `mTHREAD_SHUTDOWN`.
    Shutdown = 7,
}

impl State {
    /// The C enum value.
    #[must_use]
    pub const fn as_i32(self) -> i32 {
        self as i32
    }
}

impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Initialized => "initialized",
            Self::Running => "running",
            Self::Request => "request",
            Self::Interrupted => "interrupted",
            Self::Paused => "paused",
            Self::Crashed => "crashed",
            Self::Interrupting => "interrupting",
            Self::Exiting => "exiting",
            Self::Shutdown => "shutdown",
        })
    }
}

/// `enum mLogLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// `mLOG_FATAL`.
    Fatal,
    /// `mLOG_ERROR`.
    Error,
    /// `mLOG_WARN`.
    Warn,
    /// `mLOG_INFO`.
    Info,
    /// `mLOG_DEBUG`.
    Debug,
    /// `mLOG_STUB`.
    Stub,
    /// `mLOG_GAME_ERROR`.
    GameError,
}

impl LogLevel {
    /// The C bit value.
    #[must_use]
    pub const fn bits(self) -> u8 {
        match self {
            Self::Fatal => 0x01,
            Self::Error => 0x02,
            Self::Warn => 0x04,
            Self::Info => 0x08,
            Self::Debug => 0x10,
            Self::Stub => 0x20,
            Self::GameError => 0x40,
        }
    }
}

/// The logging destination behind `struct mThreadLogger`.
///
/// C passes a `printf` format and a `va_list`; the port passes the already-formatted message.
/// A fatal message is reported here only after the thread has marked itself crashed.
pub trait Logger: Send + Sync {
    /// Forwards `struct mLogger::log`.
    fn log(&self, category: i32, level: LogLevel, message: &str);
}

/// A logger that writes each entry to stdout, like the C fallback path.
#[derive(Clone, Copy, Debug, Default)]
pub struct StdoutLogger;

impl Logger for StdoutLogger {
    fn log(&self, category: i32, _level: LogLevel, message: &str) {
        println!("category-{category}: {message}");
    }
}

/// The `mCoreOptions` fields `thread.c` reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoreOptions {
    /// `mCoreOptions::audioSync`.
    pub audio_sync: bool,
    /// `mCoreOptions::videoSync`.
    pub video_sync: bool,
    /// `mCoreOptions::fpsTarget`; zero selects `sync::DEFAULT_FPS_TARGET`.
    pub fps_target: f32,
    /// `mCoreOptions::rewindEnable`.
    pub rewind_enable: bool,
    /// `mCoreOptions::rewindBufferCapacity`.
    pub rewind_buffer_capacity: usize,
    /// `mCoreOptions::rewindBufferInterval`.
    pub rewind_buffer_interval: i32,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self {
            audio_sync: false,
            video_sync: false,
            fps_target: 0.0,
            rewind_enable: false,
            rewind_buffer_capacity: 0,
            rewind_buffer_interval: 0,
        }
    }
}

impl From<CoreOptions> for CoreSyncOptions {
    fn from(opts: CoreOptions) -> Self {
        Self {
            audio_sync: opts.audio_sync,
            video_sync: opts.video_sync,
            fps_target: opts.fps_target,
        }
    }
}

/// The emulated machine behind `struct mCore`.
///
/// `run_loop` stands in for `core->runLoop`: the scheduler calls it repeatedly while the thread
/// state is `Running`. A core should run up to the next callback boundary and report what
/// happened through the [`CoreEvents`] argument.
pub trait Core: CoreState + Send {
    /// The options the scheduler reads: sync gates, frame target and rewind parameters.
    fn opts(&self) -> CoreOptions;

    /// `core->reset`.
    fn reset(&mut self);

    /// `core->runLoop`, with the per-frame callback set instead of an `addCoreCallbacks` list.
    fn run_loop(&mut self, events: &mut dyn CoreEvents);

    /// `core->setSync`.
    fn set_sync(&mut self, _sync: Arc<CoreSync>) {}

    /// Installs the logger the thread uses for core messages.
    ///
    /// C reached the thread logger through a thread-local `mLogSetThreadLogger`; this seam
    /// gives the core the same logger explicitly. Defaults to ignoring logs.
    fn set_logger(&mut self, _logger: Arc<dyn Logger>) {}

    /// `core->getAudioBuffer`, used by the wait loop to produce audio on demand.
    fn audio_buffer(&mut self) -> Option<&mut AudioBuffer> {
        None
    }
}

/// The callbacks a core delivers while it runs, matching `struct mCoreCallbacks`.
///
/// `wait` is not a callback in C: it is the core calling `mCoreThreadWaitFromThread` on itself.
/// It lives here because the run loop is the only place a core can make that request in the
/// Rust seam.
pub trait CoreEvents {
    /// `videoFrameStarted`; `state` is the core's snapshot interface for rewind.
    fn video_frame_started(&mut self, state: &mut dyn CoreState);
    /// `videoFrameEnded`.
    fn video_frame_ended(&mut self);
    /// `coreCrashed`.
    fn crashed(&mut self);
    /// `sleep`.
    fn sleep(&mut self);
    /// `shutdown`.
    fn shutdown(&mut self);
    /// `mCoreThreadWaitFromThread`.
    fn wait(&mut self) {}
}

/// The user callbacks from `struct mCoreThread`, with their own state replacing `userData`.
pub trait Hooks: Send {
    /// `startCallback`, run before the first core reset.
    fn start(&mut self) {}
    /// `resetCallback`, run after the initial reset and after every reset request.
    fn reset(&mut self) {}
    /// `cleanCallback`, run as the worker leaves the state machine.
    fn clean(&mut self) {}
    /// `frameCallback`, run from the core's `videoFrameEnded`.
    fn frame(&mut self) {}
    /// `sleepCallback`, run from the core's `sleep`.
    fn sleep(&mut self) {}
    /// `pauseCallback`, run after the thread enters a user pause.
    fn pause(&mut self) {}
    /// `unpauseCallback`, run after the user pause is cleared.
    fn unpause(&mut self) {}
}

/// A [`Hooks`] implementation with every callback empty, modelling the C null pointers.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopHooks;

impl Hooks for NoopHooks {}

/// The closure form of `mCoreThreadRunFunction`.
pub type RunFunction = Box<dyn FnMut(&CoreThread) + Send>;

/// `struct mCoreThreadInternal` plus the handle and lifecycle atomics.
struct Inner {
    core: Mutex<Box<dyn Core>>,
    logger: Arc<dyn Logger>,
    hooks: Mutex<Box<dyn Hooks>>,
    state: Mutex<Internal>,
    state_on_thread: Condvar,
    state_off_thread: Condvar,
    sync: Mutex<Arc<CoreSync>>,
    rewind: Mutex<Rewind>,
    run: Mutex<Option<RunFunction>>,
    handle: Mutex<Option<JoinHandle<()>>>,
    started: AtomicBool,
    exit_code: AtomicI32,
}

struct Internal {
    state: State,
    rewinding: bool,
    requested: u32,
    interrupt_depth: i32,
}

thread_local! {
    static CURRENT: RefCell<Option<Weak<Inner>>> = const { RefCell::new(None) };
}

/// Port of `struct mCoreThread`.
///
/// The handle is cloneable; the clones share the scheduler and worker, like copies of the C
/// `struct mCoreThread*`. Most operations take `&self` because all mutable state is behind the
/// internal mutexes.
#[derive(Clone)]
pub struct CoreThread {
    inner: Arc<Inner>,
}

impl CoreThread {
    /// Creates a thread for `core`, logging through `logger`.
    ///
    /// The C struct is allocated by the caller and must be zeroed; this constructor performs
    /// the zeroing and installs the default (empty) hooks. Call [`CoreThread::start`] to spawn
    /// the worker.
    #[must_use]
    pub fn new(core: Box<dyn Core>, logger: Arc<dyn Logger>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core: Mutex::new(core),
                logger,
                hooks: Mutex::new(Box::new(NoopHooks)),
                state: Mutex::new(Internal {
                    state: State::Initialized,
                    rewinding: false,
                    requested: 0,
                    interrupt_depth: 0,
                }),
                state_on_thread: Condvar::new(),
                state_off_thread: Condvar::new(),
                sync: Mutex::new(Arc::new(CoreSync::new())),
                rewind: Mutex::new(Rewind::new(0)),
                run: Mutex::new(None),
                handle: Mutex::new(None),
                started: AtomicBool::new(false),
                exit_code: AtomicI32::new(0),
            }),
        }
    }

    /// Replaces the user callback object.
    pub fn set_hooks(&self, hooks: Box<dyn Hooks>) {
        *lock(&self.inner.hooks) = hooks;
    }

    /// `mCoreThreadStart`.
    ///
    /// Returns `false` if the thread is already running or the platform thread cannot be
    /// created. On success it waits until the worker has reached `Running`, like the C
    /// function waiting on `stateOffThreadCond`.
    pub fn start(&self) -> bool {
        if self.inner.started.swap(true, Ordering::AcqRel) {
            return false;
        }

        {
            let mut internal = lock(&self.inner.state);
            *internal = Internal {
                state: State::Initialized,
                rewinding: false,
                requested: 0,
                interrupt_depth: 0,
            };
        }

        let options = lock(&self.inner.core).opts();
        let mut sync = CoreSync::new();
        sync.load_core_opts(&CoreSyncOptions::from(options));
        *lock(&self.inner.sync) = Arc::new(sync);
        *lock(&self.inner.rewind) = Rewind::new(0);
        self.inner.exit_code.store(0, Ordering::Release);

        let worker_inner = Arc::clone(&self.inner);
        let worker_handle = self.clone();

        let mut internal = lock(&self.inner.state);
        let spawned = thread::Builder::new()
            .name("CPU Thread".to_owned())
            .spawn(move || run_worker(worker_inner, worker_handle));
        match spawned {
            Ok(handle) => *lock(&self.inner.handle) = Some(handle),
            Err(_) => {
                internal.state = State::Shutdown;
                self.inner.started.store(false, Ordering::Release);
                self.inner.exit_code.store(1, Ordering::Release);
                return false;
            }
        }

        while internal.state < State::Running {
            internal = self
                .inner
                .state_off_thread
                .wait(internal)
                .unwrap_or_else(PoisonError::into_inner);
        }
        true
    }

    /// The current state. Only meaningful while the thread is running.
    #[must_use]
    pub fn state(&self) -> State {
        lock(&self.inner.state).state
    }

    /// `mCoreThreadHasStarted`: the state has advanced past `Initialized`.
    #[must_use]
    pub fn has_started(&self) -> bool {
        self.inner.started.load(Ordering::Acquire) && self.state() > State::Initialized
    }

    /// `mCoreThreadHasExited`: the state is past `Exiting`.
    #[must_use]
    pub fn has_exited(&self) -> bool {
        self.inner.started.load(Ordering::Acquire) && self.state() > State::Exiting
    }

    /// `mCoreThreadHasCrashed`.
    #[must_use]
    pub fn has_crashed(&self) -> bool {
        self.inner.started.load(Ordering::Acquire)
            && lock(&self.inner.state).requested & REQ_CRASHED != 0
    }

    /// `mCoreThreadIsActive`.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.is_active_locked(&lock(&self.inner.state))
    }

    fn is_active_locked(&self, internal: &Internal) -> bool {
        internal.state >= State::Running
            && internal.state < State::Exiting
            && internal.requested & REQ_CRASHED == 0
    }

    /// `mCoreThreadEnd`.
    pub fn end(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let sync;
        {
            let mut internal = lock(&self.inner.state);
            if internal.state == State::Shutdown {
                return;
            }
            internal = self.wait_on_interrupt(internal);
            internal.state = State::Exiting;
            self.inner.state_on_thread.notify_all();
            sync = self.sync();
        }

        // C clears both sync gates here so a core parked in a producer wait can finish.
        sync.set_audio_wait(false);
        let audio = sync.lock_audio();
        sync.consume_audio(audio);
        sync.set_video_sync(false);
        sync.force_frame();
        let frame = sync.wait_frame_start();
        sync.wait_frame_end(frame);
    }

    /// `mCoreThreadReset`.
    pub fn reset(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        internal = self.wait_on_interrupt(internal);
        cancel_request(self, &mut internal, REQ_CRASHED);
        send_request(&mut internal, REQ_RESET);
        let _internal = self.wait_on_request(internal, REQ_RESET);
    }

    /// `mCoreThreadJoin`: waits for the worker and releases its native resources.
    ///
    /// After joining, the thread reports `has_started`/`has_exited` as false and can be started
    /// again, matching the C function freeing `impl` and clearing the pointer.
    pub fn join(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let handle = lock(&self.inner.handle).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
        self.inner.started.store(false, Ordering::Release);
    }

    /// The worker's `THREAD_EXIT` code: zero on a normal shutdown, one if it panicked.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.inner.exit_code.load(Ordering::Acquire)
    }

    /// `mCoreThreadInterrupt`.
    pub fn interrupt(&self) {
        let mut internal = lock(&self.inner.state);
        internal.interrupt_depth += 1;
        if internal.interrupt_depth > 1 || !self.is_active_locked(&internal) {
            return;
        }
        internal.state = State::Interrupting;
        let _internal = self.wait_until_not_state(internal, State::Interrupting);
    }

    /// `mCoreThreadInterruptFromThread`.
    pub fn interrupt_from_thread(&self) {
        let mut internal = lock(&self.inner.state);
        internal.interrupt_depth += 1;
        if internal.interrupt_depth > 1 || !self.is_active_locked(&internal) {
            if internal.state == State::Interrupting {
                internal.state = State::Interrupted;
                self.inner.state_on_thread.notify_all();
                self.inner.state_off_thread.notify_all();
            }
            return;
        }
        internal.state = State::Interrupting;
    }

    /// `mCoreThreadContinue`.
    pub fn continue_thread(&self) {
        let mut internal = lock(&self.inner.state);
        internal.interrupt_depth -= 1;
        if internal.interrupt_depth < 1 && self.is_active_locked(&internal) {
            if internal.requested != 0 {
                internal.state = State::Request;
            } else {
                internal.state = State::Running;
            }
            self.inner.state_on_thread.notify_all();
        }
    }

    /// `mCoreThreadRunFunction`.
    pub fn run_function(&self, run: Option<RunFunction>) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        internal = self.wait_on_interrupt(internal);
        *lock(&self.inner.run) = run;
        send_request(&mut internal, REQ_RUN_ON);
        let _internal = self.wait_on_request(internal, REQ_RUN_ON);
    }

    /// `mCoreThreadPause`.
    pub fn pause(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        internal = self.wait_on_interrupt(internal);
        send_request(&mut internal, REQ_PAUSE);
        let _internal = self.wait_until_not_state(internal, State::Request);
    }

    /// `mCoreThreadUnpause`.
    pub fn unpause(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        cancel_request(self, &mut internal, REQ_PAUSE);
        let _internal = self.wait_until_not_state(internal, State::Request);
    }

    /// `mCoreThreadIsPaused`.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        lock(&self.inner.state).requested & REQ_PAUSE != 0
    }

    /// `mCoreThreadTogglePause`.
    pub fn toggle_pause(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        internal = self.wait_on_interrupt(internal);
        if internal.requested & REQ_PAUSE != 0 {
            cancel_request(self, &mut internal, REQ_PAUSE);
        } else {
            send_request(&mut internal, REQ_PAUSE);
        }
        let _internal = self.wait_until_not_state(internal, State::Request);
    }

    /// `mCoreThreadPauseFromThread`.
    pub fn pause_from_thread(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        send_request(&mut internal, REQ_PAUSE);
    }

    /// `mCoreThreadWaitFromThread`.
    pub fn wait_from_thread(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        send_request(&mut internal, REQ_WAIT);
    }

    /// `mCoreThreadStopWaiting`.
    pub fn stop_waiting(&self) {
        if !self.inner.started.load(Ordering::Acquire) {
            return;
        }
        let mut internal = lock(&self.inner.state);
        cancel_request(self, &mut internal, REQ_WAIT);
    }

    /// `mCoreThreadMarkCrashed`.
    pub fn mark_crashed(&self) {
        let mut internal = lock(&self.inner.state);
        internal.requested |= REQ_CRASHED;
        change_state(self, &mut internal, State::Crashed);
    }

    /// `mCoreThreadClearCrashed`.
    pub fn clear_crashed(&self) {
        let mut internal = lock(&self.inner.state);
        cancel_request(self, &mut internal, REQ_CRASHED);
    }

    /// `mCoreThreadSetRewinding`.
    pub fn set_rewinding(&self, rewinding: bool) {
        let mut internal = lock(&self.inner.state);
        internal.rewinding = rewinding;
        if rewinding && internal.state == State::Crashed {
            internal.state = State::Request;
            self.inner.state_on_thread.notify_all();
        }
        if !rewinding {
            cancel_request(self, &mut internal, REQ_REWIND_EMPTY);
        }
    }

    /// `mCoreThreadRewindParamsChanged`.
    pub fn rewind_params_changed(&self) {
        let options = lock(&self.inner.core).opts();
        self.apply_rewind_options(options);
    }

    fn apply_rewind_options(&self, options: CoreOptions) {
        let mut rewind = lock(&self.inner.rewind);
        if options.rewind_enable && options.rewind_buffer_capacity > 0 {
            *rewind = Rewind::new(options.rewind_buffer_capacity);
        } else {
            *rewind = Rewind::new(0);
        }
    }

    /// Logs a message through the thread logger, marking the thread crashed on `Fatal`.
    pub fn log(&self, category: i32, level: LogLevel, message: &str) {
        self.inner.log(category, level, message);
    }

    /// `mCoreThreadGet`: the thread whose worker is the current thread.
    #[must_use]
    pub fn current() -> Option<Self> {
        CURRENT.with(|current| {
            current
                .borrow()
                .as_ref()
                .and_then(Weak::upgrade)
                .map(|inner| Self { inner })
        })
    }

    fn sync(&self) -> Arc<CoreSync> {
        Arc::clone(&lock(&self.inner.sync))
    }

    fn wait_on_interrupt<'a>(
        &'a self,
        mut internal: MutexGuard<'a, Internal>,
    ) -> MutexGuard<'a, Internal> {
        while internal.state == State::Interrupted || internal.state == State::Interrupting {
            internal = self
                .inner
                .state_on_thread
                .wait(internal)
                .unwrap_or_else(PoisonError::into_inner);
        }
        internal
    }

    fn wait_until_not_state<'a>(
        &'a self,
        mut internal: MutexGuard<'a, Internal>,
        state: State,
    ) -> MutexGuard<'a, Internal> {
        let sync = self.sync();
        let video_wait = sync.video_frame_wait();
        sync.set_video_sync(false);
        let audio_wait = sync.audio_wait();
        sync.set_audio_wait(false);

        while internal.state == state {
            internal = self.wait_locked(internal);
        }

        sync.set_audio_wait(audio_wait);
        sync.set_video_sync(video_wait);
        internal
    }

    fn wait_on_request<'a>(
        &'a self,
        mut internal: MutexGuard<'a, Internal>,
        request: u32,
    ) -> MutexGuard<'a, Internal> {
        let sync = self.sync();
        let video_wait = sync.video_frame_wait();
        sync.set_video_sync(false);
        let audio_wait = sync.audio_wait();
        sync.set_audio_wait(false);

        while internal.requested & request != 0 {
            poke_request(&mut internal);
            internal = self.wait_locked(internal);
        }

        sync.set_audio_wait(audio_wait);
        sync.set_video_sync(video_wait);
        internal
    }

    /// `_wait`: release the state lock, give a parked producer/consumer a chance to run, then
    /// reacquire the lock and wake the other waiters.
    fn wait_locked<'a>(&'a self, internal: MutexGuard<'a, Internal>) -> MutexGuard<'a, Internal> {
        drop(internal);
        let sync = self.sync();
        // The C original tries each sync mutex and wakes its required condition when it can
        // take it. The ported sync API has no try-lock and no direct required-condition wake,
        // so `wait_frame_start`/`wait_frame_end` are used for the video half: taking the gate
        // and ending it wakes a producer parked in `post_frame`. `videoFrameWait` was cleared
        // by the prologue, so the gate is not waited on; the pending-frame count is preserved
        // exactly for callers that consume it later. The audio half wakes its required
        // condition through `consume_audio`.
        sync.force_frame();
        let audio = sync.lock_audio();
        sync.consume_audio(audio);
        let pending = sync.video_frame_pending();
        let frame = sync.wait_frame_start();
        sync.wait_frame_end(frame);
        if pending != 0 {
            sync.set_video_frame_pending(pending);
        }
        let internal = lock(&self.inner.state);
        self.inner.state_on_thread.notify_all();
        internal
    }
}

impl Inner {
    fn sync(&self) -> Arc<CoreSync> {
        Arc::clone(&lock(&self.sync))
    }

    fn log(&self, category: i32, level: LogLevel, message: &str) {
        if level == LogLevel::Fatal {
            let mut internal = lock(&self.state);
            internal.requested |= REQ_CRASHED;
            change_state_inner(self, &mut internal, State::Crashed);
        }
        self.logger.log(category, level, message);
    }

    fn call_start(&self) {
        lock(&self.hooks).start();
    }

    fn call_reset(&self) {
        lock(&self.hooks).reset();
    }

    fn call_clean(&self) {
        lock(&self.hooks).clean();
    }

    fn call_frame(&self) {
        lock(&self.hooks).frame();
    }

    fn call_sleep(&self) {
        lock(&self.hooks).sleep();
    }

    fn call_pause(&self) {
        lock(&self.hooks).pause();
    }

    fn call_unpause(&self) {
        lock(&self.hooks).unpause();
    }
}

fn change_state(thread: &CoreThread, internal: &mut Internal, new_state: State) {
    internal.state = new_state;
    thread.inner.state_off_thread.notify_all();
    // C only wakes the off-thread condition here. The on-thread wake is needed by the interrupt
    // handshake: `_waitUntilNotState(Interrupting)` parks on the on-thread condition while the
    // worker performs the Interrupting -> Interrupted transition.
    thread.inner.state_on_thread.notify_all();
}

fn change_state_inner(inner: &Inner, internal: &mut Internal, new_state: State) {
    internal.state = new_state;
    inner.state_off_thread.notify_all();
    inner.state_on_thread.notify_all();
}

fn poke_request(internal: &mut Internal) {
    match internal.state {
        State::Running | State::Paused | State::Crashed => internal.state = State::Request,
        State::Initialized
        | State::Request
        | State::Interrupted
        | State::Interrupting
        | State::Exiting
        | State::Shutdown => {}
    }
}

fn send_request(internal: &mut Internal, request: u32) {
    internal.requested |= request;
    poke_request(internal);
}

fn cancel_request(thread: &CoreThread, internal: &mut Internal, request: u32) {
    internal.requested &= !request;
    poke_request(internal);
    thread.inner.state_on_thread.notify_all();
}

struct CoreLogger {
    inner: Weak<Inner>,
}

impl Logger for CoreLogger {
    fn log(&self, category: i32, level: LogLevel, message: &str) {
        if let Some(inner) = self.inner.upgrade() {
            inner.log(category, level, message);
        }
    }
}

struct DynState<'a>(&'a mut dyn CoreState);

impl CoreState for DynState<'_> {
    fn state_size(&self) -> usize {
        self.0.state_size()
    }

    fn save_state(&mut self, state: &mut [u8]) {
        self.0.save_state(state);
    }

    fn load_state(&mut self, state: &[u8]) -> bool {
        self.0.load_state(state)
    }
}

struct WorkerEvents<'a> {
    inner: &'a Inner,
    options: CoreOptions,
}

impl CoreEvents for WorkerEvents<'_> {
    fn video_frame_started(&mut self, state: &mut dyn CoreState) {
        if !self.options.rewind_enable || self.options.rewind_buffer_capacity == 0 {
            return;
        }
        let mut internal = lock(&self.inner.state);
        let mut rewind = lock(&self.inner.rewind);
        if internal.rewinding {
            let mut state = DynState(state);
            if !rewind.restore(&mut state, 1) {
                internal.requested |= REQ_REWIND_EMPTY;
                poke_request(&mut internal);
            }
        } else {
            if rewind.rewind_frame_counter() == 0 {
                let mut state = DynState(state);
                rewind.append(&mut state);
                rewind.set_rewind_frame_counter(self.options.rewind_buffer_interval);
            }
            let counter = rewind.rewind_frame_counter() - 1;
            rewind.set_rewind_frame_counter(counter);
        }
    }

    fn video_frame_ended(&mut self) {
        self.inner.call_frame();
    }

    fn crashed(&mut self) {
        let mut internal = lock(&self.inner.state);
        change_state_inner(self.inner, &mut internal, State::Crashed);
    }

    fn sleep(&mut self) {
        self.inner.call_sleep();
    }

    fn shutdown(&mut self) {
        let mut internal = lock(&self.inner.state);
        change_state_inner(self.inner, &mut internal, State::Exiting);
    }

    fn wait(&mut self) {
        let mut internal = lock(&self.inner.state);
        internal.requested |= REQ_WAIT;
        poke_request(&mut internal);
    }
}

fn run_worker(inner: Arc<Inner>, handle: CoreThread) {
    CURRENT.with(|current| *current.borrow_mut() = Some(Arc::downgrade(&inner)));
    let result = catch_unwind(AssertUnwindSafe(|| worker_main(&inner, &handle)));
    CURRENT.with(|current| *current.borrow_mut() = None);

    if result.is_err() {
        inner.exit_code.store(1, Ordering::Release);
        let mut internal = lock(&inner.state);
        internal.requested |= REQ_CRASHED;
        internal.state = State::Shutdown;
        inner.state_off_thread.notify_all();
        inner.state_on_thread.notify_all();
    }
}

fn worker_main(inner: &Arc<Inner>, handle: &CoreThread) {
    let sync = inner.sync();
    let core_logger: Arc<dyn Logger> = Arc::new(CoreLogger {
        inner: Arc::downgrade(inner),
    });
    {
        let mut core = lock(&inner.core);
        core.set_sync(Arc::clone(&sync));
        core.set_logger(core_logger);
    }

    handle.apply_rewind_options(lock(&inner.core).opts());
    inner.call_start();

    {
        let mut core = lock(&inner.core);
        core.reset();
    }
    {
        let mut internal = lock(&inner.state);
        change_state_inner(inner, &mut internal, State::Running);
    }
    inner.call_reset();

    let mut was_paused = false;
    let mut pending = 0u32;
    let mut internal = lock(&inner.state);
    while internal.state < State::Exiting {
        while internal.state == State::Running {
            drop(internal);
            {
                let mut core = lock(&inner.core);
                let options = core.opts();
                let mut events = WorkerEvents { inner, options };
                core.run_loop(&mut events);
            }
            internal = lock(&inner.state);
        }

        while internal.state >= State::Interrupted && internal.state < State::Exiting {
            if internal.state == State::Interrupting {
                change_state_inner(inner, &mut internal, State::Interrupted);
            }

            while internal.state >= State::Interrupted && internal.state <= State::Crashed {
                internal = inner
                    .state_on_thread
                    .wait(internal)
                    .unwrap_or_else(PoisonError::into_inner);

                if sync.audio_wait() {
                    drop(internal);
                    let audio = sync.lock_audio();
                    let mut core = lock(&inner.core);
                    match core.audio_buffer() {
                        Some(buffer) => {
                            sync.produce_audio(audio, buffer);
                        }
                        None => sync.unlock_audio(audio),
                    }
                    drop(core);
                    internal = lock(&inner.state);
                }
            }

            if was_paused && internal.requested & REQ_PAUSE == 0 {
                break;
            }
        }

        internal.requested &= !pending | RETAINED_REQUESTS;
        pending = internal.requested;

        if internal.state == State::Request {
            if pending != 0 {
                if pending & REQ_PAUSE != 0 {
                    change_state_inner(inner, &mut internal, State::Paused);
                }
                if pending & REQ_WAIT != 0 {
                    change_state_inner(inner, &mut internal, State::Paused);
                }
                if pending & REQ_CRASHED != 0 {
                    change_state_inner(inner, &mut internal, State::Crashed);
                }
                if pending & REQ_REWIND_EMPTY != 0 {
                    change_state_inner(inner, &mut internal, State::Paused);
                }
            } else {
                change_state_inner(inner, &mut internal, State::Running);
            }
        }
        drop(internal);

        if !was_paused && pending & REQ_PAUSE != 0 {
            was_paused = true;
            inner.call_pause();
        }
        if was_paused && pending & REQ_PAUSE == 0 {
            was_paused = false;
            inner.call_unpause();
        }
        if pending & REQ_RESET != 0 {
            {
                let mut core = lock(&inner.core);
                core.reset();
            }
            inner.call_reset();
        }
        if pending & REQ_RUN_ON != 0 {
            let mut run = lock(&inner.run);
            if let Some(run) = run.as_mut() {
                run(handle);
            }
        }
        internal = lock(&inner.state);
    }

    if internal.state < State::Shutdown {
        internal.state = State::Shutdown;
    }
    inner.state_off_thread.notify_all();
    drop(internal);

    *lock(&inner.rewind) = Rewind::new(0);
    inner.call_clean();
    inner.exit_code.store(0, Ordering::Release);
}
