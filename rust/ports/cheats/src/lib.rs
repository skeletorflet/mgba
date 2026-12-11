#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's core cheat device (`src/core/cheats.c`).
//!
//! The C device owns a list of [`CheatSet`]s and applies the selected set's [`Cheat`] list to
//! emulator memory. Code lines are decoded by a platform-specific [`CheatSetKind`]; this crate
//! ships the GBA (`gba`) and GB (`gb`) kinds, matching `src/gba/cheats.c` and `src/gb/cheats.c`
//! together with their format parsers. Memory access goes through the [`Memory`] trait, the same
//! `busRead*`/`rawRead*` split the C uses.
//!
//! ROM patches are bookkept in [`CheatDevice::unpatched_memory`] exactly like the C table: the
//! first patch to an address remembers the original value, later patches reference-count it and
//! the value is restored when the last reference is removed.
//!
//! The C set callbacks that take the device (`add`, `remove`, `refresh`) are modelled without it:
//! installing GBA breakpoints is the emulator core's job and is stubbed out in the oracle too.

use std::any::Any;
use std::collections::HashMap;

pub mod gb;
pub mod gba;
mod gbk;
mod hex;

use hex::{MAX_LINE_LENGTH, is_space, parse_quoted_string, parse_ulong, rtrim, starts_with_bytes};

/// `M_CHEAT_DEVICE_ID`.
pub const CHEAT_DEVICE_ID: u32 = 0xABADC0DE;
/// `MAX_CHEATS`, the libretro format's upper bound.
pub const MAX_CHEATS: usize = 1000;
/// `MAX_LINE_LENGTH`, the line buffer used by the file parsers.
pub const CHEAT_LINE_LENGTH: usize = MAX_LINE_LENGTH;

/// `enum mCheatType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum CheatType {
    /// `CHEAT_ASSIGN`.
    #[default]
    Assign = 0,
    /// `CHEAT_ASSIGN_INDIRECT`.
    AssignIndirect = 1,
    /// `CHEAT_AND`.
    And = 2,
    /// `CHEAT_ADD`.
    Add = 3,
    /// `CHEAT_SUB`.
    Sub = 4,
    /// `CHEAT_OR`.
    Or = 5,
    /// `CHEAT_IF_EQ`.
    IfEq = 6,
    /// `CHEAT_IF_NE`.
    IfNe = 7,
    /// `CHEAT_IF_LT`.
    IfLt = 8,
    /// `CHEAT_IF_GT`.
    IfGt = 9,
    /// `CHEAT_IF_LE`.
    IfLe = 10,
    /// `CHEAT_IF_GE`.
    IfGe = 11,
    /// `CHEAT_IF_ULT`.
    IfUlt = 12,
    /// `CHEAT_IF_UGT`.
    IfUgt = 13,
    /// `CHEAT_IF_AND`.
    IfAnd = 14,
    /// `CHEAT_IF_LAND`.
    IfLand = 15,
    /// `CHEAT_IF_NAND`.
    IfNand = 16,
    /// `CHEAT_IF_BUTTON`.
    IfButton = 17,
    /// `CHEAT_NEVER`.
    Never = 18,
}

/// `struct mCheat`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cheat {
    /// Operation to perform.
    pub type_: CheatType,
    /// Access width in bytes: 1, 2 or 4.
    pub width: i32,
    /// Address of the operation.
    pub address: u32,
    /// Constant operand.
    pub operand: u32,
    /// Number of iterations.
    pub repeat: u32,
    /// Number of lines to skip when a block condition fails.
    pub negative_repeat: u32,
    /// Per-iteration address delta.
    pub address_offset: i32,
    /// Per-iteration operand delta.
    pub operand_offset: i32,
}

impl Default for Cheat {
    fn default() -> Self {
        Self {
            type_: CheatType::Assign,
            width: 0,
            address: 0,
            operand: 0,
            repeat: 0,
            negative_repeat: 0,
            address_offset: 0,
            operand_offset: 0,
        }
    }
}

/// `struct mCheatPatch`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheatPatch {
    /// Address in the core's address space.
    pub address: u32,
    /// Segment the patch was applied to, or -1 while unknown.
    pub segment: i32,
    /// Value to write.
    pub value: u32,
    /// Access width in bytes.
    pub width: i32,
    /// Whether the patch is currently applied.
    pub applied: bool,
    /// Expected original value when `check` is set.
    pub check_value: u32,
    /// Whether to search segments for `check_value` before patching.
    pub check: bool,
}

/// One memory block reported by a core, as used by ROM patch segment detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBlock {
    /// First address of the block.
    pub start: u32,
    /// Size of the block in bytes.
    pub size: u32,
    /// Number of segments in the block.
    pub max_segment: u16,
}

/// Emulator memory used by [`CheatDevice::refresh`].
///
/// The bus accessors correspond to `mCore::busRead*`/`busWrite*`; the raw accessors to
/// `mCore::rawRead*`/`rawWrite*`. The defaults forward raw access to the bus so a minimal fake
/// only has to implement the six bus methods.
pub trait Memory {
    /// Reads one byte from the bus.
    fn read8(&mut self, address: u32) -> u8;
    /// Reads a little-endian halfword from the bus.
    fn read16(&mut self, address: u32) -> u16;
    /// Reads a little-endian word from the bus.
    fn read32(&mut self, address: u32) -> u32;
    /// Writes one byte to the bus.
    fn write8(&mut self, address: u32, value: u8);
    /// Writes a little-endian halfword to the bus.
    fn write16(&mut self, address: u32, value: u16);
    /// Writes a little-endian word to the bus.
    fn write32(&mut self, address: u32, value: u32);

    /// Reads one byte from a raw segment.
    fn raw_read8(&mut self, address: u32, _segment: i32) -> u8 {
        self.read8(address)
    }
    /// Reads a little-endian halfword from a raw segment.
    fn raw_read16(&mut self, address: u32, _segment: i32) -> u16 {
        self.read16(address)
    }
    /// Reads a little-endian word from a raw segment.
    fn raw_read32(&mut self, address: u32, _segment: i32) -> u32 {
        self.read32(address)
    }
    /// Writes one byte to a raw segment.
    fn raw_write8(&mut self, address: u32, _segment: i32, value: u8) {
        self.write8(address, value);
    }
    /// Writes a little-endian halfword to a raw segment.
    fn raw_write16(&mut self, address: u32, _segment: i32, value: u16) {
        self.write16(address, value);
    }
    /// Writes a little-endian word to a raw segment.
    fn raw_write32(&mut self, address: u32, _segment: i32, value: u32) {
        self.write32(address, value);
    }

    /// Finds the mapped memory block containing `address`, like `mCoreGetMemoryBlockInfo`.
    fn memory_block(&mut self, _address: u32) -> Option<MemoryBlock> {
        None
    }
}

/// The shared state of an `mCheatSet`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CheatSetData {
    /// Parsed operations.
    pub list: Vec<Cheat>,
    /// ROM patches.
    pub rom_patches: Vec<CheatPatch>,
    /// Source lines, in insertion order.
    pub lines: Vec<String>,
    /// Set name.
    pub name: Option<String>,
    /// Whether the set is enabled.
    pub enabled: bool,
}

impl CheatSetData {
    fn new() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }
}

/// Platform-specific behavior of a cheat set.
///
/// Implementations decode code lines into the shared [`CheatSetData`] and may keep extra state
/// (`gsaVersion`, CodeBreaker seeds, ...). `copy_properties` receives the old set so a GBA set
/// can copy its decoder state.
pub trait CheatSetKind: Any {
    /// Mirrors `mCheatSet::deinit`.
    fn deinit(&mut self) {}
    /// Mirrors `mCheatSet::add`.
    fn add(&mut self) {}
    /// Mirrors `mCheatSet::remove`.
    fn remove(&mut self) {}
    /// Mirrors `mCheatSet::addLine`; returns whether the line was accepted.
    fn add_line(&mut self, set: &mut CheatSetData, line: &str, type_: i32) -> bool;
    /// Mirrors `mCheatSet::copyProperties` when a new set follows an old one.
    fn copy_properties(&mut self, _old: &CheatSet) {}
    /// Mirrors `mCheatSet::parseDirectives`.
    fn parse_directives(&mut self, _directives: &[String]) {}
    /// Mirrors `mCheatSet::dumpDirectives`.
    fn dump_directives(&mut self, _directives: &mut Vec<String>) {}
    /// Mirrors `mCheatSet::refresh`.
    fn refresh(&mut self) {}
    /// Downcast support for [`CheatSetKind::copy_properties`].
    fn as_any(&self) -> &dyn Any;
}

/// `struct mCheatSet`.
pub struct CheatSet {
    /// Shared set state.
    pub data: CheatSetData,
    /// Platform parser and decoder state.
    pub kind: Box<dyn CheatSetKind>,
}

impl CheatSet {
    /// Creates a set with `kind` and an optional name.
    #[must_use]
    pub fn new(name: Option<&str>, kind: Box<dyn CheatSetKind>) -> Self {
        Self {
            data: CheatSetData {
                name: name.map(str::to_owned),
                ..CheatSetData::new()
            },
            kind,
        }
    }

    /// Renames the set; `None` clears the name.
    pub fn rename(&mut self, name: Option<&str>) {
        self.data.name = name.map(str::to_owned);
    }

    /// `mCheatAddLine`: decodes `line` and records it on success.
    pub fn add_line(&mut self, line: &str, type_: i32) -> bool {
        if !self.kind.add_line(&mut self.data, line, type_) {
            return false;
        }
        self.data.lines.push(line.to_owned());
        true
    }

    /// Calls `copyProperties` on this set using `old` as the previous set.
    pub fn copy_properties_from(&mut self, old: &CheatSet) {
        let Self { kind, .. } = self;
        kind.copy_properties(old);
    }

    /// Passes the accumulated file directives to the platform parser.
    pub fn parse_directives(&mut self, directives: &[String]) {
        self.kind.parse_directives(directives);
    }

    /// Appends this set's directives to `directives`, like `dumpDirectives`.
    pub fn dump_directives(&mut self, directives: &mut Vec<String>) {
        self.kind.dump_directives(directives);
    }

    /// Frees platform resources, like `mCheatSetDeinit`.
    pub fn deinit(&mut self) {
        self.kind.deinit();
    }
}

/// Bookkeeping entry for a patched address, mirroring `struct mCheatPatchedMem`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatchedMem {
    /// Value before the first patch.
    pub original_value: u32,
    /// Number of applied patches for this address.
    pub refs: i32,
    /// Whether the patched bytes may differ from the stored patch value.
    pub dirty: bool,
}

/// Creates the platform-specific set used by the file parsers, mirroring `createSet`.
pub type SetFactory = Box<dyn Fn(Option<&str>) -> CheatSet>;

/// `struct mCheatDevice`.
pub struct CheatDevice {
    /// `id`, normally [`CHEAT_DEVICE_ID`].
    pub id: u32,
    /// Owned cheat sets.
    pub sets: Vec<CheatSet>,
    /// Original values of patched addresses, keyed like `_patchMakeKey`.
    pub unpatched_memory: HashMap<u32, PatchedMem>,
    /// Whether [`CheatDevice::autosave`] should write.
    pub autosave: bool,
    /// State of the synthetic button condition.
    pub button_down: bool,
    create_set: SetFactory,
}

impl CheatDevice {
    /// Creates a device with the given set factory.
    #[must_use]
    pub fn new(create_set: SetFactory) -> Self {
        Self {
            id: CHEAT_DEVICE_ID,
            sets: Vec::new(),
            unpatched_memory: HashMap::new(),
            autosave: false,
            button_down: false,
            create_set,
        }
    }

    /// Creates a device whose sets decode GBA codes.
    #[must_use]
    pub fn gba() -> Self {
        Self::new(Box::new(gba::new))
    }

    /// Creates a device whose sets decode GB codes.
    #[must_use]
    pub fn gb() -> Self {
        Self::new(Box::new(gb::new))
    }

    /// Creates a new set through the factory.
    #[must_use]
    pub fn create_set(&self, name: Option<&str>) -> CheatSet {
        (self.create_set)(name)
    }

    /// `mCheatAddSet`: takes ownership of `set` and runs its add callback.
    pub fn add_set(&mut self, set: CheatSet) {
        self.sets.push(set);
        if let Some(set) = self.sets.last_mut() {
            set.kind.add();
        }
    }

    /// `mCheatRemoveSet`: removes the set at `index` without freeing it.
    pub fn remove_set(&mut self, index: usize) -> Option<CheatSet> {
        if index >= self.sets.len() {
            return None;
        }
        let mut set = self.sets.remove(index);
        set.kind.remove();
        Some(set)
    }

    /// `mCheatDeviceClear`: deinitializes and drops every set.
    pub fn clear(&mut self) {
        for set in &mut self.sets {
            set.deinit();
        }
        self.sets.clear();
    }

    /// `mCheatDeviceInit`: announces every owned set to the platform.
    pub fn init(&mut self) {
        for set in &mut self.sets {
            set.kind.add();
        }
    }

    /// `mCheatDeviceDeinit`: retires every owned set in reverse order.
    pub fn deinit(&mut self) {
        for set in self.sets.iter_mut().rev() {
            set.kind.remove();
        }
    }

    /// `mCheatPressButton`.
    pub fn press_button(&mut self, down: bool) {
        self.button_down = down;
    }

    /// Enables or disables the set at `index`.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(set) = self.sets.get_mut(index) {
            set.data.enabled = enabled;
        }
    }

    /// `mCheatRefresh`: applies one set to `memory`.
    pub fn refresh(&mut self, index: usize, memory: &mut dyn Memory) {
        if index >= self.sets.len() {
            return;
        }
        let Self {
            sets,
            unpatched_memory,
            button_down,
            ..
        } = self;
        let set = &mut sets[index];
        if set.data.enabled {
            patch_rom(memory, &mut set.data, unpatched_memory);
        }
        set.kind.refresh();
        if !set.data.enabled {
            unpatch_rom(memory, &mut set.data, unpatched_memory);
            return;
        }

        let button_down = *button_down;
        let mut else_loc = 0usize;
        let mut end_loc = 0usize;
        let n_codes = set.data.list.len();
        let mut i = 0usize;
        while i < n_codes {
            let cheat = set.data.list[i];
            let mut value: i32 = 0;
            let mut operand = cheat.operand as i32;
            let mut operations_remaining = cheat.repeat;
            let mut address = cheat.address;
            let mut perform_assignment = false;
            let mut condition = true;
            let mut condition_remaining: i32 = 0;
            let mut negative_condition_remaining: i32 = 0;

            while operations_remaining != 0 {
                match cheat.type_ {
                    CheatType::Assign => {
                        value = operand;
                        perform_assignment = true;
                    }
                    CheatType::AssignIndirect => {
                        value = operand;
                        address =
                            read_mem(memory, address, 4).wrapping_add(cheat.address_offset) as u32;
                        perform_assignment = true;
                    }
                    CheatType::And => {
                        value = read_mem(memory, address, cheat.width) & operand;
                        perform_assignment = true;
                    }
                    CheatType::Add => {
                        value = read_mem(memory, address, cheat.width).wrapping_add(operand);
                        perform_assignment = true;
                    }
                    CheatType::Sub => {
                        value = read_mem(memory, address, cheat.width).wrapping_sub(operand);
                        perform_assignment = true;
                    }
                    CheatType::Or => {
                        value = read_mem(memory, address, cheat.width) | operand;
                        perform_assignment = true;
                    }
                    CheatType::IfEq => {
                        condition = read_mem(memory, address, cheat.width) == operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfNe => {
                        condition = read_mem(memory, address, cheat.width) != operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfLt => {
                        condition = read_mem(memory, address, cheat.width) < operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfGt => {
                        condition = read_mem(memory, address, cheat.width) > operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfLe => {
                        condition = read_mem(memory, address, cheat.width) <= operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfGe => {
                        condition = read_mem(memory, address, cheat.width) >= operand;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfUlt => {
                        condition =
                            (read_mem(memory, address, cheat.width) as u32) < (operand as u32);
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfUgt => {
                        condition =
                            (read_mem(memory, address, cheat.width) as u32) > (operand as u32);
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfAnd => {
                        condition = read_mem(memory, address, cheat.width) & operand != 0;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfLand => {
                        condition = read_mem(memory, address, cheat.width) != 0 && operand != 0;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfNand => {
                        condition = read_mem(memory, address, cheat.width) & operand == 0;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::IfButton => {
                        condition = button_down;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                    CheatType::Never => {
                        condition = false;
                        condition_remaining = cheat.repeat as i32;
                        negative_condition_remaining = cheat.negative_repeat as i32;
                        operations_remaining = 1;
                    }
                }

                if perform_assignment {
                    write_mem(memory, address, cheat.width, value);
                }

                address = address.wrapping_add(cheat.address_offset as u32);
                operand = operand.wrapping_add(cheat.operand_offset);
                operations_remaining -= 1;
            }

            if else_loc != 0 && i == else_loc {
                i = end_loc;
                end_loc = 0;
            }
            if condition_remaining > 0 && !condition {
                i = add_signed(i, condition_remaining);
            } else if negative_condition_remaining > 0 {
                else_loc = add_signed(i, condition_remaining);
                end_loc = add_signed(else_loc, negative_condition_remaining);
            }
            i = i.wrapping_add(1);
        }
    }

    /// `mCheatAutosave`: writes the cheat file when autosave is enabled.
    pub fn autosave(&mut self, file: &mut dyn CheatFile) {
        if !self.autosave {
            return;
        }
        self.save_file(file);
    }

    /// `mCheatParseFile`.
    pub fn parse_file(&mut self, file: &mut dyn CheatFile) -> bool {
        let mut buffer = [0u8; MAX_LINE_LENGTH];
        let mut set: Option<CheatSet> = None;
        let mut next_disabled = false;
        let mut directives: Vec<String> = Vec::new();

        loop {
            let bytes_read = file.read_line(&mut buffer);
            if bytes_read < 0 {
                return false;
            }
            let len = bytes_read as usize;
            let line = rtrim(&buffer[..len]);
            if len == 0 {
                break;
            }
            let mut i = 0;
            while i < line.len() && is_space(line[i]) {
                i += 1;
            }
            match line.get(i).copied().unwrap_or(0) {
                b'#' => {
                    let mut start = i + 1;
                    while start < line.len() && is_space(line[start]) {
                        start += 1;
                    }
                    let name = String::from_utf8_lossy(&line[start..]).into_owned();
                    let mut new_set = self.create_set(Some(&name));
                    new_set.data.enabled = !next_disabled;
                    next_disabled = false;
                    if let Some(old) = set.take() {
                        self.add_set(old);
                        if let Some(old) = self.sets.last() {
                            new_set.copy_properties_from(old);
                        }
                    }
                    new_set.parse_directives(&directives);
                    set = Some(new_set);
                }
                b'!' => {
                    let mut start = i + 1;
                    while start < line.len() && is_space(line[start]) {
                        start += 1;
                    }
                    let directive = &line[start..];
                    if directive.eq_ignore_ascii_case(b"disabled") {
                        next_disabled = true;
                    } else if directive.eq_ignore_ascii_case(b"reset") {
                        directives.clear();
                    } else {
                        directives.push(String::from_utf8_lossy(directive).into_owned());
                    }
                }
                _ => {
                    if set.is_none() {
                        if line.starts_with(b"cheats = ") {
                            file.seek_start();
                            return self.parse_libretro_file(file);
                        }
                        if line.first() == Some(&b'[') {
                            file.seek_start();
                            return self.parse_ezf_file(file);
                        }
                        let mut new_set = self.create_set(None);
                        new_set.data.enabled = !next_disabled;
                        next_disabled = false;
                        set = Some(new_set);
                    }
                    let line = String::from_utf8_lossy(line).into_owned();
                    if let Some(set) = set.as_mut() {
                        set.add_line(&line, 0);
                    }
                }
            }
        }
        if let Some(set) = set {
            self.add_set(set);
        }
        true
    }

    /// `mCheatParseLibretroFile`.
    pub fn parse_libretro_file(&mut self, file: &mut dyn CheatFile) -> bool {
        let mut buffer = [0u8; MAX_LINE_LENGTH];
        let mut start_found = false;
        loop {
            let bytes_read = file.read_line(&mut buffer);
            if bytes_read < 0 {
                return false;
            }
            let len = bytes_read as usize;
            if len == 0 {
                break;
            }
            let line = &buffer[..len];
            if line.first() == Some(&b'\n') {
                continue;
            }
            if !starts_with_bytes(line, b"cheat", 5) {
                return false;
            }
            let rest = &line[5..];
            let Some(underscore) = rest.iter().position(|&byte| byte == b'_') else {
                if !start_found && line.get(5) == Some(&b's') {
                    start_found = true;
                    let Some(eq) = line[6..].iter().position(|&byte| byte == b'=') else {
                        return false;
                    };
                    let mut value = &line[6 + eq + 1..];
                    while value.first().is_some_and(|byte| is_space(*byte)) {
                        value = &value[1..];
                    }
                    let (count, consumed) = parse_ulong(value);
                    if consumed < value.len() && !is_space(value[consumed]) {
                        return false;
                    }
                    if count > MAX_CHEATS as u64 {
                        return false;
                    }
                    while count as usize > self.sets.len() {
                        let set = self.create_set(None);
                        self.add_set(set);
                    }
                    continue;
                }
                return false;
            };
            let (index, consumed) = parse_ulong(&rest[..underscore]);
            if consumed != underscore {
                return false;
            }
            let after = &rest[underscore + 1..];
            let Some(eq) = after.iter().position(|&byte| byte == b'=') else {
                return false;
            };
            let mut value = &after[eq + 1..];
            while value.first().is_some_and(|byte| is_space(*byte)) {
                value = &value[1..];
            }
            if index >= self.sets.len() as u64 {
                return false;
            }
            let index = index as usize;
            let key = &after[..eq];
            if key.starts_with(b"desc") {
                let parsed = parse_quoted_string(value).unwrap_or_default();
                let name = String::from_utf8_lossy(&parsed).into_owned();
                self.sets[index].rename(Some(&name));
            } else if key.starts_with(b"enable") {
                self.sets[index].data.enabled = value.starts_with(b"true\n");
            } else if key.starts_with(b"code") {
                let parsed = parse_quoted_string(value).unwrap_or_default();
                let mut current = parsed.as_slice();
                while let Some(plus) = current.iter().position(|&byte| byte == b'+') {
                    let part = String::from_utf8_lossy(&current[..plus]).into_owned();
                    self.sets[index].add_line(&part, 0);
                    current = &current[plus + 1..];
                }
                let part = String::from_utf8_lossy(current).into_owned();
                self.sets[index].add_line(&part, 0);

                let (left, right) = self.sets.split_at_mut(index + 1);
                let old = &left[index];
                for set in right {
                    set.copy_properties_from(old);
                }
            }
        }
        true
    }

    /// `mCheatParseEZFChtFile`.
    pub fn parse_ezf_file(&mut self, file: &mut dyn CheatFile) -> bool {
        let mut buffer = [0u8; MAX_LINE_LENGTH];
        let mut name = [0u8; MAX_LINE_LENGTH];
        let mut name_len = 0usize;
        loop {
            let bytes_read = file.read_line(&mut buffer);
            if bytes_read < 0 {
                return false;
            }
            let len = bytes_read as usize;
            if len == 0 {
                break;
            }
            let mut line = buffer[..len].to_vec();
            if line.first() == Some(&b'\n')
                || (line.len() >= 2 && line[0] == b'\r' && line[1] == b'\n')
            {
                continue;
            }
            if line[0] == b'[' {
                if line.starts_with(b"[GameInfo]") {
                    break;
                }
                let Some(end) = line.iter().position(|&byte| byte == b']') else {
                    return false;
                };
                let converted = gbk::gbk_to_utf8(&line[1..end]);
                let copy = converted.len().min(name.len() - 1);
                name[..copy].copy_from_slice(&converted[..copy]);
                name[copy..copy + 1].fill(0);
                name_len = name
                    .iter()
                    .position(|&byte| byte == 0)
                    .unwrap_or(name.len());
                continue;
            }
            let Some(eq) = line.iter().position(|&byte| byte == b'=') else {
                continue;
            };
            if !starts_with_bytes(&line, b"ON", eq) {
                let subname = gbk::gbk_to_utf8(&line[..eq]);
                if !subname.is_empty() {
                    let suffix = format!(": {}", String::from_utf8_lossy(&subname));
                    let capacity = MAX_LINE_LENGTH - name_len - 1;
                    let bytes = suffix.as_bytes();
                    let copy = bytes.len().min(capacity.saturating_sub(1));
                    name[name_len..name_len + copy].copy_from_slice(&bytes[..copy]);
                    name[name_len + copy] = 0;
                }
            }
            let name_end = name
                .iter()
                .position(|&byte| byte == 0)
                .unwrap_or(name.len());
            let set_name = String::from_utf8_lossy(&name[..name_end]).into_owned();
            let mut set = self.create_set(Some(&set_name));
            set.data.enabled = false;
            self.add_set(set);
            name[name_len] = 0;

            let mut game_ptr: u32 = 0;
            let mut hex_value: u32 = 0;
            let mut pos = eq + 1;
            loop {
                let c0 = line.get(pos).copied().unwrap_or(0);
                let c1 = line.get(pos + 1).copied().unwrap_or(0);
                if c0 == b'\r' || c1 == b'\n' {
                    break;
                }
                if pos == line.len() || c0 == 0 {
                    let bytes_read = file.read_line(&mut buffer);
                    if bytes_read < 0 {
                        return false;
                    }
                    if bytes_read == 0 {
                        break;
                    }
                    line = buffer[..bytes_read as usize].to_vec();
                    pos = 0;
                    continue;
                }
                match c0 {
                    b',' => {
                        if game_ptr == 0 {
                            game_ptr = hex_value;
                            if hex_value < 0x40000 {
                                game_ptr += 0x02000000;
                            } else {
                                game_ptr += 0x03000000 - 0x40000;
                            }
                        } else {
                            if hex_value > 0xFF {
                                return false;
                            }
                            self.add_ezf_line(game_ptr, hex_value);
                            game_ptr += 1;
                        }
                        hex_value = 0;
                    }
                    b';' => {
                        if hex_value > 0xFF {
                            return false;
                        }
                        self.add_ezf_line(game_ptr, hex_value);
                        hex_value = 0;
                        game_ptr = 0;
                    }
                    _ => {
                        let Some(digit) = hex::hex_digit(c0) else {
                            return false;
                        };
                        hex_value = (hex_value << 4) | u32::from(digit);
                    }
                }
                pos += 1;
            }
            if game_ptr != 0 {
                if hex_value > 0xFF {
                    return false;
                }
                self.add_ezf_line(game_ptr, hex_value);
            }
        }
        true
    }

    fn add_ezf_line(&mut self, address: u32, value: u32) {
        let line = format!("{address:08X}:{value:02X}");
        if let Some(set) = self.sets.last_mut() {
            set.add_line(&line, 0);
        }
    }

    /// `mCheatSaveFile`.
    pub fn save_file(&mut self, file: &mut dyn CheatFile) -> bool {
        let mut directives: Vec<String> = Vec::new();
        for set in &mut self.sets {
            set.dump_directives(&mut directives);
            if !set.data.enabled {
                file.write(b"!disabled\n");
            }
            for directive in &directives {
                let mut buffer = [0u8; 64];
                let text = format!("!{directive}\n");
                let copy = text.len().min(buffer.len() - 2);
                buffer[..copy].copy_from_slice(&text.as_bytes()[..copy]);
                let len = text.len();
                if len > 1 {
                    let write_len = len.min(buffer.len());
                    file.write(&buffer[..write_len]);
                }
            }
            file.write(b"# ");
            if let Some(name) = &set.data.name {
                file.write(name.as_bytes());
            }
            file.write(b"\n");
            for line in &set.data.lines {
                file.write(line.as_bytes());
                file.write(b"\n");
            }
        }
        true
    }
}

impl Drop for CheatDevice {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A file the cheat parser can read and the writer can write, mirroring `struct VFile`.
pub trait CheatFile {
    /// Reads one line including its newline, NUL-terminated in `buffer`.
    ///
    /// Returns the number of bytes read, 0 at end of file, or a negative value on error.
    fn read_line(&mut self, buffer: &mut [u8]) -> isize;
    /// Appends bytes.
    fn write(&mut self, data: &[u8]);
    /// Rewinds to the start of the file.
    fn seek_start(&mut self);
}

fn add_signed(value: usize, offset: i32) -> usize {
    (value as i64 + i64::from(offset)) as usize
}

fn read_mem(memory: &mut dyn Memory, address: u32, width: i32) -> i32 {
    match width {
        1 => i32::from(memory.read8(address)),
        2 => i32::from(memory.read16(address)),
        4 => memory.read32(address) as i32,
        _ => 0,
    }
}

fn read_mem_segment(memory: &mut dyn Memory, address: u32, segment: i32, width: i32) -> i32 {
    match width {
        1 => i32::from(memory.raw_read8(address, segment)),
        2 => i32::from(memory.raw_read16(address, segment)),
        4 => memory.raw_read32(address, segment) as i32,
        _ => 0,
    }
}

fn write_mem(memory: &mut dyn Memory, address: u32, width: i32, value: i32) {
    match width {
        1 => memory.write8(address, value as u8),
        2 => memory.write16(address, value as u16),
        4 => memory.write32(address, value as u32),
        _ => {}
    }
}

fn write_mem_segment(memory: &mut dyn Memory, address: u32, segment: i32, width: i32, value: i32) {
    match width {
        1 => memory.raw_write8(address, segment, value as u8),
        2 => memory.raw_write16(address, segment, value as u16),
        4 => memory.raw_write32(address, segment, value as u32),
        _ => {}
    }
}

fn patch_key(patch: &CheatPatch) -> u32 {
    // NB: this assumes patches have only one valid size per platform.
    let mut key = patch.address;
    match patch.width {
        2 => key >>= 1,
        4 => key >>= 2,
        _ => {}
    }
    if patch.segment > 0 {
        key |= (patch.segment as u32) << 16;
    }
    key
}

fn patch_rom(
    memory: &mut dyn Memory,
    data: &mut CheatSetData,
    unpatched_memory: &mut HashMap<u32, PatchedMem>,
) {
    for patch in &mut data.rom_patches {
        let mut segment: i32 = -1;
        if patch.check && patch.segment < 0 {
            let Some(block) = memory.memory_block(patch.address) else {
                continue;
            };
            let mut found = false;
            for candidate in 0..i32::from(block.max_segment) {
                let value = read_mem_segment(memory, patch.address, candidate, patch.width) as u32;
                if value == patch.check_value {
                    segment = candidate;
                    found = true;
                    break;
                }
            }
            if !found {
                continue;
            }
        }
        patch.segment = segment;

        let key = patch_key(patch);
        if let Some(patch_data) = unpatched_memory.get_mut(&key) {
            if !patch.applied {
                patch_data.refs += 1;
                patch_data.dirty = true;
            } else if !patch_data.dirty {
                continue;
            }
        } else {
            let original_value =
                read_mem_segment(memory, patch.address, segment, patch.width) as u32;
            unpatched_memory.insert(
                key,
                PatchedMem {
                    original_value,
                    refs: 1,
                    dirty: false,
                },
            );
        }
        write_mem_segment(
            memory,
            patch.address,
            segment,
            patch.width,
            patch.value as i32,
        );
        patch.applied = true;
    }
}

fn unpatch_rom(
    memory: &mut dyn Memory,
    data: &mut CheatSetData,
    unpatched_memory: &mut HashMap<u32, PatchedMem>,
) {
    for patch in &mut data.rom_patches {
        if !patch.applied {
            continue;
        }
        let key = patch_key(patch);
        let mut remove = false;
        let mut original_value = 0u32;
        if let Some(patch_data) = unpatched_memory.get_mut(&key) {
            patch_data.refs -= 1;
            patch_data.dirty = true;
            if patch_data.refs <= 0 {
                original_value = patch_data.original_value;
                remove = true;
            }
        }
        if remove {
            write_mem_segment(
                memory,
                patch.address,
                patch.segment,
                patch.width,
                original_value as i32,
            );
            unpatched_memory.remove(&key);
        }
        patch.applied = false;
    }
}

/// Returns the bit mask used by the C parsers' `0xFFFFFFFFU >> ((4 - width) * 8)`.
///
/// The C expression is undefined for widths above 4; x86 masks the shift count, which yields
/// `0xFFFFFFFF` for a width of 8. Reproducing that keeps the PARv3 parser well-defined.
pub(crate) fn width_mask(width: i32) -> u32 {
    if width >= 4 {
        u32::MAX
    } else {
        u32::MAX >> ((4 - width) * 8)
    }
}
