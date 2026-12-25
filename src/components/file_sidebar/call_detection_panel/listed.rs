//! The part of the recording whose results the Call detection tab lists: the
//! one chosen in the bar above it (`crate::region`). The results themselves,
//! the boxes on the spectrogram and Keep are for all that was analysed.

use crate::canvas::tile_work::now_ms;
use crate::kept::current::ToKeep;
use crate::region::{self, tabs, Pick};
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use crate::web_util::sleep_ms;
use leptos::prelude::*;

/// The lists follow a part that moves (the view, while it scrolls) this often.
const EVERY_MS: f64 = 250.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Listed {
    #[default]
    WholeRecording,
    /// From start to end, in seconds.
    Part(f64, f64),
    /// The part chosen is a pulse, and there is none.
    Nothing,
}

impl Listed {
    /// Something from `start_s` to `end_s` is in the part, at least partly.
    pub(super) fn takes(self, start_s: f64, end_s: f64) -> bool {
        match self {
            Self::WholeRecording => true,
            Self::Part(from, to) => start_s < to && end_s > from,
            Self::Nothing => false,
        }
    }

    /// What the part has of the time from `start_s` to `end_s`. `None`: nothing.
    pub(super) fn cut(self, (start_s, end_s): (f64, f64)) -> Option<(f64, f64)> {
        let (from, to) = match self {
            Self::Part(from, to) => (from, to),
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        };
        (self.takes(start_s, end_s)).then(|| (start_s.max(from), end_s.min(to)))
    }

    pub(super) fn is_whole(self) -> bool {
        self == Self::WholeRecording
    }

    /// The text in place of a list before the recording is analysed.
    pub(super) fn analyse_text(self) -> &'static str {
        if self.is_whole() {
            "Analyse to list the species found in this recording."
        } else {
            "Analyse to list the species found in this part."
        }
    }

    /// The heading over a list.
    pub(super) fn heading(self) -> &'static str {
        if self.is_whole() {
            "In this recording"
        } else {
            "In this part"
        }
    }
}

fn now(state: AppState) -> Listed {
    let Some(needs) = tabs::needs(RightSidebarTab::CallDetection) else {
        return Listed::WholeRecording;
    };
    match region::find(state, needs) {
        Ok(f) if f.part.is_whole() => Listed::WholeRecording,
        Ok(f) => {
            let (from, to) = f.part.secs();
            Listed::Part(from, to)
        }
        Err(why) if why.is_no_item() => Listed::Nothing,
        Err(_) => Listed::WholeRecording,
    }
}

/// The list follows the selection, also while nothing is selected and it is of
/// the whole recording. Not tracked.
pub(super) fn follows_selection(state: AppState) -> bool {
    untrack(|| state.region.pick().get() == Pick::Selection && region::is_unlocked(state))
}

/// What is listed, for the tab's sections ([`listed`]).
pub(super) fn provide(state: AppState) {
    let out = RwSignal::new(untrack(|| now(state)));
    let newest = Memo::new(move |_| now(state));
    let set_ms = StoredValue::new(0.0);
    let waiting = StoredValue::new(false);
    Effect::new(move |_| {
        let to = newest.get();
        if waiting.get_value() || out.get_untracked() == to {
            return;
        }
        let wait = set_ms.get_value() + EVERY_MS - now_ms();
        if wait <= 0.0 {
            set_ms.set_value(now_ms());
            out.set(to);
            return;
        }
        waiting.set_value(true);
        leptos::task::spawn_local(async move {
            sleep_ms(wait.ceil() as i32).await;
            // `None` once the tab is closed.
            let Some(to) = newest.try_get_untracked() else {
                return;
            };
            waiting.try_set_value(false);
            set_ms.try_set_value(now_ms());
            if out.try_get_untracked().is_some_and(|o| o != to) {
                out.set(to);
            }
        });
    });
    provide_context(out.read_only());
}

/// What is listed. Tracked where it is read.
pub(super) fn listed() -> ReadSignal<Listed> {
    expect_context::<ReadSignal<Listed>>()
}

const OUTSIDE: &str = "Includes results outside this part.";

/// Beside the in-built detector's Keep, while a part is listed: it keeps all
/// results of the recording.
pub(super) fn keeps_all_note(listed: ReadSignal<Listed>) -> impl IntoView {
    note_row(move || (!listed.get().is_whole()).then_some(OUTSIDE))
}

/// Beside Keep, when it keeps other results than the list shows.
pub(super) fn keep_note(listed: ReadSignal<Listed>, to_keep: Memo<ToKeep>) -> impl IntoView {
    note_row(move || {
        to_keep.with(|k| {
            if k.leaves_out {
                return Some(match k.ids.len() {
                    1 => "Keeps only the results of the analysed part.",
                    _ => "Keeps only the results of the analysed parts.",
                });
            }
            let beyond = match listed.get() {
                Listed::WholeRecording => false,
                Listed::Part(from, to) => k.beyond(from, to),
                Listed::Nothing => k.count > 0,
            };
            beyond.then_some(OUTSIDE)
        })
    })
}

/// Under Keep, while the analysis is not complete: what Regenerate can do with
/// the set. Under it, so that Keep stays in its place when the analysis ends.
pub(super) fn unfinished_note(to_keep: Memo<ToKeep>) -> impl IntoView {
    note_row(move || to_keep.with(ToKeep::unfinished_note))
}

fn note_row(text: impl Fn() -> Option<&'static str> + Send + Sync + 'static) -> impl IntoView {
    let text = Memo::new(move |_| text());
    move || {
        text.get().map(|text| {
            view! { <div class="detection-status-note detection-annotate-row">{text}</div> }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_partly_in_the_part_is_listed() {
        let part = Listed::Part(2.0, 3.0);
        assert!(part.takes(1.5, 2.1) && part.takes(2.4, 2.5) && part.takes(2.9, 5.0));
        assert!(part.takes(0.0, 9.0));
        assert!(!part.takes(1.0, 2.0) && !part.takes(3.0, 4.0));
        assert!(Listed::WholeRecording.takes(1.0, 2.0));
        assert!(!Listed::Nothing.takes(1.0, 2.0));
        assert_eq!(part.cut((1.5, 2.5)), Some((2.0, 2.5)));
        assert_eq!(part.cut((3.0, 4.0)), None);
        assert_eq!(Listed::WholeRecording.cut((1.0, 2.0)), Some((1.0, 2.0)));
        assert_eq!(Listed::Nothing.cut((1.0, 2.0)), None);
    }
}
