//! Cheat-code support for the SDL frontend.
//!
//! Codes are decoded by the ported cheat crates (`gba-cheats`, `gb-peripherals`) and applied
//! once per frame, mirroring the `GBFrameEnded` / `GBAFrameEnded` refresh loops in the C core.
//! A cheat file uses the same one-code-per-line format as the C frontend; [`parse_file`] also
//! accepts the libretro one-line grouping the cheat devices split themselves.

use gb_core::GbCore;
use gb_peripherals::cheats::{
    CheatDevice as GbCheatDevice, Memory as GbMemory, MemoryBlock as GbMemoryBlock,
    cheat_type as gb_cheat_type,
};
use gba_cheats::{GbaCheatDevice, GbaCheatHost, MemoryBlock as GbaMemoryBlock};
use gba_core::GbaCore;

/// Splits a libretro GBA cheat string into `mCheatAddLine` lines.
///
/// `retro_cheat_set` copies the characters into a `"XXXXXXXX XXXXXXXX"` template, ending a line
/// when a space lands at index 13 or when index 17 is reached. Eight-plus-four digit
/// CodeBreaker lines therefore stay one line, while eight-plus-eight GameShark lines keep both
/// words.
#[must_use]
pub fn gba_lines(code: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = Vec::new();
    for &byte in code.as_bytes() {
        let byte = if byte == b'+' { b' ' } else { byte };
        if line.len() == 13 && byte == b' ' {
            lines.push(String::from_utf8_lossy(&line).into_owned());
            line.clear();
            continue;
        }
        if line.len() == 17 {
            lines.push(String::from_utf8_lossy(&line).into_owned());
            line.clear();
        }
        line.push(byte);
    }
    if !line.is_empty() {
        lines.push(String::from_utf8_lossy(&line).into_owned());
    }
    lines
}

/// Splits a libretro GB cheat string into lines.
///
/// The C core copies the characters into an eleven-character `"XXX-XXX-XXX"` buffer and ends a
/// line at eleven characters or at the first whitespace, so the input's own grouping is kept.
#[must_use]
pub fn gb_lines(code: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for token in code.split(|c: char| c.is_whitespace() || c == '+') {
        if token.is_empty() {
            continue;
        }
        let bytes = token.as_bytes();
        for chunk in bytes.chunks(11) {
            lines.push(String::from_utf8_lossy(chunk).into_owned());
        }
    }
    lines
}

/// GBA cheats: one set holding every `retro_cheat_set` line.
pub struct GbaCheats {
    device: GbaCheatDevice,
    has_set: bool,
}

impl Default for GbaCheats {
    fn default() -> Self {
        Self::new()
    }
}

impl GbaCheats {
    #[must_use]
    pub fn new() -> Self {
        Self {
            device: GbaCheatDevice::new(),
            has_set: false,
        }
    }

    /// Adds one libretro code and refreshes the set.
    pub fn set(&mut self, core: &mut GbaCore, enabled: bool, code: &str) {
        if !enabled {
            return;
        }
        if !self.has_set {
            let set = self.device.create_set(Some("libretro"));
            let mut memory = GbaBus { core };
            self.device.add_set(&mut memory, set);
            self.has_set = true;
        }
        let mut memory = GbaBus { core };
        for line in gba_lines(code) {
            if !self.device.sets[0].add_line(&line, gba_cheats::cheat_type::AUTODETECT) {
                continue;
            }
        }
        self.device.refresh(0, &mut memory);
    }

    /// `retro_cheat_reset`: drops every set.
    pub fn reset(&mut self) {
        self.device.clear();
        self.has_set = false;
    }

    /// Applies every enabled set, like the `GBAFrameEnded` refresh loop.
    pub fn apply(&mut self, core: &mut GbaCore) {
        if !self.has_set {
            return;
        }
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

/// GB cheats: one set holding every `retro_cheat_set` line.
pub struct GbCheats {
    device: GbCheatDevice,
    has_set: bool,
}

impl Default for GbCheats {
    fn default() -> Self {
        Self::new()
    }
}

impl GbCheats {
    #[must_use]
    pub fn new() -> Self {
        Self {
            device: GbCheatDevice::gb(),
            has_set: false,
        }
    }

    pub fn set(&mut self, core: &mut GbCore, enabled: bool, code: &str) {
        if !enabled {
            return;
        }
        if !self.has_set {
            let set = gb_peripherals::cheats::create_set(Some("libretro"));
            self.device.add_set(set);
            self.has_set = true;
        }
        for line in gb_lines(code) {
            if !self.device.sets[0].add_line(&line, gb_cheat_type::AUTODETECT) {
                continue;
            }
        }
        self.apply(core);
    }

    pub fn reset(&mut self) {
        self.device.clear();
        self.has_set = false;
    }

    pub fn apply(&mut self, core: &mut GbCore) {
        if !self.has_set {
            return;
        }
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

/// Reads a cheat file: one code per line, `#` comments and blank lines ignored.
#[must_use]
pub fn parse_file(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cheat_files_keep_codes_and_drop_comments() {
        let codes =
            parse_file("# CodeBreaker\n82000000 0001\n\n  # GameShark\nAAAAAAAA BBBBBBBB\n");
        assert_eq!(
            codes,
            vec!["82000000 0001".to_owned(), "AAAAAAAA BBBBBBBB".to_owned()]
        );
    }

    #[test]
    fn gba_lines_split_like_retro_cheat_set() {
        assert_eq!(gba_lines("820000000001"), vec!["820000000001"]);
        assert_eq!(gba_lines("82000000+0001"), vec!["82000000 0001"]);
    }

    #[test]
    fn gb_lines_keep_the_input_grouping() {
        assert_eq!(gb_lines("01FF-02FF-0 0AFF"), vec!["01FF-02FF-0", "0AFF"]);
    }
}
