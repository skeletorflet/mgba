//! Pure-Rust Game Boy Advance runner.
//!
//! The machine comes from [`gba_core::GbaSystem`] (the ported `struct GBA`, built from the
//! `gba-memory` bus and the `gba-io`/`gba-video`/`gba-timer`/`gba-dma`/`gba-audio`/`gba-sio`/
//! `gba-savedata` units). `gba-core` deliberately leaves instruction execution to a
//! [`gba_core::CpuExecutor`]; [`GbaExecutor`] implements that seam with [`arm_isa::Cpu`] over the
//! board's bus, and services the SWIs with the ported HLE BIOS layer ([`gba_bios::Bios`]).
//!
//! Pixels come from the ported rasterizer: [`SoftwareSink`] drives
//! [`gba_software_renderer::Renderer`] from the video unit's scanline callbacks, sampling the
//! board's VRAM, palette RAM and OAM through [`gba_core::VideoMemory`]. The frame hash printed by
//! `--hash` still covers the post-frame machine state, and `--ppm` writes the finished
//! 240x160 framebuffer.

use std::cell::{Cell, RefCell};
use std::process::ExitCode;
use std::rc::Rc;

use arm_core::{
    ARM_PC, AccessSource as ArmAccessSource, Arm, CpuState, ExecutionMode as CpuMode,
    InterruptHandler, LsmDirection as ArmLsmDirection, PrivilegeMode, Psr,
};
use arm_isa::{ArmMemory, Cpu};
use gba_bios::{Bios, ExecutionMode as BiosMode, Gba as BiosGba};
use gba_core::{CoreOptions, GbaCore, GbaSystem, SystemHost, VecFile, VideoMemory, VideoSink};
use gba_memory::{LsmDirection as MemoryLsmDirection, MemoryHost as _};
use gba_software_renderer::{Renderer, RendererHost};
use gba_video::VideoRenderer as _;

const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// `GBA_SIZE_BIOS`.
const GBA_BIOS_SIZE: u32 = 0x4000;

/// `REG_DISPCNT >> 1`.
const REG_DISPCNT: usize = 0x000 >> 1;
/// `REG_DISPSTAT >> 1`.
const REG_DISPSTAT: usize = 0x004 >> 1;
/// `REG_WININ >> 1`.
const REG_WININ: usize = 0x048 >> 1;
/// `REG_WINOUT >> 1`.
const REG_WINOUT: usize = 0x04A >> 1;
/// `REG_BLDCNT >> 1`.
const REG_BLDCNT: usize = 0x050 >> 1;
/// `REG_BLDALPHA >> 1`.
const REG_BLDALPHA: usize = 0x052 >> 1;
/// `REG_BLDY >> 1`.
const REG_BLDY: usize = 0x054 >> 1;
/// `REG_IE >> 1`.
const REG_IE: usize = 0x200 >> 1;
/// `REG_IF >> 1`.
const REG_IF: usize = 0x202 >> 1;
/// `REG_IME >> 1`.
const REG_IME: usize = 0x208 >> 1;

/// Guard against a machine that never reaches an event (a ROM spinning with the scheduler
/// stopped). A frame's worth of instructions is far below this.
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

/// The ported rasterizer, driven by the video unit's scanline callbacks.
///
/// The renderer is shared (`Rc<RefCell<_>>`) so the runner can read the finished framebuffer
/// after the frame loop; [`RendererHost`] needs the palette and OAM as halfwords, which is what
/// [`gba_core::VideoMemory`] exposes.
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

/// Writes a native 240x160 frame as a binary PPM (`P6`).
///
/// The renderer's native colour is `0x00BBGGRR`, so the PPM channels are taken from the low
/// three bytes in red, green, blue order.
fn write_ppm(path: &str, stride: usize, pixels: &[u32]) -> Result<(), String> {
    const WIDTH: usize = gba_core::GBA_VIDEO_HORIZONTAL_PIXELS as usize;
    const HEIGHT: usize = gba_core::GBA_VIDEO_VERTICAL_PIXELS as usize;
    if stride < WIDTH || pixels.len() < stride * HEIGHT {
        return Err(format!(
            "renderer frame is {} pixels with stride {stride}, expected {WIDTH}x{HEIGHT}",
            pixels.len()
        ));
    }
    let mut data = Vec::with_capacity(WIDTH * HEIGHT * 3 + 16);
    data.extend_from_slice(b"P6\n240 160\n255\n");
    for row in pixels.chunks_exact(stride).take(HEIGHT) {
        for &pixel in &row[..WIDTH] {
            data.push((pixel & 0xFF) as u8);
            data.push(((pixel >> 8) & 0xFF) as u8);
            data.push(((pixel >> 16) & 0xFF) as u8);
        }
    }
    std::fs::write(path, &data).map_err(|error| format!("cannot write {path}: {error}"))
}

/// Whether `bytes` is a GBA cartridge (the `GBAIsROM` header check).
#[must_use]
pub fn is_gba_rom(bytes: &[u8]) -> bool {
    if bytes.len() < 0xC0 || bytes[3] != 0xEA {
        return false;
    }
    // `GBAIsROM`: the fixed 0x96 at 0xB2, or an all-zero header area (homebrew).
    if bytes[0xB2] != 0x96 && bytes[4..0xA0].iter().any(|&byte| byte != 0) {
        return false;
    }
    // `GBAIsBIOS`.
    !(bytes.len() >= 28
        && (0..7).all(|vector| bytes[4 * vector + 3] == 0xEA && bytes[4 * vector + 2] == 0))
}

/// Runs a GBA ROM, printing the same style of summary as the Game Boy path.
pub fn run(rom_path: &str, rom: Vec<u8>, frames: u32, hashes: bool, ppm: Option<&str>) -> ExitCode {
    match run_inner(rom_path, rom, frames, hashes, ppm) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mgba-pure: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run_inner(
    rom_path: &str,
    rom: Vec<u8>,
    frames: u32,
    hashes: bool,
    ppm: Option<&str>,
) -> Result<(), String> {
    let rom_len = rom.len();
    let mut core = GbaCore::new();
    core.set_options(CoreOptions {
        skip_bios: true,
        ..CoreOptions::default()
    });
    if !core.init() {
        return Err("GBA core initialisation failed".to_owned());
    }
    if !core.load_rom(&mut VecFile::new(rom)) {
        return Err(format!("failed to load GBA ROM {rom_path}"));
    }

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

    let instruction_count;
    {
        let system = core
            .system_mut()
            .ok_or_else(|| "GBA core has no machine after reset".to_owned())?;
        let instructions = Rc::new(Cell::new(0u64));
        let executor = GbaExecutor::new(system, instructions.clone());
        system.set_executor(Box::new(executor));
        instruction_count = instructions;
    }

    let title = {
        let info = core.game_info();
        info.title
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte))
            .collect::<String>()
    };

    println!("ROM: {rom_path} ({rom_len} bytes)");
    println!("model: GBA");
    if !title.is_empty() {
        println!("title: {title}");
    }
    println!("savestate: {} bytes", gba_core::STATE_SIZE);

    let mut summary = FNV_OFFSET_BASIS;
    let mut completed = 0u32;
    for frame_number in 0..frames {
        let before = core.system().map_or(0, GbaSystem::frame_counter);
        core.run_frame();
        let system = core
            .system()
            .ok_or_else(|| "GBA core has no machine while running".to_owned())?;
        let after = system.frame_counter();
        if after == before {
            return Err(format!(
                "the machine did not advance a frame at frame {frame_number}"
            ));
        }

        let hash = hash_visible_state(system.host());
        for byte in hash.to_le_bytes() {
            summary ^= u64::from(byte);
            summary = summary.wrapping_mul(FNV_PRIME);
        }
        if hashes {
            println!("frame {frame_number}: {hash:016x}");
        }
        completed += 1;
    }

    let system = core
        .system()
        .ok_or_else(|| "GBA core has no machine at the end of the run".to_owned())?;
    let state = system.host().cpu.state;
    let pc = state.regs.gprs[ARM_PC] as u32;
    let mode = match state.execution_mode {
        CpuMode::Arm => "ARM",
        CpuMode::Thumb => "THUMB",
    };
    let rendered = system
        .host()
        .units
        .borrow()
        .video
        .as_ref()
        .map_or(0, |video| video.renderer().frames_presented);

    println!("frames: {completed}");
    println!("pc: 0x{pc:08X}");
    println!("mode: {mode}");
    println!("clock: {} cycles", system.host().clock.global_cycles);
    println!(
        "cpu: {mode}, {} instructions executed",
        instruction_count.get()
    );
    println!("summary: {summary:016x}");
    println!("renderer: software, {rendered} frames presented");
    if let Some(path) = ppm {
        let rasterizer = renderer.borrow();
        let (stride, pixels) = rasterizer.get_pixels();
        write_ppm(path, stride, pixels)?;
        println!("ppm: {path}");
    }
    Ok(())
}

/// Hashes the state a scanline renderer would sample: palette RAM, the visible 96 KiB of VRAM,
/// OAM and the display/blend/window registers.
fn hash_visible_state(host: &SystemHost) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    };
    feed(&host.pram);
    feed(&host.vram[..gba_core::GBA_SIZE_VRAM.min(host.vram.len())]);
    feed(&host.oam);
    for index in [
        REG_DISPCNT,
        REG_DISPSTAT,
        REG_WININ,
        REG_WINOUT,
        REG_BLDCNT,
        REG_BLDALPHA,
        REG_BLDY,
    ] {
        feed(&host.io.io()[index].to_le_bytes());
    }
    hash
}

/// `arm-core`'s memory seam over the board.
///
/// The C core receives the machine as `cpu->master`; this struct keeps the same pointer while a
/// CPU step runs. The pointer is installed by [`GbaExecutor`] around the step and cleared
/// afterwards.
#[derive(Default)]
struct BoardBridge {
    system: Option<*mut GbaSystem>,
    region: i32,
    mask: u32,
    cycles: [i32; 4],
    thumb: bool,
    access_source: ArmAccessSource,
    bios_prefetch: u32,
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

fn read_word(bytes: &[u8], address: u32) -> u32 {
    let Some(rest) = bytes.get(address as usize..) else {
        return 0;
    };
    match rest.first_chunk::<4>() {
        Some(chunk) => u32::from_le_bytes(*chunk),
        None => 0,
    }
}

fn read_half(bytes: &[u8], address: u32) -> u32 {
    let Some(rest) = bytes.get(address as usize..) else {
        return 0;
    };
    match rest.first_chunk::<2>() {
        Some(chunk) => u32::from(u16::from_le_bytes(*chunk)),
        None => 0,
    }
}

impl BoardBridge {
    fn with_system<R>(&mut self, f: impl FnOnce(&mut GbaSystem) -> R) -> Option<R> {
        let ptr = self.system?;
        Some(f(unsafe { machine(ptr) }))
    }

    /// Reads a word from the cartridge window, honouring the ROM size the board loaded and
    /// applying the ARM unaligned rotation the bus performs.
    fn rom_word(&self, address: u32) -> Option<u32> {
        let ptr = self.system?;
        let host = unsafe { (*ptr).host() };
        let offset = address & (gba_core::GBA_ROM_WINDOW as u32 - 4);
        ((offset as usize) < host.rom_size)
            .then(|| read_word(&host.rom, offset).rotate_right((address & 3) << 3))
    }

    fn rom_half(&self, address: u32) -> Option<u32> {
        let ptr = self.system?;
        let host = unsafe { (*ptr).host() };
        let offset = address & (gba_core::GBA_ROM_WINDOW as u32 - 2);
        ((offset as usize) < host.rom_size)
            .then(|| read_half(&host.rom, offset).rotate_right((address & 1) << 3))
    }

    fn rom_byte(&self, address: u32) -> Option<u32> {
        let ptr = self.system?;
        let host = unsafe { (*ptr).host() };
        let offset = address & (gba_core::GBA_ROM_WINDOW as u32 - 1);
        ((offset as usize) < host.rom_size)
            .then(|| host.rom.get(offset as usize).copied().map(u32::from))
            .flatten()
    }

    fn write_host_gpr(&mut self, register: usize, value: u32) {
        if let Some(ptr) = self.system {
            unsafe {
                (*ptr).host_mut().cpu.state.regs.gprs[register] = value as i32;
            }
        }
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        if address < GBA_BIOS_SIZE && self.region != 0 {
            return self.bios_prefetch;
        }
        let rom = (8..=12)
            .contains(&(address >> 24))
            .then(|| self.rom_word(address))
            .flatten();
        let bus = self
            .with_system(|system| system.memory_mut().load32(address, cycles))
            .unwrap_or(0);
        rom.unwrap_or(bus)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        if address < GBA_BIOS_SIZE && self.region != 0 {
            return self.bios_prefetch & 0xFFFF;
        }
        let rom = (8..=12)
            .contains(&(address >> 24))
            .then(|| self.rom_half(address))
            .flatten();
        let bus = self
            .with_system(|system| system.memory_mut().load16(address, cycles))
            .unwrap_or(0);
        rom.unwrap_or(bus)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        if address < GBA_BIOS_SIZE && self.region != 0 {
            return (self.bios_prefetch >> ((address & 3) * 8)) & 0xFF;
        }
        let rom = (8..=12)
            .contains(&(address >> 24))
            .then(|| self.rom_byte(address))
            .flatten();
        let bus = self
            .with_system(|system| system.memory_mut().load8(address, cycles))
            .unwrap_or(0);
        rom.unwrap_or(bus)
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.with_system(|system| system.memory_mut().store32(address, value, cycles));
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.with_system(|system| system.memory_mut().store16(address, value, cycles));
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.with_system(|system| system.memory_mut().store8(address, value, cycles));
    }

    fn load_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.pending_load_mask = Some(mask as u32 & 0xFFFF);
        if !(8..=13).contains(&(address >> 24)) {
            return self
                .with_system(|system| {
                    system.memory_mut().load_multiple(
                        address,
                        mask as u32,
                        MemoryLsmDirection(direction as u32),
                        cycles,
                    )
                })
                .unwrap_or(0);
        }
        // The bus's ROM size is still unset, so walk a cartridge transfer itself.
        let direction = MemoryLsmDirection(direction as u32);
        let mut offset: u32 = 4;
        let mut address = address;
        let mut popcount = 0u32;
        if direction.is_decrement() {
            offset = (-4i32) as u32;
            popcount = (mask as u32).count_ones();
            address = address.wrapping_sub((popcount << 2).wrapping_sub(4));
        }
        if direction.is_before() {
            address = address.wrapping_add(offset);
        }
        let misalign = address & 3;
        address &= !3;
        let mut counter = cycles;
        if mask == 0 {
            let value = self.load32(address, counter.as_deref_mut());
            self.write_host_gpr(ARM_PC, value);
            address = address.wrapping_add(64);
        }
        for register in 0..16 {
            if mask & (1 << register) != 0 {
                let value = self.load32(address, counter.as_deref_mut());
                self.write_host_gpr(register, value);
                address = address.wrapping_add(4);
            }
        }
        if direction.is_before() {
            address = address.wrapping_sub(offset);
        }
        if direction.is_decrement() {
            address = address.wrapping_sub((popcount << 2).wrapping_add(4));
        }
        address | misalign
    }

    fn store_multiple(
        &mut self,
        address: u32,
        mask: i32,
        direction: ArmLsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.with_system(|system| {
            system.memory_mut().store_multiple(
                address,
                mask as u32,
                MemoryLsmDirection(direction as u32),
                cycles,
            )
        })
        .unwrap_or(0)
    }

    fn set_active_region(&mut self, address: u32) {
        let thumb = self.thumb;
        let Some(ptr) = self.system else {
            self.region = -1;
            self.mask = 0;
            return;
        };
        let system = unsafe { machine(ptr) };
        system.memory_mut().select_active_region(address);
        let rom_size = system.host().rom_size as u32;
        let rom_mask = system.host().rom_mask;
        let region = (address >> 24) as i32;
        let (valid, base_mask) = match region {
            0 => (true, GBA_BIOS_SIZE - 1),
            2 => (true, gba_core::GBA_SIZE_EWRAM as u32 - 1),
            3 => (true, gba_core::GBA_SIZE_IWRAM as u32 - 1),
            5 => (true, gba_core::GBA_SIZE_PALETTE_RAM as u32 - 1),
            6 => (
                true,
                if address & 0x1_0000 != 0 {
                    0x7FFF
                } else {
                    0xFFFF
                },
            ),
            7 => (true, gba_core::GBA_SIZE_OAM as u32 - 1),
            8..=13 => ((address & 0x1FF_FFFF) < rom_size, rom_mask),
            _ => (false, 0),
        };
        if valid {
            let bus = system.memory();
            self.cycles = [
                bus.waitstates_seq32(region as usize),
                bus.waitstates_seq16(region as usize),
                bus.waitstates_nonseq32(region as usize),
                bus.waitstates_nonseq16(region as usize),
            ];
        }
        if valid {
            self.region = region;
            self.mask = base_mask & if thumb { !1u32 } else { !3u32 };
        } else {
            self.region = -1;
            self.mask = 0;
        }
    }

    fn load_active32(&self, address: u32) -> u32 {
        let Some(ptr) = self.system else {
            return 0;
        };
        let host = unsafe { (*ptr).host() };
        match self.region {
            0 => read_word(&host.bios, address),
            2 => read_word(&host.wram, address),
            3 => read_word(&host.iwram, address),
            5 => read_word(&host.pram, address),
            6 => read_word(&host.vram, address),
            7 => read_word(&host.oam, address),
            8..=13 => read_word(&host.rom, address),
            _ => 0,
        }
    }

    fn load_active16(&self, address: u32) -> u32 {
        let Some(ptr) = self.system else {
            return 0;
        };
        let host = unsafe { (*ptr).host() };
        match self.region {
            0 => read_half(&host.bios, address),
            2 => read_half(&host.wram, address),
            3 => read_half(&host.iwram, address),
            5 => read_half(&host.pram, address),
            6 => read_half(&host.vram, address),
            7 => read_half(&host.oam, address),
            8..=13 => read_half(&host.rom, address),
            _ => 0,
        }
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.thumb = thumb;
        if thumb {
            self.mask |= 2;
        } else {
            self.mask &= !2;
        }
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.with_system(|system| system.memory_mut().memory_stall(wait))
            .unwrap_or(wait)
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
        self.0
            .borrow_mut()
            .store32(address, value as u32, cycles);
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        self.0
            .borrow_mut()
            .store16(address, value as u16, cycles);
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
        self.0.borrow().mask
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.0.borrow().cycles[0] as u32
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.0.borrow().cycles[1] as u32
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.0.borrow().cycles[2] as u32
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.0.borrow().cycles[3] as u32
    }

    fn set_active_region(&mut self, address: u32) {
        self.0.borrow_mut().set_active_region(address);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        self.0.borrow().load_active32(address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        self.0.borrow().load_active16(address)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        self.0.borrow_mut().set_thumb_mode(thumb);
    }

    fn stall(&mut self, wait: i32) -> i32 {
        self.0.borrow_mut().stall(wait)
    }

    fn access_source(&self) -> ArmAccessSource {
        self.0.borrow().access_source
    }

    fn set_access_source(&mut self, source: ArmAccessSource) {
        self.0.borrow_mut().access_source = source;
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
        self.system
            .memory_mut()
            .store8(address, value, cycles);
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.system
            .memory_mut()
            .store16(address, value, cycles);
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.system
            .memory_mut()
            .store32(address, value, cycles);
    }

    fn access_source(&self) -> gba_bios::AccessSource {
        match self.bus.borrow().access_source {
            ArmAccessSource::Unknown => gba_bios::AccessSource::Unknown,
            ArmAccessSource::Program => gba_bios::AccessSource::Program,
            ArmAccessSource::Dma => gba_bios::AccessSource::Dma,
            ArmAccessSource::System => gba_bios::AccessSource::System,
            ArmAccessSource::Decompress => gba_bios::AccessSource::Decompress,
            ArmAccessSource::Copy => gba_bios::AccessSource::Copy,
        }
    }

    fn set_access_source(&mut self, source: gba_bios::AccessSource) {
        self.bus.borrow_mut().access_source = match source {
            gba_bios::AccessSource::Unknown => ArmAccessSource::Unknown,
            gba_bios::AccessSource::Program => ArmAccessSource::Program,
            gba_bios::AccessSource::Dma => ArmAccessSource::Dma,
            gba_bios::AccessSource::System => ArmAccessSource::System,
            gba_bios::AccessSource::Decompress => ArmAccessSource::Decompress,
            gba_bios::AccessSource::Copy => ArmAccessSource::Copy,
        };
    }

    fn active_region(&self) -> i32 {
        self.system.memory().active_region()
    }

    fn set_active_region(&mut self, region: i32) {
        self.system
            .memory_mut()
            .select_active_region((region as u32) << 24);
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
        self.bus.borrow_mut().bios_prefetch = value;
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
        executor.cpu.core.state = unsafe { (*ptr).host().cpu.state };
        // The board's standalone CPU frame has no memory, so `ARMReset`/`GBASkipBIOS` could not
        // fill the prefetch pipeline. Rebuild it from the current PC through the real bus.
        executor.reload_prefetch(ptr);
        executor.publish_full(ptr);
        executor.uninstall();
        executor
    }

    /// Reloads `prefetch[0..2]` for the instruction at the current PC.
    fn reload_prefetch(&mut self, system: *mut GbaSystem) {
        self.publish(system);
        let state = self.cpu.core.state;
        let pc = state.regs.gprs[ARM_PC] as u32;
        let thumb = state.execution_mode == CpuMode::Thumb;
        self.bus.borrow_mut().thumb = thumb;
        self.bus.borrow_mut().set_active_region(pc & !3);
        let mask = self.bus.borrow().mask;
        let prefetch = if thumb {
            [
                self.bus.borrow().load_active16(pc.wrapping_sub(2) & mask),
                self.bus.borrow().load_active16(pc & mask),
            ]
        } else {
            [
                self.bus.borrow().load_active32(pc.wrapping_sub(4) & mask),
                self.bus.borrow().load_active32(pc & mask),
            ]
        };
        self.cpu.core.state.prefetch = prefetch;
    }

    fn install(&mut self, system: *mut GbaSystem) {
        self.bus.borrow_mut().system = Some(system);
    }

    fn uninstall(&mut self) {
        self.bus.borrow_mut().system = None;
    }

    fn set_bus_mode(&mut self) {
        let thumb = self.cpu.core.state.execution_mode == CpuMode::Thumb;
        self.bus.borrow_mut().thumb = thumb;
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
        self.set_bus_mode();
        self.bus
            .borrow_mut()
            .set_active_region(self.cpu.core.state.regs.gprs[ARM_PC] as u32);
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
