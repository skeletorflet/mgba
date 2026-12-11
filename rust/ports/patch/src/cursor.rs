//! A read cursor over an in-memory patch, with the seek/read semantics of the C
//! `VFile` implementations the original code was written against (`vfs-mem.c`).

/// Where a seek starts from, matching `SEEK_SET`, `SEEK_CUR` and `SEEK_END`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seek {
    Start,
    Current,
    End,
}

/// A read-only cursor over a byte slice.
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    pub(crate) fn position(&self) -> usize {
        self.position
    }

    /// Seek exactly like `_vfmSeek`: negative or out-of-range positions fail and leave
    /// the cursor where it was, in which case `None` is returned.
    pub(crate) fn seek(&mut self, offset: i64, whence: Seek) -> Option<usize> {
        let position = match whence {
            Seek::Start => i128::from(offset),
            Seek::Current => self.position as i128 + i128::from(offset),
            Seek::End => self.data.len() as i128 + i128::from(offset),
        };
        if position < 0 || position > self.data.len() as i128 {
            return None;
        }
        self.position = position as usize;
        Some(self.position)
    }

    /// Read up to `buffer.len()` bytes, returning how many were available.
    pub(crate) fn read(&mut self, buffer: &mut [u8]) -> usize {
        let available = self.data.len() - self.position;
        let count = buffer.len().min(available);
        buffer[..count].copy_from_slice(&self.data[self.position..self.position + count]);
        self.position += count;
        count
    }
}
