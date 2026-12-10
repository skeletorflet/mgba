//! The Rust port of `src/util/hash.c`: MurmurHash3 x86_32, byte for byte.

#![forbid(unsafe_code)]

const C1: u32 = 0xcc9e_2d51;
const C2: u32 = 0x1b87_3593;

fn fmix32(mut h: u32) -> u32 {
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

/// Port of `uint32_t hash32(const void* key, size_t len, uint32_t seed)`.
pub fn hash32(key: &[u8], seed: u32) -> u32 {
    let mut h1 = seed;

    let (blocks, tail) = key.as_chunks::<4>();
    for block in blocks {
        let mut k1 = u32::from_le_bytes(*block);
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);

        h1 ^= k1;
        h1 = h1.rotate_left(13);
        h1 = h1.wrapping_mul(5).wrapping_add(0xe654_6b64);
    }

    if !tail.is_empty() {
        let mut k1 = tail[0] as u32;
        if tail.len() > 1 {
            k1 ^= (tail[1] as u32) << 8;
        }
        if tail.len() > 2 {
            k1 ^= (tail[2] as u32) << 16;
        }
        k1 = k1.wrapping_mul(C1);
        k1 = k1.rotate_left(15);
        k1 = k1.wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= key.len() as u32;
    fmix32(h1)
}
