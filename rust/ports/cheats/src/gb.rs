//! GB cheat formats, ported from `src/gb/cheats.c`.

use crate::CheatType;
use crate::hex::{hex8, hex12, hex16, hex32};
use crate::{Cheat, CheatPatch, CheatSet, CheatSetData, CheatSetKind};

/// `enum GBCheatType`.
pub mod cheat_type {
    /// `GB_CHEAT_AUTODETECT`.
    pub const AUTODETECT: i32 = 0;
    /// `GB_CHEAT_GAMESHARK`.
    pub const GAMESHARK: i32 = 1;
    /// `GB_CHEAT_GAME_GENIE`.
    pub const GAME_GENIE: i32 = 2;
    /// `GB_CHEAT_VBA`.
    pub const VBA: i32 = 3;
}

/// Creates a GB cheat set.
#[must_use]
pub fn new(name: Option<&str>) -> CheatSet {
    CheatSet::new(name, Box::new(GbCheatSet))
}

/// The GB set has no decoder state beyond the shared list.
#[derive(Debug, Default)]
pub struct GbCheatSet;

impl CheatSetKind for GbCheatSet {
    fn add_line(&mut self, set: &mut CheatSetData, line: &str, type_: i32) -> bool {
        add_line(set, line.as_bytes(), type_)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn append_assign(set: &mut CheatSetData, width: i32, address: u32, operand: u32) {
    set.list.push(Cheat {
        type_: CheatType::Assign,
        width,
        address,
        operand,
        repeat: 1,
        negative_repeat: 0,
        ..Cheat::default()
    });
}

fn add_codebreaker(set: &mut CheatSetData, address: u16, data: u8) {
    append_assign(set, 1, u32::from(address), u32::from(data));
}

fn add_gameshark(set: &mut CheatSetData, op: u32) {
    let address = ((op & 0xFF) << 8) | ((op >> 8) & 0xFF);
    add_codebreaker(set, address as u16, (op >> 16) as u8);
}

fn add_gameshark_line(set: &mut CheatSetData, line: &[u8]) -> bool {
    let Some((op, _)) = hex32(line) else {
        return false;
    };
    add_gameshark(set, op);
    true
}

fn add_game_genie_line(set: &mut CheatSetData, line: &[u8]) -> bool {
    let Some((op1, rest)) = hex12(line) else {
        return false;
    };
    if rest.first() != Some(&b'-') {
        return false;
    }
    let Some((op2, rest)) = hex12(&rest[1..]) else {
        return false;
    };
    let mut op3 = 0x1000u16;
    let rest = if rest.first() == Some(&b'-') {
        let Some((value, rest)) = hex12(&rest[1..]) else {
            return false;
        };
        op3 = value;
        rest
    } else {
        rest
    };
    if !rest.is_empty() {
        return false;
    }
    let mut address = (u32::from(op1) & 0xF) << 8;
    address |= u32::from((op2 >> 4) & 0xFF);
    address |= u32::from(((op2 & 0xF) ^ 0xF) << 12);

    let mut patch = CheatPatch {
        address,
        value: u32::from(op1 >> 4),
        applied: false,
        width: 1,
        segment: -1,
        ..CheatPatch::default()
    };
    if op3 < 0x1000 {
        let mut value = (u32::from(op3 & 0xF00) << 20) | u32::from(op3 & 0xF);
        value = value.rotate_right(2);
        value |= value >> 24;
        value ^= 0xBA;
        patch.check_value = value & 0xFF;
        patch.check = true;
    }
    set.rom_patches.push(patch);
    true
}

fn add_vba_line(set: &mut CheatSetData, line: &[u8]) -> bool {
    let Some((address, rest)) = hex16(line) else {
        return false;
    };
    if rest.first() != Some(&b':') {
        return false;
    }
    // The C original reads the value from the start of the line.
    let Some((value, _)) = hex8(line) else {
        return false;
    };
    append_assign(set, 1, u32::from(address), u32::from(value));
    true
}

fn add_line(set: &mut CheatSetData, line: &[u8], type_: i32) -> bool {
    match type_ {
        cheat_type::AUTODETECT => {}
        cheat_type::GAME_GENIE => return add_game_genie_line(set, line),
        cheat_type::GAMESHARK => return add_gameshark_line(set, line),
        cheat_type::VBA => return add_vba_line(set, line),
        _ => return false,
    }

    let Some((op1, rest)) = hex16(line) else {
        return add_game_genie_line(set, line);
    };
    if rest.first() == Some(&b':') {
        return add_vba_line(set, line);
    }
    let Some((op2, rest)) = hex8(rest) else {
        return false;
    };
    let (codebreaker, rest) = if rest.first() == Some(&b'-') {
        (true, &rest[1..])
    } else {
        (false, rest)
    };
    let Some((op3, _)) = hex8(rest) else {
        return false;
    };
    if codebreaker {
        let address = (op1 << 8) | u16::from(op2);
        add_codebreaker(set, address, op3);
    } else {
        let real_op = (u32::from(op1) << 16) | (u32::from(op2) << 8) | u32::from(op3);
        add_gameshark(set, real_op);
    }
    true
}
