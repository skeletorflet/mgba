//! Differential tests: the Rust ports against the C originals in `src/util/`.

use mgba_util::md5;
use mgba_util::sha1;

unsafe extern "C" {
    fn oracle_md5(data: *const u8, len: usize, out: *mut u8);
    fn oracle_sha1(data: *const u8, len: usize, out: *mut u8);
}

fn oracle_md5_of(data: &[u8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    // SAFETY: `out` is 16 writable bytes and `data`/`len` describe a readable slice.
    unsafe { oracle_md5(data.as_ptr(), data.len(), out.as_mut_ptr()) };
    out
}

fn oracle_sha1_of(data: &[u8]) -> [u8; 20] {
    let mut out = [0u8; 20];
    // SAFETY: `out` is 20 writable bytes and `data`/`len` describe a readable slice.
    unsafe { oracle_sha1(data.as_ptr(), data.len(), out.as_mut_ptr()) };
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u8
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next()).collect()
    }
}

#[test]
fn known_vectors() {
    assert_eq!(hex(&md5::digest(b"")), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(
        hex(&md5::digest(b"abc")),
        "900150983cd24fb0d6963f7d28e17f72"
    );
    assert_eq!(
        hex(&md5::digest(b"message digest")),
        "f96b697d7cb7938d525a2f31aaf161d0"
    );

    assert_eq!(
        hex(&sha1::digest(b"")),
        "da39a3ee5e6b4b0d3255bfef95601890afd80709"
    );
    assert_eq!(
        hex(&sha1::digest(b"abc")),
        "a9993e364706816aba3e25717850c26c9cd0d89d"
    );
    assert_eq!(
        hex(&sha1::digest(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
    );
}

#[test]
fn md5_matches_c_original() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for len in 0..=600 {
        let input = rng.bytes(len);
        assert_eq!(
            md5::digest(&input).to_vec(),
            oracle_md5_of(&input).to_vec(),
            "md5 mismatch at length {len}"
        );
    }
    for len in [1024, 4096, 65_535] {
        let input = rng.bytes(len);
        assert_eq!(
            md5::digest(&input).to_vec(),
            oracle_md5_of(&input).to_vec(),
            "md5 mismatch at length {len}"
        );
    }
}

#[test]
fn sha1_matches_c_original() {
    let mut rng = Rng(0xD1B5_4A32_D192_ED03);
    for len in 0..=600 {
        let input = rng.bytes(len);
        assert_eq!(
            sha1::digest(&input).to_vec(),
            oracle_sha1_of(&input).to_vec(),
            "sha1 mismatch at length {len}"
        );
    }
    for len in [1024, 4096, 65_535] {
        let input = rng.bytes(len);
        assert_eq!(
            sha1::digest(&input).to_vec(),
            oracle_sha1_of(&input).to_vec(),
            "sha1 mismatch at length {len}"
        );
    }
}

#[test]
fn streaming_updates_match_one_shot() {
    let mut rng = Rng(0x0123_4567_89AB_CDEF);
    let input = rng.bytes(10_000);

    let mut md5_state = md5::Md5::new();
    let mut sha1_state = sha1::Sha1::new();
    for chunk in input.chunks(7) {
        md5_state.update(chunk);
        sha1_state.update(chunk);
    }

    assert_eq!(md5_state.finalize(), oracle_md5_of(&input));
    assert_eq!(sha1_state.finalize(), oracle_sha1_of(&input));
}
