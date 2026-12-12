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
//! 240x160 framebuffer. `--wav` writes the stereo 16-bit PCM the audio unit produced during the
//! run. `--audio` (or the `--window` default) resamples the audio unit's 32768 Hz output to the
//! default output device and plays it from a bounded ring buffer; the audio buffer is drained
//! every frame so it never grows without bound.
//!
//! `--rewind` / `--rewind-to` keep a ring of savestates (via [`crate::rewind`]). Restoring one
//! also replays the saved display registers into the rasterizer, because `video.restore` resets
//! it; the frame before the target is replayed from its captured state so a rewound PPM/WAV
//! matches a direct run of that many frames.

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
use gba_video::{VideoHost as _, VideoRenderer as _};

use crate::rewind::{FNV_OFFSET_BASIS, FNV_PRIME, Ring, Snapshot};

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

/// The optional savestate files for a run.
#[derive(Clone, Copy, Default)]
pub struct StatePaths<'a> {
    /// Written after the frame loop (`--save-state`).
    pub save: Option<&'a str>,
    /// Loaded before running (`--load-state`).
    pub load: Option<&'a str>,
}

/// Everything a GBA run needs besides the ROM.
pub struct RunOptions<'a> {
    /// Number of frames to execute.
    pub frames: u32,
    /// Print per-frame hashes.
    pub hashes: bool,
    /// Frames between rendered frames (`opts.frameskip`); negative is automatic.
    pub frameskip: i32,
    /// Write the final frame as a PPM.
    pub ppm: Option<&'a str>,
    /// Write the captured audio as a WAV.
    pub wav: Option<&'a str>,
    /// Savestate paths.
    pub state: StatePaths<'a>,
    /// Cheat codes to decode and apply every frame.
    pub cheats: &'a [String],
    /// Lua script to load and run before the frame loop.
    pub script: Option<&'a str>,
    /// Live window settings; `None` keeps the headless path.
    pub present: Option<crate::present::PresentOptions>,
    /// Live audio settings; `None` keeps the headless path.
    pub audio: Option<crate::audio::Request>,
    /// Rewind ring settings; `None` disables capture.
    pub rewind: Option<crate::rewind::Options>,
}

/// Runs a GBA ROM, printing the same style of summary as the Game Boy path.
pub fn run(rom_path: &str, rom: Vec<u8>, options: RunOptions<'_>) -> ExitCode {
    match run_inner(rom_path, rom, options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("mgba-pure: {message}");
            }
            ExitCode::FAILURE
        }
    }
}

fn run_inner(rom_path: &str, rom: Vec<u8>, options: RunOptions<'_>) -> Result<(), String> {
    let RunOptions {
        frames,
        hashes,
        frameskip,
        ppm,
        wav,
        state: state_paths,
        cheats: cheat_codes,
        script,
        present: present_options,
        audio: audio_request,
        rewind,
    } = options;
    let StatePaths {
        save: save_state,
        load: load_state,
    } = state_paths;
    let rom_len = rom.len();
    let mut core = GbaCore::new();
    core.set_options(CoreOptions {
        skip_bios: true,
        frameskip,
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

    if let Some(path) = load_state {
        let state = std::fs::read(path)
            .map_err(|error| format!("cannot read save state {path}: {error}"))?;
        if state.len() != gba_core::STATE_SIZE {
            return Err(format!(
                "invalid save state {path}: expected {} bytes, got {}",
                gba_core::STATE_SIZE,
                state.len()
            ));
        }
        if !core.load_state(&state) {
            return Err(format!("invalid save state {path}"));
        }
        // `GbaCore::load_state` restores the video unit before the I/O page, so the video unit
        // schedules its next event from the pre-load VCOUNT/DISPSTAT. The I/O page is now the
        // saved one; replaying the restore (all assignments are idempotent) lets the video unit
        // see those registers, which keeps the frame clock aligned across the load.
        if !core.load_state(&state) {
            return Err(format!("invalid save state {path}"));
        }
        println!("state: loaded {path} ({} bytes)", state.len());
    }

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

    let mut cheats = crate::cheat::GbaCheats::parse(cheat_codes, &mut core)?;
    if let Some(cheats) = &cheats {
        print!("{}", cheats.report());
    }

    let core = Rc::new(RefCell::new(core));
    let mut script_runtime = None;
    if let Some(path) = script {
        let screenshot_renderer = Rc::clone(&renderer);
        let screenshot: crate::script::Screenshot = Rc::new(move |path| {
            let Some(path) = path else {
                return Ok(());
            };
            let rasterizer = screenshot_renderer.borrow();
            let (stride, pixels) = rasterizer.get_pixels();
            write_ppm(path, stride, pixels)
        });
        let hook_core = Rc::clone(&core);
        let state_loaded: crate::script::StateLoaded = Rc::new(move |state| {
            if let Err(message) = gba_restore_state(&mut hook_core.borrow_mut(), state) {
                eprintln!("mgba-pure: {message}");
            }
        });
        let before = core.borrow().frame_counter();
        match crate::script::Runtime::start(
            Rc::clone(&core),
            path,
            screenshot,
            Some(state_loaded),
            (
                gba_core::GBA_VIDEO_HORIZONTAL_PIXELS,
                gba_core::GBA_VIDEO_VERTICAL_PIXELS,
            ),
        ) {
            Ok(runtime) => {
                println!(
                    "script: {path} (frames {before} -> {})",
                    core.borrow().frame_counter()
                );
                script_runtime = Some(runtime);
            }
            Err(crate::script::Error::Reported) => return Err(String::new()),
            Err(crate::script::Error::Message(message)) => return Err(message),
        }
    }

    let mut presentation = match present_options {
        Some(options) => Some(crate::present::Presentation::new(
            "mgba-pure",
            gba_core::GBA_VIDEO_HORIZONTAL_PIXELS as usize,
            gba_core::GBA_VIDEO_VERTICAL_PIXELS as usize,
            options,
        )?),
        None => None,
    };

    let mut audio = match audio_request {
        None => None,
        Some(request) => match crate::audio::Output::start(core.borrow().audio_sample_rate(), request) {
            Ok(output) => Some(output),
            Err(message) if request.required => return Err(format!("audio: {message}")),
            Err(message) => {
                eprintln!("mgba-pure: audio: {message}; continuing without sound");
                None
            }
        },
    };

    // `--wav` and live playback both need the samples the audio unit queued, so the buffer is
    // drained every frame instead of growing until the end of the run.
    let capture_audio = wav.is_some() || audio.is_some();
    let mut wav_samples = Vec::new();

    let defer_hashes = rewind.is_some_and(|options| options.target.is_some());
    let mut ring = rewind.map(|options| Ring::new(options.max_frames));
    // A rewind to frame 0 has no frame to redraw; keep the rasterizer's initial buffer instead.
    let mut initial_pixels = (0usize, Vec::new());
    if let Some(ring) = ring.as_mut() {
        {
            let rasterizer = renderer.borrow();
            let (stride, pixels) = rasterizer.get_pixels();
            initial_pixels = (stride, pixels.to_vec());
        }
        ring.push(Snapshot {
            position: 0,
            state: core.borrow_mut().save_state(),
            hash: 0,
            keys: 0,
            audio_len: 0,
        });
    }
    let mut frame_hashes: Vec<u64> = Vec::new();
    let mut summary = FNV_OFFSET_BASIS;
    let mut position = 0u32;
    let mut executions = 0u32;
    while executions < frames {
        executions += 1;

        // Backspace (or the dry-run script) steps the timeline back one frame. The restored
        // position needs a captured predecessor to replay the pixels that were on screen then.
        let rewind_requested = match (presentation.as_mut(), rewind) {
            (Some(presentation), Some(options)) if options.interactive => {
                presentation.rewind_pressed()
            }
            _ => false,
        };
        if rewind_requested
            && let Some(ring) = ring.as_mut()
            && position > 0
            && (position == 1 || ring.get(position - 2).is_some())
        {
            let target = position - 1;
            let audio_len = ring.get(target).map_or(0, |snapshot| snapshot.audio_len);
            let hash = ring.get(target).map_or(0, |snapshot| snapshot.hash);
            gba_rewind_to(
                &mut core.borrow_mut(),
                &renderer,
                ring,
                &initial_pixels,
                target,
            )?;
            ring.truncate_after(target);
            position = target;
            wav_samples.truncate(audio_len);
            frame_hashes.truncate(target as usize);
            println!("rewind: frame {target} ({hash:016x})");
            if let Some(presentation) = presentation.as_mut() {
                let rasterizer = renderer.borrow();
                let (stride, pixels) = rasterizer.get_pixels();
                presentation.present(pixels, stride)?;
            }
            continue;
        }

        let keys = if let Some(presentation) = presentation.as_mut() {
            let keys = presentation.keys();
            core.borrow_mut().set_keys(u32::from(keys));
            keys
        } else {
            0
        };
        let before = core.borrow().system().map_or(0, GbaSystem::frame_counter);
        if let Some(runtime) = script_runtime.as_ref() {
            runtime.run_frame();
        } else {
            core.borrow_mut().run_frame();
        }
        let after = {
            let core = core.borrow();
            core.system()
                .ok_or_else(|| "GBA core has no machine while running".to_owned())?
                .frame_counter()
        };
        if after == before {
            return Err(format!(
                "the machine did not advance a frame at frame {executions}"
            ));
        }

        if let Some(cheats) = cheats.as_mut() {
            cheats.apply(&mut core.borrow_mut());
        }

        if capture_audio {
            let mut core = core.borrow_mut();
            if let Some(system) = core.system_mut() {
                let pending = std::mem::take(&mut system.host_mut().audio_buffer);
                if let Some(audio) = audio.as_mut() {
                    audio.push(&pending);
                    audio.tick();
                }
                if wav.is_some() {
                    wav_samples.extend(pending);
                }
            }
        }

        let hash = {
            let core = core.borrow();
            let system = core
                .system()
                .ok_or_else(|| "GBA core has no machine while running".to_owned())?;
            hash_visible_state(system.host())
        };
        if ring.is_some() {
            frame_hashes.push(hash);
        } else {
            for byte in hash.to_le_bytes() {
                summary ^= u64::from(byte);
                summary = summary.wrapping_mul(FNV_PRIME);
            }
        }
        if hashes && !defer_hashes {
            println!("frame {position}: {hash:016x}");
        }
        if let Some(ring) = ring.as_mut() {
            ring.push(Snapshot {
                position: position + 1,
                state: core.borrow_mut().save_state(),
                hash,
                keys,
                audio_len: wav_samples.len(),
            });
        }
        position += 1;

        let open = if let Some(presentation) = presentation.as_mut() {
            let rasterizer = renderer.borrow();
            let (stride, pixels) = rasterizer.get_pixels();
            presentation.present(pixels, stride)?
        } else {
            true
        };
        if !open {
            break;
        }
    }

    if let Some(target) = rewind.and_then(|options| options.target) {
        let ring = ring.as_mut().expect("rewind options create a ring");
        if ring.get(target).is_none() {
            return Err(format!(
                "cannot rewind to frame {target}: the ring holds {}",
                ring.span().map_or_else(
                    || "nothing".to_owned(),
                    |(first, last)| format!("frames {first}..={last}")
                )
            ));
        }
        let audio_len = ring.get(target).map_or(0, |snapshot| snapshot.audio_len);
        gba_rewind_to(
            &mut core.borrow_mut(),
            &renderer,
            ring,
            &initial_pixels,
            target,
        )?;
        position = target;
        wav_samples.truncate(audio_len);
        frame_hashes.truncate(target as usize);
        ring.truncate_after(target);
        if hashes {
            for (number, hash) in frame_hashes.iter().enumerate() {
                println!("frame {number}: {hash:016x}");
            }
        }
    }
    if ring.is_some() {
        summary = crate::rewind::summary(&frame_hashes);
    }

    let (pc, mode, clock, rendered) = {
        let core = core.borrow();
        let system = core
            .system()
            .ok_or_else(|| "GBA core has no machine at the end of the run".to_owned())?;
        let state = system.host().cpu.state;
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
        (
            state.regs.gprs[ARM_PC] as u32,
            mode,
            system.host().clock.global_cycles,
            rendered,
        )
    };

    println!("frames: {position}");
    println!("pc: 0x{pc:08X}");
    println!("mode: {mode}");
    println!("clock: {clock} cycles");
    println!(
        "cpu: {mode}, {} instructions executed",
        instruction_count.get()
    );
    println!("summary: {summary:016x}");
    println!("renderer: software, {rendered} frames presented");
    if let Some(ring) = &ring {
        println!("{}", ring.report());
    }
    if let Some(presentation) = &presentation {
        crate::report_window(presentation);
    }
    if let Some(audio) = &audio {
        audio.report();
    }
    if let Some(path) = ppm {
        let rasterizer = renderer.borrow();
        let (stride, pixels) = rasterizer.get_pixels();
        write_ppm(path, stride, pixels)?;
        println!("ppm: {path}");
    }
    if let Some(path) = wav {
        let sample_count = wav_samples.len();
        let sample_rate = core.borrow().audio_sample_rate();
        crate::write_wav(
            path,
            sample_rate,
            sample_count,
            wav_samples.iter().map(|sample| (sample.left, sample.right)),
        )?;
        println!("wav: {path} ({sample_count} samples, {sample_rate} Hz stereo)");
    }
    if let Some(path) = save_state {
        let state = core.borrow_mut().save_state();
        if state.is_empty() {
            return Err("cannot save state: the GBA core has no machine".to_owned());
        }
        std::fs::write(path, &state)
            .map_err(|error| format!("cannot write save state {path}: {error}"))?;
        println!("state: saved {path} ({} bytes)", state.len());
    }
    Ok(())
}

/// A GBA machine wired for the cinema runner.
///
/// The cinema runner drives the same setup as [`run_inner`] (software sink, executor, reset)
/// without the presentation, audio, scripting or rewind layers. Frames are read back from the
/// rasterizer after each [`Self::run_frame`].
pub(crate) struct CinemaMachine {
    core: GbaCore,
    renderer: Rc<RefCell<Renderer>>,
}

impl CinemaMachine {
    pub(crate) fn new(rom: Vec<u8>) -> Result<Self, String> {
        let mut core = GbaCore::new();
        core.set_options(CoreOptions {
            skip_bios: true,
            ..CoreOptions::default()
        });
        if !core.init() {
            return Err("GBA core initialisation failed".to_owned());
        }
        if !core.load_rom(&mut VecFile::new(rom)) {
            return Err("failed to load GBA ROM".to_owned());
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

        {
            let system = core
                .system_mut()
                .ok_or_else(|| "GBA core has no machine after reset".to_owned())?;
            let instructions = Rc::new(Cell::new(0u64));
            let executor = GbaExecutor::new(system, instructions);
            system.set_executor(Box::new(executor));
        }

        Ok(Self { core, renderer })
    }

    pub(crate) fn run_frame(&mut self) {
        self.core.run_frame();
    }

    pub(crate) fn set_keys(&mut self, keys: u32) {
        self.core.set_keys(keys);
    }

    pub(crate) fn frame_counter(&self) -> u32 {
        self.core.frame_counter()
    }

    pub(crate) fn capture(&self) -> Vec<u32> {
        let renderer = self.renderer.borrow();
        let (_, pixels) = renderer.get_pixels();
        pixels.to_vec()
    }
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

/// Loads a Game Boy Advance savestate.
///
/// `load_state` restores the video unit before the I/O page, so the video unit schedules its
/// next event from the pre-load VCOUNT/DISPSTAT; replaying the restore (all assignments are
/// idempotent) lets it see the saved registers, which keeps the frame clock aligned.
fn gba_restore_state(core: &mut GbaCore, state: &[u8]) -> Result<(), String> {
    if !core.load_state(state) || !core.load_state(state) {
        return Err(format!("invalid save state ({} bytes)", state.len()));
    }
    // `video.restore` resets the renderer, which clears its latched display registers. Replaying
    // the restored I/O page the way `GBAVideoAssociateRenderer` does puts the rasterizer back in
    // the state the saved frame was drawn with, so a replayed frame draws matching pixels.
    let Some(system) = core.system_mut() else {
        return Err("GBA core has no machine after loading a state".to_owned());
    };
    let host = system.host_mut();
    let mut units = host.units.borrow_mut();
    let Some(video) = units.video.as_mut() else {
        return Err("GBA machine has no video unit".to_owned());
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
        // `video.c` skips the reserved halfword at 0x4E.
        if address != 0x4E {
            renderer.write_video_register(address, host.read_io(address));
        }
        address += 2;
    }
    Ok(())
}

/// Restores `target` and rebuilds the last frame it drew in the rasterizer's output buffer.
///
/// The pixels are not part of a savestate, so the frame before the target is replayed from its
/// own captured state with the keys held during it; the target state is restored afterwards.
fn gba_rewind_to(
    core: &mut GbaCore,
    renderer: &Rc<RefCell<Renderer>>,
    ring: &Ring,
    initial_pixels: &(usize, Vec<u32>),
    target: u32,
) -> Result<(), String> {
    let target_state = ring
        .get(target)
        .ok_or_else(|| format!("frame {target} is no longer in the rewind ring"))?;
    gba_restore_state(core, &target_state.state)?;
    if target == 0 {
        // A direct `--frames 0` run leaves the freshly created rasterizer buffer in place.
        renderer
            .borrow_mut()
            .put_pixels(initial_pixels.0, &initial_pixels.1);
        return Ok(());
    }
    let Some(previous) = ring.get(target - 1) else {
        return Ok(());
    };
    let keys = ring.get(target).map_or(0, |snapshot| snapshot.keys);
    gba_restore_state(core, &previous.state)?;
    core.set_keys(u32::from(keys));
    core.run_frame();
    if let Some(system) = core.system_mut() {
        system.host_mut().audio_buffer.clear();
    }
    gba_restore_state(core, &target_state.state)
}

/// `arm-core`'s memory seam over the board.
///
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
        self.bus
            .borrow_mut()
            .set_access_source(match source {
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
