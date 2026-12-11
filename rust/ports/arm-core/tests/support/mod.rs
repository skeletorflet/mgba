//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! `FlatMemory`, `TestIrq` and `TestComponent` mirror the C oracle's flat memory, interrupt
//! handler and component slots. All three append to one shared log so callback ordering can be
//! compared exactly.

#![allow(dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use arm_core::{AccessSource, Arm, CpuComponent, CpuState, InterruptHandler, LsmDirection, Memory};

pub const MEM_SIZE: usize = 0x10000;
pub const LOG_MAX: usize = 4096;
pub const MASTER_ID: u32 = 0x100;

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
    pub const COMPONENT_INIT: i32 = 30;
    pub const COMPONENT_DEINIT: i32 = 31;
    pub const INSTRUCTION: i32 = 40;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemState {
    pub active_region: u32,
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
            active_region: 0,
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
        let mut log = self.log.borrow_mut();
        if log.len() < LOG_MAX {
            log.push(LogEntry {
                kind,
                address,
                value,
                cycles,
            });
        }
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

impl Memory for FlatMemory {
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
        _direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) {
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
        self.state.borrow_mut().active_region = address;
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
        self.log.borrow_mut().push(LogEntry {
            kind: kind::IRQ_RESET,
            address: 0,
            value: 0,
            cycles: cpu.cycles,
        });
    }

    fn process_events(&mut self, cpu: &mut CpuState) {
        self.log.borrow_mut().push(LogEntry {
            kind: kind::IRQ_PROCESS_EVENTS,
            address: 0,
            value: 0,
            cycles: cpu.cycles,
        });
    }

    fn read_cpsr(&mut self, cpu: &mut CpuState) {
        self.log.borrow_mut().push(LogEntry {
            kind: kind::IRQ_READ_CPSR,
            address: 0,
            value: 0,
            cycles: cpu.cycles,
        });
    }
}

/// Logging CPU component used for the init/deinit/hotplug paths.
pub struct TestComponent {
    pub id: u32,
    pub log: TestLog,
}

impl CpuComponent for TestComponent {
    fn id(&self) -> u32 {
        self.id
    }

    fn init(&mut self, cpu: &mut CpuState) {
        self.log.borrow_mut().push(LogEntry {
            kind: kind::COMPONENT_INIT,
            address: self.id,
            value: 0,
            cycles: cpu.cycles,
        });
    }

    fn deinit(&mut self) {
        self.log.borrow_mut().push(LogEntry {
            kind: kind::COMPONENT_DEINIT,
            address: self.id,
            value: 0,
            cycles: 0,
        });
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

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OracleOffsets {
    pub core_size: usize,
    pub register_file_size: usize,
    pub gprs: usize,
    pub cpsr: usize,
    pub spsr: usize,
    pub cycles: usize,
    pub next_event: usize,
    pub halted: usize,
    pub banked_registers: usize,
    pub banked_spsrs: usize,
    pub shifter_operand: usize,
    pub shifter_carry_out: usize,
    pub prefetch: usize,
    pub execution_mode: usize,
    pub privilege_mode: usize,
    pub memory: usize,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_init(handle: *mut c_void);
    fn oracle_deinit(handle: *mut c_void);
    fn oracle_reset(handle: *mut c_void);
    fn oracle_set_privilege_mode(handle: *mut c_void, mode: i32);
    fn oracle_arm_write_pc(handle: *mut c_void) -> i32;
    fn oracle_thumb_write_pc(handle: *mut c_void) -> i32;
    fn oracle_read_cpsr(handle: *mut c_void);
    fn oracle_raise_irq(handle: *mut c_void);
    fn oracle_raise_swi(handle: *mut c_void);
    fn oracle_raise_undefined(handle: *mut c_void);
    fn oracle_run(handle: *mut c_void);
    fn oracle_run_loop(handle: *mut c_void);
    fn oracle_run_fake(handle: *mut c_void, opcode: u32);
    fn oracle_hotplug_attach(handle: *mut c_void, slot: usize);
    fn oracle_hotplug_detach(handle: *mut c_void, slot: usize);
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
    fn oracle_load32(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_load16(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_load8(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_store32(handle: *mut c_void, address: u32, value: i32, cycles: *mut i32);
    fn oracle_store16(handle: *mut c_void, address: u32, value: i16, cycles: *mut i32);
    fn oracle_store8(handle: *mut c_void, address: u32, value: i8, cycles: *mut i32);
    fn oracle_stall(handle: *mut c_void, wait: i32) -> i32;
    fn oracle_load_multiple(
        handle: *mut c_void,
        address: u32,
        mask: i32,
        direction: i32,
        cycles: *mut i32,
    ) -> u32;
    fn oracle_store_multiple(
        handle: *mut c_void,
        address: u32,
        mask: i32,
        direction: i32,
        cycles: *mut i32,
    );
    fn oracle_clear_log(handle: *mut c_void);
    fn oracle_log_count(handle: *const c_void) -> usize;
    fn oracle_log_get(handle: *const c_void, index: usize, entry: *mut LogEntry);
    fn oracle_test_condition(handle: *mut c_void, condition: i32) -> i32;
    fn oracle_pc_address(handle: *mut c_void) -> u32;
    fn oracle_instruction_length(handle: *mut c_void) -> u32;
    fn oracle_get_offsets(offsets: *mut OracleOffsets);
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

    pub fn init(&self) {
        unsafe { oracle_init(self.handle) };
    }

    pub fn deinit(&self) {
        unsafe { oracle_deinit(self.handle) };
    }

    pub fn reset(&self) {
        unsafe { oracle_reset(self.handle) };
    }

    pub fn set_privilege_mode(&self, mode: i32) {
        unsafe { oracle_set_privilege_mode(self.handle, mode) };
    }

    pub fn arm_write_pc(&self) -> i32 {
        unsafe { oracle_arm_write_pc(self.handle) }
    }

    pub fn thumb_write_pc(&self) -> i32 {
        unsafe { oracle_thumb_write_pc(self.handle) }
    }

    pub fn read_cpsr(&self) {
        unsafe { oracle_read_cpsr(self.handle) };
    }

    pub fn raise_irq(&self) {
        unsafe { oracle_raise_irq(self.handle) };
    }

    pub fn raise_swi(&self) {
        unsafe { oracle_raise_swi(self.handle) };
    }

    pub fn raise_undefined(&self) {
        unsafe { oracle_raise_undefined(self.handle) };
    }

    pub fn run(&self) {
        unsafe { oracle_run(self.handle) };
    }

    pub fn run_loop(&self) {
        unsafe { oracle_run_loop(self.handle) };
    }

    pub fn run_fake(&self, opcode: u32) {
        unsafe { oracle_run_fake(self.handle, opcode) };
    }

    pub fn hotplug_attach(&self, slot: usize) {
        unsafe { oracle_hotplug_attach(self.handle, slot) };
    }

    pub fn hotplug_detach(&self, slot: usize) {
        unsafe { oracle_hotplug_detach(self.handle, slot) };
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
        unsafe {
            oracle_set_waitstates(self.handle, mask, seq32, seq16, nonseq32, nonseq16);
        }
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

    pub fn load32(&self, address: u32, cycles: &mut i32) -> u32 {
        unsafe { oracle_load32(self.handle, address, cycles) }
    }

    pub fn load16(&self, address: u32, cycles: &mut i32) -> u32 {
        unsafe { oracle_load16(self.handle, address, cycles) }
    }

    pub fn load8(&self, address: u32, cycles: &mut i32) -> u32 {
        unsafe { oracle_load8(self.handle, address, cycles) }
    }

    pub fn store32(&self, address: u32, value: i32, cycles: &mut i32) {
        unsafe { oracle_store32(self.handle, address, value, cycles) };
    }

    pub fn store16(&self, address: u32, value: i16, cycles: &mut i32) {
        unsafe { oracle_store16(self.handle, address, value, cycles) };
    }

    pub fn store8(&self, address: u32, value: i8, cycles: &mut i32) {
        unsafe { oracle_store8(self.handle, address, value, cycles) };
    }

    pub fn stall(&self, wait: i32) -> i32 {
        unsafe { oracle_stall(self.handle, wait) }
    }

    pub fn load_multiple(&self, address: u32, mask: i32, direction: i32, cycles: &mut i32) -> u32 {
        unsafe { oracle_load_multiple(self.handle, address, mask, direction, cycles) }
    }

    pub fn store_multiple(&self, address: u32, mask: i32, direction: i32, cycles: &mut i32) {
        unsafe { oracle_store_multiple(self.handle, address, mask, direction, cycles) };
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

    pub fn test_condition(&self, condition: i32) -> bool {
        unsafe { oracle_test_condition(self.handle, condition) != 0 }
    }

    pub fn pc_address(&self) -> u32 {
        unsafe { oracle_pc_address(self.handle) }
    }

    pub fn instruction_length(&self) -> u32 {
        unsafe { oracle_instruction_length(self.handle) }
    }

    pub fn offsets(&self) -> OracleOffsets {
        let mut offsets = OracleOffsets::default();
        unsafe { oracle_get_offsets(&mut offsets) };
        offsets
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
    pub arm: Arm,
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
        let mut arm = Arm::new(memory, irq);

        let master = TestComponent {
            id: MASTER_ID,
            log: Rc::clone(&log),
        };
        let components: Vec<Box<dyn CpuComponent>> = (0..4)
            .map(|index| {
                Box::new(TestComponent {
                    id: 0x200 + index,
                    log: Rc::clone(&log),
                }) as Box<dyn CpuComponent>
            })
            .collect();
        arm.set_components(Box::new(master), components);

        Self {
            oracle: Oracle::new(),
            arm,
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

    pub fn read_memory(&self, address: u32, length: usize) -> Vec<u8> {
        let oracle = self.oracle.memory_read(address, length);
        let bytes = self.bytes.borrow();
        let rust: Vec<u8> = (0..length)
            .map(|index| bytes[(address as usize + index) & (MEM_SIZE - 1)])
            .collect();
        assert_eq!(oracle, rust, "memory contents diverged");
        rust
    }

    pub fn assert_state_matches(&self) {
        let oracle = self.oracle.state();
        let rust = OracleState::from_rust(&self.arm.state, &self.memory_state.borrow());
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
    }
}
