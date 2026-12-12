//! Differential tests for the libc conversions the option handlers use.

use std::ffi::{CString, c_int, c_ulong};

use platform_tools::headless::parse_swi;
use platform_tools::numbers::strtoul10;

unsafe extern "C" {
    fn oracle_strtoul10(text: *const std::ffi::c_char, error_out: *mut c_int) -> c_ulong;
    fn oracle_parse_swi(text: *const std::ffi::c_char, out: *mut c_int) -> c_int;
}

static STRTOUL_INPUTS: &[&str] = &[
    "",
    "0",
    "42",
    " 42x",
    "+7",
    "-1",
    "-42",
    "12abc",
    "4294967295",
    "4294967296",
    "-4294967295",
    "-4294967296",
    "18446744073709551615",
    "18446744073709551616",
    "999999999999999999999999",
    "abc",
    "   ",
];

static SWI_INPUTS: &[&str] = &[
    "",
    "0",
    "3",
    "0x10",
    "0X1f",
    "010",
    "255",
    "256",
    "-1",
    "+4",
    "0x",
    "08",
    " 3",
    "3x",
    "abc",
    " ",
    "0b10",
    "99999999999999999999",
    "-2147483648",
    "-2147483649",
    "-9223372036854775808",
    "-9223372036854775809",
];

#[test]
fn strtoul10_matches_c() {
    for &text in STRTOUL_INPUTS {
        let c_text = CString::new(text).expect("no NUL");
        let mut error = 0;
        // SAFETY: valid NUL-terminated string and out pointer.
        let expected = unsafe { oracle_strtoul10(c_text.as_ptr(), &mut error) } as u64;
        let (actual, errno_clear) = strtoul10(text);
        assert_eq!(actual, expected, "value for {text:?}");
        assert_eq!(errno_clear, error == 0, "errno for {text:?}");
    }
}

#[test]
fn parse_swi_matches_c() {
    for &text in SWI_INPUTS {
        let c_text = CString::new(text).expect("no NUL");
        let mut value = 0;
        // SAFETY: valid NUL-terminated string and out pointer.
        let expected = unsafe { oracle_parse_swi(c_text.as_ptr(), &mut value) } == 1;
        let actual = parse_swi(text);
        assert_eq!(actual.is_some(), expected, "acceptance for {text:?}");
        if expected {
            assert_eq!(actual, Some(value), "value for {text:?}");
        }
    }
}
