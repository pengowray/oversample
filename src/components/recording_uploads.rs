//! Recordings and Google Drive in the UI (`crate::cloud::recordings`): the
//! rows in Settings, the row in the Info panel, the icon in the file list, and the
//! state and button in the heading. The Record menu's option is in `record_menu`.

use crate::cloud::recordings::{self, CopyState, Upload};
use crate::cloud::rules::upload::Stopped;
use crate::cloud::sync;
use crate::components::drive_settings::sign_in_note;
use crate::components::icons::Icon;
use crate::file_status::FileStatus;
use crate::record_to::{self, RecordTo};
use crate::state::store_fields::*;
use crate::state::{AppState, DriveProblem};
use leptos::prelude::*;

/// The heading's button.
pub(super) const SAVE_TO_DRIVE: &str = "Save to Google Drive";
const SETTING_LABEL: &str = "Save new recordings";
const MOBILE_DATA_LABEL: &str = "Upload recordings on mobile data";
pub(super) const POPUP_BLOCKED_SHORT: &str =
    "Google sign-in pop-up blocked. Allow pop-ups for this site, then try again.";

/// How many recordings Settings lists.
const LISTED: usize = 5;

pub(super) fn state_text(s: &CopyState) -> String {
    match s {
        CopyState::Waiting => "Waiting to upload".into(),
        CopyState::WaitingForWifi => "Waiting for Wi-Fi".into(),
        CopyState::Uploading(percent) => format!("Uploading {percent}%"),
        CopyState::Saved(_) => "Saved".into(),
        _ => problem_text(s).unwrap_or_default().into(),
    }
}

/// Why the recording is not uploaded, when the user has to do something or the
/// upload is late.
fn problem_text(s: &CopyState) -> Option<&'static str> {
    Some(match s {
        CopyState::WaitingForSignIn => "Not signed in",
        CopyState::OtherAccount => "For another account",
        CopyState::FolderMissing => "Can't find the Oversample folder",
        CopyState::Unreachable => "Can't reach Drive",
        CopyState::Stopped(Stopped::Full) => "Drive is full",
        CopyState::Stopped(Stopped::Refused) => "Drive refused the file",
        CopyState::Stopped(Stopped::Unreadable) => "Can't read the file",
        CopyState::Waiting
        | CopyState::WaitingForWifi
        | CopyState::Uploading(_)
        | CopyState::Saved(_) => return None,
    })
}

fn is_problem(s: &CopyState) -> bool {
    problem_text(s).is_some()
}

/// Whether every other recording in the queue waits for the same thing.
fn is_for_all(s: &CopyState) -> bool {
    matches!(
        s,
        CopyState::WaitingForWifi
            | CopyState::WaitingForSignIn
            | CopyState::FolderMissing
            | CopyState::Unreachable
            | CopyState::Stopped(Stopped::Full)
    )
}

/// Why new recordings do not get to Drive now, although the user wants them
/// there. Reactive.
pub(crate) fn blocked_by(state: AppState) -> Option<&'static str> {
    if !state.drive.save_recordings().get() {
        return None;
    }
    if state.drive.available().get() && !state.drive.signed_in().get() {
        return problem_text(&CopyState::WaitingForSignIn);
    }
    let full = state.drive.full().get();
    state.drive.recording_uploads().with(|l| {
        // Drive has space again when it takes a part of a recording.
        let goes_on = |u: &Upload| matches!(u.state, CopyState::Uploading(p) if p > 0);
        let full = full && !l.iter().any(goes_on);
        l.iter()
            .filter(|u| is_for_all(&u.state))
            .filter(|u| full || u.state != CopyState::Stopped(Stopped::Full))
            .find_map(|u| problem_text(&u.state))
    })
}

fn can_retry(s: &CopyState) -> bool {
    matches!(s, CopyState::Unreachable | CopyState::Stopped(_))
}

/// Takes the recording out of the queue. `problem`: nothing is uploaded now, so
/// "Cancel" could be read as something else.
fn cancel_button(id: String, name: String, problem: bool, class: &'static str) -> impl IntoView {
    let (text, label) = if problem {
        ("Don't upload", format!("Don't upload {name}"))
    } else {
        ("Cancel", format!("Cancel the upload of {name}"))
    };
    view! {
        <button
            class=class
            title="Don't upload this recording"
            aria-label=label
            on:click=move |_| recordings::cancel(&id)
        >{text}</button>
    }
}

/// Retry or Sign in, where that helps, and Cancel or Don't upload, for a queued
/// upload.
fn upload_buttons(
    state: AppState,
    id: String,
    name: String,
    copy: &CopyState,
    class: &'static str,
) -> impl IntoView {
    let retry = can_retry(copy).then(|| {
        view! { <button class=class on:click=move |_| recordings::retry()>"Retry"</button> }
    });
    let sign_in = (*copy == CopyState::WaitingForSignIn).then(|| {
        view! {
            <button
                class=class
                disabled=move || state.drive.signing_in().get()
                on:click=move |_| sync::sign_in(state)
            >
                {move || if state.drive.signing_in().get() { "Signing in\u{2026}" } else { "Sign in" }}
            </button>
        }
    });
    view! {
        {retry}
        {sign_in}
        {cancel_button(id, name, is_problem(copy), class)}
    }
}

/// Settings > Google Drive, signed in: the Record menu's "To Google Drive" as a
/// checkbox, and mobile data where the connection is known.
#[component]
pub fn RecordingUploadSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <label class="setting-row">
            <span class="setting-label">{SETTING_LABEL}</span>
            // It shows the stored choice, also when a press could not change it.
            <input
                type="checkbox"
                class="setting-checkbox"
                prop:checked=move || state.drive.save_recordings().get()
                on:change=move |ev| {
                    if event_target_checked(&ev) {
                        record_to::choose(state, RecordTo::Drive);
                    } else {
                        recordings::turn_off();
                    }
                    event_target::<web_sys::HtmlInputElement>(&ev)
                        .set_checked(state.drive.save_recordings().get_untracked());
                }
            />
        </label>
        {move || state.drive.network_known().get().then(|| view! {
            <label class="setting-row">
                <span class="setting-label">{MOBILE_DATA_LABEL}</span>
                <input
                    type="checkbox"
                    class="setting-checkbox"
                    prop:checked=recordings::mobile_data_allowed()
                    on:change=move |ev| recordings::allow_mobile_data(event_target_checked(&ev))
                />
            </label>
        })}
    }
}

/// The recordings that are not uploaded yet. What holds them all up is written
/// once, over the list. `in_settings`: the Google Drive group in Settings has
/// written the problems of all Drive copies over this list already.
#[component]
pub fn RecordingUploadList(#[prop(optional)] in_settings: bool) -> impl IntoView {
    let state = expect_context::<AppState>();
    let uploads = state.drive.recording_uploads();
    let count = Memo::new(move |_| uploads.with(|l| l.len()));
    let all = RwSignal::new(false);
    // The desktop app has no copies but those of recordings.
    let problems_shown = move || in_settings && !state.drive.check_only().get();
    // Written beside this list already: the sign-in, or a problem of all Drive
    // copies.
    let noted = move || {
        !state.drive.signed_in().get()
            || (problems_shown()
                && matches!(
                    state.drive.problem().get(),
                    Some(
                        DriveProblem::Unreachable
                            | DriveProblem::Full
                            | DriveProblem::FolderMissing
                    )
                ))
    };
    let held_up_by = Memo::new(move |_| {
        let reason = uploads.with(|l| l.iter().map(|u| &u.state).find(|s| is_for_all(s)).cloned());
        reason.filter(|_| !noted())
    });
    // With a problem there is a Retry for everything at the end of the group.
    let retry = Memo::new(move |_| {
        uploads.with(|l| l.iter().any(|u| can_retry(&u.state)))
            && state.drive.signed_in().get()
            && (!problems_shown() || state.drive.problem().get().is_none())
    });
    view! {
        <Show when=move || { count.get() > 0 }>
            <div class="recording-uploads" data-testid="recording-uploads">
                <div class="setting-row">
                    <span class="setting-label">
                        {move || match count.get() {
                            1 => "1 recording to upload".to_string(),
                            n => format!("{n} recordings to upload"),
                        }}
                    </span>
                    {move || held_up_by.get().map(|s| view! {
                        <span class="drive-status" class:upload-problem=is_problem(&s)>
                            {state_text(&s)}
                        </span>
                    })}
                    {move || retry.get().then(|| view! {
                        <button
                            class="setting-button drive-button"
                            on:click=move |_| recordings::retry()
                        >"Retry"</button>
                    })}
                </div>
                <For
                    each=move || {
                        let listed = if all.get() { usize::MAX } else { LISTED };
                        uploads.get().into_iter().take(listed)
                    }
                    key=|u: &Upload| u.id.clone()
                    let:upload
                >
                    {upload_row(state, upload)}
                </For>
                {move || (count.get() > LISTED && !all.get()).then(|| view! {
                    <button
                        class="setting-button drive-button recording-uploads-all"
                        on:click=move |_| all.set(true)
                    >{move || format!("Show all ({})", count.get())}</button>
                })}
            </div>
        </Show>
    }
}

fn upload_row(state: AppState, upload: Upload) -> impl IntoView {
    let Upload { id, name, .. } = upload;
    let for_state = id.clone();
    // The row is kept while its recording's progress changes.
    let copy = Memo::new(move |_| {
        state.drive.recording_uploads().with(|list| {
            list.iter()
                .find(|u| u.id == for_state)
                .map(|u| u.state.clone())
        })
    });
    let own_state = move || {
        copy.get()
            .filter(|s| !is_for_all(s) && *s != CopyState::Waiting)
    };
    let problem = Memo::new(move |_| copy.with(|s| s.as_ref().is_some_and(is_problem)));
    view! {
        <div class="recording-upload">
            <span class="recording-upload-name" title=name.clone()>{name.clone()}</span>
            {move || own_state().map(|s| view! {
                <span class="drive-status" class:upload-problem=is_problem(&s)>{state_text(&s)}</span>
            })}
            {move || cancel_button(
                id.clone(),
                name.clone(),
                problem.get(),
                "setting-button drive-button",
            )}
        </div>
    }
}

/// The Info panel's "Google Drive" row for a recording made in the app or opened
/// from Google Drive.
pub(crate) fn info_row(state: AppState, file: &crate::state::LoadedFile) -> AnyView {
    let can_save = recordings::can_save(file);
    let (file_id, name) = (file.id, file.name.clone());
    let copy = Memo::new(move |_| recordings::copy_of(state, file_id));
    let row = move || {
        let copy = copy.get();
        let signed_in = state.drive.signed_in().get();
        if copy.is_none() && !(can_save && signed_in) {
            return None;
        }
        let why = copy.as_ref().and_then(problem_text);
        let text = match &copy {
            Some(copy) if why.is_none() => state_text(copy),
            _ => "Not saved".to_string(),
        };
        let buttons = match &copy {
            None => view! {
                <button
                    class="hash-calc-btn"
                    aria-label=SAVE_TO_DRIVE
                    on:click=move |_| recordings::save_file(state, file_id)
                >"Save"</button>
            }
            .into_any(),
            Some(CopyState::Saved(copy)) => copy
                .link
                .clone()
                .map(|link| {
                    view! {
                        <a class="hash-calc-btn" href=link target="_blank" rel="noopener">
                            "View in Drive"
                        </a>
                    }
                })
                .into_any(),
            Some(queued) => recordings::upload_of(state, file_id)
                .map(|id| upload_buttons(state, id, name.clone(), queued, "hash-calc-btn"))
                .into_any(),
        };
        let waits_for_sign_in = copy == Some(CopyState::WaitingForSignIn);
        Some(view! {
            <div class="metadata-row drive-copy-row" data-testid="info-drive-row">
                <span class="setting-label">"Google Drive"</span>
                <span class="setting-value drive-copy-state" class:upload-problem=why.is_some()>{text}</span>
                {why.map(|why| view! { <span class="drive-copy-why">{why}</span> })}
                <span class="drive-copy-buttons">{buttons}</span>
            </div>
            {waits_for_sign_in.then(|| sign_in_note(state, POPUP_BLOCKED_SHORT))}
        })
    };
    view! { {row} }.into_any()
}

/// The cloud among a file's badges: it is in Google Drive, on its way there, or
/// has a problem. `only_saved`: only the first.
pub(crate) fn drive_icon(state: AppState, file_id: u64, only_saved: bool) -> impl IntoView {
    let shown = Memo::new(move |_| {
        let copy = recordings::copy_of(state, file_id)?;
        let (icon, text) = match (&copy, problem_text(&copy)) {
            (CopyState::Saved(_), _) => (Icon::Cloud, "Saved to Google Drive".to_string()),
            _ if only_saved => return None,
            (_, Some(why)) => (Icon::CloudOff, format!("Not in Google Drive: {why}")),
            _ => (
                Icon::CloudUp,
                format!("Google Drive: {}", state_text(&copy)),
            ),
        };
        Some((icon, text))
    });
    move || {
        shown.get().map(|(icon, text)| {
            view! {
                <span
                    class="badge-drive"
                    class:icon-warning=icon == Icon::CloudOff
                    role="img"
                    aria-label=text.clone()
                    title=text
                ><Icon kind=icon /></span>
            }
        })
    }
}

/// The id of the current file, when the heading offers to save it to Google Drive:
/// also after an upload that failed.
pub(crate) fn heading_save(state: AppState) -> Option<u64> {
    if !state.drive.signed_in().get() {
        return None;
    }
    let idx = state.library.current_index().get()?;
    let file_id = state.library.files().with(|files| {
        let file = files.get(idx).filter(|f| recordings::can_save(f))?;
        Some(file.id)
    })?;
    recordings::copy_of(state, file_id)
        .is_none_or(|copy| can_retry(&copy))
        .then_some(file_id)
}

/// The heading's "Save to Google Drive".
pub(crate) fn save_from_heading(state: AppState, file_id: u64) {
    if recordings::upload_of(state, file_id).is_some() {
        recordings::retry();
    } else {
        recordings::save_file(state, file_id);
    }
}

/// What the heading says about the current file's upload.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum HeadingUpload {
    Uploading(u8),
    /// It starts by itself.
    Waiting,
    WaitingForWifi,
    /// Why it is not uploaded.
    Problem(&'static str),
}

impl HeadingUpload {
    /// The badge in the heading. On phones it leaves out "to Google Drive".
    pub(crate) fn badge(self) -> impl IntoView {
        let (what, percent) = match self {
            HeadingUpload::Uploading(percent) => ("Uploading", Some(percent)),
            HeadingUpload::Waiting => ("Waiting to upload", None),
            HeadingUpload::WaitingForWifi => ("Waiting for Wi-Fi to upload", None),
            HeadingUpload::Problem(why) => {
                return view! {
                    <span class="badge-fact unsaved" title=why>
                        "Not in "<span class="badge-upload-where">"Google "</span>"Drive"
                    </span>
                }
                .into_any()
            }
        };
        view! {
            <span class="badge-fact badge-upload">
                {what}
                <span class="badge-upload-where">" to Google Drive"</span>
                {percent.map(|p| view! {
                    " "<span class="badge-upload-percent">{format!("{p}%")}</span>
                })}
            </span>
        }
        .into_any()
    }
}

/// The recording `file_id`, which is not saved otherwise, is being uploaded, or waits to
/// be. False with a problem.
pub(crate) fn is_kept_in_drive(state: AppState, file_id: u64) -> bool {
    matches!(
        recordings::copy_of(state, file_id),
        Some(CopyState::Uploading(_) | CopyState::Waiting | CopyState::WaitingForWifi)
    )
}

/// The upload of the current file, for the heading: while it goes on, and when it
/// has a problem. For a recording that is not saved otherwise, also while it
/// waits, and `None` with a problem, so that the heading says "File unsaved".
pub(crate) fn heading_upload(state: AppState) -> Option<HeadingUpload> {
    let idx = state.library.current_index().get()?;
    let (file_id, status) = state
        .library
        .files()
        .with(|files| files.get(idx).map(|f| (f.id, f.status)))?;
    let unsaved = status == FileStatus::Unsaved;
    match recordings::copy_of(state, file_id)? {
        CopyState::Uploading(percent) => Some(HeadingUpload::Uploading(percent)),
        CopyState::Waiting if unsaved => Some(HeadingUpload::Waiting),
        CopyState::WaitingForWifi if unsaved => Some(HeadingUpload::WaitingForWifi),
        copy if !unsaved => problem_text(&copy).map(HeadingUpload::Problem),
        _ => None,
    }
}
