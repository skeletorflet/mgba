//! UTF-8/16/32 conversions, ported from `src/util/string.c`.
//!
//! The C functions take a pointer and a remaining byte count and advance both; this port
//! keeps the same state machine (including the truncation handling: an incomplete
//! sequence consumes the rest of the input and yields U+FFFD) and exposes slice-based
//! wrappers. Bulk converters return the converted data without the C NUL terminator.

const UTF8_LEN: [u8; 0x40] = {
    let mut table = [0u8; 0x40];
    let mut i = 0;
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

/// `utf8Char`: decodes one code point, returning it and the bytes consumed.
pub fn utf8_char(input: &[u8]) -> (u32, usize) {
    let mut position = 0;
    let mut length = input.len();
    let value = utf8_char_state(input, &mut position, &mut length);
    // An incomplete sequence sets the remaining length to zero, consuming the rest of
    // the input even though the cursor only advanced by the bytes it inspected.
    (value, input.len() - length)
}

/// `utf16Char`: decodes one code point, returning it and the code units consumed.
pub fn utf16_char(input: &[u16]) -> (u32, usize) {
    let mut position = 0;
    let total = input.len() * 2;
    let mut length = total;
    let value = utf16_char_state(input, &mut position, &mut length);
    (value, (total - length) / 2)
}

/// `toUtf8`: encodes one code point, returning the number of bytes written.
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

/// `toUtf16`: encodes one code point, returning the number of units written.
///
/// Returns 0 for orphan surrogates and code points above U+10FFFF.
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

/// `utf16to8`: decodes UTF-16 and encodes UTF-8.
pub fn utf16_to_utf8(utf16: &[u16]) -> Vec<u8> {
    let mut output = Vec::with_capacity(utf16.len() * 2);
    let mut position = 0;
    let mut length = utf16.len() * 2;
    let mut buffer = [0u8; 4];
    while length > 0 {
        let unichar = utf16_char_state(utf16, &mut position, &mut length);
        let size = to_utf8(unichar, &mut buffer);
        output.extend_from_slice(&buffer[..size]);
    }
    output
}

/// `utf8to16`: decodes UTF-8 and encodes UTF-16.
pub fn utf8_to_utf16(utf8: &[u8]) -> Vec<u16> {
    let mut output = Vec::with_capacity(utf8.len());
    let mut position = 0;
    let mut length = utf8.len();
    let mut buffer = [0u16; 2];
    while length > 0 {
        let unichar = utf8_char_state(utf8, &mut position, &mut length);
        let size = to_utf16(unichar, &mut buffer);
        output.extend_from_slice(&buffer[..size]);
    }
    output
}

/// `latin1ToUtf8`: maps every byte to the same code point.
pub fn latin1_to_utf8(latin1: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(latin1.len());
    let mut buffer = [0u8; 4];
    for &byte in latin1 {
        let size = to_utf8(byte as u32, &mut buffer);
        output.extend_from_slice(&buffer[..size]);
    }
    output
}

/// `utf8strlen`: counts code points up to the first NUL, like C walking the string.
pub fn utf8_strlen(string: &[u8]) -> usize {
    let mut size = 0;
    let mut position = 0;
    while position < string.len() && string[position] != 0 {
        let mut num_bytes = 1;
        if string[position] & 0x80 != 0 {
            num_bytes = UTF8_LEN[(string[position] >> 2) as usize] as usize;
            if num_bytes == 0 {
                num_bytes = 1;
            } else {
                let mut i = 1;
                while i < num_bytes {
                    let next = string.get(position + i).copied().unwrap_or(0);
                    if next & 0xC0 != 0x80 {
                        break;
                    }
                    i += 1;
                }
                num_bytes = i;
            }
        }
        position += num_bytes;
        size += 1;
    }
    size
}

/// `utfcmp`: compares a UTF-16 and a UTF-8 string by code point.
pub fn utfcmp(utf16: &[u16], utf8: &[u8]) -> i32 {
    let mut position16 = 0;
    let mut position8 = 0;
    let mut length16 = utf16.len() * 2;
    let mut length8 = utf8.len();
    let (mut char1, mut char2) = (0u32, 0u32);
    while length16 > 0 && length8 > 0 {
        if char1 < char2 {
            return -1;
        }
        if char1 > char2 {
            return 1;
        }
        char1 = utf16_char_state(utf16, &mut position16, &mut length16);
        char2 = utf8_char_state(utf8, &mut position8, &mut length8);
    }
    if length16 == 0 && length8 > 0 {
        return -1;
    }
    if length16 > 0 && length8 == 0 {
        return 1;
    }
    0
}

fn utf16_char_state(input: &[u16], position: &mut usize, length: &mut usize) -> u32 {
    if *length < 2 {
        *length = 0;
        return 0;
    }
    let mut unichar = input[*position] as u32;
    *position += 1;
    *length -= 2;
    if !(0xD800..0xE000).contains(&unichar) {
        return unichar;
    }
    if *length < 2 {
        *length = 0;
        return 0;
    }
    let high = unichar as u16;
    let low = input[*position];
    *position += 1;
    *length -= 2;
    if high >= 0xDC00 {
        return 0;
    }
    if !(0xDC00..0xE000).contains(&low) {
        return 0;
    }
    unichar = ((high as u32 - 0xD800) << 10) + (low as u32 - 0xDC00) + 0x10000;
    unichar
}

fn utf8_char_state(input: &[u8], position: &mut usize, length: &mut usize) -> u32 {
    if *length == 0 {
        return 0;
    }
    let mut byte = input[*position];
    *length -= 1;
    *position += 1;
    if byte & 0x80 == 0 {
        return byte as u32;
    }
    let num_bytes = UTF8_LEN[(byte >> 2) as usize] as usize;
    if num_bytes == 0 {
        return 0xFFFD;
    }
    let mut unichar = (byte & !TOPS[num_bytes - 1]) as u32;
    if *length + 1 < num_bytes {
        *length = 0;
        return 0xFFFD;
    }
    for _ in 1..num_bytes {
        unichar <<= 6;
        byte = input[*position];
        *length -= 1;
        *position += 1;
        if byte & 0xC0 != 0x80 {
            return 0;
        }
        unichar |= (byte & 0x3F) as u32;
    }
    unichar
}
