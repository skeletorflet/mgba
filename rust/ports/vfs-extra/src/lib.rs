#![forbid(unsafe_code)]
//! Rust ports of mGBA's remaining VFS units.
//!
//! The C VFS is a table of function pointers (`struct VFile`/`struct VDir`) driven by
//! `O_*` flags and sentinel return values. This crate keeps the same virtual-file and
//! virtual-directory model, but uses owned Rust values:
//!
//! - [`VFile`] mirrors `struct VFile` with [`std::io`] errors and [`SeekFrom`] instead of
//!   `ssize_t`/`off_t` and `SEEK_*`. It is intentionally the same shape as
//!   `mgba_util::vfs::VFile`, plus an explicit [`VFile::close`].
//! - [`VDir`] mirrors `struct VDir` with typed [`DirEntry`] values instead of a borrowed
//!   pointer whose name must be queried immediately.
//! - [`OpenFlags`] wraps the C `O_*` bits. The constants use the MSVC values, which is what
//!   the C core passes on the primary Windows build.
//!
//! Backends:
//!
//! - [`dirent`]: `vfs-dirent.c`, a real directory through [`std::fs`].
//! - [`fd`]: `vfs-fd.c`, a [`std::fs::File`] with `lseek`-style semantics.
//! - [`zip`]: `vfs-zip.c`, a read-only archive plus entry creation in write mode.
//! - [`lzma`]: `vfs-lzma.c` reworked around `.lzma` streams instead of 7z archives.
//! - [`devlist`]: `vfs-devlist.c`, a directory whose entries come from a device-list blob.
//! - [`vfs`]: `vfs.c`, the flag-based dispatcher and the helper functions from the bottom of
//!   the file.
//!
//! Deviations from the C originals are documented on each item and summarized in the crate
//! README of the port.

use std::io::{self, SeekFrom};

pub mod devlist;
pub mod dirent;
pub mod fd;
pub mod lzma;
pub mod vfs;
pub mod zip;

mod memory;

pub use devlist::DeviceList;
pub use dirent::{DiskDir, DiskFile, create_dir};
pub use fd::FdFile;
pub use lzma::LzmaFile;
pub use vfs::{
    Opened, PathParts, find_first, find_next_available, is_absolute, make_absolute, open_archive,
    open_dir, open_file, open_path, read16_le, read32_le, readline, separate_path, up_directory,
    write16_le, write32_le,
};
pub use zip::{ZipDir, ZipFile};

/// `O_RDONLY`.
pub const O_RDONLY: i32 = 0;
/// `O_WRONLY`.
pub const O_WRONLY: i32 = 1;
/// `O_RDWR`.
pub const O_RDWR: i32 = 2;
/// `O_ACCMODE`, the mask for the three access modes. mGBA defines it as the OR of the modes.
pub const O_ACCMODE: i32 = O_RDONLY | O_WRONLY | O_RDWR;
/// `O_APPEND`.
pub const O_APPEND: i32 = 0x0008;
/// `O_CREAT`.
pub const O_CREAT: i32 = 0x0100;
/// `O_TRUNC`.
pub const O_TRUNC: i32 = 0x0200;
/// `O_EXCL`.
pub const O_EXCL: i32 = 0x0400;
/// `O_BINARY`. Always true for Rust files; accepted and ignored.
pub const O_BINARY: i32 = 0x8000;

/// The C `O_*` flag word used by `VFileOpen` and `VDir::openFile`.
///
/// The bit values follow the MSVC CRT (the C core's Windows build) rather than the host
/// libc. All flag queries mask explicitly, so passing a host `libc::O_*` word would not be
/// portable; callers migrating C code should keep using these constants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OpenFlags(i32);

/// The three low-bit access modes selected by `flags & O_ACCMODE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessMode {
    /// `O_RDONLY`.
    ReadOnly,
    /// `O_WRONLY`.
    WriteOnly,
    /// `O_RDWR`.
    ReadWrite,
}

impl OpenFlags {
    /// Read-only access (`O_RDONLY`).
    pub const READ_ONLY: Self = Self(O_RDONLY);
    /// Write-only access (`O_WRONLY`).
    pub const WRITE_ONLY: Self = Self(O_WRONLY);
    /// Read/write access (`O_RDWR`).
    pub const READ_WRITE: Self = Self(O_RDWR);

    /// Wraps a raw C flag word.
    #[must_use]
    pub const fn from_c(flags: i32) -> Self {
        Self(flags)
    }

    /// Returns the raw C flag word.
    #[must_use]
    pub const fn bits(self) -> i32 {
        self.0
    }

    /// Whether every bit of `flag` is set.
    #[must_use]
    pub const fn contains(self, flag: i32) -> bool {
        self.0 & flag == flag
    }

    /// Returns the access mode, or [`None`] for the invalid value `3`.
    ///
    /// The C dispatcher switches on `flags & O_ACCMODE` without a default arm and leaves the
    /// `fopen` mode string uninitialized for `3`; rejecting it avoids that undefined
    /// behaviour.
    #[must_use]
    pub const fn access(self) -> Option<AccessMode> {
        match self.0 & O_ACCMODE {
            O_RDONLY => Some(AccessMode::ReadOnly),
            O_WRONLY => Some(AccessMode::WriteOnly),
            O_RDWR => Some(AccessMode::ReadWrite),
            _ => None,
        }
    }

    /// Returns these flags with additional bits set.
    #[must_use]
    pub const fn with(self, flags: i32) -> Self {
        Self(self.0 | flags)
    }
}

impl From<i32> for OpenFlags {
    fn from(flags: i32) -> Self {
        Self(flags)
    }
}

impl From<OpenFlags> for i32 {
    fn from(flags: OpenFlags) -> Self {
        flags.0
    }
}

/// A virtual file, mirroring `struct VFile`.
///
/// Read, write, seek and size operations return [`std::io::Result`]; the C sentinel values
/// (`-1` for a failed seek or size, `0` for a failed read/write) are errors here. As with the
/// C trait, `read` and `write` may transfer fewer bytes than requested.
pub trait VFile {
    /// Reads up to `buffer.len()` bytes from the current position.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize>;

    /// Writes up to `buffer.len()` bytes at the current position.
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize>;

    /// Moves the read/write position and returns the new absolute position.
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64>;

    /// Returns the size in bytes.
    fn size(&self) -> io::Result<u64>;

    /// Sets the file length.
    fn truncate(&mut self, size: u64) -> io::Result<()>;

    /// Flushes buffered state, like the `sync` function pointer.
    fn sync(&mut self) -> io::Result<()>;

    /// Closes the file, like the `close` function pointer.
    ///
    /// Most backends only need to release their owned state on drop, so the default is a
    /// no-op. Backends that buffer output (the ZIP writer) commit it here.
    fn close(&mut self) -> io::Result<()> {
        Ok(())
    }

    /// Reads from the current position to the end.
    fn read_to_end(&mut self) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut buffer = [0; 0x2000];
        loop {
            let read = self.read(&mut buffer)?;
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buffer[..read]);
        }
    }
}

/// Kind of a directory entry, matching `enum VFSType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum VfsType {
    /// A regular file (`VFS_FILE`).
    File,
    /// A directory (`VFS_DIRECTORY`).
    Directory,
}

/// A single entry yielded by [`VDir::list_next`], matching `struct VDirEntry`.
///
/// The C code hands out a pointer whose `name` callback must be called before the next
/// entry; owning the name here removes that lifetime constraint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// Name as returned by the backend.
    pub name: String,
    /// File or directory.
    pub kind: VfsType,
}

/// A virtual directory, mirroring the function-pointer table of `struct VDir`.
pub trait VDir {
    /// Closes the directory, releasing its handle.
    fn close(&mut self) -> io::Result<()>;

    /// Restarts enumeration from the first entry.
    fn rewind(&mut self);

    /// Returns the next entry, or [`None`] at the end.
    fn list_next(&mut self) -> Option<DirEntry>;

    /// Opens `name` relative to this directory with C `O_*` flags.
    fn open_file(&mut self, name: &str, flags: OpenFlags) -> Option<Box<dyn VFile>>;

    /// Opens the subdirectory `name`.
    fn open_dir(&mut self, name: &str) -> Option<Box<dyn VDir>>;

    /// Deletes `name`, which may be a file or an empty directory.
    fn delete_file(&mut self, name: &str) -> bool;
}
