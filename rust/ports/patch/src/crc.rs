//! CRC-32/ISO-HDLC, matching `doCrc32` and `crc32` from `src/util/crc32.c`.

/// The feedback table from `src/util/crc32.c`, generated at compile time.
const fn table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

static TABLE: [u32; 256] = table();

/// Incrementally update a CRC-32, equivalent to C `crc32(crc, buf, size)`.
pub(crate) fn crc32(crc: u32, data: &[u8]) -> u32 {
    let mut value = !crc;
    for &byte in data {
        value = TABLE[((value ^ u32::from(byte)) & 0xFF) as usize] ^ (value >> 8);
    }
    !value
}

/// Equivalent to C `doCrc32(buf, size)`.
pub(crate) fn do_crc32(data: &[u8]) -> u32 {
    crc32(0, data)
}
