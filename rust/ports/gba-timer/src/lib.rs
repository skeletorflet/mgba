#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA timer unit, from `src/gba/timer.c`.
//!
//! [`Timers`] owns the four timer channels and the absolute event times that the C code stores
//! in `struct GBATimer::event`. [`TimerHost`] is the seam to the rest of the machine: the timer
//! counter registers (`TM0CNT_L`–`TM3CNT_L`), interrupt requests, and the host's cycle offset
//! (`mTiming::relativeCycles`).
//!
//! The C unit also feeds the audio FIFO when `gba->audio.enable` is set and a channel is bound
//! to the timer. That is playback state owned by the audio unit, not timer arithmetic, so it is
//! not part of this port; the oracle keeps audio disabled, as the differential tests do.
//!
//! Timing preserves the C ordering exactly:
//!
//! - A timer update first computes the cycle delta, shifted right by the prescaler, and aligns
//!   the time to the prescaler tick.
//! - The counter register is added, and while the result does not fit in 16 bits it subtracts
//!   `0x10000 - reload`; the remainder is written back.
//! - The next event is scheduled `(0x10000 - counter) << prescale` cycles after the aligned
//!   time, aligned again.
//! - After an overflow, a count-up timer is reloaded and a chained timer increments the next
//!   counter; if that counter wraps it recursively updates, raising its interrupt too.

mod flags;
mod scheduler;

pub use flags::Flags;
pub use scheduler::{GBA_IRQ_TIMER0, TIMER_COUNT, TimerHost, TimerRegister, TimerState, Timers};
