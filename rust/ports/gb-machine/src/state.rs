//! Savestate orchestration for [`GbSystem`].
//!
//! `src/gb/serialize.c` serializes the whole `struct GB` and every mapper union variant. This
//! module ports the state orchestration without the file format: [`GbState`] snapshots the CPU,
//! the bus, the I/O page, the mapper, the timer, the video timing, the PSG, the serial unit and
//! the coordinator events. Restoring it reproduces the state the units observe, including the
//! scheduler deadlines, so a save/load round trip is bit-identical.

use gb_audio::Audio;
use gb_mbc::{Mbc, MbcState, MbcType as MbcMapper};
use gb_memory::{ActiveView, Event as MemoryEvent, Memory};
use gb_peripherals::timer::Timer;
use gb_video::SgbMemory;
use sm83::CpuState;

use crate::system::GbSystem;

/// The mapper fields serialized by a state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MbcSnapshot {
    /// `mbcType`.
    pub mbc_type: MbcMapper,
    /// The per-mapper register file.
    pub state: MbcState,
    /// `currentBank`.
    pub current_bank: i32,
    /// `currentBank0`.
    pub current_bank0: i32,
    /// `currentBank1`.
    pub current_bank1: i32,
    /// `romBank` offset.
    pub rom_bank_offset: Option<usize>,
    /// `romBank` points into SRAM (MBC6 flash).
    pub rom_bank_in_sram: bool,
    /// `romBase` offset.
    pub rom_bank0_offset: Option<usize>,
    /// `romBank1` offset.
    pub rom_bank1_offset: Option<usize>,
    /// `romBank1` points into SRAM.
    pub rom_bank1_in_sram: bool,
    /// `sramBank` offset.
    pub sram_bank_offset: Option<usize>,
    /// `sramBank1` offset.
    pub sram_bank1_offset: Option<usize>,
    /// `sramCurrentBank`.
    pub sram_current_bank: i32,
    /// `currentSramBank1`.
    pub current_sram_bank1: i32,
    /// `sramAccess`.
    pub sram_access: bool,
    /// `directSramAccess`.
    pub direct_sram_access: bool,
    /// `rtcAccess`.
    pub rtc_access: bool,
    /// `activeRtcReg`.
    pub active_rtc_reg: i32,
    /// `rtcLatched`.
    pub rtc_latched: bool,
    /// `rtcRegs`.
    pub rtc_regs: [u8; 5],
    /// `rtcLastLatch`.
    pub rtc_last_latch: i64,
    /// `lastRumble`.
    pub last_rumble: i32,
    /// `cartBus`.
    pub cart_bus: u8,
    /// `cartBusPc`.
    pub cart_bus_pc: u16,
    /// `cartBusDecay`.
    pub cart_bus_decay: i32,
    /// `mbcReadBank0`.
    pub mbc_read_bank0: bool,
    /// `mbcReadBank1`.
    pub mbc_read_bank1: bool,
    /// `mbcReadHigh`.
    pub mbc_read_high: bool,
    /// `mbcWriteHigh`.
    pub mbc_write_high: bool,
}

impl MbcSnapshot {
    fn capture(mbc: &Mbc) -> Self {
        Self {
            mbc_type: mbc.mbc_type,
            state: mbc.state,
            current_bank: mbc.current_bank,
            current_bank0: mbc.current_bank0,
            current_bank1: mbc.current_bank1,
            rom_bank_offset: mbc.rom_bank_offset,
            rom_bank_in_sram: mbc.rom_bank_in_sram,
            rom_bank0_offset: mbc.rom_bank0_offset,
            rom_bank1_offset: mbc.rom_bank1_offset,
            rom_bank1_in_sram: mbc.rom_bank1_in_sram,
            sram_bank_offset: mbc.sram_bank_offset,
            sram_bank1_offset: mbc.sram_bank1_offset,
            sram_current_bank: mbc.sram_current_bank,
            current_sram_bank1: mbc.current_sram_bank1,
            sram_access: mbc.sram_access,
            direct_sram_access: mbc.direct_sram_access,
            rtc_access: mbc.rtc_access,
            active_rtc_reg: mbc.active_rtc_reg,
            rtc_latched: mbc.rtc_latched,
            rtc_regs: mbc.rtc_regs,
            rtc_last_latch: mbc.rtc_last_latch,
            last_rumble: mbc.last_rumble,
            cart_bus: mbc.cart_bus,
            cart_bus_pc: mbc.cart_bus_pc,
            cart_bus_decay: mbc.cart_bus_decay,
            mbc_read_bank0: mbc.mbc_read_bank0,
            mbc_read_bank1: mbc.mbc_read_bank1,
            mbc_read_high: mbc.mbc_read_high,
            mbc_write_high: mbc.mbc_write_high,
        }
    }

    fn restore(&self) -> Mbc {
        let mut mbc = Mbc::new();
        mbc.mbc_type = self.mbc_type;
        mbc.state = self.state;
        mbc.current_bank = self.current_bank;
        mbc.current_bank0 = self.current_bank0;
        mbc.current_bank1 = self.current_bank1;
        mbc.rom_bank_offset = self.rom_bank_offset;
        mbc.rom_bank_in_sram = self.rom_bank_in_sram;
        mbc.rom_bank0_offset = self.rom_bank0_offset;
        mbc.rom_bank1_offset = self.rom_bank1_offset;
        mbc.rom_bank1_in_sram = self.rom_bank1_in_sram;
        mbc.sram_bank_offset = self.sram_bank_offset;
        mbc.sram_bank1_offset = self.sram_bank1_offset;
        mbc.sram_current_bank = self.sram_current_bank;
        mbc.current_sram_bank1 = self.current_sram_bank1;
        mbc.sram_access = self.sram_access;
        mbc.direct_sram_access = self.direct_sram_access;
        mbc.rtc_access = self.rtc_access;
        mbc.active_rtc_reg = self.active_rtc_reg;
        mbc.rtc_latched = self.rtc_latched;
        mbc.rtc_regs = self.rtc_regs;
        mbc.rtc_last_latch = self.rtc_last_latch;
        mbc.last_rumble = self.last_rumble;
        mbc.cart_bus = self.cart_bus;
        mbc.cart_bus_pc = self.cart_bus_pc;
        mbc.cart_bus_decay = self.cart_bus_decay;
        mbc.mbc_read_bank0 = self.mbc_read_bank0;
        mbc.mbc_read_bank1 = self.mbc_read_bank1;
        mbc.mbc_read_high = self.mbc_read_high;
        mbc.mbc_write_high = self.mbc_write_high;
        mbc
    }
}

/// The bus slice of a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemorySnapshot {
    /// `wram`.
    pub wram: Vec<u8>,
    /// `wramCurrentBank`.
    pub wram_current_bank: i32,
    /// `io`.
    pub io: Vec<u8>,
    /// `ime`.
    pub ime: bool,
    /// `ie`.
    pub ie: u8,
    /// `hram`.
    pub hram: Vec<u8>,
    /// `cartBus`.
    pub cart_bus: u8,
    /// `cartBusPc`.
    pub cart_bus_pc: u16,
    /// `dmaSource`.
    pub dma_source: u16,
    /// `dmaDest`.
    pub dma_dest: u16,
    /// `dmaRemaining`.
    pub dma_remaining: i32,
    /// `hdmaSource`.
    pub hdma_source: u16,
    /// `hdmaDest`.
    pub hdma_dest: u16,
    /// `hdmaRemaining`.
    pub hdma_remaining: i32,
    /// `isHdma`.
    pub is_hdma: bool,
    /// `activeRegion`.
    pub active_view: ActiveView,
    /// `activeMask`.
    pub active_mask: u16,
    /// `activeRegionEnd`.
    pub active_region_end: u16,
    /// `mTiming::masterCycles`.
    pub master_cycles: i32,
    /// `dmaEvent`.
    pub dma_event: MemoryEvent,
    /// `hdmaEvent`.
    pub hdma_event: MemoryEvent,
}

impl MemorySnapshot {
    fn capture(memory: &Memory) -> Self {
        Self {
            wram: memory.wram.to_vec(),
            wram_current_bank: memory.wram_current_bank,
            io: memory.io.to_vec(),
            ime: memory.ime,
            ie: memory.ie,
            hram: memory.hram.to_vec(),
            cart_bus: memory.cart_bus,
            cart_bus_pc: memory.cart_bus_pc,
            dma_source: memory.dma_source,
            dma_dest: memory.dma_dest,
            dma_remaining: memory.dma_remaining,
            hdma_source: memory.hdma_source,
            hdma_dest: memory.hdma_dest,
            hdma_remaining: memory.hdma_remaining,
            is_hdma: memory.is_hdma,
            active_view: memory.active_view,
            active_mask: memory.active_mask,
            active_region_end: memory.active_region_end,
            master_cycles: memory.master_cycles,
            dma_event: memory.dma_event(),
            hdma_event: memory.hdma_event(),
        }
    }
}

/// The video unit slice of a state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSnapshot {
    pub x: i32,
    pub ly: i32,
    pub stat: u8,
    pub mode: i32,
    pub dot_clock: i32,
    pub obj_max: i32,
    pub bcp_index: i32,
    pub bcp_increment: bool,
    pub ocp_index: i32,
    pub ocp_increment: bool,
    pub sgb_command_header: u8,
    pub sgb_buffer_index: i32,
    pub sgb_packet_buffer: [u8; 128],
    pub dmg_palette: [u16; 12],
    pub palette: [u16; 64],
    pub sgb_borders: bool,
    pub frame_counter: u32,
    pub frameskip: i32,
    pub frameskip_counter: i32,
    pub vram_current_bank: i32,
    pub sgb: SgbMemory,
    pub master_cycles: i32,
    pub mode_when: i32,
    pub frame_when: i32,
    pub mode_scheduled: bool,
    pub frame_scheduled: bool,
}

impl VideoSnapshot {
    fn capture(video: &gb_video::Video<crate::system::RendererProxy>) -> Self {
        Self {
            x: video.x,
            ly: video.ly,
            stat: video.stat,
            mode: video.mode,
            dot_clock: video.dot_clock,
            obj_max: video.obj_max,
            bcp_index: video.bcp_index,
            bcp_increment: video.bcp_increment,
            ocp_index: video.ocp_index,
            ocp_increment: video.ocp_increment,
            sgb_command_header: video.sgb_command_header,
            sgb_buffer_index: video.sgb_buffer_index,
            sgb_packet_buffer: video.sgb_packet_buffer,
            dmg_palette: video.dmg_palette,
            palette: video.palette,
            sgb_borders: video.sgb_borders,
            frame_counter: video.frame_counter,
            frameskip: video.frameskip,
            frameskip_counter: video.frameskip_counter,
            vram_current_bank: video.vram_current_bank,
            sgb: video.sgb.clone(),
            master_cycles: video.master_cycles(),
            mode_when: video.mode_when(),
            frame_when: video.frame_when(),
            mode_scheduled: video.mode_scheduled(),
            frame_scheduled: video.frame_scheduled(),
        }
    }
}

/// The serial unit slice of a state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SioSnapshot {
    pub period: i32,
    pub remaining_bits: i32,
    pub pending_sb: u8,
    pub next_event: i32,
    pub master_cycles: i32,
    pub event_when: i32,
    pub event_scheduled: bool,
}

impl SioSnapshot {
    fn capture(sio: &gb_peripherals::sio::Sio) -> Self {
        Self {
            period: sio.period,
            remaining_bits: sio.remaining_bits,
            pending_sb: sio.pending_sb,
            next_event: sio.next_event,
            master_cycles: sio.master_cycles,
            event_when: sio.event_when(),
            event_scheduled: sio.event_scheduled(),
        }
    }
}

/// The full machine snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GbState {
    /// `cpu`.
    pub cpu: CpuState,
    /// `model`.
    pub model: gb_memory::GbModel,
    /// `doubleSpeed`.
    pub double_speed: u32,
    /// `video.vram`.
    pub vram: Vec<u8>,
    /// `video.oam`.
    pub oam: Vec<u8>,
    /// `memory.sram`.
    pub sram: Vec<u8>,
    /// `sramSize`.
    pub sram_size: usize,
    /// `sramDirty`.
    pub sram_dirty: i32,
    /// `sramDirtAge`.
    pub sram_dirt_age: u32,
    /// The CPU-visible I/O page (`memory.io`).
    pub io: Vec<u8>,
    /// `memory.ie`.
    pub ie: u8,
    /// `memory.ime`.
    pub ime: bool,
    /// `memory`.
    pub memory: MemorySnapshot,
    /// `mbc`.
    pub mbc: MbcSnapshot,
    /// `timer`.
    pub timer: Timer,
    /// `audio`.
    pub audio: Audio,
    /// `video`.
    pub video: VideoSnapshot,
    /// `sio`.
    pub sio: SioSnapshot,
    /// `audio_buffer`.
    pub audio_buffer: Vec<gb_audio::StereoSample>,
    /// `keySource`.
    pub key_source: u8,
    /// `sgbBit`.
    pub sgb_bit: i32,
    /// `currentSgbBits`.
    pub current_sgb_bits: u8,
    /// `sgbPacket`.
    pub sgb_packet: [u8; 16],
    /// `sgbControllers`.
    pub sgb_controllers: u8,
    /// `sgbCurrentController`.
    pub sgb_current_controller: u8,
    /// `sgbIncrement`.
    pub sgb_increment: bool,
    /// `cpuBlocked`.
    pub cpu_blocked: bool,
    /// `earlyExit`.
    pub early_exit: bool,
    /// `accessSource`.
    pub access_source: gb_memory::MemoryAccessSource,
    /// `eiPending.when`.
    pub ei_pending_when: Option<i32>,
    /// `audio.sampleEvent.when`.
    pub audio_sample_when: Option<i32>,
    /// `mTiming::masterCycles`.
    pub master_cycles: i32,
    /// `mTiming::globalCycles`.
    pub global_cycles: u64,
    /// `memory.isHdma`.
    pub hdma_active: bool,
}

/// A state error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// The state has the wrong length or shape.
    Invalid,
}

impl GbSystem {
    /// Captures the machine state (`GBSerialize` without the file format).
    #[must_use]
    pub fn save_state(&self) -> GbState {
        GbState {
            cpu: self.cpu,
            model: self.model,
            double_speed: self.double_speed,
            vram: self.vram.to_vec(),
            oam: self.oam.to_vec(),
            sram: self.sram.clone(),
            sram_size: self.sram_size,
            sram_dirty: self.sram_dirty,
            sram_dirt_age: self.sram_dirt_age,
            io: self.memory().io.to_vec(),
            ie: self.ie,
            ime: self.ime,
            memory: MemorySnapshot::capture(self.memory()),
            mbc: MbcSnapshot::capture(&self.mbc),
            timer: self.timer,
            audio: self.audio.clone(),
            video: VideoSnapshot::capture(&self.video),
            sio: SioSnapshot::capture(&self.sio),
            audio_buffer: self.audio_buffer.clone(),
            key_source: self.key_source,
            sgb_bit: self.sgb_bit,
            current_sgb_bits: self.current_sgb_bits,
            sgb_packet: self.sgb_packet,
            sgb_controllers: self.sgb_controllers,
            sgb_current_controller: self.sgb_current_controller,
            sgb_increment: self.sgb_increment,
            cpu_blocked: self.cpu_blocked,
            early_exit: self.early_exit,
            access_source: self.access_source,
            ei_pending_when: self.ei_pending_when,
            audio_sample_when: self.audio_sample_when,
            master_cycles: self.master_cycles,
            global_cycles: self.global_cycles,
            hdma_active: self.hdma_active,
        }
    }

    /// Restores a state (`GBDeserialize` without the file format).
    pub fn load_state(&mut self, state: &GbState) -> Result<(), StateError> {
        self.cpu = state.cpu;
        self.model = state.model;
        self.double_speed = state.double_speed;
        self.vram.copy_from_slice(&state.vram);
        self.oam.copy_from_slice(&state.oam);
        self.sram = state.sram.clone();
        self.sram_size = state.sram_size;
        self.sram_dirty = state.sram_dirty;
        self.sram_dirt_age = state.sram_dirt_age;
        self.ie = state.ie;
        self.ime = state.ime;
        self.mbc = state.mbc.restore();
        self.timer = state.timer;
        self.audio = state.audio.clone();
        self.audio_buffer = state.audio_buffer.clone();
        self.key_source = state.key_source;
        self.sgb_bit = state.sgb_bit;
        self.current_sgb_bits = state.current_sgb_bits;
        self.sgb_packet = state.sgb_packet;
        self.sgb_controllers = state.sgb_controllers;
        self.sgb_current_controller = state.sgb_current_controller;
        self.sgb_increment = state.sgb_increment;
        self.cpu_blocked = state.cpu_blocked;
        self.early_exit = state.early_exit;
        self.access_source = state.access_source;
        self.ei_pending_when = state.ei_pending_when;
        self.audio_sample_when = state.audio_sample_when;
        self.master_cycles = state.master_cycles;
        self.global_cycles = state.global_cycles;
        self.hdma_active = state.hdma_active;
        self.io.copy_from_slice(&state.io);

        // The bus.
        let snapshot = &state.memory;
        let mut memory = self.take_memory();
        memory.wram.copy_from_slice(&snapshot.wram);
        memory.wram_current_bank = snapshot.wram_current_bank;
        memory.io.copy_from_slice(&snapshot.io);
        memory.ime = snapshot.ime;
        memory.ie = snapshot.ie;
        memory.hram.copy_from_slice(&snapshot.hram);
        memory.cart_bus = snapshot.cart_bus;
        memory.cart_bus_pc = snapshot.cart_bus_pc;
        memory.dma_source = snapshot.dma_source;
        memory.dma_dest = snapshot.dma_dest;
        memory.dma_remaining = snapshot.dma_remaining;
        memory.hdma_source = snapshot.hdma_source;
        memory.hdma_dest = snapshot.hdma_dest;
        memory.hdma_remaining = snapshot.hdma_remaining;
        memory.is_hdma = snapshot.is_hdma;
        memory.active_view = snapshot.active_view;
        memory.active_mask = snapshot.active_mask;
        memory.active_region_end = snapshot.active_region_end;
        memory.master_cycles = snapshot.master_cycles;
        memory.set_events(snapshot.dma_event, snapshot.hdma_event);
        self.restore_memory(memory);

        // The video unit keeps its renderer, so rebuild around the shared handle. The
        // unit's deserializer also restores the mode event callback and both deadlines.
        let video_state = &state.video;
        let mut video = self.fresh_video();
        video.set_master_cycles(video_state.master_cycles);
        let now = video_state.master_cycles.wrapping_add(state.cpu.cycles);
        let serialized = gb_video::SerializedVideo {
            x: video_state.x as i16,
            ly: video_state.ly as i16,
            frame_counter: video_state.frame_counter,
            dot_clock: video_state.dot_clock,
            vram_current_bank: video_state.vram_current_bank as u8,
            bcp_increment: video_state.bcp_increment,
            ocp_increment: video_state.ocp_increment,
            mode: video_state.mode as u8,
            not_mode_event_scheduled: !video_state.mode_scheduled,
            not_frame_event_scheduled: !video_state.frame_scheduled,
            bcp_index: video_state.bcp_index as u16,
            ocp_index: video_state.ocp_index as u16,
            palette: video_state.palette,
            next_mode: video_state.mode_when.wrapping_sub(now) as u32,
            next_frame: video_state.frame_when.wrapping_sub(now) as u32,
        };
        video.deserialize(self, &serialized, &state.vram, &state.oam);
        video.stat = video_state.stat;
        video.frameskip = video_state.frameskip;
        video.frameskip_counter = video_state.frameskip_counter;
        video.dmg_palette = video_state.dmg_palette;
        video.palette = video_state.palette;
        video.sgb_borders = video_state.sgb_borders;
        video.sgb = video_state.sgb.clone();
        video.sgb_command_header = video_state.sgb_command_header;
        video.sgb_buffer_index = video_state.sgb_buffer_index;
        video.sgb_packet_buffer = video_state.sgb_packet_buffer;
        self.video = video;

        // The serial unit's event deadline is relative to the restored clock.
        let mut sio = gb_peripherals::sio::Sio::new();
        sio.period = state.sio.period;
        sio.remaining_bits = state.sio.remaining_bits;
        sio.pending_sb = state.sio.pending_sb;
        sio.next_event = state.sio.next_event;
        sio.master_cycles = state.sio.master_cycles;
        self.sio = sio;
        if state.sio.event_scheduled {
            let now = self.current_time();
            let delay = state.sio.event_when.wrapping_sub(now);
            let mut sio = core::mem::replace(&mut self.sio, gb_peripherals::sio::Sio::new());
            sio.schedule_event(self, delay);
            self.sio = sio;
        }
        self.sync_renderer_memory();
        self.sync_renderer_sgb();
        self.sgb_transfer_pending = false;
        self.sgb_drain_pending = false;
        Ok(())
    }
}
