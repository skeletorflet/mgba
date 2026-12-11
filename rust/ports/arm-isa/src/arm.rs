//! ARM instruction semantics, ported from `src/arm/isa-arm.c`.

use std::cell::RefCell;
use std::rc::Rc;

use arm_core::{ARM_PC, Arm, ExecutionMode, LsmDirection, PrivilegeMode, Psr};

use crate::{
    ArmMemory, CpTable, ShiftKind, apply_shift, arm_load_post, arm_nonseq_delta,
    arm_prefetch_cycles, arm_store_post, flags_or_restore, load_multiple, load8, load16, load32,
    mode_has_spsr, mul_wait, ror, set_addition_flags, set_neutral_flags, set_neutral_hi_flags,
    set_subtraction_carry_flags, set_subtraction_flags, store_multiple, store8, store16, store32,
    writeback,
};

/// ARM data-processing operation, from opcode bits 24-21.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AluOp {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Rsc,
    Tst,
    Teq,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
}

impl AluOp {
    const fn from_index(index: u8) -> Self {
        match index & 0xF {
            0x0 => AluOp::And,
            0x1 => AluOp::Eor,
            0x2 => AluOp::Sub,
            0x3 => AluOp::Rsb,
            0x4 => AluOp::Add,
            0x5 => AluOp::Adc,
            0x6 => AluOp::Sbc,
            0x7 => AluOp::Rsc,
            0x8 => AluOp::Tst,
            0x9 => AluOp::Teq,
            0xA => AluOp::Cmp,
            0xB => AluOp::Cmn,
            0xC => AluOp::Orr,
            0xD => AluOp::Mov,
            0xE => AluOp::Bic,
            _ => AluOp::Mvn,
        }
    }

    const fn writes_register(self) -> bool {
        !matches!(self, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn)
    }
}

/// One emitted multiply function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MulKind {
    Mul,
    Mla,
    Umull,
    Umlal,
    Smull,
    Smlal,
}

/// One emitted extra (halfword/signed) load-store function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtraKind {
    Half,
    SignedByte,
    SignedHalf,
}

/// Executes one ARM opcode, mirroring the function `_armTable[...]` would select.
pub(crate) fn execute(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    cp: &mut CpTable,
    opcode: u32,
) {
    let mut current = arm_prefetch_cycles(arm);

    match (opcode >> 26) & 3 {
        0 => {
            if opcode & 0x0200_0000 != 0 {
                // Data processing with an immediate shifter operand.
                let block = ((opcode >> 20) & 0xFF) as u8;
                let op = AluOp::from_index(block >> 1);
                let s = block & 1 != 0;
                if op == AluOp::Teq && !s {
                    msr(arm, memory, opcode, false, true);
                } else if op == AluOp::Cmn && !s {
                    msr(arm, memory, opcode, true, true);
                } else {
                    data_processing(arm, opcode, op, s, ShiftKind::Immediate, &mut current);
                }
            } else {
                data_processing_block(arm, memory, opcode, &mut current);
            }
        }
        1 => load_store(arm, memory, opcode, &mut current),
        2 => {
            if opcode & 0x0200_0000 == 0 {
                block_transfer(arm, memory, opcode, &mut current);
            } else {
                branch(arm, opcode, &mut current);
            }
        }
        _ => coprocessor(arm, cp, opcode),
    }

    arm.state.cycles = arm.state.cycles.wrapping_add(current);
}

fn shift_kind(index: u8) -> ShiftKind {
    match (index >> 1) & 3 {
        0 => ShiftKind::Lsl,
        1 => ShiftKind::Lsr,
        2 => ShiftKind::Asr,
        _ => ShiftKind::Ror,
    }
}

/// Decodes the blocks with bit 25 clear (multiply, extra load-store, PSR transfers and the
/// register-specified data-processing encodings).
fn data_processing_block(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let index = ((opcode >> 4) & 0xF) as u8;
    let block = ((opcode >> 20) & 0xFF) as u8;

    if block < 0x10 {
        if index & 0x9 == 0x9 {
            special_low(arm, memory, opcode, block, index, current);
        } else {
            data_processing(
                arm,
                opcode,
                AluOp::from_index(block >> 1),
                block & 1 != 0,
                shift_kind(index),
                current,
            );
        }
        return;
    }

    match block {
        0x10 => match index {
            0 => mrs(arm, opcode, false),
            9 => swap(arm, memory, opcode, false, current),
            11 => extra(arm, memory, opcode, current),
            _ => illegal(arm, opcode),
        },
        0x12 => match index {
            0 => msr(arm, memory, opcode, false, false),
            1 => branch_exchange(arm, opcode, current),
            7 => {
                let immediate = (((opcode >> 4) & 0xFFF0) | (opcode & 0xF)) as i32;
                arm.irq.bkpt32(&mut arm.state, immediate);
                *current = 0;
            }
            11 => extra(arm, memory, opcode, current),
            _ => illegal(arm, opcode),
        },
        0x14 => match index {
            0 => mrs(arm, opcode, true),
            9 => swap(arm, memory, opcode, true, current),
            11 => extra(arm, memory, opcode, current),
            _ => illegal(arm, opcode),
        },
        0x16 => match index {
            0 => msr(arm, memory, opcode, true, false),
            11 => extra(arm, memory, opcode, current),
            _ => illegal(arm, opcode),
        },
        0x11 | 0x13 | 0x15 | 0x17 => {
            high_alu(
                arm,
                memory,
                opcode,
                AluOp::from_index(block >> 1),
                true,
                index,
                current,
            );
        }
        _ => {
            high_alu(
                arm,
                memory,
                opcode,
                AluOp::from_index(block >> 1),
                block & 1 != 0,
                index,
                current,
            );
        }
    }
}

/// Data-processing blocks 0x11-0x1F: the special index cells hold the extra load-store
/// encodings (or an illegal instruction) and the rest are shifter operands.
fn high_alu(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    op: AluOp,
    s: bool,
    index: u8,
    current: &mut i32,
) {
    if index & 0x9 == 0x9 {
        if index == 9 {
            illegal(arm, opcode);
        } else {
            extra(arm, memory, opcode, current);
        }
    } else {
        data_processing(arm, opcode, op, s, shift_kind(index), current);
    }
}

/// Blocks 0x00-0x0F: multiply, multiply-long or extra load-store at the special cells.
fn special_low(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    block: u8,
    index: u8,
    current: &mut i32,
) {
    match index {
        9 => {
            if block & 0xFC == 0x00 {
                multiply(arm, memory, opcode, block, current);
            } else if block & 0xF8 == 0x08 {
                multiply_long(arm, memory, opcode, block, current);
            } else {
                illegal(arm, opcode);
            }
        }
        11 | 13 | 15 => {
            let load = opcode & 0x0010_0000 != 0;
            let kind = match index {
                11 => ExtraKind::Half,
                13 => ExtraKind::SignedByte,
                _ => ExtraKind::SignedHalf,
            };
            if !load && kind != ExtraKind::Half {
                illegal(arm, opcode);
            } else {
                extra(arm, memory, opcode, current);
            }
        }
        _ => illegal(arm, opcode),
    }
}

fn data_processing(
    arm: &mut Arm,
    opcode: u32,
    op: AluOp,
    s: bool,
    kind: ShiftKind,
    current: &mut i32,
) {
    apply_shift(&mut arm.state, opcode, kind);

    let rd = ((opcode >> 12) & 0xF) as usize;
    let rn = ((opcode >> 16) & 0xF) as usize;
    let mut n = arm.state.regs.gprs[rn];
    if rn == ARM_PC && (opcode & 0x0200_0010) == 0x0000_0010 {
        n = n.wrapping_add(4);
    }
    let m = arm.state.shifter_operand;
    let shifter_carry = arm.state.shifter_carry_out;
    let carry = arm.state.regs.cpsr.c();

    let result = match op {
        AluOp::And | AluOp::Tst => n & m,
        AluOp::Eor | AluOp::Teq => n ^ m,
        AluOp::Sub | AluOp::Cmp => n.wrapping_sub(m),
        AluOp::Rsb => m.wrapping_sub(n),
        AluOp::Add | AluOp::Cmn => n.wrapping_add(m),
        AluOp::Adc => n.wrapping_add(m).wrapping_add(carry as i32),
        AluOp::Sbc => n.wrapping_sub(m).wrapping_sub(!carry as i32),
        AluOp::Rsc => m.wrapping_sub(n).wrapping_sub(!carry as i32),
        AluOp::Orr => n | m,
        AluOp::Mov => m,
        AluOp::Bic => n & !m,
        AluOp::Mvn => !m,
    };

    if op.writes_register() {
        arm.state.regs.gprs[rd] = result;
    }

    if s || matches!(op, AluOp::Tst | AluOp::Teq | AluOp::Cmp | AluOp::Cmn) {
        match op {
            AluOp::Add | AluOp::Adc | AluOp::Cmn => {
                flags_or_restore(arm, rd, |state| set_addition_flags(state, n, m, result));
            }
            AluOp::Sub | AluOp::Cmp => {
                flags_or_restore(arm, rd, |state| set_subtraction_flags(state, n, m, result));
            }
            AluOp::Rsb => {
                flags_or_restore(arm, rd, |state| set_subtraction_flags(state, m, n, result));
            }
            AluOp::Sbc => {
                flags_or_restore(arm, rd, |state| {
                    set_subtraction_carry_flags(state, n, m, result, !carry);
                });
            }
            AluOp::Rsc => {
                flags_or_restore(arm, rd, |state| {
                    set_subtraction_carry_flags(state, m, n, result, !carry);
                });
            }
            AluOp::Tst | AluOp::Teq => {
                flags_or_restore(arm, rd, |state| {
                    set_neutral_flags(state, result, shifter_carry)
                });
            }
            _ => {
                flags_or_restore(arm, rd, |state| {
                    set_neutral_flags(state, result, shifter_carry)
                });
            }
        }
    }

    if op.writes_register() && rd == ARM_PC {
        let cycles = match arm.state.execution_mode {
            ExecutionMode::Arm => arm.arm_write_pc(),
            ExecutionMode::Thumb => arm.thumb_write_pc(),
        };
        *current = current.wrapping_add(cycles);
    }
}

fn multiply(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    block: u8,
    current: &mut i32,
) {
    let kind = if block & 0x02 != 0 {
        MulKind::Mla
    } else {
        MulKind::Mul
    };
    let s = block & 1 != 0;
    let rd_hi = ((opcode >> 16) & 0xF) as usize;
    let rd_lo = ((opcode >> 12) & 0xF) as usize;
    let rs = ((opcode >> 8) & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;

    let guard = match kind {
        MulKind::Mla => rd_hi != ARM_PC && rd_lo != ARM_PC,
        _ => rd_hi != ARM_PC,
    };
    if guard {
        let wait = if kind == MulKind::Mla { 1 } else { 0 };
        let stall = mul_wait(arm.state.regs.gprs[rs], wait, true);
        let cycles = memory.borrow_mut().stall(stall);
        *current = current.wrapping_add(cycles);

        if kind == MulKind::Mla {
            let value = arm.state.regs.gprs[rm]
                .wrapping_mul(arm.state.regs.gprs[rs])
                .wrapping_add(arm.state.regs.gprs[rd_lo]);
            arm.state.regs.gprs[rd_hi] = value;
            if s {
                let carry = arm.state.shifter_carry_out;
                set_neutral_flags(&mut arm.state, value, carry);
            }
        } else {
            let value = arm.state.regs.gprs[rm].wrapping_mul(arm.state.regs.gprs[rs]);
            arm.state.regs.gprs[rd_hi] = value;
            if s {
                let carry = arm.state.shifter_carry_out;
                set_neutral_flags(&mut arm.state, value, carry);
            }
        }
    }

    *current = current.wrapping_add(arm_nonseq_delta(arm));
}

fn multiply_long(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    block: u8,
    current: &mut i32,
) {
    let signed = block & 0x04 != 0;
    let accumulate = block & 0x02 != 0;
    let s = block & 1 != 0;
    let kind = match (signed, accumulate) {
        (false, false) => MulKind::Umull,
        (false, true) => MulKind::Umlal,
        (true, false) => MulKind::Smull,
        (true, true) => MulKind::Smlal,
    };
    let rd_lo = ((opcode >> 12) & 0xF) as usize;
    let rd_hi = ((opcode >> 16) & 0xF) as usize;
    let rs = ((opcode >> 8) & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;

    if rd_lo != ARM_PC && rd_hi != ARM_PC {
        let wait = if accumulate { 2 } else { 1 };
        let stall = mul_wait(arm.state.regs.gprs[rs], wait, signed);
        let cycles = memory.borrow_mut().stall(stall);
        *current = current.wrapping_add(cycles);

        match kind {
            MulKind::Smull => {
                let d = (arm.state.regs.gprs[rm] as i64) * (arm.state.regs.gprs[rs] as i64);
                arm.state.regs.gprs[rd_lo] = d as i32;
                arm.state.regs.gprs[rd_hi] = (d >> 32) as i32;
                if s {
                    let lo = arm.state.regs.gprs[rd_lo];
                    let hi = arm.state.regs.gprs[rd_hi];
                    set_neutral_hi_flags(&mut arm.state, lo, hi);
                }
            }
            MulKind::Smlal => {
                let d = (arm.state.regs.gprs[rm] as i64) * (arm.state.regs.gprs[rs] as i64)
                    + (arm.state.regs.gprs[rd_lo] as u32 as i64);
                let hi = (arm.state.regs.gprs[rd_hi] as i64).wrapping_add(d >> 32) as i32;
                arm.state.regs.gprs[rd_lo] = d as i32;
                arm.state.regs.gprs[rd_hi] = hi;
                if s {
                    let lo = arm.state.regs.gprs[rd_lo];
                    set_neutral_hi_flags(&mut arm.state, lo, hi);
                }
            }
            MulKind::Umull => {
                let d = (arm.state.regs.gprs[rm] as u32 as u64)
                    * (arm.state.regs.gprs[rs] as u32 as u64);
                arm.state.regs.gprs[rd_lo] = d as i32;
                arm.state.regs.gprs[rd_hi] = (d >> 32) as i32;
                if s {
                    let lo = arm.state.regs.gprs[rd_lo];
                    let hi = arm.state.regs.gprs[rd_hi];
                    set_neutral_hi_flags(&mut arm.state, lo, hi);
                }
            }
            _ => {
                let d = (arm.state.regs.gprs[rm] as u32 as u64)
                    * (arm.state.regs.gprs[rs] as u32 as u64)
                    + (arm.state.regs.gprs[rd_lo] as u32 as u64);
                let hi = (arm.state.regs.gprs[rd_hi] as u32).wrapping_add((d >> 32) as u32) as i32;
                arm.state.regs.gprs[rd_lo] = d as i32;
                arm.state.regs.gprs[rd_hi] = hi;
                if s {
                    let lo = arm.state.regs.gprs[rd_lo];
                    set_neutral_hi_flags(&mut arm.state, lo, hi);
                }
            }
        }
    }

    *current = current.wrapping_add(arm_nonseq_delta(arm));
}

fn load_store(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, opcode: u32, current: &mut i32) {
    let register_offset = opcode & 0x0200_0000 != 0;
    if register_offset && opcode & 0x10 != 0 {
        illegal(arm, opcode);
        return;
    }

    let p = opcode & 0x0100_0000 != 0;
    let u = opcode & 0x0080_0000 != 0;
    let b = opcode & 0x0040_0000 != 0;
    let w = opcode & 0x0020_0000 != 0;
    let l = opcode & 0x0010_0000 != 0;
    let t = !p && w;

    let rd = ((opcode >> 12) & 0xF) as usize;
    let rn = ((opcode >> 16) & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;

    let mut d = arm.state.regs.gprs[rd];
    let raw = d;
    if rd == ARM_PC {
        d = d.wrapping_add(4);
    }

    let offset = if register_offset {
        shifted_register_offset(arm, opcode, rm)
    } else {
        opcode & 0xFFF
    };
    let base = arm.state.regs.gprs[rn] as u32;
    let index = if u {
        base.wrapping_add(offset)
    } else {
        base.wrapping_sub(offset)
    };
    let address = if p { index } else { base };
    let writeback_value = if p { address } else { index };
    let writes_back = !p || w;

    if l {
        if writes_back {
            writeback(arm, rn, writeback_value, current);
        }
        let value = if t {
            let saved = arm.state.privilege_mode;
            arm.set_privilege_mode(PrivilegeMode::USER);
            let value = if b {
                load8(memory, address, current)
            } else {
                load32(memory, address, current)
            };
            arm.set_privilege_mode(saved);
            value
        } else if b {
            load8(memory, address, current)
        } else {
            load32(memory, address, current)
        };
        arm.state.regs.gprs[rd] = value as i32;
        arm_load_post(arm, rd, current);
    } else {
        if t {
            let saved = arm.state.privilege_mode;
            arm.set_privilege_mode(PrivilegeMode::USER);
            if b {
                store8(memory, address, raw as i8, current);
            } else {
                store32(memory, address, raw, current);
            }
            arm.set_privilege_mode(saved);
        } else if b {
            store8(memory, address, d as i8, current);
        } else {
            store32(memory, address, d, current);
        }
        if writes_back {
            writeback(arm, rn, writeback_value, current);
        }
        arm_store_post(arm, current);
    }
}

fn shifted_register_offset(arm: &Arm, opcode: u32, rm: usize) -> u32 {
    let shift = (opcode & 0xF80) >> 7;
    let value = arm.state.regs.gprs[rm];
    match (opcode >> 5) & 3 {
        0 => value.wrapping_shl(shift) as u32,
        1 => {
            if shift != 0 {
                (value as u32) >> shift
            } else {
                0
            }
        }
        2 => {
            if shift != 0 {
                (value >> shift) as u32
            } else {
                (value >> 31) as u32
            }
        }
        _ => {
            if shift != 0 {
                ror(value as u32, shift)
            } else {
                ((arm.state.regs.cpsr.c() as u32) << 31) | ((value as u32) >> 1)
            }
        }
    }
}

fn extra(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>, opcode: u32, current: &mut i32) {
    let rd = ((opcode >> 12) & 0xF) as usize;
    let rn = ((opcode >> 16) & 0xF) as usize;
    let rm = (opcode & 0xF) as usize;

    let p = opcode & 0x0100_0000 != 0;
    let u = opcode & 0x0080_0000 != 0;
    let immediate = opcode & 0x0040_0000 != 0;
    let w = opcode & 0x0020_0000 != 0;
    let l = opcode & 0x0010_0000 != 0;
    let kind = match (opcode >> 5) & 3 {
        1 => ExtraKind::Half,
        2 => ExtraKind::SignedByte,
        _ => ExtraKind::SignedHalf,
    };

    if !l && kind != ExtraKind::Half {
        illegal(arm, opcode);
        return;
    }

    let mut d = arm.state.regs.gprs[rd];
    if rd == ARM_PC {
        d = d.wrapping_add(4);
    }

    let offset = if immediate {
        ((opcode & 0xF00) >> 4) | (opcode & 0xF)
    } else {
        arm.state.regs.gprs[rm] as u32
    };
    let base = arm.state.regs.gprs[rn] as u32;
    let index = if u {
        base.wrapping_add(offset)
    } else {
        base.wrapping_sub(offset)
    };
    let address = if p { index } else { base };
    let writeback_value = if p { address } else { index };

    if l {
        if !p || w {
            writeback(arm, rn, writeback_value, current);
        }
        let value = match kind {
            ExtraKind::Half => load16(memory, address, current) as i32,
            ExtraKind::SignedByte => crate::sxt8(load8(memory, address, current)),
            ExtraKind::SignedHalf => {
                let value = load16(memory, address, current);
                if address & 1 != 0 {
                    crate::sxt8(value)
                } else {
                    crate::sxt16(value)
                }
            }
        };
        arm.state.regs.gprs[rd] = value;
        arm_load_post(arm, rd, current);
    } else {
        store16(memory, address, d as i16, current);
        if !p || w {
            writeback(arm, rn, writeback_value, current);
        }
        arm_store_post(arm, current);
    }
}

fn swap(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    byte: bool,
    current: &mut i32,
) {
    let rm = (opcode & 0xF) as usize;
    let rd = ((opcode >> 12) & 0xF) as usize;
    let rn = ((opcode >> 16) & 0xF) as usize;
    let address = arm.state.regs.gprs[rn] as u32;
    if byte {
        let value = load8(memory, address, current);
        store8(memory, address, arm.state.regs.gprs[rm] as i8, current);
        arm.state.regs.gprs[rd] = value as i32;
    } else {
        let value = load32(memory, address, current);
        store32(memory, address, arm.state.regs.gprs[rm], current);
        arm.state.regs.gprs[rd] = value as i32;
    }
}

fn block_transfer(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    current: &mut i32,
) {
    let p = opcode & 0x0100_0000 != 0;
    let u = opcode & 0x0080_0000 != 0;
    let s = opcode & 0x0040_0000 != 0;
    let w = opcode & 0x0020_0000 != 0;
    let l = opcode & 0x0010_0000 != 0;
    let rn = ((opcode >> 16) & 0xF) as usize;
    let mask = (opcode & 0xFFFF) as i32;
    let address = arm.state.regs.gprs[rn] as u32;
    let direction = match (p, u) {
        (false, false) => LsmDirection::Da,
        (false, true) => LsmDirection::Ia,
        (true, false) => LsmDirection::Db,
        (true, true) => LsmDirection::Ib,
    };

    if l {
        let saved = if s && mask & 0x8000 == 0 && mask != 0 {
            let old = arm.state.privilege_mode;
            arm.set_privilege_mode(PrivilegeMode::SYSTEM);
            Some(old)
        } else {
            None
        };

        let new_address = load_multiple(memory, address, mask, direction, current);
        if w && ((1i32 << rn) & mask) == 0 {
            arm.state.regs.gprs[rn] = new_address as i32;
        }

        if s {
            if mask & 0x8000 == 0 && mask != 0 {
                if let Some(old) = saved {
                    arm.set_privilege_mode(old);
                }
            } else if mode_has_spsr(arm.state.regs.cpsr.privilege_mode()) {
                arm.state.regs.cpsr = arm.state.regs.spsr;
                arm.read_cpsr();
            }
        }

        *current = current.wrapping_add(arm_nonseq_delta(arm));
        if mask & 0x8000 != 0 || mask == 0 {
            let cycles = match arm.state.execution_mode {
                ExecutionMode::Arm => arm.arm_write_pc(),
                ExecutionMode::Thumb => arm.thumb_write_pc(),
            };
            *current = current.wrapping_add(cycles);
        }
    } else {
        let saved = if s {
            let old = arm.state.privilege_mode;
            arm.set_privilege_mode(PrivilegeMode::SYSTEM);
            Some(old)
        } else {
            None
        };

        let new_address = store_multiple(memory, address, mask, direction, current);
        if w {
            arm.state.regs.gprs[rn] = new_address as i32;
        }
        if let Some(old) = saved {
            arm.set_privilege_mode(old);
        }
        arm_store_post(arm, current);
    }
}

fn branch(arm: &mut Arm, opcode: u32, current: &mut i32) {
    if opcode & 0x0100_0000 == 0 {
        let offset = ((opcode.wrapping_shl(8)) as i32) >> 6;
        arm.state.regs.gprs[ARM_PC] = arm.state.regs.gprs[ARM_PC].wrapping_add(offset);
    } else {
        let immediate = (opcode & 0x00FF_FFFF).wrapping_shl(8);
        arm.state.regs.gprs[arm_core::ARM_LR] = arm.state.regs.gprs[ARM_PC].wrapping_sub(4);
        arm.state.regs.gprs[ARM_PC] =
            arm.state.regs.gprs[ARM_PC].wrapping_add((immediate as i32) >> 6);
    }
    let cycles = arm.arm_write_pc();
    *current = current.wrapping_add(cycles);
}

fn branch_exchange(arm: &mut Arm, opcode: u32, current: &mut i32) {
    let rm = (opcode & 0xF) as usize;
    let target = arm.state.regs.gprs[rm];
    arm.set_mode(ExecutionMode::from_thumb(target & 1 != 0));
    arm.state.regs.gprs[ARM_PC] = target & !1;
    let cycles = match arm.state.execution_mode {
        ExecutionMode::Thumb => arm.thumb_write_pc(),
        ExecutionMode::Arm => arm.arm_write_pc(),
    };
    *current = current.wrapping_add(cycles);
}

fn mrs(arm: &mut Arm, opcode: u32, spsr: bool) {
    let rd = ((opcode >> 12) & 0xF) as usize;
    let packed = if spsr {
        arm.state.regs.spsr.packed()
    } else {
        arm.state.regs.cpsr.packed()
    };
    arm.state.regs.gprs[rd] = packed as i32;
}

fn msr(
    arm: &mut Arm,
    memory: &Rc<RefCell<dyn ArmMemory>>,
    opcode: u32,
    spsr: bool,
    immediate: bool,
) {
    let c = opcode & 0x0001_0000 != 0;
    let f = opcode & 0x0008_0000 != 0;
    let operand = if immediate {
        let rotate = (opcode & 0x0000_0F00) >> 7;
        ror(opcode & 0xFF, rotate)
    } else {
        arm.state.regs.gprs[(opcode & 0xF) as usize] as u32
    };
    let mask = (if c { 0x0000_00FF } else { 0 }) | (if f { 0xFF00_0000 } else { 0 });

    if spsr {
        let mask = mask & (0xF000_0000 | 0xCF | 0x20);
        let packed = arm.state.regs.spsr.packed();
        arm.state.regs.spsr = Psr::from_packed((packed & !mask) | (operand & mask) | 0x10);
        return;
    }

    let mut packed = arm.state.regs.cpsr.packed();
    if mask & 0xF000_0000 != 0 {
        packed = (packed & !0xF000_0000) | (operand & 0xF000_0000);
    }
    if mask & 0x20 != 0 {
        packed = (packed & !0x20) | (operand & 0x20);
    }
    arm.state.regs.cpsr = Psr::from_packed(packed);

    if arm.state.privilege_mode != PrivilegeMode::USER && mask & 0xCF != 0 {
        let mode = PrivilegeMode(((operand & 0xF) | 0x10) as i32);
        arm.set_privilege_mode(mode);
        let packed = arm.state.regs.cpsr.packed();
        arm.state.regs.cpsr = Psr::from_packed((packed & !0xCF) | (operand & 0xCF));
    }
    arm.read_cpsr();
    reload_prefetch(arm, memory);
}

fn reload_prefetch(arm: &mut Arm, memory: &Rc<RefCell<dyn ArmMemory>>) {
    if arm.state.execution_mode == ExecutionMode::Thumb {
        arm.state.prefetch[0] = 0x46C0; // nop
        arm.state.prefetch[1] &= 0xFFFF;
        arm.state.regs.gprs[ARM_PC] = arm.state.regs.gprs[ARM_PC].wrapping_add(2);
    } else {
        let mask = memory.borrow().active_mask();
        let pc = arm.state.regs.gprs[ARM_PC] as u32;
        let first = pc.wrapping_sub(4) & mask;
        let second = pc & mask;
        let (first_word, second_word) = {
            let mut memory = memory.borrow_mut();
            (memory.load_active32(first), memory.load_active32(second))
        };
        arm.state.prefetch = [first_word, second_word];
    }
}

fn coprocessor(arm: &mut Arm, cp: &mut CpTable, opcode: u32) {
    if opcode & 0x0F00_0000 == 0x0F00_0000 {
        arm.irq.swi32(&mut arm.state, (opcode & 0xFF_FFFF) as i32);
        return;
    }
    if opcode & 0x0E00_0000 != 0x0E00_0000 {
        arm.irq.hit_stub(&mut arm.state, opcode);
        return;
    }

    let op1 = (opcode >> 21) & 7;
    let op2 = (opcode >> 5) & 7;
    let rd = (opcode >> 12) & 0xF;
    let index = ((opcode >> 8) & 0xF) as usize;
    let crn = (opcode >> 16) & 0xF;
    let crm = opcode & 0xF;

    if opcode & 0x10 == 0 {
        if let Some(coprocessor) = cp[index].as_mut() {
            coprocessor.cdp(&mut arm.state, crn, crm, rd, op1, op2);
        } else {
            illegal(arm, opcode);
        }
    } else if opcode & 0x0010_0000 == 0 {
        if let Some(coprocessor) = cp[index].as_mut() {
            let value = arm.state.regs.gprs[rd as usize];
            coprocessor.mcr(&mut arm.state, crn, crm, op1, op2, value);
        } else {
            illegal(arm, opcode);
        }
    } else if let Some(coprocessor) = cp[index].as_mut() {
        let value = coprocessor.mrc(&mut arm.state, crn, crm, op1, op2);
        arm.state.regs.gprs[rd as usize] = value;
    } else {
        illegal(arm, opcode);
    }
}

fn illegal(arm: &mut Arm, opcode: u32) {
    arm.irq.hit_illegal(&mut arm.state, opcode);
}
