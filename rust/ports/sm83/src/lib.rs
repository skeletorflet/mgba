#![forbid(unsafe_code)]
//! Rust port of mGBA's SM83 CPU frame, from `src/sm83/sm83.c`,
//! `src/sm83/isa-sm83.c` and `include/mgba/internal/sm83/sm83.h`.
//!
//! [`Sm83`] owns the register file, the execution pipeline (`executionState`, `index`, `bus`,
//! `condition`, `instruction`), the cycle counters and the interrupt-pending latch. The rest of
//! the CPU's environment is behind two seams: [`Memory`] is the `struct SM83Memory` callback
//! table and [`InterruptHandler`] is `struct SM83InterruptHandler`. [`CpuComponent`] mirrors the
//! `master`/`components` slots driven by `SM83Init`, `SM83Deinit` and the hotplug entry points.
//!
//! A tick is one M-cycle: [`Sm83::tick`] performs exactly one `_SM83TickInternal` step plus the
//! event hooks around it, and [`Sm83::run`] is `SM83Run`. Instructions are serialized through
//! `instruction`, a small packed kind/argument pair that takes the place of the C function
//! pointers; every execution-state transition, bus cycle and callback ordering matches the C
//! original, including the `CALL` stack-pointer shuffle, the split `ADD HL` carry, the
//! `PUSH AF`/`POP AF` flag masking and the interrupt entry sequence.
//!
//! The flag byte keeps the C bit layout: bit 4 carry, bit 5 half-carry, bit 6 subtract, bit 7
//! zero, bits 0–3 unused. Instructions only write named flag bits, so the unused nibble survives
//! exactly as it does through the C bitfields (and `POP AF` masks it with `0xF0`).

mod isa;
mod state;

pub use state::{CpuState, ExecutionState, Flags, RegisterFile};

use isa::Instruction;

/// Module-level copies of the state values, for `match` patterns.
const FETCH: u8 = 3;
const MEMORY_LOAD: u8 = 7;
const MEMORY_STORE: u8 = 11;
const READ_PC: u8 = 15;
const STALL: u8 = 19;
const HALT_BUG: u8 = 27;

/// The memory callback table the CPU reaches through `struct SM83Memory`.
///
/// The C callbacks receive the CPU so a board can inspect the PC and the active region. Here the
/// caller passes [`CpuState`] explicitly, which keeps the core safe while preserving the same
/// call sites and ordering.
pub trait Memory {
    /// `cpuLoad8(cpu, address)`: an instruction fetch.
    fn cpu_load8(&mut self, cpu: &mut CpuState, address: u16) -> u8;
    /// `load8(cpu, address)`: a data read.
    fn load8(&mut self, cpu: &mut CpuState, address: u16) -> u8;
    /// `store8(cpu, address, value)`: a data write.
    fn store8(&mut self, cpu: &mut CpuState, address: u16, value: u8);
    /// `setActiveRegion(cpu, address)`.
    fn set_active_region(&mut self, cpu: &mut CpuState, address: u16);
}

/// The `struct SM83InterruptHandler` callbacks used by the CPU frame.
///
/// Every method defaults to doing nothing, so hosts and tests only implement what they observe.
pub trait InterruptHandler {
    /// `reset(cpu)`.
    fn reset(&mut self, _cpu: &mut CpuState) {}
    /// `processEvents(cpu)`.
    fn process_events(&mut self, _cpu: &mut CpuState) {}
    /// `setInterrupts(cpu, enable)`.
    fn set_interrupts(&mut self, _cpu: &mut CpuState, _enable: bool) {}
    /// `irqVector(cpu)`.
    fn irq_vector(&mut self, _cpu: &mut CpuState) -> u16 {
        0
    }
    /// `halt(cpu)`.
    fn halt(&mut self, _cpu: &mut CpuState) {}
    /// `stop(cpu)`.
    fn stop(&mut self, _cpu: &mut CpuState) {}
    /// `hitIllegal(cpu)`.
    fn hit_illegal(&mut self, _cpu: &mut CpuState) {}
}

/// One `struct mCPUComponent` slot.
pub trait CpuComponent {
    /// The component ID (`mCPUComponent::id`).
    fn id(&self) -> u32;
    /// `init(cpu, component)`.
    fn init(&mut self, cpu: &mut CpuState);
    /// `deinit(component)`.
    fn deinit(&mut self);
}

/// The SM83 CPU frame.
///
/// Construct with [`Sm83::new`], optionally call [`Sm83::set_components`], then [`Sm83::init`]
/// and [`Sm83::reset`].
pub struct Sm83 {
    /// The live CPU state.
    pub state: CpuState,
    /// The memory seam (`struct SM83Memory`).
    pub memory: Box<dyn Memory>,
    /// The interrupt seam (`struct SM83InterruptHandler`).
    pub irq: Box<dyn InterruptHandler>,
    /// `master` component.
    pub master: Option<Box<dyn CpuComponent>>,
    /// `components[0..numComponents]`.
    pub components: Vec<Box<dyn CpuComponent>>,
    /// The pending instruction (`SM83Instruction`), as a packed kind/argument pair.
    pub(crate) instruction: Instruction,
}

impl Sm83 {
    /// Creates a CPU frame with the given memory and interrupt seams.
    #[must_use]
    pub fn new(memory: impl Memory + 'static, irq: impl InterruptHandler + 'static) -> Self {
        Self {
            state: CpuState::default(),
            memory: Box::new(memory),
            irq: Box::new(irq),
            master: None,
            components: Vec::new(),
            instruction: isa::NOP,
        }
    }

    /// The memory seam.
    #[must_use]
    pub fn memory(&self) -> &dyn Memory {
        &*self.memory
    }

    /// The memory seam.
    #[must_use]
    pub fn memory_mut(&mut self) -> &mut dyn Memory {
        &mut *self.memory
    }

    /// The interrupt seam.
    #[must_use]
    pub fn irq(&self) -> &dyn InterruptHandler {
        &*self.irq
    }

    /// The interrupt seam.
    #[must_use]
    pub fn irq_mut(&mut self) -> &mut dyn InterruptHandler {
        &mut *self.irq
    }

    /// `SM83SetComponents`.
    pub fn set_components(
        &mut self,
        master: Box<dyn CpuComponent>,
        components: Vec<Box<dyn CpuComponent>>,
    ) {
        self.master = Some(master);
        self.components = components;
    }

    /// `SM83Init`.
    pub fn init(&mut self) {
        if let Some(master) = &mut self.master {
            master.init(&mut self.state);
        }
        for component in &mut self.components {
            component.init(&mut self.state);
        }
    }

    /// `SM83Deinit`.
    pub fn deinit(&mut self) {
        if let Some(master) = &mut self.master {
            master.deinit();
        }
        for component in &mut self.components {
            component.deinit();
        }
    }

    /// `SM83HotplugAttach`.
    pub fn hotplug_attach(&mut self, slot: usize) {
        if let Some(component) = self.components.get_mut(slot) {
            component.init(&mut self.state);
        }
    }

    /// `SM83HotplugDetach`.
    pub fn hotplug_detach(&mut self, slot: usize) {
        if let Some(component) = self.components.get_mut(slot) {
            component.deinit();
        }
    }

    /// `SM83Reset`.
    ///
    /// Clears the flag byte, the register pairs, the cycle counters, the halt and
    /// interrupt-pending latches, and arms the pipeline for a fetch. `index`, `bus` and
    /// `condition` are deliberately left untouched, as in the C original.
    ///
    /// `SM83Reset` stores through the `AF` union. In the oracle build the packed flag storage is
    /// four bytes wide, so `af` aliases only `f` and `a` survives the reset; this port matches
    /// that observable behavior (the other register pairs are assigned explicitly by the C
    /// source and are cleared).
    pub fn reset(&mut self) {
        self.state.regs.f = Flags(0);
        self.state.regs.b = 0;
        self.state.regs.c = 0;
        self.state.regs.d = 0;
        self.state.regs.e = 0;
        self.state.regs.h = 0;
        self.state.regs.l = 0;
        self.state.regs.sp = 0;
        self.state.regs.pc = 0;
        self.state.t_multiplier = 2;
        self.state.cycles = 0;
        self.state.next_event = 0;
        self.state.execution_state = ExecutionState::FETCH;
        self.state.halted = false;
        self.state.irq_pending = false;
        self.instruction = isa::NOP;
        self.irq.reset(&mut self.state);
    }

    /// `SM83RaiseIRQ`.
    pub fn raise_irq(&mut self) {
        self.state.irq_pending = true;
    }

    /// `SM83Tick`: one M-cycle plus the event hooks on either side.
    ///
    /// Like the C original this can loop forever if `processEvents` does not move
    /// `next_event` past `cycles`.
    pub fn tick(&mut self) {
        while self.state.cycles >= self.state.next_event {
            self.irq.process_events(&mut self.state);
        }
        self.tick_internal();
        while self.state.cycles >= self.state.next_event {
            self.irq.process_events(&mut self.state);
        }
    }

    /// `SM83Run`: runs until an event is processed and the pipeline is back at a fetch.
    ///
    /// Like the C original this can loop forever if `processEvents` does not move
    /// `next_event` past `cycles`.
    pub fn run(&mut self) {
        let mut running = true;
        while running || self.state.execution_state != ExecutionState::FETCH {
            if self.state.cycles < self.state.next_event {
                running = self.tick_internal() && running;
            } else {
                self.irq.process_events(&mut self.state);
                running = false;
            }
        }
    }

    /// `_SM83Step`: latches the current execution state, performs the bus action for it and
    /// advances the program counter or index as the C switch does.
    fn step(&mut self) {
        self.state.cycles = self.state.cycles.wrapping_add(self.state.t_multiplier);
        let state = self.state.execution_state.0;
        self.state.execution_state = ExecutionState::IDLE_0;
        match state {
            FETCH => {
                if self.state.irq_pending {
                    self.state.index = self.state.regs.sp;
                    self.state.irq_pending = false;
                    self.instruction = isa::insn(isa::IRQ, 0);
                    let state = &mut self.state;
                    self.irq.set_interrupts(state, false);
                } else {
                    let address = self.state.regs.pc;
                    self.state.bus = self.memory.cpu_load8(&mut self.state, address);
                    self.instruction = isa::base_table()[usize::from(self.state.bus)];
                    self.state.regs.pc = self.state.regs.pc.wrapping_add(1);
                }
            }
            MEMORY_LOAD => {
                let address = self.state.index;
                self.state.bus = self.memory.load8(&mut self.state, address);
            }
            MEMORY_STORE => {
                let address = self.state.index;
                let value = self.state.bus;
                self.memory.store8(&mut self.state, address, value);
            }
            READ_PC => {
                let address = self.state.regs.pc;
                self.state.bus = self.memory.cpu_load8(&mut self.state, address);
                self.state.regs.pc = self.state.regs.pc.wrapping_add(1);
            }
            STALL => {
                self.instruction = isa::base_table()[0];
            }
            HALT_BUG => {
                if self.state.irq_pending {
                    self.state.index = self.state.regs.sp;
                    self.state.irq_pending = false;
                    self.instruction = isa::insn(isa::IRQ, 0);
                    let state = &mut self.state;
                    self.irq.set_interrupts(state, false);
                } else {
                    let address = self.state.regs.pc;
                    self.state.bus = self.memory.cpu_load8(&mut self.state, address);
                    self.instruction = isa::base_table()[usize::from(self.state.bus)];
                }
            }
            _ => {}
        }
    }

    /// `_SM83TickInternal`.
    fn tick_internal(&mut self) -> bool {
        let mut running = true;
        self.step();
        let t = self.state.t_multiplier;
        if self.state.cycles.wrapping_add(t.wrapping_mul(2)) >= self.state.next_event {
            if self.state.cycles >= self.state.next_event {
                self.irq.process_events(&mut self.state);
            }
            self.state.cycles = self.state.cycles.wrapping_add(t);
            self.state.execution_state.0 = self.state.execution_state.0.wrapping_add(1);
            if self.state.cycles >= self.state.next_event {
                self.irq.process_events(&mut self.state);
            }
            self.state.cycles = self.state.cycles.wrapping_add(t);
            self.state.execution_state.0 = self.state.execution_state.0.wrapping_add(1);
            if self.state.cycles >= self.state.next_event {
                self.irq.process_events(&mut self.state);
            }
            running = false;
        } else {
            self.state.cycles = self.state.cycles.wrapping_add(t.wrapping_mul(2));
        }
        self.state.execution_state = ExecutionState::FETCH;
        let instruction = self.instruction;
        isa::execute(self, instruction);
        self.state.cycles = self.state.cycles.wrapping_add(t);
        running
    }
}

// Documents the byte values next to the newtype they belong to.
const _: () = {
    assert!(ExecutionState::FETCH.0 == FETCH);
    assert!(ExecutionState::MEMORY_LOAD.0 == MEMORY_LOAD);
    assert!(ExecutionState::MEMORY_STORE.0 == MEMORY_STORE);
    assert!(ExecutionState::READ_PC.0 == READ_PC);
    assert!(ExecutionState::STALL.0 == STALL);
    assert!(ExecutionState::HALT_BUG.0 == HALT_BUG);
};
