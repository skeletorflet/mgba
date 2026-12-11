//! Differential tests for the GBA DMA port against `src/gba/dma.c`.
//!
//! Every test builds a random memory image, configures channels, drives HBlank/VBlank/display
//! start triggers and the timing event to completion, then compares every DMA register, every
//! internal latch and cycle counter, IRQ accounting, the open-bus register and all writable
//! memory bytes against the C original.

use std::ffi::c_void;

use gba_dma::{Dma, DmaSavestate, Gba, SavedataKind, cnt_hi_index, cnt_lo_index};

const EWRAM_LEN: usize = 0x40000;
const IWRAM_LEN: usize = 0x08000;
const IO_LEN: usize = 0x00400;
const PRAM_LEN: usize = 0x00400;
const VRAM_LEN: usize = 0x18000;
const OAM_LEN: usize = 0x00400;
const SRAM_LEN: usize = 0x20000;
const BIOS_LEN: usize = 0x04000;
const ROM_LEN: usize = 0x200000;

const EWRAM_OFF: usize = 0x00000;
const IWRAM_OFF: usize = 0x40000;
const IO_OFF: usize = 0x48000;
const PRAM_OFF: usize = 0x48400;
const VRAM_OFF: usize = 0x48800;
const OAM_OFF: usize = 0x60800;
const SRAM_OFF: usize = 0x60C00;
const WRITABLE_SIZE: usize = 0x80C00;
const BIOS_OFF: usize = 0x80C00;
const ROM_OFF: usize = 0x84C00;
const IMAGE_SIZE: usize = 0x284C00;

const REG_DMA0SAD_LO: u32 = 0x0B0;
const REG_DMA0DAD_LO: u32 = 0x0B4;
const DMA_STRIDE: u32 = 12;

const EEPROM_MAX: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OracleDmaState {
    reg: [u16; 4],
    source: [u32; 4],
    dest: [u32; 4],
    count: [i32; 4],
    next_source: [u32; 4],
    next_dest: [u32; 4],
    next_count: [i32; 4],
    when: [u32; 4],
    cycles: [i32; 4],
    latch: [u32; 4],
    source_offset: [i32; 4],
    dest_offset: [i32; 4],
    active_dma: i32,
    bus: u32,
    dma_pc: u32,
    cpu_blocked: i32,
    performing_dma: i32,
    irq_counts: [u32; 16],
    irq_total: u32,
    irq_cycles_late: u32,
    eeprom_write_count: u32,
    eeprom_writes: [u32; EEPROM_MAX],
    eeprom_write_sizes: [u32; EEPROM_MAX],
    savedata_type: i32,
    event_priority: u32,
    scheduled: i32,
    scheduled_when: i32,
    scheduled_delay: i32,
    time: i32,
    dma_access_count: u32,
    events_fired: u32,
}

impl Default for OracleDmaState {
    fn default() -> Self {
        OracleDmaState {
            reg: [0; 4],
            source: [0; 4],
            dest: [0; 4],
            count: [0; 4],
            next_source: [0; 4],
            next_dest: [0; 4],
            next_count: [0; 4],
            when: [0; 4],
            cycles: [0; 4],
            latch: [0; 4],
            source_offset: [0; 4],
            dest_offset: [0; 4],
            active_dma: 0,
            bus: 0,
            dma_pc: 0,
            cpu_blocked: 0,
            performing_dma: 0,
            irq_counts: [0; 16],
            irq_total: 0,
            irq_cycles_late: 0,
            eeprom_write_count: 0,
            eeprom_writes: [0; EEPROM_MAX],
            eeprom_write_sizes: [0; EEPROM_MAX],
            savedata_type: 0,
            event_priority: 0,
            scheduled: 0,
            scheduled_when: 0,
            scheduled_delay: 0,
            time: 0,
            dma_access_count: 0,
            events_fired: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OracleDmaSave {
    next_source: [u32; 4],
    next_dest: [u32; 4],
    next_count: [i32; 4],
    when: [u32; 4],
    count: [u16; 4],
    transfer_register: u32,
    latches: [u32; 3],
    block_pc: u32,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_reset(
        handle: *mut c_void,
        image: *const u8,
        savedata_type: i32,
        vcount: u16,
        pc: u32,
    );
    fn oracle_load_image(handle: *mut c_void, image: *const u8);
    fn oracle_dump_writable(handle: *const c_void, image: *mut u8);
    fn oracle_set_waitstates(handle: *mut c_void, data: *const u8);
    fn oracle_set_vcount(handle: *mut c_void, vcount: u16);
    fn oracle_advance(handle: *mut c_void, cycles: i32);
    fn oracle_pending_delay(handle: *const c_void) -> i32;
    fn oracle_fire(handle: *mut c_void, cycles_late: u32) -> i32;
    fn oracle_write_sad(handle: *mut c_void, dma: i32, address: u32);
    fn oracle_write_dad(handle: *mut c_void, dma: i32, address: u32);
    fn oracle_write_cnt_lo(handle: *mut c_void, dma: i32, value: u16);
    fn oracle_write_cnt_hi(handle: *mut c_void, dma: i32, value: u16);
    fn oracle_run_hblank(handle: *mut c_void, cycles: i32);
    fn oracle_run_vblank(handle: *mut c_void, cycles: i32);
    fn oracle_run_display_start(handle: *mut c_void, cycles: i32);
    fn oracle_get_state(handle: *const c_void, state: *mut OracleDmaState);
    fn oracle_serialize(handle: *mut c_void, out: *mut OracleDmaSave);
    fn oracle_deserialize(
        handle: *mut c_void,
        version_magic: u32,
        io: *const u16,
        out: *const OracleDmaSave,
    );
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }

    fn chance(&mut self, numerator: usize, denominator: usize) -> bool {
        self.range(denominator) < numerator
    }
}

fn make_image(seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed | 1);
    let mut image = vec![0u8; IMAGE_SIZE];
    for byte in &mut image {
        *byte = rng.next() as u8;
    }
    image
}

#[derive(Clone)]
struct TestMemory {
    ewram: Vec<u8>,
    iwram: Vec<u8>,
    io: Vec<u8>,
    pram: Vec<u8>,
    vram: Vec<u8>,
    oam: Vec<u8>,
    sram: Vec<u8>,
    bios: Vec<u8>,
    rom: Vec<u8>,
}

const REGION_MASKS: [usize; 9] = [
    EWRAM_LEN - 1,
    IWRAM_LEN - 1,
    IO_LEN - 1,
    PRAM_LEN - 1,
    VRAM_LEN - 1,
    OAM_LEN - 1,
    ROM_LEN - 1,
    BIOS_LEN - 1,
    SRAM_LEN - 1,
];

fn region_index(address: u32) -> Option<(usize, usize)> {
    let index = match address >> 24 {
        0x00 | 0x01 => 7,
        0x02 => 0,
        0x03 => 1,
        0x04 => 2,
        0x05 => 3,
        0x06 => 4,
        0x07 => 5,
        0x08..=0x0D => 6,
        0x0E | 0x0F => 8,
        _ => return None,
    };
    Some((index, REGION_MASKS[index]))
}

impl TestMemory {
    fn from_image(image: &[u8]) -> Self {
        TestMemory {
            ewram: image[EWRAM_OFF..EWRAM_OFF + EWRAM_LEN].to_vec(),
            iwram: image[IWRAM_OFF..IWRAM_OFF + IWRAM_LEN].to_vec(),
            io: image[IO_OFF..IO_OFF + IO_LEN].to_vec(),
            pram: image[PRAM_OFF..PRAM_OFF + PRAM_LEN].to_vec(),
            vram: image[VRAM_OFF..VRAM_OFF + VRAM_LEN].to_vec(),
            oam: image[OAM_OFF..OAM_OFF + OAM_LEN].to_vec(),
            sram: image[SRAM_OFF..SRAM_OFF + SRAM_LEN].to_vec(),
            bios: image[BIOS_OFF..BIOS_OFF + BIOS_LEN].to_vec(),
            rom: image[ROM_OFF..ROM_OFF + ROM_LEN].to_vec(),
        }
    }

    fn load_writable(&mut self, image: &[u8]) {
        self.ewram
            .copy_from_slice(&image[EWRAM_OFF..EWRAM_OFF + EWRAM_LEN]);
        self.iwram
            .copy_from_slice(&image[IWRAM_OFF..IWRAM_OFF + IWRAM_LEN]);
        self.io.copy_from_slice(&image[IO_OFF..IO_OFF + IO_LEN]);
        self.pram
            .copy_from_slice(&image[PRAM_OFF..PRAM_OFF + PRAM_LEN]);
        self.vram
            .copy_from_slice(&image[VRAM_OFF..VRAM_OFF + VRAM_LEN]);
        self.oam.copy_from_slice(&image[OAM_OFF..OAM_OFF + OAM_LEN]);
        self.sram
            .copy_from_slice(&image[SRAM_OFF..SRAM_OFF + SRAM_LEN]);
    }

    fn dump_writable(&self, out: &mut [u8]) {
        out[EWRAM_OFF..EWRAM_OFF + EWRAM_LEN].copy_from_slice(&self.ewram);
        out[IWRAM_OFF..IWRAM_OFF + IWRAM_LEN].copy_from_slice(&self.iwram);
        out[IO_OFF..IO_OFF + IO_LEN].copy_from_slice(&self.io);
        out[PRAM_OFF..PRAM_OFF + PRAM_LEN].copy_from_slice(&self.pram);
        out[VRAM_OFF..VRAM_OFF + VRAM_LEN].copy_from_slice(&self.vram);
        out[OAM_OFF..OAM_OFF + OAM_LEN].copy_from_slice(&self.oam);
        out[SRAM_OFF..SRAM_OFF + SRAM_LEN].copy_from_slice(&self.sram);
    }

    fn region(&self, index: usize) -> &[u8] {
        match index {
            0 => &self.ewram,
            1 => &self.iwram,
            2 => &self.io,
            3 => &self.pram,
            4 => &self.vram,
            5 => &self.oam,
            6 => &self.rom,
            7 => &self.bios,
            _ => &self.sram,
        }
    }

    fn region_mut(&mut self, index: usize) -> &mut [u8] {
        match index {
            0 => &mut self.ewram,
            1 => &mut self.iwram,
            2 => &mut self.io,
            3 => &mut self.pram,
            4 => &mut self.vram,
            5 => &mut self.oam,
            6 => &mut self.rom,
            7 => &mut self.bios,
            _ => &mut self.sram,
        }
    }

    fn read(&self, address: u32, width: usize) -> Option<u32> {
        let (index, mask) = region_index(address)?;
        let offset = (address as usize & mask) & !(width - 1);
        let bytes = self.region(index);
        Some(match width {
            2 => u32::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]])),
            _ => u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]),
        })
    }

    fn write(&mut self, address: u32, value: u32, width: usize) {
        let region = address >> 24;
        if region <= 0x01 || (0x08..=0x0D).contains(&region) {
            return;
        }
        let Some((index, mask)) = region_index(address) else {
            return;
        };
        let offset = (address as usize & mask) & !(width - 1);
        let bytes = self.region_mut(index);
        let encoded = value.to_le_bytes();
        bytes[offset..offset + width].copy_from_slice(&encoded[..width]);
    }
}

fn savedata_code(kind: SavedataKind) -> i32 {
    match kind {
        SavedataKind::None => 0,
        SavedataKind::Detect => -1,
        SavedataKind::Sram => 1,
        SavedataKind::Flash512 => 2,
        SavedataKind::Flash1m => 3,
        SavedataKind::Eeprom => 4,
        SavedataKind::Eeprom512 => 5,
        SavedataKind::Sram512 => 6,
    }
}

struct TestHost {
    memory: TestMemory,
    time: i32,
    bus: u32,
    cpu_pc: u32,
    dma_pc: u32,
    cpu_blocked: bool,
    performing_dma: i32,
    dma_access: bool,
    scheduled: Option<i32>,
    event_priority: u32,
    irq_counts: [u32; 16],
    irq_total: u32,
    irq_cycles_late: u32,
    eeprom_writes: Vec<(u16, u32)>,
    eeprom_write_count: u32,
    eeprom_read_address: u32,
    savedata: SavedataKind,
    vcount: u16,
    waitstates: [[i32; 256]; 4],
    dma_access_calls: u32,
    events_fired: u32,
}

impl TestHost {
    fn new(image: &[u8], waitstates: &[u8; 1024]) -> Self {
        let mut state = [[0i32; 256]; 4];
        for (i, array) in state.iter_mut().enumerate() {
            for (j, value) in array.iter_mut().enumerate() {
                *value = i32::from(waitstates[i * 256 + j]);
            }
        }
        TestHost {
            memory: TestMemory::from_image(image),
            time: 0,
            bus: 0,
            cpu_pc: 0,
            dma_pc: 0,
            cpu_blocked: false,
            performing_dma: 0,
            dma_access: false,
            scheduled: None,
            event_priority: 0,
            irq_counts: [0; 16],
            irq_total: 0,
            irq_cycles_late: 0,
            eeprom_writes: Vec::new(),
            eeprom_write_count: 0,
            eeprom_read_address: 0,
            savedata: SavedataKind::None,
            vcount: 0,
            waitstates: state,
            dma_access_calls: 0,
            events_fired: 0,
        }
    }

    fn reset(&mut self, image: &[u8], savedata: SavedataKind, vcount: u16, pc: u32) {
        self.memory.load_writable(image);
        self.time = 0;
        self.bus = 0;
        self.cpu_pc = pc;
        self.dma_pc = 0;
        self.cpu_blocked = false;
        self.performing_dma = 0;
        self.dma_access = false;
        self.scheduled = None;
        self.irq_counts = [0; 16];
        self.irq_total = 0;
        self.irq_cycles_late = 0;
        self.eeprom_writes.clear();
        self.eeprom_write_count = 0;
        self.eeprom_read_address = 0;
        self.savedata = savedata;
        self.vcount = vcount;
        self.dma_access_calls = 0;
        self.events_fired = 0;
    }

    fn io(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.memory.io[index * 2], self.memory.io[index * 2 + 1]])
    }

    fn set_io(&mut self, index: usize, value: u16) {
        self.memory.io[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn set_address(&mut self, base: u32, dma: usize, value: u32) {
        let index = ((base + dma as u32 * DMA_STRIDE) >> 1) as usize;
        self.set_io(index, value as u16);
        self.set_io(index + 1, (value >> 16) as u16);
    }

    fn state(&self, dma: &Dma) -> OracleDmaState {
        let mut next_source = [0; 4];
        let mut next_dest = [0; 4];
        let mut next_count = [0; 4];
        let mut when = [0; 4];
        let mut cycles = [0; 4];
        let mut latch = [0; 4];
        let mut source_offset = [0; 4];
        let mut dest_offset = [0; 4];
        let mut reg = [0; 4];
        let mut source = [0; 4];
        let mut dest = [0; 4];
        let mut count = [0; 4];
        for (i, channel) in dma.channels.iter().enumerate() {
            reg[i] = channel.reg;
            source[i] = channel.source;
            dest[i] = channel.dest;
            count[i] = channel.count;
            next_source[i] = channel.next_source;
            next_dest[i] = channel.next_dest;
            next_count[i] = channel.next_count;
            when[i] = channel.when as u32;
            cycles[i] = channel.cycles;
            latch[i] = channel.latch;
            source_offset[i] = channel.source_offset;
            dest_offset[i] = channel.dest_offset;
        }
        let eeprom_write_sizes = self
            .eeprom_writes
            .iter()
            .map(|(_, size)| *size)
            .chain(std::iter::repeat_n(0, EEPROM_MAX))
            .take(EEPROM_MAX)
            .collect::<Vec<_>>();
        let eeprom_writes = self
            .eeprom_writes
            .iter()
            .map(|(value, _)| u32::from(*value))
            .chain(std::iter::repeat_n(0, EEPROM_MAX))
            .take(EEPROM_MAX)
            .collect::<Vec<_>>();
        let mut sizes = [0; EEPROM_MAX];
        sizes.copy_from_slice(&eeprom_write_sizes);
        let mut values = [0; EEPROM_MAX];
        values.copy_from_slice(&eeprom_writes);
        OracleDmaState {
            reg,
            source,
            dest,
            count,
            next_source,
            next_dest,
            next_count,
            when,
            cycles,
            latch,
            source_offset,
            dest_offset,
            active_dma: dma.active_dma,
            bus: self.bus,
            dma_pc: self.dma_pc,
            cpu_blocked: i32::from(self.cpu_blocked),
            performing_dma: self.performing_dma,
            irq_counts: self.irq_counts,
            irq_total: self.irq_total,
            irq_cycles_late: self.irq_cycles_late,
            eeprom_write_count: self.eeprom_write_count,
            eeprom_writes: values,
            eeprom_write_sizes: sizes,
            savedata_type: savedata_code(self.savedata),
            event_priority: self.event_priority,
            scheduled: i32::from(self.scheduled.is_some()),
            scheduled_when: self.scheduled.unwrap_or(0),
            scheduled_delay: self
                .scheduled
                .map_or(i32::MIN, |when| when.wrapping_sub(self.time)),
            time: self.time,
            dma_access_count: self.dma_access_calls,
            events_fired: self.events_fired,
        }
    }
}

impl Gba for TestHost {
    fn io_read(&self, index: usize) -> u16 {
        self.io(index)
    }

    fn io_write(&mut self, index: usize, value: u16) {
        self.set_io(index, value);
    }

    fn load16(&mut self, address: u32) -> u32 {
        if self.dma_access {
            self.dma_access_calls += 1;
        }
        match self.memory.read(address, 2) {
            Some(value) => value,
            None => self.bus,
        }
    }

    fn load32(&mut self, address: u32) -> u32 {
        if self.dma_access {
            self.dma_access_calls += 1;
        }
        match self.memory.read(address, 4) {
            Some(value) => value,
            None => self.bus,
        }
    }

    fn store16(&mut self, address: u32, value: u16) {
        if self.dma_access {
            self.dma_access_calls += 1;
        }
        self.memory.write(address, u32::from(value), 2);
    }

    fn store32(&mut self, address: u32, value: u32) {
        if self.dma_access {
            self.dma_access_calls += 1;
        }
        self.memory.write(address, value, 4);
    }

    fn bus(&self) -> u32 {
        self.bus
    }

    fn set_bus(&mut self, value: u32) {
        self.bus = value;
    }

    fn current_time(&self) -> i32 {
        self.time
    }

    fn schedule_dma_event(&mut self, delay: i32) {
        self.scheduled = Some(self.time.wrapping_add(delay));
    }

    fn deschedule_dma_event(&mut self) {
        self.scheduled = None;
    }

    fn configure_dma_event(&mut self, priority: u32) {
        self.event_priority = priority;
    }

    fn cpu_pc(&self) -> u32 {
        self.cpu_pc
    }

    fn dma_pc(&self) -> u32 {
        self.dma_pc
    }

    fn set_dma_pc(&mut self, pc: u32) {
        self.dma_pc = pc;
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }

    fn set_performing_dma(&mut self, value: i32) {
        self.performing_dma = value;
    }

    fn set_dma_access(&mut self, active: bool) {
        self.dma_access = active;
    }

    fn raise_irq(&mut self, irq: u32, cycles_late: u32) {
        let index = 0x202 / 2;
        let value = self.io(index) | (1 << irq) as u16;
        self.set_io(index, value);
        self.irq_counts[irq as usize] += 1;
        self.irq_total += 1;
        self.irq_cycles_late += cycles_late;
    }

    fn vcount(&self) -> u16 {
        self.vcount
    }

    fn waitstates_seq32(&self, region: usize) -> i32 {
        self.waitstates[0][region]
    }

    fn waitstates_seq16(&self, region: usize) -> i32 {
        self.waitstates[1][region]
    }

    fn waitstates_nonseq32(&self, region: usize) -> i32 {
        self.waitstates[2][region]
    }

    fn waitstates_nonseq16(&self, region: usize) -> i32 {
        self.waitstates[3][region]
    }

    fn savedata_kind(&self) -> SavedataKind {
        self.savedata
    }

    fn init_eeprom(&mut self) {
        self.savedata = SavedataKind::Eeprom;
    }

    fn read_eeprom(&mut self) -> u16 {
        let value = 0x5A00u16.wrapping_add((self.eeprom_read_address & 0xFF) as u16);
        self.eeprom_read_address = self.eeprom_read_address.wrapping_add(1);
        value
    }

    fn write_eeprom(&mut self, value: u16, size: u32) {
        if self.eeprom_writes.len() < EEPROM_MAX {
            self.eeprom_writes.push((value, size));
        }
        self.eeprom_write_count += 1;
    }
}

struct Harness {
    oracle: *mut c_void,
    host: TestHost,
    dma: Dma,
}

impl Drop for Harness {
    fn drop(&mut self) {
        unsafe { oracle_free(self.oracle) };
    }
}

impl Harness {
    fn new(image: &[u8], waitstates: &[u8; 1024]) -> Self {
        let oracle = unsafe { oracle_new() };
        assert!(!oracle.is_null());
        unsafe {
            oracle_load_image(oracle, image.as_ptr());
            oracle_set_waitstates(oracle, waitstates.as_ptr());
        }
        let mut host = TestHost::new(image, waitstates);
        let dma = Dma::new();
        dma.init(&mut host);
        Harness { oracle, host, dma }
    }

    fn begin(&mut self, image: &[u8], savedata: SavedataKind, vcount: u16, pc: u32) {
        unsafe {
            oracle_reset(
                self.oracle,
                image.as_ptr(),
                savedata_code(savedata),
                vcount,
                pc,
            );
        }
        self.host.reset(image, savedata, vcount, pc);
        self.dma = Dma::new();
    }

    fn write_sad(&mut self, dma: usize, address: u32) {
        unsafe { oracle_write_sad(self.oracle, dma as i32, address) };
        let value = self.dma.write_sad(dma, address);
        self.host.set_address(REG_DMA0SAD_LO, dma, value);
    }

    fn write_dad(&mut self, dma: usize, address: u32) {
        unsafe { oracle_write_dad(self.oracle, dma as i32, address) };
        let value = self.dma.write_dad(dma, address);
        self.host.set_address(REG_DMA0DAD_LO, dma, value);
    }

    fn write_cnt_lo(&mut self, dma: usize, value: u16) {
        unsafe { oracle_write_cnt_lo(self.oracle, dma as i32, value) };
        self.host.set_io(cnt_lo_index(dma), value);
    }

    fn write_cnt_hi(&mut self, dma: usize, value: u16) {
        unsafe { oracle_write_cnt_hi(self.oracle, dma as i32, value) };
        let value = self.dma.write_cnt_hi(&mut self.host, dma, value);
        self.host.set_io(cnt_hi_index(dma), value);
    }

    fn run_hblank(&mut self, cycles: i32) {
        unsafe { oracle_run_hblank(self.oracle, cycles) };
        self.dma.run_hblank(&mut self.host, cycles);
    }

    fn run_vblank(&mut self, cycles: i32) {
        unsafe { oracle_run_vblank(self.oracle, cycles) };
        self.dma.run_vblank(&mut self.host, cycles);
    }

    fn run_display_start(&mut self, cycles: i32) {
        unsafe { oracle_run_display_start(self.oracle, cycles) };
        self.dma.run_display_start(&mut self.host, cycles);
    }

    fn set_vcount(&mut self, vcount: u16) {
        unsafe { oracle_set_vcount(self.oracle, vcount) };
        self.host.vcount = vcount;
    }

    fn advance(&mut self, cycles: i32) {
        unsafe { oracle_advance(self.oracle, cycles) };
        self.host.time = self.host.time.wrapping_add(cycles);
    }

    fn drive(&mut self) {
        for _ in 0..2_000_000 {
            let delay = unsafe { oracle_pending_delay(self.oracle) };
            if delay == i32::MIN {
                assert!(
                    self.host.scheduled.is_none(),
                    "Rust scheduled an event the C did not"
                );
                return;
            }
            let host_delay = self
                .host
                .scheduled
                .expect("C scheduled an event the Rust port did not")
                .wrapping_sub(self.host.time);
            assert_eq!(
                host_delay, delay,
                "scheduled delay mismatch: rust {host_delay} C {delay}"
            );
            let cycles_late = if delay < 0 { delay.unsigned_abs() } else { 0 };
            if delay > 0 {
                self.host.time = self.host.time.wrapping_add(delay);
                unsafe { oracle_advance(self.oracle, delay) };
            }
            self.host.scheduled = None;
            self.host.events_fired += 1;
            unsafe { oracle_fire(self.oracle, cycles_late) };
            self.dma.event(&mut self.host, cycles_late);
        }
        panic!("DMA event loop did not settle");
    }

    fn assert_state(&self) {
        let mut expected = OracleDmaState::default();
        unsafe { oracle_get_state(self.oracle, &mut expected) };
        let actual = self.host.state(&self.dma);
        if expected != actual {
            panic!("DMA state mismatch\n  oracle: {expected:?}\n  rust:   {actual:?}");
        }
    }

    fn assert_memory(&self) {
        let mut expected = vec![0u8; WRITABLE_SIZE];
        unsafe { oracle_dump_writable(self.oracle, expected.as_mut_ptr()) };
        let mut actual = vec![0u8; WRITABLE_SIZE];
        self.host.memory.dump_writable(&mut actual);
        if let Some(offset) = expected
            .iter()
            .zip(&actual)
            .position(|(expected, actual)| expected != actual)
        {
            panic!(
                "memory mismatch at {offset:#x}: oracle {:02x}, rust {:02x}",
                expected[offset], actual[offset]
            );
        }
    }
}

const ADDRESS_BASES: [u32; 12] = [
    0x0000_0000,
    0x0200_0000,
    0x0300_0000,
    0x0400_0000,
    0x0500_0000,
    0x0600_0000,
    0x0700_0000,
    0x0800_0000,
    0x0A00_0000,
    0x0C00_0000,
    0x0D00_0000,
    0x0E00_0000,
];

fn random_address(rng: &mut Rng) -> u32 {
    match rng.range(10) {
        0..=6 => {
            let base = ADDRESS_BASES[rng.range(ADDRESS_BASES.len())];
            base | (rng.next() & 0x0001_FFFC)
        }
        7 => rng.next(),
        8 => rng.next() & 0x0FFF_FFFE,
        _ => rng.next() & 0x07FF_FFFE,
    }
}

fn random_count(rng: &mut Rng) -> u16 {
    match rng.range(24) {
        0 => 0,
        1 => 0x3FFF,
        2 => 0x4000,
        3 => 0xFFFF,
        4 => 0x00FF,
        5 => 0x0100,
        _ => (rng.range(8) + 1) as u16,
    }
}

fn random_control(rng: &mut Rng) -> u16 {
    let mut control = 0u16;
    if rng.chance(7, 10) {
        control |= 0x8000;
    }
    if rng.chance(1, 2) {
        control |= 0x0400;
    }
    if rng.chance(1, 2) {
        control |= 0x0200;
    }
    if rng.chance(1, 2) {
        control |= 0x4000;
    }
    if rng.chance(1, 32) {
        control |= 0x0800;
    }
    control |= (rng.range(4) as u16) << 12;
    control |= (rng.range(4) as u16) << 5;
    control |= (rng.range(4) as u16) << 7;
    control
}

fn trigger(h: &mut Harness, rng: &mut Rng) {
    let cycles = rng.range(64) as i32;
    match rng.range(3) {
        0 => h.run_hblank(cycles),
        1 => h.run_vblank(cycles),
        _ => h.run_display_start(cycles),
    }
}

fn random_savedata(rng: &mut Rng) -> SavedataKind {
    match rng.range(6) {
        0 => SavedataKind::Detect,
        1 => SavedataKind::Eeprom,
        2 => SavedataKind::Eeprom512,
        3 => SavedataKind::Sram,
        4 => SavedataKind::Flash512,
        _ => SavedataKind::None,
    }
}

fn fuzz_seed(seed: u64) {
    let image = make_image(seed);
    let mut waitstates = [0u8; 1024];
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for byte in &mut waitstates {
        *byte = rng.range(9) as u8;
    }
    let mut h = Harness::new(&image, &waitstates);

    for iteration in 0..120 {
        let mut rng = Rng(seed
            .wrapping_add(iteration as u64)
            .wrapping_mul(0x2545_F491_4F6C_DD1D)
            | 1);
        let savedata = random_savedata(&mut rng);
        let vcount = match rng.range(4) {
            0 => 161,
            1 => rng.range(228) as u16,
            2 => rng.range(4) as u16,
            _ => 160,
        };
        let pc = rng.next();
        h.begin(&image, savedata, vcount, pc);
        h.assert_state();

        for channel in 0..4 {
            if rng.chance(3, 4) {
                h.write_sad(channel, random_address(&mut rng));
                h.write_dad(channel, random_address(&mut rng));
                h.write_cnt_lo(channel, random_count(&mut rng));
                h.write_cnt_hi(channel, random_control(&mut rng));
            }
        }
        h.drive();
        h.assert_state();

        for _ in 0..6 {
            match rng.range(8) {
                0 => {
                    let channel = rng.range(4);
                    h.write_sad(channel, random_address(&mut rng));
                }
                1 => {
                    let channel = rng.range(4);
                    h.write_dad(channel, random_address(&mut rng));
                }
                2 => {
                    let channel = rng.range(4);
                    h.write_cnt_lo(channel, random_count(&mut rng));
                }
                3 | 4 => {
                    let channel = rng.range(4);
                    h.write_cnt_hi(channel, random_control(&mut rng));
                }
                5 => trigger(&mut h, &mut rng),
                6 => h.advance(rng.range(16) as i32),
                _ => {
                    let channel = rng.range(4);
                    h.write_sad(channel, random_address(&mut rng));
                    h.write_dad(channel, random_address(&mut rng));
                    h.write_cnt_lo(channel, random_count(&mut rng));
                    h.write_cnt_hi(channel, random_control(&mut rng));
                }
            }
            h.drive();
            h.assert_state();
        }

        // Repeat channels waiting for a new trigger.
        for _ in 0..4 {
            trigger(&mut h, &mut rng);
            h.drive();
            h.assert_state();
        }
        h.assert_memory();
    }
}

#[test]
fn reset_matches() {
    let image = make_image(0x1234_5678);
    let mut waitstates = [0u8; 1024];
    for (i, byte) in waitstates.iter_mut().enumerate() {
        *byte = (i % 9) as u8;
    }
    let mut h = Harness::new(&image, &waitstates);
    h.assert_state();
    h.assert_memory();
    for (iteration, savedata) in [
        SavedataKind::None,
        SavedataKind::Detect,
        SavedataKind::Eeprom,
        SavedataKind::Sram,
    ]
    .into_iter()
    .enumerate()
    {
        h.begin(&image, savedata, iteration as u16, 0x1234_5678);
        h.assert_state();
        h.assert_memory();
    }
}

#[test]
fn random_configurations_and_triggers() {
    for seed in [
        0x0BAD_F00D_0000_0001,
        0xDEAD_BEEF_0000_0002,
        0xFEED_FACE_0000_0003,
        0x1234_5678_9ABC_DEF0,
    ] {
        fuzz_seed(seed);
    }
}

#[test]
fn immediate_full_counts() {
    let image = make_image(0xABCD_1234);
    let waitstates = [0u8; 1024];
    let mut h = Harness::new(&image, &waitstates);
    h.begin(&image, SavedataKind::None, 0, 0x0300_0000);

    // DMA3 with the maximum 0x10000 count, 32-bit increments.
    h.write_sad(3, 0x0200_0000);
    h.write_dad(3, 0x0300_0000);
    h.write_cnt_lo(3, 0);
    h.write_cnt_hi(3, 0xC400);
    h.drive();
    h.assert_state();
    h.assert_memory();

    // DMA0 with 0x4000 halfwords and repeat, then re-enabled.
    h.write_sad(0, 0x0200_0000);
    h.write_dad(0, 0x0600_0000);
    h.write_cnt_lo(0, 0);
    h.write_cnt_hi(0, 0x9200);
    h.drive();
    h.assert_state();

    h.run_hblank(3);
    h.drive();
    h.assert_state();
    h.run_hblank(7);
    h.drive();
    h.assert_state();
    h.assert_memory();
}

#[test]
fn open_bus_and_rom_sources() {
    let image = make_image(0x0FED_CBA9_8765_4321);
    let waitstates = [0u8; 1024];
    let mut h = Harness::new(&image, &waitstates);
    h.begin(&image, SavedataKind::None, 0, 0);

    // Seed the transfer latch from RAM, then read from open-bus space.
    h.write_sad(1, 0x0200_0100);
    h.write_dad(1, 0x0300_0200);
    h.write_cnt_lo(1, 1);
    h.write_cnt_hi(1, 0x8400);
    h.drive();
    h.assert_state();

    h.write_sad(1, 0x0000_0010);
    h.write_dad(1, 0x0300_0210);
    h.write_cnt_lo(1, 1);
    h.write_cnt_hi(1, 0x8400);
    h.drive();
    h.assert_state();

    // ROM/open-bus latch via a halfword source in ROM.
    h.write_sad(2, 0x0800_0000);
    h.write_dad(2, 0x0300_0300);
    h.write_cnt_lo(2, 2);
    h.write_cnt_hi(2, 0x8400);
    h.drive();
    h.assert_state();
    h.assert_memory();
}

#[test]
fn sound_display_start() {
    let image = make_image(0x50FF_0000_1234_5678);
    let waitstates = [0u8; 1024];
    let mut h = Harness::new(&image, &waitstates);
    h.begin(&image, SavedataKind::None, 0, 0x0200_0000);

    // DMA3, display-start timing, repeat, IRQ, halfwords into an IO FIFO.
    h.write_sad(3, 0x0200_0000);
    h.write_dad(3, 0x0400_00A0);
    h.write_cnt_lo(3, 2);
    h.write_cnt_hi(3, 0xF240);

    for _ in 0..3 {
        h.run_display_start(5);
        h.drive();
        h.assert_state();
        h.set_vcount(0);
    }

    // At VCOUNT 161 a repeating display-start DMA finishes for good.
    h.set_vcount(161);
    h.run_display_start(2);
    h.drive();
    h.assert_state();
    h.run_display_start(2);
    h.drive();
    h.assert_state();
    h.assert_memory();
}

fn section_magic(version: u32) -> u32 {
    0x0100_0000 + version
}

#[test]
fn savestate_roundtrip() {
    let image = make_image(0x5151_5151_ABCD_0001);
    let waitstates = [0u8; 1024];
    let mut h = Harness::new(&image, &waitstates);

    for (iteration, version) in [0xBu32, 0xA, 0x9, 0x0].into_iter().enumerate() {
        let mut rng = Rng(0x9999_0000 + iteration as u64);
        h.begin(&image, random_savedata(&mut rng), 160, rng.next());
        for channel in 0..4 {
            h.write_sad(channel, random_address(&mut rng));
            h.write_dad(channel, random_address(&mut rng));
            h.write_cnt_lo(channel, random_count(&mut rng));
            h.write_cnt_hi(channel, random_control(&mut rng));
        }
        h.run_hblank(2);
        h.drive();
        h.assert_state();

        let expected = h.dma.serialize(&h.host);
        let mut oracle_save = OracleDmaSave::default();
        unsafe { oracle_serialize(h.oracle, &mut oracle_save) };
        compare_save(&expected, &oracle_save);

        // Build a fresh serialized image from random data, then deserialize both.
        let mut rng = Rng(0x7777_0000 + iteration as u64);
        let mut random_save = OracleDmaSave::default();
        for i in 0..4 {
            random_save.next_source[i] = rng.next();
            random_save.next_dest[i] = rng.next();
            random_save.next_count[i] = rng.next() as i32;
            random_save.when[i] = rng.next();
            random_save.count[i] = rng.next() as u16;
        }
        random_save.transfer_register = rng.next();
        for latch in &mut random_save.latches {
            *latch = rng.next();
        }
        random_save.block_pc = rng.next();

        // Random IO register file, including valid DMA control registers.
        let mut io = [0u16; 512];
        for word in &mut io {
            *word = rng.next() as u16;
        }
        h.host.memory.io.copy_from_slice(unsafe {
            std::slice::from_raw_parts(io.as_ptr() as *const u8, IO_LEN)
        });

        let rust_save = DmaSavestate {
            channels: std::array::from_fn(|i| gba_dma::ChannelSavestate {
                next_source: random_save.next_source[i],
                next_dest: random_save.next_dest[i],
                next_count: random_save.next_count[i],
                when: random_save.when[i],
            }),
            count: random_save.count,
            transfer_register: random_save.transfer_register,
            latches: random_save.latches,
            block_pc: random_save.block_pc,
        };
        let magic = section_magic(version);
        unsafe { oracle_deserialize(h.oracle, magic, io.as_ptr(), &random_save) };
        h.dma.deserialize(&mut h.host, &rust_save, magic);
        h.assert_state();

        h.run_vblank(11);
        h.drive();
        h.assert_state();
        h.assert_memory();
    }
}

fn compare_save(expected: &DmaSavestate, oracle: &OracleDmaSave) {
    for i in 0..4 {
        assert_eq!(expected.channels[i].next_source, oracle.next_source[i]);
        assert_eq!(expected.channels[i].next_dest, oracle.next_dest[i]);
        assert_eq!(expected.channels[i].next_count, oracle.next_count[i]);
        assert_eq!(expected.channels[i].when, oracle.when[i]);
        assert_eq!(expected.count[i], oracle.count[i]);
    }
    assert_eq!(expected.transfer_register, oracle.transfer_register);
    assert_eq!(expected.latches, oracle.latches);
    assert_eq!(expected.block_pc, oracle.block_pc);
}
