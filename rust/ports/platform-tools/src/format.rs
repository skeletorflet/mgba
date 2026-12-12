//! C `printf("%g")` formatting for the perf report.
//!
//! C's `%g` keeps `precision` significant digits (default 6), removes trailing zeros, and
//! switches to scientific notation when the decimal exponent is below -4 or at least the
//! precision. Rust has no `%g`, and the perf report feeds its FPS numbers through it, so the
//! conversion is reproduced here.

/// Formats `value` the way `printf("%.<precision>g", value)` does.
///
/// `precision` is the number of significant digits; C treats zero as one. The exponent is
/// printed with a sign and at least two digits, and trailing fractional zeros are removed.
#[must_use]
pub fn format_g(value: f64, precision: usize) -> String {
    let precision = precision.max(1);
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf"
        } else {
            "inf"
        }
        .to_owned();
    }

    // Let Rust round to `precision` significant digits first: the rounding can carry into a
    // new exponent (9.999999e5 -> 1e6), and `%g` styles the rounded value.
    let scientific = format!("{:.*e}", precision - 1, value);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("Rust's exponential format always contains 'e'");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");

    if exponent < -4 || exponent >= precision as i32 {
        let mantissa = trim_fraction(mantissa);
        format!(
            "{mantissa}e{}{:02}",
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        )
    } else {
        let fraction_digits = (precision as i32 - 1 - exponent) as usize;
        trim_fraction(&format!("{value:.fraction_digits$}"))
    }
}

/// Removes trailing zeros after the decimal point, and the point itself when nothing remains.
fn trim_fraction(text: &str) -> String {
    if !text.contains('.') {
        return text.to_owned();
    }
    let trimmed = text.trim_end_matches('0');
    trimmed.trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_and_styles_like_percent_g() {
        assert_eq!(format_g(0.0, 6), "0");
        assert_eq!(format_g(1.0, 6), "1");
        assert_eq!(format_g(1.5, 6), "1.5");
        assert_eq!(format_g(-1.5, 6), "-1.5");
        assert_eq!(format_g(0.000_01, 6), "1e-05");
        assert_eq!(format_g(1_000_000.0, 6), "1e+06");
        assert_eq!(format_g(123_456.0, 6), "123456");
        assert_eq!(format_g(123_456.7, 6), "123457");
    }
}
