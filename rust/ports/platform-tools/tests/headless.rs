//! Headless driver tests: argument parsing, register validation and control flow with a fake
//! core.

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use core_config::CoreConfig;
use feature_cli::commandline::{Features, LongOption, SubParser, parse};
use platform_tools::headless::{
    HeadlessCore, HeadlessOptions, RegisterInfo, RegisterKind, RunOutcome, is_return_code_register,
    run,
};
use platform_tools::{Host, Platform, SystemClock};

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn register(
    name: &str,
    aliases: &[&str],
    width: u8,
    mask: u32,
    kind: RegisterKind,
) -> RegisterInfo {
    RegisterInfo {
        name: name.to_owned(),
        aliases: aliases.iter().map(|alias| (*alias).to_owned()).collect(),
        width,
        mask,
        kind,
    }
}

fn r0() -> RegisterInfo {
    register("r0", &["zero"], 4, u32::MAX, RegisterKind::Gpr)
}

#[derive(Default)]
struct Log {
    calls: Vec<String>,
    found: Option<String>,
    config_port: Option<String>,
    idle_optimization: Option<String>,
    log_to_stdout: Option<String>,
    frameskip: Option<i32>,
    log_level: Option<i32>,
    loaded_rom: Option<String>,
    savestate: Option<String>,
    scripts: Vec<String>,
    register_reads: Vec<String>,
}

struct Fake {
    platform: Platform,
    registers: Vec<RegisterInfo>,
    load_rom_ok: bool,
    script_results: Vec<bool>,
    outcomes: Vec<RunOutcome>,
    read_value: Option<i32>,
    log: Rc<RefCell<Log>>,
}

impl Fake {
    fn new(log: &Rc<RefCell<Log>>) -> Self {
        Self {
            platform: Platform::Gba,
            registers: vec![r0()],
            load_rom_ok: true,
            script_results: Vec::new(),
            outcomes: vec![RunOutcome::EXIT_READING_REGISTER],
            read_value: Some(0),
            log: Rc::clone(log),
        }
    }

    fn record(&self, call: &str) {
        self.log.borrow_mut().calls.push(call.to_owned());
    }
}

impl HeadlessCore for Fake {
    fn init(&mut self) {
        self.record("init");
    }

    fn platform(&self) -> Platform {
        self.platform
    }

    fn configure(&mut self, config: &CoreConfig) {
        self.record("configure");
        let mut log = self.log.borrow_mut();
        log.config_port = config.port().map(str::to_owned);
        log.idle_optimization = config.get_value("idleOptimization").map(str::to_owned);
        log.log_to_stdout = config.get_value("logToStdout").map(str::to_owned);
        log.frameskip = config.get_int_value("frameskip");
        log.log_level = config.get_int_value("logLevel");
    }

    fn list_registers(&self) -> Vec<RegisterInfo> {
        self.record("list_registers");
        self.registers.clone()
    }

    fn read_register(&mut self, name: &str) -> Option<i32> {
        self.log.borrow_mut().register_reads.push(name.to_owned());
        self.read_value
    }

    fn set_hard_crash(&mut self, hard_crash: bool) {
        self.record(if hard_crash {
            "hard_crash_on"
        } else {
            "hard_crash_off"
        });
    }

    fn install_shutdown_exit(&mut self) {
        self.record("shutdown_exit");
    }

    fn install_swi_exit(&mut self, immediate: i32) {
        self.record(&format!("swi_exit:{immediate}"));
    }

    fn load_rom(&mut self, path: &str) -> bool {
        self.record("load_rom");
        self.log.borrow_mut().loaded_rom = Some(path.to_owned());
        self.load_rom_ok
    }

    fn reset(&mut self) {
        self.record("reset");
    }

    fn load_savestate(&mut self, path: &str) -> bool {
        self.record("load_savestate");
        self.log.borrow_mut().savestate = Some(path.to_owned());
        true
    }

    fn load_script(&mut self, path: &str) -> bool {
        self.record("load_script");
        self.log.borrow_mut().scripts.push(path.to_owned());
        if self.script_results.is_empty() {
            true
        } else {
            self.script_results.remove(0)
        }
    }

    fn apply_file_loads(&mut self, _arguments: &feature_cli::commandline::Arguments) {
        self.record("apply_file_loads");
    }

    fn run_loop(&mut self) -> RunOutcome {
        self.record("run_loop");
        if self.outcomes.is_empty() {
            RunOutcome::EXIT
        } else {
            self.outcomes.remove(0)
        }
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
) -> (i32, String, String, Rc<RefCell<Log>>) {
    let log = Rc::clone(&fake.log);
    let mut slot = Some(Box::new(fake) as Box<dyn HeadlessCore>);
    let mut find = |path: &str| {
        log.borrow_mut().found = Some(path.to_owned());
        slot.take()
    };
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
    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
        log,
    )
}

fn never() -> bool {
    false
}

#[test]
fn parses_the_headless_subparser() {
    let mut options = HeadlessOptions::default();
    assert_eq!(options.exit_swi_immediate, 3);

    let arguments = argv(&[
        "mgba", "-s", "2", "-l", "3", "-S", "0x10", "-R", "zero", "--script", "a.lua", "--script",
        "b.lua", "rom.gba",
    ]);
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let mut subparsers: [&mut dyn SubParser; 1] = [&mut options];
    let outcome = parse(&arguments, &mut subparsers, Features::default());
    assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
    let parsed = outcome.arguments.expect("parse succeeds");
    assert_eq!(parsed.fname.as_deref(), Some("rom.gba"));
    assert_eq!(parsed.frameskip, 2);
    assert_eq!(parsed.log_level, 3);
    assert_eq!(options.exit_swi_immediate, 0x10);
    assert_eq!(options.return_code_register.as_deref(), Some("zero"));
    assert_eq!(options.scripts, ["a.lua", "b.lua"]);
    assert!(
        options
            .long_options()
            .iter()
            .any(|option| option.name == "script" && option.has_arg)
    );
    assert_eq!(options.extra_options(), "S:R:");
    assert_eq!(
        options.long_options(),
        [LongOption {
            name: "script".to_owned(),
            has_arg: true,
            val: 0
        }]
    );
}

#[test]
fn invalid_swi_fails_the_parse() {
    let arguments = argv(&["mgba", "-S", "256", "rom.gba"]);
    let (code, out, err, log) = drive(
        &arguments,
        Fake::new(&Rc::new(RefCell::new(Log::default()))),
        &never,
    );
    assert_eq!(code, 1);
    assert!(out.contains("usage: mgba"));
    // A rejected subparser option is reported by the return value, not by getopt.
    assert!(err.is_empty());
    assert!(log.borrow().calls.is_empty());
}

#[test]
fn missing_file_prints_usage_and_fails() {
    let (code, out, _, log) = drive(
        &argv(&["mgba"]),
        Fake::new(&Rc::new(RefCell::new(Log::default()))),
        &never,
    );
    assert_eq!(code, 1);
    assert!(out.contains("usage: mgba"));
    assert!(out.contains("Additional options:"));
    assert!(log.borrow().calls.is_empty());
}

#[test]
fn help_with_a_file_exits_cleanly() {
    let (code, out, _, log) = drive(
        &argv(&["mgba", "--help", "rom.gba"]),
        Fake::new(&Rc::new(RefCell::new(Log::default()))),
        &never,
    );
    assert_eq!(code, 0);
    assert!(out.contains("usage: mgba"));
    assert!(log.borrow().calls.is_empty());
}

#[test]
fn version_prints_and_exits_cleanly() {
    let (code, out, _, _) = drive(
        &argv(&["mgba", "--version", "rom.gba"]),
        Fake::new(&Rc::new(RefCell::new(Log::default()))),
        &never,
    );
    assert_eq!(code, 0);
    assert!(out.contains(feature_cli::commandline::version("mgba").trim()));
}

#[test]
fn missing_core_exits_one() {
    let log = Rc::new(RefCell::new(Log::default()));
    let clock = SystemClock;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut find = |_path: &str| None;
    let code = run(
        &argv(&["mgba", "rom.gba"]),
        Features::default(),
        &mut find,
        Host::new(&mut out, &mut err, &clock, &never),
    );
    assert_eq!(code, 1);
    assert!(log.borrow().calls.is_empty());
}

#[test]
fn invalid_return_register_stops_before_loading() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.registers = vec![register("x", &[], 5, u32::MAX, RegisterKind::Gpr)];
    let (code, _, _, log) = drive(&argv(&["mgba", "-R", "x", "rom.gba"]), fake, &never);
    assert_eq!(code, 1);
    let log = log.borrow();
    assert_eq!(log.calls, ["init", "configure", "list_registers", "deinit"]);
    assert!(log.loaded_rom.is_none());
}

#[test]
fn register_validation_matches_the_c_conditions() {
    assert!(is_return_code_register(&[r0()], "R0"));
    assert!(is_return_code_register(&[r0()], "zero"));
    assert!(is_return_code_register(
        &[register("r7", &[], 3, 0x00FF_FFFF, RegisterKind::Gpr)],
        "r7"
    ));
    assert!(!is_return_code_register(&[r0()], "r1"));
    assert!(!is_return_code_register(
        &[register("r0", &[], 4, u32::MAX, RegisterKind::Other)],
        "r0"
    ));
    assert!(!is_return_code_register(
        &[register("r0", &[], 4, 0xFFFF, RegisterKind::Gpr)],
        "r0"
    ));
    assert!(!is_return_code_register(
        &[register("r0", &[], 0, u32::MAX, RegisterKind::Gpr)],
        "r0"
    ));
}

#[test]
fn unsupported_platform_fails_after_setup() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.platform = Platform::Other;
    let (code, _, _, log) = drive(&argv(&["mgba", "rom.gba"]), fake, &never);
    assert_eq!(code, 1);
    assert_eq!(log.borrow().calls, ["init", "configure", "deinit"]);
}

#[test]
fn gba_swi_three_installs_the_shutdown_callback() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.outcomes = vec![RunOutcome::EXIT];
    let (code, _, _, log) = drive(&argv(&["mgba", "rom.gba"]), fake, &never);
    assert_eq!(code, 0);
    let log = log.borrow();
    assert!(log.calls.contains(&"shutdown_exit".to_owned()));
    assert!(!log.calls.iter().any(|call| call.starts_with("swi_exit")));
    assert_eq!(
        log.calls
            .iter()
            .filter(|call| *call == "hard_crash_off")
            .count(),
        1
    );
    assert_eq!(log.calls.last().map(String::as_str), Some("deinit"));
    assert_eq!(log.loaded_rom.as_deref(), Some("rom.gba"));
}

#[test]
fn gba_custom_swi_installs_the_hook() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.outcomes = vec![RunOutcome::EXIT];
    let (code, _, _, log) = drive(&argv(&["mgba", "-S", "7", "rom.gba"]), fake, &never);
    assert_eq!(code, 0);
    assert!(log.borrow().calls.contains(&"swi_exit:7".to_owned()));
}

#[test]
fn gb_installs_the_shutdown_callback() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.platform = Platform::Gb;
    fake.outcomes = vec![RunOutcome::EXIT];
    let (code, _, _, log) = drive(&argv(&["mgba", "rom.gb"]), fake, &never);
    assert_eq!(code, 0);
    let log = log.borrow();
    assert!(log.calls.contains(&"shutdown_exit".to_owned()));
    assert!(!log.calls.contains(&"hard_crash_off".to_owned()));
}

#[test]
fn rom_load_failure_is_unclean() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.load_rom_ok = false;
    let (code, _, _, log) = drive(&argv(&["mgba", "rom.gba"]), fake, &never);
    assert_eq!(code, 1);
    let log = log.borrow();
    assert_eq!(log.calls.last().map(String::as_str), Some("deinit"));
    assert!(!log.calls.contains(&"reset".to_owned()));
    assert!(!log.calls.contains(&"unload_rom".to_owned()));
}

#[test]
fn script_failure_is_unclean_and_unloads() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.script_results = vec![false];
    let (code, _, _, log) = drive(
        &argv(&["mgba", "--script", "bad.lua", "rom.gba"]),
        fake,
        &never,
    );
    assert_eq!(code, 1);
    let log = log.borrow();
    assert_eq!(log.scripts, ["bad.lua"]);
    assert_eq!(log.calls.last().map(String::as_str), Some("deinit"));
    assert!(!log.calls.contains(&"run_loop".to_owned()));
    assert!(log.calls.contains(&"unload_rom".to_owned()));
}

#[test]
fn clean_exit_returns_the_register_value() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.read_value = Some(42);
    fake.outcomes = vec![RunOutcome::EXIT_READING_REGISTER];
    let (code, _, _, log) = drive(
        &argv(&["mgba", "-R", "zero", "-t", "state.ss", "rom.gba"]),
        fake,
        &never,
    );
    assert_eq!(code, 42);
    let log = log.borrow();
    assert_eq!(log.register_reads, ["zero"]);
    assert_eq!(log.savestate.as_deref(), Some("state.ss"));
    assert!(log.calls.contains(&"apply_file_loads".to_owned()));
    assert_eq!(log.calls.last().map(String::as_str), Some("deinit"));
}

#[test]
fn config_receives_command_line_overrides_and_defaults() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.outcomes = vec![RunOutcome::EXIT];
    let (code, _, _, log) = drive(
        &argv(&["mgba", "-s", "2", "-l", "3", "rom.gba"]),
        fake,
        &never,
    );
    assert_eq!(code, 0);
    let log = log.borrow();
    assert_eq!(log.config_port.as_deref(), Some("ports.headless"));
    assert_eq!(log.idle_optimization.as_deref(), Some("remove"));
    assert_eq!(log.log_to_stdout.as_deref(), Some("1"));
    assert_eq!(log.frameskip, Some(2));
    assert_eq!(log.log_level, Some(3));
}

#[test]
fn interruption_exits_without_reading_the_register() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.outcomes = vec![RunOutcome::CONTINUE];
    let calls = Rc::new(RefCell::new(0u32));
    let interrupted = {
        let calls = Rc::clone(&calls);
        move || {
            *calls.borrow_mut() += 1;
            true
        }
    };
    let (code, _, _, log) = drive(&argv(&["mgba", "-R", "r0", "rom.gba"]), fake, &interrupted);
    assert_eq!(code, 0);
    let log = log.borrow();
    assert!(log.register_reads.is_empty());
    assert_eq!(
        log.calls.iter().filter(|call| *call == "run_loop").count(),
        1
    );
}

#[test]
fn multiple_run_loop_iterations_continue_until_exit() {
    let log = Rc::new(RefCell::new(Log::default()));
    let mut fake = Fake::new(&log);
    fake.outcomes = vec![RunOutcome::CONTINUE, RunOutcome::CONTINUE, RunOutcome::EXIT];
    let (code, _, _, log) = drive(&argv(&["mgba", "rom.gba"]), fake, &never);
    assert_eq!(code, 0);
    assert_eq!(
        log.borrow()
            .calls
            .iter()
            .filter(|call| *call == "run_loop")
            .count(),
        3
    );
}
