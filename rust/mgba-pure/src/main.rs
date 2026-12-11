//! A pure-Rust Game Boy / Game Boy Color / Game Boy Advance runner.
//!
//! The binary wires the ported mGBA crates together. Game Boy and Game Boy Color ROMs run
//! through [`gb_core::GbCore`] / [`gb_machine`]; Game Boy Advance ROMs run through
//! [`gba_core::GbaCore`] with the [`arm_isa::Cpu`]-backed executor in [`gba`]. It never touches
//! the C core or `mgba-app`.
//!
//! GB/GBC pixels are produced by the ported software renderer (`gb_software_renderer`), installed
//! as the machine's [`Renderer`]. It is driven live by the video unit: register and palette
//! writes, VRAM/OAM mirrors, partial scanline ranges (`draw_range`), scanline ends and frame ends,
//! exactly the callbacks `src/gb/renderers/software.c` receives. `--ppm` writes the renderer's
//! finished 160x144 framebuffer and `--wav` writes the stereo 16-bit PCM the audio unit produced
//! during the run.
//!
//! `--window` presents each frame in a live window (minifb) sized to the native framebuffer times
//! `--scale`, paced to 60 fps; keyboard input feeds the emulated keys and Esc or closing the
//! window ends the run. `--window-dry-run` exercises the same presentation path without opening a
//! window, for headless smoke tests. `--window` also plays the emulated sound through the default
//! output device (cpal); `--audio` asks for it explicitly and `--audio-dry-run` runs the same
//! pipeline with a simulated consumer, for headless smoke tests. A missing output device is fatal
//! (exit code 1) only for an explicit `--audio`; the `--window` default warns and continues
//! silently, so the run still exits 0.

use std::cell::RefCell;
use std::io::Write;
use std::process::ExitCode;
use std::rc::Rc;

mod audio;
mod cheat;
mod gba;
mod present;

use gb_core::{
    AvStream, CoreCallbacks, CoreOptions, File, GbCore, Platform, Rumble, SeekWhence, Sync,
};
use gb_machine::{Renderer, RendererHandle};
use gb_software_renderer as sw;
use gb_video::{GbModel as VideoModel, VideoRenderer};

const SCREEN_WIDTH: usize = 160;
const SCREEN_HEIGHT: usize = 144;

const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;

/// `struct VFile` backed by a byte vector.
struct VecFile {
    data: Vec<u8>,
    position: usize,
}

impl VecFile {
    fn new(data: Vec<u8>) -> Self {
        Self { data, position: 0 }
    }
}

impl File for VecFile {
    fn size(&mut self) -> i64 {
        self.data.len() as i64
    }

    fn seek(&mut self, offset: i64, whence: SeekWhence) -> i64 {
        let base = match whence {
            SeekWhence::Start => 0,
            SeekWhence::Current => self.position as i64,
            SeekWhence::End => self.data.len() as i64,
        };
        let target = base.saturating_add(offset);
        if target < 0 {
            return -1;
        }
        self.position = target as usize;
        target
    }

    fn read(&mut self, buffer: &mut [u8]) -> usize {
        let available = self.data.len().saturating_sub(self.position);
        let count = available.min(buffer.len());
        buffer[..count].copy_from_slice(&self.data[self.position..self.position + count]);
        self.position += count;
        count
    }

    fn write(&mut self, buffer: &[u8]) -> usize {
        if self.position > self.data.len() {
            self.data.resize(self.position, 0);
        }
        let end = self.position + buffer.len();
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[self.position..end].copy_from_slice(buffer);
        self.position = end;
        buffer.len()
    }

    fn truncate(&mut self, size: u64) {
        self.data.resize(size as usize, 0);
    }

    fn sync(&mut self, _buffer: &[u8]) -> bool {
        true
    }
}

/// `mCorePlatform`: reads a file into memory on demand.
struct MemoryPlatform;

impl Platform for MemoryPlatform {
    fn open_file(&self, path: &str) -> Option<Box<dyn File>> {
        std::fs::read(path)
            .ok()
            .map(|data| Box::new(VecFile::new(data)) as Box<dyn File>)
    }
}

/// `struct mAVStream` with no consumer attached.
struct NullStream;

impl AvStream for NullStream {}

/// `struct mCoreSync` for a single-threaded runner.
struct LocalSync;

impl Sync for LocalSync {}

/// `struct mRumble` sink.
struct NullRumble;

impl Rumble for NullRumble {
    fn integrate(&mut self, _samples: u32) {}
}

/// Counters proving the PPU reached the renderer.
#[derive(Debug, Default)]
struct RenderStats {
    draw_ranges: u64,
    scanlines: u64,
    frames: u64,
}

/// The renderer the video unit drives: the ported GB software renderer behind the machine seam.
///
/// `gb_video` calls it exactly as the C video unit calls `struct GBVideoRenderer`: registers and
/// palettes as they are written, partial scanline ranges as mode 3 advances, then the scanline and
/// frame ends. VRAM and OAM are mirrored in by the machine (`Renderer::sync_*`), since the ported
/// renderer owns the buffers the C struct reaches through pointers.
struct SoftwareRenderer {
    stats: Rc<RefCell<RenderStats>>,
    renderer: sw::Renderer<sw::OwnedMemory>,
}

impl SoftwareRenderer {
    fn new(model: sw::GbModel, borders: bool, stats: Rc<RefCell<RenderStats>>) -> Self {
        Self {
            stats,
            renderer: sw::Renderer::new(model, borders, sw::OwnedMemory::new()),
        }
    }
}

impl VideoRenderer for SoftwareRenderer {
    fn init(&mut self, model: VideoModel, borders: bool) {
        self.renderer.init(sw::GbModel(model.0), borders);
        // `GBVideoReset` zeroes the machine's VRAM/OAM before initialising the renderer; a
        // renderer installed over live memory is seeded by `GbSystem::set_renderer` right after
        // this call, and state load is followed by a full sync as well.
        let memory = self.renderer.memory_mut();
        memory.vram.fill(0);
        memory.oam.fill(0);
    }

    fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        self.renderer.write_video_register(address, value)
    }

    fn write_sgb_packet(&mut self, data: &[u8]) {
        self.renderer.write_sgb_packet(data);
    }

    fn write_vram(&mut self, address: u16) {
        self.renderer.write_vram(address);
    }

    fn write_oam(&mut self, oam: u16) {
        self.renderer.write_oam(oam);
    }

    fn write_palette(&mut self, index: i32, value: u16) {
        self.renderer.write_palette(index, value);
    }

    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.renderer.draw_range(start_x, end_x, y);
        self.stats.borrow_mut().draw_ranges += 1;
    }

    fn finish_scanline(&mut self, y: i32) {
        self.renderer.finish_scanline(y);
        self.stats.borrow_mut().scanlines += 1;
    }

    fn finish_frame(&mut self) {
        self.renderer.finish_frame();
        self.stats.borrow_mut().frames += 1;
    }

    fn enable_sgb_border(&mut self, enable: bool) {
        self.renderer.enable_sgb_border(enable);
    }

    fn set_sgb_render_mode(&mut self, mode: i32) {
        self.renderer.sgb_render_mode = mode;
    }
}

impl Renderer for SoftwareRenderer {
    fn get_pixels(&self) -> (usize, &[u32]) {
        let (pixels, stride) = self.renderer.get_pixels();
        (stride, pixels)
    }

    fn sync_vram(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().vram.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_oam(&mut self, offset: usize, value: u8) {
        if let Some(byte) = self.renderer.memory_mut().oam.get_mut(offset) {
            *byte = value;
        }
    }

    fn sync_memory(&mut self, vram: &[u8], oam: &[u8]) {
        let memory = self.renderer.memory_mut();
        let vram_len = memory.vram.len().min(vram.len());
        memory.vram[..vram_len].copy_from_slice(&vram[..vram_len]);
        let oam_len = memory.oam.len().min(oam.len());
        memory.oam[..oam_len].copy_from_slice(&oam[..oam_len]);
    }
}

/// Crops the renderer's top-left 160x144 screen out of its 256x224 (SGB-sized) buffer.
fn copy_screen(pixels: &[u32], stride: usize, output: &mut [u32]) {
    for y in 0..SCREEN_HEIGHT {
        let row = y * stride;
        let source = &pixels[row..row + SCREEN_WIDTH];
        output[y * SCREEN_WIDTH..][..SCREEN_WIDTH].copy_from_slice(source);
    }
}

/// Writes the 160x144 frame as a binary PPM (`P6`).
///
/// The software renderer packs colours as `0x00BBGGRR` (`mColor` in the 32-bit build), so the PPM
/// channels are taken from the low three bytes in red, green, blue order.
fn write_ppm(path: &str, frame: &[u32]) -> Result<(), String> {
    if frame.len() < SCREEN_WIDTH * SCREEN_HEIGHT {
        return Err(format!(
            "framebuffer is {} pixels, expected {SCREEN_WIDTH}x{SCREEN_HEIGHT}",
            frame.len()
        ));
    }
    let mut data = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT * 3 + 16);
    data.extend_from_slice(b"P6\n160 144\n255\n");
    for &pixel in &frame[..SCREEN_WIDTH * SCREEN_HEIGHT] {
        data.push((pixel & 0xFF) as u8);
        data.push(((pixel >> 8) & 0xFF) as u8);
        data.push(((pixel >> 16) & 0xFF) as u8);
    }
    std::fs::write(path, &data).map_err(|error| format!("cannot write {path}: {error}"))
}

/// Writes stereo 16-bit PCM frames as a canonical RIFF/WAVE file.
///
/// Both ported audio units produce `StereoSample`-style frames, so every WAV written here is
/// stereo. `samples` yields one `(left, right)` pair per frame; the header sizes are derived
/// from `frame_count` so the samples can be streamed instead of staged in a second buffer.
fn write_wav<I>(path: &str, sample_rate: u32, frame_count: usize, samples: I) -> Result<(), String>
where
    I: IntoIterator<Item = (i16, i16)>,
{
    const CHANNELS: u16 = 2;
    const BITS_PER_SAMPLE: u16 = 16;
    const BLOCK_ALIGN: u16 = CHANNELS * (BITS_PER_SAMPLE / 8);

    let data_len = frame_count
        .checked_mul(usize::from(BLOCK_ALIGN))
        .and_then(|len| u32::try_from(len).ok())
        .ok_or_else(|| format!("audio is too long for a WAV file: {frame_count} frames"))?;
    let riff_len = 36u32
        .checked_add(data_len)
        .ok_or_else(|| "audio is too long for a WAV file".to_owned())?;
    let byte_rate = sample_rate * u32::from(BLOCK_ALIGN);

    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&riff_len.to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    header.extend_from_slice(&CHANNELS.to_le_bytes());
    header.extend_from_slice(&sample_rate.to_le_bytes());
    header.extend_from_slice(&byte_rate.to_le_bytes());
    header.extend_from_slice(&BLOCK_ALIGN.to_le_bytes());
    header.extend_from_slice(&BITS_PER_SAMPLE.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data_len.to_le_bytes());

    let file =
        std::fs::File::create(path).map_err(|error| format!("cannot write {path}: {error}"))?;
    let mut writer = std::io::BufWriter::new(file);
    let fail = |error: std::io::Error| format!("cannot write {path}: {error}");
    writer.write_all(&header).map_err(fail)?;
    for (left, right) in samples {
        writer.write_all(&left.to_le_bytes()).map_err(fail)?;
        writer.write_all(&right.to_le_bytes()).map_err(fail)?;
    }
    writer.flush().map_err(fail)
}

fn hash_frame(frame: &[u32]) -> u64 {
    let mut hash = FNV_OFFSET_BASIS;
    for pixel in frame {
        for byte in pixel.to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    hash
}

struct Args {
    rom: String,
    frames: u32,
    hashes: bool,
    ppm: Option<String>,
    wav: Option<String>,
    save_state: Option<String>,
    load_state: Option<String>,
    cheats: Vec<String>,
    cheat_file: Option<String>,
    window: bool,
    scale: usize,
    window_dry_run: bool,
    audio: bool,
    audio_dry_run: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut rom = None;
    let mut frames = 60u32;
    let mut hashes = false;
    let mut ppm = None;
    let mut wav = None;
    let mut save_state = None;
    let mut load_state = None;
    let mut cheats = Vec::new();
    let mut cheat_file = None;
    let mut window = false;
    let mut scale = 1usize;
    let mut scale_given = false;
    let mut window_dry_run = false;
    let mut audio = false;
    let mut audio_dry_run = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--frames" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--frames needs a value".to_owned())?;
                frames = value
                    .parse()
                    .map_err(|_| format!("invalid frame count: {value}"))?;
            }
            "--ppm" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--ppm needs a path".to_owned())?;
                ppm = Some(value);
            }
            "--wav" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--wav needs a path".to_owned())?;
                wav = Some(value);
            }
            "--save-state" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--save-state needs a path".to_owned())?;
                save_state = Some(value);
            }
            "--load-state" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--load-state needs a path".to_owned())?;
                load_state = Some(value);
            }
            "--cheat" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--cheat needs a code".to_owned())?;
                cheats.push(value);
            }
            "--cheat-file" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--cheat-file needs a path".to_owned())?;
                cheat_file = Some(value);
            }
            "--scale" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--scale needs a value".to_owned())?;
                scale = value
                    .parse()
                    .map_err(|_| format!("invalid window scale: {value}"))?;
                if scale == 0 {
                    return Err("window scale must be at least 1".to_owned());
                }
                scale_given = true;
            }
            "--window" => window = true,
            "--window-dry-run" => {
                window = true;
                window_dry_run = true;
            }
            "--audio" => audio = true,
            "--audio-dry-run" => audio_dry_run = true,
            "--hash" => hashes = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            other => {
                if rom.replace(other.to_owned()).is_some() {
                    return Err("only one ROM may be given".to_owned());
                }
            }
        }
    }
    if scale_given && !window {
        return Err("--scale requires --window".to_owned());
    }
    if audio && audio_dry_run {
        return Err("--audio and --audio-dry-run cannot be combined".to_owned());
    }
    if audio && !window {
        return Err("--audio requires --window".to_owned());
    }
    if audio && window_dry_run {
        return Err("--audio requires a real window; use --audio-dry-run".to_owned());
    }
    Ok(Args {
        rom: rom.ok_or_else(|| {
            "usage: mgba-pure <rom> [--frames N] [--hash] [--ppm PATH] [--wav PATH] \
             [--save-state PATH] [--load-state PATH] [--cheat CODE]... [--cheat-file PATH] \
             [--window [--scale N] [--audio]] [--window-dry-run [--scale N] [--audio-dry-run]] \
             [--audio-dry-run]"
                .to_owned()
        })?,
        frames,
        hashes,
        ppm,
        wav,
        save_state,
        load_state,
        cheats,
        cheat_file,
        window,
        scale,
        window_dry_run,
        audio,
        audio_dry_run,
    })
}

/// Collects `--cheat` codes and the non-empty, non-comment lines of `--cheat-file`.
fn collect_cheats(args: &Args) -> Result<Vec<String>, String> {
    let mut codes = args.cheats.clone();
    let Some(path) = args.cheat_file.as_deref() else {
        return Ok(codes);
    };
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read cheat file {path}: {error}"))?;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.split_whitespace().nth(2).is_some() {
            return Err(format!(
                "invalid cheat file {path}:{}: expected one code per line",
                index + 1
            ));
        }
        codes.push(line.to_owned());
    }
    Ok(codes)
}

fn report_window(presentation: &present::Presentation) {
    if presentation.is_dry_run() {
        println!(
            "window: dry run, {} frames presented",
            presentation.presented()
        );
    } else {
        println!("window: {} frames presented", presentation.presented());
    }
}

fn program_counter(cpu: &sm83::CpuState) -> u16 {
    cpu.regs.pc
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
    };

    let rom = match std::fs::read(&args.rom) {
        Ok(data) => data,
        Err(error) => {
            eprintln!("mgba-pure: cannot read {}: {error}", args.rom);
            return ExitCode::FAILURE;
        }
    };
    let rom_len = rom.len();
    let cheat_codes = match collect_cheats(&args) {
        Ok(codes) => codes,
        Err(message) => {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
    };

    // `--window` plays sound by default; `--audio` asks explicitly (and treats a missing device
    // as an error), `--audio-dry-run` runs the pipeline against a simulated consumer.
    let audio_request = if args.audio_dry_run {
        Some(audio::Request {
            mode: audio::Mode::DryRun,
            required: false,
        })
    } else if args.audio || (args.window && !args.window_dry_run) {
        Some(audio::Request {
            mode: audio::Mode::Device,
            required: args.audio,
        })
    } else {
        None
    };

    if gba::is_gba_rom(&rom) {
        return gba::run(
            &args.rom,
            rom,
            gba::RunOptions {
                frames: args.frames,
                hashes: args.hashes,
                ppm: args.ppm.as_deref(),
                wav: args.wav.as_deref(),
                state: gba::StatePaths {
                    save: args.save_state.as_deref(),
                    load: args.load_state.as_deref(),
                },
                cheats: &cheat_codes,
                present: args.window.then_some(present::PresentOptions {
                    scale: args.scale,
                    dry_run: args.window_dry_run,
                }),
                audio: audio_request,
            },
        );
    }

    let mut core = GbCore::with_platform(Box::new(MemoryPlatform));
    core.set_av_stream(Some(Box::new(NullStream)));
    core.add_core_callbacks(CoreCallbacks {
        video_frame_started: true,
        video_frame_ended: true,
        ..CoreCallbacks::default()
    });
    core.set_options(CoreOptions {
        skip_bios: true,
        ..CoreOptions::default()
    });
    if !core.init() {
        eprintln!("mgba-pure: core initialisation failed");
        return ExitCode::FAILURE;
    }

    let stats = Rc::new(RefCell::new(RenderStats::default()));
    let renderer_handle: RendererHandle = {
        let Some(mut system) = core.system_mut() else {
            eprintln!("mgba-pure: core has no machine after init");
            return ExitCode::FAILURE;
        };
        let model = sw::GbModel(system.model.0);
        let borders = system.video.sgb_borders;
        system.set_renderer(Box::new(SoftwareRenderer::new(
            model,
            borders,
            Rc::clone(&stats),
        )));
        system.renderer_handle()
    };
    core.set_sync(Some(Box::new(LocalSync)));
    core.set_rumble(Some(Box::new(NullRumble)));

    if !core.load_rom(Box::new(VecFile::new(rom))) {
        eprintln!("mgba-pure: failed to load ROM {}", args.rom);
        return ExitCode::FAILURE;
    }
    core.reset();

    let mut cheats = match cheat::GbCheats::parse(&cheat_codes) {
        Ok(cheats) => cheats,
        Err(message) => {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(path) = args.load_state.as_deref() {
        let state = match std::fs::read(path) {
            Ok(state) => state,
            Err(error) => {
                eprintln!("mgba-pure: cannot read save state {path}: {error}");
                return ExitCode::FAILURE;
            }
        };
        if !core.load_state(&state) {
            eprintln!(
                "mgba-pure: invalid save state {path} ({} bytes)",
                state.len()
            );
            return ExitCode::FAILURE;
        }
        // The state replaces the machine's VRAM/OAM wholesale, so refill the software
        // renderer's own copy after the video unit re-initialised it.
        let Some(system) = core.system() else {
            eprintln!("mgba-pure: core has no machine after loading a state");
            return ExitCode::FAILURE;
        };
        let mut guard = renderer_handle.borrow_mut();
        let Some(renderer) = guard.as_mut() else {
            eprintln!("mgba-pure: no renderer installed");
            return ExitCode::FAILURE;
        };
        renderer.sync_memory(&system.vram, &system.oam);
        drop(guard);
        drop(system);
        println!("state: loaded {path} ({} bytes)", state.len());
    }
    let (model, title) = {
        let Some(system) = core.system() else {
            eprintln!("mgba-pure: core has no machine after reset");
            return ExitCode::FAILURE;
        };
        let model = gb_machine::model_to_name(system.model)
            .unwrap_or("unknown")
            .to_owned();
        drop(system);
        let info = core.game_info();
        let title = info
            .title
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte))
            .collect::<String>();
        (model, title)
    };

    println!("ROM: {} ({rom_len} bytes)", args.rom);
    println!("model: {model}");
    if !title.is_empty() {
        println!("title: {title}");
    }
    println!("savestate: {} bytes", gb_serialize::STATE_SIZE);
    if let Some(cheats) = &cheats {
        print!("{}", cheats.report());
    }

    let mut presentation = if args.window {
        match present::Presentation::new(
            "mgba-pure",
            SCREEN_WIDTH,
            SCREEN_HEIGHT,
            present::PresentOptions {
                scale: args.scale,
                dry_run: args.window_dry_run,
            },
        ) {
            Ok(presentation) => Some(presentation),
            Err(message) => {
                eprintln!("mgba-pure: {message}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };

    let mut audio = match audio_request {
        None => None,
        Some(request) => match audio::Output::start(core.audio_sample_rate(), request) {
            Ok(output) => Some(output),
            Err(message) if request.required => {
                eprintln!("mgba-pure: audio: {message}");
                return ExitCode::FAILURE;
            }
            Err(message) => {
                eprintln!("mgba-pure: audio: {message}; continuing without sound");
                None
            }
        },
    };

    let mut framebuffer = vec![0u32; SCREEN_WIDTH * SCREEN_HEIGHT];
    let mut summary = FNV_OFFSET_BASIS;
    let mut completed = 0u32;
    // The machine's audio buffer is the frontend hand-off; drain it every frame so it does not
    // grow without bound (and so a save state stays inside `gb_core::STATE_SIZE`). The collected
    // samples are exactly what the core had queued, preserving `--wav`.
    let mut audio_samples = Vec::new();
    for frame_number in 0..args.frames {
        if let Some(presentation) = presentation.as_ref() {
            core.set_keys(u32::from(presentation.keys() & 0xFF));
        }
        let before = core
            .system()
            .map_or(0, |system| system.frame_counter());
        core.run_frame();
        let after = core
            .system()
            .map_or(before, |system| system.frame_counter());
        if after == before {
            eprintln!("mgba-pure: the machine did not advance a frame at frame {frame_number}");
            return ExitCode::FAILURE;
        }

        if let Some(cheats) = cheats.as_mut() {
            cheats.apply(&mut core);
        }

        {
            let guard = renderer_handle.borrow();
            let Some(renderer) = guard.as_ref() else {
                eprintln!("mgba-pure: no renderer installed");
                return ExitCode::FAILURE;
            };
            let (stride, pixels) = renderer.get_pixels();
            if stride == 0 || pixels.len() < stride * SCREEN_HEIGHT {
                eprintln!("mgba-pure: the renderer produced no framebuffer");
                return ExitCode::FAILURE;
            }
            copy_screen(pixels, stride, &mut framebuffer);
        }

        let hash = hash_frame(&framebuffer);
        for byte in hash.to_le_bytes() {
            summary ^= u64::from(byte);
            summary = summary.wrapping_mul(FNV_PRIME);
        }
        if args.hashes {
            println!("frame {frame_number}: {hash:016x}");
        }
        completed += 1;

        let mut keep_running = true;
        if let Some(presentation) = presentation.as_mut() {
            match presentation.present(&framebuffer, SCREEN_WIDTH) {
                Ok(open) => keep_running = open,
                Err(message) => {
                    eprintln!("mgba-pure: {message}");
                    return ExitCode::FAILURE;
                }
            }
        }

        if let Some(mut system) = core.system_mut() {
            let drained = audio_samples.len();
            audio_samples.append(&mut system.audio_buffer);
            if let Some(audio) = audio.as_mut() {
                audio.push(&audio_samples[drained..]);
                audio.tick();
            }
        }
        if !keep_running {
            break;
        }
    }

    let pc = core
        .system()
        .map_or(0, |system| program_counter(&system.cpu));
    let rendered = stats.borrow();
    println!("frames: {completed}");
    println!("pc: 0x{pc:04X}");
    println!("summary: {summary:016x}");
    println!(
        "renderer: {} frames, {} scanlines, {} draw ranges",
        rendered.frames, rendered.scanlines, rendered.draw_ranges
    );
    if let Some(presentation) = &presentation {
        report_window(presentation);
    }
    if let Some(audio) = &audio {
        audio.report();
    }
    if let Some(path) = args.ppm.as_deref() {
        if let Err(message) = write_ppm(path, &framebuffer) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        println!("ppm: {path}");
    }
    if let Some(path) = args.wav.as_deref() {
        let sample_rate = core.audio_sample_rate();
        let sample_count = audio_samples.len();
        if let Err(message) = write_wav(
            path,
            sample_rate,
            sample_count,
            audio_samples
                .iter()
                .map(|sample| (sample.left, sample.right)),
        ) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        println!("wav: {path} ({sample_count} samples, {sample_rate} Hz stereo)");
    }
    if let Some(path) = args.save_state.as_deref() {
        let state = core.save_state();
        if state.is_empty() {
            eprintln!("mgba-pure: cannot save state: the core has no machine");
            return ExitCode::FAILURE;
        }
        if let Err(error) = std::fs::write(path, &state) {
            eprintln!("mgba-pure: cannot write save state {path}: {error}");
            return ExitCode::FAILURE;
        }
        println!("state: saved {path} ({} bytes)", state.len());
    }

    ExitCode::SUCCESS
}
