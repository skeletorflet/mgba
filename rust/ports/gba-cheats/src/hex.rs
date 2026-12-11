//! Hexadecimal parsing helpers matching `src/util/string.c`.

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
hex_parser!(hex16, u16, 4);
hex_parser!(hex32, u32, 8);
