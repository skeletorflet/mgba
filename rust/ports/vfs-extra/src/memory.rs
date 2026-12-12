//! Shared read-only memory file used by the archive backends.

use std::io::{Error, ErrorKind, Result, SeekFrom};

/// A read-only `VFile` over an owned byte buffer.
///
/// Seeking follows `VFileMemChunk`'s bounds checks but never extends the buffer, so seeking
/// past the end is allowed and a later read returns zero bytes, as it does after a seek in
/// the C archive handles.
pub(crate) struct ReadOnlyFile {
    data: Vec<u8>,
    offset: usize,
}

impl ReadOnlyFile {
    pub(crate) fn new(data: Vec<u8>) -> Self {
        Self { data, offset: 0 }
    }

    pub(crate) fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        // A seek may have moved past the end; clamp only the slice, not the position, so a
        // later seek back is still relative to where the caller left it.
        let start = self.offset.min(self.data.len());
        let count = buffer.len().min(self.data.len() - start);
        buffer[..count].copy_from_slice(&self.data[start..start + count]);
        self.offset += count;
        Ok(count)
    }

    pub(crate) fn seek(&mut self, position: SeekFrom) -> Result<u64> {
        let target = match position {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::Current(offset) => self.offset as i128 + i128::from(offset),
            SeekFrom::End(offset) => self.data.len() as i128 + i128::from(offset),
        };
        if target < 0 {
            return Err(Error::new(ErrorKind::InvalidInput, "negative seek"));
        }
        let target = usize::try_from(target)
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "seek overflow"))?;
        self.offset = target;
        Ok(target as u64)
    }

    pub(crate) fn size(&self) -> Result<u64> {
        Ok(self.data.len() as u64)
    }

    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.data
    }
}
