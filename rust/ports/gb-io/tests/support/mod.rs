//! Shared differential-test host: the safe twin of `tests/support/oracle.c`.
//!
//! [`Machine`] is the machine `io.c` dereferences through `struct GB*`. It owns the I/O page,
//! `IE`, model, double-speed latch, key source and SGB state, and dispatches every [`IoHost`]
//! hook to the ported unit crates: [`gb_audio::Audio`], [`gb_video::Video`] and
//! [`gb_peripherals::Timer`]. Serial and the memory entry points are recording stubs, exactly
//! like the oracle's.
//!
//! [`Fixture`] seeds identical state into the C oracle and the Rust machine, drives both with
//! the same calls and compares the full state after every step: the I/O page, model, SGB packet
//! assembler, audio PSG, timer schedule, video palette/STAT state, renderer callback stream and
//! every stub call.

#![allow(dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use gb_audio::{Audio, AudioHost, AudioStyle, StereoSample};
use gb_io::{GB_AUDIO_CGB, GB_AUDIO_DMG, IO_SIZE, Io, IoHost, SerializedIo};
use gb_peripherals::timer::{Timer, TimerHost};
use gb_video::{GbModel, Video, VideoHost, VideoRenderer};

pub const LOG_CAPACITY: usize = 1024;
pub const OAM_SIZE: usize = 0xA0;
pub const VRAM_SIZE: usize = 0x4000;
pub const AUDIO_SAMPLES: usize = 0x400;

pub mod render_kind {
    pub const INIT: i32 = 1;
    pub const DEINIT: i32 = 2;
    pub const WRITE_REGISTER: i32 = 3;
    pub const WRITE_PALETTE: i32 = 4;
    pub const WRITE_SGB_PACKET: i32 = 5;
    pub const DRAW_RANGE: i32 = 6;
    pub const FINISH_SCANLINE: i32 = 7;
    pub const FINISH_FRAME: i32 = 8;
    pub const ENABLE_SGB_BORDER: i32 = 9;
}

/// One renderer callback, in C log order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderCall {
    Init,
    Deinit,
    WriteRegister { address: u8, value: u8, ret: u8 },
    WritePalette { index: i32, value: u16 },
    WriteSgbPacket([u8; 16]),
    DrawRange { start: i32, end: i32, y: i32 },
    FinishScanline(i32),
    FinishFrame,
    EnableSgbBorder(bool),
}

/// `struct OracleState` in `oracle.c`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub io: [u8; IO_SIZE],
    pub ie: u8,
    pub model: u32,
    pub double_speed: u32,
    pub master_cycles: u32,
    pub relative_cycles: i32,
    pub execution_state: i32,
    pub key_source: u8,
    pub allow_opposing: u8,

    pub sgb_bit: i32,
    pub current_sgb_bits: u8,
    pub sgb_increment: u8,
    pub sgb_packet: [u8; 16],
    pub sgb_controllers: u8,
    pub sgb_current_controller: u8,

    pub video_mode: i32,
    pub video_ly: i32,
    pub video_x: i32,
    pub video_dot_clock: i32,
    pub video_stat: i32,
    pub video_bcp_index: i32,
    pub video_ocp_index: i32,
    pub video_bcp_increment: u8,
    pub video_ocp_increment: u8,
    pub video_vram_current_bank: i32,
    pub video_palette: [u16; 64],
    pub video_dmg_palette: [u16; 12],
    pub video_sgb_command_header: u8,
    pub video_sgb_buffer_index: i32,
    pub video_sgb_packet_buffer: [u8; 128],
    pub video_mode_scheduled: u8,
    pub video_frame_scheduled: u8,
    pub video_mode_in: i32,
    pub video_frame_in: i32,

    pub timer_internal_div: u32,
    pub timer_next_div: i32,
    pub timer_tima_period: u32,
    pub timer_irq_in: i32,
    pub timer_event_in: i32,
    pub timer_irq_scheduled: u8,
    pub timer_event_scheduled: u8,

    pub audio_enable: u8,
    pub audio_style: u32,
    pub audio_frame: i32,
    pub audio_skip_frame: u8,
    pub audio_volume_right: u8,
    pub audio_volume_left: u8,
    pub audio_ch_right: [u8; 4],
    pub audio_ch_left: [u8; 4],
    pub audio_playing: [u8; 4],

    pub audio_ch1_frequency: i32,
    pub audio_ch1_length: i32,
    pub audio_ch1_stop: u8,
    pub audio_ch1_last_update: i32,
    pub audio_ch1_index: u8,
    pub audio_ch1_sample: i8,
    pub audio_ch1_env_length: i32,
    pub audio_ch1_env_duty: i32,
    pub audio_ch1_env_step_time: i32,
    pub audio_ch1_env_initial_volume: i32,
    pub audio_ch1_env_current_volume: i32,
    pub audio_ch1_env_direction: u8,
    pub audio_ch1_env_dead: i32,
    pub audio_ch1_env_next_step: i32,
    pub audio_ch1_sweep_shift: i32,
    pub audio_ch1_sweep_time: i32,
    pub audio_ch1_sweep_step: i32,
    pub audio_ch1_sweep_direction: u8,
    pub audio_ch1_sweep_enable: u8,
    pub audio_ch1_sweep_occurred: u8,
    pub audio_ch1_sweep_real_frequency: i32,

    pub audio_ch2_frequency: i32,
    pub audio_ch2_length: i32,
    pub audio_ch2_stop: u8,
    pub audio_ch2_last_update: i32,
    pub audio_ch2_index: u8,
    pub audio_ch2_sample: i8,
    pub audio_ch2_env_length: i32,
    pub audio_ch2_env_duty: i32,
    pub audio_ch2_env_step_time: i32,
    pub audio_ch2_env_initial_volume: i32,
    pub audio_ch2_env_current_volume: i32,
    pub audio_ch2_env_direction: u8,
    pub audio_ch2_env_dead: i32,
    pub audio_ch2_env_next_step: i32,

    pub audio_ch3_length: i32,
    pub audio_ch3_volume: i32,
    pub audio_ch3_rate: i32,
    pub audio_ch3_size: u8,
    pub audio_ch3_bank: u8,
    pub audio_ch3_enable: u8,
    pub audio_ch3_sample: i8,
    pub audio_ch3_stop: u8,
    pub audio_ch3_readable: u8,
    pub audio_ch3_window: i32,
    pub audio_ch3_next_update: i32,
    pub audio_ch3_wavedata: [u8; 16],

    pub audio_ch4_ratio: i32,
    pub audio_ch4_frequency: i32,
    pub audio_ch4_power: u8,
    pub audio_ch4_stop: u8,
    pub audio_ch4_length: i32,
    pub audio_ch4_lfsr: u32,
    pub audio_ch4_n_samples: i32,
    pub audio_ch4_samples: i32,
    pub audio_ch4_last_event: u32,
    pub audio_ch4_sample: i8,
    pub audio_ch4_env_length: i32,
    pub audio_ch4_env_duty: i32,
    pub audio_ch4_env_step_time: i32,
    pub audio_ch4_env_initial_volume: i32,
    pub audio_ch4_env_current_volume: i32,
    pub audio_ch4_env_direction: u8,
    pub audio_ch4_env_dead: i32,
    pub audio_ch4_env_next_step: i32,

    pub audio_last_sample: i32,
    pub audio_sample_index: i32,
    pub audio_cap_left: i32,
    pub audio_cap_right: i32,
    pub audio_current_samples: [i16; gb_audio::GB_MAX_SAMPLES * 2],
    pub audio_sample_in: i32,
    pub audio_sample_scheduled: u8,
    pub audio_scheduling_factor: i32,

    pub irq_updates: u32,
    pub interrupts: u32,
    pub frame_started: u32,
    pub frame_ended: u32,
    pub post_frames: u32,
    pub keys_read: u32,
    pub sio_sb_writes: u32,
    pub sio_sc_writes: u32,
    pub sio_sb: u8,
    pub sio_sc: u8,
    pub dma_calls: u32,
    pub hdma5_calls: u32,
    pub wram_calls: u32,
    pub unmap_calls: u32,
    pub dma_base: u16,
    pub hdma5_value: u8,
    pub hdma5_return: u8,
    pub wram_bank: i32,

    pub log_count: u32,
    pub log_kind: [i32; LOG_CAPACITY],
    pub log_a: [i32; LOG_CAPACITY],
    pub log_b: [i32; LOG_CAPACITY],
    pub log_c: [i32; LOG_CAPACITY],
    pub log_packet: [u8; LOG_CAPACITY * 16],
}

impl Default for State {
    fn default() -> Self {
        Self {
            io: [0; IO_SIZE],
            ie: 0,
            model: 0,
            double_speed: 0,
            master_cycles: 0,
            relative_cycles: 0,
            execution_state: 0,
            key_source: 0,
            allow_opposing: 0,
            sgb_bit: 0,
            current_sgb_bits: 0,
            sgb_increment: 0,
            sgb_packet: [0; 16],
            sgb_controllers: 0,
            sgb_current_controller: 0,
            video_mode: 0,
            video_ly: 0,
            video_x: 0,
            video_dot_clock: 0,
            video_stat: 0,
            video_bcp_index: 0,
            video_ocp_index: 0,
            video_bcp_increment: 0,
            video_ocp_increment: 0,
            video_vram_current_bank: 0,
            video_palette: [0; 64],
            video_dmg_palette: [0; 12],
            video_sgb_command_header: 0,
            video_sgb_buffer_index: 0,
            video_sgb_packet_buffer: [0; 128],
            video_mode_scheduled: 0,
            video_frame_scheduled: 0,
            video_mode_in: 0,
            video_frame_in: 0,
            timer_internal_div: 0,
            timer_next_div: 0,
            timer_tima_period: 0,
            timer_irq_in: 0,
            timer_event_in: 0,
            timer_irq_scheduled: 0,
            timer_event_scheduled: 0,
            audio_enable: 0,
            audio_style: 0,
            audio_frame: 0,
            audio_skip_frame: 0,
            audio_volume_right: 0,
            audio_volume_left: 0,
            audio_ch_right: [0; 4],
            audio_ch_left: [0; 4],
            audio_playing: [0; 4],
            audio_ch1_frequency: 0,
            audio_ch1_length: 0,
            audio_ch1_stop: 0,
            audio_ch1_last_update: 0,
            audio_ch1_index: 0,
            audio_ch1_sample: 0,
            audio_ch1_env_length: 0,
            audio_ch1_env_duty: 0,
            audio_ch1_env_step_time: 0,
            audio_ch1_env_initial_volume: 0,
            audio_ch1_env_current_volume: 0,
            audio_ch1_env_direction: 0,
            audio_ch1_env_dead: 0,
            audio_ch1_env_next_step: 0,
            audio_ch1_sweep_shift: 0,
            audio_ch1_sweep_time: 0,
            audio_ch1_sweep_step: 0,
            audio_ch1_sweep_direction: 0,
            audio_ch1_sweep_enable: 0,
            audio_ch1_sweep_occurred: 0,
            audio_ch1_sweep_real_frequency: 0,
            audio_ch2_frequency: 0,
            audio_ch2_length: 0,
            audio_ch2_stop: 0,
            audio_ch2_last_update: 0,
            audio_ch2_index: 0,
            audio_ch2_sample: 0,
            audio_ch2_env_length: 0,
            audio_ch2_env_duty: 0,
            audio_ch2_env_step_time: 0,
            audio_ch2_env_initial_volume: 0,
            audio_ch2_env_current_volume: 0,
            audio_ch2_env_direction: 0,
            audio_ch2_env_dead: 0,
            audio_ch2_env_next_step: 0,
            audio_ch3_length: 0,
            audio_ch3_volume: 0,
            audio_ch3_rate: 0,
            audio_ch3_size: 0,
            audio_ch3_bank: 0,
            audio_ch3_enable: 0,
            audio_ch3_sample: 0,
            audio_ch3_stop: 0,
            audio_ch3_readable: 0,
            audio_ch3_window: 0,
            audio_ch3_next_update: 0,
            audio_ch3_wavedata: [0; 16],
            audio_ch4_ratio: 0,
            audio_ch4_frequency: 0,
            audio_ch4_power: 0,
            audio_ch4_stop: 0,
            audio_ch4_length: 0,
            audio_ch4_lfsr: 0,
            audio_ch4_n_samples: 0,
            audio_ch4_samples: 0,
            audio_ch4_last_event: 0,
            audio_ch4_sample: 0,
            audio_ch4_env_length: 0,
            audio_ch4_env_duty: 0,
            audio_ch4_env_step_time: 0,
            audio_ch4_env_initial_volume: 0,
            audio_ch4_env_current_volume: 0,
            audio_ch4_env_direction: 0,
            audio_ch4_env_dead: 0,
            audio_ch4_env_next_step: 0,
            audio_last_sample: 0,
            audio_sample_index: 0,
            audio_cap_left: 0,
            audio_cap_right: 0,
            audio_current_samples: [0; gb_audio::GB_MAX_SAMPLES * 2],
            audio_sample_in: 0,
            audio_sample_scheduled: 0,
            audio_scheduling_factor: 0,
            irq_updates: 0,
            interrupts: 0,
            frame_started: 0,
            frame_ended: 0,
            post_frames: 0,
            keys_read: 0,
            sio_sb_writes: 0,
            sio_sc_writes: 0,
            sio_sb: 0,
            sio_sc: 0,
            dma_calls: 0,
            hdma5_calls: 0,
            wram_calls: 0,
            unmap_calls: 0,
            dma_base: 0,
            hdma5_value: 0,
            hdma5_return: 0,
            wram_bank: 0,
            log_count: 0,
            log_kind: [0; LOG_CAPACITY],
            log_a: [0; LOG_CAPACITY],
            log_b: [0; LOG_CAPACITY],
            log_c: [0; LOG_CAPACITY],
            log_packet: [0; LOG_CAPACITY * 16],
        }
    }
}

/// The audio unit's host seam. It borrows the machine fields `GBAudio*` reaches for.
struct AudioSeam<'a> {
    io: &'a mut [u8; IO_SIZE],
    model: u32,
    double_speed: u32,
    timer_internal_div: u32,
    master_cycles: i32,
    relative_cycles: i32,
    sample_when: &'a mut i32,
    sample_scheduled: &'a mut bool,
    interrupts: &'a mut u32,
}

impl AudioHost for AudioSeam<'_> {
    fn current_time(&self) -> i32 {
        self.master_cycles.wrapping_add(self.relative_cycles)
    }

    fn schedule_sample(&mut self, cycles: i32) {
        *self.sample_when = self.current_time().wrapping_add(cycles);
        *self.sample_scheduled = true;
    }

    fn deschedule_sample(&mut self) {
        *self.sample_scheduled = false;
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn model(&self) -> u32 {
        self.model
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn timer_internal_div(&self) -> u32 {
        self.timer_internal_div
    }

    fn push_audio(&mut self, _samples: &[StereoSample]) {}
    fn clear_audio_buffer(&mut self) {}
    fn audio_buffer_available(&self) -> usize {
        0
    }
    fn interrupt(&mut self) {
        *self.interrupts += 1;
    }
}

/// The video unit's host seam.
struct VideoSeam<'a> {
    io: &'a mut [u8; IO_SIZE],
    vram: &'a mut [u8],
    oam: &'a mut [u8],
    model: u32,
    double_speed: u32,
    relative_cycles: i32,
    execution_state: i32,
    counters: &'a mut Counters,
    sgb_current_controller: &'a mut u8,
    sgb_controllers: u8,
}

impl VideoHost for VideoSeam<'_> {
    fn model(&self) -> GbModel {
        GbModel(self.model as u8)
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn vram(&self) -> &[u8] {
        self.vram
    }

    fn vram_mut(&mut self) -> &mut [u8] {
        self.vram
    }

    fn oam(&self) -> &[u8] {
        self.oam
    }

    fn oam_mut(&mut self) -> &mut [u8] {
        self.oam
    }

    fn cycle_delta(&self) -> i32 {
        self.relative_cycles
    }

    fn execution_state(&self) -> i32 {
        self.execution_state
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn update_irqs(&mut self) {
        self.counters.irq_updates += 1;
    }

    fn frame_started(&mut self) {
        self.counters.frame_started += 1;
    }

    fn frame_ended(&mut self) {
        self.counters.frame_ended += 1;
    }

    fn interrupt(&mut self) {
        self.counters.interrupts += 1;
    }

    fn post_frame(&mut self) {
        self.counters.post_frames += 1;
    }

    fn sgb_current_controller(&self) -> u8 {
        *self.sgb_current_controller
    }

    fn set_sgb_current_controller(&mut self, value: u8) {
        *self.sgb_current_controller = value;
    }

    fn sgb_controllers(&self) -> u8 {
        self.sgb_controllers
    }

    fn set_sgb_controllers(&mut self, _value: u8) {}
}

/// The timer unit's host seam.
struct TimerSeam<'a> {
    io: &'a mut [u8; IO_SIZE],
    double_speed: u32,
    relative_cycles: i32,
    execution_state: i32,
    model: u32,
    master_cycles: i32,
    sample_when: &'a mut i32,
    sample_scheduled: &'a mut bool,
    timer_internal_div: u32,
    audio: &'a mut Audio,
    counters: &'a mut Counters,
}

impl TimerHost for TimerSeam<'_> {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn execution_state(&self) -> i32 {
        self.execution_state
    }

    fn cycle_delta(&self) -> i32 {
        self.relative_cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn update_irqs(&mut self) {
        self.counters.irq_updates += 1;
    }

    fn audio_update_frame(&mut self) {
        let mut seam = AudioSeam {
            io: self.io,
            model: self.model,
            double_speed: self.double_speed,
            timer_internal_div: self.timer_internal_div,
            master_cycles: self.master_cycles,
            relative_cycles: self.relative_cycles,
            sample_when: self.sample_when,
            sample_scheduled: self.sample_scheduled,
            interrupts: &mut self.counters.interrupts,
        };
        self.audio.update_frame(&mut seam);
    }
}

/// A view-only timer host for `mTimingUntil`-style queries.
struct TimerView<'a> {
    io: &'a [u8; IO_SIZE],
    double_speed: u32,
    relative_cycles: i32,
    execution_state: i32,
}

impl TimerHost for TimerView<'_> {
    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn execution_state(&self) -> i32 {
        self.execution_state
    }

    fn cycle_delta(&self) -> i32 {
        self.relative_cycles
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, _register: u8, _value: u8) {}

    fn update_irqs(&mut self) {}

    fn audio_update_frame(&mut self) {}
}

/// Host-side counters, mirroring the oracle's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub irq_updates: u32,
    pub interrupts: u32,
    pub frame_started: u32,
    pub frame_ended: u32,
    pub post_frames: u32,
    pub keys_read: u32,
}

/// The serial stub.
#[derive(Clone, Copy, Debug, Default)]
pub struct SioStub {
    pub sb: u8,
    pub sc: u8,
    pub sb_writes: u32,
    pub sc_writes: u32,
}

/// The memory entry-point stub.
#[derive(Clone, Copy, Debug)]
pub struct MemoryStub {
    pub dma_base: u16,
    pub dma_calls: u32,
    pub hdma5_value: u8,
    pub hdma5_return: u8,
    pub hdma5_calls: u32,
    pub wram_bank: i32,
    pub wram_calls: u32,
    pub unmap_calls: u32,
}

impl Default for MemoryStub {
    fn default() -> Self {
        Self {
            dma_base: 0,
            dma_calls: 0,
            hdma5_value: 0,
            hdma5_return: 0xFF,
            hdma5_calls: 0,
            wram_bank: 0,
            wram_calls: 0,
            unmap_calls: 0,
        }
    }
}

/// The logging renderer, matching `OracleRenderer` in `oracle.c`.
#[derive(Clone)]
pub struct LogRenderer {
    pub log: Rc<RefCell<Vec<RenderCall>>>,
}

impl VideoRenderer for LogRenderer {
    fn init(&mut self, _model: GbModel, _borders: bool) {
        self.log.borrow_mut().push(RenderCall::Init);
    }

    fn deinit(&mut self) {
        self.log.borrow_mut().push(RenderCall::Deinit);
    }

    fn write_video_register(&mut self, address: u16, value: u8) -> u8 {
        self.log.borrow_mut().push(RenderCall::WriteRegister {
            address: address as u8,
            value,
            ret: value,
        });
        value
    }

    fn write_sgb_packet(&mut self, data: &[u8]) {
        let packet: [u8; 16] = data[..16].try_into().expect("SGB packet");
        self.log
            .borrow_mut()
            .push(RenderCall::WriteSgbPacket(packet));
    }

    fn write_palette(&mut self, index: i32, value: u16) {
        self.log
            .borrow_mut()
            .push(RenderCall::WritePalette { index, value });
    }

    fn draw_range(&mut self, start_x: i32, end_x: i32, y: i32) {
        self.log.borrow_mut().push(RenderCall::DrawRange {
            start: start_x,
            end: end_x,
            y,
        });
    }

    fn finish_scanline(&mut self, y: i32) {
        self.log.borrow_mut().push(RenderCall::FinishScanline(y));
    }

    fn finish_frame(&mut self) {
        self.log.borrow_mut().push(RenderCall::FinishFrame);
    }

    fn enable_sgb_border(&mut self, enable: bool) {
        self.log
            .borrow_mut()
            .push(RenderCall::EnableSgbBorder(enable));
    }
}

/// The Rust machine.
pub struct Machine {
    pub io: [u8; IO_SIZE],
    pub ie: u8,
    pub model: u32,
    pub double_speed: u32,
    pub master_cycles: i32,
    pub relative_cycles: i32,
    pub execution_state: i32,
    pub key_source: u8,
    pub allow_opposing: bool,

    pub sgb_bit: i32,
    pub current_sgb_bits: u8,
    pub sgb_increment: bool,
    pub sgb_packet: [u8; 16],
    pub sgb_controllers: u8,
    pub sgb_current_controller: u8,

    pub video: Video<LogRenderer>,
    pub vram: Vec<u8>,
    pub oam: Vec<u8>,
    pub audio: Audio,
    pub audio_style: AudioStyle,
    pub timer: Timer,
    pub sample_when: i32,
    pub sample_scheduled: bool,

    pub counters: Counters,
    pub sio: SioStub,
    pub memory: MemoryStub,
    pub log: Rc<RefCell<Vec<RenderCall>>>,
}

impl Machine {
    #[must_use]
    pub fn new(model: u32, style: AudioStyle) -> Self {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut machine = Self {
            io: [0; IO_SIZE],
            ie: 0,
            model,
            double_speed: 0,
            master_cycles: 0,
            relative_cycles: 0,
            execution_state: 3,
            key_source: 0xFF,
            allow_opposing: true,
            sgb_bit: 0,
            current_sgb_bits: 0,
            sgb_increment: false,
            sgb_packet: [0; 16],
            sgb_controllers: 0,
            sgb_current_controller: 0,
            vram: vec![0; VRAM_SIZE],
            oam: vec![0; OAM_SIZE],
            audio: Audio::new(AUDIO_SAMPLES, style),
            audio_style: style,
            timer: Timer::new(),
            sample_when: 0,
            sample_scheduled: false,
            counters: Counters::default(),
            sio: SioStub::default(),
            memory: MemoryStub::default(),
            log: log.clone(),
            video: Video::new(LogRenderer { log }),
        };
        machine.with_audio(|audio, seam| audio.reset(seam));
        machine.with_video(|video, seam| video.reset(seam));
        machine
    }

    fn with_audio<R>(&mut self, f: impl FnOnce(&mut Audio, &mut AudioSeam<'_>) -> R) -> R {
        let Self {
            audio,
            io,
            model,
            double_speed,
            timer,
            master_cycles,
            relative_cycles,
            sample_when,
            sample_scheduled,
            counters,
            ..
        } = self;
        let mut seam = AudioSeam {
            io,
            model: *model,
            double_speed: *double_speed,
            timer_internal_div: timer.internal_div,
            master_cycles: *master_cycles,
            relative_cycles: *relative_cycles,
            sample_when,
            sample_scheduled,
            interrupts: &mut counters.interrupts,
        };
        f(audio, &mut seam)
    }

    fn with_video<R>(
        &mut self,
        f: impl FnOnce(&mut Video<LogRenderer>, &mut VideoSeam<'_>) -> R,
    ) -> R {
        let Self {
            video,
            io,
            vram,
            oam,
            model,
            double_speed,
            relative_cycles,
            execution_state,
            counters,
            sgb_current_controller,
            sgb_controllers,
            ..
        } = self;
        let mut seam = VideoSeam {
            io,
            vram,
            oam,
            model: *model,
            double_speed: *double_speed,
            relative_cycles: *relative_cycles,
            execution_state: *execution_state,
            counters,
            sgb_current_controller,
            sgb_controllers: *sgb_controllers,
        };
        f(video, &mut seam)
    }

    fn with_timer<R>(&mut self, f: impl FnOnce(&mut Timer, &mut TimerSeam<'_>) -> R) -> R {
        let Self {
            timer,
            io,
            double_speed,
            relative_cycles,
            execution_state,
            model,
            master_cycles,
            sample_when,
            sample_scheduled,
            audio,
            counters,
            ..
        } = self;
        let mut seam = TimerSeam {
            io,
            double_speed: *double_speed,
            relative_cycles: *relative_cycles,
            execution_state: *execution_state,
            model: *model,
            master_cycles: *master_cycles,
            sample_when,
            sample_scheduled,
            timer_internal_div: timer.internal_div,
            audio,
            counters,
        };
        f(timer, &mut seam)
    }

    fn timer_view(&self) -> TimerView<'_> {
        TimerView {
            io: &self.io,
            double_speed: self.double_speed,
            relative_cycles: self.relative_cycles,
            execution_state: self.execution_state,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_machine(
        &mut self,
        model: u32,
        double_speed: u32,
        master_cycles: u32,
        relative_cycles: i32,
        execution_state: i32,
        key_source: u8,
        allow_opposing: bool,
    ) {
        self.model = model;
        self.double_speed = double_speed;
        self.master_cycles = master_cycles as i32;
        self.relative_cycles = relative_cycles;
        self.execution_state = execution_state;
        self.key_source = key_source;
        self.allow_opposing = allow_opposing;
        self.video.set_master_cycles(master_cycles as i32);
        self.timer.master_cycles = master_cycles as i32;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_sgb(
        &mut self,
        controller: u8,
        controllers: u8,
        bit: i32,
        current_bits: u8,
        increment: bool,
        packet: &[u8; 16],
    ) {
        self.sgb_current_controller = controller;
        self.sgb_controllers = controllers;
        self.sgb_bit = bit;
        self.current_sgb_bits = current_bits;
        self.sgb_increment = increment;
        self.sgb_packet = *packet;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_timer(
        &mut self,
        internal_div: u32,
        next_div: i32,
        tima_period: u32,
        irq_in: i32,
        event_in: i32,
        irq_scheduled: bool,
        event_scheduled: bool,
    ) {
        self.timer.internal_div = internal_div;
        self.timer.next_div = next_div;
        self.timer.tima_period = tima_period;
        self.with_timer(|timer, seam| {
            timer.deschedule_irq();
            timer.deschedule_update();
            timer.schedule_irq(seam, irq_in);
            timer.schedule_update(seam, event_in);
            if !irq_scheduled {
                timer.deschedule_irq();
            }
            if !event_scheduled {
                timer.deschedule_update();
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_video(
        &mut self,
        mode: i32,
        ly: i32,
        x: i32,
        dot_clock: i32,
        stat: i32,
        bcp_index: i32,
        ocp_index: i32,
        bcp_increment: bool,
        ocp_increment: bool,
    ) {
        self.video.mode = mode;
        self.video.ly = ly;
        self.video.x = x;
        self.video.dot_clock = dot_clock;
        self.video.stat = stat as u8;
        self.video.bcp_index = bcp_index;
        self.video.ocp_index = ocp_index;
        self.video.bcp_increment = bcp_increment;
        self.video.ocp_increment = ocp_increment;
    }

    pub fn set_video_palette(&mut self, index: usize, value: u16) {
        self.video.palette[index] = value;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_audio(
        &mut self,
        enable: bool,
        playing: [bool; 4],
        samples: [i8; 4],
        ch3_readable: bool,
        ch3_window: i32,
        ch3_rate: i32,
        ch3_enable: bool,
        frame: i32,
        wavedata: &[u8; 16],
    ) {
        self.audio.enable = enable;
        self.audio.playing_ch1 = playing[0];
        self.audio.playing_ch2 = playing[1];
        self.audio.playing_ch3 = playing[2];
        self.audio.playing_ch4 = playing[3];
        self.audio.ch1.sample = samples[0];
        self.audio.ch2.sample = samples[1];
        self.audio.ch3.sample = samples[2];
        self.audio.ch4.sample = samples[3];
        self.audio.ch3.readable = ch3_readable;
        self.audio.ch3.window = ch3_window;
        self.audio.ch3.rate = ch3_rate;
        self.audio.ch3.enable = ch3_enable;
        self.audio.frame = frame;
        for (index, &value) in wavedata.iter().enumerate() {
            self.audio.ch3.set_wave_byte(index, value);
        }
    }

    pub fn set_hdma5_return(&mut self, value: u8) {
        self.memory.hdma5_return = value;
    }
}

impl IoHost for Machine {
    fn read_io(&self, register: u8) -> u8 {
        self.io[usize::from(register)]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[usize::from(register)] = value;
    }

    fn read_ie(&self) -> u8 {
        self.ie
    }

    fn write_ie(&mut self, value: u8) {
        self.ie = value;
    }

    fn model(&self) -> u32 {
        self.model
    }

    fn set_model(&mut self, model: u32) {
        self.model = model;
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn update_irqs(&mut self) {
        self.counters.irq_updates += 1;
    }

    fn sio_write_sb(&mut self, value: u8) {
        self.sio.sb = value;
        self.sio.sb_writes += 1;
    }

    fn sio_write_sc(&mut self, value: u8) {
        self.sio.sc = value;
        self.sio.sc_writes += 1;
    }

    fn timer_div_reset(&mut self) {
        self.with_timer(|timer, seam| timer.div_reset(seam));
    }

    fn timer_update_tac(&mut self, value: u8) -> u8 {
        self.with_timer(|timer, seam| timer.write_tac(seam, value))
    }

    fn timer_until_irq(&self) -> i32 {
        self.timer.until_irq(&self.timer_view())
    }

    fn timer_deschedule_irq(&mut self) {
        self.timer.deschedule_irq();
    }

    fn audio_enabled(&self) -> bool {
        self.audio.enable
    }

    fn audio_style(&self) -> u32 {
        match self.audio_style {
            AudioStyle::Dmg => GB_AUDIO_DMG,
            AudioStyle::Cgb => GB_AUDIO_CGB,
            AudioStyle::Agb => gb_io::GB_AUDIO_AGB,
            AudioStyle::Gba => gb_io::GB_AUDIO_GBA,
        }
    }

    fn audio_current_time(&self) -> i32 {
        self.master_cycles.wrapping_add(self.relative_cycles)
    }

    fn audio_run(&mut self, timestamp: i32, channels: u32) {
        self.with_audio(|audio, seam| audio.run(seam, timestamp, channels));
    }

    fn audio_write_nr10(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr10(seam, value));
    }
    fn audio_write_nr11(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr11(seam, value));
    }
    fn audio_write_nr12(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr12(seam, value));
    }
    fn audio_write_nr13(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr13(seam, value));
    }
    fn audio_write_nr14(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr14(seam, value));
    }
    fn audio_write_nr21(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr21(seam, value));
    }
    fn audio_write_nr22(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr22(seam, value));
    }
    fn audio_write_nr23(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr23(seam, value));
    }
    fn audio_write_nr24(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr24(seam, value));
    }
    fn audio_write_nr30(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr30(seam, value));
    }
    fn audio_write_nr31(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr31(seam, value));
    }
    fn audio_write_nr32(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr32(seam, value));
    }
    fn audio_write_nr33(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr33(seam, value));
    }
    fn audio_write_nr34(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr34(seam, value));
    }
    fn audio_write_nr41(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr41(seam, value));
    }
    fn audio_write_nr42(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr42(seam, value));
    }
    fn audio_write_nr43(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr43(seam, value));
    }
    fn audio_write_nr44(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr44(seam, value));
    }
    fn audio_write_nr50(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr50(seam, value));
    }
    fn audio_write_nr51(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr51(seam, value));
    }
    fn audio_write_nr52(&mut self, value: u8) {
        self.with_audio(|audio, seam| audio.write_nr52(seam, value));
    }

    fn audio_playing_ch3(&self) -> bool {
        self.audio.playing_ch3
    }

    fn audio_ch3_readable(&self) -> bool {
        self.audio.ch3.readable
    }

    fn audio_ch3_window(&self) -> i32 {
        self.audio.ch3.window
    }

    fn audio_ch3_wave_byte(&self, index: usize) -> u8 {
        self.audio.ch3.wave_byte(index)
    }

    fn audio_ch3_set_wave_byte(&mut self, index: usize, value: u8) {
        self.audio.ch3.set_wave_byte(index, value);
    }

    fn audio_ch1_sample(&self) -> i8 {
        self.audio.ch1.sample
    }

    fn audio_ch2_sample(&self) -> i8 {
        self.audio.ch2.sample
    }

    fn audio_ch3_sample(&self) -> i8 {
        self.audio.ch3.sample
    }

    fn audio_ch4_sample(&self) -> i8 {
        self.audio.ch4.sample
    }

    fn video_process_dots(&mut self, cycles_late: u32) {
        self.with_video(|video, seam| video.process_dots(seam, cycles_late));
    }

    fn video_write_register(&mut self, address: u8, value: u8) -> u8 {
        self.video
            .renderer_mut()
            .write_video_register(u16::from(address), value)
    }

    fn video_write_lcdc(&mut self, value: u8) {
        self.with_video(|video, seam| video.write_lcdc(seam, value));
    }

    fn video_write_lyc(&mut self, value: u8) {
        self.with_video(|video, seam| video.write_lyc(seam, value));
    }

    fn video_write_palette(&mut self, address: u8, value: u8) {
        self.with_video(|video, seam| video.write_palette(seam, address, value));
    }

    fn video_write_stat(&mut self, value: u8) {
        self.with_video(|video, seam| video.write_stat(seam, value));
    }

    fn video_stat(&self) -> u8 {
        self.video.stat
    }

    fn video_write_sgb_packet(&mut self, data: &[u8; 16]) {
        self.with_video(|video, seam| video.write_sgb_packet(seam, data));
    }

    fn video_disable_cgb(&mut self) {
        self.with_video(|video, seam| video.disable_cgb(seam));
    }

    fn video_switch_bank(&mut self, value: u8) {
        self.with_video(|video, seam| video.switch_bank(seam, value));
    }

    fn video_bcp_index(&self) -> i32 {
        self.video.bcp_index
    }

    fn video_set_bcp_index(&mut self, index: i32) {
        self.video.bcp_index = index;
    }

    fn video_bcp_increment(&self) -> bool {
        self.video.bcp_increment
    }

    fn video_set_bcp_increment(&mut self, increment: bool) {
        self.video.bcp_increment = increment;
    }

    fn video_ocp_index(&self) -> i32 {
        self.video.ocp_index
    }

    fn video_set_ocp_index(&mut self, index: i32) {
        self.video.ocp_index = index;
    }

    fn video_ocp_increment(&self) -> bool {
        self.video.ocp_increment
    }

    fn video_set_ocp_increment(&mut self, increment: bool) {
        self.video.ocp_increment = increment;
    }

    fn video_palette_word(&self, index: usize) -> u16 {
        self.video.palette[index]
    }

    fn video_set_stat(&mut self, value: u8) {
        self.video.stat = value;
    }

    fn memory_dma(&mut self, base: u16) {
        self.memory.dma_base = base;
        self.memory.dma_calls += 1;
    }

    fn memory_write_hdma5(&mut self, value: u8) -> u8 {
        self.memory.hdma5_value = value;
        self.memory.hdma5_calls += 1;
        self.memory.hdma5_return
    }

    fn memory_switch_wram_bank(&mut self, bank: i32) {
        self.memory.wram_bank = bank;
        self.memory.wram_calls += 1;
    }

    fn unmap_bios(&mut self) {
        self.memory.unmap_calls += 1;
    }

    fn key_source(&self) -> u8 {
        self.key_source
    }

    fn allow_opposing_directions(&self) -> bool {
        self.allow_opposing
    }

    fn invoke_keys_read(&mut self) {
        self.counters.keys_read += 1;
    }

    fn sgb_current_controller(&self) -> u8 {
        self.sgb_current_controller
    }

    fn set_sgb_current_controller(&mut self, value: u8) {
        self.sgb_current_controller = value;
    }

    fn sgb_controllers(&self) -> u8 {
        self.sgb_controllers
    }

    fn set_sgb_controllers(&mut self, value: u8) {
        self.sgb_controllers = value;
    }

    fn sgb_bit(&self) -> i32 {
        self.sgb_bit
    }

    fn set_sgb_bit(&mut self, bit: i32) {
        self.sgb_bit = bit;
    }

    fn sgb_current_bits(&self) -> u8 {
        self.current_sgb_bits
    }

    fn set_sgb_current_bits(&mut self, bits: u8) {
        self.current_sgb_bits = bits;
    }

    fn sgb_increment(&self) -> bool {
        self.sgb_increment
    }

    fn set_sgb_increment(&mut self, increment: bool) {
        self.sgb_increment = increment;
    }

    fn sgb_packet_byte(&self, index: usize) -> u8 {
        self.sgb_packet[index]
    }

    fn set_sgb_packet_byte(&mut self, index: usize, value: u8) {
        self.sgb_packet[index] = value;
    }

    fn clear_sgb_packet(&mut self) {
        self.sgb_packet = [0; 16];
    }

    fn audio_set_enable(&mut self, enable: bool) {
        self.audio.enable = enable;
    }

    fn audio_set_playing_ch(&mut self, channel: usize, playing: bool) {
        match channel {
            0 => self.audio.playing_ch1 = playing,
            1 => self.audio.playing_ch2 = playing,
            2 => self.audio.playing_ch3 = playing,
            _ => self.audio.playing_ch4 = playing,
        }
    }

    fn audio_square_frequency(&self, channel: usize) -> i32 {
        if channel == 0 {
            self.audio.ch1.control.frequency
        } else {
            self.audio.ch2.control.frequency
        }
    }

    fn audio_set_square_frequency(&mut self, channel: usize, value: i32) {
        if channel == 0 {
            self.audio.ch1.control.frequency = value;
        } else {
            self.audio.ch2.control.frequency = value;
        }
    }

    fn audio_square_stop(&self, channel: usize) -> bool {
        if channel == 0 {
            self.audio.ch1.control.stop
        } else {
            self.audio.ch2.control.stop
        }
    }

    fn audio_set_square_stop(&mut self, channel: usize, stop: bool) {
        if channel == 0 {
            self.audio.ch1.control.stop = stop;
        } else {
            self.audio.ch2.control.stop = stop;
        }
    }

    fn audio_wave_rate(&self) -> i32 {
        self.audio.ch3.rate
    }

    fn audio_set_wave_rate(&mut self, rate: i32) {
        self.audio.ch3.rate = rate;
    }

    fn audio_wave_stop(&self) -> bool {
        self.audio.ch3.stop
    }

    fn audio_set_wave_stop(&mut self, stop: bool) {
        self.audio.ch3.stop = stop;
    }

    fn audio_noise_stop(&self) -> bool {
        self.audio.ch4.stop
    }

    fn audio_set_noise_stop(&mut self, stop: bool) {
        self.audio.ch4.stop = stop;
    }
}

impl Machine {
    #[must_use]
    #[allow(clippy::field_reassign_with_default)]
    pub fn state(&self) -> State {
        let mut state = State::default();
        state.io = self.io;
        state.ie = self.ie;
        state.model = self.model;
        state.double_speed = self.double_speed;
        state.master_cycles = self.master_cycles as u32;
        state.relative_cycles = self.relative_cycles;
        state.execution_state = self.execution_state;
        state.key_source = self.key_source;
        state.allow_opposing = u8::from(self.allow_opposing);

        state.sgb_bit = self.sgb_bit;
        state.current_sgb_bits = self.current_sgb_bits;
        state.sgb_increment = u8::from(self.sgb_increment);
        state.sgb_packet = self.sgb_packet;
        state.sgb_controllers = self.sgb_controllers;
        state.sgb_current_controller = self.sgb_current_controller;

        state.video_mode = self.video.mode;
        state.video_ly = self.video.ly;
        state.video_x = self.video.x;
        state.video_dot_clock = self.video.dot_clock;
        state.video_stat = i32::from(self.video.stat);
        state.video_bcp_index = self.video.bcp_index;
        state.video_ocp_index = self.video.ocp_index;
        state.video_bcp_increment = u8::from(self.video.bcp_increment);
        state.video_ocp_increment = u8::from(self.video.ocp_increment);
        state.video_vram_current_bank = self.video.vram_current_bank;
        state.video_palette = self.video.palette;
        state.video_dmg_palette = self.video.dmg_palette;
        state.video_sgb_command_header = self.video.sgb_command_header;
        state.video_sgb_buffer_index = self.video.sgb_buffer_index;
        state.video_sgb_packet_buffer = self.video.sgb_packet_buffer;
        state.video_mode_scheduled = u8::from(self.video.mode_scheduled());
        state.video_frame_scheduled = u8::from(self.video.frame_scheduled());
        let now = self.video.master_cycles() + self.relative_cycles;
        state.video_mode_in = self.video.mode_when().wrapping_sub(now);
        state.video_frame_in = self.video.frame_when().wrapping_sub(now);

        state.timer_internal_div = self.timer.internal_div;
        state.timer_next_div = self.timer.next_div;
        state.timer_tima_period = self.timer.tima_period;
        let view = self.timer_view();
        state.timer_irq_in = self.timer.until_irq(&view);
        state.timer_event_in = self.timer.until_update(&view);
        state.timer_irq_scheduled = u8::from(self.timer.irq_scheduled());
        state.timer_event_scheduled = u8::from(self.timer.update_scheduled());

        let audio = &self.audio;
        state.audio_enable = u8::from(audio.enable);
        state.audio_style = match audio.style {
            AudioStyle::Dmg => GB_AUDIO_DMG,
            AudioStyle::Cgb => GB_AUDIO_CGB,
            AudioStyle::Agb => gb_io::GB_AUDIO_AGB,
            AudioStyle::Gba => gb_io::GB_AUDIO_GBA,
        };
        state.audio_frame = audio.frame;
        state.audio_skip_frame = u8::from(audio.skip_frame);
        state.audio_volume_right = audio.volume_right;
        state.audio_volume_left = audio.volume_left;
        state.audio_ch_right = [
            u8::from(audio.ch1_right),
            u8::from(audio.ch2_right),
            u8::from(audio.ch3_right),
            u8::from(audio.ch4_right),
        ];
        state.audio_ch_left = [
            u8::from(audio.ch1_left),
            u8::from(audio.ch2_left),
            u8::from(audio.ch3_left),
            u8::from(audio.ch4_left),
        ];
        state.audio_playing = [
            u8::from(audio.playing_ch1),
            u8::from(audio.playing_ch2),
            u8::from(audio.playing_ch3),
            u8::from(audio.playing_ch4),
        ];

        state.audio_ch1_frequency = audio.ch1.control.frequency;
        state.audio_ch1_length = audio.ch1.control.length;
        state.audio_ch1_stop = u8::from(audio.ch1.control.stop);
        state.audio_ch1_last_update = audio.ch1.last_update;
        state.audio_ch1_index = audio.ch1.index;
        state.audio_ch1_sample = audio.ch1.sample;
        state.audio_ch1_env_length = audio.ch1.envelope.length;
        state.audio_ch1_env_duty = audio.ch1.envelope.duty;
        state.audio_ch1_env_step_time = audio.ch1.envelope.step_time;
        state.audio_ch1_env_initial_volume = audio.ch1.envelope.initial_volume;
        state.audio_ch1_env_current_volume = audio.ch1.envelope.current_volume;
        state.audio_ch1_env_direction = u8::from(audio.ch1.envelope.direction);
        state.audio_ch1_env_dead = audio.ch1.envelope.dead;
        state.audio_ch1_env_next_step = audio.ch1.envelope.next_step;
        state.audio_ch1_sweep_shift = audio.ch1.sweep.shift;
        state.audio_ch1_sweep_time = audio.ch1.sweep.time;
        state.audio_ch1_sweep_step = audio.ch1.sweep.step;
        state.audio_ch1_sweep_direction = u8::from(audio.ch1.sweep.direction);
        state.audio_ch1_sweep_enable = u8::from(audio.ch1.sweep.enable);
        state.audio_ch1_sweep_occurred = u8::from(audio.ch1.sweep.occurred);
        state.audio_ch1_sweep_real_frequency = audio.ch1.sweep.real_frequency;

        state.audio_ch2_frequency = audio.ch2.control.frequency;
        state.audio_ch2_length = audio.ch2.control.length;
        state.audio_ch2_stop = u8::from(audio.ch2.control.stop);
        state.audio_ch2_last_update = audio.ch2.last_update;
        state.audio_ch2_index = audio.ch2.index;
        state.audio_ch2_sample = audio.ch2.sample;
        state.audio_ch2_env_length = audio.ch2.envelope.length;
        state.audio_ch2_env_duty = audio.ch2.envelope.duty;
        state.audio_ch2_env_step_time = audio.ch2.envelope.step_time;
        state.audio_ch2_env_initial_volume = audio.ch2.envelope.initial_volume;
        state.audio_ch2_env_current_volume = audio.ch2.envelope.current_volume;
        state.audio_ch2_env_direction = u8::from(audio.ch2.envelope.direction);
        state.audio_ch2_env_dead = audio.ch2.envelope.dead;
        state.audio_ch2_env_next_step = audio.ch2.envelope.next_step;

        state.audio_ch3_length = audio.ch3.length as i32;
        state.audio_ch3_volume = audio.ch3.volume;
        state.audio_ch3_rate = audio.ch3.rate;
        state.audio_ch3_size = u8::from(audio.ch3.size);
        state.audio_ch3_bank = u8::from(audio.ch3.bank);
        state.audio_ch3_enable = u8::from(audio.ch3.enable);
        state.audio_ch3_sample = audio.ch3.sample;
        state.audio_ch3_stop = u8::from(audio.ch3.stop);
        state.audio_ch3_readable = u8::from(audio.ch3.readable);
        state.audio_ch3_window = audio.ch3.window;
        state.audio_ch3_next_update = audio.ch3.next_update;
        for (index, byte) in state.audio_ch3_wavedata.iter_mut().enumerate() {
            *byte = audio.ch3.wave_byte(index);
        }

        state.audio_ch4_ratio = audio.ch4.ratio;
        state.audio_ch4_frequency = audio.ch4.frequency;
        state.audio_ch4_power = u8::from(audio.ch4.power);
        state.audio_ch4_stop = u8::from(audio.ch4.stop);
        state.audio_ch4_length = audio.ch4.length;
        state.audio_ch4_lfsr = audio.ch4.lfsr;
        state.audio_ch4_n_samples = audio.ch4.n_samples;
        state.audio_ch4_samples = audio.ch4.samples;
        state.audio_ch4_last_event = audio.ch4.last_event;
        state.audio_ch4_sample = audio.ch4.sample;
        state.audio_ch4_env_length = audio.ch4.envelope.length;
        state.audio_ch4_env_duty = audio.ch4.envelope.duty;
        state.audio_ch4_env_step_time = audio.ch4.envelope.step_time;
        state.audio_ch4_env_initial_volume = audio.ch4.envelope.initial_volume;
        state.audio_ch4_env_current_volume = audio.ch4.envelope.current_volume;
        state.audio_ch4_env_direction = u8::from(audio.ch4.envelope.direction);
        state.audio_ch4_env_dead = audio.ch4.envelope.dead;
        state.audio_ch4_env_next_step = audio.ch4.envelope.next_step;

        state.audio_last_sample = audio.last_sample;
        state.audio_sample_index = audio.sample_index;
        state.audio_cap_left = audio.cap_left;
        state.audio_cap_right = audio.cap_right;
        for (index, sample) in audio.current_samples.iter().enumerate() {
            state.audio_current_samples[index * 2] = sample.left;
            state.audio_current_samples[index * 2 + 1] = sample.right;
        }
        let now = self.master_cycles.wrapping_add(self.relative_cycles);
        state.audio_sample_in = self.sample_when.wrapping_sub(now);
        state.audio_sample_scheduled = u8::from(self.sample_scheduled);
        state.audio_scheduling_factor = audio.timing_factor;

        state.irq_updates = self.counters.irq_updates;
        state.interrupts = self.counters.interrupts;
        state.frame_started = self.counters.frame_started;
        state.frame_ended = self.counters.frame_ended;
        state.post_frames = self.counters.post_frames;
        state.keys_read = self.counters.keys_read;
        state.sio_sb_writes = self.sio.sb_writes;
        state.sio_sc_writes = self.sio.sc_writes;
        state.sio_sb = self.sio.sb;
        state.sio_sc = self.sio.sc;
        state.dma_calls = self.memory.dma_calls;
        state.hdma5_calls = self.memory.hdma5_calls;
        state.wram_calls = self.memory.wram_calls;
        state.unmap_calls = self.memory.unmap_calls;
        state.dma_base = self.memory.dma_base;
        state.hdma5_value = self.memory.hdma5_value;
        state.hdma5_return = self.memory.hdma5_return;
        state.wram_bank = self.memory.wram_bank;

        let calls = self.log.borrow();
        state.log_count = calls.len().min(LOG_CAPACITY) as u32;
        for (i, call) in calls.iter().take(LOG_CAPACITY).enumerate() {
            let (kind, a, b, c) = match call {
                RenderCall::Init => (render_kind::INIT, 0, 0, 0),
                RenderCall::Deinit => (render_kind::DEINIT, 0, 0, 0),
                RenderCall::WriteRegister {
                    address,
                    value,
                    ret,
                } => (
                    render_kind::WRITE_REGISTER,
                    i32::from(*address),
                    i32::from(*value),
                    i32::from(*ret),
                ),
                RenderCall::WritePalette { index, value } => {
                    (render_kind::WRITE_PALETTE, *index, i32::from(*value), 0)
                }
                RenderCall::WriteSgbPacket(packet) => {
                    state.log_packet[i * 16..i * 16 + 16].copy_from_slice(packet);
                    (
                        render_kind::WRITE_SGB_PACKET,
                        i32::from(packet[0]),
                        i32::from(packet[1]),
                        0,
                    )
                }
                RenderCall::DrawRange { start, end, y } => {
                    (render_kind::DRAW_RANGE, *start, *end, *y)
                }
                RenderCall::FinishScanline(y) => (render_kind::FINISH_SCANLINE, *y, 0, 0),
                RenderCall::FinishFrame => (render_kind::FINISH_FRAME, 0, 0, 0),
                RenderCall::EnableSgbBorder(enable) => {
                    (render_kind::ENABLE_SGB_BORDER, i32::from(*enable), 0, 0)
                }
            };
            state.log_kind[i] = kind;
            state.log_a[i] = a;
            state.log_b[i] = b;
            state.log_c[i] = c;
        }
        state
    }
}

unsafe extern "C" {
    fn oracle_new(model: i32, style: i32) -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_init(handle: *mut c_void);
    fn oracle_reset(handle: *mut c_void);
    fn oracle_write(handle: *mut c_void, address: u32, value: u8);
    fn oracle_read(handle: *mut c_void, address: u32) -> u8;
    fn oracle_test_keypad_irq(handle: *mut c_void);
    fn oracle_clear_log(handle: *mut c_void);
    fn oracle_set_machine(
        handle: *mut c_void,
        model: u32,
        double_speed: u32,
        master_cycles: u32,
        relative_cycles: i32,
        execution_state: i32,
        key_source: u8,
        allow_opposing: u8,
    );
    fn oracle_set_sgb(
        handle: *mut c_void,
        controller: u8,
        controllers: u8,
        bit: i32,
        current_bits: u8,
        increment: u8,
        packet: *const u8,
    );
    fn oracle_set_timer(
        handle: *mut c_void,
        internal_div: u32,
        next_div: i32,
        tima_period: u32,
        irq_in: i32,
        event_in: i32,
        irq_scheduled: u8,
        event_scheduled: u8,
    );
    fn oracle_set_video(
        handle: *mut c_void,
        mode: i32,
        ly: i32,
        x: i32,
        dot_clock: i32,
        stat: i32,
        bcp_index: i32,
        ocp_index: i32,
        bcp_increment: u8,
        ocp_increment: u8,
    );
    fn oracle_set_video_palette(handle: *mut c_void, index: u32, value: u32);
    fn oracle_set_audio(
        handle: *mut c_void,
        enable: u8,
        playing0: u8,
        playing1: u8,
        playing2: u8,
        playing3: u8,
        sample1: i8,
        sample2: i8,
        sample3: i8,
        sample4: i8,
        ch3_readable: u8,
        ch3_window: i32,
        ch3_rate: i32,
        ch3_enable: u8,
        frame: i32,
        wavedata: *const u8,
    );
    fn oracle_set_hdma5_return(handle: *mut c_void, value: u8);
    fn oracle_serialize(handle: *mut c_void, io: *mut u8, ie: *mut u8);
    fn oracle_deserialize(handle: *mut c_void, io: *const u8, ie: u8);
    fn oracle_get_state(handle: *mut c_void, out: *mut State);
}

/// A C-oracle + Rust-machine pair.
pub struct Fixture {
    oracle: *mut c_void,
    pub machine: Machine,
}

impl Fixture {
    #[must_use]
    pub fn new(model: u32, style: AudioStyle) -> Self {
        let style_index = match style {
            AudioStyle::Dmg => 0,
            AudioStyle::Cgb => 1,
            AudioStyle::Agb => 2,
            AudioStyle::Gba => 3,
        };
        let oracle = unsafe { oracle_new(model as i32, style_index) };
        assert!(!oracle.is_null(), "oracle allocation failed");
        Self {
            oracle,
            machine: Machine::new(model, style),
        }
    }

    pub fn init(&mut self) {
        Io::init(&mut self.machine);
        unsafe { oracle_init(self.oracle) };
    }

    pub fn reset(&mut self) {
        Io::reset(&mut self.machine);
        unsafe { oracle_reset(self.oracle) };
    }

    pub fn write(&mut self, address: u8, value: u8) {
        unsafe { oracle_write(self.oracle, u32::from(address), value) };
        Io::write(&mut self.machine, address, value);
    }

    pub fn read(&mut self, address: u8) -> u8 {
        let expected = unsafe { oracle_read(self.oracle, u32::from(address)) };
        let actual = Io::read(&mut self.machine, address);
        assert_eq!(
            expected, actual,
            "read FF{address:02X}: oracle={expected:#04X} rust={actual:#04X}"
        );
        actual
    }

    pub fn try_read(&mut self, address: u8) -> (u8, u8) {
        let expected = unsafe { oracle_read(self.oracle, u32::from(address)) };
        let actual = Io::read(&mut self.machine, address);
        (expected, actual)
    }

    pub fn test_keypad_irq(&mut self) {
        unsafe { oracle_test_keypad_irq(self.oracle) };
        Io::test_keypad_irq(&mut self.machine);
    }

    pub fn clear_log(&mut self) {
        unsafe { oracle_clear_log(self.oracle) };
        self.machine.log.borrow_mut().clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_machine(
        &mut self,
        model: u32,
        double_speed: u32,
        master_cycles: u32,
        relative_cycles: i32,
        execution_state: i32,
        key_source: u8,
        allow_opposing: bool,
    ) {
        unsafe {
            oracle_set_machine(
                self.oracle,
                model,
                double_speed,
                master_cycles,
                relative_cycles,
                execution_state,
                key_source,
                u8::from(allow_opposing),
            );
        }
        self.machine.set_machine(
            model,
            double_speed,
            master_cycles,
            relative_cycles,
            execution_state,
            key_source,
            allow_opposing,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_sgb(
        &mut self,
        controller: u8,
        controllers: u8,
        bit: i32,
        current_bits: u8,
        increment: bool,
        packet: &[u8; 16],
    ) {
        unsafe {
            oracle_set_sgb(
                self.oracle,
                controller,
                controllers,
                bit,
                current_bits,
                u8::from(increment),
                packet.as_ptr(),
            );
        }
        self.machine.set_sgb(
            controller,
            controllers,
            bit,
            current_bits,
            increment,
            packet,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_timer(
        &mut self,
        internal_div: u32,
        next_div: i32,
        tima_period: u32,
        irq_in: i32,
        event_in: i32,
        irq_scheduled: bool,
        event_scheduled: bool,
    ) {
        unsafe {
            oracle_set_timer(
                self.oracle,
                internal_div,
                next_div,
                tima_period,
                irq_in,
                event_in,
                u8::from(irq_scheduled),
                u8::from(event_scheduled),
            );
        }
        self.machine.set_timer(
            internal_div,
            next_div,
            tima_period,
            irq_in,
            event_in,
            irq_scheduled,
            event_scheduled,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_video(
        &mut self,
        mode: i32,
        ly: i32,
        x: i32,
        dot_clock: i32,
        stat: i32,
        bcp_index: i32,
        ocp_index: i32,
        bcp_increment: bool,
        ocp_increment: bool,
    ) {
        unsafe {
            oracle_set_video(
                self.oracle,
                mode,
                ly,
                x,
                dot_clock,
                stat,
                bcp_index,
                ocp_index,
                u8::from(bcp_increment),
                u8::from(ocp_increment),
            );
        }
        self.machine.set_video(
            mode,
            ly,
            x,
            dot_clock,
            stat,
            bcp_index,
            ocp_index,
            bcp_increment,
            ocp_increment,
        );
    }

    pub fn set_video_palette(&mut self, index: usize, value: u16) {
        unsafe { oracle_set_video_palette(self.oracle, index as u32, u32::from(value)) };
        self.machine.set_video_palette(index, value);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_audio(
        &mut self,
        enable: bool,
        playing: [bool; 4],
        samples: [i8; 4],
        ch3_readable: bool,
        ch3_window: i32,
        ch3_rate: i32,
        ch3_enable: bool,
        frame: i32,
        wavedata: &[u8; 16],
    ) {
        unsafe {
            oracle_set_audio(
                self.oracle,
                u8::from(enable),
                u8::from(playing[0]),
                u8::from(playing[1]),
                u8::from(playing[2]),
                u8::from(playing[3]),
                samples[0],
                samples[1],
                samples[2],
                samples[3],
                u8::from(ch3_readable),
                ch3_window,
                ch3_rate,
                u8::from(ch3_enable),
                frame,
                wavedata.as_ptr(),
            );
        }
        self.machine.set_audio(
            enable,
            playing,
            samples,
            ch3_readable,
            ch3_window,
            ch3_rate,
            ch3_enable,
            frame,
            wavedata,
        );
    }

    pub fn set_hdma5_return(&mut self, value: u8) {
        unsafe { oracle_set_hdma5_return(self.oracle, value) };
        self.machine.set_hdma5_return(value);
    }

    pub fn serialize(&mut self) -> SerializedIo {
        let mut io = [0u8; IO_SIZE];
        let mut ie = 0u8;
        unsafe { oracle_serialize(self.oracle, io.as_mut_ptr(), &mut ie) };
        let rust = Io::serialize(&self.machine);
        assert_eq!(io, rust.io, "serialize io page");
        assert_eq!(ie, rust.ie, "serialize IE");
        rust
    }

    pub fn deserialize(&mut self, state: &SerializedIo) {
        unsafe { oracle_deserialize(self.oracle, state.io.as_ptr(), state.ie) };
        Io::deserialize(&mut self.machine, state);
    }

    #[must_use]
    pub fn oracle_state(&self) -> Box<State> {
        let mut state = Box::new(State::default());
        unsafe { oracle_get_state(self.oracle, &mut *state) };
        state
    }

    pub fn assert_state(&mut self, label: &str) {
        let oracle = self.oracle_state();
        let rust = self.machine.state();
        if *oracle == rust {
            return;
        }
        let a = format!("{oracle:?}");
        let b = format!("{rust:?}");
        let position = a
            .bytes()
            .zip(b.bytes())
            .position(|(x, y)| x != y)
            .unwrap_or_else(|| a.len().min(b.len()));
        let start = position.saturating_sub(160);
        let end = (position + 160).min(a.len()).min(b.len());
        panic!(
            "{label}: state mismatch at {position}\n  oracle: ...{}\n  rust:   ...{}",
            &a[start..end],
            &b[start..end]
        );
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_free(self.oracle) };
    }
}

/// xorshift64* PRNG.
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn next_u8(&mut self) -> u8 {
        self.next_u64() as u8
    }

    pub fn range(&mut self, limit: u32) -> u32 {
        (self.next_u64() >> 32) as u32 % limit
    }
}
