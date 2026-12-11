#![forbid(unsafe_code)]
//! Rust port of mGBA's directory set (`src/core/directories.c`).
//!
//! [`DirectorySet`] owns the virtual directories that the C structure borrows: the base
//! directory of a loaded ROM plus the archive, save, patch, state, screenshot and cheat
//! directories layered on top of it. Directories are represented by the [`VDir`] trait so
//! that backends can be swapped; [`DiskDir`] is the [`std::fs`] implementation used here.
//!
//! The C original represents aliases as equal pointers (for example, `save == base`).
//! Since a Rust `Box` cannot be owned twice, an alias is stored as an absent field plus a
//! marker, and [`DirectorySet::dir`] resolves it to the base directory. All observations
//! through the public API therefore match the pointer-based C structure.
//!
//! Integration tests link `directories.c` and its Windows backend as an oracle and compare
//! file contents, base names and attached directory identities.

use std::fs::{self, File, OpenOptions, ReadDir};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// `O_RDONLY` access mode.
pub const O_RDONLY: i32 = 0;
/// `O_WRONLY` access mode.
pub const O_WRONLY: i32 = 1;
/// `O_RDWR` access mode.
pub const O_RDWR: i32 = 2;
/// `O_APPEND` flag.
pub const O_APPEND: i32 = 0x0008;
/// `O_CREAT` flag.
pub const O_CREAT: i32 = 0x0100;
/// `O_TRUNC` flag.
pub const O_TRUNC: i32 = 0x0200;

const O_ACCMODE: i32 = 3;

/// Kind of a directory entry, matching `enum VFSType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VfsType {
    /// A regular file (`VFS_FILE`).
    File,
    /// A directory (`VFS_DIRECTORY`).
    Directory,
}

/// A single entry returned by [`VDir::list_next`], matching `struct VDirEntry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// Entry name, as returned by the backend.
    pub name: String,
    /// Entry type.
    pub kind: VfsType,
}

/// A virtual file, the subset of `struct VFile` needed by directory operations.
pub trait VFile {
    /// Reads up to `buffer.len()` bytes and returns the count, or `-1` on error.
    fn read(&mut self, buffer: &mut [u8]) -> isize;
    /// Writes up to `buffer.len()` bytes and returns the count, or `-1` on error.
    fn write(&mut self, buffer: &[u8]) -> isize;
    /// Returns the file size, or `-1` when it cannot be queried.
    fn size(&mut self) -> i64;
    /// Reads from the current position to the end.
    fn read_to_end(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let read = self.read(&mut buffer);
            if read <= 0 {
                break;
            }
            out.extend_from_slice(&buffer[..read as usize]);
        }
        out
    }
    /// Closes the file and reports success.
    fn close(&mut self) -> bool;
}

/// A virtual directory, matching the function-pointer table of `struct VDir`.
pub trait VDir {
    /// Closes the directory and reports success.
    fn close(&mut self) -> bool;
    /// Restarts iteration over the directory entries.
    fn rewind(&mut self);
    /// Returns the next entry, or [`None`] at the end.
    fn list_next(&mut self) -> Option<DirEntry>;
    /// Opens `name` relative to this directory with C `O_*` flags.
    fn open_file(&mut self, name: &str, mode: i32) -> Option<Box<dyn VFile>>;
    /// Opens the subdirectory `name`.
    fn open_dir(&mut self, name: &str) -> Option<Box<dyn VDir>>;
    /// Deletes `name`, which may be a file or an empty directory.
    fn delete_file(&mut self, name: &str) -> bool;
}

/// A [`VFile`] backed by [`std::fs::File`].
pub struct DiskFile {
    file: File,
}

fn open_options(mode: i32) -> Option<OpenOptions> {
    let mut options = OpenOptions::new();
    match mode & O_ACCMODE {
        O_RDONLY => {
            options.read(true);
        }
        O_WRONLY => {
            options.write(true);
            if mode & O_APPEND != 0 {
                options.append(true).create(true);
            } else {
                options.create(true).truncate(true);
            }
        }
        O_RDWR => {
            options.read(true).write(true);
            if mode & O_APPEND != 0 {
                options.append(true).create(true);
            } else if mode & O_TRUNC != 0 {
                options.create(true).truncate(true);
            }
        }
        _ => return None,
    }
    Some(options)
}

impl DiskFile {
    /// Opens `path` with C `fopen`-compatible `O_*` flags, like `VFileOpen`.
    ///
    /// `O_RDWR` without `O_APPEND` or `O_TRUNC` opens `"r+b"` and creates the file when it
    /// is missing, matching `VFileFOpen`'s fallback.
    #[must_use]
    pub fn open(path: impl AsRef<Path>, mode: i32) -> Option<Self> {
        let path = path.as_ref();
        let options = open_options(mode)?;
        let access = mode & O_ACCMODE;
        let plain = (mode & (O_APPEND | O_TRUNC)) == 0;
        match options.open(path) {
            Ok(file) => Some(Self { file }),
            Err(error) if access == O_RDWR && plain && error.kind() == io::ErrorKind::NotFound => {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(path)
                    .ok()
                    .map(|file| Self { file })
            }
            Err(_) => None,
        }
    }
}

impl VFile for DiskFile {
    fn read(&mut self, buffer: &mut [u8]) -> isize {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.read(&mut buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return if total == 0 { -1 } else { total as isize },
            }
        }
        total as isize
    }

    fn write(&mut self, buffer: &[u8]) -> isize {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.write(&buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return if total == 0 { -1 } else { total as isize },
            }
        }
        total as isize
    }

    fn size(&mut self) -> i64 {
        self.file
            .metadata()
            .map_or(-1, |metadata| metadata.len() as i64)
    }

    fn read_to_end(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let _ = self.file.read_to_end(&mut out);
        out
    }

    fn close(&mut self) -> bool {
        self.file.flush().is_ok()
    }
}

/// A [`VDir`] backed by a directory on the local filesystem.
pub struct DiskDir {
    path: PathBuf,
    entries: Option<ReadDir>,
}

impl DiskDir {
    /// Opens an existing directory, like `VDirOpen`.
    #[must_use]
    pub fn open(path: impl AsRef<Path>) -> Option<Self> {
        let path = path.as_ref();
        if path.as_os_str().is_empty() || !path.is_dir() {
            return None;
        }
        Some(Self {
            path: path.to_path_buf(),
            entries: None,
        })
    }

    /// Returns the directory path this handle refers to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn entries(&mut self) -> Option<&mut ReadDir> {
        if self.entries.is_none() {
            self.entries = fs::read_dir(&self.path).ok();
        }
        self.entries.as_mut()
    }
}

impl VDir for DiskDir {
    fn close(&mut self) -> bool {
        self.entries = None;
        true
    }

    fn rewind(&mut self) {
        self.entries = None;
    }

    fn list_next(&mut self) -> Option<DirEntry> {
        let entry = self.entries()?.next()?.ok()?;
        let kind = match entry.file_type() {
            Ok(file_type) if file_type.is_dir() => VfsType::Directory,
            _ => VfsType::File,
        };
        Some(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            kind,
        })
    }

    fn open_file(&mut self, name: &str, mode: i32) -> Option<Box<dyn VFile>> {
        DiskFile::open(self.path.join(name), mode).map(|file| Box::new(file) as Box<dyn VFile>)
    }

    fn open_dir(&mut self, name: &str) -> Option<Box<dyn VDir>> {
        DiskDir::open(self.path.join(name)).map(|dir| Box::new(dir) as Box<dyn VDir>)
    }

    fn delete_file(&mut self, name: &str) -> bool {
        let path = self.path.join(name);
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir(path).is_ok(),
            Ok(_) => fs::remove_file(path).is_ok(),
            Err(_) => false,
        }
    }
}

/// One of the seven directory slots of `struct mDirectorySet`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// The directory of the loaded file.
    Base,
    /// A mounted archive, if any.
    Archive,
    /// Where save files are written.
    Save,
    /// Where patches are loaded from.
    Patch,
    /// Where save states are written.
    State,
    /// Where screenshots are written.
    Screenshot,
    /// Where cheat files are loaded from.
    Cheats,
}

impl Slot {
    const MANAGED: [Self; 5] = [
        Self::Save,
        Self::Patch,
        Self::State,
        Self::Screenshot,
        Self::Cheats,
    ];

    fn bit(self) -> u8 {
        match self {
            Self::Base => 1 << 0,
            Self::Archive => 1 << 1,
            Self::Save => 1 << 2,
            Self::Patch => 1 << 3,
            Self::State => 1 << 4,
            Self::Screenshot => 1 << 5,
            Self::Cheats => 1 << 6,
        }
    }
}

/// Whether and how a directory slot is populated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotState {
    /// The slot is empty (`NULL` in C).
    Absent,
    /// The slot owns a directory distinct from the base.
    Present,
    /// The slot aliases the base directory pointer.
    Base,
}

/// Options that select the auxiliary directories, mirroring the path fields of
/// `struct mCoreOptions` used by `mDirectorySetMapOptions`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreOptions {
    /// `savegamePath`
    pub savegame_path: Option<String>,
    /// `savestatePath`
    pub savestate_path: Option<String>,
    /// `screenshotPath`
    pub screenshot_path: Option<String>,
    /// `patchPath`
    pub patch_path: Option<String>,
    /// `cheatsPath`
    pub cheats_path: Option<String>,
}

type ArchiveOpener = Box<dyn Fn(&str) -> Option<Box<dyn VDir>>>;

/// Filter applied to a candidate file opened by [`DirectorySet::open_path`].
pub type FileFilter<'a> = &'a mut dyn FnMut(&mut dyn VFile) -> bool;

/// Owned equivalent of `struct mDirectorySet`.
pub struct DirectorySet {
    base_name: String,
    base: Option<Box<dyn VDir>>,
    archive: Option<Box<dyn VDir>>,
    save: Option<Box<dyn VDir>>,
    patch: Option<Box<dyn VDir>>,
    state: Option<Box<dyn VDir>>,
    screenshot: Option<Box<dyn VDir>>,
    cheats: Option<Box<dyn VDir>>,
    aliases: u8,
    archive_opener: Option<ArchiveOpener>,
}

impl Default for DirectorySet {
    fn default() -> Self {
        Self::new()
    }
}

impl DirectorySet {
    /// Creates an empty set, like `mDirectorySetInit`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            base_name: String::new(),
            base: None,
            archive: None,
            save: None,
            patch: None,
            state: None,
            screenshot: None,
            cheats: None,
            aliases: 0,
            archive_opener: None,
        }
    }

    /// Installs a backend used to mount archives before plain files, like `VDirOpenArchive`.
    ///
    /// mGBA only enables archive support when built with libzip, minizip or LZMA; without an
    /// opener this set behaves like a build without archive support.
    pub fn set_archive_opener<F>(&mut self, opener: F)
    where
        F: Fn(&str) -> Option<Box<dyn VDir>> + 'static,
    {
        self.archive_opener = Some(Box::new(opener));
    }

    /// Returns the base name recorded by [`Self::open_path`], i.e. `baseName`.
    #[must_use]
    pub fn base_name(&self) -> &str {
        &self.base_name
    }

    fn owned(&self, slot: Slot) -> Option<&dyn VDir> {
        match slot {
            Slot::Base => self.base.as_deref(),
            Slot::Archive => self.archive.as_deref(),
            Slot::Save => self.save.as_deref(),
            Slot::Patch => self.patch.as_deref(),
            Slot::State => self.state.as_deref(),
            Slot::Screenshot => self.screenshot.as_deref(),
            Slot::Cheats => self.cheats.as_deref(),
        }
    }

    fn owned_mut(&mut self, slot: Slot) -> Option<&mut Box<dyn VDir>> {
        match slot {
            Slot::Base => self.base.as_mut(),
            Slot::Archive => self.archive.as_mut(),
            Slot::Save => self.save.as_mut(),
            Slot::Patch => self.patch.as_mut(),
            Slot::State => self.state.as_mut(),
            Slot::Screenshot => self.screenshot.as_mut(),
            Slot::Cheats => self.cheats.as_mut(),
        }
    }

    fn take_owned(&mut self, slot: Slot) -> Option<Box<dyn VDir>> {
        match slot {
            Slot::Base => self.base.take(),
            Slot::Archive => self.archive.take(),
            Slot::Save => self.save.take(),
            Slot::Patch => self.patch.take(),
            Slot::State => self.state.take(),
            Slot::Screenshot => self.screenshot.take(),
            Slot::Cheats => self.cheats.take(),
        }
    }

    fn put_owned(&mut self, slot: Slot, dir: Box<dyn VDir>) {
        match slot {
            Slot::Base => self.base = Some(dir),
            Slot::Archive => self.archive = Some(dir),
            Slot::Save => self.save = Some(dir),
            Slot::Patch => self.patch = Some(dir),
            Slot::State => self.state = Some(dir),
            Slot::Screenshot => self.screenshot = Some(dir),
            Slot::Cheats => self.cheats = Some(dir),
        }
    }

    fn is_alias(&self, slot: Slot) -> bool {
        self.aliases & slot.bit() != 0
    }

    /// Returns the directory in `slot`, resolving base aliases.
    #[must_use]
    pub fn dir(&self, slot: Slot) -> Option<&dyn VDir> {
        if let Some(dir) = self.owned(slot) {
            return Some(dir);
        }
        if self.is_alias(slot) {
            return self.base.as_deref();
        }
        None
    }

    /// Reports whether `slot` is populated and whether it aliases the base directory.
    #[must_use]
    pub fn slot_state(&self, slot: Slot) -> SlotState {
        if self.owned(slot).is_some() {
            if slot == Slot::Base || self.is_alias(slot) {
                SlotState::Base
            } else {
                SlotState::Present
            }
        } else if self.is_alias(slot) && self.base.is_some() {
            SlotState::Base
        } else {
            SlotState::Absent
        }
    }

    fn replace_archive(&mut self, archive: Option<Box<dyn VDir>>) {
        if let Some(mut old) = self.archive.take() {
            old.close();
        }
        self.archive = archive;
    }

    /// Attaches `base`, like `mDirectorySetAttachBase`.
    ///
    /// Empty save, patch, state, screenshot and cheat slots adopt the new base. Slots that
    /// already own a distinct directory are left alone. A slot that aliased a previous base
    /// is re-aliased to the new one (C would keep the stale pointer, which ownership cannot).
    pub fn attach_base(&mut self, base: Option<Box<dyn VDir>>) {
        self.base = base;
        if self.base.is_some() {
            for slot in Slot::MANAGED {
                if self.owned(slot).is_none() {
                    self.aliases |= slot.bit();
                }
            }
        } else {
            self.aliases = 0;
        }
    }

    /// Detaches the archive (if any) and the base, like `mDirectorySetDetachBase`.
    pub fn detach_base(&mut self) {
        self.detach(Slot::Archive);
        if let Some(mut base) = self.base.take() {
            base.close();
        }
        self.aliases = 0;
    }

    /// Detaches one slot, like the static `mDirectorySetDetachDir`.
    fn detach(&mut self, slot: Slot) {
        if slot == Slot::Base {
            self.detach_base();
            return;
        }
        if self.is_alias(slot) {
            self.aliases &= !slot.bit();
            return;
        }
        if let Some(mut dir) = self.take_owned(slot) {
            dir.close();
        }
    }

    /// Releases every directory, like `mDirectorySetDeinit`.
    pub fn deinit(&mut self) {
        self.detach_base();
        for slot in [
            Slot::Archive,
            Slot::Save,
            Slot::Patch,
            Slot::State,
            Slot::Screenshot,
            Slot::Cheats,
        ] {
            self.detach(slot);
        }
    }

    /// Opens `path`, mounting an archive when one is available, like
    /// `mDirectorySetOpenPath`.
    ///
    /// On success the path's directory is attached as the base and `baseName` is updated to
    /// the path's file stem. `filter` receives each candidate file; a rejected file is
    /// closed and treated as missing.
    pub fn open_path(
        &mut self,
        path: &str,
        mut filter: Option<FileFilter<'_>>,
    ) -> Option<Box<dyn VFile>> {
        let mut file = None;
        let mut archive_attempted = false;
        let archive = self.archive_opener.as_ref().and_then(|opener| opener(path));
        if let Some(mut archive) = archive {
            archive_attempted = true;
            if let Some(found) = find_first(&mut *archive, &mut filter) {
                self.replace_archive(Some(archive));
                file = Some(found);
            } else {
                archive.close();
            }
        }

        if !archive_attempted {
            let mut plain = DiskFile::open(path, O_RDONLY)?;
            let accepted = match filter {
                Some(filter) => filter(&mut plain),
                None => true,
            };
            if accepted {
                file = Some(Box::new(plain) as Box<dyn VFile>);
            } else {
                plain.close();
                return None;
            }
        }

        let file = file?;
        let (dirname, base_name, _) = separate_path(path);
        self.base_name = base_name;
        self.attach_base(DiskDir::open(dirname).map(|dir| Box::new(dir) as Box<dyn VDir>));
        Some(file)
    }

    /// Opens `baseName + suffix` through `dir`, like `mDirectorySetOpenSuffix`.
    pub fn open_suffix(
        &self,
        dir: &mut dyn VDir,
        suffix: &str,
        mode: i32,
    ) -> Option<Box<dyn VFile>> {
        let mut name = String::with_capacity(self.base_name.len() + suffix.len());
        name.push_str(&self.base_name);
        name.push_str(suffix);
        dir.open_file(&name, mode)
    }

    /// Opens `baseName + suffix` through `slot`, resolving base aliases.
    pub fn open_suffix_slot(
        &mut self,
        slot: Slot,
        suffix: &str,
        mode: i32,
    ) -> Option<Box<dyn VFile>> {
        let mut name = String::with_capacity(self.base_name.len() + suffix.len());
        name.push_str(&self.base_name);
        name.push_str(suffix);
        if self.is_alias(slot) {
            self.base.as_mut()?.open_file(&name, mode)
        } else {
            self.owned_mut(slot)?.open_file(&name, mode)
        }
    }

    /// Opens `name` in `slot`, resolving base aliases.
    pub fn open_in(&mut self, slot: Slot, name: &str, mode: i32) -> Option<Box<dyn VFile>> {
        if self.is_alias(slot) {
            self.base.as_mut()?.open_file(name, mode)
        } else {
            self.owned_mut(slot)?.open_file(name, mode)
        }
    }

    /// Maps configured directories, like `mDirectorySetMapOptions`.
    ///
    /// Relative paths are resolved against [`config_directory`]; a missing directory is
    /// created. A successfully opened directory replaces the slot's previous directory,
    /// except that a base alias is replaced without closing the base.
    pub fn map_options(&mut self, options: &CoreOptions) {
        let config_dir = config_directory();
        self.map_option(Slot::Save, options.savegame_path.as_deref(), &config_dir);
        self.map_option(Slot::State, options.savestate_path.as_deref(), &config_dir);
        self.map_option(
            Slot::Screenshot,
            options.screenshot_path.as_deref(),
            &config_dir,
        );
        self.map_option(Slot::Patch, options.patch_path.as_deref(), &config_dir);
        self.map_option(Slot::Cheats, options.cheats_path.as_deref(), &config_dir);
    }

    fn map_option(&mut self, slot: Slot, path: Option<&str>, config_dir: &Path) {
        let Some(path) = path else {
            return;
        };
        let absolute = make_absolute(path, config_dir);
        let dir = DiskDir::open(&absolute).or_else(|| {
            fs::create_dir(&absolute)
                .ok()
                .and_then(|()| DiskDir::open(&absolute))
        });
        let Some(dir) = dir else {
            return;
        };
        let old = self.take_owned(slot);
        self.aliases &= !slot.bit();
        if let Some(mut old) = old {
            old.close();
        }
        self.put_owned(slot, Box::new(dir));
    }
}

impl Drop for DirectorySet {
    fn drop(&mut self) {
        self.deinit();
    }
}

fn find_first(
    archive: &mut dyn VDir,
    filter: &mut Option<FileFilter<'_>>,
) -> Option<Box<dyn VFile>> {
    archive.rewind();
    while let Some(entry) = archive.list_next() {
        if entry.kind != VfsType::File {
            continue;
        }
        let Some(mut file) = archive.open_file(&entry.name, O_RDONLY) else {
            continue;
        };
        let accepted = match filter {
            Some(filter) => filter(file.as_mut()),
            None => true,
        };
        if accepted {
            return Some(file);
        }
        file.close();
    }
    None
}

/// Splits `path` into `(dirname, basename, extension)` like `separatePath`.
///
/// Only `/` separates components, matching `PATH_SEP`; the base name excludes the last
/// `.` of the path, and the extension excludes the dot. A path without a separator has
/// `"."` as its directory.
#[must_use]
pub fn separate_path(path: &str) -> (String, String, String) {
    let separator = path.rfind('/');
    let dot = path.rfind('.');
    let dirname = match separator {
        Some(index) => path[..index.max(1)].to_string(),
        None => ".".to_string(),
    };
    let start = separator.map_or(0, |index| index + 1);
    let end = match dot {
        Some(dot) if dot >= start => dot,
        _ => path.len(),
    };
    let basename = path[start..end].to_string();
    let extension = match dot {
        Some(dot) => path[dot + 1..].to_string(),
        None => String::new(),
    };
    (dirname, basename, extension)
}

/// Reports whether `path` is absolute for the purposes of `makeAbsolute`.
///
/// On Windows a rooted path such as `\foo` is not relative even without a drive letter,
/// matching `PathIsRelativeW`.
#[must_use]
pub fn is_absolute_path(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    let text = path.to_string_lossy();
    text.starts_with('/') || text.starts_with('\\')
}

/// Resolves `path` against `base` like `makeAbsolute`.
#[must_use]
pub fn make_absolute(path: &str, base: &Path) -> PathBuf {
    let path = Path::new(path);
    if is_absolute_path(path) {
        return path.to_path_buf();
    }
    let joined = base.join(path);
    std::path::absolute(&joined).unwrap_or(joined)
}

/// Returns the directory that relative option paths are resolved against.
///
/// This follows `mCoreConfigDirectory`: a `portable.ini` next to the executable wins,
/// optionally redirecting to the `path` value in its `[portable]` section; otherwise the
/// per-user application data directory is used.
#[must_use]
pub fn config_directory() -> PathBuf {
    let manifest = portable_ini_path();
    if let Some(parent) = manifest.parent()
        && let Ok(bytes) = fs::read(&manifest)
    {
        let text = String::from_utf8_lossy(&bytes);
        if let Some(path) = ini_value(&text, "portable", "path") {
            let path = Path::new(&path);
            if is_absolute_path(path) {
                return path.to_path_buf();
            }
            return parent.join(path);
        }
        return parent.to_path_buf();
    }
    let dir = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("mGBA");
    let _ = fs::create_dir(&dir);
    dir
}

fn portable_ini_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("portable.ini")
}

fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        if current == section
            && let Some((name, value)) = line.split_once('=')
            && name.trim() == key
        {
            return Some(value.trim().to_string());
        }
    }
    None
}
