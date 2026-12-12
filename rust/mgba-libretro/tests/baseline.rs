//! Pixel differential: frames from [`Core`] must match the cinema baselines recorded from the
//! C core (the same PNGs `mgba-pure --cinema` compares against).
//!
//! The library converts its `0x00BBGGRR` renderer output to RGB565; the baselines are quantised
//! the same way, so the comparison is exact.

use std::path::{Path, PathBuf};

use mgba_libretro::{Core, Options, PixelFormat};

fn cinema_root() -> PathBuf {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    root.pop();
    root.pop();
    root.push("cinema");
    root
}

fn read_png(path: &Path) -> (usize, usize, Vec<u8>) {
    let file =
        std::fs::File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("png info");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => panic!("unsupported baseline colour type {other:?}"),
    };
    let width = info.width as usize;
    let height = info.height as usize;
    let data = &buffer[..info.buffer_size()];
    let mut rgb = Vec::with_capacity(width * height * 3);
    for pixel in data.chunks_exact(channels) {
        rgb.extend_from_slice(&pixel[..3]);
    }
    (width, height, rgb)
}

fn check(directory: &str, frames: usize) {
    let root = cinema_root().join(directory);
    let rom = std::fs::read(root.join("test.gb"))
        .or_else(|_| std::fs::read(root.join("test.gba")))
        .expect("cinema ROM");
    let mut loaded =
        Core::load(rom, &Options::default(), PixelFormat::Rgb565, None).expect("load cinema ROM");
    for _ in 0..frames {
        loaded.run_frame();
    }
    let (width, height, expected) = read_png(&root.join("baseline_0000.png"));
    let frame = loaded.frame();
    assert_eq!((frame.width(), frame.height()), (width, height));
    let mut differing = 0usize;
    for (index, pixel) in expected.as_chunks::<3>().0.iter().enumerate() {
        let quantised = ((u16::from(pixel[0]) >> 3) << 11)
            | ((u16::from(pixel[1]) >> 2) << 5)
            | (u16::from(pixel[2]) >> 3);
        let bytes = &frame.data()[index * 2..index * 2 + 2];
        let actual = u16::from_ne_bytes([bytes[0], bytes[1]]);
        if actual != quantised {
            differing += 1;
        }
    }
    assert_eq!(differing, 0, "{directory}: {differing} differing pixels");
}

#[test]
fn gba_frame_matches_cinema_baseline() {
    // config.ini: skip=10, frames=1 -> baseline_0000 is the 11th frame.
    check("gba/blend/disabled-bg-semitrans-blend", 11);
}

#[test]
fn gb_frame_matches_cinema_baseline() {
    // acid/config.ini: skip=15, frames=1 -> baseline_0000 is the 16th frame.
    check("gb/acid/dmg-acid2", 16);
}
