//! Frontend integration tests for `-p`, `--rewind`, `-d` and the GL selection/fallback.
//!
//! The child process runs with the dummy SDL drivers unless a test needs a real GL context.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn crate_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rom() -> PathBuf {
    let mut path = crate_root();
    path.push("../../cinema/gba/blend/disabled-bg-semitrans-blend/test.gba");
    path
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("mgba-sdl-{}-{name}", std::process::id()))
}

fn decode(path: &Path) -> (usize, usize, Vec<u8>) {
    let file =
        std::fs::File::open(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().expect("png info");
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => panic!("unsupported PNG colour type {other:?}"),
    };
    let mut rgb = Vec::with_capacity((info.width * info.height * 3) as usize);
    for pixel in buffer[..info.buffer_size()].chunks_exact(channels) {
        rgb.extend_from_slice(&pixel[..3]);
    }
    (info.width as usize, info.height as usize, rgb)
}

fn quantise(r: u8, g: u8, b: u8) -> u16 {
    (u16::from(r >> 3) << 11) | (u16::from(g >> 2) << 5) | u16::from(b >> 3)
}

fn differing_pixels(a: &Path, b: &Path) -> usize {
    let (width, height, left) = decode(a);
    let (other_width, other_height, right) = decode(b);
    assert_eq!((width, height), (other_width, other_height));
    left.as_chunks::<3>()
        .0
        .iter()
        .zip(right.as_chunks::<3>().0)
        .filter(|(left, right)| {
            quantise(left[0], left[1], left[2]) != quantise(right[0], right[1], right[2])
        })
        .count()
}

fn run(args: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mgba-sdl"));
    command
        .env("SDL_VIDEODRIVER", "dummy")
        .env("SDL_AUDIODRIVER", "dummy")
        .args(args);
    command.output().expect("run mgba-sdl")
}

#[test]
fn patch_changes_the_rom_crc_and_the_frame() {
    let rom = rom();
    let bytes = std::fs::read(&rom).expect("read ROM");
    let mut unmasked =
        mgba_sdl::Core::load(bytes.clone(), &mgba_sdl::Options::default()).expect("load ROM");
    let before = unmasked.crc32();

    // IPS: overwrite the first instruction (0xEA000000 -> 0xEAFFFFFE, a self-branch) so the
    // run never initialises the display.
    let mut ips = b"PATCH".to_vec();
    ips.extend_from_slice(&[0, 0, 0, 0, 4]);
    ips.extend_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    ips.extend_from_slice(b"EOF");
    let patch_path = temp("boot.ips");
    std::fs::write(&patch_path, &ips).expect("write patch");

    let patched = mgba_sdl::apply_patch(bytes.clone(), &ips).expect("patch rejected");
    let mut core = mgba_sdl::Core::load(patched.clone(), &mgba_sdl::Options::default())
        .expect("load patched ROM");
    let after = core.crc32();
    assert_ne!(before, after, "ROM CRC did not change");
    assert_eq!(after, gba_core::crc32(&patched), "patched CRC mismatch");

    let patched_png = temp("patched.png");
    let plain_png = temp("plain.png");
    let status = run(&[
        "--frames",
        "11",
        "--screenshot",
        patched_png.to_str().unwrap(),
        "-p",
        patch_path.to_str().unwrap(),
        rom.to_str().unwrap(),
    ]);
    assert!(status.status.success(), "patched run failed: {status:?}");
    let status = run(&[
        "--frames",
        "11",
        "--screenshot",
        plain_png.to_str().unwrap(),
        rom.to_str().unwrap(),
    ]);
    assert!(status.status.success(), "plain run failed: {status:?}");
    assert!(
        differing_pixels(&patched_png, &plain_png) > 0,
        "the patch did not reach the emulated ROM"
    );
    let _ = std::fs::remove_file(patch_path);
    let _ = std::fs::remove_file(patched_png);
    let _ = std::fs::remove_file(plain_png);
}

#[test]
fn backquote_rewind_returns_to_the_same_frame() {
    let rom = rom();
    let rewound = temp("rewound.png");
    let expected = temp("frame9.png");
    let status = run(&[
        "--frames",
        "11",
        "--rewind",
        "3",
        "--screenshot",
        rewound.to_str().unwrap(),
        rom.to_str().unwrap(),
    ]);
    assert!(status.status.success(), "rewind run failed: {status:?}");
    let status = run(&[
        "--frames",
        "9",
        "--screenshot",
        expected.to_str().unwrap(),
        rom.to_str().unwrap(),
    ]);
    assert!(status.status.success(), "reference run failed: {status:?}");
    assert_eq!(
        differing_pixels(&rewound, &expected),
        0,
        "rewinding three frames should present frame 9"
    );
    let _ = std::fs::remove_file(rewound);
    let _ = std::fs::remove_file(expected);
}

#[test]
fn debugger_command_path_runs_headlessly() {
    let rom = rom();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mgba-sdl"))
        .env("SDL_VIDEODRIVER", "dummy")
        .env("SDL_AUDIODRIVER", "dummy")
        .arg("-d")
        .arg("--frames")
        .arg("1")
        .arg(rom)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn mgba-sdl");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"status\nnext\nq\n")
        .expect("write debugger commands");
    let output = child.wait_with_output().expect("wait");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("cpsr:"),
        "debugger status missing: {stdout}"
    );
    assert!(
        stdout.contains("r0:"),
        "debugger registers missing: {stdout}"
    );
}

#[test]
fn gl_renderer_matches_software_or_reports_the_environment_limit() {
    let rom = rom();
    let gl_png = temp("gl.png");
    let sw_png = temp("sw.png");
    let status = run(&[
        "--frames",
        "12",
        "--screenshot",
        sw_png.to_str().unwrap(),
        rom.to_str().unwrap(),
    ]);
    assert!(status.status.success(), "software run failed: {status:?}");

    // A real video driver (and therefore a GL context) may not exist in CI.
    let output = Command::new(env!("CARGO_BIN_EXE_mgba-sdl"))
        .env_remove("SDL_VIDEODRIVER")
        .env_remove("SDL_AUDIODRIVER")
        .args([
            "--gl",
            "--frames",
            "12",
            "--screenshot",
            gl_png.to_str().unwrap(),
            rom.to_str().unwrap(),
        ])
        .output()
        .expect("run GL");
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.contains("OpenGL renderer:") {
        // No context: the frontend must have fallen back to software and produced the same
        // pixels, or the platform has no usable video driver at all.
        if !output.status.success() {
            eprintln!("GL skipped: no usable video driver ({stderr})");
            return;
        }
        assert_eq!(
            differing_pixels(&gl_png, &sw_png),
            0,
            "GL fallback must match software"
        );
        eprintln!("GL skipped: {stderr}");
        return;
    }

    let differing = differing_pixels(&gl_png, &sw_png);
    // The ported GL renderer applies display-register changes one scanline later than the
    // software rasterizer on the frame of the change (documented in `gba-gl-renderer`'s
    // differential test). At most the top scanline may differ; everything else must match.
    assert!(
        differing <= 240,
        "GL frame differs from software in {differing} pixels"
    );
    if differing > 0 {
        let (width, _, left) = decode(&gl_png);
        let (_, _, right) = decode(&sw_png);
        let first_difference = left
            .as_chunks::<3>()
            .0
            .iter()
            .zip(right.as_chunks::<3>().0)
            .position(|(left, right)| {
                quantise(left[0], left[1], left[2]) != quantise(right[0], right[1], right[2])
            })
            .expect("reported a difference");
        assert!(
            first_difference < width,
            "GL differs outside the top scanline (first at pixel {first_difference})"
        );
    }
    let _ = std::fs::remove_file(gl_png);
    let _ = std::fs::remove_file(sw_png);
}
