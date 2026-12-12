//! LZMA backend, based on `src/util/vfs/vfs-lzma.c`.
//!
//! The C file opens 7z archives and exposes their entries as a directory. The port uses the
//! pure-Rust `lzma-rs` codec instead and exposes a single `.lzma` stream as a read-only
//! [`VFile`]; 7z container parsing (including directories) is intentionally not
//! reproduced. Callers that need archive enumeration use [`crate::ZipDir`] or the platform
//! filesystem.

use std::fs;
use std::io::{self, Cursor, Error, ErrorKind, SeekFrom};
use std::path::Path;

use crate::VFile;
use crate::memory::ReadOnlyFile;

/// A read-only [`VFile`] containing the decompressed bytes of a `.lzma` stream.
pub struct LzmaFile {
    file: ReadOnlyFile,
}

impl LzmaFile {
    /// Reads and decompresses `path` (a `.lzma` stream, not a 7z container).
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let compressed = fs::read(path)?;
        Self::from_bytes(&compressed)
    }

    /// Decompresses an in-memory `.lzma` stream.
    pub fn from_bytes(compressed: &[u8]) -> io::Result<Self> {
        let mut decompressed = Vec::new();
        lzma_rs::lzma_decompress(&mut Cursor::new(compressed), &mut decompressed)
            .map_err(|error| Error::new(ErrorKind::InvalidData, error))?;
        Ok(Self {
            file: ReadOnlyFile::new(decompressed),
        })
    }

    /// Returns the decompressed bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.file.as_slice()
    }
}

impl VFile for LzmaFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }

    fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "LZMA streams are read-only",
        ))
    }

    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }

    fn size(&self) -> io::Result<u64> {
        self.file.size()
    }

    fn truncate(&mut self, _size: u64) -> io::Result<()> {
        Err(Error::new(
            ErrorKind::Unsupported,
            "LZMA streams are read-only",
        ))
    }

    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
}
