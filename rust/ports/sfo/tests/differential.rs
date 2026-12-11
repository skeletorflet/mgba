//! Differential tests for the SFO writer against `src/util/sfo.c`.

use std::ffi::{CString, c_char, c_void};

use sfo::Sfo;

unsafe extern "C" {
    fn oracle_sfo_init() -> *mut c_void;
    fn oracle_sfo_deinit(handle: *mut c_void);
    fn oracle_sfo_clear(handle: *mut c_void);
    fn oracle_sfo_add_u32(handle: *mut c_void, name: *const c_char, value: u32) -> i32;
    fn oracle_sfo_add_str(
        handle: *mut c_void,
        name: *const c_char,
        value: *const c_char,
    ) -> i32;
    fn oracle_sfo_set_title(handle: *mut c_void, title: *const c_char) -> i32;
    fn oracle_sfo_write(handle: *mut c_void, out: *mut *mut u8, size: *mut usize) -> i32;
    fn oracle_sfo_free_bytes(bytes: *mut u8);
}

/// xorshift32.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, bound: usize) -> usize {
        let bound = u32::try_from(bound).expect("bound fits u32");
        if bound == 0 {
            0
        } else {
            self.next_u32() as usize % bound as usize
        }
    }

    fn pick<'a, T>(&mut self, values: &'a [T]) -> &'a T {
        &values[self.range(values.len())]
    }
}

const DEFAULT_NAMES: &[&str] = &[
    "APP_VER",
    "ATTRIBUTE",
    "ATTRIBUTE2",
    "ATTRIBUTE_MINOR",
    "BOOT_FILE",
    "CATEGORY",
    "CONTENT_ID",
    "EBOOT_APP_MEMSIZE",
    "EBOOT_ATTRIBUTE",
    "EBOOT_PHY_MEMSIZE",
    "LAREA_TYPE",
    "NP_COMMUNICATION_ID",
    "PARENTAL_LEVEL",
    "PSP2_DISP_VER",
    "PSP2_SYSTEM_VER",
    "STITLE",
    "TITLE",
    "TITLE_ID",
    "VERSION",
];

/// Defaults that carry an explicit data reservation. Turning one of these into a
/// `u32` makes the C `SfoWrite` trip its `mASSERT` (the reservation and the four
/// written bytes disagree), so the differential generator never does it.
const RESERVED_DEFAULTS: &[&str] = &[
    "BOOT_FILE",
    "CONTENT_ID",
    "NP_COMMUNICATION_ID",
    "STITLE",
    "TITLE",
];

const NAME_CHARS: &[char] = &[
    'a', 'B', 'z', '0', '9', '_', '-', ' ', '.', 'é', 'ß', '日', '語', '🎮', '\u{1F680}',
];

enum Op {
    AddU32(String, u32),
    AddStr(String, String),
    SetTitle(String),
}

fn random_chars(rng: &mut Rng, len: usize) -> String {
    (0..len)
        .map(|_| *rng.pick(NAME_CHARS))
        .collect::<String>()
}

fn random_name(rng: &mut Rng, used: &[String]) -> String {
    match rng.range(6) {
        0 if !used.is_empty() => used[rng.range(used.len())].clone(),
        1 => (*rng.pick(DEFAULT_NAMES)).to_owned(),
        2 => {
            let len = 60 + rng.range(240);
            random_chars(rng, len)
        }
        _ => {
            let len = rng.range(12);
            random_chars(rng, len)
        }
    }
}

fn random_value(rng: &mut Rng) -> String {
    match rng.range(6) {
        0 => String::new(),
        1 => "日本語のタイトル".to_owned(),
        2 => {
            let len = 1 + rng.range(80);
            random_chars(rng, len)
        }
        3 => "x".repeat(1 + rng.range(400)),
        4 => "mixed テキスト 🎮 value".to_owned(),
        _ => "Homebrew".to_owned(),
    }
}

fn random_ops(rng: &mut Rng, count: usize) -> Vec<Op> {
    let mut used: Vec<String> = Vec::new();
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        if rng.range(10) < 4 {
            let mut name = random_name(rng, &used);
            if RESERVED_DEFAULTS.contains(&name.as_str()) {
                name.push('_');
            }
            let value = rng.next_u32();
            used.push(name.clone());
            ops.push(Op::AddU32(name, value));
        } else if rng.range(10) < 9 {
            let name = random_name(rng, &used);
            let value = random_value(rng);
            used.push(name.clone());
            ops.push(Op::AddStr(name, value));
        } else {
            used.push("TITLE".to_owned());
            used.push("STITLE".to_owned());
            ops.push(Op::SetTitle(random_value(rng)));
        }
    }
    ops
}

fn apply_rust(sfo: &mut Sfo, op: &Op) -> bool {
    match op {
        Op::AddU32(name, value) => sfo.add_u32(name, *value),
        Op::AddStr(name, value) => sfo.add_str(name, value),
        Op::SetTitle(title) => sfo.set_title(title),
    }
}

fn c_string(value: &str) -> CString {
    CString::new(value).expect("generated strings have no interior NUL")
}

fn apply_c(handle: *mut c_void, op: &Op) -> bool {
    match op {
        Op::AddU32(name, value) => {
            let name = c_string(name);
            // SAFETY: `handle` is live and `name` outlives the call; the oracle copies it.
            unsafe { oracle_sfo_add_u32(handle, name.as_ptr(), *value) != 0 }
        }
        Op::AddStr(name, value) => {
            let name = c_string(name);
            let value = c_string(value);
            // SAFETY: `handle` is live and both strings outlive the call.
            unsafe { oracle_sfo_add_str(handle, name.as_ptr(), value.as_ptr()) != 0 }
        }
        Op::SetTitle(title) => {
            let title = c_string(title);
            // SAFETY: `handle` is live and `title` outlives the call.
            unsafe { oracle_sfo_set_title(handle, title.as_ptr()) != 0 }
        }
    }
}

fn describe(op: &Op) -> String {
    match op {
        Op::AddU32(name, value) => {
            format!("add_u32({:?} [{} bytes], {value:#010x})", head(name), name.len())
        }
        Op::AddStr(name, value) => format!(
            "add_str({:?} [{} bytes], {:?} [{} bytes])",
            head(name),
            name.len(),
            head(value),
            value.len()
        ),
        Op::SetTitle(title) => format!("set_title({:?} [{} bytes])", head(title), title.len()),
    }
}

fn head(value: &str) -> &str {
    match value.char_indices().nth(40) {
        Some((index, _)) => &value[..index],
        None => value,
    }
}

/// Replay `ops` through both implementations, then compare every write result byte for
/// byte.
fn check_case(case: &str, ops: &[Op]) {
    let mut rust = Sfo::new();
    // SAFETY: the oracle owns its own table and all strings.
    let handle = unsafe { oracle_sfo_init() };
    assert!(!handle.is_null(), "{case}: oracle init failed");

    for (index, op) in ops.iter().enumerate() {
        let rust_ok = apply_rust(&mut rust, op);
        let c_ok = apply_c(handle, op);
        assert_eq!(
            rust_ok,
            c_ok,
            "{case} operation #{index} result mismatch: {}",
            describe(op)
        );
    }

    let rust_bytes = rust.to_bytes();
    let mut out: *mut u8 = std::ptr::null_mut();
    let mut size = 0usize;
    // SAFETY: `handle` is live and both out-params are valid.
    let c_ok = unsafe { oracle_sfo_write(handle, &mut out, &mut size) != 0 };

    match rust_bytes {
        None => {
            assert!(!c_ok, "{case}: C wrote a table Rust considers empty");
            assert_eq!(size, 0, "{case}: failed C write produced bytes");
        }
        Some(bytes) => {
            assert!(c_ok, "{case}: C write failed for a non-empty table");
            assert_eq!(size, bytes.len(), "{case}: output size mismatch");
            // SAFETY: a successful write fills `out` with `size` bytes.
            let c_bytes = unsafe { std::slice::from_raw_parts(out, size) };
            if bytes != c_bytes {
                let mismatch = bytes
                    .iter()
                    .zip(c_bytes.iter())
                    .position(|(a, b)| a != b)
                    .unwrap_or(bytes.len().min(c_bytes.len()));
                panic!(
                    "{case}: output mismatch at byte {mismatch}: rust={:#04x} c={:#04x} (rust_len={}, c_len={})",
                    bytes.get(mismatch).copied().unwrap_or(0),
                    c_bytes.get(mismatch).copied().unwrap_or(0),
                    bytes.len(),
                    c_bytes.len()
                );
            }
        }
    }

    // SAFETY: `out` came from the oracle and is null when unused; the handle is live.
    unsafe {
        oracle_sfo_free_bytes(out);
        oracle_sfo_deinit(handle);
    }
}

#[test]
fn fresh_defaults_match() {
    check_case("fresh-defaults", &[]);
    check_case(
        "fresh-defaults-write-twice",
        &[
            Op::AddU32("aaa".to_owned(), 0),
            Op::AddU32("zzz".to_owned(), u32::MAX),
        ],
    );
}

#[test]
fn set_title_variants_match() {
    check_case(
        "title-ascii",
        &[Op::SetTitle("My Homebrew".to_owned())],
    );
    check_case(
        "title-unicode",
        &[Op::SetTitle("日本語 🎮 Homebrew".to_owned())],
    );
    check_case("title-empty", &[Op::SetTitle(String::new())]);
    check_case(
        "title-long",
        &[Op::SetTitle("é".repeat(2000))],
    );
    check_case(
        "title-then-override",
        &[
            Op::SetTitle("First".to_owned()),
            Op::AddStr("TITLE".to_owned(), "Second".to_owned()),
            Op::AddStr("STITLE".to_owned(), String::new()),
            Op::SetTitle("Third".to_owned()),
        ],
    );
}

#[test]
fn duplicates_and_overrides_match() {
    let ops = [
        Op::AddStr("CUSTOM".to_owned(), "one".to_owned()),
        Op::AddStr("CUSTOM".to_owned(), "two".to_owned()),
        Op::AddU32("CUSTOM".to_owned(), 7),
        Op::AddStr("CUSTOM".to_owned(), "three".to_owned()),
        Op::AddU32("custom".to_owned(), 0),
        Op::AddStr("custom".to_owned(), "same spelling".to_owned()),
    ];
    check_case("duplicates", &ops);

    check_case(
        "default-overrides",
        &DEFAULT_NAMES
            .iter()
            .map(|name| Op::AddStr((*name).to_owned(), "override".to_owned()))
            .collect::<Vec<_>>(),
    );
    check_case(
        "empty-name",
        &[
            Op::AddStr(String::new(), "empty key".to_owned()),
            Op::AddU32(String::new(), 0),
            Op::AddStr("".to_owned(), "again".to_owned()),
        ],
    );
}

#[test]
fn long_keys_match() {
    check_case(
        "long-key-single",
        &[Op::AddStr("k".repeat(70_000), "value".to_owned())],
    );
    check_case(
        "long-key-truncated-nameofs",
        &[
            Op::AddStr("B".to_owned(), "first".to_owned()),
            Op::AddStr("A".repeat(70_000), "long".to_owned()),
            Op::AddStr("C".to_owned(), "third".to_owned()),
            Op::AddU32("D".to_owned(), 4),
        ],
    );
    check_case(
        "many-long-keys",
        &[
            Op::AddStr(format!("m{}", "n".repeat(65_540)), "x".to_owned()),
            Op::AddStr(format!("n{}", "o".repeat(65_540)), "y".to_owned()),
        ],
    );
}

#[test]
fn random_operations_match() {
    for seed in 1..=60u64 {
        let mut rng = Rng::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xDEAD_BEEF);
        let count = rng.range(40);
        let ops = random_ops(&mut rng, count);
        check_case(&format!("random-seed-{seed}"), &ops);
    }
}

#[test]
fn empty_table_matches() {
    let mut rust = Sfo::new();
    rust.clear();
    assert!(rust.is_empty());
    assert_eq!(rust.len(), 0);
    assert!(rust.to_bytes().is_none());
    assert!(!rust.write_to(&mut Vec::new()));

    // SAFETY: the handle is live for the whole block.
    let handle = unsafe { oracle_sfo_init() };
    assert!(!handle.is_null());
    // SAFETY: `handle` is live.
    unsafe { oracle_sfo_clear(handle) };

    let mut out: *mut u8 = std::ptr::null_mut();
    let mut size = 0usize;
    // SAFETY: `handle` is live and the out-params are valid.
    let c_ok = unsafe { oracle_sfo_write(handle, &mut out, &mut size) != 0 };
    assert!(!c_ok, "C SfoWrite must fail for an empty table");
    assert_eq!(size, 0);
    // SAFETY: freeing the oracle result and the handle.
    unsafe {
        oracle_sfo_free_bytes(out);
        oracle_sfo_deinit(handle);
    }
}

#[test]
fn write_to_matches_bytes() {
    let mut sfo = Sfo::new();
    sfo.set_title("Test ✨");
    sfo.add_u32("CUSTOM", 0xDEAD_BEEF);
    let expected = sfo.to_bytes().expect("non-empty table");
    let mut out = Vec::new();
    assert!(sfo.write_to(&mut out));
    assert_eq!(out, expected);

    // Matches the C output as well.
    check_case(
        "write-to",
        &[
            Op::SetTitle("Test ✨".to_owned()),
            Op::AddU32("CUSTOM".to_owned(), 0xDEAD_BEEF),
        ],
    );
}
