#![forbid(unsafe_code)]
//! Rust port of mGBA's GB core facade, from `src/gb/core.c`.
//!
//! [`GbCore`] is the Rust `struct mCore` for the Game Boy: it owns the machine
//! ([`gb_machine::GbMachine`]), the configuration copy, the renderer-facing state, the core
//! callbacks, the ROM/BIOS/save file handles and the `mCoreOptions`. Its methods mirror the C
//! entry points one-for-one; the documentation on each method names the C function it replaces.
//!
//! The ported units are wired in, not reimplemented:
//!
//! | Machine part | Crate / type |
//! | --- | --- |
//! | machine, cart, save and frame orchestration | [`gb_machine::GbMachine`] |
//! | savestate size reference | [`gb_serialize`] |
//! | cartridge overrides | [`gb_overrides`] |
//! | configuration | [`core_config::CoreConfig`] |
//! | checksums | [`mgba_util::md5`], [`mgba_util::sha1`], [`gb_machine::crc32`] |
//! | patch loading | [`patch`] via [`crate::patch`] |
//!
//! ### Seams
//!
//! * [`File`] replaces `struct VFile` for ROM/BIOS/save/patch input.
//! * [`Platform`] supplies `VFileOpen` and the configuration directory.
//! * [`Sync`] replaces `struct mCoreSync`.
//! * [`AvStream`] replaces `struct mAVStream`.
//! * [`Debugger`]/[`DebuggerPlatform`] cover the optional debugger back-end.
//! * [`state`] encodes the ported machine snapshot for save/load state.
//!
//! ### Deliberate omissions
//!
//! The video-log proxy renderer (`GBVideoProxyRenderer`) and `GBVideoLogPlayerCreate` are a
//! `MINIMAL_CORE` configuration of the C frontend; [`GbCore::start_video_log`] records the
//! calls. `ENABLE_DEBUGGERS` is out of scope. The SM83 hotplug component path used by the cheat
//! device and debugger is not modelled by the machine crate; the devices themselves are.
//! The savestate byte layout is the machine snapshot, not the C `GBSerializedState` layout.

pub mod config;
mod core;
pub mod patch;
pub mod renderer;
pub mod state;

pub use config::{CoreConfig, CoreOptions};
pub use core::{
    ChannelInfo, ChecksumType, Color, Debugger, DebuggerPlatform, ExtraState, FsPlatform,
    GB_AUDIO_SAMPLE_RATE, GB_BASE_HRAM, GB_BASE_OAM, GB_FRAME_CYCLES, GB_REGION_CART_BANK0,
    GB_REGION_EXTERNAL_RAM, GB_REGION_VRAM, GB_REGION_WORKING_RAM_BANK0, GB_SIZE_CART_BANK0,
    GB_SIZE_EXTERNAL_RAM, GB_SIZE_HRAM, GB_SIZE_IO, GB_SIZE_OAM, GB_SIZE_VRAM_BANK0,
    GB_SIZE_WORKING_RAM_BANK0, GbCore, EXTDATA_SUBSYSTEM_START, MemoryBlock, MemoryBlockFlags, Platform, PlatformKind,
    RegisterInfo, RegisterKind, ScreenRegion, StateExtdata, CGB_SM83_FREQUENCY,
    DMG_SM83_FREQUENCY, PERIPH_IMAGE_SOURCE, PERIPH_ROTATION, PERIPH_RUMBLE,
    SGB_SM83_FREQUENCY,
};
pub use gb_machine::vfs::MemoryFile;
pub use gb_machine::{
    AvStream, CoreCallbacks, File, GameInfo, GbMachine, GbModel, GbSystem, Rumble, SeekWhence, Sync,
};
pub use gb_overrides::Override;
pub use state::{C_STATE_SIZE, STATE_SIZE};

/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: u32 = renderer::GB_VIDEO_HORIZONTAL_PIXELS;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: u32 = renderer::GB_VIDEO_VERTICAL_PIXELS;
/// `GB_MODEL_DMG`.
pub const GB_MODEL_DMG: u8 = 0x00;
/// `GB_MODEL_SGB`.
pub const GB_MODEL_SGB: u8 = 0x20;
/// `GB_MODEL_MGB`.
pub const GB_MODEL_MGB: u8 = 0x40;
/// `GB_MODEL_SGB2`.
pub const GB_MODEL_SGB2: u8 = 0x60;
/// `GB_MODEL_CGB`.
pub const GB_MODEL_CGB: u8 = 0x80;
/// `GB_MODEL_SCGB`.
pub const GB_MODEL_SCGB: u8 = 0xA0;
/// `GB_MODEL_AGB`.
pub const GB_MODEL_AGB: u8 = 0xC0;
