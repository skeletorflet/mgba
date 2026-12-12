#![forbid(unsafe_code)]
//! Rust ports of mGBA's remaining portable platform C:
//!
//! * [`memory`]: `src/platform/posix/memory.c` (`anonymousMemoryMap` / `mappedMemoryFree`),
//!   re-expressed as a page-aligned, zero-filled owned allocation. Windows has no POSIX
//!   anonymous `mmap`, so the port always uses the portable backing and keeps the C contract.
//! * [`headless`]: `src/platform/headless-main.c`, including the `-S`/`-R`/`--script`
//!   subparser, register validation, shutdown/SWI hooks and exit-code mapping, over a
//!   [`headless::HeadlessCore`] trait.
//! * [`perf`]: `src/platform/test/perf-main.c`, including option validation, the frame/second
//!   limit, progress line, CSV/human reports and the `-D` TCP server, over
//!   [`perf::PerfCore`].
//! * [`fuzz`]: `src/platform/test/fuzz-main.c`, including savestate overlays and the
//!   frame/audio loop, over [`fuzz::FuzzCore`].
//! * [`tbl_fuzz`]: `src/platform/test/tbl-fuzz-main.c`, over [`tbl_fuzz::TblDecoder`]; the
//!   text codec itself lives in `src/util/text-codec.c` and is not duplicated.
//!
//! The drivers share the [`host::Host`] seams (standard streams, clock, interruption flag) so
//! tests can run every branch with fake cores. `build.rs` compiles the C original of
//! `src/platform/posix/memory.c` plus an oracle for `%g` formatting and the libc conversions
//! the option parsers mirror; the differential tests compare against them.

pub mod format;
pub mod fuzz;
pub mod headless;
pub mod host;
pub mod memory;
pub mod numbers;
pub mod perf;
pub mod tbl_fuzz;

pub use format::format_g;
pub use host::{Clock, Host, SystemClock};
pub use memory::{AnonymousMemory, PAGE_SIZE};

/// `enum mPlatform`, as far as the headless and fuzz drivers observe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    /// `mPLATFORM_GBA`.
    Gba,
    /// `mPLATFORM_GB`.
    Gb,
    /// Any other platform; `headless-main.c` rejects it and `fuzz-main.c` runs it untouched.
    Other,
}
