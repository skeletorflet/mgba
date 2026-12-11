//! Differential test for `format_g` against `ftostr_u`.

use mgba_util::formatting::format_g;

unsafe extern "C" {
    fn oracle_ftostr_u(value: f32, out: *mut u8, cap: usize) -> i32;
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 as u32
    }
}

#[test]
fn float_format_matches_c() {
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let mut values: Vec<f32> = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        1.5,
        0.1,
        0.0001,
        0.00001,
        999_999.5,
        1_000_000.0,
        f32::MIN,
        f32::MAX,
        f32::MIN_POSITIVE,
    ];
    for _ in 0..20_000 {
        let value = f32::from_bits(rng.next());
        if value.is_finite() {
            values.push(value);
        }
    }

    for value in values {
        let mut buffer = [0u8; 64];
        let len = unsafe { oracle_ftostr_u(value, buffer.as_mut_ptr(), buffer.len()) };
        assert!(len > 0);
        let expected = std::str::from_utf8(&buffer[..len as usize]).unwrap();
        assert_eq!(format_g(value), expected, "value {value:?}");
    }
}
