//! The line under the settings that says how much of the recording is being
//! analysed, or has results. It comes and goes only when a button is pressed,
//! so the lists under it do not move when an analysis ends.

use super::listed::Listed;
use super::parts::steady_text;
use crate::classifier::summary::time_amount;
use crate::classifier::types::cells_secs;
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
        longest: format!("Results for {some} of the {all} recording."),
    })
}

/// What was asked for and does not have all of its results.
const STOPPED: &str = "The analysis was stopped before it was complete.";
/// In place of what has results, while a part is listed that has none.
pub(super) const NOT_ANALYSED: &str = "This part is not analysed.";

/// What [`results`] says about the results besides how much there is.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Facts {
    /// Analyse was pressed for other parts, and has read none of the one listed.
    pub(super) unread: bool,
    /// Analyse was pressed for some of what is listed, and was stopped before
    /// it had that.
    pub(super) stopped: bool,
    /// There are only readings at the play position.
    pub(super) played: bool,
}

/// While nothing runs: `done` are the times that are analysed (seconds, none
/// twice). When some of the part that is listed is, its length is there instead
/// of the recording's.
pub(super) fn results(
    done: &[(f64, f64)],
    length: f64,
    listed: Listed,
    facts: Facts,
) -> Vec<Coverage> {
    let stopped = facts.stopped.then(|| STOPPED.to_string().into());
    let line = amount(done, length, listed, facts);
    line.into_iter().chain(stopped).collect()
}

fn amount(done: &[(f64, f64)], length: f64, listed: Listed, facts: Facts) -> Option<Coverage> {
    let total = cells_secs(done.iter());
    let (some, all) = (time_amount(total), time_amount(length));
    if total <= 0.0 && facts.unread && matches!(listed, Listed::Part(..)) {
        // Another part was asked for, and was stopped before it had anything.
        return Some(NOT_ANALYSED.to_string().into());
    }
    if total <= 0.0 || some == all {
        return None;
    }
    let from = match facts.played {
        true => ", from the play position",
        false => "",
    };
    let recording = format!("Results for {some} of the {all} recording{from}.");
    let text = match listed {
        Listed::Part(..) if facts.unread => NOT_ANALYSED.to_string(),
        Listed::Part(start, end) => {
            let here: Vec<_> = done.iter().filter_map(|&d| listed.cut(d)).collect();
            let here = cells_secs(here.iter());
            let (some, part) = (time_amount(here), time_amount(end - start));
            // The other line says it all.
            if here <= 0.0 && facts.stopped {
                return None;
            }
            match here > 0.0 && some != part {
                true => format!("Results for {some} of this {part} part{from}."),
                false => recording.clone(),
            }
        }
        _ => recording.clone(),
    };
    Some(Coverage {
        text,
        longest: recording,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(done: &[(f64, f64)], listed: Listed, facts: Facts) -> Vec<String> {
        let lines = results(done, 20.0, listed, facts);
        lines.into_iter().map(|c| c.text).collect()
    }

    const WHOLE: Listed = Listed::WholeRecording;

    #[test]
    fn the_line_is_there_during_a_part_and_after_it() {
        let part = (0.0, 6.25);
        let during = analysing(Some(part), 20.0).unwrap();
        assert_eq!(during.text, "Analysing 6.3 s of the 20 s recording.");
        let after = |listed| texts(&[part], listed, Facts::default());
        let recording = "Results for 6.3 s of the 20 s recording.";
        assert_eq!(during.longest, recording);
        assert_eq!(after(WHOLE), [recording]);
        // The part listed is what was analysed.
        assert_eq!(after(Listed::Part(0.0, 6.25)), [recording]);
        // Neither for the whole recording.
        assert_eq!(analysing(None, 20.0), None);
        assert_eq!(analysing(Some((0.0, 20.0)), 20.0), None);
        assert!(texts(&[(0.0, 20.0)], WHOLE, Facts::default()).is_empty());
        assert!(texts(&[], WHOLE, Facts::default()).is_empty());
    }

    #[test]
    fn a_part_that_is_analysed_in_some_of_it_says_so() {
        let done = [(0.0, 6.25), (12.0, 15.0)];
        let text = |listed| texts(&done, listed, Facts::default());
        assert_eq!(
            text(Listed::Part(0.0, 12.75)),
            ["Results for 7 s of this 13 s part."]
        );
        assert_eq!(
            text(Listed::Part(3.0, 6.0)),
            ["Results for 9.3 s of the 20 s recording."]
        );
    }

    #[test]
    fn a_part_without_results_says_so_in_the_same_place() {
        let elsewhere = Listed::Part(10.0, 13.0);
        let unread = Facts {
            unread: true,
            ..Facts::default()
        };
        let lines = results(&[(0.0, 6.25)], 20.0, elsewhere, unread);
        assert_eq!(lines[0].text, "This part is not analysed.");
        let longest = "Results for 6.3 s of the 20 s recording.";
        assert_eq!((lines.len(), lines[0].longest.as_str()), (1, longest));
        // Also when the only other part was stopped before it had results.
        assert_eq!(texts(&[], elsewhere, unread), [NOT_ANALYSED]);
        // Before any analysis, the list says what Analyse does.
        assert!(texts(&[], elsewhere, Facts::default()).is_empty());
    }

    #[test]
    fn a_stopped_part_says_what_it_has() {
        let stopped = Facts {
            stopped: true,
            ..Facts::default()
        };
        let done = [(0.0, 6.25)];
        assert_eq!(
            texts(&done, WHOLE, stopped),
            ["Results for 6.3 s of the 20 s recording.", STOPPED]
        );
        assert_eq!(
            texts(&done, Listed::Part(2.0, 10.0), stopped),
            ["Results for 4.3 s of this 8 s part.", STOPPED]
        );
        // What there is of other parts is not about this one.
        assert_eq!(texts(&done, Listed::Part(10.0, 13.0), stopped), [STOPPED]);
        assert_eq!(texts(&[], WHOLE, stopped), [STOPPED]);
    }

    #[test]
    fn readings_at_the_play_position_are_of_the_part_that_is_listed() {
        let text = |listed, unread| {
            let facts = Facts {
                played: true,
                unread,
                ..Facts::default()
            };
            texts(&[(2.0, 5.0)], listed, facts)
        };
        assert_eq!(
            text(WHOLE, false),
            ["Results for 3 s of the 20 s recording, from the play position."]
        );
        assert_eq!(
            text(Listed::Part(4.0, 10.0), false),
            ["Results for 1 s of this 6 s part, from the play position."]
        );
        assert_eq!(text(Listed::Part(6.0, 10.0), true), [NOT_ANALYSED]);
    }
}
