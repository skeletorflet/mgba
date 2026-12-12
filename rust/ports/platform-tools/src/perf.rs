//! Port of `src/platform/test/perf-main.c`.
//!
//! [`run`] reproduces the benchmark frontend: generic options plus `-D`/`-F`/`-L`/`-N`/`-P`/
//! `-S`/`-T`, the per-core setup order, the frame-count vs in-game-seconds limit, the
//! once-a-second progress line and the final report (human or CSV). Emulation is reached
//! through [`PerfCore`].
//!
//! Seams:
//! - `mCoreFind` is the caller's factory.
//! - `signal(SIGINT, ...)` becomes [`Host::interrupted`] plus the run loop's `_dispatchExiting`
//!   check.
//! - `gettimeofday` is [`Host::clock`].
//! - `mCoreConfigLoad` (reading the user's `config.ini`) and logger installation are the
//!   core's business in [`PerfCore::configure`]; the driver builds the same [`CoreConfig`] the
//!   C code hands over, including the `threadedVideo` override, `audioSync`/`videoSync =
//!   false`, the command line overrides and `idleOptimization=detect`.
//! - The TCP server (`-D`) is implemented with `std::net`. It keeps the C protocol: port 7216,
//!   one path per newline, the CSV header sent on connect, and only the per-run report sent
//!   back.
//! - The C frontend ignores `mCoreLoadFile`'s result here; the port does too.

use std::io::{Read, Write};
use std::net::TcpListener;

use core_config::{CoreConfig, CoreOptions};
use feature_cli::commandline::{Arguments, Features, SubParser, parse, usage, version};

use crate::format::format_g;
use crate::host::{Clock, Host};
use crate::numbers::strtoul10;

/// `PERF_OPTIONS`.
pub const PERF_OPTIONS: &str = "DF:L:NPS:T";

/// `PERF_USAGE`.
pub const PERF_USAGE: &str = "Benchmark options:\n  \
    -F FRAMES        Run for the specified number of FRAMES before exiting\n  \
    -N               Disable video rendering entirely\n  \
    -T               Use threaded video rendering\n  \
    -P               CSV output, useful for parsing\n  \
    -S SEC           Run for SEC in-game seconds before exiting\n  \
    -L FILE          Load a savestate when starting the test\n  \
    -D               Act as a server";

/// The software renderer's buffer width handed to `setVideoBuffer`.
pub const VIDEO_WIDTH: usize = 256;

/// `malloc(256 * 256 * 4)`.
pub const VIDEO_BUFFER_LEN: usize = VIDEO_WIDTH * VIDEO_WIDTH * 4;

/// The port `-D` listens on (`SocketOpenTCP(7216, NULL)`).
pub const DEFAULT_SERVER_PORT: u16 = 7216;

/// `PATH_MAX` in the C frontend's receive buffer.
const SERVER_PATH_MAX: usize = 260;

/// `struct PerfOpts`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PerfOptions {
    /// `-N`.
    pub no_video: bool,
    /// `-T`.
    pub threaded_video: bool,
    /// `-P`.
    pub csv: bool,
    /// `-S`, in-game seconds.
    pub duration: u32,
    /// `-F`, frames.
    pub frames: u32,
    /// `-L`.
    pub savestate: Option<String>,
    /// `-D`.
    pub server: bool,
}

impl SubParser for PerfOptions {
    fn usage(&self) -> Option<&str> {
        Some(PERF_USAGE)
    }

    fn extra_options(&self) -> &str {
        PERF_OPTIONS
    }

    fn parse(&mut self, option: char, arg: Option<&str>) -> bool {
        match option {
            'D' => {
                self.server = true;
                true
            }
            'F' => {
                let (value, errno_clear) = strtoul10(arg.unwrap_or_default());
                self.frames = value as u32;
                errno_clear
            }
            'N' => {
                self.no_video = true;
                true
            }
            'P' => {
                self.csv = true;
                true
            }
            'S' => {
                let (value, errno_clear) = strtoul10(arg.unwrap_or_default());
                self.duration = value as u32;
                errno_clear
            }
            'T' => {
                self.threaded_video = true;
                true
            }
            'L' => {
                self.savestate = Some(arg.unwrap_or_default().to_owned());
                true
            }
            _ => false,
        }
    }
}

/// The `system` and `code` fields `getGameInfo` reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GameInfo {
    /// `info.system`.
    pub system: String,
    /// `info.code`.
    pub code: String,
}

/// The `mCore` members `perf-main.c` uses.
pub trait PerfCore {
    /// `core->init`.
    fn init(&mut self);
    /// `core->setVideoBuffer(core, buffer, 256)`. The core owns the buffer.
    fn set_video_buffer(&mut self, buffer: Vec<u8>);
    /// `mCoreLoadFile`. The C frontend ignores the result.
    fn load_rom(&mut self, path: &str);
    /// `mCoreConfigInit`/`Load`, the option mapping and `mCoreLoadConfig`.
    fn configure(&mut self, config: &CoreConfig);
    /// `core->reset`.
    fn reset(&mut self);
    /// `mCoreLoadStateNamed`.
    fn load_savestate(&mut self, path: &str) -> bool;
    /// `core->getGameInfo`.
    fn game_info(&self) -> GameInfo;
    /// `core->runFrame`.
    fn run_frame(&mut self);
    /// `mCoreConfigFreeOpts`, `mCoreConfigDeinit`, `core->deinit`.
    fn deinit(&mut self);
}

/// `_mPerfRunloop`.
///
/// `frames` starts as the limit (`-F`, or `-S` seconds times 60): a positive limit stops after
/// that many frames, zero or negative runs until interrupted. On return `frames` holds the
/// number of frames actually run.
pub fn run_loop(
    core: &mut dyn PerfCore,
    frames: &mut i32,
    quiet: bool,
    out: &mut dyn Write,
    clock: &dyn Clock,
    interrupted: &dyn Fn() -> bool,
) {
    let mut last_echo = clock.now_micros();
    let duration = *frames;
    *frames = 0;
    let mut last_frames: i32 = 0;
    while !interrupted() {
        core.run_frame();
        *frames += 1;
        last_frames += 1;
        if !quiet {
            let current = clock.now_micros();
            let time_diff = current.saturating_sub(last_echo) / 1000;
            if time_diff >= 1000 {
                let seconds = time_diff as f32 / 1000.0;
                let fps = last_frames as f32 / seconds;
                let ratio = last_frames as f32 / (60.0 * seconds);
                let _ = write!(
                    out,
                    "\x1b[2K\rCurrent FPS: {} ({}x)",
                    format_g(f64::from(fps), 6),
                    format_g(f64::from(ratio), 6),
                );
                let _ = out.flush();
                last_echo = current;
                last_frames = 0;
            }
        }
        if duration > 0 && *frames == duration {
            break;
        }
    }
    if !quiet {
        let _ = write!(out, "\x1b[2K\r");
    }
}

/// Writes the final report (`_mPerfRunCore`'s tail).
pub fn write_report(
    out: &mut dyn Write,
    frames: i32,
    duration: u64,
    info: &GameInfo,
    options: &PerfOptions,
) {
    if options.csv {
        let renderer = if options.no_video {
            "none"
        } else if options.threaded_video {
            "threaded-software"
        } else {
            "software"
        };
        let _ = writeln!(
            out,
            "{}-{},{frames},{duration},{renderer}",
            info.system, info.code
        );
    } else {
        let scaled_frames = frames as f32 * 1_000_000.0;
        let fps = scaled_frames / duration as f32;
        let ratio = scaled_frames / (duration as f32 * 60.0);
        let _ = writeln!(
            out,
            "{frames} frames in {duration} microseconds: {} fps ({}x)",
            format_g(f64::from(fps), 6),
            format_g(f64::from(ratio), 6),
        );
    }
}

fn configure_core(core: &mut dyn PerfCore, options: &PerfOptions, arguments: &Arguments) {
    let mut config = CoreConfig::new(Some("perf"));
    config.set_override_int_value("threadedVideo", i32::from(options.threaded_video));
    let mut core_options = CoreOptions::default();
    config.map(&mut core_options);
    core_options.audio_sync = false;
    core_options.video_sync = false;
    let mut no_subparsers: [&mut dyn SubParser; 0] = [];
    arguments.apply(&mut no_subparsers, &mut config);
    config.load_defaults(&core_options);
    config.set_default_value("idleOptimization", Some("detect"));
    core.configure(&config);
}

/// `_mPerfRunCore`: returns false only when no core handles `fname`.
fn run_core_with_report(
    fname: &str,
    options: &PerfOptions,
    arguments: &Arguments,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn PerfCore>>,
    clock: &dyn Clock,
    interrupted: &dyn Fn() -> bool,
    report: &mut dyn FnMut(&str),
) -> bool {
    let Some(mut core) = find_core(fname) else {
        return false;
    };

    core.init();
    if !options.no_video {
        core.set_video_buffer(vec![0; VIDEO_BUFFER_LEN]);
    }
    core.load_rom(fname);
    configure_core(&mut *core, options, arguments);
    core.reset();
    if let Some(path) = &options.savestate {
        let _ = core.load_savestate(path);
    }

    let info = core.game_info();
    let mut frames = options.frames as i32;
    if frames == 0 {
        frames = options.duration.wrapping_mul(60) as i32;
    }
    let start = clock.now_micros();
    run_loop(
        &mut *core,
        &mut frames,
        options.csv,
        &mut TextSink(&mut *report),
        clock,
        interrupted,
    );
    let end = clock.now_micros();
    let duration = end.wrapping_sub(start);

    core.deinit();

    let mut buffer = Vec::new();
    write_report(&mut buffer, frames, duration, &info, options);
    report(&String::from_utf8_lossy(&buffer));
    true
}

/// Adapts the report callback to the writer the run loop wants.
struct TextSink<'a>(&'a mut dyn FnMut(&str));

impl Write for TextSink<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        (self.0)(&String::from_utf8_lossy(data));
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// [`run_core_with_report`] writing to a stream, the non-server path.
pub fn run_core(
    fname: &str,
    options: &PerfOptions,
    arguments: &Arguments,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn PerfCore>>,
    host: Host<'_>,
) -> bool {
    let Host {
        out,
        err: _,
        clock,
        interrupted,
    } = host;
    run_core_with_report(
        fname,
        options,
        arguments,
        find_core,
        clock,
        interrupted,
        &mut |text| {
            let _ = out.write_all(text.as_bytes());
        },
    )
}

/// `_mPerfRunServer`: accept one client, run each newline-delimited path.
///
/// Returns false when the port cannot be bound or the client cannot be accepted; a core that
/// fails to load ends the loop but still counts as a successful server run, like the C code.
pub fn run_server(
    port: u16,
    options: &PerfOptions,
    arguments: &Arguments,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn PerfCore>>,
    host: Host<'_>,
) -> bool {
    let Host {
        out,
        err: _,
        clock,
        interrupted,
    } = host;
    let Ok(listener) = TcpListener::bind(("0.0.0.0", port)) else {
        return false;
    };
    let Ok((mut stream, _)) = listener.accept() else {
        return false;
    };

    if options.csv {
        let header = b"game_code,frames,duration,renderer\n";
        let _ = stream.write_all(header);
    }

    let mut path = [0u8; SERVER_PATH_MAX];
    while let Ok(read) = stream.read(&mut path[..SERVER_PATH_MAX - 1]) {
        if read == 0 {
            break;
        }
        let chunk = &path[..read];
        let name = match chunk.iter().position(|&byte| byte == b'\n') {
            Some(0) => break,
            Some(end) => &chunk[..end],
            None => chunk,
        };
        let name = String::from_utf8_lossy(name);

        let mut report = |text: &str| {
            if options.csv {
                let _ = stream.write_all(text.as_bytes());
            }
            let _ = out.write_all(text.as_bytes());
        };
        if !run_core_with_report(
            &name,
            options,
            arguments,
            find_core,
            clock,
            interrupted,
            &mut report,
        ) {
            break;
        }
    }
    true
}

/// Port of `main`.
///
/// Returns `didFail`: 0 for a completed run, 1 for an argument/usage failure or a missing core.
pub fn run(
    argv: &[String],
    features: Features,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn PerfCore>>,
    host: Host<'_>,
) -> i32 {
    let Host {
        out,
        err,
        clock,
        interrupted,
    } = host;
    let arg0 = argv.first().map_or("", String::as_str);
    let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();

    let mut options = PerfOptions::default();
    let mut outcome = {
        let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
        parse(&argv_refs, &mut subparsers, features)
    };
    let _ = err.write_all(outcome.diagnostics.as_bytes());

    let parsed_outcome = outcome.arguments.is_some();
    let arguments = outcome.arguments.take().unwrap_or_default();
    let parsed = parsed_outcome && (arguments.fname.is_some() || options.server);
    if !parsed || arguments.show_help {
        let text = usage(arg0, None, None, &[&options], features);
        let _ = out.write_all(text.as_bytes());
        return i32::from(!parsed);
    }

    if arguments.show_version {
        let text = version(arg0);
        let _ = out.write_all(text.as_bytes());
        return 0;
    }

    if options.csv {
        let _ = out.write_all(b"game_code,frames,duration,renderer\n");
    }

    if options.server {
        let host = Host::new(&mut *out, &mut *err, clock, interrupted);
        return i32::from(!run_server(
            DEFAULT_SERVER_PORT,
            &options,
            &arguments,
            find_core,
            host,
        ));
    }

    let Some(fname) = arguments.fname.clone() else {
        return 1;
    };
    let host = Host::new(&mut *out, &mut *err, clock, interrupted);
    i32::from(!run_core(&fname, &options, &arguments, find_core, host))
}
