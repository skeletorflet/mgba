//! Hexadecimal parsing and text helpers matching `src/util/string.c` and the C `isspace`
//! behavior used by the cheat parsers.

/// Length of the line buffers in `src/core/cheats.c`.
pub(crate) const MAX_LINE_LENGTH: usize = 512;

pub(crate) fn hex_digit(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

macro_rules! hex_parser {
    ($name:ident, $ty:ty, $digits:expr) => {
        pub(crate) fn $name(line: &[u8]) -> Option<($ty, &[u8])> {
            if line.len() < $digits {
                return None;
            }
            let mut value: $ty = 0;
            for &digit in &line[..$digits] {
                value = (value << 4) | <$ty>::from(hex_digit(digit)?);
            }
            Some((value, &line[$digits..]))
        }
    };
}

hex_parser!(hex8, u8, 2);
hex_parser!(hex12, u16, 3);
hex_parser!(hex16, u16, 4);
hex_parser!(hex32, u32, 8);

/// Removes trailing ASCII whitespace, like the C `rtrim`.
pub(crate) fn rtrim(mut line: &[u8]) -> &[u8] {
    while line.last().is_some_and(|byte| is_space(*byte)) {
        line = &line[..line.len() - 1];
    }
    line
}

/// `strncmp` over bytes, where a missing byte compares as NUL.
fn strncmp(left: &[u8], right: &[u8], count: usize) -> i32 {
    for i in 0..count {
        let a = left.get(i).copied().unwrap_or(0);
        let b = right.get(i).copied().unwrap_or(0);
        if a != b {
            return i32::from(a) - i32::from(b);
        }
        if a == 0 {
            return 0;
        }
    }
    0
}

/// `strncmp(line, prefix, count) == 0`.
pub(crate) fn starts_with_bytes(line: &[u8], prefix: &[u8], count: usize) -> bool {
    strncmp(line, prefix, count) == 0
}

/// `strtoul(value, &end, 10)`, returning the value and the number of bytes consumed.
pub(crate) fn parse_ulong(value: &[u8]) -> (u64, usize) {
    let mut i = 0;
    while i < value.len() && is_space(value[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < value.len() && (value[i] == b'+' || value[i] == b'-') {
        negative = value[i] == b'-';
        i += 1;
    }
    let digits = i;
    let mut result: u64 = 0;
    while i < value.len() && value[i].is_ascii_digit() {
        result = result
            .wrapping_mul(10)
            .wrapping_add(u64::from(value[i] - b'0'));
        i += 1;
    }
    if i == digits {
        return (0, 0);
    }
    if negative {
        result = result.wrapping_neg();
    }
    (result, i)
}

/// `parseQuotedString`, returning the unescaped contents.
pub(crate) fn parse_quoted_string(unparsed: &[u8]) -> Option<Vec<u8>> {
    let start = match unparsed.first() {
        Some(b'"') => b'"',
        Some(b'\'') => b'\'',
        _ => return None,
    };
    let mut parsed = Vec::new();
    let mut escaped = false;
    for &byte in &unparsed[1..] {
        if parsed.len() >= MAX_LINE_LENGTH {
            return None;
        }
        if escaped {
            let value = match byte {
                b'n' => b'\n',
                b'r' => b'\r',
                b'\\' => b'\\',
                b'\'' => b'\'',
                b'"' => b'"',
                _ => return None,
            };
            parsed.push(value);
            escaped = false;
            continue;
        }
        if byte == start {
            return Some(parsed);
        }
        match byte {
            b'\\' => escaped = true,
            b'\n' | b'\r' => return Some(parsed),
            _ => parsed.push(byte),
        }
    }
    None
}
