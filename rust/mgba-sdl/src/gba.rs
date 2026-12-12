//! Game Boy Advance machine wiring for the SDL2 frontend.
//! [`GbaCore`] assembles the ported board (`gba_memory`/`gba_io`/`gba_video`/`gba_audio`/...)
//! but leaves instruction execution to a [`gba_core::CpuExecutor`]. [`GbaExecutor`] supplies it
//! with [`arm_isa::Cpu`] over the board's bus and services SWIs with the ported HLE BIOS layer
//! ([`gba_bios::Bios`]). Pixels come from [`gba_software_renderer::Renderer`], driven by the
//! video unit's scanline callbacks through [`SoftwareSink`].
//!
//! The bridge/executor are the seam implementations `mgba-pure` and `mgba-ui` use; this crate
//! carries its own copy so the SDL frontend links neither frontend crate.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use arm_core::{
    ARM_PC, AccessSource as ArmAccessSource, Arm, CpuState, ExecutionMode as CpuMode,
    InterruptHandler, LsmDirection as ArmLsmDirection, PrivilegeMode, Psr,
};
use arm_isa::{ArmMemory, Cpu};
use gba_bios::{Bios, ExecutionMode as BiosMode, Gba as BiosGba};
use gba_core::{CoreOptions, GbaCore, GbaSystem, VecFile, VideoMemory, VideoSink};
use gba_gl_renderer::Host as GlMemoryHost;
use gba_memory::{LsmDirection as MemoryLsmDirection, MemoryHost as _};
use gba_software_renderer::{Renderer, RendererHost};
use gba_video::VideoHost as _;
use gba_video::VideoRenderer as _;
use glow::Context as GlContext;

use crate::Options;

/// `REG_IE >> 1`.
const REG_IE: usize = 0x200 >> 1;
/// `REG_IF >> 1`.
const REG_IF: usize = 0x202 >> 1;
/// `REG_IME >> 1`.
const REG_IME: usize = 0x208 >> 1;

/// Guard against a machine that never reaches an event.
const MAX_STEPS_PER_RUN_LOOP: u32 = 1 << 20;

/// The video memory the board hands a [`VideoSink`], as the rasterizer's host seam.
struct VideoMemoryHost<'a, 'b> {
    memory: &'a VideoMemory<'b>,
}

impl RendererHost for VideoMemoryHost<'_, '_> {
    fn vram(&self) -> &[u8] {
        self.memory.vram
    }

    fn palette(&self) -> &[u16] {
        self.memory.palette
    }

    fn oam(&self) -> &[u16] {
        self.memory.oam
    }
}

impl GlMemoryHost for VideoMemoryHost<'_, '_> {
    fn vram(&self) -> &[u8] {
        self.memory.vram
    }

    fn palette(&self) -> &[u16] {
        self.memory.palette
    }

    fn oam(&self) -> &[u16] {
        self.memory.oam
    }
}

/// The ported rasterizer, driven by the video unit's scanline callbacks.
struct SoftwareSink {
    renderer: Rc<RefCell<Renderer>>,
}

impl VideoSink for SoftwareSink {
    fn reset(&mut self, memory: &VideoMemory<'_>) {
        let host = VideoMemoryHost { memory };
        self.renderer.borrow_mut().reset(&host);
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.renderer
            .borrow_mut()
            .write_video_register(u32::from(address), value)
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        let host = VideoMemoryHost { memory };
        self.renderer.borrow_mut().draw_scanline(&host, y);
    }

    fn finish_frame(&mut self) {
        self.renderer.borrow_mut().finish_frame();
    }

    fn write_vram(&mut self, address: u32) {
        self.renderer.borrow_mut().write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.renderer.borrow_mut().write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.renderer.borrow_mut().write_oam(index);
    }
}

/// The C core receives the machine as `cpu->master`; this struct keeps the same pointer while a
/// CPU step runs. The pointer is installed by [`GbaExecutor`] around the step and cleared
/// afterwards. Every callback forwards to [`gba_core::BusMemory`], which resolves the active
/// region, the ROM geometry, the BIOS prefetch latch and the waitstates against the ported bus,
/// so no access has to be intercepted here.
#[derive(Default)]
struct BoardBridge {
    system: Option<*mut GbaSystem>,
    /// The register mask of an in-flight `loadMultiple`, whose loaded values the bus wrote into
    /// the board's CPU frame (the executing core owns a separate register file).
    pending_load_mask: Option<u32>,
}

/// # Safety
///
/// `ptr` must point at a live `GbaSystem` and no other reference to it may be used while the
/// returned reference is alive. [`GbaExecutor`] installs the machine pointer for the duration of
/// a `CpuExecutor` call and drives the whole call through that pointer.
unsafe fn machine<'a>(ptr: *mut GbaSystem) -> &'a mut GbaSystem {
    unsafe { &mut *ptr }
}

impl BoardBridge {
    fn with_system<R>(&mut self, f: impl FnOnce(&mut GbaSystem) -> R) -> Option<R> {
        let ptr = self.system?;
        Some(f(unsafe { machine(ptr) }))
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load32(address, cycles))
            .unwrap_or(0)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load16(address, cycles))
            .unwrap_or(0)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.with_system(|system| system.bus().load8(address, cycles))
            .unwrap_or(0)
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store32(address, value, cycles));
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store16(address, value, cycles));
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.with_system(|system| system.bus().store8(address, value, cycles));
    }

    fn load_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.pending_load_mask = Some(mask as u32 & 0xFFFF);
        self.with_system(|system| system.bus().load_multiple(address, mask, direction, cycles))
            .unwrap_or(0)
    }

    fn store_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.with_system(|system| {
            system
                .bus()
                .store_multiple(address, mask, direction, cycles)
        })
        .unwrap_or(0)
    }

    fn active_mask(&self) -> u32 {
        self.system
            .map(|ptr| unsafe { (*ptr).host().active_mask })
            .unwrap_or(0)
    }

    fn active_cycles(&self) -> [u32; 4] {
        self.system
            .map(|ptr| unsafe {
                let host = (*ptr).host();
                [
                    host.active_cycles[0] as u32,
                    host.active_cycles[1] as u32,
                    host.active_cycles[2] as u32,
                    host.active_cycles[3] as u32,
                ]
            })
            .unwrap_or([0; 4])
    }

    fn set_active_region(&mut self, address: u32) {
        self.with_system(|system| {
            let _ = system.bus().set_active_region(address);
        });
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.with_system(|system| system.bus().load_active32(address))
            .unwrap_or(0)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.with_system(|system| system.bus().load_active16(address))
            .unwrap_or(0)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.with_system(|system| system.bus().set_thumb_mode(thumb));
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.with_system(|system| system.bus().stall(wait))
            .unwrap_or(wait)
    }

    fn access_source(&self) -> ArmAccessSource {
        self.system
            .map(|ptr| {
                let host = unsafe { (*ptr).host() };
                match host.access_source {
                    gba_memory::AccessSource::Unknown => ArmAccessSource::Unknown,
                    gba_memory::AccessSource::Program => ArmAccessSource::Program,
                    gba_memory::AccessSource::Dma => ArmAccessSource::Dma,
                    gba_memory::AccessSource::System => ArmAccessSource::System,
                    gba_memory::AccessSource::Decompress => ArmAccessSource::Decompress,
                    gba_memory::AccessSource::Copy => ArmAccessSource::Copy,
                }
            })
            .unwrap_or(ArmAccessSource::Unknown)
    }

    fn set_access_source(&mut self, source: ArmAccessSource) {
        self.with_system(|system| {
            system.host_mut().access_source = match source {
                ArmAccessSource::Unknown => gba_memory::AccessSource::Unknown,
                ArmAccessSource::Program => gba_memory::AccessSource::Program,
                ArmAccessSource::Dma => gba_memory::AccessSource::Dma,
                ArmAccessSource::System => gba_memory::AccessSource::System,
                ArmAccessSource::Decompress => gba_memory::AccessSource::Decompress,
                ArmAccessSource::Copy => gba_memory::AccessSource::Copy,
            };
        });
    }
}

/// The shared handle the ARM core holds while [`GbaExecutor`] keeps its own copy.
#[derive(Clone)]
struct BusHandle(Rc<RefCell<BoardBridge>>);

impl ArmMemory for BusHandle {
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load32(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load16(address, cycles)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.0.borrow_mut().load8(address, cycles)
    }

    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store32(address, value as u32, cycles);
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store16(address, value as u16, cycles);
    }

    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>) {
        self.0.borrow_mut().store8(address, value as u8, cycles);
    }

    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.0
            .borrow_mut()
            .load_multiple(base_address, mask, direction, cycles)
    }

    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.0
            .borrow_mut()
            .store_multiple(base_address, mask, direction, cycles)
    }

    fn active_mask(&self) -> u32 {
        self.0.borrow().active_mask()
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.0.borrow().active_cycles()[0]
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.0.borrow().active_cycles()[1]
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.0.borrow().active_cycles()[2]
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.0.borrow().active_cycles()[3]
    }

    fn set_active_region(&mut self, address: u32) {
        self.0.borrow_mut().set_active_region(address);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.0.borrow_mut().load_active32(address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.0.borrow_mut().load_active16(address)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.0.borrow_mut().set_thumb_mode(thumb);
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.0.borrow_mut().stall(wait)
    }

    fn access_source(&self) -> ArmAccessSource {
        self.0.borrow().access_source()
    }

    fn set_access_source(&mut self, source: ArmAccessSource) {
        self.0.borrow_mut().set_access_source(source);
    }
}

/// Deferred work the instruction callbacks cannot do themselves.
#[derive(Default)]
struct Deferred {
    swi: Option<i32>,
    irq_test: bool,
}

struct InterruptTrap {
    deferred: Rc<RefCell<Deferred>>,
}

impl InterruptHandler for InterruptTrap {
    fn swi16(&mut self, _cpu: &mut CpuState, immediate: i32) {
        self.deferred.borrow_mut().swi = Some(immediate);
    }

    fn swi32(&mut self, _cpu: &mut CpuState, immediate: i32) {
        self.deferred.borrow_mut().swi = Some(immediate >> 16);
    }

    fn read_cpsr(&mut self, _cpu: &mut CpuState) {
        self.deferred.borrow_mut().irq_test = true;
    }
}

/// The machine as the HLE BIOS layer sees it, plus the wave RAM byte view the BIOS resets.
struct BiosHost<'a> {
    arm: &'a mut Arm,
    system: &'a mut GbaSystem,
    bus: Rc<RefCell<BoardBridge>>,
    wave: [u8; 32],
}

impl<'a> BiosHost<'a> {
    fn new(arm: &'a mut Arm, system: &'a mut GbaSystem, bus: Rc<RefCell<BoardBridge>>) -> Self {
        let mut wave = [0u8; 32];
        if let Some(audio) = system.host().units.borrow().audio.as_ref() {
            for (index, word) in audio.psg.ch3.wavedata32.iter().enumerate() {
                wave[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
            }
        }
        Self {
            arm,
            system,
            bus,
            wave,
        }
    }

    fn publish_cpu(&mut self) {
        let state = self.arm.state;
        let host = self.system.host_mut();
        host.cpu.state.regs.gprs = state.regs.gprs;
        host.cpu.state.prefetch = state.prefetch;
        host.cpu.state.execution_mode = state.execution_mode;
        host.cpu.state.privilege_mode = state.privilege_mode;
    }
}

impl Drop for BiosHost<'_> {
    fn drop(&mut self) {
        let mut units = self.system.host_mut().units.borrow_mut();
        if let Some(audio) = units.audio.as_mut() {
            for (index, chunk) in self.wave.as_chunks::<4>().0.iter().enumerate() {
                audio.psg.ch3.wavedata32[index] =
                    u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            }
        }
    }
}

impl BiosGba for BiosHost<'_> {
    fn gpr(&self, index: usize) -> u32 {
        self.arm.state.regs.gprs[index] as u32
    }

    fn set_gpr(&mut self, index: usize, value: u32) {
        self.arm.state.regs.gprs[index] = value as i32;
    }

    fn cpsr(&self) -> u32 {
        self.arm.state.regs.cpsr.packed()
    }

    fn set_cpsr(&mut self, value: u32) {
        self.arm.state.regs.cpsr = Psr::from_packed(value);
    }

    fn spsr(&self) -> u32 {
        self.arm.state.regs.spsr.packed()
    }

    fn set_spsr(&mut self, value: u32) {
        self.arm.state.regs.spsr = Psr::from_packed(value);
    }

    fn execution_mode(&self) -> BiosMode {
        match self.arm.state.execution_mode {
            CpuMode::Arm => BiosMode::Arm,
            CpuMode::Thumb => BiosMode::Thumb,
        }
    }

    fn add_cycles(&mut self, cycles: i32) {
        self.arm.state.cycles = self.arm.state.cycles.wrapping_add(cycles);
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[3] as u32
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[2] as u32
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[1] as u32
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[0] as u32
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load8(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load16(address, cycles)
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load32(address, cycles)
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.system.memory_mut().store8(address, value, cycles);
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.system.memory_mut().store16(address, value, cycles);
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.system.memory_mut().store32(address, value, cycles);
    }

    fn access_source(&self) -> gba_bios::AccessSource {
        match self.bus.borrow().access_source() {
            ArmAccessSource::Unknown => gba_bios::AccessSource::Unknown,
            ArmAccessSource::Program => gba_bios::AccessSource::Program,
            ArmAccessSource::Dma => gba_bios::AccessSource::Dma,
            ArmAccessSource::System => gba_bios::AccessSource::System,
            ArmAccessSource::Decompress => gba_bios::AccessSource::Decompress,
            ArmAccessSource::Copy => gba_bios::AccessSource::Copy,
        }
    }

    fn set_access_source(&mut self, source: gba_bios::AccessSource) {
        self.bus.borrow_mut().set_access_source(match source {
            gba_bios::AccessSource::Unknown => ArmAccessSource::Unknown,
            gba_bios::AccessSource::Program => ArmAccessSource::Program,
            gba_bios::AccessSource::Dma => ArmAccessSource::Dma,
            gba_bios::AccessSource::System => ArmAccessSource::System,
            gba_bios::AccessSource::Decompress => ArmAccessSource::Decompress,
            gba_bios::AccessSource::Copy => ArmAccessSource::Copy,
        });
    }

    fn active_region(&self) -> i32 {
        self.system.memory().active_region()
    }

    fn set_active_region(&mut self, region: i32) {
        // `gba->memory.activeRegion` selects the mapped region for the BIOS loaders; the CPU's
        // fetch region is untouched, exactly like the direct C assignment.
        let _ = self.system.select_active_region((region as u32) << 24);
    }

    fn io16(&self, index: usize) -> u16 {
        self.system.host().io.io()[index]
    }

    fn wram(&mut self) -> &mut [u8] {
        self.system.host_mut().wram.as_mut_slice()
    }

    fn iwram(&mut self) -> &mut [u8] {
        self.system.host_mut().iwram.as_mut_slice()
    }

    fn palette(&mut self) -> &mut [u8] {
        self.system.host_mut().pram.as_mut_slice()
    }

    fn vram(&mut self) -> &mut [u8] {
        self.system.host_mut().vram.as_mut_slice()
    }

    fn oam(&mut self) -> &mut [u8] {
        self.system.host_mut().oam.as_mut_slice()
    }

    fn wavedata(&mut self) -> &mut [u8] {
        &mut self.wave
    }

    fn video_reset(&mut self) {
        let mut video = self
            .system
            .host()
            .units
            .borrow_mut()
            .video
            .take()
            .expect("video unit is installed");
        video.renderer_mut().reset();
        self.system.host().units.borrow_mut().video = Some(video);
    }

    fn write_video_register(&mut self, address: u32, value: u16) {
        let mut video = self
            .system
            .host()
            .units
            .borrow_mut()
            .video
            .take()
            .expect("video unit is installed");
        video.write_register(self.system.host_mut(), address as u16, value);
        self.system.host().units.borrow_mut().video = Some(video);
    }

    fn bios_stall(&self) -> u32 {
        self.system.host().bios_stall
    }

    fn set_bios_stall(&mut self, value: u32) {
        self.system.host_mut().bios_stall = value;
    }

    fn set_bios_prefetch(&mut self, value: u32) {
        self.system.memory_mut().set_bios_prefetch(value);
    }

    fn full_bios(&self) -> bool {
        self.system.host().has_bios()
    }

    fn vba_bug_compat(&self) -> bool {
        self.system.host().vba_bug_compat
    }

    fn log(&mut self, _level: gba_bios::LogLevel, _message: std::fmt::Arguments<'_>) {}

    fn raise_swi(&mut self) {
        self.arm.raise_swi();
    }

    fn stop(&mut self) {
        self.system.host_mut().stop();
    }

    fn print_flush(&mut self) {}

    fn set_privilege_mode(&mut self, mode: u8) {
        self.arm.set_privilege_mode(PrivilegeMode(i32::from(mode)));
    }

    fn read_cpsr(&mut self) {
        self.arm.read_cpsr();
    }

    fn write_pc(&mut self) {
        let _ = self.arm.arm_write_pc();
    }

    fn store_multiple_db(&mut self, address: u32, mask: u16) -> u32 {
        self.publish_cpu();
        self.system.memory_mut().store_multiple(
            address,
            u32::from(mask),
            MemoryLsmDirection(3),
            None,
        )
    }
}

/// The `CpuExecutor` the GBA board drives.
struct GbaExecutor {
    cpu: Cpu,
    bus: Rc<RefCell<BoardBridge>>,
    deferred: Rc<RefCell<Deferred>>,
    instructions: Rc<Cell<u64>>,
}

impl GbaExecutor {
    /// Attaches the executing CPU to the freshly reset machine.
    fn new(system: &mut GbaSystem, instructions: Rc<Cell<u64>>) -> Self {
        let bus = Rc::new(RefCell::new(BoardBridge::default()));
        let deferred = Rc::new(RefCell::new(Deferred::default()));
        let cpu = Cpu::new(
            BusHandle(Rc::clone(&bus)),
            InterruptTrap {
                deferred: Rc::clone(&deferred),
            },
        );
        let mut executor = Self {
            cpu,
            bus,
            deferred,
            instructions,
        };
        let ptr = system as *mut GbaSystem;
        executor.install(ptr);
        // The board reset (`ARMReset`, `GBASkipBIOS`) fills the pipeline through the bus; adopt
        // the resulting frame as the executing core's state.
        executor.cpu.core.state = unsafe { (*ptr).host().cpu.state };
        executor.uninstall();
        executor
    }

    fn install(&mut self, system: *mut GbaSystem) {
        self.bus.borrow_mut().system = Some(system);
    }

    fn uninstall(&mut self) {
        self.bus.borrow_mut().system = None;
    }

    fn sync_clock(&mut self, system: *mut GbaSystem) {
        let cycles = self.cpu.core.state.cycles;
        unsafe {
            (*system).host_mut().clock.relative_cycles = cycles;
        }
    }

    /// Copies the live registers the bus inspects into the board's CPU frame.
    fn publish(&mut self, system: *mut GbaSystem) {
        let state = self.cpu.core.state;
        let host = unsafe { (*system).host_mut() };
        host.cpu.state.regs.gprs = state.regs.gprs;
        host.cpu.state.prefetch = state.prefetch;
        host.cpu.state.execution_mode = state.execution_mode;
        host.cpu.state.privilege_mode = state.privilege_mode;
    }

    fn publish_full(&mut self, system: *mut GbaSystem) {
        let state = self.cpu.core.state;
        unsafe {
            (*system).host_mut().cpu.state = state;
        }
    }

    /// Cycles until the earliest scheduled event.
    fn next_event(&mut self, system: *mut GbaSystem) -> i32 {
        let host = unsafe { (*system).host() };
        let now = host.current_time();
        let mut next = host.video_event_until();
        let mut consider = |when: i32| {
            let delta = when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        };
        for event in host.audio_events.into_iter().flatten() {
            consider(event);
        }
        for event in [
            host.irq_pending,
            host.dma_event_at,
            host.sio_event_at,
            host.dust_at,
        ]
        .into_iter()
        .flatten()
        {
            consider(event);
        }
        if let Some(timers) = host.units.borrow().timers.as_ref() {
            let delta = timers.next_event_time(host);
            if delta < next {
                next = delta;
            }
        }
        next
    }

    fn sleeping(&self, system: *mut GbaSystem) -> bool {
        let host = unsafe { (*system).host() };
        host.halted || host.stopped || host.cpu_blocked || self.cpu.core.state.halted != 0
    }

    fn process_events(&mut self, system: *mut GbaSystem) {
        // `mTimingTick(0)` still drains events that are already due, so never skip the tick.
        let elapsed = self.cpu.core.state.cycles.max(1);
        self.cpu.core.state.cycles = 0;

        let prefetch = self.cpu.core.state.prefetch[1];
        let thumb = self.cpu.core.state.execution_mode == CpuMode::Thumb;
        unsafe {
            let host = (*system).host_mut();
            host.bus = if thumb {
                prefetch | (prefetch << 16)
            } else {
                prefetch
            };
            host.clock.relative_cycles = 0;
            (*system).advance(elapsed);
        }

        let (ime, irq_bits, pending) = unsafe {
            let host = (*system).host();
            (
                host.io.io()[REG_IME] != 0,
                host.io.io()[REG_IE] & host.io.io()[REG_IF],
                host.irq_pending.is_some(),
            )
        };
        if !pending {
            // `_triggerIRQ`: wake the CPU and enter the IRQ vector when armed.
            if irq_bits != 0 {
                unsafe {
                    let host = (*system).host_mut();
                    host.halted = false;
                    host.stopped = false;
                }
                self.cpu.core.state.halted = 0;
            }
            if ime && irq_bits != 0 && !self.cpu.core.state.regs.cpsr.i() {
                // The entry fetch runs against the bus, which latches the live prefetch word
                // when it leaves the BIOS, so hand it the current frame first.
                self.publish(system);
                self.cpu.core.raise_irq();
            }
        }
    }

    fn after_step(&mut self, system: *mut GbaSystem) {
        let swi = {
            let mut deferred = self.deferred.borrow_mut();
            deferred.swi.take()
        };
        if let Some(immediate) = swi {
            self.run_swi(system, immediate);
        }
        let test_irq = {
            let mut deferred = self.deferred.borrow_mut();
            let value = deferred.irq_test;
            deferred.irq_test = false;
            value
        };
        if test_irq {
            self.sync_clock(system);
            unsafe {
                (*system).host_mut().test_irq(0);
            }
        }
        let mask = {
            let mut bus = self.bus.borrow_mut();
            bus.pending_load_mask.take()
        };
        if let Some(mask) = mask {
            self.apply_ldm(system, mask);
        }
        self.publish(system);
    }

    fn run_swi(&mut self, system: *mut GbaSystem, immediate: i32) {
        self.publish_full(system);
        let system = unsafe { machine(system) };
        let bus = Rc::clone(&self.bus);
        let mut host = BiosHost::new(&mut self.cpu.core, system, bus);
        let mut bios = Bios::new();
        bios.swi16(&mut host, immediate);
    }

    /// `GBALoadMultiple` writes the loaded registers into the machine's CPU frame in C; the port's
    /// bus writes them into the board frame instead. Deliver them to the executing core.
    fn apply_ldm(&mut self, system: *mut GbaSystem, mask: u32) {
        let bits = if mask == 0 {
            1u32 << ARM_PC
        } else {
            mask & 0xFFFF
        };
        let loaded = unsafe { (*system).host().cpu.state.regs.gprs };
        for register in 0..16 {
            if bits & (1 << register) != 0 {
                self.cpu.core.state.regs.gprs[register] = loaded[register];
            }
        }
        if bits & (1 << ARM_PC) != 0 {
            // `ARMWritePC` after a PC-loading LDM fetches through the bus and latches the word
            // the core had prefetched, so the bus needs the live pipeline first.
            self.publish(system);
            let cycles = match self.cpu.core.state.execution_mode {
                CpuMode::Arm => self.cpu.core.arm_write_pc(),
                CpuMode::Thumb => self.cpu.core.thumb_write_pc(),
            };
            self.cpu.core.state.cycles = self.cpu.core.state.cycles.wrapping_add(cycles);
        }
    }

    fn step_once(&mut self, system: *mut GbaSystem) {
        self.publish(system);
        self.cpu.step();
        self.after_step(system);
        let count = self.instructions.get().wrapping_add(1);
        self.instructions.set(count);
    }

    fn enter(&mut self, system: *mut GbaSystem) {
        self.install(system);
        self.cpu.core.state = unsafe { (*system).host().cpu.state };
        self.publish(system);
        self.sync_clock(system);
    }

    fn leave(&mut self, system: *mut GbaSystem) {
        self.publish_full(system);
        self.sync_clock(system);
        self.uninstall();
    }
}

impl gba_core::CpuExecutor for GbaExecutor {
    fn run_loop(&mut self, system: &mut GbaSystem) {
        let system = system as *mut GbaSystem;
        self.enter(system);
        let mut steps = 0u32;
        loop {
            self.sync_clock(system);
            let next = self.next_event(system);
            if self.cpu.core.state.cycles >= next {
                self.process_events(system);
                break;
            }
            if self.sleeping(system) {
                if next != i32::MAX && next > self.cpu.core.state.cycles {
                    self.cpu.core.state.cycles = next;
                }
                self.process_events(system);
                break;
            }
            self.publish(system);
            self.step_once(system);
            steps += 1;
            if steps >= MAX_STEPS_PER_RUN_LOOP {
                // Keep the board clock moving even if the scheduler lost every event.
                self.process_events(system);
                break;
            }
        }
        self.leave(system);
    }

    fn step(&mut self, system: &mut GbaSystem) {
        let system = system as *mut GbaSystem;
        self.enter(system);
        for _ in 0..16 {
            self.sync_clock(system);
            let next = self.next_event(system);
            if self.cpu.core.state.cycles < next {
                break;
            }
            self.process_events(system);
        }
        if !self.sleeping(system) {
            self.step_once(system);
        }
        self.sync_clock(system);
        for _ in 0..16 {
            let next = self.next_event(system);
            if self.cpu.core.state.cycles < next {
                break;
            }
            self.process_events(system);
        }
        self.leave(system);
    }
}

/// The GBA OpenGL renderer plus the CPU copy used for screenshots and rewind.
///
/// [`gba_gl_renderer`] keeps the finished frame in its own framebuffer; [`Self::frame`] hands
/// that texture to the GL presenter, while [`Self::pixels`] reads it back in the software
/// renderer's `0x00BBGGRR` layout for the screenshot/rewind paths. The readback is cached until
/// the next [`Self::finish_frame`].
struct GlVideo {
    renderer: gba_gl_renderer::Renderer<'static>,
    staging: Vec<u32>,
    width: usize,
    height: usize,
    valid: bool,
}

impl GlVideo {
    fn new(gl: &'static GlContext, memory: &VideoMemory<'_>) -> Result<Self, String> {
        let renderer = gba_gl_renderer::Renderer::new(gl, &VideoMemoryHost { memory })
            .map_err(|error| error.to_string())?;
        let (width, height) = renderer.output_dimensions();
        let width = usize::try_from(width).unwrap_or(240);
        let height = usize::try_from(height).unwrap_or(160);
        Ok(Self {
            renderer,
            staging: vec![0; width * height],
            width,
            height,
            valid: false,
        })
    }

    fn version(&self) -> &str {
        &self.renderer.info().version
    }

    fn reset(&mut self, memory: &VideoMemory<'_>) {
        self.renderer.reset(&VideoMemoryHost { memory });
        self.valid = false;
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.renderer
            .write_video_register(u32::from(address), value)
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        self.renderer.draw_scanline(&VideoMemoryHost { memory }, y);
    }

    fn finish_frame(&mut self) {
        self.renderer.finish_frame();
        self.valid = false;
    }

    fn write_vram(&mut self, address: u32) {
        self.renderer.write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.renderer.write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.renderer.write_oam(index);
    }

    /// The final composite texture for the GL presenter.
    fn frame(&self) -> crate::GlFrame {
        let (width, height) = self.renderer.output_dimensions();
        crate::GlFrame {
            texture: self.renderer.output_texture(),
            width: u32::try_from(width).unwrap_or(240),
            height: u32::try_from(height).unwrap_or(160),
        }
    }

    /// The finished frame as `0x00BBGGRR` words, read back from the GL output framebuffer.
    fn pixels(&mut self) -> (usize, &[u32]) {
        if self.valid {
            return (self.width, &self.staging);
        }
        let Ok(rgba) = self.renderer.get_pixels() else {
            return (self.width, &self.staging);
        };
        let needed = self.width * self.height;
        if rgba.len() < needed * 4 {
            return (self.width, &self.staging);
        }
        for (dest, source) in self.staging.iter_mut().zip(rgba.as_chunks::<4>().0) {
            *dest =
                u32::from(source[0]) | (u32::from(source[1]) << 8) | (u32::from(source[2]) << 16);
        }
        self.valid = true;
        (self.width, &self.staging)
    }
}

/// The [`VideoSink`] installed on the machine while OpenGL is selected.
struct GlSink {
    state: Rc<RefCell<GlVideo>>,
}

impl VideoSink for GlSink {
    fn reset(&mut self, memory: &VideoMemory<'_>) {
        self.state.borrow_mut().reset(memory);
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        self.state.borrow_mut().write_video_register(address, value)
    }

    fn draw_scanline(&mut self, memory: &VideoMemory<'_>, y: i32) {
        self.state.borrow_mut().draw_scanline(memory, y);
    }

    fn finish_frame(&mut self) {
        self.state.borrow_mut().finish_frame();
    }

    fn write_vram(&mut self, address: u32) {
        self.state.borrow_mut().write_vram(address);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.state.borrow_mut().write_palette(address, value);
    }

    fn write_oam(&mut self, index: u32) {
        self.state.borrow_mut().write_oam(index);
    }
}

/// `GBAIsROM` for an in-memory image.
#[must_use]
pub fn is_rom(bytes: &[u8]) -> bool {
    if bytes.len() < 0xC0 || bytes[3] != 0xEA {
        return false;
    }
    if bytes[0xB2] != 0x96 && bytes[4..0xA0].iter().any(|&byte| byte != 0) {
        return false;
    }
    true
}

/// The Game Boy Advance machine this frontend drives.
pub struct GbaRunner {
    core: GbaCore,
    renderer: Rc<RefCell<Renderer>>,
    /// The OpenGL renderer when the frontend selected it; `renderer` then only holds the last
    /// software frame (unused by presentation).
    gl: Option<Rc<RefCell<GlVideo>>>,
    cheats: crate::cheats::GbaCheats,
}

impl GbaRunner {
    /// Creates the machine, loads `rom` and resets it.
    ///
    /// `--bios` is loaded before the first reset so the machine knows whether it has real boot
    /// code. Without a BIOS image it must start at the cartridge entry point (`skip_bios`), the
    /// same fallback `mgba-ui` uses (`skip_bios: bios.is_none()`).
    pub fn new(rom: Vec<u8>, options: &Options) -> Result<Self, String> {
        let mut core = GbaCore::new();
        let mut core_options = CoreOptions {
            use_bios: options.use_bios,
            skip_bios: options.skip_bios,
            bios: options.bios.clone(),
            volume: options.volume,
            mute: options.mute,
            frameskip: options.frameskip,
            ..CoreOptions::default()
        };
        core.set_options(core_options.clone());
        if !core.init() {
            return Err("GBA core initialisation failed".to_owned());
        }
        if !core.load_rom(&mut VecFile::new(rom)) {
            return Err("failed to load GBA ROM".to_owned());
        }
        for (key, value) in &options.overrides {
            core.config_mut().set_value(key, Some(value));
        }

        // `--bios`: load it before the first reset, like the libretro and UI frontends, so the
        // machine knows whether it can run real boot code. `GbaCore::reset` would also resolve
        // the configured path; loading here keeps the "no BIOS" decision in one place.
        let mut has_bios = core.system().is_some_and(|system| system.host().has_bios());
        if !has_bios
            && options.use_bios
            && let Some(path) = options.bios.as_deref()
        {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let mut file = VecFile::new(bytes);
                    if core.load_bios(&mut file, 0) {
                        has_bios = core.system().is_some_and(|system| system.host().has_bios());
                    }
                }
                Err(error) => eprintln!("could not read BIOS {path}: {error}"),
            }
        }

        // Without a BIOS the machine starts at address 0 with no boot code; start at the
        // cartridge entry point instead, like `mgba-ui` (`skip_bios: bios.is_none()`).
        core_options.skip_bios = options.skip_bios || !has_bios;
        core.set_options(core_options);

        let renderer = Rc::new(RefCell::new(Renderer::new()));
        {
            let system = core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
            let host = system.host_mut();
            let mut units = host.units.borrow_mut();
            let video = units
                .video
                .as_mut()
                .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
            video.renderer_mut().set_sink(Box::new(SoftwareSink {
                renderer: Rc::clone(&renderer),
            }));
        }

        core.reset();

        {
            let system = core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine after reset".to_owned())?;
            let instructions = Rc::new(Cell::new(0u64));
            let executor = GbaExecutor::new(system, instructions);
            system.set_executor(Box::new(executor));
        }

        Ok(Self {
            core,
            renderer,
            gl: None,
            cheats: crate::cheats::GbaCheats::new(),
        })
    }

    pub fn run_frame(&mut self) {
        self.core.run_frame();
        self.cheats.apply(&mut self.core);
    }

    /// The video frame counter the debugger uses to detect a completed frame while stepping.
    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    /// Applies the cheat codes for the frame that just finished.
    pub fn apply_cheats(&mut self) {
        self.cheats.apply(&mut self.core);
    }

    pub fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
    }

    #[must_use]
    pub fn dimensions(&self) -> (u32, u32) {
        (240, 160)
    }

    #[must_use]
    pub fn fps(&self) -> f64 {
        f64::from(self.core.frequency()) / f64::from(self.core.frame_cycles())
    }

    #[must_use]
    pub fn audio_rate(&self) -> u32 {
        self.core.audio_sample_rate()
    }

    pub fn drain_audio(&mut self, out: &mut Vec<i16>) {
        if let Some(system) = self.core.system_mut() {
            for sample in system.host_mut().audio_buffer.drain(..) {
                out.push(sample.left);
                out.push(sample.right);
            }
        }
    }

    pub fn with_pixels<R>(&self, f: impl FnOnce(usize, &[u32]) -> R) -> R {
        if let Some(gl) = &self.gl {
            let mut gl = gl.borrow_mut();
            let (stride, pixels) = gl.pixels();
            return f(stride, pixels);
        }
        let renderer = self.renderer.borrow();
        let (stride, pixels) = renderer.get_pixels();
        f(stride, pixels)
    }

    /// The GL output texture for direct presentation, when OpenGL is installed.
    #[must_use]
    pub fn gl_frame(&self) -> Option<crate::GlFrame> {
        self.gl.as_ref().map(|gl| gl.borrow().frame())
    }

    /// `Video > Renderer > OpenGL`: installs the ported GL renderer as the machine's sink.
    ///
    /// `gl` must be the context that is current on this thread. The current video memory mirror
    /// seeds the renderer and the latched display registers are replayed the way
    /// `GBAVideoAssociateRenderer` does, so selecting GL mid-game draws the next frame with the
    /// running game's state. Returns the driver's `GL_VERSION`.
    pub fn enable_gl(&mut self, gl: &'static GlContext) -> Result<String, String> {
        let state = {
            let system = self
                .core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
            let host = system.host_mut();
            let mut units = host.units.borrow_mut();
            let video = units
                .video
                .as_mut()
                .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
            GlVideo::new(gl, &video.renderer().memory())?
        };
        let state = Rc::new(RefCell::new(state));
        let version = state.borrow().version().to_owned();
        self.install_sink(Box::new(GlSink {
            state: Rc::clone(&state),
        }))?;
        self.gl = Some(state);
        Ok(version)
    }

    /// Restores the software rasterizer and releases the GL objects while the context is
    /// current. The frontend only calls this when the context is being destroyed.
    pub fn disable_gl(&mut self) {
        if self.gl.is_none() {
            return;
        }
        let software = Box::new(SoftwareSink {
            renderer: Rc::clone(&self.renderer),
        });
        if self.install_sink(software).is_ok() {
            self.gl = None;
        }
    }

    /// Installs `sink`, seeds it from the current memory mirror and replays the display
    /// registers (`GBAVideoAssociateRenderer`).
    fn install_sink(&mut self, sink: Box<dyn VideoSink>) -> Result<(), String> {
        let system = self
            .core
            .system_mut()
            .ok_or_else(|| "GBA core has no machine to install the renderer on".to_owned())?;
        let host = system.host_mut();
        let mut units = host.units.borrow_mut();
        let video = units
            .video
            .as_mut()
            .ok_or_else(|| "GBA machine has no video unit".to_owned())?;
        let renderer = video.renderer_mut();
        renderer.set_sink(sink);
        renderer.reset();
        renderer.write_video_register(
            gba_video::reg::DISPCNT,
            host.read_io(gba_video::reg::DISPCNT),
        );
        renderer.write_video_register(
            gba_video::reg::STEREOCNT,
            host.read_io(gba_video::reg::STEREOCNT),
        );
        let mut address = gba_video::reg::BG0CNT;
        while address < 0x56 {
            if address != 0x4E {
                renderer.write_video_register(address, host.read_io(address));
            }
            address += 2;
        }
        Ok(())
    }

    /// `_GBACoreLoadPatch`: applies an IPS/UPS/BPS patch through the ported `patch` crate.
    ///
    /// The machine is reset afterwards, like the C frontend loading a patch before the core
    /// starts.
    pub fn apply_patch(&mut self, bytes: Vec<u8>) -> bool {
        if !self.core.load_patch(&mut VecFile::new(bytes)) {
            return false;
        }
        self.reset();
        true
    }

    /// `_GBACoreStateSize`.
    #[must_use]
    pub const fn state_size(&self) -> usize {
        self.core.state_size()
    }

    /// `_GBACoreChecksum(mCHECKSUM_CRC32)`.
    #[must_use]
    pub fn crc32(&self) -> u32 {
        let bytes = self.core.checksum(gba_core::ChecksumType::Crc32);
        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    }

    pub fn reset(&mut self) {
        self.core.reset();
    }

    pub fn save_state(&mut self) -> Vec<u8> {
        self.core.save_state()
    }

    /// `_GBACoreLoadState`.
    ///
    /// The restored video unit schedules its frame clock from the pre-load I/O page, so the
    /// state is loaded twice (all assignments are idempotent) and the display registers are
    /// replayed into the rasterizer, exactly like `mgba-ui`'s session.
    pub fn load_state(&mut self, state: &[u8]) -> bool {
        if !self.core.load_state(state) || !self.core.load_state(state) {
            return false;
        }
        let Some(system) = self.core.system_mut() else {
            return false;
        };
        let host = system.host_mut();
        let mut units = host.units.borrow_mut();
        let Some(video) = units.video.as_mut() else {
            return false;
        };
        let renderer = video.renderer_mut();
        renderer.write_video_register(
            gba_video::reg::DISPCNT,
            host.read_io(gba_video::reg::DISPCNT),
        );
        renderer.write_video_register(
            gba_video::reg::STEREOCNT,
            host.read_io(gba_video::reg::STEREOCNT),
        );
        let mut address = gba_video::reg::BG0CNT;
        while address < 0x56 {
            if address != 0x4E {
                renderer.write_video_register(address, host.read_io(address));
            }
            address += 2;
        }
        true
    }

    /// `busRead8`/`busRead16`/`busRead32` for the CLI debugger.
    pub fn bus_read8(&mut self, address: u32) -> u32 {
        self.core.bus_read8(address)
    }

    pub fn bus_read16(&mut self, address: u32) -> u32 {
        self.core.bus_read16(address)
    }

    pub fn bus_read32(&mut self, address: u32) -> u32 {
        self.core.bus_read32(address)
    }

    pub fn bus_write8(&mut self, address: u32, value: u32) {
        self.core.bus_write8(address, value as u8);
    }

    pub fn bus_write16(&mut self, address: u32, value: u32) {
        self.core.bus_write16(address, value as u16);
    }

    pub fn bus_write32(&mut self, address: u32, value: u32) {
        self.core.bus_write32(address, value);
    }

    pub fn raw_read8(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(self.core.raw_read8(address, segment))
    }

    pub fn raw_read16(&mut self, address: u32, segment: i32) -> u32 {
        u32::from(self.core.raw_read16(address, segment))
    }

    pub fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        self.core.raw_read32(address, segment)
    }

    pub fn raw_write8(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write8(address, segment, value as u8);
    }

    pub fn raw_write16(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write16(address, segment, value as u16);
    }

    pub fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write32(address, segment, value);
    }

    pub fn step(&mut self) {
        self.core.step();
    }

    pub fn read_register(&mut self, name: &str) -> Option<i32> {
        self.core.read_register(name)
    }

    pub fn write_register(&mut self, name: &str, value: i32) -> bool {
        self.core.write_register(name, value)
    }

    /// `mPERIPH_ROTATION`: installs the tilt/gyro source.
    pub fn set_rotation_source(&mut self, source: Option<Box<dyn gba_core::RotationSource>>) {
        if let Some(system) = self.core.system_mut() {
            system.set_rotation_source(source);
        }
    }

    /// `mPERIPH_RUMBLE`: installs the rumble sink.
    pub fn set_rumble(&mut self, sink: Option<Box<dyn gba_core::Rumble>>) {
        if let Some(system) = self.core.system_mut() {
            system.set_rumble(sink);
        }
    }

    /// Sets the master mute state (`opts.mute`).
    pub fn set_mute(&mut self, mute: bool) {
        let mut options = self.core.options().clone();
        options.mute = mute;
        self.core.set_options(options);
    }

    pub fn cheat_set(&mut self, enabled: bool, code: &str) {
        self.cheats.set(&mut self.core, enabled, code);
    }

    pub fn cheat_reset(&mut self) {
        self.cheats.reset();
    }
}
