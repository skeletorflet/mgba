//! GBA cheat formats, ported from `src/gba/cheats.c`, `gameshark.c`, `codebreaker.c` and
//! `parv3.c`.

use std::cell::Cell;
use std::rc::Rc;

use crate::hex::{hex8, hex16, hex32, is_space};
use crate::{Cheat, CheatPatch, CheatSetData, CheatType, GbaCheatSet, GbaHook, width_mask};

/// `COMPLETE`.
pub const COMPLETE: usize = usize::MAX;

/// `enum GBACheatType`.
pub mod cheat_type {
    /// `GBA_CHEAT_AUTODETECT`.
    pub const AUTODETECT: i32 = 0;
    /// `GBA_CHEAT_CODEBREAKER`.
    pub const CODEBREAKER: i32 = 1;
    /// `GBA_CHEAT_GAMESHARK`.
    pub const GAMESHARK: i32 = 2;
    /// `GBA_CHEAT_PRO_ACTION_REPLAY`.
    pub const PRO_ACTION_REPLAY: i32 = 3;
    /// `GBA_CHEAT_VBA`.
    pub const VBA: i32 = 4;
}

/// `enum GBACheatGameSharkVersion`.
pub mod gsa_version {
    /// `GBA_GS_NOT_SET`.
    pub const NOT_SET: i32 = 0;
    /// `GBA_GS_GSAV1`.
    pub const GSAV1: i32 = 1;
    /// `GBA_GS_GSAV1_RAW`.
    pub const GSAV1_RAW: i32 = 2;
    /// `GBA_GS_PARV3`.
    pub const PARV3: i32 = 3;
    /// `GBA_GS_PARV3_RAW`.
    pub const PARV3_RAW: i32 = 4;
}

const GBA_BASE_ROM0: u32 = 0x0800_0000;
const GBA_BASE_IO: u32 = 0x0400_0000;
const GBA_SIZE_ROM0: u32 = 0x0200_0000;
const GBA_REG_KEYINPUT: u32 = 0x130;
const MODE_THUMB: i32 = 1;

const GSA_SEEDS: [u32; 4] = [0x09F4_FBBD, 0x9681_884A, 0x3520_27E9, 0xF3DE_E5A7];
const PAR_SEEDS: [u32; 4] = [0x7AA9_648F, 0x7FAE_6994, 0xC0EF_AAD5, 0x4271_2C57];

const GSA1_T1: [u8; 256] = [
    0x31, 0x1C, 0x23, 0xE5, 0x89, 0x8E, 0xA1, 0x37, 0x74, 0x6D, 0x67, 0xFC, 0x1F, 0xC0, 0xB1, 0x94,
    0x3B, 0x05, 0x56, 0x86, 0x00, 0x24, 0xF0, 0x17, 0x72, 0xA2, 0x3D, 0x1B, 0xE3, 0x17, 0xC5, 0x0B,
    0xB9, 0xE2, 0xBD, 0x58, 0x71, 0x1B, 0x2C, 0xFF, 0xE4, 0xC9, 0x4C, 0x5E, 0xC9, 0x55, 0x33, 0x45,
    0x7C, 0x3F, 0xB2, 0x51, 0xFE, 0x10, 0x7E, 0x75, 0x3C, 0x90, 0x8D, 0xDA, 0x94, 0x38, 0xC3, 0xE9,
    0x95, 0xEA, 0xCE, 0xA6, 0x06, 0xE0, 0x4F, 0x3F, 0x2A, 0xE3, 0x3A, 0xE4, 0x43, 0xBD, 0x7F, 0xDA,
    0x55, 0xF0, 0xEA, 0xCB, 0x2C, 0xA8, 0x47, 0x61, 0xA0, 0xEF, 0xCB, 0x13, 0x18, 0x20, 0xAF, 0x3E,
    0x4D, 0x9E, 0x1E, 0x77, 0x51, 0xC5, 0x51, 0x20, 0xCF, 0x21, 0xF9, 0x39, 0x94, 0xDE, 0xDD, 0x79,
    0x4E, 0x80, 0xC4, 0x9D, 0x94, 0xD5, 0x95, 0x01, 0x27, 0x27, 0xBD, 0x6D, 0x78, 0xB5, 0xD1, 0x31,
    0x6A, 0x65, 0x74, 0x74, 0x58, 0xB3, 0x7C, 0xC9, 0x5A, 0xED, 0x50, 0x03, 0xC4, 0xA2, 0x94, 0x4B,
    0xF0, 0x58, 0x09, 0x6F, 0x3E, 0x7D, 0xAE, 0x7D, 0x58, 0xA0, 0x2C, 0x91, 0xBB, 0xE1, 0x70, 0xEB,
    0x73, 0xA6, 0x9A, 0x44, 0x25, 0x90, 0x16, 0x62, 0x53, 0xAE, 0x08, 0xEB, 0xDC, 0xF0, 0xEE, 0x77,
    0xC2, 0xDE, 0x81, 0xE8, 0x30, 0x89, 0xDB, 0xFE, 0xBC, 0xC2, 0xDF, 0x26, 0xE9, 0x8B, 0xD6, 0x93,
    0xF0, 0xCB, 0x56, 0x90, 0xC0, 0x46, 0x68, 0x15, 0x43, 0xCB, 0xE9, 0x98, 0xE3, 0xAF, 0x31, 0x25,
    0x4D, 0x7B, 0xF3, 0xB1, 0x74, 0xE2, 0x64, 0xAC, 0xD9, 0xF6, 0xA0, 0xD5, 0x0B, 0x9B, 0x49, 0x52,
    0x69, 0x3B, 0x71, 0x00, 0x2F, 0xBB, 0xBA, 0x08, 0xB1, 0xAE, 0xBB, 0xB3, 0xE1, 0xC9, 0xA6, 0x7F,
    0x17, 0x97, 0x28, 0x72, 0x12, 0x6E, 0x91, 0xAE, 0x3A, 0xA2, 0x35, 0x46, 0x27, 0xF8, 0x12, 0x50,
];

const GSA1_T2: [u8; 256] = [
    0xD8, 0x65, 0x04, 0xC2, 0x65, 0xD5, 0xB0, 0x0C, 0xDF, 0x9D, 0xF0, 0xC3, 0x9A, 0x17, 0xC9, 0xA6,
    0xE1, 0xAC, 0x0D, 0x14, 0x2F, 0x3C, 0x2C, 0x87, 0xA2, 0xBF, 0x4D, 0x5F, 0xAC, 0x2D, 0x9D, 0xE1,
    0x0C, 0x9C, 0xE7, 0x7F, 0xFC, 0xA8, 0x66, 0x59, 0xAC, 0x18, 0xD7, 0x05, 0xF0, 0xBF, 0xD1, 0x8B,
    0x35, 0x9F, 0x59, 0xB4, 0xBA, 0x55, 0xB2, 0x85, 0xFD, 0xB1, 0x72, 0x06, 0x73, 0xA4, 0xDB, 0x48,
    0x7B, 0x5F, 0x67, 0xA5, 0x95, 0xB9, 0xA5, 0x4A, 0xCF, 0xD1, 0x44, 0xF3, 0x81, 0xF5, 0x6D, 0xF6,
    0x3A, 0xC3, 0x57, 0x83, 0xFA, 0x8E, 0x15, 0x2A, 0xA2, 0x04, 0xB2, 0x9D, 0xA8, 0x0D, 0x7F, 0xB8,
    0x0F, 0xF6, 0xAC, 0xBE, 0x97, 0xCE, 0x16, 0xE6, 0x31, 0x10, 0x60, 0x16, 0xB5, 0x83, 0x45, 0xEE,
    0xD7, 0x5F, 0x2C, 0x08, 0x58, 0xB1, 0xFD, 0x7E, 0x79, 0x00, 0x34, 0xAD, 0xB5, 0x31, 0x34, 0x39,
    0xAF, 0xA8, 0xDD, 0x52, 0x6A, 0xB0, 0x60, 0x35, 0xB8, 0x1D, 0x52, 0xF5, 0xF5, 0x30, 0x00, 0x7B,
    0xF4, 0xBA, 0x03, 0xCB, 0x3A, 0x84, 0x14, 0x8A, 0x6A, 0xEF, 0x21, 0xBD, 0x01, 0xD8, 0xA0, 0xD4,
    0x43, 0xBE, 0x23, 0xE7, 0x76, 0x27, 0x2C, 0x3F, 0x4D, 0x3F, 0x43, 0x18, 0xA7, 0xC3, 0x47, 0xA5,
    0x7A, 0x1D, 0x02, 0x55, 0x09, 0xD1, 0xFF, 0x55, 0x5E, 0x17, 0xA0, 0x56, 0xF4, 0xC9, 0x6B, 0x90,
    0xB4, 0x80, 0xA5, 0x07, 0x22, 0xFB, 0x22, 0x0D, 0xD9, 0xC0, 0x5B, 0x08, 0x35, 0x05, 0xC1, 0x75,
    0x4F, 0xD0, 0x51, 0x2D, 0x2E, 0x5E, 0x69, 0xE7, 0x3B, 0xC2, 0xDA, 0xFF, 0xF6, 0xCE, 0x3E, 0x76,
    0xE8, 0x36, 0x8C, 0x39, 0xD8, 0xF3, 0xE9, 0xA6, 0x42, 0xE6, 0xC1, 0x4C, 0x05, 0xBE, 0x17, 0xF2,
    0x5C, 0x1B, 0x19, 0xDB, 0x0F, 0xF3, 0xF8, 0x49, 0xEB, 0x36, 0xF6, 0x40, 0x6F, 0xAD, 0xC1, 0x8C,
];

const PAR3_T1: [u8; 256] = [
    0xD0, 0xFF, 0xBA, 0xE5, 0xC1, 0xC7, 0xDB, 0x5B, 0x16, 0xE3, 0x6E, 0x26, 0x62, 0x31, 0x2E, 0x2A,
    0xD1, 0xBB, 0x4A, 0xE6, 0xAE, 0x2F, 0x0A, 0x90, 0x29, 0x90, 0xB6, 0x67, 0x58, 0x2A, 0xB4, 0x45,
    0x7B, 0xCB, 0xF0, 0x73, 0x84, 0x30, 0x81, 0xC2, 0xD7, 0xBE, 0x89, 0xD7, 0x4E, 0x73, 0x5C, 0xC7,
    0x80, 0x1B, 0xE5, 0xE4, 0x43, 0xC7, 0x46, 0xD6, 0x6F, 0x7B, 0xBF, 0xED, 0xE5, 0x27, 0xD1, 0xB5,
    0xD0, 0xD8, 0xA3, 0xCB, 0x2B, 0x30, 0xA4, 0xF0, 0x84, 0x14, 0x72, 0x5C, 0xFF, 0xA4, 0xFB, 0x54,
    0x9D, 0x70, 0xE2, 0xFF, 0xBE, 0xE8, 0x24, 0x76, 0xE5, 0x15, 0xFB, 0x1A, 0xBC, 0x87, 0x02, 0x2A,
    0x58, 0x8F, 0x9A, 0x95, 0xBD, 0xAE, 0x8D, 0x0C, 0xA5, 0x4C, 0xF2, 0x5C, 0x7D, 0xAD, 0x51, 0xFB,
    0xB1, 0x22, 0x07, 0xE0, 0x29, 0x7C, 0xEB, 0x98, 0x14, 0xC6, 0x31, 0x97, 0xE4, 0x34, 0x8F, 0xCC,
    0x99, 0x56, 0x9F, 0x78, 0x43, 0x91, 0x85, 0x3F, 0xC2, 0xD0, 0xD1, 0x80, 0xD1, 0x77, 0xA7, 0xE2,
    0x43, 0x99, 0x1D, 0x2F, 0x8B, 0x6A, 0xE4, 0x66, 0x82, 0xF7, 0x2B, 0x0B, 0x65, 0x14, 0xC0, 0xC2,
    0x1D, 0x96, 0x78, 0x1C, 0xC4, 0xC3, 0xD2, 0xB1, 0x64, 0x07, 0xD7, 0x6F, 0x02, 0xE9, 0x44, 0x31,
    0xDB, 0x3C, 0xEB, 0x93, 0xED, 0x9A, 0x57, 0x05, 0xB9, 0x0E, 0xAF, 0x1F, 0x48, 0x11, 0xDC, 0x35,
    0x6C, 0xB8, 0xEE, 0x2A, 0x48, 0x2B, 0xBC, 0x89, 0x12, 0x59, 0xCB, 0xD1, 0x18, 0xEA, 0x72, 0x11,
    0x01, 0x75, 0x3B, 0xB5, 0x56, 0xF4, 0x8B, 0xA0, 0x41, 0x75, 0x86, 0x7B, 0x94, 0x12, 0x2D, 0x4C,
    0x0C, 0x22, 0xC9, 0x4A, 0xD8, 0xB1, 0x8D, 0xF0, 0x55, 0x2E, 0x77, 0x50, 0x1C, 0x64, 0x77, 0xAA,
    0x3E, 0xAC, 0xD3, 0x3D, 0xCE, 0x60, 0xCA, 0x5D, 0xA0, 0x92, 0x78, 0xC6, 0x51, 0xFE, 0xF9, 0x30,
];

const PAR3_T2: [u8; 256] = [
    0xAA, 0xAF, 0xF0, 0x72, 0x90, 0xF7, 0x71, 0x27, 0x06, 0x11, 0xEB, 0x9C, 0x37, 0x12, 0x72, 0xAA,
    0x65, 0xBC, 0x0D, 0x4A, 0x76, 0xF6, 0x5C, 0xAA, 0xB0, 0x7A, 0x7D, 0x81, 0xC1, 0xCE, 0x2F, 0x9F,
    0x02, 0x75, 0x38, 0xC8, 0xFC, 0x66, 0x05, 0xC2, 0x2C, 0xBD, 0x91, 0xAD, 0x03, 0xB1, 0x88, 0x93,
    0x31, 0xC6, 0xAB, 0x40, 0x23, 0x43, 0x76, 0x54, 0xCA, 0xE7, 0x00, 0x96, 0x9F, 0xD8, 0x24, 0x8B,
    0xE4, 0xDC, 0xDE, 0x48, 0x2C, 0xCB, 0xF7, 0x84, 0x1D, 0x45, 0xE5, 0xF1, 0x75, 0xA0, 0xED, 0xCD,
    0x4B, 0x24, 0x8A, 0xB3, 0x98, 0x7B, 0x12, 0xB8, 0xF5, 0x63, 0x97, 0xB3, 0xA6, 0xA6, 0x0B, 0xDC,
    0xD8, 0x4C, 0xA8, 0x99, 0x27, 0x0F, 0x8F, 0x94, 0x63, 0x0F, 0xB0, 0x11, 0x94, 0xC7, 0xE9, 0x7F,
    0x3B, 0x40, 0x72, 0x4C, 0xDB, 0x84, 0x78, 0xFE, 0xB8, 0x56, 0x08, 0x80, 0xDF, 0x20, 0x2F, 0xB9,
    0x66, 0x2D, 0x60, 0x63, 0xF5, 0x18, 0x15, 0x1B, 0x86, 0x85, 0xB9, 0xB4, 0x68, 0x0E, 0xC6, 0xD1,
    0x8A, 0x81, 0x2B, 0xB3, 0xF6, 0x48, 0xF0, 0x4F, 0x9C, 0x28, 0x1C, 0xA4, 0x51, 0x2F, 0xD7, 0x4B,
    0x17, 0xE7, 0xCC, 0x50, 0x9F, 0xD0, 0xD1, 0x40, 0x0C, 0x0D, 0xCA, 0x83, 0xFA, 0x5E, 0xCA, 0xEC,
    0xBF, 0x4E, 0x7C, 0x8F, 0xF0, 0xAE, 0xC2, 0xD3, 0x28, 0x41, 0x9B, 0xC8, 0x04, 0xB9, 0x4A, 0xBA,
    0x72, 0xE2, 0xB5, 0x06, 0x2C, 0x1E, 0x0B, 0x2C, 0x7F, 0x11, 0xA9, 0x26, 0x51, 0x9D, 0x3F, 0xF8,
    0x62, 0x11, 0x2E, 0x89, 0xD2, 0x9D, 0x35, 0xB1, 0xE4, 0x0A, 0x4D, 0x93, 0x01, 0xA7, 0xD1, 0x2D,
    0x00, 0x87, 0xE2, 0x2D, 0xA4, 0xE9, 0x0A, 0x06, 0x66, 0xF8, 0x1F, 0x44, 0x75, 0xB5, 0x6B, 0x1C,
    0xFC, 0x31, 0x09, 0x48, 0xA3, 0xFF, 0x92, 0x12, 0x58, 0xE9, 0xFA, 0xAE, 0x4F, 0xE2, 0xB4, 0xCC,
];

/// Decoder state of a GBA cheat set (`struct GBACheatSet` minus the shared fields).
#[derive(Debug)]
pub struct GbaDecoder {
    /// Shared hook, reference counted like `hook->refs`.
    pub hook: Option<Rc<GbaHook>>,
    /// Index of a code awaiting more lines, or [`COMPLETE`].
    pub incomplete_cheat: usize,
    /// Index of a patch awaiting its value.
    pub incomplete_patch: Option<usize>,
    /// Index of the open PARv3 condition block, or [`COMPLETE`].
    pub current_block: usize,
    /// `gsaVersion`.
    pub gsa_version: i32,
    /// `gsaSeeds`.
    pub gsa_seeds: [u32; 4],
    /// CodeBreaker RNG state.
    pub cb_rng_state: u32,
    /// CodeBreaker master code.
    pub cb_master: u32,
    /// CodeBreaker shuffle table.
    pub cb_table: [u8; 0x30],
    /// CodeBreaker seeds.
    pub cb_seeds: [u32; 4],
    /// Addresses left in a fill list.
    pub remaining_addresses: i32,
}

impl Default for GbaDecoder {
    fn default() -> Self {
        Self {
            hook: None,
            incomplete_cheat: COMPLETE,
            incomplete_patch: None,
            current_block: COMPLETE,
            gsa_version: 0,
            gsa_seeds: [0; 4],
            cb_rng_state: 0,
            cb_master: 0,
            cb_table: [0; 0x30],
            cb_seeds: [0; 4],
            remaining_addresses: 0,
        }
    }
}

fn push_cheat(set: &mut CheatSetData, cheat: Cheat) -> usize {
    set.list.push(cheat);
    set.list.len() - 1
}

impl GbaDecoder {
    pub(crate) fn add_line(&mut self, set: &mut CheatSetData, line: &str, type_: i32) -> bool {
        self.add_line_bytes(set, line.as_bytes(), type_)
    }

    pub(crate) fn copy_properties(&mut self, old: &GbaCheatSet) {
        let old = &old.decoder;
        self.gsa_version = old.gsa_version;
        self.gsa_seeds = old.gsa_seeds;
        self.cb_rng_state = old.cb_rng_state;
        self.cb_master = old.cb_master;
        self.cb_seeds = old.cb_seeds;
        self.cb_table = old.cb_table;
        if let Some(hook) = &old.hook {
            if let Some(new_hook) = &self.hook {
                new_hook.refs.set(new_hook.refs.get().wrapping_sub(1));
            }
            hook.refs.set(hook.refs.get() + 1);
            self.hook = Some(hook.clone());
        }
    }

    pub(crate) fn parse_directives(&mut self, directives: &[String]) {
        for directive in directives {
            if directive == "GSAv1" {
                self.set_game_shark_version(gsa_version::GSAV1);
            } else if directive == "GSAv1 raw" {
                self.set_game_shark_version(gsa_version::GSAV1_RAW);
            } else if directive == "PARv3" {
                self.set_game_shark_version(gsa_version::PARV3);
            } else if directive == "PARv3 raw" {
                self.set_game_shark_version(gsa_version::PARV3_RAW);
            }
        }
    }

    pub(crate) fn dump_directives(&mut self, directives: &mut Vec<String>) {
        directives.clear();
        let directive = match self.gsa_version {
            1 => "GSAv1",
            2 => "GSAv1 raw",
            3 => "PARv3",
            4 => "PARv3 raw",
            _ => return,
        };
        directives.push(directive.to_owned());
    }
}

impl GbaDecoder {
    fn add_line_bytes(&mut self, set: &mut CheatSetData, line: &[u8], type_: i32) -> bool {
        match type_ {
            cheat_type::AUTODETECT => {}
            cheat_type::CODEBREAKER => return self.add_code_breaker_line(set, line),
            cheat_type::GAMESHARK => return self.add_gameshark_line(set, line),
            cheat_type::PRO_ACTION_REPLAY => return self.add_par_line(set, line),
            cheat_type::VBA => return self.add_vba_line(set, line),
            _ => return false,
        }

        let Some((op1, rest)) = hex32(line) else {
            return false;
        };
        if rest.first() == Some(&b':') {
            return self.add_vba_line(set, line);
        }
        let mut rest = rest;
        while rest.first().is_some_and(|byte| is_space(*byte)) {
            rest = &rest[1..];
        }
        let Some((op2, rest)) = hex16(rest) else {
            return false;
        };
        if rest.is_empty() || is_space(rest[0]) {
            return self.add_code_breaker(set, op1, op2);
        }
        let Some((op3, _)) = hex16(rest) else {
            return false;
        };
        let real_op2 = (u32::from(op2) << 16) | u32::from(op3);
        self.add_autodetect(set, op1, real_op2)
    }

    fn add_autodetect(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        if self.gsa_version != gsa_version::NOT_SET {
            return match self.gsa_version {
                gsa_version::GSAV1 | gsa_version::GSAV1_RAW => self.add_gameshark(set, op1, op2),
                gsa_version::PARV3 | gsa_version::PARV3_RAW => self.add_par(set, op1, op2),
                _ => false,
            };
        }

        let mut max_probability = i32::MIN;
        let (mut o1, mut o2) = (op1, op2);
        decrypt_game_shark(&mut o1, &mut o2, &GSA_SEEDS);
        if game_shark_probability(o1, o2) > max_probability {
            max_probability = game_shark_probability(o1, o2);
            self.set_game_shark_version(gsa_version::GSAV1);
        }
        let (mut o1, mut o2) = (op1, op2);
        decrypt_game_shark(&mut o1, &mut o2, &PAR_SEEDS);
        if par_probability(o1, o2) > max_probability {
            max_probability = par_probability(o1, o2);
            self.set_game_shark_version(gsa_version::PARV3);
        }
        if game_shark_probability(op1, op2) > max_probability {
            max_probability = game_shark_probability(op1, op2);
            self.set_game_shark_version(gsa_version::GSAV1_RAW);
        }
        if par_probability(op1, op2) > max_probability {
            self.set_game_shark_version(gsa_version::PARV3_RAW);
        }
        if self.gsa_version < 3 {
            self.add_gameshark(set, op1, op2)
        } else {
            self.add_par(set, op1, op2)
        }
    }

    pub(crate) fn set_game_shark_version(&mut self, version: i32) {
        self.gsa_version = version;
        match version {
            gsa_version::GSAV1 | gsa_version::GSAV1_RAW => self.gsa_seeds = GSA_SEEDS,
            gsa_version::PARV3 | gsa_version::PARV3_RAW => self.gsa_seeds = PAR_SEEDS,
            _ => {}
        }
    }

    pub(crate) fn add_gameshark(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        let (mut o1, mut o2) = (op1, op2);
        match self.gsa_version {
            gsa_version::GSAV1 => {
                decrypt_game_shark(&mut o1, &mut o2, &self.gsa_seeds);
                self.add_gameshark_raw(set, o1, o2)
            }
            gsa_version::GSAV1_RAW => self.add_gameshark_raw(set, o1, o2),
            _ => {
                self.set_game_shark_version(gsa_version::GSAV1);
                decrypt_game_shark(&mut o1, &mut o2, &self.gsa_seeds);
                self.add_gameshark_raw(set, o1, o2)
            }
        }
    }

    fn add_gameshark_raw(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        let kind = op1 >> 28;
        if self.incomplete_cheat != COMPLETE {
            let operand = set.list[self.incomplete_cheat].operand;
            if self.remaining_addresses > 0 {
                push_cheat(
                    set,
                    Cheat {
                        type_: CheatType::Assign,
                        width: 4,
                        address: op1,
                        operand,
                        repeat: 1,
                        ..Cheat::default()
                    },
                );
                self.remaining_addresses -= 1;
            }
            if self.remaining_addresses > 0 {
                push_cheat(
                    set,
                    Cheat {
                        type_: CheatType::Assign,
                        width: 4,
                        address: op2,
                        operand,
                        repeat: 1,
                        ..Cheat::default()
                    },
                );
                self.remaining_addresses -= 1;
            }
            if self.remaining_addresses == 0 {
                self.incomplete_cheat = COMPLETE;
            }
            return true;
        }

        let mut cheat = Cheat::default();
        match kind {
            0..=2 => {
                cheat.type_ = CheatType::Assign;
                cheat.width = 1 << kind;
                cheat.address = op1 & 0x0FFF_FFFF;
            }
            3 => {
                self.remaining_addresses = (op1 & 0xFFFF) as i32 - 1;
                cheat.type_ = CheatType::Assign;
                cheat.width = 4;
                cheat.address = op2;
            }
            6 => {
                set.rom_patches.push(CheatPatch {
                    address: GBA_BASE_ROM0 | ((op1 & 0x00FF_FFFF) << 1),
                    value: op2,
                    applied: false,
                    width: 2,
                    check: false,
                    ..CheatPatch::default()
                });
                return true;
            }
            8 => match op1 & 0x00F0_0000 {
                0x0010_0000 => {
                    push_cheat(
                        set,
                        Cheat {
                            type_: CheatType::IfButton,
                            repeat: 1,
                            negative_repeat: 0,
                            ..Cheat::default()
                        },
                    );
                    cheat.type_ = CheatType::Assign;
                    cheat.width = 1;
                    cheat.address = op1 & 0x0F0F_FFFF;
                }
                0x0020_0000 => {
                    push_cheat(
                        set,
                        Cheat {
                            type_: CheatType::IfButton,
                            repeat: 1,
                            negative_repeat: 0,
                            ..Cheat::default()
                        },
                    );
                    cheat.type_ = CheatType::Assign;
                    cheat.width = 2;
                    cheat.address = op1 & 0x0F0F_FFFF;
                }
                _ => return false,
            },
            0xD => {
                if op1 == 0xDEAD_FACE {
                    reseed_game_shark(&mut self.gsa_seeds, op2 as u16, &GSA1_T1, &GSA1_T2);
                    return true;
                }
                cheat.width = 2;
                cheat.repeat = 1;
                cheat.negative_repeat = 0;
                cheat.address = op1 & 0x0FFF_FFFF;
                cheat.operand = op2 & 0xFFFF;
                cheat.type_ = match op2 >> 20 {
                    0 => CheatType::IfEq,
                    1 => CheatType::IfNe,
                    2 => CheatType::IfLe,
                    3 => CheatType::IfGe,
                    _ => CheatType::Assign,
                };
                push_cheat(set, cheat);
                return true;
            }
            0xE => {
                set.list.push(Cheat {
                    type_: CheatType::IfEq,
                    width: 2,
                    address: op2 & 0x0FFF_FFFF,
                    operand: op1 & 0xFFFF,
                    repeat: (op1 >> 16) & 0xFF,
                    negative_repeat: 0,
                    ..Cheat::default()
                });
                return true;
            }
            0xF => {
                if self.hook.is_some() {
                    return false;
                }
                self.hook = Some(Rc::new(GbaHook {
                    address: GBA_BASE_ROM0 | (op1 & (GBA_SIZE_ROM0 - 1)),
                    mode: MODE_THUMB,
                    patched_opcode: Cell::new(0),
                    refs: Cell::new(1),
                    reentries: Cell::new(0),
                }));
                return true;
            }
            _ => return false,
        }

        cheat.operand = op2;
        cheat.repeat = 1;
        cheat.negative_repeat = 0;
        let index = push_cheat(set, cheat);
        if kind == 3 {
            self.incomplete_cheat = index;
        }
        true
    }

    fn add_gameshark_line(&mut self, set: &mut CheatSetData, line: &[u8]) -> bool {
        let Some((op1, rest)) = hex32(line) else {
            return false;
        };
        let mut rest = rest;
        while rest.first() == Some(&b' ') {
            rest = &rest[1..];
        }
        let Some((op2, _)) = hex32(rest) else {
            return false;
        };
        self.add_gameshark(set, op1, op2)
    }

    fn add_code_breaker_line(&mut self, set: &mut CheatSetData, line: &[u8]) -> bool {
        let Some((op1, rest)) = hex32(line) else {
            return false;
        };
        let mut rest = rest;
        while rest.first() == Some(&b' ') {
            rest = &rest[1..];
        }
        let Some((op2, _)) = hex16(rest) else {
            return false;
        };
        self.add_code_breaker(set, op1, op2)
    }

    pub(crate) fn add_code_breaker(
        &mut self,
        set: &mut CheatSetData,
        mut op1: u32,
        mut op2: u16,
    ) -> bool {
        if self.cb_master != 0 {
            decrypt_codebreaker(self, &mut op1, &mut op2);
        }

        let kind = op1 >> 28;
        if self.incomplete_cheat != COMPLETE {
            if self.remaining_addresses != 0 {
                let mut address = set.list[self.incomplete_cheat].address;
                let halfword = (op1 >> 16) as u16;
                set.list[self.incomplete_cheat].operand = u32::from(halfword.swap_bytes());
                self.remaining_addresses -= 1;

                if self.remaining_addresses != 0 {
                    let halfword = op1 as u16;
                    address += 2;
                    self.incomplete_cheat = push_cheat(
                        set,
                        Cheat {
                            type_: CheatType::Assign,
                            width: 2,
                            address,
                            operand: u32::from(halfword.swap_bytes()),
                            repeat: 1,
                            ..Cheat::default()
                        },
                    );
                    self.remaining_addresses -= 1;
                }

                if self.remaining_addresses != 0 {
                    address += 2;
                    self.incomplete_cheat = push_cheat(
                        set,
                        Cheat {
                            type_: CheatType::Assign,
                            width: 2,
                            address,
                            operand: u32::from(op2.swap_bytes()),
                            repeat: 1,
                            ..Cheat::default()
                        },
                    );
                    self.remaining_addresses -= 1;
                }

                if self.remaining_addresses == 0 {
                    self.incomplete_cheat = COMPLETE;
                } else {
                    address += 2;
                    self.incomplete_cheat = push_cheat(
                        set,
                        Cheat {
                            type_: CheatType::Assign,
                            width: 2,
                            address,
                            repeat: 1,
                            ..Cheat::default()
                        },
                    );
                }
            } else {
                let incomplete = &mut set.list[self.incomplete_cheat];
                incomplete.repeat = op1 & 0xFFFF;
                incomplete.address_offset = i32::from(op2);
                incomplete.operand_offset = (op1 >> 16) as i32;
                self.incomplete_cheat = COMPLETE;
            }
            return true;
        }

        let mut cheat = Cheat::default();
        match kind {
            0x0 => return true,
            0x1 => {
                if self.hook.is_some() {
                    return false;
                }
                self.hook = Some(Rc::new(GbaHook {
                    address: GBA_BASE_ROM0 | (op1 & (GBA_SIZE_ROM0 - 1)),
                    mode: MODE_THUMB,
                    patched_opcode: Cell::new(0),
                    refs: Cell::new(1),
                    reentries: Cell::new(0),
                }));
                return true;
            }
            0x2 => {
                cheat.type_ = CheatType::Or;
                cheat.width = 2;
            }
            0x3 => {
                cheat.type_ = CheatType::Assign;
                cheat.width = 1;
            }
            0x4 | 0x5 => {
                cheat.type_ = CheatType::Assign;
                cheat.width = 2;
            }
            0x6 => {
                cheat.type_ = CheatType::And;
                cheat.width = 2;
            }
            0x7 => {
                cheat.type_ = CheatType::IfEq;
                cheat.width = 2;
            }
            0x8 => {
                cheat.type_ = CheatType::Assign;
                cheat.width = 2;
            }
            0x9 => {
                self.reseed_codebreaker(op1, op2);
                return true;
            }
            0xA => {
                cheat.type_ = CheatType::IfNe;
                cheat.width = 2;
            }
            0xB => {
                cheat.type_ = CheatType::IfGt;
                cheat.width = 2;
            }
            0xC => {
                cheat.type_ = CheatType::IfLt;
                cheat.width = 2;
            }
            0xD => match op1 & 0x0FFF_FFFF {
                0x20 => {
                    set.list.push(Cheat {
                        type_: CheatType::IfNand,
                        width: 2,
                        address: GBA_BASE_IO | GBA_REG_KEYINPUT,
                        operand: u32::from(op2),
                        repeat: 1,
                        ..Cheat::default()
                    });
                    return true;
                }
                _ => return false,
            },
            0xE => {
                cheat.type_ = CheatType::Add;
                cheat.width = 2;
            }
            0xF => {
                cheat.type_ = CheatType::IfAnd;
                cheat.width = 2;
            }
            _ => return false,
        }

        cheat.address = op1 & 0x0FFF_FFFF;
        cheat.operand = u32::from(op2);
        cheat.repeat = 1;
        cheat.negative_repeat = 0;
        let index = push_cheat(set, cheat);
        if kind == 0x4 || kind == 0x5 {
            self.incomplete_cheat = index;
            if kind == 0x5 {
                self.remaining_addresses = i32::from(op2);
            }
        }
        true
    }

    fn reseed_codebreaker(&mut self, op1: u32, op2: u16) {
        self.cb_rng_state = u32::from((op2 & 0xFF) ^ 0x1111);
        for (i, entry) in self.cb_table.iter_mut().enumerate() {
            *entry = i as u8;
        }
        for _ in 0..0x50 {
            let x = self.swap_index();
            let y = self.swap_index();
            self.cb_table.swap(x, y);
        }

        self.cb_rng_state = 0x4EFA_D1C3;
        for _ in 0..((op1 >> 24) & 0xF) {
            self.cb_rng_state = self.rand();
        }
        self.cb_seeds[2] = self.rand();
        self.cb_seeds[3] = self.rand();

        self.cb_rng_state = u32::from(op2 >> 8) ^ 0xF254;
        for _ in 0..(op2 >> 8) {
            self.cb_rng_state = self.rand();
        }
        self.cb_seeds[0] = self.rand();
        self.cb_seeds[1] = self.rand();
        self.cb_master = op1;
    }

    fn rand(&mut self) -> u32 {
        let roll = self
            .cb_rng_state
            .wrapping_mul(0x41C6_4E6D)
            .wrapping_add(0x3039);
        let roll2 = roll.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        let roll3 = roll2.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        let mut mix = (roll << 14) & 0xC000_0000;
        mix |= (roll2 >> 1) & 0x3FFF_8000;
        mix |= (roll3 >> 16) & 0x7FFF;
        self.cb_rng_state = roll3;
        mix
    }

    fn swap_index(&mut self) -> usize {
        let mut roll = self.rand();
        let mut count: u32 = 0x30;
        if roll == count {
            roll = 0;
        }
        if roll < count {
            return roll as usize;
        }
        let mut bit: u32 = 1;
        while count < 0x1000_0000 && count < roll {
            count <<= 4;
            bit <<= 4;
        }
        while count < 0x8000_0000 && count < roll {
            count <<= 1;
            bit <<= 1;
        }
        let mut mask;
        loop {
            mask = 0;
            if roll >= count {
                roll -= count;
            }
            if roll >= count >> 1 {
                roll -= count >> 1;
                mask |= bit.rotate_right(1);
            }
            if roll >= count >> 2 {
                roll -= count >> 2;
                mask |= bit.rotate_right(2);
            }
            if roll >= count >> 3 {
                roll -= count >> 3;
                mask |= bit.rotate_right(3);
            }
            if roll == 0 || bit >> 4 == 0 {
                break;
            }
            bit >>= 4;
            count >>= 4;
        }
        mask &= 0xE000_0000;
        if mask == 0 || bit & 7 == 0 {
            return roll as usize;
        }
        if mask & bit.rotate_right(3) != 0 {
            roll += count >> 3;
        }
        if mask & bit.rotate_right(2) != 0 {
            roll += count >> 2;
        }
        if mask & bit.rotate_right(1) != 0 {
            roll += count >> 1;
        }
        roll as usize
    }

    fn add_par_line(&mut self, set: &mut CheatSetData, line: &[u8]) -> bool {
        let Some((op1, rest)) = hex32(line) else {
            return false;
        };
        let mut rest = rest;
        while rest.first() == Some(&b' ') {
            rest = &rest[1..];
        }
        let Some((op2, _)) = hex32(rest) else {
            return false;
        };
        self.add_par(set, op1, op2)
    }

    pub(crate) fn add_par(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        let (mut o1, mut o2) = (op1, op2);
        match self.gsa_version {
            gsa_version::PARV3 => {
                decrypt_game_shark(&mut o1, &mut o2, &self.gsa_seeds);
                self.add_par_raw(set, o1, o2)
            }
            gsa_version::PARV3_RAW => self.add_par_raw(set, o1, o2),
            _ => {
                self.set_game_shark_version(gsa_version::PARV3);
                decrypt_game_shark(&mut o1, &mut o2, &self.gsa_seeds);
                self.add_par_raw(set, o1, o2)
            }
        }
    }

    fn add_par_raw(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        if let Some(index) = self.incomplete_patch {
            set.rom_patches[index].value = op1;
            self.incomplete_patch = None;
            return true;
        }
        if self.incomplete_cheat != COMPLETE {
            let index = self.incomplete_cheat;
            let width = set.list[index].width;
            set.list[index].operand = op1 & width_mask(width);
            if index > 0 && set.list[index - 1].type_ == CheatType::IfButton {
                self.incomplete_cheat = COMPLETE;
                return true;
            }
            set.list[index].operand_offset = (op2 >> 24) as i32;
            set.list[index].repeat = (op2 >> 16) & 0xFF;
            set.list[index].address_offset = (op2 & 0xFFFF).wrapping_mul(width as u32) as i32;
            self.incomplete_cheat = COMPLETE;
            return true;
        }

        if op2 == 0x001D_C0DE {
            return true;
        }

        match op1 {
            0 => return self.add_par_special(set, op2),
            0xDEAD_FACE => {
                reseed_game_shark(&mut self.gsa_seeds, op2 as u16, &PAR3_T1, &PAR3_T2);
                return true;
            }
            _ => {}
        }

        if op1 >> 24 == 0xC4 {
            if self.hook.is_some() {
                return false;
            }
            self.hook = Some(Rc::new(GbaHook {
                address: GBA_BASE_ROM0 | (op1 & (GBA_SIZE_ROM0 - 2)),
                mode: MODE_THUMB,
                patched_opcode: Cell::new(0),
                refs: Cell::new(1),
                reentries: Cell::new(0),
            }));
            return true;
        }

        if op1 & 0x3800_0000 != 0 {
            return self.add_par_cond(set, op1, op2);
        }

        let mut width = 1 << ((op1 & 0x0600_0000) >> 25);
        let mut cheat = Cheat {
            address: par_addr(op1),
            operand_offset: 0,
            address_offset: 0,
            repeat: 1,
            ..Cheat::default()
        };
        match op1 & 0xC000_0000 {
            0x0000_0000 => {
                cheat.type_ = CheatType::Assign;
                cheat.address_offset = width;
                if width < 4 {
                    cheat.repeat = (op2 >> (width * 8)) + 1;
                }
            }
            0x4000_0000 => {
                cheat.type_ = CheatType::AssignIndirect;
                if width < 4 {
                    cheat.address_offset = ((op2 >> (width * 8)).wrapping_mul(width as u32)) as i32;
                }
            }
            0x8000_0000 => {
                cheat.type_ = CheatType::Add;
            }
            _ => {
                width = (((op1 >> 24) & 1) + 1) as i32;
                cheat.type_ = CheatType::Assign;
                cheat.address = GBA_BASE_IO | (op1 & 0x00FF_FFFF);
            }
        }
        let index = push_cheat(set, cheat);
        if op1 & 0x0100_0000 != 0 && (op1 & 0xFE00_0000) != 0xC600_0000 {
            return false;
        }

        set.list[index].width = width;
        set.list[index].operand = op2 & width_mask(width);
        true
    }

    fn add_par_cond(&mut self, set: &mut CheatSetData, op1: u32, op2: u32) -> bool {
        let condition = op1 & 0x3800_0000;
        let width = 1 << ((op1 & 0x0600_0000) >> 25);
        if op1 & 0xC000_0000 == 0xC000_0000 {
            return false;
        }
        let cheat = Cheat {
            address: par_addr(op1),
            width,
            operand: op2 & width_mask(width),
            address_offset: 0,
            operand_offset: 0,
            ..Cheat::default()
        };
        let index = push_cheat(set, cheat);
        match op1 & 0xC000_0000 {
            0x0000_0000 => {
                set.list[index].repeat = 1;
                set.list[index].negative_repeat = 0;
            }
            0x4000_0000 => {
                set.list[index].repeat = 2;
                set.list[index].negative_repeat = 0;
            }
            _ => {
                set.list[index].repeat = 0;
                set.list[index].negative_repeat = 0;
                if self.current_block != COMPLETE {
                    end_block(set, self.current_block);
                }
                self.current_block = index;
            }
        }

        let cheat = &mut set.list[index];
        cheat.type_ = match condition {
            0x0000_0000 => {
                cheat.operand = 0;
                CheatType::IfLand
            }
            0x0800_0000 => CheatType::IfEq,
            0x1000_0000 => CheatType::IfNe,
            0x1800_0000 => CheatType::IfLt,
            0x2000_0000 => CheatType::IfGt,
            0x2800_0000 => CheatType::IfUlt,
            0x3000_0000 => CheatType::IfUgt,
            _ => CheatType::IfAnd,
        };
        if width > 4 {
            cheat.width = 0;
            cheat.type_ = CheatType::Never;
        }
        true
    }

    fn add_par_special(&mut self, set: &mut CheatSetData, op2: u32) -> bool {
        let mut rom_patch: Option<usize> = None;
        match op2 & 0xFF00_0000 {
            0x0800_0000 => return false,
            0x1000_0000 | 0x1200_0000 | 0x1400_0000 => {
                let width = match op2 & 0xFF00_0000 {
                    0x1000_0000 => 1,
                    0x1200_0000 => 2,
                    _ => 4,
                };
                push_cheat(
                    set,
                    Cheat {
                        type_: CheatType::IfButton,
                        repeat: 1,
                        ..Cheat::default()
                    },
                );
                self.incomplete_cheat = push_cheat(
                    set,
                    Cheat {
                        type_: CheatType::Assign,
                        width,
                        repeat: 1,
                        address: par_addr(op2),
                        ..Cheat::default()
                    },
                );
            }
            0x1800_0000 => rom_patch = Some(0),
            0x1A00_0000 => rom_patch = Some(1),
            0x1C00_0000 => rom_patch = Some(2),
            0x1E00_0000 => rom_patch = Some(3),
            0x4000_0000 => {
                if self.current_block != COMPLETE {
                    end_block(set, self.current_block);
                    self.current_block = COMPLETE;
                    return true;
                }
                return false;
            }
            0x6000_0000 => {
                if self.current_block != COMPLETE {
                    else_block(set, self.current_block);
                    return true;
                }
                return false;
            }
            0x8000_0000 | 0x8200_0000 | 0x8400_0000 => {
                let width = match op2 & 0xFF00_0000 {
                    0x8000_0000 => 1,
                    0x8200_0000 => 2,
                    _ => 4,
                };
                self.incomplete_cheat = push_cheat(
                    set,
                    Cheat {
                        type_: CheatType::Assign,
                        width,
                        address: par_addr(op2),
                        ..Cheat::default()
                    },
                );
            }
            _ => {}
        }
        if let Some(_rom_patch) = rom_patch {
            let index = set.rom_patches.len();
            set.rom_patches.push(CheatPatch {
                address: GBA_BASE_ROM0 | ((op2 & 0x00FF_FFFF) << 1),
                applied: false,
                check: false,
                width: 2,
                ..CheatPatch::default()
            });
            self.incomplete_patch = Some(index);
        }
        true
    }

    pub(crate) fn add_vba_line(&mut self, set: &mut CheatSetData, line: &[u8]) -> bool {
        let Some((address, rest)) = hex32(line) else {
            return false;
        };
        if rest.first() != Some(&b':') {
            return false;
        }
        let mut rest = &rest[1..];
        let mut value = 0u32;
        let mut width = 0;
        while width < 4 {
            let Some((op, next)) = hex8(rest) else {
                break;
            };
            value = (value << 8) | u32::from(op);
            width += 1;
            rest = next;
        }
        if width == 0 || width == 3 {
            return false;
        }
        if !(GBA_BASE_ROM0..0x0E00_0000).contains(&address) {
            set.list.push(Cheat {
                type_: CheatType::Assign,
                width,
                address,
                operand: value,
                repeat: 1,
                ..Cheat::default()
            });
        } else {
            set.rom_patches.push(CheatPatch {
                address,
                segment: 0,
                value,
                width,
                applied: false,
                check_value: 0,
                check: false,
            });
        }
        true
    }
}

fn par_addr(x: u32) -> u32 {
    (x & 0xFFFFF) | ((x << 4) & 0x0F00_0000)
}

fn end_block(set: &mut CheatSetData, index: usize) {
    let size = set.list.len() - index - 1;
    let current = &mut set.list[index];
    if current.repeat != 0 {
        current.negative_repeat = size.wrapping_sub(current.repeat as usize) as u32;
    } else {
        current.repeat = size as u32;
    }
}

fn else_block(set: &mut CheatSetData, index: usize) {
    let size = set.list.len() - index - 1;
    set.list[index].repeat = size as u32;
}

fn decrypt_game_shark(op1: &mut u32, op2: &mut u32, seeds: &[u32; 4]) {
    let mut sum: u32 = 0xC6EF_3720;
    for _ in 0..32 {
        *op2 = op2.wrapping_sub(
            ((*op1 << 4).wrapping_add(seeds[2]))
                ^ (*op1).wrapping_add(sum)
                ^ ((*op1 >> 5).wrapping_add(seeds[3])),
        );
        *op1 = op1.wrapping_sub(
            ((*op2 << 4).wrapping_add(seeds[0]))
                ^ (*op2).wrapping_add(sum)
                ^ ((*op2 >> 5).wrapping_add(seeds[1])),
        );
        sum = sum.wrapping_sub(0x9E37_79B9);
    }
}

fn reseed_game_shark(seeds: &mut [u32; 4], params: u16, t1: &[u8; 256], t2: &[u8; 256]) {
    let s0 = (params >> 8) as usize;
    let s1 = (params & 0xFF) as usize;
    for y in 0..4 {
        for x in 0..4 {
            let z = t1[(s0 + x) & 0xFF].wrapping_add(t2[(s1 + y) & 0xFF]);
            seeds[y] = (seeds[y] << 8) | u32::from(z);
        }
    }
}

fn decrypt_codebreaker(cheats: &mut GbaDecoder, op1: &mut u32, op2: &mut u16) {
    let mut buffer = [
        (*op1 >> 24) as u8,
        (*op1 >> 16) as u8,
        (*op1 >> 8) as u8,
        *op1 as u8,
        (*op2 >> 8) as u8,
        *op2 as u8,
    ];
    for i in (0..cheats.cb_table.len()).rev() {
        let offset_x = i >> 3;
        let offset_y = usize::from(cheats.cb_table[i] >> 3);
        let bit_x = i & 7;
        let bit_y = cheats.cb_table[i] & 7;

        let x = (buffer[offset_x] >> bit_x) & 1;
        let y = (buffer[offset_y] >> bit_y) & 1;
        let mut x2 = buffer[offset_x] & !(1u8 << bit_x);
        if y != 0 {
            x2 |= 1u8 << bit_x;
        }
        buffer[offset_x] = x2;

        let mut y2 = buffer[offset_y] & !(1u8 << bit_y);
        if x != 0 {
            y2 |= 1u8 << bit_y;
        }
        buffer[offset_y] = y2;
    }
    store_byteswap(&buffer, op1, op2);

    *op1 ^= cheats.cb_seeds[0];
    *op2 ^= cheats.cb_seeds[1] as u16;

    buffer = [
        (*op1 >> 24) as u8,
        (*op1 >> 16) as u8,
        (*op1 >> 8) as u8,
        *op1 as u8,
        (*op2 >> 8) as u8,
        *op2 as u8,
    ];
    let master = cheats.cb_master;
    for i in 0..5 {
        buffer[i] ^= ((master >> 8) ^ u32::from(buffer[i + 1])) as u8;
    }
    buffer[5] ^= (master >> 8) as u8;
    for i in (1..=5).rev() {
        buffer[i] ^= (master ^ u32::from(buffer[i - 1])) as u8;
    }
    buffer[0] ^= master as u8;
    store_byteswap(&buffer, op1, op2);

    *op1 ^= cheats.cb_seeds[2];
    *op2 ^= cheats.cb_seeds[3] as u16;
}

fn store_byteswap(buffer: &[u8; 6], op1: &mut u32, op2: &mut u16) {
    *op1 = (u32::from(buffer[0]) << 24)
        | (u32::from(buffer[1]) << 16)
        | (u32::from(buffer[2]) << 8)
        | u32::from(buffer[3]);
    *op2 = (u16::from(buffer[4]) << 8) | u16::from(buffer[5]);
}

/// `GBACheatAddressIsReal`.
#[must_use]
pub fn address_is_real(address: u32) -> i32 {
    match address >> 24 {
        0x0 => -0x80,
        0x2 => {
            if address & 0x00FF_FFFF > 0x0004_0000 {
                -0x40
            } else {
                0x20
            }
        }
        0x3 => {
            if address & 0x00FF_FFFF > 0x0000_8000 {
                -0x40
            } else {
                0x20
            }
        }
        0x4 => {
            if address & 0x00FF_FFFF > 0x0000_0400 {
                -0x80
            } else {
                0x10
            }
        }
        0x5 => {
            if address & 0x00FF_FFFF > 0x0000_0400 {
                -0x80
            } else {
                -0x8
            }
        }
        0x6 => {
            if address & 0x00FF_FFFF > 0x0001_8000 {
                -0x80
            } else {
                -0x8
            }
        }
        0x7 => {
            if address & 0x00FF_FFFF > 0x0000_0400 {
                -0x80
            } else {
                -0x8
            }
        }
        0x8..=0xD => -0x8,
        0xE | 0xF => {
            if address & 0x00FF_FFFF > 0x0001_0000 {
                -0x80
            } else {
                -0x8
            }
        }
        _ => -0xC0,
    }
}

/// `GBACheatGameSharkProbability`.
#[must_use]
pub fn game_shark_probability(op1: u32, op2: u32) -> i32 {
    if op2 == 0x001D_C0DE {
        return 0x100;
    }
    let address = op1 & 0x0FFF_FFFF;
    let mut probability = 0;
    match op1 >> 28 {
        0x0 => {
            probability += 0x20;
            if op2 & 0xFFFF_FF00 != 0 {
                probability -= 0x10;
            }
            probability += address_is_real(address);
        }
        0x1 => {
            probability += 0x20;
            if op2 & 0xFFFF_0000 != 0 {
                probability -= 0x10;
            }
            probability += address_is_real(address);
        }
        0x2 => {
            probability += 0x20;
            probability += address_is_real(address);
        }
        0x6 => {
            probability += 0x20;
            if op2 & 0xCFFF_0000 != 0 {
                probability -= 0x10;
            }
        }
        0x8 => probability += 0x10,
        0xD => {
            probability += 0x20;
            if op2 & 0xFFCF_0000 != 0 {
                probability -= 0x10;
            }
            probability += address_is_real(address);
        }
        0xE => {
            probability += 0x20;
            probability += address_is_real(op2);
            if op1 & 0x0F00_0000 != 0 {
                probability -= 0x10;
            }
        }
        0xF => {
            probability += 0x20;
            if op2 & 0xFFFF_0000 != 0 {
                probability -= 0x10;
            }
        }
        _ => probability -= 0x40,
    }
    probability
}

/// `GBACheatProActionReplayProbability`.
#[must_use]
pub fn par_probability(op1: u32, op2: u32) -> i32 {
    if op2 == 0x001D_C0DE {
        return 0x100;
    }
    if op1 == 0xDEAD_FACE && op2 & 0xFFFF_0000 == 0 {
        return 0x100;
    }
    let mut probability = 0;
    if op1 == 0 {
        probability += 0x40;
        let address = par_addr(op2);
        match op2 & 0xFE00_0000 {
            0x8000_0000 | 0x8200_0000 | 0x8400_0000 => {
                probability += address_is_real(address);
            }
            0x1800_0000 | 0x1A00_0000 | 0x1C00_0000 | 0x1E00_0000 => {}
            0x0000_0000 | 0x0800_0000 | 0x1000_0000 | 0x1200_0000 | 0x1400_0000 | 0x4000_0000
            | 0x6000_0000 => {
                if op2 & 0x0100_0000 != 0 {
                    probability -= 0x40;
                }
            }
            _ => probability -= 0x40,
        }
        return probability;
    }
    let width = (op1 & 0x0600_0000) >> 22;
    if op1 & 0x3800_0000 != 0 {
        probability += 0x20;
        if width >= 24 {
            return 0;
        }
        if op2 & !((1u32 << width) - 1) != 0 {
            probability -= 0x10;
        }
    } else {
        let address = par_addr(op1);
        probability += 0x20;
        match op1 & 0xC000_0000 {
            0x8000_0000 => {
                if op2 & !((1u32 << width) - 1) != 0 {
                    probability -= 0x10;
                }
                probability += address_is_real(address);
                if op1 & 0x0100_0000 != 0 {
                    return 0;
                }
            }
            0x0000_0000 | 0x4000_0000 => {
                probability += address_is_real(address);
                if op1 & 0x0100_0000 != 0 {
                    return 0;
                }
            }
            _ => {}
        }
    }
    probability
}
