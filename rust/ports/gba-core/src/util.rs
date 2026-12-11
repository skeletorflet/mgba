//! Small utilities `gba.c`/`core.c` use from `mgba-util`.

/// Standard IEEE CRC-32 (`crc32.c`), used for the ROM checksum and the BIOS logo check.
///
/// The C implementation is a reflected table-driven CRC with polynomial `0xEDB88320`
/// (inherited from zlib). This is the same function `doCrc32` computes.
#[must_use]
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// `toPow2`: the next power of two at or above `bits`, zero for zero.
#[must_use]
pub const fn to_pow2(bits: u32) -> u32 {
    if bits == 0 {
        0
    } else {
        bits.next_power_of_two()
    }
}

/// `popcount32`.
#[must_use]
pub const fn popcount32(bits: u32) -> u32 {
    bits.count_ones()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_ieee_reference() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn pow2_and_popcount() {
        assert_eq!(to_pow2(0), 0);
        assert_eq!(to_pow2(1), 1);
        assert_eq!(to_pow2(0x1_0000), 0x1_0000);
        assert_eq!(to_pow2(0x1_0001), 0x2_0000);
        assert_eq!(popcount32(0x8000), 1);
        assert_eq!(popcount32(0x8001), 2);
    }
}
