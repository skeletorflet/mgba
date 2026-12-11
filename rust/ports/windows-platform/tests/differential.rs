#![cfg(windows)]
//! Differential tests against the C Windows backend.
//!
//! Each case builds the same tree twice (or opens the same read-only tree) and compares the
//! C `VDir`/`VFile` results with the Rust port: enumeration order and `..`, open modes,
//! read/write/seek/truncate return values, mapped buffers, deletion and directory creation.
//! Names that the C `_vdweName` buffer arithmetic cannot represent (a single non-ASCII UTF-16
//! unit) are excluded per ADR-005; open-by-name is not compared for non-ASCII names because
//! the C `openFile` path goes through the ANSI `fopen`, while enumeration and deletion use
//! the wide APIs and are compared.

use std::ffi::{CString, c_char, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_platform::{AnonymousMemory, Dir, EntryKind, OpenMode, Stat, Whence, stat};

unsafe extern "C" {
    fn oracle_vdir_open(path: *const c_char) -> *mut c_void;
    fn oracle_vdir_close(vd: *mut c_void) -> i32;
    fn oracle_vdir_rewind(vd: *mut c_void);
    fn oracle_vdir_next(vd: *mut c_void, name: *mut c_char, size: usize, kind: *mut i32) -> i32;
    fn oracle_vdir_open_file(vd: *mut c_void, path: *const c_char, mode: i32) -> *mut c_void;
    fn oracle_vdir_open_dir(vd: *mut c_void, path: *const c_char) -> *mut c_void;
    fn oracle_vdir_delete_file(vd: *mut c_void, path: *const c_char) -> i32;
    fn oracle_vdir_create(path: *const c_char) -> i32;

    fn oracle_vfile_close(vf: *mut c_void) -> i64;
    fn oracle_vfile_seek(vf: *mut c_void, offset: i64, whence: i32) -> i64;
    fn oracle_vfile_read(vf: *mut c_void, buffer: *mut c_void, size: usize) -> i64;
    fn oracle_vfile_write(vf: *mut c_void, buffer: *const c_void, size: usize) -> i64;
    fn oracle_vfile_size(vf: *mut c_void) -> i64;
    fn oracle_vfile_truncate(vf: *mut c_void, size: usize);
    fn oracle_vfile_map(vf: *mut c_void, size: usize, flags: i32) -> *mut c_void;
    fn oracle_vfile_unmap(vf: *mut c_void, memory: *mut c_void, size: usize);

    fn oracle_anonymous_memory_map(size: usize) -> *mut c_void;
    fn oracle_mapped_memory_free(memory: *mut c_void, size: usize);
}

// `_O_*` values from the MSVC CRT.
const O_RDONLY: i32 = 0;
const O_WRONLY: i32 = 1;
const O_RDWR: i32 = 2;
const O_APPEND: i32 = 0o10;
const O_TRUNC: i32 = 0o1000;
const O_CREAT: i32 = 0o400;

const VFS_FILE: i32 = 1;
const VFS_DIRECTORY: i32 = 2;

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

static COUNTER: AtomicU64 = AtomicU64::new(0);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "mgba-windows-platform-{}-{tag}-{nanos}-{counter}",
            process::id()
        ));
        fs::create_dir(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn child(&self, name: &str) -> PathBuf {
        self.path.join(name)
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

fn open_c_dir(path: &Path) -> *mut c_void {
    let path = c_path(path);
    unsafe { oracle_vdir_open(path.as_ptr()) }
}

fn next_c(handle: *mut c_void) -> Option<(String, i32)> {
    let mut buffer = [0u8; 1024];
    let mut kind = 0i32;
    let found =
        unsafe { oracle_vdir_next(handle, buffer.as_mut_ptr().cast(), buffer.len(), &mut kind) };
    if found == 0 {
        return None;
    }
    let length = buffer.iter().position(|&byte| byte == 0).unwrap_or(0);
    Some((
        String::from_utf8_lossy(&buffer[..length]).into_owned(),
        kind,
    ))
}

fn entry_kind(raw: i32) -> EntryKind {
    match raw {
        VFS_DIRECTORY => EntryKind::Directory,
        VFS_FILE => EntryKind::File,
        other => panic!("unexpected C VFSType {other}"),
    }
}

fn collect_rust(dir: &mut Dir) -> Vec<(String, EntryKind, u64)> {
    let mut entries = Vec::new();
    while let Some(entry) = dir.next_entry() {
        entries.push((entry.name().to_owned(), entry.kind(), entry.size()));
    }
    entries
}

#[test]
fn directory_enumeration_matches() {
    let dir = TempDir::new("enumerate");
    fs::create_dir(dir.child("sub")).unwrap();
    fs::create_dir(dir.child("empty")).unwrap();
    fs::write(dir.child("a.txt"), b"hello").unwrap();
    fs::write(dir.child("b.bin"), [0u8, 1, 2, 3, 4, 5, 6, 7]).unwrap();
    let long_name = "l".repeat(100);
    fs::write(dir.child(&long_name), b"long").unwrap();

    let c_handle = open_c_dir(dir.path());
    assert!(!c_handle.is_null(), "C failed to open the directory");
    let mut rust_dir = Dir::open(dir.path().to_str().unwrap()).expect("Rust failed to open");

    let mut compared = 0;
    loop {
        let c_entry = next_c(c_handle);
        let rust_entry = rust_dir.next_entry();
        match (&c_entry, &rust_entry) {
            (None, None) => break,
            (Some((name, kind)), Some(entry)) => {
                assert_eq!(name, entry.name());
                assert_eq!(entry_kind(*kind), entry.kind());
                if entry.kind() == EntryKind::File && entry.name() != ".." {
                    let metadata = fs::metadata(dir.child(entry.name())).unwrap();
                    assert_eq!(entry.size(), metadata.len(), "size of {}", entry.name());
                }
                compared += 1;
            }
            _ => panic!("enumeration lengths differ at entry {compared}"),
        }
    }
    assert!(compared >= 5, "expected directory entries, saw {compared}");

    // Rewind restarts both at the same entry (`..`, because `.` was consumed by open).
    unsafe { oracle_vdir_rewind(c_handle) };
    rust_dir.rewind();
    let c_first = next_c(c_handle);
    let rust_first = rust_dir.next_entry();
    assert_eq!(
        c_first.as_ref().map(|entry| entry.0.as_str()),
        rust_first.as_ref().map(|entry| entry.name())
    );
    assert_eq!(
        c_first.as_ref().map(|entry| entry.1),
        rust_first.as_ref().map(|entry| {
            match entry.kind() {
                EntryKind::Directory => VFS_DIRECTORY,
                EntryKind::File => VFS_FILE,
            }
        })
    );

    assert_eq!(unsafe { oracle_vdir_close(c_handle) }, 1);
    assert!(rust_dir.close());
}

#[test]
fn enumeration_order_and_dotdot_match_after_rewind() {
    let dir = TempDir::new("rewind");
    for name in ["z", "a", "m", "q"] {
        fs::write(dir.child(name), name.as_bytes()).unwrap();
    }
    let c_handle = open_c_dir(dir.path());
    let mut rust_dir = Dir::open(dir.path().to_str().unwrap()).unwrap();
    let mut c_names = Vec::new();
    while let Some((name, _)) = next_c(c_handle) {
        c_names.push(name);
    }
    unsafe { oracle_vdir_rewind(c_handle) };
    rust_dir.rewind();
    let mut c_again = Vec::new();
    while let Some((name, _)) = next_c(c_handle) {
        c_again.push(name);
    }
    assert_eq!(c_names, c_again);
    let rust_names: Vec<String> = collect_rust(&mut rust_dir)
        .into_iter()
        .map(|entry| entry.0)
        .collect();
    assert_eq!(c_again, rust_names);
    unsafe { oracle_vdir_close(c_handle) };
}

#[test]
fn open_failures_match() {
    let dir = TempDir::new("open-fail");
    fs::write(dir.child("file"), b"x").unwrap();

    let empty = c_string("");
    assert!(unsafe { oracle_vdir_open(empty.as_ptr()) }.is_null());
    assert!(Dir::open("").is_none());

    let missing = dir.child("missing");
    assert!(open_c_dir(&missing).is_null());
    assert!(Dir::open(missing.to_str().unwrap()).is_none());

    let file = dir.child("file");
    assert!(open_c_dir(&file).is_null());
    assert!(Dir::open(file.to_str().unwrap()).is_none());
}

#[test]
fn open_modes_and_file_operations_match() {
    // Cover every distinct `VFileOpen` mapping, including ignored flags.
    let flags = [
        O_RDONLY,
        O_WRONLY,
        O_WRONLY | O_APPEND,
        O_RDWR,
        O_RDWR | O_TRUNC,
        O_RDWR | O_APPEND,
        O_RDONLY | O_APPEND,
        O_RDONLY | O_TRUNC,
        O_WRONLY | O_TRUNC,
        O_WRONLY | O_APPEND | O_CREAT,
        O_RDWR | O_CREAT,
        O_RDWR | O_TRUNC | O_CREAT,
    ];
    for (index, (flag, initial)) in flags
        .into_iter()
        .flat_map(|flag| [(flag, Some(b"hello" as &[u8])), (flag, None)])
        .enumerate()
    {
        let dir = TempDir::new(&format!("modes-{index}"));
        let c_name = format!("c{index}.bin");
        let rust_name = format!("r{index}.bin");
        if let Some(bytes) = initial {
            fs::write(dir.child(&c_name), bytes).unwrap();
            fs::write(dir.child(&rust_name), bytes).unwrap();
        }

        let c_dir = open_c_dir(dir.path());
        assert!(!c_dir.is_null());
        let rust_dir = Dir::open(dir.path().to_str().unwrap()).unwrap();

        let c_name_c = c_string(&c_name);
        let c_file = unsafe { oracle_vdir_open_file(c_dir, c_name_c.as_ptr(), flag) };
        let mode = OpenMode::from_c(flag).expect("supported flag mask");
        let mut rust_file = rust_dir.open_file(&rust_name, mode);
        assert_eq!(
            c_file.is_null(),
            rust_file.is_none(),
            "flag {flag:#o} initial {initial:?}"
        );

        if !c_file.is_null() {
            let mut rust_file = rust_file.take().expect("Rust opened with C");
            assert_eq!(
                unsafe { oracle_vfile_size(c_file) },
                rust_file.size(),
                "size"
            );

            let payload = b"TEST";
            assert_eq!(
                unsafe { oracle_vfile_write(c_file, payload.as_ptr().cast(), payload.len()) },
                rust_file.write(payload) as i64,
                "write"
            );
            assert_eq!(
                unsafe { oracle_vfile_seek(c_file, 0, 0) },
                rust_file.seek(0, Whence::Start),
                "seek"
            );

            let mut c_buffer = [0u8; 16];
            let mut rust_buffer = [0u8; 16];
            let c_read =
                unsafe { oracle_vfile_read(c_file, c_buffer.as_mut_ptr().cast(), c_buffer.len()) };
            let rust_read = rust_file.read(&mut rust_buffer);
            assert_eq!(c_read, rust_read as i64, "read count");
            assert_eq!(
                &c_buffer[..c_read as usize],
                &rust_buffer[..rust_read as usize],
                "read bytes"
            );

            unsafe { oracle_vfile_truncate(c_file, 128) };
            rust_file.truncate(128);
            assert_eq!(
                unsafe { oracle_vfile_size(c_file) },
                rust_file.size(),
                "grown size, flag {flag:#o}, initial {initial:?}"
            );

            assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
            assert!(rust_file.close());
        }
        unsafe { oracle_vdir_close(c_dir) };

        let c_bytes = fs::read(dir.child(&c_name));
        let rust_bytes = fs::read(dir.child(&rust_name));
        match (c_bytes, rust_bytes) {
            (Ok(c_bytes), Ok(rust_bytes)) => assert_eq!(c_bytes, rust_bytes, "file bytes"),
            (Err(_), Err(_)) => {}
            other => panic!("file existence differs for flag {flag:#o}: {other:?}"),
        }
    }
}

#[test]
fn from_c_rejects_unmapped_access_mode() {
    assert_eq!(OpenMode::from_c(0o3), None);
    assert_eq!(OpenMode::from_c(O_RDONLY | O_APPEND), Some(OpenMode::Read));
    assert_eq!(OpenMode::from_c(O_WRONLY | O_TRUNC), Some(OpenMode::Write));
    assert_eq!(OpenMode::from_c(O_RDWR), Some(OpenMode::ReadWrite));
}

#[test]
fn differential_random_file_operations() {
    let dir = TempDir::new("random-ops");
    let c_path = dir.child("c.bin");
    let rust_path = dir.child("rust.bin");

    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let initial: Vec<u8> = (0..700).map(|_| rng.next() as u8).collect();
    fs::write(&c_path, &initial).unwrap();
    fs::write(&rust_path, &initial).unwrap();

    let c_dir = open_c_dir(dir.path());
    let rust_dir = Dir::open(dir.path().to_str().unwrap()).unwrap();
    let c_name = c_string("c.bin");
    let c_file = unsafe { oracle_vdir_open_file(c_dir, c_name.as_ptr(), O_RDWR) };
    assert!(!c_file.is_null());
    let mut rust_file = rust_dir
        .open_file("rust.bin", OpenMode::ReadWrite)
        .expect("open Rust file");

    for iteration in 0..800 {
        let offset = i64::from(rng.next() % 1200);
        // A seek precedes every I/O, as stdio requires when switching direction and as the
        // C `size`/`truncate` implementations already do internally.
        let c_position = unsafe { oracle_vfile_seek(c_file, offset, 0) };
        let rust_position = rust_file.seek(offset, Whence::Start);
        assert_eq!(
            c_position, rust_position,
            "iteration {iteration}: seek {offset}"
        );

        match rng.range(5) {
            0 => {
                let length = rng.range(64);
                let mut c_buffer = vec![0u8; length];
                let mut rust_buffer = vec![0u8; length];
                let c_read = unsafe {
                    oracle_vfile_read(c_file, c_buffer.as_mut_ptr().cast(), c_buffer.len())
                };
                let rust_read = rust_file.read(&mut rust_buffer);
                assert_eq!(
                    c_read, rust_read as i64,
                    "iteration {iteration}: read count"
                );
                assert_eq!(
                    c_buffer, rust_buffer,
                    "iteration {iteration}: read bytes at {offset}"
                );
            }
            1 => {
                let bytes: Vec<u8> = (0..rng.range(48)).map(|_| rng.next() as u8).collect();
                let c_written =
                    unsafe { oracle_vfile_write(c_file, bytes.as_ptr().cast(), bytes.len()) };
                let rust_written = rust_file.write(&bytes);
                assert_eq!(
                    c_written, rust_written as i64,
                    "iteration {iteration}: write count"
                );
            }
            2 => {
                assert_eq!(
                    unsafe { oracle_vfile_size(c_file) },
                    rust_file.size(),
                    "iteration {iteration}: size"
                );
            }
            3 => {
                let size = rng.range(1500);
                unsafe { oracle_vfile_truncate(c_file, size) };
                rust_file.truncate(size as u64);
                assert_eq!(
                    unsafe { oracle_vfile_size(c_file) },
                    rust_file.size(),
                    "iteration {iteration}: truncate to {size}"
                );
            }
            _ => {
                let delta = i64::from(rng.next() % 80) - 40;
                let whence = rng.range(2) as i32 + 1;
                let c_position = unsafe { oracle_vfile_seek(c_file, delta, whence) };
                let rust_position = rust_file.seek(delta, Whence::from_c(whence).unwrap());
                assert_eq!(
                    c_position, rust_position,
                    "iteration {iteration}: relative seek {delta} whence {whence}"
                );
            }
        }
    }

    assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
    assert!(rust_file.close());
    unsafe { oracle_vdir_close(c_dir) };
    assert_eq!(fs::read(&c_path).unwrap(), fs::read(&rust_path).unwrap());
}

#[test]
fn truncate_only_grows() {
    let dir = TempDir::new("truncate");
    let c_path = dir.child("c.bin");
    let rust_path = dir.child("rust.bin");
    let initial: Vec<u8> = (0..37).map(|index| index as u8).collect();
    fs::write(&c_path, &initial).unwrap();
    fs::write(&rust_path, &initial).unwrap();

    let c_dir = open_c_dir(dir.path());
    let rust_dir = Dir::open(dir.path().to_str().unwrap()).unwrap();
    let c_name = c_string("c.bin");
    let c_file = unsafe { oracle_vdir_open_file(c_dir, c_name.as_ptr(), O_RDWR) };
    let mut rust_file = rust_dir.open_file("rust.bin", OpenMode::ReadWrite).unwrap();

    for size in [0u64, 10, 37, 38, 128, 100] {
        unsafe { oracle_vfile_truncate(c_file, size as usize) };
        rust_file.truncate(size);
        assert_eq!(
            unsafe { oracle_vfile_size(c_file) },
            rust_file.size(),
            "truncate({size})"
        );
    }
    assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
    assert!(rust_file.close());
    unsafe { oracle_vdir_close(c_dir) };

    let c_bytes = fs::read(&c_path).unwrap();
    assert_eq!(c_bytes, fs::read(&rust_path).unwrap());
    assert_eq!(c_bytes.len(), 128);
    assert_eq!(&c_bytes[..37], &initial[..]);
    assert!(c_bytes[37..].iter().all(|&byte| byte == 0));
}

#[test]
fn mapped_memory_round_trip_matches() {
    let dir = TempDir::new("map");
    let c_path = dir.child("c.bin");
    let rust_path = dir.child("rust.bin");
    let initial: Vec<u8> = (0..1000).map(|index| (index * 7) as u8).collect();
    fs::write(&c_path, &initial).unwrap();
    fs::write(&rust_path, &initial).unwrap();

    let c_dir = open_c_dir(dir.path());
    let rust_dir = Dir::open(dir.path().to_str().unwrap()).unwrap();
    let c_name = c_string("c.bin");
    let c_file = unsafe { oracle_vdir_open_file(c_dir, c_name.as_ptr(), O_RDWR) };
    let mut rust_file = rust_dir.open_file("rust.bin", OpenMode::ReadWrite).unwrap();

    // Mapping a file shorter than the requested size zero-fills the tail.
    for size in [512usize, 1500] {
        unsafe { oracle_vfile_seek(c_file, 100, 0) };
        rust_file.seek(100, Whence::Start);
        let c_memory = unsafe { oracle_vfile_map(c_file, size, 2) };
        let mut rust_memory = rust_file.map(size, true).expect("map");
        assert!(!c_memory.is_null());
        assert_eq!(rust_memory.len(), size);
        let c_bytes = unsafe { std::slice::from_raw_parts(c_memory.cast::<u8>(), size) };
        assert_eq!(c_bytes, rust_memory.as_slice(), "mapped bytes, size {size}");

        for index in (0..size).step_by(7) {
            rust_memory.as_mut_slice()[index] ^= 0x5A;
        }
        let c_bytes = unsafe { std::slice::from_raw_parts_mut(c_memory.cast::<u8>(), size) };
        for index in (0..size).step_by(7) {
            c_bytes[index] ^= 0x5A;
        }

        unsafe { oracle_vfile_unmap(c_file, c_memory, size) };
        rust_file.unmap(&rust_memory);
        drop(rust_memory);
    }

    // A freshly opened read-only mapping must never write back, even if the buffer is
    // modified. Close the write-mapped handles first so the sticky writable flag is reset,
    // as it would be for a new `VFile`.
    assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
    assert!(rust_file.close());
    let c_file = unsafe { oracle_vdir_open_file(c_dir, c_name.as_ptr(), O_RDWR) };
    assert!(!c_file.is_null());
    let mut rust_file = rust_dir.open_file("rust.bin", OpenMode::ReadWrite).unwrap();

    let snapshot = fs::read(&rust_path).unwrap();
    unsafe { oracle_vfile_seek(c_file, 0, 0) };
    rust_file.seek(0, Whence::Start);
    let c_memory = unsafe { oracle_vfile_map(c_file, 64, 1) };
    let mut rust_memory = rust_file.map(64, false).expect("read-only map");
    let c_bytes = unsafe { std::slice::from_raw_parts_mut(c_memory.cast::<u8>(), 64) };
    c_bytes[0] = 0xFF;
    rust_memory.as_mut_slice()[0] = 0xFF;
    unsafe { oracle_vfile_unmap(c_file, c_memory, 64) };
    rust_file.unmap(&rust_memory);
    drop(rust_memory);

    assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
    assert!(rust_file.close());
    unsafe { oracle_vdir_close(c_dir) };
    let c_bytes = fs::read(&c_path).unwrap();
    assert_eq!(c_bytes, fs::read(&rust_path).unwrap());
    assert_eq!(c_bytes, snapshot);
}

#[test]
fn anonymous_memory_matches() {
    for size in [0usize, 1, 7, 4095, 4096, 4097, 8192] {
        let c_memory = unsafe { oracle_anonymous_memory_map(size) };
        let rust_memory = AnonymousMemory::new(size);
        assert_eq!(
            c_memory.is_null(),
            rust_memory.is_none(),
            "allocation success for {size}"
        );
        if let Some(mut rust_memory) = rust_memory {
            let c_bytes = unsafe { std::slice::from_raw_parts(c_memory.cast::<u8>(), size) };
            assert!(c_bytes.iter().all(|&byte| byte == 0), "C zero fill");
            assert_eq!(rust_memory.len(), size);
            assert!(
                rust_memory.as_slice().iter().all(|&byte| byte == 0),
                "Rust zero fill"
            );

            for (index, byte) in rust_memory.as_mut_slice().iter_mut().enumerate() {
                *byte = (index * 31) as u8;
            }
            let c_bytes = unsafe { std::slice::from_raw_parts_mut(c_memory.cast::<u8>(), size) };
            for (index, byte) in c_bytes.iter_mut().enumerate() {
                *byte = (index * 31) as u8;
            }
            assert_eq!(c_bytes, rust_memory.as_slice());

            unsafe { oracle_mapped_memory_free(c_memory, size) };
        }
    }
}

#[test]
fn utf8_names_enumerate_and_delete_match() {
    let base = TempDir::new("utf8");
    let names = [
        "日本語.txt".to_owned(),
        "naïve-данные.bin".to_owned(),
        "😀😀.dat".to_owned(),
        "long-ñame-".to_owned() + &"x".repeat(80) + ".bin",
    ];

    // Enumerate both cursors over the same directory.
    for name in &names {
        fs::write(base.child(name), name.as_bytes()).unwrap();
    }
    let c_handle = open_c_dir(base.path());
    let mut rust_dir = Dir::open(base.path().to_str().unwrap()).unwrap();
    loop {
        let c_entry = next_c(c_handle);
        let rust_entry = rust_dir.next_entry();
        match (&c_entry, &rust_entry) {
            (None, None) => break,
            (Some((c_name, c_kind)), Some(entry)) => {
                assert_eq!(c_name, entry.name());
                assert_eq!(entry_kind(*c_kind), entry.kind());
            }
            _ => panic!("UTF-8 enumeration lengths differ"),
        }
    }
    unsafe { oracle_vdir_close(c_handle) };

    // Delete through the wide path, using separate copies for C and Rust.
    let c_root = base.child("c");
    let rust_root = base.child("r");
    fs::create_dir(&c_root).unwrap();
    fs::create_dir(&rust_root).unwrap();
    let c_dir = open_c_dir(&c_root);
    let rust_dir = Dir::open(rust_root.to_str().unwrap()).unwrap();
    for name in &names {
        fs::write(c_root.join(name), b"c").unwrap();
        fs::write(rust_root.join(name), b"r").unwrap();
        let c_name = c_string(name);
        assert_eq!(
            unsafe { oracle_vdir_delete_file(c_dir, c_name.as_ptr()) },
            1,
            "C delete {name}"
        );
        assert!(rust_dir.delete_file(name), "Rust delete {name}");
        assert!(!c_root.join(name).exists());
        assert!(!rust_root.join(name).exists());
        // Deleting a missing entry fails in both.
        assert_eq!(
            unsafe { oracle_vdir_delete_file(c_dir, c_name.as_ptr()) },
            0,
            "C delete missing {name}"
        );
        assert!(!rust_dir.delete_file(name));
    }
    unsafe { oracle_vdir_close(c_dir) };
}

#[test]
fn create_dir_matches() {
    let base = TempDir::new("mkdir");
    let c_root = base.child("c");
    let rust_root = base.child("r");
    let c_result = unsafe {
        let path = c_path(&c_root);
        oracle_vdir_create(path.as_ptr())
    };
    assert_eq!(c_result, 1);
    assert!(windows_platform::create_dir(rust_root.to_str().unwrap()));

    // Recreating an existing directory succeeds in both.
    let c_result = unsafe {
        let path = c_path(&c_root);
        oracle_vdir_create(path.as_ptr())
    };
    assert_eq!(
        i32::from(windows_platform::create_dir(rust_root.to_str().unwrap())),
        c_result
    );
    assert_eq!(c_result, 1);

    // A plain file with the requested name: compare whatever the OS reports.
    let c_file = c_root.join("existing-file");
    let rust_file = rust_root.join("existing-file");
    fs::write(&c_file, b"x").unwrap();
    fs::write(&rust_file, b"x").unwrap();
    let c_result = unsafe {
        let path = c_path(&c_file);
        oracle_vdir_create(path.as_ptr())
    };
    assert_eq!(
        i32::from(windows_platform::create_dir(rust_file.to_str().unwrap())),
        c_result
    );

    // Missing intermediate directory fails in both.
    let c_missing = c_root.join("missing/child");
    let rust_missing = rust_root.join("missing/child");
    let c_result = unsafe {
        let path = c_path(&c_missing);
        oracle_vdir_create(path.as_ptr())
    };
    assert_eq!(
        i32::from(windows_platform::create_dir(rust_missing.to_str().unwrap())),
        c_result
    );
    assert_eq!(c_result, 0);
    assert!(!c_missing.is_dir());
    assert!(!rust_missing.is_dir());
}

#[test]
fn delete_file_and_directory_matches() {
    let base = TempDir::new("delete");
    let c_root = base.child("c");
    let rust_root = base.child("r");
    fs::create_dir(&c_root).unwrap();
    fs::create_dir(&rust_root).unwrap();

    for root in [&c_root, &rust_root] {
        fs::write(root.join("file.txt"), b"data").unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        fs::create_dir(root.join("full")).unwrap();
        fs::write(root.join("full/child"), b"child").unwrap();
    }

    let c_dir = open_c_dir(&c_root);
    let rust_dir = Dir::open(rust_root.to_str().unwrap()).unwrap();

    for name in ["file.txt", "empty"] {
        let c_name = c_string(name);
        assert_eq!(
            unsafe { oracle_vdir_delete_file(c_dir, c_name.as_ptr()) },
            1,
            "C delete {name}"
        );
        assert!(rust_dir.delete_file(name), "Rust delete {name}");
    }
    for name in ["file.txt", "empty"] {
        let c_name = c_string(name);
        assert_eq!(
            unsafe { oracle_vdir_delete_file(c_dir, c_name.as_ptr()) },
            0,
            "C delete missing {name}"
        );
        assert!(!rust_dir.delete_file(name), "Rust delete missing {name}");
    }

    let full = c_string("full");
    assert_eq!(
        unsafe { oracle_vdir_delete_file(c_dir, full.as_ptr()) },
        0,
        "C must not remove a non-empty directory"
    );
    assert!(!rust_dir.delete_file("full"));
    assert!(c_root.join("full/child").exists());
    assert!(rust_root.join("full/child").exists());

    let missing = c_string("does-not-exist");
    assert_eq!(
        unsafe { oracle_vdir_delete_file(c_dir, missing.as_ptr()) },
        0
    );
    assert!(!rust_dir.delete_file("does-not-exist"));

    unsafe { oracle_vdir_close(c_dir) };
}

#[test]
fn open_dir_matches() {
    let base = TempDir::new("open-dir");
    fs::create_dir(base.child("child")).unwrap();
    fs::write(base.child("child/file"), b"x").unwrap();

    let rust_dir = Dir::open(base.path().to_str().unwrap()).unwrap();
    let c_dir = open_c_dir(base.path());
    let child = c_string("child");
    let c_child = unsafe { oracle_vdir_open_dir(c_dir, child.as_ptr()) };
    let rust_child = rust_dir.open_dir("child");
    assert!(!c_child.is_null());
    assert!(rust_child.is_some());

    let missing = c_string("missing");
    assert!(unsafe { oracle_vdir_open_dir(c_dir, missing.as_ptr()) }.is_null());
    assert!(rust_dir.open_dir("missing").is_none());

    let name = c_string("file");
    let c_file = unsafe { oracle_vdir_open_file(c_child, name.as_ptr(), O_RDONLY) };
    assert!(!c_file.is_null());
    assert_eq!(unsafe { oracle_vfile_close(c_file) }, 1);
    unsafe { oracle_vdir_close(c_child) };

    unsafe { oracle_vdir_close(c_dir) };
}

#[test]
fn stat_and_rename_round_trip() {
    let dir = TempDir::new("stat-rename");
    let file = dir.child("file.bin");
    fs::write(&file, b"1234567890").unwrap();

    assert_eq!(
        stat(file.to_str().unwrap()).unwrap(),
        Stat {
            kind: EntryKind::File,
            size: 10
        }
    );
    assert_eq!(
        stat(dir.path().to_str().unwrap()).unwrap().kind,
        EntryKind::Directory
    );
    let missing = dir.child("nope");
    assert_eq!(
        stat(missing.to_str().unwrap()).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );

    let renamed = dir.child("renamed.bin");
    windows_platform::rename(&file, &renamed).unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read(&renamed).unwrap(), b"1234567890");

    let destination = dir.child("destination.bin");
    fs::write(&destination, b"old").unwrap();
    windows_platform::rename(&renamed, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"1234567890");

    assert_eq!(
        windows_platform::rename(dir.child("missing"), dir.child("other"))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );

    let subdir = dir.child("sub");
    fs::create_dir(&subdir).unwrap();
    let moved = dir.child("moved");
    windows_platform::rename(&subdir, &moved).unwrap();
    assert!(moved.is_dir());
}
