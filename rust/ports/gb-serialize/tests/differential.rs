//! Differential tests against `src/gb/serialize.c`.
//!
//! `build.rs` compiles the C original with a fake machine and deterministic subunit slot writers.
//! The Rust side implements the same host over the same observable state, so the whole
//! 0x11800-byte buffer, every restore hook, the call order, the SGB block and the validation
//! outcome are compared.

use std::ffi::c_void;
use std::slice;

use gb_serialize::{
    AudioStyle, CpuFlags, CpuState, GB_REG_BANK, GbState, RestoreTarget, SAVESTATE_MAGIC,
    SAVESTATE_VERSION, SGB_ATTRIBUTE_BUFFER_SIZE, STATE_SIZE, Savestate, Segment, SgbSource,
    deserialize, offsets, serialize,
};

const CALL_MEMORY: i32 = 1;
const CALL_IO: i32 = 2;
const CALL_VIDEO: i32 = 3;
const CALL_TIMER: i32 = 4;
const CALL_AUDIO: i32 = 5;

const MODEL_SGB: u8 = 0x20;

#[repr(C)]
#[derive(Clone, Copy)]
struct OracleConfig {
    rom_crc32: u32,
    master_cycles: u32,
    global_cycles: u64,
    rom_present: i32,
    title: [u8; 16],
    title_buggy: [u8; 16],
    model: u32,
    regs: [u8; 8],
    sp: u16,
    pc: u16,
    index: u16,
    cycles: i32,
    next_event: i32,
    bus: u8,
    execution_state: u8,
    condition: i32,
    irq_pending: i32,
    halted: i32,
    double_speed: u32,
    cpu_blocked: i32,
    current_time: i32,
    ei_when: u32,
    ei_scheduled: i32,
    sgb_command: u32,
    sgb_bit: i32,
    current_sgb_bits: i32,
    sgb_buffer_index: i32,
    sgb_controllers: u32,
    sgb_current_controller: u32,
    sgb_increment: i32,
    sgb_render_mode: i32,
    sgb_packet: [u8; 128],
    sgb_in_progress: [u8; 16],
    sgb_have_char: i32,
    sgb_have_map: i32,
    sgb_have_pal: i32,
    sgb_have_atf: i32,
    sgb_have_attr: i32,
    sgb_seed: u32,
    memory_seed: u32,
    io_seed: u32,
    video_seed: u32,
    timer_seed: u32,
    audio_seed: u32,
    bios_present: i32,
}

#[repr(C)]
struct OracleView {
    load_ok: i32,
    timing_clears: i32,
    timing_interrupts: i32,
    ei_scheduled: i32,
    ei_when: u32,
    serialize_calls: [i32; 8],
    serialize_count: i32,
    deserialize_calls: [i32; 8],
    deserialize_count: i32,
    deserialize_values: [u32; 8],
    master_cycles: u32,
    global_cycles: u64,
    model: i32,
    audio_style: i32,
    bios_mapped: i32,
    unmap_calls: i32,
    map_calls: i32,
    regs: [u8; 8],
    sp: u16,
    pc: u16,
    index: u16,
    cycles: i32,
    next_event: i32,
    bus: u8,
    execution_state: u8,
    condition: i32,
    irq_pending: i32,
    halted: i32,
    double_speed: i32,
    cpu_blocked: i32,
    t_multiplier: i32,
    active_region_pc: i32,
    active_region_calls: i32,
    sgb_command: u8,
    sgb_bits: u8,
    sgb_flags: u32,
    sgb_current_bits: i32,
    sgb_render_mode: i32,
    sgb_buffer_index: i32,
    sgb_controllers: i32,
    sgb_current_controller: i32,
    sgb_increment: i32,
    sgb_packet: [u8; 128],
    sgb_in_progress: [u8; 16],
    sgb_have_char: i32,
    sgb_have_map: i32,
    sgb_have_pal: i32,
    sgb_have_atf: i32,
    sgb_have_attr: i32,
    sgb_char: [u8; 0x2000],
    sgb_map: [u8; 0x1000],
    sgb_pal: [u8; 0x1000],
    sgb_atf: [u8; 0x1000],
    sgb_attr: [u8; 90],
    sgb_write_calls: i32,
    sgb_write_packet: [u8; 16],
}

impl Default for OracleView {
    fn default() -> Self {
        // The C oracle fills the whole view; every field is plain integer or byte-array data.
        unsafe { std::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Default)]
struct OracleLayout {
    size: usize,
    version_magic: usize,
    rom_crc32: usize,
    model: usize,
    master_cycles: usize,
    title: usize,
    cpu_a: usize,
    cpu_sp: usize,
    cpu_pc: usize,
    cpu_cycles: usize,
    cpu_next_event: usize,
    cpu_index: usize,
    cpu_bus: usize,
    cpu_execution_state: usize,
    cpu_ei_pending: usize,
    cpu_flags: usize,
    audio: usize,
    video: usize,
    video_x: usize,
    video_ly: usize,
    video_flags: usize,
    video_bcp_index: usize,
    video_ocp_index: usize,
    timer: usize,
    memory: usize,
    memory_dma_dest: usize,
    memory_dma_remaining: usize,
    global_cycles: usize,
    cart_bus_pc: usize,
    reserved: usize,
    audio2: usize,
    oam: usize,
    io: usize,
    hram: usize,
    ie: usize,
    vram: usize,
    wram: usize,
    reserved2: usize,
    mbc_registers: usize,
    sgb: usize,
    sgb_attributes: usize,
    sgb_command: usize,
    sgb_bits: usize,
    sgb_flags: usize,
    sgb_in_progress_packet: usize,
    sgb_packet: usize,
    sgb_char_ram: usize,
    sgb_map_ram: usize,
    sgb_pal_ram: usize,
    sgb_atf_ram: usize,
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
    fn oracle_serialize_current(handle: *mut c_void, state: *mut c_void);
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

    fn serialize_current(&self) -> Vec<u8> {
        let state = unsafe { oracle_state_new() };
        assert!(!state.is_null());
        unsafe {
            oracle_state_fill(state, 0xA5);
            oracle_serialize_current(self.handle, state);
            let bytes = slice::from_raw_parts(oracle_state_bytes(state), STATE_SIZE).to_vec();
            oracle_state_free(state);
            bytes
        }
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

    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

#[derive(Clone)]
struct SgbHost {
    command: u8,
    bits: u8,
    current_bits: u8,
    render_mode: u8,
    buffer_index: u8,
    controllers: u8,
    current_controller: u8,
    increment: bool,
    packet: [u8; 128],
    in_progress: [u8; 16],
    char_ram: Option<Box<[u8; 0x2000]>>,
    map_ram: Option<Box<[u8; 0x1000]>>,
    pal_ram: Option<Box<[u8; 0x1000]>>,
    atf_ram: Option<Box<[u8; 0x1000]>>,
    attributes: Option<Box<[u8; SGB_ATTRIBUTE_BUFFER_SIZE]>>,
}

impl SgbHost {
    fn random(rng: &mut Rng, seed: u32) -> Self {
        let mut packet = [0; 128];
        fill_slice(&mut packet, rng.byte());
        let mut in_progress = [0; 16];
        fill_slice(&mut in_progress, rng.byte());

        let char_ram = sgb_ram::<0x2000>(rng, seed);
        let map_ram = sgb_ram::<0x1000>(rng, seed.wrapping_add(1));
        let pal_ram = sgb_ram::<0x1000>(rng, seed.wrapping_add(2));
        let atf_ram = sgb_ram::<0x1000>(rng, seed.wrapping_add(3));
        let attributes = sgb_ram::<SGB_ATTRIBUTE_BUFFER_SIZE>(rng, seed.wrapping_add(4));

        Self {
            command: rng.byte(),
            bits: rng.byte(),
            current_bits: (rng.next() & 3) as u8,
            render_mode: (rng.next() & 3) as u8,
            buffer_index: (rng.next() & 7) as u8,
            controllers: (rng.next() & 3) as u8,
            current_controller: (rng.next() & 3) as u8,
            increment: rng.boolean(),
            packet,
            in_progress,
            char_ram,
            map_ram,
            pal_ram,
            atf_ram,
            attributes,
        }
    }
}

#[derive(Clone)]
struct TestHost {
    rom_crc32: u32,
    master_cycles: u32,
    global_cycles: u64,
    title: Option<[u8; 16]>,
    title_buggy: Option<[u8; 16]>,
    model: u8,
    cpu: CpuState,
    condition: bool,
    irq_pending: bool,
    halted: bool,
    double_speed: bool,
    cpu_blocked: bool,
    current_time: i32,
    ei_when: u32,
    ei_scheduled: bool,
    bios_present: bool,
    sgb: SgbHost,
    seeds: [u32; 5],

    serialize_log: Vec<i32>,
    deserialize_log: Vec<i32>,
    deserialize_values: [u32; 8],
    timing_clears: i32,
    timing_interrupts: i32,
    bios_mapped: bool,
    unmap_calls: i32,
    map_calls: i32,
    active_region_pc: u16,
    active_region_calls: i32,
    t_multiplier: i32,
    audio_style: i32,
    sgb_write_calls: i32,
    sgb_write_packet: [u8; 16],
    io: [u8; 0x80],
    ie: u8,
}

impl TestHost {
    fn random(seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let title: [u8; 16] = std::array::from_fn(|_| rng.byte());
        let title_buggy: [u8; 16] = std::array::from_fn(|_| rng.byte());
        let rom_present = rng.boolean();
        let models = [0x00, 0x20, 0x40, 0x60, 0x80, 0xA0, 0xC0];
        let model = models[(rng.next() % models.len() as u32) as usize];
        let seeds = [rng.next(), rng.next(), rng.next(), rng.next(), rng.next()];
        let sgb = SgbHost::random(&mut rng, seeds[4]);
        let audio_style = if model < 0x80 { 0 } else { 1 };
        let double_speed = rng.boolean();

        Self {
            rom_crc32: rng.next(),
            master_cycles: rng.next(),
            global_cycles: (u64::from(rng.next()) << 32) | u64::from(rng.next()),
            title: rom_present.then_some(title),
            title_buggy: rom_present.then_some(title_buggy),
            model,
            cpu: CpuState {
                a: rng.byte(),
                f: rng.byte(),
                b: rng.byte(),
                c: rng.byte(),
                d: rng.byte(),
                e: rng.byte(),
                h: rng.byte(),
                l: rng.byte(),
                sp: rng.next() as u16,
                pc: rng.next() as u16,
                cycles: (rng.next() % 0x40_0000).cast_signed(),
                next_event: rng.next().cast_signed(),
                index: rng.next() as u16,
                bus: rng.byte(),
                execution_state: 3,
            },
            condition: rng.boolean(),
            irq_pending: rng.boolean(),
            halted: rng.boolean(),
            double_speed,
            cpu_blocked: rng.boolean(),
            current_time: rng.next().cast_signed(),
            ei_when: rng.next(),
            ei_scheduled: rng.boolean(),
            bios_present: rng.boolean(),
            sgb,
            seeds,
            serialize_log: Vec::new(),
            deserialize_log: Vec::new(),
            deserialize_values: [0; 8],
            timing_clears: 0,
            timing_interrupts: 0,
            bios_mapped: true,
            unmap_calls: 0,
            map_calls: 0,
            active_region_pc: 0,
            active_region_calls: 0,
            t_multiplier: 2 - flag(double_speed),
            audio_style,
            sgb_write_calls: 0,
            sgb_write_packet: [0; 16],
            io: [0; 0x80],
            ie: 0,
        }
    }

    fn oracle_config(&self) -> OracleConfig {
        let (rom_present, title, title_buggy) = match self.title {
            Some(title) => (1, title, self.title_buggy.expect("buggy title with a ROM")),
            None => (0, [0; 16], [0; 16]),
        };
        let sgb = &self.sgb;
        OracleConfig {
            rom_crc32: self.rom_crc32,
            master_cycles: self.master_cycles,
            global_cycles: self.global_cycles,
            rom_present,
            title,
            title_buggy,
            model: u32::from(self.model),
            regs: [
                self.cpu.a, self.cpu.f, self.cpu.b, self.cpu.c, self.cpu.d, self.cpu.e, self.cpu.h,
                self.cpu.l,
            ],
            sp: self.cpu.sp,
            pc: self.cpu.pc,
            index: self.cpu.index,
            cycles: self.cpu.cycles,
            next_event: self.cpu.next_event,
            bus: self.cpu.bus,
            execution_state: self.cpu.execution_state,
            condition: flag(self.condition),
            irq_pending: flag(self.irq_pending),
            halted: flag(self.halted),
            double_speed: u32::from(u8::from(self.double_speed)),
            cpu_blocked: flag(self.cpu_blocked),
            current_time: self.current_time,
            ei_when: self.ei_when,
            ei_scheduled: flag(self.ei_scheduled),
            sgb_command: u32::from(sgb.command),
            sgb_bit: i32::from(sgb.bits),
            current_sgb_bits: i32::from(sgb.current_bits),
            sgb_buffer_index: i32::from(sgb.buffer_index),
            sgb_controllers: u32::from(sgb.controllers),
            sgb_current_controller: u32::from(sgb.current_controller),
            sgb_increment: flag(sgb.increment),
            sgb_render_mode: i32::from(sgb.render_mode),
            sgb_packet: sgb.packet,
            sgb_in_progress: sgb.in_progress,
            sgb_have_char: flag(sgb.char_ram.is_some()),
            sgb_have_map: flag(sgb.map_ram.is_some()),
            sgb_have_pal: flag(sgb.pal_ram.is_some()),
            sgb_have_atf: flag(sgb.atf_ram.is_some()),
            sgb_have_attr: flag(sgb.attributes.is_some()),
            sgb_seed: self.seeds[4],
            memory_seed: self.seeds[0],
            io_seed: self.seeds[1],
            video_seed: self.seeds[2],
            timer_seed: self.seeds[3],
            audio_seed: self.seeds[4],
            bios_present: flag(self.bios_present),
        }
    }

    fn reset_observations(&mut self) {
        self.serialize_log.clear();
        self.deserialize_log.clear();
        self.deserialize_values = [0; 8];
        self.timing_clears = 0;
        self.timing_interrupts = 0;
        self.bios_mapped = true;
        self.unmap_calls = 0;
        self.map_calls = 0;
        self.active_region_pc = 0;
        self.active_region_calls = 0;
        self.t_multiplier = 2 - flag(self.double_speed);
        self.audio_style = if self.model < 0x80 { 0 } else { 1 };
        self.sgb_write_calls = 0;
        self.sgb_write_packet = [0; 16];
    }

    fn seed(&self, index: usize) -> u8 {
        self.seeds[index] as u8
    }
}

fn sgb_ram<const N: usize>(rng: &mut Rng, seed: u32) -> Option<Box<[u8; N]>> {
    if !rng.boolean() {
        return None;
    }
    let mut bytes = Box::new([0; N]);
    fill_slice(&mut bytes[..], seed as u8);
    Some(bytes)
}

fn flag(value: bool) -> i32 {
    i32::from(u8::from(value))
}

fn fill_slice(slice: &mut [u8], seed: u8) {
    for (i, byte) in slice.iter_mut().enumerate() {
        *byte = seed.wrapping_add(i as u8);
    }
}

fn checksum(parts: &[&[u8]]) -> u32 {
    let mut hash = 2_166_136_261u32;
    for part in parts {
        for &byte in *part {
            hash = (hash ^ u32::from(byte)).wrapping_mul(16_777_619);
        }
    }
    hash
}

fn record(log: &mut Vec<i32>, values: &mut [u32; 8], call: i32, hash: u32) {
    let index = log.len();
    log.push(call);
    if index < values.len() {
        values[index] = hash;
    }
}

impl GbState for TestHost {
    fn rom_crc32(&self) -> u32 {
        self.rom_crc32
    }

    fn master_cycles(&self) -> u32 {
        self.master_cycles
    }

    fn global_cycles(&self) -> u64 {
        self.global_cycles
    }

    fn cartridge_title(&self) -> Option<[u8; 16]> {
        self.title
    }

    fn cartridge_title_buggy(&self) -> Option<[u8; 16]> {
        self.title_buggy
    }

    fn model(&self) -> u8 {
        self.model
    }

    fn cpu(&self) -> CpuState {
        self.cpu
    }

    fn condition(&self) -> bool {
        self.condition
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn halted(&self) -> bool {
        self.halted
    }

    fn double_speed(&self) -> bool {
        self.double_speed
    }

    fn ei_pending_scheduled(&self) -> bool {
        self.ei_scheduled
    }

    fn ei_pending_delay(&self) -> u32 {
        self.ei_when.wrapping_sub(self.current_time.cast_unsigned())
    }

    fn cpu_blocked(&self) -> bool {
        self.cpu_blocked
    }

    fn bios_present(&self) -> bool {
        self.bios_present
    }

    fn io_bank(&self) -> u8 {
        self.io[GB_REG_BANK]
    }

    fn sgb(&self) -> SgbSource<'_> {
        SgbSource {
            command: self.sgb.command,
            bits: self.sgb.bits,
            current_bits: self.sgb.current_bits,
            render_mode: self.sgb.render_mode,
            buffer_index: self.sgb.buffer_index,
            controllers: self.sgb.controllers,
            current_controller: self.sgb.current_controller,
            increment: self.sgb.increment,
            packet: &self.sgb.packet,
            in_progress_packet: &self.sgb.in_progress,
            char_ram: self.sgb.char_ram.as_deref(),
            map_ram: self.sgb.map_ram.as_deref(),
            pal_ram: self.sgb.pal_ram.as_deref(),
            atf_ram: self.sgb.atf_ram.as_deref(),
            attributes: self.sgb.attributes.as_deref(),
        }
    }

    fn serialize_memory(&self, state: &mut Savestate) {
        let seed = self.seed(0);
        fill_slice(state.segment_mut(Segment::Memory), seed);
        fill_slice(state.segment_mut(Segment::Hram), seed.wrapping_add(1));
        fill_slice(state.segment_mut(Segment::Wram), seed.wrapping_add(2));
        fill_slice(
            state.segment_mut(Segment::MbcRegisters),
            seed.wrapping_add(3),
        );
        state.set_cart_bus_pc(u16::from(seed) | 0x0101);
        state.set_memory_dma_dest(0);
        state.set_memory_dma_remaining(0);
    }

    fn serialize_io(&self, state: &mut Savestate) {
        let seed = self.seed(1);
        fill_slice(state.segment_mut(Segment::Io), seed);
        state.set_io(GB_REG_BANK, 0);
        state.set_ie(seed ^ 0x5A);
    }

    fn serialize_video(&self, state: &mut Savestate) {
        let seed = self.seed(2);
        fill_slice(state.segment_mut(Segment::Video), seed);
        fill_slice(state.segment_mut(Segment::Oam), seed.wrapping_add(1));
        fill_slice(state.segment_mut(Segment::Vram), seed.wrapping_add(2));
        state.set_video_x(0);
        state.set_video_ly(0);
        state.set_video_flags(gb_serialize::VideoFlags::new(0));
        state.set_video_bcp_index(u16::from(seed & 0x3F));
        state.set_video_ocp_index(u16::from((seed >> 1) & 0x3F));
    }

    fn serialize_timer(&self, state: &mut Savestate) {
        fill_slice(state.segment_mut(Segment::Timer), self.seed(3));
    }

    fn serialize_audio(&self, state: &mut Savestate) {
        let seed = self.seed(4);
        fill_slice(state.segment_mut(Segment::Audio), seed);
        fill_slice(state.segment_mut(Segment::Audio2), seed.wrapping_add(1));
    }
}

impl RestoreTarget for TestHost {
    fn clear_timing(&mut self) {
        self.timing_clears += 1;
    }

    fn set_master_cycles(&mut self, value: u32) {
        self.master_cycles = value;
    }

    fn set_global_cycles(&mut self, value: u64) {
        self.global_cycles = value;
    }

    fn set_cpu_registers(&mut self, cpu: &CpuState) {
        self.cpu.a = cpu.a;
        self.cpu.f = cpu.f;
        self.cpu.b = cpu.b;
        self.cpu.c = cpu.c;
        self.cpu.d = cpu.d;
        self.cpu.e = cpu.e;
        self.cpu.h = cpu.h;
        self.cpu.l = cpu.l;
        self.cpu.sp = cpu.sp;
        self.cpu.pc = cpu.pc;
    }

    fn set_cpu_index(&mut self, value: u16) {
        self.cpu.index = value;
    }

    fn set_cpu_bus(&mut self, value: u8) {
        self.cpu.bus = value;
    }

    fn set_cpu_execution_state(&mut self, value: u8) {
        self.cpu.execution_state = value;
    }

    fn apply_cpu_flags(&mut self, flags: CpuFlags) {
        self.condition = flags.condition();
        self.irq_pending = flags.irq_pending();
        self.double_speed = flags.double_speed();
        self.t_multiplier = 2 - flag(flags.double_speed());
        self.halted = flags.halted();
        self.cpu_blocked = flags.blocked();
    }

    fn set_cpu_cycles(&mut self, value: i32) {
        self.cpu.cycles = value;
    }

    fn set_cpu_next_event(&mut self, value: i32) {
        self.cpu.next_event = value;
    }

    fn clear_timing_root(&mut self) {}

    fn schedule_ei_pending(&mut self, delay: u32) {
        self.ei_scheduled = true;
        self.ei_when = delay.wrapping_add(self.current_time.cast_unsigned());
    }

    fn set_ei_pending_delay(&mut self, delay: u32) {
        self.ei_scheduled = false;
        self.ei_when = delay.wrapping_add(self.current_time.cast_unsigned());
    }

    fn set_model(&mut self, model: u8) {
        self.model = model;
    }

    fn set_audio_style(&mut self, style: AudioStyle) {
        self.audio_style = match style {
            AudioStyle::Dmg => 0,
            AudioStyle::Cgb => 1,
        };
    }

    fn clear_sgb_model_bit(&mut self) {
        self.model &= !MODEL_SGB;
    }

    fn unmap_bios(&mut self) {
        self.bios_mapped = false;
        self.unmap_calls += 1;
    }

    fn deserialize_memory(&mut self, state: &Savestate) {
        let cart_bus_pc = state.cart_bus_pc().to_le_bytes();
        let hash = checksum(&[
            state.segment(Segment::Memory),
            &cart_bus_pc,
            state.segment(Segment::Hram),
            state.segment(Segment::Wram),
            state.segment(Segment::MbcRegisters),
        ]);
        record(
            &mut self.deserialize_log,
            &mut self.deserialize_values,
            CALL_MEMORY,
            hash,
        );
    }

    fn deserialize_video(&mut self, state: &Savestate) {
        let hash = checksum(&[
            state.segment(Segment::Video),
            state.segment(Segment::Oam),
            state.segment(Segment::Vram),
        ]);
        record(
            &mut self.deserialize_log,
            &mut self.deserialize_values,
            CALL_VIDEO,
            hash,
        );
    }

    fn deserialize_io(&mut self, state: &Savestate) {
        let hash = checksum(&[state.segment(Segment::Io), &[state.ie()]]);
        self.io.copy_from_slice(state.segment(Segment::Io));
        self.ie = state.ie();
        record(
            &mut self.deserialize_log,
            &mut self.deserialize_values,
            CALL_IO,
            hash,
        );
    }

    fn deserialize_timer(&mut self, state: &Savestate) {
        let hash = checksum(&[state.segment(Segment::Timer)]);
        record(
            &mut self.deserialize_log,
            &mut self.deserialize_values,
            CALL_TIMER,
            hash,
        );
    }

    fn deserialize_audio(&mut self, state: &Savestate) {
        let hash = checksum(&[
            state.segment(Segment::Audio),
            state.segment(Segment::Audio2),
        ]);
        record(
            &mut self.deserialize_log,
            &mut self.deserialize_values,
            CALL_AUDIO,
            hash,
        );
    }

    fn map_bios(&mut self) {
        self.bios_mapped = true;
        self.map_calls += 1;
    }

    fn set_active_region(&mut self, pc: u16) {
        self.active_region_pc = pc;
        self.active_region_calls += 1;
    }

    fn interrupt_timing(&mut self) {
        self.timing_interrupts += 1;
    }

    fn set_sgb_command(&mut self, value: u8) {
        self.sgb.command = value;
    }

    fn set_sgb_bits(&mut self, value: u8) {
        self.sgb.bits = value;
    }

    fn set_sgb_current_bits(&mut self, value: u8) {
        self.sgb.current_bits = value;
    }

    fn set_sgb_render_mode(&mut self, value: u8) {
        self.sgb.render_mode = value;
    }

    fn set_sgb_buffer_index(&mut self, value: u8) {
        self.sgb.buffer_index = value;
    }

    fn set_sgb_controllers(&mut self, value: u8) {
        self.sgb.controllers = value;
    }

    fn set_sgb_current_controller(&mut self, value: u8) {
        self.sgb.current_controller = value;
    }

    fn set_sgb_increment(&mut self, value: bool) {
        self.sgb.increment = value;
    }

    fn set_sgb_packet(&mut self, packet: &[u8; 128]) {
        self.sgb.packet = *packet;
    }

    fn set_sgb_in_progress_packet(&mut self, packet: &[u8; 16]) {
        self.sgb.in_progress = *packet;
    }

    fn sgb_char_ram(&mut self) -> &mut [u8; 0x2000] {
        self.sgb
            .char_ram
            .get_or_insert_with(|| Box::new([0; 0x2000]))
    }

    fn sgb_map_ram(&mut self) -> &mut [u8; 0x1000] {
        self.sgb
            .map_ram
            .get_or_insert_with(|| Box::new([0; 0x1000]))
    }

    fn sgb_pal_ram(&mut self) -> &mut [u8; 0x1000] {
        self.sgb
            .pal_ram
            .get_or_insert_with(|| Box::new([0; 0x1000]))
    }

    fn sgb_atf_ram(&mut self) -> &mut [u8; 0x1000] {
        self.sgb
            .atf_ram
            .get_or_insert_with(|| Box::new([0; 0x1000]))
    }

    fn sgb_attributes(&mut self) -> &mut [u8; SGB_ATTRIBUTE_BUFFER_SIZE] {
        self.sgb
            .attributes
            .get_or_insert_with(|| Box::new([0; SGB_ATTRIBUTE_BUFFER_SIZE]))
    }

    fn video_write_sgb_packet(&mut self, packet: &[u8; 16]) {
        self.sgb_write_calls += 1;
        if self.sgb_write_calls == 1 {
            self.sgb_write_packet = *packet;
        }
    }
}

fn assert_host_matches_view(host: &TestHost, view: &OracleView) {
    assert_eq!(host.timing_clears, view.timing_clears);
    assert_eq!(host.timing_interrupts, view.timing_interrupts);
    assert_eq!(flag(host.ei_scheduled), view.ei_scheduled);
    assert_eq!(host.ei_when, view.ei_when);
    assert_eq!(
        host.serialize_log.as_slice(),
        &view.serialize_calls[..view.serialize_count as usize]
    );
    assert_eq!(
        host.deserialize_log.as_slice(),
        &view.deserialize_calls[..view.deserialize_count as usize]
    );
    assert_eq!(host.deserialize_values, view.deserialize_values);

    assert_eq!(host.master_cycles, view.master_cycles);
    assert_eq!(host.global_cycles, view.global_cycles);
    assert_eq!(i32::from(host.model), view.model);
    assert_eq!(host.audio_style, view.audio_style);
    assert_eq!(flag(host.bios_mapped), view.bios_mapped);
    assert_eq!(host.unmap_calls, view.unmap_calls);
    assert_eq!(host.map_calls, view.map_calls);

    assert_eq!(
        [
            host.cpu.a, host.cpu.f, host.cpu.b, host.cpu.c, host.cpu.d, host.cpu.e, host.cpu.h,
            host.cpu.l
        ],
        view.regs
    );
    assert_eq!(host.cpu.sp, view.sp);
    assert_eq!(host.cpu.pc, view.pc);
    assert_eq!(host.cpu.index, view.index);
    assert_eq!(host.cpu.cycles, view.cycles);
    assert_eq!(host.cpu.next_event, view.next_event);
    assert_eq!(host.cpu.bus, view.bus);
    assert_eq!(host.cpu.execution_state, view.execution_state);
    assert_eq!(flag(host.condition), view.condition);
    assert_eq!(flag(host.irq_pending), view.irq_pending);
    assert_eq!(flag(host.halted), view.halted);
    assert_eq!(flag(host.double_speed), view.double_speed);
    assert_eq!(flag(host.cpu_blocked), view.cpu_blocked);
    assert_eq!(host.t_multiplier, view.t_multiplier);

    assert_eq!(i32::from(host.active_region_pc), view.active_region_pc);
    assert_eq!(host.active_region_calls, view.active_region_calls);

    assert_eq!(host.sgb.command, view.sgb_command);
    assert_eq!(host.sgb.bits, view.sgb_bits);
    assert_eq!(i32::from(host.sgb.current_bits), view.sgb_current_bits);
    assert_eq!(i32::from(host.sgb.render_mode), view.sgb_render_mode);
    assert_eq!(i32::from(host.sgb.buffer_index), view.sgb_buffer_index);
    assert_eq!(i32::from(host.sgb.controllers), view.sgb_controllers);
    assert_eq!(
        i32::from(host.sgb.current_controller),
        view.sgb_current_controller
    );
    assert_eq!(flag(host.sgb.increment), view.sgb_increment);
    assert_eq!(host.sgb.packet, view.sgb_packet);
    assert_eq!(host.sgb.in_progress, view.sgb_in_progress);

    assert_eq!(flag(host.sgb.char_ram.is_some()), view.sgb_have_char);
    assert_eq!(flag(host.sgb.map_ram.is_some()), view.sgb_have_map);
    assert_eq!(flag(host.sgb.pal_ram.is_some()), view.sgb_have_pal);
    assert_eq!(flag(host.sgb.atf_ram.is_some()), view.sgb_have_atf);
    assert_eq!(flag(host.sgb.attributes.is_some()), view.sgb_have_attr);
    if let Some(ram) = &host.sgb.char_ram {
        assert_eq!(ram.as_slice(), view.sgb_char.as_slice());
    }
    if let Some(ram) = &host.sgb.map_ram {
        assert_eq!(ram.as_slice(), view.sgb_map.as_slice());
    }
    if let Some(ram) = &host.sgb.pal_ram {
        assert_eq!(ram.as_slice(), view.sgb_pal.as_slice());
    }
    if let Some(ram) = &host.sgb.atf_ram {
        assert_eq!(ram.as_slice(), view.sgb_atf.as_slice());
    }
    if let Some(attributes) = &host.sgb.attributes {
        assert_eq!(&attributes[..90], view.sgb_attr);
    }

    assert_eq!(host.sgb_write_calls, view.sgb_write_calls);
    assert_eq!(host.sgb_write_packet, view.sgb_write_packet);
}

fn rust_serialize(host: &TestHost) -> Savestate {
    let mut state = Savestate::from_bytes(&[0xA5; STATE_SIZE]);
    serialize(host, &mut state);
    state
}

#[test]
fn layout_matches_c() {
    let mut layout = OracleLayout::default();
    unsafe { oracle_layout(&mut layout) };
    assert_eq!(unsafe { oracle_savestate_magic() }, SAVESTATE_MAGIC);
    assert_eq!(unsafe { oracle_savestate_version() }, SAVESTATE_VERSION);
    assert_eq!(unsafe { oracle_state_size() }, STATE_SIZE);
    assert_eq!(layout.size, STATE_SIZE);
    assert_eq!(layout.version_magic, offsets::VERSION_MAGIC);
    assert_eq!(layout.rom_crc32, offsets::ROM_CRC32);
    assert_eq!(layout.model, offsets::MODEL);
    assert_eq!(layout.master_cycles, offsets::MASTER_CYCLES);
    assert_eq!(layout.title, offsets::TITLE);
    assert_eq!(layout.cpu_a, offsets::CPU_A);
    assert_eq!(layout.cpu_sp, offsets::CPU_SP);
    assert_eq!(layout.cpu_pc, offsets::CPU_PC);
    assert_eq!(layout.cpu_cycles, offsets::CPU_CYCLES);
    assert_eq!(layout.cpu_next_event, offsets::CPU_NEXT_EVENT);
    assert_eq!(layout.cpu_index, offsets::CPU_INDEX);
    assert_eq!(layout.cpu_bus, offsets::CPU_BUS);
    assert_eq!(layout.cpu_execution_state, offsets::CPU_EXECUTION_STATE);
    assert_eq!(layout.cpu_ei_pending, offsets::CPU_EI_PENDING);
    assert_eq!(layout.cpu_flags, offsets::CPU_FLAGS);
    assert_eq!(layout.audio, offsets::AUDIO);
    assert_eq!(layout.video, offsets::VIDEO);
    assert_eq!(layout.video_x, offsets::VIDEO_X);
    assert_eq!(layout.video_ly, offsets::VIDEO_LY);
    assert_eq!(layout.video_flags, offsets::VIDEO_FLAGS);
    assert_eq!(layout.video_bcp_index, offsets::VIDEO_BCP_INDEX);
    assert_eq!(layout.video_ocp_index, offsets::VIDEO_OCP_INDEX);
    assert_eq!(layout.timer, offsets::TIMER);
    assert_eq!(layout.memory, offsets::MEMORY);
    assert_eq!(layout.memory_dma_dest, offsets::MEMORY_DMA_DEST);
    assert_eq!(layout.memory_dma_remaining, offsets::MEMORY_DMA_REMAINING);
    assert_eq!(layout.global_cycles, offsets::GLOBAL_CYCLES);
    assert_eq!(layout.cart_bus_pc, offsets::CART_BUS_PC);
    assert_eq!(layout.reserved, offsets::RESERVED);
    assert_eq!(layout.audio2, offsets::AUDIO2);
    assert_eq!(layout.oam, offsets::OAM);
    assert_eq!(layout.io, offsets::IO);
    assert_eq!(layout.hram, offsets::HRAM);
    assert_eq!(layout.ie, offsets::IE);
    assert_eq!(layout.vram, offsets::VRAM);
    assert_eq!(layout.wram, offsets::WRAM);
    assert_eq!(layout.reserved2, offsets::RESERVED2);
    assert_eq!(layout.mbc_registers, offsets::MBC_REGISTERS);
    assert_eq!(layout.sgb, offsets::SGB);
    assert_eq!(layout.sgb_attributes, offsets::SGB_ATTRIBUTES);
    assert_eq!(layout.sgb_command, offsets::SGB_COMMAND);
    assert_eq!(layout.sgb_bits, offsets::SGB_BITS);
    assert_eq!(layout.sgb_flags, offsets::SGB_FLAGS);
    assert_eq!(
        layout.sgb_in_progress_packet,
        offsets::SGB_IN_PROGRESS_PACKET
    );
    assert_eq!(layout.sgb_packet, offsets::SGB_PACKET);
    assert_eq!(layout.sgb_char_ram, offsets::SGB_CHAR_RAM);
    assert_eq!(layout.sgb_map_ram, offsets::SGB_MAP_RAM);
    assert_eq!(layout.sgb_pal_ram, offsets::SGB_PAL_RAM);
    assert_eq!(layout.sgb_atf_ram, offsets::SGB_ATF_RAM);
}

#[test]
fn serialize_matches_c_for_random_states() {
    let oracle = Oracle::new();
    for seed in 0..240 {
        let host = TestHost::random(seed);
        let c_bytes = oracle.serialize(&host);
        let rust_state = rust_serialize(&host);
        assert_eq!(rust_state.as_bytes(), c_bytes.as_slice(), "seed {seed}");
    }
}

#[test]
fn deserialize_matches_c_and_round_trips() {
    let oracle = Oracle::new();
    for seed in 0..160 {
        let host = TestHost::random(seed);
        let bytes = oracle.serialize(&host);
        let state = Savestate::from_slice(&bytes).unwrap();

        let mut rust_host = host.clone();
        rust_host.reset_observations();
        let rust_ok = deserialize(&mut rust_host, &state).is_ok();
        let (c_ok, view) = oracle.deserialize(&host, &bytes);
        assert_eq!(rust_ok, c_ok, "seed {seed}");
        assert_host_matches_view(&rust_host, &view);

        if rust_ok {
            let c_round = oracle.serialize_current();
            assert_eq!(rust_serialize(&rust_host).as_bytes(), c_round.as_slice());

            let mut restored = rust_host.clone();
            restored.reset_observations();
            let state2 = rust_serialize(&rust_host);
            assert!(deserialize(&mut restored, &state2).is_ok());
            assert_eq!(rust_serialize(&restored).as_bytes(), state2.as_bytes());
        }
    }
}

#[test]
fn version_edges_match_c() {
    let oracle = Oracle::new();
    let host = TestHost::random(7);
    let bytes = oracle.serialize(&host);

    let versions = [
        SAVESTATE_MAGIC - 1,
        SAVESTATE_MAGIC,
        SAVESTATE_MAGIC + 1,
        SAVESTATE_MAGIC + 2,
        SAVESTATE_MAGIC + SAVESTATE_VERSION,
        SAVESTATE_MAGIC + SAVESTATE_VERSION + 1,
    ];
    for version in versions {
        let mut state = Savestate::from_slice(&bytes).unwrap();
        state.set_version_magic(version);
        let mut rust_host = host.clone();
        rust_host.reset_observations();
        let rust_ok = deserialize(&mut rust_host, &state).is_ok();
        let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
        assert_eq!(rust_ok, c_ok, "version {version:#010X}");
        assert_host_matches_view(&rust_host, &view);
        if rust_ok && version < SAVESTATE_MAGIC + 2 {
            assert_eq!(rust_host.model & MODEL_SGB, 0, "version {version:#010X}");
            assert_eq!(rust_host.sgb_write_calls, 0, "version {version:#010X}");
        }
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

fn assert_matches_c(host: &TestHost, mutate: impl FnOnce(&mut Savestate)) -> (bool, TestHost) {
    let oracle = Oracle::new();
    let bytes = oracle.serialize(host);
    let mut state = Savestate::from_slice(&bytes).unwrap();
    mutate(&mut state);

    let before = host.clone();
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    let rust_ok = deserialize(&mut rust_host, &state).is_ok();
    let (c_ok, view) = oracle.deserialize(host, state.as_bytes());
    assert_eq!(rust_ok, c_ok);
    assert_host_matches_view(&rust_host, &view);
    if !rust_ok {
        assert_eq!(rust_host.master_cycles, before.master_cycles);
        assert_eq!(rust_host.global_cycles, before.global_cycles);
        assert_eq!(rust_host.cpu, before.cpu);
        assert_eq!(rust_host.timing_clears, 0);
        assert_eq!(rust_host.unmap_calls, 0);
        assert!(rust_host.deserialize_log.is_empty());
        assert_eq!(rust_host.sgb_write_calls, 0);
    }
    (rust_ok, rust_host)
}

#[test]
fn rejects_corrupt_states_like_c() {
    let host = TestHost::random(21).with_rom();
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_version_magic(SAVESTATE_MAGIC + SAVESTATE_VERSION + 1);
        })
        .0
    );
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_version_magic(SAVESTATE_MAGIC - 1);
        })
        .0
    );
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_title(&[0xEE; 16]);
        })
        .0
    );
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_cpu(&CpuState {
                cycles: -1,
                ..state.cpu()
            });
        })
        .0
    );
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_cpu(&CpuState {
                execution_state: 0,
                ..state.cpu()
            });
        })
        .0
    );
    assert!(
        !assert_matches_c(&host, |state| {
            state.set_cpu(&CpuState {
                cycles: 0x40_0000,
                ..state.cpu()
            });
        })
        .0
    );

    for (x, expected) in [(-8, false), (-7, true), (160, true), (161, false)] {
        let (ok, _) = assert_matches_c(&host, |state| state.set_video_x(x));
        assert_eq!(ok, expected, "x = {x}");
    }
    for (ly, mode, expected) in [
        (-1, 0, false),
        (0, 0, true),
        (143, 0, true),
        (144, 0, false),
        (144, 1, true),
        (154, 1, true),
        (154, 0, false),
        (155, 0, false),
    ] {
        let (ok, _) = assert_matches_c(&host, |state| {
            state.set_video_ly(ly);
            state.set_video_flags(gb_serialize::VideoFlags::new(mode << 2));
        });
        assert_eq!(ok, expected, "ly = {ly}, mode = {mode}");
    }
    for (dest, remaining, expected) in [
        (0xA0, 0, true),
        (0x9F, 1, true),
        (0xA0, 1, false),
        (0xFF, 1, false),
    ] {
        let (ok, _) = assert_matches_c(&host, |state| {
            state.set_memory_dma_dest(dest);
            state.set_memory_dma_remaining(remaining);
        });
        assert_eq!(ok, expected, "dest = {dest:#X}, remaining = {remaining}");
    }

    // Out-of-range palette indices are only warnings in the C original.
    assert!(
        assert_matches_c(&host, |state| {
            state.set_video_bcp_index(0x40);
            state.set_video_ocp_index(0x40);
        })
        .0
    );
    // A differing ROM CRC32 is only a warning.
    assert!(
        assert_matches_c(&host, |state| {
            state.set_rom_crc32(state.rom_crc32() ^ 1);
        })
        .0
    );
}

#[test]
fn bios_checks_match_c() {
    let mut host = TestHost::random(31).with_rom();
    host.bios_present = true;
    let (ok, restored) = assert_matches_c(&host, |state| state.set_io(GB_REG_BANK, 0xFF));
    assert!(ok);
    assert_eq!(restored.unmap_calls, 1);
    assert_eq!(restored.map_calls, 1);
    assert!(restored.bios_mapped);

    host.bios_present = false;
    let (ok, restored) = assert_matches_c(&host, |state| state.set_io(GB_REG_BANK, 0xFF));
    assert!(!ok);
    assert_eq!(restored.unmap_calls, 0);

    // A model mismatch with a BIOS-resident state is fatal too.
    host.bios_present = true;
    host.model = 0x40;
    let (ok, _) = assert_matches_c(&host, |state| {
        state.set_io(GB_REG_BANK, 0xFF);
        state.set_model(0x80);
    });
    assert!(!ok);
}

#[test]
fn legacy_title_and_sgb_branches_match_c() {
    let mut host = TestHost::random(41).with_rom();
    host.title_buggy = Some([0x77; 16]);
    let oracle = Oracle::new();
    let bytes = oracle.serialize(&host);

    // Version 2 states are allowed to match the mistakenly-read header window.
    let mut state = Savestate::from_slice(&bytes).unwrap();
    state.set_version_magic(SAVESTATE_MAGIC + 2);
    state.set_title(&[0x77; 16]);
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    let rust_ok = deserialize(&mut rust_host, &state).is_ok();
    let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
    assert!(rust_ok && c_ok);
    assert_host_matches_view(&rust_host, &view);

    // Version 3 compares the real title window and rejects the same state.
    let mut state = Savestate::from_slice(&bytes).unwrap();
    state.set_version_magic(SAVESTATE_MAGIC + SAVESTATE_VERSION);
    state.set_title(&[0x77; 16]);
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    let rust_ok = deserialize(&mut rust_host, &state).is_ok();
    let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
    assert!(!rust_ok && !c_ok);
    assert_host_matches_view(&rust_host, &view);

    // Version 1 states never restore the SGB block, even for an SGB model.
    host.model = 0x20;
    let oracle = Oracle::new();
    let bytes = oracle.serialize(&host);
    let mut state = Savestate::from_slice(&bytes).unwrap();
    state.set_version_magic(SAVESTATE_MAGIC + 1);
    let mut rust_host = host.clone();
    rust_host.reset_observations();
    assert!(deserialize(&mut rust_host, &state).is_ok());
    let (c_ok, view) = oracle.deserialize(&host, state.as_bytes());
    assert!(c_ok);
    assert_eq!(rust_host.model & MODEL_SGB, 0);
    assert_eq!(rust_host.sgb_write_calls, 0);
    assert_host_matches_view(&rust_host, &view);
}

impl TestHost {
    fn with_rom(mut self) -> Self {
        if self.title.is_none() {
            self.title = Some([0; 16]);
            self.title_buggy = Some([0; 16]);
        }
        self
    }
}
