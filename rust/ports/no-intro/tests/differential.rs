//! Differential tests against the C original in `src/feature/sqlite3/no-intro.c`.
//!
//! Every case is imported twice, once with the C parser and once with this port, and the
//! resulting files are compared row by row. Lookups are then compared field by field, including
//! cross-opens: the C handle reads the Rust-created database and the Rust handle reads the
//! C-created database.

mod support;

use std::ffi::{CStr, CString, c_char, c_void};
use std::io::Cursor;
use std::path::Path;

use no_intro::{Database, Game};
use rusqlite::Connection;
use support::TempDir;

#[repr(C)]
struct OracleGame {
    name: [c_char; 1024],
    rom_name: [c_char; 1024],
    name_is_null: i32,
    rom_name_is_null: i32,
    size: u64,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
    verified: i32,
}

impl OracleGame {
    fn zeroed() -> Self {
        Self {
            name: [0; 1024],
            rom_name: [0; 1024],
            name_is_null: 0,
            rom_name_is_null: 0,
            size: 0,
            crc32: 0,
            md5: [0; 16],
            sha1: [0; 20],
            verified: 0,
        }
    }
}

unsafe extern "C" {
    fn oracle_load(path: *const c_char) -> *mut c_void;
    fn oracle_destroy(db: *mut c_void);
    fn oracle_import(db: *mut c_void, data: *const c_void, size: usize) -> i32;
    fn oracle_lookup_crc(db: *mut c_void, crc32: u32, out: *mut OracleGame) -> i32;
    fn oracle_lookup_md5(db: *mut c_void, md5: *const u8, out: *mut OracleGame) -> i32;
    fn oracle_lookup_sha1(db: *mut c_void, sha1: *const u8, out: *mut OracleGame) -> i32;
}

struct Oracle(*mut c_void);

impl Oracle {
    fn load(path: &Path) -> Self {
        let path = CString::new(path.to_string_lossy().into_owned()).expect("path");
        let db = unsafe { oracle_load(path.as_ptr()) };
        assert!(!db.is_null(), "NoIntroDBLoad failed");
        Self(db)
    }

    fn import(&self, dat: &[u8]) -> bool {
        unsafe { oracle_import(self.0, dat.as_ptr().cast(), dat.len()) == 1 }
    }

    fn lookup_crc(&self, crc32: u32) -> Option<Lookup> {
        let mut out = OracleGame::zeroed();
        (unsafe { oracle_lookup_crc(self.0, crc32, &mut out) } == 1).then(|| Lookup::from(&out))
    }

    fn lookup_md5(&self, md5: &[u8; 16]) -> Option<Lookup> {
        let mut out = OracleGame::zeroed();
        (unsafe { oracle_lookup_md5(self.0, md5.as_ptr(), &mut out) } == 1)
            .then(|| Lookup::from(&out))
    }

    fn lookup_sha1(&self, sha1: &[u8; 20]) -> Option<Lookup> {
        let mut out = OracleGame::zeroed();
        (unsafe { oracle_lookup_sha1(self.0, sha1.as_ptr(), &mut out) } == 1)
            .then(|| Lookup::from(&out))
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        unsafe { oracle_destroy(self.0) };
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Lookup {
    name: Option<String>,
    rom_name: Option<String>,
    size: u64,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
    verified: bool,
}

impl From<&OracleGame> for Lookup {
    fn from(game: &OracleGame) -> Self {
        let name = if game.name_is_null != 0 {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(game.name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let rom_name = if game.rom_name_is_null != 0 {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(game.rom_name.as_ptr()) }
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        Self {
            name,
            rom_name,
            size: game.size,
            crc32: game.crc32,
            md5: game.md5,
            sha1: game.sha1,
            verified: game.verified != 0,
        }
    }
}

impl From<Game> for Lookup {
    fn from(game: Game) -> Self {
        Self {
            name: game.name,
            rom_name: game.rom_name,
            size: game.size,
            crc32: game.crc32,
            md5: game.md5,
            sha1: game.sha1,
            verified: game.verified,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct RomRow {
    rowid: i64,
    name: Option<String>,
    size: i64,
    crc32: i64,
    md5: Vec<u8>,
    sha1: Vec<u8>,
    flags: i64,
    gid: i64,
}

#[derive(Debug, PartialEq, Eq)]
struct Dump {
    gamedb: Vec<(i64, Option<String>, Option<String>)>,
    games: Vec<(i64, Option<String>, i64)>,
    roms: Vec<RomRow>,
}

/// Schema entries as SQLite stores them, which includes the original statement text.
fn schema(path: &Path) -> Vec<(String, String, String)> {
    let conn = Connection::open(path).expect("open database for schema");
    let mut statement = conn
        .prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' ORDER BY type, name",
        )
        .expect("prepare schema");
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query schema")
        .collect::<Result<_, _>>()
        .expect("read schema")
}

fn dump(path: &Path) -> Dump {
    let conn = Connection::open(path).expect("open database for dump");
    let gamedb = {
        let mut statement = conn
            .prepare("SELECT dbid, name, version FROM gamedb ORDER BY dbid")
            .expect("prepare gamedb");
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query gamedb")
            .collect::<Result<_, _>>()
            .expect("read gamedb")
    };
    let games = {
        let mut statement = conn
            .prepare("SELECT gid, name, dbid FROM games ORDER BY gid")
            .expect("prepare games");
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .expect("query games")
            .collect::<Result<_, _>>()
            .expect("read games")
    };
    let roms = {
        let mut statement = conn
            .prepare(
                "SELECT rowid, name, size, crc32, md5, sha1, flags, gid FROM roms ORDER BY rowid",
            )
            .expect("prepare roms");
        statement
            .query_map([], |row| {
                Ok(RomRow {
                    rowid: row.get(0)?,
                    name: row.get(1)?,
                    size: row.get(2)?,
                    crc32: row.get(3)?,
                    md5: row.get(4)?,
                    sha1: row.get(5)?,
                    flags: row.get(6)?,
                    gid: row.get(7)?,
                })
            })
            .expect("query roms")
            .collect::<Result<_, _>>()
            .expect("read roms")
    };
    Dump {
        gamedb,
        games,
        roms,
    }
}

/// Lookups for every hash in `rows`, plus values that match nothing.
fn compare_lookups(
    oracle: &Oracle,
    database: &Database,
    roms: &[RomRow],
    context: &str,
) -> Vec<(u32, [u8; 16], [u8; 20])> {
    let mut probes = Vec::new();
    for row in roms {
        if let Ok(md5) = <[u8; 16]>::try_from(row.md5.as_slice())
            && let Ok(sha1) = <[u8; 20]>::try_from(row.sha1.as_slice())
        {
            probes.push((row.crc32 as u32, md5, sha1));
        }
    }
    for (crc32, md5, sha1) in &probes {
        assert_eq!(
            oracle.lookup_crc(*crc32),
            database
                .lookup_game_by_crc32(*crc32)
                .expect("lookup crc")
                .map(Lookup::from),
            "{context}: crc {crc32:#010x}"
        );
        assert_eq!(
            oracle.lookup_md5(md5),
            database
                .lookup_game_by_md5(md5)
                .expect("lookup md5")
                .map(Lookup::from),
            "{context}: md5 {md5:02x?}"
        );
        assert_eq!(
            oracle.lookup_sha1(sha1),
            database
                .lookup_game_by_sha1(sha1)
                .expect("lookup sha1")
                .map(Lookup::from),
            "{context}: sha1 {sha1:02x?}"
        );
    }
    for (crc32, md5, sha1) in [
        (0u32, [0u8; 16], [0u8; 20]),
        (0x7FFF_FFFF, [0xAB; 16], [0xCD; 20]),
        (0x8000_0000, [0x01; 16], [0x02; 20]),
        (0xFFFF_FFFF, [0xFE; 16], [0xEF; 20]),
    ] {
        assert_eq!(
            oracle.lookup_crc(crc32),
            database
                .lookup_game_by_crc32(crc32)
                .expect("lookup crc")
                .map(Lookup::from),
            "{context}: missing crc {crc32:#010x}"
        );
        assert_eq!(
            oracle.lookup_md5(&md5),
            database
                .lookup_game_by_md5(&md5)
                .expect("lookup md5")
                .map(Lookup::from),
            "{context}: missing md5"
        );
        assert_eq!(
            oracle.lookup_sha1(&sha1),
            database
                .lookup_game_by_sha1(&sha1)
                .expect("lookup sha1")
                .map(Lookup::from),
            "{context}: missing sha1"
        );
    }
    probes
}

fn dat(name: &str, version: &str, games: &str) -> Vec<u8> {
    format!("clrmamepro (\n\tname \"{name}\"\n\tversion {version}\n)\n{games}").into_bytes()
}

fn game(name: &str, roms: &str) -> String {
    format!("game (\n\tname \"{name}\"\n{roms})\n")
}

#[allow(clippy::too_many_arguments)]
fn rom(
    name: &str,
    size: u64,
    crc: &str,
    md5: Option<[u8; 16]>,
    sha1: Option<[u8; 20]>,
    verified: bool,
) -> String {
    let mut out = format!("\trom (\n\t\tname \"{name}\"\n\t\tsize {size}\n\t\tcrc {crc}\n");
    if let Some(md5) = md5 {
        out.push_str(&format!("\t\tmd5 {}\n", hex(&md5)));
    }
    if let Some(sha1) = sha1 {
        out.push_str(&format!("\t\tsha1 {}\n", hex(&sha1)));
    }
    if verified {
        out.push_str("\t\tflags verified\n");
    }
    out.push_str("\t)\n");
    out
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

fn standard_case() -> Vec<Vec<u8>> {
    let md5: [u8; 16] = std::array::from_fn(|index| index as u8);
    let sha1: [u8; 20] = std::array::from_fn(|index| (index * 3) as u8);
    vec![
        dat(
            "Nintendo - Game Boy",
            "20240101",
            &[
                game(
                    "Alpha (USA)",
                    &rom(
                        "Alpha (USA).gb",
                        1024,
                        "DEADBEEF",
                        Some(md5),
                        Some(sha1),
                        true,
                    ),
                ),
                game(
                    "Beta (Europe)",
                    &[
                        rom(
                            "Beta (Europe).gb",
                            2048,
                            "00000001",
                            Some([0xFE; 16]),
                            Some([0x89; 20]),
                            false,
                        ),
                        // No hash fields: they inherit the previous ROM's buffer, as in C.
                        rom(
                            "Beta (Europe) (Rev A).gb",
                            4096,
                            "00000002",
                            None,
                            None,
                            false,
                        ),
                    ]
                    .concat(),
                ),
                // Duplicate CRC/MD5 across sets and inside this set.
                game(
                    "Alpha (Japan)",
                    &rom(
                        "Alpha (Japan).gb",
                        1024,
                        "DEADBEEF",
                        Some(md5),
                        Some([0x11; 20]),
                        false,
                    ),
                ),
            ]
            .concat(),
        ),
        dat(
            "Nintendo - Game Boy Advance",
            "20240202",
            &[
                game(
                    "Duplicate (Japan)",
                    &rom(
                        "Duplicate (Japan).gba",
                        512,
                        "DEADBEEF",
                        Some(md5),
                        Some([0x22; 20]),
                        false,
                    ),
                ),
                game(
                    "One Word",
                    // A quoted single word plus a newline: the C quote scanner swallows the
                    // closing quote. Kept to prove the parser reproduces the quirk.
                    &rom(
                        "Short.gba",
                        0,
                        "7FFFFFFF",
                        Some([0x33; 16]),
                        Some([0x44; 20]),
                        false,
                    ),
                ),
            ]
            .concat(),
        ),
    ]
}

#[test]
fn imported_rows_and_lookups_match_the_c_original() {
    let temp = TempDir::new("differential");
    let c_path = temp.path().join("c.sqlite3");
    let rust_path = temp.path().join("rust.sqlite3");

    let oracle = Oracle::load(&c_path);
    let mut database = Database::open(&rust_path).expect("open Rust database");

    let mut all_probes = Vec::new();
    for dat in standard_case() {
        assert!(oracle.import(&dat), "C import failed");
        database
            .load_clrmamepro(&mut Cursor::new(dat))
            .expect("Rust import");
    }

    let c_dump = dump(&c_path);
    let rust_dump = dump(&rust_path);
    assert!(!c_dump.gamedb.is_empty());
    assert!(!c_dump.games.is_empty());
    assert!(!c_dump.roms.is_empty());
    assert_eq!(schema(&c_path), schema(&rust_path));
    let c_rows = &c_dump.roms;
    let rust_rows = &rust_dump.roms;
    all_probes.extend(compare_lookups(&oracle, &database, c_rows, "basic"));
    all_probes.extend(compare_lookups(&oracle, &database, rust_rows, "basic-rust"));

    // Cross-open: the Rust port reads the C file and the C original reads the Rust file.
    let from_c = Database::open(&c_path).expect("open C database");
    let from_rust = Oracle::load(&rust_path);
    for (crc32, md5, sha1) in &all_probes {
        assert_eq!(
            from_c
                .lookup_game_by_crc32(*crc32)
                .expect("crc")
                .map(Lookup::from),
            from_rust.lookup_crc(*crc32),
        );
        assert_eq!(
            from_c
                .lookup_game_by_md5(md5)
                .expect("md5")
                .map(Lookup::from),
            from_rust.lookup_md5(md5),
        );
        assert_eq!(
            from_c
                .lookup_game_by_sha1(sha1)
                .expect("sha1")
                .map(Lookup::from),
            from_rust.lookup_sha1(sha1),
        );
    }

    drop(database);
    drop(from_c);
    drop(oracle);
    drop(from_rust);
    assert_eq!(dump(&c_path), dump(&rust_path));
}

#[test]
fn version_replacement_matches_the_c_original() {
    let temp = TempDir::new("versions");
    let c_path = temp.path().join("c.sqlite3");
    let rust_path = temp.path().join("rust.sqlite3");

    let oracle = Oracle::load(&c_path);
    let mut database = Database::open(&rust_path).expect("open Rust database");

    let old = dat(
        "Nintendo - Game Boy",
        "20230101",
        &game(
            "Old (USA)",
            &rom("Old (USA).gb", 1, "11111111", None, None, false),
        ),
    );
    let new = dat(
        "Nintendo - Game Boy",
        "20240101",
        &game(
            "New (USA)",
            &rom("New (USA).gb", 2, "22222222", None, None, false),
        ),
    );
    let older = dat(
        "Nintendo - Game Boy",
        "20220101",
        &game(
            "Older (USA)",
            &rom("Older (USA).gb", 3, "33333333", None, None, false),
        ),
    );
    let equal = dat(
        "Nintendo - Game Boy",
        "20240101",
        &game(
            "Equal (USA)",
            &rom("Equal (USA).gb", 4, "44444444", None, None, false),
        ),
    );
    let newer = dat(
        "Nintendo - Game Boy",
        "20250101",
        &[
            game(
                "Newest (USA)",
                &rom("Newest (USA).gb", 5, "55555555", None, None, false),
            ),
            game(
                "Newest (Europe)",
                &rom("Newest (Europe).gb", 6, "66666666", None, None, false),
            ),
        ]
        .concat(),
    );
    let other = dat(
        "Nintendo - Game Boy Color",
        "1",
        &game(
            "Other (USA)",
            &rom("Other (USA).gbc", 7, "77777777", None, None, false),
        ),
    );

    for dat in [old, new, older, equal, newer, other] {
        assert!(oracle.import(&dat), "C import failed");
        database
            .load_clrmamepro(&mut Cursor::new(dat))
            .expect("Rust import");
    }

    let c_dump = dump(&c_path);
    let rust_dump = dump(&rust_path);
    assert!(!c_dump.gamedb.is_empty());
    assert!(!c_dump.roms.is_empty());
    compare_lookups(&oracle, &database, &c_dump.roms, "versions");
    compare_lookups(&oracle, &database, &rust_dump.roms, "versions-rust");

    drop(database);
    drop(oracle);
    assert_eq!(dump(&c_path), dump(&rust_path));
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N] {
        std::array::from_fn(|_| self.next() as u8)
    }
}

fn random_dat(rng: &mut Rng, set: usize) -> Vec<u8> {
    let mut games = String::new();
    for game_index in 0..(1 + rng.below(4)) {
        let mut roms = String::new();
        for rom_index in 0..(1 + rng.below(3)) {
            let size = rng.next() % 0x1_0000_0000;
            let crc = rng.next() as u32;
            let md5: [u8; 16] = rng.bytes();
            let sha1: [u8; 20] = rng.bytes();
            let verified = rng.below(2) == 0;
            roms.push_str(&rom(
                &format!("Set {set} Game {game_index} ROM {rom_index} (USA)"),
                size,
                &format!("{crc:08X}"),
                Some(md5),
                Some(sha1),
                verified,
            ));
        }
        games.push_str(&game(&format!("Set {set} Game {game_index} (USA)"), &roms));
    }
    dat(
        &format!("Random Set {set}"),
        &format!("{}", 20_000_000 + set),
        &games,
    )
}

#[test]
fn randomized_clrmamepro_input_matches_the_c_original() {
    let temp = TempDir::new("random");
    let c_path = temp.path().join("c.sqlite3");
    let rust_path = temp.path().join("rust.sqlite3");

    let oracle = Oracle::load(&c_path);
    let mut database = Database::open(&rust_path).expect("open Rust database");
    let mut rng = Rng(0x5EED_1234_ABCD_0001);
    for set in 0..8 {
        let dat = random_dat(&mut rng, set);
        assert!(oracle.import(&dat), "C import failed");
        database
            .load_clrmamepro(&mut Cursor::new(dat))
            .expect("Rust import");
    }

    let c_dump = dump(&c_path);
    assert!(!c_dump.gamedb.is_empty());
    assert!(!c_dump.roms.is_empty());
    compare_lookups(&oracle, &database, &c_dump.roms, "random");

    drop(database);
    drop(oracle);
    assert_eq!(dump(&c_path), dump(&rust_path));
}

#[test]
fn long_lines_match_the_c_original() {
    let temp = TempDir::new("long");
    let c_path = temp.path().join("c.sqlite3");
    let rust_path = temp.path().join("rust.sqlite3");

    let long_name = format!("Long {} (USA)", "A".repeat(600));
    let dat = dat(
        "Long Set",
        "1",
        &game(
            &long_name,
            &rom(&long_name, 123, "CAFEBABE", None, None, false),
        ),
    );

    let oracle = Oracle::load(&c_path);
    let mut database = Database::open(&rust_path).expect("open Rust database");
    assert!(oracle.import(&dat), "C import failed");
    database
        .load_clrmamepro(&mut Cursor::new(dat))
        .expect("Rust import");

    let c_dump = dump(&c_path);
    assert!(!c_dump.gamedb.is_empty());
    assert!(!c_dump.roms.is_empty());
    compare_lookups(&oracle, &database, &c_dump.roms, "long");

    drop(database);
    drop(oracle);
    assert_eq!(dump(&c_path), dump(&rust_path));
}
