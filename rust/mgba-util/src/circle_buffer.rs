//! `mCircleBuffer`, ported from `src/util/circle-buffer.c`.
//!
//! The C implementation stores a read pointer, a write pointer and an explicit size; writes
//! and reads wrap inside the buffer, `write_force` overwrites the oldest bytes, and `dump`
//! reads without consuming. The port keeps those semantics with indices.

pub struct CircleBuffer {
    data: Vec<u8>,
    size: usize,
    read: usize,
    write: usize,
}

impl CircleBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            data: vec![0; capacity],
            size: 0,
            read: 0,
            write: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn clear(&mut self) {
        self.size = 0;
        self.read = 0;
        self.write = 0;
    }

    /// Writes the whole slice or nothing; returns the bytes written.
    pub fn write(&mut self, input: &[u8]) -> usize {
        let length = input.len();
        let capacity = self.data.len();
        if self.size + length > capacity {
            return 0;
        }
        let remaining = capacity - self.write;
        if length <= remaining {
            self.data[self.write..self.write + length].copy_from_slice(input);
            self.write = if length == remaining {
                0
            } else {
                self.write + length
            };
        } else {
            self.data[self.write..].copy_from_slice(&input[..remaining]);
            self.data[..length - remaining].copy_from_slice(&input[remaining..]);
            self.write = length - remaining;
        }
        self.size += length;
        length
    }

    /// Reads up to `output.len()` bytes; returns how many were read.
    pub fn read(&mut self, output: &mut [u8]) -> usize {
        let length = output.len().min(self.size);
        self.take(length, Some(output));
        length
    }

    /// Discards up to `length` bytes; returns how many were discarded.
    pub fn discard(&mut self, length: usize) -> usize {
        let length = length.min(self.size);
        self.take(length, None);
        length
    }

    fn take(&mut self, length: usize, output: Option<&mut [u8]>) {
        if self.size == 0 || length == 0 {
            return;
        }
        let capacity = self.data.len();
        let remaining = capacity - self.read;
        if length <= remaining {
            if let Some(out) = output {
                out[..length].copy_from_slice(&self.data[self.read..self.read + length]);
            }
            self.read = if length == remaining {
                0
            } else {
                self.read + length
            };
        } else {
            if let Some(out) = output {
                out[..remaining].copy_from_slice(&self.data[self.read..]);
                out[remaining..length].copy_from_slice(&self.data[..length - remaining]);
            }
            self.read = length - remaining;
        }
        self.size -= length;
    }

    /// Writes all of `input`, overwriting the oldest bytes if needed.
    pub fn write_force(&mut self, input: &[u8]) -> usize {
        let capacity = self.data.len();
        if capacity == 0 {
            return 0;
        }
        let input = if input.len() > capacity {
            &input[input.len() - capacity..]
        } else {
            input
        };
        if self.size + input.len() > capacity {
            self.discard(self.size + input.len() - capacity);
        }
        self.write(input)
    }

    /// Writes as much as fits, truncating the tail of `input`.
    pub fn write_truncate(&mut self, input: &[u8]) -> usize {
        let capacity = self.data.len();
        let length = if self.size + input.len() > capacity {
            capacity - self.size
        } else {
            input.len()
        };
        self.write(&input[..length])
    }

    /// Copies up to `output.len()` bytes starting at a logical `offset`, without consuming.
    pub fn dump(&self, output: &mut [u8], offset: usize) -> usize {
        let capacity = self.data.len();
        if self.size <= offset {
            return 0;
        }
        let length = output.len().min(self.size - offset);
        let mut data = self.read;
        let mut remaining = capacity - self.read;
        let mut offset = offset;
        if offset > 0 {
            if remaining >= offset {
                data += offset;
                remaining -= offset;
            } else {
                offset -= remaining;
                data = offset;
            }
        }
        if length <= remaining {
            output[..length].copy_from_slice(&self.data[data..data + length]);
        } else {
            output[..remaining].copy_from_slice(&self.data[data..data + remaining]);
            output[remaining..length].copy_from_slice(&self.data[..length - remaining]);
        }
        length
    }

    pub fn write_u8(&mut self, value: u8) -> bool {
        self.write(&[value]) == 1
    }

    pub fn write_u16(&mut self, value: u16) -> bool {
        self.write(&value.to_ne_bytes()) == 2
    }

    pub fn write_u32(&mut self, value: u32) -> bool {
        self.write(&value.to_ne_bytes()) == 4
    }

    pub fn read_u8(&mut self) -> Option<u8> {
        if self.size < 1 {
            return None;
        }
        let mut bytes = [0u8; 1];
        self.read(&mut bytes);
        Some(bytes[0])
    }

    pub fn read_u16(&mut self) -> Option<u16> {
        if self.size < 2 {
            return None;
        }
        let mut bytes = [0u8; 2];
        self.read(&mut bytes);
        Some(u16::from_ne_bytes(bytes))
    }

    pub fn read_u32(&mut self) -> Option<u32> {
        if self.size < 4 {
            return None;
        }
        let mut bytes = [0u8; 4];
        self.read(&mut bytes);
        Some(u32::from_ne_bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::CircleBuffer;

    #[test]
    fn wraps_and_keeps_size() {
        let mut buffer = CircleBuffer::new(8);
        assert_eq!(buffer.write(b"abcdef"), 6);
        let mut out = [0u8; 4];
        assert_eq!(buffer.read(&mut out), 4);
        assert_eq!(&out, b"abcd");
        assert_eq!(buffer.write(b"ghij"), 4); // wraps over the end and the start
        let mut all = [0u8; 6];
        assert_eq!(buffer.read(&mut all), 6);
        assert_eq!(&all, b"efghij");
    }

    #[test]
    fn force_keeps_the_newest_bytes() {
        let mut buffer = CircleBuffer::new(4);
        assert_eq!(buffer.write(b"abcdef"), 0, "does not fit");
        assert_eq!(buffer.write_force(b"abcdef"), 4);
        let mut out = [0u8; 4];
        assert_eq!(buffer.read(&mut out), 4);
        assert_eq!(&out, b"cdef");
    }

    #[test]
    fn dump_does_not_consume_and_wraps() {
        let mut buffer = CircleBuffer::new(4);
        assert_eq!(buffer.write(b"abcd"), 4);
        let mut out = [0u8; 2];
        assert_eq!(buffer.read(&mut out), 2);
        assert_eq!(buffer.write(b"ef"), 2);
        let mut all = [0u8; 4];
        assert_eq!(buffer.dump(&mut all, 0), 4);
        assert_eq!(&all, b"cdef");
        assert_eq!(buffer.size(), 4);
    }
}
