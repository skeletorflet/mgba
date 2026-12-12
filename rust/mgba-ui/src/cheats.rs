//! Per-line cheat sets for the GUI list.
//!
//! Every line the user adds becomes its own set, so a list entry can be enabled, disabled or
//! removed without touching the others. Refresh runs once per frame, mirroring
//! `GBFrameEnded`/`GBAFrameEnded`, through the same generic cheat devices `mgba-pure` uses.

use gb_core::GbCore;
use gb_peripherals::cheats::{
    CheatDevice as GbCheatDevice, Memory as GbMemory, MemoryBlock as GbMemoryBlock,
};
use gba_cheats::{GbaCheatDevice, GbaCheatHost, MemoryBlock as GbaMemoryBlock};
use gba_core::GbaCore;

use crate::emulator::{Emulator, PlatformKind};

/// One line in the Tools > Cheats list.
pub struct CheatEntry {
    /// The source line exactly as typed.
    pub code: String,
    /// Whether the frame refresh applies it.
    pub enabled: bool,
}

enum Device {
    Gb(GbCheatDevice),
    Gba(GbaCheatDevice),
}

/// The cheat list of the loaded machine.
pub struct Cheats {
    device: Device,
    entries: Vec<CheatEntry>,
}

impl Cheats {
    /// An empty list for `kind`.
    #[must_use]
    pub fn new(kind: PlatformKind) -> Self {
        let device = match kind {
            PlatformKind::Gb => Device::Gb(GbCheatDevice::gb()),
            PlatformKind::Gba => Device::Gba(GbaCheatDevice::new()),
        };
        Self {
            device,
            entries: Vec::new(),
        }
    }

    /// The list, in application order.
    #[must_use]
    pub fn entries(&self) -> &[CheatEntry] {
        &self.entries
    }

    /// Whether no cheat was added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Decodes and adds one line. An invalid line leaves the list unchanged.
    pub fn add(&mut self, emulator: &mut Emulator, code: &str) -> Result<(), String> {
        let line = code.trim();
        if line.is_empty() {
            return Err("the cheat code is empty".to_owned());
        }
        match &mut self.device {
            Device::Gb(device) => {
                let mut set = gb_peripherals::cheats::create_set(Some("mgba-ui"));
                if !set.add_line(line, gb_peripherals::cheats::cheat_type::AUTODETECT) {
                    return Err(format!("invalid Game Boy cheat code: {line}"));
                }
                device.add_set(set);
            }
            Device::Gba(device) => {
                let mut set = gba_cheats::GbaCheatSet::new(Some("mgba-ui"));
                if !set.add_line(line, gba_cheats::cheat_type::AUTODETECT) {
                    return Err(format!("invalid Game Boy Advance cheat code: {line}"));
                }
                let core = emulator
                    .gba_core_mut()
                    .ok_or_else(|| "the loaded cartridge is not a GBA ROM".to_owned())?;
                let mut bus = GbaBus { core };
                device.add_set(&mut bus, set);
            }
        }
        self.entries.push(CheatEntry {
            code: line.to_owned(),
            enabled: true,
        });
        Ok(())
    }

    /// Removes the entry at `index`.
    pub fn remove(&mut self, emulator: &mut Emulator, index: usize) -> Result<(), String> {
        if index >= self.entries.len() {
            return Err(format!("cheat {index} does not exist"));
        }
        match &mut self.device {
            Device::Gb(device) => {
                device.remove_set(index);
            }
            Device::Gba(device) => {
                let core = emulator
                    .gba_core_mut()
                    .ok_or_else(|| "the loaded cartridge is not a GBA ROM".to_owned())?;
                let mut bus = GbaBus { core };
                device.remove_set(&mut bus, index);
            }
        }
        self.entries.remove(index);
        Ok(())
    }

    /// Enables or disables the entry at `index`.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        let Some(entry) = self.entries.get_mut(index) else {
            return;
        };
        entry.enabled = enabled;
        match &mut self.device {
            Device::Gb(device) => device.set_enabled(index, enabled),
            Device::Gba(device) => device.set_enabled(index, enabled),
        }
    }

    /// Sets the synthetic GameShark button condition (`mCheatPressButton`).
    ///
    /// Only the Game Boy Advance cheat device evaluates button conditions; the Game Boy device
    /// has none, so this is a no-op there.
    pub fn press_button(&mut self, down: bool) {
        if let Device::Gba(device) = &mut self.device {
            device.press_button(down);
        }
    }

    /// Applies every enabled set once.
    pub fn apply(&mut self, emulator: &mut Emulator) {
        if self.entries.is_empty() {
            return;
        }
        match (&mut self.device, emulator) {
            (Device::Gb(device), Emulator::Gb(session)) => {
                let mut bus = GbBus {
                    core: &mut session.core,
                };
                for index in 0..device.sets.len() {
                    device.refresh(index, &mut bus);
                }
            }
            (Device::Gba(device), Emulator::Gba(session)) => {
                let mut bus = GbaBus {
                    core: &mut session.core,
                };
                for index in 0..device.sets.len() {
                    device.refresh(index, &mut bus);
                }
            }
            _ => {}
        }
    }
}

/// The GB core's memory as the generic cheat device sees it.
struct GbBus<'a> {
    core: &'a mut GbCore,
}

impl GbMemory for GbBus<'_> {
    fn read8(&mut self, address: u32) -> u8 {
        self.core.bus_read8(address) as u8
    }

    fn read16(&mut self, address: u32) -> u16 {
        self.core.bus_read16(address) as u16
    }

    fn read32(&mut self, address: u32) -> u32 {
        self.core.bus_read32(address)
    }

    fn write8(&mut self, address: u32, value: u8) {
        self.core.bus_write8(address, value);
    }

    fn write16(&mut self, address: u32, value: u16) {
        self.core.bus_write16(address, value);
    }

    fn write32(&mut self, address: u32, value: u32) {
        self.core.bus_write32(address, value);
    }

    fn raw_read8(&mut self, address: u32, segment: i32) -> u8 {
        self.core.raw_read8(address, segment) as u8
    }

    fn raw_read16(&mut self, address: u32, segment: i32) -> u16 {
        self.core.raw_read16(address, segment) as u16
    }

    fn raw_read32(&mut self, address: u32, segment: i32) -> u32 {
        self.core.raw_read32(address, segment)
    }

    fn raw_write8(&mut self, address: u32, segment: i32, value: u8) {
        self.core.raw_write8(address, segment, value);
    }

    fn raw_write16(&mut self, address: u32, segment: i32, value: u16) {
        self.core.raw_write16(address, segment, value);
    }

    fn raw_write32(&mut self, address: u32, segment: i32, value: u32) {
        self.core.raw_write32(address, segment, value);
    }

    fn memory_block(&mut self, address: u32) -> Option<GbMemoryBlock> {
        self.core
            .list_memory_blocks()
            .iter()
            .find(|block| address >= block.start && address <= block.end)
            .map(|block| GbMemoryBlock {
                start: block.start,
                size: block.size as u32,
                max_segment: block.max_segment,
            })
    }
}

/// The GBA board's bus as the cheat unit sees it.
struct GbaBus<'a> {
    core: &'a mut GbaCore,
}

impl GbaCheatHost for GbaBus<'_> {
    fn bus_read(&mut self, address: u32, width: i32) -> i32 {
        match width {
            1 => self.core.bus_read8(address) as i32,
            2 => self.core.bus_read16(address) as i32,
            4 => self.core.bus_read32(address) as i32,
            _ => 0,
        }
    }

    fn bus_write(&mut self, address: u32, width: i32, value: i32) {
        match width {
            1 => self.core.bus_write8(address, value as u8),
            2 => self.core.bus_write16(address, value as u16),
            4 => self.core.bus_write32(address, value as u32),
            _ => {}
        }
    }

    fn raw_read(&mut self, address: u32, _segment: i32, width: i32) -> i32 {
        match width {
            1 => i32::from(self.core.raw_read8(address, -1)),
            2 => i32::from(self.core.raw_read16(address, -1)),
            4 => self.core.raw_read32(address, -1) as i32,
            _ => 0,
        }
    }

    fn raw_write(&mut self, address: u32, _segment: i32, width: i32, value: i32) {
        match width {
            1 => self.core.raw_write8(address, -1, value as u8),
            2 => self.core.raw_write16(address, -1, value as u16),
            4 => self.core.raw_write32(address, -1, value as u32),
            _ => {}
        }
    }

    fn memory_block(&mut self, address: u32) -> Option<GbaMemoryBlock> {
        self.core
            .list_memory_blocks()
            .iter()
            .find(|block| address >= block.start && address <= block.end)
            .map(|block| GbaMemoryBlock {
                start: block.start,
                size: block.size as u32,
                max_segment: i32::from(block.max_segment),
            })
    }
}
