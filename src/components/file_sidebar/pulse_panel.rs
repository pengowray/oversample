use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;
use crate::state::{AppState, RightSidebarTab};
use crate::dsp::pulse_detect::{self, DetectedPulse, PulseDetectionParams};

#[component]
pub(crate) fn PulsePanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    // Local detection parameters
    let threshold_db = RwSignal::new(6.0f64);
    let min_duration_ms = RwSignal::new(0.3f64);
    let max_duration_ms = RwSignal::new(50.0f64);
    let min_gap_ms = RwSignal::new(3.0f64);

    // Generation counter for cancellation
    let compute_gen = RwSignal::new(0u32);
    let last_computed_idx: RwSignal<Option<usize>> = RwSignal::new(None);
    let last_computed_ff: RwSignal<(f64, f64)> = RwSignal::new((0.0, 0.0));
    // Bumped by Re-detect to force the Effect to re-run without remounting the component
    let redetect_trigger = RwSignal::new(0u32);

    // Trigger pulse detection when tab is active and file changes
    Effect::new(move || {
        let tab = state.right_sidebar_tab.get();
        let files = state.files.get();
        let idx = state.current_file_index.get();
        let ff_lo = state.ff_freq_lo.get();
        let ff_hi = state.ff_freq_hi.get();
        let _trigger = redetect_trigger.get(); // subscribe so Re-detect re-runs this Effect

        if tab != RightSidebarTab::Pulses {
            return;
        }

        let ff_pair = (ff_lo, ff_hi);
        let pulse_store = state.pulse_store.get();
        let cached_pulses = idx
            .and_then(|i| pulse_store.sets.get(i))
            .and_then(|entry| entry.as_ref());
        // Already computed for this file + same FF range (trigger bypass: cache was cleared)
        if idx == last_computed_idx.get_untracked()
            && ff_pair == last_computed_ff.get_untracked()
            && cached_pulses.is_some()
        {
            return;
        }

        let file = idx.and_then(|i| files.get(i).cloned());
        let Some(file) = file else {
            state.pulse_detecting.set(false);
            state.selected_pulse_index.set(None);
            last_computed_idx.set(None);
            return;
        };

        // Start detection
        if let Some(file_idx) = idx {
            state.pulse_store.update(|store| {
                store.ensure_len(file_idx + 1);
                store.sets[file_idx] = None;
            });
        }
        state.selected_pulse_index.set(None);
        state.pulse_detecting.set(true);
        last_computed_idx.set(idx);
        last_computed_ff.set(ff_pair);
        compute_gen.update(|g| *g += 1);
        let generation = compute_gen.get_untracked();

        let audio = file.audio.clone();
        let spectrogram = file.spectrogram.clone();
        let thresh = threshold_db.get_untracked();
        let min_dur = min_duration_ms.get_untracked();
        let max_dur = max_duration_ms.get_untracked();
        let gap = min_gap_ms.get_untracked();

        spawn_local(async move {
            yield_to_browser().await;
            if compute_gen.get_untracked() != generation { return; }

            let params = PulseDetectionParams {
                min_pulse_duration_ms: min_dur,
                max_pulse_duration_ms: max_dur,
                min_gap_ms: gap,
                threshold_db: thresh,
                bandpass_low_hz: ff_lo,
                bandpass_high_hz: if ff_hi > ff_lo { ff_hi } else { 0.0 },
            };

            let pulses = pulse_detect::detect_pulses(&audio, &spectrogram, &params);

            if compute_gen.get_untracked() != generation { return; }
            if let Some(file_idx) = idx {
                state.pulse_store.update(|store| {
                    store.ensure_len(file_idx + 1);
                    store.sets[file_idx] = Some(pulses);
                });
            }
            state.pulse_detecting.set(false);
        });
    });

    // Re-detect handler
    let on_redetect = move |_: web_sys::MouseEvent| {
        // Force re-detection by clearing cache and bumping the trigger signal.
        // We do NOT set right_sidebar_tab here — that would remount the component
        // and reset all local slider values back to defaults.
        if let Some(file_idx) = state.current_file_index.get_untracked() {
            state.pulse_store.update(|store| {
                store.ensure_len(file_idx + 1);
                store.sets[file_idx] = None;
            });
        }
        last_computed_idx.set(None);
        last_computed_ff.set((0.0, 0.0));
        state.selected_pulse_index.set(None);
        redetect_trigger.update(|t| *t += 1);
    };

    // Click a pulse to navigate
    let on_pulse_click = move |pulse: DetectedPulse| {
        state.selected_pulse_index.set(Some(pulse.index));

        // Center spectrogram on this pulse
        let files = state.files.get_untracked();
        let idx = state.current_file_index.get_untracked();
        if let Some(file) = idx.and_then(|i| files.get(i)) {
            let canvas_w = state.spectrogram_canvas_width.get_untracked();
            let zoom = state.zoom_level.get_untracked();
            let time_res = file.spectrogram.time_resolution;
            let visible_time = (canvas_w / zoom) * time_res;
            let pulse_time = crate::sequence_timeline::global_time_for_current(state, pulse.peak_time);
            let target_scroll = (pulse_time - visible_time / 2.0).max(0.0);
            state.scroll_offset.set(target_scroll);
        }
    };

    view! {
        <div class="sidebar-panel">
            // Settings
            <div class="setting-group">
                <div class="setting-group-title">"Detection Settings"</div>
                <div class="setting-row">
                    <span class="setting-label">"Threshold"</span>
                    <span class="setting-value">{move || format!("{:.0} dB", threshold_db.get())}</span>
                </div>
                <div class="setting-row">
                    <input
                        type="range"
                        class="setting-range"
                        min="3" max="20" step="1"
                        prop:value=move || threshold_db.get().to_string()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                threshold_db.set(v);
                            }
                        }
                    />
                </div>
                <div class="setting-row">
                    <span class="setting-label">"Min duration"</span>
                    <span class="setting-value">{move || format!("{:.1} ms", min_duration_ms.get())}</span>
                </div>
                <div class="setting-row">
                    <input
                        type="range"
                        class="setting-range"
                        min="0.1" max="5.0" step="0.1"
                        prop:value=move || min_duration_ms.get().to_string()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                min_duration_ms.set(v);
                            }
                        }
                    />
                </div>
                <div class="setting-row">
                    <span class="setting-label">"Max duration"</span>
                    <span class="setting-value">{move || format!("{:.0} ms", max_duration_ms.get())}</span>
                </div>
                <div class="setting-row">
                    <input
                        type="range"
                        class="setting-range"
                        min="5" max="200" step="5"
                        prop:value=move || max_duration_ms.get().to_string()
                        on:input=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                max_duration_ms.set(v);
                            }
                        }
                    />
                </div>
                <div class="setting-row">
                    <label class="setting-label">
                        <input
                            type="checkbox"
                            prop:checked=move || state.pulse_overlay_enabled.get()
                            on:change=move |ev| {
                                let checked = event_target_checked(&ev);
                                state.pulse_overlay_enabled.set(checked);
                            }
                        />
                        " Show overlay"
                    </label>
                </div>
                <div class="setting-row">
                    <button class="setting-button" on:click=on_redetect>"Re-detect"</button>
                </div>
            </div>
            // Status / Results
            {move || {
                let files = state.files.get();
                let idx = state.current_file_index.get();
                let has_file = idx.and_then(|i| files.get(i)).is_some();

                if !has_file {
                    return view! {
                        <div class="sidebar-panel-empty">"No file selected"</div>
                    }.into_any();
                }

                if state.pulse_detecting.get() {
                    return view! {
                        <div class="sidebar-panel-empty">"Detecting pulses\u{2026}"</div>
                    }.into_any();
                }

                let pulses = idx
                    .and_then(|i| state.pulse_store.get().sets.get(i).cloned().flatten())
                    .unwrap_or_default();
                let selected = state.selected_pulse_index.get();

                if pulses.is_empty() {
                    return view! {
                        <div class="sidebar-panel-empty">"No pulses detected"</div>
                    }.into_any();
                }

                let count = pulses.len();
                let pulse_items: Vec<_> = pulses.iter().map(|p| {
                    let pulse = p.clone();
                    let pulse2 = p.clone();
                    let is_selected = selected == Some(p.index);
                    let item_class = if is_selected { "pulse-item selected" } else { "pulse-item" };
                    let dur_ms = p.duration_ms();
                    let freq_khz = p.peak_freq / 1000.0;
                    let time_text = crate::format_time::format_time_display(p.start_time, 3);
                    let dur_text = format!("{:.1}ms", dur_ms);
                    let freq_text = format!("{:.1}kHz", freq_khz);
                    let snr_text = format!("{:.0}dB", p.snr_db);
                    let tooltip = format!(
                        "Pulse #{}: {:.4}s \u{2013} {:.4}s ({:.2}ms)\nPeak freq: {:.1} kHz\nSNR: {:.1} dB",
                        p.index, p.start_time, p.end_time, dur_ms, freq_khz, p.snr_db
                    );

                    view! {
                        <div
                            class=item_class
                            title=tooltip
                            on:click=move |_| on_pulse_click(pulse.clone())
                        >
                            <span class="pulse-index">{format!("#{}", pulse2.index)}</span>
                            <span class="pulse-time">{time_text}</span>
                            <span class="pulse-dur">{dur_text}</span>
                            <span class="pulse-freq">{freq_text}</span>
                            <span class="pulse-snr">{snr_text}</span>
                        </div>
                    }
                }).collect();

                view! {
                    <div class="setting-group">
                        <div class="setting-group-title">{format!("Pulses ({})", count)}</div>
                        <div class="pulse-list">
                            {pulse_items}
                        </div>
                    </div>
                }.into_any()
            }}
        </div>
    }
}


fn event_target_value(ev: &web_sys::Event) -> String {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|el| el.value())
        .unwrap_or_default()
}

fn event_target_checked(ev: &web_sys::Event) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|el| el.checked())
        .unwrap_or(false)
}

/// Yield once to the browser event loop via a zero-duration setTimeout.
async fn yield_to_browser() {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        let win = web_sys::window().unwrap();
        let cb = wasm_bindgen::closure::Closure::once_into_js(move || {
            let _ = resolve.call0(&wasm_bindgen::JsValue::NULL);
        });
        let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(
            cb.unchecked_ref(), 0,
        );
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
