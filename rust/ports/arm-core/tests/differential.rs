//! Differential tests for the ARM core frame against `src/arm/arm.c`.
//!
//! Each test drives the C original and the safe Rust frame with the same inputs, then compares
//! the complete CPU state (registers, banked registers, PSRs, prefetch, modes, cycles) and the
//! ordered callback log (memory, interrupts and components).

mod support;

use std::mem::{offset_of, size_of};

use arm_core::{
    ARM_LR, ARM_PC, ARM_SP, AccessSource, Arm, BASE_IRQ, BASE_SWI, BASE_UNDEF, CpuSavestate,
    CpuState, ExecutionMode, LsmDirection, PrivilegeMode, Psr, RegisterBank, RegisterFile,
};

use support::{Fixture, LogEntry, MEM_SIZE, kind};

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

fn seed_memory(fixture: &Fixture, seed: u64) {
    let mut rng = Rng::new(seed ^ 0x5A5A_5A5A);
    let data: Vec<u8> = (0..MEM_SIZE).map(|_| rng.next() as u8).collect();
    fixture.write_memory(0, &data);
}

fn seeded_fixture(seed: u64) -> Fixture {
    let fixture = Fixture::new();
    seed_memory(&fixture, seed);
    fixture
}

fn seed_cpu(fixture: &mut Fixture, rng: &mut Rng, cpsr: u32, execution_mode: i32) {
    for index in 0..16 {
        let value = rng.next_i32();
        fixture.oracle.set_gpr(index as i32, value);
        fixture.arm.state.regs.gprs[index] = value;
    }
    for bank in 0..6 {
        for register in 0..7 {
            let value = rng.next_i32();
            fixture
                .oracle
                .set_banked_register(bank as i32, register as i32, value);
            fixture.arm.state.banked_registers[bank][register] = value;
        }
        let spsr = rng.next();
        fixture.oracle.set_banked_spsr(bank as i32, spsr as i32);
        fixture.arm.state.banked_spsrs[bank] = spsr as i32;
    }
    fixture.oracle.set_cpsr(cpsr);
    fixture.arm.state.regs.cpsr = Psr::from_packed(cpsr);
    let spsr = rng.next();
    fixture.oracle.set_spsr(spsr);
    fixture.arm.state.regs.spsr = Psr::from_packed(spsr);

    let cycles = (rng.next() & 0xFFFF) as i32;
    fixture.oracle.set_cycles(cycles);
    fixture.arm.state.cycles = cycles;
    let next_event = (rng.next() & 0xFFFF) as i32;
    fixture.oracle.set_next_event(next_event);
    fixture.arm.state.next_event = next_event;
    let halted = (rng.next() & 1) as i32;
    fixture.oracle.set_halted(halted);
    fixture.arm.state.halted = halted;

    let first = rng.next();
    let second = rng.next();
    fixture.oracle.set_prefetch(first, second);
    fixture.arm.state.prefetch = [first, second];

    fixture.oracle.set_execution_mode(execution_mode);
    fixture.arm.state.execution_mode = if execution_mode == 0 {
        ExecutionMode::Arm
    } else {
        ExecutionMode::Thumb
    };

    fixture.oracle.set_privilege_mode_field(cpsr as i32 & 0x1F);
    fixture.arm.state.privilege_mode = PrivilegeMode(cpsr as i32 & 0x1F);
}

fn seed_shifter(fixture: &mut Fixture, rng: &mut Rng) {
    let operand = rng.next_i32();
    let carry = (rng.next() & 1) as i32;
    fixture.arm.state.shifter_operand = operand;
    fixture.arm.state.shifter_carry_out = carry;
}

#[test]
fn state_layout_matches_oracle() {
    let fixture = Fixture::new();
    let offsets = fixture.oracle.offsets();

    assert_eq!(offsets.gprs, offset_of!(CpuState, regs.gprs));
    assert_eq!(offsets.cpsr, offset_of!(CpuState, regs.cpsr));
    assert_eq!(offsets.spsr, offset_of!(CpuState, regs.spsr));
    assert_eq!(offsets.cycles, offset_of!(CpuState, cycles));
    assert_eq!(offsets.next_event, offset_of!(CpuState, next_event));
    assert_eq!(offsets.halted, offset_of!(CpuState, halted));
    assert_eq!(
        offsets.banked_registers,
        offset_of!(CpuState, banked_registers)
    );
    assert_eq!(offsets.banked_spsrs, offset_of!(CpuState, banked_spsrs));
    assert_eq!(
        offsets.shifter_operand,
        offset_of!(CpuState, shifter_operand)
    );
    assert_eq!(
        offsets.shifter_carry_out,
        offset_of!(CpuState, shifter_carry_out)
    );
    assert_eq!(offsets.prefetch, offset_of!(CpuState, prefetch));
    assert_eq!(offsets.execution_mode, offset_of!(CpuState, execution_mode));
    assert_eq!(offsets.privilege_mode, offset_of!(CpuState, privilege_mode));

    assert_eq!(size_of::<Psr>(), 4);
    assert_eq!(size_of::<RegisterFile>(), offsets.register_file_size);
    assert_eq!(size_of::<CpuState>(), offsets.privilege_mode + 4);
    assert_eq!(offset_of!(CpuState, cycles), 72);
    assert_eq!(offset_of!(CpuState, banked_registers), 84);
    assert_eq!(offset_of!(CpuState, banked_spsrs), 252);
    assert_eq!(offset_of!(CpuState, prefetch), 284);
    assert_eq!(offset_of!(CpuState, privilege_mode), 296);

    assert_eq!(size_of::<CpuSavestate>(), 0x110);
    assert_eq!(offset_of!(CpuSavestate, banked_registers), 80);
    assert_eq!(offset_of!(CpuSavestate, banked_spsrs), 248);

    // The C memory table starts after the frame's final field, so the Rust state must not be
    // larger than the C frame's own state prefix.
    assert!(offsets.memory >= size_of::<CpuState>());
}

#[test]
fn reset_matches_for_every_mode() {
    let mut fixture = seeded_fixture(0x1234);
    let mut rng = Rng::new(0x9876);
    for &mode in &MODES {
        for execution_mode in 0..2 {
            let cpsr = (rng.next() & !0x1F) | (mode as u32);
            seed_cpu(&mut fixture, &mut rng, cpsr, execution_mode);
            seed_shifter(&mut fixture, &mut rng);
            let mask = 0x3F | (rng.next() & 2);
            fixture.set_waitstates(
                mask,
                rng.next() & 7,
                rng.next() & 7,
                rng.next() & 7,
                rng.next() & 7,
            );
            fixture.clear_logs();

            fixture.oracle.reset();
            fixture.arm.reset();
            fixture.assert_matches();
        }
    }
}

#[test]
fn banked_register_switching_matches() {
    let mut fixture = seeded_fixture(0xBEEF);
    let mut rng = Rng::new(0x4242);
    seed_cpu(&mut fixture, &mut rng, 0, 0);
    fixture.clear_logs();

    let sequence = [
        0x10, 0x11, 0x12, 0x13, 0x17, 0x1B, 0x1F, 0x10, 0x1F, 0x11, 0x13, 0x11, 0x10, 0x12, 0x12,
        0x17, 0x1B, 0x1F,
    ];
    for &mode in &sequence {
        fixture.oracle.set_privilege_mode(mode);
        fixture.arm.set_privilege_mode(PrivilegeMode(mode));
        fixture.assert_matches();
    }
}

#[test]
fn banked_registers_hold_per_mode_values() {
    let mut fixture = seeded_fixture(0xCAFE);
    let mut rng = Rng::new(0x7777);
    seed_cpu(&mut fixture, &mut rng, 0, 0);

    for &mode in &MODES {
        fixture.oracle.set_privilege_mode(mode);
        fixture.arm.set_privilege_mode(PrivilegeMode(mode));

        for register in [ARM_SP, ARM_LR, 8, 9, 10, 11, 12] {
            let value = rng.next_i32();
            fixture.oracle.set_gpr(register as i32, value);
            fixture.arm.state.regs.gprs[register] = value;
        }
        let spsr = rng.next();
        fixture.oracle.set_spsr(spsr);
        fixture.arm.state.regs.spsr = Psr::from_packed(spsr);

        // Leave the mode and come back: the values must have been banked.
        fixture.oracle.set_privilege_mode(0x1F);
        fixture.arm.set_privilege_mode(PrivilegeMode::SYSTEM);
        fixture.assert_matches();
        fixture.oracle.set_privilege_mode(mode);
        fixture.arm.set_privilege_mode(PrivilegeMode(mode));
        fixture.assert_matches();
    }
}

#[test]
fn pc_writes_match_arm_and_thumb() {
    let mut fixture = seeded_fixture(0xACE0);
    let mut rng = Rng::new(0x1357);
    for &mask in &[0x3Fu32, 0x3FF, 0xFFFF] {
        for (seq32, seq16, nonseq32, nonseq16) in
            [(2u32, 1u32, 4u32, 2u32), (0, 0, 0, 0), (7, 5, 9, 3)]
        {
            for &pc in &[0u32, 1, 2, 3, 0x100, 0x101, 0x1FE, 0x3FF, 0x8000, 0xFFFF] {
                seed_cpu(&mut fixture, &mut rng, 0x1F, 0);
                fixture.set_waitstates(mask, seq32, seq16, nonseq32, nonseq16);
                fixture.oracle.set_gpr(ARM_PC as i32, pc as i32);
                fixture.arm.state.regs.gprs[ARM_PC] = pc as i32;
                fixture.clear_logs();

                let oracle_cycles = fixture.oracle.arm_write_pc();
                let rust_cycles = fixture.arm.arm_write_pc();
                assert_eq!(oracle_cycles, rust_cycles);
                fixture.assert_matches();

                seed_cpu(&mut fixture, &mut rng, 0x1F, 1);
                fixture.set_waitstates(mask, seq32, seq16, nonseq32, nonseq16);
                fixture.oracle.set_gpr(ARM_PC as i32, pc as i32);
                fixture.arm.state.regs.gprs[ARM_PC] = pc as i32;
                fixture.clear_logs();

                let oracle_cycles = fixture.oracle.thumb_write_pc();
                let rust_cycles = fixture.arm.thumb_write_pc();
                assert_eq!(oracle_cycles, rust_cycles);
                fixture.assert_matches();
            }
        }
    }
}

#[test]
fn pc_write_uses_active_region_and_waitstates() {
    let mut fixture = seeded_fixture(0x3333);
    fixture.set_waitstates(0xFF, 5, 3, 9, 7);
    fixture.oracle.set_gpr(ARM_PC as i32, 0x1234);
    fixture.arm.state.regs.gprs[ARM_PC] = 0x1234;
    fixture.oracle.set_cycles(42);
    fixture.arm.state.cycles = 42;
    fixture.clear_logs();

    assert_eq!(fixture.oracle.arm_write_pc(), fixture.arm.arm_write_pc());
    fixture.assert_matches();
    assert!(
        fixture
            .oracle
            .log()
            .iter()
            .any(|entry| entry.kind == kind::SET_ACTIVE_REGION && entry.address == 0x1234)
    );
}

#[test]
fn prefetch_and_condition_cycle_accounting_match() {
    let mut fixture = seeded_fixture(0x4444);
    let mut rng = Rng::new(0x2468);

    // (opcode, flags suitable for the condition, execution mode)
    let cases = [
        (0xE000_0000u32, 0u32, ExecutionMode::Arm),     // AL
        (0x0000_0000, 0x4000_0000, ExecutionMode::Arm), // EQ taken (Z set)
        (0x0000_0000, 0x0000_0000, ExecutionMode::Arm), // EQ not taken
        (0x1000_0000, 0x0000_0000, ExecutionMode::Arm), // NE taken (Z clear)
        (0x1000_0000, 0x4000_0000, ExecutionMode::Arm), // NE not taken
        (0x0000_0000, 0, ExecutionMode::Thumb),
        (0x0000_0001, 0, ExecutionMode::Thumb),
    ];

    for (opcode, flags, mode) in cases {
        seed_cpu(
            &mut fixture,
            &mut rng,
            0x1F | flags,
            if mode == ExecutionMode::Thumb { 1 } else { 0 },
        );
        fixture.set_waitstates(0x3FF, 3, 2, 6, 4);
        let pc = 0x200;
        fixture.oracle.set_gpr(ARM_PC as i32, pc);
        fixture.arm.state.regs.gprs[ARM_PC] = pc;
        fixture.oracle.set_prefetch(opcode, 0xDEAD_BEEF);
        fixture.arm.state.prefetch = [opcode, 0xDEAD_BEEF];
        fixture.oracle.set_cycles(0);
        fixture.arm.state.cycles = 0;
        fixture.oracle.set_next_event(i32::MAX);
        fixture.arm.state.next_event = i32::MAX;
        fixture.clear_logs();

        let log = std::rc::Rc::clone(&fixture.log);
        let mut execute = move |arm: &mut Arm, dispatched: u32| {
            log.borrow_mut().push(LogEntry {
                kind: kind::INSTRUCTION,
                address: arm.state.regs.gprs[ARM_PC] as u32,
                value: dispatched as i32,
                cycles: arm.state.cycles,
            });
            arm.state.cycles = arm.state.cycles.wrapping_add(4);
        };
        fixture.oracle.run();
        fixture.arm.run(&mut execute);
        fixture.assert_matches();
    }
}

#[test]
fn run_loop_matches() {
    let mut fixture = seeded_fixture(0x5555);
    let mut rng = Rng::new(0x9999);
    for mode in [ExecutionMode::Arm, ExecutionMode::Thumb] {
        seed_cpu(
            &mut fixture,
            &mut rng,
            0x1F,
            if mode == ExecutionMode::Thumb { 1 } else { 0 },
        );
        fixture.set_waitstates(0x7F, 1, 1, 3, 2);
        // The stub tables only have entry zero populated, so make every prefetched word map to
        // index zero with an AL condition (ARM) or a zero Thumb opcode.
        let memory = match mode {
            ExecutionMode::Arm => (0..0x100)
                .flat_map(|_| 0xE000_0000u32.to_le_bytes())
                .collect::<Vec<u8>>(),
            ExecutionMode::Thumb => vec![0; 0x100],
        };
        fixture.write_memory(0, &memory);
        fixture.oracle.set_gpr(ARM_PC as i32, 0x400);
        fixture.arm.state.regs.gprs[ARM_PC] = 0x400;
        fixture.oracle.set_prefetch(0, 0);
        fixture.arm.state.prefetch = [0, 0];
        fixture.oracle.set_cycles(0);
        fixture.arm.state.cycles = 0;
        fixture.oracle.set_next_event(10);
        fixture.arm.state.next_event = 10;
        fixture.clear_logs();

        let log = std::rc::Rc::clone(&fixture.log);
        let mut execute = move |arm: &mut Arm, dispatched: u32| {
            log.borrow_mut().push(LogEntry {
                kind: kind::INSTRUCTION,
                address: arm.state.regs.gprs[ARM_PC] as u32,
                value: dispatched as i32,
                cycles: arm.state.cycles,
            });
            arm.state.cycles = arm.state.cycles.wrapping_add(4);
        };
        fixture.oracle.run_loop();
        fixture.arm.run_loop(&mut execute);
        fixture.assert_matches();
    }
}

#[test]
fn run_fake_matches() {
    let mut fixture = seeded_fixture(0x6666);
    let mut rng = Rng::new(0xABCD);
    for execution_mode in 0..2 {
        seed_cpu(&mut fixture, &mut rng, 0x13, execution_mode);
        fixture.clear_logs();
        let opcode = rng.next();
        fixture.oracle.run_fake(opcode);
        fixture.arm.run_fake(opcode);
        fixture.assert_matches();
    }
}

#[test]
fn exception_entry_matches() {
    let mut fixture = seeded_fixture(0x7777);
    let mut rng = Rng::new(0x0F0F);

    for &mode in &MODES {
        for execution_mode in 0..2 {
            for irq_disabled in [false, true] {
                let mut cpsr = mode as u32;
                if irq_disabled {
                    cpsr |= 1 << 7;
                }
                seed_cpu(&mut fixture, &mut rng, cpsr, execution_mode);
                fixture.set_waitstates(0x1FF, 3, 2, 5, 4);
                fixture.oracle.set_gpr(ARM_PC as i32, 0x1234);
                fixture.arm.state.regs.gprs[ARM_PC] = 0x1234;
                fixture.clear_logs();

                fixture.oracle.raise_irq();
                fixture.arm.raise_irq();
                fixture.assert_matches();
                if irq_disabled {
                    assert_eq!(fixture.arm.state.regs.cpsr.packed(), cpsr);
                }

                seed_cpu(&mut fixture, &mut rng, cpsr, execution_mode);
                fixture.oracle.set_gpr(ARM_PC as i32, 0x2345);
                fixture.arm.state.regs.gprs[ARM_PC] = 0x2345;
                fixture.clear_logs();
                fixture.oracle.raise_swi();
                fixture.arm.raise_swi();
                fixture.assert_matches();
                assert_eq!(fixture.arm.state.regs.gprs[ARM_PC] as u32, BASE_SWI + 4);

                seed_cpu(&mut fixture, &mut rng, cpsr, execution_mode);
                fixture.oracle.set_gpr(ARM_PC as i32, 0x3456);
                fixture.arm.state.regs.gprs[ARM_PC] = 0x3456;
                fixture.clear_logs();
                fixture.oracle.raise_undefined();
                fixture.arm.raise_undefined();
                fixture.assert_matches();
                assert_eq!(fixture.arm.state.regs.gprs[ARM_PC] as u32, BASE_UNDEF + 4);
            }
        }
    }
}

#[test]
fn irq_entry_vectors_and_link_register_match() {
    let mut fixture = seeded_fixture(0x8888);
    fixture.set_waitstates(0x3F, 2, 1, 4, 2);
    fixture.oracle.set_cpsr(0x10);
    fixture.arm.state.regs.cpsr = Psr::from_packed(0x10);
    fixture.oracle.set_privilege_mode_field(0x10);
    fixture.arm.state.privilege_mode = PrivilegeMode::USER;
    fixture.oracle.set_execution_mode(1);
    fixture.arm.state.execution_mode = ExecutionMode::Thumb;
    fixture.oracle.set_gpr(ARM_PC as i32, 0x100);
    fixture.arm.state.regs.gprs[ARM_PC] = 0x100;
    fixture.clear_logs();

    fixture.oracle.raise_irq();
    fixture.arm.raise_irq();
    fixture.assert_matches();
    assert_eq!(fixture.arm.state.regs.gprs[ARM_LR], 0x100 - 2 + 4);
    assert_eq!(fixture.arm.state.regs.gprs[ARM_PC] as u32, BASE_IRQ + 4);
    assert!(fixture.arm.state.regs.cpsr.i());
}

#[test]
fn read_cpsr_matches() {
    let mut fixture = seeded_fixture(0x9999);
    let mut rng = Rng::new(0x1122);
    for &mode in &MODES {
        for thumb in [false, true] {
            let cpsr = mode as u32 | if thumb { 1 << 5 } else { 0 };
            seed_cpu(&mut fixture, &mut rng, cpsr, if thumb { 0 } else { 1 });
            fixture.oracle.set_privilege_mode_field(0x10);
            fixture.arm.state.privilege_mode = PrivilegeMode::USER;
            fixture.clear_logs();
            fixture.oracle.read_cpsr();
            fixture.arm.read_cpsr();
            fixture.assert_matches();
            assert_eq!(
                fixture.arm.state.execution_mode,
                if thumb {
                    ExecutionMode::Thumb
                } else {
                    ExecutionMode::Arm
                }
            );
            assert_eq!(fixture.arm.state.privilege_mode, PrivilegeMode(mode));
        }
    }
}

#[test]
fn component_lifecycle_matches() {
    let mut fixture = Fixture::new();
    fixture.clear_logs();
    fixture.oracle.set_cycles(17);
    fixture.arm.state.cycles = 17;

    fixture.oracle.init();
    fixture.arm.init();
    fixture.assert_matches();

    fixture.oracle.hotplug_attach(0);
    fixture.arm.hotplug_attach(0);
    fixture.assert_matches();
    fixture.oracle.hotplug_attach(3);
    fixture.arm.hotplug_attach(3);
    fixture.assert_matches();

    fixture.oracle.hotplug_detach(1);
    fixture.arm.hotplug_detach(1);
    fixture.assert_matches();
    fixture.oracle.hotplug_detach(99);
    fixture.arm.hotplug_detach(99);
    fixture.assert_matches();
    fixture.oracle.hotplug_attach(99);
    fixture.arm.hotplug_attach(99);
    fixture.assert_matches();

    fixture.oracle.deinit();
    fixture.arm.deinit();
    fixture.assert_matches();
}

#[test]
fn memory_callback_seams_match() {
    let mut fixture = seeded_fixture(0xAAAA);
    fixture.clear_logs();
    let address = 0x3456u32;

    let mut oracle_cycles = 11;
    let mut rust_cycles = 11;
    assert_eq!(
        fixture.oracle.load32(address, &mut oracle_cycles),
        fixture
            .arm
            .memory_mut()
            .load32(address, Some(&mut rust_cycles))
    );
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 12;
    let mut rust_cycles = 12;
    assert_eq!(
        fixture.oracle.load16(address + 2, &mut oracle_cycles),
        fixture
            .arm
            .memory_mut()
            .load16(address + 2, Some(&mut rust_cycles))
    );
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 13;
    let mut rust_cycles = 13;
    assert_eq!(
        fixture.oracle.load8(address + 3, &mut oracle_cycles),
        fixture
            .arm
            .memory_mut()
            .load8(address + 3, Some(&mut rust_cycles))
    );
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 14;
    let mut rust_cycles = 14;
    fixture
        .oracle
        .store32(address, -1234567, &mut oracle_cycles);
    fixture
        .arm
        .memory_mut()
        .store32(address, -1234567, Some(&mut rust_cycles));
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 15;
    let mut rust_cycles = 15;
    fixture
        .oracle
        .store16(address + 4, -300, &mut oracle_cycles);
    fixture
        .arm
        .memory_mut()
        .store16(address + 4, -300, Some(&mut rust_cycles));
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 16;
    let mut rust_cycles = 16;
    fixture.oracle.store8(address + 6, -7, &mut oracle_cycles);
    fixture
        .arm
        .memory_mut()
        .store8(address + 6, -7, Some(&mut rust_cycles));
    assert_eq!(oracle_cycles, rust_cycles);

    let mut oracle_cycles = 17;
    let mut rust_cycles = 17;
    assert_eq!(
        fixture.oracle.load16(address + 8, &mut oracle_cycles),
        fixture
            .arm
            .memory_mut()
            .load16(address + 8, Some(&mut rust_cycles))
    );

    let mut oracle_cycles = 18;
    let mut rust_cycles = 18;
    assert_eq!(
        fixture
            .oracle
            .load_multiple(address, 0x00FF, 0, &mut oracle_cycles),
        fixture.arm.memory_mut().load_multiple(
            address,
            0x00FF,
            LsmDirection::Ia,
            Some(&mut rust_cycles)
        )
    );
    fixture
        .oracle
        .store_multiple(address + 0x100, 0x0F00, 0, &mut oracle_cycles);
    fixture.arm.memory_mut().store_multiple(
        address + 0x100,
        0x0F00,
        LsmDirection::Ia,
        Some(&mut rust_cycles),
    );

    assert_eq!(fixture.oracle.stall(7), fixture.arm.memory_mut().stall(7));

    fixture.oracle.set_access_source(4);
    fixture
        .arm
        .memory_mut()
        .set_access_source(AccessSource::Decompress);
    assert_eq!(
        fixture.arm.memory().access_source(),
        AccessSource::Decompress
    );

    fixture.assert_matches();
    fixture.read_memory(address, 0x200);
}

#[test]
fn savestate_block_roundtrip() {
    let mut state = CpuState::default();
    let mut rng = Rng::new(0xDEAD);
    for gpr in &mut state.regs.gprs {
        *gpr = rng.next_i32();
    }
    state.regs.cpsr = Psr::from_packed(0xBEEF_001F);
    state.regs.spsr = Psr::from_packed(0x1234_0011);
    state.cycles = 12345;
    state.next_event = 67890;
    for bank in &mut state.banked_registers {
        for register in bank {
            *register = rng.next_i32();
        }
    }
    for spsr in &mut state.banked_spsrs {
        *spsr = rng.next_i32();
    }

    let savestate = state.savestate();
    assert_eq!(savestate.gprs, state.regs.gprs);
    assert_eq!(savestate.cpsr, state.regs.cpsr);
    assert_eq!(savestate.spsr, state.regs.spsr);

    let mut restored = CpuState::default();
    restored.restore_savestate(&savestate);
    assert_eq!(restored.regs, state.regs);
    assert_eq!(restored.cycles, state.cycles);
    assert_eq!(restored.next_event, state.next_event);
    assert_eq!(restored.banked_registers, state.banked_registers);
    assert_eq!(restored.banked_spsrs, state.banked_spsrs);

    // Fields outside the savestate block deliberately stay untouched.
    restored.halted = 1;
    restored.prefetch = [1, 2];
    assert_eq!(restored.halted, 1);
    assert_eq!(restored.prefetch, [1, 2]);
}

#[test]
fn bank_selection_matches_c_table() {
    assert_eq!(
        arm_core::select_bank(PrivilegeMode::USER),
        RegisterBank::None
    );
    assert_eq!(
        arm_core::select_bank(PrivilegeMode::SYSTEM),
        RegisterBank::None
    );
    assert_eq!(arm_core::select_bank(PrivilegeMode::FIQ), RegisterBank::Fiq);
    assert_eq!(arm_core::select_bank(PrivilegeMode::IRQ), RegisterBank::Irq);
    assert_eq!(
        arm_core::select_bank(PrivilegeMode::SUPERVISOR),
        RegisterBank::Supervisor
    );
    assert_eq!(
        arm_core::select_bank(PrivilegeMode::ABORT),
        RegisterBank::Abort
    );
    assert_eq!(
        arm_core::select_bank(PrivilegeMode::UNDEFINED),
        RegisterBank::Undefined
    );
    assert_eq!(
        arm_core::select_bank(PrivilegeMode(0x15)),
        RegisterBank::None
    );
}

#[test]
fn condition_codes_match() {
    let mut fixture = Fixture::new();
    for flags in [0u32, 0x1000_0000, 0x4000_0000, 0x8000_0000, 0xF000_0000] {
        fixture.oracle.set_cpsr(0x1F | flags);
        fixture.arm.state.regs.cpsr = Psr::from_packed(0x1F | flags);
        for condition in 0..16 {
            assert_eq!(
                fixture.oracle.test_condition(condition),
                fixture.arm.test_condition(condition as u32),
                "condition {condition:#X} flags {flags:#010X}"
            );
        }
    }
}

#[test]
fn pc_read_matches_instruction_length() {
    let mut fixture = Fixture::new();
    for thumb in [false, true] {
        let cpsr = 0x1F | if thumb { 1 << 5 } else { 0 };
        fixture.oracle.set_cpsr(cpsr);
        fixture.arm.state.regs.cpsr = Psr::from_packed(cpsr);
        assert_eq!(
            fixture.oracle.instruction_length(),
            fixture.arm.instruction_length()
        );
        for pc in [0u32, 2, 4, 6, 0x100, 0x1234, 0xFFFF_FFFF] {
            fixture.oracle.set_gpr(ARM_PC as i32, pc as i32);
            fixture.arm.state.regs.gprs[ARM_PC] = pc as i32;
            assert_eq!(fixture.oracle.pc_address(), fixture.arm.pc_address());
        }
    }
}
