//! The emulator seam and the `GBSerialize`/`GBDeserialize` flow.

use crate::state::{
    AudioStyle, CpuFlags, CpuState, DMG_SM83_FREQUENCY, GB_MODEL_CGB, GB_MODEL_SGB, GB_SIZE_OAM,
    GB_VIDEO_HORIZONTAL_PIXELS, GB_VIDEO_VERTICAL_PIXELS, GB_VIDEO_VERTICAL_TOTAL_PIXELS,
    SAVESTATE_MAGIC, SAVESTATE_VERSION, SGB_ATTRIBUTE_BUFFER_SIZE, SM83_CORE_FETCH, Savestate,
    SgbFlags, SgbSource,
};
use std::fmt;

/// `SGB_ATRC_EN << 3 | 1`, the fixed packet the C deserializer feeds the video unit.
const SGB_ATRC_EN_PACKET: [u8; 16] = {
    let mut packet = [0; 16];
    packet[0] = (12 << 3) | 1;
    packet
};

/// The emulator fields `GBSerialize` reads.
///
/// The subsystem hooks correspond one-for-one to the C calls made by `GBSerialize`, in the same
/// order. Each one owns an opaque [`crate::Segment`] (or several) of the state buffer; the
/// top-level serializer does not interpret those bytes.
pub trait GbState {
    /// `gb->romCrc32`.
    fn rom_crc32(&self) -> u32;
    /// `gb->timing.masterCycles`.
    fn master_cycles(&self) -> u32;
    /// `gb->timing.globalCycles`.
    fn global_cycles(&self) -> u64;
    /// The 16 bytes at `rom[0x134]`, the cartridge title, or `None` without a ROM.
    fn cartridge_title(&self) -> Option<[u8; 16]>;
    /// The 16 bytes at `rom[0x34]`, which the legacy title check compares against.
    ///
    /// The C deserializer reads the cartridge header through a wrongly-typed pointer for
    /// savestates up to version 2; hosts must reproduce that window here.
    fn cartridge_title_buggy(&self) -> Option<[u8; 16]>;
    /// `gb->model`, as stored in the state's single model byte.
    fn model(&self) -> u8;
    /// The SM83 registers and event counters.
    fn cpu(&self) -> CpuState;
    /// `gb->cpu->condition`.
    fn condition(&self) -> bool;
    /// `gb->cpu->irqPending`.
    fn irq_pending(&self) -> bool;
    /// `gb->cpu->halted`.
    fn halted(&self) -> bool;
    /// `gb->doubleSpeed != 0`.
    fn double_speed(&self) -> bool;
    /// `mTimingIsScheduled(&gb->timing, &gb->eiPending)`.
    fn ei_pending_scheduled(&self) -> bool;
    /// `gb->eiPending.when - mTimingCurrentTime(&gb->timing)`, wrapping.
    fn ei_pending_delay(&self) -> u32;
    /// `gb->cpuBlocked`.
    fn cpu_blocked(&self) -> bool;
    /// Whether a BIOS is loaded (`gb->biosVf`).
    fn bios_present(&self) -> bool;
    /// Reads `gb->memory.io[GB_REG_BANK]`.
    fn io_bank(&self) -> u8;
    /// The Super Game Boy fields read by `GBSGBSerialize`.
    fn sgb(&self) -> SgbSource<'_>;

    /// `GBMemorySerialize`.
    fn serialize_memory(&self, state: &mut Savestate);
    /// `GBIOSerialize`.
    fn serialize_io(&self, state: &mut Savestate);
    /// `GBVideoSerialize`.
    fn serialize_video(&self, state: &mut Savestate);
    /// `GBTimerSerialize`.
    fn serialize_timer(&self, state: &mut Savestate);
    /// `GBAudioSerialize`.
    fn serialize_audio(&self, state: &mut Savestate);
}

/// The emulator operations `GBDeserialize` performs.
///
/// These methods replace the C calls into the scheduler, the BIOS mapping, the CPU and the
/// subunit deserializers. They are split into small steps because the order of the C flow is
/// observable: the model and audio style are set before the BIOS is unmapped, the I/O page is
/// restored before the BIOS-mapping test, and the SGB block is restored before the CPU's active
/// region is selected.
pub trait RestoreTarget: GbState {
    /// `mTimingClear`.
    fn clear_timing(&mut self);
    /// Loads `timing.masterCycles`.
    fn set_master_cycles(&mut self, value: u32);
    /// Loads `timing.globalCycles`.
    fn set_global_cycles(&mut self, value: u64);
    /// Loads A, F, B, C, D, E, H, L, SP and PC.
    fn set_cpu_registers(&mut self, cpu: &CpuState);
    /// Loads `cpu->index`.
    fn set_cpu_index(&mut self, value: u16);
    /// Loads `cpu->bus`.
    fn set_cpu_bus(&mut self, value: u8);
    /// Loads `cpu->executionState`.
    fn set_cpu_execution_state(&mut self, value: u8);
    /// Applies the condition, IRQ-pending, double-speed, `tMultiplier`, halted and blocked bits.
    fn apply_cpu_flags(&mut self, flags: CpuFlags);
    /// Loads `cpu->cycles`.
    fn set_cpu_cycles(&mut self, value: i32);
    /// Loads `cpu->nextEvent`.
    fn set_cpu_next_event(&mut self, value: i32);
    /// `timing.root = NULL`.
    fn clear_timing_root(&mut self);
    /// `mTimingSchedule(&timing, &eiPending, delay)`.
    fn schedule_ei_pending(&mut self, delay: u32);
    /// `eiPending.when = delay + mTimingCurrentTime(&timing)`.
    fn set_ei_pending_delay(&mut self, delay: u32);
    /// Loads `gb->model`.
    fn set_model(&mut self, model: u8);
    /// Loads `gb->audio.style`.
    fn set_audio_style(&mut self, style: AudioStyle);
    /// Clears `GB_MODEL_SGB` from `gb->model` for a pre-version-2 state.
    fn clear_sgb_model_bit(&mut self);
    /// `GBUnmapBIOS`.
    fn unmap_bios(&mut self);
    /// `GBMemoryDeserialize`.
    fn deserialize_memory(&mut self, state: &Savestate);
    /// `GBVideoDeserialize`.
    fn deserialize_video(&mut self, state: &Savestate);
    /// `GBIODeserialize`.
    fn deserialize_io(&mut self, state: &Savestate);
    /// `GBTimerDeserialize`.
    fn deserialize_timer(&mut self, state: &Savestate);
    /// `GBAudioDeserialize`.
    fn deserialize_audio(&mut self, state: &Savestate);
    /// `GBMapBIOS`.
    fn map_bios(&mut self);
    /// `cpu->memory.setActiveRegion(cpu, cpu->pc)`.
    fn set_active_region(&mut self, pc: u16);
    /// `mTimingInterrupt`.
    fn interrupt_timing(&mut self);

    /// Loads `video.sgbCommandHeader`.
    fn set_sgb_command(&mut self, value: u8);
    /// Loads `gb->sgbBit`.
    fn set_sgb_bits(&mut self, value: u8);
    /// Loads `gb->currentSgbBits`.
    fn set_sgb_current_bits(&mut self, value: u8);
    /// Loads `video.renderer->sgbRenderMode`.
    fn set_sgb_render_mode(&mut self, value: u8);
    /// Loads `video.sgbBufferIndex`.
    fn set_sgb_buffer_index(&mut self, value: u8);
    /// Loads `gb->sgbControllers`.
    fn set_sgb_controllers(&mut self, value: u8);
    /// Loads `gb->sgbCurrentController`.
    fn set_sgb_current_controller(&mut self, value: u8);
    /// Loads `gb->sgbIncrement`.
    fn set_sgb_increment(&mut self, value: bool);
    /// Loads `video.sgbPacketBuffer`.
    fn set_sgb_packet(&mut self, packet: &[u8; 128]);
    /// Loads `gb->sgbPacket`.
    fn set_sgb_in_progress_packet(&mut self, packet: &[u8; 16]);
    /// The renderer's SGB character RAM, allocated on first use like `anonymousMemoryMap`.
    fn sgb_char_ram(&mut self) -> &mut [u8; 0x2000];
    /// The renderer's SGB map RAM, allocated on first use.
    fn sgb_map_ram(&mut self) -> &mut [u8; 0x1000];
    /// The renderer's SGB palette RAM, allocated on first use.
    fn sgb_pal_ram(&mut self) -> &mut [u8; 0x1000];
    /// The renderer's SGB attribute-file RAM, allocated on first use.
    fn sgb_atf_ram(&mut self) -> &mut [u8; 0x1000];
    /// The renderer's SGB attributes, allocated on first use; only 90 bytes are loaded.
    fn sgb_attributes(&mut self) -> &mut [u8; SGB_ATTRIBUTE_BUFFER_SIZE];
    /// `GBVideoWriteSGBPacket` with the fixed `ATRC_EN` packet.
    fn video_write_sgb_packet(&mut self, packet: &[u8; 16]);
}

/// `GBSerialize`: writes the fields `serialize.c` owns and delegates the subunits.
///
/// The state buffer is not cleared first, exactly like the C implementation: fields the
/// serializer does not touch keep their previous contents.
pub fn serialize<H: GbState + ?Sized>(host: &H, state: &mut Savestate) {
    state.set_version_magic(SAVESTATE_MAGIC + SAVESTATE_VERSION);
    state.set_rom_crc32(host.rom_crc32());
    state.set_master_cycles(host.master_cycles());
    state.set_global_cycles(host.global_cycles());

    match host.cartridge_title() {
        Some(title) => state.set_title(&title),
        None => state.set_title(&[0; 16]),
    }

    state.set_model(host.model());

    let cpu = host.cpu();
    state.set_cpu(&cpu);

    let flags = CpuFlags::new(0)
        .with_condition(host.condition())
        .with_irq_pending(host.irq_pending())
        .with_double_speed(host.double_speed())
        .with_ei_pending(host.ei_pending_scheduled())
        .with_halted(host.halted())
        .with_blocked(host.cpu_blocked());
    state.set_cpu_flags(flags);
    state.set_cpu_ei_pending(host.ei_pending_delay());

    host.serialize_memory(state);
    host.serialize_io(state);
    host.serialize_video(state);
    host.serialize_timer(state);
    host.serialize_audio(state);

    if host.model() & GB_MODEL_SGB != 0 {
        sgb_serialize(host, state);
    }
}

/// `GBSGBSerialize`.
fn sgb_serialize<H: GbState + ?Sized>(host: &H, state: &mut Savestate) {
    let sgb = host.sgb();
    state.set_sgb_command(sgb.command);
    state.set_sgb_bits(sgb.bits);

    let flags = SgbFlags::new(0)
        .with_p1_bits(sgb.current_bits)
        .with_render_mode(sgb.render_mode)
        .with_buffer_index(sgb.buffer_index)
        .with_req_controllers(sgb.controllers)
        .with_increment(sgb.increment)
        .with_current_controller(sgb.current_controller);
    state.set_sgb_flags(flags);

    state.set_sgb_packet(sgb.packet);
    state.set_sgb_in_progress_packet(sgb.in_progress_packet);

    if let Some(ram) = sgb.char_ram {
        state.sgb_char_ram_mut().copy_from_slice(ram);
    }
    if let Some(ram) = sgb.map_ram {
        state.sgb_map_ram_mut().copy_from_slice(ram);
    }
    if let Some(ram) = sgb.pal_ram {
        state.sgb_pal_ram_mut().copy_from_slice(ram);
    }
    if let Some(ram) = sgb.atf_ram {
        state.sgb_atf_ram_mut().copy_from_slice(ram);
    }
    if let Some(attributes) = sgb.attributes {
        let saved: &[u8; crate::state::SGB_ATTRIBUTES_SIZE] = attributes[..90]
            .try_into()
            .expect("attributes buffer holds the saved block");
        state.set_sgb_attributes(saved);
    }
}

/// Why `GBDeserialize` refused a savestate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadError {
    /// The version magic is older than [`SAVESTATE_MAGIC`].
    InvalidMagic,
    /// The version magic is newer than [`SAVESTATE_MAGIC`] + [`SAVESTATE_VERSION`].
    TooNew,
    /// The cartridge title does not match the loaded ROM.
    WrongGame,
    /// The state was recorded from the boot ROM with a different BIOS or model.
    IncompatibleBios,
    /// The saved cycle count is negative.
    NegativeCycles,
    /// The saved execution state is not `SM83_CORE_FETCH`.
    InvalidExecutionState,
    /// The saved cycle count is at least one second of SM83 cycles.
    CyclesTooHigh,
    /// The saved horizontal video position is out of range.
    VideoXOutOfRange,
    /// The saved scanline is out of range.
    VideoYOutOfRange,
    /// The scanline is in VBlank but the saved video mode is not VBlank.
    VblankModeMismatch,
    /// The saved DMA destination plus remaining byte count leaves OAM.
    DmaDestinationOutOfRange,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidMagic => "invalid savestate version magic",
            Self::TooNew => "savestate is newer than this build supports",
            Self::WrongGame => "savestate is for a different game",
            Self::IncompatibleBios => "savestate was created with a different BIOS or model",
            Self::NegativeCycles => "savestate has a negative CPU cycle count",
            Self::InvalidExecutionState => "savestate is not at an instruction boundary",
            Self::CyclesTooHigh => "savestate has an impossible CPU cycle count",
            Self::VideoXOutOfRange => "savestate has an out-of-range video position",
            Self::VideoYOutOfRange => "savestate has an out-of-range scanline",
            Self::VblankModeMismatch => "savestate is in VBlank with the wrong video mode",
            Self::DmaDestinationOutOfRange => "savestate has an out-of-range DMA destination",
        };
        f.write_str(message)
    }
}

impl std::error::Error for LoadError {}

/// `GBDeserialize`: validates the state, then restores it.
///
/// Older versions are accepted, as in the C implementation; newer versions are rejected. Nothing
/// is mutated when validation fails.
pub fn deserialize<H: RestoreTarget + ?Sized>(
    host: &mut H,
    state: &Savestate,
) -> Result<(), LoadError> {
    let version = state.version_magic();
    if version > SAVESTATE_MAGIC + SAVESTATE_VERSION {
        return Err(LoadError::TooNew);
    }
    if version < SAVESTATE_MAGIC {
        return Err(LoadError::InvalidMagic);
    }
    let can_sgb = version >= SAVESTATE_MAGIC + 2;

    if let Some(title) = host.cartridge_title()
        && state.title() != title
    {
        // Versions past 2 never had the wrong-pointer title check; earlier ones accept a state
        // whose title matches the bytes at ROM offset 0x34.
        if version > SAVESTATE_MAGIC + 2 || host.cartridge_title_buggy() != Some(state.title()) {
            return Err(LoadError::WrongGame);
        }
    }

    // A differing ROM CRC32 is only a warning in the C implementation.

    let cpu = state.cpu();
    if cpu.cycles < 0 {
        return Err(LoadError::NegativeCycles);
    }
    if cpu.execution_state != SM83_CORE_FETCH {
        return Err(LoadError::InvalidExecutionState);
    }
    if cpu.cycles >= DMG_SM83_FREQUENCY {
        return Err(LoadError::CyclesTooHigh);
    }

    let x = state.video_x();
    if !(-7..=GB_VIDEO_HORIZONTAL_PIXELS).contains(&x) {
        return Err(LoadError::VideoXOutOfRange);
    }
    let ly = state.video_ly();
    if !(0..=GB_VIDEO_VERTICAL_TOTAL_PIXELS).contains(&ly) {
        return Err(LoadError::VideoYOutOfRange);
    }
    let video_flags = state.video_flags();
    if ly >= GB_VIDEO_VERTICAL_PIXELS && video_flags.mode() != 1 {
        return Err(LoadError::VblankModeMismatch);
    }

    let dma_dest = u32::from(state.memory_dma_dest());
    let dma_remaining = u32::from(state.memory_dma_remaining());
    if dma_dest + dma_remaining > u32::from(GB_SIZE_OAM) {
        return Err(LoadError::DmaDestinationOutOfRange);
    }
    // Out-of-range BCP/OCP indices and a differing ROM CRC32 are warnings in the C original.

    let different_bios = !host.bios_present() || host.model() != state.model();
    if state.io_bank() == 0xFF && different_bios {
        return Err(LoadError::IncompatibleBios);
    }

    host.clear_timing();
    host.set_master_cycles(state.master_cycles());
    host.set_global_cycles(state.global_cycles());

    host.set_cpu_registers(&cpu);
    host.set_cpu_index(cpu.index);
    host.set_cpu_bus(cpu.bus);
    host.set_cpu_execution_state(cpu.execution_state);

    let flags = state.cpu_flags();
    host.apply_cpu_flags(flags);
    host.set_cpu_cycles(cpu.cycles);
    host.set_cpu_next_event(cpu.next_event);
    host.clear_timing_root();

    let when = state.cpu_ei_pending();
    if flags.ei_pending() {
        host.schedule_ei_pending(when);
    } else {
        host.set_ei_pending_delay(when);
    }

    let model = state.model();
    host.set_model(model);
    let style = if model < GB_MODEL_CGB {
        AudioStyle::Dmg
    } else {
        AudioStyle::Cgb
    };
    host.set_audio_style(style);
    if !can_sgb {
        host.clear_sgb_model_bit();
    }

    host.unmap_bios();
    host.deserialize_memory(state);
    host.deserialize_video(state);
    host.deserialize_io(state);
    host.deserialize_timer(state);
    host.deserialize_audio(state);

    if host.io_bank() == 0xFF {
        host.map_bios();
    }

    if host.model() & GB_MODEL_SGB != 0 && can_sgb {
        sgb_deserialize(host, state);
    }

    host.set_active_region(cpu.pc);
    host.interrupt_timing();

    Ok(())
}

/// `GBSGBDeserialize`.
fn sgb_deserialize<H: RestoreTarget + ?Sized>(host: &mut H, state: &Savestate) {
    host.set_sgb_command(state.sgb_command());
    host.set_sgb_bits(state.sgb_bits());

    let flags = state.sgb_flags();
    host.set_sgb_current_bits(flags.p1_bits());
    host.set_sgb_render_mode(flags.render_mode());
    host.set_sgb_buffer_index(flags.buffer_index());
    host.set_sgb_controllers(flags.req_controllers());
    host.set_sgb_current_controller(flags.current_controller());
    host.set_sgb_increment(flags.increment());

    // Old versions of mGBA stored the increment bit inside the bit counter.
    let bits = state.sgb_bits();
    if bits > 129 && bits & 2 != 0 {
        host.set_sgb_increment(true);
    }

    host.set_sgb_packet(&state.sgb_packet());
    host.set_sgb_in_progress_packet(&state.sgb_in_progress_packet());

    host.sgb_char_ram().copy_from_slice(state.sgb_char_ram());
    host.sgb_map_ram().copy_from_slice(state.sgb_map_ram());
    host.sgb_pal_ram().copy_from_slice(state.sgb_pal_ram());
    host.sgb_atf_ram().copy_from_slice(state.sgb_atf_ram());
    host.sgb_attributes()[..90].copy_from_slice(&state.sgb_attributes());

    host.video_write_sgb_packet(&SGB_ATRC_EN_PACKET);
}
