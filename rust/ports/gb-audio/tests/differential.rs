//! Differential tests for the GB audio port against `src/gb/audio.c` + `src/gb/io.c`.
//!
//! Every case starts from the same reset, then drives the C original and the Rust [`Audio`]
//! through identical register writes, wave RAM accesses, frame-sequencer calls and timing
//! advances. At each checkpoint the whole PSG state, the IO page, the audio ring buffer, the
//! sample-event schedule and the `postAudioFrame`/`postAudioBuffer` logs are compared.

mod support;

use gb_audio::{
    AudioStyle, GB_REG_NR10, GB_REG_NR11, GB_REG_NR12, GB_REG_NR13, GB_REG_NR14, GB_REG_NR21,
    GB_REG_NR22, GB_REG_NR23, GB_REG_NR24, GB_REG_NR30, GB_REG_NR31, GB_REG_NR32, GB_REG_NR33,
    GB_REG_NR34, GB_REG_NR41, GB_REG_NR42, GB_REG_NR43, GB_REG_NR44, GB_REG_NR50, GB_REG_NR51,
    GB_REG_NR52, GB_REG_PCM12, GB_REG_PCM34, GB_REG_WAVE_0,
};
use support::{Fixture, Rng};

const STYLES: [AudioStyle; 4] = [
    AudioStyle::Dmg,
    AudioStyle::Cgb,
    AudioStyle::Agb,
    AudioStyle::Gba,
];
const MODELS: [u32; 5] = [0x00, 0x20, 0x40, 0x80, 0xC0];

const REGISTERS: [u8; 21] = [
    GB_REG_NR10,
    GB_REG_NR11,
    GB_REG_NR12,
    GB_REG_NR13,
    GB_REG_NR14,
    GB_REG_NR21,
    GB_REG_NR22,
    GB_REG_NR23,
    GB_REG_NR24,
    GB_REG_NR30,
    GB_REG_NR31,
    GB_REG_NR32,
    GB_REG_NR33,
    GB_REG_NR34,
    GB_REG_NR41,
    GB_REG_NR42,
    GB_REG_NR43,
    GB_REG_NR44,
    GB_REG_NR50,
    GB_REG_NR51,
    GB_REG_NR52,
];

fn label(style: AudioStyle, model: u32, case: usize, step: usize) -> String {
    format!("{style:?} model {model:#04X} case {case} step {step}")
}

/// A randomized register value that keeps triggers, stops and zombie envelopes common.
fn register_value(rng: &mut Rng, address: u8) -> u8 {
    let mut value = rng.next_u8();
    match address {
        GB_REG_NR14 | GB_REG_NR24 | GB_REG_NR34 | GB_REG_NR44 => {
            if rng.range(3) != 0 {
                value |= 0x80;
            } else {
                value &= 0x7F;
            }
            if rng.range(2) != 0 {
                value |= 0x40;
            } else {
                value &= !0x40;
            }
        }
        GB_REG_NR12 | GB_REG_NR22 | GB_REG_NR42 => {
            if rng.range(4) == 0 {
                value &= !0x07;
            }
            if rng.range(3) == 0 {
                value = (value & 0x0F) | 0xF0;
            }
        }
        GB_REG_NR10 => {
            value &= 0x7F;
            if rng.range(3) == 0 {
                value &= !0x07;
            }
        }
        GB_REG_NR30 => {
            if rng.range(4) != 0 {
                value |= 0x80;
            } else {
                value &= 0x7F;
            }
        }
        GB_REG_NR43 => {
            value = (value & 0x0F) | ((rng.range(16) as u8) << 4);
            if rng.range(3) == 0 {
                value |= 0x08;
            } else {
                value &= !0x08;
            }
        }
        GB_REG_NR52 => {
            if rng.range(4) != 0 {
                value |= 0x80;
            } else {
                value &= 0x7F;
            }
        }
        GB_REG_NR50 => value &= 0x77,
        GB_REG_NR51 => {}
        _ => {}
    }
    value
}

fn wave_address(rng: &mut Rng) -> u8 {
    GB_REG_WAVE_0 + rng.range(16) as u8
}

#[test]
fn reset_matches_oracle() {
    for style in STYLES {
        for model in MODELS {
            let fixture = Fixture::new(style, model, 2048);
            fixture.assert_state(&format!("reset {style:?} model {model:#04X}"));
            assert_eq!(fixture.audio.sample_interval, 1024);
            assert_eq!(
                fixture.audio.timing_factor,
                if style == AudioStyle::Gba { 4 } else { 2 }
            );
            let expected_ch1 = u8::from(model & 0x20 == 0);
            assert_eq!(fixture.host.io[usize::from(GB_REG_NR52)], expected_ch1);
        }
    }
}

#[test]
fn reset_after_activity_matches() {
    let mut rng = Rng::new(0x1111_2222_3333_4444);
    for style in STYLES {
        for model in MODELS {
            let mut fixture = Fixture::new(style, model, 64);
            fixture.write(GB_REG_NR12, 0xF1);
            fixture.write(GB_REG_NR14, 0x80);
            fixture.write(GB_REG_NR30, 0x80);
            fixture.write(GB_REG_NR32, 0x40);
            fixture.write(GB_REG_NR34, 0x80);
            fixture.tick(1234);
            fixture.update_frame();
            fixture.read(GB_REG_WAVE_0);
            fixture.assert_state(&format!("before reset {style:?} model {model:#04X}"));

            fixture.reset();
            fixture.assert_state(&format!("after reset {style:?} model {model:#04X}"));

            for step in 0..8 {
                fixture.tick(rng.range(3000) as i32);
                fixture.update_frame();
                fixture.assert_state(&format!(
                    "after reset step {step} {style:?} model {model:#04X}"
                ));
            }
        }
    }
}

#[test]
fn random_register_sequences_match() {
    let mut rng = Rng::new(0x1234_5678_9ABC_DEF0);
    for style in STYLES {
        for model in MODELS {
            for case in 0..12 {
                let samples = [1, 8, 64, 2048][case % 4];
                let mut fixture = Fixture::new(style, model, samples);
                let internal_div = rng.next_u64() as u32;
                let double_speed = rng.range(2);
                fixture.set_machine(internal_div, double_speed, model);
                fixture.assert_state(&format!("{style:?} case {case} init"));

                for step in 0..200 {
                    let tag = label(style, model, case, step);
                    match rng.range(100) {
                        0..=39 => {
                            let index = rng.range(REGISTERS.len() as u32) as usize;
                            let address = REGISTERS[index];
                            let value = register_value(&mut rng, address);
                            fixture.write(address, value);
                        }
                        40..=54 => {
                            let address = wave_address(&mut rng);
                            fixture.write(address, rng.next_u8());
                        }
                        55..=64 => {
                            let address = wave_address(&mut rng);
                            fixture.read(address);
                        }
                        65..=69 => {
                            if rng.range(2) == 0 {
                                let address = REGISTERS[rng.range(REGISTERS.len() as u32) as usize];
                                fixture.read(address);
                            } else {
                                let address = if rng.range(2) == 0 {
                                    GB_REG_PCM12
                                } else {
                                    GB_REG_PCM34
                                };
                                fixture.read(address);
                            }
                        }
                        70..=79 => {
                            fixture.update_frame();
                        }
                        80..=93 => {
                            let cycles = 1 + rng.range(2048) as i32;
                            fixture.tick(cycles);
                        }
                        94..=96 => {
                            fixture.set_stream(
                                rng.range(4) != 0,
                                rng.range(3) != 0,
                                rng.range(3) != 0,
                            );
                        }
                        97..=98 => {
                            fixture.set_produce(rng.range(4) != 0);
                        }
                        _ => {
                            fixture.resize_buffer(1 + rng.range(128) as usize);
                        }
                    }
                    fixture.assert_state(&tag);
                }
            }
        }
    }
}

#[test]
fn frame_sequencer_matches() {
    let mut rng = Rng::new(0x0BAD_C0DE_DEAD_BEEF);
    for style in STYLES {
        for model in MODELS {
            let mut fixture = Fixture::new(style, model, 32);
            // Channel 1: sweep up, decaying envelope, length counter enabled.
            fixture.write(GB_REG_NR10, 0x11);
            fixture.write(GB_REG_NR11, 0xBC);
            fixture.write(GB_REG_NR12, 0xF3);
            fixture.write(GB_REG_NR13, 0x00);
            fixture.write(GB_REG_NR14, 0xC2);
            // Channel 2: decaying envelope, short length.
            fixture.write(GB_REG_NR21, 0xA0);
            fixture.write(GB_REG_NR22, 0xF2);
            fixture.write(GB_REG_NR23, 0x00);
            fixture.write(GB_REG_NR24, 0xC1);
            // Channel 3: wave, non-muted volume, length counter.
            for address in GB_REG_WAVE_0..=0x3F {
                fixture.write(address, address.wrapping_mul(7) ^ 0x5A);
            }
            fixture.write(GB_REG_NR30, 0x80);
            fixture.write(GB_REG_NR31, 0xE0);
            fixture.write(GB_REG_NR32, 0x00);
            fixture.write(GB_REG_NR33, 0x20);
            fixture.write(GB_REG_NR34, 0xC4);
            // Channel 4: noise with envelope and length.
            fixture.write(GB_REG_NR41, 0x20);
            fixture.write(GB_REG_NR42, 0xF1);
            fixture.write(GB_REG_NR43, 0x14);
            fixture.write(GB_REG_NR44, 0xC0);
            fixture.write(GB_REG_NR50, 0x77);
            fixture.write(GB_REG_NR51, 0xFF);
            fixture.assert_state(&format!("frame setup {style:?} model {model:#04X}"));

            for frame in 0..40 {
                fixture.tick(rng.range(400) as i32);
                fixture.update_frame();
                fixture.assert_state(&format!("frame {frame} {style:?} model {model:#04X}"));
            }
            if style != AudioStyle::Gba {
                // A GB build schedules the sample event; the GBA style never does, so its
                // output only reaches `current_samples` through the synchronous resample.
                assert!(
                    fixture
                        .host
                        .buffer
                        .iter()
                        .any(|sample| sample.left != 0 || sample.right != 0),
                    "frame sequencer produced only silence for {style:?} model {model:#04X}"
                );
            }
        }
    }
}

#[test]
fn wave_channel_matches() {
    let mut rng = Rng::new(0xC0FF_EE00_1234_5678);
    for style in STYLES {
        for model in MODELS {
            let mut fixture = Fixture::new(style, model, 64);
            for index in 0..16 {
                fixture.write(GB_REG_WAVE_0 + index, rng.next_u8());
            }
            fixture.write(GB_REG_NR30, 0x80);
            fixture.write(GB_REG_NR31, rng.next_u8());
            fixture.write(GB_REG_NR32, (rng.range(4) as u8) << 5);
            fixture.write(GB_REG_NR33, 0x40);
            fixture.write(GB_REG_NR34, 0x80 | 0x40 | 0x07);
            fixture.assert_state(&format!("wave setup {style:?} model {model:#04X}"));

            for step in 0..60 {
                match rng.range(8) {
                    0..=3 => {
                        let cycles = rng.range(6000) as i32;
                        fixture.tick(cycles);
                    }
                    4 => {
                        let address = wave_address(&mut rng);
                        fixture.read(address);
                    }
                    5 => {
                        let address = wave_address(&mut rng);
                        fixture.write(address, rng.next_u8());
                    }
                    6 => {
                        fixture.update_frame();
                    }
                    _ => {
                        fixture.write(GB_REG_NR34, 0x80 | 0x40 | (rng.next_u8() & 7));
                    }
                }
                fixture.assert_state(&format!("wave {step} {style:?} model {model:#04X}"));
            }
        }
    }
}

#[test]
fn noise_channel_matches() {
    let mut rng = Rng::new(0xFEED_FACE_CAFE_F00D);
    for style in STYLES {
        for model in MODELS {
            let mut fixture = Fixture::new(style, model, 64);
            fixture.write(GB_REG_NR41, rng.next_u8());
            fixture.write(GB_REG_NR42, 0xF1);
            fixture.write(GB_REG_NR43, 0x00);
            fixture.write(GB_REG_NR44, 0x80);
            fixture.assert_state(&format!("noise setup {style:?} model {model:#04X}"));

            for step in 0..60 {
                match rng.range(6) {
                    0..=2 => {
                        let cycles = 1 + rng.range(4000) as i32;
                        fixture.tick(cycles);
                    }
                    3 => {
                        let mut value = (rng.next_u8() & 0x0F) | ((rng.range(16) as u8) << 4);
                        if rng.range(2) == 0 {
                            value |= 0x08;
                        }
                        fixture.write(GB_REG_NR43, value);
                    }
                    4 => {
                        fixture.update_frame();
                    }
                    _ => {
                        fixture.write(GB_REG_NR44, 0x80 | (rng.next_u8() & 0x40));
                    }
                }
                fixture.assert_state(&format!("noise {step} {style:?} model {model:#04X}"));
            }
        }
    }
}

#[test]
fn envelope_zombie_matches() {
    let mut rng = Rng::new(0x5EED_0000_0000_0001);
    for style in STYLES {
        let model = 0x80;
        let mut fixture = Fixture::new(style, model, 64);
        fixture.write(GB_REG_NR12, 0xF0);
        fixture.write(GB_REG_NR14, 0x80);
        fixture.assert_state(&format!("zombie setup {style:?}"));

        for step in 0..80 {
            let address = [GB_REG_NR12, GB_REG_NR22, GB_REG_NR42][rng.range(3) as usize];
            let mut value = rng.next_u8() & 0x0F;
            if rng.range(2) == 0 {
                value |= 0x08;
            }
            if rng.range(2) == 0 {
                value |= 0xF0;
            }
            fixture.write(address, value);
            match rng.range(6) {
                0..=2 => {
                    fixture.update_frame();
                }
                3 => {
                    let trigger = [GB_REG_NR14, GB_REG_NR24, GB_REG_NR44][rng.range(3) as usize];
                    fixture.write(trigger, 0x80 | (rng.next_u8() & 0x40));
                }
                _ => {
                    fixture.tick(rng.range(2000) as i32);
                }
            }
            fixture.assert_state(&format!("zombie {step} {style:?}"));
        }
    }
}

#[test]
fn sweep_overflow_matches() {
    for style in STYLES {
        let model = 0x00;
        let mut fixture = Fixture::new(style, model, 64);
        // Fast upward sweep from a frequency that overflows quickly.
        fixture.write(GB_REG_NR10, 0x11);
        fixture.write(GB_REG_NR11, 0x80);
        fixture.write(GB_REG_NR12, 0xF0);
        fixture.write(GB_REG_NR13, 0xFF);
        fixture.write(GB_REG_NR14, 0x87);
        fixture.assert_state(&format!("sweep setup {style:?}"));

        for step in 0..40 {
            match step % 5 {
                0 => fixture.update_frame(),
                1 => fixture.update_frame(),
                2 => {
                    fixture.write(GB_REG_NR10, 0x19);
                }
                3 => {
                    fixture.write(GB_REG_NR14, 0x87);
                }
                _ => {
                    fixture.tick(1024);
                    fixture.update_frame();
                }
            }
            fixture.assert_state(&format!("sweep {step} {style:?}"));
        }
    }
}

#[test]
fn sample_event_matches() {
    let mut rng = Rng::new(0xABCD_0123_4567_89EF);
    for style in STYLES {
        if style == AudioStyle::Gba {
            continue;
        }
        let model = 0x80;
        let mut fixture = Fixture::new(style, model, 8);
        fixture.set_produce(false);
        fixture.assert_state(&format!("sample init {style:?}"));

        // Fire the event scheduled by reset, then walk across interval boundaries.
        for (index, cycles) in [0, 0, 1, 31, 32, 2047, 2048, 1, 2048, 4097]
            .into_iter()
            .enumerate()
        {
            fixture.tick(cycles);
            fixture.assert_state(&format!("sample {index} {style:?}"));
        }

        for step in 0..80 {
            match rng.range(6) {
                0..=2 => fixture.tick(rng.range(5000) as i32),
                3 => fixture.update_frame(),
                4 => {
                    let address = REGISTERS[rng.range(REGISTERS.len() as u32) as usize];
                    fixture.write(address, register_value(&mut rng, address));
                }
                _ => {
                    fixture.read(wave_address(&mut rng));
                }
            }
            fixture.assert_state(&format!("sample {step} {style:?}"));
        }
        assert!(!fixture.host.frame_calls.is_empty());
        assert!(!fixture.host.buffer_calls.is_empty());
    }
}
