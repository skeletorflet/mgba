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
//! during the run. `--model` forces the Game Boy model (`dmg`, `mgb`, `sgb`, `cgb` or `agb`);
//! `--sgb-border` returns the whole 256x224 buffer an SGB model composes instead of the usual
//! 160x144 crop.
//!
//! `--window` presents each frame in a live window (minifb) sized to the native framebuffer times
//! `--scale`, paced to 60 fps; keyboard input feeds the emulated keys and Esc or closing the
//! window ends the run. Gamepads are opened by default (`--gamepad`; `--no-gamepad` disables
//! them); the first connected pad is mapped through `frontend-input`'s SDL-compatible defaults.
//! `--window-dry-run` exercises the same presentation path without opening a window, for headless
//! smoke tests. `--window` also plays the emulated sound through the default
//! output device (cpal); `--audio` asks for it explicitly and `--audio-dry-run` runs the same
//! pipeline with a simulated consumer, for headless smoke tests. A missing output device is fatal
//! (exit code 1) only for an explicit `--audio`; the `--window` default warns and continues
//! silently, so the run still exits 0.
//!
//! `--rewind` keeps a bounded ring of savestates (`--rewind-max`, default 600 frames) and makes
//! Backspace step the live window back one frame; `--rewind-to N` finishes a headless run at
//! frame N after executing `--frames`, restoring the exact captured state, frame hash and pixels.
//! Both cores capture every frame (see [`rewind`]), which is what makes the restored state
//! byte-identical to a direct run of N frames.
//!
//! `--script PATH` loads and runs a Lua script against the machine before the `--frames` loop.
//! `print`, `console:log` and `console:warn` write to stdout; `console:error` and Lua syntax or
//! runtime errors (with source and line) go to stderr, and a script failure exits 1. Frames the
//! script advances (`emu:runFrame()` or the `emu:frameAdvance(n)` alias) happen first and
//! `--frames` runs in addition, so the run is always `script frames + --frames` and deterministic.

use std::cell::RefCell;
use std::io::Write;
use std::process::ExitCode;
use std::rc::Rc;

mod audio;
mod cheat;
mod cinema;
mod gamepad;
mod gba;
mod present;
mod rewind;
mod script;
mod video_log;

use gb_core::{
    AvStream, CoreCallbacks, CoreOptions, File, GbCore, Platform, Rumble, SeekWhence, Sync,
};
use gb_machine::{Renderer, RendererHandle};
use gb_software_renderer as sw;
use gb_video::{GbModel as VideoModel, SgbMemory, VideoRenderer};
use rewind::{FNV_OFFSET_BASIS, FNV_PRIME, Ring, Snapshot};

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

    fn sync_sgb_memory(&mut self, sgb: &SgbMemory) {
        let memory = self.renderer.memory_mut();
        copy_sgb_block(&mut memory.sgb_char_ram, sgb.char_ram.as_deref());
        copy_sgb_block(&mut memory.sgb_map_ram, sgb.map_ram.as_deref());
        copy_sgb_block(&mut memory.sgb_pal_ram, sgb.pal_ram.as_deref());
        copy_sgb_block(
            &mut memory.sgb_attribute_files,
            sgb.attribute_files.as_deref(),
        );
        // `sgbAttributes` is the decoded attribute map, not a transfer target.
        copy_sgb_block(&mut memory.sgb_attributes, sgb.attributes.as_deref());
    }

    fn drain_sgb_transfer(&mut self, sgb: &mut SgbMemory) -> bool {
        let renderer = &mut self.renderer;
        if renderer.take_sgb_transfer_dirty() {
            let memory = renderer.memory();
            store_sgb_block(&mut sgb.char_ram, &memory.sgb_char_ram);
            store_sgb_block(&mut sgb.map_ram, &memory.sgb_map_ram);
            store_sgb_block(&mut sgb.pal_ram, &memory.sgb_pal_ram);
            store_sgb_block(&mut sgb.attribute_files, &memory.sgb_attribute_files);
            store_sgb_block(&mut sgb.attributes, &memory.sgb_attributes);
        }
        renderer.sgb_transfer_active()
    }
}

/// Mirrors one machine SGB block into the renderer's buffer, zero-filling a `None` block.
fn copy_sgb_block(target: &mut [u8], source: Option<&[u8]>) {
    match source {
        Some(source) => {
            let len = target.len().min(source.len());
            target[..len].copy_from_slice(&source[..len]);
            target[len..].fill(0);
        }
        None => target.fill(0),
    }
}

/// Mirrors one renderer SGB buffer back into the machine's block.
fn store_sgb_block(target: &mut Option<Vec<u8>>, source: &[u8]) {
    match target {
        Some(block) if block.len() == source.len() => block.copy_from_slice(source),
        _ => *target = Some(source.to_vec()),
    }
}

/// Crops `width`x`height` pixels from the top-left of `pixels` (whose rows are `stride` long).
fn copy_frame(pixels: &[u32], stride: usize, output: &mut [u32], width: usize, height: usize) {
    for y in 0..height {
        let row = y * stride;
        let source = &pixels[row..row + width];
        output[y * width..][..width].copy_from_slice(source);
    }
}

/// Writes a `width`x`height` frame as a binary PPM (`P6`).
///
/// The software renderer packs colours as `0x00BBGGRR` (`mColor` in the 32-bit build), so the PPM
/// channels are taken from the low three bytes in red, green, blue order.
fn write_ppm(path: &str, frame: &[u32], width: usize, height: usize) -> Result<(), String> {
    let expected = width * height;
    if frame.len() < expected {
        return Err(format!(
            "framebuffer is {} pixels, expected {width}x{height}",
            frame.len()
        ));
    }
    let mut data = Vec::with_capacity(expected * 3 + 16);
    data.extend_from_slice(format!("P6\n{width} {height}\n255\n").as_bytes());
    for &pixel in &frame[..expected] {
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

/// A Game Boy model forced with `--model`; kept separate from the ROM header so the
/// determinism of auto-detection is unchanged when the flag is absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModelArg {
    Dmg,
    Mgb,
    Sgb,
    Cgb,
    Agb,
}

impl ModelArg {
    /// The spelling tables use to read a model name.
    const fn name(self) -> &'static str {
        match self {
            Self::Dmg => "DMG",
            Self::Mgb => "MGB",
            Self::Sgb => "SGB",
            Self::Cgb => "CGB",
            Self::Agb => "AGB",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "dmg" => Some(Self::Dmg),
            "mgb" => Some(Self::Mgb),
            "sgb" => Some(Self::Sgb),
            "cgb" => Some(Self::Cgb),
            "agb" => Some(Self::Agb),
            _ => None,
        }
    }
}

struct Args {
    rom: String,
    frames: u32,
    hashes: bool,
    /// Frames between rendered frames (`opts.frameskip`); negative is automatic.
    frameskip: i32,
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
    gamepad: bool,
    rewind: bool,
    rewind_max: usize,
    rewind_to: Option<u32>,
    script: Option<String>,
    model: Option<ModelArg>,
    sgb_border: bool,
    cinema: Option<String>,
}

impl Args {
    /// The ring settings for this run; `None` leaves rewind capture disabled.
    #[must_use]
    fn rewind_options(&self) -> Option<rewind::Options> {
        (self.rewind || self.rewind_to.is_some()).then_some(rewind::Options {
            interactive: self.rewind,
            max_frames: self.rewind_max,
            target: self.rewind_to,
        })
    }
}

fn parse_args() -> Result<Args, String> {
    let mut rom = None;
    let mut frames = 60u32;
    let mut hashes = false;
    let mut frameskip = 0i32;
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
    let mut gamepad = true;
    let mut gamepad_given = false;
    let mut rewind = false;
    let mut rewind_max = 600usize;
    let mut rewind_max_given = false;
    let mut rewind_to = None;
    let mut script = None;
    let mut model = None;
    let mut sgb_border = false;
    let mut cinema = None;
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
            "--gamepad" => {
                gamepad = true;
                gamepad_given = true;
            }
            "--no-gamepad" => {
                gamepad = false;
                gamepad_given = true;
            }
            "--rewind" => rewind = true,
            "--rewind-max" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--rewind-max needs a value".to_owned())?;
                rewind_max = value
                    .parse()
                    .map_err(|_| format!("invalid rewind history: {value}"))?;
                if rewind_max == 0 {
                    return Err("rewind history must be at least 1 frame".to_owned());
                }
                rewind_max_given = true;
            }
            "--rewind-to" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--rewind-to needs a frame".to_owned())?;
                rewind_to = Some(
                    value
                        .parse()
                        .map_err(|_| format!("invalid rewind frame: {value}"))?,
                );
            }
            "--script" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--script needs a path".to_owned())?;
                script = Some(value);
            }
            "--model" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--model needs a value".to_owned())?;
                model = Some(ModelArg::parse(&value).ok_or_else(|| {
                    format!("invalid model: {value} (expected dmg, mgb, sgb, cgb or agb)")
                })?);
            }
            "--cinema" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--cinema needs a directory".to_owned())?;
                cinema = Some(value);
            }
            "--sgb-border" => sgb_border = true,
            "--hash" => hashes = true,
            "--frameskip" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--frameskip needs a value".to_owned())?;
                frameskip = value
                    .parse()
                    .map_err(|_| format!("invalid frameskip: {value}"))?;
            }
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
    if gamepad_given && !window {
        return Err("--gamepad and --no-gamepad require --window".to_owned());
    }
    if rewind_max_given && !rewind && rewind_to.is_none() {
        return Err("--rewind-max requires --rewind or --rewind-to".to_owned());
    }
    if rewind_to.is_some() && window {
        return Err("--rewind-to is a headless flag; it cannot be combined with --window".to_owned());
    }
    if let Some(target) = rewind_to
        && target > frames
    {
        return Err(format!(
            "--rewind-to {target} is beyond the {frames}-frame run"
        ));
    }
    if cinema.is_some() && rom.is_some() {
        return Err("--cinema does not take a ROM".to_owned());
    }
    let (rom, cinema) = match cinema {
        Some(directory) => (String::new(), Some(directory)),
        None => (
            rom.ok_or_else(|| {
                "usage: mgba-pure <rom> [--frames N] [--hash] [--ppm PATH] [--wav PATH] \
                 [--save-state PATH] [--load-state PATH] [--cheat CODE]... [--cheat-file PATH] \
                 [--model dmg|mgb|sgb|cgb|agb] [--sgb-border] \
                 [--window [--scale N] [--audio] [--gamepad|--no-gamepad] [--rewind [--rewind-max N]]] \
                 [--window-dry-run [--scale N] [--audio-dry-run] [--rewind [--rewind-max N]]] \
                 [--audio-dry-run] [--rewind-to FRAME] [--script PATH] \
                 [--cinema DIR]"
                    .to_owned()
            })?,
            None,
        ),
    };
    Ok(Args {
        rom,
        frames,
        hashes,
        frameskip,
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
        gamepad,
        rewind,
        rewind_max,
        rewind_to,
        script,
        model,
        sgb_border,
        cinema,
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
        if let Some(name) = presentation.gamepad_name() {
            println!("gamepad: {name}");
        }
        println!("window: {} frames presented", presentation.presented());
    }
}

fn program_counter(cpu: &sm83::CpuState) -> u16 {
    cpu.regs.pc
}

/// Refills the software renderer's VRAM/OAM mirrors from the machine after a state load.
///
/// Loading a state re-initialises the video unit, which clears the renderer's private copy of
/// VRAM and OAM; the state replaces the machine's memory wholesale, so the mirrors are synced
/// from the restored machine afterwards.
fn gb_sync_renderer(
    core: &GbCore,
    renderer_handle: &RendererHandle,
) -> Result<(), String> {
    let Some(system) = core.system() else {
        return Err("core has no machine after loading a state".to_owned());
    };
    let mut guard = renderer_handle.borrow_mut();
    let Some(renderer) = guard.as_mut() else {
        return Err("no renderer installed".to_owned());
    };
    renderer.sync_memory(&system.vram, &system.oam);
    renderer.sync_sgb_memory(&system.video.sgb);
    Ok(())
}

/// Restores a Game Boy savestate and refills the software renderer's VRAM/OAM mirrors.
fn gb_restore_state(
    core: &mut GbCore,
    renderer_handle: &RendererHandle,
    state: &[u8],
) -> Result<(), String> {
    if !core.load_state(state) {
        return Err(format!("invalid save state ({} bytes)", state.len()));
    }
    gb_sync_renderer(core, renderer_handle)
}

/// Copies the renderer's visible `width`x`height` screen into `framebuffer`.
fn gb_capture_frame(
    renderer_handle: &RendererHandle,
    framebuffer: &mut [u32],
    width: usize,
    height: usize,
) -> Result<(), String> {
    let guard = renderer_handle.borrow();
    let Some(renderer) = guard.as_ref() else {
        return Err("no renderer installed".to_owned());
    };
    let (stride, pixels) = renderer.get_pixels();
    if stride < width || pixels.len() < stride * height {
        return Err("the renderer produced no framebuffer".to_owned());
    }
    copy_frame(pixels, stride, framebuffer, width, height);
    Ok(())
}

/// Restores `target` and rebuilds the last frame it drew (`F(target - 1)`) into `framebuffer`.
///
/// The pixels are not part of a savestate, so the frame before the target is replayed from its
/// own captured state with the keys that were held during it. The target state is restored
/// afterwards, which leaves the machine exactly at the requested frame.
fn gb_rewind_to(
    core: &mut GbCore,
    renderer_handle: &RendererHandle,
    ring: &Ring,
    framebuffer: &mut [u32],
    target: u32,
    width: usize,
    height: usize,
) -> Result<(), String> {
    let target_state = ring
        .get(target)
        .ok_or_else(|| format!("frame {target} is no longer in the rewind ring"))?;
    gb_restore_state(core, renderer_handle, &target_state.state)?;
    if target == 0 {
        // A direct `--frames 0` run never draws; its `--ppm` is the zeroed hand-off buffer.
        framebuffer.fill(0);
        return Ok(());
    }
    let Some(previous) = ring.get(target - 1) else {
        return Ok(());
    };
    let keys = ring.get(target).map_or(0, |snapshot| snapshot.keys);
    gb_restore_state(core, renderer_handle, &previous.state)?;
    core.set_keys(u32::from(keys & 0xFF));
    core.run_frame();
    if let Some(mut system) = core.system_mut() {
        system.audio_buffer.clear();
    }
    gb_capture_frame(renderer_handle, framebuffer, width, height)?;
    gb_restore_state(core, renderer_handle, &target_state.state)
}

/// Forwards `--model` to every per-class model key [`GbCore::reset`] consults.
///
/// The core picks one key from the ROM header's valid models, so writing all five makes the
/// choice take effect regardless of which class the cartridge advertises.
fn force_gb_model(core: &mut GbCore, model: ModelArg) {
    let name = model.name();
    for key in [
        "gb.model",
        "sgb.model",
        "cgb.model",
        "cgb.hybridModel",
        "cgb.sgbModel",
    ] {
        core.config_mut().set_value(key, Some(name));
    }
}

/// Turns on SGB border composition in the machine and its renderer.
fn enable_sgb_border(core: &mut GbCore) {
    let Some(mut system) = core.system_mut() else {
        return;
    };
    system.video.sgb_borders = true;
    system.video.renderer_mut().enable_sgb_border(true);
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(directory) = args.cinema.as_deref() {
        return cinema::run(directory);
    }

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
        if args.model.is_some() || args.sgb_border {
            eprintln!("mgba-pure: --model and --sgb-border are Game Boy options");
            return ExitCode::FAILURE;
        }
        return gba::run(
            &args.rom,
            rom,
            gba::RunOptions {
                frames: args.frames,
                hashes: args.hashes,
                frameskip: args.frameskip,
                ppm: args.ppm.as_deref(),
                wav: args.wav.as_deref(),
                state: gba::StatePaths {
                    save: args.save_state.as_deref(),
                    load: args.load_state.as_deref(),
                },
                cheats: &cheat_codes,
                script: args.script.as_deref(),
                present: args.window.then_some(present::PresentOptions {
                    scale: args.scale,
                    dry_run: args.window_dry_run,
                    gamepad: args.gamepad,
                }),
                audio: audio_request,
                rewind: args.rewind_options(),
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
        frameskip: args.frameskip,
        ..CoreOptions::default()
    });
    if let Some(model) = args.model {
        force_gb_model(&mut core, model);
    }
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
        if let Err(message) = gb_sync_renderer(&core, &renderer_handle) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        println!("state: loaded {path} ({} bytes)", state.len());
    }
    if args.sgb_border {
        enable_sgb_border(&mut core);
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
    // The machine composes an SGB border whenever the model is SGB; the frontend keeps its
    // existing 160x144 crop unless `--sgb-border` asks for the whole 256x224 buffer.
    let sgb_border = args.sgb_border && core.current_video_size() == (256, 224);
    let (screen_width, screen_height) = if sgb_border { (256, 224) } else { (160, 144) };
    if args.sgb_border && !sgb_border {
        eprintln!(
            "mgba-pure: --sgb-border has no effect: model {model} does not compose an SGB border"
        );
    }

    println!("ROM: {} ({rom_len} bytes)", args.rom);
    println!("model: {model}");
    if !title.is_empty() {
        println!("title: {title}");
    }
    println!("savestate: {} bytes", gb_serialize::STATE_SIZE);
    if let Some(cheats) = &cheats {
        print!("{}", cheats.report());
    }

    let core = Rc::new(RefCell::new(core));
    let mut script_runtime = None;
    if let Some(path) = args.script.as_deref() {
        let screenshot_handle = renderer_handle.clone();
        let screenshot: script::Screenshot = Rc::new(move |path| {
            let Some(path) = path else {
                return Ok(());
            };
            let mut frame = vec![0u32; screen_width * screen_height];
            gb_capture_frame(&screenshot_handle, &mut frame, screen_width, screen_height)?;
            write_ppm(path, &frame, screen_width, screen_height)
        });
        let hook_core = Rc::clone(&core);
        let hook_handle = renderer_handle.clone();
        let state_loaded: script::StateLoaded = Rc::new(move |_state| {
            if let Err(message) = gb_sync_renderer(&hook_core.borrow(), &hook_handle) {
                eprintln!("mgba-pure: {message}");
            }
        });
        let before = core.borrow().frame_counter();
        match script::Runtime::start(
            Rc::clone(&core),
            path,
            screenshot,
            Some(state_loaded),
            (screen_width as u32, screen_height as u32),
        ) {
            Ok(runtime) => {
                println!(
                    "script: {path} (frames {before} -> {})",
                    core.borrow().frame_counter()
                );
                script_runtime = Some(runtime);
            }
            Err(script::Error::Reported) => return ExitCode::FAILURE,
            Err(script::Error::Message(message)) => {
                eprintln!("mgba-pure: {message}");
                return ExitCode::FAILURE;
            }
        }
    }

    let mut presentation = if args.window {
        match present::Presentation::new(
            "mgba-pure",
            screen_width,
            screen_height,
            present::PresentOptions {
                scale: args.scale,
                dry_run: args.window_dry_run,
                gamepad: args.gamepad,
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
        Some(request) => match audio::Output::start(core.borrow().audio_sample_rate(), request) {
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

    let rewind_options = args.rewind_options();
    let defer_hashes = rewind_options.is_some_and(|options| options.target.is_some());
    let mut ring = rewind_options.map(|options| Ring::new(options.max_frames));
    if let Some(ring) = ring.as_mut() {
        // Position 0 is the machine right after reset (or after `--load-state`), so a rewind to
        // frame 0 can report its pc and savestate exactly like a `--frames 0` run.
        ring.push(Snapshot {
            position: 0,
            state: core.borrow_mut().save_state(),
            hash: 0,
            keys: 0,
            audio_len: 0,
        });
    }
    let mut frame_hashes: Vec<u64> = Vec::new();

    let mut framebuffer = vec![0u32; screen_width * screen_height];
    let mut summary = FNV_OFFSET_BASIS;
    let mut position = 0u32;
    // The machine's audio buffer is the frontend hand-off; drain it every frame so it does not
    // grow without bound (and so a save state stays inside `gb_core::STATE_SIZE`). The collected
    // samples are exactly what the core had queued, preserving `--wav`.
    let mut audio_samples = Vec::new();
    let mut executions = 0u32;
    while executions < args.frames {
        executions += 1;

        // Backspace (or the dry-run script) steps the timeline back one frame. The restored
        // position needs a captured predecessor to replay the pixels that were on screen then.
        let rewind_requested = match (presentation.as_mut(), rewind_options) {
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
            if let Err(message) = gb_rewind_to(
                &mut core.borrow_mut(),
                &renderer_handle,
                ring,
                &mut framebuffer,
                target,
                screen_width,
                screen_height,
            ) {
                eprintln!("mgba-pure: {message}");
                return ExitCode::FAILURE;
            }
            ring.truncate_after(target);
            position = target;
            audio_samples.truncate(audio_len);
            frame_hashes.truncate(target as usize);
            println!("rewind: frame {target} ({hash:016x})");
            let Some(presentation) = presentation.as_mut() else {
                continue;
            };
            if let Err(message) = presentation.present(&framebuffer, screen_width) {
                eprintln!("mgba-pure: {message}");
                return ExitCode::FAILURE;
            }
            continue;
        }

        let keys = if let Some(presentation) = presentation.as_mut() {
            let keys = presentation.keys() & 0xFF;
            core.borrow_mut().set_keys(u32::from(keys));
            keys
        } else {
            0
        };
        let before = core
            .borrow()
            .system()
            .map_or(0, |system| system.frame_counter());
        if let Some(runtime) = script_runtime.as_ref() {
            runtime.run_frame();
        } else {
            core.borrow_mut().run_frame();
        }
        let after = core
            .borrow()
            .system()
            .map_or(before, |system| system.frame_counter());
        if after == before {
            eprintln!("mgba-pure: the machine did not advance a frame at frame {executions}");
            return ExitCode::FAILURE;
        }

        if let Some(cheats) = cheats.as_mut() {
            cheats.apply(&mut core.borrow_mut());
        }

        if let Err(message) = gb_capture_frame(
            &renderer_handle,
            &mut framebuffer,
            screen_width,
            screen_height,
        ) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }

        let hash = hash_frame(&framebuffer);
        if ring.is_some() {
            frame_hashes.push(hash);
        } else {
            for byte in hash.to_le_bytes() {
                summary ^= u64::from(byte);
                summary = summary.wrapping_mul(FNV_PRIME);
            }
        }
        if args.hashes && !defer_hashes {
            println!("frame {position}: {hash:016x}");
        }

        let mut keep_running = true;
        if let Some(presentation) = presentation.as_mut() {
            match presentation.present(&framebuffer, screen_width) {
                Ok(open) => keep_running = open,
                Err(message) => {
                    eprintln!("mgba-pure: {message}");
                    return ExitCode::FAILURE;
                }
            }
        }

        {
            let mut core = core.borrow_mut();
            if let Some(mut system) = core.system_mut() {
                let drained = audio_samples.len();
                audio_samples.append(&mut system.audio_buffer);
                if let Some(audio) = audio.as_mut() {
                    audio.push(&audio_samples[drained..]);
                    audio.tick();
                }
            }
        }
        if let Some(ring) = ring.as_mut() {
            ring.push(Snapshot {
                position: position + 1,
                state: core.borrow_mut().save_state(),
                hash,
                keys,
                audio_len: audio_samples.len(),
            });
        }
        position += 1;
        if !keep_running {
            break;
        }
    }

    if let Some(target) = rewind_options.and_then(|options| options.target) {
        let ring = ring.as_mut().expect("rewind options create a ring");
        if ring.get(target).is_none() {
            eprintln!(
                "mgba-pure: cannot rewind to frame {target}: the ring holds {}",
                ring.span().map_or_else(
                    || "nothing".to_owned(),
                    |(first, last)| format!("frames {first}..={last}")
                )
            );
            return ExitCode::FAILURE;
        }
        let audio_len = ring.get(target).map_or(0, |snapshot| snapshot.audio_len);
        if let Err(message) = gb_rewind_to(
            &mut core.borrow_mut(),
            &renderer_handle,
            ring,
            &mut framebuffer,
            target,
            screen_width,
            screen_height,
        ) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        position = target;
        audio_samples.truncate(audio_len);
        frame_hashes.truncate(target as usize);
        ring.truncate_after(target);
        if args.hashes {
            for (number, hash) in frame_hashes.iter().enumerate() {
                println!("frame {number}: {hash:016x}");
            }
        }
    }
    if ring.is_some() {
        summary = rewind::summary(&frame_hashes);
    }

    let pc = core
        .borrow()
        .system()
        .map_or(0, |system| program_counter(&system.cpu));
    let rendered = stats.borrow();
    println!("frames: {position}");
    println!("pc: 0x{pc:04X}");
    println!("summary: {summary:016x}");
    println!(
        "renderer: {} frames, {} scanlines, {} draw ranges",
        rendered.frames, rendered.scanlines, rendered.draw_ranges
    );
    drop(rendered);
    if let Some(ring) = &ring {
        println!("{}", ring.report());
    }
    if let Some(presentation) = &presentation {
        report_window(presentation);
    }
    if let Some(audio) = &audio {
        audio.report();
    }
    if let Some(path) = args.ppm.as_deref() {
        if let Err(message) = write_ppm(path, &framebuffer, screen_width, screen_height) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        println!("ppm: {path}");
    }
    if let Some(path) = args.wav.as_deref() {
        let sample_rate = core.borrow().audio_sample_rate();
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
        let state = core.borrow_mut().save_state();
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
