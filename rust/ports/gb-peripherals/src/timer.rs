#![forbid(unsafe_code)]
//! Rust port of mGBA's GB timer unit, from `src/gb/timer.c`.
//!
//! [`Timer`] owns the visible state `struct GBTimer` keeps besides the two scheduler nodes: the
//! internal divider, the pending cycle count, and the effective TIMA period. The machine around
//! it is [`TimerHost`], which exposes the I/O page, the CPU execution state, the CPU cycle
//! offset and the audio/IRQ hooks.
//!
//! The C unit embeds two `mTimingEvent` nodes with priorities `0x21` (divider update) and `0x20`
//! (TIMA reload IRQ). [`Timer`] keeps the same two deadlines and exposes [`Timer::tick`], which
//! advances the master clock once and drains everything due in `(when, priority)` order, exactly
//! like `mTimingTick`. Event callbacks run synchronously, so rescheduling inside a callback is
//! visible to the same tick.

/// `GB_IRQ_TIMER`.
pub const GB_IRQ_TIMER: u8 = 0x2;
/// `GB_REG_DIV`.
pub const GB_REG_DIV: u8 = 0x04;
/// `GB_REG_TIMA`.
pub const GB_REG_TIMA: u8 = 0x05;
/// `GB_REG_TMA`.
pub const GB_REG_TMA: u8 = 0x06;
/// `GB_REG_TAC`.
pub const GB_REG_TAC: u8 = 0x07;
/// `GB_REG_IF`.
pub const GB_REG_IF: u8 = 0x0F;

/// `GB_DMG_DIV_PERIOD`: cycles per divider increment at normal speed.
pub const GB_DMG_DIV_PERIOD: i32 = 16;

const UPDATE_PRIORITY: u32 = 0x21;
const IRQ_PRIORITY: u32 = 0x20;

/// `GBRegisterTACGetClock`.
#[must_use]
pub const fn tac_clock(tac: u8) -> u8 {
    tac & 3
}

/// `GBRegisterTACIsRun`.
#[must_use]
pub const fn tac_is_run(tac: u8) -> bool {
    tac & (1 << 2) != 0
}

/// The machine the timer runs on.
///
/// This replaces the `struct GB*` in `struct GBTimer`. `double_speed` is `GB::doubleSpeed`,
/// `execution_state` is `cpu->executionState`, and `cycle_delta` is `mTiming::relativeCycles`.
pub trait TimerHost {
    /// `GB::doubleSpeed` (0 or 1).
    fn double_speed(&self) -> u32;
    /// `SM83Core::executionState`.
    fn execution_state(&self) -> i32;
    /// `mTiming::relativeCycles`, the CPU's offset from the scheduler master clock.
    fn cycle_delta(&self) -> i32;
    /// Reads `memory.io[register]`.
    fn read_io(&self, register: u8) -> u8;
    /// Writes `memory.io[register]`.
    fn write_io(&mut self, register: u8, value: u8);
    /// `GBUpdateIRQs`.
    fn update_irqs(&mut self);
    /// `GBAudioUpdateFrame(&gb->audio)`.
    fn audio_update_frame(&mut self);
}

/// The state serialized by `GBTimerSerialize`, matching `struct GBSerializedState::timer`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SerializedTimer {
    /// `nextDiv`.
    pub next_div: u32,
    /// `internalDiv`.
    pub internal_div: u32,
    /// `timaPeriod`.
    pub tima_period: u8,
    /// `nextEvent`, relative to the current time.
    pub next_event: u32,
    /// `nextIRQ`, relative to the current time.
    pub next_irq: u32,
    /// `GBSerializedTimerFlagsIsIrqPending`.
    pub irq_pending: bool,
}

/// `struct GBTimer` without the embedded scheduler nodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timer {
    /// `internalDiv`.
    pub internal_div: u32,
    /// `nextDiv`, relative to the scheduler.
    pub next_div: i32,
    /// `timaPeriod`, zero when the timer is stopped.
    pub tima_period: u32,
    /// `timer->p->cpu->executionState` is on the host; this is the scheduler master clock.
    pub master_cycles: i32,
    /// Absolute deadline of `_GBTimerUpdate` (`None` when descheduled).
    update_when: i32,
    /// Absolute deadline of `_GBTimerIRQ` (`None` when descheduled).
    irq_when: i32,
    update_scheduled: bool,
    irq_scheduled: bool,
}

impl Default for Timer {
    fn default() -> Self {
        Self::new()
    }
}

impl Timer {
    /// Creates a timer and applies `GBTimerReset`.
    #[must_use]
    pub fn new() -> Self {
        let mut timer = Self {
            internal_div: 0,
            next_div: 0,
            tima_period: 0,
            master_cycles: 0,
            update_when: 0,
            irq_when: 0,
            update_scheduled: false,
            irq_scheduled: false,
        };
        timer.reset();
        timer
    }

    /// `GBTimerReset`.
    ///
    /// The C reset only initializes the event metadata and the divider period; it does not
    /// schedule the divider event, clear `internalDiv`, or deschedule anything.
    pub fn reset(&mut self) {
        self.next_div = GB_DMG_DIV_PERIOD * 2;
        self.tima_period = 1024 >> 4;
    }

    /// The absolute deadline of the divider update event, even when descheduled.
    #[must_use]
    pub const fn update_when(&self) -> i32 {
        self.update_when
    }

    /// The absolute deadline of the timer IRQ event, even when descheduled.
    #[must_use]
    pub const fn irq_when(&self) -> i32 {
        self.irq_when
    }

    /// Whether `_GBTimerUpdate` is pending (`mTimingIsScheduled`).
    #[must_use]
    pub const fn update_scheduled(&self) -> bool {
        self.update_scheduled
    }

    /// Whether `_GBTimerIRQ` is pending (`mTimingIsScheduled`).
    #[must_use]
    pub const fn irq_scheduled(&self) -> bool {
        self.irq_scheduled
    }

    /// `mTimingCurrentTime`: master clock plus the host's CPU cycle offset.
    #[must_use]
    pub fn current_time(&self, host: &impl TimerHost) -> i32 {
        self.master_cycles.wrapping_add(host.cycle_delta())
    }

    /// Cycles from now until the divider event (`mTimingUntil`).
    #[must_use]
    pub fn until_update(&self, host: &impl TimerHost) -> i32 {
        self.update_when.wrapping_sub(self.current_time(host))
    }

    /// Cycles from now until the IRQ event (`mTimingUntil`).
    #[must_use]
    pub fn until_irq(&self, host: &impl TimerHost) -> i32 {
        self.irq_when.wrapping_sub(self.current_time(host))
    }

    /// `mTimingSchedule(timing, &timer->event, when)`.
    pub fn schedule_update(&mut self, host: &impl TimerHost, when: i32) {
        self.update_when = when.wrapping_add(self.current_time(host));
        self.update_scheduled = true;
    }

    /// `mTimingDeschedule(timing, &timer->event)`.
    pub fn deschedule_update(&mut self) {
        self.update_scheduled = false;
    }

    /// `mTimingSchedule(timing, &timer->irq, when)`.
    pub fn schedule_irq(&mut self, host: &impl TimerHost, when: i32) {
        self.irq_when = when.wrapping_add(self.current_time(host));
        self.irq_scheduled = true;
    }

    /// `mTimingDeschedule(timing, &timer->irq)`.
    pub fn deschedule_irq(&mut self) {
        self.irq_scheduled = false;
    }

    /// Cycles from now until the earliest pending event (`mTimingNextEvent`), or [`i32::MAX`].
    #[must_use]
    pub fn next_event_time(&self, host: &impl TimerHost) -> i32 {
        let now = self.current_time(host);
        let mut next = i32::MAX;
        if self.update_scheduled {
            let delta = self.update_when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        }
        if self.irq_scheduled {
            let delta = self.irq_when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        }
        next
    }

    /// Advances the master clock by `cycles` and fires every event that becomes due
    /// (`mTimingTick`). Returns the cycle distance to the next pending event.
    pub fn tick(&mut self, host: &mut impl TimerHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles);
        loop {
            let update_due =
                self.update_scheduled && self.update_when.wrapping_sub(self.master_cycles) <= 0;
            let irq_due = self.irq_scheduled && self.irq_when.wrapping_sub(self.master_cycles) <= 0;
            if !update_due && !irq_due {
                break;
            }
            let fire_irq = if update_due && irq_due {
                let update_delta = self.update_when.wrapping_sub(self.master_cycles);
                let irq_delta = self.irq_when.wrapping_sub(self.master_cycles);
                irq_delta < update_delta
                    || (irq_delta == update_delta && IRQ_PRIORITY < UPDATE_PRIORITY)
            } else {
                irq_due
            };
            if fire_irq {
                self.irq_scheduled = false;
                self.irq_callback(host);
            } else {
                let when = self.update_when;
                self.update_scheduled = false;
                let cycles_late = self.master_cycles.wrapping_sub(when) as u32;
                self.update(host, cycles_late);
            }
        }
        self.next_event_time(host)
    }

    /// `_GBTimerIRQ`: reload TIMA from TMA, request the timer IRQ and refresh the CPU IRQs.
    fn irq_callback(&mut self, host: &mut impl TimerHost) {
        let tima = host.read_io(GB_REG_TMA);
        host.write_io(GB_REG_TIMA, tima);
        let irq = host.read_io(GB_REG_IF) | (1 << GB_IRQ_TIMER);
        host.write_io(GB_REG_IF, irq);
        host.update_irqs();
    }

    /// `_GBTimerDivIncrement`.
    fn div_increment(&mut self, host: &mut impl TimerHost, cycles_late: u32) {
        let multiplier = 2 - host.double_speed() as i32;
        let period = GB_DMG_DIV_PERIOD * multiplier;
        while self.next_div >= period {
            self.next_div -= period;

            if self.tima_period > 0
                && (self.internal_div & (self.tima_period - 1)) == self.tima_period - 1
            {
                let tima = host.read_io(GB_REG_TIMA).wrapping_add(1);
                host.write_io(GB_REG_TIMA, tima);
                if tima == 0 {
                    let execution = host.execution_state().wrapping_mul(multiplier) as u32;
                    let late = execution.wrapping_sub(cycles_late) & (3 * multiplier) as u32;
                    let delay = (7 * multiplier) as u32 - late;
                    self.schedule_irq(host, delay as i32);
                }
            }

            let timing_factor = (0x200_u32 << host.double_speed()) - 1;
            if self.internal_div & timing_factor == timing_factor {
                host.audio_update_frame();
            }
            self.internal_div = self.internal_div.wrapping_add(1);
            host.write_io(GB_REG_DIV, (self.internal_div >> 4) as u8);
        }
    }

    /// `_GBTimerUpdate`.
    fn update(&mut self, host: &mut impl TimerHost, cycles_late: u32) {
        self.next_div = self.next_div.wrapping_add(cycles_late as i32);
        self.div_increment(host, cycles_late);

        let mut divs_to_go = 16 - (self.internal_div & 15) as i32;
        let mut tima_to_go = i32::MAX;
        if self.tima_period != 0 {
            tima_to_go = (self.tima_period - (self.internal_div & (self.tima_period - 1))) as i32;
        }
        if tima_to_go < divs_to_go {
            divs_to_go = tima_to_go;
        }
        self.next_div = GB_DMG_DIV_PERIOD * divs_to_go * (2 - host.double_speed() as i32);
        self.schedule_update(host, self.next_div.wrapping_sub(cycles_late as i32));
    }

    /// `GBTimerDivReset`.
    pub fn div_reset(&mut self, host: &mut impl TimerHost) {
        self.next_div = self.next_div.wrapping_sub(self.until_update(host));
        self.update_scheduled = false;
        self.div_increment(host, 0);

        let multiplier = 2 - host.double_speed() as i32;
        let shifted = (self.next_div >> (4 - host.double_speed())) & 1;
        if ((self.internal_div << 1) | shifted as u32) & self.tima_period != 0 {
            let tima = host.read_io(GB_REG_TIMA).wrapping_add(1);
            host.write_io(GB_REG_TIMA, tima);
            if tima == 0 {
                let delay = (7 - (host.execution_state() & 3)) * multiplier;
                self.schedule_irq(host, delay);
            }
        }
        let div_mask = 0x200_u32 << host.double_speed();
        if self.internal_div & div_mask != 0 {
            host.audio_update_frame();
        }
        host.write_io(GB_REG_DIV, 0);
        self.internal_div = 0;
        self.next_div = GB_DMG_DIV_PERIOD * multiplier;
        let late = ((host.execution_state() + 1) & 3) * multiplier;
        self.schedule_update(host, self.next_div - late);
    }

    /// `GBTimerUpdateTAC`. Returns the value the caller stores in `memory.io[GB_REG_TAC]`.
    pub fn write_tac(&mut self, host: &mut impl TimerHost, tac: u8) -> u8 {
        if tac_is_run(tac) {
            self.next_div = self.next_div.wrapping_sub(self.until_update(host));
            self.update_scheduled = false;
            let multiplier = 2 - host.double_speed() as i32;
            let late = ((host.execution_state() + 2) & 3) * multiplier;
            self.div_increment(host, late as u32);

            self.tima_period = match tac_clock(tac) {
                0 => 1024 >> 4,
                1 => 16 >> 4,
                2 => 64 >> 4,
                3 => 256 >> 4,
                _ => unreachable!(),
            };

            self.next_div += GB_DMG_DIV_PERIOD * multiplier;
            self.schedule_update(host, self.next_div);
        } else {
            self.tima_period = 0;
        }
        tac
    }

    /// `GBTimerSerialize`.
    #[must_use]
    pub fn serialize(&self, host: &impl TimerHost) -> SerializedTimer {
        let now = self.current_time(host);
        SerializedTimer {
            next_div: self.next_div as u32,
            internal_div: self.internal_div,
            tima_period: self.tima_period as u8,
            next_event: self.update_when.wrapping_sub(now) as u32,
            next_irq: self.irq_when.wrapping_sub(now) as u32,
            irq_pending: self.irq_scheduled,
        }
    }

    /// `GBTimerDeserialize`.
    pub fn deserialize(&mut self, host: &mut impl TimerHost, state: &SerializedTimer) {
        self.next_div = state.next_div as i32;
        self.internal_div = state.internal_div;
        self.tima_period = u32::from(state.tima_period);

        self.schedule_update(host, state.next_event as i32);

        if state.irq_pending {
            self.schedule_irq(host, state.next_irq as i32);
        } else {
            self.irq_when = (state.next_irq as i32).wrapping_add(self.current_time(host));
            self.irq_scheduled = false;
        }
    }
}
