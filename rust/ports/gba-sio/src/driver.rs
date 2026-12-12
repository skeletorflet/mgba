//! The `struct GBASIODriver` seam.
//!
//! In C every callback is an optional function pointer; a null pointer makes `sio.c` take the
//! "no driver" path for that particular operation. The trait models that exactly: callbacks that
//! return a value return [`Option`], where `None` means the C pointer is null.

use crate::registers::SioMode;

/// A serial I/O driver (`struct GBASIODriver`).
///
/// `Sio::set_driver` owns the driver and reproduces `GBASIOSetDriver`: the previous driver is
/// deinitialized, the new one is installed, and its `init` hook decides whether it stays usable.
/// The C `driver->p` back-pointer has no Rust equivalent; drivers that need machine access should
/// be given a handle when they are constructed.
pub trait SioDriver {
    /// `driver->init`. Returning `false` makes `set_driver` deinitialize the driver and leave it
    /// attached, like the C error path.
    fn init(&mut self) -> bool {
        true
    }

    /// `driver->deinit`.
    fn deinit(&mut self) {}

    /// `driver->reset`.
    fn reset(&mut self) {}

    /// `driver->setMode`.
    fn set_mode(&mut self, _mode: SioMode) {}

    /// `driver->handlesMode`. Called unconditionally whenever a driver is attached, like the C
    /// code, so a driver that returns `false` receives the same call.
    fn handles_mode(&mut self, _mode: SioMode) -> bool {
        false
    }

    /// `driver->connectedDevices`. Absence is represented by the default `0`, matching the
    /// null-pointer checks at the call sites.
    fn connected_devices(&mut self) -> i32 {
        0
    }

    /// `driver->deviceId`; `None` when the callback is null.
    fn device_id(&mut self) -> Option<i32> {
        None
    }

    /// `driver->writeSIOCNT`; `None` when the callback is null, which routes `SIOCNT` writes
    /// through the dummy-driver path instead.
    fn write_siocnt(&mut self, _value: u16) -> Option<u16> {
        None
    }

    /// The `SIOMLT_SEND` word, forwarded on every write to that register.
    ///
    /// The C drivers that care about the outgoing multiplayer word (the BattleChip Gate) read it
    /// back out of `memory.io` when the transfer finishes, because `struct GBASIODriver` has no
    /// host pointer. The port keeps that state in the driver instead and pushes the value here,
    /// which is equivalent: the I/O page only changes through this write path.
    fn write_siomlt_send(&mut self, _value: u16) {}

    /// `driver->writeRCNT`; `None` when the callback is null.
    fn write_rcnt(&mut self, _value: u16) -> Option<u16> {
        None
    }

    /// `driver->start`. `None` means no callback; `Some(false)` tells the serial unit that the
    /// driver completes the transfer itself and no completion event is scheduled.
    fn start(&mut self) -> Option<bool> {
        None
    }

    /// `driver->finishMultiplayer`; the returned words become `SIOMULTI0`-`SIOMULTI3`.
    fn finish_multiplayer(&mut self) -> Option<[u16; 4]> {
        None
    }

    /// `driver->finishNormal8`; the returned byte becomes `SIODATA8`.
    fn finish_normal8(&mut self) -> Option<u8> {
        None
    }

    /// `driver->finishNormal32`; the returned word becomes `SIODATA32_LO`/`SIODATA32_HI`.
    fn finish_normal32(&mut self) -> Option<u32> {
        None
    }

    /// The delay until the driver's own timing event, when it owns one.
    ///
    /// `sio.c` never inspects the driver's `mTimingEvent`; a host that lets the driver schedule
    /// internal work (the lockstep and Dolphin drivers do) can use this hook to find the next
    /// deadline. `None` means the driver has no event of its own.
    fn next_event(&self) -> Option<i32> {
        None
    }

    /// Runs the driver's own timing event (`cycles_late` cycles after its deadline).
    fn run_event(&mut self, _cycles_late: u32) {}
}
