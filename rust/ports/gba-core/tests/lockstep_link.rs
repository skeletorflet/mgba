//! End-to-end GBA lockstep smoke test: two in-process cores exchange multiplayer data.

use std::sync::{Arc, Mutex};

use gba_core::GbaCore;
use sio_drivers::GbaLockstepCoordinator;

const REG_RCNT: u32 = 0x0400_0134;
const REG_SIOCNT: u32 = 0x0400_0128;
const REG_SIOMULTI0: u32 = 0x0400_0120;
const REG_SIOMULTI1: u32 = 0x0400_0122;
const REG_SIOMLT_SEND: u32 = 0x0400_012A;

fn pump(a: &mut GbaCore, b: &mut GbaCore, cycles: i32) {
    let mut left = cycles;
    while left > 0 {
        let step = left.min(16);
        let awake_a = !a.link_asleep();
        let awake_b = !b.link_asleep();
        if !awake_a && !awake_b {
            break;
        }
        if awake_a {
            a.system_mut().expect("core is initialized").advance(step);
        }
        if awake_b {
            b.system_mut().expect("core is initialized").advance(step);
        }
        left -= step;
    }
}

#[test]
fn two_cores_exchange_multiplayer_data_through_siocnt() {
    let mut a = GbaCore::new();
    let mut b = GbaCore::new();
    assert!(a.init());
    assert!(b.init());

    #[allow(clippy::arc_with_non_send_sync)]
    let coordinator = Arc::new(Mutex::new(GbaLockstepCoordinator::new()));
    assert!(
        a.system_mut()
            .expect("initialized")
            .attach_lockstep(&coordinator, Some(0))
    );
    assert!(
        b.system_mut()
            .expect("initialized")
            .attach_lockstep(&coordinator, Some(1))
    );
    pump(&mut a, &mut b, 8192);

    // RCNT selects the serial mode group; the reset value (0x8000) is GPIO.
    a.system_mut()
        .expect("initialized")
        .bus_write16(REG_RCNT, 0);
    b.system_mut()
        .expect("initialized")
        .bus_write16(REG_RCNT, 0);

    // Multiplayer mode, baud 0, both ready. The lockstep driver owns the mode.
    a.system_mut()
        .expect("initialized")
        .bus_write16(REG_SIOCNT, 0x2000);
    b.system_mut()
        .expect("initialized")
        .bus_write16(REG_SIOCNT, 0x2000);
    pump(&mut a, &mut b, 32_768);

    a.system_mut()
        .expect("initialized")
        .bus_write16(REG_SIOMLT_SEND, 0x1234);
    b.system_mut()
        .expect("initialized")
        .bus_write16(REG_SIOMLT_SEND, 0x5678);
    pump(&mut a, &mut b, 32_768);

    // The primary starts the transfer by setting the busy/start bit.
    a.system_mut()
        .expect("initialized")
        .bus_write16(REG_SIOCNT, 0x2080);

    let mut done = false;
    for _ in 0..128 {
        pump(&mut a, &mut b, 8192);
        let busy_a = a.system_mut().expect("initialized").bus_read16(REG_SIOCNT) & 0x80;
        let busy_b = b.system_mut().expect("initialized").bus_read16(REG_SIOCNT) & 0x80;
        let a0 = a
            .system_mut()
            .expect("initialized")
            .bus_read16(REG_SIOMULTI0);
        let b0 = b
            .system_mut()
            .expect("initialized")
            .bus_read16(REG_SIOMULTI0);
        if busy_a == 0 && busy_b == 0 && a0 == 0x1234 && b0 == 0x1234 {
            done = true;
            break;
        }
    }
    assert!(done, "multiplayer transfer did not finish");

    let a0 = a
        .system_mut()
        .expect("initialized")
        .bus_read16(REG_SIOMULTI0);
    let a1 = a
        .system_mut()
        .expect("initialized")
        .bus_read16(REG_SIOMULTI1);
    let b0 = b
        .system_mut()
        .expect("initialized")
        .bus_read16(REG_SIOMULTI0);
    let b1 = b
        .system_mut()
        .expect("initialized")
        .bus_read16(REG_SIOMULTI1);

    assert_eq!(
        [a0, a1],
        [0x1234, 0x5678],
        "player 1 received {a0:04X} {a1:04X}"
    );
    assert_eq!(
        [b0, b1],
        [0x1234, 0x5678],
        "player 2 received {b0:04X} {b1:04X}"
    );

    a.system_mut().expect("initialized").detach_lockstep();
    b.system_mut().expect("initialized").detach_lockstep();
    assert_eq!(coordinator.lock().expect("coordinator").attached(), 0);
}
