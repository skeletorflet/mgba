//! Differential tests for the string ports against `src/util/string.c`.

use mgba_util::string::{
    endswith, hex4, hex16, hex32, latin1_to_utf8, parse_quoted_string, rtrim, startswith, strnrstr,
    to_utf8, to_utf16, utf8_char, utf8_strlen, utf8_to_utf16, utf16_char, utf16_to_utf8, utfcmp,
    wildcard,
};

unsafe extern "C" {
    fn oracle_utf8_char(data: *const u8, len: usize, consumed: *mut usize) -> u32;
    fn oracle_utf16_char(data: *const u16, units: usize, consumed: *mut usize) -> u32;
    fn oracle_to_utf8(unichar: u32, out: *mut u8) -> usize;
    fn oracle_to_utf16(unichar: u32, out: *mut u16) -> usize;
    fn oracle_utfcmp(utf16: *const u16, units: usize, utf8: *const u8, len: usize) -> i32;
    fn oracle_utf16to8(
        utf16: *const u16,
        units: usize,
        out: *mut u8,
        cap: usize,
        outlen: *mut usize,
    ) -> i32;
    fn oracle_utf8to16(
        utf8: *const u8,
        len: usize,
        out: *mut u16,
        cap_units: usize,
        outunits: *mut usize,
    ) -> i32;
    fn oracle_latin1_to_utf8(
        latin1: *const u8,
        len: usize,
        out: *mut u8,
        cap: usize,
        outlen: *mut usize,
    ) -> i32;
    fn oracle_utf8strlen(data: *const u8, len: usize) -> usize;
    fn oracle_startswith(
        string: *const u8,
        string_len: usize,
        start: *const u8,
        start_len: usize,
    ) -> i32;
    fn oracle_endswith(string: *const u8, string_len: usize, end: *const u8, end_len: usize)
    -> i32;
    fn oracle_strnrstr(
        haystack: *const u8,
        haystack_len: usize,
        needle: *const u8,
        needle_len: usize,
        len: usize,
    ) -> i64;
    fn oracle_parse_quoted(
        data: *const u8,
        len: usize,
        parsed_len: usize,
        out: *mut u8,
        cap: usize,
        outlen: *mut usize,
    ) -> i32;
    fn oracle_wildcard(
        search: *const u8,
        search_len: usize,
        string: *const u8,
        string_len: usize,
    ) -> i32;
    fn oracle_rtrim(
        data: *const u8,
        len: usize,
        out: *mut u8,
        cap: usize,
        outlen: *mut usize,
    ) -> i32;
    fn oracle_hex32(line: *const u8, len: usize, out: *mut u32, consumed: *mut usize) -> i32;
    fn oracle_hex16(line: *const u8, len: usize, out: *mut u16, consumed: *mut usize) -> i32;
    fn oracle_hex4(line: *const u8, len: usize, out: *mut u8, consumed: *mut usize) -> i32;
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }

    fn range(&mut self, max: usize) -> usize {
        if max == 0 {
            0
        } else {
            self.next() as usize % max
        }
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }

    fn units(&mut self, len: usize) -> Vec<u16> {
        (0..len).map(|_| self.next() as u16).collect()
    }

    fn ascii(&mut self, len: usize, alphabet: &[u8]) -> Vec<u8> {
        (0..len)
            .map(|_| alphabet[self.range(alphabet.len())])
            .collect()
    }
}

fn encode_utf8(codepoint: u32) -> Vec<u8> {
    let mut buffer = [0u8; 4];
    let len = to_utf8(codepoint, &mut buffer);
    buffer[..len].to_vec()
}

fn encode_utf16(codepoint: u32) -> Vec<u16> {
    let mut buffer = [0u16; 2];
    let len = to_utf16(codepoint, &mut buffer);
    buffer[..len].to_vec()
}

fn random_codepoint(rng: &mut Rng) -> u32 {
    loop {
        let value = rng.next();
        if value == 0 || (0xD800..0xE000).contains(&value) || value > 0x10FFFF {
            continue;
        }
        return value;
    }
}

#[test]
fn utf_helpers_match_c() {
    let mut rng = Rng(0x1122_3344_5566_7788);
    for _ in 0..2000 {
        let len = rng.range(9);
        let bytes = rng.bytes(len);
        let (value, consumed) = utf8_char(&bytes);
        let mut c_consumed = 0;
        let c_value = unsafe { oracle_utf8_char(bytes.as_ptr(), len, &mut c_consumed) };
        assert_eq!((value, consumed), (c_value, c_consumed), "bytes {bytes:?}");

        let n = rng.range(5);
        let units = rng.units(n);
        let (value, consumed) = utf16_char(&units);
        let mut c_consumed = 0;
        let c_value = unsafe { oracle_utf16_char(units.as_ptr(), units.len(), &mut c_consumed) };
        assert_eq!((value, consumed), (c_value, c_consumed), "units {units:?}");
    }

    for _ in 0..5000 {
        let codepoint = rng.next();
        let mut buffer = [0u8; 4];
        let len = to_utf8(codepoint, &mut buffer);
        let mut c_buffer = [0u8; 4];
        let c_len = unsafe { oracle_to_utf8(codepoint, c_buffer.as_mut_ptr()) };
        assert_eq!((len, buffer), (c_len, c_buffer), "utf8 of {codepoint:#x}");

        let mut buffer = [0u16; 2];
        let len = to_utf16(codepoint, &mut buffer);
        let mut c_buffer = [0u16; 2];
        let c_len = unsafe { oracle_to_utf16(codepoint, c_buffer.as_mut_ptr()) };
        assert_eq!((len, buffer), (c_len, c_buffer), "utf16 of {codepoint:#x}");
    }
}

#[test]
fn conversions_match_c() {
    // One code point at a time: the C growth logic is safe there and every path is compared.
    let mut rng = Rng(0xDEAD_BEEF_CAFE_1234);
    for _ in 0..8000 {
        let codepoint = random_codepoint(&mut rng);
        let utf16 = encode_utf16(codepoint);
        let expected = utf16_to_utf8(&utf16);
        let mut out = vec![0u8; expected.len() + 8];
        let mut outlen = 0;
        let ok = unsafe {
            oracle_utf16to8(
                utf16.as_ptr(),
                utf16.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut outlen,
            )
        };
        assert_eq!(ok, 1);
        assert_eq!(expected, out[..outlen], "utf16to8 {codepoint:#x}");

        let utf8 = encode_utf8(codepoint);
        let expected = utf8_to_utf16(&utf8);
        let mut out = vec![0u16; expected.len() + 8];
        let mut outunits = 0;
        let ok = unsafe {
            oracle_utf8to16(
                utf8.as_ptr(),
                utf8.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut outunits,
            )
        };
        assert_eq!(ok, 1);
        assert_eq!(expected, out[..outunits], "utf8to16 {codepoint:#x}");
    }

    // Multi-code-point sequences: the C versions overflow their buffer when the total grows by
    // more than their single doubling (a 1-unit UTF-16 code point followed by an astral one,
    // for example), so verify these by round-trip instead of against the corrupting output.
    for _ in 0..300 {
        let codepoints: Vec<u32> = (0..rng.range(20))
            .map(|_| random_codepoint(&mut rng))
            .collect();
        let utf16: Vec<u16> = codepoints.iter().flat_map(|&c| encode_utf16(c)).collect();
        let utf8 = utf16_to_utf8(&utf16);
        assert_eq!(utf8_to_utf16(&utf8), utf16);

        let utf8: Vec<u8> = codepoints.iter().flat_map(|&c| encode_utf8(c)).collect();
        let utf16 = utf8_to_utf16(&utf8);
        assert_eq!(utf16_to_utf8(&utf16), utf8);
    }

    let latin1: Vec<u8> = (1..=255).collect();
    let expected = latin1_to_utf8(&latin1);
    let mut out = vec![0u8; expected.len() + 16];
    let mut outlen = 0;
    let ok = unsafe {
        oracle_latin1_to_utf8(
            latin1.as_ptr(),
            latin1.len(),
            out.as_mut_ptr(),
            out.len(),
            &mut outlen,
        )
    };
    assert_eq!(ok, 1);
    assert_eq!(&expected, &out[..outlen]);
}

#[test]
fn comparison_and_length_match_c() {
    let mut rng = Rng(0x0BAD_F00D_1234_5678);
    for _ in 0..1000 {
        let n = rng.range(6);
        let units = rng.units(n);
        let n = rng.range(12);
        let bytes = rng.bytes(n);
        assert_eq!(utfcmp(&units, &bytes), unsafe {
            oracle_utfcmp(units.as_ptr(), units.len(), bytes.as_ptr(), bytes.len())
        });

        let n = rng.range(24);
        let data = rng.bytes(n);
        assert_eq!(utf8_strlen(&data), unsafe {
            oracle_utf8strlen(data.as_ptr(), data.len())
        });
    }
}

#[test]
fn predicates_match_c() {
    let mut rng = Rng(0xFEED_FACE_8765_4321);
    let alphabet = b"abcXYZ019_/.";
    for _ in 0..2000 {
        let n = rng.range(10);
        let string = rng.ascii(n, alphabet);
        let n = rng.range(5);
        let other = rng.ascii(n, alphabet);
        assert_eq!(startswith(&string, &other), unsafe {
            oracle_startswith(string.as_ptr(), string.len(), other.as_ptr(), other.len()) != 0
        });
        assert_eq!(endswith(&string, &other), unsafe {
            oracle_endswith(string.as_ptr(), string.len(), other.as_ptr(), other.len()) != 0
        });

        let n = 1 + rng.range(3);
        let needle = rng.ascii(n, alphabet);
        let len = rng.range(string.len() + 1);
        let result = strnrstr(&string, &needle, len);
        let c_result = unsafe {
            oracle_strnrstr(
                string.as_ptr(),
                string.len(),
                needle.as_ptr(),
                needle.len(),
                len,
            )
        };
        assert_eq!(result.map(|i| i as i64).unwrap_or(-1), c_result);

        let n = rng.range(8);
        let haystack = rng.ascii(n, b"ab*");
        let n = rng.range(6);
        let needle = rng.ascii(n, b"ab*");
        assert_eq!(wildcard(&needle, &haystack), unsafe {
            oracle_wildcard(
                needle.as_ptr(),
                needle.len(),
                haystack.as_ptr(),
                haystack.len(),
            ) != 0
        });

        let n = rng.range(8);
        let padded = rng.ascii(n, b"ab \t\n");
        let trimmed = rtrim(&padded);
        let mut out = vec![0u8; padded.len() + 1];
        let mut outlen = 0;
        let ok = unsafe {
            oracle_rtrim(
                padded.as_ptr(),
                padded.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut outlen,
            )
        };
        assert_eq!(ok, 1);
        assert_eq!(trimmed, &out[..outlen]);
    }
}

#[test]
fn hex_matches_c() {
    let mut rng = Rng(0x3141_5926_5358_9793);
    let alphabet = b"0123456789abcdefABCDEFxyz";
    for _ in 0..5000 {
        let n = rng.range(12);
        let line = rng.ascii(n, alphabet);

        let mut c_value = 0u32;
        let mut c_used = 0;
        let c_ok = unsafe { oracle_hex32(line.as_ptr(), line.len(), &mut c_value, &mut c_used) };
        assert_eq!(
            hex32(&line),
            (c_ok != 0).then_some((c_value, c_used)),
            "hex32 {line:?}"
        );

        let mut c_value = 0u16;
        let c_ok = unsafe { oracle_hex16(line.as_ptr(), line.len(), &mut c_value, &mut c_used) };
        assert_eq!(
            hex16(&line),
            (c_ok != 0).then_some((c_value, c_used)),
            "hex16 {line:?}"
        );

        let mut c_value = 0u8;
        let c_ok = unsafe { oracle_hex4(line.as_ptr(), line.len(), &mut c_value, &mut c_used) };
        assert_eq!(
            hex4(&line),
            (c_ok != 0).then_some((c_value, c_used)),
            "hex4 {line:?}"
        );
    }
}

#[test]
fn quoted_strings_match_c() {
    let mut rng = Rng(0x2718_2818_2845_9045);
    let alphabet = b"\"'\\nrt abc";
    for parsed_len in 0..8 {
        for _ in 0..2000 {
            let n = rng.range(12);
            let input = rng.ascii(n, alphabet);
            let result = parse_quoted_string(&input, parsed_len);
            let mut out = vec![0u8; parsed_len + 1];
            let mut outlen = 0;
            let code = unsafe {
                oracle_parse_quoted(
                    input.as_ptr(),
                    input.len(),
                    parsed_len,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut outlen,
                )
            };
            let expected = (code >= 0).then_some(&out[..outlen]);
            assert_eq!(
                result.as_deref(),
                expected,
                "input {input:?}, parsed_len {parsed_len}"
            );
            if let Some(expected) = expected {
                assert_eq!(code as usize, expected.len());
            }
        }
    }
}
