//! The four GBA timers and their event schedule, ported from `src/gba/timer.c`.
//!
//! `struct mTiming` keeps events sorted by their absolute `when` value and fires everything that
//! is due in one tick, passing each callback the number of cycles it is late. This module keeps
//! the same contract for the four timer events: [`Timers::tick`] advances the master clock once,
//! then drains due events in `(when, priority)` order while calling back into the host
//! synchronously, so cascades and rescheduling inside the same tick behave like the C code.
//! The event priorities are `0x20 + timer`, so equal deadlines fire timer 0 first.

use crate::Flags;

/// Number of GBA timers.
pub const TIMER_COUNT: usize = 4;

/// First timer interrupt (`GBA_IRQ_TIMER0`); timer `n` raises `GBA_IRQ_TIMER0 + n`.
pub const GBA_IRQ_TIMER0: u8 = 0x3;

/// Prescaler shift selected by the low two bits of `TMxCNT_H`.
const PRESCALE_TABLE: [u32; 4] = [0, 6, 8, 10];

/// A timer register in the GBA I/O block.
///
/// The timer unit keeps its counter/reload in `TMnCNT_L` and the control word in `TMnCNT_H`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerRegister {
    /// `TMnCNT_L`: 16-bit counter, or reload value while stopped.
    Counter(usize),
    /// `TMnCNT_H`: prescaler, count-up, IRQ and enable control.
    Control(usize),
}

impl TimerRegister {
    /// Channel index (0-3).
    #[must_use]
    pub const fn timer(self) -> usize {
        match self {
            Self::Counter(timer) | Self::Control(timer) => timer,
        }
    }
}

/// The machine the timers run on.
///
/// Register access is the `memory.io` word pair for `TMnCNT_L`/`TMnCNT_H`; the timer unit only
/// reads counters and stores the masked control word, exactly like the `io.c` arms.
pub trait TimerHost {
    /// Reads a timer register (`GBAIORead`'s `TMnCNT_L` arm uses
    /// [`Timers::read_tmcnt_lo`](crate::Timers::read_tmcnt_lo)).
    fn read_register(&self, register: TimerRegister) -> u16;

    /// Writes a timer register.
    fn write_register(&mut self, register: TimerRegister, value: u16);

    /// Raises `irq`, `cycles_late` cycles after the event that caused it (`GBARaiseIRQ`).
    fn raise_irq(&mut self, irq: u8, cycles_late: u32);

    /// The host's cycle offset from the scheduler's master clock (`mTiming::relativeCycles`).
    ///
    /// The C machine points this at the CPU cycle counter; `mTimingCurrentTime` is the master
    /// clock plus this delta.
    fn cycle_delta(&self) -> i32;
}

/// One timer's state (`struct GBATimer` without the embedded `mTimingEvent`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimerState {
    /// `TMnCNT_L` reload value written by the last `TMnCNT_L` write.
    pub reload: u16,
    /// Prescaler-aligned time of the previous update, signed like the C `int32_t`.
    pub last_event: i32,
    /// Control flags.
    pub flags: Flags,
}

/// The four GBA timers.
pub struct Timers {
    timers: [TimerState; TIMER_COUNT],
    /// Absolute `when` of each channel's pending event, `None` when descheduled.
    scheduled: [Option<u32>; TIMER_COUNT],
    master_cycles: u32,
}

impl Default for Timers {
    fn default() -> Self {
        Self::new()
    }
}

impl Timers {
    /// Initializes all four timers (`GBATimerInit`); no event is scheduled yet.
    #[must_use]
    pub fn new() -> Self {
        Self {
            timers: [TimerState::default(); TIMER_COUNT],
            scheduled: [None; TIMER_COUNT],
            master_cycles: 0,
        }
    }

    /// State of `timer`. Panics if `timer >= 4`, matching the C array indexing contract.
    #[must_use]
    pub fn state(&self, timer: usize) -> TimerState {
        self.timers[timer]
    }

    /// Master clock as of the last [`tick`](Self::tick) (`mTiming::masterCycles`).
    #[must_use]
    pub fn master_cycles(&self) -> u32 {
        self.master_cycles
    }

    /// Absolute deadline of `timer`'s pending event, if it has one.
    #[must_use]
    pub fn event_when(&self, timer: usize) -> Option<u32> {
        self.scheduled[timer]
    }

    /// Whether `timer` currently has a pending event (`mTimingIsScheduled`).
    #[must_use]
    pub fn is_scheduled(&self, timer: usize) -> bool {
        self.scheduled[timer].is_some()
    }

    /// `GBATimerWriteTMCNT_LO`: stores the reload value. The counter register is untouched until
    /// the timer is enabled.
    pub fn write_tmcnt_lo(&mut self, timer: usize, reload: u16) {
        self.timers[timer].reload = reload;
    }

    /// `GBAIOWrite`'s `TMnCNT_H` arm plus `GBATimerWriteTMCNT_HI`.
    ///
    /// The control value is masked with `0x00C7` like `io.c`, then the timer is updated with the
    /// old flags, retuned to the new prescaler/count-up/IRQ/enable bits, and rescheduled when any
    /// of prescaler, count-up or enable changed.
    pub fn write_tmcnt_hi(&mut self, host: &mut impl TimerHost, timer: usize, control: u16) {
        let control = control & 0x00C7;
        self.update_register(host, timer, 0);

        let prescale_bits = PRESCALE_TABLE[usize::from(control & 0x0003)];
        let old_flags = self.timers[timer].flags;
        let flags = old_flags
            .with_prescale_bits(prescale_bits)
            .with_count_up(timer > 0 && control & 0x0004 != 0)
            .with_do_irq(control & 0x0040 != 0)
            .with_enable(control & 0x0080 != 0);
        self.timers[timer].flags = flags;

        let reschedule = if old_flags.enable() != flags.enable() {
            if flags.enable() {
                let reload = self.timers[timer].reload;
                host.write_register(TimerRegister::Counter(timer), reload);
            }
            true
        } else if old_flags.count_up() != flags.count_up() {
            true
        } else {
            old_flags.prescale_bits() != flags.prescale_bits()
        };

        if reschedule {
            self.scheduled[timer] = None;
            if flags.enable() && !flags.count_up() {
                let tick_mask = (1_i32 << prescale_bits) - 1;
                self.timers[timer].last_event = self.current_time(host) & !tick_mask;
                self.update_register(host, timer, 0);
            }
        }
        // io.c stores the masked control word after GBATimerWriteTMCNT_HI returns.
        host.write_register(TimerRegister::Control(timer), control);
    }

    /// `GBAIORead`'s `TMnCNT_L` arm: updates the timer `2` cycles late and returns the counter.
    pub fn read_tmcnt_lo(&mut self, host: &mut impl TimerHost, timer: usize) -> u16 {
        self.update_register(host, timer, 2);
        host.read_register(TimerRegister::Counter(timer))
    }

    /// Advances the master clock by `cycles` and fires every event that becomes due
    /// (`mTimingTick`).
    ///
    /// Returns the cycle distance to the next pending event relative to the current time and
    /// host delta, or [`i32::MAX`] when nothing is scheduled.
    pub fn tick(&mut self, host: &mut impl TimerHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles as u32);
        while let Some(timer) = self.next_due() {
            let when = self.scheduled[timer]
                .take()
                .expect("due timer is scheduled");
            let cycles_late = self.master_cycles.wrapping_sub(when) as i32;
            self.update(host, timer, cycles_late);
        }
        self.next_event_time(host)
    }

    /// Cycles from now until the next pending event (`mTimingNextEvent`), or [`i32::MAX`].
    #[must_use]
    pub fn next_event_time(&self, host: &impl TimerHost) -> i32 {
        let relative = host.cycle_delta();
        let mut next = i32::MAX;
        for timer in 0..TIMER_COUNT {
            if let Some(when) = self.scheduled[timer] {
                let delta = (when.wrapping_sub(self.master_cycles) as i32).wrapping_sub(relative);
                if delta < next {
                    next = delta;
                }
            }
        }
        next
    }

    /// `GBATimerUpdate`: reload or advance the firing timer, raise its IRQ, then clock the next
    /// timer if it counts up.
    fn update(&mut self, host: &mut impl TimerHost, timer: usize, cycles_late: i32) {
        if self.timers[timer].flags.count_up() {
            let reload = self.timers[timer].reload;
            host.write_register(TimerRegister::Counter(timer), reload);
        } else {
            self.update_register(host, timer, cycles_late);
        }

        if self.timers[timer].flags.do_irq() {
            host.raise_irq(GBA_IRQ_TIMER0 + timer as u8, cycles_late as u32);
        }

        if timer < TIMER_COUNT - 1 {
            let next = timer + 1;
            let next_flags = self.timers[next].flags;
            if next_flags.count_up() && next_flags.enable() {
                let counter = host
                    .read_register(TimerRegister::Counter(next))
                    .wrapping_add(1);
                host.write_register(TimerRegister::Counter(next), counter);
                if counter == 0 && self.timers[next].flags.enable() {
                    self.update(host, next, cycles_late);
                }
            }
        }
    }

    /// `GBATimerUpdateRegister`: align the clock to the prescaler, fold the elapsed ticks and the
    /// current counter into the 16-bit counter with reload wrapping, then schedule the next
    /// overflow.
    fn update_register(&mut self, host: &mut impl TimerHost, timer: usize, cycles_late: i32) {
        if !self.timers[timer].flags.enable() || self.timers[timer].flags.count_up() {
            return;
        }

        let prescale_bits = self.timers[timer].flags.prescale_bits();
        let tick_mask = (1_i32 << prescale_bits) - 1;
        let current_time = self.current_time(host).wrapping_sub(cycles_late) & !tick_mask;

        let last_event = self.timers[timer].last_event;
        self.timers[timer].last_event = current_time;
        let mut increment = (current_time.wrapping_sub(last_event) >> prescale_bits)
            .wrapping_add(i32::from(host.read_register(TimerRegister::Counter(timer))));
        while increment >= 0x10000 {
            increment -= 0x10000 - i32::from(self.timers[timer].reload);
        }
        host.write_register(TimerRegister::Counter(timer), increment as u16);

        let tick_increment = (0x10000 - increment) << prescale_bits;
        let next = current_time.wrapping_add(tick_increment) & !tick_mask;
        self.scheduled[timer] = Some(next as u32);
    }

    /// `mTimingCurrentTime`: the master clock plus the host's cycle delta.
    fn current_time(&self, host: &impl TimerHost) -> i32 {
        self.master_cycles.wrapping_add(host.cycle_delta() as u32) as i32
    }

    /// Earliest due event, ties broken by timer index (the C event priority).
    fn next_due(&self) -> Option<usize> {
        let mut best: Option<(i32, usize)> = None;
        for timer in 0..TIMER_COUNT {
            let Some(when) = self.scheduled[timer] else {
                continue;
            };
            let delta = when.wrapping_sub(self.master_cycles) as i32;
            if delta > 0 {
                continue;
            }
            if best.is_none_or(|(best_delta, best_timer)| {
                delta < best_delta || (delta == best_delta && timer < best_timer)
            }) {
                best = Some((delta, timer));
            }
        }
        best.map(|(_, timer)| timer)
    }
}
