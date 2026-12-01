//! Site admins only: hiding a recording from the search listings, and three lists:
//! Hidden recordings, where each one can be put back, and Likely talking and Silent,
//! for finding recordings to hide. The server decides who is an admin
//! (`search_client::admin_me`); everyone else sees none of this.

use std::cell::RefCell;
use std::collections::HashSet;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::search_client::{self as search, AdminError, AdminItem, AdminList, ADMIN_LIST_MAX};
use crate::state::store_fields::*;

use super::model::{Find, ListState, Selected};
use super::text::*;

thread_local! {
    /// Recordings hidden while the app has been open. The server's counts catch up a
    /// few seconds after a hide and the browser may hold older pages, so result pages
    /// and the review lists leave these out until they are put back.
    static HIDDEN_NOW: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Whether a recording was hidden while the app has been open.
pub(super) fn hidden_now(id: &str) -> bool {
    HIDDEN_NOW.with(|h| h.borrow().contains(id))
}

/// Why an admin request failed, after "Could not hide: ".
fn reason(e: AdminError) -> String {
    match e {
        AdminError::SignedOut => ADMIN_SIGNED_OUT.into(),
        AdminError::NotAdmin => ADMIN_NOT_ADMIN.into(),
        AdminError::NotFound => ADMIN_NOT_FOUND.into(),
        AdminError::Unreachable => "the search server can't be reached".into(),
        AdminError::Other(m) => m,
    }
}

/// "2026-12-01", the date format of the result rows, from Unix seconds.
fn date_of(secs: i64) -> String {
    let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(secs as f64 * 1000.0));
    String::from(d.to_iso_string()).chars().take(10).collect()
}

/// The two lists for finding recordings to hide.
const REVIEW_LISTS: [AdminList; 2] = [AdminList::Talking, AdminList::Silent];

impl Find {
    /// Asks the server whether the signed-in account is an admin, whenever the sign-in
    /// changes. Signed out, nobody is: no request is made.
    pub(super) fn watch_admin(self) {
        let gen = StoredValue::new(0u64);
        let admin = self.admin;
        let signed_in = self.state.drive.signed_in();
        Effect::new(move |_| {
            gen.update_value(|g| *g += 1);
            if !signed_in.get() {
                admin.set(false);
                return;
            }
            let my = gen.get_value();
            spawn_local(async move {
                let yes = search::admin_me().await;
                if gen.try_get_value() == Some(my) {
                    admin.try_set(yes);
                }
            });
        });
        // Signed out (or no longer an admin) while an admin list shows, or the server
        // turned out not to have the list: back to All recordings.
        let selected = self.selected;
        let lists = self.lists;
        Effect::new(move |_| {
            let Some(list) = selected.with(Selected::admin_list) else {
                return;
            };
            if !admin.get() || lists.get(list).with(|l| *l == ListState::Missing) {
                selected.set(Selected::All);
            }
        });
        // An admin's list rows show how many recordings each list has.
        Effect::new(move |_| {
            if admin.get() {
                for list in AdminList::ALL {
                    self.refresh_list(list);
                }
            }
        });
        // A list is asked for each time it is opened.
        let showing = Memo::new(move |_| selected.with(Selected::admin_list));
        Effect::new(move |_| {
            if let Some(list) = showing.get() {
                self.load_list(list);
            }
        });
    }

    pub(super) fn load_list(self, list: AdminList) {
        self.lists.get(list).set(ListState::Loading);
        self.refresh_list(list);
    }

    /// Asks for a list again and keeps showing the old one until it arrives, so the
    /// count on its row does not blink.
    fn refresh_list(self, list: AdminList) {
        let state = self.lists.get(list);
        spawn_local(async move {
            let new = match search::admin_list(list).await {
                Ok(Some(mut items)) => {
                    let capped = items.len() >= ADMIN_LIST_MAX;
                    // The server may not have caught up with a hide yet.
                    if list != AdminList::Hidden {
                        items.retain(|i| !hidden_now(&i.item.id));
                    }
                    ListState::Loaded { items, capped }
                }
                Ok(None) => ListState::Missing,
                Err(e) => ListState::Failed(reason(e)),
            };
            state.try_set(new);
        });
    }

    fn hide(self, id: String) {
        let Find {
            recs,
            lists,
            admin_busy,
            admin_error,
            ..
        } = self;
        admin_error.set(None);
        admin_busy.set(Some(id.clone()));
        spawn_local(async move {
            let result = search::hide(&id).await;
            admin_busy.try_set(None);
            match result {
                Ok(()) => {
                    HIDDEN_NOW.with(|h| h.borrow_mut().insert(id.clone()));
                    // The row goes from the lists now; the server's counts follow later.
                    let mut removed = false;
                    recs.items.try_update(|items| {
                        let before = items.len();
                        items.retain(|i| i.id != id);
                        removed = items.len() < before;
                    });
                    if removed {
                        recs.total.try_update(|t| *t = t.saturating_sub(1));
                    }
                    for list in REVIEW_LISTS {
                        lists.get(list).try_update(|l| l.remove(&id));
                    }
                    // Asked again: the hidden list gains the recording, and a review
                    // list that the server cut at its limit gains the next one.
                    for list in AdminList::ALL {
                        self.refresh_list(list);
                    }
                }
                Err(e) => {
                    admin_error.try_set(Some((id, fill(HIDE_FAILED, &[("reason", &reason(e))]))));
                }
            }
        });
    }

    fn unhide(self, id: String) {
        let Find {
            lists,
            admin_busy,
            admin_error,
            ..
        } = self;
        admin_error.set(None);
        admin_busy.set(Some(id.clone()));
        spawn_local(async move {
            let result = search::unhide(&id).await;
            admin_busy.try_set(None);
            match result {
                Ok(()) => {
                    HIDDEN_NOW.with(|h| h.borrow_mut().remove(&id));
                    lists.hidden.try_update(|l| l.remove(&id));
                }
                Err(e) => {
                    admin_error.try_set(Some((id, fill(UNHIDE_FAILED, &[("reason", &reason(e))]))));
                }
            }
        });
    }
}

/// The action at the end of a row's second line: "Hide from search" on a result row,
/// "Show in search again" on a hidden one, then the error of the last try, if it failed.
/// `always`: "Hide from search" shows without hovering over the row.
fn action(f: Find, id: String, unhide: bool, always: bool) -> impl IntoView {
    let Find {
        admin_busy,
        admin_error,
        ..
    } = f;
    let id_busy = id.clone();
    let busy = Memo::new(move |_| admin_busy.with(|b| b.as_deref() == Some(id_busy.as_str())));
    let id_err = id.clone();
    let error = move || {
        admin_error.with(|e| {
            e.as_ref()
                .filter(|(eid, _)| *eid == id_err)
                .map(|(_, msg)| view! { <span class="find-more-error">{msg.clone()}</span> })
        })
    };
    let label = if unhide { UNHIDE } else { HIDE };
    // While the request runs: a spinner before the same label, so the row does not
    // move.
    view! {
        {error}
        <button
            class="find-admin-btn"
            class:find-admin-hide=!unhide
            class:find-admin-always=always
            disabled=move || admin_busy.with(Option::is_some)
            aria-busy=move || busy.get().then_some("true")
            on:click=move |_| {
                if unhide {
                    f.unhide(id.clone());
                } else {
                    f.hide(id.clone());
                }
            }
        >
            {move || busy.get().then(|| view! { <span class="find-spinner" aria-hidden="true"></span> })}
            {label}
        </button>
    }
}

/// "Hide from search", for admins, on a result row.
pub(super) fn hide_action(f: Find, id: String) -> impl IntoView {
    move || f.admin.get().then(|| action(f, id.clone(), false, false))
}

/// The end of a row in an admin list: the list's fact about the recording, then
/// "Show in search again" (Hidden recordings) or "Hide from search" (the review lists).
pub(super) fn list_row_end(f: Find, list: AdminList, h: &AdminItem) -> impl IntoView {
    let (text, unhide) = match list {
        AdminList::Hidden => (hidden_text(h), true),
        AdminList::Talking | AdminList::Silent => (review_measure(list, h), false),
    };
    view! {
        <span class="find-admin-end">
            <span>{text}</span>
            {action(f, h.item.id.clone(), unhide, !unhide)}
        </span>
    }
}

/// When and by whom a hidden recording was hidden.
fn hidden_text(h: &AdminItem) -> String {
    let when = (h.hidden_at > 0).then(|| date_of(h.hidden_at));
    match (when, h.hidden_by.trim()) {
        (Some(d), "") => fill(HIDDEN_ON, &[("date", &d)]),
        (Some(d), by) => fill(HIDDEN_ON_BY, &[("date", &d), ("who", by)]),
        (None, "") => String::new(),
        (None, by) => fill(HIDDEN_BY, &[("who", by)]),
    }
}
