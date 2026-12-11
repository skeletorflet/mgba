//! Port of `src/debugger/access-logger.c`.
//!
//! The access logger stores one bit set per memory byte in a backing file. The
//! C implementation maps that file and points regions at it; this port keeps
//! the same byte layout in a `Vec<u8>` and records the file offset of each
//! region's flag block, so the serialized file stays byte-for-byte compatible.
//!
//! The debugger/core seam is reduced to [`DebuggerHost`] (watchpoints) and
//! [`MemorySource`] (reading memory for shadow files).

/// Bytes of `mDebuggerAccessLogHeader`.
pub const HEADER_SIZE: usize = 0x40;
/// Bytes of `mDebuggerAccessLogRegionInfo`.
pub const REGION_INFO_SIZE: usize = 0x30;
/// Number of regions a newly created log reserves.
pub const DEFAULT_MAX_REGIONS: usize = 20;
/// Magic bytes `mAL\1`.
pub const MAGIC: [u8; 4] = *b"mAL\x01";
/// `mCORE_MEMORY_MAPPED`.
pub const MEMORY_MAPPED: u32 = 0x10;

/// `mDebuggerAccessLogRegionFlags` bits.
pub mod region_flags {
    /// The region has a parallel 16-bit flag block.
    pub const HAS_EX_BLOCK: u64 = 1 << 0;
}

/// Per-byte `mDebuggerAccessLogFlags` bits.
pub mod flags {
    /// The byte was read.
    pub const READ: u8 = 1 << 0;
    /// The byte was written.
    pub const WRITE: u8 = 1 << 1;
    /// The byte was executed.
    pub const EXECUTE: u8 = 1 << 2;
    /// The access was aborted.
    pub const ABORT: u8 = 1 << 3;
    /// The byte was accessed as part of an 8-bit access.
    pub const ACCESS8: u8 = 1 << 4;
    /// The byte was accessed as part of a 16-bit access.
    pub const ACCESS16: u8 = 1 << 5;
    /// The byte was accessed as part of a 32-bit access.
    pub const ACCESS32: u8 = 1 << 6;
    /// The byte was accessed as part of a 64-bit access.
    pub const ACCESS64: u8 = 1 << 7;
}

/// Extra `mDebuggerAccessLogFlagsEx` bits.
pub mod flags_ex {
    /// Program code access.
    pub const ACCESS_PROGRAM: u16 = 1 << 0;
    /// DMA access.
    pub const ACCESS_DMA: u16 = 1 << 1;
    /// System access.
    pub const ACCESS_SYSTEM: u16 = 1 << 2;
    /// Decompression access.
    pub const ACCESS_DECOMPRESS: u16 = 1 << 3;
    /// Copy access.
    pub const ACCESS_COPY: u16 = 1 << 4;
    /// An illegal opcode was executed.
    pub const ERROR_ILLEGAL_OPCODE: u16 = 1 << 8;
}

/// Source of a watchpoint access (`enum mMemoryAccessSource`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum AccessSource {
    /// Unknown source.
    #[default]
    Unknown = 0,
    /// Program.
    Program,
    /// DMA.
    Dma,
    /// System.
    System,
    /// Decompression.
    Decompress,
    /// Copy.
    Copy,
}

impl AccessSource {
    /// The corresponding `mDebuggerAccessLogFlagsEx` bit.
    #[must_use]
    pub fn flag(self) -> u16 {
        match self {
            AccessSource::Unknown => 0,
            AccessSource::Program => flags_ex::ACCESS_PROGRAM,
            AccessSource::Dma => flags_ex::ACCESS_DMA,
            AccessSource::System => flags_ex::ACCESS_SYSTEM,
            AccessSource::Decompress => flags_ex::ACCESS_DECOMPRESS,
            AccessSource::Copy => flags_ex::ACCESS_COPY,
        }
    }
}

/// `enum mDebuggerEntryReason`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum EntryReason {
    /// Manual entry.
    Manual = 0,
    /// Debugger attached.
    Attached,
    /// Breakpoint.
    Breakpoint,
    /// Watchpoint.
    Watchpoint,
    /// Illegal opcode.
    IllegalOp,
    /// Stack trace break.
    Stack,
}

/// Mode passed to [`AccessLogger::open`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OpenMode {
    /// Create a fresh log when the backing store is missing or invalid.
    pub create: bool,
    /// Discard the existing log.
    pub truncate: bool,
}

/// One watched memory block, as reported by `listMemoryBlocks`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBlock<'a> {
    /// Core memory block identifier.
    pub id: usize,
    /// Internal name, used by name-based watches.
    pub internal_name: &'a str,
    /// First address.
    pub start: u32,
    /// One past the last address.
    pub end: u32,
    /// Size used for the flag block.
    pub size: u32,
    /// `mCORE_MEMORY_*` flags.
    pub flags: u32,
    /// Base address of segment zero.
    pub segment_start: u32,
}

/// A watchpoint request handed to the debugger host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Watchpoint {
    /// Segment, or -1 for all segments.
    pub segment: i32,
    /// First address.
    pub min_address: u32,
    /// One past the last address.
    pub max_address: u32,
    /// `mWatchpointType` value; the access logger uses `WATCHPOINT_RW` (3).
    pub type_: u32,
}

/// The debugger side of watchpoint registration.
pub trait DebuggerHost {
    /// C `platform->setWatchpoint`; `None` models a negative result.
    fn set_watchpoint(&mut self, watchpoint: &Watchpoint) -> Option<i32>;

    /// C `platform->clearBreakpoint` (the C logger clears watchpoints through
    /// this function).
    fn clear_watchpoint(&mut self, id: i32) -> bool;
}

/// The core side needed to materialize shadow files.
pub trait MemorySource {
    /// C `core->rawRead8`.
    fn raw_read8(&self, address: u32, segment: i32) -> u8;
}

/// A region of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessRegion {
    /// First address.
    pub start: u32,
    /// One past the last address.
    pub end: u32,
    /// Number of bytes covered by the flag block.
    pub size: u32,
    /// Base address of segment zero.
    pub segment_start: u32,
    /// File offset of the 8-bit flag block.
    pub block_offset: Option<usize>,
    /// File offset of the 16-bit flag block, when present.
    pub block_ex_offset: Option<usize>,
    /// Watchpoint identifier, or `None` for -1.
    pub watchpoint: Option<i32>,
}

impl Default for AccessRegion {
    fn default() -> Self {
        Self {
            start: 0,
            end: 0,
            size: 0,
            segment_start: 0,
            block_offset: None,
            block_ex_offset: None,
            watchpoint: Some(0),
        }
    }
}

/// The decoded region descriptor stored in the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RegionInfo {
    /// First address.
    pub start: u32,
    /// One past the last address.
    pub end: u32,
    /// Flag block length.
    pub size: u32,
    /// Base address of segment zero.
    pub segment_start: u32,
    /// File offset of the 8-bit block.
    pub file_offset: u64,
    /// File offset of the 16-bit block, or zero.
    pub file_offset_ex: u64,
    /// Region flags.
    pub flags: u64,
    /// Reserved field.
    pub reserved: u64,
}

/// A watchpoint entry description.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryInfo {
    /// Address of the access.
    pub address: u32,
    /// Segment of the access.
    pub segment: i32,
    /// Access width.
    pub width: i32,
    /// `mWatchpointType` bits.
    pub access_type: u32,
    /// Access source.
    pub access_source: AccessSource,
}

/// Per-instruction access information from `nextInstructionInfo`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InstructionInfo {
    /// Address of the instruction.
    pub address: u32,
    /// Segment of the instruction.
    pub segment: i32,
    /// Instruction width.
    pub width: u32,
    /// Per-byte access flags.
    pub flags: [u8; 4],
    /// Per-byte extended access flags.
    pub flags_ex: [u16; 4],
}

/// The access logger.
#[derive(Clone, Debug, Default)]
pub struct AccessLogger {
    data: Vec<u8>,
    regions: Vec<AccessRegion>,
    backing: bool,
    /// C `d.isPaused`.
    pub paused: bool,
    /// C `d.needsCallback`.
    pub needs_callback: bool,
}

fn read_u32(data: &[u8], offset: usize) -> u32 {
    let mut bytes = [0u8; 4];
    if let Some(slice) = data.get(offset..offset + 4) {
        bytes.copy_from_slice(slice);
    }
    u32::from_le_bytes(bytes)
}

fn read_u64(data: &[u8], offset: usize) -> u64 {
    let mut bytes = [0u8; 8];
    if let Some(slice) = data.get(offset..offset + 8) {
        bytes.copy_from_slice(slice);
    }
    u64::from_le_bytes(bytes)
}

fn write_u32(data: &mut [u8], offset: usize, value: u32) {
    if let Some(slice) = data.get_mut(offset..offset + 4) {
        slice.copy_from_slice(&value.to_le_bytes());
    }
}

fn write_u64(data: &mut [u8], offset: usize, value: u64) {
    if let Some(slice) = data.get_mut(offset..offset + 8) {
        slice.copy_from_slice(&value.to_le_bytes());
    }
}

impl AccessLogger {
    /// C `mDebuggerAccessLoggerInit`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a backing store is currently open.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.backing
    }

    /// The backing file bytes.
    #[must_use]
    pub fn file_data(&self) -> &[u8] {
        &self.data
    }

    /// Number of regions from the header.
    #[must_use]
    pub fn n_regions(&self) -> usize {
        self.data.get(16).copied().unwrap_or(0) as usize
    }

    /// Region capacity from the header.
    #[must_use]
    pub fn region_capacity(&self) -> usize {
        self.data.get(17).copied().unwrap_or(0) as usize
    }

    /// Header flags.
    #[must_use]
    pub fn header_flags(&self) -> u64 {
        read_u64(&self.data, 8)
    }

    /// Header version.
    #[must_use]
    pub fn version(&self) -> u32 {
        read_u32(&self.data, 4)
    }

    /// Header platform.
    #[must_use]
    pub fn platform(&self) -> u32 {
        read_u32(&self.data, 20)
    }

    /// The loaded regions.
    #[must_use]
    pub fn regions(&self) -> &[AccessRegion] {
        &self.regions
    }

    /// A region descriptor by index.
    #[must_use]
    pub fn region(&self, index: usize) -> Option<&AccessRegion> {
        self.regions.get(index)
    }

    /// The on-disk descriptor for a region.
    #[must_use]
    pub fn region_info(&self, index: usize) -> RegionInfo {
        let offset = HEADER_SIZE + index * REGION_INFO_SIZE;
        RegionInfo {
            start: read_u32(&self.data, offset),
            end: read_u32(&self.data, offset + 4),
            size: read_u32(&self.data, offset + 8),
            segment_start: read_u32(&self.data, offset + 12),
            file_offset: read_u64(&self.data, offset + 16),
            file_offset_ex: read_u64(&self.data, offset + 24),
            flags: read_u64(&self.data, offset + 32),
            reserved: read_u64(&self.data, offset + 40),
        }
    }

    /// C `mDebuggerAccessLoggerOpen`.
    ///
    /// `platform` is the value `core->platform(core)` would return. When
    /// replacing an already-open log, watchpoints are dropped without notifying
    /// a host; use [`Self::open_with_host`] for the C `Close`/`Stop` behavior.
    pub fn open(&mut self, data: Vec<u8>, mode: OpenMode, platform: u32) -> bool {
        if self.backing {
            self.close();
        }
        self.open_impl(data, mode, platform)
    }

    /// Like [`Self::open`], but notifies `host` of cleared watchpoints when
    /// replacing an already-open backing store (C `Close` calls `Stop`).
    pub fn open_with_host<H: DebuggerHost>(
        &mut self,
        data: Vec<u8>,
        mode: OpenMode,
        platform: u32,
        host: &mut H,
    ) -> bool {
        if self.backing {
            self.close_with_host(host);
        }
        self.open_impl(data, mode, platform)
    }

    fn open_impl(&mut self, mut data: Vec<u8>, mode: OpenMode, platform: u32) -> bool {
        if data.len() < HEADER_SIZE {
            if !mode.create {
                return false;
            }
            data.resize(HEADER_SIZE + DEFAULT_MAX_REGIONS * REGION_INFO_SIZE, 0);
        }

        self.data = data;
        self.backing = true;
        let mut loaded = false;
        if !mode.truncate {
            loaded = self.load(platform);
        }
        if mode.create && (mode.truncate || !loaded) {
            self.data[..HEADER_SIZE].fill(0);
            self.data[..4].copy_from_slice(&MAGIC);
            write_u32(&mut self.data, 4, 1);
            self.data[17] = DEFAULT_MAX_REGIONS as u8;
            loaded = true;
        }
        loaded
    }

    fn load(&mut self, platform: u32) -> bool {
        if self.data.len() < HEADER_SIZE || self.data[..4] != MAGIC {
            return false;
        }
        if self.version() != 1 {
            return false;
        }
        if self.platform() != platform {
            return false;
        }

        self.regions.clear();
        let count = self.n_regions();
        self.regions.resize(count, AccessRegion::default());
        for index in 0..count {
            let info = self.region_info(index);
            let mut region = self.regions[index].clone();
            region.start = info.start;
            region.end = info.end;
            region.size = info.size;
            region.segment_start = info.segment_start;
            if !map_region(&self.data, &mut region, &info) {
                self.regions.clear();
                return false;
            }
            self.regions[index] = region;
        }
        true
    }

    /// C `mDebuggerAccessLoggerClose`. Watchpoints are dropped without
    /// notifying a host; use [`Self::close_with_host`] to mirror `Stop`.
    pub fn close(&mut self) -> bool {
        if !self.backing {
            return true;
        }
        self.regions.clear();
        self.data.clear();
        self.needs_callback = false;
        self.backing = false;
        true
    }

    /// Close, first clearing watchpoints through `host` like C `Stop`.
    pub fn close_with_host<H: DebuggerHost>(&mut self, host: &mut H) -> bool {
        if !self.backing {
            return true;
        }
        self.stop(host);
        self.close();
        true
    }

    /// C `mDebuggerAccessLoggerStart`.
    pub fn start<H: DebuggerHost>(&mut self, host: &mut H) {
        let count = self.n_regions();
        for index in 0..count {
            if !self.setup_region(index, host) {
                return;
            }
        }
    }

    /// C `mDebuggerAccessLoggerStop`.
    pub fn stop<H: DebuggerHost>(&mut self, host: &mut H) {
        let count = self.n_regions().min(self.regions.len());
        for region in self.regions.iter_mut().take(count) {
            if let Some(watchpoint) = region.watchpoint.take() {
                host.clear_watchpoint(watchpoint);
            }
        }
        self.needs_callback = false;
    }

    fn remap_all(&mut self) {
        for index in 0..self.regions.len() {
            let info = self.region_info(index);
            let mut region = self.regions[index].clone();
            map_region(&self.data, &mut region, &info);
            self.regions[index] = region;
        }
    }

    fn setup_region<H: DebuggerHost>(&mut self, index: usize, host: &mut H) -> bool {
        let info = self.region_info(index);
        let Some(mut region) = self.regions.get(index).cloned() else {
            return false;
        };
        if !map_region(&self.data, &mut region, &info) {
            return false;
        }
        self.regions[index] = region;

        if self.regions[index].watchpoint.is_none() {
            let watchpoint = Watchpoint {
                segment: -1,
                min_address: self.regions[index].start,
                max_address: self.regions[index].end,
                type_: 3,
            };
            match host.set_watchpoint(&watchpoint) {
                Some(id) => self.regions[index].watchpoint = Some(id),
                None => return false,
            }
        }
        self.needs_callback = true;
        true
    }

    /// C `mDebuggerAccessLoggerWatchMemoryBlockId`.
    pub fn watch_memory_block_id<H: DebuggerHost>(
        &mut self,
        blocks: &[MemoryBlock<'_>],
        id: usize,
        flags: u64,
        host: &mut H,
    ) -> i32 {
        match blocks.iter().find(|block| block.id == id) {
            Some(block) => self.watch_memory_block(block, flags, host),
            None => -1,
        }
    }

    /// C `mDebuggerAccessLoggerWatchMemoryBlockName`.
    pub fn watch_memory_block_name<H: DebuggerHost>(
        &mut self,
        blocks: &[MemoryBlock<'_>],
        internal_name: &str,
        flags: u64,
        host: &mut H,
    ) -> i32 {
        match blocks
            .iter()
            .find(|block| block.internal_name == internal_name)
        {
            Some(block) => self.watch_memory_block(block, flags, host),
            None => -1,
        }
    }

    fn watch_memory_block<H: DebuggerHost>(
        &mut self,
        block: &MemoryBlock<'_>,
        flags: u64,
        host: &mut H,
    ) -> i32 {
        if !self.backing {
            return -1;
        }
        if self.regions.len() >= self.region_capacity() {
            return -1;
        }
        if block.flags & MEMORY_MAPPED == 0 {
            return -1;
        }

        let file_end = self.data.len();
        for index in 0..self.regions.len() {
            let region = &self.regions[index];
            if region.start != block.start || region.end != block.end || region.size != block.size {
                continue;
            }
            let has_ex = flags & region_flags::HAS_EX_BLOCK != 0;
            if region.block_ex_offset.is_none() && has_ex {
                let size = block.size as usize * 2;
                self.data.resize(file_end + size, 0);
                let info_offset = HEADER_SIZE + index * REGION_INFO_SIZE;
                let old_flags = read_u64(&self.data, info_offset + 32) | region_flags::HAS_EX_BLOCK;
                write_u64(&mut self.data, info_offset + 24, file_end as u64);
                write_u64(&mut self.data, info_offset + 32, old_flags);
                self.remap_all();
            }
            return index as i32;
        }

        let size = block.size as usize
            * if flags & region_flags::HAS_EX_BLOCK != 0 {
                3
            } else {
                1
            };
        self.data.resize(file_end + size, 0);
        self.remap_all();

        let id = self.regions.len();
        self.regions.push(AccessRegion {
            start: block.start,
            end: block.end,
            size: block.size,
            segment_start: block.segment_start,
            block_offset: None,
            block_ex_offset: None,
            watchpoint: None,
        });

        let info_offset = HEADER_SIZE + id * REGION_INFO_SIZE;
        write_u32(&mut self.data, info_offset, block.start);
        write_u32(&mut self.data, info_offset + 4, block.end);
        write_u32(&mut self.data, info_offset + 12, block.segment_start);
        write_u64(&mut self.data, info_offset + 16, file_end as u64);
        if flags & region_flags::HAS_EX_BLOCK != 0 {
            write_u64(
                &mut self.data,
                info_offset + 24,
                (file_end + block.size as usize) as u64,
            );
        } else {
            write_u64(&mut self.data, info_offset + 24, 0);
        }
        write_u64(&mut self.data, info_offset + 32, flags);
        write_u64(&mut self.data, info_offset + 40, 0);
        write_u32(&mut self.data, info_offset + 8, block.size);
        if let Some(n_regions) = self.data.get_mut(16) {
            *n_regions = (id + 1) as u8;
        }

        if !self.setup_region(id, host) {
            return -1;
        }
        id as i32
    }

    /// C `mDebuggerAccessLogRegion* mDebuggerAccessLoggerGetRegion`.
    ///
    /// Returns the region index and byte offset within its flag block.
    #[must_use]
    pub fn get_region(&self, address: u32, segment: i32) -> Option<(usize, usize)> {
        for (index, region) in self.regions.iter().enumerate() {
            if address < region.start || address >= region.end {
                continue;
            }
            let mut offset = (address - region.start) as usize;
            if segment > 0 {
                let segment_size = region.end.wrapping_sub(region.segment_start);
                if segment_size == 0 {
                    continue;
                }
                offset %= segment_size as usize;
                offset = offset.wrapping_add((segment_size.wrapping_mul(segment as u32)) as usize);
            }
            if offset >= region.size as usize {
                continue;
            }
            return Some((index, offset));
        }
        None
    }

    /// The 8-bit flag for a region byte.
    #[must_use]
    pub fn region_flags(&self, region: usize, offset: usize) -> Option<u8> {
        let base = self.regions.get(region)?.block_offset?;
        self.data.get(base + offset).copied()
    }

    /// The 16-bit extended flag for a region byte.
    #[must_use]
    pub fn region_flags_ex(&self, region: usize, offset: usize) -> Option<u16> {
        let base = self.regions.get(region)?.block_ex_offset?;
        let start = base + offset * 2;
        let mut bytes = [0u8; 2];
        bytes.copy_from_slice(self.data.get(start..start + 2)?);
        Some(u16::from_le_bytes(bytes))
    }

    /// C `mDebuggerAccessLoggerEntered`.
    pub fn entered(&mut self, reason: EntryReason, info: &EntryInfo) {
        self.paused = false;
        match reason {
            EntryReason::Manual | EntryReason::Attached => return,
            EntryReason::Breakpoint | EntryReason::Stack => return,
            EntryReason::Watchpoint | EntryReason::IllegalOp => {}
        }

        let Some((index, mut offset)) = self.get_region(info.address, info.segment) else {
            return;
        };
        let mask = 0u32.wrapping_sub(info.width as u32);
        offset &= mask as usize;

        let mut access_flags = 0u8;
        match reason {
            EntryReason::Watchpoint => {
                let access_flags_ex = info.access_source.flag();
                if info.access_type & 1 != 0 {
                    access_flags |= flags::WRITE;
                }
                if info.access_type & 2 != 0 {
                    access_flags |= flags::READ;
                }
                let (access_bit, width) = match info.width {
                    1 => (flags::ACCESS8, 1usize),
                    2 => (flags::ACCESS16, 2),
                    4 => (flags::ACCESS32, 4),
                    8 => (flags::ACCESS64, 8),
                    _ => (0, 0),
                };
                if width != 0 {
                    self.apply_watch_flags(
                        index,
                        offset,
                        width,
                        access_bit,
                        access_flags,
                        access_flags_ex,
                    );
                }
            }
            EntryReason::IllegalOp => {
                self.apply_illegal_op(index, offset);
            }
            _ => {}
        }
    }

    fn apply_watch_flags(
        &mut self,
        index: usize,
        offset: usize,
        width: usize,
        access_bit: u8,
        access_flags: u8,
        access_flags_ex: u16,
    ) {
        let Some(region) = self.regions.get(index) else {
            return;
        };
        let Some(base) = region.block_offset else {
            return;
        };
        for delta in 0..width {
            if let Some(byte) = self.data.get_mut(base + offset + delta) {
                *byte = access_flags | (*byte | access_bit);
            }
        }
        if let Some(ex_base) = region.block_ex_offset {
            for delta in 0..width {
                let start = ex_base + (offset + delta) * 2;
                if let Some(slice) = self.data.get_mut(start..start + 2) {
                    let ex = u16::from_le_bytes([slice[0], slice[1]]) | access_flags_ex;
                    slice.copy_from_slice(&ex.to_le_bytes());
                }
            }
        }
    }

    fn apply_illegal_op(&mut self, index: usize, offset: usize) {
        let Some(region) = self.regions.get(index) else {
            return;
        };
        let Some(base) = region.block_offset else {
            return;
        };
        if let Some(byte) = self.data.get_mut(base + offset) {
            *byte |= flags::EXECUTE;
        }
        if let Some(ex_base) = region.block_ex_offset {
            let start = ex_base + offset * 2;
            if let Some(slice) = self.data.get_mut(start..start + 2) {
                let ex = u16::from_le_bytes([slice[0], slice[1]]) | flags_ex::ERROR_ILLEGAL_OPCODE;
                slice.copy_from_slice(&ex.to_le_bytes());
            }
        }
    }

    /// C `_mDebuggerAccessLoggerCallback`.
    pub fn instruction_callback(&mut self, info: &InstructionInfo) {
        let Some((index, offset)) = self.get_region(info.address, info.segment) else {
            return;
        };
        let Some(region) = self.regions.get(index) else {
            return;
        };
        let Some(base) = region.block_offset else {
            return;
        };
        let ex_base = region.block_ex_offset;
        let width = (info.width as usize).min(4);
        for i in 0..width {
            if let Some(byte) = self.data.get_mut(base + offset + i) {
                *byte |= flags::EXECUTE | info.flags[i];
            }
            if let Some(ex_base) = ex_base {
                let start = ex_base + (offset + i) * 2;
                if let Some(slice) = self.data.get_mut(start..start + 2) {
                    let ex = u16::from_le_bytes([slice[0], slice[1]]) | info.flags_ex[i];
                    slice.copy_from_slice(&ex.to_le_bytes());
                }
            }
        }
    }

    /// C `mDebuggerAccessLoggerCreateShadowFile`.
    ///
    /// Returns the bytes C writes to the destination file, or `None` when the
    /// region does not exist (including a negative region id).
    pub fn create_shadow_file<M: MemorySource>(
        &self,
        region_id: i32,
        source: &M,
        fill: u8,
    ) -> Option<Vec<u8>> {
        if region_id < 0 {
            return None;
        }
        let region_id = region_id as usize;
        let region = self.regions.get(region_id)?;
        let base = region.block_offset?;
        let size = region.size as usize;
        let mut out = vec![0u8; size];

        let mut segment = 0i32;
        let mut segment_address = region.start;
        let segment_end = region.end;
        for (i, byte) in out.iter_mut().enumerate() {
            if segment_address == region.segment_start && segment_address != region.start {
                segment += 1;
            }
            if segment_address == segment_end {
                segment_address = region.segment_start;
                segment += 1;
            }
            if self.data.get(base + i).copied().unwrap_or(0) != 0 {
                *byte = source.raw_read8(segment_address, segment);
            } else {
                *byte = fill;
            }
            segment_address = segment_address.wrapping_add(1);
        }
        Some(out)
    }
}

fn map_region(data: &[u8], region: &mut AccessRegion, info: &RegionInfo) -> bool {
    let file_end = data.len() as u64;
    let offset = info.file_offset;
    if offset < HEADER_SIZE as u64 {
        return false;
    }
    if file_end <= offset {
        return false;
    }
    if file_end < offset + region.size as u64 {
        return false;
    }
    region.block_offset = Some(offset as usize);

    if info.flags & region_flags::HAS_EX_BLOCK != 0 {
        let offset_ex = info.file_offset_ex;
        if offset_ex != 0 {
            if offset_ex < HEADER_SIZE as u64 {
                return false;
            }
            if file_end <= offset_ex {
                return false;
            }
            if file_end < offset_ex + region.size as u64 * 2 {
                return false;
            }
            region.block_ex_offset = Some(offset_ex as usize);
        }
    }
    true
}
