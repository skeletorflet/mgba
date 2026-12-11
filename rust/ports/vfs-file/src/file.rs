//! `FILE*`-backed virtual file, mirroring `src/util/vfs/vfs-file.c`.

use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Origin for [`VFile::seek`], matching `SEEK_SET`, `SEEK_CUR` and `SEEK_END`.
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

/// A [`VFile`] backed by [`std::fs::File`], equivalent to mGBA's `struct VFileFILE`.
///
/// Methods return the same signed quantities as the C function pointers: an operation that
/// would return `-1` from `ftell`, or `0` from a failed `fread`/`fwrite`, does so here too.
pub struct VFile {
    file: File,
}

impl VFile {
    /// Opens `path` with a C `fopen` mode string, like `VFileFOpen`.
    ///
    /// The mode is parsed as `fopen` does: `r`, `w` or `a`, an optional `+`, and the
    /// implementation-specific `b`, `t`, `x` and `e` characters. `"r+b"` alone falls back
    /// to creating the file (`"w+b"`) when it does not exist, matching the C original.
    ///
    /// Returns [`None`] when `fopen` would return `NULL` (unknown mode, missing file for a
    /// read mode, permission or other I/O errors).
    #[must_use]
    pub fn open(path: impl AsRef<Path>, mode: &str) -> Option<Self> {
        let path = path.as_ref();
        let options = open_options(mode)?;
        match options.open(path) {
            Ok(file) => Some(Self { file }),
            Err(error) if error.kind() == ErrorKind::NotFound && mode == "r+b" => {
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

    /// Closes the file, like `_vffClose`.
    ///
    /// [`std::fs::File`] closes on drop and does not report `fclose` failures, so this
    /// flushes userspace state and reports the result; the C version almost always
    /// succeeds as well.
    #[must_use]
    pub fn close(mut self) -> bool {
        self.file.flush().is_ok()
    }

    /// Seeks like `_vffSeek`: calls `fseek` and returns the resulting `ftell` position.
    ///
    /// A failed seek leaves the position untouched, exactly as `fseek` followed by `ftell`
    /// does. Returns `-1` when the position cannot be queried.
    pub fn seek(&mut self, offset: i64, whence: Whence) -> i64 {
        // fseek rejects negative absolute offsets; ftell then reports the old position.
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
    ///
    /// Fills the buffer unless EOF or an error intervenes, and returns the byte count.
    pub fn read(&mut self, buffer: &mut [u8]) -> isize {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.read(&mut buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        total as isize
    }

    /// Reads one line like `VFileReadline`.
    ///
    /// Stops at a newline (included), at `buffer.len() - 1` bytes, or at EOF, then writes a
    /// NUL terminator and returns the number of bytes stored. An empty buffer stores nothing
    /// and returns 0 (the C original would underflow its size arithmetic).
    pub fn readline(&mut self, buffer: &mut [u8]) -> isize {
        if buffer.is_empty() {
            return 0;
        }
        let limit = buffer.len() - 1;
        let mut total = 0;
        while total < limit {
            let mut byte = [0u8; 1];
            match self.file.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    buffer[total] = byte[0];
                    total += 1;
                    if byte[0] == b'\n' {
                        break;
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        buffer[total] = 0;
        total as isize
    }

    /// Writes like `_vffWrite` (`fwrite` with element size 1), returning the byte count.
    pub fn write(&mut self, buffer: &[u8]) -> isize {
        let mut total = 0;
        while total < buffer.len() {
            match self.file.write(&buffer[total..]) {
                Ok(0) => break,
                Ok(count) => total += count,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        total as isize
    }

    /// Returns the file size like `_vffSize`, or `-1` when it cannot be determined.
    ///
    /// The C version seeks to the end and restores the position; [`std::fs::File`] reports
    /// the length without moving the cursor.
    #[must_use]
    pub fn size(&mut self) -> i64 {
        self.file.metadata().map_or(-1, |metadata| metadata.len() as i64)
    }

    /// Extends the file to `size` bytes with zeros, like `_vffTruncate`.
    ///
    /// The C original never shrinks a file: sizes at or below the current length are
    /// ignored. The file position is unchanged either way.
    pub fn truncate(&mut self, size: u64) {
        if let Ok(metadata) = self.file.metadata()
            && size > metadata.len()
        {
            let _ = self.file.set_len(size);
        }
    }

    /// Replaces the beginning of the file with `buffer` and flushes, like `_vffSync`.
    ///
    /// With a non-empty buffer, the data is written at offset 0 (or appended, when the file
    /// was opened in append mode) and the position is restored. Returns whether the write
    /// and flush succeeded.
    pub fn sync(&mut self, buffer: &[u8]) -> bool {
        if !buffer.is_empty() {
            let position = match self.file.stream_position() {
                Ok(position) => position,
                Err(_) => return false,
            };
            if self.file.seek(SeekFrom::Start(0)).is_err() {
                return false;
            }
            let written = self.write(buffer);
            let _ = self.file.seek(SeekFrom::Start(position));
            if written != buffer.len() as isize {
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

/// Parses a C `fopen` mode string into [`OpenOptions`].
fn open_options(mode: &str) -> Option<OpenOptions> {
    let mut chars = mode.chars();
    let first = chars.next()?;
    let mut update = false;
    let mut exclusive = false;
    for character in chars {
        match character {
            '+' => {
                if update {
                    return None;
                }
                update = true;
            }
            // `t` cannot be honored; std::fs::File is always binary.
            'b' | 't' | 'e' => {}
            'x' => exclusive = true,
            _ => return None,
        }
    }

    let mut options = OpenOptions::new();
    match first {
        'r' => {
            if exclusive {
                return None;
            }
            options.read(true);
            if update {
                options.write(true);
            }
        }
        'w' => {
            options.write(true);
            if update {
                options.read(true);
            }
            if exclusive {
                options.create_new(true);
            } else {
                options.create(true).truncate(true);
            }
        }
        'a' => {
            options.append(true);
            if update {
                options.read(true);
            }
            if exclusive {
                options.create_new(true);
            } else {
                options.create(true);
            }
        }
        _ => return None,
    }
    Some(options)
}
