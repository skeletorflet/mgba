//! VFS dispatcher and helpers from `src/util/vfs.c`.
//!
//! [`open_path`] is the extension-based entry point: an existing directory opens as a
//! [`DiskDir`], `.zip` as a [`ZipDir`], `.lzma` as a decompressed [`LzmaFile`], `.devlist`
//! as a [`DeviceList`], and anything else as a [`DiskFile`]. [`open_file`] keeps the raw
//! `VFileOpen` behavior (the bytes on disk, archives included), while [`open_dir`] and
//! [`open_archive`] follow the `VDirOpen`/`VDirOpenArchive` split.
//!
//! The helpers at the bottom of `vfs.c` are also ported: [`readline`], the little-endian
//! readers and writers, [`separate_path`], [`is_absolute`], [`make_absolute`],
//! [`up_directory`], [`find_first`] and [`find_next_available`].

use std::io::{self, Error, ErrorKind};
use std::path::{Path, PathBuf};

use crate::devlist::DeviceList;
use crate::dirent::{DiskDir, DiskFile};
use crate::lzma::LzmaFile;
use crate::zip::ZipDir;
use crate::{AccessMode, OpenFlags, VDir, VFile};

/// A path opened by [`open_path`], either a file or a directory.
pub enum Opened {
    /// A virtual file.
    File(Box<dyn VFile>),
    /// A virtual directory.
    Dir(Box<dyn VDir>),
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
}

fn require_read_only(flags: OpenFlags, what: &'static str) -> io::Result<()> {
    match flags.access() {
        Some(AccessMode::ReadOnly) => Ok(()),
        _ => Err(Error::new(
            ErrorKind::Unsupported,
            format!("{what} only supports read-only access"),
        )),
    }
}

/// Opens `path` using the extension-based dispatcher.
///
/// Existing directories win over the extension. `O_RDWR` is rejected by the ZIP backend and
/// the read-only backends.
pub fn open_path(path: impl AsRef<Path>, flags: OpenFlags) -> io::Result<Opened> {
    let path = path.as_ref();
    if path.is_dir() {
        return DiskDir::open(path).map(|dir| Opened::Dir(Box::new(dir)));
    }
    match extension(path).as_deref() {
        Some("zip") => ZipDir::open(path, flags).map(|dir| Opened::Dir(Box::new(dir))),
        Some("lzma") => {
            require_read_only(flags, "LZMA files")?;
            LzmaFile::open(path).map(|file| Opened::File(Box::new(file)))
        }
        Some("devlist") => {
            require_read_only(flags, "device lists")?;
            DeviceList::open(path).map(|dir| Opened::Dir(Box::new(dir)))
        }
        _ => DiskFile::open(path, flags).map(|file| Opened::File(Box::new(file))),
    }
}

/// Opens a plain file, like `VFileOpen`.
///
/// This does not inspect the extension: a `.zip` or `.lzma` path opened here yields its raw
/// on-disk bytes. Use [`open_path`] for the decompressing archive behavior.
pub fn open_file(path: impl AsRef<Path>, flags: OpenFlags) -> io::Result<DiskFile> {
    DiskFile::open(path, flags)
}

/// Opens a directory, like `VDirOpen`, then falls back to an archive like `VDirOpenArchive`.
pub fn open_dir(path: impl AsRef<Path>) -> io::Result<Box<dyn VDir>> {
    let path = path.as_ref();
    match DiskDir::open(path) {
        Ok(dir) => Ok(Box::new(dir)),
        Err(error) => match extension(path).as_deref() {
            Some("devlist") => DeviceList::open(path).map(|dir| Box::new(dir) as Box<dyn VDir>),
            Some("lzma" | "7z") => Err(Error::new(
                ErrorKind::Unsupported,
                "7z archives are not supported; .lzma streams open as files",
            )),
            // `VDirOpenArchive` tries the archive backend even without a .zip extension.
            _ => ZipDir::open_read(path)
                .map(|dir| Box::new(dir) as Box<dyn VDir>)
                .map_err(|zip_error| {
                    if error.kind() == ErrorKind::NotFound {
                        zip_error
                    } else {
                        error
                    }
                }),
        },
    }
}

/// Opens an archive, like `VDirOpenArchive`.
///
/// ZIP is the only supported container. `.lzma`/`.7z` paths report
/// [`ErrorKind::Unsupported`] because the port exposes `.lzma` as a file, not a directory.
pub fn open_archive(path: impl AsRef<Path>, flags: OpenFlags) -> io::Result<Box<dyn VDir>> {
    let path = path.as_ref();
    match extension(path).as_deref() {
        Some("lzma" | "7z") => Err(Error::new(
            ErrorKind::Unsupported,
            "7z archives are not supported; .lzma streams open as files",
        )),
        _ => ZipDir::open(path, flags).map(|dir| Box::new(dir) as Box<dyn VDir>),
    }
}

/// Reads one line into `buffer`, like `VFileReadline`.
///
/// Stops after a newline (which is stored) or after `buffer.len() - 1` bytes, then appends a
/// NUL byte and returns the number of stored bytes. An empty buffer stores nothing and
/// returns 0; the C function would underflow its limit.
pub fn readline(file: &mut dyn VFile, buffer: &mut [u8]) -> io::Result<usize> {
    if buffer.is_empty() {
        return Ok(0);
    }
    let limit = buffer.len() - 1;
    let mut total = 0;
    while total < limit {
        let mut byte = [0u8; 1];
        if file.read(&mut byte)? == 0 {
            break;
        }
        buffer[total] = byte[0];
        total += 1;
        if byte[0] == b'\n' {
            break;
        }
    }
    buffer[total] = 0;
    Ok(total)
}

/// Writes a signed 32-bit word little-endian, like `VFileWrite32LE`.
pub fn write32_le(file: &mut dyn VFile, word: i32) -> io::Result<usize> {
    file.write(&word.to_le_bytes())
}

/// Writes a signed 16-bit word little-endian, like `VFileWrite16LE`.
pub fn write16_le(file: &mut dyn VFile, word: i16) -> io::Result<usize> {
    file.write(&word.to_le_bytes())
}

/// Reads a little-endian 32-bit word, like `VFileRead32LE`.
///
/// Returns [`None`] when fewer than four bytes were available; the partial read is still
/// consumed, matching the C function's short-read behavior.
pub fn read32_le(file: &mut dyn VFile) -> io::Result<Option<u32>> {
    let mut bytes = [0u8; 4];
    if file.read(&mut bytes)? == 4 {
        Ok(Some(u32::from_le_bytes(bytes)))
    } else {
        Ok(None)
    }
}

/// Reads a little-endian 16-bit word, like `VFileRead16LE`.
pub fn read16_le(file: &mut dyn VFile) -> io::Result<Option<u16>> {
    let mut bytes = [0u8; 2];
    if file.read(&mut bytes)? == 2 {
        Ok(Some(u16::from_le_bytes(bytes)))
    } else {
        Ok(None)
    }
}

/// The result of [`separate_path`], matching the three output parameters of `separatePath`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathParts {
    /// Directory portion: the text before the last `/`, or `"."`.
    pub dirname: String,
    /// File name without its extension.
    pub basename: String,
    /// Extension without the leading dot, or an empty string.
    pub extension: String,
}

/// Splits a path into directory, basename and extension, like `separatePath`.
///
/// The path separator is `/` (mGBA's `PATH_SEP`) on every platform. Unlike the C function,
/// the extension dot is searched only in the basename, so a dot in a directory name cannot
/// produce a bogus split. The output is not truncated to `PATH_MAX`.
#[must_use]
pub fn separate_path(path: &str) -> PathParts {
    let (dirname, tail) = match path.rfind('/') {
        Some(index) => {
            // `separatePath` keeps at least one character for the directory, so "/foo"
            // reports "/" rather than an empty string.
            let end = if index == 0 { 1 } else { index };
            (path[..end].to_owned(), &path[index + 1..])
        }
        None => (".".to_owned(), path),
    };
    let (basename, extension) = match tail.rfind('.') {
        Some(index) => (tail[..index].to_owned(), tail[index + 1..].to_owned()),
        None => (tail.to_owned(), String::new()),
    };
    PathParts {
        dirname,
        basename,
        extension,
    }
}

/// Whether `path` is absolute, like `isAbsolute`.
///
/// Uses [`Path::has_root`], which also treats a Windows drive root and UNC root as absolute.
#[must_use]
pub fn is_absolute(path: impl AsRef<Path>) -> bool {
    path.as_ref().has_root()
}

/// Resolves `path` against `base` and makes it absolute, like `makeAbsolute`.
///
/// Uses [`std::path::absolute`], so `.` and `..` are normalized without resolving symlinks
/// or requiring the path to exist (the C version uses `GetFullPathNameW`/`realpath` when
/// available).
#[must_use]
pub fn make_absolute(path: impl AsRef<Path>, base: impl AsRef<Path>) -> PathBuf {
    let path = path.as_ref();
    if is_absolute(path) {
        return path.to_path_buf();
    }
    let combined = base.as_ref().join(path);
    std::path::absolute(&combined).unwrap_or(combined)
}

/// Removes the last path component in place, like `upDirectory`.
///
/// Returns `false` when there is no parent (relative single component or filesystem root).
pub fn up_directory(path: &mut PathBuf) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if parent.as_os_str().is_empty() {
        return false;
    }
    *path = parent.to_path_buf();
    true
}

/// Returns the first file in `dir` accepted by `filter`, like `VDirFindFirst`.
///
/// Files rejected by the filter are closed, as in the C loop.
pub fn find_first(
    dir: &mut dyn VDir,
    mut filter: impl FnMut(&mut dyn VFile) -> bool,
) -> Option<Box<dyn VFile>> {
    dir.rewind();
    while let Some(entry) = dir.list_next() {
        let Some(mut file) = dir.open_file(&entry.name, OpenFlags::READ_ONLY) else {
            continue;
        };
        if filter(file.as_mut()) {
            return Some(file);
        }
        let _ = file.close();
    }
    None
}

/// Builds the next unused `basename + infix + N + suffix` name and opens it, like
/// `VDirFindNextAvailable`.
///
/// Names are inspected up to their last `.`, so `basename` must match the stem prefix and
/// the characters after `infix` must be a decimal number followed by `suffix`.
pub fn find_next_available(
    dir: &mut dyn VDir,
    basename: &str,
    infix: &str,
    suffix: &str,
    flags: OpenFlags,
) -> Option<Box<dyn VFile>> {
    dir.rewind();
    let mut next: u32 = 0;
    while let Some(entry) = dir.list_next() {
        let filename = entry.name;
        let stem = match filename.rfind('.') {
            Some(index) => &filename[..index],
            None => filename.as_str(),
        };
        let Some(position) = stem.rfind(infix) else {
            continue;
        };
        if position != basename.len() || !filename.starts_with(basename) {
            continue;
        }
        let rest = &filename[position + infix.len()..];
        let Some(number) = rest.strip_suffix(suffix).and_then(|digits| {
            if digits.is_empty() {
                None
            } else {
                digits.parse::<u32>().ok()
            }
        }) else {
            continue;
        };
        next = next.max(number.saturating_add(1));
    }
    dir.open_file(&format!("{basename}{infix}{next}{suffix}"), flags)
}
