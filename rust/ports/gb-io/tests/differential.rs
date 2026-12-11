//! Differential tests for the GB I/O register block against `src/gb/io.c`.
//!
//! Every case seeds the same state into the C oracle and the Rust port, drives both with
//! identical register accesses, then compares the whole machine state: the I/O page, `IE`,
//! model, double-speed latch, SGB packet assembler, audio PSG, timer schedule, video
//! palette/STAT state, the renderer callback stream and every unit callback.

mod support;

use gb_audio::AudioStyle;
use gb_io::{GB_MODEL_AGB, GB_MODEL_CGB, GB_MODEL_DMG, GB_MODEL_SCGB, GB_MODEL_SGB, GB_MODEL_SGB2};
use support::{Fixture, Rng};

const MODELS: [u32; 7] = [
    GB_MODEL_DMG,
    GB_MODEL_SGB,
    0x40,
    GB_MODEL_SGB2,
    GB_MODEL_CGB,
    GB_MODEL_SCGB,
    GB_MODEL_AGB,
];

const AUDIO_REGISTERS: [u8; 21] = [
    0x10, 0x11, 0x12, 0x13, 0x14, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E, 0x20, 0x21,
    0x22, 0x23, 0x24, 0x25, 0x26,
];
const CGB_REGISTERS: [u8; 20] = [
    0x4C, 0x4D, 0x4F, 0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x68, 0x69, 0x6A, 0x6B, 0x6C, 0x70,
    0x72, 0x73, 0x74, 0x75,
];

#[test]
fn reset_matches_oracle_for_every_model() {
    for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
        for model in 0u32..=0xFF {
            let mut fixture = Fixture::new(model, style);
            fixture.reset();
            fixture.assert_state(&format!("reset model={model:#04X} style={style:?}"));
        }
    }
}

#[test]
fn init_matches_oracle() {
    for model in MODELS {
        let mut fixture = Fixture::new(model, AudioStyle::Cgb);
        fixture.write(0x26, 0x80);
        fixture.write(0x40, 0x91);
        fixture.init();
        fixture.assert_state(&format!("init model={model:#04X}"));
    }
}

#[test]
fn exhaustive_write_matches_oracle() {
    let values = [0x00u8, 0x01, 0x0F, 0x10, 0x55, 0x7F, 0x80, 0xAA, 0xFC, 0xFF];
    for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
        for model in [GB_MODEL_DMG, GB_MODEL_SGB, GB_MODEL_CGB] {
            for address in 0u8..=0xFF {
                for value in values {
                    let mut fixture = Fixture::new(model, style);
                    fixture.reset();
                    fixture.clear_log();
                    fixture.set_machine(model, 0, 0, 0, 3, 0xF3, true);
                    fixture.write(address, value);
                    fixture.assert_state(&format!(
                        "write FF{address:02X}={value:#04X} model={model:#04X} style={style:?}"
                    ));
                }
            }
        }
    }
}

#[test]
fn exhaustive_read_matches_oracle() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    for style in [AudioStyle::Dmg, AudioStyle::Cgb, AudioStyle::Agb] {
        for model in [GB_MODEL_DMG, GB_MODEL_SGB, GB_MODEL_CGB] {
            let mut fixture = Fixture::new(model, style);
            fixture.reset();
            fixture.set_machine(model, 0, 0, 0, 3, 0xF3, true);
            for address in 0u8..=0xFF {
                fixture.read(address);
            }
            fixture.assert_state("reads after reset");

            for _ in 0..96 {
                let address = rng.next_u8();
                fixture.write(address, rng.next_u8());
            }
            for address in 0u8..=0xFF {
                fixture.read(address);
            }
            fixture.assert_state(&format!(
                "reads after writes model={model:#04X} style={style:?}"
            ));
        }
    }
}

#[test]
fn cgb_register_gating_matches_oracle() {
    let values = [0x00u8, 0x01, 0x55, 0x80, 0xA5, 0xFF];
    for model in MODELS {
        for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
            let mut fixture = Fixture::new(model, style);
            fixture.reset();
            fixture.set_machine(model, 0, 0, 0, 3, 0xFF, true);
            fixture.set_hdma5_return(0x5A);
            for &register in &CGB_REGISTERS {
                for value in values {
                    fixture.write(register, value);
                    fixture.assert_state(&format!(
                        "CGB write FF{register:02X}={value:#04X} model={model:#04X}"
                    ));
                    fixture.read(register);
                    fixture.assert_state("CGB read");
                }
            }
        }
    }
}

#[test]
fn bank_demotion_matches_oracle() {
    for model in [GB_MODEL_CGB, GB_MODEL_SCGB, GB_MODEL_AGB] {
        for key0 in [0x00u8, 0x01, 0x7F, 0x80, 0xFF] {
            for bank in [0x00u8, 0x01, 0xFE, 0xFF] {
                let mut fixture = Fixture::new(model, AudioStyle::Cgb);
                fixture.reset();
                fixture.clear_log();
                fixture.write(0x4C, key0);
                fixture.write(0x50, bank);
                fixture.assert_state(&format!(
                    "BANK demotion model={model:#04X} key0={key0:#04X} bank={bank:#04X}"
                ));
            }
        }
    }
}

#[test]
fn audio_gate_wave_and_pcm_match_oracle() {
    let mut rng = Rng::new(0xFEED_FACE_DEAD_BEEF);
    for style in [
        AudioStyle::Dmg,
        AudioStyle::Cgb,
        AudioStyle::Agb,
        AudioStyle::Gba,
    ] {
        for model in [GB_MODEL_DMG, GB_MODEL_SGB, GB_MODEL_CGB] {
            let mut fixture = Fixture::new(model, style);
            fixture.reset();
            fixture.set_machine(model, 0, 0, 0, 3, 0xF3, true);
            for step in 0..160 {
                match rng.range(5) {
                    0..=2 => {
                        let register =
                            AUDIO_REGISTERS[rng.range(AUDIO_REGISTERS.len() as u32) as usize];
                        fixture.write(register, rng.next_u8());
                    }
                    3 => {
                        let register = 0x30 + rng.range(16) as u8;
                        if rng.range(2) == 0 {
                            fixture.write(register, rng.next_u8());
                        } else {
                            fixture.read(register);
                        }
                    }
                    _ => {
                        let register = if rng.range(2) == 0 { 0x76 } else { 0x77 };
                        fixture.read(register);
                    }
                }
                fixture.assert_state(&format!(
                    "audio step {step} model={model:#04X} style={style:?}"
                ));
            }
        }
    }
}

#[test]
fn timer_double_speed_matches_oracle() {
    for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
        for double_speed in [0u32, 1] {
            for until in [-4, -3, -2, -1, 0, 1, 2, 3, 4, 7, 16, 64] {
                for execution_state in [0, 1, 2, 3, 7] {
                    for value in [0u8, 1, 0x80, 0xFF] {
                        let mut fixture = Fixture::new(GB_MODEL_CGB, style);
                        fixture.reset();
                        fixture.set_machine(
                            GB_MODEL_CGB,
                            double_speed,
                            0x1000,
                            7,
                            execution_state,
                            0xF3,
                            true,
                        );
                        fixture.set_timer(0x37, 42, 16, until, 100, true, true);
                        fixture.clear_log();
                        fixture.write(0x05, value);
                        fixture.assert_state(&format!(
                            "TIMA ds={double_speed} until={until} exec={execution_state} value={value:#04X}"
                        ));
                        fixture.write(0x06, value);
                        fixture.assert_state("TMA");
                        fixture.write(0x07, value);
                        fixture.assert_state("TAC");
                        fixture.write(0x04, value);
                        fixture.assert_state("DIV");
                        fixture.assert_state("after timer group");
                    }
                }
            }
        }
    }
}

#[test]
fn joypad_and_sgb_matches_oracle() {
    let mut rng = Rng::new(0x0BAD_C0DE_CAFE_F00D);
    for model in [
        GB_MODEL_DMG,
        GB_MODEL_SGB,
        GB_MODEL_SGB2,
        GB_MODEL_SCGB,
        GB_MODEL_AGB,
    ] {
        for allow in [false, true] {
            let mut fixture = Fixture::new(model, AudioStyle::Dmg);
            fixture.reset();
            fixture.set_machine(model, 0, 0, 0, 3, 0xF3, allow);
            let mut packet = [0u8; 16];
            for (index, byte) in packet.iter_mut().enumerate() {
                *byte = (index as u8).wrapping_mul(17);
            }
            fixture.set_sgb(
                rng.next_u8(),
                rng.next_u8(),
                rng.range(130) as i32 - 2,
                rng.next_u8() & 3,
                rng.range(2) != 0,
                &packet,
            );
            fixture.clear_log();
            for step in 0..200 {
                match rng.range(4) {
                    0 | 1 => fixture.write(0x00, rng.next_u8()),
                    2 => {
                        fixture.read(0x00);
                    }
                    _ => fixture.test_keypad_irq(),
                }
                fixture.assert_state(&format!(
                    "joypad step {step} model={model:#04X} allow={allow}"
                ));
            }
        }
    }
}

#[test]
fn palette_index_and_increment_match_oracle() {
    let mut rng = Rng::new(0xABCD_1234_5678_9EF0);
    for model in [GB_MODEL_CGB, GB_MODEL_SCGB, GB_MODEL_AGB] {
        for mode in [0i32, 3] {
            let mut fixture = Fixture::new(model, AudioStyle::Cgb);
            fixture.reset();
            fixture.set_machine(model, 0, 0, 0, 3, 0xFF, true);
            fixture.set_video(mode, 77, 12, 0, 3, 0, 0, false, false);
            for index in 0..64 {
                fixture.set_video_palette(index, (index as u16).wrapping_mul(0x0101));
            }
            fixture.clear_log();
            for step in 0..160 {
                let register = match rng.range(4) {
                    0 => 0x68u8,
                    1 => 0x69,
                    2 => 0x6A,
                    _ => 0x6B,
                };
                if rng.range(2) == 0 {
                    fixture.write(register, rng.next_u8());
                } else {
                    fixture.read(register);
                }
                fixture.assert_state(&format!(
                    "palette step {step} model={model:#04X} mode={mode}"
                ));
            }
        }
    }
}

#[test]
fn register_side_effects_match_oracle() {
    let mut rng = Rng::new(0x5555_AAAA_3333_CCCC);
    for model in MODELS {
        let mut fixture = Fixture::new(model, AudioStyle::Cgb);
        fixture.reset();
        fixture.set_machine(model, 0, 0x800, 11, 3, 0xF3, true);
        fixture.set_hdma5_return(0x96);
        fixture.clear_log();
        for step in 0..320 {
            let register = match rng.range(14) {
                0 => 0x01,  // SB
                1 => 0x02,  // SC
                2 => 0x0F,  // IF
                3 => 0xFF,  // IE
                4 => 0x41,  // STAT
                5 => 0x45,  // LYC
                6 => 0x46,  // DMA
                7 => 0x47,  // BGP
                8 => 0x48,  // OBP0
                9 => 0x49,  // OBP1
                10 => 0x50, // BANK
                11 => 0x55, // HDMA5
                12 => 0x70, // SVBK
                _ => 0x40,  // LCDC
            };
            if rng.range(3) == 0 {
                fixture.read(register);
            } else {
                fixture.write(register, rng.next_u8());
            }
            fixture.assert_state(&format!(
                "side-effect step {step} model={model:#04X} register=FF{register:02X}"
            ));
        }
    }
}

#[test]
fn serialize_deserialize_matches_oracle() {
    let mut rng = Rng::new(0x1357_9BDF_2468_ACE0);
    for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
        for model in [GB_MODEL_DMG, GB_MODEL_SGB, GB_MODEL_CGB] {
            for enabled in [false, true] {
                let mut fixture = Fixture::new(model, style);
                fixture.reset();
                fixture.set_machine(model, 0, 0, 0, 3, 0xF3, true);
                for _ in 0..128 {
                    fixture.write(rng.next_u8(), rng.next_u8());
                }
                if enabled {
                    fixture.write(0x26, 0x80);
                } else {
                    fixture.write(0x26, 0x00);
                }
                fixture.assert_state("before serialize");

                let state = fixture.serialize();
                fixture.assert_state("after serialize");

                let mut decoded = Fixture::new(model, style);
                decoded.reset();
                decoded.set_machine(model, 0, 0, 0, 3, 0xF3, true);
                decoded.clear_log();
                decoded.deserialize(&state);
                decoded.assert_state(&format!(
                    "deserialize model={model:#04X} style={style:?} enabled={enabled}"
                ));
            }
        }
    }
}

#[test]
fn random_mixed_trace_matches_oracle() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    for style in [AudioStyle::Dmg, AudioStyle::Cgb] {
        for model in [GB_MODEL_DMG, GB_MODEL_SGB, GB_MODEL_CGB] {
            let mut fixture = Fixture::new(model, style);
            fixture.reset();
            for case in 0..60 {
                if rng.range(10) == 0 {
                    fixture.set_machine(
                        model,
                        rng.range(2),
                        rng.next_u64() as u32 & 0xFFFF,
                        rng.next_u64() as i32 & 0x3FF,
                        (rng.range(6) * 4 + rng.range(4)) as i32,
                        rng.next_u8(),
                        rng.range(2) != 0,
                    );
                    fixture.set_timer(
                        rng.next_u64() as u32 & 0x3FF,
                        rng.next_u64() as i32 & 0x7FF,
                        1 << rng.range(10),
                        rng.next_u64() as i32 & 0x1FF,
                        rng.next_u64() as i32 & 0x1FF,
                        rng.range(2) != 0,
                        rng.range(2) != 0,
                    );
                    fixture.set_video(
                        rng.range(4) as i32,
                        rng.range(154) as i32,
                        rng.range(160) as i32,
                        rng.next_u64() as i32 & 0xFFF,
                        rng.next_u8() as i32,
                        rng.next_u8() as i32,
                        rng.next_u8() as i32,
                        rng.range(2) != 0,
                        rng.range(2) != 0,
                    );
                    if rng.range(4) == 0 {
                        let mut packet = [0u8; 16];
                        for byte in &mut packet {
                            *byte = rng.next_u8();
                        }
                        fixture.set_sgb(
                            rng.next_u8(),
                            rng.next_u8(),
                            rng.range(130) as i32 - 1,
                            rng.next_u8() & 3,
                            rng.range(2) != 0,
                            &packet,
                        );
                    }
                    if rng.range(4) == 0 {
                        fixture.clear_log();
                    }
                }
                for step in 0..24 {
                    if rng.range(3) == 0 {
                        let address = rng.next_u8();
                        fixture.read(address);
                        fixture.assert_state(&format!(
                            "{style:?} model={model:#04X} case {case} step {step} read FF{address:02X}"
                        ));
                    } else {
                        let address = if rng.range(3) == 0 {
                            AUDIO_REGISTERS[rng.range(AUDIO_REGISTERS.len() as u32) as usize]
                        } else {
                            rng.next_u8()
                        };
                        fixture.write(address, rng.next_u8());
                        fixture.assert_state(&format!(
                            "{style:?} model={model:#04X} case {case} step {step} write FF{address:02X}"
                        ));
                    }
                }
            }
        }
    }
}
