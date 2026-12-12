//! Port of `src/platform/test/fuzz-main.c`.
//!
//! [`run`] reproduces the fuzzing frontend: generic options plus `-F` (frames), `-M` (memory
//! access log), `-N` (no video), `-O`/`-V` (savestate overlay) and the loaded-savestate option
//! inherited from the generic parser. Emulation is reached through [`FuzzCore`].
//!
//! Seams:
//! - `mCoreFind` is the caller's factory; `signal(SIGINT, ...)` becomes [`Host::interrupted`].
//! - `ENABLE_DEBUGGERS`/`ENABLE_VFS` behavior lives in the core: the access-log attach is a
//!   trait hook (ignored by default implementations is not acceptable for a real core, but the
//!   driver has no failure path for it, matching the C code), and file loads are a no-op by
//!   default.
//! - Savestates are read with `std::fs` instead of `VFileOpen` and handed to the core as bytes;
//!   the overlay splice reproduces `VFileMemChunk`'s seek-then-write behavior.
//! - The run loop clears the core's audio buffer after every frame, like
//!   `mAudioBufferClear(core->getAudioBuffer(core))`.
//! - `__AFL_HAVE_MANUAL_CONTROL`/`__AFL_INIT()` has no Rust equivalent; a fuzzing host starts
//!   the driver directly.

use std::fs;

use core_config::CoreConfig;
use feature_cli::commandline::{Arguments, Features, SubParser, parse, usage, version};

use crate::Platform;
use crate::host::Host;
use crate::numbers::strtoul10;
use crate::perf::VIDEO_BUFFER_LEN;

/// `FUZZ_OPTIONS`.
pub const FUZZ_OPTIONS: &str = "F:M:NO:S:V:";

/// `FUZZ_USAGE`, including its trailing newline (the C macro leaves one, and `puts` adds
/// another).
pub const FUZZ_USAGE: &str = "Additional options:\n  \
    -F FRAMES        Run for the specified number of FRAMES before exiting\n  \
    -N               Disable video rendering entirely\n  \
    -O OFFSET        Offset to apply savestate overlay\n  \
    -V FILE          Overlay a second savestate over the loaded savestate\n  \
    -M FILE          Attach a memory access log file\n";

/// `struct FuzzOpts`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FuzzOptions {
    /// `-N`.
    pub no_video: bool,
    /// `-F`, zero means one frame.
    pub frames: i32,
    /// `-O`.
    pub overlay_offset: usize,
    /// `-V`.
    pub ss_overlay: Option<String>,
    /// `-M`.
    pub access_log: Option<String>,
}

impl SubParser for FuzzOptions {
    fn usage(&self) -> Option<&str> {
        Some(FUZZ_USAGE)
    }

    fn extra_options(&self) -> &str {
        FUZZ_OPTIONS
    }

    fn parse(&mut self, option: char, arg: Option<&str>) -> bool {
        match option {
            'F' => {
                let (value, errno_clear) = strtoul10(arg.unwrap_or_default());
                self.frames = value as u32 as i32;
                errno_clear
            }
            'M' => {
                self.access_log = Some(arg.unwrap_or_default().to_owned());
                true
            }
            'N' => {
                self.no_video = true;
                true
            }
            'O' => {
                let (value, errno_clear) = strtoul10(arg.unwrap_or_default());
                self.overlay_offset = value as usize;
                errno_clear
            }
            'V' => {
                self.ss_overlay = Some(arg.unwrap_or_default().to_owned());
                true
            }
            // `S:` is in the option string but `_parseFuzzOpts` has no case for it, so the
            // C parser rejects `-S`.
            _ => false,
        }
    }
}

/// Overlays `overlay` on `state` at `offset`, reproducing `VFileMemChunk`'s expanding write:
/// seeking past the end zero-fills the gap, writes extend the state, and a zero-length overlay
/// still performs the seek.
#[must_use]
pub fn overlay_savestate(state: &[u8], offset: usize, overlay: &[u8]) -> Vec<u8> {
    let mut result = state.to_vec();
    let end = offset.saturating_add(overlay.len());
    if offset > result.len() {
        result.resize(offset, 0);
    }
    if end > result.len() {
        result.resize(end, 0);
    }
    if !overlay.is_empty() {
        result[offset..end].copy_from_slice(overlay);
    }
    result
}

/// The `mCore` members `fuzz-main.c` uses.
pub trait FuzzCore {
    /// `core->init`.
    fn init(&mut self);
    /// `mCoreInitConfig` + `mArgumentsApply` + `mCoreLoadConfig`-equivalent setup.
    fn configure(&mut self, config: &CoreConfig);
    /// `core->setVideoBuffer(core, buffer, 256)`. The core owns the buffer.
    fn set_video_buffer(&mut self, buffer: Vec<u8>);
    /// `core->platform`.
    fn platform(&self) -> Platform;
    /// `((struct GBA*) core->board)->hardCrash = false`.
    fn set_hard_crash(&mut self, hard_crash: bool);
    /// `mCoreLoadFile`.
    fn load_rom(&mut self, path: &str) -> bool;
    /// `core->reset`.
    fn reset(&mut self);
    /// `core->stateSize`.
    fn state_size(&self) -> usize;
    /// `mDebuggerAccessLoggerOpen` + `Start`. Return value is not observed by the C driver.
    fn attach_access_log(&mut self, path: &str) -> bool;
    /// `mDebuggerAccessLoggerDeinit` + `mDebuggerDeinit`.
    fn detach_access_log(&mut self) {}
    /// `mArgumentsApplyFileLoads`; no-op without `ENABLE_VFS`.
    fn apply_file_loads(&mut self, _arguments: &Arguments) {}
    /// `mCoreLoadStateNamed(core, state, SAVESTATE_ALL)`.
    fn load_savestate(&mut self, state: &[u8]) -> bool;
    /// `core->runFrame`.
    fn run_frame(&mut self);
    /// `mAudioBufferClear(core->getAudioBuffer(core))`.
    fn clear_audio(&mut self);
    /// `core->unloadROM`.
    fn unload_rom(&mut self);
    /// `mCoreConfigDeinit` + `core->deinit`.
    fn deinit(&mut self);
}

/// `_fuzzRunloop`: the C `do`/`while` runs at least one frame, even for `-F 0`.
pub fn run_loop(core: &mut dyn FuzzCore, frames: i32, interrupted: &dyn Fn() -> bool) {
    let mut frames = frames;
    loop {
        core.run_frame();
        frames = frames.wrapping_sub(1);
        core.clear_audio();
        if !(frames > 0 && !interrupted()) {
            break;
        }
    }
}

/// Port of `main`.
///
/// Returns the C process status: 0 after a completed run, 1 for an argument/usage failure, a
/// missing core or a ROM that fails to load.
pub fn run(
    argv: &[String],
    features: Features,
    find_core: &mut dyn FnMut(&str) -> Option<Box<dyn FuzzCore>>,
    host: Host<'_>,
) -> i32 {
    let Host {
        out,
        err,
        clock: _,
        interrupted,
    } = host;
    let arg0 = argv.first().map_or("", String::as_str);
    let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();

    let mut options = FuzzOptions::default();
    let mut outcome = {
        let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
        parse(&argv_refs, &mut subparsers, features)
    };
    let _ = err.write_all(outcome.diagnostics.as_bytes());

    let parsed_outcome = outcome.arguments.is_some();
    let arguments = outcome.arguments.take().unwrap_or_default();
    let parsed = parsed_outcome && arguments.fname.is_some();
    if !parsed || arguments.show_help {
        let text = usage(arg0, None, None, &[&options], features);
        let _ = out.write_all(text.as_bytes());
        return if parsed { 0 } else { 1 };
    }

    if arguments.show_version {
        let text = version(arg0);
        let _ = out.write_all(text.as_bytes());
        return 0;
    }

    let fname = arguments.fname.clone().expect("parsed implies a file name");
    let Some(mut core) = find_core(&fname) else {
        return 1;
    };

    core.init();
    let mut config = CoreConfig::new(Some("fuzz"));
    let mut no_subparsers: [&mut dyn SubParser; 0] = [];
    arguments.apply(&mut no_subparsers, &mut config);
    config.set_default_value("idleOptimization", Some("remove"));
    core.configure(&config);

    if !options.no_video {
        core.set_video_buffer(vec![0; VIDEO_BUFFER_LEN]);
    }

    if core.platform() == Platform::Gba {
        core.set_hard_crash(false);
    }

    if !core.load_rom(&fname) {
        core.deinit();
        return 1;
    }

    let savestate = arguments
        .savestate
        .as_ref()
        .and_then(|path| fs::read(path).ok());
    let mut overlay = None;
    if let Some(path) = &options.ss_overlay
        && options.overlay_offset <= core.state_size()
    {
        overlay = fs::read(path).ok();
    }

    core.reset();
    let has_access_log = options.access_log.is_some();
    if let Some(path) = &options.access_log {
        let _ = core.attach_access_log(path);
    }
    core.apply_file_loads(&arguments);

    if let Some(state) = savestate {
        let state = match overlay {
            Some(overlay) => overlay_savestate(&state, options.overlay_offset, &overlay),
            None => state,
        };
        let _ = core.load_savestate(&state);
    }

    run_loop(&mut *core, options.frames, interrupted);

    if has_access_log {
        core.detach_access_log();
    }
    core.unload_rom();
    core.deinit();
    0
}
