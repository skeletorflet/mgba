//! Differential tests for `Configuration` against `src/util/configuration.c`.

use std::ffi::{CString, c_char, c_void};

use mgba_util::configuration::Configuration;

unsafe extern "C" {
    fn oracle_config_new() -> *mut c_void;
    fn oracle_config_free(config: *mut c_void);
    fn oracle_config_set(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: *const c_char,
    );
    fn oracle_config_get(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        out: *mut c_char,
        cap: usize,
    ) -> i32;
    fn oracle_config_set_int(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: i32,
    );
    fn oracle_config_set_uint(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: u32,
    );
    fn oracle_config_set_float(
        config: *mut c_void,
        section: *const c_char,
        key: *const c_char,
        value: f32,
    );
    fn oracle_config_has_section(config: *mut c_void, section: *const c_char) -> i32;
    fn oracle_config_delete_section(config: *mut c_void, section: *const c_char);
    fn oracle_config_clear_value(config: *mut c_void, section: *const c_char, key: *const c_char);
    fn oracle_config_dump(
        config: *mut c_void,
        section: *const c_char,
        out: *mut c_char,
        capacity: usize,
    ) -> usize;
    fn oracle_config_dump_sections(config: *mut c_void, out: *mut c_char, capacity: usize)
    -> usize;
    fn oracle_config_read(config: *mut c_void, text: *const c_char, len: usize) -> i32;
    fn oracle_config_write(
        config: *mut c_void,
        out: *mut c_char,
        capacity: usize,
        outlen: *mut usize,
    ) -> i32;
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

    fn word(&mut self) -> String {
        let len = 1 + self.range(6);
        (0..len)
            .map(|_| (b'a' + self.range(26) as u8) as char)
            .collect()
    }

    fn value(&mut self) -> String {
        let len = self.range(8);
        (0..len)
            .map(|_| (b'a' + self.range(26) as u8) as char)
            .collect()
    }
}

fn cstr(value: &str) -> CString {
    CString::new(value).unwrap()
}

fn section_ptr(section: Option<&str>) -> *const c_char {
    thread_local! {
        static KEEP: std::cell::RefCell<Vec<CString>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    section.map_or(std::ptr::null(), |section| {
        let string = cstr(section);
        let ptr = string.as_ptr();
        KEEP.with(|keep| keep.borrow_mut().push(string));
        ptr
    })
}

fn get(rust: &Configuration, c: *mut c_void, section: Option<&str>, key: &str) -> Option<String> {
    let key_c = cstr(key);
    let section_ptr = section_ptr(section);
    let mut out = vec![0i8; 128];
    let found =
        unsafe { oracle_config_get(c, section_ptr, key_c.as_ptr(), out.as_mut_ptr(), out.len()) };
    let c_value = if found != 0 {
        Some(
            unsafe { std::ffi::CStr::from_ptr(out.as_ptr()) }
                .to_str()
                .unwrap()
                .to_string(),
        )
    } else {
        None
    };
    assert_eq!(
        rust.get(section, key).map(str::to_string),
        c_value,
        "get {section:?}/{key}"
    );
    c_value
}

fn split_nul(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let end = bytes[pos..]
            .iter()
            .position(|&b| b == 0)
            .map_or(bytes.len(), |offset| pos + offset);
        out.push(String::from_utf8_lossy(&bytes[pos..end]).into_owned());
        pos = end + 1;
    }
    out
}

fn dump(rust: &Configuration, c: *mut c_void, section: Option<&str>) -> Vec<(String, String)> {
    let mut buffer = vec![0i8; 8192];
    let len =
        unsafe { oracle_config_dump(c, section_ptr(section), buffer.as_mut_ptr(), buffer.len()) };
    assert!(len <= buffer.len());
    let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), len) };
    let fields = split_nul(bytes);
    let c_entries: Vec<(String, String)> = fields
        .chunks(2)
        .filter(|&chunk| chunk.len() == 2)
        .map(|chunk| (chunk[0].clone(), chunk[1].clone()))
        .collect();
    let rust_entries: Vec<(String, String)> = rust
        .enumerate(section)
        .into_iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    assert_eq!(rust_entries, c_entries, "dump {section:?}");
    c_entries
}

#[test]
fn configuration_matches_c() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let sections = [None, Some(""), Some("s0"), Some("s1"), Some("s2")];
    let mut rust = Configuration::new();
    let c = unsafe { oracle_config_new() };

    for step in 0..1500 {
        let section = sections[rng.range(sections.len())];
        let key = rng.word();
        match rng.range(5) {
            0 | 1 => {
                let value = rng.value();
                rust.set(section, &key, Some(&value));
                let value_c = cstr(&value);
                unsafe {
                    oracle_config_set(
                        c,
                        section_ptr(section),
                        cstr(&key).as_ptr(),
                        value_c.as_ptr(),
                    )
                };
            }
            2 => {
                rust.set(section, &key, None);
                unsafe {
                    oracle_config_set(
                        c,
                        section_ptr(section),
                        cstr(&key).as_ptr(),
                        std::ptr::null(),
                    )
                };
            }
            3 => {
                rust.clear_value(section, &key);
                unsafe { oracle_config_clear_value(c, section_ptr(section), cstr(&key).as_ptr()) };
            }
            _ => {
                let word = rng.word();
                assert_eq!(
                    rust.has_section(&word),
                    unsafe { oracle_config_has_section(c, cstr(&word).as_ptr()) } != 0
                );
                rust.delete_section(&word);
                unsafe { oracle_config_delete_section(c, cstr(&word).as_ptr()) };
            }
        }
        get(&rust, c, section, &key);
        if step % 64 == 0 {
            dump(&rust, c, None);
            let names = rust
                .enumerate_sections()
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>();
            let mut buffer = vec![0i8; 4096];
            let len = unsafe { oracle_config_dump_sections(c, buffer.as_mut_ptr(), buffer.len()) };
            let bytes: &[u8] = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), len) };
            let c_names = split_nul(bytes);
            assert_eq!(names, c_names);
            for name in names {
                dump(&rust, c, Some(&name));
            }
        }
    }

    // Numeric setters.
    rust.set_int(None, "i", -42);
    unsafe { oracle_config_set_int(c, std::ptr::null(), cstr("i").as_ptr(), -42) };
    get(&rust, c, None, "i");
    rust.set_uint(Some("s0"), "u", 4_000_000_000);
    unsafe { oracle_config_set_uint(c, cstr("s0").as_ptr(), cstr("u").as_ptr(), 4_000_000_000) };
    get(&rust, c, Some("s0"), "u");
    for value in [0.1f32, -1.5, 1234567.0, 0.00001, 1.0] {
        rust.set_float(None, "f", value);
        unsafe { oracle_config_set_float(c, std::ptr::null(), cstr("f").as_ptr(), value) };
        get(&rust, c, None, "f");
    }

    // Serialization must be byte-identical.
    let mut buffer = vec![0i8; 8192];
    let mut len = 0;
    let ok = unsafe { oracle_config_write(c, buffer.as_mut_ptr(), buffer.len(), &mut len) };
    assert_eq!(ok, 1);
    let c_text =
        String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast(), len) })
            .into_owned();
    assert_eq!(rust.write_string(), c_text);
    unsafe { oracle_config_free(c) };
}

#[test]
fn ini_reading_matches_c() {
    let texts = [
        "",
        "root=1\n",
        "; comment\n# other\nroot = 1\n",
        "[sec]\na=b\nc = d ; inline\n",
        "[sec]\n[a][b]\n",
        "\u{feff}root=1\n",
        "[sec]\nmulti = one\n  continued\n",
        "[sec\nbad\n",
        "justkey\n",
        "[sec]\nkey: value\n",
        "[]\nroot=1\n",
        "[sec]\nspace =   x y   \n",
    ];
    for text in texts {
        let mut rust = Configuration::new();
        let c = unsafe { oracle_config_new() };
        let text_c = CString::new(text).unwrap();
        let c_result = unsafe { oracle_config_read(c, text_c.as_ptr(), text.len()) };
        let rust_result = rust.read_str(text);
        assert_eq!(rust_result, c_result != 0, "read result for {text:?}");
        dump(&rust, c, None);
        for name in rust.enumerate_sections() {
            let name = name.to_string();
            dump(&rust, c, Some(&name));
        }
        unsafe { oracle_config_free(c) };
    }
}
