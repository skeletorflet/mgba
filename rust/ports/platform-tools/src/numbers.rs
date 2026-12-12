//! C numeric conversions shared by the platform drivers.
//!
//! The perf, fuzz and headless option handlers feed their arguments to `strtoul`/`strtol`.
//! These helpers reproduce the conversions the C library performs on the host, including the
//! `unsigned long` width difference (32-bit on MSVC even for 64-bit targets) and the base-0
//! prefix rules.

/// The largest value the C `unsigned long` of the target build can hold.
///
/// mGBA is routinely built with MSVC, where `long` is 32-bit even on x64; elsewhere it is the
/// pointer width.
pub const C_ULONG_MAX: u64 = if cfg!(windows) || cfg!(target_pointer_width = "32") {
    u32::MAX as u64
} else {
    u64::MAX
};

/// The largest value the C `long` of the target build can hold.
pub const C_LONG_MAX: i64 = if cfg!(windows) || cfg!(target_pointer_width = "32") {
    i32::MAX as i64
} else {
    i64::MAX
};

fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn digit_value(byte: u8) -> Option<u32> {
    match byte {
        b'0'..=b'9' => Some((byte - b'0') as u32),
        b'a'..=b'f' => Some((byte - b'a') as u32 + 10),
        b'A'..=b'F' => Some((byte - b'A') as u32 + 10),
        _ => None,
    }
}

struct Conversion {
    /// Magnitude of the digits, saturated at the caller's limit when it overflows.
    magnitude: u64,
    /// Index where conversion stopped, or 0 when there were no digits.
    end: usize,
    /// Whether the magnitude exceeded the caller's limit.
    overflow: bool,
    negative: bool,
}

/// The common `strtol`/`strtoul` subject-sequence scan.
///
/// `base == 0` applies the C prefix rules: `0x` selects hexadecimal (only when a hex digit
/// follows), a leading `0` selects octal, and anything else decimal. When no digits are
/// present the caller's end pointer is the start of the string, so `end` is 0.
fn convert(text: &str, base: u32, limit: u64) -> Conversion {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() && is_c_space(bytes[index]) {
        index += 1;
    }

    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'+' || bytes[index] == b'-') {
        negative = bytes[index] == b'-';
        index += 1;
    }

    let has_hex_prefix =
        index + 1 < bytes.len() && bytes[index] == b'0' && matches!(bytes[index + 1], b'x' | b'X');
    let mut base = base;
    if base == 0 {
        if index < bytes.len() && bytes[index] == b'0' {
            if has_hex_prefix && index + 2 < bytes.len() && digit_value(bytes[index + 2]).is_some()
            {
                base = 16;
                index += 2;
            } else {
                base = 8;
            }
        } else {
            base = 10;
        }
    } else if base == 16
        && has_hex_prefix
        && index + 2 < bytes.len()
        && digit_value(bytes[index + 2]).is_some()
    {
        index += 2;
    }

    let digits_start = index;
    let mut magnitude: u64 = 0;
    let mut overflow = false;
    while index < bytes.len() {
        let Some(digit) = digit_value(bytes[index]) else {
            break;
        };
        if digit >= base {
            break;
        }
        if !overflow {
            match magnitude
                .checked_mul(u64::from(base))
                .and_then(|value| value.checked_add(u64::from(digit)))
            {
                Some(value) if value <= limit => magnitude = value,
                _ => {
                    overflow = true;
                    magnitude = limit;
                }
            }
        }
        index += 1;
    }

    Conversion {
        magnitude,
        end: if index == digits_start { 0 } else { index },
        overflow,
        negative,
    }
}

/// `strtoul(text, NULL, 10)` on the host, returning the value and whether `errno` stayed clear.
///
/// The value saturates at [`C_ULONG_MAX`] on overflow, like the C library. A leading minus
/// sign negates the converted magnitude, so `-1` returns `ULONG_MAX` without an error; this
/// is the behavior the perf `-F`/`-S` handlers accept.
#[must_use]
pub fn strtoul10(text: &str) -> (u64, bool) {
    let conversion = convert(text, 10, C_ULONG_MAX);
    if conversion.end == 0 {
        return (0, true);
    }
    if conversion.overflow {
        return (C_ULONG_MAX, false);
    }
    if conversion.negative {
        (conversion.magnitude.wrapping_neg() & C_ULONG_MAX, true)
    } else {
        (conversion.magnitude, true)
    }
}

/// `strtol(text, &end, 0)`: the value, whether `errno` stayed clear, and the end index.
pub(crate) fn strtol_base0(text: &str) -> (i64, bool, usize) {
    // LONG_MIN is one larger in magnitude than LONG_MAX and is still representable, so the
    // scan limit has to admit it; the sign decides which bound applies.
    let positive_limit = C_LONG_MAX as u64;
    let negative_limit = positive_limit + 1;
    let conversion = convert(text, 0, negative_limit);
    if conversion.end == 0 {
        return (0, true, 0);
    }
    let out_of_range = conversion.overflow
        || if conversion.negative {
            conversion.magnitude > negative_limit
        } else {
            conversion.magnitude > positive_limit
        };
    if out_of_range {
        // The C library clamps to LONG_MAX for positive and LONG_MIN for negative input.
        let clamped = if conversion.negative {
            -C_LONG_MAX - 1
        } else {
            C_LONG_MAX
        };
        return (clamped, false, conversion.end);
    }
    if conversion.negative {
        if conversion.magnitude == negative_limit {
            (C_LONG_MAX.wrapping_neg() - 1, true, conversion.end)
        } else {
            (-(conversion.magnitude as i64), true, conversion.end)
        }
    } else {
        (conversion.magnitude as i64, true, conversion.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_conversion_matches_strtoul_rules() {
        assert_eq!(strtoul10(""), (0, true));
        assert_eq!(strtoul10(" 42x"), (42, true));
        assert_eq!(strtoul10("+7"), (7, true));
        assert_eq!(strtoul10("-1"), (C_ULONG_MAX, true));
        assert_eq!(strtoul10("12abc"), (12, true));
        assert_eq!(strtoul10("999999999999999999999"), (C_ULONG_MAX, false));
    }

    #[test]
    fn base_zero_prefixes_follow_strtol() {
        assert_eq!(strtol_base0(""), (0, true, 0));
        assert_eq!(strtol_base0("0x10"), (16, true, 4));
        assert_eq!(strtol_base0("010"), (8, true, 3));
        assert_eq!(strtol_base0("0x"), (0, true, 1));
        assert_eq!(strtol_base0("08"), (0, true, 1));
        assert_eq!(strtol_base0(" 3"), (3, true, 2));
        assert_eq!(strtol_base0("3x"), (3, true, 1));
        assert_eq!(strtol_base0("-4"), (-4, true, 2));
    }
}
