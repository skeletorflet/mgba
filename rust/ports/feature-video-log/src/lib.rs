#![forbid(unsafe_code)]
//! Rust port of mGBA's video log recorder/player (`src/feature/video-logger.c`) and the video
//! backend geometry helpers (`src/feature/video-backend.c`).
//!
//! A video log is a deterministic recording of everything a renderer is told: register,
//! palette, OAM and VRAM writes, scanline/range draws, whole frames and opaque buffer writes.
//! [`LogContext`] owns the file layout and the per-channel buffers; [`Logger`] turns renderer
//! activity into packets and replays packets back into a [`PacketSink`].
//!
//! # File format
//!
//! All integers are little-endian:
//!
//! ```text
//! mVideoLogHeader  { "mVL\0"; u32 flags; u32 platform; u32 nChannels }
//! mVLBlockHeader   { u32 blockType; u32 length; u32 channelId; u32 flags }
//! ```
//!
//! The header is followed by an optional initial-state block (`blockType` 1, zlib-compressed
//! when `flags` says so), one channel header block (`blockType` 2) per channel, any number of
//! data blocks (`blockType` 3, compressed or not), and the footer (`0x784C566D`). There is no
//! explicit version number; [`is_compatible`] identifies a log by its magic and platform.
//!
//! # Seams
//!
//! - [`mgba_util::vfs::VFile`] replaces `struct VFile` for the backing store, like the other
//!   ports in this repository.
//! - [`Core`] replaces the `mCore` entry points the container calls: `platform`, `stateSize`,
//!   `mCoreSaveStateNamed`/`mCoreLoadStateNamed` and `startVideoLog`/`endVideoLog`.
//! - [`PacketSink`] replaces the C `parsePacket` callback. The logger's `vramBlock` callback
//!   becomes the `vram` argument of [`Logger::draw_scanline`]/[`Logger::draw_range`], since
//!   the recordings only need its bytes.
//! - [`VideoBackend`] replaces `struct VideoBackend`'s function table.
//!
//! Compression is delegated to `flate2`'s zlib backend. The oracle and the port therefore
//! call the same zlib implementation, which is what makes the compressed byte layout
//! comparable; the differential tests check the recorded files byte for byte.
//!
//! # Deliberate omissions
//!
//! - The `mVideoLogger` hooks `init`/`deinit`/`reset` become [`Logger::renderer_init`],
//!   [`Logger::renderer_deinit`] and [`Logger::renderer_reset`]; there is no owner callback to
//!   invoke. `lock`/`unlock`/`wait`/`wake`/`postEvent`/`handleEvent` belong to the threaded
//!   player and are not reached by this unit.
//! - `oamDirtyBitmap` is allocated and cleared by the C original but never read; it is not
//!   represented.
//! - `mVideoLogCoreFind` needs the GBA/GB core factories. Rather than depend on those crates,
//!   [`core_find`] takes the factory from the caller.

mod backend;
mod context;
mod logger;

pub use backend::{
    Rectangle, VIDEO_LAYER_OVERLAY_COUNT, VideoBackend, VideoLayer, WHandle, get_frame,
    get_frame_size, recenter,
};
pub use context::{
    BLOCK_CHANNEL_HEADER, BLOCK_DATA, BLOCK_FOOTER, BLOCK_INITIAL_STATE, BUFFER_BASE_SIZE, Core,
    FLAG_BLOCK_COMPRESSED, FLAG_HAS_INITIAL_STATE, InjectionPoint, LogContext, MAGIC,
    MAX_BLOCK_SIZE, MAX_CHANNELS, Platform, core_find, is_compatible,
};
pub use logger::{DirtyInfo, DirtyType, Event, Logger, PacketSink};
