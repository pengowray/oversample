//! Numbers in a line of text that changes while a run goes on. Each takes the
//! width of the largest number it can become, so the text after it stays in its
//! place and the line keeps its number of rows.
//!
//! For text with `font-variant-numeric: tabular-nums` (style.css).

/// As wide as a digit.
const FIGURE_SPACE: char = '\u{2007}';
/// As wide as a comma or a full stop.
const PUNCTUATION_SPACE: char = '\u{2008}';

/// The number `text`, with spaces in front that make it as wide as `widest`.
pub fn as_wide_as(text: &str, widest: &str) -> String {
    let missing = widest.chars().count().saturating_sub(text.chars().count());
    let spaces = widest.chars().take(missing).map(|c| match c {
        ',' | '.' => PUNCTUATION_SPACE,
        _ => FIGURE_SPACE,
    });
    spaces.chain(text.chars()).collect()
}

/// `share` (0 to 1) as a percentage, rounded down, as wide as "100%".
pub fn percent(share: f64) -> String {
    as_wide_as(&format!("{:.0}%", (share * 100.0).floor()), "100%")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_as_wide_as_the_largest() {
        for (share, text) in [(0.0, "0%"), (0.099, "9%"), (0.5, "50%"), (1.0, "100%")] {
            let got = percent(share);
            assert_eq!(got.chars().count(), 4, "{got:?}");
            assert_eq!(got.trim_start(), text);
        }
        assert_eq!(as_wide_as("45", "1,200"), "\u{2007}\u{2008}\u{2007}45");
        assert_eq!(as_wide_as("1,200", "1,200"), "1,200");
        // More than was expected.
        assert_eq!(as_wide_as("1,201", "999"), "1,201");
    }
}
