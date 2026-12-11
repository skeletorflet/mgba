#![forbid(unsafe_code)]
//! Rust port of mGBA's core logger.
//!
//! The module mirrors `src/core/log.c` and `include/mgba/core/log.h`: the log levels,
//! the global and thread-local logger contexts, the category registry, [`LogFilter`] and
//! [`StandardLogger`]. Messages are formatted with [`std::fmt`] instead of `printf`
//! varargs, so `mLog(category, level, "...", args)` maps to
//! `log(category, level, format_args!("...", args))`.
//!
//! `struct mCoreConfig` is not part of this port; [`LogConfig`] keeps the string-keyed
//! interface that `mLogFilterLoad`, `mLogFilterSave` and `mStandardLoggerConfig` need.
//!
//! Integration tests link the C original as an oracle and compare registry lookups,
//! filter levels and logger output byte for byte.

mod config;
mod filter;
mod standard;

pub use config::{LogConfig, MemoryConfig};
pub use filter::LogFilter;
pub use standard::{FileSink, LogSink, StandardLogger};

use std::cell::RefCell;
use std::fmt;
use std::io::{self, Write as _};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

/// Maximum number of categories whose names and ids the C registry stores.
pub const MAX_CATEGORY: usize = 64;

/// Category registered by `mLOG_DEFINE_CATEGORY(STATUS, "Status", "core.status")`.
pub const STATUS: i32 = 0;

const STATUS_NAME: &str = "Status";
const STATUS_ID: &str = "core.status";

/// Port of `enum mLogLevel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LogLevel(u8);

impl LogLevel {
    /// `mLOG_FATAL`.
    pub const FATAL: Self = Self(0x01);
    /// `mLOG_ERROR`.
    pub const ERROR: Self = Self(0x02);
    /// `mLOG_WARN`.
    pub const WARN: Self = Self(0x04);
    /// `mLOG_INFO`.
    pub const INFO: Self = Self(0x08);
    /// `mLOG_DEBUG`.
    pub const DEBUG: Self = Self(0x10);
    /// `mLOG_STUB`.
    pub const STUB: Self = Self(0x20);
    /// `mLOG_GAME_ERROR`.
    pub const GAME_ERROR: Self = Self(0x40);
    /// `mLOG_ALL`.
    pub const ALL: Self = Self(0x7F);

    /// Builds a level mask from raw bits.
    #[must_use]
    pub const fn from_bits(bits: u8) -> Self {
        Self(bits)
    }

    /// Returns the raw bits of the mask.
    #[must_use]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether no level is set.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every level of `other` is set in this mask.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::ops::BitOr for LogLevel {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl std::ops::BitAnd for LogLevel {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}

impl From<LogLevel> for u8 {
    fn from(level: LogLevel) -> Self {
        level.0
    }
}

impl From<LogLevel> for i32 {
    fn from(level: LogLevel) -> Self {
        i32::from(level.0)
    }
}

/// Receives log messages, standing in for `struct mLogger`.
pub trait Logger {
    /// Emits one message; the caller already applied [`Logger::filter`] if it has one.
    fn log(&mut self, category: i32, level: LogLevel, message: fmt::Arguments<'_>);

    /// Filter consulted before [`Logger::log`], like `struct mLogger::filter`.
    fn filter(&self) -> Option<&LogFilter> {
        None
    }
}

struct Category {
    name: String,
    id: String,
}

struct Registry {
    categories: Vec<Category>,
    count: i32,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| Mutex::new(Registry::seeded()));

impl Registry {
    fn seeded() -> Self {
        Self {
            categories: vec![Category {
                name: STATUS_NAME.to_owned(),
                id: STATUS_ID.to_owned(),
            }],
            count: 1,
        }
    }

    fn name(&self, category: i32) -> Option<&str> {
        usize::try_from(category)
            .ok()
            .and_then(|index| self.categories.get(index))
            .map(|category| category.name.as_str())
    }

    fn id(&self, category: i32) -> Option<&str> {
        usize::try_from(category)
            .ok()
            .and_then(|index| self.categories.get(index))
            .map(|category| category.id.as_str())
    }
}

fn registry() -> &'static Mutex<Registry> {
    &REGISTRY
}

fn lock_registry() -> MutexGuard<'static, Registry> {
    registry().lock().unwrap_or_else(PoisonError::into_inner)
}

/// Registers a category and returns its index, like `mLogGenerateCategory`.
///
/// Indices past [`MAX_CATEGORY`] are still counted, but their names and ids are not
/// retained, matching the fixed-size C arrays.
pub fn generate_category(name: &str, id: &str) -> i32 {
    let mut registry = lock_registry();
    let category = registry.count;
    if registry.categories.len() < MAX_CATEGORY {
        registry.categories.push(Category {
            name: name.to_owned(),
            id: id.to_owned(),
        });
    }
    registry.count += 1;
    category
}

/// Returns the display name of `category`, like `mLogCategoryName`.
#[must_use]
pub fn category_name(category: i32) -> Option<String> {
    lock_registry().name(category).map(str::to_owned)
}

/// Returns the configuration id of `category`, like `mLogCategoryId`.
#[must_use]
pub fn category_id(category: i32) -> Option<String> {
    lock_registry().id(category).map(str::to_owned)
}

/// Returns the index of the category with `id`, or `-1`, like `mLogCategoryById`.
#[must_use]
pub fn category_by_id(id: &str) -> i32 {
    let registry = lock_registry();
    registry
        .categories
        .iter()
        .position(|category| category.id == id)
        .map_or(-1, |index| index as i32)
}

/// Number of categories generated so far, matching the C `_category` counter.
pub(crate) fn category_count() -> i32 {
    lock_registry().count
}

/// Calls `f` with the name of `category` while holding the registry lock.
pub(crate) fn with_category_name<T>(category: i32, f: impl FnOnce(Option<&str>) -> T) -> T {
    f(lock_registry().name(category))
}

thread_local! {
    static THREAD_LOGGER: RefCell<Option<Box<dyn Logger>>> = const { RefCell::new(None) };
}

static DEFAULT_LOGGER: Mutex<Option<Box<dyn Logger + Send>>> = Mutex::new(None);

/// Sets the calling thread's logger, like `mLogSetThreadLogger`; `None` clears it.
pub fn set_thread_logger(logger: Option<Box<dyn Logger>>) {
    THREAD_LOGGER.with(|cell| *cell.borrow_mut() = logger);
}

/// Whether the calling thread has a logger, like `mLogGetThreadLogger() != NULL`.
#[must_use]
pub fn thread_logger_is_set() -> bool {
    THREAD_LOGGER.with(|cell| cell.borrow().is_some())
}

/// Sets the process-wide default logger, like `mLogSetDefaultLogger`.
pub fn set_default_logger(logger: Option<Box<dyn Logger + Send>>) {
    *DEFAULT_LOGGER
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = logger;
}

/// Whether a process-wide default logger is installed.
#[must_use]
pub fn default_logger_is_set() -> bool {
    DEFAULT_LOGGER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .is_some()
}

/// Emits a message through the thread logger, then the default logger, falling back to
/// standard output, like `mLog`.
pub fn log(category: i32, level: LogLevel, message: fmt::Arguments<'_>) {
    let handled = THREAD_LOGGER.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => match slot.as_mut() {
            Some(logger) => {
                dispatch(&mut **logger, category, level, message);
                true
            }
            None => false,
        },
        // A logger logging from its own `log` callback cannot re-borrow the slot; the
        // C would recurse forever here.
        Err(_) => true,
    });
    if handled {
        return;
    }

    if let Ok(mut slot) = DEFAULT_LOGGER.lock() {
        if let Some(logger) = slot.as_mut() {
            dispatch(&mut **logger, category, level, message);
            return;
        }
    }

    let name = category_name(category).unwrap_or_else(|| "(null)".to_owned());
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{name}: {message}");
}

/// Emits a message through `logger`, like `mLogExplicit`.
pub fn log_explicit(
    logger: &mut dyn Logger,
    category: i32,
    level: LogLevel,
    message: fmt::Arguments<'_>,
) {
    dispatch(logger, category, level, message);
}

fn dispatch(
    logger: &mut dyn Logger,
    category: i32,
    level: LogLevel,
    message: fmt::Arguments<'_>,
) {
    let allowed = match logger.filter() {
        Some(filter) => filter.test(category, level),
        None => true,
    };
    if allowed {
        logger.log(category, level, message);
    }
}
