//! ALU stages: arithmetic/logic, increments/decrements, 16-bit adds, `SP` adjustment and the
//! miscellaneous accumulator/flag instructions.

use super::{NOP, alu, insn, reg, set_reg};
use crate::{ExecutionState, Sm83};

pub(super) const ALU_REG: u8 = 80;
const ALU_BUS: u8 = 81;
pub(super) const ALU_HL: u8 = 82;
pub(super) const ALU_IMM: u8 = 83;
pub(super) const INC_WIDE: u8 = 84;
pub(super) const DEC_WIDE: u8 = 85;
pub(super) const INC_REG: u8 = 86;
pub(super) const DEC_REG: u8 = 87;
pub(super) const INC_HL: u8 = 88;
pub(super) const DEC_HL: u8 = 89;
const INC_HL_DELAY: u8 = 90;
const DEC_HL_DELAY: u8 = 91;
pub(super) const INC_SP: u8 = 92;
pub(super) const DEC_SP: u8 = 93;
pub(super) const ADD_HL: u8 = 94;
const ADD_HL_FINISH: u8 = 95;
pub(super) const SCF: u8 = 96;
pub(super) const CCF: u8 = 97;
pub(super) const CPL: u8 = 98;
pub(super) const DAA: u8 = 99;
pub(super) const RLA: u8 = 100;
pub(super) const RLCA: u8 = 101;
pub(super) const RRA: u8 = 102;
pub(super) const RRCA: u8 = 103;
pub(super) const ADD_SP: u8 = 104;
const ADD_SP_DELAY: u8 = 105;
const ADD_SP_FINISH: u8 = 106;

fn read_wide(cpu: &Sm83, pair: u8) -> u16 {
    match pair {
        0 => cpu.state.regs.bc(),
        1 => cpu.state.regs.de(),
        _ => cpu.state.regs.hl(),
    }
}

fn write_wide(cpu: &mut Sm83, pair: u8, value: u16) {
    match pair {
        0 => cpu.state.regs.set_bc(value),
        1 => cpu.state.regs.set_de(value),
        _ => cpu.state.regs.set_hl(value),
    }
}

fn pair_high(cpu: &Sm83, pair: u8) -> u8 {
    match pair {
        0 => cpu.state.regs.b,
        1 => cpu.state.regs.d,
        2 => cpu.state.regs.h,
        _ => (cpu.state.regs.sp >> 8) as u8,
    }
}

fn pair_low(cpu: &Sm83, pair: u8) -> u8 {
    match pair {
        0 => cpu.state.regs.c,
        1 => cpu.state.regs.e,
        2 => cpu.state.regs.l,
        _ => cpu.state.regs.sp as u8,
    }
}

pub(super) fn execute(cpu: &mut Sm83, kind: u8, arg: u8) {
    match kind {
        ALU_REG => {
            let operand = reg(&cpu.state, arg & 7);
            alu(cpu, arg >> 3, operand);
        }
        ALU_BUS => alu(cpu, arg, cpu.state.bus),
        ALU_HL => {
            cpu.state.index = cpu.state.regs.hl();
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(ALU_BUS, arg);
        }
        ALU_IMM => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(ALU_BUS, arg);
        }
        INC_WIDE => {
            let value = read_wide(cpu, arg);
            write_wide(cpu, arg, value.wrapping_add(1));
            cpu.state.execution_state = ExecutionState::STALL;
        }
        DEC_WIDE => {
            let value = read_wide(cpu, arg);
            write_wide(cpu, arg, value.wrapping_sub(1));
            cpu.state.execution_state = ExecutionState::STALL;
        }
        INC_REG => {
            let value = reg(&cpu.state, arg);
            let diff = i32::from(value) + 1;
            let half = value & 0xF == 0xF;
            set_reg(&mut cpu.state, arg, diff as u8);
            let f = &mut cpu.state.regs.f;
            f.set_h(half);
            f.set_n(false);
            f.set_z(diff as u8 == 0);
        }
        DEC_REG => {
            let value = reg(&cpu.state, arg);
            let diff = i32::from(value) - 1;
            let half = value & 0xF == 0;
            set_reg(&mut cpu.state, arg, diff as u8);
            let f = &mut cpu.state.regs.f;
            f.set_h(half);
            f.set_n(true);
            f.set_z(diff as u8 == 0);
        }
        INC_HL => {
            cpu.state.index = cpu.state.regs.hl();
            cpu.instruction = insn(INC_HL_DELAY, 0);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
        }
        DEC_HL => {
            cpu.state.index = cpu.state.regs.hl();
            cpu.instruction = insn(DEC_HL_DELAY, 0);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
        }
        INC_HL_DELAY => {
            let diff = i32::from(cpu.state.bus) + 1;
            let half = cpu.state.bus & 0xF == 0xF;
            cpu.state.bus = diff as u8;
            let zero = cpu.state.bus == 0;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(half);
            f.set_z(zero);
            cpu.instruction = NOP;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
        }
        DEC_HL_DELAY => {
            let diff = i32::from(cpu.state.bus) - 1;
            let half = cpu.state.bus & 0xF == 0;
            cpu.state.bus = diff as u8;
            let zero = cpu.state.bus == 0;
            let f = &mut cpu.state.regs.f;
            f.set_n(true);
            f.set_h(half);
            f.set_z(zero);
            cpu.instruction = NOP;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
        }
        INC_SP => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_add(1);
            cpu.state.execution_state = ExecutionState::STALL;
        }
        DEC_SP => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.execution_state = ExecutionState::STALL;
        }
        ADD_HL => {
            let diff = i32::from(pair_low(cpu, arg)) + i32::from(cpu.state.regs.l);
            cpu.state.regs.l = diff as u8;
            cpu.state.regs.f.set_c(diff >= 0x100);
            cpu.state.execution_state = ExecutionState::OP2;
            cpu.instruction = insn(ADD_HL_FINISH, arg);
        }
        ADD_HL_FINISH => {
            let high = pair_high(cpu, arg);
            let old_low = cpu.state.regs.h;
            let carry = u8::from(cpu.state.regs.f.c());
            let diff = i32::from(high) + i32::from(old_low) + i32::from(carry);
            let half = (high & 0xF) + (old_low & 0xF) + carry >= 0x10;
            let carry_out = diff >= 0x100;
            let f = &mut cpu.state.regs.f;
            f.set_n(false);
            f.set_h(half);
            f.set_c(carry_out);
            cpu.state.regs.h = diff as u8;
        }
        SCF => {
            let f = &mut cpu.state.regs.f;
            f.set_c(true);
            f.set_h(false);
            f.set_n(false);
        }
        CCF => {
            let carry = !cpu.state.regs.f.c();
            let f = &mut cpu.state.regs.f;
            f.set_c(carry);
            f.set_h(false);
            f.set_n(false);
        }
        CPL => {
            cpu.state.regs.a ^= 0xFF;
            let f = &mut cpu.state.regs.f;
            f.set_h(true);
            f.set_n(true);
        }
        DAA => {
            let flags = cpu.state.regs.f;
            let mut value = cpu.state.regs.a;
            if flags.n() {
                if flags.h() {
                    value = value.wrapping_add(0xFA);
                }
                if flags.c() {
                    value = value.wrapping_add(0xA0);
                }
            } else {
                let mut wide = i32::from(value);
                if (value & 0xF) > 9 || flags.h() {
                    wide += 6;
                }
                if (wide & 0x1F0) > 0x90 || flags.c() {
                    wide += 0x60;
                    cpu.state.regs.f.set_c(true);
                } else {
                    cpu.state.regs.f.set_c(false);
                }
                value = wide as u8;
            }
            cpu.state.regs.a = value;
            let f = &mut cpu.state.regs.f;
            f.set_h(false);
            f.set_z(value == 0);
        }
        RLA => {
            let wide = (i32::from(cpu.state.regs.a) << 1) | i32::from(cpu.state.regs.f.c());
            cpu.state.regs.a = wide as u8;
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_h(false);
            f.set_n(false);
            f.set_c(wide >= 0x100);
        }
        RLCA => {
            let a = cpu.state.regs.a;
            cpu.state.regs.a = a.rotate_left(1);
            let carry = cpu.state.regs.a & 1 != 0;
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_h(false);
            f.set_n(false);
            f.set_c(carry);
        }
        RRA => {
            let low = cpu.state.regs.a & 1;
            cpu.state.regs.a = (cpu.state.regs.a >> 1) | (u8::from(cpu.state.regs.f.c()) << 7);
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_h(false);
            f.set_n(false);
            f.set_c(low != 0);
        }
        RRCA => {
            let low = cpu.state.regs.a & 1;
            cpu.state.regs.a = (cpu.state.regs.a >> 1) | (low << 7);
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_h(false);
            f.set_n(false);
            f.set_c(low != 0);
        }
        ADD_SP => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(ADD_SP_DELAY, 0);
        }
        ADD_SP_DELAY => {
            let diff = i32::from(cpu.state.bus as i8);
            let sum = i32::from(cpu.state.regs.sp) + diff;
            cpu.state.index = sum as u16;
            cpu.state.execution_state = ExecutionState::OP2;
            cpu.instruction = insn(ADD_SP_FINISH, 0);
            let sp = cpu.state.regs.sp;
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_n(false);
            f.set_c((diff & 0xFF) + i32::from(sp & 0xFF) >= 0x100);
            f.set_h((diff & 0xF) + i32::from(sp & 0xF) >= 0x10);
        }
        ADD_SP_FINISH => {
            cpu.state.regs.sp = cpu.state.index;
            cpu.state.execution_state = ExecutionState::STALL;
        }
        _ => {}
    }
}
