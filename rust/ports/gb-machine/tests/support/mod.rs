//! FFI harness for the C machine oracle.

#![allow(non_camel_case_types)]
// Each test binary links this harness; not every one uses every oracle entry point.
#![allow(dead_code)]

use std::ffi::c_void;
use std::fmt;

use gb_machine::{GbMachine, GbSystem};

pub const WRAM_SIZE: usize = 0x8000;
pub const VRAM_SIZE: usize = 0x4000;
pub const OAM_SIZE: usize = 0xA0;
pub const IO_SIZE: usize = 0x80;
pub const HRAM_SIZE: usize = 0x7F;
pub const SRAM_SIZE: usize = 0x20000;

#[repr(C)]
#[derive(Clone, PartialEq, Eq)]
pub struct OracleState {
    pub a: u8,
    pub f: u8,
    pub b: u8,
    pub c: u8,
    pub d: u8,
    pub e: u8,
    pub h: u8,
    pub l: u8,
    pub sp: u16,
    pub pc: u16,
    pub cycles: i32,
    pub next_event: i32,
    pub execution_state: u8,
    pub t_multiplier: i32,
    pub halted: u8,
    pub irq_pending: u8,

    pub model: u32,
    pub double_speed: u32,
    pub ie: u8,
    pub ime: u8,

    pub io: [u8; IO_SIZE],
    pub hram: [u8; HRAM_SIZE],
    pub wram: [u8; WRAM_SIZE],
    pub vram: [u8; VRAM_SIZE],
    pub oam: [u8; OAM_SIZE],
    pub sram: [u8; SRAM_SIZE],
    pub sram_size: u32,

    pub mbc_type: i32,
    pub current_bank: i32,
    pub rom_size: i32,

    pub timer_internal_div: u32,
    pub timer_next_div: i32,
    pub tima_period: i32,
    pub timer_update_when: i32,
    pub timer_irq_when: i32,
    pub timer_update_scheduled: u8,
    pub timer_irq_scheduled: u8,

    pub video_ly: i32,
    pub video_x: i32,
    pub video_mode: i32,
    pub video_stat: i32,
    pub frame_counter: u32,
    pub video_mode_when: i32,
    pub video_frame_when: i32,
    pub video_mode_scheduled: u8,
    pub video_frame_scheduled: u8,
    pub video_palette: [u16; 64],

    pub audio_enable: u8,
    pub audio_frame: i32,
    pub audio_sample_when: i32,
    pub audio_sample_scheduled: u8,

    pub sio_period: i32,
    pub sio_remaining_bits: i32,
    pub sio_next_event: i32,
    pub sio_when: i32,
    pub sio_scheduled: u8,

    pub master_cycles: i32,
}

fn hash_bytes(data: &[u8]) -> u32 {
    let mut hash = 0x811C_9DC5u32;
    for &byte in data {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

impl fmt::Debug for OracleState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("State")
            .field("pc", &self.pc)
            .field("sp", &self.sp)
            .field("af", &((u16::from(self.a) << 8) | u16::from(self.f)))
            .field("bc", &((u16::from(self.b) << 8) | u16::from(self.c)))
            .field("de", &((u16::from(self.d) << 8) | u16::from(self.e)))
            .field("hl", &((u16::from(self.h) << 8) | u16::from(self.l)))
            .field("cycles", &self.cycles)
            .field("next_event", &self.next_event)
            .field("execution_state", &self.execution_state)
            .field("t_multiplier", &self.t_multiplier)
            .field("halted", &self.halted)
            .field("irq_pending", &self.irq_pending)
            .field("model", &self.model)
            .field("double_speed", &self.double_speed)
            .field("ie", &self.ie)
            .field("ime", &self.ime)
            .field("io_hash", &hash_bytes(&self.io))
            .field("hram_hash", &hash_bytes(&self.hram))
            .field("wram_hash", &hash_bytes(&self.wram))
            .field("vram_hash", &hash_bytes(&self.vram))
            .field("oam_hash", &hash_bytes(&self.oam))
            .field(
                "sram_hash",
                &hash_bytes(&self.sram[..self.sram_size as usize]),
            )
            .field("sram_size", &self.sram_size)
            .field("mbc_type", &self.mbc_type)
            .field("current_bank", &self.current_bank)
            .field("rom_size", &self.rom_size)
            .field("timer_internal_div", &self.timer_internal_div)
            .field("timer_next_div", &self.timer_next_div)
            .field("tima_period", &self.tima_period)
            .field(
                "timer_update",
                &(self.timer_update_when, self.timer_update_scheduled),
            )
            .field(
                "timer_irq",
                &(self.timer_irq_when, self.timer_irq_scheduled),
            )
            .field("video_ly", &self.video_ly)
            .field("video_x", &self.video_x)
            .field("video_mode", &self.video_mode)
            .field("video_stat", &self.video_stat)
            .field("frame_counter", &self.frame_counter)
            .field(
                "video_mode_ev",
                &(self.video_mode_when, self.video_mode_scheduled),
            )
            .field(
                "video_frame_ev",
                &(self.video_frame_when, self.video_frame_scheduled),
            )
            .field("audio_enable", &self.audio_enable)
            .field("audio_frame", &self.audio_frame)
            .field(
                "palette_hash",
                &hash_bytes(unsafe {
                    std::slice::from_raw_parts(
                        self.video_palette.as_ptr().cast::<u8>(),
                        std::mem::size_of_val(&self.video_palette),
                    )
                }),
            )
            .field(
                "audio_sample",
                &(self.audio_sample_when, self.audio_sample_scheduled),
            )
            .field(
                "sio",
                &(
                    self.sio_period,
                    self.sio_remaining_bits,
                    self.sio_when,
                    self.sio_scheduled,
                ),
            )
            .field("master_cycles", &self.master_cycles)
            .finish()
    }
}

unsafe extern "C" {
    fn oracle_create(model: u32) -> *mut c_void;
    fn oracle_destroy(oracle: *mut c_void);
    fn oracle_load_rom(oracle: *mut c_void, data: *const u8, size: usize) -> i32;
    fn oracle_load_bios(oracle: *mut c_void, data: *const u8, size: usize) -> i32;
    fn oracle_set_keys(oracle: *mut c_void, keys: u8);
    fn oracle_reset(oracle: *mut c_void);
    fn oracle_run_frame(oracle: *mut c_void);
    fn oracle_step(oracle: *mut c_void);
    fn oracle_frame_counter(oracle: *const c_void) -> u32;
    fn oracle_current_time(oracle: *const c_void) -> i32;
    fn oracle_frame_started(oracle: *const c_void) -> u32;
    fn oracle_frame_ended(oracle: *const c_void) -> u32;
    fn oracle_post_frames(oracle: *const c_void) -> u32;
    fn oracle_keys_read(oracle: *const c_void) -> u32;
    fn oracle_state(oracle: *const c_void, out: *mut OracleState);
}

/// The C machine.
pub struct Oracle {
    raw: *mut c_void,
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_destroy(self.raw) };
    }
}

impl Oracle {
    /// `GBCreate` + `SM83Init`.
    #[must_use]
    pub fn new(model: u32) -> Self {
        Self {
            raw: unsafe { oracle_create(model) },
        }
    }

    pub fn load_rom(&mut self, rom: &[u8]) -> bool {
        unsafe { oracle_load_rom(self.raw, rom.as_ptr(), rom.len()) != 0 }
    }

    pub fn load_bios(&mut self, bios: &[u8]) -> bool {
        unsafe { oracle_load_bios(self.raw, bios.as_ptr(), bios.len()) != 0 }
    }

    pub fn set_keys(&mut self, keys: u8) {
        unsafe { oracle_set_keys(self.raw, keys) };
    }

    pub fn reset(&mut self) {
        unsafe { oracle_reset(self.raw) };
    }

    pub fn run_frame(&mut self) {
        unsafe { oracle_run_frame(self.raw) };
    }

    pub fn step(&mut self) {
        unsafe { oracle_step(self.raw) };
    }

    #[must_use]
    pub fn frame_counter(&self) -> u32 {
        unsafe { oracle_frame_counter(self.raw) }
    }

    #[must_use]
    pub fn current_time(&self) -> i32 {
        unsafe { oracle_current_time(self.raw) }
    }

    #[must_use]
    pub fn counters(&self) -> [u32; 5] {
        unsafe {
            [
                oracle_frame_started(self.raw),
                oracle_frame_ended(self.raw),
                oracle_post_frames(self.raw),
                oracle_keys_read(self.raw),
                0,
            ]
        }
    }

    #[must_use]
    pub fn state(&self) -> OracleState {
        let mut state = std::mem::MaybeUninit::<OracleState>::uninit();
        unsafe {
            oracle_state(self.raw, state.as_mut_ptr());
            state.assume_init()
        }
    }
}

/// Projects the Rust machine into the C snapshot layout.
#[must_use]
pub fn rust_state(machine: &GbMachine) -> OracleState {
    let state = machine.cpu.state;
    let mut out = {
        let system = machine.system();
        rust_state_of(&system)
    };
    out.a = state.regs.a;
    out.f = state.regs.f.packed();
    out.b = state.regs.b;
    out.c = state.regs.c;
    out.d = state.regs.d;
    out.e = state.regs.e;
    out.h = state.regs.h;
    out.l = state.regs.l;
    out.sp = state.regs.sp;
    out.pc = state.regs.pc;
    out.cycles = state.cycles;
    out.next_event = state.next_event;
    out.execution_state = state.execution_state.0;
    out.t_multiplier = state.t_multiplier;
    out.halted = u8::from(state.halted);
    out.irq_pending = u8::from(state.irq_pending);
    out
}

/// Projects a machine state into the C snapshot layout.
#[must_use]
pub fn rust_state_of(system: &GbSystem) -> OracleState {
    let cpu = system.cpu;
    let memory = system.memory();
    let mut out = OracleState {
        a: cpu.regs.a,
        f: cpu.regs.f.packed(),
        b: cpu.regs.b,
        c: cpu.regs.c,
        d: cpu.regs.d,
        e: cpu.regs.e,
        h: cpu.regs.h,
        l: cpu.regs.l,
        sp: cpu.regs.sp,
        pc: cpu.regs.pc,
        cycles: cpu.cycles,
        next_event: cpu.next_event,
        execution_state: cpu.execution_state.0,
        t_multiplier: cpu.t_multiplier,
        halted: u8::from(cpu.halted),
        irq_pending: u8::from(cpu.irq_pending),
        model: u32::from(system.model.0),
        double_speed: system.double_speed,
        ie: system.ie,
        ime: u8::from(system.ime),
        io: system.io,
        hram: memory.hram,
        wram: *memory.wram,
        vram: system.vram,
        oam: system.oam,
        sram: [0; SRAM_SIZE],
        sram_size: system.sram_size as u32,
        mbc_type: system.mbc.mbc_type as i32,
        current_bank: system.mbc.current_bank,
        rom_size: system.rom_size as i32,
        timer_internal_div: system.timer.internal_div,
        timer_next_div: system.timer.next_div,
        tima_period: system.timer.tima_period as i32,
        timer_update_when: if system.timer.update_scheduled() {
            system.timer.update_when()
        } else {
            0
        },
        timer_irq_when: if system.timer.irq_scheduled() {
            system.timer.irq_when()
        } else {
            0
        },
        timer_update_scheduled: u8::from(system.timer.update_scheduled()),
        timer_irq_scheduled: u8::from(system.timer.irq_scheduled()),
        video_ly: system.video.ly,
        video_x: system.video.x,
        video_mode: system.video.mode,
        video_stat: i32::from(system.video.stat),
        frame_counter: system.video.frame_counter,
        video_mode_when: if system.video.mode_scheduled() {
            system.video.mode_when()
        } else {
            0
        },
        video_frame_when: if system.video.frame_scheduled() {
            system.video.frame_when()
        } else {
            0
        },
        video_mode_scheduled: u8::from(system.video.mode_scheduled()),
        video_frame_scheduled: u8::from(system.video.frame_scheduled()),
        video_palette: system.video.palette,
        audio_enable: u8::from(system.audio.enable),
        audio_frame: system.audio.frame,
        audio_sample_when: system.audio_sample_when.unwrap_or(0),
        audio_sample_scheduled: u8::from(system.audio_sample_when.is_some()),
        sio_period: system.sio.period,
        sio_remaining_bits: system.sio.remaining_bits,
        sio_next_event: system.sio.next_event,
        sio_when: if system.sio.event_scheduled() {
            system.sio.event_when()
        } else {
            0
        },
        sio_scheduled: u8::from(system.sio.event_scheduled()),
        master_cycles: system.master_cycles,
    };
    let copy = (system.sram_size).min(SRAM_SIZE);
    out.sram[..copy].copy_from_slice(&system.sram[..copy]);
    out
}

/// A deterministic ROM: a program at 0x150 that pokes I/O and loops.
#[must_use]
pub fn test_rom(cgb: u8, sgb: u8, old_licensee: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    // Header.
    rom[0x100..0x104].copy_from_slice(&[0xC3, 0x50, 0x01, 0x00]);
    rom[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
    rom[0x134..0x13D].copy_from_slice(b"MACHINE  ");
    rom[0x13F] = 1;
    rom[0x143] = cgb;
    rom[0x146] = sgb;
    rom[0x147] = 0x00;
    rom[0x148] = 0x00;
    rom[0x149] = 0x00;
    rom[0x14B] = old_licensee;
    rom[0x14C] = 0x01;
    rom[0x14D] = 0x00;
    rom[0x14E] = 0x00;
    rom[0x14F] = 0x00;
    // Header checksum as mGBA reads it (unchecked, but keep a valid-looking value).
    let mut checksum = 0u8;
    for &byte in &rom[0x134..0x14D] {
        checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
    }
    rom[0x14D] = checksum;

    let program: &[u8] = &[
        0x3E, 0x91, // LD A, 0x91
        0xE0, 0x40, // LDH (LCDC), A
        0x3E, 0x77, // LD A, 0x77
        0xE0, 0x24, // LDH (NR50), A
        0x3E, 0x05, // LD A, 0x05
        0xE0, 0xFF, // LDH (IE), A
        0xFB, // EI
        0x06, 0x00, // LD B, 0
        0x3C, // INC A
        0xE0, 0x05, // LDH (TIMA), A
        0x05, // DEC B
        0x20, 0xFB, // JR NZ, -5
        0x18, 0xFE, // JR -2
    ];
    rom[0x150..0x150 + program.len()].copy_from_slice(program);
    rom
}
