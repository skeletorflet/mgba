//! Differential tests against `src/gba/timer.c`, driven through `src/gba/timing.c`.
//!
//! `build.rs` compiles the C original with a fake GBA whose counter registers, timing events and
//! IRQ log are visible; the Rust side implements [`TimerHost`] over the same observable state.
//! After every operation the tests compare counters, reload values, prescaler-aligned
//! `lastEvent`, flag words, scheduled events, the next event distance and the exact IRQ sequence
//! (IRQ number and cycles-late).

use std::ffi::c_void;

use gba_timer::{GBA_IRQ_TIMER0, TIMER_COUNT, TimerHost, TimerRegister, Timers};

unsafe extern "C" {
    fn oracle_timer_new() -> *mut c_void;
    fn oracle_timer_free(handle: *mut c_void);
    fn oracle_write_lo(handle: *mut c_void, timer: i32, value: u16);
    fn oracle_write_hi(handle: *mut c_void, timer: i32, value: u16);
    fn oracle_read_lo(handle: *mut c_void, timer: i32) -> u16;
    fn oracle_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_next_event(handle: *mut c_void) -> i32;
    fn oracle_set_relative(handle: *mut c_void, relative: i32);
    fn oracle_master(handle: *mut c_void) -> u32;
    fn oracle_current(handle: *mut c_void) -> i32;
    fn oracle_counter(handle: *mut c_void, timer: i32) -> u16;
    fn oracle_control(handle: *mut c_void, timer: i32) -> u16;
    fn oracle_reload(handle: *mut c_void, timer: i32) -> u16;
    fn oracle_last_event(handle: *mut c_void, timer: i32) -> i32;
    fn oracle_flags(handle: *mut c_void, timer: i32) -> u32;
    fn oracle_is_scheduled(handle: *mut c_void, timer: i32) -> i32;
    fn oracle_irq_count(handle: *mut c_void) -> usize;
    fn oracle_irq_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_irq_late_at(handle: *mut c_void, index: usize) -> u32;
    fn oracle_clear_irqs(handle: *mut c_void);
}

/// Fake machine: counter/control registers, IRQ log and the CPU cycle delta.
struct TestHost {
    counters: [u16; TIMER_COUNT],
    controls: [u16; TIMER_COUNT],
    irqs: Vec<(u8, u32)>,
    cycle_delta: i32,
}

impl TestHost {
    fn new() -> Self {
        Self {
            counters: [0; TIMER_COUNT],
            controls: [0; TIMER_COUNT],
            irqs: Vec::new(),
            cycle_delta: 0,
        }
    }
}

impl TimerHost for TestHost {
    fn read_register(&self, register: TimerRegister) -> u16 {
        match register {
            TimerRegister::Counter(timer) => self.counters[timer],
            TimerRegister::Control(timer) => self.controls[timer],
        }
    }

    fn write_register(&mut self, register: TimerRegister, value: u16) {
        match register {
            TimerRegister::Counter(timer) => self.counters[timer] = value,
            TimerRegister::Control(timer) => self.controls[timer] = value,
        }
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.irqs.push((irq, cycles_late));
    }

    fn cycle_delta(&self) -> i32 {
        self.cycle_delta
    }
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { oracle_timer_new() };
        assert!(!handle.is_null(), "oracle allocation failed");
        Self { handle }
    }

    fn write_lo(&self, timer: usize, value: u16) {
        unsafe { oracle_write_lo(self.handle, timer as i32, value) };
    }

    fn write_hi(&self, timer: usize, control: u16) {
        unsafe { oracle_write_hi(self.handle, timer as i32, control) };
    }

    fn read_lo(&self, timer: usize) -> u16 {
        unsafe { oracle_read_lo(self.handle, timer as i32) }
    }

    fn tick(&self, cycles: i32) -> i32 {
        unsafe { oracle_tick(self.handle, cycles) }
    }

    fn next_event(&self) -> i32 {
        unsafe { oracle_next_event(self.handle) }
    }

    fn set_relative(&self, relative: i32) {
        unsafe { oracle_set_relative(self.handle, relative) };
    }

    fn master(&self) -> u32 {
        unsafe { oracle_master(self.handle) }
    }

    fn current(&self) -> i32 {
        unsafe { oracle_current(self.handle) }
    }

    fn counter(&self, timer: usize) -> u16 {
        unsafe { oracle_counter(self.handle, timer as i32) }
    }

    fn control(&self, timer: usize) -> u16 {
        unsafe { oracle_control(self.handle, timer as i32) }
    }

    fn reload(&self, timer: usize) -> u16 {
        unsafe { oracle_reload(self.handle, timer as i32) }
    }

    fn last_event(&self, timer: usize) -> i32 {
        unsafe { oracle_last_event(self.handle, timer as i32) }
    }

    fn flags(&self, timer: usize) -> u32 {
        unsafe { oracle_flags(self.handle, timer as i32) }
    }

    fn is_scheduled(&self, timer: usize) -> bool {
        unsafe { oracle_is_scheduled(self.handle, timer as i32) != 0 }
    }

    fn irq_count(&self) -> usize {
        unsafe { oracle_irq_count(self.handle) }
    }

    fn irq_at(&self, index: usize) -> u32 {
        unsafe { oracle_irq_at(self.handle, index) }
    }

    fn irq_late_at(&self, index: usize) -> u32 {
        unsafe { oracle_irq_late_at(self.handle, index) }
    }

    fn clear_irqs(&self) {
        unsafe { oracle_clear_irqs(self.handle) };
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_timer_free(self.handle) };
    }
}

struct Fixture {
    oracle: Oracle,
    timers: Timers,
    host: TestHost,
}

impl Fixture {
    fn new() -> Self {
        Self {
            oracle: Oracle::new(),
            timers: Timers::new(),
            host: TestHost::new(),
        }
    }

    fn write_lo(&mut self, timer: usize, value: u16) {
        self.timers.write_tmcnt_lo(timer, value);
        self.oracle.write_lo(timer, value);
        self.check("write_lo");
    }

    fn write_hi(&mut self, timer: usize, control: u16) {
        self.timers.write_tmcnt_hi(&mut self.host, timer, control);
        self.oracle.write_hi(timer, control);
        self.check("write_hi");
    }

    fn read_lo(&mut self, timer: usize) {
        let rust = self.timers.read_tmcnt_lo(&mut self.host, timer);
        let c = self.oracle.read_lo(timer);
        assert_eq!(rust, c, "read_tmcnt_lo({timer})");
        self.check("read_lo");
    }

    fn tick(&mut self, cycles: i32) {
        let rust = self.timers.tick(&mut self.host, cycles);
        self.oracle.tick(cycles);
        assert_eq!(rust, self.oracle.next_event(), "tick return at {cycles}");
        self.check("tick");
    }

    /// Advances both implementations without clearing the IRQ log, for order assertions.
    fn tick_raw(&mut self, cycles: i32) {
        self.timers.tick(&mut self.host, cycles);
        self.oracle.tick(cycles);
    }

    fn set_relative(&mut self, relative: i32) {
        self.host.cycle_delta = relative;
        self.oracle.set_relative(relative);
        self.check("set_relative");
    }

    fn check(&mut self, context: &str) {
        for timer in 0..TIMER_COUNT {
            let state = self.timers.state(timer);
            assert_eq!(
                self.host.counters[timer],
                self.oracle.counter(timer),
                "{context}: counter {timer}"
            );
            assert_eq!(
                self.host.controls[timer],
                self.oracle.control(timer),
                "{context}: control {timer}"
            );
            assert_eq!(
                state.reload,
                self.oracle.reload(timer),
                "{context}: reload {timer}"
            );
            assert_eq!(
                state.last_event,
                self.oracle.last_event(timer),
                "{context}: lastEvent {timer}"
            );
            assert_eq!(
                state.flags.raw(),
                self.oracle.flags(timer),
                "{context}: flags {timer}"
            );
            assert_eq!(
                self.timers.is_scheduled(timer),
                self.oracle.is_scheduled(timer),
                "{context}: scheduled {timer}"
            );
        }
        assert_eq!(
            self.timers.master_cycles(),
            self.oracle.master(),
            "{context}: master cycles"
        );
        assert_eq!(
            self.timers.next_event_time(&self.host),
            self.oracle.next_event(),
            "{context}: next event"
        );
        assert_eq!(
            (self.timers.master_cycles() as i32).wrapping_add(self.host.cycle_delta),
            self.oracle.current(),
            "{context}: current time"
        );

        let count = self.oracle.irq_count();
        assert_eq!(self.host.irqs.len(), count, "{context}: IRQ count");
        for index in 0..count {
            assert_eq!(
                (u32::from(self.host.irqs[index].0), self.host.irqs[index].1),
                (self.oracle.irq_at(index), self.oracle.irq_late_at(index)),
                "{context}: IRQ {index}"
            );
        }
        self.host.irqs.clear();
        self.oracle.clear_irqs();
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }
}

const PRESCALE_CONTROL: [u16; 4] = [0x0000, 0x0001, 0x0002, 0x0003];

#[test]
fn prescaler_scaling_matches_c() {
    let reloads = [0xF000, 0x8000, 0x1234, 0x0001];
    let ticks = [1, 63, 64, 65, 1023, 65535, 100_000, 5_000_000];
    for prescale in PRESCALE_CONTROL {
        for reload in reloads {
            let mut fixture = Fixture::new();
            fixture.write_lo(0, reload);
            fixture.write_hi(0, prescale | 0x0040 | 0x0080);
            for &cycles in &ticks {
                fixture.tick(cycles);
                fixture.read_lo(0);
            }
        }
    }
}

#[test]
fn overflow_boundary_matches_c() {
    let reloads = [0xFFFF, 0xFFFE, 0xFFF0, 0xFF00, 0x0000];
    for reload in reloads {
        let mut fixture = Fixture::new();
        fixture.write_lo(0, reload);
        fixture.write_hi(0, 0x0040 | 0x0080);
        let period = 0x10000 - i32::from(reload);
        // Land exactly on the overflow, then step across it one cycle at a time.
        fixture.tick(period - 1);
        fixture.read_lo(0);
        for _ in 0..5 {
            fixture.tick(1);
            fixture.read_lo(0);
        }
        fixture.tick(period * 3);
        fixture.read_lo(0);
    }
}

#[test]
fn disabled_before_overflow_matches_c() {
    let mut fixture = Fixture::new();
    fixture.write_lo(0, 0xFFF0);
    fixture.write_hi(0, 0x0040 | 0x0080);
    fixture.tick(8);
    fixture.read_lo(0);
    // Clear enable while keeping the prescaler, IRQ and reload value.
    fixture.write_hi(0, 0x0040);
    fixture.tick(1_000_000);
    fixture.read_lo(0);
    assert!(fixture.host.irqs.is_empty());
    // Re-enabling reloads the counter and starts a fresh period.
    fixture.write_hi(0, 0x0040 | 0x0080);
    fixture.tick(15);
    fixture.read_lo(0);
    fixture.tick(1);
    fixture.read_lo(0);
}

#[test]
fn cascade_matches_c() {
    let mut fixture = Fixture::new();
    // Timer 0 is the clock: period 16. Timers 1 and 2 count up from its overflow.
    fixture.write_lo(0, 0xFFF0);
    fixture.write_hi(0, 0x0040 | 0x0080);
    fixture.write_lo(1, 0xFFF0);
    fixture.write_hi(1, 0x0004 | 0x0040 | 0x0080);
    fixture.write_lo(2, 0xFF00);
    fixture.write_hi(2, 0x0004 | 0x0040 | 0x0080);
    fixture.write_lo(3, 0x8000);
    fixture.write_hi(3, 0x0040 | 0x0080);
    for _ in 0..200 {
        fixture.tick(7);
        fixture.read_lo(1);
    }
    fixture.tick(1_000);
    // Disabling the clock stops the chain without disturbing the count-up channels.
    fixture.write_hi(0, 0x0040);
    fixture.tick(5_000);
    fixture.read_lo(1);
}

#[test]
fn cascade_irq_order_matches_c() {
    let mut fixture = Fixture::new();
    fixture.write_lo(0, 0x0000);
    fixture.write_hi(0, 0x0040 | 0x0080);
    for timer in 1..TIMER_COUNT {
        fixture.write_lo(timer, 0xFFFF);
        fixture.write_hi(timer, 0x0004 | 0x0040 | 0x0080);
    }
    fixture.tick_raw(0x10000);
    let expected: Vec<(u8, u32)> = (0..4)
        .map(|timer| (GBA_IRQ_TIMER0 + timer as u8, 0))
        .collect();
    assert_eq!(fixture.host.irqs, expected);
    fixture.check("cascade IRQ order");
}

#[test]
fn count_up_uses_previous_overflow_only() {
    let mut fixture = Fixture::new();
    // Timer 1 counts up; timer 0 is disabled, so timer 1 must not move.
    fixture.write_lo(1, 0x8000);
    fixture.write_hi(1, 0x0004 | 0x0040 | 0x0080);
    fixture.tick(1_000_000);
    // Timer 2 counts up from timer 1, but timer 1 has no clock.
    fixture.write_lo(2, 0x0000);
    fixture.write_hi(2, 0x0004 | 0x0080);
    fixture.tick(1_000_000);
    fixture.read_lo(1);
    fixture.read_lo(2);
}

#[test]
fn cycle_delta_matches_c() {
    for relative in [0, 1, 13, 512] {
        let mut fixture = Fixture::new();
        fixture.set_relative(relative);
        fixture.write_lo(0, 0xFF00);
        fixture.write_hi(0, 0x0040 | 0x0080);
        fixture.tick(100);
        fixture.read_lo(0);
        fixture.write_lo(1, 0x0000);
        fixture.write_hi(1, 0x0040 | 0x0080);
        fixture.tick(97);
        fixture.read_lo(1);
        fixture.write_hi(1, 0x0040);
        fixture.tick(1500);
        fixture.set_relative(relative * 2);
        fixture.read_lo(0);
    }
}

#[test]
fn random_sequences_match_c() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut fixture = Fixture::new();
    for step in 0..4000 {
        match rng.range(10) {
            0 | 1 => {
                let timer = rng.range(TIMER_COUNT);
                let reload = rng.next() as u16;
                fixture.write_lo(timer, reload);
            }
            2..=4 => {
                let timer = rng.range(TIMER_COUNT);
                let reload = match rng.range(6) {
                    0 => 0x0000,
                    1 => 0xFFFF,
                    2 => 0xFFF0,
                    3 => 0x8000,
                    4 => 0x0100,
                    _ => rng.next() as u16,
                };
                fixture.write_lo(timer, reload);
                let control = (rng.next() as u16) | 0x0080;
                fixture.write_hi(timer, control);
            }
            5 => {
                let timer = rng.range(TIMER_COUNT);
                fixture.read_lo(timer);
            }
            6 => {
                fixture.write_hi(rng.range(TIMER_COUNT), rng.next() as u16);
            }
            7 => {
                let relative = (rng.next() % 21) as i32;
                fixture.set_relative(relative);
            }
            _ => {
                let cycles = rng.range(700) as i32;
                fixture.tick(cycles);
            }
        }
        // Every fixture operation already checks; repeat here to pin the step number in failures.
        if step % 97 == 0 {
            fixture.check("random periodic");
        }
    }
}

#[test]
fn prescaler_overflow_boundaries_match_c() {
    for (control, shift) in [(0x0000, 0_u32), (0x0001, 6), (0x0002, 8), (0x0003, 10)] {
        for reload in [0xFFFF_u16, 0xFFF0, 0x8000] {
            let mut fixture = Fixture::new();
            // Enable part-way through a prescaler tick to exercise alignment.
            fixture.tick(37);
            fixture.write_lo(0, reload);
            fixture.write_hi(0, control | 0x0040 | 0x0080);
            let period = (0x10000 - i32::from(reload)) << shift;
            fixture.tick(period - 1);
            fixture.read_lo(0);
            fixture.tick(1);
            fixture.read_lo(0);
            fixture.tick(period * 2 + 3);
            fixture.read_lo(0);
        }
    }
}

#[test]
fn same_deadline_fires_in_priority_order() {
    let mut fixture = Fixture::new();
    for timer in 0..TIMER_COUNT {
        fixture.write_lo(timer, 0x0000);
        fixture.write_hi(timer, 0x0040 | 0x0080);
    }
    fixture.tick_raw(0x10000);
    let expected: Vec<(u8, u32)> = (0..4)
        .map(|timer| (GBA_IRQ_TIMER0 + timer as u8, 0))
        .collect();
    assert_eq!(fixture.host.irqs, expected);
    fixture.check("same deadline order");
}

#[test]
fn count_up_is_ignored_for_timer_zero() {
    let mut fixture = Fixture::new();
    fixture.write_lo(0, 0xFFF0);
    fixture.write_hi(0, 0x0004 | 0x0040 | 0x0080);
    assert!(!fixture.timers.state(0).flags.count_up());
    fixture.tick(16);
    fixture.read_lo(0);
}
