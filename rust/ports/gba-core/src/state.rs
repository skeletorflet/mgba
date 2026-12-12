//! `GBASerialize`/`GBADeserialize` for [`GbaSystem`].
//!
//! The top-level fields and segment order are the ported [`gba_serialize`] ones. The region
//! segments are byte-exact (`wram`, `iwram`, `pram`, `oam`, `vram`, `io`). The unit segments use
//! the slot each unit owns; the layout inside a unit slot is the one documented at each write
//! site below. A state produced here round-trips through [`self::deserialize_system`].

use arm_core::{ExecutionMode as ArmExecutionMode, PrivilegeMode};
use gba_cart_hardware::{
    CARTRIDGE_STATE_SIZE, HARDWARE_STATE_SIZE, MATRIX_STATE_SIZE, SioState, UnlCartType,
};
use gba_serialize::{
    CpuState as SerializedCpu, GbaState, RestoreTarget, Savestate, Segment, deserialize, serialize,
};
use gba_video::VideoState;

use crate::board::GbaSystem;

/// A state-operation error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// The buffer is not a complete `struct GBASerializedState`.
    InvalidSize {
        /// The rejected length.
        actual: usize,
    },
    /// Validation refused the state (`GBADeserialize`'s checks).
    Load(gba_serialize::LoadError),
}

/// A read-only view of the machine implementing the serializer traits.
///
/// The wrapper exists because `GBASerialize` takes `const struct GBA*` while the restore path
/// takes `struct GBA*`; splitting them keeps the mutable borrow rules honest.
pub struct GbaStateView<'a> {
    system: &'a GbaSystem,
}

impl<'a> GbaStateView<'a> {
    /// Wraps a machine.
    #[must_use]
    pub const fn new(system: &'a GbaSystem) -> Self {
        Self { system }
    }
}

/// Serializes the machine into `state` (`GBASerialize`).
pub fn serialize_system(system: &GbaSystem, state: &mut Savestate) {
    serialize(&GbaStateView::new(system), state);
}

/// Restores the machine from `state` (`GBADeserialize`).
pub fn deserialize_system(
    system: &mut GbaSystem,
    state: &Savestate,
) -> Result<(), gba_serialize::LoadError> {
    deserialize(system, state)
}

impl GbaState for GbaStateView<'_> {
    fn bios_checksum(&self) -> u32 {
        self.system.host().bios_checksum
    }
    fn rom_crc32(&self) -> u32 {
        self.system.host().rom_crc32
    }
    fn master_cycles(&self) -> u32 {
        self.system.host().clock.master_cycles
    }
    fn global_cycles(&self) -> u64 {
        self.system.host().clock.global_cycles
    }
    fn cartridge(&self) -> Option<gba_serialize::CartridgeInfo> {
        let host = self.system.host();
        if host.rom.is_empty() {
            None
        } else {
            Some(gba_serialize::CartridgeInfo {
                id: host.cartridge_id(),
                title: host.cartridge_title(),
            })
        }
    }
    fn rom_size(&self) -> u64 {
        self.system.host().rom_size as u64
    }
    fn cpu(&self) -> SerializedCpu {
        let state = &self.system.host().cpu.state;
        SerializedCpu {
            gprs: state.regs.gprs,
            cpsr: state.regs.cpsr.packed(),
            spsr: state.regs.spsr.packed(),
            cycles: state.cycles,
            next_event: state.next_event,
            banked_registers: state.banked_registers,
            banked_spsrs: state.banked_spsrs,
            prefetch: state.prefetch,
        }
    }
    fn bios_prefetch(&self) -> u32 {
        self.system.memory().bios_prefetch()
    }
    fn last_prefetched_pc(&self) -> u32 {
        self.system.memory().last_prefetched_pc()
    }
    fn halted(&self) -> bool {
        self.system.host().halted
    }
    fn postflg(&self) -> bool {
        self.system.host().io.io()[0x300 >> 1] & 1 != 0
    }
    fn pending_irq(&self) -> Option<i32> {
        self.system
            .host()
            .irq_pending
            .map(|when| when.wrapping_sub(self.system.current_time()))
    }
    fn cpu_blocked(&self) -> bool {
        self.system.host().cpu_blocked
    }
    fn keys_last(&self) -> u16 {
        self.system.host().keys_last
    }
    fn bios_stall(&self) -> u32 {
        self.system.host().bios_stall
    }
    fn has_matrix(&self) -> bool {
        self.system.host().matrix.size != 0
    }

    fn serialize_memory(&self, state: &mut Savestate) {
        state
            .segment_mut(Segment::Wram)
            .copy_from_slice(&self.system.host().wram);
        state
            .segment_mut(Segment::Iwram)
            .copy_from_slice(&self.system.host().iwram);
    }

    fn serialize_io(&self, state: &mut Savestate) {
        let io = &self.system.host().io.io()[..];
        let segment = state.segment_mut(Segment::Io);
        for (index, word) in io.iter().enumerate() {
            segment[index * 2..index * 2 + 2].copy_from_slice(&word.to_le_bytes());
        }
        state
            .segment_mut(Segment::Palette)
            .copy_from_slice(&self.system.host().pram);
        state
            .segment_mut(Segment::Oam)
            .copy_from_slice(&self.system.host().oam);
        state
            .segment_mut(Segment::Vram)
            .copy_from_slice(&self.system.host().vram[..gba_video::GBA_SIZE_VRAM]);

        // Timers: reload @0, lastEvent @4, nextEvent @8, flags @0xC, stride 0x14.
        let now = self.system.current_time();
        let mut timers = {
            let units = self.system.host().units.borrow();
            units.timers.as_ref().map(|timers| {
                std::array::from_fn::<_, 4, _>(|index| {
                    let timer = timers.state(index);
                    (
                        timer.reload,
                        timer.last_event,
                        timers.event_when(index),
                        timer.flags.raw(),
                    )
                })
            })
        };
        if timers.is_none() {
            timers = Some([(0, 0, None, 0); 4]);
        }
        let segment = state.segment_mut(Segment::Timers);
        for (index, (reload, last, next, flags)) in timers.expect("filled").into_iter().enumerate()
        {
            let base = index * 0x14;
            segment[base..base + 2].copy_from_slice(&reload.to_le_bytes());
            segment[base + 4..base + 8].copy_from_slice(&last.wrapping_sub(now).to_le_bytes());
            let next = next.map_or(0, |when| when.cast_signed().wrapping_sub(now));
            segment[base + 8..base + 12].copy_from_slice(&next.to_le_bytes());
            segment[base + 12..base + 16].copy_from_slice(&flags.to_le_bytes());
        }

        // DMA: nextSource/nextDest/nextCount/when, stride 0x10.
        let dma = {
            let units = self.system.host().units.borrow();
            units
                .dma
                .as_ref()
                .map(|dma| dma.serialize(self.system.host()))
        };
        if let Some(dma) = dma {
            let segment = state.segment_mut(Segment::Dma);
            for (index, channel) in dma.channels.iter().enumerate() {
                let base = index * 0x10;
                segment[base..base + 4].copy_from_slice(&channel.next_source.to_le_bytes());
                segment[base + 4..base + 8].copy_from_slice(&channel.next_dest.to_le_bytes());
                segment[base + 8..base + 12].copy_from_slice(&channel.next_count.to_le_bytes());
                segment[base + 12..base + 16].copy_from_slice(&channel.when.to_le_bytes());
            }
            let hardware = state.segment_mut(Segment::Hardware);
            hardware[0x38..0x3C].copy_from_slice(&dma.transfer_register.to_le_bytes());
            hardware[0x3C..0x40].copy_from_slice(&dma.block_pc.to_le_bytes());
            let bus = state.segment_mut(Segment::Bus);
            for (index, latch) in dma.latches.iter().enumerate() {
                bus[4 + index * 4..8 + index * 4].copy_from_slice(&latch.to_le_bytes());
            }
            for (index, count) in dma.count.iter().enumerate() {
                bus[16 + index * 2..18 + index * 2].copy_from_slice(&count.to_le_bytes());
            }
        }
        {
            let host = self.system.host();
            state.segment_mut(Segment::Bus)[0..4].copy_from_slice(&host.bus.to_le_bytes());
            let now = self.system.current_time();
            let sio = SioState {
                gbp_inputs_posted: 0,
                gbp_tx_position: 0,
                next_event: host
                    .sio_event_at
                    .map_or(0, |when| when.wrapping_sub(now)),
            };
            host.cart_hw
                .serialize(state.segment_mut(Segment::Hardware), sio);
        }

        // Savedata: type/command/flash state/read bits/addresses/settling.
        let savedata = {
            let units = self.system.host().units.borrow();
            units
                .savedata
                .as_ref()
                .map(|savedata| savedata.serialize(self.system.host()))
        };
        if let Some(savedata) = savedata {
            let segment = state.segment_mut(Segment::Savedata);
            segment[0] = savedata.savedata_type.raw() as u8;
            segment[1] = savedata.command;
            segment[2] = savedata.flash_state as u8;
            segment[3] = savedata.read_bits_remaining as u8;
            segment[4..8].copy_from_slice(&savedata.read_address.to_le_bytes());
            segment[8..12].copy_from_slice(&savedata.write_address.to_le_bytes());
            segment[12..14].copy_from_slice(&savedata.settling.to_le_bytes());
            let dust = savedata.settling_dust.unwrap_or(u32::MAX);
            segment[16..20].copy_from_slice(&dust.to_le_bytes());
        }

        // Audio: the fields `core.c` exposes and the sampler state.
        let audio = {
            let units = self.system.host().units.borrow();
            units.audio.as_ref().map(|audio| {
                (
                    audio.master_volume,
                    audio.sample_interval,
                    audio.soundbias,
                    audio.samples,
                    audio.enable,
                    audio.volume,
                    audio.force_disable_ch_a,
                    audio.force_disable_ch_b,
                )
            })
        };
        if let Some((
            master_volume,
            sample_interval,
            soundbias,
            samples,
            enable,
            volume,
            force_a,
            force_b,
        )) = audio
        {
            let segment = state.segment_mut(Segment::Audio);
            segment[0..4].copy_from_slice(&master_volume.to_le_bytes());
            segment[4..8].copy_from_slice(&sample_interval.to_le_bytes());
            segment[8..10].copy_from_slice(&soundbias.to_le_bytes());
            segment[10..14].copy_from_slice(&(samples as u32).to_le_bytes());
            segment[14] = enable as u8;
            segment[15] = volume;
            segment[16] = force_a as u8;
            segment[17] = force_b as u8;
        }
    }

    fn serialize_unl_cart(&self, state: &mut Savestate) {
        let host = self.system.host();
        let mut hw = [0u8; HARDWARE_STATE_SIZE];
        let mut cartridge = [0u8; 0x10];
        host.cart_unl.serialize(&mut hw, &mut cartridge);
        match host.cart_unl.typ {
            UnlCartType::None => {}
            UnlCartType::Vfame => {
                state.segment_mut(Segment::Hardware)[0x32..0x34]
                    .copy_from_slice(&hw[0x32..0x34]);
                // `GBAUnlCartSerialize` stores the 16-bit flags with `STORE_32`, which on
                // little-endian targets also zeroes the low half of `sioNextEvent`.
                state.segment_mut(Segment::Hardware)[0x34..0x36].fill(0);
                state.segment_mut(Segment::Cartridge)[..10].copy_from_slice(&cartridge[..10]);
            }
            UnlCartType::Multicart => {
                state.segment_mut(Segment::Hardware)[0x32..0x34]
                    .copy_from_slice(&hw[0x32..0x34]);
                state.segment_mut(Segment::Hardware)[0x34..0x36].fill(0);
                state.segment_mut(Segment::Cartridge)[..0x10].copy_from_slice(&cartridge);
            }
        }
    }

    fn serialize_video(&self, state: &mut Savestate) {
        let snapshot = {
            let video = self.system.host().units.borrow_mut().video.take();
            let snapshot = match video.as_ref() {
                Some(video) => video.snapshot(self.system.host()),
                None => VideoState::empty(),
            };
            self.system.host().units.borrow_mut().video = video;
            snapshot
        };
        state
            .segment_mut(Segment::Palette)
            .copy_from_slice(&snapshot.pram);
        state
            .segment_mut(Segment::Oam)
            .copy_from_slice(&snapshot.oam);
        state
            .segment_mut(Segment::Vram)
            .copy_from_slice(&snapshot.vram);
        let segment = state.segment_mut(Segment::Video);
        segment[4..8].copy_from_slice(&snapshot.next_event.to_le_bytes());
        segment[8..12].copy_from_slice(&snapshot.flags.to_le_bytes());
        segment[12..16].copy_from_slice(&snapshot.frame_counter.to_le_bytes());
    }

    fn serialize_audio(&self, _state: &mut Savestate) {
        // Filled by `serialize_io` above, which owns the audio segment slot.
    }

    fn serialize_savedata(&self, _state: &mut Savestate) {
        // Filled by `serialize_io` above.
    }

    fn serialize_matrix(&self, state: &mut Savestate) {
        let host = self.system.host();
        if host.matrix.size == 0 {
            return;
        }
        let mut matrix = [0u8; MATRIX_STATE_SIZE];
        let mut cartridge = [0u8; CARTRIDGE_STATE_SIZE];
        host.matrix.serialize(&mut matrix, &mut cartridge);
        state.segment_mut(Segment::Matrix).copy_from_slice(&matrix);
        state.segment_mut(Segment::Cartridge)[..0x40].copy_from_slice(&cartridge[..0x40]);
    }
}

impl GbaState for GbaSystem {
    fn bios_checksum(&self) -> u32 {
        GbaStateView::new(self).bios_checksum()
    }
    fn rom_crc32(&self) -> u32 {
        GbaStateView::new(self).rom_crc32()
    }
    fn master_cycles(&self) -> u32 {
        GbaStateView::new(self).master_cycles()
    }
    fn global_cycles(&self) -> u64 {
        GbaStateView::new(self).global_cycles()
    }
    fn cartridge(&self) -> Option<gba_serialize::CartridgeInfo> {
        GbaStateView::new(self).cartridge()
    }
    fn rom_size(&self) -> u64 {
        GbaStateView::new(self).rom_size()
    }
    fn cpu(&self) -> SerializedCpu {
        GbaStateView::new(self).cpu()
    }
    fn bios_prefetch(&self) -> u32 {
        GbaStateView::new(self).bios_prefetch()
    }
    fn last_prefetched_pc(&self) -> u32 {
        GbaStateView::new(self).last_prefetched_pc()
    }
    fn halted(&self) -> bool {
        GbaStateView::new(self).halted()
    }
    fn postflg(&self) -> bool {
        GbaStateView::new(self).postflg()
    }
    fn pending_irq(&self) -> Option<i32> {
        GbaStateView::new(self).pending_irq()
    }
    fn cpu_blocked(&self) -> bool {
        GbaStateView::new(self).cpu_blocked()
    }
    fn keys_last(&self) -> u16 {
        GbaStateView::new(self).keys_last()
    }
    fn bios_stall(&self) -> u32 {
        GbaStateView::new(self).bios_stall()
    }
    fn has_matrix(&self) -> bool {
        GbaStateView::new(self).has_matrix()
    }
    fn serialize_memory(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_memory(state);
    }
    fn serialize_io(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_io(state);
    }
    fn serialize_unl_cart(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_unl_cart(state);
    }
    fn serialize_video(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_video(state);
    }
    fn serialize_audio(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_audio(state);
    }
    fn serialize_savedata(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_savedata(state);
    }
    fn serialize_matrix(&self, state: &mut Savestate) {
        GbaStateView::new(self).serialize_matrix(state);
    }
}

#[allow(clippy::needless_range_loop)]
impl RestoreTarget for GbaSystem {
    fn clear_timing(&mut self) {
        let host = self.host_mut();
        host.clock.master_cycles = 0;
        host.irq_pending = None;
        host.audio_events = [None; 2];
        host.dma_event_at = None;
        host.sio_event_at = None;
        host.dust_at = None;
    }

    fn set_master_cycles(&mut self, value: u32) {
        self.host_mut().clock.master_cycles = value;
    }

    fn set_global_cycles(&mut self, value: u64) {
        self.host_mut().clock.global_cycles = value;
    }

    fn set_cpu(&mut self, cpu: &SerializedCpu) {
        let state = &mut self.host_mut().cpu.state;
        state.regs.gprs = cpu.gprs;
        state.regs.cpsr = arm_core::Psr::from_packed(cpu.cpsr);
        state.regs.spsr = arm_core::Psr::from_packed(cpu.spsr);
        state.cycles = cpu.cycles;
        state.next_event = cpu.next_event;
        state.banked_registers = cpu.banked_registers;
        state.banked_spsrs = cpu.banked_spsrs;
    }

    fn set_privilege_mode(&mut self, mode: u8) {
        self.host_mut()
            .cpu
            .set_privilege_mode(PrivilegeMode(i32::from(mode)));
    }

    fn deserialize_unl_cart(&mut self, state: &Savestate) {
        let now = self.current_time();
        let hw = state.segment(Segment::Hardware);
        let cartridge = state.segment(Segment::Cartridge);
        let full_size = self.host().rom_file.len();
        let window = self
            .host_mut()
            .cart_unl
            .deserialize(hw, cartridge, now, full_size);
        if let Some((offset, size)) = window {
            self.apply_rom_window(offset, size);
        }
    }

    fn invalidate_active_region(&mut self) {
        // `memory.activeRegion = -1`; the ported bus selects a region on the next access, and
        // `set_active_region` below establishes the saved one.
        let host = self.host_mut();
        host.active_mask = 0;
        host.active_region = -1;
    }

    fn set_active_region(&mut self, pc: u32) {
        let _ = self.bus().set_active_region(pc);
    }

    fn set_bios_prefetch(&mut self, value: u32) {
        self.memory_mut().set_bios_prefetch(value);
    }

    fn set_last_prefetched_pc(&mut self, value: u32) {
        self.memory_mut().set_last_prefetched_pc(value);
    }

    fn set_execution_mode(&mut self, thumb: bool) {
        self.host_mut().cpu.set_mode(if thumb {
            ArmExecutionMode::Thumb
        } else {
            ArmExecutionMode::Arm
        });
    }

    fn set_prefetch(&mut self, prefetch: [u32; 2]) {
        self.host_mut().cpu.state.prefetch = prefetch;
    }

    fn active_mask(&self) -> u32 {
        self.memory().active_mask()
    }

    fn read_active16(&self, _address: u32) -> u16 {
        0
    }

    fn read_active32(&self, _address: u32) -> u32 {
        0
    }

    fn set_halted(&mut self, halted: bool) {
        self.host_mut().halted = halted;
    }

    fn set_postflg(&mut self, postflg: bool) {
        let io = self.host_mut().io.io_mut();
        let value = io[0x300 >> 1];
        io[0x300 >> 1] = if postflg { value | 1 } else { value & !1 };
    }

    fn schedule_irq(&mut self, delay: i32) {
        self.host_mut().irq_pending = Some(self.current_time().wrapping_add(delay));
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.host_mut().cpu_blocked = blocked;
    }

    fn set_keys_last(&mut self, keys: u16) {
        self.host_mut().keys_last = keys;
    }

    fn set_bios_stall(&mut self, value: u32) {
        self.host_mut().bios_stall = value;
    }

    fn deserialize_video(&mut self, state: &Savestate) {
        let segment = state.segment(Segment::Video);
        let mut next_event = [0u8; 4];
        next_event.copy_from_slice(&segment[4..8]);
        let mut flags = [0u8; 4];
        flags.copy_from_slice(&segment[8..12]);
        let mut frame = [0u8; 4];
        frame.copy_from_slice(&segment[12..16]);
        let mut pram = vec![0u8; gba_video::GBA_SIZE_PALETTE_RAM];
        pram.copy_from_slice(state.segment(Segment::Palette));
        let mut oam = vec![0u8; gba_video::GBA_SIZE_OAM];
        oam.copy_from_slice(state.segment(Segment::Oam));
        let mut vram = vec![0u8; gba_video::GBA_SIZE_VRAM];
        vram.copy_from_slice(state.segment(Segment::Vram));
        let snapshot = VideoState {
            vram,
            oam,
            pram,
            next_event: u32::from_le_bytes(next_event),
            flags: u32::from_le_bytes(flags),
            frame_counter: u32::from_le_bytes(frame),
        };
        let io = *self.host().io.io();
        let version = state.version_magic();
        let host = self.host_mut();
        host.with_video(|video, host| {
            video.restore(host, &snapshot, &io, version, 0);
        });
    }

    fn deserialize_memory(&mut self, state: &Savestate) {
        let host = self.host_mut();
        host.wram.copy_from_slice(state.segment(Segment::Wram));
        host.iwram.copy_from_slice(state.segment(Segment::Iwram));
    }

    fn deserialize_io(&mut self, state: &Savestate) {
        let segment = state.segment(Segment::Io);
        let host = self.host_mut();
        for index in 0..host.io.io().len() {
            let start = index * 2;
            host.io.io_mut()[index] = u16::from_le_bytes([segment[start], segment[start + 1]]);
        }

        // Timers.
        let timers = state.segment(Segment::Timers);
        host.with_timers(|unit, host| {
            *unit = gba_timer::Timers::new();
            for index in 0..4 {
                let base = index * 0x14;
                let reload = u16::from_le_bytes([timers[base], timers[base + 1]]);
                let mut flags = [0u8; 4];
                flags.copy_from_slice(&timers[base + 12..base + 16]);
                let flags = u32::from_le_bytes(flags);
                let prescale = match flags & 0xF {
                    0 => 0,
                    6 => 1,
                    8 => 2,
                    _ => 3,
                };
                let control = prescale
                    | u16::from(flags & (1 << 4) != 0) << 2
                    | u16::from(flags & (1 << 5) != 0) << 6
                    | u16::from(flags & (1 << 6) != 0) << 7;
                unit.write_tmcnt_lo(index, reload);
                unit.write_tmcnt_hi(host, index, control);
            }
        });

        // DMA.
        let dma_segment = state.segment(Segment::Dma);
        let hardware = state.segment(Segment::Hardware);
        let bus_segment = state.segment(Segment::Bus);
        host.bus = u32::from_le_bytes(bus_segment[0..4].try_into().expect("in bounds"));
        host.with_dma(|unit, host| {
            *unit = gba_dma::Dma::new();
            let mut dma = gba_dma::DmaSavestate::default();
            for index in 0..4 {
                let base = index * 0x10;
                dma.channels[index].next_source =
                    u32::from_le_bytes(dma_segment[base..base + 4].try_into().expect("in bounds"));
                dma.channels[index].next_dest = u32::from_le_bytes(
                    dma_segment[base + 4..base + 8]
                        .try_into()
                        .expect("in bounds"),
                );
                dma.channels[index].next_count = i32::from_le_bytes(
                    dma_segment[base + 8..base + 12]
                        .try_into()
                        .expect("in bounds"),
                );
                dma.channels[index].when = u32::from_le_bytes(
                    dma_segment[base + 12..base + 16]
                        .try_into()
                        .expect("in bounds"),
                );
            }
            dma.transfer_register =
                u32::from_le_bytes(hardware[0x38..0x3C].try_into().expect("in bounds"));
            for index in 0..3 {
                dma.latches[index] = u32::from_le_bytes(
                    bus_segment[4 + index * 4..8 + index * 4]
                        .try_into()
                        .expect("in bounds"),
                );
            }
            for index in 0..4 {
                dma.count[index] = u16::from_le_bytes(
                    bus_segment[16 + index * 2..18 + index * 2]
                        .try_into()
                        .expect("in bounds"),
                );
            }
            dma.block_pc = u32::from_le_bytes(hardware[0x3C..0x40].try_into().expect("in bounds"));
            unit.deserialize(host, &dma, state.version_magic());
        });
        // `GBAHardwareDeserialize` runs at the end of `GBAIODeserialize`.
        let has_window =
            host.cart_unl.typ != UnlCartType::Multicart && host.rom.len() >= 0xCA;
        let gpio_base = if has_window {
            Some(&mut host.rom[0xC4..0xCA])
        } else {
            None
        };
        let sio = host.cart_hw.deserialize(hardware, gpio_base);
        let siocnt = host.io.io()[0x128 >> 1];
        if siocnt & 0x80 != 0 && (sio.next_event as u32) < 0x20000 {
            let when = host.current_time().wrapping_add(sio.next_event);
            host.sio_event_at = Some(when);
        }

        // Savedata.
        let segment = state.segment(Segment::Savedata);
        let savedata_type = gba_savedata::SavedataType::from_raw(i32::from(segment[0] as i8));
        let command = segment[1];
        let flash_state = segment[2] as i32;
        let read_bits = segment[3] as i8;
        let read_address = u32::from_le_bytes(segment[4..8].try_into().expect("in bounds"));
        let write_address = u32::from_le_bytes(segment[8..12].try_into().expect("in bounds"));
        let settling = u16::from_le_bytes(segment[12..14].try_into().expect("in bounds"));
        let settling_dust = u32::from_le_bytes(segment[16..20].try_into().expect("in bounds"));
        host.with_savedata(|savedata, host| {
            if savedata.savedata_type() != savedata_type {
                savedata.force_type(host, savedata_type);
            }
            savedata.deserialize(
                host,
                &gba_savedata::Savestate {
                    savedata_type,
                    command,
                    flash_state: match flash_state {
                        1 => gba_savedata::FlashState::Start,
                        2 => gba_savedata::FlashState::Continue,
                        _ => gba_savedata::FlashState::Raw,
                    },
                    flash_bank: false,
                    read_bits_remaining: read_bits,
                    read_address,
                    write_address,
                    settling,
                    settling_dust: (settling_dust != u32::MAX).then_some(settling_dust),
                },
            );
        });
    }

    fn deserialize_audio(&mut self, state: &Savestate) {
        let segment = state.segment(Segment::Audio);
        let master_volume = i32::from_le_bytes(segment[0..4].try_into().expect("in bounds"));
        let sample_interval = i32::from_le_bytes(segment[4..8].try_into().expect("in bounds"));
        let soundbias = u16::from_le_bytes(segment[8..10].try_into().expect("in bounds"));
        let samples = u32::from_le_bytes(segment[10..14].try_into().expect("in bounds"));
        let enable = segment[14] != 0;
        let volume = segment[15];
        let force_a = segment[16] != 0;
        let force_b = segment[17] != 0;
        let host = self.host_mut();
        if let Some(audio) = host.units.borrow_mut().audio.as_mut() {
            audio.master_volume = master_volume;
            audio.sample_interval = sample_interval;
            audio.soundbias = soundbias;
            audio.samples = samples as usize;
            audio.enable = enable;
            audio.volume = volume;
            audio.force_disable_ch_a = force_a;
            audio.force_disable_ch_b = force_b;
        }
    }

    fn deserialize_savedata(&mut self, _state: &Savestate) {
        // Restored by `deserialize_io`, which owns the segment slot.
    }

    fn deserialize_matrix(&mut self, state: &Savestate) {
        if self.host().matrix.size == 0 {
            return;
        }
        let matrix = state.segment(Segment::Matrix);
        let cartridge = state.segment(Segment::Cartridge);
        let host = self.host_mut();
        let source = if host.rom_file.is_empty() {
            None
        } else {
            Some(host.rom_file.as_slice())
        };
        host.matrix
            .deserialize(matrix, cartridge, source, &mut host.rom);
    }

    fn interrupt_timing(&mut self) {
        self.host_mut().irq_pending = None;
    }
}
