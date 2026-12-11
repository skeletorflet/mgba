//! SM83 instruction dispatch.
//!
//! The C port stores a function pointer per opcode and chains the pipeline stages by assigning
//! `cpu->instruction`. This port stores the same thing as a packed kind/argument pair: the high
//! byte selects the stage handler, the low byte carries the register, bit, operation or vector.
//! Every handler corresponds one-to-one to an `_SM83Instruction*` function in `isa-sm83.c`, so
//! the pipeline, memory accesses and cycle counts are identical.

use crate::{CpuState, Sm83};

mod alu;
mod control;
mod load;
mod misc;
mod table;

pub(crate) use misc::IRQ;
pub(crate) use table::base_table;

/// The packed instruction word.
pub(crate) type Instruction = u16;

/// Builds an instruction from a stage kind and an argument byte.
pub(crate) const fn insn(kind: u8, arg: u8) -> Instruction {
    (kind as u16) << 8 | arg as u16
}

/// `_SM83InstructionNOP`; also the zero instruction `SM83Reset` stores.
pub(crate) const NOP: Instruction = 0;

const LOAD_BASE: u8 = 32;
const ALU_BASE: u8 = 80;
const MISC_BASE: u8 = 112;

/// Runs one pipeline stage.
pub(crate) fn execute(cpu: &mut Sm83, instruction: Instruction) {
    let kind = (instruction >> 8) as u8;
    let arg = instruction as u8;
    match kind {
        0..LOAD_BASE => control::execute(cpu, kind, arg),
        LOAD_BASE..ALU_BASE => load::execute(cpu, kind, arg),
        ALU_BASE..MISC_BASE => alu::execute(cpu, kind, arg),
        _ => misc::execute(cpu, kind, arg),
    }
}

/// Reads a register by the encoded index (0=B, 1=C, 2=D, 3=E, 4=H, 5=L, 7=A). Index 6 (`(HL)`)
/// never reaches this helper; it has a separate memory path.
pub(super) fn reg(cpu: &CpuState, index: u8) -> u8 {
    match index {
        0 => cpu.regs.b,
        1 => cpu.regs.c,
        2 => cpu.regs.d,
        3 => cpu.regs.e,
        4 => cpu.regs.h,
        5 => cpu.regs.l,
        6 => 0,
        _ => cpu.regs.a,
    }
}

/// Writes a register by the encoded index.
pub(super) fn set_reg(cpu: &mut CpuState, index: u8, value: u8) {
    match index {
        0 => cpu.regs.b = value,
        1 => cpu.regs.c = value,
        2 => cpu.regs.d = value,
        3 => cpu.regs.e = value,
        4 => cpu.regs.h = value,
        5 => cpu.regs.l = value,
        6 => {}
        _ => cpu.regs.a = value,
    }
}

/// Evaluates a condition code.
pub(super) fn condition(cpu: &CpuState, cond: u8) -> bool {
    let f = cpu.regs.f;
    match cond {
        0 => !f.z(),
        1 => f.z(),
        2 => !f.c(),
        3 => f.c(),
        _ => true,
    }
}

/// The common ALU body. `op` is 0=ADD, 1=ADC, 2=SUB, 3=SBC, 4=AND, 5=XOR, 6=OR, 7=CP.
pub(super) fn alu(cpu: &mut Sm83, op: u8, operand: u8) {
    let a = cpu.state.regs.a;
    let carry = u8::from(cpu.state.regs.f.c());
    match op {
        0 => {
            let diff = i32::from(a) + i32::from(operand);
            let half = (a & 0xF) + (operand & 0xF) >= 0x10;
            let carry_out = diff >= 0x100;
            let result = diff as u8;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(half);
            f.set_c(carry_out);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        1 => {
            let diff = i32::from(a) + i32::from(operand) + i32::from(carry);
            let half = (a & 0xF) + (operand & 0xF) + carry >= 0x10;
            let carry_out = diff >= 0x100;
            let result = diff as u8;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(half);
            f.set_c(carry_out);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        2 => {
            let diff = i32::from(a) - i32::from(operand);
            let half = (a & 0xF) < (operand & 0xF);
            let carry_out = diff < 0;
            let result = diff as u8;
            let f = &mut cpu.state.regs.f;
            f.set_n(true);
            f.set_h(half);
            f.set_c(carry_out);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        3 => {
            let diff = i32::from(a) - i32::from(operand) - i32::from(carry);
            // The C expression is `(a & 0xF) - (operand & 0xF) - cpu->f.c < 0`. `f.c` is an
            // `unsigned` bitfield, so the whole expression is converted to unsigned and the
            // comparison is always false. Match that observable behavior.
            let half = false;
            let carry_out = diff < 0;
            let result = diff as u8;
            let f = &mut cpu.state.regs.f;
            f.set_n(true);
            f.set_h(half);
            f.set_c(carry_out);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        4 => {
            let result = a & operand;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(true);
            f.set_c(false);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        5 => {
            let result = a ^ operand;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(false);
            f.set_c(false);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        6 => {
            let result = a | operand;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(false);
            f.set_c(false);
            f.set_z(result == 0);
            cpu.state.regs.a = result;
        }
        _ => {
            let diff = i32::from(a) - i32::from(operand);
            let half = (a & 0xF) < (operand & 0xF);
            let f = &mut cpu.state.regs.f;
            f.set_n(true);
            f.set_h(half);
            f.set_c(diff < 0);
            f.set_z((diff & 0xFF) == 0);
        }
    }
}

/// The shared body of every CB-prefixed operation. `reg` is the current value of the operand;
/// the returned value is written back (a `BIT` returns it unchanged).
pub(super) fn cb_operation(cpu: &mut Sm83, cb: u8, reg: u8) -> u8 {
    let class = cb >> 6;
    let bit = 1u8 << ((cb >> 3) & 7);
    match class {
        0 => {
            let op = (cb >> 3) & 7;
            let old_carry = cpu.state.regs.f.c();
            let carry;
            let result = match op {
                0 => {
                    carry = reg & 0x80 != 0;
                    reg.rotate_left(1)
                }
                1 => {
                    carry = reg & 1 != 0;
                    reg.rotate_right(1)
                }
                2 => {
                    carry = reg & 0x80 != 0;
                    (reg << 1) | u8::from(old_carry)
                }
                3 => {
                    carry = reg & 1 != 0;
                    (reg >> 1) | (u8::from(old_carry) << 7)
                }
                4 => {
                    carry = reg & 0x80 != 0;
                    reg << 1
                }
                5 => {
                    carry = reg & 1 != 0;
                    ((reg as i8) >> 1) as u8
                }
                6 => {
                    carry = false;
                    reg.rotate_left(4)
                }
                _ => {
                    carry = reg & 1 != 0;
                    reg >> 1
                }
            };
            let f = &mut cpu.state.regs.f;
            f.set_c(carry);
            f.set_n(false);
            f.set_h(false);
            f.set_z(result == 0);
            result
        }
        1 => {
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(true);
            f.set_z(reg & bit == 0);
            reg
        }
        2 => reg & !bit,
        _ => reg | bit,
    }
}
