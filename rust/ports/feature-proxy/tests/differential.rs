//! Differential tests against `src/feature/proxy-backend.c` and `src/feature/thread-proxy.c`.
//!
//! The command proxy half drives the C unit and the Rust [`ProxyBackend`]/[`ProxyHandle`] with
//! the same script through a recording `struct VideoBackend` and a real runner thread, then
//! compares the backend call trace, every blocking reply and the `wakeupCb` count.
//!
//! The thread proxy half writes the same 16-byte packet bytes into the C proxy and the Rust
//! [`ThreadProxy`], with the same flush/event/wait/wake/reset operations, and compares the
//! packets, payload bytes and events the sink saw, the synchronous event ordering, and the
//! corrupted-queue stop/recovery behavior. Producer/consumer timing stays inside each
//! implementation; the trace is ordered by the single FIFO, so the comparison is deterministic.

use std::ffi::{c_char, c_void};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use feature_proxy::{
    CommandType, DirtyInfo, DirtyType, Event, PacketSink, PacketSource, ProxyBackend, ProxyHandle,
    Rectangle, ThreadProxy, ThreadState, VideoBackend, VideoLayer, WHandle, command_is_blocking,
};

/* -- Oracle surface ------------------------------------------------------ */

unsafe extern "C" {
    fn oracle_pb_new() -> *mut c_void;
    fn oracle_pb_start(handle: *mut c_void);
    fn oracle_pb_free(handle: *mut c_void);
    fn oracle_pb_submit(
        handle: *mut c_void,
        kind: i32,
        layer: i32,
        a: i32,
        b: i32,
        c: i32,
        d: i32,
        pointer: u64,
        out: *mut i32,
    );
    fn oracle_pb_wakeups(handle: *mut c_void) -> i32;
    fn oracle_pb_trace(handle: *mut c_void, out: *mut c_char, size: usize);
    fn oracle_pb_command_is_blocking(kind: i32) -> i32;
    fn oracle_pb_sizes(out: *mut usize);

    fn oracle_tp_new() -> *mut c_void;
    fn oracle_tp_free(handle: *mut c_void);
    fn oracle_tp_stop(handle: *mut c_void);
    fn oracle_tp_write(handle: *mut c_void, data: *const c_void, length: usize) -> i32;
    fn oracle_tp_wait(handle: *mut c_void);
    fn oracle_tp_wake(handle: *mut c_void, y: i32);
    fn oracle_tp_event(handle: *mut c_void, event: i32);
    fn oracle_tp_reset(handle: *mut c_void);
    fn oracle_tp_state(handle: *mut c_void) -> i32;
    fn oracle_tp_packet_count(handle: *mut c_void) -> usize;
    fn oracle_tp_packet_at(handle: *mut c_void, index: usize, out: *mut u8);
    fn oracle_tp_event_count(handle: *mut c_void) -> usize;
    fn oracle_tp_event_at(handle: *mut c_void, index: usize) -> i32;
    fn oracle_tp_payload_size(handle: *mut c_void) -> usize;
    fn oracle_tp_payload(handle: *mut c_void, out: *mut u8, size: usize);
}

/* -- Command proxy: recording backend ------------------------------------ */

struct RecordingBackend {
    trace: Arc<Mutex<String>>,
    stopped: Arc<AtomicBool>,
}

impl RecordingBackend {
    fn push(&self, line: &str) {
        self.trace.lock().unwrap().push_str(line);
    }
}

impl VideoBackend for RecordingBackend {
    fn init(&mut self, handle: WHandle) {
        self.push(&format!("init {}\n", handle as usize));
    }

    fn deinit(&mut self) {
        self.push("deinit\n");
        self.stopped.store(true, Ordering::Relaxed);
    }

    fn set_layer_dimensions(&mut self, layer: VideoLayer, dims: &Rectangle) {
        let _ = writeln!(
            self.trace.lock().unwrap(),
            "set_layer_dimensions {} {} {} {} {}",
            layer.raw(),
            dims.x,
            dims.y,
            dims.width,
            dims.height
        );
    }

    fn layer_dimensions(&self, layer: VideoLayer, dims: &mut Rectangle) {
        *dims = Rectangle {
            x: layer.raw() as i32 * 7,
            y: layer.raw() as i32 * 11,
            width: 320 + layer.raw() as i32,
            height: 240 + layer.raw() as i32,
        };
        let _ = writeln!(
            self.trace.lock().unwrap(),
            "layer_dimensions {} {} {} {} {}",
            layer.raw(),
            dims.x,
            dims.y,
            dims.width,
            dims.height
        );
    }

    fn swap(&mut self) {
        self.push("swap\n");
    }

    fn clear(&mut self) {
        self.push("clear\n");
    }

    fn context_resized(&mut self, w: u32, h: u32, max_w: u32, max_h: u32) {
        self.push(&format!("context_resized {w} {h} {max_w} {max_h}\n"));
    }

    fn set_image_size(&mut self, layer: VideoLayer, width: i32, height: i32) {
        self.push(&format!(
            "set_image_size {} {width} {height}\n",
            layer.raw()
        ));
    }

    fn image_size(&self, layer: VideoLayer, width: &mut i32, height: &mut i32) {
        *width = 100 + layer.raw() as i32;
        *height = 200 + layer.raw() as i32;
        let _ = writeln!(
            self.trace.lock().unwrap(),
            "image_size {} {} {}",
            layer.raw(),
            width,
            height
        );
    }

    fn set_image(&mut self, layer: VideoLayer, frame: *const c_void) {
        self.push(&format!("set_image {} {}\n", layer.raw(), frame as usize));
    }

    fn draw_frame(&mut self) {
        self.push("draw_frame\n");
    }
}

#[derive(Clone, Copy, Debug)]
struct Op {
    kind: CommandType,
    layer: VideoLayer,
    a: i32,
    b: i32,
    c: i32,
    d: i32,
    pointer: u64,
}

impl Op {
    fn new(kind: CommandType, layer: VideoLayer) -> Self {
        Self {
            kind,
            layer,
            a: 0,
            b: 0,
            c: 0,
            d: 0,
            pointer: 0,
        }
    }
}

fn layer(raw: u32) -> VideoLayer {
    match raw % 13 {
        0 => VideoLayer::Background,
        1 => VideoLayer::Bezel,
        2 => VideoLayer::Image,
        3 => VideoLayer::Overlay0,
        4 => VideoLayer::Overlay1,
        5 => VideoLayer::Overlay2,
        6 => VideoLayer::Overlay3,
        7 => VideoLayer::Overlay4,
        8 => VideoLayer::Overlay5,
        9 => VideoLayer::Overlay6,
        10 => VideoLayer::Overlay7,
        11 => VideoLayer::Overlay8,
        _ => VideoLayer::Overlay9,
    }
}

/// The command types a randomized script may submit between the leading init and the final
/// deinit. `Deinit` would stop the runner; `Dummy` has no `VideoBackend` entry point.
const RANDOM_COMMANDS: [CommandType; 10] = [
    CommandType::Init,
    CommandType::SetLayerDimensions,
    CommandType::LayerDimensions,
    CommandType::Swap,
    CommandType::Clear,
    CommandType::ContextResized,
    CommandType::SetImageSize,
    CommandType::ImageSize,
    CommandType::SetImage,
    CommandType::DrawFrame,
];

fn event_from_raw(raw: u32) -> Event {
    match raw {
        0 => Event::None,
        1 => Event::Init,
        2 => Event::Deinit,
        3 => Event::Reset,
        4 => Event::GetPixels,
        5 => Event::LoadState,
        6 => Event::SaveState,
        _ => panic!("invalid event {raw}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct RunResult {
    trace: String,
    outputs: Vec<[i32; 4]>,
    wakeups: usize,
}

fn submit_rust(handle: &mut ProxyHandle, op: Op) -> [i32; 4] {
    let mut out = [0; 4];
    match op.kind {
        CommandType::Dummy => {}
        CommandType::Init => handle.init(op.pointer as WHandle),
        CommandType::Deinit => handle.deinit(),
        CommandType::SetLayerDimensions => handle.set_layer_dimensions(
            op.layer,
            &Rectangle {
                x: op.a,
                y: op.b,
                width: op.c,
                height: op.d,
            },
        ),
        CommandType::LayerDimensions => {
            let mut dims = Rectangle::default();
            handle.layer_dimensions(op.layer, &mut dims);
            out = [dims.x, dims.y, dims.width, dims.height];
        }
        CommandType::Swap => handle.swap(),
        CommandType::Clear => handle.clear(),
        CommandType::ContextResized => {
            handle.context_resized(op.a as u32, op.b as u32, op.c as u32, op.d as u32)
        }
        CommandType::SetImageSize => handle.set_image_size(op.layer, op.a, op.b),
        CommandType::ImageSize => {
            let mut width = 0;
            let mut height = 0;
            handle.image_size(op.layer, &mut width, &mut height);
            out = [width, height, 0, 0];
        }
        CommandType::SetImage => handle.set_image(op.layer, op.pointer as *const c_void),
        CommandType::DrawFrame => handle.draw_frame(),
    }
    out
}

fn run_rust(ops: &[Op]) -> RunResult {
    let trace = Arc::new(Mutex::new(String::new()));
    let stopped = Arc::new(AtomicBool::new(false));
    let wakeups = Arc::new(AtomicUsize::new(0));
    let proxy = ProxyBackend::new(RecordingBackend {
        trace: Arc::clone(&trace),
        stopped: Arc::clone(&stopped),
    });
    let mut handle = proxy.handle();
    let counter = Arc::clone(&wakeups);
    handle.set_wakeup(Some(Arc::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    })));
    let runner = std::thread::spawn(move || {
        while !stopped.load(Ordering::Relaxed) {
            if !proxy.run(false) {
                std::thread::yield_now();
            }
        }
    });
    let mut outputs = Vec::with_capacity(ops.len());
    for op in ops {
        outputs.push(submit_rust(&mut handle, *op));
    }
    runner.join().expect("runner thread");
    RunResult {
        trace: trace.lock().unwrap().clone(),
        outputs,
        wakeups: wakeups.load(Ordering::Relaxed),
    }
}

fn run_c(ops: &[Op]) -> RunResult {
    let oracle = unsafe { oracle_pb_new() };
    assert!(!oracle.is_null());
    unsafe { oracle_pb_start(oracle) };
    let mut outputs = Vec::with_capacity(ops.len());
    for op in ops {
        let mut out = [0; 4];
        unsafe {
            oracle_pb_submit(
                oracle,
                op.kind.raw() as i32,
                op.layer.raw() as i32,
                op.a,
                op.b,
                op.c,
                op.d,
                op.pointer,
                out.as_mut_ptr(),
            );
        }
        outputs.push(out);
    }
    let wakeups = unsafe { oracle_pb_wakeups(oracle) } as usize;
    let mut trace = vec![0u8; 1 << 20];
    unsafe { oracle_pb_trace(oracle, trace.as_mut_ptr().cast(), trace.len()) };
    let trace = String::from_utf8(trace).unwrap();
    let trace = trace.trim_end_matches('\0').to_owned();
    unsafe { oracle_pb_free(oracle) };
    RunResult {
        trace,
        outputs,
        wakeups,
    }
}

fn compare(ops: &[Op]) {
    let expected = run_c(ops);
    let actual = run_rust(ops);
    assert_eq!(actual.trace, expected.trace, "backend call trace");
    assert_eq!(actual.outputs, expected.outputs, "blocking replies");
    assert_eq!(actual.wakeups, expected.wakeups, "wakeupCb count");
}

fn seeded_ops(seed: u64, count: usize) -> Vec<Op> {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 33) as u32
    };
    let mut ops = Vec::with_capacity(count + 1);
    for _ in 0..count {
        let kind = RANDOM_COMMANDS[next() as usize % RANDOM_COMMANDS.len()];
        let layer = layer(next());
        let mut op = Op::new(kind, layer);
        op.a = next() as i32;
        op.b = next() as i32;
        op.c = next() as i32;
        op.d = next() as i32;
        op.pointer = u64::from(next()) << 32 | u64::from(next());
        ops.push(op);
    }
    ops.push(Op::new(CommandType::Deinit, VideoLayer::Background));
    ops
}

#[test]
fn command_layout_matches_c() {
    let mut sizes = [0usize; 2];
    unsafe { oracle_pb_sizes(sizes.as_mut_ptr()) };
    if cfg!(target_pointer_width = "64") {
        assert_eq!(sizes, [32, 16], "struct mVideoBackendCommand / data union");
    }
}

#[test]
fn blocking_table_matches_c() {
    for raw in 0..=15 {
        let c = unsafe { oracle_pb_command_is_blocking(raw) != 0 };
        assert_eq!(command_is_blocking(raw as u32), c, "command {raw}");
    }
}

#[test]
fn fixed_script_matches_c() {
    let mut ops = Vec::new();

    let mut op = Op::new(CommandType::Init, VideoLayer::Background);
    op.pointer = 0x1234_5678_9abc_def0;
    ops.push(op);
    ops.push(Op::new(
        CommandType::SetLayerDimensions,
        VideoLayer::Overlay9,
    ));
    ops.last_mut().unwrap().a = -10;
    ops.last_mut().unwrap().b = -20;
    ops.last_mut().unwrap().c = 1920;
    ops.last_mut().unwrap().d = 1080;
    ops.push(Op::new(CommandType::LayerDimensions, VideoLayer::Overlay3));
    ops.push(Op::new(CommandType::Swap, VideoLayer::Background));
    ops.push(Op::new(CommandType::Clear, VideoLayer::Background));
    let mut op = Op::new(CommandType::ContextResized, VideoLayer::Background);
    op.a = 0xFFFF_FFFEu32 as i32;
    op.b = 720;
    op.c = 3840;
    op.d = 2160;
    ops.push(op);
    let mut op = Op::new(CommandType::SetImageSize, VideoLayer::Image);
    op.a = -1;
    op.b = 240;
    ops.push(op);
    ops.push(Op::new(CommandType::ImageSize, VideoLayer::Bezel));
    let mut op = Op::new(CommandType::SetImage, VideoLayer::Overlay1);
    op.pointer = 0xdead_beef_feed_face;
    ops.push(op);
    ops.push(Op::new(CommandType::DrawFrame, VideoLayer::Background));
    ops.push(Op::new(CommandType::Deinit, VideoLayer::Background));

    compare(&ops);
}

#[test]
fn randomized_script_matches_c() {
    for seed in 1..=8 {
        compare(&seeded_ops(seed, 120));
    }
}

#[test]
fn saturation_blocks_but_loses_nothing() {
    let mut ops = Vec::new();
    for _ in 0..200 {
        ops.push(Op::new(CommandType::DrawFrame, VideoLayer::Background));
    }
    ops.push(Op::new(CommandType::Deinit, VideoLayer::Background));
    let expected = run_c(&ops);
    let actual = run_rust(&ops);
    assert_eq!(actual.trace, expected.trace);
    assert_eq!(actual.wakeups, expected.wakeups);
    assert_eq!(actual.trace.lines().count(), 201);
}

/* -- Thread proxy: recording sink ---------------------------------------- */

#[derive(Default)]
struct SinkTrace {
    packets: Vec<[u8; 16]>,
    payload: Vec<u8>,
    events: Vec<i32>,
}

struct RecordingSink {
    trace: Arc<Mutex<SinkTrace>>,
}

impl PacketSink for RecordingSink {
    fn parse_packet(&mut self, packet: &DirtyInfo, source: &mut dyn PacketSource) -> bool {
        {
            let mut trace = self.trace.lock().unwrap();
            trace.packets.push(packet.to_bytes());
        }
        match packet.kind {
            DirtyType::Vram => {
                let mut payload = vec![0u8; 0x1000];
                assert!(source.read(&mut payload, true));
                self.trace
                    .lock()
                    .unwrap()
                    .payload
                    .extend_from_slice(&payload);
            }
            DirtyType::Buffer => {
                let mut payload = vec![0u8; packet.value2 as usize];
                assert!(source.read(&mut payload, true));
                self.trace
                    .lock()
                    .unwrap()
                    .payload
                    .extend_from_slice(&payload);
            }
            DirtyType::Flush => return false,
            _ => {}
        }
        true
    }

    fn handle_event(&mut self, event: Event) {
        self.trace.lock().unwrap().events.push(event as i32);
    }
}

#[derive(Clone, Debug)]
enum ThreadOp {
    Write { packet: [u8; 16], payload: Vec<u8> },
    Wait,
    Wake(i32),
    Event(i32),
    Reset,
}

#[derive(Debug, PartialEq, Eq)]
struct ThreadResult {
    packets: Vec<[u8; 16]>,
    payload: Vec<u8>,
    events: Vec<i32>,
    writes: Vec<bool>,
}

fn packet(kind: DirtyType, address: u32, value: u32, value2: u32) -> [u8; 16] {
    DirtyInfo {
        kind,
        address,
        value,
        value2,
    }
    .to_bytes()
}

fn write_ops(packet: [u8; 16], payload: Vec<u8>) -> ThreadOp {
    ThreadOp::Write { packet, payload }
}

fn seeded_thread_ops(seed: u64, count: usize) -> Vec<ThreadOp> {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        (state >> 33) as u32
    };
    let mut ops = Vec::with_capacity(count + 1);
    for _ in 0..count {
        match next() % 10 {
            0..=6 => {
                let kind = DirtyType::from_raw(next() % 9 + 1).expect("non-dummy type");
                let address = next();
                let value = next();
                let (value2, payload) = if kind == DirtyType::Buffer {
                    let length = (next() % 32) as usize + 1;
                    let payload = (0..length).map(|i| (i as u8) ^ seed as u8).collect();
                    (length as u32, payload)
                } else if kind == DirtyType::Vram {
                    (0x1000, vec![seed as u8; 0x1000])
                } else {
                    (next(), Vec::new())
                };
                let packet = packet(kind, address, value, value2);
                ops.push(write_ops(packet, payload));
            }
            7 => ops.push(ThreadOp::Wait),
            8 => ops.push(ThreadOp::Wake(next() as i32)),
            _ => {
                // Reset is only meaningful once the queue has been drained; both implementations
                // wait out a busy worker and then clear, so make the delivered set deterministic.
                ops.push(ThreadOp::Wait);
                ops.push(ThreadOp::Reset);
            }
        }
    }
    ops.push(ThreadOp::Event(1));
    ops.push(ThreadOp::Wait);
    ops
}

fn run_c_thread(ops: &[ThreadOp]) -> ThreadResult {
    let oracle = unsafe { oracle_tp_new() };
    assert!(!oracle.is_null());
    let mut writes = Vec::new();
    for op in ops {
        match op {
            ThreadOp::Write { packet, payload } => {
                writes.push(unsafe {
                    oracle_tp_write(oracle, packet.as_ptr().cast(), packet.len()) != 0
                });
                if !payload.is_empty() {
                    writes.push(unsafe {
                        oracle_tp_write(oracle, payload.as_ptr().cast(), payload.len()) != 0
                    });
                }
            }
            ThreadOp::Wait => unsafe { oracle_tp_wait(oracle) },
            ThreadOp::Wake(y) => unsafe { oracle_tp_wake(oracle, *y) },
            ThreadOp::Event(event) => unsafe { oracle_tp_event(oracle, *event) },
            ThreadOp::Reset => unsafe { oracle_tp_reset(oracle) },
        }
    }
    unsafe { oracle_tp_stop(oracle) };
    let count = unsafe { oracle_tp_packet_count(oracle) };
    let mut packets = Vec::with_capacity(count);
    for index in 0..count {
        let mut bytes = [0u8; 16];
        unsafe { oracle_tp_packet_at(oracle, index, bytes.as_mut_ptr()) };
        packets.push(bytes);
    }
    let event_count = unsafe { oracle_tp_event_count(oracle) };
    let events = (0..event_count)
        .map(|index| unsafe { oracle_tp_event_at(oracle, index) })
        .collect();
    let payload_size = unsafe { oracle_tp_payload_size(oracle) };
    let mut payload = vec![0u8; payload_size];
    if payload_size != 0 {
        unsafe { oracle_tp_payload(oracle, payload.as_mut_ptr(), payload_size) };
    }
    unsafe { oracle_tp_free(oracle) };
    ThreadResult {
        packets,
        payload,
        events,
        writes,
    }
}

fn run_rust_thread(ops: &[ThreadOp]) -> ThreadResult {
    let trace = Arc::new(Mutex::new(SinkTrace::default()));
    let proxy = ThreadProxy::new(RecordingSink {
        trace: Arc::clone(&trace),
    });
    let mut writes = Vec::new();
    for op in ops {
        match op {
            ThreadOp::Write { packet, payload } => {
                writes.push(proxy.write_data(packet));
                if !payload.is_empty() {
                    writes.push(proxy.write_data(payload));
                }
            }
            ThreadOp::Wait => proxy.wait(),
            ThreadOp::Wake(y) => proxy.wake(*y),
            ThreadOp::Event(event) => {
                proxy.post_event(event_from_raw(*event as u32));
            }
            ThreadOp::Reset => proxy.reset(),
        }
    }
    proxy.deinit();
    let mut trace = trace.lock().unwrap();
    ThreadResult {
        packets: std::mem::take(&mut trace.packets),
        payload: std::mem::take(&mut trace.payload),
        events: std::mem::take(&mut trace.events),
        writes,
    }
}

fn compare_thread(ops: &[ThreadOp]) {
    let expected = run_c_thread(ops);
    let actual = run_rust_thread(ops);
    assert_eq!(actual.packets, expected.packets, "packet sequence");
    assert_eq!(actual.payload, expected.payload, "payload bytes");
    assert_eq!(actual.events, expected.events, "events");
    assert_eq!(actual.writes, expected.writes, "write results");
}

#[test]
fn thread_fixed_script_matches_c() {
    let ops = vec![
        write_ops(
            packet(DirtyType::Register, 0x0400_0000, 0x1234, 0),
            Vec::new(),
        ),
        write_ops(packet(DirtyType::Palette, 0x500_0000, 0x1F, 0), Vec::new()),
        write_ops(packet(DirtyType::Oam, 0x700_0000, 0x00FF, 0), Vec::new()),
        write_ops(packet(DirtyType::Scanline, 0, 0, 0), Vec::new()),
        write_ops(packet(DirtyType::Range, 5, 1, 239), Vec::new()),
        write_ops(packet(DirtyType::Frame, 0, 0, 0), Vec::new()),
        write_ops(
            packet(DirtyType::Buffer, 2, 0x10, 7),
            (0..7).collect::<Vec<u8>>(),
        ),
        write_ops(
            packet(DirtyType::Vram, 0x1000, 0x1000, 0),
            (0..0x1000).map(|i| i as u8).collect(),
        ),
        ThreadOp::Wait,
        ThreadOp::Wake(15),
        ThreadOp::Wake(3),
        ThreadOp::Event(Event::Init as i32),
        ThreadOp::Event(Event::GetPixels as i32),
        write_ops(packet(DirtyType::Flush, 0, 0, 0), Vec::new()),
        write_ops(
            packet(DirtyType::Register, 0x0400_0000, 0x2222, 0),
            Vec::new(),
        ),
        ThreadOp::Wait,
        ThreadOp::Reset,
        write_ops(
            packet(DirtyType::Register, 0x0400_0000, 0x3333, 0),
            Vec::new(),
        ),
        ThreadOp::Wait,
    ];
    compare_thread(&ops);
}

#[test]
fn thread_randomized_scripts_match_c() {
    for seed in 1..=6 {
        compare_thread(&seeded_thread_ops(seed, 200));
    }
}

#[test]
fn thread_saturation_matches_c() {
    let mut ops = Vec::new();
    for index in 0..20_000u32 {
        ops.push(write_ops(
            packet(DirtyType::Register, index, index ^ 0x5555_5555, 0),
            Vec::new(),
        ));
    }
    ops.push(ThreadOp::Wait);
    compare_thread(&ops);
}

#[test]
fn corrupted_queue_stops_and_recovers_like_c() {
    let mut invalid = [0u8; 16];
    invalid[0..4].copy_from_slice(&10u32.to_le_bytes());
    invalid[4..8].copy_from_slice(&1u32.to_le_bytes());
    invalid[8..12].copy_from_slice(&2u32.to_le_bytes());
    invalid[12..16].copy_from_slice(&3u32.to_le_bytes());
    let valid = packet(DirtyType::Register, 4, 5, 0);

    let oracle = unsafe { oracle_tp_new() };
    assert!(!oracle.is_null());
    assert!(unsafe { oracle_tp_write(oracle, invalid.as_ptr().cast(), 16) != 0 });
    unsafe { oracle_tp_wait(oracle) };
    wait_for_state(|| unsafe { oracle_tp_state(oracle) }, ThreadState::Stopped);
    let accepted_while_stopped = unsafe { oracle_tp_write(oracle, valid.as_ptr().cast(), 16) != 0 };
    unsafe { oracle_tp_wait(oracle) };
    let recovered = unsafe { oracle_tp_state(oracle) };
    assert!(unsafe { oracle_tp_write(oracle, valid.as_ptr().cast(), 16) != 0 });
    unsafe { oracle_tp_wait(oracle) };
    unsafe { oracle_tp_stop(oracle) };
    let count = unsafe { oracle_tp_packet_count(oracle) };
    let mut packets = Vec::new();
    for index in 0..count {
        let mut bytes = [0u8; 16];
        unsafe { oracle_tp_packet_at(oracle, index, bytes.as_mut_ptr()) };
        packets.push(bytes);
    }
    unsafe { oracle_tp_free(oracle) };

    let trace = Arc::new(Mutex::new(SinkTrace::default()));
    let proxy = ThreadProxy::new(RecordingSink {
        trace: Arc::clone(&trace),
    });
    assert!(proxy.write_data(&invalid));
    proxy.wait();
    wait_for_state(|| proxy.state() as i32, ThreadState::Stopped);
    let rust_accepted_while_stopped = proxy.write_data(&valid);
    proxy.wait();
    let rust_recovered = proxy.state();
    assert!(proxy.write_data(&valid));
    proxy.wait();
    proxy.deinit();
    let trace = trace.lock().unwrap();
    let rust_packets = trace.packets.clone();

    assert_eq!(accepted_while_stopped, rust_accepted_while_stopped);
    assert_eq!(recovered, ThreadState::Idle as i32);
    assert_eq!(rust_recovered, ThreadState::Idle);
    assert_eq!(packets, rust_packets);
    assert_eq!(
        packets,
        vec![
            DirtyInfo {
                kind: DirtyType::Register,
                address: 4,
                value: 5,
                value2: 0,
            }
            .to_bytes()
        ]
    );
}

fn wait_for_state(state: impl Fn() -> i32, expected: ThreadState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if state() == expected as i32 {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "state never reached {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
