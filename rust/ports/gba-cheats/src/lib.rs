#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's GBA cheat unit (`src/gba/cheats.c`) and its format parsers
//! (`src/gba/cheats/{gameshark,codebreaker,parv3}.c`).
//!
//! A [`GbaCheatSet`] decodes GameShark Advance, CodeBreaker, Action Replay, VBA and
//! auto-detected lines into a list of [`Cheat`] operations plus a list of [`CheatPatch`] ROM
//! patches. [`GbaCheatDevice`] owns the sets, reference-counts patched memory and applies the
//! operation list. Everything that touches the emulated machine — bus and raw memory access,
//! memory-block lookup, save media and CPU breakpoints — lives behind [`GbaCheatHost`].
//!
//! ROM patches are bookkept exactly like the C `unpatchedMemory` table: the first patch to an
//! address remembers the original value, later patches reference-count it, and the value is
//! restored when the last reference is removed. A patch with `check` set searches the segments
//! reported by [`GbaCheatHost::memory_block`] for its expected original value first.
//!
//! Patches that target the SRAM/EEPROM address window go through the save-media hooks
//! ([`GbaCheatHost::savedata_read`] and [`GbaCheatHost::savedata_write`]) instead of raw memory,
//! so ports can implement EEPROM/Flash patching without a memory-mapped save buffer.

use std::cell::Cell;
use std::collections::HashMap;

pub mod gba_decoder;
mod hex;

pub use gba_decoder::{
    COMPLETE, address_is_real, cheat_type, game_shark_probability, gsa_version, par_probability,
};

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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

/// One memory block reported by the machine, as used by ROM patch segment detection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryBlock {
    /// First address of the block.
    pub start: u32,
    /// Size of the block in bytes.
    pub size: u32,
    /// Number of segments in the block.
    pub max_segment: i32,
}

/// Emulated machine used by [`GbaCheatDevice::refresh`].
///
/// Widths are the C cheat widths: 1, 2 or 4 bytes; any other width reads as zero and writes
/// nothing, matching the C `switch` fall-through.
///
/// `bus_*` corresponds to `mCore::busRead*`/`busWrite*` and is used by the operation list.
/// `raw_*` corresponds to `mCore::rawRead*`/`rawWrite*` and is used for ROM patches. Save-media
/// hooks cover addresses in the SRAM/EEPROM window (0x0E...... and 0x0F......); their default
/// implementations forward to raw access, which is what a GBA core's raw access does for the
/// memory-mapped SRAM.
pub trait GbaCheatHost {
    /// Reads `width` bytes from the bus.
    fn bus_read(&mut self, address: u32, width: i32) -> i32;
    /// Writes `width` bytes to the bus.
    fn bus_write(&mut self, address: u32, width: i32, value: i32);
    /// Reads `width` bytes from raw memory at `address` in `segment`.
    fn raw_read(&mut self, address: u32, segment: i32, width: i32) -> i32;
    /// Writes `width` bytes to raw memory at `address` in `segment`.
    fn raw_write(&mut self, address: u32, segment: i32, width: i32, value: i32);

    /// Reads `width` bytes from save media.
    fn savedata_read(&mut self, address: u32, width: i32) -> i32 {
        self.raw_read(address, -1, width)
    }
    /// Writes `width` bytes to save media.
    fn savedata_write(&mut self, address: u32, width: i32, value: i32) {
        self.raw_write(address, -1, width, value);
    }

    /// Finds the mapped memory block containing `address`, like `mCoreGetMemoryBlockInfo`.
    fn memory_block(&mut self, _address: u32) -> Option<MemoryBlock> {
        None
    }

    /// `GBASetBreakpoint`: installs a hook and may rewrite the opcode at the hook.
    fn set_breakpoint(&mut self, _address: u32, _mode: i32, _opcode: &mut u32) {}
    /// `GBAClearBreakpoint`: removes a hook.
    fn clear_breakpoint(&mut self, _address: u32, _mode: i32, _opcode: u32) {}
}

/// `struct GBACheatHook`, shared between copied sets.
#[derive(Debug)]
pub struct GbaHook {
    /// Hook address.
    pub address: u32,
    /// CPU mode.
    pub mode: i32,
    /// Opcode patched in by the host.
    pub patched_opcode: Cell<u32>,
    /// Reference count, like `hook->refs`.
    pub refs: Cell<usize>,
    /// Number of times the breakpoint is live.
    pub reentries: Cell<usize>,
}

/// Shared set contents, equivalent to the `mCheatSet` fields the GBA unit uses.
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

/// A GBA cheat set: `struct GBACheatSet`.
pub struct GbaCheatSet {
    /// Shared set state.
    pub data: CheatSetData,
    /// Format decoder state.
    pub decoder: gba_decoder::GbaDecoder,
}

impl GbaCheatSet {
    /// Creates an enabled set with an optional name.
    #[must_use]
    pub fn new(name: Option<&str>) -> Self {
        Self {
            data: CheatSetData {
                name: name.map(str::to_owned),
                ..CheatSetData::new()
            },
            decoder: gba_decoder::GbaDecoder::default(),
        }
    }

    /// `GBACheatAddLine`: decodes `line` and records it on success.
    pub fn add_line(&mut self, line: &str, type_: i32) -> bool {
        if !self.decoder.add_line(&mut self.data, line, type_) {
            return false;
        }
        self.data.lines.push(line.to_owned());
        true
    }

    /// `GBACheatAddCodeBreaker`: decodes an opcode pair without recording a source line.
    pub fn add_code_breaker(&mut self, op1: u32, op2: u16) -> bool {
        self.decoder.add_code_breaker(&mut self.data, op1, op2)
    }

    /// `GBACheatAddGameShark`: decodes an opcode pair without recording a source line.
    pub fn add_game_shark(&mut self, op1: u32, op2: u32) -> bool {
        self.decoder.add_gameshark(&mut self.data, op1, op2)
    }

    /// `GBACheatAddProActionReplay`: decodes an opcode pair without recording a source line.
    pub fn add_pro_action_replay(&mut self, op1: u32, op2: u32) -> bool {
        self.decoder.add_par(&mut self.data, op1, op2)
    }

    /// `GBACheatAddVBALine`: decodes a VBA line without recording a source line.
    pub fn add_vba_line(&mut self, line: &str) -> bool {
        self.decoder.add_vba_line(&mut self.data, line.as_bytes())
    }

    /// `GBACheatSetGameSharkVersion`: selects a decoder version and reloads its seeds.
    pub fn set_game_shark_version(&mut self, version: i32) {
        self.decoder.set_game_shark_version(version);
    }

    /// `GBACheatSetCopyProperties`: copies the decoder state and shares the hook.
    pub fn copy_properties_from(&mut self, old: &Self) {
        self.decoder.copy_properties(old);
    }

    /// `GBACheatParseDirectives`.
    pub fn parse_directives(&mut self, directives: &[String]) {
        self.decoder.parse_directives(directives);
    }

    /// `GBACheatDumpDirectives`: replaces `directives` with this set's directives.
    pub fn dump_directives(&mut self, directives: &mut Vec<String>) {
        self.decoder.dump_directives(directives);
    }

    /// `GBACheatAddSet`: installs the hook breakpoint.
    pub fn add(&mut self, host: &mut dyn GbaCheatHost) {
        add_breakpoint(host, &self.decoder);
    }

    /// `GBACheatRemoveSet`: removes the hook breakpoint.
    pub fn remove(&mut self, host: &mut dyn GbaCheatHost) {
        remove_breakpoint(host, &self.decoder);
    }

    /// The set's decoder state.
    #[must_use]
    pub fn decoder(&self) -> &gba_decoder::GbaDecoder {
        &self.decoder
    }
}

impl Drop for GbaCheatSet {
    fn drop(&mut self) {
        if let Some(hook) = &self.decoder.hook {
            hook.refs.set(hook.refs.get().wrapping_sub(1));
        }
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

/// `struct mCheatDevice`, minus the CPU component plumbing.
pub struct GbaCheatDevice {
    /// Owned cheat sets.
    pub sets: Vec<GbaCheatSet>,
    /// Original values of patched addresses, keyed like `_patchMakeKey`.
    pub unpatched_memory: HashMap<u32, PatchedMem>,
    /// State of the synthetic button condition.
    pub button_down: bool,
}

impl Default for GbaCheatDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl GbaCheatDevice {
    /// Creates an empty device.
    #[must_use]
    pub fn new() -> Self {
        Self {
            sets: Vec::new(),
            unpatched_memory: HashMap::new(),
            button_down: false,
        }
    }

    /// `GBACheatSetCreate`.
    #[must_use]
    pub fn create_set(&self, name: Option<&str>) -> GbaCheatSet {
        GbaCheatSet::new(name)
    }

    /// `mCheatAddSet`: takes ownership of `set` and installs its breakpoint.
    pub fn add_set(&mut self, host: &mut dyn GbaCheatHost, set: GbaCheatSet) -> usize {
        self.sets.push(set);
        let index = self.sets.len() - 1;
        self.sets[index].add(host);
        index
    }

    /// `mCheatRemoveSet`: removes the set at `index` and uninstalls its breakpoint.
    pub fn remove_set(&mut self, host: &mut dyn GbaCheatHost, index: usize) -> Option<GbaCheatSet> {
        if index >= self.sets.len() {
            return None;
        }
        let mut set = self.sets.remove(index);
        set.remove(host);
        Some(set)
    }

    /// `mCheatDeviceClear`: deinitializes and drops every set.
    ///
    /// The C device does not call the `remove` callback here, so breakpoints installed by the
    /// sets stay live until the machine itself goes away.
    pub fn clear(&mut self) {
        self.sets.clear();
    }

    /// `mCheatDeviceInit`: installs every set's breakpoint.
    pub fn init(&mut self, host: &mut dyn GbaCheatHost) {
        for set in &mut self.sets {
            set.add(host);
        }
    }

    /// `mCheatDeviceDeinit`: uninstalls every set's breakpoint in reverse order.
    pub fn deinit(&mut self, host: &mut dyn GbaCheatHost) {
        for set in self.sets.iter_mut().rev() {
            set.remove(host);
        }
    }

    /// `mCheatPressButton`.
    pub fn press_button(&mut self, down: bool) {
        self.button_down = down;
    }

    /// `mCheatSet::copyProperties` between two owned sets.
    pub fn copy_properties(&mut self, new: usize, old: usize) {
        if new == old || new >= self.sets.len() || old >= self.sets.len() {
            return;
        }
        if new < old {
            let (left, right) = self.sets.split_at_mut(old);
            left[new].copy_properties_from(&right[0]);
        } else {
            let (left, right) = self.sets.split_at_mut(new);
            right[0].copy_properties_from(&left[old]);
        }
    }

    /// Enables or disables the set at `index`.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(set) = self.sets.get_mut(index) {
            set.data.enabled = enabled;
        }
    }

    /// `mCheatRefresh`: applies one set to the machine.
    pub fn refresh(&mut self, index: usize, host: &mut dyn GbaCheatHost) {
        if index >= self.sets.len() {
            return;
        }
        let button_down = self.button_down;
        refresh_with_table_and_button(
            host,
            &mut self.sets[index],
            &mut self.unpatched_memory,
            button_down,
        );
    }
}

fn add_breakpoint(host: &mut dyn GbaCheatHost, decoder: &gba_decoder::GbaDecoder) {
    let Some(hook) = &decoder.hook else {
        return;
    };
    hook.reentries.set(hook.reentries.get().wrapping_add(1));
    if hook.reentries.get() > 1 {
        return;
    }
    let mut opcode = hook.patched_opcode.get();
    host.set_breakpoint(hook.address, hook.mode, &mut opcode);
    hook.patched_opcode.set(opcode);
}

fn remove_breakpoint(host: &mut dyn GbaCheatHost, decoder: &gba_decoder::GbaDecoder) {
    let Some(hook) = &decoder.hook else {
        return;
    };
    hook.reentries.set(hook.reentries.get().wrapping_sub(1));
    if hook.reentries.get() > 0 {
        return;
    }
    host.clear_breakpoint(hook.address, hook.mode, hook.patched_opcode.get());
}

fn refresh_with_table_and_button(
    host: &mut dyn GbaCheatHost,
    set: &mut GbaCheatSet,
    unpatched: &mut HashMap<u32, PatchedMem>,
    button_down: bool,
) {
    if set.data.enabled {
        patch_rom(host, &mut set.data, unpatched);
    }
    if set.data.enabled {
        let decoder = &set.decoder;
        if let Some(hook) = &decoder.hook
            && hook.reentries.get() == 0
        {
            add_breakpoint(host, decoder);
        }
    }
    if !set.data.enabled {
        unpatch_rom(host, &mut set.data, unpatched);
        return;
    }
    apply_list(host, &set.data.list, button_down);
}

fn read_bus(host: &mut dyn GbaCheatHost, address: u32, width: i32) -> i32 {
    host.bus_read(address, width)
}

fn write_bus(host: &mut dyn GbaCheatHost, address: u32, width: i32, value: i32) {
    host.bus_write(address, width, value);
}

fn is_save_window(address: u32) -> bool {
    matches!(address >> 24, 0xE | 0xF)
}

fn patch_read(host: &mut dyn GbaCheatHost, address: u32, segment: i32, width: i32) -> i32 {
    if is_save_window(address) {
        host.savedata_read(address, width)
    } else {
        host.raw_read(address, segment, width)
    }
}

fn patch_write(host: &mut dyn GbaCheatHost, address: u32, segment: i32, width: i32, value: i32) {
    if is_save_window(address) {
        host.savedata_write(address, width, value);
    } else {
        host.raw_write(address, segment, width, value);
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
    host: &mut dyn GbaCheatHost,
    data: &mut CheatSetData,
    unpatched: &mut HashMap<u32, PatchedMem>,
) {
    for patch in &mut data.rom_patches {
        let mut segment: i32 = -1;
        if patch.check && patch.segment < 0 {
            let Some(block) = host.memory_block(patch.address) else {
                continue;
            };
            let mut found = false;
            for candidate in 0..block.max_segment {
                let value = patch_read(host, patch.address, candidate, patch.width) as u32;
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
        if let Some(patch_data) = unpatched.get_mut(&key) {
            if !patch.applied {
                patch_data.refs += 1;
                patch_data.dirty = true;
            } else if !patch_data.dirty {
                continue;
            }
        } else {
            let original_value = patch_read(host, patch.address, segment, patch.width) as u32;
            unpatched.insert(
                key,
                PatchedMem {
                    original_value,
                    refs: 1,
                    dirty: false,
                },
            );
        }
        patch_write(
            host,
            patch.address,
            segment,
            patch.width,
            patch.value as i32,
        );
        patch.applied = true;
    }
}

fn unpatch_rom(
    host: &mut dyn GbaCheatHost,
    data: &mut CheatSetData,
    unpatched: &mut HashMap<u32, PatchedMem>,
) {
    for patch in &mut data.rom_patches {
        if !patch.applied {
            continue;
        }
        let key = patch_key(patch);
        let mut remove = false;
        let mut original_value = 0u32;
        if let Some(patch_data) = unpatched.get_mut(&key) {
            patch_data.refs -= 1;
            patch_data.dirty = true;
            if patch_data.refs <= 0 {
                original_value = patch_data.original_value;
                remove = true;
            }
        }
        if remove {
            patch_write(
                host,
                patch.address,
                patch.segment,
                patch.width,
                original_value as i32,
            );
            unpatched.remove(&key);
        }
        patch.applied = false;
    }
}

fn apply_list(host: &mut dyn GbaCheatHost, list: &[Cheat], button_down: bool) {
    let mut else_loc = 0usize;
    let mut end_loc = 0usize;
    let n_codes = list.len();
    let mut i = 0usize;
    while i < n_codes {
        let cheat = list[i];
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
                    address = read_bus(host, address, 4).wrapping_add(cheat.address_offset) as u32;
                    perform_assignment = true;
                }
                CheatType::And => {
                    value = read_bus(host, address, cheat.width) & operand;
                    perform_assignment = true;
                }
                CheatType::Add => {
                    value = read_bus(host, address, cheat.width).wrapping_add(operand);
                    perform_assignment = true;
                }
                CheatType::Sub => {
                    value = read_bus(host, address, cheat.width).wrapping_sub(operand);
                    perform_assignment = true;
                }
                CheatType::Or => {
                    value = read_bus(host, address, cheat.width) | operand;
                    perform_assignment = true;
                }
                CheatType::IfEq => {
                    condition = read_bus(host, address, cheat.width) == operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfNe => {
                    condition = read_bus(host, address, cheat.width) != operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfLt => {
                    condition = read_bus(host, address, cheat.width) < operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfGt => {
                    condition = read_bus(host, address, cheat.width) > operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfLe => {
                    condition = read_bus(host, address, cheat.width) <= operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfGe => {
                    condition = read_bus(host, address, cheat.width) >= operand;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfUlt => {
                    condition = (read_bus(host, address, cheat.width) as u32) < (operand as u32);
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfUgt => {
                    condition = (read_bus(host, address, cheat.width) as u32) > (operand as u32);
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfAnd => {
                    condition = read_bus(host, address, cheat.width) & operand != 0;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfLand => {
                    condition = read_bus(host, address, cheat.width) != 0 && operand != 0;
                    condition_remaining = cheat.repeat as i32;
                    negative_condition_remaining = cheat.negative_repeat as i32;
                    operations_remaining = 1;
                }
                CheatType::IfNand => {
                    condition = read_bus(host, address, cheat.width) & operand == 0;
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
                write_bus(host, address, cheat.width, value);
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

fn add_signed(value: usize, offset: i32) -> usize {
    (value as i64 + i64::from(offset)) as usize
}

/// Returns the bit mask used by the C parsers' `0xFFFFFFFFU >> ((4 - width) * 8)`.
///
/// The C expression is undefined for widths above 4; x86 masks the shift count, which yields
/// `0xFFFFFFFF` for a width of 8. Reproducing that keeps the PARv3 parser well-defined.
pub(crate) fn width_mask(width: i32) -> u32 {
    if !(1..4).contains(&width) {
        // Width 0 would shift by 32 and widths above 4 are undefined in C; both resolve to the
        // full mask on the x86 build the C original is checked against.
        u32::MAX
    } else {
        u32::MAX >> ((4 - width) * 8)
    }
}
