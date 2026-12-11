//! Differential tests against the C original in `src/core/library.c`.
//!
//! The oracle builds its index in SQLite from real directory trees while a fake `struct mCore`
//! supplies platform detection and checksums. The Rust side scans the same trees through
//! [`library::fs::StdFs`] and the equivalent [`RomProbe`]. Entry lists are compared field by
//! field, in order.

use std::ffi::{CStr, CString, c_char, c_void};
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::ptr;

use library::fs::StdFs;
use library::{Constraints, Library, MODEL_UNKNOWN, Platform, RomMetadata, RomProbe, crc32};
use mgba_util::vfs::VFile;

#[repr(C)]
struct OracleConstraints {
    base: *const c_char,
    filename: *const c_char,
    platform: i32,
    platform_models: i32,
    filesize: i64,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
    internal_code: *const c_char,
}

unsafe extern "C" {
    fn oracle_new() -> *mut c_void;
    fn oracle_free(library: *mut c_void);
    fn oracle_load_directory(library: *mut c_void, base: *const c_char, recursive: i32);
    fn oracle_clear(library: *mut c_void);
    fn oracle_count(library: *mut c_void, constraints: *const OracleConstraints) -> usize;
    fn oracle_dump(
        library: *mut c_void,
        num_entries: usize,
        offset: usize,
        constraints: *const OracleConstraints,
    ) -> *mut c_char;
    fn oracle_free_string(string: *mut c_char);
    fn oracle_open(
        library: *mut c_void,
        constraints: *const OracleConstraints,
        length: *mut usize,
    ) -> *mut c_void;
}

struct Oracle(*mut c_void);

impl Oracle {
    fn new() -> Self {
        Self(unsafe { oracle_new() })
    }

    fn load_directory(&mut self, base: &str, recursive: bool) {
        let base = CString::new(base).expect("path");
        unsafe { oracle_load_directory(self.0, base.as_ptr(), recursive as i32) }
    }

    fn clear(&mut self) {
        unsafe { oracle_clear(self.0) }
    }

    fn count(&self, constraints: &Constraints) -> usize {
        let constraints = ConstraintsFfi::new(constraints);
        unsafe { oracle_count(self.0, constraints.ptr()) }
    }

    fn dump(&self, num: usize, offset: usize, constraints: &Constraints) -> String {
        let constraints = ConstraintsFfi::new(constraints);
        let dump = unsafe { oracle_dump(self.0, num, offset, constraints.ptr()) };
        if dump.is_null() {
            return String::new();
        }
        let text = unsafe { CStr::from_ptr(dump) }
            .to_string_lossy()
            .into_owned();
        unsafe { oracle_free_string(dump) };
        text
    }

    fn open(&self, constraints: &Constraints) -> Option<Vec<u8>> {
        let constraints = ConstraintsFfi::new(constraints);
        let mut length = 0usize;
        let data = unsafe { oracle_open(self.0, constraints.ptr(), &mut length) };
        if data.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length) }.to_vec();
        unsafe { oracle_free_string(data.cast::<c_char>()) };
        Some(bytes)
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_free(self.0) }
    }
}

/// Mirrors `struct OracleConstraints`. The sentinels `platform = -1` and `platform_models = -1`
/// turn those conditions off, exactly as the C `_bindConstraints` does.
struct ConstraintsFfi {
    _base: Option<CString>,
    _filename: Option<CString>,
    _internal_code: Option<CString>,
    raw: OracleConstraints,
}

impl ConstraintsFfi {
    fn new(constraints: &Constraints) -> Self {
        let mut ffi = Self {
            _base: None,
            _filename: None,
            _internal_code: None,
            raw: OracleConstraints {
                base: ptr::null(),
                filename: ptr::null(),
                platform: -1,
                platform_models: MODEL_UNKNOWN,
                filesize: constraints.filesize as i64,
                crc32: constraints.crc32,
                md5: constraints.md5,
                sha1: constraints.sha1,
                internal_code: ptr::null(),
            },
        };
        if let Some(platform) = constraints.platform {
            ffi.raw.platform = platform.as_i32();
        }
        if let Some(models) = constraints.platform_models {
            ffi.raw.platform_models = models;
        }
        if let Some(base) = &constraints.base {
            ffi._base = Some(CString::new(base.as_str()).expect("base"));
            ffi.raw.base = ffi._base.as_ref().unwrap().as_ptr();
        }
        if let Some(filename) = &constraints.filename {
            ffi._filename = Some(CString::new(filename.as_str()).expect("filename"));
            ffi.raw.filename = ffi._filename.as_ref().unwrap().as_ptr();
        }
        if !constraints.internal_code.is_empty() {
            ffi._internal_code =
                Some(CString::new(constraints.internal_code.as_str()).expect("code"));
            ffi.raw.internal_code = ffi._internal_code.as_ref().unwrap().as_ptr();
        }
        ffi
    }

    fn ptr(&self) -> *const OracleConstraints {
        &self.raw
    }
}

/// Fake `mCoreFindVF`: `GBA` magic selects GBA, `GB` magic selects GB, nothing else is a ROM.
struct TestProbe;

impl RomProbe for TestProbe {
    fn probe(&self, file: &mut dyn VFile) -> Option<RomMetadata> {
        let size = file.size().ok()?;
        let mut header = [0u8; 0x150];
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut filled = 0;
        while filled < header.len() {
            let read = file.read(&mut header[filled..]).ok()?;
            if read == 0 {
                break;
            }
            filled += read;
        }
        let platform = if filled >= 3 && &header[..3] == b"GBA" {
            Platform::Gba
        } else if filled >= 2 && &header[..2] == b"GB" {
            Platform::Gb
        } else {
            return None;
        };

        file.seek(SeekFrom::Start(0)).ok()?;
        let mut data = vec![0u8; usize::try_from(size).unwrap_or(usize::MAX)];
        let mut got = 0;
        while got < data.len() {
            let read = file.read(&mut data[got..]).ok()?;
            if read == 0 {
                break;
            }
            got += read;
        }
        data.truncate(got);

        let code_offset = match platform {
            Platform::Gba => 0xAC,
            Platform::Gb => 0x13F,
        };
        let mut code = [0u8; 4];
        if data.len() >= code_offset + 4 {
            code.copy_from_slice(&data[code_offset..code_offset + 4]);
        }
        let end = code
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(code.len());
        let system = match platform {
            Platform::Gba => "GBA",
            Platform::Gb => "GB",
        };
        let code = String::from_utf8_lossy(&code[..end]);
        Some(RomMetadata {
            platform,
            internal_code: format!("{system}-{code}"),
            crc32: crc32(&data),
            md5: mgba_util::md5::digest(&data),
            sha1: mgba_util::sha1::digest(&data),
            models: None,
        })
    }
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mgba-library-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ascii_code(rng: &mut Rng) -> [u8; 4] {
    let mut code = [0u8; 4];
    for byte in &mut code {
        *byte = b'A' + (rng.next() % 26) as u8;
    }
    code
}

fn random_bytes(rng: &mut Rng, length: usize) -> Vec<u8> {
    let mut data = Vec::with_capacity(length);
    while data.len() < length {
        data.extend_from_slice(&rng.next().to_le_bytes());
    }
    data.truncate(length);
    data
}

/// Builds a file's contents. ROM magic lands at the start; the internal code is printable so the
/// C and Rust sides agree on the stored text.
fn make_content(rng: &mut Rng) -> Vec<u8> {
    match rng.below(6) {
        0 => {
            // GBA ROM
            let length = 0x150 + rng.below(0x400);
            let mut data = random_bytes(rng, length);
            data[..3].copy_from_slice(b"GBA");
            let code = ascii_code(rng);
            data[0xAC..0xB0].copy_from_slice(&code);
            data
        }
        1 => {
            // GB ROM
            let length = 0x150 + rng.below(0x400);
            let mut data = random_bytes(rng, length);
            data[..2].copy_from_slice(b"GB");
            let code = ascii_code(rng);
            data[0x13F..0x143].copy_from_slice(&code);
            data
        }
        2 => {
            // GBA magic, too short for an internal code
            let length = 3 + rng.below(0x20);
            let mut data = random_bytes(rng, length);
            data[..3].copy_from_slice(b"GBA");
            data
        }
        3 => {
            // Not a ROM: evade both magic sequences.
            let length = rng.below(0x200);
            let mut data = random_bytes(rng, length);
            if let Some(first) = data.first_mut() {
                *first = b'X';
            }
            data
        }
        4 => Vec::new(),
        _ => {
            let length = rng.below(0x100);
            let mut data = random_bytes(rng, length);
            if let Some(first) = data.first_mut() {
                *first = b'X';
            }
            data
        }
    }
}

const EXTENSIONS: [&str; 7] = ["gba", "gb", "bin", "txt", "", "GB", "zip"];
const DIRECTORIES: [&str; 7] = [
    "a",
    "b",
    "a/sub",
    "b/deep",
    "b/deep/more",
    ".hidden",
    // A directory whose name looks like a ROM is still a directory: opening it as a file fails
    // and the scan descends into it.
    "rom.gba",
];

fn write_tree(root: &Path, rng: &mut Rng) -> Vec<PathBuf> {
    for directory in DIRECTORIES {
        std::fs::create_dir_all(root.join(directory)).expect("create directory");
    }
    let mut written = Vec::new();
    // Top-level files exercise a non-recursive scan; the rest live in subdirectories.
    for index in 0..3 {
        let extension = EXTENSIONS[rng.below(EXTENSIONS.len())];
        let name = if extension.is_empty() {
            format!("top{index}")
        } else {
            format!("top{index}.{extension}")
        };
        let path = root.join(name);
        let content = make_content(rng);
        std::fs::write(&path, &content).expect("write top-level file");
        written.push(path);
    }
    let nested = root.join("rom.gba").join("inside.gba");
    let content = make_content(rng);
    std::fs::write(&nested, &content).expect("write nested file");
    written.push(nested);

    let count = 8 + rng.below(8);
    for index in 0..count {
        let directory = DIRECTORIES[rng.below(DIRECTORIES.len())];
        let extension = EXTENSIONS[rng.below(EXTENSIONS.len())];
        let name = if extension.is_empty() {
            format!("f{index}")
        } else {
            format!("f{index}.{extension}")
        };
        let path = root.join(directory).join(name);
        let content = make_content(rng);
        std::fs::write(&path, &content).expect("write file");
        written.push(path);
    }

    // Duplicate content: the library stores one ROM row and two paths for it.
    if let Some(source) = written.first() {
        let content = std::fs::read(source).expect("read duplicate source");
        if !content.is_empty() {
            let duplicate = root.join("b").join("duplicate.gba");
            std::fs::write(&duplicate, &content).expect("write duplicate");
            written.push(duplicate);
            let nested = root.join("a/sub").join("duplicate.gb");
            std::fs::write(&nested, &content).expect("write nested duplicate");
            written.push(nested);
        }
    }

    // The index is unique on (path, rootid) where `path` is the bare file name, so a second
    // file with the same name in another subdirectory of the same root is ignored. Different
    // contents also exercise ROM de-duplication separately.
    let mut content = make_content(rng);
    if content.is_empty() {
        content.push(b'X');
    }
    std::fs::write(root.join("a").join("same.gba"), &content).expect("write same.gba");
    let mut other = make_content(rng);
    if other.is_empty() {
        other.push(b'Y');
    }
    std::fs::write(root.join("b").join("same.gba"), &other).expect("write other same.gba");

    // Hidden files are still probed; `name[0] != '.'` only guards recursion.
    let hidden = root.join(".hidden.gba");
    if let Some(source) = written.first() {
        let content = std::fs::read(source).expect("read hidden source");
        std::fs::write(&hidden, &content).expect("write hidden file");
    }
    written
}

fn base_string(root: &Path) -> String {
    root.to_string_lossy().into_owned()
}

fn dump(library: &Library, limit: usize, offset: usize, constraints: &Constraints) -> String {
    let entries = library.entries(limit, offset, Some(constraints));
    let mut out = String::new();
    for entry in entries {
        out.push_str(&entry.base);
        out.push('\t');
        out.push_str(&entry.filename);
        out.push_str(&format!(
            "\t{}\t{}\t{}\t{}\t{}",
            entry.platform.as_i32(),
            entry.platform_models,
            entry.filesize,
            entry.crc32,
            hex(&entry.md5)
        ));
        out.push('\t');
        out.push_str(&hex(&entry.sha1));
        out.push_str(&format!(
            "\t{}\t{}\t{}\n",
            entry.internal_code,
            entry.internal_title,
            entry.title.unwrap_or_default()
        ));
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn all() -> Constraints {
    Constraints::default()
}

fn compare(seed: u64, recursive: bool) {
    let temp = TempDir::new(if recursive { "recursive" } else { "flat" });
    let mut rng = Rng::new(seed);
    write_tree(temp.path(), &mut rng);
    let base = base_string(temp.path());

    let mut oracle = Oracle::new();
    oracle.load_directory(&base, recursive);

    let mut library = Library::new();
    library.load_directory(&StdFs, &TestProbe, &base, recursive);

    let expected = oracle.dump(0, 0, &all());
    let actual = dump(&library, 0, 0, &all());
    if expected != actual {
        let left: Vec<&str> = expected.lines().collect();
        let right: Vec<&str> = actual.lines().collect();
        let mut shown = 0;
        for index in 0..left.len().max(right.len()) {
            let a = left.get(index);
            let b = right.get(index);
            if a != b {
                eprintln!("line {index}:\n  oracle {a:?}\n  rust   {b:?}");
                shown += 1;
                if shown > 8 {
                    break;
                }
            }
        }
        panic!(
            "seed {seed} recursive {recursive}: {} vs {} lines",
            left.len(),
            right.len()
        );
    }
    assert_eq!(oracle.count(&all()), library.count(Some(&all())));
}

#[test]
fn recursive_scan_matches_oracle() {
    for seed in 0..12 {
        compare(seed, true);
    }
}

#[test]
fn flat_scan_matches_oracle() {
    for seed in 0..12 {
        compare(seed, false);
    }
}

#[test]
fn duplicate_scans_and_clear_match_oracle() {
    let temp = TempDir::new("duplicates");
    let mut rng = Rng::new(99);
    write_tree(temp.path(), &mut rng);
    let base = base_string(temp.path());

    let mut oracle = Oracle::new();
    let mut library = Library::new();
    for _ in 0..2 {
        oracle.load_directory(&base, true);
        library.load_directory(&StdFs, &TestProbe, &base, true);
    }
    assert_eq!(oracle.dump(0, 0, &all()), dump(&library, 0, 0, &all()));
    assert_eq!(oracle.count(&all()), library.count(Some(&all())));

    oracle.clear();
    library.clear();
    assert_eq!(oracle.count(&all()), 0);
    assert_eq!(library.count(Some(&all())), 0);
    assert!(library.entries(0, 0, None).is_empty());

    for _ in 0..2 {
        oracle.load_directory(&base, true);
        library.load_directory(&StdFs, &TestProbe, &base, true);
    }
    assert_eq!(oracle.dump(0, 0, &all()), dump(&library, 0, 0, &all()));
}

#[test]
fn filters_and_paging_match_oracle() {
    let temp = TempDir::new("filters");
    let mut rng = Rng::new(7);
    write_tree(temp.path(), &mut rng);
    let base = base_string(temp.path());

    let mut oracle = Oracle::new();
    oracle.load_directory(&base, true);
    let mut library = Library::new();
    library.load_directory(&StdFs, &TestProbe, &base, true);

    let entries = library.entries(0, 0, None);
    assert!(!entries.is_empty());

    let mut constraints = vec![all()];
    for entry in &entries {
        constraints.push(Constraints {
            base: Some(entry.base.clone()),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            filename: Some(entry.filename.clone()),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            platform: Some(entry.platform),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            filesize: entry.filesize,
            ..Constraints::default()
        });
        constraints.push(Constraints {
            crc32: entry.crc32,
            ..Constraints::default()
        });
        constraints.push(Constraints {
            md5: entry.md5,
            ..Constraints::default()
        });
        constraints.push(Constraints {
            sha1: entry.sha1,
            ..Constraints::default()
        });
        constraints.push(Constraints {
            internal_code: entry.internal_code.clone(),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            platform_models: Some(0),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            platform_models: Some(1),
            ..Constraints::default()
        });
        constraints.push(Constraints {
            base: Some(entry.base.clone()),
            filename: Some(entry.filename.clone()),
            ..Constraints::default()
        });
    }

    for constraint in &constraints {
        assert_eq!(
            oracle.count(constraint),
            library.count(Some(constraint)),
            "count for {constraint:?}"
        );
        for limit in [0, 1, 3, 100] {
            for offset in [0, 1, 5] {
                assert_eq!(
                    oracle.dump(limit, offset, constraint),
                    dump(&library, limit, offset, constraint),
                    "dump for {constraint:?} limit {limit} offset {offset}"
                );
            }
        }
    }
}

#[test]
fn open_matches_oracle() {
    let temp = TempDir::new("open");
    let mut rng = Rng::new(1234);
    write_tree(temp.path(), &mut rng);
    let base = base_string(temp.path());

    let mut oracle = Oracle::new();
    oracle.load_directory(&base, true);
    let mut library = Library::new();
    library.load_directory(&StdFs, &TestProbe, &base, true);

    let entries = library.entries(0, 0, None);
    assert!(!entries.is_empty());
    for entry in &entries {
        let constraints = Constraints {
            filename: Some(entry.filename.clone()),
            base: Some(entry.base.clone()),
            ..Constraints::default()
        };
        let expected = oracle.open(&constraints);
        let opened = library.open(&StdFs, Some(&constraints));
        match (expected, opened) {
            (None, None) => {}
            (Some(expected), Some(mut file)) => {
                let mut actual = Vec::new();
                let mut buffer = [0u8; 512];
                loop {
                    let read = file.read(&mut buffer).expect("read");
                    if read == 0 {
                        break;
                    }
                    actual.extend_from_slice(&buffer[..read]);
                }
                assert_eq!(expected, actual, "contents for {}", entry.filename);
            }
            (expected, opened) => panic!(
                "open mismatch for {}: oracle {:?} bytes, rust open={}",
                entry.filename,
                expected.map(|bytes| bytes.len()),
                opened.is_some()
            ),
        }
    }

    let missing = Constraints {
        filename: Some("does-not-exist.gba".to_owned()),
        ..Constraints::default()
    };
    assert!(oracle.open(&missing).is_none());
    assert!(library.open(&StdFs, Some(&missing)).is_none());
}

#[repr(C)]
struct GameRow {
    name: *const c_char,
    rom_name: *const c_char,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
}

unsafe extern "C" {
    fn oracle_build_game_db(path: *const c_char, rows: *const GameRow, count: usize) -> i32;
    fn oracle_attach_game_db(library: *mut c_void, path: *const c_char) -> i32;
}

#[derive(Default)]
struct TestTitles {
    crc32: std::collections::HashMap<u32, String>,
    md5: std::collections::HashMap<[u8; 16], String>,
    sha1: std::collections::HashMap<[u8; 20], String>,
}

impl library::TitleDatabase for TestTitles {
    fn lookup_crc32(&self, crc32: u32) -> Option<String> {
        self.crc32.get(&crc32).cloned()
    }

    fn lookup_md5(&self, md5: &[u8; 16]) -> Option<String> {
        self.md5.get(md5).cloned()
    }

    fn lookup_sha1(&self, sha1: &[u8; 20]) -> Option<String> {
        self.sha1.get(sha1).cloned()
    }
}

struct GameDbRow {
    name: String,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
}

#[test]
fn game_database_titles_match_oracle() {
    let temp = TempDir::new("titles");
    let mut rng = Rng::new(4321);
    write_tree(temp.path(), &mut rng);
    let base = base_string(temp.path());

    let mut oracle = Oracle::new();
    oracle.load_directory(&base, true);
    let mut library = Library::new();
    library.load_directory(&StdFs, &TestProbe, &base, true);

    let entries = library.entries(0, 0, None);
    let first = &entries[0];
    let second = entries
        .iter()
        .find(|entry| entry.sha1 != first.sha1)
        .expect("a second ROM");
    let third = entries
        .iter()
        .find(|entry| entry.sha1 != first.sha1 && entry.sha1 != second.sha1)
        .expect("a third ROM");

    // CRC32 is looked up before MD5, which is looked up before SHA1; values that are not meant
    // to match use filler bytes so nothing else accidentally resolves.
    let filler_md5 = [0x11; 16];
    let filler_sha1 = [0x22; 20];
    let rows = vec![
        GameDbRow {
            name: "first-by-crc".to_owned(),
            crc32: first.crc32,
            md5: filler_md5,
            sha1: filler_sha1,
        },
        GameDbRow {
            // Same ROM as the first row, so CRC wins over MD5.
            name: "first-by-md5".to_owned(),
            crc32: 0xFFFF_FF01,
            md5: first.md5,
            sha1: filler_sha1,
        },
        GameDbRow {
            // Same ROM again: MD5 wins over SHA1 once CRC misses.
            name: "first-by-sha1".to_owned(),
            crc32: 0xFFFF_FF02,
            md5: [0x33; 16],
            sha1: first.sha1,
        },
        GameDbRow {
            name: "second-by-md5".to_owned(),
            crc32: 0xFFFF_FF03,
            md5: second.md5,
            sha1: filler_sha1,
        },
        GameDbRow {
            name: "second-by-sha1".to_owned(),
            crc32: 0xFFFF_FF04,
            md5: [0x44; 16],
            sha1: second.sha1,
        },
        GameDbRow {
            name: "third-by-sha1".to_owned(),
            crc32: 0xFFFF_FF05,
            md5: [0x55; 16],
            sha1: third.sha1,
        },
    ];

    let db_path = temp.path().join("no-intro.sqlite3");
    let db_path_c = CString::new(db_path.to_string_lossy().into_owned()).expect("db path");
    let names: Vec<CString> = rows
        .iter()
        .map(|row| CString::new(row.name.as_str()).expect("name"))
        .collect();
    let rom_name = CString::new("rom").expect("rom name");
    let ffi_rows: Vec<GameRow> = rows
        .iter()
        .zip(&names)
        .map(|(row, name)| GameRow {
            name: name.as_ptr(),
            rom_name: rom_name.as_ptr(),
            crc32: row.crc32,
            md5: row.md5,
            sha1: row.sha1,
        })
        .collect();
    let built =
        unsafe { oracle_build_game_db(db_path_c.as_ptr(), ffi_rows.as_ptr(), ffi_rows.len()) };
    assert_eq!(built, 1);
    let attached = unsafe { oracle_attach_game_db(oracle.0, db_path_c.as_ptr()) };
    assert_eq!(attached, 1);

    let mut titles = TestTitles::default();
    for row in &rows {
        titles.crc32.insert(row.crc32, row.name.clone());
        titles.md5.insert(row.md5, row.name.clone());
        titles.sha1.insert(row.sha1, row.name.clone());
    }
    library.attach_game_db(Box::new(titles));

    assert_eq!(oracle.dump(0, 0, &all()), dump(&library, 0, 0, &all()));

    let title_of = |filename: &str| {
        library
            .entries(0, 0, None)
            .into_iter()
            .find(|entry| entry.filename == filename)
            .and_then(|entry| entry.title)
    };
    assert_eq!(title_of(&first.filename).as_deref(), Some("first-by-crc"));
    assert_eq!(title_of(&second.filename).as_deref(), Some("second-by-md5"));
    assert_eq!(title_of(&third.filename).as_deref(), Some("third-by-sha1"));
}

#[test]
fn multiple_roots_and_missing_paths_match_oracle() {
    let first = TempDir::new("root-a");
    let second = TempDir::new("root-b");
    let mut rng = Rng::new(2024);
    write_tree(first.path(), &mut rng);
    write_tree(second.path(), &mut rng);
    let first_base = base_string(first.path());
    let second_base = base_string(second.path());

    let mut oracle = Oracle::new();
    let mut library = Library::new();
    for base in [&first_base, &second_base] {
        oracle.load_directory(base, true);
        library.load_directory(&StdFs, &TestProbe, base, true);
    }
    assert_eq!(oracle.dump(0, 0, &all()), dump(&library, 0, 0, &all()));

    for base in [&first_base, &second_base] {
        let constraints = Constraints {
            base: Some(base.clone()),
            ..Constraints::default()
        };
        assert_eq!(
            oracle.count(&constraints),
            library.count(Some(&constraints))
        );
        assert_eq!(
            oracle.dump(0, 0, &constraints),
            dump(&library, 0, 0, &constraints)
        );
    }

    // A missing directory drops any root with that path and indexes nothing. A plain file path
    // is tried as an archive, which the plain filesystem backend cannot open.
    let missing = base_string(&first.path().join("missing"));
    let file = base_string(&first.path().join("a/f0.gba"));
    for base in [&missing, &file] {
        oracle.load_directory(base, true);
        library.load_directory(&StdFs, &TestProbe, base, true);
    }
    assert_eq!(oracle.dump(0, 0, &all()), dump(&library, 0, 0, &all()));
}
