#![forbid(unsafe_code)]
//! Rust port of mGBA's GB cartridge override database (`src/gb/overrides.c`).
//!
//! The port keeps the shipped database and the three configuration paths of the original:
//!
//! * [`find`] resets the override, looks the header CRC32 up in [`SHIPPED`], and then layers the
//!   matching `gb.override.<CRC>` section (`model`, `mbc`, `pal[0..12]`) on top with the same
//!   parsing quirks: models are case-insensitive spellings, `mbc` accepts decimal/hex/octal, and
//!   `pal[N]` is decimal unless it starts with exactly `0x`.
//! * [`save`] writes an override back into a configuration in the format `GBOverrideSave`
//!   produces, including the "clear the key when the value is autodetect" behavior.
//! * [`apply`] and [`apply_defaults`] push an override at the emulator core. [`apply_defaults`]
//!   hashes the 0x50-byte cartridge header at ROM offset 0x100 and applies the shipped entry.
//! * [`color_find`] performs the CGB/SGB palette lookup in the original fallback order, and
//!   [`color_presets`] exposes `GBColorPresetList`.
//!
//! Everything outside the override database sits behind two traits: [`Config`] replaces
//! `struct Configuration` and [`Gb`] replaces the parts of `struct GB` the original touches.
//! The crate itself is safe Rust and performs no I/O.

use std::collections::HashMap;
use std::ops::BitOr;

mod tables;

pub use tables::{COLOR_PRESETS, GBC_OVERRIDES, SGB_OVERRIDES, SHIPPED};

/// `GB_MBC_AUTODETECT`: keep the detected memory bank controller.
pub const GB_MBC_AUTODETECT: i32 = -1;
/// `GB_MBC_NONE`.
pub const GB_MBC_NONE: i32 = 0;
/// `GB_MBC1`.
pub const GB_MBC1: i32 = 1;
/// `GB_MBC2`.
pub const GB_MBC2: i32 = 2;
/// `GB_MBC3`.
pub const GB_MBC3: i32 = 3;
/// `GB_MBC5`.
pub const GB_MBC5: i32 = 5;
/// `GB_MBC6`.
pub const GB_MBC6: i32 = 6;
/// `GB_MBC7`.
pub const GB_MBC7: i32 = 7;
/// `GB_MMM01`.
pub const GB_MMM01: i32 = 0x10;
/// `GB_HuC1`.
pub const GB_HUC1: i32 = 0x11;
/// `GB_HuC3`.
pub const GB_HUC3: i32 = 0x12;
/// `GB_POCKETCAM`.
pub const GB_POCKETCAM: i32 = 0x13;
/// `GB_TAMA5`.
pub const GB_TAMA5: i32 = 0x14;
/// `GB_M161`.
pub const GB_M161: i32 = 0x15;
/// `GB_MBC3_RTC`.
pub const GB_MBC3_RTC: i32 = 0x103;
/// `GB_MBC5_RUMBLE`.
pub const GB_MBC5_RUMBLE: i32 = 0x105;
/// `GB_UNL_WISDOM_TREE`.
pub const GB_UNL_WISDOM_TREE: i32 = 0x200;
/// `GB_UNL_PKJD`.
pub const GB_UNL_PKJD: i32 = 0x203;
/// `GB_UNL_NT_OLD_1`.
pub const GB_UNL_NT_OLD_1: i32 = 0x210;
/// `GB_UNL_NT_OLD_2`.
pub const GB_UNL_NT_OLD_2: i32 = 0x211;
/// `GB_UNL_NT_NEW`.
pub const GB_UNL_NT_NEW: i32 = 0x212;
/// `GB_UNL_BBD`.
pub const GB_UNL_BBD: i32 = 0x220;
/// `GB_UNL_HITEK`.
pub const GB_UNL_HITEK: i32 = 0x221;
/// `GB_UNL_LI_CHENG`.
pub const GB_UNL_LI_CHENG: i32 = 0x222;
/// `GB_UNL_GGB81`.
pub const GB_UNL_GGB81: i32 = 0x223;
/// `GB_UNL_SACHEN_MMC1`.
pub const GB_UNL_SACHEN_MMC1: i32 = 0x230;
/// `GB_UNL_SACHEN_MMC2`.
pub const GB_UNL_SACHEN_MMC2: i32 = 0x231;
/// `GB_UNL_SINTAX`.
pub const GB_UNL_SINTAX: i32 = 0x240;

/// `sizeof(struct GBCartridge)`: the number of header bytes `GBOverrideApplyDefaults` hashes.
pub const GBCARTRIDGE_SIZE: usize = 0x50;
/// ROM offset of `struct GBCartridge`.
pub const GBCARTRIDGE_OFFSET: usize = 0x100;

/// `enum GBModel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Model {
    /// Detect from the cartridge header/BIOS.
    AutoDetect = 0xFF,
    /// Original Game Boy.
    Dmg = 0x00,
    /// Super Game Boy.
    Sgb = 0x20,
    /// Game Boy Pocket.
    Mgb = 0x40,
    /// Super Game Boy 2.
    Sgb2 = 0x60,
    /// Game Boy Color.
    Cgb = 0x80,
    /// Super Game Boy Color.
    Scgb = 0xA0,
    /// Game Boy Advance in Game Boy mode.
    Agb = 0xC0,
}

impl Model {
    /// Converts the numeric `enum GBModel` value, or `None` if it is not a defined model.
    pub const fn from_raw(value: i32) -> Option<Self> {
        match value {
            0xFF => Some(Self::AutoDetect),
            0x00 => Some(Self::Dmg),
            0x20 => Some(Self::Sgb),
            0x40 => Some(Self::Mgb),
            0x60 => Some(Self::Sgb2),
            0x80 => Some(Self::Cgb),
            0xA0 => Some(Self::Scgb),
            0xC0 => Some(Self::Agb),
            _ => None,
        }
    }

    /// `GBNameToModel`: case-insensitive model spellings; unknown names autodetect.
    pub fn parse(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("DMG") || name.eq_ignore_ascii_case("GB") {
            Some(Self::Dmg)
        } else if name.eq_ignore_ascii_case("CGB") || name.eq_ignore_ascii_case("GBC") {
            Some(Self::Cgb)
        } else if name.eq_ignore_ascii_case("AGB") || name.eq_ignore_ascii_case("GBA") {
            Some(Self::Agb)
        } else if name.eq_ignore_ascii_case("SGB") {
            Some(Self::Sgb)
        } else if name.eq_ignore_ascii_case("MGB") {
            Some(Self::Mgb)
        } else if name.eq_ignore_ascii_case("SGB2") {
            Some(Self::Sgb2)
        } else if name.eq_ignore_ascii_case("SCGB") || name.eq_ignore_ascii_case("SGBC") {
            Some(Self::Scgb)
        } else {
            None
        }
    }

    /// `GBModelToName`; autodetection has no name and clears the key on save.
    pub const fn name(self) -> Option<&'static str> {
        match self {
            Self::Dmg => Some("DMG"),
            Self::Sgb => Some("SGB"),
            Self::Mgb => Some("MGB"),
            Self::Sgb2 => Some("SGB2"),
            Self::Cgb => Some("CGB"),
            Self::Agb => Some("AGB"),
            Self::Scgb => Some("SCGB"),
            Self::AutoDetect => None,
        }
    }
}

/// `struct GBCartridgeOverride`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Override {
    /// CRC32 of the 0x50-byte cartridge header.
    pub header_crc32: u32,
    /// Forced model, or [`Model::AutoDetect`].
    pub model: Model,
    /// Forced MBC type, or [`GB_MBC_AUTODETECT`].
    pub mbc: i32,
    /// Twelve palette entries as `0xAABBGGRR`; zero entries are ignored.
    pub colors: [u32; 12],
}

impl Override {
    /// An override for `header_crc32` with autodetection for every field.
    pub const fn new(header_crc32: u32) -> Self {
        Self {
            header_crc32,
            model: Model::AutoDetect,
            mbc: GB_MBC_AUTODETECT,
            colors: [0; 12],
        }
    }
}

/// `struct GBColorPreset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorPreset {
    /// Display name (`GBColorPreset.name`).
    pub name: &'static str,
    /// Twelve palette entries as `0xAABBGGRR`.
    pub colors: [u32; 12],
}

/// `enum GBColorLookup` flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorLookup(pub u8);

impl ColorLookup {
    /// `GB_COLORS_NONE`.
    pub const NONE: Self = Self(0);
    /// `GB_COLORS_CGB`.
    pub const CGB: Self = Self(1);
    /// `GB_COLORS_SGB`.
    pub const SGB: Self = Self(2);
    /// `GB_COLORS_SGB_CGB_FALLBACK`: SGB first, then CGB.
    pub const SGB_CGB_FALLBACK: Self = Self(3);
}

impl BitOr for ColorLookup {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// A key/value configuration with sections, standing in for `struct Configuration`.
///
/// The empty section name addresses the root table, matching the original's null section.
pub trait Config {
    /// Returns the value stored at `section`/`key`.
    fn get(&self, section: &str, key: &str) -> Option<&str>;
    /// Stores `value`, or removes the key when `value` is `None` (like `ConfigurationSetValue`
    /// with a null value). A missing section is not created for a removal.
    fn set(&mut self, section: &str, key: &str, value: Option<&str>);
    /// Removes `key` from `section` (`ConfigurationClearValue`).
    fn clear(&mut self, section: &str, key: &str) {
        self.set(section, key, None);
    }
    /// Stores a signed decimal value (`ConfigurationSetIntValue`).
    fn set_int(&mut self, section: &str, key: &str, value: i32) {
        let text = value.to_string();
        self.set(section, key, Some(&text));
    }
}

/// The emulator core pieces `overrides.c` reaches into.
pub trait Gb {
    /// The current `gb->model`.
    fn model(&self) -> Model;
    /// Sets `gb->model`.
    fn set_model(&mut self, model: Model);
    /// `gb->video.renderer->deinit` followed by `init(gb->model, gb->video.sgbBorders)`.
    fn reinitialize_renderer(&mut self);
    /// The current `gb->memory.mbcType`.
    fn mbc_type(&self) -> i32;
    /// Sets `gb->memory.mbcType`.
    fn set_mbc_type(&mut self, mbc: i32);
    /// `GBMBCInit(gb)`.
    fn reinitialize_mbc(&mut self);
    /// `GBVideoSetPalette(&gb->video, index, color)`.
    fn set_palette(&mut self, index: u32, color: u32);
    /// The ROM image, or `None` when `gb->memory.rom` is null.
    fn rom(&self) -> Option<&[u8]>;
}

/// `[gb.override.%08X]`.
fn section_name(header_crc32: u32) -> String {
    format!("gb.override.{header_crc32:08X}")
}

/// `GBOverrideColorFind`: copies the matching CGB/SGB palette into `override_`.
///
/// `order` is a [`ColorLookup`] mask; SGB entries are searched first, as in the original.
pub fn color_find(override_: &mut Override, order: ColorLookup) -> bool {
    if order.0 & ColorLookup::SGB.0 != 0 {
        for entry in SGB_OVERRIDES {
            if override_.header_crc32 == entry.header_crc32 {
                override_.colors = entry.colors;
                return true;
            }
        }
    }
    if order.0 & ColorLookup::CGB.0 != 0 {
        for entry in GBC_OVERRIDES {
            if override_.header_crc32 == entry.header_crc32 {
                override_.colors = entry.colors;
                return true;
            }
        }
    }
    false
}

/// `GBOverrideFind`: resets the override, looks the header CRC32 up in [`SHIPPED`], then layers
/// the `gb.override.<CRC>` configuration section on top.
///
/// Returns the C function's `found` flag: whether the shipped table matched, unless the
/// configuration section recognized a model (which replaces the flag) or a forceable field.
pub fn find(config: Option<&dyn Config>, override_: &mut Override) -> bool {
    override_.model = Model::AutoDetect;
    override_.mbc = GB_MBC_AUTODETECT;
    override_.colors = [0; 12];
    let mut found = false;

    for entry in SHIPPED {
        if override_.header_crc32 == entry.header_crc32 {
            *override_ = *entry;
            found = true;
            break;
        }
    }

    if let Some(config) = config {
        let outcome = apply_config(config, override_);
        // The C code assigns rather than OR-ing inside the model branch, so an unrecognized
        // model can hide a shipped match.
        found = if outcome.model_present {
            outcome.found
        } else {
            found || outcome.found
        };
    }
    found
}

/// The configuration half of `GBOverrideFind`.
///
/// Applies the `gb.override.<CRC>` section to `override_` without resetting it, and returns
/// whether the section forced any recognized field. This is the same block `find` layers over a
/// shipped match; an unrecognized `model` clears the flag, as in the original.
pub fn find_config(config: &dyn Config, override_: &mut Override) -> bool {
    apply_config(config, override_).found
}

struct ConfigApplication {
    found: bool,
    model_present: bool,
}

fn apply_config(config: &dyn Config, override_: &mut Override) -> ConfigApplication {
    let section = section_name(override_.header_crc32);
    let mut outcome = ConfigApplication {
        found: false,
        model_present: false,
    };

    if let Some(model) = config.get(&section, "model") {
        outcome.model_present = true;
        override_.model = Model::parse(model).unwrap_or(Model::AutoDetect);
        outcome.found = override_.model != Model::AutoDetect;
    }

    if let Some(mbc) = config.get(&section, "mbc")
        && let Some(parsed) = parse_c_unsigned(mbc, 0)
    {
        override_.mbc = parsed as u32 as i32;
        outcome.found = true;
    }

    for i in 0..12 {
        let key = format!("pal[{i}]");
        let Some(text) = config.get(&section, &key) else {
            continue;
        };
        let (mut value, mut end) = parse_strtoul(text, 10);
        if end == 1 && text.as_bytes().get(1) == Some(&b'x') {
            (value, end) = parse_strtoul(text, 16);
        }
        if end != text.len() {
            continue;
        }
        let value = (value as u32) | 0xFF00_0000;
        override_.colors[i] = value;
        if i < 8 {
            override_.colors[i + 4] = value;
        }
        if i < 4 {
            override_.colors[i + 8] = value;
        }
    }
    outcome
}

/// `GBOverrideSave`: writes the override into its `gb.override.<CRC>` section.
///
/// `model` and `mbc` are cleared when they are autodetected; a palette entry is only written
/// when its alpha byte is set, leaving any stale value alone otherwise.
pub fn save(config: &mut dyn Config, override_: &Override) {
    let section = section_name(override_.header_crc32);

    config.set(&section, "model", override_.model.name());

    for (i, &color) in override_.colors.iter().enumerate() {
        if color & 0xFF00_0000 != 0 {
            config.set_int(&section, &format!("pal[{i}]"), (color & 0x00FF_FFFF) as i32);
        }
    }

    if override_.mbc != GB_MBC_AUTODETECT {
        config.set_int(&section, "mbc", override_.mbc);
    } else {
        config.clear(&section, "mbc");
    }
}

/// `GBColorPresetList`.
pub fn color_presets() -> &'static [ColorPreset] {
    COLOR_PRESETS
}

/// `GBOverrideApply`: applies the model, MBC and palette overrides to the core.
pub fn apply(gb: &mut dyn Gb, override_: &Override) {
    if override_.model != Model::AutoDetect {
        gb.set_model(override_.model);
        gb.reinitialize_renderer();
    }

    if override_.mbc != GB_MBC_AUTODETECT {
        gb.set_mbc_type(override_.mbc);
        gb.reinitialize_mbc();
    }

    for (i, &color) in override_.colors.iter().enumerate() {
        if color & 0xFF00_0000 == 0 {
            continue;
        }
        gb.set_palette(i as u32, color);
        if i < 8 {
            gb.set_palette((i + 4) as u32, color);
        }
        if i < 4 {
            gb.set_palette((i + 8) as u32, color);
        }
    }
}

/// `GBOverrideApplyDefaults`: hashes the cartridge header and applies the shipped override.
///
/// A ROM shorter than the header cannot be hashed and leaves the core untouched.
pub fn apply_defaults(gb: &mut dyn Gb) {
    let Some(rom) = gb.rom() else {
        return;
    };
    let Some(header) = rom.get(GBCARTRIDGE_OFFSET..GBCARTRIDGE_OFFSET + GBCARTRIDGE_SIZE) else {
        return;
    };
    let mut override_ = Override::new(do_crc32(header));
    if find(None, &mut override_) {
        apply(gb, &override_);
    }
}

/// `doCrc32` from `src/util/crc32.c`: the standard reflected CRC-32 with `0` as the seed.
fn do_crc32(data: &[u8]) -> u32 {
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

/// In-memory [`Config`] with an INI loader matching mGBA's inih configuration.
///
/// The parser reproduces the inih defaults mGBA builds with: `;`/`#` line comments, `;` inline
/// comments after whitespace, `=`/`:` separators, whitespace trimming, indented continuation
/// lines, a UTF-8 BOM on the first line, 199-byte read chunks, 127-byte section/key truncation,
/// and duplicate keys overwriting earlier values.
#[derive(Clone, Debug, Default)]
pub struct IniConfig {
    root: HashMap<String, String>,
    sections: HashMap<String, HashMap<String, String>>,
}

impl IniConfig {
    /// Creates an empty configuration.
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops every section and root key.
    pub fn clear(&mut self) {
        self.root.clear();
        self.sections.clear();
    }

    /// Loads `text` with the same clearing and error semantics as `ConfigurationReadVFile`.
    ///
    /// The configuration is cleared before parsing. `false` means at least one line was
    /// malformed; the keys parsed before and after the bad line are still present.
    pub fn parse(&mut self, text: &str) -> bool {
        self.clear();
        let bytes = text.as_bytes();
        let mut section = String::new();
        let mut prev_name: Vec<u8> = Vec::new();
        let mut error = false;
        let mut first_chunk = true;
        let mut position = 0;

        while position < bytes.len() {
            // VFileReadline: at most INI_MAX_LINE - 1 = 199 bytes, stopping after a newline.
            let limit = (position + 199).min(bytes.len());
            let mut end = position;
            while end < limit {
                let byte = bytes[end];
                end += 1;
                if byte == b'\n' {
                    break;
                }
            }
            let chunk = &bytes[position..end];
            position = end;

            // The C parser works on NUL-terminated lines.
            let chunk = match chunk.iter().position(|&byte| byte == 0) {
                Some(nul) => &chunk[..nul],
                None => chunk,
            };

            let mut line = chunk;
            if first_chunk && line.starts_with(&[0xEF, 0xBB, 0xBF]) {
                line = &line[3..];
            }
            first_chunk = false;

            let leading_whitespace = line.first().is_some_and(|&byte| is_c_space(byte));
            let start = line
                .iter()
                .position(|&byte| !is_c_space(byte))
                .unwrap_or(line.len());
            let mut end_trimmed = line.len();
            while end_trimmed > start && is_c_space(line[end_trimmed - 1]) {
                end_trimmed -= 1;
            }
            let content = &line[start..end_trimmed];

            if content.is_empty() {
                continue;
            }
            if matches!(content[0], b';' | b'#') {
                continue;
            }
            if !prev_name.is_empty() && leading_whitespace && !line.is_empty() {
                // Continuation of the previous key.
                self.insert(&section, &prev_name, content);
                continue;
            }
            if content[0] == b'[' {
                let stop = find_chars_or_comment(&content[1..], b"]");
                if stop < content.len() - 1 && content[1 + stop] == b']' {
                    let inner = &content[1..1 + stop];
                    let len = inner.len().min(127);
                    section = String::from_utf8_lossy(&inner[..len]).into_owned();
                    prev_name.clear();
                } else {
                    error = true;
                }
                continue;
            }

            let stop = find_chars_or_comment(content, b"=:");
            if stop < content.len() && matches!(content[stop], b'=' | b':') {
                let mut name_end = stop;
                while name_end > 0 && is_c_space(content[name_end - 1]) {
                    name_end -= 1;
                }
                let name = &content[..name_end];
                let mut value = &content[stop + 1..];
                let comment = find_chars_or_comment(value, b"");
                value = &value[..comment];
                let value_start = value
                    .iter()
                    .position(|&byte| !is_c_space(byte))
                    .unwrap_or(value.len());
                let mut value_end = value.len();
                while value_end > value_start && is_c_space(value[value_end - 1]) {
                    value_end -= 1;
                }
                let value = &value[value_start..value_end];

                self.insert(&section, name, value);
                let len = name.len().min(127);
                prev_name.clear();
                prev_name.extend_from_slice(&name[..len]);
            } else {
                error = true;
            }
        }

        !error
    }

    fn insert(&mut self, section: &str, key: &[u8], value: &[u8]) {
        let key = String::from_utf8_lossy(key).into_owned();
        let value = String::from_utf8_lossy(value).into_owned();
        if section.is_empty() {
            self.root.insert(key, value);
        } else {
            self.sections
                .entry(section.to_owned())
                .or_default()
                .insert(key, value);
        }
    }
}

impl Config for IniConfig {
    fn get(&self, section: &str, key: &str) -> Option<&str> {
        if section.is_empty() {
            self.root.get(key).map(String::as_str)
        } else {
            self.sections.get(section)?.get(key).map(String::as_str)
        }
    }

    fn set(&mut self, section: &str, key: &str, value: Option<&str>) {
        let Some(value) = value else {
            if section.is_empty() {
                self.root.remove(key);
            } else if let Some(section) = self.sections.get_mut(section) {
                section.remove(key);
            }
            return;
        };
        if section.is_empty() {
            self.root.insert(key.to_owned(), value.to_owned());
        } else {
            self.sections
                .entry(section.to_owned())
                .or_default()
                .insert(key.to_owned(), value.to_owned());
        }
    }
}

/// `isspace` in the C locale, as used by inih and `strtoul`.
fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// inih's `find_chars_or_comment`: stop at any byte in `chars`, or at an inline `;` that follows
/// whitespace. Returns the index of the stop byte, or the slice length.
fn find_chars_or_comment(bytes: &[u8], chars: &[u8]) -> usize {
    let mut was_space = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if chars.contains(&byte) {
            return index;
        }
        if was_space && byte == b';' {
            return index;
        }
        was_space = is_c_space(byte);
    }
    bytes.len()
}

/// The largest value the C `unsigned long` of the target build can hold.
///
/// mGBA is routinely built with MSVC, where `long` is 32-bit even on x64; elsewhere it is the
/// pointer width.
const C_ULONG_MAX: u64 = if cfg!(windows) || cfg!(target_pointer_width = "32") {
    u32::MAX as u64
} else {
    u64::MAX
};

fn digit_value(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a') as u32 + 10),
        b'A'..=b'F' => Some((byte - b'A') as u32 + 10),
        _ => None,
    }
}

/// Parses the leading number of `text` like `strtoul(text, &end, base)`.
///
/// Returns the value (saturated to [`C_ULONG_MAX`]) and the index where conversion stopped. When
/// no digits are present the original leaves `end` at the start of the string, so `(0, 0)` is
/// returned even if whitespace or a sign was skipped.
fn parse_strtoul(text: &str, base: u32) -> (u64, usize) {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }

    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }

    let has_prefix_digits = |start: usize| {
        start + 1 < bytes.len() && bytes[start] == b'0' && matches!(bytes[start + 1], b'x' | b'X')
    };
    let mut base = base;
    if base == 0 {
        if index < bytes.len() && bytes[index] == b'0' {
            if has_prefix_digits(index)
                && index + 2 < bytes.len()
                && digit_value(bytes[index + 2]).is_some()
            {
                base = 16;
                index += 2;
            } else {
                base = 8;
            }
        } else {
            base = 10;
        }
    } else if base == 16
        && has_prefix_digits(index)
        && index + 2 < bytes.len()
        && digit_value(bytes[index + 2]).is_some()
    {
        index += 2;
    }

    let digits_start = index;
    let mut value: u64 = 0;
    let mut overflow = false;
    while index < bytes.len() {
        let Some(digit) = digit_value(bytes[index]) else {
            break;
        };
        if digit >= base {
            break;
        }
        if !overflow {
            match value
                .checked_mul(base as u64)
                .and_then(|v| v.checked_add(digit as u64))
            {
                Some(next) if next <= C_ULONG_MAX => value = next,
                _ => {
                    overflow = true;
                    value = C_ULONG_MAX;
                }
            }
        }
        index += 1;
    }

    if index == digits_start {
        return (0, 0);
    }
    if negative {
        if overflow {
            (C_ULONG_MAX, index)
        } else {
            (value.wrapping_neg() & C_ULONG_MAX, index)
        }
    } else {
        (value, index)
    }
}

/// Parses a complete `strtoul` argument, failing when trailing characters remain.
///
/// An empty string parses as zero, matching the original's `end && !*end` check after `strtoul`.
fn parse_c_unsigned(text: &str, base: u32) -> Option<u64> {
    let (value, end) = parse_strtoul(text, base);
    if end == text.len() { Some(value) } else { None }
}
