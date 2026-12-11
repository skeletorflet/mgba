//! Differential tests for the GB cheat parsers against `src/gb/cheats.c`.
//!
//! The C oracle runs the real `GBCheatAddLine`, `GBCheatDeviceCreate` and `mCheatRefresh`; the
//! Rust side runs the `cheats` crate's GB parser and device. Each line is decoded with the same
//! type selector, every parsed operation and ROM patch field is compared, and applying the set
//! is compared byte for byte over a 64 KiB address space.

mod support;

use gb_peripherals::cheats::cheat_type;
use support::{CheatFixture, MEMORY_SIZE, Rng};

const KINDS: [i32; 4] = [
    cheat_type::AUTODETECT,
    cheat_type::GAMESHARK,
    cheat_type::GAME_GENIE,
    cheat_type::VBA,
];

fn pattern() -> Vec<u8> {
    let mut memory = vec![0u8; MEMORY_SIZE];
    for (index, byte) in memory.iter_mut().enumerate() {
        *byte = (index as u8).wrapping_mul(37).wrapping_add(0xA5);
    }
    memory
}

fn check_line(line: &str, kind: i32) {
    let mut fixture = CheatFixture::new(pattern());
    let index = fixture.create_set(Some("line"));
    let accepted = fixture.add_line(index, line, kind);
    let label = format!("{line:?} kind {kind}");
    fixture.assert_parsed(index, &label);
    if accepted {
        fixture.refresh(index);
        fixture.assert_parsed(index, &label);
        fixture.assert_memory(&label);
    }
}

#[test]
fn gameshark_lines_match() {
    for line in [
        "01FF0F00",
        "00000000",
        "FFFFFFFF",
        "12345678",
        "ABCDEF01",
        "01FF0F00 trailing",
    ] {
        check_line(line, cheat_type::GAMESHARK);
        check_line(line, cheat_type::AUTODETECT);
    }
}

#[test]
fn codebreaker_lines_match() {
    for line in [
        "0101AB-CD",
        "FFFF00-00",
        "000000-00",
        "1234CD-EF",
        "0101AB-CD trailing",
        "0101AB-",
        "0101AB-ZZ",
        "0101-AB",
        "FFFF-00",
    ] {
        check_line(line, cheat_type::AUTODETECT);
    }
}

#[test]
fn vba_lines_match() {
    for line in [
        "0100:AB",
        "FFFF:00",
        "C000:12",
        "0100:",
        "0100:ZZ",
        "0100:AB trailing",
        "0100AB12",
    ] {
        check_line(line, cheat_type::VBA);
        check_line(line, cheat_type::AUTODETECT);
    }
}

#[test]
fn game_genie_lines_match() {
    for line in [
        "ABC-DEF",
        "ABC-DEF-123",
        "000-000-000",
        "FFF-FFF",
        "FFF-FFF-FFF",
        "ABC-DE",
        "ABC-DEF-",
        "ABC-DEFG",
        "ABC-DEF-1234",
        "abc-def",
    ] {
        check_line(line, cheat_type::GAME_GENIE);
        check_line(line, cheat_type::AUTODETECT);
    }
}

#[test]
fn invalid_lines_rejected_per_format() {
    for kind in KINDS {
        for line in [
            "",
            "0",
            "G",
            "ZZZZZZZZ",
            "0100",
            "0100:",
            "0101-",
            "ABC",
            "ABC-",
            "ABC-DEF-",
            "ABC-DEF-ZZZ",
            "-",
            "-ABC-DEF",
            "ABCDEFGHI",
        ] {
            check_line(line, kind);
        }
    }
}

#[test]
fn explicit_formats_reject_other_shapes() {
    // Each format only accepts its own grammar.
    for line in ["01FF0F00", "ABC-DEF", "0100:AB", "0101AB-CD", "0101-AB"] {
        for kind in KINDS {
            check_line(line, kind);
        }
    }
}

#[test]
fn multiple_lines_apply_and_reenable() {
    let mut fixture = CheatFixture::new(pattern());
    let index = fixture.create_set(Some("multi"));
    assert!(fixture.add_line(index, "0101AB-CD", cheat_type::AUTODETECT));
    assert!(fixture.add_line(index, "0202CD-EF", cheat_type::AUTODETECT));
    assert!(fixture.add_line(index, "0300:EF", cheat_type::VBA));
    assert!(fixture.add_line(index, "ABC-DEF", cheat_type::GAME_GENIE));
    fixture.assert_parsed(index, "multi");

    fixture.refresh(index);
    fixture.assert_parsed(index, "multi refresh");
    fixture.assert_memory("multi refresh");

    fixture.set_enabled(index, false);
    fixture.refresh(index);
    fixture.assert_parsed(index, "disabled refresh");
    fixture.assert_memory("disabled refresh");

    fixture.set_enabled(index, true);
    fixture.refresh(index);
    fixture.assert_memory("reenabled refresh");
}

#[test]
fn random_lines_match() {
    let mut rng = Rng::new(0x5EED_1234_ABCD_0001);
    let alphabet = b"0123456789ABCDEFabcdef-: XYZG";

    for kind in KINDS {
        let mut fixture = CheatFixture::new(pattern());
        for case in 0..300 {
            let length = rng.range(15) as usize;
            let mut line = String::with_capacity(length);
            for _ in 0..length {
                line.push(alphabet[rng.range(alphabet.len() as u32) as usize] as char);
            }
            let index = fixture.create_set(None);
            let accepted = fixture.add_line(index, &line, kind);
            let label = format!("random case {case} kind {kind} {line:?}");
            fixture.assert_parsed(index, &label);
            if accepted {
                fixture.refresh(index);
                fixture.assert_parsed(index, &label);
                fixture.assert_memory(&label);
            }
        }
    }
}
