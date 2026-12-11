//! The ARM core's memory callback table (`struct ARMMemory`) over the ported GBA bus.
//!
//! `gba-memory` owns the data path (`GBALoad32`/`GBAStore16`/…), the waitstate tables and the
//! region bookkeeping, but C's instruction fetch goes through the raw `activeRegion` pointer
//! (`LOAD_32(cpu->memory.activeRegion, address & activeMask)`), which the safe port resolves
//! against the host buffers and the bus's `memory.activeRegion`. [`BusMemory`] is the single
//! place that resolves it: the board's reset pipeline and the executing CPU both fetch through
//! the bus instead of reading the region buffers themselves.
//!
//! A [`BusMemory`] borrows the machine for the duration of one callback, so it never needs a
//! back-pointer and the crate keeps its `#![forbid(unsafe_code)]`.

use arm_core::{AccessSource, ExecutionMode, LsmDirection, Memory as ArmMemory};

use crate::board::{GBA_REGION_BIOS, GbaSystem, read_u16, read_u32};

/// Converts the bus's `enum mMemoryAccessSource`.
const fn access_source(source: gba_memory::AccessSource) -> AccessSource {
    match source {
        gba_memory::AccessSource::Unknown => AccessSource::Unknown,
        gba_memory::AccessSource::Program => AccessSource::Program,
        gba_memory::AccessSource::Dma => AccessSource::Dma,
        gba_memory::AccessSource::System => AccessSource::System,
        gba_memory::AccessSource::Decompress => AccessSource::Decompress,
        gba_memory::AccessSource::Copy => AccessSource::Copy,
    }
}

/// Converts the ARM core's `enum mMemoryAccessSource`.
const fn bus_access_source(source: AccessSource) -> gba_memory::AccessSource {
    match source {
        AccessSource::Unknown => gba_memory::AccessSource::Unknown,
        AccessSource::Program => gba_memory::AccessSource::Program,
        AccessSource::Dma => gba_memory::AccessSource::Dma,
        AccessSource::System => gba_memory::AccessSource::System,
        AccessSource::Decompress => gba_memory::AccessSource::Decompress,
        AccessSource::Copy => gba_memory::AccessSource::Copy,
    }
}

/// The `struct ARMMemory` callbacks of the ported GBA bus.
pub struct BusMemory<'a> {
    system: &'a mut GbaSystem,
}

impl<'a> BusMemory<'a> {
    /// Binds the ARM callbacks to `system` for the duration of a callback.
    #[must_use]
    pub fn new(system: &'a mut GbaSystem) -> Self {
        Self { system }
    }

    /// `load32`.
    pub fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load32(address, cycles)
    }

    /// `load16`.
    pub fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load16(address, cycles)
    }

    /// `load8`.
    pub fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.system.memory_mut().load8(address, cycles)
    }

    /// `store32`.
    pub fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.system.memory_mut().store32(address, value, cycles);
    }

    /// `store16`.
    pub fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.system.memory_mut().store16(address, value, cycles);
    }

    /// `store8`.
    pub fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.system.memory_mut().store8(address, value, cycles);
    }

    /// `loadMultiple`; the loaded registers are written into the board's CPU frame, as
    /// `GBALoadMultiple` writes `cpu->gprs`.
    pub fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.system.memory_mut().load_multiple(
            base_address,
            mask as u32,
            gba_memory::LsmDirection(direction as u32),
            cycles,
        )
    }

    /// `storeMultiple`, returning the adjusted base address the way `GBAStoreMultiple` does.
    pub fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        self.system.memory_mut().store_multiple(
            base_address,
            mask as u32,
            gba_memory::LsmDirection(direction as u32),
            cycles,
        )
    }

    /// `cpu->memory.activeMask`.
    #[must_use]
    pub fn active_mask(&self) -> u32 {
        self.system.host().active_mask
    }

    /// `cpu->memory.activeSeqCycles32`.
    #[must_use]
    pub fn active_seq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[0] as u32
    }

    /// `cpu->memory.activeSeqCycles16`.
    #[must_use]
    pub fn active_seq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[1] as u32
    }

    /// `cpu->memory.activeNonseqCycles32`.
    #[must_use]
    pub fn active_nonseq_cycles32(&self) -> u32 {
        self.system.host().active_cycles[2] as u32
    }

    /// `cpu->memory.activeNonseqCycles16`.
    #[must_use]
    pub fn active_nonseq_cycles16(&self) -> u32 {
        self.system.host().active_cycles[3] as u32
    }

    /// `GBASetActiveRegion`: re-points the active region, its mask and waitstates, and latches
    /// `memory.biosPrefetch` when the core leaves the BIOS. The host mirrors the region the CPU
    /// fetches from (`cpu->memory.activeRegion`) as well as `memory.activeRegion`.
    pub fn set_active_region(&mut self, address: u32) -> i32 {
        let region = self.system.select_active_region(address);
        self.system.host_mut().fetch_region = region;
        region
    }

    /// `LOAD_32(activeRegion, address)`: the address is already masked by the caller.
    #[must_use]
    pub fn load_active32(&self, address: u32) -> u32 {
        let host = self.system.host();
        let mask = host.active_mask;
        match host.fetch_region {
            GBA_REGION_BIOS => read_u32(&host.bios, address),
            2 => read_u32(&host.wram, address),
            3 => read_u32(&host.iwram, address),
            5 => read_u32(&host.pram, address),
            6 => {
                // C points the active region at `&vram[0x8000]` for the upper 64 KiB mirror.
                let base = if mask & 0x8000 == 0 { 0x8000 } else { 0 };
                read_u32(&host.vram, address.wrapping_add(base))
            }
            7 => read_u32(&host.oam, address),
            8..=13 => read_u32(&host.rom, address),
            _ => 0,
        }
    }

    /// `LOAD_16(activeRegion, address)`: the address is already masked by the caller.
    #[must_use]
    pub fn load_active16(&self, address: u32) -> u32 {
        let host = self.system.host();
        let mask = host.active_mask;
        match host.fetch_region {
            GBA_REGION_BIOS => read_u16(&host.bios, address),
            2 => read_u16(&host.wram, address),
            3 => read_u16(&host.iwram, address),
            5 => read_u16(&host.pram, address),
            6 => {
                let base = if mask & 0x8000 == 0 { 0x8000 } else { 0 };
                read_u16(&host.vram, address.wrapping_add(base))
            }
            7 => read_u16(&host.oam, address),
            8..=13 => read_u16(&host.rom, address),
            _ => 0,
        }
    }

    /// `_ARMSetMode`'s `activeMask` update.
    ///
    /// C reads `cpu->cpsr.t` (the live register) whenever it re-derives the mask. The board's
    /// CPU frame is the bus's view of the core, so the mode is mirrored here as well; without
    /// it a `GBASetActiveRegion` in the same region would clear the Thumb bit again.
    pub fn set_thumb_mode(&mut self, thumb: bool) {
        let host = self.system.host_mut();
        host.cpu.state.execution_mode = if thumb {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        };
        if thumb {
            host.active_mask |= 2;
        } else {
            host.active_mask &= !2;
        }
    }

    /// `GBAMemoryStall`.
    pub fn stall(&mut self, wait: i32) -> i32 {
        self.system.memory_mut().memory_stall(wait)
    }

    /// `cpu->memory.accessSource`.
    #[must_use]
    pub fn access_source(&self) -> AccessSource {
        access_source(self.system.host().access_source)
    }

    /// Replaces `cpu->memory.accessSource`.
    pub fn set_access_source(&mut self, source: AccessSource) {
        self.system.host_mut().access_source = bus_access_source(source);
    }

    /// `memory.activeRegion == GBA_REGION_BIOS`, from the bus's region bookkeeping.
    #[must_use]
    pub fn in_bios(&self) -> bool {
        self.system.memory().active_region() == GBA_REGION_BIOS
    }
}

impl ArmMemory for BusMemory<'_> {
    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        BusMemory::load32(self, address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        BusMemory::load16(self, address, cycles)
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        BusMemory::load8(self, address, cycles)
    }

    fn store32(&mut self, address: u32, value: i32, cycles: Option<&mut i32>) {
        BusMemory::store32(self, address, value as u32, cycles);
    }

    fn store16(&mut self, address: u32, value: i16, cycles: Option<&mut i32>) {
        BusMemory::store16(self, address, value as u16, cycles);
    }

    fn store8(&mut self, address: u32, value: i8, cycles: Option<&mut i32>) {
        BusMemory::store8(self, address, value as u8, cycles);
    }

    fn load_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) -> u32 {
        BusMemory::load_multiple(self, base_address, mask, direction, cycles)
    }

    fn store_multiple(
        &mut self,
        base_address: u32,
        mask: i32,
        direction: LsmDirection,
        cycles: Option<&mut i32>,
    ) {
        let _ = BusMemory::store_multiple(self, base_address, mask, direction, cycles);
    }

    fn active_mask(&self) -> u32 {
        BusMemory::active_mask(self)
    }

    fn active_seq_cycles32(&self) -> u32 {
        BusMemory::active_seq_cycles32(self)
    }

    fn active_seq_cycles16(&self) -> u32 {
        BusMemory::active_seq_cycles16(self)
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        BusMemory::active_nonseq_cycles32(self)
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        BusMemory::active_nonseq_cycles16(self)
    }

    fn set_active_region(&mut self, address: u32) {
        let _ = BusMemory::set_active_region(self, address);
    }

    fn load_active32(&mut self, address: u32) -> u32 {
        BusMemory::load_active32(self, address)
    }

    fn load_active16(&mut self, address: u32) -> u32 {
        BusMemory::load_active16(self, address)
    }

    fn set_thumb_mode(&mut self, thumb: bool) {
        BusMemory::set_thumb_mode(self, thumb);
    }

    fn stall(&mut self, wait: i32) -> i32 {
        BusMemory::stall(self, wait)
    }

    fn access_source(&self) -> AccessSource {
        BusMemory::access_source(self)
    }

    fn set_access_source(&mut self, source: AccessSource) {
        BusMemory::set_access_source(self, source);
    }
}
