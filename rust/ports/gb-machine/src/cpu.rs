//! The SM83 `master` seams and the run loop from `gb.c`/`sm83.c`.
//!
//! The CPU crate owns its register file and callback boxes; this module connects those boxes
//! to the shared [`GbSystem`]. Every callback copies the live [`CpuState`] into the machine
//! before the unit code runs and copies the machine's version back afterwards, which is the
//! aliasing the C code has through `cpu` and `gb->cpu` without any `unsafe`.

use std::cell::RefCell;
use std::rc::Rc;

use sm83::{CpuState, ExecutionState, InterruptHandler, Memory, Sm83};

use crate::state::GbState;
use crate::system::{GbSystem, shared_system};

/// The `struct SM83Core*`/`struct GB*` pair.
pub type SharedSystem = Rc<RefCell<GbSystem>>;

struct CpuMemory {
    system: SharedSystem,
}

fn note_schedule(system: &mut GbSystem) {
    // `mTimingSchedule` lowers `*nextEvent` to the new deadline so the CPU stops at it.
    let delta = system.next_event_master_delta();
    if delta < system.cpu.next_event {
        system.cpu.next_event = delta;
    }
}

impl Memory for CpuMemory {
    fn cpu_load8(&mut self, cpu: &mut CpuState, address: u16) -> u8 {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        let value = system.with_memory(|memory, host| memory.cpu_load8(host, address));
        note_schedule(&mut system);
        *cpu = system.cpu;
        value
    }

    fn load8(&mut self, cpu: &mut CpuState, address: u16) -> u8 {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        let value = system.with_memory(|memory, host| memory.load8(host, address));
        note_schedule(&mut system);
        *cpu = system.cpu;
        value
    }

    fn store8(&mut self, cpu: &mut CpuState, address: u16, value: u8) {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        system.with_memory(|memory, host| memory.store8(host, address, value));
        note_schedule(&mut system);
        *cpu = system.cpu;
    }

    fn set_active_region(&mut self, cpu: &mut CpuState, address: u16) {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        system.with_memory(|memory, host| memory.set_active_region(host, address));
        note_schedule(&mut system);
        *cpu = system.cpu;
    }
}

struct CpuIrq {
    system: SharedSystem,
}

impl CpuIrq {
    fn with_system<T>(&mut self, cpu: &mut CpuState, f: impl FnOnce(&mut GbSystem) -> T) -> T {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        let result = f(&mut system);
        *cpu = system.cpu;
        result
    }

    fn with_schedule<T>(&mut self, cpu: &mut CpuState, f: impl FnOnce(&mut GbSystem) -> T) -> T {
        let mut system = self.system.borrow_mut();
        system.cpu = *cpu;
        let result = f(&mut system);
        note_schedule(&mut system);
        *cpu = system.cpu;
        result
    }
}

impl InterruptHandler for CpuIrq {
    fn reset(&mut self, cpu: &mut CpuState) {
        self.with_system(cpu, GbSystem::reset);
    }

    fn process_events(&mut self, cpu: &mut CpuState) {
        self.with_system(cpu, GbSystem::process_events);
    }

    fn set_interrupts(&mut self, cpu: &mut CpuState, enable: bool) {
        self.with_schedule(cpu, |system| system.set_interrupts(enable));
    }

    fn irq_vector(&mut self, cpu: &mut CpuState) -> u16 {
        self.with_system(cpu, GbSystem::irq_vector)
    }

    fn halt(&mut self, cpu: &mut CpuState) {
        self.with_system(cpu, GbSystem::halt);
    }

    fn stop(&mut self, cpu: &mut CpuState) {
        self.with_system(cpu, GbSystem::stop);
    }

    fn hit_illegal(&mut self, cpu: &mut CpuState) {
        self.with_system(cpu, GbSystem::illegal);
    }
}

/// A complete GB machine: the shared board plus the SM83 core driving it.
pub struct GbMachine {
    /// The shared machine (`struct GB`).
    pub system: SharedSystem,
    /// The CPU (`struct SM83Core`).
    pub cpu: Sm83,
}

impl Default for GbMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl GbMachine {
    /// `GBCreate` + `SM83Init` wiring: a board and a CPU whose seams reach it.
    #[must_use]
    pub fn new() -> Self {
        let system = shared_system();
        let cpu = Sm83::new(
            CpuMemory {
                system: system.clone(),
            },
            CpuIrq {
                system: system.clone(),
            },
        );
        Self { system, cpu }
    }

    /// Borrows the machine.
    pub fn system(&self) -> std::cell::Ref<'_, GbSystem> {
        self.system.borrow()
    }

    /// Borrows the machine mutably.
    pub fn system_mut(&mut self) -> std::cell::RefMut<'_, GbSystem> {
        self.system.borrow_mut()
    }

    /// Captures the full machine state, including the live CPU registers.
    pub fn save_state(&mut self) -> GbState {
        self.publish_cpu();
        self.system.borrow().save_state()
    }

    /// Restores a full machine state into both the board and the CPU.
    pub fn load_state(&mut self, state: &GbState) -> Result<(), crate::state::StateError> {
        self.system.borrow_mut().load_state(state)?;
        self.fetch_cpu();
        Ok(())
    }

    /// Copies the live CPU state into the machine (for inspection between runs).
    pub fn publish_cpu(&mut self) {
        self.system.borrow_mut().cpu = self.cpu.state;
    }

    /// Copies the machine's CPU state into the core (after external scheduler work).
    pub fn fetch_cpu(&mut self) {
        self.cpu.state = self.system.borrow().cpu;
    }

    /// `SM83Reset` + `GBReset`.
    pub fn reset(&mut self) {
        self.cpu.reset();
    }

    /// `SM83Run` (`_GBCoreRunLoop`).
    pub fn run_loop(&mut self) {
        self.cpu.run();
    }

    /// `_GBCoreStep`.
    pub fn step(&mut self) {
        loop {
            self.cpu.tick();
            if self.cpu.state.execution_state == ExecutionState::FETCH {
                break;
            }
        }
    }

    /// `_GBCoreRunFrame`.
    pub fn run_frame(&mut self) {
        let frame = self.system.borrow().frame_counter();
        while self.system.borrow().frame_counter() == frame {
            self.cpu.run();
        }
        self.publish_cpu();
    }

    /// Advances the machine clock without executing CPU instructions (event-only runs).
    pub fn advance(&mut self, cycles: i32) {
        let mut system = self.system.borrow_mut();
        system.advance_units(cycles);
        self.cpu.state = system.cpu;
    }

    /// The video frame counter.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.system.borrow().frame_counter()
    }

    /// `mTimingCurrentTime`.
    #[must_use]
    pub fn current_time(&self) -> i32 {
        self.system.borrow().current_time()
    }

    /// Replaces the key source (`gb->keySource`).
    pub fn set_keys(&mut self, keys: u8) {
        self.system.borrow_mut().key_source = keys;
    }

    /// The current key source.
    #[must_use]
    pub fn keys(&self) -> u8 {
        self.system.borrow().key_source
    }
}
