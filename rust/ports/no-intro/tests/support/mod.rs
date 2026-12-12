#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// The schema `NoIntroDBLoad` installs, copied from the C `createTables` string.
pub const SCHEMA: &str = "PRAGMA foreign_keys = ON;
PRAGMA journal_mode = MEMORY;
PRAGMA synchronous = NORMAL;
CREATE TABLE IF NOT EXISTS gamedb (dbid INTEGER NOT NULL PRIMARY KEY ASC,name TEXT,version TEXT,CONSTRAINT versioning UNIQUE (name, version));
CREATE TABLE IF NOT EXISTS games (gid INTEGER NOT NULL PRIMARY KEY ASC,name TEXT,dbid INTEGER NOT NULL REFERENCES gamedb(dbid) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS roms (name TEXT,size INTEGER,crc32 INTEGER,md5 BLOB,sha1 BLOB,flags INTEGER DEFAULT 0,gid INTEGER NOT NULL REFERENCES games(gid) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS crc32 ON roms (crc32);
CREATE INDEX IF NOT EXISTS md5 ON roms (md5);
CREATE INDEX IF NOT EXISTS sha1 ON roms (sha1);";

/// Scratch directory removed on drop, like the other port crates' differential tests.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mgba-no-intro-{name}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
