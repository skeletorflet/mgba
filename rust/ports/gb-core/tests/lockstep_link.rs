//! End-to-end GB lockstep smoke test: two in-process cores exchange one serial byte.

use gb_core::GbCore;
use gb_machine::{GbLinkSync, GbLockstep};

fn pump(a: &mut GbCore, b: &mut GbCore, cycles: i32) {
    let mut left = cycles;
    while left > 0 {
        let step = left.min(16);
        let awake_a = !a.link_asleep();
        let awake_b = !b.link_asleep();
        if !awake_a && !awake_b {
            break;
        }
        if awake_a {
            a.system_mut()
                .expect("core is initialized")
                .advance_units(step);
        }
        if awake_b {
            b.system_mut()
                .expect("core is initialized")
                .advance_units(step);
        }
        left -= step;
    }
}

#[test]
fn two_cores_exchange_a_byte_through_sc() {
    let mut a = GbCore::new();
    let mut b = GbCore::new();
    assert!(a.init());
    assert!(b.init());

    let lockstep = GbLockstep::new();
    let sync = GbLinkSync::new();
    assert!(
        a.system_mut()
            .expect("initialized")
            .attach_lockstep(&lockstep, sync.clone())
    );
    assert!(
        b.system_mut()
            .expect("initialized")
            .attach_lockstep(&lockstep, sync)
    );

    {
        let mut system = a.system_mut().expect("initialized");
        system.sio_write_sb(0xA5);
        system.sio_write_sc(0x81);
    }
    {
        let mut system = b.system_mut().expect("initialized");
        system.sio_write_sb(0x5A);
        system.sio_write_sc(0x81);
    }

    pump(&mut a, &mut b, 65_536);

    let a_sb = a.system_mut().expect("initialized").io[1];
    let b_sb = b.system_mut().expect("initialized").io[1];
    assert_eq!(a_sb, 0x5A, "player 1 received {a_sb:02X}");
    assert_eq!(b_sb, 0xA5, "player 2 received {b_sb:02X}");

    a.system_mut().expect("initialized").detach_lockstep();
    b.system_mut().expect("initialized").detach_lockstep();
    assert_eq!(lockstep.attached(), 0);
}
