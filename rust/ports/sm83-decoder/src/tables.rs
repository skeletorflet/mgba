//! Opcode tables transcribed from `emitter-sm83.h` and the decoder bodies in `decoder.c`.
//!
//! Each [`Spec`] holds the complete field assignment a C decoder body performs. The C
//! decoders all start from `info->mnemonic = SM83_MN_RST` and then overwrite fields; storing
//! the final values is equivalent because a decoder only ever runs on a zeroed operand pair.

use crate::{Condition, Mnemonic, Operand, OperandFlags, Register};

/// The fields written by one `_SM83Decode*` function.
#[derive(Clone, Copy)]
pub(crate) struct Spec {
    pub(crate) mnemonic: Mnemonic,
    pub(crate) condition: Condition,
    pub(crate) op1: Operand,
    pub(crate) op2: Operand,
    /// Operand bytes the instruction needs after its opcode (`return 1`, `return 2`).
    pub(crate) extra: u8,
}

impl Spec {
    pub(crate) const DEFAULT: Self = Self {
        mnemonic: Mnemonic::Rst,
        condition: Condition::None,
        op1: Operand::ZERO,
        op2: Operand::ZERO,
        extra: 0,
    };

    const fn new(mnemonic: Mnemonic) -> Self {
        Self {
            mnemonic,
            ..Self::DEFAULT
        }
    }

    const fn condition(mut self, condition: Condition) -> Self {
        self.condition = condition;
        self
    }

    const fn op1(mut self, op1: Operand) -> Self {
        self.op1 = op1;
        self
    }

    const fn op2(mut self, op2: Operand) -> Self {
        self.op2 = op2;
        self
    }

    const fn extra(mut self, extra: u8) -> Self {
        self.extra = extra;
        self
    }
}

const MEMORY_INCREMENT: u8 = OperandFlags::MEMORY.0 | OperandFlags::INCREMENT.0;
const MEMORY_DECREMENT: u8 = OperandFlags::MEMORY.0 | OperandFlags::DECREMENT.0;

const fn reg(reg: Register) -> Operand {
    Operand {
        reg: Some(reg),
        flags: OperandFlags(0),
        immediate: 0,
    }
}

const fn reg_flags(reg: Register, flags: u8) -> Operand {
    Operand {
        reg: Some(reg),
        flags: OperandFlags(flags),
        immediate: 0,
    }
}

const fn reg_mem_imm(reg: Register, immediate: u16) -> Operand {
    Operand {
        reg: Some(reg),
        flags: OperandFlags::MEMORY,
        immediate,
    }
}

const fn mem(reg: Register) -> Operand {
    reg_flags(reg, OperandFlags::MEMORY.0)
}

const fn mem_imm(immediate: u16) -> Operand {
    Operand {
        reg: None,
        flags: OperandFlags::MEMORY,
        immediate,
    }
}

const fn imm(immediate: u16) -> Operand {
    Operand {
        reg: None,
        flags: OperandFlags(0),
        immediate,
    }
}

const fn rel() -> Operand {
    Operand {
        reg: None,
        flags: OperandFlags::RELATIVE,
        immediate: 0,
    }
}

const fn implicit_a() -> Operand {
    reg_flags(Register::A, OperandFlags::IMPLICIT.0)
}

const fn inc_mem(reg: Register) -> Operand {
    reg_flags(reg, MEMORY_INCREMENT)
}

const fn dec_mem(reg: Register) -> Operand {
    reg_flags(reg, MEMORY_DECREMENT)
}

#[rustfmt::skip]
const fn build_base() -> [Spec; 0x100] {
    let mut t = [Spec::DEFAULT; 0x100];

    t[0x00] = Spec::new(Mnemonic::Nop);
    t[0x01] = Spec::new(Mnemonic::Ld).op1(reg(Register::Bc)).extra(2);
    t[0x02] = Spec::new(Mnemonic::Ld).op1(mem(Register::Bc)).op2(reg(Register::A));
    t[0x03] = Spec::new(Mnemonic::Inc).op1(reg(Register::Bc));
    t[0x04] = Spec::new(Mnemonic::Inc).op1(reg(Register::B));
    t[0x05] = Spec::new(Mnemonic::Dec).op1(reg(Register::B));
    t[0x06] = Spec::new(Mnemonic::Ld).op1(reg(Register::B)).extra(1);
    t[0x07] = Spec::new(Mnemonic::Rlc).op1(implicit_a());
    t[0x08] = Spec::new(Mnemonic::Ld).op1(mem_imm(0)).op2(reg(Register::Sp)).extra(2);
    t[0x09] = Spec::new(Mnemonic::Add).op1(reg(Register::Hl)).op2(reg(Register::Bc));
    t[0x0A] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).op2(mem(Register::Bc));
    t[0x0B] = Spec::new(Mnemonic::Dec).op1(reg(Register::Bc));
    t[0x0C] = Spec::new(Mnemonic::Inc).op1(reg(Register::C));
    t[0x0D] = Spec::new(Mnemonic::Dec).op1(reg(Register::C));
    t[0x0E] = Spec::new(Mnemonic::Ld).op1(reg(Register::C)).extra(1);
    t[0x0F] = Spec::new(Mnemonic::Rrc).op1(implicit_a());

    t[0x10] = Spec::new(Mnemonic::Stop);
    t[0x11] = Spec::new(Mnemonic::Ld).op1(reg(Register::De)).extra(2);
    t[0x12] = Spec::new(Mnemonic::Ld).op1(mem(Register::De)).op2(reg(Register::A));
    t[0x13] = Spec::new(Mnemonic::Inc).op1(reg(Register::De));
    t[0x14] = Spec::new(Mnemonic::Inc).op1(reg(Register::D));
    t[0x15] = Spec::new(Mnemonic::Dec).op1(reg(Register::D));
    t[0x16] = Spec::new(Mnemonic::Ld).op1(reg(Register::D)).extra(1);
    t[0x17] = Spec::new(Mnemonic::Rl).op1(implicit_a());
    t[0x18] = Spec::new(Mnemonic::Jr).op1(rel()).extra(1);
    t[0x19] = Spec::new(Mnemonic::Add).op1(reg(Register::Hl)).op2(reg(Register::De));
    t[0x1A] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).op2(mem(Register::De));
    t[0x1B] = Spec::new(Mnemonic::Dec).op1(reg(Register::De));
    t[0x1C] = Spec::new(Mnemonic::Inc).op1(reg(Register::E));
    t[0x1D] = Spec::new(Mnemonic::Dec).op1(reg(Register::E));
    t[0x1E] = Spec::new(Mnemonic::Ld).op1(reg(Register::E)).extra(1);
    t[0x1F] = Spec::new(Mnemonic::Rr).op1(implicit_a());

    t[0x20] = Spec::new(Mnemonic::Jr).condition(Condition::Nz).op1(rel()).extra(1);
    t[0x21] = Spec::new(Mnemonic::Ld).op1(reg(Register::Hl)).extra(2);
    t[0x22] = Spec::new(Mnemonic::Ld).op1(inc_mem(Register::Hl)).op2(reg(Register::A));
    t[0x23] = Spec::new(Mnemonic::Inc).op1(reg(Register::Hl));
    t[0x24] = Spec::new(Mnemonic::Inc).op1(reg(Register::H));
    t[0x25] = Spec::new(Mnemonic::Dec).op1(reg(Register::H));
    t[0x26] = Spec::new(Mnemonic::Ld).op1(reg(Register::H)).extra(1);
    t[0x27] = Spec::new(Mnemonic::Daa);
    t[0x28] = Spec::new(Mnemonic::Jr).condition(Condition::Z).op1(rel()).extra(1);
    t[0x29] = Spec::new(Mnemonic::Add).op1(reg(Register::Hl)).op2(reg(Register::Hl));
    t[0x2A] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).op2(inc_mem(Register::Hl));
    t[0x2B] = Spec::new(Mnemonic::Dec).op1(reg(Register::Hl));
    t[0x2C] = Spec::new(Mnemonic::Inc).op1(reg(Register::L));
    t[0x2D] = Spec::new(Mnemonic::Dec).op1(reg(Register::L));
    t[0x2E] = Spec::new(Mnemonic::Ld).op1(reg(Register::L)).extra(1);
    t[0x2F] = Spec::new(Mnemonic::Cpl);

    t[0x30] = Spec::new(Mnemonic::Jr).condition(Condition::Nc).op1(rel()).extra(1);
    t[0x31] = Spec::new(Mnemonic::Ld).op1(reg(Register::Sp)).extra(2);
    t[0x32] = Spec::new(Mnemonic::Ld).op1(dec_mem(Register::Hl)).op2(reg(Register::A));
    t[0x33] = Spec::new(Mnemonic::Inc).op1(reg(Register::Sp));
    t[0x34] = Spec::new(Mnemonic::Inc).op1(mem(Register::Hl));
    t[0x35] = Spec::new(Mnemonic::Dec).op1(mem(Register::Hl));
    t[0x36] = Spec::new(Mnemonic::Ld).op1(mem(Register::Hl)).extra(1);
    t[0x37] = Spec::new(Mnemonic::Scf);
    t[0x38] = Spec::new(Mnemonic::Jr).condition(Condition::C).op1(rel()).extra(1);
    t[0x39] = Spec::new(Mnemonic::Add).op1(reg(Register::Hl)).op2(reg(Register::Sp));
    t[0x3A] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).op2(dec_mem(Register::Hl));
    t[0x3B] = Spec::new(Mnemonic::Dec).op1(reg(Register::Sp));
    t[0x3C] = Spec::new(Mnemonic::Inc).op1(reg(Register::A));
    t[0x3D] = Spec::new(Mnemonic::Dec).op1(reg(Register::A));
    t[0x3E] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).extra(1);
    t[0x3F] = Spec::new(Mnemonic::Ccf);

    // LD r, r' (0x40-0x7F), with HALT in place of LD (HL), (HL).
    let mut op = 0x40usize;
    while op < 0x80 {
        if op == 0x76 {
            t[op] = Spec::new(Mnemonic::Halt);
        } else {
            let dst_is_hl = (op >> 3) & 7 == 6;
            let src_is_hl = op & 7 == 6;
            let dst = REG_ORDER[(op >> 3) & 7];
            let src = REG_ORDER[op & 7];
            let op1 = if dst_is_hl { mem(Register::Hl) } else { reg(dst) };
            let op2 = if src_is_hl { mem(Register::Hl) } else { reg(src) };
            t[op] = Spec::new(Mnemonic::Ld).op1(op1).op2(op2);
        }
        op += 1;
    }

    // ALU A, r (0x80-0xBF).
    op = 0x80;
    while op < 0xC0 {
        let mnemonic = ALU_MNEMONICS[(op - 0x80) >> 3];
        let op1 = if op & 7 == 6 {
            mem(Register::Hl)
        } else {
            reg(REG_ORDER[op & 7])
        };
        t[op] = Spec::new(mnemonic).op1(op1);
        op += 1;
    }

    t[0xC0] = Spec::new(Mnemonic::Ret).condition(Condition::Nz);
    t[0xC1] = Spec::new(Mnemonic::Pop).op1(reg(Register::Bc));
    t[0xC2] = Spec::new(Mnemonic::Jp).condition(Condition::Nz).extra(2);
    t[0xC3] = Spec::new(Mnemonic::Jp).extra(2);
    t[0xC4] = Spec::new(Mnemonic::Call).condition(Condition::Nz).extra(2);
    t[0xC5] = Spec::new(Mnemonic::Push).op1(reg(Register::Bc));
    t[0xC6] = Spec::new(Mnemonic::Add).op1(implicit_a()).extra(1);
    t[0xC7] = Spec::new(Mnemonic::Rst).op1(imm(0x00));
    t[0xC8] = Spec::new(Mnemonic::Ret).condition(Condition::Z);
    t[0xC9] = Spec::new(Mnemonic::Ret);
    t[0xCA] = Spec::new(Mnemonic::Jp).condition(Condition::Z).extra(2);
    t[0xCB] = Spec::new(Mnemonic::Rst).extra(1);
    t[0xCC] = Spec::new(Mnemonic::Call).condition(Condition::Z).extra(2);
    t[0xCD] = Spec::new(Mnemonic::Call).extra(2);
    t[0xCE] = Spec::new(Mnemonic::Adc).op1(implicit_a()).extra(1);
    t[0xCF] = Spec::new(Mnemonic::Rst).op1(imm(0x08));

    t[0xD0] = Spec::new(Mnemonic::Ret).condition(Condition::Nc);
    t[0xD1] = Spec::new(Mnemonic::Pop).op1(reg(Register::De));
    t[0xD2] = Spec::new(Mnemonic::Jp).condition(Condition::Nc).extra(2);
    t[0xD3] = Spec::new(Mnemonic::Ill);
    t[0xD4] = Spec::new(Mnemonic::Call).condition(Condition::Nc).extra(2);
    t[0xD5] = Spec::new(Mnemonic::Push).op1(reg(Register::De));
    t[0xD6] = Spec::new(Mnemonic::Sub).op1(implicit_a()).extra(1);
    t[0xD7] = Spec::new(Mnemonic::Rst).op1(imm(0x10));
    t[0xD8] = Spec::new(Mnemonic::Ret).condition(Condition::C);
    t[0xD9] = Spec::new(Mnemonic::Reti);
    t[0xDA] = Spec::new(Mnemonic::Jp).condition(Condition::C).extra(2);
    t[0xDB] = Spec::new(Mnemonic::Ill);
    t[0xDC] = Spec::new(Mnemonic::Call).condition(Condition::C).extra(2);
    t[0xDD] = Spec::new(Mnemonic::Ill);
    t[0xDE] = Spec::new(Mnemonic::Sbc).op1(implicit_a()).extra(1);
    t[0xDF] = Spec::new(Mnemonic::Rst).op1(imm(0x18));

    t[0xE0] = Spec::new(Mnemonic::Ldh).op1(mem_imm(0xFF00)).op2(reg(Register::A)).extra(1);
    t[0xE1] = Spec::new(Mnemonic::Pop).op1(reg(Register::Hl));
    t[0xE2] = Spec::new(Mnemonic::Ldh)
        .op1(reg_mem_imm(Register::C, 0xFF00))
        .op2(reg(Register::A));
    t[0xE3] = Spec::new(Mnemonic::Ill);
    t[0xE4] = Spec::new(Mnemonic::Ill);
    t[0xE5] = Spec::new(Mnemonic::Push).op1(reg(Register::Hl));
    t[0xE6] = Spec::new(Mnemonic::And).op1(implicit_a()).extra(1);
    t[0xE7] = Spec::new(Mnemonic::Rst).op1(imm(0x20));
    t[0xE8] = Spec::new(Mnemonic::Add).op1(reg(Register::Sp)).extra(1);
    t[0xE9] = Spec::new(Mnemonic::Jp).op1(reg(Register::Hl));
    t[0xEA] = Spec::new(Mnemonic::Ld).op1(mem_imm(0)).op2(reg(Register::A)).extra(2);
    t[0xEB] = Spec::new(Mnemonic::Ill);
    t[0xEC] = Spec::new(Mnemonic::Ill);
    t[0xED] = Spec::new(Mnemonic::Ill);
    t[0xEE] = Spec::new(Mnemonic::Xor).op1(implicit_a()).extra(1);
    t[0xEF] = Spec::new(Mnemonic::Rst).op1(imm(0x28));

    t[0xF0] = Spec::new(Mnemonic::Ldh).op1(reg(Register::A)).op2(mem_imm(0xFF00)).extra(1);
    t[0xF1] = Spec::new(Mnemonic::Pop).op1(reg(Register::Af));
    t[0xF2] = Spec::new(Mnemonic::Ldh)
        .op1(reg(Register::A))
        .op2(reg_mem_imm(Register::C, 0xFF00));
    t[0xF3] = Spec::new(Mnemonic::Di);
    t[0xF4] = Spec::new(Mnemonic::Ill);
    t[0xF5] = Spec::new(Mnemonic::Push).op1(reg(Register::Af));
    t[0xF6] = Spec::new(Mnemonic::Or).op1(implicit_a()).extra(1);
    t[0xF7] = Spec::new(Mnemonic::Rst).op1(imm(0x30));
    t[0xF8] = Spec::new(Mnemonic::Ld).op1(reg(Register::Hl)).op2(reg(Register::Sp)).extra(1);
    t[0xF9] = Spec::new(Mnemonic::Ld).op1(reg(Register::Sp)).op2(reg(Register::Hl));
    t[0xFA] = Spec::new(Mnemonic::Ld).op1(reg(Register::A)).op2(mem_imm(0)).extra(2);
    t[0xFB] = Spec::new(Mnemonic::Ei);
    t[0xFC] = Spec::new(Mnemonic::Ill);
    t[0xFD] = Spec::new(Mnemonic::Ill);
    t[0xFE] = Spec::new(Mnemonic::Cp).op1(implicit_a()).extra(1);
    t[0xFF] = Spec::new(Mnemonic::Rst).op1(imm(0x38));

    t
}

const REG_ORDER: [Register; 8] = [
    Register::B,
    Register::C,
    Register::D,
    Register::E,
    Register::H,
    Register::L,
    Register::Hl,
    Register::A,
];

const ALU_MNEMONICS: [Mnemonic; 8] = [
    Mnemonic::Add,
    Mnemonic::Adc,
    Mnemonic::Sub,
    Mnemonic::Sbc,
    Mnemonic::And,
    Mnemonic::Xor,
    Mnemonic::Or,
    Mnemonic::Cp,
];

const SHIFT_MNEMONICS: [Mnemonic; 8] = [
    Mnemonic::Rlc,
    Mnemonic::Rrc,
    Mnemonic::Rl,
    Mnemonic::Rr,
    Mnemonic::Sla,
    Mnemonic::Sra,
    Mnemonic::Swap,
    Mnemonic::Srl,
];

#[rustfmt::skip]
const fn build_cb() -> [Spec; 0x100] {
    let mut t = [Spec::DEFAULT; 0x100];
    let mut op = 0usize;

    // RLC/RRC/RL/RR/SLA/SRA/SWAP/SRL r.
    while op < 0x40 {
        let mnemonic = SHIFT_MNEMONICS[op >> 3];
        let op1 = if op & 7 == 6 { mem(Register::Hl) } else { reg(REG_ORDER[op & 7]) };
        t[op] = Spec::new(mnemonic).op1(op1);
        op += 1;
    }

    // BIT n, r.
    while op < 0x80 {
        let bit = ((op >> 3) & 7) as u16;
        let op2 = if op & 7 == 6 { mem(Register::Hl) } else { reg(REG_ORDER[op & 7]) };
        t[op] = Spec::new(Mnemonic::Bit).op1(imm(bit)).op2(op2);
        op += 1;
    }

    // RES n, r.
    while op < 0xC0 {
        let bit = ((op >> 3) & 7) as u16;
        let op2 = if op & 7 == 6 { mem(Register::Hl) } else { reg(REG_ORDER[op & 7]) };
        t[op] = Spec::new(Mnemonic::Res).op1(imm(bit)).op2(op2);
        op += 1;
    }

    // SET n, r.
    while op < 0x100 {
        let bit = ((op >> 3) & 7) as u16;
        let op2 = if op & 7 == 6 { mem(Register::Hl) } else { reg(REG_ORDER[op & 7]) };
        t[op] = Spec::new(Mnemonic::Set).op1(imm(bit)).op2(op2);
        op += 1;
    }

    t
}

pub(crate) const BASE_TABLE: [Spec; 0x100] = build_base();
pub(crate) const CB_TABLE: [Spec; 0x100] = build_cb();

/// `_sm83Widths` from `decoder.c`, indexed by the first opcode byte. Zero means illegal.
#[rustfmt::skip]
pub(crate) const WIDTHS: [u8; 0x100] = [
    /*      0  1  2  3  4  5  6  7  8  9  A  B  C  D  E  F */
    /* 0 */ 1, 3, 1, 1, 1, 1, 2, 1, 3, 1, 1, 1, 1, 1, 2, 1,
    /* 1 */ 2, 3, 1, 1, 1, 1, 2, 1, 2, 1, 1, 1, 1, 1, 2, 1,
    /* 2 */ 2, 3, 1, 1, 1, 1, 2, 1, 2, 1, 1, 1, 1, 1, 2, 1,
    /* 3 */ 2, 3, 1, 1, 1, 1, 2, 1, 2, 1, 1, 1, 1, 1, 2, 1,
    /* 4 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* 5 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* 6 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* 7 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* 8 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* 9 */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* A */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* B */ 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    /* C */ 1, 1, 3, 3, 3, 1, 2, 1, 1, 1, 3, 2, 3, 3, 2, 1,
    /* D */ 1, 1, 3, 0, 3, 1, 2, 1, 1, 1, 3, 0, 3, 0, 2, 1,
    /* E */ 2, 1, 1, 0, 0, 1, 2, 1, 2, 1, 3, 0, 0, 0, 2, 1,
    /* F */ 2, 1, 1, 1, 0, 1, 2, 1, 2, 1, 3, 1, 0, 0, 2, 1,
];
