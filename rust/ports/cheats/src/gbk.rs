//! GBK to UTF-8 conversion, matching `gbkToUtf8` in `src/util/string.c`.

include!(concat!(env!("OUT_DIR"), "/gbk_table.rs"));

fn to_utf8(unichar: u32, out: &mut Vec<u8>) {
    let unichar = if unichar > 0x10FFFF { 0xFFFD } else { unichar };
    if unichar < 0x80 {
        out.push(unichar as u8);
    } else if unichar < 0x800 {
        out.push(((unichar >> 6) | 0xC0) as u8);
        out.push(((unichar & 0x3F) | 0x80) as u8);
    } else if unichar < 0x10000 {
        out.push(((unichar >> 12) | 0xE0) as u8);
        out.push((((unichar >> 6) & 0x3F) | 0x80) as u8);
        out.push(((unichar & 0x3F) | 0x80) as u8);
    } else {
        out.push(((unichar >> 18) | 0xF0) as u8);
        out.push((((unichar >> 12) & 0x3F) | 0x80) as u8);
        out.push((((unichar >> 6) & 0x3F) | 0x80) as u8);
        out.push(((unichar & 0x3F) | 0x80) as u8);
    }
}

/// Converts GBK bytes to UTF-8, reproducing the C state machine byte for byte.
pub(crate) fn gbk_to_utf8(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut gbk1: u8 = 0;
    for &byte in input {
        let unichar;
        if gbk1 == 0 && byte & 0x80 == 0 {
            unichar = u32::from(byte);
        } else if gbk1 != 0 {
            let gbk2 = byte;
            if gbk2 >= 0x40 && gbk2 != 0xFF {
                let index = usize::from(gbk1) * 0xBF + usize::from(gbk2) - 0x40;
                unichar = u32::from(GBK_UNICODE_TABLE.get(index).copied().unwrap_or(0xFFFD));
            } else {
                unichar = 0xFFFD;
            }
            gbk1 = 0;
        } else if byte == 0xFF {
            unichar = 0xFFFD;
        } else if byte == 0x80 {
            unichar = 0x20AC;
        } else {
            gbk1 = byte.wrapping_sub(0x81);
            continue;
        }
        to_utf8(unichar, &mut out);
    }
    out
}
