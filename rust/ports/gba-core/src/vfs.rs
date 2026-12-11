//! The file seam used by the core.
//!
//! `core.c` receives `struct VFile*` for ROM, BIOS, save, patch and symbol input and calls
//! `size`, `seek`, `read`, `write`, `map`, `unmap`, `close` and `sync`. Only the calls the GBA
//! core actually makes are modelled here. A file is a byte stream with a cursor; [`MemoryFile`]
//! is the in-memory implementation the tests and callers use, mirroring `VFileFromMemory` /
//! `VFileMemChunk`.

/// `SEEK_SET`/`SEEK_CUR`/`SEEK_END`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seek {
    /// Offset from the start of the file.
    Start,
    /// Offset from the current position.
    Current,
    /// Offset from the end of the file.
    End,
}

/// `struct VFile`.
///
/// Implementations keep the same contract as the C file backends: reads and writes start at the
/// cursor, short reads are possible at end of file, and `seek` returns the new position.
pub trait File {
    /// `vf->size(vf)`.
    fn size(&self) -> usize;

    /// `vf->seek(vf, offset, whence)`; returns the new absolute cursor.
    fn seek(&mut self, offset: i64, whence: Seek) -> usize;

    /// `vf->read(vf, buffer, count)`.
    fn read(&mut self, buffer: &mut [u8]) -> usize;

    /// `vf->write(vf, buffer, count)`.
    fn write(&mut self, buffer: &[u8]) -> usize;

    /// `vf->close(vf)`. The file is dropped by the caller.
    fn close(&mut self) {}

    /// `vf->sync(vf, buffer, size)`, used by save files.
    fn sync(&mut self, _buffer: &[u8]) -> bool {
        true
    }

    /// The current cursor, used by `mCoreLoadSymbols`'s restore.
    fn tell(&mut self) -> usize {
        self.seek(0, Seek::Current)
    }
}

/// In-memory `struct VFile`, matching `VFileFromMemory`/`VFileMemChunk`.
#[derive(Clone, Debug, Default)]
pub struct MemoryFile {
    data: Vec<u8>,
    position: usize,
}

impl MemoryFile {
    /// A readable file over a copy of `data` (`VFileFromMemory`).
    #[must_use]
    pub fn new(data: Vec<u8>) -> Self {
        Self { data, position: 0 }
    }

    /// An empty writable file (`VFileMemChunk` with a null buffer).
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// The backing bytes.
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The backing bytes, mutably.
    pub fn data_mut(&mut self) -> &mut Vec<u8> {
        &mut self.data
    }

    /// Replaces the bytes and resets the cursor.
    pub fn set_data(&mut self, data: Vec<u8>) {
        self.data = data;
        self.position = 0;
    }
}

/// Alias kept for callers that read `VFile` in the C code.
pub type VecFile = MemoryFile;

impl File for MemoryFile {
    fn size(&self) -> usize {
        self.data.len()
    }

    fn seek(&mut self, offset: i64, whence: Seek) -> usize {
        let base = match whence {
            Seek::Start => 0,
            Seek::Current => self.position as i64,
            Seek::End => self.data.len() as i64,
        };
        let position = base.saturating_add(offset).max(0) as usize;
        self.position = position;
        self.position
    }

    fn read(&mut self, buffer: &mut [u8]) -> usize {
        if self.position >= self.data.len() {
            return 0;
        }
        let available = (self.data.len() - self.position).min(buffer.len());
        buffer[..available].copy_from_slice(&self.data[self.position..self.position + available]);
        self.position += available;
        available
    }

    fn write(&mut self, buffer: &[u8]) -> usize {
        let end = self.position + buffer.len();
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[self.position..end].copy_from_slice(buffer);
        self.position = end;
        buffer.len()
    }

    fn sync(&mut self, buffer: &[u8]) -> bool {
        let position = self.position;
        self.position = 0;
        let written = self.write(buffer);
        self.position = position;
        written == buffer.len()
    }
}

impl From<Vec<u8>> for MemoryFile {
    fn from(data: Vec<u8>) -> Self {
        Self::new(data)
    }
}

impl From<&[u8]> for MemoryFile {
    fn from(data: &[u8]) -> Self {
        Self::new(data.to_vec())
    }
}
