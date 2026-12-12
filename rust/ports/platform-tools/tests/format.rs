//! Differential tests for C `%g` formatting.

use std::ffi::{CStr, c_char};
use std::fmt::Write;

use platform_tools::format_g;

unsafe extern "C" {
    fn oracle_format_g(value: f64, out: *mut c_char, size: usize);
}

fn c_format_g(value: f64) -> String {
    let mut buffer = [0 as c_char; 64];
    // SAFETY: the oracle writes a NUL-terminated string into the buffer.
    unsafe {
        oracle_format_g(value, buffer.as_mut_ptr(), buffer.len());
        CStr::from_ptr(buffer.as_ptr())
            .to_string_lossy()
            .into_owned()
    }
}

const VALUES: &[f64] = &[
    0.0,
    -0.0,
    1.0,
    -1.0,
    1.5,
    -1.5,
    1.0 / 3.0,
    2.0 / 3.0,
    59.94,
    60.0,
    123_456.0,
    123_456.7,
    999_999.5,
    1_000_000.0,
    0.0001,
    0.000_01,
    1e-10,
    1e10,
    1e100,
    1e-100,
    std::f64::consts::PI,
    123_456_789.0,
    f64::MAX,
    5.0e-324,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
];

#[test]
fn matches_the_c_library() {
    let mut failures = String::new();
    for &value in VALUES {
        let expected = c_format_g(value);
        let actual = format_g(value, 6);
        if expected != actual {
            writeln!(
                failures,
                "value {value:?}: C {expected:?} != Rust {actual:?}"
            )
            .unwrap();
        }
    }
    assert!(failures.is_empty(), "{failures}");
}
