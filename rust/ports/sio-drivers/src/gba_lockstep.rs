//! Rust port of `src/gba/sio/lockstep.c`.
//!
//! The C driver is a lockstep peer for a multi-GBA link session: every machine owns a driver
//! and a private `mTiming`, and all drivers share one [`Coordinator`]. The coordinator keeps
//! the shared clock, the attached player order, the queued coordinator events and the data of
//! the transfer in flight.
//!
//! In C the coordinator reaches back into each driver through `player->driver->d.p` and
//! `player->driver->user`. Here those two pointers are one [`Host`] object per player: it owns
//! the I/O page, the driver event node, the SIO complete event and the sleep/wake side effects.
//! The coordinator therefore never needs a pointer to the driver itself, which keeps the
//! ownership acyclic.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gba_sio::{MAX_GBAS, SioDriver, SioMode, SioRegister, transfer_cycles};

/// `MAX_LOCKSTEP_EVENTS`: events a player can queue at once.
pub const MAX_LOCKSTEP_EVENTS: usize = 8;

const LOCKSTEP_INTERVAL: i32 = 4096;
const UNLOCKED_INTERVAL: i32 = 4096;
const HARD_SYNC_INTERVAL: i32 = 0x8_0000;
const TARGET_ALL: u32 = 0xF;
const TARGET_PRIMARY: u32 = 0x1;
const TARGET_SECONDARY: u32 = TARGET_ALL & !TARGET_PRIMARY;

/// `enum GBASIOLockstepEventType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventType {
    /// A player joined.
    Attach,
    /// A player left.
    Detach,
    /// The primary asked everyone to resynchronise.
    HardSync,
    /// A player changed transfer mode.
    ModeSet,
    /// A transfer started.
    TransferStart,
}

impl EventType {
    /// The value stored in savestates and coordinator flags.
    #[must_use]
    pub const fn bits(self) -> u32 {
        match self {
            Self::Attach => 0,
            Self::Detach => 1,
            Self::HardSync => 2,
            Self::ModeSet => 3,
            Self::TransferStart => 4,
        }
    }

    /// Reads the value stored in savestates and coordinator flags.
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        match bits & 7 {
            0 => Self::Attach,
            1 => Self::Detach,
            2 => Self::HardSync,
            3 => Self::ModeSet,
            _ => Self::TransferStart,
        }
    }
}

/// `struct GBASIOLockstepEvent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    /// Event kind.
    pub kind: EventType,
    /// `timestamp`, in the target player's local clock.
    pub timestamp: i32,
    /// The player that produced the event.
    pub player_id: i32,
    /// `mode`, for [`EventType::ModeSet`].
    pub mode: Option<SioMode>,
    /// `finishCycle`, for [`EventType::TransferStart`].
    pub finish_cycle: i32,
}

impl Event {
    const fn bare(kind: EventType, timestamp: i32, player_id: i32) -> Self {
        Self {
            kind,
            timestamp,
            player_id,
            mode: None,
            finish_cycle: 0,
        }
    }
}

/// The machine-side seam of one lockstep player.
///
/// This replaces the `struct GBASIO*` back-pointer (`driver->d.p`), the driver's `mTimingEvent`
/// node and `struct mLockstepUser*` (`driver->user`). Defaults model the C callbacks that are
/// absent: `requested_id` is a null `requestedId` callback and `player_id_changed` is a null
/// `playerIdChanged` callback.
pub trait Host {
    /// `mTimingCurrentTime(&driver->p->p->timing)`.
    fn current_time(&self) -> i32;

    /// `driver->p->mode`, read when the player is first inserted.
    fn mode(&self) -> SioMode;

    /// `mTimingIsScheduled(&timing, &driver->event)`.
    fn is_event_scheduled(&self) -> bool;

    /// `mTimingSchedule(&timing, &driver->event, cycles)`.
    fn schedule_event(&mut self, cycles: i32);

    /// `mTimingDeschedule(&timing, &driver->event)`.
    fn deschedule_event(&mut self);

    /// `memory.io[register]`.
    fn read_io(&self, register: SioRegister) -> u16;

    /// `sio->siocnt`.
    fn siocnt(&self) -> u16;

    /// Overwrites `sio->siocnt`.
    fn set_siocnt(&mut self, value: u16);

    /// `sio->rcnt`.
    fn rcnt(&self) -> u16;

    /// Overwrites `sio->rcnt`.
    fn set_rcnt(&mut self, value: u16);

    /// Schedules `sio->completeEvent`.
    fn schedule_complete(&mut self, cycles: i32);

    /// Deschedules `sio->completeEvent`.
    fn deschedule_complete(&mut self);

    /// `cpu->nextEvent = 0; GBAInterrupt(gba)`, the second half of `PlayerSleep`.
    fn interrupt_cpu(&mut self);

    /// `driver->user->sleep`.
    fn sleep(&mut self);

    /// `driver->user->wake`.
    fn wake(&mut self);

    /// Delay until the driver event, when one is scheduled.
    fn next_event_delay(&self) -> Option<i32> {
        None
    }

    /// `driver->user->requestedId`; `None` is a null callback.
    fn requested_id(&mut self) -> Option<i32> {
        None
    }

    /// `driver->user->playerIdChanged`; the default is a null callback.
    fn player_id_changed(&mut self, _id: i32) {}
}

/// Shared player host handle.
pub type HostRef = Arc<Mutex<Box<dyn Host>>>;

fn lock_host(host: &HostRef) -> MutexGuard<'_, Box<dyn Host>> {
    host.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_coordinator(coordinator: &Arc<Mutex<Coordinator>>) -> MutexGuard<'_, Coordinator> {
    coordinator
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn set(word: u16, bit: u32, on: bool) -> u16 {
    if on {
        word | (1 << bit)
    } else {
        word & !(1 << bit)
    }
}

fn set_n(word: u16, start: u32, size: u32, value: u16) -> u16 {
    let mask = ((1u16 << size) - 1) << start;
    (word & !mask) | ((value << start) & mask)
}

/// Per-player state (`struct GBASIOLockstepPlayer` without the driver pointer).
#[derive(Clone)]
struct Player {
    player_id: i32,
    mode: SioMode,
    /// `otherModes` holds C enum values; `-1` is the C `(enum GBASIOMode) -1`.
    other_modes: [i16; MAX_GBAS],
    asleep: bool,
    cycle_offset: i32,
    queue: Vec<Event>,
    data_received: bool,
    host: HostRef,
}

impl Player {
    fn new(mode: SioMode, host: HostRef) -> Self {
        Self {
            player_id: -1,
            mode,
            other_modes: [SioMode::Normal8.bits() as i16; MAX_GBAS],
            asleep: false,
            cycle_offset: 0,
            queue: Vec::new(),
            data_received: false,
            host,
        }
    }
}

/// A public view of one player, for boards and tests.
#[derive(Clone, Debug)]
pub struct PlayerInfo {
    /// `playerId`.
    pub player_id: i32,
    /// The player's current mode.
    pub mode: SioMode,
    /// `otherModes`, as C enum values.
    pub other_modes: [i16; MAX_GBAS],
    /// `asleep`.
    pub asleep: bool,
    /// `cycleOffset`.
    pub cycle_offset: i32,
    /// The queued coordinator events.
    pub queue: Vec<Event>,
    /// `dataReceived`.
    pub data_received: bool,
}

/// `struct GBASIOLockstepCoordinator` and its player table.
pub struct Coordinator {
    players: BTreeMap<u32, Player>,
    next_id: u32,
    attached_players: [u32; MAX_GBAS],
    n_attached: usize,
    waiting: u32,
    transfer_active: bool,
    transfer_mode: SioMode,
    cycle: i32,
    next_hard_sync: i32,
    multi_data: [u16; 4],
    normal_data: [u32; 4],
}

impl Default for Coordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl Coordinator {
    /// `GBASIOLockstepCoordinatorInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            players: BTreeMap::new(),
            next_id: 0,
            attached_players: [0; MAX_GBAS],
            n_attached: 0,
            waiting: 0,
            transfer_active: false,
            transfer_mode: SioMode::Normal8,
            cycle: 0,
            next_hard_sync: 0,
            multi_data: [0; 4],
            normal_data: [0; 4],
        }
    }

    /// `GBASIOLockstepCoordinatorDeinit`; the map owns the players.
    pub fn deinit(&mut self) {
        self.players.clear();
    }

    /// `GBASIOLockstepCoordinatorAttach`.
    ///
    /// The C function aborts when the driver is already attached elsewhere; this returns
    /// `false` instead (and leaves the driver untouched).
    pub fn attach(coordinator: &Arc<Mutex<Self>>, driver: &mut LockstepDriver) -> bool {
        if let Some(current) = &driver.coordinator
            && !Arc::ptr_eq(current, coordinator)
        {
            return false;
        }
        driver.coordinator = Some(Arc::clone(coordinator));
        true
    }

    /// `GBASIOLockstepCoordinatorDetach`.
    pub fn detach(coordinator: &Arc<Mutex<Self>>, driver: &mut LockstepDriver) {
        if driver
            .coordinator
            .as_ref()
            .is_none_or(|current| !Arc::ptr_eq(current, coordinator))
        {
            return;
        }
        if driver.lockstep_id != 0 {
            let mut c = lock_coordinator(coordinator);
            if c.players.contains_key(&driver.lockstep_id) {
                c.remove_player(driver.lockstep_id);
            }
        }
        driver.coordinator = None;
    }

    /// `GBASIOLockstepCoordinatorAttached`.
    #[must_use]
    pub fn attached(&self) -> usize {
        self.players.len()
    }

    /// The `attachedPlayers` slots.
    #[must_use]
    pub const fn attached_players(&self) -> [u32; MAX_GBAS] {
        self.attached_players
    }

    /// `nAttached`.
    #[must_use]
    pub const fn n_attached(&self) -> usize {
        self.n_attached
    }

    /// `waiting`.
    #[must_use]
    pub const fn waiting(&self) -> u32 {
        self.waiting
    }

    /// `transferActive`.
    #[must_use]
    pub const fn transfer_active(&self) -> bool {
        self.transfer_active
    }

    /// `transferMode`.
    #[must_use]
    pub const fn transfer_mode(&self) -> SioMode {
        self.transfer_mode
    }

    /// The shared `cycle`.
    #[must_use]
    pub const fn cycle(&self) -> i32 {
        self.cycle
    }

    /// `nextHardSync`.
    #[must_use]
    pub const fn next_hard_sync(&self) -> i32 {
        self.next_hard_sync
    }

    /// `multiData`.
    #[must_use]
    pub const fn multi_data(&self) -> [u16; 4] {
        self.multi_data
    }

    /// `normalData`.
    #[must_use]
    pub const fn normal_data(&self) -> [u32; 4] {
        self.normal_data
    }

    /// A snapshot of one player.
    #[must_use]
    pub fn player(&self, lockstep_id: u32) -> Option<PlayerInfo> {
        self.players.get(&lockstep_id).map(|player| PlayerInfo {
            player_id: player.player_id,
            mode: player.mode,
            other_modes: player.other_modes,
            asleep: player.asleep,
            cycle_offset: player.cycle_offset,
            queue: player.queue.clone(),
            data_received: player.data_received,
        })
    }

    fn host(&self, lockstep_id: u32) -> Option<HostRef> {
        self.players.get(&lockstep_id).map(|p| Arc::clone(&p.host))
    }

    fn time(host: &HostRef) -> i32 {
        lock_host(host).current_time()
    }

    fn player_time(&self, lockstep_id: u32) -> i32 {
        match self.players.get(&lockstep_id) {
            Some(player) => Self::time(&player.host).wrapping_sub(player.cycle_offset),
            None => 0,
        }
    }

    fn until_next_sync(&self, lockstep_id: u32) -> i32 {
        let mut cycle = self.cycle.wrapping_sub(self.player_time(lockstep_id));
        let player_id = self.players.get(&lockstep_id).map_or(0, |p| p.player_id);
        if player_id == 0 {
            cycle = cycle.wrapping_add(if self.n_attached < 2 {
                UNLOCKED_INTERVAL
            } else {
                LOCKSTEP_INTERVAL
            });
        }
        cycle
    }

    fn advance_cycle(&mut self, lockstep_id: u32) {
        let new_cycle = self.player_time(lockstep_id);
        let delta = new_cycle.wrapping_sub(self.cycle);
        self.next_hard_sync = self.next_hard_sync.wrapping_sub(delta);
        self.cycle = new_cycle;
    }

    fn player_wake(&mut self, lockstep_id: u32) {
        if let Some(player) = self.players.get_mut(&lockstep_id) {
            if !player.asleep {
                return;
            }
            player.asleep = false;
            let host = Arc::clone(&player.host);
            lock_host(&host).wake();
        }
    }

    fn player_sleep(&mut self, lockstep_id: u32) {
        if let Some(player) = self.players.get_mut(&lockstep_id) {
            if player.asleep {
                return;
            }
            player.asleep = true;
            let host = Arc::clone(&player.host);
            let mut host = lock_host(&host);
            host.sleep();
            host.interrupt_cpu();
        }
    }

    fn wake_players(&mut self) {
        for i in 1..self.n_attached {
            let pid = self.attached_players[i];
            if pid != 0 {
                self.player_wake(pid);
            }
        }
    }

    fn wait_on_players(&mut self, lockstep_id: u32) {
        let player_id = self.players.get(&lockstep_id).map_or(0, |p| p.player_id);
        if player_id != 0 || self.n_attached < 2 {
            return;
        }
        self.advance_cycle(lockstep_id);
        self.waiting = ((1u32 << self.n_attached) - 1) & !TARGET_PRIMARY;
        self.player_sleep(lockstep_id);
        self.wake_players();
    }

    fn ack_player(&mut self, lockstep_id: u32) {
        let player_id = self.players.get(&lockstep_id).map_or(0, |p| p.player_id);
        if player_id == 0 {
            return;
        }
        self.waiting &= !(1u32 << (player_id as u32));
        if self.waiting == 0 {
            if self.transfer_active {
                for i in 0..self.n_attached {
                    let pid = self.attached_players[i];
                    if let Some(player) = self.players.get_mut(&pid) {
                        player.data_received = true;
                    }
                }
                self.transfer_active = false;
            }
            let runner = self.attached_players[0];
            self.player_wake(runner);
        }
        self.player_sleep(lockstep_id);
    }

    fn abort_transfer(&mut self, lockstep_id: u32) {
        self.transfer_active = false;
        self.waiting = 0;
        let player_id = self.players.get(&lockstep_id).map_or(0, |p| p.player_id);
        if player_id != 0 {
            let runner = self.attached_players[0];
            self.player_wake(runner);
        } else {
            self.wake_players();
        }
    }

    fn enqueue(&mut self, event: &Event, target: u32) {
        for i in 0..self.n_attached {
            if target & (1 << i) == 0 {
                continue;
            }
            let lockstep_id = self.attached_players[i];
            let Some(player) = self.players.get_mut(&lockstep_id) else {
                continue;
            };
            if player.queue.len() >= MAX_LOCKSTEP_EVENTS {
                continue;
            }
            let position = player
                .queue
                .iter()
                .position(|queued| event.timestamp < queued.timestamp)
                .unwrap_or(player.queue.len());
            player.queue.insert(position, *event);
        }
    }

    fn set_ready(&mut self, lockstep_id: u32, player_id: i32, mode: Option<SioMode>) {
        let Some(host) = self.host(lockstep_id) else {
            return;
        };
        if let Some(player) = self.players.get_mut(&lockstep_id) {
            if !(0..MAX_GBAS as i32).contains(&player_id) {
                return;
            }
            player.other_modes[player_id as usize] =
                mode.map_or(-1, |mode| mode.bits() as i16);
        }
        let Some(player) = self.players.get(&lockstep_id) else {
            return;
        };
        let ready = (0..self.n_attached).all(|i| {
            player.other_modes[i] == player.mode.bits() as i16
        });
        if player.mode == SioMode::Multi {
            let mut host = lock_host(&host);
            let siocnt = host.siocnt();
            host.set_siocnt(set(siocnt, 3, ready));
            let rcnt = host.rcnt();
            host.set_rcnt(set(rcnt, 1, ready));
        }
    }

    fn set_data(&mut self, id: u32, lockstep_id: u32) {
        let Some(host) = self.host(lockstep_id) else {
            return;
        };
        match self.transfer_mode {
            SioMode::Multi => {
                self.multi_data[id as usize] = lock_host(&host).read_io(SioRegister::SiomltSend);
            }
            SioMode::Normal8 => {
                self.normal_data[id as usize] =
                    u32::from(lock_host(&host).read_io(SioRegister::SiomltSend));
            }
            SioMode::Normal32 => {
                let host = lock_host(&host);
                self.normal_data[id as usize] =
                    u32::from(host.read_io(SioRegister::Siomulti0))
                        | (u32::from(host.read_io(SioRegister::Siomulti1)) << 16);
            }
            SioMode::Uart | SioMode::Gpio | SioMode::JoyBus => {}
        }
    }

    fn hard_sync(&mut self, lockstep_id: u32) {
        let timestamp = self.player_time(lockstep_id);
        let event = Event::bare(EventType::HardSync, timestamp, 0);
        self.enqueue(&event, TARGET_SECONDARY);
        self.wait_on_players(lockstep_id);
    }

    fn reconfig(&mut self) {
        self.attached_players = [0; MAX_GBAS];
        let players = self.players.len();
        if players == 0 {
            self.n_attached = 0;
            return;
        }
        if players == 1 {
            let (&key, player) = self.players.iter().next().expect("one player");
            self.attached_players[0] = key;
            self.cycle = Self::time(&player.host);
            self.next_hard_sync = HARD_SYNC_INTERVAL;
            let mode = player.mode;
            if player.player_id != 0 {
                let host = Arc::clone(&player.host);
                let player = self.players.get_mut(&key).expect("player");
                player.player_id = 0;
                lock_host(&host).player_id_changed(0);
            }
            if !self.transfer_active {
                self.transfer_mode = mode;
            }
        } else {
            let mut preferences: [Vec<u32>; MAX_GBAS] = Default::default();
            let mut seen = 0usize;
            for (&key, player) in &self.players {
                if seen >= MAX_GBAS {
                    break;
                }
                let requested = {
                    let mut host = lock_host(&player.host);
                    host.requested_id().unwrap_or(MAX_GBAS as i32 - 1)
                };
                if requested < 0 {
                    continue;
                }
                let requested = (requested as usize).min(MAX_GBAS - 1);
                preferences[requested].push(key);
                seen += 1;
            }

            seen = 0;
            for i in 0..MAX_GBAS {
                for list in &mut preferences[..=i] {
                    while !list.is_empty() && seen < MAX_GBAS {
                        let key = list.remove(0);
                        let Some(player) = self.players.get_mut(&key) else {
                            continue;
                        };
                        self.attached_players[seen] = key;
                        if player.player_id != seen as i32 {
                            player.player_id = seen as i32;
                            let host = Arc::clone(&player.host);
                            lock_host(&host).player_id_changed(seen as i32);
                        }
                        seen += 1;
                    }
                }
            }
        }

        let mut n_attached = 0;
        for i in 0..MAX_GBAS {
            let pid = self.attached_players[i];
            if pid == 0 {
                continue;
            }
            if !self.players.contains_key(&pid) {
                self.attached_players[i] = 0;
            } else {
                n_attached += 1;
            }
        }
        self.n_attached = n_attached;
    }

    fn remove_player(&mut self, lockstep_id: u32) {
        let timestamp = self.player_time(lockstep_id);
        let player_id = self.players.get(&lockstep_id).map_or(-1, |p| p.player_id);
        let event = Event::bare(EventType::Detach, timestamp, player_id);
        self.enqueue(&event, TARGET_ALL & !(1u32 << (player_id.max(0) as u32)));
        self.waiting = 0;
        self.transfer_active = false;
        self.players.remove(&lockstep_id);
        self.reconfig();
        let runner = self.attached_players[0];
        if runner != 0 {
            self.player_wake(runner);
        }
    }
}

/// `struct GBASIOLockstepDriver` without the raw driver/coordinator pointers.
pub struct LockstepDriver {
    coordinator: Option<Arc<Mutex<Coordinator>>>,
    host: HostRef,
    lockstep_id: u32,
}

impl LockstepDriver {
    /// `GBASIOLockstepDriverCreate` plus the coordinator attachment.
    #[must_use]
    pub fn new(host: HostRef) -> Self {
        Self {
            coordinator: None,
            host,
            lockstep_id: 0,
        }
    }

    /// Attaches the driver to `coordinator` (`GBASIOLockstepCoordinatorAttach`).
    pub fn attach(&mut self, coordinator: &Arc<Mutex<Coordinator>>) -> bool {
        Coordinator::attach(coordinator, self)
    }

    /// Detaches the driver (`GBASIOLockstepCoordinatorDetach`).
    pub fn detach(&mut self, coordinator: &Arc<Mutex<Coordinator>>) {
        Coordinator::detach(coordinator, self);
    }

    /// The driver's `lockstepId` (zero when not reset yet).
    #[must_use]
    pub const fn lockstep_id(&self) -> u32 {
        self.lockstep_id
    }

    /// The `GBASIOLockstepDriverId` value (`0x6B636F4C`).
    #[must_use]
    pub const fn driver_id(&self) -> u32 {
        0x6B63_6F4C
    }

    /// The coordinator this driver is attached to.
    #[must_use]
    pub fn coordinator(&self) -> Option<&Arc<Mutex<Coordinator>>> {
        self.coordinator.as_ref()
    }

    /// `_lockstepEvent`: the driver-owned timing callback.
    ///
    /// The host must call this when its driver event fires.
    pub fn run_event(&mut self, cycles_late: u32) {
        let Some(coordinator) = self.coordinator.clone() else {
            return;
        };
        let host = Arc::clone(&self.host);
        let lockstep_id = self.lockstep_id;
        let mut c = lock_coordinator(&coordinator);
        if !c.players.contains_key(&lockstep_id) {
            return;
        }

        let mut was_detach = false;
        if let Some(event) = c.players[&lockstep_id].queue.first()
            && event.kind == EventType::Detach
        {
            was_detach = true;
        }

        let time = Coordinator::time(&host);
        let player_id = c.players[&lockstep_id].player_id;
        if player_id == 0 && time.wrapping_sub(c.cycle) >= 0 {
            c.advance_cycle(lockstep_id);
            if !c.transfer_active {
                c.wake_players();
            }
            if c.next_hard_sync < 0 {
                if c.waiting == 0 {
                    c.hard_sync(lockstep_id);
                }
                c.next_hard_sync = c.next_hard_sync.wrapping_add(HARD_SYNC_INTERVAL);
            }
        }

        let mut next_event = c.until_next_sync(lockstep_id);
        while let Some(event) = c.players[&lockstep_id].queue.first().copied() {
            let now = Coordinator::time(&host);
            if event.timestamp.wrapping_sub(now) > 0 {
                break;
            }
            if let Some(player) = c.players.get_mut(&lockstep_id) {
                player.queue.remove(0);
            }
            let reply_time = Coordinator::time(&host);
            let mut reply = Event {
                kind: EventType::ModeSet,
                timestamp: reply_time,
                player_id,
                mode: None,
                finish_cycle: 0,
            };
            match event.kind {
                EventType::Attach => {
                    c.set_ready(lockstep_id, event.player_id, None);
                    if player_id == 0 {
                        let siocnt = lock_host(&host).siocnt();
                        lock_host(&host).set_siocnt(set(siocnt, 2, false));
                    }
                    reply.mode = Some(c.players[&lockstep_id].mode);
                    reply.kind = EventType::ModeSet;
                    let target = 1u32 << (event.player_id.max(0) as u32);
                    c.enqueue(&reply, target);
                }
                EventType::HardSync => {
                    c.ack_player(lockstep_id);
                }
                EventType::TransferStart => {
                    c.set_data(player_id as u32, lockstep_id);
                    let now = Coordinator::time(&host);
                    next_event = event
                        .finish_cycle
                        .wrapping_sub(now)
                        .wrapping_sub(cycles_late as i32);
                    let siocnt = lock_host(&host).siocnt();
                    lock_host(&host).set_siocnt(siocnt | 0x80);
                    let mut host = lock_host(&host);
                    host.deschedule_complete();
                    host.schedule_complete(next_event);
                    drop(host);
                    c.ack_player(lockstep_id);
                }
                EventType::ModeSet => {
                    let mode = event.mode;
                    if c.transfer_active
                        && c.players[&lockstep_id].mode
                            != mode.unwrap_or(c.players[&lockstep_id].mode)
                    {
                        c.abort_transfer(lockstep_id);
                    }
                    c.set_ready(lockstep_id, event.player_id, mode);
                    if event.player_id == 0 {
                        c.ack_player(lockstep_id);
                    }
                }
                EventType::Detach => {
                    c.set_ready(lockstep_id, event.player_id, None);
                    let mode = c.players[&lockstep_id].mode;
                    c.set_ready(lockstep_id, player_id, Some(mode));
                    reply.mode = Some(mode);
                    reply.kind = EventType::ModeSet;
                    let target = TARGET_ALL & !(1u32 << (event.player_id.max(0) as u32));
                    c.enqueue(&reply, target);
                    if mode == SioMode::Multi {
                        let mut host = lock_host(&host);
                        let siocnt = host.siocnt();
                        let siocnt = set_n(siocnt, 4, 2, player_id.max(0) as u16);
                        let siocnt = set(siocnt, 2, player_id != 0 || c.n_attached < 2);
                        host.set_siocnt(siocnt);
                    }
                    was_detach = true;
                }
            }
        }

        let now = Coordinator::time(&host);
        if let Some(event) = c.players[&lockstep_id].queue.first()
            && event.timestamp.wrapping_sub(now) < next_event
        {
            next_event = event.timestamp.wrapping_sub(now);
        }

        if player_id != 0 && next_event <= LOCKSTEP_INTERVAL {
            let queue_empty = c.players[&lockstep_id].queue.is_empty();
            if queue_empty || was_detach {
                c.player_sleep(lockstep_id);
                if next_event < 4 {
                    next_event = 4;
                }
            }
        }
        drop(c);
        lock_host(&host).schedule_event(next_event);
    }

    fn reset_driver(&mut self) {
        let Some(coordinator) = self.coordinator.clone() else {
            return;
        };
        let host = Arc::clone(&self.host);
        let mut c = lock_coordinator(&coordinator);

        if self.lockstep_id == 0 {
            let new_id = loop {
                if c.next_id == u32::MAX {
                    c.next_id = 0;
                }
                c.next_id = c.next_id.wrapping_add(1);
                if !c.players.contains_key(&c.next_id) {
                    break c.next_id;
                }
            };
            let mode = lock_host(&host).mode();
            c.players.insert(new_id, Player::new(mode, Arc::clone(&host)));
            self.lockstep_id = new_id;
            c.reconfig();
            let now = Coordinator::time(&host);
            let cycle = c.cycle;
            if let Some(player) = c.players.get_mut(&new_id) {
                player.cycle_offset = now.wrapping_sub(cycle);
            }
            let player_id = c.players[&new_id].player_id;
            if player_id != 0 {
                let event = Event::bare(EventType::Attach, Coordinator::time(&host), player_id);
                let target = TARGET_ALL & !(1u32 << (player_id.max(0) as u32));
                c.enqueue(&event, target);
            }
        } else {
            let now = Coordinator::time(&host);
            let cycle = c.cycle;
            if let Some(player) = c.players.get_mut(&self.lockstep_id) {
                player.cycle_offset = now.wrapping_sub(cycle);
            }
        }

        if c.transfer_active {
            c.abort_transfer(self.lockstep_id);
            if let Some(player) = c.players.get_mut(&self.lockstep_id) {
                player.asleep = false;
            }
        }
        let player_id = c.players.get(&self.lockstep_id).map_or(0, |p| p.player_id);
        if player_id == 0 && c.n_attached > 1 {
            c.waiting = 0;
            if let Some(player) = c.players.get_mut(&self.lockstep_id) {
                player.asleep = false;
            }
            c.wake_players();
        }

        if lock_host(&host).is_event_scheduled() {
            return;
        }

        let mode = c.players.get(&self.lockstep_id).map_or(SioMode::Normal8, |p| p.mode);
        c.set_ready(self.lockstep_id, player_id, Some(mode));
        let next_event = if c.players.len() == 1 {
            c.cycle = Coordinator::time(&host);
            LOCKSTEP_INTERVAL
        } else {
            let transfer_mode = c.transfer_mode;
            c.set_ready(self.lockstep_id, 0, Some(transfer_mode));
            c.until_next_sync(self.lockstep_id)
        };
        drop(c);
        lock_host(&host).schedule_event(next_event);
    }
}

impl SioDriver for LockstepDriver {
    fn init(&mut self) -> bool {
        self.reset_driver();
        true
    }

    fn deinit(&mut self) {
        if let Some(coordinator) = self.coordinator.clone() {
            let mut c = lock_coordinator(&coordinator);
            if self.lockstep_id != 0 && c.players.contains_key(&self.lockstep_id) {
                c.remove_player(self.lockstep_id);
            }
            drop(c);
        }
        lock_host(&self.host).deschedule_event();
        self.lockstep_id = 0;
    }

    fn reset(&mut self) {
        self.reset_driver();
    }

    fn set_mode(&mut self, mode: SioMode) {
        let Some(coordinator) = self.coordinator.clone() else {
            return;
        };
        let lockstep_id = self.lockstep_id;
        let mut c = lock_coordinator(&coordinator);
        let Some(player) = c.players.get(&lockstep_id) else {
            return;
        };
        let old_mode = player.mode;
        if mode == old_mode {
            return;
        }
        let player_id = player.player_id;
        c.players.get_mut(&lockstep_id).expect("player").mode = mode;
        let timestamp = c.player_time(lockstep_id);
        let event = Event {
            kind: EventType::ModeSet,
            timestamp,
            player_id,
            mode: Some(mode),
            finish_cycle: 0,
        };
        if player_id == 0 {
            c.transfer_mode = mode;
            c.wait_on_players(lockstep_id);
        }
        c.set_ready(lockstep_id, player_id, Some(mode));
        let target = TARGET_ALL & !(1u32 << (player_id.max(0) as u32));
        c.enqueue(&event, target);
    }

    fn handles_mode(&mut self, _mode: SioMode) -> bool {
        true
    }

    fn connected_devices(&mut self) -> i32 {
        let Some(coordinator) = self.coordinator.clone() else {
            return 0;
        };
        if self.lockstep_id == 0 {
            return 0;
        }
        let c = lock_coordinator(&coordinator);
        c.n_attached as i32 - 1
    }

    fn device_id(&mut self) -> Option<i32> {
        let coordinator = self.coordinator.clone()?;
        let c = lock_coordinator(&coordinator);
        let player_id = c
            .players
            .get(&self.lockstep_id)
            .map_or(0, |player| player.player_id.max(0));
        Some(player_id)
    }

    fn write_siocnt(&mut self, value: u16) -> Option<u16> {
        Some(value)
    }

    fn write_rcnt(&mut self, value: u16) -> Option<u16> {
        Some(value)
    }

    fn start(&mut self) -> Option<bool> {
        let Some(coordinator) = self.coordinator.clone() else {
            return Some(false);
        };
        let host = Arc::clone(&self.host);
        let lockstep_id = self.lockstep_id;
        let mut c = lock_coordinator(&coordinator);
        if c.transfer_active {
            return Some(false);
        }
        if c.n_attached < 2 {
            return Some(false);
        }
        let Some(player) = c.players.get(&lockstep_id) else {
            return Some(false);
        };
        if player.player_id != 0 {
            return Some(false);
        }
        let mode = player.mode;
        c.multi_data = [0xFFFF; 4];
        c.set_data(0, lockstep_id);
        let timestamp = c.player_time(lockstep_id);
        let siocnt = lock_host(&host).siocnt();
        let cycles = transfer_cycles(mode, siocnt, c.n_attached as i32 - 1);
        let event = Event {
            kind: EventType::TransferStart,
            timestamp,
            player_id: 0,
            mode: None,
            finish_cycle: timestamp.wrapping_add(cycles),
        };
        c.enqueue(&event, TARGET_SECONDARY);
        c.wait_on_players(lockstep_id);
        c.transfer_active = true;
        Some(true)
    }

    fn finish_multiplayer(&mut self) -> Option<[u16; 4]> {
        let coordinator = self.coordinator.clone()?;
        let mut c = lock_coordinator(&coordinator);
        let mut data = [0u16; 4];
        if c.transfer_mode == SioMode::Multi {
            let Some(player_id) = c.players.get(&self.lockstep_id).map(|p| p.player_id) else {
                return Some(data);
            };
            let received = c.players[&self.lockstep_id].data_received;
            if received {
                data = c.multi_data;
            } else {
                data = [0xFFFF; 4];
            }
            c.players.get_mut(&self.lockstep_id).expect("player").data_received = false;
            if player_id == 0 {
                c.hard_sync(self.lockstep_id);
            }
        }
        Some(data)
    }

    fn finish_normal8(&mut self) -> Option<u8> {
        let coordinator = self.coordinator.clone()?;
        let mut c = lock_coordinator(&coordinator);
        let mut data = 0xFFu8;
        if c.transfer_mode == SioMode::Normal8 {
            let player_id = c.players.get(&self.lockstep_id).map(|p| p.player_id)?;
            let received = c.players[&self.lockstep_id].data_received;
            if player_id > 0 && received {
                data = c.normal_data[(player_id - 1) as usize] as u8;
            }
            c.players.get_mut(&self.lockstep_id).expect("player").data_received = false;
            if player_id == 0 {
                c.hard_sync(self.lockstep_id);
            }
        }
        Some(data)
    }

    fn next_event(&self) -> Option<i32> {
        lock_host(&self.host).next_event_delay()
    }

    fn run_event(&mut self, cycles_late: u32) {
        LockstepDriver::run_event(self, cycles_late);
    }

    fn finish_normal32(&mut self) -> Option<u32> {
        let coordinator = self.coordinator.clone()?;
        let mut c = lock_coordinator(&coordinator);
        let mut data = 0xFFFF_FFFFu32;
        if c.transfer_mode == SioMode::Normal32 {
            let player_id = c.players.get(&self.lockstep_id).map(|p| p.player_id)?;
            let received = c.players[&self.lockstep_id].data_received;
            if player_id > 0 && received {
                data = c.normal_data[(player_id - 1) as usize];
            }
            c.players.get_mut(&self.lockstep_id).expect("player").data_received = false;
            if player_id == 0 {
                c.hard_sync(self.lockstep_id);
            }
        }
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_type_round_trips() {
        for (kind, bits) in [
            (EventType::Attach, 0),
            (EventType::Detach, 1),
            (EventType::HardSync, 2),
            (EventType::ModeSet, 3),
            (EventType::TransferStart, 4),
        ] {
            assert_eq!(kind.bits(), bits);
            assert_eq!(EventType::from_bits(bits), kind);
        }
    }
}
