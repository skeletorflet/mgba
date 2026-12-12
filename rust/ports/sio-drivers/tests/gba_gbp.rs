#![allow(clippy::arc_with_non_send_sync)]
mod support;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gba_sio::{SioDriver, SioMode, SioRegister};
use sio_drivers::gba_gbp::{self, Player};
use support::*;

struct GbpState {
    screen: bool,
    devices: u32,
    inputs_posted: u8,
    key_callback_present: bool,
    key_callback_gbp: bool,
    driver_attached: bool,
    tx_position: u8,
    io: [u16; 0x100],
    time: i32,
    last_rumble: i32,
    rumble_calls: u32,
    rumble_on: bool,
    rumble_since: u32,
}

impl Default for GbpState {
    fn default() -> Self {
        Self {
            screen: false,
            devices: 0,
            inputs_posted: 0,
            key_callback_present: false,
            key_callback_gbp: false,
            driver_attached: false,
            tx_position: 0,
            io: [0; 0x100],
            time: 0,
            last_rumble: 0,
            rumble_calls: 0,
            rumble_on: false,
            rumble_since: 0,
        }
    }
}

type Shared = Arc<Mutex<GbpState>>;

fn shared(state: &Shared) -> MutexGuard<'_, GbpState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

struct GbpH { state: Shared }

impl gba_gbp::Host for GbpH {
    fn check_screen(&self) -> bool {
        shared(&self.state).screen
    }
    fn has_gb_player(&self) -> bool {
        shared(&self.state).devices & 0x20 != 0
    }
    fn set_gb_player(&mut self) {
        shared(&self.state).devices |= 0x20;
    }
    fn inputs_posted(&self) -> u8 {
        shared(&self.state).inputs_posted
    }
    fn set_inputs_posted(&mut self, value: u8) {
        shared(&self.state).inputs_posted = value;
    }
    fn key_callback_present(&self) -> bool {
        shared(&self.state).key_callback_present
    }
    fn install_key_callback(&mut self) {
        let mut state = shared(&self.state);
        state.key_callback_present = true;
        state.key_callback_gbp = true;
    }
    fn restore_key_callback(&mut self) {
        shared(&self.state).key_callback_gbp = false;
    }
    fn driver_attached(&self) -> bool {
        shared(&self.state).driver_attached
    }
    fn attach_player_driver(&mut self) {
        shared(&self.state).driver_attached = true;
    }
    fn tx_position(&self) -> u8 {
        shared(&self.state).tx_position
    }
    fn set_tx_position(&mut self, value: u8) {
        shared(&self.state).tx_position = value;
    }
    fn read_io(&self, register: SioRegister) -> u16 {
        shared(&self.state).io[register.index()]
    }
    fn current_time(&self) -> i32 {
        shared(&self.state).time
    }
    fn last_rumble(&self) -> i32 {
        shared(&self.state).last_rumble
    }
    fn set_last_rumble(&mut self, value: i32) {
        shared(&self.state).last_rumble = value;
    }
    fn set_rumble(&mut self, on: bool, delta: i32) {
        let mut state = shared(&self.state);
        state.rumble_calls += 1;
        state.rumble_on = on;
        state.rumble_since = delta as u32;
    }
}

struct Fixture {
    oracle: *mut std::ffi::c_void,
    state: Shared,
    player: Player,
}

impl Fixture {
    fn new() -> Self {
        let state: Shared = Arc::new(Mutex::new(GbpState::default()));
        let player = Player::new(Box::new(GbpH {
            state: Arc::clone(&state),
        }));
        Self {
            oracle: unsafe { oracle_gbp_new() },
            state,
            player,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_gbp_free(self.oracle) };
    }
}

#[test]
fn gbp_masks_modes_and_sequence_match() {
    let mut fixture = Fixture::new();
    unsafe {
        for value in 0..=0xFFFFu32 {
            let value = value as u16;
            let c = oracle_gbp_write_siocnt_direct(fixture.oracle, i32::from(value)) as u16;
            let r = fixture.player.write_siocnt(value).unwrap();
            assert_eq!(c, r, "siocnt {value:04X}");
        }
        for mode in [SioMode::Normal8, SioMode::Normal32, SioMode::Multi, SioMode::JoyBus] {
            assert_eq!(oracle_gbp_handles(fixture.oracle, mode.bits() as i32) != 0, fixture.player.handles_mode(mode));
        }
        assert_eq!(oracle_gbp_connected(fixture.oracle), fixture.player.connected_devices());

        // finishNormal32 sequence from position 0 through the wrap.
        for position in 0..40u8 {
            oracle_gbp_set_tx_position(fixture.oracle, i32::from(position));
            fixture.player_dir_set_position(position);
            let c = oracle_gbp_finish32(fixture.oracle);
            let r = fixture.player.finish_normal32().unwrap();
            assert_eq!(c, r, "finish at {position}");
            assert_eq!(oracle_gbp_tx_position(fixture.oracle) as u8, fixture.player.tx_position());
        }
    }
}

impl Fixture {
    fn player_dir_set_position(&mut self, position: u8) {
        shared(&self.state).tx_position = position;
        self.player.set_tx_position(position);
    }
}

#[test]
fn gbp_start_rumble_and_time_match() {
    let mut fixture = Fixture::new();
    unsafe {
        let cases = [
            (0u8, 0x0000_0044u16, 0u16, 100, 90),
            (12, 0x0000_0022, 0, 200, 100),
            (13, 0x0000_0011, 0, 300, 250),
            (16, 0x0000_0033, 0, 400, 0),
            (5, 0x0000_0022, 0, 500, 400),
        ];
        for (position, lo, hi, time, last) in cases {
            oracle_gbp_set_tx_position(fixture.oracle, i32::from(position));
            oracle_gbp_set_io(fixture.oracle, 0x120, i32::from(lo));
            oracle_gbp_set_io(fixture.oracle, 0x122, i32::from(hi));
            oracle_gbp_set_time(fixture.oracle, time);
            oracle_gbp_set_last_rumble(fixture.oracle, last);

            {
                let mut state = shared(&fixture.state);
                state.tx_position = position;
                state.io[(0x120 >> 1) as usize] = lo;
                state.io[(0x122 >> 1) as usize] = hi;
                state.time = time;
                state.last_rumble = last;
            }
            // Keep the Rust player's private tx position in step with the C field.
            fixture.player_set_position(position);

            let c = oracle_gbp_start(fixture.oracle);
            let r = fixture.player.start().unwrap();
            assert_eq!(c != 0, r);
            assert_eq!(oracle_gbp_rumble_calls(fixture.oracle), shared(&fixture.state).rumble_calls as i32);
            assert_eq!(oracle_gbp_last_rumble_on(fixture.oracle) != 0, shared(&fixture.state).rumble_on);
            assert_eq!(oracle_gbp_last_rumble_since(fixture.oracle), shared(&fixture.state).rumble_since);
        }
    }
}

impl Fixture {
    fn player_set_position(&mut self, position: u8) {
        self.player.set_tx_position(position);
    }
}

#[test]
fn gbp_update_and_hash_match() {
    let mut fixture = Fixture::new();
    unsafe {
        // The C hash and the Rust hash agree on arbitrary bytes.
        let mut seed = 0x51ED_2701u32;
        let mut data = [0u8; 64];
        for round in 0..32 {
            for byte in &mut data {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                *byte = (seed >> 24) as u8;
            }
            let c = oracle_hash32(data.as_ptr(), data.len(), seed);
            assert_eq!(c, gba_gbp::hash32(&data, seed), "hash round {round}");
        }

        // GBASIOPlayerUpdate, constant-screen=false paths.
        for (devices, key_present, key_gbp, tx, inputs) in [
            (0u32, false, false, 7u8, 1u8),
            (0u32, true, false, 7, 1),
            (0x20, false, false, 7, 1),
            (0x20, true, true, 7, 1),
            (0x20, true, true, 9, 2),
        ] {
            let mut state = shared(&fixture.state);
            state.devices = devices;
            state.key_callback_present = key_present;
            state.key_callback_gbp = key_gbp;
            state.tx_position = tx;
            state.inputs_posted = inputs;
            state.screen = false;
            drop(state);

            oracle_gbp_set_devices(fixture.oracle, devices as i32);
            oracle_gbp_set_key_callback_present(fixture.oracle, i32::from(key_present));
            oracle_gbp_set_screen_palette(fixture.oracle, 0);
            oracle_gbp_set_tx_position(fixture.oracle, i32::from(tx));
            oracle_gbp_set_inputs_posted(fixture.oracle, i32::from(inputs));
            oracle_gbp_update(fixture.oracle);
            fixture.player.set_tx_position(tx);
            fixture.player.update();

            let state = shared(&fixture.state);
            assert_eq!(oracle_gbp_devices(fixture.oracle) as u32, state.devices, "devices");
            assert_eq!(oracle_gbp_key_callback_is_gbp(fixture.oracle) != 0, state.key_callback_gbp, "key cb");
            assert_eq!(oracle_gbp_tx_position(fixture.oracle) as u8, state.tx_position, "tx");
            assert_eq!(oracle_gbp_inputs_posted(fixture.oracle) as u8, state.inputs_posted, "inputs");
            assert_eq!(oracle_gbp_driver_attached(fixture.oracle) != 0, state.driver_attached, "driver");
        }
    }
}
