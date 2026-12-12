#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA core facade, from `src/gba/core.c`, plus the board lifecycle it
//! drives (`GBACreate`/`GBAReset` orchestration from `src/gba/gba.c`).
//!
//! [`GbaCore`] is the Rust `struct mCore` for the GBA: it owns the machine ([`GbaSystem`]), the
//! configuration copy, the renderer-facing state, the core callbacks, the ROM/BIOS/save file
//! handles and the `mCoreOptions`. Its methods mirror the C entry points one-for-one; the module
//! documentation on each method names the C function it replaces.
//!
//! [`GbaSystem`] is the ported `struct GBA`. It is assembled from the unit crates rather than
//! reimplementing them:
//!
//! | Machine part | Crate / type |
//! | --- | --- |
//! | instruction/data bus | [`gba_memory::Memory`] over [`SystemHost`] |
//! | I/O register block | [`gba_io::Io`] via [`gba_io::RegisterHost`] storage |
//! | video timing and cursor | [`gba_video::Video`] |
//! | PSG/FIFO audio | [`gba_audio::Audio`] |
//! | timers | [`gba_timer::Timers`] |
//! | DMA | [`gba_dma::Dma`] |
//! | serial I/O | [`gba_sio::Sio`] |
//! | save hardware | [`gba_savedata::SaveData`] |
//! | cartridge GPIO/RTC/matrix/unlicensed hardware | `gba_cart_hardware` |
//! | e-Reader cartridge | [`gba_ereader::Ereader`] |
//! | cartridge overrides | [`gba_overrides`] |
//! | savestates | [`gba_serialize`] |
//! | CPU frame and reset | [`arm_core::Arm`] |
//!
//! ### Seams
//!
//! `core.c` reaches the rest of the emulator through the C `mCore` virtual table and through
//! `struct GBA`. The pieces that have no ported owner yet are traits, so a host can substitute
//! them without touching this crate:
//!
//! * [`File`] replaces `struct VFile` for ROM/BIOS/save/patch input.
//! * [`Platform`] supplies the directory used for the automatic BIOS lookup.
//! * [`AvStream`] replaces `struct mAVStream`.
//! * [`Sync`] replaces `struct mCoreSync` (thread hand-off).
//! * [`VideoLogger`] replaces `struct mVideoLogger` for the proxy renderer.
//! * [`CpuExecutor`] is the instruction-execution seam: `core.c` only calls `ARMRunLoop`,
//!   `ARMRun` and `ARMReset`, which live in `gba.c`/`arm.c`; the board calls an attached
//!   executor, or advances the video/timer/IRQ clock deterministically when none is attached.
//! * [`Debugger`], [`DebuggerPlatform`] and [`CheatHost`] cover the optional debugger/cheat
//!   back-ends. The cheat device itself is the ported [`gba_cheats::GbaCheatDevice`].
//!
//! ### Deliberate omissions
//!
//! The GL renderer (`BUILD_GLES3`), threaded video (`mVideoThreadProxy`) and the video-log
//! player are build-time configurations of the C frontend rather than core behaviour. The
//! renderer image formats, software renderer output and video logger are represented by
//! [`renderer`] state and the [`VideoLogger`] seam. The debugger CLI, ELF loading and symbol
//! tables are not part of the GBA core; [`Debugger`] records the attach/detach calls.

mod board;
mod bus;
pub mod config;
mod core;
mod patch;
pub mod renderer;
pub mod serial;
mod state;
pub mod util;
pub mod vfs;

pub use board::{
    CpuExecutor, FrameEvent, GBA_ARM7TDMI_FREQUENCY, GBA_DEFAULT_LUMINANCE, GBA_IRQ_GAMEPAK,
    GBA_SIZE_BIOS, GBA_SIZE_EWRAM, GBA_SIZE_IWRAM, GBA_SIZE_OAM, GBA_SIZE_PALETTE_RAM,
    GBA_SIZE_ROM0, GBA_SIZE_VRAM, GameInfo, GbaSystem, LuminanceSource, PeripheralHandle,
    RotationSource, Rumble, SystemHost, is_bios, is_mb, is_rom,
};
pub use bus::BusMemory;
pub use config::{CoreConfig, CoreOptions};
pub use core::{
    AvStream, ChannelInfo, CheatHost, ChecksumType, CoreCallbacks, Debugger, DebuggerPlatform,
    ExtraState, FsPlatform, GbaCore, KeyCallback, MemoryBlock, MemoryBlockFlags, Platform,
    PlatformKind, RegisterInfo, RegisterKind, ScreenRegion, StateExtdata, Sync,
};
pub use gba_overrides::Override;
pub use patch::{IpsPatch, Patch, UpsPatch};
pub use renderer::{
    MemoryUpdate, RendererKind, RendererState, SoftwareRenderer, VideoMemory, VideoMemoryUpdates,
    VideoSink,
};
pub use state::{GbaStateView, StateError, deserialize_system, serialize_system};
pub use util::crc32;
pub use vfs::{File, MemoryFile, Seek, VecFile};

/// `GBA_VIDEO_HORIZONTAL_PIXELS`.
pub const GBA_VIDEO_HORIZONTAL_PIXELS: u32 = 240;
/// `GBA_VIDEO_VERTICAL_PIXELS`.
pub const GBA_VIDEO_VERTICAL_PIXELS: u32 = 160;
/// `VIDEO_TOTAL_LENGTH` (cycles per frame at 16.78 MHz).
pub const VIDEO_TOTAL_LENGTH: i32 = 280_896;
/// `VIDEO_HORIZONTAL_LENGTH`.
pub const VIDEO_HORIZONTAL_LENGTH: i32 = 1232;
/// `GBA_SIZE_ROM0` used by the header checks.
pub use board::GBA_SIZE_ROM0 as GBA_ROM_WINDOW;
/// `STATE_SIZE` of `struct GBASerializedState`.
pub const STATE_SIZE: usize = gba_serialize::STATE_SIZE;
