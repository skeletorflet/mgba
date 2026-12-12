//! Perf driver tests: option validation, run loop, reports and the TCP server, with fake cores.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::io::Read;
use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use core_config::CoreConfig;
use feature_cli::commandline::{Arguments, Features, SubParser, parse};
use platform_tools::host::Clock;
use platform_tools::perf::{
    GameInfo, PERF_USAGE, PerfCore, PerfOptions, VIDEO_BUFFER_LEN, run, run_core, run_loop,
    run_server, write_report,
};
use platform_tools::{Host, SystemClock};

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn never() -> bool {
    false
}

#[derive(Default)]
struct ScriptClock {
    values: RefCell<VecDeque<u64>>,
    last: Cell<u64>,
}

impl ScriptClock {
    fn new(values: &[u64]) -> Self {
        Self {
            values: RefCell::new(values.iter().copied().collect()),
            last: Cell::new(0),
        }
    }
}

impl Clock for ScriptClock {
    fn now_micros(&self) -> u64 {
        match self.values.borrow_mut().pop_front() {
            Some(value) => {
                self.last.set(value);
                value
            }
            None => self.last.get(),
        }
    }
}

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    config_port: Option<String>,
    threaded_video: Option<i32>,
    idle_optimization: Option<String>,
    audio_sync: Option<bool>,
    video_sync: Option<bool>,
    frameskip: Option<i32>,
    loaded_rom: Option<String>,
    savestate: Option<String>,
    frames: i32,
    video_buffer: Option<usize>,
}

struct Fake {
    log: Rc<RefCell<Log>>,
    info: GameInfo,
}

impl Fake {
    fn new(log: &Rc<RefCell<Log>>) -> Self {
        Self {
            log: Rc::clone(log),
            info: GameInfo {
                system: "gba".to_owned(),
                code: "TEST".to_owned(),
            },
        }
    }

    fn record(&self, call: &str) {
        self.log.borrow_mut().calls.push(call.to_owned());
    }
}

impl PerfCore for Fake {
    fn init(&mut self) {
        self.record("init");
    }

    fn set_video_buffer(&mut self, buffer: Vec<u8>) {
        self.record("set_video_buffer");
        self.log.borrow_mut().video_buffer = Some(buffer.len());
    }

    fn load_rom(&mut self, path: &str) {
        self.record("load_rom");
        self.log.borrow_mut().loaded_rom = Some(path.to_owned());
    }

    fn configure(&mut self, config: &CoreConfig) {
        self.record("configure");
        let mut log = self.log.borrow_mut();
        log.config_port = config.port().map(str::to_owned);
        log.threaded_video = config.get_int_value("threadedVideo");
        log.idle_optimization = config.get_value("idleOptimization").map(str::to_owned);
        log.audio_sync = config.get_bool_value("audioSync");
        log.video_sync = config.get_bool_value("videoSync");
        log.frameskip = config.get_int_value("frameskip");
    }

    fn reset(&mut self) {
        self.record("reset");
    }

    fn load_savestate(&mut self, path: &str) -> bool {
        self.record("load_savestate");
        self.log.borrow_mut().savestate = Some(path.to_owned());
        true
    }

    fn game_info(&self) -> GameInfo {
        self.info.clone()
    }

    fn run_frame(&mut self) {
        self.log.borrow_mut().frames += 1;
    }

    fn deinit(&mut self) {
        self.record("deinit");
    }
}

fn drive_core(
    fname: &str,
    options: &PerfOptions,
    arguments: &Arguments,
    fake: Fake,
    clock: &dyn Clock,
) -> (bool, String, Rc<RefCell<Log>>) {
    let log = Rc::clone(&fake.log);
    let mut slot = Some(Box::new(fake) as Box<dyn PerfCore>);
    let mut find = |_path: &str| slot.take();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let ok = run_core(
        fname,
        options,
        arguments,
        &mut find,
        Host::new(&mut out, &mut err, clock, &never),
    );
    let _ = out.flush();
    (ok, String::from_utf8_lossy(&out).into_owned(), log)
}

#[test]
fn parses_perf_options() {
    let mut options = PerfOptions::default();
    let arguments = argv(&[
        "mgba-perf",
        "-F",
        "10",
        "-S",
        "2",
        "-N",
        "-T",
        "-P",
        "-L",
        "state.ss",
        "-D",
        "rom.gba",
    ]);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    let parsed = outcome.arguments.expect("parse succeeds");
    assert_eq!(parsed.fname.as_deref(), Some("rom.gba"));
    assert_eq!(options.frames, 10);
    assert_eq!(options.duration, 2);
    assert!(options.no_video);
    assert!(options.threaded_video);
    assert!(options.csv);
    assert_eq!(options.savestate.as_deref(), Some("state.ss"));
    assert!(options.server);
    assert_eq!(options.extra_options(), "DF:L:NPS:T");
    assert_eq!(options.usage(), Some(PERF_USAGE));
}

#[test]
fn overflowed_numbers_fail_the_parse() {
    let mut options = PerfOptions::default();
    let arguments = argv(&["mgba-perf", "-F", "999999999999999999999999", "rom.gba"]);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_some());
    // `strtoul` consumes the leading digits and stops; the C handler only checks errno.
    assert_eq!(options.frames, u32::MAX);
}

#[test]
fn unprefixed_and_trailing_text_parse_like_strtoul() {
    let mut options = PerfOptions::default();
    let arguments = argv(&["mgba-perf", "-F", "notanumber", "-S", "12abc", "rom.gba"]);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    assert_eq!(options.frames, 0);
    assert_eq!(options.duration, 12);
}

#[test]
fn run_loop_stops_at_the_frame_limit() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut core = Fake::new(&log);
    let clock = ScriptClock::new(&[0]);
    let mut out = Vec::new();
    let mut frames = 3;
    run_loop(&mut core, &mut frames, true, &mut out, &clock, &never);
    assert_eq!(frames, 3);
    assert_eq!(log.borrow().frames, 3);
    assert!(out.is_empty());
}

#[test]
fn run_loop_prints_the_progress_line() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut core = Fake::new(&log);
    let clock = ScriptClock::new(&[0, 1_000_000, 2_000_000]);
    let mut out = Vec::new();
    let mut frames = 2;
    run_loop(&mut core, &mut frames, false, &mut out, &clock, &never);
    assert_eq!(frames, 2);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "\x1b[2K\rCurrent FPS: 1 (0.0166667x)\
         \x1b[2K\rCurrent FPS: 1 (0.0166667x)\
         \x1b[2K\r"
    );
}

#[test]
fn run_loop_is_interruptible() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut core = Fake::new(&log);
    let clock = SystemClock;
    let mut out = Vec::new();
    let mut frames = 0;
    let stop_after = Cell::new(4u32);
    let interrupted = || {
        let remaining = stop_after.get();
        stop_after.set(remaining.saturating_sub(1));
        remaining == 0
    };
    run_loop(&mut core, &mut frames, true, &mut out, &clock, &interrupted);
    // The flag is checked before each frame, so four frames run before it turns true.
    assert_eq!(frames, 4);
}

#[test]
fn reports_plain_and_csv_formats() {
    let info = GameInfo {
        system: "gba".to_owned(),
        code: "TEST".to_owned(),
    };

    let mut out = Vec::new();
    write_report(&mut out, 3, 3_000_000, &info, &PerfOptions::default());
    assert_eq!(
        String::from_utf8_lossy(&out),
        "3 frames in 3000000 microseconds: 1 fps (0.0166667x)\n"
    );

    for (options, renderer) in [
        (
            PerfOptions {
                csv: true,
                ..Default::default()
            },
            "software",
        ),
        (
            PerfOptions {
                csv: true,
                no_video: true,
                ..Default::default()
            },
            "none",
        ),
        (
            PerfOptions {
                csv: true,
                threaded_video: true,
                ..Default::default()
            },
            "threaded-software",
        ),
    ] {
        let mut out = Vec::new();
        write_report(&mut out, 2, 1_000_000, &info, &options);
        assert_eq!(
            String::from_utf8_lossy(&out),
            format!("gba-TEST,2,1000000,{renderer}\n")
        );
    }
}

#[test]
fn zero_duration_report_matches_c_division() {
    let info = GameInfo {
        system: "gba".to_owned(),
        code: "TEST".to_owned(),
    };
    let mut out = Vec::new();
    write_report(&mut out, 1, 0, &info, &PerfOptions::default());
    assert_eq!(
        String::from_utf8_lossy(&out),
        "1 frames in 0 microseconds: inf fps (infx)\n"
    );
}

#[test]
fn run_core_sets_everything_up_in_order() {
    let log = Rc::new(RefCell::new(Log::default()));
    let fake = Fake::new(&log);
    let options = PerfOptions {
        frames: 3,
        threaded_video: true,
        savestate: Some("state.ss".to_owned()),
        ..Default::default()
    };
    let arguments = Arguments {
        frameskip: 2,
        ..Default::default()
    };
    let clock = ScriptClock::new(&[0, 1_000_000, 2_000_000, 3_000_000, 4_000_000]);
    let (ok, out, log) = drive_core("rom.gba", &options, &arguments, fake, &clock);
    assert!(ok);
    assert!(out.ends_with("3 frames in 4000000 microseconds: 0.75 fps (0.0125x)\n"));
    let log = log.borrow();
    assert_eq!(
        log.calls,
        [
            "init",
            "set_video_buffer",
            "load_rom",
            "configure",
            "reset",
            "load_savestate",
            "deinit"
        ]
    );
    assert_eq!(log.frames, 3);
    assert_eq!(log.video_buffer, Some(VIDEO_BUFFER_LEN));
    assert_eq!(log.config_port.as_deref(), Some("ports.perf"));
    assert_eq!(log.threaded_video, Some(1));
    assert_eq!(log.idle_optimization.as_deref(), Some("detect"));
    assert_eq!(log.audio_sync, Some(false));
    assert_eq!(log.video_sync, Some(false));
    assert_eq!(log.frameskip, Some(2));
    assert_eq!(log.savestate.as_deref(), Some("state.ss"));
}

#[test]
fn run_core_honours_no_video() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.info = GameInfo {
        system: "gb".to_owned(),
        code: "GB".to_owned(),
    };
    let options = PerfOptions {
        no_video: true,
        csv: true,
        frames: 1,
        ..Default::default()
    };
    let clock = ScriptClock::new(&[0, 0]);
    let (ok, out, log) = drive_core("rom.gb", &options, &Arguments::default(), fake, &clock);
    assert!(ok);
    assert_eq!(out, "gb-GB,1,0,none\n");
    assert_eq!(log.borrow().video_buffer, None);
    assert_eq!(log.borrow().threaded_video, Some(0));
}

#[test]
fn in_game_seconds_become_sixty_frames_each() {
    let log = Rc::new(RefCell::new(Log::default()));
    let options = PerfOptions {
        duration: 2,
        csv: true,
        ..Default::default()
    };
    let clock = ScriptClock::new(&[0, 0]);
    let (ok, out, log) = drive_core(
        "rom.gba",
        &options,
        &Arguments::default(),
        Fake::new(&log),
        &clock,
    );
    assert!(ok);
    assert_eq!(out, "gba-TEST,120,0,software\n");
    assert_eq!(log.borrow().frames, 120);
}

#[test]
fn missing_core_is_the_only_run_core_failure() {
    let clock = SystemClock;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut find = |_path: &str| None::<Box<dyn PerfCore>>;
    let ok = run_core(
        "missing.gba",
        &PerfOptions {
            frames: 1,
            ..Default::default()
        },
        &Arguments::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert!(!ok);
}

#[test]
fn cli_failures_and_versions() {
    let clock = SystemClock;
    let mut calls = 0;
    let mut find = |_path: &str| -> Option<Box<dyn PerfCore>> {
        calls += 1;
        None
    };

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        &argv(&["mgba-perf"]),
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert_eq!(code, 1);
    assert!(String::from_utf8_lossy(&out).contains("usage: mgba-perf"));

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        &argv(&["mgba-perf", "--help", "rom.gba"]),
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert_eq!(code, 0);

    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        &argv(&["mgba-perf", "--version", "rom.gba"]),
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert_eq!(code, 0);
    assert!(String::from_utf8_lossy(&out).contains(feature_cli::PROJECT_VERSION));
    assert_eq!(calls, 0);
}

#[test]
fn cli_runs_a_csv_benchmark() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut slot = Some(Box::new(Fake::new(&log)) as Box<dyn PerfCore>);
    let mut find = |_path: &str| slot.take();
    let clock = ScriptClock::new(&[0, 0]);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run(
        &argv(&["mgba-perf", "-P", "-F", "1", "rom.gba"]),
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert_eq!(code, 0);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "game_code,frames,duration,renderer\ngba-TEST,1,0,software\n"
    );
    assert_eq!(log.borrow().frames, 1);
}

#[test]
fn server_accepts_paths_and_streams_csv() {
    let port = {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind probe");
        listener.local_addr().expect("addr").port()
    };

    let client = thread::spawn(move || {
        for _ in 0..100 {
            if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                stream.write_all(b"rom.gba\n\n").expect("send path");
                stream.flush().expect("flush");
                stream.shutdown(Shutdown::Write).expect("shutdown write");
                let mut response = Vec::new();
                stream.read_to_end(&mut response).expect("read response");
                assert!(String::from_utf8_lossy(&response).contains("gba-TEST,1,0,software"));
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("server never came up");
    });

    let log = Rc::new(RefCell::new(Log::default()));
    let mut slot = Some(Box::new(Fake::new(&log)) as Box<dyn PerfCore>);
    let mut find = |_path: &str| slot.take();
    let clock = ScriptClock::new(&[0, 0]);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let options = PerfOptions {
        csv: true,
        frames: 1,
        ..Default::default()
    };
    let ok = run_server(
        port,
        &options,
        &Arguments::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    client.join().expect("client thread");
    assert!(ok);
    assert_eq!(String::from_utf8_lossy(&out), "gba-TEST,1,0,software\n");
    assert_eq!(log.borrow().frames, 1);
}
