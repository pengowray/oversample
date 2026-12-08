//! Factors of time expansion (TE) and pitch shift (PS): how they are stored
//! and how they are shown.
//!
//! The app stores a factor with a sign: 10 is ten times slower (TE) or every
//! frequency divided by 10 (PS), and -2 is the other way, twice as fast or
//! every frequency doubled. 1 changes nothing. On screen there is no sign:
//! -2 is shown as 0.5, and typing 0.5 gives -2.

/// A stored factor as the number shown: 10 for 10, 0.5 for -2.
pub(crate) fn shown(stored: f64) -> f64 {
    if stored.abs() <= 1.0 || !stored.is_finite() {
        1.0
    } else if stored > 0.0 {
        stored
    } else {
        1.0 / -stored
    }
}

/// The stored factor for a number as shown: -2 for 0.5. None when it is not
/// above 0.
pub(crate) fn stored(shown: f64) -> Option<f64> {
    if !shown.is_finite() || shown <= 0.0 {
        None
    } else if shown >= 1.0 {
        Some(shown)
    } else {
        Some(-1.0 / shown)
    }
}

/// The division nearest to `shown` that ZC can use: a whole number from 2 to 32.
pub(crate) fn zc_division(shown: f64) -> f64 {
    shown.round().clamp(2.0, 32.0)
}

/// A number from 1 up to two decimals, and one below 1 to three significant
/// digits, without trailing zeros: "10", "7.5", "0.125", "0.0312".
pub(crate) fn number(value: f64) -> String {
    let decimals = if value >= 1.0 || value <= 0.0 {
        2
    } else {
        // 0.5 has its first digit in the first decimal place.
        (2 - value.log10().floor() as i32).clamp(2, 8) as usize
    };
    let text = format!("{value:.decimals$}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A stored factor as shown: "10", "0.5".
pub(crate) fn text(stored: f64) -> String {
    number(shown(stored))
}

/// The stored factor for typed text: a number, or a division such as "1/3"
/// or "÷3". "x" or "×" beside the number is ignored. None for anything else.
pub(crate) fn parse(text: &str) -> Option<f64> {
    let text = text
        .trim()
        .trim_matches(|c: char| matches!(c, 'x' | 'X' | '\u{00D7}') || c.is_whitespace());
    let positive = |s: &str| s.trim().parse::<f64>().ok().filter(|v| *v > 0.0);
    let value = match text.split_once(['/', '\u{00F7}']) {
        Some((above, below)) => {
            let above = if above.trim().is_empty() { "1" } else { above };
            positive(above)? / positive(below)?
        }
        None => positive(text)?,
    };
    stored(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_factor_below_1_is_stored_negative() {
        assert_eq!(stored(0.5), Some(-2.0));
        assert_eq!(stored(0.1), Some(-10.0));
        assert_eq!(stored(1.0), Some(1.0));
        assert_eq!(stored(7.5), Some(7.5));
        assert_eq!(stored(0.0), None);
        assert_eq!(stored(-2.0), None);
        assert_eq!(stored(f64::NAN), None);
        for factor in [-256.0, -2.0, 1.0, 1.5, 40.0] {
            let back = stored(shown(factor)).unwrap();
            assert!((back - factor).abs() < 1e-9, "{factor} came back as {back}");
        }
    }

    #[test]
    fn factors_are_shown_without_a_sign() {
        assert_eq!(text(10.0), "10");
        assert_eq!(text(7.5), "7.5");
        assert_eq!(text(1.25), "1.25");
        assert_eq!(text(-2.0), "0.5");
        assert_eq!(text(-8.0), "0.125");
        assert_eq!(text(-3.0), "0.333");
        assert_eq!(text(-32.0), "0.0312");
        assert_eq!(text(-256.0), "0.00391");
        // Nothing is changed by 1, or by what older versions stored for it.
        assert_eq!(text(1.0), "1");
        assert_eq!(text(0.5), "1");
        assert_eq!(text(-1.0), "1");
    }

    #[test]
    fn typed_factors() {
        assert_eq!(parse("10"), Some(10.0));
        assert_eq!(parse(" 7.5x "), Some(7.5));
        assert_eq!(parse("\u{00D7}8"), Some(8.0));
        assert_eq!(parse("0.5"), Some(-2.0));
        assert_eq!(parse("1/4"), Some(-4.0));
        assert_eq!(parse("\u{00F7}2"), Some(-2.0));
        assert_eq!(parse("3/2"), Some(1.5));
        for bad in ["", "abc", "-2", "0", "1/0", "/"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
