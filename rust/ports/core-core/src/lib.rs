#![forbid(unsafe_code)]
//! Rust port of mGBA's generic core helpers, from `src/core/core.c` and
//! `include/mgba/core/core.h`.
//!
//! [`Core`] is the part of the C function-pointer table this unit drives: configuration,
//! memory blocks, registers, timing, savestates and ROM/save loading. A concrete GBA or GB
//! core implements it; everything in this crate is the platform-independent logic the C file
//! implements on top of the table.
//!
//! [`CoreRegistry`] is the dispatch seam behind `mCoreFindVF`, `mCoreIsCompatible`,
//! `mCoreCreate` and `mCoreFind`. The C build has two compile-time filters (`GBAIsROM` /
//! `GBACoreCreate` and `GBIsROM` / `GBCoreCreate`); the port keeps the same ordered table, but
//! the frontend registers its cores instead of the table being baked in, so this crate does
//! not need to link the emulator cores.
//!
//! Compile-time seams, matching the C build the oracle uses:
//!
//! - `MINIMAL_CORE` is defined, so `mCoreFindVF` has no video-logger fallback.
//! - `ENABLE_VFS` and `ENABLE_VFS_FILE` are defined but `ENABLE_DIRECTORIES` is not, so
//!   `mCoreFind` opens plain files (not archives) and `mCoreLoadFile`/`mCorePreloadFile` open
//!   the path directly instead of going through a directory set. The `mDirectorySetMapOptions`
//!   branch of `mCoreLoadForeignConfig` and the autoload/state/screenshot-by-directory helpers
//!   are therefore not compiled, exactly as in the oracle.
//! - `USE_PNG` is undefined, so [`take_screenshot_vf`] is the C `#else` arm: it reports failure
//!   without touching the file (the same choice the `serialize` port documents).
//! - `USE_ELF` is undefined, so `mCoreLoadELF`/`mCoreLoadELFSymbols` are not part of this port.
//!
//! [`save_state_named`] and [`load_state_named`] use the `serialize` crate's `CoreState`
//! boundary. Its documented seam applies: the savedata, cheat, RTC and PNG-payload consumers
//! the C functions reach through other core entry points are not part of `CoreState`.

mod core;
mod dispatch;

pub use core::{
    Core, CoreMemoryBlock, CoreRegisterInfo, Platform, RegisterType, RtcSourceState,
    calculate_framerate_ratio, get_memory_block, get_memory_block_info, get_memory_block_masked,
    get_register_info, init_config, load_config, load_file, load_foreign_config, load_save_file,
    load_state_named, preload_file, preload_vf, save_state_named, set_rtc, take_screenshot_vf,
};
pub use dispatch::{CoreFilter, CoreRegistry};
pub use serialize::{
    SAVESTATE_ALL, SAVESTATE_CHEATS, SAVESTATE_METADATA, SAVESTATE_RTC, SAVESTATE_SAVEDATA,
    SAVESTATE_SCREENSHOT, StateExtdata,
};

/// `mCORE_MEMORY_READ`.
pub const M_CORE_MEMORY_READ: u32 = 0x01;
/// `mCORE_MEMORY_WRITE`.
pub const M_CORE_MEMORY_WRITE: u32 = 0x02;
/// `mCORE_MEMORY_RW`.
pub const M_CORE_MEMORY_RW: u32 = 0x03;
/// `mCORE_MEMORY_WORM`.
pub const M_CORE_MEMORY_WORM: u32 = 0x04;
/// `mCORE_MEMORY_MAPPED`.
pub const M_CORE_MEMORY_MAPPED: u32 = 0x10;
/// `mCORE_MEMORY_VIRTUAL`.
pub const M_CORE_MEMORY_VIRTUAL: u32 = 0x20;
