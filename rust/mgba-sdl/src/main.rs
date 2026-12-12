//! `mgba-sdl`: the SDL2 frontend, ported from `src/platform/sdl`.
//!
//! The binary owns the platform loop: SDL video/audio/event initialisation, the single-threaded
//! emulation loop, key and controller handling, and the command-line plumbing. Machine wiring
//! and host services live in the library (`mgba_sdl`).
//!
//! Test seams: `--frames N --screenshot PATH` runs `N` frames without wall-clock pacing and
//! writes the last visible frame as a PNG; `--rewind N` then holds the rewind key for `N` frames.
//! `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy` makes the run headless; the output is
//! deterministic and matches the cinema baselines at the frame counts documented by each
//! baseline's `config.ini` (`skip=10`/`15`, one recorded frame).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mgba_sdl::audio::Audio;
use mgba_sdl::cheats;
use mgba_sdl::cli::{Parsed, parse_args, usage_text};
use mgba_sdl::debugger::{self, Debugger};
use mgba_sdl::input::{Bindings, KeyAction, classify};
use mgba_sdl::players::{GbRumbleSink, Players, Rotation, RotationConfig, RumbleSink};
use mgba_sdl::video::{Video, clamped_scale};
use mgba_sdl::{Core, RumbleSinkKind, save_frame_png};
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
    let mut rom =
        std::fs::read(&rom_path).map_err(|error| format!("could not read {rom_path}: {error}"))?;
    // `mArgumentsApplyFileLoads`: an explicit `-p`, otherwise `mCoreAutoloadPatch`'s sibling
    // `.bps`/`.ups`/`.ips`. An unreadable explicit patch does not fall back, as in C.
    let patch_path = parsed
        .arguments
        .patch
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| mgba_sdl::autoload_patch(&rom_path));
    if let Some(path) = patch_path {
        match std::fs::read(&path) {
            Ok(bytes) => match mgba_sdl::apply_patch(rom.clone(), &bytes) {
                Ok(patched) => rom = patched,
                Err(error) => eprintln!("patch {} was rejected: {error:?}", path.display()),
            },
            Err(error) => eprintln!("could not read patch {}: {error}", path.display()),
        }
    }
    let (config, options) = parsed.config();
    let core = Rc::new(RefCell::new(Core::load(rom, &options)?));
    apply_cheats(&core, parsed)?;
    if let Some(state) = parsed.arguments.savestate.as_deref() {
        match std::fs::read(state) {
            Ok(bytes) if core.borrow_mut().load_state(&bytes) => {}
            Ok(_) => eprintln!("savestate {state} was rejected by the core"),
            Err(error) => eprintln!("could not read savestate {state}: {error}"),
        }
    }

    let mut debugger = if parsed.arguments.debug_cli {
        let mut debugger = debugger::new_debugger(Rc::clone(&core));
        // `mDebuggerEnter(DEBUGGER_ENTER_MANUAL)` before the thread starts.
        debugger::enter(&mut debugger);
        Some(debugger)
    } else {
        // F11 attaches the same debugger lazily; C attaches it only with `-d`, but the CLI
        // itself has no startup cost and this makes F11 always available.
        Some(debugger::new_debugger(Rc::clone(&core)))
    };

    let sdl = sdl2::init()?;
    let video_subsystem = sdl.video()?;
    let audio_subsystem = sdl.audio()?;
    let timer = sdl.timer()?;
    let mut event_pump = sdl.event_pump()?;

    let players = Rc::new(RefCell::new(Players::open(&sdl)));
    install_peripherals(&core, &players, &config);

    let base = core.borrow().dimensions();
    let max = core.borrow().max_dimensions();
    let scale = clamped_scale(parsed.graphics.multiplier);
    let fullscreen =
        parsed.graphics.fullscreen || config.get_bool_value("fullscreen").unwrap_or(false);
    let mut video = new_video(
        &video_subsystem,
        &core,
        base,
        max,
        scale,
        fullscreen,
        gl_request(parsed),
    )?;
    // Releases the GBA GL renderer before the presenter (and its context) is dropped, even on
    // an early error return.
    struct GlGuard {
        core: Rc<RefCell<Core>>,
    }
    impl Drop for GlGuard {
        fn drop(&mut self) {
            self.core.borrow_mut().disable_gl();
        }
    }
    let _gl_guard = GlGuard {
        core: Rc::clone(&core),
    };
    let mut audio = Audio::open(&audio_subsystem, core.borrow().audio_rate())?;
    audio.set_muted(options.mute);

    let bindings = Bindings::new();
    let mut keys = 0u32;
    let mut frames = 0u64;
    let target = parsed.frames;
    let mut wanted_rewind = parsed.rewind;
    let fps = core.borrow().fps().max(1.0);
    let mut next_frame = Instant::now();
    let mut paused = false;
    let mut step = false;
    let mut redraw = false;
    let mut speed = 1u32;
    let mut muted = options.mute;
    let mut running = true;
    let mut rewinding = false;
    let mut rewind_seam: Option<u64> = None;
    let mut audio_samples: Vec<i16> = Vec::new();

    let rewind_capacity = if options.rewind_enable {
        usize::try_from(options.rewind_buffer_capacity.max(0)).unwrap_or(0)
    } else {
        0
    };
    let mut rewind = (rewind_capacity > 0).then(|| rewind::Rewind::new(rewind_capacity));
    let rewind_interval = options.rewind_buffer_interval;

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
                            &core,
                            &bindings,
                            &mut video,
                            &mut audio,
                            &mut keys,
                            &mut paused,
                            &mut step,
                            &mut speed,
                            &mut muted,
                            &mut redraw,
                            &mut rewinding,
                            &mut debugger,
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
                        &core,
                        &bindings,
                        &mut video,
                        &mut audio,
                        &mut keys,
                        &mut paused,
                        &mut step,
                        &mut speed,
                        &mut muted,
                        &mut redraw,
                        &mut rewinding,
                        &mut debugger,
                        &rom_path,
                        keycode,
                        keymod,
                        false,
                    )?;
                }
                Event::ControllerButtonDown { button, .. } => {
                    if let Some(mask) = bindings.game_button(button) {
                        keys |= mask;
                        core.borrow_mut().set_keys(keys);
                    }
                }
                Event::ControllerButtonUp { button, .. } => {
                    if let Some(mask) = bindings.game_button(button) {
                        keys &= !mask;
                        core.borrow_mut().set_keys(keys);
                    }
                }
                Event::ControllerAxisMotion { axis, value, .. } => {
                    let (clear, set) = bindings.game_axis(axis, value);
                    keys = (keys & !clear) | set;
                    core.borrow_mut().set_keys(keys);
                }
                // `SDL_CONTROLLERDEVICEADDED`/`SDL_CONTROLLERDEVICEREMOVED`, the hotplug path
                // `mSDLUpdateJoysticks` handles.
                Event::ControllerDeviceAdded { which, .. } => {
                    players.borrow_mut().device_added(which);
                }
                Event::ControllerDeviceRemoved { which, .. } => {
                    players.borrow_mut().device_removed(which);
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
                present(&mut video, &core.borrow(), true)?;
                redraw = false;
            }
            timer.delay(10);
            continue;
        }

        if let Some(rewind) = rewind.as_mut() {
            if rewinding {
                let mut machine = core.borrow_mut();
                if !rewind.restore(&mut *machine, 1) {
                    // `mTHREAD_REQ_REWIND_EMPTY`: nothing left to rewind through.
                    rewinding = false;
                }
            } else {
                if rewind.rewind_frame_counter() == 0 {
                    let mut machine = core.borrow_mut();
                    rewind.append(&mut *machine);
                    rewind.set_rewind_frame_counter(rewind_interval);
                }
                rewind.set_rewind_frame_counter(rewind.rewind_frame_counter() - 1);
            }
        }

        // The debugger drives the frame while breakpoints, watchpoints or a trace need the
        // per-instruction stepping loop; otherwise this is a plain `core->runFrame()`.
        match debugger.as_mut() {
            Some(debugger) => debugger.run_frame(&core),
            None => core.borrow_mut().run_frame(),
        }
        frames += 1;
        step = false;
        present(&mut video, &core.borrow(), paused)?;

        audio_samples.clear();
        let rate = core.borrow().audio_rate();
        core.borrow_mut().drain_audio(&mut audio_samples);
        audio.push(&audio_samples, rate);

        if let Some(limit) = target
            && frames >= limit
        {
            if let Some(frames_to_rewind) = wanted_rewind.take().filter(|count| *count > 0) {
                rewinding = true;
                rewind_seam = Some(frames_to_rewind);
            } else {
                break;
            }
        }
        if let Some(remaining) = rewind_seam.as_mut() {
            *remaining -= 1;
        }
        if rewind_seam == Some(0) {
            break;
        }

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

    let (width, height) = core.borrow().dimensions();
    if let Some(path) = parsed.screenshot.as_deref() {
        write_screenshot(&core.borrow(), Path::new(path), width, height)?;
    }
    if let Some(path) = parsed.save_state.as_deref() {
        let state = core.borrow_mut().save_state();
        std::fs::write(path, state)
            .map_err(|error| format!("could not write savestate {path}: {error}"))?;
    }

    drop(debugger);
    // The GBA GL renderer borrows the presenter's context; release it while the context is
    // still current. `Core` also drops the player sink references here.
    core.borrow_mut().disable_gl();
    drop(rewind);
    drop(players);
    drop(core);
    drop(audio);
    drop(video);
    drop(sdl);
    Ok(())
}

/// Installs the rotation source and rumble sink matching the loaded core, like `main.c`'s
/// `setPeripheral(mPERIPH_RUMBLE, ...)` and the SDL player's rotation hooks.
fn install_peripherals(
    core: &Rc<RefCell<Core>>,
    players: &Rc<RefCell<Players>>,
    config: &core_config::CoreConfig,
) {
    // `mSDLPlayerLoadConfig`: read the first joystick's `gba.input-profile.<GUID>` axes, with
    // `mSDLJoystickLoad`'s fallbacks. Without a joystick the attach-time defaults stand.
    let rotation = {
        let players = players.borrow();
        RotationConfig::from_config(
            config,
            players.profile_guid().as_deref(),
            players.num_axes(),
        )
    };
    let mut core = core.borrow_mut();
    core.set_rotation_source(Some(Box::new(Rotation::with_config(
        Rc::clone(players),
        rotation,
    ))));
    let sink = match &*core {
        Core::Gba(_) => RumbleSinkKind::Gba(Box::new(RumbleSink::new(Rc::clone(players)))),
        Core::Gb(_) => RumbleSinkKind::Gb(Box::new(GbRumbleSink::new(Rc::clone(players)))),
    };
    core.set_rumble(sink);
}

/// Which GL context the run asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlRequest {
    /// Software presentation only.
    None,
    /// Desktop OpenGL (`--gl`).
    Gl,
    /// OpenGL ES 2 (`--gles` or `MGBA_SDL_GLES`).
    Gles,
}

/// The GL request from `--gl`/`--gles` and the environment.
fn gl_request(parsed: &Parsed) -> GlRequest {
    if gles_requested(parsed) {
        GlRequest::Gles
    } else if parsed.gl {
        GlRequest::Gl
    } else {
        GlRequest::None
    }
}

/// Whether the run asks for an OpenGL ES context: `--gles`, or `MGBA_SDL_GLES` set to a truthy
/// value (`1`, `true`, `yes`, `on`, case-insensitive).
fn gles_requested(parsed: &Parsed) -> bool {
    parsed.gles
        || std::env::var("MGBA_SDL_GLES").is_ok_and(|value| {
            matches!(
                value.to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

/// Creates the presentation path, falling back to software when GL is requested but the context
/// or the GL renderer cannot be created.
fn new_video(
    video_subsystem: &sdl2::VideoSubsystem,
    core: &Rc<RefCell<Core>>,
    base: (u32, u32),
    max: (u32, u32),
    scale: u32,
    fullscreen: bool,
    request: GlRequest,
) -> Result<Video, String> {
    let request = if matches!(&*core.borrow(), Core::Gba(_)) {
        request
    } else {
        GlRequest::None
    };
    if request != GlRequest::None {
        let created = if request == GlRequest::Gles {
            Video::new_gl_es(
                video_subsystem,
                feature_cli::PROJECT_NAME,
                base,
                scale,
                fullscreen,
            )
        } else {
            Video::new_gl(
                video_subsystem,
                feature_cli::PROJECT_NAME,
                base,
                scale,
                fullscreen,
            )
        };
        match created {
            Ok(video) => {
                let context = video
                    .gl_context()
                    .expect("new_gl returned a GL video without a context");
                match core.borrow_mut().enable_gl(context) {
                    Ok(version) => {
                        eprintln!("OpenGL renderer: {version}");
                        return Ok(video);
                    }
                    Err(error) => {
                        eprintln!("OpenGL renderer unavailable ({error}); using software");
                        drop(video);
                    }
                }
            }
            Err(error) => {
                eprintln!("could not create an OpenGL context ({error}); using software");
            }
        }
    }
    Video::new(
        video_subsystem,
        feature_cli::PROJECT_NAME,
        base,
        max,
        scale,
        fullscreen,
    )
}

/// Applies `-c FILE` and every `--cheat CODE` to the loaded machine.
fn apply_cheats(core: &Rc<RefCell<Core>>, parsed: &Parsed) -> Result<(), String> {
    let mut codes = parsed.cheats.clone();
    if let Some(path) = parsed.arguments.cheats_file.as_deref() {
        let text = std::fs::read_to_string(path)
            .map_err(|error| format!("could not read cheats {path}: {error}"))?;
        codes.extend(cheats::parse_file(&text));
    }
    let mut core = core.borrow_mut();
    for code in codes {
        core.cheat_set(true, &code);
    }
    Ok(())
}

fn present(video: &mut Video, core: &Core, paused: bool) -> Result<(), String> {
    if let Some(frame) = core.gl_frame() {
        return video.present_gl(frame, paused);
    }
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
    core: &Rc<RefCell<Core>>,
    bindings: &Bindings,
    video: &mut Video,
    audio: &mut Audio,
    keys: &mut u32,
    paused: &mut bool,
    step: &mut bool,
    speed: &mut u32,
    muted: &mut bool,
    redraw: &mut bool,
    rewinding: &mut bool,
    debugger: &mut Option<Debugger>,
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
            core.borrow_mut().set_keys(*keys);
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
            core.borrow_mut().reset();
            audio.clear();
        }
        KeyAction::ToggleFullscreen => video.toggle_fullscreen(),
        KeyAction::SaveState(slot) => {
            let path = state_path(rom, slot);
            let state = core.borrow_mut().save_state();
            std::fs::write(&path, state)
                .map_err(|error| format!("could not write {}: {error}", path.display()))?;
        }
        KeyAction::LoadState(slot) => {
            let path = state_path(rom, slot);
            if let Ok(state) = std::fs::read(&path)
                && core.borrow_mut().load_state(&state)
            {
                audio.clear();
            }
        }
        KeyAction::Screenshot => {
            let path = default_screenshot_path(rom);
            let (width, height) = core.borrow().dimensions();
            write_screenshot(&core.borrow(), &path, width, height)?;
        }
        KeyAction::ToggleMute => {
            *muted = !*muted;
            core.borrow_mut().set_mute(*muted);
            audio.set_muted(*muted);
        }
        KeyAction::SpeedUp => *speed = (*speed * 2).min(8),
        KeyAction::SpeedDown => *speed /= 2,
        KeyAction::SpeedReset => *speed = 1,
        KeyAction::AudioHold(hold) => audio.set_hold(hold),
        // `SDLK_BACKQUOTE`: `mCoreThreadSetRewinding(event->type == SDL_KEYDOWN)`.
        KeyAction::Rewind(hold) => *rewinding = hold,
        // `SDLK_F11`: enter the command-line debugger on the running core.
        KeyAction::Debugger => {
            if let Some(debugger) = debugger.as_mut() {
                debugger::enter(debugger);
            }
        }
    }
    Ok(())
}
