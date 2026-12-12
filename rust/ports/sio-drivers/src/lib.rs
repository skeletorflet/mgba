#![forbid(unsafe_code)]
// The driver host objects are single-threaded trait objects; adding `Send` would push that
// requirement onto every board implementation for no safety gain.
#![allow(clippy::arc_with_non_send_sync)]
//! Rust ports of mGBA's serial I/O drivers.
//!
//! | C original | here |
//! | --- | --- |
//! | `src/gba/sio/lockstep.c` | [`gba_lockstep`] |
//! | `src/gba/sio/dolphin.c` | [`gba_dolphin`] |
//! | `src/gba/sio/gbp.c` | [`gba_gbp`] |
//! | `src/gb/sio/lockstep.c` | [`gb_lockstep`] |
//! | `src/gb/sio/printer.c` | [`gb_printer`] |
//!
//! The drivers are split from the machine exactly like the units they plug into. A driver that
//! needs the machine (the lockstep coordinators, the GC link sockets and the Game Boy Player)
//! is given a host object when it is constructed; the host owns the scheduler, the I/O words
//! and the platform side effects. [`gba_lockstep::LockstepDriver`] and
//! [`gb_printer::Printer`] additionally implement the driver traits of their units, so they can
//! be installed with `gba_sio::Sio::set_driver` / `gb_peripherals::sio::Sio::set_driver`.
//!
//! ### Host wiring
//!
//! [`link::GbaLinkHost`] and [`link::GbLinkHost`] implement the lockstep host traits over a
//! shared block that a board mirrors around every serial-unit call. `gba-core` and `gb-machine`
//! do that mirroring, schedule the driver event next to the transfer-complete event and expose
//! `attach_lockstep`/`run_link_event`/`detach_lockstep`. [`link::GbLinkSync`] supplies the
//! single-threaded `mLockstep` sleep/wake callbacks the GB driver expects.
//!
//! The Dolphin, Game Boy Player and printer drivers reach their platform through the
//! `Host`/callback traits: a TCP socket pair for Dolphin, the GBP key/rumble/input plumbing and
//! a printer backend that consumes the decoded packets. `mgba-ui` implements those seams with a
//! non-blocking Dolphin client, a Game Boy Player host and a PNG printer consumer; the traits
//! keep the drivers usable from other frontends and testable against the C originals.

pub mod gba_dolphin;
pub mod gba_gbp;
pub mod gba_lockstep;
pub mod gb_lockstep;
pub mod gb_printer;
pub mod link;

pub use gba_lockstep::{
    Coordinator as GbaLockstepCoordinator, Event as GbaLockstepEvent, EventType as GbaLockstepEventType,
    Host as GbaLockstepHost, LockstepDriver as GbaLockstepDriver, MAX_LOCKSTEP_EVENTS,
};
pub use gb_printer::{
    COMMAND_DATA, COMMAND_INIT, COMMAND_PRINT, COMMAND_STATUS, PacketByte, Printer,
    STATUS_CHECKSUM_ERROR, STATUS_LOW_BATTERY, STATUS_PAPER_JAM, STATUS_PRINTING, STATUS_PRINT_REQ,
    STATUS_READY, STATUS_TEMPERATURE_ISSUE, STATUS_TIMEOUT,
};

use gba_sio::{Sio as GbaSio, SioDriver as GbaSioDriver};
use gb_peripherals::sio::{Sio as GbSio, SioDriver as GbSioDriver};

/// `GBASIOSetDriver` with an already built driver.
pub fn attach_gba_driver(sio: &mut GbaSio, driver: Box<dyn GbaSioDriver>) {
    sio.set_driver(Some(driver));
}

/// `GBSIOSetDriver` with an already built driver.
pub fn attach_gb_driver(sio: &mut GbSio, driver: Box<dyn GbSioDriver>) {
    sio.set_driver(Some(driver));
}
