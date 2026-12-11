#![forbid(unsafe_code)]
//! Safe Rust port of mGBA's SFO writer (`src/util/sfo.c`).
//!
//! [`Sfo::new`] mirrors C `SfoInit`, seeding the table with the same nineteen
//! default entries. [`Sfo::add_str`], [`Sfo::add_u32`] and [`Sfo::set_title`] mirror
//! the C setters: an existing entry keeps its reserved size but takes the new type and
//! value, and `set_title` writes both `TITLE` and `STITLE`.
//!
//! [`Sfo::to_bytes`] mirrors `SfoWrite`: entries are sorted by name (bytewise, like the
//! C `qsort`/`strcmp`), the header and entry table point into an aligned key block and
//! an aligned data block, and strings are zero padded to their reserved size. The C
//! version writes to a `VFile`; here the output is an owned buffer, with
//! [`Sfo::write_to`] for any [`std::io::Write`] sink.
//!
//! Strings are byte strings exactly as in C; no encoding conversion happens on the
//! way out. Names and values must not contain interior NUL bytes, which C strings
//! cannot represent.

use std::collections::BTreeMap;
use std::io::Write;

/// `PSF_MAGIC`, stored little-endian (the bytes are `\0PSF`).
const PSF_MAGIC: u32 = 0x4653_5000;
/// `PSF_VERSION`.
const PSF_VERSION: u32 = 0x0000_0101;

/// `sizeof(struct SfoHeader)`.
const HEADER_SIZE: u32 = 20;
/// `sizeof(struct SfoEntry)`: `u16`, two `u8`s, and three `u32`s.
const ENTRY_SIZE: u32 = 16;

/// `PSF_TYPE_STR`.
const TYPE_STR: u8 = 2;
/// `PSF_TYPE_U32`.
const TYPE_U32: u8 = 4;

/// C `ALIGN4`.
fn align4(value: u32) -> u32 {
    value.wrapping_add(3) & !3
}

/// The type byte stored in an `SfoEntry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Str,
    U32,
}

impl Kind {
    fn type_byte(self) -> u8 {
        match self {
            Kind::Str => TYPE_STR,
            Kind::U32 => TYPE_U32,
        }
    }
}

/// Stored data of a value.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Str(String),
    U32(u32),
}

/// One table value. `size` is the C `SfoEntryContainer::size` reservation: zero means
/// "derive it while writing" (string length plus NUL, or 4 for a `u32`).
#[derive(Clone, Debug)]
struct Entry {
    kind: Kind,
    size: u32,
    value: Value,
}

enum DefaultValue {
    Str(&'static str),
    U32(u32),
}

/// `sfoDefaults` from `sfo.c`, in declaration order.
const DEFAULTS: &[(&str, DefaultValue, u32)] = &[
    ("APP_VER", DefaultValue::Str("00.00"), 0),
    ("ATTRIBUTE", DefaultValue::U32(0x8000), 0),
    ("ATTRIBUTE2", DefaultValue::U32(0), 0),
    ("ATTRIBUTE_MINOR", DefaultValue::U32(0x10), 0),
    ("BOOT_FILE", DefaultValue::Str(""), 0x20),
    ("CATEGORY", DefaultValue::Str("gd"), 0),
    ("CONTENT_ID", DefaultValue::Str(""), 0x30),
    ("EBOOT_APP_MEMSIZE", DefaultValue::U32(0), 0),
    ("EBOOT_ATTRIBUTE", DefaultValue::U32(0), 0),
    ("EBOOT_PHY_MEMSIZE", DefaultValue::U32(0), 0),
    ("LAREA_TYPE", DefaultValue::U32(0), 0),
    ("NP_COMMUNICATION_ID", DefaultValue::Str(""), 0x10),
    ("PARENTAL_LEVEL", DefaultValue::U32(0), 0),
    ("PSP2_DISP_VER", DefaultValue::Str("00.000"), 0),
    ("PSP2_SYSTEM_VER", DefaultValue::U32(0), 0),
    ("STITLE", DefaultValue::Str("Homebrew"), 52),
    ("TITLE", DefaultValue::Str("Homebrew"), 0x80),
    ("TITLE_ID", DefaultValue::Str("ABCD99999"), 0),
    ("VERSION", DefaultValue::Str("00.00"), 0),
];

/// An ordered SFO table, owning all of its strings.
#[derive(Clone, Debug)]
pub struct Sfo {
    entries: BTreeMap<String, Entry>,
}

impl Default for Sfo {
    fn default() -> Self {
        Self::new()
    }
}

impl Sfo {
    /// C `SfoInit`: an empty table populated with the default entries.
    pub fn new() -> Self {
        let mut entries = BTreeMap::new();
        for (name, value, size) in DEFAULTS {
            let (kind, value) = match value {
                DefaultValue::Str(value) => (Kind::Str, Value::Str((*value).to_owned())),
                DefaultValue::U32(value) => (Kind::U32, Value::U32(*value)),
            };
            entries.insert(
                (*name).to_owned(),
                Entry {
                    kind,
                    size: *size,
                    value,
                },
            );
        }
        Self { entries }
    }

    /// C `SfoAddStrValue`: set `name` to `value`, creating it with an unreserved size
    /// if needed. An existing entry keeps its reserved size.
    pub fn add_str(&mut self, name: &str, value: &str) -> bool {
        let entry = self.entries.entry(name.to_owned()).or_insert_with(|| Entry {
            kind: Kind::Str,
            size: 0,
            value: Value::Str(String::new()),
        });
        entry.kind = Kind::Str;
        entry.value = Value::Str(value.to_owned());
        true
    }

    /// C `SfoAddU32Value`: set `name` to a little-endian `u32`, creating it with an
    /// unreserved size if needed. An existing entry keeps its reserved size.
    pub fn add_u32(&mut self, name: &str, value: u32) -> bool {
        let entry = self.entries.entry(name.to_owned()).or_insert_with(|| Entry {
            kind: Kind::U32,
            size: 0,
            value: Value::U32(0),
        });
        entry.kind = Kind::U32;
        entry.value = Value::U32(value);
        true
    }

    /// C `SfoSetTitle`: set both `TITLE` and `STITLE`.
    pub fn set_title(&mut self, title: &str) -> bool {
        self.add_str("TITLE", title) && self.add_str("STITLE", title)
    }

    /// C `SfoDeinit` (via `HashTableClear`): drop every entry, including the defaults.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// C `HashTableSize`: the number of distinct entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// C `SfoWrite`: serialize the table, or return `None` when it is empty (the C
    /// function returns `false` without writing anything).
    pub fn to_bytes(&self) -> Option<Vec<u8>> {
        if self.entries.is_empty() {
            return None;
        }

        struct Prepared<'a> {
            name: &'a str,
            kind: Kind,
            size: u32,
            value: &'a Value,
        }

        let mut prepared = Vec::with_capacity(self.entries.len());
        let mut keys_size: u32 = 0;
        let mut data_size: u32 = 0;
        // BTreeMap iterates in bytewise name order, the same order the C `qsort` with
        // `strcmp` produces.
        for (name, entry) in &self.entries {
            let mut size = entry.size;
            if size == 0 {
                size = match &entry.value {
                    Value::Str(value) => (value.len() as u32).wrapping_add(1),
                    Value::U32(_) => 4,
                };
            }
            keys_size = keys_size.wrapping_add((name.len() as u32).wrapping_add(1));
            data_size = data_size.wrapping_add(align4(size));
            prepared.push(Prepared {
                name,
                kind: entry.kind,
                size,
                value: &entry.value,
            });
        }
        keys_size = align4(keys_size);

        let count = self.entries.len() as u32;
        let entries_size = count.wrapping_mul(ENTRY_SIZE);
        let key_table = HEADER_SIZE.wrapping_add(entries_size);
        let value_table = key_table.wrapping_add(keys_size);

        let mut entries_bytes = Vec::with_capacity(entries_size as usize);
        let mut keys = vec![0u8; keys_size as usize];
        let mut data = vec![0u8; data_size as usize];
        let mut key_cursor: u32 = 0;
        let mut data_cursor: u32 = 0;

        for prepared in &prepared {
            let name = prepared.name.as_bytes();

            entries_bytes.extend_from_slice(&(key_cursor as u16).to_le_bytes());
            entries_bytes.push(4); // entries[i].alignment
            entries_bytes.push(prepared.kind.type_byte());
            let (value_size, total_size) = match prepared.value {
                Value::U32(_) => (4, 4),
                Value::Str(value) => (
                    (value.len() as u32).wrapping_add(1),
                    align4(prepared.size),
                ),
            };
            entries_bytes.extend_from_slice(&value_size.to_le_bytes());
            entries_bytes.extend_from_slice(&total_size.to_le_bytes());
            entries_bytes.extend_from_slice(&data_cursor.to_le_bytes());

            let key_start = key_cursor as usize;
            keys[key_start..key_start + name.len()].copy_from_slice(name);
            key_cursor = key_cursor.wrapping_add((name.len() as u32).wrapping_add(1));

            let data_start = data_cursor as usize;
            match prepared.value {
                Value::U32(value) => {
                    data[data_start..data_start + 4].copy_from_slice(&value.to_le_bytes());
                    data_cursor = data_cursor.wrapping_add(4);
                }
                Value::Str(value) => {
                    // strncpy into a zeroed slot, capped at the reserved size.
                    let copy_len = value.len().min(prepared.size as usize);
                    data[data_start..data_start + copy_len]
                        .copy_from_slice(&value.as_bytes()[..copy_len]);
                    data_cursor = data_cursor.wrapping_add(align4(prepared.size));
                }
            }
        }

        let mut out = Vec::with_capacity(
            HEADER_SIZE as usize + entries_bytes.len() + keys.len() + data.len(),
        );
        out.extend_from_slice(&PSF_MAGIC.to_le_bytes());
        out.extend_from_slice(&PSF_VERSION.to_le_bytes());
        out.extend_from_slice(&key_table.to_le_bytes());
        out.extend_from_slice(&value_table.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&entries_bytes);
        out.extend_from_slice(&keys);
        out.extend_from_slice(&data);
        Some(out)
    }

    /// C `SfoWrite` against a writer: serialize and write everything. Returns `false`
    /// for an empty table or an I/O error.
    pub fn write_to<W: Write>(&self, writer: &mut W) -> bool {
        match self.to_bytes() {
            Some(bytes) => writer.write_all(&bytes).is_ok(),
            None => false,
        }
    }
}
