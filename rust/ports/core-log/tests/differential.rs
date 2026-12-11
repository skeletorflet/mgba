//! Differential tests against the C original linked as an oracle.
//!
//! The C registry and logger contexts are process-wide, so every test holds a global lock
//! to keep the category sequence deterministic. Tests only use levels below
//! [`MAX_CATEGORY`](core_log::MAX_CATEGORY).

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use core_log::{
    LogConfig, LogFilter, LogLevel, LogSink, MemoryConfig, STATUS, StandardLogger, category_by_id,
    category_id, category_name, context_is_set, generate_category, log, log_explicit,
    set_default_logger, set_thread_logger, thread_logger_is_set,
};

unsafe extern "C" {
    fn oracle_log_generate_category(name: *const c_char, id: *const c_char) -> c_int;
    fn oracle_log_category_name(category: c_int) -> *const c_char;
    fn oracle_log_category_id(category: c_int) -> *const c_char;
    fn oracle_log_category_by_id(id: *const c_char) -> c_int;

    fn oracle_log_set_default(handle: *mut c_void);
    fn oracle_log_clear_default();
    fn oracle_log_set_thread(handle: *mut c_void);
    fn oracle_log_clear_thread();
    fn oracle_log_thread_logger_set() -> c_int;
    fn oracle_log_context_set() -> c_int;

    fn oracle_log_text(category: c_int, level: c_int, text: *const c_char);
    fn oracle_log_int(category: c_int, level: c_int, value: c_int);
    fn oracle_log_int_text(category: c_int, level: c_int, value: c_int, text: *const c_char);
    fn oracle_log_explicit_text(
        handle: *mut c_void,
        category: c_int,
        level: c_int,
        text: *const c_char,
    );
    fn oracle_log_explicit_int(handle: *mut c_void, category: c_int, level: c_int, value: c_int);

    fn oracle_filter_new() -> *mut c_void;
    fn oracle_filter_free(handle: *mut c_void);
    fn oracle_filter_default_levels(handle: *const c_void) -> c_int;
    fn oracle_filter_set_default_levels(handle: *mut c_void, levels: c_int);
    fn oracle_filter_set(handle: *mut c_void, category: *const c_char, levels: c_int);
    fn oracle_filter_reset(handle: *mut c_void, category: *const c_char);
    fn oracle_filter_levels(handle: *const c_void, category: c_int) -> c_int;
    fn oracle_filter_test(handle: *const c_void, category: c_int, level: c_int) -> c_int;
    fn oracle_filter_load(handle: *mut c_void, config: *const c_void);
    fn oracle_filter_save(handle: *const c_void, config: *mut c_void);

    fn oracle_config_new() -> *mut c_void;
    fn oracle_config_free(handle: *mut c_void);
    fn oracle_config_set(handle: *mut c_void, key: *const c_char, value: *const c_char);
    fn oracle_config_set_default(handle: *mut c_void, key: *const c_char, value: *const c_char);
    fn oracle_config_set_override(handle: *mut c_void, key: *const c_char, value: *const c_char);
    fn oracle_config_get(handle: *const c_void, key: *const c_char) -> *const c_char;

    fn oracle_stdlog_new() -> *mut c_void;
    fn oracle_stdlog_free(handle: *mut c_void);
    fn oracle_stdlog_configure(handle: *mut c_void, config: *const c_void);
    fn oracle_stdlog_filter(handle: *mut c_void) -> *mut c_void;
    fn oracle_stdlog_log_to_stdout(handle: *const c_void) -> c_int;
    fn oracle_stdlog_bytes(handle: *const c_void, size: *mut usize) -> *const c_void;
    fn oracle_stdlog_clear(handle: *mut c_void);
}

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

const LEVELS: [(LogLevel, c_int); 7] = [
    (LogLevel::FATAL, 0x01),
    (LogLevel::ERROR, 0x02),
    (LogLevel::WARN, 0x04),
    (LogLevel::INFO, 0x08),
    (LogLevel::DEBUG, 0x10),
    (LogLevel::STUB, 0x20),
    (LogLevel::GAME_ERROR, 0x40),
];

fn oracle_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
    }
}

fn c_filter_levels(filter: *const c_void, category: i32) -> i32 {
    unsafe { oracle_filter_levels(filter, category) }
}

fn c_filter_test(filter: *const c_void, category: i32, bits: i32) -> bool {
    unsafe { oracle_filter_test(filter, category, bits) != 0 }
}

fn c_filter_set(filter: *mut c_void, category: &str, levels: i32) {
    let category = CString::new(category).expect("category id");
    unsafe { oracle_filter_set(filter, category.as_ptr(), levels) };
}

fn c_filter_reset(filter: *mut c_void, category: &str) {
    let category = CString::new(category).expect("category id");
    unsafe { oracle_filter_reset(filter, category.as_ptr()) };
}

fn c_config_set(config: *mut c_void, key: &str, value: &str) {
    let key = CString::new(key).expect("config key");
    let value = CString::new(value).expect("config value");
    unsafe { oracle_config_set(config, key.as_ptr(), value.as_ptr()) };
}

fn c_config_set_default(config: *mut c_void, key: &str, value: &str) {
    let key = CString::new(key).expect("config key");
    let value = CString::new(value).expect("config value");
    unsafe { oracle_config_set_default(config, key.as_ptr(), value.as_ptr()) };
}

fn c_config_set_override(config: *mut c_void, key: &str, value: &str) {
    let key = CString::new(key).expect("config key");
    let value = CString::new(value).expect("config value");
    unsafe { oracle_config_set_override(config, key.as_ptr(), value.as_ptr()) };
}

fn c_config_get(config: *const c_void, key: &str) -> Option<String> {
    let key = CString::new(key).expect("config key");
    oracle_string(unsafe { oracle_config_get(config, key.as_ptr()) })
}

fn c_bytes(handle: *mut c_void) -> Vec<u8> {
    let mut size = 0usize;
    unsafe {
        let pointer = oracle_stdlog_bytes(handle, &mut size);
        if pointer.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(pointer.cast::<u8>(), size).to_vec()
        }
    }
}

fn sink_bytes(sink: &Arc<Mutex<Vec<u8>>>) -> Vec<u8> {
    sink.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Logger that appends to a shared buffer, usable from the default logger.
#[derive(Clone)]
struct SharedSink(Arc<Mutex<Vec<u8>>>);

impl LogSink for SharedSink {
    fn write(&mut self, buffer: &[u8]) -> usize {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buffer);
        buffer.len()
    }
}

fn c_stdlog(default_levels: i32, overrides: &[(i32, i32)]) -> *mut c_void {
    let logger = unsafe { oracle_stdlog_new() };
    unsafe { oracle_stdlog_clear(logger) };
    let filter = unsafe { oracle_stdlog_filter(logger) };
    unsafe { oracle_filter_set_default_levels(filter, default_levels) };
    for &(category, levels) in overrides {
        let id = category_id(category).expect("registered category");
        c_filter_set(filter, &id, levels);
    }
    logger
}

fn r_stdlog(
    sink: &Arc<Mutex<Vec<u8>>>,
    default_levels: i32,
    overrides: &[(i32, i32)],
) -> StandardLogger {
    let mut logger = StandardLogger::new();
    logger.filter.set_default_levels(default_levels);
    for &(category, levels) in overrides {
        let id = category_id(category).expect("registered category");
        logger.filter.set(&id, levels);
    }
    logger.log_file = Some(Box::new(SharedSink(sink.clone())));
    logger
}

/// An installed logger pair: the C oracle logger and the Rust [`StandardLogger`].
struct Harness {
    c_logger: *mut c_void,
    sink: Arc<Mutex<Vec<u8>>>,
    thread: bool,
}

impl Harness {
    fn new(default_levels: i32, overrides: &[(i32, i32)], thread: bool) -> Self {
        let sink = Arc::new(Mutex::new(Vec::new()));
        let c_logger = c_stdlog(default_levels, overrides);
        let rust_logger = r_stdlog(&sink, default_levels, overrides);
        if thread {
            unsafe { oracle_log_set_thread(c_logger) };
            set_thread_logger(Some(Box::new(rust_logger)));
        } else {
            unsafe { oracle_log_set_default(c_logger) };
            set_default_logger(Some(Box::new(rust_logger)));
        }
        Self {
            c_logger,
            sink,
            thread,
        }
    }

    fn text(&self, category: i32, level: LogLevel, bits: c_int, text: &str) {
        let c_text = CString::new(text).expect("log text");
        unsafe { oracle_log_text(category, bits, c_text.as_ptr()) };
        log(category, level, format_args!("{text}"));
    }

    fn int(&self, category: i32, level: LogLevel, bits: c_int, value: c_int) {
        unsafe { oracle_log_int(category, bits, value) };
        log(category, level, format_args!("{value}"));
    }

    fn int_text(&self, category: i32, level: LogLevel, bits: c_int, value: c_int, text: &str) {
        let c_text = CString::new(text).expect("log text");
        unsafe { oracle_log_int_text(category, bits, value, c_text.as_ptr()) };
        log(category, level, format_args!("{value}|{text}"));
    }

    fn assert_equal(&self, context: &str) {
        assert_eq!(c_bytes(self.c_logger), sink_bytes(&self.sink), "{context}");
    }

    fn clear_thread(&self) {
        unsafe { oracle_log_clear_thread() };
        set_thread_logger(None);
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if self.thread {
            unsafe { oracle_log_clear_thread() };
            set_thread_logger(None);
        } else {
            unsafe { oracle_log_clear_default() };
            set_default_logger(None);
        }
        unsafe { oracle_stdlog_free(self.c_logger) };
    }
}

fn assert_filter_matches(rust: &LogFilter, c_filter: *mut c_void, categories: &[i32], context: &str) {
    assert_eq!(
        rust.default_levels(),
        unsafe { oracle_filter_default_levels(c_filter) },
        "{context}: default levels"
    );
    for &category in categories {
        assert_eq!(
            rust.levels(category),
            c_filter_levels(c_filter, category),
            "{context}: levels of category {category}"
        );
        for (level, bits) in LEVELS {
            assert_eq!(
                rust.test(category, level),
                c_filter_test(c_filter, category, bits),
                "{context}: test of category {category} at {bits:#x}"
            );
        }
    }
}

#[test]
fn status_category_matches() {
    let _guard = lock();
    assert_eq!(category_name(STATUS).as_deref(), Some("Status"));
    assert_eq!(category_id(STATUS).as_deref(), Some("core.status"));
    assert_eq!(
        oracle_string(unsafe { oracle_log_category_name(STATUS) }).as_deref(),
        Some("Status")
    );
    assert_eq!(
        oracle_string(unsafe { oracle_log_category_id(STATUS) }).as_deref(),
        Some("core.status")
    );

    let by_id = category_by_id("core.status");
    assert_eq!(by_id, unsafe { oracle_log_category_by_id(c"core.status".as_ptr()) });
    assert_eq!(by_id, STATUS);

    assert_eq!(
        category_by_id("missing.category"),
        unsafe { oracle_log_category_by_id(c"missing.category".as_ptr()) }
    );
    assert_eq!(category_by_id("missing.category"), -1);
}

#[test]
fn category_registry_matches() {
    let _guard = lock();
    let generated = [
        generate_category("Alpha", "test.alpha"),
        generate_category("Beta", "test.beta"),
        generate_category("Gamma", "test.gamma"),
    ];
    let oracle_generated = unsafe {
        [
            oracle_log_generate_category(c"Alpha".as_ptr(), c"test.alpha".as_ptr()),
            oracle_log_generate_category(c"Beta".as_ptr(), c"test.beta".as_ptr()),
            oracle_log_generate_category(c"Gamma".as_ptr(), c"test.gamma".as_ptr()),
        ]
    };
    assert_eq!(generated, oracle_generated);

    for &category in &generated {
        assert_eq!(
            category_name(category),
            oracle_string(unsafe { oracle_log_category_name(category) })
        );
        assert_eq!(
            category_id(category),
            oracle_string(unsafe { oracle_log_category_id(category) })
        );
    }

    for id in ["test.alpha", "test.beta", "test.gamma", "core.status", "nope"] {
        let c_id = CString::new(id).expect("category id");
        assert_eq!(
            category_by_id(id),
            unsafe { oracle_log_category_by_id(c_id.as_ptr()) },
            "category_by_id({id})"
        );
    }

    // Unused slots below MAX_CATEGORY are NULL in both registries.
    for &unused in &[40, 63] {
        assert_eq!(category_name(unused), None);
        assert_eq!(category_id(unused), None);
        assert_eq!(
            oracle_string(unsafe { oracle_log_category_name(unused) }),
            None,
            "C name of unused category {unused}"
        );
        assert_eq!(
            oracle_string(unsafe { oracle_log_category_id(unused) }),
            None,
            "C id of unused category {unused}"
        );
    }
}

#[test]
fn filter_levels_and_tests_match() {
    let _guard = lock();
    let first = generate_category("Filter A", "test.filter.a");
    let second = generate_category("Filter B", "test.filter.b");
    assert_eq!(
        first,
        unsafe { oracle_log_generate_category(c"Filter A".as_ptr(), c"test.filter.a".as_ptr()) }
    );
    assert_eq!(
        second,
        unsafe { oracle_log_generate_category(c"Filter B".as_ptr(), c"test.filter.b".as_ptr()) }
    );

    let mut rust = LogFilter::new();
    let c_filter = unsafe { oracle_filter_new() };
    let categories = [first, second, STATUS];

    assert_filter_matches(&rust, c_filter, &categories, "fresh filter");

    rust.set_default_levels(0x06);
    unsafe { oracle_filter_set_default_levels(c_filter, 0x06) };
    assert_filter_matches(&rust, c_filter, &categories, "default levels");

    let first_id = category_id(first).expect("registered category");
    rust.set(&first_id, 0x02);
    c_filter_set(c_filter, &first_id, 0x02);
    assert_filter_matches(&rust, c_filter, &categories, "first override");

    rust.set(&first_id, 0x03);
    c_filter_set(c_filter, &first_id, 0x03);
    assert_filter_matches(&rust, c_filter, &categories, "first override updated");

    let second_id = category_id(second).expect("registered category");
    rust.set(&second_id, 0);
    c_filter_set(c_filter, &second_id, 0);
    assert_filter_matches(&rust, c_filter, &categories, "zero override");

    rust.set("unregistered.category", 0x04);
    c_filter_set(c_filter, "unregistered.category", 0x04);
    assert_filter_matches(&rust, c_filter, &categories, "unregistered override");

    rust.reset(&first_id);
    c_filter_reset(c_filter, &first_id);
    assert_filter_matches(&rust, c_filter, &categories, "reset first");

    rust.reset("unregistered.category");
    c_filter_reset(c_filter, "unregistered.category");
    assert_filter_matches(&rust, c_filter, &categories, "reset unregistered");

    unsafe { oracle_filter_free(c_filter) };
}

/// Category indices generated by `filter_config_fixture`.
fn filter_config_fixture() -> [i32; 5] {
    const FIXTURE: [(&CStr, &CStr); 5] = [
        (c"Load A", c"test.load.a"),
        (c"Load B", c"test.load.b"),
        (c"Load C", c"test.load.c"),
        (c"Load D", c"test.load.d"),
        (c"Load E", c"test.load.e"),
    ];
    let mut categories = [0; 5];
    for (index, (name, id)) in FIXTURE.iter().enumerate() {
        let rust = generate_category(
            name.to_str().expect("category name"),
            id.to_str().expect("category id"),
        );
        let c = unsafe { oracle_log_generate_category(name.as_ptr(), id.as_ptr()) };
        assert_eq!(rust, c);
        categories[index] = rust;
    }
    categories
}
fn fill_log_config(
    configure: &mut dyn FnMut(&str, &str, &str),
) {
    // (layer, key, value): "default", "value" or "override".
    configure("default", "logLevel.test.load.b", "16");
    configure("value", "logLevel.test.load.a", "2");
    configure("value", "logLevel.test.load.b", "8");
    configure("value", "logLevel.test.load.c", "0");
    configure("value", "logLevel.test.load.d", "-1");
    configure("value", "logLevel.test.load.e", "abc");
    configure("value", "logLevel.test.load.hex", "0x10");
    configure("value", "logFile", "ignored.log");
    configure("value", "logLevel", "8");
    configure("override", "logLevel.test.load.a", "4");
}

#[test]
fn filter_load_matches() {
    let _guard = lock();
    let categories = filter_config_fixture();

    let mut rust_config = MemoryConfig::new();
    fill_log_config(&mut |layer, key, value| {
        let entry = Some(value);
        match layer {
            "default" => rust_config.set_default_value(key, entry),
            "override" => rust_config.set_override_value(key, entry),
            _ => rust_config.set_value(key, entry),
        }
    });

    let c_config = unsafe { oracle_config_new() };
    fill_log_config(&mut |layer, key, value| match layer {
        "default" => c_config_set_default(c_config, key, value),
        "override" => c_config_set_override(c_config, key, value),
        _ => c_config_set(c_config, key, value),
    });

    let mut rust = LogFilter::new();
    let c_filter = unsafe { oracle_filter_new() };
    rust.load(&rust_config);
    unsafe { oracle_filter_load(c_filter, c_config) };
    assert_filter_matches(&rust, c_filter, &categories, "loaded filter");

    // Overrides win over defaults and regular values; stored levels keep the marker bit.
    let first_id = category_id(categories[0]).expect("registered category");
    assert_eq!(rust.levels(categories[0]), 0x84, "{first_id} override");
    assert_eq!(rust.default_levels(), 8);
    // Zero is reserved, so it becomes the configured bit.
    assert_eq!(rust.levels(categories[2]), 0x80);
    // "abc" has no digits, so it becomes the configured bit too.
    assert_eq!(rust.levels(categories[4]), 0x80);

    // Missing or invalid default levels fall back to mLOG_ALL.
    let mut rust_config = MemoryConfig::new();
    rust_config.set_value("logLevel.test.load.a", Some("2"));
    let c_config_missing = unsafe { oracle_config_new() };
    c_config_set(c_config_missing, "logLevel.test.load.a", "2");
    rust.load(&rust_config);
    unsafe { oracle_filter_load(c_filter, c_config_missing) };
    assert_filter_matches(&rust, c_filter, &categories, "missing default");
    assert_eq!(rust.default_levels(), i32::from(LogLevel::ALL.bits()));

    rust_config.set_value("logLevel", Some("abc"));
    c_config_set(c_config_missing, "logLevel", "abc");
    rust.load(&rust_config);
    unsafe { oracle_filter_load(c_filter, c_config_missing) };
    assert_filter_matches(&rust, c_filter, &categories, "invalid default");
    assert_eq!(rust.default_levels(), i32::from(LogLevel::ALL.bits()));

    rust_config.set_value("logLevel", Some("0x1f"));
    c_config_set(c_config_missing, "logLevel", "0x1f");
    rust.load(&rust_config);
    unsafe { oracle_filter_load(c_filter, c_config_missing) };
    assert_filter_matches(&rust, c_filter, &categories, "hex default");
    assert_eq!(rust.default_levels(), 0x1F);

    unsafe {
        oracle_filter_free(c_filter);
        oracle_config_free(c_config);
        oracle_config_free(c_config_missing);
    }
}

#[test]
fn filter_save_matches() {
    let _guard = lock();
    let first = generate_category("Save A", "test.save.a");
    let second = generate_category("Save B", "test.save.b");
    assert_eq!(
        first,
        unsafe { oracle_log_generate_category(c"Save A".as_ptr(), c"test.save.a".as_ptr()) }
    );
    assert_eq!(
        second,
        unsafe { oracle_log_generate_category(c"Save B".as_ptr(), c"test.save.b".as_ptr()) }
    );

    let mut rust = LogFilter::new();
    rust.set_default_levels(0x0F);
    let c_filter = unsafe { oracle_filter_new() };
    unsafe { oracle_filter_set_default_levels(c_filter, 0x0F) };

    let first_id = category_id(first).expect("registered category");
    let second_id = category_id(second).expect("registered category");
    rust.set(&first_id, 0x02);
    c_filter_set(c_filter, &first_id, 0x02);
    rust.set(&second_id, 0);
    c_filter_set(c_filter, &second_id, 0);

    let mut rust_config = MemoryConfig::new();
    rust_config.set_value("logLevel.core.status", Some("9"));
    rust_config.set_value("logLevel.test.save.a", Some("1"));
    rust_config.set_value("logLevel.test.save.b", Some("1"));
    let c_config = unsafe { oracle_config_new() };
    c_config_set(c_config, "logLevel.core.status", "9");
    c_config_set(c_config, "logLevel.test.save.a", "1");
    c_config_set(c_config, "logLevel.test.save.b", "1");

    rust.save(&mut rust_config);
    unsafe { oracle_filter_save(c_filter, c_config) };

    assert_eq!(
        rust_config.value("logLevel"),
        c_config_get(c_config, "logLevel").as_deref(),
        "default levels key"
    );
    assert_eq!(
        rust_config.value(&format!("logLevel.{first_id}")),
        c_config_get(c_config, &format!("logLevel.{first_id}")).as_deref(),
    );
    assert_eq!(rust_config.value(&format!("logLevel.{first_id}")), Some("2"));
    assert_eq!(
        rust_config.value(&format!("logLevel.{second_id}")),
        c_config_get(c_config, &format!("logLevel.{second_id}")).as_deref(),
    );
    assert_eq!(rust_config.value(&format!("logLevel.{second_id}")), Some("0"));

    // Every registered category gets an entry, or has its stale one removed.
    for category in 0..64 {
        let Some(id) = category_id(category) else {
            continue;
        };
        let key = format!("logLevel.{id}");
        assert_eq!(
            rust_config.value(&key),
            c_config_get(c_config, &key).as_deref(),
            "saved key {key}"
        );
    }
    assert_eq!(rust_config.value("logLevel.core.status"), None);
    assert_eq!(c_config_get(c_config, "logLevel.core.status"), None);

    unsafe {
        oracle_filter_free(c_filter);
        oracle_config_free(c_config);
    }
}

#[test]
fn standard_logger_output_matches() {
    let _guard = lock();
    let first = generate_category("Log A", "test.log.a");
    let second = generate_category("Log B", "test.log.b");
    assert_eq!(
        first,
        unsafe { oracle_log_generate_category(c"Log A".as_ptr(), c"test.log.a".as_ptr()) }
    );
    assert_eq!(
        second,
        unsafe { oracle_log_generate_category(c"Log B".as_ptr(), c"test.log.b".as_ptr()) }
    );

    let all = i32::from(LogLevel::ALL.bits());
    let harness = Harness::new(all, &[], false);

    harness.text(STATUS, LogLevel::INFO, 0x08, "startup");
    harness.assert_equal("plain message");
    harness.int(first, LogLevel::WARN, 0x04, 42);
    harness.assert_equal("integer message");
    harness.text(second, LogLevel::ERROR, 0x02, "boom");
    harness.assert_equal("text message");
    harness.int_text(first, LogLevel::DEBUG, 0x10, 7, "seven");
    harness.assert_equal("mixed message");
    harness.text(second, LogLevel::STUB, 0x20, "");
    harness.assert_equal("empty message");
    for &category in &[STATUS, first, second] {
        for (level, bits) in LEVELS {
            harness.text(category, level, bits, "level");
        }
    }
    harness.assert_equal("every level for every category");

    // Truncation boundary: the C buffer is 1024 bytes including the terminator.
    // 1015 bytes would put the total at 1023, where MSVC's `snprintf` (mapped to
    // `_snprintf`) reports truncation for the newline and the C drops a byte; the port
    // follows the C99 rule, so that exact total is not compared.
    for length in [1, 100, 1000, 1013, 1014, 1016, 2048] {
        let text = "x".repeat(length);
        harness.text(STATUS, LogLevel::INFO, 0x08, &text);
        harness.assert_equal(&format!("body of {length} bytes"));
    }

    // Filter with a default and a per-category override.
    drop(harness);
    let harness = Harness::new(0x06, &[(second, 0x08)], false);
    harness.text(first, LogLevel::INFO, 0x08, "filtered out");
    harness.assert_equal("filtered category");
    harness.text(first, LogLevel::WARN, 0x04, "warn");
    harness.assert_equal("default level");
    harness.text(second, LogLevel::INFO, 0x08, "override");
    harness.assert_equal("category override");
    harness.text(second, LogLevel::DEBUG, 0x10, "filtered out");
    harness.assert_equal("override filtered");
}

#[test]
fn thread_logger_matches() {
    let _guard = lock();
    let all = i32::from(LogLevel::ALL.bits());

    let thread = Harness::new(all, &[], true);
    assert_eq!(
        thread_logger_is_set(),
        unsafe { oracle_log_thread_logger_set() } != 0
    );
    assert_eq!(
        context_is_set(),
        unsafe { oracle_log_context_set() } != 0
    );

    thread.text(STATUS, LogLevel::INFO, 0x08, "thread");
    thread.int(STATUS, LogLevel::ERROR, 0x02, 9);
    thread.assert_equal("thread logger");

    // The thread logger takes precedence over the default logger.
    let default = Harness::new(all, &[], false);
    thread.text(STATUS, LogLevel::WARN, 0x04, "still thread");
    thread.assert_equal("thread precedence");
    assert_eq!(c_bytes(default.c_logger), Vec::<u8>::new());
    assert_eq!(sink_bytes(&default.sink), Vec::<u8>::new());

    thread.clear_thread();
    assert_eq!(
        thread_logger_is_set(),
        unsafe { oracle_log_thread_logger_set() } != 0
    );
    assert_eq!(
        context_is_set(),
        unsafe { oracle_log_context_set() } != 0
    );
    default.text(STATUS, LogLevel::INFO, 0x08, "default");
    default.assert_equal("default after thread cleared");
    thread.assert_equal("thread untouched after clearing");
}

#[test]
fn explicit_logger_matches() {
    let _guard = lock();
    let all = i32::from(LogLevel::ALL.bits());
    let sink = Arc::new(Mutex::new(Vec::new()));
    let c_logger = c_stdlog(all, &[]);
    let mut rust_logger = r_stdlog(&sink, all, &[]);

    unsafe { oracle_log_explicit_text(c_logger, STATUS, 0x08, c"explicit".as_ptr()) };
    log_explicit(
        &mut rust_logger,
        STATUS,
        LogLevel::INFO,
        format_args!("explicit"),
    );
    assert_eq!(c_bytes(c_logger), sink_bytes(&sink), "explicit text");

    unsafe { oracle_log_explicit_int(c_logger, STATUS, 0x02, 5) };
    log_explicit(
        &mut rust_logger,
        STATUS,
        LogLevel::ERROR,
        format_args!("{}", 5),
    );
    assert_eq!(c_bytes(c_logger), sink_bytes(&sink), "explicit int");

    // The filter blocks before the logger runs, as in mLogExplicit.
    rust_logger.filter.set_default_levels(0);
    let c_filter = unsafe { oracle_stdlog_filter(c_logger) };
    unsafe { oracle_filter_set_default_levels(c_filter, 0) };
    unsafe { oracle_log_explicit_text(c_logger, STATUS, 0x08, c"blocked".as_ptr()) };
    log_explicit(
        &mut rust_logger,
        STATUS,
        LogLevel::INFO,
        format_args!("blocked"),
    );
    assert_eq!(c_bytes(c_logger), sink_bytes(&sink), "explicit filtered");

    unsafe { oracle_stdlog_free(c_logger) };
}

#[test]
fn standard_logger_configure_matches() {
    let _guard = lock();
    let category = generate_category("Configured", "test.configure.a");
    assert_eq!(
        category,
        unsafe {
            oracle_log_generate_category(c"Configured".as_ptr(), c"test.configure.a".as_ptr())
        }
    );
    let id = category_id(category).expect("registered category");

    let mut rust_config = MemoryConfig::new();
    rust_config.set_value("logToStdout", Some("1"));
    rust_config.set_value("logFile", Some("unused.log"));
    rust_config.set_value("logToFile", Some("0"));
    rust_config.set_value("logLevel", Some("8"));
    rust_config.set_value(&format!("logLevel.{id}"), Some("2"));

    let c_config = unsafe { oracle_config_new() };
    c_config_set(c_config, "logToStdout", "1");
    c_config_set(c_config, "logFile", "unused.log");
    c_config_set(c_config, "logToFile", "0");
    c_config_set(c_config, "logLevel", "8");
    c_config_set(c_config, &format!("logLevel.{id}"), "2");

    let c_logger = unsafe { oracle_stdlog_new() };
    unsafe { oracle_stdlog_configure(c_logger, c_config) };

    let mut rust_logger = StandardLogger::new();
    rust_logger.configure(&rust_config);

    assert_eq!(
        rust_logger.log_to_stdout,
        unsafe { oracle_stdlog_log_to_stdout(c_logger) } != 0
    );
    let c_filter = unsafe { oracle_stdlog_filter(c_logger) };
    assert_filter_matches(
        &rust_logger.filter,
        c_filter,
        &[category, STATUS],
        "configured logger",
    );
    assert_eq!(rust_logger.filter.default_levels(), 8);
    assert_eq!(rust_logger.filter.levels(category), 0x82);
    assert!(rust_logger.log_file.is_none(), "logToFile is zero");

    // A missing or invalid logToStdout leaves the flag alone; missing logLevel means ALL.
    let mut rust_config = MemoryConfig::new();
    rust_config.set_value("logToStdout", Some("true"));
    let c_config = unsafe { oracle_config_new() };
    c_config_set(c_config, "logToStdout", "true");
    let c_logger2 = unsafe { oracle_stdlog_new() };
    unsafe { oracle_stdlog_configure(c_logger2, c_config) };
    let mut rust_logger2 = StandardLogger::new();
    rust_logger2.configure(&rust_config);
    assert_eq!(
        rust_logger2.log_to_stdout,
        unsafe { oracle_stdlog_log_to_stdout(c_logger2) } != 0
    );
    assert!(!rust_logger2.log_to_stdout);
    assert_filter_matches(
        &rust_logger2.filter,
        unsafe { oracle_stdlog_filter(c_logger2) },
        &[category, STATUS],
        "defaulted logger",
    );
    assert_eq!(
        rust_logger2.filter.default_levels(),
        i32::from(LogLevel::ALL.bits())
    );

    unsafe {
        oracle_stdlog_free(c_logger);
        oracle_stdlog_free(c_logger2);
        oracle_config_free(c_config);
    }
}

#[test]
fn standard_logger_appends_to_file() {
    let _guard = lock();
    let path = std::env::temp_dir().join(format!(
        "core-log-{}-append.log",
        std::process::id()
    ));
    std::fs::write(&path, b"before\n").expect("seed log file");
    let path_text = path.to_str().expect("utf-8 temp path");

    let mut config = MemoryConfig::new();
    config.set_value("logToFile", Some("1"));
    config.set_value("logFile", Some(path_text));
    config.set_value("logToStdout", Some("0"));
    config.set_value("logLevel", Some("127"));

    let mut logger = StandardLogger::new();
    logger.configure(&config);
    assert!(logger.log_file.is_some(), "logToFile is enabled");
    log_explicit(&mut logger, STATUS, LogLevel::INFO, format_args!("hello"));
    drop(logger);

    assert_eq!(std::fs::read(&path).expect("read log file"), b"before\nStatus: hello\n");
    std::fs::remove_file(&path).expect("remove log file");

    // Without logFile there is nothing to open.
    let mut config = MemoryConfig::new();
    config.set_value("logToFile", Some("1"));
    let mut logger = StandardLogger::new();
    logger.configure(&config);
    assert!(logger.log_file.is_none());

    // Invalid boolean values are ignored, like mCoreConfigGetBoolValue.
    let mut config = MemoryConfig::new();
    config.set_value("logToFile", Some("true"));
    config.set_value("logFile", Some(path_text));
    let mut logger = StandardLogger::new();
    logger.configure(&config);
    assert!(logger.log_file.is_none());
}
