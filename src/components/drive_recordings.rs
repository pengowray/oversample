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
use leptos::prelude::*;

const TITLE: &str = "Recordings in Google Drive";
const SIGN_IN: &str = "Sign in to see the recordings that Oversample saved to your Google Drive.";
const LOADING: &str = "Loading recordings\u{2026}";
const NONE: &str = "No recordings saved by Oversample in this Google account.";
const ONLY_OWN: &str = "Oversample can't see other files in your Drive.";
const UNREACHABLE: &str = "Can't reach Google Drive.";
const REFUSED: &str = "Google Drive refused the request.";

/// Rows shown at first, and added by "Show more".
const ROWS: usize = 100;

/// What the dialog shows under the uploads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    SignIn,
    Loading,
    /// Why there is no list.
    Problem(&'static str),
    List,
}

fn shown(state: AppState) -> Shown {
    if !state.drive.signed_in().get() {
        return match state.drive.sign_in_status().get() {
            SignInStatus::Asked => Shown::Loading,
            SignInStatus::NoAnswer => Shown::Problem(UNREACHABLE),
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
    let shown = Memo::new(move |_| shown(state));
    let content = move || match shown.get() {
        Shown::SignIn => sign_in_block(state, SIGN_IN).into_any(),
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
                >"Show more"</button>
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
    let buttons = {
        let name = name.clone();
        move || {
            // The busy button has the place of Open, so that a second press on Open
            // does not cancel.
            let busy = |content: AnyView| {
                view! {
                    <button class="xc-btn xc-btn-small find-rec-load busy" disabled=true>
                        {content}
                    </button>
                }
            };
            match opening.get() {
                Some(DriveOpening::Downloading(percent)) => {
                    let id = recording.id.clone();
                    // Nothing is known before the end of the first part, which can
                    // be the whole recording.
                    let progress = if percent == 0 {
                        view! { <span class="find-spinner" role="img" aria-label="Downloading"></span> }
                            .into_any()
                    } else {
                        format!("{percent}%").into_any()
                    };
                    view! {
                        <button
                            class="xc-btn xc-btn-small"
                            aria-label=format!("Cancel the download of {name}")
                            on:click=move |_| drive_library::cancel(&id)
                        >"Cancel"</button>
                        {busy(progress)}
                    }
                    .into_any()
                }
                Some(DriveOpening::Opening) => busy("Opening\u{2026}".into_any()).into_any(),
                Some(DriveOpening::Failed(_)) | None => {
                    let recording = recording.clone();
                    let (text, class) = if is_open.get() {
                        ("Show", "xc-btn xc-btn-small find-rec-load secondary")
                    } else {
                        ("Open", "xc-btn xc-btn-small find-rec-load")
                    };
                    view! {
                        <button
                            class=class
                            aria-label=format!("{text} {name}")
                            on:click=move |_| drive_library::open(state, recording.clone())
                        >{text}</button>
                    }
                    .into_any()
                }
            }
        }
    };
    view! {
        <li class="drive-recording" data-testid="drive-recording">
            <span class="drive-recording-name">{name}</span>
            <span class="drive-recording-facts">{facts}</span>
            {link}
            {move || failure().map(|text| view! {
                <span class="drive-recording-error">{text}</span>
            })}
            <div class="drive-recording-buttons">{buttons}</div>
        </li>
    }
}
