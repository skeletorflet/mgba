//! The 256-entry base opcode table (`_sm83InstructionTable`).

use super::{Instruction, alu, control, insn, load, misc};

const fn build_table() -> [Instruction; 0x100] {
    let mut table = [insn(misc::ILL, 0); 0x100];

    table[0x00] = 0; // NOP
    table[0x01] = insn(load::LD_BC, 0);
    table[0x02] = insn(load::LD_BC_A, 0);
    table[0x03] = insn(alu::INC_WIDE, 0);
    table[0x04] = insn(alu::INC_REG, 0);
    table[0x05] = insn(alu::DEC_REG, 0);
    table[0x06] = insn(load::LD_REG_IMM, 0);
    table[0x07] = insn(alu::RLCA, 0);
    table[0x08] = insn(load::LD_NN_SP, 0);
    table[0x09] = insn(alu::ADD_HL, 0);
    table[0x0A] = insn(load::LD_A_BC, 0);
    table[0x0B] = insn(alu::DEC_WIDE, 0);
    table[0x0C] = insn(alu::INC_REG, 1);
    table[0x0D] = insn(alu::DEC_REG, 1);
    table[0x0E] = insn(load::LD_REG_IMM, 1);
    table[0x0F] = insn(alu::RRCA, 0);

    table[0x10] = insn(misc::STOP, 0);
    table[0x11] = insn(load::LD_DE, 0);
    table[0x12] = insn(load::LD_DE_A, 0);
    table[0x13] = insn(alu::INC_WIDE, 1);
    table[0x14] = insn(alu::INC_REG, 2);
    table[0x15] = insn(alu::DEC_REG, 2);
    table[0x16] = insn(load::LD_REG_IMM, 2);
    table[0x17] = insn(alu::RLA, 0);
    table[0x18] = insn(control::JR_COND, control::COND_ALWAYS);
    table[0x19] = insn(alu::ADD_HL, 1);
    table[0x1A] = insn(load::LD_A_DE, 0);
    table[0x1B] = insn(alu::DEC_WIDE, 1);
    table[0x1C] = insn(alu::INC_REG, 3);
    table[0x1D] = insn(alu::DEC_REG, 3);
    table[0x1E] = insn(load::LD_REG_IMM, 3);
    table[0x1F] = insn(alu::RRA, 0);

    table[0x20] = insn(control::JR_COND, control::COND_NZ);
    table[0x21] = insn(load::LD_HL, 0);
    table[0x22] = insn(load::LDI_HL_A, 0);
    table[0x23] = insn(alu::INC_WIDE, 2);
    table[0x24] = insn(alu::INC_REG, 4);
    table[0x25] = insn(alu::DEC_REG, 4);
    table[0x26] = insn(load::LD_REG_IMM, 4);
    table[0x27] = insn(alu::DAA, 0);
    table[0x28] = insn(control::JR_COND, control::COND_Z);
    table[0x29] = insn(alu::ADD_HL, 2);
    table[0x2A] = insn(load::LD_A_IHL, 0);
    table[0x2B] = insn(alu::DEC_WIDE, 2);
    table[0x2C] = insn(alu::INC_REG, 5);
    table[0x2D] = insn(alu::DEC_REG, 5);
    table[0x2E] = insn(load::LD_REG_IMM, 5);
    table[0x2F] = insn(alu::CPL, 0);

    table[0x30] = insn(control::JR_COND, control::COND_NC);
    table[0x31] = insn(load::LD_SP, 0);
    table[0x32] = insn(load::LDD_HL_A, 0);
    table[0x33] = insn(alu::INC_SP, 0);
    table[0x34] = insn(alu::INC_HL, 0);
    table[0x35] = insn(alu::DEC_HL, 0);
    table[0x36] = insn(load::LD_HL_IMM, 0);
    table[0x37] = insn(alu::SCF, 0);
    table[0x38] = insn(control::JR_COND, control::COND_C);
    table[0x39] = insn(alu::ADD_HL, 3);
    table[0x3A] = insn(load::LD_A_DHL, 0);
    table[0x3B] = insn(alu::DEC_SP, 0);
    table[0x3C] = insn(alu::INC_REG, 7);
    table[0x3D] = insn(alu::DEC_REG, 7);
    table[0x3E] = insn(load::LD_REG_IMM, 7);
    table[0x3F] = insn(alu::CCF, 0);

    let mut dst = 0;
    while dst < 8 {
        let mut src = 0;
        while src < 8 {
            if dst != 6 || src != 6 {
                table[0x40 + dst * 8 + src] = insn(load::LD_REG, (dst * 8 + src) as u8);
            }
            src += 1;
        }
        dst += 1;
    }
    table[0x76] = insn(misc::HALT, 0);

    let mut op = 0;
    while op < 8 {
        let mut operand = 0;
        while operand < 8 {
            if operand == 6 {
                table[0x80 + op * 8 + operand] = insn(alu::ALU_HL, op as u8);
            } else {
                table[0x80 + op * 8 + operand] = insn(alu::ALU_REG, (op * 8 + operand) as u8);
            }
            operand += 1;
        }
        op += 1;
    }

    table[0xC0] = insn(control::RET_COND, control::COND_NZ);
    table[0xC1] = insn(load::POP, 0);
    table[0xC2] = insn(control::JP_COND, control::COND_NZ);
    table[0xC3] = insn(control::JP_COND, control::COND_ALWAYS);
    table[0xC4] = insn(control::CALL_COND, control::COND_NZ);
    table[0xC5] = insn(load::PUSH, 0);
    table[0xC6] = insn(alu::ALU_IMM, 0);
    table[0xC7] = insn(control::RST, 0);
    table[0xC8] = insn(control::RET_COND, control::COND_Z);
    table[0xC9] = insn(control::RET, 0);
    table[0xCA] = insn(control::JP_COND, control::COND_Z);
    table[0xCB] = insn(misc::CB, 0);
    table[0xCC] = insn(control::CALL_COND, control::COND_Z);
    table[0xCD] = insn(control::CALL_COND, control::COND_ALWAYS);
    table[0xCE] = insn(alu::ALU_IMM, 1);
    table[0xCF] = insn(control::RST, 1);

    table[0xD0] = insn(control::RET_COND, control::COND_NC);
    table[0xD1] = insn(load::POP, 1);
    table[0xD2] = insn(control::JP_COND, control::COND_NC);
    table[0xD4] = insn(control::CALL_COND, control::COND_NC);
    table[0xD5] = insn(load::PUSH, 1);
    table[0xD6] = insn(alu::ALU_IMM, 2);
    table[0xD7] = insn(control::RST, 2);
    table[0xD8] = insn(control::RET_COND, control::COND_C);
    table[0xD9] = insn(control::RETI, 0);
    table[0xDA] = insn(control::JP_COND, control::COND_C);
    table[0xDC] = insn(control::CALL_COND, control::COND_C);
    table[0xDE] = insn(alu::ALU_IMM, 3);
    table[0xDF] = insn(control::RST, 3);

    table[0xE0] = insn(load::LD_IO_A_N, 0);
    table[0xE1] = insn(load::POP, 2);
    table[0xE2] = insn(load::LD_IO_A_C, 0);
    table[0xE5] = insn(load::PUSH, 2);
    table[0xE6] = insn(alu::ALU_IMM, 4);
    table[0xE7] = insn(control::RST, 4);
    table[0xE8] = insn(alu::ADD_SP, 0);
    table[0xE9] = insn(control::JP_HL, 0);
    table[0xEA] = insn(load::LD_NN_A, 0);
    table[0xEE] = insn(alu::ALU_IMM, 5);
    table[0xEF] = insn(control::RST, 5);

    table[0xF0] = insn(load::LD_A_IO_N, 0);
    table[0xF1] = insn(load::POP, 3);
    table[0xF2] = insn(load::LD_A_IO_C, 0);
    table[0xF3] = insn(misc::DI, 0);
    table[0xF5] = insn(load::PUSH, 3);
    table[0xF6] = insn(alu::ALU_IMM, 6);
    table[0xF7] = insn(control::RST, 6);
    table[0xF8] = insn(load::LD_HL_SP, 0);
    table[0xF9] = insn(load::LD_SP_HL, 0);
    table[0xFA] = insn(load::LD_A_NN, 0);
    table[0xFB] = insn(misc::EI, 0);
    table[0xFE] = insn(alu::ALU_IMM, 7);
    table[0xFF] = insn(control::RST, 7);

    table
}

static BASE_TABLE: [Instruction; 0x100] = build_table();

pub(crate) fn base_table() -> &'static [Instruction; 0x100] {
    &BASE_TABLE
}
