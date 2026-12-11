//! A [`Vfs`]/[`Dir`] implementation over `std::fs`, mirroring `src/platform/windows/vfs-w32.c`
//! (or the dirent backend) plus `vfs-file.c`.
//!
//! Directories are enumerated in platform order, without sorting, exactly like
//! `FindFirstFileW`/`readdir`, using `PATH_SEP` (`/`) for child paths like the C `VDir`
//! backends do. Opening a directory as a file fails, so the scan descends into it instead of
//! probing it. The plain filesystem backend has no archive support, matching a C
//! build without libzip/lzma.

use std::fs::File;
use std::io::{Seek, SeekFrom};

use mgba_util::vfs::VFile;

use crate::{Dir, DirEntry, DirEntryKind, Vfs};

/// Filesystem backend rooted at the OS filesystem.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdFs;

impl Vfs for StdFs {
    fn open_dir(&self, path: &str) -> Option<Box<dyn Dir>> {
        let entries = std::fs::read_dir(path).ok()?;
        let mut listed = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else {
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            if name == "." || name == ".." {
                continue;
            }
            let kind = match entry.file_type() {
                Ok(file_type) if file_type.is_file() => DirEntryKind::File,
                Ok(file_type) if file_type.is_dir() => DirEntryKind::Directory,
                _ => DirEntryKind::Other,
            };
            listed.push(DirEntry { name, kind });
        }
        Some(Box::new(FsDir {
            path: path.to_owned(),
            entries: listed,
            index: 0,
        }))
    }

    fn open_archive(&self, _path: &str) -> Option<Box<dyn Dir>> {
        None
    }
}

struct FsDir {
    path: String,
    entries: Vec<DirEntry>,
    index: usize,
}

impl Dir for FsDir {
    fn open_file(&mut self, name: &str) -> Option<Box<dyn VFile>> {
        let full = format!("{}/{name}", self.path);
        let metadata = std::fs::metadata(&full).ok()?;
        if metadata.is_dir() {
            return None;
        }
        let file = File::open(&full).ok()?;
        Some(Box::new(FsFile {
            file,
            size: metadata.len(),
        }))
    }

    fn rewind(&mut self) {
        self.index = 0;
    }

    fn next_entry(&mut self) -> Option<DirEntry> {
        let entry = self.entries.get(self.index)?.clone();
        self.index += 1;
        Some(entry)
    }
}

struct FsFile {
    file: File,
    size: u64,
}

impl VFile for FsFile {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        std::io::Read::read(&mut self.file, buffer)
    }

    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        std::io::Write::write(&mut self.file, buffer)
    }

    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.size)
    }

    fn truncate(&mut self, size: u64) -> std::io::Result<()> {
        self.file.set_len(size)
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.file.sync_all()
    }
}
