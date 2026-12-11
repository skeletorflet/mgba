//! Differential tests for the GBA BIOS port.
//!
//! Each case runs the unmodified `src/gba/bios.c` (through `tests/support/oracle.c`) and the Rust
//! port from the same CPU/memory state, then compares the full CPU register file (including
//! banked registers, SPSR, prefetch, active region state and cycle counters), the IO file, the
//! video/audio buffers, the renderer calls, the logs and every byte of the memory image.

mod support;

use std::collections::HashMap;

use gba_bios::{AccessSource, Bios, LogLevel, checksum, trunc_f32_i16, trunc_f32_i32};
use support::host::{
    BIOS_OFF, BIOS_SIZE, EWRAM_OFF, EWRAM_SIZE, Host, IMAGE_SIZE, IWRAM_OFF, IWRAM_SIZE, OAM_OFF,
    OAM_SIZE, Oracle, OracleState, PALETTE_OFF, PALETTE_SIZE, ROM_OFF, ROM_SIZE, VRAM_OFF,
    VRAM_SIZE, c_cosf, c_exp2f, c_float_to_i16, c_float_to_i32, c_sinf,
};

const MODE_SYSTEM: u8 = 0x1F;
const MODE_SUPERVISOR: u8 = 0x13;

const EWRAM_BASE: u32 = 0x0200_0000;
const IWRAM_BASE: u32 = 0x0300_0000;
const VRAM_BASE: u32 = 0x0600_0000;
const ROM_BASE: u32 = 0x0800_0000;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn range(&mut self, max: u32) -> u32 {
        if max == 0 { 0 } else { self.next() % max }
    }

    fn boolean(&mut self) -> bool {
        self.next() & 1 != 0
    }

    fn fill(&mut self, bytes: &mut [u8]) {
        for byte in bytes {
            *byte = self.next() as u8;
        }
    }
}

fn base_state() -> OracleState {
    let mut state = OracleState::default();
    state.gprs[13] = 0x0300_7F00;
    state.gprs[14] = 0x0800_0000;
    state.gprs[15] = 0x0800_0000;
    state.privilege_mode = MODE_SUPERVISOR as i32;
    state.cpsr = MODE_SYSTEM as u32;
    state.banked_regs[0][0] = 0x0300_7F00;
    state.banked_regs[3][0] = 0x0300_7FE0;
    state.banked_regs[2][0] = 0x0300_7FA0;
    state.banked_regs[0][1] = 0x0800_0000;
    state.banked_regs[3][1] = 0x0800_0000;
    state.active_mask = 0x3FFC;
    state.memory_active_region = 0;
    state.access_source = AccessSource::Program as i32;
    state
}

fn random_state(rng: &mut Rng) -> OracleState {
    let mut state = base_state();
    for value in &mut state.gprs {
        *value = rng.next();
    }
    state.gprs[13] = 0x0300_7000 + rng.range(0xF00);
    state.gprs[2] &= 7;
    state.cpsr = rng.next();
    state.spsr = rng.next();
    state.execution_mode = (rng.next() & 1) as i32;
    let modes = [0x10u8, 0x11, 0x12, 0x13, 0x17, 0x1B, 0x1F, 0x00, 0x05];
    state.privilege_mode = modes[rng.range(modes.len() as u32) as usize] as i32;
    for bank in 0..6 {
        state.banked_regs[bank][0] = (0x0300_7000 + rng.range(0xF00)) as i32;
        for slot in &mut state.banked_regs[bank][1..] {
            *slot = rng.next() as i32;
        }
        state.banked_spsrs[bank] = rng.next() as i32;
    }
    state.prefetch = [rng.next(), rng.next()];
    state.active_mask = rng.next();
    state.memory_active_region = rng.range(17) as i32 - 1;
    state.access_source = rng.range(6) as i32;
    state.active_seq32 = rng.range(8);
    state.active_seq16 = rng.range(8);
    state.active_nonseq32 = rng.range(8);
    state.active_nonseq16 = rng.range(8);
    state.bios_stall = rng.range(128);
    state.bios_prefetch = rng.next();
    state.full_bios = 0;
    state.vba_bug_compat = rng.boolean() as i32;
    state.cycles = rng.next() as i32;
    state.halted = 0;
    for value in &mut state.io {
        *value = rng.next() as u16;
    }
    state
}

fn compare_states(expected: &OracleState, actual: &OracleState, context: &str) {
    macro_rules! field {
        ($name:ident) => {
            assert_eq!(
                expected.$name,
                actual.$name,
                "{}: field {} differs",
                context,
                stringify!($name)
            );
        };
    }
    field!(gprs);
    field!(cpsr);
    field!(spsr);
    field!(execution_mode);
    field!(privilege_mode);
    field!(halted);
    field!(cycles);
    field!(next_event);
    field!(banked_regs);
    field!(banked_spsrs);
    field!(prefetch);
    field!(active_mask);
    field!(memory_active_region);
    field!(access_source);
    field!(active_seq32);
    field!(active_seq16);
    field!(active_nonseq32);
    field!(active_nonseq16);
    field!(bios_stall);
    field!(bios_prefetch);
    field!(full_bios);
    field!(vba_bug_compat);
    field!(io);
    field!(raise_swi_count);
    field!(stop_count);
    field!(print_flush_count);
    field!(read_cpsr_count);
    field!(video_reset_count);
    field!(video_register_count);
    field!(video_register_address);
    field!(video_register_value);
    field!(log_count);
    field!(log_levels);
}

fn compare_images(expected: &[u8], actual: &[u8], context: &str) {
    assert_eq!(expected.len(), actual.len(), "{context}: image length");
    if expected != actual {
        let index = expected
            .iter()
            .zip(actual)
            .position(|(a, b)| a != b)
            .unwrap();
        panic!(
            "{context}: image differs at 0x{index:06X} (C: 0x{:02X}, Rust: 0x{:02X})",
            expected[index], actual[index]
        );
    }
}

struct Fixture {
    oracle: Oracle,
}

impl Fixture {
    fn new() -> Self {
        Self {
            oracle: Oracle::new(),
        }
    }

    /// Runs both implementations and compares every observable piece of state.
    fn check(&mut self, state: &OracleState, image: &[u8], immediate: i32) {
        self.oracle.set(state, image);
        self.oracle.swi16(immediate);
        let expected_state = self.oracle.state();
        let expected_image = self.oracle.image();

        let mut host = Host::new(*state, image.to_vec());
        host.run_swi16(immediate);

        let context = format!("SWI {immediate:02X}");
        compare_states(&expected_state, &host.state, &context);
        compare_images(&expected_image, &host.image, &context);
    }

    fn check32(&mut self, state: &OracleState, image: &[u8], immediate: i32) {
        self.oracle.set(state, image);
        self.oracle.swi32(immediate);
        let expected_state = self.oracle.state();
        let expected_image = self.oracle.image();

        let mut host = Host::new(*state, image.to_vec());
        host.run_swi32(immediate);

        let context = format!("SWI32 {immediate:08X}");
        compare_states(&expected_state, &host.state, &context);
        compare_images(&expected_image, &host.image, &context);
    }
}

fn zero_image() -> Vec<u8> {
    vec![0u8; IMAGE_SIZE]
}

fn random_image(rng: &mut Rng) -> Vec<u8> {
    let mut image = zero_image();
    rng.fill(&mut image);
    image
}

fn region_of(address: u32) -> Option<(usize, usize)> {
    match address >> 24 {
        0 => Some((BIOS_OFF, BIOS_SIZE)),
        2 => Some((EWRAM_OFF, EWRAM_SIZE)),
        3 => Some((IWRAM_OFF, IWRAM_SIZE)),
        5 => Some((PALETTE_OFF, PALETTE_SIZE)),
        6 => Some((VRAM_OFF, VRAM_SIZE)),
        7 => Some((OAM_OFF, OAM_SIZE)),
        8..=13 => Some((ROM_OFF, ROM_SIZE)),
        _ => None,
    }
}

fn poke(image: &mut [u8], address: u32, bytes: &[u8]) {
    let (base, size) = region_of(address).expect("test address outside the flat image");
    let start = (address as usize) & (size - 1);
    for (index, &byte) in bytes.iter().enumerate() {
        image[base + ((start + index) & (size - 1))] = byte;
    }
}

fn poke16(image: &mut [u8], address: u32, value: u16) {
    poke(image, address, &value.to_le_bytes());
}

fn poke32(image: &mut [u8], address: u32, value: u32) {
    poke(image, address, &value.to_le_bytes());
}

#[test]
fn state_layout_matches_oracle() {
    // Constructing an Oracle asserts the struct and image sizes.
    let _ = Oracle::new();
    assert_eq!(IMAGE_SIZE, 0xA4820);
}

#[test]
fn software_interrupt_dispatch_matches() {
    let mut fixture = Fixture::new();
    let mut immediates: Vec<i32> = (0x00..=0x2A).collect();
    immediates.extend([0x30, 0xD4, 0xF0, 0xFA, 0xFF]);
    for seed in 0..6u64 {
        let mut rng = Rng::new(seed);
        for &immediate in &immediates {
            for full_bios in [0i32, 1] {
                for vba in [0i32, 1] {
                    let mut state = random_state(&mut rng);
                    state.full_bios = full_bios;
                    state.vba_bug_compat = vba;
                    if immediate == 0x1F {
                        state.gprs[1] &= 0xFF;
                        state.gprs[2] &= 0xFF;
                    }
                    // A zero image keeps undefined decompression headers inert.
                    fixture.check(&state, &zero_image(), immediate);
                }
            }
        }
    }
}

#[test]
fn full_bios_image_always_raises_swi() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x1234);
    for immediate in 0x00..=0x2A {
        let mut state = random_state(&mut rng);
        state.full_bios = 1;
        fixture.check(&state, &zero_image(), immediate);
    }
    let state = random_state(&mut rng);
    fixture.check(&state, &zero_image(), 0xF0);
    fixture.check(&state, &zero_image(), 0xFA);
}

#[test]
fn swi32_uses_the_high_halfword() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(0x4321);
    for immediate in [
        0x00, 0x01, 0x06, 0x0B, 0x11, 0x13, 0x16, 0x1F, 0xD4, 0xF0, 0xFA,
    ] {
        let mut state = random_state(&mut rng);
        state.full_bios = 0;
        state.vba_bug_compat = 1;
        let word = (immediate << 16) | 0x1234;
        fixture.check32(&state, &zero_image(), word);
    }
}

#[test]
fn division_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(7);
    let mut pairs = vec![
        (7, 2),
        (-7, 2),
        (7, -2),
        (-7, -2),
        (0, 1),
        (1, 0),
        (0, 0),
        (-1, 0),
        (1, 0),
        (i32::MIN, -1),
        (i32::MIN, 1),
        (i32::MAX, -1),
        (i32::MAX, 2),
        (i32::MIN, 2),
        (123456789, 1000),
    ];
    for _ in 0..300 {
        let num = rng.next() as i32;
        let mut denom = rng.next() as i32;
        if rng.boolean() {
            denom = (rng.range(17) as i32) - 8;
        }
        pairs.push((num, denom));
    }
    for &(num, denom) in &pairs {
        for swi in [0x06, 0x07] {
            let mut state = base_state();
            state.gprs[0] = num as u32;
            state.gprs[1] = denom as u32;
            state.bios_stall = 0;
            fixture.check(&state, &zero_image(), swi);
        }
    }
}

#[test]
fn division_results_and_stalls() {
    let mut host = Host::new(base_state(), zero_image());
    host.state.gprs[0] = 7;
    host.state.gprs[1] = 2;
    host.run_swi16(0x06);
    assert_eq!(host.state.gprs[0], 3);
    assert_eq!(host.state.gprs[1], 1);
    assert_eq!(host.state.gprs[3], 3);
    // 4 prologue + 13 loops + 7 epilogue, minus the 18 cycles taken before the SWI is raised.
    assert_eq!(host.state.bios_stall, 4);

    let mut host = Host::new(base_state(), zero_image());
    host.state.gprs[0] = 0x8000_0000;
    host.state.gprs[1] = u32::MAX;
    host.run_swi16(0x06);
    assert_eq!(host.state.gprs[0], 0x8000_0000);
    assert_eq!(host.state.gprs[1], 0);
    assert_eq!(host.state.gprs[3], 0x8000_0000);
}

#[test]
fn square_root_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(11);
    let mut values = vec![0u32, 1, 2, 3, 4, 15, 16, 17, 0xFFFF, 0x1_0000, u32::MAX];
    for n in 0..=(u32::from(u16::MAX)) {
        values.push(n * n);
        values.push(n * n + 1);
        if n > 0 {
            values.push(n * n - 1);
        }
        if values.len() > 4000 {
            break;
        }
    }
    for _ in 0..200 {
        values.push(rng.next());
    }
    for &value in &values {
        let mut state = base_state();
        state.gprs[0] = value;
        fixture.check(&state, &zero_image(), 0x08);
    }
}

#[test]
fn square_root_results() {
    for (input, expected) in [
        (0u32, 0u32),
        (1, 1),
        (3, 1),
        (4, 2),
        (0xFFFF, 0xFF),
        (u32::MAX, 0xFFFF),
    ] {
        let mut host = Host::new(base_state(), zero_image());
        host.state.gprs[0] = input;
        host.run_swi16(0x08);
        assert_eq!(host.state.gprs[0], expected, "sqrt({input})");
    }
}

#[test]
fn arc_tangent_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(13);
    let mut values = vec![
        0i32,
        1,
        -1,
        2,
        -2,
        0x1000,
        -0x1000,
        i32::MAX,
        i32::MIN,
        0x7FFF,
        -0x8000,
    ];
    for _ in 0..300 {
        values.push(rng.next() as i32);
    }
    for &value in &values {
        for swi in [0x09, 0x0A] {
            let mut state = base_state();
            state.gprs[0] = value as u32;
            state.gprs[1] = rng.next();
            fixture.check(&state, &zero_image(), swi);
        }
    }
}

#[test]
fn arc_tangent2_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(17);
    let mut pairs = vec![
        (0i32, 0i32),
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
        (i32::MAX, i32::MAX),
        (i32::MIN, i32::MIN),
        (i32::MAX, 1),
        (1, i32::MAX),
        (-0x8000, 0x8000),
    ];
    for _ in 0..400 {
        pairs.push((rng.next() as i32, rng.next() as i32));
    }
    for &(x, y) in &pairs {
        let mut state = base_state();
        state.gprs[0] = x as u32;
        state.gprs[1] = y as u32;
        fixture.check(&state, &zero_image(), 0x0A);
    }
}

#[test]
fn get_bios_checksum_constant() {
    let mut host = Host::new(base_state(), zero_image());
    host.run_swi16(0x0D);
    assert_eq!(host.state.gprs[0], 0xBAAE_187F);
    assert_eq!(host.state.gprs[1], 1);
    assert_eq!(host.state.gprs[3], 0x4000);
    assert_eq!(host.state.bios_prefetch, 0xE3A0_2004);
}

#[test]
fn bios_checksum_matches() {
    let mut rng = Rng::new(19);
    for size in [0usize, 4, 0x100, 0x3FFC, 0x4000] {
        let mut image = zero_image();
        rng.fill(&mut image[BIOS_OFF..BIOS_OFF + BIOS_SIZE]);
        let memory: Vec<u32> = image[BIOS_OFF..BIOS_OFF + BIOS_SIZE]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|chunk| u32::from_le_bytes(*chunk))
            .collect();
        let mut oracle = Oracle::new();
        oracle.set(&base_state(), &image);
        assert_eq!(
            checksum(&memory, size),
            oracle.checksum(size),
            "size {size:#X}"
        );
    }
}

#[test]
fn float_conversions_match_the_c_compiler() {
    let mut rng = Rng::new(23);
    let mut values = vec![
        0.0f32,
        -0.0,
        0.5,
        -0.5,
        1.5,
        -1.5,
        32767.5,
        -32768.5,
        32768.0,
        -32768.0,
        2_147_483_647.0,
        2_147_483_648.0,
        -2_147_483_648.0,
        -2_147_483_649.0,
        4_294_967_295.0,
        4_294_967_296.0,
        1e30,
        -1e30,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
    ];
    for _ in 0..400 {
        values.push(f32::from_bits(rng.next()));
    }
    for value in values {
        assert_eq!(
            trunc_f32_i32(value),
            c_float_to_i32(value),
            "f32 -> i32 for {value:?}"
        );
        assert_eq!(
            trunc_f32_i16(value),
            c_float_to_i16(value),
            "f32 -> i16 for {value:?}"
        );
    }
}

#[test]
fn libm_matches_the_c_runtime() {
    let mut rng = Rng::new(29);
    let mut values: Vec<f32> = vec![0.0, -0.0, 1.0, -1.0, std::f32::consts::PI, 200.0, -200.0];
    for _ in 0..500 {
        values.push((rng.next() as i32) as f32 / 65536.0);
        values.push(f32::from_bits(rng.next()));
    }
    for value in values {
        assert_eq!(
            value.exp2().to_bits(),
            c_exp2f(value).to_bits(),
            "exp2({value})"
        );
        assert_eq!(
            value.sin().to_bits(),
            c_sinf(value).to_bits(),
            "sin({value})"
        );
        assert_eq!(
            value.cos().to_bits(),
            c_cosf(value).to_bits(),
            "cos({value})"
        );
    }
}

fn affine_source(rng: &mut Rng, count: u32, image: &mut [u8], base: u32, entry: usize) {
    for i in 0..count {
        let offset = base + i * entry as u32;
        match entry {
            20 => {
                poke32(image, offset, rng.next());
                poke32(image, offset + 4, rng.next());
                poke16(image, offset + 8, rng.next() as u16);
                poke16(image, offset + 10, rng.next() as u16);
                poke16(image, offset + 12, rng.next() as u16);
                poke16(image, offset + 14, rng.next() as u16);
                poke16(image, offset + 16, rng.next() as u16);
            }
            8 => {
                poke16(image, offset, rng.next() as u16);
                poke16(image, offset + 2, rng.next() as u16);
                poke16(image, offset + 4, rng.next() as u16);
                poke16(image, offset + 6, rng.next() as u16);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn bg_affine_set_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(31);
    let source = EWRAM_BASE + 0x100;
    let dest = EWRAM_BASE + 0x1000;
    for count in 0..=6u32 {
        for &scale in &[0x0100u16, 0x7FFF, 0x8000, 0, 0x00FF] {
            let mut image = zero_image();
            for i in 0..count {
                let offset = source + i * 20;
                let ox = (rng.next() as i32) & 0x000F_FFFF;
                let oy = (rng.next() as i32) & 0x000F_FFFF;
                poke32(&mut image, offset, ox as u32);
                poke32(&mut image, offset + 4, oy as u32);
                poke16(&mut image, offset + 8, rng.next() as u16);
                poke16(&mut image, offset + 10, rng.next() as u16);
                poke16(&mut image, offset + 12, scale);
                poke16(&mut image, offset + 14, scale);
                poke16(&mut image, offset + 16, rng.next() as u16);
            }
            let mut state = base_state();
            state.gprs[0] = source;
            state.gprs[1] = dest;
            state.gprs[2] = count;
            state.access_source = AccessSource::Dma as i32;
            fixture.check(&state, &image, 0x0E);
        }
    }
}

#[test]
fn bg_affine_set_random_matrices() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(37);
    for _ in 0..80 {
        let count = rng.range(7);
        let source = EWRAM_BASE + rng.range(0x1000);
        let dest = EWRAM_BASE + 0x1_0000 + rng.range(0x1000);
        let mut image = zero_image();
        affine_source(&mut rng, count, &mut image, source, 20);
        let mut state = base_state();
        state.gprs[0] = source;
        state.gprs[1] = dest;
        state.gprs[2] = count;
        fixture.check(&state, &image, 0x0E);
    }
}

#[test]
fn obj_affine_set_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(41);
    let source = ROM_BASE + 0x100;
    let dest = EWRAM_BASE + 0x2000;
    for count in 0..=6u32 {
        for &diff in &[2u32, 8, 0x20, 0x40, 0, 1, u32::MAX - 1] {
            let mut image = zero_image();
            affine_source(&mut rng, count, &mut image, source, 8);
            let mut state = base_state();
            state.gprs[0] = source;
            state.gprs[1] = dest;
            state.gprs[2] = count;
            state.gprs[3] = diff;
            state.access_source = AccessSource::System as i32;
            fixture.check(&state, &image, 0x0F);
        }
    }
}

#[test]
fn midi_key_2_freq_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(43);
    for _ in 0..200 {
        let address = rng.range(0x3FF0);
        let mut image = zero_image();
        let key = rng.next();
        poke32(&mut image, address + 4, key);
        let mut state = base_state();
        state.gprs[0] = address;
        state.gprs[1] = rng.range(256);
        state.gprs[2] = rng.range(256);
        state.memory_active_region = rng.range(17) as i32 - 1;
        fixture.check(&state, &image, 0x1F);
    }
}

#[test]
fn midi_key_2_freq_known_values() {
    let mut image = zero_image();
    poke32(&mut image, 0x104, 0x1234_5678);
    let mut host = Host::new(base_state(), image);
    host.state.gprs[0] = 0x100;
    host.state.gprs[1] = 0;
    host.state.gprs[2] = 0;
    host.run_swi16(0x1F);
    let expected = 0x1234_5678u32 as f32 / 15.0f32.exp2();
    assert_eq!(host.state.gprs[0], expected as u32);
}

#[test]
fn bit_unpack_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(47);
    let info = EWRAM_BASE + 0x40;
    let source = ROM_BASE + 0x1000;
    let dest = EWRAM_BASE + 0x8000;
    let source_widths = [1u32, 2, 4, 8, 0, 3, 5, 16];
    let dest_widths = [1u32, 2, 4, 8, 16, 32, 0, 3, 6];
    let biases = [0u32, 0x8000_0000, 0x7FFF_FFFF, 0x8000_0001, 0x0000_0100];
    for &source_width in &source_widths {
        for &dest_width in &dest_widths {
            for &bias in &biases {
                let length = rng.range(65) as u16;
                let mut image = zero_image();
                let mut payload = vec![0u8; length as usize + 8];
                rng.fill(&mut payload);
                poke(&mut image, source, &payload);
                poke16(&mut image, info, length);
                poke(
                    &mut image,
                    info + 2,
                    &[source_width as u8, dest_width as u8],
                );
                poke32(&mut image, info + 4, bias);
                let mut state = base_state();
                state.gprs[0] = source;
                state.gprs[1] = dest;
                state.gprs[2] = info;
                fixture.check(&state, &image, 0x10);
            }
        }
    }
}

#[test]
fn bit_unpack_into_vram_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(53);
    let info = EWRAM_BASE + 0x20;
    let source = EWRAM_BASE + 0x200;
    for &dest in &[VRAM_BASE, VRAM_BASE + 0x8000, IWRAM_BASE + 0x100] {
        let mut image = zero_image();
        let length = 64u16;
        let mut payload = vec![0u8; length as usize + 4];
        rng.fill(&mut payload);
        poke(&mut image, source, &payload);
        poke16(&mut image, info, length);
        poke(&mut image, info + 2, &[4, 8]);
        poke32(&mut image, info + 4, 0);
        let mut state = base_state();
        state.gprs[0] = source;
        state.gprs[1] = dest;
        state.gprs[2] = info;
        fixture.check(&state, &image, 0x10);
    }
}

#[test]
fn bit_unpack_bad_source_region() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(59);
    for &source in &[0u32, 0x0100_0000, 0x01FF_FFFF] {
        let mut state = random_state(&mut rng);
        state.gprs[0] = source;
        state.gprs[1] = EWRAM_BASE;
        fixture.check(&state, &zero_image(), 0x10);
    }
}

/* ------------------------------------------------------------------------- */
/* LZ77                                                                       */

enum Token {
    Literal(u8),
    Reference(u8, u16),
}

fn lz77_compress(data: &[u8]) -> Vec<u8> {
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < data.len() {
        let mut best_length = 0usize;
        let mut best_distance = 0usize;
        let start = index.saturating_sub(0xFFF);
        for candidate in start..index {
            let mut length = 0usize;
            while length < 18
                && index + length < data.len()
                && data[candidate + length] == data[index + length]
            {
                length += 1;
            }
            if length >= 3 && length > best_length {
                best_length = length;
                best_distance = index - candidate;
            }
        }
        if best_length >= 3 {
            tokens.push(Token::Reference(best_length as u8, best_distance as u16));
            index += best_length;
        } else {
            tokens.push(Token::Literal(data[index]));
            index += 1;
        }
    }

    let mut out = Vec::new();
    out.extend_from_slice(&(((data.len() as u32 & 0x00FF_FFFF) << 8) | 0x10).to_le_bytes());
    for chunk in tokens.chunks(8) {
        let mut header = 0u8;
        for (bit, token) in chunk.iter().enumerate() {
            if matches!(token, Token::Reference(..)) {
                header |= 0x80 >> bit;
            }
        }
        out.push(header);
        for token in chunk {
            match *token {
                Token::Literal(byte) => out.push(byte),
                Token::Reference(length, distance) => {
                    let value = (((length as u16 - 3) & 0xF) << 12) | ((distance - 1) & 0xFFF);
                    out.push((value >> 8) as u8);
                    out.push(value as u8);
                }
            }
        }
    }
    out
}

fn lz77_case(fixture: &mut Fixture, rng: &mut Rng, data: &[u8]) {
    let compressed = lz77_compress(data);
    let cases = [
        (0x11i32, EWRAM_BASE + 0x100, EWRAM_BASE + 0x1_0000),
        (0x11, ROM_BASE + 0x40, IWRAM_BASE + 0x100),
        (0x11, EWRAM_BASE + 0x100, EWRAM_BASE + 0x5000),
        (0x12, EWRAM_BASE + 0x100, VRAM_BASE + 0x200),
        (0x12, ROM_BASE + 0x40, VRAM_BASE + 0x8000),
        (0x12, EWRAM_BASE + 0x100, EWRAM_BASE + 0x3001),
        (0x12, EWRAM_BASE + 0x100, EWRAM_BASE + 0x5000),
        (0x12, EWRAM_BASE + 0x100, VRAM_BASE + 0x201),
    ];
    for &(swi, source, dest) in &cases {
        let mut image = zero_image();
        poke(&mut image, source, &compressed);
        for vba in [0i32, 1] {
            let mut state = base_state();
            state.gprs[0] = source;
            state.gprs[1] = dest;
            state.vba_bug_compat = vba;
            fixture.check(&state, &image, swi);
        }
    }
    let _ = rng;
}

#[test]
fn lz77_decompresses_repo_fixtures() {
    // The repository has no standalone compression fixtures; these are generated from the
    // canonical GBA LZ77 stream format, covering literals, matches, overlaps and empty payloads.
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(61);
    lz77_case(&mut fixture, &mut rng, b"");
    lz77_case(&mut fixture, &mut rng, b"a");
    lz77_case(&mut fixture, &mut rng, b"abc");
    lz77_case(
        &mut fixture,
        &mut rng,
        b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );
    lz77_case(
        &mut fixture,
        &mut rng,
        b"abcabcabcabcabcabcabcabcabcabcabcabc",
    );
    lz77_case(&mut fixture, &mut rng, &[0u8; 300]);
    lz77_case(&mut fixture, &mut rng, &[0xFF; 257]);
    let mut random = vec![0u8; 400];
    rng.fill(&mut random);
    lz77_case(&mut fixture, &mut rng, &random);
    let mut structured = Vec::new();
    for i in 0..400u32 {
        structured.push(
            ((i % 17) as u8)
                .wrapping_mul(13)
                .wrapping_add((i / 7) as u8),
        );
    }
    lz77_case(&mut fixture, &mut rng, &structured);
    for length in 1..40usize {
        let mut data = vec![0u8; length];
        rng.fill(&mut data);
        lz77_case(&mut fixture, &mut rng, &data);
    }
}

#[test]
fn lz77_improper_compression_paths() {
    let mut fixture = Fixture::new();
    let source = EWRAM_BASE + 0x100;
    let dest = EWRAM_BASE + 0x2000;
    // Header claims one output byte, the single match expands to three.
    let mut stream = Vec::new();
    stream.extend_from_slice(&0x0000_0110u32.to_le_bytes());
    stream.push(0x80);
    stream.extend_from_slice(&[0x00, 0x00]);
    // And a literal match with a second block whose first token is uncompressed.
    stream.push(0x00);
    stream.push(0x42);
    for &(swi, offset) in &[(0x11i32, 0u32), (0x11, 1), (0x12, 2), (0x12, 3)] {
        let mut image = zero_image();
        poke(&mut image, source + offset, &stream);
        for vba in [0i32, 1] {
            let mut state = base_state();
            state.gprs[0] = source + offset;
            state.gprs[1] = dest + offset;
            state.vba_bug_compat = vba;
            fixture.check(&state, &image, swi);
        }
    }
}

#[test]
fn lz77_compressed_into_unaligned_halfwords() {
    let mut fixture = Fixture::new();
    let data: Vec<u8> = (0..64u8).map(|i| (i.wrapping_mul(7)) ^ 0x5A).collect();
    let compressed = lz77_compress(&data);
    let mut image = zero_image();
    let source = ROM_BASE + 0x80;
    poke(&mut image, source, &compressed);
    for dest in [EWRAM_BASE + 0x1001, EWRAM_BASE + 0x1003, IWRAM_BASE + 0x101] {
        let mut state = base_state();
        state.gprs[0] = source;
        state.gprs[1] = dest;
        fixture.check(&state, &image, 0x12);
    }
}

/* ------------------------------------------------------------------------- */
/* Huffman                                                                    */

enum Tree {
    Leaf(u8),
    Node(Box<Tree>, Box<Tree>),
}

struct TreeBuilder {
    data: Vec<u8>,
    next_pair: usize,
}

impl TreeBuilder {
    fn new() -> Self {
        Self {
            data: vec![0],
            next_pair: 2,
        }
    }

    fn alloc_pair(&mut self) -> usize {
        let pair = self.next_pair;
        self.next_pair += 2;
        while self.data.len() < self.next_pair {
            self.data.push(0);
        }
        pair
    }

    fn place(&mut self, tree: &Tree, rel: usize) {
        while self.data.len() < rel {
            self.data.push(0);
        }
        let base = if rel & 1 != 0 { rel - 1 } else { rel };
        match tree {
            Tree::Leaf(symbol) => {
                let pair = self.alloc_pair();
                let offset = (pair - base - 2) / 2;
                self.data[rel - 1] = (offset as u8) | 0xC0;
                self.data[pair - 1] = *symbol;
                self.data[pair] = *symbol;
            }
            Tree::Node(left, right) => {
                let pair = self.alloc_pair();
                let offset = (pair - base - 2) / 2;
                self.data[rel - 1] = offset as u8;
                self.place(left, pair);
                self.place(right, pair + 1);
            }
        }
    }
}

fn collect_codes(tree: &Tree, path: u32, length: u32, out: &mut Vec<(u8, u32, u32)>) {
    match tree {
        Tree::Leaf(symbol) => out.push((*symbol, path, length)),
        Tree::Node(left, right) => {
            collect_codes(left, path << 1, length + 1, out);
            collect_codes(right, (path << 1) | 1, length + 1, out);
        }
    }
}

fn huffman_fixture(tree: &Tree, bits: u32, sequence: &[u8]) -> Vec<u8> {
    let mut builder = TreeBuilder::new();
    builder.place(tree, 1);
    if builder.data.len().is_multiple_of(2) {
        builder.data.push(0);
    }
    assert!(builder.data.len() <= 511);
    let size_byte = ((builder.data.len() - 1) / 2) as u8;

    let mut leaves = Vec::new();
    collect_codes(tree, 0, 0, &mut leaves);
    let mut map: HashMap<u8, (u32, u32)> = HashMap::new();
    for (symbol, path, length) in leaves {
        map.insert(symbol, (path, length));
    }

    let mut words: Vec<u32> = Vec::new();
    let mut bit_position = 0usize;
    for &symbol in sequence {
        let &(code, length) = map.get(&symbol).expect("symbol missing from tree");
        for shift in (0..length).rev() {
            let bit = (code >> shift) & 1;
            if bit_position / 32 == words.len() {
                words.push(0);
            }
            words[bit_position / 32] |= bit << (31 - bit_position % 32);
            bit_position += 1;
        }
    }

    let mut out = Vec::new();
    let header = 0x20u32 | ((sequence.len() as u32) << 8) | bits;
    out.extend_from_slice(&header.to_le_bytes());
    out.push(size_byte);
    out.extend_from_slice(&builder.data);
    for word in words {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out
}

fn huffman_trees() -> Vec<Tree> {
    vec![
        Tree::Node(Box::new(Tree::Leaf(1)), Box::new(Tree::Leaf(2))),
        Tree::Node(
            Box::new(Tree::Node(
                Box::new(Tree::Leaf(0xA5)),
                Box::new(Tree::Leaf(0x5A)),
            )),
            Box::new(Tree::Node(
                Box::new(Tree::Leaf(0x33)),
                Box::new(Tree::Leaf(0xCC)),
            )),
        ),
        Tree::Node(
            Box::new(Tree::Leaf(0x0F)),
            Box::new(Tree::Node(
                Box::new(Tree::Leaf(0xF0)),
                Box::new(Tree::Node(
                    Box::new(Tree::Leaf(0x3C)),
                    Box::new(Tree::Leaf(0xC3)),
                )),
            )),
        ),
        Tree::Node(
            Box::new(Tree::Node(
                Box::new(Tree::Node(
                    Box::new(Tree::Leaf(0x11)),
                    Box::new(Tree::Leaf(0x22)),
                )),
                Box::new(Tree::Leaf(0x44)),
            )),
            Box::new(Tree::Node(
                Box::new(Tree::Leaf(0x88)),
                Box::new(Tree::Leaf(0x99)),
            )),
        ),
    ]
}

fn huffman_case(fixture: &mut Fixture, bits: u32, tree: &Tree, sequence: &[u8]) {
    let stream = huffman_fixture(tree, bits, sequence);
    let source = ROM_BASE + 0x800;
    let dest = EWRAM_BASE + 0x8000;
    let mut image = zero_image();
    poke(&mut image, source, &stream);
    let mut state = base_state();
    state.gprs[0] = source;
    state.gprs[1] = dest;
    fixture.check(&state, &image, 0x13);
}

#[test]
fn huffman_decompresses_repo_fixtures() {
    let mut fixture = Fixture::new();
    let trees = huffman_trees();
    // Repository fixtures do not exist for the Huffman stream; generate every valid symbol
    // width and several tree shapes instead.
    for (index, tree) in trees.iter().enumerate() {
        let bits = [2u32, 4, 8, 16][index];
        let group = (32 / bits) as usize;
        for symbols in 0..trees.len() * group {
            let sequence: Vec<u8> = (0..group)
                .map(|i| {
                    let leaf_symbols: Vec<u8> = match tree {
                        Tree::Leaf(_) => vec![],
                        _ => {
                            let mut leaves = Vec::new();
                            collect_codes(tree, 0, 0, &mut leaves);
                            leaves.iter().map(|(s, _, _)| *s).collect()
                        }
                    };
                    leaf_symbols[(symbols + i) % leaf_symbols.len()]
                })
                .collect();
            huffman_case(&mut fixture, bits, tree, &sequence);
        }
    }
}

#[test]
fn huffman_invalid_symbol_widths() {
    let mut fixture = Fixture::new();
    let tree = &huffman_trees()[0];
    for bits in [0u32, 1, 3, 5, 6, 7, 9, 12, 15] {
        let stream = huffman_fixture(tree, bits, &[1, 2, 1, 2]);
        let source = EWRAM_BASE + 0x40;
        let mut image = zero_image();
        poke(&mut image, source, &stream);
        let mut state = base_state();
        state.gprs[0] = source;
        state.gprs[1] = EWRAM_BASE + 0x2000;
        fixture.check(&state, &image, 0x13);
    }
}

#[test]
fn huffman_non_multiple_of_four_output() {
    let mut fixture = Fixture::new();
    let tree = &huffman_trees()[0];
    let mut stream = huffman_fixture(tree, 8, &[1, 2, 1, 2, 1, 2, 1, 2]);
    // Claim five output bytes; the decoder writes two words and stops with remaining negative.
    let size = 5u32;
    stream[0..4].copy_from_slice(&(0x20u32 | (size << 8) | 8).to_le_bytes());
    for _ in 0..8 {
        stream.extend_from_slice(&[0u8; 4]);
    }
    let source = EWRAM_BASE + 0x80;
    let mut image = zero_image();
    poke(&mut image, source, &stream);
    let mut state = base_state();
    state.gprs[0] = source;
    state.gprs[1] = EWRAM_BASE + 0x4000;
    fixture.check(&state, &image, 0x13);
}

#[test]
fn huffman_unaligned_source_is_masked() {
    let mut fixture = Fixture::new();
    let tree = &huffman_trees()[0];
    let stream = huffman_fixture(tree, 4, &[1, 2, 1, 2, 1, 2, 1, 2]);
    let base = EWRAM_BASE + 0x100;
    let mut image = zero_image();
    poke(&mut image, base, &stream);
    for offset in 1..4 {
        let mut state = base_state();
        state.gprs[0] = base + offset;
        state.gprs[1] = EWRAM_BASE + 0x3000;
        fixture.check(&state, &image, 0x13);
    }
}

/* ------------------------------------------------------------------------- */
/* Run-length and delta decoding                                              */

fn rl_compress(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(((data.len() as u32 & 0x00FF_FFFF) << 8) | 0x30).to_le_bytes());
    let mut index = 0usize;
    while index < data.len() {
        let mut run = 1usize;
        while index + run < data.len() && data[index + run] == data[index] && run < 130 {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | ((run - 3) as u8 & 0x7F));
            out.push(data[index]);
            index += run;
        } else {
            let start = index;
            let mut length = 0usize;
            while index < data.len() && length < 128 {
                let mut next_run = 1usize;
                while index + next_run < data.len()
                    && data[index + next_run] == data[index]
                    && next_run < 130
                {
                    next_run += 1;
                }
                if next_run >= 3 && length > 0 {
                    break;
                }
                if next_run >= 3 {
                    break;
                }
                index += 1;
                length += 1;
            }
            out.push((length - 1) as u8);
            out.extend_from_slice(&data[start..start + length]);
        }
    }
    out
}

fn rl_case(fixture: &mut Fixture, data: &[u8]) {
    let compressed = rl_compress(data);
    let cases = [
        (0x14i32, EWRAM_BASE + 0x100, EWRAM_BASE + 0x1_0000),
        (0x14, ROM_BASE + 0x200, IWRAM_BASE + 0x200),
        (0x14, EWRAM_BASE + 0x100, EWRAM_BASE + 0x4000),
        (0x15, EWRAM_BASE + 0x100, VRAM_BASE + 0x400),
        (0x15, EWRAM_BASE + 0x100, EWRAM_BASE + 0x4001),
        (0x15, ROM_BASE + 0x200, VRAM_BASE + 0x8001),
    ];
    for &(swi, source, dest) in &cases {
        let mut image = zero_image();
        poke(&mut image, source, &compressed);
        let mut state = base_state();
        state.gprs[0] = source;
        state.gprs[1] = dest;
        fixture.check(&state, &image, swi);
    }
}

#[test]
fn run_length_decompresses_fixtures() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(67);
    rl_case(&mut fixture, b"");
    rl_case(&mut fixture, b"a");
    rl_case(&mut fixture, b"ab");
    rl_case(&mut fixture, b"aaab");
    rl_case(&mut fixture, &[0x5A; 400]);
    rl_case(&mut fixture, &[0u8; 129]);
    rl_case(&mut fixture, &[0u8; 130]);
    rl_case(&mut fixture, &[0u8; 131]);
    for length in 1..80usize {
        let mut data = vec![0u8; length];
        for byte in &mut data {
            *byte = rng.range(4) as u8;
        }
        rl_case(&mut fixture, &data);
    }
}

/* ------------------------------------------------------------------------- */
/* Delta filters                                                              */

fn filter_fixture(inwidth: u32, length: usize, rng: &mut Rng) -> Vec<u8> {
    let mut stream = Vec::new();
    stream.extend_from_slice(&(((length as u32) << 8) | 0x08).to_le_bytes());
    let mut payload = vec![0u8; length + 8];
    rng.fill(&mut payload);
    stream.extend_from_slice(&payload);
    let _ = inwidth;
    stream
}

#[test]
fn delta_filters_match() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(71);
    for &(swi, inwidth, outwidth) in &[(0x16i32, 1u32, 1u32), (0x17, 1, 2), (0x18, 2, 2)] {
        for &length in &[1usize, 2, 3, 4, 5, 7, 8, 9, 16, 17, 31, 33, 64, 65, 100] {
            let stream = filter_fixture(inwidth, length, &mut rng);
            let _ = outwidth;
            for &source in &[EWRAM_BASE + 0x100, ROM_BASE + 0x300, EWRAM_BASE + 0x101] {
                for &dest in &[EWRAM_BASE + 0x8000, VRAM_BASE + 0x200, IWRAM_BASE + 0x200] {
                    let mut image = zero_image();
                    poke(&mut image, source, &stream);
                    let mut state = base_state();
                    state.gprs[0] = source;
                    state.gprs[1] = dest;
                    fixture.check(&state, &image, swi);
                }
            }
        }
    }
}

/* ------------------------------------------------------------------------- */
/* Register RAM reset                                                         */

#[test]
fn register_ram_reset_all_masks() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(73);
    for mask in 0..=255u32 {
        let mut state = random_state(&mut rng);
        state.gprs[0] = mask;
        let image = random_image(&mut rng);
        fixture.check(&state, &image, 0x01);
    }
    for _ in 0..50 {
        let mut state = random_state(&mut rng);
        state.gprs[0] = rng.next();
        let image = random_image(&mut rng);
        fixture.check(&state, &image, 0x01);
    }
}

#[test]
fn register_ram_reset_leaves_iwram_tail() {
    let mut image = zero_image();
    for (index, byte) in image[IWRAM_OFF..IWRAM_OFF + IWRAM_SIZE]
        .iter_mut()
        .enumerate()
    {
        *byte = index as u8;
    }
    let mut state = base_state();
    state.gprs[0] = 0x02;
    let mut host = Host::new(state, image);
    host.run_swi16(0x01);
    assert!(
        host.image[IWRAM_OFF..IWRAM_OFF + 0x7E00]
            .iter()
            .all(|&b| b == 0)
    );
    assert_eq!(host.image[IWRAM_OFF + 0x7E00], 0x00);
    assert_eq!(host.image[IWRAM_OFF + 0x7FFF], 0xFF);
}

#[test]
fn register_ram_reset_sets_defaults() {
    let mut host = Host::new(base_state(), random_image(&mut Rng::new(79)));
    host.state.gprs[0] = 0x20 | 0x40 | 0x80 | 0x04;
    host.run_swi16(0x01);
    assert_eq!(host.state.io[0x000], 0x0080);
    assert_eq!(host.state.io[0x134 >> 1], 0x8000);
    assert_eq!(host.state.io[0x088 >> 1], 0x0200);
    assert_eq!(host.state.io[0x200 >> 1], 0);
    assert_eq!(host.state.io[0x202 >> 1], 0xFFFF);
    assert_eq!(host.state.io[0x020 >> 1], 0x0100);
    assert!(
        host.image[PALETTE_OFF..PALETTE_OFF + PALETTE_SIZE]
            .iter()
            .all(|&b| b == 0)
    );
}

/* ------------------------------------------------------------------------- */
/* CpuSet and CPUFastSet dispatch                                             */

#[test]
fn cpu_set_and_fast_set_validation_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(83);
    let sources = [
        0u32,
        0x0100_0000,
        0x01FF_FFFF,
        EWRAM_BASE,
        EWRAM_BASE + 1,
        IWRAM_BASE,
        ROM_BASE,
    ];
    let dests = [
        EWRAM_BASE,
        EWRAM_BASE + 2,
        VRAM_BASE + 2,
        IWRAM_BASE + 1,
        0,
        ROM_BASE,
    ];
    for &source in &sources {
        for &dest in &dests {
            for control in [0u32, 1 << 26, (1 << 26) | 1, 0xFFFF_FFFF, 1] {
                let mut state = random_state(&mut rng);
                state.gprs[0] = source;
                state.gprs[1] = dest;
                state.gprs[2] = control;
                fixture.check(&state, &zero_image(), 0x0B);
                fixture.check(&state, &zero_image(), 0x0C);
            }
        }
    }
}

#[test]
fn bug_jump_to_ewram_matches() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(89);
    for seed in 0..60u64 {
        let mut state = random_state(&mut rng);
        state.gprs[2] = rng.next();
        state.banked_regs[0][0] = (0x0300_7000 + rng.range(0x800)) as i32;
        state.banked_regs[0][1] = rng.next() as i32;
        state.spsr = rng.next();
        state.execution_mode = (seed % 2) as i32;
        let image = random_image(&mut rng);
        fixture.check(&state, &image, 0xD4);
    }
}

#[test]
fn intra_procedure_and_print_swis() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(97);
    for _ in 0..40 {
        let mut state = random_state(&mut rng);
        state.gprs[11] = rng.next();
        fixture.check(&state, &random_image(&mut rng), 0xF0);
        fixture.check(&state, &random_image(&mut rng), 0xFA);
    }
}

#[test]
fn bad_source_regions_fall_through_to_plain_swi_cost() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(101);
    for &immediate in &[0x10i32, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18] {
        for &source in &[0u32, 0x0100_0000, 0x01FF_FFFF, 0x0080_0000] {
            let mut state = random_state(&mut rng);
            state.gprs[0] = source;
            state.gprs[1] = EWRAM_BASE;
            state.bios_stall = rng.range(80);
            fixture.check(&state, &zero_image(), immediate);
        }
    }
}

#[test]
fn unknown_destination_regions_still_decode() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(103);
    for &immediate in &[0x10i32, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18] {
        for &dest in &[0u32, 0x0100_0000, 0x0900_0000, 0x0E00_0000, 0xFFFF_FFFF] {
            let mut state = random_state(&mut rng);
            state.gprs[0] = EWRAM_BASE + 0x40;
            state.gprs[1] = dest;
            state.gprs[2] = EWRAM_BASE + 0x100;
            fixture.check(&state, &zero_image(), immediate);
        }
    }
}

#[test]
fn stalls_above_threshold_raise_swi() {
    let mut fixture = Fixture::new();
    let mut rng = Rng::new(107);
    for stall in [0u32, 1, 3, 4, 17, 18, 19, 21, 24, 45, 1000] {
        for &immediate in &[0x06i32, 0x08, 0x09, 0x0A, 0x11, 0x12] {
            let mut state = random_state(&mut rng);
            state.bios_stall = 0;
            state.gprs[0] = if immediate == 0x11 || immediate == 0x12 {
                EWRAM_BASE + 0x10
            } else {
                rng.next()
            };
            // The decompressors overwrite biosStall themselves; division/sqrt/arctan honor it.
            if immediate == 0x06 || immediate == 0x08 || immediate == 0x09 || immediate == 0x0A {
                state.bios_stall = stall;
            }
            fixture.check(&state, &zero_image(), immediate);
        }
    }
}

#[test]
fn log_levels_are_preserved_for_error_paths() {
    let mut host = Host::new(base_state(), zero_image());
    host.state.gprs[0] = 2;
    host.state.gprs[1] = 0;
    host.run_swi16(0x06);
    assert_eq!(host.state.log_count, 2);
    assert_eq!(host.state.log_levels[0], LogLevel::Debug as u32);
    assert_eq!(host.state.log_levels[1], LogLevel::Fatal as u32);

    let mut host = Host::new(base_state(), zero_image());
    host.state.gprs[0] = 0;
    host.state.gprs[1] = 0;
    host.run_swi16(0x06);
    assert_eq!(host.state.log_levels[0], LogLevel::Debug as u32);
    assert_eq!(host.state.log_levels[1], LogLevel::GameError as u32);

    let mut host = Host::new(base_state(), zero_image());
    host.state.gprs[0] = 0;
    host.run_swi16(0x11);
    assert_eq!(host.state.log_levels[0], LogLevel::Debug as u32);
    assert_eq!(host.state.log_levels[1], LogLevel::GameError as u32);

    let mut host = Host::new(base_state(), zero_image());
    host.run_swi16(0x19);
    assert_eq!(host.state.log_levels[1], LogLevel::Stub as u32);

    let mut host = Host::new(base_state(), zero_image());
    host.run_swi16(0x1A);
    assert_eq!(host.state.log_levels[1], LogLevel::Stub as u32);
}

#[test]
fn dispatcher_is_reusable() {
    let mut bios = Bios::new();
    let mut first = Host::new(base_state(), zero_image());
    let mut second = Host::new(base_state(), zero_image());
    bios.swi16(&mut first, 0x0D);
    bios.swi16(&mut second, 0x0D);
    assert_eq!(first.state, second.state);
    assert_eq!(first.image, second.image);
}
