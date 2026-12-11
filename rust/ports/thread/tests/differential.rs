//! Differential and behavioural tests for the core thread scheduler.
//!
//! Every threaded scenario runs the same script against the C original and this port. Both
//! fake cores gate their run loop on a permit counter, so a pause/reset request is always
//! observed at a frame boundary chosen by the test instead of depending on the scheduler.
//! The compared outcome is the callback/event sequence plus the frame, reset and run-loop
//! counters and the final state.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use ::thread::{
    Core, CoreEvents, CoreOptions, CoreState, CoreThread, Hooks, LogLevel, Logger, State,
};
use sync::CoreSync;

// Event codes shared with tests/support/oracle.c.
const EV_START: i32 = 1;
const EV_RESET_CALLBACK: i32 = 2;
const EV_CLEAN: i32 = 3;
const EV_FRAME_CALLBACK: i32 = 4;
const EV_SLEEP_CALLBACK: i32 = 5;
const EV_PAUSE_CALLBACK: i32 = 6;
const EV_UNPAUSE_CALLBACK: i32 = 7;
const EV_CORE_RESET: i32 = 8;
const EV_RUN_ENTER: i32 = 9;
const EV_FRAME_START: i32 = 10;
const EV_FRAME_END: i32 = 11;
const EV_LOG_FATAL: i32 = 12;

const STATE_RUNNING: i32 = 0;
const STATE_REQUEST: i32 = 1;
const STATE_INTERRUPTED: i32 = 2;
const STATE_PAUSED: i32 = 3;
const STATE_INTERRUPTING: i32 = 5;
const STATE_CRASHED: i32 = 4;
const STATE_SHUTDOWN: i32 = 7;

const TIMEOUT: Duration = Duration::from_secs(5);

fn wait_until<F: FnMut() -> bool>(mut condition: F, message: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {message}");
        thread::sleep(Duration::from_millis(1));
    }
}

fn join_timeout(handle: thread::JoinHandle<()>, message: &str) {
    let deadline = Instant::now() + TIMEOUT;
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "timed out waiting for {message}");
        thread::sleep(Duration::from_millis(1));
    }
    handle.join().expect(message);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Outcome {
    events: Vec<i32>,
    frames: i32,
    resets: i32,
    run_entries: i32,
    state: i32,
    has_started: bool,
    has_exited: bool,
    has_crashed: bool,
    is_active: bool,
    is_paused: bool,
}

// ---------------------------------------------------------------------------
// C oracle
// ---------------------------------------------------------------------------

unsafe extern "C" {
    fn oracle_thread_new(gate_enabled: i32) -> *mut c_void;
    fn oracle_thread_free(context: *mut c_void);
    fn oracle_set_opts(
        context: *mut c_void,
        audio_sync: i32,
        video_sync: i32,
        fps_target: f32,
        rewind_enable: i32,
        rewind_capacity: i32,
        rewind_interval: i32,
    );
    fn oracle_set_rewind_restore_result(context: *mut c_void, result: i32);
    fn oracle_set_post_frame(context: *mut c_void, at: i32);
    fn oracle_wait_post_frame(context: *mut c_void, timeout_ms: i32) -> i32;
    fn oracle_set_auto(
        context: *mut c_void,
        crash_at: i32,
        shutdown_at: i32,
        wait_at: i32,
        pause_at: i32,
        log_at: i32,
    );
    fn oracle_gate_set(context: *mut c_void, permits: i32);
    fn oracle_gate_stop(context: *mut c_void);
    fn oracle_wait_entered(context: *mut c_void, count: i32, timeout_ms: i32) -> i32;
    fn oracle_state(context: *mut c_void) -> i32;
    fn oracle_frames(context: *mut c_void) -> i32;
    fn oracle_resets(context: *mut c_void) -> i32;
    fn oracle_run_entries(context: *mut c_void) -> i32;
    fn oracle_events(context: *mut c_void) -> i32;
    fn oracle_event_at(context: *mut c_void, index: i32) -> i32;
    fn oracle_start(context: *mut c_void) -> i32;
    fn oracle_has_started(context: *mut c_void) -> i32;
    fn oracle_has_exited(context: *mut c_void) -> i32;
    fn oracle_has_crashed(context: *mut c_void) -> i32;
    fn oracle_is_active(context: *mut c_void) -> i32;
    fn oracle_is_paused(context: *mut c_void) -> i32;
    fn oracle_pause(context: *mut c_void);
    fn oracle_unpause(context: *mut c_void);
    fn oracle_stop_waiting(context: *mut c_void);
    fn oracle_reset(context: *mut c_void);
    fn oracle_end(context: *mut c_void);
    fn oracle_join(context: *mut c_void);
    fn oracle_mark_crashed(context: *mut c_void);
    fn oracle_set_rewinding(context: *mut c_void, rewinding: i32);
    fn oracle_clear_crashed(context: *mut c_void);
    fn oracle_interrupt(context: *mut c_void);
    fn oracle_continue(context: *mut c_void);
    fn oracle_sync_video_wait(context: *mut c_void) -> i32;
    fn oracle_sync_audio_wait(context: *mut c_void) -> i32;
}

#[derive(Clone, Copy)]
struct OraclePtr(*mut c_void);

// The oracle pointer is only an address; every access happens through the C API, which is
// itself thread-safe for the operations handed to these helper threads.
unsafe impl Send for OraclePtr {}

struct CThread {
    ptr: OraclePtr,
    freed: bool,
    joined: std::cell::Cell<bool>,
    started: std::cell::Cell<bool>,
}

impl CThread {
    fn new(gate_enabled: bool) -> Self {
        let ptr = unsafe { oracle_thread_new(i32::from(gate_enabled)) };
        assert!(!ptr.is_null());
        Self {
            ptr: OraclePtr(ptr),
            freed: false,
            joined: std::cell::Cell::new(false),
            started: std::cell::Cell::new(false),
        }
    }

    fn set_opts(&self, options: CoreOptions) {
        unsafe {
            oracle_set_opts(
                self.ptr.0,
                i32::from(options.audio_sync),
                i32::from(options.video_sync),
                options.fps_target,
                i32::from(options.rewind_enable),
                options.rewind_buffer_capacity as i32,
                options.rewind_buffer_interval,
            );
        }
    }

    fn set_rewind_restore_result(&self, result: bool) {
        unsafe { oracle_set_rewind_restore_result(self.ptr.0, i32::from(result)) };
    }

    fn set_rewinding(&self, rewinding: bool) {
        unsafe { oracle_set_rewinding(self.ptr.0, i32::from(rewinding)) };
    }

    fn set_post_frame(&self, at: i32) {
        unsafe { oracle_set_post_frame(self.ptr.0, at) };
    }

    fn wait_post_frame(&self) -> bool {
        unsafe { oracle_wait_post_frame(self.ptr.0, 5000) != 0 }
    }

    fn set_auto(&self, crash_at: i32, shutdown_at: i32, wait_at: i32, pause_at: i32, log_at: i32) {
        unsafe { oracle_set_auto(self.ptr.0, crash_at, shutdown_at, wait_at, pause_at, log_at) };
    }

    fn permits(&self, permits: i32) {
        unsafe { oracle_gate_set(self.ptr.0, permits) };
    }

    fn stop_gate(&self) {
        unsafe { oracle_gate_stop(self.ptr.0) };
    }

    fn wait_entered(&self, count: i32) -> bool {
        unsafe { oracle_wait_entered(self.ptr.0, count, 5000) != 0 }
    }

    fn wait_state(&self, state: i32) {
        wait_until(|| self.state() == state, &format!("C state {state}"));
    }

    fn wait_event(&self, event: i32) {
        wait_until(
            || self.events().contains(&event),
            &format!("C event {event}"),
        );
    }

    fn state(&self) -> i32 {
        unsafe { oracle_state(self.ptr.0) }
    }

    fn frames(&self) -> i32 {
        unsafe { oracle_frames(self.ptr.0) }
    }

    fn resets(&self) -> i32 {
        unsafe { oracle_resets(self.ptr.0) }
    }

    fn run_entries(&self) -> i32 {
        unsafe { oracle_run_entries(self.ptr.0) }
    }

    fn events(&self) -> Vec<i32> {
        let count = unsafe { oracle_events(self.ptr.0) };
        (0..count)
            .map(|index| unsafe { oracle_event_at(self.ptr.0, index) })
            .collect()
    }

    fn start(&self) -> bool {
        let started = unsafe { oracle_start(self.ptr.0) != 0 };
        self.started.set(started);
        started
    }

    fn has_started(&self) -> bool {
        unsafe { oracle_has_started(self.ptr.0) != 0 }
    }

    fn has_exited(&self) -> bool {
        unsafe { oracle_has_exited(self.ptr.0) != 0 }
    }

    fn has_crashed(&self) -> bool {
        unsafe { oracle_has_crashed(self.ptr.0) != 0 }
    }

    fn is_active(&self) -> bool {
        unsafe { oracle_is_active(self.ptr.0) != 0 }
    }

    fn is_paused(&self) -> bool {
        unsafe { oracle_is_paused(self.ptr.0) != 0 }
    }

    fn reset(&self) {
        unsafe { oracle_reset(self.ptr.0) };
    }

    fn end(&self) {
        unsafe { oracle_end(self.ptr.0) };
    }

    fn join(&self) {
        if !self.joined.get() && self.started.get() {
            unsafe { oracle_join(self.ptr.0) };
            self.joined.set(true);
        }
    }

    fn stop_waiting(&self) {
        unsafe { oracle_stop_waiting(self.ptr.0) };
    }

    fn clear_crashed(&self) {
        unsafe { oracle_clear_crashed(self.ptr.0) };
    }

    fn mark_crashed(&self) {
        unsafe { oracle_mark_crashed(self.ptr.0) };
    }

    fn sync_video_wait(&self) -> i32 {
        unsafe { oracle_sync_video_wait(self.ptr.0) }
    }

    fn sync_audio_wait(&self) -> i32 {
        unsafe { oracle_sync_audio_wait(self.ptr.0) }
    }

    fn spawn<F>(&self, operation: F) -> thread::JoinHandle<()>
    where
        F: FnOnce(OraclePtr) + Send + 'static,
    {
        let ptr = self.ptr;
        thread::spawn(move || operation(ptr))
    }

    fn outcome(&self) -> Outcome {
        Outcome {
            events: self.events(),
            frames: self.frames(),
            resets: self.resets(),
            run_entries: self.run_entries(),
            state: self.state(),
            has_started: self.has_started(),
            has_exited: self.has_exited(),
            has_crashed: self.has_crashed(),
            is_active: self.is_active(),
            is_paused: self.is_paused(),
        }
    }
}

impl Drop for CThread {
    fn drop(&mut self) {
        if self.freed || self.ptr.0.is_null() {
            return;
        }
        if self.started.get() && !self.joined.get() {
            unsafe {
                oracle_gate_stop(self.ptr.0);
                oracle_end(self.ptr.0);
                oracle_join(self.ptr.0);
            }
        }
        unsafe { oracle_thread_free(self.ptr.0) };
        self.freed = true;
    }
}

// ---------------------------------------------------------------------------
// Rust fake core
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Gate {
    enabled: bool,
    permits: i32,
    stop: bool,
    entered: usize,
}

struct Shared {
    events: Mutex<Vec<i32>>,
    gate: Mutex<Gate>,
    gate_cond: Condvar,
    frames: AtomicUsize,
    resets: AtomicUsize,
    run_entries: AtomicUsize,
}

impl Shared {
    fn push(&self, event: i32) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }

    fn events(&self) -> Vec<i32> {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn permits(&self, permits: i32) {
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        gate.permits = permits;
        self.gate_cond.notify_all();
    }

    fn stop_gate(&self) {
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        gate.stop = true;
        self.gate_cond.notify_all();
    }

    fn wait_entered(&self, count: usize) -> bool {
        let deadline = Instant::now() + TIMEOUT;
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        while gate.entered < count {
            if Instant::now() >= deadline {
                return false;
            }
            let (next, _) = self
                .gate_cond
                .wait_timeout(gate, Duration::from_millis(1))
                .unwrap_or_else(PoisonError::into_inner);
            gate = next;
        }
        true
    }

    fn gate_wait(&self) {
        let mut gate = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        gate.entered += 1;
        self.gate_cond.notify_all();
        while !gate.stop && gate.enabled && gate.permits <= 0 {
            gate = self
                .gate_cond
                .wait(gate)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if gate.enabled && gate.permits > 0 {
            gate.permits -= 1;
        }
    }

    fn stopped(&self) -> bool {
        self.gate
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stop
    }
}

struct FakeCore {
    shared: Arc<Shared>,
    options: CoreOptions,
    sync: Option<Arc<CoreSync>>,
    post_frame_at: i32,
    post_frame_probe: Option<Arc<AtomicBool>>,
    crash_at: i32,
    shutdown_at: i32,
    wait_at: i32,
    pause_at: i32,
    log_at: i32,
    logger: Option<Arc<dyn Logger>>,
}

impl FakeCore {
    fn new(shared: Arc<Shared>, options: CoreOptions) -> Self {
        Self {
            shared,
            options,
            sync: None,
            post_frame_at: 0,
            post_frame_probe: None,
            crash_at: 0,
            shutdown_at: 0,
            wait_at: 0,
            pause_at: 0,
            log_at: 0,
            logger: None,
        }
    }
}

impl CoreState for FakeCore {
    fn state_size(&self) -> usize {
        16
    }

    fn save_state(&mut self, state: &mut [u8]) {
        state.fill(0x5A);
    }

    fn load_state(&mut self, _state: &[u8]) -> bool {
        true
    }
}

impl Core for FakeCore {
    fn opts(&self) -> CoreOptions {
        self.options
    }

    fn reset(&mut self) {
        self.shared.resets.fetch_add(1, Ordering::SeqCst);
        self.shared.push(EV_CORE_RESET);
    }

    fn set_sync(&mut self, sync: Arc<CoreSync>) {
        self.sync = Some(sync);
    }

    fn set_logger(&mut self, logger: Arc<dyn Logger>) {
        self.logger = Some(logger);
    }

    fn run_loop(&mut self, events: &mut dyn CoreEvents) {
        self.shared.run_entries.fetch_add(1, Ordering::SeqCst);
        self.shared.push(EV_RUN_ENTER);
        self.shared.gate_wait();
        if self.shared.stopped() {
            return;
        }

        self.shared.push(EV_FRAME_START);
        events.video_frame_started(self);
        let frame = self.shared.frames.fetch_add(1, Ordering::SeqCst) as i32 + 1;
        events.video_frame_ended();
        self.shared.push(EV_FRAME_END);

        if self.post_frame_at > 0 && frame == self.post_frame_at {
            if let Some(probe) = &self.post_frame_probe {
                probe.store(true, Ordering::SeqCst);
            }
            if let Some(sync) = &self.sync {
                sync.post_frame();
            }
            if let Some(probe) = &self.post_frame_probe {
                probe.store(false, Ordering::SeqCst);
            }
        }
        if self.pause_at > 0 && frame == self.pause_at {
            events.wait();
        }
        if self.wait_at > 0 && frame == self.wait_at {
            events.sleep();
            events.wait();
        }
        if self.crash_at > 0 && frame == self.crash_at {
            events.crashed();
        }
        if self.log_at > 0
            && frame == self.log_at
            && let Some(logger) = &self.logger
        {
            logger.log(0, LogLevel::Fatal, "fatal");
        }
        if self.shutdown_at > 0 && frame == self.shutdown_at {
            events.shutdown();
        }
    }
}

struct Recorder(Arc<Shared>);

impl Hooks for Recorder {
    fn start(&mut self) {
        self.0.push(EV_START);
    }

    fn reset(&mut self) {
        self.0.push(EV_RESET_CALLBACK);
    }

    fn clean(&mut self) {
        self.0.push(EV_CLEAN);
    }

    fn frame(&mut self) {
        self.0.push(EV_FRAME_CALLBACK);
    }

    fn sleep(&mut self) {
        self.0.push(EV_SLEEP_CALLBACK);
    }

    fn pause(&mut self) {
        self.0.push(EV_PAUSE_CALLBACK);
    }

    fn unpause(&mut self) {
        self.0.push(EV_UNPAUSE_CALLBACK);
    }
}

struct RecordingLogger(Arc<Shared>);

impl Logger for RecordingLogger {
    fn log(&self, _category: i32, level: LogLevel, _message: &str) {
        if level == LogLevel::Fatal {
            self.0.push(EV_LOG_FATAL);
        }
    }
}

struct RustThread {
    thread: CoreThread,
    shared: Arc<Shared>,
    joined: bool,
}

impl RustThread {
    fn permits(&self, permits: i32) {
        self.shared.permits(permits);
    }

    fn stop_gate(&self) {
        self.shared.stop_gate();
    }

    fn wait_entered(&self, count: usize) -> bool {
        self.shared.wait_entered(count)
    }

    fn wait_state(&self, state: State) {
        wait_until(
            || self.thread.state() == state,
            &format!("Rust state {state}"),
        );
    }

    fn wait_event(&self, event: i32) {
        wait_until(
            || self.shared.events().contains(&event),
            &format!("Rust event {event}"),
        );
    }

    fn state(&self) -> State {
        self.thread.state()
    }

    fn frames(&self) -> i32 {
        self.shared.frames.load(Ordering::SeqCst) as i32
    }

    fn resets(&self) -> i32 {
        self.shared.resets.load(Ordering::SeqCst) as i32
    }

    fn run_entries(&self) -> i32 {
        self.shared.run_entries.load(Ordering::SeqCst) as i32
    }

    fn events(&self) -> Vec<i32> {
        self.shared.events()
    }

    fn start(&self) -> bool {
        self.thread.start()
    }

    fn reset(&self) {
        self.thread.reset();
    }

    fn end(&self) {
        self.thread.end();
    }

    fn join(&mut self) {
        self.thread.join();
        self.joined = true;
    }

    fn outcome(&self) -> Outcome {
        Outcome {
            events: self.events(),
            frames: self.frames(),
            resets: self.resets(),
            run_entries: self.run_entries(),
            state: self.state().as_i32(),
            has_started: self.thread.has_started(),
            has_exited: self.thread.has_exited(),
            has_crashed: self.thread.has_crashed(),
            is_active: self.thread.is_active(),
            is_paused: self.thread.is_paused(),
        }
    }
}

impl Drop for RustThread {
    fn drop(&mut self) {
        if self.joined {
            return;
        }
        self.shared.stop_gate();
        self.thread.end();
        self.thread.join();
        self.joined = true;
    }
}

/// Builds a Rust harness whose fake core has a scripted tail.
fn rust_scripted(
    gate_enabled: bool,
    options: CoreOptions,
    crash_at: i32,
    shutdown_at: i32,
    wait_at: i32,
    pause_at: i32,
    log_at: i32,
) -> RustThread {
    let shared = Arc::new(Shared {
        events: Mutex::new(Vec::new()),
        gate: Mutex::new(Gate {
            enabled: gate_enabled,
            permits: 0,
            stop: false,
            entered: 0,
        }),
        gate_cond: Condvar::new(),
        frames: AtomicUsize::new(0),
        resets: AtomicUsize::new(0),
        run_entries: AtomicUsize::new(0),
    });
    let mut core = FakeCore::new(Arc::clone(&shared), options);
    core.crash_at = crash_at;
    core.shutdown_at = shutdown_at;
    core.wait_at = wait_at;
    core.pause_at = pause_at;
    core.log_at = log_at;
    let thread = CoreThread::new(
        Box::new(core),
        Arc::new(RecordingLogger(Arc::clone(&shared))),
    );
    thread.set_hooks(Box::new(Recorder(Arc::clone(&shared))));
    RustThread {
        thread,
        shared,
        joined: false,
    }
}

// The Rust fake core's `run_loop` above does not call `CoreThread::pause_from_thread`, because
// the callback seam only carries `wait`. The pause-at test drives the same request through the
// public thread method from inside a hook.

// ---------------------------------------------------------------------------
// Scenarios
// ---------------------------------------------------------------------------

fn finish_c(c: &CThread) -> Outcome {
    c.end();
    c.stop_gate();
    wait_until(|| c.state() == STATE_SHUTDOWN, "C shutdown");
    c.wait_event(EV_CLEAN);
    assert!(c.has_exited());
    let outcome = c.outcome();
    c.join();
    assert!(!c.has_started());
    assert!(!c.has_exited());
    outcome
}

fn finish_rust(r: &mut RustThread) -> Outcome {
    r.end();
    r.stop_gate();
    r.wait_state(State::Shutdown);
    r.wait_event(EV_CLEAN);
    assert!(r.thread.has_exited());
    let outcome = r.outcome();
    r.join();
    assert!(!r.thread.has_started());
    assert!(!r.thread.has_exited());
    outcome
}

fn c_lifecycle() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    assert!(c.start());
    assert!(c.wait_entered(1));

    let pause = c.spawn(|ptr| unsafe { oracle_pause(ptr.0) });
    c.wait_state(STATE_REQUEST);
    c.permits(1);
    join_timeout(pause, "C pause");
    c.wait_event(EV_PAUSE_CALLBACK);
    assert_eq!(c.state(), STATE_PAUSED);

    let unpause = c.spawn(|ptr| unsafe { oracle_unpause(ptr.0) });
    join_timeout(unpause, "C unpause");
    c.wait_event(EV_UNPAUSE_CALLBACK);
    assert!(c.wait_entered(2));

    let reset = c.spawn(|ptr| unsafe { oracle_reset(ptr.0) });
    c.wait_state(STATE_REQUEST);
    c.permits(1);
    join_timeout(reset, "C reset");
    c.wait_event(EV_RESET_CALLBACK);
    assert!(c.wait_entered(3));

    finish_c(&c)
}

fn rust_lifecycle() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(r.wait_entered(1));

    let thread = r.thread.clone();
    let pause = thread::spawn(move || thread.pause());
    r.wait_state(State::Request);
    r.permits(1);
    join_timeout(pause, "Rust pause");
    r.wait_event(EV_PAUSE_CALLBACK);
    assert_eq!(r.state(), State::Paused);

    let thread = r.thread.clone();
    let unpause = thread::spawn(move || thread.unpause());
    join_timeout(unpause, "Rust unpause");
    r.wait_event(EV_UNPAUSE_CALLBACK);
    assert!(r.wait_entered(2));

    let thread = r.thread.clone();
    let reset = thread::spawn(move || thread.reset());
    r.wait_state(State::Request);
    r.permits(1);
    join_timeout(reset, "Rust reset");
    r.wait_event(EV_RESET_CALLBACK);
    assert!(r.wait_entered(3));

    finish_rust(&mut r)
}

#[test]
fn lifecycle_matches_c() {
    let c = c_lifecycle();
    let rust = rust_lifecycle();
    assert_eq!(c, rust);
    assert_eq!(c.state, STATE_SHUTDOWN);
    assert_eq!(c.frames, 2);
    assert_eq!(c.resets, 2);
    assert_eq!(c.events.last(), Some(&EV_CLEAN));
    assert!(c.has_started);
    assert!(c.has_exited);
}

fn c_crash() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    c.set_auto(2, 0, 0, 0, 0);
    assert!(c.start());
    c.permits(2);
    c.wait_state(STATE_CRASHED);
    assert!(!c.has_crashed());
    // `_crashed` changes the state but not the request bit, so _isActive still reports true;
    // only MarkCrashed (and the fatal-log path) clears it.
    assert!(c.is_active());

    c.reset();
    c.wait_event(EV_RESET_CALLBACK);
    c.wait_entered(3);
    finish_c(&c)
}

fn rust_crash() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 2, 0, 0, 0, 0);
    assert!(r.start());
    r.permits(2);
    r.wait_state(State::Crashed);
    assert!(!r.thread.has_crashed());
    assert!(r.thread.is_active());

    r.reset();
    r.wait_event(EV_RESET_CALLBACK);
    r.wait_entered(3);
    finish_rust(&mut r)
}

#[test]
fn core_crash_matches_c() {
    let c = c_crash();
    let rust = rust_crash();
    assert_eq!(c, rust);
    assert_eq!(c.state, STATE_SHUTDOWN);
    assert_eq!(c.resets, 2);
}

fn c_waits() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    c.set_auto(0, 0, 2, 0, 0);
    assert!(c.start());
    c.permits(2);
    c.wait_state(STATE_PAUSED);
    thread::sleep(Duration::from_millis(20));
    assert!(!c.has_exited());
    assert!(!c.is_paused());
    c.stop_waiting();
    c.wait_state(STATE_RUNNING);
    c.wait_entered(3);

    finish_c(&c)
}

fn rust_waits() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 2, 0, 0);
    assert!(r.start());
    r.permits(2);
    r.wait_state(State::Paused);
    thread::sleep(Duration::from_millis(20));
    assert!(!r.thread.has_exited());
    assert!(!r.thread.is_paused());
    r.thread.stop_waiting();
    r.wait_state(State::Running);
    r.wait_entered(3);

    finish_rust(&mut r)
}

#[test]
fn core_wait_sleep_matches_c() {
    let c = c_waits();
    let rust = rust_waits();
    assert_eq!(c, rust);
    assert!(c.events.contains(&EV_SLEEP_CALLBACK));
}

fn c_fatal() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    c.set_auto(0, 0, 0, 0, 2);
    assert!(c.start());
    c.permits(2);
    c.wait_state(STATE_CRASHED);
    assert!(c.has_crashed());
    assert!(!c.is_active());
    c.clear_crashed();
    c.wait_state(STATE_RUNNING);
    c.wait_entered(3);
    finish_c(&c)
}

fn rust_fatal() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 2);
    assert!(r.start());
    r.permits(2);
    r.wait_state(State::Crashed);
    assert!(r.thread.has_crashed());
    assert!(!r.thread.is_active());
    r.thread.clear_crashed();
    r.wait_state(State::Running);
    r.wait_entered(3);
    finish_rust(&mut r)
}

#[test]
fn fatal_log_matches_c() {
    let c = c_fatal();
    let rust = rust_fatal();
    assert_eq!(c, rust);
    assert!(c.events.contains(&EV_LOG_FATAL));
}

fn c_shutdown() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    c.set_auto(0, 2, 0, 0, 0);
    assert!(c.start());
    c.permits(2);
    wait_until(|| c.state() == STATE_SHUTDOWN, "C shutdown state");
    finish_c(&c)
}

fn rust_shutdown() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 2, 0, 0, 0);
    assert!(r.start());
    r.permits(2);
    r.wait_state(State::Shutdown);
    assert_eq!(r.thread.exit_code(), 0);
    finish_rust(&mut r)
}

#[test]
fn core_shutdown_matches_c() {
    let c = c_shutdown();
    let rust = rust_shutdown();
    assert_eq!(c, rust);
    assert_eq!(c.state, STATE_SHUTDOWN);
    assert_eq!(c.events.last(), Some(&EV_CLEAN));
}

#[test]
fn mark_and_clear_crashed() {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    assert!(c.start());
    c.permits(1);
    assert!(c.wait_entered(1));
    c.mark_crashed();
    assert_eq!(c.state(), STATE_CRASHED);
    assert!(c.has_crashed());
    assert!(!c.is_active());
    c.clear_crashed();
    c.permits(1);
    wait_until(|| c.state() == STATE_RUNNING, "C crash clear");
    assert!(c.wait_entered(2));
    c.end();
    c.stop_gate();
    c.join();

    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 0);
    assert!(r.start());
    r.permits(1);
    assert!(r.wait_entered(1));
    r.thread.mark_crashed();
    assert_eq!(r.state(), State::Crashed);
    assert!(r.thread.has_crashed());
    assert!(!r.thread.is_active());
    r.thread.clear_crashed();
    r.permits(1);
    r.wait_state(State::Running);
    assert!(r.wait_entered(2));
    r.end();
    r.stop_gate();
    r.join();
}

#[test]
fn sync_gates_are_initialised_from_core_options() {
    let options = CoreOptions {
        audio_sync: true,
        video_sync: true,
        fps_target: 59.5,
        rewind_enable: false,
        rewind_buffer_capacity: 0,
        rewind_buffer_interval: 0,
    };
    let c = CThread::new(false);
    c.set_opts(options);
    assert!(c.start());
    assert_eq!(c.sync_video_wait(), 1);
    assert_eq!(c.sync_audio_wait(), 1);
    c.end();
    c.stop_gate();
    c.join();

    let mut r = rust_scripted(false, options, 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(r.thread.is_active());
    r.end();
    r.stop_gate();
    r.join();
}

#[test]
fn start_twice_is_rejected_and_restart_after_join_works() {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(!r.start());
    assert!(r.wait_entered(1));

    r.end();
    r.stop_gate();
    r.join();
    assert!(!r.thread.has_started());
    assert!(!r.thread.has_exited());

    // A fresh start reinitialises the state machine, like mCoreThreadStart allocating a new
    // impl after mCoreThreadJoin freed the old one.
    r.shared.permits(0);
    // Reset the gate stop flag so the worker can run again.
    {
        let mut gate = r.shared.gate.lock().unwrap();
        gate.stop = false;
        gate.entered = 0;
        gate.permits = 0;
    }
    assert!(r.start());
    assert!(r.wait_entered(1));
    r.thread.end();
    r.shared.stop_gate();
    r.join();
    assert_eq!(r.thread.exit_code(), 0);
}

#[test]
fn current_thread_is_the_worker() {
    struct CurrentHook(Arc<Mutex<Option<bool>>>);

    impl Hooks for CurrentHook {
        fn start(&mut self) {
            *self.0.lock().unwrap() = Some(CoreThread::current().is_some());
        }
    }

    let shared = Arc::new(Shared {
        events: Mutex::new(Vec::new()),
        gate: Mutex::new(Gate {
            enabled: false,
            permits: 0,
            stop: false,
            entered: 0,
        }),
        gate_cond: Condvar::new(),
        frames: AtomicUsize::new(0),
        resets: AtomicUsize::new(0),
        run_entries: AtomicUsize::new(0),
    });
    let core = FakeCore::new(Arc::clone(&shared), CoreOptions::default());
    let thread = CoreThread::new(
        Box::new(core),
        Arc::new(RecordingLogger(Arc::clone(&shared))),
    );
    let seen = Arc::new(Mutex::new(None));
    thread.set_hooks(Box::new(CurrentHook(Arc::clone(&seen))));
    assert!(CoreThread::current().is_none());
    assert!(thread.start());
    wait_until(
        || seen.lock().unwrap().is_some(),
        "start hook to observe current thread",
    );
    assert_eq!(*seen.lock().unwrap(), Some(true));

    thread.end();
    shared.stop_gate();
    thread.join();
}

#[test]
fn run_function_runs_on_the_worker() {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(r.wait_entered(1));

    let ran = Arc::new(Mutex::new(Vec::new()));
    let recorded = Arc::clone(&ran);
    let thread = r.thread.clone();
    let operation = thread::spawn(move || {
        thread.run_function(Some(Box::new(move |context: &CoreThread| {
            recorded.lock().unwrap().push(context.state().as_i32());
        })));
    });
    r.wait_state(State::Request);
    r.permits(1);
    join_timeout(operation, "Rust run function");
    assert_eq!(ran.lock().unwrap().as_slice(), &[State::Request.as_i32()]);

    r.end();
    r.stop_gate();
    r.join();
}

#[test]
fn panicking_core_still_lets_start_and_join_finish() {
    struct PanicCore;

    impl CoreState for PanicCore {
        fn state_size(&self) -> usize {
            0
        }

        fn save_state(&mut self, _state: &mut [u8]) {}

        fn load_state(&mut self, _state: &[u8]) -> bool {
            true
        }
    }

    impl Core for PanicCore {
        fn opts(&self) -> CoreOptions {
            CoreOptions::default()
        }

        fn reset(&mut self) {}

        fn run_loop(&mut self, _events: &mut dyn CoreEvents) {
            panic!("core exploded");
        }
    }

    let thread = CoreThread::new(
        Box::new(PanicCore),
        Arc::new(RecordingLogger(Arc::new(Shared {
            events: Mutex::new(Vec::new()),
            gate: Mutex::new(Gate::default()),
            gate_cond: Condvar::new(),
            frames: AtomicUsize::new(0),
            resets: AtomicUsize::new(0),
            run_entries: AtomicUsize::new(0),
        }))),
    );
    let started = thread.start();
    assert!(started);
    wait_until(|| thread.has_exited(), "panicking worker to exit");
    thread.join();
    assert_eq!(thread.exit_code(), 1);
    assert!(!thread.has_started());
}

fn c_interrupt() -> Outcome {
    let c = CThread::new(true);
    c.set_opts(CoreOptions::default());
    assert!(c.start());
    assert!(c.wait_entered(1));

    let interrupt = c.spawn(|ptr| unsafe { oracle_interrupt(ptr.0) });
    c.wait_state(STATE_INTERRUPTING);
    c.permits(1);
    join_timeout(interrupt, "C interrupt");
    c.wait_state(STATE_INTERRUPTED);
    unsafe { oracle_continue(c.ptr.0) };
    assert!(c.wait_entered(2));

    finish_c(&c)
}

fn rust_interrupt() -> Outcome {
    let mut r = rust_scripted(true, CoreOptions::default(), 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(r.wait_entered(1));

    let thread = r.thread.clone();
    let interrupt = thread::spawn(move || thread.interrupt());
    r.wait_state(State::Interrupting);
    r.permits(1);
    join_timeout(interrupt, "Rust interrupt");
    r.wait_state(State::Interrupted);
    r.thread.continue_thread();
    assert!(r.wait_entered(2));

    finish_rust(&mut r)
}

#[test]
fn interrupt_and_continue_match_c() {
    let c = c_interrupt();
    let rust = rust_interrupt();
    assert_eq!(c, rust);
}

#[test]
fn pause_from_thread_and_toggle_pause() {
    // Drive mCoreThreadPauseFromThread through a hook, which runs on the worker and therefore
    // takes the same path as a core calling it from its run loop.
    struct PauseHook {
        thread: CoreThread,
        paused_once: bool,
        shared: Arc<Shared>,
    }

    impl Hooks for PauseHook {
        fn frame(&mut self) {
            self.shared.push(EV_FRAME_CALLBACK);
            if !self.paused_once {
                self.paused_once = true;
                self.thread.pause_from_thread();
            }
        }

        fn pause(&mut self) {
            self.shared.push(EV_PAUSE_CALLBACK);
        }

        fn unpause(&mut self) {
            self.shared.push(EV_UNPAUSE_CALLBACK);
        }
    }

    let shared = Arc::new(Shared {
        events: Mutex::new(Vec::new()),
        gate: Mutex::new(Gate::default()),
        gate_cond: Condvar::new(),
        frames: AtomicUsize::new(0),
        resets: AtomicUsize::new(0),
        run_entries: AtomicUsize::new(0),
    });
    let core = FakeCore::new(Arc::clone(&shared), CoreOptions::default());
    let thread = CoreThread::new(
        Box::new(core),
        Arc::new(RecordingLogger(Arc::clone(&shared))),
    );
    thread.set_hooks(Box::new(PauseHook {
        thread: thread.clone(),
        paused_once: false,
        shared: Arc::clone(&shared),
    }));
    assert!(thread.start());
    wait_until(|| thread.state() == State::Paused, "pause from thread");
    assert!(thread.is_paused());

    thread.toggle_pause();
    wait_until(|| !thread.is_paused(), "toggle pause off");
    wait_until(
        || shared.events().contains(&EV_UNPAUSE_CALLBACK),
        "unpause callback",
    );

    thread.toggle_pause();
    wait_until(|| thread.state() == State::Paused, "toggle pause on");
    assert!(thread.is_paused());

    thread.end();
    shared.stop_gate();
    thread.join();
    let events = shared.events();
    assert!(events.contains(&EV_PAUSE_CALLBACK));
    assert!(events.contains(&EV_UNPAUSE_CALLBACK));
}

fn c_rewind_empty() -> Outcome {
    let options = CoreOptions {
        rewind_enable: true,
        rewind_buffer_capacity: 4,
        rewind_buffer_interval: 1,
        ..CoreOptions::default()
    };
    let c = CThread::new(true);
    c.set_opts(options);
    c.set_rewind_restore_result(false);
    assert!(c.start());
    assert!(c.wait_entered(1));

    c.set_rewinding(true);
    c.permits(1);
    c.wait_state(STATE_PAUSED);
    c.set_rewinding(false);
    assert!(c.wait_entered(2));
    finish_c(&c)
}

fn rust_rewind_empty() -> Outcome {
    let options = CoreOptions {
        rewind_enable: true,
        rewind_buffer_capacity: 4,
        rewind_buffer_interval: 1,
        ..CoreOptions::default()
    };
    let mut r = rust_scripted(true, options, 0, 0, 0, 0, 0);
    assert!(r.start());
    assert!(r.wait_entered(1));

    r.thread.set_rewinding(true);
    r.permits(1);
    r.wait_state(State::Paused);
    r.thread.set_rewinding(false);
    assert!(r.wait_entered(2));
    finish_rust(&mut r)
}

#[test]
fn rewind_empty_request_matches_c() {
    let c = c_rewind_empty();
    let rust = rust_rewind_empty();
    assert_eq!(c, rust);
    assert_eq!(c.frames, 1);
}

fn c_video_sync_pause() -> Outcome {
    let options = CoreOptions {
        video_sync: true,
        ..CoreOptions::default()
    };
    let c = CThread::new(true);
    c.set_opts(options);
    c.set_post_frame(1);
    assert!(c.start());
    assert!(c.wait_entered(1));
    c.permits(1);
    assert!(c.wait_post_frame());
    thread::sleep(Duration::from_millis(20));

    let pause = c.spawn(|ptr| unsafe { oracle_pause(ptr.0) });
    join_timeout(pause, "C pause with parked producer");
    c.wait_event(EV_PAUSE_CALLBACK);
    assert_eq!(c.state(), STATE_PAUSED);

    let unpause = c.spawn(|ptr| unsafe { oracle_unpause(ptr.0) });
    join_timeout(unpause, "C unpause after parked producer");
    c.wait_event(EV_UNPAUSE_CALLBACK);
    assert!(c.wait_entered(2));
    finish_c(&c)
}

fn rust_video_sync_pause() -> Outcome {
    let options = CoreOptions {
        video_sync: true,
        ..CoreOptions::default()
    };
    let shared = Arc::new(Shared {
        events: Mutex::new(Vec::new()),
        gate: Mutex::new(Gate {
            enabled: true,
            permits: 0,
            stop: false,
            entered: 0,
        }),
        gate_cond: Condvar::new(),
        frames: AtomicUsize::new(0),
        resets: AtomicUsize::new(0),
        run_entries: AtomicUsize::new(0),
    });
    let probe = Arc::new(AtomicBool::new(false));
    let mut core = FakeCore::new(Arc::clone(&shared), options);
    core.post_frame_at = 1;
    core.post_frame_probe = Some(Arc::clone(&probe));
    let thread = CoreThread::new(
        Box::new(core),
        Arc::new(RecordingLogger(Arc::clone(&shared))),
    );
    thread.set_hooks(Box::new(Recorder(Arc::clone(&shared))));
    let mut r = RustThread {
        thread,
        shared,
        joined: false,
    };
    assert!(r.start());
    assert!(r.wait_entered(1));
    r.permits(1);
    wait_until(
        || probe.load(Ordering::SeqCst),
        "core to park in post_frame",
    );
    thread::sleep(Duration::from_millis(20));

    let worker = r.thread.clone();
    let pause = thread::spawn(move || worker.pause());
    join_timeout(pause, "Rust pause with parked producer");
    r.wait_event(EV_PAUSE_CALLBACK);
    assert_eq!(r.state(), State::Paused);

    let worker = r.thread.clone();
    let unpause = thread::spawn(move || worker.unpause());
    join_timeout(unpause, "Rust unpause after parked producer");
    r.wait_event(EV_UNPAUSE_CALLBACK);
    assert!(r.wait_entered(2));
    finish_rust(&mut r)
}

#[test]
fn video_sync_pause_matches_c() {
    let c = c_video_sync_pause();
    let rust = rust_video_sync_pause();
    assert_eq!(c, rust);
    assert_eq!(c.frames, 1);
}

#[test]
fn pause_wakes_a_producer_parked_in_video_sync() {
    let options = CoreOptions {
        video_sync: true,
        ..CoreOptions::default()
    };
    let shared = Arc::new(Shared {
        events: Mutex::new(Vec::new()),
        gate: Mutex::new(Gate::default()),
        gate_cond: Condvar::new(),
        frames: AtomicUsize::new(0),
        resets: AtomicUsize::new(0),
        run_entries: AtomicUsize::new(0),
    });
    let probe = Arc::new(AtomicBool::new(false));
    let mut core = FakeCore::new(Arc::clone(&shared), options);
    core.post_frame_at = 1;
    core.post_frame_probe = Some(Arc::clone(&probe));
    let thread = CoreThread::new(
        Box::new(core),
        Arc::new(RecordingLogger(Arc::clone(&shared))),
    );
    thread.set_hooks(Box::new(Recorder(Arc::clone(&shared))));

    assert!(thread.start());
    wait_until(
        || probe.load(Ordering::SeqCst),
        "core to park in post_frame",
    );
    // Let the producer settle in its condition wait before pausing.
    thread::sleep(Duration::from_millis(20));

    let worker = thread.clone();
    let pause = thread::spawn(move || worker.pause());
    join_timeout(pause, "pause with a parked video producer");
    assert_eq!(thread.state(), State::Paused);

    thread.unpause();
    wait_until(|| thread.state() == State::Running, "resume");
    thread.end();
    shared.stop_gate();
    thread.join();
}
