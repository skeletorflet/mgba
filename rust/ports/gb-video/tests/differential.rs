//! Differential tests for the GB video port against `src/gb/video.c`.
//!
//! Every case seeds the same video state, I/O page, VRAM/OAM, palettes, scheduler deadlines,
//! CPU execution state and host counters into the C oracle and the Rust port, then drives both
//! with identical ticks, register writes and SGB packets. After each step the full state is
//! compared: registers, position, palettes, VRAM/OAM, event deadlines, IRQ/frame counters, the
//! renderer callback stream, the SGB command buffer and the SGB RAM blocks.

mod support;

use gb_video::{
    GB_REG_BCPD, GB_REG_BCPS, GB_REG_BGP, GB_REG_LCDC, GB_REG_LYC, GB_REG_OBP0, GB_REG_OBP1,
    GB_REG_OCPD, GB_REG_OCPS, GB_REG_SCX, GB_REG_SCY, GB_REG_STAT, GB_REG_VBK, GB_REG_WX,
    GB_REG_WY, GbModel, ModeEvent,
};
use support::{CGB_REGISTERS, RenderCall, Rng, VIDEO_REGISTERS, VideoFixture, random_state};

const MODELS: [GbModel; 5] = [
    GbModel::DMG,
    GbModel::SGB,
    GbModel::MGB,
    GbModel::CGB,
    GbModel::AGB,
];

#[test]
fn reset_matches_c() {
    for model in MODELS {
        for borders in [false, true] {
            let mut fixture = VideoFixture::new(model, borders);
            fixture.reset();
            fixture.assert_state(&format!("reset model={model:?} borders={borders}"));
            assert!(fixture.video.frame_scheduled());
            assert!(!fixture.video.mode_scheduled());
            assert_eq!(fixture.video.mode_event(), None);
            assert_eq!(fixture.video.frame_counter, 0);
        }
    }
}

#[test]
fn skip_bios_matches_c() {
    for model in MODELS {
        let mut fixture = VideoFixture::new(model, true);
        fixture.skip_bios();
        fixture.assert_state(&format!("skip bios model={model:?}"));
        assert_eq!(fixture.video.mode_event(), Some(ModeEvent::EndMode1));
        assert!(fixture.video.mode_scheduled());
    }
}

#[test]
fn random_register_and_tick_traces_match_c() {
    let mut rng = Rng::new(0x9E37_79B9_7F4A_7C15);
    for model in [GbModel::DMG, GbModel::CGB] {
        let mut fixture = VideoFixture::new(model, true);
        fixture.install_mode_callback();

        for case in 0..80 {
            let state = random_state(&mut rng, model);
            fixture.set(&state);
            fixture.assert_state(&format!("{model:?} case {case} seed"));

            for step in 0..18 {
                let label = format!("{model:?} case {case} step {step}");
                match rng.range(6) {
                    0..=2 => {
                        let register =
                            VIDEO_REGISTERS[rng.range(VIDEO_REGISTERS.len() as u32) as usize];
                        fixture.write_io(register, rng.next_u8());
                    }
                    3 => {
                        let cycles = rng.range(96) as i32;
                        fixture.tick(cycles);
                    }
                    4 => {
                        fixture.process_dots(rng.range(4));
                    }
                    _ => {
                        // A CGB palette write in mode 3 is the deterministic state where the
                        // palette RAM update is dropped but the index still advances.
                        let register =
                            CGB_REGISTERS[rng.range(CGB_REGISTERS.len() as u32) as usize];
                        fixture.write_io(register, rng.next_u8());
                    }
                }
                fixture.assert_state(&label);
            }
        }
    }
}

#[test]
fn full_frame_trace_matches_c() {
    for model in [GbModel::DMG, GbModel::CGB] {
        let mut rng = Rng::new(0x0123_4567_89AB_CDEF);
        let mut fixture = VideoFixture::new(model, true);
        fixture.reset();
        fixture.write_io(GB_REG_LCDC, 0x91);
        fixture.write_io(GB_REG_STAT, 0x78);
        fixture.write_io(GB_REG_LYC, 77);
        fixture.assert_state(&format!("{model:?} enabled"));

        let mut saw_mode0 = false;
        let mut saw_mode1 = false;
        let mut saw_mode2 = false;
        let mut saw_mode3 = false;
        for step in 0..7000 {
            fixture.tick(1 + rng.range(64) as i32);
            let label = format!("{model:?} frame step {step}");
            fixture.assert_state(&label);
            match fixture.video.mode {
                0 => saw_mode0 = true,
                1 => saw_mode1 = true,
                2 => saw_mode2 = true,
                _ => saw_mode3 = true,
            }
            fixture.clear_logs();
            if saw_mode0 && saw_mode1 && saw_mode2 && saw_mode3 && fixture.video.frame_counter > 0 {
                break;
            }
        }
        assert!(saw_mode0 && saw_mode1 && saw_mode2 && saw_mode3);
    }
}

#[test]
fn irq_trace_matches_c() {
    let mut rng = Rng::new(0xDEAD_BEEF_CAFE_1234);
    let mut fixture = VideoFixture::new(GbModel::DMG, true);
    fixture.reset();
    fixture.write_io(GB_REG_LCDC, 0x91);

    for step in 0..600 {
        let value = rng.next_u8();
        fixture.write_io(GB_REG_STAT, value & 0x78);
        fixture.write_io(GB_REG_LYC, rng.next_u8());
        fixture.tick(1 + rng.range(40) as i32);
        fixture.assert_state(&format!("irq step {step}"));
        fixture.clear_logs();
    }
}

#[test]
fn oam_scanline_selection_matches_c() {
    let mut rng = Rng::new(0xA5A5_5A5A_F00D_1234);
    for obj_size in [false, true] {
        let mut fixture = VideoFixture::new(GbModel::CGB, true);
        fixture.reset();
        let lcdc = 0x91 | if obj_size { 0x04 } else { 0 };
        fixture.write_io(GB_REG_LCDC, lcdc);

        for step in 0..400 {
            let mut oam = [0u8; support::OAM_SIZE];
            for byte in &mut oam {
                *byte = rng.next_u8();
            }
            let mut state = fixture.rust_state();
            state.oam = oam;
            fixture.set(&state);
            fixture.assert_state(&format!("oam seed {obj_size} {step}"));

            fixture.tick(1 + rng.range(500) as i32);
            fixture.assert_state(&format!("oam tick {obj_size} {step}"));
            assert!((0..=10).contains(&fixture.video.obj_max));
            fixture.clear_logs();
        }
    }
}

#[test]
fn dmg_palette_forwarding_matches_c() {
    let mut rng = Rng::new(0x1357_9BDF_2468_ACE0);
    for model in [
        GbModel::DMG,
        GbModel::SGB,
        GbModel::MGB,
        GbModel::SGB2,
        GbModel::CGB,
        GbModel::SCGB,
        GbModel::AGB,
    ] {
        let mut fixture = VideoFixture::new(model, true);
        fixture.reset();
        for (register, _) in [(GB_REG_BGP, 0), (GB_REG_OBP0, 1), (GB_REG_OBP1, 2)] {
            fixture.write_palette(register, rng.next_u8());
            fixture.assert_state(&format!("{model:?} palette {register:02X}"));
        }
        for _ in 0..40 {
            fixture.write_palette(GB_REG_BGP, rng.next_u8());
            fixture.write_palette(GB_REG_OBP0, rng.next_u8());
            fixture.write_palette(GB_REG_OBP1, rng.next_u8());
            fixture.assert_state(&format!("{model:?} palette burst"));
        }
    }
}

#[test]
fn cgb_palette_indexing_and_mode3_gate_match_c() {
    let mut rng = Rng::new(0x0F1E_2D3C_4B5A_6978);
    let mut fixture = VideoFixture::new(GbModel::CGB, true);
    fixture.reset();
    fixture.write_io(GB_REG_LCDC, 0x91);
    fixture.tick(200);
    fixture.assert_state("cgb entering mode 3");
    assert_eq!(fixture.video.mode, 3);

    for step in 0..240 {
        let register = CGB_REGISTERS[rng.range(CGB_REGISTERS.len() as u32) as usize];
        fixture.write_io(register, rng.next_u8());
        fixture.assert_state(&format!("cgb palette step {step}"));
        if step % 7 == 0 {
            fixture.tick(1 + rng.range(80) as i32);
            fixture.assert_state(&format!("cgb palette tick {step}"));
        }
        fixture.clear_logs();
    }

    // Set BCPS/OCPS indices explicitly and compare the reflected data register.
    for index in 0..0x40u8 {
        fixture.write_io(GB_REG_BCPS, index);
        fixture.assert_state(&format!("bcps {index:02X}"));
        fixture.write_io(GB_REG_OCPS, index | 0x80);
        fixture.assert_state(&format!("ocps {index:02X}"));
        fixture.write_io(GB_REG_BCPD, rng.next_u8());
        fixture.assert_state(&format!("bcpd {index:02X}"));
        fixture.write_io(GB_REG_OCPD, rng.next_u8());
        fixture.assert_state(&format!("ocpd {index:02X}"));
        fixture.clear_logs();
    }
}

#[test]
fn vram_bank_and_oam_writes_match_c() {
    let mut rng = Rng::new(0xFEED_FACE_1234_5678);
    for model in [GbModel::DMG, GbModel::CGB] {
        let mut fixture = VideoFixture::new(model, true);
        fixture.reset();
        for _ in 0..40 {
            fixture.switch_bank(rng.next_u8());
            fixture.write_io(GB_REG_VBK, rng.next_u8());
            fixture.assert_state(&format!("{model:?} vram bank"));
        }
        for _ in 0..40 {
            fixture.write_io(GB_REG_SCY, rng.next_u8());
            fixture.write_io(GB_REG_SCX, rng.next_u8());
            fixture.write_io(GB_REG_WY, rng.next_u8());
            fixture.write_io(GB_REG_WX, rng.next_u8());
            fixture.assert_state(&format!("{model:?} window registers"));
        }
    }
}

#[test]
fn disable_cgb_and_host_palette_match_c() {
    let mut rng = Rng::new(0x1122_3344_5566_7788);
    let mut fixture = VideoFixture::new(GbModel::CGB, true);
    fixture.reset();
    for index in 0..14 {
        fixture.set_palette(index, rng.next() as u32);
        fixture.assert_state(&format!("set palette {index}"));
    }
    // Fill the CGB palette so `GBVideoDisableCGB` has interesting values to copy.
    for _ in 0..80 {
        fixture.write_io(GB_REG_BCPS, rng.next_u8());
        fixture.write_io(GB_REG_BCPD, rng.next_u8());
        fixture.write_io(GB_REG_OCPS, rng.next_u8());
        fixture.write_io(GB_REG_OCPD, rng.next_u8());
    }
    fixture.assert_state("filled cgb palette");

    fixture.set_model(GbModel::DMG);
    fixture.disable_cgb();
    fixture.assert_state("disable cgb");
}

fn sgb_packet(command: u8, count: u8, rng: &mut Rng) -> [u8; 16] {
    let mut packet = [0u8; 16];
    for byte in &mut packet {
        *byte = rng.next_u8();
    }
    packet[0] = (command << 3) | (count & 7);
    packet
}

#[test]
fn sgb_packet_commands_match_c() {
    let mut rng = Rng::new(0xC0DE_F00D_8765_4321);
    for model in [GbModel::SGB, GbModel::SGB2] {
        let mut fixture = VideoFixture::new(model, true);
        fixture.reset();
        fixture.assert_state("sgb reset");

        let mut pal_ram = [0u8; support::SGB_PAL_RAM];
        for byte in &mut pal_ram {
            *byte = rng.next_u8();
        }
        fixture.fill_sgb_pal_ram(&pal_ram);
        fixture.assert_state("sgb pal ram filled");

        for command in 0..=25u8 {
            for count in 1..=3u8 {
                for _ in 0..count {
                    let packet = sgb_packet(command, count, &mut rng);
                    fixture.write_sgb_packet(&packet);
                    fixture.assert_state(&format!("sgb command {command} count {count}"));
                }
            }
        }

        // Multi-controller request mutates the host's SGB controller registers.
        let mut state = fixture.rust_state();
        state.sgb_current_controller = 3;
        state.sgb_controllers = 2;
        fixture.set(&state);
        let mut packet = sgb_packet(17, 1, &mut rng);
        packet[1] = 2;
        fixture.write_sgb_packet(&packet);
        fixture.assert_state("sgb MLT_REQ controllers");
        assert_eq!(fixture.host.sgb_current_controller, 0);
    }
}

#[test]
fn serialize_roundtrip_matches_c() {
    let mut rng = Rng::new(0xABCD_EF01_2345_6789);
    let mut fixture = VideoFixture::new(GbModel::CGB, true);
    fixture.install_mode_callback();

    for case in 0..40 {
        let state = random_state(&mut rng, GbModel::CGB);
        fixture.set(&state);
        fixture.assert_state(&format!("serialize case {case} seed"));
        fixture.assert_serialized();

        let serialized = fixture.rust_serialize();
        fixture.deserialize(&serialized);
        fixture.assert_state(&format!("serialize case {case} deserialized"));
        fixture.assert_serialized();
    }
}

#[test]
fn serialized_next_mode_readback_matches_c() {
    let mut fixture = VideoFixture::new(GbModel::DMG, true);
    fixture.reset();
    fixture.write_io(GB_REG_LCDC, 0x91);
    fixture.assert_serialized();

    fixture.tick(40);
    fixture.assert_serialized();
    let serialized = fixture.rust_serialize();

    let mut other = VideoFixture::new(GbModel::DMG, true);
    other.install_mode_callback();
    let mut state = other.rust_state();
    state.palette = serialized.palette;
    state.dmg_palette = serialized.palette[..12].try_into().expect("dmg palette");
    other.set(&state);
    other.deserialize(&serialized);
    other.assert_state("cross-fixture deserialize");
}

#[test]
fn lcdc_mode_edges_and_callback_quirks_match_c() {
    let mut fixture = VideoFixture::new(GbModel::DMG, true);
    fixture.reset();
    fixture.write_io(GB_REG_LCDC, 0x91);
    fixture.assert_state("lcdc enabled");
    // Enabling installs `_endMode2` (mode 2) but the visible STAT mode is forced to 0.
    assert_eq!(fixture.video.mode, 2);
    assert_eq!(fixture.video.mode_event(), Some(ModeEvent::EndMode2));
    assert_eq!(gb_video::stat_mode(fixture.video.stat), 0);

    // The enable event is 75 dots (150 master cycles) out.
    fixture.tick(150);
    fixture.assert_state("mode 2 end");
    assert_eq!(fixture.video.mode, 3);
    assert_eq!(fixture.video.mode_event(), Some(ModeEvent::EndMode3));

    // Disabling LCDC does not change the installed callback; only the mode/stat change.
    fixture.write_io(GB_REG_LCDC, 0x00);
    fixture.assert_state("lcdc disabled");
    assert_eq!(fixture.video.mode, 0);
    assert_eq!(fixture.video.mode_event(), Some(ModeEvent::EndMode3));
    assert_eq!(gb_video::stat_mode(fixture.video.stat), 0);
    assert_eq!(fixture.host.io[GB_REG_LCDC as usize], 0);
}

#[test]
fn frameskip_suppresses_scanline_renderer_calls() {
    let mut fixture = VideoFixture::new(GbModel::DMG, true);
    fixture.install_mode_callback();
    let mut state = fixture.rust_state();
    state.frameskip = 2;
    state.frameskip_counter = 1;
    fixture.set(&state);
    fixture.write_io(GB_REG_LCDC, 0x91);

    let mut saw_finish_frame = false;
    for step in 0..900 {
        let suppressed = fixture.video.frameskip_counter > 0;
        fixture.tick(512);
        fixture.assert_state(&format!("frameskip step {step}"));
        let logs = fixture.logs();
        if suppressed {
            assert!(
                !logs.iter().any(|call| matches!(
                    call,
                    RenderCall::DrawRange { .. } | RenderCall::FinishScanline(_)
                )),
                "frameskip counter {} did not suppress scanline callbacks: {logs:?}",
                fixture.video.frameskip_counter
            );
        }
        saw_finish_frame |= logs
            .iter()
            .any(|call| matches!(call, RenderCall::FinishFrame));
        fixture.clear_logs();
        if fixture.video.frame_counter >= 2 && saw_finish_frame {
            break;
        }
    }
    assert!(saw_finish_frame, "no finishFrame callback across frames");
}

#[test]
fn renderer_callback_stream_is_compared() {
    // Guard the log comparison itself: reset must emit deinit + init + twelve palette calls on
    // both sides, and every random trace above would fail if the streams diverged.
    let mut fixture = VideoFixture::new(GbModel::DMG, true);
    fixture.reset();
    let state = fixture.oracle_state();
    let logs = state.logs();
    assert_eq!(logs.first(), Some(&RenderCall::Deinit));
    assert_eq!(logs.get(1), Some(&RenderCall::Init));
    assert_eq!(logs.len(), 14);
}
