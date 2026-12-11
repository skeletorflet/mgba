//! `VFile` backends, ported from `src/util/vfs/vfs-mem.c` and `vfs-fifo.c`.
//!
//! The Rust API is a trait with owned state and `std::io` errors, per ADR-004. `MemoryFile`
//! mirrors `VFileMemChunk` (owned, grows on seek/write); `FifoFile` mirrors `VFileFIFO` over a
//! `CircleBuffer`. `VFileFromMemory`/`VFileFromConstMemory` (borrowed, fixed-size) are not
//! represented yet: they need a lifetime-carrying file and no core consumer has required one.

use std::io::{Error, ErrorKind, Result, SeekFrom};

use crate::circle_buffer::CircleBuffer;

pub trait VFile {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize>;
    fn write(&mut self, buffer: &[u8]) -> Result<usize>;
    fn seek(&mut self, position: SeekFrom) -> Result<u64>;
    fn size(&self) -> Result<u64>;
    fn truncate(&mut self, size: u64) -> Result<()>;
    fn sync(&mut self) -> Result<()>;
}

/// `VFileMemChunk`: an owned, expanding memory file.
pub struct MemoryFile {
    data: Vec<u8>,
    offset: usize,
}

impl MemoryFile {
    pub fn new() -> Self {
        Self {
            data: Vec::new(),
            offset: 0,
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            data: bytes.to_vec(),
            offset: 0,
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.data
    }

    fn position(&self, offset: i64, base: u64) -> Result<usize> {
        let position = base as i128 + offset as i128;
        if position < 0 {
            return Err(Error::new(ErrorKind::InvalidInput, "negative seek"));
        }
        usize::try_from(position).map_err(|_| Error::new(ErrorKind::InvalidInput, "seek overflow"))
    }
}

impl Default for MemoryFile {
    fn default() -> Self {
        Self::new()
    }
}

impl VFile for MemoryFile {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let available = self.data.len().saturating_sub(self.offset);
        let count = buffer.len().min(available);
        buffer[..count].copy_from_slice(&self.data[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        let end = self
            .offset
            .checked_add(buffer.len())
            .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "write overflow"))?;
        if end > self.data.len() {
            self.data.resize(end, 0);
        }
        self.data[self.offset..end].copy_from_slice(buffer);
        self.offset = end;
        Ok(buffer.len())
    }

    fn seek(&mut self, position: SeekFrom) -> Result<u64> {
        let target = match position {
            SeekFrom::Start(offset) => usize::try_from(offset)
                .map_err(|_| Error::new(ErrorKind::InvalidInput, "seek overflow"))?,
            SeekFrom::Current(offset) => self.position(offset, self.offset as u64)?,
            SeekFrom::End(offset) => self.position(offset, self.data.len() as u64)?,
        };
        // VFileMemChunk extends the file when seeking past the end.
        if target > self.data.len() {
            self.data.resize(target, 0);
        }
        self.offset = target;
        Ok(target as u64)
    }

    fn size(&self) -> Result<u64> {
        Ok(self.data.len() as u64)
    }

    fn truncate(&mut self, size: u64) -> Result<()> {
        let size = usize::try_from(size)
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "truncate overflow"))?;
        self.data.resize(size, 0);
        if self.offset > size {
            self.offset = size;
        }
        Ok(())
    }

    fn sync(&mut self) -> Result<()> {
        Ok(())
    }
}

/// `VFileFIFO`: a file view over a `CircleBuffer` (no seek, no map).
pub struct FifoFile {
    buffer: CircleBuffer,
}

impl FifoFile {
    pub fn new(capacity: usize) -> Self {
        Self {
            buffer: CircleBuffer::new(capacity),
        }
    }

    pub fn buffer(&self) -> &CircleBuffer {
        &self.buffer
    }

    pub fn buffer_mut(&mut self) -> &mut CircleBuffer {
        &mut self.buffer
    }
}

impl VFile for FifoFile {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        Ok(self.buffer.read(buffer))
    }

    fn write(&mut self, buffer: &[u8]) -> Result<usize> {
        Ok(self.buffer.write(buffer))
    }

    fn seek(&mut self, _position: SeekFrom) -> Result<u64> {
        Ok(0)
    }

    fn size(&self) -> Result<u64> {
        Ok(self.buffer.size() as u64)
    }

    fn truncate(&mut self, size: u64) -> Result<()> {
        if size == 0 {
            self.buffer.clear();
        }
        Ok(())
    }

    fn sync(&mut self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::SeekFrom;

    use super::{FifoFile, MemoryFile, VFile};

    #[test]
    fn memory_file_grows_and_seeks() {
        let mut file = MemoryFile::new();
        assert_eq!(file.write(b"hello").unwrap(), 5);
        assert_eq!(file.seek(SeekFrom::Start(10)).unwrap(), 10);
        assert_eq!(file.size().unwrap(), 10);
        assert_eq!(file.read(&mut [0u8; 4]).unwrap(), 0);
        assert_eq!(file.seek(SeekFrom::Start(2)).unwrap(), 2);
        let mut out = [0u8; 3];
        assert_eq!(file.read(&mut out).unwrap(), 3);
        assert_eq!(&out, b"llo");
        assert!(file.seek(SeekFrom::Current(-100)).is_err());
    }

    #[test]
    fn fifo_does_not_seek_and_truncate_zero_clears() {
        let mut file = FifoFile::new(8);
        assert_eq!(file.write(b"abcd").unwrap(), 4);
        assert_eq!(file.seek(SeekFrom::Start(3)).unwrap(), 0);
        let mut out = [0u8; 2];
        assert_eq!(file.read(&mut out).unwrap(), 2);
        assert_eq!(&out, b"ab");
        file.truncate(0).unwrap();
        assert_eq!(file.size().unwrap(), 0);
    }
}
