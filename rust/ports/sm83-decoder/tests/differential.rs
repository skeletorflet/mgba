//! Differential tests for the SM83 decoder against `src/sm83/decoder.c`.
//!
//! Every case feeds the same bytes through the C original and the safe Rust port and compares
//! the complete `SM83InstructionInfo` after each byte, the return value of `SM83Decode`, the
//! instruction width from `SM83InstructionLength`, and the full disassembly buffer produced by
//! `SM83Disassemble`.

mod support;

use sm83_decoder::{
    Condition, InstructionInfo, Mnemonic, Register, decode, decode_instruction, decode_into,
    disassemble, disassemble_into, instruction_length,
};
use support::{OracleInfo, check_layout};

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

    fn next_u8(&mut self) -> u8 {
        self.next() as u8
    }

    fn next_u16(&mut self) -> u16 {
        self.next() as u16
    }

    fn range(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }
}

/// A C/Rust decoder pair stepped one byte at a time.
struct Decoder {
    c: OracleInfo,
    r: InstructionInfo,
}

impl Decoder {
    fn new() -> Self {
        check_layout();
        let mut c = OracleInfo::default();
        // SAFETY: `c` is a live, correctly sized mirror of `struct SM83InstructionInfo`.
        unsafe { support::oracle_init(&mut c) };
        Self {
            c,
            r: InstructionInfo::new(),
        }
    }

    /// Decodes one byte on both sides and checks everything `SM83Decode` touches.
    fn feed(&mut self, opcode: u8) -> usize {
        // SAFETY: `self.c` mirrors the C struct and stays valid for the call.
        let c_extra = unsafe { support::oracle_decode(opcode, &mut self.c) };
        let r_extra = decode_into(&mut self.r, opcode);
        check_info(&self.c, &self.r);
        assert_eq!(
            c_extra, r_extra,
            "SM83Decode return value for opcode ${opcode:02X}"
        );
        r_extra
    }

    /// Disassembles the current state with both implementations and compares the whole buffer.
    fn check_disassembly(&self, pc: u16) {
        let (c_buffer, c_total) = support::oracle_disassemble_bytes(&self.c, pc, 64);
        let mut r_buffer = vec![0xAA_u8; 64];
        let r_total = disassemble_into(&self.r, pc, &mut r_buffer);

        assert_eq!(
            usize::try_from(c_total).unwrap(),
            r_total,
            "SM83Disassemble return value at pc ${pc:04X}"
        );
        assert_eq!(c_buffer, r_buffer, "disassembly at pc ${pc:04X}");

        let c_text = &c_buffer[..c_buffer.iter().position(|&byte| byte == 0).unwrap()];
        assert_eq!(
            disassemble(&self.r, pc).as_bytes(),
            c_text,
            "owned disassembly at pc ${pc:04X}"
        );
    }
}

fn c_register(reg: Option<Register>) -> u8 {
    reg.map_or(0, |reg| reg as u8)
}

fn check_info(c: &OracleInfo, r: &InstructionInfo) {
    assert_eq!(c.opcode, r.opcode, "opcode bytes");
    assert_eq!(c.opcode_size, r.opcode_size, "opcode size");
    assert_eq!(c.op1_reg, c_register(r.op1.reg), "op1 register");
    assert_eq!(c.op1_flags, r.op1.flags.0, "op1 flags");
    assert_eq!(c.op1_immediate, r.op1.immediate, "op1 immediate");
    assert_eq!(c.op2_reg, c_register(r.op2.reg), "op2 register");
    assert_eq!(c.op2_flags, r.op2.flags.0, "op2 flags");
    assert_eq!(c.op2_immediate, r.op2.immediate, "op2 immediate");
    assert_eq!(c.mnemonic, u32::from(r.mnemonic as u8), "mnemonic");
    assert_eq!(c.condition, u32::from(r.condition as u8), "condition");
}

fn check_length(opcode: u8) {
    // SAFETY: `SM83InstructionLength` is a pure table lookup.
    let c_length = unsafe { support::oracle_length(opcode) };
    assert_eq!(
        u32::from(instruction_length(opcode)),
        u32::try_from(c_length).unwrap(),
        "instruction length for opcode ${opcode:02X}"
    );
}

const PCS: [u16; 6] = [0x0000, 0x0001, 0x00FF, 0x1234, 0x8000, 0xFFFF];

#[test]
fn base_opcodes_match() {
    for opcode in 0..=0xFF_u8 {
        let mut decoder = Decoder::new();
        let extra = decoder.feed(opcode);
        assert!(
            extra <= 2,
            "opcode ${opcode:02X} claimed {extra} operand bytes"
        );
        check_length(opcode);
        for pc in PCS {
            decoder.check_disassembly(pc);
        }
    }
}

#[test]
fn cb_opcodes_match() {
    for opcode in 0..=0xFF_u8 {
        let mut decoder = Decoder::new();
        assert_eq!(decoder.feed(0xCB), 1);
        decoder.check_disassembly(0x0100);
        assert_eq!(decoder.feed(opcode), 0);
        check_length(opcode);
        for pc in PCS {
            decoder.check_disassembly(pc);
        }
    }
}

#[test]
fn illegal_opcodes_match() {
    // `_sm83Widths` marks exactly these first bytes as zero-length.
    for opcode in [
        0xD3, 0xDB, 0xDD, 0xE3, 0xE4, 0xEB, 0xEC, 0xED, 0xF4, 0xFC, 0xFD,
    ] {
        assert_eq!(instruction_length(opcode), 0);
        let (info, extra) = decode(opcode);
        assert_eq!(info.mnemonic, Mnemonic::Ill);
        assert_eq!(extra, 0);
    }
}

#[test]
fn all_second_bytes_match() {
    for first in 0..=0xFF_u8 {
        for second in 0..=0xFF_u8 {
            let mut decoder = Decoder::new();
            decoder.feed(first);
            decoder.feed(second);
            decoder.check_disassembly(0x2468);
        }
    }
}

#[test]
fn third_bytes_match() {
    const OPERANDS: [u8; 5] = [0x00, 0x01, 0x7F, 0x80, 0xFF];
    for first in 0..=0xFF_u8 {
        for second in OPERANDS {
            for third in OPERANDS {
                let mut decoder = Decoder::new();
                decoder.feed(first);
                decoder.feed(second);
                decoder.feed(third);
                decoder.check_disassembly(0xABCD);
            }
        }
    }
}

#[test]
fn random_instructions_match() {
    let mut rng = Rng::new(0x5EED_5EED_5EED_5EED);
    for _ in 0..8192 {
        let length = rng.range(5) + 1;
        let mut decoder = Decoder::new();
        for _ in 0..length {
            decoder.feed(rng.next_u8());
            decoder.check_disassembly(rng.next_u16());
        }
    }
}

#[test]
fn random_words_match() {
    let mut rng = Rng::new(0xC0FF_EE00_C0FF_EE00);
    for _ in 0..20000 {
        let word = rng.next_u16();
        let mut decoder = Decoder::new();
        for byte in word.to_le_bytes() {
            decoder.feed(byte);
            decoder.check_disassembly(rng.next_u16());
        }
    }
}

#[test]
fn owned_decoders_match() {
    for opcode in 0..=0xFF_u8 {
        let mut c = OracleInfo::default();
        // SAFETY: `c` is the mirrored struct.
        unsafe { support::oracle_init(&mut c) };
        // SAFETY: `c` mirrors the C struct and stays valid for the call.
        let c_extra = unsafe { support::oracle_decode(opcode, &mut c) };
        let (info, extra) = decode(opcode);
        check_info(&c, &info);
        assert_eq!(c_extra, extra);
    }

    // Incomplete instructions are rejected; complete ones match the stepped decoder.
    assert_eq!(decode_instruction(&[]), None);
    assert_eq!(decode_instruction(&[0x01]), None);
    assert_eq!(decode_instruction(&[0x01, 0x34]), None);
    let complete = decode_instruction(&[0x01, 0x34, 0x12]).unwrap();
    assert_eq!(complete.opcode_size, 3);
    // `SM83Decode` appends operand bytes to `op2` whenever `op1` names a register.
    assert_eq!(complete.op2.immediate, 0x1234);
    assert_eq!(decode_instruction(&[0xCB]), None);
    let cb = decode_instruction(&[0xCB, 0x37]).unwrap();
    assert_eq!(cb.mnemonic, Mnemonic::Swap);
    assert_eq!(cb.opcode_size, 2);
}

#[test]
fn relative_targets_match_c_formatting() {
    // `pc + (int8_t) immediate` is an `int` in C, formatted with `%04X`, so a negative target
    // prints as a full 32-bit value.
    let backward = decode_instruction(&[0x18, 0xFE]).unwrap();
    assert_eq!(disassemble(&backward, 0x0000), "jr $FFFFFFFE");
    assert_eq!(disassemble(&backward, 0x0100), "jr $00FE");

    let forward = decode_instruction(&[0x20, 0x7F]).unwrap();
    assert_eq!(forward.condition, Condition::Nz);
    assert_eq!(disassemble(&forward, 0xFFFF), "jr nz, $1007E");

    // A zero displacement leaves every operand field at zero, which the C disassembler
    // treats as "no first operand" and prints the second (empty, immediate) operand instead.
    let zero = decode_instruction(&[0x18, 0x00]).unwrap();
    assert_eq!(disassemble(&zero, 0x1234), "jr, $00");
}

#[test]
fn disassembly_truncates_like_c() {
    let (nop, _) = decode(0x00);

    let mut buffer = [];
    assert_eq!(disassemble_into(&nop, 0, &mut buffer), 0);

    let mut buffer = [0xAA_u8; 1];
    assert_eq!(disassemble_into(&nop, 0, &mut buffer), 0);
    assert_eq!(buffer, [0]);

    let mut buffer = [0xAA_u8; 3];
    assert_eq!(disassemble_into(&nop, 0, &mut buffer), 0);
    assert_eq!(&buffer, b"no\0");

    let mut buffer = [0xAA_u8; 4];
    assert_eq!(disassemble_into(&nop, 0, &mut buffer), 3);
    assert_eq!(&buffer, b"nop\0");

    // Truncation inside a later write stops that write but lets the caller continue.
    let ld_b = decode_instruction(&[0x06, 0x12]).unwrap();
    let mut buffer = [0xAA_u8; 5];
    assert_eq!(disassemble_into(&ld_b, 0, &mut buffer), 4);
    assert_eq!(&buffer, b"ld b\0");
}
