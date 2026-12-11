//! Save-state orchestration for the facade.
//!
//! `_GBCoreSaveState` flushes the CPU to an instruction boundary and calls `GBSerialize`;
//! `_GBCoreLoadState` calls `GBDeserialize`. The ported machine keeps its snapshot types
//! private, so this module writes the same observable state through the public machine APIs:
//! the CPU registers, the bus, the mapper registers, the timer/video/serial unit states (the
//! typed `serialize`/`deserialize` helpers), the PSG state, the coordinator fields and the SGB
//! block.
//!
//! ### Deliberate omission
//!
//! The byte layout is not the C `struct GBSerializedState` layout. The subunit slot layouts of
//! `memory.c`/`video.c`/`audio.c` are not exposed as bytes by the ported crates, and
//! reproducing them here would duplicate the format instead of wiring the units. The top-level
//! size constant from [`gb_serialize`] is kept as the format reference. States round-trip
//! through this crate's facade; they are not interchangeable with C mGBA save-state files yet.
//!
//! SRAM is not part of a state, exactly like `GBSerialize`: the destination machine keeps its
//! attached save and its contents when a state is loaded.

use gb_audio::{
    Audio, AudioStyle, Envelope, NoiseChannel, SquareChannel, SquareControl, Sweep, WaveChannel,
};
use gb_machine::{GbMachine, GbModel, GbSystem, MbcType, RendererProxy};
use gb_mbc::{BbdState, HuC3State, M161State, Mbc, Mbc1State, Mbc6State, Mbc7State, MbcState,
    Mmm01State, NtNewState, NtOldState, PkjdState, PocketCamState, SachenState, SintaxState,
    Tama5State};
use gb_memory::{ActiveView, Event, MemoryAccessSource};
use gb_peripherals::sio::Sio;
use gb_peripherals::timer::{SerializedTimer, Timer};
use gb_video::{SgbMemory, SerializedVideo, Video};

/// `sizeof(struct GBSerializedState)`, kept as the size reference of the ported serializer.
pub const C_STATE_SIZE: usize = gb_serialize::STATE_SIZE;

/// Upper bound of a facade state buffer.
///
/// The state carries the same blocks the C state does: WRAM, VRAM, OAM, the I/O page, HRAM and
/// the four SGB RAM blocks, plus typed unit metadata.
pub const STATE_SIZE: usize = 0x2_0000;

const MAGIC: u32 = 0x5342_4752;
const VERSION: u32 = 1;

/// Serializes `machine` (`_GBCoreSaveState`).
pub fn save(machine: &mut GbMachine) -> Vec<u8> {
    // `_GBCoreSaveState` ticks the CPU to an instruction boundary before serializing.
    while machine.cpu.state.execution_state != sm83::ExecutionState::FETCH {
        machine.step();
    }
    machine.publish_cpu();
    let system = machine.system.borrow();
    let timer = system.timer.serialize(&*system);
    let video = system.video.serialize(&*system);
    let mut writer = Writer::new();
    writer.u32(MAGIC);
    writer.u32(VERSION);
    encode(&mut writer, &system, &timer, &video);
    writer.into_inner()
}

/// Restores `machine` (`_GBCoreLoadState`).
pub fn load(machine: &mut GbMachine, bytes: &[u8]) -> bool {
    let Some(mut reader) = Reader::new(bytes) else {
        return false;
    };
    if reader.u32() != Some(MAGIC) || reader.u32() != Some(VERSION) {
        return false;
    }
    let Some(decoded) = decode(&mut reader) else {
        return false;
    };
    if reader.finish().is_err() {
        return false;
    }
    apply(machine, decoded);
    true
}

/// The state the facade serializes.
struct Decoded {
    cpu: sm83::CpuState,
    model: u8,
    double_speed: u32,
    vram: Vec<u8>,
    oam: Vec<u8>,
    io: Vec<u8>,
    ie: u8,
    ime: bool,
    memory: Mem,
    mbc: Mbc,
    timer: SerializedTimer,
    timer_master_cycles: i32,
    audio: Audio,
    video: Vid,
    sio: SioData,
    audio_buffer: Vec<gb_audio::StereoSample>,
    key_source: u8,
    sgb_bit: i32,
    current_sgb_bits: u8,
    sgb_packet: [u8; 16],
    sgb_controllers: u8,
    sgb_current_controller: u8,
    sgb_increment: bool,
    cpu_blocked: bool,
    early_exit: bool,
    access_source: MemoryAccessSource,
    ei_pending_when: Option<i32>,
    audio_sample_when: Option<i32>,
    master_cycles: i32,
    global_cycles: u64,
    hdma_active: bool,
}

struct Mem {
    wram: Vec<u8>,
    wram_current_bank: i32,
    hram: Vec<u8>,
    cart_bus: u8,
    cart_bus_pc: u16,
    dma_source: u16,
    dma_dest: u16,
    dma_remaining: i32,
    hdma_source: u16,
    hdma_dest: u16,
    hdma_remaining: i32,
    is_hdma: bool,
    active_view: ActiveView,
    active_mask: u16,
    active_region_end: u16,
    master_cycles: i32,
    dma_event: Event,
    hdma_event: Event,
}

struct SioData {
    period: i32,
    remaining_bits: i32,
    pending_sb: u8,
    next_event: i32,
    master_cycles: i32,
    event_when: i32,
    event_scheduled: bool,
}

struct Vid {
    serialized: SerializedVideo,
    stat: u8,
    frameskip: i32,
    frameskip_counter: i32,
    dmg_palette: [u16; 12],
    palette: [u16; 64],
    sgb_borders: bool,
    sgb_command_header: u8,
    sgb_buffer_index: i32,
    sgb_packet_buffer: [u8; 128],
    sgb: SgbMemory,
    master_cycles: i32,
}

/* ---- encoding ---- */

fn encode(writer: &mut Writer, system: &GbSystem, timer: &SerializedTimer, video: &SerializedVideo) {
    encode_cpu(writer, &system.cpu);
    writer.u8(system.model.0);
    writer.u32(system.double_speed);
    writer.bytes(&system.vram);
    writer.bytes(&system.oam);
    writer.bytes(&system.io);
    writer.u8(system.ie);
    writer.bool(system.ime);
    encode_memory(writer, system);
    encode_mbc(writer, &system.mbc);
    encode_timer(writer, timer, system.timer.master_cycles);
    encode_audio(writer, &system.audio);
    encode_video(writer, system, video);
    encode_sio(writer, &system.sio);
    writer.u32(system.audio_buffer.len() as u32);
    for sample in &system.audio_buffer {
        writer.i16(sample.left);
        writer.i16(sample.right);
    }
    writer.u8(system.key_source);
    writer.i32(system.sgb_bit);
    writer.u8(system.current_sgb_bits);
    writer.bytes(&system.sgb_packet);
    writer.u8(system.sgb_controllers);
    writer.u8(system.sgb_current_controller);
    writer.bool(system.sgb_increment);
    writer.bool(system.cpu_blocked);
    writer.bool(system.early_exit);
    writer.u8(match system.access_source {
        MemoryAccessSource::Unknown => 0,
        MemoryAccessSource::Program => 1,
        MemoryAccessSource::Dma => 2,
        MemoryAccessSource::System => 3,
        MemoryAccessSource::Decompress => 4,
        MemoryAccessSource::Copy => 5,
    });
    writer.opt_i32(system.ei_pending_when);
    writer.opt_i32(system.audio_sample_when);
    writer.i32(system.master_cycles);
    writer.u64(system.global_cycles);
    writer.bool(system.hdma_active);
}

fn encode_cpu(writer: &mut Writer, cpu: &sm83::CpuState) {
    let regs = &cpu.regs;
    writer.u8(regs.f.0);
    writer.u8(regs.a);
    writer.u8(regs.c);
    writer.u8(regs.b);
    writer.u8(regs.e);
    writer.u8(regs.d);
    writer.u8(regs.l);
    writer.u8(regs.h);
    writer.u16(regs.sp);
    writer.u16(regs.pc);
    writer.u16(cpu.index);
    writer.i32(cpu.t_multiplier);
    writer.i32(cpu.cycles);
    writer.i32(cpu.next_event);
    writer.u8(cpu.execution_state.0);
    writer.bool(cpu.halted);
    writer.u8(cpu.bus);
    writer.bool(cpu.condition);
    writer.bool(cpu.irq_pending);
}

fn encode_memory(writer: &mut Writer, system: &GbSystem) {
    let memory = system.memory();
    writer.bytes(&memory.wram[..]);
    writer.i32(memory.wram_current_bank);
    writer.bytes(&memory.hram);
    writer.u8(memory.cart_bus);
    writer.u16(memory.cart_bus_pc);
    writer.u16(memory.dma_source);
    writer.u16(memory.dma_dest);
    writer.i32(memory.dma_remaining);
    writer.u16(memory.hdma_source);
    writer.u16(memory.hdma_dest);
    writer.i32(memory.hdma_remaining);
    writer.bool(memory.is_hdma);
    writer.u8(match memory.active_view {
        ActiveView::None => 0,
        ActiveView::RomBase => 1,
        ActiveView::RomBank => 2,
        ActiveView::RomBank1 => 3,
        ActiveView::Yank => 4,
        ActiveView::Blocked => 5,
    });
    writer.u16(memory.active_mask);
    writer.u16(memory.active_region_end);
    writer.i32(memory.master_cycles);
    encode_event(writer, memory.dma_event());
    encode_event(writer, memory.hdma_event());
}

fn encode_event(writer: &mut Writer, event: Event) {
    writer.i32(event.when);
    writer.bool(event.scheduled);
}

fn encode_mbc(writer: &mut Writer, mbc: &Mbc) {
    writer.i32(mbc.mbc_type as i32);
    encode_mbc_state(writer, &mbc.state);
    writer.i32(mbc.current_bank);
    writer.i32(mbc.current_bank0);
    writer.i32(mbc.current_bank1);
    writer.opt_usize(mbc.rom_bank_offset);
    writer.bool(mbc.rom_bank_in_sram);
    writer.opt_usize(mbc.rom_bank0_offset);
    writer.opt_usize(mbc.rom_bank1_offset);
    writer.bool(mbc.rom_bank1_in_sram);
    writer.opt_usize(mbc.sram_bank_offset);
    writer.opt_usize(mbc.sram_bank1_offset);
    writer.i32(mbc.sram_current_bank);
    writer.i32(mbc.current_sram_bank1);
    writer.bool(mbc.sram_access);
    writer.bool(mbc.direct_sram_access);
    writer.bool(mbc.rtc_access);
    writer.i32(mbc.active_rtc_reg);
    writer.bool(mbc.rtc_latched);
    writer.bytes(&mbc.rtc_regs);
    writer.i64(mbc.rtc_last_latch);
    writer.i32(mbc.last_rumble);
    writer.u8(mbc.cart_bus);
    writer.u16(mbc.cart_bus_pc);
    writer.i32(mbc.cart_bus_decay);
    writer.bool(mbc.mbc_read_bank0);
    writer.bool(mbc.mbc_read_bank1);
    writer.bool(mbc.mbc_read_high);
    writer.bool(mbc.mbc_write_high);
}

fn encode_mbc_state(writer: &mut Writer, state: &MbcState) {
    match state {
        MbcState::None => writer.u8(0),
        MbcState::Mbc1(state) => {
            writer.u8(1);
            writer.i32(state.mode);
            writer.i32(state.multicart_stride);
            writer.u8(state.bank_lo);
            writer.u8(state.bank_hi);
        }
        MbcState::Mbc6(state) => {
            writer.u8(2);
            writer.bool(state.flash_bank0);
            writer.bool(state.flash_bank1);
        }
        MbcState::Mbc7(state) => {
            writer.u8(3);
            writer.u8(state.state);
            writer.u16(state.sr);
            writer.u8(state.address);
            writer.bool(state.writable);
            writer.i32(state.sr_bits);
            writer.u8(state.access);
            writer.u8(state.latch);
            writer.u8(state.eeprom);
        }
        MbcState::Mmm01(state) => {
            writer.u8(4);
            writer.bool(state.locked);
            writer.i32(state.current_bank0);
        }
        MbcState::PocketCam(state) => {
            writer.u8(5);
            writer.bool(state.registers_active);
            writer.bytes(&state.registers);
        }
        MbcState::Tama5(state) => {
            writer.u8(6);
            writer.u8(state.reg);
            writer.bool(state.disabled);
            writer.bytes(&state.registers);
            writer.bytes(&state.rtc_timer_page);
            writer.bytes(&state.rtc_alarm_page);
            writer.bytes(&state.rtc_free_page0);
            writer.bytes(&state.rtc_free_page1);
        }
        MbcState::HuC3(state) => {
            writer.u8(7);
            writer.u8(state.index);
            writer.u8(state.value);
            writer.u8(state.mode);
            writer.bytes(&state.registers);
        }
        MbcState::M161(state) => {
            writer.u8(8);
            writer.bool(state.locked);
            writer.u8(state.bank);
        }
        MbcState::NtOld(state) => {
            writer.u8(9);
            writer.bool(state.swapped);
            writer.u8(state.base_bank);
            writer.u8(state.bank_count);
            writer.bool(state.rumble);
        }
        MbcState::NtNew(state) => {
            writer.u8(10);
            writer.bool(state.split_mode);
        }
        MbcState::Pkjd(state) => {
            writer.u8(11);
            writer.bytes(&state.reg);
        }
        MbcState::Bbd(state) => {
            writer.u8(12);
            writer.i32(state.data_swap_mode);
            writer.i32(state.bank_swap_mode);
        }
        MbcState::Sachen(state) => {
            writer.u8(13);
            writer.i32(state.locked);
            writer.i32(state.transition);
            writer.u8(state.mask);
            writer.u8(state.unmasked_bank);
            writer.u8(state.base_bank);
        }
        MbcState::Sintax(state) => {
            writer.u8(14);
            writer.u8(state.mode);
            writer.bytes(&state.xor_values);
            writer.u8(state.bank_no);
            writer.u8(state.rom_bank_xor);
        }
    }
}

fn encode_timer(writer: &mut Writer, timer: &SerializedTimer, master_cycles: i32) {
    writer.u32(timer.next_div);
    writer.u32(timer.internal_div);
    writer.u8(timer.tima_period);
    writer.u32(timer.next_event);
    writer.u32(timer.next_irq);
    writer.bool(timer.irq_pending);
    writer.i32(master_cycles);
}

fn encode_envelope(writer: &mut Writer, envelope: Envelope) {
    writer.i32(envelope.length);
    writer.i32(envelope.duty);
    writer.i32(envelope.step_time);
    writer.i32(envelope.initial_volume);
    writer.i32(envelope.current_volume);
    writer.bool(envelope.direction);
    writer.i32(envelope.dead);
    writer.i32(envelope.next_step);
}

fn encode_square(writer: &mut Writer, channel: SquareChannel) {
    encode_envelope(writer, channel.envelope);
    writer.i32(channel.sweep.shift);
    writer.i32(channel.sweep.time);
    writer.i32(channel.sweep.step);
    writer.bool(channel.sweep.direction);
    writer.bool(channel.sweep.enable);
    writer.bool(channel.sweep.occurred);
    writer.i32(channel.sweep.real_frequency);
    writer.i32(channel.control.frequency);
    writer.i32(channel.control.length);
    writer.bool(channel.control.stop);
    writer.i32(channel.last_update);
    writer.u8(channel.index);
    writer.i8(channel.sample);
}

fn encode_audio(writer: &mut Writer, audio: &Audio) {
    encode_square(writer, audio.ch1);
    encode_square(writer, audio.ch2);
    let ch3 = audio.ch3;
    writer.bool(ch3.size);
    writer.bool(ch3.bank);
    writer.bool(ch3.enable);
    writer.i8(ch3.sample);
    writer.u32(ch3.length);
    writer.i32(ch3.volume);
    writer.i32(ch3.rate);
    writer.bool(ch3.stop);
    writer.i32(ch3.window);
    writer.bool(ch3.readable);
    for word in ch3.wavedata32 {
        writer.u32(word);
    }
    writer.i32(ch3.next_update);
    encode_envelope(writer, audio.ch4.envelope);
    writer.i32(audio.ch4.ratio);
    writer.i32(audio.ch4.frequency);
    writer.bool(audio.ch4.power);
    writer.bool(audio.ch4.stop);
    writer.i32(audio.ch4.length);
    writer.u32(audio.ch4.lfsr);
    writer.i32(audio.ch4.n_samples);
    writer.i32(audio.ch4.samples);
    writer.u32(audio.ch4.last_event);
    writer.i8(audio.ch4.sample);

    writer.u8(audio.volume_right);
    writer.u8(audio.volume_left);
    for flag in [
        audio.ch1_right,
        audio.ch2_right,
        audio.ch3_right,
        audio.ch4_right,
        audio.ch1_left,
        audio.ch2_left,
        audio.ch3_left,
        audio.ch4_left,
        audio.playing_ch1,
        audio.playing_ch2,
        audio.playing_ch3,
        audio.playing_ch4,
    ] {
        writer.bool(flag);
    }
    writer.i32(audio.frame);
    writer.bool(audio.skip_frame);
    writer.i32(audio.sample_interval);
    writer.i32(audio.last_sample);
    writer.i32(audio.sample_index);
    writer.i32(audio.cap_left);
    writer.i32(audio.cap_right);
    for sample in audio.current_samples {
        writer.i16(sample.left);
        writer.i16(sample.right);
    }
    writer.bool(audio.enable);
    writer.u64(audio.samples as u64);
    for flag in audio.force_disable_ch {
        writer.bool(flag);
    }
    writer.i32(audio.master_volume);
    writer.u8(match audio.style {
        AudioStyle::Dmg => 0,
        AudioStyle::Cgb => 1,
        AudioStyle::Agb => 2,
        AudioStyle::Gba => 3,
    });
    writer.i32(audio.timing_factor);
}

fn encode_video(writer: &mut Writer, system: &GbSystem, serialized: &SerializedVideo) {
    let video = &system.video;
    writer.i16(serialized.x);
    writer.i16(serialized.ly);
    writer.u32(serialized.frame_counter);
    writer.i32(serialized.dot_clock);
    writer.u8(serialized.vram_current_bank);
    writer.bool(serialized.bcp_increment);
    writer.bool(serialized.ocp_increment);
    writer.u8(serialized.mode);
    writer.bool(serialized.not_mode_event_scheduled);
    writer.bool(serialized.not_frame_event_scheduled);
    writer.u16(serialized.bcp_index);
    writer.u16(serialized.ocp_index);
    for entry in serialized.palette {
        writer.u16(entry);
    }
    writer.u32(serialized.next_mode);
    writer.u32(serialized.next_frame);
    writer.i32(video.master_cycles());
    writer.u8(video.stat);
    writer.i32(video.frameskip);
    writer.i32(video.frameskip_counter);
    for entry in video.dmg_palette {
        writer.u16(entry);
    }
    writer.bool(video.sgb_borders);
    writer.u8(video.sgb_command_header);
    writer.i32(video.sgb_buffer_index);
    writer.bytes(&video.sgb_packet_buffer);
    encode_sgb(writer, &video.sgb);
}

fn encode_sgb(writer: &mut Writer, sgb: &SgbMemory) {
    for block in [
        &sgb.char_ram,
        &sgb.map_ram,
        &sgb.pal_ram,
        &sgb.attribute_files,
        &sgb.attributes,
    ] {
        match block {
            Some(block) => {
                writer.bool(true);
                writer.bytes(block);
            }
            None => writer.bool(false),
        }
    }
    writer.i32(sgb.render_mode);
}

fn encode_sio(writer: &mut Writer, sio: &Sio) {
    writer.i32(sio.period);
    writer.i32(sio.remaining_bits);
    writer.u8(sio.pending_sb);
    writer.i32(sio.next_event);
    writer.i32(sio.master_cycles);
    writer.i32(sio.event_when());
    writer.bool(sio.event_scheduled());
}

/* ---- decoding ---- */

fn decode(reader: &mut Reader<'_>) -> Option<Decoded> {
    let cpu = decode_cpu(reader)?;
    let model = reader.u8()?;
    let double_speed = reader.u32()?;
    let vram = reader.bytes()?;
    let oam = reader.bytes()?;
    let io = reader.bytes()?;
    let ie = reader.u8()?;
    let ime = reader.bool()?;
    let memory = decode_memory(reader)?;
    let mbc = decode_mbc(reader)?;
    let timer = decode_timer(reader)?;
    let timer_master_cycles = reader.i32()?;
    let audio = decode_audio(reader)?;
    let video = decode_video(reader)?;
    let sio = decode_sio(reader)?;
    let sample_count = reader.u32()? as usize;
    if sample_count > 1 << 16 {
        return None;
    }
    let mut audio_buffer = Vec::with_capacity(sample_count);
    for _ in 0..sample_count {
        audio_buffer.push(gb_audio::StereoSample {
            left: reader.i16()?,
            right: reader.i16()?,
        });
    }
    let key_source = reader.u8()?;
    let sgb_bit = reader.i32()?;
    let current_sgb_bits = reader.u8()?;
    let sgb_packet = reader.bytes()?.try_into().ok()?;
    let sgb_controllers = reader.u8()?;
    let sgb_current_controller = reader.u8()?;
    let sgb_increment = reader.bool()?;
    let cpu_blocked = reader.bool()?;
    let early_exit = reader.bool()?;
    let access_source = match reader.u8()? {
        0 => MemoryAccessSource::Unknown,
        1 => MemoryAccessSource::Program,
        2 => MemoryAccessSource::Dma,
        3 => MemoryAccessSource::System,
        4 => MemoryAccessSource::Decompress,
        5 => MemoryAccessSource::Copy,
        _ => return None,
    };
    let ei_pending_when = reader.opt_i32()?;
    let audio_sample_when = reader.opt_i32()?;
    let master_cycles = reader.i32()?;
    let global_cycles = reader.u64()?;
    let hdma_active = reader.bool()?;
    Some(Decoded {
        cpu,
        model,
        double_speed,
        vram,
        oam,
        io,
        ie,
        ime,
        memory,
        mbc,
        timer,
        timer_master_cycles,
        audio,
        video,
        sio,
        audio_buffer,
        key_source,
        sgb_bit,
        current_sgb_bits,
        sgb_packet,
        sgb_controllers,
        sgb_current_controller,
        sgb_increment,
        cpu_blocked,
        early_exit,
        access_source,
        ei_pending_when,
        audio_sample_when,
        master_cycles,
        global_cycles,
        hdma_active,
    })
}

fn apply(machine: &mut GbMachine, decoded: Decoded) {
    let mut system = machine.system.borrow_mut();
    system.master_cycles = decoded.master_cycles;
    system.global_cycles = decoded.global_cycles;
    system.cpu = decoded.cpu;
    system.model = GbModel(decoded.model);
    system.double_speed = decoded.double_speed;
    system.vram.copy_from_slice(&decoded.vram);
    system.oam.copy_from_slice(&decoded.oam);
    system.ie = decoded.ie;
    system.ime = decoded.ime;
    system.io.copy_from_slice(&decoded.io);
    {
        let io = decoded.io.clone();
        let cpu_pc = decoded.cpu.regs.pc;
        let ie = decoded.ie;
        let ime = decoded.ime;
        let mem = decoded.memory;
        system.with_memory(|bus, host| {
            bus.wram.copy_from_slice(&mem.wram);
            bus.wram_current_bank = mem.wram_current_bank;
            bus.io.copy_from_slice(&io);
            bus.ie = ie;
            bus.ime = ime;
            bus.hram.copy_from_slice(&mem.hram);
            bus.cart_bus = mem.cart_bus;
            bus.cart_bus_pc = mem.cart_bus_pc;
            bus.dma_source = mem.dma_source;
            bus.dma_dest = mem.dma_dest;
            bus.dma_remaining = mem.dma_remaining;
            bus.hdma_source = mem.hdma_source;
            bus.hdma_dest = mem.hdma_dest;
            bus.hdma_remaining = mem.hdma_remaining;
            bus.is_hdma = mem.is_hdma;
            bus.active_view = mem.active_view;
            bus.active_mask = mem.active_mask;
            bus.active_region_end = mem.active_region_end;
            bus.master_cycles = mem.master_cycles;
            bus.set_events(mem.dma_event, mem.hdma_event);
            bus.set_active_region(host, cpu_pc);
        });
    }
    system.mbc = decoded.mbc;

    {
        let mut timer = Timer::new();
        timer.master_cycles = decoded.timer_master_cycles;
        timer.deserialize(&mut *system, &decoded.timer);
        system.timer = timer;
    }
    system.audio = decoded.audio;

    {
        let renderer = RendererProxy::new(system.renderer_handle());
        let mut video = std::mem::replace(&mut system.video, Video::new(renderer));
        video.set_master_cycles(decoded.video.master_cycles);
        video.deserialize(
            &mut *system,
            &decoded.video.serialized,
            &decoded.vram,
            &decoded.oam,
        );
        video.stat = decoded.video.stat;
        video.frameskip = decoded.video.frameskip;
        video.frameskip_counter = decoded.video.frameskip_counter;
        video.dmg_palette = decoded.video.dmg_palette;
        video.palette = decoded.video.palette;
        video.sgb_borders = decoded.video.sgb_borders;
        video.sgb = decoded.video.sgb;
        video.sgb_command_header = decoded.video.sgb_command_header;
        video.sgb_buffer_index = decoded.video.sgb_buffer_index;
        video.sgb_packet_buffer = decoded.video.sgb_packet_buffer;
        system.video = video;
    }

    {
        let mut sio = Sio::new();
        sio.period = decoded.sio.period;
        sio.remaining_bits = decoded.sio.remaining_bits;
        sio.pending_sb = decoded.sio.pending_sb;
        sio.next_event = decoded.sio.next_event;
        sio.master_cycles = decoded.sio.master_cycles;
        if decoded.sio.event_scheduled {
            let delay = decoded
                .sio
                .event_when
                .wrapping_sub(GbSystem::current_time(&system));
            sio.schedule_event(&*system, delay);
        }
        system.sio = sio;
    }

    system.audio_buffer = decoded.audio_buffer;
    system.key_source = decoded.key_source;
    system.sgb_bit = decoded.sgb_bit;
    system.current_sgb_bits = decoded.current_sgb_bits;
    system.sgb_packet = decoded.sgb_packet;
    system.sgb_controllers = decoded.sgb_controllers;
    system.sgb_current_controller = decoded.sgb_current_controller;
    system.sgb_increment = decoded.sgb_increment;
    system.cpu_blocked = decoded.cpu_blocked;
    system.early_exit = decoded.early_exit;
    system.access_source = decoded.access_source;
    system.ei_pending_when = decoded.ei_pending_when;
    system.audio_sample_when = decoded.audio_sample_when;
    system.hdma_active = decoded.hdma_active;
    drop(system);
    machine.fetch_cpu();
}

fn decode_cpu(reader: &mut Reader<'_>) -> Option<sm83::CpuState> {
    let f = sm83::Flags(reader.u8()?);
    let a = reader.u8()?;
    let c = reader.u8()?;
    let b = reader.u8()?;
    let e = reader.u8()?;
    let d = reader.u8()?;
    let l = reader.u8()?;
    let h = reader.u8()?;
    let sp = reader.u16()?;
    let pc = reader.u16()?;
    let index = reader.u16()?;
    let t_multiplier = reader.i32()?;
    let cycles = reader.i32()?;
    let next_event = reader.i32()?;
    let execution_state = sm83::ExecutionState(reader.u8()?);
    let halted = reader.bool()?;
    let bus = reader.u8()?;
    let condition = reader.bool()?;
    let irq_pending = reader.bool()?;
    Some(sm83::CpuState {
        regs: sm83::RegisterFile {
            f,
            a,
            c,
            b,
            e,
            d,
            l,
            h,
            sp,
            pc,
        },
        index,
        t_multiplier,
        cycles,
        next_event,
        execution_state,
        halted,
        bus,
        condition,
        irq_pending,
    })
}

fn decode_memory(reader: &mut Reader<'_>) -> Option<Mem> {
    Some(Mem {
        wram: reader.bytes()?,
        wram_current_bank: reader.i32()?,
        hram: reader.bytes()?,
        cart_bus: reader.u8()?,
        cart_bus_pc: reader.u16()?,
        dma_source: reader.u16()?,
        dma_dest: reader.u16()?,
        dma_remaining: reader.i32()?,
        hdma_source: reader.u16()?,
        hdma_dest: reader.u16()?,
        hdma_remaining: reader.i32()?,
        is_hdma: reader.bool()?,
        active_view: match reader.u8()? {
            0 => ActiveView::None,
            1 => ActiveView::RomBase,
            2 => ActiveView::RomBank,
            3 => ActiveView::RomBank1,
            4 => ActiveView::Yank,
            5 => ActiveView::Blocked,
            _ => return None,
        },
        active_mask: reader.u16()?,
        active_region_end: reader.u16()?,
        master_cycles: reader.i32()?,
        dma_event: decode_event(reader)?,
        hdma_event: decode_event(reader)?,
    })
}

fn decode_event(reader: &mut Reader<'_>) -> Option<Event> {
    Some(Event {
        when: reader.i32()?,
        scheduled: reader.bool()?,
    })
}

fn decode_mbc(reader: &mut Reader<'_>) -> Option<Mbc> {
    let mbc_type = MbcType::from_raw(reader.i32()?)?;
    let state = decode_mbc_state(reader)?;
    Some(Mbc {
        mbc_type,
        state,
        current_bank: reader.i32()?,
        current_bank0: reader.i32()?,
        current_bank1: reader.i32()?,
        rom_bank_offset: reader.opt_usize()?,
        rom_bank_in_sram: reader.bool()?,
        rom_bank0_offset: reader.opt_usize()?,
        rom_bank1_offset: reader.opt_usize()?,
        rom_bank1_in_sram: reader.bool()?,
        sram_bank_offset: reader.opt_usize()?,
        sram_bank1_offset: reader.opt_usize()?,
        sram_current_bank: reader.i32()?,
        current_sram_bank1: reader.i32()?,
        sram_access: reader.bool()?,
        direct_sram_access: reader.bool()?,
        rtc_access: reader.bool()?,
        active_rtc_reg: reader.i32()?,
        rtc_latched: reader.bool()?,
        rtc_regs: reader.bytes()?.try_into().ok()?,
        rtc_last_latch: reader.i64()?,
        last_rumble: reader.i32()?,
        cart_bus: reader.u8()?,
        cart_bus_pc: reader.u16()?,
        cart_bus_decay: reader.i32()?,
        mbc_read_bank0: reader.bool()?,
        mbc_read_bank1: reader.bool()?,
        mbc_read_high: reader.bool()?,
        mbc_write_high: reader.bool()?,
    })
}

fn decode_mbc_state(reader: &mut Reader<'_>) -> Option<MbcState> {
    Some(match reader.u8()? {
        0 => MbcState::None,
        1 => MbcState::Mbc1(Mbc1State {
            mode: reader.i32()?,
            multicart_stride: reader.i32()?,
            bank_lo: reader.u8()?,
            bank_hi: reader.u8()?,
        }),
        2 => MbcState::Mbc6(Mbc6State {
            flash_bank0: reader.bool()?,
            flash_bank1: reader.bool()?,
        }),
        3 => MbcState::Mbc7(Mbc7State {
            state: reader.u8()?,
            sr: reader.u16()?,
            address: reader.u8()?,
            writable: reader.bool()?,
            sr_bits: reader.i32()?,
            access: reader.u8()?,
            latch: reader.u8()?,
            eeprom: reader.u8()?,
        }),
        4 => MbcState::Mmm01(Mmm01State {
            locked: reader.bool()?,
            current_bank0: reader.i32()?,
        }),
        5 => MbcState::PocketCam(PocketCamState {
            registers_active: reader.bool()?,
            registers: reader.bytes()?.try_into().ok()?,
        }),
        6 => MbcState::Tama5(Tama5State {
            reg: reader.u8()?,
            disabled: reader.bool()?,
            registers: reader.bytes()?.try_into().ok()?,
            rtc_timer_page: reader.bytes()?.try_into().ok()?,
            rtc_alarm_page: reader.bytes()?.try_into().ok()?,
            rtc_free_page0: reader.bytes()?.try_into().ok()?,
            rtc_free_page1: reader.bytes()?.try_into().ok()?,
        }),
        7 => MbcState::HuC3(HuC3State {
            index: reader.u8()?,
            value: reader.u8()?,
            mode: reader.u8()?,
            registers: reader.bytes()?.try_into().ok()?,
        }),
        8 => MbcState::M161(M161State {
            locked: reader.bool()?,
            bank: reader.u8()?,
        }),
        9 => MbcState::NtOld(NtOldState {
            swapped: reader.bool()?,
            base_bank: reader.u8()?,
            bank_count: reader.u8()?,
            rumble: reader.bool()?,
        }),
        10 => MbcState::NtNew(NtNewState {
            split_mode: reader.bool()?,
        }),
        11 => MbcState::Pkjd(PkjdState {
            reg: reader.bytes()?.try_into().ok()?,
        }),
        12 => MbcState::Bbd(BbdState {
            data_swap_mode: reader.i32()?,
            bank_swap_mode: reader.i32()?,
        }),
        13 => MbcState::Sachen(SachenState {
            locked: reader.i32()?,
            transition: reader.i32()?,
            mask: reader.u8()?,
            unmasked_bank: reader.u8()?,
            base_bank: reader.u8()?,
        }),
        14 => MbcState::Sintax(SintaxState {
            mode: reader.u8()?,
            xor_values: reader.bytes()?.try_into().ok()?,
            bank_no: reader.u8()?,
            rom_bank_xor: reader.u8()?,
        }),
        _ => return None,
    })
}

fn decode_timer(reader: &mut Reader<'_>) -> Option<SerializedTimer> {
    Some(SerializedTimer {
        next_div: reader.u32()?,
        internal_div: reader.u32()?,
        tima_period: reader.u8()?,
        next_event: reader.u32()?,
        next_irq: reader.u32()?,
        irq_pending: reader.bool()?,
    })
}

fn decode_envelope(reader: &mut Reader<'_>) -> Option<Envelope> {
    Some(Envelope {
        length: reader.i32()?,
        duty: reader.i32()?,
        step_time: reader.i32()?,
        initial_volume: reader.i32()?,
        current_volume: reader.i32()?,
        direction: reader.bool()?,
        dead: reader.i32()?,
        next_step: reader.i32()?,
    })
}

fn decode_square(reader: &mut Reader<'_>) -> Option<SquareChannel> {
    let envelope = decode_envelope(reader)?;
    let sweep = Sweep {
        shift: reader.i32()?,
        time: reader.i32()?,
        step: reader.i32()?,
        direction: reader.bool()?,
        enable: reader.bool()?,
        occurred: reader.bool()?,
        real_frequency: reader.i32()?,
    };
    let control = SquareControl {
        frequency: reader.i32()?,
        length: reader.i32()?,
        stop: reader.bool()?,
    };
    Some(SquareChannel {
        sweep,
        envelope,
        control,
        last_update: reader.i32()?,
        index: reader.u8()?,
        sample: reader.i8()?,
    })
}

fn decode_audio(reader: &mut Reader<'_>) -> Option<Audio> {
    let ch1 = decode_square(reader)?;
    let ch2 = decode_square(reader)?;
    let ch3 = WaveChannel {
        size: reader.bool()?,
        bank: reader.bool()?,
        enable: reader.bool()?,
        sample: reader.i8()?,
        length: reader.u32()?,
        volume: reader.i32()?,
        rate: reader.i32()?,
        stop: reader.bool()?,
        window: reader.i32()?,
        readable: reader.bool()?,
        wavedata32: [
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
            reader.u32()?,
        ],
        next_update: reader.i32()?,
    };
    let envelope = decode_envelope(reader)?;
    let ch4 = NoiseChannel {
        envelope,
        ratio: reader.i32()?,
        frequency: reader.i32()?,
        power: reader.bool()?,
        stop: reader.bool()?,
        length: reader.i32()?,
        lfsr: reader.u32()?,
        n_samples: reader.i32()?,
        samples: reader.i32()?,
        last_event: reader.u32()?,
        sample: reader.i8()?,
    };
    let volume_right = reader.u8()?;
    let volume_left = reader.u8()?;
    let mut flags = [false; 12];
    for flag in &mut flags {
        *flag = reader.bool()?;
    }
    let frame = reader.i32()?;
    let skip_frame = reader.bool()?;
    let sample_interval = reader.i32()?;
    let last_sample = reader.i32()?;
    let sample_index = reader.i32()?;
    let cap_left = reader.i32()?;
    let cap_right = reader.i32()?;
    let mut current_samples =
        [gb_audio::StereoSample { left: 0, right: 0 }; gb_audio::GB_MAX_SAMPLES];
    for sample in &mut current_samples {
        sample.left = reader.i16()?;
        sample.right = reader.i16()?;
    }
    let enable = reader.bool()?;
    let samples = reader.u64()? as usize;
    let mut force_disable_ch = [false; 4];
    for flag in &mut force_disable_ch {
        *flag = reader.bool()?;
    }
    let master_volume = reader.i32()?;
    let style = match reader.u8()? {
        0 => AudioStyle::Dmg,
        1 => AudioStyle::Cgb,
        2 => AudioStyle::Agb,
        3 => AudioStyle::Gba,
        _ => return None,
    };
    let timing_factor = reader.i32()?;
    let mut audio = Audio::new(samples, style);
    audio.ch1 = ch1;
    audio.ch2 = ch2;
    audio.ch3 = ch3;
    audio.ch4 = ch4;
    audio.volume_right = volume_right;
    audio.volume_left = volume_left;
    audio.ch1_right = flags[0];
    audio.ch2_right = flags[1];
    audio.ch3_right = flags[2];
    audio.ch4_right = flags[3];
    audio.ch1_left = flags[4];
    audio.ch2_left = flags[5];
    audio.ch3_left = flags[6];
    audio.ch4_left = flags[7];
    audio.playing_ch1 = flags[8];
    audio.playing_ch2 = flags[9];
    audio.playing_ch3 = flags[10];
    audio.playing_ch4 = flags[11];
    audio.frame = frame;
    audio.skip_frame = skip_frame;
    audio.sample_interval = sample_interval;
    audio.last_sample = last_sample;
    audio.sample_index = sample_index;
    audio.cap_left = cap_left;
    audio.cap_right = cap_right;
    audio.current_samples = current_samples;
    audio.enable = enable;
    audio.samples = samples;
    audio.force_disable_ch = force_disable_ch;
    audio.master_volume = master_volume;
    audio.style = style;
    audio.timing_factor = timing_factor;
    Some(audio)
}

fn decode_video(reader: &mut Reader<'_>) -> Option<Vid> {
    let x = reader.i16()?;
    let ly = reader.i16()?;
    let frame_counter = reader.u32()?;
    let dot_clock = reader.i32()?;
    let vram_current_bank = reader.u8()?;
    let bcp_increment = reader.bool()?;
    let ocp_increment = reader.bool()?;
    let mode = reader.u8()?;
    let not_mode_event_scheduled = reader.bool()?;
    let not_frame_event_scheduled = reader.bool()?;
    let bcp_index = reader.u16()?;
    let ocp_index = reader.u16()?;
    let mut palette = [0; 64];
    for entry in &mut palette {
        *entry = reader.u16()?;
    }
    let serialized = SerializedVideo {
        x,
        ly,
        frame_counter,
        dot_clock,
        vram_current_bank,
        bcp_increment,
        ocp_increment,
        mode,
        not_mode_event_scheduled,
        not_frame_event_scheduled,
        bcp_index,
        ocp_index,
        palette,
        next_mode: reader.u32()?,
        next_frame: reader.u32()?,
    };
    let master_cycles = reader.i32()?;
    let stat = reader.u8()?;
    let frameskip = reader.i32()?;
    let frameskip_counter = reader.i32()?;
    let mut dmg_palette = [0; 12];
    for entry in &mut dmg_palette {
        *entry = reader.u16()?;
    }
    let sgb_borders = reader.bool()?;
    let sgb_command_header = reader.u8()?;
    let sgb_buffer_index = reader.i32()?;
    let sgb_packet_buffer = reader.bytes()?.try_into().ok()?;
    let sgb = decode_sgb(reader)?;
    Some(Vid {
        serialized,
        stat,
        frameskip,
        frameskip_counter,
        dmg_palette,
        palette,
        sgb_borders,
        sgb_command_header,
        sgb_buffer_index,
        sgb_packet_buffer,
        sgb,
        master_cycles,
    })
}

fn decode_sgb(reader: &mut Reader<'_>) -> Option<SgbMemory> {
    let mut blocks = [None, None, None, None, None];
    for block in &mut blocks {
        if reader.bool()? {
            *block = Some(reader.bytes()?);
        }
    }
    let [char_ram, map_ram, pal_ram, attribute_files, attributes] = blocks;
    Some(SgbMemory {
        char_ram,
        map_ram,
        pal_ram,
        attribute_files,
        attributes,
        render_mode: reader.i32()?,
    })
}

fn decode_sio(reader: &mut Reader<'_>) -> Option<SioData> {
    Some(SioData {
        period: reader.i32()?,
        remaining_bits: reader.i32()?,
        pending_sb: reader.u8()?,
        next_event: reader.i32()?,
        master_cycles: reader.i32()?,
        event_when: reader.i32()?,
        event_scheduled: reader.bool()?,
    })
}

/* ---- byte cursor ---- */

struct Writer {
    data: Vec<u8>,
}

impl Writer {
    fn new() -> Self {
        Self {
            data: Vec::with_capacity(STATE_SIZE / 4),
        }
    }

    fn into_inner(self) -> Vec<u8> {
        self.data
    }

    fn u8(&mut self, value: u8) {
        self.data.push(value);
    }

    fn i8(&mut self, value: i8) {
        self.data.push(value as u8);
    }

    fn bool(&mut self, value: bool) {
        self.data.push(u8::from(value));
    }

    fn u16(&mut self, value: u16) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn i16(&mut self, value: i16) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.data.extend_from_slice(&value.to_le_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.u32(value.len() as u32);
        self.data.extend_from_slice(value);
    }

    fn opt_i32(&mut self, value: Option<i32>) {
        match value {
            Some(value) => {
                self.bool(true);
                self.i32(value);
            }
            None => self.bool(false),
        }
    }

    fn opt_usize(&mut self, value: Option<usize>) {
        match value {
            Some(value) => {
                self.bool(true);
                self.u64(value as u64);
            }
            None => self.bool(false),
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        if data.len() > STATE_SIZE {
            return None;
        }
        Some(Self { data, position: 0 })
    }

    fn finish(&self) -> Result<(), ()> {
        if self.position == self.data.len() {
            Ok(())
        } else {
            Err(())
        }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let slice = self.data.get(self.position..end)?;
        self.position = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    fn i8(&mut self) -> Option<i8> {
        self.u8().map(|value| value as i8)
    }

    fn bool(&mut self) -> Option<bool> {
        self.u8().map(|value| value != 0)
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn i16(&mut self) -> Option<i16> {
        self.u16().map(|value| value as i16)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i32(&mut self) -> Option<i32> {
        self.u32().map(|value| value as i32)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|bytes| {
            u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])
        })
    }

    fn i64(&mut self) -> Option<i64> {
        self.u64().map(|value| value as i64)
    }

    fn bytes(&mut self) -> Option<Vec<u8>> {
        let len = self.u32()? as usize;
        Some(self.take(len)?.to_vec())
    }

    fn opt_i32(&mut self) -> Option<Option<i32>> {
        if self.bool()? {
            Some(Some(self.i32()?))
        } else {
            Some(None)
        }
    }

    fn opt_usize(&mut self) -> Option<Option<usize>> {
        if self.bool()? {
            Some(Some(self.u64()? as usize))
        } else {
            Some(None)
        }
    }
}
