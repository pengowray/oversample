//! Monitor, with the one menu for the mic: which one, its format, and the live sound's
//! output. The mic's name is only in the menu and the tooltip.

use crate::audio::microphone;
use crate::components::action_button::ActionButton;
use crate::components::bottom_toolbar::MicFormat;
use crate::components::icons::Icon;
use crate::components::layer_panel::layer_opt_class;
use crate::components::mic_chooser::{
    browser_default_chosen, system_default_chosen, MicDeviceList,
};
use crate::components::play_buttons::{is_open, toggles};
use crate::components::popup::Align;
use crate::state::store_fields::*;
use crate::state::{
    AppState, LayerPanel, MicAcquisitionState, MicPendingAction, MicStrategy, RecordReadyState,
};
use leptos::prelude::*;

#[component]
pub fn ListenButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let menu_open = is_open(state, LayerPanel::Mic);
    // A mic that was connected is in the list, which is now seen.
    Effect::new(move |_| {
        if menu_open.get() {
            state.mic.new_device_available().set(false);
        }
    });
    let ready = move || state.mic.acquisition_state().get() == MicAcquisitionState::Ready;
    let rec_ready =
        move || state.mic.record_ready_state().get() == RecordReadyState::AwaitingConfirmation;
    let muted = move || state.hearing_live() && state.mic.mute_output().get();
    let starting = Memo::new(move |_| {
        let is_starting = |action| microphone::is_starting(&state, action);
        // Also for "New live recording": on a phone, the Files panel with its button
        // closes when a mic is chosen.
        let pressed = !state.sound_in()
            && (is_starting(MicPendingAction::Listen) || state.mic.opening_live_file().get());
        // Record shows it when it was Record that opens the mic.
        let opening = state.mic.acquisition_state().get() == MicAcquisitionState::Acquiring
            && !is_starting(MicPendingAction::Record);
        !rec_ready() && (pressed || opening || (muted() && !ready()))
    });
    let armed = Memo::new(move |_| (state.hearing_live() && ready()) || rec_ready());
    let name = move || {
        if rec_ready() {
            "Rec ready\u{2026}"
        } else if starting.get() {
            "Readying\u{2026}"
        } else if muted() {
            "Muted"
        } else {
            "Monitor"
        }
    };
    let icon = move || {
        if rec_ready() || (muted() && ready()) {
            Some(Icon::Pause)
        } else {
            Some(Icon::Headphones)
        }
    };
    let mic_off = move || state.mic.strategy().get() == MicStrategy::None;
    let light = move || {
        if mic_off() {
            "mic-led off"
        } else if state.recording_now() {
            "mic-led rec"
        } else if state.hearing_live() {
            "mic-led listening"
        } else if state.mic.backend().get().is_some() || state.mic.device_info().get().is_some() {
            "mic-led ready"
        } else {
            "mic-led idle"
        }
    };
    let mic_title = move || {
        let mic = if mic_off() {
            "off".to_string()
        } else if browser_default_chosen(&state) {
            "Browser default".to_string()
        } else if let Some(info) = state.mic.device_info().get() {
            info.name
        } else if system_default_chosen(&state) {
            "System default".to_string()
        } else {
            "none chosen yet".to_string()
        };
        format!("Microphone: {mic}")
    };
    view! {
        <ActionButton
            class="listen-action"
            top_class=Signal::derive(move || {
                if armed.get() { "listen-btn mic-armed" } else { "listen-btn" }.to_string()
            })
            icon=Signal::derive(icon)
            name=Signal::derive(move || name().to_string())
            on=armed
            busy=starting
            title="Monitor the live mic: hear it and see its spectrogram (L)"
            press=Callback::new(move |()| {
                wasm_bindgen_futures::spawn_local(async move {
                    microphone::toggle_listen(&state).await;
                });
            })
            off=Signal::derive(move || crate::off::listen(state))
            value=Signal::derive(move || if mic_off() { "Mic off" } else { "Live mic" }.to_string())
            value_mark=ViewFn::from(move || view! {
                <span class=light aria-hidden="true"></span>
                {move || state.mic.new_device_available().get().then(|| view! {
                    <span class="mic-new-badge" title="A USB mic was connected"></span>
                })}
            })
            menu_class="mic-options-btn"
            menu_title=Signal::derive(mic_title)
            is_open=menu_open
            toggle_menu=toggles(state, LayerPanel::Mic)
            align=Align::End
            panel_style="min-width: 260px;"
        >
            <MicMenu/>
        </ActionButton>
    }
}

#[component]
fn MicMenu() -> impl IntoView {
    let state = expect_context::<AppState>();
    // A problem with a mic is about the last press on it, so it goes with the menu. The
    // window that asks for a mic shows its own.
    on_cleanup(move || {
        if !state.mic.show_chooser().get_untracked() {
            state.mic.webusb_problem().set(None);
        }
    });
    let strategy = move |to: MicStrategy, name: &'static str| {
        view! {
            <button
                class="mic-chooser-device"
                class:selected=move || state.mic.strategy().get() == to
                on:click=move |_| {
                    leptos::task::spawn_local(async move {
                        microphone::set_strategy(&state, to).await;
                    });
                }
            ><div class="mic-chooser-device-name">{name}</div></button>
        }
    };
    let output = move |mute: bool, name: &'static str, title: &'static str| {
        view! {
            <button
                class=move || layer_opt_class(state.mic.mute_output().get() == mute)
                on:click=move |_| state.mic.mute_output().set(mute)
                title=title
            >{name}</button>
        }
    };
    view! {
        <div class="mic-menu">
            <div class="mic-menu-devices">
                <div class="layer-panel-title">"Microphone"</div>
                <MicDeviceList/>
                {strategy(MicStrategy::Ask, "Ask each time")}
                {strategy(MicStrategy::None, "No microphone")}
            </div>
            <div class="mic-menu-format">
                <div class="layer-panel-title">"Format"</div>
                <MicFormat/>
                <hr />
                <div class="layer-panel-title">"Live mic output"</div>
                <div class="mic-menu-output">
                    {output(false, "On", "Play the live sound through the speakers")}
                    {output(true, "Mute", "No sound from the speakers. The spectrogram still updates.")}
                </div>
            </div>
        </div>
    }
}
