//! Cheat-code support for the Game Boy and Game Boy Advance runners.
//!
//! Codes are decoded by the ported cheat crates and applied once per frame, mirroring
//! `GBFrameEnded` / `GBAFrameEnded` in the C core: the `GB`/`GBA` cores expose the same
//! `bus*`/`raw*` accessors the C frontends use, so the devices do not need a second memory
//! implementation.

use gb_core::GbCore;
use gb_peripherals::cheats::{
    CheatDevice as GbCheatDevice, Memory as GbMemory, MemoryBlock as GbMemoryBlock,
};
use gba_cheats::{GbaCheatDevice, GbaCheatHost, MemoryBlock as GbaMemoryBlock};
use gba_core::GbaCore;

/// GB cheats: one set holding every `--cheat`/`--cheat-file` line.
pub struct GbCheats {
    device: GbCheatDevice,
    report: String,
}

impl GbCheats {
    /// Decodes `codes`, returning `None` when none were requested.
    pub fn parse(codes: &[String]) -> Result<Option<Self>, String> {
        if codes.is_empty() {
            return Ok(None);
        }
        let mut set = gb_peripherals::cheats::create_set(Some("mgba-pure"));
        for code in codes {
            if !set.add_line(code, gb_peripherals::cheats::cheat_type::AUTODETECT) {
                return Err(format!("invalid GB cheat code: {code}"));
            }
        }

        let mut report = format!(
            "cheats: {} code(s), {} operation(s) (GB)\n",
            set.data.lines.len(),
            set.data.list.len()
        );
        for (index, cheat) in set.data.list.iter().enumerate() {
            report.push_str(&format!(
                "cheat {index}: {:?} width {} @ 0x{:04X} = 0x{:X}\n",
                cheat.type_, cheat.width, cheat.address, cheat.operand
            ));
        }

        let mut device = GbCheatDevice::gb();
        device.add_set(set);
        Ok(Some(Self { device, report }))
    }

    /// The human-readable summary printed before the run.
    #[must_use]
    pub fn report(&self) -> &str {
        &self.report
    }

    /// Applies every enabled set, like the `GBFrameEnded` refresh loop.
    pub fn apply(&mut self, core: &mut GbCore) {
        let mut memory = GbBus { core };
        for index in 0..self.device.sets.len() {
            self.device.refresh(index, &mut memory);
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

/// GBA cheats: one set holding every `--cheat`/`--cheat-file` line.
pub struct GbaCheats {
    device: GbaCheatDevice,
    report: String,
}

impl GbaCheats {
    /// Decodes `codes`, returning `None` when none were requested.
    ///
    /// `core` is only used to install the set's hook, matching `GBACheatAddSet`; the pure
    /// executor has no breakpoint seam, so a hook-based code is still refreshed once per frame.
    pub fn parse(codes: &[String], core: &mut GbaCore) -> Result<Option<Self>, String> {
        if codes.is_empty() {
            return Ok(None);
        }
        let mut set = gba_cheats::GbaCheatSet::new(Some("mgba-pure"));
        for code in codes {
            if !set.add_line(code, gba_cheats::cheat_type::AUTODETECT) {
                return Err(format!("invalid GBA cheat code: {code}"));
            }
        }

        let mut report = format!(
            "cheats: {} code(s), {} operation(s) (GBA)\n",
            set.data.lines.len(),
            set.data.list.len()
        );
        for (index, cheat) in set.data.list.iter().enumerate() {
            report.push_str(&format!(
                "cheat {index}: {:?} width {} @ 0x{:08X} = 0x{:X}\n",
                cheat.type_, cheat.width, cheat.address, cheat.operand
            ));
        }

        let mut device = GbaCheatDevice::new();
        let mut memory = GbaBus { core };
        device.add_set(&mut memory, set);
        Ok(Some(Self { device, report }))
    }

    /// The human-readable summary printed before the run.
    #[must_use]
    pub fn report(&self) -> &str {
        &self.report
    }

    /// Applies every enabled set, like the `GBAFrameEnded` refresh loop.
    pub fn apply(&mut self, core: &mut GbaCore) {
        let mut memory = GbaBus { core };
        for index in 0..self.device.sets.len() {
            self.device.refresh(index, &mut memory);
        }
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
