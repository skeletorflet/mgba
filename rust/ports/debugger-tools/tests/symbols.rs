//! Differential tests for symbol storage and the ARMIPS loader against
//! `src/debugger/symbols.c`.

use std::ffi::{CStr, CString, c_char, c_void};

use debugger_tools::symbols::SymbolTable;

unsafe extern "C" {
    fn oracle_symbols_new() -> *mut c_void;
    fn oracle_symbols_free(handle: *mut c_void);
    fn oracle_symbols_add(handle: *mut c_void, name: *const c_char, value: i32, segment: i32);
    fn oracle_symbols_lookup(
        handle: *mut c_void,
        name: *const c_char,
        value: *mut i32,
        segment: *mut i32,
    ) -> i32;
    fn oracle_symbols_reverse(handle: *mut c_void, value: i32, segment: i32) -> *const c_char;
    fn oracle_symbols_remove(handle: *mut c_void, name: *const c_char);
    fn oracle_symbols_load(handle: *mut c_void, data: *const u8, length: usize);
}

fn c_lookup(handle: *mut c_void, name: &[u8]) -> Option<(i32, i32)> {
    let name = CString::new(name).unwrap();
    let mut value = 0i32;
    let mut segment = 0i32;
    let found =
        unsafe { oracle_symbols_lookup(handle, name.as_ptr(), &mut value, &mut segment) } != 0;
    found.then_some((value, segment))
}

fn c_reverse(handle: *mut c_void, value: i32, segment: i32) -> Option<Vec<u8>> {
    let pointer = unsafe { oracle_symbols_reverse(handle, value, segment) };
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(pointer) }.to_bytes().to_vec())
    }
}

struct Pair {
    oracle: *mut c_void,
    rust: SymbolTable,
}

impl Pair {
    fn new() -> Self {
        Self {
            oracle: unsafe { oracle_symbols_new() },
            rust: SymbolTable::new(),
        }
    }

    fn add(&mut self, name: &[u8], value: i32, segment: i32) {
        let c_name = CString::new(name).unwrap();
        unsafe { oracle_symbols_add(self.oracle, c_name.as_ptr(), value, segment) };
        self.rust.add_bytes(name, value, segment);
    }

    fn remove(&mut self, name: &[u8]) {
        let c_name = CString::new(name).unwrap();
        unsafe { oracle_symbols_remove(self.oracle, c_name.as_ptr()) };
        self.rust.remove_bytes(name);
    }

    fn load(&mut self, data: &[u8]) {
        unsafe { oracle_symbols_load(self.oracle, data.as_ptr(), data.len()) };
        self.rust.load_armips_symbols(data);
    }

    fn check(&self, names: &[&[u8]]) {
        for name in names {
            assert_eq!(
                self.rust.lookup_bytes(name),
                c_lookup(self.oracle, name),
                "forward lookup mismatch for {:?}",
                String::from_utf8_lossy(name)
            );
        }
    }

    fn check_reverse(&self, addresses: &[(i32, i32)]) {
        for &(value, segment) in addresses {
            assert_eq!(
                self.rust.reverse_lookup(value, segment),
                c_reverse(self.oracle, value, segment).as_deref(),
                "reverse lookup mismatch for ({value}, {segment})"
            );
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        unsafe { oracle_symbols_free(self.oracle) };
    }
}

#[test]
fn forward_and_reverse_match_c() {
    let mut pair = Pair::new();
    let names: &[&[u8]] = &[b"a", b"b", b"c", b"main", b"missing"];
    pair.check(names);
    pair.check_reverse(&[(0, -1), (1, -1), (2, 0)]);

    pair.add(b"a", 1, -1);
    pair.add(b"b", 2, 0);
    pair.check(names);
    pair.check_reverse(&[(0, -1), (1, -1), (2, 0), (-1, 0)]);

    // Same name, new address: the C table leaves the old reverse entry alone.
    pair.add(b"a", 5, -1);
    pair.check(names);
    pair.check_reverse(&[(1, -1), (5, -1), (2, 0)]);

    // Same address, different name: reverse lookup returns the newest name.
    pair.add(b"c", 2, 0);
    pair.check(names);
    pair.check_reverse(&[(2, 0), (1, -1), (5, -1)]);

    // Negative and segmented addresses.
    pair.add(b"neg", -1, -1);
    pair.add(b"seg", 0x10, 3);
    pair.check(&[b"neg", b"seg"]);
    pair.check_reverse(&[(-1, -1), (0x10, 3)]);

    pair.remove(b"a");
    pair.check(names);
    // Removing "a" removed the current reverse entry (5, -1), not the stale
    // entry for (1, -1).
    pair.check_reverse(&[(1, -1), (5, -1), (2, 0)]);

    pair.remove(b"missing");
    pair.remove(b"b");
    pair.check(names);
    pair.check_reverse(&[(2, 0), (1, -1)]);
}

#[test]
fn armips_loader_matches_c() {
    let mut pair = Pair::new();

    let mut data = Vec::new();
    data.extend_from_slice(b"00000100 main\n");
    data.extend_from_slice(b"00000104 helper,0x10\n");
    data.extend_from_slice(b"0000abcd .directive\n");
    data.extend_from_slice(b"0000ABCD func\r\n");
    data.extend_from_slice(b"00000000\n");
    data.extend_from_slice(b"00000001 \n");
    data.extend_from_slice(b"00000002name\n");
    data.extend_from_slice(b"00000003\tname with space\n");
    data.extend_from_slice(b"00000004name,size,extra\n");
    data.extend_from_slice(b"00000005   name\n");
    data.extend_from_slice(b"00000006\0ignored\n");
    data.extend_from_slice(b"0000000");
    data.extend_from_slice(b"00000007");
    data.extend_from_slice(b"00000008name");
    data.extend_from_slice(b"00000009name\n");
    data.extend_from_slice(b"0000000A name\n0000000B name\n");
    data.extend_from_slice(b"0000FFFF caf\xC3\xA9\n");
    data.extend_from_slice(b"12345678\n");
    data.extend_from_slice(b"00000010 empty\n\n");
    pair.load(&data);

    pair.check(&[
        b"main",
        b"helper",
        b"func\r",
        b"",
        b"name",
        b"name with space",
        b"   name",
        b"caf\xC3\xA9",
        b"directive",
        b"missing",
    ]);
    pair.check_reverse(&[
        (0x100, -1),
        (0x104, -1),
        (0x08, -1),
        (0x09, -1),
        (0x0A, -1),
        (0x0B, -1),
        (0xFFFF, -1),
        (0x12345678, -1),
    ]);
}

#[test]
fn armips_loader_splits_long_lines_like_vfile() {
    let mut pair = Pair::new();
    let mut data = Vec::new();
    data.extend_from_slice(b"00000100 ");
    data.extend_from_slice(&vec![b'x'; 600]);
    data.extend_from_slice(b"\n");
    data.extend_from_slice(b"00000200 short\n");
    pair.load(&data);

    let long_name = vec![b'x'; 503];
    pair.check(&[&long_name, b"short", b"x", b"missing"]);
    pair.check_reverse(&[(0x100, -1), (0x200, -1)]);
}

#[test]
fn add_bytes_and_utf8_match_c() {
    let mut pair = Pair::new();
    pair.add("caf\u{e9}".as_bytes(), 0x400, 0);
    pair.add(b"raw\xFF", 0x401, 1);
    pair.check(&["caf\u{e9}".as_bytes(), b"raw\xFF"]);
    pair.check_reverse(&[(0x400, 0), (0x401, 1)]);
}
