//! Port of `src/gb/memory.c`.
//!
//! The C unit keeps two faces:
//!
//! - the **bus**, `GBLoad8`/`GBStore8`, which decodes every 4 KiB region, applies the open-bus
//!   latch for cart reads, the VRAM/OAM mode restrictions and the DMA bus conflicts;
//! - the **core cache**, `GBSetActiveRegion`/`GBCartLoad8`, which narrows a cart fetch to a
//!   bank pointer plus mask/end until the CPU leaves the range.
//!
//! [`Memory`] keeps the state `struct GBMemory` owns besides the MBC: working RAM and its bank,
//! the I/O page, HRAM, IE/IME, the cart open-bus latch, DMA/HDMA progress, and the active-region
//! descriptor. The rest of the machine is [`MemoryHost`].

/// `GB_BASE_CART_BANK0`.
pub const GB_BASE_CART_BANK0: u16 = 0x0000;
/// `GB_BASE_CART_BANK1`.
pub const GB_BASE_CART_BANK1: u16 = 0x4000;
/// `GB_BASE_CART_HALFBANK1`.
pub const GB_BASE_CART_HALFBANK1: u16 = 0x4000;
/// `GB_BASE_CART_HALFBANK2`.
pub const GB_BASE_CART_HALFBANK2: u16 = 0x6000;
/// `GB_BASE_VRAM`.
pub const GB_BASE_VRAM: u16 = 0x8000;
/// `GB_BASE_EXTERNAL_RAM`.
pub const GB_BASE_EXTERNAL_RAM: u16 = 0xA000;
/// `GB_BASE_EXTERNAL_RAM_HALFBANK0`.
pub const GB_BASE_EXTERNAL_RAM_HALFBANK0: u16 = 0xA000;
/// `GB_BASE_EXTERNAL_RAM_HALFBANK1`.
pub const GB_BASE_EXTERNAL_RAM_HALFBANK1: u16 = 0xB000;
/// `GB_BASE_WORKING_RAM_BANK0`.
pub const GB_BASE_WORKING_RAM_BANK0: u16 = 0xC000;
/// `GB_BASE_WORKING_RAM_BANK1`.
pub const GB_BASE_WORKING_RAM_BANK1: u16 = 0xD000;
/// `GB_BASE_OAM`.
pub const GB_BASE_OAM: u16 = 0xFE00;
/// `GB_BASE_UNUSABLE`.
pub const GB_BASE_UNUSABLE: u16 = 0xFEA0;
/// `GB_BASE_IO`.
pub const GB_BASE_IO: u16 = 0xFF00;
/// `GB_BASE_HRAM`.
pub const GB_BASE_HRAM: u16 = 0xFF80;
/// `GB_BASE_IE`.
pub const GB_BASE_IE: u16 = 0xFFFF;

/// `GB_SIZE_CART_BANK0`.
pub const GB_SIZE_CART_BANK0: usize = 0x4000;
/// `GB_SIZE_CART_HALFBANK`.
pub const GB_SIZE_CART_HALFBANK: usize = 0x2000;
/// `GB_SIZE_VRAM`.
pub const GB_SIZE_VRAM: usize = 0x4000;
/// `GB_SIZE_VRAM_BANK0`.
pub const GB_SIZE_VRAM_BANK0: usize = 0x2000;
/// `GB_SIZE_EXTERNAL_RAM`.
pub const GB_SIZE_EXTERNAL_RAM: usize = 0x2000;
/// `GB_SIZE_WORKING_RAM`.
pub const GB_SIZE_WORKING_RAM: usize = 0x8000;
/// `GB_SIZE_WORKING_RAM_BANK0`.
pub const GB_SIZE_WORKING_RAM_BANK0: usize = 0x1000;
/// `GB_SIZE_OAM`.
pub const GB_SIZE_OAM: usize = 0xA0;
/// `GB_SIZE_IO`.
pub const GB_SIZE_IO: usize = 0x80;
/// `GB_SIZE_HRAM`. Note that the C mask is `address & 0x7F`, hence the last HRAM byte is unused.
pub const GB_SIZE_HRAM: usize = 0x7F;

/// `GB_REG_IF`.
pub const GB_REG_IF: u8 = 0x0F;
/// `GB_REG_DMA`.
pub const GB_REG_DMA: u8 = 0x46;
/// `GB_REG_HDMA1`.
pub const GB_REG_HDMA1: u8 = 0x51;
/// `GB_REG_HDMA2`.
pub const GB_REG_HDMA2: u8 = 0x52;
/// `GB_REG_HDMA3`.
pub const GB_REG_HDMA3: u8 = 0x53;
/// `GB_REG_HDMA4`.
pub const GB_REG_HDMA4: u8 = 0x54;
/// `GB_REG_HDMA5`.
pub const GB_REG_HDMA5: u8 = 0x55;
/// `GB_REG_SVBK`.
pub const GB_REG_SVBK: u8 = 0x70;
/// `GB_REG_IE`, the register index the bus uses for `0xFFFF`.
pub const GB_REG_IE: u8 = 0xFF;

/// Scheduler priority of the DMA event (`0x40`).
pub const DMA_PRIORITY: u32 = 0x40;
/// Scheduler priority of the HDMA event (`0x41`).
pub const HDMA_PRIORITY: u32 = 0x41;

/// `enum GBModel`, kept as its numerical value so the C ordering comparisons carry over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GbModel(pub u8);

impl GbModel {
    /// `GB_MODEL_AUTODETECT`.
    pub const AUTODETECT: Self = Self(0xFF);
    /// `GB_MODEL_DMG`.
    pub const DMG: Self = Self(0x00);
    /// `GB_MODEL_SGB`.
    pub const SGB: Self = Self(0x20);
    /// `GB_MODEL_MGB`.
    pub const MGB: Self = Self(0x40);
    /// `GB_MODEL_SGB2`.
    pub const SGB2: Self = Self(0x60);
    /// `GB_MODEL_CGB`.
    pub const CGB: Self = Self(0x80);
    /// `GB_MODEL_SCGB`.
    pub const SCGB: Self = Self(0xA0);
    /// `GB_MODEL_AGB`.
    pub const AGB: Self = Self(0xC0);

    /// `gb->model >= GB_MODEL_CGB`.
    #[must_use]
    pub const fn is_cgb(self) -> bool {
        self.0 >= Self::CGB.0
    }
}

/// `enum GBMemoryBankControllerType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MbcType(pub i32);

impl MbcType {
    /// `GB_MBC_AUTODETECT`.
    pub const AUTODETECT: Self = Self(-1);
    /// `GB_MBC_NONE`.
    pub const NONE: Self = Self(0);
    /// `GB_MBC1`.
    pub const MBC1: Self = Self(1);
    /// `GB_MBC2`.
    pub const MBC2: Self = Self(2);
    /// `GB_MBC3`.
    pub const MBC3: Self = Self(3);
    /// `GB_MBC5`.
    pub const MBC5: Self = Self(5);
    /// `GB_MBC6`.
    pub const MBC6: Self = Self(6);
    /// `GB_MBC7`.
    pub const MBC7: Self = Self(7);
    /// `GB_MMM01`.
    pub const MMM01: Self = Self(0x10);
    /// `GB_HuC1`.
    pub const HUC1: Self = Self(0x11);
    /// `GB_HuC3`.
    pub const HUC3: Self = Self(0x12);
    /// `GB_POCKETCAM`.
    pub const POCKETCAM: Self = Self(0x13);
    /// `GB_TAMA5`.
    pub const TAMA5: Self = Self(0x14);
    /// `GB_M161`.
    pub const M161: Self = Self(0x15);
    /// `GB_MBC3_RTC`.
    pub const MBC3_RTC: Self = Self(0x103);
    /// `GB_MBC5_RUMBLE`.
    pub const MBC5_RUMBLE: Self = Self(0x105);
    /// `GB_UNL_NT_OLD_1`.
    pub const NT_OLD_1: Self = Self(0x210);
    /// `GB_UNL_NT_OLD_2`.
    pub const NT_OLD_2: Self = Self(0x211);
    /// `GB_UNL_NT_NEW`.
    pub const NT_NEW: Self = Self(0x212);
}

/// `enum mMemoryAccessSource`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MemoryAccessSource {
    /// `mACCESS_UNKNOWN`.
    Unknown = 0,
    /// `mACCESS_PROGRAM`.
    Program = 1,
    /// `mACCESS_DMA`.
    Dma = 2,
    /// `mACCESS_SYSTEM`.
    System = 3,
    /// `mACCESS_DECOMPRESS`.
    Decompress = 4,
    /// `mACCESS_COPY`.
    Copy = 5,
}

/// The pointer the SM83 core's cached cart fetch reads from.
///
/// The C unit stores raw `uint8_t*`; a port cannot, so the view plus [`MemoryHost`] accessors
/// stand in for `romBase`, `romBank`, `romBank1`, `_yankBuffer` and `_blockedRegion`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActiveView {
    /// `activeRegion == NULL`: the cache has never been filled.
    None,
    /// `memory->romBase` (boot ROM or cart bank 0).
    RomBase,
    /// `memory->romBank` (the switched bank).
    RomBank,
    /// `memory->romBank1` (MBC6 / NT "new" split mode).
    RomBank1,
    /// `_yankBuffer`: a one-byte `0xFF` buffer.
    Yank,
    /// `_blockedRegion`: a one-byte `0xFF` buffer used during OAM DMA.
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CpuLoad {
    Bus,
    Cart,
}

/// One `mTimingEvent` without the scheduler links.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// `event.when`, absolute in master cycles.
    pub when: i32,
    /// Whether the event is currently linked into the scheduler.
    pub scheduled: bool,
}

/// The machine the bus runs on. Replaces the `struct GB*` the C unit reaches through.
///
/// Every method maps to a field or callback memory.c dereferences:
///
/// - `model`/`double_speed`/`cpu_pc`/`t_multiplier`: `gb->model`, `gb->doubleSpeed`,
///   `cpu->pc`, `cpu->tMultiplier`;
/// - the ROM accessors: `memory->romBase`, `memory->romBank`, `memory->romBank1`,
///   `memory->rom`, `memory->romSize`;
/// - `mbc_*`: `memory->mbcType`, `memory->mbcRead`/`mbcWrite` and the
///   `mbcReadBank0`/`mbcReadBank1`/`mbcReadHigh`/`mbcWriteHigh` pair;
/// - `sram_*`/`rtc_*`: `memory->sram`, `sramBank`, `sramAccess`, `directSramAccess`,
///   `rtcAccess`, `rtcRegs`, `activeRtcReg`;
/// - `video_*`/`vram_*`/`oam_*`: `gb->video.mode`, `vram`, `vramBank`, `vramCurrentBank`,
///   `oam.raw` and the renderer's `writeVRAM`/`writeOAM`;
/// - I/O: `GBIORead`/`GBIOWrite`, minus the registers this unit owns (IE, DMA, HDMA5, SVBK);
/// - `update_irqs`/`set_cpu_blocked`/`access_source`: `GBUpdateIRQs`, `gb->cpuBlocked`,
///   `cpu->memory.accessSource`.
pub trait MemoryHost {
    /// `gb->model`.
    fn model(&self) -> GbModel;
    /// `gb->doubleSpeed` (0 or 1).
    fn double_speed(&self) -> u32;
    /// `cpu->pc`.
    fn cpu_pc(&self) -> u16;
    /// `cpu->tMultiplier`.
    fn t_multiplier(&self) -> i32;

    /// `memory->romSize`.
    fn rom_size(&self) -> usize;
    /// `memory->romBase[offset]`.
    fn read_rom_base(&self, offset: usize) -> u8;
    /// `memory->romBank[offset]`.
    fn read_rom_bank(&self, offset: usize) -> u8;
    /// `memory->romBank1[offset]`.
    fn read_rom_bank1(&self, offset: usize) -> u8;
    /// `memory->rom[offset]` (`GBView8`/`GBPatch8`).
    fn read_rom(&self, offset: usize) -> u8;
    /// `_pristineCow`: make the cartridge image writable before a patch.
    fn make_rom_writable(&mut self);
    /// Patch `memory->romBase[offset]`, returning the old byte.
    fn patch_rom_base(&mut self, offset: usize, value: u8) -> u8;
    /// Patch `memory->romBank[offset]`, returning the old byte.
    fn patch_rom_bank(&mut self, offset: usize, value: u8) -> u8;
    /// Patch `memory->rom[offset]`, returning the old byte.
    fn patch_rom(&mut self, offset: usize, value: u8) -> u8;

    /// `memory->mbcType`.
    fn mbc_type(&self) -> MbcType;
    /// `memory->mbcReadBank0`.
    fn mbc_read_bank0(&self) -> bool;
    /// `memory->mbcReadBank1`.
    fn mbc_read_bank1(&self) -> bool;
    /// `memory->mbcReadHigh`.
    fn mbc_read_high(&self) -> bool;
    /// `memory->mbcWriteHigh`.
    fn mbc_write_high(&self) -> bool;
    /// `memory->mbcRead != NULL`.
    fn has_mbc_read(&self) -> bool;
    /// `memory->mbcState.ntNew.splitMode`; false for every other MBC.
    fn nt_new_split(&self) -> bool;
    /// `memory->cartBusDecay`.
    fn cart_bus_decay(&self) -> i32;
    /// `memory->currentBank` (`GBCurrentSegment`).
    fn current_bank(&self) -> i32;
    /// `memory->mbcRead(memory, address)`.
    fn mbc_read(&mut self, address: u16) -> u8;
    /// `memory->mbcWrite(gb, address, value)`.
    fn mbc_write(&mut self, address: u16, value: u8);
    /// `GBMBCReset`: reset the bank controller and cartridge mapping.
    fn mbc_reset(&mut self);

    /// `memory->sram != NULL`: the size is zero when no save RAM is mapped.
    fn sram_size(&self) -> usize;
    /// `memory->sramAccess`.
    fn sram_access(&self) -> bool;
    /// `memory->directSramAccess`.
    fn direct_sram_access(&self) -> bool;
    /// `memory->sramCurrentBank`.
    fn sram_current_bank(&self) -> i32;
    /// `memory->sramBank[offset]`.
    fn read_sram_bank(&self, offset: usize) -> u8;
    /// `memory->sramBank[offset] = value`.
    fn write_sram_bank(&mut self, offset: usize, value: u8);
    /// `memory->sram[offset]`.
    fn read_sram(&self, offset: usize) -> u8;
    /// `gb->sramDirty |= mSAVEDATA_DIRT_NEW`.
    fn mark_sram_dirty(&mut self);

    /// `memory->rtcAccess`.
    fn rtc_access(&self) -> bool;
    /// `memory->rtcRegs[register]`.
    fn read_rtc(&self, register: usize) -> u8;
    /// `memory->rtcRegs[register] = value`.
    fn write_rtc(&mut self, register: usize, value: u8);
    /// `memory->activeRtcReg`.
    fn active_rtc_register(&self) -> usize;

    /// `gb->video.mode`.
    fn video_mode(&self) -> i32;
    /// `gb->video.vramCurrentBank`.
    fn vram_current_bank(&self) -> i32;
    /// `gb->video.vramBank[offset]`.
    fn read_vram_bank(&self, offset: usize) -> u8;
    /// `gb->video.vramBank[offset] = value`.
    fn write_vram_bank(&mut self, offset: usize, value: u8);
    /// `gb->video.vram[offset]`.
    fn read_vram(&self, offset: usize) -> u8;
    /// `gb->video.vram[offset] = value`.
    fn write_vram(&mut self, offset: usize, value: u8);
    /// `renderer->writeVRAM(renderer, address)`.
    fn notify_vram_write(&mut self, address: u16);
    /// `gb->video.oam.raw[offset]`.
    fn read_oam(&self, offset: usize) -> u8;
    /// `gb->video.oam.raw[offset] = value`.
    fn write_oam(&mut self, offset: usize, value: u8);
    /// `renderer->writeOAM(renderer, offset)`.
    fn notify_oam_write(&mut self, offset: u16);

    /// `GBIORead` for registers below `0x80`; IE is handled by [`Memory`].
    fn read_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8) -> u8;
    /// `GBIOWrite` for registers below `0x80`; IE, DMA, HDMA5 and SVBK are handled by
    /// [`Memory`].
    fn write_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8, value: u8);
    /// `GBUpdateIRQs`.
    fn update_irqs(&mut self);
    /// The host's mirror of `gb->memory.ie` changed (`gb->memory.ie = value`).
    ///
    /// The bus owns IE, but `GBUpdateIRQs` reads it from the machine, so the machine copy must
    /// follow the write before [`Self::update_irqs`] runs.
    fn set_ie(&mut self, value: u8) {
        let _ = value;
    }
    /// `gb->cpuBlocked = value`.
    fn set_cpu_blocked(&mut self, blocked: bool);
    /// `cpu->memory.accessSource`.
    fn access_source(&self) -> MemoryAccessSource;
    /// `cpu->memory.accessSource = source`.
    fn set_access_source(&mut self, source: MemoryAccessSource);

    /// `mTiming::relativeCycles`: the CPU's offset from the scheduler master clock.
    fn cycle_delta(&self) -> i32;

    /// Reads the cached active region (`activeRegion[mask]`). `Yank`/`Blocked` read `0xFF`.
    fn read_active(&self, view: ActiveView, offset: usize) -> u8 {
        match view {
            ActiveView::RomBase => self.read_rom_base(offset),
            ActiveView::RomBank => self.read_rom_bank(offset),
            ActiveView::RomBank1 => self.read_rom_bank1(offset),
            ActiveView::None | ActiveView::Yank | ActiveView::Blocked => 0xFF,
        }
    }
}

/// `struct GBMemory` minus the cart controller, scheduler nodes and machine pointers.
pub struct Memory {
    /// `wram`, 8 banks of 4 KiB.
    pub wram: Box<[u8; GB_SIZE_WORKING_RAM]>,
    /// `wramCurrentBank`.
    pub wram_current_bank: i32,
    /// `io`.
    pub io: [u8; GB_SIZE_IO],
    /// `ime`.
    pub ime: bool,
    /// `ie`.
    pub ie: u8,
    /// `hram`.
    pub hram: [u8; GB_SIZE_HRAM],

    /// `cartBusPc`.
    pub cart_bus_pc: u16,
    /// `cartBus`.
    pub cart_bus: u8,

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

    /// `activeRegion` view.
    pub active_view: ActiveView,
    /// `activeMask`.
    pub active_mask: u16,
    /// `activeRegionEnd`.
    pub active_region_end: u16,
    cpu_load: CpuLoad,

    /// `mTiming::masterCycles` of the machine around this unit.
    pub master_cycles: i32,
    dma_event: Event,
    hdma_event: Event,
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Memory {
    /// `GBMemoryInit` plus the fresh allocation `GBMemoryReset` performs.
    #[must_use]
    pub fn new() -> Self {
        Self {
            wram: Box::new([0; GB_SIZE_WORKING_RAM]),
            wram_current_bank: 0,
            io: [0; GB_SIZE_IO],
            ime: false,
            ie: 0,
            hram: [0; GB_SIZE_HRAM],
            cart_bus_pc: 0,
            cart_bus: 0,
            dma_source: 0,
            dma_dest: 0,
            dma_remaining: 0,
            hdma_source: 0,
            hdma_dest: 0,
            hdma_remaining: 0,
            is_hdma: false,
            active_view: ActiveView::None,
            active_mask: 0,
            active_region_end: 0,
            cpu_load: CpuLoad::Bus,
            master_cycles: 0,
            dma_event: Event::default(),
            hdma_event: Event::default(),
        }
    }

    /// `GBMemoryReset`.
    ///
    /// CGB working RAM is prefilled with the alternating pattern banks 0/1/3/6/7 receive;
    /// the skipped banks stay at the zeroes `anonymousMemoryMap` guarantees.
    pub fn reset(&mut self, host: &mut impl MemoryHost) {
        fill_wram(&mut self.wram, host.model());
        self.switch_wram_bank(1);
        self.ime = false;
        self.ie = 0;

        self.dma_remaining = 0;
        self.dma_source = 0;
        self.dma_dest = 0;
        self.hdma_remaining = 0;
        self.hdma_source = 0;
        self.hdma_dest = 0;
        self.is_hdma = false;

        // mTimingClear runs before GBMemoryReset in GBReset.
        self.master_cycles = 0;
        self.dma_event.scheduled = false;
        self.hdma_event.scheduled = false;

        host.set_access_source(MemoryAccessSource::Unknown);

        self.hram = [0; GB_SIZE_HRAM];

        // GBMBCReset owns the bank controller; these two latches live in the memory struct.
        self.cart_bus = 0xFF;
        self.cart_bus_pc = 0;
        host.mbc_reset();
    }

    /// `GBMemorySwitchWramBank`.
    pub fn switch_wram_bank(&mut self, bank: i32) {
        let mut bank = bank & 7;
        if bank == 0 {
            bank = 1;
        }
        self.wram_current_bank = bank;
    }

    #[must_use]
    fn wram_bank_index(&self, address: u16) -> usize {
        self.wram_current_bank as usize * GB_SIZE_WORKING_RAM_BANK0
            + (address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1))
    }

    fn wram_bank(&self, address: u16) -> u8 {
        self.wram[self.wram_bank_index(address)]
    }

    fn set_wram_bank(&mut self, address: u16, value: u8) {
        let index = self.wram_bank_index(address);
        self.wram[index] = value;
    }

    #[must_use]
    fn wram0(&self, address: u16) -> u8 {
        self.wram[address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1)]
    }

    fn set_wram0(&mut self, address: u16, value: u8) {
        let index = address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1);
        self.wram[index] = value;
    }

    /// `GBCurrentSegment`.
    #[must_use]
    pub fn current_segment(&self, host: &impl MemoryHost, address: u16) -> i32 {
        match address >> 12 {
            0x0..=0x3 => 0,
            0x4..=0x7 => host.current_bank(),
            0x8..=0x9 => host.vram_current_bank(),
            0xA..=0xB => host.sram_current_bank(),
            0xC | 0xE => 0,
            0xD => self.wram_current_bank,
            _ => 0,
        }
    }

    /// `GBSetActiveRegion`.
    ///
    /// Selects the cached cart view and applies the DMA bus conflict, which can replace any
    /// view with the blocked buffer.
    pub fn set_active_region(&mut self, host: &impl MemoryHost, address: u16) {
        match address >> 12 {
            0x0..=0x3 => {
                if host.mbc_read_bank0() {
                    self.cpu_load = CpuLoad::Bus;
                } else {
                    self.cpu_load = CpuLoad::Cart;
                    self.active_view = ActiveView::RomBase;
                    self.active_region_end = GB_BASE_CART_BANK1;
                    self.active_mask = (GB_SIZE_CART_BANK0 - 1) as u16;
                    if host.rom_size() < GB_SIZE_CART_BANK0 {
                        if address as usize >= host.rom_size() {
                            self.active_view = ActiveView::Yank;
                            self.active_mask = 0;
                        } else {
                            self.active_region_end = host.rom_size() as u16;
                        }
                    }
                }
            }
            0x4..=0x7 => {
                if host.mbc_read_bank1() {
                    self.cpu_load = CpuLoad::Bus;
                } else {
                    self.cpu_load = CpuLoad::Cart;
                    if host.mbc_type() != MbcType::MBC6
                        && !(host.mbc_type() == MbcType::NT_NEW && host.nt_new_split())
                    {
                        self.active_view = ActiveView::RomBank;
                        self.active_region_end = GB_BASE_VRAM;
                        self.active_mask = (GB_SIZE_CART_BANK0 - 1) as u16;
                    } else {
                        self.active_mask = (GB_SIZE_CART_HALFBANK - 1) as u16;
                        if address & 0x2000 != 0 {
                            self.active_view = ActiveView::RomBank1;
                            self.active_region_end = GB_BASE_VRAM;
                        } else {
                            self.active_view = ActiveView::RomBank;
                            self.active_region_end = GB_BASE_CART_BANK1 + 0x2000;
                        }
                    }
                    if host.rom_size() < GB_SIZE_CART_BANK0 * 2 {
                        if address as usize >= host.rom_size() {
                            self.active_view = ActiveView::Yank;
                            self.active_mask = 0;
                        } else {
                            self.active_region_end = host.rom_size() as u16;
                        }
                    }
                }
            }
            _ => {
                self.cpu_load = CpuLoad::Bus;
                self.cart_bus = 0xFF;
            }
        }
        if self.dma_remaining != 0 {
            let block = if host.model() < GbModel::CGB {
                &OAM_BLOCK_DMG
            } else {
                &OAM_BLOCK_CGB
            };
            let dma_bus = block[(self.dma_source >> 13) as usize];
            let access_bus = block[(address >> 13) as usize];
            if (dma_bus != Bus::Cpu && dma_bus == access_bus)
                || (GB_BASE_OAM..GB_BASE_UNUSABLE).contains(&address)
            {
                self.active_view = ActiveView::Blocked;
                self.active_mask = 0;
            }
        }
    }

    /// `cpu->memory.cpuLoad8`: `GBLoad8` or `GBCartLoad8`, whichever was installed.
    pub fn cpu_load8(&mut self, host: &mut impl MemoryHost, address: u16) -> u8 {
        match self.cpu_load {
            CpuLoad::Bus => self.load8(host, address),
            CpuLoad::Cart => self.cart_load8(host, address),
        }
    }

    /// `GBCartLoad8`.
    pub fn cart_load8(&mut self, host: &mut impl MemoryHost, address: u16) -> u8 {
        if address >= self.active_region_end {
            self.set_active_region(host, address);
            return self.cpu_load8(host, address);
        }
        self.cart_bus_pc = address;
        let value = host.read_active(self.active_view, (address & self.active_mask) as usize);
        self.cart_bus = value;
        value
    }

    /// Seeds the active-region cache directly (deserialization/resume).
    pub fn set_active_region_state(
        &mut self,
        view: ActiveView,
        mask: u16,
        end: u16,
        cart_load: bool,
    ) {
        self.active_view = view;
        self.active_mask = mask;
        self.active_region_end = end;
        self.cpu_load = if cart_load {
            CpuLoad::Cart
        } else {
            CpuLoad::Bus
        };
    }

    /// Whether `cpuLoad8` currently takes the cached cart path (`GBCartLoad8`).
    #[must_use]
    pub fn cart_load_installed(&self) -> bool {
        self.cpu_load == CpuLoad::Cart
    }

    /// `GBLoad8`.
    pub fn load8(&mut self, host: &mut impl MemoryHost, address: u16) -> u8 {
        if self.dma_remaining != 0 {
            let block = if host.model() < GbModel::CGB {
                &OAM_BLOCK_DMG
            } else {
                &OAM_BLOCK_CGB
            };
            let dma_bus = block[(self.dma_source >> 13) as usize];
            let access_bus = block[(address >> 13) as usize];
            if dma_bus != Bus::Cpu && dma_bus == access_bus {
                return 0xFF;
            }
            if (GB_BASE_OAM..GB_BASE_IO).contains(&address) {
                return 0xFF;
            }
        }
        match address >> 12 {
            0x0..=0x3 => {
                self.cart_bus = if address as usize >= host.rom_size() {
                    0xFF
                } else if host.mbc_read_bank0() {
                    host.mbc_read(address)
                } else {
                    host.read_rom_base((address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize)
                };
                self.cart_bus_pc = host.cpu_pc();
                self.cart_bus
            }
            0x6 | 0x7
                if host.mbc_type() == MbcType::MBC6
                    || (host.mbc_type() == MbcType::NT_NEW && host.nt_new_split()) =>
            {
                self.cart_bus =
                    host.read_rom_bank1((address & (GB_SIZE_CART_HALFBANK - 1) as u16) as usize);
                self.cart_bus_pc = host.cpu_pc();
                self.cart_bus
            }
            0x4..=0x7 => self.load_rom_bank(host, address),
            0x8 | 0x9 => {
                if host.video_mode() != 3 {
                    host.read_vram_bank((address & (GB_SIZE_VRAM_BANK0 - 1) as u16) as usize)
                } else {
                    0xFF
                }
            }
            0xA | 0xB => {
                if host.rtc_access() {
                    let register = host.active_rtc_register();
                    self.cart_bus = host.read_rtc(register);
                } else if host.has_mbc_read() {
                    self.cart_bus = host.mbc_read(address);
                } else if host.sram_access() && host.sram_size() > 0 {
                    self.cart_bus =
                        host.read_sram_bank((address & (GB_SIZE_EXTERNAL_RAM - 1) as u16) as usize);
                } else if host.mbc_type() == MbcType::HUC3 {
                    // TODO(mGBA): Is this supposed to be the current SRAM bank?
                    self.cart_bus = 0x01;
                } else {
                    let pc = host.cpu_pc() as i32;
                    let elapsed = host
                        .t_multiplier()
                        .wrapping_mul(pc.wrapping_sub(self.cart_bus_pc as i32));
                    if elapsed >= host.cart_bus_decay() {
                        self.cart_bus = 0xFF;
                    }
                }
                self.cart_bus_pc = host.cpu_pc();
                self.cart_bus
            }
            0xC | 0xE => {
                if host.mbc_read_high() {
                    let _ = host.mbc_read(address);
                }
                self.wram0(address)
            }
            0xD => {
                if host.mbc_read_high() {
                    let _ = host.mbc_read(address);
                }
                self.wram_bank(address)
            }
            _ => {
                if address < GB_BASE_OAM {
                    return self.wram_bank(address);
                }
                if address < GB_BASE_UNUSABLE {
                    return if host.video_mode() < 2 {
                        host.read_oam((address & 0xFF) as usize)
                    } else {
                        0xFF
                    };
                }
                if address < GB_BASE_IO {
                    return 0xFF;
                }
                if address < GB_BASE_HRAM {
                    return self.io_read(host, u32::from(address & (GB_SIZE_IO - 1) as u16));
                }
                if address < GB_BASE_IE {
                    return self.hram[(address & GB_SIZE_HRAM as u16) as usize];
                }
                self.io_read(host, GB_REG_IE as u32)
            }
        }
    }

    fn load_rom_bank(&mut self, host: &mut impl MemoryHost, address: u16) -> u8 {
        self.cart_bus = if address as usize >= host.rom_size() {
            0xFF
        } else if host.mbc_read_bank1() {
            host.mbc_read(address)
        } else {
            host.read_rom_bank((address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize)
        };
        self.cart_bus_pc = host.cpu_pc();
        self.cart_bus
    }

    /// `GBStore8`.
    pub fn store8(&mut self, host: &mut impl MemoryHost, address: u16, value: u8) {
        if self.dma_remaining != 0 {
            let block = if host.model() < GbModel::CGB {
                &OAM_BLOCK_DMG
            } else {
                &OAM_BLOCK_CGB
            };
            let dma_bus = block[(self.dma_source >> 13) as usize];
            let access_bus = block[(address >> 13) as usize];
            if dma_bus != Bus::Cpu && dma_bus == access_bus {
                return;
            }
            if (GB_BASE_OAM..GB_BASE_UNUSABLE).contains(&address) {
                return;
            }
        }
        match address >> 12 {
            0x0..=0x7 => {
                host.mbc_write(address, value);
                self.set_active_region(host, host.cpu_pc());
            }
            0x8 | 0x9 => {
                if host.video_mode() != 3 {
                    let offset = address & (GB_SIZE_VRAM_BANK0 - 1) as u16;
                    // C: (address & 0x1FFF) | (GB_SIZE_VRAM_BANK0 * vramCurrentBank), as uint16_t.
                    let notify = ((offset as i32)
                        | (GB_SIZE_VRAM_BANK0 as i32 * host.vram_current_bank()))
                        as u16;
                    host.notify_vram_write(notify);
                    host.write_vram_bank(offset as usize, value);
                }
            }
            0xA | 0xB => {
                if host.rtc_access() {
                    let register = host.active_rtc_register();
                    host.write_rtc(register, value);
                } else if host.sram_access() && host.sram_size() > 0 && host.direct_sram_access() {
                    let offset = (address & (GB_SIZE_EXTERNAL_RAM - 1) as u16) as usize;
                    if host.read_sram_bank(offset) != value {
                        host.write_sram_bank(offset, value);
                        host.mark_sram_dirty();
                    }
                } else {
                    host.mbc_write(address, value);
                }
            }
            0xC | 0xE => {
                if host.mbc_write_high() {
                    host.mbc_write(address, value);
                }
                self.set_wram0(address, value);
            }
            0xD => {
                if host.mbc_write_high() {
                    host.mbc_write(address, value);
                }
                self.set_wram_bank(address, value);
            }
            _ => {
                if address < GB_BASE_OAM {
                    self.set_wram_bank(address, value);
                } else if address < GB_BASE_UNUSABLE {
                    if host.video_mode() < 2 {
                        let offset = (address & 0xFF) as usize;
                        host.write_oam(offset, value);
                        host.notify_oam_write(offset as u16);
                    }
                } else if address < GB_BASE_IO {
                    // Unusable memory: the C unit logs and drops the write.
                } else if address < GB_BASE_HRAM {
                    self.io_write(host, (address & (GB_SIZE_IO - 1) as u16) as u32, value);
                } else if address < GB_BASE_IE {
                    self.hram[(address & GB_SIZE_HRAM as u16) as usize] = value;
                } else {
                    self.io_write(host, GB_REG_IE as u32, value);
                }
            }
        }
    }

    /// `GBIORead`.
    pub fn io_read(&mut self, host: &mut impl MemoryHost, register: u32) -> u8 {
        if register == GB_REG_IE as u32 {
            return self.ie;
        }
        if register < GB_SIZE_IO as u32 {
            let io = &mut self.io;
            return host.read_io(io, register as u8);
        }
        0xFF
    }

    /// `GBIOWrite`, including the registers this unit owns: DMA, HDMA5, SVBK and IE.
    pub fn io_write(&mut self, host: &mut impl MemoryHost, register: u32, value: u8) {
        match register {
            r if r == GB_REG_IE as u32 => {
                self.ie = value;
                host.set_ie(value);
                host.update_irqs();
            }
            r if r == GB_REG_DMA as u32 => {
                self.dma(host, u16::from(value) << 8);
                self.io[GB_REG_DMA as usize] = value;
            }
            r if r == GB_REG_HDMA5 as u32 && host.model().is_cgb() => {
                let value = self.write_hdma5(host, value);
                self.io[GB_REG_HDMA5 as usize] = value;
            }
            r if r == GB_REG_SVBK as u32 && host.model().is_cgb() => {
                self.switch_wram_bank(i32::from(value));
                self.io[GB_REG_SVBK as usize] = value & 7;
            }
            r if r < GB_SIZE_IO as u32 => {
                let io = &mut self.io;
                host.write_io(io, r as u8, value);
            }
            _ => {}
        }
    }

    /// `GBMemoryDMA`.
    pub fn dma(&mut self, host: &mut impl MemoryHost, mut base: u16) {
        if base >= 0xE000 {
            base &= 0xDFFF;
        }
        self.dma_event.scheduled = false;
        self.schedule_dma(host, 8 * (2 - host.double_speed() as i32));
        self.dma_source = base;
        self.dma_dest = 0;
        self.dma_remaining = 0xA0;
    }

    /// `GBMemoryWriteHDMA5`; the caller stores the returned value in `io[0x55]`.
    pub fn write_hdma5(&mut self, host: &mut impl MemoryHost, value: u8) -> u8 {
        self.hdma_source = u16::from(self.io[GB_REG_HDMA1 as usize]) << 8;
        self.hdma_source |= u16::from(self.io[GB_REG_HDMA2 as usize]);
        self.hdma_dest = u16::from(self.io[GB_REG_HDMA3 as usize]) << 8;
        self.hdma_dest |= u16::from(self.io[GB_REG_HDMA4 as usize]);
        self.hdma_source &= 0xFFF0;
        if self.hdma_source >= 0x8000 && self.hdma_source < 0xA000 {
            // Invalid HDMA source; the transfer is not started.
            return value | 0x80;
        }
        self.hdma_dest &= 0x1FF0;
        self.hdma_dest |= 0x8000;
        let was_hdma = self.is_hdma;
        self.is_hdma = value & 0x80 != 0;
        if (!was_hdma && !self.is_hdma) || host.video_mode() == 0 {
            if self.is_hdma {
                self.hdma_remaining = 0x10;
            } else {
                self.hdma_remaining = (i32::from(value & 0x7F) + 1) * 0x10;
            }
            host.set_cpu_blocked(true);
            self.schedule_hdma(host, 0);
        }
        value & 0x7F
    }

    /// `GBView8`.
    #[must_use]
    pub fn view8(&mut self, host: &mut impl MemoryHost, address: u16, segment: i32) -> u8 {
        match address >> 12 {
            0x0..=0x3 => host.read_rom_base((address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize),
            0x4..=0x7 => {
                if segment < 0 {
                    host.read_rom_bank((address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize)
                } else if (segment as usize) * GB_SIZE_CART_BANK0 < host.rom_size() {
                    host.read_rom(
                        (address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize
                            + segment as usize * GB_SIZE_CART_BANK0,
                    )
                } else {
                    0xFF
                }
            }
            0x8 | 0x9 => {
                if segment < 0 {
                    host.read_vram_bank((address & (GB_SIZE_VRAM_BANK0 - 1) as u16) as usize)
                } else if segment == 1 && host.model() < GbModel::CGB {
                    0xFF
                } else if segment < 2 {
                    host.read_vram(
                        (address & (GB_SIZE_VRAM_BANK0 - 1) as u16) as usize
                            + segment as usize * GB_SIZE_VRAM_BANK0,
                    )
                } else {
                    0xFF
                }
            }
            0xA | 0xB => {
                if host.rtc_access() {
                    let register = host.active_rtc_register();
                    host.read_rtc(register)
                } else if host.sram_access() {
                    if host.sram_size() > 0 {
                        if segment < 0 {
                            host.read_sram_bank(
                                (address & (GB_SIZE_EXTERNAL_RAM - 1) as u16) as usize,
                            )
                        } else if (segment as usize) * GB_SIZE_EXTERNAL_RAM < host.sram_size() {
                            host.read_sram(
                                (address & (GB_SIZE_EXTERNAL_RAM - 1) as u16) as usize
                                    + segment as usize * GB_SIZE_EXTERNAL_RAM,
                            )
                        } else {
                            0xFF
                        }
                    } else {
                        0xFF
                    }
                } else if host.has_mbc_read() {
                    host.mbc_read(address)
                } else if host.mbc_type() == MbcType::HUC3 {
                    // TODO(mGBA): Is this supposed to be the current SRAM bank?
                    0x01
                } else {
                    0xFF
                }
            }
            0xC | 0xE => self.wram0(address),
            0xD => {
                if segment < 0 {
                    return self.wram_bank(address);
                }
                if segment < 8 {
                    let mut segment = segment;
                    if segment == 0 {
                        segment = 1;
                    } else if segment > 1 && host.model() < GbModel::CGB {
                        return 0xFF;
                    }
                    self.wram[(address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1))
                        + segment as usize * GB_SIZE_WORKING_RAM_BANK0]
                } else {
                    0xFF
                }
            }
            _ => {
                if address < GB_BASE_OAM {
                    return self.wram_bank(address);
                }
                if address < GB_BASE_UNUSABLE {
                    return if host.video_mode() < 2 {
                        host.read_oam((address & 0xFF) as usize)
                    } else {
                        0xFF
                    };
                }
                if address < GB_BASE_IO {
                    if host.video_mode() < 2 {
                        match host.model() {
                            GbModel::AGB => {
                                return ((address & 0xF0) | ((address >> 4) & 0xF)) as u8;
                            }
                            GbModel::CGB => {
                                // TODO(mGBA): R/W behavior
                                return 0x00;
                            }
                            _ => return 0x00,
                        }
                    }
                    return 0xFF;
                }
                if address < GB_BASE_HRAM {
                    return self.io_read(host, u32::from(address & (GB_SIZE_IO - 1) as u16));
                }
                if address < GB_BASE_IE {
                    return self.hram[(address & GB_SIZE_HRAM as u16) as usize];
                }
                self.io_read(host, GB_REG_IE as u32)
            }
        }
    }

    /// `GBPatch8`. Returns the old byte when the C function writes one through `old`.
    ///
    /// `memory.c` writes `vramBank[(address & 0x1FFF) + segment * 0x2000]` for `segment >= 0`;
    /// that exceeds the 0x2000-byte bank for every mapping and is undefined behaviour in C, so
    /// this port writes the bank it means (`vram[... + segment * 0x2000]`).
    pub fn patch8(
        &mut self,
        host: &mut impl MemoryHost,
        address: u16,
        value: i8,
        segment: i32,
    ) -> Option<i8> {
        let value = value as u8;
        match address >> 12 {
            0x0..=0x3 => {
                host.make_rom_writable();
                let old = host
                    .patch_rom_base((address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize, value);
                Some(old as i8)
            }
            0x4..=0x7 => {
                host.make_rom_writable();
                if segment < 0 {
                    Some(
                        host.patch_rom_bank(
                            (address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize,
                            value,
                        ) as i8,
                    )
                } else if (segment as usize) * GB_SIZE_CART_BANK0 < host.rom_size() {
                    Some(host.patch_rom(
                        (address & (GB_SIZE_CART_BANK0 - 1) as u16) as usize
                            + segment as usize * GB_SIZE_CART_BANK0,
                        value,
                    ) as i8)
                } else {
                    None
                }
            }
            0x8 | 0x9 => {
                if segment < 0 {
                    let offset = (address & (GB_SIZE_VRAM_BANK0 - 1) as u16) as usize;
                    let old = host.read_vram_bank(offset);
                    host.write_vram_bank(offset, value);
                    let notify = (offset as i32
                        + GB_SIZE_VRAM_BANK0 as i32 * host.vram_current_bank())
                        as u16;
                    host.notify_vram_write(notify);
                    Some(old as i8)
                } else if segment == 1 && host.model() < GbModel::CGB {
                    None
                } else if segment < 2 {
                    let offset = (address & (GB_SIZE_VRAM_BANK0 - 1) as u16) as usize
                        + segment as usize * GB_SIZE_VRAM_BANK0;
                    let old = host.read_vram(offset);
                    host.write_vram(offset, value);
                    host.notify_vram_write(offset as u16);
                    Some(old as i8)
                } else {
                    None
                }
            }
            0xA | 0xB => {
                let offset = (address & (GB_SIZE_EXTERNAL_RAM - 1) as u16) as usize;
                if host.rtc_access() {
                    let register = host.active_rtc_register();
                    host.write_rtc(register, value);
                } else if host.sram_access()
                    && host.sram_size() > 0
                    && host.mbc_type() != MbcType::MBC2
                {
                    host.write_sram_bank(offset, value);
                } else {
                    host.mbc_write(address, value);
                }
                host.mark_sram_dirty();
                None
            }
            0xC | 0xE => {
                let index = address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1);
                let old = self.wram[index];
                self.wram[index] = value;
                Some(old as i8)
            }
            0xD => {
                if segment < 0 {
                    let index = self.wram_bank_index(address);
                    let old = self.wram[index];
                    self.wram[index] = value;
                    Some(old as i8)
                } else if segment < 8 {
                    let mut segment = segment;
                    if segment == 0 {
                        segment = 1;
                    } else if segment > 1 && host.model() < GbModel::CGB {
                        return None;
                    }
                    let index = (address as usize & (GB_SIZE_WORKING_RAM_BANK0 - 1))
                        + segment as usize * GB_SIZE_WORKING_RAM_BANK0;
                    let old = self.wram[index];
                    self.wram[index] = value;
                    Some(old as i8)
                } else {
                    None
                }
            }
            _ => {
                if address < GB_BASE_OAM {
                    let index = self.wram_bank_index(address);
                    let old = self.wram[index];
                    self.wram[index] = value;
                    Some(old as i8)
                } else if address < GB_BASE_UNUSABLE {
                    let offset = (address & 0xFF) as usize;
                    let old = host.read_oam(offset);
                    host.write_oam(offset, value);
                    host.notify_oam_write(offset as u16);
                    Some(old as i8)
                } else if address < GB_BASE_HRAM {
                    // C logs "Unimplemented memory Patch8" and returns before writing `old`.
                    None
                } else if address < GB_BASE_IE {
                    let index = (address & GB_SIZE_HRAM as u16) as usize;
                    let old = self.hram[index];
                    self.hram[index] = value;
                    Some(old as i8)
                } else {
                    // IE and above: same early return as the C function.
                    None
                }
            }
        }
    }

    /// `mTimingCurrentTime` for this unit's scheduler.
    #[must_use]
    pub fn current_time(&self, host: &impl MemoryHost) -> i32 {
        self.master_cycles.wrapping_add(host.cycle_delta())
    }

    /// `mTimingSchedule(timing, &memory->dmaEvent, when)`.
    pub fn schedule_dma(&mut self, host: &impl MemoryHost, when: i32) {
        let now = self.current_time(host);
        self.dma_event.when = when.wrapping_add(now);
        self.dma_event.scheduled = true;
    }

    /// `mTimingDeschedule(timing, &memory->dmaEvent)`.
    pub fn deschedule_dma(&mut self) {
        self.dma_event.scheduled = false;
    }

    /// `mTimingSchedule(timing, &memory->hdmaEvent, when)`.
    pub fn schedule_hdma(&mut self, host: &impl MemoryHost, when: i32) {
        let now = self.current_time(host);
        self.hdma_event.when = when.wrapping_add(now);
        self.hdma_event.scheduled = true;
    }

    /// `mTimingDeschedule(timing, &memory->hdmaEvent)`.
    pub fn deschedule_hdma(&mut self) {
        self.hdma_event.scheduled = false;
    }

    /// Absolute deadline of the DMA event.
    #[must_use]
    pub fn dma_event(&self) -> Event {
        self.dma_event
    }

    /// Absolute deadline of the HDMA event.
    #[must_use]
    pub fn hdma_event(&self) -> Event {
        self.hdma_event
    }

    /// Restores the event deadlines when resuming a serialized state.
    pub fn set_events(&mut self, dma: Event, hdma: Event) {
        self.dma_event = dma;
        self.hdma_event = hdma;
    }

    /// Cycles until the earliest pending event (`mTimingNextEvent`), or [`i32::MAX`].
    #[must_use]
    pub fn next_event_time(&self, host: &impl MemoryHost) -> i32 {
        let now = self.current_time(host);
        let mut next = i32::MAX;
        if self.dma_event.scheduled {
            let delta = self.dma_event.when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        }
        if self.hdma_event.scheduled {
            let delta = self.hdma_event.when.wrapping_sub(now);
            if delta < next {
                next = delta;
            }
        }
        next
    }

    fn due(&self, event: &Event) -> bool {
        event.scheduled && event.when.wrapping_sub(self.master_cycles) <= 0
    }

    /// Advances the master clock and runs every due memory event (`mTimingTick`).
    pub fn tick(&mut self, host: &mut impl MemoryHost, cycles: i32) -> i32 {
        self.master_cycles = self.master_cycles.wrapping_add(cycles);
        loop {
            let dma_due = self.due(&self.dma_event);
            let hdma_due = self.due(&self.hdma_event);
            if !dma_due && !hdma_due {
                break;
            }
            let fire_dma = if dma_due && hdma_due {
                let dma_delta = self.dma_event.when.wrapping_sub(self.master_cycles);
                let hdma_delta = self.hdma_event.when.wrapping_sub(self.master_cycles);
                dma_delta < hdma_delta || (dma_delta == hdma_delta && DMA_PRIORITY < HDMA_PRIORITY)
            } else {
                dma_due
            };
            if fire_dma {
                let when = self.dma_event.when;
                self.dma_event.scheduled = false;
                let cycles_late = self.master_cycles.wrapping_sub(when) as u32;
                self.service_dma(host, cycles_late);
            } else {
                let when = self.hdma_event.when;
                self.hdma_event.scheduled = false;
                let cycles_late = self.master_cycles.wrapping_sub(when) as u32;
                self.service_hdma(host, cycles_late);
            }
        }
        self.next_event_time(host)
    }

    /// `_GBMemoryDMAService`.
    fn service_dma(&mut self, host: &mut impl MemoryHost, cycles_late: u32) {
        let remaining = self.dma_remaining;
        self.dma_remaining = 0;
        let old_access = host.access_source();
        host.set_access_source(MemoryAccessSource::Dma);
        let value = self.load8(host, self.dma_source);
        // TODO(mGBA): Can DMA write OAM during modes 2-3?
        host.write_oam(self.dma_dest as usize, value);
        host.notify_oam_write(self.dma_dest);
        host.set_access_source(old_access);
        self.dma_source = self.dma_source.wrapping_add(1);
        self.dma_dest = self.dma_dest.wrapping_add(1);
        self.dma_remaining = remaining.wrapping_sub(1);
        if self.dma_remaining != 0 {
            let period = 4 * (2 - host.double_speed() as i32);
            self.schedule_dma(host, period.wrapping_sub(cycles_late as i32));
        }
    }

    /// `_GBMemoryHDMAService`.
    fn service_hdma(&mut self, host: &mut impl MemoryHost, cycles_late: u32) {
        host.set_cpu_blocked(true);
        let old_access = host.access_source();
        host.set_access_source(MemoryAccessSource::Dma);
        let value = self.load8(host, self.hdma_source);
        self.store8(host, self.hdma_dest, value);
        host.set_access_source(old_access);
        self.hdma_source = self.hdma_source.wrapping_add(1);
        self.hdma_dest = self.hdma_dest.wrapping_add(1);
        self.hdma_remaining -= 1;
        if self.hdma_remaining != 0 {
            self.hdma_event.scheduled = false;
            self.schedule_hdma(host, 4i32.wrapping_sub(cycles_late as i32));
        } else {
            host.set_cpu_blocked(false);
            self.io[GB_REG_HDMA1 as usize] = (self.hdma_source >> 8) as u8;
            self.io[GB_REG_HDMA2 as usize] = self.hdma_source as u8;
            self.io[GB_REG_HDMA3 as usize] = (self.hdma_dest >> 8) as u8;
            self.io[GB_REG_HDMA4 as usize] = self.hdma_dest as u8;
            if self.is_hdma {
                self.io[GB_REG_HDMA5 as usize] = self.io[GB_REG_HDMA5 as usize].wrapping_sub(1);
                if self.io[GB_REG_HDMA5 as usize] == 0xFF {
                    self.is_hdma = false;
                }
            } else {
                self.io[GB_REG_HDMA5 as usize] = 0xFF;
            }
        }
    }
}

/// `GBMemoryReset`'s CGB working-RAM pattern.
fn fill_wram(wram: &mut [u8; GB_SIZE_WORKING_RAM], model: GbModel) {
    wram.fill(0);
    if model < GbModel::CGB {
        return;
    }
    let mut pattern: u32 = 0;
    let mut i = 0usize;
    while i < GB_SIZE_WORKING_RAM / 4 {
        if (i & 0x1FFF) == 0x800 {
            // Bank 2 is left zeroed.
            i += 0x3FC;
        } else if (i & 0x1FFF) == 0x1000 {
            // Banks 4 and 5 are left zeroed.
            i += 0x7FC;
        } else {
            if (i & 0x1FF) == 0 {
                pattern = !pattern;
            }
            let words = [pattern, pattern, !pattern, !pattern];
            for (word, value) in words.iter().enumerate() {
                let start = (i + word) * 4;
                wram[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
        }
        i += 4;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bus {
    Cpu,
    Main,
    Vram,
    Ram,
}

/// `_oamBlockDMG`.
const OAM_BLOCK_DMG: [Bus; 8] = [
    Bus::Main,
    Bus::Main,
    Bus::Main,
    Bus::Main,
    Bus::Vram,
    Bus::Main,
    Bus::Main,
    Bus::Cpu,
];

/// `_oamBlockCGB`.
const OAM_BLOCK_CGB: [Bus; 8] = [
    Bus::Main,
    Bus::Main,
    Bus::Main,
    Bus::Main,
    Bus::Vram,
    Bus::Main,
    Bus::Ram,
    Bus::Cpu,
];
