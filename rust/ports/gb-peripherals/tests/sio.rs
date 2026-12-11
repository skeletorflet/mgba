//! Differential tests for the GB serial I/O unit against `src/gb/sio.c`.
//!
//! Both sides share the SB/SC/IF page, the pending shift state, the clock period, the scheduler
//! deadline, the double-speed latch and a logging driver. After every call the complete state,
//! the interrupt count and the driver callback sequence are compared.

mod support;

use gb_peripherals::sio::GB_REG_SC;
use support::{Rng, SioFixture, SioState};

fn seeded_state(rng: &mut Rng) -> SioState {
    let mut io = [0u8; 0x100];
    for byte in &mut io {
        *byte = rng.next_u8();
    }
    let event_scheduled = rng.range(2) as u8;
    SioState {
        period: [0, 16, 512, 1, 7, 1024][rng.range(6) as usize],
        remaining_bits: rng.range(9) as i32,
        next_event: rng.next_i32(),
        pending_sb: rng.next_u8(),
        double_speed: rng.range(2) as u8,
        relative_cycles: rng.range(41) as i32 - 20,
        master_cycles: rng.next() & 0xFFFF,
        io,
        event_in: rng.range(200) as i32,
        event_scheduled,
        driver_attached: 0,
        irq_updates: 0,
        ..SioState::default()
    }
}

#[test]
fn init_state_matches() {
    let fixture = SioFixture::new();
    fixture.assert_state("GBSIOInit");
    assert_eq!(fixture.sio.pending_sb, 0xFF);
    assert!(!fixture.sio.event_scheduled());
    assert!(!fixture.sio.has_driver());
}

#[test]
fn driver_attach_failure_keeps_old_pointer() {
    let mut fixture = SioFixture::new();
    fixture.set(&SioState::default());

    fixture.attach(true, true);
    fixture.assert_state("attach ok");
    assert!(fixture.sio.has_driver());

    // The C function deinitializes the old driver, fails to initialize the new one, then keeps
    // the old (now deinitialized) pointer.
    fixture.attach(true, false);
    fixture.assert_state("attach failure");
    assert!(fixture.sio.has_driver());

    fixture.attach(false, true);
    fixture.assert_state("detach");
    assert!(!fixture.sio.has_driver());
}

#[test]
fn random_transfer_sequences_match() {
    let mut rng = Rng::new(0xDEAD_BEEF_0123_4567);

    for with_driver in [false, true] {
        let mut fixture = SioFixture::new();
        if with_driver {
            fixture.attach(true, true);
        }

        for case in 0..300 {
            let mut state = seeded_state(&mut rng);
            if with_driver {
                state.driver_attached = 1;
            }
            fixture.set(&state);
            fixture.assert_state(&format!("driver {with_driver} case {case} seed"));

            for step in 0..20 {
                let label = format!("driver {with_driver} case {case} step {step}");
                match rng.range(10) {
                    0..=4 => {
                        let cycles = rng.range(400) as i32;
                        fixture.tick(cycles);
                    }
                    5..=6 => {
                        let sc = rng.next_u8();
                        fixture.write_sc(sc);
                    }
                    7 => {
                        let sb = rng.next_u8();
                        fixture.write_sb(sb);
                    }
                    8 => {
                        fixture.reset();
                    }
                    _ => {
                        let attached = rng.range(2) == 0;
                        let init_ok = rng.range(4) != 0;
                        fixture.attach(attached, init_ok);
                    }
                }
                fixture.assert_state(&label);
            }
        }
    }
}

#[test]
fn internal_clock_completion_sequence() {
    let mut fixture = SioFixture::new();
    fixture.attach(true, true);
    let mut io = [0u8; 0x100];
    io[GB_REG_SC as usize] = 0x81;
    let state = SioState {
        pending_sb: 0xA5,
        io,
        ..SioState::default()
    };
    fixture.set(&state);
    fixture.write_sc(0x81);
    fixture.assert_state("write internal clock");

    // The C unit reschedules each remaining bit relative to the current time, so a single huge
    // tick only advances one bit; drive the eight shift events at their real period.
    for _ in 0..8 {
        fixture.tick(1024);
    }
    fixture.assert_state("transfer complete");

    assert_eq!(fixture.sio.remaining_bits, 0);
    assert_eq!(fixture.sio.pending_sb, 0xFF);
    assert_eq!(fixture.host.io[GB_REG_SC as usize] & 0x80, 0);
    assert_ne!(fixture.host.io[0x0F] & (1 << 3), 0);
    assert_eq!(fixture.host.irq_updates, 1);
}
