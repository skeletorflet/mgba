//! The serialized GB state buffer and the fields `src/gb/serialize.c` owns.
//!
//! `struct GBSerializedState` is a flat 0x11800-byte structure whose layout is part of the
//! savestate file format. This module keeps that layout explicit: the bytes the top-level
//! serializer writes are addressed by offset constants and exposed as typed views, while the
//! regions owned by the memory, I/O, video, timer and audio units are exposed as opaque
//! [`Segment`] slices.
//!
//! All integers in a savestate are little endian. Fields marked "reserved" are never written by
//! `serialize.c`; they keep whatever the buffer held before serialization.

use std::fmt;
use std::ops::Range;

/// Size of `struct GBSerializedState`, in bytes.
pub const STATE_SIZE: usize = 0x1_1800;

/// Base of the savestate version field (`GBSavestateMagic`).
pub const SAVESTATE_MAGIC: u32 = 0x0040_0000;
/// Current savestate format version (`GBSavestateVersion`).
pub const SAVESTATE_VERSION: u32 = 3;

/// `DMG_SM83_FREQUENCY`, in cycles per second.
pub const DMG_SM83_FREQUENCY: i32 = 0x40_0000;
/// `GB_VIDEO_HORIZONTAL_PIXELS`.
pub const GB_VIDEO_HORIZONTAL_PIXELS: i16 = 160;
/// `GB_VIDEO_VERTICAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_PIXELS: i16 = 144;
/// `GB_VIDEO_VERTICAL_TOTAL_PIXELS`.
pub const GB_VIDEO_VERTICAL_TOTAL_PIXELS: i16 = 154;
/// `GB_SIZE_OAM`.
pub const GB_SIZE_OAM: u16 = 0xA0;
/// `GB_SIZE_IO`.
pub const GB_SIZE_IO: usize = 0x80;
/// `GB_SIZE_HRAM`.
pub const GB_SIZE_HRAM: usize = 0x7F;
/// `GB_SIZE_VRAM`.
pub const GB_SIZE_VRAM: usize = 0x4000;
/// `GB_SIZE_WORKING_RAM`.
pub const GB_SIZE_WORKING_RAM: usize = 0x8000;
/// `GB_REG_BANK`: the CGB VRAM bank register in the I/O page.
pub const GB_REG_BANK: usize = 0x50;
/// `GB_MODEL_SGB`.
pub const GB_MODEL_SGB: u8 = 0x20;
/// `GB_MODEL_CGB`.
pub const GB_MODEL_CGB: u8 = 0x80;
/// `SM83_CORE_FETCH`.
pub const SM83_CORE_FETCH: u8 = 3;
/// `GB_MAX_SAMPLES`.
pub const GB_MAX_SAMPLES: usize = 32;

/// `SGB_SIZE_CHAR_RAM`.
pub const SGB_SIZE_CHAR_RAM: usize = 0x2000;
/// `SGB_SIZE_MAP_RAM`.
pub const SGB_SIZE_MAP_RAM: usize = 0x1000;
/// `SGB_SIZE_PAL_RAM`.
pub const SGB_SIZE_PAL_RAM: usize = 0x1000;
/// `SGB_SIZE_ATF_RAM`.
pub const SGB_SIZE_ATF_RAM: usize = 0x1000;
/// Size of the current-attributes block (`state->sgb.attributes`).
pub const SGB_ATTRIBUTES_SIZE: usize = 90;
/// Size of the renderer's full SGB attribute buffer (`90 * 45`); only 90 bytes are saved.
pub const SGB_ATTRIBUTE_BUFFER_SIZE: usize = SGB_ATTRIBUTES_SIZE * 45;
/// Size of one SGB packet.
pub const SGB_PACKET_SIZE: usize = 128;
/// Size of an in-progress SGB packet (`gb->sgbPacket`).
pub const SGB_PACKET_CHUNK: usize = 16;

/// Byte offsets of the fields `serialize.c` reads and writes.
pub mod offsets {
    /// `versionMagic`.
    pub const VERSION_MAGIC: usize = 0x000;
    /// `romCrc32`.
    pub const ROM_CRC32: usize = 0x004;
    /// `model`.
    pub const MODEL: usize = 0x008;
    /// `reservedHeader`.
    pub const RESERVED_HEADER: usize = 0x009;
    /// `masterCycles`.
    pub const MASTER_CYCLES: usize = 0x00C;
    /// `title`.
    pub const TITLE: usize = 0x010;

    /// `cpu.a`.
    pub const CPU_A: usize = 0x020;
    /// `cpu.sp`.
    pub const CPU_SP: usize = 0x028;
    /// `cpu.pc`.
    pub const CPU_PC: usize = 0x02A;
    /// `cpu.cycles`.
    pub const CPU_CYCLES: usize = 0x02C;
    /// `cpu.nextEvent`.
    pub const CPU_NEXT_EVENT: usize = 0x030;
    /// `cpu.index`.
    pub const CPU_INDEX: usize = 0x036;
    /// `cpu.bus`.
    pub const CPU_BUS: usize = 0x038;
    /// `cpu.executionState`.
    pub const CPU_EXECUTION_STATE: usize = 0x039;
    /// `cpu.eiPending`.
    pub const CPU_EI_PENDING: usize = 0x03C;
    /// `cpu.flags`.
    pub const CPU_FLAGS: usize = 0x044;

    /// `audio`.
    pub const AUDIO: usize = 0x048;
    /// `video`.
    pub const VIDEO: usize = 0x0B4;
    /// `video.x`.
    pub const VIDEO_X: usize = 0x0B4;
    /// `video.ly`.
    pub const VIDEO_LY: usize = 0x0B6;
    /// `video.vramCurrentBank`.
    pub const VIDEO_VRAM_CURRENT_BANK: usize = 0x0CC;
    /// `video.flags`.
    pub const VIDEO_FLAGS: usize = 0x0CD;
    /// `video.bcpIndex`.
    pub const VIDEO_BCP_INDEX: usize = 0x0D0;
    /// `video.ocpIndex`.
    pub const VIDEO_OCP_INDEX: usize = 0x0D2;
    /// `video.palette`, 64 entries of two bytes.
    pub const VIDEO_PALETTE: usize = 0x0D4;

    /// `timer`.
    pub const TIMER: usize = 0x154;
    /// `memory`.
    pub const MEMORY: usize = 0x168;
    /// `memory.dmaDest`.
    pub const MEMORY_DMA_DEST: usize = 0x172;
    /// `memory.dmaRemaining`.
    pub const MEMORY_DMA_REMAINING: usize = 0x17E;

    /// `globalCycles`.
    pub const GLOBAL_CYCLES: usize = 0x198;
    /// `cartBusPc`.
    pub const CART_BUS_PC: usize = 0x1A0;
    /// `reserved`.
    pub const RESERVED: usize = 0x1A2;

    /// `audio2`.
    pub const AUDIO2: usize = 0x1D8;
    /// `oam`.
    pub const OAM: usize = 0x260;
    /// `io`.
    pub const IO: usize = 0x300;
    /// `hram`.
    pub const HRAM: usize = 0x380;
    /// `ie`.
    pub const IE: usize = 0x3FF;
    /// `vram`.
    pub const VRAM: usize = 0x400;
    /// `wram`.
    pub const WRAM: usize = 0x4400;
    /// `reserved2`.
    pub const RESERVED2: usize = 0xC400;
    /// The HuC3/Pocket Camera/TAMA5 register union.
    pub const MBC_REGISTERS: usize = 0xC690;

    /// Start of the `sgb` block.
    pub const SGB: usize = 0xC710;
    /// `sgb.attributes`.
    pub const SGB_ATTRIBUTES: usize = 0xC710;
    /// `sgb.command`.
    pub const SGB_COMMAND: usize = 0xC76A;
    /// `sgb.bits`.
    pub const SGB_BITS: usize = 0xC76B;
    /// `sgb.flags`.
    pub const SGB_FLAGS: usize = 0xC76C;
    /// `sgb.inProgressPacket`.
    pub const SGB_IN_PROGRESS_PACKET: usize = 0xC770;
    /// `sgb.packet`.
    pub const SGB_PACKET: usize = 0xC780;
    /// `sgb.charRam`.
    pub const SGB_CHAR_RAM: usize = 0xC800;
    /// `sgb.mapRam`.
    pub const SGB_MAP_RAM: usize = 0xE800;
    /// `sgb.palRam`.
    pub const SGB_PAL_RAM: usize = 0xF800;
    /// `sgb.atfRam`.
    pub const SGB_ATF_RAM: usize = 0x10800;
}

/// A byte region of the savestate.
///
/// The regions tile the whole buffer. Those owned by a subunit are opaque to the top-level
/// serializer and are handed to the corresponding hook; the SGB block is written by the
/// top-level serializer but exposed here so a host can inspect or preseed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Segment {
    /// Version, cartridge header, model and CPU state (`0x000..0x048`).
    Header,
    /// Audio channel, mixer and capacitor state (`0x048..0x0B4`).
    Audio,
    /// Video event, position, palette and bank state (`0x0B4..0x154`).
    Video,
    /// Timer slots (`0x154..0x168`).
    Timer,
    /// Memory, DMA and MBC union state (`0x168..0x198`).
    Memory,
    /// Global cycle counter (`0x198..0x1A0`).
    GlobalCycles,
    /// PC of the last cartridge read (`0x1A0..0x1A2`).
    CartBusPc,
    /// Reserved space (`0x1A2..0x1D8`).
    Reserved,
    /// Rendered sample and timestamp state (`0x1D8..0x260`).
    Audio2,
    /// OAM (`0x260..0x300`).
    Oam,
    /// I/O registers (`0x300..0x380`).
    Io,
    /// High RAM (`0x380..0x3FF`).
    Hram,
    /// Interrupt-enable register (`0x3FF..0x400`).
    Ie,
    /// VRAM (`0x400..0x4400`).
    Vram,
    /// Working RAM (`0x4400..0xC400`).
    Wram,
    /// Reserved space (`0xC400..0xC690`).
    Reserved2,
    /// HuC3, Pocket Camera or TAMA5 register union (`0xC690..0xC710`).
    MbcRegisters,
    /// Super Game Boy state (`0xC710..0x11800`).
    Sgb,
}

impl Segment {
    /// First byte of the segment within a savestate.
    #[must_use]
    pub const fn start(self) -> usize {
        match self {
            Self::Header => 0x000,
            Self::Audio => offsets::AUDIO,
            Self::Video => offsets::VIDEO,
            Self::Timer => offsets::TIMER,
            Self::Memory => offsets::MEMORY,
            Self::GlobalCycles => offsets::GLOBAL_CYCLES,
            Self::CartBusPc => offsets::CART_BUS_PC,
            Self::Reserved => offsets::RESERVED,
            Self::Audio2 => offsets::AUDIO2,
            Self::Oam => offsets::OAM,
            Self::Io => offsets::IO,
            Self::Hram => offsets::HRAM,
            Self::Ie => offsets::IE,
            Self::Vram => offsets::VRAM,
            Self::Wram => offsets::WRAM,
            Self::Reserved2 => offsets::RESERVED2,
            Self::MbcRegisters => offsets::MBC_REGISTERS,
            Self::Sgb => offsets::SGB,
        }
    }

    /// Length of the segment, in bytes.
    #[must_use]
    pub const fn len(self) -> usize {
        match self {
            Self::Header => offsets::AUDIO,
            Self::Audio => offsets::VIDEO - offsets::AUDIO,
            Self::Video => offsets::TIMER - offsets::VIDEO,
            Self::Timer => offsets::MEMORY - offsets::TIMER,
            Self::Memory => offsets::GLOBAL_CYCLES - offsets::MEMORY,
            Self::GlobalCycles => offsets::CART_BUS_PC - offsets::GLOBAL_CYCLES,
            Self::CartBusPc => offsets::RESERVED - offsets::CART_BUS_PC,
            Self::Reserved => offsets::AUDIO2 - offsets::RESERVED,
            Self::Audio2 => offsets::OAM - offsets::AUDIO2,
            Self::Oam => offsets::IO - offsets::OAM,
            Self::Io => offsets::HRAM - offsets::IO,
            Self::Hram => offsets::IE - offsets::HRAM,
            Self::Ie => offsets::VRAM - offsets::IE,
            Self::Vram => offsets::WRAM - offsets::VRAM,
            Self::Wram => offsets::RESERVED2 - offsets::WRAM,
            Self::Reserved2 => offsets::MBC_REGISTERS - offsets::RESERVED2,
            Self::MbcRegisters => offsets::SGB - offsets::MBC_REGISTERS,
            Self::Sgb => STATE_SIZE - offsets::SGB,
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

/// The CPU registers and event counters stored in `state->cpu`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuState {
    /// A register.
    pub a: u8,
    /// F register, packed.
    pub f: u8,
    /// B register.
    pub b: u8,
    /// C register.
    pub c: u8,
    /// D register.
    pub d: u8,
    /// E register.
    pub e: u8,
    /// H register.
    pub h: u8,
    /// L register.
    pub l: u8,
    /// Stack pointer.
    pub sp: u16,
    /// Program counter.
    pub pc: u16,
    /// Cycles since the last event.
    pub cycles: i32,
    /// Cycles until the next event.
    pub next_event: i32,
    /// Index address register.
    pub index: u16,
    /// Value on the data bus.
    pub bus: u8,
    /// `enum SM83ExecutionState`.
    pub execution_state: u8,
}

/// Packed `GBSerializedCpuFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuFlags(u32);

impl CpuFlags {
    /// The raw flag bits.
    #[must_use]
    pub const fn new(bits: u32) -> Self {
        Self(bits)
    }

    /// The raw flag bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Bit 0: the current instruction's condition was met.
    #[must_use]
    pub const fn condition(self) -> bool {
        self.0 & 1 != 0
    }

    /// Bit 1: an IRQ is pending.
    #[must_use]
    pub const fn irq_pending(self) -> bool {
        self.0 & (1 << 1) != 0
    }

    /// Bit 2: the CPU is in double-speed mode.
    #[must_use]
    pub const fn double_speed(self) -> bool {
        self.0 & (1 << 2) != 0
    }

    /// Bit 3: an EI event is scheduled.
    #[must_use]
    pub const fn ei_pending(self) -> bool {
        self.0 & (1 << 3) != 0
    }

    /// Bit 4: the CPU is halted.
    #[must_use]
    pub const fn halted(self) -> bool {
        self.0 & (1 << 4) != 0
    }

    /// Bit 5: the CPU is blocked.
    #[must_use]
    pub const fn blocked(self) -> bool {
        self.0 & (1 << 5) != 0
    }

    /// Sets bit 0.
    #[must_use]
    pub const fn with_condition(self, value: bool) -> Self {
        self.with_bit(0, value)
    }

    /// Sets bit 1.
    #[must_use]
    pub const fn with_irq_pending(self, value: bool) -> Self {
        self.with_bit(1, value)
    }

    /// Sets bit 2.
    #[must_use]
    pub const fn with_double_speed(self, value: bool) -> Self {
        self.with_bit(2, value)
    }

    /// Sets bit 3.
    #[must_use]
    pub const fn with_ei_pending(self, value: bool) -> Self {
        self.with_bit(3, value)
    }

    /// Sets bit 4.
    #[must_use]
    pub const fn with_halted(self, value: bool) -> Self {
        self.with_bit(4, value)
    }

    /// Sets bit 5.
    #[must_use]
    pub const fn with_blocked(self, value: bool) -> Self {
        self.with_bit(5, value)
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

/// Packed `GBSerializedVideoFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoFlags(u8);

impl VideoFlags {
    /// The raw flag bits.
    #[must_use]
    pub const fn new(bits: u8) -> Self {
        Self(bits)
    }

    /// The raw flag bits.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Bit 0: `BCPS` auto-increments.
    #[must_use]
    pub const fn bcp_increment(self) -> bool {
        self.0 & 1 != 0
    }

    /// Bit 1: `OCPS` auto-increments.
    #[must_use]
    pub const fn ocp_increment(self) -> bool {
        self.0 & (1 << 1) != 0
    }

    /// Bits 2..4: the current video mode.
    #[must_use]
    pub const fn mode(self) -> u8 {
        (self.0 >> 2) & 3
    }

    /// Bit 4: the mode event is not on the scheduler.
    #[must_use]
    pub const fn not_mode_event_scheduled(self) -> bool {
        self.0 & (1 << 4) != 0
    }

    /// Bit 5: the frame event is not on the scheduler.
    #[must_use]
    pub const fn not_frame_event_scheduled(self) -> bool {
        self.0 & (1 << 5) != 0
    }
}

/// Packed `GBSerializedSGBFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SgbFlags(u32);

impl SgbFlags {
    /// The raw flag bits.
    #[must_use]
    pub const fn new(bits: u32) -> Self {
        Self(bits)
    }

    /// The raw flag bits.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Bits 0..2: `currentSgbBits`.
    #[must_use]
    pub const fn p1_bits(self) -> u8 {
        (self.0 & 3) as u8
    }

    /// Bits 2..4: the renderer's SGB render mode.
    #[must_use]
    pub const fn render_mode(self) -> u8 {
        ((self.0 >> 2) & 3) as u8
    }

    /// Bits 4..7: the packet buffer index.
    #[must_use]
    pub const fn buffer_index(self) -> u8 {
        ((self.0 >> 4) & 7) as u8
    }

    /// Bits 7..9: the current controller.
    #[must_use]
    pub const fn current_controller(self) -> u8 {
        ((self.0 >> 7) & 3) as u8
    }

    /// Bits 9..11: the requested controllers.
    #[must_use]
    pub const fn req_controllers(self) -> u8 {
        ((self.0 >> 9) & 3) as u8
    }

    /// Bit 11: the packet buffer index auto-increments.
    #[must_use]
    pub const fn increment(self) -> bool {
        self.0 & (1 << 11) != 0
    }

    /// Replaces bits 0..2.
    #[must_use]
    pub const fn with_p1_bits(self, value: u8) -> Self {
        self.with_field(0, 2, value as u32)
    }

    /// Replaces bits 2..4.
    #[must_use]
    pub const fn with_render_mode(self, value: u8) -> Self {
        self.with_field(2, 2, value as u32)
    }

    /// Replaces bits 4..7.
    #[must_use]
    pub const fn with_buffer_index(self, value: u8) -> Self {
        self.with_field(4, 3, value as u32)
    }

    /// Replaces bits 7..9.
    #[must_use]
    pub const fn with_current_controller(self, value: u8) -> Self {
        self.with_field(7, 2, value as u32)
    }

    /// Replaces bits 9..11.
    #[must_use]
    pub const fn with_req_controllers(self, value: u8) -> Self {
        self.with_field(9, 2, value as u32)
    }

    /// Sets bit 11.
    #[must_use]
    pub const fn with_increment(self, value: bool) -> Self {
        self.with_field(11, 1, value as u32)
    }

    const fn with_field(self, start: u32, size: u32, value: u32) -> Self {
        let field_mask = ((1u32 << size) - 1) << start;
        Self((self.0 & !field_mask) | ((value << start) & field_mask))
    }
}

/// The audio model selected from the saved model byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioStyle {
    /// `GB_AUDIO_DMG`.
    Dmg,
    /// `GB_AUDIO_CGB`.
    Cgb,
}

/// The Super Game Boy state read by `GBSGBSerialize`.
#[derive(Clone, Copy, Debug)]
pub struct SgbSource<'a> {
    /// `video.sgbCommandHeader`.
    pub command: u8,
    /// `gb->sgbBit`, truncated to a byte in the state.
    pub bits: u8,
    /// `gb->currentSgbBits`.
    pub current_bits: u8,
    /// `video.renderer->sgbRenderMode`.
    pub render_mode: u8,
    /// `video.sgbBufferIndex`.
    pub buffer_index: u8,
    /// `gb->sgbControllers`.
    pub controllers: u8,
    /// `gb->sgbCurrentController`.
    pub current_controller: u8,
    /// `gb->sgbIncrement`.
    pub increment: bool,
    /// `video.sgbPacketBuffer`.
    pub packet: &'a [u8; SGB_PACKET_SIZE],
    /// `gb->sgbPacket`.
    pub in_progress_packet: &'a [u8; SGB_PACKET_CHUNK],
    /// `video.renderer->sgbCharRam`, if allocated.
    pub char_ram: Option<&'a [u8; SGB_SIZE_CHAR_RAM]>,
    /// `video.renderer->sgbMapRam`, if allocated.
    pub map_ram: Option<&'a [u8; SGB_SIZE_MAP_RAM]>,
    /// `video.renderer->sgbPalRam`, if allocated.
    pub pal_ram: Option<&'a [u8; SGB_SIZE_PAL_RAM]>,
    /// `video.renderer->sgbAttributeFiles`, if allocated.
    pub atf_ram: Option<&'a [u8; SGB_SIZE_ATF_RAM]>,
    /// `video.renderer->sgbAttributes`, if allocated; only the first 90 bytes are saved.
    pub attributes: Option<&'a [u8; SGB_ATTRIBUTE_BUFFER_SIZE]>,
}

/// An owned savestate buffer with the exact layout of `struct GBSerializedState`.
///
/// The buffer starts zeroed. Serialization overwrites only the fields `serialize.c` and its
/// subunit hooks own, so bytes outside both stay untouched, matching the C implementation.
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

    /// One of the byte regions of the state.
    #[must_use]
    pub fn segment(&self, segment: Segment) -> &[u8] {
        &self.bytes[segment.range()]
    }

    /// One of the byte regions of the state, mutably.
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

    /// `romCrc32`.
    #[must_use]
    pub fn rom_crc32(&self) -> u32 {
        self.read_u32(offsets::ROM_CRC32)
    }

    /// Sets `romCrc32`.
    pub fn set_rom_crc32(&mut self, value: u32) {
        self.write_u32(offsets::ROM_CRC32, value);
    }

    /// `model`.
    #[must_use]
    pub fn model(&self) -> u8 {
        self.bytes[offsets::MODEL]
    }

    /// Sets `model`.
    pub fn set_model(&mut self, value: u8) {
        self.bytes[offsets::MODEL] = value;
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

    /// `globalCycles`.
    #[must_use]
    pub fn global_cycles(&self) -> u64 {
        self.read_u64(offsets::GLOBAL_CYCLES)
    }

    /// Sets `globalCycles`.
    pub fn set_global_cycles(&mut self, value: u64) {
        self.write_u64(offsets::GLOBAL_CYCLES, value);
    }

    /// `title`.
    #[must_use]
    pub fn title(&self) -> [u8; 16] {
        let mut title = [0; 16];
        title.copy_from_slice(&self.bytes[offsets::TITLE..offsets::TITLE + 16]);
        title
    }

    /// Sets `title`.
    pub fn set_title(&mut self, title: &[u8; 16]) {
        self.bytes[offsets::TITLE..offsets::TITLE + 16].copy_from_slice(title);
    }

    /// The CPU fields stored inside `state->cpu`.
    #[must_use]
    pub fn cpu(&self) -> CpuState {
        CpuState {
            a: self.bytes[offsets::CPU_A],
            f: self.bytes[offsets::CPU_A + 1],
            b: self.bytes[offsets::CPU_A + 2],
            c: self.bytes[offsets::CPU_A + 3],
            d: self.bytes[offsets::CPU_A + 4],
            e: self.bytes[offsets::CPU_A + 5],
            h: self.bytes[offsets::CPU_A + 6],
            l: self.bytes[offsets::CPU_A + 7],
            sp: self.read_u16(offsets::CPU_SP),
            pc: self.read_u16(offsets::CPU_PC),
            cycles: self.read_i32(offsets::CPU_CYCLES),
            next_event: self.read_i32(offsets::CPU_NEXT_EVENT),
            index: self.read_u16(offsets::CPU_INDEX),
            bus: self.bytes[offsets::CPU_BUS],
            execution_state: self.bytes[offsets::CPU_EXECUTION_STATE],
        }
    }

    /// Writes the CPU fields stored inside `state->cpu`.
    pub fn set_cpu(&mut self, cpu: &CpuState) {
        self.bytes[offsets::CPU_A] = cpu.a;
        self.bytes[offsets::CPU_A + 1] = cpu.f;
        self.bytes[offsets::CPU_A + 2] = cpu.b;
        self.bytes[offsets::CPU_A + 3] = cpu.c;
        self.bytes[offsets::CPU_A + 4] = cpu.d;
        self.bytes[offsets::CPU_A + 5] = cpu.e;
        self.bytes[offsets::CPU_A + 6] = cpu.h;
        self.bytes[offsets::CPU_A + 7] = cpu.l;
        self.write_u16(offsets::CPU_SP, cpu.sp);
        self.write_u16(offsets::CPU_PC, cpu.pc);
        self.write_i32(offsets::CPU_CYCLES, cpu.cycles);
        self.write_i32(offsets::CPU_NEXT_EVENT, cpu.next_event);
        self.write_u16(offsets::CPU_INDEX, cpu.index);
        self.bytes[offsets::CPU_BUS] = cpu.bus;
        self.bytes[offsets::CPU_EXECUTION_STATE] = cpu.execution_state;
    }

    /// `cpu.flags`.
    #[must_use]
    pub fn cpu_flags(&self) -> CpuFlags {
        CpuFlags::new(self.read_u32(offsets::CPU_FLAGS))
    }

    /// Sets `cpu.flags`.
    pub fn set_cpu_flags(&mut self, flags: CpuFlags) {
        self.write_u32(offsets::CPU_FLAGS, flags.bits());
    }

    /// `cpu.eiPending`, relative to the current time.
    #[must_use]
    pub fn cpu_ei_pending(&self) -> u32 {
        self.read_u32(offsets::CPU_EI_PENDING)
    }

    /// Sets `cpu.eiPending`.
    pub fn set_cpu_ei_pending(&mut self, value: u32) {
        self.write_u32(offsets::CPU_EI_PENDING, value);
    }

    /// `video.x`, sign-extended.
    #[must_use]
    pub fn video_x(&self) -> i16 {
        self.read_i16(offsets::VIDEO_X)
    }

    /// Sets `video.x`.
    pub fn set_video_x(&mut self, value: i16) {
        self.write_u16(offsets::VIDEO_X, value.cast_unsigned());
    }

    /// `video.ly`, sign-extended.
    #[must_use]
    pub fn video_ly(&self) -> i16 {
        self.read_i16(offsets::VIDEO_LY)
    }

    /// Sets `video.ly`.
    pub fn set_video_ly(&mut self, value: i16) {
        self.write_u16(offsets::VIDEO_LY, value.cast_unsigned());
    }

    /// `video.flags`.
    #[must_use]
    pub fn video_flags(&self) -> VideoFlags {
        VideoFlags::new(self.bytes[offsets::VIDEO_FLAGS])
    }

    /// Sets `video.flags`.
    pub fn set_video_flags(&mut self, flags: VideoFlags) {
        self.bytes[offsets::VIDEO_FLAGS] = flags.bits();
    }

    /// `video.bcpIndex`.
    #[must_use]
    pub fn video_bcp_index(&self) -> u16 {
        self.read_u16(offsets::VIDEO_BCP_INDEX)
    }

    /// Sets `video.bcpIndex`.
    pub fn set_video_bcp_index(&mut self, value: u16) {
        self.write_u16(offsets::VIDEO_BCP_INDEX, value);
    }

    /// `video.ocpIndex`.
    #[must_use]
    pub fn video_ocp_index(&self) -> u16 {
        self.read_u16(offsets::VIDEO_OCP_INDEX)
    }

    /// Sets `video.ocpIndex`.
    pub fn set_video_ocp_index(&mut self, value: u16) {
        self.write_u16(offsets::VIDEO_OCP_INDEX, value);
    }

    /// `video.palette`: the 64 colors `GBVideoDeserialize` replays into the renderer.
    #[must_use]
    pub fn video_palette(&self) -> [u16; 64] {
        let mut palette = [0; 64];
        for (index, entry) in palette.iter_mut().enumerate() {
            *entry = self.read_u16(offsets::VIDEO_PALETTE + index * 2);
        }
        palette
    }

    /// `memory.dmaDest`.
    #[must_use]
    pub fn memory_dma_dest(&self) -> u16 {
        self.read_u16(offsets::MEMORY_DMA_DEST)
    }

    /// Sets `memory.dmaDest`.
    pub fn set_memory_dma_dest(&mut self, value: u16) {
        self.write_u16(offsets::MEMORY_DMA_DEST, value);
    }

    /// `memory.dmaRemaining`.
    #[must_use]
    pub fn memory_dma_remaining(&self) -> u8 {
        self.bytes[offsets::MEMORY_DMA_REMAINING]
    }

    /// Sets `memory.dmaRemaining`.
    pub fn set_memory_dma_remaining(&mut self, value: u8) {
        self.bytes[offsets::MEMORY_DMA_REMAINING] = value;
    }

    /// `cartBusPc`.
    #[must_use]
    pub fn cart_bus_pc(&self) -> u16 {
        self.read_u16(offsets::CART_BUS_PC)
    }

    /// Sets `cartBusPc`.
    pub fn set_cart_bus_pc(&mut self, value: u16) {
        self.write_u16(offsets::CART_BUS_PC, value);
    }

    /// `io[GB_REG_BANK]`.
    #[must_use]
    pub fn io_bank(&self) -> u8 {
        self.bytes[offsets::IO + GB_REG_BANK]
    }

    /// One byte of the saved I/O page.
    #[must_use]
    pub fn io(&self, index: usize) -> u8 {
        assert!(index < GB_SIZE_IO, "I/O index out of range");
        self.bytes[offsets::IO + index]
    }

    /// Sets one byte of the saved I/O page.
    pub fn set_io(&mut self, index: usize, value: u8) {
        assert!(index < GB_SIZE_IO, "I/O index out of range");
        self.bytes[offsets::IO + index] = value;
    }

    /// `ie`.
    #[must_use]
    pub fn ie(&self) -> u8 {
        self.bytes[offsets::IE]
    }

    /// Sets `ie`.
    pub fn set_ie(&mut self, value: u8) {
        self.bytes[offsets::IE] = value;
    }

    /// `sgb.command`.
    #[must_use]
    pub fn sgb_command(&self) -> u8 {
        self.bytes[offsets::SGB_COMMAND]
    }

    /// Sets `sgb.command`.
    pub fn set_sgb_command(&mut self, value: u8) {
        self.bytes[offsets::SGB_COMMAND] = value;
    }

    /// `sgb.bits`.
    #[must_use]
    pub fn sgb_bits(&self) -> u8 {
        self.bytes[offsets::SGB_BITS]
    }

    /// Sets `sgb.bits`.
    pub fn set_sgb_bits(&mut self, value: u8) {
        self.bytes[offsets::SGB_BITS] = value;
    }

    /// `sgb.flags`.
    #[must_use]
    pub fn sgb_flags(&self) -> SgbFlags {
        SgbFlags::new(self.read_u32(offsets::SGB_FLAGS))
    }

    /// Sets `sgb.flags`.
    pub fn set_sgb_flags(&mut self, flags: SgbFlags) {
        self.write_u32(offsets::SGB_FLAGS, flags.bits());
    }

    /// `sgb.packet`.
    #[must_use]
    pub fn sgb_packet(&self) -> [u8; SGB_PACKET_SIZE] {
        let mut packet = [0; SGB_PACKET_SIZE];
        packet.copy_from_slice(
            &self.bytes[offsets::SGB_PACKET..offsets::SGB_PACKET + SGB_PACKET_SIZE],
        );
        packet
    }

    /// Sets `sgb.packet`.
    pub fn set_sgb_packet(&mut self, packet: &[u8; SGB_PACKET_SIZE]) {
        self.bytes[offsets::SGB_PACKET..offsets::SGB_PACKET + SGB_PACKET_SIZE]
            .copy_from_slice(packet);
    }

    /// `sgb.inProgressPacket`.
    #[must_use]
    pub fn sgb_in_progress_packet(&self) -> [u8; SGB_PACKET_CHUNK] {
        let mut packet = [0; SGB_PACKET_CHUNK];
        packet.copy_from_slice(
            &self.bytes[offsets::SGB_IN_PROGRESS_PACKET
                ..offsets::SGB_IN_PROGRESS_PACKET + SGB_PACKET_CHUNK],
        );
        packet
    }

    /// Sets `sgb.inProgressPacket`.
    pub fn set_sgb_in_progress_packet(&mut self, packet: &[u8; SGB_PACKET_CHUNK]) {
        self.bytes
            [offsets::SGB_IN_PROGRESS_PACKET..offsets::SGB_IN_PROGRESS_PACKET + SGB_PACKET_CHUNK]
            .copy_from_slice(packet);
    }

    /// `sgb.attributes`.
    #[must_use]
    pub fn sgb_attributes(&self) -> [u8; SGB_ATTRIBUTES_SIZE] {
        let mut attributes = [0; SGB_ATTRIBUTES_SIZE];
        attributes.copy_from_slice(
            &self.bytes[offsets::SGB_ATTRIBUTES..offsets::SGB_ATTRIBUTES + SGB_ATTRIBUTES_SIZE],
        );
        attributes
    }

    /// Sets `sgb.attributes`.
    pub fn set_sgb_attributes(&mut self, attributes: &[u8; SGB_ATTRIBUTES_SIZE]) {
        self.bytes[offsets::SGB_ATTRIBUTES..offsets::SGB_ATTRIBUTES + SGB_ATTRIBUTES_SIZE]
            .copy_from_slice(attributes);
    }

    /// `sgb.charRam`.
    #[must_use]
    pub fn sgb_char_ram(&self) -> &[u8; SGB_SIZE_CHAR_RAM] {
        self.bytes[offsets::SGB_CHAR_RAM..offsets::SGB_CHAR_RAM + SGB_SIZE_CHAR_RAM]
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.charRam`, mutably.
    #[must_use]
    pub fn sgb_char_ram_mut(&mut self) -> &mut [u8; SGB_SIZE_CHAR_RAM] {
        (&mut self.bytes[offsets::SGB_CHAR_RAM..offsets::SGB_CHAR_RAM + SGB_SIZE_CHAR_RAM])
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.mapRam`.
    #[must_use]
    pub fn sgb_map_ram(&self) -> &[u8; SGB_SIZE_MAP_RAM] {
        self.bytes[offsets::SGB_MAP_RAM..offsets::SGB_MAP_RAM + SGB_SIZE_MAP_RAM]
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.mapRam`, mutably.
    #[must_use]
    pub fn sgb_map_ram_mut(&mut self) -> &mut [u8; SGB_SIZE_MAP_RAM] {
        (&mut self.bytes[offsets::SGB_MAP_RAM..offsets::SGB_MAP_RAM + SGB_SIZE_MAP_RAM])
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.palRam`.
    #[must_use]
    pub fn sgb_pal_ram(&self) -> &[u8; SGB_SIZE_PAL_RAM] {
        self.bytes[offsets::SGB_PAL_RAM..offsets::SGB_PAL_RAM + SGB_SIZE_PAL_RAM]
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.palRam`, mutably.
    #[must_use]
    pub fn sgb_pal_ram_mut(&mut self) -> &mut [u8; SGB_SIZE_PAL_RAM] {
        (&mut self.bytes[offsets::SGB_PAL_RAM..offsets::SGB_PAL_RAM + SGB_SIZE_PAL_RAM])
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.atfRam`.
    #[must_use]
    pub fn sgb_atf_ram(&self) -> &[u8; SGB_SIZE_ATF_RAM] {
        self.bytes[offsets::SGB_ATF_RAM..offsets::SGB_ATF_RAM + SGB_SIZE_ATF_RAM]
            .try_into()
            .expect("in bounds")
    }

    /// `sgb.atfRam`, mutably.
    #[must_use]
    pub fn sgb_atf_ram_mut(&mut self) -> &mut [u8; SGB_SIZE_ATF_RAM] {
        (&mut self.bytes[offsets::SGB_ATF_RAM..offsets::SGB_ATF_RAM + SGB_SIZE_ATF_RAM])
            .try_into()
            .expect("in bounds")
    }

    fn read_u16(&self, offset: usize) -> u16 {
        u16::from_le_bytes(
            self.bytes[offset..offset + 2]
                .try_into()
                .expect("in bounds"),
        )
    }

    fn write_u16(&mut self, offset: usize, value: u16) {
        self.bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn read_i16(&self, offset: usize) -> i16 {
        self.read_u16(offset).cast_signed()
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
            .field("rom_crc32", &self.rom_crc32())
            .field("model", &self.model())
            .field("master_cycles", &self.master_cycles())
            .field("title", &self.title())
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
