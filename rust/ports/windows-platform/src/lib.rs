#![cfg(windows)]
#![deny(unsafe_code)]
//! Rust port of mGBA's Windows platform layer:
//!
//! * [`Dir`], [`File`] and [`OpenMode`]: the directory backend from
//!   `src/platform/windows/vfs-w32.c` (`VDirOpen`, `VDirCreate`, enumeration,
//!   open/delete child entries) and the `VFile` operations it returns (`open`, `seek`,
//!   `read`, `write`, `size`, `truncate`, `map`/`unmap`, `sync`).
//! * [`AnonymousMemory`]: `anonymousMemoryMap`/`mappedMemoryFree` from
//!   `src/platform/windows/memory.c`, expressed as an owned zero-filled allocation.
//!
//! Directory enumeration uses `FindFirstFileW`/`FindNextFileW` so the order and the `..`
//! entry match the C backend; everything else uses `std::fs`. The integration tests compile
//! the C originals into an oracle and compare results and file contents.

mod memory;
mod vfs;
#[allow(unsafe_code)]
mod windows;

pub use memory::AnonymousMemory;
pub use vfs::{Dir, DirEntry, EntryKind, File, OpenMode, Stat, Whence, create_dir, rename, stat};
