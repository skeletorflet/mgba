//! Shared differential-test host: the safe twin of `tests/support/oracle.c`.
//!
//! [`FakeHost`] is the machine `video.c` dereferences through `struct GB*`: the I/O page, model,
//! VRAM/OAM storage, CPU cycle offset/execution state, IRQ/frame counters, the SGB controller
//! registers and the CGB HDMA latch. [`LogRenderer`] mirrors the oracle's logging renderer.
//! [`VideoFixture`] seeds the same state into the C oracle and the Rust port, drives both with
//! identical calls and compares the full video state, callback log and SGB RAM after every step.

#![allow(dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use gb_video::{
    GB_REG_BCPD, GB_REG_BCPS, GB_REG_BGP, GB_REG_LCDC, GB_REG_LYC, GB_REG_OBP0, GB_REG_OBP1,
    GB_REG_OCPD, GB_REG_OCPS, GB_REG_SCX, GB_REG_SCY, GB_REG_STAT, GB_REG_VBK, GB_REG_WX,
    GB_REG_WY, GbModel, SerializedVideo, Video, VideoHost, VideoRenderer,
};

pub const LOG_CAPACITY: usize = 1024;
pub const IO_SIZE: usize = 0x100;
pub const OAM_SIZE: usize = 0xA0;
pub const VRAM_SIZE: usize = 0x4000;
pub const SGB_CHAR_RAM: usize = 0x2000;
pub const SGB_MAP_RAM: usize = 0x1000;
pub const SGB_PAL_RAM: usize = 0x1000;
pub const SGB_ATF_RAM: usize = 0x1000;
pub const SGB_ATTRIBUTES: usize = 90 * 45;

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

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VideoState {
    pub x: i32,
    pub ly: i32,
    pub mode: i32,
    pub stat: i32,
    pub obj_max: i32,
    pub dot_clock: i32,
    pub bcp_index: i32,
    pub ocp_index: i32,
    pub bcp_increment: u8,
    pub ocp_increment: u8,
    pub sgb_command_header: u8,
    pub sgb_buffer_index: i32,
    pub sgb_packet_buffer: [u8; 128],
    pub dmg_palette: [u16; 12],
    pub palette: [u16; 64],
    pub sgb_borders: u8,
    pub frame_counter: u32,
    pub frameskip: i32,
    pub frameskip_counter: i32,
    pub vram_current_bank: i32,
    pub io: [u8; IO_SIZE],
    pub oam: [u8; OAM_SIZE],
    pub vram: [u8; VRAM_SIZE],
    pub master_cycles: i32,
    pub relative_cycles: i32,
    pub mode_in: i32,
    pub frame_in: i32,
    pub mode_scheduled: u8,
    pub frame_scheduled: u8,
    pub execution_state: i32,
    pub double_speed: u8,
    pub is_hdma: u8,
    pub irq_updates: u32,
    pub frame_started: u32,
    pub frame_ended: u32,
    pub interrupts: u32,
    pub post_frames: u32,
    pub hdma_restarted: u8,
    pub hdma_remaining: i32,
    pub cpu_blocked: u8,
    pub sgb_current_controller: u8,
    pub sgb_controllers: u8,
    pub sgb_render_mode: i32,
    pub log_count: u32,
    pub log_kind: [i32; LOG_CAPACITY],
    pub log_a: [i32; LOG_CAPACITY],
    pub log_b: [i32; LOG_CAPACITY],
    pub log_c: [i32; LOG_CAPACITY],
    pub log_packet: [u8; LOG_CAPACITY * 16],
    pub has_char_ram: u8,
    pub has_map_ram: u8,
    pub has_pal_ram: u8,
    pub has_attribute_files: u8,
    pub has_attributes: u8,
    pub char_ram: [u8; SGB_CHAR_RAM],
    pub map_ram: [u8; SGB_MAP_RAM],
    pub pal_ram: [u8; SGB_PAL_RAM],
    pub attribute_files: [u8; SGB_ATF_RAM],
    pub attributes: [u8; SGB_ATTRIBUTES],
}

impl Default for VideoState {
    fn default() -> Self {
        Self {
            x: 0,
            ly: 0,
            mode: 0,
            stat: 0,
            obj_max: 0,
            dot_clock: 0,
            bcp_index: 0,
            ocp_index: 0,
            bcp_increment: 0,
            ocp_increment: 0,
            sgb_command_header: 0,
            sgb_buffer_index: 0,
            sgb_packet_buffer: [0; 128],
            dmg_palette: [0; 12],
            palette: [0; 64],
            sgb_borders: 0,
            frame_counter: 0,
            frameskip: 0,
            frameskip_counter: 0,
            vram_current_bank: 0,
            io: [0; IO_SIZE],
            oam: [0; OAM_SIZE],
            vram: [0; VRAM_SIZE],
            master_cycles: 0,
            relative_cycles: 0,
            mode_in: 0,
            frame_in: 0,
            mode_scheduled: 0,
            frame_scheduled: 0,
            execution_state: 3,
            double_speed: 0,
            is_hdma: 0,
            irq_updates: 0,
            frame_started: 0,
            frame_ended: 0,
            interrupts: 0,
            post_frames: 0,
            hdma_restarted: 0,
            hdma_remaining: 0,
            cpu_blocked: 0,
            sgb_current_controller: 0,
            sgb_controllers: 0,
            sgb_render_mode: 0,
            log_count: 0,
            log_kind: [0; LOG_CAPACITY],
            log_a: [0; LOG_CAPACITY],
            log_b: [0; LOG_CAPACITY],
            log_c: [0; LOG_CAPACITY],
            log_packet: [0; LOG_CAPACITY * 16],
            has_char_ram: 0,
            has_map_ram: 0,
            has_pal_ram: 0,
            has_attribute_files: 0,
            has_attributes: 0,
            char_ram: [0; SGB_CHAR_RAM],
            map_ram: [0; SGB_MAP_RAM],
            pal_ram: [0; SGB_PAL_RAM],
            attribute_files: [0; SGB_ATF_RAM],
            attributes: [0; SGB_ATTRIBUTES],
        }
    }
}

impl VideoState {
    /// The renderer callback log in `RenderCall` form.
    #[must_use]
    pub fn logs(&self) -> Vec<RenderCall> {
        (0..self.log_count as usize)
            .map(|i| {
                let packet: [u8; 16] = self.log_packet[i * 16..i * 16 + 16]
                    .try_into()
                    .expect("packet slice");
                match self.log_kind[i] {
                    render_kind::INIT => RenderCall::Init,
                    render_kind::DEINIT => RenderCall::Deinit,
                    render_kind::WRITE_REGISTER => RenderCall::WriteRegister {
                        address: self.log_a[i] as u8,
                        value: self.log_b[i] as u8,
                        ret: self.log_c[i] as u8,
                    },
                    render_kind::WRITE_PALETTE => RenderCall::WritePalette {
                        index: self.log_a[i],
                        value: self.log_b[i] as u16,
                    },
                    render_kind::WRITE_SGB_PACKET => RenderCall::WriteSgbPacket(packet),
                    render_kind::DRAW_RANGE => RenderCall::DrawRange {
                        start: self.log_a[i],
                        end: self.log_b[i],
                        y: self.log_c[i],
                    },
                    render_kind::FINISH_SCANLINE => RenderCall::FinishScanline(self.log_a[i]),
                    render_kind::FINISH_FRAME => RenderCall::FinishFrame,
                    render_kind::ENABLE_SGB_BORDER => {
                        RenderCall::EnableSgbBorder(self.log_a[i] != 0)
                    }
                    _ => panic!("unknown render call kind {}", self.log_kind[i]),
                }
            })
            .collect()
    }
}

fn cmp_bytes(label: &str, field: &str, oracle: &[u8], rust: &[u8]) {
    assert_eq!(oracle.len(), rust.len(), "{label}: {field} length");
    if let Some(index) = oracle.iter().zip(rust).position(|(a, b)| a != b) {
        panic!(
            "{label}: {field}[{index}] oracle={} rust={}",
            oracle[index], rust[index]
        );
    }
}

fn cmp_u16s(label: &str, field: &str, oracle: &[u16], rust: &[u16]) {
    assert_eq!(oracle.len(), rust.len(), "{label}: {field} length");
    if let Some(index) = oracle.iter().zip(rust).position(|(a, b)| a != b) {
        panic!(
            "{label}: {field}[{index}] oracle={:#06X} rust={:#06X}",
            oracle[index], rust[index]
        );
    }
}

macro_rules! cmp_field {
    ($oracle:expr, $rust:expr, $label:expr, $($name:ident),* $(,)?) => {
        $(
            assert_eq!(
                $oracle.$name, $rust.$name,
                "{}: {} oracle={:?} rust={:?}",
                $label, stringify!($name), $oracle.$name, $rust.$name
            );
        )*
    };
}

/// Compares every observable piece of video state.
pub fn assert_matches(oracle: &VideoState, rust: &VideoState, label: &str) {
    cmp_field!(
        oracle,
        rust,
        label,
        x,
        ly,
        mode,
        stat,
        obj_max,
        dot_clock,
        bcp_index,
        ocp_index,
        bcp_increment,
        ocp_increment,
        sgb_command_header,
        sgb_buffer_index,
        sgb_borders,
        frame_counter,
        frameskip,
        frameskip_counter,
        vram_current_bank,
        master_cycles,
        relative_cycles,
        mode_in,
        frame_in,
        mode_scheduled,
        frame_scheduled,
        execution_state,
        double_speed,
        is_hdma,
        irq_updates,
        frame_started,
        frame_ended,
        interrupts,
        post_frames,
        hdma_restarted,
        hdma_remaining,
        cpu_blocked,
        sgb_current_controller,
        sgb_controllers,
        sgb_render_mode,
    );
    cmp_bytes(label, "io", &oracle.io, &rust.io);
    cmp_bytes(label, "oam", &oracle.oam, &rust.oam);
    cmp_bytes(label, "vram", &oracle.vram, &rust.vram);
    cmp_bytes(
        label,
        "sgb_packet_buffer",
        &oracle.sgb_packet_buffer,
        &rust.sgb_packet_buffer,
    );
    cmp_u16s(label, "dmg_palette", &oracle.dmg_palette, &rust.dmg_palette);
    cmp_u16s(label, "palette", &oracle.palette, &rust.palette);

    assert_eq!(
        oracle.logs(),
        rust.logs(),
        "{label}: renderer callback log mismatch"
    );

    cmp_field!(
        oracle,
        rust,
        label,
        has_char_ram,
        has_map_ram,
        has_pal_ram,
        has_attribute_files,
        has_attributes,
    );
    if oracle.has_char_ram != 0 {
        cmp_bytes(label, "char_ram", &oracle.char_ram, &rust.char_ram);
    }
    if oracle.has_map_ram != 0 {
        cmp_bytes(label, "map_ram", &oracle.map_ram, &rust.map_ram);
    }
    if oracle.has_pal_ram != 0 {
        cmp_bytes(label, "pal_ram", &oracle.pal_ram, &rust.pal_ram);
    }
    if oracle.has_attribute_files != 0 {
        cmp_bytes(
            label,
            "attribute_files",
            &oracle.attribute_files,
            &rust.attribute_files,
        );
    }
    if oracle.has_attributes != 0 {
        cmp_bytes(label, "attributes", &oracle.attributes, &rust.attributes);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SerializedVideoC {
    pub x: i16,
    pub ly: i16,
    pub frame_counter: u32,
    pub dot_clock: i32,
    pub vram_current_bank: u8,
    pub bcp_increment: u8,
    pub ocp_increment: u8,
    pub mode: u8,
    pub not_mode_event_scheduled: u8,
    pub not_frame_event_scheduled: u8,
    pub bcp_index: u16,
    pub ocp_index: u16,
    pub palette: [u16; 64],
    pub next_mode: u32,
    pub next_frame: u32,
    pub flags: u8,
    pub mode_when: u32,
    pub frame_when: u32,
}

impl Default for SerializedVideoC {
    fn default() -> Self {
        Self {
            x: 0,
            ly: 0,
            frame_counter: 0,
            dot_clock: 0,
            vram_current_bank: 0,
            bcp_increment: 0,
            ocp_increment: 0,
            mode: 0,
            not_mode_event_scheduled: 0,
            not_frame_event_scheduled: 0,
            bcp_index: 0,
            ocp_index: 0,
            palette: [0; 64],
            next_mode: 0,
            next_frame: 0,
            flags: 0,
            mode_when: 0,
            frame_when: 0,
        }
    }
}

unsafe extern "C" {
    fn oracle_video_new(model: i32, sgb_borders: i32) -> *mut c_void;
    fn oracle_video_free(handle: *mut c_void);
    fn oracle_video_set_model(handle: *mut c_void, model: i32);
    fn oracle_video_set_state(handle: *mut c_void, state: *const VideoState);
    fn oracle_video_get_state(handle: *mut c_void, state: *mut VideoState);
    fn oracle_video_clear_log(handle: *mut c_void);
    fn oracle_video_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_video_next_event(handle: *mut c_void) -> i32;
    fn oracle_video_current_time(handle: *mut c_void) -> i32;
    fn oracle_video_hdma_scheduled(handle: *mut c_void) -> i32;
    fn oracle_video_reset(handle: *mut c_void);
    fn oracle_video_skip_bios(handle: *mut c_void);
    fn oracle_video_process_dots(handle: *mut c_void, cycles_late: u32);
    fn oracle_video_write_lcdc(handle: *mut c_void, value: u8);
    fn oracle_video_write_stat(handle: *mut c_void, value: u8);
    fn oracle_video_write_lyc(handle: *mut c_void, value: u8);
    fn oracle_video_write_palette(handle: *mut c_void, address: u16, value: u8);
    fn oracle_video_switch_bank(handle: *mut c_void, value: u8);
    fn oracle_video_set_palette(handle: *mut c_void, index: u32, color: u32);
    fn oracle_video_disable_cgb(handle: *mut c_void);
    fn oracle_video_write_sgb_packet(handle: *mut c_void, data: *const u8);
    fn oracle_video_fill_sgb_ram(handle: *mut c_void, pal_ram: *const u8, size: usize);
    fn oracle_video_write_io(handle: *mut c_void, address: u16, value: u8);
    fn oracle_video_serialize(handle: *mut c_void, out: *mut SerializedVideoC);
    fn oracle_video_deserialize(handle: *mut c_void, input: *const SerializedVideoC);
}

/// The machine the video unit runs on, mirroring the C oracle's `struct GB` subset.
#[derive(Clone)]
pub struct FakeHost {
    pub model: GbModel,
    pub io: [u8; IO_SIZE],
    pub vram: Vec<u8>,
    pub oam: Vec<u8>,
    pub relative_cycles: i32,
    pub execution_state: i32,
    pub double_speed: u32,
    pub irq_updates: u32,
    pub frame_started: u32,
    pub frame_ended: u32,
    pub interrupts: u32,
    pub post_frames: u32,
    pub is_hdma: bool,
    pub hdma_restarted: u8,
    pub hdma_remaining: i32,
    pub cpu_blocked: bool,
    pub sgb_current_controller: u8,
    pub sgb_controllers: u8,
}

impl FakeHost {
    #[must_use]
    pub fn new(model: GbModel) -> Self {
        Self {
            model,
            io: [0; IO_SIZE],
            vram: vec![0; VRAM_SIZE],
            oam: vec![0; OAM_SIZE],
            relative_cycles: 0,
            execution_state: 3,
            double_speed: 0,
            irq_updates: 0,
            frame_started: 0,
            frame_ended: 0,
            interrupts: 0,
            post_frames: 0,
            is_hdma: false,
            hdma_restarted: 0,
            hdma_remaining: 0,
            cpu_blocked: false,
            sgb_current_controller: 0,
            sgb_controllers: 0,
        }
    }
}

impl VideoHost for FakeHost {
    fn model(&self) -> GbModel {
        self.model
    }

    fn read_io(&self, register: u8) -> u8 {
        self.io[register as usize]
    }

    fn write_io(&mut self, register: u8, value: u8) {
        self.io[register as usize] = value;
    }

    fn vram(&self) -> &[u8] {
        &self.vram
    }

    fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram
    }

    fn oam(&self) -> &[u8] {
        &self.oam
    }

    fn oam_mut(&mut self) -> &mut [u8] {
        &mut self.oam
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
        self.irq_updates += 1;
    }

    fn frame_started(&mut self) {
        self.frame_started += 1;
    }

    fn frame_ended(&mut self) {
        self.frame_ended += 1;
    }

    fn interrupt(&mut self) {
        self.interrupts += 1;
    }

    fn post_frame(&mut self) {
        self.post_frames += 1;
    }

    fn is_hdma(&self) -> bool {
        self.is_hdma
    }

    fn hdma_mode3(&mut self) {
        self.hdma_remaining = 0x10;
        self.cpu_blocked = true;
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

pub struct VideoFixture {
    oracle: *mut c_void,
    pub video: Video<LogRenderer>,
    pub host: FakeHost,
    log: Rc<RefCell<Vec<RenderCall>>>,
}

impl VideoFixture {
    #[must_use]
    pub fn new(model: GbModel, sgb_borders: bool) -> Self {
        let oracle = unsafe { oracle_video_new(model.0 as i32, i32::from(sgb_borders)) };
        assert!(!oracle.is_null(), "oracle allocation failed");
        let log = Rc::new(RefCell::new(Vec::new()));
        let host = FakeHost::new(model);
        let mut video = Video::new(LogRenderer { log: log.clone() });
        video.sgb_borders = sgb_borders;
        Self {
            oracle,
            video,
            host,
            log,
        }
    }

    /// Installs a known `modeEvent` callback (`_endMode2`) on both sides, so a randomized state
    /// can seed a scheduled mode event without the C file calling a `NULL` callback.
    pub fn install_mode_callback(&mut self) {
        self.write_io(GB_REG_LCDC, 0x00);
        self.write_io(GB_REG_LCDC, 0x91);
        self.write_io(GB_REG_LCDC, 0x00);
        self.clear_logs();
    }

    /// Seeds both sides and reproduces the event deadlines relative to the current time.
    pub fn set(&mut self, state: &VideoState) {
        unsafe { oracle_video_set_state(self.oracle, state) };

        self.host.io = state.io;
        self.host.vram.copy_from_slice(&state.vram);
        self.host.oam.copy_from_slice(&state.oam);
        self.host.relative_cycles = state.relative_cycles;
        self.host.execution_state = state.execution_state;
        self.host.double_speed = u32::from(state.double_speed);
        self.host.irq_updates = state.irq_updates;
        self.host.frame_started = state.frame_started;
        self.host.frame_ended = state.frame_ended;
        self.host.interrupts = state.interrupts;
        self.host.post_frames = state.post_frames;
        self.host.is_hdma = state.is_hdma != 0;
        self.host.hdma_restarted = state.hdma_restarted;
        self.host.hdma_remaining = state.hdma_remaining;
        self.host.cpu_blocked = state.cpu_blocked != 0;
        self.host.sgb_current_controller = state.sgb_current_controller;
        self.host.sgb_controllers = state.sgb_controllers;

        self.video.x = state.x;
        self.video.ly = state.ly;
        self.video.mode = state.mode;
        self.video.stat = state.stat as u8;
        self.video.obj_max = state.obj_max;
        self.video.dot_clock = state.dot_clock;
        self.video.bcp_index = state.bcp_index;
        self.video.ocp_index = state.ocp_index;
        self.video.bcp_increment = state.bcp_increment != 0;
        self.video.ocp_increment = state.ocp_increment != 0;
        self.video.sgb_command_header = state.sgb_command_header;
        self.video.sgb_buffer_index = state.sgb_buffer_index;
        self.video.sgb_packet_buffer = state.sgb_packet_buffer;
        self.video.dmg_palette = state.dmg_palette;
        self.video.palette = state.palette;
        self.video.sgb_borders = state.sgb_borders != 0;
        self.video.frame_counter = state.frame_counter;
        self.video.frameskip = state.frameskip;
        self.video.frameskip_counter = state.frameskip_counter;
        self.video.vram_current_bank = state.vram_current_bank;
        self.video.sgb.render_mode = state.sgb_render_mode;
        self.video.set_master_cycles(state.master_cycles);

        self.video.deschedule_mode();
        self.video.deschedule_frame();
        self.video.schedule_mode(&self.host, state.mode_in);
        if state.mode_scheduled == 0 {
            self.video.deschedule_mode();
        }
        self.video.schedule_frame(&self.host, state.frame_in);
        if state.frame_scheduled == 0 {
            self.video.deschedule_frame();
        }

        self.log.borrow_mut().clear();
    }

    #[must_use]
    pub fn oracle_state(&self) -> Box<VideoState> {
        let mut state = Box::new(VideoState::default());
        unsafe { oracle_video_get_state(self.oracle, &mut *state) };
        state
    }

    #[must_use]
    pub fn rust_state(&self) -> Box<VideoState> {
        let mut state = Box::new(VideoState::default());
        let now = self.video.current_time(&self.host);
        state.x = self.video.x;
        state.ly = self.video.ly;
        state.mode = self.video.mode;
        state.stat = i32::from(self.video.stat);
        state.obj_max = self.video.obj_max;
        state.dot_clock = self.video.dot_clock;
        state.bcp_index = self.video.bcp_index;
        state.ocp_index = self.video.ocp_index;
        state.bcp_increment = u8::from(self.video.bcp_increment);
        state.ocp_increment = u8::from(self.video.ocp_increment);
        state.sgb_command_header = self.video.sgb_command_header;
        state.sgb_buffer_index = self.video.sgb_buffer_index;
        state.sgb_packet_buffer = self.video.sgb_packet_buffer;
        state.dmg_palette = self.video.dmg_palette;
        state.palette = self.video.palette;
        state.sgb_borders = u8::from(self.video.sgb_borders);
        state.frame_counter = self.video.frame_counter;
        state.frameskip = self.video.frameskip;
        state.frameskip_counter = self.video.frameskip_counter;
        state.vram_current_bank = self.video.vram_current_bank;
        state.io = self.host.io;
        state.oam.copy_from_slice(&self.host.oam);
        state.vram.copy_from_slice(&self.host.vram);
        state.master_cycles = self.video.master_cycles();
        state.relative_cycles = self.host.relative_cycles;
        state.mode_in = self.video.mode_when().wrapping_sub(now);
        state.frame_in = self.video.frame_when().wrapping_sub(now);
        state.mode_scheduled = u8::from(self.video.mode_scheduled());
        state.frame_scheduled = u8::from(self.video.frame_scheduled());
        state.execution_state = self.host.execution_state;
        state.double_speed = self.host.double_speed as u8;
        state.is_hdma = u8::from(self.host.is_hdma);
        state.irq_updates = self.host.irq_updates;
        state.frame_started = self.host.frame_started;
        state.frame_ended = self.host.frame_ended;
        state.interrupts = self.host.interrupts;
        state.post_frames = self.host.post_frames;
        state.hdma_restarted = self.host.hdma_restarted;
        state.hdma_remaining = self.host.hdma_remaining;
        state.cpu_blocked = u8::from(self.host.cpu_blocked);
        state.sgb_current_controller = self.host.sgb_current_controller;
        state.sgb_controllers = self.host.sgb_controllers;
        state.sgb_render_mode = self.video.sgb.render_mode;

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

        state.has_char_ram = u8::from(self.video.sgb.char_ram.is_some());
        state.has_map_ram = u8::from(self.video.sgb.map_ram.is_some());
        state.has_pal_ram = u8::from(self.video.sgb.pal_ram.is_some());
        state.has_attribute_files = u8::from(self.video.sgb.attribute_files.is_some());
        state.has_attributes = u8::from(self.video.sgb.attributes.is_some());
        if let Some(ram) = &self.video.sgb.char_ram {
            state.char_ram.copy_from_slice(ram);
        }
        if let Some(ram) = &self.video.sgb.map_ram {
            state.map_ram.copy_from_slice(ram);
        }
        if let Some(ram) = &self.video.sgb.pal_ram {
            state.pal_ram.copy_from_slice(ram);
        }
        if let Some(ram) = &self.video.sgb.attribute_files {
            state.attribute_files.copy_from_slice(ram);
        }
        if let Some(attributes) = &self.video.sgb.attributes {
            state.attributes.copy_from_slice(attributes);
        }
        state
    }

    pub fn assert_state(&self, label: &str) {
        let oracle = self.oracle_state();
        let rust = self.rust_state();
        assert_matches(&oracle, &rust, label);
    }

    pub fn clear_logs(&mut self) {
        unsafe { oracle_video_clear_log(self.oracle) };
        self.log.borrow_mut().clear();
    }

    #[must_use]
    pub fn logs(&self) -> Vec<RenderCall> {
        self.log.borrow().clone()
    }

    pub fn tick(&mut self, cycles: i32) {
        unsafe { oracle_video_tick(self.oracle, cycles) };
        self.video.tick(&mut self.host, cycles);
        let oracle_next = unsafe { oracle_video_next_event(self.oracle) };
        let rust_next = self.video.next_event_time(&self.host);
        // `_endMode3` can schedule the memory HDMA event, which lives outside the video unit;
        // its deadline is not modelled by `Video`. The state comparison still checks that the
        // HDMA latch (`hdmaRemaining`/`cpuBlocked`) was set.
        let hdma_pending = unsafe { oracle_video_hdma_scheduled(self.oracle) } != 0;
        if !hdma_pending && oracle_next != rust_next {
            let cs = self.oracle_state();
            let rs = self.rust_state();
            panic!(
                "next event mismatch after tick({cycles}): oracle={oracle_next} rust={rust_next}; \
                 oracle mode_in={} frame_in={} mode_sched={} frame_sched={}; \
                 rust mode_in={} frame_in={} mode_sched={} frame_sched={}",
                cs.mode_in,
                cs.frame_in,
                cs.mode_scheduled,
                cs.frame_scheduled,
                rs.mode_in,
                rs.frame_in,
                rs.mode_scheduled,
                rs.frame_scheduled,
            );
        }
        assert_eq!(
            unsafe { oracle_video_current_time(self.oracle) },
            self.video.current_time(&self.host),
            "current time mismatch after tick"
        );
    }

    pub fn current_time(&self) -> i32 {
        unsafe { oracle_video_current_time(self.oracle) }
    }

    pub fn next_event(&self) -> i32 {
        unsafe { oracle_video_next_event(self.oracle) }
    }

    pub fn reset(&mut self) {
        unsafe { oracle_video_reset(self.oracle) };
        self.video.reset(&mut self.host);
    }

    pub fn skip_bios(&mut self) {
        unsafe { oracle_video_skip_bios(self.oracle) };
        self.video.skip_bios(&mut self.host);
    }

    pub fn process_dots(&mut self, cycles_late: u32) {
        unsafe { oracle_video_process_dots(self.oracle, cycles_late) };
        self.video.process_dots(&mut self.host, cycles_late);
    }

    pub fn write_io(&mut self, address: u8, value: u8) {
        unsafe { oracle_video_write_io(self.oracle, u16::from(address), value) };
        self.video.write_io(&mut self.host, address, value);
    }

    pub fn write_lcdc(&mut self, value: u8) {
        unsafe { oracle_video_write_lcdc(self.oracle, value) };
        self.video.write_lcdc(&mut self.host, value);
    }

    pub fn write_stat(&mut self, value: u8) {
        unsafe { oracle_video_write_stat(self.oracle, value) };
        self.video.write_stat(&mut self.host, value);
    }

    pub fn write_lyc(&mut self, value: u8) {
        unsafe { oracle_video_write_lyc(self.oracle, value) };
        self.video.write_lyc(&mut self.host, value);
    }

    pub fn write_palette(&mut self, address: u8, value: u8) {
        unsafe { oracle_video_write_palette(self.oracle, u16::from(address), value) };
        self.video.write_palette(&mut self.host, address, value);
    }

    pub fn switch_bank(&mut self, value: u8) {
        unsafe { oracle_video_switch_bank(self.oracle, value) };
        self.video.switch_bank(&mut self.host, value);
    }

    pub fn set_palette(&mut self, index: usize, color: u32) {
        unsafe { oracle_video_set_palette(self.oracle, index as u32, color) };
        self.video.set_palette(index, color);
    }

    pub fn disable_cgb(&mut self) {
        unsafe { oracle_video_disable_cgb(self.oracle) };
        self.video.disable_cgb(&self.host);
    }

    pub fn set_model(&mut self, model: GbModel) {
        unsafe { oracle_video_set_model(self.oracle, model.0 as i32) };
        self.host.model = model;
    }

    pub fn write_sgb_packet(&mut self, data: &[u8; 16]) {
        unsafe { oracle_video_write_sgb_packet(self.oracle, data.as_ptr()) };
        self.video.write_sgb_packet(&mut self.host, data);
    }

    pub fn fill_sgb_pal_ram(&mut self, data: &[u8]) {
        unsafe { oracle_video_fill_sgb_ram(self.oracle, data.as_ptr(), data.len()) };
        if let Some(ram) = self.video.sgb.pal_ram.as_mut() {
            let len = data.len().min(ram.len());
            ram[..len].copy_from_slice(&data[..len]);
        }
    }

    #[must_use]
    pub fn rust_serialize(&self) -> SerializedVideo {
        self.video.serialize(&self.host)
    }

    #[must_use]
    pub fn oracle_serialize(&self) -> SerializedVideoC {
        let mut out = SerializedVideoC::default();
        unsafe { oracle_video_serialize(self.oracle, &mut out) };
        out
    }

    pub fn assert_serialized(&self) {
        let oracle = self.oracle_serialize();
        let rust = self.rust_serialize();
        assert_eq!(oracle.x, rust.x, "serialized x");
        assert_eq!(oracle.ly, rust.ly, "serialized ly");
        assert_eq!(
            oracle.frame_counter, rust.frame_counter,
            "serialized frameCounter"
        );
        assert_eq!(oracle.dot_clock, rust.dot_clock, "serialized dotCounter");
        assert_eq!(
            oracle.vram_current_bank, rust.vram_current_bank,
            "serialized vramCurrentBank"
        );
        assert_eq!(
            oracle.bcp_increment != 0,
            rust.bcp_increment,
            "serialized bcpIncrement"
        );
        assert_eq!(
            oracle.ocp_increment != 0,
            rust.ocp_increment,
            "serialized ocpIncrement"
        );
        assert_eq!(oracle.mode, rust.mode, "serialized mode");
        assert_eq!(
            oracle.not_mode_event_scheduled != 0,
            rust.not_mode_event_scheduled,
            "serialized notModeEventScheduled"
        );
        assert_eq!(
            oracle.not_frame_event_scheduled != 0,
            rust.not_frame_event_scheduled,
            "serialized notFrameEventScheduled"
        );
        assert_eq!(oracle.bcp_index, rust.bcp_index, "serialized bcpIndex");
        assert_eq!(oracle.ocp_index, rust.ocp_index, "serialized ocpIndex");
        cmp_u16s("serialize", "palette", &oracle.palette, &rust.palette);
        assert_eq!(oracle.next_mode, rust.next_mode, "serialized nextMode");
        assert_eq!(oracle.next_frame, rust.next_frame, "serialized nextFrame");
        assert_eq!(oracle.flags, rust.flags(), "serialized flags");
        assert_eq!(
            oracle.mode_when,
            self.video.mode_when() as u32,
            "serialized modeEvent deadline"
        );
        assert_eq!(
            oracle.frame_when,
            self.video.frame_when() as u32,
            "serialized frameEvent deadline"
        );
    }

    pub fn deserialize(&mut self, state: &SerializedVideo) {
        let input = SerializedVideoC {
            x: state.x,
            ly: state.ly,
            frame_counter: state.frame_counter,
            dot_clock: state.dot_clock,
            vram_current_bank: state.vram_current_bank,
            bcp_increment: u8::from(state.bcp_increment),
            ocp_increment: u8::from(state.ocp_increment),
            mode: state.mode,
            not_mode_event_scheduled: u8::from(state.not_mode_event_scheduled),
            not_frame_event_scheduled: u8::from(state.not_frame_event_scheduled),
            bcp_index: state.bcp_index,
            ocp_index: state.ocp_index,
            palette: state.palette,
            next_mode: state.next_mode,
            next_frame: state.next_frame,
            flags: 0,
            mode_when: 0,
            frame_when: 0,
        };
        unsafe { oracle_video_deserialize(self.oracle, &input) };
        let vram = self.host.vram.clone();
        let oam = self.host.oam.clone();
        self.video.deserialize(&mut self.host, state, &vram, &oam);
    }
}

impl Drop for VideoFixture {
    fn drop(&mut self) {
        unsafe { oracle_video_free(self.oracle) };
    }
}

/// xorshift64* source for the randomized differential cases.
pub struct Rng(u64);

impl Rng {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn range(&mut self, limit: u32) -> u32 {
        (self.next() >> 32) as u32 % limit
    }

    pub fn next_u8(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.range(i as u32 + 1) as usize;
            items.swap(i, j);
        }
    }
}

/// The video I/O registers exercised by the differential traces.
pub const VIDEO_REGISTERS: [u8; 13] = [
    GB_REG_LCDC,
    GB_REG_STAT,
    GB_REG_LYC,
    GB_REG_SCY,
    GB_REG_SCX,
    GB_REG_WY,
    GB_REG_WX,
    GB_REG_BGP,
    GB_REG_OBP0,
    GB_REG_OBP1,
    GB_REG_VBK,
    GB_REG_BCPS,
    GB_REG_BCPD,
];

/// The CGB palette registers, used in the CGB traces.
pub const CGB_REGISTERS: [u8; 4] = [GB_REG_BCPS, GB_REG_BCPD, GB_REG_OCPS, GB_REG_OCPD];

/// A fully random but representable video state.
///
/// `mode_event` is not part of the serialized state; the fixture keeps whichever callback the
/// preceding operations installed, so call [`VideoFixture::install_mode_callback`] first when
/// seeding `mode_scheduled`.
#[must_use]
pub fn random_state(rng: &mut Rng, _model: GbModel) -> VideoState {
    let execution_state = match rng.range(6) {
        0 => 3,
        1 => 0,
        2 => 7,
        3 => 15,
        4 => 19,
        _ => 23,
    };
    let mut state = VideoState {
        x: rng.range(40) as i32 - 8,
        ly: rng.range(160) as i32,
        mode: rng.range(4) as i32,
        stat: i32::from(rng.next_u8() & 0x7F),
        obj_max: rng.range(11) as i32,
        dot_clock: rng.next() as i32,
        bcp_index: rng.range(64) as i32,
        ocp_index: rng.range(64) as i32,
        bcp_increment: rng.range(2) as u8,
        ocp_increment: rng.range(2) as u8,
        sgb_borders: rng.range(2) as u8,
        frame_counter: rng.next() as u32,
        frameskip: rng.range(4) as i32,
        frameskip_counter: rng.range(4) as i32,
        vram_current_bank: rng.range(2) as i32,
        master_cycles: rng.next() as i32,
        relative_cycles: rng.range(9) as i32,
        mode_in: 1 + rng.range(64) as i32,
        frame_in: 1 + rng.range(2000) as i32,
        mode_scheduled: rng.range(2) as u8,
        frame_scheduled: rng.range(2) as u8,
        execution_state,
        double_speed: rng.range(2) as u8,
        is_hdma: rng.range(2) as u8,
        sgb_current_controller: rng.next_u8(),
        sgb_controllers: rng.next_u8() & 3,
        sgb_render_mode: rng.range(4) as i32,
        ..Default::default()
    };
    for byte in &mut state.io {
        *byte = rng.next_u8();
    }
    for byte in &mut state.oam {
        *byte = rng.next_u8();
    }
    for byte in &mut state.vram {
        *byte = rng.next_u8();
    }
    for entry in &mut state.dmg_palette {
        *entry = rng.next() as u16;
    }
    for entry in &mut state.palette {
        *entry = rng.next() as u16;
    }
    state
}
