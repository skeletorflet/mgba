//! Test host for the GBA BIOS port, plus the safe wrapper around the C oracle.
//!
//! The host implements the same fake GBA core as `tests/support/oracle.c`: a flat memory map
//! with the hardware region masks and width rules, a banked ARM register file, the SWI entry
//! sequence, and the video/audio reset targets. Every observable field lives in
//! [`OracleState`], which is also the C oracle's state struct, so comparisons are exact.

#![allow(dead_code)]

use std::ffi::c_void;

use gba_bios::{AccessSource, ExecutionMode, Gba, LogLevel};

pub const EWRAM_SIZE: usize = 0x40000;
pub const IWRAM_SIZE: usize = 0x08000;
pub const PALETTE_SIZE: usize = 0x00400;
pub const VRAM_SIZE: usize = 0x18000;
pub const OAM_SIZE: usize = 0x00400;
pub const WAVEDATA_SIZE: usize = 0x00020;
pub const BIOS_SIZE: usize = 0x04000;
pub const ROM_SIZE: usize = 0x40000;

pub const EWRAM_OFF: usize = 0;
pub const IWRAM_OFF: usize = EWRAM_OFF + EWRAM_SIZE;
pub const PALETTE_OFF: usize = IWRAM_OFF + IWRAM_SIZE;
pub const VRAM_OFF: usize = PALETTE_OFF + PALETTE_SIZE;
pub const OAM_OFF: usize = VRAM_OFF + VRAM_SIZE;
pub const WAVEDATA_OFF: usize = OAM_OFF + OAM_SIZE;
pub const BIOS_OFF: usize = WAVEDATA_OFF + WAVEDATA_SIZE;
pub const ROM_OFF: usize = BIOS_OFF + BIOS_SIZE;
pub const IMAGE_SIZE: usize = ROM_OFF + ROM_SIZE;

pub const VIDEO_REGISTER_MAX: usize = 16;
pub const LOG_MAX: usize = 64;

const MODE_USER: u8 = 0x10;
const MODE_FIQ: u8 = 0x11;
const MODE_IRQ: u8 = 0x12;
const MODE_SUPERVISOR: u8 = 0x13;
const MODE_ABORT: u8 = 0x17;
const MODE_UNDEFINED: u8 = 0x1B;
const MODE_SYSTEM: u8 = 0x1F;

const BANK_NONE: usize = 0;
const BANK_FIQ: usize = 1;
const BANK_IRQ: usize = 2;
const BANK_SUPERVISOR: usize = 3;
const BANK_ABORT: usize = 4;
const BANK_UNDEFINED: usize = 5;

/// Mirrors `struct OracleBiosState` in `tests/support/oracle.h`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OracleState {
    pub gprs: [u32; 16],
    pub cpsr: u32,
    pub spsr: u32,
    pub execution_mode: i32,
    pub privilege_mode: i32,
    pub halted: i32,
    pub cycles: i32,
    pub next_event: i32,
    pub banked_regs: [[i32; 7]; 6],
    pub banked_spsrs: [i32; 6],
    pub prefetch: [u32; 2],
    pub active_mask: u32,
    pub memory_active_region: i32,
    pub access_source: i32,
    pub active_seq32: u32,
    pub active_seq16: u32,
    pub active_nonseq32: u32,
    pub active_nonseq16: u32,
    pub bios_stall: u32,
    pub bios_prefetch: u32,
    pub full_bios: i32,
    pub vba_bug_compat: i32,
    pub io: [u16; 512],
    pub raise_swi_count: u32,
    pub stop_count: u32,
    pub print_flush_count: u32,
    pub read_cpsr_count: u32,
    pub video_reset_count: u32,
    pub video_register_count: u32,
    pub video_register_address: [u32; VIDEO_REGISTER_MAX],
    pub video_register_value: [u32; VIDEO_REGISTER_MAX],
    pub log_count: u32,
    pub log_levels: [u32; LOG_MAX],
}

impl Default for OracleState {
    fn default() -> Self {
        Self {
            gprs: [0; 16],
            cpsr: 0,
            spsr: 0,
            execution_mode: 0,
            privilege_mode: MODE_SUPERVISOR as i32,
            halted: 0,
            cycles: 0,
            next_event: 0,
            banked_regs: [[0; 7]; 6],
            banked_spsrs: [0; 6],
            prefetch: [0; 2],
            active_mask: 0,
            memory_active_region: -1,
            access_source: AccessSource::Unknown as i32,
            active_seq32: 0,
            active_seq16: 0,
            active_nonseq32: 0,
            active_nonseq16: 0,
            bios_stall: 0,
            bios_prefetch: 0,
            full_bios: 0,
            vba_bug_compat: 0,
            io: [0; 512],
            raise_swi_count: 0,
            stop_count: 0,
            print_flush_count: 0,
            read_cpsr_count: 0,
            video_reset_count: 0,
            video_register_count: 0,
            video_register_address: [0; VIDEO_REGISTER_MAX],
            video_register_value: [0; VIDEO_REGISTER_MAX],
            log_count: 0,
            log_levels: [0; LOG_MAX],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CpuRegion {
    Bios,
    Ewram,
    Iwram,
    Io,
    Palette,
    VramLo,
    VramHi,
    Oam,
    Rom,
    Dead,
}

/// The fake GBA core used to execute the Rust port.
#[derive(Clone)]
pub struct Host {
    pub state: OracleState,
    pub image: Vec<u8>,
    region: CpuRegion,
}

impl Host {
    pub fn new(state: OracleState, image: Vec<u8>) -> Self {
        let region = match state.memory_active_region {
            0 => CpuRegion::Bios,
            2 => CpuRegion::Ewram,
            3 => CpuRegion::Iwram,
            4 => CpuRegion::Io,
            5 => CpuRegion::Palette,
            6 => {
                if state.active_mask & 0x8000 != 0 {
                    CpuRegion::VramHi
                } else {
                    CpuRegion::VramLo
                }
            }
            7 => CpuRegion::Oam,
            8..=13 => CpuRegion::Rom,
            _ => CpuRegion::Dead,
        };
        Self {
            state,
            image,
            region,
        }
    }

    pub fn run_swi16(&mut self, immediate: i32) {
        let mut bios = gba_bios::Bios::new();
        bios.swi16(self, immediate);
    }

    pub fn run_swi32(&mut self, immediate: i32) {
        let mut bios = gba_bios::Bios::new();
        bios.swi32(self, immediate);
    }

    fn bank_of(mode: u8) -> usize {
        match mode {
            MODE_USER | MODE_SYSTEM => BANK_NONE,
            MODE_FIQ => BANK_FIQ,
            MODE_IRQ => BANK_IRQ,
            MODE_SUPERVISOR => BANK_SUPERVISOR,
            MODE_ABORT => BANK_ABORT,
            MODE_UNDEFINED => BANK_UNDEFINED,
            _ => BANK_NONE,
        }
    }

    fn set_priv(&mut self, mode: u8) {
        if mode as i32 == self.state.privilege_mode {
            return;
        }
        let new_bank = Self::bank_of(mode);
        let old_bank = Self::bank_of(self.state.privilege_mode as u8);
        if new_bank != old_bank {
            if mode == MODE_FIQ || self.state.privilege_mode as u8 == MODE_FIQ {
                let old_fiq = usize::from(old_bank == BANK_FIQ);
                let new_fiq = usize::from(new_bank == BANK_FIQ);
                for i in 0..5 {
                    self.state.banked_regs[old_fiq][2 + i] = self.state.gprs[8 + i] as i32;
                    self.state.gprs[8 + i] = self.state.banked_regs[new_fiq][2 + i] as u32;
                }
            }
            self.state.banked_regs[old_bank][0] = self.state.gprs[13] as i32;
            self.state.banked_regs[old_bank][1] = self.state.gprs[14] as i32;
            self.state.gprs[13] = self.state.banked_regs[new_bank][0] as u32;
            self.state.gprs[14] = self.state.banked_regs[new_bank][1] as u32;

            self.state.banked_spsrs[old_bank] = self.state.spsr as i32;
            self.state.spsr = self.state.banked_spsrs[new_bank] as u32;
        }
        self.state.privilege_mode = mode as i32;
    }

    fn set_exec_mode(&mut self, mode: ExecutionMode) {
        let raw = mode as i32;
        if raw == self.state.execution_mode {
            return;
        }
        self.state.execution_mode = raw;
        match mode {
            ExecutionMode::Arm => {
                self.state.cpsr &= !0x20;
                self.state.active_mask &= !2;
            }
            ExecutionMode::Thumb => {
                self.state.cpsr |= 0x20;
                self.state.active_mask |= 2;
            }
        }
        self.state.next_event = self.state.cycles;
    }

    fn current_exec_mode(&self) -> ExecutionMode {
        if self.state.execution_mode == 1 {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        }
    }

    fn set_cpu_active_region(&mut self, address: u32) {
        let new_region = (address >> 24) as i32;
        if new_region == self.state.memory_active_region {
            if self.state.cpsr & 0x20 != 0 {
                self.state.active_mask |= 2;
            } else {
                self.state.active_mask &= !3;
            }
            if new_region < 0x8 {
                return;
            }
        }
        if self.state.memory_active_region == 0 {
            self.state.bios_prefetch = self.state.prefetch[1];
        }
        self.state.memory_active_region = new_region;
        let (region, mask) = match address >> 24 {
            0 => {
                self.state.access_source = AccessSource::System as i32;
                (CpuRegion::Bios, BIOS_SIZE as u32 - 1)
            }
            2 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Ewram, EWRAM_SIZE as u32 - 1)
            }
            3 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Iwram, IWRAM_SIZE as u32 - 1)
            }
            4 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Io, 0x3FF)
            }
            5 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Palette, PALETTE_SIZE as u32 - 1)
            }
            6 => {
                self.state.access_source = AccessSource::Program as i32;
                if address & 0x10000 != 0 {
                    (CpuRegion::VramHi, 0x0000_7FFF)
                } else {
                    (CpuRegion::VramLo, 0x0000_FFFF)
                }
            }
            7 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Oam, OAM_SIZE as u32 - 1)
            }
            8..=13 => {
                self.state.access_source = AccessSource::Program as i32;
                (CpuRegion::Rom, ROM_SIZE as u32 - 1)
            }
            _ => {
                self.state.access_source = AccessSource::Unknown as i32;
                self.state.memory_active_region = -1;
                self.region = CpuRegion::Dead;
                self.state.active_mask = 0;
                return;
            }
        };
        self.region = region;
        self.state.active_seq32 = 0;
        self.state.active_seq16 = 0;
        self.state.active_nonseq32 = 0;
        self.state.active_nonseq16 = 0;
        if self.state.cpsr & 0x20 != 0 {
            self.state.active_mask = mask & !1;
        } else {
            self.state.active_mask = mask & !3;
        }
    }

    fn read_active32(&self, offset: u32) -> u32 {
        let offset = offset as usize;
        let bytes: &[u8] = match self.region {
            CpuRegion::Bios => &self.image[BIOS_OFF..BIOS_OFF + BIOS_SIZE],
            CpuRegion::Ewram => &self.image[EWRAM_OFF..EWRAM_OFF + EWRAM_SIZE],
            CpuRegion::Iwram => &self.image[IWRAM_OFF..IWRAM_OFF + IWRAM_SIZE],
            CpuRegion::Io => {
                let lo = self.state.io[(offset & !3) >> 1] as u32;
                let hi = self.state.io[((offset & !3) | 2) >> 1] as u32;
                return lo | (hi << 16);
            }
            CpuRegion::Palette => &self.image[PALETTE_OFF..PALETTE_OFF + PALETTE_SIZE],
            CpuRegion::VramLo => &self.image[VRAM_OFF..VRAM_OFF + VRAM_SIZE],
            CpuRegion::VramHi => &self.image[VRAM_OFF + 0x8000..VRAM_OFF + VRAM_SIZE],
            CpuRegion::Oam => &self.image[OAM_OFF..OAM_OFF + OAM_SIZE],
            CpuRegion::Rom => &self.image[ROM_OFF..ROM_OFF + ROM_SIZE],
            CpuRegion::Dead => return 0xDEAD_BEEF,
        };
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    fn write_pc_impl(&mut self) -> i32 {
        let pc = self.state.gprs[15] & 0xFFFF_FFFC;
        self.set_cpu_active_region(pc);
        let mask = self.state.active_mask;
        self.state.prefetch[0] = self.read_active32(pc & mask);
        self.state.prefetch[1] = self.read_active32(pc.wrapping_add(4) & mask);
        self.state.gprs[15] = pc.wrapping_add(4);
        2i32.wrapping_add(self.state.active_nonseq32 as i32)
            .wrapping_add(self.state.active_seq32 as i32)
    }

    fn raise_swi_impl(&mut self) {
        let cpsr = self.state.cpsr;
        let width = if self.state.execution_mode == ExecutionMode::Thumb as i32 {
            2u32
        } else {
            4u32
        };
        self.set_priv(MODE_SUPERVISOR);
        self.state.cpsr = (self.state.cpsr & !0x1F) | MODE_SUPERVISOR as u32;
        self.state.gprs[14] = self.state.gprs[15].wrapping_sub(width);
        self.state.gprs[15] = 0x08;
        self.set_exec_mode(ExecutionMode::Arm);
        let cycles = self.write_pc_impl();
        self.state.cycles = self.state.cycles.wrapping_add(cycles);
        self.state.spsr = cpsr;
        self.state.cpsr |= 0x80;
    }

    fn read_cpsr_impl(&mut self) {
        let mode = self.state.cpsr & 0x1F;
        self.set_exec_mode(if self.state.cpsr & 0x20 != 0 {
            ExecutionMode::Thumb
        } else {
            ExecutionMode::Arm
        });
        self.set_priv(mode as u8);
        self.state.read_cpsr_count = self.state.read_cpsr_count.wrapping_add(1);
    }

    fn store_multiple_db_impl(&mut self, address: u32, mask: u16) -> u32 {
        let popcount = mask.count_ones();
        let mut address = address.wrapping_sub((popcount << 2).wrapping_sub(4));
        address = address.wrapping_sub(4);
        let misalign = address & 0x3;
        let region = (address >> 24) as usize;
        let mut current = if region < 0xE {
            address & 0xFFFF_FFFC
        } else {
            address
        };
        for i in 0..16 {
            if mask & (1 << i) != 0 {
                self.store32_impl(current, self.state.gprs[i], None);
                current = current.wrapping_add(4);
            }
        }
        current = current.wrapping_add(4);
        current = current.wrapping_sub((popcount << 2).wrapping_add(4));
        current | misalign
    }

    fn charge_load(cycles: Option<&mut i32>) {
        if let Some(counter) = cycles {
            *counter += 2;
        }
    }

    fn charge_store(cycles: Option<&mut i32>) {
        if let Some(counter) = cycles {
            *counter += 1;
        }
    }

    fn load8_impl(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = match address >> 24 {
            0 => {
                if address < BIOS_SIZE as u32 {
                    if self.state.memory_active_region == 0 {
                        self.image[BIOS_OFF + address as usize] as u32
                    } else {
                        (self.state.bios_prefetch >> ((address & 3) * 8)) & 0xFF
                    }
                } else {
                    (0xDEAD_BEEFu32 >> ((address & 3) * 8)) & 0xFF
                }
            }
            2 => self.image[EWRAM_OFF + (address as usize & (EWRAM_SIZE - 1))] as u32,
            3 => self.image[IWRAM_OFF + (address as usize & (IWRAM_SIZE - 1))] as u32,
            4 => {
                let io = self.state.io[((address & 0x3FE) >> 1) as usize];
                ((io >> ((address & 1) * 8)) & 0xFF) as u32
            }
            5 => self.image[PALETTE_OFF + (address as usize & (PALETTE_SIZE - 1))] as u32,
            6 => {
                let offset = address & 0x1FFFF;
                let offset = if offset >= VRAM_SIZE as u32 {
                    offset & 0x17FFF
                } else {
                    offset
                };
                self.image[VRAM_OFF + offset as usize] as u32
            }
            7 => self.image[OAM_OFF + (address as usize & (OAM_SIZE - 1))] as u32,
            8..=13 => self.image[ROM_OFF + (address as usize & (ROM_SIZE - 1))] as u32,
            _ => 0,
        };
        Self::charge_load(cycles);
        value
    }

    fn load16_impl(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = match address >> 24 {
            0 => {
                if address < BIOS_SIZE as u32 {
                    if self.state.memory_active_region == 0 {
                        let offset = BIOS_OFF + (address as usize & !1);
                        u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
                    } else {
                        (self.state.bios_prefetch >> ((address & 2) * 8)) & 0xFFFF
                    }
                } else {
                    (0xDEAD_BEEFu32 >> ((address & 2) * 8)) & 0xFFFF
                }
            }
            2 => {
                let offset = EWRAM_OFF + (address as usize & (EWRAM_SIZE - 2));
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            3 => {
                let offset = IWRAM_OFF + (address as usize & (IWRAM_SIZE - 2));
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            4 => self.state.io[((address & 0x3FE) >> 1) as usize] as u32,
            5 => {
                let offset = PALETTE_OFF + (address as usize & (PALETTE_SIZE - 2));
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            6 => {
                let offset = if (address & 0x1FFFF) >= VRAM_SIZE as u32 {
                    address & 0x17FFE
                } else {
                    address & 0x1FFFE
                };
                let offset = VRAM_OFF + offset as usize;
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            7 => {
                let offset = OAM_OFF + (address as usize & (OAM_SIZE - 2));
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            8..=13 => {
                let offset = ROM_OFF + (address as usize & (ROM_SIZE - 2));
                u16::from_le_bytes([self.image[offset], self.image[offset + 1]]) as u32
            }
            _ => 0,
        };
        Self::charge_load(cycles);
        ror(value, (address & 1) << 3)
    }

    fn load32_impl(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        let value = match address >> 24 {
            0 => {
                if address < BIOS_SIZE as u32 {
                    if self.state.memory_active_region == 0 {
                        let offset = BIOS_OFF + (address as usize & !3);
                        u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
                    } else {
                        self.state.bios_prefetch
                    }
                } else {
                    0xDEAD_BEEF
                }
            }
            2 => {
                let offset = EWRAM_OFF + (address as usize & (EWRAM_SIZE - 4));
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            3 => {
                let offset = IWRAM_OFF + (address as usize & (IWRAM_SIZE - 4));
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            4 => {
                let offset = address & 0x3FE;
                let lo = self.state.io[(offset >> 1) as usize] as u32;
                let hi = self.state.io[((offset | 2) >> 1) as usize] as u32;
                lo | (hi << 16)
            }
            5 => {
                let offset = PALETTE_OFF + (address as usize & (PALETTE_SIZE - 4));
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            6 => {
                let offset = if (address & 0x1FFFF) >= VRAM_SIZE as u32 {
                    address & 0x17FFC
                } else {
                    address & 0x1FFFC
                };
                let offset = VRAM_OFF + offset as usize;
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            7 => {
                let offset = OAM_OFF + (address as usize & (OAM_SIZE - 4));
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            8..=13 => {
                let offset = ROM_OFF + (address as usize & (ROM_SIZE - 4));
                u32::from_le_bytes(self.image[offset..offset + 4].try_into().unwrap())
            }
            _ => 0,
        };
        Self::charge_load(cycles);
        ror(value, (address & 3) << 3)
    }

    fn store8_impl(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        match address >> 24 {
            2 => self.image[EWRAM_OFF + (address as usize & (EWRAM_SIZE - 1))] = value,
            3 => self.image[IWRAM_OFF + (address as usize & (IWRAM_SIZE - 1))] = value,
            4 => {
                let index = ((address & 0x3FE) >> 1) as usize;
                let shift = (address & 1) * 8;
                let mask = 0xFFu16 << shift;
                self.state.io[index] =
                    (self.state.io[index] & !mask) | (((value as u16) << shift) & mask);
            }
            5 => {
                let wide = value as u16 | ((value as u16) << 8);
                let offset = PALETTE_OFF + (address as usize & (PALETTE_SIZE - 2));
                self.image[offset..offset + 2].copy_from_slice(&wide.to_le_bytes());
            }
            6 => {
                let offset = address & 0x1FFFF;
                if offset < 0x10000 {
                    let wide = value as u16 | ((value as u16) << 8);
                    let offset = VRAM_OFF + (offset & 0x1FFFE) as usize;
                    self.image[offset..offset + 2].copy_from_slice(&wide.to_le_bytes());
                }
            }
            _ => {}
        }
        Self::charge_store(cycles);
    }

    fn store16_impl(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        match address >> 24 {
            2 => {
                let offset = EWRAM_OFF + (address as usize & (EWRAM_SIZE - 2));
                self.image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            3 => {
                let offset = IWRAM_OFF + (address as usize & (IWRAM_SIZE - 2));
                self.image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            4 => self.state.io[((address & 0x3FE) >> 1) as usize] = value,
            5 => {
                let offset = PALETTE_OFF + (address as usize & (PALETTE_SIZE - 2));
                self.image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            6 => {
                let offset = if (address & 0x1FFFF) >= VRAM_SIZE as u32 {
                    address & 0x17FFE
                } else {
                    address & 0x1FFFE
                };
                let offset = VRAM_OFF + offset as usize;
                self.image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            7 => {
                let offset = OAM_OFF + (address as usize & (OAM_SIZE - 2));
                self.image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
        Self::charge_store(cycles);
    }

    fn store32_impl(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        match address >> 24 {
            2 => {
                let offset = EWRAM_OFF + (address as usize & (EWRAM_SIZE - 4));
                self.image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            3 => {
                let offset = IWRAM_OFF + (address as usize & (IWRAM_SIZE - 4));
                self.image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            4 => {
                let offset = address & 0x3FE;
                self.state.io[(offset >> 1) as usize] = value as u16;
                self.state.io[((offset | 2) >> 1) as usize] = (value >> 16) as u16;
            }
            5 => {
                let offset = PALETTE_OFF + (address as usize & (PALETTE_SIZE - 4));
                self.image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            6 => {
                let offset = if (address & 0x1FFFF) >= VRAM_SIZE as u32 {
                    address & 0x17FFC
                } else {
                    address & 0x1FFFC
                };
                let offset = VRAM_OFF + offset as usize;
                self.image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            7 => {
                let offset = OAM_OFF + (address as usize & (OAM_SIZE - 4));
                self.image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => {}
        }
        Self::charge_store(cycles);
    }
}

impl Gba for Host {
    fn gpr(&self, index: usize) -> u32 {
        self.state.gprs[index]
    }

    fn set_gpr(&mut self, index: usize, value: u32) {
        self.state.gprs[index] = value;
    }

    fn cpsr(&self) -> u32 {
        self.state.cpsr
    }

    fn set_cpsr(&mut self, value: u32) {
        self.state.cpsr = value;
    }

    fn spsr(&self) -> u32 {
        self.state.spsr
    }

    fn set_spsr(&mut self, value: u32) {
        self.state.spsr = value;
    }

    fn execution_mode(&self) -> ExecutionMode {
        self.current_exec_mode()
    }

    fn add_cycles(&mut self, cycles: i32) {
        self.state.cycles = self.state.cycles.wrapping_add(cycles);
    }

    fn active_nonseq_cycles16(&self) -> u32 {
        self.state.active_nonseq16
    }

    fn active_nonseq_cycles32(&self) -> u32 {
        self.state.active_nonseq32
    }

    fn active_seq_cycles16(&self) -> u32 {
        self.state.active_seq16
    }

    fn active_seq_cycles32(&self) -> u32 {
        self.state.active_seq32
    }

    fn load8(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.load8_impl(address, cycles)
    }

    fn load16(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.load16_impl(address, cycles)
    }

    fn load32(&mut self, address: u32, cycles: Option<&mut i32>) -> u32 {
        self.load32_impl(address, cycles)
    }

    fn store8(&mut self, address: u32, value: u8, cycles: Option<&mut i32>) {
        self.store8_impl(address, value, cycles);
    }

    fn store16(&mut self, address: u32, value: u16, cycles: Option<&mut i32>) {
        self.store16_impl(address, value, cycles);
    }

    fn store32(&mut self, address: u32, value: u32, cycles: Option<&mut i32>) {
        self.store32_impl(address, value, cycles);
    }

    fn access_source(&self) -> AccessSource {
        match self.state.access_source {
            0 => AccessSource::Unknown,
            1 => AccessSource::Program,
            2 => AccessSource::Dma,
            3 => AccessSource::System,
            4 => AccessSource::Decompress,
            5 => AccessSource::Copy,
            _ => AccessSource::Unknown,
        }
    }

    fn set_access_source(&mut self, source: AccessSource) {
        self.state.access_source = source as i32;
    }

    fn active_region(&self) -> i32 {
        self.state.memory_active_region
    }

    fn set_active_region(&mut self, region: i32) {
        self.state.memory_active_region = region;
    }

    fn io16(&self, index: usize) -> u16 {
        self.state.io[index]
    }

    fn wram(&mut self) -> &mut [u8] {
        &mut self.image[EWRAM_OFF..EWRAM_OFF + EWRAM_SIZE]
    }

    fn iwram(&mut self) -> &mut [u8] {
        &mut self.image[IWRAM_OFF..IWRAM_OFF + IWRAM_SIZE]
    }

    fn palette(&mut self) -> &mut [u8] {
        &mut self.image[PALETTE_OFF..PALETTE_OFF + PALETTE_SIZE]
    }

    fn vram(&mut self) -> &mut [u8] {
        &mut self.image[VRAM_OFF..VRAM_OFF + VRAM_SIZE]
    }

    fn oam(&mut self) -> &mut [u8] {
        &mut self.image[OAM_OFF..OAM_OFF + OAM_SIZE]
    }

    fn wavedata(&mut self) -> &mut [u8] {
        &mut self.image[WAVEDATA_OFF..WAVEDATA_OFF + WAVEDATA_SIZE]
    }

    fn video_reset(&mut self) {
        self.state.video_reset_count = self.state.video_reset_count.wrapping_add(1);
    }

    fn write_video_register(&mut self, address: u32, value: u16) {
        let count = self.state.video_register_count as usize;
        if count < VIDEO_REGISTER_MAX {
            self.state.video_register_address[count] = address;
            self.state.video_register_value[count] = value as u32;
        }
        self.state.video_register_count = self.state.video_register_count.wrapping_add(1);
    }

    fn bios_stall(&self) -> u32 {
        self.state.bios_stall
    }

    fn set_bios_stall(&mut self, value: u32) {
        self.state.bios_stall = value;
    }

    fn set_bios_prefetch(&mut self, value: u32) {
        self.state.bios_prefetch = value;
    }

    fn full_bios(&self) -> bool {
        self.state.full_bios != 0
    }

    fn vba_bug_compat(&self) -> bool {
        self.state.vba_bug_compat != 0
    }

    fn log(&mut self, level: LogLevel, _message: std::fmt::Arguments<'_>) {
        let count = self.state.log_count as usize;
        if count < LOG_MAX {
            self.state.log_levels[count] = level as u32;
        }
        self.state.log_count = self.state.log_count.wrapping_add(1);
    }

    fn raise_swi(&mut self) {
        self.state.raise_swi_count = self.state.raise_swi_count.wrapping_add(1);
        self.raise_swi_impl();
    }

    fn stop(&mut self) {
        self.state.stop_count = self.state.stop_count.wrapping_add(1);
    }

    fn print_flush(&mut self) {
        self.state.print_flush_count = self.state.print_flush_count.wrapping_add(1);
    }

    fn set_privilege_mode(&mut self, mode: u8) {
        self.set_priv(mode);
    }

    fn read_cpsr(&mut self) {
        self.read_cpsr_impl();
    }

    fn write_pc(&mut self) {
        self.write_pc_impl();
    }

    fn store_multiple_db(&mut self, address: u32, mask: u16) -> u32 {
        self.store_multiple_db_impl(address, mask)
    }
}

fn ror(value: u32, amount: u32) -> u32 {
    let amount = amount & 31;
    value.rotate_right(amount)
}

/* ------------------------------------------------------------------------- */
/* Oracle wrapper.                                                            */

unsafe extern "C" {
    fn oracle_bios_new() -> *mut c_void;
    fn oracle_bios_free(handle: *mut c_void);
    fn oracle_bios_state_size() -> usize;
    fn oracle_bios_image_size() -> usize;
    fn oracle_bios_set_state(handle: *mut c_void, state: *const OracleState);
    fn oracle_bios_get_state(handle: *mut c_void, state: *mut OracleState);
    fn oracle_bios_set_image(handle: *mut c_void, image: *const u8);
    fn oracle_bios_get_image(handle: *mut c_void, image: *mut u8);
    fn oracle_bios_swi16(handle: *mut c_void, immediate: i32);
    fn oracle_bios_swi32(handle: *mut c_void, immediate: i32);
    fn oracle_bios_checksum(handle: *mut c_void, size: usize) -> u32;
    fn oracle_float_to_i32(value: f32) -> i32;
    fn oracle_float_to_i16(value: f32) -> i16;
    fn oracle_exp2f(value: f32) -> f32;
    fn oracle_sinf(value: f32) -> f32;
    fn oracle_cosf(value: f32) -> f32;
}

pub struct Oracle {
    handle: *mut c_void,
}

impl Oracle {
    pub fn new() -> Self {
        assert_eq!(
            unsafe { oracle_bios_state_size() },
            std::mem::size_of::<OracleState>(),
            "oracle state layout drifted from the Rust mirror"
        );
        assert_eq!(
            unsafe { oracle_bios_image_size() },
            IMAGE_SIZE,
            "oracle image layout drifted from the Rust mirror"
        );
        let handle = unsafe { oracle_bios_new() };
        assert!(!handle.is_null());
        Self { handle }
    }

    pub fn set(&mut self, state: &OracleState, image: &[u8]) {
        assert_eq!(image.len(), IMAGE_SIZE);
        unsafe {
            oracle_bios_set_state(self.handle, state);
            oracle_bios_set_image(self.handle, image.as_ptr());
        }
    }

    pub fn state(&self) -> OracleState {
        let mut state = OracleState::default();
        unsafe { oracle_bios_get_state(self.handle, &mut state) };
        state
    }

    pub fn image(&self) -> Vec<u8> {
        let mut image = vec![0u8; IMAGE_SIZE];
        unsafe { oracle_bios_get_image(self.handle, image.as_mut_ptr()) };
        image
    }

    pub fn swi16(&mut self, immediate: i32) {
        unsafe { oracle_bios_swi16(self.handle, immediate) };
    }

    pub fn swi32(&mut self, immediate: i32) {
        unsafe { oracle_bios_swi32(self.handle, immediate) };
    }

    pub fn checksum(&mut self, size: usize) -> u32 {
        unsafe { oracle_bios_checksum(self.handle, size) }
    }
}

impl Default for Oracle {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_bios_free(self.handle) };
    }
}

pub fn c_float_to_i32(value: f32) -> i32 {
    unsafe { oracle_float_to_i32(value) }
}

pub fn c_float_to_i16(value: f32) -> i16 {
    unsafe { oracle_float_to_i16(value) }
}

pub fn c_exp2f(value: f32) -> f32 {
    unsafe { oracle_exp2f(value) }
}

pub fn c_sinf(value: f32) -> f32 {
    unsafe { oracle_sinf(value) }
}

pub fn c_cosf(value: f32) -> f32 {
    unsafe { oracle_cosf(value) }
}
