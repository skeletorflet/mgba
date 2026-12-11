//! Prefixed instructions, interrupt entry and the halt/stop/illegal handlers.

use super::{NOP, cb_operation, insn, reg, set_reg};
use crate::{ExecutionState, Sm83};

pub(super) const CB: u8 = 112;
const CB_DELEGATE: u8 = 113;
const CB_APPLY: u8 = 114;
pub(super) const DI: u8 = 115;
pub(super) const EI: u8 = 116;
pub(super) const HALT: u8 = 117;
pub(super) const STOP: u8 = 118;
const STOP2: u8 = 119;
pub(super) const ILL: u8 = 120;
pub(crate) const IRQ: u8 = 121;
const IRQ_DELAY: u8 = 122;
const IRQ_FINISH: u8 = 123;
const IRQ_STALL: u8 = 124;

pub(super) fn execute(cpu: &mut Sm83, kind: u8, arg: u8) {
    match kind {
        CB => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(CB_DELEGATE, 0);
        }
        CB_DELEGATE => {
            let cb = cpu.state.bus;
            let index = cb & 7;
            if index == 6 {
                cpu.state.index = cpu.state.regs.hl();
                cpu.state.execution_state = ExecutionState::MEMORY_LOAD;
                cpu.instruction = insn(CB_APPLY, cb);
            } else {
                let value = reg(&cpu.state, index);
                let value = cb_operation(cpu, cb, value);
                set_reg(&mut cpu.state, index, value);
            }
        }
        CB_APPLY => {
            let mut value = cpu.state.bus;
            value = cb_operation(cpu, arg, value);
            cpu.state.bus = value;
            cpu.state.execution_state = if arg >> 6 == 1 {
                ExecutionState::FETCH
            } else {
                ExecutionState::MEMORY_STORE
            };
            cpu.instruction = NOP;
        }
        DI => cpu.irq.set_interrupts(&mut cpu.state, false),
        EI => cpu.irq.set_interrupts(&mut cpu.state, true),
        HALT => {
            cpu.irq.halt(&mut cpu.state);
            cpu.state.cycles -= cpu.state.t_multiplier;
        }
        STOP => {
            cpu.state.execution_state = ExecutionState::READ_PC;
            cpu.instruction = insn(STOP2, 0);
        }
        STOP2 => cpu.irq.stop(&mut cpu.state),
        ILL => cpu.irq.hit_illegal(&mut cpu.state),
        IRQ => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = (cpu.state.regs.pc >> 8) as u8;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = insn(IRQ_DELAY, 0);
        }
        IRQ_DELAY => {
            cpu.state.regs.sp = cpu.state.regs.sp.wrapping_sub(1);
            cpu.state.index = cpu.state.regs.sp;
            cpu.state.bus = cpu.state.regs.pc as u8;
            cpu.state.execution_state = ExecutionState::MEMORY_STORE;
            cpu.instruction = insn(IRQ_FINISH, 0);
            let vector = cpu.irq.irq_vector(&mut cpu.state);
            cpu.state.regs.pc = vector;
            cpu.memory.set_active_region(&mut cpu.state, vector);
        }
        IRQ_FINISH => {
            cpu.state.execution_state = ExecutionState::OP2;
            cpu.instruction = insn(IRQ_STALL, 0);
        }
        IRQ_STALL => cpu.state.execution_state = ExecutionState::STALL,
        _ => {}
    }
}
