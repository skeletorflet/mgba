//! Machine-side seam for serial drivers that own their platform I/O.
//!
//! `gba-sio` owns the register state machine, and `sio-drivers` owns the protocol state
//! machines. The Dolphin and Game Boy Player drivers additionally need the machine: the
//! scheduler deadline for their own timing event, the SIO page of `memory.io` (the Joybus
//! registers they read and write) and `GBARaiseIRQ`. A driver is installed inside the serial
//! unit, so it cannot borrow [`crate::GbaSystem`] directly; the board therefore mirrors the
//! clock and the SIO page into a shared host around every serial-unit call, and applies what the
//! driver changed afterwards.
//!
//! The shared block lives in the host ([`SerialDriverHost`] is implemented by a frontend type
//! next to the sockets or the platform input); this module only defines the snapshot and the
//! effects. It is the same pattern [`sio_drivers::link::GbaLinkHost`] uses for the lockstep
//! peer.

use std::cell::RefCell;
use std::rc::Rc;

/// A host shared between the board and a driver.
pub type SerialDriverHandle = Rc<RefCell<dyn SerialDriverHost>>;

/// The machine state handed to a driver before it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerialSnapshot<'a> {
    /// `mTimingCurrentTime`.
    pub time: i32,
    /// The SIO page of `memory.io` (`0x100` halfwords).
    pub io: &'a [u16],
}

/// What a driver changed while it ran.
///
/// Every field is optional or a delta: the board applies only what is present, so the serial
/// unit's own register writes during the same call are preserved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SerialEffects {
    /// `(memory.io index, value)` stores the driver performed.
    pub io: Vec<(usize, u16)>,
    /// `driver->event.when`; `Some(None)` deschedules the event.
    pub driver_event_at: Option<Option<i32>>,
    /// `GBARaiseIRQ(GBA_IRQ_SIO, ...)` was requested.
    pub irq: bool,
    /// `gba->lastRumble`, when the driver updated it.
    pub last_rumble: Option<i32>,
}

/// The platform side of an externally owned serial driver.
///
/// `enter` is called before the serial unit or the driver's own timing event runs, `leave`
/// afterwards. Both calls happen while the serial unit is taken out of the machine, so an
/// implementation must not reach back into the board.
pub trait SerialDriverHost {
    /// Copies the current clock and SIO page into the host and clears the change set.
    fn enter(&mut self, snapshot: SerialSnapshot<'_>);

    /// Collects the changes the driver made.
    fn leave(&mut self) -> SerialEffects;
}
