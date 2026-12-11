#![forbid(unsafe_code)]
//! Rust port of mGBA's SM83 instruction decoder, from `src/sm83/decoder.c`.
//!
//! [`decode_into`] ports the stateful `SM83Decode`: it takes one opcode byte at a time and
//! keeps the partially decoded instruction in [`InstructionInfo`]. [`decode`] and
//! [`decode_instruction`] are owned conveniences over it. [`instruction_length`] ports
//! `SM83InstructionLength`, and [`disassemble_into`]/[`disassemble`] port
//! `SM83Disassemble`.
//!
//! The C original fills a `struct SM83InstructionInfo` through two function-pointer tables.
//! Here the same 256-entry tables store plain [`Spec`] values which are applied to the
//! instruction. Every table entry, its operand flags, its condition and its operand byte
//! count are transcribed from `emitter-sm83.h` and the decoder bodies below it, including
//! the opcodes the original marks illegal and the off-by-one mnemonic string table (which
//! prints `--` for [`Mnemonic::Ill`]).
//!
//! As in C, an illegal opcode still decodes (to [`Mnemonic::Ill`]) and reports a length of
//! zero; it is the caller that decides how to recover.

mod tables;

use tables::{BASE_TABLE, CB_TABLE, WIDTHS};

/// Number of bytes the decoder can buffer for one instruction (`sizeof(info->opcode)`).
pub const MAX_OPCODE_SIZE: usize = 3;

/// `enum SM83Condition`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Condition {
    /// `SM83_COND_NONE`.
    #[default]
    None = 0,
    /// `SM83_COND_C`.
    C = 1,
    /// `SM83_COND_Z`.
    Z = 2,
    /// `SM83_COND_NC`.
    Nc = 3,
    /// `SM83_COND_NZ`.
    Nz = 4,
}

/// `enum SM83Mnemonic`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mnemonic {
    /// `SM83_MN_ILL`.
    #[default]
    Ill = 0,
    /// `SM83_MN_ADC`.
    Adc = 1,
    /// `SM83_MN_ADD`.
    Add = 2,
    /// `SM83_MN_AND`.
    And = 3,
    /// `SM83_MN_BIT`.
    Bit = 4,
    /// `SM83_MN_CALL`.
    Call = 5,
    /// `SM83_MN_CCF`.
    Ccf = 6,
    /// `SM83_MN_CP`.
    Cp = 7,
    /// `SM83_MN_CPL`.
    Cpl = 8,
    /// `SM83_MN_DAA`.
    Daa = 9,
    /// `SM83_MN_DEC`.
    Dec = 10,
    /// `SM83_MN_DI`.
    Di = 11,
    /// `SM83_MN_EI`.
    Ei = 12,
    /// `SM83_MN_HALT`.
    Halt = 13,
    /// `SM83_MN_INC`.
    Inc = 14,
    /// `SM83_MN_JP`.
    Jp = 15,
    /// `SM83_MN_JR`.
    Jr = 16,
    /// `SM83_MN_LD`.
    Ld = 17,
    /// `SM83_MN_LDH`.
    Ldh = 18,
    /// `SM83_MN_NOP`.
    Nop = 19,
    /// `SM83_MN_OR`.
    Or = 20,
    /// `SM83_MN_POP`.
    Pop = 21,
    /// `SM83_MN_PUSH`.
    Push = 22,
    /// `SM83_MN_RES`.
    Res = 23,
    /// `SM83_MN_RET`.
    Ret = 24,
    /// `SM83_MN_RETI`.
    Reti = 25,
    /// `SM83_MN_RL`.
    Rl = 26,
    /// `SM83_MN_RLC`.
    Rlc = 27,
    /// `SM83_MN_RR`.
    Rr = 28,
    /// `SM83_MN_RRC`.
    Rrc = 29,
    /// `SM83_MN_RST`.
    Rst = 30,
    /// `SM83_MN_SBC`.
    Sbc = 31,
    /// `SM83_MN_SCF`.
    Scf = 32,
    /// `SM83_MN_SET`.
    Set = 33,
    /// `SM83_MN_SLA`.
    Sla = 34,
    /// `SM83_MN_SRA`.
    Sra = 35,
    /// `SM83_MN_SRL`.
    Srl = 36,
    /// `SM83_MN_STOP`.
    Stop = 37,
    /// `SM83_MN_SUB`.
    Sub = 38,
    /// `SM83_MN_SWAP`.
    Swap = 39,
    /// `SM83_MN_XOR`.
    Xor = 40,
}

/// `enum SM83Register`. Register index zero means "no register", which [`Operand::reg`]
/// represents as [`None`].
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Register {
    /// `SM83_REG_B`.
    B = 1,
    /// `SM83_REG_C`.
    C = 2,
    /// `SM83_REG_D`.
    D = 3,
    /// `SM83_REG_E`.
    E = 4,
    /// `SM83_REG_H`.
    H = 5,
    /// `SM83_REG_L`.
    L = 6,
    /// `SM83_REG_A`.
    A = 7,
    /// `SM83_REG_F`.
    F = 8,
    /// `SM83_REG_BC`.
    Bc = 9,
    /// `SM83_REG_DE`.
    De = 10,
    /// `SM83_REG_HL`.
    Hl = 11,
    /// `SM83_REG_AF`.
    Af = 12,
    /// `SM83_REG_SP`.
    Sp = 13,
    /// `SM83_REG_PC`.
    Pc = 14,
}

/// The `flags` byte of `struct SM83Operand`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OperandFlags(pub u8);

impl OperandFlags {
    /// `SM83_OP_FLAG_IMPLICIT`.
    pub const IMPLICIT: Self = Self(1);
    /// `SM83_OP_FLAG_MEMORY`.
    pub const MEMORY: Self = Self(2);
    /// `SM83_OP_FLAG_INCREMENT`.
    pub const INCREMENT: Self = Self(4);
    /// `SM83_OP_FLAG_DECREMENT`.
    pub const DECREMENT: Self = Self(8);
    /// `SM83_OP_FLAG_RELATIVE`.
    pub const RELATIVE: Self = Self(16);

    /// Returns whether every bit of `other` is set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// `struct SM83Operand`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Operand {
    /// Register, if any (`SM83_REG_*`, or [`None`] for an immediate).
    pub reg: Option<Register>,
    /// `SM83_OP_FLAG_*` bits.
    pub flags: OperandFlags,
    /// Immediate value, or the low byte of a relative displacement.
    pub immediate: u16,
}

impl Operand {
    pub(crate) const ZERO: Self = Self {
        reg: None,
        flags: OperandFlags(0),
        immediate: 0,
    };

    fn is_empty(self) -> bool {
        self.reg.is_none() && self.immediate == 0
    }
}

/// `struct SM83InstructionInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstructionInfo {
    /// Raw opcode bytes seen so far.
    pub opcode: [u8; MAX_OPCODE_SIZE],
    /// Number of bytes in [`Self::opcode`] consumed so far.
    pub opcode_size: u8,
    /// First operand.
    pub op1: Operand,
    /// Second operand.
    pub op2: Operand,
    /// Decoded mnemonic.
    pub mnemonic: Mnemonic,
    /// Decoded condition, if the instruction is conditional.
    pub condition: Condition,
}

impl InstructionInfo {
    /// Returns an all-zero instruction, matching `struct SM83InstructionInfo info = {{0}}`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            opcode: [0; MAX_OPCODE_SIZE],
            opcode_size: 0,
            op1: Operand::ZERO,
            op2: Operand::ZERO,
            mnemonic: Mnemonic::Ill,
            condition: Condition::None,
        }
    }
}

/// Decodes one opcode byte into `info`, mirroring `SM83Decode`.
///
/// Returns the number of additional operand bytes the instruction needs. That is also the
/// value the C caller accumulates (`bytesRemaining += SM83Decode(instruction, &info)`), so a
/// caller that reads until it reaches zero decodes exactly one instruction.
///
/// Once three bytes have been buffered further bytes are ignored and zero is returned.
pub fn decode_into(info: &mut InstructionInfo, opcode: u8) -> usize {
    let size = usize::from(info.opcode_size);
    if size == MAX_OPCODE_SIZE {
        return 0;
    }
    info.opcode[size] = opcode;

    match size {
        0 => {
            let spec = &BASE_TABLE[usize::from(opcode)];
            let extra = usize::from(spec.extra);
            apply(info, spec);
            info.opcode_size += 1;
            extra
        }
        1 if info.opcode[0] == 0xCB => {
            let spec = &CB_TABLE[usize::from(opcode)];
            let extra = usize::from(spec.extra);
            apply(info, spec);
            info.opcode_size += 1;
            extra
        }
        _ => {
            // `case 1:` (non-CB) falls through to `case 2:`: the byte is an operand, appended
            // to the low or high half of whichever operand has no register.
            info.opcode_size += 1;
            let shift = (info.opcode_size - 2) * 8;
            if info.op1.reg.is_some() {
                info.op2.immediate |= u16::from(opcode) << shift;
            } else {
                info.op1.immediate |= u16::from(opcode) << shift;
            }
            0
        }
    }
}

/// Decodes a fresh instruction from its first opcode byte.
#[must_use]
pub fn decode(opcode: u8) -> (InstructionInfo, usize) {
    let mut info = InstructionInfo::new();
    let extra = decode_into(&mut info, opcode);
    (info, extra)
}

/// Decodes one complete instruction from the start of `bytes`.
///
/// Returns [`None`] when `bytes` does not contain the whole instruction.
#[must_use]
pub fn decode_instruction(bytes: &[u8]) -> Option<InstructionInfo> {
    let (&first, rest) = bytes.split_first()?;
    let mut info = InstructionInfo::new();
    let extra = decode_into(&mut info, first);
    for &byte in rest.get(..extra)? {
        decode_into(&mut info, byte);
    }
    Some(info)
}

/// `SM83InstructionLength`: the width in bytes of the instruction starting with `opcode`,
/// or zero when `opcode` is illegal.
#[must_use]
pub fn instruction_length(opcode: u8) -> u8 {
    WIDTHS[usize::from(opcode)]
}

fn apply(info: &mut InstructionInfo, spec: &tables::Spec) {
    info.mnemonic = spec.mnemonic;
    info.condition = spec.condition;
    info.op1 = spec.op1;
    info.op2 = spec.op2;
}

/// `SM83Disassemble`: writes the instruction text into `buffer` and returns the number of
/// characters the untruncated text would have contributed, exactly like the C original
/// (which uses `snprintf` into the caller's buffer).
///
/// `pc` is the address the instruction is displayed at; relative jumps are resolved against
/// it the same way C does, including the sign extension of the displacement.
pub fn disassemble_into(info: &InstructionInfo, pc: u16, buffer: &mut [u8]) -> usize {
    let mut out = Out::new(buffer);
    let mut total = 0;

    let mut written = out.write_str(mnemonic_str(info.mnemonic));
    if !out.advance(written) {
        return total;
    }
    total += written;

    if let Some(condition) = condition_str(info.condition) {
        written = out.write_str(&format!(" {condition}"));
        if !out.advance(written) {
            return total;
        }
        total += written;

        if has_any_operand(info) {
            out.write_str(",");
            if !out.advance(1) {
                return total;
            }
            total += 1;
        }
    }

    if has_any_operand(info) {
        let start = out.pos;
        written = decode_operand(info.op1, pc, out.buffer, start);
        if !out.advance(written) {
            return total;
        }
        total += written;
    }

    if info.op2.reg.is_some()
        || (info.op1.immediate == 0 && info.opcode_size > 1 && info.opcode[0] != 0xCB)
    {
        if written != 0 {
            out.write_str(",");
            if !out.advance(1) {
                return total;
            }
            total += 1;
        }
        let start = out.pos;
        written = decode_operand(info.op2, pc, out.buffer, start);
        if !out.advance(written) {
            return total;
        }
        total += written;
    }

    if let Some(last) = out.buffer.last_mut() {
        *last = 0;
    }
    total
}

/// `SM83Disassemble` for callers that want the text rather than a buffer.
///
/// The longest possible instruction text is far below the internal buffer size, so this
/// never truncates.
#[must_use]
pub fn disassemble(info: &InstructionInfo, pc: u16) -> String {
    let mut buffer = [0u8; 64];
    disassemble_into(info, pc, &mut buffer);
    let len = buffer
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(buffer.len());
    String::from_utf8_lossy(&buffer[..len]).into_owned()
}

fn has_any_operand(info: &InstructionInfo) -> bool {
    !info.op1.is_empty() || !info.op2.is_empty()
}

/// Cursor over the caller's buffer that reproduces the `ADVANCE` macro: a write that does
/// not fit terminates the string at the last byte of the whole buffer and makes the advance
/// fail, leaving the emitted count at whatever fit before it.
struct Out<'a> {
    buffer: &'a mut [u8],
    pos: usize,
}

impl<'a> Out<'a> {
    fn new(buffer: &'a mut [u8]) -> Self {
        Self { buffer, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buffer.len() - self.pos
    }

    /// `snprintf(buffer, blen, "%s", text)`: copies at most `blen - 1` bytes, terminates when
    /// there is room, and returns the full length `snprintf` would report.
    fn write_str(&mut self, text: &str) -> usize {
        let remaining = self.remaining();
        if remaining > 0 {
            let written = text.len().min(remaining - 1);
            self.buffer[self.pos..self.pos + written].copy_from_slice(&text.as_bytes()[..written]);
            self.buffer[self.pos + written] = 0;
        }
        text.len()
    }

    /// Returns false when the write was truncated, after terminating the whole buffer.
    fn advance(&mut self, amount: usize) -> bool {
        if amount >= self.remaining() {
            if let Some(last) = self.buffer.last_mut() {
                *last = 0;
            }
            return false;
        }
        self.pos += amount;
        true
    }
}

/// Renders one operand starting at `start`. `_decodeOperand` receives its own copy of the
/// buffer cursor in C, so advancing here must not move the caller's cursor.
fn decode_operand(op: Operand, pc: u16, buffer: &mut [u8], start: usize) -> usize {
    let mut out = Out { buffer, pos: start };
    let mut total = 0;
    if op.flags.contains(OperandFlags::IMPLICIT) {
        return 0;
    }

    let mut written = out.write_str(" ");
    if !out.advance(written) {
        return total;
    }
    total += written;

    if op.flags.contains(OperandFlags::MEMORY) {
        out.write_str("[");
        if !out.advance(1) {
            return total;
        }
        total += 1;
    }

    written = match op.reg {
        Some(reg) => out.write_str(register_str(reg)),
        None => {
            if op.flags.contains(OperandFlags::RELATIVE) {
                let target = i32::from(pc).wrapping_add(i32::from(op.immediate as u8 as i8)) as u32;
                out.write_str(&format!("${target:04X}"))
            } else {
                let immediate = op.immediate;
                out.write_str(&format!("${immediate:02X}"))
            }
        }
    };
    if !out.advance(written) {
        return total;
    }
    total += written;

    if op.flags.contains(OperandFlags::INCREMENT) {
        out.write_str("+");
        if !out.advance(1) {
            return total;
        }
        total += 1;
    }
    if op.flags.contains(OperandFlags::DECREMENT) {
        out.write_str("-");
        if !out.advance(1) {
            return total;
        }
        total += 1;
    }
    if op.flags.contains(OperandFlags::MEMORY) {
        out.write_str("]");
        if !out.advance(1) {
            return total;
        }
        total += 1;
    }

    total
}

fn register_str(reg: Register) -> &'static str {
    match reg {
        Register::B => "b",
        Register::C => "c",
        Register::D => "d",
        Register::E => "e",
        Register::H => "h",
        Register::L => "l",
        Register::A => "a",
        Register::F => "f",
        Register::Bc => "bc",
        Register::De => "de",
        Register::Hl => "hl",
        Register::Af => "af",
        Register::Sp => "sp",
        Register::Pc => "pc",
    }
}

fn condition_str(condition: Condition) -> Option<&'static str> {
    match condition {
        Condition::None => None,
        Condition::C => Some("c"),
        Condition::Z => Some("z"),
        Condition::Nc => Some("nc"),
        Condition::Nz => Some("nz"),
    }
}

/// The C string table starts at the illegal mnemonic (`--`), not at `SM83_MN_ILL`'s
/// neighbour, so `SM83_MN_ILL` prints as `--` and the final `"ill"` entry is unreachable.
fn mnemonic_str(mnemonic: Mnemonic) -> &'static str {
    match mnemonic {
        Mnemonic::Ill => "--",
        Mnemonic::Adc => "adc",
        Mnemonic::Add => "add",
        Mnemonic::And => "and",
        Mnemonic::Bit => "bit",
        Mnemonic::Call => "call",
        Mnemonic::Ccf => "ccf",
        Mnemonic::Cp => "cp",
        Mnemonic::Cpl => "cpl",
        Mnemonic::Daa => "daa",
        Mnemonic::Dec => "dec",
        Mnemonic::Di => "di",
        Mnemonic::Ei => "ei",
        Mnemonic::Halt => "halt",
        Mnemonic::Inc => "inc",
        Mnemonic::Jp => "jp",
        Mnemonic::Jr => "jr",
        Mnemonic::Ld => "ld",
        Mnemonic::Ldh => "ldh",
        Mnemonic::Nop => "nop",
        Mnemonic::Or => "or",
        Mnemonic::Pop => "pop",
        Mnemonic::Push => "push",
        Mnemonic::Res => "res",
        Mnemonic::Ret => "ret",
        Mnemonic::Reti => "reti",
        Mnemonic::Rl => "rl",
        Mnemonic::Rlc => "rlc",
        Mnemonic::Rr => "rr",
        Mnemonic::Rrc => "rrc",
        Mnemonic::Rst => "rst",
        Mnemonic::Sbc => "sbc",
        Mnemonic::Scf => "scf",
        Mnemonic::Set => "set",
        Mnemonic::Sla => "sla",
        Mnemonic::Sra => "sra",
        Mnemonic::Srl => "srl",
        Mnemonic::Stop => "stop",
        Mnemonic::Sub => "sub",
        Mnemonic::Swap => "swap",
        Mnemonic::Xor => "xor",
    }
}
