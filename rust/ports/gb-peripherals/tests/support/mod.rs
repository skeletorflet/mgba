//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! [`FakeMachine`] is the `struct GB` the C code sees: the I/O page, `doubleSpeed`, the CPU
//! execution state, the cycle delta, and the IRQ/audio counters. [`FakeDriver`] mirrors the
//! logging `GBSIODriver`. [`TimerFixture`] and [`SioFixture`] seed the same state into the C
//! oracle and the Rust port, drive both with identical calls and compare the full observable
//! state after every step.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr;
use std::rc::Rc;

use gb_peripherals::cheats::{self, CheatDevice};
use gb_peripherals::sio::{GB_REG_SB, GB_REG_SC, Sio, SioDriver, SioHost};
use gb_peripherals::timer::{SerializedTimer, Timer, TimerHost};

pub const IO_SIZE: usize = 0x100;
pub const LOG_CAPACITY: usize = 512;
pub const MEMORY_SIZE: usize = 0x10000;

pub mod sio_log {
    pub const INIT: i32 = 1;
    pub const DEINIT: i32 = 2;
    pub const WRITE_SB: i32 = 3;
    pub const WRITE_SC: i32 = 4;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerState {
    pub next_div: i32,
    pub internal_div: u32,
    pub tima_period: u32,
    pub update_in: i32,
    pub irq_in: i32,
    pub update_scheduled: u8,
    pub irq_scheduled: u8,
    pub double_speed: u8,
    pub execution_state: i32,
    pub relative_cycles: i32,
    pub master_cycles: u32,
    pub io: [u8; IO_SIZE],
    pub irq_updates: u32,
    pub audio_frames: u32,
}

impl Default for TimerState {
    fn default() -> Self {
        Self {
            next_div: 0,
            internal_div: 0,
            tima_period: 0,
            update_in: 0,
            irq_in: 0,
            update_scheduled: 0,
            irq_scheduled: 0,
            double_speed: 0,
            execution_state: 0,
            relative_cycles: 0,
            master_cycles: 0,
            io: [0; IO_SIZE],
            irq_updates: 0,
            audio_frames: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SerializedTimerC {
    pub next_div: u32,
    pub internal_div: u32,
    pub tima_period: u8,
    pub next_event: u32,
    pub next_irq: u32,
    pub irq_pending: u8,
    pub event_when: i32,
    pub irq_when: i32,
}

#[derive(Clone)]
#[repr(C)]
pub struct SioState {
    pub period: i32,
    pub remaining_bits: i32,
    pub next_event: i32,
    pub pending_sb: u8,
    pub double_speed: u8,
    pub relative_cycles: i32,
    pub master_cycles: u32,
    pub io: [u8; IO_SIZE],
    pub event_in: i32,
    pub event_scheduled: u8,
    pub driver_attached: u8,
    pub irq_updates: u32,
    pub log_count: u32,
    pub log_kind: [i32; LOG_CAPACITY],
    pub log_value: [i32; LOG_CAPACITY],
}

impl Default for SioState {
    fn default() -> Self {
        Self {
            period: 0,
            remaining_bits: 0,
            next_event: 0,
            pending_sb: 0,
            double_speed: 0,
            relative_cycles: 0,
            master_cycles: 0,
            io: [0; IO_SIZE],
            event_in: 0,
            event_scheduled: 0,
            driver_attached: 0,
            irq_updates: 0,
            log_count: 0,
            log_kind: [0; LOG_CAPACITY],
            log_value: [0; LOG_CAPACITY],
        }
    }
}

impl std::fmt::Debug for SioState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SioState")
            .field("period", &self.period)
            .field("remaining_bits", &self.remaining_bits)
            .field("next_event", &self.next_event)
            .field("pending_sb", &self.pending_sb)
            .field("double_speed", &self.double_speed)
            .field("relative_cycles", &self.relative_cycles)
            .field("master_cycles", &self.master_cycles)
            .field("io", &self.io)
            .field("event_in", &self.event_in)
            .field("event_scheduled", &self.event_scheduled)
            .field("driver_attached", &self.driver_attached)
            .field("irq_updates", &self.irq_updates)
            .field("logs", &self.logs_vec())
            .finish()
    }
}

impl PartialEq for SioState {
    fn eq(&self, other: &Self) -> bool {
        self.period == other.period
            && self.remaining_bits == other.remaining_bits
            && self.next_event == other.next_event
            && self.pending_sb == other.pending_sb
            && self.double_speed == other.double_speed
            && self.relative_cycles == other.relative_cycles
            && self.master_cycles == other.master_cycles
            && self.io == other.io
            && self.event_in == other.event_in
            && self.event_scheduled == other.event_scheduled
            && self.driver_attached == other.driver_attached
            && self.irq_updates == other.irq_updates
            && self.logs_vec() == other.logs_vec()
    }
}

impl Eq for SioState {}

impl SioState {
    pub fn logs_vec(&self) -> Vec<(i32, i32)> {
        (0..self.log_count as usize)
            .map(|i| (self.log_kind[i], self.log_value[i]))
            .collect()
    }
}

unsafe extern "C" {
    fn oracle_input_platform() -> *const c_char;
    fn oracle_input_nkeys() -> usize;
    fn oracle_input_key(index: usize) -> *const c_char;
    fn oracle_input_hat_up() -> c_int;
    fn oracle_input_hat_right() -> c_int;
    fn oracle_input_hat_down() -> c_int;
    fn oracle_input_hat_left() -> c_int;

    fn oracle_timer_new() -> *mut c_void;
    fn oracle_timer_free(handle: *mut c_void);
    fn oracle_timer_set_state(handle: *mut c_void, state: *const TimerState);
    fn oracle_timer_get_state(handle: *mut c_void, state: *mut TimerState);
    fn oracle_timer_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_timer_div_reset(handle: *mut c_void);
    fn oracle_timer_write_tac(handle: *mut c_void, tac: u8) -> u8;
    fn oracle_timer_next_event(handle: *mut c_void) -> i32;
    fn oracle_timer_current_time(handle: *mut c_void) -> i32;
    fn oracle_timer_serialize(handle: *mut c_void, out: *mut SerializedTimerC);
    fn oracle_timer_deserialize(handle: *mut c_void, input: *const SerializedTimerC);

    fn oracle_sio_new() -> *mut c_void;
    fn oracle_sio_free(handle: *mut c_void);
    fn oracle_sio_reset(handle: *mut c_void);
    fn oracle_sio_set_driver(handle: *mut c_void, attached: c_int, init_ok: c_int);
    fn oracle_sio_set_state(handle: *mut c_void, state: *const SioState);
    fn oracle_sio_get_state(handle: *mut c_void, state: *mut SioState);
    fn oracle_sio_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_sio_write_sb(handle: *mut c_void, value: u8);
    fn oracle_sio_write_sc(handle: *mut c_void, value: u8);
    fn oracle_sio_next_event(handle: *mut c_void) -> i32;
    fn oracle_sio_current_time(handle: *mut c_void) -> i32;

    fn oracle_cheats_new(memory: *const u8, size: usize) -> *mut c_void;
    fn oracle_cheats_free(handle: *mut c_void);
    fn oracle_create_set(handle: *mut c_void, name: *const c_char) -> c_int;
    fn oracle_add_line(
        handle: *mut c_void,
        index: c_int,
        line: *const c_char,
        kind: c_int,
    ) -> c_int;
    fn oracle_set_enabled(handle: *mut c_void, index: c_int, enabled: c_int);
    fn oracle_cheat_count(handle: *mut c_void, index: c_int) -> usize;
    fn oracle_cheat_field(handle: *mut c_void, index: c_int, cheat: usize, field: c_int) -> i64;
    fn oracle_patch_count(handle: *mut c_void, index: c_int) -> usize;
    fn oracle_patch_field(handle: *mut c_void, index: c_int, patch: usize, field: c_int) -> i64;
    fn oracle_refresh(handle: *mut c_void, index: c_int);
    fn oracle_cheat_memory(handle: *mut c_void, out: *mut u8, size: usize);
}

fn cstr(value: *const c_char) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(value) }
        .to_string_lossy()
        .into_owned()
}

pub struct InputOracle;

impl InputOracle {
    pub fn platform() -> String {
        cstr(unsafe { oracle_input_platform() })
    }

    pub fn nkeys() -> usize {
        unsafe { oracle_input_nkeys() }
    }

    pub fn key(index: usize) -> String {
        cstr(unsafe { oracle_input_key(index) })
    }

    pub fn hat() -> (i32, i32, i32, i32) {
        unsafe {
            (
                oracle_input_hat_up(),
                oracle_input_hat_right(),
                oracle_input_hat_down(),
                oracle_input_hat_left(),
            )
        }
    }
}

/// The machine the timer and SIO ports run on.
#[derive(Clone, Debug)]
pub struct FakeMachine {
    pub io: [u8; IO_SIZE],
    pub double_speed: u32,
    pub execution_state: i32,
    pub relative_cycles: i32,
    pub irq_updates: u32,
    pub audio_frames: u32,
}

impl Default for FakeMachine {
    fn default() -> Self {
        Self {
            io: [0; IO_SIZE],
            double_speed: 0,
            execution_state: 3,
            relative_cycles: 0,
            irq_updates: 0,
            audio_frames: 0,
        }
    }
}

impl TimerHost for FakeMachine {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn execution_state(&self) -> i32 {
        self.execution_state
    }

    fn cycle_delta(&self) -> i32 {
        self.relative_cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[register as usize]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[register as usize] = value;
    }

    fn update_irqs(&mut self) {
        self.irq_updates += 1;
    }

    fn audio_update_frame(&mut self) {
        self.audio_frames += 1;
    }
}

impl SioHost for FakeMachine {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn cycle_delta(&self) -> i32 {
        self.relative_cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[register as usize]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[register as usize] = value;
    }

    fn update_irqs(&mut self) {
        self.irq_updates += 1;
    }
}

pub struct TimerFixture {
    oracle: *mut c_void,
    pub timer: Timer,
    pub host: FakeMachine,
}

impl TimerFixture {
    pub fn new() -> Self {
        let oracle = unsafe { oracle_timer_new() };
        assert!(!oracle.is_null());
        Self {
            oracle,
            timer: Timer::new(),
            host: FakeMachine::default(),
        }
    }

    /// Seeds both sides with `state` and reproduces the event deadlines relative to now.
    pub fn set(&mut self, state: &TimerState) {
        unsafe { oracle_timer_set_state(self.oracle, state) };

        self.host.io = state.io;
        self.host.double_speed = u32::from(state.double_speed);
        self.host.execution_state = state.execution_state;
        self.host.relative_cycles = state.relative_cycles;
        self.host.irq_updates = state.irq_updates;
        self.host.audio_frames = state.audio_frames;

        self.timer.deschedule_update();
        self.timer.deschedule_irq();
        self.timer.master_cycles = state.master_cycles as i32;
        self.timer.internal_div = state.internal_div;
        self.timer.next_div = state.next_div;
        self.timer.tima_period = state.tima_period;

        self.timer.schedule_update(&self.host, state.update_in);
        if state.update_scheduled == 0 {
            self.timer.deschedule_update();
        }
        self.timer.schedule_irq(&self.host, state.irq_in);
        if state.irq_scheduled == 0 {
            self.timer.deschedule_irq();
        }
    }

    pub fn oracle_state(&self) -> TimerState {
        let mut state = TimerState::default();
        unsafe { oracle_timer_get_state(self.oracle, &mut state) };
        state
    }

    pub fn rust_state(&self) -> TimerState {
        TimerState {
            next_div: self.timer.next_div,
            internal_div: self.timer.internal_div,
            tima_period: self.timer.tima_period,
            update_in: self
                .timer
                .update_when()
                .wrapping_sub(self.timer.current_time(&self.host)),
            irq_in: self
                .timer
                .irq_when()
                .wrapping_sub(self.timer.current_time(&self.host)),
            update_scheduled: u8::from(self.timer.update_scheduled()),
            irq_scheduled: u8::from(self.timer.irq_scheduled()),
            double_speed: self.host.double_speed as u8,
            execution_state: self.host.execution_state,
            relative_cycles: self.host.relative_cycles,
            master_cycles: self.timer.master_cycles as u32,
            io: self.host.io,
            irq_updates: self.host.irq_updates,
            audio_frames: self.host.audio_frames,
        }
    }

    pub fn assert_state(&self, label: &str) {
        let oracle = self.oracle_state();
        let rust = self.rust_state();
        assert_eq!(oracle, rust, "timer state mismatch after {label}");
    }

    pub fn tick(&mut self, cycles: i32) -> i32 {
        let _ = unsafe { oracle_timer_tick(self.oracle, cycles) };
        let rust = self.timer.tick(&mut self.host, cycles);
        let oracle_next = unsafe { oracle_timer_next_event(self.oracle) };
        assert_eq!(
            oracle_next,
            self.timer.next_event_time(&self.host),
            "timer next event mismatch after tick"
        );
        rust
    }

    pub fn div_reset(&mut self) {
        unsafe { oracle_timer_div_reset(self.oracle) };
        self.timer.div_reset(&mut self.host);
    }

    pub fn write_tac(&mut self, tac: u8) -> u8 {
        let oracle = unsafe { oracle_timer_write_tac(self.oracle, tac) };
        let rust = self.timer.write_tac(&mut self.host, tac);
        assert_eq!(oracle, rust, "timer TAC return mismatch");
        rust
    }

    pub fn oracle_serialize(&self) -> SerializedTimerC {
        let mut out = SerializedTimerC::default();
        unsafe { oracle_timer_serialize(self.oracle, &mut out) };
        out
    }

    pub fn rust_serialize(&self) -> SerializedTimer {
        self.timer.serialize(&self.host)
    }

    pub fn assert_serialized(&self) {
        let oracle = self.oracle_serialize();
        let rust = self.rust_serialize();
        assert_eq!(oracle.next_div, rust.next_div);
        assert_eq!(oracle.internal_div, rust.internal_div);
        assert_eq!(oracle.tima_period, rust.tima_period);
        assert_eq!(oracle.next_event, rust.next_event);
        assert_eq!(oracle.next_irq, rust.next_irq);
        assert_eq!(oracle.irq_pending != 0, rust.irq_pending);
        assert_eq!(
            oracle.event_when,
            self.timer.update_when(),
            "serialized update deadline mismatch"
        );
        assert_eq!(
            oracle.irq_when,
            self.timer.irq_when(),
            "serialized IRQ deadline mismatch"
        );
    }

    pub fn deserialize(&mut self, input: &SerializedTimer) {
        let c = SerializedTimerC {
            next_div: input.next_div,
            internal_div: input.internal_div,
            tima_period: input.tima_period,
            next_event: input.next_event,
            next_irq: input.next_irq,
            irq_pending: u8::from(input.irq_pending),
            event_when: 0,
            irq_when: 0,
        };
        unsafe { oracle_timer_deserialize(self.oracle, &c) };
        self.timer.deserialize(&mut self.host, input);
    }

    pub fn next_event(&self) -> i32 {
        unsafe { oracle_timer_next_event(self.oracle) }
    }

    pub fn current_time(&self) -> i32 {
        unsafe { oracle_timer_current_time(self.oracle) }
    }
}

impl Drop for TimerFixture {
    fn drop(&mut self) {
        unsafe { oracle_timer_free(self.oracle) };
    }
}

pub struct FakeDriver {
    pub init_ok: Rc<Cell<bool>>,
    pub log: Rc<RefCell<Vec<(i32, i32)>>>,
}

impl SioDriver for FakeDriver {
    fn init(&mut self) -> bool {
        self.log.borrow_mut().push((sio_log::INIT, 0));
        self.init_ok.get()
    }

    fn deinit(&mut self) {
        self.log.borrow_mut().push((sio_log::DEINIT, 0));
    }

    fn write_sb(&mut self, host: &mut dyn SioHost, value: u8) {
        host.write_io(GB_REG_SB, value);
        self.log
            .borrow_mut()
            .push((sio_log::WRITE_SB, i32::from(value)));
    }

    fn write_sc(&mut self, host: &mut dyn SioHost, value: u8) -> u8 {
        host.write_io(GB_REG_SC, value);
        self.log
            .borrow_mut()
            .push((sio_log::WRITE_SC, i32::from(value)));
        value
    }
}

pub struct SioFixture {
    oracle: *mut c_void,
    pub sio: Sio,
    pub host: FakeMachine,
    log: Rc<RefCell<Vec<(i32, i32)>>>,
    init_ok: Rc<Cell<bool>>,
}

impl SioFixture {
    pub fn new() -> Self {
        let oracle = unsafe { oracle_sio_new() };
        assert!(!oracle.is_null());
        Self {
            oracle,
            sio: Sio::new(),
            host: FakeMachine::default(),
            log: Rc::new(RefCell::new(Vec::new())),
            init_ok: Rc::new(Cell::new(true)),
        }
    }

    pub fn attach(&mut self, attached: bool, init_ok: bool) {
        // The C oracle has one driver object for the whole fixture; `GBSIOSetDriver` updates its
        // `initOk` even when the new attachment fails and the old pointer is kept. Sharing the
        // flag reproduces that.
        self.init_ok.set(init_ok);
        unsafe { oracle_sio_set_driver(self.oracle, i32::from(attached), i32::from(init_ok)) };
        if attached {
            self.sio.set_driver(Some(Box::new(FakeDriver {
                init_ok: self.init_ok.clone(),
                log: self.log.clone(),
            })));
        } else {
            self.sio.set_driver(None);
        }
    }

    /// Seeds both sides. Also clears both callback logs, matching the oracle.
    pub fn set(&mut self, state: &SioState) {
        unsafe { oracle_sio_set_state(self.oracle, state) };

        self.host.io = state.io;
        self.host.double_speed = u32::from(state.double_speed);
        self.host.relative_cycles = state.relative_cycles;
        self.host.irq_updates = state.irq_updates;

        self.sio.deschedule_event();
        self.sio.master_cycles = state.master_cycles as i32;
        self.sio.period = state.period;
        self.sio.remaining_bits = state.remaining_bits;
        self.sio.next_event = state.next_event;
        self.sio.pending_sb = state.pending_sb;
        self.sio.schedule_event(&self.host, state.event_in);
        if state.event_scheduled == 0 {
            self.sio.deschedule_event();
        }
        self.log.borrow_mut().clear();
    }

    pub fn oracle_state(&self) -> SioState {
        let mut state = SioState::default();
        unsafe { oracle_sio_get_state(self.oracle, &mut state) };
        state
    }

    pub fn rust_state(&self) -> SioState {
        let logs = self.log.borrow();
        let mut state = SioState {
            period: self.sio.period,
            remaining_bits: self.sio.remaining_bits,
            next_event: self.sio.next_event,
            pending_sb: self.sio.pending_sb,
            double_speed: self.host.double_speed as u8,
            relative_cycles: self.host.relative_cycles,
            master_cycles: self.sio.master_cycles as u32,
            io: self.host.io,
            event_in: self
                .sio
                .event_when()
                .wrapping_sub(self.sio.current_time(&self.host)),
            event_scheduled: u8::from(self.sio.event_scheduled()),
            driver_attached: u8::from(self.sio.has_driver()),
            irq_updates: self.host.irq_updates,
            log_count: logs.len() as u32,
            ..SioState::default()
        };
        for (i, &(kind, value)) in logs.iter().enumerate() {
            state.log_kind[i] = kind;
            state.log_value[i] = value;
        }
        state
    }

    pub fn assert_state(&self, label: &str) {
        let oracle = self.oracle_state();
        let rust = self.rust_state();
        assert_eq!(
            oracle.period, rust.period,
            "sio period mismatch after {label}"
        );
        assert_eq!(
            oracle.remaining_bits, rust.remaining_bits,
            "sio bits after {label}"
        );
        assert_eq!(
            oracle.next_event, rust.next_event,
            "sio nextEvent after {label}"
        );
        assert_eq!(
            oracle.pending_sb, rust.pending_sb,
            "sio pendingSB after {label}"
        );
        assert_eq!(oracle.double_speed, rust.double_speed);
        assert_eq!(oracle.relative_cycles, rust.relative_cycles);
        assert_eq!(oracle.master_cycles, rust.master_cycles);
        assert_eq!(oracle.io, rust.io, "sio I/O mismatch after {label}");
        assert_eq!(
            oracle.event_in, rust.event_in,
            "sio event time after {label}"
        );
        assert_eq!(
            oracle.event_scheduled, rust.event_scheduled,
            "sio event schedule after {label}"
        );
        assert_eq!(
            oracle.driver_attached, rust.driver_attached,
            "sio driver attachment after {label}"
        );
        assert_eq!(
            oracle.irq_updates, rust.irq_updates,
            "sio IRQs after {label}"
        );
        assert_eq!(
            oracle.logs_vec(),
            rust.logs_vec(),
            "sio driver callback log after {label}"
        );
    }

    pub fn tick(&mut self, cycles: i32) -> i32 {
        let _ = unsafe { oracle_sio_tick(self.oracle, cycles) };
        let rust = self.sio.tick(&mut self.host, cycles);
        let oracle_next = unsafe { oracle_sio_next_event(self.oracle) };
        assert_eq!(
            oracle_next,
            self.sio.next_event_time(&self.host),
            "sio next event mismatch after tick"
        );
        rust
    }

    pub fn write_sb(&mut self, value: u8) {
        unsafe { oracle_sio_write_sb(self.oracle, value) };
        self.sio.write_sb(&mut self.host, value);
    }

    pub fn write_sc(&mut self, value: u8) {
        unsafe { oracle_sio_write_sc(self.oracle, value) };
        self.sio.write_sc(&mut self.host, value);
    }

    pub fn reset(&mut self) {
        unsafe { oracle_sio_reset(self.oracle) };
        self.sio.reset();
    }
}

impl Drop for SioFixture {
    fn drop(&mut self) {
        unsafe { oracle_sio_free(self.oracle) };
    }
}

/// Flat memory for the cheat device, forwarding raw access to the bus like the C fake core.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestMemory {
    pub data: Vec<u8>,
}

impl TestMemory {
    pub fn new(data: Vec<u8>) -> Self {
        Self { data }
    }
}

impl cheats::Memory for TestMemory {
    fn read8(&mut self, address: u32) -> u8 {
        self.data.get(address as usize).copied().unwrap_or(0)
    }

    fn read16(&mut self, address: u32) -> u16 {
        u16::from(self.read8(address)) | (u16::from(self.read8(address + 1)) << 8)
    }

    fn read32(&mut self, address: u32) -> u32 {
        u32::from(self.read8(address))
            | (u32::from(self.read8(address + 1)) << 8)
            | (u32::from(self.read8(address + 2)) << 16)
            | (u32::from(self.read8(address + 3)) << 24)
    }

    fn write8(&mut self, address: u32, value: u8) {
        if let Some(slot) = self.data.get_mut(address as usize) {
            *slot = value;
        }
    }

    fn write16(&mut self, address: u32, value: u16) {
        self.write8(address, value as u8);
        self.write8(address + 1, (value >> 8) as u8);
    }

    fn write32(&mut self, address: u32, value: u32) {
        self.write8(address, value as u8);
        self.write8(address + 1, (value >> 8) as u8);
        self.write8(address + 2, (value >> 16) as u8);
        self.write8(address + 3, (value >> 24) as u8);
    }

    fn memory_block(&mut self, _address: u32) -> Option<cheats::MemoryBlock> {
        Some(cheats::MemoryBlock {
            start: 0,
            size: MEMORY_SIZE as u32,
            max_segment: 1,
        })
    }
}

pub struct CheatFixture {
    oracle: *mut c_void,
    pub device: CheatDevice,
    pub memory: TestMemory,
    initial: Vec<u8>,
}

impl CheatFixture {
    pub fn new(initial: Vec<u8>) -> Self {
        assert_eq!(initial.len(), MEMORY_SIZE);
        let oracle = unsafe { oracle_cheats_new(initial.as_ptr(), initial.len()) };
        assert!(!oracle.is_null());
        Self {
            oracle,
            device: gb_peripherals::cheats::create_device(),
            memory: TestMemory::new(initial.clone()),
            initial,
        }
    }

    pub fn create_set(&mut self, name: Option<&str>) -> usize {
        let name = name.map(|name| CString::new(name).unwrap());
        let index = unsafe {
            oracle_create_set(
                self.oracle,
                name.as_ref().map_or(ptr::null(), |name| name.as_ptr()),
            )
        };
        assert!(index >= 0);
        let set = self
            .device
            .create_set(name.as_deref().and_then(|n| n.to_str().ok()));
        self.device.add_set(set);
        index as usize
    }

    pub fn add_line(&mut self, index: usize, line: &str, kind: i32) -> bool {
        let line = CString::new(line).unwrap();
        let oracle =
            unsafe { oracle_add_line(self.oracle, index as c_int, line.as_ptr(), kind) != 0 };
        let rust = self.device.sets[index].add_line(line.to_str().unwrap(), kind);
        assert_eq!(oracle, rust, "cheat add_line result mismatch for {line:?}");
        oracle
    }

    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        unsafe { oracle_set_enabled(self.oracle, index as c_int, c_int::from(enabled)) };
        self.device.set_enabled(index, enabled);
    }

    pub fn assert_parsed(&self, index: usize, label: &str) {
        let oracle_count = unsafe { oracle_cheat_count(self.oracle, index as c_int) };
        let rust_count = self.device.sets[index].data.list.len();
        assert_eq!(
            oracle_count, rust_count,
            "cheat count mismatch after {label}"
        );
        for cheat in 0..oracle_count {
            let expected: Vec<i64> = (0..8)
                .map(|field| unsafe {
                    oracle_cheat_field(self.oracle, index as c_int, cheat, field)
                })
                .collect();
            let entry = &self.device.sets[index].data.list[cheat];
            let actual = [
                entry.type_ as i64,
                i64::from(entry.width),
                i64::from(entry.address),
                i64::from(entry.operand),
                i64::from(entry.repeat),
                i64::from(entry.negative_repeat),
                i64::from(entry.address_offset),
                i64::from(entry.operand_offset),
            ];
            assert_eq!(expected, actual, "cheat {cheat} mismatch after {label}");
        }

        let oracle_patches = unsafe { oracle_patch_count(self.oracle, index as c_int) };
        let rust_patches = self.device.sets[index].data.rom_patches.len();
        assert_eq!(
            oracle_patches, rust_patches,
            "patch count mismatch after {label}"
        );
        for patch in 0..oracle_patches {
            let expected: Vec<i64> = (0..7)
                .map(|field| unsafe {
                    oracle_patch_field(self.oracle, index as c_int, patch, field)
                })
                .collect();
            let entry = &self.device.sets[index].data.rom_patches[patch];
            let actual = [
                i64::from(entry.address),
                i64::from(entry.segment),
                i64::from(entry.value),
                i64::from(entry.width),
                i64::from(entry.applied),
                i64::from(entry.check_value),
                i64::from(entry.check),
            ];
            assert_eq!(expected, actual, "patch {patch} mismatch after {label}");
        }
    }

    pub fn refresh(&mut self, index: usize) {
        unsafe { oracle_refresh(self.oracle, index as c_int) };
        self.device.refresh(index, &mut self.memory);
    }

    pub fn assert_memory(&self, label: &str) {
        let mut oracle = vec![0u8; self.initial.len()];
        unsafe { oracle_cheat_memory(self.oracle, oracle.as_mut_ptr(), oracle.len()) };
        assert_eq!(
            oracle, self.memory.data,
            "cheat memory mismatch after {label}"
        );
    }
}

impl Drop for CheatFixture {
    fn drop(&mut self) {
        unsafe { oracle_cheats_free(self.oracle) };
    }
}

/// Deterministic xorshift generator for the random differential sequences.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    pub fn range(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    pub fn next_u8(&mut self) -> u8 {
        self.next() as u8
    }

    pub fn next_i32(&mut self) -> i32 {
        self.next() as i32
    }
}
