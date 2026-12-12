//! TBL-fuzz driver tests: argument validation and the byte-at-a-time decode loop.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use platform_tools::tbl_fuzz::{LINE_BUFFER_LEN, TblDecoder, run};

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

struct TempFile {
    path: PathBuf,
}

impl TempFile {
    fn new(tag: &str, bytes: &[u8]) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut path = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        path.push(format!(
            "mgba-tbl-fuzz-{}-{tag}-{nanos}-{}",
            process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, bytes).expect("write temp file");
        Self { path }
    }

    fn path(&self) -> &str {
        self.path.to_str().expect("utf-8 path")
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Default)]
struct Log {
    bytes: Vec<u8>,
    finished: usize,
    line_len: Option<usize>,
}

struct FakeDecoder {
    log: Rc<RefCell<Log>>,
}

impl TblDecoder for FakeDecoder {
    fn advance(&mut self, byte: u8, line: &mut [u8]) -> isize {
        let mut log = self.log.borrow_mut();
        log.bytes.push(byte);
        log.line_len = Some(line.len());
        0
    }

    fn finish(&mut self, line: &mut [u8]) -> isize {
        let mut log = self.log.borrow_mut();
        log.finished += 1;
        log.line_len = Some(line.len());
        0
    }
}

#[test]
fn wrong_argument_count_exits_one_without_loading() {
    let loaded = Rc::new(RefCell::new(false));
    let code = run(&argv(&["tbl-fuzz", "table.tbl"]), {
        let loaded = Rc::clone(&loaded);
        move |_| {
            *loaded.borrow_mut() = true;
            None
        }
    });
    assert_eq!(code, 1);
    assert!(!*loaded.borrow());

    let code = run(&argv(&["tbl-fuzz", "a", "b", "c"]), |_| None);
    assert_eq!(code, 1);
}

#[test]
fn missing_table_exits_one() {
    let missing = TempFile::new("missing-table", b"");
    let path = missing.path().to_owned();
    drop(missing);
    let code = run(&argv(&["tbl-fuzz", &path, &path]), |_| {
        panic!("loader must not run")
    });
    assert_eq!(code, 1);
}

#[test]
fn loader_failure_exits_one() {
    let table = TempFile::new("table", b"00=41\n");
    let input = TempFile::new("input", b"AB");
    let code = run(&argv(&["tbl-fuzz", table.path(), input.path()]), |_| None);
    assert_eq!(code, 1);
}

#[test]
fn missing_input_exits_one() {
    let table = TempFile::new("table", b"00=41\n");
    let missing = TempFile::new("input", b"");
    let path = missing.path().to_owned();
    drop(missing);
    let log = Rc::new(RefCell::new(Log::default()));
    let code = run(&argv(&["tbl-fuzz", table.path(), &path]), {
        let log = Rc::clone(&log);
        move |_| Some(Box::new(FakeDecoder { log }) as Box<dyn TblDecoder>)
    });
    assert_eq!(code, 1);
    assert_eq!(log.borrow().bytes, []);
    assert_eq!(log.borrow().finished, 0);
}

#[test]
fn feeds_every_byte_and_finishes() {
    let table_bytes = [0x00u8, b'=', b'A'];
    let table = TempFile::new("table", &table_bytes);
    let input_bytes: Vec<u8> = (0..=255).collect();
    let input = TempFile::new("input", &input_bytes);

    let log = Rc::new(RefCell::new(Log::default()));
    let observed_table = Rc::new(RefCell::new(Vec::new()));
    let code = run(&argv(&["tbl-fuzz", table.path(), input.path()]), {
        let log = Rc::clone(&log);
        let observed_table = Rc::clone(&observed_table);
        move |bytes| {
            *observed_table.borrow_mut() = bytes.to_vec();
            Some(Box::new(FakeDecoder { log }) as Box<dyn TblDecoder>)
        }
    });

    assert_eq!(code, 0);
    assert_eq!(*observed_table.borrow(), table_bytes);
    let log = log.borrow();
    assert_eq!(log.bytes, input_bytes);
    assert_eq!(log.finished, 1);
    assert_eq!(log.line_len, Some(LINE_BUFFER_LEN));
}

#[test]
fn reads_across_the_internal_chunk_boundary() {
    let table = TempFile::new("table", b"00=41\n");
    let input_bytes: Vec<u8> = (0..5000).map(|value| value as u8).collect();
    let input = TempFile::new("input", &input_bytes);

    let log = Rc::new(RefCell::new(Log::default()));
    let code = run(&argv(&["tbl-fuzz", table.path(), input.path()]), {
        let log = Rc::clone(&log);
        move |_| Some(Box::new(FakeDecoder { log }) as Box<dyn TblDecoder>)
    });
    assert_eq!(code, 0);
    assert_eq!(log.borrow().bytes.len(), 5000);
    assert_eq!(log.borrow().finished, 1);
}

#[test]
fn empty_input_still_finishes() {
    let table = TempFile::new("table", b"");
    let input = TempFile::new("input", b"");
    let log = Rc::new(RefCell::new(Log::default()));
    let code = run(&argv(&["tbl-fuzz", table.path(), input.path()]), {
        let log = Rc::clone(&log);
        move |_| Some(Box::new(FakeDecoder { log }) as Box<dyn TblDecoder>)
    });
    assert_eq!(code, 0);
    let log = log.borrow();
    assert_eq!(log.bytes, []);
    assert_eq!(log.finished, 1);
}
