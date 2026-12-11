//! The threaded video logger proxy from `src/feature/thread-proxy.c`.
//!
//! [`ThreadProxy`] is the logger a renderer writes to in threaded mode. It owns a byte queue
//! (`RingFIFO`, `0x40000` bytes), a worker thread that drains it into a [`PacketSink`], and the
//! C state machine's two condition variables:
//!
//! ```text
//! IDLE --wake--> BUSY --run/event--> IDLE
//!                    \--corrupted packet--> STOPPED --wait/recover--> IDLE
//! ```
//!
//! The producer side mirrors the C logger hooks one for one: [`ThreadProxy::write_data`]
//! (blocking when the queue is full), [`ThreadProxy::wait`] (drain before reusing pixels),
//! [`ThreadProxy::wake`], [`ThreadProxy::post_event`] (synchronous event handoff),
//! [`ThreadProxy::reset`] and the non-recursive [`ThreadProxy::lock`] renderer gate.
//!
//! A packet is the C 16-byte little-endian `struct mVideoLoggerDirtyInfo`. The worker applies
//! `mVideoLoggerRendererRun`'s type dispatch: a `DIRTY_DUMMY` or unknown type marks the thread
//! stopped with a corrupted queue; a [`PacketSink::parse_packet`] returning false stops the
//! current run early (the C GBA renderer does this for `DIRTY_FLUSH`) but keeps the thread
//! alive. Payloads are read by the sink from the same queue through [`PacketSource`].

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use feature_video_log::{DirtyInfo, DirtyType, Event};
use mgba_util::ring_fifo::RingFifo;

/// `RingFIFOInit(&proxyRenderer->dirtyQueue, 0x40000)`.
pub const DIRTY_QUEUE_CAPACITY: usize = 0x40000;
/// `sizeof(struct mVideoLoggerDirtyInfo)`.
pub const PACKET_SIZE: usize = 16;

/// `enum mVideoThreadProxyState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum ThreadState {
    /// `PROXY_THREAD_STOPPED`.
    Stopped = 0,
    /// `PROXY_THREAD_IDLE`.
    Idle = 1,
    /// `PROXY_THREAD_BUSY`.
    Busy = 2,
}

/// The `parsePacket`/`handleEvent` callbacks of `struct mVideoLogger`.
///
/// `parse_packet` receives the same logger the C callback reaches through `logger->context`
/// as this object. Packet payloads (VRAM blocks, buffer writes) are consumed with
/// [`PacketSource::read`], exactly like `logger->readData` inside `_parsePacket`.
pub trait PacketSink: Send {
    /// `parsePacket`; returning false ends the current run without stopping the worker.
    fn parse_packet(&mut self, packet: &DirtyInfo, source: &mut dyn PacketSource) -> bool;

    /// `handleEvent`; the C hook is invoked synchronously by [`ThreadProxy::post_event`].
    fn handle_event(&mut self, _event: Event) {}
}

/// `logger->readData` for the sink: reads packet payload from the dirty queue.
pub trait PacketSource {
    /// Reads exactly `data.len()` bytes; blocking mode waits for the consumer to be woken.
    fn read(&mut self, data: &mut [u8], block: bool) -> bool;
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // C mutexes have no poisoning; a panic in a sink must not turn later logger calls into
    // another panic.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wait<'a, T>(cond: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    cond.wait(guard).unwrap_or_else(PoisonError::into_inner)
}

/// The fields C keeps directly in `struct mVideoThreadProxy`.
struct Shared {
    queue: RingFifo,
    state: ThreadState,
    event: Event,
}

/// The `dirtyQueue` plus the two condition variables of `struct mVideoThreadProxy`.
struct Sync {
    shared: Mutex<Shared>,
    from_thread: Condvar,
    to_thread: Condvar,
}

impl Sync {
    fn new(capacity: usize) -> Self {
        Self {
            shared: Mutex::new(Shared {
                queue: RingFifo::new(capacity),
                state: ThreadState::Idle,
                event: Event::None,
            }),
            from_thread: Condvar::new(),
            to_thread: Condvar::new(),
        }
    }

    /// `_writeData`: writes the whole slice, blocking while the queue is full.
    ///
    /// The stopped check only happens after a failed write, as in C: a stopped worker still
    /// accepts a packet that fits.
    fn write_data(&self, data: &[u8]) -> bool {
        let mut shared = lock(&self.shared);
        loop {
            if shared.queue.write(data) != 0 {
                return true;
            }
            if shared.state == ThreadState::Stopped {
                return false;
            }
            self.to_thread.notify_all();
            shared = wait(&self.from_thread, shared);
        }
    }

    /// `_readData`: reads exactly `out.len()` bytes, waiting while blocking and empty.
    fn read_data(&self, out: &mut [u8], block: bool) -> bool {
        let mut shared = lock(&self.shared);
        loop {
            if shared.queue.read(out) != 0 {
                return true;
            }
            if !block {
                return false;
            }
            self.from_thread.notify_all();
            shared = wait(&self.to_thread, shared);
        }
    }

    /// `_wait`: block until the consumer has drained the queue.
    fn wait_until_empty(&self) {
        let mut shared = lock(&self.shared);
        while shared.queue.size() != 0 {
            self.to_thread.notify_all();
            shared = wait(&self.from_thread, shared);
        }
    }

    /// `_wake`: the renderer wakes the worker every 16 scanlines.
    fn wake(&self, y: i32) {
        if (y & 15) == 15 {
            self.to_thread.notify_all();
        }
    }

    /// `_postEvent`: hands one event to the worker and waits until it has been handled.
    fn post_event(&self, event: Event) {
        let mut shared = lock(&self.shared);
        shared.event = event;
        while shared.event != Event::None {
            self.to_thread.notify_all();
            shared = wait(&self.from_thread, shared);
        }
    }

    /// `mVideoThreadProxyReset`: waits out a busy worker, then drops everything queued.
    fn reset(&self) {
        let mut shared = lock(&self.shared);
        while shared.state == ThreadState::Busy {
            self.to_thread.notify_all();
            shared = wait(&self.from_thread, shared);
        }
        shared.queue.clear();
    }

    fn state(&self) -> ThreadState {
        lock(&self.shared).state
    }
}

/// `mVideoLogger`'s readData for the packet sink.
struct Source<'a> {
    sync: &'a Sync,
}

impl PacketSource for Source<'_> {
    fn read(&mut self, data: &mut [u8], block: bool) -> bool {
        self.sync.read_data(data, block)
    }
}

/// `mVideoLoggerRendererRun` for a logger with no attached log channel: drain packets until the
/// queue is empty (or a sink stops the run), returning false only for a corrupted queue.
fn run_packets(sync: &Sync, sink: &mut dyn PacketSink) -> bool {
    let mut raw = [0u8; PACKET_SIZE];
    loop {
        if !sync.read_data(&mut raw, false) {
            return true;
        }
        let Some(packet) = DirtyInfo::from_bytes(&raw) else {
            return false;
        };
        if packet.kind == DirtyType::Dummy {
            // The C switch has no case for DIRTY_DUMMY and returns false.
            return false;
        }
        let mut source = Source { sync };
        if !sink.parse_packet(&packet, &mut source) {
            return true;
        }
    }
}

/// `_proxyThread`.
fn worker(sync: Arc<Sync>, sink: Arc<Mutex<Box<dyn PacketSink>>>) {
    let mut shared = lock(&sync.shared);
    sync.from_thread.notify_all();
    while shared.state != ThreadState::Stopped {
        shared = wait(&sync.to_thread, shared);
        if shared.state == ThreadState::Stopped {
            break;
        }
        shared.state = ThreadState::Busy;
        if shared.event != Event::None {
            let event = shared.event;
            {
                let mut sink = lock(&sink);
                sink.handle_event(event);
            }
            shared.event = Event::None;
            sync.from_thread.notify_all();
            shared.state = ThreadState::Idle;
        } else {
            drop(shared);
            let ok = {
                let mut sink = lock(&sink);
                run_packets(&sync, &mut **sink)
            };
            shared = lock(&sync.shared);
            if !ok {
                // FIFO was corrupted.
                shared.state = ThreadState::Stopped;
            }
            sync.from_thread.notify_all();
            if shared.state != ThreadState::Stopped {
                shared.state = ThreadState::Idle;
            }
        }
    }
}

/// The `lock`/`unlock` renderer gate of the C logger.
///
/// It is the same mutex the worker uses for its state changes, so holding it keeps the worker
/// out of the renderer. `std` mutexes are not recursive and the corresponding C use is a
/// non-recursive `MutexLock`/`MutexUnlock` pair; do not call [`ThreadProxy::post_event`] while
/// holding this guard.
pub struct ProxyLock<'a> {
    _guard: MutexGuard<'a, Shared>,
}

/// `struct mVideoThreadProxy`, created already started.
pub struct ThreadProxy {
    sync: Arc<Sync>,
    sink: Arc<Mutex<Box<dyn PacketSink>>>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl ThreadProxy {
    /// `mVideoThreadProxyCreate` plus `mVideoThreadProxyInit`: creates the queue, starts the
    /// worker, and installs `sink` as the logger's playback side.
    pub fn new(sink: impl PacketSink + 'static) -> Self {
        let proxy = Self {
            sync: Arc::new(Sync::new(DIRTY_QUEUE_CAPACITY)),
            sink: Arc::new(Mutex::new(Box::new(sink))),
            worker: Mutex::new(None),
        };
        proxy.spawn_worker();
        proxy
    }

    fn spawn_worker(&self) {
        let sync = Arc::clone(&self.sync);
        let sink = Arc::clone(&self.sink);
        let handle = thread::Builder::new()
            .name("Proxy Rendering".to_owned())
            .spawn(move || worker(sync, sink))
            .expect("spawn proxy rendering thread");
        *lock(&self.worker) = Some(handle);
    }

    /// `logger->writeData`.
    pub fn write_data(&self, data: &[u8]) -> bool {
        self.sync.write_data(data)
    }

    /// `logger->readData`.
    pub fn read_data(&self, out: &mut [u8], block: bool) -> bool {
        self.sync.read_data(out, block)
    }

    /// `logger->wait`: waits for the worker to consume everything queued.
    ///
    /// Like the C hook, a stopped worker is recovered first; recovery clears the queue and
    /// restarts the thread, and this call then returns without draining.
    pub fn wait(&self) {
        if self.sync.state() == ThreadState::Stopped {
            self.recover();
            return;
        }
        self.sync.wait_until_empty();
    }

    /// `logger->wake`: wakes the worker on the last scanline of each 16-line band.
    pub fn wake(&self, y: i32) {
        self.sync.wake(y);
    }

    /// `logger->postEvent`.
    pub fn post_event(&self, event: Event) {
        self.sync.post_event(event);
    }

    /// `mVideoThreadProxyReset`: discards queued packets once the worker is idle.
    pub fn reset(&self) {
        self.sync.reset();
    }

    /// `logger->lock`.
    pub fn lock(&self) -> ProxyLock<'_> {
        ProxyLock {
            _guard: lock(&self.sync.shared),
        }
    }

    /// The current `threadState`.
    #[must_use]
    pub fn state(&self) -> ThreadState {
        self.sync.state()
    }

    /// `mVideoThreadProxyDeinit` (idempotent): stops and joins the worker.
    ///
    /// After this the queue has no consumer, so [`ThreadProxy::write_data`] only works until
    /// the queue fills up.
    pub fn deinit(&self) {
        {
            let mut shared = lock(&self.sync.shared);
            while shared.state == ThreadState::Busy {
                self.sync.to_thread.notify_all();
                shared = wait(&self.sync.from_thread, shared);
            }
            shared.state = ThreadState::Stopped;
            self.sync.to_thread.notify_all();
        }
        if let Some(handle) = lock(&self.worker).take() {
            let _ = handle.join();
        }
    }

    /// `_proxyThreadRecover`: restarts a worker stopped by a corrupted queue.
    fn recover(&self) {
        if self.sync.state() != ThreadState::Stopped {
            return;
        }
        // Only the thread that takes the handle performs the restart; a concurrent recovery
        // finds `None` and returns, leaving the restarted worker to wake it.
        let Some(handle) = lock(&self.worker).take() else {
            return;
        };
        let _ = handle.join();
        {
            let mut shared = lock(&self.sync.shared);
            if shared.state != ThreadState::Stopped {
                // Another recovery already restarted the worker.
                return;
            }
            shared.queue.clear();
            shared.state = ThreadState::Idle;
        }
        self.spawn_worker();
    }
}

impl Drop for ThreadProxy {
    fn drop(&mut self) {
        self.deinit();
    }
}
