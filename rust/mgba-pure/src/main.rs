//! A pure-Rust Game Boy / Game Boy Color / Game Boy Advance runner.
//!
//! The binary wires the ported mGBA crates together. Game Boy and Game Boy Color ROMs run
//! through [`gb_core::GbCore`] / [`gb_machine`]; Game Boy Advance ROMs run through
//! [`gba_core::GbaCore`] with the [`arm_isa::Cpu`]-backed executor in [`gba`]. It never touches
//! the C core or `mgba-app`.
//!
//! The port's `GbCore` installs a renderer whose pixel FIFO is intentionally not modelled (see
//! `gb_core::renderer`), so the framebuffer is composed here from the machine state the port
//! exposes after each frame (`GbSystem::{vram, oam, io}` plus `Video::palette`).
//! The [`Renderer`] implementation below is still the renderer the video unit calls; it records
//! the draw callbacks so a run can prove the PPU produced scanlines, and `--ppm` writes the
//! finished 160x144 framebuffer.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

mod gba;

use gb_core::{
    AvStream, CoreCallbacks, CoreOptions, File, GbCore, Platform, Rumble, SeekWhence, Sync,
};
use gb_machine::{GbSystem, Renderer};
use gb_video::{
    GB_REG_LCDC, GB_REG_SCX, GB_REG_SCY, GB_REG_WX, GB_REG_WY, VideoRenderer, lcdc_bg_enable,
    lcdc_enable, lcdc_obj_enable, lcdc_obj_size, lcdc_tile_data, lcdc_tile_map, lcdc_window,
    lcdc_window_tile_map,
};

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

/// The renderer the video unit drives.
struct HostRenderer {
    stats: Rc<RefCell<RenderStats>>,
}

impl VideoRenderer for HostRenderer {
    fn draw_range(&mut self, _start_x: i32, _end_x: i32, _y: i32) {
        self.stats.borrow_mut().draw_ranges += 1;
    }

    fn finish_scanline(&mut self, _y: i32) {
        self.stats.borrow_mut().scanlines += 1;
    }

    fn finish_frame(&mut self) {
        self.stats.borrow_mut().frames += 1;
    }
}

impl Renderer for HostRenderer {
    fn get_pixels(&self) -> (usize, &[u32]) {
        (0, &[])
    }
}

/// Convert a 15-bit CGB colour (little-endian, `0bBBBBBGGGGGRRRRR`) to RGB888.
fn rgb5_to_rgb8(color: u16) -> u32 {
    let expand = |value: u16| {
        let value = u32::from(value & 0x1F);
        (value << 3) | (value >> 2)
    };
    let red = expand(color);
    let green = expand(color >> 5);
    let blue = expand(color >> 10);
    0xFF00_0000 | (red << 16) | (green << 8) | blue
}

fn tile_row_offset(tile: u8, row: usize, signed_tiles: bool) -> usize {
    if signed_tiles {
        (0x1000_i32 + i32::from(tile as i8) * 16) as usize + row * 2
    } else {
        usize::from(tile) * 16 + row * 2
    }
}

fn tile_pixel(vram: &[u8; 0x4000], bank: usize, offset: usize, bit: usize) -> u8 {
    let lo = vram[bank + offset];
    let hi = vram[bank + offset + 1];
    let shift = 7 - bit;
    ((lo >> shift) & 1) | (((hi >> shift) & 1) << 1)
}

/// Composes the visible 160x144 frame from the machine state after `run_frame`.
fn render_frame(system: &GbSystem, output: &mut [u32]) {
    let lcdc = system.io[usize::from(GB_REG_LCDC)];
    let palette = &system.video.palette;
    let cgb = system.model.is_cgb();

    if !lcdc_enable(lcdc) {
        output.fill(rgb5_to_rgb8(palette[0]));
        return;
    }

    let scx = i32::from(system.io[usize::from(GB_REG_SCX)]);
    let scy = i32::from(system.io[usize::from(GB_REG_SCY)]);
    let wx = i32::from(system.io[usize::from(GB_REG_WX)]) - 7;
    let wy = i32::from(system.io[usize::from(GB_REG_WY)]);
    let bg_map = if lcdc_tile_map(lcdc) { 0x1C00 } else { 0x1800 };
    let window_map = if lcdc_window_tile_map(lcdc) {
        0x1C00
    } else {
        0x1800
    };
    let signed_tiles = !lcdc_tile_data(lcdc);
    let bg_enabled = cgb || lcdc_bg_enable(lcdc);
    let window_enabled = lcdc_window(lcdc) && bg_enabled && wy < SCREEN_HEIGHT as i32;
    let sprites_enabled = lcdc_obj_enable(lcdc);
    let sprite_height = if lcdc_obj_size(lcdc) { 16 } else { 8 };
    let vram = &system.vram;
    let oam = &system.oam;

    let mut bg_index = [0u8; SCREEN_WIDTH];
    let mut bg_palette = [0u8; SCREEN_WIDTH];
    let mut bg_priority = [false; SCREEN_WIDTH];

    for y in 0..SCREEN_HEIGHT {
        let mut window_start = SCREEN_WIDTH;
        if window_enabled && y as i32 >= wy {
            window_start = usize::try_from(wx).unwrap_or(0);
        }

        for x in 0..SCREEN_WIDTH {
            let (map, coord_x, coord_y) = if bg_enabled && x >= window_start {
                (
                    window_map,
                    x as i32 - wx,
                    y as i32 - wy,
                )
            } else {
                (bg_map, x as i32 + scx, y as i32 + scy)
            };

            let mut index = 0;
            let mut palette_number = 0;
            let mut priority = false;
            if bg_enabled {
                let pixel_x = coord_x.rem_euclid(256) as usize;
                let pixel_y = coord_y.rem_euclid(256) as usize;
                let map_address = map + (pixel_y / 8) * 32 + pixel_x / 8;
                let tile = vram[map_address];
                let attributes = if cgb { vram[0x2000 + map_address] } else { 0 };
                let mut row = pixel_y % 8;
                if attributes & 0x40 != 0 {
                    row = 7 - row;
                }
                let mut bit = pixel_x % 8;
                if attributes & 0x20 != 0 {
                    bit = 7 - bit;
                }
                let bank = if cgb && attributes & 0x08 != 0 {
                    0x2000
                } else {
                    0
                };
                index = tile_pixel(vram, bank, tile_row_offset(tile, row, signed_tiles), bit);
                palette_number = attributes & 0x07;
                priority = cgb && attributes & 0x80 != 0 && lcdc_bg_enable(lcdc);
            }

            bg_index[x] = index;
            bg_palette[x] = palette_number;
            bg_priority[x] = priority;

            let color_index = if cgb {
                usize::from(palette_number) * 4 + usize::from(index)
            } else {
                usize::from(index)
            };
            output[y * SCREEN_WIDTH + x] = rgb5_to_rgb8(palette[color_index]);
        }

        if sprites_enabled {
            draw_sprites(
                output,
                y,
                vram,
                oam,
                palette,
                cgb,
                sprite_height,
                &bg_index,
                &bg_priority,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_sprites(
    output: &mut [u32],
    y: usize,
    vram: &[u8; 0x4000],
    oam: &[u8; 0xA0],
    palette: &[u16],
    cgb: bool,
    sprite_height: usize,
    bg_index: &[u8; SCREEN_WIDTH],
    bg_priority: &[bool; SCREEN_WIDTH],
) {
    let mut selected = [0usize; 10];
    let mut positions = [0i32; 10];
    let mut count = 0;
    for sprite in 0..40 {
        let top = i32::from(oam[sprite * 4]) - 16;
        if (y as i32) < top || (y as i32) >= top + sprite_height as i32 {
            continue;
        }
        if count == selected.len() {
            break;
        }
        selected[count] = sprite;
        positions[count] = i32::from(oam[sprite * 4 + 1]) - 8;
        count += 1;
    }

    // Selection is OAM order; priority is lower X first, then lower OAM index.
    // Drawing worst-to-best lets the best sprite land last.
    for i in 1..count {
        let mut j = i;
        while j > 0
            && (positions[j - 1], selected[j - 1]) < (positions[j], selected[j])
        {
            positions.swap(j - 1, j);
            selected.swap(j - 1, j);
            j -= 1;
        }
    }

    for &sprite in selected[..count].iter().rev() {
        let top = i32::from(oam[sprite * 4]) - 16;
        let left = i32::from(oam[sprite * 4 + 1]) - 8;
        let mut tile = oam[sprite * 4 + 2];
        let attributes = oam[sprite * 4 + 3];
        let mut row = y as i32 - top;
        if attributes & 0x40 != 0 {
            row = sprite_height as i32 - 1 - row;
        }
        let mut tile_row = row as usize;
        if sprite_height == 16 {
            tile = (tile & 0xFE).wrapping_add((row as usize / 8) as u8);
            tile_row %= 8;
        }
        let bank = if cgb && attributes & 0x08 != 0 {
            0x2000
        } else {
            0
        };
        let offset = tile_row_offset(tile, tile_row, false);

        for x in 0..SCREEN_WIDTH {
            let local_x = x as i32 - left;
            if !(0..8).contains(&local_x) {
                continue;
            }
            let bit = if attributes & 0x20 != 0 {
                local_x as usize
            } else {
                7 - local_x as usize
            };
            let color = tile_pixel(vram, bank, offset, bit);
            if color == 0 {
                continue;
            }
            let behind = attributes & 0x80 != 0;
            if bg_index[x] != 0 && (behind || (cgb && bg_priority[x])) {
                continue;
            }
            let color_index = if cgb {
                usize::from(attributes & 0x07) * 4 + 32 + usize::from(color)
            } else if attributes & 0x10 != 0 {
                36 + usize::from(color)
            } else {
                32 + usize::from(color)
            };
            output[y * SCREEN_WIDTH + x] = rgb5_to_rgb8(palette[color_index]);
        }
    }
}

/// Writes the composed 160x144 frame as a binary PPM (`P6`).
///
/// [`rgb5_to_rgb8`] packs colours as `0xAARRGGBB`, so the PPM channels are taken from the low
/// three bytes in red, green, blue order.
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
        data.push(((pixel >> 16) & 0xFF) as u8);
        data.push(((pixel >> 8) & 0xFF) as u8);
        data.push((pixel & 0xFF) as u8);
    }
    std::fs::write(path, &data).map_err(|error| format!("cannot write {path}: {error}"))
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
}

fn parse_args() -> Result<Args, String> {
    let mut rom = None;
    let mut frames = 60u32;
    let mut hashes = false;
    let mut ppm = None;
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
    Ok(Args {
        rom: rom.ok_or_else(|| {
            "usage: mgba-pure <rom> [--frames N] [--hash] [--ppm PATH]".to_owned()
        })?,
        frames,
        hashes,
        ppm,
    })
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

    if gba::is_gba_rom(&rom) {
        return gba::run(
            &args.rom,
            rom,
            args.frames,
            args.hashes,
            args.ppm.as_deref(),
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
    {
        let Some(mut system) = core.system_mut() else {
            eprintln!("mgba-pure: core has no machine after init");
            return ExitCode::FAILURE;
        };
        system.set_renderer(Box::new(HostRenderer {
            stats: Rc::clone(&stats),
        }));
    }
    core.set_sync(Some(Box::new(LocalSync)));
    core.set_rumble(Some(Box::new(NullRumble)));

    if !core.load_rom(Box::new(VecFile::new(rom))) {
        eprintln!("mgba-pure: failed to load ROM {}", args.rom);
        return ExitCode::FAILURE;
    }
    core.reset();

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

    let mut framebuffer = vec![0u32; SCREEN_WIDTH * SCREEN_HEIGHT];
    let mut summary = FNV_OFFSET_BASIS;
    let mut completed = 0u32;
    for frame_number in 0..args.frames {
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

        let Some(system) = core.system() else {
            eprintln!("mgba-pure: core has no machine while running");
            return ExitCode::FAILURE;
        };
        render_frame(&system, &mut framebuffer);
        drop(system);

        let hash = hash_frame(&framebuffer);
        for byte in hash.to_le_bytes() {
            summary ^= u64::from(byte);
            summary = summary.wrapping_mul(FNV_PRIME);
        }
        if args.hashes {
            println!("frame {frame_number}: {hash:016x}");
        }
        completed += 1;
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
    if let Some(path) = args.ppm.as_deref() {
        if let Err(message) = write_ppm(path, &framebuffer) {
            eprintln!("mgba-pure: {message}");
            return ExitCode::FAILURE;
        }
        println!("ppm: {path}");
    }

    ExitCode::SUCCESS
}
