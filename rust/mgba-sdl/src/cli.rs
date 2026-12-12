//! Command-line handling: the ported `mArguments` parser plus the frontend's test seam.
//!
//! `feature_cli::commandline::parse` accepts exactly the options the C SDL `main.c` accepts
//! (`-b`, `-c`, `-C`, `-t`, `-p`, `-s`, `-l`, `-h`, `--version`, `-1`..`-8`, `-f`, `--scale`).
//! The extra frontend options are peeled off first because they are not part of mGBA's parser:
//!
//! * `--frames N` — run exactly `N` frames, then write the requested outputs and exit. This is a
//!   deterministic test seam: with it the loop never waits for wall-clock frame pacing.
//! * `--screenshot PATH` — write the visible frame at exit (after `--frames`, or on quit).
//! * `--save-state PATH` — write a savestate at exit.
//! * `--cheat CODE` — add one cheat code (repeatable), in addition to `-c FILE`.
//! * `--gl` / `--gles` — select the OpenGL path; `--gles` also asks SDL for an ES 2 profile.

use core_config::CoreConfig;
use feature_cli::commandline::{
    Arguments, Features, GraphicsOpts, GraphicsSubParser, parse, usage,
};

/// Text appended to `usage()` for the frontend-only options.
pub const EXTRA_USAGE: &str = "Frontend options:\n  \
    --frames N                 Run N frames, then exit (deterministic test seam)\n  \
    --rewind N                 After --frames, hold rewind for N frames (test seam)\n  \
    --gl                       Use the OpenGL renderer when a context can be created\n  \
    --gles                     Request an OpenGL ES 2 profile with --gl (also MGBA_SDL_GLES)\n  \
    --screenshot PATH          Write the final frame as a PNG\n  \
    --save-state PATH          Write a savestate when the run ends\n  \
    --cheat CODE               Add a cheat code (repeatable)";

/// The parsed command line.
pub struct Parsed {
    /// `struct mArguments` as the ported parser produced it.
    pub arguments: Arguments,
    /// `struct mGraphicsOpts`.
    pub graphics: GraphicsOpts,
    /// `--frames N`; `None` runs until quit.
    pub frames: Option<u64>,
    /// `--rewind N`: frames to rewind through after `--frames`.
    pub rewind: Option<u64>,
    /// `--gl`: select the OpenGL renderer when a context can be created.
    pub gl: bool,
    /// `--gles`: ask SDL for an OpenGL ES 2 context (implies `--gl`).
    pub gles: bool,
    /// `--screenshot PATH`.
    pub screenshot: Option<String>,
    /// `--save-state PATH`.
    pub save_state: Option<String>,
    /// `--cheat CODE`.
    pub cheats: Vec<String>,
}

impl Parsed {
    /// Builds the frontend configuration the way `main.c` does:
    /// `mCoreInitConfig` + `mArgumentsApply` + `mCoreConfigMap`.
    #[must_use]
    pub fn config(&self) -> (CoreConfig, crate::Options) {
        let mut config = CoreConfig::new(Some("sdl"));
        config.load_defaults(&core_config::CoreOptions {
            use_bios: true,
            audio_buffers: 1024,
            volume: 0x100,
            rewind_enable: true,
            rewind_buffer_capacity: 600,
            rewind_buffer_interval: 1,
            ..core_config::CoreOptions::default()
        });
        let mut graphics = GraphicsSubParser {
            opts: self.graphics,
        };
        let mut subparsers: [&mut dyn feature_cli::commandline::SubParser; 1] = [&mut graphics];
        self.arguments.apply(&mut subparsers, &mut config);

        let mut mapped = core_config::CoreOptions::default();
        config.map(&mut mapped);
        let gb_model = config
            .get_value("gb.model")
            .or_else(|| config.get_value("cgb.model"))
            .and_then(crate::gb_model_name)
            .map(str::to_owned);
        let options = crate::Options {
            bios: self.arguments.bios.clone().or(mapped.bios.clone()),
            use_bios: mapped.use_bios,
            skip_bios: mapped.skip_bios,
            gb_model,
            sgb_borders: config.get_bool_value("sgb.borders").unwrap_or(true),
            volume: mapped.volume,
            mute: mapped.mute,
            frameskip: mapped.frameskip.max(0),
            overrides: self.arguments.config_overrides.clone(),
            rewind_enable: mapped.rewind_enable,
            rewind_buffer_capacity: mapped.rewind_buffer_capacity,
            rewind_buffer_interval: mapped.rewind_buffer_interval,
        };
        (config, options)
    }
}

/// Splits the frontend-only options out of `argv` (whose first element is the program name).
fn peel_extras(argv: &[String]) -> Result<(Vec<String>, ParsedExtras), String> {
    let mut remaining = Vec::with_capacity(argv.len());
    let mut extras = ParsedExtras::default();
    remaining.push(argv.first().cloned().unwrap_or_default());
    let mut index = 1;
    let mut options_ended = false;
    while index < argv.len() {
        let argument = &argv[index];
        if options_ended {
            remaining.push(argument.clone());
            index += 1;
            continue;
        }
        if argument == "--" {
            remaining.push(argument.clone());
            options_ended = true;
            index += 1;
            continue;
        }
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value.to_owned())),
            _ => (argument.as_str(), None),
        };
        if name == "--gl" && inline.is_none() {
            extras.gl = true;
            index += 1;
            continue;
        }
        if name == "--gles" && inline.is_none() {
            extras.gles = true;
            index += 1;
            continue;
        }
        let value = match name {
            "--frames" | "--rewind" | "--screenshot" | "--save-state" | "--cheat" => {
                if let Some(value) = inline {
                    value
                } else {
                    let value = argv
                        .get(index + 1)
                        .ok_or_else(|| format!("{name} needs a value"))?;
                    index += 1;
                    value.clone()
                }
            }
            _ => {
                remaining.push(argument.clone());
                index += 1;
                continue;
            }
        };
        match name {
            "--frames" => {
                extras.frames =
                    Some(value.parse().map_err(|_| {
                        format!("--frames needs a non-negative number, got {value}")
                    })?);
            }
            "--rewind" => {
                extras.rewind =
                    Some(value.parse().map_err(|_| {
                        format!("--rewind needs a non-negative number, got {value}")
                    })?);
            }
            "--screenshot" => extras.screenshot = Some(value),
            "--save-state" => extras.save_state = Some(value),
            "--cheat" => extras.cheats.push(value),
            _ => unreachable!("filtered above"),
        }
        index += 1;
    }
    Ok((remaining, extras))
}

#[derive(Default)]
struct ParsedExtras {
    frames: Option<u64>,
    rewind: Option<u64>,
    gl: bool,
    gles: bool,
    screenshot: Option<String>,
    save_state: Option<String>,
    cheats: Vec<String>,
}

/// Parses `argv` (including the program name).
pub fn parse_args(argv: &[String]) -> Result<Parsed, String> {
    let (remaining, extras) = peel_extras(argv)?;
    let entries: Vec<&str> = remaining.iter().map(String::as_str).collect();
    let mut graphics = GraphicsSubParser::new();
    let features = Features {
        editline: true,
        ..Features::default()
    };
    let outcome = parse(&entries, &mut [&mut graphics], features);
    for line in outcome.diagnostics.lines() {
        eprintln!("{line}");
    }
    let Some(arguments) = outcome.arguments else {
        return Err(match outcome.failure {
            Some(failure) => failure.to_string(),
            None => "invalid arguments".to_owned(),
        });
    };
    Ok(Parsed {
        arguments,
        graphics: graphics.opts,
        frames: extras.frames,
        rewind: extras.rewind,
        gl: extras.gl || extras.gles,
        gles: extras.gles,
        screenshot: extras.screenshot,
        save_state: extras.save_state,
        cheats: extras.cheats,
    })
}

/// The full usage text, including the frontend-only options.
#[must_use]
pub fn usage_text(program: &str) -> String {
    let subparser = GraphicsSubParser::new();
    usage(
        program,
        None,
        Some(EXTRA_USAGE),
        &[&subparser],
        Features {
            editline: true,
            ..Features::default()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(values: &[&str]) -> Result<Parsed, String> {
        let argv: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        parse_args(&argv)
    }

    #[test]
    fn rom_and_graphics_options_are_ported() {
        let parsed = parse(&[
            "mgba-sdl",
            "-3",
            "-f",
            "-b",
            "bios.bin",
            "-t",
            "state.ss1",
            "game.gba",
        ])
        .expect("parsed");
        assert_eq!(parsed.arguments.fname.as_deref(), Some("game.gba"));
        assert_eq!(parsed.arguments.bios.as_deref(), Some("bios.bin"));
        assert_eq!(parsed.arguments.savestate.as_deref(), Some("state.ss1"));
        assert_eq!(parsed.graphics.multiplier, 3);
        assert!(parsed.graphics.fullscreen);
        assert_eq!(parsed.frames, None);
    }

    #[test]
    fn long_scale_and_config_overrides() {
        let parsed = parse(&[
            "mgba-sdl",
            "--scale",
            "5",
            "-C",
            "gb.model=DMG",
            "--config",
            "volume=128",
            "game.gb",
        ])
        .expect("parsed");
        assert_eq!(parsed.graphics.multiplier, 5);
        assert_eq!(
            parsed.arguments.config_overrides,
            vec![
                ("gb.model".to_owned(), "DMG".to_owned()),
                ("volume".to_owned(), "128".to_owned())
            ]
        );
    }

    #[test]
    fn test_seam_options_are_peeled() {
        let parsed = parse(&[
            "mgba-sdl",
            "--frames",
            "11",
            "--screenshot",
            "out.png",
            "--frames=12",
            "--save-state",
            "run.ss",
            "--cheat",
            "82000000 0001",
            "--gles",
            "game.gba",
        ])
        .expect("parsed");
        assert_eq!(parsed.frames, Some(12));
        assert!(parsed.gles);
        assert!(parsed.gl, "--gles selects the GL path");
        assert_eq!(parsed.screenshot.as_deref(), Some("out.png"));
        assert_eq!(parsed.save_state.as_deref(), Some("run.ss"));
        assert_eq!(parsed.cheats, vec!["82000000 0001".to_owned()]);
        assert_eq!(parsed.arguments.fname.as_deref(), Some("game.gba"));
    }

    #[test]
    fn missing_values_and_unknown_options_fail() {
        assert!(parse(&["mgba-sdl", "--frames"]).is_err());
        assert!(parse(&["mgba-sdl", "--frames", "many", "game.gba"]).is_err());
        assert!(parse(&["mgba-sdl", "--bogus", "game.gba"]).is_err());
        assert!(parse(&["mgba-sdl", "-Z", "game.gba"]).is_err());
    }

    #[test]
    fn help_and_version_are_reported_without_a_rom() {
        let help = parse(&["mgba-sdl", "--help"]).expect("help");
        assert!(help.arguments.show_help);
        assert_eq!(help.arguments.fname, None);
        let version = parse(&["mgba-sdl", "--version"]).expect("version");
        assert!(version.arguments.show_version);
    }

    #[test]
    fn config_builds_runner_options() {
        let parsed = parse(&[
            "mgba-sdl",
            "-b",
            "bios.bin",
            "-C",
            "mute=1",
            "-C",
            "gb.model=CGB",
            "game.gb",
        ])
        .expect("parsed");
        let (_, options) = parsed.config();
        assert_eq!(options.bios.as_deref(), Some("bios.bin"));
        assert!(options.use_bios);
        assert!(options.mute);
        assert_eq!(options.gb_model.as_deref(), Some("CGB"));
    }

    #[test]
    fn default_options_use_the_bios_and_volume() {
        let parsed = parse(&["mgba-sdl", "game.gba"]).expect("parsed");
        let (_, options) = parsed.config();
        assert!(options.use_bios);
        assert_eq!(options.volume, 0x100);
        assert!(!options.mute);
        assert_eq!(options.frameskip, 0);
    }
}
