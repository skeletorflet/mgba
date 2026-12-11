//! `RingFIFO`, ported from `src/util/ring-fifo.c`.
//!
//! The C implementation uses raw pointers and refuses a write/read that would need to wrap
//! when the buffer is not empty (it never splits an operation). This port keeps those exact
//! semantics, with indices instead of pointers.

pub struct RingFifo {
    data: Vec<u8>,
    read: usize,
    write: usize,
}

impl RingFifo {
    pub fn new(capacity: usize) -> Self {
        Self {
            data: vec![0; capacity],
            read: 0,
            write: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.data.len()
    }

    pub fn size(&self) -> usize {
        if self.read <= self.write {
            self.write - self.read
        } else {
            self.data.len() - self.read + self.write
        }
    }

    pub fn clear(&mut self) {
        self.read = 0;
        self.write = 0;
    }

    /// Writes the whole slice or nothing; returns the bytes written.
    pub fn write(&mut self, value: &[u8]) -> usize {
        let length = value.len();
        let capacity = self.data.len();
        let mut data = self.write;
        let end = self.read;

        if data.saturating_add(length) >= capacity {
            if end == 0 || end > data {
                // Wrapping now would make the buffer look empty.
                return 0;
            }
            data = 0;
        }

        let remaining = if data >= end {
            capacity - data
        } else {
            end - data
        };
        if remaining <= length {
            return 0;
        }
        if length > 0 {
            self.data[data..data + length].copy_from_slice(value);
        }
        self.write = data + length;
        length
    }

    /// Reads into `output`; returns the bytes read.
    pub fn read(&mut self, output: &mut [u8]) -> usize {
        let length = output.len();
        let capacity = self.data.len();
        let mut data = self.read;
        let end = self.write;

        if data.saturating_add(length) >= capacity {
            if end >= data {
                // Wrapping now would make the buffer look full.
                return 0;
            }
            data = 0;
        }

        let remaining = if data > end {
            capacity - data
        } else {
            end - data
        };
        if remaining < length {
            return 0;
        }
        if length > 0 {
            output.copy_from_slice(&self.data[data..data + length]);
        }
        self.read = data + length;
        length
    }
}

#[cfg(test)]
mod tests {
    use super::RingFifo;

    #[test]
    fn keeps_the_c_pointer_rules() {
        let mut fifo = RingFifo::new(8);
        assert_eq!(fifo.write(b"abc"), 3);
        assert_eq!(fifo.size(), 3);
        assert_eq!(fifo.write(b"defgh"), 0, "would wrap with data present");
        let mut out = [0u8; 3];
        assert_eq!(fifo.read(&mut out), 3);
        assert_eq!(&out, b"abc");
        assert_eq!(fifo.size(), 0);
        assert_eq!(fifo.read(&mut out), 0);
    }
}
