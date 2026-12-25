//! The line under the settings that says how much of the recording is being
//! analysed, or has results. It comes and goes only when a button is pressed,
//! so the lists under it do not move when an analysis ends.

use super::listed::Listed;
use super::parts::steady_text;
use crate::classifier::summary::time_amount;
use leptos::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Coverage {
    text: String,
    /// The longest text that can take its place while the part listed moves,
    /// or when the analysis ends.
    longest: String,
}

impl Coverage {
    pub(super) fn view(self) -> impl IntoView {
        view! {
            <div class="detection-status-note">{steady_text(self.text, self.longest)}</div>
        }
    }
}

/// For a text that nothing takes the place of.
impl From<String> for Coverage {
    fn from(text: String) -> Self {
        Self {
            longest: text.clone(),
            text,
        }
    }
}

/// While an Analyse of `part` (seconds) of a recording of `length` seconds
/// runs. `None` for the whole recording, as when that is done.
pub(super) fn analysing(part: Option<(f64, f64)>, length: f64) -> Option<Coverage> {
    let (from, to) = part?;
    let (some, all) = (time_amount(to - from), time_amount(length));
    (some != all).then(|| Coverage {
        text: format!("Analysing {some} of the {all} recording."),
        longest: of_recording(&some, &all),
    })
}

/// While nothing runs: `done` are the times that are analysed (seconds, none
/// twice). When only some of the part that is listed is, its length is there
/// instead of the recording's.
pub(super) fn results(done: &[(f64, f64)], length: f64, listed: Listed) -> Option<Coverage> {
    let secs = |(from, to): (f64, f64)| to - from;
    let total: f64 = done.iter().copied().map(secs).sum();
    let (some, all) = (time_amount(total), time_amount(length));
    if total <= 0.0 || some == all {
        return None;
    }
    let longest = of_recording(&some, &all);
    let mut text = longest.clone();
    if let Listed::Part(from, to) = listed {
        let here: f64 = done.iter().filter_map(|&d| listed.cut(d)).map(secs).sum();
        let (some, part) = (time_amount(here), time_amount(to - from));
        if here > 0.0 && some != part {
            text = format!("Results for {some} of this {part} part.");
        }
    }
    Some(Coverage { text, longest })
}

fn of_recording(some: &str, all: &str) -> String {
    format!("Results for {some} of the {all} recording.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_is_there_during_a_part_and_after_it() {
        let part = (0.0, 6.25);
        let during = analysing(Some(part), 20.0).unwrap();
        assert_eq!(during.text, "Analysing 6.3 s of the 20 s recording.");
        let after = |listed| results(&[part], 20.0, listed).unwrap().text;
        assert_eq!(during.longest, after(Listed::WholeRecording));
        let recording = "Results for 6.3 s of the 20 s recording.";
        assert_eq!(after(Listed::WholeRecording), recording);
        // The part listed is what was analysed, or is somewhere else.
        assert_eq!(after(Listed::Part(0.0, 6.25)), recording);
        assert_eq!(after(Listed::Part(10.0, 13.0)), recording);
        // Neither for the whole recording.
        assert_eq!(analysing(None, 20.0), None);
        assert_eq!(analysing(Some((0.0, 20.0)), 20.0), None);
        assert_eq!(results(&[(0.0, 20.0)], 20.0, Listed::WholeRecording), None);
        assert_eq!(results(&[], 20.0, Listed::WholeRecording), None);
    }

    #[test]
    fn a_part_that_is_analysed_in_some_of_it_says_so() {
        let done = [(0.0, 6.25), (12.0, 15.0)];
        let text = |listed| results(&done, 20.0, listed).unwrap().text;
        assert_eq!(
            text(Listed::Part(0.0, 12.75)),
            "Results for 7 s of this 13 s part."
        );
        assert_eq!(
            text(Listed::Part(3.0, 6.0)),
            "Results for 9.3 s of the 20 s recording."
        );
    }
}
