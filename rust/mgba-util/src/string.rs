//! String helpers, ported from `src/util/string.c`.
//!
//! The C helpers work on NUL-terminated buffers and mutate cursors; this port uses byte slices
//! and returns the consumed length. Conversion functions keep the C behavior for malformed
//! input (including U+FFFD and embedded NULs) so recorded behavior stays identical.

/// UTF-8 sequence lengths by the top six bits (`src/util/string.c`).
const UTF8_LEN: [u8; 0x40] = {
    let mut table = [0u8; 0x40];
    let mut i: usize = 0;
    while i < 0x40 {
        table[i] = match i {
            0..=31 => 1,
            32..=47 => 0,
            48..=55 => 2,
            56..=59 => 3,
            60..=61 => 4,
            _ => 0,
        };
        i += 1;
    }
    table
};

const TOPS: [u8; 4] = [0xC0, 0xE0, 0xF0, 0xF8];

pub fn startswith(string: &[u8], start: &[u8]) -> bool {
    string.starts_with(start)
}

pub fn endswith(string: &[u8], end: &[u8]) -> bool {
    string.ends_with(end)
}

/// Last occurrence of `needle` in the first `len` bytes of `haystack`.
pub fn strnrstr(haystack: &[u8], needle: &[u8], len: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if len < needle.len() {
        return None;
    }
    let last = len - needle.len();
    let mut found = None;
    for i in 0..=last {
        if &haystack[i..i + needle.len()] == needle {
            found = Some(i);
        }
    }
    found
}

fn utf16_char_state(input: &[u16], pos: &mut usize, len: &mut usize) -> u32 {
    if *len < 2 {
        *len = 0;
        return 0;
    }
    let mut unichar = input[*pos] as u32;
    *pos += 1;
    *len -= 2;
    if !(0xD800..0xE000).contains(&unichar) {
        return unichar;
    }
    if *len < 2 {
        *len = 0;
        return 0;
    }
    let high = unichar as u16;
    let low = input[*pos];
    *pos += 1;
    *len -= 2;
    if high >= 0xDC00 {
        return 0;
    }
    if !(0xDC00..0xE000).contains(&low) {
        return 0;
    }
    unichar = ((high as u32 - 0xD800) << 10) + (low as u32 - 0xDC00) + 0x10000;
    unichar
}

fn utf8_char_state(input: &[u8], pos: &mut usize, len: &mut usize) -> u32 {
    if *len == 0 {
        return 0;
    }
    let byte = input[*pos];
    *pos += 1;
    *len -= 1;
    if byte & 0x80 == 0 {
        return byte as u32;
    }
    let num_bytes = UTF8_LEN[(byte >> 2) as usize] as usize;
    if num_bytes == 0 {
        return 0xFFFD;
    }
    let mut unichar = (byte & !TOPS[num_bytes - 1]) as u32;
    if *len + 1 < num_bytes {
        *len = 0;
        return 0xFFFD;
    }
    for _ in 1..num_bytes {
        let cont = input[*pos];
        *pos += 1;
        *len -= 1;
        if cont & 0xC0 != 0x80 {
            return 0;
        }
        unichar = (unichar << 6) | (cont & 0x3F) as u32;
    }
    unichar
}

/// Decodes one UTF-16 code point; returns it and the code units consumed.
pub fn utf16_char(input: &[u16]) -> (u32, usize) {
    let mut pos = 0;
    let mut len = input.len() * 2;
    let value = utf16_char_state(input, &mut pos, &mut len);
    (value, pos)
}

/// Decodes one UTF-8 sequence; returns it and the bytes consumed.
pub fn utf8_char(input: &[u8]) -> (u32, usize) {
    let mut pos = 0;
    let mut len = input.len();
    let value = utf8_char_state(input, &mut pos, &mut len);
    (value, pos)
}

/// Encodes one code point as UTF-8; returns the bytes written (1-4).
pub fn to_utf8(unichar: u32, buffer: &mut [u8; 4]) -> usize {
    let unichar = if unichar > 0x10FFFF { 0xFFFD } else { unichar };
    if unichar < 0x80 {
        buffer[0] = unichar as u8;
        return 1;
    }
    if unichar < 0x800 {
        buffer[0] = ((unichar >> 6) | 0xC0) as u8;
        buffer[1] = ((unichar & 0x3F) | 0x80) as u8;
        return 2;
    }
    if unichar < 0x10000 {
        buffer[0] = ((unichar >> 12) | 0xE0) as u8;
        buffer[1] = (((unichar >> 6) & 0x3F) | 0x80) as u8;
        buffer[2] = ((unichar & 0x3F) | 0x80) as u8;
        return 3;
    }
    buffer[0] = ((unichar >> 18) | 0xF0) as u8;
    buffer[1] = (((unichar >> 12) & 0x3F) | 0x80) as u8;
    buffer[2] = (((unichar >> 6) & 0x3F) | 0x80) as u8;
    buffer[3] = ((unichar & 0x3F) | 0x80) as u8;
    4
}

/// Encodes one code point as UTF-16; returns the units written (0-2).
pub fn to_utf16(unichar: u32, buffer: &mut [u16; 2]) -> usize {
    if unichar < 0xD800 {
        buffer[0] = unichar as u16;
        return 1;
    }
    if unichar < 0xE000 {
        return 0;
    }
    if unichar < 0x10000 {
        buffer[0] = unichar as u16;
        return 1;
    }
    if unichar < 0x110000 {
        let value = unichar - 0x10000;
        buffer[0] = 0xD800 | (value >> 10) as u16;
        buffer[1] = 0xDC00 | (value & 0x3FF) as u16;
        return 2;
    }
    0
}

/// Compares UTF-16 and UTF-8 byte slices like the C `utfcmp`.
pub fn utfcmp(utf16: &[u16], utf8: &[u8]) -> i32 {
    let mut pos16 = 0;
    let mut pos8 = 0;
    let mut len16 = utf16.len() * 2;
    let mut len8 = utf8.len();
    let (mut char1, mut char2) = (0u32, 0u32);
    while len16 > 0 && len8 > 0 {
        if char1 < char2 {
            return -1;
        }
        if char1 > char2 {
            return 1;
        }
        char1 = utf16_char_state(utf16, &mut pos16, &mut len16);
        char2 = utf8_char_state(utf8, &mut pos8, &mut len8);
    }
    if len16 == 0 && len8 > 0 {
        return -1;
    }
    if len16 > 0 && len8 == 0 {
        return 1;
    }
    0
}

pub fn utf16_to_utf8(utf16: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut len = utf16.len() * 2;
    while len != 0 {
        let unichar = utf16_char_state(utf16, &mut pos, &mut len);
        let mut buffer = [0u8; 4];
        let bytes = to_utf8(unichar, &mut buffer);
        out.extend_from_slice(&buffer[..bytes]);
    }
    out
}

pub fn utf8_to_utf16(utf8: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut len = utf8.len();
    while len != 0 {
        let unichar = utf8_char_state(utf8, &mut pos, &mut len);
        let mut buffer = [0u16; 2];
        let units = to_utf16(unichar, &mut buffer);
        out.extend_from_slice(&buffer[..units]);
    }
    out
}

pub fn latin1_to_utf8(latin1: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(latin1.len());
    for &byte in latin1 {
        let mut buffer = [0u8; 4];
        let bytes = to_utf8(byte as u32, &mut buffer);
        out.extend_from_slice(&buffer[..bytes]);
    }
    out
}

/// Counts code points in a NUL-terminated UTF-8 string, like the C `utf8strlen`.
pub fn utf8_strlen(string: &[u8]) -> usize {
    let mut size = 0;
    let mut offset = 0;
    while offset < string.len() && string[offset] != 0 {
        let mut num_bytes = 1;
        if string[offset] & 0x80 != 0 {
            num_bytes = UTF8_LEN[(string[offset] >> 2) as usize] as usize;
            if num_bytes == 0 {
                num_bytes = 1;
            } else {
                let mut i = 1;
                while i < num_bytes && offset + i < string.len() {
                    if string[offset + i] & 0xC0 != 0x80 {
                        break;
                    }
                    i += 1;
                }
                num_bytes = i;
            }
        }
        offset += num_bytes;
        size += 1;
    }
    size
}

pub fn hex_digit(digit: u8) -> i32 {
    match digit {
        b'0'..=b'9' => (digit - b'0') as i32,
        b'a'..=b'f' => (digit - b'a' + 10) as i32,
        b'A'..=b'F' => (digit - b'A' + 10) as i32,
        _ => -1,
    }
}

fn parse_hex(line: &[u8], digits: usize) -> Option<(u32, usize)> {
    if line.len() < digits {
        return None;
    }
    let mut value = 0u32;
    for &digit in &line[..digits] {
        let nybble = hex_digit(digit);
        if nybble < 0 {
            return None;
        }
        value = (value << 4) | nybble as u32;
    }
    Some((value, digits))
}

pub fn hex32(line: &[u8]) -> Option<(u32, usize)> {
    parse_hex(line, 8)
}

pub fn hex24(line: &[u8]) -> Option<(u32, usize)> {
    parse_hex(line, 6)
}

pub fn hex16(line: &[u8]) -> Option<(u16, usize)> {
    parse_hex(line, 4).map(|(value, used)| (value as u16, used))
}

pub fn hex12(line: &[u8]) -> Option<(u16, usize)> {
    parse_hex(line, 3).map(|(value, used)| (value as u16, used))
}

pub fn hex8(line: &[u8]) -> Option<(u8, usize)> {
    parse_hex(line, 2).map(|(value, used)| (value as u8, used))
}

pub fn hex4(line: &[u8]) -> Option<(u8, usize)> {
    parse_hex(line, 1).map(|(value, _)| (value as u8, 0))
}

pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

/// Trims trailing ASCII whitespace, like the in-place C `rtrim`.
pub fn rtrim(string: &[u8]) -> &[u8] {
    let mut end = string.len();
    while end > 0 && is_space(string[end - 1]) {
        end -= 1;
    }
    &string[..end]
}

/// Parses a quoted string into at most `parsed_len` bytes, like `parseQuotedString`.
pub fn parse_quoted_string(unparsed: &[u8], parsed_len: usize) -> Option<Vec<u8>> {
    if unparsed.is_empty() {
        return None;
    }
    let start = match unparsed[0] {
        b'"' | b'\'' => unparsed[0],
        _ => return None,
    };
    let mut parsed = Vec::with_capacity(parsed_len);
    let mut escaped = false;
    for &byte in &unparsed[1..] {
        if parsed.len() >= parsed_len {
            break;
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

/// Case-sensitive wildcard match with `*` (any sequence), like the C `wildcard`.
pub fn wildcard(search: &[u8], string: &[u8]) -> bool {
    fn inner(mut search: &[u8], mut string: &[u8]) -> bool {
        loop {
            if search.first() == Some(&b'*') {
                while search.first() == Some(&b'*') {
                    search = &search[1..];
                }
                if search.is_empty() {
                    return true;
                }
                let mut index = 0;
                while index < string.len() {
                    if string[index] == search[0] && inner(search, &string[index..]) {
                        return true;
                    }
                    index += 1;
                }
                return false;
            } else if search.is_empty() {
                return string.is_empty();
            } else if string.is_empty() || string[0] != search[0] {
                return false;
            } else {
                search = &search[1..];
                string = &string[1..];
            }
        }
    }
    inner(search, string)
}
