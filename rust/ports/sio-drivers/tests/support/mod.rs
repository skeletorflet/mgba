//! Shared test support: FFI to `tests/support/oracle.c` and the Rust-side machines.

#![allow(dead_code)]
#![allow(clippy::arc_with_non_send_sync)]

use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gba_sio::{SioMode, SioRegister};
use sio_drivers::gba_lockstep::{self, HostRef};

pub const INT_MAX: i32 = i32::MAX;
pub const MULTI: SioMode = SioMode::Multi;
pub const NORMAL8: SioMode = SioMode::Normal8;
pub const NORMAL32: SioMode = SioMode::Normal32;
pub const JOYBUS: SioMode = SioMode::JoyBus;

pub const GBA_REG_SIOMLT_SEND: u16 = 0x12A;
pub const GBA_REG_SIOCNT: u16 = 0x128;
pub const GBA_REG_RCNT: u16 = 0x134;
pub const GBA_REG_JOY_TRANS_LO: u16 = 0x154;

unsafe extern "C" {
    // GBA lockstep.
    pub fn oracle_ls_new() -> *mut c_void;
    pub fn oracle_ls_free(handle: *mut c_void);
    pub fn oracle_ls_connected(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_device_id(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_handles(handle: *mut c_void, index: i32, mode: i32) -> i32;
    pub fn oracle_ls_set_mode(handle: *mut c_void, index: i32, mode: i32);
    pub fn oracle_ls_start(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_finish_multi(handle: *mut c_void, index: i32, out: *mut u16);
    pub fn oracle_ls_finish8(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_finish32(handle: *mut c_void, index: i32) -> u32;
    pub fn oracle_ls_write_siocnt_direct(handle: *mut c_void, index: i32, value: i32) -> i32;
    pub fn oracle_ls_write_rcnt_direct(handle: *mut c_void, index: i32, value: i32) -> i32;
    pub fn oracle_ls_attached(handle: *mut c_void) -> i32;
    pub fn oracle_ls_player_id(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_queue_length(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_asleep(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_sleeps(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_wakes(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_changes(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_last_changed(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_set_requested(handle: *mut c_void, index: i32, requested: i32, has: i32);
    pub fn oracle_ls_siocnt(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_rcnt(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_set_regs(handle: *mut c_void, index: i32, siocnt: i32, rcnt: i32);
    pub fn oracle_ls_set_io(handle: *mut c_void, index: i32, address: i32, value: i32);
    pub fn oracle_ls_io(handle: *mut c_void, index: i32, address: i32) -> i32;
    pub fn oracle_ls_write_siocnt(handle: *mut c_void, index: i32, value: i32);
    pub fn oracle_ls_write_rcnt(handle: *mut c_void, index: i32, value: i32);
    pub fn oracle_ls_write_register(handle: *mut c_void, index: i32, address: i32, value: i32) -> i32;
    pub fn oracle_ls_next_delay(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_time(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_driver_scheduled(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_tick(handle: *mut c_void, index: i32, cycles: i32);
    pub fn oracle_ls_disconnect(handle: *mut c_void, index: i32);
    pub fn oracle_ls_transfer_active(handle: *mut c_void) -> i32;
    pub fn oracle_ls_transfer_mode(handle: *mut c_void) -> i32;
    pub fn oracle_ls_cycle(handle: *mut c_void) -> i32;
    pub fn oracle_ls_waiting(handle: *mut c_void) -> i32;
    pub fn oracle_ls_multi_data(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_ls_normal_data(handle: *mut c_void, index: i32) -> i32;

    // Dolphin.
    pub fn oracle_dolphin_new() -> *mut c_void;
    pub fn oracle_dolphin_free(handle: *mut c_void);
    pub fn oracle_dolphin_connect(handle: *mut c_void, data_port: i32, clock_port: i32) -> i32;
    pub fn oracle_dolphin_connected(handle: *mut c_void) -> i32;
    pub fn oracle_dolphin_set_mode(handle: *mut c_void, mode: i32);
    pub fn oracle_dolphin_reset(handle: *mut c_void);
    pub fn oracle_dolphin_state(handle: *mut c_void) -> i32;
    pub fn oracle_dolphin_clock_slice(handle: *mut c_void) -> i32;
    pub fn oracle_dolphin_active(handle: *mut c_void) -> i32;
    pub fn oracle_dolphin_run(handle: *mut c_void, cycles_late: i32);
    pub fn oracle_dolphin_set_io(handle: *mut c_void, address: i32, value: i32);
    pub fn oracle_dolphin_io(handle: *mut c_void, address: i32) -> i32;
    pub fn oracle_dolphin_next_delay(handle: *mut c_void) -> i32;
    pub fn oracle_dolphin_handles(handle: *mut c_void, mode: i32) -> i32;
    pub fn oracle_dolphin_connected_devices(handle: *mut c_void) -> i32;

    // GBP.
    pub fn oracle_gbp_new() -> *mut c_void;
    pub fn oracle_gbp_free(handle: *mut c_void);
    pub fn oracle_gbp_write_siocnt_direct(handle: *mut c_void, value: i32) -> i32;
    pub fn oracle_gbp_handles(handle: *mut c_void, mode: i32) -> i32;
    pub fn oracle_gbp_connected(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_start(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_finish32(handle: *mut c_void) -> u32;
    pub fn oracle_gbp_tx_position(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_set_tx_position(handle: *mut c_void, value: i32);
    pub fn oracle_gbp_set_io(handle: *mut c_void, address: i32, value: i32);
    pub fn oracle_gbp_io(handle: *mut c_void, address: i32) -> i32;
    pub fn oracle_gbp_set_time(handle: *mut c_void, time: i32);
    pub fn oracle_gbp_set_last_rumble(handle: *mut c_void, time: i32);
    pub fn oracle_gbp_rumble_calls(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_last_rumble_on(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_last_rumble_since(handle: *mut c_void) -> u32;
    pub fn oracle_gbp_driver_attached(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_key_callback_is_gbp(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_inputs_posted(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_set_inputs_posted(handle: *mut c_void, value: i32);
    pub fn oracle_gbp_set_devices(handle: *mut c_void, devices: i32);
    pub fn oracle_gbp_devices(handle: *mut c_void) -> i32;
    pub fn oracle_gbp_set_key_callback_present(handle: *mut c_void, present: i32);
    pub fn oracle_gbp_set_screen_palette(handle: *mut c_void, match_: i32);
    pub fn oracle_gbp_update(handle: *mut c_void);
    pub fn oracle_gbp_reset(handle: *mut c_void);
    pub fn oracle_hash32(data: *const u8, len: usize, seed: u32) -> u32;

    // GB lockstep.
    pub fn oracle_gbls_new() -> *mut c_void;
    pub fn oracle_gbls_free(handle: *mut c_void);
    pub fn oracle_gbls_attached(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_phase(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_transfer_cycles(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_pending_sb(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_sio_pending(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_remaining_bits(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_sc(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_node_id(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_next_event(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_event_diff(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_transfer_finished(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_cycles_posted(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_signals(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_waits(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_unloads(handle: *mut c_void) -> i32;
    pub fn oracle_gbls_write_sb(handle: *mut c_void, index: i32, value: i32);
    pub fn oracle_gbls_sb(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_if(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_write_sc(handle: *mut c_void, index: i32, value: i32) -> i32;
    pub fn oracle_gbls_detach(handle: *mut c_void, index: i32);
    pub fn oracle_gbls_next_delay(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_time(handle: *mut c_void, index: i32) -> i32;
    pub fn oracle_gbls_tick(handle: *mut c_void, index: i32, cycles: i32);

    // GB printer.
    pub fn oracle_printer_new() -> *mut c_void;
    pub fn oracle_printer_free(handle: *mut c_void);
    pub fn oracle_printer_write(handle: *mut c_void, sb: i32, sc: i32) -> i32;
    pub fn oracle_printer_pending(handle: *mut c_void) -> i32;
    pub fn oracle_printer_status(handle: *mut c_void) -> i32;
    pub fn oracle_printer_checksum(handle: *mut c_void) -> i32;
    pub fn oracle_printer_command(handle: *mut c_void) -> i32;
    pub fn oracle_printer_next(handle: *mut c_void) -> i32;
    pub fn oracle_printer_index(handle: *mut c_void) -> i32;
    pub fn oracle_printer_remaining(handle: *mut c_void) -> i32;
    pub fn oracle_printer_compression(handle: *mut c_void) -> i32;
    pub fn oracle_printer_byte(handle: *mut c_void) -> i32;
    pub fn oracle_printer_print_count(handle: *mut c_void) -> i32;
    pub fn oracle_printer_print_height(handle: *mut c_void) -> i32;
    pub fn oracle_printer_print_data(handle: *mut c_void) -> *const u8;
    pub fn oracle_printer_done(handle: *mut c_void);
}

/// The machine behind a Rust lockstep driver (`gba_lockstep::Host`).
#[derive(Debug)]
pub struct LockMachine {
    pub time: i32,
    pub event_at: Option<i32>,
    pub complete_at: Option<i32>,
    pub siocnt: u16,
    pub rcnt: u16,
    pub io: [u16; 0x100],
    pub mode: SioMode,
    pub sleeps: u32,
    pub wakes: u32,
    pub asleep: bool,
    pub interrupts: u32,
    pub requested: Option<i32>,
    pub changed: Vec<i32>,
    pub event_runs: u32,
    pub complete_runs: u32,
}

impl Default for LockMachine {
    fn default() -> Self {
        Self {
            time: 0,
            event_at: None,
            complete_at: None,
            siocnt: 0,
            rcnt: 0,
            io: [0; 0x100],
            mode: SioMode::Multi,
            sleeps: 0,
            wakes: 0,
            asleep: false,
            interrupts: 0,
            requested: None,
            changed: Vec::new(),
            event_runs: 0,
            complete_runs: 0,
        }
    }
}

pub type LockState = Arc<Mutex<LockMachine>>;

pub fn lock_state(state: &LockState) -> MutexGuard<'_, LockMachine> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

struct LockHost {
    state: LockState,
}

impl gba_lockstep::Host for LockHost {
    fn current_time(&self) -> i32 {
        lock_state(&self.state).time
    }

    fn mode(&self) -> SioMode {
        lock_state(&self.state).mode
    }

    fn is_event_scheduled(&self) -> bool {
        lock_state(&self.state).event_at.is_some()
    }

    fn schedule_event(&mut self, cycles: i32) {
        let mut state = lock_state(&self.state);
        state.event_at = Some(state.time.wrapping_add(cycles));
    }

    fn deschedule_event(&mut self) {
        lock_state(&self.state).event_at = None;
    }

    fn read_io(&self, register: SioRegister) -> u16 {
        lock_state(&self.state).io[register.index()]
    }

    fn siocnt(&self) -> u16 {
        lock_state(&self.state).siocnt
    }

    fn set_siocnt(&mut self, value: u16) {
        lock_state(&self.state).siocnt = value;
    }

    fn rcnt(&self) -> u16 {
        lock_state(&self.state).rcnt
    }

    fn set_rcnt(&mut self, value: u16) {
        lock_state(&self.state).rcnt = value;
    }

    fn schedule_complete(&mut self, cycles: i32) {
        let mut state = lock_state(&self.state);
        state.complete_at = Some(state.time.wrapping_add(cycles));
    }

    fn deschedule_complete(&mut self) {
        lock_state(&self.state).complete_at = None;
    }

    fn interrupt_cpu(&mut self) {
        lock_state(&self.state).interrupts += 1;
    }

    fn sleep(&mut self) {
        let mut state = lock_state(&self.state);
        state.sleeps += 1;
        state.asleep = true;
    }

    fn wake(&mut self) {
        let mut state = lock_state(&self.state);
        state.wakes += 1;
        state.asleep = false;
    }

    fn next_event_delay(&self) -> Option<i32> {
        let state = lock_state(&self.state);
        state.event_at.map(|when| when - state.time)
    }

    fn requested_id(&mut self) -> Option<i32> {
        lock_state(&self.state).requested
    }

    fn player_id_changed(&mut self, id: i32) {
        lock_state(&self.state).changed.push(id);
    }
}

/// Builds the `HostRef` for a [`LockMachine`] so a driver can be attached to a real `Sio`.
#[must_use]
pub fn lock_host(state: &LockState) -> HostRef {
    Arc::new(Mutex::new(Box::new(LockHost {
        state: Arc::clone(state),
    })))
}

/// A Rust lockstep peer: its machine state and its driver.
pub struct RustLockPeer {
    pub state: LockState,
    pub host: HostRef,
    pub driver: sio_drivers::GbaLockstepDriver,
}

impl RustLockPeer {
    #[must_use]
    pub fn new() -> Self {
        let state: LockState = Arc::new(Mutex::new(LockMachine::default()));
        let host: HostRef = Arc::new(Mutex::new(Box::new(LockHost {
            state: Arc::clone(&state),
        })));
        let driver = sio_drivers::GbaLockstepDriver::new(Arc::clone(&host));
        Self {
            state,
            host,
            driver,
        }
    }

    pub fn tick(&mut self, cycles: i32) {
        {
            let mut state = lock_state(&self.state);
            state.time = state.time.wrapping_add(cycles);
        }
        loop {
            let (event_due, complete_due) = {
                let state = lock_state(&self.state);
                let event_due = state.event_at.is_some_and(|when| when <= state.time);
                let complete_due = state.complete_at.is_some_and(|when| when <= state.time);
                if event_due {
                    let when = state.event_at.expect("event");
                    let run_event = !complete_due || when <= state.complete_at.expect("complete");
                    if run_event {
                        (Some(state.time - when), false)
                    } else {
                        (None, true)
                    }
                } else if complete_due {
                    (None, true)
                } else {
                    break;
                }
            };
            if let Some(late) = event_due {
                lock_state(&self.state).event_at = None;
                lock_state(&self.state).event_runs += 1;
                self.driver.run_event(late as u32);
            } else if complete_due {
                let mut state = lock_state(&self.state);
                state.complete_at = None;
                state.complete_runs += 1;
            }
        }
    }

    #[must_use]
    pub fn next_delay(&self) -> i32 {
        let state = lock_state(&self.state);
        let event = state
            .event_at
            .map_or(INT_MAX, |when| (when - state.time).max(0));
        let complete = state
            .complete_at
            .map_or(INT_MAX, |when| (when - state.time).max(0));
        event.min(complete)
    }
}

impl Default for RustLockPeer {
    fn default() -> Self {
        Self::new()
    }
}

/// Advance both a C oracle and two Rust peers to `until` local cycles, firing due events and
/// checking that the next-event deadlines agree at every step.
pub fn pump_lockstep(oracle: *mut c_void, peers: &mut [RustLockPeer; 2], until: i32) {
    let mut guard = 0;
    loop {
        let c_time = unsafe { oracle_ls_time(oracle, 0) };
        let r_time = lock_state(&peers[0].state).time;
        assert_eq!(c_time, r_time, "clock diverged");
        if c_time >= until {
            break;
        }
        let c_next = unsafe {
            oracle_ls_next_delay(oracle, 0).min(oracle_ls_next_delay(oracle, 1))
        };
        let r_next = peers[0].next_delay().min(peers[1].next_delay());
        assert_eq!(c_next, r_next, "next event diverged at {c_time}");
        let step = if c_next == INT_MAX {
            until - c_time
        } else {
            c_next.min(until - c_time)
        };
        unsafe {
            oracle_ls_tick(oracle, 0, step);
            oracle_ls_tick(oracle, 1, step);
        }
        peers[0].tick(step);
        peers[1].tick(step);
        guard += 1;
        assert!(guard < 200_000, "pump did not converge");
    }
}
