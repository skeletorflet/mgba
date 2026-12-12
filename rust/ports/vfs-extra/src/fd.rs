//! File-descriptor backend from `src/util/vfs/vfs-fd.c`.
//!
//! The C handle is a raw `int` file descriptor. Rust has no portable raw-descriptor type, so
//! [`FdFile`] owns a [`std::fs::File`] and exposes `lseek`/`read`/`write`/`ftruncate`
//! semantics. `VFileFromFD` becomes [`FdFile::from_file`]; arbitrary descriptor numbers are
//! intentionally not accepted, which keeps the crate safe on Windows.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::{AccessMode, O_APPEND, O_CREAT, O_EXCL, O_TRUNC, OpenFlags, VFile};

/// A [`VFile`] over an operating-system file handle, equivalent to `struct VFileFD`.
///
/// `seek` matches `lseek`: it may move past the end of the file, and writing there fills the
/// gap with zeros. `truncate` both grows and shrinks the file, unlike the `vfs-file.c`
/// backend.
pub struct FdFile {
    file: File,
}

impl FdFile {
    /// Opens `path` with C `O_*` flags, like `VFileOpenFD`.
    ///
    /// Unlike [`crate::DiskFile::open`], the flags are used directly rather than being
    /// rewritten into an `fopen` mode, so `O_CREAT`, `O_EXCL` and `O_TRUNC` all matter.
    pub fn open(path: impl AsRef<Path>, flags: OpenFlags) -> std::io::Result<Self> {
        let mode = flags
            .access()
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "invalid O_ACCMODE"))?;
        let mut options = OpenOptions::new();
        match mode {
            AccessMode::ReadOnly => {
                options.read(true);
            }
            AccessMode::WriteOnly => {
                options.write(true);
            }
            AccessMode::ReadWrite => {
                options.read(true).write(true);
            }
        }
        if flags.contains(O_APPEND) {
            options.append(true);
        }
        if flags.contains(O_EXCL) && flags.contains(O_CREAT) {
            // `_O_EXCL` only has meaning together with `_O_CREAT`.
            options.create_new(true);
        } else if flags.contains(O_CREAT) {
            options.create(true);
        }
        if flags.contains(O_TRUNC) {
            options.truncate(true);
        }
        options.open(path).and_then(Self::from_file)
    }

    /// Wraps an existing file, like `VFileFromFD`.
    ///
    /// Fails for directories, which the C function rejects after `fstat`.
    pub fn from_file(file: File) -> std::io::Result<Self> {
        if file.metadata()?.is_dir() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "cannot open a directory as a file",
            ));
        }
        Ok(Self { file })
    }

    /// Returns a reference to the underlying file.
    #[must_use]
    pub fn file(&self) -> &File {
        &self.file
    }
}

impl VFile for FdFile {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.file.read(buffer)
    }

    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.file.write(buffer)
    }

    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    fn truncate(&mut self, size: u64) -> std::io::Result<()> {
        self.file.set_len(size)
    }

    fn sync(&mut self) -> std::io::Result<()> {
        // The C Windows branch also stamps the file times and flushes mapped views; neither
        // has a safe portable equivalent here.
        self.file.sync_all()
    }

    fn close(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}
