//! Load/store stages: register moves, immediates, `(HL)` indirection, the 16-bit address
//! forms, I/O ports, stack pointer arithmetic and push/pop.

use super::{NOP, insn, reg, set_reg};
use crate::{ExecutionState, Sm83};

pub(super) const LD_REG: u8 = 32;
const LD_REG_BUS: u8 = 33;
pub(super) const LD_HL_REG: u8 = 34;
pub(super) const LD_REG_IMM: u8 = 35;
pub(super) const LD_HL_IMM: u8 = 36;
const LD_HL_BUS: u8 = 37;
pub(super) const LD_BC_A: u8 = 38;
pub(super) const LD_DE_A: u8 = 39;
pub(super) const LD_A_BC: u8 = 40;
pub(super) const LD_A_DE: u8 = 41;
pub(super) const LD_NN_A: u8 = 42;
const LD_NN_A_ADDR: u8 = 43;
const LD_NN_A_FINISH: u8 = 44;
pub(super) const LD_A_NN: u8 = 45;
const LD_A_NN_ADDR: u8 = 46;
const LD_A_NN_FINISH: u8 = 47;
pub(super) const LD_NN_SP: u8 = 48;
const LD_NN_SP_ADDR: u8 = 49;
const LD_NN_SP_L: u8 = 50;
const LD_NN_SP_H: u8 = 51;
pub(super) const LD_IO_A_N: u8 = 52;
const LD_IO_A_N_DELAY: u8 = 53;
pub(super) const LD_A_IO_N: u8 = 54;
const LD_A_IO_N_DELAY: u8 = 55;
pub(super) const LD_IO_A_C: u8 = 56;
pub(super) const LD_A_IO_C: u8 = 57;
pub(super) const LD_BC: u8 = 58;
const LD_BC_L: u8 = 59;
pub(super) const LD_DE: u8 = 60;
const LD_DE_L: u8 = 61;
pub(super) const LD_HL: u8 = 62;
const LD_HL_L: u8 = 63;
pub(super) const LD_SP: u8 = 64;
const LD_SP_L: u8 = 65;
const LD_SP_H: u8 = 66;
pub(super) const LD_HL_SP: u8 = 67;
const LD_HL_SP_DELAY: u8 = 68;
pub(super) const LD_SP_HL: u8 = 69;
pub(super) const LDI_HL_A: u8 = 70;
pub(super) const LDD_HL_A: u8 = 71;
pub(super) const LD_A_IHL: u8 = 72;
pub(super) const LD_A_DHL: u8 = 73;
pub(super) const POP: u8 = 74;
const POP_DELAY: u8 = 75;
pub(super) const PUSH: u8 = 76;
const PUSH_DELAY: u8 = 77;
const PUSH_FINISH: u8 = 78;

fn pair_high(cpu: &Sm83, pair: u8) -> u8 {
    match pair {
        0 => cpu.state.regs.b,
        1 => cpu.state.regs.d,
        2 => cpu.state.regs.h,
        _ => cpu.state.regs.a,
    }
}

fn pair_low(cpu: &Sm83, pair: u8) -> u8 {
    match pair {
        0 => cpu.state.regs.c,
        1 => cpu.state.regs.e,
        2 => cpu.state.regs.l,
        _ => cpu.state.regs.f.0,
    }
}

fn set_pair_low(cpu: &mut Sm83, pair: u8, value: u8) {
    match pair {
        0 => cpu.state.regs.c = value,
        1 => cpu.state.regs.e = value,
        2 => cpu.state.regs.l = value,
        _ => cpu.state.regs.f.0 = value,
    }
}

fn high_index(pair: u8) -> u8 {
    match pair {
        0 => 0,
        1 => 2,
        2 => 4,
        _ => 7,
    }
}

fn store_bus_at_hl(cpu: &mut Sm83) {
    cpu.state.index = cpu.state.regs.hl();
    cpu.state.execution_state = ExecutionState::MEMORY_STORE;
    cpu.instruction = NOP;
}

pub(super) fn execute(cpu: &mut Sm83, kind: u8, arg: u8) {
    match kind {
        LD_REG => {
            let dst = arg >> 3;
            let src = arg & 7;
            if src == 6 {
                cpu.state.index = cpu.state.regs.hl();
                cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
                cpu.instruction = insn(LD_REG_BUS, dst);
            } else if dst == 6 {
                cpu.state.bus = reg(&cpu.state, src);
                store_bus_at_hl(cpu);
            } else {
                let value = reg(&cpu.state, src);
                set_reg(&mut cpu.state, dst, value);
            }
        }
        LD_REG_BUS => {
            let value = cpu.state.bus;
            set_reg(&mut cpu.state, arg, value);
        }
        LD_HL_REG => {
            cpu.state.bus = reg(&cpu.state, arg);
            store_bus_at_hl(cpu);
        }
        LD_REG_IMM => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_REG_BUS, arg);
        }
        LD_HL_IMM => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_HL_BUS, 0);
        }
        LD_HL_BUS => store_bus_at_hl(cpu),
        LD_BC_A => {
            cpu.state.index = cpu.state.regs.bc();
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_DE_A => {
            cpu.state.index = cpu.state.regs.de();
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_A_BC => {
            cpu.state.index = cpu.state.regs.bc();
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_A_DE => {
            cpu.state.index = cpu.state.regs.de();
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_NN_A => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_NN_A_ADDR, 0);
        }
        LD_NN_A_ADDR => {
            cpu.state.index = u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_NN_A_FINISH, 0);
        }
        LD_NN_A_FINISH => {
            cpu.state.index |= u16::from(cpu.state.bus) << 8;
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_A_NN => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_A_NN_ADDR, 0);
        }
        LD_A_NN_ADDR => {
            cpu.state.index = u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_A_NN_FINISH, 0);
        }
        LD_A_NN_FINISH => {
            cpu.state.index |= u16::from(cpu.state.bus) << 8;
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_NN_SP => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_NN_SP_ADDR, 0);
        }
        LD_NN_SP_ADDR => {
            cpu.state.index = u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_NN_SP_L, 0);
        }
        LD_NN_SP_L => {
            cpu.state.index |= u16::from(cpu.state.bus) << 8;
            cpu.state.bus = cpu.state.regs.sp as u8;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = insn(LD_NN_SP_H, 0);
        }
        LD_NN_SP_H => {
            cpu.state.index = cpu.state.index.wrapping_add(1);
            cpu.state.bus = (cpu.state.regs.sp >> 8) as u8;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_IO_A_N => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_IO_A_N_DELAY, 0);
        }
        LD_IO_A_N_DELAY => {
            cpu.state.index = 0xFF00 | u16::from(cpu.state.bus);
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_A_IO_N => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_A_IO_N_DELAY, 0);
        }
        LD_A_IO_N_DELAY => {
            cpu.state.index = 0xFF00 | u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_IO_A_C => {
            cpu.state.index = 0xFF00 | u16::from(cpu.state.regs.c);
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_A_IO_C => {
            cpu.state.index = 0xFF00 | u16::from(cpu.state.regs.c);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_BC => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_BC_L, 0);
        }
        LD_BC_L => {
            cpu.state.regs.c = cpu.state.bus;
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_REG_BUS, 0);
        }
        LD_DE => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_DE_L, 0);
        }
        LD_DE_L => {
            cpu.state.regs.e = cpu.state.bus;
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_REG_BUS, 2);
        }
        LD_HL => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_HL_L, 0);
        }
        LD_HL_L => {
            cpu.state.regs.l = cpu.state.bus;
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_REG_BUS, 4);
        }
        LD_SP => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_SP_L, 0);
        }
        LD_SP_L => {
            cpu.state.regs.sp = u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_SP_H, 0);
        }
        LD_SP_H => cpu.state.regs.sp |= u16::from(cpu.state.bus) << 8,
        LD_HL_SP => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(LD_HL_SP_DELAY, 0);
        }
        LD_HL_SP_DELAY => {
            let diff = i32::from(cpu.state.bus as i8);
            let sp = cpu.state.regs.sp;
            let sum = i32::from(sp) + diff;
            cpu.state.regs.set_hl(sum as u16);
            cpu.state.execution_state = ExecutionState::STALL;
            let f = &mut cpu.state.regs.f;
            f.set_z(false);
            f.set_n(false);
            f.set_c((diff & 0xFF) + i32::from(sp & 0xFF) >= 0x100);
            f.set_h((diff & 0xF) + i32::from(sp & 0xF) >= 0x10);
        }
        LD_SP_HL => {
            cpu.state.regs.sp = cpu.state.regs.hl();
            cpu.state.execution_state = ExecutionState::STALL;
        }
        LDI_HL_A => {
            let address = cpu.state.regs.hl();
            cpu.state.index = address;
            cpu.state.regs.set_hl(address.wrapping_add(1));
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LDD_HL_A => {
            let address = cpu.state.regs.hl();
            cpu.state.index = address;
            cpu.state.regs.set_hl(address.wrapping_sub(1));
            cpu.state.bus = cpu.state.regs.a;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        LD_A_IHL => {
            let address = cpu.state.regs.hl();
            cpu.state.index = address;
            cpu.state.regs.set_hl(address.wrapping_add(1));
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        LD_A_DHL => {
            let address = cpu.state.regs.hl();
            cpu.state.index = address;
            cpu.state.regs.set_hl(address.wrapping_sub(1));
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(LD_REG_BUS, 7);
        }
        POP => {
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_add(1);
            cpu.instruction = insn(POP_DELAY, arg);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
        }
        POP_DELAY => {
            if arg == 3 {
                cpu.state.regs.f.0 = cpu.state.bus;
            } else {
                set_pair_low(cpu, arg, cpu.state.bus);
            }
            cpu.state.regs.f.0 &= 0xF0;
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_add(1);
            cpu.instruction = insn(LD_REG_BUS, high_index(arg));
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
        }
        PUSH => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = pair_high(cpu, arg);
            cpu.instruction = insn(PUSH_DELAY, arg);
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
        }
        PUSH_DELAY => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = pair_low(cpu, arg);
            cpu.instruction = insn(PUSH_FINISH, 0);
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
        }
        PUSH_FINISH => cpu.state.execution_state = ExecutionState::STALL,
        _ => {}
    }
}
