//! Random species (beside the search box) and Random recording (in the heading of a
//! species, Soundscapes and All recordings). The server chooses, under the same filters
//! as the lists, and only a server whose facets say `supports_random` has the buttons.
//!
//! Random species opens the species as a press on its row does. Random recording lists
//! its recording above the table under "Random pick" ([`Find::random_rec`]) and starts
//! its preview. The pick stays until the next one, or until the list changes.

use std::future::Future;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::icons::Icon;
use crate::search_client::{self as search, RandomPick, SearchError};

use super::admin;
use super::model::{Find, Selected};
use super::text::*;

/// What a random button is asking the server for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Random {
    Species,
    Recording,
}

/// Most requests for one press. More than one goes out only when the server gives the
/// species or recording that is shown already.
const TRIES: usize = 4;

/// Asks until the answer is not a repeat (`seen`), as long as there is another one to
/// get.
async fn ask_for_new<T, F: Future<Output = Result<RandomPick<T>, SearchError>>>(
    ask: impl Fn() -> F,
    seen: impl Fn(&T) -> bool,
) -> Result<Option<T>, SearchError> {
    let mut pick = ask().await?;
    for _ in 1..TRIES {
        if pick.total < 2 || !pick.item.as_ref().is_some_and(&seen) {
            break;
        }
        pick = ask().await?;
    }
    Ok(pick.item)
}

impl Find {
    /// The pick goes when another list is selected or a filter changes.
    pub(super) fn watch_random(self) {
        Effect::new(move |_| {
            self.selected.track();
            self.filter.track();
            self.random_rec.set(None);
        });
    }

    /// Marks the button as busy and gives the request's number, or None while the same
    /// button is busy or the place to search round is not known yet.
    fn start_random(self, what: Random) -> Option<u64> {
        if self.random_busy.get_untracked() == Some(what) || untrack(|| self.waiting_for_point()) {
            return None;
        }
        self.error.set(None);
        self.random_busy.set(Some(what));
        self.random_gen.update_value(|g| *g += 1);
        Some(self.random_gen.get_value())
    }

    /// Whether the answer to request `my` is still wanted: no newer press, and the
    /// dialog is open.
    fn end_random(self, my: u64) -> bool {
        let wanted = self.random_gen.try_get_value() == Some(my);
        if wanted {
            self.random_busy.try_set(None);
        }
        wanted
    }

    fn random_species(self) {
        let Some(my) = self.start_random(Random::Species) else {
            return;
        };
        let at_press = move || {
            (
                self.query.get_untracked(),
                self.selected.get_untracked(),
                self.filter.get_untracked(),
            )
        };
        let before = at_press();
        spawn_local(async move {
            let shown = before.1.species_key();
            let filter = &before.2;
            let result = ask_for_new(
                || search::random_species(filter),
                |hit| Some(&hit.key) == shown.as_ref(),
            )
            .await;
            // Typing, another list or a changed filter while the server chose: the user
            // has gone on to something else.
            if !self.end_random(my) || at_press() != before {
                return;
            }
            match result {
                Ok(Some(hit)) => {
                    // The species may not match the text in the box.
                    if !before.0.is_empty() {
                        self.query.set(String::new());
                    }
                    if shown.as_ref() == Some(&hit.key) {
                        self.show_detail.set(true);
                    } else {
                        self.select(Selected::Species(hit));
                    }
                }
                Ok(None) => self.error.set(Some(RANDOM_NO_SPECIES.to_string())),
                Err(e) => self.random_failed(RANDOM_SPECIES_FAILED, e),
            }
        });
    }

    fn random_recording(self) {
        let Some(my) = self.start_random(Random::Recording) else {
            return;
        };
        let at_press = move || (self.selected.get_untracked(), self.filter.get_untracked());
        let before = at_press();
        let last = self
            .random_rec
            .with_untracked(|r| r.as_ref().map(|r| r.id.clone()));
        let grp = self.listed_group();
        let prepared = self.prepare_preview(grp.as_deref());
        spawn_local(async move {
            let species = before.0.species_key();
            let result = ask_for_new(
                || search::random_recording(species.as_deref(), &before.1),
                |r| Some(&r.id) == last.as_ref() || admin::hidden_now(&r.id),
            )
            .await;
            if !self.end_random(my) || at_press() != before {
                return;
            }
            match result {
                Ok(Some(item)) => {
                    self.random_rec.set(Some(item.clone()));
                    self.start_prepared(prepared, &item, grp.as_deref());
                }
                Ok(None) => self.error.set(Some(NO_RECORDINGS_FILTERS.to_string())),
                Err(e) => self.random_failed(RANDOM_RECORDING_FAILED, e),
            }
        });
    }

    fn random_failed(self, template: &str, e: SearchError) {
        self.error
            .set(Some(fill(template, &[("reason", &failure_text(e))])));
    }
}

fn random_button(f: Find, what: Random) -> impl IntoView {
    let (label, tip, class) = match what {
        Random::Species => (RANDOM_SPECIES, RANDOM_SPECIES_TIP, "xc-btn find-random"),
        Random::Recording => (
            RANDOM_RECORDING,
            RANDOM_RECORDING_TIP,
            "xc-btn xc-btn-small find-random find-random-rec",
        ),
    };
    let busy = Memo::new(move |_| f.random_busy.get() == Some(what));
    view! {
        // A press while it is busy does nothing. It is not `disabled` then, which would
        // take the keyboard focus from it.
        <button
            class=class
            title=tip
            aria-busy=move || busy.get().then_some("true")
            disabled=move || f.waiting_for_point()
            on:click=move |_| match what {
                Random::Species => f.random_species(),
                Random::Recording => f.random_recording(),
            }
        >
            {move || if busy.get() {
                view! { <span class="find-spinner" aria-hidden="true"></span> }.into_any()
            } else {
                view! { <Icon kind=Icon::Shuffle /> }.into_any()
            }}
            <span>{label}</span>
        </button>
    }
}

/// "Random species", beside the search box.
pub(super) fn random_species_button(f: Find) -> impl IntoView {
    move || {
        f.supports_random
            .get()
            .then(|| random_button(f, Random::Species))
    }
}

/// "Random recording", in a list's heading. `expected`: the list has recordings as far
/// as is known before its first page arrives. An empty list has no button.
pub(super) fn random_recording_button(f: Find, expected: bool) -> impl IntoView {
    let shown = Memo::new(move |_| {
        f.supports_random.get()
            && if f.recs_loaded.get() {
                f.recs.total.get() > 0
            } else {
                expected
            }
    });
    move || shown.get().then(|| random_button(f, Random::Recording))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::task::{Context, Poll, Waker};

    /// Asks a server that gives `answers` in order, with `shown` on the screen. Returns
    /// the pick and how many requests were made.
    fn pick(answers: &[u32], total: u64, shown: u32) -> (Option<u32>, usize) {
        let asked = RefCell::new(0);
        let ask = || {
            let item = answers.get(*asked.borrow()).copied();
            *asked.borrow_mut() += 1;
            std::future::ready(Ok(RandomPick { item, total }))
        };
        let mut run = std::pin::pin!(ask_for_new(ask, |i| *i == shown));
        let Poll::Ready(Ok(item)) = run.as_mut().poll(&mut Context::from_waker(Waker::noop()))
        else {
            panic!("every answer is ready");
        };
        let n = *asked.borrow();
        (item, n)
    }

    #[test]
    fn a_repeat_is_asked_for_again() {
        assert_eq!(pick(&[5], 9, 1), (Some(5), 1));
        assert_eq!(pick(&[1, 5], 9, 1), (Some(5), 2));
        // The only one there is, and none.
        assert_eq!(pick(&[1], 1, 1), (Some(1), 1));
        assert_eq!(pick(&[], 0, 1), (None, 1));
        // Not for ever.
        assert_eq!(pick(&[1, 1, 1, 1, 1], 2, 1), (Some(1), TRIES));
    }
}
