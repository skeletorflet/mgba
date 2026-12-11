//! Shared test host: the safe-side twin of `tests/support/oracle.c`.
//!
//! [`FakeHost`] is the machine the C unit sees through `struct GB`: flat ROM/boot/SRAM/VRAM/OAM
//! arrays, the MBC flags and hooks, the deterministic I/O page, the renderer log and the
//! scheduler offset. [`Fixture`] seeds the same state into the C oracle and the Rust port, drives
//! both with identical calls, and compares the complete observable state after every step.

#![allow(dead_code)]

use std::ffi::c_void;
use std::slice;

use gb_memory::{
    ActiveView, Event, GB_SIZE_HRAM, GB_SIZE_IO, GB_SIZE_OAM, GbModel, MbcType, Memory,
    MemoryAccessSource, MemoryHost,
};

pub const ROM_SIZE: usize = 0x800000;
pub const BOOT_SIZE: usize = 0x4000;
pub const VRAM_SIZE: usize = 0x4000;
pub const SRAM_SIZE: usize = 0x20000;
pub const WRAM_SIZE: usize = 0x8000;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemSeed {
    pub model: i32,
    pub double_speed: u32,
    pub pc: u16,
    pub t_multiplier: i32,

    pub rom_size: u32,
    pub rom_base_off: u32,
    pub rom_bank_off: u32,
    pub rom_bank1_off: u32,
    pub boot_mapped: u32,

    pub sram_size: u32,
    pub sram_current_bank: i32,
    pub sram_access: u8,
    pub direct_sram_access: u8,

    pub mbc_type: i32,
    pub mbc_read_bank0: u8,
    pub mbc_read_bank1: u8,
    pub mbc_read_high: u8,
    pub mbc_write_high: u8,
    pub has_mbc_read: u8,
    pub nt_new_split: u8,
    pub current_bank: i32,
    pub cart_bus_decay: i32,

    pub video_mode: i32,
    pub vram_current_bank: i32,

    pub rtc_access: u8,
    pub active_rtc_reg: i32,

    pub cart_bus_pc: u16,
    pub cart_bus: u8,
    pub wram_current_bank: i32,
    pub ime: u8,
    pub ie: u8,

    pub dma_source: u16,
    pub dma_dest: u16,
    pub dma_remaining: i32,
    pub hdma_source: u16,
    pub hdma_dest: u16,
    pub hdma_remaining: i32,
    pub is_hdma: u8,

    pub active_kind: i32,
    pub active_mask: u16,
    pub active_region_end: u16,
    pub cart_load: u8,

    pub dma_in: i32,
    pub hdma_in: i32,
    pub dma_scheduled: u8,
    pub hdma_scheduled: u8,
    pub master_cycles: u32,
    pub relative_cycles: i32,

    pub sram_dirty: u8,
    pub cpu_blocked: i32,
    pub access_source: i32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub model: i32,
    pub double_speed: u32,
    pub pc: u16,
    pub t_multiplier: i32,
    pub rom_size: u32,
    pub sram_size: u32,
    pub cart_bus_pc: u16,
    pub cart_bus: u8,
    pub wram_current_bank: i32,
    pub current_bank: i32,
    pub sram_current_bank: i32,
    pub ie: u8,
    pub ime: u8,
    pub dma_source: u16,
    pub dma_dest: u16,
    pub dma_remaining: i32,
    pub hdma_source: u16,
    pub hdma_dest: u16,
    pub hdma_remaining: i32,
    pub is_hdma: u8,
    pub active_kind: i32,
    pub active_mask: u16,
    pub active_region_end: u16,
    pub cart_load: u8,
    pub dma_when: u32,
    pub hdma_when: u32,
    pub dma_scheduled: u8,
    pub hdma_scheduled: u8,
    pub dma_priority: u32,
    pub hdma_priority: u32,
    pub master_cycles: u32,
    pub relative_cycles: i32,
    pub next_event: i32,
    pub sram_dirty: i32,
    pub cpu_blocked: u8,
    pub access_source: i32,
    pub mbc_type: i32,
    pub cart_bus_decay: i32,
    pub mbc_read_bank0: u8,
    pub mbc_read_bank1: u8,
    pub mbc_read_high: u8,
    pub mbc_write_high: u8,
    pub sram_access: u8,
    pub direct_sram_access: u8,
    pub rtc_access: u8,
    pub active_rtc_reg: i32,
    pub io: [u8; GB_SIZE_IO],
    pub hram: [u8; GB_SIZE_HRAM],
    pub rtc_regs: [u8; 5],
    pub video_mode: i32,
    pub vram_current_bank: i32,
    pub mbc_write_count: u32,
    pub mbc_read_count: u32,
    pub vram_write_count: u32,
    pub oam_write_count: u32,
    pub make_writable_count: u32,
    pub irq_updates: u32,
    pub last_mbc_write_addr: u16,
    pub last_mbc_read_addr: u16,
    pub last_vram_write: u16,
    pub last_oam_write: u16,
    pub last_mbc_write_value: u8,
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            model: 0,
            double_speed: 0,
            pc: 0,
            t_multiplier: 0,
            rom_size: 0,
            sram_size: 0,
            cart_bus_pc: 0,
            cart_bus: 0,
            wram_current_bank: 0,
            current_bank: 0,
            sram_current_bank: 0,
            ie: 0,
            ime: 0,
            dma_source: 0,
            dma_dest: 0,
            dma_remaining: 0,
            hdma_source: 0,
            hdma_dest: 0,
            hdma_remaining: 0,
            is_hdma: 0,
            active_kind: 0,
            active_mask: 0,
            active_region_end: 0,
            cart_load: 0,
            dma_when: 0,
            hdma_when: 0,
            dma_scheduled: 0,
            hdma_scheduled: 0,
            dma_priority: 0,
            hdma_priority: 0,
            master_cycles: 0,
            relative_cycles: 0,
            next_event: 0,
            sram_dirty: 0,
            cpu_blocked: 0,
            access_source: 0,
            mbc_type: 0,
            cart_bus_decay: 0,
            mbc_read_bank0: 0,
            mbc_read_bank1: 0,
            mbc_read_high: 0,
            mbc_write_high: 0,
            sram_access: 0,
            direct_sram_access: 0,
            rtc_access: 0,
            active_rtc_reg: 0,
            io: [0; GB_SIZE_IO],
            hram: [0; GB_SIZE_HRAM],
            rtc_regs: [0; 5],
            video_mode: 0,
            vram_current_bank: 0,
            mbc_write_count: 0,
            mbc_read_count: 0,
            vram_write_count: 0,
            oam_write_count: 0,
            make_writable_count: 0,
            irq_updates: 0,
            last_mbc_write_addr: 0,
            last_mbc_read_addr: 0,
            last_vram_write: 0,
            last_oam_write: 0,
            last_mbc_write_value: 0,
        }
    }
}

impl std::fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Snapshot")
            .field("cart_bus", &self.cart_bus)
            .field("cart_bus_pc", &self.cart_bus_pc)
            .field("active_kind", &self.active_kind)
            .field("active_mask", &self.active_mask)
            .field("active_region_end", &self.active_region_end)
            .field("cart_load", &self.cart_load)
            .field("dma_remaining", &self.dma_remaining)
            .field("hdma_remaining", &self.hdma_remaining)
            .field("dma_when", &self.dma_when)
            .field("hdma_when", &self.hdma_when)
            .field("dma_scheduled", &self.dma_scheduled)
            .field("hdma_scheduled", &self.hdma_scheduled)
            .field("master_cycles", &self.master_cycles)
            .field("next_event", &self.next_event)
            .field("sram_dirty", &self.sram_dirty)
            .field("cpu_blocked", &self.cpu_blocked)
            .field("access_source", &self.access_source)
            .field("io", &self.io)
            .field("hram", &self.hram)
            .finish()
    }
}

unsafe extern "C" {
    fn oracle_memory_new() -> *mut c_void;
    fn oracle_memory_free(handle: *mut c_void);
    fn oracle_memory_apply(handle: *mut c_void, seed: *const MemSeed);
    fn oracle_memory_set_wram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_io(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_hram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_rtc(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_rom(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_boot(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_vram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_sram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_memory_set_oam(handle: *mut c_void, data: *const u8, size: usize);

    fn oracle_memory_load8(handle: *mut c_void, address: u16) -> u8;
    fn oracle_memory_store8(handle: *mut c_void, address: u16, value: u8);
    fn oracle_memory_cpu_load8(handle: *mut c_void, address: u16) -> u8;
    fn oracle_memory_set_active_region(handle: *mut c_void, address: u16);
    fn oracle_memory_current_segment(handle: *mut c_void, address: u16) -> i32;
    fn oracle_memory_view8(handle: *mut c_void, address: u16, segment: i32) -> u8;
    fn oracle_memory_patch8(handle: *mut c_void, address: u16, value: i8, segment: i32) -> i32;
    fn oracle_memory_dma(handle: *mut c_void, base: u16);
    fn oracle_memory_write_hdma5(handle: *mut c_void, value: u8) -> u8;
    fn oracle_memory_switch_wram_bank(handle: *mut c_void, bank: i32);
    fn oracle_memory_reset(handle: *mut c_void);
    fn oracle_memory_tick(handle: *mut c_void, cycles: i32) -> i32;
    fn oracle_memory_next_event(handle: *mut c_void) -> i32;
    fn oracle_memory_snapshot(handle: *mut c_void, out: *mut Snapshot);
    fn oracle_memory_reset_logs(handle: *mut c_void);

    fn oracle_memory_wram(handle: *mut c_void) -> *const u8;
    fn oracle_memory_vram(handle: *mut c_void) -> *const u8;
    fn oracle_memory_oam(handle: *mut c_void) -> *const u8;
    fn oracle_memory_sram(handle: *mut c_void) -> *const u8;
    fn oracle_memory_rom(handle: *mut c_void) -> *const u8;
    fn oracle_memory_boot(handle: *mut c_void) -> *const u8;
}

/// The machine around [`Memory`].
pub struct FakeHost {
    pub model: GbModel,
    pub double_speed: u32,
    pub cycle_delta: i32,
    pub pc: u16,
    pub t_multiplier: i32,

    pub rom: Vec<u8>,
    pub boot: Vec<u8>,
    pub boot_mapped: bool,
    pub rom_size: usize,
    pub rom_base_off: usize,
    pub rom_bank_off: usize,
    pub rom_bank1_off: usize,

    pub vram: Vec<u8>,
    pub vram_current_bank: i32,
    pub oam: Vec<u8>,
    pub video_mode: i32,

    pub sram: Vec<u8>,
    pub sram_size: usize,
    pub sram_current_bank: i32,
    pub sram_access: bool,
    pub direct_sram_access: bool,

    pub rtc_access: bool,
    pub active_rtc_reg: usize,
    pub rtc_regs: [u8; 5],

    pub mbc_type: MbcType,
    pub mbc_read_bank0: bool,
    pub mbc_read_bank1: bool,
    pub mbc_read_high: bool,
    pub mbc_write_high: bool,
    pub has_mbc_read: bool,
    pub nt_new_split: bool,
    pub current_bank: i32,
    pub cart_bus_decay: i32,

    pub sram_dirty: bool,
    pub cpu_blocked: bool,
    pub access_source: MemoryAccessSource,
    pub pristine: bool,

    pub mbc_write_log: Vec<(u16, u8)>,
    pub mbc_read_log: Vec<u16>,
    pub vram_log: Vec<u16>,
    pub oam_log: Vec<u16>,
    pub make_writable_count: u32,
    pub irq_updates: u32,
}

impl FakeHost {
    fn pattern(len: usize, salt: u8) -> Vec<u8> {
        (0..len)
            .map(|i| (i as u32).wrapping_mul(37).wrapping_add(u32::from(salt)) as u8)
            .collect()
    }

    pub fn new(salt: u8) -> Self {
        Self {
            model: GbModel::DMG,
            double_speed: 0,
            cycle_delta: 0,
            pc: 0x0100,
            t_multiplier: 1,
            rom: Self::pattern(ROM_SIZE, salt),
            boot: Self::pattern(BOOT_SIZE, salt.wrapping_add(1)),
            boot_mapped: false,
            rom_size: 0x8000,
            rom_base_off: 0,
            rom_bank_off: 0x4000,
            rom_bank1_off: 0x6000,
            vram: Self::pattern(VRAM_SIZE, salt.wrapping_add(2)),
            vram_current_bank: 0,
            oam: Self::pattern(GB_SIZE_OAM, salt.wrapping_add(3)),
            video_mode: 0,
            sram: Self::pattern(SRAM_SIZE, salt.wrapping_add(4)),
            sram_size: 0x2000,
            sram_current_bank: 0,
            sram_access: false,
            direct_sram_access: false,
            rtc_access: false,
            active_rtc_reg: 0,
            rtc_regs: [0; 5],
            mbc_type: MbcType::NONE,
            mbc_read_bank0: false,
            mbc_read_bank1: false,
            mbc_read_high: false,
            mbc_write_high: false,
            has_mbc_read: false,
            nt_new_split: false,
            current_bank: 1,
            cart_bus_decay: 1,
            sram_dirty: false,
            cpu_blocked: false,
            access_source: MemoryAccessSource::Unknown,
            pristine: false,
            mbc_write_log: Vec::new(),
            mbc_read_log: Vec::new(),
            vram_log: Vec::new(),
            oam_log: Vec::new(),
            make_writable_count: 0,
            irq_updates: 0,
        }
    }

    fn rom_at(&self, offset: usize) -> u8 {
        self.rom.get(offset).copied().unwrap_or(0)
    }

    fn sram_index(&self, offset: usize) -> usize {
        self.sram_current_bank as usize * 0x2000 + offset
    }

    fn vram_index(&self, offset: usize) -> usize {
        self.vram_current_bank as usize * 0x2000 + offset
    }
}

impl MemoryHost for FakeHost {
    fn model(&self) -> GbModel {
        self.model
    }

    fn double_speed(&self) -> u32 {
        self.double_speed
    }

    fn cpu_pc(&self) -> u16 {
        self.pc
    }

    fn t_multiplier(&self) -> i32 {
        self.t_multiplier
    }

    fn rom_size(&self) -> usize {
        self.rom_size
    }

    fn read_rom_base(&self, offset: usize) -> u8 {
        if self.boot_mapped {
            self.boot.get(offset).copied().unwrap_or(0)
        } else {
            self.rom_at(self.rom_base_off + offset)
        }
    }

    fn read_rom_bank(&self, offset: usize) -> u8 {
        self.rom_at(self.rom_bank_off + offset)
    }

    fn read_rom_bank1(&self, offset: usize) -> u8 {
        self.rom_at(self.rom_bank1_off + offset)
    }

    fn read_rom(&self, offset: usize) -> u8 {
        self.rom_at(offset)
    }

    fn make_rom_writable(&mut self) {
        if self.pristine {
            self.pristine = false;
            self.make_writable_count += 1;
        }
    }

    fn patch_rom_base(&mut self, offset: usize, value: u8) -> u8 {
        let index = if self.boot_mapped {
            offset
        } else {
            self.rom_base_off + offset
        };
        let target = if self.boot_mapped {
            &mut self.boot
        } else {
            &mut self.rom
        };
        let slot = &mut target[index];
        let old = *slot;
        *slot = value;
        old
    }

    fn patch_rom_bank(&mut self, offset: usize, value: u8) -> u8 {
        let index = self.rom_bank_off + offset;
        let slot = &mut self.rom[index];
        let old = *slot;
        *slot = value;
        old
    }

    fn patch_rom(&mut self, offset: usize, value: u8) -> u8 {
        let slot = &mut self.rom[offset];
        let old = *slot;
        *slot = value;
        old
    }

    fn mbc_type(&self) -> MbcType {
        self.mbc_type
    }

    fn mbc_read_bank0(&self) -> bool {
        self.mbc_read_bank0
    }

    fn mbc_read_bank1(&self) -> bool {
        self.mbc_read_bank1
    }

    fn mbc_read_high(&self) -> bool {
        self.mbc_read_high
    }

    fn mbc_write_high(&self) -> bool {
        self.mbc_write_high
    }

    fn has_mbc_read(&self) -> bool {
        self.has_mbc_read
    }

    fn nt_new_split(&self) -> bool {
        self.nt_new_split
    }

    fn cart_bus_decay(&self) -> i32 {
        self.cart_bus_decay
    }

    fn current_bank(&self) -> i32 {
        self.current_bank
    }

    fn mbc_read(&mut self, address: u16) -> u8 {
        self.mbc_read_log.push(address);
        ((address >> 8) as u8) ^ 0xA5
    }

    fn mbc_write(&mut self, address: u16, value: u8) {
        self.mbc_write_log.push((address, value));
    }

    fn mbc_reset(&mut self) {
        self.mbc_read_bank0 = false;
        self.mbc_read_bank1 = false;
        self.mbc_read_high = false;
        self.mbc_write_high = false;
        self.has_mbc_read = false;
        self.nt_new_split = false;
        self.current_bank = 1;
        self.sram_current_bank = 0;
        self.sram_access = false;
        self.rtc_access = false;
        self.active_rtc_reg = 0;
        self.cart_bus_decay = 1;
        self.rtc_regs = [0; 5];
    }

    fn sram_size(&self) -> usize {
        self.sram_size
    }

    fn sram_access(&self) -> bool {
        self.sram_access
    }

    fn direct_sram_access(&self) -> bool {
        self.direct_sram_access
    }

    fn sram_current_bank(&self) -> i32 {
        self.sram_current_bank
    }

    fn read_sram_bank(&self, offset: usize) -> u8 {
        self.sram[self.sram_index(offset)]
    }

    fn write_sram_bank(&mut self, offset: usize, value: u8) {
        let index = self.sram_index(offset);
        self.sram[index] = value;
    }

    fn read_sram(&self, offset: usize) -> u8 {
        self.sram[offset]
    }

    fn mark_sram_dirty(&mut self) {
        self.sram_dirty = true;
    }

    fn rtc_access(&self) -> bool {
        self.rtc_access
    }

    fn read_rtc(&self, register: usize) -> u8 {
        self.rtc_regs[register]
    }

    fn write_rtc(&mut self, register: usize, value: u8) {
        self.rtc_regs[register] = value;
    }

    fn active_rtc_register(&self) -> usize {
        self.active_rtc_reg
    }

    fn video_mode(&self) -> i32 {
        self.video_mode
    }

    fn vram_current_bank(&self) -> i32 {
        self.vram_current_bank
    }

    fn read_vram_bank(&self, offset: usize) -> u8 {
        self.vram[self.vram_index(offset)]
    }

    fn write_vram_bank(&mut self, offset: usize, value: u8) {
        let index = self.vram_index(offset);
        self.vram[index] = value;
    }

    fn read_vram(&self, offset: usize) -> u8 {
        self.vram[offset]
    }

    fn write_vram(&mut self, offset: usize, value: u8) {
        self.vram[offset] = value;
    }

    fn notify_vram_write(&mut self, address: u16) {
        self.vram_log.push(address);
    }

    fn read_oam(&self, offset: usize) -> u8 {
        self.oam[offset]
    }

    fn write_oam(&mut self, offset: usize, value: u8) {
        self.oam[offset] = value;
    }

    fn notify_oam_write(&mut self, offset: u16) {
        self.oam_log.push(offset);
    }

    fn read_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8) -> u8 {
        let value = io[register as usize];
        if register == 0x0F {
            value | 0xE0
        } else {
            value
        }
    }

    fn write_io(&mut self, io: &mut [u8; GB_SIZE_IO], register: u8, value: u8) {
        if !self.model.is_cgb() && register >= 0x4C {
            return;
        }
        if register == 0x0F {
            io[register as usize] = value | 0xE0;
            self.update_irqs();
        } else {
            io[register as usize] = value;
        }
    }

    fn update_irqs(&mut self) {
        self.irq_updates += 1;
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }

    fn access_source(&self) -> MemoryAccessSource {
        self.access_source
    }

    fn set_access_source(&mut self, source: MemoryAccessSource) {
        self.access_source = source;
    }

    fn cycle_delta(&self) -> i32 {
        self.cycle_delta
    }
}

/// The oracle handle, the Rust memory and the machine around it.
pub struct Fixture {
    oracle: *mut c_void,
    pub memory: Memory,
    pub host: FakeHost,
}

impl Fixture {
    pub fn new(salt: u8) -> Self {
        let oracle = unsafe { oracle_memory_new() };
        assert!(!oracle.is_null(), "oracle allocation failed");
        let host = FakeHost::new(salt);
        let mut memory = Memory::new();
        for (i, byte) in memory.wram.iter_mut().enumerate() {
            *byte = (i as u32).wrapping_mul(29).wrapping_add(u32::from(salt)) as u8;
        }
        for (i, byte) in memory.io.iter_mut().enumerate() {
            *byte = (i as u32).wrapping_mul(11).wrapping_add(3) as u8;
        }
        for (i, byte) in memory.hram.iter_mut().enumerate() {
            *byte = (i as u32).wrapping_mul(17).wrapping_add(5) as u8;
        }
        memory.ime = true;
        memory.ie = 0x1F;
        memory.switch_wram_bank(1);
        let mut fixture = Self {
            oracle,
            memory,
            host,
        };
        fixture.push_rom();
        fixture.push_boot();
        fixture.apply();
        fixture
    }

    pub fn push_rom(&self) {
        unsafe { oracle_memory_set_rom(self.oracle, self.host.rom.as_ptr(), ROM_SIZE) };
    }

    pub fn push_boot(&self) {
        unsafe { oracle_memory_set_boot(self.oracle, self.host.boot.as_ptr(), BOOT_SIZE) };
    }

    /// Pushes the complete non-ROM state into the oracle and clears both callback logs.
    pub fn apply(&mut self) {
        self.host.mbc_write_log.clear();
        self.host.mbc_read_log.clear();
        self.host.vram_log.clear();
        self.host.oam_log.clear();
        self.host.make_writable_count = 0;
        self.host.irq_updates = 0;
        let seed = self.seed();
        unsafe {
            oracle_memory_reset_logs(self.oracle);
            oracle_memory_apply(self.oracle, &seed);
            oracle_memory_set_wram(self.oracle, self.memory.wram.as_ptr(), WRAM_SIZE);
            oracle_memory_set_io(self.oracle, self.memory.io.as_ptr(), GB_SIZE_IO);
            oracle_memory_set_hram(self.oracle, self.memory.hram.as_ptr(), GB_SIZE_HRAM);
            oracle_memory_set_rtc(self.oracle, self.host.rtc_regs.as_ptr(), 5);
            oracle_memory_set_vram(self.oracle, self.host.vram.as_ptr(), VRAM_SIZE);
            oracle_memory_set_sram(self.oracle, self.host.sram.as_ptr(), SRAM_SIZE);
            oracle_memory_set_oam(self.oracle, self.host.oam.as_ptr(), GB_SIZE_OAM);
        }
    }

    pub fn seed(&self) -> MemSeed {
        let memory = &self.memory;
        let host = &self.host;
        let (active_kind, cart_load) = match memory.active_view {
            ActiveView::None => (4, memory.cart_load_installed()),
            ActiveView::RomBase => (0, memory.cart_load_installed()),
            ActiveView::RomBank => (1, memory.cart_load_installed()),
            ActiveView::RomBank1 => (2, memory.cart_load_installed()),
            ActiveView::Yank | ActiveView::Blocked => (3, memory.cart_load_installed()),
        };
        let dma = memory.dma_event();
        let hdma = memory.hdma_event();
        let now = memory.current_time(host);
        MemSeed {
            model: i32::from(host.model.0),
            double_speed: host.double_speed,
            pc: host.pc,
            t_multiplier: host.t_multiplier,
            rom_size: host.rom_size as u32,
            rom_base_off: host.rom_base_off as u32,
            rom_bank_off: host.rom_bank_off as u32,
            rom_bank1_off: host.rom_bank1_off as u32,
            boot_mapped: u8::from(host.boot_mapped) as u32,
            sram_size: host.sram_size as u32,
            sram_current_bank: host.sram_current_bank,
            sram_access: u8::from(host.sram_access),
            direct_sram_access: u8::from(host.direct_sram_access),
            mbc_type: host.mbc_type.0,
            mbc_read_bank0: u8::from(host.mbc_read_bank0),
            mbc_read_bank1: u8::from(host.mbc_read_bank1),
            mbc_read_high: u8::from(host.mbc_read_high),
            mbc_write_high: u8::from(host.mbc_write_high),
            has_mbc_read: u8::from(host.has_mbc_read),
            nt_new_split: u8::from(host.nt_new_split),
            current_bank: host.current_bank,
            cart_bus_decay: host.cart_bus_decay,
            video_mode: host.video_mode,
            vram_current_bank: host.vram_current_bank,
            rtc_access: u8::from(host.rtc_access),
            active_rtc_reg: host.active_rtc_reg as i32,
            cart_bus_pc: memory.cart_bus_pc,
            cart_bus: memory.cart_bus,
            wram_current_bank: memory.wram_current_bank,
            ime: u8::from(memory.ime),
            ie: memory.ie,
            dma_source: memory.dma_source,
            dma_dest: memory.dma_dest,
            dma_remaining: memory.dma_remaining,
            hdma_source: memory.hdma_source,
            hdma_dest: memory.hdma_dest,
            hdma_remaining: memory.hdma_remaining,
            is_hdma: u8::from(memory.is_hdma),
            active_kind,
            active_mask: memory.active_mask,
            active_region_end: memory.active_region_end,
            cart_load: u8::from(cart_load),
            dma_in: dma.when.wrapping_sub(now),
            hdma_in: hdma.when.wrapping_sub(now),
            dma_scheduled: u8::from(dma.scheduled),
            hdma_scheduled: u8::from(hdma.scheduled),
            master_cycles: memory.master_cycles as u32,
            relative_cycles: host.cycle_delta,
            sram_dirty: u8::from(host.sram_dirty),
            cpu_blocked: i32::from(host.cpu_blocked),
            access_source: host.access_source as i32,
        }
    }

    pub fn oracle_snapshot(&self) -> Snapshot {
        let mut snapshot = Snapshot::default();
        unsafe { oracle_memory_snapshot(self.oracle, &mut snapshot) };
        snapshot
    }

    pub fn rust_snapshot(&self) -> Snapshot {
        let memory = &self.memory;
        let host = &self.host;
        let active_kind = match memory.active_view {
            ActiveView::None => 4,
            ActiveView::RomBase => 0,
            ActiveView::RomBank => 1,
            ActiveView::RomBank1 => 2,
            ActiveView::Yank | ActiveView::Blocked => 3,
        };
        let dma = memory.dma_event();
        let hdma = memory.hdma_event();
        Snapshot {
            model: i32::from(host.model.0),
            double_speed: host.double_speed,
            pc: host.pc,
            t_multiplier: host.t_multiplier,
            rom_size: host.rom_size as u32,
            sram_size: host.sram_size as u32,
            cart_bus_pc: memory.cart_bus_pc,
            cart_bus: memory.cart_bus,
            wram_current_bank: memory.wram_current_bank,
            current_bank: host.current_bank,
            sram_current_bank: host.sram_current_bank,
            ie: memory.ie,
            ime: u8::from(memory.ime),
            dma_source: memory.dma_source,
            dma_dest: memory.dma_dest,
            dma_remaining: memory.dma_remaining,
            hdma_source: memory.hdma_source,
            hdma_dest: memory.hdma_dest,
            hdma_remaining: memory.hdma_remaining,
            is_hdma: u8::from(memory.is_hdma),
            active_kind,
            active_mask: memory.active_mask,
            active_region_end: memory.active_region_end,
            cart_load: u8::from(memory.cart_load_installed()),
            dma_when: dma.when as u32,
            hdma_when: hdma.when as u32,
            dma_scheduled: u8::from(dma.scheduled),
            hdma_scheduled: u8::from(hdma.scheduled),
            dma_priority: gb_memory::memory::DMA_PRIORITY,
            hdma_priority: gb_memory::memory::HDMA_PRIORITY,
            master_cycles: memory.master_cycles as u32,
            relative_cycles: host.cycle_delta,
            next_event: memory.next_event_time(host),
            sram_dirty: i32::from(host.sram_dirty),
            cpu_blocked: u8::from(host.cpu_blocked),
            access_source: host.access_source as i32,
            mbc_type: host.mbc_type.0,
            cart_bus_decay: host.cart_bus_decay,
            mbc_read_bank0: u8::from(host.mbc_read_bank0),
            mbc_read_bank1: u8::from(host.mbc_read_bank1),
            mbc_read_high: u8::from(host.mbc_read_high),
            mbc_write_high: u8::from(host.mbc_write_high),
            sram_access: u8::from(host.sram_access),
            direct_sram_access: u8::from(host.direct_sram_access),
            rtc_access: u8::from(host.rtc_access),
            active_rtc_reg: host.active_rtc_reg as i32,
            io: memory.io,
            hram: memory.hram,
            rtc_regs: host.rtc_regs,
            video_mode: host.video_mode,
            vram_current_bank: host.vram_current_bank,
            mbc_write_count: host.mbc_write_log.len() as u32,
            mbc_read_count: host.mbc_read_log.len() as u32,
            vram_write_count: host.vram_log.len() as u32,
            oam_write_count: host.oam_log.len() as u32,
            make_writable_count: host.make_writable_count,
            irq_updates: host.irq_updates,
            last_mbc_write_addr: host.mbc_write_log.last().map_or(0, |e| e.0),
            last_mbc_read_addr: host.mbc_read_log.last().copied().unwrap_or(0),
            last_vram_write: host.vram_log.last().copied().unwrap_or(0),
            last_oam_write: host.oam_log.last().copied().unwrap_or(0),
            last_mbc_write_value: host.mbc_write_log.last().map_or(0, |e| e.1),
        }
    }

    pub fn assert_snapshot(&self, label: &str) {
        let c = self.oracle_snapshot();
        let r = self.rust_snapshot();
        macro_rules! check {
            ($field:ident) => {
                assert_eq!(c.$field, r.$field, "{} after {}", stringify!($field), label);
            };
        }
        check!(model);
        check!(double_speed);
        check!(pc);
        check!(t_multiplier);
        check!(rom_size);
        check!(sram_size);
        check!(cart_bus_pc);
        check!(cart_bus);
        check!(wram_current_bank);
        check!(current_bank);
        check!(sram_current_bank);
        check!(ie);
        check!(ime);
        check!(dma_source);
        check!(dma_dest);
        check!(dma_remaining);
        check!(hdma_source);
        check!(hdma_dest);
        check!(hdma_remaining);
        check!(is_hdma);
        check!(active_kind);
        check!(active_mask);
        check!(active_region_end);
        check!(cart_load);
        check!(dma_when);
        check!(hdma_when);
        check!(dma_scheduled);
        check!(hdma_scheduled);
        check!(dma_priority);
        check!(hdma_priority);
        check!(master_cycles);
        check!(relative_cycles);
        check!(next_event);
        check!(sram_dirty);
        check!(cpu_blocked);
        check!(access_source);
        check!(mbc_type);
        check!(cart_bus_decay);
        check!(mbc_read_bank0);
        check!(mbc_read_bank1);
        check!(mbc_read_high);
        check!(mbc_write_high);
        check!(sram_access);
        check!(direct_sram_access);
        check!(rtc_access);
        check!(active_rtc_reg);
        check!(io);
        check!(hram);
        check!(rtc_regs);
        check!(video_mode);
        check!(vram_current_bank);
        check!(mbc_write_count);
        check!(mbc_read_count);
        check!(vram_write_count);
        check!(oam_write_count);
        check!(make_writable_count);
        check!(irq_updates);
        check!(last_mbc_write_addr);
        check!(last_mbc_read_addr);
        check!(last_vram_write);
        check!(last_oam_write);
        check!(last_mbc_write_value);
    }

    fn c_bytes(pointer: *const u8, len: usize) -> &'static [u8] {
        assert!(!pointer.is_null());
        unsafe { slice::from_raw_parts(pointer, len) }
    }

    pub fn assert_all_arrays(&self, label: &str) {
        let c_wram = Self::c_bytes(unsafe { oracle_memory_wram(self.oracle) }, WRAM_SIZE);
        assert_eq!(c_wram, self.memory.wram.as_slice(), "wram after {label}");
        let c_vram = Self::c_bytes(unsafe { oracle_memory_vram(self.oracle) }, VRAM_SIZE);
        assert_eq!(c_vram, self.host.vram.as_slice(), "vram after {label}");
        let c_oam = Self::c_bytes(unsafe { oracle_memory_oam(self.oracle) }, GB_SIZE_OAM);
        assert_eq!(c_oam, self.host.oam.as_slice(), "oam after {label}");
        if self.host.sram_size != 0 {
            let c_sram = Self::c_bytes(
                unsafe { oracle_memory_sram(self.oracle) },
                self.host.sram_size,
            );
            assert_eq!(
                c_sram,
                &self.host.sram[..self.host.sram_size],
                "sram after {label}"
            );
        }
    }

    pub fn assert_vram(&self, label: &str) {
        let c = Self::c_bytes(unsafe { oracle_memory_vram(self.oracle) }, VRAM_SIZE);
        assert_eq!(c, self.host.vram.as_slice(), "vram after {label}");
    }

    pub fn assert_oam(&self, label: &str) {
        let c = Self::c_bytes(unsafe { oracle_memory_oam(self.oracle) }, GB_SIZE_OAM);
        assert_eq!(c, self.host.oam.as_slice(), "oam after {label}");
    }

    pub fn assert_rom(&self, label: &str) {
        let c_rom = Self::c_bytes(
            unsafe { oracle_memory_rom(self.oracle) },
            self.host.rom_size,
        );
        assert_eq!(
            c_rom,
            &self.host.rom[..self.host.rom_size],
            "rom after {label}"
        );
        if self.host.boot_mapped {
            let c_boot = Self::c_bytes(unsafe { oracle_memory_boot(self.oracle) }, BOOT_SIZE);
            assert_eq!(c_boot, self.host.boot.as_slice(), "boot after {label}");
        }
    }

    fn assert_store_byte(&self, address: u16, label: &str) {
        let wram = |index: usize| {
            let c = Self::c_bytes(unsafe { oracle_memory_wram(self.oracle) }, WRAM_SIZE);
            (c[index], self.memory.wram[index])
        };
        let vram = |index: usize| {
            let c = Self::c_bytes(unsafe { oracle_memory_vram(self.oracle) }, VRAM_SIZE);
            (c[index], self.host.vram[index])
        };
        let bank_index =
            self.memory.wram_current_bank as usize * 0x1000 + (address as usize & 0xFFF);
        match address >> 12 {
            0x8 | 0x9 => {
                let index = self.host.vram_index(address as usize & 0x1FFF);
                let (c, r) = vram(index);
                assert_eq!(c, r, "vram byte at {address:04X} after {label}");
            }
            0xA | 0xB => {
                if self.host.sram_access && self.host.direct_sram_access && self.host.sram_size > 0
                {
                    let index = self.host.sram_index(address as usize & 0x1FFF);
                    let c = Self::c_bytes(unsafe { oracle_memory_sram(self.oracle) }, SRAM_SIZE);
                    assert_eq!(
                        c[index], self.host.sram[index],
                        "sram byte at {address:04X} after {label}"
                    );
                }
            }
            0xC | 0xE => {
                let index = address as usize & 0xFFF;
                let (c, r) = wram(index);
                assert_eq!(c, r, "wram0 byte at {address:04X} after {label}");
            }
            0xD => {
                let (c, r) = wram(bank_index);
                assert_eq!(c, r, "wram bank byte at {address:04X} after {label}");
            }
            0xF if address < 0xFE00 => {
                let (c, r) = wram(bank_index);
                assert_eq!(c, r, "echo byte at {address:04X} after {label}");
            }
            0xF if address < 0xFEA0 => {
                let index = address as usize & 0xFF;
                let c = Self::c_bytes(unsafe { oracle_memory_oam(self.oracle) }, GB_SIZE_OAM);
                assert_eq!(
                    c[index], self.host.oam[index],
                    "oam byte at {address:04X} after {label}"
                );
            }
            _ => {}
        }
    }

    pub fn load8(&mut self, address: u16) -> u8 {
        let c = unsafe { oracle_memory_load8(self.oracle, address) };
        let r = self.memory.load8(&mut self.host, address);
        self.assert_snapshot(&format!("load8 {address:04X}"));
        assert_eq!(c, r, "load8 {address:04X}");
        r
    }

    pub fn store8(&mut self, address: u16, value: u8) {
        unsafe { oracle_memory_store8(self.oracle, address, value) };
        self.memory.store8(&mut self.host, address, value);
        let label = format!("store8 {address:04X}:{value:02X}");
        self.assert_snapshot(&label);
        self.assert_store_byte(address, &label);
    }

    pub fn cpu_load8(&mut self, address: u16) -> u8 {
        let c = unsafe { oracle_memory_cpu_load8(self.oracle, address) };
        let r = self.memory.cpu_load8(&mut self.host, address);
        self.assert_snapshot(&format!("cpu_load8 {address:04X}"));
        assert_eq!(c, r, "cpu_load8 {address:04X}");
        r
    }

    pub fn set_active_region(&mut self, address: u16) {
        unsafe { oracle_memory_set_active_region(self.oracle, address) };
        self.memory.set_active_region(&self.host, address);
        self.assert_snapshot(&format!("setActiveRegion {address:04X}"));
    }

    pub fn current_segment(&mut self, address: u16) -> i32 {
        let c = unsafe { oracle_memory_current_segment(self.oracle, address) };
        let r = self.memory.current_segment(&self.host, address);
        assert_eq!(c, r, "currentSegment {address:04X}");
        self.assert_snapshot(&format!("currentSegment {address:04X}"));
        r
    }

    pub fn view8(&mut self, address: u16, segment: i32) -> u8 {
        let c = unsafe { oracle_memory_view8(self.oracle, address, segment) };
        let r = self.memory.view8(&mut self.host, address, segment);
        self.assert_snapshot(&format!("view8 {address:04X}:{segment}"));
        assert_eq!(c, r, "view8 {address:04X}:{segment}");
        r
    }

    pub fn patch8(&mut self, address: u16, value: i8, segment: i32) -> i8 {
        let c = unsafe { oracle_memory_patch8(self.oracle, address, value, segment) };
        let r = self
            .memory
            .patch8(&mut self.host, address, value, segment)
            .expect("patch path must report the old byte");
        self.assert_snapshot(&format!("patch8 {address:04X}:{segment}"));
        assert_eq!(c, i32::from(r), "patch8 {address:04X}:{segment}");
        r
    }

    /// `GBPatch8` where the C function may return before writing `old`.
    pub fn patch8_any(&mut self, address: u16, value: i8, segment: i32) -> Option<i8> {
        let c = unsafe { oracle_memory_patch8(self.oracle, address, value, segment) };
        let r = self.memory.patch8(&mut self.host, address, value, segment);
        self.assert_snapshot(&format!("patch8 {address:04X}:{segment}"));
        if let Some(old) = r {
            assert_eq!(c, i32::from(old), "patch8 {address:04X}:{segment}");
        }
        r
    }

    pub fn dma(&mut self, base: u16) {
        unsafe { oracle_memory_dma(self.oracle, base) };
        self.memory.dma(&mut self.host, base);
        self.assert_snapshot(&format!("dma {base:04X}"));
    }

    pub fn write_hdma5(&mut self, value: u8) -> u8 {
        let c = unsafe { oracle_memory_write_hdma5(self.oracle, value) };
        let r = self.memory.write_hdma5(&mut self.host, value);
        self.assert_snapshot(&format!("writeHDMA5 {value:02X}"));
        assert_eq!(c, r, "writeHDMA5 {value:02X}");
        r
    }

    pub fn switch_wram_bank(&mut self, bank: i32) {
        unsafe { oracle_memory_switch_wram_bank(self.oracle, bank) };
        self.memory.switch_wram_bank(bank);
        self.assert_snapshot(&format!("switchWramBank {bank}"));
    }

    pub fn reset(&mut self) {
        unsafe { oracle_memory_reset(self.oracle) };
        self.memory.reset(&mut self.host);
        self.assert_snapshot("reset");
        self.assert_all_arrays("reset");
    }

    pub fn tick(&mut self, cycles: i32) -> i32 {
        // `mTimingTick` returns a cached hint shared with the rest of the machine; the
        // observable deadline is `mTimingNextEvent`, compared by `assert_snapshot`.
        let _ = unsafe { oracle_memory_tick(self.oracle, cycles) };
        let r = self.memory.tick(&mut self.host, cycles);
        self.assert_snapshot(&format!("tick {cycles}"));
        r
    }

    pub fn next_event(&self) -> i32 {
        let c = unsafe { oracle_memory_next_event(self.oracle) };
        let r = self.memory.next_event_time(&self.host);
        assert_eq!(c, r, "nextEvent");
        r
    }

    pub fn set_events(&mut self, dma: Event, hdma: Event) {
        self.memory.set_events(dma, hdma);
    }

    pub fn set_master_cycles(&mut self, cycles: i32) {
        self.memory.master_cycles = cycles;
    }

    pub fn io_byte(&self, register: u8) -> u8 {
        self.memory.io[register as usize]
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe { oracle_memory_free(self.oracle) };
    }
}
