//! Differential tests for the buffer ports against `src/util/*.c`.

use std::ffi::c_void;

use mgba_util::audio_buffer::AudioBuffer;
use mgba_util::circle_buffer::CircleBuffer;
use mgba_util::ring_fifo::RingFifo;

unsafe extern "C" {
    fn oracle_ring_new(capacity: usize) -> *mut c_void;
    fn oracle_ring_free(fifo: *mut c_void);
    fn oracle_ring_capacity(fifo: *mut c_void) -> usize;
    fn oracle_ring_size(fifo: *mut c_void) -> usize;
    fn oracle_ring_clear(fifo: *mut c_void);
    fn oracle_ring_write(fifo: *mut c_void, data: *const c_void, length: usize) -> usize;
    fn oracle_ring_read(fifo: *mut c_void, out: *mut c_void, length: usize) -> usize;

    fn oracle_circle_new(capacity: u32) -> *mut c_void;
    fn oracle_circle_free(buffer: *mut c_void);
    fn oracle_circle_capacity(buffer: *mut c_void) -> usize;
    fn oracle_circle_size(buffer: *mut c_void) -> usize;
    fn oracle_circle_clear(buffer: *mut c_void);
    fn oracle_circle_write(buffer: *mut c_void, data: *const c_void, length: usize) -> usize;
    fn oracle_circle_force(buffer: *mut c_void, data: *const c_void, length: usize) -> usize;
    fn oracle_circle_truncate(buffer: *mut c_void, data: *const c_void, length: usize) -> usize;
    fn oracle_circle_read(buffer: *mut c_void, out: *mut c_void, length: usize) -> usize;
    fn oracle_circle_dump(
        buffer: *mut c_void,
        out: *mut c_void,
        length: usize,
        offset: usize,
    ) -> usize;
    fn oracle_circle_write8(buffer: *mut c_void, value: i8) -> i32;
    fn oracle_circle_write16(buffer: *mut c_void, value: i16) -> i32;
    fn oracle_circle_write32(buffer: *mut c_void, value: i32) -> i32;
    fn oracle_circle_read8(buffer: *mut c_void, out: *mut i8) -> i32;
    fn oracle_circle_read16(buffer: *mut c_void, out: *mut i16) -> i32;
    fn oracle_circle_read32(buffer: *mut c_void, out: *mut i32) -> i32;

    fn oracle_audio_new(frames: usize, channels: u32) -> *mut c_void;
    fn oracle_audio_free(buffer: *mut c_void);
    fn oracle_audio_capacity(buffer: *mut c_void) -> usize;
    fn oracle_audio_available(buffer: *mut c_void) -> usize;
    fn oracle_audio_full(buffer: *mut c_void) -> i32;
    fn oracle_audio_clear(buffer: *mut c_void);
    fn oracle_audio_write(buffer: *mut c_void, samples: *const i16, frames: usize) -> usize;
    fn oracle_audio_read(buffer: *mut c_void, samples: *mut i16, frames: usize) -> usize;
    fn oracle_audio_dump(
        buffer: *mut c_void,
        samples: *mut i16,
        frames: usize,
        offset: usize,
    ) -> usize;
    fn oracle_audio_peek(buffer: *mut c_void, channel: u32, offset: usize) -> i16;
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }

    fn samples(&mut self, len: usize) -> Vec<i16> {
        (0..len).map(|_| self.next() as i16).collect()
    }
}

#[test]
fn ring_fifo_matches_c() {
    for capacity in [1usize, 2, 3, 4, 5, 7, 8, 16, 17, 32] {
        let mut rust = RingFifo::new(capacity);
        let c = unsafe { oracle_ring_new(capacity) };
        let mut rng = Rng(0x1234_5678_9ABC_DEF1 ^ capacity as u64);

        for _ in 0..3000 {
            match rng.range(6) {
                0..=2 => {
                    let len = rng.range(capacity + 2);
                    let data = rng.bytes(len);
                    let a = rust.write(&data);
                    let b = unsafe { oracle_ring_write(c, data.as_ptr().cast(), data.len()) };
                    assert_eq!(a, b, "write returns differ (capacity {capacity})");
                }
                3..=4 => {
                    let len = rng.range(capacity + 2);
                    let mut ra = vec![0u8; len];
                    let mut ca = vec![0u8; len];
                    let a = rust.read(&mut ra);
                    let b = unsafe { oracle_ring_read(c, ca.as_mut_ptr().cast(), len) };
                    assert_eq!(a, b, "read returns differ (capacity {capacity})");
                    assert_eq!(&ra[..a], &ca[..b], "read bytes differ");
                }
                _ => {
                    rust.clear();
                    unsafe { oracle_ring_clear(c) };
                }
            }
            assert_eq!(rust.size(), unsafe { oracle_ring_size(c) });
            assert_eq!(rust.capacity(), unsafe { oracle_ring_capacity(c) });
        }
        unsafe { oracle_ring_free(c) };
    }
}

#[test]
fn circle_buffer_matches_c() {
    for capacity in [1usize, 2, 3, 4, 5, 7, 8, 16, 17] {
        let mut rust = CircleBuffer::new(capacity);
        let c = unsafe { oracle_circle_new(capacity as u32) };
        let mut rng = Rng(0x0FED_CBA9_8765_4321 ^ capacity as u64);

        for _ in 0..3000 {
            match rng.range(8) {
                0 => {
                    let len = rng.range(capacity + 3);
                    let data = rng.bytes(len);
                    let a = rust.write(&data);
                    let b = unsafe { oracle_circle_write(c, data.as_ptr().cast(), data.len()) };
                    assert_eq!(a, b, "write returns differ (capacity {capacity})");
                }
                1 => {
                    let len = rng.range(capacity * 2);
                    let data = rng.bytes(len);
                    let a = rust.write_force(&data);
                    let b = unsafe { oracle_circle_force(c, data.as_ptr().cast(), data.len()) };
                    assert_eq!(a, b, "write_force returns differ");
                }
                2 => {
                    let len = rng.range(capacity * 2);
                    let data = rng.bytes(len);
                    let a = rust.write_truncate(&data);
                    let b = unsafe { oracle_circle_truncate(c, data.as_ptr().cast(), data.len()) };
                    assert_eq!(a, b, "write_truncate returns differ");
                }
                3 => {
                    let len = rng.range(capacity + 2);
                    let mut ra = vec![0u8; len];
                    let mut ca = vec![0u8; len];
                    let a = rust.read(&mut ra);
                    let b = unsafe { oracle_circle_read(c, ca.as_mut_ptr().cast(), len) };
                    assert_eq!(a, b, "read returns differ");
                    assert_eq!(&ra[..a], &ca[..b], "read bytes differ");
                }
                4 => {
                    let len = rng.range(capacity + 2);
                    let offset = rng.range(capacity + 2);
                    let mut ra = vec![0u8; len];
                    let mut ca = vec![0u8; len];
                    let a = rust.dump(&mut ra, offset);
                    let b = unsafe { oracle_circle_dump(c, ca.as_mut_ptr().cast(), len, offset) };
                    assert_eq!(a, b, "dump returns differ");
                    assert_eq!(&ra[..a], &ca[..b], "dump bytes differ");
                }
                5 => {
                    let value = rng.next();
                    let a = rust.write_u32(value);
                    let b = unsafe { oracle_circle_write32(c, value as i32) };
                    assert_eq!(i32::from(a) * 4, b, "write32 differs");
                    let a = rust.write_u16(value as u16);
                    let b = unsafe { oracle_circle_write16(c, value as i16) };
                    assert_eq!(i32::from(a) * 2, b, "write16 differs");
                    let a = rust.write_u8(value as u8);
                    let b = unsafe { oracle_circle_write8(c, value as i8) };
                    assert_eq!(i32::from(a), b, "write8 differs");
                }
                6 => {
                    let a = rust.read_u32();
                    let mut c_value = 0i32;
                    let b = unsafe { oracle_circle_read32(c, &mut c_value) };
                    assert_eq!(a.map(|v| v as i32), (b == 4).then_some(c_value));
                    let a = rust.read_u16();
                    let mut c_value = 0i16;
                    let b = unsafe { oracle_circle_read16(c, &mut c_value) };
                    assert_eq!(a.map(|v| v as i16), (b == 2).then_some(c_value));
                    let a = rust.read_u8();
                    let mut c_value = 0i8;
                    let b = unsafe { oracle_circle_read8(c, &mut c_value) };
                    assert_eq!(a.map(|v| v as i8), (b == 1).then_some(c_value));
                }
                _ => {
                    rust.clear();
                    unsafe { oracle_circle_clear(c) };
                }
            }
            assert_eq!(rust.size(), unsafe { oracle_circle_size(c) });
            assert_eq!(rust.capacity(), unsafe { oracle_circle_capacity(c) });
        }
        unsafe { oracle_circle_free(c) };
    }
}

#[test]
fn audio_buffer_matches_c() {
    for (frames, channels) in [(1usize, 1usize), (2, 1), (3, 2), (4, 2), (5, 3), (8, 2)] {
        let mut rust = AudioBuffer::new(frames, channels);
        let c = unsafe { oracle_audio_new(frames, channels as u32) };
        let mut rng = Rng(0xA5A5_5A5A_0123_4567 ^ (frames * 31 + channels) as u64);

        for _ in 0..2000 {
            match rng.range(6) {
                0..=1 => {
                    let count = rng.range(frames * 2 + 1);
                    let data = rng.samples(count * channels);
                    let a = rust.write(&data);
                    let b = unsafe { oracle_audio_write(c, data.as_ptr(), count) };
                    assert_eq!(a, b, "audio write returns differ");
                }
                2 => {
                    let count = rng.range(frames * 2 + 1);
                    let mut ra = vec![0i16; count * channels];
                    let mut ca = vec![0i16; count * channels];
                    let a = rust.read(&mut ra, count);
                    let b = unsafe { oracle_audio_read(c, ca.as_mut_ptr(), count) };
                    assert_eq!(a, b, "audio read returns differ");
                    assert_eq!(
                        &ra[..a * channels],
                        &ca[..b * channels],
                        "audio read samples differ"
                    );
                }
                3 => {
                    let count = rng.range(frames * 2 + 1);
                    let offset = rng.range(frames * 2 + 1);
                    let mut ra = vec![0i16; count * channels];
                    let mut ca = vec![0i16; count * channels];
                    let a = rust.dump(&mut ra, count, offset);
                    let b = unsafe { oracle_audio_dump(c, ca.as_mut_ptr(), count, offset) };
                    assert_eq!(a, b, "audio dump returns differ");
                    assert_eq!(&ra[..a * channels], &ca[..b * channels]);
                }
                4 => {
                    let channel = rng.range(channels);
                    let offset = rng.range(frames * 2 + 1);
                    assert_eq!(rust.peek(channel, offset), unsafe {
                        oracle_audio_peek(c, channel as u32, offset)
                    });
                }
                _ => {
                    rust.clear();
                    unsafe { oracle_audio_clear(c) };
                }
            }
            assert_eq!(rust.available(), unsafe { oracle_audio_available(c) });
            assert_eq!(rust.capacity(), unsafe { oracle_audio_capacity(c) });
            assert_eq!(rust.full(), unsafe { oracle_audio_full(c) } != 0);
        }
        unsafe { oracle_audio_free(c) };
    }
}
