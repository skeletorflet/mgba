#![allow(clippy::arc_with_non_send_sync)]
mod support;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gb_peripherals::sio::{CYCLES_PER_TRANSFER, SioHost};
use gb_peripherals::sio::SioDriver;
use sio_drivers::gb_lockstep::{GbLockstep, Host as NodeHost, Node};
use sync::LockstepCallbacks;
use support::*;

struct NodeState {
    time: i32,
    event_at: Option<i32>,
    sio_event_at: Option<i32>,
    remaining_bits: i32,
    pending_sb: u8,
    sc: u8,
    sb: u8,
    if_: u8,
    period: i32,
    double_speed: i32,
    interrupts: u32,
}

impl Default for NodeState {
    fn default() -> Self {
        Self {
            time: 0,
            event_at: None,
            sio_event_at: None,
            remaining_bits: 0,
            pending_sb: 0xFF,
            sc: 0,
            sb: 0,
            if_: 0,
            period: 512,
            double_speed: 0,
            interrupts: 0,
        }
    }
}

type State = Arc<Mutex<NodeState>>;

fn lock(state: &State) -> MutexGuard<'_, NodeState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Machine {
    state: State,
}

impl NodeHost for Machine {
    fn current_time(&self) -> i32 {
        lock(&self.state).time
    }
    fn schedule_event(&mut self, cycles: i32) {
        let mut state = lock(&self.state);
        state.event_at = Some(state.time.wrapping_add(cycles));
    }
    fn deschedule_event(&mut self) {
        lock(&self.state).event_at = None;
    }
    fn deschedule_sio_event(&mut self) {
        let mut state = lock(&self.state);
        state.sio_event_at = None;
    }
    fn schedule_sio_event_now(&mut self) {
        let mut state = lock(&self.state);
        state.sio_event_at = Some(state.time);
    }
    fn set_remaining_bits(&mut self, bits: i32) {
        let mut state = lock(&self.state);
        state.remaining_bits = bits;
    }
    fn set_pending_sb(&mut self, value: u8) {
        lock(&self.state).pending_sb = value;
    }
    fn interrupt(&mut self) {
        lock(&self.state).interrupts += 1;
    }
    fn period(&self) -> i32 {
        lock(&self.state).period
    }
    fn double_speed(&self) -> i32 {
        lock(&self.state).double_speed
    }
    fn sc(&self) -> u8 {
        lock(&self.state).sc
    }
}

struct DummySio;

impl SioHost for DummySio {
    fn double_speed(&self) -> u32 {
        0
    }
    fn cycle_delta(&self) -> i32 {
        0
    }
    fn read_io(&self, _register: u8) -> u8 {
        0
    }
    fn write_io(&mut self, _register: u8, _value: u8) {}
    fn update_irqs(&mut self) {}
}

struct Callbacks {
    cycles_posted: Arc<Mutex<[i32; 2]>>,
    signals: Arc<Mutex<u32>>,
    waits: Arc<Mutex<u32>>,
    unloads: Arc<Mutex<u32>>,
}

impl LockstepCallbacks for Callbacks {
    fn signal(&mut self, _mask: u32) -> bool {
        *self.signals.lock().unwrap() += 1;
        true
    }
    fn wait(&mut self, _mask: u32) -> bool {
        *self.waits.lock().unwrap() += 1;
        true
    }
    fn add_cycles(&mut self, id: i32, cycles: i32) {
        self.cycles_posted.lock().unwrap()[id as usize] += cycles;
    }
    fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
        let mut posted = self.cycles_posted.lock().unwrap();
        posted[id as usize] -= cycles;
        posted[id as usize]
    }
    fn unused_cycles(&mut self, id: i32) -> i32 {
        self.cycles_posted.lock().unwrap()[id as usize]
    }
    fn unload(&mut self, id: i32) {
        *self.unloads.lock().unwrap() += 1;
        self.cycles_posted.lock().unwrap()[id as usize] = 0;
    }
}

struct RustPeer {
    node: Node,
    state: State,
}

struct Fixture {
    oracle: *mut std::ffi::c_void,
    lockstep: GbLockstep,
    peers: [RustPeer; 2],
    cycles_posted: Arc<Mutex<[i32; 2]>>,
    signals: Arc<Mutex<u32>>,
    waits: Arc<Mutex<u32>>,
    unloads: Arc<Mutex<u32>>,
}

impl Fixture {
    fn new() -> Self {
        let lockstep = GbLockstep::new();
        let cycles_posted = Arc::new(Mutex::new([0i32; 2]));
        let signals = Arc::new(Mutex::new(0));
        let waits = Arc::new(Mutex::new(0));
        let unloads = Arc::new(Mutex::new(0));
        lockstep.set_callbacks(Box::new(Callbacks {
            cycles_posted: Arc::clone(&cycles_posted),
            signals: Arc::clone(&signals),
            waits: Arc::clone(&waits),
            unloads: Arc::clone(&unloads),
        }));
        let mut peers = [0, 1].map(|_| {
            let state: State = Arc::new(Mutex::new(NodeState::default()));
            let host = Box::new(Machine {
                state: Arc::clone(&state),
            });
            RustPeer {
                node: Node::new(host),
                state,
            }
        });
        for peer in &mut peers {
            assert!(lockstep.attach(&mut peer.node));
        }
        for peer in &mut peers {
            assert!(peer.node.init());
        }
        Self {
            oracle: unsafe { oracle_gbls_new() },
            lockstep,
            peers,
            cycles_posted,
            signals,
            waits,
            unloads,
        }
    }

    fn write_sb(&mut self, index: usize, value: u8) {
        unsafe { oracle_gbls_write_sb(self.oracle, index as i32, i32::from(value)) };
        {
            let mut state = lock(&self.peers[index].state);
            state.sb = value;
        }
        let mut dummy = DummySio;
        self.peers[index].node.write_sb(&mut dummy, value);
    }

    fn write_sc(&mut self, index: usize, value: u8) {
        unsafe { oracle_gbls_write_sc(self.oracle, index as i32, i32::from(value)) };
        let mut state = lock(&self.peers[index].state);
        state.sc = value;
        state.period = CYCLES_PER_TRANSFER[usize::from((value >> 1) & 1)];
        if value & 0x80 != 0 {
            if value & 1 != 0 {
                state.sio_event_at =
                    Some(state.time + state.period * (2 - state.double_speed));
                state.remaining_bits = 8;
            }
        } else {
            state.sio_event_at = None;
        }
        drop(state);
        let mut dummy = DummySio;
        self.peers[index].node.write_sc(&mut dummy, value);
    }

    fn tick(&mut self, index: usize, cycles: i32) {
        unsafe { oracle_gbls_tick(self.oracle, index as i32, cycles) };
        {
            let mut state = lock(&self.peers[index].state);
            state.time = state.time.wrapping_add(cycles);
        }
        loop {
            let action = {
                let state = lock(&self.peers[index].state);
                let sio_due = state.sio_event_at.is_some_and(|when| when <= state.time);
                let node_due = state.event_at.is_some_and(|when| when <= state.time);
                if !sio_due && !node_due {
                    break;
                }
                if sio_due
                    && (!node_due
                        || state.sio_event_at.expect("sio")
                            <= state.event_at.expect("node"))
                {
                    (None, true)
                } else {
                    let when = state.event_at.expect("node");
                    (Some(state.time - when), false)
                }
            };
            if action.1 {
                let mut state = lock(&self.peers[index].state);
                state.sio_event_at = None;
                let do_irq = state.remaining_bits != 0;
                if do_irq {
                    state.remaining_bits -= 1;
                    let mask = 128u8 >> (state.remaining_bits as u32);
                    state.sb = (state.sb & !mask) | (state.pending_sb & mask);
                }
                if state.remaining_bits == 0 {
                    state.sc &= !0x80;
                    if do_irq {
                        state.if_ |= 1 << 3;
                        state.pending_sb = 0xFF;
                    }
                } else {
                    let period = state.period * (2 - state.double_speed);
                    state.sio_event_at = Some(state.time + period);
                }
            } else if let Some(late) = action.0 {
                lock(&self.peers[index].state).event_at = None;
                self.peers[index].node.run_event(late as u32);
            }
        }
    }

    fn next_delay(&self, index: usize) -> i32 {
        let state = lock(&self.peers[index].state);
        let event = state.event_at.map_or(INT_MAX, |w| (w - state.time).max(0));
        let sio = state.sio_event_at.map_or(INT_MAX, |w| (w - state.time).max(0));
        event.min(sio)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_gbls_free(self.oracle) };
    }
}

fn pump(fixture: &mut Fixture, until: i32) {
    let mut guard = 0;
    loop {
        let c_time = unsafe { oracle_gbls_time(fixture.oracle, 0) };
        let r_time = lock(&fixture.peers[0].state).time;
        assert_eq!(c_time, r_time, "clock diverged");
        if c_time >= until {
            break;
        }
        let c_next = unsafe {
            oracle_gbls_next_delay(fixture.oracle, 0)
                .min(oracle_gbls_next_delay(fixture.oracle, 1))
        };
        let r_next_0 = fixture.next_delay(0);
        let r_next_1 = fixture.next_delay(1);
        let r_next = r_next_0.min(r_next_1);
        assert_eq!(c_next, r_next, "next event diverged at {c_time}");
        let step = if c_next == INT_MAX {
            until - c_time
        } else {
            c_next.min(until - c_time)
        };
        fixture.tick(0, step);
        fixture.tick(1, step);
        guard += 1;
        assert!(guard < 200_000, "pump did not converge");
    }
}

fn assert_state(fixture: &Fixture, at: i32) {
    unsafe {
        assert_eq!(oracle_gbls_attached(fixture.oracle), fixture.lockstep.attached());
        assert_eq!(oracle_gbls_phase(fixture.oracle), fixture.lockstep.transfer_active() as i32);
        assert_eq!(oracle_gbls_transfer_cycles(fixture.oracle), fixture.lockstep.transfer_cycles());
        assert_eq!(oracle_gbls_signals(fixture.oracle), *fixture.signals.lock().unwrap() as i32);
        assert_eq!(oracle_gbls_waits(fixture.oracle), *fixture.waits.lock().unwrap() as i32);
        assert_eq!(oracle_gbls_unloads(fixture.oracle), *fixture.unloads.lock().unwrap() as i32);
        for i in 0..2 {
            let state = lock(&fixture.peers[i].state);
            assert_eq!(state.time, at, "time {i}");
            assert_eq!(oracle_gbls_node_id(fixture.oracle, i as i32), fixture.peers[i].node.id());
            assert_eq!(oracle_gbls_pending_sb(fixture.oracle, i as i32) as u8, fixture.lockstep.pending_sb(i));
            assert_eq!(oracle_gbls_next_event(fixture.oracle, i as i32), fixture.peers[i].node.next_event());
            assert_eq!(oracle_gbls_event_diff(fixture.oracle, i as i32), fixture.peers[i].node.event_diff());
            assert_eq!(oracle_gbls_cycles_posted(fixture.oracle, i as i32), fixture.cycles_posted.lock().unwrap()[i]);
            assert_eq!(oracle_gbls_sio_pending(fixture.oracle, i as i32) as u8, state.pending_sb);
            assert_eq!(oracle_gbls_remaining_bits(fixture.oracle, i as i32), state.remaining_bits);
            assert_eq!(oracle_gbls_sc(fixture.oracle, i as i32) as u8, state.sc);
            assert_eq!(oracle_gbls_sb(fixture.oracle, i as i32) as u8, state.sb);
            assert_eq!(oracle_gbls_if(fixture.oracle, i as i32) as u8, state.if_);
        }
    }
}

#[test]
fn gb_lockstep_init_and_pump_match() {
    let mut fixture = Fixture::new();
    for at in [0, 1, 512, 1024, 5000, 20_000] {
        pump(&mut fixture, at);
        assert_state(&fixture, at);
    }
}

#[test]
fn gb_lockstep_master_claim_and_transfer_match() {
    let mut fixture = Fixture::new();
    pump(&mut fixture, 0);
    assert_state(&fixture, 0);
    fixture.write_sb(0, 0x12);
    fixture.write_sb(1, 0x34);
    assert_state(&fixture, 0);
    // The secondary claims the master role, swapping player 0 and 1 in the C driver.
    fixture.write_sc(1, 0x81);
    assert_state(&fixture, 0);
    pump(&mut fixture, 2000);
    assert_state(&fixture, 2000);
    pump(&mut fixture, 50_000);
    assert_state(&fixture, 50_000);
}

#[test]
fn gb_lockstep_random_sequences_match() {
    let mut fixture = Fixture::new();
    let mut seed = 0x0BAD_F00Du32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed
    };
    let mut time = 0;
    for step in 0..100 {
        let index = (next() % 2) as usize;
        match next() % 3 {
            0 => {
                let value = (next() & 0xFF) as u8;
                fixture.write_sb(index, value);
            }
            1 => {
                let value = (next() & 0xFF) as u8;
                fixture.write_sc(index, value);
            }
            _ => {
                let value = match next() % 3 {
                    0 => 0x81,
                    1 => 0x01,
                    _ => (next() & 0xFF) as u8,
                };
                fixture.write_sc(index, value);
            }
        }
        time += (next() % 2048) as i32;
        pump(&mut fixture, time);
        assert_state(&fixture, time);
        let _ = step;
    }
}

#[test]
fn gb_lockstep_detach_matches() {
    let mut fixture = Fixture::new();
    pump(&mut fixture, 0);
    unsafe { oracle_gbls_detach(fixture.oracle, 1) };
    fixture.lockstep.detach(&fixture.peers[1].node);
    assert_state(&fixture, 0);
    pump(&mut fixture, 20_000);
    assert_state(&fixture, 20_000);
}
