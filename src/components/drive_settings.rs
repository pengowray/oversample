//! The "Google Drive" group in the Settings window (`crate::cloud`). Shown
//! only when Google sign-in is offered: on the web when the server has it set
//! up, on the desktop when the build has a Google client, and on Android when
//! the phone has Google Play services.

use crate::cloud::google_auth::{self, Provider};
use crate::cloud::recordings::{self, CopyState};
use crate::cloud::store;
use crate::cloud::sync;
use crate::components::recording_uploads::{RecordingUploadList, RecordingUploadSettings};
use crate::state::store_fields::*;
use crate::state::{AppState, DeviceOnly, DriveCheck, DriveProblem, DriveSignInProblem};
use leptos::prelude::*;

const SIGNED_OUT_NOTE: &str = "Sign in to keep copies of your annotations and projects in an \"Oversample\" folder in your Google Drive. You can save new recordings there too.";
const SIGNED_OUT_NOTE_DESKTOP: &str = "Sign in, then turn on \"Save new recordings\" to keep copies of them in an \"Oversample\" folder in your Google Drive.";
const SIGNING_IN_NOTE: &str = "Use the Google window to finish signing in.";
/// Desktop: sign-in happens in the system's web browser.
const SIGNING_IN_NOTE_DESKTOP: &str = "Google's sign-in page is open in your web browser. Sign in there and allow access to Google Drive.";
const SIGN_IN_DENIED: &str = "Sign-in cancelled.";
const SIGN_IN_TIMED_OUT: &str = "Sign-in timed out after 5 minutes.";
const SIGN_IN_FAILED: &str = "Sign-in failed.";
const SIGN_IN_NOT_REGISTERED: &str =
    "Sign-in failed. This build of the app is not registered with Google.";
/// Desktop, which has no copies of annotations that could be waiting.
const UNREACHABLE_DESKTOP: &str = "Can't reach Google Drive.";
const CHECK_RUNNING: &str = "Looking for the Oversample folder in Google Drive\u{2026}";
const CHECK_FAILED: &str = "Couldn't check Google Drive.";

/// Desktop, while it copies recordings only (see `cloud::sync`).
const NOT_ON_DESKTOP: &str = "Not available on desktop yet";
const CHECK_NOT_FOUND: &str = "No annotations or projects found in Google Drive.";

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The result of the desktop app's read-only check of Google Drive.
fn check_text(c: DriveCheck) -> String {
    match c {
        DriveCheck::Checking => CHECK_RUNNING.to_string(),
        DriveCheck::Found {
            annotations,
            projects,
        } => format!(
            "Oversample folder found in Google Drive: {}, {}.",
            count(annotations, "annotation file", "annotation files"),
            count(projects, "project", "projects")
        ),
        DriveCheck::NotFound => CHECK_NOT_FOUND.to_string(),
        DriveCheck::Failed => CHECK_FAILED.to_string(),
    }
}

/// Desktop with no credential store (some Linux set-ups).
const NOT_KEPT: &str = "Signed in until Oversample closes, because no keyring is available.";
const POPUP_BLOCKED: &str = "Google sign-in pop-up blocked. Allow pop-ups for this site, then press \"Sign in with Google\".";
const SESSION_ENDED: &str = "Signed out of Google Drive. Changes are saved on this device.";
const UNREACHABLE: &str =
    "Can't reach Google Drive. Changes are saved on this device and will upload later.";
const FULL: &str =
    "Google Drive storage is full. Changes are saved on this device. Free up space, then press Retry.";
const REFUSED: &str =
    "Google Drive rejected a change. Changes are saved on this device and will upload later.";


fn problem_text(p: DriveProblem) -> String {
    match p {
        DriveProblem::Unreachable => UNREACHABLE.to_string(),
        DriveProblem::Full => FULL.to_string(),
        DriveProblem::Refused => REFUSED.to_string(),
        // Drive no longer shows the Oversample folder (see `DriveProblem`).
        DriveProblem::FolderMissing => format!(
            "Can't find the Oversample folder in Google Drive. Copying to Drive is paused. \
             Everything is still saved {}. If you deleted the folder, it may be in Drive's trash.",
            store::here()
        ),
        DriveProblem::FilesMissing(n) => format!(
            "{n} files are missing from the Oversample folder in Google Drive. They are still saved \
             {}. If you didn't delete them, check Drive's trash.",
            store::here()
        ),
    }
}

/// What the Drive copies are of. It labels the state, so the state alone
/// ("Saved") is not read as recordings being saved to Drive.
const COPIES_LABEL: &str = "Annotations and projects";

const MOVE_BUTTON: &str = "Move to Google Drive";

/// What is still only in the device store, e.g. "Only on this device: 12
/// annotation files, 2 projects".
fn device_only_text(d: DeviceOnly) -> String {
    let mut parts = Vec::new();
    if d.annotations > 0 {
        parts.push(count(d.annotations, "annotation file", "annotation files"));
    }
    if d.projects > 0 {
        parts.push(count(d.projects, "project", "projects"));
    }
    format!("Only {}: {}", store::here(), parts.join(", "))
}

/// The state of the Drive copies while signed in, shown beside COPIES_LABEL.
fn status_text(uploading: bool, waiting: usize) -> String {
    if uploading {
        "Saving\u{2026}".to_string()
    } else if waiting == 1 {
        "1 file waiting to upload".to_string()
    } else if waiting > 1 {
        format!("{waiting} files waiting to upload")
    } else {
        "Saved".to_string()
    }
}

/// Why the last sign-in did not succeed, shown under a button that opens it.
/// `popup_blocked`: what to say when the browser blocked Google's window.
pub(super) fn sign_in_note(
    state: AppState,
    popup_blocked: &'static str,
) -> impl Fn() -> Option<AnyView> + Copy {
    move || {
        if state.drive.signing_in().get() {
            return None;
        }
        let (text, class) = if state.drive.popup_blocked().get() {
            (popup_blocked, "drive-note setting-error")
        } else {
            match state.drive.sign_in_problem().get()? {
                DriveSignInProblem::Denied => (SIGN_IN_DENIED, "drive-note"),
                DriveSignInProblem::NotRegistered => {
                    (SIGN_IN_NOT_REGISTERED, "drive-note drive-warning")
                }
                DriveSignInProblem::TimedOut => (SIGN_IN_TIMED_OUT, "drive-note drive-warning"),
                DriveSignInProblem::Failed => (SIGN_IN_FAILED, "drive-note drive-warning"),
            }
        };
        Some(view! { <div class=class>{text}</div> }.into_any())
    }
}

/// Signed out: the sign-in button. `note` says what signing in does, so it comes
/// before the button. While Google's window is open, a line about that window
/// replaces it.
pub(super) fn sign_in_block(state: AppState, note: &'static str) -> impl IntoView {
    let native = google_auth::provider().is_native();
    // Android: Google's screen opens over the app, like the web pop-up.
    let signing_in_note = if google_auth::provider() == Provider::Desktop {
        SIGNING_IN_NOTE_DESKTOP
    } else {
        SIGNING_IN_NOTE
    };
    let buttons = move || {
        let signing_in = state.drive.signing_in().get();
        view! {
            <div class="drive-note">{if signing_in { signing_in_note } else { note }}</div>
            <div class="setting-row">
                <button
                    class="setting-button drive-button"
                    disabled=signing_in
                    on:click=move |_| sync::sign_in(state)
                >{if signing_in { "Signing in\u{2026}" } else { "Sign in with Google" }}</button>
                // Desktop and Android: a sign-in that is still waiting can be stopped.
                {(signing_in && native).then(|| view! {
                    <button
                        class="setting-button drive-button"
                        on:click=move |_| sync::cancel_sign_in()
                    >"Cancel"</button>
                })}
            </div>
        }
    };
    view! {
        {buttons}
        {sign_in_note(state, POPUP_BLOCKED)}
    }
}

#[component]
pub(crate) fn DriveSettings() -> impl IntoView {
    let state = expect_context::<AppState>();

    let signed_out = move || {
        let note = if state.drive.session_ended().get() {
            SESSION_ENDED
        } else if google_auth::provider() == Provider::Desktop {
            SIGNED_OUT_NOTE_DESKTOP
        } else {
            SIGNED_OUT_NOTE
        };
        view! {
            {sign_in_block(state, note)}
            <RecordingUploadList in_settings=true />
        }
    };

    // Web: the state of the Drive copies, or the last problem.
    let web_status = move || {
        view! {
            {move || match state.drive.problem().get() {
                Some(p) => view! {
                    <div class="drive-note drive-warning">{problem_text(p)}</div>
                }.into_any(),
                None => view! {
                    <div class="setting-row">
                        <span class="setting-label">{COPIES_LABEL}</span>
                        <span class="drive-status drive-copies-status">
                            {move || status_text(
                                state.drive.uploading().get(),
                                state.drive.waiting().get(),
                            )}
                        </span>
                    </div>
                    // Made while signed out: still only here until moved.
                    {move || state.drive.device_only().get().filter(|d| !d.is_empty()).map(|d| {
                        let moving = state.drive.moving().get();
                        let failed = state.drive.move_failed().get();
                        view! {
                            <div class="drive-note">{device_only_text(d)}</div>
                            {(failed > 0).then(|| view! {
                                <div class="drive-note drive-warning">
                                    {format!("Couldn't move {}.", count(failed, "file", "files"))}
                                </div>
                            })}
                            <div class="setting-row">
                                <span></span>
                                <button
                                    class="setting-button drive-button"
                                    disabled=moving
                                    on:click=move |_| sync::move_device_to_account(state)
                                >{if moving { "Moving\u{2026}" } else { MOVE_BUTTON }}</button>
                            </div>
                        }
                    })}
                }.into_any(),
            }}
        }
    };

    // Desktop: the list of recordings says so, and has a Retry.
    let listed_unreachable = Memo::new(move |_| {
        state.drive.check_only().get()
            && state
                .drive
                .recording_uploads()
                .with(|l| l.iter().any(|u| u.state == CopyState::Unreachable))
    });

    // Drive could not be reached, or refused something.
    let can_retry = move || {
        !listed_unreachable.get()
            && (state.drive.problem().get().is_some()
                || (state.drive.check_only().get()
                    && state.drive.read_only_check().get() == Some(DriveCheck::Failed)))
    };

    // The account gets a line of its own so a full address fits the narrow
    // column. Under it: the copies of annotations and projects, the recordings,
    // then Sign out.
    let signed_in = move || {
        view! {
            <div class="setting-row">
                <span
                    class="drive-account"
                    title=move || state.drive.email().get().unwrap_or_default()
                >
                    {move || state.drive.email().get().unwrap_or_else(|| "Signed in".to_string())}
                </span>
            </div>
            {move || (!state.drive.persistent().get()).then(|| view! {
                <div class="drive-note">{NOT_KEPT}</div>
            })}
            {move || if state.drive.check_only().get() {
                // No copies here yet: the read-only check's result.
                let check = state.drive.read_only_check().get();
                let unreachable = state.drive.problem().get() == Some(DriveProblem::Unreachable);
                view! {
                    <div class="setting-row">
                        <span class="setting-label">{COPIES_LABEL}</span>
                        <span class="drive-status">{NOT_ON_DESKTOP}</span>
                    </div>
                    {(unreachable && !listed_unreachable.get()).then(|| view! {
                        <div class="drive-note drive-warning">{UNREACHABLE_DESKTOP}</div>
                    })}
                    {check.filter(|_| !unreachable).map(|c| {
                        let class = if c == DriveCheck::Failed {
                            "drive-note drive-warning"
                        } else {
                            "drive-note"
                        };
                        view! { <div class=class>{check_text(c)}</div> }
                    })}
                }.into_any()
            } else {
                view! { {web_status()} }.into_any()
            }}
            <RecordingUploadSettings />
            <RecordingUploadList in_settings=true />
            <div class="setting-row">
                {move || if can_retry() {
                    view! {
                        <button
                            class="setting-button drive-button"
                            on:click=move |_| {
                                sync::retry();
                                recordings::retry();
                            }
                        >"Retry"</button>
                    }.into_any()
                } else {
                    view! { <span></span> }.into_any()
                }}
                <button
                    class="setting-button drive-button"
                    on:click=move |_| sync::sign_out(state)
                >"Sign out"</button>
            </div>
        }
    };

    view! {
        <Show when=move || state.drive.available().get()>
            <div class="setting-group drive-settings">
                <div class="setting-group-title">"Google Drive"</div>
                {move || if state.drive.signed_in().get() {
                    signed_in().into_any()
                } else {
                    signed_out().into_any()
                }}
            </div>
        </Show>
    }
    .into_any()
}
