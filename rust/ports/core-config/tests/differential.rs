//! Differential tests against the C original.
//!
//! Each scenario drives the C `mCoreConfig` (through `tests/support/oracle.c`) and the Rust
//! [`CoreConfig`] with the same operations, then compares every getter, the `mCoreOptions`
//! dump, enumeration, copied values and the serialized INI document.

use core_config::{ConfigLevel, CoreConfig, CoreOptions, free_opts};
use std::ffi::{CStr, CString, c_char, c_void};
use std::fmt::Write as _;
use std::ptr;

unsafe extern "C" {
    fn oracle_config_new(port: *const c_char) -> *mut c_void;
    fn oracle_config_free(handle: *mut c_void);
    fn oracle_config_set(
        handle: *mut c_void,
        table: i32,
        use_port: i32,
        key: *const c_char,
        value: *const c_char,
    );
    fn oracle_config_set_int(
        handle: *mut c_void,
        table: i32,
        use_port: i32,
        key: *const c_char,
        value: i32,
    );
    fn oracle_config_set_uint(
        handle: *mut c_void,
        table: i32,
        use_port: i32,
        key: *const c_char,
        value: u32,
    );
    fn oracle_config_set_float(
        handle: *mut c_void,
        table: i32,
        use_port: i32,
        key: *const c_char,
        value: f32,
    );
    fn oracle_config_api_set(
        handle: *mut c_void,
        level: i32,
        key: *const c_char,
        value: *const c_char,
    );
    fn oracle_config_api_set_int(handle: *mut c_void, level: i32, key: *const c_char, value: i32);
    fn oracle_config_api_set_uint(handle: *mut c_void, level: i32, key: *const c_char, value: u32);
    fn oracle_config_api_set_float(handle: *mut c_void, level: i32, key: *const c_char, value: f32);
    fn oracle_config_get(handle: *mut c_void, key: *const c_char) -> *const c_char;
    fn oracle_config_get_bool(handle: *mut c_void, key: *const c_char, out: *mut i32) -> i32;
    fn oracle_config_get_int(handle: *mut c_void, key: *const c_char, out: *mut i32) -> i32;
    fn oracle_config_get_uint(handle: *mut c_void, key: *const c_char, out: *mut u32) -> i32;
    fn oracle_config_get_float(handle: *mut c_void, key: *const c_char, out: *mut f32) -> i32;
    fn oracle_config_copy(destination: *mut c_void, source: *mut c_void, key: *const c_char);
    fn oracle_config_table_get(
        handle: *mut c_void,
        which: i32,
        key: *const c_char,
        out: *mut c_char,
        out_size: usize,
    ) -> i32;
    fn oracle_config_load(handle: *mut c_void, data: *const c_void, size: usize) -> i32;
    fn oracle_config_save(handle: *mut c_void, out: *mut c_void, out_size: usize) -> i32;
    fn oracle_config_enumerate(
        handle: *mut c_void,
        prefix: *const c_char,
        out: *mut c_char,
        out_size: usize,
    );
    fn oracle_opts_new() -> *mut c_void;
    fn oracle_opts_free(opts: *mut c_void);
    fn oracle_config_map(handle: *mut c_void, opts: *mut c_void);
    fn oracle_opts_dump(opts: *mut c_void, out: *mut c_char, out_size: usize);
    fn oracle_config_load_defaults(handle: *mut c_void, opts: *const c_void);
    fn oracle_config_portable_ini_path(out: *mut c_char, out_size: usize);
    fn oracle_config_portable_path(out: *mut c_char, out_size: usize);
    fn oracle_config_is_portable() -> i32;
}

fn cs(value: &str) -> CString {
    CString::new(value).expect("C string")
}

struct OConfig(*mut c_void);

impl OConfig {
    fn new(port: Option<&str>) -> Self {
        let port = port.map(cs);
        let handle =
            unsafe { oracle_config_new(port.as_ref().map_or(ptr::null(), |port| port.as_ptr())) };
        assert!(!handle.is_null());
        Self(handle)
    }

    fn set(&self, table: i32, use_port: bool, key: &str, value: Option<&str>) {
        let key = cs(key);
        let value = value.map(cs);
        unsafe {
            oracle_config_set(
                self.0,
                table,
                use_port as i32,
                key.as_ptr(),
                value.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            );
        }
    }

    fn set_int(&self, table: i32, use_port: bool, key: &str, value: i32) {
        let key = cs(key);
        unsafe { oracle_config_set_int(self.0, table, use_port as i32, key.as_ptr(), value) };
    }

    fn set_uint(&self, table: i32, use_port: bool, key: &str, value: u32) {
        let key = cs(key);
        unsafe { oracle_config_set_uint(self.0, table, use_port as i32, key.as_ptr(), value) };
    }

    fn set_float(&self, table: i32, use_port: bool, key: &str, value: f32) {
        let key = cs(key);
        unsafe { oracle_config_set_float(self.0, table, use_port as i32, key.as_ptr(), value) };
    }

    fn api_set(&self, level: i32, key: &str, value: Option<&str>) {
        let key = cs(key);
        let value = value.map(cs);
        unsafe {
            oracle_config_api_set(
                self.0,
                level,
                key.as_ptr(),
                value.as_ref().map_or(ptr::null(), |value| value.as_ptr()),
            );
        }
    }

    fn get(&self, key: &str) -> Option<String> {
        let key = cs(key);
        let value = unsafe { oracle_config_get(self.0, key.as_ptr()) };
        if value.is_null() {
            None
        } else {
            Some(
                unsafe { CStr::from_ptr(value) }
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        let key = cs(key);
        let mut value = 0i32;
        let ok = unsafe { oracle_config_get_bool(self.0, key.as_ptr(), &mut value) };
        (ok != 0).then_some(value != 0)
    }

    fn get_int(&self, key: &str) -> Option<i32> {
        let key = cs(key);
        let mut value = 0i32;
        let ok = unsafe { oracle_config_get_int(self.0, key.as_ptr(), &mut value) };
        (ok != 0).then_some(value)
    }

    fn get_uint(&self, key: &str) -> Option<u32> {
        let key = cs(key);
        let mut value = 0u32;
        let ok = unsafe { oracle_config_get_uint(self.0, key.as_ptr(), &mut value) };
        (ok != 0).then_some(value)
    }

    fn get_float(&self, key: &str) -> Option<f32> {
        let key = cs(key);
        let mut value = 0.0f32;
        let ok = unsafe { oracle_config_get_float(self.0, key.as_ptr(), &mut value) };
        (ok != 0).then_some(value)
    }

    fn copy(&self, destination: &OConfig, key: &str) {
        let c_key = cs(key);
        unsafe { oracle_config_copy(destination.0, self.0, c_key.as_ptr()) };
    }

    fn table_get(&self, which: i32, key: &str) -> Option<String> {
        let key = cs(key);
        let mut buffer = [0 as c_char; 512];
        let ok = unsafe {
            oracle_config_table_get(
                self.0,
                which,
                key.as_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
            )
        };
        (ok != 0).then(|| {
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_string_lossy()
                .into_owned()
        })
    }

    fn load(&self, bytes: &[u8]) -> bool {
        unsafe { oracle_config_load(self.0, bytes.as_ptr().cast(), bytes.len()) != 0 }
    }

    fn save(&self) -> Vec<u8> {
        let mut buffer = vec![0u8; 1 << 16];
        let size = unsafe { oracle_config_save(self.0, buffer.as_mut_ptr().cast(), buffer.len()) };
        assert!(size >= 0);
        let size = size as usize;
        assert!(size <= buffer.len());
        buffer.truncate(size);
        buffer
    }

    fn enumerate(&self, prefix: Option<&str>) -> String {
        let prefix = prefix.map(cs);
        let mut buffer = [0 as c_char; 1 << 16];
        unsafe {
            oracle_config_enumerate(
                self.0,
                prefix
                    .as_ref()
                    .map_or(ptr::null(), |prefix| prefix.as_ptr()),
                buffer.as_mut_ptr(),
                buffer.len(),
            );
            CStr::from_ptr(buffer.as_ptr())
                .to_string_lossy()
                .into_owned()
        }
    }
}

impl Drop for OConfig {
    fn drop(&mut self) {
        unsafe { oracle_config_free(self.0) };
    }
}

enum SetOp<'a> {
    String(Option<&'a str>),
    Int(i32),
    Uint(u32),
    Float(f32),
}

fn rust_set(config: &mut CoreConfig, table: i32, use_port: bool, key: &str, op: SetOp<'_>) {
    let section = if use_port {
        config.port().map(str::to_owned)
    } else {
        None
    };
    let section = section.as_deref();
    let table = match table {
        1 => config.defaults_mut(),
        2 => config.overrides_table_mut(),
        _ => config.input(),
    };
    match op {
        SetOp::String(value) => table.set(section, key, value),
        SetOp::Int(value) => table.set_int(section, key, value),
        SetOp::Uint(value) => table.set_uint(section, key, value),
        SetOp::Float(value) => table.set_float(section, key, value),
    }
}

fn oracle_set(config: &OConfig, table: i32, use_port: bool, key: &str, op: &SetOp<'_>) {
    match op {
        SetOp::String(value) => config.set(table, use_port, key, *value),
        SetOp::Int(value) => config.set_int(table, use_port, key, *value),
        SetOp::Uint(value) => config.set_uint(table, use_port, key, *value),
        SetOp::Float(value) => config.set_float(table, use_port, key, *value),
    }
}

fn dump_hex(out: &mut String, label: &str, value: &Option<String>) {
    out.push_str(label);
    out.push('=');
    match value {
        None => out.push('-'),
        Some(value) => {
            for byte in value.as_bytes() {
                write!(out, "{byte:02x}").unwrap();
            }
        }
    }
    out.push('\n');
}

fn dump_options(options: &CoreOptions) -> String {
    let mut out = String::new();
    dump_hex(&mut out, "bios", &options.bios);
    writeln!(out, "skipBios={}", options.skip_bios as i32).unwrap();
    writeln!(out, "useBios={}", options.use_bios as i32).unwrap();
    writeln!(out, "logLevel={}", options.log_level).unwrap();
    writeln!(out, "frameskip={}", options.frameskip).unwrap();
    writeln!(out, "rewindEnable={}", options.rewind_enable as i32).unwrap();
    writeln!(
        out,
        "rewindBufferCapacity={}",
        options.rewind_buffer_capacity
    )
    .unwrap();
    writeln!(
        out,
        "rewindBufferInterval={}",
        options.rewind_buffer_interval
    )
    .unwrap();
    writeln!(out, "fpsTarget={:08x}", options.fps_target.to_bits()).unwrap();
    writeln!(out, "audioBuffers={}", options.audio_buffers).unwrap();
    writeln!(out, "sampleRate={}", options.sample_rate).unwrap();
    writeln!(out, "fullscreen={}", options.fullscreen).unwrap();
    writeln!(out, "width={}", options.width).unwrap();
    writeln!(out, "height={}", options.height).unwrap();
    writeln!(out, "lockAspectRatio={}", options.lock_aspect_ratio as i32).unwrap();
    writeln!(
        out,
        "lockIntegerScaling={}",
        options.lock_integer_scaling as i32
    )
    .unwrap();
    writeln!(
        out,
        "interframeBlending={}",
        options.interframe_blending as i32
    )
    .unwrap();
    writeln!(out, "resampleVideo={}", options.resample_video as i32).unwrap();
    writeln!(
        out,
        "suspendScreensaver={}",
        options.suspend_screensaver as i32
    )
    .unwrap();
    dump_hex(&mut out, "shader", &options.shader);
    dump_hex(&mut out, "savegamePath", &options.savegame_path);
    dump_hex(&mut out, "savestatePath", &options.savestate_path);
    dump_hex(&mut out, "screenshotPath", &options.screenshot_path);
    dump_hex(&mut out, "patchPath", &options.patch_path);
    dump_hex(&mut out, "cheatsPath", &options.cheats_path);
    writeln!(out, "volume={}", options.volume).unwrap();
    writeln!(out, "mute={}", options.mute as i32).unwrap();
    writeln!(out, "videoSync={}", options.video_sync as i32).unwrap();
    writeln!(out, "audioSync={}", options.audio_sync as i32).unwrap();
    out
}

fn oracle_dump(config: &OConfig) -> String {
    unsafe {
        let options = oracle_opts_new();
        assert!(!options.is_null());
        oracle_config_map(config.0, options);
        let mut buffer = [0 as c_char; 1 << 16];
        oracle_opts_dump(options, buffer.as_mut_ptr(), buffer.len());
        let dump = CStr::from_ptr(buffer.as_ptr())
            .to_string_lossy()
            .into_owned();
        oracle_opts_free(options);
        dump
    }
}

fn rust_map_dump(config: &CoreConfig) -> String {
    let mut options = CoreOptions::default();
    config.map(&mut options);
    dump_options(&options)
}

fn compare_all(config: &OConfig, rust: &CoreConfig, keys: &[String], context: &str) {
    for key in keys {
        assert_eq!(
            config.get(key),
            rust.get_value(key).map(str::to_owned),
            "{context}: string value of {key:?}"
        );
        assert_eq!(
            config.get_bool(key),
            rust.get_bool_value(key),
            "{context}: bool value of {key:?}"
        );
        assert_eq!(
            config.get_int(key),
            rust.get_int_value(key),
            "{context}: int value of {key:?}"
        );
        assert_eq!(
            config.get_uint(key),
            rust.get_uint_value(key),
            "{context}: uint value of {key:?}"
        );
        assert_eq!(
            config.get_float(key).map(f32::to_bits),
            rust.get_float_value(key).map(f32::to_bits),
            "{context}: float value of {key:?}"
        );
    }
    assert_eq!(
        oracle_dump(config),
        rust_map_dump(rust),
        "{context}: options"
    );
    assert_eq!(
        config.save(),
        rust.save_bytes(),
        "{context}: serialized INI"
    );
}

fn rust_enumerate(config: &CoreConfig, prefix: Option<&str>) -> String {
    let mut out = String::new();
    config.enumerate(prefix, &mut |key, value, level| {
        let level = match level {
            ConfigLevel::Default => 0,
            ConfigLevel::Custom => 1,
            ConfigLevel::Override => 2,
        };
        writeln!(out, "{level}\t{key}\t{value}").unwrap();
    });
    out
}

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1))
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() >> 33) as usize % bound
    }

    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
}

fn token(rng: &mut Rng) -> String {
    const CHARSET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_-.";
    let length = 1 + rng.below(10);
    let mut out = String::with_capacity(length);
    for _ in 0..length {
        out.push(CHARSET[rng.below(CHARSET.len())] as char);
    }
    out
}

fn random_float(rng: &mut Rng) -> f32 {
    match rng.below(5) {
        0 => 0.0,
        1 => -0.0,
        2 => (rng.next() as i32 as f32) / 8.0,
        3 => (rng.below(10_000_000) as f32) / 1024.0,
        _ => (rng.below(2_000_000) as f32) / 4.0 - 250_000.0,
    }
}

fn key_names() -> Vec<String> {
    let mut keys: Vec<String> = [
        "bios",
        "skipBios",
        "useBios",
        "logLevel",
        "frameskip",
        "rewindEnable",
        "rewindBufferCapacity",
        "rewindBufferInterval",
        "fpsTarget",
        "audioBuffers",
        "sampleRate",
        "fullscreen",
        "width",
        "height",
        "lockAspectRatio",
        "lockIntegerScaling",
        "interframeBlending",
        "resampleVideo",
        "suspendScreensaver",
        "shader",
        "savegamePath",
        "savestatePath",
        "screenshotPath",
        "patchPath",
        "cheatsPath",
        "volume",
        "mute",
        "videoSync",
        "audioSync",
        "customA",
        "customB",
        "customC",
    ]
    .iter()
    .map(|key| key.to_string())
    .collect();
    // More than 32 keys forces the hash tables through their rebalance path.
    for index in 0..12 {
        keys.push(format!("dyn{index}"));
    }
    keys
}

fn edge_values() -> Vec<String> {
    [
        "",
        " ",
        "   ",
        " 5",
        "+5",
        "-5",
        "0",
        "007",
        "0x10",
        "0X10",
        "-0x10",
        "+0x10",
        "0x",
        "0xg",
        "0xFFFFFFFF",
        "2147483647",
        "2147483648",
        "2147483649",
        "-2147483648",
        "-2147483649",
        "99999999999999999999",
        "4294967295",
        "4294967296",
        "-1",
        "3.5",
        "-2.25",
        "1e3",
        "1E-3",
        ".5",
        "5.",
        "-.5",
        "5.e3",
        "0.00001",
        "1234567",
        "inf",
        "-inf",
        "infinity",
        "1.5abc",
        "abc",
        "true",
        "false",
        "42 ",
        "9223372036854775807",
    ]
    .iter()
    .map(|value| value.to_string())
    .collect()
}

#[test]
fn random_sets_match_oracle() {
    let keys = key_names();
    let values = edge_values();
    for seed in 0..6u64 {
        let port = match seed % 3 {
            0 => None,
            1 => Some("testport"),
            _ => Some(""),
        };
        let oracle = OConfig::new(port);
        let mut rust = CoreConfig::new(port);
        let mut rng = Rng::new(seed + 1);
        for step in 0..250 {
            let table = rng.below(3) as i32;
            let use_port = rng.bool();
            let key = &keys[rng.below(keys.len())];
            let generated = token(&mut rng);
            let op = match rng.below(6) {
                0 => SetOp::String(None),
                1 => SetOp::String(Some(&values[rng.below(values.len())])),
                2 => SetOp::String(Some(generated.as_str())),
                3 => SetOp::Int(rng.next() as i32),
                4 => SetOp::Uint(rng.next() as u32),
                _ => SetOp::Float(random_float(&mut rng)),
            };
            oracle_set(&oracle, table, use_port, key, &op);
            rust_set(&mut rust, table, use_port, key, op);
            let context = format!("seed {seed} step {step}");
            compare_all(&oracle, &rust, &keys, &context);
        }
        let context = format!("seed {seed} final");
        compare_all(&oracle, &rust, &keys, &context);

        // Save and reload both implementations, then compare again.
        let bytes = rust.save_bytes();
        assert_eq!(bytes, oracle.save(), "{context}: saved document");
        let reloaded_oracle = OConfig::new(port);
        assert!(reloaded_oracle.load(&bytes), "{context}: oracle reload");
        let mut reloaded_rust = CoreConfig::new(port);
        assert!(reloaded_rust.load_bytes(&bytes), "{context}: rust reload");
        compare_all(&reloaded_oracle, &reloaded_rust, &keys, &context);
    }
}

#[test]
fn numeric_edge_cases_match_oracle() {
    let values = edge_values();
    for port in [None, Some("edge")] {
        let oracle = OConfig::new(port);
        let mut rust = CoreConfig::new(port);
        for (index, value) in values.iter().enumerate() {
            let key = format!("edge{index}");
            oracle.set(0, false, &key, Some(value));
            rust.input().set(None, &key, Some(value));
        }
        compare_all(
            &oracle,
            &rust,
            &(0..values.len())
                .map(|i| format!("edge{i}"))
                .collect::<Vec<_>>(),
            "edges",
        );

        // Exercise the formatters used by the Set*Value entry points.
        let mut rng = Rng::new(99);
        for index in 0..40 {
            let key = format!("fmt{index}");
            let int = rng.next() as i32;
            let uint = rng.next() as u32;
            let float = random_float(&mut rng);
            unsafe {
                oracle_config_api_set_int(oracle.0, 0, cs(&key).as_ptr(), int);
                oracle_config_api_set_uint(oracle.0, 0, cs(&key).as_ptr(), uint);
                oracle_config_api_set_float(oracle.0, 0, cs(&key).as_ptr(), float);
            }
            rust.set_int_value(&key, int);
            rust.set_uint_value(&key, uint);
            rust.set_float_value(&key, float);
        }
        let fmt_keys: Vec<String> = (0..40).map(|index| format!("fmt{index}")).collect();
        compare_all(&oracle, &rust, &fmt_keys, "formatters");

        // The final value of each key above is the float; compare its stored text too.
        for key in &fmt_keys {
            assert_eq!(
                oracle.get(key),
                rust.get_value(key).map(str::to_owned),
                "stored formatter text for {key}"
            );
        }
    }
}

#[test]
fn ini_load_save_round_trip() {
    let keys = key_names();
    for seed in 0..5u64 {
        let mut rng = Rng::new(seed + 100);
        let mut text = String::new();
        text.push_str("; leading comment\n# another comment\n");
        text.push_str("rootKey=rootValue\n");
        text.push_str("empty=\n");
        text.push_str("spaces  =   padded value   \n");
        text.push_str("inline=value ; trailing comment\n");
        text.push_str("colon:value\n");
        text.push_str("continued=first\n\tsecond\n");
        for port in ["testport", "other"] {
            writeln!(text, "[ports.{port}]").unwrap();
            for _ in 0..8 {
                writeln!(text, "{}={}", token(&mut rng), token(&mut rng)).unwrap();
            }
        }
        text.push_str("[unrelated]\nx=1\n");
        text.push_str("tail=last\n");

        let bytes = text.as_bytes();
        let oracle = OConfig::new(Some("testport"));
        assert!(oracle.load(bytes), "oracle accepted INI");
        let mut rust = CoreConfig::new(Some("testport"));
        assert!(rust.load_bytes(bytes), "rust accepted INI");
        compare_all(&oracle, &rust, &keys, "loaded INI");
        assert_eq!(oracle.get("rootKey").as_deref(), Some("rootValue"));
        assert_eq!(oracle.get("colon").as_deref(), Some("value"));
        assert_eq!(oracle.get("inline").as_deref(), Some("value"));
        assert_eq!(oracle.get("continued").as_deref(), Some("second"));
        assert_eq!(oracle.get("empty").as_deref(), Some(""));

        // A parse error clears the tables and reports failure on both sides.
        let broken = b"valid=1\noops\nanother=2\n";
        let broken_oracle = OConfig::new(Some("testport"));
        let mut broken_rust = CoreConfig::new(Some("testport"));
        assert_eq!(broken_oracle.load(broken), broken_rust.load_bytes(broken));
        assert!(!broken_oracle.load(broken));
        compare_all(&broken_oracle, &broken_rust, &keys, "broken INI");
    }
}

#[test]
fn option_mapping_covers_every_field() {
    let keys = key_names();
    for seed in 0..8u64 {
        let port = if seed % 2 == 0 { None } else { Some("opt") };
        let oracle = OConfig::new(port);
        let mut rust = CoreConfig::new(port);
        let mut rng = Rng::new(seed + 200);
        let edges = edge_values();
        for key in keys.iter().take(29) {
            // Vary the representation so every conversion path is hit at least once.
            let generated = token(&mut rng);
            let op = match rng.below(5) {
                0 => SetOp::String(Some(&edges[rng.below(edges.len())])),
                1 => SetOp::String(Some(generated.as_str())),
                2 => SetOp::Int(rng.next() as i32),
                3 => SetOp::Uint(rng.next() as u32),
                _ => SetOp::Float(random_float(&mut rng)),
            };
            let table = rng.below(3) as i32;
            let use_port = rng.bool();
            oracle_set(&oracle, table, use_port, key, &op);
            rust_set(&mut rust, table, use_port, key, op);
        }
        assert_eq!(
            oracle_dump(&oracle),
            rust_map_dump(&rust),
            "seed {seed}: mapped options"
        );

        // Mapping is additive: unresolved keys keep whatever the options already held.
        let mut rust_options = CoreOptions::default();
        rust.map(&mut rust_options);
        let first = dump_options(&rust_options);

        let sparse = OConfig::new(port);
        let mut sparse_rust = CoreConfig::new(port);
        sparse.set(2, true, "volume", Some("7"));
        sparse_rust.set_override_int_value("volume", 7);
        let mut chained = rust_options.clone();
        sparse_rust.map(&mut chained);
        assert_ne!(first, dump_options(&chained));
        assert_eq!(chained.volume, 7);

        // The same chained mapping through the C implementation.
        unsafe {
            let options = oracle_opts_new();
            oracle_config_map(oracle.0, options);
            oracle_config_map(sparse.0, options);
            let mut buffer = [0 as c_char; 1 << 16];
            oracle_opts_dump(options, buffer.as_mut_ptr(), buffer.len());
            let expected = CStr::from_ptr(buffer.as_ptr())
                .to_string_lossy()
                .into_owned();
            oracle_opts_free(options);
            assert_eq!(expected, dump_options(&chained), "chained mapping");
        }
        free_opts(&mut chained);
    }
}

#[repr(C)]
struct COptions {
    bios: *mut c_char,
    skip_bios: bool,
    use_bios: bool,
    log_level: i32,
    frameskip: i32,
    rewind_enable: bool,
    rewind_buffer_capacity: i32,
    rewind_buffer_interval: i32,
    fps_target: f32,
    audio_buffers: usize,
    sample_rate: u32,
    fullscreen: i32,
    width: i32,
    height: i32,
    lock_aspect_ratio: bool,
    lock_integer_scaling: bool,
    interframe_blending: bool,
    resample_video: bool,
    suspend_screensaver: bool,
    shader: *mut c_char,
    savegame_path: *mut c_char,
    savestate_path: *mut c_char,
    screenshot_path: *mut c_char,
    patch_path: *mut c_char,
    cheats_path: *mut c_char,
    volume: i32,
    mute: bool,
    video_sync: bool,
    audio_sync: bool,
}

fn c_pointer(value: &Option<String>, keep_alive: &mut Vec<CString>) -> *mut c_char {
    match value {
        None => ptr::null_mut(),
        Some(value) => {
            let value = CString::new(value.as_str()).expect("option string");
            let pointer = value.as_ptr() as *mut c_char;
            keep_alive.push(value);
            pointer
        }
    }
}

#[test]
fn load_defaults_matches_oracle() {
    let mut rng = Rng::new(4242);
    for port in [None, Some("defaults")] {
        for _ in 0..6 {
            let options = CoreOptions {
                bios: Some(token(&mut rng)),
                skip_bios: rng.bool(),
                use_bios: rng.bool(),
                log_level: rng.next() as i32,
                frameskip: rng.next() as i32,
                rewind_enable: rng.bool(),
                rewind_buffer_capacity: rng.next() as i32,
                rewind_buffer_interval: rng.next() as i32,
                fps_target: random_float(&mut rng),
                audio_buffers: rng.next() as usize,
                sample_rate: rng.next() as u32,
                fullscreen: rng.next() as i32,
                width: rng.next() as i32,
                height: rng.next() as i32,
                lock_aspect_ratio: rng.bool(),
                lock_integer_scaling: rng.bool(),
                interframe_blending: rng.bool(),
                resample_video: rng.bool(),
                suspend_screensaver: rng.bool(),
                shader: Some(token(&mut rng)),
                savegame_path: Some(token(&mut rng)),
                savestate_path: Some(token(&mut rng)),
                screenshot_path: Some(token(&mut rng)),
                patch_path: Some(token(&mut rng)),
                cheats_path: Some(token(&mut rng)),
                volume: rng.next() as i32,
                mute: rng.bool(),
                video_sync: rng.bool(),
                audio_sync: rng.bool(),
            };

            let mut keep_alive = Vec::new();
            let c_options = COptions {
                bios: c_pointer(&options.bios, &mut keep_alive),
                skip_bios: options.skip_bios,
                use_bios: options.use_bios,
                log_level: options.log_level,
                frameskip: options.frameskip,
                rewind_enable: options.rewind_enable,
                rewind_buffer_capacity: options.rewind_buffer_capacity,
                rewind_buffer_interval: options.rewind_buffer_interval,
                fps_target: options.fps_target,
                audio_buffers: options.audio_buffers,
                sample_rate: options.sample_rate,
                fullscreen: options.fullscreen,
                width: options.width,
                height: options.height,
                lock_aspect_ratio: options.lock_aspect_ratio,
                lock_integer_scaling: options.lock_integer_scaling,
                interframe_blending: options.interframe_blending,
                resample_video: options.resample_video,
                suspend_screensaver: options.suspend_screensaver,
                shader: c_pointer(&options.shader, &mut keep_alive),
                savegame_path: c_pointer(&options.savegame_path, &mut keep_alive),
                savestate_path: c_pointer(&options.savestate_path, &mut keep_alive),
                screenshot_path: c_pointer(&options.screenshot_path, &mut keep_alive),
                patch_path: c_pointer(&options.patch_path, &mut keep_alive),
                cheats_path: c_pointer(&options.cheats_path, &mut keep_alive),
                volume: options.volume,
                mute: options.mute,
                video_sync: options.video_sync,
                audio_sync: options.audio_sync,
            };

            let oracle = OConfig::new(port);
            unsafe {
                oracle_config_load_defaults(oracle.0, (&raw const c_options).cast());
            }
            let mut rust = CoreConfig::new(port);
            rust.load_defaults(&options);
            assert_eq!(oracle.save(), rust.save_bytes(), "defaults document");
            assert_eq!(
                oracle_dump(&oracle),
                rust_map_dump(&rust),
                "mapped defaults"
            );
            let keys = key_names();
            compare_all(&oracle, &rust, &keys, "load defaults");
        }
    }
}

#[test]
fn copy_value_matches_oracle() {
    let mut rng = Rng::new(777);
    let keys = key_names();
    for _ in 0..10 {
        let source_port = Some(token(&mut rng));
        let destination_port = Some(token(&mut rng));
        let source = OConfig::new(source_port.as_deref());
        let destination = OConfig::new(destination_port.as_deref());
        let mut rust_source = CoreConfig::new(source_port.as_deref());
        let mut rust_destination = CoreConfig::new(destination_port.as_deref());

        for key in &keys {
            if rng.bool() {
                let value = token(&mut rng);
                let table = rng.below(3) as i32;
                let use_port = rng.bool();
                source.set(table, use_port, key, Some(&value));
                rust_set(
                    &mut rust_source,
                    table,
                    use_port,
                    key,
                    SetOp::String(Some(&value)),
                );
            }
        }
        compare_all(&source, &rust_source, &keys, "copy source");
        for key in &keys {
            source.copy(&destination, key);
            rust_destination.copy_value(&rust_source, key);
        }
        compare_all(&destination, &rust_destination, &keys, "copied values");

        // Copying a missing key leaves the destination untouched.
        let missing = "definitely.missing";
        source.copy(&destination, missing);
        rust_destination.copy_value(&rust_source, missing);
        assert_eq!(destination.get(missing), None);
        assert_eq!(rust_destination.get_value(missing), None);
    }
}

#[test]
fn enumerate_matches_oracle() {
    let keys = key_names();
    let mut rng = Rng::new(2024);
    for port in [None, Some("enum")] {
        let oracle = OConfig::new(port);
        let mut rust = CoreConfig::new(port);
        for key in keys.iter().take(24) {
            let value = token(&mut rng);
            let table = rng.below(3) as i32;
            let use_port = rng.bool();
            oracle.set(table, use_port, key, Some(&value));
            rust_set(&mut rust, table, use_port, key, SetOp::String(Some(&value)));
        }
        for prefix in [
            None,
            Some(""),
            Some("bio"),
            Some("frame"),
            Some("zz"),
            Some("dyn"),
        ] {
            assert_eq!(
                oracle.enumerate(prefix),
                rust_enumerate(&rust, prefix),
                "prefix {prefix:?}"
            );
        }
    }
}

#[test]
fn table_accessors_match_oracle() {
    let mut rng = Rng::new(31);
    for port in [None, Some("tables")] {
        let oracle = OConfig::new(port);
        let mut rust = CoreConfig::new(port);
        for level in 0..3 {
            let key = format!("access{level}");
            let value = token(&mut rng);
            oracle.api_set(level, &key, Some(&value));
            match level {
                1 => rust.set_default_value(&key, Some(&value)),
                2 => rust.set_override_value(&key, Some(&value)),
                _ => rust.set_value(&key, Some(&value)),
            }
        }
        for key in ["access0", "access1", "access2"] {
            for which in 0..3 {
                let expected = oracle.table_get(which, key);
                let actual = match which {
                    1 => rust.overrides().get(None, key).map(str::to_owned),
                    2 => rust.overrides_const().get(None, key).map(str::to_owned),
                    _ => rust.input().get(None, key).map(str::to_owned),
                };
                assert_eq!(expected, actual, "{key} through accessor {which}");
            }
        }
        // The C accessors all return the custom table; overrides only resolve through
        // mCoreConfigGet*Value. This is observable for keys that disagree.
        let key = "quirk";
        oracle.api_set(2, key, Some("override"));
        rust.set_override_value(key, Some("override"));
        assert_eq!(oracle.get(key).as_deref(), Some("override"));
        assert_eq!(rust.get_value(key), Some("override"));
        assert_eq!(oracle.table_get(0, key), None);
        assert_eq!(rust.input().get(None, key), None);
    }
}

#[test]
fn vfile_load_save_matches_oracle() {
    use mgba_util::vfs::MemoryFile;

    let document = b"; VFile round trip\nroot=1\n[ports.vfile]\nbios=test.bin\nlogLevel=3\n";
    let oracle = OConfig::new(Some("vfile"));
    assert!(oracle.load(document));

    let mut file = MemoryFile::from_bytes(document);
    let mut rust = CoreConfig::new(Some("vfile"));
    assert!(rust.load_vfile(&mut file));
    assert_eq!(rust.get_value("bios"), Some("test.bin"));
    assert_eq!(rust.get_int_value("logLevel"), Some(3));

    let mut saved = MemoryFile::new();
    assert!(rust.save_vfile(&mut saved));
    assert_eq!(saved.as_slice(), oracle.save());
}

#[test]
fn directory_mapping_matches_oracle() {
    let read = |f: unsafe extern "C" fn(*mut c_char, usize)| -> String {
        let mut buffer = [0 as c_char; 1024];
        unsafe { f(buffer.as_mut_ptr(), buffer.len()) };
        unsafe { CStr::from_ptr(buffer.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    let ini_path = read(oracle_config_portable_ini_path);
    assert_eq!(
        core_config::portable_ini_path().unwrap_or_default(),
        ini_path
    );
    let portable_path = read(oracle_config_portable_path);
    assert_eq!(
        core_config::portable_path().unwrap_or_default(),
        portable_path
    );
    assert_eq!(core_config::is_portable(), unsafe {
        oracle_config_is_portable() != 0
    });
}
