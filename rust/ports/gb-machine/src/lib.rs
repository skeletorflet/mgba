#![forbid(unsafe_code)]
//! Rust port of mGBA's GB machine orchestration, `src/gb/gb.c`.
//!
//! [`GbMachine`] is the Rust `struct GB` + `struct SM83Core` pair: [`GbSystem`] holds the
//! machine state `gb.c` owns (cartridge and save files, boot ROM mapping, model detection,
//! frame callbacks, key source, SGB state and the coordinator events), and the CPU crate drives
//! it through the [`sm83`] memory/interrupt seams.
//!
//! The ported units are wired in, not reimplemented:
//!
//! | Machine part | Crate / type |
//! | --- | --- |
//! | instruction/data bus | [`gb_memory::Memory`] over [`GbSystem`] |
//! | I/O register block | [`gb_io::Io`] via [`gb_io::IoHost`] |
//! | cartridge mapper | [`gb_mbc::Mbc`] via [`gb_mbc::MbcHost`] |
//! | timer | [`gb_peripherals::timer::Timer`] |
//! | serial | [`gb_peripherals::sio::Sio`] |
//! | video timing | [`gb_video::Video`] |
//! | PSG audio | [`gb_audio::Audio`] |
//! | CPU | [`sm83::Sm83`] |
//!
//! ### Seams
//!
//! `gb.c` reaches the frontend through `struct VFile`, `struct mAVStream`, `struct mCoreSync`
//! and the platform services. Those are traits here:
//!
//! - [`File`] replaces `struct VFile` for ROM/BIOS/save input ([`vfs`]);
//! - [`AvStream`] replaces `struct mAVStream`;
//! - [`Sync`] replaces `struct mCoreSync`;
//! - [`Platform`] is the platform service seam;
//! - [`Renderer`] extends [`gb_video::VideoRenderer`] with `getPixels`.
//!
//! The scheduler is one clock: every unit keeps its own deadline and [`GbSystem::advance_units`]
//! fires the globally earliest event first, in `(when, priority)` order, exactly like
//! `mTimingTick`.
//!
//! ### Deliberate omissions
//!
//! mGBA's logging (`mLOG`) is excluded from the port pattern. The debugger hotplug path in
//! `GBIllegal` (`ENABLE_DEBUGGERS`) and the cheat-device refresh in `GBFrameEnded` have no
//! ported back-end in this crate; the callback counters record the invocations so a host can
//! observe them.

mod cpu;
mod host;
mod state;
pub mod system;
pub mod vfs;

pub use cpu::{GbMachine, SharedSystem as CpuSharedSystem};
pub use state::{GbState, StateError};
pub use system::{
    AvStream, CGB_BIOS_HRAM, CGB_SM83_FREQUENCY, CameraFrame, CoreCallbacks, DMG_SM83_FREQUENCY,
    GB_AUDIO_AGB, GB_AUDIO_CGB, GB_AUDIO_DMG, GB_COMPONENT_MAGIC, GB_IRQ_KEYPAD, GB_IRQ_LCDSTAT,
    GB_IRQ_SIO, GB_IRQ_TIMER, GB_IRQ_VBLANK, GB_SIZE_CART_MAX, GB_TOTAL_LENGTH, GB_VECTOR_KEYPAD,
    GB_VECTOR_LCDSTAT, GB_VECTOR_SIO, GB_VECTOR_TIMER, GB_VECTOR_VBLANK, GameInfo, GbCartridge,
    GbSystem, GbxMetadata, KNOWN_HEADER, KNOWN_HEADER_SACHEN, Patch, Platform,
    REGISTERED_TRADEMARK, Renderer, RendererHandle, RendererProxy, Rumble, SGB_SM83_FREQUENCY,
    SharedSystem, Sync, crc32, model_to_name, name_to_model, shared_system, valid_models,
};
pub use vfs::{File, FsFile, MemoryFile, SeekWhence, read_all, read_at};

/// `enum GBMemoryBankControllerType`, re-exported from the mapper port.
pub use gb_mbc::MbcType;
/// `enum mColorFormat` and the image source's frame view, re-exported for camera hosts.
pub use gb_mbc::{CameraImage, ColorFormat};
/// `enum GBModel`, re-exported from the memory port.
pub use gb_memory::GbModel;
/// `struct GBTimer`, re-exported for state inspection.
pub use gb_peripherals::timer::Timer;
/// `struct GBSIOLockstep`, re-exported for link sessions.
pub use sio_drivers::gb_lockstep::GbLockstep;
/// The single-threaded `mLockstep` callbacks used by a GB link session.
pub use sio_drivers::link::GbLinkSync;
