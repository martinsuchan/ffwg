//! .NET-compatible number formatting for the CLI's output, under the invariant
//! culture (the C# `ffsolve` sets `InvariantGlobalization`): `F<n>`, `N<n>`
//! (`,` thousands separator, `.` decimal point) and `bool.ToString()`.
//!
//! The one real difference from Rust's `format!` is rounding at an exact tie:
//! .NET (Core 3.0+) rounds the exact decimal value half away from zero
//! (`2.5.ToString("F0") == "3"`, `0.125.ToString("F2") == "0.13"`), Rust rounds
//! half to even (`"2"`, `"0.12"`). Outputs other tools read (ff1-results.csv,
//! window-results.csv, `bench --out`) must be byte-identical, so every
//! formatted float goes through [`fixed`] / [`number`].

/// C# `value.ToString("N0", InvariantCulture)` for an integer: `1,234,567`.
pub fn n0(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if value < 0 {
        out.push('-');
    }

    group_into(&mut out, &digits);
    out
}

/// C# `value.ToString("F<decimals>", InvariantCulture)` for a double.
pub fn fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return special(value);
    }

    if is_tie(value, decimals) {
        // The exact value ends in a 5 right after the last kept digit, so
        // printing one more decimal is exact; round that 5 away from zero.
        let longer = format!("{:.*}", decimals + 1, value);
        return round_up_last(&longer[..longer.len() - 1]);
    }

    format!("{value:.decimals$}")
}

/// C# `value.ToString("N<decimals>", InvariantCulture)` for a double:
/// [`fixed`] with `,` between thousands.
pub fn number(value: f64, decimals: usize) -> String {
    let text = fixed(value, decimals);
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (int, frac) = match rest.find('.') {
        Some(dot) => (&rest[..dot], &rest[dot..]),
        None => (rest, ""),
    };

    if !int.bytes().all(|b| b.is_ascii_digit()) {
        return text; // NaN / infinity
    }

    let mut out = String::with_capacity(text.len() + int.len() / 3);
    out.push_str(sign);
    group_into(&mut out, int);
    out.push_str(frac);
    out
}

/// C# `value.ToString(format, InvariantCulture)` for the custom formats
/// `0`, `0.0`, `0.0000` (`min_decimals == max_decimals`) and `0.##`
/// (`min_decimals < max_decimals`: optional digits, trailing zeros dropped).
///
/// .NET formats a double for a custom format in two steps: first to 15
/// significant digits (correctly rounded), then that digit string is rounded
/// half up at the last decimal shown. So `12.35` gives `12.4`
/// under `0.0` (15 digits: `12.3500000000000`) where `F1` gives `12.3`.
pub fn custom(value: f64, min_decimals: usize, max_decimals: usize) -> String {
    if !value.is_finite() {
        return special(value);
    }

    // 15 significant digits: d.dddddddddddddd e exp
    let sci = format!("{:.14e}", value.abs());
    let (mantissa, exp) = sci.split_once('e').expect("{:e} has an exponent");
    let exp: i64 = exp.parse().expect("{:e} exponent");
    let digits: Vec<u8> = mantissa.bytes().filter(|b| *b != b'.').collect();
    let digit = |i: i64| if (0..digits.len() as i64).contains(&i) { digits[i as usize] } else { b'0' };

    // The value is 0.d1d2...d15 x 10^point: `point` integer digits.
    let point = exp + 1;
    let int_len = point.max(0);
    let mut shown: Vec<u8> = (0..int_len + max_decimals as i64).map(|i| digit(i + point.min(0))).collect();
    // `shown` starts at the first integer digit (point > 0) or at the first
    // decimal (point <= 0); the digit after it decides the rounding.
    let next = int_len + max_decimals as i64 + point.min(0);
    let mut int_len = int_len as usize;
    if digit(next) >= b'5' {
        let mut i = shown.len();
        loop {
            if i == 0 {
                shown.insert(0, b'1');
                int_len += 1;
                break;
            }

            i -= 1;
            if shown[i] == b'9' {
                shown[i] = b'0';
            } else {
                shown[i] += 1;
                break;
            }
        }
    }

    let (int, frac) = shown.split_at(int_len);
    let mut frac = frac.to_vec();
    while frac.len() > min_decimals && frac.last() == Some(&b'0') {
        frac.pop();
    }

    let mut out = String::new();
    if value < 0.0 && shown.iter().any(|&d| d != b'0') {
        out.push('-');
    }

    if int.is_empty() {
        out.push('0');
    } else {
        out.push_str(std::str::from_utf8(int).unwrap());
    }

    if !frac.is_empty() {
        out.push('.');
        out.push_str(std::str::from_utf8(&frac).unwrap());
    }

    out
}

/// C# `Math.Round(value, digits)`: the value scaled by 10^digits, rounded half
/// to even, scaled back (left alone from 1e16 up, as .NET does).
pub fn cs_round(value: f64, digits: usize) -> f64 {
    const POWERS: [f64; 16] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];
    if value.abs() < 1e16 {
        let power = POWERS[digits];
        (value * power).round_ties_even() / power
    } else {
        value
    }
}

/// C# `bool.ToString()`: `True` / `False`.
pub fn cs_bool(value: bool) -> &'static str {
    if value { "True" } else { "False" }
}

fn group_into(out: &mut String, digits: &str) {
    let len = digits.len();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(',');
        }

        out.push(c);
    }
}

/// .NET invariant spellings of the non-finite doubles.
fn special(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value > 0.0 {
        "Infinity".to_string()
    } else {
        "-Infinity".to_string()
    }
}

/// Whether |value| * 10^decimals has a fractional part of exactly one half.
/// With value = m * 2^e (m odd after removing trailing zeros), 2 * value *
/// 10^d = m * 5^d * 2^(e+d+1) is an odd integer exactly when m's trailing zero
/// count is k = -(e+d+1) (5^d is odd).
fn is_tie(value: f64, decimals: usize) -> bool {
    let bits = value.abs().to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    let (mantissa, e) = if exponent == 0 { (fraction, -1074) } else { (fraction | (1u64 << 52), exponent - 1075) };
    if mantissa == 0 {
        return false;
    }

    let k = -(e + decimals as i64 + 1);
    (0..64).contains(&k) && mantissa.trailing_zeros() as i64 == k
}

/// Adds one unit in the last digit of a plain decimal string (`-12.39` ->
/// `-12.40`, `9.9` -> `10.0`), i.e. away from zero.
fn round_up_last(text: &str) -> String {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };

    let mut bytes: Vec<u8> = digits.bytes().collect();
    let mut i = bytes.len();
    loop {
        if i == 0 {
            bytes.insert(0, b'1');
            break;
        }

        i -= 1;
        match bytes[i] {
            b'.' => continue,
            b'9' => bytes[i] = b'0',
            d => {
                bytes[i] = d + 1;
                break;
            }
        }
    }

    // A trailing '.' (decimals == 0) was never part of the kept digits.
    let mut out = String::from(sign);
    out.push_str(std::str::from_utf8(&bytes).unwrap().trim_end_matches('.'));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_group_by_thousands() {
        assert_eq!(n0(0), "0");
        assert_eq!(n0(999), "999");
        assert_eq!(n0(1_000), "1,000");
        assert_eq!(n0(20_000_000), "20,000,000");
        assert_eq!(n0(-1_234_567), "-1,234,567");
        assert_eq!(n0(i64::MIN), "-9,223,372,036,854,775,808");
    }

    #[test]
    fn ties_round_away_from_zero_like_dotnet() {
        assert_eq!(fixed(2.5, 0), "3");
        assert_eq!(fixed(3.5, 0), "4");
        assert_eq!(fixed(-2.5, 0), "-3");
        assert_eq!(fixed(0.125, 2), "0.13");
        assert_eq!(fixed(12.25, 1), "12.3");
        assert_eq!(fixed(9.95, 1), "9.9"); // 9.95 is below the tie in binary
        assert_eq!(fixed(9.5, 0), "10");
        assert_eq!(fixed(99.5, 0), "100");
        assert_eq!(fixed(0.5, 0), "1");
        assert_eq!(fixed(1.0, 2), "1.00");
        assert_eq!(fixed(0.1, 1), "0.1");
        assert_eq!(fixed(1.0 / 3.0, 3), "0.333");
        assert_eq!(fixed(2.675, 2), "2.67"); // binary 2.67499999...
    }

    #[test]
    fn numbers_group_the_integer_part() {
        assert_eq!(number(1234.5, 1), "1,234.5");
        assert_eq!(number(1234567.25, 1), "1,234,567.3");
        assert_eq!(number(-999.5, 0), "-1,000");
        assert_eq!(number(12.0, 0), "12");
        assert_eq!(cs_bool(true), "True");
        assert_eq!(fixed(f64::NAN, 1), "NaN");
    }
    #[test]
    fn custom_formats_round_15_digits_half_up() {
        assert_eq!(custom(1.1016, 4, 4), "1.1016");
        assert_eq!(custom(1.1, 4, 4), "1.1000");
        assert_eq!(custom(34.25, 1, 1), "34.3");
        assert_eq!(custom(12.35, 1, 1), "12.4");
        assert_eq!(fixed(12.35, 1), "12.3");
        assert_eq!(custom(0.0, 1, 1), "0.0");
        assert_eq!(custom(0.04, 1, 1), "0.0");
        assert_eq!(custom(0.05, 1, 1), "0.1");
        assert_eq!(custom(0.0006, 2, 2), "0.00");
        assert_eq!(custom(9.96, 1, 1), "10.0");
        assert_eq!(custom(99.5, 0, 0), "100");
        assert_eq!(custom(2.5, 0, 0), "3");
        assert_eq!(custom(58.4, 0, 0), "58");
        assert_eq!(custom(2.11, 0, 2), "2.11");
        assert_eq!(custom(2.1, 0, 2), "2.1");
        assert_eq!(custom(2.0, 0, 2), "2");
        assert_eq!(custom(1.999, 0, 2), "2");
        assert_eq!(custom(0.004, 0, 2), "0");
        assert_eq!(custom(123456789.0, 1, 1), "123456789.0");
        assert_eq!(custom(1e20, 0, 0), "100000000000000000000");
        assert_eq!(custom(-1.25, 1, 1), "-1.3");
    }

    #[test]
    fn math_round_is_half_even_on_the_scaled_value() {
        assert_eq!(cs_round(0.25, 1), 0.2);
        assert_eq!(cs_round(2.5, 0), 2.0);
        assert_eq!(cs_round(1.10159, 4), 1.1016);
        assert_eq!(cs_round(569.66, 1), 569.7);
    }
}
