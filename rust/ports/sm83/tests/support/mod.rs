//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! [`FlatMemory`] and [`TestIrq`] mirror the C oracle's flat memory and logging interrupt
//! handler. Both append to one shared log so callback ordering can be compared exactly. The
//! memory hash is updated on every write on both sides and is compared after each random step.

#![allow(dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use sm83::{CpuState, ExecutionState, Flags, InterruptHandler, Memory, Sm83};

pub const MEM_SIZE: usize = 0x10000;
pub const LOG_MAX: usize = 4096;

pub mod kind {
    pub const SET_ACTIVE_REGION: i32 = 1;
    pub const CPU_LOAD8: i32 = 2;
    pub const LOAD8: i32 = 3;
    pub const STORE8: i32 = 4;
    pub const IRQ_RESET: i32 = 20;
    pub const IRQ_PROCESS_EVENTS: i32 = 21;
    pub const IRQ_SET_INTERRUPTS: i32 = 22;
    pub const IRQ_VECTOR: i32 = 23;
    pub const IRQ_HALT: i32 = 24;
    pub const IRQ_STOP: i32 = 25;
    pub const HIT_ILLEGAL: i32 = 26;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogEntry {
    pub kind: i32,
    pub address: u32,
    pub value: i32,
    pub cycles: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OracleState {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub index: u16,
    pub t_multiplier: i32,
    pub cycles: i32,
    pub next_event: i32,
    pub execution_state: u8,
    pub halted: u8,
    pub bus: u8,
    pub condition: u8,
    pub irq_pending: u8,
    pub ime: u8,
    pub vector: u16,
    pub event_delay: i32,
    pub event_count: u32,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_reset(handle: *mut c_void);
    fn oracle_set_state(handle: *mut c_void, state: *const OracleState);
    fn oracle_get_state(handle: *const c_void, state: *mut OracleState);
    fn oracle_step_instruction(handle: *mut c_void) -> i32;
    fn oracle_tick(handle: *mut c_void);
    fn oracle_run(handle: *mut c_void);
    fn oracle_memory_write(handle: *mut c_void, address: u32, data: *const u8, length: usize);
    fn oracle_memory_read(handle: *const c_void, address: u32, data: *mut u8, length: usize);
    fn oracle_memory_hash(handle: *const c_void) -> u64;
    fn oracle_clear_log(handle: *mut c_void);
    fn oracle_log_count(handle: *const c_void) -> usize;
    fn oracle_log_get(handle: *const c_void, index: usize, entry: *mut LogEntry);
}

pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
pub const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// The hash update the C oracle applies on every byte written.
#[must_use]
pub fn hash_byte(hash: u64, byte: u8) -> u64 {
    (hash ^ u64::from(byte)).wrapping_mul(FNV_PRIME)
}

pub type Log = Rc<RefCell<Vec<LogEntry>>>;

fn push_log(log: &Log, kind: i32, address: u32, value: i32, cycles: i32) {
    let mut log = log.borrow_mut();
    if log.len() < LOG_MAX {
        log.push(LogEntry {
            kind,
            address,
            value,
            cycles,
        });
    }
}

/// The shared flat-memory bytes and their write-sequence hash.
pub struct MemInner {
    pub bytes: Vec<u8>,
    pub hash: u64,
}

impl MemInner {
    #[must_use]
    pub fn new() -> Self {
        let mut hash = FNV_OFFSET;
        for _ in 0..MEM_SIZE {
            hash = hash_byte(hash, 0);
        }
        Self {
            bytes: vec![0; MEM_SIZE],
            hash,
        }
    }

    pub fn poke(&mut self, address: u16, value: u8) {
        self.bytes[usize::from(address)] = value;
        self.hash = hash_byte(self.hash, value);
    }

    pub fn write(&mut self, address: u32, data: &[u8]) {
        for (offset, &byte) in data.iter().enumerate() {
            self.poke((address as u16).wrapping_add(offset as u16), byte);
        }
    }
}

impl Default for MemInner {
    fn default() -> Self {
        Self::new()
    }
}

/// The safe-side memory seam.
pub struct FlatMemory {
    pub state: Rc<RefCell<MemInner>>,
    pub log: Log,
}

impl Memory for FlatMemory {
    fn cpu_load8(&mut self, cpu: &mut CpuState, address: u16) -> u8 {
        push_log(
            &self.log,
            kind::CPU_LOAD8,
            u32::from(address),
            0,
            cpu.cycles,
        );
        self.state.borrow().bytes[usize::from(address)]
    }

    fn load8(&mut self, cpu: &mut CpuState, address: u16) -> u8 {
        push_log(&self.log, kind::LOAD8, u32::from(address), 0, cpu.cycles);
        self.state.borrow().bytes[usize::from(address)]
    }

    fn store8(&mut self, cpu: &mut CpuState, address: u16, value: u8) {
        self.state.borrow_mut().poke(address, value);
        push_log(
            &self.log,
            kind::STORE8,
            u32::from(address),
            i32::from(value as i8),
            cpu.cycles,
        );
    }

    fn set_active_region(&mut self, cpu: &mut CpuState, address: u16) {
        push_log(
            &self.log,
            kind::SET_ACTIVE_REGION,
            u32::from(address),
            0,
            cpu.cycles,
        );
    }
}

/// The shared interrupt-handler state.
pub struct IrqInner {
    pub log: Log,
    pub ime: bool,
    pub vector: u16,
    pub event_delay: i32,
    pub event_count: u32,
}

impl Default for IrqInner {
    fn default() -> Self {
        Self {
            log: Rc::new(RefCell::new(Vec::new())),
            ime: false,
            vector: 0x40,
            event_delay: 16,
            event_count: 0,
        }
    }
}

/// The safe-side interrupt seam.
pub struct TestIrq {
    pub state: Rc<RefCell<IrqInner>>,
}

impl InterruptHandler for TestIrq {
    fn reset(&mut self, cpu: &mut CpuState) {
        let state = self.state.borrow();
        push_log(&state.log, kind::IRQ_RESET, 0, 0, cpu.cycles);
    }

    fn process_events(&mut self, cpu: &mut CpuState) {
        let mut state = self.state.borrow_mut();
        push_log(
            &state.log,
            kind::IRQ_PROCESS_EVENTS,
            0,
            i32::from(cpu.execution_state.0),
            cpu.cycles,
        );
        state.event_count = state.event_count.wrapping_add(1);
        cpu.next_event = cpu.cycles.wrapping_add(state.event_delay);
    }

    fn set_interrupts(&mut self, cpu: &mut CpuState, enable: bool) {
        let mut state = self.state.borrow_mut();
        state.ime = enable;
        push_log(
            &state.log,
            kind::IRQ_SET_INTERRUPTS,
            0,
            i32::from(enable),
            cpu.cycles,
        );
    }

    fn irq_vector(&mut self, cpu: &mut CpuState) -> u16 {
        let state = self.state.borrow();
        push_log(
            &state.log,
            kind::IRQ_VECTOR,
            0,
            i32::from(state.vector),
            cpu.cycles,
        );
        state.vector
    }

    fn halt(&mut self, cpu: &mut CpuState) {
        let state = self.state.borrow();
        push_log(&state.log, kind::IRQ_HALT, 0, 0, cpu.cycles);
    }

    fn stop(&mut self, cpu: &mut CpuState) {
        let state = self.state.borrow();
        push_log(&state.log, kind::IRQ_STOP, 0, 0, cpu.cycles);
    }

    fn hit_illegal(&mut self, cpu: &mut CpuState) {
        let state = self.state.borrow();
        push_log(
            &state.log,
            kind::HIT_ILLEGAL,
            0,
            i32::from(cpu.bus),
            cpu.cycles,
        );
    }
}

impl OracleState {
    /// Reads the complete observable state of the Rust CPU.
    #[must_use]
    pub fn from_rust(cpu: &Sm83, irq: &IrqInner) -> Self {
        Self {
            a: cpu.state.regs.a,
            f: cpu.state.regs.f.0,
            b: cpu.state.regs.b,
            c: cpu.state.regs.c,
            d: cpu.state.regs.d,
            e: cpu.state.regs.e,
            h: cpu.state.regs.h,
            l: cpu.state.regs.l,
            sp: cpu.state.regs.sp,
            pc: cpu.state.regs.pc,
            index: cpu.state.index,
            t_multiplier: cpu.state.t_multiplier,
            cycles: cpu.state.cycles,
            next_event: cpu.state.next_event,
            execution_state: cpu.state.execution_state.0,
            halted: u8::from(cpu.state.halted),
            bus: cpu.state.bus,
            condition: u8::from(cpu.state.condition),
            irq_pending: u8::from(cpu.state.irq_pending),
            ime: u8::from(irq.ime),
            vector: irq.vector,
            event_delay: irq.event_delay,
            event_count: irq.event_count,
        }
    }

    /// Applies this state to the Rust CPU and interrupt handler.
    pub fn apply(&self, cpu: &mut Sm83, irq: &mut IrqInner) {
        cpu.state.regs.a = self.a;
        cpu.state.regs.f = Flags(self.f);
        cpu.state.regs.b = self.b;
        cpu.state.regs.c = self.c;
        cpu.state.regs.d = self.d;
        cpu.state.regs.e = self.e;
        cpu.state.regs.h = self.h;
        cpu.state.regs.l = self.l;
        cpu.state.regs.sp = self.sp;
        cpu.state.regs.pc = self.pc;
        cpu.state.index = self.index;
        cpu.state.t_multiplier = self.t_multiplier;
        cpu.state.cycles = self.cycles;
        cpu.state.next_event = self.next_event;
        cpu.state.execution_state = ExecutionState(self.execution_state);
        cpu.state.halted = self.halted != 0;
        cpu.state.bus = self.bus;
        cpu.state.condition = self.condition != 0;
        cpu.state.irq_pending = self.irq_pending != 0;
        irq.ime = self.ime != 0;
        irq.vector = self.vector;
        irq.event_delay = self.event_delay;
        irq.event_count = self.event_count;
    }
}

/// A C oracle handle paired with the equivalent Rust CPU, memory and interrupt state.
pub struct Fixture {
    pub handle: *mut c_void,
    pub cpu: Sm83,
    pub mem: Rc<RefCell<MemInner>>,
    pub log: Log,
    pub irq: Rc<RefCell<IrqInner>>,
}

impl Fixture {
    #[must_use]
    pub fn new() -> Self {
        let handle = unsafe { oracle_new() };
        assert!(!handle.is_null(), "oracle_new failed");
        let log: Log = Rc::new(RefCell::new(Vec::new()));
        let mem = Rc::new(RefCell::new(MemInner::new()));
        let irq = Rc::new(RefCell::new(IrqInner {
            log: log.clone(),
            ime: false,
            vector: 0x40,
            event_delay: 16,
            event_count: 0,
        }));
        let memory = FlatMemory {
            state: mem.clone(),
            log: log.clone(),
        };
        let interrupt = TestIrq { state: irq.clone() };
        Self {
            handle,
            cpu: Sm83::new(memory, interrupt),
            mem,
            log,
            irq,
        }
    }

    /// Seeds the identical state into the C oracle and the Rust CPU.
    pub fn set_state(&mut self, state: &OracleState) {
        unsafe { oracle_set_state(self.handle, state) };
        let mut irq = self.irq.borrow_mut();
        state.apply(&mut self.cpu, &mut irq);
    }

    /// Reads the C oracle's observable state.
    #[must_use]
    pub fn c_state(&self) -> OracleState {
        let mut state = OracleState::default();
        unsafe { oracle_get_state(self.handle, &mut state) };
        state
    }

    /// Reads the Rust CPU's observable state.
    #[must_use]
    pub fn rust_state(&self) -> OracleState {
        let irq = self.irq.borrow();
        OracleState::from_rust(&self.cpu, &irq)
    }

    /// Writes the same bytes into both memories, updating both hashes identically.
    pub fn write_memory(&mut self, address: u32, data: &[u8]) {
        unsafe { oracle_memory_write(self.handle, address, data.as_ptr(), data.len()) };
        self.mem.borrow_mut().write(address, data);
    }

    /// Writes one byte into both memories.
    pub fn poke(&mut self, address: u16, value: u8) {
        self.write_memory(u32::from(address), &[value]);
    }

    /// Clears both callback logs.
    pub fn clear_log(&mut self) {
        unsafe { oracle_clear_log(self.handle) };
        self.log.borrow_mut().clear();
    }

    /// The C oracle's log.
    #[must_use]
    pub fn c_log(&self) -> Vec<LogEntry> {
        let count = unsafe { oracle_log_count(self.handle) };
        (0..count)
            .map(|index| {
                let mut entry = LogEntry::default();
                unsafe { oracle_log_get(self.handle, index, &mut entry) };
                entry
            })
            .collect()
    }

    /// Runs one instruction on both sides and returns the tick count.
    pub fn step_instruction(&mut self) -> i32 {
        self.clear_log();
        let c_ticks = unsafe { oracle_step_instruction(self.handle) };
        let mut rust_ticks = 0;
        loop {
            self.cpu.tick();
            rust_ticks += 1;
            if self.cpu.state.execution_state == ExecutionState::FETCH || rust_ticks >= 1024 {
                break;
            }
        }
        assert_eq!(c_ticks, rust_ticks, "tick count differs");
        c_ticks
    }

    /// Runs one `SM83Tick` on both sides.
    pub fn tick(&mut self) {
        self.clear_log();
        unsafe { oracle_tick(self.handle) };
        self.cpu.tick();
    }

    /// Runs `SM83Run` on both sides.
    pub fn run(&mut self) {
        self.clear_log();
        unsafe { oracle_run(self.handle) };
        self.cpu.run();
    }

    /// Calls `SM83Reset` on both sides.
    pub fn reset(&mut self) {
        self.clear_log();
        unsafe { oracle_reset(self.handle) };
        self.cpu.reset();
    }

    /// Compares the complete 64 KiB memory.
    pub fn assert_memory_equal(&self) {
        let mut c_memory = vec![0u8; MEM_SIZE];
        unsafe {
            oracle_memory_read(self.handle, 0, c_memory.as_mut_ptr(), MEM_SIZE);
        }
        assert_eq!(c_memory, self.mem.borrow().bytes, "memory contents differ");
    }

    /// Compares the write-sequence hashes.
    pub fn assert_hash_equal(&self) {
        let c_hash = unsafe { oracle_memory_hash(self.handle) };
        assert_eq!(c_hash, self.mem.borrow().hash, "memory hash differs");
    }

    /// Compares the callback logs.
    pub fn assert_logs_equal(&self) {
        let c_log = self.c_log();
        let rust_log = self.log.borrow();
        assert_eq!(c_log, *rust_log, "callback log differs");
    }

    /// Compares every observable CPU field.
    pub fn assert_state_equal(&self, context: &str) {
        let c_state = self.c_state();
        let rust_state = self.rust_state();
        assert_eq!(c_state, rust_state, "CPU state differs after {context}");
    }

    /// Runs one instruction and compares state, memory and the callback log.
    pub fn assert_step_equal(&mut self, context: &str) {
        self.step_instruction();
        self.assert_state_equal(context);
        self.assert_logs_equal();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_free(self.handle) };
    }
}

impl Default for Fixture {
    fn default() -> Self {
        Self::new()
    }
}
