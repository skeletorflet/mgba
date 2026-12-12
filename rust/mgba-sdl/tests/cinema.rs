//! Cinema differential: the SDL frontend runs the recorded ROMs headlessly and its PNG must
//! match the C-recorded baseline at the frame the C recorder captured.
//!
//! `config.ini` in each cinema directory pins `skip`/`frames`: the recorded image is frame
//! `skip + 1` (1-based) of the run, so `--frames skip+1` is the matching count. The comparison
//! quantises both sides to RGB565, the same allowance the libretro differential test uses.

use std::path::{Path, PathBuf};
use std::process::Command;

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn cinema_root() -> PathBuf {
    let mut root = crate_root();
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
        other => panic!("unsupported PNG colour type {other:?}"),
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

fn quantise(r: u8, g: u8, b: u8) -> u16 {
    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
}

fn check(directory: &str, rom: &str, frames: u64) {
    let root = cinema_root().join(directory);
    let image = std::env::temp_dir().join(format!(
        "mgba-sdl-{}-{}.png",
        std::process::id(),
        directory.replace('/', "-")
    ));
    let _ = std::fs::remove_file(&image);
    let status = Command::new(env!("CARGO_BIN_EXE_mgba-sdl"))
        .env("SDL_VIDEODRIVER", "dummy")
        .env("SDL_AUDIODRIVER", "dummy")
        .arg("--frames")
        .arg(frames.to_string())
        .arg("--screenshot")
        .arg(&image)
        .arg(root.join(rom))
        .status()
        .expect("run mgba-sdl");
    assert!(status.success(), "{directory}: frontend exited {status}");

    let (width, height, expected) = read_png(&root.join("baseline_0000.png"));
    let (actual_width, actual_height, actual) = read_png(&image);
    let _ = std::fs::remove_file(&image);
    assert_eq!(
        (actual_width, actual_height),
        (width, height),
        "{directory}"
    );

    let mut differing = 0usize;
    for (index, pixel) in expected.as_chunks::<3>().0.iter().enumerate() {
        let expected_quantised = quantise(pixel[0], pixel[1], pixel[2]);
        let actual_quantised = quantise(
            actual[index * 3],
            actual[index * 3 + 1],
            actual[index * 3 + 2],
        );
        if expected_quantised != actual_quantised {
            differing += 1;
        }
    }
    assert_eq!(differing, 0, "{directory}: {differing} differing pixels");
}

#[test]
fn gba_frame_matches_cinema_baseline() {
    // config.ini: skip=10, frames=1 -> baseline_0000 is the 11th frame.
    check("gba/blend/disabled-bg-semitrans-blend", "test.gba", 11);
}

#[test]
fn gb_frame_matches_cinema_baseline() {
    // acid/config.ini: skip=15, frames=1 -> baseline_0000 is the 16th frame.
    check("gb/acid/dmg-acid2", "test.gb", 16);
}

#[test]
fn sdl2_dll_sits_next_to_the_binary() {
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_mgba-sdl"));
    let directory = binary.parent().expect("binary directory");
    assert!(
        directory.join("SDL2.dll").is_file(),
        "SDL2.dll must be copied next to {}",
        binary.display()
    );
}
