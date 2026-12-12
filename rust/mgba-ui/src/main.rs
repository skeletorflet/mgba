//! `mgba-ui`: an eframe/egui frontend for the ported mGBA cores.
//!
//! A ROM path is optional; without one the window opens empty and File > Open ROM… loads a
//! cartridge. `--smoke N` runs N frames headlessly (no window, no event loop), exercises the
//! audio dry run, the save-game round trip, the settings file (including the BIOS path and
//! remapped bindings), the savestate paths with their PNG thumbnails and metadata sidecars,
//! cheats, rewind determinism, the debugger (memory read/write/restore, breakpoint/watchpoint
//! models and a single step), an IPS patch, the MBC3 RTC save suffix, the key mapper, the
//! e-Reader dot-code scanner, a PNG screenshot with its preview decode, the shader effects (CPU
//! identity/determinism and per-frame cost, plus the GPU modes' exact CPU fallback) and the OSD
//! message stack, prints the frame count and exits 0 for CI.
//!
//! With `--features ffmpeg` the smoke run also encodes a short FFV1/Matroska recording and
//! decodes it back, checking the frame count and dimensions. Building that feature needs the
//! vendored FFmpeg SDK headers (`FFMPEG_DIR`, set by `.cargo/config.toml`) and libclang for
//! bindgen (`LIBCLANG_PATH`); running it needs the SDK DLLs on PATH:
//!
//! ```text
//! cargo run --features ffmpeg -- ROM --smoke 60
//! ```
//!
//! On Windows, prepend `rust/vendor/ffmpeg/bin` to PATH in Windows form so the loader finds
//! `avcodec-63.dll` and friends.

mod app;
mod audio;
mod battlechip;
mod camera;
mod cheats;
mod debugger;
mod effects;
mod emulator;
mod ereader;
mod frame_view;
mod gamepad;
mod gb;
mod gba;
mod gba_gl;
mod gdb;
mod gif_recorder;
mod gpu;
mod input;
mod library_view;
mod link;
mod log_view;
mod lua;
mod memory_view;
mod oam_view;
mod osd;
mod overrides_dialog;
mod patcher;
mod peripherals;
mod preview;
#[cfg(feature = "ffmpeg")]
mod recorder;
mod rewind;
mod rom_file;
mod rtc;
mod save_game;
mod save_view;
mod sensors;
mod settings;
mod settings_dialog;
mod shortcuts;
mod state_history;
mod states;
mod video_log;
mod video_view;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use cheats::Cheats;
use emulator::{Emulator, PlatformKind};
use lua::{Error as ScriptError, Runtime, Screenshot};
use settings::Settings;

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
    log_view::install();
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
        return match smoke(rom, frames, &args) {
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
    // Command-line values override the persisted settings for this run and are written back
    // (the menus mark the settings dirty the same way).
    let mut settings = Settings::load();
    let mut overridden = false;
    if let Some(scale) = args.scale {
        settings.scale = Some(scale);
        overridden = true;
    }
    if let Some(model) = args.model.clone() {
        settings.model = Some(model);
        overridden = true;
    }
    if args.sgb_border {
        settings.sgb_border = true;
        overridden = true;
    }
    if overridden && let Err(message) = settings.save_to(&Settings::path()) {
        eprintln!("mgba-ui: {message}");
    }
    log_view::configure(
        settings.log_level.bits(),
        settings.log_file.as_deref().map(Path::new),
    );
    let mut startup_error = None;
    let initial = match args.rom.as_deref() {
        Some(path) => {
            let result = Emulator::read_rom_entry(path).and_then(|(mut rom, _entry)| {
                let patch_directory = settings.patch_directory.as_deref().map(Path::new);
                if let Some(patch) = patcher::sidecar_with_dir(path, patch_directory) {
                    match patcher::apply_file(&rom, &patch) {
                        Ok(applied) => rom = applied.rom,
                        Err(message) => startup_error = Some(message),
                    }
                }
                let gba = crate::gba::is_gba_rom(&rom);
                let override_key = crate::overrides_dialog::rom_key(&rom);
                let bios = match settings
                    .bios_for(override_key.as_deref(), gba)
                    .map(Path::new)
                {
                    Some(path) => match Emulator::read_bios(path) {
                        Ok(bios) => Some(bios),
                        Err(message) => {
                            startup_error = Some(message);
                            None
                        }
                    },
                    None => None,
                };
                let mut result =
                    Emulator::from_rom_gui(rom.clone(), settings.model.as_deref(), bios.as_deref());
                if result.is_err() && bios.is_some() {
                    let message = result.err().unwrap_or_default();
                    startup_error = Some(format!("{message}; continuing without the BIOS"));
                    result = Emulator::from_rom_gui(rom, settings.model.as_deref(), None);
                }
                result
            });
            match result {
                Ok(emulator) => Some(emulator),
                Err(message) => {
                    startup_error = Some(message);
                    None
                }
            }
        }
        None => None,
    };
    let (width, height, scale) = match initial.as_ref() {
        Some(emulator) => {
            let (width, height) = emulator.screen_size();
            let scale = settings.scale.unwrap_or(match emulator.kind() {
                PlatformKind::Gb => 4,
                PlatformKind::Gba => 3,
            });
            (width, height, scale)
        }
        None => (320, 288, settings.scale.unwrap_or(2)),
    };
    let window_size = settings.window_size.unwrap_or_else(|| {
        let [width, height] = egui_window_size(width, height, scale);
        (width, height)
    });
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("mgba-ui")
        .with_inner_size([window_size.0, window_size.1])
        .with_min_inner_size([400.0, 300.0]);
    if let Some((x, y)) = settings.window_position {
        viewport = viewport.with_position(eframe::egui::pos2(x, y));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let rom_path = args.rom;
    let cheats = args.cheats;
    let script = args.script;
    match eframe::run_native(
        "mgba-ui",
        options,
        Box::new(move |context| {
            Ok(Box::new(app::App::new(
                initial,
                rom_path,
                cheats,
                script,
                startup_error,
                settings,
                context.gl.clone(),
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

/// Runs N frames without a window, then exercises the options/save/screenshot paths.
fn smoke(rom: &Path, frames: u32, args: &Args) -> Result<(), String> {
    let mut emulator = Emulator::open_with_model(rom, args.model.as_deref(), None)?;
    if args.sgb_border {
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

    let mut audio = audio::Output::start(
        emulator.audio_sample_rate(),
        audio::Request {
            mode: audio::Mode::DryRun,
            buffer_ms: 64,
            sample_rate: 48_000,
        },
    )?;
    if audio.output_rate() != 48_000 || audio.buffer_ms() != 64 {
        return Err(format!(
            "the audio queue did not take 64 ms at 48 kHz (got {} ms at {} Hz)",
            audio.buffer_ms(),
            audio.output_rate()
        ));
    }

    let mut cheats = Cheats::new(kind);
    for code in &args.cheats {
        cheats.add(&mut emulator, code)?;
    }
    if !cheats.is_empty() {
        println!("cheats: {} configured", cheats.entries().len());
    }

    let core = Rc::new(RefCell::new(emulator));
    let mut script_runtime = None;
    let script_errors = Rc::new(RefCell::new(Vec::new()));
    if let Some(path) = args.script.as_deref() {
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
            emulator::write_image(Path::new(path), &frame, width, height)
        });
        let before = core.borrow().frame_counter();
        let script_output = Rc::new(RefCell::new(Vec::new()));
        match Runtime::start(
            Rc::clone(&core),
            path_text,
            screenshot,
            (width as u32, height as u32),
            Rc::clone(&script_errors),
            script_output,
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
        {
            let core = core.borrow();
            audio.push(core.audio_samples());
        }
        audio.tick();
    }

    println!("frames: {frames}");
    audio.report();

    // ROM info: header fields, size and all three digests, deterministic across reads.
    {
        let info = core.borrow_mut().rom_info();
        if info.size == 0 {
            return Err(format!(
                "ROM info reports no size for the {rom_size} byte image"
            ));
        }
        let crc32 = info
            .crc32
            .ok_or_else(|| "ROM info has no CRC32".to_owned())?;
        let md5 = info
            .md5
            .ok_or_else(|| "ROM info has no MD5 digest".to_owned())?;
        let sha1 = info
            .sha1
            .ok_or_else(|| "ROM info has no SHA1 digest".to_owned())?;
        if md5.len() != 16 || sha1.len() != 20 {
            return Err("the ROM info digests have the wrong length".to_owned());
        }
        if !title.is_empty() && info.title != title {
            return Err(format!(
                "ROM info title {:?} differs from the header title {title:?}",
                info.title
            ));
        }
        if core.borrow_mut().rom_info() != info {
            return Err("ROM info changed between two reads of the same cartridge".to_owned());
        }
        println!(
            "ROM info: title {:?}, code {:?}, maker {:?}, version {}, {rom_size} bytes, \
             crc32 {crc32:08x}, md5+sha1 present",
            info.title, info.code, info.maker, info.version
        );
    }

    // Video layers and audio channels: the core lists them and accepts an off/on toggle.
    {
        let mut emulator = core.borrow_mut();
        let layers = emulator.video_layers();
        let channels = emulator.audio_channels();
        if layers.is_empty() || channels.is_empty() {
            return Err(format!(
                "the core listed {} video layers and {} audio channels",
                layers.len(),
                channels.len()
            ));
        }
        let layer = layers[0].id;
        let channel = channels[0].id;
        emulator.enable_video_layer(layer, false);
        emulator.enable_video_layer(layer, true);
        emulator.enable_audio_channel(channel, false);
        emulator.enable_audio_channel(channel, true);
        println!(
            "layers: {} video layer(s), {} audio channel(s), off/on toggles accepted",
            layers.len(),
            channels.len()
        );
    }

    // Archive loading: a `.zip` picks the largest ROM entry (or the largest file when no
    // entry looks like a cartridge) and a `.lzma` stream decompresses to the same image.
    archive_check(rom)?;
    debugger_check(rom, args)?;
    // GDB stub: bind, reject a second bind on the same port, log a client and stop.
    println!("{}", gdb::smoke()?);
    // Lua: the console evaluates lines, errors are returned, and an autorun path round trips
    // through the settings file and executes like a ROM-load script.
    script_check(rom, args)?;
    // Per-button autofire: the pulse pattern matches Qt's `updateAutofire`.
    input::smoke()?;
    println!("autofire: period 1 alternates, period 2 is two on/two off, mask changes restart");
    // Serial peripherals: Dolphin over a local mock TCP server, the Game Boy Player host and
    // the printer's PNG consumer. These use synthetic machines, so they run for either platform.
    peripherals::smoke()?;
    // e-Reader scanning: render a dot-code PNG from a synthetic card, decode it back and queue
    // the blocks on a synthetic e-Reader.
    ereader::smoke()?;
    // CPU shaders: None is the raw frame, every effect is deterministic and measured.
    effects::smoke()?;
    // OSD stack: add, expire and cap behaviour.
    osd::smoke()?;
    // Screenshot preview: write a PNG, decode it back through the preview loader and copy it.
    preview::smoke()?;
    // Memory search/dump, palette decoding, tile PNG export, settings and overrides.
    memory_view::smoke(&core)?;
    // ROM library: scan a temp directory, index it, dedupe a rescan and flag a removed file.
    library_view::smoke(rom)?;
    // GIF export: encode a few frames and decode the file back.
    gif_recorder::smoke(rom, 12)?;
    // Frame-time statistics and state undo/redo.
    frame_view::smoke()?;
    state_history::smoke()?;
    history_check(&core)?;
    video_view::smoke()?;
    oam_view::smoke()?;
    camera::smoke()?;
    sensors::smoke()?;
    battlechip::smoke()?;
    video_log::smoke()?;
    bios_check()?;
    yank_check()?;
    layer_check()?;
    settings_dialog::smoke()?;
    shortcuts::smoke()?;
    overrides_dialog::smoke()?;
    log_view::smoke()?;
    save_view::smoke()?;
    // Rewind determinism: run 30 frames with capture, restore frame 20 and compare the
    // framebuffer hash with a fresh 20-frame run.
    rewind_check(rom, args)?;
    // Recording round trip (skipped unless built with `--features ffmpeg`).
    recording_check(rom, args)?;

    // Save-game round trip: write the cartridge's medium to a temp `.sav`, load it back and
    // compare. A cartridge that never touches its save hardware still exposes a medium through
    // `ensure_save_media`, so the serialisation path is exercised on both platforms.
    {
        let path = temp_path("sav");
        let bytes = {
            let mut emulator = core.borrow_mut();
            match emulator.save_media() {
                Some(bytes) => Some(bytes),
                None if emulator.ensure_save_media() => emulator.save_media(),
                None => None,
            }
        };
        let Some(bytes) = bytes else {
            return Err("the core exposed no save media".to_owned());
        };
        std::fs::write(&path, &bytes)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        let readback = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        if !core.borrow_mut().load_save_media(&readback) {
            return Err(format!(
                "the core rejected its own {} byte save",
                readback.len()
            ));
        }
        let restored = core
            .borrow_mut()
            .save_media()
            .ok_or_else(|| "the save medium disappeared after loading it".to_owned())?;
        if restored != bytes {
            return Err(format!(
                "save round trip changed the medium ({} vs {} bytes)",
                bytes.len(),
                restored.len()
            ));
        }
        println!(
            "save: round trip ok ({} bytes, {})",
            bytes.len(),
            path.display()
        );
        let _ = std::fs::remove_file(&path);
    }
    // Alternate save loads without resetting; temporary mode never touches the file.
    save_game::smoke(&mut core.borrow_mut())?;

    // Settings round trip through the same file the window reads on start.
    {
        let path = temp_path("ini");
        let expected = settings::Settings {
            scale: Some(3),
            mute: true,
            volume: 0.75,
            frameskip: 2,
            model: Some("CGB".to_owned()),
            sgb_border: true,
            rewind_frames: 300,
            shader: effects::Effect::LcdGrid,
            shader_intensity: 55,
            gba_renderer: settings::GbaRenderer::OpenGl,
            bios_path_gb: Some("C:/bios/gb-bios.bin".to_owned()),
            bios_path_gba: Some("C:/bios/gba-bios.bin".to_owned()),
            keyboard_bindings: vec![(0, 23), (1, 24)],
            controller_bindings: vec![(0, 0), (1, 1)],
            fast_forward_speed: 8,
            fast_forward_mute: false,
            bilinear: true,
            hide_menu: true,
            interframe_blend: true,
            pause_on_focus_loss: true,
            last_state_slot: 6,
            recent_roms: vec!["C:/games/one.gba".to_owned(), "C:/games/two.gb".to_owned()],
            video_layers_gba: vec![0, 2],
            video_layers_gb: vec![1],
            audio_channels_gba: vec![3],
            audio_channels_gb: vec![0],
            save_directory: None,
            state_directory: Some("C:/states".to_owned()),
            screenshot_directory: Some("C:/shots".to_owned()),
            patch_directory: Some("C:/patches".to_owned()),
            autofire: 0b1010_0101,
            autofire_period: 4,
            pause_on_menu_open: true,
            autorun_script: Some("C:/scripts/boot.lua".to_owned()),
            window_size: Some((1280.0, 960.5)),
            window_position: Some((-40.0, 120.0)),
            overrides: Default::default(),
            library_root: Some("C:/roms".to_owned()),
            library_grid: true,
            gif_scale: 3,
            gif_fps: 20,
            state_history: 16,
            memory_refresh: true,
            memory_refresh_frames: 90,
            fps_target: settings::FpsTarget::Fixed(120),
            audio_buffer_ms: 64,
            audio_sample_rate: 48_000,
            audio_video_sync: true,
            autosave_interval: 0,
            load_last_state: false,
            show_osd: false,
            show_title: true,
            idle_loop: 0x0800_1234,
            preload: true,
            vba_bug: true,
            log_level: settings::LogLevelSetting::Debug,
            log_file: Some("C:/logs/core.log".to_owned()),
            recording_container: "avi".to_owned(),
            recording_codec: "huffyuv".to_owned(),
            mute_unfocused: true,
            lock_aspect_ratio: false,
            shortcuts: std::collections::BTreeMap::from([(
                "pause".to_owned(),
                "Ctrl+Shift+P".to_owned(),
            )]),
            solar_level: 7,
            sensor_tilt_x: 0.25,
            sensor_tilt_y: -0.5,
            sensor_gyro_z: 0.75,
            battlechip_flavor: 5,
            battlechip_chip_id: 0xBEEF,
            battlechip_attached: true,
        };
        expected.save_to(&path)?;
        let loaded = settings::Settings::load_from(&path);
        if loaded != expected {
            return Err(format!("settings did not round trip: {loaded:?}"));
        }
        let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        println!("settings: write/read ok ({size} bytes, {})", path.display());
        let _ = std::fs::remove_file(&path);
    }

    // FPS targets: native is the hardware rate, fixed rates scale the frame clock, and the
    // text spelling round trips.
    {
        let native = settings::FpsTarget::Native.frame_duration();
        let fast = settings::FpsTarget::Fixed(120).frame_duration();
        if native <= fast {
            return Err("the native FPS target is not slower than 120 Hz".to_owned());
        }
        for target in std::iter::once(settings::FpsTarget::Native).chain(
            settings::FpsTarget::FIXED
                .into_iter()
                .map(settings::FpsTarget::Fixed),
        ) {
            let parsed = settings::FpsTarget::parse(&target.key());
            if parsed != Some(target) {
                return Err(format!("the FPS target {target:?} did not round trip"));
            }
        }
        let ratio = native.as_secs_f64() / fast.as_secs_f64();
        if (ratio - 120.0 / settings::FpsTarget::NATIVE_FPS).abs() > 0.001 {
            return Err(format!("the FPS target ratio is wrong: {ratio}"));
        }
        println!(
            "fps target: native {:.4} Hz ({:.2} ms), 120 Hz ({:.2} ms), spellings round trip",
            settings::FpsTarget::NATIVE_FPS,
            native.as_secs_f64() * 1000.0,
            fast.as_secs_f64() * 1000.0
        );
    }

    // Recent ROMs: the MRU keeps ten newest-first, moves a repeat to the front and persists.
    {
        let mut recent = settings::Settings::default();
        for index in 0..12 {
            recent.remember_rom(&format!("C:/roms/game{index}.gba"));
        }
        recent.remember_rom("C:/roms/game5.gba");
        if recent.recent_roms.len() != settings::MAX_RECENT {
            return Err(format!(
                "the recent list holds {} entries instead of {}",
                recent.recent_roms.len(),
                settings::MAX_RECENT
            ));
        }
        if recent.recent_roms[0] != "C:/roms/game5.gba" {
            return Err(format!(
                "the recent list did not move the repeat to the front: {:?}",
                recent.recent_roms[0]
            ));
        }
        if recent
            .recent_roms
            .iter()
            .filter(|path| *path == "C:/roms/game5.gba")
            .count()
            != 1
        {
            return Err("the recent list kept a duplicate".to_owned());
        }
        let path = temp_path("ini");
        recent.save_to(&path)?;
        let reloaded = settings::Settings::load_from(&path);
        let _ = std::fs::remove_file(&path);
        if reloaded.recent_roms != recent.recent_roms {
            return Err(format!(
                "the recent list did not round trip: {:?}",
                reloaded.recent_roms
            ));
        }
        println!(
            "recent ROMs: {} entries, newest-first, deduplicated, persisted",
            recent.recent_roms.len()
        );
    }

    // IPS patching: build a one-record patch, apply it to a copy of the ROM and check the byte.
    patch_check(rom)?;
    // MBC3 RTC: write the 48-byte suffix appended to a `.sav`, reload it and compare.
    rtc_check()?;
    // Remapped bindings: persist them, read them back and press the remapped key.
    remap_check()?;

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

    // Arbitrary state file (File > Save/Load state file…): bare image, no slot sidecars.
    {
        let path = temp_path("state");
        let mut emulator = core.borrow_mut();
        let saved = states::save_file(&path, &mut emulator)?;
        let loaded = states::load_file(&path, &mut emulator)?;
        let _ = std::fs::remove_file(&path);
        if saved != loaded {
            return Err(format!(
                "the state file changed size on load ({saved} vs {loaded} bytes)"
            ));
        }
        println!("state file: arbitrary path save/load ok ({saved} bytes)");
    }

    // Save-state slots: thumbnail PNG pixels, metadata sidecar round trip, browser model and
    // deletion. Temp prefix so the run leaves the tree alone.
    states::smoke(&temp_path("rom"), &mut core.borrow_mut())?;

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

    // Per-cartridge overrides: apply a forced save type (GBA) or the shipped database (GB),
    // reset through the core and confirm the machine still advances a frame.
    {
        let mut settings = Settings::default();
        let key = core.borrow_mut().override_key();
        if let Some(key) = key {
            if key.starts_with("gba:") {
                settings.rom_override_mut(&key).save_type = Some("SRAM".to_owned());
            }
            if !overrides_dialog::apply(&mut core.borrow_mut(), &settings) {
                return Err(format!("the core rejected the override for {key}"));
            }
            let before = core.borrow().frame_counter();
            core.borrow_mut().run_frame();
            let after = core.borrow().frame_counter();
            if after == before {
                return Err("the machine did not advance after applying an override".to_owned());
            }
            println!("overrides: applied and reset for {key}");
        }
    }

    let mut frame = vec![0u32; width * height];
    if core.borrow().copy_screen(&mut frame, width, height) {
        if let Some(path) = args.ppm.as_deref() {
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

        // The F12 screenshot path, to a temp file so the run leaves the tree alone.
        let path = temp_path("png");
        emulator::write_png(&path, &frame, width, height)?;
        let file = std::fs::File::open(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let reader = decoder
            .read_info()
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let info = reader.info();
        if (info.width as usize, info.height as usize) != (width, height) {
            return Err(format!(
                "the PNG is {}x{}, expected {width}x{height}",
                info.width, info.height
            ));
        }
        println!(
            "png: {}x{} ok ({})",
            info.width,
            info.height,
            path.display()
        );
        let _ = std::fs::remove_file(&path);
    }

    Ok(())
}

/// Exercises archive loading: ZIP entry selection, error reporting and `.lzma` decompression.
fn archive_check(rom: &Path) -> Result<(), String> {
    use std::io::Cursor;
    use vfs_extra::zip::ZipDir;
    use vfs_extra::{O_CREAT, O_TRUNC, OpenFlags, VDir};

    fn write_zip(path: &Path, entries: &[(&str, Vec<u8>)]) -> Result<(), String> {
        let mut archive = ZipDir::open(path, OpenFlags::WRITE_ONLY.with(O_CREAT).with(O_TRUNC))
            .map_err(|error| format!("cannot create {}: {error}", path.display()))?;
        for (name, bytes) in entries {
            let mut file = archive
                .open_file(name, OpenFlags::WRITE_ONLY.with(O_CREAT))
                .ok_or_else(|| format!("cannot add {name} to {}", path.display()))?;
            file.write(bytes)
                .map_err(|error| format!("cannot write {name}: {error}"))?;
            file.close()
                .map_err(|error| format!("cannot close {name}: {error}"))?;
        }
        archive
            .close()
            .map_err(|error| format!("cannot finish {}: {error}", path.display()))
    }

    let original =
        std::fs::read(rom).map_err(|error| format!("cannot read {}: {error}", rom.display()))?;
    let prefix = original[..original.len().min(64)].to_vec();
    let directory = std::env::temp_dir();
    let base = format!("mgba-ui-archive-{}", std::process::id());
    let zip_a = directory.join(format!("{base}-a.zip"));
    let zip_b = directory.join(format!("{base}-b.zip"));
    let zip_c = directory.join(format!("{base}-c.zip"));
    let bad = directory.join(format!("{base}-bad.zip"));
    let lzma = directory.join(format!("{base}.lzma"));

    let result = (|| {
        // A ROM-extension entry wins over a much larger unrelated file.
        write_zip(
            &zip_a,
            &[
                ("notes.txt", vec![b'n'; 8192]),
                ("nested/tiny.gba", prefix.clone()),
            ],
        )?;
        let (loaded, entry) = Emulator::read_rom_entry(&zip_a)?;
        if loaded != prefix || entry.as_deref() != Some("nested/tiny.gba") {
            return Err(format!(
                "the archive loader picked {:?} ({} bytes) instead of nested/tiny.gba",
                entry,
                loaded.len()
            ));
        }

        // With several cartridges, the largest one wins.
        write_zip(
            &zip_b,
            &[("small.gb", prefix.clone()), ("full.gba", original.clone())],
        )?;
        let (loaded, entry) = Emulator::read_rom_entry(&zip_b)?;
        if loaded != original || entry.as_deref() != Some("full.gba") {
            return Err(format!(
                "the archive loader picked {:?} ({} bytes) instead of the full cartridge",
                entry,
                loaded.len()
            ));
        }

        // Without a cartridge-looking entry, the largest file wins.
        write_zip(
            &zip_c,
            &[("a.txt", vec![b'a'; 16]), ("b.bin", vec![b'b'; 4096])],
        )?;
        let loaded = Emulator::read_rom(&zip_c)?;
        if loaded != vec![b'b'; 4096] {
            return Err("the archive loader did not pick the largest plain entry".to_owned());
        }

        // A corrupt archive produces a user-visible error.
        std::fs::write(&bad, b"this is not a zip file")
            .map_err(|error| format!("cannot write {}: {error}", bad.display()))?;
        if Emulator::read_rom(&bad).is_ok() {
            return Err("a corrupt archive was accepted".to_owned());
        }

        // A `.lzma` stream decompresses to the same image.
        let mut compressed = Vec::new();
        lzma_rs::lzma_compress(&mut Cursor::new(original.clone()), &mut compressed)
            .map_err(|error| format!("cannot compress the archive check: {error}"))?;
        std::fs::write(&lzma, &compressed)
            .map_err(|error| format!("cannot write {}: {error}", lzma.display()))?;
        let loaded = Emulator::read_rom(&lzma)?;
        if loaded != original {
            return Err("the .lzma image did not decompress to the original ROM".to_owned());
        }
        println!(
            "archives: zip entry selection (ROM extension, largest cartridge, largest file), \
             corrupt error and .lzma decompression ok"
        );
        Ok(())
    })();
    for path in [&zip_a, &zip_b, &zip_c, &bad, &lzma] {
        let _ = std::fs::remove_file(path);
    }
    result
}

/// Opens a fresh machine for the standalone smoke checks, honouring `--model`/`--sgb-border`.
fn smoke_emulator(rom: &Path, args: &Args) -> Result<Emulator, String> {
    let mut emulator = Emulator::open_with_model(rom, args.model.as_deref(), None)?;
    if args.sgb_border {
        if !emulator.supports_sgb_border() {
            return Err("--sgb-border requires an SGB model (use --model sgb)".to_owned());
        }
        emulator.set_sgb_border(true);
    }
    Ok(emulator)
}

/// State undo/redo round trip on the live machine: the serialised bytes and frame counter
/// must come back exactly through undo and redo.
fn history_check(core: &Rc<RefCell<Emulator>>) -> Result<(), String> {
    let mut history = state_history::StateHistory::new(8);
    let mut emulator = core.borrow_mut();
    for _ in 0..5 {
        emulator.run_frame();
    }
    let first = emulator.save_state();
    let first_frame = emulator.frame_counter();
    for _ in 0..5 {
        emulator.run_frame();
    }
    let second = emulator.save_state();
    let second_frame = emulator.frame_counter();
    if first.is_empty() || second.is_empty() || first == second || first_frame == second_frame {
        return Err("the two history states are not distinct".to_owned());
    }
    history.push(first.clone());
    let restored = history
        .undo(second.clone())
        .ok_or_else(|| "state history had nothing to undo".to_owned())?;
    if restored != first || !emulator.load_state(&restored) {
        return Err("undo did not restore the first state".to_owned());
    }
    if emulator.frame_counter() != first_frame || emulator.save_state() != first {
        return Err("the undone machine does not match its captured state".to_owned());
    }
    let redone = history
        .redo(emulator.save_state())
        .ok_or_else(|| "state history had nothing to redo".to_owned())?;
    if redone != second || !emulator.load_state(&redone) {
        return Err("redo did not restore the second state".to_owned());
    }
    if emulator.frame_counter() != second_frame || emulator.save_state() != second {
        return Err("the redone machine does not match its captured state".to_owned());
    }
    println!(
        "state history: undo/redo round trip ok ({} bytes, frames {first_frame} -> \
         {second_frame})",
        first.len()
    );
    Ok(())
}

/// Boots a synthetic GBA BIOS with no cartridge and checks that it starts the boot ROM path.
fn bios_check() -> Result<(), String> {
    let mut bios = vec![0u8; 0x4000];
    for vector in 0..7 {
        bios[vector * 4..vector * 4 + 4].copy_from_slice(&0xEA00_0000u32.to_le_bytes());
    }
    let mut emulator = Emulator::boot_gba_bios(&bios)?;
    let before = emulator.frame_counter();
    for _ in 0..3 {
        emulator.run_frame();
    }
    if emulator.frame_counter() == before {
        return Err("the BIOS-only machine did not advance a frame".to_owned());
    }
    if emulator.rom_size() != 0 {
        return Err(format!(
            "the BIOS-only machine reports a {} byte cartridge",
            emulator.rom_size()
        ));
    }
    println!(
        "BIOS: booted without a cartridge, {} frames executed",
        emulator.frame_counter() - before
    );
    Ok(())
}

/// Yanks the cartridge on synthetic machines and checks the cartridge window closes.
fn yank_check() -> Result<(), String> {
    for platform in [PlatformKind::Gba, PlatformKind::Gb] {
        let mut rom = vec![0u8; 0x8000];
        match platform {
            PlatformKind::Gba => {
                rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
                rom[0xAC..0xB0].copy_from_slice(b"AGFE");
                rom[0xB2] = 0x96;
            }
            PlatformKind::Gb => {
                rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
                rom[0x134..0x13C].copy_from_slice(b"SMOKEGB\0");
            }
        }
        let mut emulator = Emulator::from_rom_with_model(rom, None, None)?;
        if !emulator.yank_rom() {
            return Err(format!("{platform:?} rejected the yank"));
        }
        if platform == PlatformKind::Gba && emulator.rom_size() != 0 {
            return Err(format!(
                "GBA still reports a {} byte cartridge after the yank",
                emulator.rom_size()
            ));
        }
        let before = emulator.frame_counter();
        emulator.run_frame();
        if emulator.frame_counter() == before {
            return Err(format!("{platform:?} stopped after the yank"));
        }
        println!("yank: {platform:?} cartridge hidden and the machine keeps running");
    }
    Ok(())
}

/// Applies and clears GBA layer offsets on a synthetic machine.
fn layer_check() -> Result<(), String> {
    let mut rom = vec![0u8; 0x8000];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes());
    rom[0xAC..0xB0].copy_from_slice(b"AGFE");
    rom[0xB2] = 0x96;
    let mut emulator = Emulator::from_rom_with_model(rom, None, None)?;
    if !emulator.set_video_layer_offset(0, 1, 2)
        || !emulator.set_obj_offset(12, -7)
        || !emulator.set_window_offset(0, -3, 4)
        || !emulator.set_window_offset(1, 5, -6)
    {
        return Err("the GBA session rejected a layer offset".to_owned());
    }
    if emulator.layer_offset(0) != (1, 2)
        || emulator.layer_offset(4) != (12, -7)
        || emulator.layer_offset(5) != (-3, 4)
        || emulator.layer_offset(6) != (5, -6)
    {
        return Err(format!(
            "layer offsets read back as {:?}/{:?}/{:?}",
            emulator.layer_offset(4),
            emulator.layer_offset(5),
            emulator.layer_offset(6)
        ));
    }
    emulator.reset_layer_offsets();
    if emulator.layer_offset(4) != (0, 0) || emulator.layer_offset(5) != (0, 0) {
        return Err("the layer offsets did not reset".to_owned());
    }
    emulator.run_frame();
    println!("layers: OBJ and window offsets applied and cleared");
    Ok(())
}

/// Runs the debugger smoke check on a freshly started machine.
///
/// Covers the pause state (the headless run is stopped), a raw memory read/write/restore, the
/// write-watchpoint and execution-breakpoint models, and single-stepping one instruction.
fn debugger_check(rom: &Path, args: &Args) -> Result<(), String> {
    let mut emulator = smoke_emulator(rom, args)?;
    for _ in 0..5 {
        emulator.run_frame();
    }
    println!("{}", debugger::smoke(&mut emulator)?);
    let core = Rc::new(RefCell::new(emulator));
    println!("{}", debugger::console_smoke(&core)?);
    println!("{}", gdb::window_smoke(Some(&core))?);
    Ok(())
}

/// Builds the screenshot callback the Lua runtime expects from a live machine.
fn screenshot_callback(core: &Rc<RefCell<Emulator>>) -> Screenshot {
    let core = Rc::clone(core);
    Rc::new(move |path| {
        let Some(path) = path else {
            return Ok(());
        };
        let (width, height) = core.borrow().screen_size();
        let mut frame = vec![0u32; width * height];
        if !core.borrow().copy_screen(&mut frame, width, height) {
            return Err("the renderer produced no framebuffer".to_owned());
        }
        emulator::write_image(Path::new(path), &frame, width, height)
    })
}

/// Evaluates Lua console lines, checks error reporting, then persists and runs an autorun path.
fn script_check(rom: &Path, args: &Args) -> Result<(), String> {
    let mut emulator = smoke_emulator(rom, args)?;
    for _ in 0..2 {
        emulator.run_frame();
    }
    let core = Rc::new(RefCell::new(emulator));
    let (width, height) = core.borrow().screen_size();
    let errors = Rc::new(RefCell::new(Vec::new()));
    let output = Rc::new(RefCell::new(Vec::new()));
    let runtime = Runtime::console(
        Rc::clone(&core),
        screenshot_callback(&core),
        (width as u32, height as u32),
        Rc::clone(&errors),
        Rc::clone(&output),
    )
    .map_err(|error| match error {
        ScriptError::Message(message) => message,
        ScriptError::Reported => errors
            .borrow()
            .last()
            .cloned()
            .unwrap_or_else(|| "the Lua console failed to start".to_owned()),
    })?;
    runtime
        .eval("= 1 + 2")
        .map_err(|message| format!("Lua console =1+2 failed: {message}"))?;
    runtime
        .eval("print('console ok')")
        .map_err(|message| format!("Lua console print failed: {message}"))?;
    let text = output.borrow().join("\n");
    if !text.lines().any(|line| line.trim() == "3") {
        return Err(format!("the Lua console did not print 1+2: {text:?}"));
    }
    if !text.contains("console ok") {
        return Err(format!("the Lua console swallowed print output: {text:?}"));
    }
    if runtime.eval("this is not lua").is_ok() {
        return Err("the Lua console accepted an invalid line".to_owned());
    }
    drop(runtime);

    let path = temp_path("lua");
    std::fs::write(&path, "print('autorun ' .. (1 + 1))\n")
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let autorun = path.to_string_lossy().into_owned();
    let settings = Settings {
        autorun_script: Some(autorun.clone()),
        ..Settings::default()
    };
    let ini = temp_path("ini");
    settings.save_to(&ini)?;
    let loaded = Settings::load_from(&ini);
    let _ = std::fs::remove_file(&ini);
    if loaded.autorun_script.as_deref() != Some(autorun.as_str()) {
        return Err(format!(
            "the autorun path did not persist: {:?}",
            loaded.autorun_script
        ));
    }
    let errors = Rc::new(RefCell::new(Vec::new()));
    let output = Rc::new(RefCell::new(Vec::new()));
    let runtime = Runtime::start(
        Rc::clone(&core),
        &autorun,
        screenshot_callback(&core),
        (width as u32, height as u32),
        Rc::clone(&errors),
        Rc::clone(&output),
    )
    .map_err(|error| match error {
        ScriptError::Message(message) => message,
        ScriptError::Reported => errors
            .borrow()
            .last()
            .cloned()
            .unwrap_or_else(|| "the autorun script failed".to_owned()),
    })?;
    let text = output.borrow().join("\n");
    if !text.contains("autorun 2") {
        return Err(format!("the autorun script did not run: {text:?}"));
    }
    runtime.stop();
    drop(runtime);
    let _ = std::fs::remove_file(&path);
    println!("script: console eval/print/error ok, autorun path persisted and executed");
    Ok(())
}

/// Runs 30 frames with rewind capture, restores frame 20, and compares the on-screen frame with
/// a direct 20-frame run of the same ROM.
fn rewind_check(rom: &Path, args: &Args) -> Result<(), String> {
    let mut emulator = smoke_emulator(rom, args)?;
    let mut rewind = rewind::Rewind::new(64);
    rewind.reset(&mut emulator, 0);
    for position in 1..=30u32 {
        emulator.run_frame();
        rewind.capture(&mut emulator, position, 0);
    }
    let restored = rewind.restore(&mut emulator, 20)?;
    if rewind.is_empty() {
        return Err("rewind captured no snapshot".to_owned());
    }
    if restored.position != 20 {
        return Err(format!(
            "rewind restored frame {} instead of 20",
            restored.position
        ));
    }
    let rewound_hash = emulator.screen_hash();
    let rewound_frame = emulator.frame_counter();

    let mut direct = smoke_emulator(rom, args)?;
    for _ in 0..20 {
        direct.run_frame();
    }
    let direct_hash = direct.screen_hash();
    if rewound_hash != direct_hash {
        return Err(format!(
            "rewound frame 20 hash {rewound_hash:016x} differs from a direct \
             20-frame run {direct_hash:016x}"
        ));
    }
    if rewound_frame != direct.frame_counter() {
        return Err(format!(
            "rewind restored frame counter {rewound_frame}, direct run ended at {}",
            direct.frame_counter()
        ));
    }
    if restored.hash != direct_hash {
        return Err(format!(
            "captured frame 20 hash {:016x} differs from a direct 20-frame run {direct_hash:016x}",
            restored.hash
        ));
    }
    println!(
        "rewind: 30 -> 20 ok ({direct_hash:016x}), {} states, {} bytes",
        rewind.len(),
        rewind.bytes()
    );
    Ok(())
}

/// Encodes a short FFV1/Matroska recording and decodes it back, checking frame count and size.
#[cfg(feature = "ffmpeg")]
fn recording_check(rom: &Path, args: &Args) -> Result<(), String> {
    const RECORDED_FRAMES: u64 = 12;
    let mut emulator = smoke_emulator(rom, args)?;
    let (width, height) = emulator.screen_size();
    let path = temp_path("mkv");
    let mut recorder = recorder::Recorder::start(path.clone(), width, height)?;
    for _ in 0..RECORDED_FRAMES {
        emulator.run_frame();
        recorder.write_screen(&emulator)?;
    }
    let written = recorder.frames();
    recorder.finish()?;
    let size = std::fs::metadata(&path).map_or(0, |meta| meta.len());

    let mut decoder = feature_ffmpeg::Decoder::open(&path)
        .map_err(|error| format!("cannot reopen {}: {error}", path.display()))?;
    let mut decoded = 0u64;
    while decoder
        .read()
        .map_err(|error| format!("cannot decode {}: {error}", path.display()))?
    {
        if decoder.width() as usize != width || decoder.height() as usize != height {
            return Err(format!(
                "recorded frame is {}x{}, expected {width}x{height}",
                decoder.width(),
                decoder.height()
            ));
        }
        decoded += 1;
    }
    if written != RECORDED_FRAMES {
        return Err(format!(
            "encoded {written} frames, expected {RECORDED_FRAMES}"
        ));
    }
    if decoded != RECORDED_FRAMES {
        return Err(format!(
            "decoded {decoded} frames, expected {RECORDED_FRAMES}"
        ));
    }
    println!(
        "recording: FFV1/Matroska {width}x{height}, {decoded} frames decode ok \
         ({size} bytes, 60 fps, no audio)"
    );
    drop(decoder);
    let _ = std::fs::remove_file(&path);
    Ok(())
}

/// Recording needs the optional `ffmpeg` feature; say so instead of failing the smoke run.
#[cfg(not(feature = "ffmpeg"))]
fn recording_check(_rom: &Path, _args: &Args) -> Result<(), String> {
    println!("recording: skipped (built without --features ffmpeg)");
    Ok(())
}

/// Applies a synthetic IPS record to a copy of the smoke ROM and checks the patched byte.
fn patch_check(rom: &Path) -> Result<(), String> {
    let original =
        std::fs::read(rom).map_err(|error| format!("cannot read {}: {error}", rom.display()))?;
    let offset = if original.len() > 0x20 { 0x10 } else { 0 };
    let value = original[offset] ^ 0x5A;
    let mut patch = b"PATCH".to_vec();
    patch.extend_from_slice(&[
        ((offset >> 16) & 0xFF) as u8,
        ((offset >> 8) & 0xFF) as u8,
        (offset & 0xFF) as u8,
    ]);
    patch.extend_from_slice(&[0, 1, value]);
    patch.extend_from_slice(b"EOF");
    let applied = patcher::apply(&original, &patch)?;
    if applied.rom.get(offset) != Some(&value) {
        return Err("the IPS patch did not change the target byte".to_owned());
    }
    let path = temp_path("patched");
    std::fs::write(&path, &applied.rom)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let readback =
        std::fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if readback.get(offset) != Some(&value) {
        return Err("the patched ROM copy lost the patched byte".to_owned());
    }
    println!(
        "patch: {} at 0x{offset:x} -> 0x{value:02x} applied to a temp ROM copy",
        applied.label()
    );
    let _ = std::fs::remove_file(&path);
    Ok(())
}

/// Writes an MBC3 RTC save suffix, reloads it into a fresh machine and compares the state.
fn rtc_check() -> Result<(), String> {
    let synthetic_rom = || {
        let mut rom = vec![0u8; 0x8000];
        rom[0x147] = 0x10; // MBC3+TIMER+RAM+BATTERY
        rom[0x148] = 0x00; // 32 KiB ROM
        rom[0x149] = 0x02; // 8 KiB save RAM
        rom
    };
    let mut session = gb::GbSession::new(synthetic_rom(), None, None)?;
    if !session.ensure_save_media() {
        return Err("the synthetic MBC3 cartridge exposed no save media".to_owned());
    }
    let state = rtc::RtcState {
        registers: [12, 34, 5, 0x34, 0x80],
        unix_time: 1_700_000_123,
    };
    if !session.set_rtc_state(state) {
        return Err("the synthetic cartridge was not detected as MBC3 RTC".to_owned());
    }
    let bytes = session
        .save_media()
        .ok_or_else(|| "the RTC cartridge exposed no save media".to_owned())?;
    if bytes.len() != 0x2000 + rtc::SAVE_SUFFIX {
        return Err(format!(
            "the MBC3 RTC save is {} bytes, expected {}",
            bytes.len(),
            0x2000 + rtc::SAVE_SUFFIX
        ));
    }
    let path = temp_path("sav");
    std::fs::write(&path, &bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    let readback =
        std::fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let mut restored = gb::GbSession::new(synthetic_rom(), None, None)?;
    if !restored.load_save_media(&readback) {
        return Err("the core rejected the RTC save".to_owned());
    }
    if restored.rtc_state() != Some(state) {
        return Err(format!(
            "the RTC state did not survive the reload: {:?}",
            restored.rtc_state()
        ));
    }
    if restored.save_media().as_deref() != Some(bytes.as_slice()) {
        return Err("the RTC save changed when it was written back".to_owned());
    }
    println!(
        "rtc: MBC3 save + {} byte suffix written and reloaded ({} bytes, {})",
        rtc::SAVE_SUFFIX,
        bytes.len(),
        path.display()
    );
    let _ = std::fs::remove_file(&path);
    Ok(())
}

/// Persists a keyboard remap, reloads it and presses the new key through the mapper.
fn remap_check() -> Result<(), String> {
    use frontend_input::{GamepadEvent, InputEvent, Key};
    let path = temp_path("ini");
    let expected = settings::Settings {
        keyboard_bindings: vec![(0, Key::W.index())],
        controller_bindings: vec![(0, frontend_input::Button::Y.get())],
        ..settings::Settings::default()
    };
    expected.save_to(&path)?;
    let loaded = settings::Settings::load_from(&path);
    if loaded != expected {
        return Err("the remapped bindings did not round trip".to_owned());
    }
    let mut input = input::Input::with_settings(&loaded);
    let applied = input.apply(&InputEvent::Key {
        key: Key::W,
        modifiers: 0,
        down: true,
    });
    if applied.binding != 0 || input.keys() & 1 == 0 {
        return Err(format!(
            "the remapped W key did not press action A (binding {}, keys {:x})",
            applied.binding,
            input.keys()
        ));
    }
    let applied = input.apply(&InputEvent::Gamepad(GamepadEvent::Button {
        button: frontend_input::Button::Y,
        down: true,
    }));
    if applied.binding != 0 || input.keys() & 1 == 0 {
        return Err(format!(
            "the remapped Y button did not press action A (binding {})",
            applied.binding
        ));
    }
    let mut input = input::Input::with_settings(&loaded);
    let applied = input.apply(&InputEvent::Key {
        key: Key::X,
        modifiers: 0,
        down: true,
    });
    if applied.binding == 0 {
        return Err("the default X binding survived the remap".to_owned());
    }
    println!("remap: keyboard A=W and controller A=Y persisted and used by the key mapper");
    let _ = std::fs::remove_file(&path);
    Ok(())
}

/// A unique file name in the temp directory for the headless checks.
fn temp_path(extension: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    std::env::temp_dir().join(format!(
        "mgba-ui-smoke-{}-{stamp}.{extension}",
        std::process::id()
    ))
}
