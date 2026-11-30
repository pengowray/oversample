//! Site admins only: hiding a recording from the search listings, and the Hidden
//! recordings list, where each one can be put back. The server decides who is an admin
//! (`search_client::admin_me`); everyone else sees none of this.

use std::cell::RefCell;
use std::collections::HashSet;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::search_client::{self as search, AdminError, HiddenItem};
use crate::state::store_fields::*;

use super::model::{Find, HiddenList, Selected};
use super::text::*;

thread_local! {
    /// Recordings hidden while the app has been open. The server's counts catch up a
    /// few seconds after a hide and the browser may hold older pages, so result pages
    /// leave these out until they are put back.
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
        // Signed out (or no longer an admin) while the hidden list shows: back to All
        // recordings.
        let selected = self.selected;
        Effect::new(move |_| {
            if !admin.get() && selected.with_untracked(|s| *s == Selected::Hidden) {
                selected.set(Selected::All);
            }
        });
        // An admin's Hidden recordings row shows how many there are.
        Effect::new(move |_| {
            if admin.get() {
                self.refresh_hidden();
            }
        });
        // The hidden list is asked for each time it is opened.
        let showing = Memo::new(move |_| selected.with(|s| *s == Selected::Hidden));
        Effect::new(move |_| {
            if showing.get() {
                self.load_hidden();
            }
        });
    }

    pub(super) fn load_hidden(self) {
        self.hidden.set(HiddenList::Loading);
        self.refresh_hidden();
    }

    /// Asks for the hidden list again and keeps showing the old one until it arrives,
    /// so the count on the Hidden recordings row does not blink.
    fn refresh_hidden(self) {
        let hidden = self.hidden;
        spawn_local(async move {
            let list = match search::hidden().await {
                Ok(items) => HiddenList::Loaded(items),
                Err(e) => HiddenList::Failed(reason(e)),
            };
            hidden.try_set(list);
        });
    }

    fn hide(self, id: String) {
        let Find {
            recs,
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
                    // The row goes from the list now; the server's counts follow later.
                    let mut removed = false;
                    recs.items.try_update(|items| {
                        let before = items.len();
                        items.retain(|i| i.id != id);
                        removed = items.len() < before;
                    });
                    if removed {
                        recs.total.try_update(|t| *t = t.saturating_sub(1));
                    }
                    self.refresh_hidden();
                }
                Err(e) => {
                    admin_error.try_set(Some((id, fill(HIDE_FAILED, &[("reason", &reason(e))]))));
                }
            }
        });
    }

    fn unhide(self, id: String) {
        let Find {
            hidden,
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
                    hidden.try_update(|list| {
                        if let HiddenList::Loaded(items) = list {
                            items.retain(|h| h.item.id != id);
                        }
                    });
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
fn action(f: Find, id: String, unhide: bool) -> impl IntoView {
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
    move || f.admin.get().then(|| action(f, id.clone(), false))
}

/// When and by whom a hidden recording was hidden, and "Show in search again".
pub(super) fn unhide_action(f: Find, h: &HiddenItem) -> impl IntoView {
    let when = (h.hidden_at > 0).then(|| date_of(h.hidden_at));
    let text = match (when, h.hidden_by.trim()) {
        (Some(d), "") => fill(HIDDEN_ON, &[("date", &d)]),
        (Some(d), by) => fill(HIDDEN_ON_BY, &[("date", &d), ("who", by)]),
        (None, "") => String::new(),
        (None, by) => fill(HIDDEN_BY, &[("who", by)]),
    };
    view! {
        <span class="find-hidden-end">
            <span>{text}</span>
            {action(f, h.item.id.clone(), true)}
        </span>
    }
}
