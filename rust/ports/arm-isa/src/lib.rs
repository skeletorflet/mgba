#![forbid(unsafe_code)]
//! Rust port of mGBA's ARM and Thumb instruction sets, from `src/arm/isa-arm.c` and
//! `src/arm/isa-thumb.c`.
//!
//! [`Cpu`] wraps the [`arm_core::Arm`] frame — registers, banked registers, CPSR/SPSR, prefetch
//! slots, cycles and mode fields — and adds the memory callback table (with the `storeMultiple`
//! return value the C core uses for writeback), the sixteen coprocessor slots and the instruction
//! semantics themselves.
//!
//! Instructions are executed one at a time. [`Cpu::step`] mirrors `ARMStep`/`ThumbStep`: it shifts
//! the prefetch slots, advances the PC, fetches the next word through the active region, tests the
//! ARM condition code and dispatches. [`Cpu::execute`] runs an already-fetched opcode without the
//! prefetch or condition work, for hosts that drive the pipeline themselves.
//!
//! Every cycle count, register writeback, flag update, prefetch reload and callback ordering is
//! the same as the C original, including the odd corners: the PC adjustment for register-specified
//! operands, the `shifterCarryOut` values that stay `-1` instead of `1`, the split pre/post
//! writeback timing for loads and stores, the S-bit SPSR restore on `Rd == PC`, and the manual
//! prefetch reload `MSR` performs when it changes the execution mode.

use std::cell::RefCell;
use std::rc::Rc;

use arm_core::{ARM_PC, Arm, CpuState, ExecutionMode, InterruptHandler, PrivilegeMode};

mod arm;
mod thumb;

pub use arm_core::{AccessSource, LsmDirection, RegisterBank};

/// The memory callback table the ISA reaches through `struct ARMMemory`.
///
/// Unlike [`arm_core::Memory`] this mirrors the C table exactly, including the `uint32_t` return
/// value of `storeMultiple`, which the LDM/STM instructions feed back into the base register.
pub trait ArmMemory {
    /// `load32(cpu, address, cycleCounter)`.
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `load16(cpu, address, cycleCounter)`.
    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `load8(cpu, address, cycleCounter)`.
    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32;
    /// `store32(cpu, address, value, cycleCounter)`.
    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>);
    /// `store16(cpu, address, value, cycleCounter)`.
    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>);
    /// `store8(cpu, address, value, cycleCounter)`.
    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>);
    /// `loadMultiple(cpu, baseAddress, mask, direction, cycleCounter)`.
    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32;
    /// `storeMultiple(cpu, baseAddress, mask, direction, cycleCounter)`.
    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32;

    /// `activeMask`.
    fn active_mask(&self) -> u32;
    /// `activeSeqCycles32`.
    fn active_seq_cycles32(&self) -> u32;
    /// `activeSeqCycles16`.
    fn active_seq_cycles16(&self) -> u32;
    /// `activeNonseqCycles32`.
    fn active_nonseq_cycles32(&self) -> u32;
    /// `activeNonseqCycles16`.
    fn active_nonseq_cycles16(&self) -> u32;

    /// `setActiveRegion(cpu, address)`.
    fn set_active_region(&mut self, address: u32);
    /// Reads a word from the active region at `address & active_mask`.
    fn load_active32(&mut self, address: u32) -> u32;
    /// Reads a halfword from the active region at `address & active_mask`.
    fn load_active16(&mut self, address: u32) -> u32;

    /// Applies the `activeMask` bit 1 update done by `_ARMSetMode`.
    fn set_thumb_mode(&mut self, thumb: bool);

    /// `stall(cpu, wait)`.
    fn stall(&mut self, wait: i32) -> i32;
    /// `accessSource`.
    fn access_source(&self) -> AccessSource;
    /// Replaces `accessSource`.
    fn set_access_source(&mut self, source: AccessSource);
}

/// One `struct ARMCoprocessor` slot.
pub trait Coprocessor {
    /// `mrc(cpu, crn, crm, opcode1, opcode2)`.
    fn mrc(&mut self, cpu: &mut CpuState, crn: u32, crm: u32, opcode1: u32, opcode2: u32) -> i32;
    /// `mcr(cpu, crn, crm, opcode1, opcode2, value)`.
    fn mcr(
        &mut self,
        cpu: &mut CpuState,
        crn: u32,
        crm: u32,
        opcode1: u32,
        opcode2: u32,
        value: i32,
    );
    /// `cdp(cpu, crn, crm, crd, opcode1, opcode2)`.
    fn cdp(&mut self, cpu: &mut CpuState, crn: u32, crm: u32, crd: u32, opcode1: u32, opcode2: u32);
}

pub(crate) type CpTable = [Option<Box<dyn Coprocessor>>; 16];

/// Adapter that gives [`Arm`] the safe half of the memory table.
struct CoreMemory {
    inner: Rc<RefCell<dyn ArmMemory>>,
}

impl arm_core::Memory for CoreMemory {
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.inner.borrow_mut().load32(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.inner.borrow_mut().load16(address, cycles)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.inner.borrow_mut().load8(address, cycles)
    }

    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>) {
        self.inner.borrow_mut().store32(address, value, cycles);
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        self.inner.borrow_mut().store16(address, value, cycles);
    }

    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>) {
        self.inner.borrow_mut().store8(address, value, cycles);
    }

    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.inner
            .borrow_mut()
            .load_multiple(base_address, mask, direction, cycles)
    }

    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) {
        self.inner
            .borrow_mut()
            .store_multiple(base_address, mask, direction, cycles);
    }

    fn active_mask(&self) -> u32 {
        self.inner.borrow().active_mask()
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.inner.borrow().active_seq_cycles32()
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.inner.borrow().active_seq_cycles16()
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.inner.borrow().active_nonseq_cycles32()
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.inner.borrow().active_nonseq_cycles16()
    }

    fn set_active_region(&mut self, address: u32) {
        self.inner.borrow_mut().set_active_region(address);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.inner.borrow_mut().load_active32(address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.inner.borrow_mut().load_active16(address)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.inner.borrow_mut().set_thumb_mode(thumb);
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.inner.borrow_mut().stall(wait)
    }

    fn access_source(&self) -> AccessSource {
        self.inner.borrow().access_source()
    }

    fn set_access_source(&mut self, source: AccessSource) {
        self.inner.borrow_mut().set_access_source(source);
    }
}

/// The ARM/Thumb CPU: an [`arm_core::Arm`] frame plus the instruction-set seams.
pub struct Cpu {
    /// The register/banked CPU frame.
    pub core: Arm,
    /// The shared memory table (also reachable through `core.memory`).
    memory: Rc<RefCell<dyn ArmMemory>>,
    /// The sixteen coprocessor slots, empty when no coprocessor is attached.
    pub coprocessors: CpTable,
}

impl Cpu {
    /// Creates a CPU around the given memory and interrupt seams.
    #[must_use]
    pub fn new(memory: impl ArmMemory + 'static, irq: impl InterruptHandler + 'static) -> Self {
        let memory: Rc<RefCell<dyn ArmMemory>> = Rc::new(RefCell::new(memory));
        let core = Arm::new(
            CoreMemory {
                inner: Rc::clone(&memory),
            },
            irq,
        );
        Self {
            core,
            memory,
            coprocessors: std::array::from_fn(|_| None),
        }
    }

    /// The shared memory table.
    #[must_use]
    pub fn memory(&self) -> Rc<RefCell<dyn ArmMemory>> {
        Rc::clone(&self.memory)
    }

    /// Attaches a coprocessor to slot `index`.
    pub fn set_coprocessor(&mut self, index: usize, coprocessor: Box<dyn Coprocessor>) {
        if let Some(slot) = self.coprocessors.get_mut(index) {
            *slot = Some(coprocessor);
        }
    }

    /// Executes one fetched instruction, dispatching on the current execution mode.
    pub fn execute(&mut self, opcode: u32) {
        let Self {
            core,
            memory,
            coprocessors,
        } = self;
        match core.state.execution_mode {
            ExecutionMode::Arm => arm::execute(core, memory, coprocessors, opcode),
            ExecutionMode::Thumb => thumb::execute(core, memory, opcode),
        }
    }

    /// Mirrors `ARMStep`/`ThumbStep`: fetch, condition, dispatch, execute.
    pub fn step(&mut self) {
        let mode = self.core.state.execution_mode;
        let Self {
            core,
            memory,
            coprocessors,
        } = self;
        match mode {
            ExecutionMode::Arm => core.arm_step(&mut |arm, opcode| {
                arm::execute(arm, memory, coprocessors, opcode);
            }),
            ExecutionMode::Thumb => core.thumb_step(&mut |arm, opcode| {
                thumb::execute(arm, memory, opcode);
            }),
        }
    }
}

/// Whether a processor mode has a banked SPSR (`_ARMModeHasSPSR`).
pub(crate) fn mode_has_spsr(mode: PrivilegeMode) -> bool {
    mode != PrivilegeMode::SYSTEM && mode != PrivilegeMode::USER
}

/// `ARM_SIGN`: the arithmetic sign bit as `0` or `-1`.
pub(crate) const fn arm_sign(value: i32) -> i32 {
    value >> 31
}

/// The sign of a C `int32_t` as a bool.
pub(crate) const fn negative(value: i32) -> bool {
    value < 0
}

/// `ARM_CARRY_FROM`.
pub(crate) const fn carry_from(m: i32, n: i32, d: i32) -> bool {
    ((m as u32) >> 31) + ((n as u32) >> 31) > ((d as u32) >> 31)
}

/// `ARM_BORROW_FROM`.
pub(crate) const fn borrow_from(m: i32, n: i32) -> bool {
    (m as u32) >= (n as u32)
}

/// `ARM_BORROW_FROM_CARRY`.
pub(crate) const fn borrow_from_carry(m: i32, n: i32, carry: bool) -> bool {
    (m as u32 as u64) >= (n as u32 as u64) + (carry as u64)
}

/// `ARM_V_ADDITION`.
pub(crate) const fn v_addition(m: i32, n: i32, d: i32) -> bool {
    negative(m) == negative(n) && negative(m) != negative(d)
}

/// `ARM_V_SUBTRACTION`.
pub(crate) const fn v_subtraction(m: i32, n: i32, d: i32) -> bool {
    negative(m) != negative(n) && negative(m) != negative(d)
}

/// `_additionS`.
pub(crate) fn set_addition_flags(state: &mut CpuState, m: i32, n: i32, d: i32) {
    let mut psr = state.regs.cpsr;
    psr.set_flags(0);
    psr.set_n(negative(d));
    psr.set_z(d == 0);
    psr.set_c(carry_from(m, n, d));
    psr.set_v(v_addition(m, n, d));
    state.regs.cpsr = psr;
}

/// `_subtractionS`.
pub(crate) fn set_subtraction_flags(state: &mut CpuState, m: i32, n: i32, d: i32) {
    let mut psr = state.regs.cpsr;
    psr.set_flags(0);
    psr.set_n(negative(d));
    psr.set_z(d == 0);
    psr.set_c(borrow_from(m, n));
    psr.set_v(v_subtraction(m, n, d));
    state.regs.cpsr = psr;
}

/// The body of `ARM_SUBTRACTION_CARRY_S`; it deliberately does not clear the flags byte.
pub(crate) fn set_subtraction_carry_flags(
    state: &mut CpuState,
    m: i32,
    n: i32,
    d: i32,
    carry: bool,
) {
    let mut psr = state.regs.cpsr;
    psr.set_n(negative(d));
    psr.set_z(d == 0);
    psr.set_c(borrow_from_carry(m, n, carry));
    psr.set_v(v_subtraction(m, n, d));
    state.regs.cpsr = psr;
}

/// `_neutralS`.
pub(crate) fn set_neutral_flags(state: &mut CpuState, d: i32, carry: i32) {
    let mut psr = state.regs.cpsr;
    psr.set_n(negative(d));
    psr.set_z(d == 0);
    psr.set_c(carry != 0);
    state.regs.cpsr = psr;
}

/// `ARM_NEUTRAL_HI_S`.
pub(crate) fn set_neutral_hi_flags(state: &mut CpuState, dlo: i32, dhi: i32) {
    let mut psr = state.regs.cpsr;
    psr.set_n(negative(dhi));
    psr.set_z((dhi | dlo) == 0);
    state.regs.cpsr = psr;
}

/// `ROR`.
pub(crate) const fn ror(value: u32, rotate: u32) -> u32 {
    value.rotate_right(rotate & 31)
}

/// Sign-extends the low byte (`ARM_SXT_8`).
pub(crate) const fn sxt8(value: u32) -> i32 {
    (value as u8 as i8) as i32
}

/// Sign-extends the low halfword (`ARM_SXT_16`).
pub(crate) const fn sxt16(value: u32) -> i32 {
    (value as u16 as i16) as i32
}

/// The ARM shifter stage, matching `_shiftLSL`/`_shiftLSR`/`_shiftASR`/`_shiftROR`/`_immediate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShiftKind {
    Lsl,
    Lsr,
    Asr,
    Ror,
    Immediate,
}

/// Runs the shifter stage for an ARM data-processing operand.
pub(crate) fn apply_shift(state: &mut CpuState, opcode: u32, kind: ShiftKind) {
    match kind {
        ShiftKind::Lsl => shift_lsl(state, opcode),
        ShiftKind::Lsr => shift_lsr(state, opcode),
        ShiftKind::Asr => shift_asr(state, opcode),
        ShiftKind::Ror => shift_ror(state, opcode),
        ShiftKind::Immediate => shift_immediate(state, opcode),
    }
}

fn shift_lsl(state: &mut CpuState, opcode: u32) {
    let rm = (opcode & 0xF) as usize;
    if opcode & 0x10 != 0 {
        let rs = ((opcode >> 8) & 0xF) as usize;
        state.cycles = state.cycles.wrapping_add(1);
        let mut shift_val = state.regs.gprs[rm];
        if rm == ARM_PC {
            shift_val = shift_val.wrapping_add(4);
        }
        let shift = (state.regs.gprs[rs] & 0xFF) as u32;
        let (operand, carry) = if shift == 0 {
            (shift_val, state.regs.cpsr.c() as i32)
        } else if shift < 32 {
            (
                shift_val.wrapping_shl(shift),
                (((shift_val as u32) >> (32 - shift)) & 1) as i32,
            )
        } else if shift == 32 {
            (0, shift_val & 1)
        } else {
            (0, 0)
        };
        state.shifter_operand = operand;
        state.shifter_carry_out = carry;
    } else {
        let immediate = (opcode & 0xF80) >> 7;
        if immediate == 0 {
            state.shifter_operand = state.regs.gprs[rm];
            state.shifter_carry_out = state.regs.cpsr.c() as i32;
        } else {
            state.shifter_operand = state.regs.gprs[rm].wrapping_shl(immediate);
            state.shifter_carry_out =
                (((state.regs.gprs[rm] as u32) >> (32 - immediate)) & 1) as i32;
        }
    }
}

fn shift_lsr(state: &mut CpuState, opcode: u32) {
    let rm = (opcode & 0xF) as usize;
    if opcode & 0x10 != 0 {
        let rs = ((opcode >> 8) & 0xF) as usize;
        state.cycles = state.cycles.wrapping_add(1);
        let mut shift_val = state.regs.gprs[rm] as u32;
        if rm == ARM_PC {
            shift_val = shift_val.wrapping_add(4);
        }
        let shift = (state.regs.gprs[rs] & 0xFF) as u32;
        let (operand, carry) = if shift == 0 {
            (shift_val as i32, state.regs.cpsr.c() as i32)
        } else if shift < 32 {
            (
                (shift_val >> shift) as i32,
                ((shift_val >> (shift - 1)) & 1) as i32,
            )
        } else if shift == 32 {
            (0, (shift_val >> 31) as i32)
        } else {
            (0, 0)
        };
        state.shifter_operand = operand;
        state.shifter_carry_out = carry;
    } else {
        let immediate = (opcode & 0xF80) >> 7;
        if immediate != 0 {
            state.shifter_operand = ((state.regs.gprs[rm] as u32) >> immediate) as i32;
            state.shifter_carry_out =
                (((state.regs.gprs[rm] as u32) >> (immediate - 1)) & 1) as i32;
        } else {
            state.shifter_operand = 0;
            state.shifter_carry_out = arm_sign(state.regs.gprs[rm]);
        }
    }
}

fn shift_asr(state: &mut CpuState, opcode: u32) {
    let rm = (opcode & 0xF) as usize;
    if opcode & 0x10 != 0 {
        let rs = ((opcode >> 8) & 0xF) as usize;
        state.cycles = state.cycles.wrapping_add(1);
        let mut shift_val = state.regs.gprs[rm];
        if rm == ARM_PC {
            shift_val = shift_val.wrapping_add(4);
        }
        let shift = (state.regs.gprs[rs] & 0xFF) as u32;
        let (operand, carry) = if shift == 0 {
            (shift_val, state.regs.cpsr.c() as i32)
        } else if shift < 32 {
            (shift_val >> shift, (shift_val >> (shift - 1)) & 1)
        } else if state.regs.gprs[rm] >> 31 != 0 {
            (-1, 1)
        } else {
            (0, 0)
        };
        state.shifter_operand = operand;
        state.shifter_carry_out = carry;
    } else {
        let immediate = (opcode & 0xF80) >> 7;
        if immediate != 0 {
            state.shifter_operand = state.regs.gprs[rm] >> immediate;
            state.shifter_carry_out = (state.regs.gprs[rm] >> (immediate - 1)) & 1;
        } else {
            state.shifter_carry_out = arm_sign(state.regs.gprs[rm]);
            state.shifter_operand = state.shifter_carry_out;
        }
    }
}

fn shift_ror(state: &mut CpuState, opcode: u32) {
    let rm = (opcode & 0xF) as usize;
    if opcode & 0x10 != 0 {
        let rs = ((opcode >> 8) & 0xF) as usize;
        state.cycles = state.cycles.wrapping_add(1);
        let mut shift_val = state.regs.gprs[rm];
        if rm == ARM_PC {
            shift_val = shift_val.wrapping_add(4);
        }
        let shift = (state.regs.gprs[rs] & 0xFF) as u32;
        let rotate = shift & 0x1F;
        let (operand, carry) = if shift == 0 {
            (shift_val, state.regs.cpsr.c() as i32)
        } else if rotate != 0 {
            (
                ror(shift_val as u32, rotate) as i32,
                (shift_val >> (rotate - 1)) & 1,
            )
        } else {
            (shift_val, arm_sign(shift_val))
        };
        state.shifter_operand = operand;
        state.shifter_carry_out = carry;
    } else {
        let immediate = (opcode & 0xF80) >> 7;
        if immediate != 0 {
            state.shifter_operand = ror(state.regs.gprs[rm] as u32, immediate) as i32;
            state.shifter_carry_out = (state.regs.gprs[rm] >> (immediate - 1)) & 1;
        } else {
            // RRX
            state.shifter_operand =
                (((state.regs.cpsr.c() as u32) << 31) | ((state.regs.gprs[rm] as u32) >> 1)) as i32;
            state.shifter_carry_out = state.regs.gprs[rm] & 1;
        }
    }
}

fn shift_immediate(state: &mut CpuState, opcode: u32) {
    let rotate = (opcode & 0xF00) >> 7;
    let immediate = opcode & 0xFF;
    if rotate == 0 {
        state.shifter_operand = immediate as i32;
        state.shifter_carry_out = state.regs.cpsr.c() as i32;
    } else {
        state.shifter_operand = ror(immediate, rotate) as i32;
        state.shifter_carry_out = arm_sign(state.shifter_operand);
    }
}

/// The 32-bit nonsequential/sequential cycle delta ARM loads and stores add after the access.
pub(crate) fn arm_nonseq_delta(arm: &Arm) -> i32 {
    (arm.memory.active_nonseq_cycles32() as i32)
        .wrapping_sub(arm.memory.active_seq_cycles32() as i32)
}

/// The Thumb equivalent.
pub(crate) fn thumb_nonseq_delta(arm: &Arm) -> i32 {
    (arm.memory.active_nonseq_cycles16() as i32)
        .wrapping_sub(arm.memory.active_seq_cycles16() as i32)
}

/// `ARM_LOAD_POST_BODY`.
pub(crate) fn arm_load_post(arm: &mut Arm, rd: usize, current: &mut i32) {
    *current = current.wrapping_add(arm_nonseq_delta(arm));
    if rd == ARM_PC {
        let cycles = arm.arm_write_pc();
        *current = current.wrapping_add(cycles);
    }
}

/// `ARM_STORE_POST_BODY`.
pub(crate) fn arm_store_post(arm: &Arm, current: &mut i32) {
    *current = current.wrapping_add(arm_nonseq_delta(arm));
}

/// `THUMB_LOAD_POST_BODY` and `THUMB_STORE_POST_BODY`.
pub(crate) fn thumb_post(arm: &Arm, current: &mut i32) {
    *current = current.wrapping_add(thumb_nonseq_delta(arm));
}

/// `ADDR_MODE_2_WRITEBACK`.
pub(crate) fn writeback(arm: &mut Arm, rn: usize, value: u32, current: &mut i32) {
    arm.state.regs.gprs[rn] = value as i32;
    if rn == ARM_PC {
        let cycles = arm.arm_write_pc();
        *current = current.wrapping_add(cycles);
    }
}

/// Runs a flag-setting data-processing epilogue, honouring the `Rd == PC` SPSR restore.
pub(crate) fn flags_or_restore(arm: &mut Arm, rd: usize, apply: impl FnOnce(&mut CpuState)) {
    if rd == ARM_PC && mode_has_spsr(arm.state.regs.cpsr.privilege_mode()) {
        arm.state.regs.cpsr = arm.state.regs.spsr;
        arm.read_cpsr();
    } else {
        apply(&mut arm.state);
    }
}

/// `ARM_NEUTRAL_S` / `ARM_ADDITION_S` / `ARM_SUBTRACTION_S` / ... selection for ALU ops.
pub(crate) fn load32(memory: &Rc<RefCell<dyn ArmMemory>>, address: u32, current: &mut i32) -> u32 {
    memory.borrow_mut().load32(address, Some(current))
}

/// Halfword load through the shared memory table.
pub(crate) fn load16(memory: &Rc<RefCell<dyn ArmMemory>>, address: u32, current: &mut i32) -> u32 {
    memory.borrow_mut().load16(address, Some(current))
}

/// Byte load through the shared memory table.
pub(crate) fn load8(memory: &Rc<RefCell<dyn ArmMemory>>, address: u32, current: &mut i32) -> u32 {
    memory.borrow_mut().load8(address, Some(current))
}

/// Word store through the shared memory table.
pub(crate) fn store32(
    memory: &Rc<RefCell<dyn ArmMemory>>,
    address: u32,
    value: i32,
    current: &mut i32,
) {
    memory.borrow_mut().store32(address, value, Some(current));
}

/// Halfword store through the shared memory table.
pub(crate) fn store16(
    memory: &Rc<RefCell<dyn ArmMemory>>,
    address: u32,
    value: i16,
    current: &mut i32,
) {
    memory.borrow_mut().store16(address, value, Some(current));
}

/// Byte store through the shared memory table.
pub(crate) fn store8(
    memory: &Rc<RefCell<dyn ArmMemory>>,
    address: u32,
    value: i8,
    current: &mut i32,
) {
    memory.borrow_mut().store8(address, value, Some(current));
}

/// Multi-register load through the shared memory table.
pub(crate) fn load_multiple(
    memory: &Rc<RefCell<dyn ArmMemory>>,
    address: u32,
    mask: i32,
    direction: LsmDirection,
    current: &mut i32,
) -> u32 {
    memory
        .borrow_mut()
        .load_multiple(address, mask, direction, Some(current))
}

/// Multi-register store through the shared memory table.
pub(crate) fn store_multiple(
    memory: &Rc<RefCell<dyn ArmMemory>>,
    address: u32,
    mask: i32,
    direction: LsmDirection,
    current: &mut i32,
) -> u32 {
    memory
        .borrow_mut()
        .store_multiple(address, mask, direction, Some(current))
}

/// `ARM_PREFETCH_CYCLES` for ARM.
pub(crate) fn arm_prefetch_cycles(arm: &Arm) -> i32 {
    1i32.wrapping_add(arm.memory.active_seq_cycles32() as i32)
}

/// `THUMB_PREFETCH_CYCLES`.
pub(crate) fn thumb_prefetch_cycles(arm: &Arm) -> i32 {
    1i32.wrapping_add(arm.memory.active_seq_cycles16() as i32)
}

/// `ARM_WAIT_SMUL` / `ARM_WAIT_UMUL` wait estimate.
pub(crate) const fn mul_wait(value: i32, wait: i32, signed: bool) -> i32 {
    let value = value as u32;
    if signed {
        if (value & 0xFFFF_FF00) == 0xFFFF_FF00 || (value & 0xFFFF_FF00) == 0 {
            wait + 1
        } else if (value & 0xFFFF_0000) == 0xFFFF_0000 || (value & 0xFFFF_0000) == 0 {
            wait + 2
        } else if (value & 0xFF00_0000) == 0xFF00_0000 || (value & 0xFF00_0000) == 0 {
            wait + 3
        } else {
            wait + 4
        }
    } else if (value & 0xFFFF_FF00) == 0 {
        wait + 1
    } else if (value & 0xFFFF_0000) == 0 {
        wait + 2
    } else if (value & 0xFF00_0000) == 0 {
        wait + 3
    } else {
        wait + 4
    }
}

/// The unpacked ARM condition code (`ARMTestCondition`).
pub(crate) fn test_condition(state: &CpuState, condition: u32) -> bool {
    let cpsr = state.regs.cpsr;
    match condition {
        0x0 => cpsr.z(),
        0x1 => !cpsr.z(),
        0x2 => cpsr.c(),
        0x3 => !cpsr.c(),
        0x4 => cpsr.n(),
        0x5 => !cpsr.n(),
        0x6 => cpsr.v(),
        0x7 => !cpsr.v(),
        0x8 => cpsr.c() && !cpsr.z(),
        0x9 => !cpsr.c() || cpsr.z(),
        0xA => cpsr.n() == cpsr.v(),
        0xB => cpsr.n() != cpsr.v(),
        0xC => !cpsr.z() && cpsr.n() == cpsr.v(),
        0xD => cpsr.z() || cpsr.n() != cpsr.v(),
        _ => true,
    }
}
