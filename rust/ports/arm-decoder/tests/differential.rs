//! Differential tests for the ARM/Thumb decoder against `decoder-arm.c`, `decoder-thumb.c`
//! and `decoder.c`.
//!
//! Every test decodes with the C original and the safe Rust port and compares the mnemonic,
//! the operand format, all four operands (including the aliased union bytes), the memory
//! access, the branch/condition/exec-mode fields and every cycle count.

use std::mem::size_of;

use arm_decoder::{
    ARM_LR, ARM_PC, ExecutionMode, InstructionInfo, Mnemonic, Operand, combine_thumb, decode_arm,
    decode_thumb, resolve_memory_access,
};

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
struct OracleInstruction {
    opcode: u32,
    op1_reg: u32,
    op1_shifter_op: u32,
    op1_shifter: u32,
    op1_immediate: i32,
    op2_reg: u32,
    op2_shifter_op: u32,
    op2_shifter: u32,
    op2_immediate: i32,
    op3_reg: u32,
    op3_shifter_op: u32,
    op3_shifter: u32,
    op3_immediate: i32,
    op4_reg: u32,
    op4_shifter_op: u32,
    op4_shifter: u32,
    op4_immediate: i32,
    memory_base_reg: u32,
    memory_width: u32,
    memory_format: u32,
    offset_reg: u32,
    offset_shifter_op: u32,
    offset_shifter: u32,
    offset_immediate: i32,
    operand_format: i32,
    exec_mode: u32,
    traps: u32,
    affects_cpsr: u32,
    branch_type: u32,
    condition: u32,
    mnemonic: u32,
    i_cycles: u32,
    c_cycles: u32,
    s_instruction_cycles: u32,
    n_instruction_cycles: u32,
    s_data_cycles: u32,
    n_data_cycles: u32,
}

unsafe extern "C" {
    fn oracle_instruction_size() -> u32;
    fn oracle_decode_arm(opcode: u32, out: *mut OracleInstruction);
    fn oracle_decode_thumb(opcode: u16, out: *mut OracleInstruction);
    fn oracle_combine_thumb(first: u16, second: u16, out: *mut OracleInstruction) -> i32;
    fn oracle_resolve_arm(opcode: u32, gprs: *const i32, cpsr: u32, pc: u32) -> u32;
    fn oracle_resolve_thumb(opcode: u16, gprs: *const i32, cpsr: u32, pc: u32) -> u32;
}

fn oracle_arm(opcode: u32) -> OracleInstruction {
    let mut out = OracleInstruction::default();
    // SAFETY: `out` is a valid, uniquely borrowed `OracleInstruction`.
    unsafe { oracle_decode_arm(opcode, &mut out) };
    out
}

fn oracle_thumb(opcode: u16) -> OracleInstruction {
    let mut out = OracleInstruction::default();
    // SAFETY: `out` is a valid, uniquely borrowed `OracleInstruction`.
    unsafe { oracle_decode_thumb(opcode, &mut out) };
    out
}

fn assert_operand(
    opcode: u32,
    tag: &str,
    operand: &Operand,
    reg: u32,
    shifter_op: u32,
    shifter: u32,
    immediate: i32,
) {
    assert_eq!(
        u32::from(operand.reg()),
        reg,
        "opcode {opcode:08X} {tag} reg"
    );
    assert_eq!(
        u32::from(operand.shifter_op_byte()),
        shifter_op,
        "opcode {opcode:08X} {tag} shifterOp"
    );
    assert_eq!(
        u32::from(operand.shifter_byte()),
        shifter,
        "opcode {opcode:08X} {tag} shifter"
    );
    assert_eq!(
        operand.immediate(),
        immediate,
        "opcode {opcode:08X} {tag} immediate"
    );
}

fn assert_info(opcode: u32, info: &InstructionInfo, c: &OracleInstruction) {
    assert_eq!(info.opcode, c.opcode, "opcode {opcode:08X} opcode");
    assert_operand(
        opcode,
        "op1",
        &info.op1,
        c.op1_reg,
        c.op1_shifter_op,
        c.op1_shifter,
        c.op1_immediate,
    );
    assert_operand(
        opcode,
        "op2",
        &info.op2,
        c.op2_reg,
        c.op2_shifter_op,
        c.op2_shifter,
        c.op2_immediate,
    );
    assert_operand(
        opcode,
        "op3",
        &info.op3,
        c.op3_reg,
        c.op3_shifter_op,
        c.op3_shifter,
        c.op3_immediate,
    );
    assert_operand(
        opcode,
        "op4",
        &info.op4,
        c.op4_reg,
        c.op4_shifter_op,
        c.op4_shifter,
        c.op4_immediate,
    );
    assert_operand(
        opcode,
        "offset",
        &info.memory.offset,
        c.offset_reg,
        c.offset_shifter_op,
        c.offset_shifter,
        c.offset_immediate,
    );
    assert_eq!(
        u32::from(info.memory.base_reg),
        c.memory_base_reg,
        "opcode {opcode:08X} baseReg"
    );
    assert_eq!(
        u32::from(info.memory.width),
        c.memory_width,
        "opcode {opcode:08X} width"
    );
    assert_eq!(
        u32::from(info.memory.format),
        c.memory_format,
        "opcode {opcode:08X} memory.format"
    );
    assert_eq!(
        info.operand_format, c.operand_format,
        "opcode {opcode:08X} operandFormat"
    );
    assert_eq!(
        info.exec_mode as u32, c.exec_mode,
        "opcode {opcode:08X} execMode"
    );
    assert_eq!(u32::from(info.traps), c.traps, "opcode {opcode:08X} traps");
    assert_eq!(
        u32::from(info.affects_cpsr),
        c.affects_cpsr,
        "opcode {opcode:08X} affectsCPSR"
    );
    assert_eq!(
        u32::from(info.branch_type),
        c.branch_type,
        "opcode {opcode:08X} branchType"
    );
    assert_eq!(
        u32::from(info.condition),
        c.condition,
        "opcode {opcode:08X} condition"
    );
    assert_eq!(
        info.mnemonic as u32, c.mnemonic,
        "opcode {opcode:08X} mnemonic"
    );
    assert_eq!(
        u32::from(info.i_cycles),
        c.i_cycles,
        "opcode {opcode:08X} iCycles"
    );
    assert_eq!(
        u32::from(info.c_cycles),
        c.c_cycles,
        "opcode {opcode:08X} cCycles"
    );
    assert_eq!(
        u32::from(info.s_instruction_cycles),
        c.s_instruction_cycles,
        "opcode {opcode:08X} sInstructionCycles"
    );
    assert_eq!(
        u32::from(info.n_instruction_cycles),
        c.n_instruction_cycles,
        "opcode {opcode:08X} nInstructionCycles"
    );
    assert_eq!(
        u32::from(info.s_data_cycles),
        c.s_data_cycles,
        "opcode {opcode:08X} sDataCycles"
    );
    assert_eq!(
        u32::from(info.n_data_cycles),
        c.n_data_cycles,
        "opcode {opcode:08X} nDataCycles"
    );
}

fn assert_arm(opcode: u32) {
    let info = decode_arm(opcode);
    let c = oracle_arm(opcode);
    assert_eq!(info.exec_mode, ExecutionMode::Arm);
    assert_info(opcode, &info, &c);
}

fn assert_thumb(opcode: u16) {
    let info = decode_thumb(opcode);
    let c = oracle_thumb(opcode);
    assert_eq!(info.exec_mode, ExecutionMode::Thumb);
    assert_info(u32::from(opcode), &info, &c);
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

#[test]
fn instruction_size_matches_oracle() {
    // The oracle copies `struct OracleInstruction` field by field, so a layout mismatch would be
    // a hard failure above; this guards the declaration itself.
    assert_eq!(
        size_of::<OracleInstruction>(),
        // SAFETY: no arguments, no state.
        unsafe { oracle_instruction_size() } as usize
    );
}

#[test]
fn arm_table_entry_sweep() {
    // Every one of the 4096 dispatch entries (bits 27:20 and 7:4), with the remaining opcode
    // bits filled by several patterns so every decoder body sees varied operands.
    const PATTERNS: [u32; 5] = [
        0x0000_0000,
        0xFFFF_FFFF,
        0x5A5A_5A5A,
        0xA5A5_A5A5,
        0x0F0F_F0F0,
    ];
    const INDEX_MASK: u32 = 0x0FF0_00F0;
    for high in 0..0x100u32 {
        for low in 0..0x10u32 {
            let fixed = (high << 20) | (low << 4);
            for pattern in PATTERNS {
                assert_arm(fixed | (pattern & !INDEX_MASK));
            }
        }
    }
}

#[test]
fn arm_opcode_class_boundaries() {
    // Masks for each encoding class: condition, data-processing immediate/register select,
    // multiply/long-multiply slots, load/store P/U/B/W/L and offset form, extra load/store
    // (bit 4 and bits 7:6), block transfer addressing mode and register list, and the
    // branch/coprocessor/SWI blocks.
    const MASKS: [u32; 6] = [
        0x0FF0_00F0,
        0x0FE0_02F0,
        0x0C00_0FF0,
        0x0E00_00F0,
        0x0E00_0F00,
        0x0F00_0F00,
    ];
    for mask in MASKS {
        let mut subset = mask;
        loop {
            assert_arm(subset);
            assert_arm(subset | !mask);
            if subset == 0 {
                break;
            }
            subset = (subset - 1) & mask;
        }
    }
}

#[test]
fn arm_condition_codes() {
    for condition in 0..16u32 {
        for class in [0x0E00_0000u32, 0x0A00_0000, 0x0C00_0000, 0x0F00_0000] {
            assert_arm((condition << 28) | class | 0x0000_0F0F);
        }
    }
}

#[test]
fn arm_random_words() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    for _ in 0..2_000_000 {
        assert_arm(rng.next());
    }
}

#[test]
fn thumb_all_words() {
    for opcode in 0..=u16::MAX {
        assert_thumb(opcode);
    }
}

#[test]
fn thumb_random_words() {
    let mut rng = Rng::new(0x0FED_CBA9_8765_4321);
    for _ in 0..2_000_000 {
        assert_thumb(rng.next() as u16);
    }
}

#[test]
fn thumb_combine_matches_oracle() {
    // `BL` first halves carry `lr, pc`; second halves carry `pc, lr`.
    let mut firsts = Vec::new();
    let mut seconds = Vec::new();
    for opcode in 0..=u16::MAX {
        let info = decode_thumb(opcode);
        if info.mnemonic != Mnemonic::Bl {
            continue;
        }
        if info.op1.reg() == ARM_LR && info.op2.reg() == ARM_PC {
            firsts.push(opcode);
        } else if info.op1.reg() == ARM_PC && info.op2.reg() == ARM_LR {
            seconds.push(opcode);
        }
    }
    assert!(!firsts.is_empty() && !seconds.is_empty());

    for &first in firsts.iter().step_by(64) {
        for &second in &seconds {
            let combined = combine_thumb(&decode_thumb(first), &decode_thumb(second));
            let mut c = OracleInstruction::default();
            // SAFETY: `c` is a valid, uniquely borrowed `OracleInstruction`.
            let ok = unsafe { oracle_combine_thumb(first, second, &mut c) } != 0;
            match combined {
                Some(info) => {
                    assert!(ok, "combine {first:04X} {second:04X} rejected by C");
                    assert_info(u32::from(first), &info, &c);
                }
                None => assert!(!ok, "combine {first:04X} {second:04X} accepted by C"),
            }
        }
    }

    // Pairs that must be rejected: valid BL halves in the wrong order and arbitrary words.
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_F00D);
    for _ in 0..100_000 {
        let first = rng.next() as u16;
        let second = rng.next() as u16;
        let combined = combine_thumb(&decode_thumb(first), &decode_thumb(second));
        let mut c = OracleInstruction::default();
        // SAFETY: `c` is a valid, uniquely borrowed `OracleInstruction`.
        let ok = unsafe { oracle_combine_thumb(first, second, &mut c) } != 0;
        assert_eq!(combined.is_some(), ok, "combine {first:04X} {second:04X}");
    }
}

#[test]
fn resolve_memory_access_matches_oracle() {
    let mut rng = Rng::new(0x9876_5432_10FE_DCBA);
    for _ in 0..200_000 {
        let mut gprs = [0i32; 16];
        for gpr in &mut gprs {
            *gpr = rng.next() as i32;
        }
        let cpsr = rng.next();
        let carry = cpsr & (1 << 29) != 0;
        let pc = rng.next();
        if rng.next() & 1 == 0 {
            let opcode = rng.next();
            let info = decode_arm(opcode);
            let rust = resolve_memory_access(&info, &gprs, carry, pc);
            // SAFETY: `gprs` has the 16 elements the oracle copies.
            let c = unsafe { oracle_resolve_arm(opcode, gprs.as_ptr(), cpsr, pc) };
            assert_eq!(
                rust, c,
                "resolve ARM {opcode:08X} pc {pc:08X} cpsr {cpsr:08X}"
            );
        } else {
            let opcode = rng.next() as u16;
            let info = decode_thumb(opcode);
            let rust = resolve_memory_access(&info, &gprs, carry, pc);
            // SAFETY: `gprs` has the 16 elements the oracle copies.
            let c = unsafe { oracle_resolve_thumb(opcode, gprs.as_ptr(), cpsr, pc) };
            assert_eq!(
                rust, c,
                "resolve Thumb {opcode:04X} pc {pc:08X} cpsr {cpsr:08X}"
            );
        }
    }
}
