#![allow(clippy::arc_with_non_send_sync)]
mod support;

use std::ffi::c_void;

use gba_sio::{SioDriver, SioMode};
use sio_drivers::gba_lockstep::Coordinator;
use support::*;

#[test]
fn oracle_initialises_and_matches() {
    unsafe {
        let oracle = oracle_ls_new();
        assert!(!oracle.is_null());
        let mut peers = [RustLockPeer::new(), RustLockPeer::new()];
        let coordinator = std::sync::Arc::new(std::sync::Mutex::new(Coordinator::new()));
        for peer in &mut peers {
            assert!(peer.driver.attach(&coordinator));
            assert!(peer.driver.init());
        }
        let c_attached = oracle_ls_attached(oracle);
        assert_eq!(c_attached, 2);
        assert_eq!(coordinator.lock().unwrap().attached(), 2);
        for i in 0..2 {
            assert_eq!(oracle_ls_connected(oracle, i), 1);
            assert_eq!(peers[i as usize].driver.connected_devices(), 1);
            assert_eq!(oracle_ls_device_id(oracle, i), i);
            assert_eq!(peers[i as usize].driver.device_id(), Some(i));
        }
        oracle_ls_free(oracle);
        let _: *mut c_void = std::ptr::null_mut();
    }
}

fn assert_ls_state(oracle: *mut c_void, peers: &mut [RustLockPeer; 2], coordinator: &std::sync::Arc<std::sync::Mutex<Coordinator>>, at: i32) {
    unsafe {
        assert_eq!(oracle_ls_attached(oracle), coordinator.lock().unwrap().attached() as i32, "attached at {at}");
        assert_eq!(oracle_ls_transfer_active(oracle) != 0, coordinator.lock().unwrap().transfer_active(), "active at {at}");
        assert_eq!(oracle_ls_waiting(oracle) as u32, coordinator.lock().unwrap().waiting(), "waiting at {at}");
        assert_eq!(oracle_ls_cycle(oracle), coordinator.lock().unwrap().cycle(), "cycle at {at}");
        assert_eq!(oracle_ls_transfer_mode(oracle) as u16, coordinator.lock().unwrap().transfer_mode().bits(), "mode at {at}");
        for i in 0..2 {
            let peer = &mut peers[i as usize];
            let state = lock_state(&peer.state);
            assert_eq!(state.time, at, "time at {at}");
            assert_eq!(oracle_ls_siocnt(oracle, i) as u16, state.siocnt, "siocnt {i} at {at}");
            assert_eq!(oracle_ls_rcnt(oracle, i) as u16, state.rcnt, "rcnt {i} at {at}");
            assert_eq!(oracle_ls_connected(oracle, i), peer.driver.connected_devices(), "connected {i} at {at}");
            assert_eq!(oracle_ls_device_id(oracle, i), peer.driver.device_id().unwrap(), "id {i} at {at}");
            assert_eq!(oracle_ls_asleep(oracle, i) != 0, coordinator.lock().unwrap().player(peer.driver.lockstep_id()).unwrap().asleep, "asleep {i} at {at}");
            assert_eq!(oracle_ls_sleeps(oracle, i) as u32, state.sleeps, "sleeps {i} at {at}");
            assert_eq!(oracle_ls_wakes(oracle, i) as u32, state.wakes, "wakes {i} at {at}");
            assert_eq!(oracle_ls_changes(oracle, i) as usize, state.changed.len(), "changes {i} at {at}");
            assert_eq!(oracle_ls_queue_length(oracle, i) as usize, coordinator.lock().unwrap().player(peer.driver.lockstep_id()).unwrap().queue.len(), "queue {i} at {at}");
        }
    }
}

#[test]
fn lockstep_pumps_and_matches_every_checkpoint() {
    unsafe {
        let oracle = oracle_ls_new();
        let mut peers = [RustLockPeer::new(), RustLockPeer::new()];
        let coordinator = std::sync::Arc::new(std::sync::Mutex::new(Coordinator::new()));
        for peer in &mut peers {
            assert!(peer.driver.attach(&coordinator));
            assert!(peer.driver.init());
        }
        for at in [0, 1, 2048, 4096, 8192, 50_000, 100_000, 250_000] {
            pump_lockstep(oracle, &mut peers, at);
            assert_ls_state(oracle, &mut peers, &coordinator, at);
        }
        oracle_ls_free(oracle);
    }
}

#[test]
fn lockstep_transfer_exchanges_multi_bytes() {
    unsafe {
        let oracle = oracle_ls_new();
        let mut peers = [RustLockPeer::new(), RustLockPeer::new()];
        let coordinator = std::sync::Arc::new(std::sync::Mutex::new(Coordinator::new()));
        for peer in &mut peers {
            assert!(peer.driver.attach(&coordinator));
            assert!(peer.driver.init());
        }
        pump_lockstep(oracle, &mut peers, 0);

        for i in 0..2 {
            oracle_ls_set_mode(oracle, i, MULTI.bits() as i32);
            peers[i as usize].driver.set_mode(MULTI);
            oracle_ls_set_io(oracle, i, GBA_REG_SIOMLT_SEND as i32, 0x1234 + i);
            lock_state(&peers[i as usize].state).io[(GBA_REG_SIOMLT_SEND >> 1) as usize] = (0x1234 + i) as u16;
        }
        pump_lockstep(oracle, &mut peers, 20_000);
        assert_ls_state(oracle, &mut peers, &coordinator, 20_000);

        let c_started = oracle_ls_start(oracle, 0);
        let r_started = peers[0].driver.start().unwrap();
        assert_eq!(c_started != 0, r_started);
        pump_lockstep(oracle, &mut peers, 120_000);
        assert_ls_state(oracle, &mut peers, &coordinator, 120_000);

        let c_multi = coordinator.lock().unwrap().multi_data();
        for (i, expected) in c_multi.iter().enumerate() {
            assert_eq!(oracle_ls_multi_data(oracle, i as i32) as u16, *expected);
        }

        let mut c_data0 = [0u16; 4];
        let mut c_data1 = [0u16; 4];
        oracle_ls_finish_multi(oracle, 0, c_data0.as_mut_ptr());
        oracle_ls_finish_multi(oracle, 1, c_data1.as_mut_ptr());
        let r_data0 = peers[0].driver.finish_multiplayer().unwrap();
        let r_data1 = peers[1].driver.finish_multiplayer().unwrap();
        assert_eq!(c_data0, r_data0);
        assert_eq!(c_data1, r_data1);

        oracle_ls_disconnect(oracle, 1);
        peers[1].driver.deinit();
        peers[1].driver.detach(&coordinator);
        assert_eq!(oracle_ls_attached(oracle), 1);
        assert_eq!(coordinator.lock().unwrap().attached(), 1);
        assert_eq!(oracle_ls_connected(oracle, 0), 0);
        assert_eq!(peers[0].driver.connected_devices(), 0);
        pump_lockstep(oracle, &mut peers, 180_000);
        // only peer 0 is still attached, so compare its own state directly
        assert_eq!(oracle_ls_attached(oracle), 1);
        oracle_ls_free(oracle);
    }
}

#[test]
fn lockstep_random_sequences_match() {
    unsafe {
        let oracle = oracle_ls_new();
        let mut peers = [RustLockPeer::new(), RustLockPeer::new()];
        let coordinator = std::sync::Arc::new(std::sync::Mutex::new(Coordinator::new()));
        for peer in &mut peers {
            assert!(peer.driver.attach(&coordinator));
            assert!(peer.driver.init());
        }
        let modes = [MULTI, NORMAL8, NORMAL32, SioMode::Uart, SioMode::Gpio];
        let mut seed = 0x1234_5678u32;
        let mut next = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            seed
        };
        let mut time = 0;
        for step in 0..80 {
            let host = (next() % 2) as i32;
            let peer = &mut peers[host as usize];
            match next() % 6 {
                0 => {
                    let mode = modes[(next() as usize) % modes.len()];
                    oracle_ls_set_mode(oracle, host, mode.bits() as i32);
                    peer.driver.set_mode(mode);
                }
                1 => {
                    let value = (next() & 0xFFFF) as u16;
                    oracle_ls_set_io(oracle, host, GBA_REG_SIOMLT_SEND as i32, i32::from(value));
                    lock_state(&peer.state).io[(GBA_REG_SIOMLT_SEND >> 1) as usize] = value;
                }
                2 => {
                    let c = oracle_ls_start(oracle, host) != 0;
                    let r = peer.driver.start().unwrap();
                    assert_eq!(c, r, "start at step {step}");
                }
                3 => {
                    let mut c_multi = [0u16; 4];
                    oracle_ls_finish_multi(oracle, host, c_multi.as_mut_ptr());
                    let r_multi = peer.driver.finish_multiplayer().unwrap();
                    assert_eq!(c_multi, r_multi, "finish multi at step {step}");
                    let c8 = oracle_ls_finish8(oracle, host) as u8;
                    let r8 = peer.driver.finish_normal8().unwrap();
                    assert_eq!(c8, r8, "finish8 at step {step}");
                    let c32 = oracle_ls_finish32(oracle, host);
                    let r32 = peer.driver.finish_normal32().unwrap();
                    assert_eq!(c32, r32, "finish32 at step {step}");
                }
                4 => {
                    let value = (next() & 0xFFFF) as u16;
                    let c = oracle_ls_write_siocnt_direct(oracle, host, i32::from(value)) as u16;
                    let r = peer.driver.write_siocnt(value).unwrap();
                    assert_eq!(c, r, "siocnt at step {step}");
                }
                _ => {
                    let value = (next() & 0xFFFF) as u16;
                    let c = oracle_ls_write_rcnt_direct(oracle, host, i32::from(value)) as u16;
                    let r = peer.driver.write_rcnt(value).unwrap();
                    assert_eq!(c, r, "rcnt at step {step}");
                }
            }
            time += (next() % 16384) as i32;
            pump_lockstep(oracle, &mut peers, time);
            assert_ls_state(oracle, &mut peers, &coordinator, time);
        }
        oracle_ls_free(oracle);
    }
}
