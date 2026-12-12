//! Instruction decoding for the debugger's `trace` and `disassemble` commands.
//!
//! `arm-decoder` ports the decoder tables but not `ARMDisassemble` (the C disassembler is
//! compiled only with `ENABLE_DEBUGGERS`), so the formatting half of `src/arm/decoder.c` is
//! ported here, matching `ARMDisassemble` field for field. The same port lives in the GUI's
//! debugger (`mgba-ui/src/debugger.rs`) because the two frontends are separate binaries. The
//! SM83 side uses `sm83-decoder`'s ported `SM83Disassemble` directly.

use std::fmt::Write as _;

use arm_decoder::{
    ACCESS_BYTE, ACCESS_HALFWORD, ACCESS_SIGNED_BYTE, ACCESS_SIGNED_HALFWORD,
    ACCESS_TRANSLATED_BYTE, ACCESS_TRANSLATED_WORD, ARM_PC, InstructionInfo,
    MEMORY_IMMEDIATE_OFFSET, MEMORY_OFFSET_SUBTRACT, MEMORY_POST_INCREMENT, MEMORY_PRE_INCREMENT,
    MEMORY_REGISTER_BASE, MEMORY_REGISTER_OFFSET, MEMORY_SHIFTED_OFFSET, MEMORY_SPSR_SWAP,
    MEMORY_WRITEBACK, Mnemonic, OPERAND_3, OPERAND_IMMEDIATE_1, OPERAND_IMMEDIATE_2,
    OPERAND_IMMEDIATE_3, OPERAND_IMMEDIATE_4, OPERAND_MEMORY_1, OPERAND_MEMORY_2, OPERAND_MEMORY_3,
    OPERAND_MEMORY_4, OPERAND_REGISTER_1, OPERAND_REGISTER_2, OPERAND_REGISTER_3,
    OPERAND_REGISTER_4, OPERAND_SHIFT_IMMEDIATE_1, OPERAND_SHIFT_IMMEDIATE_2,
    OPERAND_SHIFT_IMMEDIATE_3, OPERAND_SHIFT_REGISTER_1, OPERAND_SHIFT_REGISTER_2,
    OPERAND_SHIFT_REGISTER_3, Operand, Shift, condition, decode_arm, decode_thumb,
};
use cli_debugger::Core;

/// One decoded instruction: the raw bytes as hex, the disassembly and the instruction width.
pub struct Line {
    /// Instruction bytes as they appear in memory (`3242` for a halfword).
    pub raw: String,
    /// Formatted disassembly.
    pub text: String,
    /// Instruction width in bytes.
    pub width: u32,
}

/// Decodes the GBA instruction at `address` in the requested mode.
pub fn gba_instruction(core: &mut dyn Core, address: u32, thumb: bool) -> Line {
    if thumb {
        let address = address & !1;
        let low = core.raw_read16(address, -1);
        let high = core.raw_read16(address.wrapping_add(2), -1);
        let first = decode_thumb(low);
        let second = decode_thumb(high);
        let pc = address.wrapping_add(4);
        match arm_decoder::combine_thumb(&first, &second) {
            Some(info) => Line {
                raw: format!("{low:04X}{high:04X}"),
                text: format_arm(&info, pc),
                width: 4,
            },
            None => Line {
                raw: format!("{low:04X}"),
                text: format_arm(&first, pc),
                width: 2,
            },
        }
    } else {
        let address = address & !3;
        let opcode = core.raw_read32(address, -1);
        Line {
            raw: format!("{opcode:08X}"),
            text: format_arm(&decode_arm(opcode), address.wrapping_add(8)),
            width: 4,
        }
    }
}

/// Decodes the Game Boy instruction at `address`.
pub fn gb_instruction(core: &mut dyn Core, address: u32) -> Line {
    let address = address & 0xFFFF;
    let mut bytes = [0u8; 3];
    for (offset, byte) in bytes.iter_mut().enumerate() {
        *byte = core.raw_read8(address.wrapping_add(offset as u32), -1);
    }
    match sm83_decoder::decode_instruction(&bytes) {
        Some(info) if info.opcode_size > 0 => {
            let width = usize::from(info.opcode_size);
            let raw: String = bytes[..width]
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect();
            Line {
                raw,
                text: sm83_decoder::disassemble(&info, address as u16),
                width: u32::from(info.opcode_size),
            }
        }
        _ => Line {
            raw: format!("{:02X}", bytes[0]),
            text: format!("db 0x{:02X}", bytes[0]),
            width: 1,
        },
    }
}

const ARM_MNEMONICS: [&str; 40] = [
    "ill", "adc", "add", "and", "asr", "b", "bic", "bkpt", "bl", "bx", "cmn", "cmp", "eor", "ldm",
    "ldr", "lsl", "lsr", "mla", "mov", "mrs", "msr", "mul", "mvn", "neg", "orr", "ror", "rsb",
    "rsc", "sbc", "smlal", "smull", "stm", "str", "sub", "swi", "swp", "teq", "tst", "umlal",
    "umull",
];

const ARM_CONDITIONS: [&str; 16] = [
    "eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "al", "nv",
];

const ARM_DIRECTIONS: [&str; 4] = ["da", "ia", "db", "ib"];

/// Formats a decoded ARM or Thumb instruction, mirroring `ARMDisassemble` in the C core.
fn format_arm(info: &InstructionInfo, pc: u32) -> String {
    let mut out = String::with_capacity(48);
    let mut mnemonic = ARM_MNEMONICS
        .get(info.mnemonic as usize)
        .copied()
        .unwrap_or("ill");
    let cond = if info.condition != condition::AL && info.condition < condition::NV {
        ARM_CONDITIONS
            .get(usize::from(info.condition))
            .copied()
            .unwrap_or("")
    } else {
        ""
    };
    let mut flags = "";
    match info.mnemonic {
        Mnemonic::Ldm | Mnemonic::Stm => {
            flags = ARM_DIRECTIONS
                .get(((info.memory.format >> 8) & 3) as usize)
                .copied()
                .unwrap_or("");
            let _ = write!(out, "{mnemonic}{cond}{flags} ");
            out.push_str(register_name(info.memory.base_reg));
            if info.memory.format & MEMORY_WRITEBACK != 0 {
                out.push('!');
            }
            out.push_str(", ");
            push_register_list(&mut out, info.op1.immediate() as u32);
            if info.memory.format & MEMORY_SPSR_SWAP != 0 {
                out.push('^');
            }
            return out;
        }
        Mnemonic::Ldr | Mnemonic::Str | Mnemonic::Swp => {
            flags = match info.memory.width {
                ACCESS_BYTE => "b",
                ACCESS_HALFWORD => "h",
                ACCESS_SIGNED_BYTE => "sb",
                ACCESS_SIGNED_HALFWORD => "sh",
                ACCESS_TRANSLATED_WORD => "t",
                ACCESS_TRANSLATED_BYTE => "bt",
                _ => "",
            };
        }
        Mnemonic::Add
            if info.operand_format & OPERAND_3 == OPERAND_IMMEDIATE_3
                && info.op3.immediate() == 0
                && info.exec_mode == arm_decoder::ExecutionMode::Thumb =>
        {
            mnemonic = "mov";
            flags = "";
        }
        Mnemonic::Adc
        | Mnemonic::Add
        | Mnemonic::And
        | Mnemonic::Asr
        | Mnemonic::Bic
        | Mnemonic::Eor
        | Mnemonic::Lsl
        | Mnemonic::Lsr
        | Mnemonic::Mla
        | Mnemonic::Mul
        | Mnemonic::Mov
        | Mnemonic::Mvn
        | Mnemonic::Orr
        | Mnemonic::Ror
        | Mnemonic::Rsb
        | Mnemonic::Rsc
        | Mnemonic::Sbc
        | Mnemonic::Smlal
        | Mnemonic::Smull
        | Mnemonic::Sub
        | Mnemonic::Umlal
        | Mnemonic::Umull
            if info.affects_cpsr && info.exec_mode == arm_decoder::ExecutionMode::Arm =>
        {
            flags = "s";
        }
        _ => {}
    }
    let _ = write!(out, "{mnemonic}{cond}{flags} ");

    let format = info.operand_format;
    if matches!(info.mnemonic, Mnemonic::B | Mnemonic::Bl) && format & OPERAND_IMMEDIATE_1 != 0 {
        let target = pc.wrapping_add_signed(info.op1.immediate());
        let _ = write!(out, "0x{target:08X}");
        return out;
    }

    let mut first = true;
    if format & OPERAND_IMMEDIATE_1 != 0 {
        let _ = write!(out, "#{}", info.op1.immediate());
        first = false;
    } else if format & OPERAND_MEMORY_1 != 0 {
        push_memory(&mut out, info, pc);
        first = false;
    } else if format & OPERAND_REGISTER_1 != 0 {
        out.push_str(register_name(info.op1.reg()));
        if info.op1.reg() > ARM_PC {
            push_psr(&mut out, info.op1.psr_bits());
        }
        first = false;
    }
    if format & OPERAND_SHIFT_REGISTER_1 != 0 {
        push_shift(&mut out, info.op1, true);
    } else if format & OPERAND_SHIFT_IMMEDIATE_1 != 0 {
        push_shift(&mut out, info.op1, false);
    }
    if format & 0x0000_FF00 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 2, true, pc);
        first = false;
    }
    if format & OPERAND_3 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 3, true, pc);
        first = false;
    }
    if format & 0x0F00_0000 != 0 {
        if !first {
            out.push_str(", ");
        }
        push_operand(&mut out, info, 4, false, pc);
    }
    out
}

fn push_operand(out: &mut String, info: &InstructionInfo, index: u8, shifted: bool, pc: u32) {
    let (immediate, memory, register, shift_register, shift_immediate) = match index {
        2 => (
            OPERAND_IMMEDIATE_2,
            OPERAND_MEMORY_2,
            OPERAND_REGISTER_2,
            OPERAND_SHIFT_REGISTER_2,
            OPERAND_SHIFT_IMMEDIATE_2,
        ),
        3 => (
            OPERAND_IMMEDIATE_3,
            OPERAND_MEMORY_3,
            OPERAND_REGISTER_3,
            OPERAND_SHIFT_REGISTER_3,
            OPERAND_SHIFT_IMMEDIATE_3,
        ),
        _ => (
            OPERAND_IMMEDIATE_4,
            OPERAND_MEMORY_4,
            OPERAND_REGISTER_4,
            0,
            0,
        ),
    };
    let operand = match index {
        2 => info.op2,
        3 => info.op3,
        _ => info.op4,
    };
    let format = info.operand_format;
    if format & immediate != 0 {
        let _ = write!(out, "#{}", operand.immediate());
    } else if format & memory != 0 {
        push_memory(out, info, pc);
    } else if format & register != 0 {
        out.push_str(register_name(operand.reg()));
    }
    if shifted && format & shift_register != 0 {
        push_shift(out, operand, true);
    } else if shifted && format & shift_immediate != 0 {
        push_shift(out, operand, false);
    }
}

fn register_name(register: u8) -> &'static str {
    match register {
        0..=15 => match register {
            13 => "sp",
            14 => "lr",
            15 => "pc",
            _ => ARM_REGISTERS[usize::from(register)],
        },
        16 => "cpsr",
        17 => "spsr",
        _ => "?",
    }
}

const ARM_REGISTERS: [&str; 13] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
];

fn push_register_list(out: &mut String, list: u32) {
    out.push('{');
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    for register in 0..=15usize {
        if list & (1 << register) == 0 {
            continue;
        }
        match start {
            None => {
                start = Some(register);
                end = register;
            }
            Some(_) if end + 1 == register => end = register,
            Some(first) => {
                push_register_range(out, first, end);
                out.push(',');
                start = Some(register);
                end = register;
            }
        }
    }
    if let Some(first) = start {
        push_register_range(out, first, end);
    }
    out.push('}');
}

fn push_register_range(out: &mut String, first: usize, last: usize) {
    out.push_str(register_name(first as u8));
    if last > first {
        out.push('-');
        out.push_str(register_name(last as u8));
    }
}

fn push_psr(out: &mut String, bits: u8) {
    if bits == 0 {
        return;
    }
    out.push('_');
    for (mask, name) in [(1, 'c'), (2, 'x'), (4, 's'), (8, 'f')] {
        if bits & mask != 0 {
            out.push(name);
        }
    }
}

fn push_shift(out: &mut String, operand: Operand, register: bool) {
    out.push_str(", ");
    let suffix = match operand.shifter_op() {
        Shift::None => return,
        Shift::Lsl => "lsl ",
        Shift::Lsr => "lsr ",
        Shift::Asr => "asr ",
        Shift::Ror => "ror ",
        Shift::Rrx => {
            out.push_str("rrx");
            return;
        }
    };
    out.push_str(suffix);
    if register {
        out.push_str(register_name(operand.shifter_reg()));
    } else {
        let _ = write!(out, "#{}", operand.shifter_imm());
    }
}

fn push_memory(out: &mut String, info: &InstructionInfo, pc: u32) {
    let memory = info.memory;
    let format = memory.format;
    let pc_relative = memory.base_reg == ARM_PC && format & MEMORY_IMMEDIATE_OFFSET != 0;
    out.push('[');
    if format & MEMORY_REGISTER_BASE != 0 {
        if pc_relative {
            let offset = if format & MEMORY_OFFSET_SUBTRACT != 0 {
                -(memory.offset.immediate())
            } else {
                memory.offset.immediate()
            };
            let address = (pc & !3).wrapping_add_signed(offset);
            let _ = write!(out, "0x{address:08X}");
        } else {
            out.push_str(register_name(memory.base_reg));
            if format & (MEMORY_REGISTER_OFFSET | MEMORY_IMMEDIATE_OFFSET) != 0
                && format & MEMORY_POST_INCREMENT == 0
            {
                out.push_str(", ");
            }
        }
    }
    if format & MEMORY_POST_INCREMENT != 0 {
        out.push_str("], ");
    }
    if format & MEMORY_IMMEDIATE_OFFSET != 0 && !pc_relative {
        if format & MEMORY_OFFSET_SUBTRACT != 0 {
            let _ = write!(out, "#-{}", memory.offset.immediate());
        } else {
            let _ = write!(out, "#{}", memory.offset.immediate());
        }
    } else if format & MEMORY_REGISTER_OFFSET != 0 {
        if format & MEMORY_OFFSET_SUBTRACT != 0 {
            out.push('-');
        }
        out.push_str(register_name(memory.offset.reg()));
    }
    if format & MEMORY_SHIFTED_OFFSET != 0 {
        push_shift(out, memory.offset, false);
    }
    if format & MEMORY_POST_INCREMENT == 0 {
        out.push(']');
    }
    if format & (MEMORY_PRE_INCREMENT | MEMORY_WRITEBACK)
        == (MEMORY_PRE_INCREMENT | MEMORY_WRITEBACK)
    {
        out.push('!');
    }
}
