//! GBK to UTF-8 decoding, matching `gbkToUtf8` in `src/util/string.c`.
//!
//! The 16-bit Unicode table is extracted from `src/util/gbk-table.c` at build time, so
//! the port always decodes with the same table as the C original.

include!(concat!(env!("OUT_DIR"), "/gbk_table.rs"));

/// Decodes GBK bytes into UTF-8, including the C function's treatment of a `0x81` lead
/// byte as "no pending lead byte" (`gbk1` is a byte offset and zero doubles as the empty
/// state).
pub fn gbk_to_utf8(gbk: &[u8]) -> Vec<u8> {
    let mut utf8 = Vec::with_capacity(gbk.len());
    let mut buffer = [0u8; 4];
    let mut gbk1 = 0u8;
    for &byte in gbk {
        let unichar;
        if gbk1 == 0 && byte & 0x80 == 0 {
            unichar = byte as u32;
        } else if gbk1 != 0 {
            let gbk2 = byte;
            unichar = if gbk2 >= 0x40 && gbk2 != 0xFF {
                let index = gbk1 as usize * 0xBF + gbk2 as usize - 0x40;
                GBK_UNICODE_TABLE.get(index).copied().unwrap_or(0xFFFD) as u32
            } else {
                0xFFFD
            };
            gbk1 = 0;
        } else if byte == 0xFF {
            unichar = 0xFFFD;
        } else if byte == 0x80 {
            // Euro sign.
            unichar = 0x20AC;
        } else {
            gbk1 = byte.wrapping_sub(0x81);
            continue;
        }

        let length = super::unicode::to_utf8(unichar, &mut buffer);
        utf8.extend_from_slice(&buffer[..length]);
    }
    utf8
}
