//! Differential tests against the C originals in `src/feature/video-logger.c` and
//! `src/feature/video-backend.c`.
//!
//! The oracle compiles the real units with `USE_ZLIB`, so both sides compress through the same
//! zlib that `flate2` links. Recording scripts are replayed through the C logger and the Rust
//! [`Logger`]; the resulting logs are compared byte for byte. Playback runs the same log
//! through both implementations and compares every packet the sink sees, the payload hashes,
//! the final sink state and the run-loop stepping results. Malformed and truncated files are
//! compared through the load result and, when a file still loads, through playback.

use std::ffi::c_void;
use std::io::SeekFrom;
use std::slice;

use feature_video_log::{
    Core, DirtyInfo, DirtyType, InjectionPoint, LogContext, Logger, PacketSink, Platform,
    Rectangle, VideoBackend, VideoLayer, get_frame, get_frame_size, is_compatible, recenter,
};
use mgba_util::vfs::{MemoryFile, VFile};

/* -- Oracle surface ------------------------------------------------------ */

unsafe extern "C" {
    fn oracle_rec_new(
        seed: u32,
        state_size: usize,
        compression: i32,
        vram_size: u32,
        oam_size: u32,
        palette_size: u32,
        n_channels: u32,
    ) -> *mut c_void;
    fn oracle_rec_fill_vram(rec: *mut c_void, offset: u32, length: u32, seed: u32);
    fn oracle_rec_register(rec: *mut c_void, address: u32, value: u16);
    fn oracle_rec_vram(rec: *mut c_void, address: u32);
    fn oracle_rec_palette(rec: *mut c_void, address: u32, value: u16);
    fn oracle_rec_oam(rec: *mut c_void, address: u32, value: u16);
    fn oracle_rec_scanline(rec: *mut c_void, y: i32);
    fn oracle_rec_range(rec: *mut c_void, start_x: i32, end_x: i32, y: i32);
    fn oracle_rec_flush(rec: *mut c_void);
    fn oracle_rec_frame(rec: *mut c_void);
    fn oracle_rec_buffer(rec: *mut c_void, id: u32, offset: u32, length: u32, seed: u32);
    fn oracle_rec_add_channel(rec: *mut c_void) -> i32;
    fn oracle_rec_attach(rec: *mut c_void, channel_id: usize) -> i32;
    fn oracle_rec_destroy(rec: *mut c_void, out_len: *mut usize) -> *mut u8;

    fn oracle_pb_new(
        bytes: *const u8,
        length: usize,
        vram_size: u32,
        oam_size: u32,
        palette_size: u32,
    ) -> *mut c_void;
    fn oracle_pb_failed(pb: *mut c_void) -> i32;
    fn oracle_pb_run(pb: *mut c_void, block: i32) -> i32;
    fn oracle_pb_trace_len(pb: *mut c_void) -> usize;
    fn oracle_pb_trace_at(pb: *mut c_void, index: usize) -> u32;
    fn oracle_pb_state_hash(pb: *mut c_void) -> u32;
    fn oracle_pb_injection_point(pb: *mut c_void, point: i32);
    fn oracle_pb_ignore(pb: *mut c_void, mask: u32);
    fn oracle_pb_inject_register(pb: *mut c_void, address: u32, value: u16);
    fn oracle_pb_inject_palette(pb: *mut c_void, address: u32, value: u16);
    fn oracle_pb_inject_oam(pb: *mut c_void, address: u32, value: u16);
    fn oracle_pb_rewind(pb: *mut c_void);
    fn oracle_pb_rewind_with_core(
        pb: *mut c_void,
        state_size: usize,
        seed: u32,
        out_len: *mut usize,
    ) -> u32;
    fn oracle_pb_initial_hash(pb: *mut c_void, out_len: *mut usize) -> u32;
    fn oracle_pb_attach(pb: *mut c_void, channel_id: usize) -> i32;
    fn oracle_pb_free(pb: *mut c_void);
    fn oracle_free(p: *mut c_void);

    fn oracle_log_loaded(bytes: *const u8, length: usize) -> i32;
    fn oracle_log_is_compatible(bytes: *const u8, length: usize) -> i32;
    fn oracle_log_core_find(bytes: *const u8, length: usize) -> i32;

    fn oracle_backend_new() -> *mut c_void;
    fn oracle_backend_free(backend: *mut c_void);
    fn oracle_backend_set_image(backend: *mut c_void, layer: i32, width: i32, height: i32);
    fn oracle_backend_set_layer(
        backend: *mut c_void,
        layer: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    );
    fn oracle_backend_get_layer(
        backend: *mut c_void,
        layer: i32,
        x: *mut i32,
        y: *mut i32,
        width: *mut i32,
        height: *mut i32,
    );
    fn oracle_backend_get_frame(
        backend: *mut c_void,
        x: *mut i32,
        y: *mut i32,
        width: *mut i32,
        height: *mut i32,
    );
    fn oracle_backend_get_frame_size(backend: *mut c_void, width: *mut u32, height: *mut u32);
    fn oracle_backend_recenter(backend: *mut c_void, scale: u32);
}

/* -- Shared sizes and state generation ----------------------------------- */

const GBA_VRAM: u32 = 0x18000;
const GBA_OAM: u32 = 0x400;
const GBA_PALETTE: u32 = 0x400;
const STATE_SIZE: usize = 0x400;

fn state_bytes(seed: u32, size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| {
            (seed as usize)
                .wrapping_add(i.wrapping_mul(37))
                .wrapping_add(i >> 3) as u8
        })
        .collect()
}

fn round_up(value: usize, alignment: usize) -> usize {
    (value + alignment - 1) & !(alignment - 1)
}

fn fnv1a(data: &[u8]) -> u32 {
    let mut hash = 2_166_136_261u32;
    for &byte in data {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

/* -- Recorder script ----------------------------------------------------- */

#[derive(Clone, Debug)]
enum Op {
    Register(u32, u16),
    Vram(u32),
    FillVram(u32, u32, u32),
    Palette(u32, u16),
    Oam(u32, u16),
    Scanline(i32),
    Range(i32, i32, i32),
    Flush,
    Frame,
    Buffer(u32, u32, u32, u32),
    AddChannel,
    Attach(usize),
}

trait Emit {
    fn emit(&mut self, op: &Op);
}

struct RustRecorder {
    context: LogContext,
    core: FakeCore,
    logger: Logger,
    vram: Vec<u8>,
}

impl Emit for RustRecorder {
    fn emit(&mut self, op: &Op) {
        match *op {
            Op::Register(address, value) => self.logger.write_video_register(address, value),
            Op::Vram(address) => self.logger.write_vram(address),
            Op::FillVram(offset, length, seed) => {
                for i in 0..length as usize {
                    let index = offset as usize + i;
                    if index < self.vram.len() {
                        self.vram[index] = (seed.wrapping_add((i as u32).wrapping_mul(7))) as u8;
                    }
                }
            }
            Op::Palette(address, value) => self.logger.write_palette(address, value),
            Op::Oam(address, value) => self.logger.write_oam(address, value),
            Op::Scanline(y) => self.logger.draw_scanline(&self.vram, y),
            Op::Range(start_x, end_x, y) => {
                self.logger.draw_range(&self.vram, start_x, end_x, y);
            }
            Op::Flush => self.logger.flush(),
            Op::Frame => self.logger.finish_frame(),
            Op::Buffer(id, offset, length, seed) => {
                let data: Vec<u8> = (0..length)
                    .map(|i| (seed.wrapping_add(i.wrapping_mul(5))) as u8)
                    .collect();
                self.logger.write_buffer(id, offset, length, &data);
            }
            Op::AddChannel => {
                self.context.add_channel();
            }
            Op::Attach(id) => {
                assert!(self.logger.attach(&self.context, id));
            }
        }
    }
}

struct COracleRecorder(*mut c_void);

impl Emit for COracleRecorder {
    fn emit(&mut self, op: &Op) {
        unsafe {
            match *op {
                Op::Register(address, value) => oracle_rec_register(self.0, address, value),
                Op::Vram(address) => oracle_rec_vram(self.0, address),
                Op::FillVram(offset, length, seed) => {
                    oracle_rec_fill_vram(self.0, offset, length, seed);
                }
                Op::Palette(address, value) => oracle_rec_palette(self.0, address, value),
                Op::Oam(address, value) => oracle_rec_oam(self.0, address, value),
                Op::Scanline(y) => oracle_rec_scanline(self.0, y),
                Op::Range(start_x, end_x, y) => oracle_rec_range(self.0, start_x, end_x, y),
                Op::Flush => oracle_rec_flush(self.0),
                Op::Frame => oracle_rec_frame(self.0),
                Op::Buffer(id, offset, length, seed) => {
                    oracle_rec_buffer(self.0, id, offset, length, seed);
                }
                Op::AddChannel => {
                    oracle_rec_add_channel(self.0);
                }
                Op::Attach(id) => {
                    oracle_rec_attach(self.0, id);
                }
            }
        }
    }
}

/// The fake core both recorders use: deterministic savestate, GBA platform.
struct FakeCore {
    state_size: usize,
    vram_size: usize,
    oam_size: usize,
    palette_size: usize,
    n_channels: usize,
    state: Vec<u8>,
    logger: Option<Logger>,
    start_calls: usize,
    end_calls: usize,
    load_calls: usize,
    loaded: Vec<u8>,
}

impl FakeCore {
    fn new(seed: u32, state_size: usize, n_channels: usize) -> Self {
        Self {
            state_size,
            vram_size: GBA_VRAM as usize,
            oam_size: GBA_OAM as usize,
            palette_size: GBA_PALETTE as usize,
            n_channels,
            state: state_bytes(seed, state_size),
            logger: None,
            start_calls: 0,
            end_calls: 0,
            load_calls: 0,
            loaded: Vec::new(),
        }
    }
}

impl Core for FakeCore {
    fn platform(&self) -> Platform {
        Platform::Gba
    }

    fn state_size(&self) -> usize {
        self.state_size
    }

    fn save_state(&mut self, vf: &mut dyn VFile) -> bool {
        vf.write(&self.state).is_ok()
    }

    fn load_state(&mut self, vf: &mut dyn VFile) -> bool {
        self.load_calls += 1;
        // The C core decoder overwrites its existing state buffer; a short read keeps the
        // bytes it did not reach.
        let mut buffer = self.state.clone();
        let _ = vf.read(&mut buffer);
        self.state = buffer.clone();
        self.loaded = buffer;
        true
    }

    fn start_video_log(&mut self, context: &mut LogContext) {
        self.start_calls += 1;
        let first = context.add_channel().expect("channel 0");
        for _ in 1..self.n_channels {
            assert!(context.add_channel().is_some());
        }
        let mut logger = Logger::renderer_create(false);
        logger.set_memory_sizes(self.vram_size, self.oam_size, self.palette_size);
        logger.renderer_init();
        assert!(logger.attach(context, first));
        logger.block = false;
        self.logger = Some(logger);
    }

    fn end_video_log(&mut self) {
        self.end_calls += 1;
        self.logger = None;
    }
}

fn record_rust(script: &[Op], compression: bool, seed: u32, n_channels: usize) -> Vec<u8> {
    let mut core = FakeCore::new(seed, STATE_SIZE, n_channels);
    let mut context = LogContext::create(Some(&mut core));
    let logger = core.logger.take().expect("logger from start_video_log");
    context.set_output(Box::new(MemoryFile::new()));
    context.set_compression(compression);
    context.write_header(&core);

    let vram_size = round_up(GBA_VRAM as usize, 0x1000);
    let mut vram = vec![0u8; vram_size];
    for (i, byte) in vram.iter_mut().enumerate() {
        *byte = (i as u32).wrapping_mul(13).wrapping_add(seed) as u8;
    }

    let mut recorder = RustRecorder {
        context,
        core,
        logger,
        vram,
    };
    for op in script {
        recorder.emit(op);
    }

    let RustRecorder {
        context, mut core, ..
    } = recorder;
    let backing = context
        .destroy(Some(&mut core), false)
        .expect("backing store is returned");
    assert_eq!(core.start_calls, 1);
    assert_eq!(core.end_calls, 1);
    read_all(backing)
}

fn record_c(script: &[Op], compression: bool, seed: u32, n_channels: usize) -> Vec<u8> {
    unsafe {
        let rec = oracle_rec_new(
            seed,
            STATE_SIZE,
            i32::from(compression),
            GBA_VRAM,
            GBA_OAM,
            GBA_PALETTE,
            n_channels as u32,
        );
        assert!(!rec.is_null());
        let mut recorder = COracleRecorder(rec);
        for op in script {
            recorder.emit(op);
        }
        let mut length = 0;
        let data = oracle_rec_destroy(rec, &mut length);
        let bytes = slice::from_raw_parts(data, length).to_vec();
        oracle_free(data.cast());
        bytes
    }
}

fn read_all(mut vf: Box<dyn VFile>) -> Vec<u8> {
    let size = vf.size().expect("size") as usize;
    let mut data = vec![0u8; size];
    vf.seek(SeekFrom::Start(0)).expect("seek");
    let _ = vf.read(&mut data);
    data
}

fn recording_script() -> Vec<Op> {
    let mut script = vec![
        Op::Register(0x0400_0000, 0x0403),
        Op::Register(0x0400_0008, 0x1234),
        Op::Palette(0x0000, 0x7FFF),
        Op::Palette(0x0010, 0x001F),
        Op::Oam(0x0000, 0x00AA),
        Op::Oam(0x0010, 0x00BB),
        Op::FillVram(0x0000, 0x40, 1),
        Op::Vram(0x0000_0000),
        Op::Vram(0x0000_1800),
        Op::Vram(0x0001_5000 | 0x800),
        Op::Scanline(0),
        Op::Scanline(80),
        Op::Frame,
        Op::Buffer(1, 0, 16, 0),
        Op::Buffer(2, 0x10, 32, 9),
        Op::Range(0, 240, 12),
        Op::Register(0x0400_0000, 0x0404),
        Op::Flush,
    ];
    for y in [0, 1, 79, 159] {
        script.push(Op::Scanline(y));
    }
    for block in 0..0x18 {
        script.push(Op::Vram(block * 0x1000));
    }
    script.push(Op::Frame);
    script
}

fn multichannel_script() -> Vec<Op> {
    let mut script = vec![
        Op::Register(0x0400_0000, 0x0403),
        Op::Attach(1),
        Op::Register(0x0400_0000, 0x0404),
        Op::Palette(0x0004, 0x001F),
        Op::FillVram(0x1000, 0x20, 4),
        Op::Vram(0x0000_1000),
        Op::Scanline(10),
        Op::Frame,
        Op::Attach(0),
        Op::AddChannel,
        Op::Register(0x0400_0008, 0x0007),
        Op::Scanline(0),
        Op::Flush,
    ];
    script.push(Op::Register(0x0400_0000, 0x0405));
    script
}

fn compare_recordings(script: &[Op], compression: bool, seed: u32, n_channels: usize) {
    let rust = record_rust(script, compression, seed, n_channels);
    let c = record_c(script, compression, seed, n_channels);
    assert_eq!(
        rust, c,
        "recording differs (compression={compression}, channels={n_channels})"
    );
}

#[test]
fn recordings_match_c_uncompressed() {
    compare_recordings(&recording_script(), false, 0x1234_5678, 1);
}

#[test]
fn recordings_match_c_compressed() {
    compare_recordings(&recording_script(), true, 0x0BAD_F00D, 1);
}

#[test]
fn recordings_match_c_multichannel() {
    compare_recordings(&multichannel_script(), false, 7, 2);
    compare_recordings(&multichannel_script(), true, 11, 2);
}

/* -- Playback ------------------------------------------------------------ */

struct RustSink {
    vram: Vec<u8>,
    oam: Vec<u8>,
    palette: Vec<u8>,
    trace: Vec<u32>,
}

impl RustSink {
    fn new() -> Self {
        Self {
            vram: vec![0; GBA_VRAM as usize],
            oam: vec![0; GBA_OAM as usize],
            palette: vec![0; GBA_PALETTE as usize],
            trace: Vec::new(),
        }
    }

    fn state_hash(&self) -> u32 {
        let values = [fnv1a(&self.vram), fnv1a(&self.oam), fnv1a(&self.palette)];
        let mut bytes = Vec::with_capacity(12);
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        fnv1a(&bytes)
    }
}

impl PacketSink for RustSink {
    fn parse_packet(&mut self, packet: &DirtyInfo, logger: &mut Logger) -> bool {
        self.trace.push(packet.kind.raw());
        self.trace.push(packet.address);
        self.trace.push(packet.value);
        self.trace.push(packet.value2);

        match packet.kind {
            DirtyType::Register => true,
            DirtyType::Palette => {
                let address = packet.address as usize * 2;
                if address + 1 < self.palette.len() {
                    self.palette[address] = packet.value as u8;
                    self.palette[address + 1] = (packet.value >> 8) as u8;
                }
                true
            }
            DirtyType::Oam => {
                let address = packet.address as usize * 2;
                if address + 1 < self.oam.len() {
                    self.oam[address] = packet.value as u8;
                    self.oam[address + 1] = (packet.value >> 8) as u8;
                }
                true
            }
            DirtyType::Vram => {
                let address = packet.address as usize;
                if address + 0x1000 <= self.vram.len() {
                    let (_, tail) = self.vram.split_at_mut(address);
                    let _ = logger.read_data(&mut tail[..0x1000], true);
                    let hash = fnv1a(&self.vram[address..address + 0x1000]);
                    self.trace.push(hash);
                } else {
                    let _ = logger.discard_data(0x1000, true);
                    self.trace.push(0xFFFF_FFFF);
                }
                true
            }
            DirtyType::Scanline | DirtyType::Frame | DirtyType::Range => true,
            DirtyType::Buffer => {
                let length = packet.value2 as usize;
                if length <= 0x1000 {
                    let mut payload = vec![0u8; length];
                    let _ = logger.read_data(&mut payload, true);
                    self.trace.push(fnv1a(&payload));
                } else {
                    let _ = logger.discard_data(length, true);
                    self.trace.push(0xFFFF_FFFF);
                }
                true
            }
            DirtyType::Flush => false,
            DirtyType::Dummy => false,
        }
    }
}

struct RustPlayback {
    context: LogContext,
    logger: Logger,
    sink: RustSink,
}

impl RustPlayback {
    fn new(bytes: &[u8]) -> Option<Self> {
        let mut context = LogContext::create(None);
        if !context.load(Box::new(MemoryFile::from_bytes(bytes))) {
            return None;
        }
        let mut logger = Logger::renderer_create(true);
        logger.set_memory_sizes(GBA_VRAM as usize, GBA_OAM as usize, GBA_PALETTE as usize);
        logger.renderer_init();
        assert!(logger.attach(&context, 0));
        Some(Self {
            context,
            logger,
            sink: RustSink::new(),
        })
    }

    fn attach(&mut self, channel: usize) -> bool {
        self.logger.attach(&self.context, channel)
    }

    fn run(&mut self, block: bool) -> bool {
        self.logger.run(&mut self.sink, block)
    }

    fn trace(&self) -> &[u32] {
        &self.sink.trace
    }

    fn state_hash(&self) -> u32 {
        self.sink.state_hash()
    }

    fn rewind(&mut self) {
        self.context.rewind(None);
    }

    fn rewind_with_core(&mut self, core: &mut FakeCore) {
        self.context.rewind(Some(core));
    }

    fn inject_register(&mut self, address: u32, value: u16) {
        self.logger.inject_video_register(address, value);
    }

    fn inject_palette(&mut self, address: u32, value: u16) {
        self.logger.inject_palette(address, value);
    }

    fn inject_oam(&mut self, address: u32, value: u16) {
        self.logger.inject_oam(address, value);
    }

    fn injection_point(&mut self, point: InjectionPoint) {
        self.logger.injection_point(point);
    }

    fn ignore_after_injection(&mut self, mask: u32) {
        self.logger.ignore_after_injection(mask);
    }
}

struct COraclePlayback(*mut c_void);

impl COraclePlayback {
    fn new(bytes: &[u8]) -> Option<Self> {
        let pb =
            unsafe { oracle_pb_new(bytes.as_ptr(), bytes.len(), GBA_VRAM, GBA_OAM, GBA_PALETTE) };
        assert!(!pb.is_null());
        if unsafe { oracle_pb_failed(pb) } != 0 {
            unsafe { oracle_pb_free(pb) };
            return None;
        }
        Some(Self(pb))
    }

    fn attach(&mut self, channel: usize) -> bool {
        unsafe { oracle_pb_attach(self.0, channel) != 0 }
    }

    fn run(&mut self, block: bool) -> bool {
        unsafe { oracle_pb_run(self.0, i32::from(block)) != 0 }
    }

    fn trace(&self) -> Vec<u32> {
        unsafe {
            let length = oracle_pb_trace_len(self.0);
            (0..length).map(|i| oracle_pb_trace_at(self.0, i)).collect()
        }
    }

    fn state_hash(&self) -> u32 {
        unsafe { oracle_pb_state_hash(self.0) }
    }

    fn rewind(&mut self) {
        unsafe { oracle_pb_rewind(self.0) };
    }

    fn rewind_with_core(&mut self, state_size: usize, seed: u32) -> (u32, usize) {
        let mut length = 0;
        let hash = unsafe { oracle_pb_rewind_with_core(self.0, state_size, seed, &mut length) };
        (hash, length)
    }

    fn inject_register(&mut self, address: u32, value: u16) {
        unsafe { oracle_pb_inject_register(self.0, address, value) };
    }

    fn inject_palette(&mut self, address: u32, value: u16) {
        unsafe { oracle_pb_inject_palette(self.0, address, value) };
    }

    fn inject_oam(&mut self, address: u32, value: u16) {
        unsafe { oracle_pb_inject_oam(self.0, address, value) };
    }

    fn injection_point(&mut self, point: InjectionPoint) {
        unsafe { oracle_pb_injection_point(self.0, point as i32) };
    }

    fn ignore_after_injection(&mut self, mask: u32) {
        unsafe { oracle_pb_ignore(self.0, mask) };
    }
}

impl Drop for COraclePlayback {
    fn drop(&mut self) {
        unsafe { oracle_pb_free(self.0) };
    }
}

/// Runs a session until the run loop reports the end of the log; returns the stepping results.
fn drain(session: &mut dyn RunLoop) -> Vec<bool> {
    let mut steps = Vec::new();
    for _ in 0..10_000 {
        let result = session.step();
        steps.push(result);
        if !result {
            return steps;
        }
    }
    panic!("run loop did not terminate");
}

trait RunLoop {
    fn step(&mut self) -> bool;
}

impl RunLoop for RustPlayback {
    fn step(&mut self) -> bool {
        self.run(true)
    }
}

impl RunLoop for COraclePlayback {
    fn step(&mut self) -> bool {
        self.run(true)
    }
}

fn playback_differential(bytes: &[u8]) {
    let mut rust = RustPlayback::new(bytes).expect("rust load");
    let mut c = COraclePlayback::new(bytes).expect("c load");

    let rust_steps = drain(&mut rust);
    let c_steps = drain(&mut c);
    assert_eq!(rust_steps, c_steps, "stepping differs");
    assert_eq!(rust.trace().to_vec(), c.trace(), "packet trace differs");
    assert_eq!(rust.state_hash(), c.state_hash(), "sink state differs");

    // A second pass after rewinding must reproduce the first one.
    rust.rewind();
    c.rewind();
    let rust_steps = drain(&mut rust);
    let c_steps = drain(&mut c);
    assert_eq!(rust_steps, c_steps, "stepping after rewind differs");
    assert_eq!(
        rust.trace().to_vec(),
        c.trace(),
        "trace after rewind differs"
    );
    assert_eq!(
        rust.state_hash(),
        c.state_hash(),
        "state after rewind differs"
    );
}

#[test]
fn playback_of_c_recording_matches() {
    for compression in [false, true] {
        let log = record_c(&recording_script(), compression, 0x55, 1);
        playback_differential(&log);
    }
}

#[test]
fn playback_of_rust_recording_matches() {
    for compression in [false, true] {
        let log = record_rust(&recording_script(), compression, 0xA5, 1);
        playback_differential(&log);
    }
}

#[test]
fn multichannel_playback_matches() {
    let log = record_c(&multichannel_script(), true, 3, 2);
    playback_differential(&log);

    // Channel 1 has its own interleaved stream.
    let mut rust = RustPlayback::new(&log).expect("rust load");
    let mut c = COraclePlayback::new(&log).expect("c load");
    assert_eq!(rust.attach(1), c.attach(1));
    let rust_steps = drain(&mut rust);
    let c_steps = drain(&mut c);
    assert_eq!(rust_steps, c_steps);
    assert_eq!(rust.trace().to_vec(), c.trace());
    assert_eq!(rust.state_hash(), c.state_hash());
}

/* -- Injection and filtering --------------------------------------------- */

fn injection_differential(bytes: &[u8], point: InjectionPoint, mask: u32) {
    let mut rust = RustPlayback::new(bytes).expect("rust load");
    let mut c = COraclePlayback::new(bytes).expect("c load");

    rust.injection_point(point);
    c.injection_point(point);
    rust.ignore_after_injection(mask);
    c.ignore_after_injection(mask);

    rust.inject_register(0x0400_0000, 0x1234);
    c.inject_register(0x0400_0000, 0x1234);
    rust.inject_palette(0x0002, 0x001F);
    c.inject_palette(0x0002, 0x001F);
    rust.inject_oam(0x0004, 0x00AA);
    c.inject_oam(0x0004, 0x00AA);

    let rust_steps = drain(&mut rust);
    let c_steps = drain(&mut c);
    assert_eq!(rust_steps, c_steps, "stepping differs");
    assert_eq!(rust.trace().to_vec(), c.trace(), "injected trace differs");
    assert_eq!(rust.state_hash(), c.state_hash());
}

#[test]
fn injection_points_and_masks_match() {
    let log = record_c(&recording_script(), false, 0x77, 1);
    injection_differential(&log, InjectionPoint::Immediate, 0);
    injection_differential(
        &log,
        InjectionPoint::Immediate,
        1 << DirtyType::Register.raw(),
    );
    injection_differential(&log, InjectionPoint::FirstScanline, 0);
    injection_differential(
        &log,
        InjectionPoint::FirstScanline,
        (1 << DirtyType::Palette.raw()) | (1 << DirtyType::Oam.raw()),
    );
}

/* -- Rewind with a core -------------------------------------------------- */

#[test]
fn rewind_state_matches_c() {
    let log = record_c(&recording_script(), true, 0x91, 1);

    for state_size in [0x80usize, 0x200, 0x800] {
        let mut rust = RustPlayback::new(&log).expect("rust load");
        let mut core = FakeCore::new(0x11, state_size, 1);
        rust.rewind_with_core(&mut core);
        assert_eq!(core.load_calls, 1);

        let mut c = COraclePlayback::new(&log).expect("c load");
        let (c_hash, c_len) = c.rewind_with_core(state_size, 0x11);
        assert_eq!(c_len, state_size);
        assert_eq!(core.loaded.len(), c_len);
        let mut initial_len = 0;
        let c_initial = unsafe { oracle_pb_initial_hash(c.0, &mut initial_len) };
        assert_eq!(rust.context.initial_state_size(), initial_len);
        assert_eq!(fnv1a(&rust.context.initial_state()), c_initial);
        assert_eq!(fnv1a(&core.loaded), c_hash, "rewind state differs");

        // Playback still works after the rewind.
        let rust_steps = drain(&mut rust);
        let c_steps = drain(&mut c);
        assert_eq!(rust_steps, c_steps);
        assert_eq!(rust.trace().to_vec(), c.trace());
    }
}

/* -- Malformed and truncated files --------------------------------------- */

fn header(flags: u32, platform: u32, n_channels: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"mVL\0");
    bytes.extend_from_slice(&flags.to_le_bytes());
    bytes.extend_from_slice(&platform.to_le_bytes());
    bytes.extend_from_slice(&n_channels.to_le_bytes());
    bytes
}

fn block(block_type: u32, length: u32, channel: u32, flags: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&block_type.to_le_bytes());
    bytes.extend_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(&channel.to_le_bytes());
    bytes.extend_from_slice(&flags.to_le_bytes());
    bytes
}

fn malformed_cases() -> Vec<Vec<u8>> {
    let mut cases = vec![
        Vec::new(),
        vec![0u8; 15],
        vec![0u8; 16],
        header(0, 0, 0),
        header(0, 1, 1),
        header(0, 2, 1),
        header(0, u32::MAX, 1),
        header(0, 0, 33),
        header(1, 0, 1),
    ];
    let mut wrong_magic = header(0, 0, 1);
    wrong_magic[0] = b'X';
    cases.push(wrong_magic);

    let mut bad_initial = header(1, 0, 1);
    bad_initial.extend(block(3, 4, 0, 0));
    bad_initial.extend_from_slice(b"data");
    cases.push(bad_initial);

    let mut zero_initial = header(1, 0, 1);
    zero_initial.extend(block(1, 0, 0, 0));
    cases.push(zero_initial);

    let mut huge_initial = header(1, 0, 1);
    huge_initial.extend(block(1, 0x800001, 0, 0));
    cases.push(huge_initial);

    let mut compressed_junk = header(1, 0, 1);
    compressed_junk.extend(block(1, 4, 0, 1));
    compressed_junk.extend_from_slice(b"junk");
    cases.push(compressed_junk);

    let mut plain_initial = header(1, 0, 1);
    plain_initial.extend(block(1, 4, 0, 0));
    plain_initial.extend_from_slice(b"ABCD");
    cases.push(plain_initial.clone());

    let mut initial_and_channel = plain_initial.clone();
    initial_and_channel.extend(block(2, 0, 0, 0));
    cases.push(initial_and_channel);

    let mut initial_and_footer = plain_initial;
    initial_and_footer.extend(block(0x784C_566D, 0, 0, 0));
    cases.push(initial_and_footer);

    let mut bad_data_header = header(0, 0, 1);
    bad_data_header.extend(block(3, 0x800001, 0, 0));
    cases.push(bad_data_header);

    let mut truncated_block = header(0, 0, 1);
    truncated_block.extend_from_slice(&block(3, 16, 0, 0)[..10]);
    cases.push(truncated_block);

    cases
}

fn rust_load_ok(bytes: &[u8]) -> bool {
    let mut context = LogContext::create(None);
    context.load(Box::new(MemoryFile::from_bytes(bytes)))
}

#[test]
fn malformed_files_match_c() {
    for (index, bytes) in malformed_cases().iter().enumerate() {
        let c = unsafe { oracle_log_loaded(bytes.as_ptr(), bytes.len()) };
        let rust = rust_load_ok(bytes);
        assert_eq!(rust, c != 0, "load result differs for case {index}");
    }
}

#[test]
fn truncated_recordings_match_c() {
    for compression in [false, true] {
        let log = record_c(&recording_script(), compression, 0x33, 1);
        // Keep the initial state and channel headers, then cut into the data area.
        for cut in [
            0usize,
            8,
            15,
            16,
            20,
            40,
            64,
            128,
            log.len() / 2,
            log.len() - 1,
        ] {
            let bytes = &log[..cut.min(log.len())];
            let c_loaded = unsafe { oracle_log_loaded(bytes.as_ptr(), bytes.len()) };
            let rust_loaded = rust_load_ok(bytes);
            assert_eq!(rust_loaded, c_loaded != 0, "load differs at cut {cut}");
            if !rust_loaded {
                continue;
            }
            let rust_pb = RustPlayback::new(bytes);
            let c_pb = COraclePlayback::new(bytes);
            match (rust_pb, c_pb) {
                (Some(mut rust), Some(mut c)) => {
                    let rust_steps = drain(&mut rust);
                    let c_steps = drain(&mut c);
                    assert_eq!(rust_steps, c_steps, "stepping differs at cut {cut}");
                    assert_eq!(
                        rust.trace().to_vec(),
                        c.trace(),
                        "trace differs at cut {cut}"
                    );
                    assert_eq!(rust.state_hash(), c.state_hash());
                }
                (None, None) => {}
                (rust, c) => panic!(
                    "playback availability differs at cut {cut}: rust={}, c={}",
                    rust.is_some(),
                    c.is_some()
                ),
            }
        }
    }
}

/// Offset of the first `BLOCK_DATA` header in a log.
fn first_data_offset(log: &[u8]) -> Option<usize> {
    if log.len() < 16 || &log[0..4] != b"mVL\0" {
        return None;
    }
    let flags = u32::from_le_bytes(log[4..8].try_into().ok()?);
    let n_channels = u32::from_le_bytes(log[12..16].try_into().ok()?);
    let mut position = 16;
    if flags & 1 != 0 {
        let length = u32::from_le_bytes(log.get(position + 4..position + 8)?.try_into().ok()?);
        position += 16 + length as usize;
    }
    position += 16 * n_channels as usize;
    while position + 16 <= log.len() {
        let block_type = u32::from_le_bytes(log[position..position + 4].try_into().ok()?);
        let length = u32::from_le_bytes(log[position + 4..position + 8].try_into().ok()?);
        if block_type == 3 {
            return Some(position);
        }
        position += 16 + length as usize;
    }
    None
}

#[test]
fn corrupted_data_blocks_match_c() {
    let log = record_c(&recording_script(), false, 0x44, 1);
    let mut cases = Vec::new();

    // Corrupt the first data block header's type/length once we can find it.
    let prefix = first_data_offset(&log).expect("a data block was recorded");
    for value in [0u32, 2, 3, 0x800001] {
        let mut bytes = log.clone();
        bytes[prefix..prefix + 4].copy_from_slice(&value.to_le_bytes());
        cases.push(bytes);
    }
    let mut bytes = log.clone();
    bytes[prefix + 4..prefix + 8].copy_from_slice(&0u32.to_le_bytes());
    cases.push(bytes);

    for (index, bytes) in cases.iter().enumerate() {
        let rust_pb = RustPlayback::new(bytes);
        let c_pb = COraclePlayback::new(bytes);
        match (rust_pb, c_pb) {
            (Some(mut rust), Some(mut c)) => {
                let rust_steps = drain(&mut rust);
                let c_steps = drain(&mut c);
                assert_eq!(rust_steps, c_steps, "stepping differs for case {index}");
                assert_eq!(
                    rust.trace().to_vec(),
                    c.trace(),
                    "trace differs for case {index}"
                );
                assert_eq!(rust.state_hash(), c.state_hash());
            }
            (None, None) => {}
            (rust, c) => panic!(
                "playback availability differs for case {index}: rust={}, c={}",
                rust.is_some(),
                c.is_some()
            ),
        }
    }
}

/* -- Platform detection -------------------------------------------------- */

#[test]
fn platform_detection_matches_c() {
    let mut cases = malformed_cases();
    cases.push(header(0, 0, 1));
    cases.push(header(0, 1, 1));

    for (index, bytes) in cases.iter().enumerate() {
        let c = unsafe { oracle_log_is_compatible(bytes.as_ptr(), bytes.len()) };
        let rust = {
            let mut vf = MemoryFile::from_bytes(bytes);
            is_compatible(&mut vf).raw()
        };
        assert_eq!(rust, c, "compatibility differs for case {index}");

        let c_core = unsafe { oracle_log_core_find(bytes.as_ptr(), bytes.len()) };
        let rust_core = {
            let mut vf = MemoryFile::from_bytes(bytes);
            feature_video_log::core_find(&mut vf, |platform| Some(Box::new(PlayerCore(platform))))
                .map(|core| core.platform().raw())
                .unwrap_or(-1)
        };
        assert_eq!(rust_core, c_core, "core lookup differs for case {index}");
    }
}

/// Minimal core returned by `core_find` in the platform tests.
struct PlayerCore(Platform);

impl Core for PlayerCore {
    fn platform(&self) -> Platform {
        self.0
    }
    fn state_size(&self) -> usize {
        0
    }
    fn save_state(&mut self, _vf: &mut dyn VFile) -> bool {
        false
    }
    fn load_state(&mut self, _vf: &mut dyn VFile) -> bool {
        false
    }
    fn start_video_log(&mut self, _context: &mut LogContext) {}
    fn end_video_log(&mut self) {}
}

/* -- Video backend ------------------------------------------------------- */

struct RustBackend {
    layers: [Rectangle; VideoLayer::Max as usize],
    images: [[i32; 2]; VideoLayer::Max as usize],
}

impl RustBackend {
    fn new() -> Self {
        Self {
            layers: [Rectangle::default(); VideoLayer::Max as usize],
            images: [[0; 2]; VideoLayer::Max as usize],
        }
    }
}

impl VideoBackend for RustBackend {
    fn set_layer_dimensions(&mut self, layer: VideoLayer, dims: &Rectangle) {
        self.layers[layer as usize] = *dims;
    }

    fn layer_dimensions(&self, layer: VideoLayer, dims: &mut Rectangle) {
        *dims = self.layers[layer as usize];
    }

    fn set_image_size(&mut self, layer: VideoLayer, width: i32, height: i32) {
        self.images[layer as usize] = [width, height];
    }

    fn image_size(&self, layer: VideoLayer, width: &mut i32, height: &mut i32) {
        *width = self.images[layer as usize][0];
        *height = self.images[layer as usize][1];
    }
}

#[test]
fn video_backend_matches_c() {
    unsafe {
        let c = oracle_backend_new();
        let mut rust = RustBackend::new();

        oracle_backend_set_image(c, VideoLayer::Image as i32, 240, 160);
        rust.set_image_size(VideoLayer::Image, 240, 160);
        oracle_backend_set_image(c, VideoLayer::Background as i32, 256, 176);
        rust.set_image_size(VideoLayer::Background, 256, 176);

        let layers = [
            (VideoLayer::Background, -8, -16, 240, 160),
            (VideoLayer::Bezel, 0, 0, 0, 0),
            (VideoLayer::Image, 0, 0, 240, 160),
            (VideoLayer::Overlay0, 4, 5, 10, 20),
            (VideoLayer::Overlay9, -3, 7, 1, 1),
        ];
        for &(layer, x, y, width, height) in &layers {
            oracle_backend_set_layer(c, layer as i32, x, y, width, height);
            rust.set_layer_dimensions(
                layer,
                &Rectangle {
                    x,
                    y,
                    width,
                    height,
                },
            );
        }

        let mut x = 0;
        let mut y = 0;
        let mut width = 0;
        let mut height = 0;
        oracle_backend_get_frame(c, &mut x, &mut y, &mut width, &mut height);
        let frame = get_frame(&rust);
        assert_eq!(
            (x, y, width, height),
            (frame.x, frame.y, frame.width, frame.height)
        );

        let mut c_width = 0;
        let mut c_height = 0;
        oracle_backend_get_frame_size(c, &mut c_width, &mut c_height);
        assert_eq!((c_width, c_height), get_frame_size(&rust));

        for scale in [0u32, 1, 2, 3, 7] {
            oracle_backend_recenter(c, scale);
            recenter(&mut rust, scale);
            for layer_index in 0..VideoLayer::Max as i32 {
                oracle_backend_get_layer(c, layer_index, &mut x, &mut y, &mut width, &mut height);
                let layer = rust.layers[layer_index as usize];
                assert_eq!(
                    (x, y, width, height),
                    (layer.x, layer.y, layer.width, layer.height),
                    "layer {layer_index} differs at scale {scale}"
                );
            }
            oracle_backend_get_frame(c, &mut x, &mut y, &mut width, &mut height);
            let frame = get_frame(&rust);
            assert_eq!(
                (x, y, width, height),
                (frame.x, frame.y, frame.width, frame.height)
            );
        }

        oracle_backend_free(c);
    }
}
