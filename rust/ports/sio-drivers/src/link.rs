//! Host objects that connect the lockstep drivers to a live machine.
//!
//! The drivers in [`crate::gba_lockstep`] and [`crate::gb_lockstep`] own their timing nodes and
//! reach back into the machine through their `Host` traits. The C core keeps the corresponding
//! state in `struct GBA`/`struct GB`; here the same state lives in a small shared block that the
//! board mirrors around every serial-unit operation:
//!
//! 1. the board copies its clock, `SIOCNT`/`RCNT` (or `SB`/`SC`) and event deadlines into
//!    [`GbaLinkHost::push`] / [`GbLinkHost::push`],
//! 2. the unit (and therefore the driver) runs against that block, and
//! 3. [`GbaLinkHost::pull`] / [`GbLinkHost::pull`] reports the fields the driver changed. Only
//!    fields with a dirty bit are applied back, so register effects the unit itself performed
//!    during the same call are preserved.
//!
//! The GBA coordinator owns its player sleep state, so [`GbaLinkHost`] exposes it directly. The
//! GB driver uses the [`sync::Lockstep`] callbacks as its sleep/wake seam; [`GbLinkSync`] is a
//! single-threaded implementation of those callbacks plus the awake state a frontend needs to
//! decide which machine may run.

use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gba_sio::{SioMode, SioRegister};
use sync::LockstepCallbacks;

use crate::gb_lockstep::Host as GbHost;
use crate::gba_lockstep::{Host as GbaHost, HostRef as GbaHostRef};

/// Word count needed for the SIO page (`0x100`-`0x15A`).
pub const GBA_IO_WORDS: usize = 0x100;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One board snapshot handed to [`GbaLinkHost::push`].
#[derive(Clone, Copy, Debug)]
pub struct GbaLinkSnapshot {
    /// `mTimingCurrentTime`.
    pub time: i32,
    /// `sio->mode`.
    pub mode: SioMode,
    /// `sio->siocnt`.
    pub siocnt: u16,
    /// `sio->rcnt`.
    pub rcnt: u16,
    /// The SIO page of `memory.io`.
    pub io: [u16; GBA_IO_WORDS],
    /// `driver->event.when`, or `None` when it is descheduled.
    pub driver_event_at: Option<i32>,
    /// `sio->completeEvent.when`, or `None` when it is descheduled.
    pub complete_event_at: Option<i32>,
}

/// The board state after a serial-unit call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GbaLinkEffects {
    /// `siocnt`, only meaningful when [`Self::siocnt_changed`] is set.
    pub siocnt: u16,
    /// `rcnt`, only meaningful when [`Self::rcnt_changed`] is set.
    pub rcnt: u16,
    /// Whether the driver overwrote `siocnt`.
    pub siocnt_changed: bool,
    /// Whether the driver overwrote `rcnt`.
    pub rcnt_changed: bool,
    /// `driver->event.when`.
    pub driver_event_at: Option<i32>,
    /// `sio->completeEvent.when`.
    pub complete_event_at: Option<i32>,
    /// Whether `GBAInterrupt` was requested.
    pub interrupt: bool,
    /// Whether the coordinator put this player to sleep.
    pub asleep: bool,
}

#[derive(Debug)]
struct GbaLinkState {
    time: i32,
    mode: SioMode,
    siocnt: u16,
    rcnt: u16,
    io: [u16; GBA_IO_WORDS],
    driver_event_at: Option<i32>,
    complete_event_at: Option<i32>,
    siocnt_dirty: bool,
    rcnt_dirty: bool,
    interrupt: bool,
    asleep: bool,
    requested: Option<i32>,
    changed: Vec<i32>,
    sleeps: u32,
    wakes: u32,
}

impl Default for GbaLinkState {
    fn default() -> Self {
        Self {
            time: 0,
            mode: SioMode::Normal8,
            siocnt: 0,
            rcnt: 0,
            io: [0; GBA_IO_WORDS],
            driver_event_at: None,
            complete_event_at: None,
            siocnt_dirty: false,
            rcnt_dirty: false,
            interrupt: false,
            asleep: false,
            requested: None,
            changed: Vec::new(),
            sleeps: 0,
            wakes: 0,
        }
    }
}

/// `struct GBASIOLockstepUser` plus the `mTiming` fields the driver touches.
#[derive(Clone, Default)]
pub struct GbaLinkHost {
    state: Arc<Mutex<GbaLinkState>>,
}

impl GbaLinkHost {
    /// A host with no scheduled events and an awake player.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The `HostRef` a [`crate::GbaLockstepDriver`] is built from.
    #[must_use]
    pub fn host_ref(&self) -> GbaHostRef {
        Arc::new(Mutex::new(Box::new(self.clone())))
    }

    /// Builds a lockstep driver over this host.
    #[must_use]
    pub fn new_driver(&self) -> crate::GbaLockstepDriver {
        crate::GbaLockstepDriver::new(self.host_ref())
    }

    /// Copies one board snapshot into the shared block and clears the dirty flags.
    pub fn push(&self, snapshot: GbaLinkSnapshot) {
        let mut state = lock(&self.state);
        state.time = snapshot.time;
        state.mode = snapshot.mode;
        state.siocnt = snapshot.siocnt;
        state.rcnt = snapshot.rcnt;
        state.io = snapshot.io;
        state.driver_event_at = snapshot.driver_event_at;
        state.complete_event_at = snapshot.complete_event_at;
        state.siocnt_dirty = false;
        state.rcnt_dirty = false;
    }

    /// Collects the driver's changes, consuming the one-shot interrupt request.
    pub fn pull(&self) -> GbaLinkEffects {
        let mut state = lock(&self.state);
        GbaLinkEffects {
            siocnt: state.siocnt,
            rcnt: state.rcnt,
            siocnt_changed: state.siocnt_dirty,
            rcnt_changed: state.rcnt_dirty,
            driver_event_at: state.driver_event_at,
            complete_event_at: state.complete_event_at,
            interrupt: std::mem::take(&mut state.interrupt),
            asleep: state.asleep,
        }
    }

    /// Records the complete event the serial unit schedules through [`gba_sio::SioHost`].
    pub fn set_complete_event(&self, when: Option<i32>) {
        lock(&self.state).complete_event_at = when;
    }

    /// Whether the coordinator is currently sleeping this player.
    #[must_use]
    pub fn asleep(&self) -> bool {
        lock(&self.state).asleep
    }

    /// `requestedId` for the next coordinator reconfiguration.
    pub fn set_requested_id(&self, id: Option<i32>) {
        lock(&self.state).requested = id;
    }

    /// `driver->event.when`.
    #[must_use]
    pub fn driver_event_at(&self) -> Option<i32> {
        lock(&self.state).driver_event_at
    }

    /// Sleep/wake counters, for tests and status displays.
    #[must_use]
    pub fn sleep_counts(&self) -> (u32, u32) {
        let state = lock(&self.state);
        (state.sleeps, state.wakes)
    }

    /// The ids reported through `playerIdChanged`.
    #[must_use]
    pub fn changed_ids(&self) -> Vec<i32> {
        lock(&self.state).changed.clone()
    }
}

impl GbaHost for GbaLinkHost {
    fn current_time(&self) -> i32 {
        lock(&self.state).time
    }

    fn mode(&self) -> SioMode {
        lock(&self.state).mode
    }

    fn is_event_scheduled(&self) -> bool {
        lock(&self.state).driver_event_at.is_some()
    }

    fn schedule_event(&mut self, cycles: i32) {
        let mut state = lock(&self.state);
        state.driver_event_at = Some(state.time.wrapping_add(cycles));
    }

    fn deschedule_event(&mut self) {
        lock(&self.state).driver_event_at = None;
    }

    fn read_io(&self, register: SioRegister) -> u16 {
        lock(&self.state).io[register.index()]
    }

    fn siocnt(&self) -> u16 {
        lock(&self.state).siocnt
    }

    fn set_siocnt(&mut self, value: u16) {
        let mut state = lock(&self.state);
        state.siocnt = value;
        state.siocnt_dirty = true;
    }

    fn rcnt(&self) -> u16 {
        lock(&self.state).rcnt
    }

    fn set_rcnt(&mut self, value: u16) {
        let mut state = lock(&self.state);
        state.rcnt = value;
        state.rcnt_dirty = true;
    }

    fn schedule_complete(&mut self, cycles: i32) {
        let mut state = lock(&self.state);
        state.complete_event_at = Some(state.time.wrapping_add(cycles));
    }

    fn deschedule_complete(&mut self) {
        lock(&self.state).complete_event_at = None;
    }

    fn interrupt_cpu(&mut self) {
        lock(&self.state).interrupt = true;
    }

    fn sleep(&mut self) {
        let mut state = lock(&self.state);
        state.asleep = true;
        state.sleeps = state.sleeps.wrapping_add(1);
    }

    fn wake(&mut self) {
        let mut state = lock(&self.state);
        state.asleep = false;
        state.wakes = state.wakes.wrapping_add(1);
    }

    fn next_event_delay(&self) -> Option<i32> {
        let state = lock(&self.state);
        state
            .driver_event_at
            .map(|when| when.wrapping_sub(state.time))
    }

    fn requested_id(&mut self) -> Option<i32> {
        lock(&self.state).requested
    }

    fn player_id_changed(&mut self, id: i32) {
        lock(&self.state).changed.push(id);
    }
}

/// One GB board snapshot handed to [`GbLinkHost::push`].
#[derive(Clone, Copy, Debug)]
pub struct GbLinkSnapshot {
    /// `mTimingCurrentTime`.
    pub time: i32,
    /// `gb->doubleSpeed`.
    pub double_speed: i32,
    /// `sio->period`.
    pub period: i32,
    /// `sio->remainingBits`.
    pub remaining_bits: i32,
    /// `sio->pendingSB`.
    pub pending_sb: u8,
    /// `memory.io[SC]`.
    pub sc: u8,
    /// `node->event.when`, or `None` when it is descheduled.
    pub driver_event_at: Option<i32>,
    /// `sio->event.when`, or `None` when it is descheduled.
    pub sio_event_at: Option<i32>,
}

/// The board state after a serial-unit call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GbLinkEffects {
    /// `sio->remainingBits` when the driver changed it.
    pub remaining_bits: Option<i32>,
    /// `sio->pendingSB` when the driver changed it.
    pub pending_sb: Option<u8>,
    /// `sio->event.when` when the driver changed it; `Some(None)` means descheduled.
    pub sio_event_at: Option<Option<i32>>,
    /// `node->event.when`.
    pub driver_event_at: Option<i32>,
    /// Whether `GBInterrupt` was requested.
    pub interrupt: bool,
}

#[derive(Debug)]
struct GbLinkState {
    time: i32,
    double_speed: i32,
    period: i32,
    remaining_bits: i32,
    pending_sb: u8,
    sc: u8,
    driver_event_at: Option<i32>,
    sio_event_at: Option<i32>,
    pending_sb_dirty: bool,
    remaining_bits_dirty: bool,
    sio_event_dirty: bool,
    interrupt: bool,
}

impl Default for GbLinkState {
    fn default() -> Self {
        Self {
            time: 0,
            double_speed: 0,
            period: 512,
            remaining_bits: 0,
            pending_sb: 0xFF,
            sc: 0,
            driver_event_at: None,
            sio_event_at: None,
            pending_sb_dirty: false,
            remaining_bits_dirty: false,
            sio_event_dirty: false,
            interrupt: false,
        }
    }
}

/// `struct GBSIOLockstepNode`'s machine half.
#[derive(Clone, Default)]
pub struct GbLinkHost {
    state: Arc<Mutex<GbLinkState>>,
}

impl GbLinkHost {
    /// A host with no scheduled events.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The host object a [`crate::gb_lockstep::Node`] is built from.
    #[must_use]
    pub fn host_box(&self) -> Box<dyn GbHost> {
        Box::new(self.clone())
    }

    /// Copies one board snapshot into the shared block and clears the dirty flags.
    pub fn push(&self, snapshot: GbLinkSnapshot) {
        let mut state = lock(&self.state);
        state.time = snapshot.time;
        state.double_speed = snapshot.double_speed;
        state.period = snapshot.period;
        state.remaining_bits = snapshot.remaining_bits;
        state.pending_sb = snapshot.pending_sb;
        state.sc = snapshot.sc;
        state.driver_event_at = snapshot.driver_event_at;
        state.sio_event_at = snapshot.sio_event_at;
        state.pending_sb_dirty = false;
        state.remaining_bits_dirty = false;
        state.sio_event_dirty = false;
    }

    /// Collects the driver's changes, consuming the one-shot interrupt request.
    pub fn pull(&self) -> GbLinkEffects {
        let mut state = lock(&self.state);
        GbLinkEffects {
            remaining_bits: state.remaining_bits_dirty.then_some(state.remaining_bits),
            pending_sb: state.pending_sb_dirty.then_some(state.pending_sb),
            sio_event_at: state.sio_event_dirty.then_some(state.sio_event_at),
            driver_event_at: state.driver_event_at,
            interrupt: std::mem::take(&mut state.interrupt),
        }
    }

    /// `node->event.when`.
    #[must_use]
    pub fn driver_event_at(&self) -> Option<i32> {
        lock(&self.state).driver_event_at
    }

    /// Sleeps and wake counts are kept by [`GbLinkSync`] for the GB driver.
    #[must_use]
    pub fn sc(&self) -> u8 {
        lock(&self.state).sc
    }
}

impl GbHost for GbLinkHost {
    fn current_time(&self) -> i32 {
        lock(&self.state).time
    }

    fn schedule_event(&mut self, cycles: i32) {
        let mut state = lock(&self.state);
        state.driver_event_at = Some(state.time.wrapping_add(cycles));
    }

    fn deschedule_event(&mut self) {
        lock(&self.state).driver_event_at = None;
    }

    fn deschedule_sio_event(&mut self) {
        let mut state = lock(&self.state);
        state.sio_event_at = None;
        state.sio_event_dirty = true;
    }

    fn schedule_sio_event_now(&mut self) {
        let mut state = lock(&self.state);
        state.sio_event_at = Some(state.time);
        state.sio_event_dirty = true;
    }

    fn set_remaining_bits(&mut self, bits: i32) {
        let mut state = lock(&self.state);
        state.remaining_bits = bits;
        state.remaining_bits_dirty = true;
    }

    fn set_pending_sb(&mut self, value: u8) {
        let mut state = lock(&self.state);
        state.pending_sb = value;
        state.pending_sb_dirty = true;
    }

    fn interrupt(&mut self) {
        lock(&self.state).interrupt = true;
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

    fn next_event_delay(&self) -> Option<i32> {
        let state = lock(&self.state);
        state
            .driver_event_at
            .map(|when| when.wrapping_sub(state.time))
    }
}

/// A handle to one GB lockstep node's host and the shared sleep state.
#[derive(Clone)]
pub struct GbLink {
    host: GbLinkHost,
    id: Rc<AtomicI32>,
    sync: GbLinkSync,
}

impl GbLink {
    /// Wraps the host and node identity used by [`GbLinkSync`].
    #[must_use]
    pub fn new(host: GbLinkHost, id: Rc<AtomicI32>, sync: GbLinkSync) -> Self {
        Self { host, id, sync }
    }

    /// The board-facing host.
    #[must_use]
    pub const fn host(&self) -> &GbLinkHost {
        &self.host
    }

    /// The node's current player id.
    #[must_use]
    pub fn player_id(&self) -> i32 {
        self.id.load(Ordering::SeqCst)
    }

    /// Whether the lockstep callbacks have put this player to sleep.
    #[must_use]
    pub fn asleep(&self) -> bool {
        self.sync.asleep(self.player_id())
    }

    /// The shared callback object, for a frontend that wants the awake matrix.
    #[must_use]
    pub const fn sync(&self) -> &GbLinkSync {
        &self.sync
    }
}

#[derive(Debug)]
struct GbSyncState {
    /// `Player::cyclesPosted` for player 0 and 1.
    cycles_posted: [i32; 2],
    /// `Player::waitMask` for player 0.
    wait_mask: u32,
    /// `Player::awake` for player 0 and 1.
    awake: [bool; 2],
    signals: u32,
    waits: u32,
    unloads: u32,
}

impl Default for GbSyncState {
    fn default() -> Self {
        Self {
            cycles_posted: [0; 2],
            wait_mask: 0,
            awake: [true, true],
            signals: 0,
            waits: 0,
            unloads: 0,
        }
    }
}

/// Single-threaded `mLockstep` callbacks for the GB link.
///
/// The object mirrors the Qt multiplayer controller: `wait` parks player 0, `signal` wakes it,
/// `addCycles` credits the target player and `useCycles` debits it. A frontend runs only the
/// players whose [`GbLinkSync::awake`] value is set.
#[derive(Clone, Default)]
pub struct GbLinkSync {
    state: Arc<Mutex<GbSyncState>>,
}

impl GbLinkSync {
    /// Fresh callbacks with both players awake.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `Player::awake`.
    #[must_use]
    pub fn awake(&self, id: i32) -> bool {
        usize::try_from(id)
            .ok()
            .is_some_and(|id| lock(&self.state).awake.get(id).copied().unwrap_or(true))
    }

    /// Whether the player is asleep.
    #[must_use]
    pub fn asleep(&self, id: i32) -> bool {
        !self.awake(id)
    }

    /// `Player::cyclesPosted`.
    #[must_use]
    pub fn cycles_posted(&self, id: i32) -> i32 {
        usize::try_from(id)
            .ok()
            .and_then(|id| lock(&self.state).cycles_posted.get(id).copied())
            .unwrap_or(0)
    }

    /// `Player::waitMask`.
    #[must_use]
    pub fn wait_mask(&self) -> u32 {
        lock(&self.state).wait_mask
    }

    /// `mLockstep::signal` and `wait` counts, for status displays.
    #[must_use]
    pub fn counts(&self) -> (u32, u32, u32) {
        let state = lock(&self.state);
        (state.signals, state.waits, state.unloads)
    }

    /// Wakes every player and clears the posted cycles.
    pub fn reset(&self) {
        let mut state = lock(&self.state);
        state.cycles_posted = [0; 2];
        state.wait_mask = 0;
        state.awake = [true, true];
    }
}

impl LockstepCallbacks for GbLinkSync {
    fn signal(&mut self, mask: u32) -> bool {
        let mut state = lock(&self.state);
        state.signals = state.signals.wrapping_add(1);
        state.wait_mask &= !mask;
        if state.wait_mask == 0 && !state.awake[0] {
            state.awake[0] = true;
            return true;
        }
        false
    }

    fn wait(&mut self, mask: u32) -> bool {
        let mut state = lock(&self.state);
        state.waits = state.waits.wrapping_add(1);
        state.wait_mask |= mask;
        if state.awake[0] {
            state.awake[0] = false;
            return true;
        }
        false
    }

    fn add_cycles(&mut self, id: i32, cycles: i32) {
        let mut state = lock(&self.state);
        let target = if id == 0 { 1 } else { id };
        let Ok(target) = usize::try_from(target) else {
            return;
        };
        if let Some(posted) = state.cycles_posted.get_mut(target) {
            *posted = posted.wrapping_add(cycles);
            state.awake[target] = true;
        }
    }

    fn use_cycles(&mut self, id: i32, cycles: i32) -> i32 {
        let mut state = lock(&self.state);
        let Ok(index) = usize::try_from(id) else {
            return 0;
        };
        let Some(posted) = state.cycles_posted.get_mut(index) else {
            return 0;
        };
        *posted = posted.wrapping_sub(cycles);
        let remaining = *posted;
        if remaining <= 0 {
            state.awake[index] = false;
        }
        remaining
    }

    fn unused_cycles(&mut self, id: i32) -> i32 {
        let state = lock(&self.state);
        usize::try_from(id)
            .ok()
            .and_then(|id| state.cycles_posted.get(id).copied())
            .unwrap_or(0)
    }

    fn unload(&mut self, id: i32) {
        let mut state = lock(&self.state);
        state.unloads = state.unloads.wrapping_add(1);
        if let Ok(index) = usize::try_from(id) {
            if index != 0 {
                if let Some(posted) = state.cycles_posted.get_mut(index) {
                    *posted = 0;
                }
                state.wait_mask &= !(1 << index);
                if state.wait_mask == 0 && !state.awake[0] {
                    state.awake[0] = true;
                }
            } else {
                state.cycles_posted[0] = 0;
            }
        }
    }
}
