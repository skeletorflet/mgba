//! The emulator seam and the `GBASerialize`/`GBADeserialize` flow.

use crate::state::{
    CartridgeInfo, CpuState, GBA_ARM7TDMI_FREQUENCY, GBA_BIOS_CHECKSUM, GBA_SIZE_BIOS,
    GBA_SIZE_ROM0, MiscFlags, SAVESTATE_MAGIC, SAVESTATE_VERSION, Savestate, WORD_SIZE_ARM,
    WORD_SIZE_THUMB,
};

use crate::state::{GBA_REGION_ROM0, GBA_REGION_ROM1, GBA_REGION_ROM2};
use std::fmt;

/// The emulator fields `GBASerialize` reads.
///
/// The subsystem hooks correspond one-for-one to the C calls made by `GBASerialize`, in the same
/// order. Each one owns an opaque [`crate::Segment`] (or several) of the state buffer; the
/// top-level serializer does not interpret those bytes.
pub trait GbaState {
    /// `gba->biosChecksum`.
    fn bios_checksum(&self) -> u32;
    /// `gba->romCrc32`.
    fn rom_crc32(&self) -> u32;
    /// `gba->timing.masterCycles`.
    fn master_cycles(&self) -> u32;
    /// `gba->timing.globalCycles`.
    fn global_cycles(&self) -> u64;
    /// The cartridge header selected by the unlicensed-cart type, or `None` without a ROM.
    ///
    /// `GBASerialize` reads `memory.rom`, or `memory.unl.multi.rom` for a multicart; hosts
    /// should reproduce that selection here.
    fn cartridge(&self) -> Option<CartridgeInfo>;
    /// Size of the loaded ROM, used by `GBADeserialize`'s PC range check.
    fn rom_size(&self) -> u64;
    /// The ARM core registers and prefetch slots.
    fn cpu(&self) -> CpuState;
    /// `gba->memory.biosPrefetch`.
    fn bios_prefetch(&self) -> u32;
    /// `gba->memory.lastPrefetchedPc`.
    fn last_prefetched_pc(&self) -> u32;
    /// `gba->cpu->halted != 0`.
    fn halted(&self) -> bool;
    /// Bit 0 of `gba->memory.io[GBA_REG(POSTFLG)]`.
    fn postflg(&self) -> bool;
    /// `irqEvent.when - mTimingCurrentTime()`, when the IRQ event is scheduled.
    fn pending_irq(&self) -> Option<i32>;
    /// `gba->cpuBlocked`.
    fn cpu_blocked(&self) -> bool;
    /// `gba->keysLast`.
    fn keys_last(&self) -> u16;
    /// `gba->biosStall`.
    fn bios_stall(&self) -> u32;
    /// Whether `gba->memory.matrix.size` is nonzero.
    fn has_matrix(&self) -> bool;

    /// `GBAMemorySerialize`: fills the IWRAM and EWRAM segments.
    fn serialize_memory(&self, state: &mut Savestate);
    /// `GBAIOSerialize`: fills the I/O, timer, DMA, hardware and bus segments.
    fn serialize_io(&self, state: &mut Savestate);
    /// `GBAUnlCartSerialize`: fills the cartridge union and `hw.unlCartFlags`.
    fn serialize_unl_cart(&self, state: &mut Savestate);
    /// `GBAVideoSerialize`: fills the video event fields and palette/OAM/VRAM.
    fn serialize_video(&self, state: &mut Savestate);
    /// `GBAAudioSerialize`: fills the audio, sample and mixer segments.
    fn serialize_audio(&self, state: &mut Savestate);
    /// `GBASavedataSerialize`: fills the savedata segment.
    fn serialize_savedata(&self, state: &mut Savestate);
    /// `GBAMatrixSerialize`: fills the matrix segment.
    fn serialize_matrix(&self, state: &mut Savestate);
}

/// The emulator operations `GBADeserialize` performs.
///
/// These methods replace the C calls into the scheduler, the CPU memory map and the subunit
/// deserializers. They are split into small steps because the order of the C flow is observable:
/// the unlicensed cart is restored before the active region is reset, the prefetch slots are
/// loaded after the region is selected, and the video unit is restored before memory and I/O.
pub trait RestoreTarget: GbaState {
    /// `mTimingClear`.
    fn clear_timing(&mut self);
    /// Loads `timing.masterCycles`.
    fn set_master_cycles(&mut self, value: u32);
    /// Loads `timing.globalCycles`.
    fn set_global_cycles(&mut self, value: u64);
    /// Loads every CPU register and prefetch field from the saved CPU state.
    ///
    /// The PC has already been aligned by the caller, matching `GBADeserialize`.
    fn set_cpu(&mut self, cpu: &CpuState);
    /// Sets the privilege mode from the low five bits of CPSR.
    fn set_privilege_mode(&mut self, mode: u8);
    /// `GBAUnlCartDeserialize`.
    fn deserialize_unl_cart(&mut self, state: &Savestate);
    /// `memory.activeRegion = -1`.
    fn invalidate_active_region(&mut self);
    /// `cpu->memory.setActiveRegion(cpu, pc)`.
    fn set_active_region(&mut self, pc: u32);
    /// Loads `memory.biosPrefetch`.
    fn set_bios_prefetch(&mut self, value: u32);
    /// Loads `memory.lastPrefetchedPc`.
    fn set_last_prefetched_pc(&mut self, value: u32);
    /// Selects ARM or Thumb execution mode from CPSR.T.
    fn set_execution_mode(&mut self, thumb: bool);
    /// Loads the two prefetch slots.
    fn set_prefetch(&mut self, prefetch: [u32; 2]);
    /// `cpu->memory.activeMask`, used by the legacy prefetch reload.
    fn active_mask(&self) -> u32;
    /// Reads a halfword through the active memory region.
    fn read_active16(&self, address: u32) -> u16;
    /// Reads a word through the active memory region.
    fn read_active32(&self, address: u32) -> u32;
    /// Loads `cpu->halted`.
    fn set_halted(&mut self, halted: bool);
    /// Writes bit 1 of the miscellaneous flags to `memory.io[GBA_REG(POSTFLG)]`.
    fn set_postflg(&mut self, postflg: bool);
    /// Schedules the IRQ event `delay` cycles from now.
    fn schedule_irq(&mut self, delay: i32);
    /// Loads `cpuBlocked`.
    fn set_cpu_blocked(&mut self, blocked: bool);
    /// Loads `keysLast`.
    fn set_keys_last(&mut self, keys: u16);
    /// Loads `biosStall`.
    fn set_bios_stall(&mut self, value: u32);
    /// `GBAVideoDeserialize`.
    fn deserialize_video(&mut self, state: &Savestate);
    /// `GBAMemoryDeserialize`.
    fn deserialize_memory(&mut self, state: &Savestate);
    /// `GBAIODeserialize`.
    fn deserialize_io(&mut self, state: &Savestate);
    /// `GBAAudioDeserialize`.
    fn deserialize_audio(&mut self, state: &Savestate);
    /// `GBASavedataDeserialize`.
    fn deserialize_savedata(&mut self, state: &Savestate);
    /// `GBAMatrixDeserialize`.
    fn deserialize_matrix(&mut self, state: &Savestate);
    /// `mTimingInterrupt`.
    fn interrupt_timing(&mut self);
}

/// `GBASerialize`: writes the fields `serialize.c` owns and delegates the subunits.
///
/// The state buffer is not cleared first, exactly like the C implementation: fields the serializer
/// does not touch keep their previous contents.
pub fn serialize<H: GbaState + ?Sized>(host: &H, state: &mut Savestate) {
    state.set_version_magic(SAVESTATE_MAGIC + SAVESTATE_VERSION);
    state.set_bios_checksum(host.bios_checksum());
    state.set_rom_crc32(host.rom_crc32());
    state.set_master_cycles(host.master_cycles());
    state.set_global_cycles(host.global_cycles());

    match host.cartridge() {
        Some(cart) => {
            state.set_id(cart.id);
            state.set_title(&cart.title);
        }
        None => {
            state.set_id(0);
            state.set_title(&[0; 12]);
        }
    }

    let cpu = host.cpu();
    state.set_cpu(&cpu);
    state.set_bios_prefetch(host.bios_prefetch());
    state.set_last_prefetched_pc(host.last_prefetched_pc());

    let mut flags = MiscFlags::new(0)
        .with_halted(host.halted())
        .with_postflg(host.postflg());
    if let Some(delay) = host.pending_irq() {
        flags = flags.with_irq_pending();
        state.set_next_irq(delay.cast_unsigned());
    }
    flags = flags.with_blocked(host.cpu_blocked());
    flags = flags.with_keys(host.keys_last());
    state.set_misc_flags(flags);
    state.set_bios_stall(host.bios_stall());

    host.serialize_memory(state);
    host.serialize_io(state);
    host.serialize_unl_cart(state);
    host.serialize_video(state);
    host.serialize_audio(state);
    host.serialize_savedata(state);
    if host.has_matrix() {
        host.serialize_matrix(state);
    }
}

/// Why `GBADeserialize` refused a savestate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoadError {
    /// The version magic is older than [`SAVESTATE_MAGIC`].
    InvalidMagic,
    /// The version is newer than [`SAVESTATE_MAGIC`] + [`SAVESTATE_VERSION`].
    TooNew,
    /// The saved BIOS checksum conflicts with the running BIOS and the PC points into BIOS.
    BiosChecksum,
    /// The saved game code or title does not match the loaded cartridge.
    WrongGame,
    /// The state contains a game code but no cartridge is loaded.
    NoGameLoaded,
    /// The saved CPU cycle count is negative.
    NegativeCycles,
    /// The saved CPU cycle count is at least one second of ARM7TDMI cycles.
    CyclesTooHigh,
    /// The PC points beyond the loaded ROM.
    RomSizeMismatch,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidMagic => "invalid savestate version magic",
            Self::TooNew => "savestate is newer than this build supports",
            Self::BiosChecksum => "savestate was created with a different BIOS",
            Self::WrongGame => "savestate is for a different game",
            Self::NoGameLoaded => "savestate is for a game, but no game is loaded",
            Self::NegativeCycles => "savestate has a negative CPU cycle count",
            Self::CyclesTooHigh => "savestate has an impossible CPU cycle count",
            Self::RomSizeMismatch => "savestate was created for a differently sized ROM",
        };
        f.write_str(message)
    }
}

impl std::error::Error for LoadError {}

/// `GBADeserialize`: validates the state, then restores it.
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

    let bios_checksum = state.bios_checksum();
    let running_bios = host.bios_checksum();
    if bios_checksum != running_bios {
        let pc = state.cpu().gprs[15].cast_unsigned();
        if (bios_checksum == GBA_BIOS_CHECKSUM || running_bios == GBA_BIOS_CHECKSUM)
            && (0x20..GBA_SIZE_BIOS).contains(&pc)
        {
            return Err(LoadError::BiosChecksum);
        }
    }

    match host.cartridge() {
        Some(cart) => {
            if state.id() != cart.id || state.title() != cart.title {
                return Err(LoadError::WrongGame);
            }
        }
        None => {
            if state.id() != 0 {
                return Err(LoadError::NoGameLoaded);
            }
        }
    }

    // A differing ROM CRC32 is only a warning in the C implementation.

    let cpu = state.cpu();
    if cpu.cycles < 0 {
        return Err(LoadError::NegativeCycles);
    }
    if cpu.cycles >= GBA_ARM7TDMI_FREQUENCY {
        return Err(LoadError::CyclesTooHigh);
    }

    let pc = cpu.gprs[15].cast_unsigned();
    let region = cpu.gprs[15] >> 24;
    if matches!(region, GBA_REGION_ROM0 | GBA_REGION_ROM1 | GBA_REGION_ROM2) {
        let offset = u64::from(pc.wrapping_sub(WORD_SIZE_ARM) & GBA_SIZE_ROM0);
        if offset >= host.rom_size().wrapping_sub(u64::from(WORD_SIZE_ARM)) {
            return Err(LoadError::RomSizeMismatch);
        }
    }

    host.clear_timing();
    host.set_master_cycles(state.master_cycles());
    host.set_global_cycles(state.global_cycles());

    let mut cpu = cpu;
    if cpu.gprs[15] & 1 != 0 {
        cpu.gprs[15] &= !1;
    }
    host.set_cpu(&cpu);
    host.set_privilege_mode(cpu.privilege());

    host.deserialize_unl_cart(state);
    host.invalidate_active_region();
    host.set_active_region(cpu.gprs[15].cast_unsigned());

    let bios_prefetch = state.bios_prefetch();
    if bios_prefetch != 0 {
        host.set_bios_prefetch(bios_prefetch);
    }
    host.set_last_prefetched_pc(state.last_prefetched_pc());

    let prefetch = state.cpu_prefetch();
    let pc = cpu.gprs[15].cast_unsigned();
    let thumb = cpu.thumb();
    host.set_execution_mode(thumb);
    if prefetch[0] != 0 && prefetch[1] != 0 {
        if thumb {
            host.set_prefetch([prefetch[0] & 0xFFFF, prefetch[1] & 0xFFFF]);
        } else {
            host.set_prefetch(prefetch);
        }
    } else {
        let mask = host.active_mask();
        if thumb {
            host.set_prefetch([
                u32::from(host.read_active16(pc.wrapping_sub(WORD_SIZE_THUMB) & mask)),
                u32::from(host.read_active16(pc & mask)),
            ]);
        } else {
            host.set_prefetch([
                host.read_active32(pc.wrapping_sub(WORD_SIZE_ARM) & mask),
                host.read_active32(pc & mask),
            ]);
        }
    }

    let flags = state.misc_flags();
    host.set_halted(flags.halted());
    host.set_postflg(flags.postflg());
    if flags.irq_pending() {
        host.schedule_irq(state.next_irq().cast_signed());
    }
    host.set_cpu_blocked(flags.blocked());
    host.set_keys_last(flags.keys());
    host.set_bios_stall(state.bios_stall());

    host.deserialize_video(state);
    host.deserialize_memory(state);
    host.deserialize_io(state);
    host.deserialize_audio(state);
    host.deserialize_savedata(state);
    if host.has_matrix() {
        host.deserialize_matrix(state);
    }

    host.interrupt_timing();
    Ok(())
}
