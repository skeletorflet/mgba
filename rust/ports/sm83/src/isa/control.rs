//! Control-flow stages: jumps, calls, returns, restarts and the stack-pointer shuffle.

use super::{NOP, condition, insn};
use crate::{ExecutionState, Sm83};

/// Condition-code arguments.
pub(super) const COND_NZ: u8 = 0;
pub(super) const COND_Z: u8 = 1;
pub(super) const COND_NC: u8 = 2;
pub(super) const COND_C: u8 = 3;
pub(super) const COND_ALWAYS: u8 = 4;

const JP_FINISH: u8 = 1;
const JP_DELAY: u8 = 2;
pub(super) const JP_COND: u8 = 3;
pub(super) const JP_HL: u8 = 4;
const JR_FINISH: u8 = 5;
pub(super) const JR_COND: u8 = 6;
const CALL_UPDATE_SPL: u8 = 7;
const CALL_UPDATE_SPH: u8 = 8;
const CALL_UPDATE_PCH: u8 = 9;
const CALL_UPDATE_PCL: u8 = 10;
pub(super) const CALL_COND: u8 = 11;
const RET_FINISH: u8 = 12;
const RET_UPDATE_SPL: u8 = 13;
const RET_UPDATE_SPH: u8 = 14;
pub(super) const RET_COND: u8 = 15;
pub(super) const RET: u8 = 16;
pub(super) const RETI: u8 = 17;
pub(super) const RST: u8 = 18;
const RST_UPDATE_SPH: u8 = 19;
const RST_UPDATE_SPL: u8 = 20;

fn ret_update_sph(cpu: &mut Sm83) {
    if cpu.state.condition {
        cpu.state.index = cpu.state.regs.sp;
        cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
        cpu.instruction = insn(RET_UPDATE_SPL, 0);
    }
}

pub(super) fn execute(cpu: &mut Sm83, kind: u8, arg: u8) {
    match kind {
        JP_FINISH => {
            if cpu.state.condition {
                cpu.state.regs.pc = (u16::from(cpu.state.bus) << 8) | cpu.state.index;
                let pc = cpu.state.regs.pc;
                cpu.memory.set_active_region(&mut cpu.state, pc);
                cpu.state.execution_state = ExecutionState::STALL;
            }
        }
        JP_DELAY => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(JP_FINISH, 0);
            cpu.state.index = u16::from(cpu.state.bus);
        }
        JP_COND => {
            let met = condition(&cpu.state, arg);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(JP_DELAY, 0);
            cpu.state.condition = met;
        }
        JP_HL => {
            cpu.state.regs.pc = cpu.state.regs.hl();
            let pc = cpu.state.regs.pc;
            cpu.memory.set_active_region(&mut cpu.state, pc);
        }
        JR_FINISH => {
            if cpu.state.condition {
                cpu.state.regs.pc = cpu
                    .state
                    .regs
                    .pc
                    .wrapping_add_signed(cpu.state.bus as i8 as i16);
                let pc = cpu.state.regs.pc;
                cpu.memory.set_active_region(&mut cpu.state, pc);
                cpu.state.execution_state = ExecutionState::STALL;
            }
        }
        JR_COND => {
            let met = condition(&cpu.state, arg);
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(JR_FINISH, 0);
            cpu.state.condition = met;
        }
        CALL_UPDATE_SPL => {
            cpu.state.index = cpu.state.index.wrapping_sub(1);
            cpu.state.bus = cpu.state.regs.sp as u8;
            cpu.state.regs.sp = cpu.state.index;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        CALL_UPDATE_SPH => {
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = insn(CALL_UPDATE_SPL, 0);
        }
        CALL_UPDATE_PCH => {
            if cpu.state.condition {
                let new_pc = (u16::from(cpu.state.bus) << 8) | cpu.state.index;
                let return_pc = cpu.state.regs.pc;
                cpu.state.bus = (return_pc >> 8) as u8;
                cpu.state.index = cpu.state.regs.sp.wrapping_sub(1);
                cpu.state.regs.sp = return_pc;
                cpu.state.regs.pc = new_pc;
                cpu.memory.set_active_region(&mut cpu.state, new_pc);
                cpu.state.execution_state = ExecutionState::OP2;
                cpu.instruction = insn(CALL_UPDATE_SPH, 0);
            }
        }
        CALL_UPDATE_PCL => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.state.index = u16::from(cpu.state.bus);
            cpu.instruction = insn(CALL_UPDATE_PCH, 0);
        }
        CALL_COND => {
            let met = condition(&cpu.state, arg);
            cpu.state.condition = met;
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(CALL_UPDATE_PCL, 0);
        }
        RET_FINISH => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_add(2);
            cpu.state.regs.pc |= u16::from(cpu.state.bus) << 8;
            let pc = cpu.state.regs.pc;
            cpu.memory.set_active_region(&mut cpu.state, pc);
            cpu.state.execution_state = ExecutionState::STALL;
        }
        RET_UPDATE_SPL => {
            cpu.state.index = cpu.state.regs.sp.wrapping_add(1);
            cpu.state.regs.pc = u16::from(cpu.state.bus);
            cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
            cpu.instruction = insn(RET_FINISH, 0);
        }
        RET_UPDATE_SPH => {
            if cpu.state.condition {
                cpu.state.index = cpu.state.regs.sp;
                cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
                cpu.instruction = insn(RET_UPDATE_SPL, 0);
            }
        }
        RET_COND => {
            let met = condition(&cpu.state, arg);
            cpu.state.condition = met;
            cpu.state.execution_state = ExecutionState::OP2;
            cpu.instruction = insn(RET_UPDATE_SPH, 0);
        }
        RET => {
            cpu.state.condition = true;
            ret_update_sph(cpu);
        }
        RETI => {
            cpu.state.condition = true;
            cpu.irq.set_interrupts(&mut cpu.state, true);
            ret_update_sph(cpu);
        }
        RST => {
            cpu.state.execution_state = ExecutionState::OP2;
            cpu.instruction = insn(RST_UPDATE_SPH, arg);
        }
        RST_UPDATE_SPH => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = (cpu.state.regs.pc >> 8) as u8;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = insn(RST_UPDATE_SPL, arg);
        }
        RST_UPDATE_SPL => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = cpu.state.regs.pc as u8;
            cpu.state.regs.pc = u16::from(arg) * 8;
            let pc = cpu.state.regs.pc;
            cpu.memory.set_active_region(&mut cpu.state, pc);
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = NOP;
        }
        _ => {}
    }
}
