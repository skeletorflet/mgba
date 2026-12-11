#![forbid(unsafe_code)]
//! Rust port of mGBA's ARM/Thumb instruction decoder, from `src/arm/decoder-arm.c`,
//! `src/arm/decoder-thumb.c` and `src/arm/decoder.c`.
//!
//! [`decode_arm`] and [`decode_thumb`] return owned [`InstructionInfo`] values. The C original
//! fills a `struct ARMInstructionInfo` through a table of function pointers; here the table
//! stores indices into two static spec arrays, and the decoder bodies are plain matches. The
//! table layout, the slot precedence and the decoder aliases are transcribed directly from
//! `include/mgba/internal/arm/emitter-arm.h` and `emitter-thumb.h`.
//!
//! The operand union is kept byte-exact: [`Operand`] stores the same four bytes as the C
//! `union ARMOperand`, and the accessors expose each interpretation (`reg`, `shifterOp`,
//! `shifterReg`/`shifterImm`/`psrBits`, `immediate`) with the same aliasing as C. Operands that
//! hold an immediate therefore still report the aliased bytes exactly as the C decoder leaves
//! them.
//!
//! [`combine_thumb`] ports `ARMDecodeThumbCombine`, and [`resolve_memory_access`] ports
//! `ARMResolveMemoryAccess`. The disassembler in `decoder.c` is compiled only with
//! `ENABLE_DEBUGGERS` and is not part of this crate.

mod tables;

/// General-purpose register index of the stack pointer.
pub const ARM_SP: u8 = 13;
/// General-purpose register index of the link register.
pub const ARM_LR: u8 = 14;
/// General-purpose register index of the program counter.
pub const ARM_PC: u8 = 15;
/// Pseudo-register index of the current program status register.
pub const ARM_CPSR: u8 = 16;
/// Pseudo-register index of the saved program status register.
pub const ARM_SPSR: u8 = 17;

/// Mask of the PSR field selector (`ARM_PSR_MASK`).
pub const PSR_MASK: u8 = 0xF;

/// `ARM_OPERAND_REGISTER_1`.
pub const OPERAND_REGISTER_1: i32 = 0x0000_0001;
/// `ARM_OPERAND_IMMEDIATE_1`.
pub const OPERAND_IMMEDIATE_1: i32 = 0x0000_0002;
/// `ARM_OPERAND_MEMORY_1`.
pub const OPERAND_MEMORY_1: i32 = 0x0000_0004;
/// `ARM_OPERAND_AFFECTED_1`.
pub const OPERAND_AFFECTED_1: i32 = 0x0000_0008;
/// `ARM_OPERAND_SHIFT_REGISTER_1`.
pub const OPERAND_SHIFT_REGISTER_1: i32 = 0x0000_0010;
/// `ARM_OPERAND_SHIFT_IMMEDIATE_1`.
pub const OPERAND_SHIFT_IMMEDIATE_1: i32 = 0x0000_0020;

/// `ARM_OPERAND_REGISTER_2`.
pub const OPERAND_REGISTER_2: i32 = 0x0000_0100;
/// `ARM_OPERAND_IMMEDIATE_2`.
pub const OPERAND_IMMEDIATE_2: i32 = 0x0000_0200;
/// `ARM_OPERAND_MEMORY_2`.
pub const OPERAND_MEMORY_2: i32 = 0x0000_0400;
/// `ARM_OPERAND_AFFECTED_2`.
pub const OPERAND_AFFECTED_2: i32 = 0x0000_0800;
/// `ARM_OPERAND_SHIFT_REGISTER_2`.
pub const OPERAND_SHIFT_REGISTER_2: i32 = 0x0000_1000;
/// `ARM_OPERAND_SHIFT_IMMEDIATE_2`.
pub const OPERAND_SHIFT_IMMEDIATE_2: i32 = 0x0000_2000;

/// `ARM_OPERAND_REGISTER_3`.
pub const OPERAND_REGISTER_3: i32 = 0x0001_0000;
/// `ARM_OPERAND_IMMEDIATE_3`.
pub const OPERAND_IMMEDIATE_3: i32 = 0x0002_0000;
/// `ARM_OPERAND_MEMORY_3`.
pub const OPERAND_MEMORY_3: i32 = 0x0004_0000;
/// `ARM_OPERAND_AFFECTED_3`.
pub const OPERAND_AFFECTED_3: i32 = 0x0008_0000;
/// `ARM_OPERAND_SHIFT_REGISTER_3`.
pub const OPERAND_SHIFT_REGISTER_3: i32 = 0x0010_0000;
/// `ARM_OPERAND_SHIFT_IMMEDIATE_3`.
pub const OPERAND_SHIFT_IMMEDIATE_3: i32 = 0x0020_0000;

/// `ARM_OPERAND_REGISTER_4`.
pub const OPERAND_REGISTER_4: i32 = 0x0100_0000;
/// `ARM_OPERAND_IMMEDIATE_4`.
pub const OPERAND_IMMEDIATE_4: i32 = 0x0200_0000;
/// `ARM_OPERAND_MEMORY_4`.
pub const OPERAND_MEMORY_4: i32 = 0x0400_0000;
/// `ARM_OPERAND_AFFECTED_4`.
pub const OPERAND_AFFECTED_4: i32 = 0x0800_0000;
/// `ARM_OPERAND_SHIFT_REGISTER_4`.
pub const OPERAND_SHIFT_REGISTER_4: i32 = 0x1000_0000;
/// `ARM_OPERAND_SHIFT_IMMEDIATE_4`.
pub const OPERAND_SHIFT_IMMEDIATE_4: i32 = 0x2000_0000;

/// `ARM_OPERAND_3`, the third operand's format byte.
pub const OPERAND_3: i32 = 0x00FF_0000;

/// `ARM_MEMORY_REGISTER_BASE`.
pub const MEMORY_REGISTER_BASE: u16 = 0x0001;
/// `ARM_MEMORY_IMMEDIATE_OFFSET`.
pub const MEMORY_IMMEDIATE_OFFSET: u16 = 0x0002;
/// `ARM_MEMORY_REGISTER_OFFSET`.
pub const MEMORY_REGISTER_OFFSET: u16 = 0x0004;
/// `ARM_MEMORY_SHIFTED_OFFSET`.
pub const MEMORY_SHIFTED_OFFSET: u16 = 0x0008;
/// `ARM_MEMORY_PRE_INCREMENT`.
pub const MEMORY_PRE_INCREMENT: u16 = 0x0010;
/// `ARM_MEMORY_POST_INCREMENT`.
pub const MEMORY_POST_INCREMENT: u16 = 0x0020;
/// `ARM_MEMORY_OFFSET_SUBTRACT`.
pub const MEMORY_OFFSET_SUBTRACT: u16 = 0x0040;
/// `ARM_MEMORY_WRITEBACK`.
pub const MEMORY_WRITEBACK: u16 = 0x0080;
/// `ARM_MEMORY_DECREMENT_AFTER`.
pub const MEMORY_DECREMENT_AFTER: u16 = 0x0000;
/// `ARM_MEMORY_INCREMENT_AFTER`.
pub const MEMORY_INCREMENT_AFTER: u16 = 0x0100;
/// `ARM_MEMORY_DECREMENT_BEFORE`.
pub const MEMORY_DECREMENT_BEFORE: u16 = 0x0200;
/// `ARM_MEMORY_INCREMENT_BEFORE`.
pub const MEMORY_INCREMENT_BEFORE: u16 = 0x0300;
/// `ARM_MEMORY_SPSR_SWAP`.
pub const MEMORY_SPSR_SWAP: u16 = 0x0400;
/// `ARM_MEMORY_STORE`.
pub const MEMORY_STORE: u16 = 0x1000;
/// `ARM_MEMORY_LOAD`.
pub const MEMORY_LOAD: u16 = 0x2000;
/// `ARM_MEMORY_SWAP`.
pub const MEMORY_SWAP: u16 = 0x3000;

/// `ARM_ACCESS_WORD`.
pub const ACCESS_WORD: u8 = 4;
/// `ARM_ACCESS_HALFWORD`.
pub const ACCESS_HALFWORD: u8 = 2;
/// `ARM_ACCESS_SIGNED_HALFWORD`.
pub const ACCESS_SIGNED_HALFWORD: u8 = 10;
/// `ARM_ACCESS_BYTE`.
pub const ACCESS_BYTE: u8 = 1;
/// `ARM_ACCESS_SIGNED_BYTE`.
pub const ACCESS_SIGNED_BYTE: u8 = 9;
/// `ARM_ACCESS_TRANSLATED_WORD`.
pub const ACCESS_TRANSLATED_WORD: u8 = 20;
/// `ARM_ACCESS_TRANSLATED_BYTE`.
pub const ACCESS_TRANSLATED_BYTE: u8 = 17;

/// Condition code values, matching `enum ARMCondition`.
pub mod condition {
    /// Equal.
    pub const EQ: u8 = 0x0;
    /// Not equal.
    pub const NE: u8 = 0x1;
    /// Carry set.
    pub const CS: u8 = 0x2;
    /// Carry clear.
    pub const CC: u8 = 0x3;
    /// Minus/negative.
    pub const MI: u8 = 0x4;
    /// Plus/positive.
    pub const PL: u8 = 0x5;
    /// Overflow set.
    pub const VS: u8 = 0x6;
    /// Overflow clear.
    pub const VC: u8 = 0x7;
    /// Unsigned higher.
    pub const HI: u8 = 0x8;
    /// Unsigned lower or same.
    pub const LS: u8 = 0x9;
    /// Signed greater or equal.
    pub const GE: u8 = 0xA;
    /// Signed less than.
    pub const LT: u8 = 0xB;
    /// Signed greater than.
    pub const GT: u8 = 0xC;
    /// Signed less or equal.
    pub const LE: u8 = 0xD;
    /// Always.
    pub const AL: u8 = 0xE;
    /// Never (reserved).
    pub const NV: u8 = 0xF;
}

/// Branch type values, matching `enum ARMBranchType`.
pub mod branch {
    /// Not a branch.
    pub const NONE: u8 = 0;
    /// Direct branch.
    pub const BRANCH: u8 = 1;
    /// Indirect branch.
    pub const INDIRECT: u8 = 2;
    /// Branch with link.
    pub const LINKED: u8 = 4;
}

/// Shifter operation, matching `enum ARMShifterOperation`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Shift {
    /// No shift.
    #[default]
    None = 0,
    /// Logical shift left.
    Lsl = 1,
    /// Logical shift right.
    Lsr = 2,
    /// Arithmetic shift right.
    Asr = 3,
    /// Rotate right.
    Ror = 4,
    /// Rotate right through carry.
    Rrx = 5,
}

impl Shift {
    const fn from_u8(value: u8) -> Self {
        match value {
            1 => Shift::Lsl,
            2 => Shift::Lsr,
            3 => Shift::Asr,
            4 => Shift::Ror,
            5 => Shift::Rrx,
            _ => Shift::None,
        }
    }
}

/// Instruction set, matching `enum ExecutionMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExecutionMode {
    /// 32-bit ARM instructions.
    #[default]
    Arm = 0,
    /// 16-bit Thumb instructions.
    Thumb = 1,
}

/// ARM mnemonic identifiers, matching `enum ARMMnemonic` one for one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Mnemonic {
    /// Illegal instruction.
    #[default]
    Ill = 0,
    /// Add with carry.
    Adc = 1,
    /// Add.
    Add = 2,
    /// Bitwise and.
    And = 3,
    /// Arithmetic shift right.
    Asr = 4,
    /// Branch.
    B = 5,
    /// Bit clear.
    Bic = 6,
    /// Breakpoint.
    Bkpt = 7,
    /// Branch with link.
    Bl = 8,
    /// Branch and exchange.
    Bx = 9,
    /// Compare negative.
    Cmn = 10,
    /// Compare.
    Cmp = 11,
    /// Exclusive or.
    Eor = 12,
    /// Load multiple.
    Ldm = 13,
    /// Load.
    Ldr = 14,
    /// Logical shift left.
    Lsl = 15,
    /// Logical shift right.
    Lsr = 16,
    /// Multiply-accumulate.
    Mla = 17,
    /// Move.
    Mov = 18,
    /// Move from status register.
    Mrs = 19,
    /// Move to status register.
    Msr = 20,
    /// Multiply.
    Mul = 21,
    /// Move not.
    Mvn = 22,
    /// Negate.
    Neg = 23,
    /// Bitwise or.
    Orr = 24,
    /// Rotate right.
    Ror = 25,
    /// Reverse subtract.
    Rsb = 26,
    /// Reverse subtract with carry.
    Rsc = 27,
    /// Subtract with carry.
    Sbc = 28,
    /// Signed multiply-accumulate long.
    Smlal = 29,
    /// Signed multiply long.
    Smull = 30,
    /// Store multiple.
    Stm = 31,
    /// Store.
    Str = 32,
    /// Subtract.
    Sub = 33,
    /// Software interrupt.
    Swi = 34,
    /// Swap.
    Swp = 35,
    /// Test equivalence.
    Teq = 36,
    /// Test.
    Tst = 37,
    /// Unsigned multiply-accumulate long.
    Umlal = 38,
    /// Unsigned multiply long.
    Umull = 39,
}

/// One decoded operand, the byte-exact equivalent of `union ARMOperand`.
///
/// The four bytes are interpreted either as an immediate or as
/// `reg`/`shifterOp`/`shifter` (where `shifter` aliases `shifterReg`, `shifterImm` and
/// `psrBits`). Writing an immediate overwrites all four bytes, matching the C union.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Operand {
    bytes: [u8; 4],
}

impl Operand {
    /// Register index (`reg`), the first byte.
    #[must_use]
    pub const fn reg(self) -> u8 {
        self.bytes[0]
    }

    /// Shifter operation (`shifterOp`), the second byte mapped to [`Shift`].
    ///
    /// Bytes outside the defined range map to [`Shift::None`]; use [`Operand::shifter_op_byte`]
    /// to compare the raw byte.
    #[must_use]
    pub const fn shifter_op(self) -> Shift {
        Shift::from_u8(self.bytes[1])
    }

    /// Raw `shifterOp` byte.
    #[must_use]
    pub const fn shifter_op_byte(self) -> u8 {
        self.bytes[1]
    }

    /// The shared third byte, aliasing `shifterReg`, `shifterImm` and `psrBits`.
    #[must_use]
    pub const fn shifter_byte(self) -> u8 {
        self.bytes[2]
    }

    /// Shifter register index (`shifterReg`).
    #[must_use]
    pub const fn shifter_reg(self) -> u8 {
        self.bytes[2]
    }

    /// Shifter immediate (`shifterImm`).
    #[must_use]
    pub const fn shifter_imm(self) -> u8 {
        self.bytes[2]
    }

    /// PSR field selector (`psrBits`).
    #[must_use]
    pub const fn psr_bits(self) -> u8 {
        self.bytes[2]
    }

    /// Immediate (`immediate`), all four bytes as a native-endian `i32`.
    #[must_use]
    pub const fn immediate(self) -> i32 {
        i32::from_ne_bytes(self.bytes)
    }

    /// The raw operand bytes.
    #[must_use]
    pub const fn bytes(self) -> [u8; 4] {
        self.bytes
    }

    fn set_reg(&mut self, reg: u8) {
        self.bytes[0] = reg;
    }

    fn set_shifter_op(&mut self, op: Shift) {
        self.bytes[1] = op as u8;
    }

    fn set_shifter(&mut self, value: u8) {
        self.bytes[2] = value;
    }

    fn set_immediate(&mut self, value: i32) {
        self.bytes = value.to_ne_bytes();
    }
}

/// A memory access, the byte-exact equivalent of `struct ARMMemoryAccess`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MemoryAccess {
    /// Base register (`baseReg`).
    pub base_reg: u8,
    /// Access width, one of the `ACCESS_*` constants (`width`).
    pub width: u8,
    /// Memory format flags, the `ARM_MEMORY_*` constants (`format`).
    pub format: u16,
    /// Offset operand (`offset`).
    pub offset: Operand,
}

/// A decoded instruction, matching the fields of `struct ARMInstructionInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct InstructionInfo {
    /// The raw opcode.
    pub opcode: u32,
    /// First operand.
    pub op1: Operand,
    /// Second operand.
    pub op2: Operand,
    /// Third operand.
    pub op3: Operand,
    /// Fourth operand.
    pub op4: Operand,
    /// Memory access information.
    pub memory: MemoryAccess,
    /// Operand format, the `ARM_OPERAND_*` flags (`operandFormat`).
    pub operand_format: i32,
    /// Instruction set of the encoding (`execMode`).
    pub exec_mode: ExecutionMode,
    /// Instruction traps (`traps`).
    pub traps: bool,
    /// Instruction writes the CPSR (`affectsCPSR`).
    pub affects_cpsr: bool,
    /// Branch class, the [`branch`] constants (`branchType`).
    pub branch_type: u8,
    /// Condition code, the [`condition`] constants (`condition`).
    pub condition: u8,
    /// Mnemonic identifier.
    pub mnemonic: Mnemonic,
    /// Internal instruction cycles (`iCycles`).
    pub i_cycles: u8,
    /// Continuation cycles (`cCycles`).
    pub c_cycles: u8,
    /// Sequential instruction cycles (`sInstructionCycles`).
    pub s_instruction_cycles: u8,
    /// Non-sequential instruction cycles (`nInstructionCycles`).
    pub n_instruction_cycles: u8,
    /// Sequential data cycles (`sDataCycles`).
    pub s_data_cycles: u16,
    /// Non-sequential data cycles (`nDataCycles`).
    pub n_data_cycles: u16,
}

/// Decodes a 32-bit ARM instruction, mirroring `ARMDecodeARM`.
#[must_use]
pub fn decode_arm(opcode: u32) -> InstructionInfo {
    let mut info = InstructionInfo {
        opcode,
        exec_mode: ExecutionMode::Arm,
        condition: (opcode >> 28) as u8,
        s_instruction_cycles: 1,
        ..InstructionInfo::default()
    };
    let index = (((opcode >> 16) & 0xFF0) | ((opcode >> 4) & 0x00F)) as usize;
    apply_arm(
        tables::ARM_SPECS[tables::ARM_TABLE[index] as usize],
        opcode,
        &mut info,
    );
    info
}

/// Decodes a 16-bit Thumb instruction, mirroring `ARMDecodeThumb`.
#[must_use]
pub fn decode_thumb(opcode: u16) -> InstructionInfo {
    let mut info = InstructionInfo {
        opcode: u32::from(opcode),
        exec_mode: ExecutionMode::Thumb,
        condition: condition::AL,
        s_instruction_cycles: 1,
        ..InstructionInfo::default()
    };
    apply_thumb(
        tables::THUMB_SPECS[tables::THUMB_TABLE[usize::from(opcode >> 6)] as usize],
        opcode,
        &mut info,
    );
    info
}

/// Combines the two halves of a Thumb `BL` pair, mirroring `ARMDecodeThumbCombine`.
///
/// The C function writes only a subset of the output fields; the remaining fields of the
/// returned value are zero (the C callers leave the output struct uninitialized, so those fields
/// are unspecified there).
#[must_use]
pub fn combine_thumb(info1: &InstructionInfo, info2: &InstructionInfo) -> Option<InstructionInfo> {
    if info1.exec_mode != ExecutionMode::Thumb || info1.mnemonic != Mnemonic::Bl {
        return None;
    }
    if info2.exec_mode != ExecutionMode::Thumb || info2.mnemonic != Mnemonic::Bl {
        return None;
    }
    if info1.op1.reg() != ARM_LR || info1.op2.reg() != ARM_PC {
        return None;
    }
    if info2.op1.reg() != ARM_PC || info2.op2.reg() != ARM_LR {
        return None;
    }

    let mut out = InstructionInfo {
        exec_mode: ExecutionMode::Thumb,
        mnemonic: Mnemonic::Bl,
        branch_type: branch::LINKED,
        condition: condition::AL,
        s_instruction_cycles: 2,
        operand_format: OPERAND_IMMEDIATE_1,
        ..InstructionInfo::default()
    };
    out.op1
        .set_immediate(info1.op3.immediate() | info2.op3.immediate());
    Some(out)
}

/// Resolves the memory address of a decoded instruction, mirroring `ARMResolveMemoryAccess`.
///
/// `gprs` mirrors `struct ARMRegisterFile::gprs`, `carry` mirrors the CPSR `C` bit read for
/// `RRX`, and `pc` is the `pc` argument of the C function.
#[must_use]
pub fn resolve_memory_access(
    info: &InstructionInfo,
    gprs: &[i32; 16],
    carry: bool,
    pc: u32,
) -> u32 {
    let mut address = 0u32;
    let mut offset = 0i32;
    if info.memory.format & MEMORY_REGISTER_BASE != 0 {
        if info.memory.base_reg == ARM_PC && info.memory.format & MEMORY_IMMEDIATE_OFFSET != 0 {
            address = pc;
        } else {
            address = gprs[usize::from(info.memory.base_reg)] as u32;
        }
    }
    if info.memory.format & MEMORY_POST_INCREMENT != 0 {
        return address;
    }
    if info.memory.format & MEMORY_IMMEDIATE_OFFSET != 0 {
        offset = info.memory.offset.immediate();
    } else if info.memory.format & MEMORY_REGISTER_OFFSET != 0 {
        let reg = usize::from(info.memory.offset.reg());
        offset = if reg == usize::from(ARM_PC) {
            pc as i32
        } else {
            gprs[reg]
        };
    }
    if info.memory.format & MEMORY_SHIFTED_OFFSET != 0 {
        let shift_size = u32::from(info.memory.offset.shifter_imm());
        offset = match info.memory.offset.shifter_op() {
            Shift::Lsl => offset.wrapping_shl(shift_size),
            Shift::Lsr => (offset as u32).wrapping_shr(shift_size) as i32,
            Shift::Asr => offset.wrapping_shr(shift_size),
            Shift::Ror => ror(offset as u32, shift_size) as i32,
            Shift::Rrx => ((u32::from(carry) << 31) | (offset as u32).wrapping_shr(1)) as i32,
            Shift::None => offset,
        };
    }
    let delta = if info.memory.format & MEMORY_OFFSET_SUBTRACT != 0 {
        offset.wrapping_neg()
    } else {
        offset
    };
    address.wrapping_add(delta as u32)
}

/// The C `ROR` macro from `mgba-util/common.h`.
#[must_use]
fn ror(value: u32, rotate: u32) -> u32 {
    value.wrapping_shr(rotate) | value.wrapping_shl(rotate.wrapping_neg())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShiftForm {
    Lsl,
    Lsr,
    Asr,
    Ror,
    Imm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cycles {
    Load,
    Store,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AddrDecode {
    Mode2(ShiftForm),
    Mode3Reg,
    Mode3Imm,
}

#[derive(Clone, Copy)]
pub(crate) enum ArmKind {
    None,
    Trap {
        mnemonic: Mnemonic,
    },
    Alu {
        mnemonic: Mnemonic,
        set_flags: bool,
        shift: ShiftForm,
        other_affected: bool,
        skipped: u8,
    },
    Multiply {
        mnemonic: Mnemonic,
        set_flags: bool,
        accumulate: bool,
    },
    LongMultiply {
        mnemonic: Mnemonic,
        set_flags: bool,
    },
    LoadStore {
        mnemonic: Mnemonic,
        width: u8,
        store: bool,
        format: u16,
        decode: AddrDecode,
        cycles: Cycles,
    },
    LoadStoreMultiple {
        mnemonic: Mnemonic,
        format: u16,
        direction: u16,
    },
    Swap {
        width: u8,
    },
    Branch {
        linked: bool,
    },
    Bx,
    Msr {
        spsr: bool,
        immediate: bool,
    },
    Mrs {
        spsr: bool,
    },
    Swi,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Base {
    Dynamic,
    Sp,
}

#[derive(Clone, Copy)]
pub(crate) enum ThumbKind {
    Imm5Data {
        mnemonic: Mnemonic,
    },
    Imm5Mem {
        mnemonic: Mnemonic,
        load: bool,
        width: u8,
    },
    DataForm1 {
        mnemonic: Mnemonic,
    },
    DataForm2 {
        mnemonic: Mnemonic,
    },
    DataForm3 {
        mnemonic: Mnemonic,
        affected: bool,
    },
    DataForm5 {
        mnemonic: Mnemonic,
        affected: bool,
    },
    High {
        mnemonic: Mnemonic,
        affected: bool,
        cpsr: bool,
        h1: u8,
        h2: u8,
    },
    Bx,
    ImmRegMem {
        mnemonic: Mnemonic,
        load: bool,
        base: u8,
    },
    ImmRegData {
        mnemonic: Mnemonic,
        reg: u8,
    },
    LoadStoreReg {
        mnemonic: Mnemonic,
        load: bool,
        width: u8,
    },
    Lsm {
        mnemonic: Mnemonic,
        load: bool,
        base: Base,
        direction: u16,
        additional: u16,
    },
    CondBranch {
        condition: u8,
    },
    SpModify {
        mnemonic: Mnemonic,
    },
    Trap {
        mnemonic: Mnemonic,
    },
    Branch,
    Bl1,
    Bl2,
    Swi,
}

fn apply_arm(kind: ArmKind, opcode: u32, info: &mut InstructionInfo) {
    match kind {
        ArmKind::None => {}
        ArmKind::Trap { mnemonic } => {
            info.mnemonic = mnemonic;
            info.operand_format = 0;
            info.traps = true;
        }
        ArmKind::Alu {
            mnemonic,
            set_flags,
            shift,
            other_affected,
            skipped,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 12) & 0xF) as u8);
            info.op2.set_reg(((opcode >> 16) & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1
                | if other_affected {
                    OPERAND_AFFECTED_1
                } else {
                    0
                }
                | OPERAND_REGISTER_2;
            info.affects_cpsr = set_flags;
            match shift {
                ShiftForm::Lsl => addr_mode_1_shift(info, opcode, Shift::Lsl),
                ShiftForm::Lsr => addr_mode_1_shift(info, opcode, Shift::Lsr),
                ShiftForm::Asr => addr_mode_1_shift(info, opcode, Shift::Asr),
                ShiftForm::Ror => addr_mode_1_shift(info, opcode, Shift::Ror),
                ShiftForm::Imm => addr_mode_1_immediate(info, opcode),
            }
            match skipped {
                1 => {
                    info.op1 = info.op2;
                    info.op2 = info.op3;
                    info.operand_format >>= 8;
                }
                2 => {
                    info.op2 = info.op3;
                    info.operand_format |= info.operand_format >> 8;
                    info.operand_format &= !OPERAND_3;
                }
                _ => {}
            }
            if info.op1.reg() == ARM_PC && other_affected {
                info.branch_type = branch::INDIRECT;
            }
        }
        ArmKind::Multiply {
            mnemonic,
            set_flags,
            accumulate,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 16) & 0xF) as u8);
            info.op2.set_reg((opcode & 0xF) as u8);
            info.op3.set_reg(((opcode >> 8) & 0xF) as u8);
            info.op4.set_reg(((opcode >> 12) & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1
                | OPERAND_AFFECTED_1
                | OPERAND_REGISTER_2
                | OPERAND_REGISTER_3
                | if accumulate { OPERAND_REGISTER_4 } else { 0 };
            info.affects_cpsr = set_flags;
            if info.op1.reg() == ARM_PC {
                info.branch_type = branch::INDIRECT;
            }
        }
        ArmKind::LongMultiply {
            mnemonic,
            set_flags,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 12) & 0xF) as u8);
            info.op2.set_reg(((opcode >> 16) & 0xF) as u8);
            info.op3.set_reg((opcode & 0xF) as u8);
            info.op4.set_reg(((opcode >> 8) & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1
                | OPERAND_AFFECTED_1
                | OPERAND_REGISTER_2
                | OPERAND_AFFECTED_2
                | OPERAND_REGISTER_3
                | OPERAND_REGISTER_4;
            info.affects_cpsr = set_flags;
            if info.op1.reg() == ARM_PC {
                info.branch_type = branch::INDIRECT;
            }
        }
        ArmKind::LoadStore {
            mnemonic,
            width,
            store,
            format,
            decode,
            cycles,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 12) & 0xF) as u8);
            info.memory.base_reg = ((opcode >> 16) & 0xF) as u8;
            info.memory.width = width;
            info.operand_format = OPERAND_REGISTER_1
                | if store {
                    OPERAND_AFFECTED_2
                } else {
                    OPERAND_AFFECTED_1
                }
                | OPERAND_MEMORY_2;
            info.memory.format = MEMORY_REGISTER_BASE | format;
            match decode {
                AddrDecode::Mode2(ShiftForm::Imm) => addr_mode_2_immediate(info, opcode),
                AddrDecode::Mode2(ShiftForm::Lsl) => {
                    addr_mode_2_shift(info, opcode, Shift::Lsl);
                }
                AddrDecode::Mode2(ShiftForm::Lsr) => {
                    addr_mode_2_shift(info, opcode, Shift::Lsr);
                }
                AddrDecode::Mode2(ShiftForm::Asr) => {
                    addr_mode_2_shift(info, opcode, Shift::Asr);
                }
                AddrDecode::Mode2(ShiftForm::Ror) => {
                    addr_mode_2_shift(info, opcode, Shift::Ror);
                }
                AddrDecode::Mode3Reg => {
                    info.memory.format |= MEMORY_REGISTER_OFFSET;
                    info.memory.offset.set_reg((opcode & 0xF) as u8);
                }
                AddrDecode::Mode3Imm => {
                    info.memory.format |= MEMORY_IMMEDIATE_OFFSET;
                    info.memory
                        .offset
                        .set_immediate(((opcode & 0xF) | ((opcode & 0xF00) >> 4)) as i32);
                }
            }
            if info.op1.reg() == ARM_PC && !store {
                info.branch_type = branch::INDIRECT;
            }
            if (info.memory.format & (MEMORY_WRITEBACK | MEMORY_REGISTER_OFFSET))
                == (MEMORY_WRITEBACK | MEMORY_REGISTER_OFFSET)
                && info.memory.offset.reg() == ARM_PC
            {
                info.branch_type = branch::INDIRECT;
            }
            apply_cycles(cycles, info);
        }
        ArmKind::LoadStoreMultiple {
            mnemonic,
            format,
            direction,
        } => {
            info.mnemonic = mnemonic;
            info.memory.base_reg = ((opcode >> 16) & 0xF) as u8;
            info.op1.set_immediate((opcode & 0xFFFF) as i32);
            if info.op1.immediate() & (1 << ARM_PC) != 0 {
                info.branch_type = branch::INDIRECT;
            }
            info.operand_format = OPERAND_MEMORY_1;
            info.memory.format = MEMORY_REGISTER_BASE | format | direction;
        }
        ArmKind::Swap { width } => {
            info.mnemonic = Mnemonic::Swp;
            info.memory.base_reg = ((opcode >> 16) & 0xF) as u8;
            info.op1.set_reg(((opcode >> 12) & 0xF) as u8);
            info.op2.set_reg((opcode & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1
                | OPERAND_AFFECTED_1
                | OPERAND_REGISTER_2
                | OPERAND_MEMORY_3
                | OPERAND_AFFECTED_3;
            info.memory.format = MEMORY_REGISTER_BASE | MEMORY_SWAP;
            info.memory.width = width;
        }
        ArmKind::Branch { linked } => {
            info.mnemonic = if linked { Mnemonic::Bl } else { Mnemonic::B };
            let offset = opcode.wrapping_shl(8) as i32;
            info.op1.set_immediate(offset >> 6);
            info.operand_format = OPERAND_IMMEDIATE_1;
            info.branch_type = if linked {
                branch::LINKED
            } else {
                branch::BRANCH
            };
        }
        ArmKind::Bx => {
            info.mnemonic = Mnemonic::Bx;
            info.op1.set_reg((opcode & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1;
            info.branch_type = branch::INDIRECT;
        }
        ArmKind::Msr { spsr, immediate } => {
            info.mnemonic = Mnemonic::Msr;
            info.affects_cpsr = !spsr;
            info.op1.set_reg(if spsr { ARM_SPSR } else { ARM_CPSR });
            info.op1.set_shifter(((opcode >> 16) & 0xF) as u8);
            if immediate {
                let rotate = (opcode & 0x0000_0F00) >> 7;
                let operand = ror(opcode & 0x0000_00FF, rotate) as i32;
                info.op2.set_immediate(operand);
                info.operand_format = OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_IMMEDIATE_2;
            } else {
                info.op2.set_reg((opcode & 0xF) as u8);
                info.operand_format = OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2;
            }
        }
        ArmKind::Mrs { spsr } => {
            info.mnemonic = Mnemonic::Mrs;
            if !spsr {
                info.affects_cpsr = true;
            }
            info.op1.set_reg(((opcode >> 12) & 0xF) as u8);
            info.op2.set_reg(if spsr { ARM_SPSR } else { ARM_CPSR });
            info.op2.set_shifter(0);
            info.operand_format = OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2;
        }
        ArmKind::Swi => {
            info.mnemonic = Mnemonic::Swi;
            info.op1.set_immediate((opcode & 0x00FF_FFFF) as i32);
            info.operand_format = OPERAND_IMMEDIATE_1;
            info.traps = true;
        }
    }
}

fn addr_mode_1_shift(info: &mut InstructionInfo, opcode: u32, op: Shift) {
    info.op3.set_reg((opcode & 0xF) as u8);
    info.op3.set_shifter_op(op);
    info.operand_format |= OPERAND_REGISTER_3;
    if opcode & 0x10 != 0 {
        info.op3.set_shifter(((opcode >> 8) & 0xF) as u8);
        info.i_cycles += 1;
        info.operand_format |= OPERAND_SHIFT_REGISTER_3;
    } else {
        info.op3.set_shifter(((opcode >> 7) & 0x1F) as u8);
        if info.op3.shifter_imm() == 0 && matches!(op, Shift::Lsr | Shift::Asr) {
            info.op3.set_shifter(32);
        }
        info.operand_format |= OPERAND_SHIFT_IMMEDIATE_3;
    }
    match op {
        Shift::Lsl
            if info.operand_format & OPERAND_SHIFT_IMMEDIATE_3 != 0
                && info.op3.shifter_imm() == 0 =>
        {
            info.operand_format &= !OPERAND_SHIFT_IMMEDIATE_3;
            info.op3.set_shifter_op(Shift::None);
        }
        Shift::Ror
            if info.operand_format & OPERAND_SHIFT_IMMEDIATE_3 != 0
                && info.op3.shifter_imm() == 0 =>
        {
            info.op3.set_shifter_op(Shift::Rrx);
        }
        _ => {}
    }
}

fn addr_mode_1_immediate(info: &mut InstructionInfo, opcode: u32) {
    let rotate = (opcode & 0x0000_0F00) >> 7;
    let immediate = opcode & 0x0000_00FF;
    info.op3.set_immediate(ror(immediate, rotate) as i32);
    info.operand_format |= OPERAND_IMMEDIATE_3;
}

fn addr_mode_2_shift(info: &mut InstructionInfo, opcode: u32, op: Shift) {
    info.memory.format |= MEMORY_REGISTER_OFFSET | MEMORY_SHIFTED_OFFSET;
    info.memory.offset.set_shifter_op(op);
    info.memory.offset.set_shifter(((opcode >> 7) & 0x1F) as u8);
    info.memory.offset.set_reg((opcode & 0xF) as u8);
    match op {
        Shift::Lsl => {
            if info.memory.offset.shifter_imm() == 0 {
                info.memory.format &= !MEMORY_SHIFTED_OFFSET;
                info.memory.offset.set_shifter_op(Shift::None);
            }
        }
        Shift::Lsr | Shift::Asr => {
            if info.memory.offset.shifter_imm() == 0 {
                info.memory.offset.set_shifter(32);
            }
        }
        Shift::Ror if info.memory.offset.shifter_imm() == 0 => {
            info.memory.offset.set_shifter_op(Shift::Rrx);
        }
        _ => {}
    }
}

fn addr_mode_2_immediate(info: &mut InstructionInfo, opcode: u32) {
    info.memory.format |= MEMORY_IMMEDIATE_OFFSET;
    info.memory
        .offset
        .set_immediate((opcode & 0x0000_0FFF) as i32);
}

fn apply_cycles(cycles: Cycles, info: &mut InstructionInfo) {
    match cycles {
        Cycles::Load => {
            info.i_cycles = 1;
            info.n_data_cycles = 1;
        }
        Cycles::Store => {
            info.s_instruction_cycles = 0;
            info.n_instruction_cycles = 1;
            info.n_data_cycles = 1;
        }
    }
}

fn apply_thumb(kind: ThumbKind, opcode: u16, info: &mut InstructionInfo) {
    match kind {
        ThumbKind::Imm5Data { mnemonic } => {
            info.mnemonic = mnemonic;
            info.op3.set_immediate(((opcode >> 6) & 0x001F) as i32);
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.op2.set_reg(((opcode >> 3) & 0x0007) as u8);
            info.affects_cpsr = true;
            info.operand_format =
                OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2 | OPERAND_IMMEDIATE_3;
        }
        ThumbKind::Imm5Mem {
            mnemonic,
            load,
            width,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.memory.base_reg = ((opcode >> 3) & 0x0007) as u8;
            info.memory
                .offset
                .set_immediate(i32::from(((opcode >> 6) & 0x001F) * u16::from(width)));
            info.memory.width = width;
            info.operand_format = OPERAND_REGISTER_1
                | if load {
                    OPERAND_AFFECTED_1
                } else {
                    OPERAND_AFFECTED_2
                }
                | OPERAND_MEMORY_2;
            info.memory.format = MEMORY_REGISTER_BASE
                | MEMORY_IMMEDIATE_OFFSET
                | if load { MEMORY_LOAD } else { MEMORY_STORE };
            apply_cycles(if load { Cycles::Load } else { Cycles::Store }, info);
        }
        ThumbKind::DataForm1 { mnemonic } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.op2.set_reg(((opcode >> 3) & 0x0007) as u8);
            info.op3.set_reg(((opcode >> 6) & 0x0007) as u8);
            info.affects_cpsr = true;
            info.operand_format =
                OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2 | OPERAND_REGISTER_3;
        }
        ThumbKind::DataForm2 { mnemonic } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.op2.set_reg(((opcode >> 3) & 0x0007) as u8);
            info.op3.set_immediate(((opcode >> 6) & 0x0007) as i32);
            info.affects_cpsr = true;
            info.operand_format =
                OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2 | OPERAND_IMMEDIATE_3;
        }
        ThumbKind::DataForm3 { mnemonic, affected } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 8) & 0x0007) as u8);
            info.op2.set_immediate((opcode & 0x00FF) as i32);
            info.affects_cpsr = true;
            info.operand_format = OPERAND_REGISTER_1
                | if affected { OPERAND_AFFECTED_1 } else { 0 }
                | OPERAND_IMMEDIATE_2;
        }
        ThumbKind::DataForm5 { mnemonic, affected } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.op2.set_reg(((opcode >> 3) & 0x0007) as u8);
            info.affects_cpsr = true;
            info.operand_format = OPERAND_REGISTER_1
                | if affected { OPERAND_AFFECTED_1 } else { 0 }
                | OPERAND_REGISTER_2;
        }
        ThumbKind::High {
            mnemonic,
            affected,
            cpsr,
            h1,
            h2,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode & 0x0007) | u16::from(h1)) as u8);
            info.op2
                .set_reg((((opcode >> 3) & 0x0007) | u16::from(h2)) as u8);
            if info.op1.reg() == ARM_PC {
                info.branch_type = branch::INDIRECT;
            }
            info.affects_cpsr = cpsr;
            info.operand_format = OPERAND_REGISTER_1
                | if affected { OPERAND_AFFECTED_1 } else { 0 }
                | OPERAND_REGISTER_2;
        }
        ThumbKind::Bx => {
            info.mnemonic = Mnemonic::Bx;
            info.op1.set_reg(((opcode >> 3) & 0xF) as u8);
            info.operand_format = OPERAND_REGISTER_1;
            info.branch_type = branch::INDIRECT;
        }
        ThumbKind::ImmRegMem {
            mnemonic,
            load,
            base,
        } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 8) & 0x0007) as u8);
            info.memory.base_reg = base;
            info.memory
                .offset
                .set_immediate(i32::from(opcode & 0x00FF) << 2);
            info.memory.width = ACCESS_WORD;
            info.operand_format = OPERAND_REGISTER_1
                | if load {
                    OPERAND_AFFECTED_1
                } else {
                    OPERAND_AFFECTED_2
                }
                | OPERAND_MEMORY_2;
            info.memory.format = MEMORY_REGISTER_BASE
                | MEMORY_IMMEDIATE_OFFSET
                | if load { MEMORY_LOAD } else { MEMORY_STORE };
            apply_cycles(if load { Cycles::Load } else { Cycles::Store }, info);
        }
        ThumbKind::ImmRegData { mnemonic, reg } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(((opcode >> 8) & 0x0007) as u8);
            info.op2.set_reg(reg);
            info.op3.set_immediate(i32::from(opcode & 0x00FF) << 2);
            info.operand_format =
                OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2 | OPERAND_IMMEDIATE_3;
        }
        ThumbKind::LoadStoreReg {
            mnemonic,
            load,
            width,
        } => {
            info.mnemonic = mnemonic;
            info.memory.offset.set_reg(((opcode >> 6) & 0x0007) as u8);
            info.op1.set_reg((opcode & 0x0007) as u8);
            info.memory.base_reg = ((opcode >> 3) & 0x0007) as u8;
            info.memory.width = width;
            info.operand_format = OPERAND_REGISTER_1
                | if load {
                    OPERAND_AFFECTED_1
                } else {
                    OPERAND_AFFECTED_2
                }
                | OPERAND_MEMORY_2;
            info.memory.format = MEMORY_REGISTER_BASE
                | MEMORY_REGISTER_OFFSET
                | if load { MEMORY_LOAD } else { MEMORY_STORE };
            apply_cycles(if load { Cycles::Load } else { Cycles::Store }, info);
        }
        ThumbKind::Lsm {
            mnemonic,
            load,
            base,
            direction,
            additional,
        } => {
            info.mnemonic = mnemonic;
            info.memory.base_reg = match base {
                Base::Dynamic => ((opcode >> 8) & 0x0007) as u8,
                Base::Sp => ARM_SP,
            };
            info.op1
                .set_immediate(i32::from(opcode & 0x00FF) | i32::from(additional));
            if info.op1.immediate() & (1 << ARM_PC) != 0 {
                info.branch_type = branch::INDIRECT;
            }
            info.operand_format = OPERAND_MEMORY_1 | OPERAND_AFFECTED_1;
            info.memory.format = MEMORY_REGISTER_BASE
                | MEMORY_WRITEBACK
                | if load { MEMORY_LOAD } else { MEMORY_STORE }
                | direction;
        }
        ThumbKind::CondBranch { condition } => {
            info.mnemonic = Mnemonic::B;
            let immediate = opcode as u8 as i8;
            info.op1.set_immediate(i32::from(immediate) << 1);
            info.branch_type = branch::BRANCH;
            info.condition = condition;
            info.operand_format = OPERAND_IMMEDIATE_1;
        }
        ThumbKind::SpModify { mnemonic } => {
            info.mnemonic = mnemonic;
            info.op1.set_reg(ARM_SP);
            info.op2.set_immediate(i32::from(opcode & 0x007F) << 2);
            info.operand_format = OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_IMMEDIATE_2;
        }
        ThumbKind::Trap { mnemonic } => {
            info.mnemonic = mnemonic;
            info.operand_format = 0;
            info.traps = true;
        }
        ThumbKind::Branch => {
            info.mnemonic = Mnemonic::B;
            let immediate = ((opcode & 0x07FF) << 5) as i16;
            info.op1.set_immediate(i32::from(immediate) >> 4);
            info.operand_format = OPERAND_IMMEDIATE_1;
            info.branch_type = branch::BRANCH;
        }
        ThumbKind::Bl1 => {
            info.mnemonic = Mnemonic::Bl;
            let immediate = ((opcode & 0x07FF) << 5) as i16;
            info.op1.set_reg(ARM_LR);
            info.op2.set_reg(ARM_PC);
            info.op3.set_immediate(i32::from(immediate) << 7);
            info.operand_format = OPERAND_REGISTER_1
                | OPERAND_AFFECTED_1
                | OPERAND_REGISTER_2
                | OPERAND_AFFECTED_2
                | OPERAND_IMMEDIATE_3;
        }
        ThumbKind::Bl2 => {
            info.mnemonic = Mnemonic::Bl;
            info.op1.set_reg(ARM_PC);
            info.op2.set_reg(ARM_LR);
            info.op3.set_immediate(i32::from(opcode & 0x07FF) << 1);
            info.operand_format =
                OPERAND_REGISTER_1 | OPERAND_AFFECTED_1 | OPERAND_REGISTER_2 | OPERAND_IMMEDIATE_3;
            info.branch_type = branch::LINKED;
        }
        ThumbKind::Swi => {
            info.mnemonic = Mnemonic::Swi;
            info.op1.set_immediate(i32::from(opcode & 0x00FF));
            info.operand_format = OPERAND_IMMEDIATE_1;
            info.traps = true;
        }
    }
}
