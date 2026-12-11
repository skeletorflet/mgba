//! Differential tests: drive the C oracle and the Rust stub over loopback
//! sockets with identical packet sequences and compare every reply.

mod support;

use std::ffi::c_void;
use std::io::Write;
use std::net::TcpStream;
use std::time::Duration;

use gdb_stub::{
    GdbStub, GdbWatchpointsBehavior, MEMORY_MAPPED, MEMORY_READ, MEMORY_WRITE, MemoryBlock,
};
use support::{FakeCore, connect, exchange_rust, frame, free_port, hex32_le, try_read_packet};

unsafe extern "C" {
    fn oracle_gdb_new() -> *mut c_void;
    fn oracle_gdb_free(handle: *mut c_void);
    fn oracle_gdb_listen(handle: *mut c_void, port: i32, watchpoints_behavior: i32) -> i32;
    fn oracle_gdb_update(handle: *mut c_void) -> i32;
    fn oracle_gdb_set_block(handle: *mut c_void, index: usize, start: u32, end: u32, flags: u32);
    fn oracle_gdb_set_block_count(handle: *mut c_void, count: usize);
    fn oracle_gdb_enter_break(handle: *mut c_void, address: i32, break_type: i32);
    fn oracle_gdb_enter_watch(handle: *mut c_void, address: i32, watch_type: i32);
    fn oracle_gdb_enter_manual(handle: *mut c_void);
    fn oracle_gdb_enter_illegal(handle: *mut c_void);
    fn oracle_gdb_breakpoint_count(handle: *mut c_void) -> usize;
    fn oracle_gdb_watchpoint_count(handle: *mut c_void) -> usize;
    fn oracle_gdb_breakpoint_at(
        handle: *mut c_void,
        index: usize,
        address: *mut u32,
        break_type: *mut i32,
    ) -> i32;
    fn oracle_gdb_watchpoint_at(
        handle: *mut c_void,
        index: usize,
        min_address: *mut u32,
        max_address: *mut u32,
        watch_type: *mut i32,
    ) -> i32;
    fn oracle_gdb_get_gpr(handle: *mut c_void, index: u32) -> u32;
    fn oracle_gdb_get_cpsr(handle: *mut c_void) -> u32;
    fn oracle_gdb_get_ram(handle: *mut c_void, address: u32) -> u8;
}

fn exchange_c(handle: *mut c_void, client: &mut TcpStream, packet: &[u8]) -> Vec<u8> {
    client.write_all(packet).expect("write packet");
    for _ in 0..4000 {
        // SAFETY: the handle comes from oracle_gdb_new and outlives this call.
        unsafe { oracle_gdb_update(handle) };
        if let Some(reply) = try_read_packet(client) {
            return reply;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    panic!("C stub did not reply");
}

struct Pair {
    oracle: *mut c_void,
    c_client: TcpStream,
    stub: GdbStub<FakeCore>,
    r_client: TcpStream,
}

impl Pair {
    fn new(watchpoints_behavior: i32) -> Self {
        // SAFETY: all pointers are created and used within this test process.
        let oracle = unsafe { oracle_gdb_new() };
        assert!(!oracle.is_null());
        let c_port = free_port();
        assert_eq!(
            unsafe { oracle_gdb_listen(oracle, i32::from(c_port), watchpoints_behavior) },
            1
        );
        let c_client = connect(c_port);

        let mut stub = GdbStub::new(FakeCore::new());
        let r_port = free_port();
        stub.listen(
            r_port,
            None,
            if watchpoints_behavior == 0 {
                GdbWatchpointsBehavior::StandardLogic
            } else {
                GdbWatchpointsBehavior::OverrideLogicAnyWrite
            },
        )
        .expect("rust listen");
        let r_client = connect(r_port);
        // Accept the client on both stubs before any stop reply is injected.
        // SAFETY: the oracle handle is live.
        unsafe { oracle_gdb_update(oracle) };
        stub.update(0);
        Self {
            oracle,
            c_client,
            stub,
            r_client,
        }
    }

    fn compare(&mut self, payload: &[u8]) -> Vec<u8> {
        let packet = frame(payload);
        let c_reply = exchange_c(self.oracle, &mut self.c_client, &packet);
        let r_reply = exchange_rust(&mut self.stub, &mut self.r_client, &packet);
        assert_eq!(
            String::from_utf8_lossy(&c_reply),
            String::from_utf8_lossy(&r_reply),
            "reply mismatch for {}",
            String::from_utf8_lossy(payload)
        );
        r_reply
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        // SAFETY: the pointer is valid until this drop runs.
        unsafe { oracle_gdb_free(self.oracle) };
    }
}

#[test]
fn query_and_register_packets_match_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);

    pair.compare(b"?");
    pair.compare(b"qSupported:multiprocess+;swbreak+;hwbreak+");
    pair.compare(b"qHostInfo");
    pair.compare(b"qAttached");
    pair.compare(b"qVAttachOrWaitSupported");
    pair.compare(b"qC");
    pair.compare(b"qfThreadInfo");
    pair.compare(b"qsThreadInfo");
    pair.compare(b"qXfer:features:read:target.xml:0,400");
    pair.compare(b"qXfer:features:read:target.xml:100,40");
    pair.compare(b"g");
    pair.compare(b"p0");
    pair.compare(b"pe");
    pair.compare(b"pf");
    pair.compare(b"p19");
    pair.compare(b"p10");
    pair.compare(b"H0");
    pair.compare(b"T0");
    pair.compare(b"qBogus");
    pair.compare(b"VCont;c");
    pair.compare(b"k");
}

#[test]
fn register_and_memory_writes_match_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);

    let mut write_gprs = String::from("G");
    for register in 0..16u32 {
        write_gprs.push_str(&hex32_le(
            0x1000_0000u32.wrapping_add(register * 0x0101_0101),
        ));
    }
    pair.compare(write_gprs.as_bytes());
    pair.compare(b"g");

    pair.compare(b"P0=efbeadde");
    pair.compare(b"p0");
    pair.compare(b"P19=1f000000");
    pair.compare(b"p19");
    pair.compare(b"pf=01020304");
    pair.compare(b"g");

    pair.compare(b"m0,10");
    pair.compare(b"m100,20");
    pair.compare(b"M0,4:deadbeef");
    pair.compare(b"m0,4");

    // X packet with a binary payload: 0x7d escapes 0x2a -> 0x0a.
    let mut binary = Vec::from(&b"X104,4:"[..]);
    binary.extend_from_slice(&[0x7D, 0x2A, 0x01, 0xFF]);
    pair.compare(&binary);
    pair.compare(b"m104,4");

    pair.compare(b"m0,10000");
    pair.compare(b"M0,401:00");
    pair.compare(b"X0,401:00");
}

#[test]
fn breakpoints_and_watchpoints_match_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);

    pair.compare(b"Z0,100,4");
    pair.compare(b"Z1,104,2");
    pair.compare(b"Z2,200,4");
    pair.compare(b"Z3,204,4");
    pair.compare(b"Z4,208,4");
    pair.compare(b"Z5,20c,4");
    pair.compare(b"z0,100,4");
    pair.compare(b"z2,200,4");
    pair.compare(b"z9,0,0");

    // SAFETY: the oracle handle is live while Pair exists.
    unsafe {
        assert_eq!(
            oracle_gdb_breakpoint_count(pair.oracle),
            pair.stub.core().breakpoint_count()
        );
        assert_eq!(
            oracle_gdb_watchpoint_count(pair.oracle),
            pair.stub.core().watchpoint_count()
        );

        for index in 0..pair.stub.core().breakpoint_count() {
            let mut address = 0u32;
            let mut break_type = 0i32;
            assert_eq!(
                oracle_gdb_breakpoint_at(pair.oracle, index, &mut address, &mut break_type),
                1
            );
            let rust = &pair.stub.core().breakpoints[index];
            assert_eq!(address, rust.address);
            assert_eq!(break_type, rust.break_type as i32);
        }

        for index in 0..pair.stub.core().watchpoint_count() {
            let mut min_address = 0u32;
            let mut max_address = 0u32;
            let mut watch_type = 0i32;
            assert_eq!(
                oracle_gdb_watchpoint_at(
                    pair.oracle,
                    index,
                    &mut min_address,
                    &mut max_address,
                    &mut watch_type
                ),
                1
            );
            let rust = &pair.stub.core().watchpoints[index];
            assert_eq!(min_address, rust.min_address);
            assert_eq!(max_address, rust.max_address);
            assert_eq!(watch_type, rust.watch_type as i32);
        }
    }
}

#[test]
fn memory_map_and_runtime_writes_match_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);

    // SAFETY: the oracle handle is live while Pair exists.
    unsafe {
        oracle_gdb_set_block(pair.oracle, 0, 0x0200_0000, 0x0201_0000, 0x13);
        oracle_gdb_set_block(pair.oracle, 1, 0x0800_0000, 0x0800_4000, 0x11);
        oracle_gdb_set_block_count(pair.oracle, 2);
    }
    pair.stub.core_mut().blocks = vec![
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
    // Fresh stubs have no cached map; restart the Rust one so the C stub's
    // cached document and the Rust document are generated from the new blocks.
    let r_port = free_port();
    pair.stub
        .listen(r_port, None, GdbWatchpointsBehavior::StandardLogic)
        .expect("rust relisten");
    pair.r_client = connect(r_port);
    pair.stub.update(0);

    pair.compare(b"qXfer:memory-map:read::0,400");
    pair.compare(b"qXfer:memory-map:read::10,20");

    pair.compare(b"M2000000,4:01020304");
    pair.compare(b"m2000000,4");

    // SAFETY: the oracle handle is live while Pair exists.
    unsafe {
        for offset in 0..4u32 {
            assert_eq!(
                oracle_gdb_get_ram(pair.oracle, 0x0200_0000 + offset),
                pair.stub.core().ram[offset as usize]
            );
        }
        assert_eq!(
            oracle_gdb_get_gpr(pair.oracle, 0),
            pair.stub.core().cpu.gprs[0] as u32
        );
        assert_eq!(oracle_gdb_get_cpsr(pair.oracle), pair.stub.core().cpu.cpsr);
    }
}

#[test]
fn stop_replies_match_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);

    // Breakpoint reply without swbreak/hwbreak support.
    // SAFETY: the oracle handle is live while Pair exists.
    unsafe {
        oracle_gdb_enter_break(pair.oracle, 0x100, 0);
    }
    let c_reply = try_read_packet(&mut pair.c_client).expect("C stop reply");
    // The Rust stub is driven through the same mDebuggerEnter path by its own
    // enter() method, which emits the packet synchronously.
    let mut expected = Vec::new();
    pair.stub.enter(
        gdb_stub::EntryReason::Breakpoint,
        Some(&gdb_stub::EntryInfo::default()),
    );
    expected.extend_from_slice(&pair.stub.last_bytes);
    let rust_reply = try_read_packet(&mut pair.r_client).expect("Rust stop reply");
    assert_eq!(
        String::from_utf8_lossy(&c_reply),
        String::from_utf8_lossy(&expected)
    );
    assert_eq!(
        String::from_utf8_lossy(&c_reply),
        String::from_utf8_lossy(&rust_reply)
    );

    // Manual and illegal-op entries use the same S packets.
    // SAFETY: the oracle handle is live while Pair exists.
    unsafe { oracle_gdb_enter_manual(pair.oracle) };
    let c_manual = try_read_packet(&mut pair.c_client).expect("C manual stop");
    pair.stub.enter(gdb_stub::EntryReason::Manual, None);
    let r_manual = try_read_packet(&mut pair.r_client).expect("Rust manual stop");
    assert_eq!(c_manual, r_manual);

    // SAFETY: the oracle handle is live while Pair exists.
    unsafe { oracle_gdb_enter_illegal(pair.oracle) };
    let c_illegal = try_read_packet(&mut pair.c_client).expect("C illegal stop");
    pair.stub.enter(gdb_stub::EntryReason::IllegalOp, None);
    let r_illegal = try_read_packet(&mut pair.r_client).expect("Rust illegal stop");
    assert_eq!(c_illegal, r_illegal);

    pair.compare(b"qSupported:swbreak+;hwbreak+");
    pair.compare(b"?");

    // With swbreak/hwbreak advertised, software and hardware breakpoints use
    // T packets.
    let software = gdb_stub::EntryInfo {
        kind: gdb_stub::EntryKind::Breakpoint {
            opcode: 0,
            break_type: gdb_stub::BreakpointType::Software,
        },
        ..gdb_stub::EntryInfo::default()
    };
    // SAFETY: the oracle handle is live while Pair exists.
    unsafe { oracle_gdb_enter_break(pair.oracle, 0x100, 1) };
    let c_software = try_read_packet(&mut pair.c_client).expect("C software stop");
    pair.stub
        .enter(gdb_stub::EntryReason::Breakpoint, Some(&software));
    let r_software = try_read_packet(&mut pair.r_client).expect("Rust software stop");
    assert_eq!(c_software, r_software);
}

#[test]
fn watchpoint_override_stop_reply_matches_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(2);

    // SAFETY: the oracle handle is live while Pair exists.
    unsafe {
        oracle_gdb_enter_watch(pair.oracle, 0x200, 1);
    }
    let c_reply = try_read_packet(&mut pair.c_client).expect("C stop reply");

    let info = gdb_stub::EntryInfo {
        address: 0x200,
        kind: gdb_stub::EntryKind::Watchpoint {
            old_value: 0,
            new_value: 0,
            watch_type: gdb_stub::WatchpointType::Write,
            access_type: gdb_stub::WatchpointType::Write,
            access_source: gdb_stub::MemoryAccessSource::Unknown,
        },
        ..gdb_stub::EntryInfo::default()
    };
    pair.stub
        .enter(gdb_stub::EntryReason::Watchpoint, Some(&info));
    let r_reply = try_read_packet(&mut pair.r_client).expect("Rust stop reply");
    assert_eq!(
        String::from_utf8_lossy(&c_reply),
        String::from_utf8_lossy(&r_reply)
    );
}

#[test]
fn stepping_matches_c() {
    let _guard = support::test_lock();
    let mut pair = Pair::new(0);
    let mut gprs = String::from("G");
    for register in 0..16u32 {
        gprs.push_str(&hex32_le(0x100 + register * 4));
    }
    pair.compare(gprs.as_bytes());
    pair.compare(b"s");
    pair.compare(b"g");
}
