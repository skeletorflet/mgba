//! Differential tests against `src/debugger/cli-debugger.c`.
//!
//! `build.rs` compiles the C CLI debugger plus the fake seams in
//! `tests/support/oracle.c` into a standalone helper executable. Keeping it
//! out of process avoids symbol collisions with the C oracles linked by the
//! `debugger-tools` and `gdb-stub` dependencies. The helper reads directives
//! and command lines from stdin and answers with length-prefixed responses.

mod support;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use cli_debugger::{CliScriptEngine, ScriptBridge};
use gdb_stub::{
    BreakpointType, EntryInfo, EntryKind, EntryReason, MemoryAccessSource, StackTraceMode,
    WatchpointType,
};
use support::Harness;

struct OracleProcess {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl OracleProcess {
    fn new() -> Self {
        let mut child = Command::new(env!("CLI_DEBUGGER_ORACLE"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn C oracle");
        let stdin = child.stdin.take().expect("oracle stdin");
        let stdout = BufReader::new(child.stdout.take().expect("oracle stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn request(&mut self, line: &str) -> String {
        writeln!(self.stdin, "{line}").expect("write oracle request");
        self.stdin.flush().expect("flush oracle request");
        let mut length_line = String::new();
        self.stdout
            .read_line(&mut length_line)
            .expect("read oracle response length");
        let length: usize = length_line.trim().parse().expect("oracle response length");
        let mut buffer = vec![0u8; length];
        self.stdout
            .read_exact(&mut buffer)
            .expect("read oracle response");
        String::from_utf8(buffer).expect("oracle response is UTF-8")
    }

    fn command(&mut self, line: &str) -> String {
        self.request(&format!("@cmd {line}"))
    }

    fn tab(&mut self, token: &str) -> (bool, String) {
        let response = self.request(&format!("@tab {token}"));
        let (result, encoded) = response.split_once(' ').expect("tab response");
        let mut appends = Vec::new();
        for pair in encoded.as_bytes().as_chunks::<2>().0 {
            let text = std::str::from_utf8(pair).expect("hex pair");
            appends.push(u8::from_str_radix(text, 16).expect("hex byte"));
        }
        (
            result == "1",
            String::from_utf8(appends).expect("appends are UTF-8"),
        )
    }

    fn state(&mut self) -> String {
        self.request("@state")
    }

    fn setup(&mut self, no_watchpoints: bool, no_stack_trace: bool) {
        self.request(&format!(
            "@setup {} {}",
            i32::from(no_watchpoints),
            i32::from(no_stack_trace)
        ));
    }

    fn push_standard_frames(&mut self) {
        self.request("@frames");
    }

    fn push_frame(&mut self, call: u32, entry: u32, interrupt: bool) {
        self.request(&format!(
            "@frame {call:X} {entry:X} {}",
            i32::from(interrupt)
        ));
    }

    fn queue(&mut self, line: &str) {
        self.request(&format!("@queue {line}"));
    }

    fn run_session(&mut self, timeout_ms: i32) -> String {
        self.request(&format!("@run-session {timeout_ms}"))
    }

    fn enter_breakpoint(&mut self, address: u32, point_id: i64) -> String {
        self.request(&format!("@enter-breakpoint {address:X} {point_id}"))
    }

    fn enter_breakpoint_none(&mut self) -> String {
        self.request("@enter-breakpoint-none")
    }

    fn enter_watchpoint(
        &mut self,
        address: u32,
        point_id: i64,
        old_value: u32,
        new_value: u32,
        access_type: u32,
    ) -> String {
        self.request(&format!(
            "@enter-watchpoint {address:X} {point_id} {old_value:X} {new_value:X} {access_type}"
        ))
    }

    fn enter_illegal(&mut self, address: u32, opcode: u32) -> String {
        self.request(&format!("@enter-illegal {address:X} {opcode:X}"))
    }

    fn enter_stack(&mut self, address: u32, trace_type: i32) -> String {
        self.request(&format!("@enter-stack {address:X} {trace_type}"))
    }
}

impl Drop for OracleProcess {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "@quit");
        let _ = self.stdin.flush();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, Default)]
struct Setup {
    frames: bool,
    no_watchpoints: bool,
    no_stack_trace: bool,
}

const NONE: Setup = Setup {
    frames: false,
    no_watchpoints: false,
    no_stack_trace: false,
};

const FRAMES: Setup = Setup {
    frames: true,
    ..NONE
};

fn prepare(setup: Setup) -> (Harness, OracleProcess) {
    let mut harness = Harness::new();
    let mut oracle = OracleProcess::new();
    if setup.no_watchpoints {
        harness.platform.set_watchpoints_supported(false);
    }
    if setup.no_stack_trace {
        harness.platform.set_stack_trace_supported(false);
    }
    oracle.setup(setup.no_watchpoints, setup.no_stack_trace);
    if setup.frames {
        harness.seed_frames();
        oracle.push_standard_frames();
    }
    (harness, oracle)
}

fn rust_state(harness: &Harness) -> String {
    let break_when_finished = harness
        .debugger
        .stack_trace()
        .get_frame(0)
        .is_some_and(|frame| frame.break_when_finished);
    format!(
        "STATE {} {} {:08X} {} {}\n",
        harness.platform.breakpoint_count(),
        harness.platform.watchpoint_count(),
        harness.core.pc(),
        u8::from(harness.debugger.is_shutdown()),
        u8::from(break_when_finished)
    )
}

fn assert_state(harness: &Harness, oracle: &mut OracleProcess, context: &str) {
    assert_eq!(rust_state(harness), oracle.state(), "state for {context}");
}

struct Case {
    name: &'static str,
    setup: Setup,
    lines: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        name: "help",
        setup: NONE,
        lines: &["help"],
    },
    Case {
        name: "help summaries",
        setup: NONE,
        lines: &[
            "help break",
            "help b",
            "help fake",
            "help pfake",
            "help listw",
            "help source",
            "help nope",
            "help break extra",
        ],
    },
    Case {
        name: "breakpoints",
        setup: NONE,
        lines: &[
            "break 0x100",
            "b 0x200",
            "break $08:300",
            "break 0x400 cond",
            "break 0x410 r0==1",
            "listb",
            "disable 1",
            "disable 2",
            "listb",
            "enable 1",
            "eb 2",
            "listb",
            "delete 2",
            "d 3",
            "listb",
            "BREAK 0x500",
            "B 0x510",
            "break",
            "b",
            "break foo",
            "break 1 (",
            "break 1 2 3",
            "enable",
            "disable x",
            "delete",
            "delete 1 2",
        ],
    },
    Case {
        name: "watchpoints",
        setup: NONE,
        lines: &[
            "watch 0x100",
            "watch/w 0x104",
            "watch/r 0x108",
            "watch/c 0x10C",
            "w 0x110",
            "watch-range 0x200 0x210",
            "watch-range/c 0x300 0x310 cond",
            "watch-range/r $08:200 $08:210",
            "wr 1 2",
            "listw",
            "lw",
            "disable 1",
            "listw",
            "delete 1",
            "listw",
            "watch",
            "watch foo",
            "watch-range 0x220 0x210",
            "watch-range $08:1 $09:2",
            "watch-range 1",
            "watch-range 1 2 3 4",
            "watch 1 (",
        ],
    },
    Case {
        name: "watchpoints unsupported",
        setup: Setup {
            no_watchpoints: true,
            ..NONE
        },
        lines: &["watch 0x100", "watch-range 1 2", "watch 1"],
    },
    Case {
        name: "step status continue reset",
        setup: NONE,
        lines: &[
            "status",
            "i",
            "info",
            "next",
            "n",
            "continue",
            "c",
            "reset",
            "status extra",
        ],
    },
    Case {
        name: "print expressions",
        setup: NONE,
        lines: &[
            "print 1+2*3",
            "p 0x10",
            "print -1",
            "print $08:1234",
            "print main",
            "print data",
            "print r0",
            "print nope",
            "print",
            "print 1 2",
            "print 1 + 2",
            "print/t 5",
            "p/t 5",
            "print/x 0xdeadbeef",
            "p/x -1",
        ],
    },
    Case {
        name: "memory",
        setup: NONE,
        lines: &[
            "r/1 0",
            "r/2 2",
            "r/2 1",
            "r/4 0",
            "r/4 3",
            "r/1 $08:0",
            "r/2 $08:0",
            "r/1",
            "r/1 foo",
            "x/1 0",
            "x/1 0 3",
            "x/1 0 0",
            "x/2 0",
            "x/4 0",
            "x/1 $08:0 2",
            "x/1",
            "w/1 0 0xAA",
            "r/1 0",
            "w/2 2 0xBEEF",
            "r/2 2",
            "w/4 4 0x11223344",
            "r/4 4",
            "w/1 $08:0 0x55",
            "r/1 $08:0",
            "w/1 0 0x100",
            "w/2 0 0x10000",
            "w/1 0 -1",
            "w/1 0",
            "w/1",
            "w/1 foo 1",
            "w/4 0 0xFFFFFFFF",
            "r/4 0",
        ],
    },
    Case {
        name: "registers",
        setup: NONE,
        lines: &[
            "w/r r1 42",
            "print r1",
            "w/r bad 1",
            "w/r r1",
            "w/r",
            "w/r 1 2",
        ],
    },
    Case {
        name: "symbols",
        setup: NONE,
        lines: &[
            "set foo 0x1234",
            "symbol 0x1234",
            "set data $08:100",
            "symbol $08:100",
            "symbol 0x9999",
            "symbol",
            "set foo",
            "set 1 unknown",
            "load-symbols",
            "load-symbols a b",
            "load-symbols /nonexistent/mgba-symbols.txt",
            "loadsyms /nonexistent/mgba-symbols.txt",
        ],
    },
    Case {
        name: "stack help and unsupported",
        setup: Setup {
            no_stack_trace: true,
            ..NONE
        },
        lines: &["stack", "backtrace", "finish", "bt 1", "next"],
    },
    Case {
        name: "stack modes",
        setup: FRAMES,
        lines: &[
            "stack",
            "stack bogus",
            "stack 1",
            "backtrace",
            "finish",
            "bt 1",
            "stack trace-only",
            "stack break-call",
            "stack break-return",
            "stack break-all",
            "stack off",
            "finish",
            "stack trace-only",
            "backtrace",
            "bt 1",
            "backtrace 0",
            "backtrace x",
            "backtrace -1",
            "backtrace 99",
            "finish",
        ],
    },
    Case {
        name: "events and disassembly",
        setup: NONE,
        lines: &[
            "events",
            "disassemble",
            "dis 0x100 2",
            "disasm 0x104",
            "dis foo",
            "fake 5",
            "f 1",
            "pfake",
            "pf",
            "fake",
            "fake 1 2",
        ],
    },
    Case {
        name: "trace",
        setup: NONE,
        lines: &["trace", "trace -1", "trace x", "trace 0", "trace 2"],
    },
    Case {
        name: "source failures",
        setup: NONE,
        lines: &[
            "source",
            "source /nonexistent/mgba-script.mrc",
            ". /nonexistent/mgba-script.mrc",
        ],
    },
    Case {
        name: "unknown",
        setup: NONE,
        lines: &["frobnicate", "frobnicate x", "", "continue x", "QUIT"],
    },
];

#[test]
fn commands_match_c_oracle() {
    for case in CASES {
        let (mut harness, mut oracle) = prepare(case.setup);
        for line in case.lines {
            harness.clear_output();
            let rust = {
                harness.run(line);
                harness.output()
            };
            let c = oracle.command(line);
            assert_eq!(rust, c, "case '{}' command {line:?}", case.name);
        }
        assert_state(&harness, &mut oracle, case.name);
    }
}

#[test]
fn tab_completion_matches_c_oracle() {
    let mut harness = Harness::new();
    let mut oracle = OracleProcess::new();
    let tokens = [
        "",
        "b",
        "br",
        "bre",
        "brea",
        "break",
        "c",
        "co",
        "con",
        "d",
        "de",
        "dis",
        "disa",
        "e",
        "en",
        "h",
        "i",
        "l",
        "li",
        "n",
        "p",
        "p/",
        "p/t",
        "q",
        "r",
        "r/",
        "r/1",
        "s",
        "se",
        "so",
        "st",
        "sy",
        "t",
        "tr",
        "w",
        "wa",
        "wat",
        "w/",
        "w/r",
        "x",
        "x/",
        "x/1",
        "z",
        "zz",
        "continue!",
        "X",
        "Q",
    ];
    for token in tokens {
        harness.io.clear_appends();
        let rust = harness.debugger.tab_complete(token, true, token.len());
        let (c, c_appends) = oracle.tab(token);
        assert_eq!(rust, c, "tab result for {token:?}");
        assert_eq!(harness.io.appends(), c_appends, "tab append for {token:?}");
    }
}

#[test]
fn entry_reporting_matches_c_oracle() {
    // Breakpoints.
    for (label, address, point_id) in [("known", 0x100, Some(3)), ("unknown", 0x104, None)] {
        let (mut harness, mut oracle) = prepare(NONE);
        let info = EntryInfo {
            address,
            point_id,
            ..EntryInfo::default()
        };
        harness.debugger.enter(EntryReason::Breakpoint, Some(&info));
        let rust = harness.output();
        let c = oracle.enter_breakpoint(address, point_id.unwrap_or(0));
        assert_eq!(rust, c, "breakpoint {label}");
    }
    {
        let (mut harness, mut oracle) = prepare(NONE);
        harness.debugger.enter(EntryReason::Breakpoint, None);
        let rust = harness.output();
        let c = oracle.enter_breakpoint_none();
        assert_eq!(rust, c, "breakpoint no info");
    }

    // Watchpoints.
    for (label, old_value, new_value, access_type) in [
        ("write", 1u32, 2u32, 1u32),
        ("read", 1, 2, 2),
        ("readwrite", 1, 2, 3),
    ] {
        let (mut harness, mut oracle) = prepare(NONE);
        let access = match access_type {
            1 => WatchpointType::Write,
            2 => WatchpointType::Read,
            _ => WatchpointType::ReadWrite,
        };
        let info = EntryInfo {
            address: 0x200,
            point_id: Some(5),
            kind: EntryKind::Watchpoint {
                old_value,
                new_value,
                watch_type: access,
                access_type: access,
                access_source: MemoryAccessSource::Unknown,
            },
            ..EntryInfo::default()
        };
        harness.debugger.enter(EntryReason::Watchpoint, Some(&info));
        let rust = harness.output();
        let c = oracle.enter_watchpoint(0x200, 5, old_value, new_value, access_type);
        assert_eq!(rust, c, "watchpoint {label}");
    }

    // Illegal opcode.
    {
        let (mut harness, mut oracle) = prepare(NONE);
        let info = EntryInfo {
            address: 0x10,
            kind: EntryKind::Breakpoint {
                opcode: 0xDEAD_BEEF,
                break_type: BreakpointType::Hardware,
            },
            ..EntryInfo::default()
        };
        harness.debugger.enter(EntryReason::IllegalOp, Some(&info));
        let rust = harness.output();
        let c = oracle.enter_illegal(0x10, 0xDEAD_BEEF);
        assert_eq!(rust, c, "illegal opcode");
    }

    // Stack entries, including interrupt/call/return and the backtrace.
    for (label, trace_type, interrupt) in [
        ("interrupt", StackTraceMode::BreakOnCall, true),
        ("call", StackTraceMode::BreakOnCall, false),
        ("return", StackTraceMode::BreakOnReturn, false),
    ] {
        let (mut harness, mut oracle) = prepare(NONE);
        harness.run("stack trace-only");
        oracle.command("stack trace-only");
        harness.push_frame(0x1010, 0x2000, interrupt);
        oracle.push_frame(0x1010, 0x2000, interrupt);
        harness.debugger.symbols_mut().add("func", 0x2000, -1);
        oracle.command("set func 0x2000");
        harness.clear_output();
        let info = EntryInfo {
            address: 0x100,
            kind: EntryKind::StackTrace { trace_type },
            ..EntryInfo::default()
        };
        harness.debugger.enter(EntryReason::Stack, Some(&info));
        let rust = harness.output();
        let c = oracle.enter_stack(0x100, trace_type as i32);
        assert_eq!(rust, c, "stack {label}");
    }
}

#[test]
fn command_line_sessions_match_c_oracle() {
    let mut harness = Harness::new();
    let mut oracle = OracleProcess::new();
    let sessions: &[&[&str]] = &[
        &["status"],
        &[""],
        &["# comment", "continue"],
        &["continue"],
        &["quit"],
    ];
    for lines in sessions {
        for line in *lines {
            harness.io.queue_line(line);
            oracle.queue(line);
        }
        harness.debugger.set_paused(true);
        harness.debugger.run_command_line(0);
        let rust = harness.output();
        let c = oracle.run_session(0);
        assert_eq!(rust, c, "session after {lines:?}");
        assert_state(&harness, &mut oracle, &format!("session {lines:?}"));
        harness.clear_output();
    }
}

#[test]
fn scripting_failure_matches_c_oracle() {
    let (mut harness, mut oracle) = prepare(NONE);
    let mut bridge = ScriptBridge::new();
    assert!(bridge.install(CliScriptEngine::new()));
    harness.debugger.set_scripting_host(Box::new(bridge));
    harness.run("source /nonexistent/mgba-script.mrc");
    let rust = harness.output();
    let c = oracle.command("source /nonexistent/mgba-script.mrc");
    assert_eq!(rust, c);
}
