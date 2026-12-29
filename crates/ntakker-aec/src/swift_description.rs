//! How Swift prints and converts numbers, for the text of the log line
//! `SoftwareAECProcessor.init` writes (`"\(config.stepSize)"` and the like)
//! and for its `Int(_: Double)` conversions.

/// Swift's `Float.description`: the shortest digits that read back as the
/// same value; exponential form below 1e-4 and above 2²⁴.
pub(crate) fn float_description(value: f32) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    describe(&format!("{value:e}"), value.abs() > 16_777_216.0)
}

/// Swift's `Double.description`: the shortest digits that read back as the
/// same value; exponential form below 1e-4 and above 2⁵³.
pub(crate) fn double_description(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.to_string();
    }
    describe(&format!("{value:e}"), value.abs() > 9_007_199_254_740_992.0)
}

/// `scientific` is Rust's `{:e}` text (`-1.5e-7`): shortest round-trip
/// digits, as Swift's.
fn describe(scientific: &str, above_integer_range: bool) -> String {
    let (negative, unsigned) = match scientific.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, scientific),
    };
    let (mantissa, exponent) = unsigned
        .split_once('e')
        .expect("`{:e}` always writes an exponent");
    let exponent: i32 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let is_zero = digits.chars().all(|c| c == '0');

    let mut text = String::new();
    if negative {
        text.push('-');
    }
    if is_zero {
        text.push_str("0.0");
    } else if exponent < -4 || above_integer_range {
        text.push_str(&digits[..1]);
        if digits.len() > 1 {
            text.push('.');
            text.push_str(&digits[1..]);
        }
        text.push('e');
        text.push(if exponent < 0 { '-' } else { '+' });
        text.push_str(&format!("{:02}", exponent.unsigned_abs()));
    } else if exponent < 0 {
        text.push_str("0.");
        for _ in 0..(-exponent - 1) {
            text.push('0');
        }
        text.push_str(&digits);
    } else {
        let whole = exponent as usize + 1;
        if digits.len() <= whole {
            text.push_str(&digits);
            for _ in digits.len()..whole {
                text.push('0');
            }
            text.push_str(".0");
        } else {
            text.push_str(&digits[..whole]);
            text.push('.');
            text.push_str(&digits[whole..]);
        }
    }
    text
}

/// Swift's `Int(_: Double)`: rounds toward zero, and stops the program
/// when the value has no `Int`.
pub(crate) fn int_from_double(value: f64) -> isize {
    assert!(
        value.is_finite(),
        "Double value cannot be converted to Int because it is either infinite or NaN"
    );
    assert!(
        value > -9_223_372_036_854_777_856.0 && value < 9_223_372_036_854_775_808.0,
        "Double value cannot be converted to Int because it is outside the representable range"
    );
    value as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bit patterns and texts printed by Swift 6.4 (`"\(value)"`).
    #[test]
    fn float_description_matches_swift() {
        let cases: [(u32, &str); 24] = [
            (1008981770, "0.01"),
            (981668463, "0.001"),
            (925353388, "1e-05"),
            (897988541, "1e-06"),
            (994352038, "0.003"),
            (1082130432, "4.0"),
            (1064514355, "0.95"),
            (1060320051, "0.7"),
            (1050253722, "0.3"),
            (1065353216, "1.0"),
            (1028443341, "0.05"),
            (953267991, "0.0001"),
            (953266617, "9.999e-05"),
            (1266679808, "16777216.0"),
            (1266679809, "1.6777218e+07"),
            (1287568416, "1e+08"),
            (0, "0.0"),
            (2147483648, "-0.0"),
            (1123477881, "123.456"),
            (874581936, "1.5e-07"),
            (2139095039, "3.4028235e+38"),
            (1, "1e-45"),
            (1120403456, "100.0"),
            (1036831949, "0.1"),
        ];
        for (bits, text) in cases {
            assert_eq!(float_description(f32::from_bits(bits)), text, "bits {bits}");
        }
    }

    #[test]
    fn double_description_matches_swift() {
        let cases: [(u64, &str); 15] = [
            (4676829883349860352, "48000.0"),
            (4670021707350671360, "16000.0"),
            (4676293940150796288, "44100.5"),
            (4532020583610935537, "1e-05"),
            (4547007122018943789, "0.0001"),
            (4845873199050653696, "9007199254740992.0"),
            (4845873199050653697, "9.007199254740994e+15"),
            (4846369599423283200, "1e+16"),
            (4936209963552724370, "1e+22"),
            (4591870180066957722, "0.1"),
            (1, "5e-324"),
            (9218868437227405311, "1.7976931348623157e+308"),
            (4683220299150161609, "123456.789"),
            (0, "0.0"),
            (4665518107723300864, "8000.0"),
        ];
        for (bits, text) in cases {
            assert_eq!(
                double_description(f64::from_bits(bits)),
                text,
                "bits {bits}"
            );
        }
    }

    #[test]
    fn int_from_double_rounds_toward_zero() {
        assert_eq!(int_from_double(2400.9), 2400);
        assert_eq!(int_from_double(-2400.9), -2400);
        assert_eq!(int_from_double(0.4), 0);
    }

    #[test]
    #[should_panic(expected = "either infinite or NaN")]
    fn int_from_double_stops_on_infinity() {
        int_from_double(f64::INFINITY);
    }
}
