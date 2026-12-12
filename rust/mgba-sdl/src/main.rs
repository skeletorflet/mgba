//! `mgba-sdl`: the SDL2 frontend, ported from `src/platform/sdl`.
//!
//! The binary owns the platform loop: SDL video/audio/event initialisation, the single-threaded
//! emulation loop, key and controller handling, and the command-line plumbing. Machine wiring
//! and host services live in the library (`mgba_sdl`).
//!
//! Test seam: `--frames N --screenshot PATH` runs `N` frames without wall-clock pacing and writes
//! the last visible frame as a PNG. `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy` makes the run
//! headless; the output is deterministic and matches the cinema baselines at the frame counts
//! documented by each baseline's `config.ini` (`skip=10`/`15`, one recorded frame).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mgba_sdl::audio::Audio;
use mgba_sdl::cheats;
use mgba_sdl::cli::{Parsed, parse_args, usage_text};
use mgba_sdl::input::{Bindings, KeyAction, classify};
use mgba_sdl::video::{Video, clamped_scale};
use mgba_sdl::{Core, save_frame_png};
use sdl2::controller::GameController;
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().collect();
    let program = argv.first().map_or("mgba-sdl", String::as_str);
    let parsed = match parse_args(&argv) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{program}: {error}");
            eprint!("{}", usage_text(program));
            return ExitCode::from(1);
        }
    };
    if parsed.arguments.show_version {
        print!("{}", feature_cli::commandline::version(program));
        return ExitCode::SUCCESS;
    }
    if parsed.arguments.show_help || parsed.arguments.fname.is_none() {
        print!("{}", usage_text(program));
        return if parsed.arguments.show_help {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }
    match run(&parsed) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{program}: {error}");
            ExitCode::from(1)
        }
    }
}

fn run(parsed: &Parsed) -> Result<(), String> {
    let rom_path = parsed
        .arguments
        .fname
        .clone()
        .ok_or_else(|| "no ROM given".to_owned())?;
    let rom =
        std::fs::read(&rom_path).map_err(|error| format!("could not read {rom_path}: {error}"))?;
    let (config, options) = parsed.config();
    let mut core = Core::load(rom, &options)?;

    apply_cheats(&mut core, parsed)?;
    if let Some(state) = parsed.arguments.savestate.as_deref() {
        match std::fs::read(state) {
            Ok(bytes) if core.load_state(&bytes) => {}
            Ok(_) => eprintln!("savestate {state} was rejected by the core"),
            Err(error) => eprintln!("could not read savestate {state}: {error}"),
        }
    }

    let sdl = sdl2::init()?;
    let video_subsystem = sdl.video()?;
    let audio_subsystem = sdl.audio()?;
    let timer = sdl.timer()?;
    let mut event_pump = sdl.event_pump()?;

    let base = core.dimensions();
    let max = core.max_dimensions();
    let scale = clamped_scale(parsed.graphics.multiplier);
    let fullscreen =
        parsed.graphics.fullscreen || config.get_bool_value("fullscreen").unwrap_or(false);
    let mut video = Video::new(
        &video_subsystem,
        feature_cli::PROJECT_NAME,
        base,
        max,
        scale,
        fullscreen,
    )?;
    let mut audio = Audio::open(&audio_subsystem, core.audio_rate())?;
    audio.set_muted(options.mute);

    let controllers = open_controllers(&sdl);
    let bindings = Bindings::new();
    let mut keys = 0u32;
    let mut frames = 0u64;
    let target = parsed.frames;
    let fps = core.fps().max(1.0);
    let mut next_frame = Instant::now();
    let mut paused = false;
    let mut step = false;
    let mut redraw = false;
    let mut speed = 1u32;
    let mut muted = options.mute;
    let mut running = true;
    let mut audio_samples: Vec<i16> = Vec::new();

    while running {
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => running = false,
                Event::KeyDown {
                    keycode: Some(keycode),
                    keymod,
                    repeat,
                    ..
                } => {
                    if !repeat {
                        handle_key(
                            &mut core,
                            &bindings,
                            &mut video,
                            &mut audio,
                            &mut keys,
                            &mut paused,
                            &mut step,
                            &mut speed,
                            &mut muted,
                            &mut redraw,
                            &rom_path,
                            keycode,
                            keymod,
                            true,
                        )?;
                    }
                }
                Event::KeyUp {
                    keycode: Some(keycode),
                    keymod,
                    ..
                } => {
                    handle_key(
                        &mut core,
                        &bindings,
                        &mut video,
                        &mut audio,
                        &mut keys,
                        &mut paused,
                        &mut step,
                        &mut speed,
                        &mut muted,
                        &mut redraw,
                        &rom_path,
                        keycode,
                        keymod,
                        false,
                    )?;
                }
                Event::ControllerButtonDown { button, .. } => {
                    if let Some(mask) = bindings.game_button(button) {
                        keys |= mask;
                        core.set_keys(keys);
                    }
                }
                Event::ControllerButtonUp { button, .. } => {
                    if let Some(mask) = bindings.game_button(button) {
                        keys &= !mask;
                        core.set_keys(keys);
                    }
                }
                Event::ControllerAxisMotion { axis, value, .. } => {
                    let (clear, set) = bindings.game_axis(axis, value);
                    keys = (keys & !clear) | set;
                    core.set_keys(keys);
                }
                _ => {}
            }
        }
        if !running {
            break;
        }
        if target == Some(0) {
            break;
        }

        if paused && !step {
            if redraw {
                present(&mut video, &core, true)?;
                redraw = false;
            }
            timer.delay(10);
            continue;
        }

        core.run_frame();
        frames += 1;
        step = false;
        if let Some(limit) = target
            && frames >= limit
        {
            present(&mut video, &core, paused)?;
            break;
        }
        present(&mut video, &core, paused)?;

        audio_samples.clear();
        let rate = core.audio_rate();
        core.drain_audio(&mut audio_samples);
        audio.push(&audio_samples, rate);

        if target.is_none() && speed == 1 {
            let duration = Duration::from_secs_f64(1.0 / fps);
            let now = Instant::now();
            if next_frame > now {
                std::thread::sleep(next_frame - now);
            } else if now.duration_since(next_frame) > Duration::from_millis(250) {
                next_frame = now;
            }
            next_frame += duration;
        }
        if paused {
            redraw = true;
        }
    }

    let (width, height) = core.dimensions();
    if let Some(path) = parsed.screenshot.as_deref() {
        write_screenshot(&core, Path::new(path), width, height)?;
    }
    if let Some(path) = parsed.save_state.as_deref() {
        let state = core.save_state();
        std::fs::write(path, state)
            .map_err(|error| format!("could not write savestate {path}: {error}"))?;
    }
    drop(controllers);
    drop(audio);
    drop(video);
    drop(sdl);
    Ok(())
}

/// Applies `-c FILE` and every `--cheat CODE` to the loaded machine.
fn apply_cheats(core: &mut Core, parsed: &Parsed) -> Result<(), String> {
    let mut codes = parsed.cheats.clone();
    if let Some(path) = parsed.arguments.cheats_file.as_deref() {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("could not read cheats {path}: {error}"))?;
        codes.extend(cheats::parse_file(&text));
    }
    for code in codes {
        core.cheat_set(true, &code);
    }
    Ok(())
}

/// Opens every controller SDL reports, keeping them alive for the run.
fn open_controllers(sdl: &sdl2::Sdl) -> Vec<GameController> {
    let Ok(controller_subsystem) = sdl.game_controller() else {
        return Vec::new();
    };
    let Ok(count) = controller_subsystem.num_joysticks() else {
        return Vec::new();
    };
    (0..count)
        .filter_map(|index| controller_subsystem.open(index).ok())
        .collect()
}

fn present(video: &mut Video, core: &Core, paused: bool) -> Result<(), String> {
    let (width, height) = core.dimensions();
    core.with_pixels(|stride, pixels| video.present(pixels, stride, width, height, paused))
}

fn write_screenshot(core: &Core, path: &Path, width: u32, height: u32) -> Result<(), String> {
    core.with_pixels(|stride, pixels| save_frame_png(path, pixels, stride, width, height))
}

fn state_path(rom: &str, slot: u8) -> PathBuf {
    PathBuf::from(format!("{rom}.ss{slot}"))
}

fn default_screenshot_path(rom: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    PathBuf::from(format!("{rom}-{stamp}.png"))
}

/// Applies one key event and performs the requested frontend action.
#[allow(clippy::too_many_arguments)]
fn handle_key(
    core: &mut Core,
    bindings: &Bindings,
    video: &mut Video,
    audio: &mut Audio,
    keys: &mut u32,
    paused: &mut bool,
    step: &mut bool,
    speed: &mut u32,
    muted: &mut bool,
    redraw: &mut bool,
    rom: &str,
    keycode: Keycode,
    modifiers: Mod,
    pressed: bool,
) -> Result<(), String> {
    let Some(action) = classify(keycode, modifiers, pressed, bindings) else {
        return Ok(());
    };
    match action {
        KeyAction::Game { mask, pressed } => {
            if pressed {
                *keys |= mask;
            } else {
                *keys &= !mask;
            }
            core.set_keys(*keys);
        }
        KeyAction::TogglePause => {
            *paused = !*paused;
            *redraw = true;
        }
        KeyAction::StepFrame => {
            *paused = true;
            *step = true;
            *redraw = true;
        }
        KeyAction::PauseAfterFrame => {
            *paused = true;
            *redraw = true;
        }
        KeyAction::Reset => {
            core.reset();
            audio.clear();
        }
        KeyAction::ToggleFullscreen => video.toggle_fullscreen(),
        KeyAction::SaveState(slot) => {
            let path = state_path(rom, slot);
            let state = core.save_state();
            std::fs::write(&path, state)
                .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        }
        KeyAction::LoadState(slot) => {
            let path = state_path(rom, slot);
            if let Ok(state) = std::fs::read(&path)
                && core.load_state(&state)
            {
                audio.clear();
            }
        }
        KeyAction::Screenshot => {
            let path = default_screenshot_path(rom);
            let (width, height) = core.dimensions();
            write_screenshot(core, &path, width, height)?;
        }
        KeyAction::ToggleMute => {
            *muted = !*muted;
            core.set_mute(*muted);
            audio.set_muted(*muted);
        }
        KeyAction::SpeedUp => *speed = (*speed * 2).min(8),
        KeyAction::SpeedDown => *speed /= 2,
        KeyAction::SpeedReset => *speed = 1,
        KeyAction::AudioHold(hold) => audio.set_hold(hold),
    }
    Ok(())
}
