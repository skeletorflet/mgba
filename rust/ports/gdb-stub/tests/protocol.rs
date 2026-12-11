//! Rust-only protocol tests: framing, checksums, registers, memory,
//! breakpoints, `vCont`, `vFile`, error paths and the debugger state machine.

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use gdb_stub::{
    ArmCpu, Breakpoint, BreakpointType, Debugger, DebuggerCore, DebuggerModule, DebuggerPlatform,
    DebuggerState, EntryInfo, EntryKind, EntryReason, GdbAckState, GdbStub, GdbWatchpointsBehavior,
    MEMORY_MAPPED, MEMORY_READ, MEMORY_WRITE, MemoryBlock, StackFrame, StackTrace, Watchpoint,
    WatchpointType,
};
use support::{FakeCore, frame, hex32_le};

fn command(stub: &mut GdbStub<FakeCore>, payload: &[u8]) -> Vec<u8> {
    let packet = frame(payload);
    assert_eq!(stub.parse_message(&packet), packet.len());
    stub.outgoing.clone()
}

fn assert_reply(stub: &mut GdbStub<FakeCore>, payload: &[u8], expected: &[u8]) {
    assert_eq!(
        command(stub, payload),
        expected,
        "reply to {}",
        String::from_utf8_lossy(payload)
    );
}

#[test]
fn framing_and_checksums() {
    let mut stub = GdbStub::new(FakeCore::new());

    assert_reply(&mut stub, b"?", b"S02");
    assert_eq!(stub.last_bytes, b"$S02#b5");

    // Bad checksum is rejected with a nak.
    assert_eq!(stub.parse_message(b"$?#00"), 5);
    assert_eq!(stub.last_bytes, b"-");
    assert_eq!(stub.outgoing, b"S02");

    // Missing checksum digits.
    assert_eq!(stub.parse_message(b"$?#"), 3);
    assert_eq!(stub.last_bytes, b"-");
    assert_eq!(stub.parse_message(b"$?#0"), 4);
    assert_eq!(stub.last_bytes, b"-");

    // Missing terminator.
    assert_eq!(stub.parse_message(b"$?"), 2);
    assert_eq!(stub.last_bytes, b"-");

    // Arbitrary leading byte is nacked.
    assert_eq!(stub.parse_message(b"x?#00"), 1);
    assert_eq!(stub.last_bytes, b"-");

    // Acknowledgements update the ack state.
    assert_eq!(stub.parse_message(b"+"), 1);
    assert_eq!(stub.line_ack, GdbAckState::Received);
    assert_eq!(stub.parse_message(b"-"), 1);
    assert_eq!(stub.line_ack, GdbAckState::NakReceived);
}

#[test]
fn no_ack_mode_stops_acknowledgements() {
    let mut stub = GdbStub::new(FakeCore::new());
    assert_reply(&mut stub, b"QStartNoAckMode", b"OK");
    assert_eq!(stub.line_ack, GdbAckState::Off);

    let packet = frame(b"?");
    assert_eq!(stub.parse_message(&packet), packet.len());
    assert_eq!(stub.outgoing, b"S02");
    // No leading '+' in no-ack mode.
    assert_eq!(stub.last_bytes, b"$S02#b5");
}

#[test]
fn registers_round_trip() {
    let mut stub = GdbStub::new(FakeCore::new());

    let mut payload = String::from("G");
    for register in 0..16u32 {
        payload.push_str(&hex32_le(0x1111_1111u32.wrapping_mul(register + 1)));
    }
    assert_reply(&mut stub, payload.as_bytes(), b"OK");
    assert_eq!(stub.core().cpu.gprs[0], 0x1111_1111);
    // ARM mode PC write prefetched two instructions past the supplied value.
    assert_eq!(stub.core().cpu.gprs[15] as u32, 0x1011_1114);

    // G is the numeric value of each big-endian hex string (no byteswap).
    let reply = command(&mut stub, b"g");
    let text = String::from_utf8(reply).expect("utf8 reply");
    assert_eq!(text.len(), 17 * 8);
    assert_eq!(&text[0..8], "11111111");
    assert_eq!(&text[15 * 8..16 * 8], "10111110");

    // P swaps the value into target byte order.
    assert_reply(&mut stub, b"P0=efbeadde", b"OK");
    assert_eq!(stub.core().cpu.gprs[0], 0xdead_beef_u32 as i32);
    assert_reply(&mut stub, b"p0", b"efbeadde");

    assert_reply(&mut stub, b"P19=1f000000", b"OK");
    assert_eq!(stub.core().cpu.cpsr, 0x1f);
    assert_reply(&mut stub, b"p19", b"1f000000");

    // PC reads back as gprs[15] minus the instruction size.
    stub.core_mut().cpu.gprs[15] = 0x100;
    stub.core_mut().cpu.cpsr = 0;
    assert_reply(&mut stub, b"pf", b"fc000000");
    stub.core_mut().cpu.cpsr = 1 << 5;
    assert_reply(&mut stub, b"pf", b"fe000000");

    // Unknown register numbers reply with an empty packet.
    assert_reply(&mut stub, b"p10", b"");
    assert_reply(&mut stub, b"P10=00000000", b"");
}

#[test]
fn memory_access_and_binary_escape() {
    let mut stub = GdbStub::new(FakeCore::new());

    assert_reply(&mut stub, b"m0,8", b"030a11181f262d34");
    assert_reply(&mut stub, b"M0,4:deadbeef", b"OK");
    assert_reply(&mut stub, b"m0,4", b"deadbeef");

    // 0x7d escapes the next byte with bit 5 toggled.
    let payload = [b"X4,3:".as_slice(), &[0x7D, 0x2A, 0x01, 0xFF]].concat();
    assert_reply(&mut stub, &payload, b"OK");
    assert_eq!(&stub.core().ram[4..7], &[0x0A, 0x01, 0xFF]);

    let expected: String = (0..4)
        .map(|offset| {
            let address = (0xFFFF_FFFCu32.wrapping_add(offset) as usize) & (support::RAM_SIZE - 1);
            format!("{:02x}", stub.core().ram[address])
        })
        .collect();
    assert_reply(&mut stub, b"mfffffffc,4", expected.as_bytes());
    assert_reply(&mut stub, b"M0,201:00", b"E06");
    assert_reply(&mut stub, b"m0,201", b"E06");
    assert_reply(&mut stub, b"X0,201:00", b"E06");
}

#[test]
fn breakpoints_and_watchpoints() {
    let mut stub = GdbStub::new(FakeCore::new());

    assert_reply(&mut stub, b"Z0,100,4", b"OK");
    assert_reply(&mut stub, b"Z1,104,2", b"OK");
    assert_eq!(stub.core().breakpoint_count(), 2);
    assert_eq!(stub.core().breakpoints[0].address, 0x100);
    assert_eq!(
        stub.core().breakpoints[0].break_type,
        BreakpointType::Hardware
    );
    assert_eq!(stub.core().breakpoints[1].address, 0x104);

    assert_reply(&mut stub, b"Z2,200,4", b"OK");
    assert_reply(&mut stub, b"Z3,204,4", b"OK");
    assert_reply(&mut stub, b"Z4,208,4", b"OK");
    assert_eq!(stub.core().watchpoint_count(), 3);
    assert_eq!(
        stub.core().watchpoints[0].watch_type,
        WatchpointType::WriteChange
    );
    assert_eq!(stub.core().watchpoints[1].watch_type, WatchpointType::Read);
    assert_eq!(
        stub.core().watchpoints[2].watch_type,
        WatchpointType::ReadWrite
    );

    // Unknown breakpoint type replies with an empty packet.
    assert_reply(&mut stub, b"Z5,20c,4", b"");

    assert_reply(&mut stub, b"z0,100,4", b"OK");
    assert_eq!(stub.core().breakpoint_count(), 1);
    assert_reply(&mut stub, b"z2,200,4", b"OK");
    assert_eq!(stub.core().watchpoint_count(), 2);

    // `z` always acknowledges, even for unknown types.
    assert_reply(&mut stub, b"z9,0,0", b"OK");
}

#[test]
fn continue_step_and_vcont() {
    let mut stub = GdbStub::new(FakeCore::new());
    stub.core_mut().cpu.gprs[15] = 0x100;

    // `s` steps and reports SIGTRAP.
    assert_reply(&mut stub, b"s", b"S05");
    assert_eq!(stub.core().cpu.gprs[15], 0x104);

    // `c` produces no packet of its own.
    let before = stub.outgoing.clone();
    let packet = frame(b"c");
    assert_eq!(stub.parse_message(&packet), packet.len());
    assert_eq!(stub.outgoing, before);
    assert!(!stub.is_paused);
    assert!(stub.needs_callback);
    assert_eq!(stub.last_bytes, b"+");

    // vCont;s is equivalent to `s`; vCont;c to `c`.
    assert_reply(&mut stub, b"vCont;s:1", b"S05");
    assert_eq!(stub.core().cpu.gprs[15], 0x108);
    let before = stub.outgoing.clone();
    let packet = frame(b"vCont;c");
    assert_eq!(stub.parse_message(&packet), packet.len());
    assert_eq!(stub.outgoing, before);
    assert!(!stub.is_paused);
    assert_reply(&mut stub, b"vCont?", b"vCont;c;s");

    // A step from RAM into the BIOS installs a temporary breakpoint and
    // continues instead of reporting SIGTRAP.
    stub.core_mut().jump_into_bios = true;
    stub.core_mut().cpu.gprs[15] = 0x4000;
    stub.core_mut().cpu.cpsr = 0;
    let before = stub.outgoing.clone();
    let packet = frame(b"s");
    assert_eq!(stub.parse_message(&packet), packet.len());
    assert_eq!(stub.outgoing, before);
    assert_eq!(stub.core().breakpoint_count(), 1);
    assert!(stub.core().breakpoints[0].is_temporary);
    assert_eq!(stub.core().breakpoints[0].address, 0x4000);
    assert!(!stub.is_paused);
}

#[test]
fn qxfer_and_memory_map() {
    let mut stub = GdbStub::new(FakeCore::new());
    let reply = command(&mut stub, b"qXfer:features:read:target.xml:0,1000");
    assert_eq!(reply[0], b'l');
    assert!(reply.windows(7).any(|window| window == b"<target"));

    let start = reply.len() - 1;
    let offset = format!("{start:x}");
    let request = format!("qXfer:features:read:target.xml:{offset},10");
    let tail = command(&mut stub, request.as_bytes());
    assert_eq!(tail[0], b'l');
    assert_eq!(tail.len(), 1);

    assert_reply(&mut stub, b"qXfer:features:read:target.xml:9000,10", b"E06");

    stub.core_mut().blocks = vec![
        MemoryBlock {
            id: 0,
            start: 0x0200_0000,
            end: 0x0201_0000,
            size: 0x1_0000,
            flags: MEMORY_READ | MEMORY_WRITE | MEMORY_MAPPED,
        },
        MemoryBlock {
            id: 1,
            start: 0x0800_0000,
            end: 0x0800_4000,
            size: 0x4000,
            flags: MEMORY_READ | MEMORY_MAPPED,
        },
    ];
    let reply = command(&mut stub, b"qXfer:memory-map:read::0,1000");
    let text = String::from_utf8_lossy(&reply[1..]);
    assert_eq!(reply[0], b'l');
    assert!(text.contains("<memory type=\"ram\" start=\"0x02000000\" length=\"0x00010000\"/>"));
    assert!(text.contains("<memory type=\"rom\" start=\"0x08000000\" length=\"0x00004000\"/>"));
}

#[test]
fn vfile_responses() {
    let mut stub = GdbStub::new(FakeCore::new());
    assert_reply(&mut stub, b"vFile:setfs:0", b"F0");
    assert_reply(&mut stub, b"vFile:close:3", b"F0");
    assert_reply(&mut stub, b"vFile:open:2f746d70,0,0", b"F-1,2");
    assert_reply(&mut stub, b"vFile:unlink:2f746d70", b"F-1,2");
    assert_reply(&mut stub, b"vFile:pread:3,10,0", b"F-1,9");
    assert_reply(&mut stub, b"vFile:pwrite:3,0,00", b"F-1,9");
    assert_reply(&mut stub, b"vFile:bogus", b"");
}

#[test]
fn restart_resets_the_core() {
    let mut stub = GdbStub::new(FakeCore::new());
    assert_reply(&mut stub, b"R00", b"OK");
    assert_eq!(stub.core().resets, 1);
    assert_reply(&mut stub, b"R", b"OK");
    assert_eq!(stub.core().resets, 2);
}

#[test]
fn errors_and_unknown_commands() {
    let mut stub = GdbStub::new(FakeCore::new());
    assert_reply(&mut stub, b"k", b"E07");
    assert_reply(&mut stub, b"qBogus", b"");
    assert_reply(&mut stub, b"VAnything", b"");
    assert_reply(&mut stub, b"x", b"E07");
}

#[test]
fn attach_pauses_and_double_replies() {
    use std::io::Write;
    let _guard = support::test_lock();

    let mut stub = GdbStub::new(FakeCore::new());
    let port = support::free_port();
    stub.listen(port, None, GdbWatchpointsBehavior::StandardLogic)
        .expect("listen");
    let mut client = support::connect(port);
    // Accept and consume the attach entry.
    stub.update(0);
    assert!(stub.is_connected());
    assert!(stub.is_paused);

    let packet = frame(b"vAttach;1");
    client.write_all(&packet).expect("write");
    stub.update(0);
    assert!(stub.is_paused);
    let first = support::try_read_packet(&mut client).expect("first stop reply");
    let second = support::try_read_packet(&mut client).expect("second stop reply");
    assert_eq!(first, b"$S02#b5");
    assert_eq!(second, first);
}

#[test]
fn stop_reply_variants() {
    let mut stub = GdbStub::new(FakeCore::new());

    // Manual / illegal-op stops.
    assert_stop(&mut stub, EntryReason::Manual, None, b"S02");
    assert_stop(&mut stub, EntryReason::IllegalOp, None, b"S04");

    // Breakpoint without negotiated swbreak/hwbreak.
    let info = EntryInfo {
        kind: EntryKind::Breakpoint {
            opcode: 0,
            break_type: BreakpointType::Hardware,
        },
        ..EntryInfo::default()
    };
    assert_stop(&mut stub, EntryReason::Breakpoint, Some(&info), b"S05k");

    // After qSupported advertises both, breakpoint replies use T packets.
    assert_reply(
        &mut stub,
        b"qSupported:swbreak+;hwbreak+",
        b"swbreak+;hwbreak+;qXfer:features:read+;qXfer:memory-map:read+;QStartNoAckMode+",
    );
    assert_stop(
        &mut stub,
        EntryReason::Breakpoint,
        Some(&info),
        b"T05hwbreak:;",
    );
    let software = EntryInfo {
        kind: EntryKind::Breakpoint {
            opcode: 0,
            break_type: BreakpointType::Software,
        },
        ..EntryInfo::default()
    };
    assert_stop(
        &mut stub,
        EntryReason::Breakpoint,
        Some(&software),
        b"T05swbreak:;",
    );

    // Watchpoint variants.
    for (watch_type, expected) in [
        (WatchpointType::Write, &b"T05watch:00000100;"[..]),
        (WatchpointType::WriteChange, &b"T05watch:00000100;"[..]),
        (WatchpointType::Read, &b"T05rwatch:00000100;"[..]),
        (WatchpointType::ReadWrite, &b"T05awatch:00000100;"[..]),
        (WatchpointType::Change, &b"T05:00000100;"[..]),
    ] {
        let info = EntryInfo {
            address: 0x100,
            kind: EntryKind::Watchpoint {
                old_value: 0,
                new_value: 1,
                watch_type,
                access_type: watch_type,
                access_source: gdb_stub::MemoryAccessSource::Unknown,
            },
            ..EntryInfo::default()
        };
        assert_stop(&mut stub, EntryReason::Watchpoint, Some(&info), expected);
    }

    // Attached and stack entries emit nothing.
    let before = stub.last_bytes.clone();
    stub.enter(EntryReason::Attached, None);
    assert_eq!(stub.last_bytes, before);
    stub.enter(EntryReason::Stack, None);
    assert_eq!(stub.last_bytes, before);
}

fn assert_stop(
    stub: &mut GdbStub<FakeCore>,
    reason: EntryReason,
    info: Option<&EntryInfo>,
    expected: &[u8],
) {
    stub.enter(reason, info);
    assert_eq!(stub.outgoing, expected, "stop reply for {reason:?}");
    assert_eq!(stub.last_bytes, frame(expected));
}

/* ---- Debugger state machine. ---- */

struct Recorder {
    events: Rc<RefCell<Vec<String>>>,
    paused: bool,
    needs: bool,
}

impl Recorder {
    fn new() -> (Self, Rc<RefCell<Vec<String>>>) {
        let events = Rc::new(RefCell::new(Vec::new()));
        (
            Self {
                events: Rc::clone(&events),
                paused: false,
                needs: false,
            },
            events,
        )
    }
}

impl DebuggerModule for Recorder {
    fn init(&mut self) {
        self.events.borrow_mut().push("init".to_owned());
    }

    fn deinit(&mut self) {
        self.events.borrow_mut().push("deinit".to_owned());
    }

    fn paused(&mut self, timeout_ms: i32) {
        self.events
            .borrow_mut()
            .push(format!("paused:{timeout_ms}"));
    }

    fn update(&mut self) {
        self.events.borrow_mut().push("update".to_owned());
    }

    fn entered(&mut self, reason: EntryReason, info: Option<&EntryInfo>) {
        self.events
            .borrow_mut()
            .push(format!("entered:{reason:?}:{}", info.is_some()));
    }

    fn custom(&mut self) {
        self.events.borrow_mut().push("custom".to_owned());
    }

    fn interrupt(&mut self) {
        self.events.borrow_mut().push("interrupt".to_owned());
    }

    fn is_paused(&self) -> bool {
        self.paused
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.events
            .borrow_mut()
            .push(format!("set_paused:{paused}"));
    }

    fn needs_callback(&self) -> bool {
        self.needs
    }

    fn set_needs_callback(&mut self, needs: bool) {
        self.needs = needs;
        self.events.borrow_mut().push(format!("set_needs:{needs}"));
    }
}

struct NullPlatform;

impl DebuggerPlatform for NullPlatform {}

#[test]
fn debugger_module_lifecycle() {
    let mut debugger = Debugger::new();
    let mut core = FakeCore::new();
    let mut platform = NullPlatform;
    assert_eq!(debugger.state, DebuggerState::Created);

    let (module, events) = Recorder::new();
    let id = debugger.attach_module(Box::new(module));
    // Created state does not initialise the module yet.
    assert!(events.borrow().is_empty());

    debugger.state = DebuggerState::Running;
    let (second, second_events) = Recorder::new();
    debugger.attach_module(Box::new(second));
    assert_eq!(&*second_events.borrow(), &["init".to_owned()]);

    debugger.update();
    assert!(events.borrow().iter().any(|event| event == "update"));

    debugger.enter(&mut platform, EntryReason::Manual, None);
    assert_eq!(debugger.state, DebuggerState::Paused);
    assert!(
        events
            .borrow()
            .iter()
            .any(|event| event == "entered:Manual:false")
    );

    // Paused modules receive the timeout; clearing the pause resumes running.
    debugger.run_timeout(&mut core, &mut platform, 7);
    assert!(events.borrow().iter().any(|event| event == "paused:7"));

    debugger.interrupt();
    assert!(events.borrow().iter().any(|event| event == "interrupt"));

    // A target module alone is entered.
    let target_events = Rc::clone(&events);
    let target = EntryInfo {
        target: Some(id),
        ..EntryInfo::default()
    };
    debugger.enter(&mut platform, EntryReason::Breakpoint, Some(&target));
    assert!(
        target_events
            .borrow()
            .iter()
            .any(|event| event == "entered:Breakpoint:true")
    );

    for module in &mut debugger.modules {
        module.set_paused(false);
    }
    debugger.update_paused();
    debugger.set_needs_callback(0, true);
    assert_eq!(debugger.state, DebuggerState::Callback);
    let before = core.cpu.gprs[15];
    debugger.run_timeout(&mut core, &mut platform, 0);
    assert_ne!(core.cpu.gprs[15], before);
    assert!(events.borrow().iter().any(|event| event == "custom"));
    debugger.set_needs_callback(0, false);

    debugger.deinit(&mut platform);
    assert!(events.borrow().iter().any(|event| event == "deinit"));
    assert!(debugger.is_shutdown());

    let detached = debugger.detach_module(1);
    assert!(detached.is_some());
    assert_eq!(debugger.modules.len(), 1);
    assert!(debugger.detach_module(99).is_none());
}

#[test]
fn debugger_stack_trace_and_lookup() {
    struct LookupPlatform;
    impl DebuggerPlatform for LookupPlatform {
        fn lookup_identifier(
            &mut self,
            _core: &mut dyn DebuggerCore,
            name: &str,
        ) -> Option<(i32, i32)> {
            (name == "special").then_some((42, 3))
        }
    }

    let mut debugger = Debugger::new();
    let mut core = FakeCore::new();
    let mut platform = LookupPlatform;
    assert_eq!(
        debugger.lookup_identifier(&mut core, &mut platform, "special"),
        Some((42, 3))
    );
    assert_eq!(
        debugger.lookup_identifier(&mut core, &mut platform, "missing"),
        None
    );

    debugger.stack_trace.registers_size = 8;
    let frame = StackFrame {
        entry_address: 0x100,
        regs: vec![1, 2, 3, 4, 5, 6, 7, 8],
        ..StackFrame::default()
    };
    debugger.stack_trace.push(frame.clone());
    debugger
        .stack_trace
        .set_formatter(Box::new(|frame| format!("pc={:08x}", frame.entry_address)));
    assert_eq!(
        debugger.stack_trace.format_registers(&frame),
        Some("pc=00000100".to_owned())
    );
    debugger.stack_trace.clear();
    assert!(debugger.stack_trace.stack.is_empty());

    let empty = StackTrace::new();
    assert_eq!(empty.registers_size, 0);
}

#[test]
fn debugger_platform_stack_trace_mode() {
    struct TracePlatform;
    impl DebuggerPlatform for TracePlatform {
        fn get_stack_trace_mode(&self) -> gdb_stub::StackTraceMode {
            gdb_stub::StackTraceMode::BreakOnBoth
        }
        fn has_breakpoints(&self) -> bool {
            true
        }
        fn check_breakpoints(&mut self, core: &mut dyn DebuggerCore) {
            core.cpu().gprs[0] += 1;
        }
    }

    let mut debugger = Debugger::new();
    debugger.state = DebuggerState::Running;
    let mut core = FakeCore::new();
    let mut platform = TracePlatform;
    debugger.run_timeout(&mut core, &mut platform, 0);
    assert_eq!(core.cpu.gprs[0], 1);
    assert_eq!(
        platform.get_stack_trace_mode(),
        gdb_stub::StackTraceMode::BreakOnBoth
    );

    // Created and shutdown states do nothing.
    debugger.state = DebuggerState::Created;
    debugger.run_timeout(&mut core, &mut platform, 0);
    assert_eq!(core.cpu.gprs[0], 1);
    debugger.state = DebuggerState::Shutdown;
    debugger.run_timeout(&mut core, &mut platform, 0);
    assert_eq!(core.cpu.gprs[0], 1);

    // Breakpoint bookkeeping helpers on the core trait are exercised through
    // the stub tests; ensure the default CPU helpers behave.
    let mut cpu = ArmCpu::new();
    cpu.gprs[15] = 0x100;
    cpu.write_pc();
    assert_eq!(cpu.gprs[15], 0x104);
    assert_eq!(cpu.read_pc(), 0x100);
    cpu.execution_mode = gdb_stub::ExecutionMode::Thumb;
    cpu.write_pc();
    assert_eq!(cpu.gprs[15], 0x106);
    cpu.cpsr = 1 << 5;
    assert_eq!(cpu.read_pc(), 0x104);
}

#[test]
fn breakpoint_and_watchpoint_defaults() {
    let breakpoint = Breakpoint::default();
    assert_eq!(breakpoint.break_type, BreakpointType::Hardware);
    assert!(!breakpoint.disabled);
    let watchpoint = Watchpoint::default();
    assert_eq!(watchpoint.watch_type, WatchpointType::Write);
}
