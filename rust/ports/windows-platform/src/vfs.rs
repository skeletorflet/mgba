//! Filesystem backend mirroring `src/platform/windows/vfs-w32.c`.
//!
//! [`Dir`] is the `VDirW32` directory object: it enumerates with `FindFirstFileW` and
//! yields entries in the same order as the C backend, including the synthetic `..` entry
//! (the first match, `.`, is consumed by `VDirOpen` and never returned). Child paths are
//! joined with `\`, exactly as the C backend does.
//!
//! [`File`] is the `struct VFile` returned by `openFile`, backed by `std::fs::File`.
//! Operations keep the C return contract: `seek` returns the resulting position (or `-1`),
//! `read`/`write` return the byte count (`0` on error/EOF) and `truncate` only ever grows a
//! file, zero-filling the new tail.
//!
//! Archive fallback (`VDirOpenArchive`) is not part of this crate: the mGBA build that the
//! Windows backend replaces links no archive VFS, so an unreadable child directory is a
//! plain failure, as it is in that build.

use std::fs::{File as StdFile, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::memory::AnonymousMemory;
use crate::windows::{Finder, create_dir as win32_create_dir, delete as win32_delete};

/// `O_RDONLY`, `O_WRONLY` and `O_RDWR` mask from the C headers.
const O_ACCMODE: i32 = 0o3;
/// `_O_APPEND` on Windows.
const O_APPEND: i32 = 0o10;
/// `_O_TRUNC` on Windows.
const O_TRUNC: i32 = 0o1000;

/// Access mode passed to [`Dir::open_file`], mirroring the `O_*` combinations `VFileOpen`
/// understands.
///
/// `VFileOpen` ignores `O_CREAT`/`O_EXCL`; the created flag is implied by the modes that
/// use `fopen`'s `w`, `a` and `r+b`-fallback paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenMode {
    /// `O_RDONLY`: `"rb"`.
    Read,
    /// `O_WRONLY`: `"wb"`, creating or truncating.
    Write,
    /// `O_WRONLY | O_APPEND`: `"ab"`, creating and appending.
    Append,
    /// `O_RDWR`: `"r+b"`, created (and truncated) when missing, like `VFileFOpen`.
    ReadWrite,
    /// `O_RDWR | O_TRUNC`: `"w+b"`.
    ReadWriteTruncate,
    /// `O_RDWR | O_APPEND`: `"a+b"`.
    ReadWriteAppend,
}

impl OpenMode {
    /// Converts C `open(2)`/`_open` flags as `VFileOpen` masks them.
    ///
    /// Returns [`None`] for the unmasked access value `3`, which the C `switch` has no case
    /// for.
    #[must_use]
    pub fn from_c(flags: i32) -> Option<Self> {
        match flags & O_ACCMODE {
            0 => Some(Self::Read),
            1 if flags & O_APPEND != 0 => Some(Self::Append),
            1 => Some(Self::Write),
            2 if flags & O_APPEND != 0 => Some(Self::ReadWriteAppend),
            2 if flags & O_TRUNC != 0 => Some(Self::ReadWriteTruncate),
            2 => Some(Self::ReadWrite),
            _ => None,
        }
    }

    fn options(self) -> OpenOptions {
        let mut options = OpenOptions::new();
        match self {
            Self::Read => {
                options.read(true);
            }
            Self::Write => {
                options.write(true).create(true).truncate(true);
            }
            Self::Append => {
                options.write(true).create(true);
            }
            Self::ReadWrite | Self::ReadWriteTruncate => {
                options.read(true).write(true);
                if self == Self::ReadWriteTruncate {
                    options.create(true).truncate(true);
                }
            }
            Self::ReadWriteAppend => {
                options.read(true).write(true).create(true);
            }
        }
        options
    }

    /// Whether writes always land at the end of the file (`"ab"`/`"a+b"`).
    fn append(self) -> bool {
        matches!(self, Self::Append | Self::ReadWriteAppend)
    }
}

/// `SEEK_SET`, `SEEK_CUR` and `SEEK_END`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whence {
    /// `SEEK_SET`
    Start,
    /// `SEEK_CUR`
    Current,
    /// `SEEK_END`
    End,
}

impl Whence {
    /// Converts a C `whence` value, rejecting values `fseek` does not accept.
    #[must_use]
    pub fn from_c(value: i32) -> Option<Self> {
        match value {
            0 => Some(Self::Start),
            1 => Some(Self::Current),
            2 => Some(Self::End),
            _ => None,
        }
    }
}

/// `enum VFSType`: directories are recognised by `FILE_ATTRIBUTE_DIRECTORY`, everything
/// else is a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    /// `VFS_FILE`
    File,
    /// `VFS_DIRECTORY`
    Directory,
}

/// One directory entry, equivalent to a `VDirEntryW32` snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    name: String,
    kind: EntryKind,
    size: u64,
}

impl DirEntry {
    /// The entry's UTF-8 name, like `_vdweName`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The entry's type, like `_vdweType`.
    #[must_use]
    pub fn kind(&self) -> EntryKind {
        self.kind
    }

    /// File size in bytes (`0` for directories), from the `WIN32_FIND_DATAW` the C backend
    /// already holds.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }
}

/// A directory cursor, equivalent to `struct VDirW32`.
pub struct Dir {
    path: String,
    finder: Option<Finder>,
}

impl Dir {
    /// Opens `path` like `VDirOpen`.
    ///
    /// Returns [`None`] for an empty path or when `FindFirstFileW(path\*)` fails (missing
    /// path, a regular file, an unreadable directory). Unlike the C original, paths are not
    /// truncated to `MAX_PATH` before the call.
    #[must_use]
    pub fn open(path: &str) -> Option<Self> {
        if path.is_empty() {
            return None;
        }
        let finder = Finder::open(&format!("{path}\\*"))?;
        Some(Self {
            path: path.to_owned(),
            finder: Some(finder),
        })
    }

    /// The path this cursor is rooted at, like `vdw->path`.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Restarts enumeration like `_vdwRewind`.
    ///
    /// If the directory can no longer be opened, subsequent calls to [`Dir::next_entry`]
    /// yield nothing, matching the C backend's failed `FindFirstFileW`.
    pub fn rewind(&mut self) {
        self.finder = Finder::open(&format!("{}\\*", self.path));
    }

    /// Returns the next entry like `_vdwListNext`, or [`None`] at the end.
    ///
    /// The first entry the OS reported (`.` for `path\*`) was consumed by [`Dir::open`], so
    /// enumeration starts at `..`.
    pub fn next_entry(&mut self) -> Option<DirEntry> {
        let data = self.finder.as_mut()?.next()?;
        Some(DirEntry {
            name: data.name(),
            kind: if data.is_directory() {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            size: data.size(),
        })
    }

    /// Opens a child file like `_vdwOpenFile`, joining with `\`.
    ///
    /// Returns [`None`] when the mode/creation rules or permissions reject the open.
    #[must_use]
    pub fn open_file(&self, name: &str, mode: OpenMode) -> Option<File> {
        File::open(&format!("{}\\{name}", self.path), mode)
    }

    /// Opens a child directory like `_vdwOpenDir` (without the archive fallback).
    #[must_use]
    pub fn open_dir(&self, name: &str) -> Option<Self> {
        Self::open(&format!("{}\\{name}", self.path))
    }

    /// Deletes a child file or empty directory like `_vdwDeleteFile`.
    pub fn delete_file(&self, name: &str) -> bool {
        win32_delete(&format!("{}\\{name}", self.path))
    }

    /// Closes the cursor like `_vdwClose`.
    ///
    /// The C version ignores `FindClose`'s result and always reports success; dropping the
    /// value closes it here too.
    #[must_use]
    pub fn close(self) -> bool {
        true
    }
}

/// `VDirCreate`: creates a directory, treating an existing entry as success.
///
/// Unlike the C original, the path is not truncated to `MAX_PATH` before the call.
#[must_use]
pub fn create_dir(path: &str) -> bool {
    win32_create_dir(path)
}

/// A file opened through [`Dir::open_file`], equivalent to the `struct VFile` from
/// `vfs-file.c`.
pub struct File {
    file: StdFile,
    writable: bool,
    append: bool,
}

impl File {
    fn open(path: &str, mode: OpenMode) -> Option<Self> {
        match mode.options().open(path) {
            Ok(file) => Some(Self {
                file,
                writable: false,
                append: mode.append(),
            }),
            Err(error) if mode == OpenMode::ReadWrite && error.kind() == ErrorKind::NotFound => {
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(path)
                    .ok()
                    .map(|file| Self {
                        file,
                        writable: false,
                        append: mode.append(),
                    })
            }
            Err(_) => None,
        }
    }

    /// Flushes and closes the file like `_vffClose`.
    #[must_use]
    pub fn close(mut self) -> bool {
        self.file.flush().is_ok()
    }

    /// Seeks like `_vffSeek`: performs `fseek` and returns the resulting `ftell` position.
    ///
    /// A rejected negative `SEEK_SET` leaves the position untouched, and a failure to query
    /// the position returns `-1`.
    pub fn seek(&mut self, offset: i64, whence: Whence) -> i64 {
        if whence == Whence::Start && offset < 0 {
            return self.position();
        }
        let target = match whence {
            Whence::Start => SeekFrom::Start(offset as u64),
            Whence::Current => SeekFrom::Current(offset),
            Whence::End => SeekFrom::End(offset),
        };
        let _ = self.file.seek(target);
        self.position()
    }

    /// Reads up to `buffer.len()` bytes like `_vffRead` (`fread` with element size 1).
    pub fn read(&mut self, buffer: &mut [u8]) -> isize {
        read_into(&mut self.file, buffer) as isize
    }

    /// Writes `buffer` like `_vffWrite`, returning the number of bytes stored.
    pub fn write(&mut self, buffer: &[u8]) -> isize {
        if self.append {
            let _ = self.file.seek(SeekFrom::End(0));
        }
        write_all(&mut self.file, buffer) as isize
    }

    /// Returns the file size like `_vffSize`, or `-1` when it cannot be determined.
    #[must_use]
    pub fn size(&mut self) -> i64 {
        self.file
            .metadata()
            .map_or(-1, |metadata| metadata.len() as i64)
    }

    /// Extends the file to `size` bytes with zeros, like `_vffTruncate`.
    ///
    /// The C original never shrinks a file, so a size at or below the current length is
    /// ignored. The file position is unchanged.
    pub fn truncate(&mut self, size: u64) {
        if let Ok(metadata) = self.file.metadata()
            && size > metadata.len()
        {
            let _ = self.file.set_len(size);
        }
    }

    /// Maps the beginning of the file into an anonymous zero-filled buffer, like `_vffMap`.
    ///
    /// Reads `size` bytes from offset 0 (the tail stays zero when the file is shorter) and
    /// restores the position. `write` marks the file as writable for the next
    /// [`File::unmap`], matching `MAP_WRITE`.
    #[must_use]
    pub fn map(&mut self, size: usize, write: bool) -> Option<AnonymousMemory> {
        if write {
            self.writable = true;
        }
        let mut memory = AnonymousMemory::new(size)?;
        let position = self.file.stream_position().unwrap_or(0);
        let _ = self.file.seek(SeekFrom::Start(0));
        read_into(&mut self.file, memory.as_mut_slice());
        let _ = self.file.seek(SeekFrom::Start(position));
        Some(memory)
    }

    /// Writes the mapping back to offset 0 when it was created for writing, then frees it,
    /// like `_vffUnmap`.
    pub fn unmap(&mut self, memory: &AnonymousMemory) {
        if !self.writable {
            return;
        }
        let position = self.file.stream_position().unwrap_or(0);
        let _ = self.file.seek(SeekFrom::Start(0));
        if self.append {
            let _ = self.file.seek(SeekFrom::End(0));
        }
        write_all(&mut self.file, memory.as_slice());
        let _ = self.file.seek(SeekFrom::Start(position));
    }

    /// Replaces the beginning of the file with `buffer` and flushes, like `_vffSync`.
    #[must_use]
    pub fn sync(&mut self, buffer: &[u8]) -> bool {
        if !buffer.is_empty() {
            let position = match self.file.stream_position() {
                Ok(position) => position,
                Err(_) => return false,
            };
            if self.file.seek(SeekFrom::Start(0)).is_err() {
                return false;
            }
            if self.append {
                let _ = self.file.seek(SeekFrom::End(0));
            }
            let written = write_all(&mut self.file, buffer);
            let _ = self.file.seek(SeekFrom::Start(position));
            if written != buffer.len() {
                return false;
            }
        }
        self.file.flush().is_ok()
    }

    fn position(&mut self) -> i64 {
        self.file
            .stream_position()
            .map_or(-1, |position| position as i64)
    }
}

fn read_into(file: &mut StdFile, buffer: &mut [u8]) -> usize {
    let mut total = 0;
    while total < buffer.len() {
        match file.read(&mut buffer[total..]) {
            Ok(0) => break,
            Ok(count) => total += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    total
}

fn write_all(file: &mut StdFile, buffer: &[u8]) -> usize {
    let mut total = 0;
    while total < buffer.len() {
        match file.write(&buffer[total..]) {
            Ok(0) => break,
            Ok(count) => total += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    total
}

/// File metadata, the Rust equivalent of the `stat` information the Windows backend uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stat {
    /// File or directory.
    pub kind: EntryKind,
    /// Size in bytes.
    pub size: u64,
}

/// Stats `path` with `std::fs::metadata`.
///
/// Missing paths report [`ErrorKind::NotFound`], matching the `ERROR_FILE_NOT_FOUND` /
/// `ERROR_PATH_NOT_FOUND` the C backend's `GetFileAttributesW` check surfaces.
pub fn stat(path: &str) -> std::io::Result<Stat> {
    let metadata = std::fs::metadata(path)?;
    Ok(Stat {
        kind: if metadata.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        size: metadata.len(),
    })
}

/// Renames `from` to `to` with [`std::fs::rename`].
///
/// `vfs-w32.c` has no rename operation; this exposed primitive uses the standard Windows
/// semantics (`MoveFileExW` with replacement), also renaming directories and replacing an
/// existing destination file.
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> std::io::Result<()> {
    std::fs::rename(from, to)
}
