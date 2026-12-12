//! Fuzz driver tests: option validation, overlay splicing and the frame loop with fake cores.

use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use core_config::CoreConfig;
use feature_cli::commandline::{Arguments, Features, SubParser, parse};
use platform_tools::fuzz::{FUZZ_USAGE, FuzzCore, FuzzOptions, overlay_savestate, run, run_loop};
use platform_tools::perf::VIDEO_BUFFER_LEN;
use platform_tools::{Host, Platform, SystemClock};

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn never() -> bool {
    false
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut path = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        path.push(format!(
            "mgba-platform-tools-{}-{tag}-{nanos}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("create temp dir");
        Self { path }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, bytes).expect("write temp file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    config_port: Option<String>,
    idle_optimization: Option<String>,
    loaded_rom: Option<String>,
    savestate: Option<Vec<u8>>,
    state_loads: usize,
    frames: i32,
    cleared: i32,
    video_buffer: Option<usize>,
    access_log: Option<String>,
}

struct Fake {
    platform: Platform,
    load_rom_ok: bool,
    state_size: usize,
    log: Rc<RefCell<Log>>,
}

impl Fake {
    fn new(log: &Rc<RefCell<Log>>) -> Self {
        Self {
            platform: Platform::Gba,
            load_rom_ok: true,
            state_size: 8,
            log: Rc::clone(log),
        }
    }

    fn record(&self, call: &str) {
        self.log.borrow_mut().calls.push(call.to_owned());
    }
}

impl FuzzCore for Fake {
    fn init(&mut self) {
        self.record("init");
    }

    fn configure(&mut self, config: &CoreConfig) {
        self.record("configure");
        let mut log = self.log.borrow_mut();
        log.config_port = config.port().map(str::to_owned);
        log.idle_optimization = config.get_value("idleOptimization").map(str::to_owned);
    }

    fn set_video_buffer(&mut self, buffer: Vec<u8>) {
        self.record("set_video_buffer");
        self.log.borrow_mut().video_buffer = Some(buffer.len());
    }

    fn platform(&self) -> Platform {
        self.platform
    }

    fn set_hard_crash(&mut self, hard_crash: bool) {
        self.record(if hard_crash {
            "hard_crash_on"
        } else {
            "hard_crash_off"
        });
    }

    fn load_rom(&mut self, path: &str) -> bool {
        self.record("load_rom");
        self.log.borrow_mut().loaded_rom = Some(path.to_owned());
        self.load_rom_ok
    }

    fn reset(&mut self) {
        self.record("reset");
    }

    fn state_size(&self) -> usize {
        self.record("state_size");
        self.state_size
    }

    fn attach_access_log(&mut self, path: &str) -> bool {
        self.record("attach_access_log");
        self.log.borrow_mut().access_log = Some(path.to_owned());
        true
    }

    fn detach_access_log(&mut self) {
        self.record("detach_access_log");
    }

    fn apply_file_loads(&mut self, _arguments: &Arguments) {
        self.record("apply_file_loads");
    }

    fn load_savestate(&mut self, state: &[u8]) -> bool {
        self.record("load_savestate");
        let mut log = self.log.borrow_mut();
        log.savestate = Some(state.to_vec());
        log.state_loads += 1;
        true
    }

    fn run_frame(&mut self) {
        self.log.borrow_mut().frames += 1;
    }

    fn clear_audio(&mut self) {
        self.log.borrow_mut().cleared += 1;
    }

    fn unload_rom(&mut self) {
        self.record("unload_rom");
    }

    fn deinit(&mut self) {
        self.record("deinit");
    }
}

fn drive(
    arguments: &[String],
    fake: Fake,
    interrupted: &dyn Fn() -> bool,
) -> (i32, String, Rc<RefCell<Log>>) {
    let log = Rc::clone(&fake.log);
    let mut slot = Some(Box::new(fake) as Box<dyn FuzzCore>);
    let mut find = |_path: &str| slot.take();
    let clock = SystemClock;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        arguments,
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, interrupted),
    );
    let _ = out.flush();
    (code, String::from_utf8_lossy(&out).into_owned(), log)
}

#[test]
fn parses_fuzz_options() {
    let mut options = FuzzOptions::default();
    let arguments = argv(&[
        "mgba-fuzz",
        "-F",
        "5",
        "-N",
        "-O",
        "16",
        "-V",
        "overlay.ss",
        "-M",
        "access.log",
        "rom.gba",
    ]);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(
        outcome.arguments.expect("parse succeeds").fname.as_deref(),
        Some("rom.gba")
    );
    assert_eq!(options.frames, 5);
    assert!(options.no_video);
    assert_eq!(options.overlay_offset, 16);
    assert_eq!(options.ss_overlay.as_deref(), Some("overlay.ss"));
    assert_eq!(options.access_log.as_deref(), Some("access.log"));
    assert_eq!(options.extra_options(), "F:M:NO:S:V:");
    assert_eq!(options.usage(), Some(FUZZ_USAGE));
}

#[test]
fn dash_s_is_in_the_option_string_but_rejected() {
    let mut options = FuzzOptions::default();
    let arguments = ["mgba-fuzz", "-S", "1", "rom.gba"];
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_some());
    assert!(outcome.arguments.is_none());
}

#[test]
fn overlay_splicing_matches_vfile_mem_chunk() {
    let state = [0u8, 1, 2, 3, 4, 5];
    assert_eq!(overlay_savestate(&state, 2, &[9, 8]), [0, 1, 9, 8, 4, 5]);
    assert_eq!(overlay_savestate(&state, 4, &[7]), [0, 1, 2, 3, 7, 5]);
    assert_eq!(
        overlay_savestate(&state, 6, &[7, 8]),
        [0, 1, 2, 3, 4, 5, 7, 8]
    );
    // Seeking past the end zero-fills the gap even with nothing to write.
    assert_eq!(overlay_savestate(&state, 8, &[]), [0, 1, 2, 3, 4, 5, 0, 0]);
}

#[test]
fn run_loop_runs_at_least_one_frame() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut core = Fake::new(&log);
    run_loop(&mut core, 0, &never);
    assert_eq!(log.borrow().frames, 1);
    assert_eq!(log.borrow().cleared, 1);

    let mut core = Fake::new(&log);
    run_loop(&mut core, 3, &never);
    assert_eq!(log.borrow().frames, 4);
    assert_eq!(log.borrow().cleared, 4);
}

#[test]
fn run_loop_stops_on_interruption() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut core = Fake::new(&log);
    run_loop(&mut core, 10, &|| true);
    assert_eq!(log.borrow().frames, 1);
}

#[test]
fn setup_order_and_configuration() {
    let log = Rc::new(RefCell::new(Log::default()));
    let fake = Fake::new(&log);
    let (code, _, log) = drive(&argv(&["mgba-fuzz", "-F", "2", "rom.gba"]), fake, &never);
    assert_eq!(code, 0);
    let log = log.borrow();
    assert_eq!(
        log.calls,
        [
            "init",
            "configure",
            "set_video_buffer",
            "hard_crash_off",
            "load_rom",
            "reset",
            "apply_file_loads",
            "unload_rom",
            "deinit",
        ]
    );
    assert_eq!(log.config_port.as_deref(), Some("ports.fuzz"));
    assert_eq!(log.idle_optimization.as_deref(), Some("remove"));
    assert_eq!(log.video_buffer, Some(VIDEO_BUFFER_LEN));
    assert_eq!(log.frames, 2);
    assert_eq!(log.cleared, 2);
    assert_eq!(log.loaded_rom.as_deref(), Some("rom.gba"));
}

#[test]
fn no_video_skips_the_buffer() {
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&["mgba-fuzz", "-N", "-F", "1", "rom.gba"]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    assert_eq!(log.borrow().video_buffer, None);
}

#[test]
fn gb_does_not_touch_hard_crash() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.platform = Platform::Gb;
    let (code, _, log) = drive(&argv(&["mgba-fuzz", "-F", "1", "rom.gb"]), fake, &never);
    assert_eq!(code, 0);
    assert!(
        !log.borrow()
            .calls
            .iter()
            .any(|call| call.starts_with("hard_crash"))
    );
}

#[test]
fn rom_load_failure_stops_before_reset() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.load_rom_ok = false;
    let (code, _, log) = drive(&argv(&["mgba-fuzz", "rom.gba"]), fake, &never);
    assert_eq!(code, 1);
    let log = log.borrow();
    assert_eq!(log.calls.last().map(String::as_str), Some("deinit"));
    assert!(!log.calls.contains(&"reset".to_owned()));
    assert!(!log.calls.contains(&"unload_rom".to_owned()));
}

#[test]
fn savestate_overlay_is_spliced_before_loading() {
    let temp = TempDir::new("overlay");
    let state = temp.write("state.ss", &[0, 1, 2, 3, 4, 5]);
    let overlay = temp.write("overlay.ss", &[9, 8]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&[
            "mgba-fuzz",
            "-t",
            state.to_str().expect("utf8"),
            "-V",
            overlay.to_str().expect("utf8"),
            "-O",
            "2",
            "rom.gba",
        ]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    let log = log.borrow();
    assert_eq!(
        log.savestate.as_deref(),
        Some([0, 1, 9, 8, 4, 5].as_slice())
    );
    assert_eq!(log.state_loads, 1);
}

#[test]
fn overlay_outside_state_size_is_ignored() {
    let temp = TempDir::new("outside");
    let state = temp.write("state.ss", &[0, 1, 2, 3, 4, 5]);
    let overlay = temp.write("overlay.ss", &[9, 8]);
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.state_size = 4;
    let (code, _, log) = drive(
        &argv(&[
            "mgba-fuzz",
            "-t",
            state.to_str().expect("utf8"),
            "-V",
            overlay.to_str().expect("utf8"),
            "-O",
            "5",
            "rom.gba",
        ]),
        fake,
        &never,
    );
    assert_eq!(code, 0);
    assert_eq!(
        log.borrow().savestate.as_deref(),
        Some([0, 1, 2, 3, 4, 5].as_slice())
    );
}

#[test]
fn unreadable_overlay_falls_back_to_the_plain_savestate() {
    let temp = TempDir::new("missing-overlay");
    let state = temp.write("state.ss", &[0, 1, 2, 3, 4, 5]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&[
            "mgba-fuzz",
            "-t",
            state.to_str().expect("utf8"),
            "-V",
            "does-not-exist.ss",
            "-O",
            "2",
            "rom.gba",
        ]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    assert_eq!(
        log.borrow().savestate.as_deref(),
        Some([0, 1, 2, 3, 4, 5].as_slice())
    );
}

#[test]
fn unreadable_savestate_is_skipped() {
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&["mgba-fuzz", "-t", "does-not-exist.ss", "rom.gba"]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    assert_eq!(log.borrow().state_loads, 0);
}

#[test]
fn overlay_without_a_savestate_is_ignored() {
    let temp = TempDir::new("lonely-overlay");
    let overlay = temp.write("overlay.ss", &[9, 8]);
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&[
            "mgba-fuzz",
            "-V",
            overlay.to_str().expect("utf8"),
            "rom.gba",
        ]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    assert_eq!(log.borrow().state_loads, 0);
}

#[test]
fn access_log_is_attached_and_detached() {
    let log = Rc::new(RefCell::new(Log::default()));
    let (code, _, log) = drive(
        &argv(&["mgba-fuzz", "-M", "access.log", "-F", "1", "rom.gba"]),
        Fake::new(&log),
        &never,
    );
    assert_eq!(code, 0);
    let log = log.borrow();
    assert_eq!(log.access_log.as_deref(), Some("access.log"));
    assert_eq!(
        log.calls
            .iter()
            .filter(|call| *call == "attach_access_log")
            .count(),
        1
    );
    assert_eq!(
        log.calls
            .iter()
            .filter(|call| *call == "detach_access_log")
            .count(),
        1
    );
}

#[test]
fn cli_failures_and_versions() {
    let mut slot = None;
    let mut find = |_path: &str| slot.take();

    let (code, out, _) = drive_direct(&argv(&["mgba-fuzz"]), &mut find);
    assert_eq!(code, 1);
    assert!(out.contains("usage: mgba-fuzz"));

    let (code, out, _) = drive_direct(&argv(&["mgba-fuzz", "--help", "rom.gba"]), &mut find);
    assert_eq!(code, 0);
    assert!(out.contains("usage: mgba-fuzz"));

    let (code, out, _) = drive_direct(&argv(&["mgba-fuzz", "--version", "rom.gba"]), &mut find);
    assert_eq!(code, 0);
    assert!(out.contains(feature_cli::PROJECT_VERSION));
}

fn drive_direct(
    arguments: &[String],
    find: &mut dyn FnMut(&str) -> Option<Box<dyn FuzzCore>>,
) -> (i32, String, String) {
    let clock = SystemClock;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        arguments,
        Features::default(),
        find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn missing_core_exits_one() {
    let mut find = |_path: &str| None::<Box<dyn FuzzCore>>;
    let (code, _, _) = drive_direct(&argv(&["mgba-fuzz", "rom.gba"]), &mut find);
    assert_eq!(code, 1);
}
