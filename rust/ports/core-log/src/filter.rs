//! Port of `struct mLogFilter` from `include/mgba/core/log.h`.

use std::collections::HashMap;

use crate::config::LogConfig;
use crate::{LogLevel, category_by_id, category_count, category_id};

/// Bit that marks a stored per-category level as explicitly configured; zero is reserved.
const CONFIGURED_BIT: i32 = 0x80;

/// Port of `struct mLogFilter`.
///
/// The C struct keeps the per-category overrides in a string-keyed table plus a
/// category-indexed cache that is filled in lazily, because categories can be registered
/// after a filter is configured. Both maps are reproduced here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogFilter {
    default_levels: i32,
    categories: HashMap<String, i32>,
    levels: HashMap<i32, i32>,
}

impl LogFilter {
    /// Creates an empty filter, like `mLogFilterInit`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the level mask used for categories without an override.
    #[must_use]
    pub fn default_levels(&self) -> i32 {
        self.default_levels
    }

    /// Sets the level mask used for categories without an override.
    pub fn set_default_levels(&mut self, levels: i32) {
        self.default_levels = levels;
    }

    /// Overrides the levels of `category`, like `mLogFilterSet`.
    ///
    /// The level mask gains the reserved bit used to distinguish "configured" from
    /// "absent", matching the C storage.
    pub fn set(&mut self, category: &str, levels: i32) {
        let levels = levels | CONFIGURED_BIT;
        self.categories.insert(category.to_owned(), levels);
        let category_index = category_by_id(category);
        if category_index >= 0 {
            self.levels.insert(category_index, levels);
        }
    }

    /// Clears the override of `category`, like `mLogFilterReset`.
    pub fn reset(&mut self, category: &str) {
        self.categories.remove(category);
        let category_index = category_by_id(category);
        if category_index >= 0 {
            self.levels.remove(&category_index);
        }
    }

    /// Returns the override mask of `category`, or 0 when there is none, like
    /// `mLogFilterLevels`.
    #[must_use]
    pub fn levels(&self, category: i32) -> i32 {
        if let Some(&value) = self.levels.get(&category) {
            if value != 0 {
                return value;
            }
        }
        if let Some(id) = category_id(category) {
            if let Some(&value) = self.categories.get(&id) {
                return value;
            }
        }
        0
    }

    /// Whether `level` is enabled for `category`, like `mLogFilterTest`.
    #[must_use]
    pub fn test(&self, category: i32, level: LogLevel) -> bool {
        let value = self.levels(category);
        let mask = i32::from(level.bits());
        if value != 0 {
            value & mask != 0
        } else {
            mask & self.default_levels != 0
        }
    }

    /// Reloads the filter from `config`, like `mLogFilterLoad`.
    ///
    /// Iterates the `logLevel.` keys in enumeration order, then reads the default levels
    /// from `logLevel`; the default is [`LogLevel::ALL`](crate::LogLevel::ALL) when the
    /// key is missing or invalid.
    pub fn load(&mut self, config: &dyn LogConfig) {
        self.categories.clear();
        self.levels.clear();

        config.enumerate(&mut |key: &str, value: &str| {
            let Some(key) = key.strip_prefix(LOG_LEVEL_PREFIX) else {
                return;
            };
            if key.is_empty() {
                return;
            }
            self.set(key, parse_level(value));
        });

        self.default_levels = i32::from(LogLevel::ALL.bits());
        if let Some(levels) = config.get_value(LOG_LEVEL_KEY).and_then(crate::config::parse_int)
        {
            self.default_levels = levels;
        }
    }

    /// Writes the filter back into `config`, like `mLogFilterSave`.
    ///
    /// Writes `logLevel` plus one `logLevel.<id>` entry per registered category, removing
    /// the entry for categories without an override.
    pub fn save(&self, config: &mut dyn LogConfig) {
        config.set_value(LOG_LEVEL_KEY, Some(&self.default_levels.to_string()));
        for category in 0..category_count() {
            let Some(id) = category_id(category) else {
                continue;
            };
            let key = format!("{LOG_LEVEL_PREFIX}{id}");
            let levels = self.levels(category);
            if levels != 0 {
                config.set_value(&key, Some(&(levels & !CONFIGURED_BIT).to_string()));
            } else {
                config.set_value(&key, None);
            }
        }
    }
}

/// Prefix used by `mLogFilterLoad` and `mLogFilterSave`.
const LOG_LEVEL_PREFIX: &str = "logLevel.";

/// Key holding the default levels.
const LOG_LEVEL_KEY: &str = "logLevel";

/// Parses a per-category value like `_setFilterLevel`: leading integer, with zero
/// reserved for the "configured" bit, and no requirement that the string is fully
/// consumed.
fn parse_level(value: &str) -> i32 {
    let levels = crate::config::strtol(value, 10).0 as i32;
    if levels == 0 { CONFIGURED_BIT } else { levels }
}
