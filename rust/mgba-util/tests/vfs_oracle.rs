//! Differential tests for `VFileMemChunk` and `VFileFIFO` against `src/util/vfs/`.

use std::ffi::c_void;
use std::io::SeekFrom;

use mgba_util::disk::DiskFile;
use mgba_util::vfs::{FifoFile, MemoryFile, VFile};

unsafe extern "C" {
    fn oracle_vfs_mem_new(data: *const c_void, len: usize) -> *mut c_void;
    fn oracle_vfs_close(vf: *mut c_void);
    fn oracle_vfs_seek(vf: *mut c_void, offset: i64, whence: i32) -> i64;
    fn oracle_vfs_read(vf: *mut c_void, out: *mut c_void, len: usize) -> i64;
    fn oracle_vfs_write(vf: *mut c_void, data: *const c_void, len: usize) -> i64;
    fn oracle_vfs_size(vf: *mut c_void) -> i64;
    fn oracle_vfs_truncate(vf: *mut c_void, size: usize);
    fn oracle_vfs_fifo_new(capacity: u32) -> *mut c_void;
    fn oracle_vfs_fifo_free(context: *mut c_void);
    fn oracle_vfs_fifo_file(context: *mut c_void) -> *mut c_void;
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
}

fn seek_from(whence: i32, offset: i64) -> SeekFrom {
    match whence {
        0 => SeekFrom::Start(offset as u64),
        1 => SeekFrom::Current(offset),
        _ => SeekFrom::End(offset),
    }
}

#[test]
fn memory_file_matches_c() {
    let mut rng = Rng(0x0F1E_2D3C_4B5A_6978);
    let n = rng.range(32);
    let initial = rng.bytes(n);
    let c = unsafe { oracle_vfs_mem_new(initial.as_ptr().cast(), initial.len()) };
    let mut rust = MemoryFile::from_bytes(&initial);

    for step in 0..4000 {
        match rng.range(6) {
            0 => {
                let whence = rng.range(3) as i32;
                let offset = if whence == 0 {
                    rng.range(65) as i64
                } else {
                    rng.range(129) as i64 - 64
                };
                let c_result = unsafe { oracle_vfs_seek(c, offset, whence) };
                let rust_result = rust.seek(seek_from(whence, offset));
                assert_eq!(
                    rust_result.is_ok(),
                    c_result >= 0,
                    "seek({offset}, {whence})"
                );
                if let Ok(position) = rust_result {
                    assert_eq!(position as i64, c_result);
                }
            }
            1 | 2 => {
                let len = rng.range(24);
                let mut c_out = vec![0u8; len];
                let c_read = unsafe { oracle_vfs_read(c, c_out.as_mut_ptr().cast(), len) };
                let mut rust_out = vec![0u8; len];
                let rust_read = rust.read(&mut rust_out).unwrap();
                assert_eq!(rust_read as i64, c_read, "read {len}");
                assert_eq!(
                    &rust_out[..rust_read],
                    &c_out[..c_read as usize],
                    "read step {step} len {len}"
                );
            }
            3 => {
                let n = rng.range(24);
                let data = rng.bytes(n);
                let c_written = unsafe { oracle_vfs_write(c, data.as_ptr().cast(), data.len()) };
                let rust_written = rust.write(&data).unwrap();
                assert_eq!(rust_written as i64, c_written);
            }
            4 => {
                // Only grow: the C chunk keeps stale bytes past a shrink within its allocation,
                // which Rust deliberately zeroes (ADR-005). Shrink is covered by unit tests.
                let current = rust.size().unwrap() as usize;
                let size = current + rng.range(32);
                unsafe { oracle_vfs_truncate(c, size) };
                rust.truncate(size as u64).unwrap();
            }
            _ => {}
        }
        assert_eq!(
            rust.size().unwrap() as i64,
            unsafe { oracle_vfs_size(c) },
            "size at step {step}"
        );
        if step % 128 == 0 {
            assert_same_content(&mut rust, c);
        }
    }
    unsafe { oracle_vfs_close(c) };
}

fn assert_same_content(rust: &mut MemoryFile, c: *mut c_void) {
    let size = unsafe { oracle_vfs_size(c) } as usize;
    assert_eq!(rust.size().unwrap() as usize, size);
    assert_eq!(unsafe { oracle_vfs_seek(c, 0, 0) }, 0);
    assert_eq!(
        rust.seek(SeekFrom::Start(0)).unwrap(),
        0,
        "rust seek to start"
    );
    let mut c_buf = vec![0u8; size];
    let c_read = unsafe { oracle_vfs_read(c, c_buf.as_mut_ptr().cast(), size) };
    assert_eq!(c_read as usize, size);
    let mut rust_buf = vec![0u8; size];
    let rust_read = rust.read(&mut rust_buf).unwrap();
    assert_eq!(rust_read, size);
    assert_eq!(rust_buf, c_buf);
}

#[test]
fn fifo_file_matches_c() {
    let mut rng = Rng(0xA1B2_C3D4_E5F6_0718);
    let capacity = 32usize;
    let context = unsafe { oracle_vfs_fifo_new(capacity as u32) };
    let c = unsafe { oracle_vfs_fifo_file(context) };
    let mut rust = FifoFile::new(capacity);

    for step in 0..4000 {
        match rng.range(5) {
            0 | 1 => {
                let n = rng.range(capacity + 2);
                let data = rng.bytes(n);
                let c_written = unsafe { oracle_vfs_write(c, data.as_ptr().cast(), data.len()) };
                let rust_written = rust.write(&data).unwrap();
                assert_eq!(rust_written as i64, c_written);
            }
            2 => {
                let len = rng.range(capacity + 2);
                let mut c_out = vec![0u8; len];
                let c_read = unsafe { oracle_vfs_read(c, c_out.as_mut_ptr().cast(), len) };
                let mut rust_out = vec![0u8; len];
                let rust_read = rust.read(&mut rust_out).unwrap();
                assert_eq!(rust_read as i64, c_read);
                assert_eq!(
                    &rust_out[..rust_read],
                    &c_out[..c_read as usize],
                    "read step {step} len {len}"
                );
            }
            3 => {
                let size = rng.range(capacity + 2);
                unsafe { oracle_vfs_truncate(c, size) };
                rust.truncate(size as u64).unwrap();
            }
            _ => {
                assert_eq!(rust.seek(SeekFrom::Start(rng.range(16) as u64)).unwrap(), 0);
            }
        }
        assert_eq!(rust.size().unwrap() as i64, unsafe { oracle_vfs_size(c) });
    }
    unsafe { oracle_vfs_fifo_free(context) };
}

#[test]
fn disk_file_matches_vfs_fd() {
    let mut rng = Rng(0x55AA_1234_ABCD_EF01);
    let base = std::env::temp_dir().join(format!("mgba-vfs-{}", std::process::id()));
    std::fs::create_dir_all(&base).unwrap();
    let rust_path = base.join("rust.bin");
    let c_path = base.join("c.bin");

    unsafe extern "C" {
        fn oracle_vfs_fd_create(path: *const std::os::raw::c_char) -> *mut c_void;
    }

    let c_path_c = std::ffi::CString::new(c_path.to_str().unwrap()).unwrap();
    let c = unsafe { oracle_vfs_fd_create(c_path_c.as_ptr()) };
    assert!(!c.is_null());
    let mut rust = DiskFile::create(&rust_path).unwrap();

    for _ in 0..2000 {
        match rng.range(5) {
            0 | 1 => {
                let n = rng.range(64);
                let data = rng.bytes(n);
                let c_written = unsafe { oracle_vfs_write(c, data.as_ptr().cast(), data.len()) };
                let rust_written = rust.write(&data).unwrap();
                assert_eq!(rust_written as i64, c_written);
            }
            2 => {
                let len = rng.range(64);
                let mut c_out = vec![0u8; len];
                let c_read = unsafe { oracle_vfs_read(c, c_out.as_mut_ptr().cast(), len) };
                let mut rust_out = vec![0u8; len];
                let rust_read = rust.read(&mut rust_out).unwrap();
                assert_eq!(rust_read as i64, c_read);
                assert_eq!(&rust_out[..rust_read], &c_out[..c_read as usize]);
            }
            3 => {
                let when = rng.range(3) as i32;
                let offset = rng.range(128) as i64 - 64;
                let c_result = unsafe { oracle_vfs_seek(c, offset, when) };
                let rust_result = rust.seek(seek_from(when, offset));
                assert_eq!(rust_result.is_ok(), c_result >= 0);
                if let Ok(position) = rust_result {
                    assert_eq!(position as i64, c_result);
                }
            }
            _ => {
                let size = rng.range(2048) as u64;
                unsafe { oracle_vfs_truncate(c, size as usize) };
                rust.truncate(size).unwrap();
            }
        }
        assert_eq!(rust.size().unwrap() as i64, unsafe { oracle_vfs_size(c) });
    }

    rust.sync().unwrap();
    unsafe { oracle_vfs_close(c) };
    drop(rust);
    assert_eq!(
        std::fs::read(&c_path).unwrap(),
        std::fs::read(&rust_path).unwrap()
    );
    let _ = std::fs::remove_dir_all(base);
}
