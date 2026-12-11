//! `mAudioBuffer`, ported from `src/util/audio-buffer.c`.
//!
//! A frame-oriented view over `CircleBuffer`: `channels` interleaved `i16` samples per frame.
//! Writes overwrite the oldest audio (the C code uses `mCircleBufferWriteForce`).

use crate::circle_buffer::CircleBuffer;

pub struct AudioBuffer {
    data: CircleBuffer,
    channels: usize,
}

impl AudioBuffer {
    pub fn new(capacity_frames: usize, channels: usize) -> Self {
        assert!(channels > 0, "an audio buffer needs at least one channel");
        Self {
            data: CircleBuffer::new(capacity_frames * channels * 2),
            channels,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn capacity(&self) -> usize {
        self.data.capacity() / (self.channels * 2)
    }

    pub fn available(&self) -> usize {
        self.data.size() / (self.channels * 2)
    }

    pub fn full(&self) -> bool {
        self.data.size() == self.data.capacity()
    }

    pub fn clear(&mut self) {
        self.data.clear();
    }

    pub fn peek(&self, channel: usize, offset: usize) -> i16 {
        let mut bytes = [0u8; 2];
        let byte_offset = (offset * self.channels + channel) * 2;
        if self.data.dump(&mut bytes, byte_offset) == 2 {
            i16::from_ne_bytes(bytes)
        } else {
            0
        }
    }

    /// Writes whole frames; returns the frames written after overwriting the oldest ones.
    pub fn write(&mut self, samples: &[i16]) -> usize {
        let bytes = samples_to_bytes(samples);
        self.data.write_force(&bytes) / (self.channels * 2)
    }

    /// Reads up to `count` frames into `output`; returns the frames read.
    pub fn read(&mut self, output: &mut [i16], count: usize) -> usize {
        let frames = count.min(output.len() / self.channels);
        let mut bytes = vec![0u8; frames * self.channels * 2];
        let read = self.data.read(&mut bytes);
        let read_frames = read / (self.channels * 2);
        for (i, sample) in output
            .iter_mut()
            .take(read_frames * self.channels)
            .enumerate()
        {
            *sample = i16::from_ne_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
        }
        read_frames
    }

    /// Copies frames from a logical offset without consuming; returns the frames copied.
    pub fn dump(&self, output: &mut [i16], count: usize, offset: usize) -> usize {
        let frames = count.min(output.len() / self.channels);
        let mut bytes = vec![0u8; frames * self.channels * 2];
        let copied = self.data.dump(&mut bytes, offset * self.channels * 2);
        let copied_frames = copied / (self.channels * 2);
        for (i, sample) in output
            .iter_mut()
            .take(copied_frames * self.channels)
            .enumerate()
        {
            *sample = i16::from_ne_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
        }
        copied_frames
    }
}

fn samples_to_bytes(samples: &[i16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for sample in samples {
        bytes.extend_from_slice(&sample.to_ne_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::AudioBuffer;

    #[test]
    fn overwrites_the_oldest_frames() {
        let mut buffer = AudioBuffer::new(2, 2);
        assert_eq!(buffer.write(&[1, 10, 2, 20, 3, 30]), 2);
        assert_eq!(buffer.available(), 2);
        let mut out = [0i16; 4];
        assert_eq!(buffer.read(&mut out, 2), 2);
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
}
