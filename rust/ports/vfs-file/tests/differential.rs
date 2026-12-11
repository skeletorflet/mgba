use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use vfs_file::{VFile, Whence};

unsafe extern "C" {
    fn oracle_vfile_open(path: *const c_char, mode: *const c_char) -> *mut c_void;
    fn oracle_vfile_close(vf: *mut c_void) -> i32;
    fn oracle_vfile_seek(vf: *mut c_void, offset: i64, whence: i32) -> i64;
    fn oracle_vfile_read(vf: *mut c_void, buffer: *mut c_void, size: usize) -> i64;
    fn oracle_vfile_readline(vf: *mut c_void, buffer: *mut c_char, size: usize) -> i64;
    fn oracle_vfile_write(vf: *mut c_void, buffer: *const c_void, size: usize) -> i64;
    fn oracle_vfile_size(vf: *mut c_void) -> i64;
    fn oracle_vfile_truncate(vf: *mut c_void, size: usize);
    fn oracle_vfile_sync(vf: *mut c_void, buffer: *const c_void, size: usize) -> i32;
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
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let mut path = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        path.push(format!("mgba-vfs-file-{}-{tag}-{nanos}", process::id()));
        fs::create_dir(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn c_string(value: &str) -> CString {
    CString::new(value).unwrap()
}

fn c_path(path: &Path) -> CString {
    CString::new(path.to_str().unwrap()).unwrap()
}

fn c_open(path: &Path, mode: &str) -> *mut c_void {
    let mode = c_string(mode);
    unsafe { oracle_vfile_open(c_path(path).as_ptr(), mode.as_ptr()) }
}

fn random_bytes(rng: &mut Rng, max: usize) -> Vec<u8> {
    let length = rng.range(max + 1);
    (0..length).map(|_| rng.next() as u8).collect()
}

#[test]
fn differential_random_operations() {
    let dir = TempDir::new("random");
    let c_file_path = dir.path().join("c.bin");
    let rust_file_path = dir.path().join("rust.bin");

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let initial = random_bytes(&mut rng, 700);
    fs::write(&c_file_path, &initial).unwrap();
    fs::write(&rust_file_path, &initial).unwrap();

    let c_file = c_open(&c_file_path, "r+b");
    assert!(!c_file.is_null(), "C failed to open existing r+b file");
    let mut rust_file = VFile::open(&rust_file_path, "r+b").expect("Rust failed to open r+b file");

    for iteration in 0..600 {
        let operation = rng.range(7);
        // Offsets stay non-negative so every fseek succeeds: the return value after a
        // failed fseek is indeterminate in C (ftell on a stream whose position was not
        // set), so it is not a meaningful contract to mirror.
        let offset = i64::from(rng.next() % 1200);
        let whence_raw = rng.range(3) as i32;
        let whence = Whence::from_c(whence_raw).unwrap();

        match operation {
            0 => {
                let c_position = unsafe { oracle_vfile_seek(c_file, offset, whence_raw) };
                let rust_position = rust_file.seek(offset, whence);
                assert_eq!(
                    c_position, rust_position,
                    "iteration {iteration}: seek({offset}, {whence_raw})"
                );
            }
            1 => {
                let c_position = unsafe { oracle_vfile_seek(c_file, offset, whence_raw) };
                let rust_position = rust_file.seek(offset, whence);
                assert_eq!(
                    c_position, rust_position,
                    "iteration {iteration}: seek before write({offset}, {whence_raw})"
                );

                let data = random_bytes(&mut rng, 64);
                let c_written =
                    unsafe { oracle_vfile_write(c_file, data.as_ptr().cast(), data.len()) };
                let rust_written = rust_file.write(&data);
                assert_eq!(
                    c_written, rust_written as i64,
                    "iteration {iteration}: write {} bytes at {c_position}",
                    data.len()
                );
            }
            2 => {
                let c_position = unsafe { oracle_vfile_seek(c_file, offset, whence_raw) };
                let rust_position = rust_file.seek(offset, whence);
                assert_eq!(
                    c_position, rust_position,
                    "iteration {iteration}: seek before read({offset}, {whence_raw})"
                );

                let length = rng.range(65);
                let mut c_buffer = vec![0xCCu8; length];
                let mut rust_buffer = vec![0xCCu8; length];
                let c_read =
                    unsafe { oracle_vfile_read(c_file, c_buffer.as_mut_ptr().cast(), length) };
                let rust_read = rust_file.read(&mut rust_buffer);
                assert_eq!(
                    c_read, rust_read as i64,
                    "iteration {iteration}: read {length} bytes at {c_position}"
                );
                assert_eq!(c_buffer, rust_buffer, "iteration {iteration}: read bytes");
            }
            3 => {
                let c_size = unsafe { oracle_vfile_size(c_file) };
                let rust_size = rust_file.size();
                assert_eq!(c_size, rust_size, "iteration {iteration}: size");
            }
            4 => {
                let size = rng.range(2048) as u64;
                unsafe { oracle_vfile_truncate(c_file, size as usize) };
                rust_file.truncate(size);
                let c_size = unsafe { oracle_vfile_size(c_file) };
                let rust_size = rust_file.size();
                assert_eq!(
                    c_size, rust_size,
                    "iteration {iteration}: size after truncate({size})"
                );
            }
            5 => {
                let data = random_bytes(&mut rng, 64);
                let c_synced =
                    unsafe { oracle_vfile_sync(c_file, data.as_ptr().cast(), data.len()) };
                let rust_synced = rust_file.sync(&data);
                assert_eq!(
                    c_synced != 0,
                    rust_synced,
                    "iteration {iteration}: sync({} bytes)",
                    data.len()
                );
            }
            6 => {
                let c_position = unsafe { oracle_vfile_seek(c_file, offset, whence_raw) };
                let rust_position = rust_file.seek(offset, whence);
                assert_eq!(
                    c_position, rust_position,
                    "iteration {iteration}: seek before readline({offset}, {whence_raw})"
                );

                let length = 1 + rng.range(64);
                let mut c_buffer = vec![0xCCu8; length];
                let mut rust_buffer = vec![0xCCu8; length];
                let c_read = unsafe {
                    oracle_vfile_readline(
                        c_file,
                        c_buffer.as_mut_ptr().cast::<c_char>(),
                        length,
                    )
                };
                let rust_read = rust_file.readline(&mut rust_buffer);
                assert_eq!(
                    c_read, rust_read as i64,
                    "iteration {iteration}: readline into {length} bytes at {c_position}"
                );
                assert_eq!(c_buffer, rust_buffer, "iteration {iteration}: readline bytes");
            }
            _ => unreachable!(),
        }
    }

    assert_eq!(
        unsafe { oracle_vfile_close(c_file) },
        1,
        "C close failed"
    );
    assert!(rust_file.close(), "Rust close failed");

    let c_contents = fs::read(&c_file_path).unwrap();
    let rust_contents = fs::read(&rust_file_path).unwrap();
    assert_eq!(c_contents.len(), rust_contents.len(), "final file length");
    assert_eq!(c_contents, rust_contents, "final file bytes");
}

#[test]
fn open_modes_match() {
    let dir = TempDir::new("modes");

    // (mode, succeeds on a missing path)
    let cases = [
        ("r", false),
        ("rb", false),
        ("r+", false),
        ("rb+", false),
        ("r+b", true),
        ("w", true),
        ("wb", true),
        ("w+", true),
        ("w+b", true),
        ("a", true),
        ("ab", true),
        ("a+b", true),
        ("ab+", true),
    ];

    // UCRT's fopen aborts on mode strings it considers invalid parameters, so those are
    // checked against the Rust parser only.
    for (index, mode) in ["x", "rw", "", "+", "r++"].into_iter().enumerate() {
        let path = dir.path().join(format!("invalid-{index}.bin"));
        assert!(
            VFile::open(&path, mode).is_none(),
            "invalid mode {mode:?} should be rejected"
        );
        assert!(!path.exists());
    }

    for (index, (mode, expected)) in cases.into_iter().enumerate() {
        let c_file_path = dir.path().join(format!("missing-c-{index}.bin"));
        let rust_file_path = dir.path().join(format!("missing-rust-{index}.bin"));

        let c_file = c_open(&c_file_path, mode);
        let rust_file = VFile::open(&rust_file_path, mode);
        assert_eq!(!c_file.is_null(), expected, "mode {mode:?}: C open result");
        assert_eq!(
            rust_file.is_some(),
            expected,
            "mode {mode:?}: Rust open result"
        );

        if !c_file.is_null() {
            let written = unsafe { oracle_vfile_write(c_file, b"hello".as_ptr().cast(), 5) };
            assert_eq!(written, 5, "mode {mode:?}: C write");
            assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1, "mode {mode:?}: C close");
        }
        if let Some(mut file) = rust_file {
            assert_eq!(file.write(b"hello"), 5, "mode {mode:?}: Rust write");
            assert!(file.close(), "mode {mode:?}: Rust close");
        }
        if expected {
            assert_eq!(
                fs::read(&c_file_path).unwrap(),
                b"hello",
                "mode {mode:?}: C contents"
            );
            assert_eq!(
                fs::read(&rust_file_path).unwrap(),
                b"hello",
                "mode {mode:?}: Rust contents"
            );
        } else {
            assert!(!c_file_path.exists(), "mode {mode:?}: C created a file");
            assert!(
                !rust_file_path.exists(),
                "mode {mode:?}: Rust created a file"
            );
        }
    }
}

#[test]
fn file_semantics_match() {
    let dir = TempDir::new("semantics");
    let initial = b"0123456789";

    // Truncating mode empties an existing file.
    for (mode, tag) in [("wb", "c"), ("w+b", "r")] {
        let c_file_path = dir.path().join(format!("truncate-{tag}.bin"));
        fs::write(&c_file_path, initial).unwrap();
        let c_file = c_open(&c_file_path, mode);
        assert!(!c_file.is_null(), "mode {mode}: C open");
        assert_eq!(unsafe { oracle_vfile_size(c_file) }, 0, "mode {mode}: C size");
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let rust_file_path = dir.path().join(format!("truncate-{tag}-rust.bin"));
        fs::write(&rust_file_path, initial).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, mode).unwrap();
        assert_eq!(rust_file.size(), 0, "mode {mode}: Rust size");
        assert!(rust_file.close());
    }

    // Read-only mode cannot write.
    {
        let c_file_path = dir.path().join("readonly-c.bin");
        fs::write(&c_file_path, initial).unwrap();
        let c_file = c_open(&c_file_path, "rb");
        assert!(!c_file.is_null());
        let mut c_buffer = [0u8; 4];
        assert_eq!(
            unsafe { oracle_vfile_read(c_file, c_buffer.as_mut_ptr().cast(), 4) },
            4
        );
        assert_eq!(&c_buffer, b"0123");
        assert_eq!(
            unsafe { oracle_vfile_write(c_file, b"xy".as_ptr().cast(), 2) },
            0
        );
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let rust_file_path = dir.path().join("readonly-rust.bin");
        fs::write(&rust_file_path, initial).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, "rb").unwrap();
        let mut rust_buffer = [0u8; 4];
        assert_eq!(rust_file.read(&mut rust_buffer), 4);
        assert_eq!(&rust_buffer, b"0123");
        assert_eq!(rust_file.write(b"xy"), 0);
        assert!(rust_file.close());
    }

    // Append mode ignores the seek position for writes.
    for (mode, tag) in [("ab", "c"), ("a+b", "r")] {
        let c_file_path = dir.path().join(format!("append-{tag}.bin"));
        fs::write(&c_file_path, initial).unwrap();
        let c_file = c_open(&c_file_path, mode);
        assert!(!c_file.is_null(), "mode {mode}: C open");
        assert_eq!(unsafe { oracle_vfile_seek(c_file, 0, 0) }, 0);
        assert_eq!(
            unsafe { oracle_vfile_write(c_file, b"XY".as_ptr().cast(), 2) },
            2
        );
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
        assert_eq!(
            fs::read(&c_file_path).unwrap(),
            b"0123456789XY",
            "mode {mode}: C contents"
        );

        let rust_file_path = dir.path().join(format!("append-{tag}-rust.bin"));
        fs::write(&rust_file_path, initial).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, mode).unwrap();
        assert_eq!(rust_file.seek(0, Whence::Start), 0);
        assert_eq!(rust_file.write(b"XY"), 2);
        assert!(rust_file.close());
        assert_eq!(
            fs::read(&rust_file_path).unwrap(),
            b"0123456789XY",
            "mode {mode}: Rust contents"
        );
    }

    // "r+b" creates a missing file; other update modes do not.
    {
        let missing_c = dir.path().join("fallback-c.bin");
        let c_file = c_open(&missing_c, "r+b");
        assert!(!c_file.is_null());
        assert_eq!(
            unsafe { oracle_vfile_write(c_file, b"zz".as_ptr().cast(), 2) },
            2
        );
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let missing_rust = dir.path().join("fallback-rust.bin");
        let mut rust_file = VFile::open(&missing_rust, "r+b").unwrap();
        assert_eq!(rust_file.write(b"zz"), 2);
        assert!(rust_file.close());

        assert_eq!(fs::read(&missing_c).unwrap(), b"zz");
        assert_eq!(fs::read(&missing_rust).unwrap(), b"zz");

        let missing = dir.path().join("fallback-other.bin");
        assert!(VFile::open(&missing, "rb+").is_none());
    }

    // Truncate grows with zeros but never shrinks.
    {
        let c_file_path = dir.path().join("grow-c.bin");
        fs::write(&c_file_path, b"").unwrap();
        let c_file = c_open(&c_file_path, "w+b");
        assert!(!c_file.is_null());
        unsafe { oracle_vfile_truncate(c_file, 300) };
        assert_eq!(unsafe { oracle_vfile_size(c_file) }, 300);
        unsafe { oracle_vfile_truncate(c_file, 3) };
        assert_eq!(unsafe { oracle_vfile_size(c_file) }, 300);
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let rust_file_path = dir.path().join("grow-rust.bin");
        fs::write(&rust_file_path, b"").unwrap();
        let mut rust_file = VFile::open(&rust_file_path, "w+b").unwrap();
        rust_file.truncate(300);
        assert_eq!(rust_file.size(), 300);
        rust_file.truncate(3);
        assert_eq!(rust_file.size(), 300);
        assert!(rust_file.close());

        let c_contents = fs::read(&c_file_path).unwrap();
        let rust_contents = fs::read(&rust_file_path).unwrap();
        assert_eq!(c_contents.len(), 300);
        assert_eq!(c_contents, rust_contents);
        assert!(c_contents.iter().all(|&byte| byte == 0));
    }

    // Sync overwrites from the start and restores the position.
    {
        let c_file_path = dir.path().join("sync-c.bin");
        fs::write(&c_file_path, initial).unwrap();
        let c_file = c_open(&c_file_path, "r+b");
        assert!(!c_file.is_null());
        assert_eq!(unsafe { oracle_vfile_seek(c_file, 5, 0) }, 5);
        assert_eq!(
            unsafe { oracle_vfile_sync(c_file, b"AB".as_ptr().cast(), 2) },
            1
        );
        assert_eq!(unsafe { oracle_vfile_seek(c_file, 0, 1) }, 5);
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let rust_file_path = dir.path().join("sync-rust.bin");
        fs::write(&rust_file_path, initial).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, "r+b").unwrap();
        assert_eq!(rust_file.seek(5, Whence::Start), 5);
        assert!(rust_file.sync(b"AB"));
        assert_eq!(rust_file.seek(0, Whence::Current), 5);
        assert!(rust_file.close());

        assert_eq!(fs::read(&c_file_path).unwrap(), b"AB23456789");
        assert_eq!(fs::read(&rust_file_path).unwrap(), b"AB23456789");
    }

    // Append mode appends during sync as well.
    {
        let c_file_path = dir.path().join("sync-append-c.bin");
        fs::write(&c_file_path, initial).unwrap();
        let c_file = c_open(&c_file_path, "ab");
        assert!(!c_file.is_null());
        assert_eq!(
            unsafe { oracle_vfile_sync(c_file, b"XY".as_ptr().cast(), 2) },
            1
        );
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);

        let rust_file_path = dir.path().join("sync-append-rust.bin");
        fs::write(&rust_file_path, initial).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, "ab").unwrap();
        assert!(rust_file.sync(b"XY"));
        assert!(rust_file.close());

        assert_eq!(fs::read(&c_file_path).unwrap(), b"0123456789XY");
        assert_eq!(fs::read(&rust_file_path).unwrap(), b"0123456789XY");
    }

    // Readline matches VFileReadline, including the final unterminated line.
    {
        let contents = b"one\ntwo\n\nthree";
        let c_file_path = dir.path().join("readline-c.bin");
        fs::write(&c_file_path, contents).unwrap();
        let c_file = c_open(&c_file_path, "rb");
        assert!(!c_file.is_null());

        let rust_file_path = dir.path().join("readline-rust.bin");
        fs::write(&rust_file_path, contents).unwrap();
        let mut rust_file = VFile::open(&rust_file_path, "rb").unwrap();

        for expected in [&b"one\n"[..], b"two\n", b"\n", b"three", b""] {
            let mut c_buffer = vec![0xCCu8; 16];
            let mut rust_buffer = vec![0xCCu8; 16];
            let c_read = unsafe {
                oracle_vfile_readline(c_file, c_buffer.as_mut_ptr().cast::<c_char>(), 16)
            };
            let rust_read = rust_file.readline(&mut rust_buffer);
            assert_eq!(c_read, rust_read as i64, "readline {expected:?}");
            assert_eq!(&c_buffer[..c_read as usize], expected, "readline {expected:?}");
            assert_eq!(c_buffer, rust_buffer, "readline buffer {expected:?}");
        }
        assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
        assert!(rust_file.close());
    }
}
