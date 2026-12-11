//! Validation against the real `dmg-acid2` baseline.
//!
//! The baseline (`cinema/gb/acid/dmg-acid2/baseline_0000.png`) is a 160x144 capture produced by
//! running `test.gb` on the machine with mGBA's default DMG palette. The crate does not include a
//! CPU, so the ROM's final VRAM/OAM/register state cannot be recovered here: reproducing the
//! baseline *from the ROM* requires executing `test.gb` (the machine) and replaying that state.
//!
//! A *synthetic* replay is possible: the baseline's 160x144 image has only 58 distinct 8x8 tiles,
//! which fits the DMG background tile budget. This test decodes the PNG, maps every pixel back to
//! one of the four default DMG shades, builds a CGB-free background-only VRAM/tilemap that encodes
//! the decoded image, and checks that the renderer reproduces the baseline byte for byte. That
//! pins the renderer's palette conversion, tile-data bit order, scanline composition and frame
//! geometry against real output, while the acid2 ROM's own state remains a machine concern.

use std::collections::HashMap;
use std::fs::File;
use std::path::PathBuf;

use gb_software_renderer::{
    GB_REG_BGP, GB_REG_LCDC, GB_REG_SCX, GB_REG_SCY, GbModel, OwnedMemory, Renderer, from_555,
};

const WIDTH: usize = 160;
const HEIGHT: usize = 144;
const STRIDE: usize = 256;

fn baseline_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("cinema/gb/acid/dmg-acid2/baseline_0000.png")
}

fn decode_png(path: &PathBuf) -> (Vec<u32>, u32, u32) {
    let decoder = png::Decoder::new(File::open(path).expect("baseline PNG"));
    let mut reader = decoder.read_info().expect("PNG header");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("PNG frame");
    assert_eq!(info.bit_depth, png::BitDepth::Eight, "baseline is 8-bit");
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => panic!("unexpected PNG color type {other:?}"),
    };
    let mut pixels = Vec::with_capacity((info.width * info.height) as usize);
    for chunk in buffer[..info.buffer_size()].chunks_exact(channels) {
        let (r, g, b) = if channels >= 3 {
            (chunk[0], chunk[1], chunk[2])
        } else {
            (chunk[0], chunk[0], chunk[0])
        };
        pixels.push(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16));
    }
    (pixels, info.width, info.height)
}

/// The four shades of mGBA's default DMG palette (`GBVideoReset`: 0x7FFF, 0x56B5, 0x294A, 0).
const DMG_PALETTE: [u16; 4] = [0x7FFF, 0x56B5, 0x294A, 0x0000];

#[test]
fn dmg_acid2_baseline_replays_through_the_background_path() {
    let (pixels, width, height) = decode_png(&baseline_path());
    assert_eq!((width as usize, height as usize), (WIDTH, HEIGHT));
    assert_eq!(pixels.len(), WIDTH * HEIGHT);

    let palette: [u32; 4] = DMG_PALETTE.map(from_555);

    // Map every baseline pixel to its shade index; anything else means the capture used a
    // different palette and the replay below would not be meaningful.
    let mut shades = [0u8; WIDTH * HEIGHT];
    let mut histogram = [0usize; 4];
    for (index, &pixel) in pixels.iter().enumerate() {
        let shade = palette
            .iter()
            .position(|&entry| entry == pixel)
            .unwrap_or_else(|| panic!("pixel {index} is {pixel:#08x}, not a default DMG shade"));
        shades[index] = shade as u8;
        histogram[shade] += 1;
    }
    assert_eq!(histogram.iter().sum::<usize>(), WIDTH * HEIGHT);
    assert_eq!(histogram.iter().filter(|&&count| count != 0).count(), 4);
    eprintln!("dmg-acid2 baseline shades (0..3, light..dark): {histogram:?}");

    // Encode the decoded image as a background tilemap. The baseline has 58 distinct 8x8 tiles,
    // well under the DMG's 256 background tiles, so the replay needs no window or sprites.
    let mut vram = vec![0u8; 0x4000];
    let mut tiles: Vec<[u8; 64]> = Vec::new();
    let mut ids: HashMap<[u8; 64], u8> = HashMap::new();
    for ty in 0..HEIGHT / 8 {
        for tx in 0..WIDTH / 8 {
            let mut pattern = [0u8; 64];
            for row in 0..8 {
                for column in 0..8 {
                    pattern[row * 8 + column] = shades[(ty * 8 + row) * WIDTH + tx * 8 + column];
                }
            }
            let id = *ids.entry(pattern).or_insert_with(|| {
                let id = tiles.len() as u8;
                tiles.push(pattern);
                id
            });
            // 32x32 map, row-major.
            vram[0x1800 + ty * 32 + tx] = id;
        }
    }
    assert_eq!(ids.len(), tiles.len());
    assert!(tiles.len() <= 256, "background tile budget exceeded");

    for (id, pattern) in tiles.iter().enumerate() {
        for row in 0..8 {
            let mut lower = 0u8;
            let mut upper = 0u8;
            for column in 0..8 {
                let value = pattern[row * 8 + column];
                let bit = 7 - column;
                lower |= (value & 1) << bit;
                upper |= (value >> 1) << bit;
            }
            vram[id * 16 + row * 2] = lower;
            vram[id * 16 + row * 2 + 1] = upper;
        }
    }

    let mut renderer = Renderer::new(GbModel::DMG, false, OwnedMemory::new());
    renderer.memory_mut().vram.copy_from_slice(&vram);
    for (index, &value) in DMG_PALETTE.iter().enumerate() {
        renderer.write_palette(index as i32, value);
    }
    renderer.write_video_register(GB_REG_LCDC, 0x91); // enable, BG, unsigned tile data
    renderer.write_video_register(GB_REG_BGP, 0xE4); // identity palette mapping
    renderer.write_video_register(GB_REG_SCX, 0);
    renderer.write_video_register(GB_REG_SCY, 0);

    for y in 0..HEIGHT {
        renderer.draw_scanline(y as i32);
    }
    renderer.finish_frame();

    let (frame, stride) = renderer.get_pixels();
    assert_eq!(stride, STRIDE);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let actual = frame[y * stride + x];
            let expected = pixels[y * WIDTH + x];
            assert_eq!(
                actual, expected,
                "baseline mismatch at ({x}, {y}): got {actual:#08x}, want {expected:#08x}"
            );
        }
    }
    eprintln!(
        "dmg-acid2 baseline reproduced by a synthetic VRAM replay ({} unique tiles, {} pixels)",
        tiles.len(),
        WIDTH * HEIGHT
    );
}

#[test]
fn cgb_acid2_baseline_decodes_but_needs_the_machine() {
    // The CGB baseline embeds palettes chosen by test.gbc at runtime; the crate has no CPU, so
    // this only reports what a machine replay would have to reproduce.
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("cinema/gb/acid/cgb-acid2/baseline_0000.png");
    let (pixels, width, height) = decode_png(&path);
    assert_eq!((width as usize, height as usize), (WIDTH, HEIGHT));
    let mut colors = pixels.clone();
    colors.sort_unstable();
    colors.dedup();
    eprintln!(
        "cgb-acid2 baseline: {}x{}, {} distinct colors; reproduces only with the machine's VRAM/OAM/palette state",
        width,
        height,
        colors.len()
    );
    assert!(colors.len() > 4);
}
