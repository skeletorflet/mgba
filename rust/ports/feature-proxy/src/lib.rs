#![forbid(unsafe_code)]
//! Rust port of mGBA's video proxy units: the video backend command queue
//! (`src/feature/proxy-backend.c`) and the threaded video logger proxy
//! (`src/feature/thread-proxy.c`).
//!
//! Neither C unit converts colours, blits or buffers pixels itself. They move opaque commands
//! and dirty-log packets between threads:
//!
//! - [`ProxyBackend`] owns a [`feature_video_log::VideoBackend`] on the renderer thread.
//!   [`ProxyHandle`] is the cloneable producer side; it implements the same trait and records
//!   every call as a command. Layer geometry, image sizes, context resizes, swap/clear and the
//!   opaque window/image handles therefore reach the backend unchanged and in order.
//! - [`ThreadProxy`] is the logger side of the threaded renderer. Renderer code writes 16-byte
//!   [`feature_video_log::DirtyInfo`] packets into a byte queue; a worker thread hands them to a
//!   [`PacketSink`] in order, stopping the logger on `DIRTY_DUMMY` or an unknown packet type,
//!   just like `mVideoLoggerRendererRun`.
//!
//! # Seams
//!
//! - The C `struct VideoBackend*` is a generic parameter on [`ProxyBackend`]; the C function
//!   pointers live in [`feature_video_log::VideoBackend`].
//! - `wakeupCb`/`context` become an [`Arc`] closure set with
//!   [`ProxyHandle::set_wakeup`].
//! - `struct mVideoLogger`'s `parsePacket`/`handleEvent` become [`PacketSink`]. Payload reads
//!   (`readData`) are passed to the sink as a [`PacketSource`], so VRAM and buffer payloads are
//!   consumed from the same queue as the C `parsePacket` callback does.
//! - `pthread`/Windows threads become [`std::thread`]; `Mutex`/`Condition` become
//!   [`std::sync::Mutex`]/[`std::sync::Condvar`].
//! - Window and image handles stay opaque. The C proxy copies `WHandle`/`const void*` values
//!   through the command queue; the Rust queue stores their addresses, and [`VideoBackend`]
//!   keeps the pointer types.
//!
//! # Deliberate differences
//!
//! - `mVideoProxyBackendReadIn` with `block` set spins while holding the input mutex, so no
//!   producer can add the command it is waiting for: the C blocking call cannot make progress.
//!   [`ProxyBackend::run`] waits on the queue's condvar instead, which is the intended blocking
//!   behaviour. The non-blocking form used by every real consumer is identical.
//! - `mVideoProxyBackendWriteOut` also spins instead of waiting when the reply queue is full;
//!   the port waits for a free slot, so a producer can always make progress.
//! - `mVideoThreadProxy` stores the thread handle in a mutex because `wait` can restart the
//!   worker after a corrupted packet without an external owner to hand it a new one.
//!
//! The queue buffers keep the C capacities: the command queues are `0x80` 16-byte union slots
//! (2048 bytes) and the dirty packet queue is `0x40000` bytes, all with `RingFIFO`'s spare-byte
//! rule. A queue is never written partially.

mod backend;
mod thread;

use std::sync::Arc;

pub use feature_video_log::{
    DirtyInfo, DirtyType, Event, Rectangle, VideoBackend, VideoLayer, WHandle,
};

pub use backend::{
    COMMAND_QUEUE_BYTES, CommandType, ProxyBackend, ProxyHandle, REPLY_QUEUE_BYTES,
    command_is_blocking,
};
pub use thread::{
    DIRTY_QUEUE_CAPACITY, PACKET_SIZE, PacketSink, PacketSource, ThreadProxy, ThreadState,
};

/// `wakeupCb` and its `context`: called after a command is queued.
pub type Wakeup = Arc<dyn Fn() + Send + Sync>;
