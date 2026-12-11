//! `ftostr_u`, ported from `src/util/formatting.c`.
//!
//! C formats with `snprintf("%.*g", FLT_DIG, f)` in the C locale: six significant digits,
//! scientific notation when the exponent is below -4 or at least the precision, and trailing
//! zeros removed. Rust's `Display` is different, so this builds the `%g` form explicitly.

/// Formats a float the way `ftostr_u` does (`%.6g` in the C locale).
pub fn format_g(value: f32) -> String {
    let value = value as f64;
    if value.is_nan() {
        return if value.is_sign_negative() {
            "-nan".to_string()
        } else {
            "nan".to_string()
        };
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }

    // Six significant digits; this also gives the exponent of the rounded value.
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').expect("scientific format");
    let exponent: i32 = exponent.parse().expect("exponent");

    if !(-4..6).contains(&exponent) {
        let mantissa = trim_zeros(mantissa);
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    } else {
        let decimals = (6 - 1 - exponent).max(0) as usize;
        trim_zeros(&format!("{value:.decimals$}")).to_string()
    }
}

fn trim_zeros(number: &str) -> &str {
    if !number.contains('.') {
        return number;
    }
    number.trim_end_matches('0').trim_end_matches('.')
}

#[cfg(test)]
mod tests {
    use super::format_g;

    #[test]
    fn matches_c_g_format() {
        assert_eq!(format_g(0.0), "0");
        assert_eq!(format_g(-0.0), "-0");
        assert_eq!(format_g(1.0), "1");
        assert_eq!(format_g(1.5), "1.5");
        assert_eq!(format_g(123456.0), "123456");
        assert_eq!(format_g(1234567.0), "1.23457e+06");
        assert_eq!(format_g(0.0001), "0.0001");
        assert_eq!(format_g(0.00001), "1e-05");
        assert_eq!(format_g(1.234567), "1.23457");
        assert_eq!(format_g(f32::INFINITY), "inf");
        assert_eq!(format_g(f32::NEG_INFINITY), "-inf");
        assert_eq!(format_g(f32::NAN), "nan");
    }
}
