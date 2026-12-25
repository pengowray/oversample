use crate::annotations::AnnotationKind;
use crate::state::store_fields::*;
use crate::state::{AppState, CanvasTool, SpectrogramHandle};
use leptos::prelude::*;

/// Format a frequency value for display (e.g. "45.0 kHz" or "800 Hz").
fn fmt_freq(f: f64) -> String {
    if f >= 1000.0 {
        format!("{:.1} kHz", f / 1000.0)
    } else {
        format!("{:.0} Hz", f)
    }
}

/// Format a selection/annotation's dimensions: duration and optional freq range.
fn format_selection_dims(duration: f64, freq_low: Option<f64>, freq_high: Option<f64>) -> String {
    let dur_str = crate::format_time::format_duration(duration, 3);
    match (freq_low, freq_high) {
        (Some(fl), Some(fh)) => format!(
            "Duration: {}   Freq range: {:.0} – {:.0} kHz",
            dur_str,
            fl / 1000.0,
            fh / 1000.0
        ),
        _ => format!("Duration: {}", dur_str),
    }
}

#[component]
pub fn AnalysisPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let selection_dims = move || {
        let selection = state.interaction.selection().get()?;
        let d = selection.time_end - selection.time_start;
        if d > 0.0001 {
            Some(format_selection_dims(
                d,
                selection.freq_low,
                selection.freq_high,
            ))
        } else {
            None
        }
    };

    let annotation_dims = move || {
        let ids = state.annotations.selected_ids().get();
        if ids.is_empty() {
            return None;
        }
        let id = state.current_file_id_tracked()?;
        let store = state.annotations.store().get();
        let set = store.get(id)?;
        // Show dims for single selected annotation
        if ids.len() == 1 {
            let ann = set.annotations.iter().find(|a| a.id == ids[0])?;
            match &ann.kind {
                AnnotationKind::Region(r) => {
                    let d = r.time_end - r.time_start;
                    if d > 0.0001 {
                        Some(format_selection_dims(d, r.freq_low, r.freq_high))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        } else {
            Some(format!("{} annotations selected", ids.len()))
        }
    };

    view! {
        <div class="analysis-panel">
            {move || {
                let has_file = !state.no_recording_open();

                if !has_file {
                    return view! {
                        <span style="color: #555">"Load a file..."</span>
                    }.into_any();
                }

                // Selection dimensions take priority
                if let Some(dims) = selection_dims() {
                    return view! {
                        <span>{dims}</span>
                    }.into_any();
                }

                // Selected annotation dimensions
                if let Some(dims) = annotation_dims() {
                    return view! {
                        <span style="color: #aaa">{dims}</span>
                    }.into_any();
                }

                // BandFF / HET handle interaction
                if let Some(handle) = state.interaction.spec_drag_handle().get() {
                    let msg = match handle {
                        SpectrogramHandle::BandFfUpper | SpectrogramHandle::BandFfLower | SpectrogramHandle::BandFfMiddle => {
                            let lo = state.filter.band_ff_freq_lo().get();
                            let hi = state.filter.band_ff_freq_hi().get();
                            format!("Band: {} – {}", fmt_freq(lo), fmt_freq(hi))
                        }
                        SpectrogramHandle::HetCenter => {
                            let f = state.transform.het_frequency().get();
                            format!("Heterodyne: {}", fmt_freq(f))
                        }
                        SpectrogramHandle::HetBandUpper | SpectrogramHandle::HetBandLower => {
                            let f = state.transform.het_frequency().get();
                            let c = state.transform.het_cutoff().get();
                            format!("Heterodyne: {} ± {}", fmt_freq(f), fmt_freq(c))
                        }
                        SpectrogramHandle::HetCombEdge { .. } | SpectrogramHandle::HetCombMove { .. } => {
                            let bands = crate::components::mode_button::ssb_bands(state);
                            bands
                                .and_then(|bands| {
                                    let (lowest, _) = bands.edges_hz().next()?;
                                    Some(format!(
                                        "Band width {}, lowest band starts at {}",
                                        fmt_freq(bands.tuning().width_hz),
                                        fmt_freq(lowest),
                                    ))
                                })
                                .unwrap_or_default()
                        }
                    };
                    return view! {
                        <span style="color: #888">{msg}</span>
                    }.into_any();
                }

                // Axis drag
                if let (Some(start), Some(current)) = (state.interaction.axis_drag_start_freq().get(), state.interaction.axis_drag_current_freq().get()) {
                    let lo = start.min(current);
                    let hi = start.max(current);
                    // The range is the recording's. Say so when the axis
                    // labels are scaled to heard frequencies (XForm with TE).
                    let whose = if crate::heard_axis::heard_axis(&state)
                        .is_some_and(|h| h.picture == crate::heard_axis::Picture::Recording)
                    {
                        "recording "
                    } else {
                        ""
                    };
                    let msg = format!("Selecting frequency range: {whose}{} – {}", fmt_freq(lo), fmt_freq(hi));
                    return view! {
                        <span style="color: #888">{msg}</span>
                    }.into_any();
                }

                // Annotation resize drag
                if state.annotations.drag_handle().get().is_some() {
                    return view! {
                        <span style="color: #888">"Resizing annotation..."</span>
                    }.into_any();
                }

                // Drag in progress
                if state.interaction.is_dragging().get() {
                    let msg = match state.interaction.canvas_tool().get() {
                        CanvasTool::Hand => "Panning...",
                        CanvasTool::Selection => "Selecting...",
                    };
                    return view! {
                        <span style="color: #888">{msg}</span>
                    }.into_any();
                }

                // Hovering label area
                if state.interaction.mouse_in_label_area().get() {
                    return view! {
                        <span style="color: #666">"Drag to set band"</span>
                    }.into_any();
                }

                // Mouse on spectrogram: show time and frequency
                let freq = state.interaction.mouse_freq().get();
                let time = state.interaction.cursor_time().get();
                if let (Some(f), Some(t)) = (freq, time) {
                    // The same values as the axes: heard ones under XForm with TE.
                    let text = match crate::heard_axis::heard_axis(&state) {
                        Some(h) => format!(
                            "heard {:.3}s  {}",
                            t * h.time_scale,
                            fmt_freq(f * h.label_scale())
                        ),
                        None => format!("{:.3}s  {}", t, fmt_freq(f)),
                    };
                    return view! {
                        <span style="color: #777">{text}</span>
                    }.into_any();
                }

                // Loading files
                let loading = state.library.loading().get();
                if !loading.is_empty() {
                    let msg = if loading.len() == 1 {
                        let entry = &loading[0];
                        let stage = match &entry.stage {
                            crate::state::LoadingStage::Downloading(0) => "Downloading".to_string(),
                            crate::state::LoadingStage::Downloading(pct) => format!("Downloading {}%", pct),
                            crate::state::LoadingStage::Decoding => "Decoding".to_string(),
                            crate::state::LoadingStage::Preview => "Generating preview".to_string(),
                            crate::state::LoadingStage::Spectrogram(pct) => format!("Spectrogram {}%", pct),
                            crate::state::LoadingStage::Finalizing => "Finalizing".to_string(),
                            crate::state::LoadingStage::Streaming => "Streaming".to_string(),
                        };
                        format!("Loading: {} ({})", entry.name, stage)
                    } else {
                        format!("Loading {} files...", loading.len())
                    };
                    return view! {
                        <span style="color: #888">{msg}</span>
                    }.into_any();
                }

                // Hash computing
                if state.status.hash_computing().get() {
                    return view! {
                        <span style="color: #666">"Computing file identity..."</span>
                    }.into_any();
                }

                // Default: empty
                view! {
                    <span></span>
                }.into_any()
            }}
        </div>
    }
}
