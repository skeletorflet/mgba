//! Behavioral tests for the Rust threaded proxy: packet integrity under randomized
//! producer/consumer timing, multi-producer ordering, the full-queue blocking path, reset and
//! event semantics, and repeated recovery from a corrupted queue.
//!
//! These tests are Rust-only where the C oracle cannot give a deterministic answer: how many
//! times the consumer is scheduled between two writes changes nothing observable because the
//! FIFO preserves order, but proving that requires running the port under contention.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use feature_proxy::{
    DirtyInfo, DirtyType, Event, PacketSink, PacketSource, ProxyHandle, ThreadProxy, ThreadState,
};

#[derive(Default)]
struct Trace {
    packets: Vec<[u8; 16]>,
    payload: Vec<u8>,
    events: Vec<i32>,
}

type SharedTrace = Arc<Mutex<Trace>>;

#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    cond: Condvar,
    entered: AtomicBool,
}

impl Gate {
    fn wait_until_open(&self) {
        self.entered.store(true, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cond.wait(open).unwrap();
        }
    }

    fn open(&self) {
        *self.open.lock().unwrap() = true;
        self.cond.notify_all();
    }
}

struct TestSink {
    trace: SharedTrace,
    delay_every: usize,
    gate: Option<Arc<Gate>>,
}

impl TestSink {
    fn new(trace: SharedTrace) -> Self {
        Self {
            trace,
            delay_every: 0,
            gate: None,
        }
    }

    fn with_delay(mut self, every: usize) -> Self {
        self.delay_every = every;
        self
    }

    fn with_gate(mut self, gate: Arc<Gate>) -> Self {
        self.gate = Some(gate);
        self
    }
}

impl PacketSink for TestSink {
    fn parse_packet(&mut self, packet: &DirtyInfo, source: &mut dyn PacketSource) -> bool {
        if let Some(gate) = &self.gate {
            gate.wait_until_open();
        }
        let count = {
            let mut trace = self.trace.lock().unwrap();
            trace.packets.push(packet.to_bytes());
            trace.packets.len()
        };
        if self.delay_every != 0 && count % self.delay_every == 0 {
            thread::sleep(Duration::from_micros(25));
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

fn packet(kind: DirtyType, address: u32, value: u32, value2: u32) -> [u8; 16] {
    DirtyInfo {
        kind,
        address,
        value,
        value2,
    }
    .to_bytes()
}

fn take_trace(trace: &SharedTrace) -> Trace {
    std::mem::take(&mut *trace.lock().unwrap())
}

#[test]
fn proxy_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ThreadProxy>();
    assert_send_sync::<ProxyHandle>();
    assert_send_sync::<SharedTrace>();
}

#[test]
fn single_producer_keeps_every_packet_and_payload_in_order() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)).with_delay(37));
    let mut expected = Trace::default();

    for index in 0..2000u32 {
        let (bytes, payload) = match index % 5 {
            0 => {
                let length = (index % 64) as usize + 1;
                let payload: Vec<u8> = (0..length).map(|i| (i as u8) ^ index as u8).collect();
                (packet(DirtyType::Buffer, index, 0, length as u32), payload)
            }
            1 => (
                packet(DirtyType::Vram, (index % 64) * 0x1000, 0x1000, 0),
                (0..0x1000)
                    .map(|i| (i as u8).wrapping_add(index as u8))
                    .collect(),
            ),
            _ => (
                packet(DirtyType::Register, index, index ^ 0x5555_5555, 0),
                Vec::new(),
            ),
        };
        expected.packets.push(bytes);
        expected.payload.extend_from_slice(&payload);
        assert!(proxy.write_data(&bytes));
        if !payload.is_empty() {
            assert!(proxy.write_data(&payload));
        }
        if index % 97 == 0 {
            proxy.wake(index as i32);
        }
        if index % 211 == 0 {
            proxy.wait();
        }
    }
    proxy.wait();
    proxy.deinit();
    let actual = take_trace(&trace);
    assert_eq!(actual.packets, expected.packets);
    assert_eq!(actual.payload, expected.payload);
}

#[test]
fn multiple_producers_keep_per_producer_order() {
    const PRODUCERS: u32 = 4;
    const PER_PRODUCER: u32 = 300;
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)).with_delay(23));

    thread::scope(|scope| {
        for producer in 0..PRODUCERS {
            let proxy = &proxy;
            scope.spawn(move || {
                for sequence in 0..PER_PRODUCER {
                    let address = producer << 24 | sequence;
                    assert!(proxy.write_data(&packet(DirtyType::Register, address, sequence, 0)));
                    if sequence % 31 == 0 {
                        proxy.wake(sequence as i32);
                    }
                    if sequence % 83 == 0 {
                        proxy.wait();
                    }
                }
            });
        }
    });
    proxy.wait();
    proxy.deinit();

    let actual = take_trace(&trace);
    assert_eq!(actual.packets.len(), (PRODUCERS * PER_PRODUCER) as usize);
    let mut next = vec![0u32; PRODUCERS as usize];
    for bytes in actual.packets {
        let info = DirtyInfo::from_bytes(&bytes).unwrap();
        assert_eq!(info.kind, DirtyType::Register);
        let producer = (info.address >> 24) as usize;
        assert_eq!(info.address & 0x00FF_FFFF, next[producer]);
        next[producer] += 1;
    }
    assert!(next.iter().all(|&count| count == PER_PRODUCER));
}

#[test]
fn full_queue_blocks_without_dropping_packets() {
    const WRITTEN: u32 = 17_000;
    let trace = Arc::new(Mutex::new(Trace::default()));
    let gate = Arc::new(Gate::default());
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)).with_gate(Arc::clone(&gate)));

    // One packet gets the worker into the sink, where the gate parks it while the queue fills.
    assert!(proxy.write_data(&packet(DirtyType::Register, u32::MAX, 0, 0)));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !gate.entered.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "worker never reached the sink");
        proxy.wake(15);
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(proxy.state(), ThreadState::Busy);

    let (finished, receiver) = std::sync::mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(|| {
            for index in 0..WRITTEN {
                assert!(proxy.write_data(&packet(DirtyType::Register, index, index, 0)));
            }
            finished.send(()).unwrap();
        });
        // Only one packet can be in flight: the gate holds the consumer and the queue holds at
        // most 0x40000/16-1 packets, so 17,000 writes cannot all complete yet.
        assert!(
            receiver.recv_timeout(Duration::from_millis(200)).is_err(),
            "producer finished with the consumer gated"
        );
        gate.open();
        receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("producer unblocked after the gate opened");
    });
    proxy.wait();
    proxy.deinit();

    let actual = take_trace(&trace);
    assert_eq!(actual.packets.len(), WRITTEN as usize + 1);
    assert_eq!(
        DirtyInfo::from_bytes(&actual.packets[0]).unwrap().address,
        u32::MAX
    );
    for (index, bytes) in actual.packets[1..].iter().enumerate() {
        assert_eq!(
            DirtyInfo::from_bytes(bytes).unwrap().address,
            index as u32,
            "packet {index}"
        );
    }
}

#[test]
fn reset_discards_pending_packets() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)));
    // A synchronous event proves the worker is idle (and re-enters its wait) before writes.
    proxy.post_event(Event::Init);
    for index in 0..50u32 {
        assert!(proxy.write_data(&packet(DirtyType::Register, index, 0, 0)));
    }
    assert_eq!(proxy.state(), ThreadState::Idle);
    proxy.reset();
    let marker = packet(DirtyType::Register, 0xDEAD, 0xBEEF, 0);
    assert!(proxy.write_data(&marker));
    proxy.wait();
    proxy.deinit();

    let actual = take_trace(&trace);
    assert_eq!(actual.packets, vec![marker]);
    assert_eq!(actual.events, vec![Event::Init as i32]);
}

#[test]
fn repeated_corruption_stops_and_recovers() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)));
    let mut invalid = [0u8; 16];
    invalid[0..4].copy_from_slice(&12u32.to_le_bytes());

    const ROUNDS: u32 = 20;
    for round in 0..ROUNDS {
        assert!(proxy.write_data(&invalid));
        proxy.wait();
        assert_eq!(proxy.state(), ThreadState::Stopped);
        // The stopped worker still accepts a packet that fits, exactly like `_writeData`.
        assert!(proxy.write_data(&packet(DirtyType::Register, 0xFFFF_0000 | round, 0, 0)));
        proxy.wait();
        assert_eq!(proxy.state(), ThreadState::Idle);
        assert!(proxy.write_data(&packet(DirtyType::Register, round, round, 0)));
        proxy.wait();
        assert_eq!(proxy.state(), ThreadState::Idle);
    }
    proxy.deinit();

    let actual = take_trace(&trace);
    assert_eq!(actual.packets.len(), ROUNDS as usize);
    for (round, bytes) in actual.packets.iter().enumerate() {
        assert_eq!(DirtyInfo::from_bytes(bytes).unwrap().address, round as u32);
    }
}

#[test]
fn events_are_synchronous_and_keep_their_order() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)));

    proxy.post_event(Event::Init);
    assert_eq!(trace.lock().unwrap().events, vec![Event::Init as i32]);
    proxy.post_event(Event::None);
    assert_eq!(trace.lock().unwrap().events, vec![Event::Init as i32]);
    assert!(proxy.write_data(&packet(DirtyType::Scanline, 0, 0, 0)));
    proxy.wait();
    proxy.post_event(Event::GetPixels);
    assert_eq!(
        trace.lock().unwrap().events,
        vec![Event::Init as i32, Event::GetPixels as i32]
    );
    assert_eq!(trace.lock().unwrap().packets.len(), 1);
    proxy.deinit();
}

#[test]
fn lock_blocks_the_worker() {
    let trace = Arc::new(Mutex::new(Trace::default()));
    let proxy = ThreadProxy::new(TestSink::new(Arc::clone(&trace)));
    proxy.post_event(Event::Init);
    assert!(proxy.write_data(&packet(DirtyType::Register, 1, 1, 0)));

    let guard = proxy.lock();
    proxy.wake(15);
    thread::sleep(Duration::from_millis(50));
    assert!(
        trace.lock().unwrap().packets.is_empty(),
        "worker ran while the renderer lock was held"
    );
    drop(guard);
    proxy.wait();
    assert_eq!(trace.lock().unwrap().packets.len(), 1);
    proxy.deinit();
}
