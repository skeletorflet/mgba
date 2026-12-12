//! `mAudioBuffer`, the interleaved `i16` frame ring the resampler reads and writes.
//!
//! The C implementation wraps `mCircleBuffer` and only ever moves whole frames through
//! it, so this port keeps a frame ring directly: no byte conversion and no allocation
//! per write.

/// A ring of interleaved `i16` frames.
///
/// `capacity` is expressed in frames. Writes overwrite the oldest frames, like
/// `mAudioBufferWrite` (which calls `mCircleBufferWriteForce`).
#[derive(Clone, Debug)]
pub struct AudioBuffer {
    data: Vec<i16>,
    channels: usize,
    size: usize,
    read: usize,
    write: usize,
}

impl AudioBuffer {
    /// Creates a buffer holding `capacity_frames` frames of `channels` interleaved samples.
    pub fn new(capacity_frames: usize, channels: usize) -> Self {
        assert!(channels > 0, "an audio buffer needs at least one channel");
        Self {
            data: vec![0; capacity_frames * channels],
            channels,
            size: 0,
            read: 0,
            write: 0,
        }
    }

    /// Samples per frame.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Capacity in frames.
    pub fn capacity(&self) -> usize {
        self.data.len().checked_div(self.channels).unwrap_or(0)
    }

    /// Frames currently buffered.
    pub fn available(&self) -> usize {
        self.size
    }

    /// Whether the buffer holds every frame it can.
    pub fn full(&self) -> bool {
        self.size == self.capacity()
    }

    pub fn clear(&mut self) {
        self.size = 0;
        self.read = 0;
        self.write = 0;
    }

    /// Reads one sample by frame offset and channel, or zero past the end.
    ///
    /// The C `mAudioBufferPeek` indexes the interleaved data linearly, without bounding
    /// the channel, so this does the same.
    pub fn peek(&self, channel: usize, offset: usize) -> i16 {
        let capacity = self.capacity();
        if capacity == 0 {
            return 0;
        }
        let index = match offset
            .checked_mul(self.channels)
            .and_then(|base| base.checked_add(channel))
        {
            Some(index) if index < self.size * self.channels => index,
            _ => return 0,
        };
        let position = (self.read * self.channels + index) % self.data.len();
        self.data[position]
    }

    /// Writes whole frames, overwriting the oldest frames if needed.
    ///
    /// Returns the number of frames written, which is capped at the capacity.
    pub fn write(&mut self, samples: &[i16]) -> usize {
        let capacity = self.capacity();
        if capacity == 0 || self.channels == 0 {
            return 0;
        }
        let mut frames = samples.len() / self.channels;
        if frames == 0 {
            return 0;
        }
        let mut samples = samples;
        if frames > capacity {
            samples = &samples[(frames - capacity) * self.channels..];
            frames = capacity;
        }
        if self.size + frames > capacity {
            self.discard(self.size + frames - capacity);
        }
        let total = capacity * self.channels;
        let start = self.write * self.channels;
        let end = start + frames * self.channels;
        if end <= total {
            self.data[start..end].copy_from_slice(samples);
        } else {
            let first = total - start;
            self.data[start..].copy_from_slice(&samples[..first]);
            self.data[..end - total].copy_from_slice(&samples[first..]);
        }
        self.write = (self.write + frames) % capacity;
        self.size += frames;
        frames
    }

    /// Reads up to `output.len() / channels` frames into `output`.
    ///
    /// Returns the number of frames read.
    pub fn read(&mut self, output: &mut [i16]) -> usize {
        let capacity = self.capacity();
        if capacity == 0 || self.size == 0 {
            return 0;
        }
        let frames = (output.len() / self.channels).min(self.size);
        if frames == 0 {
            return 0;
        }
        let total = capacity * self.channels;
        let start = self.read * self.channels;
        let end = start + frames * self.channels;
        if end <= total {
            output[..frames * self.channels].copy_from_slice(&self.data[start..end]);
        } else {
            let first = total - start;
            output[..first].copy_from_slice(&self.data[start..]);
            output[first..frames * self.channels].copy_from_slice(&self.data[..end - total]);
        }
        self.read = (self.read + frames) % capacity;
        self.size -= frames;
        frames
    }

    /// Discards up to `count` frames, returning how many were discarded.
    pub fn discard(&mut self, count: usize) -> usize {
        let capacity = self.capacity();
        let frames = count.min(self.size);
        if capacity == 0 || frames == 0 {
            return 0;
        }
        self.read = (self.read + frames) % capacity;
        self.size -= frames;
        frames
    }

    /// Copies up to `output.len() / channels` frames starting at a logical frame offset.
    ///
    /// Returns the number of frames copied.
    pub fn dump(&self, output: &mut [i16], offset: usize) -> usize {
        let capacity = self.capacity();
        if capacity == 0 || self.size <= offset {
            return 0;
        }
        let frames = (output.len() / self.channels).min(self.size - offset);
        if frames == 0 {
            return 0;
        }
        let total = capacity * self.channels;
        let start = (self.read + offset) % capacity * self.channels;
        let end = start + frames * self.channels;
        if end <= total {
            output[..frames * self.channels].copy_from_slice(&self.data[start..end]);
        } else {
            let first = total - start;
            output[..first].copy_from_slice(&self.data[start..]);
            output[first..frames * self.channels].copy_from_slice(&self.data[..end - total]);
        }
        frames
    }
}

impl PartialEq for AudioBuffer {
    fn eq(&self, other: &Self) -> bool {
        self.channels == other.channels
            && self.size == other.size
            && self.read == other.read
            && self.data == other.data
    }
}

impl Eq for AudioBuffer {}

#[cfg(test)]
mod tests {
    use super::AudioBuffer;

    #[test]
    fn overwrites_the_oldest_frames() {
        let mut buffer = AudioBuffer::new(2, 2);
        assert_eq!(buffer.write(&[1, 10, 2, 20, 3, 30]), 2);
        assert_eq!(buffer.available(), 2);
        let mut out = [0i16; 4];
        assert_eq!(buffer.read(&mut out), 2);
        assert_eq!(out, [2, 20, 3, 30]);
    }

    #[test]
    fn peeks_interleaved_channels() {
        let mut buffer = AudioBuffer::new(4, 2);
        buffer.write(&[1, 10, 2, 20]);
        assert_eq!(buffer.peek(0, 0), 1);
        assert_eq!(buffer.peek(1, 0), 10);
        assert_eq!(buffer.peek(1, 1), 20);
        assert_eq!(buffer.peek(0, 2), 0);
    }

    #[test]
    fn wraps_reads_and_writes() {
        let mut buffer = AudioBuffer::new(4, 1);
        assert_eq!(buffer.write(&[1, 2, 3]), 3);
        let mut out = [0i16; 2];
        assert_eq!(buffer.read(&mut out), 2);
        assert_eq!(out, [1, 2]);
        assert_eq!(buffer.write(&[4, 5, 6]), 3);
        let mut all = [0i16; 4];
        assert_eq!(buffer.dump(&mut all, 0), 4);
        assert_eq!(all, [3, 4, 5, 6]);
    }

    #[test]
    fn write_keeps_the_newest_frames() {
        let mut buffer = AudioBuffer::new(4, 1);
        assert_eq!(buffer.write(&[1, 2, 3, 4, 5, 6]), 4);
        let mut out = [0i16; 4];
        assert_eq!(buffer.dump(&mut out, 0), 4);
        assert_eq!(out, [3, 4, 5, 6]);
    }
}
