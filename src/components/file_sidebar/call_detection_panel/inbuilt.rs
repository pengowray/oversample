//! The in-built detector in the Calls tab: its settings, the calls of the
//! chosen part with their measurements (`call_figures_panel.rs`), and the
//! recording's call trains.

use super::{combined, count, event_target_value, parts, search_when_open};
use crate::call_annotations::{count_call_annotations, AnnotateWhat};
use crate::components::file_sidebar::call_figures_panel::CallFiguresPanel;
use crate::dsp::call_detect::{CallKind, CallScanParams};
use crate::kept::makers::CallKeep;
use crate::progress_text::percent;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use parts::Fold;

fn khz(hz: f32) -> String {
    format!("{:.0}", hz / 1000.0)
}

/// Why the detector gave a sound its kind.
pub(in crate::components::file_sidebar) fn kind_tooltip(
    kind: CallKind,
    params: &CallScanParams,
) -> String {
    match kind {
        CallKind::Bat => {
            "A similar call (peak within 5 kHz) is within 0.6 s before or after this detection. \
             At least one of the two is 18 dB or more above the noise floor, or both are \
             constant-frequency (CF) calls with peaks within 1.5 kHz."
                .to_string()
        }
        CallKind::Single => "Probably a bat call, but no similar call (peak within 5 kHz) is \
                             within 0.6 s before or after this detection, or neither of the \
                             two is 18 dB or more above the noise floor."
            .to_string(),
        CallKind::Tone => "Part of a steady tone lasting longer than 150 ms, such as a rat's \
                           22 kHz alarm call or electrical hum."
            .to_string(),
        CallKind::PeriodicPulse => {
            "Probably electrical interference. Part of a series of 8 or more \
                             detections with peaks within 1.5 kHz and the same spacing between \
                             them (within 1 ms). Bats vary the spacing of their calls."
                .to_string()
        }
        CallKind::Broadband => format!(
            "Probably a click, rustle or footstep. Its frequency range reaches within 1 kHz of \
             the lowest frequency searched ({} kHz).",
            khz(params.band_lo_hz())
        ),
        CallKind::TooLow => format!(
            "Peak frequency is below the lowest bat frequency ({} kHz), set under Detection \
             Settings.",
            khz(params.min_bat_hz)
        ),
        CallKind::Echo => {
            "Probably the echo of the call just before it. It starts within 30\u{a0}ms \
                           of the end of that call, has no other frequencies, and is at least \
                           10\u{a0}dB quieter (18\u{a0}dB after the first 8\u{a0}ms)."
                .to_string()
        }
        CallKind::Audible => format!(
            "Probably a bird, voice or footstep. The audible range (2 to {} kHz) was loud at the \
             same moment: more than 4\u{a0}dB above its noise floor, and less than 28\u{a0}dB below \
             this sound.",
            khz(params.audible_band_hz().1)
        ),
    }
}

/// The settings that are not at their start value.
fn changed_settings(p: &CallScanParams) -> Vec<String> {
    let d = CallScanParams::default();
    let mut f = Vec::new();
    if p.min_bat_hz != d.min_bat_hz {
        f.push(format!("Lowest bat frequency {} kHz", khz(p.min_bat_hz)));
    }
    if p.threshold_db != d.threshold_db {
        f.push(format!("Threshold {:.0} dB", p.threshold_db));
    }
    if p.min_call_ms != d.min_call_ms {
        f.push(format!("Min duration {:.1} ms", p.min_call_ms));
    }
    if p.max_call_ms != d.max_call_ms {
        f.push(format!("Max duration {:.0} ms", p.max_call_ms));
    }
    if p.trains.max_gap_s != d.trains.max_gap_s {
        f.push(format!("Train gap {:.1} s", p.trains.max_gap_s));
    }
    f
}

#[component]
pub(super) fn InbuiltDetection(settings_open: RwSignal<bool>) -> impl IntoView {
    let state = expect_context::<AppState>();

    // Settings as shown while a slider is dragged; copied to the detector's
    // settings when it is released.
    let draft = RwSignal::new(state.call_detection.params().get_untracked());
    search_when_open(state, false);

    let commit = move || {
        let d = draft.get_untracked();
        // The lowest bat frequency is shared with the loudest-frequency line,
        // ZC and HFR. The slider changes the value in force: the file's own
        // (Settings > Bats > this file) if it has one, else the app setting.
        if d.min_bat_hz != state.lowest_bat_hz_untracked() {
            let own = state.library.current_index().get_untracked().filter(|&i| {
                let id = state.file_id_at(i);
                id.is_some_and(|id| state.file_lowest_bat_hz(id).is_some())
            });
            match own {
                Some(i) => state.set_file_lowest_bat_hz(i, Some(d.min_bat_hz)),
                None => state.set_lowest_bat_hz(d.min_bat_hz),
            }
        }
        let old = state.call_detection.params().get_untracked();
        let new = CallScanParams {
            min_bat_hz: old.min_bat_hz,
            ..d
        };
        if old != new {
            state.call_detection.params().set(new);
        }
    };
    // Follow changes made elsewhere (Settings > Bats, or another file), so
    // the next commit here doesn't put an old value back.
    Effect::new(move || {
        let p = state.call_detection_params();
        if draft.get_untracked() != p {
            draft.set(p);
        }
    });

    let current_file = Memo::new(move |_| state.current_file_id_tracked());
    let has_results = Memo::new(move |_| {
        let scanned = state.detected_on();
        state.call_detection.scanning().with(|s| s.is_none())
            && scanned.is_some()
            && scanned == current_file.get()
    });
    let facts = Memo::new(move |_| changed_settings(&state.call_detection_params()));
    let in_force = move || {
        facts.with(|f| !f.is_empty()).then(|| {
            view! {
                <div class="cd-notes cd-changed">
                    {parts::facts_line(settings_open, move || facts.get())}
                </div>
            }
        })
    };

    // Another method's run on this recording, or why the search cannot run.
    let status = move || {
        let file = current_file.get()?;
        // A model another method started on this file (Birds and bats finds
        // sounds when the tab opens): its progress, and Stop.
        if combined::run_on(state, file) {
            let busy = combined::other_run_progress(state);
            // In an action row, so it looks as in the other methods.
            return Some(
                view! {
                    <div class="cd-action-row">
                        <div class="cd-action">{parts::busy_row(state, busy)}</div>
                    </div>
                }
                .into_any(),
            );
        }
        if !has_results.get() || state.call_detection.band_hz().get().is_some() {
            return None;
        }
        let params = state.call_detection_params();
        // A lossy file whose sound stops below the lowest frequency searched.
        if let Some(top) = state.call_detection.content_top_hz().get() {
            return Some(
                view! {
                    <div class="cd-notes">
                        <div class="detection-status-note">{format!(
                            "Not searched: compression removed all sound above {}, and the search starts at {}.",
                            crate::format_units::khz(top as i64, 1),
                            crate::format_units::khz(params.band_lo_hz() as i64, 0),
                        )}</div>
                        <div class="detection-status-note">{format!(
                            "Set the lowest bat frequency below {} to search this recording.",
                            crate::format_units::khz(top as i64, 1),
                        )}</div>
                    </div>
                }
                .into_any(),
            );
        }
        let rate = state.library.files().with(|files| {
            state
                .library
                .current_index()
                .get()
                .and_then(|i| files.get(i))
                .map(|f| f.audio.sample_rate)
                .unwrap_or(0)
        });
        let min_rate = 2.0 * (params.band_lo_hz() + 1000.0);
        let half_rate = rate as f32 / 2.0;
        let hint = (half_rate > 8_000.0).then(|| {
            format!(
                "Set the lowest bat frequency below {} kHz to search this recording.",
                khz(half_rate)
            )
        });
        Some(
            view! {
                <div class="cd-notes">
                    <div class="detection-error">{format!(
                        "Sample rate too low: {} kHz. The search needs a sample rate above {} kHz.",
                        khz(rate as f32),
                        khz(min_rate)
                    )}</div>
                    {hint.map(|h| view! { <div class="detection-status-note">{h}</div> })}
                </div>
            }
            .into_any(),
        )
    };

    // The whole recording is searched for the boxes and the call trains. Under
    // the list, which does not wait for it.
    let searching = move || {
        if state.call_detection.scanning().with(|s| s.is_some()) {
            let done = state.call_detection.progress().get();
            let text = format!("Searching for bat calls\u{2026} {} done", percent(done));
            Some(
                view! {
                    <div class="cd-notes">
                        <div class="cd-progress-text">{text}</div>
                        <div class="detection-progress">
                            <div class="detection-progress-fill" style=format!("width:{:.0}%", done * 100.0)></div>
                        </div>
                    </div>
                }
                .into_any(),
            )
        } else {
            None
        }
    };

    // One slider row: label, current value, range input.
    let slider = move |label: &'static str,
                       tooltip: &'static str,
                       (min, max, step): (f64, f64, f64),
                       get: fn(&CallScanParams) -> f64,
                       set: fn(&mut CallScanParams, f64),
                       shown: fn(f64) -> String| {
        view! {
            <div class="setting-row" title=tooltip>
                <span class="setting-label">{label}</span>
                <span class="setting-value">{move || shown(draft.with(get))}</span>
            </div>
            <div class="setting-row" title=tooltip>
                <input
                    type="range"
                    class="setting-range"
                    aria-label=label
                    min=min.to_string()
                    max=max.to_string()
                    step=step.to_string()
                    prop:value=move || draft.with(get).to_string()
                    on:input=move |ev| {
                        if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                            draft.update(|d| set(d, v));
                        }
                    }
                    on:change=move |_| commit()
                />
            </div>
        }
    };
    let settings = move || {
        settings_open.get().then(|| {
            view! {
                <div class="cd-settings">
                    {slider(
                        "Lowest bat frequency",
                        "Detections with a peak frequency below this are marked Low frequency. Default 16 kHz. Lower it to find free-tailed bats near 11 kHz; expect more false detections from birds and insects.\nThis is the Lowest bat frequency setting from Settings, which the Loudest-frequency line, ZC and HFR also use.",
                        (8.0, 30.0, 1.0),
                        |p| p.min_bat_hz as f64 / 1000.0,
                        |p, v| p.min_bat_hz = (v * 1000.0) as f32,
                        |v| format!("{v:.0} kHz"),
                    )}
                    {slider(
                        "Threshold",
                        "Sounds must be at least this many dB above the noise floor to be detected. Default 12 dB. Lower values find fainter calls and more noise.",
                        (6.0, 24.0, 1.0),
                        |p| p.threshold_db as f64,
                        |p, v| {
                            // Keep the release level 3 dB under the threshold, as in the defaults.
                            p.threshold_db = v as f32;
                            p.release_db = v as f32 - 3.0;
                        },
                        |v| format!("{v:.0} dB"),
                    )}
                    {slider(
                        "Min duration",
                        "Sounds shorter than this are ignored. Default 1 ms.",
                        (0.5, 5.0, 0.5),
                        |p| p.min_call_ms as f64,
                        |p, v| p.min_call_ms = v as f32,
                        |v| format!("{v:.1} ms"),
                    )}
                    {slider(
                        "Max duration",
                        "Sounds longer than this are treated as background noise and ignored. Default 100 ms.",
                        (20.0, 200.0, 10.0),
                        |p| p.max_call_ms as f64,
                        |p, v| p.max_call_ms = v as f32,
                        |v| format!("{v:.0} ms"),
                    )}
                    {slider(
                        "Train gap",
                        "Longest gap between calls in one call train. A call joins a train if it starts within this time after the train's last call ends and its peak is within 5 kHz of that call's peak. Default 0.5 s. Changing it regroups the trains straight away.",
                        (0.1, 2.0, 0.1),
                        |p| p.trains.max_gap_s,
                        |p, v| p.trains.max_gap_s = v,
                        |v| format!("{v:.1} s"),
                    )}
                    <crate::components::overlay_row::OverlayRow
                        overlay=crate::overlays::Overlay::Detections
                        no_settings=true
                        no_keep=true
                    />
                </div>
            }
        })
    };

    view! {
        <div class="cd-inbuilt">
            {in_force}
            {status}
            {settings}
            <CallFiguresPanel />
            {searching}
            {move || has_results.get().then(|| view! { <Trains has_results /> })}
        </div>
    }
}

/// The recording's call trains: how many, and a way to keep them.
#[component]
fn Trains(has_results: Memo<bool>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let what = RwSignal::new(AnnotateWhat::Trains);
    let trains = Memo::new(move |_| state.call_detection.trains().with(|t| t.len()));
    let to_add = Memo::new(move |_| {
        let (calls, trains) = state.call_detection.detected().with(|calls| {
            (state.call_detection.trains())
                .with(|trains| count_call_annotations(calls, trains, what.get(), true))
        });
        calls + trains
    });
    // Outline on the spectrogram the regions a choice would add, while the
    // pointer is over it or the keyboard focus is on it. Touch has no hover,
    // so a tap only picks the choice.
    let show_preview = move |what: AnnotateWhat| {
        state
            .call_detection
            .preview()
            .set(Some(crate::call_annotations::AnnotatePreview {
                what,
                bat_calls_only: true,
            }));
    };
    let hide_preview = move || state.call_detection.preview().set(None);
    // True while the preview shown is for the radio button with keyboard
    // focus. Only then does a blur clear the preview: clicking a radio button
    // also moves the focus, which blurs the button that had it, and the
    // choice under the pointer must keep its preview.
    let preview_from_focus = StoredValue::new(false);
    // A new search or another file clears the results and hides the
    // choices, so clear the preview too.
    Effect::new(move |_| {
        if !has_results.get() {
            hide_preview();
        }
    });
    on_cleanup(hide_preview);

    let body = move || {
        // Radio buttons in a column: the sidebar is too narrow for the three
        // options side by side.
        let option = move |value: AnnotateWhat, label: &'static str| {
            view! {
                <label
                    class="setting-label detection-radio"
                    on:pointerenter=move |ev| {
                        if ev.pointer_type() != "touch" {
                            preview_from_focus.set_value(false);
                            show_preview(value);
                        }
                    }
                    on:pointerleave=move |ev| {
                        if ev.pointer_type() != "touch" {
                            preview_from_focus.set_value(false);
                            hide_preview();
                        }
                    }
                >
                    <input
                        type="radio"
                        name="detection-annotate-what"
                        prop:checked=move || what.get() == value
                        on:change=move |_| what.set(value)
                        on:focus=move |ev| {
                            // Keyboard focus only; a click or tap also focuses.
                            if focus_visible(&ev) {
                                preview_from_focus.set_value(true);
                                show_preview(value);
                            }
                        }
                        on:blur=move |_| {
                            if preview_from_focus.get_value() {
                                preview_from_focus.set_value(false);
                                hide_preview();
                            }
                        }
                    />
                    {label}
                </label>
            }
        };
        let note = move || {
            let existing = crate::kept::existing(state, crate::call_annotations::is_from_detector);
            crate::kept::replaces_note(state, &existing).map(|text| view! {
                <div
                    class="detection-status-note detection-annotate-row"
                    title="Annotations without this tag are kept. Any that were inside a removed train move to the top level of the Annotations tab."
                >{text}</div>
            })
        };
        view! {
            <div class="detection-annotate-row detection-radio-group">
                {option(AnnotateWhat::Trains, "Trains")}
                {option(AnnotateWhat::TrainsWithCalls, "Trains with nested calls")}
                {move || (what.get() == AnnotateWhat::TrainsWithCalls).then(|| view! {
                    <div class="detection-status-note detection-radio-note">"Calls not in a train are kept at the top level"</div>
                })}
            </div>
            {note}
            <button
                class="psd-btn cd-add-btn"
                on:click=move |_| {
                    let keep = CallKeep { what: what.get_untracked(), bat_calls_only: true };
                    if let Some(kept) = crate::kept::current::keep_calls(state, keep) {
                        state.show_info_toast(kept.toast(state, "kept"));
                    }
                }
            >{move || format!("Keep as {}", count(to_add.get(), "annotation", "annotations"))}</button>
        }
    };
    let title = Signal::derive(move || {
        format!(
            "{} in this recording",
            count(trains.get(), "call train", "call trains")
        )
    });
    move || {
        (trains.get() > 0).then(|| {
            view! {
                <div class="cd-folds">
                    <Fold name="trains" title=title>{body()}</Fold>
                </div>
            }
        })
    }
}

/// True when the focus event's target shows a focus ring (`:focus-visible`):
/// the keyboard moved the focus, not a click or tap.
fn focus_visible(ev: &web_sys::FocusEvent) -> bool {
    use wasm_bindgen::JsCast;
    ev.target()
        .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
        .and_then(|el| el.matches(":focus-visible").ok())
        .unwrap_or(false)
}
