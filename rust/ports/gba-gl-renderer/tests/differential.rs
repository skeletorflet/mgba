//! Differential test of the GL renderer against `gba-software-renderer`.
//!
//! Both renderers receive identical synthetic VRAM, palette RAM, OAM and register writes. The
//! first frame is a warm-up: the C GL renderer defers register application to the first scanline,
//! so backgrounds enabled before that frame report `enabledAtY` a few lines into it and are
//! visible from the next frame onwards. After the warm-up every case is compared on a fresh
//! second frame with a small per-channel tolerance (5-bit palette expansion and integer versus
//! floating-point blending differ by at most a couple of LSBs).

mod support;

use gba_gl_renderer::renderer::{GBA_VIDEO_HORIZONTAL_PIXELS, GBA_VIDEO_VERTICAL_PIXELS};
use support::{Memory, TestContext, gl_lock};

const WIDTH: usize = GBA_VIDEO_HORIZONTAL_PIXELS as usize;
const HEIGHT: usize = GBA_VIDEO_VERTICAL_PIXELS as usize;

/// A full synthetic frame: memory plus register writes and optional per-scanline writes.
struct Case {
    name: &'static str,
    memory: Memory,
    registers: Vec<(u32, u16)>,
    scanline_writes: Vec<(i32, u32, u16)>,
    tolerance: i32,
    /// Radius of the software neighbourhood a GL pixel may match. The C GL affine background
    /// shaders evaluate the transform half a scanline behind the software renderer (the cubic
    /// interpolation in `affineInterpolate`), so high-frequency affine maps can sample one
    /// neighbouring texel; modes without affine sampling keep this at zero.
    max_shift: i32,
    /// Scanlines excluded at the top. The C affine shader special-cases the first four lines
    /// (`if (int(incoord.y) - range.x < 4)`), extrapolating from the transform rows that exist
    /// instead of interpolating; the software renderer uses exact per-line coordinates there.
    /// Those lines are not comparable across the two renderers.
    skip_top: usize,
}

impl Case {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            memory: Memory::new(),
            registers: Vec::new(),
            scanline_writes: Vec::new(),
            tolerance: 3,
            max_shift: 0,
            skip_top: 0,
        }
    }
}

fn fill_palette(memory: &mut Memory) {
    // Deterministic spread of 5-bit colours; entry 0 is the backdrop.
    memory.palette[0] = 0x001F;
    for (i, entry) in memory.palette.iter_mut().enumerate().skip(1) {
        let r = (i * 7) & 31;
        let g = (i * 13 + 5) & 31;
        let b = (i * 29 + 11) & 31;
        *entry = (r | (g << 5) | (b << 10)) as u16;
    }
}

/// Fills `count` 16-colour tiles of 32 bytes each.
fn fill_tiles16(memory: &mut Memory, base: usize, count: usize) {
    for tile in 0..count {
        for row in 0..8 {
            for half in 0..2 {
                let mut value = 0u16;
                for pixel in 0..4 {
                    let index = ((tile * 3 + row * 5 + half * 7 + pixel * 11) & 15) as u16;
                    value |= index << (pixel * 4);
                }
                memory.vram16(base + tile * 32 + row * 4 + half * 2, value);
            }
        }
    }
}

/// Fills `count` 256-colour tiles of 64 bytes each.
fn fill_tiles256(memory: &mut Memory, base: usize, count: usize) {
    for tile in 0..count {
        for row in 0..8 {
            for half in 0..4 {
                let mut value = 0u16;
                for pixel in 0..2 {
                    let index = ((tile * 9 + row * 7 + half * 17 + pixel * 31) & 255) as u16;
                    value |= index << (pixel * 8);
                }
                memory.vram16(base + tile * 64 + row * 8 + half * 2, value);
            }
        }
    }
}

/// 32x32 text tilemap at `base`, with a mix of tiles, flips and palettes.
fn fill_text_map(memory: &mut Memory, base: usize, tile_mask: u16, palette_mask: u16) {
    for cell in 0..32 * 32 {
        let x = (cell % 32) as u16;
        let y = (cell / 32) as u16;
        let mut entry = ((x / 3 + y / 2) & tile_mask) & 0x3FF;
        if x.is_multiple_of(5) {
            entry |= 0x400;
        }
        if y.is_multiple_of(7) {
            entry |= 0x800;
        }
        entry |= ((x + y) & palette_mask) << 12;
        memory.vram16(base + cell * 2, entry);
    }
}

/// Smoothly shaded 8bpp tiles: the affine path samples between pixels, so a smooth gradient keeps
/// the software/GL comparison within a couple of LSBs.
fn fill_smooth_tiles8(memory: &mut Memory, base: usize, count: usize) {
    for tile in 0..count {
        for row in 0..8 {
            for col in 0..8 {
                let index = (col * 2 + row * 2 + tile) & 0x7F;
                memory.vram[base + tile * 64 + row * 8 + col] = index as u8;
            }
        }
    }
}

/// Palette where every 8 index steps change each channel by two: smooth across sampled pixels.
fn fill_smooth_palette(memory: &mut Memory) {
    for (i, entry) in memory.palette.iter_mut().enumerate() {
        let level = ((i.min(127) / 4) & 31) as u16;
        *entry = level | (level << 5) | (level << 10);
    }
    memory.palette[0] = 0;
}

fn mode0_case(name: &'static str, multipalette: bool, mosaic: bool) -> Case {
    let mut case = Case::new(name);
    let memory = &mut case.memory;
    fill_palette(memory);
    if multipalette {
        fill_tiles256(memory, 0, 96);
    } else {
        fill_tiles16(memory, 0, 192);
    }
    fill_text_map(memory, 0x4000, 0xFF, if multipalette { 0 } else { 7 });
    let mut bcnt = 0x0800; // screen base 8
    if multipalette {
        bcnt |= 0x80;
    }
    if mosaic {
        bcnt |= 0x40;
        case.registers.push((0x04C, 0x0021)); // BG mosaic 2x3
    }
    case.registers.push((0x000, 0x0100)); // mode 0, BG0 on
    case.registers.push((0x008, bcnt));
    case.registers.push((0x010, 0x0003)); // BG0HOFS
    case.registers.push((0x012, 0x0005)); // BG0VOFS
    case
}

fn mode1_case() -> Case {
    let mut case = Case::new("mode1-text-and-affine");
    case.tolerance = 8;
    case.max_shift = 3;
    case.skip_top = 4;
    let memory = &mut case.memory;
    fill_palette(memory);
    fill_tiles16(memory, 0, 160);
    fill_smooth_tiles8(memory, 0xC000, 16);
    fill_text_map(memory, 0xE000, 0x7F, 7);
    case.registers.push((0x000, 0x0200 | 0x0400 | 0x0100)); // mode 1, BG0+BG2
    case.registers.push((0x008, 0x1C00)); // BG0 screen base 28
    case.registers.push((0x00C, 3 << 2)); // BG2 char base 3, screen 0
    case.registers.push((0x020, 0x0100)); // BG2PA = 1.0
    case.registers.push((0x022, 0x0020)); // BG2PB
    case.registers.push((0x024, 0xFFE0)); // BG2PC
    case.registers.push((0x026, 0x0100)); // BG2PD
    case.registers.push((0x028, 0x0020)); // BG2X_LO
    case.registers.push((0x02A, 0x0000));
    case.registers.push((0x02C, 0x0040)); // BG2Y_LO
    case.registers.push((0x02E, 0x0000));
    // The smooth palette replaces the text palette after the text layer is set up.
    fill_smooth_palette(&mut case.memory);
    case
}

fn mode2_case(name: &'static str, overflow: bool, scroll_per_scanline: bool) -> Case {
    let mut case = Case::new(name);
    case.tolerance = 8;
    case.max_shift = 3;
    case.skip_top = 4;
    let memory = &mut case.memory;
    fill_smooth_palette(memory);
    fill_smooth_tiles8(memory, 0x8000, 16);
    fill_smooth_tiles8(memory, 0xC000, 16);
    let mut bcnt2 = (2 << 2) | (1 << 14); // char base 2, size 1
    let mut bcnt3 = (3 << 2) | (4 << 8) | (1 << 14); // char base 3, screen base 4, size 1
    if overflow {
        bcnt2 |= 0x2000;
    }
    bcnt3 |= 0x2000;
    case.registers.push((0x000, 0x0002 | 0x0400 | 0x0800));
    case.registers.push((0x00C, bcnt2));
    case.registers.push((0x00E, bcnt3));
    case.registers.push((0x020, 0x00C0));
    case.registers.push((0x022, 0x0040));
    case.registers.push((0x024, 0xFFC0));
    case.registers.push((0x026, 0x00C0));
    case.registers.push((0x028, 0x0020));
    case.registers.push((0x02A, 0x0000));
    case.registers.push((0x02C, 0x0020));
    case.registers.push((0x02E, 0x0000));
    case.registers.push((0x030, 0x0100));
    case.registers.push((0x032, 0x0000));
    case.registers.push((0x034, 0x0000));
    case.registers.push((0x036, 0x0100));
    case.registers.push((0x038, 0x0040));
    case.registers.push((0x03A, 0x0000));
    case.registers.push((0x03C, 0x0040));
    case.registers.push((0x03E, 0x0000));
    if scroll_per_scanline {
        for y in 0..HEIGHT as i32 {
            case.scanline_writes.push((y, 0x028, (y as u16) * 4));
        }
    }
    case
}

fn mode3_case() -> Case {
    let mut case = Case::new("mode3-15bit");
    case.tolerance = 8;
    case.max_shift = 3;
    case.skip_top = 4;
    let memory = &mut case.memory;
    fill_palette(memory);
    for i in 0..WIDTH * HEIGHT {
        let x = i % WIDTH;
        let y = i / WIDTH;
        let value = (x as u16 * 31 / WIDTH as u16)
            | ((y as u16 * 31 / HEIGHT as u16) << 5)
            | ((x as u16 * 31 / WIDTH as u16) << 10);
        memory.vram16(i * 2, value);
    }
    case.registers.push((0x000, 0x0003 | 0x0400));
    case.registers.push((0x00C, 0));
    case
}

fn mode4_case() -> Case {
    let mut case = Case::new("mode4-8bpp");
    case.tolerance = 8;
    case.max_shift = 3;
    case.skip_top = 4;
    let memory = &mut case.memory;
    fill_smooth_palette(memory);
    for (i, byte) in memory.vram.iter_mut().take(WIDTH * HEIGHT).enumerate() {
        let x = i % WIDTH;
        *byte = ((x * 3) & 0x7F) as u8;
    }
    case.registers.push((0x000, 0x0004 | 0x0400));
    case.registers.push((0x00C, 0));
    case
}

fn mode5_case() -> Case {
    let mut case = Case::new("mode5-15bit-frame1");
    case.tolerance = 8;
    case.max_shift = 3;
    case.skip_top = 4;
    let memory = &mut case.memory;
    fill_palette(memory);
    for i in 0..160 * 128 {
        let x = i % 160;
        let y = i / 160;
        let value =
            (x as u16 * 31 / 160) | ((y as u16 * 31 / 128) << 5) | ((x as u16 * 31 / 160) << 10);
        memory.vram16(0xA000 + i * 2, value);
    }
    case.registers.push((0x000, 0x0005 | 0x0010 | 0x0400));
    case.registers.push((0x00C, 0));
    case
}

fn sprite_case() -> Case {
    let mut case = mode0_case("sprites", false, false);
    case.max_shift = 1;
    case.tolerance = 10;
    let memory = &mut case.memory;
    // Object tiles live at 0x10000; 16-colour tiles are 32 bytes.
    fill_tiles16(memory, 0x10000, 256);
    // Sprite 1 is 256-colour and samples tile 3 of the char base (byte 0x100C0). A smooth
    // gradient keeps the 256-colour path comparable across the sub-pixel sample difference.
    for row in 0..8 {
        for col in 0..8 {
            memory.vram[0x100C0 + row * 8 + col] = ((col * 4 + row * 4) & 0xFF) as u8;
        }
    }
    for (i, entry) in memory.palette.iter_mut().enumerate().skip(256) {
        let level = (((i - 256) / 8) & 31) as u16;
        *entry = level | (level << 5) | (level << 10);
    }
    // 16x16, palette 2, priority 0.
    memory.oam_obj(0, 0x001E, 0x0014, 0x0001 | (2 << 12));
    // 8x8, 16-colour, hflip+vflip, priority 1.
    let a = 0x0010 | (1 << 10);
    let b = 0x0030 | (1 << 12) | (1 << 13);
    memory.oam_obj(1, a, b, 3 | (1 << 10) | (5 << 12));
    // Transformed 16x16 sprite, double size, matrix 0, priority 2.
    memory.oam_matrix(0, 0x0100, 0x0060, -0x0040, 0x0100);
    let a = 0x0030 | (1 << 8) | (1 << 9) | (2 << 10);
    let b = 0x0060 | (1 << 14);
    memory.oam_obj(2, a, b, 12 | (2 << 10) | (6 << 12));
    case.registers.push((0x000, 0x0100 | 0x1000));
    case.registers.push((0x04C, 0));
    case
}

fn sprite256_case() -> Case {
    let mut case = Case::new("sprite-256col");
    case.tolerance = 4;
    case.max_shift = 1;
    let memory = &mut case.memory;
    fill_palette(memory);
    // Tile attribute 8 in 256-colour mode resolves to byte 0x10100.
    for row in 0..8 {
        for col in 0..8 {
            memory.vram[0x10100 + row * 8 + col] = ((col * 4 + row * 4) & 0xFF) as u8;
        }
    }
    for (i, entry) in memory.palette.iter_mut().enumerate().skip(256) {
        let level = (((i - 256) / 8) & 31) as u16;
        *entry = level | (level << 5) | (level << 10);
    }
    let a = 0x0014 | (1 << 13); // y=20, 256-colour
    let b = 0x003C; // x=60
    memory.oam_obj(0, a, b, 8 | (4 << 12));
    case.registers.push((0x000, 0x1000)); // mode 0, objects only
    case
}

fn blend_case(name: &'static str, effect: u16, bldy: u16) -> Case {
    let mut case = mode0_case(name, false, false);
    let memory = &mut case.memory;
    // Add BG1 so alpha blending has two backgrounds to mix.
    fill_tiles16(memory, 0x8000, 160);
    fill_text_map(memory, 0xE000, 0x3F, 7);
    case.registers.retain(|(address, _)| *address != 0x000);
    case.registers.push((0x000, 0x0100 | 0x0200));
    case.registers.push((0x00A, 0x1C08));
    // BG0/BG1 + object as target 1; BG1 and backdrop as target 2.
    let bldcnt = 0x0001 | 0x0002 | (effect << 6) | (1 << 9);
    case.registers.push((0x050, bldcnt));
    case.registers.push((0x052, 0x0810));
    case.registers.push((0x054, bldy));
    case
}

fn window_case(name: &'static str, effect: u16) -> Case {
    let mut case = blend_case(name, effect, 8);
    case.registers.push((0x040, (40 << 8) | 180)); // WIN0H
    case.registers.push((0x044, (20 << 8) | 140)); // WIN0V
    case.registers.push((0x042, (100 << 8) | 220)); // WIN1H
    case.registers.push((0x046, (80 << 8) | 150)); // WIN1V
    case.registers.push((0x048, 0x1F3F)); // WININ: WIN0/WIN1 enable all + blend
    case.registers.push((0x04A, 0x33)); // WINOUT: BG0/BG1/OBJ + blend outside
    case
}

fn render_pair(case: &Case, context: &TestContext) -> (Vec<u8>, Vec<u32>) {
    let mut software = gba_software_renderer::Renderer::new();
    software.init(&case.memory);
    let mut renderer = gba_gl_renderer::Renderer::new(&context.gl, &case.memory)
        .expect("GL renderer (shader compile/link)");

    let mut gl_pixels = Vec::new();
    let mut sw_pixels = Vec::new();
    for frame in 0..2 {
        for &(address, value) in &case.registers {
            software.write_video_register(address, value);
            renderer.write_video_register(address, value);
        }
        for (i, &value) in case.memory.palette.iter().enumerate() {
            software.write_palette((i * 2) as u32, value);
            renderer.write_palette((i * 2) as u32, value);
        }
        if frame == 0 {
            software.write_vram(0);
            software.write_oam(0);
            for block in 0..24 {
                renderer.write_vram(block * 0x1000);
            }
            renderer.write_oam(0);
        }
        let mut writes = case.scanline_writes.iter().peekable();
        for y in 0..HEIGHT as i32 {
            while let Some(&&(line, address, value)) = writes.peek() {
                if line != y {
                    break;
                }
                software.write_video_register(address, value);
                renderer.write_video_register(address, value);
                writes.next();
            }
            software.draw_scanline(&case.memory, y);
            renderer.draw_scanline(&case.memory, y);
        }
        software.finish_frame();
        renderer.finish_frame();
        let gl = renderer.get_pixels().expect("GL readback").to_vec();
        let (stride, sw) = software.get_pixels();
        if frame == 1 {
            gl_pixels = gl;
            sw_pixels = sw.to_vec();
            assert_eq!(stride, WIDTH);
        }
    }
    (gl_pixels, sw_pixels)
}

fn compare(case: &Case, gl: &[u8], sw: &[u32]) {
    let mut failures = 0usize;
    let mut max_delta = 0i32;
    let mut worst = (0usize, 0usize, 0i32, 0u32, [0u8; 3]);
    let mut exact = 0usize;
    let mut compared = 0usize;
    for y in case.skip_top..HEIGHT {
        for x in 0..WIDTH {
            compared += 1;
            let offset = (y * WIDTH + x) * 4;
            let mut best = i32::MAX;
            let mut best_pixel = 0u32;
            for dy in -case.max_shift..=case.max_shift {
                for dx in -case.max_shift..=case.max_shift {
                    let sx = x as i32 + dx;
                    let sy = y as i32 + dy;
                    if sx < 0 || sy < 0 || sx >= WIDTH as i32 || sy >= HEIGHT as i32 {
                        continue;
                    }
                    let pixel = sw[sy as usize * WIDTH + sx as usize];
                    let mut delta = 0i32;
                    for channel in 0..3 {
                        let expected = ((pixel >> (8 * channel)) & 0xFF) as i32;
                        delta = delta.max((i32::from(gl[offset + channel]) - expected).abs());
                    }
                    if delta < best {
                        best = delta;
                        best_pixel = pixel;
                    }
                }
            }
            if best == 0 {
                exact += 1;
            }
            if best > case.tolerance {
                failures += 1;
            }
            if best > max_delta {
                max_delta = best;
                worst = (
                    x,
                    y,
                    best,
                    best_pixel,
                    [gl[offset], gl[offset + 1], gl[offset + 2]],
                );
            }
        }
    }
    assert!(
        failures == 0,
        "{}: {} pixels with no match within tolerance {} (shift {}), max delta {} at ({}, {}): software {:#08X} vs GL {:?}, exact {}/{}",
        case.name,
        failures,
        case.tolerance,
        case.max_shift,
        max_delta,
        worst.0,
        worst.1,
        worst.3,
        worst.4,
        exact,
        compared
    );
    println!(
        "{}: {}/{} exact, max delta {}",
        case.name, exact, compared, max_delta
    );
}

#[test]
fn differential_frames() {
    let _guard = gl_lock();
    let context = TestContext::new().expect("hidden GL context");
    println!("GL_VERSION = {}", context.version());
    let cases = [
        mode3_case(),
        mode4_case(),
        mode5_case(),
        mode0_case("mode0-16col", false, false),
        mode0_case("mode0-256col", true, false),
        mode0_case("mode0-mosaic", false, true),
        mode1_case(),
        mode2_case("mode2-overflow", true, false),
        mode2_case("mode2-no-overflow", false, false),
        mode2_case("mode2-scanline-scroll", true, true),
        sprite_case(),
        sprite256_case(),
        blend_case("blend-alpha", 1, 0),
        blend_case("blend-brighten", 2, 8),
        blend_case("blend-darken", 3, 8),
        window_case("windows-alpha", 1),
        window_case("windows-brighten", 2),
        window_case("windows-darken", 3),
    ];
    for case in &cases {
        let (gl, sw) = render_pair(case, &context);
        compare(case, &gl, &sw);
        println!("{}: ok", case.name);
    }
}
