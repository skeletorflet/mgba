//! Thumb instruction semantics, ported from `src/arm/isa-thumb.c`.

use std::cell::RefCell;
use std::rc::Rc;

use arm_core::{ARM_PC, Arm, CpuState, ExecutionMode, LsmDirection};

use crate::{
    ArmMemory, load_multiple, load8, load16, load32, mul_wait, ror, set_addition_flags,
    set_subtraction_carry_flags, set_subtraction_flags, store_multiple, store8, store16, store32,
    sxt8, sxt16, thumb_nonseq_delta, thumb_post, thumb_prefetch_cycles,
};

/// `THUMB_NEUTRAL_S`: Thumb neutral operations set only `N` and `Z`.
fn neutral(state: &mut CpuState, value: i32) {
    let mut psr = state.regs.cpsr;
    psr.set_n(value < 0);
    psr.set_z(value == 0);
    state.regs.cpsr = psr;
}

#[derive(Clone, Copy)]
enum Shift {
    Lsl,
    Lsr,
    Asr,
}

/// Executes one Thumb opcode, mirroring the function `_thumbTable[...]` would select.
pub(crate) fn execute(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, opcode: u32) {
    let mut current = thumb_prefetch_cycles(arm);

    match opcode >> 12 {
        0 | 1 => match (opcode >> 11) & 3 {
            0 => shift_immediate(arm, opcode, Shift::Lsl),
            1 => shift_immediate(arm, opcode, Shift::Lsr),
            2 => shift_immediate(arm, opcode, Shift::Asr),
            _ => match (opcode >> 9) & 3 {
                0 => add_sub_register(arm, opcode, false),
                1 => add_sub_register(arm, opcode, true),
                2 => add_sub_immediate(arm, opcode, false),
                _ => add_sub_immediate(arm, opcode, true),
            },
        },
        2 | 3 => immediate_alu(arm, opcode),
        4 => {
            if opcode < 0x4400 {
                data_processing(arm, memory, opcode, &mut current);
            } else if opcode < 0x4800 {
                high_register(arm, opcode, &mut current);
            } else {
                let rd = ((opcode >> 8) & 7) as usize;
                let immediate = (opcode & 0xFF) << 2;
                let address = (arm.state.regs.gprs[ARM_PC] as u32 & !3).wrapping_add(immediate);
                let value = load32(memory, address, &mut current);
                arm.state.regs.gprs[rd] = value as i32;
                thumb_post(arm, &mut current);
            }
        }
        5 => register_load_store(arm, memory, opcode, &mut current),
        6 | 7 => immediate_load_store(arm, memory, opcode, &mut current),
        8 => halfword_load_store(arm, memory, opcode, &mut current),
        9 => sp_relative_load_store(arm, memory, opcode, &mut current),
        10 => {
            let rd = ((opcode >> 8) & 7) as usize;
            let immediate = (opcode & 0xFF) << 2;
            let value = if opcode & 0x0800 == 0 {
                (arm.state.regs.gprs[ARM_PC] as u32 & !3).wrapping_add(immediate)
            } else {
                (arm.state.regs.gprs[arm_core::ARM_SP] as u32).wrapping_add(immediate)
            };
            arm.state.regs.gprs[rd] = value as i32;
        }
        11 => misc(arm, memory, opcode, &mut current),
        12 => block_transfer(arm, memory, opcode, &mut current),
        13 => conditional_branch(arm, opcode, &mut current),
        14 => {
            if opcode < 0xE800 {
                let immediate = ((opcode & 0x07FF) << 5) as u16 as i16;
                let offset = (immediate as i32) >> 4;
                arm.state.regs.gprs[ARM_PC] = arm.state.regs.gprs[ARM_PC].wrapping_add(offset);
                let cycles = arm.thumb_write_pc();
                current = current.wrapping_add(cycles);
            } else {
                arm.irq.hit_illegal(&mut arm.state, opcode);
            }
        }
        _ => {
            if opcode < 0xF800 {
                let immediate = ((opcode & 0x07FF) << 5) as u16 as i16;
                arm.state.regs.gprs[arm_core::ARM_LR] =
                    arm.state.regs.gprs[ARM_PC].wrapping_add((immediate as i32).wrapping_shl(7));
            } else {
                let immediate = ((opcode & 0x07FF) << 1) as u16;
                let pc = arm.state.regs.gprs[ARM_PC];
                arm.state.regs.gprs[ARM_PC] = (arm.state.regs.gprs[arm_core::ARM_LR] as u32)
                    .wrapping_add(u32::from(immediate))
                    as i32;
                arm.state.regs.gprs[arm_core::ARM_LR] = pc.wrapping_sub(1);
                let cycles = arm.thumb_write_pc();
                current = current.wrapping_add(cycles);
            }
        }
    }

    arm.state.cycles = arm.state.cycles.wrapping_add(current);
}

fn shift_immediate(arm: &mut Arm, opcode: u32, shift: Shift) {
    let immediate = (opcode >> 6) & 0x1F;
    let rd = (opcode & 7) as usize;
    let rm = ((opcode >> 3) & 7) as usize;
    let value = arm.state.regs.gprs[rm];

    match shift {
        Shift::Lsl => {
            if immediate == 0 {
                arm.state.regs.gprs[rd] = value;
            } else {
                let carry = ((value as u32) >> (32 - immediate)) & 1;
                arm.state.regs.cpsr.set_c(carry != 0);
                arm.state.regs.gprs[rd] = value.wrapping_shl(immediate);
            }
        }
        Shift::Lsr => {
            if immediate == 0 {
                arm.state.regs.cpsr.set_c(value < 0);
                arm.state.regs.gprs[rd] = 0;
            } else {
                let carry = ((value as u32) >> (immediate - 1)) & 1;
                arm.state.regs.cpsr.set_c(carry != 0);
                arm.state.regs.gprs[rd] = ((value as u32) >> immediate) as i32;
            }
        }
        Shift::Asr => {
            if immediate == 0 {
                let negative = value < 0;
                arm.state.regs.cpsr.set_c(negative);
                arm.state.regs.gprs[rd] = if negative { -1 } else { 0 };
            } else {
                let carry = ((value >> (immediate - 1)) & 1) as u32;
                arm.state.regs.cpsr.set_c(carry != 0);
                arm.state.regs.gprs[rd] = value >> immediate;
            }
        }
    }

    let result = arm.state.regs.gprs[rd];
    neutral(&mut arm.state, result);
}

fn add_sub_register(arm: &mut Arm, opcode: u32, subtract: bool) {
    let rm = ((opcode >> 6) & 7) as usize;
    let rd = (opcode & 7) as usize;
    let rn = ((opcode >> 3) & 7) as usize;
    let rn_value = arm.state.regs.gprs[rn];
    let rm_value = arm.state.regs.gprs[rm];

    if subtract {
        let result = rn_value.wrapping_sub(rm_value);
        arm.state.regs.gprs[rd] = result;
        set_subtraction_flags(&mut arm.state, rn_value, rm_value, result);
    } else {
        let result = rn_value.wrapping_add(rm_value);
        arm.state.regs.gprs[rd] = result;
        set_addition_flags(&mut arm.state, rn_value, rm_value, result);
    }
}

fn add_sub_immediate(arm: &mut Arm, opcode: u32, subtract: bool) {
    let rd = (opcode & 7) as usize;
    let rn = ((opcode >> 3) & 7) as usize;
    let immediate = ((opcode >> 6) & 7) as i32;
    let rn_value = arm.state.regs.gprs[rn];

    if subtract {
        let result = rn_value.wrapping_sub(immediate);
        arm.state.regs.gprs[rd] = result;
        set_subtraction_flags(&mut arm.state, rn_value, immediate, result);
    } else {
        let result = rn_value.wrapping_add(immediate);
        arm.state.regs.gprs[rd] = result;
        set_addition_flags(&mut arm.state, rn_value, immediate, result);
    }
}

fn immediate_alu(arm: &mut Arm, opcode: u32) {
    let rd = ((opcode >> 8) & 7) as usize;
    let immediate = (opcode & 0xFF) as i32;
    let old = arm.state.regs.gprs[rd];

    match (opcode >> 11) & 3 {
        0 => {
            arm.state.regs.gprs[rd] = immediate;
            neutral(&mut arm.state, immediate);
        }
        1 => {
            let result = old.wrapping_sub(immediate);
            set_subtraction_flags(&mut arm.state, old, immediate, result);
        }
        2 => {
            let result = old.wrapping_add(immediate);
            arm.state.regs.gprs[rd] = result;
            set_addition_flags(&mut arm.state, old, immediate, result);
        }
        _ => {
            let result = old.wrapping_sub(immediate);
            arm.state.regs.gprs[rd] = result;
            set_subtraction_flags(&mut arm.state, old, immediate, result);
        }
    }
}

fn data_processing(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let rd = (opcode & 7) as usize;
    let rn = ((opcode >> 3) & 7) as usize;
    let rd_value = arm.state.regs.gprs[rd];
    let rn_value = arm.state.regs.gprs[rn];

    match (opcode >> 6) & 0xF {
        0x0 => {
            arm.state.regs.gprs[rd] = rd_value & rn_value;
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x1 => {
            arm.state.regs.gprs[rd] = rd_value ^ rn_value;
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x2 => {
            let shift = (rn_value & 0xFF) as u32;
            if shift != 0 {
                if shift < 32 {
                    let carry = ((rd_value as u32) >> (32 - shift)) & 1;
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = rd_value.wrapping_shl(shift);
                } else {
                    let carry = if shift > 32 { 0 } else { (rd_value as u32) & 1 };
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = 0;
                }
            }
            *current = current.wrapping_add(1);
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x3 => {
            let shift = (rn_value & 0xFF) as u32;
            if shift != 0 {
                if shift < 32 {
                    let carry = ((rd_value as u32) >> (shift - 1)) & 1;
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = ((rd_value as u32) >> shift) as i32;
                } else {
                    let carry = if shift > 32 {
                        0
                    } else {
                        ((rd_value as u32) >> 31) & 1
                    };
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = 0;
                }
            }
            *current = current.wrapping_add(1);
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x4 => {
            let shift = (rn_value & 0xFF) as u32;
            if shift != 0 {
                if shift < 32 {
                    let carry = ((rd_value >> (shift - 1)) & 1) as u32;
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = rd_value >> shift;
                } else {
                    let negative = rd_value < 0;
                    arm.state.regs.cpsr.set_c(negative);
                    arm.state.regs.gprs[rd] = if negative { -1 } else { 0 };
                }
            }
            *current = current.wrapping_add(1);
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x5 => {
            let carry = arm.state.regs.cpsr.c();
            let result = rd_value.wrapping_add(rn_value).wrapping_add(carry as i32);
            arm.state.regs.gprs[rd] = result;
            set_addition_flags(&mut arm.state, rd_value, rn_value, result);
        }
        0x6 => {
            let carry = arm.state.regs.cpsr.c();
            let result = rd_value.wrapping_sub(rn_value).wrapping_sub(!carry as i32);
            arm.state.regs.gprs[rd] = result;
            set_subtraction_carry_flags(&mut arm.state, rd_value, rn_value, result, !carry);
        }
        0x7 => {
            let shift = (rn_value & 0xFF) as u32;
            if shift != 0 {
                let rotate = shift & 0x1F;
                if rotate > 0 {
                    let carry = ((rd_value as u32) >> (rotate - 1)) & 1;
                    arm.state.regs.cpsr.set_c(carry != 0);
                    arm.state.regs.gprs[rd] = ror(rd_value as u32, rotate) as i32;
                } else {
                    let negative = rd_value < 0;
                    arm.state.regs.cpsr.set_c(negative);
                }
            }
            *current = current.wrapping_add(1);
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0x8 => {
            let result = rd_value & rn_value;
            neutral(&mut arm.state, result);
        }
        0x9 => {
            let result = rn_value.wrapping_neg();
            arm.state.regs.gprs[rd] = result;
            set_subtraction_flags(&mut arm.state, 0, rn_value, result);
        }
        0xA => {
            let result = rd_value.wrapping_sub(rn_value);
            set_subtraction_flags(&mut arm.state, rd_value, rn_value, result);
        }
        0xB => {
            let result = rd_value.wrapping_add(rn_value);
            set_addition_flags(&mut arm.state, rd_value, rn_value, result);
        }
        0xC => {
            arm.state.regs.gprs[rd] = rd_value | rn_value;
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        0xD => {
            let stall = mul_wait(rd_value, 0, true);
            let cycles = memory.borrow_mut().stall(stall);
            *current = current.wrapping_add(cycles);
            arm.state.regs.gprs[rd] = rd_value.wrapping_mul(rn_value);
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
            *current = current.wrapping_add(thumb_nonseq_delta(arm));
        }
        0xE => {
            arm.state.regs.gprs[rd] = rd_value & !rn_value;
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
        _ => {
            arm.state.regs.gprs[rd] = !rn_value;
            let result = arm.state.regs.gprs[rd];
            neutral(&mut arm.state, result);
        }
    }
}

fn high_register(arm: &mut Arm, opcode: u32, current: &mut i32) {
    let operation = (opcode >> 8) & 3;
    if operation == 3 {
        if opcode & 0x80 == 0 {
            let rm = ((opcode >> 3) & 0xF) as usize;
            let target = arm.state.regs.gprs[rm];
            arm.set_mode(ExecutionMode::from_thumb(target & 1 != 0));
            arm.state.regs.gprs[ARM_PC] = target & !1;
            let cycles = match arm.state.execution_mode {
                ExecutionMode::Thumb => arm.thumb_write_pc(),
                ExecutionMode::Arm => arm.arm_write_pc(),
            };
            *current = current.wrapping_add(cycles);
        } else {
            arm.irq.hit_illegal(&mut arm.state, opcode);
        }
        return;
    }

    let rd = ((opcode & 7) | ((opcode >> 4) & 8)) as usize;
    let rm = (((opcode >> 3) & 7) | ((opcode >> 3) & 8)) as usize;
    match operation {
        0 => {
            arm.state.regs.gprs[rd] = arm.state.regs.gprs[rd].wrapping_add(arm.state.regs.gprs[rm]);
            if rd == ARM_PC {
                let cycles = arm.thumb_write_pc();
                *current = current.wrapping_add(cycles);
            }
        }
        1 => {
            let left = arm.state.regs.gprs[rd];
            let right = arm.state.regs.gprs[rm];
            let result = left.wrapping_sub(right);
            set_subtraction_flags(&mut arm.state, left, right, result);
        }
        _ => {
            arm.state.regs.gprs[rd] = arm.state.regs.gprs[rm];
            if rd == ARM_PC {
                let cycles = arm.thumb_write_pc();
                *current = current.wrapping_add(cycles);
            }
        }
    }
}

fn immediate_load_store(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let byte = opcode & 0x1000 != 0;
    let load = opcode & 0x0800 != 0;
    let immediate = (opcode >> 6) & 0x1F;
    let offset = if byte { immediate } else { immediate << 2 };
    let rn = ((opcode >> 3) & 7) as usize;
    let rd = (opcode & 7) as usize;
    let address = (arm.state.regs.gprs[rn] as u32).wrapping_add(offset);

    if load {
        let value = if byte {
            load8(memory, address, current)
        } else {
            load32(memory, address, current)
        };
        arm.state.regs.gprs[rd] = value as i32;
        thumb_post(arm, current);
    } else {
        let value = arm.state.regs.gprs[rd];
        if byte {
            store8(memory, address, value as i8, current);
        } else {
            store32(memory, address, value, current);
        }
        thumb_post(arm, current);
    }
}

fn halfword_load_store(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let load = opcode & 0x0800 != 0;
    let immediate = ((opcode >> 6) & 0x1F) << 1;
    let rn = ((opcode >> 3) & 7) as usize;
    let rd = (opcode & 7) as usize;
    let address = (arm.state.regs.gprs[rn] as u32).wrapping_add(immediate);

    if load {
        let value = load16(memory, address, current);
        arm.state.regs.gprs[rd] = value as i32;
        thumb_post(arm, current);
    } else {
        let value = arm.state.regs.gprs[rd];
        store16(memory, address, value as i16, current);
        thumb_post(arm, current);
    }
}

fn sp_relative_load_store(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let load = opcode & 0x0800 != 0;
    let rd = ((opcode >> 8) & 7) as usize;
    let immediate = (opcode & 0xFF) << 2;
    let address = (arm.state.regs.gprs[arm_core::ARM_SP] as u32).wrapping_add(immediate);

    if load {
        let value = load32(memory, address, current);
        arm.state.regs.gprs[rd] = value as i32;
        thumb_post(arm, current);
    } else {
        let value = arm.state.regs.gprs[rd];
        store32(memory, address, value, current);
        thumb_post(arm, current);
    }
}

fn register_load_store(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let rm = ((opcode >> 6) & 7) as usize;
    let rd = (opcode & 7) as usize;
    let rn = ((opcode >> 3) & 7) as usize;
    let address = (arm.state.regs.gprs[rn] as u32).wrapping_add(arm.state.regs.gprs[rm] as u32);

    match (opcode >> 9) & 7 {
        0 => {
            let value = arm.state.regs.gprs[rd];
            store32(memory, address, value, current);
            thumb_post(arm, current);
        }
        1 => {
            let value = arm.state.regs.gprs[rd];
            store16(memory, address, value as i16, current);
            thumb_post(arm, current);
        }
        2 => {
            let value = arm.state.regs.gprs[rd];
            store8(memory, address, value as i8, current);
            thumb_post(arm, current);
        }
        3 => {
            let value = sxt8(load8(memory, address, current));
            arm.state.regs.gprs[rd] = value;
            thumb_post(arm, current);
        }
        4 => {
            let value = load32(memory, address, current);
            arm.state.regs.gprs[rd] = value as i32;
            thumb_post(arm, current);
        }
        5 => {
            let value = load16(memory, address, current);
            arm.state.regs.gprs[rd] = value as i32;
            thumb_post(arm, current);
        }
        6 => {
            let value = load8(memory, address, current);
            arm.state.regs.gprs[rd] = value as i32;
            thumb_post(arm, current);
        }
        _ => {
            let value = load16(memory, address, current);
            arm.state.regs.gprs[rd] = if address & 1 != 0 {
                sxt8(value)
            } else {
                sxt16(value)
            };
            thumb_post(arm, current);
        }
    }
}

fn misc(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, opcode: u32, current: &mut i32) {
    match opcode & 0xFF00 {
        0xB000 => {
            let immediate = (opcode & 0x7F) << 2;
            let sp = arm.state.regs.gprs[arm_core::ARM_SP];
            arm.state.regs.gprs[arm_core::ARM_SP] = if opcode & 0x80 == 0 {
                sp.wrapping_add(immediate as i32)
            } else {
                sp.wrapping_sub(immediate as i32)
            };
        }
        0xB400 => {
            let mask = (opcode & 0xFF) as i32;
            push(arm, memory, mask, current);
        }
        0xB500 => {
            let mask = ((opcode & 0xFF) as i32) | (1 << arm_core::ARM_LR);
            push(arm, memory, mask, current);
        }
        0xBC00 => {
            let mask = (opcode & 0xFF) as i32;
            pop(arm, memory, mask, current, false);
        }
        0xBD00 => {
            let mask = ((opcode & 0xFF) as i32) | (1 << ARM_PC);
            pop(arm, memory, mask, current, true);
        }
        0xBE00 => {
            arm.irq.bkpt16(&mut arm.state, (opcode & 0xFF) as i32);
            *current = 0;
        }
        _ => {
            arm.irq.hit_illegal(&mut arm.state, opcode);
        }
    }
}

fn push(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, mask: i32, current: &mut i32) {
    let address = arm.state.regs.gprs[arm_core::ARM_SP] as u32;
    let new_address = store_multiple(memory, address, mask, LsmDirection::Db, current);
    *current = current.wrapping_add(thumb_nonseq_delta(arm));
    arm.state.regs.gprs[arm_core::ARM_SP] = new_address as i32;
}

fn pop(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, mask: i32, current: &mut i32, pc: bool) {
    let address = arm.state.regs.gprs[arm_core::ARM_SP] as u32;
    let new_address = load_multiple(memory, address, mask, LsmDirection::Ia, current);
    *current = current.wrapping_add(thumb_nonseq_delta(arm));
    arm.state.regs.gprs[arm_core::ARM_SP] = new_address as i32;
    if pc {
        let cycles = arm.thumb_write_pc();
        *current = current.wrapping_add(cycles);
    }
}

fn block_transfer(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let rn = ((opcode >> 8) & 7) as usize;
    let mask = (opcode & 0xFF) as i32;
    let address = arm.state.regs.gprs[rn] as u32;

    if opcode & 0x0800 != 0 {
        let new_address = load_multiple(memory, address, mask, LsmDirection::Ia, current);
        *current = current.wrapping_add(thumb_nonseq_delta(arm));
        if mask == 0 {
            let cycles = arm.thumb_write_pc();
            *current = current.wrapping_add(cycles);
        }
        if ((1i32 << rn) & mask) == 0 {
            arm.state.regs.gprs[rn] = new_address as i32;
        }
    } else {
        let new_address = store_multiple(memory, address, mask, LsmDirection::Ia, current);
        *current = current.wrapping_add(thumb_nonseq_delta(arm));
        arm.state.regs.gprs[rn] = new_address as i32;
    }
}

fn conditional_branch(arm: &mut Arm, opcode: u32, current: &mut i32) {
    let condition = (opcode >> 8) & 0xF;
    if condition < 0xE {
        if crate::test_condition(&arm.state, condition) {
            let immediate = opcode as u8 as i8 as i32;
            arm.state.regs.gprs[ARM_PC] =
                arm.state.regs.gprs[ARM_PC].wrapping_add(immediate.wrapping_shl(1));
            let cycles = arm.thumb_write_pc();
            *current = current.wrapping_add(cycles);
        }
    } else if condition == 0xE {
        arm.irq.hit_illegal(&mut arm.state, opcode);
    } else {
        arm.irq.swi16(&mut arm.state, (opcode & 0xFF) as i32);
    }
}
