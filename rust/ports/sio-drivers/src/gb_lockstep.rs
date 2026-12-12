//! Rust port of `src/gb/sio/lockstep.c`.
//!
//! The GB link is a two-machine lockstep protocol built on `struct mLockstep`. Every machine
//! owns a [`Node`] (the `struct GBASIODriver`) and shares a [`GbLockstep`] coordinator that
//! owns the `mLockstep` phases, the player order and the byte queued by each side.
//!
//! The C node reaches into `node->p->d` (the `mLockstep`), `node->d.p` (its `GBSIO`) and the
//! machine timing. Here the shared half is behind `Rc<RefCell<...>>` and the machine half is a
//! [`Host`] object owned by the node. `signal`/`wait`/`addCycles`/`useCycles`/`unusedCycles`/
//! `unload` stay [`sync::LockstepCallbacks`], so a threaded board can plug in the same task
//! list the C core uses.

use std::sync::atomic::{AtomicI32, Ordering};
use std::cell::{RefCell, RefMut};
use std::rc::Rc;

use gb_peripherals::sio::{
    CYCLES_PER_TRANSFER, SioDriver, SioHost, sc_clock_speed, sc_is_enable,
};
use sync::{Lockstep, LockstepCallbacks, LockstepPhase};

/// `MAX_GBS`.
pub const MAX_GBS: usize = 2;
const LOCKSTEP_INCREMENT: i32 = 512;

/// The machine side of one node.
pub trait Host {
    /// `mTimingCurrentTime`.
    fn current_time(&self) -> i32;

    /// `mTimingSchedule(&timing, &node->event, cycles)`.
    fn schedule_event(&mut self, cycles: i32);

    /// `mTimingDeschedule(&timing, &node->event)`.
    fn deschedule_event(&mut self);

    /// `mTimingDeschedule(&timing, &sio->event)`.
    fn deschedule_sio_event(&mut self);

    /// `mTimingSchedule(&timing, &sio->event, 0)`.
    fn schedule_sio_event_now(&mut self);

    /// `sio->remainingBits = bits`.
    fn set_remaining_bits(&mut self, bits: i32);

    /// `sio->pendingSB = value`.
    fn set_pending_sb(&mut self, value: u8);

    /// `GBInterrupt(gb)`.
    fn interrupt(&mut self);

    /// `driver->p->period`.
    fn period(&self) -> i32;

    /// `driver->p->p->doubleSpeed` (0 or 1).
    fn double_speed(&self) -> i32;

    /// `driver->p->p->memory.io[GB_REG_SC]`.
    fn sc(&self) -> u8;

    /// Delay until the node's own event, when one is scheduled.
    fn next_event_delay(&self) -> Option<i32> {
        None
    }
}

struct Shared {
    lockstep: Lockstep,
    players: [Option<Rc<AtomicI32>>; MAX_GBS],
    pending_sb: [u8; MAX_GBS],
    master_claimed: bool,
}

fn lock_shared(shared: &Rc<RefCell<Shared>>) -> RefMut<'_, Shared> {
    shared.borrow_mut()
}

/// `GBSIOLockstepDetachNode` against the shared player table.
fn detach_from_shared(shared: &Rc<RefCell<Shared>>, id: &Rc<AtomicI32>) {
    let mut shared = lock_shared(shared);
    let attached = shared.lockstep.attached;
    if attached == 0 {
        return;
    }
    for i in 0..attached as usize {
        let matches = shared.players[i]
            .as_ref()
            .is_some_and(|player| Rc::ptr_eq(player, id));
        if !matches {
            continue;
        }
        for j in i + 1..attached as usize {
            shared.players[j - 1] = shared.players[j].take();
            if let Some(player) = &shared.players[j - 1] {
                player.store((j - 1) as i32, Ordering::SeqCst);
            }
        }
        shared.lockstep.attached -= 1;
        break;
    }
}

/// `struct GBSIOLockstep`.
pub struct GbLockstep {
    shared: Rc<RefCell<Shared>>,
}

impl Default for GbLockstep {
    fn default() -> Self {
        Self::new()
    }
}

impl GbLockstep {
    /// `GBSIOLockstepInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            shared: Rc::new(RefCell::new(Shared {
                lockstep: Lockstep::new(),
                players: [None, None],
                pending_sb: [0xFF; MAX_GBS],
                master_claimed: false,
            })),
        }
    }

    /// Installs the `mLockstep` callbacks (the C `mLockstep` function pointers).
    pub fn set_callbacks(&self, callbacks: Box<dyn LockstepCallbacks>) {
        lock_shared(&self.shared).lockstep.set_callbacks(Some(callbacks));
    }

    /// `GBSIOLockstepAttachNode`.
    pub fn attach(&self, node: &mut Node) -> bool {
        let mut shared = lock_shared(&self.shared);
        let attached = shared.lockstep.attached;
        if attached as usize >= MAX_GBS {
            return false;
        }
        shared.players[attached as usize] = Some(Rc::clone(&node.id));
        node.id.store(attached, Ordering::SeqCst);
        node.shared = Some(Rc::clone(&self.shared));
        shared.lockstep.attached += 1;
        true
    }

    /// `GBSIOLockstepDetachNode`.
    pub fn detach(&self, node: &Node) {
        detach_from_shared(&self.shared, &node.id);
    }

    /// `mLockstep::attached`.
    #[must_use]
    pub fn attached(&self) -> i32 {
        lock_shared(&self.shared).lockstep.attached
    }

    /// The current `mLockstep` phase.
    #[must_use]
    pub fn transfer_active(&self) -> LockstepPhase {
        lock_shared(&self.shared).lockstep.transfer_active
    }

    /// The transfer clock selected by the last master SC write.
    #[must_use]
    pub fn transfer_cycles(&self) -> i32 {
        lock_shared(&self.shared).lockstep.transfer_cycles
    }

    /// The byte queued by one node.
    #[must_use]
    pub fn pending_sb(&self, id: usize) -> u8 {
        lock_shared(&self.shared).pending_sb[id]
    }

    /// Whether a master transfer is claimed.
    #[must_use]
    pub fn master_claimed(&self) -> bool {
        lock_shared(&self.shared).master_claimed
    }
}

/// `struct GBSIOLockstepNode` as a `struct GBSIODriver`.
pub struct Node {
    host: Box<dyn Host>,
    shared: Option<Rc<RefCell<Shared>>>,
    id: Rc<AtomicI32>,
    next_event: i32,
    event_diff: i32,
    transfer_finished: bool,
}

impl Node {
    /// `GBSIOLockstepNodeCreate`; attach the node before installing it on a unit.
    #[must_use]
    pub fn new(host: Box<dyn Host>) -> Self {
        Self {
            host,
            shared: None,
            id: Rc::new(AtomicI32::new(0)),
            next_event: 0,
            event_diff: 0,
            transfer_finished: false,
        }
    }

    /// The node's current player id.
    #[must_use]
    pub fn id(&self) -> i32 {
        self.id.load(Ordering::SeqCst)
    }

    /// A shared handle to the player id, which changes when a node claims the master clock.
    #[must_use]
    pub fn id_handle(&self) -> Rc<AtomicI32> {
        Rc::clone(&self.id)
    }

    /// `node->nextEvent`.
    #[must_use]
    pub const fn next_event(&self) -> i32 {
        self.next_event
    }

    /// `node->eventDiff`.
    #[must_use]
    pub const fn event_diff(&self) -> i32 {
        self.event_diff
    }

    /// `node->transferFinished`.
    #[must_use]
    pub const fn transfer_finished(&self) -> bool {
        self.transfer_finished
    }

    /// `mTimingCurrentTime` of the owning machine.
    #[must_use]
    pub fn current_time(&self) -> i32 {
        self.host.current_time()
    }

    fn finish_transfer(&mut self, shared: &Shared) {
        if self.transfer_finished {
            return;
        }
        let id = self.id.load(Ordering::SeqCst) as usize;
        self.host.set_pending_sb(shared.pending_sb[1 - id]);
        if sc_is_enable(self.host.sc()) {
            self.host.set_remaining_bits(8);
            self.host.deschedule_sio_event();
            self.host.schedule_sio_event_now();
        }
        self.transfer_finished = true;
    }

    fn master_update(&mut self, shared: &mut Shared) -> i32 {
        let mut needs_to_wait = false;
        match shared.lockstep.transfer_active {
            LockstepPhase::Idle => {
                self.next_event = self.next_event.wrapping_add(LOCKSTEP_INCREMENT);
            }
            LockstepPhase::Starting => {
                // Start the transfer, but wait for the other GB to catch up.
                self.transfer_finished = false;
                needs_to_wait = true;
                shared.lockstep.transfer_active = LockstepPhase::Started;
                self.next_event = self.next_event.wrapping_add(4);
            }
            LockstepPhase::Started => {
                self.next_event = self.next_event.wrapping_add(4);
                shared.lockstep.transfer_active = LockstepPhase::Finishing;
            }
            LockstepPhase::Finishing => {
                // Split the cycles to avoid waiting too long.
                self.next_event = self.next_event.wrapping_add(
                    self.host.period() * (2 - self.host.double_speed()) - 8,
                );
                shared.lockstep.transfer_id = shared.lockstep.transfer_id.wrapping_add(1);
                needs_to_wait = true;
                shared.lockstep.transfer_active = LockstepPhase::Finished;
            }
            LockstepPhase::Finished => {
                self.finish_transfer(shared);
                shared.master_claimed = false;
                self.next_event = self.next_event.wrapping_add(LOCKSTEP_INCREMENT);
                shared.lockstep.transfer_active = LockstepPhase::Idle;
            }
        }

        let mut mask = 0u32;
        for i in 1..shared.lockstep.attached as usize {
            mask |= 1 << i;
        }
        if mask != 0 {
            if needs_to_wait {
                let _ = shared.lockstep.wait(mask);
            } else {
                shared.lockstep.signal(mask);
            }
        }
        // Tell the other GB it can continue up to where we were.
        let event_diff = self.event_diff;
        shared.lockstep.add_cycles(0, event_diff);
        if needs_to_wait { 0 } else { self.next_event }
    }

    fn slave_update(&mut self, shared: &mut Shared) -> i32 {
        let id = self.id.load(Ordering::SeqCst);
        let mut signal = false;
        match shared.lockstep.transfer_active {
            LockstepPhase::Idle => {
                shared.lockstep.add_cycles(id, LOCKSTEP_INCREMENT);
            }
            LockstepPhase::Starting | LockstepPhase::Finishing => {}
            LockstepPhase::Started => {
                if shared.lockstep.unused_cycles(id) <= self.event_diff {
                    self.transfer_finished = false;
                    signal = true;
                }
            }
            LockstepPhase::Finished => {
                if shared.lockstep.unused_cycles(id) <= self.event_diff {
                    self.finish_transfer(shared);
                    signal = true;
                }
            }
        }
        if signal {
            shared.lockstep.signal(1 << id);
        }
        0
    }

    /// `_GBSIOLockstepNodeProcessEvents`, the node-owned timing callback.
    pub fn run_event(&mut self, cycles_late: u32) {
        let Some(shared) = self.shared.clone() else {
            return;
        };
        let mut shared = lock_shared(&shared);
        if shared.lockstep.attached < 2 {
            let cycles = (CYCLES_PER_TRANSFER[0] >> 1) * (2 - self.host.double_speed())
                - cycles_late as i32;
            drop(shared);
            self.host.schedule_event(cycles);
            return;
        }

        let mut cycles;
        self.next_event = self.next_event.wrapping_sub(cycles_late as i32);
        if self.next_event <= 0 {
            let id = self.id.load(Ordering::SeqCst);
            if id == 0 {
                cycles = self.master_update(&mut shared);
            } else {
                cycles = self.slave_update(&mut shared);
                cycles = cycles.wrapping_add(
                    shared.lockstep.use_cycles(id, self.event_diff),
                );
            }
            self.event_diff = 0;
        } else {
            cycles = self.next_event;
        }
        drop(shared);

        if cycles > 0 {
            self.next_event = 0;
            self.event_diff = self.event_diff.wrapping_add(cycles);
            self.host.deschedule_event();
            self.host.schedule_event(cycles);
        } else {
            self.host.interrupt();
            self.host
                .schedule_event(cycles_late as i32 + 1);
        }
    }
}

impl SioDriver for Node {
    fn init(&mut self) -> bool {
        self.next_event = 0;
        self.event_diff = 0;
        self.transfer_finished = false;
        self.host.schedule_event(0);
        true
    }

    fn deinit(&mut self) {
        if let Some(shared) = self.shared.clone() {
            let mut shared = lock_shared(&shared);
            let id = self.id.load(Ordering::SeqCst);
            shared.lockstep.unload(id);
        }
        self.host.deschedule_event();
    }

    fn detach(&mut self) {
        if let Some(shared) = self.shared.clone() {
            detach_from_shared(&shared, &self.id);
        }
    }

    fn write_sb(&mut self, _host: &mut dyn SioHost, value: u8) {
        if let Some(shared) = self.shared.clone() {
            let id = self.id.load(Ordering::SeqCst) as usize;
            lock_shared(&shared).pending_sb[id] = value;
        }
    }

    fn next_event(&self) -> Option<i32> {
        self.host.next_event_delay()
    }

    fn run_event(&mut self, cycles_late: u32) {
        Node::run_event(self, cycles_late);
    }

    fn write_sc(&mut self, _host: &mut dyn SioHost, value: u8) -> u8 {
        let Some(shared) = self.shared.clone() else {
            return value;
        };
        let mut shared = lock_shared(&shared);
        if value & 0x81 == 0x81 && shared.lockstep.attached > 1 && !shared.master_claimed {
            shared.master_claimed = true;
            let id = self.id.load(Ordering::SeqCst);
            if id != 0 {
                if let Some(player0) = shared.players[0].clone() {
                    player0.store(1, Ordering::SeqCst);
                }
                self.id.store(0, Ordering::SeqCst);
                shared.players[1] = shared.players[0].take();
                shared.players[0] = Some(Rc::clone(&self.id));
                shared.pending_sb.swap(0, 1);
            }
            shared.lockstep.transfer_active = LockstepPhase::Starting;
            shared.lockstep.transfer_cycles =
                CYCLES_PER_TRANSFER[usize::from(sc_clock_speed(value))];
            drop(shared);
            self.host.deschedule_event();
            self.host.deschedule_sio_event();
            self.host.schedule_event(0);
        }
        value
    }
}

// Keep the SC bit helpers linked to the crate documentation/tests.
#[cfg(test)]
mod tests {
    use super::*;
    use gb_peripherals::sio::sc_is_shift_clock;

    #[test]
    fn lockstep_starts_idle_with_two_slots() {
        let lockstep = GbLockstep::new();
        assert_eq!(lockstep.attached(), 0);
        assert_eq!(lockstep.transfer_active(), LockstepPhase::Idle);
        assert_eq!(lockstep.pending_sb(0), 0xFF);
        assert!(!lockstep.master_claimed());
        assert_eq!(sc_clock_speed(0b10), 1);
        assert!(sc_is_enable(0x81));
        assert!(sc_is_shift_clock(0x81));
    }
}
