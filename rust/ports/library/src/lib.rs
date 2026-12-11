#![forbid(unsafe_code)]
//! Rust port of mGBA's game library indexer: `src/core/library.c` and
//! `include/mgba/core/library.h`.
//!
//! The C original keeps its index in SQLite and keeps directory entries, ROMs and roots in three
//! tables. This port keeps the same three collections in owned Rust values and reproduces the
//! query semantics: the same constraint sentinels, the same de-duplication of identical ROMs, the
//! same `(path, root)` uniqueness, the same paging and the same row order (path insertion order).
//!
//! Platform specifics stay behind traits:
//!
//! * [`Vfs`]/[`Dir`] replace `struct VDir` and the directory backends.
//! * [`RomProbe`] replaces `mCoreFindVF` plus `mCoreLoadROM`, `mCoreGetGameInfo`,
//!   `mCoreChecksum` and `mCorePlatform`. It is the only place that touches ROM bytes.
//! * [`TitleDatabase`] replaces `struct NoIntroDB` lookups.
//!
//! `mLibraryLoad` (the on-disk SQLite file) has no counterpart: this port keeps the index in
//! memory, like `mLibraryCreateEmpty`. The schema and its migrations are storage details of the C
//! implementation, not part of the query behaviour reproduced here.
//!
//! One deliberate omission: the C scan starts with a pass that deletes entries whose files
//! vanished, but the constraint it builds is zero-initialized, so `platform` defaults to
//! `mPLATFORM_GBA` and the models mask is `0`. `CASE WHEN :useModels THEN roms.models & 0`
//! is always false, so that pass can never select a row. Re-scans therefore keep stale entries
//! and rely on the `UNIQUE (path, rootid)` constraint to ignore paths that are already indexed;
//! this port does the same.

use mgba_util::vfs::{MemoryFile, VFile};

pub mod fs;

/// `M_LIBRARY_MODEL_UNKNOWN`: the platform models bitmask was never determined.
pub const MODEL_UNKNOWN: i32 = -1;

/// `enum mPlatform`, restricted to the platforms the C library index stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    Gba,
    Gb,
}

impl Platform {
    pub const fn as_i32(self) -> i32 {
        match self {
            Self::Gba => 0,
            Self::Gb => 1,
        }
    }

    pub const fn from_i32(platform: i32) -> Option<Self> {
        match platform {
            0 => Some(Self::Gba),
            1 => Some(Self::Gb),
            _ => None,
        }
    }
}

/// Result of probing a candidate ROM file.
///
/// Mirrors the values `_mLibraryAddEntry` collects from `struct mCore`: `getGameInfo` (for the
/// internal code), the three checksums, `platform` and the GB model bitmask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomMetadata {
    pub platform: Platform,
    pub internal_code: String,
    pub crc32: u32,
    pub md5: [u8; 16],
    pub sha1: [u8; 20],
    /// `Some(mask)` when the platform model bits are known, `None` when they are not (the C
    /// code stores `M_LIBRARY_MODEL_UNKNOWN` for that case).
    pub models: Option<i32>,
}

/// Platform seam: identifies a ROM and extracts its metadata.
pub trait RomProbe {
    /// Probe an open file, returning `None` when it is not a supported ROM.
    ///
    /// The probe may read and seek the file freely; the library closes it afterwards, matching
    /// the core deinit that closes the `struct VFile` in the C original.
    fn probe(&self, file: &mut dyn VFile) -> Option<RomMetadata>;
}

/// What a directory entry is, mirroring `enum VFSType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirEntryKind {
    File,
    Directory,
    Other,
}

/// One entry from [`Dir::next_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: DirEntryKind,
}

/// Platform seam: an open directory, mirroring `struct VDir`.
pub trait Dir {
    /// Opens a child file by name, or `None` if the entry is not an openable file.
    fn open_file(&mut self, name: &str) -> Option<Box<dyn VFile>>;
    /// Restarts enumeration, mirroring `VDir::rewind`.
    fn rewind(&mut self);
    /// Returns the next entry, mirroring `VDir::listNext`.
    fn next_entry(&mut self) -> Option<DirEntry>;
}

/// Platform seam: a filesystem, mirroring `VDirOpen` and `VDirOpenArchive`.
pub trait Vfs {
    /// Opens a directory, mirroring `VDirOpen`.
    fn open_dir(&self, path: &str) -> Option<Box<dyn Dir>>;
    /// Opens an archive as a directory, mirroring `VDirOpenArchive`.
    fn open_archive(&self, path: &str) -> Option<Box<dyn Dir>>;
}

/// Platform seam: name lookup for checksums, mirroring `struct NoIntroDB`.
pub trait TitleDatabase {
    fn lookup_crc32(&self, crc32: u32) -> Option<String>;
    fn lookup_md5(&self, md5: &[u8; 16]) -> Option<String>;
    fn lookup_sha1(&self, sha1: &[u8; 20]) -> Option<String>;
}

/// `struct mLibraryEntry`, owned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryEntry {
    pub base: String,
    pub filename: String,
    pub title: Option<String>,
    pub internal_title: String,
    pub internal_code: String,
    pub platform: Platform,
    /// `platformModels`; a SQL NULL reads back as `0`, as `sqlite3_column_int` does.
    pub platform_models: i32,
    pub filesize: u64,
    pub crc32: u32,
    pub md5: [u8; 16],
    pub sha1: [u8; 20],
}

/// Query constraints, mirroring the sentinel logic of `_bindConstraints`.
///
/// Each `None`, zero or empty value disables that condition, exactly like the C code does with
/// `0`, all-zero digests, `mPLATFORM_NONE` and `M_LIBRARY_MODEL_UNKNOWN`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Constraints {
    pub base: Option<String>,
    pub filename: Option<String>,
    pub platform: Option<Platform>,
    /// Bitmask matched with `roms.models & mask`, requiring a non-zero result.
    pub platform_models: Option<i32>,
    /// Matched only when non-zero.
    pub filesize: u64,
    /// Matched only when non-zero.
    pub crc32: u32,
    /// Matched only when not all zero.
    pub md5: [u8; 16],
    /// Matched only when not all zero.
    pub sha1: [u8; 20],
    /// Matched only when non-empty.
    pub internal_code: String,
}

impl Constraints {
    /// Constraints selecting every indexed entry.
    pub fn all() -> Self {
        Self::default()
    }
}

struct Rom {
    internal_code: String,
    platform: i32,
    models: Option<i32>,
    size: u64,
    crc32: u32,
    md5: [u8; 16],
    sha1: [u8; 20],
}

struct PathRecord {
    rom: usize,
    path: String,
    root: usize,
}

/// The library index, mirroring `struct mLibrary`.
pub struct Library {
    roots: Vec<Option<String>>,
    roms: Vec<Rom>,
    paths: Vec<PathRecord>,
    titles: Option<Box<dyn TitleDatabase>>,
}

impl std::fmt::Debug for Library {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Library")
            .field("roots", &self.roots)
            .field("roms", &self.roms.len())
            .field("paths", &self.paths.len())
            .finish_non_exhaustive()
    }
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

impl Library {
    /// `mLibraryCreateEmpty`: an empty in-memory index.
    pub fn new() -> Self {
        Self {
            roots: Vec::new(),
            roms: Vec::new(),
            paths: Vec::new(),
            titles: None,
        }
    }

    /// `mLibraryAttachGameDB`.
    pub fn attach_game_db(&mut self, db: Box<dyn TitleDatabase>) {
        self.titles = Some(db);
    }

    /// `mLibraryClear`: drops every root, ROM and path.
    pub fn clear(&mut self) {
        self.roots.clear();
        self.roms.clear();
        self.paths.clear();
    }

    /// `mLibraryCount`.
    pub fn count(&self, constraints: Option<&Constraints>) -> usize {
        self.matching(constraints).count()
    }

    /// `mLibraryGetEntries`: `num_entries == 0` means "no limit".
    ///
    /// Entries come back in path insertion order, the order SQLite's un-ordered join scan
    /// produces.
    pub fn entries(
        &self,
        num_entries: usize,
        offset: usize,
        constraints: Option<&Constraints>,
    ) -> Vec<LibraryEntry> {
        self.matching(constraints)
            .skip(offset)
            .take(if num_entries == 0 {
                usize::MAX
            } else {
                num_entries
            })
            .map(|(path, rom)| LibraryEntry {
                base: self.roots[path.root].clone().unwrap_or_default(),
                filename: path.path.clone(),
                title: self.lookup_title(rom),
                internal_title: String::new(),
                internal_code: rom.internal_code.clone(),
                platform: Platform::from_i32(rom.platform).unwrap_or(Platform::Gba),
                platform_models: rom.models.unwrap_or(0),
                filesize: rom.size,
                crc32: rom.crc32,
                md5: rom.md5,
                sha1: rom.sha1,
            })
            .collect()
    }

    /// `mLibraryLoadDirectory`: indexes every probeable file under `base`.
    ///
    /// `recursive` descends into subdirectories; without it, unrecognized regular files are
    /// still tried as archives, matching the C original. Scanning a directory again keeps the
    /// entries already indexed for it (see the module note about the prune pass).
    pub fn load_directory(
        &mut self,
        vfs: &dyn Vfs,
        probe: &dyn RomProbe,
        base: &str,
        recursive: bool,
    ) {
        let Some(mut dir) = vfs.open_archive(base).or_else(|| vfs.open_dir(base)) else {
            self.delete_root(base);
            return;
        };

        dir.rewind();
        while let Some(entry) = dir.next_entry() {
            let name = entry.name;
            let added = match dir.open_file(&name) {
                Some(mut file) => self.add_entry(&name, base, file.as_mut(), probe),
                None => false,
            };
            if added || name.starts_with('.') {
                continue;
            }
            let new_base = join_path(base, &name);
            if recursive {
                self.load_directory(vfs, probe, &new_base, recursive);
            } else if entry.kind == DirEntryKind::File {
                // Tried as an archive; the plain filesystem backend has no archive support,
                // just like a C build without libzip/lzma.
                self.load_directory(vfs, probe, &new_base, true);
            }
        }
    }

    /// `mLibraryOpenVFile`: opens the first entry matching `constraints`.
    pub fn open(&self, vfs: &dyn Vfs, constraints: Option<&Constraints>) -> Option<Box<dyn VFile>> {
        for entry in self.entries(0, 0, constraints) {
            if let Some(mut dir) = vfs.open_archive(&entry.base) {
                if let Some(mut file) = dir.open_file(&entry.filename) {
                    let mut memory = MemoryFile::new();
                    let mut buffer = [0u8; 2048];
                    loop {
                        match file.read(&mut buffer) {
                            Ok(0) => break,
                            Ok(read) => {
                                memory.write(&buffer[..read]).ok()?;
                            }
                            Err(_) => return None,
                        }
                    }
                    return Some(Box::new(memory));
                }
            } else if let Some(mut dir) = vfs.open_dir(&entry.base)
                && let Some(file) = dir.open_file(&entry.filename)
            {
                return Some(file);
            }
        }
        None
    }

    fn matching<'a>(
        &'a self,
        constraints: Option<&'a Constraints>,
    ) -> impl Iterator<Item = (&'a PathRecord, &'a Rom)> + 'a {
        self.paths.iter().filter_map(move |path| {
            let root = self.roots.get(path.root)?.as_ref()?;
            let rom = self.roms.get(path.rom)?;
            if let Some(constraints) = constraints
                && !constraints.matches(root, path, rom)
            {
                return None;
            }
            Some((path, rom))
        })
    }

    fn lookup_title(&self, rom: &Rom) -> Option<String> {
        let db = self.titles.as_ref()?;
        // The C code walks the SELECT columns in table order, so the CRC32 lookup runs before
        // the MD5 and SHA1 lookups and the first hit wins.
        db.lookup_crc32(rom.crc32)
            .or_else(|| db.lookup_md5(&rom.md5))
            .or_else(|| db.lookup_sha1(&rom.sha1))
    }

    fn add_entry(
        &mut self,
        filename: &str,
        base: &str,
        file: &mut dyn VFile,
        probe: &dyn RomProbe,
    ) -> bool {
        let filesize = match file.size() {
            Ok(size) => size,
            Err(_) => return false,
        };
        let Some(metadata) = probe.probe(file) else {
            return false;
        };
        let rom = self.find_or_insert_rom(&metadata, filesize);
        let root = self.find_or_insert_root(base);
        if self
            .paths
            .iter()
            .any(|path| path.root == root && path.path == filename)
        {
            // UNIQUE (path, rootid) rejects the duplicate and INSERT errors are ignored.
            return true;
        }
        self.paths.push(PathRecord {
            rom,
            path: filename.to_owned(),
            root,
        });
        true
    }

    fn find_or_insert_rom(&mut self, metadata: &RomMetadata, filesize: u64) -> usize {
        if let Some(index) = self
            .roms
            .iter()
            .position(|rom| rom_matches(rom, metadata, filesize))
        {
            return index;
        }
        self.roms.push(Rom {
            internal_code: metadata.internal_code.clone(),
            platform: metadata.platform.as_i32(),
            models: metadata.models.filter(|models| *models != MODEL_UNKNOWN),
            size: filesize,
            crc32: metadata.crc32,
            md5: metadata.md5,
            sha1: metadata.sha1,
        });
        self.roms.len() - 1
    }

    fn find_or_insert_root(&mut self, base: &str) -> usize {
        if let Some(index) = self
            .roots
            .iter()
            .position(|root| root.as_deref() == Some(base))
        {
            return index;
        }
        self.roots.push(Some(base.to_owned()));
        self.roots.len() - 1
    }

    /// `DELETE FROM roots WHERE path = ?`, with the `ON DELETE CASCADE` that removes its paths.
    fn delete_root(&mut self, base: &str) {
        if let Some(index) = self
            .roots
            .iter()
            .position(|root| root.as_deref() == Some(base))
        {
            self.roots[index] = None;
            self.paths.retain(|path| path.root != index);
        }
    }
}

fn rom_matches(rom: &Rom, metadata: &RomMetadata, filesize: u64) -> bool {
    if metadata.crc32 != 0 && rom.crc32 != metadata.crc32 {
        return false;
    }
    if metadata.md5 != [0; 16] && rom.md5 != metadata.md5 {
        return false;
    }
    if metadata.sha1 != [0; 20] && rom.sha1 != metadata.sha1 {
        return false;
    }
    if filesize != 0 && rom.size != filesize {
        return false;
    }
    if !metadata.internal_code.is_empty() && rom.internal_code != metadata.internal_code {
        return false;
    }
    if rom.platform != metadata.platform.as_i32() {
        return false;
    }
    if let Some(mask) = metadata.models
        && mask != MODEL_UNKNOWN
        && !rom.models.is_some_and(|models| models & mask != 0)
    {
        return false;
    }
    true
}

impl Constraints {
    fn matches(&self, root: &str, path: &PathRecord, rom: &Rom) -> bool {
        if let Some(base) = &self.base
            && root != base
        {
            return false;
        }
        if let Some(filename) = &self.filename
            && path.path != *filename
        {
            return false;
        }
        if self.crc32 != 0 && rom.crc32 != self.crc32 {
            return false;
        }
        if self.md5 != [0; 16] && rom.md5 != self.md5 {
            return false;
        }
        if self.sha1 != [0; 20] && rom.sha1 != self.sha1 {
            return false;
        }
        if self.filesize != 0 && rom.size != self.filesize {
            return false;
        }
        if !self.internal_code.is_empty() && rom.internal_code != self.internal_code {
            return false;
        }
        if let Some(platform) = self.platform
            && rom.platform != platform.as_i32()
        {
            return false;
        }
        if let Some(mask) = self.platform_models
            && !rom.models.is_some_and(|models| models & mask != 0)
        {
            return false;
        }
        true
    }
}

/// `PATH_SEP` from `mgba-util/vfs.h`: a forward slash on every platform.
const PATH_SEP: char = '/';

fn join_path(base: &str, name: &str) -> String {
    format!("{base}{PATH_SEP}{name}")
}

/// CRC-32/ISO-HDLC, matching `crc32()` in `src/util/crc32.c`.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
