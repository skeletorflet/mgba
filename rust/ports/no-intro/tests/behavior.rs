//! Behavioural tests against a schema copied from the C `createTables` string.

mod support;

use std::io::{self, Cursor, Read};
use std::path::Path;

use no_intro::{Database, Error, Game};
use rusqlite::{Connection, params};
use support::{SCHEMA, TempDir};

fn raw(path: &Path) -> Connection {
    Connection::open(path).expect("open raw database")
}

fn create_fixture(path: &Path) -> Connection {
    let conn = raw(path);
    conn.execute_batch(SCHEMA).expect("create schema");
    conn.execute(
        "INSERT INTO gamedb (dbid, name, version) VALUES (1, 'Test Set', '1')",
        [],
    )
    .expect("insert gamedb");
    conn
}

fn add_game(conn: &Connection, name: Option<&str>) -> i64 {
    conn.execute(
        "INSERT INTO games (name, dbid) VALUES (?, 1)",
        params![name],
    )
    .expect("insert game");
    conn.last_insert_rowid()
}

#[allow(clippy::too_many_arguments)]
fn add_rom(
    conn: &Connection,
    gid: i64,
    name: Option<&str>,
    size: Option<i64>,
    crc32: Option<i64>,
    md5: Option<&[u8]>,
    sha1: Option<&[u8]>,
    flags: Option<i64>,
) {
    conn.execute(
        "INSERT INTO roms (gid, name, size, crc32, md5, sha1, flags) VALUES (?, ?, ?, ?, ?, ?, ?)",
        params![gid, name, size, crc32, md5, sha1, flags],
    )
    .expect("insert rom");
}

fn parse_hex<const N: usize>(text: &str) -> [u8; N] {
    let digits: Vec<u8> = text.bytes().collect();
    std::array::from_fn(|index| {
        let high = (digits[index * 2] as char).to_digit(16).unwrap() as u8;
        let low = (digits[index * 2 + 1] as char).to_digit(16).unwrap() as u8;
        (high << 4) | low
    })
}

#[test]
fn open_creates_the_c_schema() {
    let temp = TempDir::new("schema");
    let path = temp.path().join("no-intro.sqlite3");
    drop(Database::open(&path).expect("create database"));

    let conn = raw(&path);
    let mut tables = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .expect("prepare tables");
    let tables: Vec<String> = tables
        .query_map([], |row| row.get(0))
        .expect("query tables")
        .collect::<Result<_, _>>()
        .expect("read tables");
    assert_eq!(tables, ["gamedb", "games", "roms"]);

    let mut indexes = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'index' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
        .expect("prepare indexes");
    let indexes: Vec<String> = indexes
        .query_map([], |row| row.get(0))
        .expect("query indexes")
        .collect::<Result<_, _>>()
        .expect("read indexes");
    assert_eq!(indexes, ["crc32", "md5", "sha1"]);
}

#[test]
fn looks_up_a_game_by_every_hash() {
    let temp = TempDir::new("lookup");
    let path = temp.path().join("no-intro.sqlite3");
    let conn = create_fixture(&path);
    let gid = add_game(&conn, Some("Alpha (USA)"));
    let md5: [u8; 16] = std::array::from_fn(|index| index as u8);
    let sha1: [u8; 20] = std::array::from_fn(|index| (index + 16) as u8);
    // Stored the way the C importer stores it: uint32_t through sqlite3_bind_int.
    add_rom(
        &conn,
        gid,
        Some("Alpha (USA).gba"),
        Some(1024),
        Some(0xDEAD_BEEFu32 as i32 as i64),
        Some(&md5),
        Some(&sha1),
        Some(1),
    );
    drop(conn);

    let database = Database::open(&path).expect("open database");
    let expected = Game {
        name: Some("Alpha (USA)".to_owned()),
        rom_name: Some("Alpha (USA).gba".to_owned()),
        size: 1024,
        crc32: 0xDEAD_BEEF,
        md5,
        sha1,
        verified: true,
    };
    assert_eq!(
        database.lookup_game_by_crc32(0xDEAD_BEEF).unwrap(),
        Some(expected.clone())
    );
    assert_eq!(
        database.lookup_game_by_md5(&md5).unwrap(),
        Some(expected.clone())
    );
    assert_eq!(database.lookup_game_by_sha1(&sha1).unwrap(), Some(expected));

    assert_eq!(database.lookup_game_by_crc32(0x1234_5678).unwrap(), None);
    assert_eq!(database.lookup_game_by_md5(&[0xAA; 16]).unwrap(), None);
    assert_eq!(database.lookup_game_by_sha1(&[0xAA; 20]).unwrap(), None);
}

#[test]
fn null_and_short_columns_follow_c_conversions() {
    let temp = TempDir::new("nulls");
    let path = temp.path().join("no-intro.sqlite3");
    let conn = create_fixture(&path);
    let gid = add_game(&conn, None);
    let text_sha1 = [b'A'; 20];
    add_rom(
        &conn,
        gid,
        None,
        None,
        Some(7),
        Some(&[1, 2, 3, 4]),
        Some(&text_sha1),
        None,
    );
    drop(conn);

    let database = Database::open(&path).expect("open database");
    let game = database.lookup_game_by_crc32(7).unwrap().expect("row");
    assert_eq!(game.name, None);
    assert_eq!(game.rom_name, None);
    assert_eq!(game.size, 0);
    assert_eq!(game.crc32, 7);
    // A short MD5 blob is rejected and stays zeroed; a 20-byte TEXT value is copied.
    assert_eq!(game.md5, [0; 16]);
    assert_eq!(game.sha1, text_sha1);
    assert!(!game.verified);
}

#[test]
fn duplicate_hashes_return_the_first_row() {
    let temp = TempDir::new("duplicates");
    let path = temp.path().join("no-intro.sqlite3");
    let conn = create_fixture(&path);
    let md5 = [0x55; 16];
    let sha1 = [0x66; 20];
    for (game_name, rom_name) in [("First", "first.gba"), ("Second", "second.gba")] {
        let gid = add_game(&conn, Some(game_name));
        add_rom(
            &conn,
            gid,
            Some(rom_name),
            Some(1024),
            Some(0x1234),
            Some(&md5),
            Some(&sha1),
            Some(0),
        );
    }
    drop(conn);

    let database = Database::open(&path).expect("open database");
    assert_eq!(
        database.lookup_game_by_crc32(0x1234).unwrap().unwrap().name,
        Some("First".to_owned())
    );
    assert_eq!(
        database.lookup_game_by_md5(&md5).unwrap().unwrap().name,
        Some("First".to_owned())
    );
    assert_eq!(
        database.lookup_game_by_sha1(&sha1).unwrap().unwrap().name,
        Some("First".to_owned())
    );
}

#[test]
fn crc32_is_bound_as_a_signed_integer() {
    let temp = TempDir::new("signed");
    let positive_path = temp.path().join("positive.sqlite3");
    let conn = create_fixture(&positive_path);
    let gid = add_game(&conn, Some("Positive"));
    // A database written by another tool stores the CRC as an unsigned 64-bit integer.
    add_rom(
        &conn,
        gid,
        Some("positive.gba"),
        Some(1),
        Some(0xDEAD_BEEF),
        None,
        None,
        Some(0),
    );
    drop(conn);

    let database = Database::open(&positive_path).expect("open database");
    assert_eq!(database.lookup_game_by_crc32(0xDEAD_BEEF).unwrap(), None);

    let signed_path = temp.path().join("signed.sqlite3");
    let conn = create_fixture(&signed_path);
    let gid = add_game(&conn, Some("Signed"));
    add_rom(
        &conn,
        gid,
        Some("signed.gba"),
        Some(1),
        Some(0xDEAD_BEEFu32 as i32 as i64),
        None,
        None,
        Some(0),
    );
    drop(conn);

    let database = Database::open(&signed_path).expect("open database");
    assert_eq!(
        database
            .lookup_game_by_crc32(0xDEAD_BEEF)
            .unwrap()
            .unwrap()
            .name,
        Some("Signed".to_owned())
    );
}

#[test]
fn size_is_read_through_a_signed_int() {
    let temp = TempDir::new("size");
    let path = temp.path().join("no-intro.sqlite3");
    let conn = create_fixture(&path);
    for (crc32, size, _) in [
        (1i64, 0x1_0000_0001i64, 1u64),
        (2, -1, u64::MAX),
        (3, 0, 0),
        (4, 0x7FFF_FFFF, 0x7FFF_FFFF),
    ] {
        let gid = add_game(&conn, Some("Sized"));
        add_rom(
            &conn,
            gid,
            Some("sized.gba"),
            Some(size),
            Some(crc32),
            None,
            None,
            Some(0),
        );
    }
    drop(conn);

    let database = Database::open(&path).expect("open database");
    for (crc32, _, expected) in [
        (1u32, 0x1_0000_0001i64, 1u64),
        (2, -1, u64::MAX),
        (3, 0, 0),
        (4, 0x7FFF_FFFF, 0x7FFF_FFFF),
    ] {
        assert_eq!(
            database.lookup_game_by_crc32(crc32).unwrap().unwrap().size,
            expected
        );
    }
}

fn dat(version: &str, body: &str) -> Vec<u8> {
    format!("clrmamepro (\n\tname \"Test Set\"\n\tversion {version}\n)\n{body}").into_bytes()
}

fn rom_block(name: &str, size: u64, crc: &str, md5: &str, sha1: &str, extra: &str) -> String {
    let mut block = format!("\trom (\n\t\tname \"{name}\"\n\t\tsize {size}\n\t\tcrc {crc}\n");
    if !md5.is_empty() {
        block.push_str(&format!("\t\tmd5 {md5}\n"));
    }
    if !sha1.is_empty() {
        block.push_str(&format!("\t\tsha1 {sha1}\n"));
    }
    block.push_str(extra);
    block.push_str("\t)\n");
    block
}

#[test]
fn imports_clrmamepro_rows() {
    let temp = TempDir::new("import");
    let path = temp.path().join("no-intro.sqlite3");
    let md5 = "0123456789ABCDEF0123456789ABCDEF";
    let sha1 = "0123456789ABCDEF0123456789ABCDEF01234567";
    let body = format!(
        "game (\n\tname \"Alpha (USA)\"\n{} )\ngame (\n\tname \"Beta (Europe)\"\n{}\t{}\n)\n",
        rom_block(
            "Alpha (USA).gba",
            1024,
            "DEADBEEF",
            md5,
            sha1,
            "\t\tflags verified\n"
        ),
        rom_block(
            "Beta (Europe).gba",
            2048,
            "00000001",
            "FEDCBA9876543210FEDCBA9876543210",
            "89ABCDEF0123456789ABCDEF0123456789ABCDEF",
            "",
        ),
        rom_block("Beta (Europe) (Alt).gba", 4096, "00000002", "", "", ""),
    );

    let mut database = Database::open(&path).expect("open database");
    database
        .load_clrmamepro(&mut Cursor::new(dat("2024", &body)))
        .expect("import");

    let alpha_md5: [u8; 16] = parse_hex(md5);
    let alpha_sha1: [u8; 20] = parse_hex(sha1);

    let alpha = database.lookup_game_by_crc32(0xDEAD_BEEF).unwrap().unwrap();
    assert_eq!(alpha.name.as_deref(), Some("Alpha (USA)"));
    assert_eq!(alpha.rom_name.as_deref(), Some("Alpha (USA).gba"));
    assert_eq!(alpha.size, 1024);
    assert_eq!(alpha.crc32, 0xDEAD_BEEF);
    assert_eq!(alpha.md5, alpha_md5);
    assert_eq!(alpha.sha1, alpha_sha1);
    // The C importer never sets this flag: it compares "verified" with the field name "flags".
    assert!(!alpha.verified);

    // The second ROM has no MD5/SHA1 of its own and inherits the previous ROM's buffer contents,
    // which is exactly what the C parser does.
    let alt = database.lookup_game_by_crc32(0x0000_0002).unwrap().unwrap();
    assert_eq!(alt.name.as_deref(), Some("Beta (Europe)"));
    assert_eq!(alt.rom_name.as_deref(), Some("Beta (Europe) (Alt).gba"));
    assert_eq!(alt.size, 4096);
    assert_eq!(
        alt.md5[..8],
        [0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10]
    );
    assert_eq!(
        alt.sha1[..8],
        [0x89, 0xAB, 0xCD, 0xEF, 0x01, 0x23, 0x45, 0x67]
    );

    drop(database);
    let conn = raw(&path);
    let (games, roms): (i64, i64) = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM games), (SELECT COUNT(*) FROM roms)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    // One `games` row per ROM, as inserted by the C parser when `rom (` opens.
    assert_eq!((games, roms), (3, 3));
    let flags: Vec<i64> = {
        let mut statement = conn
            .prepare("SELECT flags FROM roms ORDER BY rowid")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(flags, [0, 0, 0]);
}

#[test]
fn import_parses_quoted_names_short_hashes_and_hex_prefixes() {
    let temp = TempDir::new("parsing");
    let path = temp.path().join("no-intro.sqlite3");
    let body = "game (\n\tname \"Gamma (Japan) (Rev A)\"\n\trom (\n\t\tname \"Gamma (Japan) (Rev A).gba\"\n\t\tsize 512\n\t\tcrc 0x89ABCDEF\n\t\tmd5 deadbeef\n\t)\n)\n";

    let mut database = Database::open(&path).expect("open database");
    database
        .load_clrmamepro(&mut Cursor::new(dat("2024", body)))
        .expect("import");

    let game = database.lookup_game_by_crc32(0x89AB_CDEF).unwrap().unwrap();
    assert_eq!(game.name.as_deref(), Some("Gamma (Japan) (Rev A)"));
    assert_eq!(game.md5[..4], [0xDE, 0xAD, 0xBE, 0xEF]);
    assert_eq!(game.md5[4..], [0; 12]);
    assert_eq!(game.sha1, [0; 20]);
}

#[test]
fn import_replaces_older_versions_and_skips_equal_or_older_input() {
    let temp = TempDir::new("versions");
    let path = temp.path().join("no-intro.sqlite3");
    let alpha = format!(
        "game (\n\tname \"Alpha (USA)\"\n{}\t)\n",
        rom_block("alpha.gba", 1, "00000001", "", "", "")
    );
    let beta = format!(
        "game (\n\tname \"Beta (Europe)\"\n{}\t)\n",
        rom_block("beta.gba", 2, "00000002", "", "", "")
    );
    let delta = format!(
        "game (\n\tname \"Delta (Japan)\"\n{}\t)\n",
        rom_block("delta.gba", 3, "00000003", "", "", "")
    );

    let mut database = Database::open(&path).expect("open database");
    database
        .load_clrmamepro(&mut Cursor::new(dat("2024", &alpha)))
        .expect("import 2024");
    database
        .load_clrmamepro(&mut Cursor::new(dat("2023", &beta)))
        .expect("import old 2023");
    database
        .load_clrmamepro(&mut Cursor::new(dat("2024", &delta)))
        .expect("import duplicate 2024");

    assert!(database.lookup_game_by_crc32(1).unwrap().is_some());
    assert_eq!(database.lookup_game_by_crc32(2).unwrap(), None);
    assert_eq!(database.lookup_game_by_crc32(3).unwrap(), None);

    database
        .load_clrmamepro(&mut Cursor::new(dat("2025", &beta)))
        .expect("import 2025");
    assert_eq!(database.lookup_game_by_crc32(1).unwrap(), None);
    assert_eq!(database.lookup_game_by_crc32(3).unwrap(), None);
    assert_eq!(
        database
            .lookup_game_by_crc32(2)
            .unwrap()
            .unwrap()
            .name
            .as_deref(),
        Some("Beta (Europe)")
    );

    drop(database);
    let conn = raw(&path);
    let versions: Vec<String> = {
        let mut statement = conn
            .prepare("SELECT version FROM gamedb ORDER BY dbid")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(versions, ["2025"]);
}

#[test]
fn empty_import_is_a_no_op() {
    let mut database = Database::open_in_memory().expect("open database");
    database
        .load_clrmamepro(&mut Cursor::new(Vec::new()))
        .expect("empty import");
    assert_eq!(database.lookup_game_by_crc32(0).unwrap(), None);
}

#[test]
fn read_errors_are_reported() {
    struct Failing;
    impl Read for Failing {
        fn read(&mut self, _buffer: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("read failed"))
        }
    }

    let mut database = Database::open_in_memory().expect("open database");
    assert!(matches!(
        database.load_clrmamepro(&mut Failing),
        Err(Error::Io(_))
    ));
}
