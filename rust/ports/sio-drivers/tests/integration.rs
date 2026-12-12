#![allow(clippy::arc_with_non_send_sync)]
//! Regression: the lockstep driver attached to two real `gba_sio::Sio` units.

mod support;

use std::sync::Arc;

use gba_sio::{Sio, SioHost, SioRegister};
use sio_drivers::gba_lockstep::{Coordinator, LockstepDriver};
use support::*;

struct TestSioHost {
    state: LockState,
}

impl SioHost for TestSioHost {
    fn read_register(&self, register: SioRegister) -> u16 {
        lock_state(&self.state).io[register.index()]
    }
    fn write_register(&mut self, register: SioRegister, value: u16) {
        lock_state(&self.state).io[register.index()] = value;
    }
    fn schedule_transfer(&mut self, cycles: i32) {
        let mut state = lock_state(&self.state);
        state.complete_at = Some(state.time.wrapping_add(cycles));
    }
    fn deschedule_transfer(&mut self) {
        lock_state(&self.state).complete_at = None;
    }
    fn raise_irq(&mut self, _irq: u8, _cycles_late: u32) {}
}

fn sync_from_sio(sio: &Sio, state: &LockState) {
    let mut state = lock_state(state);
    state.siocnt = sio.siocnt();
    state.rcnt = sio.rcnt();
}

fn sync_to_sio(sio: &mut Sio, state: &LockState) {
    let state = lock_state(state);
    sio.set_siocnt(state.siocnt);
    sio.set_rcnt(state.rcnt);
}

struct Peer {
    sio: Sio,
    state: LockState,
}

/// Runs driver-owned events until both machine clocks reach `until`.
fn run_driver_events(peers: &mut [Peer; 2], until: i32) {
    let mut time = lock_state(&peers[0].state).time;
    while time < until {
        let next = peers
            .iter()
            .map(|peer| peer.sio.next_driver_event().map_or(INT_MAX, |d| d.max(0)))
            .min()
            .unwrap();
        time += if next == INT_MAX { 1024 } else { next.max(1) };
        for peer in peers.iter_mut() {
            lock_state(&peer.state).time = time;
            if let Some(delay) = peer.sio.next_driver_event() {
                peer.sio.run_driver_event((-delay).max(0) as u32);
                sync_to_sio(&mut peer.sio, &peer.state);
            }
        }
    }
    for peer in peers.iter_mut() {
        lock_state(&peer.state).time = time;
    }
}

#[test]
fn two_sio_units_exchange_a_byte_through_lockstep() {
    let coordinator = Arc::new(std::sync::Mutex::new(Coordinator::new()));
    let mut peers = [0, 1].map(|_| {
        let state: LockState = Arc::new(std::sync::Mutex::new(LockMachine::default()));
        let mut driver = LockstepDriver::new(lock_host(&state));
        assert!(driver.attach(&coordinator));
        let mut sio = Sio::new();
        sio.set_driver(Some(Box::new(driver)));
        let mut host = TestSioHost {
            state: Arc::clone(&state),
        };
        // Leave the reset GPIO selection (RCNT's high bits), then enter multiplayer mode
        // through the real register paths.
        sio.write_rcnt(0);
        sio.write_siocnt(&mut host, 0x2000);
        sync_from_sio(&sio, &state);
        Peer { sio, state }
    });

    for (index, peer) in peers.iter_mut().enumerate() {
        let host = TestSioHost {
            state: Arc::clone(&peer.state),
        };
        let value = 0x1000 + index as u16 * 0x1111;
        let written = peer.sio.write_register(&host, SioRegister::SiomltSend, value);
        // `GBAIOWrite` stores the value the SIO unit returns into `memory.io`.
        lock_state(&peer.state).io[SioRegister::SiomltSend.index()] = written;
    }

    // Drain the events queued by init, like a board running a few frames before a link session.
    run_driver_events(&mut peers, 20_000);

    {
        let mut host = TestSioHost {
            state: Arc::clone(&peers[0].state),
        };
        sync_from_sio(&peers[0].sio, &peers[0].state);
        peers[0].sio.write_siocnt(&mut host, 0x2080);
        sync_from_sio(&peers[0].sio, &peers[0].state);
    }

    // Run the driver-owned events until the coordinator says both players exchanged data.
    let mut guard = 0;
    loop {
        let now = lock_state(&peers[0].state).time;
        run_driver_events(&mut peers, now + 4);
        guard += 1;
        assert!(guard < 100_000, "lockstep did not exchange data");
        let done = {
            let c = coordinator.lock().unwrap();
            !c.transfer_active() && c.multi_data()[1] == 0x2111
        };
        if done {
            break;
        }
    }

    {
        let c = coordinator.lock().unwrap();
        assert_eq!(c.multi_data()[0], 0x1000);
        assert_eq!(c.multi_data()[1], 0x2111);
    }

    // The complete event belongs to the SIO unit; deliver the exchanged words through it.
    for peer in &mut peers {
        let mut host = TestSioHost {
            state: Arc::clone(&peer.state),
        };
        lock_state(&peer.state).complete_at = None;
        peer.sio.finish(&mut host, 0);
        sync_from_sio(&peer.sio, &peer.state);
    }

    {
        let state = lock_state(&peers[0].state);
        assert_eq!(state.io[0x120 >> 1], 0x1000);
        assert_eq!(state.io[0x122 >> 1], 0x2111);
    }
    {
        let state = lock_state(&peers[1].state);
        assert_eq!(state.io[0x120 >> 1], 0x1000);
        assert_eq!(state.io[0x122 >> 1], 0x2111);
    }
}
