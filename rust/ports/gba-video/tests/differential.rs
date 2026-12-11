//! Differential tests against `src/gba/video.c`, driven through `src/core/timing.c` and the
//! `io.c` video write path.
//!
//! `build.rs` compiles the C original with a fake machine: the renderer, the OAM/PRAM/VRAM
//! storage, the DMA/frame/IRQ/sync callbacks and the I/O block are visible, and every callback is
//! logged in order. The Rust side implements [`VideoHost`] over the same observable state.
//!
//! Rendering itself is not compared pixel for pixel: `video.c` has no renderer, only the seam.
//! What is compared is the deterministic part the unit owns: the sequence of `drawScanline`,
//! `finishFrame`, `reset` and `writeVideoRegister` calls (with the dummy renderer's mask results),
//! the scanline numbers, plus every host callback (frame boundaries, DMA runs, IRQs with their
//! cycles-late values, post-frame and interrupt).

use std::ffi::c_void;

use gba_video::reg;
use gba_video::{
    EventMode, GBA_IRQ_HBLANK, GBA_IRQ_VBLANK, GBA_IRQ_VCOUNTER, GBA_SIZE_OAM,
    GBA_SIZE_PALETTE_RAM, GBA_SIZE_VRAM, GBA_VIDEO_OBJ_SIZES, VIDEO_EVENT_PRIORITY, Video,
    VideoHost, VideoRenderer, mask_video_register,
};

unsafe extern "C" {
    fn oracle_video_new(full_bios: i32) -> *mut c_void;
    fn oracle_video_free(handle: *mut c_void);
    fn oracle_clear_events(handle: *mut c_void);
    fn oracle_write_io(handle: *mut c_void, address: u16, value: u16);
    fn oracle_read_io(handle: *mut c_void, address: u16) -> u16;
    fn oracle_reset(handle: *mut c_void);
    fn oracle_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_next_event(handle: *mut c_void) -> i32;
    fn oracle_event_until(handle: *mut c_void) -> i32;
    fn oracle_set_relative(handle: *mut c_void, relative: i32);
    fn oracle_master_cycles(handle: *mut c_void) -> u32;
    fn oracle_vcount(handle: *mut c_void) -> i32;
    fn oracle_stall_mask(handle: *mut c_void) -> u32;
    fn oracle_frame_counter(handle: *mut c_void) -> u32;
    fn oracle_frameskip(handle: *mut c_void) -> i32;
    fn oracle_frameskip_counter(handle: *mut c_void) -> i32;
    fn oracle_set_frameskip(handle: *mut c_void, frameskip: i32);
    fn oracle_event_when(handle: *mut c_void) -> u32;
    fn oracle_event_priority(handle: *mut c_void) -> u32;
    fn oracle_obj_size(index: u32, axis: u32) -> i32;
    fn oracle_irq_number(which: i32) -> i32;
    fn oracle_event_mode(handle: *mut c_void) -> u32;
    fn oracle_vram_byte(handle: *mut c_void, address: u32) -> u8;
    fn oracle_pram_word(handle: *mut c_void, index: u32) -> u16;
    fn oracle_oam_word(handle: *mut c_void, index: u32) -> u16;
    fn oracle_set_vram_byte(handle: *mut c_void, address: u32, value: u8);
    fn oracle_set_pram_word(handle: *mut c_void, index: u32, value: u16);
    fn oracle_set_oam_word(handle: *mut c_void, index: u32, value: u16);
    fn oracle_host_event_count(handle: *mut c_void) -> usize;
    fn oracle_host_event_kind(handle: *mut c_void, index: usize) -> i32;
    fn oracle_host_event_value(handle: *mut c_void, index: usize) -> i32;
    fn oracle_host_event_late(handle: *mut c_void, index: usize) -> u32;
    fn oracle_renderer_event_count(handle: *mut c_void) -> usize;
    fn oracle_renderer_event_kind(handle: *mut c_void, index: usize) -> i32;
    fn oracle_renderer_event_a(handle: *mut c_void, index: usize) -> u32;
    fn oracle_renderer_event_b(handle: *mut c_void, index: usize) -> u32;

    fn oracle_state_new() -> *mut c_void;
    fn oracle_state_free(state: *mut c_void);
    fn oracle_serialize(handle: *mut c_void, state: *mut c_void);
    fn oracle_deserialize(handle: *mut c_void, state: *mut c_void);
    fn oracle_prepare_deserialize(handle: *mut c_void, master_cycles: u32);
    fn oracle_state_next_event(state: *mut c_void) -> u32;
    fn oracle_state_flags(state: *mut c_void) -> u32;
    fn oracle_state_frame_counter(state: *mut c_void) -> u32;
    fn oracle_state_vram_byte(state: *mut c_void, address: u32) -> u8;
    fn oracle_state_oam_word(state: *mut c_void, index: u32) -> u16;
    fn oracle_state_pram_word(state: *mut c_void, index: u32) -> u16;
    fn oracle_state_set_next_event(state: *mut c_void, value: u32);
    fn oracle_state_set_flags(state: *mut c_void, value: u32);
    fn oracle_state_set_frame_counter(state: *mut c_void, value: u32);
    fn oracle_state_set_version(state: *mut c_void, version: u32);
    fn oracle_state_set_vram_byte(state: *mut c_void, address: u32, value: u8);
    fn oracle_state_set_oam_word(state: *mut c_void, index: u32, value: u16);
    fn oracle_state_set_pram_word(state: *mut c_void, index: u32, value: u16);
    fn oracle_state_set_io(state: *mut c_void, address: u16, value: u16);
    fn oracle_state_set_audio_last_sample(state: *mut c_void, value: i32);
    fn oracle_copy_video_memory_to_state(handle: *mut c_void, state: *mut c_void);
}

const EV_FRAME_STARTED: i32 = 1;
const EV_FRAME_ENDED: i32 = 2;
const EV_POST_FRAME: i32 = 3;
const EV_INTERRUPT: i32 = 4;
const EV_IRQ: i32 = 5;
const EV_DMA_HBLANK: i32 = 6;
const EV_DMA_VBLANK: i32 = 7;
const EV_DMA_DISPLAY_START: i32 = 8;

const RE_RESET: i32 = 1;
const RE_WRITE_REGISTER: i32 = 2;
const RE_DRAW_SCANLINE: i32 = 3;
const RE_FINISH_FRAME: i32 = 4;
const RE_WRITE_PALETTE: i32 = 5;
const RE_WRITE_OAM: i32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostEvent {
    kind: i32,
    value: i32,
    late: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RendererEvent {
    kind: i32,
    a: u32,
    b: u32,
}

/// The machine state shared with the C oracle: I/O words, video memory and the callback log.
struct TestHost {
    io: [u16; reg::IO_WORDS],
    vram: Vec<u8>,
    pram: Vec<u8>,
    oam: Vec<u8>,
    full_bios: bool,
    relative: i32,
    events: Vec<HostEvent>,
}

impl TestHost {
    fn new(full_bios: bool) -> Self {
        let mut host = Self {
            io: [0; reg::IO_WORDS],
            vram: vec![0; GBA_SIZE_VRAM],
            pram: vec![0; GBA_SIZE_PALETTE_RAM],
            oam: vec![0; GBA_SIZE_OAM],
            full_bios,
            relative: 0,
            events: Vec::new(),
        };
        // Video-related GBAIOInit defaults, mirrored by the oracle.
        host.io[(reg::DISPCNT >> 1) as usize] = 0x0080;
        host.io[(reg::BG2PA >> 1) as usize] = 0x100;
        host.io[(reg::BG2PD >> 1) as usize] = 0x100;
        host.io[(reg::BG3PA >> 1) as usize] = 0x100;
        host.io[(reg::BG3PD >> 1) as usize] = 0x100;
        host
    }

    fn push(&mut self, kind: i32, value: i32, late: u32) {
        self.events.push(HostEvent { kind, value, late });
    }
}

impl VideoHost for TestHost {
    fn read_io(&self, address: u16) -> u16 {
        self.io[(address >> 1) as usize]
    }

    fn write_io(&mut self, address: u16, value: u16) {
        self.io[(address >> 1) as usize] = value;
    }

    fn read_vram(&self, address: u32) -> u8 {
        self.vram[address as usize]
    }

    fn write_vram(&mut self, address: u32, value: u8) {
        self.vram[address as usize] = value;
    }

    fn read_pram(&self, address: u32) -> u8 {
        self.pram[address as usize]
    }

    fn write_pram(&mut self, address: u32, value: u8) {
        self.pram[address as usize] = value;
    }

    fn read_oam(&self, address: u32) -> u8 {
        self.oam[address as usize]
    }

    fn write_oam(&mut self, address: u32, value: u8) {
        self.oam[address as usize] = value;
    }

    fn full_bios(&self) -> bool {
        self.full_bios
    }

    fn cycle_delta(&self) -> i32 {
        self.relative
    }

    fn raise_irq(&mut self, irq: u8, cycles_late: u32) {
        self.push(EV_IRQ, i32::from(irq), cycles_late);
    }

    fn dma_hblank(&mut self, cycles_late: i32) {
        self.push(EV_DMA_HBLANK, cycles_late, 0);
    }

    fn dma_vblank(&mut self, cycles_late: i32) {
        self.push(EV_DMA_VBLANK, cycles_late, 0);
    }

    fn dma_display_start(&mut self, cycles_late: i32) {
        self.push(EV_DMA_DISPLAY_START, cycles_late, 0);
    }

    fn frame_started(&mut self) {
        self.push(EV_FRAME_STARTED, 0, 0);
    }

    fn frame_ended(&mut self) {
        self.push(EV_FRAME_ENDED, 0, 0);
    }

    fn post_frame(&mut self) {
        self.push(EV_POST_FRAME, 0, 0);
    }

    fn interrupt(&mut self) {
        self.push(EV_INTERRUPT, 0, 0);
    }
}

#[derive(Default)]
struct RecordingRenderer {
    events: Vec<RendererEvent>,
}

impl RecordingRenderer {
    fn push(&mut self, kind: i32, a: u32, b: u32) {
        self.events.push(RendererEvent { kind, a, b });
    }
}

impl VideoRenderer for RecordingRenderer {
    fn reset(&mut self) {
        self.push(RE_RESET, 0, 0);
    }

    fn write_video_register(&mut self, address: u16, value: u16) -> u16 {
        let masked = mask_video_register(address, value);
        self.push(RE_WRITE_REGISTER, u32::from(address), u32::from(masked));
        masked
    }

    fn draw_scanline<H: VideoHost + ?Sized>(&mut self, _host: &H, y: i32) {
        self.push(RE_DRAW_SCANLINE, y as u32, 0);
    }

    fn finish_frame<H: VideoHost + ?Sized>(&mut self, _host: &H) {
        self.push(RE_FINISH_FRAME, 0, 0);
    }

    fn write_palette(&mut self, address: u32, value: u16) {
        self.push(RE_WRITE_PALETTE, address, u32::from(value));
    }

    fn write_oam(&mut self, index: u32) {
        self.push(RE_WRITE_OAM, index, 0);
    }
}

struct Machine {
    video: Video<RecordingRenderer>,
    host: TestHost,
    oracle: *mut c_void,
}

impl Machine {
    fn new(full_bios: bool) -> Self {
        let mut host = TestHost::new(full_bios);
        let mut video = Video::new(RecordingRenderer::default());
        video.associate_renderer(&host, RecordingRenderer::default());
        video.reset(&mut host);
        let oracle = unsafe { oracle_video_new(i32::from(full_bios)) };
        assert!(!oracle.is_null());
        Self {
            video,
            host,
            oracle,
        }
    }

    fn clear_events(&mut self) {
        self.host.events.clear();
        self.video.renderer_mut().events.clear();
        unsafe { oracle_clear_events(self.oracle) };
    }

    fn write(&mut self, address: u16, value: u16) {
        self.video.write_register(&mut self.host, address, value);
        unsafe { oracle_write_io(self.oracle, address, value) };
    }

    fn tick(&mut self, cycles: i32) -> i32 {
        let rust = self.video.tick(&mut self.host, cycles);
        unsafe { oracle_tick(self.oracle, cycles) };
        let next = unsafe { oracle_next_event(self.oracle) };
        assert_eq!(rust, next, "mTimingNextEvent after {cycles} cycles");
        rust
    }

    fn set_relative(&mut self, relative: i32) {
        self.host.relative = relative;
        unsafe { oracle_set_relative(self.oracle, relative) };
    }

    fn set_frameskip(&mut self, frameskip: i32) {
        self.video.set_frameskip(frameskip);
        unsafe { oracle_set_frameskip(self.oracle, frameskip) };
    }

    fn set_vram(&mut self, address: usize, value: u8) {
        self.host.vram[address] = value;
        unsafe { oracle_set_vram_byte(self.oracle, address as u32, value) };
    }

    fn set_pram_word(&mut self, index: usize, value: u16) {
        let bytes = value.to_le_bytes();
        self.host.pram[index * 2] = bytes[0];
        self.host.pram[index * 2 + 1] = bytes[1];
        unsafe { oracle_set_pram_word(self.oracle, index as u32, value) };
    }

    fn set_oam_word(&mut self, index: usize, value: u16) {
        let bytes = value.to_le_bytes();
        self.host.oam[index * 2] = bytes[0];
        self.host.oam[index * 2 + 1] = bytes[1];
        unsafe { oracle_set_oam_word(self.oracle, index as u32, value) };
    }

    /// Compares the I/O block, the video unit's scalars and the event deadline.
    fn assert_state(&self) {
        for word in 0..reg::IO_WORDS {
            let address = (word as u16) << 1;
            assert_eq!(
                self.host.io[word],
                unsafe { oracle_read_io(self.oracle, address) },
                "io word {address:#05X}"
            );
        }
        assert_eq!(
            self.video.master_cycles(),
            unsafe { oracle_master_cycles(self.oracle) },
            "master cycles"
        );
        assert_eq!(
            self.video.vcount(),
            unsafe { oracle_vcount(self.oracle) },
            "vcount"
        );
        assert_eq!(
            self.video.stall_mask(),
            unsafe { oracle_stall_mask(self.oracle) },
            "stall mask"
        );
        assert_eq!(
            self.video.frame_counter(),
            unsafe { oracle_frame_counter(self.oracle) },
            "frame counter"
        );
        assert_eq!(
            self.video.frameskip(),
            unsafe { oracle_frameskip(self.oracle) },
            "frameskip"
        );
        assert_eq!(
            self.video.frameskip_counter(),
            unsafe { oracle_frameskip_counter(self.oracle) },
            "frameskip counter"
        );
        assert_eq!(
            self.video.next_event_time(&self.host),
            unsafe { oracle_next_event(self.oracle) },
            "next event distance"
        );
        assert_eq!(
            self.video.next_event_time(&self.host),
            unsafe { oracle_event_until(self.oracle) },
            "event until"
        );
        assert_eq!(
            self.video.event_when(),
            Some(unsafe { oracle_event_when(self.oracle) }),
            "event when"
        );
    }

    /// Compares the serialized callback mode; this runs `GBAVideoSerialize`, so use it at phase
    /// boundaries rather than every tick.
    fn assert_event_mode(&self) {
        assert_eq!(
            self.video.event_mode().serialized_mode(),
            unsafe { oracle_event_mode(self.oracle) },
            "event callback mode"
        );
    }

    fn assert_memory(&self) {
        for address in 0..GBA_SIZE_VRAM {
            assert_eq!(
                self.host.vram[address],
                unsafe { oracle_vram_byte(self.oracle, address as u32) },
                "vram byte {address:#06X}"
            );
        }
        for index in 0..GBA_SIZE_PALETTE_RAM / 2 {
            let word =
                u16::from_le_bytes([self.host.pram[index * 2], self.host.pram[index * 2 + 1]]);
            assert_eq!(
                word,
                unsafe { oracle_pram_word(self.oracle, index as u32) },
                "pram word {index:#05X}"
            );
        }
        for index in 0..GBA_SIZE_OAM / 2 {
            let word = u16::from_le_bytes([self.host.oam[index * 2], self.host.oam[index * 2 + 1]]);
            assert_eq!(
                word,
                unsafe { oracle_oam_word(self.oracle, index as u32) },
                "oam word {index:#05X}"
            );
        }
    }

    fn assert_events(&self) {
        let c_count = unsafe { oracle_host_event_count(self.oracle) };
        assert_eq!(self.host.events.len(), c_count, "host event count");
        for index in 0..c_count {
            let expected = HostEvent {
                kind: unsafe { oracle_host_event_kind(self.oracle, index) },
                value: unsafe { oracle_host_event_value(self.oracle, index) },
                late: unsafe { oracle_host_event_late(self.oracle, index) },
            };
            assert_eq!(self.host.events[index], expected, "host event {index}");
        }

        let c_count = unsafe { oracle_renderer_event_count(self.oracle) };
        assert_eq!(
            self.video.renderer().events.len(),
            c_count,
            "renderer event count"
        );
        for index in 0..c_count {
            let expected = RendererEvent {
                kind: unsafe { oracle_renderer_event_kind(self.oracle, index) },
                a: unsafe { oracle_renderer_event_a(self.oracle, index) },
                b: unsafe { oracle_renderer_event_b(self.oracle, index) },
            };
            assert_eq!(
                self.video.renderer().events[index],
                expected,
                "renderer event {index}"
            );
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        unsafe { oracle_video_free(self.oracle) };
    }
}

/// Deterministic xorshift generator for the randomized traces.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn range(&mut self, low: i32, high: i32) -> i32 {
        low + (self.next() % (high - low) as u32) as i32
    }
}

/// Copies the three I/O words `GBAVideoDeserialize` reads into the C savestate.
fn set_state_video_io(state: *mut c_void, io: &[u16; reg::IO_WORDS]) {
    unsafe {
        oracle_state_set_io(state, reg::DISPSTAT, io[(reg::DISPSTAT >> 1) as usize]);
        oracle_state_set_io(state, reg::DISPCNT, io[(reg::DISPCNT >> 1) as usize]);
        oracle_state_set_io(state, reg::VCOUNT, io[(reg::VCOUNT >> 1) as usize]);
    }
}

#[test]
fn mid_run_reset_matches() {
    let mut machine = Machine::new(false);
    machine.tick(141_421);
    machine.write(reg::DISPCNT, 0x1E40);
    machine.write(reg::DISPSTAT, 0x0038 | (33 << 8));
    machine.set_vram(0x1234, 0x7F);
    machine.set_pram_word(17, 0xABCD);
    machine.set_oam_word(31, 0x1357);
    machine.tick(67_890);
    machine.assert_state();

    machine.clear_events();
    machine.video.reset(&mut machine.host);
    unsafe { oracle_reset(machine.oracle) };
    machine.assert_state();
    machine.assert_event_mode();
    machine.assert_memory();
    machine.assert_events();
}

#[test]
fn reset_matches_for_both_bios_paths() {
    for full_bios in [false, true] {
        let machine = Machine::new(full_bios);
        machine.assert_state();
        machine.assert_event_mode();
        machine.assert_memory();
        machine.assert_events();
    }
}

#[test]
fn tick_trace_matches() {
    let mut machine = Machine::new(false);
    machine.clear_events();
    let mut rng = Rng(0x1234_5678);
    let mut total = 0;
    while total < 2_000_000 {
        let cycles = rng.range(1, 700);
        total += cycles;
        machine.tick(cycles);
        machine.assert_state();
        if total % 250_000 < 700 {
            machine.assert_event_mode();
        }
    }
    machine.assert_event_mode();
    machine.assert_events();
    machine.assert_memory();
}

#[test]
fn tick_trace_with_relative_cycles() {
    let mut machine = Machine::new(true);
    machine.clear_events();
    let mut rng = Rng(0x0BAD_F00D);
    for step in 0..4000 {
        if step == 100 {
            machine.set_relative(37);
        }
        if step == 2000 {
            machine.set_relative(-11);
        }
        machine.tick(rng.range(1, 500));
        machine.assert_state();
    }
    machine.assert_event_mode();
    machine.assert_events();
}

#[test]
fn random_register_writes_match() {
    let mut machine = Machine::new(false);
    machine.clear_events();
    let mut rng = Rng(0xDEAD_BEEF);
    // Every even address in the video block, including DISPSTAT and VCOUNT.
    let mut address = 0;
    while address < 0x60 {
        let value = rng.next() as u16;
        machine.write(address, value);
        machine.assert_state();
        address += 2;
    }
    machine.assert_events();
    machine.assert_event_mode();

    for _ in 0..2000 {
        let address = ((rng.next() % 0x30) as u16) << 1;
        let value = rng.next() as u16;
        machine.write(address, value);
        machine.assert_state();
    }
    // Unaligned I/O addresses follow io.c's raw-store path where the fast path does not apply.
    for address in [1u16, 3, 5, 7, 9, 0x4D, 0x4F, 0x57, 0x5F] {
        let value = rng.next() as u16;
        machine.write(address, value);
        machine.assert_state();
    }
    machine.assert_event_mode();

    // Let a frame's worth of scanlines consume the configuration.
    machine.clear_events();
    for _ in 0..400 {
        machine.tick(rng.range(100, 1200));
        machine.assert_state();
    }
    machine.assert_event_mode();
    machine.assert_events();
}

#[test]
fn mode_forced_blank_and_bg_controls_stall_mask() {
    let mut machine = Machine::new(false);
    let mut rng = Rng(0x5EED_51A1);
    for _ in 0..40 {
        let mode = (rng.next() % 8) as u16;
        let forced_blank = if rng.next() & 1 != 0 { 0x0080 } else { 0 };
        let bg_enables = (rng.next() as u16) & 0x0F00;
        let dispcnt = mode | forced_blank | bg_enables | 0x0001;
        machine.write(reg::DISPCNT, dispcnt);
        machine.write(reg::BG0CNT, rng.next() as u16);
        machine.write(reg::BG1CNT, rng.next() as u16);
        machine.write(reg::BG2CNT, rng.next() as u16);
        machine.write(reg::BG3CNT, rng.next() as u16);

        // Walk to the next drawing event with a visible scanline so the mask is recomputed.
        while machine.video.vcount() >= 160 || machine.video.event_mode() != EventMode::StartHblank
        {
            machine.video.tick(&mut machine.host, 224);
            unsafe { oracle_tick(machine.oracle, 224) };
        }
        machine.assert_state();
    }
    machine.assert_events();
}

#[test]
fn frame_counts_and_frameskip_match() {
    let mut machine = Machine::new(false);
    for frameskip in 0..4 {
        machine.set_frameskip(frameskip);
        machine.clear_events();
        for _ in 0..3 {
            machine.tick(280_896);
            machine.assert_state();
        }
        machine.assert_event_mode();
        machine.assert_events();
    }
}

#[test]
fn display_interrupts_match() {
    let mut machine = Machine::new(true);
    // All three IRQs, VCOUNT match at a visible and a blanking scanline.
    for setting in [0u16, 42, 160, 227] {
        machine.write(reg::DISPSTAT, 0x0038 | (setting << 8));
        machine.clear_events();
        machine.tick(280_896 * 2);
        machine.assert_state();
        machine.assert_events();
    }
}

#[test]
fn dispstat_edge_trigger_matches() {
    let mut machine = Machine::new(false);
    // Reset leaves vcount at 0x7E; ask for a match on that scanline.
    machine.write(reg::DISPSTAT, 0x0020 | (0x7E << 8));
    machine.assert_state();
    machine.assert_events();
    // A second write with the status bit already set must not re-trigger.
    machine.write(reg::DISPSTAT, 0x0020 | (0x7E << 8));
    machine.assert_state();
    machine.assert_events();
}

#[test]
fn vcount_writes_are_dropped() {
    let mut machine = Machine::new(false);
    machine.clear_events();
    machine.write(reg::VCOUNT, 0x00FF);
    machine.assert_state();
    machine.assert_events();
}

#[test]
fn serialization_matches() {
    let mut machine = Machine::new(false);
    // Produce non-trivial memory and timing state.
    let mut rng = Rng(0xABAD_1DEA);
    machine.tick(123_456);
    machine.write(reg::DISPCNT, 0x1F40);
    machine.write(reg::DISPSTAT, 0x0038 | (77 << 8));
    for index in 0..64usize {
        let value = rng.next() as u16;
        machine.write(reg::BG0HOFS + (index % 8) as u16 * 2, value);
        machine.set_pram_word(index, value);
        machine.set_oam_word(index, value.rotate_left(8));
        machine.set_vram(index, (value & 0xFF) as u8);
    }
    machine.tick(50_000);
    machine.assert_state();

    let state = unsafe { oracle_state_new() };
    assert!(!state.is_null());
    unsafe { oracle_copy_video_memory_to_state(machine.oracle, state) };
    unsafe { oracle_serialize(machine.oracle, state) };
    let rust = machine.video.snapshot(&machine.host);

    assert_eq!(rust.next_event, unsafe { oracle_state_next_event(state) });
    assert_eq!(rust.flags, unsafe { oracle_state_flags(state) });
    assert_eq!(rust.frame_counter, unsafe {
        oracle_state_frame_counter(state)
    });
    for (address, byte) in rust.vram.iter().enumerate() {
        assert_eq!(
            *byte,
            unsafe { oracle_state_vram_byte(state, address as u32) },
            "state vram {address:#06X}"
        );
    }
    for index in 0..GBA_SIZE_PALETTE_RAM / 2 {
        let word = u16::from_le_bytes([rust.pram[index * 2], rust.pram[index * 2 + 1]]);
        assert_eq!(
            word,
            unsafe { oracle_state_pram_word(state, index as u32) },
            "state pram {index:#05X}"
        );
    }
    for index in 0..GBA_SIZE_OAM / 2 {
        let word = u16::from_le_bytes([rust.oam[index * 2], rust.oam[index * 2 + 1]]);
        assert_eq!(
            word,
            unsafe { oracle_state_oam_word(state, index as u32) },
            "state oam {index:#05X}"
        );
    }

    // Restore into a fresh pair with modified state and compare the outcome.
    let mut restored = Machine::new(true);
    restored.tick(70_000);
    restored.clear_events();

    let mut changed = rust.clone();
    changed.vram.fill(0xA5);
    changed.pram[2] = 0x34;
    changed.pram[3] = 0x12;
    changed.oam[0] = 0x78;
    changed.oam[1] = 0x56;
    changed.next_event = 777;
    changed.flags = 2;
    changed.frame_counter = 99;

    let mut rust_io = [0u16; reg::IO_WORDS];
    rust_io.copy_from_slice(&restored.host.io);
    // The serialized I/O block holds DISPSTAT/DISPCNT/VCOUNT at deserialize time.
    rust_io[(reg::DISPSTAT >> 1) as usize] = 0x0038 | (100 << 8);
    rust_io[(reg::DISPCNT >> 1) as usize] = 0x1F40;
    rust_io[(reg::VCOUNT >> 1) as usize] = 123;

    unsafe {
        for address in 0..GBA_SIZE_VRAM {
            oracle_state_set_vram_byte(state, address as u32, 0xA5);
        }
        oracle_state_set_pram_word(state, 1, 0x1234);
        oracle_state_set_oam_word(state, 0, 0x5678);
        oracle_state_set_next_event(state, 777);
        oracle_state_set_flags(state, 2);
        oracle_state_set_frame_counter(state, 99);
        oracle_state_set_io(state, reg::DISPSTAT, rust_io[(reg::DISPSTAT >> 1) as usize]);
        oracle_state_set_io(state, reg::DISPCNT, rust_io[(reg::DISPCNT >> 1) as usize]);
        oracle_state_set_io(state, reg::VCOUNT, rust_io[(reg::VCOUNT >> 1) as usize]);
        oracle_state_set_version(state, 0x0100_0007);
        oracle_prepare_deserialize(restored.oracle, restored.video.master_cycles());
        oracle_deserialize(restored.oracle, state);
    }
    restored
        .video
        .restore(&mut restored.host, &changed, &rust_io, 0x0100_0007, 0);
    restored.assert_state();
    restored.assert_event_mode();
    restored.assert_memory();
    restored.assert_events();

    unsafe { oracle_state_free(state) };
}

#[test]
fn serialization_legacy_next_event_matches() {
    let mut machine = Machine::new(true);
    machine.tick(90_000);

    let state = unsafe { oracle_state_new() };
    unsafe { oracle_copy_video_memory_to_state(machine.oracle, state) };
    unsafe { oracle_serialize(machine.oracle, state) };

    let rust = machine.video.snapshot(&machine.host);
    let mut rust_io = [0u16; reg::IO_WORDS];
    rust_io.copy_from_slice(&machine.host.io);
    set_state_video_io(state, &rust_io);

    let mut restored = Machine::new(false);
    restored.tick(10_000);
    restored.clear_events();

    unsafe {
        oracle_state_set_version(state, 0x0100_0006);
        oracle_state_set_audio_last_sample(state, 321);
        oracle_state_set_vram_byte(state, 0, 0x5A);
        oracle_state_set_pram_word(state, 0, 0xBEEF);
        oracle_state_set_oam_word(state, 1, 0xCAFE);
        oracle_prepare_deserialize(restored.oracle, restored.video.master_cycles());
        oracle_deserialize(restored.oracle, state);
    }
    let mut changed = rust;
    changed.vram[0] = 0x5A;
    changed.pram[0] = 0xEF;
    changed.pram[1] = 0xBE;
    changed.oam[2] = 0xFE;
    changed.oam[3] = 0xCA;
    restored
        .video
        .restore(&mut restored.host, &changed, &rust_io, 0x0100_0006, 321);
    restored.assert_state();
    restored.assert_event_mode();
    restored.assert_memory();
    restored.assert_events();

    unsafe { oracle_state_free(state) };
}

#[test]
fn palette_and_oam_notifications_on_restore_match() {
    let mut machine = Machine::new(false);
    machine.clear_events();
    let state = unsafe { oracle_state_new() };
    unsafe { oracle_copy_video_memory_to_state(machine.oracle, state) };
    unsafe { oracle_serialize(machine.oracle, state) };
    let rust = machine.video.snapshot(&machine.host);
    let mut rust_io = [0u16; reg::IO_WORDS];
    rust_io.copy_from_slice(&machine.host.io);
    set_state_video_io(state, &rust_io);

    // Palette and OAM already match, so no renderer notification may be emitted.
    unsafe {
        oracle_state_set_version(state, 0x0100_0007);
        oracle_prepare_deserialize(machine.oracle, machine.video.master_cycles());
        oracle_deserialize(machine.oracle, state);
    }
    machine
        .video
        .restore(&mut machine.host, &rust, &rust_io, 0x0100_0007, 0);
    machine.assert_events();
    machine.assert_state();

    machine.clear_events();
    let mut changed = rust;
    changed.pram[0] ^= 0xFF;
    changed.oam[1] ^= 0xFF;
    unsafe {
        oracle_state_set_pram_word(
            state,
            0,
            u16::from_le_bytes([changed.pram[0], changed.pram[1]]),
        );
        oracle_state_set_oam_word(
            state,
            0,
            u16::from_le_bytes([changed.oam[0], changed.oam[1]]),
        );
        oracle_prepare_deserialize(machine.oracle, machine.video.master_cycles());
        oracle_deserialize(machine.oracle, state);
    }
    machine
        .video
        .restore(&mut machine.host, &changed, &rust_io, 0x0100_0007, 0);
    machine.assert_events();
    machine.assert_state();
    machine.assert_memory();

    unsafe { oracle_state_free(state) };
}

#[test]
fn obj_sizes_and_event_priority_match() {
    let machine = Machine::new(false);
    assert!(machine.video.event_when().is_some());
    assert_eq!(
        unsafe { oracle_event_priority(machine.oracle) },
        VIDEO_EVENT_PRIORITY
    );
    for index in 0..16u32 {
        for axis in 0..2u32 {
            assert_eq!(
                GBA_VIDEO_OBJ_SIZES[index as usize][axis as usize],
                unsafe { oracle_obj_size(index, axis) },
                "obj size {index}/{axis}"
            );
        }
    }
}

#[test]
fn irq_constants_match() {
    assert_eq!(i32::from(GBA_IRQ_VBLANK), unsafe { oracle_irq_number(0) });
    assert_eq!(i32::from(GBA_IRQ_HBLANK), unsafe { oracle_irq_number(1) });
    assert_eq!(i32::from(GBA_IRQ_VCOUNTER), unsafe { oracle_irq_number(2) });
}
