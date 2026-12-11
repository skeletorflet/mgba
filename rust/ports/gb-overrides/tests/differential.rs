//! Differential tests for the GB override database against `src/gb/overrides.c`.
//!
//! The C oracle compiles the original `overrides.c` and mGBA's configuration/inih stack. Every
//! test drives both implementations with the same inputs and compares every resulting field:
//! the shipped override and palette tables, color presets, INI parsing, `find`, `save`, `apply`
//! and `apply_defaults` (including a forged matching header CRC).

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr;

use gb_overrides::{
    COLOR_PRESETS, ColorLookup, Config, GB_MBC_AUTODETECT, GB_MBC_NONE, GB_MBC3_RTC, GBC_OVERRIDES,
    GBCARTRIDGE_OFFSET, GBCARTRIDGE_SIZE, Gb, IniConfig, Model, Override, SGB_OVERRIDES, SHIPPED,
    apply, apply_defaults, color_find, color_presets, find, find_config, save,
};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct COverride {
    header_crc32: u32,
    model: i32,
    mbc: i32,
    colors: [u32; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct COraclePreset {
    name: *const c_char,
    colors: [u32; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct CGbInit {
    model: i32,
    mbc_type: i32,
    sgb_borders: i32,
    dmg_palette: [i32; 12],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CGbState {
    model: i32,
    mbc_type: i32,
    dmg_palette: [u16; 12],
    sgb_borders: i32,
    renderer_inits: i32,
    renderer_deinits: i32,
    last_init_model: i32,
    last_init_borders: i32,
    mbc_inits: i32,
}

unsafe extern "C" {
    fn oracle_config_new() -> *mut c_void;
    fn oracle_config_free(config: *mut c_void);
    fn oracle_config_parse(config: *mut c_void, text: *const c_char, len: usize) -> i32;
    fn oracle_config_set(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: *const c_char,
    );
    fn oracle_config_get(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
    ) -> *const c_char;

    fn oracle_find(config: *const c_void, input: *const COverride, output: *mut COverride) -> i32;
    fn oracle_color_find(input: *const COverride, order: i32, output: *mut COverride) -> i32;
    fn oracle_save(config: *mut c_void, input: *const COverride);
    fn oracle_color_presets(presets: *mut *const COraclePreset) -> usize;
    fn oracle_crc32(data: *const u8, len: usize) -> u32;
    fn oracle_gb_cartridge_size() -> usize;

    fn oracle_gb_new() -> *mut c_void;
    fn oracle_gb_free(gb: *mut c_void);
    fn oracle_gb_init(gb: *mut c_void, init: *const CGbInit);
    fn oracle_gb_set_rom(gb: *mut c_void, rom: *const u8, size: usize);
    fn oracle_apply(gb: *mut c_void, input: *const COverride);
    fn oracle_apply_defaults(gb: *mut c_void);
    fn oracle_gb_get_state(gb: *mut c_void, state: *mut CGbState);
}

fn c_string(text: &str) -> CString {
    CString::new(text).expect("test strings contain no NUL")
}

struct CConfig {
    ptr: *mut c_void,
}

impl CConfig {
    fn new() -> Self {
        Self {
            ptr: unsafe { oracle_config_new() },
        }
    }

    fn parse(&mut self, text: &str) -> bool {
        let text = c_string(text);
        unsafe { oracle_config_parse(self.ptr, text.as_ptr(), text.as_bytes().len()) != 0 }
    }

    fn set(&mut self, section: &str, key: &str, value: Option<&str>) {
        let section = c_string(section);
        let key = c_string(key);
        let value = value.map(c_string);
        unsafe {
            oracle_config_set(
                self.ptr,
                section.as_ptr(),
                key.as_ptr(),
                value.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            )
        };
    }

    fn get(&self, section: &str, key: &str) -> Option<String> {
        let section = c_string(section);
        let key = c_string(key);
        let value = unsafe { oracle_config_get(self.ptr, section.as_ptr(), key.as_ptr()) };
        if value.is_null() {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(value) }
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }
}

impl Drop for CConfig {
    fn drop(&mut self) {
        unsafe { oracle_config_free(self.ptr) };
    }
}

struct CGb {
    ptr: *mut c_void,
}

impl CGb {
    fn new(init: &CGbInit) -> Self {
        let ptr = unsafe { oracle_gb_new() };
        unsafe { oracle_gb_init(ptr, init) };
        Self { ptr }
    }

    fn set_rom(&mut self, rom: &[u8]) {
        unsafe { oracle_gb_set_rom(self.ptr, rom.as_ptr(), rom.len()) };
    }

    fn apply(&mut self, override_: &Override) {
        let input = c_override(override_);
        unsafe { oracle_apply(self.ptr, &input) };
    }

    fn apply_defaults(&mut self) {
        unsafe { oracle_apply_defaults(self.ptr) };
    }

    fn state(&self) -> CGbState {
        let mut state = CGbState {
            model: 0,
            mbc_type: 0,
            dmg_palette: [0; 12],
            sgb_borders: 0,
            renderer_inits: 0,
            renderer_deinits: 0,
            last_init_model: 0,
            last_init_borders: 0,
            mbc_inits: 0,
        };
        unsafe { oracle_gb_get_state(self.ptr, &mut state) };
        state
    }
}

impl Drop for CGb {
    fn drop(&mut self) {
        unsafe { oracle_gb_free(self.ptr) };
    }
}

fn c_override(override_: &Override) -> COverride {
    COverride {
        header_crc32: override_.header_crc32,
        model: override_.model as i32,
        mbc: override_.mbc,
        colors: override_.colors,
    }
}

fn rust_override(override_: &COverride) -> Override {
    Override {
        header_crc32: override_.header_crc32,
        model: Model::from_raw(override_.model).expect("oracle produced a defined model"),
        mbc: override_.mbc,
        colors: override_.colors,
    }
}

fn oracle_find_override(config: Option<&CConfig>, override_: &Override) -> (bool, Override) {
    let input = c_override(override_);
    let mut output = COverride::default();
    let found = unsafe {
        oracle_find(
            config.map_or(ptr::null(), |config| config.ptr),
            &input,
            &mut output,
        )
    };
    (found != 0, rust_override(&output))
}

fn oracle_color_lookup(override_: &Override, order: ColorLookup) -> (bool, Override) {
    let input = c_override(override_);
    let mut output = COverride::default();
    let found = unsafe { oracle_color_find(&input, order.0 as i32, &mut output) };
    (found != 0, rust_override(&output))
}

fn rgb8_to_rgb5(color: u32) -> u16 {
    ((((color & 0xF8) << 7) | ((color & 0xF800) >> 6) | ((color & 0xF8_0000) >> 19)) & 0xFFFF)
        as u16
}

#[derive(Clone, Debug)]
struct TestGb {
    model: Model,
    mbc_type: i32,
    sgb_borders: bool,
    dmg_palette: [u16; 12],
    renderer_inits: u32,
    renderer_deinits: u32,
    last_init_model: i32,
    last_init_borders: i32,
    mbc_inits: u32,
    rom: Vec<u8>,
}

impl TestGb {
    fn new(init: &CGbInit) -> Self {
        Self {
            model: Model::from_raw(init.model).expect("defined model"),
            mbc_type: init.mbc_type,
            sgb_borders: init.sgb_borders != 0,
            dmg_palette: init.dmg_palette.map(|value| value as u16),
            renderer_inits: 0,
            renderer_deinits: 0,
            last_init_model: 0,
            last_init_borders: 0,
            mbc_inits: 0,
            rom: Vec::new(),
        }
    }

    fn state(&self) -> CGbState {
        CGbState {
            model: self.model as i32,
            mbc_type: self.mbc_type,
            dmg_palette: self.dmg_palette,
            sgb_borders: self.sgb_borders as i32,
            renderer_inits: self.renderer_inits as i32,
            renderer_deinits: self.renderer_deinits as i32,
            last_init_model: self.last_init_model,
            last_init_borders: self.last_init_borders,
            mbc_inits: self.mbc_inits as i32,
        }
    }
}

impl Gb for TestGb {
    fn model(&self) -> Model {
        self.model
    }

    fn set_model(&mut self, model: Model) {
        self.model = model;
    }

    fn reinitialize_renderer(&mut self) {
        self.renderer_deinits += 1;
        self.renderer_inits += 1;
        self.last_init_model = self.model as i32;
        self.last_init_borders = self.sgb_borders as i32;
    }

    fn mbc_type(&self) -> i32 {
        self.mbc_type
    }

    fn set_mbc_type(&mut self, mbc: i32) {
        self.mbc_type = mbc;
    }

    fn reinitialize_mbc(&mut self) {
        self.mbc_inits += 1;
    }

    fn set_palette(&mut self, index: u32, color: u32) {
        if index < 12 {
            self.dmg_palette[index as usize] = rgb8_to_rgb5(color);
        }
    }

    fn rom(&self) -> Option<&[u8]> {
        if self.rom.is_empty() {
            None
        } else {
            Some(&self.rom)
        }
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn range(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            self.next_u32() % bound
        }
    }

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.range(values.len() as u32) as usize]
    }
}

fn unique_crcs() -> Vec<u32> {
    let mut seen = std::collections::HashSet::new();
    let mut crcs = Vec::new();
    for entry in SHIPPED.iter().chain(GBC_OVERRIDES).chain(SGB_OVERRIDES) {
        if seen.insert(entry.header_crc32) {
            crcs.push(entry.header_crc32);
        }
    }
    crcs
}

fn known_crc(crc: u32) -> bool {
    SHIPPED
        .iter()
        .chain(GBC_OVERRIDES)
        .chain(SGB_OVERRIDES)
        .any(|entry| entry.header_crc32 == crc)
}

fn section_name(crc: u32) -> String {
    format!("gb.override.{crc:08X}")
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Rewrites the last four bytes of `header` so the CRC32 (over all of it) equals `target`.
///
/// CRC32 is affine, so the effect of each of the 32 patch bits is independent; inverting the
/// 32x32 linear map gives the patch.
fn forge_header(header: &mut [u8], target: u32) {
    assert!(header.len() >= 4);
    let start = header.len() - 4;
    let base = crc32(header);
    let delta = base ^ target;

    let mut columns = [0u32; 32];
    for (bit, column) in columns.iter_mut().enumerate() {
        let mut copy = header.to_vec();
        copy[start + bit / 8] ^= 1 << (bit % 8);
        *column = crc32(&copy) ^ base;
    }

    let mut matrix = [[false; 33]; 32];
    for (output_bit, row) in matrix.iter_mut().enumerate() {
        for (bit, column) in columns.iter().enumerate() {
            row[bit] = (column >> output_bit) & 1 != 0;
        }
        row[32] = (delta >> output_bit) & 1 != 0;
    }
    for column in 0..32 {
        let pivot = (column..32)
            .find(|&row| matrix[row][column])
            .expect("independent CRC patch columns");
        matrix.swap(column, pivot);
        for row in 0..32 {
            if row != column && matrix[row][column] {
                for k in column..33 {
                    matrix[row][k] ^= matrix[column][k];
                }
            }
        }
    }

    for bit in 0..32 {
        if matrix[bit][32] {
            header[start + bit / 8] ^= 1 << (bit % 8);
        }
    }
    assert_eq!(crc32(header), target);
}

fn random_init(rng: &mut Rng) -> CGbInit {
    let models = [
        Model::AutoDetect,
        Model::Dmg,
        Model::Sgb,
        Model::Mgb,
        Model::Sgb2,
        Model::Cgb,
        Model::Scgb,
        Model::Agb,
    ];
    let mut dmg_palette = [0i32; 12];
    for value in &mut dmg_palette {
        *value = rng.next_u32() as u16 as i32;
    }
    CGbInit {
        model: *rng.pick(&models) as i32,
        mbc_type: rng.next_u32() as i32,
        sgb_borders: (rng.next_u32() & 1) as i32,
        dmg_palette,
    }
}

fn model_values() -> &'static [&'static str] {
    &[
        "DMG",
        "dmg",
        "GB",
        "CGB",
        "GBC",
        "AGB",
        "GBA",
        "SGB",
        "MGB",
        "SGB2",
        "SCGB",
        "SGBC",
        "sGb2",
        "scgb",
        "AUTODETECT",
        "",
        " ",
        "CGB ",
        " Dmg",
        "XYZ",
    ]
}

fn mbc_values() -> &'static [&'static str] {
    &[
        "-1",
        "0",
        "1",
        "3",
        "5",
        "0x15",
        "0X15",
        "0x103",
        "025",
        "0x",
        "0",
        "",
        "-0",
        "+5",
        "-0x10",
        " 5",
        "5 ",
        "5x",
        "4294967295",
        "99999999999999999999999999",
        "0x7FFFFFFF",
        "0xFFFFFFFF",
        "0b101",
    ]
}

fn pal_values() -> &'static [&'static str] {
    &[
        "0",
        "1",
        "123",
        "16777215",
        "0x0",
        "0x1",
        "0xFFFFFF",
        "0X10",
        "0x",
        "00",
        "010",
        "-1",
        "+1",
        " 12",
        "12 ",
        "0x12x",
        "",
        "4294967295",
        "16777216",
        "0xFF000000",
        "99999999999999999999999999",
    ]
}

/// Fills a config with random recognized keys for `crc`, returning nothing.
fn random_override_config(rng: &mut Rng, crc: u32) -> (IniConfig, CConfig) {
    let mut rust = IniConfig::new();
    let mut c = CConfig::new();
    let section = section_name(crc);

    if rng.range(4) != 0 {
        let value = *rng.pick(model_values());
        rust.set(&section, "model", Some(value));
        c.set(&section, "model", Some(value));
    }
    if rng.range(4) != 0 {
        let value = *rng.pick(mbc_values());
        rust.set(&section, "mbc", Some(value));
        c.set(&section, "mbc", Some(value));
    }
    for i in 0..12 {
        if rng.range(3) != 0 {
            let key = format!("pal[{i}]");
            let value = *rng.pick(pal_values());
            rust.set(&section, &key, Some(value));
            c.set(&section, &key, Some(value));
        }
    }
    // Noise in other sections and the root must not affect the lookup.
    rust.set("gb.override.00000000", "model", Some("DMG"));
    c.set("gb.override.00000000", "model", Some("DMG"));
    rust.set("", "model", Some("CGB"));
    c.set("", "model", Some("CGB"));

    (rust, c)
}

fn config_keys() -> Vec<String> {
    let mut keys = vec!["model".to_owned(), "mbc".to_owned()];
    for i in 0..12 {
        keys.push(format!("pal[{i}]"));
    }
    keys
}

fn assert_config_equal(rust: &IniConfig, c: &CConfig, section: &str) {
    for key in config_keys() {
        assert_eq!(
            rust.get(section, &key),
            c.get(section, &key).as_deref(),
            "key {key} in {section}"
        );
    }
}

#[test]
fn shipped_table_matches_original() {
    for entry in SHIPPED {
        let (found, out) = oracle_find_override(None, entry);
        assert!(found, "oracle find {:08X}", entry.header_crc32);
        assert_eq!(out, *entry, "oracle entry {:08X}", entry.header_crc32);

        let mut rust = Override::new(entry.header_crc32);
        assert!(find(None, &mut rust));
        assert_eq!(rust, *entry, "rust entry {:08X}", entry.header_crc32);
    }

    // Entries that only exist in the color tables still have to match the generic lookup.
    for entry in GBC_OVERRIDES.iter().chain(SGB_OVERRIDES) {
        let mut rust = Override::new(entry.header_crc32);
        let found = find(None, &mut rust);
        let (c_found, c_out) = oracle_find_override(None, &Override::new(entry.header_crc32));
        assert_eq!(found, c_found, "find result {:08X}", entry.header_crc32);
        assert_eq!(rust, c_out, "find output {:08X}", entry.header_crc32);
    }

    // Misses keep the reset defaults and report false.
    let mut rng = Rng::new(0x1234_5678);
    let mut misses = 0;
    while misses < 200 {
        let crc = rng.next_u32();
        if known_crc(crc) {
            continue;
        }
        misses += 1;

        let mut rust = Override {
            header_crc32: crc,
            model: Model::Agb,
            mbc: 7,
            colors: [0x1122_3344; 12],
        };
        let found = find(None, &mut rust);
        assert!(!found);
        assert_eq!(rust, Override::new(crc));

        let (c_found, c_out) = oracle_find_override(None, &Override::new(crc));
        assert!(!c_found);
        assert_eq!(rust, c_out);
    }
}

#[test]
fn color_tables_and_presets_match_original() {
    for entry in GBC_OVERRIDES {
        let mut rust = Override::new(entry.header_crc32);
        let found = color_find(&mut rust, ColorLookup::CGB);
        let (c_found, c_out) =
            oracle_color_lookup(&Override::new(entry.header_crc32), ColorLookup::CGB);
        assert_eq!(found, c_found, "CGB lookup {:08X}", entry.header_crc32);
        assert_eq!(rust, c_out, "CGB colors {:08X}", entry.header_crc32);
        assert!(found);
        assert_eq!(rust.colors, entry.colors);
    }

    for entry in SGB_OVERRIDES {
        let mut rust = Override::new(entry.header_crc32);
        let found = color_find(&mut rust, ColorLookup::SGB);
        let (c_found, c_out) =
            oracle_color_lookup(&Override::new(entry.header_crc32), ColorLookup::SGB);
        assert_eq!(found, c_found, "SGB lookup {:08X}", entry.header_crc32);
        assert_eq!(rust, c_out, "SGB colors {:08X}", entry.header_crc32);
        assert!(found);
        assert_eq!(rust.colors, entry.colors);
    }

    // SGB is searched before CGB in fallback mode.
    for entry in SGB_OVERRIDES {
        let mut rust = Override::new(entry.header_crc32);
        assert!(color_find(&mut rust, ColorLookup::SGB_CGB_FALLBACK));
        let (c_found, c_out) = oracle_color_lookup(
            &Override::new(entry.header_crc32),
            ColorLookup::SGB_CGB_FALLBACK,
        );
        assert!(c_found);
        assert_eq!(rust, c_out);
    }

    // Misses leave the palette untouched, matching the C memcpy-only-on-hit behavior.
    let mut rng = Rng::new(0xCAFE_BABE);
    for _ in 0..200 {
        let crc = rng.next_u32();
        if known_crc(crc) {
            continue;
        }
        let initial = Override {
            header_crc32: crc,
            model: Model::AutoDetect,
            mbc: GB_MBC_AUTODETECT,
            colors: [0xA5A5_5A5A; 12],
        };
        let mut rust = initial;
        assert!(!color_find(&mut rust, ColorLookup::SGB_CGB_FALLBACK));
        let (c_found, c_out) = oracle_color_lookup(&initial, ColorLookup::SGB_CGB_FALLBACK);
        assert!(!c_found);
        assert_eq!(rust, c_out);
        assert_eq!(rust.colors, initial.colors);
    }

    // No flags never writes, even for a known CRC.
    for entry in GBC_OVERRIDES.iter().chain(SGB_OVERRIDES).take(10) {
        let initial = Override::new(entry.header_crc32);
        let mut rust = initial;
        assert!(!color_find(&mut rust, ColorLookup::NONE));
        assert_eq!(rust, initial);
        let (c_found, c_out) = oracle_color_lookup(&initial, ColorLookup::NONE);
        assert!(!c_found);
        assert_eq!(rust, c_out);
    }

    let mut c_presets: *const COraclePreset = ptr::null();
    let count = unsafe { oracle_color_presets(&mut c_presets) };
    assert_eq!(count, COLOR_PRESETS.len());
    assert_eq!(color_presets().len(), COLOR_PRESETS.len());
    for (index, preset) in COLOR_PRESETS.iter().enumerate() {
        let c_preset = unsafe { &*c_presets.add(index) };
        let name = unsafe { CStr::from_ptr(c_preset.name) };
        assert_eq!(
            name.to_bytes(),
            preset.name.as_bytes(),
            "preset {index} name"
        );
        assert_eq!(c_preset.colors, preset.colors, "preset {index} colors");
    }
}

#[test]
fn parses_real_overrides_ini() {
    let text = include_str!("data/overrides.ini");
    let mut rust = IniConfig::new();
    let mut c = CConfig::new();
    assert!(rust.parse(text));
    assert!(c.parse(text));

    for crc in unique_crcs() {
        let section = section_name(crc);
        assert_config_equal(&rust, &c, &section);

        let mut rust_override = Override::new(crc);
        let rust_found = find(Some(&rust), &mut rust_override);
        let (c_found, c_out) = oracle_find_override(Some(&c), &Override::new(crc));
        assert_eq!(rust_found, c_found, "find result {section}");
        assert_eq!(rust_override, c_out, "find output {section}");
    }

    // Root and unrelated sections stay absent.
    for key in config_keys() {
        assert_eq!(rust.get("", &key), c.get("", &key).as_deref());
    }
}

#[test]
fn random_find_matches_original() {
    let mut rng = Rng::new(0xDEAD_BEEF);
    let crcs = unique_crcs();

    for case in 0..3000 {
        let crc = match case % 4 {
            0 => *rng.pick(&crcs),
            1 => rng.next_u32(),
            2 => *rng.pick(&crcs) ^ rng.next_u32(),
            _ => rng.next_u32() & 0xFFFFFF,
        };
        let (rust_config, mut c_config) = random_override_config(&mut rng, crc);

        let mut rust = Override {
            header_crc32: crc,
            model: Model::Cgb,
            mbc: 9,
            colors: [0xDEAD_BEEF; 12],
        };
        let mut input = rust;
        let rust_found = find(Some(&rust_config), &mut rust);
        let (c_found, c_out) = oracle_find_override(Some(&c_config), &input);
        assert_eq!(rust_found, c_found, "case {case} crc {crc:08X}");
        assert_eq!(rust, c_out, "case {case} crc {crc:08X}");

        // With no config the reset and shipped lookup still agree.
        input.header_crc32 = crc;
        let rust_found = find(None, &mut input);
        let (c_found, c_out) = oracle_find_override(None, &Override::new(crc));
        assert_eq!(rust_found, c_found, "case {case} crc {crc:08X} no config");
        assert_eq!(input, c_out);

        // Config mutations are visible on both sides.
        c_config.set("extra", "key", Some("value"));
        assert_eq!(c_config.get("extra", "key").as_deref(), Some("value"));
        c_config.set("extra", "key", None);
        assert_eq!(c_config.get("extra", "key"), None);
    }
}

#[test]
fn random_save_matches_original() {
    let mut rng = Rng::new(0x0BAD_F00D);
    let crcs = unique_crcs();
    let models = [
        Model::AutoDetect,
        Model::Dmg,
        Model::Sgb,
        Model::Mgb,
        Model::Sgb2,
        Model::Cgb,
        Model::Scgb,
        Model::Agb,
    ];
    let mbc_choices = [
        GB_MBC_AUTODETECT,
        GB_MBC_NONE,
        1,
        2,
        3,
        5,
        0x15,
        GB_MBC3_RTC,
        0x211,
        i32::MAX,
        i32::MIN,
    ];

    for case in 0..2000 {
        let crc = match case % 3 {
            0 => *rng.pick(&crcs),
            1 => rng.next_u32(),
            _ => rng.next_u32() & 0xFFFF,
        };
        let mut colors = [0u32; 12];
        for color in &mut colors {
            *color = match rng.range(4) {
                0 => 0,
                1 => 0xFF00_0000 | (rng.next_u32() & 0x00FF_FFFF),
                2 => rng.next_u32(), // alpha may be clear: the entry must be left alone
                _ => 0xFF00_0000 | (rng.next_u32() & 0xFFFF),
            };
        }
        let override_ = Override {
            header_crc32: crc,
            model: *rng.pick(&models),
            mbc: *rng.pick(&mbc_choices),
            colors,
        };

        let section = section_name(crc);
        let mut rust = IniConfig::new();
        let mut c = CConfig::new();
        // Pre-populate with values that save must either rewrite or clear/leave alone.
        for (i, key) in ["model", "mbc", "pal[0]", "pal[3]", "pal[11]"]
            .iter()
            .enumerate()
        {
            let value = (i + 1).to_string();
            rust.set(&section, key, Some(&value));
            c.set(&section, key, Some(&value));
        }
        rust.set("unrelated", "model", Some("SGB"));
        c.set("unrelated", "model", Some("SGB"));

        save(&mut rust, &override_);
        unsafe { oracle_save(c.ptr, &c_override(&override_)) };

        assert_config_equal(&rust, &c, &section);
        assert_eq!(
            rust.get(&section, "model"),
            override_.model.name(),
            "case {case} model"
        );

        // A section with nothing to write is not created by save alone.
        if override_.model == Model::AutoDetect
            && override_.mbc == GB_MBC_AUTODETECT
            && override_
                .colors
                .iter()
                .all(|color| color & 0xFF00_0000 == 0)
        {
            let empty_section = section_name(crc ^ 0xFFFF_FFFF);
            let mut rust = IniConfig::new();
            let c = CConfig::new();
            save(&mut rust, &Override::new(crc ^ 0xFFFF_FFFF));
            unsafe { oracle_save(c.ptr, &c_override(&Override::new(crc ^ 0xFFFF_FFFF))) };
            assert_config_equal(&rust, &c, &empty_section);
            assert_eq!(rust.get(&empty_section, "model"), None);
            assert_eq!(rust.get(&empty_section, "mbc"), None);
        }
    }
}

#[test]
fn apply_matches_original() {
    let mut rng = Rng::new(0x5EED_1234);
    let models = [
        Model::AutoDetect,
        Model::Dmg,
        Model::Sgb,
        Model::Mgb,
        Model::Sgb2,
        Model::Cgb,
        Model::Scgb,
        Model::Agb,
    ];

    for case in 0..1000 {
        let init = random_init(&mut rng);
        let mut colors = [0u32; 12];
        for color in &mut colors {
            *color = match rng.range(3) {
                0 => 0,
                1 => 0xFF00_0000 | (rng.next_u32() & 0x00FF_FFFF),
                _ => rng.next_u32(),
            };
        }
        let override_ = Override {
            header_crc32: rng.next_u32(),
            model: *rng.pick(&models),
            mbc: if rng.range(3) == 0 {
                GB_MBC_AUTODETECT
            } else {
                rng.next_u32() as i32
            },
            colors,
        };

        let mut c_gb = CGb::new(&init);
        c_gb.apply(&override_);
        let mut rust_gb = TestGb::new(&init);
        apply(&mut rust_gb, &override_);

        assert_eq!(rust_gb.state(), c_gb.state(), "case {case}");
    }
}

#[test]
fn apply_defaults_matches_original() {
    let mut rng = Rng::new(0xABCD_9876);

    // Misses: a random header whose CRC is not in the shipped table.
    for _ in 0..50 {
        let mut rom = vec![0u8; 0x8000];
        for byte in &mut rom {
            *byte = rng.next_u32() as u8;
        }
        let crc = unsafe { oracle_crc32(rom[GBCARTRIDGE_OFFSET..].as_ptr(), GBCARTRIDGE_SIZE) };
        if known_crc(crc) {
            continue;
        }
        let init = random_init(&mut rng);
        let mut c_gb = CGb::new(&init);
        c_gb.set_rom(&rom);
        c_gb.apply_defaults();
        let mut rust_gb = TestGb::new(&init);
        rust_gb.rom = rom;
        apply_defaults(&mut rust_gb);
        assert_eq!(rust_gb.state(), c_gb.state(), "miss crc {crc:08X}");
    }

    // Hits: forge each of several shipped CRCs into the header.
    for (index, entry) in SHIPPED.iter().enumerate().step_by(3) {
        let mut rom = vec![0u8; 0x8000];
        for (offset, byte) in rom.iter_mut().enumerate() {
            *byte = (offset as u32).wrapping_mul(0x9E37_79B9) as u8;
        }
        let header = &mut rom[GBCARTRIDGE_OFFSET..GBCARTRIDGE_OFFSET + GBCARTRIDGE_SIZE];
        forge_header(header, entry.header_crc32);
        assert_eq!(crc32(header), entry.header_crc32);
        assert_eq!(
            unsafe { oracle_crc32(header.as_ptr(), header.len()) },
            entry.header_crc32
        );

        let init = random_init(&mut rng);
        let mut c_gb = CGb::new(&init);
        c_gb.set_rom(&rom);
        c_gb.apply_defaults();
        let mut rust_gb = TestGb::new(&init);
        rust_gb.rom = rom;
        apply_defaults(&mut rust_gb);

        assert_eq!(
            rust_gb.state(),
            c_gb.state(),
            "hit {index} {:08X}",
            entry.header_crc32
        );
        assert_eq!(rust_gb.mbc_type, entry.mbc);
        assert_eq!(rust_gb.mbc_inits, 1);
    }

    assert_eq!(unsafe { oracle_gb_cartridge_size() }, GBCARTRIDGE_SIZE);
}

#[test]
fn short_or_missing_rom_is_a_noop() {
    let mut gb = TestGb {
        model: Model::Dmg,
        mbc_type: GB_MBC_NONE,
        sgb_borders: false,
        dmg_palette: [0; 12],
        renderer_inits: 0,
        renderer_deinits: 0,
        last_init_model: 0,
        last_init_borders: 0,
        mbc_inits: 0,
        rom: Vec::new(),
    };
    let initial = gb.state();
    apply_defaults(&mut gb);
    assert_eq!(gb.state(), initial);

    gb.rom = vec![0u8; GBCARTRIDGE_OFFSET + GBCARTRIDGE_SIZE - 1];
    apply_defaults(&mut gb);
    assert_eq!(gb.state(), initial);
}

#[test]
fn find_config_matches_config_half() {
    let mut rng = Rng::new(0x1111_2244);
    for case in 0..1500 {
        let mut crc = rng.next_u32();
        while SHIPPED.iter().any(|entry| entry.header_crc32 == crc) {
            crc = rng.next_u32();
        }
        let (rust_config, c_config) = random_override_config(&mut rng, crc);

        // For a CRC the shipped table misses, the C lookup reduces to the config block alone.
        let mut rust = Override::new(crc);
        let found = find_config(&rust_config, &mut rust);
        let (c_found, c_out) = oracle_find_override(Some(&c_config), &Override::new(crc));
        assert_eq!(found, c_found, "case {case} crc {crc:08X}");
        assert_eq!(rust, c_out, "case {case} crc {crc:08X}");
    }

    // Fields without a key are left untouched, unlike `find`, which resets them first.
    let crc = 0x1234_5678;
    let config = IniConfig::new();
    let mut override_ = Override {
        header_crc32: crc,
        model: Model::Scgb,
        mbc: 0x15,
        colors: [0xAABB_CCDD; 12],
    };
    assert!(!find_config(&config, &mut override_));
    assert_eq!(
        override_,
        Override {
            header_crc32: crc,
            model: Model::Scgb,
            mbc: 0x15,
            colors: [0xAABB_CCDD; 12],
        }
    );
}
