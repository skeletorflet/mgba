//! Differential tests against `src/gba/memory.c`.
//!
//! The C oracle compiles the real `memory.c`, `io.c` and `savedata.c` over flat region buffers.
//! A second light oracle backs the Rust host's I/O unit and a third one its savedata unit, so
//! both sides run the real subsystems while the memory bus itself is compared operation by
//! operation: return values, cycle counters, written bytes, waitstate/prefetch state, AGB print
//! mailboxes, renderer notifications and cart-hardware hooks.

use std::ffi::c_void;
use std::slice;

use gba_memory::{
    AccessSource, ExecutionMode, GBA_REG_DISPCNT, GBA_SIZE_BIOS, GBA_SIZE_EWRAM, GBA_SIZE_IWRAM,
    GBA_SIZE_OAM, GBA_SIZE_PALETTE_RAM, GBA_SIZE_VRAM_BACKING, LsmDirection, Memory, MemoryHost, SavedataType, UnlType,
};

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_new_light() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_set_bios(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_wram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_iwram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_io(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_pram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_vram(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_oam(handle: *mut c_void, data: *const u8, size: usize);
    fn oracle_set_rom(handle: *mut c_void, data: *const u8, size: usize, mask: u32);
    fn oracle_set_savedata_type(handle: *mut c_void, kind: i32);
    fn oracle_savedata_type(handle: *mut c_void) -> i32;
    fn oracle_savedata_init_kind(handle: *mut c_void, kind: i32);
    fn oracle_savedata_read_data(handle: *mut c_void, offset: u32) -> u8;
    fn oracle_savedata_write_data(handle: *mut c_void, offset: u32, value: u8);
    fn oracle_savedata_read_eeprom(handle: *mut c_void) -> u16;
    fn oracle_savedata_write_eeprom(handle: *mut c_void, value: u16, size: u32);
    fn oracle_savedata_read_flash(handle: *mut c_void, address: u16) -> u8;
    fn oracle_savedata_write_flash(handle: *mut c_void, address: u16, value: u8);
    fn oracle_savedata_mark_dirty(handle: *mut c_void);
    fn oracle_savedata_dirty(handle: *mut c_void) -> u32;
    fn oracle_savedata_data_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_savedata_data_size(handle: *mut c_void) -> usize;

    fn oracle_config(
        handle: *mut c_void,
        pc: u32,
        thumb: i32,
        prefetch0: u32,
        prefetch1: u32,
        performing_dma: i32,
        bus: u32,
        dma_pc: u32,
        active_region: i32,
        prefetch: i32,
        seq16: i32,
        nonseq16: i32,
    );
    fn oracle_set_video(
        handle: *mut c_void,
        stall_mask: u32,
        event_when: i32,
        master_cycles: u32,
        relative_cycles: i32,
        vcount: i32,
    );
    fn oracle_set_hardware(handle: *mut c_void, devices: i32, unl_type: i32);
    fn oracle_set_matrix_size(handle: *mut c_void, size: u32);
    fn oracle_set_gpr(handle: *mut c_void, index: i32, value: u32);
    fn oracle_print_flush(handle: *mut c_void);
    fn oracle_select_region(handle: *mut c_void, address: u32);
    fn oracle_adjust_waitstates(handle: *mut c_void, parameters: u16);
    fn oracle_adjust_ewram(handle: *mut c_void, parameters: u16);

    fn oracle_load32(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_load16(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_load8(handle: *mut c_void, address: u32, cycles: *mut i32) -> u32;
    fn oracle_load_bad(handle: *mut c_void) -> u32;
    fn oracle_store32(handle: *mut c_void, address: u32, value: u32, cycles: *mut i32);
    fn oracle_store16(handle: *mut c_void, address: u32, value: u16, cycles: *mut i32);
    fn oracle_store8(handle: *mut c_void, address: u32, value: u8, cycles: *mut i32);
    fn oracle_load_multiple(
        handle: *mut c_void,
        address: u32,
        mask: i32,
        direction: i32,
        cycles: *mut i32,
    ) -> u32;
    fn oracle_store_multiple(
        handle: *mut c_void,
        address: u32,
        mask: i32,
        direction: i32,
        cycles: *mut i32,
    ) -> u32;
    fn oracle_view32(handle: *mut c_void, address: u32) -> u32;
    fn oracle_view16(handle: *mut c_void, address: u32) -> u16;
    fn oracle_view8(handle: *mut c_void, address: u32) -> u8;
    fn oracle_patch32(handle: *mut c_void, address: u32, value: u32) -> i32;
    fn oracle_patch16(handle: *mut c_void, address: u32, value: u16) -> i16;
    fn oracle_patch8(handle: *mut c_void, address: u32, value: u8) -> i8;

    fn oracle_io_read(handle: *mut c_void, address: u32) -> u16;
    fn oracle_io_peek(handle: *mut c_void, address: u32) -> u16;
    fn oracle_io_write(handle: *mut c_void, address: u32, value: u16);
    fn oracle_io_write8(handle: *mut c_void, address: u32, value: u8);
    fn oracle_io_write32(handle: *mut c_void, address: u32, value: u32);

    fn oracle_active_region(handle: *mut c_void) -> i32;
    fn oracle_prefetch(handle: *mut c_void) -> i32;
    fn oracle_last_prefetched_pc(handle: *mut c_void) -> u32;
    fn oracle_bios_prefetch(handle: *mut c_void) -> u32;
    fn oracle_rom_size(handle: *mut c_void) -> u32;
    fn oracle_rom_mask(handle: *mut c_void) -> u32;
    fn oracle_pc(handle: *mut c_void) -> u32;
    fn oracle_gpr(handle: *mut c_void, index: i32) -> u32;
    fn oracle_waitstate(handle: *mut c_void, table: i32, region: i32) -> i32;
    fn oracle_cpu_seq16(handle: *mut c_void) -> i32;
    fn oracle_cpu_nonseq16(handle: *mut c_void) -> i32;
    fn oracle_cpu_seq32(handle: *mut c_void) -> i32;
    fn oracle_cpu_nonseq32(handle: *mut c_void) -> i32;
    fn oracle_performing_dma(handle: *mut c_void) -> i32;
    fn oracle_active_mask(handle: *mut c_void) -> u32;
    fn oracle_agb_print_protect(handle: *mut c_void) -> u32;
    fn oracle_agb_print_base(handle: *mut c_void) -> u32;
    fn oracle_agb_print_has_buffer(handle: *mut c_void) -> i32;
    fn oracle_agb_print_ctx(handle: *mut c_void, index: i32) -> u32;

    fn oracle_wram_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_iwram_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_bios_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_pram_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_vram_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_oam_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_rom_ptr(handle: *mut c_void) -> *const u8;
    fn oracle_io_ptr(handle: *mut c_void) -> *const u16;

    fn oracle_event_count(handle: *mut c_void) -> usize;
    fn oracle_event_kind(handle: *mut c_void, index: usize) -> i32;
    fn oracle_event_a(handle: *mut c_void, index: usize) -> u32;
    fn oracle_event_b(handle: *mut c_void, index: usize) -> u32;
    fn oracle_clear_events(handle: *mut c_void);
}

const EV_WRITE_VRAM: i32 = 1;
const EV_WRITE_PALETTE: i32 = 2;
const EV_WRITE_OAM: i32 = 3;
const EV_GPIO_WRITE: i32 = 6;
const EV_EREADER_READ: i32 = 7;
const EV_EREADER_READ_FLASH: i32 = 8;
const EV_EREADER_WRITE: i32 = 9;
const EV_EREADER_WRITE_FLASH: i32 = 10;
const EV_TILT_READ: i32 = 11;
const EV_TILT_WRITE: i32 = 12;
const EV_MATRIX_WRITE: i32 = 13;
const EV_MATRIX_WRITE16: i32 = 14;
const EV_UNL_WRITE_ROM: i32 = 15;
const EV_UNL_WRITE_SRAM: i32 = 16;
const EV_DMA_RECALCULATE: i32 = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Event {
    kind: i32,
    a: u32,
    b: u32,
}

#[derive(Clone, Copy, Debug)]
struct Config {
    pc: u32,
    thumb: bool,
    prefetch0: u32,
    prefetch1: u32,
    performing_dma: i32,
    bus: u32,
    dma_pc: u32,
    seq16: i32,
    nonseq16: i32,
    stall_mask: u32,
    event_until: i32,
    master_cycles: u32,
    relative_cycles: i32,
    vcount: i32,
    devices: i32,
    unl_type: i32,
    matrix_size: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pc: 0x0800_0000,
            thumb: false,
            prefetch0: 0x1122_3344,
            prefetch1: 0x5566_7788,
            performing_dma: 0,
            bus: 0xAABB_CCDD,
            dma_pc: 0x0800_0000,
            seq16: 2,
            nonseq16: 4,
            stall_mask: 0,
            event_until: 1000,
            master_cycles: 0,
            relative_cycles: 0,
            vcount: 0,
            devices: 0,
            unl_type: 0,
            matrix_size: 0,
        }
    }
}

struct Host {
    bios: Vec<u8>,
    wram: Vec<u8>,
    iwram: Vec<u8>,
    pram: Vec<u8>,
    vram: Vec<u8>,
    oam: Vec<u8>,
    rom: Vec<u8>,
    io: *mut c_void,
    save: *mut c_void,
    pc: u32,
    gprs: [u32; 16],
    mode: ExecutionMode,
    prefetch: [u32; 2],
    seq16: i32,
    nonseq16: i32,
    seq32: i32,
    nonseq32: i32,
    performing_dma: i32,
    bus: u32,
    dma_pc: u32,
    stall_mask: u32,
    event_until: i32,
    devices: i32,
    unl_type: i32,
    matrix_size: u32,
    events: Vec<Event>,
    debug: Vec<u8>,
}

impl Host {
    fn new(rom_size: usize, rom_capacity: usize, seed: u32) -> Self {
        let rom_size = rom_size.max(4);
        let rom_capacity = rom_capacity.max(rom_size);
        Self {
            bios: pattern(GBA_SIZE_BIOS, seed + 1),
            wram: pattern(GBA_SIZE_EWRAM, seed + 2),
            iwram: pattern(GBA_SIZE_IWRAM, seed + 3),
            pram: pattern(GBA_SIZE_PALETTE_RAM, seed + 4),
            vram: pattern(GBA_SIZE_VRAM_BACKING, seed + 5),
            oam: pattern(GBA_SIZE_OAM, seed + 6),
            rom: {
                let mut rom = pattern(rom_capacity, seed + 7);
                rom[rom_size..].fill(0);
                rom
            },
            io: std::ptr::null_mut(),
            save: std::ptr::null_mut(),
            pc: 0,
            gprs: [0; 16],
            mode: ExecutionMode::Arm,
            prefetch: [0; 2],
            seq16: 0,
            nonseq16: 0,
            seq32: 0,
            nonseq32: 0,
            performing_dma: 0,
            bus: 0,
            dma_pc: 0,
            stall_mask: 0,
            event_until: 1000,
            devices: 0,
            unl_type: 0,
            matrix_size: 0,
            events: Vec::new(),
            debug: Vec::new(),
        }
    }

    fn display_mode(&self) -> u8 {
        (unsafe { oracle_io_peek(self.io, GBA_REG_DISPCNT) } & 7) as u8
    }

    fn sync_io_peer(&self) {
        unsafe {
            oracle_config(
                self.io,
                self.pc,
                i32::from(self.mode == ExecutionMode::Thumb),
                self.prefetch[0],
                self.prefetch[1],
                self.performing_dma,
                self.bus,
                self.dma_pc,
                0,
                0,
                self.seq16,
                self.nonseq16,
            );
        }
    }

    fn push(&mut self, kind: i32, a: u32, b: u32) {
        self.events.push(Event { kind, a, b });
    }
}

impl MemoryHost for Host {
    fn bios(&self) -> &[u8] {
        &self.bios
    }
    fn wram(&self) -> &[u8] {
        &self.wram
    }
    fn wram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }
    fn iwram(&self) -> &[u8] {
        &self.iwram
    }
    fn iwram_mut(&mut self) -> &mut [u8] {
        &mut self.iwram
    }
    fn palette(&self) -> &[u8] {
        &self.pram
    }
    fn palette_mut(&mut self) -> &mut [u8] {
        &mut self.pram
    }
    fn vram(&self) -> &[u8] {
        &self.vram
    }
    fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.vram
    }
    fn oam(&self) -> &[u8] {
        &self.oam
    }
    fn oam_mut(&mut self) -> &mut [u8] {
        &mut self.oam
    }
    fn rom(&self) -> &[u8] {
        &self.rom
    }
    fn rom_mut(&mut self) -> &mut [u8] {
        &mut self.rom
    }

    fn io_read(&mut self, address: u32) -> u16 {
        self.sync_io_peer();
        unsafe { oracle_io_read(self.io, address) }
    }
    fn io_write(&mut self, address: u32, value: u16) {
        unsafe { oracle_io_write(self.io, address, value) }
    }
    fn io_write8(&mut self, address: u32, value: u8) {
        unsafe { oracle_io_write8(self.io, address, value) }
    }
    fn io_write32(&mut self, address: u32, value: u32) {
        unsafe { oracle_io_write32(self.io, address, value) }
    }
    fn io_peek(&self, address: u32) -> u16 {
        unsafe { oracle_io_peek(self.io, address) }
    }

    fn display_mode(&self) -> u8 {
        Host::display_mode(self)
    }
    fn video_stall_mask(&self) -> u32 {
        self.stall_mask
    }
    fn video_event_until(&self) -> i32 {
        self.event_until
    }
    fn write_vram(&mut self, address: u32) {
        self.push(EV_WRITE_VRAM, address, 0);
    }
    fn write_palette(&mut self, address: u32, value: u16) {
        self.push(EV_WRITE_PALETTE, address, u32::from(value));
    }
    fn write_oam(&mut self, index: u32) {
        self.push(EV_WRITE_OAM, index, 0);
    }

    fn pc(&self) -> u32 {
        self.pc
    }
    fn set_pc(&mut self, value: u32) {
        self.pc = value;
        self.gprs[15] = value;
    }
    fn gpr(&self, index: usize) -> u32 {
        self.gprs[index]
    }
    fn set_gpr(&mut self, index: usize, value: u32) {
        self.gprs[index] = value;
        if index == 15 {
            self.pc = value;
        }
    }
    fn execution_mode(&self) -> ExecutionMode {
        self.mode
    }
    fn prefetch(&self, index: usize) -> u32 {
        self.prefetch[index]
    }
    fn active_seq_cycles16(&self) -> i32 {
        self.seq16
    }
    fn active_nonseq_cycles16(&self) -> i32 {
        self.nonseq16
    }
    fn set_active_cycles(&mut self, seq32: i32, seq16: i32, nonseq32: i32, nonseq16: i32) {
        self.seq32 = seq32;
        self.seq16 = seq16;
        self.nonseq32 = nonseq32;
        self.nonseq16 = nonseq16;
    }
    fn set_active_mask(&mut self, _mask: u32) {}
    fn set_access_source(&mut self, _source: AccessSource) {}
    fn performing_dma(&self) -> i32 {
        self.performing_dma
    }
    fn bus(&self) -> u32 {
        self.bus
    }
    fn dma_pc(&self) -> u32 {
        self.dma_pc
    }
    fn dma_recalculate_cycles(&mut self) {
        self.push(EV_DMA_RECALCULATE, 0, 0);
    }
    fn debug_print(&mut self, text: &[u8]) {
        self.debug.extend_from_slice(text);
    }

    fn savedata_type(&self) -> SavedataType {
        SavedataType::from_raw(unsafe { oracle_savedata_type(self.save) })
    }
    fn savedata_init_sram(&mut self) {
        unsafe { oracle_savedata_init_kind(self.save, 0) }
    }
    fn savedata_init_flash(&mut self) {
        unsafe { oracle_savedata_init_kind(self.save, 1) }
    }
    fn savedata_init_eeprom(&mut self) {
        unsafe { oracle_savedata_init_kind(self.save, 2) }
    }
    fn savedata_read_eeprom(&mut self) -> u16 {
        unsafe { oracle_savedata_read_eeprom(self.save) }
    }
    fn savedata_write_eeprom(&mut self, value: u16, write_size: u32) {
        unsafe { oracle_savedata_write_eeprom(self.save, value, write_size) }
    }
    fn savedata_read_flash(&mut self, address: u16) -> u8 {
        unsafe { oracle_savedata_read_flash(self.save, address) }
    }
    fn savedata_write_flash(&mut self, address: u16, value: u8) {
        unsafe { oracle_savedata_write_flash(self.save, address, value) }
    }
    fn savedata_read_data(&self, offset: u32) -> u8 {
        unsafe { oracle_savedata_read_data(self.save, offset) }
    }
    fn savedata_write_data(&mut self, offset: u32, value: u8) {
        unsafe { oracle_savedata_write_data(self.save, offset, value) }
    }
    fn savedata_mark_dirty(&mut self) {
        unsafe { oracle_savedata_mark_dirty(self.save) }
    }

    fn has_gpio(&self) -> bool {
        self.devices & 0x1F != 0
    }
    fn gpio_write(&mut self, address: u32, value: u16) {
        self.push(EV_GPIO_WRITE, address, u32::from(value));
    }
    fn has_ereader(&self) -> bool {
        self.devices & 0x80 != 0
    }
    fn ereader_read(&mut self, address: u32) -> u16 {
        self.push(EV_EREADER_READ, address, 0);
        0x1234
    }
    fn ereader_read_flash(&mut self, address: u32) -> u8 {
        self.push(EV_EREADER_READ_FLASH, address, 0);
        0x34
    }
    fn ereader_write(&mut self, address: u32, value: u16) {
        self.push(EV_EREADER_WRITE, address, u32::from(value));
    }
    fn ereader_write_flash(&mut self, address: u32, value: u8) {
        self.push(EV_EREADER_WRITE_FLASH, address, u32::from(value));
    }
    fn has_tilt(&self) -> bool {
        self.devices & 0x10 != 0
    }
    fn tilt_read(&mut self, address: u32) -> u8 {
        self.push(EV_TILT_READ, address, 0);
        0x5A
    }
    fn tilt_write(&mut self, address: u32, value: u8) {
        self.push(EV_TILT_WRITE, address, u32::from(value));
    }
    fn matrix_size(&self) -> u32 {
        self.matrix_size
    }
    fn matrix_write(&mut self, address: u32, value: u32) {
        self.push(EV_MATRIX_WRITE, address, value);
    }
    fn matrix_write16(&mut self, address: u32, value: u16) {
        self.push(EV_MATRIX_WRITE16, address, u32::from(value));
    }
    fn unl_type(&self) -> UnlType {
        UnlType::from_raw(self.unl_type)
    }
    fn unl_write_rom(&mut self, address: u32, value: u16) {
        self.push(EV_UNL_WRITE_ROM, address, u32::from(value));
    }
    fn unl_write_sram(&mut self, address: u32, value: u8) {
        self.push(EV_UNL_WRITE_SRAM, address, u32::from(value));
    }
}

fn pattern(len: usize, seed: u32) -> Vec<u8> {
    let mut data = vec![0u8; len];
    let mut state = seed.wrapping_mul(0x9E37_79B9).wrapping_add(1);
    for byte in &mut data {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *byte = state as u8;
    }
    data
}

fn next_random(state: &mut u64) -> u32 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    (x >> 16) as u32
}

unsafe fn c_bytes(ptr: *const u8, len: usize) -> &'static [u8] {
    unsafe { slice::from_raw_parts(ptr, len) }
}

unsafe fn c_words(ptr: *const u16, len: usize) -> &'static [u16] {
    unsafe { slice::from_raw_parts(ptr, len) }
}

struct Fixture {
    c: *mut c_void,
    rust_io: *mut c_void,
    rust_save: *mut c_void,
    mem: Memory<Host>,
}

impl Fixture {
    fn new(rom_size: usize, rom_capacity: usize, seed: u32) -> Self {
        let c = unsafe { oracle_new() };
        let rust_io = unsafe { oracle_new_light() };
        let rust_save = unsafe { oracle_new_light() };
        assert!(!c.is_null() && !rust_io.is_null() && !rust_save.is_null());
        let mut host = Host::new(rom_size, rom_capacity, seed);
        host.io = rust_io;
        host.save = rust_save;

        let mask = if rom_size == 0 {
            0
        } else {
            (rom_size.next_power_of_two() - 1) as u32
        };
        unsafe {
            for target in [c, rust_io] {
                oracle_set_io(
                    target,
                    host.io_bytes().as_ptr(),
                    host.io_bytes().len(),
                );
            }
        }
        unsafe {
            oracle_set_bios(c, host.bios.as_ptr(), host.bios.len());
            oracle_set_wram(c, host.wram.as_ptr(), host.wram.len());
            oracle_set_iwram(c, host.iwram.as_ptr(), host.iwram.len());
            oracle_set_pram(c, host.pram.as_ptr(), host.pram.len());
            oracle_set_vram(c, host.vram.as_ptr(), host.vram.len());
            oracle_set_oam(c, host.oam.as_ptr(), host.oam.len());
            oracle_set_rom(c, host.rom.as_ptr(), rom_size.max(4), mask);
        }
        let mut mem = Memory::new(host, rom_size.max(4), mask);
        mem.host_mut().io = rust_io;
        mem.host_mut().save = rust_save;
        Self {
            c,
            rust_io,
            rust_save,
            mem,
        }
    }

    fn configure(&mut self, config: &Config) {
        let active_region = self.mem.active_region();
        let prefetch = self.mem.prefetch();
        unsafe {
            oracle_config(
                self.c,
                config.pc,
                i32::from(config.thumb),
                config.prefetch0,
                config.prefetch1,
                config.performing_dma,
                config.bus,
                config.dma_pc,
                active_region,
                i32::from(prefetch),
                config.seq16,
                config.nonseq16,
            );
            oracle_set_video(
                self.c,
                config.stall_mask,
                config.event_until,
                config.master_cycles,
                config.relative_cycles,
                config.vcount,
            );
            oracle_set_hardware(self.c, config.devices, config.unl_type);
            oracle_set_matrix_size(self.c, config.matrix_size);
            oracle_clear_events(self.c);
        }
        let host = self.mem.host_mut();
        host.pc = config.pc;
        host.gprs[15] = config.pc;
        host.mode = if config.thumb {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        };
        host.prefetch = [config.prefetch0, config.prefetch1];
        host.seq16 = config.seq16;
        host.nonseq16 = config.nonseq16;
        host.seq32 = config.seq16;
        host.nonseq32 = config.nonseq16;
        host.performing_dma = config.performing_dma;
        host.bus = config.bus;
        host.dma_pc = config.dma_pc;
        host.stall_mask = config.stall_mask;
        host.event_until = config
            .event_until
            .wrapping_sub(config.master_cycles as i32)
            .wrapping_sub(config.relative_cycles);
        host.devices = config.devices;
        host.unl_type = config.unl_type;
        host.matrix_size = config.matrix_size;
        host.events.clear();
    }

    fn set_savedata(&mut self, kind: i32) {
        unsafe {
            oracle_set_savedata_type(self.c, kind);
            oracle_set_savedata_type(self.rust_save, kind);
        }
    }

    fn load(&mut self, width: u32, address: u32) -> (u32, i32) {
        let mut c_cycles = 0i32;
        let mut r_cycles = 0i32;
        let (c_value, r_value) = unsafe {
            match width {
                1 => (
                    oracle_load8(self.c, address, &mut c_cycles),
                    self.mem.load8(address, Some(&mut r_cycles)),
                ),
                2 => (
                    oracle_load16(self.c, address, &mut c_cycles),
                    self.mem.load16(address, Some(&mut r_cycles)),
                ),
                _ => (
                    oracle_load32(self.c, address, &mut c_cycles),
                    self.mem.load32(address, Some(&mut r_cycles)),
                ),
            }
        };
        assert_eq!(c_value, r_value, "load{width} {address:08X} value");
        assert_eq!(c_cycles, r_cycles, "load{width} {address:08X} cycles");
        self.assert_memory_state();
        (r_value, r_cycles)
    }

    fn store(&mut self, width: u32, address: u32, value: u32) -> i32 {
        let mut c_cycles = 0i32;
        let mut r_cycles = 0i32;
        unsafe {
            match width {
                1 => {
                    oracle_store8(self.c, address, value as u8, &mut c_cycles);
                    self.mem.store8(address, value as u8, Some(&mut r_cycles));
                }
                2 => {
                    oracle_store16(self.c, address, value as u16, &mut c_cycles);
                    self.mem
                        .store16(address, value as u16, Some(&mut r_cycles));
                }
                _ => {
                    oracle_store32(self.c, address, value, &mut c_cycles);
                    self.mem.store32(address, value, Some(&mut r_cycles));
                }
            }
        }
        assert_eq!(c_cycles, r_cycles, "store{width} {address:08X} cycles");
        self.assert_memory_state();
        r_cycles
    }

    fn select_region(&mut self, address: u32) {
        unsafe { oracle_select_region(self.c, address) };
        let region = self.mem.select_active_region(address);
        assert_eq!(region, unsafe { oracle_active_region(self.c) });
        self.assert_memory_state();
    }

    fn adjust_waitstates(&mut self, parameters: u16) {
        if self.mem.active_region() < 0 {
            self.select_region(0);
        }
        unsafe { oracle_adjust_waitstates(self.c, parameters) };
        self.mem.adjust_waitstates(parameters);
        self.assert_memory_state();
    }

    fn adjust_ewram(&mut self, parameters: u16) {
        if self.mem.active_region() < 0 {
            self.select_region(0);
        }
        unsafe { oracle_adjust_ewram(self.c, parameters) };
        self.mem.adjust_ewram_waitstates(parameters);
        self.assert_memory_state();
    }

    fn assert_memory_state(&self) {
        let host = self.mem.host();
        unsafe {
            assert_bytes(oracle_wram_ptr(self.c), &host.wram, "wram");
            assert_bytes(oracle_iwram_ptr(self.c), &host.iwram, "iwram");
            assert_bytes(oracle_bios_ptr(self.c), &host.bios, "bios");
            assert_bytes(oracle_pram_ptr(self.c), &host.pram, "palette");
            assert_bytes(oracle_vram_ptr(self.c), &host.vram, "vram");
            assert_bytes(oracle_oam_ptr(self.c), &host.oam, "oam");
            let rom_len = self.mem.rom_size().min(host.rom.len());
            assert_bytes(oracle_rom_ptr(self.c), &host.rom[..rom_len], "rom");

            assert_eq!(oracle_active_region(self.c), self.mem.active_region());
            assert_eq!(oracle_active_mask(self.c), self.mem.active_mask());
            assert_eq!(
                oracle_prefetch(self.c) != 0,
                self.mem.prefetch(),
                "prefetch flag"
            );
            assert_eq!(
                oracle_last_prefetched_pc(self.c),
                self.mem.last_prefetched_pc());
            assert_eq!(oracle_bios_prefetch(self.c), self.mem.bios_prefetch());
            assert_eq!(oracle_rom_size(self.c) as usize, self.mem.rom_size());
            assert_eq!(oracle_rom_mask(self.c), self.mem.rom_mask());
            assert_eq!(oracle_performing_dma(self.c), host.performing_dma);

            for table in 0..4 {
                for region in 0..16 {
                    let expected = match table {
                        0 => self.mem.waitstates_seq32(region),
                        1 => self.mem.waitstates_seq16(region),
                        2 => self.mem.waitstates_nonseq32(region),
                        _ => self.mem.waitstates_nonseq16(region),
                    };
                    assert_eq!(
                        oracle_waitstate(self.c, table, region as i32),
                        expected,
                        "waitstate table {table} region {region}"
                    );
                }
            }

            assert_eq!(oracle_cpu_seq16(self.c), host.seq16);
            assert_eq!(oracle_cpu_nonseq16(self.c), host.nonseq16);
            assert_eq!(oracle_cpu_seq32(self.c), host.seq32);
            assert_eq!(oracle_cpu_nonseq32(self.c), host.nonseq32);
            assert_eq!(oracle_pc(self.c), host.pc);
            for index in 0..16 {
                assert_eq!(oracle_gpr(self.c, index), host.gprs[index as usize], "gpr {index}");
            }

            assert_eq!(
                oracle_agb_print_protect(self.c) as u16,
                self.mem.agb_print_protect()
            );
            assert_eq!(oracle_agb_print_base(self.c), self.mem.agb_print_base());
            assert_eq!(
                oracle_agb_print_has_buffer(self.c) != 0,
                self.mem.agb_print_has_buffer()
            );
            let ctx = self.mem.agb_print_ctx();
            for (index, expected) in [
                u32::from(ctx.request),
                u32::from(ctx.bank),
                u32::from(ctx.get),
                u32::from(ctx.put),
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(
                    oracle_agb_print_ctx(self.c, index as i32),
                    expected,
                    "agb print ctx {index}"
                );
            }

            let c_io = c_words(oracle_io_ptr(self.c), 512);
            let r_io = c_words(oracle_io_ptr(self.rust_io), 512);
            assert_eq!(c_io, r_io, "io block");

            let c_save = oracle_savedata_type(self.c);
            let r_save = oracle_savedata_type(self.rust_save);
            assert_eq!(c_save, r_save, "savedata type");
            assert_eq!(
                oracle_savedata_dirty(self.c),
                oracle_savedata_dirty(self.rust_save),
                "savedata dirty"
            );
            if c_save == SavedataType::Sram.raw() || c_save == SavedataType::Sram512.raw() {
                let len = oracle_savedata_data_size(self.c);
                if len != 0 {
                    let c_data = c_bytes(oracle_savedata_data_ptr(self.c), len);
                    let r_data = c_bytes(oracle_savedata_data_ptr(self.rust_save), len);
                    assert_eq!(c_data, r_data, "savedata data");
                }
            }

            assert_events(self.c, &host.events);
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        unsafe {
            oracle_free(self.c);
            oracle_free(self.rust_io);
            oracle_free(self.rust_save);
        }
    }
}

impl Host {
    fn io_bytes(&self) -> Vec<u8> {
        unsafe { c_words(oracle_io_ptr(self.io), 512) }
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }
}

unsafe fn assert_bytes(c_ptr: *const u8, rust: &[u8], what: &str) {
    let c = unsafe { c_bytes(c_ptr, rust.len()) };
    if c != rust {
        let index = c
            .iter()
            .zip(rust)
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        panic!(
            "{what} differs at {index:06X}: C {:02X} Rust {:02X}",
            c[index], rust[index]
        );
    }
}

fn assert_events(c: *mut c_void, rust: &[Event]) {
    unsafe {
        let mut c_events = Vec::new();
        for index in 0..oracle_event_count(c) {
            let kind = oracle_event_kind(c, index);
            if matches!(
                kind,
                EV_WRITE_VRAM
                    | EV_WRITE_PALETTE
                    | EV_WRITE_OAM
                    | EV_GPIO_WRITE
                    | EV_EREADER_READ
                    | EV_EREADER_READ_FLASH
                    | EV_EREADER_WRITE
                    | EV_EREADER_WRITE_FLASH
                    | EV_TILT_READ
                    | EV_TILT_WRITE
                    | EV_MATRIX_WRITE
                    | EV_MATRIX_WRITE16
                    | EV_UNL_WRITE_ROM
                    | EV_UNL_WRITE_SRAM
                    | EV_DMA_RECALCULATE
            ) {
                c_events.push(Event {
                    kind,
                    a: oracle_event_a(c, index),
                    b: oracle_event_b(c, index),
                });
            }
        }
        let rust_events: Vec<Event> = rust
            .iter()
            .copied()
            .filter(|event| {
                matches!(
                    event.kind,
                    EV_WRITE_VRAM
                        | EV_WRITE_PALETTE
                        | EV_WRITE_OAM
                        | EV_GPIO_WRITE
                        | EV_EREADER_READ
                        | EV_EREADER_READ_FLASH
                        | EV_EREADER_WRITE
                        | EV_EREADER_WRITE_FLASH
                        | EV_TILT_READ
                        | EV_TILT_WRITE
                        | EV_MATRIX_WRITE
                        | EV_MATRIX_WRITE16
                        | EV_UNL_WRITE_ROM
                        | EV_UNL_WRITE_SRAM
                        | EV_DMA_RECALCULATE
                )
            })
            .collect();
        assert_eq!(c_events, rust_events, "renderer/hardware events");
    }
}

const REGION_BASES: [u32; 15] = [
    0x0000_0000,
    0x0200_0000,
    0x0300_0000,
    0x0400_0000,
    0x0500_0000,
    0x0600_0000,
    0x0700_0000,
    0x0800_0000,
    0x0900_0000,
    0x0A00_0000,
    0x0B00_0000,
    0x0C00_0000,
    0x0D00_0000,
    0x0E00_0000,
    0x0F00_0000,
];

const OFFSETS: [u32; 40] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 0x10, 0xFFC, 0xFFD, 0xFFE, 0xFFF, 0x1000, 0x1001, 0x1FFC,
    0x1FFE, 0x1FFF, 0x2000, 0x3FFC, 0x3FFE, 0x3FFF, 0x4000, 0x7FFC, 0x7FFE, 0x7FFF, 0x8000,
    0x17FFC, 0x17FFE, 0x1FFFC, 0x1FFFE, 0x1FFFF, 0x20000, 0xFE0000, 0xFE2FFE, 0xFFFFC,
    0xFFFFE, 0x100000, 0x100001,
];

#[test]
fn exhaustive_loads_and_stores_across_regions() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x1234_5678);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Sram.raw());
    fixture.adjust_waitstates(0x4317);

    for base in REGION_BASES {
        fixture.select_region(base);
        for offset in OFFSETS {
            let address = base.wrapping_add(offset);
            for width in [1u32, 2, 4] {
                fixture.load(width, address);
                let value = pattern_value(address, width);
                fixture.store(width, address, value);
                fixture.load(width, address);
            }
        }
    }
}

fn pattern_value(address: u32, width: u32) -> u32 {
    let mut state = u64::from(address) ^ (u64::from(width) << 40) ^ 0x5DEE_CE66;
    next_random(&mut state)
}

#[test]
fn random_fuzz_matches_c() {
    let mut fixture = Fixture::new(0x4000, 0x4000, 0xDEAD_BEEF);
    let mut config = Config::default();
    fixture.configure(&config);
    fixture.set_savedata(SavedataType::Sram.raw());
    fixture.adjust_waitstates(0x0014);
    let mut state = 0x1234_5678_9ABC_DEF0u64;

    for step in 0..6000 {
        if step % 97 == 0 {
            config.pc = next_random(&mut state) & 0x0FFF_FFFC;
            config.thumb = next_random(&mut state) & 1 != 0;
            config.prefetch0 = next_random(&mut state);
            config.prefetch1 = next_random(&mut state);
            config.performing_dma = (next_random(&mut state) & 3 == 0) as i32;
            config.bus = next_random(&mut state);
            config.dma_pc = config.pc.wrapping_sub(4);
            config.seq16 = (next_random(&mut state) % 9) as i32;
            config.nonseq16 = config.seq16 + (next_random(&mut state) % 5) as i32;
            config.stall_mask = if next_random(&mut state) & 1 != 0 {
                next_random(&mut state)
            } else {
                0
            };
            config.event_until = (next_random(&mut state) % 2048) as i32;
            config.master_cycles = next_random(&mut state);
            config.relative_cycles = (next_random(&mut state) % 7) as i32;
            config.vcount = (next_random(&mut state) % 228) as i32;
            config.devices = if next_random(&mut state) & 3 == 0 {
                (next_random(&mut state) & 0x9F) as i32
            } else {
                0
            };
            config.unl_type = if next_random(&mut state) & 7 == 0 {
                (next_random(&mut state) % 3) as i32
            } else {
                0
            };
            config.matrix_size = if next_random(&mut state) & 7 == 0 {
                next_random(&mut state) & 0x3FF
            } else {
                0
            };
            fixture.configure(&config);
            if next_random(&mut state) & 3 == 0 {
                fixture.adjust_waitstates((next_random(&mut state) & 0x5FFF) as u16);
            }
            if next_random(&mut state) & 7 == 0 {
                fixture.adjust_ewram((next_random(&mut state) & 0x3F00) as u16);
            }
        }
        if step % 211 == 0 {
            let base = REGION_BASES[(next_random(&mut state) as usize) % REGION_BASES.len()];
            fixture.select_region(base);
        }

        let base = REGION_BASES[(next_random(&mut state) as usize) % REGION_BASES.len()];
        let offset = next_random(&mut state) & 0x001F_FFFF;
        let mut address = base.wrapping_add(offset);
        if address >> 24 == 4 {
            let low = address & 0xFFF;
            if (0x204..0x206).contains(&low) || (0x800..0x804).contains(&low) {
                address = (address & !0xFFF) | 0x100;
            }
        }
        let width = [1u32, 2, 4][(next_random(&mut state) as usize) % 3];
        if next_random(&mut state) & 1 == 0 {
            fixture.load(width, address);
        } else {
            fixture.store(width, address, next_random(&mut state));
        }
    }
}

#[test]
fn open_bus_and_bios_protection() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x1111_2222);
    let mut config = Config {
        pc: 0x0800_0010,
        ..Config::default()
    };
    fixture.configure(&config);
    fixture.set_savedata(SavedataType::Sram.raw());

    let mut state = 0xBAD5_EED0_1234_5678u64;
    for _ in 0..2000 {
        config.thumb = next_random(&mut state) & 1 != 0;
        config.pc = next_random(&mut state) & 0x0FFF_FFFE;
        config.prefetch0 = next_random(&mut state);
        config.prefetch1 = next_random(&mut state);
        config.performing_dma = (next_random(&mut state) & 1 != 0) as i32;
        config.bus = next_random(&mut state);
        config.dma_pc = config
            .pc
            .wrapping_sub(if config.thumb { 2 } else { 4 });
        fixture.configure(&config);

        let c_bad;
        let r_bad;
        unsafe {
            c_bad = oracle_load_bad(fixture.c);
            r_bad = fixture.mem.load_bad();
        }
        assert_eq!(c_bad, r_bad, "load bad");

        for address in [
            0x0100_0000,
            0x0100_0001,
            0x0140_0000,
            0x0400_0002,
            0x0800_1000,
            0x0800_1001,
            0x0E00_8000,
        ] {
            for width in [1u32, 2, 4] {
                fixture.load(width, address);
            }
        }

        // BIOS protection: only an active BIOS region exposes the BIOS bytes.
        fixture.select_region(0x0200_0000);
        let hidden_bios = fixture.load(4, 0);
        fixture.select_region(0);
        let visible_bios = fixture.load(4, 0);
        assert_ne!(hidden_bios.0, visible_bios.0, "BIOS protection");
        fixture.load(1, 0x3FFF);
        fixture.load(2, 0x3FFE);
        fixture.select_region(0x0800_0000);
    }
}

#[test]
fn waitstates_cycles_and_prefetch() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x3333_4444);
    fixture.set_savedata(SavedataType::Sram.raw());
    let mut config = Config::default();
    fixture.configure(&config);

    for parameters in [
        0x0000u16, 0x0003, 0x0014, 0x0040, 0x0080, 0x0100, 0x0400, 0x4317, 0x5FFF, 0x4000,
        0x7FFF,
    ] {
        fixture.adjust_waitstates(parameters);
        for prefetch in [false, true] {
            if prefetch != fixture.mem.prefetch() {
                fixture.adjust_waitstates(parameters | 0x4000);
            }
            for pc in [0x0200_0000u32, 0x0800_1000, 0x0800_0004, 0x0300_0000] {
                config.pc = pc;
                config.prefetch0 = pc;
                config.prefetch1 = pc.wrapping_add(4);
                config.seq16 = 2 + (pc & 3) as i32;
                config.nonseq16 = 5 + (pc & 7) as i32;
                fixture.configure(&config);
                for base in [
                    0x0200_0000u32,
                    0x0300_0000,
                    0x0400_0000,
                    0x0500_0000,
                    0x0600_0000,
                    0x0800_0000,
                    0x0A00_0000,
                    0x0C00_0000,
                    0x0E00_0000,
                ] {
                    for offset in [0u32, 2, 4, 6, 0x100, 0x3FF8, 0x7FF8] {
                        let address = base + offset;
                        for width in [1u32, 2, 4] {
                            fixture.load(width, address);
                            fixture.store(width, address, 0x1234_5678);
                        }
                    }
                }
                fixture.mem.host_mut().events.clear();
                unsafe { oracle_clear_events(fixture.c) };
            }
        }
    }
}

#[test]
fn vram_stalls_match() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x5555_6666);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Sram.raw());
    let mut config = Config::default();
    for stall_mask in [0u32, 1, 0x300, 0x7FF, 0x101, u32::MAX] {
        for event_until in [0i32, 1, 5, 31, 32, 1000, -1, -5] {
            for master in [0u32, 17, 1000] {
                config.stall_mask = stall_mask;
                config.event_until = event_until;
                config.master_cycles = master;
                config.relative_cycles = 3;
                fixture.configure(&config);
                for offset in [0u32, 1, 2, 0x3FFE, 0x7FFE, 0x10000, 0x14000, 0x17FFE, 0x1FFFE] {
                    for width in [1u32, 2, 4] {
                        fixture.load(width, 0x0600_0000 + offset);
                        fixture.store(width, 0x0600_0000 + offset, 0xDEAD_BEEF);
                    }
                }
            }
        }
    }
}

#[test]
fn multiple_transfers_match() {
    let mut fixture = Fixture::new(0x4000, 0x4000, 0x7777_8888);
    let mut config = Config::default();
    fixture.configure(&config);
    fixture.set_savedata(SavedataType::Sram.raw());
    let mut state = 0x0FED_CBA9_8765_4321u64;

    for _ in 0..1200 {
        if next_random(&mut state) & 7 == 0 {
            config.pc = next_random(&mut state) & 0x0FFF_FFFC;
            config.thumb = next_random(&mut state) & 1 != 0;
            config.seq16 = (next_random(&mut state) % 9) as i32;
            config.nonseq16 = config.seq16 + (next_random(&mut state) % 3) as i32;
            fixture.configure(&config);
        }
        let base = REGION_BASES[(next_random(&mut state) as usize) % REGION_BASES.len()];
        let address = base.wrapping_add(next_random(&mut state) & 0x1FFFF);
        let mask = next_random(&mut state);
        let direction = LsmDirection(next_random(&mut state) & 3);
        for index in 0..15 {
            let value = next_random(&mut state);
            fixture.mem.host_mut().gprs[index] = value;
            unsafe { oracle_set_gpr(fixture.c, index as i32, value) };
        }
        let mut c_cycles = 0i32;
        let mut r_cycles = 0i32;
        let (c_value, r_value) = unsafe {
            if next_random(&mut state) & 1 == 0 {
                let c = oracle_load_multiple(
                    fixture.c,
                    address,
                    mask as i32,
                    direction.0 as i32,
                    &mut c_cycles,
                );
                let r = fixture.mem.load_multiple(
                    address,
                    mask,
                    direction,
                    Some(&mut r_cycles),
                );
                (c, r)
            } else {
                let c = oracle_store_multiple(
                    fixture.c,
                    address,
                    mask as i32,
                    direction.0 as i32,
                    &mut c_cycles,
                );
                let r = fixture
                    .mem
                    .store_multiple(address, mask, direction, Some(&mut r_cycles));
                (c, r)
            }
        };
        assert_eq!(c_value, r_value, "multiple return address");
        assert_eq!(c_cycles, r_cycles, "multiple cycles");
        fixture.assert_memory_state();
    }
}

#[test]
fn view_and_patch_match() {
    let mut fixture = Fixture::new(0x1000, 0x200_0000, 0x9999_AAAA);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Sram.raw());
    let mut state = 0x1357_9BDF_2468_ACE0u64;

    for _ in 0..1500 {
        let base = REGION_BASES[(next_random(&mut state) as usize) % REGION_BASES.len()];
        let address = base.wrapping_add(next_random(&mut state) & 0xFFFF);
        let width = [1u32, 2, 4][(next_random(&mut state) as usize) % 3];
        let value = next_random(&mut state);

        let c_old;
        let r_old;
        let c_value;
        let r_value;
        unsafe {
            match width {
                1 => {
                    c_value = u32::from(oracle_view8(fixture.c, address));
                    r_value = u32::from(fixture.mem.view8(address));
                    c_old = i32::from(oracle_patch8(fixture.c, address, value as u8));
                    r_old = i32::from(fixture.mem.patch8(address, value as u8));
                }
                2 => {
                    c_value = u32::from(oracle_view16(fixture.c, address));
                    r_value = u32::from(fixture.mem.view16(address));
                    c_old = i32::from(oracle_patch16(fixture.c, address, value as u16));
                    r_old = i32::from(fixture.mem.patch16(address, value as u16));
                }
                _ => {
                    c_value = oracle_view32(fixture.c, address);
                    r_value = fixture.mem.view32(address);
                    c_old = oracle_patch32(fixture.c, address, value);
                    r_old = fixture.mem.patch32(address, value);
                }
            }
        }
        assert_eq!(c_value, r_value, "view{width} {address:08X}");
        assert_eq!(c_old, r_old, "patch{width} {address:08X}");
        fixture.assert_memory_state();
    }
}

#[test]
fn savedata_windows_match() {
    for (kind, writes) in [
        (SavedataType::Sram, 400u32),
        (SavedataType::Sram512, 400),
        (SavedataType::Flash512, 120),
        (SavedataType::Eeprom, 80),
    ] {
        let mut fixture = Fixture::new(0x1000, 0x1000, 0xCAFE_BABE);
        fixture.configure(&Config::default());
        fixture.set_savedata(kind.raw());
        let mut state = 0x2468_ACE0_1357_9BDFu64;
        for _ in 0..writes {
            let offset = next_random(&mut state);
            let address = match kind {
                SavedataType::Sram | SavedataType::Sram512 => {
                    [0x0E00_0000u32, 0x0F00_0000][(next_random(&mut state) as usize) % 2]
                        .wrapping_add(offset & 0x1FFFF)
                }
                SavedataType::Flash512 => 0x0E00_0000 | (offset & 0xFFFF),
                SavedataType::Eeprom => 0x0D00_0000 | (offset & 0x1FFFF),
                _ => unreachable!(),
            };
            let width = [1u32, 2, 4][(next_random(&mut state) as usize) % 3];
            if kind == SavedataType::Eeprom && width < 2 {
                fixture.load(2, address & !1);
                fixture.store(2, address & !1, next_random(&mut state) & 0xFFFF);
            } else {
                fixture.load(width, address);
                fixture.store(width, address, next_random(&mut state));
            }
        }
    }
}

#[test]
fn flash_command_sequence_matches() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0xFEED_FACE);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Flash512.raw());

    let sequence = [
        (0x0E00_5555u32, 0xAAu8),
        (0x0E00_2AAA, 0x55),
        (0x0E00_5555, 0x90),
        (0x0E00_0000, 0x00),
        (0x0E00_0001, 0x00),
        (0x0E00_5555, 0xF0),
        (0x0E00_5555, 0xAA),
        (0x0E00_2AAA, 0x55),
        (0x0E00_5555, 0xA0),
        (0x0E00_0100, 0x5A),
        (0x0E00_0100, 0xA5),
    ];
    for (address, value) in sequence {
        fixture.store(1, address, u32::from(value));
        fixture.load(1, address);
        fixture.load(2, address & !1);
    }

    // Autodetect: writing the Flash unlock base selects Flash.
    let mut auto = Fixture::new(0x1000, 0x1000, 0x1234_ABCD);
    auto.configure(&Config::default());
    auto.set_savedata(SavedataType::AutoDetect.raw());
    auto.store(1, 0x0E00_5555, 0xAA);
    assert_eq!(
        unsafe { oracle_savedata_type(auto.c) },
        SavedataType::Flash512.raw()
    );
    auto.store(1, 0x0E00_2AAA, 0x55);
    auto.store(1, 0x0E00_5555, 0xA0);
    auto.store(1, 0x0E00_0000, 0x77);
    auto.load(1, 0x0E00_0000);
}

#[test]
fn eeprom_handshake_matches() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x0BAD_F00D);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Eeprom.raw());
    let mut state = 0x1020_3040_5060_7080u64;
    for _ in 0..400 {
        let address = 0x0D00_0000 | (next_random(&mut state) & 0x1FFFF);
        fixture.load(2, address & !1);
        fixture.store(2, address & !1, next_random(&mut state) & 1);
        if next_random(&mut state) & 7 == 0 {
            fixture.store(2, address & !1, (next_random(&mut state) as u16) as u32);
        }
    }
}

#[test]
fn cart_hardware_hooks_match() {
    let mut fixture = Fixture::new(0x1000, 0x1000, 0x55AA_55AA);
    let config = Config {
        devices: 0x10 | 0x80 | 0x1F,
        unl_type: 1,
        matrix_size: 0x100,
        ..Config::default()
    };
    fixture.configure(&config);
    fixture.set_savedata(SavedataType::Sram.raw());

    fixture.store(2, 0x0800_00C4, 0x1234); // GPIO data
    fixture.store(2, 0x0800_00C6, 0x5678); // GPIO direction
    fixture.store(2, 0x0800_00C8, 0x9ABC); // GPIO control
    fixture.store(2, 0x0880_0104, 0x1111); // matrix command
    fixture.store(2, 0x0880_0100, 0x2222); // matrix parameter
    fixture.load(1, 0x0DF8_0000); // e-Reader flash read
    fixture.load(2, 0x0DF8_0000);
    fixture.store(2, 0x0DF8_0000, 0x3333); // e-Reader write
    fixture.store(1, 0x0E00_FF80, 0x44); // e-Reader flash write
    fixture.load(1, 0x0E00_FF80);
    fixture.set_savedata(SavedataType::ForceNone.raw());
    fixture.store(1, 0x0E00_0100, 0x55); // tilt write
    fixture.load(1, 0x0E00_0100); // tilt read
    fixture.store(2, 0x0800_0070, 0x6666); // unlicensed ROM write
    fixture.store(1, 0x0E00_0200, 0x77); // unlicensed SRAM write

}

#[test]
fn agb_print_mailbox_matches() {
    let mut fixture = Fixture::new(0x10_0000, 0x10_0000, 0x0A0B_0C0D);
    fixture.configure(&Config::default());
    fixture.set_savedata(SavedataType::Sram.raw());

    fixture.store(2, 0x08FE_2FFE, 0x0020);
    assert!(fixture.mem.agb_print_has_buffer());
    fixture.store(2, 0x08FD_0000, 0x4142);
    fixture.store(2, 0x08FD_0002, 0x4344);
    fixture.store(2, 0x08FE_20F8, 0x0001);
    fixture.store(2, 0x08FE_20FA, 0x00FD);
    fixture.store(2, 0x08FE_20FC, 0x0000);
    fixture.store(2, 0x08FE_20FE, 0x0004);
    fixture.load(2, 0x08FE_2FFE);
    fixture.load(2, 0x08FD_0000);
    fixture.load(2, 0x08FE_20F8);
    fixture.load(2, 0x08FE_20FC);

    unsafe {
        oracle_print_flush(fixture.c);
    }
    fixture.mem.print_flush();
    fixture.assert_memory_state();
    assert!(!fixture.mem.host().debug.is_empty());
}
