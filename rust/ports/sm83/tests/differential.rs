//! Differential tests for the SM83 port against `sm83.c`/`isa-sm83.c`.
//!
//! Every case seeds the same registers, flags, pipeline state, cycles, event timing, interrupt
//! latches and memory into the C oracle and the safe Rust CPU, executes instructions through the
//! real C dispatch tables and through the Rust port, then compares the complete state, the
//! callback log and the memory contents (or the write-sequence hash for the million-step run).

mod support;

use support::{Fixture, MEM_SIZE, OracleState};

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

fn random_memory(rng: &mut Rng) -> Vec<u8> {
    let mut data = vec![0u8; MEM_SIZE];
    for byte in &mut data {
        *byte = rng.next_u8();
    }
    data
}

fn seed_memory(fixture: &mut Fixture, rng: &mut Rng) {
    let data = random_memory(rng);
    fixture.write_memory(0, &data);
}

fn random_registers(rng: &mut Rng) -> OracleState {
    OracleState {
        a: rng.next_u8(),
        f: rng.next_u8(),
        b: rng.next_u8(),
        c: rng.next_u8(),
        d: rng.next_u8(),
        e: rng.next_u8(),
        h: rng.next_u8(),
        l: rng.next_u8(),
        ..OracleState::default()
    }
}

fn multiplier(rng: &mut Rng) -> i32 {
    match rng.range(6) {
        0 => 1,
        1 | 2 => 4,
        _ => 2,
    }
}

#[test]
fn all_base_opcodes_match() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    seed_memory(&mut fixture, &mut rng);

    for opcode in 0..=0xFFu32 {
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = 0x4000;
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = (rng.next() & 0x3FF) as i32;
        state.next_event = i32::MAX;
        state.execution_state = 3;
        state.halted = u8::from(rng.range(4) == 0);
        state.bus = rng.next_u8();
        state.condition = u8::from(rng.range(2) == 0);
        state.irq_pending = 0;
        state.ime = u8::from(rng.range(2) == 0);
        state.vector = rng.next_u16();
        state.event_delay = 16;
        state.event_count = 0;
        fixture.set_state(&state);
        fixture.poke(0x4000, opcode as u8);
        fixture.assert_step_equal(&format!("base opcode {opcode:02X}"));
        fixture.assert_memory_equal();
        fixture.assert_hash_equal();
    }
}

#[test]
fn all_cb_opcodes_match() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x0FED_CBA9_8765_4321);
    seed_memory(&mut fixture, &mut rng);

    // Point every (HL) operand at a random address in the flat board.
    for cb in 0..=0xFFu32 {
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = 0x5000;
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = (rng.next() & 0x3FF) as i32;
        state.next_event = i32::MAX;
        state.execution_state = 3;
        state.halted = u8::from(rng.range(4) == 0);
        state.bus = rng.next_u8();
        state.condition = u8::from(rng.range(2) == 0);
        state.irq_pending = 0;
        state.ime = u8::from(rng.range(2) == 0);
        state.vector = rng.next_u16();
        state.event_delay = 16;
        state.event_count = 0;

        let hl = rng.next_u16();
        state.h = (hl >> 8) as u8;
        state.l = hl as u8;
        fixture.set_state(&state);
        fixture.poke(0x5000, 0xCB);
        fixture.poke(0x5001, cb as u8);
        fixture.assert_step_equal(&format!("CB opcode {cb:02X}"));
        fixture.assert_memory_equal();
        fixture.assert_hash_equal();
    }
}

#[test]
fn random_instruction_steps_match() {
    const STEPS: usize = 1_000_000;

    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_F00D);
    seed_memory(&mut fixture, &mut rng);

    for step in 0..STEPS {
        let pc = rng.next_u16();
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = pc;
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = (rng.next() & 0x1FF) as i32;
        state.next_event = state.cycles + (rng.next() & 0x3F) as i32 + 1;
        state.execution_state = 3;
        state.halted = u8::from(rng.range(2) == 0);
        state.bus = rng.next_u8();
        state.condition = u8::from(rng.range(2) == 0);
        state.irq_pending = u8::from(rng.range(8) == 0);
        state.ime = u8::from(rng.range(2) == 0);
        state.vector = rng.next_u16();
        state.event_delay = (rng.next() & 0x3F) as i32 + 1;
        state.event_count = rng.next();

        fixture.set_state(&state);
        let opcode = rng.next_u8();
        fixture.poke(pc, opcode);
        if opcode == 0xCB {
            fixture.poke(pc.wrapping_add(1), rng.next_u8());
        }

        fixture.step_instruction();
        let c_state = fixture.c_state();
        let rust_state = fixture.rust_state();
        assert_eq!(c_state, rust_state, "random step {step} state differs");
        fixture.assert_logs_equal();
        fixture.assert_hash_equal();
    }

    fixture.assert_memory_equal();
}

#[test]
fn random_ticks_match() {
    const STEPS: usize = 20_000;

    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x1020_3040_5060_7080);
    seed_memory(&mut fixture, &mut rng);

    for step in 0..STEPS {
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = rng.next_u16();
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = (rng.next() & 0x1FF) as i32;
        state.next_event = state.cycles + (rng.next() & 0x1F) as i32 + 1;
        state.execution_state = [3u8, 27, 19][rng.range(3) as usize];
        state.halted = u8::from(rng.range(2) == 0);
        state.bus = rng.next_u8();
        state.condition = u8::from(rng.range(2) == 0);
        state.irq_pending = u8::from(rng.range(8) == 0);
        state.ime = u8::from(rng.range(2) == 0);
        state.vector = rng.next_u16();
        state.event_delay = (rng.next() & 0x3F) as i32 + 1;
        state.event_count = rng.next();

        fixture.set_state(&state);
        fixture.tick();
        let c_state = fixture.c_state();
        let rust_state = fixture.rust_state();
        assert_eq!(c_state, rust_state, "tick {step} state differs");
        fixture.assert_logs_equal();
        fixture.assert_hash_equal();
    }
}

#[test]
fn random_runs_match() {
    const RUNS: usize = 10_000;

    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x8877_6655_4433_2211);
    seed_memory(&mut fixture, &mut rng);

    for run in 0..RUNS {
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = rng.next_u16();
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = (rng.next() & 0x1FF) as i32;
        state.next_event = state.cycles + (rng.next() & 0x0F) as i32 + 1;
        state.execution_state = 3;
        state.halted = u8::from(rng.range(2) == 0);
        state.bus = rng.next_u8();
        state.condition = u8::from(rng.range(2) == 0);
        state.irq_pending = u8::from(rng.range(4) == 0);
        state.ime = u8::from(rng.range(2) == 0);
        state.vector = rng.next_u16();
        state.event_delay = (rng.next() & 0x0F) as i32 + 1;
        state.event_count = rng.next();

        fixture.set_state(&state);
        fixture.run();
        let c_state = fixture.c_state();
        let rust_state = fixture.rust_state();
        assert_eq!(c_state, rust_state, "run {run} state differs");
        fixture.assert_logs_equal();
        fixture.assert_hash_equal();
    }
}

#[test]
fn reset_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0xABCD_EF01_2345_6789);
    seed_memory(&mut fixture, &mut rng);

    for _ in 0..64 {
        let mut state = random_registers(&mut rng);
        state.sp = rng.next_u16();
        state.pc = rng.next_u16();
        state.index = rng.next_u16();
        state.t_multiplier = multiplier(&mut rng);
        state.cycles = rng.next() as i32;
        state.next_event = rng.next() as i32;
        state.execution_state = rng.next_u8() % 30;
        state.halted = 1;
        state.bus = rng.next_u8();
        state.condition = 1;
        state.irq_pending = 1;
        state.ime = 1;
        state.vector = rng.next_u16();
        state.event_delay = 5;
        state.event_count = rng.next();
        fixture.set_state(&state);
        // Preload the pipeline latch so reset's `instruction = NOP` is exercised.
        fixture.poke(state.pc, 0x76);

        fixture.reset();
        let c_state = fixture.c_state();
        let rust_state = fixture.rust_state();
        assert_eq!(c_state, rust_state, "reset state differs");
        fixture.assert_logs_equal();
    }
}

#[test]
fn interrupt_entry_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x5A5A_3C3C_0F0F_9696);
    seed_memory(&mut fixture, &mut rng);

    for vector in [
        0x00u16, 0x08, 0x10, 0x18, 0x20, 0x28, 0x30, 0x38, 0x40, 0x58,
    ] {
        for pending in [true, false] {
            let mut state = random_registers(&mut rng);
            state.sp = rng.next_u16();
            state.pc = 0x7000;
            state.index = rng.next_u16();
            state.t_multiplier = multiplier(&mut rng);
            state.cycles = (rng.next() & 0x1FF) as i32;
            state.next_event = i32::MAX;
            state.execution_state = 3;
            state.halted = 0;
            state.bus = rng.next_u8();
            state.condition = 0;
            state.irq_pending = u8::from(pending);
            state.ime = 1;
            state.vector = vector;
            state.event_delay = 16;
            state.event_count = 0;
            fixture.set_state(&state);
            fixture.poke(0x7000, 0x00);
            fixture.assert_step_equal(&format!("IRQ vector {vector:04X} pending {pending}"));
            fixture.assert_memory_equal();
        }
    }
}
