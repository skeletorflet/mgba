//! Unit tests for the GBA board seams the UI drives: `GBAYankROM` and the luminance source.

use std::cell::Cell;
use std::rc::Rc;

use gba_core::{GBA_DEFAULT_LUMINANCE, GbaSystem, LuminanceSource, vfs::MemoryFile};

/// `REG_IF >> 1`.
const REG_IF: usize = 0x202 >> 1;
/// `GBA_IRQ_GAMEPAK`.
const IRQ_GAMEPAK: u8 = 0xD;

fn load_rom(system: &mut GbaSystem) {
    let mut rom = vec![0u8; 0x1000];
    rom[0..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    assert!(system.load_rom(&mut MemoryFile::new(rom)));
}

#[test]
fn yank_hides_the_cartridge_and_reset_restores_it() {
    let mut system = GbaSystem::new();
    load_rom(&mut system);

    assert_eq!(system.memory_mut().load16(0x0800_0000, None), 0x5678);
    assert_eq!(system.memory_mut().load16(0x0800_0002, None), 0x1234);

    system.yank_rom();
    assert_eq!(system.host().yanked_rom_size, 0x1000);
    assert_eq!(system.host().rom_size, 0);
    assert_eq!(system.host().rom_mask, 0);
    assert_ne!(
        system.host().io.io()[REG_IF] & (1 << IRQ_GAMEPAK),
        0,
        "GBAYankROM raises the GAME PAK IRQ"
    );

    // `LOAD_CART` falls back to the open-bus pattern once `romSize` is zero.
    assert_eq!(
        system.memory_mut().load16(0x0800_0002, None),
        (0x0800_0002u32 >> 1) & 0xFFFF
    );

    system.reset();
    assert_eq!(system.host().yanked_rom_size, 0);
    assert_eq!(system.host().rom_size, 0x1000);
    assert_eq!(system.host().rom_mask, 0xFFF);
    assert_eq!(system.memory_mut().load16(0x0800_0000, None), 0x5678);
    assert_eq!(system.memory_mut().load16(0x0800_0002, None), 0x1234);
}

struct TestLuminance {
    samples: Rc<Cell<u32>>,
    value: u8,
}

impl LuminanceSource for TestLuminance {
    fn sample(&mut self) {
        self.samples.set(self.samples.get() + 1);
    }

    fn read_luminance(&mut self) -> u8 {
        self.value
    }
}

#[test]
fn luminance_reads_the_installed_source() {
    let mut system = GbaSystem::new();
    assert_eq!(system.luminance(), GBA_DEFAULT_LUMINANCE);

    let samples = Rc::new(Cell::new(0));
    system.set_luminance_source(Some(Box::new(TestLuminance {
        samples: Rc::clone(&samples),
        value: 0x42,
    })));

    assert_eq!(system.luminance(), 0x42);
    assert_eq!(samples.get(), 1);
    assert_eq!(system.luminance(), 0x42);
    assert_eq!(samples.get(), 2);

    system.clear_luminance_source();
    assert_eq!(system.luminance(), GBA_DEFAULT_LUMINANCE);
    assert_eq!(samples.get(), 2);
}
