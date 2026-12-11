//! Differential tests against `src/gba/serialize.c`.
//!
//! `build.rs` compiles the C original with a fake machine and deterministic subunit slot writers.
//! The Rust side implements the same host over the same observable state, so the whole 0x61000
//! byte buffer, every restore hook, the call order and the validation outcome are compared.

use std::ffi::c_void;
use std::slice;

use gba_serialize::{
    CartridgeInfo, CpuState, GBA_ARM7TDMI_FREQUENCY, GBA_BIOS_CHECKSUM, SAVESTATE_MAGIC,
    SAVESTATE_VERSION, STATE_SIZE, Savestate, Segment, deserialize, offsets, serialize,
};

const CALL_MEMORY: i32 = 1;
const CALL_IO: i32 = 2;
const CALL_UNL_CART: i32 = 3;
const CALL_VIDEO: i32 = 4;
const CALL_AUDIO: i32 = 5;
const CALL_SAVEDATA: i32 = 6;
const CALL_MATRIX: i32 = 7;

#[repr(C)]
#[derive(Clone, Copy)]
struct OracleConfig {
    bios_checksum: u32,
    rom_crc32: u32,
    master_cycles: u32,
    global_cycles: u64,
    relative_cycles: i32,
    irq_delay: i32,
    irq_scheduled: i32,
    rom_present: i32,
    unl_type: u32,
    rom_id: u32,
    title: [u8; 12],
    rom_size: u64,
    gprs: [i32; 16],
    cpsr: u32,
    spsr: u32,
    cycles: i32,
    next_event: i32,
    banked_registers: [[i32; 7]; 6],
    banked_spsrs: [i32; 6],
    prefetch: [u32; 2],
    bios_prefetch: u32,
    last_prefetched_pc: u32,
    halted: i32,
    postflg: u32,
    cpu_blocked: i32,
    keys_last: u32,
    bios_stall: u32,
    matrix_size: u32,
    active_mask: u32,
    active_seed: u32,
}

#[repr(C)]
#[derive(Default)]
struct OracleView {
    load_ok: i32,
    timing_clears: i32,
    timing_interrupts: i32,
    irq_scheduled: i32,
    irq_when: i32,
    scheduled_delay: i32,
    active_region_pc: u32,
    active_region_calls: i32,
    serialize_calls: [i32; 16],
    serialize_count: i32,
    deserialize_calls: [i32; 16],
    deserialize_count: i32,
    deserialize_values: [u32; 8],
    halted: i32,
    postflg: u32,
    cpu_blocked: i32,
    keys_last: u32,
    bios_stall: u32,
    bios_prefetch: u32,
    last_prefetched_pc: u32,
    master_cycles: u32,
    global_cycles: u64,
    privilege_mode: i32,
    execution_mode: i32,
    prefetch: [u32; 2],
    gprs: [i32; 16],
    cpsr: u32,
    spsr: u32,
    cycles: i32,
    next_event: i32,
    banked_registers: [[i32; 7]; 6],
    banked_spsrs: [i32; 6],
}

#[repr(C)]
#[derive(Default)]
struct OracleLayout {
    size: usize,
    version_magic: usize,
    bios_checksum: usize,
    rom_crc32: usize,
    master_cycles: usize,
    title: usize,
    id: usize,
    gprs: usize,
    cpsr: usize,
    spsr: usize,
    cpu_cycles: usize,
    cpu_next_event: usize,
    banked_registers: usize,
    banked_spsrs: usize,
    audio: usize,
    video: usize,
    timers: usize,
    dma: usize,
    hardware: usize,
    matrix: usize,
    savedata: usize,
    bios_prefetch: usize,
    cpu_prefetch: usize,
    reserved_cpu: usize,
    global_cycles: usize,
    last_prefetched_pc: usize,
    misc_flags: usize,
    next_irq: usize,
    bios_stall: usize,
    cartridge: usize,
    samples: usize,
    current_samples: usize,
    bus: usize,
    reserved: usize,
    io: usize,
    pram: usize,
    oam: usize,
    vram: usize,
    iwram: usize,
    wram: usize,
}

unsafe extern "C" {
    fn oracle_savestate_magic() -> u32;
    fn oracle_savestate_version() -> u32;
    fn oracle_state_size() -> usize;
    fn oracle_state_new() -> *mut c_void;
    fn oracle_state_free(state: *mut c_void);
    fn oracle_state_fill(state: *mut c_void, value: u8);
    fn oracle_state_bytes(state: *mut c_void) -> *mut u8;
    fn oracle_new() -> *mut c_void;
    fn oracle_free(handle: *mut c_void);
    fn oracle_configure(handle: *mut c_void, config: *const OracleConfig);
    fn oracle_serialize(handle: *mut c_void, state: *mut c_void);
    fn oracle_deserialize(handle: *mut c_void, bytes: *const u8, length: usize) -> i32;
    fn oracle_view(handle: *mut c_void, view: *mut OracleView);
    fn oracle_layout(layout: *mut OracleLayout);
}

struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    fn new() -> Self {
        let handle = unsafe { oracle_new() };
        assert!(!handle.is_null());
        Self { handle }
    }

    fn serialize(&self, host: &TestHost) -> Vec<u8> {
        let state = unsafe { oracle_state_new() };
        assert!(!state.is_null());
        unsafe {
            oracle_state_fill(state, 0xA5);
            let config = host.oracle_config();
            oracle_configure(self.handle, &config);
            oracle_serialize(self.handle, state);
            let bytes = slice::from_raw_parts(oracle_state_bytes(state), STATE_SIZE).to_vec();
            oracle_state_free(state);
            bytes
        }
    }

    fn view(&self) -> OracleView {
        let mut view = OracleView::default();
        unsafe { oracle_view(self.handle, &mut view) };
        view
    }

    fn deserialize(&self, host: &TestHost, bytes: &[u8]) -> (bool, OracleView) {
        let config = host.oracle_config();
        let mut view = OracleView::default();
        let ok = unsafe {
            oracle_configure(self.handle, &config);
            let ok = oracle_deserialize(self.handle, bytes.as_ptr(), bytes.len()) != 0;
            oracle_view(self.handle, &mut view);
            ok
        };
        (ok, view)
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_free(self.handle) };
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }

    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 32) as u32
    }

    fn boolean(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

#[derive(Clone)]
struct TestHost {
    bios_checksum: u32,
    rom_crc32: u32,
    master_cycles: u32,
    global_cycles: u64,
    relative_cycles: i32,
    irq_scheduled: bool,
    irq_delay: i32,
    cartridge: Option<CartridgeInfo>,
    unl_type: u32,
    rom_size: u64,
    cpu: CpuState,
    bios_prefetch: u32,
    last_prefetched_pc: u32,
    halted: bool,
    postflg: bool,
    cpu_blocked: bool,
    keys_last: u16,
    bios_stall: u32,
    matrix_present: bool,
    active_mask: u32,
    active_seed: u32,
    active: Vec<u8>,

    deserialize_log: Vec<i32>,
    deserialize_values: [u32; 8],
    timing_clears: i32,
    timing_interrupts: i32,
    irq_when: i32,
    scheduled_delay: i32,
    active_region_pc: u32,
    active_region_calls: i32,
    privilege_mode: u8,
    execution_mode: i32,
}

impl TestHost {
    fn random(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let title: [u8; 12] = std::array::from_fn(|_| rng.next() as u8);
        let cartridge = rng.boolean().then_some(CartridgeInfo {
            id: rng.next(),
            title,
        });
        let pc = match rng.next() % 3 {
            0 => 0x0200_0000 | (rng.next() & 0x3FF00),
            1 => 0x0300_0000 | (rng.next() & 0x7F00),
            _ => rng.next() & 0x3F00,
        } | (rng.next() & 1);
        let mut gprs: [i32; 16] = std::array::from_fn(|_| rng.next().cast_signed());
        gprs[15] = pc.cast_signed();
        let prefetch = if rng.boolean() {
            [0, 0]
        } else {
            [rng.next(), rng.next()]
        };
        let active_seed = rng.next();
        let active = (0..0x20000)
            .map(|i| (active_seed as u8).wrapping_add(i as u8))
            .collect();
        Self {
            bios_checksum: if rng.boolean() {
                GBA_BIOS_CHECKSUM
            } else {
                rng.next()
            },
            rom_crc32: rng.next(),
            master_cycles: rng.next(),
            global_cycles: (u64::from(rng.next()) << 32) | u64::from(rng.next()),
            relative_cycles: rng.next().cast_signed(),
            irq_scheduled: rng.boolean(),
            irq_delay: rng.next().cast_signed(),
            cartridge,
            unl_type: rng.next() % 3,
            rom_size: 0x0200_0000 + u64::from(rng.next() & 0xFFFF),
            cpu: CpuState {
                gprs,
                cpsr: rng.next(),
                spsr: rng.next(),
                cycles: (rng.next() % 0x0100_0000).cast_signed(),
                next_event: rng.next().cast_signed(),
                banked_registers: std::array::from_fn(|_| {
                    std::array::from_fn(|_| rng.next().cast_signed())
                }),
                banked_spsrs: std::array::from_fn(|_| rng.next().cast_signed()),
                prefetch,
            },
            bios_prefetch: rng.next(),
            last_prefetched_pc: rng.next(),
            halted: rng.boolean(),
            postflg: rng.boolean(),
            cpu_blocked: rng.boolean(),
            keys_last: (rng.next() & 0xFFFF) as u16,
            bios_stall: rng.next(),
            matrix_present: rng.boolean(),
            active_mask: 0xFFFF,
            active_seed,
            active,
            deserialize_log: Vec::new(),
            deserialize_values: [0; 8],
            timing_clears: 0,
            timing_interrupts: 0,
            irq_when: 0,
            scheduled_delay: 0,
            active_region_pc: 0,
            active_region_calls: 0,
            privilege_mode: 0,
            execution_mode: 0,
        }
    }

    fn oracle_config(&self) -> OracleConfig {
        let (rom_present, rom_id, title) = match self.cartridge {
            Some(cart) => (1, cart.id, cart.title),
            None => (0, 0, [0; 12]),
        };
        OracleConfig {
            bios_checksum: self.bios_checksum,
            rom_crc32: self.rom_crc32,
            master_cycles: self.master_cycles,
            global_cycles: self.global_cycles,
            relative_cycles: self.relative_cycles,
            irq_delay: self.irq_delay,
            irq_scheduled: i32::from(self.irq_scheduled),
            rom_present,
            unl_type: self.unl_type,
            rom_id,
            title,
            rom_size: self.rom_size,
            gprs: self.cpu.gprs,
            cpsr: self.cpu.cpsr,
            spsr: self.cpu.spsr,
            cycles: self.cpu.cycles,
            next_event: self.cpu.next_event,
            banked_registers: self.cpu.banked_registers,
            banked_spsrs: self.cpu.banked_spsrs,
            prefetch: self.cpu.prefetch,
            bios_prefetch: self.bios_prefetch,
            last_prefetched_pc: self.last_prefetched_pc,
            halted: i32::from(self.halted),
            postflg: u32::from(self.postflg),
            cpu_blocked: i32::from(self.cpu_blocked),
            keys_last: u32::from(self.keys_last),
            bios_stall: self.bios_stall,
            matrix_size: u32::from(self.matrix_present) * 0x200,
            active_mask: self.active_mask,
            active_seed: self.active_seed,
        }
    }

    fn reset_observations(&mut self) {
        self.deserialize_log.clear();
        self.deserialize_values = [0; 8];
        self.timing_clears = 0;
        self.timing_interrupts = 0;
        self.irq_when = 0;
        self.scheduled_delay = 0;
        self.active_region_pc = 0;
        self.active_region_calls = 0;
        self.privilege_mode = 0;
        self.execution_mode = 0;
    }

    fn read_slot(&self, offset: usize) -> u32 {
        u32::from_le_bytes(self.active[offset..offset + 4].try_into().unwrap())
    }
}

fn fill_slice(slice: &mut [u8], seed: u8) {
    for (i, byte) in slice.iter_mut().enumerate() {
        *byte = seed.wrapping_add(i as u8);
    }
}

impl gba_serialize::GbaState for TestHost {
    fn bios_checksum(&self) -> u32 {
        self.bios_checksum
    }

    fn rom_crc32(&self) -> u32 {
        self.rom_crc32
    }

    fn master_cycles(&self) -> u32 {
        self.master_cycles
    }

    fn global_cycles(&self) -> u64 {
        self.global_cycles
    }

    fn cartridge(&self) -> Option<CartridgeInfo> {
        self.cartridge
    }

    fn rom_size(&self) -> u64 {
        self.rom_size
    }

    fn cpu(&self) -> CpuState {
        self.cpu
    }

    fn bios_prefetch(&self) -> u32 {
        self.bios_prefetch
    }

    fn last_prefetched_pc(&self) -> u32 {
        self.last_prefetched_pc
    }

    fn halted(&self) -> bool {
        self.halted
    }

    fn postflg(&self) -> bool {
        self.postflg
    }

    fn pending_irq(&self) -> Option<i32> {
        self.irq_scheduled.then_some(self.irq_delay)
    }

    fn cpu_blocked(&self) -> bool {
        self.cpu_blocked
    }

    fn keys_last(&self) -> u16 {
        self.keys_last
    }

    fn bios_stall(&self) -> u32 {
        self.bios_stall
    }

    fn has_matrix(&self) -> bool {
        self.matrix_present
    }

    fn serialize_memory(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Iwram), 0x11);
        fill_slice(state.segment_mut(Segment::Wram), 0x22);
    }

    fn serialize_io(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Timers), 0x55);
        fill_slice(state.segment_mut(Segment::Dma), 0x66);
        fill_slice(state.segment_mut(Segment::Hardware), 0x44);
        fill_slice(state.segment_mut(Segment::Bus), 0x77);
        fill_slice(state.segment_mut(Segment::Io), 0x33);
    }

    fn serialize_unl_cart(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Cartridge), 0x88);
        state.as_bytes_mut()[0x2C2..0x2C4].copy_from_slice(&0x9999u16.to_le_bytes());
    }

    fn serialize_video(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Video), 0xAA);
        fill_slice(&mut state.as_bytes_mut()[0x800..0x19000], 0xBB);
    }

    fn serialize_audio(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Audio), 0xCC);
        fill_slice(&mut state.as_bytes_mut()[0x370..0x3D0], 0xDD);
    }

    fn serialize_savedata(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Savedata), 0xEE);
    }

    fn serialize_matrix(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Matrix), 0xFE);
    }
}

impl gba_serialize::RestoreTarget for TestHost {
    fn clear_timing(&mut self) {
        self.timing_clears += 1;
        self.master_cycles = 0;
        self.global_cycles = 0;
        self.irq_scheduled = false;
        self.scheduled_delay = 0;
        self.irq_when = 0;
    }

    fn set_master_cycles(&mut self, value: u32) {
        self.master_cycles = value;
    }

    fn set_global_cycles(&mut self, value: u64) {
        self.global_cycles = value;
    }

    fn set_cpu(&mut self, cpu: &CpuState) {
        self.cpu = *cpu;
    }

    fn set_privilege_mode(&mut self, mode: u8) {
        self.privilege_mode = mode;
    }

    fn deserialize_unl_cart(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_UNL_CART);
        self.deserialize_values[CALL_UNL_CART as usize] =
            u32::from_le_bytes(state.segment(Segment::Cartridge)[..4].try_into().unwrap());
    }

    fn invalidate_active_region(&mut self) {}

    fn set_active_region(&mut self, pc: u32) {
        self.active_region_pc = pc;
        self.active_region_calls += 1;
    }

    fn set_bios_prefetch(&mut self, value: u32) {
        self.bios_prefetch = value;
    }

    fn set_last_prefetched_pc(&mut self, value: u32) {
        self.last_prefetched_pc = value;
    }

    fn set_execution_mode(&mut self, thumb: bool) {
        self.execution_mode = i32::from(thumb);
    }

    fn set_prefetch(&mut self, prefetch: [u32; 2]) {
        self.cpu.prefetch = prefetch;
    }

    fn active_mask(&self) -> u32 {
        self.active_mask
    }

    fn read_active16(&self, address: u32) -> u16 {
        let address = address as usize;
        u16::from_le_bytes(self.active[address..address + 2].try_into().unwrap())
    }

    fn read_active32(&self, address: u32) -> u32 {
        self.read_slot(address as usize)
    }

    fn set_halted(&mut self, halted: bool) {
        self.halted = halted;
    }

    fn set_postflg(&mut self, postflg: bool) {
        self.postflg = postflg;
    }

    fn schedule_irq(&mut self, delay: i32) {
        self.irq_scheduled = true;
        self.scheduled_delay = delay;
        self.irq_when = delay
            .wrapping_add(self.relative_cycles)
            .wrapping_add(self.master_cycles.cast_signed());
    }

    fn set_cpu_blocked(&mut self, blocked: bool) {
        self.cpu_blocked = blocked;
    }

    fn set_keys_last(&mut self, keys: u16) {
        self.keys_last = keys;
    }

    fn set_bios_stall(&mut self, value: u32) {
        self.bios_stall = value;
    }

    fn deserialize_video(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_VIDEO);
        self.deserialize_values[CALL_VIDEO as usize] =
            u32::from_le_bytes(state.segment(Segment::Video)[..4].try_into().unwrap());
    }

    fn deserialize_memory(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_MEMORY);
        self.deserialize_values[CALL_MEMORY as usize] =
            u32::from_le_bytes(state.segment(Segment::Iwram)[..4].try_into().unwrap());
    }

    fn deserialize_io(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_IO);
        self.deserialize_values[CALL_IO as usize] =
            u32::from_le_bytes(state.segment(Segment::Io)[..4].try_into().unwrap());
    }

    fn deserialize_audio(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_AUDIO);
        self.deserialize_values[CALL_AUDIO as usize] =
            u32::from_le_bytes(state.segment(Segment::Audio)[..4].try_into().unwrap());
    }

    fn deserialize_savedata(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_SAVEDATA);
        self.deserialize_values[CALL_SAVEDATA as usize] =
            u32::from_le_bytes(state.segment(Segment::Savedata)[..4].try_into().unwrap());
    }

    fn deserialize_matrix(&mut self, state: &Savestate) {
        self.deserialize_log.push(CALL_MATRIX);
        self.deserialize_values[CALL_MATRIX as usize] =
            u32::from_le_bytes(state.segment(Segment::Matrix)[..4].try_into().unwrap());
    }

    fn interrupt_timing(&mut self) {
        self.timing_interrupts += 1;
    }
}

fn assert_host_matches_view(host: &TestHost, view: &OracleView) {
    assert_eq!(view.master_cycles, host.master_cycles);
    assert_eq!(view.global_cycles, host.global_cycles);
    assert_eq!(view.bios_prefetch, host.bios_prefetch);
    assert_eq!(view.last_prefetched_pc, host.last_prefetched_pc);
    assert_eq!(view.halted != 0, host.halted);
    assert_eq!(view.postflg, u32::from(host.postflg));
    assert_eq!(view.cpu_blocked != 0, host.cpu_blocked);
    assert_eq!(view.keys_last as u16, host.keys_last);
    assert_eq!(view.bios_stall, host.bios_stall);
    assert_eq!(view.gprs, host.cpu.gprs);
    assert_eq!(view.cpsr, host.cpu.cpsr);
    assert_eq!(view.spsr, host.cpu.spsr);
    assert_eq!(view.cycles, host.cpu.cycles);
    assert_eq!(view.next_event, host.cpu.next_event);
    assert_eq!(view.banked_registers, host.cpu.banked_registers);
    assert_eq!(view.banked_spsrs, host.cpu.banked_spsrs);
    assert_eq!(view.prefetch, host.cpu.prefetch);
    assert_eq!(view.privilege_mode as u8, host.privilege_mode);
    assert_eq!(view.execution_mode, host.execution_mode);
    assert_eq!(view.active_region_pc, host.active_region_pc);
    assert_eq!(view.active_region_calls, host.active_region_calls);
    assert_eq!(view.timing_clears, host.timing_clears);
    assert_eq!(view.timing_interrupts, host.timing_interrupts);
    assert_eq!(view.irq_scheduled != 0, host.irq_scheduled);
    assert_eq!(view.irq_when, host.irq_when);
    assert_eq!(view.scheduled_delay, host.scheduled_delay);
    assert_eq!(view.serialize_count, 0);
    assert_eq!(
        &view.deserialize_calls[..usize::try_from(view.deserialize_count).unwrap()],
        host.deserialize_log.as_slice()
    );
    assert_eq!(view.deserialize_values, host.deserialize_values);
}

fn rust_serialize(host: &TestHost) -> Savestate {
    let mut state = Savestate::new();
    state.as_bytes_mut().fill(0xA5);
    serialize(host, &mut state);
    state
}

#[test]
fn layout_matches_c() {
    let mut layout = OracleLayout::default();
    unsafe { oracle_layout(&mut layout) };
    assert_eq!(layout.size, STATE_SIZE);
    assert_eq!(layout.size, unsafe { oracle_state_size() });
    assert_eq!(layout.version_magic, offsets::VERSION_MAGIC);
    assert_eq!(layout.bios_checksum, offsets::BIOS_CHECKSUM);
    assert_eq!(layout.rom_crc32, offsets::ROM_CRC32);
    assert_eq!(layout.master_cycles, offsets::MASTER_CYCLES);
    assert_eq!(layout.title, offsets::TITLE);
    assert_eq!(layout.id, offsets::ID);
    assert_eq!(layout.gprs, offsets::GPRS);
    assert_eq!(layout.cpsr, offsets::CPSR);
    assert_eq!(layout.spsr, offsets::SPSR);
    assert_eq!(layout.cpu_cycles, offsets::CPU_CYCLES);
    assert_eq!(layout.cpu_next_event, offsets::CPU_NEXT_EVENT);
    assert_eq!(layout.banked_registers, offsets::BANKED_REGISTERS);
    assert_eq!(layout.banked_spsrs, offsets::BANKED_SPSRS);
    assert_eq!(layout.audio, Segment::Audio.start());
    assert_eq!(layout.video, Segment::Video.start());
    assert_eq!(layout.timers, Segment::Timers.start());
    assert_eq!(layout.dma, Segment::Dma.start());
    assert_eq!(layout.hardware, Segment::Hardware.start());
    assert_eq!(layout.matrix, Segment::Matrix.start());
    assert_eq!(layout.savedata, Segment::Savedata.start());
    assert_eq!(layout.bios_prefetch, offsets::BIOS_PREFETCH);
    assert_eq!(layout.cpu_prefetch, offsets::CPU_PREFETCH);
    assert_eq!(layout.reserved_cpu, offsets::RESERVED_CPU);
    assert_eq!(layout.global_cycles, offsets::GLOBAL_CYCLES);
    assert_eq!(layout.last_prefetched_pc, offsets::LAST_PREFETCHED_PC);
    assert_eq!(layout.misc_flags, offsets::MISC_FLAGS);
    assert_eq!(layout.next_irq, offsets::NEXT_IRQ);
    assert_eq!(layout.bios_stall, offsets::BIOS_STALL);
    assert_eq!(layout.cartridge, Segment::Cartridge.start());
    assert_eq!(layout.samples, Segment::Samples.start());
    assert_eq!(layout.current_samples, Segment::CurrentSamples.start());
    assert_eq!(layout.bus, Segment::Bus.start());
    assert_eq!(layout.reserved, Segment::Reserved.start());
    assert_eq!(layout.io, Segment::Io.start());
    assert_eq!(layout.pram, Segment::Palette.start());
    assert_eq!(layout.oam, Segment::Oam.start());
    assert_eq!(layout.vram, Segment::Vram.start());
    assert_eq!(layout.iwram, Segment::Iwram.start());
    assert_eq!(layout.wram, Segment::Wram.start());

    assert_eq!(Segment::Audio.len(), layout.video - layout.audio);
    assert_eq!(Segment::Video.len(), layout.timers - layout.video);
    assert_eq!(Segment::Timers.len(), layout.dma - layout.timers);
    assert_eq!(Segment::Dma.len(), layout.hardware - layout.dma);
    assert_eq!(Segment::Hardware.len(), layout.matrix - layout.hardware);
    assert_eq!(Segment::Matrix.len(), layout.savedata - layout.matrix);
    assert_eq!(
        Segment::Savedata.len(),
        layout.bios_prefetch - layout.savedata
    );
    assert_eq!(Segment::Cartridge.len(), layout.samples - layout.cartridge);
    assert_eq!(
        Segment::Samples.len(),
        layout.current_samples - layout.samples
    );
    assert_eq!(
        Segment::CurrentSamples.len(),
        layout.bus - layout.current_samples
    );
    assert_eq!(Segment::Bus.len(), layout.reserved - layout.bus);
    assert_eq!(Segment::Reserved.len(), layout.io - layout.reserved);
    assert_eq!(Segment::Io.len(), layout.pram - layout.io);
    assert_eq!(Segment::Palette.len(), layout.oam - layout.pram);
    assert_eq!(Segment::Oam.len(), layout.vram - layout.oam);
    assert_eq!(Segment::Vram.len(), layout.iwram - layout.vram);
    assert_eq!(Segment::Iwram.len(), layout.wram - layout.iwram);
    assert_eq!(Segment::Wram.len(), STATE_SIZE - layout.wram);

    assert_eq!(unsafe { oracle_savestate_magic() }, SAVESTATE_MAGIC);
    assert_eq!(unsafe { oracle_savestate_version() }, SAVESTATE_VERSION);
}

#[test]
fn serialize_matches_c_for_random_states() {
    let oracle = Oracle::new();
    for seed in 0..64 {
        let host = TestHost::random(seed);
        let c_bytes = oracle.serialize(&host);
        let view = oracle.view();
        let rust = rust_serialize(&host);
        assert_eq!(rust.as_bytes(), c_bytes.as_slice(), "seed {seed}");
        let expected_calls: Vec<i32> = [
            CALL_MEMORY,
            CALL_IO,
            CALL_UNL_CART,
            CALL_VIDEO,
            CALL_AUDIO,
            CALL_SAVEDATA,
        ]
        .into_iter()
        .chain(host.matrix_present.then_some(CALL_MATRIX))
        .collect();
        assert_eq!(
            &view.serialize_calls[..usize::try_from(view.serialize_count).unwrap()],
            expected_calls.as_slice(),
            "seed {seed}"
        );

        assert_eq!(
            rust.version_magic(),
            SAVESTATE_MAGIC + SAVESTATE_VERSION,
            "seed {seed}"
        );
        assert_eq!(rust.bios_checksum(), host.bios_checksum);
        assert_eq!(rust.rom_crc32(), host.rom_crc32);
        assert_eq!(rust.master_cycles(), host.master_cycles);
        assert_eq!(rust.global_cycles(), host.global_cycles);
        assert_eq!(rust.cpu().gprs, host.cpu.gprs);
        assert_eq!(rust.cpu().cycles, host.cpu.cycles);
        assert_eq!(rust.bios_prefetch(), host.bios_prefetch);
        assert_eq!(rust.last_prefetched_pc(), host.last_prefetched_pc);
        assert_eq!(rust.bios_stall(), host.bios_stall);
        match host.cartridge {
            Some(cart) => {
                assert_eq!(rust.id(), cart.id);
                assert_eq!(rust.title(), cart.title);
            }
            None => {
                assert_eq!(rust.id(), 0);
                assert_eq!(rust.title(), [0; 12]);
            }
        }
        let flags = rust.misc_flags();
        assert_eq!(flags.halted(), host.halted);
        assert_eq!(flags.postflg(), host.postflg);
        assert_eq!(flags.irq_pending(), host.irq_scheduled);
        assert_eq!(flags.blocked(), host.cpu_blocked);
        assert_eq!(flags.keys(), host.keys_last & 0x7FF);
        if host.irq_scheduled {
            assert_eq!(rust.next_irq(), host.irq_delay.cast_unsigned());
        } else {
            assert_eq!(rust.next_irq(), 0xA5A5_A5A5);
        }
        assert_eq!(
            &rust.as_bytes()[offsets::RESERVED_CPU..offsets::RESERVED_CPU + 0x10],
            [0xA5u8; 0x10].as_slice()
        );
        assert_eq!(&rust.as_bytes()[0x3E8..0x400], [0xA5u8; 0x18].as_slice());
    }
}

#[test]
fn deserialize_matches_c_and_round_trips() {
    let oracle = Oracle::new();
    for seed in 0..64 {
        let host = TestHost::random(seed);
        let bytes = oracle.serialize(&host);
        let state = Savestate::from_slice(&bytes).unwrap();

        let mut rust_host = host.clone();
        rust_host.reset_observations();
        let rust_result = deserialize(&mut rust_host, &state);
        let (c_ok, view) = oracle.deserialize(&host, &bytes);
        assert_eq!(rust_result.is_ok(), c_ok, "seed {seed}");
        assert!(rust_result.is_ok(), "seed {seed}: {rust_result:?}");
        assert_host_matches_view(&rust_host, &view);

        assert_eq!(rust_host.master_cycles, host.master_cycles);
        assert_eq!(rust_host.global_cycles, host.global_cycles);
        assert_eq!(rust_host.bios_prefetch, host.bios_prefetch);
        assert_eq!(rust_host.last_prefetched_pc, host.last_prefetched_pc);
        assert_eq!(rust_host.halted, host.halted);
        assert_eq!(rust_host.postflg, host.postflg);
        assert_eq!(rust_host.cpu_blocked, host.cpu_blocked);
        assert_eq!(rust_host.keys_last, host.keys_last & 0x7FF);
        assert_eq!(rust_host.bios_stall, host.bios_stall);
        assert_eq!(rust_host.active_region_pc, host.cpu.gprs[15] as u32 & !1);
        assert_eq!(rust_host.privilege_mode, host.cpu.cpsr as u8 & 0x1F);
        assert_eq!(rust_host.timing_clears, 1);
        assert_eq!(rust_host.timing_interrupts, 1);
        assert_eq!(rust_host.irq_scheduled, host.irq_scheduled);
        assert_eq!(
            rust_host.deserialize_log,
            [
                CALL_UNL_CART,
                CALL_VIDEO,
                CALL_MEMORY,
                CALL_IO,
                CALL_AUDIO,
                CALL_SAVEDATA
            ]
            .into_iter()
            .chain(host.matrix_present.then_some(CALL_MATRIX))
            .collect::<Vec<_>>()
        );

        // Saving the restored machine again must agree byte for byte. The result can differ
        // from the first save (an unaligned PC is aligned, and a zero prefetch pair is reloaded
        // from memory), so compare the two implementations on the restored host.
        let second = oracle.serialize(&rust_host);
        let second_rust = rust_serialize(&rust_host);
        assert_eq!(second_rust.as_bytes(), second.as_slice(), "seed {seed}");
    }
}

#[test]
fn version_edges_match_c() {
    let oracle = Oracle::new();
    let host = TestHost::random(7);
    let bytes = oracle.serialize(&host);

    for (version, expected) in [
        (SAVESTATE_MAGIC, true),
        (SAVESTATE_MAGIC + SAVESTATE_VERSION - 1, true),
        (SAVESTATE_MAGIC + SAVESTATE_VERSION, true),
        (SAVESTATE_MAGIC + SAVESTATE_VERSION + 1, false),
        (u32::MAX, false),
        (SAVESTATE_MAGIC - 1, false),
        (0, false),
    ] {
        let mut state = Savestate::from_slice(&bytes).unwrap();
        state.set_version_magic(version);
        let mut rust_host = host.clone();
        rust_host.reset_observations();
        let rust_ok = deserialize(&mut rust_host, &state).is_ok();
        let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
        assert_eq!(rust_ok, expected, "version {version:#010X}");
        assert_eq!(c_ok, expected, "version {version:#010X}");
        assert_host_matches_view(&rust_host, &view);
    }
}

#[test]
fn rejects_truncated_and_oversized_buffers() {
    assert!(Savestate::from_slice(&[]).is_err());
    assert!(Savestate::from_slice(&[0; STATE_SIZE - 1]).is_err());
    assert!(Savestate::from_slice(&[0; STATE_SIZE + 1]).is_err());
    assert!(Savestate::from_slice(&[0; STATE_SIZE]).is_ok());

    // The C API takes a fixed-size pointer; a short input is zero-padded, not rejected.
    // The Rust API rejects it at the boundary, so compare the C result with an explicitly
    // zero-padded state.
    let oracle = Oracle::new();
    let host = TestHost::random(11);
    let bytes = oracle.serialize(&host);
    for length in [0, 1, 4, STATE_SIZE / 2, STATE_SIZE - 1] {
        let (c_ok, c_view) = oracle.deserialize(&host, &bytes[..length]);
        let mut padded = vec![0; STATE_SIZE];
        padded[..length].copy_from_slice(&bytes[..length]);
        let state = Savestate::from_slice(&padded).unwrap();
        let mut rust_host = host.clone();
        rust_host.reset_observations();
        let rust_ok = deserialize(&mut rust_host, &state).is_ok();
        assert_eq!(rust_ok, c_ok, "length {length}");
        assert_host_matches_view(&rust_host, &c_view);
    }
}

fn assert_invalid_state(host: &TestHost, mutate: impl FnOnce(&mut Savestate)) {
    let oracle = Oracle::new();
    let bytes = oracle.serialize(host);
    let mut state = Savestate::from_slice(&bytes).unwrap();
    mutate(&mut state);

    let mut rust_host = host.clone();
    rust_host.reset_observations();
    let before = rust_host.clone();
    let rust_ok = deserialize(&mut rust_host, &state).is_ok();
    let (c_ok, view) = oracle.deserialize(host, state.as_bytes());
    assert_eq!(rust_ok, c_ok);
    if !rust_ok {
        assert_host_matches_view(&rust_host, &view);
        assert_eq!(rust_host.master_cycles, before.master_cycles);
        assert_eq!(rust_host.cpu.gprs, before.cpu.gprs);
        assert_eq!(rust_host.timing_clears, 0);
        assert!(rust_host.deserialize_log.is_empty());
    }
}

#[test]
fn rejects_corrupt_states_like_c() {
    let host = TestHost::random(21);
    assert_invalid_state(&host, |state| {
        state.set_version_magic(u32::MAX);
    });

    let mut host = TestHost::random(22);
    host.bios_checksum = GBA_BIOS_CHECKSUM;
    host.cpu.gprs[15] = 0x200;
    assert_invalid_state(&host, |state| {
        state.set_bios_checksum(0x1234_5678);
    });

    // A BIOS mismatch while the PC is outside the BIOS is only a warning.
    let mut host = TestHost::random(23);
    host.bios_checksum = GBA_BIOS_CHECKSUM;
    host.cpu.gprs[15] = 0x0200_0000;
    let oracle = Oracle::new();
    let bytes = oracle.serialize(&host);
    let mut state = Savestate::from_slice(&bytes).unwrap();
    state.set_bios_checksum(0x1234_5678);
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    assert!(deserialize(&mut rust_host, &state).is_ok());
    let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
    assert!(c_ok);
    assert_host_matches_view(&rust_host, &view);

    let host = TestHost::random(24);
    assert_invalid_state(&host, |state| {
        state.set_id(state.id().wrapping_add(1));
    });

    let mut host = TestHost::random(25);
    host.cartridge = None;
    assert_invalid_state(&host, |state| {
        state.set_id(0x1234_5678);
    });

    let host = TestHost::random(26);
    assert_invalid_state(&host, |state| {
        let mut cpu = state.cpu();
        cpu.cycles = -1;
        state.set_cpu(&cpu);
    });

    let host = TestHost::random(27);
    assert_invalid_state(&host, |state| {
        let mut cpu = state.cpu();
        cpu.cycles = GBA_ARM7TDMI_FREQUENCY;
        state.set_cpu(&cpu);
    });

    let mut host = TestHost::random(28);
    host.rom_size = 0x1000;
    assert_invalid_state(&host, |state| {
        let mut cpu = state.cpu();
        cpu.gprs[15] = 0x0A00_0000;
        state.set_cpu(&cpu);
    });

    // CRC32 differences are only warnings.
    let host = TestHost::random(29);
    let oracle = Oracle::new();
    let bytes = oracle.serialize(&host);
    let mut state = Savestate::from_slice(&bytes).unwrap();
    state.set_rom_crc32(state.rom_crc32().wrapping_add(1));
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    assert!(deserialize(&mut rust_host, &state).is_ok());
    let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
    assert!(c_ok);
    assert_host_matches_view(&rust_host, &view);
}

#[test]
fn legacy_prefetch_fallback_matches_c() {
    let oracle = Oracle::new();
    for seed in 0..16 {
        let mut host = TestHost::random(seed);
        host.cpu.prefetch = [0, 0];
        host.active_mask = 0xFFFF;
        let bytes = oracle.serialize(&host);
        let state = Savestate::from_slice(&bytes).unwrap();
        let mut rust_host = host.clone();
        rust_host.reset_observations();
        assert!(deserialize(&mut rust_host, &state).is_ok());
        let (c_ok, view) = oracle.deserialize(&host, &bytes);
        assert!(c_ok);
        assert_host_matches_view(&rust_host, &view);
        assert_ne!(rust_host.cpu.prefetch, [0, 0]);
    }
}
