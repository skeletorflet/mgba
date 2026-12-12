//! `mgba-ui`: an eframe/egui frontend for the ported mGBA cores.
//!
//! A ROM path is optional; without one the window opens empty and File > Open ROM… loads a
//! cartridge. `--smoke N` runs N frames headlessly (no window, no event loop), exercises a
//! savestate round trip and the cheat list, prints the frame count and exits 0 for CI.

mod app;
mod cheats;
mod emulator;
mod gb;
mod gba;
mod input;
mod lua;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;

use cheats::Cheats;
use emulator::{Emulator, PlatformKind};
use lua::{Error as ScriptError, Runtime, Screenshot};

const USAGE: &str = "usage: mgba-ui [ROM] [--smoke N] [--scale N] [--cheat CODE]... \
[--script PATH] [--ppm PATH] [--model dmg|mgb|sgb|cgb|agb] [--sgb-border]";

/// Parsed command line.
struct Args {
    rom: Option<PathBuf>,
    smoke: Option<u32>,
    scale: Option<usize>,
    cheats: Vec<String>,
    script: Option<PathBuf>,
    ppm: Option<PathBuf>,
    model: Option<String>,
    sgb_border: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut rom = None;
    let mut smoke = None;
    let mut scale = None;
    let mut cheats = Vec::new();
    let mut script = None;
    let mut ppm = None;
    let mut model = None;
    let mut sgb_border = false;
    let mut arguments = std::env::args().skip(1).peekable();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--smoke" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--smoke needs a frame count".to_owned())?;
                let frames = value
                    .parse()
                    .map_err(|_| format!("invalid smoke frame count: {value}"))?;
                smoke = Some(frames);
            }
            "--scale" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--scale needs a value".to_owned())?;
                let value: usize = value
                    .parse()
                    .map_err(|_| format!("invalid window scale: {value}"))?;
                if value == 0 {
                    return Err("window scale must be at least 1".to_owned());
                }
                scale = Some(value);
            }
            "--model" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--model needs a value".to_owned())?;
                let name = value.to_ascii_uppercase();
                if !matches!(name.as_str(), "DMG" | "MGB" | "SGB" | "CGB" | "AGB") {
                    return Err(format!(
                        "invalid model: {value} (expected dmg, mgb, sgb, cgb or agb)"
                    ));
                }
                model = Some(name);
            }
            "--sgb-border" => sgb_border = true,
            "--ppm" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--ppm needs a path".to_owned())?;
                ppm = Some(PathBuf::from(value));
            }
            "--cheat" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--cheat needs a code".to_owned())?;
                cheats.push(value);
            }
            "--script" => {
                let value = arguments
                    .next()
                    .ok_or_else(|| "--script needs a path".to_owned())?;
                script = Some(PathBuf::from(value));
            }
            "--help" | "-h" => return Err(String::new()),
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            other => {
                if rom.replace(PathBuf::from(other)).is_some() {
                    return Err("only one ROM may be given".to_owned());
                }
            }
        }
    }
    if smoke.is_some() && rom.is_none() {
        return Err("--smoke needs a ROM path".to_owned());
    }
    Ok(Args {
        rom,
        smoke,
        scale,
        cheats,
        script,
        ppm,
        model,
        sgb_border,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) if message.is_empty() => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("mgba-ui: {message}\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    if let Some(frames) = args.smoke {
        let Some(rom) = args.rom.as_deref() else {
            eprintln!("mgba-ui: --smoke needs a ROM path");
            return ExitCode::FAILURE;
        };
        return match smoke(
            rom,
            frames,
            &args.cheats,
            args.script.as_deref(),
            args.ppm.as_deref(),
            args.model.as_deref(),
            args.sgb_border,
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("mgba-ui: {message}");
                ExitCode::FAILURE
            }
        };
    }

    run_window(args)
}

fn run_window(args: Args) -> ExitCode {
    let mut startup_error = None;
    let initial = match args.rom.as_deref() {
        Some(path) => match Emulator::open_with_model(path, args.model.as_deref()) {
            Ok(emulator) => Some(emulator),
            Err(message) => {
                startup_error = Some(message);
                None
            }
        },
        None => None,
    };
    let (width, height, scale) = match initial.as_ref() {
        Some(emulator) => {
            let (width, height) = emulator.screen_size();
            let scale = args.scale.unwrap_or(match emulator.kind() {
                PlatformKind::Gb => 4,
                PlatformKind::Gba => 3,
            });
            (width, height, scale)
        }
        None => (320, 288, args.scale.unwrap_or(2)),
    };
    let window_size = egui_window_size(width, height, scale);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("mgba-ui")
            .with_inner_size(window_size)
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };
    let rom_path = args.rom;
    let cheats = args.cheats;
    let script = args.script;
    let sgb_border = args.sgb_border;
    match eframe::run_native(
        "mgba-ui",
        options,
        Box::new(move |_context| {
            Ok(Box::new(app::App::new(
                initial,
                rom_path,
                cheats,
                script,
                startup_error,
                sgb_border,
            )))
        }),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mgba-ui: cannot open the window: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Adds room for the menu and status bars above and below the framebuffer.
fn egui_window_size(width: usize, height: usize, scale: usize) -> [f32; 2] {
    [(width * scale) as f32, (height * scale + 96) as f32]
}

/// Runs N frames without a window, then exercises the savestate and cheat paths.
fn smoke(
    rom: &Path,
    frames: u32,
    cheat_codes: &[String],
    script: Option<&Path>,
    ppm: Option<&Path>,
    forced_model: Option<&str>,
    sgb_border: bool,
) -> Result<(), String> {
    let mut emulator = Emulator::open_with_model(rom, forced_model)?;
    if sgb_border {
        if !emulator.supports_sgb_border() {
            return Err("--sgb-border requires an SGB model (use --model sgb)".to_owned());
        }
        emulator.set_sgb_border(true);
    }
    let kind = emulator.kind();
    let title = emulator.title();
    let model = emulator.model_label();
    let (width, height) = emulator.screen_size();
    let rom_size = std::fs::metadata(rom).map(|meta| meta.len()).unwrap_or(0);

    println!("ROM: {} ({rom_size} bytes)", rom.display());
    println!("platform: {} ({model})", kind.label());
    if !title.is_empty() {
        println!("title: {title}");
    }
    println!("screen: {width}x{height}");

    let mut cheats = Cheats::new(kind);
    for code in cheat_codes {
        cheats.add(&mut emulator, code)?;
    }
    if !cheats.is_empty() {
        println!("cheats: {} configured", cheats.entries().len());
    }

    let core = Rc::new(RefCell::new(emulator));
    let mut script_runtime = None;
    let script_errors = Rc::new(RefCell::new(Vec::new()));
    if let Some(path) = script {
        let path_text = path
            .to_str()
            .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))?;
        let screenshot_core = Rc::clone(&core);
        let screenshot: Screenshot = Rc::new(move |path| {
            let Some(path) = path else {
                return Ok(());
            };
            let (width, height) = screenshot_core.borrow().screen_size();
            let mut frame = vec![0u32; width * height];
            if !screenshot_core
                .borrow()
                .copy_screen(&mut frame, width, height)
            {
                return Err("the renderer produced no framebuffer".to_owned());
            }
            emulator::write_ppm(Path::new(path), &frame, width, height)
        });
        let before = core.borrow().frame_counter();
        match Runtime::start(
            Rc::clone(&core),
            path_text,
            screenshot,
            (width as u32, height as u32),
            Rc::clone(&script_errors),
        ) {
            Ok(runtime) => {
                let after = core.borrow().frame_counter();
                println!(
                    "script: {path_text} (advanced {} frame(s))",
                    after.wrapping_sub(before)
                );
                script_runtime = Some(runtime);
            }
            Err(ScriptError::Reported) => {
                let message = script_errors
                    .borrow()
                    .last()
                    .cloned()
                    .unwrap_or_else(|| format!("the Lua script {path_text} failed"));
                return Err(message);
            }
            Err(ScriptError::Message(message)) => return Err(message),
        }
    }

    for index in 0..frames {
        let before = core.borrow().frame_counter();
        if let Some(runtime) = script_runtime.as_ref() {
            runtime.run_frame();
        } else {
            core.borrow_mut().run_frame();
        }
        let after = core.borrow().frame_counter();
        if after == before {
            return Err(format!(
                "the machine did not advance a frame at frame {index}"
            ));
        }
        cheats.apply(&mut core.borrow_mut());
    }

    println!("frames: {frames}");

    // Savestate round trip: the bytes must restore exactly what was serialised.
    {
        let mut emulator = core.borrow_mut();
        let state = emulator.save_state();
        if state.is_empty() {
            return Err("the core produced an empty save state".to_owned());
        }
        if !emulator.load_state(&state) {
            return Err(format!(
                "the core rejected its own {} byte save state",
                state.len()
            ));
        }
        println!("state: save/load ok ({} bytes)", state.len());
    }

    // Cheat list round trip with a platform-valid throwaway line. The machine is restored from
    // a fresh state afterwards so the write cannot outlive the check.
    {
        let restore = core.borrow_mut().save_state();
        let code = match kind {
            PlatformKind::Gb => "01234567",
            PlatformKind::Gba => "02000000:01",
        };
        let index = cheats.entries().len();
        cheats.add(&mut core.borrow_mut(), code)?;
        cheats.set_enabled(index, false);
        cheats.set_enabled(index, true);
        cheats.apply(&mut core.borrow_mut());
        cheats.remove(&mut core.borrow_mut(), index)?;
        if restore.is_empty() || !core.borrow_mut().load_state(&restore) {
            return Err("the core rejected the post-cheat restore state".to_owned());
        }
        println!("cheats: add/disable/enable/apply/remove ok");
    }

    let mut frame = vec![0u32; width * height];
    if core.borrow().copy_screen(&mut frame, width, height) {
        if let Some(path) = ppm {
            emulator::write_ppm(path, &frame, width, height)?;
            println!("ppm: {}", path.display());
        }
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for pixel in &frame {
            for byte in pixel.to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        println!("framebuffer: {width}x{height} {hash:016x}");
    }

    Ok(())
}
