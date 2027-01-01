//! The options of the Record menu (`crate::record_to`): where new recordings go.
//! While a recording is made, each option says where that recording will be.

use crate::cloud::google_auth;
use crate::cloud::sync;
use crate::components::drive_settings::sign_in_note;
use crate::components::layer_panel::{layer_opt_class, menu_opt_class};
use crate::components::recording_folder::RecordMenuFolderLine;
use crate::components::recording_uploads::{blocked_by, POPUP_BLOCKED_SHORT};
use crate::components::switch_button::SwitchRow;
use crate::off;
use crate::record_to::{self, on_recording, OnRecording, RecordTo};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

const SIGN_IN: &str = "Sign in";
const SIGNING_IN: &str = "Signing in\u{2026}";
/// Android, which has no folder setting to show.
const ALSO_ON_DEVICE: &str = "Also saved on this device";
const NOT_KEPT: &str = "Deleted when this tab closes";

fn recording_note(what: OnRecording, in_browser: bool) -> &'static str {
    match what {
        OnRecording::File => "File only",
        OnRecording::Memory if in_browser => "Browser only",
        OnRecording::Memory => "Memory only",
        OnRecording::FileAndDrive => "File and Drive",
        OnRecording::Drive => "Drive",
        OnRecording::Stops => "Stops",
    }
}

#[component]
pub fn RecordMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    let chosen = Memo::new(move |_| record_to::chosen(state));
    let in_browser = move || record_to::is_browser(state);
    let note = move |to: RecordTo| {
        let what = on_recording(to, record_to::recording_in_file(state), state.is_tauri);
        state
            .recording_now()
            .then(|| recording_note(what, in_browser()))
    };
    let note_view = move |to: RecordTo| {
        move || note(to).map(|text| view! { <span class="rec-opt-note">{text}</span> })
    };
    let is_desktop = crate::recording_folder::is_desktop(state);
    view! {
        <div class="layer-panel-title rec-title">
            "Record mode"
            {move || state.recording_now().then(|| view! { <span>"This recording"</span> })}
        </div>
        <button
            class=move || {
                let class = menu_opt_class(chosen.get() == RecordTo::File, off::record_to_file(state));
                format!("{class} rec-opt")
            }
            aria-disabled=off::aria(off::record_to_file(state))
            title=move || off::title(state, "", off::record_to_file(state))
            on:click=move |ev| {
                if !off::refused(state, &ev, || off::record_to_file(state)) {
                    record_to::choose(state, RecordTo::File);
                }
            }
        >
            "To file"
            {move || off::record_to_file(state).is_none().then(|| note_view(RecordTo::File))}
        </button>
        // Desktop: the folder of the files (crate::recording_folder).
        {move || (is_desktop && chosen.get() == RecordTo::File)
            .then(|| view! { <RecordMenuFolderLine label="Saves to" /> })}
        <button
            class=move || format!("{} rec-opt", layer_opt_class(chosen.get() == RecordTo::Memory))
            on:click=move |_| record_to::choose(state, RecordTo::Memory)
        >
            {move || if in_browser() { "To this browser" } else { "To memory" }}
            {note_view(RecordTo::Memory)}
        </button>
        {move || (in_browser() && chosen.get() == RecordTo::Memory)
            .then(|| view! {
                <div class="rec-browser">
                    <SwitchRow
                        name="Keep for next visit"
                        on=Signal::derive(record_to::keeps_unsaved)
                        toggle=Callback::new(|()| {
                            record_to::set_keep_unsaved(!untrack(record_to::keeps_unsaved));
                        })
                    />
                    {move || (!record_to::keeps_unsaved())
                        .then(|| view! { <div class="drive-note">{NOT_KEPT}</div> })}
                </div>
            })}
        <DriveOption chosen note=Signal::derive(move || note(RecordTo::Drive)) />
        <button
            class=move || format!("{} rec-opt", layer_opt_class(chosen.get() == RecordTo::Nowhere))
            on:click=move |_| record_to::choose(state, RecordTo::Nowhere)
        >
            "Monitor only"
            {note_view(RecordTo::Nowhere)}
        </button>
    }
}

/// "To Google Drive", where sign-in is offered. Signed out, a press opens Google's
/// sign-in, and the option is chosen once that has succeeded. Under it: where the
/// recording is kept too, and why recordings don't get to Drive now.
#[component]
fn DriveOption(chosen: Memo<RecordTo>, note: Signal<Option<&'static str>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let offered =
        Memo::new(move |_| state.drive.available().get() || state.drive.save_recordings().get());
    let is_chosen = Memo::new(move |_| chosen.get() == RecordTo::Drive);
    let signed_in = state.drive.signed_in();
    let signing_in = state.drive.signing_in();
    let press = move |_| record_to::choose(state, RecordTo::Drive);
    // Chosen before, and signed out by Google: recordings wait for the sign-in.
    let needs_sign_in =
        Memo::new(move |_| is_chosen.get() && !signed_in.get() && state.drive.available().get());
    let option_note = move || {
        if signed_in.get() || is_chosen.get() {
            note.get()
        } else if signing_in.get() {
            Some(SIGNING_IN)
        } else {
            Some(SIGN_IN)
        }
    };
    let is_desktop = crate::recording_folder::is_desktop(state);
    view! {
        <Show when=move || offered.get()>
            <button
                class=move || format!("{} rec-opt", layer_opt_class(is_chosen.get()))
                data-testid="rec-to-drive"
                disabled=move || signing_in.get()
                on:click=press
            >
                "To Google Drive"
                {move || option_note().map(|text| view! { <span class="rec-opt-note">{text}</span> })}
            </button>
            <div class="rec-drive" data-testid="rec-drive">
                {move || (is_chosen.get() && state.is_tauri).then(|| if is_desktop {
                    view! { <RecordMenuFolderLine label="Also in" /> }.into_any()
                } else {
                    view! { <div class="drive-note">{ALSO_ON_DEVICE}</div> }.into_any()
                })}
                {move || is_chosen.get().then(|| blocked_by(state)).flatten().map(|why| view! {
                    <div class="rec-drive-problem">
                        <span class="drive-note drive-warning">
                            {why}
                            // The apps have the file: "Also in".
                            {move || (!state.is_tauri).then(|| if record_to::is_browser(state) {
                                ". Recordings stay in this browser."
                            } else {
                                ". Recordings stay in memory."
                            })}
                        </span>
                        {needs_sign_in.get().then(|| view! {
                            <button
                                class="setting-button drive-button"
                                disabled=move || signing_in.get()
                                on:click=press
                            >{move || if signing_in.get() { SIGNING_IN } else { SIGN_IN }}</button>
                        })}
                    </div>
                })}
                // The apps wait up to 5 minutes for Google's page.
                {move || (signing_in.get() && google_auth::provider().is_native()).then(|| view! {
                    <div class="rec-drive-buttons">
                        <button
                            class="setting-button drive-button"
                            on:click=move |_| sync::cancel_sign_in()
                        >"Cancel sign-in"</button>
                    </div>
                })}
                {move || (!signed_in.get()).then(|| sign_in_note(state, POPUP_BLOCKED_SHORT))}
            </div>
        </Show>
    }
}
