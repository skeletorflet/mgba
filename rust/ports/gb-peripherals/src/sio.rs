#![forbid(unsafe_code)]
//! Rust port of mGBA's GB serial I/O unit, from `src/gb/sio.c`.
//!
//! [`Sio`] reproduces SB/SC handling: the clock-speed table, the internal/external shift clock
//! selection, the eight shift events, the reloaded SB bits, the SIO interrupt and the enable
//! latch clearing when the transfer finishes. The rest of the machine is [`SioHost`] (I/O page,
//! scheduler, IRQs) and [`SioDriver`] (`struct GBSIODriver`).
//!
//! The C unit keeps one `mTimingEvent` (priority `0x30`). [`Sio`] keeps the same deadline and
//! exposes [`Sio::tick`], which advances the master clock and runs every due transfer event,
//! reproducing `mTimingTick` and the rescheduling inside `_GBSIOProcessEvents`.

/// `GB_IRQ_SIO`.
pub const GB_IRQ_SIO: u8 = 0x3;
/// `GB_REG_SB`.
pub const GB_REG_SB: u8 = 0x01;
/// `GB_REG_SC`.
pub const GB_REG_SC: u8 = 0x02;
/// `GB_REG_IF`.
pub const GB_REG_IF: u8 = 0x0F;

/// `GBSIOCyclesPerTransfer`, indexed by `GBRegisterSCGetClockSpeed`.
pub const CYCLES_PER_TRANSFER: [i32; 2] = [512, 16];

/// `GBRegisterSCGetClockSpeed`.
#[must_use]
pub const fn sc_clock_speed(sc: u8) -> u8 {
    (sc >> 1) & 1
}

/// `GBRegisterSCIsShiftClock`.
#[must_use]
pub const fn sc_is_shift_clock(sc: u8) -> bool {
    sc & 1 != 0
}

/// `GBRegisterSCIsEnable`.
#[must_use]
pub const fn sc_is_enable(sc: u8) -> bool {
    sc & 0x80 != 0
}

/// `GBRegisterSCClearEnable`.
#[must_use]
pub const fn sc_clear_enable(sc: u8) -> u8 {
    sc & !0x80
}

/// The machine the serial unit runs on.
///
/// This replaces the `struct GB*` in `struct GBSIO`: the SB/SC/IF page of `memory.io`, the
/// scheduler master clock and `mTiming::relativeCycles`, `GB::doubleSpeed` and `GBUpdateIRQs`.
pub trait SioHost {
    /// `GB::doubleSpeed` (0 or 1).
    fn double_speed(&self) -> u32;
    /// `mTiming::relativeCycles`, the CPU's offset from the scheduler master clock.
    fn cycle_delta(&self) -> i32;
    /// Reads `memory.io[register]`.
    fn read_io(&self, register: u8) -> u8;
    /// Writes `memory.io[register]`.
    fn write_io(&mut self, register: u8, value: u8);
    /// `GBUpdateIRQs`.
    fn update_irqs(&mut self);
}

/// `struct GBSIODriver` callbacks.
///
/// The C driver stores a `struct GBSIO*` and mutates `sio->p->memory.io`; here the host is passed
/// explicitly, which lets a driver perform the same I/O writes without a raw pointer.
pub trait SioDriver {
    /// `driver->init`; the unit detaches the driver when this returns `false`.
    fn init(&mut self) -> bool {
        true
    }
    /// `driver->deinit`.
    fn deinit(&mut self) {}

    /// Detaches a driver that is registered outside the unit, such as a lockstep node.
    ///
    /// `GBSIOSetDriver(NULL)` only runs `deinit`; the C frontend removes lockstep nodes with
    /// `GBSIOLockstepDetachNode` beforehand. The Rust unit owns the driver object, so this hook
    /// lets a board perform that removal without exposing the concrete driver type.
    fn detach(&mut self) {}
    /// `driver->writeSB(driver, value)`.
    fn write_sb(&mut self, host: &mut dyn SioHost, value: u8);
    /// `driver->writeSC(driver, value)`; the return value is ignored by `sio.c`.
    fn write_sc(&mut self, host: &mut dyn SioHost, value: u8) -> u8;

    /// Delay until the driver's own timing event, when it owns one.
    ///
    /// `sio.c` never inspects a driver event; a host that lets the driver schedule internal
    /// work (the lockstep nodes do) uses this hook to find the next deadline.
    fn next_event(&self) -> Option<i32> {
        None
    }

    /// Runs the driver's own timing event (`cycles_late` cycles after its deadline).
    fn run_event(&mut self, _cycles_late: u32) {}

    /// `driver->p->pendingSB = value` performed by a driver inside `writeSC`.
    ///
    /// C drivers receive `struct GBSIO*` and can write the unit's `pendingSB` directly. A Rust
    /// driver only sees [`SioHost`], so the unit takes the latest value after `write_sc` and
    /// stores it. `None` models a driver that leaves `pendingSB` alone.
    fn take_pending_sb(&mut self) -> Option<u8> {
        None
    }
}

/// `struct GBSIO` without the embedded scheduler node and raw core pointer.
pub struct Sio {
    /// `period`, the cycles per bit for the selected clock speed.
    pub period: i32,
    /// `remainingBits`.
    pub remaining_bits: i32,
    /// `pendingSB`, the byte shifted in by the driver.
    pub pending_sb: u8,
    /// `nextEvent`, the scheduler hint reset by `GBSIOReset`.
    pub next_event: i32,
    /// The scheduler master clock.
    pub master_cycles: i32,
    /// Absolute deadline of `_GBSIOProcessEvents` (valid even when descheduled).
    event_when: i32,
    event_scheduled: bool,
    driver: Option<Box<dyn SioDriver>>,
}

impl Default for Sio {
    fn default() -> Self {
        Self::new()
    }
}

impl Sio {
    /// `GBSIOInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            period: 0,
            remaining_bits: 0,
            pending_sb: 0xFF,
            next_event: 0,
            master_cycles: 0,
            event_when: 0,
            event_scheduled: false,
            driver: None,
        }
    }

    /// `GBSIODeinit`; nothing to release.
    pub fn deinit(&mut self) {}

    /// `GBSIOSetDriver`.
    ///
    /// The old driver is deinitialized first. If the new driver's `init` fails, its `deinit` is
    /// called and the old pointer is retained, exactly like the C function's early return.
    pub fn set_driver(&mut self, driver: Option<Box<dyn SioDriver>>) {
        let old = self.driver.take();
        if let Some(mut old) = old {
            old.deinit();
            if let Some(mut driver) = driver {
                if driver.init() {
                    self.driver = Some(driver);
                } else {
                    driver.deinit();
                    self.driver = Some(old);
                }
            }
        } else if let Some(mut driver) = driver {
            if driver.init() {
                self.driver = Some(driver);
            } else {
                driver.deinit();
            }
        }
    }

    /// Runs the driver's external-detach hook and then installs no driver.
    pub fn detach_driver(&mut self) {
        if let Some(driver) = &mut self.driver {
            driver.detach();
        }
        self.set_driver(None);
    }

    /// `GBSIOReset`: clears the bit counter and reattaches the current driver.
    ///
    /// Like the C function this does not deschedule a pending event.
    pub fn reset(&mut self) {
        self.next_event = i32::MAX;
        self.remaining_bits = 0;
        // GBSIOReset calls GBSIOSetDriver with the driver already attached: the old driver is
        // deinitialized and then reinitialized. On failure it is deinitialized again and the
        // (deinitialized) pointer is still kept, matching the C early return.
        if let Some(mut driver) = self.driver.take() {
            driver.deinit();
            if !driver.init() {
                driver.deinit();
            }
            self.driver = Some(driver);
        }
    }

    /// Whether a transfer event is pending (`mTimingIsScheduled`).
    #[must_use]
    pub const fn event_scheduled(&self) -> bool {
        self.event_scheduled
    }

    /// The absolute deadline of the transfer event (valid even when descheduled).
    #[must_use]
    pub const fn event_when(&self) -> i32 {
        self.event_when
    }

    /// Whether a driver is attached (`sio->driver != NULL`).
    #[must_use]
    pub const fn has_driver(&self) -> bool {
        self.driver.is_some()
    }

    /// `mTimingCurrentTime`.
    #[must_use]
    pub fn current_time(&self, host: &dyn SioHost) -> i32 {
        self.master_cycles.wrapping_add(host.cycle_delta())
    }

    /// `mTimingNextEvent` for this unit's single event, or [`i32::MAX`].
    #[must_use]
    pub fn next_event_time(&self, host: &dyn SioHost) -> i32 {
        if self.event_scheduled {
            self.event_when.wrapping_sub(self.current_time(host))
        } else {
            i32::MAX
        }
    }

    /// `mTimingSchedule(timing, &sio->event, when)`.
    pub fn schedule_event(&mut self, host: &dyn SioHost, when: i32) {
        self.event_when = when.wrapping_add(self.current_time(host));
        self.event_scheduled = true;
    }

    /// `mTimingDeschedule(timing, &sio->event)`.
    pub fn deschedule_event(&mut self) {
        self.event_scheduled = false;
    }

    /// Advances the master clock by `cycles` and runs every due transfer event
    /// (`mTimingTick`). Returns the distance to the next pending event.
    pub fn tick(&mut self, host: &mut impl SioHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles);
        while self.event_scheduled && self.event_when.wrapping_sub(self.master_cycles) <= 0 {
            self.event_scheduled = false;
            self.process_events(host);
        }
        self.next_event_time(host)
    }

    /// `_GBSIOProcessEvents`.
    ///
    /// The C callback ignores its `cyclesLate` argument, so it is not part of the port.
    pub fn process_events(&mut self, host: &mut impl SioHost) {
        let mut do_irq = false;
        if self.remaining_bits != 0 {
            do_irq = true;
            self.remaining_bits -= 1;
            let mask = 128_u8 >> (self.remaining_bits as u32);
            let sb = (host.read_io(GB_REG_SB) & !mask) | (self.pending_sb & mask);
            host.write_io(GB_REG_SB, sb);
        }
        if self.remaining_bits == 0 {
            let sc = host.read_io(GB_REG_SC);
            host.write_io(GB_REG_SC, sc_clear_enable(sc));
            if do_irq {
                let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_SIO);
                host.write_io(GB_REG_IF, irq);
                host.update_irqs();
                self.pending_sb = 0xFF;
            }
        } else {
            let period = self.period * (2 - host.double_speed() as i32);
            self.schedule_event(host, period);
        }
    }

    /// The next deadline of the driver-owned event, if any.
    #[must_use]
    pub fn next_driver_event(&self) -> Option<i32> {
        self.driver.as_ref().and_then(|driver| driver.next_event())
    }

    /// Runs the driver-owned event when its deadline has passed.
    pub fn run_driver_event(&mut self, cycles_late: u32) {
        if let Some(driver) = &mut self.driver {
            driver.run_event(cycles_late);
        }
    }

    /// `GBSIOWriteSB`: forwards SB to the driver; the driver owns the I/O store.
    pub fn write_sb(&mut self, host: &mut dyn SioHost, sb: u8) {
        if let Some(driver) = self.driver.as_mut() {
            driver.write_sb(host, sb);
        }
    }

    /// `GBSIOWriteSC`.
    pub fn write_sc(&mut self, host: &mut dyn SioHost, sc: u8) {
        let speed = usize::from(sc_clock_speed(sc));
        self.period = CYCLES_PER_TRANSFER[speed];
        if sc_is_enable(sc) {
            if sc_is_shift_clock(sc) {
                self.deschedule_event();
                let period = self.period * (2 - host.double_speed() as i32);
                self.schedule_event(host, period);
                self.remaining_bits = 8;
            }
        } else {
            self.deschedule_event();
        }
        let pending = if let Some(driver) = self.driver.as_mut() {
            driver.write_sc(host, sc);
            driver.take_pending_sb()
        } else {
            None
        };
        if let Some(pending) = pending {
            self.pending_sb = pending;
        }
    }
}
