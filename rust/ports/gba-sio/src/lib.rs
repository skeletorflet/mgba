#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA serial I/O unit, from `src/gba/sio.c`.
//!
//! [`Sio`] reproduces the register state machine: mode selection from `RCNT`/`SIOCNT`, the
//! normal 8/32-bit, multiplayer and Joybus register semantics, transfer start and completion,
//! baud/clock cycle counts, interrupts and the driver callbacks.
//!
//! The two seams to the rest of the machine are:
//!
//! - [`SioHost`] for I/O words, the transfer-complete event schedule and interrupts.
//! - [`SioDriver`] for the `struct GBASIODriver` callbacks; optional callbacks return [`Option`]
//!   to represent the C null pointers.
//!
//! Not ported, because they live outside `sio.c`: the complete `mTimingEvent` node itself (the
//! host schedules it and calls [`Sio::finish`] when it fires) and the GBP player
//! (`src/gba/sio/gbp.c`), whose reset hook only detaches its own driver.

mod driver;
mod registers;
mod sio;

pub use driver::SioDriver;
pub use registers::{GBA_IRQ_SIO, MAX_GBAS, RCNT_INITIAL, SioMode, SioRegister};
pub use sio::{JoyCommand, Sio, SioHost, transfer_cycles};
