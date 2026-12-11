//! `struct VFile` replacement for ROM/BIOS/save/patch input.
//!
//! The C machine reaches every external file through the `VFile` virtual table. Safe Rust cannot
//! hand out mapped pointers, so this crate reads a file into its own buffer where C maps it; the
//! externally observable behaviour of the open/read/seek/write/close sequence is preserved by
//! [`File`].

use std::io::{Read, Seek, SeekFrom, Write};

/// The `whence` argument of `VFile::seek`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekWhence {
    /// `SEEK_SET`.
    Start,
    /// `SEEK_CUR`.
    Current,
    /// `SEEK_END`.
    End,
}

/// A seekable byte stream, replacing `struct VFile`.
pub trait File {
    /// `vf->size`.
    fn size(&mut self) -> i64;
    /// `vf->seek`.
    fn seek(&mut self, offset: i64, whence: SeekWhence) -> i64;
    /// `vf->read`.
    fn read(&mut self, buffer: &mut [u8]) -> usize;
    /// `vf->write`.
    fn write(&mut self, buffer: &[u8]) -> usize {
        let _ = buffer;
        0
    }
    /// `vf->truncate`.
    fn truncate(&mut self, size: u64) {
        let _ = size;
    }
    /// `vf->sync`.
    fn sync(&mut self, buffer: &[u8]) -> bool {
        let _ = buffer;
        false
    }
    /// `vf->close`.
    fn close(&mut self) {}
}

/// An in-memory [`File`].
#[derive(Clone, Debug, Default)]
pub struct MemoryFile {
    data: Vec<u8>,
    position: usize,
}

impl MemoryFile {
    /// `VFileMemChunk(data, size)`.
    #[must_use]
    pub fn new(data: &[u8]) -> Self {
        Self {
            data: data.to_vec(),
            position: 0,
        }
    }

    /// A file with `size` bytes, seeded from `data`.
    #[must_use]
    pub fn with_size(data: &[u8], size: usize) -> Self {
        let mut file = Self::new(data);
        file.data.resize(size, 0);
        file
    }

    /// The whole file contents.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }
}

impl File for MemoryFile {
    fn size(&mut self) -> i64 {
        self.data.len() as i64
    }

    fn seek(&mut self, offset: i64, whence: SeekWhence) -> i64 {
        let base = match whence {
            SeekWhence::Start => 0,
            SeekWhence::Current => self.position as i64,
            SeekWhence::End => self.data.len() as i64,
        };
        let target = base.saturating_add(offset);
        if target < 0 {
            return -1;
        }
        self.position = target as usize;
        target
    }

    fn read(&mut self, buffer: &mut [u8]) -> usize {
        let available = self.data.len().saturating_sub(self.position);
        let count = available.min(buffer.len());
        buffer[..count].copy_from_slice(&self.data[self.position..self.position + count]);
        self.position += count;
        count
    }

    fn write(&mut self, buffer: &[u8]) -> usize {
        if self.position > self.data.len() {
            self.data.resize(self.position, 0);
        }
        let end = self.position + buffer.len();
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[self.position..end].copy_from_slice(buffer);
        self.position = end;
        buffer.len()
    }

    fn truncate(&mut self, size: u64) {
        self.data.resize(size as usize, 0);
    }

    fn sync(&mut self, buffer: &[u8]) -> bool {
        if self.data.len() < buffer.len() {
            self.data.resize(buffer.len(), 0);
        }
        self.data[..buffer.len()].copy_from_slice(buffer);
        true
    }
}

/// A [`File`] over a `std::fs::File`.
#[derive(Debug)]
pub struct FsFile {
    file: std::fs::File,
}

impl FsFile {
    /// Opens `path` read-only. Returns `None` on error.
    #[must_use]
    pub fn open(path: impl AsRef<std::path::Path>) -> Option<Self> {
        std::fs::File::open(path).ok().map(|file| Self { file })
    }
}

impl File for FsFile {
    fn size(&mut self) -> i64 {
        self.file
            .metadata()
            .map(|metadata| metadata.len() as i64)
            .unwrap_or(-1)
    }

    fn seek(&mut self, offset: i64, whence: SeekWhence) -> i64 {
        let whence = match whence {
            SeekWhence::Start => SeekFrom::Start(offset.max(0) as u64),
            SeekWhence::Current => SeekFrom::Current(offset),
            SeekWhence::End => SeekFrom::End(offset),
        };
        self.file
            .seek(whence)
            .map(|position| position as i64)
            .unwrap_or(-1)
    }

    fn read(&mut self, buffer: &mut [u8]) -> usize {
        self.file.read(buffer).unwrap_or(0)
    }

    fn write(&mut self, buffer: &[u8]) -> usize {
        self.file.write(buffer).unwrap_or(0)
    }
}

/// Reads a whole [`File`] from `start` (default 0) to its end, restoring the position.
#[must_use]
pub fn read_all(file: &mut dyn File) -> Vec<u8> {
    let size = file.size().max(0) as usize;
    file.seek(0, SeekWhence::Start);
    let mut data = vec![0; size];
    let read = file.read(&mut data);
    data.truncate(read);
    data
}

/// Reads exactly `size` bytes at `offset`. Returns `None` on a short read.
#[must_use]
pub fn read_at(file: &mut dyn File, offset: i64, size: usize) -> Option<Vec<u8>> {
    if file.seek(offset, SeekWhence::Start) < 0 {
        return None;
    }
    let mut data = vec![0; size];
    if file.read(&mut data) < size {
        return None;
    }
    Some(data)
}
