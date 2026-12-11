//! Differential tests for the GB machine port against `src/gb/gb.c`.

mod support;

use gb_machine::{CoreCallbacks, GbMachine, GbModel, MemoryFile, model_to_name, name_to_model};
use support::{Oracle, OracleState, rust_state, test_rom};

const MODEL_DMG: u32 = 0x00;
const MODEL_SGB: u32 = 0x20;
const MODEL_MGB: u32 = 0x40;
const MODEL_SGB2: u32 = 0x60;
const MODEL_CGB: u32 = 0x80;
const MODEL_SCGB: u32 = 0xA0;
const MODEL_AGB: u32 = 0xC0;

fn callbacks() -> CoreCallbacks {
    CoreCallbacks {
        video_frame_started: true,
        video_frame_ended: true,
        keys_read: true,
        savedata_updated: true,
        sleep: true,
        shutdown: true,
        ..CoreCallbacks::default()
    }
}

fn machine_with(rom: &[u8], model: u32) -> GbMachine {
    let machine = GbMachine::new();
    {
        let mut system = machine.system.borrow_mut();
        system.model = GbModel(model as u8);
        assert!(system.load_rom(Box::new(MemoryFile::new(rom))));
        system.core_callbacks.push(callbacks());
    }
    machine
}

fn compare(label: &str, c: &OracleState, r: &OracleState) {
    assert_eq!(c, r, "{label} state differs");
}

#[test]
fn model_names_round_trip() {
    for (model, name) in [
        (GbModel::DMG, "DMG"),
        (GbModel::SGB, "SGB"),
        (GbModel::MGB, "MGB"),
        (GbModel::SGB2, "SGB2"),
        (GbModel::CGB, "CGB"),
        (GbModel::AGB, "AGB"),
        (GbModel::SCGB, "SCGB"),
    ] {
        assert_eq!(model_to_name(model), Some(name));
        assert_eq!(name_to_model(name), model);
    }
    assert_eq!(name_to_model("gbc"), GbModel::CGB);
    assert_eq!(name_to_model("nope"), GbModel::AUTODETECT);
}

#[test]
fn construction_and_reset_match_all_models() {
    let cases = [
        (MODEL_DMG, 0x00, 0x00, 0x00),
        (MODEL_MGB, 0x00, 0x00, 0x00),
        (MODEL_SGB, 0x00, 0x03, 0x33),
        (MODEL_SGB2, 0x00, 0x03, 0x33),
        (MODEL_CGB, 0x80, 0x00, 0x00),
        (MODEL_AGB, 0xC0, 0x00, 0x00),
        (MODEL_SCGB, 0xC0, 0x03, 0x33),
    ];
    for (model, cgb, sgb, licensee) in cases {
        let rom = test_rom(cgb, sgb, licensee);
        let mut oracle = Oracle::new(model);
        assert!(oracle.load_rom(&rom));
        oracle.reset();

        let mut machine = machine_with(&rom, model);
        machine.reset();

        compare(
            &format!("reset model {model:02X}"),
            &oracle.state(),
            &rust_state(&machine),
        );
    }
}

#[test]
fn autodetect_from_cartridge_header_matches() {
    for (cgb, sgb, licensee, expected) in [
        (0x00, 0x00, 0x00, MODEL_DMG),
        (0x80, 0x00, 0x00, MODEL_CGB),
        (0xC0, 0x00, 0x00, MODEL_CGB),
        (0x00, 0x03, 0x33, MODEL_SGB),
    ] {
        let rom = test_rom(cgb, sgb, licensee);
        let mut oracle = Oracle::new(0xFF);
        assert!(oracle.load_rom(&rom));
        oracle.reset();

        let mut machine = machine_with(&rom, 0xFF);
        machine.reset();

        let state = oracle.state();
        assert_eq!(state.model, expected);
        compare("autodetect", &state, &rust_state(&machine));
    }
}

#[test]
fn run_frames_match_with_deterministic_input() {
    for model in [MODEL_DMG, MODEL_CGB] {
        let rom = test_rom(if model == MODEL_CGB { 0x80 } else { 0x00 }, 0x00, 0x00);
        let mut oracle = Oracle::new(model);
        assert!(oracle.load_rom(&rom));
        oracle.reset();
        let mut machine = machine_with(&rom, model);
        machine.reset();

        for frame in 0..12u32 {
            let keys = [0xFF, 0xF7, 0xDF, 0xFE, 0xBF, 0xFD][frame as usize % 6];
            oracle.set_keys(keys);
            machine.set_keys(keys);
            oracle.run_frame();
            machine.run_frame();
            compare(
                &format!("model {model:02X} frame {frame}"),
                &oracle.state(),
                &rust_state(&machine),
            );
            assert_eq!(oracle.frame_counter(), machine.frame_counter());
        }

        let counters = oracle.counters();
        let system = machine.system();
        assert_eq!(counters[0], system.video_frame_started_count);
        assert_eq!(counters[1], system.video_frame_ended_count);
        assert_eq!(counters[2], system.post_frame_count);
        assert_eq!(counters[3], system.keys_read_count);
    }
}

#[test]
fn interrupt_and_event_trace_matches() {
    let rom = test_rom(0x00, 0x00, 0x00);
    let mut oracle = Oracle::new(MODEL_DMG);
    assert!(oracle.load_rom(&rom));
    oracle.reset();
    let mut machine = machine_with(&rom, MODEL_DMG);
    machine.reset();

    for _ in 0..4 {
        oracle.run_frame();
        machine.run_frame();
    }
    // Compare after every single step across a frame boundary: this observes IRQ entry,
    // timer reloads and the video mode events.
    let start = oracle.current_time();
    while oracle.current_time() - start < 20_000 {
        oracle.step();
        machine.step();
        assert_eq!(
            oracle.state(),
            rust_state(&machine),
            "step at time {}",
            oracle.current_time()
        );
    }
}

#[test]
fn bios_boot_path_matches() {
    let rom = test_rom(0x00, 0x00, 0x00);
    let bios = bios_with_crc(0x59C8_598E);
    let mut oracle = Oracle::new(0xFF);
    assert!(oracle.load_rom(&rom));
    assert!(oracle.load_bios(&bios));
    oracle.reset();

    let mut machine = machine_with(&rom, 0xFF);
    {
        let mut system = machine.system.borrow_mut();
        system.load_bios(Box::new(MemoryFile::new(&bios)));
    }
    machine.reset();

    let state = oracle.state();
    assert_eq!(state.model, MODEL_DMG);
    assert_eq!(state.pc, 0);
    compare("bios reset", &state, &rust_state(&machine));

    for frame in 0..3 {
        oracle.run_frame();
        machine.run_frame();
        compare(
            &format!("bios frame {frame}"),
            &oracle.state(),
            &rust_state(&machine),
        );
    }
}

#[test]
fn state_round_trip_is_bit_identical() {
    let rom = test_rom(0x80, 0x00, 0x00);
    let mut machine = machine_with(&rom, MODEL_CGB);
    machine.reset();
    machine.set_keys(0xF7);
    for _ in 0..3 {
        machine.run_frame();
    }
    let saved = machine.save_state();
    let before = rust_state(&machine);

    for _ in 0..2 {
        machine.run_frame();
    }
    let after = rust_state(&machine);
    assert_ne!(before, after, "the machine must have advanced");

    machine.load_state(&saved).expect("state loads");
    assert_eq!(before, rust_state(&machine), "state must restore exactly");

    // The restored machine resumes deterministically.
    let mut control = machine_with(&rom, MODEL_CGB);
    control.reset();
    control.set_keys(0xF7);
    for _ in 0..3 {
        control.run_frame();
    }
    control.load_state(&saved).expect("state loads");
    for _ in 0..2 {
        machine.run_frame();
        control.run_frame();
    }
    assert_eq!(rust_state(&machine), rust_state(&control));
}

#[test]
fn savedata_mask_round_trip() {
    let mut rom = test_rom(0x00, 0x00, 0x00);
    rom[0x147] = 0x03; // MBC1 + RAM + battery
    rom[0x149] = 0x02; // 8 KiB
    let mut machine = machine_with(&rom, MODEL_DMG);
    machine.reset();
    {
        let mut system = machine.system_mut();
        assert_eq!(system.sram_size, 0x2000);
        system.load_save(Box::new(MemoryFile::new(&[0xAA; 0x2000])));
        assert_eq!(system.sram[0], 0xAA);
        system.savedata_mask(Box::new(MemoryFile::new(&[0x55; 0x2000])), true);
        assert!(system.sram_masked);
        assert_eq!(system.sram[0], 0x55);
        system.savedata_unmask();
        assert!(!system.sram_masked);
        assert!(system.sram_real_file.is_some());
    }
}

/// Builds a 256-byte BIOS image whose CRC32 is `target`.
fn bios_with_crc(target: u32) -> Vec<u8> {
    let mut bios = vec![0u8; 256];
    let prefix_crc = crc32_internal(&bios[..252]);
    let mut zero_state = prefix_crc;
    for _ in 0..4 {
        zero_state = crc32_byte(zero_state, 0);
    }
    let base = crc32_final(zero_state);
    // Build the linear map from the four suffix bytes to the final CRC.
    let mut columns = [0u32; 32];
    for bit in 0..32 {
        let mut suffix = [0u8; 4];
        suffix[bit / 8] = 1 << (bit % 8);
        let mut state = prefix_crc;
        for &byte in &suffix {
            state = crc32_byte(state, byte);
        }
        columns[bit] = crc32_final(state) ^ base;
    }
    let target_delta = target ^ base;
    let mut matrix = [[0u32; 32]; 32];
    for (bit, &column) in columns.iter().enumerate() {
        for (row, entries) in matrix.iter_mut().enumerate() {
            entries[bit] = (column >> row) & 1;
        }
    }
    let mut rhs = [0u32; 32];
    for (row, value) in rhs.iter_mut().enumerate() {
        *value = (target_delta >> row) & 1;
    }
    let solution = solve_gf2(matrix, rhs);
    for bit in 0..32 {
        if solution[bit] != 0 {
            bios[252 + bit / 8] |= 1 << (bit % 8);
        }
    }
    assert_eq!(crc32_public(&bios), target);
    bios
}

fn solve_gf2(mut matrix: [[u32; 32]; 32], mut rhs: [u32; 32]) -> [u32; 32] {
    let mut pivot_row = 0;
    let mut pivot_column = [usize::MAX; 32];
    for column in 0..32 {
        let Some(row) = (pivot_row..32).find(|&row| matrix[row][column] != 0) else {
            continue;
        };
        matrix.swap(pivot_row, row);
        rhs.swap(pivot_row, row);
        for other in 0..32 {
            if other != pivot_row && matrix[other][column] != 0 {
                for c in 0..32 {
                    matrix[other][c] ^= matrix[pivot_row][c];
                }
                rhs[other] ^= rhs[pivot_row];
            }
        }
        pivot_column[column] = pivot_row;
        pivot_row += 1;
    }
    let mut solution = [0u32; 32];
    for column in 0..32 {
        if pivot_column[column] != usize::MAX {
            solution[column] = rhs[pivot_column[column]];
        }
    }
    solution
}

const CRC_TABLE: [u32; 256] = build_crc_table();

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

fn crc32_byte(state: u32, byte: u8) -> u32 {
    CRC_TABLE[((state ^ u32::from(byte)) & 0xFF) as usize] ^ (state >> 8)
}

fn crc32_internal(data: &[u8]) -> u32 {
    let mut state = 0xFFFF_FFFFu32;
    for &byte in data {
        state = crc32_byte(state, byte);
    }
    state
}

fn crc32_final(state: u32) -> u32 {
    !state
}

fn crc32_public(data: &[u8]) -> u32 {
    crc32_final(crc32_internal(data))
}

#[test]
fn crc_helper_matches_known_vector() {
    assert_eq!(crc32_public(b"123456789"), 0xCBF4_3926);
    assert_eq!(crc32_public(b""), 0);
}
