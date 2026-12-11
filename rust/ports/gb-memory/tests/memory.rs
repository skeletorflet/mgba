//! Differential tests for the GB memory bus against `src/gb/memory.c`.
//!
//! Each case seeds the same ROM/SRAM/VRAM/OAM/boot buffers, MBC flags, open-bus latch, active
//! region, DMA state and scheduler deadlines into the C oracle and the Rust port, then drives
//! both with identical accesses and compares the complete observable state after every step:
//! returned bytes, written arrays, cart open bus, active-region descriptor, DMA/HDMA progress,
//! event deadlines and priorities, I/O page, IE/IME and the renderer/MBC callback logs.

mod support;

use gb_memory::{ActiveView, Event, GbModel, MbcType, MemoryAccessSource};
use support::{Fixture, ROM_SIZE};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn range(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            self.next_u32() % bound
        }
    }

    fn chance(&mut self, one_in: u32) -> bool {
        self.range(one_in) == 0
    }
}

fn reset_config(f: &mut Fixture) {
    f.host.model = GbModel::DMG;
    f.host.double_speed = 0;
    f.host.cycle_delta = 0;
    f.host.pc = 0x0100;
    f.host.t_multiplier = 1;
    f.host.rom_size = 0x8000;
    f.host.rom_base_off = 0;
    f.host.rom_bank_off = 0x4000;
    f.host.rom_bank1_off = 0x6000;
    f.host.boot_mapped = false;
    f.host.vram_current_bank = 0;
    f.host.video_mode = 0;
    f.host.sram_size = 0x2000;
    f.host.sram_current_bank = 0;
    f.host.sram_access = false;
    f.host.direct_sram_access = false;
    f.host.rtc_access = false;
    f.host.active_rtc_reg = 0;
    f.host.rtc_regs = [0; 5];
    f.host.mbc_type = MbcType::NONE;
    f.host.mbc_read_bank0 = false;
    f.host.mbc_read_bank1 = false;
    f.host.mbc_read_high = false;
    f.host.mbc_write_high = false;
    f.host.has_mbc_read = false;
    f.host.nt_new_split = false;
    f.host.current_bank = 1;
    f.host.cart_bus_decay = 1;
    f.host.sram_dirty = false;
    f.host.cpu_blocked = false;
    f.host.access_source = MemoryAccessSource::Unknown;

    f.memory.cart_bus = 0;
    f.memory.cart_bus_pc = 0;
    f.memory.ime = false;
    f.memory.ie = 0;
    f.memory.dma_source = 0;
    f.memory.dma_dest = 0;
    f.memory.dma_remaining = 0;
    f.memory.hdma_source = 0;
    f.memory.hdma_dest = 0;
    f.memory.hdma_remaining = 0;
    f.memory.is_hdma = false;
    f.memory.master_cycles = 0;
    f.memory.set_events(Event::default(), Event::default());
    f.memory
        .set_active_region_state(ActiveView::None, 0, 0, false);
    f.memory.switch_wram_bank(1);
}

#[test]
fn reset_matches_c() {
    for model in [GbModel::DMG, GbModel::CGB, GbModel::AGB] {
        let mut fixture = Fixture::new(1);
        fixture.host.model = model;
        fixture.memory.io[0x46] = 0x12;
        fixture.memory.ie = 0xFF;
        fixture.memory.ime = true;
        fixture.memory.dma_remaining = 3;
        fixture.memory.hdma_remaining = 0x20;
        fixture.memory.is_hdma = true;
        fixture.host.mbc_read_bank0 = true;
        fixture.host.sram_access = true;
        fixture.apply();
        fixture.reset();
        assert_eq!(fixture.memory.ie, 0);
        assert!(!fixture.memory.ime);
        assert_eq!(fixture.memory.dma_remaining, 0);
        assert_eq!(fixture.memory.hdma_remaining, 0);
        assert!(!fixture.memory.is_hdma);
        assert_eq!(fixture.memory.wram_current_bank, 1);
        assert_eq!(fixture.memory.cart_bus, 0xFF);
        assert!(!fixture.host.mbc_read_bank0);
    }
}

#[test]
fn load8_every_address_matches() {
    for model in [GbModel::DMG, GbModel::CGB] {
        let mut fixture = Fixture::new(2);
        fixture.host.model = model;
        fixture.host.sram_access = true;
        fixture.host.direct_sram_access = true;
        fixture.apply();
        for address in 0..=0xFFFFu16 {
            fixture.load8(address);
        }
        fixture.assert_all_arrays("load8 sweep");
    }
}

#[test]
fn store8_every_address_matches() {
    for model in [GbModel::DMG, GbModel::CGB] {
        let mut fixture = Fixture::new(3);
        fixture.host.model = model;
        fixture.host.sram_access = true;
        fixture.host.direct_sram_access = true;
        fixture.apply();
        for address in 0..=0xFFFFu16 {
            if address == 0xFF46 {
                continue;
            }
            let value = (u32::from(address) * 7 + 13) as u8;
            fixture.store8(address, value);
        }
        // DMA last: it would restrict the remaining addresses.
        fixture.store8(0xFF46, 0x12);
        fixture.assert_all_arrays("store8 sweep");
    }
}

#[test]
fn vram_and_oam_mode_restrictions_match() {
    for model in [GbModel::DMG, GbModel::CGB] {
        for mode in 0..4 {
            for bank in 0..2 {
                let mut fixture = Fixture::new(4);
                fixture.host.model = model;
                fixture.host.video_mode = mode;
                fixture.host.vram_current_bank = bank;
                fixture.apply();
                for address in [0x8000u16, 0x9FFF, 0xFE00, 0xFE9F, 0xFEA0, 0xFEFF] {
                    fixture.load8(address);
                    fixture.store8(address, 0xA5);
                    fixture.view8(address, -1);
                    fixture.view8(address, bank);
                }
                fixture.assert_all_arrays("vram/oam restrictions");
            }
        }
    }
}

const BOUNDARIES: [u16; 36] = [
    0x0000, 0x00FF, 0x3FFF, 0x4000, 0x4001, 0x5FFF, 0x6000, 0x7FFF, 0x8000, 0x9FFF, 0xA000, 0xA001,
    0xBFFF, 0xC000, 0xCFFF, 0xD000, 0xDFFF, 0xE000, 0xEFFF, 0xF000, 0xFDFF, 0xFE00, 0xFE9F, 0xFEA0,
    0xFEFF, 0xFF00, 0xFF01, 0xFF0F, 0xFF46, 0xFF55, 0xFF70, 0xFF7F, 0xFF80, 0xFFFE, 0xFFFF, 0x1234,
];

#[test]
fn region_boundaries_and_sram_modes_match() {
    let mut fixture = Fixture::new(5);
    for sram_size in [0usize, 0x2000, 0x8000, 0x20000] {
        for (access, direct) in [(false, false), (true, false), (true, true)] {
            for has_mbc_read in [false, true] {
                for model in [GbModel::DMG, GbModel::CGB] {
                    reset_config(&mut fixture);
                    fixture.host.model = model;
                    fixture.host.sram_size = sram_size;
                    fixture.host.sram_current_bank = if sram_size > 0x2000 { 1 } else { 0 };
                    fixture.host.sram_access = access;
                    fixture.host.direct_sram_access = direct;
                    fixture.host.has_mbc_read = has_mbc_read;
                    fixture.apply();
                    for (i, &address) in BOUNDARIES.iter().enumerate() {
                        fixture.load8(address);
                        fixture.store8(address, (i * 31) as u8);
                    }
                    fixture.assert_all_arrays("boundaries");
                }
            }
        }
    }
}

#[test]
fn open_bus_decay_matches() {
    let cases = [
        (0x0100u16, 0x0000u16, 1i32, 1i32),
        (0x0100, 0x00F0, 1, 1),
        (0x0100, 0x00F0, 2, 0x20),
        (0x8000, 0x7FFF, 1, 0x100),
        (0x0000, 0xFFFF, 1, 1),
        (0x0200, 0x0100, 0, 0),
        (0x1234, 0x1200, 4, 0x80),
    ];
    let mut fixture = Fixture::new(6);
    for &(pc, cart_bus_pc, t_multiplier, decay) in &cases {
        reset_config(&mut fixture);
        fixture.host.pc = pc;
        fixture.memory.cart_bus_pc = cart_bus_pc;
        fixture.host.t_multiplier = t_multiplier;
        fixture.host.cart_bus_decay = decay;
        fixture.memory.cart_bus = 0x5A;
        fixture.host.mbc_type = MbcType::NONE;
        fixture.apply();
        for _ in 0..3 {
            fixture.load8(0xA000);
            fixture.load8(0xA123);
        }
    }
}

#[test]
fn active_region_matches_c() {
    let flags = [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ];
    let mbcs = [MbcType::NONE, MbcType::MBC6, MbcType::NT_NEW];
    let mut fixture = Fixture::new(7);
    for &rom_size in &[0x100usize, 0x2000, 0x3FFF, 0x4000, 0x7FFF, 0x8000, 0x10000] {
        for &(bank0, bank1, split) in &flags {
            for &mbc in &mbcs {
                for model in [GbModel::DMG, GbModel::CGB] {
                    reset_config(&mut fixture);
                    fixture.host.model = model;
                    fixture.host.rom_size = rom_size;
                    fixture.host.mbc_type = mbc;
                    fixture.host.mbc_read_bank0 = bank0;
                    fixture.host.mbc_read_bank1 = bank1;
                    fixture.host.has_mbc_read = bank0 || bank1;
                    fixture.host.nt_new_split = split;
                    fixture.apply();
                    for address in (0..=0x7FFFu16).step_by(0x333) {
                        fixture.set_active_region(address);
                        fixture.cpu_load8(address);
                    }
                    for address in [0x0000u16, 0x3FFF, 0x4000, 0x5FFF, 0x6000, 0x7FFF] {
                        fixture.set_active_region(address);
                        fixture.cpu_load8(address);
                    }
                }
            }
        }
    }
}

#[test]
fn active_region_slow_path_matches() {
    let mut fixture = Fixture::new(8);
    fixture.host.rom_size = 0x4000;
    fixture.apply();
    fixture
        .memory
        .set_active_region_state(ActiveView::RomBase, 0x3FFF, 0x1000, true);
    fixture.apply();
    for address in [0x0FFFu16, 0x1000, 0x1001, 0x3FFF, 0x4000, 0x7FFF] {
        fixture.cpu_load8(address);
    }
    fixture
        .memory
        .set_active_region_state(ActiveView::RomBank, 0x1FFF, 0x6000, true);
    fixture.apply();
    for address in [0x4000u16, 0x5FFF, 0x6000, 0x7FFF] {
        fixture.cpu_load8(address);
    }
}

#[test]
fn current_segment_every_address_matches() {
    let mut fixture = Fixture::new(9);
    fixture.host.current_bank = 3;
    fixture.host.sram_current_bank = 2;
    fixture.host.vram_current_bank = 1;
    fixture.memory.switch_wram_bank(5);
    fixture.apply();
    for address in 0..=0xFFFFu16 {
        fixture.current_segment(address);
    }
}

#[test]
fn view8_matches_c() {
    for model in [GbModel::DMG, GbModel::CGB, GbModel::AGB] {
        for bank in 0..2 {
            let mut fixture = Fixture::new(10);
            fixture.host.model = model;
            fixture.host.vram_current_bank = bank;
            fixture.host.sram_size = 0x8000;
            fixture.host.sram_current_bank = 1;
            fixture.host.sram_access = true;
            fixture.apply();
            for segment in -1..=9 {
                for address in [
                    0x0000u16, 0x3FFF, 0x4000, 0x7FFF, 0x8000, 0x9FFF, 0xA000, 0xBFFF, 0xC000,
                    0xD000, 0xDFFF, 0xE000, 0xFDFF, 0xFE00, 0xFEA0, 0xFF00, 0xFF80, 0xFFFF,
                ] {
                    fixture.view8(address, segment);
                }
            }
        }
    }
    let mut fixture = Fixture::new(11);
    fixture.host.sram_access = true;
    fixture.host.rtc_access = true;
    fixture.apply();
    for register in 0..5 {
        fixture.host.active_rtc_reg = register;
        fixture.apply();
        fixture.view8(0xA000, -1);
        fixture.view8(0xBFFF, 1);
    }
}

#[test]
fn patch8_matches_c() {
    let mut fixture = Fixture::new(12);
    fixture.host.rom_size = 0x40000;
    fixture.apply();
    for (i, address) in (0..0x8000u16).step_by(0x777).enumerate() {
        fixture.patch8(address, (i * 13) as i8, -1);
    }
    for segment in 0..5 {
        fixture.patch8(0x4100, 0x33, segment);
        fixture.patch8(0xC123, 0x44, segment);
        fixture.patch8_any(0xD456, 0x55, segment);
    }
    fixture.patch8(0x8123, 0x66, -1);
    fixture.patch8(0xFE10, 0x77, -1);
    fixture.patch8(0xFF90, 0x11, -1);
    fixture.assert_all_arrays("patch8");
    fixture.assert_rom("patch8");

    fixture.host.boot_mapped = true;
    fixture.apply();
    fixture.patch8(0x0000, 0x5A, -1);
    fixture.patch8(0x3FFF, -91, -1);
    fixture.assert_all_arrays("patch8 boot");
    fixture.assert_rom("patch8 boot");

    fixture.host.sram_size = 0x2000;
    fixture.host.sram_access = true;
    fixture.host.direct_sram_access = true;
    fixture.apply();
    fixture.patch8_any(0xA000, 0x12, -1);
    fixture.host.rtc_access = true;
    fixture.apply();
    fixture.patch8_any(0xA001, 0x34, -1);

    fixture.host.sram_access = true;
    fixture.host.rtc_access = false;
    fixture.host.mbc_type = MbcType::MBC2;
    fixture.apply();
    fixture.patch8_any(0xA002, 0x56, -1);
    fixture.assert_all_arrays("patch8 sram");
}

#[test]
fn dma_transfer_matches_c() {
    for model in [GbModel::DMG, GbModel::CGB] {
        for double_speed in 0..2 {
            for base in [
                0x0000u16, 0x0100, 0x8000, 0x9F00, 0xDF00, 0xE000, 0xE100, 0xF000,
            ] {
                let mut fixture = Fixture::new(13);
                reset_config(&mut fixture);
                fixture.host.model = model;
                fixture.host.double_speed = double_speed;
                fixture.apply();
                fixture.dma(base);
                let mut guard = 0;
                while fixture.memory.dma_remaining != 0 {
                    assert!(guard < 0x100, "DMA did not finish");
                    let next = fixture.next_event();
                    if next > 0 {
                        fixture.tick(next);
                    } else {
                        fixture.tick(0);
                    }
                    fixture.assert_oam("dma step");
                    guard += 1;
                }
                fixture.tick(16);
                fixture.assert_all_arrays("dma transfer");
                assert_eq!(fixture.memory.dma_dest, 0xA0);
            }
        }
    }
}

#[test]
fn dma_bus_conflicts_match_c() {
    let mut fixture = Fixture::new(14);
    for model in [GbModel::DMG, GbModel::CGB] {
        for remaining in [0, 1, 5] {
            for block in 0..8u16 {
                for address in [
                    0x0000u16, 0x2000, 0x4000, 0x6000, 0x8000, 0xA000, 0xC000, 0xD000, 0xE000,
                    0xFE00, 0xFE9F, 0xFEA0, 0xFEFF, 0xFF00, 0xFF80, 0xFFFF,
                ] {
                    reset_config(&mut fixture);
                    fixture.host.model = model;
                    fixture.memory.dma_remaining = remaining;
                    fixture.memory.dma_source = block << 13;
                    fixture.apply();
                    fixture.load8(address);
                    fixture.store8(address, !(address as u8));
                    fixture.cpu_load8(address);
                }
            }
        }
    }
}

#[test]
fn hdma_matches_c() {
    let values = [0x00u8, 0x01, 0x05, 0x7F, 0x80, 0x81, 0xFF];
    let sources = [0x4000u16, 0x8000, 0xA000, 0xFFF0];
    for mode in [0, 1] {
        for &value in &values {
            for &source in &sources {
                let mut fixture = Fixture::new(15);
                reset_config(&mut fixture);
                fixture.memory.io[0x51] = (source >> 8) as u8;
                fixture.memory.io[0x52] = source as u8;
                fixture.memory.io[0x53] = 0x80;
                fixture.memory.io[0x54] = 0x00;
                fixture.memory.io[0x55] = value;
                fixture.host.video_mode = mode;
                fixture.apply();
                let returned = fixture.write_hdma5(value);
                if fixture.memory.hdma_remaining != 0 {
                    let mut guard = 0;
                    while fixture.memory.hdma_remaining != 0 {
                        assert!(guard < 0x1000, "HDMA did not finish");
                        let next = fixture.next_event();
                        if next > 0 {
                            fixture.tick(next);
                        } else {
                            fixture.tick(0);
                        }
                        fixture.assert_vram("hdma step");
                        guard += 1;
                    }
                }
                fixture.assert_all_arrays("hdma");
                assert_eq!(
                    returned,
                    if (0x8000..0xA000).contains(&source) {
                        value | 0x80
                    } else {
                        value & 0x7F
                    }
                );
            }
        }
    }
}

#[test]
fn hdma_hblank_latch_then_mode0_matches_c() {
    let mut fixture = Fixture::new(18);
    reset_config(&mut fixture);
    fixture.memory.io[0x51] = 0x40;
    fixture.memory.io[0x52] = 0x00;
    fixture.memory.io[0x53] = 0x80;
    fixture.memory.io[0x54] = 0x00;
    fixture.memory.io[0x55] = 0x80;
    fixture.host.video_mode = 1;
    fixture.apply();
    // HBlank mode outside mode 0 arms isHdma without starting the transfer.
    fixture.write_hdma5(0x80);
    assert_eq!(fixture.memory.hdma_remaining, 0);
    assert!(fixture.memory.is_hdma);
    fixture.host.video_mode = 0;
    fixture.apply();
    fixture.write_hdma5(0x80);
    assert_eq!(fixture.memory.hdma_remaining, 0x10);
    let mut guard = 0;
    while fixture.memory.hdma_remaining != 0 {
        assert!(guard < 0x1000, "HDMA did not finish");
        let next = fixture.next_event();
        if next > 0 {
            fixture.tick(next);
        } else {
            fixture.tick(0);
        }
        fixture.assert_vram("hdma latch step");
        guard += 1;
    }
    assert!(fixture.memory.is_hdma);
    assert_eq!(fixture.memory.io[0x55], 0x7F);
    fixture.assert_all_arrays("hdma latch");
}

#[test]
fn boot_rom_mapping_matches_c() {
    let mut fixture = Fixture::new(16);
    fixture.host.boot_mapped = true;
    fixture.host.rom_size = 0x10000;
    fixture.apply();
    for address in 0..=0x7FFFu16 {
        fixture.load8(address);
        if address & 0xFFF == 0 {
            fixture.view8(address, -1);
        }
    }
    fixture.set_active_region(0x0000);
    fixture.cpu_load8(0x1234);
    fixture.set_active_region(0x4000);
    fixture.cpu_load8(0x4321);
    fixture.assert_rom("boot");
}

#[test]
fn switch_wram_bank_matches_c() {
    let mut fixture = Fixture::new(17);
    for bank in -8..=15 {
        fixture.switch_wram_bank(bank);
        fixture.store8(0xD123, bank as u8);
        fixture.load8(0xD123);
        fixture.view8(0xD123, -1);
        fixture.view8(0xD123, bank.rem_euclid(8));
    }
    fixture.assert_all_arrays("wram banks");
}

#[test]
fn random_sequence_matches_c() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    let mut fixture = Fixture::new(0);
    for trial in 0..120 {
        reset_config(&mut fixture);

        // Random working and video arrays.
        for byte in fixture.memory.wram.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.memory.io.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.memory.hram.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.host.vram.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.host.oam.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.host.sram.iter_mut() {
            *byte = rng.next_u32() as u8;
        }
        for byte in fixture.host.rtc_regs.iter_mut() {
            *byte = rng.next_u32() as u8;
        }

        fixture.host.model = match rng.range(3) {
            0 => GbModel::DMG,
            1 => GbModel::CGB,
            _ => GbModel::AGB,
        };
        fixture.host.double_speed = rng.range(2);
        fixture.host.cycle_delta = rng.range(9) as i32;
        fixture.host.pc = rng.next_u32() as u16;
        fixture.host.t_multiplier = rng.range(5) as i32;
        fixture.host.rom_size = [0usize, 0x100, 0x4000, 0x8000, 0x20000][rng.range(5) as usize];
        // Keep romBase distinct from romBank so the C pointer classification is unambiguous.
        fixture.host.rom_base_off = 0;
        fixture.host.rom_bank_off = 0x100000;
        fixture.host.rom_bank1_off = 0x200000;
        fixture.host.boot_mapped = rng.chance(4);
        fixture.host.sram_size = [0usize, 0x2000, 0x8000, 0x20000][rng.range(4) as usize];
        fixture.host.sram_current_bank = if fixture.host.sram_size > 0x2000 {
            rng.range((fixture.host.sram_size / 0x2000) as u32) as i32
        } else {
            0
        };
        fixture.host.sram_access = rng.chance(2);
        fixture.host.direct_sram_access = rng.chance(2);
        fixture.host.rtc_access = rng.chance(4);
        fixture.host.active_rtc_reg = rng.range(5) as usize;
        fixture.host.mbc_type = [
            MbcType::NONE,
            MbcType::MBC2,
            MbcType::MBC6,
            MbcType::NT_NEW,
            MbcType::HUC3,
        ][rng.range(5) as usize];
        fixture.host.mbc_read_bank0 = rng.chance(2);
        fixture.host.mbc_read_bank1 = rng.chance(2);
        fixture.host.mbc_read_high = rng.chance(2);
        fixture.host.mbc_write_high = rng.chance(2);
        // memory.c dereferences mbcRead whenever one of the read flags is set.
        fixture.host.has_mbc_read = fixture.host.mbc_read_bank0
            || fixture.host.mbc_read_bank1
            || fixture.host.mbc_read_high
            || rng.chance(2);
        fixture.host.nt_new_split = rng.chance(2);
        fixture.host.current_bank = rng.range(16) as i32;
        fixture.host.cart_bus_decay = rng.range(64) as i32;
        fixture.host.video_mode = rng.range(4) as i32;
        fixture.host.vram_current_bank = rng.range(2) as i32;
        fixture.host.sram_dirty = rng.chance(2);
        fixture.host.cpu_blocked = rng.chance(2);
        fixture.host.access_source = [
            MemoryAccessSource::Unknown,
            MemoryAccessSource::Program,
            MemoryAccessSource::Dma,
            MemoryAccessSource::Copy,
        ][rng.range(4) as usize];

        fixture.memory.cart_bus = rng.next_u32() as u8;
        fixture.memory.cart_bus_pc = rng.next_u32() as u16;
        fixture.memory.ime = rng.chance(2);
        fixture.memory.ie = rng.next_u32() as u8;
        fixture.memory.dma_source = rng.next_u32() as u16;
        fixture.memory.dma_remaining = rng.range(3) as i32;
        let dma_dest_bound = (0xA0 - fixture.memory.dma_remaining.max(0)) as u32;
        fixture.memory.dma_dest = rng.range(dma_dest_bound) as u16;
        fixture.memory.hdma_source = rng.next_u32() as u16;
        fixture.memory.hdma_dest = rng.next_u32() as u16;
        fixture.memory.hdma_remaining = rng.range(5) as i32;
        fixture.memory.is_hdma = rng.chance(2);
        fixture.memory.master_cycles = rng.next_u32() as i32;
        let dma_in = rng.range(96) as i32 - 16;
        let hdma_in = rng.range(96) as i32 - 16;
        let now = fixture.memory.current_time(&fixture.host);
        let dma_scheduled = rng.chance(2);
        let _hdma_scheduled = rng.chance(2);
        fixture.memory.set_events(
            Event {
                when: now.wrapping_add(dma_in),
                scheduled: dma_scheduled,
            },
            Event {
                when: now.wrapping_add(hdma_in),
                // memory.c's GBMemoryWriteHDMA5 does not deschedule before scheduling;
                // a seeded pending HDMA would corrupt mTiming's list when fuzzed.
                scheduled: false,
            },
        );
        fixture.memory.switch_wram_bank(rng.range(8) as i32);
        let view = match rng.range(5) {
            0 => ActiveView::None,
            1 => ActiveView::RomBase,
            2 => ActiveView::RomBank,
            3 => ActiveView::RomBank1,
            _ => {
                if rng.chance(2) {
                    ActiveView::Yank
                } else {
                    ActiveView::Blocked
                }
            }
        };
        let mask = if matches!(
            view,
            ActiveView::Yank | ActiveView::Blocked | ActiveView::None
        ) {
            0
        } else if rng.chance(2) {
            0x3FFF
        } else {
            0x1FFF
        };
        // A NULL active region must also have end == 0, or the C cache dereferences NULL.
        let end = if view == ActiveView::None {
            0
        } else {
            [0x4000u16, 0x6000, 0x8000][rng.range(3) as usize]
        };
        let cart_load = rng.chance(2);
        fixture
            .memory
            .set_active_region_state(view, mask, end, cart_load);
        fixture.apply();

        for step in 0..30 {
            match rng.range(13) {
                0 => {
                    fixture.load8(rng.next_u32() as u16);
                }
                1 => {
                    let address = rng.next_u32() as u16;
                    fixture.store8(address, rng.next_u32() as u8);
                }
                2 => {
                    fixture.cpu_load8(rng.next_u32() as u16);
                }
                3 => {
                    fixture.set_active_region(rng.next_u32() as u16);
                }
                4 => {
                    fixture.current_segment(rng.next_u32() as u16);
                }
                5 => {
                    fixture.view8(rng.next_u32() as u16, rng.range(11) as i32 - 1);
                }
                6 => {
                    let address = rng.next_u32() as u16;
                    let mut segment = rng.range(7) as i32 - 1;
                    if matches!(address >> 12, 0x8 | 0x9) {
                        // memory.c writes past vramBank for segment >= 0 (undefined behaviour).
                        segment = -1;
                    }
                    fixture.patch8_any(address, rng.next_u32() as i8, segment);
                    fixture.assert_all_arrays("fuzz patch8");
                }
                7 => {
                    fixture.dma(rng.next_u32() as u16);
                    fixture.tick(0);
                }
                8 => {
                    if !fixture.memory.hdma_event().scheduled {
                        fixture.write_hdma5(rng.next_u32() as u8);
                    }
                }
                9 => {
                    fixture.tick(rng.range(48) as i32);
                }
                10 => {
                    fixture.switch_wram_bank(rng.range(10) as i32);
                }
                11 => {
                    fixture.next_event();
                }
                _ => {
                    fixture.load8(rng.next_u32() as u16);
                    fixture.store8(rng.next_u32() as u16, rng.next_u32() as u8);
                }
            }
            let _ = step;
            if step % 7 == 6 {
                fixture.assert_all_arrays("fuzz periodic");
            }
        }
        fixture.assert_all_arrays(&format!("fuzz trial {trial}"));
        if fixture.host.rom_size <= ROM_SIZE {
            fixture.assert_rom(&format!("fuzz trial {trial}"));
        }
    }
}
