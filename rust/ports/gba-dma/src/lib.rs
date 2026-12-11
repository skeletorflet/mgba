#![forbid(unsafe_code)]
//! Rust port of mGBA's GBA DMA controller (`src/gba/dma.c`).
//!
//! The controller owns the four [`DmaChannel`]s and the active channel index exactly like the C
//! original. Everything outside the DMA unit lives behind the [`Gba`] trait: the IO register
//! file, memory loads and stores by width, waitstates, the timing scheduler, IRQ raising and the
//! EEPROM hooks used by ROM2 transfers.
//!
//! DMA transfers render through [`Dma::event`], the callback the C original installs in
//! `gba->memory.dmaEvent`. A host schedules that event through [`Gba::schedule_dma_event`] with
//! the delay computed by [`Dma::update`]; when the event fires the host calls [`Dma::event`].
//! Transfer timing (the `when` field of each channel) is kept in the same units as the host
//! clock, i.e. `mTimingCurrentTime`.

/// One GBA DMA channel, matching `struct GBADMA`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaChannel {
    /// The `DMAxCNT_HI` control register.
    pub reg: u16,
    /// The `DMAxSAD` source address.
    pub source: u32,
    /// The `DMAxDAD` destination address.
    pub dest: u32,
    /// The latched transfer count (1-0x4000, or 1-0x10000 for DMA3).
    pub count: i32,
    /// The next source address used by the transfer engine.
    pub next_source: u32,
    /// The next destination address used by the transfer engine.
    pub next_dest: u32,
    /// Remaining transfers; bit 31 marks the post-transfer completion event.
    pub next_count: i32,
    /// Absolute time the channel next needs servicing.
    pub when: i32,
    /// Cached per-transfer cycle count.
    pub cycles: i32,
    /// The last word or halfword read by the DMA engine (the open-bus / transfer register).
    pub latch: u32,
    /// Source address adjustment per transfer.
    pub source_offset: i32,
    /// Destination address adjustment per transfer.
    pub dest_offset: i32,
}

/// The kind of save hardware backing ROM2-exclusive space.
///
/// DMA transfers into ROM2-exclusive space become EEPROM writes when this is
/// [`SavedataKind::Eeprom`] or [`SavedataKind::Eeprom512`], and reads from it become EEPROM
/// reads. [`SavedataKind::Detect`] is promoted by the first such destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedataKind {
    None,
    Detect,
    Sram,
    Sram512,
    Flash512,
    Flash1m,
    Eeprom,
    Eeprom512,
}

impl SavedataKind {
    /// Whether the save hardware is an EEPROM variant.
    pub const fn is_eeprom(self) -> bool {
        matches!(self, SavedataKind::Eeprom | SavedataKind::Eeprom512)
    }
}

/// The emulator core interface the DMA controller talks to.
///
/// Methods mirror the fields and calls of `struct GBA` that `dma.c` uses. Memory access is by
/// the widths the controller requests; the host is responsible for applying open-bus semantics
/// outside the DMA unit.
pub trait Gba {
    /// Reads the 16-bit IO register at the given halfword index.
    fn io_read(&self, index: usize) -> u16;
    /// Writes the 16-bit IO register at the given halfword index.
    fn io_write(&mut self, index: usize, value: u16);

    /// Reads a halfword, zero-extended.
    fn load16(&mut self, address: u32) -> u32;
    /// Reads a word.
    fn load32(&mut self, address: u32) -> u32;
    /// Writes a halfword.
    fn store16(&mut self, address: u32, value: u16);
    /// Writes a word.
    fn store32(&mut self, address: u32, value: u32);

    /// The open-bus / transfer register value.
    fn bus(&self) -> u32;
    /// Updates the open-bus / transfer register value.
    fn set_bus(&mut self, value: u32);

    /// The current timing clock, in cycles.
    fn current_time(&self) -> i32;
    /// Schedules the DMA event `delay` cycles from now.
    fn schedule_dma_event(&mut self, delay: i32);
    /// Removes any scheduled DMA event.
    fn deschedule_dma_event(&mut self);
    /// Records the DMA event name, callback and priority (`GBADMAInit`).
    fn configure_dma_event(&mut self, priority: u32);

    /// The program counter of the CPU (`gba->cpu->gprs[ARM_PC]`).
    fn cpu_pc(&self) -> u32;
    /// The program counter captured when DMA started (`gba->dmaPC`).
    fn dma_pc(&self) -> u32;
    /// Stores the program counter captured when DMA started.
    fn set_dma_pc(&mut self, pc: u32);
    /// Sets or clears the CPU-blocked flag.
    fn set_cpu_blocked(&mut self, blocked: bool);
    /// Sets the `performingDMA` marker (`1 | channel << 1`, or 0).
    fn set_performing_dma(&mut self, value: i32);
    /// Switches the CPU memory access source between DMA and the previous source.
    fn set_dma_access(&mut self, active: bool);

    /// Raises `GBA_IRQ_DMA0 + channel`.
    fn raise_irq(&mut self, irq: u32, cycles_late: u32);

    /// The current video scanline.
    fn vcount(&self) -> u16;

    /// Sequential 32-bit waitstates for a memory region (`address >> 24`).
    fn waitstates_seq32(&self, region: usize) -> i32;
    /// Sequential 16-bit waitstates for a memory region.
    fn waitstates_seq16(&self, region: usize) -> i32;
    /// Non-sequential 32-bit waitstates for a memory region.
    fn waitstates_nonseq32(&self, region: usize) -> i32;
    /// Non-sequential 16-bit waitstates for a memory region.
    fn waitstates_nonseq16(&self, region: usize) -> i32;

    /// The current save hardware type.
    fn savedata_kind(&self) -> SavedataKind;
    /// Promotes auto-detect save hardware to EEPROM.
    fn init_eeprom(&mut self);
    /// Reads the next EEPROM halfword.
    fn read_eeprom(&mut self) -> u16;
    /// Writes an EEPROM halfword.
    fn write_eeprom(&mut self, value: u16, size: u32);
}

/// The serialized form of one channel, matching the `dma[i]` savestate fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChannelSavestate {
    pub next_source: u32,
    pub next_dest: u32,
    pub next_count: i32,
    pub when: u32,
}

/// The DMA-owned portion of a GBA savestate, matching `GBADMASerialize`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DmaSavestate {
    pub channels: [ChannelSavestate; 4],
    pub count: [u16; 4],
    pub transfer_register: u32,
    pub latches: [u32; 3],
    pub block_pc: u32,
}

// Memory map constants used by the controller.
const GBA_BASE_EWRAM: u32 = 0x0200_0000;
const GBA_BASE_ROM0: u32 = 0x0800_0000;
const GBA_BASE_SRAM: u32 = 0x0E00_0000;
const BASE_OFFSET: u32 = 24;
const GBA_REGION_ROM0: u32 = 0x8;
const GBA_REGION_ROM2_EX: u32 = 0xD;
const GBA_VIDEO_VERTICAL_PIXELS: u16 = 160;
const GBA_IRQ_DMA0: u32 = 8;

/// Per-channel source offsets for increment, decrement, fixed and increment-reload.
const DMA_OFFSET: [i32; 4] = [1, -1, 0, 1];
/// Source address masks applied on `DMAxSAD` writes.
const DMA_SRC_MASK: [u32; 4] = [0x07FF_FFFE, 0x0FFF_FFFE, 0x0FFF_FFFE, 0x0FFF_FFFE];
/// Destination address masks applied on `DMAxDAD` writes.
const DMA_DST_MASK: [u32; 4] = [0x07FF_FFFE, 0x07FF_FFFE, 0x07FF_FFFE, 0x0FFF_FFFE];

// GBADMARegister bit positions.
const DEST_CONTROL_BIT: u32 = 5;
const SRC_CONTROL_BIT: u32 = 7;
const REPEAT_BIT: u32 = 9;
const WIDTH_BIT: u32 = 10;
const TIMING_BIT: u32 = 12;
const DO_IRQ_BIT: u32 = 14;
const ENABLE_BIT: u32 = 15;

/// Destination address control: increment.
pub const GBA_DMA_INCREMENT: u16 = 0;
/// Destination/source address control: decrement.
pub const GBA_DMA_DECREMENT: u16 = 1;
/// Destination/source address control: fixed.
pub const GBA_DMA_FIXED: u16 = 2;
/// Destination address control: increment and reload.
pub const GBA_DMA_INCREMENT_RELOAD: u16 = 3;

/// DMA start timing: immediately.
pub const GBA_DMA_TIMING_NOW: u16 = 0;
/// DMA start timing: at VBlank.
pub const GBA_DMA_TIMING_VBLANK: u16 = 1;
/// DMA start timing: at HBlank.
pub const GBA_DMA_TIMING_HBLANK: u16 = 2;
/// DMA start timing: at display start (DMA3 audio).
pub const GBA_DMA_TIMING_CUSTOM: u16 = 3;

/// Byte offset of `DMA0CNT_LO` in the IO file.
pub const GBA_REG_DMA0CNT_LO: u32 = 0x0B8;
/// Distance between consecutive channels' DMA registers.
pub const GBA_DMA_REGISTER_STRIDE: u32 = 12;

/// Halfword index of `DMAxCNT_LO`.
pub const fn cnt_lo_index(dma: usize) -> usize {
    ((GBA_REG_DMA0CNT_LO + dma as u32 * GBA_DMA_REGISTER_STRIDE) >> 1) as usize
}

/// Halfword index of `DMAxCNT_HI`.
pub const fn cnt_hi_index(dma: usize) -> usize {
    (((GBA_REG_DMA0CNT_LO + 2) + dma as u32 * GBA_DMA_REGISTER_STRIDE) >> 1) as usize
}

/// Reads the destination address control field.
pub const fn dest_control(reg: u16) -> u16 {
    (reg >> DEST_CONTROL_BIT) & 3
}

/// Reads the source address control field.
pub const fn src_control(reg: u16) -> u16 {
    (reg >> SRC_CONTROL_BIT) & 3
}

/// Whether the channel repeats after its count expires.
pub const fn is_repeat(reg: u16) -> bool {
    reg & (1 << REPEAT_BIT) != 0
}

/// Whether the channel transfers 32-bit units.
pub const fn is_32bit(reg: u16) -> bool {
    reg & (1 << WIDTH_BIT) != 0
}

/// Reads the start timing field.
pub const fn timing(reg: u16) -> u16 {
    (reg >> TIMING_BIT) & 3
}

/// Whether the channel raises its IRQ when it finishes.
pub const fn is_do_irq(reg: u16) -> bool {
    reg & (1 << DO_IRQ_BIT) != 0
}

/// Whether the channel is enabled.
pub const fn is_enable(reg: u16) -> bool {
    reg & (1 << ENABLE_BIT) != 0
}

/// Clears the enable bit.
pub const fn clear_enable(reg: u16) -> u16 {
    reg & !(1 << ENABLE_BIT)
}

/// The four GBA DMA channels and the currently scheduled one.
///
/// Create with [`Dma::new`], bind the host's timing event with [`Dma::init`] once, then route
/// the host's scheduled DMA event back into [`Dma::event`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dma {
    pub channels: [DmaChannel; 4],
    /// Index of the channel owning the scheduled event, or -1.
    pub active_dma: i32,
}

impl Default for Dma {
    fn default() -> Self {
        Self::new()
    }
}

impl Dma {
    /// Priority of the DMA timing event (`GBADMAInit`).
    pub const EVENT_PRIORITY: u32 = 0x40;

    /// Creates a controller in the reset state.
    pub fn new() -> Self {
        let mut dma = Dma {
            channels: [DmaChannel::default(); 4],
            active_dma: -1,
        };
        dma.reset();
        dma
    }

    /// Configures the host's DMA event (`GBADMAInit`).
    pub fn init(&self, host: &mut impl Gba) {
        host.configure_dma_event(Self::EVENT_PRIORITY);
    }

    /// Resets every channel (`GBADMAReset`).
    pub fn reset(&mut self) {
        self.channels = [DmaChannel::default(); 4];
        for channel in &mut self.channels {
            channel.count = 0x4000;
            channel.latch = 0;
        }
        self.channels[3].count = 0x10000;
        self.active_dma = -1;
    }

    /// Writes a source address (`GBADMAWriteSAD`).
    pub fn write_sad(&mut self, dma: usize, address: u32) -> u32 {
        let source = address & DMA_SRC_MASK[dma];
        self.channels[dma].source = source;
        source
    }

    /// Writes a destination address (`GBADMAWriteDAD`).
    pub fn write_dad(&mut self, dma: usize, address: u32) -> u32 {
        let dest = address & DMA_DST_MASK[dma];
        self.channels[dma].dest = dest;
        dest
    }

    /// Reloads the transfer count from `DMAxCNT_LO` (`GBADMAReload`).
    pub fn reload(&mut self, host: &impl Gba, dma: usize) {
        let mut count = i32::from(host.io_read(cnt_lo_index(dma)));
        if dma == 3 {
            if count == 0 {
                count = 0x10000;
            }
        } else {
            count &= 0x3FFF;
            if count == 0 {
                count = 0x4000;
            }
        }
        self.channels[dma].count = count;
    }

    /// Writes a control register (`GBADMAWriteCNT_HI`), returning the value to store in IO.
    pub fn write_cnt_hi(&mut self, host: &mut impl Gba, dma: usize, control: u16) -> u16 {
        let was_enabled = is_enable(self.channels[dma].reg);
        let control = if dma < 3 {
            control & 0xF7E0
        } else {
            control & 0xFFE0
        };
        {
            let channel = &mut self.channels[dma];
            channel.reg = control;

            let width = 2u32 << u32::from(is_32bit(channel.reg));
            if channel.source >= GBA_BASE_ROM0 && channel.source < GBA_BASE_SRAM {
                channel.source_offset = width as i32;
            } else {
                channel.source_offset =
                    DMA_OFFSET[usize::from(src_control(channel.reg))] * width as i32;
            }
            channel.dest_offset = DMA_OFFSET[usize::from(dest_control(channel.reg))] * width as i32;

            if !was_enabled && is_enable(channel.reg) {
                channel.next_source = channel.source;
                channel.next_dest = channel.dest;
            }
        }
        if !was_enabled && is_enable(self.channels[dma].reg) {
            self.reload(host, dma);
            let width = 2u32 << u32::from(is_32bit(self.channels[dma].reg));
            {
                let channel = &mut self.channels[dma];
                channel.next_source &= width.wrapping_neg();
                channel.next_dest &= width.wrapping_neg();
            }
            if timing(self.channels[dma].reg) == GBA_DMA_TIMING_NOW {
                self.channels[dma].next_count = self.channels[dma].count;
                // DMAs take 3 cycles to start.
                self.channels[dma].when = host.current_time().wrapping_add(3);
                self.update(host);
            }
        }
        // The transfer may have changed this while the function was running.
        self.channels[dma].reg
    }

    /// Starts HBlank-timed channels (`GBADMARunHblank`).
    pub fn run_hblank(&mut self, host: &mut impl Gba, cycles: i32) {
        self.run_timed(host, cycles, GBA_DMA_TIMING_HBLANK, None);
    }

    /// Starts VBlank-timed channels (`GBADMARunVblank`).
    pub fn run_vblank(&mut self, host: &mut impl Gba, cycles: i32) {
        self.run_timed(host, cycles, GBA_DMA_TIMING_VBLANK, None);
    }

    /// Starts the display-start-timed channel, DMA3 (`GBADMARunDisplayStart`).
    pub fn run_display_start(&mut self, host: &mut impl Gba, cycles: i32) {
        self.run_timed(host, cycles, GBA_DMA_TIMING_CUSTOM, Some(3));
    }

    fn run_timed(&mut self, host: &mut impl Gba, cycles: i32, kind: u16, only: Option<usize>) {
        let mut found = false;
        let now = host.current_time();
        for (i, channel) in self.channels.iter_mut().enumerate() {
            if only.is_some_and(|only| only != i) {
                continue;
            }
            if is_enable(channel.reg) && timing(channel.reg) == kind {
                channel.when = now.wrapping_add(3).wrapping_add(cycles);
                if channel.next_count == 0 {
                    channel.next_count = channel.count;
                }
                found = true;
            }
        }
        if found {
            self.update(host);
        }
    }

    /// The scheduled DMA event callback (`_dmaEvent`).
    pub fn event(&mut self, host: &mut impl Gba, cycles_late: u32) {
        let active = self.active_dma;
        if active < 0 {
            return;
        }
        let dma = active as usize;
        if self.channels[dma].next_count == self.channels[dma].count {
            self.channels[dma].when = host.current_time();
        }
        if self.channels[dma].next_count & 0xFFFFF != 0 {
            self.service(host, dma);
        } else {
            self.channels[dma].next_count = 0;
            let mut no_repeat = !is_repeat(self.channels[dma].reg);
            no_repeat |= timing(self.channels[dma].reg) == GBA_DMA_TIMING_NOW;
            no_repeat |= active == 3
                && timing(self.channels[dma].reg) == GBA_DMA_TIMING_CUSTOM
                && host.vcount() == GBA_VIDEO_VERTICAL_PIXELS + 1;
            if no_repeat {
                self.channels[dma].reg = clear_enable(self.channels[dma].reg);

                // Clear the enable bit in memory.
                let index = cnt_hi_index(dma);
                let value = host.io_read(index) & 0x7FE0;
                host.io_write(index, value);
            } else {
                self.reload(host, dma);
            }
            if dest_control(self.channels[dma].reg) == GBA_DMA_INCREMENT_RELOAD {
                self.channels[dma].next_dest = self.channels[dma].dest;
            }
            if is_do_irq(self.channels[dma].reg) {
                host.raise_irq(GBA_IRQ_DMA0 + dma as u32, cycles_late);
            }
            self.update(host);
        }
    }

    /// Picks the next channel to service and schedules its event (`GBADMAUpdate`).
    pub fn update(&mut self, host: &mut impl Gba) {
        let current_time = host.current_time();
        let mut least_time = i32::MAX;
        self.active_dma = -1;
        for (i, channel) in self.channels.iter().enumerate() {
            if is_enable(channel.reg) && channel.next_count != 0 {
                let time = channel.when.wrapping_sub(current_time);
                if self.active_dma == -1 || time < least_time {
                    least_time = time;
                    self.active_dma = i as i32;
                }
            }
        }

        if self.active_dma >= 0 {
            let pc = host.cpu_pc();
            host.set_dma_pc(pc);
            host.deschedule_dma_event();
            let delay = self.channels[self.active_dma as usize]
                .when
                .wrapping_sub(current_time);
            host.schedule_dma_event(delay);
        } else {
            host.set_cpu_blocked(false);
        }
    }

    fn service(&mut self, host: &mut impl Gba, number: usize) {
        let mut info = self.channels[number];
        let width = 2u32 << u32::from(is_32bit(info.reg));
        let source = info.next_source;
        let dest = info.next_dest;
        let source_region = (source >> BASE_OFFSET) as usize;
        let dest_region = (dest >> BASE_OFFSET) as usize;
        let mut cycles: i32 = 2;

        host.set_cpu_blocked(true);
        host.set_performing_dma(1 | ((number as i32) << 1));
        host.set_dma_access(true);

        if info.count == info.next_count {
            if width == 4 {
                cycles = cycles
                    .wrapping_add(host.waitstates_nonseq32(source_region))
                    .wrapping_add(host.waitstates_nonseq32(dest_region));
                info.cycles = host
                    .waitstates_seq32(source_region)
                    .wrapping_add(host.waitstates_seq32(dest_region));
            } else {
                if source >= GBA_BASE_EWRAM {
                    info.latch = host.load32(source);
                }
                cycles = cycles
                    .wrapping_add(host.waitstates_nonseq16(source_region))
                    .wrapping_add(host.waitstates_nonseq16(dest_region));
                info.cycles = host
                    .waitstates_seq16(source_region)
                    .wrapping_add(host.waitstates_seq16(dest_region));
            }
        } else {
            cycles = cycles.wrapping_add(info.cycles);
        }
        info.when = info.when.wrapping_add(cycles);

        if width == 4 {
            if source >= GBA_BASE_EWRAM {
                info.latch = host.load32(source);
            }
            host.store32(dest, info.latch);
            host.set_bus(info.latch);
        } else {
            if source_region as u32 == GBA_REGION_ROM2_EX && host.savedata_kind().is_eeprom() {
                let value = u32::from(host.read_eeprom());
                info.latch = value | (value << 16);
            } else if source >= GBA_BASE_EWRAM {
                let value = host.load16(source);
                info.latch = value | (value << 16);
            }
            if dest_region as u32 == GBA_REGION_ROM2_EX {
                if host.savedata_kind() == SavedataKind::Detect {
                    host.init_eeprom();
                }
                if host.savedata_kind().is_eeprom() {
                    host.write_eeprom((info.latch & 0xFFFF) as u16, info.next_count as u32);
                }
            } else {
                host.store16(dest, (info.latch >> (8 * (dest & 2))) as u16);
            }
            host.set_bus((info.latch & 0xFFFF) | info.latch.wrapping_shl(16));
        }

        info.next_source = info.next_source.wrapping_add(info.source_offset as u32);
        info.next_dest = info.next_dest.wrapping_add(info.dest_offset as u32);
        if source_region as u32 != info.next_source >> BASE_OFFSET
            || dest_region as u32 != info.next_dest >> BASE_OFFSET
        {
            // Crossed a region boundary.
            if info.next_source >= GBA_BASE_ROM0 && info.next_source < GBA_BASE_SRAM {
                info.source_offset = width as i32;
            } else {
                info.source_offset = DMA_OFFSET[usize::from(src_control(info.reg))] * width as i32;
            }

            // Recalculate cached cycles.
            if width == 4 {
                info.cycles = host
                    .waitstates_seq32((info.next_source >> BASE_OFFSET) as usize)
                    .wrapping_add(host.waitstates_seq32((info.next_dest >> BASE_OFFSET) as usize));
            } else {
                info.cycles = host
                    .waitstates_seq16((info.next_source >> BASE_OFFSET) as usize)
                    .wrapping_add(host.waitstates_seq16((info.next_dest >> BASE_OFFSET) as usize));
            }
        }
        info.next_count = info.next_count.wrapping_sub(1);

        host.set_performing_dma(0);
        host.set_dma_access(false);

        for channel in self.channels.iter_mut() {
            if is_enable(channel.reg) && channel.next_count != 0 {
                let time = channel.when.wrapping_sub(info.when);
                if time < 0 {
                    channel.when = info.when;
                }
            }
        }

        if info.next_count == 0 {
            info.next_count |= i32::MIN;
            if source_region < GBA_REGION_ROM0 as usize || dest_region < GBA_REGION_ROM0 as usize {
                info.when = info.when.wrapping_add(2);
            }
        }
        self.channels[number] = info;
        self.update(host);
    }

    /// Recomputes the cached sequential cycle counts of enabled channels
    /// (`GBADMARecalculateCycles`).
    pub fn recalculate_cycles(&mut self, host: &impl Gba) {
        for channel in &mut self.channels {
            if !is_enable(channel.reg) {
                continue;
            }
            let source_region = (channel.next_source >> BASE_OFFSET) as usize;
            let dest_region = (channel.next_dest >> BASE_OFFSET) as usize;
            channel.cycles = if is_32bit(channel.reg) {
                host.waitstates_seq32(source_region)
                    .wrapping_add(host.waitstates_seq32(dest_region))
            } else {
                host.waitstates_seq16(source_region)
                    .wrapping_add(host.waitstates_seq16(dest_region))
            };
        }
    }

    /// Captures the DMA savestate fields (`GBADMASerialize`).
    pub fn serialize(&self, host: &impl Gba) -> DmaSavestate {
        DmaSavestate {
            channels: std::array::from_fn(|i| ChannelSavestate {
                next_source: self.channels[i].next_source,
                next_dest: self.channels[i].next_dest,
                next_count: self.channels[i].next_count,
                when: self.channels[i].when as u32,
            }),
            count: std::array::from_fn(|i| self.channels[i].count as u16),
            transfer_register: self.channels[0].latch,
            latches: [
                self.channels[1].latch,
                self.channels[2].latch,
                self.channels[3].latch,
            ],
            block_pc: host.dma_pc(),
        }
    }

    /// Restores the DMA savestate fields (`GBADMADeserialize`).
    pub fn deserialize(&mut self, host: &mut impl Gba, state: &DmaSavestate, version_magic: u32) {
        const MAGIC: u32 = 0x0100_0000;
        for i in 0..4 {
            let reg = host.io_read(cnt_hi_index(i));
            let saved = state.channels[i];
            self.channels[i].reg = reg;
            self.channels[i].next_source = saved.next_source;
            self.channels[i].next_dest = saved.next_dest;
            self.channels[i].next_count = saved.next_count;
            self.channels[i].when = saved.when as i32;
            let mut count = if version_magic >= MAGIC + 0xB {
                i32::from(state.count[i])
            } else {
                i32::from(host.io_read(cnt_lo_index(i)))
            };
            if i == 3 {
                if count == 0 {
                    count = 0x10000;
                }
            } else {
                count &= 0x3FFF;
                if count == 0 {
                    count = 0x4000;
                }
            }
            self.channels[i].count = count;

            let width = 2u32 << u32::from(is_32bit(reg));
            let channel = &mut self.channels[i];
            if channel.source >= GBA_BASE_ROM0 && channel.source < GBA_BASE_SRAM {
                channel.source_offset = width as i32;
            } else {
                channel.source_offset = DMA_OFFSET[usize::from(src_control(reg))] * width as i32;
            }
            channel.dest_offset = DMA_OFFSET[usize::from(dest_control(reg))] * width as i32;
        }

        self.channels[0].latch = state.transfer_register;
        if version_magic >= MAGIC + 0xA {
            self.channels[1].latch = state.latches[0];
            self.channels[2].latch = state.latches[1];
            self.channels[3].latch = state.latches[2];
        } else {
            self.channels[1].latch = self.channels[0].latch;
            self.channels[2].latch = self.channels[0].latch;
            self.channels[3].latch = self.channels[0].latch;
        }
        host.set_dma_pc(state.block_pc);

        self.recalculate_cycles(host);
        self.update(host);
    }
}
