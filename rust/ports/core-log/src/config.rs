//! Minimal configuration layer for the log settings.
//!
//! `src/core/log.c` reads its settings through `struct mCoreConfig`, which is not part of
//! this port. [`LogConfig`] keeps the same string-keyed interface, and [`MemoryConfig`]
//! mirrors the three tables (`defaultsTable`, `configTable` and `overridesTable`) that
//! `struct mCoreConfig` keeps, including the lookup order of `mCoreConfigGetValue`.

/// String-keyed settings store, standing in for `struct mCoreConfig`.
pub trait LogConfig {
    /// Looks up the effective value of `key`, like `mCoreConfigGetValue`.
    fn get_value(&self, key: &str) -> Option<&str>;

    /// Sets a value, or clears the key when `value` is `None`, like
    /// `mCoreConfigSetValue`.
    fn set_value(&mut self, key: &str, value: Option<&str>);

    /// Visits every effective key in table order, like `mCoreConfigEnumerate`: defaults
    /// first, then regular values, then overrides.
    fn enumerate(&self, handler: &mut dyn FnMut(&str, &str));
}

/// Stand-in for `struct mCoreConfig` with its three configuration tables.
#[derive(Clone, Debug, Default)]
pub struct MemoryConfig {
    defaults: Vec<(String, String)>,
    values: Vec<(String, String)>,
    overrides: Vec<(String, String)>,
}

impl MemoryConfig {
    /// Creates an empty configuration, like `mCoreConfigInit`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a value in the defaults table, like `mCoreConfigSetDefaultValue`.
    pub fn set_default_value(&mut self, key: &str, value: Option<&str>) {
        set_entry(&mut self.defaults, key, value);
    }

    /// Sets a value in the overrides table, like `mCoreConfigSetOverrideValue`.
    pub fn set_override_value(&mut self, key: &str, value: Option<&str>) {
        set_entry(&mut self.overrides, key, value);
    }

    /// Looks up the effective value with `mCoreConfigGetValue` precedence: overrides,
    /// then regular values, then defaults.
    #[must_use]
    pub fn value(&self, key: &str) -> Option<&str> {
        find(&self.overrides, key)
            .or_else(|| find(&self.values, key))
            .or_else(|| find(&self.defaults, key))
    }
}

impl LogConfig for MemoryConfig {
    fn get_value(&self, key: &str) -> Option<&str> {
        self.value(key)
    }

    fn set_value(&mut self, key: &str, value: Option<&str>) {
        set_entry(&mut self.values, key, value);
    }

    fn enumerate(&self, handler: &mut dyn FnMut(&str, &str)) {
        for layer in [&self.defaults, &self.values, &self.overrides] {
            for (key, value) in layer {
                handler(key, value);
            }
        }
    }
}

fn find<'a>(layer: &'a [(String, String)], key: &str) -> Option<&'a str> {
    layer
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn set_entry(layer: &mut Vec<(String, String)>, key: &str, value: Option<&str>) {
    match value {
        Some(value) => {
            if let Some((_, existing)) = layer.iter_mut().find(|(name, _)| name == key) {
                *existing = value.to_owned();
            } else {
                layer.push((key.to_owned(), value.to_owned()));
            }
        }
        None => layer.retain(|(name, _)| name != key),
    }
}

/// Parses a value the way `mCoreConfigGetIntValue` does: `strtol` in base 10, falling
/// back to base 16 for a `0x` prefix, and requiring the whole string to be consumed.
pub(crate) fn parse_int(value: &str) -> Option<i32> {
    let bytes = value.as_bytes();
    let (mut parsed, mut end) = strtol(value, 10);
    if end == 1 && bytes.get(1) == Some(&b'x') {
        (parsed, end) = strtol(value, 16);
    }
    if end != bytes.len() {
        return None;
    }
    Some(parsed as i32)
}

/// Parses a value the way `mCoreConfigGetBoolValue` does.
pub(crate) fn parse_bool(value: &str) -> Option<bool> {
    parse_int(value).map(|value| value != 0)
}

/// `strtol` for radix 10 or 16, returning the value and the index one past the last
/// consumed character. On overflow the magnitude saturates like the 32-bit `long` the
/// C is built with on Windows.
pub(crate) fn strtol(value: &str, radix: u32) -> (i64, usize) {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let start = index;
    let mut negative = false;
    if index < bytes.len() {
        match bytes[index] {
            b'+' => index += 1,
            b'-' => {
                negative = true;
                index += 1;
            }
            _ => {}
        }
    }
    if radix == 16
        && index + 1 < bytes.len()
        && bytes[index] == b'0'
        && (bytes[index + 1] == b'x' || bytes[index + 1] == b'X')
    {
        index += 2;
    }
    let digits_start = index;
    let limit = if negative {
        i64::from(i32::MAX) + 1
    } else {
        i64::from(i32::MAX)
    };
    let mut magnitude = 0i64;
    while index < bytes.len() {
        let digit = match bytes[index] {
            b'0'..=b'9' => u32::from(bytes[index] - b'0'),
            b'a'..=b'f' if radix == 16 => u32::from(bytes[index] - b'a') + 10,
            b'A'..=b'F' if radix == 16 => u32::from(bytes[index] - b'A') + 10,
            _ => break,
        };
        if digit >= radix {
            break;
        }
        magnitude = (magnitude * i64::from(radix) + i64::from(digit)).min(limit);
        index += 1;
    }
    if index == digits_start {
        return (0, start);
    }
    (if negative { -magnitude } else { magnitude }, index)
}
