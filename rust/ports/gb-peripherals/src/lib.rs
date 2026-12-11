#![forbid(unsafe_code)]
//! Rust port of mGBA's GB peripheral units:
//!
//! - [`input`] mirrors `src/gb/input.c` (`GBInputInfo`);
//! - [`sio`] mirrors `src/gb/sio.c` (SB/SC, clock and transfer timing, SIO IRQ);
//! - [`timer`] mirrors `src/gb/timer.c` (DIV/TIMA/TMA/TAC, overflow, reload, IRQ);
//! - [`cheats`] exposes the GB GameShark/Game Genie/CodeBreaker parser and device from
//!   `src/gb/cheats.c`.
//!
//! Each unit is split from the machine behind a small host trait (`TimerHost`, `SioHost`,
//! `SioDriver`); the C `struct GB*` is never reconstructed. All external behavior the C code
//! observes — I/O registers, scheduler deadlines, callback order and interrupt requests — is
//! preserved and checked by the differential tests against the C originals.

pub mod cheats;
pub mod input;
pub mod sio;
pub mod timer;

pub use input::{GB_INPUT_INFO, GB_KEY_MAX, HatBindings, InputPlatformInfo};
pub use sio::{CYCLES_PER_TRANSFER, GB_IRQ_SIO, GB_REG_SB, GB_REG_SC, Sio, SioDriver, SioHost};
pub use timer::{
    GB_DMG_DIV_PERIOD, GB_IRQ_TIMER, GB_REG_DIV, GB_REG_TAC, GB_REG_TIMA, GB_REG_TMA,
    SerializedTimer, Timer, TimerHost,
};
