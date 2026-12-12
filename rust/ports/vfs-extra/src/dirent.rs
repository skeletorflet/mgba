//! Directory backend from `src/util/vfs/vfs-dirent.c`.
//!
//! [`DiskDir`] is `VDirOpen`: it enumerates a real directory and opens files relative to
//! it. [`DiskFile`] is the `VFileOpen` flavor used by `openFile` (the `fopen`-based
//! `vfs-file.c` semantics). Both use [`std::fs`], so they behave the same on Windows and
//! POSIX.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, ReadDir};
use std::io::{Error, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::{AccessMode, DirEntry, O_APPEND, O_TRUNC, OpenFlags, VDir, VFile, VfsType};

/// A [`VFile`] with the `FILE*` semantics of `vfs-file.c`.
///
/// `VFileOpen` maps flags onto an `fopen` mode, so `O_CREAT` and `O_EXCL` are ignored and an
/// `O_RDWR` open without append/truncate creates a missing file, exactly like the `"r+b"`
/// fallback. [`VFile::truncate`] only grows the file, matching `_vffTruncate`.
pub struct DiskFile {
    file: File,
}

/// Maps C `O_*` flags onto `OpenOptions`, following the `VFileOpen` switch in `vfs.c`.
fn open_options(flags: OpenFlags) -> Option<OpenOptions> {
    let mut options = OpenOptions::new();
    match flags.access()? {
        AccessMode::ReadOnly => {
            options.read(true);
        }
        AccessMode::WriteOnly => {
            options.write(true).create(true);
            if !flags.contains(O_APPEND) {
                options.truncate(true);
            }
        }
        AccessMode::ReadWrite => {
            options.read(true).write(true);
            if flags.contains(O_APPEND) {
                options.append(true).create(true);
            } else if flags.contains(O_TRUNC) {
                options.create(true).truncate(true);
            }
        }
    }
    Some(options)
}

impl DiskFile {
    /// Opens `path` like `VFileOpen`.
    pub fn open(path: impl AsRef<Path>, flags: OpenFlags) -> std::io::Result<Self> {
        let path = path.as_ref();
        let options = open_options(flags)
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "invalid O_ACCMODE"))?;
        let plain_readwrite = flags.access() == Some(AccessMode::ReadWrite)
            && !flags.contains(O_APPEND)
            && !flags.contains(O_TRUNC);
        match options.open(path) {
            Ok(file) => Ok(Self { file }),
            Err(error) if plain_readwrite && error.kind() == ErrorKind::NotFound => {
                // VFileFOpen retries "r+b" as "w+b" when the file is missing.
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .open(path)
                    .map(|file| Self { file })
            }
            Err(error) => Err(error),
        }
    }

    /// Wraps an already-open file, like `VFileFromFILE`.
    #[must_use]
    pub fn from_file(file: File) -> Self {
        Self { file }
    }

    /// Returns a reference to the underlying file.
    #[must_use]
    pub fn file(&self) -> &File {
        &self.file
    }
}

impl VFile for DiskFile {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.read(&mut buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => {
                    return if total == 0 { Err(error) } else { Ok(total) };
                }
            }
        }
        Ok(total)
    }

    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.write(&buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => {
                    return if total == 0 { Err(error) } else { Ok(total) };
                }
            }
        }
        Ok(total)
    }

    fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
        self.file.seek(position)
    }

    fn size(&self) -> std::io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    fn truncate(&mut self, size: u64) -> std::io::Result<()> {
        // `_vffTruncate` never shrinks the file.
        if size > self.file.metadata()?.len() {
            self.file.set_len(size)?;
        }
        Ok(())
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// A [`VDir`] backed by a directory on the local filesystem.
///
/// The C `opendir`/`readdir` pair includes the `.` and `..` entries; [`std::fs::ReadDir`]
/// does not, so neither does this directory.
pub struct DiskDir {
    path: PathBuf,
    entries: Option<ReadDir>,
}

impl DiskDir {
    /// Opens an existing directory, like `VDirOpen`.
    pub fn open(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let metadata = fs::metadata(path)?;
        if !metadata.is_dir() {
            return Err(Error::new(ErrorKind::NotADirectory, "not a directory"));
        }
        // `opendir` happens in the C constructor, so surface permission/IO failures here
        // instead of hiding them behind an empty listing.
        let entries = fs::read_dir(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            entries: Some(entries),
        })
    }

    /// Returns the directory this handle refers to.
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

    fn join_name(&self, name: &str) -> PathBuf {
        // The C backend concatenates `path + PATH_SEP + name`, so an absolute-looking name
        // is still relative to the opened directory.
        let mut combined = OsString::from(self.path.as_os_str());
        combined.push("/");
        combined.push(name);
        PathBuf::from(combined)
    }
}

impl VDir for DiskDir {
    fn close(&mut self) -> std::io::Result<()> {
        self.entries = None;
        Ok(())
    }

    fn rewind(&mut self) {
        self.entries = None;
    }

    fn list_next(&mut self) -> Option<DirEntry> {
        let entry = self.entries()?.next()?.ok()?;
        let path = entry.path();
        let kind = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => VfsType::Directory,
            _ => VfsType::File,
        };
        Some(DirEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            kind,
        })
    }

    fn open_file(&mut self, name: &str, flags: OpenFlags) -> Option<Box<dyn VFile>> {
        DiskFile::open(self.join_name(name), flags)
            .ok()
            .map(|file| Box::new(file) as Box<dyn VFile>)
    }

    fn open_dir(&mut self, name: &str) -> Option<Box<dyn VDir>> {
        let path = self.join_name(name);
        DiskDir::open(&path)
            .ok()
            .map(|dir| Box::new(dir) as Box<dyn VDir>)
            .or_else(|| {
                crate::zip::ZipDir::open(&path, OpenFlags::READ_ONLY)
                    .ok()
                    .map(|dir| Box::new(dir) as Box<dyn VDir>)
            })
    }

    fn delete_file(&mut self, name: &str) -> bool {
        let path = self.join_name(name);
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => fs::remove_dir(path).is_ok(),
            Ok(_) => fs::remove_file(path).is_ok(),
            Err(_) => false,
        }
    }
}

/// Creates a directory, like `VDirCreate`.
///
/// Returns `true` when the directory exists afterwards, including when it was already there.
#[must_use]
pub fn create_dir(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match fs::create_dir(path) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => path.is_dir(),
        Err(_) => false,
    }
}
