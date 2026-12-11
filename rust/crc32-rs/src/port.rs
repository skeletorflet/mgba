//! The Rust port of `src/util/crc32.c`'s `doCrc32` (CRC-32/ISO-HDLC, polynomial 0xEDB88320).
//!
//! The C implementation keeps a 256-entry table built by Gary S. Brown; this generates the
//! same table at compile time, so the port stays dependency-free.

#![forbid(unsafe_code)]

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

#[allow(non_snake_case)]
/// Port of `uint32_t doCrc32(const void* buf, size_t size)`, the CRC-32 of `buf`.
pub fn crc32(initial: u32, buf: &[u8]) -> u32 {
    let mut crc = !initial;
    for &byte in buf {
        crc = TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

#[allow(non_snake_case)]
pub fn doCrc32(buf: &[u8]) -> u32 {
    crc32(0, buf)
}

#[cfg(test)]
mod tests {
    use super::doCrc32;

    #[test]
    fn matches_known_vectors() {
        assert_eq!(doCrc32(b""), 0x0000_0000);
        assert_eq!(doCrc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            doCrc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }
}
