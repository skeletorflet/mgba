//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! [`OracleInfo`] is a `repr(C)` mirror of `struct SM83InstructionInfo`; the tests assert its
//! size against `oracle_info_size()` before relying on it.

#![allow(dead_code)]

use std::mem::size_of;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OracleInfo {
    pub opcode: [u8; 3],
    pub opcode_size: u8,
    pub op1_reg: u8,
    pub op1_flags: u8,
    pub op1_immediate: u16,
    pub op2_reg: u8,
    pub op2_flags: u8,
    pub op2_immediate: u16,
    pub mnemonic: u32,
    pub condition: u32,
}

unsafe extern "C" {
    fn oracle_info_size() -> usize;
    pub fn oracle_init(info: *mut OracleInfo);
    pub fn oracle_decode(opcode: u8, info: *mut OracleInfo) -> usize;
    pub fn oracle_disassemble(info: *const OracleInfo, pc: u16, buffer: *mut u8, blen: i32) -> i32;
    pub fn oracle_length(opcode: u8) -> i32;
}

/// Verifies that the Rust mirror and the C struct have identical layout.
pub fn check_layout() {
    assert_eq!(
        unsafe { oracle_info_size() },
        size_of::<OracleInfo>(),
        "OracleInfo must mirror struct SM83InstructionInfo"
    );
}

/// Runs the C disassembler into a fresh buffer pre-filled with `0xAA`.
pub fn oracle_disassemble_bytes(info: &OracleInfo, pc: u16, blen: usize) -> (Vec<u8>, i32) {
    let mut buffer = vec![0xAAu8; blen];
    let total = unsafe { oracle_disassemble(info, pc, buffer.as_mut_ptr(), blen as i32) };
    (buffer, total)
}
