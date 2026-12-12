//! ZIP backend from `src/util/vfs/vfs-zip.c`.
//!
//! [`ZipDir`] opens an archive for reading (`zip_stat`/`zip_fopen` in the C libzip build)
//! or for creating entries (`zip_file_add` on `VFile::close`). Lookup uses the archive's
//! exact entry names: like `zip_stat` with the libzip backend, it is case-sensitive, and a
//! nested entry must be opened by its full `dir/file` name. A basename only resolves an
//! entry that is actually stored at the archive root.
//!
//! Unlike the C reader, which keeps a 1 KiB expanding block buffer and reopens the entry
//! when seeking backwards, a read entry is decompressed into memory when it is opened.
//! That makes [`VFile::seek`] and [`VFile::size`] exact for arbitrary archives at the cost
//! of holding the whole uncompressed entry.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{self, Cursor, Error, ErrorKind, Read, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::memory::ReadOnlyFile;
use crate::{AccessMode, DirEntry, O_CREAT, O_EXCL, O_TRUNC, OpenFlags, VDir, VFile, VfsType};

fn zip_error(error: zip::result::ZipError) -> Error {
    Error::new(ErrorKind::InvalidData, error)
}

fn unsupported(message: &'static str) -> Error {
    Error::new(ErrorKind::Unsupported, message)
}

#[derive(Clone, Debug)]
struct EntryMeta {
    name: String,
    kind: VfsType,
}

struct WriteState {
    writer: Option<ZipWriter<Cursor<Vec<u8>>>>,
}

/// A [`VDir`] over a ZIP archive.
///
/// `open(path, O_RDONLY)` reads an archive. `open(path, O_WRONLY | O_CREAT)` creates it,
/// optionally truncating with `O_TRUNC`; without `O_TRUNC` new entries are appended to an
/// existing archive. `O_RDWR` is rejected, as it is by the minizip build of the C file.
pub struct ZipDir {
    path: PathBuf,
    entries: Rc<RefCell<Vec<EntryMeta>>>,
    index: usize,
    write: Option<Rc<RefCell<WriteState>>>,
}

fn entries_from_archive<R: Read + io::Seek>(archive: &mut ZipArchive<R>) -> Vec<EntryMeta> {
    let mut entries = Vec::with_capacity(archive.len());
    for index in 0..archive.len() {
        let name = match archive.name_for_index(index) {
            Some(Ok(name)) => name.into_owned(),
            // The C backend exposes the raw archive byte string. A name that is not valid
            // UTF-8 (and is not CP437) has no Rust `String` equivalent, so it is skipped.
            Some(Err(_)) | None => continue,
        };
        entries.push(EntryMeta {
            kind: if name.ends_with('/') {
                VfsType::Directory
            } else {
                VfsType::File
            },
            name,
        });
    }
    entries
}

impl ZipDir {
    /// Opens an archive with C `O_*` flags.
    pub fn open(path: impl AsRef<Path>, flags: OpenFlags) -> io::Result<Self> {
        match flags
            .access()
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "invalid O_ACCMODE"))?
        {
            AccessMode::ReadOnly => Self::open_read(path),
            AccessMode::WriteOnly => Self::open_write(path.as_ref(), flags),
            AccessMode::ReadWrite => Err(unsupported(
                "ZIP archives do not support mixed read/write access",
            )),
        }
    }

    /// Opens an archive for reading, like `VDirOpenZip(path, O_RDONLY)`.
    pub fn open_read(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file).map_err(zip_error)?;
        let entries = entries_from_archive(&mut archive);
        drop(archive);
        Ok(Self {
            path: path.to_path_buf(),
            entries: Rc::new(RefCell::new(entries)),
            index: 0,
            write: None,
        })
    }

    fn open_write(path: &Path, flags: OpenFlags) -> io::Result<Self> {
        let exists = path.exists();
        if exists && flags.contains(O_EXCL) {
            return Err(Error::new(
                ErrorKind::AlreadyExists,
                "archive already exists",
            ));
        }
        if !exists && !flags.contains(O_CREAT) {
            return Err(Error::new(
                ErrorKind::NotFound,
                "archive does not exist and O_CREAT was not set",
            ));
        }

        let mut entries = Vec::new();
        let mut cursor = Cursor::new(Vec::new());
        if exists && !flags.contains(O_TRUNC) {
            let bytes = fs::read(path)?;
            if !bytes.is_empty() {
                let mut archive = ZipArchive::new(Cursor::new(&bytes)).map_err(zip_error)?;
                entries = entries_from_archive(&mut archive);
                cursor = Cursor::new(bytes);
            }
        }
        let writer = if cursor.get_ref().is_empty() {
            ZipWriter::new(cursor)
        } else {
            ZipWriter::new_append(cursor).map_err(zip_error)?
        };

        Ok(Self {
            path: path.to_path_buf(),
            entries: Rc::new(RefCell::new(entries)),
            index: 0,
            write: Some(Rc::new(RefCell::new(WriteState {
                writer: Some(writer),
            }))),
        })
    }

    /// Returns the archive path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether this handle creates entries instead of reading them.
    #[must_use]
    pub fn is_writable(&self) -> bool {
        self.write.is_some()
    }

    fn finish_write(&mut self) -> io::Result<()> {
        let Some(shared) = self.write.take() else {
            return Ok(());
        };
        let writer = shared
            .borrow_mut()
            .writer
            .take()
            .ok_or_else(|| Error::new(ErrorKind::BrokenPipe, "archive already finished"))?;
        let cursor = writer.finish().map_err(zip_error)?;
        fs::write(&self.path, cursor.into_inner())
    }
}

impl Drop for ZipDir {
    fn drop(&mut self) {
        // The C backend requires an explicit close; committing on drop as well avoids
        // losing an archive when a caller lets the handle fall out of scope.
        let _ = self.finish_write();
    }
}

impl VDir for ZipDir {
    fn close(&mut self) -> io::Result<()> {
        self.finish_write()
    }

    fn rewind(&mut self) {
        self.index = 0;
    }

    fn list_next(&mut self) -> Option<DirEntry> {
        let entries = self.entries.borrow();
        let entry = entries.get(self.index)?.clone();
        self.index += 1;
        Some(DirEntry {
            name: entry.name,
            kind: entry.kind,
        })
    }

    fn open_file(&mut self, name: &str, flags: OpenFlags) -> Option<Box<dyn VFile>> {
        match flags.access()? {
            AccessMode::ReadOnly => {
                // The write-mode archive has no reader attached; the minizip C build also
                // cannot read entries from its write handle.
                if self.write.is_some() {
                    return None;
                }
                ZipFile::open(&self.path, name)
                    .ok()
                    .map(|file| Box::new(file) as Box<dyn VFile>)
            }
            AccessMode::WriteOnly => {
                let shared = self.write.as_ref()?.clone();
                Some(Box::new(ZipWriteFile::new(
                    shared,
                    Rc::clone(&self.entries),
                    name.to_owned(),
                )))
            }
            AccessMode::ReadWrite => None,
        }
    }

    fn open_dir(&mut self, _name: &str) -> Option<Box<dyn VDir>> {
        // `_vdzOpenDir` is unimplemented.
        None
    }

    fn delete_file(&mut self, _name: &str) -> bool {
        // `_vdzDeleteFile` is unimplemented.
        false
    }
}

/// A read-only entry opened from a [`ZipDir`].
pub struct ZipFile {
    file: ReadOnlyFile,
}

impl ZipFile {
    fn open(path: &Path, name: &str) -> io::Result<Self> {
        let file = File::open(path)?;
        let mut archive = ZipArchive::new(file).map_err(zip_error)?;
        let index = archive.index_for_name(name).ok_or_else(|| {
            Error::new(ErrorKind::NotFound, format!("no ZIP entry named {name:?}"))
        })?;
        let mut entry = archive.by_index(index).map_err(zip_error)?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data)?;
        Ok(Self {
            file: ReadOnlyFile::new(data),
        })
    }

    /// Returns the decompressed bytes.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.file.as_slice()
    }
}

impl VFile for ZipFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.file.read(buffer)
    }

    fn write(&mut self, _buffer: &[u8]) -> io::Result<usize> {
        Err(unsupported("ZIP entries opened for reading are read-only"))
    }

    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }

    fn size(&self) -> io::Result<u64> {
        self.file.size()
    }

    fn truncate(&mut self, _size: u64) -> io::Result<()> {
        // `_vfzTruncate` is a no-op.
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Err(unsupported(
            "ZIP entries opened for reading cannot be synced",
        ))
    }
}

/// A writable entry buffered by [`ZipDir`].
///
/// The entry is added to the archive when [`VFile::close`] is called (or when it is dropped),
/// which is where `_vfzClose` calls `zip_file_add`. `truncate` is a no-op and `sync` fails,
/// matching the C writer.
struct ZipWriteFile {
    shared: Rc<RefCell<WriteState>>,
    entries: Rc<RefCell<Vec<EntryMeta>>>,
    name: String,
    buffer: Vec<u8>,
    offset: usize,
    committed: bool,
}

impl ZipWriteFile {
    fn new(
        shared: Rc<RefCell<WriteState>>,
        entries: Rc<RefCell<Vec<EntryMeta>>>,
        name: String,
    ) -> Self {
        Self {
            shared,
            entries,
            name,
            buffer: Vec::new(),
            offset: 0,
            committed: false,
        }
    }

    fn commit(&mut self) -> io::Result<()> {
        if self.committed {
            return Ok(());
        }
        let directory = self.name.ends_with('/');
        {
            let mut state = self.shared.borrow_mut();
            let writer = state
                .writer
                .as_mut()
                .ok_or_else(|| Error::new(ErrorKind::BrokenPipe, "archive already finished"))?;
            if directory {
                writer
                    .add_directory(self.name.as_str(), SimpleFileOptions::default())
                    .map_err(zip_error)?;
            } else {
                writer
                    .start_file(self.name.as_str(), SimpleFileOptions::default())
                    .map_err(zip_error)?;
                if let Err(error) = writer.write_all(&self.buffer) {
                    let _ = writer.abort_file();
                    return Err(error);
                }
            }
        }
        let kind = if directory {
            VfsType::Directory
        } else {
            VfsType::File
        };
        let mut entries = self.entries.borrow_mut();
        if !entries.iter().any(|entry| entry.name == self.name) {
            entries.push(EntryMeta {
                name: self.name.clone(),
                kind,
            });
        }
        self.committed = true;
        Ok(())
    }
}

impl Drop for ZipWriteFile {
    fn drop(&mut self) {
        let _ = self.commit();
    }
}

impl VFile for ZipWriteFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let available = self.buffer.len().saturating_sub(self.offset);
        let count = buffer.len().min(available);
        buffer[..count].copy_from_slice(&self.buffer[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }

    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.committed {
            return Err(Error::new(ErrorKind::BrokenPipe, "entry already committed"));
        }
        let end = self
            .offset
            .checked_add(buffer.len())
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "write overflow"))?;
        if end > self.buffer.len() {
            self.buffer.resize(end, 0);
        }
        self.buffer[self.offset..end].copy_from_slice(buffer);
        self.offset = end;
        Ok(buffer.len())
    }

    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        let target = match position {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::Current(offset) => self.offset as i128 + i128::from(offset),
            SeekFrom::End(offset) => self.buffer.len() as i128 + i128::from(offset),
        };
        if target < 0 {
            return Err(Error::new(ErrorKind::InvalidInput, "negative seek"));
        }
        let target = usize::try_from(target)
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "seek overflow"))?;
        self.offset = target;
        Ok(target as u64)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.buffer.len() as u64)
    }

    fn truncate(&mut self, _size: u64) -> io::Result<()> {
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        Err(unsupported("ZIP entries cannot be synced before close"))
    }

    fn close(&mut self) -> io::Result<()> {
        self.commit()
    }
}
