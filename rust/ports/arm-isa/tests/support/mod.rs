//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! `FlatMemory`, `TestIrq` and `TestCoprocessor` mirror the C oracle's flat memory, interrupt
//! handler and coprocessor slots. All three append to one shared log so callback ordering can be
//! compared exactly.

#![allow(dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use arm_core::{
    AccessSource, CpuState, ExecutionMode, InterruptHandler, LsmDirection, PrivilegeMode,
};
use arm_isa::{ArmMemory, Coprocessor, Cpu};

pub const MEM_SIZE: usize = 0x10000;
pub const LOG_MAX: usize = 4096;

pub mod kind {
    pub const SET_ACTIVE_REGION: i32 = 1;
    pub const LOAD32: i32 = 2;
    pub const LOAD16: i32 = 3;
    pub const LOAD8: i32 = 4;
    pub const STORE32: i32 = 5;
    pub const STORE16: i32 = 6;
    pub const STORE8: i32 = 7;
    pub const STALL: i32 = 8;
    pub const LOAD_MULTIPLE: i32 = 9;
    pub const STORE_MULTIPLE: i32 = 10;
    pub const IRQ_RESET: i32 = 20;
    pub const IRQ_PROCESS_EVENTS: i32 = 21;
    pub const IRQ_READ_CPSR: i32 = 22;
    pub const SWI16: i32 = 23;
    pub const SWI32: i32 = 24;
    pub const HIT_ILLEGAL: i32 = 25;
    pub const BKPT16: i32 = 26;
    pub const BKPT32: i32 = 27;
    pub const HIT_STUB: i32 = 28;
    pub const MRC: i32 = 50;
    pub const MCR: i32 = 51;
    pub const CDP: i32 = 52;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogEntry {
    pub kind: i32,
    pub address: u32,
    pub value: i32,
    pub cycles: i32,
}

pub type TestLog = Rc<RefCell<Vec<LogEntry>>>;

fn push_log(log: &TestLog, kind: i32, address: u32, value: i32, cycles: i32) {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemState {
    pub active_mask: u32,
    pub active_seq_cycles32: u32,
    pub active_seq_cycles16: u32,
    pub active_nonseq_cycles32: u32,
    pub active_nonseq_cycles16: u32,
    pub access_source: AccessSource,
}

impl Default for MemState {
    fn default() -> Self {
        Self {
            active_mask: (MEM_SIZE - 1) as u32,
            active_seq_cycles32: 2,
            active_seq_cycles16: 1,
            active_nonseq_cycles32: 4,
            active_nonseq_cycles16: 2,
            access_source: AccessSource::Program,
        }
    }
}

fn cycle_value(cycles: &Option<&mut i32>) -> i32 {
    cycles.as_ref().map_or(-1, |counter| **counter)
}

fn offset(address: u32) -> usize {
    address as usize & (MEM_SIZE - 1)
}

/// Flat memory plus the waitstate fields of `struct ARMMemory`.
pub struct FlatMemory {
    pub bytes: Rc<RefCell<Vec<u8>>>,
    pub state: Rc<RefCell<MemState>>,
    pub log: TestLog,
}

impl FlatMemory {
    pub fn new(log: TestLog) -> Self {
        Self {
            bytes: Rc::new(RefCell::new(vec![0; MEM_SIZE + 8])),
            state: Rc::new(RefCell::new(MemState::default())),
            log,
        }
    }

    fn record(&self, kind: i32, address: u32, value: i32, cycles: i32) {
        push_log(&self.log, kind, address, value, cycles);
    }

    fn read8(&self, address: u32) -> u8 {
        self.bytes.borrow()[offset(address)]
    }

    fn read16(&self, address: u32) -> u16 {
        let bytes = self.bytes.borrow();
        let start = offset(address);
        u16::from_le_bytes([bytes[start], bytes[start + 1]])
    }

    fn read32(&self, address: u32) -> u32 {
        let bytes = self.bytes.borrow();
        let start = offset(address);
        u32::from_le_bytes([
            bytes[start],
            bytes[start + 1],
            bytes[start + 2],
            bytes[start + 3],
        ])
    }

    fn write8(&self, address: u32, value: u8) {
        self.bytes.borrow_mut()[offset(address)] = value;
    }

    fn write16(&self, address: u32, value: u16) {
        let mut bytes = self.bytes.borrow_mut();
        let start = offset(address);
        bytes[start..start + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn write32(&self, address: u32, value: u32) {
        let mut bytes = self.bytes.borrow_mut();
        let start = offset(address);
        bytes[start..start + 4].copy_from_slice(&value.to_le_bytes());
    }
}

impl ArmMemory for FlatMemory {
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = self.read32(address);
        self.record(kind::LOAD32, address, value as i32, cycle_value(&cycles));
        value
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = self.read16(address);
        self.record(
            kind::LOAD16,
            address,
            u32::from(value) as i32,
            cycle_value(&cycles),
        );
        u32::from(value)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = self.read8(address);
        self.record(kind::LOAD8, address, i32::from(value), cycle_value(&cycles));
        u32::from(value)
    }

    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>) {
        self.write32(address, value as u32);
        self.record(kind::STORE32, address, value, cycle_value(&cycles));
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        self.write16(address, value as u16);
        self.record(
            kind::STORE16,
            address,
            i32::from(value),
            cycle_value(&cycles),
        );
    }

    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>) {
        self.write8(address, value as u8);
        self.record(
            kind::STORE8,
            address,
            i32::from(value),
            cycle_value(&cycles),
        );
    }

    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        _direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        let mut value = 0;
        for register in 0..16 {
            if mask & (1 << register) != 0 {
                value = self.read32(base_address.wrapping_add((register as u32) * 4));
            }
        }
        self.record(
            kind::LOAD_MULTIPLE,
            base_address,
            mask,
            cycle_value(&cycles),
        );
        value
    }

    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        for register in 0..16 {
            if mask & (1 << register) != 0 {
                self.write32(
                    base_address.wrapping_add((register as u32) * 4),
                    register as u32,
                );
            }
        }
        self.record(
            kind::STORE_MULTIPLE,
            base_address,
            mask,
            cycle_value(&cycles),
        );
        base_address
            .wrapping_add(((mask as u32) & 0xFFFF) << 2)
            .wrapping_add(direction as u32)
    }

    fn active_mask(&self) -> u32 {
        self.state.borrow().active_mask
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.state.borrow().active_seq_cycles32
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.state.borrow().active_seq_cycles16
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.state.borrow().active_nonseq_cycles32
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.state.borrow().active_nonseq_cycles16
    }

    fn set_active_region(&mut self, address: u32) {
        self.record(kind::SET_ACTIVE_REGION, address, 0, -1);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.read32(address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        u32::from(self.read16(address))
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        let mut state = self.state.borrow_mut();
        if thumb {
            state.active_mask |= 2;
        } else {
            state.active_mask &= !2;
        }
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.record(kind::STALL, 0, wait, -1);
        wait
    }

    fn access_source(&self) -> AccessSource {
        self.state.borrow().access_source
    }

    fn set_access_source(&mut self, source: AccessSource) {
        self.state.borrow_mut().access_source = source;
    }
}

/// Logging interrupt handler used by every test.
pub struct TestIrq {
    pub log: TestLog,
}

impl InterruptHandler for TestIrq {
    fn reset(&mut self, cpu: &mut CpuState) {
        push_log(&self.log, kind::IRQ_RESET, 0, 0, cpu.cycles);
    }

    fn process_events(&mut self, cpu: &mut CpuState) {
        push_log(&self.log, kind::IRQ_PROCESS_EVENTS, 0, 0, cpu.cycles);
    }

    fn read_cpsr(&mut self, cpu: &mut CpuState) {
        push_log(&self.log, kind::IRQ_READ_CPSR, 0, 0, cpu.cycles);
    }

    fn swi16(&mut self, cpu: &mut CpuState, immediate: i32) {
        push_log(&self.log, kind::SWI16, 0, immediate, cpu.cycles);
    }

    fn swi32(&mut self, cpu: &mut CpuState, immediate: i32) {
        push_log(&self.log, kind::SWI32, 0, immediate, cpu.cycles);
    }

    fn hit_illegal(&mut self, cpu: &mut CpuState, opcode: u32) {
        push_log(&self.log, kind::HIT_ILLEGAL, 0, opcode as i32, cpu.cycles);
    }

    fn bkpt16(&mut self, cpu: &mut CpuState, immediate: i32) {
        push_log(&self.log, kind::BKPT16, 0, immediate, cpu.cycles);
    }

    fn bkpt32(&mut self, cpu: &mut CpuState, immediate: i32) {
        push_log(&self.log, kind::BKPT32, 0, immediate, cpu.cycles);
    }

    fn hit_stub(&mut self, cpu: &mut CpuState, opcode: u32) {
        push_log(&self.log, kind::HIT_STUB, 0, opcode as i32, cpu.cycles);
    }
}

fn coprocessor_address(crn: u32, crm: u32, opcode1: u32, opcode2: u32) -> u32 {
    (crn << 16) | (crm << 8) | (opcode1 << 4) | opcode2
}

fn mrc_value(crn: u32, crm: u32, opcode1: u32, opcode2: u32) -> i32 {
    ((crn << 24) ^ (crm << 16) ^ (opcode1 << 8) ^ opcode2 ^ 0x5A5A_5A5A) as i32
}

/// Logging coprocessor installed in all sixteen slots.
pub struct TestCoprocessor {
    pub log: TestLog,
}

impl Coprocessor for TestCoprocessor {
    fn mrc(&mut self, cpu: &mut CpuState, crn: u32, crm: u32, opcode1: u32, opcode2: u32) -> i32 {
        let value = mrc_value(crn, crm, opcode1, opcode2);
        push_log(
            &self.log,
            kind::MRC,
            coprocessor_address(crn, crm, opcode1, opcode2),
            value,
            cpu.cycles,
        );
        value
    }

    fn mcr(
        &mut self,
        cpu: &mut CpuState,
        crn: u32,
        crm: u32,
        opcode1: u32,
        opcode2: u32,
        value: i32,
    ) {
        push_log(
            &self.log,
            kind::MCR,
            coprocessor_address(crn, crm, opcode1, opcode2),
            value,
            cpu.cycles,
        );
    }

    fn cdp(
        &mut self,
        cpu: &mut CpuState,
        crn: u32,
        crm: u32,
        crd: u32,
        opcode1: u32,
        opcode2: u32,
    ) {
        push_log(
            &self.log,
            kind::CDP,
            coprocessor_address(crn, crm, opcode1, opcode2),
            crd as i32,
            cpu.cycles,
        );
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OracleState {
    pub gprs: [i32; 16],
    pub cpsr: u32,
    pub spsr: u32,
    pub cycles: i32,
    pub next_event: i32,
    pub halted: i32,
    pub banked_registers: [[i32; 7]; 6],
    pub banked_spsrs: [i32; 6],
    pub shifter_operand: i32,
    pub shifter_carry_out: i32,
    pub prefetch: [u32; 2],
    pub execution_mode: i32,
    pub privilege_mode: i32,
    pub active_mask: u32,
    pub active_seq_cycles32: u32,
    pub active_seq_cycles16: u32,
    pub active_nonseq_cycles32: u32,
    pub active_nonseq_cycles16: u32,
    pub access_source: i32,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_step(handle: *mut c_void);
    fn oracle_get_state(handle: *const c_void, state: *mut OracleState);
    fn oracle_set_gpr(handle: *mut c_void, index: i32, value: i32);
    fn oracle_set_cpsr(handle: *mut c_void, value: u32);
    fn oracle_set_spsr(handle: *mut c_void, value: u32);
    fn oracle_set_cycles(handle: *mut c_void, value: i32);
    fn oracle_set_next_event(handle: *mut c_void, value: i32);
    fn oracle_set_halted(handle: *mut c_void, value: i32);
    fn oracle_set_banked_register(handle: *mut c_void, bank: i32, reg: i32, value: i32);
    fn oracle_set_banked_spsr(handle: *mut c_void, bank: i32, value: i32);
    fn oracle_set_prefetch(handle: *mut c_void, first: u32, second: u32);
    fn oracle_set_execution_mode(handle: *mut c_void, mode: i32);
    fn oracle_set_privilege_mode_field(handle: *mut c_void, mode: i32);
    fn oracle_set_waitstates(
        handle: *mut c_void,
        mask: u32,
        seq32: u32,
        seq16: u32,
        nonseq32: u32,
        nonseq16: u32,
    );
    fn oracle_set_access_source(handle: *mut c_void, source: i32);
    fn oracle_memory_write(handle: *mut c_void, address: u32, data: *const u8, length: usize);
    fn oracle_memory_read(handle: *const c_void, address: u32, data: *mut u8, length: usize);
    fn oracle_memory_compare(handle: *const c_void, data: *const u8, length: usize) -> i32;
    fn oracle_clear_log(handle: *mut c_void);
    fn oracle_log_count(handle: *const c_void) -> usize;
    fn oracle_log_get(handle: *const c_void, index: usize, entry: *mut LogEntry);
}

/// Safe-ish owner of the C oracle handle.
pub struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    pub fn new() -> Self {
        let handle = unsafe { oracle_new() };
        assert!(!handle.is_null(), "oracle_new failed");
        Self { handle }
    }

    pub fn step(&mut self) {
        unsafe { oracle_step(self.handle) };
    }

    pub fn state(&self) -> OracleState {
        let mut state = OracleState::default();
        unsafe { oracle_get_state(self.handle, &mut state) };
        state
    }

    pub fn set_gpr(&self, index: i32, value: i32) {
        unsafe { oracle_set_gpr(self.handle, index, value) };
    }

    pub fn set_cpsr(&self, value: u32) {
        unsafe { oracle_set_cpsr(self.handle, value) };
    }

    pub fn set_spsr(&self, value: u32) {
        unsafe { oracle_set_spsr(self.handle, value) };
    }

    pub fn set_cycles(&self, value: i32) {
        unsafe { oracle_set_cycles(self.handle, value) };
    }

    pub fn set_next_event(&self, value: i32) {
        unsafe { oracle_set_next_event(self.handle, value) };
    }

    pub fn set_halted(&self, value: i32) {
        unsafe { oracle_set_halted(self.handle, value) };
    }

    pub fn set_banked_register(&self, bank: i32, reg: i32, value: i32) {
        unsafe { oracle_set_banked_register(self.handle, bank, reg, value) };
    }

    pub fn set_banked_spsr(&self, bank: i32, value: i32) {
        unsafe { oracle_set_banked_spsr(self.handle, bank, value) };
    }

    pub fn set_prefetch(&self, first: u32, second: u32) {
        unsafe { oracle_set_prefetch(self.handle, first, second) };
    }

    pub fn set_execution_mode(&self, mode: i32) {
        unsafe { oracle_set_execution_mode(self.handle, mode) };
    }

    pub fn set_privilege_mode_field(&self, mode: i32) {
        unsafe { oracle_set_privilege_mode_field(self.handle, mode) };
    }

    pub fn set_waitstates(&self, mask: u32, seq32: u32, seq16: u32, nonseq32: u32, nonseq16: u32) {
        unsafe { oracle_set_waitstates(self.handle, mask, seq32, seq16, nonseq32, nonseq16) };
    }

    pub fn set_access_source(&self, source: i32) {
        unsafe { oracle_set_access_source(self.handle, source) };
    }

    pub fn memory_write(&self, address: u32, data: &[u8]) {
        unsafe { oracle_memory_write(self.handle, address, data.as_ptr(), data.len()) };
    }

    pub fn memory_read(&self, address: u32, length: usize) -> Vec<u8> {
        let mut data = vec![0; length];
        unsafe { oracle_memory_read(self.handle, address, data.as_mut_ptr(), length) };
        data
    }

    pub fn memory_matches(&self, data: &[u8]) -> bool {
        unsafe { oracle_memory_compare(self.handle, data.as_ptr(), data.len()) != 0 }
    }

    pub fn clear_log(&self) {
        unsafe { oracle_clear_log(self.handle) };
    }

    pub fn log(&self) -> Vec<LogEntry> {
        let count = unsafe { oracle_log_count(self.handle) };
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let mut entry = LogEntry::default();
            unsafe { oracle_log_get(self.handle, index, &mut entry) };
            entries.push(entry);
        }
        entries
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_free(self.handle) };
    }
}

impl OracleState {
    pub fn from_rust(state: &CpuState, memory: &MemState) -> Self {
        Self {
            gprs: state.regs.gprs,
            cpsr: state.regs.cpsr.packed(),
            spsr: state.regs.spsr.packed(),
            cycles: state.cycles,
            next_event: state.next_event,
            halted: state.halted,
            banked_registers: state.banked_registers,
            banked_spsrs: state.banked_spsrs,
            shifter_operand: state.shifter_operand,
            shifter_carry_out: state.shifter_carry_out,
            prefetch: state.prefetch,
            execution_mode: state.execution_mode as i32,
            privilege_mode: state.privilege_mode.bits(),
            active_mask: memory.active_mask,
            active_seq_cycles32: memory.active_seq_cycles32,
            active_seq_cycles16: memory.active_seq_cycles16,
            active_nonseq_cycles32: memory.active_nonseq_cycles32,
            active_nonseq_cycles16: memory.active_nonseq_cycles16,
            access_source: memory.access_source as i32,
        }
    }
}

/// A C oracle and its Rust twin, sharing identical memory contents, waitstates and log.
pub struct Fixture {
    pub oracle: Oracle,
    pub cpu: Cpu,
    pub bytes: Rc<RefCell<Vec<u8>>>,
    pub memory_state: Rc<RefCell<MemState>>,
    pub log: TestLog,
}

impl Fixture {
    pub fn new() -> Self {
        let log: TestLog = Rc::new(RefCell::new(Vec::new()));
        let memory = FlatMemory::new(Rc::clone(&log));
        let bytes = Rc::clone(&memory.bytes);
        let memory_state = Rc::clone(&memory.state);
        let irq = TestIrq {
            log: Rc::clone(&log),
        };
        let mut cpu = Cpu::new(memory, irq);
        for slot in 0..16 {
            cpu.set_coprocessor(
                slot,
                Box::new(TestCoprocessor {
                    log: Rc::clone(&log),
                }),
            );
        }

        Self {
            oracle: Oracle::new(),
            cpu,
            bytes,
            memory_state,
            log,
        }
    }

    pub fn clear_logs(&self) {
        self.log.borrow_mut().clear();
        self.oracle.clear_log();
    }

    pub fn set_waitstates(&self, mask: u32, seq32: u32, seq16: u32, nonseq32: u32, nonseq16: u32) {
        self.oracle
            .set_waitstates(mask, seq32, seq16, nonseq32, nonseq16);
        let mut state = self.memory_state.borrow_mut();
        state.active_mask = mask;
        state.active_seq_cycles32 = seq32;
        state.active_seq_cycles16 = seq16;
        state.active_nonseq_cycles32 = nonseq32;
        state.active_nonseq_cycles16 = nonseq16;
    }

    pub fn write_memory(&self, address: u32, data: &[u8]) {
        self.oracle.memory_write(address, data);
        let mut bytes = self.bytes.borrow_mut();
        for (index, byte) in data.iter().enumerate() {
            let offset = (address as usize + index) & (MEM_SIZE - 1);
            bytes[offset] = *byte;
        }
    }

    pub fn assert_memory(&self) {
        let bytes = self.bytes.borrow();
        assert!(
            self.oracle.memory_matches(&bytes[..MEM_SIZE]),
            "memory contents diverged"
        );
    }

    pub fn assert_state_matches(&self) {
        let oracle = self.oracle.state();
        let rust = OracleState::from_rust(&self.cpu.core.state, &self.memory_state.borrow());
        assert_eq!(oracle, rust);
    }

    pub fn assert_logs_match(&self) {
        let oracle = self.oracle.log();
        let rust = self.log.borrow();
        assert_eq!(oracle.as_slice(), rust.as_slice());
    }

    pub fn assert_matches(&self) {
        self.assert_state_matches();
        self.assert_logs_match();
        if self.log.borrow().iter().any(|entry| {
            matches!(
                entry.kind,
                kind::STORE32 | kind::STORE16 | kind::STORE8 | kind::STORE_MULTIPLE
            )
        }) {
            self.assert_memory();
        }
    }

    pub fn step(&mut self) {
        self.clear_logs();
        self.oracle.step();
        self.cpu.step();
        self.assert_matches();
    }
}

/// Seeds the Rust CPU state fields the oracle also exposes.
pub fn set_rust_gpr(cpu: &mut Cpu, index: usize, value: i32) {
    cpu.core.state.regs.gprs[index] = value;
}

/// Reads the shared Rust memory bytes.
pub fn read_rust_memory(bytes: &Rc<RefCell<Vec<u8>>>, address: u32, length: usize) -> Vec<u8> {
    let bytes = bytes.borrow();
    (0..length)
        .map(|index| bytes[(address as usize + index) & (MEM_SIZE - 1)])
        .collect()
}

/// The execution mode as the C enum value.
pub fn mode_value(mode: ExecutionMode) -> i32 {
    mode as i32
}

/// The privilege mode as the C enum value.
pub fn privilege_value(mode: PrivilegeMode) -> i32 {
    mode.bits()
}
