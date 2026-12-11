//! Behavioural tests for every CLI command, alias, error path and debugger
//! entry flow.

mod support;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use cli_debugger::{
    Backend, CliScriptEngine, MemoryBackend, ScriptBridge, ScriptEngine, StdioBackend,
};
use gdb_stub::{
    BreakpointType, DebuggerState, EntryInfo, EntryKind, EntryReason, MemoryAccessSource,
    StackTraceMode, WatchpointType,
};
use support::Harness;

fn assert_command(harness: &mut Harness, command: &str, expected: &str) {
    harness.clear_output();
    harness.run(command);
    assert_eq!(harness.output(), expected, "command: {command}");
}

fn temp_file(name: &str, contents: &[u8]) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("mgba-cli-{}-{counter}-{name}", std::process::id()));
    fs::write(&path, contents).expect("write temp file");
    path
}

fn remove_file(path: &PathBuf) {
    let _ = fs::remove_file(path);
}

#[test]
fn help_lists_generic_and_system_commands() {
    let mut harness = Harness::new();
    harness.run("help");
    let output = harness.output();
    assert!(output.starts_with("Generic commands:\n"));
    assert!(output.contains("backtrace        Print backtrace of all or specified frames\n"));
    assert!(output.contains("                 Aliases: bt\n"));
    assert!(output.contains("load-symbols     Load symbols from an external file\n"));
    assert!(output.contains("source           Load a script\n"));
    assert!(output.contains("                 Aliases: .\n"));
    assert!(output.contains("\nFakePlatform commands:\n"));
    assert!(output.contains("pfake            Fake platform command\n"));
    assert!(output.contains("\nFake commands:\n"));
    assert!(output.contains("fake             Fake system command\n"));
    assert!(output.contains("                 Aliases: f\n"));
}

#[test]
fn help_finds_summaries_but_not_aliases() {
    let mut harness = Harness::new();
    assert_command(
        &mut harness,
        "help break",
        " Set a breakpoint\n Aliases: b\n",
    );
    assert_command(&mut harness, "help b", "");
    assert_command(
        &mut harness,
        "help fake",
        " Fake system command\n Aliases: f\n",
    );
    assert_command(
        &mut harness,
        "help pfake",
        " Fake platform command\n Aliases: pf\n",
    );
    assert_command(&mut harness, "h listw", " List watchpoints\n Aliases: lw\n");
    assert_command(&mut harness, "help nope", "");
    assert_command(
        &mut harness,
        "help break extra",
        "Wrong number of arguments\n",
    );
}

#[test]
fn breakpoints_aliases_and_errors() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "break 0x100", "Added breakpoint #1\n");
    assert_command(&mut harness, "b 0x200", "Added breakpoint #2\n");
    assert_command(&mut harness, "break $08:300", "Added breakpoint #3\n");
    assert_eq!(harness.platform.breakpoint_count(), 3);
    assert_command(
        &mut harness,
        "listb",
        "E 1: 0x100\nE 2: 0x200\nE 3: 08:300\n",
    );
    assert_command(&mut harness, "disable 1", "");
    assert_command(
        &mut harness,
        "listb",
        "D 1: 0x100\nE 2: 0x200\nE 3: 08:300\n",
    );
    assert_command(&mut harness, "eb 1", "");
    assert_command(&mut harness, "lb", "E 1: 0x100\nE 2: 0x200\nE 3: 08:300\n");
    assert_command(&mut harness, "delete 2", "");
    assert_command(&mut harness, "d 3", "");
    assert_command(&mut harness, "listb", "E 1: 0x100\n");
    assert_eq!(harness.platform.breakpoint_count(), 1);

    assert_command(&mut harness, "break", "Arguments missing\n");
    assert_command(&mut harness, "b", "Arguments missing\n");
    assert_command(&mut harness, "break foo", "Parse error\n");
    assert_command(&mut harness, "break 1 (", "Invalid arguments\n");
    assert_command(&mut harness, "break 1 2 3", "Wrong number of arguments\n");
    assert_command(&mut harness, "enable", "Arguments missing\n");
    assert_command(&mut harness, "disable x", "Parse error\n");
    assert_command(&mut harness, "delete", "Arguments missing\n");
    assert_command(&mut harness, "delete 1 2", "Wrong number of arguments\n");
}

#[test]
fn conditional_breakpoint_is_accepted() {
    let mut harness = Harness::new();
    assert_command(
        &mut harness,
        "break 0x10 condition",
        "Added breakpoint #1\n",
    );
    assert_command(&mut harness, "b 0x20 r0==1", "Added breakpoint #2\n");
    assert_command(&mut harness, "b 0x30 (", "Invalid arguments\n");
}

#[test]
fn watchpoints_ranges_and_errors() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "watch 0x100", "Added watchpoint #1\n");
    assert_command(&mut harness, "watch/w 0x104", "Added watchpoint #2\n");
    assert_command(&mut harness, "watch/r 0x108", "Added watchpoint #3\n");
    assert_command(&mut harness, "watch/c 0x10C", "Added watchpoint #4\n");
    assert_command(&mut harness, "w 0x110", "Added watchpoint #5\n");
    assert_command(
        &mut harness,
        "watch-range 0x200 0x210",
        "Added watchpoint #6\n",
    );
    assert_command(
        &mut harness,
        "watch-range/c 0x300 0x310 condition",
        "Added watchpoint #7\n",
    );
    assert_command(
        &mut harness,
        "watch-range/r $08:200 $08:210",
        "Added watchpoint #8\n",
    );
    assert_command(&mut harness, "wr 1 2", "Added watchpoint #9\n");
    assert_eq!(harness.platform.watchpoint_count(), 9);
    assert_command(
        &mut harness,
        "listw",
        "E 1: 0x100\nE 2: 0x104\nE 3: 0x108\nE 4: 0x10C\nE 5: 0x110\nE 6: 0x200-0x210\nE 7: 0x300-0x310\nE 8: 08:200-210\nE 9: 0x1\n",
    );
    assert_command(
        &mut harness,
        "lw",
        "E 1: 0x100\nE 2: 0x104\nE 3: 0x108\nE 4: 0x10C\nE 5: 0x110\nE 6: 0x200-0x210\nE 7: 0x300-0x310\nE 8: 08:200-210\nE 9: 0x1\n",
    );
    assert_command(&mut harness, "disable 1", "");
    assert_command(
        &mut harness,
        "listw",
        "D 1: 0x100\nE 2: 0x104\nE 3: 0x108\nE 4: 0x10C\nE 5: 0x110\nE 6: 0x200-0x210\nE 7: 0x300-0x310\nE 8: 08:200-210\nE 9: 0x1\n",
    );
    assert_command(&mut harness, "delete 1", "");
    assert_eq!(harness.platform.watchpoint_count(), 8);

    assert_command(&mut harness, "watch", "Arguments missing\n");
    assert_command(&mut harness, "watch foo", "Parse error\n");
    assert_command(
        &mut harness,
        "watch-range 0x220 0x210",
        "Range watchpoint end is before start. Note that the end of the range is not included.\n",
    );
    assert_command(
        &mut harness,
        "watch-range $08:1 $09:2",
        "Range watchpoint does not start and end in the same segment.\n",
    );
    assert_command(&mut harness, "watch-range 1", "Arguments missing\n");
    assert_command(
        &mut harness,
        "watch-range 1 2 3 4",
        "Wrong number of arguments\n",
    );
    assert_command(&mut harness, "watch 1 (", "Invalid arguments\n");

    harness.platform.set_watchpoints_supported(false);
    assert_command(
        &mut harness,
        "watch 0x100",
        "Watchpoints are not supported by this platform.\n",
    );
    assert_command(
        &mut harness,
        "watch-range 1 2",
        "Watchpoints are not supported by this platform.\n",
    );
}

#[test]
fn stepping_status_reset_and_continue() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "status", "STATUS PC=08000000\n");
    assert_command(&mut harness, "i", "STATUS PC=08000000\n");
    assert_command(&mut harness, "info", "STATUS PC=08000000\n");
    assert_command(&mut harness, "next", "STATUS PC=08000004\n");
    assert_eq!(harness.core.pc(), 0x0800_0004);
    assert_command(&mut harness, "n", "STATUS PC=08000008\n");
    harness.debugger.set_paused(true);
    assert_command(&mut harness, "continue", "");
    assert!(!harness.debugger.is_paused());
    assert_command(&mut harness, "c", "");
    assert_command(&mut harness, "reset", "STATUS PC=00000000\n");
    assert_eq!(harness.core.pc(), 0);
    assert_command(&mut harness, "status extra", "Wrong number of arguments\n");
}

#[test]
fn print_expression_forms() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "print 1+2*3", " 7\n");
    assert_command(&mut harness, "p 0x10", " 16\n");
    assert_command(&mut harness, "print -1", " 4294967295\n");
    assert_command(&mut harness, "print $08:1234", " $08:1234\n");
    assert_command(&mut harness, "print main", " 4660\n");
    assert_command(&mut harness, "print data", " $08:2345\n");
    assert_command(&mut harness, "print r0", " 1\n");
    assert_command(&mut harness, "print nope", "Parse error\n");
    assert_command(&mut harness, "print", "Parse error\n");
    assert_command(&mut harness, "print 1 2", "Parse error\n");
    assert_command(&mut harness, "print 1 + 2", " 3\n");
    let binary = format!(" 0b{:032b}\n", 5u32);
    assert_command(&mut harness, "print/t 5", &binary);
    assert_command(&mut harness, "p/t 5", &binary);
    assert_command(&mut harness, "print/x 0xdeadbeef", " 0xDEADBEEF\n");
    assert_command(&mut harness, "p/x -1", " 0xFFFFFFFF\n");
}

#[test]
fn memory_read_write_and_dump() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "r/1 0", " 0x03\n");
    assert_command(&mut harness, "r/2 2", " 0x1811\n");
    assert_command(&mut harness, "r/2 1", " 0x0A03\n");
    assert_command(&mut harness, "r/4 0", " 0x18110A03\n");
    assert_command(&mut harness, "r/4 3", " 0x18110A03\n");
    assert_command(&mut harness, "r/1 $08:0", " 0x0B\n");
    assert_command(&mut harness, "r/2 $08:0", " 0x120B\n");
    assert_command(&mut harness, "r/1", "Arguments missing\n");
    assert_command(&mut harness, "r/1 foo", "Parse error\n");

    assert_command(
        &mut harness,
        "x/1 0",
        "0x00000000: 03 0A 11 18 1F 26 2D 34 3B 42 49 50 57 5E 65 6C\n",
    );
    assert_command(&mut harness, "x/1 0 3", "0x00000000: 03 0A 11\n");
    assert_command(&mut harness, "x/1 0 0", "");
    assert_command(
        &mut harness,
        "x/2 0",
        "0x00000000: 0A03 1811 261F 342D 423B 5049 5E57 6C65\n",
    );
    assert_command(
        &mut harness,
        "x/4 0",
        "0x00000000: 18110A03 342D261F 5049423B 6C655E57\n",
    );
    assert_command(&mut harness, "x/1 $08:0 2", "0x00000000: 0B 12\n");
    assert_command(&mut harness, "x/1", "Arguments missing\n");

    assert_command(&mut harness, "w/1 0 0xAA", "");
    assert_command(&mut harness, "r/1 0", " 0xAA\n");
    assert_command(&mut harness, "w/2 2 0xBEEF", "");
    assert_command(&mut harness, "r/2 2", " 0xBEEF\n");
    assert_command(&mut harness, "w/4 4 0x11223344", "");
    assert_command(&mut harness, "r/4 4", " 0x11223344\n");
    assert_command(&mut harness, "w/1 $08:0 0x55", "");
    assert_command(&mut harness, "r/1 $08:0", " 0x55\n");
    assert_command(&mut harness, "w/1 0 0x100", "Arguments overflow\n");
    assert_command(&mut harness, "w/2 0 0x10000", "Arguments overflow\n");
    assert_command(&mut harness, "w/1 0 -1", "Arguments overflow\n");
    assert_command(&mut harness, "w/1 0", "Arguments missing\n");
    assert_command(&mut harness, "w/1", "Arguments missing\n");
    assert_command(&mut harness, "w/1 foo 1", "Parse error\n");
    assert_command(&mut harness, "w/4 0 0xFFFFFFFF", "");
    assert_command(&mut harness, "r/4 0", " 0xFFFFFFFF\n");

    let mut harness = Harness::new();
    assert_command(
        &mut harness,
        "x/1 0",
        "0x00000000: 03 0A 11 18 1F 26 2D 34 3B 42 49 50 57 5E 65 6C\n",
    );
    assert_command(&mut harness, "x/1 0 3", "0x00000000: 03 0A 11\n");
    assert_command(&mut harness, "x/1 0 0", "");
    assert_command(
        &mut harness,
        "x/2 0",
        "0x00000000: 0A03 1811 261F 342D 423B 5049 5E57 6C65\n",
    );
    assert_command(
        &mut harness,
        "x/4 0",
        "0x00000000: 18110A03 342D261F 5049423B 6C655E57\n",
    );
    assert_command(&mut harness, "x/1 $08:0 2", "0x00000000: 0B 12\n");
    assert_command(&mut harness, "x/1", "Arguments missing\n");
}

#[test]
fn register_writes() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "w/r r1 42", "");
    assert_eq!(harness.core.reg(1), 42);
    assert_command(&mut harness, "print r1", " 42\n");
    assert_command(&mut harness, "w/r bad 1", "Invalid arguments\n");
    assert_command(&mut harness, "w/r r1", "Arguments missing\n");
    assert_command(&mut harness, "w/r", "Arguments missing\n");
    assert_command(&mut harness, "w/r 1 2", "Invalid arguments\n");
}

#[test]
fn symbols_and_symbol_files() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "set foo 0x1234", "");
    assert_command(&mut harness, "symbol 0x1234", " 0x00001234 = foo\n");
    assert_command(&mut harness, "set data $08:100", "");
    assert_command(&mut harness, "symbol $08:100", " 0x08:00000100 = data\n");
    assert_command(&mut harness, "symbol 0x9999", "Not found.\n");
    assert_command(&mut harness, "symbol", "Arguments missing\n");
    assert_command(&mut harness, "set foo", "Arguments missing\n");
    assert_command(&mut harness, "set 1 unknown", "Parse error\n");
    assert_command(&mut harness, "load-symbols", "Arguments missing\n");
    assert_command(
        &mut harness,
        "load-symbols a b",
        "Wrong number of arguments\n",
    );
    assert_command(
        &mut harness,
        "load-symbols /nonexistent/mgba-symbols.txt",
        "Could not open symbol file\n",
    );
    assert_command(
        &mut harness,
        "loadsyms /nonexistent/mgba-symbols.txt",
        "Could not open symbol file\n",
    );

    let path = temp_file("symbols.txt", b"00004000 from_file\n");
    let command = format!("load-symbols {}", path.display());
    assert_command(&mut harness, &command, "");
    assert_command(&mut harness, "symbol 0x4000", " 0x00004000 = from_file\n");
    remove_file(&path);

    harness.core.set_symbols_available(false);
    assert_command(&mut harness, "set foo 1", "No symbol table available.\n");
    assert_command(&mut harness, "symbol 1", "No symbol table available.\n");
    assert_command(
        &mut harness,
        "load-symbols foo",
        "No symbol table available.\n",
    );
}

#[test]
fn stack_modes_backtrace_and_finish() {
    let mut harness = Harness::new();
    let stack_help = "off           disable stack tracing (default)\n\
trace-only    enable stack tracing\n\
break-call    break on function calls\n\
break-return  break on function returns\n\
break-all     break on function calls and returns\n";
    assert_command(&mut harness, "stack", stack_help);
    assert_command(&mut harness, "stack bogus", "Invalid arguments\n");
    assert_command(&mut harness, "stack 1", "Invalid arguments\n");
    assert_command(&mut harness, "backtrace", "Stack tracing is not enabled.\n");
    assert_command(&mut harness, "finish", "Stack tracing is not enabled.\n");
    assert_command(&mut harness, "bt 1", "Stack tracing is not enabled.\n");

    harness.platform.set_stack_trace_supported(false);
    assert_command(
        &mut harness,
        "stack",
        "Stack tracing is not supported by this platform.\n",
    );
    assert_command(
        &mut harness,
        "backtrace",
        "Stack tracing is not supported by this platform.\n",
    );
    assert_command(
        &mut harness,
        "finish",
        "Stack tracing is not supported by this platform.\n",
    );
    harness.platform.set_stack_trace_supported(true);

    assert_command(&mut harness, "stack trace-only", "");
    assert_eq!(
        harness.platform.stack_trace_mode_state(),
        StackTraceMode::Enabled
    );
    assert_command(&mut harness, "stack break-call", "");
    assert_command(&mut harness, "stack break-return", "");
    assert_command(&mut harness, "stack break-all", "");
    assert_command(&mut harness, "stack off", "");
    assert_command(&mut harness, "stack trace-only", "");

    assert_command(&mut harness, "finish", "No current stack frame.\n");

    harness.seed_frames();
    harness.debugger.symbols_mut().add("func", 0x2000, -1);
    harness.debugger.symbols_mut().add("outer", 0x1000, -1);
    harness.run("stack trace-only");
    assert_command(
        &mut harness,
        "backtrace",
        "#0  func at 0x00001010 [outer+16]\n#1  outer at 0x00000900\n",
    );
    assert_command(&mut harness, "bt 1", "#0  func at 0x00001010 [outer+16]\n");
    assert_command(&mut harness, "backtrace 0", "");
    assert_command(&mut harness, "backtrace x", "Parse error\n");
    assert_command(
        &mut harness,
        "backtrace 99",
        "#0  func at 0x00001010 [outer+16]\n#1  outer at 0x00000900\n",
    );

    assert_command(&mut harness, "finish", "");
    assert!(
        harness
            .debugger
            .stack_trace()
            .get_frame(0)
            .expect("frame")
            .break_when_finished
    );
    assert!(!harness.debugger.is_paused());
}

#[test]
fn events_and_disassembly() {
    let mut harness = Harness::new();
    assert_command(
        &mut harness,
        "events",
        "VBlank in 100 cycles\nTimer in 200 cycles\n",
    );
    assert_command(&mut harness, "status", "STATUS PC=08000000\n");
    assert_command(&mut harness, "disassemble", "DIS 08000000\n");
    assert_command(&mut harness, "dis 0x100 2", "DIS 00000100\n");
    assert_command(&mut harness, "disasm 0x104", "DIS 00000104\n");
    assert_command(&mut harness, "dis foo", "Parse error\n");
    assert_command(&mut harness, "fake 5", "FAKE\n");
    assert_command(&mut harness, "f 1", "FAKE\n");
    assert_command(&mut harness, "pfake", "PFAKE\n");
    assert_command(&mut harness, "pf", "PFAKE\n");
    assert_command(&mut harness, "fake", "FAKE\n");
    assert_command(&mut harness, "fake 1 2", "Wrong number of arguments\n");
}

#[test]
fn unknown_and_invalid_commands() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "frobnicate", "Command not found\n");
    assert_command(&mut harness, "frobnicate x", "Command not found\n");
    assert_command(&mut harness, "", "Command not found\n");
    assert_command(&mut harness, "continue x", "Wrong number of arguments\n");
    assert_command(&mut harness, "QUIT", "");
    assert_eq!(harness.debugger.state(), DebuggerState::Shutdown);
    assert!(!harness.debugger.needs_callback());
}

#[test]
fn breakpoint_hit_reporting() {
    let mut harness = Harness::new();
    let point = EntryInfo {
        address: 0x100,
        point_id: Some(3),
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::Breakpoint, Some(&point));
    assert_eq!(harness.output(), "Hit breakpoint 3 at 0x00000100\n");
    assert!(harness.debugger.is_paused());

    harness.clear_output();
    let unknown = EntryInfo {
        address: 0x104,
        point_id: None,
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::Breakpoint, Some(&unknown));
    assert_eq!(harness.output(), "Hit unknown breakpoint at 0x00000104\n");

    harness.clear_output();
    harness.debugger.enter(EntryReason::Breakpoint, None);
    assert_eq!(harness.output(), "Hit breakpoint\n");

    harness.clear_output();
    harness.debugger.enter(EntryReason::Manual, None);
    harness.debugger.enter(EntryReason::Attached, None);
    assert_eq!(harness.output(), "");
}

#[test]
fn watchpoint_hit_reporting() {
    let mut harness = Harness::new();
    let write_hit = EntryInfo {
        address: 0x200,
        point_id: Some(5),
        kind: EntryKind::Watchpoint {
            old_value: 1,
            new_value: 2,
            watch_type: WatchpointType::ReadWrite,
            access_type: WatchpointType::Write,
            access_source: MemoryAccessSource::Unknown,
        },
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::Watchpoint, Some(&write_hit));
    assert_eq!(
        harness.output(),
        "Hit watchpoint 5 at 0x00000200: (new value = 0x00000002, old value = 0x00000001)\n"
    );

    harness.clear_output();
    let read_hit = EntryInfo {
        address: 0x204,
        point_id: Some(6),
        kind: EntryKind::Watchpoint {
            old_value: 1,
            new_value: 2,
            watch_type: WatchpointType::Read,
            access_type: WatchpointType::Read,
            access_source: MemoryAccessSource::Unknown,
        },
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::Watchpoint, Some(&read_hit));
    assert_eq!(
        harness.output(),
        "Hit watchpoint 6 at 0x00000204: (value = 0x00000001)\n"
    );

    harness.clear_output();
    harness.debugger.enter(EntryReason::Watchpoint, None);
    assert_eq!(harness.output(), "Hit watchpoint\n");

    harness.clear_output();
    let rw_hit = EntryInfo {
        address: 0x208,
        point_id: Some(7),
        kind: EntryKind::Watchpoint {
            old_value: 1,
            new_value: 2,
            watch_type: WatchpointType::ReadWrite,
            access_type: WatchpointType::ReadWrite,
            access_source: MemoryAccessSource::Unknown,
        },
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::Watchpoint, Some(&rw_hit));
    assert_eq!(
        harness.output(),
        "Hit watchpoint 7 at 0x00000208: (new value = 0x00000002, old value = 0x00000001)\n"
    );
}

#[test]
fn illegal_and_stack_hit_reporting() {
    let mut harness = Harness::new();
    let illegal = EntryInfo {
        address: 0x10,
        kind: EntryKind::Breakpoint {
            opcode: 0xDEAD_BEEF,
            break_type: BreakpointType::Hardware,
        },
        ..EntryInfo::default()
    };
    harness
        .debugger
        .enter(EntryReason::IllegalOp, Some(&illegal));
    assert_eq!(
        harness.output(),
        "Hit illegal opcode at 0x00000010: 0xDEADBEEF\n"
    );
    harness.clear_output();
    harness.debugger.enter(EntryReason::IllegalOp, None);
    assert_eq!(harness.output(), "Hit illegal opcode\n");

    harness.run("stack trace-only");
    harness.push_frame(0x1010, 0x2000, true);
    harness.debugger.symbols_mut().add("func", 0x2000, -1);
    harness.clear_output();
    let interrupt = EntryInfo {
        address: 0x100,
        kind: EntryKind::StackTrace {
            trace_type: StackTraceMode::BreakOnCall,
        },
        ..EntryInfo::default()
    };
    harness.debugger.enter(EntryReason::Stack, Some(&interrupt));
    assert_eq!(
        harness.output(),
        "Hit interrupt at at 0x00000100\n#0  func at 0x00001010\n"
    );

    harness.debugger.stack_trace_mut().clear();
    harness.push_frame(0x1010, 0x2000, false);
    harness.clear_output();
    let call = EntryInfo {
        address: 0x100,
        kind: EntryKind::StackTrace {
            trace_type: StackTraceMode::BreakOnCall,
        },
        ..EntryInfo::default()
    };
    harness.debugger.enter(EntryReason::Stack, Some(&call));
    assert_eq!(
        harness.output(),
        "Hit function call at at 0x00000100\n#0  func at 0x00001010\n"
    );

    harness.clear_output();
    let ret = EntryInfo {
        address: 0x100,
        kind: EntryKind::StackTrace {
            trace_type: StackTraceMode::BreakOnReturn,
        },
        ..EntryInfo::default()
    };
    harness.debugger.enter(EntryReason::Stack, Some(&ret));
    assert_eq!(
        harness.output(),
        "Hit function return at at 0x00000100\n#0  func at 0x00001010\n"
    );

    harness.clear_output();
    harness.debugger.enter(EntryReason::Stack, None);
    assert_eq!(
        harness.output(),
        "Hit function call or return\n#0  func at 0x00001010\n"
    );
}

#[test]
fn command_line_history_comments_and_quit() {
    let mut harness = Harness::new();
    harness.run_session(&["status"]);
    assert_eq!(harness.output(), "STATUS PC=08000000\nSTATUS PC=08000000\n");

    harness.clear_output();
    harness.run_session(&["continue"]);
    assert_eq!(harness.output(), "");
    assert!(!harness.debugger.is_paused());

    harness.clear_output();
    harness.run_session(&[""]);
    assert_eq!(harness.output(), "STATUS PC=08000000\n");
    assert_eq!(
        harness.io.history(),
        vec!["status".to_string(), "continue".to_string()]
    );

    harness.clear_output();
    harness.run_session(&["# a comment", "continue"]);
    assert_eq!(harness.output(), "STATUS PC=08000000\n");
    harness.clear_output();
    harness.run_session(&["continue"]);
    assert_eq!(harness.output(), "");
    assert_eq!(
        harness.io.history(),
        vec![
            "status".to_string(),
            "continue".to_string(),
            "# a comment".to_string(),
            "continue".to_string(),
            "continue".to_string()
        ]
    );

    harness.clear_output();
    harness.run_session(&["quit"]);
    assert_eq!(harness.output(), "STATUS PC=08000000\n");
    assert_eq!(harness.debugger.state(), DebuggerState::Shutdown);
}

#[test]
fn command_line_shutdown_on_closed_input() {
    let mut harness = Harness::new();
    harness.io.close_input();
    harness.debugger.set_paused(true);
    harness.debugger.run_command_line(0);
    assert_eq!(harness.output(), "STATUS PC=08000000\n");
    assert_eq!(harness.debugger.state(), DebuggerState::Shutdown);
}

#[test]
fn tab_completion_matches_c_algorithm() {
    let mut harness = Harness::new();
    let cases = [
        ("b", "acktrace "),
        ("br", "eak "),
        ("bre", "ak "),
        ("c", "ontinue "),
        ("co", "ntinue "),
        ("e", "nable "),
        ("h", "elp "),
        ("q", "uit "),
        ("se", "t "),
        ("sy", "mbol "),
        ("x", "/"),
        ("x/", "1 "),
    ];
    for (token, expected) in cases {
        harness.io.clear_appends();
        let result = harness.debugger.tab_complete(token, true, token.len());
        assert!(result, "token {token} should complete");
        assert_eq!(harness.io.appends(), expected, "token {token}");
    }
    harness.io.clear_appends();
    assert!(!harness.debugger.tab_complete("", true, 0));
    assert!(!harness.debugger.tab_complete("zzz", true, 3));
    assert_eq!(harness.io.appends(), "");
}

#[test]
fn source_runs_script_engine() {
    let path = temp_file("script.mrc", b"print 1+1\nstatus\n");
    let mut harness = Harness::new();
    let mut bridge = ScriptBridge::new();
    assert!(bridge.install(CliScriptEngine::new()));
    harness.debugger.set_scripting_host(Box::new(bridge));
    assert_command(
        &mut harness,
        &format!("source {}", path.display()),
        " 2\nSTATUS PC=08000000\n",
    );
    assert_command(
        &mut harness,
        ". /nonexistent/mgba-script.mrc",
        "Failed to load script\n",
    );
    assert_command(&mut harness, "source", "Needs a filename\n");
    remove_file(&path);

    let mut harness = Harness::new();
    assert_command(
        &mut harness,
        "source /nonexistent/mgba-script.mrc",
        "Failed to load script\n",
    );
    assert_command(&mut harness, "source", "Needs a filename\n");
}

#[test]
fn cli_script_engine_splits_long_lines_and_runs_commands() {
    let mut engine = CliScriptEngine::new();
    assert!(engine.is_script("test.mrc", b""));
    assert!(!engine.is_script("test.lua", b""));
    let mut data = b"print 1\n".to_vec();
    data.extend(std::iter::repeat_n(b'a', 300));
    data.push(b'\n');
    assert!(engine.load_script("test.mrc", &data));
    assert_eq!(engine.statements().len(), 3);
    assert_eq!(engine.statements()[0], "print 1");
    assert_eq!(engine.statements()[1].len(), 255);
    assert_eq!(engine.statements()[2].len(), 45);

    let mut harness = Harness::new();
    let mut bridge = ScriptBridge::new();
    bridge.install(engine);
    harness.debugger.set_scripting_host(Box::new(bridge));
    harness.run("source /nonexistent/mgba-script.mrc");
    assert_eq!(harness.output(), "Failed to load script\n");
}

#[test]
fn backend_scripting_and_history() {
    let backend = MemoryBackend::with_input("one\n\ntwo");
    assert_eq!(backend.history(), Vec::<String>::new());
    let mut backend_mut = backend.clone();
    assert_eq!(backend_mut.poll(0), 1);
    assert_eq!(backend_mut.readline().as_deref(), Some("one"));
    assert_eq!(backend_mut.readline().as_deref(), Some("\n"));
    assert_eq!(backend_mut.poll(0), 1);
    assert_eq!(backend_mut.readline().as_deref(), Some("two"));
    assert_eq!(backend_mut.poll(0), 0);
    backend_mut.history_append("one");
    assert_eq!(backend_mut.history_last().as_deref(), Some("one"));
    backend.close_input();
    assert_eq!(backend_mut.poll(1), -1);

    let path = temp_file("history.log", b"");
    {
        let mut stdio = StdioBackend::with_history_path(&path);
        stdio.history_append("first");
        stdio.history_append("second");
        stdio.deinit();
    }
    let mut stdio = StdioBackend::with_history_path(&path);
    stdio.init();
    assert_eq!(stdio.history(), ["first".to_string(), "second".to_string()]);
    assert_eq!(stdio.history_last().as_deref(), Some("second"));
    remove_file(&path);
}

#[test]
fn debugger_accessors_and_custom_hooks() {
    let mut harness = Harness::new();
    assert_eq!(
        harness.debugger.core().read_register("pc"),
        Some(0x0800_0000)
    );
    assert_eq!(
        harness.debugger.platform().stack_trace_mode(),
        Some(StackTraceMode::Disabled)
    );
    assert_eq!(harness.debugger.symbols().len(), 0);
    assert!(harness.debugger.stack_trace().depth() == 0);
    harness.debugger.continue_execution();
    assert!(!harness.debugger.needs_callback());
    harness.debugger.custom();
    assert_eq!(harness.debugger.state(), DebuggerState::Callback);
    harness.debugger.set_needs_callback(true);
    harness.debugger.update_paused();
    assert_eq!(harness.debugger.state(), DebuggerState::Callback);
    harness.debugger.set_paused(true);
    harness.debugger.update_paused();
    assert_eq!(harness.debugger.state(), DebuggerState::Paused);
    harness.debugger.interrupt();
    harness
        .debugger
        .attach_backend(Box::new(MemoryBackend::new()));
    assert_eq!(harness.debugger.state(), DebuggerState::Paused);
}

#[test]
fn trace_runs_and_reports() {
    let mut harness = Harness::new();
    assert_command(&mut harness, "trace", "Arguments missing\n");
    assert_command(&mut harness, "trace -1", "Invalid arguments\n");
    assert_command(&mut harness, "trace x", "Parse error\n");
    assert_command(&mut harness, "trace 0", "");
    assert!(!harness.debugger.needs_callback());

    assert_command(&mut harness, "trace 2", "TRACE 08000000\n");
    assert!(harness.debugger.needs_callback());
    assert!(!harness.debugger.is_paused());

    harness.clear_output();
    harness.debugger.custom();
    assert_eq!(harness.output(), "TRACE 08000000\n");
    assert!(harness.debugger.needs_callback());
    harness.clear_output();
    harness.debugger.custom();
    assert_eq!(harness.output(), "");
    assert!(harness.debugger.needs_callback());
    assert!(harness.debugger.is_paused());
}

#[test]
fn trace_output_file() {
    let path = temp_file("trace.log", b"");
    let mut harness = Harness::new();
    let command = format!("trace 2 {}", path.display());
    assert_command(&mut harness, &command, "");
    assert_eq!(
        fs::read_to_string(&path).expect("trace file"),
        "TRACE 08000000\n"
    );
    harness.debugger.custom();
    assert_eq!(
        fs::read_to_string(&path).expect("trace file"),
        "TRACE 08000000\nTRACE 08000000\n"
    );
    remove_file(&path);
}

#[test]
fn exit_status_and_deinit_paths() {
    let mut harness = Harness::new();
    harness.debugger.deinit();
    assert_eq!(harness.debugger.state(), DebuggerState::Running);
}
