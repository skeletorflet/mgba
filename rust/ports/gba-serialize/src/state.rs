//! The serialized GBA state buffer and the fields `src/gba/serialize.c` owns.
//!
//! `struct GBASerializedState` is a flat 0x61000-byte structure whose layout is part of the
//! savestate file format. This module keeps that layout explicit: the bytes the top-level
//! serializer writes are addressed by offset constants, and the regions owned by the memory,
//! video, audio, timer, DMA and cartridge units are exposed as opaque [`Segment`] slices.
//!
//! All integers in a savestate are little endian.

use std::fmt;
use std::ops::Range;

/// Size of `struct GBASerializedState`, in bytes.
pub const STATE_SIZE: usize = 0x61000;

/// Base of the savestate version field (`GBASavestateMagic`).
pub const SAVESTATE_MAGIC: u32 = 0x0100_0000;
/// Current savestate format version (`GBASavestateVersion`).
pub const SAVESTATE_VERSION: u32 = 0x0000_000B;

/// Official GBA BIOS checksum.
pub const GBA_BIOS_CHECKSUM: u32 = 0xBAAE_187F;
/// BIOS size, in bytes.
pub const GBA_SIZE_BIOS: u32 = 0x4000;
/// Size of the first ROM window, also used as a mask by the ROM-size check.
pub const GBA_SIZE_ROM0: u32 = 0x0200_0000;
/// ARM7TDMI clock, in cycles per second.
pub const GBA_ARM7TDMI_FREQUENCY: i32 = 0x0100_0000;
/// Word size of an ARM instruction.
pub const WORD_SIZE_ARM: u32 = 4;
/// Word size of a Thumb instruction.
pub const WORD_SIZE_THUMB: u32 = 2;

pub(crate) const GBA_REGION_ROM0: i32 = 0x8;
pub(crate) const GBA_REGION_ROM1: i32 = 0xA;
pub(crate) const GBA_REGION_ROM2: i32 = 0xC;

/// Byte offsets of the fields `serialize.c` reads and writes.
pub mod offsets {
    /// `versionMagic`.
    pub const VERSION_MAGIC: usize = 0x000;
    /// `biosChecksum`.
    pub const BIOS_CHECKSUM: usize = 0x004;
    /// `romCrc32`.
    pub const ROM_CRC32: usize = 0x008;
    /// `masterCycles`.
    pub const MASTER_CYCLES: usize = 0x00C;
    /// `title`.
    pub const TITLE: usize = 0x010;
    /// `id`.
    pub const ID: usize = 0x01C;
    /// `cpu.gprs`.
    pub const GPRS: usize = 0x020;
    /// `cpu.cpsr`.
    pub const CPSR: usize = 0x060;
    /// `cpu.spsr`.
    pub const SPSR: usize = 0x064;
    /// `cpu.cycles`.
    pub const CPU_CYCLES: usize = 0x068;
    /// `cpu.nextEvent`.
    pub const CPU_NEXT_EVENT: usize = 0x06C;
    /// `cpu.bankedRegisters`.
    pub const BANKED_REGISTERS: usize = 0x070;
    /// `cpu.bankedSPSRs`.
    pub const BANKED_SPSRS: usize = 0x118;

    /// `audio`.
    pub const AUDIO: usize = 0x130;
    /// `video`.
    pub const VIDEO: usize = 0x1F0;
    /// `timers`.
    pub const TIMERS: usize = 0x200;
    /// `dma`.
    pub const DMA: usize = 0x250;
    /// `hw` plus `dmaTransferRegister`/`dmaBlockPC`.
    pub const HARDWARE: usize = 0x290;
    /// `matrix`.
    pub const MATRIX: usize = 0x2D0;
    /// `savedata`.
    pub const SAVEDATA: usize = 0x2E0;
    /// `biosPrefetch`.
    pub const BIOS_PREFETCH: usize = 0x2F4;
    /// `cpuPrefetch`.
    pub const CPU_PREFETCH: usize = 0x2F8;
    /// `reservedCpu`.
    pub const RESERVED_CPU: usize = 0x300;
    /// `globalCycles`.
    pub const GLOBAL_CYCLES: usize = 0x310;
    /// `lastPrefetchedPc`.
    pub const LAST_PREFETCHED_PC: usize = 0x318;
    /// `miscFlags`.
    pub const MISC_FLAGS: usize = 0x31C;
    /// `nextIrq`.
    pub const NEXT_IRQ: usize = 0x320;
    /// `biosStall`.
    pub const BIOS_STALL: usize = 0x324;
    /// The matrix/multicart/VFame union.
    pub const CARTRIDGE: usize = 0x328;
    /// `samples`.
    pub const SAMPLES: usize = 0x370;
    /// `currentSamples`.
    pub const CURRENT_SAMPLES: usize = 0x390;
    /// `bus` followed by the DMA latches.
    pub const BUS: usize = 0x3D0;
    /// `reserved`.
    pub const RESERVED: usize = 0x3E8;
    /// `io`.
    pub const IO: usize = 0x400;
    /// `pram`.
    pub const PRAM: usize = 0x800;
    /// `oam`.
    pub const OAM: usize = 0xC00;
    /// `vram`.
    pub const VRAM: usize = 0x1000;
    /// `iwram`.
    pub const IWRAM: usize = 0x19000;
    /// `wram`.
    pub const WRAM: usize = 0x21000;
}

/// A region of the savestate owned by one of the GBA subunits rather than by `serialize.c`.
///
/// The top-level serializer treats each one as an opaque byte segment: the corresponding unit's
/// serializer fills it and its deserializer consumes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Segment {
    /// Audio channel, FIFO, mixer and rendered-sample state (`0x130..0x1F0`).
    Audio,
    /// Video event, flags and frame counter (`0x1F0..0x200`).
    Video,
    /// Four timer slots (`0x200..0x250`).
    Timers,
    /// Four DMA channel slots (`0x250..0x290`).
    Dma,
    /// GPIO/RTC/unlicensed state plus the DMA transfer register and block PC (`0x290..0x2D0`).
    Hardware,
    /// Matrix memory mapping command (`0x2D0..0x2E0`).
    Matrix,
    /// Save hardware state (`0x2E0..0x2F4`).
    Savedata,
    /// Cartridge-specific union: matrix mappings, multicart or VFame state (`0x328..0x370`).
    Cartridge,
    /// Per-channel rendered samples (`0x370..0x390`).
    Samples,
    /// Mixed stereo samples (`0x390..0x3D0`).
    CurrentSamples,
    /// Bus value and DMA latches (`0x3D0..0x3E8`).
    Bus,
    /// Reserved header space (`0x3E8..0x400`).
    Reserved,
    /// I/O registers (`0x400..0x800`).
    Io,
    /// Palette RAM (`0x800..0xC00`).
    Palette,
    /// OAM (`0xC00..0x1000`).
    Oam,
    /// VRAM (`0x1000..0x19000`).
    Vram,
    /// IWRAM (`0x19000..0x21000`).
    Iwram,
    /// EWRAM (`0x21000..0x61000`).
    Wram,
}

impl Segment {
    /// First byte of the segment within a savestate.
    #[must_use]
    pub const fn start(self) -> usize {
        match self {
            Self::Audio => offsets::AUDIO,
            Self::Video => offsets::VIDEO,
            Self::Timers => offsets::TIMERS,
            Self::Dma => offsets::DMA,
            Self::Hardware => offsets::HARDWARE,
            Self::Matrix => offsets::MATRIX,
            Self::Savedata => offsets::SAVEDATA,
            Self::Cartridge => offsets::CARTRIDGE,
            Self::Samples => offsets::SAMPLES,
            Self::CurrentSamples => offsets::CURRENT_SAMPLES,
            Self::Bus => offsets::BUS,
            Self::Reserved => offsets::RESERVED,
            Self::Io => offsets::IO,
            Self::Palette => offsets::PRAM,
            Self::Oam => offsets::OAM,
            Self::Vram => offsets::VRAM,
            Self::Iwram => offsets::IWRAM,
            Self::Wram => offsets::WRAM,
        }
    }

    /// Length of the segment, in bytes.
    #[must_use]
    pub const fn len(self) -> usize {
        match self {
            Self::Audio => offsets::VIDEO - offsets::AUDIO,
            Self::Video => offsets::TIMERS - offsets::VIDEO,
            Self::Timers => offsets::DMA - offsets::TIMERS,
            Self::Dma => offsets::HARDWARE - offsets::DMA,
            Self::Hardware => offsets::MATRIX - offsets::HARDWARE,
            Self::Matrix => offsets::SAVEDATA - offsets::MATRIX,
            Self::Savedata => offsets::BIOS_PREFETCH - offsets::SAVEDATA,
            Self::Cartridge => offsets::SAMPLES - offsets::CARTRIDGE,
            Self::Samples => offsets::CURRENT_SAMPLES - offsets::SAMPLES,
            Self::CurrentSamples => offsets::BUS - offsets::CURRENT_SAMPLES,
            Self::Bus => offsets::RESERVED - offsets::BUS,
            Self::Reserved => offsets::IO - offsets::RESERVED,
            Self::Io => offsets::PRAM - offsets::IO,
            Self::Palette => offsets::OAM - offsets::PRAM,
            Self::Oam => offsets::VRAM - offsets::OAM,
            Self::Vram => offsets::IWRAM - offsets::VRAM,
            Self::Iwram => offsets::WRAM - offsets::IWRAM,
            Self::Wram => STATE_SIZE - offsets::WRAM,
        }
    }

    /// Byte range of the segment within a savestate.
    #[must_use]
    pub const fn range(self) -> Range<usize> {
        self.start()..self.start() + self.len()
    }

    /// Whether the segment is empty. Every defined segment has a nonzero length.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.len() == 0
    }
}

/// The CPU subset stored in the savestate.
///
/// `prefetch` lives at the top level of the C structure (`state->cpuPrefetch`), not inside
/// `state->cpu`, but the serializer reads it from the same `struct ARMCore`, so it is carried
/// here for round trips.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuState {
    /// General-purpose registers.
    pub gprs: [i32; 16],
    /// Packed current program status register.
    pub cpsr: u32,
    /// Packed saved program status register.
    pub spsr: u32,
    /// Cycles since the last event.
    pub cycles: i32,
    /// Cycles until the next event.
    pub next_event: i32,
    /// Banked registers for the six privileged modes.
    pub banked_registers: [[i32; 7]; 6],
    /// Banked SPSRs for the six privileged modes.
    pub banked_spsrs: [i32; 6],
    /// Decode and fetch prefetch slots.
    pub prefetch: [u32; 2],
}

impl CpuState {
    /// Whether the CPU is executing Thumb instructions (`CPSR.T`).
    #[must_use]
    pub const fn thumb(self) -> bool {
        self.cpsr & (1 << 5) != 0
    }

    /// Current privilege mode (`CPSR` bits 0..5).
    #[must_use]
    pub const fn privilege(self) -> u8 {
        (self.cpsr & 0x1F) as u8
    }
}

/// Cartridge identity stored in a savestate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CartridgeInfo {
    /// Game code (`struct GBACartridge::id`).
    pub id: u32,
    /// Game title (`struct GBACartridge::title`).
    pub title: [u8; 12],
}

/// Packed `GBASerializedMiscFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MiscFlags(u32);

impl MiscFlags {
    /// The flags stored in a savestate.
    #[must_use]
    pub const fn new(bits: u32) -> Self {
        Self(bits)
    }

    /// The raw flag bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Bit 0: the CPU is halted.
    #[must_use]
    pub const fn halted(self) -> bool {
        self.0 & 1 != 0
    }

    /// Bit 1: POSTFLG.
    #[must_use]
    pub const fn postflg(self) -> bool {
        self.0 & (1 << 1) != 0
    }

    /// Bit 2: an IRQ event is scheduled.
    #[must_use]
    pub const fn irq_pending(self) -> bool {
        self.0 & (1 << 2) != 0
    }

    /// Bit 3: the CPU is blocked.
    #[must_use]
    pub const fn blocked(self) -> bool {
        self.0 & (1 << 3) != 0
    }

    /// Bits 4..15: keys that were held when the last key IRQ fired.
    #[must_use]
    pub const fn keys(self) -> u16 {
        ((self.0 >> 4) & 0x7FF) as u16
    }

    /// Sets bit 0.
    #[must_use]
    pub const fn with_halted(self, value: bool) -> Self {
        self.with_bit(0, value)
    }

    /// Sets bit 1.
    #[must_use]
    pub const fn with_postflg(self, value: bool) -> Self {
        self.with_bit(1, value)
    }

    /// Sets bit 2.
    #[must_use]
    pub const fn with_irq_pending(self) -> Self {
        self.with_bit(2, true)
    }

    /// Sets bit 3.
    #[must_use]
    pub const fn with_blocked(self, value: bool) -> Self {
        self.with_bit(3, value)
    }

    /// Replaces bits 4..15.
    #[must_use]
    pub const fn with_keys(self, keys: u16) -> Self {
        Self((self.0 & !(0x7FF << 4)) | (((keys as u32) & 0x7FF) << 4))
    }

    const fn with_bit(self, bit: u32, value: bool) -> Self {
        let mask = 1u32 << bit;
        if value {
            Self(self.0 | mask)
        } else {
            Self(self.0 & !mask)
        }
    }
}

/// An owned savestate buffer with the exact layout of `struct GBASerializedState`.
///
/// The buffer starts zeroed. Serialization overwrites only the fields `serialize.c` owns and the
/// slots the subsystem serializers fill, so bytes outside both stay untouched, matching the C
/// implementation.
#[derive(Clone)]
pub struct Savestate {
    bytes: Box<[u8]>,
}

impl Savestate {
    /// Creates a zeroed state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            bytes: vec![0; STATE_SIZE].into_boxed_slice(),
        }
    }

    /// Copies a complete state buffer.
    #[must_use]
    pub fn from_bytes(bytes: &[u8; STATE_SIZE]) -> Self {
        Self {
            bytes: bytes.as_slice().to_vec().into_boxed_slice(),
        }
    }

    /// Copies a state buffer, rejecting anything that is not exactly [`STATE_SIZE`] bytes.
    ///
    /// Unlike the C API, which takes a bare pointer to a fixed-size structure, this rejects
    /// truncated input instead of reading past its end.
    pub fn from_slice(bytes: &[u8]) -> Result<Self, StateSizeError> {
        if bytes.len() != STATE_SIZE {
            return Err(StateSizeError {
                actual: bytes.len(),
            });
        }
        Ok(Self {
            bytes: bytes.to_vec().into_boxed_slice(),
        })
    }

    /// The raw state bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The raw state bytes, for subsystem serializers and deserializers.
    #[must_use]
    pub fn as_bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    /// One of the opaque subunit segments.
    #[must_use]
    pub fn segment(&self, segment: Segment) -> &[u8] {
        &self.bytes[segment.range()]
    }

    /// One of the opaque subunit segments, mutably.
    #[must_use]
    pub fn segment_mut(&mut self, segment: Segment) -> &mut [u8] {
        &mut self.bytes[segment.range()]
    }

    /// `versionMagic`.
    #[must_use]
    pub fn version_magic(&self) -> u32 {
        self.read_u32(offsets::VERSION_MAGIC)
    }

    /// Sets `versionMagic`.
    pub fn set_version_magic(&mut self, value: u32) {
        self.write_u32(offsets::VERSION_MAGIC, value);
    }

    /// `biosChecksum`.
    #[must_use]
    pub fn bios_checksum(&self) -> u32 {
        self.read_u32(offsets::BIOS_CHECKSUM)
    }

    /// Sets `biosChecksum`.
    pub fn set_bios_checksum(&mut self, value: u32) {
        self.write_u32(offsets::BIOS_CHECKSUM, value);
    }

    /// `romCrc32`.
    #[must_use]
    pub fn rom_crc32(&self) -> u32 {
        self.read_u32(offsets::ROM_CRC32)
    }

    /// Sets `romCrc32`.
    pub fn set_rom_crc32(&mut self, value: u32) {
        self.write_u32(offsets::ROM_CRC32, value);
    }

    /// `masterCycles`.
    #[must_use]
    pub fn master_cycles(&self) -> u32 {
        self.read_u32(offsets::MASTER_CYCLES)
    }

    /// Sets `masterCycles`.
    pub fn set_master_cycles(&mut self, value: u32) {
        self.write_u32(offsets::MASTER_CYCLES, value);
    }

    /// `title`.
    #[must_use]
    pub fn title(&self) -> [u8; 12] {
        let mut title = [0; 12];
        title.copy_from_slice(&self.bytes[offsets::TITLE..offsets::TITLE + 12]);
        title
    }

    /// Sets `title`.
    pub fn set_title(&mut self, title: &[u8; 12]) {
        self.bytes[offsets::TITLE..offsets::TITLE + 12].copy_from_slice(title);
    }

    /// `id`.
    #[must_use]
    pub fn id(&self) -> u32 {
        self.read_u32(offsets::ID)
    }

    /// Sets `id`.
    pub fn set_id(&mut self, value: u32) {
        self.write_u32(offsets::ID, value);
    }

    /// The CPU fields stored inside `state->cpu`.
    #[must_use]
    pub fn cpu(&self) -> CpuState {
        CpuState {
            gprs: std::array::from_fn(|i| self.read_i32(offsets::GPRS + i * 4)),
            cpsr: self.read_u32(offsets::CPSR),
            spsr: self.read_u32(offsets::SPSR),
            cycles: self.read_i32(offsets::CPU_CYCLES),
            next_event: self.read_i32(offsets::CPU_NEXT_EVENT),
            banked_registers: std::array::from_fn(|i| {
                std::array::from_fn(|j| self.read_i32(offsets::BANKED_REGISTERS + (i * 7 + j) * 4))
            }),
            banked_spsrs: std::array::from_fn(|i| self.read_i32(offsets::BANKED_SPSRS + i * 4)),
            prefetch: self.cpu_prefetch(),
        }
    }

    /// Writes the CPU fields stored inside `state->cpu` plus `state->cpuPrefetch`.
    pub fn set_cpu(&mut self, cpu: &CpuState) {
        for (i, &value) in cpu.gprs.iter().enumerate() {
            self.write_i32(offsets::GPRS + i * 4, value);
        }
        self.write_u32(offsets::CPSR, cpu.cpsr);
        self.write_u32(offsets::SPSR, cpu.spsr);
        self.write_i32(offsets::CPU_CYCLES, cpu.cycles);
        self.write_i32(offsets::CPU_NEXT_EVENT, cpu.next_event);
        for (i, registers) in cpu.banked_registers.iter().enumerate() {
            for (j, &value) in registers.iter().enumerate() {
                self.write_i32(offsets::BANKED_REGISTERS + (i * 7 + j) * 4, value);
            }
            self.write_i32(offsets::BANKED_SPSRS + i * 4, cpu.banked_spsrs[i]);
        }
        self.set_cpu_prefetch(cpu.prefetch);
    }

    /// `cpuPrefetch`.
    #[must_use]
    pub fn cpu_prefetch(&self) -> [u32; 2] {
        [
            self.read_u32(offsets::CPU_PREFETCH),
            self.read_u32(offsets::CPU_PREFETCH + 4),
        ]
    }

    /// Sets `cpuPrefetch`.
    pub fn set_cpu_prefetch(&mut self, prefetch: [u32; 2]) {
        self.write_u32(offsets::CPU_PREFETCH, prefetch[0]);
        self.write_u32(offsets::CPU_PREFETCH + 4, prefetch[1]);
    }

    /// `biosPrefetch`.
    #[must_use]
    pub fn bios_prefetch(&self) -> u32 {
        self.read_u32(offsets::BIOS_PREFETCH)
    }

    /// Sets `biosPrefetch`.
    pub fn set_bios_prefetch(&mut self, value: u32) {
        self.write_u32(offsets::BIOS_PREFETCH, value);
    }

    /// `globalCycles`.
    #[must_use]
    pub fn global_cycles(&self) -> u64 {
        self.read_u64(offsets::GLOBAL_CYCLES)
    }

    /// Sets `globalCycles`.
    pub fn set_global_cycles(&mut self, value: u64) {
        self.write_u64(offsets::GLOBAL_CYCLES, value);
    }

    /// `lastPrefetchedPc`.
    #[must_use]
    pub fn last_prefetched_pc(&self) -> u32 {
        self.read_u32(offsets::LAST_PREFETCHED_PC)
    }

    /// Sets `lastPrefetchedPc`.
    pub fn set_last_prefetched_pc(&mut self, value: u32) {
        self.write_u32(offsets::LAST_PREFETCHED_PC, value);
    }

    /// `miscFlags`.
    #[must_use]
    pub fn misc_flags(&self) -> MiscFlags {
        MiscFlags(self.read_u32(offsets::MISC_FLAGS))
    }

    /// Sets `miscFlags`.
    pub fn set_misc_flags(&mut self, value: MiscFlags) {
        self.write_u32(offsets::MISC_FLAGS, value.bits());
    }

    /// `nextIrq`.
    #[must_use]
    pub fn next_irq(&self) -> u32 {
        self.read_u32(offsets::NEXT_IRQ)
    }

    /// Sets `nextIrq`.
    pub fn set_next_irq(&mut self, value: u32) {
        self.write_u32(offsets::NEXT_IRQ, value);
    }

    /// `biosStall`.
    #[must_use]
    pub fn bios_stall(&self) -> u32 {
        self.read_u32(offsets::BIOS_STALL)
    }

    /// Sets `biosStall`.
    pub fn set_bios_stall(&mut self, value: u32) {
        self.write_u32(offsets::BIOS_STALL, value);
    }

    fn read_u32(&self, offset: usize) -> u32 {
        u32::from_le_bytes(
            self.bytes[offset..offset + 4]
                .try_into()
                .expect("in bounds"),
        )
    }

    fn write_u32(&mut self, offset: usize, value: u32) {
        self.bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn read_i32(&self, offset: usize) -> i32 {
        self.read_u32(offset).cast_signed()
    }

    fn write_i32(&mut self, offset: usize, value: i32) {
        self.write_u32(offset, value.cast_unsigned());
    }

    fn read_u64(&self, offset: usize) -> u64 {
        u64::from_le_bytes(
            self.bytes[offset..offset + 8]
                .try_into()
                .expect("in bounds"),
        )
    }

    fn write_u64(&mut self, offset: usize, value: u64) {
        self.bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
}

impl Default for Savestate {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Savestate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Savestate")
            .field("version_magic", &self.version_magic())
            .field("bios_checksum", &self.bios_checksum())
            .field("rom_crc32", &self.rom_crc32())
            .field("master_cycles", &self.master_cycles())
            .field("id", &self.id())
            .finish_non_exhaustive()
    }
}

/// Error returned when a buffer is not a complete savestate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateSizeError {
    /// Length of the buffer that was rejected.
    pub actual: usize,
}

impl fmt::Display for StateSizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "savestate buffer is {} bytes, expected {STATE_SIZE}",
            self.actual
        )
    }
}

impl std::error::Error for StateSizeError {}
