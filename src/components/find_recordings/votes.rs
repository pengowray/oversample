//! Site admins only: up and down on a recording's row, and the vote between them. A vote
//! (-6 to 6, one number per recording, shared by all admins) is points that the server
//! adds to the recording's score in the order of adjusted grades, so the recording is
//! listed higher or lower and stays listed. The row keeps its place after a vote; the
//! list has the new order when it is asked for again.
//!
//! The number changes at the press. The requests for one recording go out one at a time,
//! each with the whole vote and not the step, and presses during a request are sent
//! together after it.

use std::cell::RefCell;
use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::components::icons::Icon;
use crate::components::off_button::OffButton;
use crate::off::Off;
use crate::search_client::{self as search, MAX_VOTE};

use super::model::Find;
use super::text::*;

/// A recording's vote.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Vote {
    /// On the row.
    shown: i8,
    /// On the server.
    saved: i8,
    /// In the request that is running.
    sent: Option<i8>,
}

impl Vote {
    fn saved(vote: i8) -> Self {
        Vote {
            shown: vote,
            saved: vote,
            sent: None,
        }
    }

    /// The vote to send now, if there is one.
    fn next(&mut self) -> Option<i8> {
        if self.sent.is_some() || self.shown == self.saved {
            return None;
        }
        self.sent = Some(self.shown);
        self.sent
    }

    /// One press, up (1) or down (-1).
    fn step(&mut self, by: i8) {
        self.shown = (self.shown + by).clamp(-MAX_VOTE, MAX_VOTE);
    }

    /// The server has saved `vote`.
    fn answered(&mut self, vote: i8) {
        if self.sent.take() == Some(self.shown) {
            self.shown = vote;
        }
        self.saved = vote;
    }

    /// The request failed: back to the vote the server has.
    fn failed(&mut self) {
        *self = Vote::saved(self.saved);
    }
}

thread_local! {
    /// Every vote, by recording id. None until the server has sent them, and with a
    /// server that has no votes. Kept while the app is open, so that a vote goes out also
    /// when the library is closed right after the press.
    static VOTES: RefCell<Option<HashMap<String, Vote>>> = const { RefCell::new(None) };
}

/// Changes a recording's vote and gives the vote to send now.
fn change(id: &str, with: impl FnOnce(&mut Vote)) -> Option<i8> {
    VOTES.with(|v| {
        let mut votes = v.borrow_mut();
        let vote = votes.as_mut()?.entry(id.to_string()).or_default();
        with(vote);
        vote.next()
    })
}

/// The vote on a recording's row, or None while the votes are not known.
fn shown(id: &str) -> Option<i8> {
    VOTES.with(|v| Some(v.borrow().as_ref()?.get(id).map_or(0, |v| v.shown)))
}

impl Find {
    /// Asks for the votes when Admin tools turn on.
    pub(super) fn watch_votes(self) {
        Effect::new(move |_| {
            if !self.admin_tools.get() {
                return;
            }
            spawn_local(async move {
                let new = match search::admin_votes().await {
                    Ok(votes) => votes,
                    // The number of a recording without buttons is not known, so none
                    // are shown.
                    Err(e) => {
                        log::warn!("admin votes: {e:?}");
                        return;
                    }
                };
                VOTES.with(|v| {
                    let mut v = v.borrow_mut();
                    let sending = v.take().unwrap_or_default();
                    let sending = sending.into_iter().filter(|(_, v)| v.sent.is_some());
                    *v = new.map(|new| {
                        new.into_iter()
                            .map(|n| (n.id, Vote::saved(n.vote)))
                            .chain(sending)
                            .collect()
                    });
                });
                self.votes_rev.try_update(|n| *n += 1);
            });
        });
    }

    fn vote(self, id: String, by: i8) {
        self.admin_error.update(|e| {
            if e.as_ref().is_some_and(|(of, _)| *of == id) {
                *e = None;
            }
        });
        let mut next = change(&id, |v| v.step(by));
        self.votes_rev.update(|n| *n += 1);
        spawn_local(async move {
            while let Some(vote) = next {
                next = match search::admin_vote(&id, vote).await {
                    Ok(saved) => change(&id, |v| v.answered(saved)),
                    Err(e) => {
                        let reason = super::admin::reason(e);
                        let text = fill(VOTE_FAILED, &[("reason", &reason)]);
                        self.admin_error.try_set(Some((id.clone(), text)));
                        change(&id, Vote::failed)
                    }
                };
                self.votes_rev.try_update(|n| *n += 1);
            }
        });
    }
}

/// Up, the vote, and down. With no vote they show as "Hide from search" does: on the row
/// under the pointer. A vote shows on every row that has one (style.css).
pub(super) fn vote_buttons(f: Find, id: String) -> impl IntoView {
    let vote = {
        let id = id.clone();
        Memo::new(move |_| {
            f.votes_rev.track();
            f.admin_tools.get().then(|| shown(&id)).flatten()
        })
    };
    let known = Memo::new(move |_| vote.get().is_some());
    let number = move || vote_text(vote.get().unwrap_or(0));
    let button = move |id: String, by: i8| {
        let (icon, tip, off) = if by > 0 {
            (Icon::ChevronUp, VOTE_UP, Off::HighestVote)
        } else {
            (Icon::ChevronDown, VOTE_DOWN, Off::LowestVote)
        };
        view! {
            <OffButton
                class="find-vote"
                title=tip
                off=Signal::derive(move || (vote.get() == Some(by * MAX_VOTE)).then_some(off))
                on_press=Callback::new(move |_| f.vote(id.clone(), by))
            >
                <Icon kind=icon />
            </OffButton>
        }
    };
    move || {
        known.get().then(|| {
            view! {
                <span
                    class="find-votes"
                    class:voted=move || vote.get().is_some_and(|v| v != 0)
                    role="group"
                    aria-label=VOTE_LABEL
                >
                    {button(id.clone(), 1)}
                    <span class="find-vote-n" title=VOTE_TIP role="status">{number}</span>
                    {button(id.clone(), -1)}
                </span>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn votes_stop_at_the_limits() {
        let mut v = Vote::saved(5);
        v.step(1);
        v.step(1);
        assert_eq!(v.shown, 6);
        let mut v = Vote::saved(-6);
        v.step(-1);
        assert_eq!((v.shown, v.next()), (-6, None));
    }

    #[test]
    fn presses_during_a_request_go_out_together() {
        let mut v = Vote::default();
        v.step(1);
        assert_eq!(v.next(), Some(1));
        v.step(1);
        assert_eq!(v.next(), None);
        v.step(1);
        assert_eq!((v.shown, v.next()), (3, None));
        v.answered(1);
        assert_eq!((v.shown, v.next()), (3, Some(3)));
        v.answered(3);
        assert_eq!((v, v.clone().next()), (Vote::saved(3), None));
    }

    #[test]
    fn a_press_back_during_a_request_is_sent_too() {
        let mut v = Vote::default();
        v.step(1);
        assert_eq!(v.next(), Some(1));
        v.step(-1);
        v.answered(1);
        assert_eq!((v.shown, v.next()), (0, Some(0)));
    }

    #[test]
    fn a_failed_vote_goes_back_to_the_saved_one() {
        let mut v = Vote::saved(2);
        v.step(-1);
        assert_eq!(v.next(), Some(1));
        v.step(-1);
        v.failed();
        assert_eq!((v, v.clone().next()), (Vote::saved(2), None));
    }
}
