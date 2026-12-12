#![forbid(unsafe_code)]
//! Rust port of mGBA's No-Intro game database: `src/feature/sqlite3/no-intro.c` and
//! `include/feature/sqlite3/no-intro.h`.
//!
//! The C original is a small SQLite layer used by the game library and the Qt frontend. It owns
//! a database file with three tables (`gamedb`, `games`, `roms`), imports ClrMamePro `.dat`
//! databases and resolves a game by CRC32, MD5 or SHA1. This port keeps the same schema, the same
//! queries and the same row order, but owns the strings it returns and reports SQLite errors
//! instead of collapsing them into a miss.
//!
//! Behaviour that is deliberately carried over from the C implementation:
//!
//! * The three lookups bind the CRC32 as a *signed* 32-bit integer, and the importer stores it
//!   the same way. `0xDEADBEEF` is stored as `-559038737`; databases created by mGBA depend on
//!   this, so the queries do too.
//! * The SELECT statements have no `ORDER BY`, exactly like the C ones. With duplicate hashes the
//!   first row SQLite visits wins (the CRC32/MD5/SHA1 index, then rowid).
//! * `flags` is imported as `0` even when the `.dat` says `flags verified`. The C importer
//!   compares the literal `"verified"` with the *field name* (`"flags"`), so the comparison can
//!   never succeed.
//! * Opening an existing database never inserts a `gamedb` row when one with the same name and a
//!   version that compares `>=` already exists. All games in that `.dat` are skipped, matching
//!   the C `currentDb < 0` guard.
//! * The importer commits every 17th top-level `(` instead of using one transaction per `.dat`
//!   body. The C counter starts at 16 and only openers decrement it; the batching is observable
//!   if the process dies mid-import, so it is reproduced rather than "fixed".
//!
//! `NoIntroDBLoadClrMamePro` takes a `struct VFile`; this port takes any [`Read`], which is the
//! same byte stream without the VFS layer. `NoIntroGame` is returned by value as [`Game`].
//!
//! Not present in the C original, and therefore not ported: platform, region and parent lookups.
//! This mGBA version stores only `gamedb(name, version)`, `games(gid, name, dbid)` and
//! `roms(name, size, crc32, md5, sha1, flags, gid)`; there is no platform/region/parent table or
//! query to mirror.

use std::fmt;
use std::io::{self, Read};
use std::path::Path;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, named_params, params};

/// The error type of this crate: SQLite failures and read failures from `.dat` input.
#[derive(Debug)]
pub enum Error {
    Sqlite(rusqlite::Error),
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "SQLite error: {error}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(error) => Some(error),
            Self::Io(error) => Some(error),
        }
    }
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Result alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// `struct NoIntroGame`, owned.
///
/// `name` and `rom_name` are `None` when the column is SQL `NULL`, mirroring the C pointers.
/// `size` and `crc32` are the sign-extended 32-bit values `sqlite3_column_int` produces, wrapped
/// back to the C struct's unsigned types.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Game {
    pub name: Option<String>,
    pub rom_name: Option<String>,
    /// `size_t size` read through `sqlite3_column_int`; negative values sign-extend as in C.
    pub size: u64,
    pub crc32: u32,
    pub md5: [u8; 16],
    pub sha1: [u8; 20],
    pub verified: bool,
}

/// `struct NoIntroDB`: the database handle and its schema.
pub struct Database {
    conn: Connection,
}

/// Exact `createTables` body from the C constructor.
const CREATE_TABLES: &str = "PRAGMA foreign_keys = ON;\n\
PRAGMA journal_mode = MEMORY;\n\
PRAGMA synchronous = NORMAL;\n\
CREATE TABLE IF NOT EXISTS gamedb (dbid INTEGER NOT NULL PRIMARY KEY ASC,name TEXT,version TEXT,CONSTRAINT versioning UNIQUE (name, version));\n\
CREATE TABLE IF NOT EXISTS games (gid INTEGER NOT NULL PRIMARY KEY ASC,name TEXT,dbid INTEGER NOT NULL REFERENCES gamedb(dbid) ON DELETE CASCADE);\n\
CREATE TABLE IF NOT EXISTS roms (name TEXT,size INTEGER,crc32 INTEGER,md5 BLOB,sha1 BLOB,flags INTEGER DEFAULT 0,gid INTEGER NOT NULL REFERENCES games(gid) ON DELETE CASCADE);\n\
CREATE INDEX IF NOT EXISTS crc32 ON roms (crc32);\n\
CREATE INDEX IF NOT EXISTS md5 ON roms (md5);\n\
CREATE INDEX IF NOT EXISTS sha1 ON roms (sha1);\n";

const SELECT_BY_CRC32: &str = "SELECT games.name, roms.name, size, crc32, md5, sha1, flags FROM games JOIN roms USING (gid) WHERE roms.crc32 = ?;";
const SELECT_BY_MD5: &str = "SELECT games.name, roms.name, size, crc32, md5, sha1, flags FROM games JOIN roms USING (gid) WHERE roms.md5 = ?;";
const SELECT_BY_SHA1: &str = "SELECT games.name, roms.name, size, crc32, md5, sha1, flags FROM games JOIN roms USING (gid) WHERE roms.sha1 = ?;";

const INSERT_GAMEDB: &str = "INSERT INTO gamedb (name, version) VALUES (?, ?);";
const DELETE_GAMEDB: &str = "DELETE FROM gamedb WHERE name = ? AND version < ?;";
const SELECT_GAMEDB: &str = "SELECT * FROM gamedb WHERE name = ? AND version >= ?;";
const INSERT_GAME: &str = "INSERT INTO games (dbid, name) VALUES (?, ?);";
const INSERT_ROM: &str = "INSERT INTO roms (gid, name, size, crc32, md5, sha1, flags) VALUES (:game, :name, :size, :crc32, :md5, :sha1, :flags);";

impl Database {
    /// `NoIntroDBLoad`: open (or create) a database and install the schema.
    ///
    /// The flags match `SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE | SQLITE_OPEN_FULLMUTEX`.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
        )?;
        Self::from_connection(conn)
    }

    /// Open a fresh in-memory database with the same schema.
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory_with_flags(
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_FULL_MUTEX,
        )?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(CREATE_TABLES)?;
        // NoIntroDBLoad prepares the three statements up front and fails if any is invalid, so
        // the same SQL is validated here even though rusqlite prepares it per call (cached).
        conn.prepare(SELECT_BY_CRC32)?;
        conn.prepare(SELECT_BY_MD5)?;
        conn.prepare(SELECT_BY_SHA1)?;
        Ok(Self { conn })
    }

    /// `NoIntroDBDestroy`: close the connection and report SQLite's error, if any.
    ///
    /// Dropping the value also closes it, discarding any error.
    pub fn close(self) -> Result<()> {
        self.conn.close().map_err(|(_, error)| Error::Sqlite(error))
    }

    /// `NoIntroDBLookupGameByCRC`.
    ///
    /// The CRC32 is bound as `sqlite3_bind_int` does: the low 32 bits interpreted as signed.
    pub fn lookup_game_by_crc32(&self, crc32: u32) -> Result<Option<Game>> {
        self.lookup(SELECT_BY_CRC32, [i64::from(crc32 as i32)])
    }

    /// `NoIntroDBLookupGameByMD5`.
    pub fn lookup_game_by_md5(&self, md5: &[u8; 16]) -> Result<Option<Game>> {
        self.lookup(SELECT_BY_MD5, [&md5[..]])
    }

    /// `NoIntroDBLookupGameBySHA1`.
    pub fn lookup_game_by_sha1(&self, sha1: &[u8; 20]) -> Result<Option<Game>> {
        self.lookup(SELECT_BY_SHA1, [&sha1[..]])
    }

    fn lookup(&self, sql: &str, parameter: impl rusqlite::Params) -> Result<Option<Game>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = statement.query(parameter)?;
        match rows.next()? {
            Some(row) => Ok(Some(extract_game(row)?)),
            None => Ok(None),
        }
    }

    /// `NoIntroDBLoadClrMamePro`: import a ClrMamePro `.dat` database.
    ///
    /// Import errors from individual statements are swallowed exactly like the C code, which
    /// ignores every `sqlite3_step` except the `gamedb` insert. Read errors are reported instead
    /// of being treated as end-of-file.
    pub fn load_clrmamepro(&mut self, reader: &mut dyn Read) -> Result<()> {
        let mut state = ImportState::default();
        let mut line = Vec::with_capacity(512);
        // VFileReadline pulls one byte at a time; buffering keeps a plain `File` from turning
        // that into one syscall per byte without changing the bytes or line boundaries.
        let mut reader = io::BufReader::new(reader);

        loop {
            let length = read_line(&mut reader, &mut line)?;
            if length == 0 {
                break;
            }
            line.push(0);
            state.process_line(&self.conn, &mut line, length)?;
        }

        state.finish(&self.conn);
        Ok(())
    }
}

/// One line as `VFileReadline` returns it: at most 511 bytes, including a trailing `\n`.
fn read_line(reader: &mut dyn Read, line: &mut Vec<u8>) -> io::Result<usize> {
    line.clear();
    while line.len() < 511 {
        let mut byte = [0u8; 1];
        match reader.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(line.len())
}

/// `_extractGame`.
fn extract_game(row: &rusqlite::Row<'_>) -> rusqlite::Result<Game> {
    let mut md5 = [0u8; 16];
    let mut sha1 = [0u8; 20];
    if let ValueRef::Blob(blob) | ValueRef::Text(blob) = row.get_ref(4)?
        && blob.len() == md5.len()
    {
        md5.copy_from_slice(blob);
    }
    if let ValueRef::Blob(blob) | ValueRef::Text(blob) = row.get_ref(5)?
        && blob.len() == sha1.len()
    {
        sha1.copy_from_slice(blob);
    }

    Ok(Game {
        name: column_text(row, 0)?,
        rom_name: column_text(row, 1)?,
        // `game->size = sqlite3_column_int(...)`, then converted to size_t.
        size: i64::from(column_int(row, 2)?) as u64,
        crc32: column_int(row, 3)? as u32,
        md5,
        sha1,
        verified: column_int(row, 6)? != 0,
    })
}

/// `sqlite3_column_text`: NULL stays `None`, other storage classes become their text form.
fn column_text(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(index)? {
        ValueRef::Null => None,
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
            Some(String::from_utf8_lossy(bytes).into_owned())
        }
        ValueRef::Integer(value) => Some(value.to_string()),
        ValueRef::Real(value) => Some(value.to_string()),
    })
}

/// `sqlite3_column_int`: a 64-bit read truncated to the C `int`.
fn column_int(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<i32> {
    Ok(column_int64(row.get_ref(index)?) as i32)
}

/// Conversion performed by `sqlite3_column_int64` for the storage classes the schema can hold.
fn column_int64(value: ValueRef<'_>) -> i64 {
    match value {
        ValueRef::Null => 0,
        ValueRef::Integer(value) => value,
        ValueRef::Real(value) => value as i64,
        ValueRef::Text(bytes) | ValueRef::Blob(bytes) => parse_int_prefix(bytes),
    }
}

/// `sqlite3Atoi64`: optional whitespace and sign, digits until a non-digit; 0 if none.
fn parse_int_prefix(bytes: &[u8]) -> i64 {
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let start = index;
    let mut value: i64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[index] - b'0'));
        index += 1;
    }
    if index == start {
        return 0;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

// --- ClrMamePro importer -------------------------------------------------------------------

/// Parser state for `NoIntroDBLoadClrMamePro`.
#[derive(Default)]
struct ImportState {
    buffer: RomBuffer,
    field_name: Option<Vec<u8>>,
    current_game: Option<i64>,
    current_db: Option<i64>,
    db_type: Option<String>,
    db_version: Option<String>,
    remaining_in_transaction: usize,
}

/// `struct NoIntroGame buffer` as used by the importer.
#[derive(Default)]
struct RomBuffer {
    name: Option<String>,
    rom_name: Option<String>,
    size: u64,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
    verified: bool,
}

impl ImportState {
    /// The token loop from `NoIntroDBLoadClrMamePro`, including its `"` handling.
    fn process_line(&mut self, conn: &Connection, line: &mut [u8], length: usize) -> Result<()> {
        let mut index = 0;
        while index < length {
            while index < length && line[index].is_ascii_whitespace() {
                index += 1;
            }
            if index >= length {
                break;
            }
            let token_start = index;
            while index < length && !line[index].is_ascii_whitespace() {
                index += 1;
            }
            if index >= length {
                break;
            }

            match line[token_start] {
                b'(' => {
                    let field = self.field_name.take();
                    if let Some(field) = field {
                        self.on_open(conn, &field);
                    }
                }
                b')' => self.on_close(conn),
                b'"' => {
                    // The generic scan above already stopped at the first whitespace, which may
                    // be inside the quoted string; the C case then scans to the next quote.
                    let mut end = index;
                    while end < length && line[end] != b'"' {
                        end += 1;
                    }
                    if end < line.len() {
                        line[end] = 0;
                    }
                    let token = line[token_start + 1..end].to_vec();
                    self.on_value(conn, &token);
                    index = end + 1;
                }
                _ => {
                    line[index] = 0;
                    let token = line[token_start..index].to_vec();
                    self.on_value(conn, &token);
                    index += 1;
                }
            }
        }
        Ok(())
    }

    /// `case '('`.
    fn on_open(&mut self, conn: &Connection, field: &[u8]) {
        if self.remaining_in_transaction == 0 {
            self.remaining_in_transaction = 16;
            let _ = conn.execute_batch("BEGIN TRANSACTION;");
        } else {
            self.remaining_in_transaction -= 1;
        }

        match field {
            b"clrmamepro" => {
                self.db_type = None;
                self.db_version = None;
                self.current_db = None;
                self.current_game = None;
            }
            b"game" if self.current_db.is_some() => {
                self.buffer = RomBuffer::default();
                self.current_game = None;
            }
            b"rom" if self.current_db.is_some() => {
                // One `games` row per ROM, as in C: the row is inserted when `rom (` opens.
                let _ = conn.execute(
                    INSERT_GAME,
                    params![self.current_db, self.buffer.name.as_deref()],
                );
                self.current_game = Some(conn.last_insert_rowid());
            }
            _ => {}
        }
    }

    /// `case ')'`.
    fn on_close(&mut self, conn: &Connection) {
        if self.current_db.is_none()
            && let (Some(db_type), Some(db_version)) = (&self.db_type, &self.db_version)
        {
            let exists = conn
                .prepare_cached(SELECT_GAMEDB)
                .and_then(|mut statement| statement.exists(params![db_type, db_version]))
                .unwrap_or(false);
            if !exists {
                let _ = conn.execute(DELETE_GAMEDB, params![db_type, db_version]);
                if conn
                    .execute(INSERT_GAMEDB, params![db_type, db_version])
                    .is_ok()
                {
                    self.current_db = Some(conn.last_insert_rowid());
                }
            }
            self.db_type = None;
            self.db_version = None;
        }

        if let (Some(gid), Some(rom_name)) = (self.current_game, self.buffer.rom_name.take()) {
            let _ = conn.execute(
                INSERT_ROM,
                named_params! {
                    ":game": gid,
                    ":name": rom_name,
                    ":size": self.buffer.size as i64,
                    ":crc32": self.buffer.crc32 as i32,
                    ":md5": &self.buffer.md5[..],
                    ":sha1": &self.buffer.sha1[..],
                    ":flags": i32::from(self.buffer.verified),
                },
            );
        }

        if self.remaining_in_transaction == 0 {
            let _ = conn.execute_batch("COMMIT;");
        }
    }

    /// The `default:` case: a field name or its value.
    fn on_value(&mut self, _conn: &Connection, token: &[u8]) {
        let Some(field) = self.field_name.take() else {
            self.field_name = Some(token.to_vec());
            return;
        };

        if self.current_game.is_some() {
            match field.as_slice() {
                b"name" => self.buffer.rom_name = Some(text(token)),
                b"size" => self.buffer.size = parse_c_ulong(token, 10),
                b"crc" => self.buffer.crc32 = parse_c_ulong(token, 16) as u32,
                b"md5" => parse_hex_into(token, &mut self.buffer.md5),
                b"sha1" => parse_hex_into(token, &mut self.buffer.sha1),
                // C compares "verified" with the *field name* "flags"; always false.
                b"flags" => self.buffer.verified = false,
                _ => {}
            }
        } else if self.current_db.is_some() {
            if field == b"name" {
                self.buffer.name = Some(text(token));
            }
        } else {
            match field.as_slice() {
                b"name" => self.db_type = Some(text(token)),
                b"version" => self.db_version = Some(text(token)),
                _ => {}
            }
        }
    }

    fn finish(self, conn: &Connection) {
        if self.remaining_in_transaction != 0 {
            let _ = conn.execute_batch("COMMIT;");
        }
        let _ = conn.execute_batch("VACUUM");
    }
}

fn text(token: &[u8]) -> String {
    String::from_utf8_lossy(token).into_owned()
}

/// `strtoul` with the C `unsigned long` width of the target ABI.
fn parse_c_ulong(token: &[u8], base: u32) -> u64 {
    let max = if cfg!(windows) {
        u64::from(u32::MAX)
    } else {
        u64::MAX
    };

    let mut index = 0;
    while index < token.len() && token[index].is_ascii_whitespace() {
        index += 1;
    }
    let mut negative = false;
    if index < token.len() && (token[index] == b'+' || token[index] == b'-') {
        negative = token[index] == b'-';
        index += 1;
    }
    if base == 16
        && index + 1 < token.len()
        && token[index] == b'0'
        && (token[index + 1] == b'x' || token[index + 1] == b'X')
    {
        index += 2;
    }

    let start = index;
    let mut value: u64 = 0;
    while index < token.len() {
        let Some(digit) = digit_value(token[index], base) else {
            break;
        };
        value = value
            .saturating_mul(u64::from(base))
            .saturating_add(u64::from(digit))
            .min(max);
        index += 1;
    }
    if index == start {
        return 0;
    }
    if negative {
        value.wrapping_neg() & max
    } else {
        value
    }
}

fn digit_value(byte: u8, base: u32) -> Option<u32> {
    let digit = match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'f' => u32::from(byte - b'a') + 10,
        b'A'..=b'F' => u32::from(byte - b'A') + 10,
        _ => return None,
    };
    (digit < base).then_some(digit)
}

/// `hex8` per byte, preserving its partial-write behaviour on malformed input.
fn parse_hex_into(token: &[u8], out: &mut [u8]) {
    let mut index = 0;
    for slot in out.iter_mut() {
        if index >= token.len() {
            break;
        }
        let high = digit_value(*token.get(index).unwrap_or(&0), 16);
        let low = digit_value(*token.get(index + 1).unwrap_or(&0), 16);
        // hex8 writes 0 before validating, so a malformed byte is zero rather than untouched.
        *slot = 0;
        match (high, low) {
            (Some(high), Some(low)) => {
                *slot = ((high << 4) | low) as u8;
                index += 2;
            }
            _ => break,
        }
    }
}
