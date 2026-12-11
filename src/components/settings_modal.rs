use crate::canvas::spectrogram_renderer::Colormap;
use crate::components::modal::Modal;
use crate::off;
use crate::project::Arrangement;
use crate::state::store_fields::*;
use crate::state::{AppState, ChromaColormap, ShieldStyle};
use leptos::prelude::*;
use wasm_bindgen::JsCast;

fn parse_colormap_pref(s: &str) -> Colormap {
    match s {
        "inferno" => Colormap::Inferno,
        "magma" => Colormap::Magma,
        "plasma" => Colormap::Plasma,
        "cividis" => Colormap::Cividis,
        "turbo" => Colormap::Turbo,
        "greyscale" => Colormap::Greyscale,
        _ => Colormap::Viridis,
    }
}

/// Why "Show clock time" has no effect on what is open now. The reason is not
/// "its date is unknown": the Info panel can show a date that the time ruler
/// doesn't read, such as xeno-canto's.
fn clock_time_hint(state: AppState) -> Option<&'static str> {
    let Some((start, arrangement, files)) = state.timeline.active().with(|t| {
        t.as_ref().map(|tl| {
            let files: Vec<usize> = tl.segments.iter().map(|s| s.file_index).collect();
            (tl.origin_epoch_ms, tl.arrangement, files)
        })
    }) else {
        return state
            .current_file()
            .filter(|f| f.recording_start_epoch_ms().is_none())
            .map(|_| "Clock time can't be shown for this recording.");
    };
    if start > 0.0 {
        return None;
    }
    let dated = state.library.files().with(|all| {
        files
            .iter()
            .filter_map(|&i| all.get(i))
            .any(|f| f.recording_start_epoch_ms().is_some())
    });
    Some(if dated && arrangement != Arrangement::RecordingTime {
        "For this timeline, set Order to \"At their recorded times\"."
    } else {
        "Clock time can't be shown for this timeline."
    })
}

/// Label and tooltip of the checkbox that gives the open file its own lowest
/// bat frequency.
const FILE_BAT_LABEL: &str = "This recording only";
const FILE_BAT_TIP: &str = "Sets a lowest bat frequency for this recording only, saved in its .batm file. Untick to use the Lowest bat frequency setting above again.";

/// Tooltips of the three "Set HFR band from" checkboxes.
const BAND_FROM_SELECTION_TIP: &str =
    "A selection drawn on the spectrogram sets the HFR band to the selection's frequency range.";
const BAND_FROM_ANNOTATION_TIP: &str =
    "While an annotation is selected, the HFR band is the annotation's frequency range.";
const BAND_FROM_BAT_BOOK_TIP: &str =
    "While species are selected in the Bat book, the HFR band is their call frequency range.";

/// Tooltip of the "Lowest bat frequency" setting.
const LOWEST_BAT_TIP: &str = "Lowest frequency to look for bat calls. Default 16 kHz. Call detection, the Loudest-frequency line, ZC playback and HFR all use this value.\nLower it to find free-tailed bats near 11 kHz. Birds, insects and wind noise will also be picked up.";

#[component]
pub fn SettingsModal() -> impl IntoView {
    let state = expect_context::<AppState>();

    let on_follow_cursor = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let input: web_sys::HtmlInputElement = target.unchecked_into();
        let checked = input.checked();
        state.view.follow_cursor().set(checked);
        if checked {
            state.view.follow_suspended().set(false);
            state.view.follow_visible_since().set(None);
        }
    };

    let on_colormap_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let select: web_sys::HtmlSelectElement = target.unchecked_into();
        state
            .spect
            .colormap_preference()
            .set(parse_colormap_pref(&select.value()));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    };

    let on_hfr_colormap_change = move |ev: web_sys::Event| {
        let target = ev.target().unwrap();
        let select: web_sys::HtmlSelectElement = target.unchecked_into();
        state
            .spect
            .hfr_colormap_preference()
            .set(parse_colormap_pref(&select.value()));
        state
            .viewmode
            .tile_ready_signal()
            .update(|n| *n = n.wrapping_add(1));
    };

    // The slider shows its value while dragging; the setting (and everything
    // that follows it) changes when it is released.
    let lowest_bat_khz = RwSignal::new(0.0f32);
    Effect::new(move || lowest_bat_khz.set(state.lowest_bat_hz_setting() / 1000.0));
    // The open file's own value, while its slider is dragged.
    let file_bat_khz = RwSignal::new(0.0f32);
    Effect::new(move || {
        if let Some(hz) = state.current_file_lowest_bat_hz() {
            file_bat_khz.set(hz / 1000.0);
        }
    });

    let close = move || state.dialogs.settings_open().set(false);

    view! {
        <Modal
            title="Settings"
            on_close=Callback::new(move |()| close())
            class="settings-modal"
            overlay_class="settings-overlay"
        >
        // One column of groups that scrolls. The window is narrow and sits
        // at the side of the page (style.css), so the spectrogram stays in
        // view while a Display setting is changed.
        <div class="settings-modal-body">
            // Display is first: on a phone the window is the bottom half of
            // the screen, and these are the settings whose effect shows on
            // the spectrogram above it.
            <div class="setting-group">
                <div class="setting-group-title">"Display"</div>
                <div class="setting-row">
                    <span class="setting-label">"Color scheme"</span>
                    <select
                        class="setting-select"
                        on:change=on_colormap_change
                    >
                        <option value="viridis" selected=move || state.spect.colormap_preference().get() == Colormap::Viridis>"Viridis"</option>
                        <option value="inferno" selected=move || state.spect.colormap_preference().get() == Colormap::Inferno>"Inferno"</option>
                        <option value="magma" selected=move || state.spect.colormap_preference().get() == Colormap::Magma>"Magma"</option>
                        <option value="plasma" selected=move || state.spect.colormap_preference().get() == Colormap::Plasma>"Plasma"</option>
                        <option value="cividis" selected=move || state.spect.colormap_preference().get() == Colormap::Cividis>"Cividis"</option>
                        <option value="turbo" selected=move || state.spect.colormap_preference().get() == Colormap::Turbo>"Turbo"</option>
                        <option value="greyscale" selected=move || state.spect.colormap_preference().get() == Colormap::Greyscale>"Greyscale"</option>
                    </select>
                </div>
                <div class="setting-row">
                    <span class="setting-label">"HFR color scheme"</span>
                    <select
                        class="setting-select"
                        on:change=on_hfr_colormap_change
                    >
                        <option value="viridis" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Viridis>"Viridis"</option>
                        <option value="inferno" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Inferno>"Inferno"</option>
                        <option value="magma" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Magma>"Magma"</option>
                        <option value="plasma" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Plasma>"Plasma"</option>
                        <option value="cividis" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Cividis>"Cividis"</option>
                        <option value="turbo" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Turbo>"Turbo"</option>
                        <option value="greyscale" selected=move || state.spect.hfr_colormap_preference().get() == Colormap::Greyscale>"Greyscale"</option>
                    </select>
                </div>
                <div class="setting-row">
                    <span class="setting-label">"Chromagram colors"</span>
                    <select
                        class="setting-select"
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let select: web_sys::HtmlSelectElement = target.unchecked_into();
                            let mode = match select.value().as_str() {
                                "warm" => ChromaColormap::Warm,
                                "solid" => ChromaColormap::Solid,
                                "octave" => ChromaColormap::Octave,
                                "flow" => ChromaColormap::Flow,
                                _ => ChromaColormap::PitchClass,
                            };
                            state.chroma.colormap().set(mode);
                        }
                    >
                        <option value="pitch_class" selected=move || state.chroma.colormap().get() == ChromaColormap::PitchClass>"Pitch Class"</option>
                        <option value="solid" selected=move || state.chroma.colormap().get() == ChromaColormap::Solid>"Solid"</option>
                        <option value="warm" selected=move || state.chroma.colormap().get() == ChromaColormap::Warm>"Warm"</option>
                        <option value="octave" selected=move || state.chroma.colormap().get() == ChromaColormap::Octave>"Octave"</option>
                        <option value="flow" selected=move || state.chroma.colormap().get() == ChromaColormap::Flow>"Flow"</option>
                    </select>
                </div>
                <label class="setting-row">
                    <span class="setting-label">"Show clock time"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.timeline.show_clock_time().get()
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let input: web_sys::HtmlInputElement = target.unchecked_into();
                            state.timeline.show_clock_time().set(input.checked());
                        }
                    />
                </label>
                // The setting is the same for all recordings, so it stays on
                // for one that it can't change.
                {move || clock_time_hint(state).map(|text| view! {
                    <div class="setting-hint">{text}</div>
                })}
                <div class="setting-row">
                    <span class="setting-label">"Freq flags"</span>
                    <select
                        class="setting-select"
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let select: web_sys::HtmlSelectElement = target.unchecked_into();
                            let style = ShieldStyle::from_key(&select.value());
                            state.viewmode.shield_style().set(style);
                            crate::settings::set_raw(crate::settings::keys::SHIELD_STYLE, style.key());
                        }
                    >
                        {ShieldStyle::ALL.iter().map(|&s| view! {
                            <option
                                value=s.key()
                                selected=move || state.viewmode.shield_style().get() == s
                            >{s.label()}</option>
                        }).collect::<Vec<_>>()}
                    </select>
                </div>
                <label class="setting-row">
                    <span class="setting-label">"Status bar"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.panels.show_status_bar().get()
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let input: web_sys::HtmlInputElement = target.unchecked_into();
                            let show = input.checked();
                            state.panels.show_status_bar().set(show);
                            crate::settings::set_bool(crate::settings::keys::SHOW_STATUS_BAR, show);
                        }
                    />
                </label>
            </div>

            <div class="setting-group">
                <div class="setting-group-title">"Playback"</div>
                <label class="setting-row">
                    <span class="setting-label">"Follow cursor"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.view.follow_cursor().get()
                        on:change=on_follow_cursor
                    />
                </label>
                <div class="setting-row">
                    <span class="setting-label">"Playhead position"</span>
                    <crate::components::playhead_position::PlayheadPositionButtons/>
                </div>
                <div class="setting-row">
                    <label class="setting-label wraps" for="gain-nudge-enabled">
                        {crate::components::gain_nudge::NUDGE_SETTING}
                    </label>
                    <input
                        id="gain-nudge-enabled"
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.dialogs.gain_nudge_enabled().get()
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            state.dialogs.gain_nudge_enabled().set(on);
                            crate::settings::set_bool(crate::settings::keys::GAIN_NUDGE_ENABLED, on);
                        }
                    />
                </div>
                // Both "Suggest" settings are in Playback, one under the
                // other: both cards show above Play while a recording plays.
                // Keep this one out of Bats, where it sat under "This
                // recording only" and looked like part of it. The label
                // wraps (see .setting-label.wraps) so the box can stay at
                // the right edge in a narrow column.
                <div class="setting-row">
                    <label class="setting-label wraps" for="hfr-nudge-enabled">
                        {crate::components::hfr_tour::NUDGE_SETTING}
                    </label>
                    <input
                        id="hfr-nudge-enabled"
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.dialogs.hfr_nudge_enabled().get()
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            state.dialogs.hfr_nudge_enabled().set(on);
                            crate::settings::set_bool(crate::settings::keys::HFR_NUDGE_ENABLED, on);
                        }
                    />
                </div>
                <div class="setting-row">
                    <button
                        class="setting-button"
                        class:disabled=move || off::tutorial(state).is_some()
                        aria-disabled=move || off::aria(off::tutorial(state))
                        title=move || off::title(state, "", off::tutorial(state))
                        on:click=move |ev| {
                            if off::refused(state, &ev, || off::tutorial(state)) {
                                return;
                            }
                            // The tutorial points at controls under this window.
                            close();
                            crate::components::hfr_tour::start_tour(state);
                        }
                    >{crate::components::hfr_tour::TOUR_NAME}</button>
                </div>
            </div>

            <div class="setting-group">
                <div class="setting-group-title">"Bats"</div>
                <div class="setting-row" title=LOWEST_BAT_TIP>
                    <span class="setting-label">"Lowest bat frequency"</span>
                    <span class="setting-value">
                        {move || format!("{:.0} kHz", lowest_bat_khz.get())}
                    </span>
                </div>
                <div class="setting-row" title=LOWEST_BAT_TIP>
                    <input
                        type="range"
                        class="setting-range"
                        min="8"
                        max="30"
                        step="1"
                        prop:value=move || lowest_bat_khz.get().to_string()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<f32>() {
                                lowest_bat_khz.set(v);
                            }
                        }
                        on:change=move |_| {
                            state.set_lowest_bat_hz(lowest_bat_khz.get_untracked() * 1000.0);
                        }
                    />
                </div>
                // The open file's own value, saved in its .batm.
                {move || state.library.current_index().get().map(|idx| {
                    let own = state.current_file_lowest_bat_hz().is_some();
                    view! {
                        // Label left, box right, like the other checkboxes; the
                        // recording's own value sits beside the box.
                        <div class="setting-row" title=FILE_BAT_TIP>
                            <label class="setting-label" for="file-bat-own">{FILE_BAT_LABEL}</label>
                            <span class="setting-value-check">
                                <span class="setting-value">
                                    {move || own.then(|| format!("{:.0} kHz", file_bat_khz.get()))}
                                </span>
                                <input
                                    id="file-bat-own"
                                    type="checkbox"
                                    class="setting-checkbox"
                                    prop:checked=own
                                    on:change=move |ev| {
                                        let on = event_target_checked(&ev);
                                        let hz = on.then(|| lowest_bat_khz.get_untracked() * 1000.0);
                                        state.set_file_lowest_bat_hz(idx, hz);
                                    }
                                />
                            </span>
                        </div>
                        {own.then(|| view! {
                            <div class="setting-row" title=FILE_BAT_TIP>
                                <input
                                    type="range"
                                    class="setting-range"
                                    min="8"
                                    max="30"
                                    step="1"
                                    prop:value=move || file_bat_khz.get().to_string()
                                    on:input=move |ev| {
                                        if let Ok(v) = event_target_value(&ev).parse::<f32>() {
                                            file_bat_khz.set(v);
                                        }
                                    }
                                    on:change=move |_| {
                                        let hz = file_bat_khz.get_untracked() * 1000.0;
                                        state.set_file_lowest_bat_hz(idx, Some(hz));
                                    }
                                />
                            </div>
                        })}
                    }
                })}
            </div>

            <div class="setting-group">
                // The title and each row read as one phrase: "Set HFR band
                // from" + "Selection". The rows were "Auto-band: Selection"
                // and so on under a group called "Selection".
                <div class="setting-group-title">"Set HFR band from"</div>
                <label class="setting-row" title=BAND_FROM_SELECTION_TIP>
                    <span class="setting-label">"Selection"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.annotations.selection_auto_focus().get()
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let input: web_sys::HtmlInputElement = target.unchecked_into();
                            state.annotations.selection_auto_focus().set(input.checked());
                        }
                    />
                </label>
                <label class="setting-row" title=BAND_FROM_ANNOTATION_TIP>
                    <span class="setting-label">"Annotation"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.annotations.auto_focus().get()
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let input: web_sys::HtmlInputElement = target.unchecked_into();
                            state.annotations.auto_focus().set(input.checked());
                        }
                    />
                </label>
                <label class="setting-row" title=BAND_FROM_BAT_BOOK_TIP>
                    <span class="setting-label">"Bat book"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.bat_book.auto_focus().get()
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let input: web_sys::HtmlInputElement = target.unchecked_into();
                            state.bat_book.auto_focus().set(input.checked());
                        }
                    />
                </label>
            </div>

            // Desktop app only: Android saves recordings to shared storage,
            // and the browser keeps them in memory.
            {crate::recording_folder::is_desktop(state).then(|| view! {
                <crate::components::recording_folder::RecordingFolderSettings />
            })}

            // Android app only. Every setting here needs the Android
            // geolocation plugin (GeolocationPlugin.kt): the position put in
            // recordings, the Wi-Fi network for privacy zones, and the phone
            // model. The desktop app registers that plugin with no commands,
            // so on Linux, Windows and macOS none of these did anything.
            {move || {
                if state.is_tauri && crate::tauri_bridge::is_android() {
                    view! {
                        <div class="setting-group">
                            <div class="setting-group-title">"Location"</div>
                            <div class="setting-row">
                                <span class="setting-label">"Location tags"</span>
                                <input
                                    type="checkbox"
                                    class="setting-checkbox"
                                    prop:checked=move || state.recording_meta.gps_enabled().get()
                                    on:change=move |ev: web_sys::Event| {
                                        let target = ev.target().unwrap();
                                        let input: web_sys::HtmlInputElement = target.unchecked_into();
                                        let checked = input.checked();
                                        state.recording_meta.gps_enabled().set(checked);
                                        crate::settings::set_bool(crate::settings::keys::GPS_ENABLED, checked);
                                    }
                                />
                            </div>
                            <div class="setting-hint">"Add location data to recorded audio"</div>
                            {move || {
                                if !state.recording_meta.gps_enabled().get() {
                                    return view! { <span></span> }.into_any();
                                }
                                let count = state.recording_meta.home_wifi_ssids().with(|list| list.len());
                                if count > 0 {
                                    view! {
                                        <div class="setting-hint" style="color: #8cf;">
                                            {format!("{} privacy zone{} configured", count, if count == 1 { "" } else { "s" })}
                                        </div>
                                    }.into_any()
                                } else {
                                    view! { <span></span> }.into_any()
                                }
                            }}
                            <div style="padding: 4px 12px 8px;">
                                <button
                                    class="analysis-full-btn privacy-settings-btn"
                                    on:click=move |_| { state.dialogs.privacy_settings().set(true); }
                                >"Privacy settings\u{2026}"</button>
                            </div>
                        </div>
                    }.into_any()
                } else {
                    view! { <span></span> }.into_any()
                }
            }}


            <crate::components::drive_settings::DriveSettings />

            // Site admins only: off, Find recordings looks as it does for everyone
            // else (for demos and screenshots). Admin status comes from the Google
            // sign-in, so the group sits under Google Drive.
            {move || state.drive.search_admin().get().then(|| view! {
                <div class="setting-group find-admin-settings">
                    <div class="setting-group-title">"Recordings library"</div>
                    <label class="setting-row">
                        <span class="setting-label">"Admin tools"</span>
                        <input
                            type="checkbox"
                            class="setting-checkbox"
                            prop:checked=move || state.drive.admin_tools_on().get()
                            on:change=move |ev: web_sys::Event| {
                                let target = ev.target().unwrap();
                                let input: web_sys::HtmlInputElement = target.unchecked_into();
                                let checked = input.checked();
                                state.drive.admin_tools_on().set(checked);
                                crate::settings::set_bool(crate::settings::keys::FIND_ADMIN_TOOLS, checked);
                            }
                        />
                    </label>
                </div>
            })}
        </div>
        </Modal>
    }
}
