//! The dialog "Recordings in Google Drive": the recordings that Oversample saved
//! to the user's Drive, on this device or another, and those that are still to be
//! uploaded. `cloud::drive_library` lists and opens them.

use crate::cloud::drive::DriveError;
use crate::cloud::drive_library;
use crate::cloud::rules::library::{self, Recording};
use crate::cloud::sync;
use crate::components::drive_settings::sign_in_block;
use crate::components::modal::Modal;
use crate::components::recording_uploads::RecordingUploadList;
use crate::state::store_fields::*;
use crate::state::{AppState, DriveListing, DriveOpening, DriveProblem, SignInStatus};
use leptos::html;
use leptos::prelude::*;

const TITLE: &str = "Recordings in Google Drive";
const SIGN_IN: &str = "Sign in to see the recordings that Oversample saved to your Google Drive.";
const LOADING: &str = "Loading recordings\u{2026}";
const NONE: &str = "No recordings saved by Oversample in this Google account.";
const ONLY_OWN: &str = "Oversample can't see other files in your Drive.";
const NOT_AVAILABLE: &str = "Google sign-in is not available.";
const UNREACHABLE: &str = "Can't reach Google Drive.";
const REFUSED: &str = "Google Drive refused the request.";

/// Rows shown at first, and added by "Show more".
const ROWS: usize = 100;

/// What the dialog shows under the uploads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    SignIn,
    NotAvailable,
    Loading,
    /// Why there is no list.
    Problem(&'static str),
    List,
}

/// Google sign-in is known not to be offered here (`cloud::sync::init`).
fn is_not_available(state: AppState) -> bool {
    state.drive.sign_in_status().get() == SignInStatus::Known && !state.drive.available().get()
}

/// Whether the Files panel has a button for this dialog. Reactive.
pub fn is_offered(state: AppState) -> bool {
    let wanted = state.drive.signed_in().get()
        || state.drive.save_recordings().get()
        || state.drive.session_ended().get();
    wanted && !is_not_available(state)
}

fn shown(state: AppState) -> Shown {
    if !state.drive.signed_in().get() {
        return match state.drive.sign_in_status().get() {
            SignInStatus::Asked => Shown::Loading,
            SignInStatus::NoAnswer => Shown::Problem(UNREACHABLE),
            SignInStatus::Known if is_not_available(state) => Shown::NotAvailable,
            SignInStatus::Known => Shown::SignIn,
        };
    }
    if state.drive.email().with(|e| e.is_none()) {
        // Drive has not said yet which account it is.
        return match state.drive.problem().get() {
            None => Shown::Loading,
            Some(DriveProblem::Unreachable) => Shown::Problem(UNREACHABLE),
            Some(_) => Shown::Problem(REFUSED),
        };
    }
    if state.drive.recordings().with(|r| r.is_some()) {
        return Shown::List;
    }
    listing_problem(state).map_or(Shown::Loading, Shown::Problem)
}

/// Why the last try to list the recordings failed.
fn listing_problem(state: AppState) -> Option<&'static str> {
    match state.drive.listing().get() {
        DriveListing::Failed(DriveError::Unreachable) => Some(UNREACHABLE),
        DriveListing::Failed(_) => Some(REFUSED),
        DriveListing::Done | DriveListing::Loading => None,
    }
}

fn problem(state: AppState, text: &'static str) -> impl IntoView {
    let retry = move |_| {
        if state.drive.email().with_untracked(|e| e.is_some()) {
            drive_library::load(state);
        } else {
            sync::retry();
        }
    };
    view! {
        <div class="drive-recordings-problem" role="alert">
            <span>{text}</span>
            <button class="xc-btn xc-btn-small" on:click=retry>"Retry"</button>
        </div>
    }
}

#[component]
pub fn DriveRecordings() -> impl IntoView {
    let state = expect_context::<AppState>();
    // Listed each time the dialog opens, and when an account signs in.
    Effect::new(move |_| {
        if state.drive.email().with(|e| e.is_some()) {
            drive_library::load(state);
        }
    });
    on_cleanup(move || drive_library::dialog_closed(state));
    let shown = Memo::new(move |_| shown(state));
    let account = move || {
        let email = state.drive.email().get()?;
        let count = state.drive.recordings().with(|r| r.as_ref().map(Vec::len));
        let count = count.filter(|n| *n > 0).map(|n| {
            let noun = if n == 1 { "recording" } else { "recordings" };
            format!(" \u{00b7} {n} {noun}")
        });
        Some(view! {
            <div class="drive-recordings-account">
                <span class="drive-recordings-email">{email}</span>
                {count}
            </div>
        })
    };
    let content = move || match shown.get() {
        Shown::SignIn => sign_in_block(state, SIGN_IN).into_any(),
        Shown::NotAvailable => {
            view! { <div class="drive-recordings-none">{NOT_AVAILABLE}</div> }.into_any()
        }
        Shown::Loading => view! {
            <div class="drive-recordings-loading" role="status">
                <span class="find-spinner" aria-hidden="true"></span>
                {LOADING}
            </div>
        }
        .into_any(),
        Shown::Problem(text) => problem(state, text).into_any(),
        Shown::List => view! {
            // The list from before stays when a new one does not come.
            {move || listing_problem(state).map(|text| problem(state, text))}
            {list(state)}
        }
        .into_any(),
    };
    view! {
        <Modal
            title=TITLE
            on_close=move |_| state.dialogs.drive_recordings_open().set(false)
            class="drive-recordings-dialog"
        >
            <div class="modal-body drive-recordings" data-testid="drive-recordings">
                {account}
                <RecordingUploadList />
                {content}
            </div>
        </Modal>
    }
}

fn list(state: AppState) -> impl IntoView {
    let recordings = state.drive.recordings();
    let count = Memo::new(move |_| recordings.with(|r| r.as_ref().map_or(0, Vec::len)));
    let limit = RwSignal::new(ROWS);
    view! {
        <Show
            when=move || { count.get() > 0 }
            fallback=|| view! {
                <div class="drive-recordings-none">
                    <p>{NONE}</p>
                    <p>{ONLY_OWN}</p>
                </div>
            }
        >
            <ul class="drive-recordings-list">
                <For
                    each=move || {
                        recordings.with(|r| {
                            let all = r.iter().flatten();
                            all.take(limit.get()).cloned().collect::<Vec<_>>()
                        })
                    }
                    // The user can rename it in Drive.
                    key=|r: &Recording| (r.id.clone(), r.name.clone(), r.size)
                    let:recording
                >
                    {row(state, recording)}
                </For>
            </ul>
            {move || (count.get() > limit.get()).then(|| view! {
                <button
                    class="xc-btn drive-recordings-more"
                    on:click=move |_| limit.update(|n| *n += ROWS)
                >{move || format!("Show {} more", ROWS.min(count.get() - limit.get()))}</button>
            })}
        </Show>
    }
}

fn row(state: AppState, recording: Recording) -> impl IntoView {
    let id = recording.id.clone();
    let opening = Memo::new(move |_| state.drive.openings().with(|o| o.get(&id).cloned()));
    let id = recording.id.clone();
    let is_open = Memo::new(move |_| drive_library::open_file(state, &id).is_some());
    let failure = move || match opening.get() {
        Some(DriveOpening::Failed(why)) => Some(format!("Couldn't open it: {why}")),
        _ => None,
    };
    let name = recording.name.clone();
    let facts = library::facts(&recording);
    let link = recording.link.clone().map(|link| {
        let label = format!("View {name} in Google Drive");
        view! {
            <a class="drive-recording-link" href=link target="_blank" rel="noopener" aria-label=label>
                "View in Drive"
            </a>
        }
    });
    let open_button = NodeRef::<html::Button>::new();
    let cancel_button = NodeRef::<html::Button>::new();
    let is_downloading =
        Memo::new(move |_| matches!(opening.get(), Some(DriveOpening::Downloading(_))));
    let cancel = {
        let (id, name) = (recording.id.clone(), name.clone());
        move || {
            let shown = is_downloading.get();
            // It goes when it is pressed and when the download ends. The keyboard
            // focus stays in the row.
            if !shown && has_focus(cancel_button) {
                focus(open_button);
            }
            shown.then(|| {
                let id = id.clone();
                view! {
                    <button
                        node_ref=cancel_button
                        class="xc-btn xc-btn-small"
                        aria-label=format!("Cancel the download of {name}")
                        on:click=move |_| drive_library::cancel(&id)
                    >"Cancel"</button>
                }
            })
        }
    };
    // Open turns into the progress and stays in its place: it keeps the keyboard
    // focus, and a second press on it does not cancel.
    let is_busy = Memo::new(move |_| opening.get().is_some_and(|o| o.is_busy()));
    let label = {
        let name = name.clone();
        move || match opening.get() {
            Some(DriveOpening::Downloading(0)) => format!("Downloading {name}"),
            Some(DriveOpening::Downloading(percent)) => format!("Downloading {name}: {percent}%"),
            Some(DriveOpening::Opening) => format!("Opening {name}"),
            _ if is_open.get() => format!("Show {name}"),
            _ => format!("Open {name}"),
        }
    };
    let text = move || match opening.get() {
        // Nothing is known before the end of the first part, which can be the
        // whole recording.
        Some(DriveOpening::Downloading(0)) => {
            view! { <span class="find-spinner" aria-hidden="true"></span> }.into_any()
        }
        Some(DriveOpening::Downloading(percent)) => format!("{percent}%").into_any(),
        Some(DriveOpening::Opening) => "Opening\u{2026}".into_any(),
        _ if is_open.get() => "Show".into_any(),
        _ => "Open".into_any(),
    };
    view! {
        <li class="drive-recording" data-testid="drive-recording">
            <span class="drive-recording-name">{name}</span>
            <span class="drive-recording-facts">{facts}</span>
            {link}
            {move || failure().map(|text| view! {
                <span class="drive-recording-error">{text}</span>
            })}
            <div class="drive-recording-buttons">
                {cancel}
                <button
                    node_ref=open_button
                    class="xc-btn xc-btn-small find-rec-load"
                    class:busy=move || is_busy.get()
                    class:secondary=move || is_open.get()
                    aria-disabled=move || is_busy.get().then_some("true")
                    aria-label=label
                    on:click=move |_| drive_library::open(state, recording.clone())
                >{text}</button>
            </div>
        </li>
    }
}

fn has_focus(button: NodeRef<html::Button>) -> bool {
    let active = document().active_element();
    let button = button.get_untracked();
    button.is_some_and(|b| b.is_same_node(active.as_deref()))
}

fn focus(button: NodeRef<html::Button>) {
    if let Some(button) = button.get_untracked() {
        let _ = button.focus();
    }
}
