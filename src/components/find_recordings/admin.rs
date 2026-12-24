//! Site admins only: hiding a recording from the search listings, and three lists:
//! Hidden recordings, where each one can be put back, and Likely talking and Silent or faint,
//! for finding recordings to hide, where a false alarm can be removed from the list.
//! A species' hidden recordings can also be listed under its own recordings
//! (`detail_pane.rs`). The server decides who is an admin (`search_client::admin_me`);
//! everyone else sees none of this, and neither does an admin who turned off the
//! "Admin tools" setting (`Find::admin_tools`).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::search_client::{
    self as search, AdminError, AdminItem, AdminList, QualityTag, RecordingItem, ADMIN_LIST_MAX,
    QUALITY_MAX_IDS,
};
use crate::state::store_fields::*;
use crate::state::AppState;

use super::model::{AdminAct, Find, ListState, Selected};
use super::text::*;

thread_local! {
    /// Recordings hidden while the app has been open. The server's counts catch up a
    /// few seconds after a hide and the browser may hold older pages, so result pages
    /// and the review lists leave these out until they are put back.
    static HIDDEN_NOW: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

thread_local! {
    /// Measured quality tags asked for while the app has been open, by recording id:
    /// None for a recording the server has no measurement of. Kept until the page is
    /// reloaded; the measurements change only when the server reads new ones.
    static QUALITY: RefCell<HashMap<String, Option<QualityTag>>> = RefCell::new(HashMap::new());
    /// Ids asked for and not answered yet.
    static QUALITY_ASKED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// The server has no `/search/admin/quality`: nothing more is asked.
    static QUALITY_MISSING: Cell<bool> = const { Cell::new(false) };
}

/// The measured quality tag of a recording, if the server sent one.
pub(super) fn quality_of(id: &str) -> Option<QualityTag> {
    QUALITY.with(|q| q.borrow().get(id).cloned().flatten())
}

/// Whether a recording was hidden while the app has been open.
pub(super) fn hidden_now(id: &str) -> bool {
    HIDDEN_NOW.with(|h| h.borrow().contains(id))
}

/// Why an admin request failed, after "Could not hide: " and the like.
pub(super) fn reason(e: AdminError) -> String {
    match e {
        AdminError::SignedOut => ADMIN_SIGNED_OUT.into(),
        AdminError::NotAdmin => ADMIN_NOT_ADMIN.into(),
        AdminError::NotFound => ADMIN_NOT_FOUND.into(),
        AdminError::Outdated => ADMIN_OUTDATED.into(),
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

/// Asks the server whether the signed-in account is a site admin, whenever the
/// sign-in changes, for the whole app: the "Admin tools" setting shows only to admins.
/// Signed out, nobody is: no request is made.
pub fn watch_site_admin(state: AppState) {
    let gen = StoredValue::new(0u64);
    let admin = state.drive.search_admin();
    let signed_in = state.drive.signed_in();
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
}

impl Find {
    /// Keeps the admin lists in step with `admin_tools`: asked for when it turns on
    /// (so turning the setting back on brings them back), and left when it turns off.
    pub(super) fn watch_admin(self) {
        let admin = self.admin_tools;
        // Signed out, no longer an admin or Admin tools turned off while an admin list
        // shows, or the server turned out not to have the list: back to All recordings.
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

    /// Admins only: asks the server for the measured quality of the rows the dialog
    /// shows (the recordings list and the admin lists), in batches, each id once while
    /// the app is open. No request is made for anyone else, and none after a server
    /// without the route answered 404.
    pub(super) fn watch_quality(self) {
        let Find {
            admin_tools: admin,
            recs,
            lists,
            quality_rev,
            random_rec,
            ..
        } = self;
        Effect::new(move |_| {
            if !admin.get() || QUALITY_MISSING.with(Cell::get) {
                return;
            }
            let mut ids: Vec<String> = recs
                .items
                .with(|items| items.iter().map(|i| i.id.clone()).collect());
            random_rec.with(|r| ids.extend(r.iter().map(|r| r.id.clone())));
            for list in AdminList::ALL {
                lists.get(list).with(|l| {
                    if let ListState::Loaded { items, .. } = l {
                        ids.extend(items.iter().map(|h| h.item.id.clone()));
                    }
                });
            }
            let new: Vec<String> = QUALITY_ASKED.with(|asked| {
                let mut asked = asked.borrow_mut();
                QUALITY.with(|known| {
                    let known = known.borrow();
                    ids.into_iter()
                        .filter(|id| !known.contains_key(id) && asked.insert(id.clone()))
                        .collect()
                })
            });
            if new.is_empty() {
                return;
            }
            spawn_local(async move {
                for batch in new.chunks(QUALITY_MAX_IDS) {
                    // Admin tools turned off while the batches went out.
                    if QUALITY_MISSING.with(Cell::get) || admin.try_get_untracked() != Some(true) {
                        break;
                    }
                    match search::admin_quality(batch).await {
                        Ok(Some(tags)) => {
                            QUALITY.with(|q| {
                                let mut q = q.borrow_mut();
                                for id in batch {
                                    q.insert(id.clone(), None);
                                }
                                for t in tags {
                                    q.insert(t.id.clone(), Some(t));
                                }
                            });
                            quality_rev.try_update(|n| *n += 1);
                        }
                        Ok(None) => QUALITY_MISSING.with(|m| m.set(true)),
                        // Asked again the next time the rows change.
                        Err(_) => break,
                    }
                }
                QUALITY_ASKED.with(|asked| {
                    let mut asked = asked.borrow_mut();
                    for id in &new {
                        asked.remove(id);
                    }
                });
            });
        });
    }

    pub(super) fn load_list(self, list: AdminList) {
        if !self.admin_tools.get_untracked() {
            return;
        }
        self.lists.get(list).set(ListState::Loading);
        self.refresh_list(list);
    }

    /// Asks for a list again and keeps showing the old one until it arrives, so the
    /// count on its row does not blink. Rows removed from the list with Remove from
    /// list keep their place (`load_list` starts the list afresh).
    fn refresh_list(self, list: AdminList) {
        if !self.admin_tools.get_untracked() {
            return;
        }
        let state = self.lists.get(list);
        spawn_local(async move {
            let new = match search::admin_list(list).await {
                Ok(Some(mut items)) => {
                    let capped = items.len() >= ADMIN_LIST_MAX;
                    // The server may not have caught up with a hide yet.
                    if list != AdminList::Hidden {
                        items.retain(|i| !hidden_now(&i.item.id));
                    }
                    ListState::loaded(items, capped)
                }
                Ok(None) => ListState::Missing,
                Err(e) => ListState::Failed(reason(e)),
            };
            state.try_update(|old| old.replace_keeping_removed(new));
        });
    }

    /// Sends one admin action for a recording, and updates the lists when it succeeds.
    fn run(self, id: String, act: AdminAct) {
        let Find {
            admin_tools,
            admin_busy,
            admin_error,
            ..
        } = self;
        if !admin_tools.get_untracked() {
            return;
        }
        admin_error.set(None);
        admin_busy.set(Some((id.clone(), act)));
        spawn_local(async move {
            let result = match act {
                AdminAct::Hide => search::hide(&id).await,
                AdminAct::Unhide => search::unhide(&id).await,
                AdminAct::Remove => search::dismiss(&id).await,
                AdminAct::Restore => search::restore(&id).await,
            };
            admin_busy.try_set(None);
            match result {
                Ok(()) => self.done(&id, act),
                Err(e) => {
                    let template = match act {
                        AdminAct::Hide => HIDE_FAILED,
                        AdminAct::Unhide => UNHIDE_FAILED,
                        AdminAct::Remove => REMOVE_FAILED,
                        AdminAct::Restore => RESTORE_FAILED,
                    };
                    admin_error.try_set(Some((id, fill(template, &[("reason", &reason(e))]))));
                }
            }
        });
    }

    fn done(self, id: &str, act: AdminAct) {
        let lists = self.lists;
        match act {
            AdminAct::Hide => self.hidden_here(id),
            AdminAct::Unhide => {
                HIDDEN_NOW.with(|h| h.borrow_mut().remove(id));
                lists.hidden.try_update(|l| l.remove(id));
                // A species' list gets the recording back.
                self.recs_reload.try_update(|n| *n += 1);
            }
            // The server takes the recording off both lists, and puts it back on both.
            AdminAct::Remove | AdminAct::Restore => {
                // Talking and quiet count toward the tier only while the recording is on
                // the lists, so its tag is asked for again (the list update below makes
                // `watch_quality` run).
                QUALITY.with(|q| q.borrow_mut().remove(id));
                for list in REVIEW_LISTS {
                    lists
                        .get(list)
                        .try_update(|l| l.set_removed(id, act == AdminAct::Remove));
                }
            }
        }
    }

    /// After a hide: the row goes from the lists now and joins Hidden recordings, so
    /// a species' "Show hidden recordings" count goes up at once; the server's counts
    /// follow later.
    fn hidden_here(self, id: &str) {
        let Find {
            recs,
            lists,
            random_rec,
            ..
        } = self;
        HIDDEN_NOW.with(|h| h.borrow_mut().insert(id.to_string()));
        let item: Option<RecordingItem> = recs
            .items
            .with_untracked(|items| items.iter().find(|i| i.id == id).cloned())
            .or_else(|| {
                random_rec
                    .with_untracked(|r| r.clone())
                    .filter(|r| r.id == id)
            })
            .or_else(|| {
                REVIEW_LISTS.iter().find_map(|l| {
                    lists.get(*l).with_untracked(|s| match s {
                        ListState::Loaded { items, .. } => items
                            .iter()
                            .find(|h| h.item.id == id)
                            .map(|h| h.item.clone()),
                        _ => None,
                    })
                })
            });
        if let Some(item) = item {
            let now = (js_sys::Date::now() / 1000.0) as i64;
            lists.hidden.try_update(|l| {
                if let ListState::Loaded { items, .. } = l {
                    if !items.iter().any(|h| h.item.id == id) {
                        // Who hid it arrives with the list from the server.
                        items.insert(
                            0,
                            AdminItem {
                                item,
                                hidden_by: String::new(),
                                hidden_at: now,
                                speech: None,
                                peak_db: None,
                                p95_db: None,
                                level: None,
                            },
                        );
                    }
                }
            });
        }
        let mut removed = false;
        recs.items.try_update(|items| {
            let before = items.len();
            items.retain(|i| i.id != id);
            removed = items.len() < before;
        });
        // A random pick can be from a page that is not loaded: it counts too.
        if random_rec.with_untracked(|r| r.as_ref().is_some_and(|r| r.id == id)) {
            random_rec.set(None);
            removed = true;
        }
        if removed {
            recs.total.try_update(|t| *t = t.saturating_sub(1));
        }
        for list in REVIEW_LISTS {
            lists.get(list).try_update(|l| l.remove(id));
        }
        // Asked again: the hidden list gets who hid the recording, and a review list
        // that the server cut at its limit gains the next one.
        for list in AdminList::ALL {
            self.refresh_list(list);
        }
    }
}

/// Admins only: the recording's measured quality on its second line, after the
/// recordist and licence, once the server has sent it: "Better: WAV, 384 kHz",
/// "Worse: wind noise 67%, clipped", or for a Normal row the file only. The tooltip
/// has every measurement. Nothing for a recording that was not measured.
///
/// On a phone the whole tag would push "Hide from search" onto a line of its own, so a
/// button shows the tier word and the first fact, with how many more there are
/// ("Worse: wind noise 67% +3"); a tap on it shows the whole tag on a line under the
/// row's second line (style.css).
pub(super) fn quality_tag(f: Find, id: String) -> impl IntoView {
    let Find {
        admin_tools: admin,
        quality_rev,
        ..
    } = f;
    // Outside the closure below, which runs again each time tags arrive.
    let open = RwSignal::new(false);
    move || {
        if !admin.get() {
            return None;
        }
        quality_rev.track();
        let t = quality_of(&id)?;
        let (tier, facts) = quality_tag_text(&t);
        let (_, first, more) = quality_tag_short(&t);
        // "voice over bat calls" comes before the tier word, as it is not a Worse
        // reason. On a phone it replaces the file facts of a row with no tier word.
        let prefix = quality_tag_prefix(&t);
        let sep = (tier.is_some() || !facts.is_empty()).then_some(" \u{00B7} ");
        let (first, more) = match (prefix, tier) {
            (Some(p), None) => (p.to_string(), None),
            _ => (first, more),
        };
        let class = match t.tier.as_str() {
            "better" => "find-tier find-tier-better",
            _ => "find-tier find-tier-worse",
        };
        let tip = quality_tip(&t);
        Some(view! {
            <button
                type="button"
                class="find-quality-short"
                title=tip.clone()
                aria-expanded=move || if open.get() { "true" } else { "false" }
                on:click=move |_| open.update(|o| *o = !*o)
            >
                // One span, so the spaces stay: the button is a flex box.
                <span>
                    {tier.map(|w| view! { <span class=class>{w}</span>" " })}
                    {first}
                    {more.map(|m| view! { " "<span class="find-quality-more">{m}</span> })}
                </span>
            </button>
            <span class="find-quality" class:open=move || open.get() title=tip>
                {prefix.map(|p| view! { {p}{sep} })}
                {tier.map(|w| view! { <span class=class>{w}</span>" " })}
                {facts}
            </span>
        })
    }
}

/// The error of the last admin action on a recording, if it failed: on a line of its
/// own under the row's buttons (style.css).
fn error_line(f: Find, id: String) -> impl IntoView {
    let admin_error = f.admin_error;
    move || {
        admin_error.with(|e| {
            e.as_ref()
                .filter(|(eid, _)| *eid == id)
                .map(|(_, msg)| view! { <span class="find-more-error">{msg.clone()}</span> })
        })
    }
}

/// A button for one admin action on one recording. While its request runs: a spinner
/// before the same label, so the row does not move. While any admin request runs, the
/// other admin buttons are disabled.
fn act_button(f: Find, id: String, act: AdminAct, class: &'static str) -> impl IntoView {
    let admin_busy = f.admin_busy;
    let id_busy = id.clone();
    let busy = Memo::new(move |_| {
        admin_busy.with(|b| b.as_ref().is_some_and(|(i, a)| *i == id_busy && *a == act))
    });
    let label = match act {
        AdminAct::Hide => HIDE,
        AdminAct::Unhide => UNHIDE,
        AdminAct::Remove => REMOVE_FROM_LIST,
        AdminAct::Restore => UNDO,
    };
    view! {
        <button
            class=class
            disabled=move || admin_busy.with(Option::is_some)
            aria-busy=move || busy.get().then_some("true")
            on:click=move |_| f.run(id.clone(), act)
        >
            {move || busy.get().then(|| view! { <span class="find-spinner" aria-hidden="true"></span> })}
            {label}
        </button>
    }
}

/// The end of a result row, for admins: "Hide from search", a text button that shows when
/// the row is hovered (style.css), and the vote.
pub(super) fn row_actions(f: Find, id: String) -> impl IntoView {
    move || {
        f.admin_tools.get().then(|| {
            view! {
                {error_line(f, id.clone())}
                <span class="find-row-admin">
                    {act_button(f, id.clone(), AdminAct::Hide, "find-admin-btn find-admin-hide")}
                    {super::votes::vote_buttons(f, id.clone())}
                </span>
            }
        })
    }
}

/// The end of a row in an admin list, or of a hidden row under a species: the list's
/// fact about the recording, then its actions.
/// - Hidden recordings: "Hidden {date} by {who}", "Show in search again".
/// - Likely talking and Silent or faint: the measure, "Hide from search" (a bordered button, as
///   hiding is what these lists are for) and "Remove from list" (a text button). After
///   Remove from list: "Removed from this list" and "Undo", a bordered button, as it is
///   then the row's one action, in the place of Remove from list.
pub(super) fn list_row_end(f: Find, list: AdminList, h: &AdminItem) -> impl IntoView {
    let id = h.item.id.clone();
    let end = match list {
        AdminList::Hidden => view! {
            <span class="find-admin-end">
                <span>{hidden_text(h)}</span>
                {act_button(f, id.clone(), AdminAct::Unhide, "find-admin-btn")}
            </span>
        }
        .into_any(),
        AdminList::Talking | AdminList::Silent => {
            let state = f.lists.get(list);
            let id_removed = id.clone();
            let removed = Memo::new(move |_| state.with(|s| s.is_removed(&id_removed)));
            let id = id.clone();
            let actions = move || {
                if removed.get() {
                    view! {
                        <span>{REMOVED_FROM_LIST}</span>
                        {act_button(f, id.clone(), AdminAct::Restore, "xc-btn xc-btn-small find-admin-outline")}
                    }
                    .into_any()
                } else {
                    view! {
                        {act_button(f, id.clone(), AdminAct::Hide, "xc-btn xc-btn-small find-admin-outline")}
                        {act_button(f, id.clone(), AdminAct::Remove, "find-admin-btn")}
                    }
                    .into_any()
                }
            };
            view! {
                <span class="find-admin-end">
                    <span
                        class="find-admin-fact"
                        title=(h.level.as_deref() == Some("faint")).then_some(FAINT_TIP)
                    >{review_measure(list, h)}</span>
                    <span class="find-admin-actions">{actions}</span>
                </span>
            }
            .into_any()
        }
    };
    view! {
        {error_line(f, id)}
        {end}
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
