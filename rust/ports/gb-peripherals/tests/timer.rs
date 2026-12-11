//! Differential tests for the GB timer against `src/gb/timer.c`.
//!
//! Every case seeds the same divider state, I/O page, CPU execution state, cycle offset,
//! scheduler deadlines and double-speed latch into the C oracle and the Rust port, then drives
//! both with identical ticks, DIV resets and TAC writes, comparing the complete state after each
//! step: divider, next-division count, TIMA period, I/O registers, pending deadlines, IRQ count
//! and audio-frame count.

mod support;

use support::{Rng, TimerFixture, TimerState};

fn periodic_tima(rng: &mut Rng) -> u32 {
    match rng.range(5) {
        0 => 0,
        1 => 64,
        2 => 1,
        3 => 4,
        _ => 16,
    }
}

fn execution_state(rng: &mut Rng) -> i32 {
    const STATES: [i32; 10] = [0, 1, 2, 3, 7, 11, 15, 19, 23, 27];
    STATES[rng.range(STATES.len() as u32) as usize]
}

fn seeded_state(rng: &mut Rng) -> TimerState {
    let mut io = [0u8; 0x100];
    for byte in &mut io {
        *byte = rng.next_u8();
    }
    let irq_scheduled = rng.range(2) as u8;
    let irq_in = rng.range(48) as i32;
    // When both events are pending, let the IRQ fire first. A pending IRQ that is rescheduled
    // while still queued is not a state the C scheduler supports.
    let update_in = if irq_scheduled != 0 {
        irq_in + 1 + rng.range(48) as i32
    } else {
        rng.range(96) as i32
    };
    TimerState {
        next_div: rng.range(192) as i32 - 32,
        internal_div: rng.next() & 0x3FF,
        tima_period: periodic_tima(rng),
        update_in,
        irq_in,
        update_scheduled: 1,
        irq_scheduled,
        double_speed: rng.range(2) as u8,
        execution_state: execution_state(rng),
        relative_cycles: rng.range(9) as i32,
        master_cycles: rng.next() & 0xFFFF,
        io,
        irq_updates: 0,
        audio_frames: 0,
    }
}

#[test]
fn reset_matches() {
    let fixture = TimerFixture::new();
    fixture.assert_state("GBTimerReset");
    assert_eq!(fixture.timer.next_div, 32);
    assert_eq!(fixture.timer.tima_period, 64);
}

#[test]
fn random_divider_operations_match() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let mut fixture = TimerFixture::new();

    for case in 0..400 {
        let state = seeded_state(&mut rng);
        fixture.set(&state);
        fixture.assert_state(&format!("case {case} seed"));

        for step in 0..24 {
            let label = format!("case {case} step {step}");
            match rng.range(10) {
                0..=5 => {
                    let cycles = rng.range(200) as i32;
                    fixture.tick(cycles);
                    assert_eq!(
                        fixture.next_event(),
                        fixture.timer.next_event_time(&fixture.host)
                    );
                    assert_eq!(
                        fixture.current_time(),
                        fixture.timer.current_time(&fixture.host)
                    );
                }
                6..=7 => {
                    // Rescheduling a still-pending IRQ would queue the same scheduler node
                    // twice, which the C mTiming list cannot represent.
                    if !fixture.timer.irq_scheduled() {
                        fixture.div_reset();
                    } else {
                        fixture.tick(1 + rng.range(16) as i32);
                    }
                }
                _ => {
                    let tac = rng.next_u8();
                    if !fixture.timer.irq_scheduled() {
                        fixture.write_tac(tac);
                    } else {
                        fixture.tick(1 + rng.range(16) as i32);
                    }
                }
            }
            fixture.assert_state(&label);
        }

        // Serialization is compared on the settled state, then both sides round-trip it.
        fixture.assert_serialized();
        let serialized = fixture.rust_serialize();
        fixture.deserialize(&serialized);
        fixture.assert_state(&format!("case {case} deserialize"));
        fixture.assert_serialized();
    }
}

#[test]
fn small_periods_overflow_and_reload() {
    let mut rng = Rng::new(0x0FED_CBA9_8765_4321);
    let mut fixture = TimerFixture::new();

    for case in 0..200 {
        let mut state = seeded_state(&mut rng);
        state.tima_period = [1, 2, 4, 16, 64][rng.range(5) as usize];
        state.next_div = rng.range(64) as i32;
        state.update_in = rng.range(64) as i32;
        state.irq_scheduled = 0;
        state.irq_in = 0;
        // Bias TIMA toward overflow so reloads and the reload IRQ are exercised.
        state.io[0x05] = 0xF0 | rng.next_u8() & 0x0F;
        fixture.set(&state);
        fixture.assert_state(&format!("overflow {case} seed"));

        for step in 0..40 {
            let cycles = 1 + rng.range(48) as i32;
            fixture.tick(cycles);
            fixture.assert_state(&format!("overflow {case} step {step}"));
        }
    }
}

#[test]
fn tac_start_stop_matches() {
    let mut rng = Rng::new(0xA5A5_5A5A_1234_4321);
    let mut fixture = TimerFixture::new();

    for case in 0..200 {
        let mut state = seeded_state(&mut rng);
        state.irq_scheduled = 0;
        state.irq_in = 0;
        state.io[0x07] = rng.next_u8();
        fixture.set(&state);
        fixture.assert_state(&format!("tac {case} seed"));

        for step in 0..16 {
            let tac = rng.next_u8() & 0x07;
            fixture.write_tac(tac);
            fixture.assert_state(&format!("tac {case} step {step} write"));
            fixture.tick(1 + rng.range(96) as i32);
            fixture.assert_state(&format!("tac {case} step {step} tick"));
        }
    }
}
