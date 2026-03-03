use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use crate::state::{AppState, LayerPanel, MainView, MicMode, SpectrogramDisplay, StatusLevel};
use crate::audio::playback;
use crate::audio::microphone;
use crate::components::file_sidebar::FileSidebar;
use crate::components::right_sidebar::RightSidebar;
use crate::components::spectrogram::Spectrogram;
use crate::components::waveform::Waveform;
use crate::components::toolbar::Toolbar;
use crate::components::analysis_panel::AnalysisPanel;
use crate::components::overview::OverviewPanel;
use crate::components::play_controls::PlayControls;
use crate::components::hfr_button::HfrButton;
use crate::components::hfr_mode_button::HfrModeButton;
use crate::components::tool_button::ToolButton;
use crate::components::freq_range_button::FreqRangeButton;
use crate::components::xc_browser::XcBrowser;
use crate::components::zc_chart::ZcDotChart;
use crate::components::chromagram_view::ChromagramView;
use crate::components::file_sidebar::{fetch_demo_index, load_single_demo};

#[component]
pub fn App() -> impl IntoView {
    let state = AppState::new();
    provide_context(state);

    // Auto-load demo sound from URL hash (e.g. #XC928094)
    if let Some(window) = web_sys::window() {
        if let Ok(hash) = window.location().hash() {
            let trimmed = hash.trim_start_matches('#');
            if trimmed.len() >= 3 && trimmed[..2].eq_ignore_ascii_case("XC") && trimmed[2..].chars().all(|c| c.is_ascii_digit()) {
                let xc_id = trimmed.to_uppercase();
                state.loading_count.update(|c| *c += 1);
                wasm_bindgen_futures::spawn_local(async move {
                    match fetch_demo_index().await {
                        Ok(entries) => {
                            let found = entries.iter().find(|e| {
                                e.filename.to_uppercase().contains(&xc_id)
                            });
                            if let Some(entry) = found {
                                if let Err(e) = load_single_demo(entry, state).await {
                                    log::error!("Failed to load {}: {}", xc_id, e);
                                    state.show_error_toast(format!("Failed to load {}", xc_id));
                                }
                            } else {
                                state.show_info_toast(format!(
                                    "{} is not available in the demo audio. Only a small selection of recordings are included.",
                                    xc_id
                                ));
                            }
                        }
                        Err(e) => {
                            log::error!("Failed to fetch demo index: {e}");
                            state.show_error_toast("Could not load demo sounds index");
                        }
                    }
                    state.loading_count.update(|c| *c = c.saturating_sub(1));
                });
            }
        }
    }

    // Auto mic mode: check for USB device at startup (delayed to ensure Tauri internals are ready)
    if state.is_tauri && state.mic_mode.get_untracked() == MicMode::Auto {
        wasm_bindgen_futures::spawn_local(async move {
            // Wait 1.5s for Tauri plugin system to fully initialize
            let p = js_sys::Promise::new(&mut |resolve, _| {
                if let Some(w) = web_sys::window() {
                    let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 1500);
                }
            });
            let _ = wasm_bindgen_futures::JsFuture::from(p).await;
            for attempt in 0..3 {
                let resolved = microphone::resolve_auto_mode(&state).await;
                state.push_debug_log(format!("Auto resolve startup attempt {} -> {:?}", attempt + 1, resolved));
                if resolved == MicMode::RawUsb {
                    break;
                }
            }
        });
    }

    // Poll for USB device changes every 3 seconds (Tauri only)
    if state.is_tauri {
        wasm_bindgen_futures::spawn_local(async move {
            use crate::tauri_bridge::tauri_invoke;
            let mut was_connected = false;
            let mut auto_resolve_attempted_for_current_attach = false;
            loop {
                // Sleep 3 seconds
                let p = js_sys::Promise::new(&mut |resolve, _| {
                    if let Some(w) = web_sys::window() {
                        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 3000);
                    }
                });
                let _ = wasm_bindgen_futures::JsFuture::from(p).await;

                // Poll USB status via Kotlin plugin
                let status = match tauri_invoke("plugin:usb-audio|checkUsbStatus",
                    &js_sys::Object::new().into()).await {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                let is_connected = js_sys::Reflect::get(&status, &JsValue::from_str("audioDeviceAttached"))
                    .ok().and_then(|v| v.as_bool()).unwrap_or(false);
                let last_event = js_sys::Reflect::get(&status, &JsValue::from_str("lastEvent"))
                    .ok().and_then(|v| v.as_string());
                let product_name = js_sys::Reflect::get(&status, &JsValue::from_str("productName"))
                    .ok().and_then(|v| v.as_string()).unwrap_or_else(|| "USB Audio".into());

                if let Ok(debug_events_js) = js_sys::Reflect::get(&status, &JsValue::from_str("debugEvents")) {
                    let debug_events = js_sys::Array::from(&debug_events_js);
                    for i in 0..debug_events.length() {
                        if let Some(line) = debug_events.get(i).as_string() {
                            state.push_debug_log(format!("android: {}", line));
                        }
                    }
                }

                // Update USB connected state
                state.mic_usb_connected.set(is_connected);

                if !is_connected {
                    auto_resolve_attempted_for_current_attach = false;
                }

                // Handle hotplug events
                if let Some(event) = last_event {
                    if event == "attached" && !was_connected {
                        auto_resolve_attempted_for_current_attach = false;
                        if state.mic_mode.get_untracked() == MicMode::Auto {
                            state.show_info_toast(format!("USB mic detected: {}", product_name));
                            if !state.mic_listening.get_untracked() && !state.mic_recording.get_untracked() {
                                let resolved = microphone::resolve_auto_mode(&state).await;
                                state.push_debug_log(format!("Auto resolve attach event -> {:?}", resolved));
                                auto_resolve_attempted_for_current_attach = true;
                            }
                        }
                    } else if event == "detached" && was_connected {
                        if state.mic_mode.get_untracked() == MicMode::Auto {
                            state.mic_effective_mode.set(MicMode::Cpal);
                            state.show_info_toast("USB mic disconnected, using native audio");
                        }
                    }
                }

                // Proactive auto-resolution even when no explicit hotplug event was consumed.
                // Only attempt once per connected period to avoid repeated permission prompts.
                if is_connected
                    && state.mic_mode.get_untracked() == MicMode::Auto
                    && !auto_resolve_attempted_for_current_attach
                    && !state.mic_listening.get_untracked()
                    && !state.mic_recording.get_untracked()
                {
                    let resolved = microphone::resolve_auto_mode(&state).await;
                    state.push_debug_log(format!("Auto resolve poll -> {:?}", resolved));
                    auto_resolve_attempted_for_current_attach = true;
                }

                was_connected = is_connected;
            }
        });
    }

    // Live playback parameter switching: when any playback-relevant signal
    // changes while audio is playing, restart the stream from the current
    // playhead position with fresh parameters.
    {
        let first_run = std::cell::Cell::new(true);
        Effect::new(move |_| {
            // Track all playback-relevant signals (subscribes to changes)
            let _ = state.playback_mode.get();
            let _ = state.te_factor.get();
            let _ = state.ps_factor.get();
            let _ = state.zc_factor.get();
            let _ = state.het_frequency.get();
            let _ = state.het_cutoff.get();
            let _ = state.gain_db.get();
            let _ = state.auto_gain.get();
            let _ = state.filter_enabled.get();
            let _ = state.filter_freq_low.get();
            let _ = state.filter_freq_high.get();
            let _ = state.filter_db_below.get();
            let _ = state.filter_db_selected.get();
            let _ = state.filter_db_harmonics.get();
            let _ = state.filter_db_above.get();
            let _ = state.filter_band_mode.get();
            let _ = state.filter_quality.get();
            let _ = state.bandpass_mode.get();
            let notch_on = state.notch_enabled.get();
            let _ = state.notch_bands.get();
            let noise_on = state.noise_reduce_enabled.get();
            let _ = state.noise_reduce_strength.get();
            let _ = state.noise_reduce_floor.get();
            // Only trigger replay for harmonic suppression when a noise system is active
            if notch_on || noise_on {
                let _ = state.notch_harmonic_suppression.get();
            }

            if first_run.get() {
                first_run.set(false);
                return;
            }

            if state.is_playing.get_untracked() {
                playback::schedule_replay_live(&state);
            }
        });
    }

    // Sync flow_enabled with main_view (Flow view → enabled, anything else → disabled)
    Effect::new(move |_| {
        let is_flow = state.main_view.get() == MainView::Flow;
        state.flow_enabled.set(is_flow);
    });

    // Global keyboard shortcut: Space = play/stop
    let state_kb = state.clone();
    let handler = Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
        // Ignore if focus is on an input/select/textarea
        if let Some(target) = ev.target() {
            if let Ok(el) = target.dyn_into::<web_sys::HtmlElement>() {
                let tag = el.tag_name();
                if tag == "INPUT" || tag == "SELECT" || tag == "TEXTAREA" {
                    return;
                }
            }
        }
        if ev.key() == " " {
            ev.prevent_default();
            if state_kb.current_file_index.get_untracked().is_some() {
                if state_kb.is_playing.get_untracked() {
                    playback::stop(&state_kb);
                } else {
                    playback::play(&state_kb);
                }
            }
        }
        if (ev.key() == "l" || ev.key() == "L") && !ev.ctrl_key() && !ev.meta_key() && !ev.alt_key() {
            ev.prevent_default();
            let st = state_kb;
            wasm_bindgen_futures::spawn_local(async move {
                microphone::toggle_listen(&st).await;
            });
        }
        if (ev.key() == "r" || ev.key() == "R") && !ev.ctrl_key() && !ev.meta_key() && !ev.alt_key() {
            ev.prevent_default();
            let st = state_kb;
            wasm_bindgen_futures::spawn_local(async move {
                microphone::toggle_record(&st).await;
            });
        }
        if (ev.key() == "h" || ev.key() == "H") && !ev.ctrl_key() && !ev.meta_key() && !ev.alt_key() {
            ev.prevent_default();
            state_kb.hfr_enabled.update(|v| *v = !*v);
        }
        if ev.key() == "Escape" {
            if state_kb.xc_browser_open.get_untracked() {
                state_kb.xc_browser_open.set(false);
                return;
            }
            if state_kb.mic_listening.get_untracked() || state_kb.mic_recording.get_untracked() {
                microphone::stop_all(&state_kb);
            }
        }
    });
    let window = web_sys::window().unwrap();
    let _ = window.add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
    handler.forget();

    let is_mobile = state.is_mobile.get_untracked();

    let grid_style = move || {
        if is_mobile {
            // Sidebars are position:fixed overlays, so single column for main content
            "grid-template-columns: 1fr".to_string()
        } else {
            let left = if state.sidebar_collapsed.get() { 0 } else { state.sidebar_width.get() as i32 };
            let right = if state.right_sidebar_collapsed.get() { 0 } else { state.right_sidebar_width.get() as i32 };
            format!("grid-template-columns: {}px 1fr {}px", left, right)
        }
    };

    // Android back button: close sidebar when open
    if is_mobile {
        let state_back = state.clone();
        let on_popstate = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::Event)>::new(move |_: web_sys::Event| {
            if !state_back.right_sidebar_collapsed.get_untracked() {
                state_back.right_sidebar_collapsed.set(true);
                let _ = web_sys::window().unwrap().history().unwrap()
                    .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
            } else if !state_back.sidebar_collapsed.get_untracked() {
                state_back.sidebar_collapsed.set(true);
                let _ = web_sys::window().unwrap().history().unwrap()
                    .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
            }
        });
        let window = web_sys::window().unwrap();
        let _ = window.add_event_listener_with_callback("popstate", on_popstate.as_ref().unchecked_ref());
        on_popstate.forget();
        // Push initial history entry so back button has something to pop
        let _ = window.history().unwrap()
            .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
    }

    view! {
        <div class="app" style=grid_style>
            <FileSidebar />
            {if is_mobile {
                Some(view! {
                    <div
                        class=move || if !state.sidebar_collapsed.get() || !state.right_sidebar_collapsed.get() { "sidebar-backdrop open" } else { "sidebar-backdrop" }
                        on:click=move |_| {
                            state.sidebar_collapsed.set(true);
                            state.right_sidebar_collapsed.set(true);
                        }
                    ></div>
                })
            } else {
                None
            }}
            <MainArea />
            <RightSidebar />
            <StatusToastHost />
            {move || state.xc_browser_open.get().then(|| view! { <XcBrowser /> })}
        </div>
    }
}

#[component]
fn StatusToastHost() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        <div class="status-toast-global">
            {move || state.status_message.get().map(|msg| {
                let state2 = state;
                wasm_bindgen_futures::spawn_local(async move {
                    let p = js_sys::Promise::new(&mut |resolve, _| {
                        if let Some(w) = web_sys::window() {
                            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 3000);
                        }
                    });
                    wasm_bindgen_futures::JsFuture::from(p).await.ok();
                    state2.status_message.set(None);
                });
                let cls = if state.status_level.get_untracked() == StatusLevel::Info {
                    "status-toast status-toast-info"
                } else {
                    "status-toast"
                };
                view! { <span class=cls>{msg}</span> }
            })}
        </div>
    }
}

#[component]
fn MainArea() -> impl IntoView {
    let state = expect_context::<AppState>();
    let has_file = move || state.current_file_index.get().is_some();

    let is_mobile = state.is_mobile.get_untracked();

    // Click anywhere in the main area closes open layer panels (and sidebar on mobile)
    let on_main_click = move |_: web_sys::MouseEvent| {
        state.layer_panel_open.set(None);
        if is_mobile {
            state.sidebar_collapsed.set(true);
            state.right_sidebar_collapsed.set(true);
        }
    };

    view! {
        <div class="main" on:click=on_main_click>
            <Toolbar />
            {move || {
                if has_file() {
                    view! {
                        // Overview strip (top)
                        <OverviewPanel />

                        // Main view (takes remaining space)
                        <div class="main-view">
                            // Show the selected main view
                            {move || match state.main_view.get() {
                                MainView::Spectrogram | MainView::Flow => view! { <Spectrogram /> }.into_any(),
                                MainView::Waveform => view! {
                                    <div class="main-waveform-full">
                                        <Waveform />
                                    </div>
                                }.into_any(),
                                MainView::ZcChart => view! {
                                    <div class="main-waveform-full">
                                        <ZcDotChart />
                                    </div>
                                }.into_any(),
                                MainView::Chromagram => view! { <ChromagramView /> }.into_any(),
                            }}

                            // Floating overlay layer
                            <div class="main-overlays">
                                // Unsaved recording banner (web only)
                                {move || {
                                    if state.is_tauri { return None; }
                                    let files = state.files.get();
                                    let idx = state.current_file_index.get()?;
                                    let file = files.get(idx)?;
                                    if !file.is_recording { return None; }
                                    let name = file.name.clone();
                                    Some(view! {
                                        <div
                                            class="unsaved-banner"
                                            on:click=move |_| {
                                                let files = state.files.get_untracked();
                                                let idx = state.current_file_index.get_untracked();
                                                if let Some(i) = idx {
                                                    if let Some(f) = files.get(i) {
                                                        microphone::download_wav(&f.audio.samples, f.audio.sample_rate, &name);
                                                    }
                                                }
                                            }
                                        >
                                            "Unsaved recording \u{2014} click to download"
                                        </div>
                                    })
                                }}
                                <PlayControls />
                                <MainViewButton />
                                <FreqRangeButton />
                                <HfrButton />
                                <HfrModeButton />
                                <ToolButton />
                            </div>
                        </div>

                        <AnalysisPanel />
                    }.into_any()
                } else {
                    if is_mobile {
                        view! {
                            <div class="empty-state">
                                "Tap \u{2630} to load audio files"
                            </div>
                        }.into_any()
                    } else {
                        view! {
                            <div class="empty-state">
                                "Drop WAV, FLAC or MP3 files into the sidebar"
                            </div>
                        }.into_any()
                    }
                }
            }}
        </div>
    }
}

fn toggle_panel(state: &AppState, panel: LayerPanel) {
    state.layer_panel_open.update(|p| {
        *p = if *p == Some(panel) { None } else { Some(panel) };
    });
}

fn layer_opt_class(active: bool) -> &'static str {
    if active { "layer-panel-opt sel" } else { "layer-panel-opt" }
}

/// Floating split-button (top-left of main overlays): click cycles Spec/Wave,
/// down-arrow opens a dropdown with all view modes.
#[component]
fn MainViewButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open = move || state.layer_panel_open.get() == Some(LayerPanel::MainView);

    let set_view = move |mode: MainView| {
        move |_: web_sys::MouseEvent| {
            state.main_view.set(mode);
            state.layer_panel_open.set(None);
        }
    };

    view! {
        <div
            style=move || format!("position: absolute; top: 10px; left: 56px; pointer-events: none; opacity: {}; transition: opacity 0.1s;",
                if state.mouse_in_label_area.get() { "0" } else { "1" })
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
        >
            <div style=move || format!(
                "position: relative; display: flex; pointer-events: {};",
                if state.mouse_in_label_area.get() { "none" } else { "auto" }
            )>
                // Main button: click cycles Spec <-> Wave
                <button
                    class=move || if is_open() { "layer-btn open" } else { "layer-btn" }
                    style="border-top-right-radius: 0; border-bottom-right-radius: 0;"
                    title="Toggle view (Spectrogram / Waveform)"
                    on:click=move |_| {
                        state.main_view.update(|v| {
                            *v = match *v {
                                MainView::Spectrogram => MainView::Waveform,
                                _ => MainView::Spectrogram,
                            };
                        });
                    }
                >
                    <span class="layer-btn-category">"View"</span>
                    <span class="layer-btn-value">{move || state.main_view.get().short_label()}</span>
                </button>
                // Dropdown arrow
                <button
                    class=move || if is_open() { "layer-btn open" } else { "layer-btn" }
                    style="border-top-left-radius: 0; border-bottom-left-radius: 0; border-left: none; padding: 2px 6px; min-width: 0;"
                    title="View mode menu"
                    on:click=move |_| toggle_panel(&state, LayerPanel::MainView)
                >
                    "\u{25BE}"
                </button>
                // Dropdown panel
                {move || is_open().then(|| {
                    let current = state.main_view.get();
                    view! {
                        <div class="layer-panel" style="top: 34px; left: 0; min-width: 140px;">
                            <div class="layer-panel-title">"View Mode"</div>
                            {MainView::ALL.iter().map(|&mode| {
                                view! {
                                    <button
                                        class=layer_opt_class(current == mode)
                                        on:click=set_view(mode)
                                    >
                                        {mode.label()}
                                    </button>
                                }
                            }).collect_view()}
                            // Flow algorithm options (when Flow is active)
                            {(current == MainView::Flow).then(|| {
                                let display = state.spectrogram_display.get();
                                view! {
                                    <hr />
                                    <div class="layer-panel-title">"Algorithm"</div>
                                    <button
                                        class=layer_opt_class(display == SpectrogramDisplay::FlowOptical)
                                        on:click=move |_| state.spectrogram_display.set(SpectrogramDisplay::FlowOptical)
                                    >"Optical"</button>
                                    <button
                                        class=layer_opt_class(display == SpectrogramDisplay::PhaseCoherence)
                                        on:click=move |_| state.spectrogram_display.set(SpectrogramDisplay::PhaseCoherence)
                                    >"Phase Coherence"</button>
                                    <button
                                        class=layer_opt_class(display == SpectrogramDisplay::FlowCentroid)
                                        on:click=move |_| state.spectrogram_display.set(SpectrogramDisplay::FlowCentroid)
                                    >"Centroid"</button>
                                    <button
                                        class=layer_opt_class(display == SpectrogramDisplay::FlowGradient)
                                        on:click=move |_| state.spectrogram_display.set(SpectrogramDisplay::FlowGradient)
                                    >"Gradient"</button>
                                    <button
                                        class=layer_opt_class(display == SpectrogramDisplay::Phase)
                                        on:click=move |_| state.spectrogram_display.set(SpectrogramDisplay::Phase)
                                    >"Phase"</button>
                                }
                            })}
                        </div>
                    }
                })}
            </div>
        </div>
    }
}
