//! Differential tests for the ARM and Thumb instruction ports against `isa-arm.c`/`isa-thumb.c`.
//!
//! Each case seeds the C oracle and the safe Rust CPU with the same registers, banked registers,
//! PSRs, prefetch slots, modes, cycles and memory, executes one instruction through the real C
//! dispatch table and through the Rust port, then compares the complete CPU state, the ordered
//! memory/interrupt/coprocessor callback log and the memory bytes writes touch.

mod support;

use arm_core::{ARM_PC, ExecutionMode, PrivilegeMode, Psr};
use support::{Fixture, MEM_SIZE};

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

    fn next_i32(&mut self) -> i32 {
        self.next() as i32
    }
}

const MODES: [i32; 7] = [0x10, 0x11, 0x12, 0x13, 0x17, 0x1B, 0x1F];

fn seed_memory(fixture: &Fixture, rng: &mut Rng) {
    let data: Vec<u8> = (0..MEM_SIZE).map(|_| rng.next() as u8).collect();
    fixture.write_memory(0, &data);
}

fn seed_cpu(fixture: &mut Fixture, rng: &mut Rng, mode: ExecutionMode, cpsr: u32) {
    for index in 0..16 {
        let value = rng.next_i32();
        fixture.oracle.set_gpr(index as i32, value);
        fixture.cpu.core.state.regs.gprs[index] = value;
    }
    for bank in 0..6 {
        for register in 0..7 {
            let value = rng.next_i32();
            fixture
                .oracle
                .set_banked_register(bank as i32, register as i32, value);
            fixture.cpu.core.state.banked_registers[bank][register] = value;
        }
        let spsr = rng.next();
        fixture.oracle.set_banked_spsr(bank as i32, spsr as i32);
        fixture.cpu.core.state.banked_spsrs[bank] = spsr as i32;
    }
    fixture.oracle.set_cpsr(cpsr);
    fixture.cpu.core.state.regs.cpsr = Psr::from_packed(cpsr);
    let spsr = rng.next();
    fixture.oracle.set_spsr(spsr);
    fixture.cpu.core.state.regs.spsr = Psr::from_packed(spsr);

    let cycles = (rng.next() & 0xFFFF) as i32;
    fixture.oracle.set_cycles(cycles);
    fixture.cpu.core.state.cycles = cycles;
    let next_event = (rng.next() & 0xFFFF) as i32;
    fixture.oracle.set_next_event(next_event);
    fixture.cpu.core.state.next_event = next_event;
    let halted = (rng.next() & 1) as i32;
    fixture.oracle.set_halted(halted);
    fixture.cpu.core.state.halted = halted;

    let privilege = MODES[(rng.next() % MODES.len() as u32) as usize];
    fixture.oracle.set_privilege_mode_field(privilege);
    fixture.cpu.core.state.privilege_mode = PrivilegeMode(privilege);

    fixture.oracle.set_execution_mode(mode as i32);
    fixture.cpu.core.state.execution_mode = mode;
}

fn set_prefetch(fixture: &mut Fixture, first: u32, second: u32) {
    fixture.oracle.set_prefetch(first, second);
    fixture.cpu.core.state.prefetch = [first, second];
}

/// Pins the execution mode before injecting a fixed-width opcode, so a previous instruction that
/// switched to Thumb cannot make the C core index the 16-bit table with a 32-bit word.
fn force_mode(fixture: &mut Fixture, mode: ExecutionMode) {
    fixture.oracle.set_execution_mode(mode as i32);
    fixture.cpu.core.state.execution_mode = mode;
}

/// The opcode stream generator used by the random-stream tests: 32-bit ARM words, 16-bit Thumb
/// halfwords, always valid for the execution mode the CPU is currently in.
fn random_opcode(fixture: &Fixture, rng: &mut Rng) -> u32 {
    match fixture.cpu.core.state.execution_mode {
        ExecutionMode::Arm => {
            let mut opcode = rng.next();
            // Bias towards AL so most instructions execute instead of being skipped; keep a
            // quarter of the samples for the condition-code path.
            if rng.next() & 3 != 0 {
                opcode = (opcode & 0x0FFF_FFFF) | 0xE000_0000;
            }
            opcode
        }
        ExecutionMode::Thumb => rng.next() & 0xFFFF,
    }
}

#[test]
fn arm_condition_codes_match() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x1234_5678);
    seed_memory(&fixture, &mut rng);

    // MOV r0, r0 with every condition and every flag nibble; only the condition and cycle
    // accounting can differ.
    for condition in 0..16u32 {
        for flags in 0..16u32 {
            let cpsr = (flags << 28) | 0x10;
            seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);
            let opcode = (condition << 28) | 0x01A0_0000; // MOV r0, r0
            set_prefetch(&mut fixture, opcode, rng.next());
            fixture.step();
        }
    }
}

#[test]
fn arm_every_dispatch_cell_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xDEAD_BEEF);
    seed_memory(&fixture, &mut rng);

    for block in 0..256u32 {
        for index in 0..16u32 {
            for _variant in 0..2 {
                let cpsr = rng.next() | 0x10;
                seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);
                let mut opcode = rng.next();
                opcode &= !0x0FF0_0000;
                opcode |= block << 20;
                opcode &= !0x00F0;
                opcode |= index << 4;
                set_prefetch(&mut fixture, opcode, rng.next());
                fixture.step();
            }
        }
    }
    fixture.assert_memory();
}

#[test]
fn thumb_every_dispatch_cell_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x0BAD_F00D);
    seed_memory(&fixture, &mut rng);

    for cell in 0..1024u32 {
        for _variant in 0..4 {
            let cpsr = rng.next() | 0x10;
            seed_cpu(&mut fixture, &mut rng, ExecutionMode::Thumb, cpsr);
            let opcode = (cell << 6) | (rng.next() & 0x3F);
            set_prefetch(&mut fixture, opcode, rng.next() & 0xFFFF);
            fixture.step();
        }
    }
    fixture.assert_memory();
}

#[test]
fn thumb_every_opcode_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xFEED_FACE);
    seed_memory(&fixture, &mut rng);
    let cpsr = rng.next() | 0x10;
    seed_cpu(&mut fixture, &mut rng, ExecutionMode::Thumb, cpsr);

    for opcode in 0..0x1_0000u32 {
        set_prefetch(&mut fixture, opcode, rng.next() & 0xFFFF);
        fixture.step();
        if opcode & 0xFFF == 0 {
            // Vary the CPU state so banked-register and flag paths see fresh values.
            let cpsr = rng.next() | 0x10;
            let mode = fixture.cpu.core.state.execution_mode;
            if mode == ExecutionMode::Thumb {
                let gprs: [i32; 16] = std::array::from_fn(|_| rng.next_i32());
                for (index, value) in gprs.iter().enumerate() {
                    fixture.oracle.set_gpr(index as i32, *value);
                    fixture.cpu.core.state.regs.gprs[index] = *value;
                }
                fixture.oracle.set_cpsr(cpsr);
                fixture.cpu.core.state.regs.cpsr = Psr::from_packed(cpsr);
            }
        }
    }
    fixture.assert_memory();
}

fn random_stream(seed: u64, mode: ExecutionMode, steps: usize) {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(seed);
    seed_memory(&fixture, &mut rng);
    let cpsr = rng.next() | 0x10;
    seed_cpu(&mut fixture, &mut rng, mode, cpsr);

    for step in 0..steps {
        if step % 997 == 0 {
            // Vary the memory waitstates; both sides must account for them identically.
            let seq32 = rng.next() & 7;
            let seq16 = rng.next() & 7;
            let nonseq32 = seq32 + (rng.next() & 7);
            let nonseq16 = seq16 + (rng.next() & 7);
            fixture.set_waitstates((MEM_SIZE - 1) as u32, seq32, seq16, nonseq32, nonseq16);
        }
        let opcode = random_opcode(&fixture, &mut rng);
        let second = match fixture.cpu.core.state.execution_mode {
            ExecutionMode::Arm => rng.next(),
            ExecutionMode::Thumb => rng.next() & 0xFFFF,
        };
        set_prefetch(&mut fixture, opcode, second);
        fixture.step();
    }
    fixture.assert_memory();
}

#[test]
fn arm_random_stream_matches() {
    random_stream(0x5EED_0001, ExecutionMode::Arm, 1_000_000);
}

#[test]
fn thumb_random_stream_matches() {
    random_stream(0x5EED_0002, ExecutionMode::Thumb, 1_000_000);
}

#[test]
fn mixed_coprocessor_and_exception_stream_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xC0DE_1234);
    seed_memory(&fixture, &mut rng);
    let cpsr = rng.next() | 0x10;
    seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);

    // Deliberately exercise the coprocessor, SWI, BKPT, illegal and LDC/STC cells with
    // non-random selector fields.
    let blocks = [
        0xE0u32, 0xE1, 0xC0, 0xC1, 0xD0, 0xD1, 0xF0, 0xFF, 0x00, 0x01,
    ];
    for iteration in 0..20_000 {
        let block = blocks[iteration % blocks.len()];
        let mut opcode = rng.next();
        opcode &= !0x0FF0_0000;
        opcode |= block << 20;
        if block & 0x10 == 0 {
            // Force the CDP/MCR/MRC selector bit.
            if iteration & 1 == 0 {
                opcode &= !0x10;
            } else {
                opcode |= 0x10;
            }
        }
        force_mode(&mut fixture, ExecutionMode::Arm);
        set_prefetch(&mut fixture, opcode, rng.next());
        fixture.step();
    }
    fixture.assert_memory();
}

#[test]
fn pc_relative_and_writeback_edges_match() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xABBA_9876);
    seed_memory(&fixture, &mut rng);

    // Register lists with PC/SP/LR, writeback with rn in the list, Rd == Rn, PC as source,
    // empty lists, subtract/offset addressing and shifted register offsets.
    let opcodes: [u32; 32] = [
        0xE890_8001,            // LDMIA r0, {r0, pc}
        0xE8A0_8001,            // STMIA r0!, {r0, pc}
        0xE8B0_8001,            // LDMIA r0!, {r0, pc}
        0xE810_0001,            // LDMDA r0, {r0}
        0xE830_0001,            // LDMDB r0!, {r0}
        0xE890_0000,            // LDMIA r0, {}
        0xE8A0_0000,            // STMIA r0, {}
        0xE890_8000,            // LDMIA r0, {pc}
        0xE890_C000,            // LDMIA r0, {r14, r15}
        0xE790_0000,            // LDR r0, [r0, r0]
        0xE790_0000 | (1 << 4), // LDR r0, [r0, r0, LSL #1]
        0xE710_0000,            // LDR r0, [r0, -r0]
        0xE600_0000,            // STR r0, [r0], -r0
        0xE6A0_0000,            // STR r0, [r0], r0, LSR #1
        0xE7C0_0000,            // STRB r0, [r0, r0, ASR #1]
        0xE6E0_0000,            // STRBT r0, [r0], r0, ROR #1
        0xE1A0_F000,            // MOV pc, r0
        0xE1B0_F000,            // MOVS pc, r0
        0xE1A0_000F,            // MOV r0, pc
        0xE1A0_000F | (1 << 4), // MOV r0, pc, LSL r0
        0xE13F_0000,            // TEQ pc, r0
        0xE10F_0000,            // MRS r0, CPSR
        0xE12F_F000,            // MSR CPSR_fc, r0
        0xE169_F000,            // MSR SPSR_fc, r0
        0xE8D0_8001,            // LDMSIA r0, {r0, pc}
        0xE8F0_8001,            // LDMSIA r0!, {r0, pc}
        0xE8D0_4000,            // LDMSIA r0, {r14}
        0xE8D0_C000,            // LDMSIA r0, {r14, r15}
        0xE8D0_2002,            // LDMSIA r0, {r1, sp}
        0xE8C0_2002,            // LDMSIA r0, {r1, sp} without writeback
        0xE8E0_0003,            // STMSIA r0!, {r0, r1}
        0xE8E0_6000,            // STMSIA r0!, {sp, lr}
    ];

    for round in 0..64 {
        let cpsr = rng.next() | 0x10;
        seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);
        for opcode in opcodes {
            let opcode = opcode ^ ((round as u32 & 0xF) << 12);
            force_mode(&mut fixture, ExecutionMode::Arm);
            set_prefetch(&mut fixture, opcode, rng.next());
            fixture.step();
        }
    }
    fixture.assert_memory();
}

#[test]
fn privilege_mode_banking_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xB0B0_1234);
    seed_memory(&fixture, &mut rng);

    let register_msr_cpsr_c = 0xE121_F000u32;
    let register_msr_cpsr_fc = 0xE129_F000u32;
    let register_msr_spsr_c = 0xE161_F000u32;
    let register_msr_spsr_fc = 0xE169_F000u32;

    for old in MODES {
        for new in MODES {
            for t_bit in [0u32, 0x20] {
                for spsr_t in [0u32, 0x20] {
                    let cpsr = (rng.next() & !0x3F) | (old as u32) | t_bit;
                    seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);
                    fixture.oracle.set_privilege_mode_field(old);
                    fixture.cpu.core.state.privilege_mode = PrivilegeMode(old);
                    let spsr = (rng.next() & !0x3F) | (new as u32) | spsr_t;
                    fixture.oracle.set_spsr(spsr);
                    fixture.cpu.core.state.regs.spsr = Psr::from_packed(spsr);

                    let operand = (new as u32) | t_bit | (rng.next() & 0xC0);
                    fixture.oracle.set_gpr(0, operand as i32);
                    fixture.cpu.core.state.regs.gprs[0] = operand as i32;

                    for opcode in [
                        register_msr_cpsr_c,
                        register_msr_cpsr_fc,
                        register_msr_spsr_c,
                        register_msr_spsr_fc,
                    ] {
                        force_mode(&mut fixture, ExecutionMode::Arm);
                        set_prefetch(&mut fixture, opcode, rng.next());
                        fixture.step();
                    }

                    // S-bit block transfers with SP/LR/PC in the list, with and without
                    // writeback.
                    for mask in [
                        0x0000u32, 0x4000, 0x8000, 0xC000, 0x6000, 0xE000, 0x0001, 0x8001, 0x4001,
                    ] {
                        for opcode in [0xE8D0_0000u32, 0xE8F0_0000, 0xE8E0_0000, 0xE8C0_0000] {
                            force_mode(&mut fixture, ExecutionMode::Arm);
                            let opcode = opcode | mask;
                            set_prefetch(&mut fixture, opcode, rng.next());
                            fixture.step();
                        }
                    }
                }
            }
        }
    }
    fixture.assert_memory();
}

#[test]
fn pc_alignment_bits_match() {
    // The step loop masks PC with activeMask and unaligned targets are preserved by the C core;
    // make sure both sides agree for every low-bit pattern of the PC and a shifted BX target.
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x0F0F_0F0F);
    seed_memory(&fixture, &mut rng);
    for low in 0..16u32 {
        let cpsr = rng.next() | 0x10;
        seed_cpu(&mut fixture, &mut rng, ExecutionMode::Arm, cpsr);
        let pc = (rng.next() & !0xF) | low;
        fixture.oracle.set_gpr(ARM_PC as i32, pc as i32);
        fixture.cpu.core.state.regs.gprs[ARM_PC] = pc as i32;
        let target = rng.next();
        fixture.oracle.set_gpr(0, target as i32);
        fixture.cpu.core.state.regs.gprs[0] = target as i32;
        set_prefetch(&mut fixture, 0xE12F_FF10, rng.next()); // BX r0
        fixture.step();
    }
}
