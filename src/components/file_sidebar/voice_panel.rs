//! "Voice" sidebar tab: pitch, formants and other voice measures of the
//! selection, or of the part of the file in view when there is no selection.
//!
//! The measurement runs in `crate::voice` (an app-level Effect), so the marks
//! over the spectrogram stay up to date while another tab is shown. This
//! panel shows the result and the two settings.

use crate::dsp::voice::{voice_frame_count, VoiceSummary};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{NotMeasuredReason, VoiceCeiling};
use leptos::prelude::*;

/// Whether the current file can be measured.
#[derive(Clone, Copy, PartialEq)]
enum FileKind {
    NoFile,
    Timeline,
    Live,
    File,
}

/// "1,234": a whole number with thousands separated by commas.
fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("\u{2212}{out}")
    } else {
        out
    }
}

/// A frequency in Hz: to the nearest 1 Hz below 1000 Hz, to the nearest
/// 10 Hz from there ("1,340 Hz").
fn hz_value(hz: f32) -> String {
    let rounded = if hz.abs() < 1000.0 {
        hz.round() as i64
    } else {
        (hz / 10.0).round() as i64 * 10
    };
    grouped(rounded)
}

fn hz(hz: f32) -> String {
    format!("{}\u{a0}Hz", hz_value(hz))
}

/// A signed whole number with a real minus sign.
fn signed(v: f32) -> String {
    let r = v.round() as i64;
    if r < 0 {
        format!("\u{2212}{}", -r)
    } else {
        r.to_string()
    }
}

fn cm(v: f32) -> String {
    if v >= 10.0 {
        format!("{:.0}\u{a0}cm", v)
    } else {
        format!("{:.1}\u{a0}cm", v)
    }
}

/// One row of the table: name, value, second value. A `None` value shows
/// "not found". A second value exists only with its value, so a `None`
/// second value leaves its cell empty: the row already says "not found".
struct Row {
    name: &'static str,
    value: Option<String>,
    second: Option<String>,
    value_title: Option<&'static str>,
    second_title: Option<&'static str>,
    name_title: Option<&'static str>,
    /// The value takes the second value's column too (a range of two
    /// numbers does not fit in one column of the default sidebar width).
    wide: bool,
    /// F1 to F4 (0 to 3): the name has a swatch of the formant's colour
    /// on the spectrogram, so the table is the marks' legend.
    formant: Option<usize>,
}

impl Row {
    fn one(name: &'static str, value: Option<String>) -> Self {
        Self {
            name,
            value,
            second: None,
            value_title: None,
            second_title: None,
            name_title: None,
            wide: false,
            formant: None,
        }
    }
}

/// The rows above the formants and the rows below them.
fn rows(s: Option<&VoiceSummary>) -> (Vec<Row>, Vec<Row>, Vec<Row>) {
    let get = |f: fn(&VoiceSummary) -> Option<String>| s.and_then(f);
    let top = vec![
        Row {
            value_title: Some("Median pitch of the voiced frames"),
            ..Row::one("Pitch", get(|s| s.f0_median_hz.map(hz)))
        },
        Row {
            value_title: Some("5th to 95th percentile of the voiced frames"),
            wide: true,
            ..Row::one(
                "Pitch range",
                get(|s| {
                    s.f0_p5_hz.zip(s.f0_p95_hz).map(|(lo, hi)| {
                        // A steady pitch: "120 Hz", not "120 to 120 Hz".
                        let (lo, hi) = (hz_value(lo), hz_value(hi));
                        if lo == hi {
                            format!("{lo}\u{a0}Hz")
                        } else {
                            format!("{lo} to {hi}\u{a0}Hz")
                        }
                    })
                }),
            )
        },
        Row::one(
            "Voiced",
            get(|s| s.voiced_fraction.map(|v| format!("{:.0}%", v * 100.0))),
        ),
        Row::one(
            "Harmonics to noise",
            get(|s| s.hnr_median_db.map(|v| format!("{}\u{a0}dB", signed(v)))),
        ),
    ];
    let formants = (0..4)
        .map(|i| {
            let f = s.and_then(|s| s.formant_medians[i]);
            Row {
                name: ["F1", "F2", "F3", "F4"][i],
                value: f.map(|f| hz(f.freq_hz)),
                second: f.map(|f| hz(f.bandwidth_hz)),
                value_title: None,
                second_title: None,
                name_title: None,
                wide: false,
                formant: Some(i),
            }
        })
        .collect();
    let bottom = vec![
        Row::one("Formant spacing", get(|s| s.formant_spacing_hz.map(hz))),
        Row {
            name_title: Some("Estimated from the formant spacing"),
            ..Row::one("Vocal tract length", get(|s| s.vocal_tract_cm.map(cm)))
        },
        Row::one("Spectral centroid", get(|s| s.centroid_hz.map(hz))),
        Row::one(
            "Spectral tilt",
            get(|s| {
                s.tilt_db_per_octave
                    .map(|v| format!("{}\u{a0}dB/octave", signed(v)))
            }),
        ),
        // One value across two columns: "9 (9.7 per s)". As two cells, a
        // two-digit rate ran into the panel's right edge.
        Row {
            wide: true,
            ..Row::one(
                "Voiced stretches",
                s.map(|s| match s.voiced_stretches_per_s {
                    Some(rate) if s.voiced_stretches > 0 => {
                        format!("{} ({rate:.1}\u{a0}per\u{a0}s)", s.voiced_stretches)
                    }
                    _ => s.voiced_stretches.to_string(),
                }),
            )
        },
    ];
    (top, formants, bottom)
}

/// The shortest stretch with one frame at `rate`, in seconds.
fn shortest_secs(rate: u32, ceiling: VoiceCeiling) -> f64 {
    let params = ceiling.params();
    let (mut lo, mut hi) = (1usize, rate as usize * 2);
    if voice_frame_count(hi, rate, &params) == 0 {
        return hi as f64 / f64::from(rate.max(1));
    }
    while lo < hi {
        let mid = (lo + hi) / 2;
        if voice_frame_count(mid, rate, &params) > 0 {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    lo as f64 / f64::from(rate.max(1))
}

#[component]
pub(crate) fn VoicePanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    // From now on the marks over the spectrogram are measured while another
    // tab is shown too.
    state.voice.used().set(true);

    let file_kind = Memo::new(move |_| {
        if state.timeline.active().get().is_some() {
            return FileKind::Timeline;
        }
        let index = state.library.current_index().get();
        state.library.files().with(|files| {
            match index
                .and_then(|i| files.get(i))
                .map(|f| f.is_recording || f.is_live_listen)
            {
                None => FileKind::NoFile,
                Some(true) => FileKind::Live,
                Some(false) => FileKind::File,
            }
        })
    });
    let file_rate = Memo::new(move |_| {
        let index = state.library.current_index().get()?;
        state
            .library
            .files()
            .with(|files| files.get(index).map(|f| f.audio.sample_rate))
    });

    let caption = move || {
        if let Some(r) = state.voice.result().get() {
            return r.stretch.caption();
        }
        if let Some(n) = state.voice.not_measured().get() {
            return n.stretch.caption();
        }
        if state.voice.progress().get().is_some() {
            return "Measuring\u{2026}".to_string();
        }
        String::new()
    };

    // One line above the table when the numbers need it.
    let message = move || -> Option<String> {
        if let Some(n) = state.voice.not_measured().get() {
            return Some(match n.reason {
                NotMeasuredReason::ReadFailed => "Couldn't read the audio".to_string(),
                // One line in the default sidebar width, so the table
                // below does not move.
                NotMeasuredReason::TooShort => format!(
                    "Too short to measure (under {})",
                    crate::voice::secs_text(shortest_secs(n.request.rate, n.request.ceiling))
                ),
            });
        }
        let r = state.voice.result().get()?;
        (r.summary.f0_median_hz.is_none()).then(|| "No voiced sound in this stretch.".to_string())
    };

    // Shown when the file's rate is too low for the chosen ceiling.
    let rate_note = move || {
        let rate = file_rate.get()?;
        let ceiling = state.voice.ceiling().get().ceiling_hz();
        let top = rate as f32 / 2.0;
        (top < ceiling).then(|| {
            format!(
                "This recording's highest frequency is {}.",
                crate::format_units::khz(top.round() as i64, 2)
            )
        })
    };

    let pitch_range = move || {
        let p = state.voice.ceiling().get().params();
        format!(
            "Pitch searched from {} to {}\u{a0}Hz",
            hz_value(p.f0_min_hz),
            hz_value(p.f0_max_hz)
        )
    };

    let progress_width = move || {
        state
            .voice
            .progress()
            .get()
            .map_or("0%".to_string(), |p| format!("{:.0}%", p * 100.0))
    };

    let copy = move |_| {
        let result = state.voice.result().get_untracked();
        let ceiling = state.voice.ceiling().get_untracked();
        let mut text = String::from("Voice\n");
        text.push_str(&caption());
        text.push('\n');
        text.push_str(&format!("Formants up to {}\n", ceiling.label()));
        if let Some(m) = message() {
            text.push_str(&m);
            text.push('\n');
        }
        let summary = result.as_ref().map(|r| &r.summary);
        let (top, formants, bottom) = rows(summary);
        let line = |row: &Row, second_name: &str| {
            let value = row.value.clone().unwrap_or_else(|| "not found".to_string());
            match &row.second {
                Some(second) => format!("{}: {value} ({second_name}{second})\n", row.name),
                None => format!("{}: {value}\n", row.name),
            }
        };
        for row in &top {
            text.push_str(&line(row, ""));
        }
        for row in &formants {
            text.push_str(&line(row, "bandwidth: "));
        }
        for row in &bottom {
            text.push_str(&line(row, ""));
        }
        super::copy_to_clipboard(text.trim_end());
    };

    let table = move || {
        let result = state.voice.result().get();
        let (top, formants, bottom) = rows(result.as_ref().map(|r| &r.summary));
        // Before the first result the value cells are empty; afterwards a
        // missing value says "not found".
        let measured = result.is_some();
        let cell = move |text: Option<String>,
                         title: Option<&'static str>,
                         shown: bool,
                         class: &'static str,
                         span: &'static str| {
            match (text, shown && measured) {
                (Some(t), _) => {
                    view! { <td class=class title=title colspan=span>{t}</td> }.into_any()
                }
                (None, true) => view! {
                    <td class=format!("{class} voice-missing") colspan=span>"not found"</td>
                }
                .into_any(),
                (None, false) => view! { <td class=class colspan=span></td> }.into_any(),
            }
        };
        let row_view = move |row: Row| {
            view! {
                <tr>
                    <th scope="row" title=row.name_title>
                        {row.formant.map(|i| {
                            let colors = crate::canvas::voice_marks::formant_colors();
                            view! {
                                <span
                                    class="voice-swatch"
                                    style:background-color=colors[i]
                                ></span>
                            }
                        })}
                        {row.name}
                    </th>
                    {cell(row.value, row.value_title, true, "voice-num", if row.wide { "2" } else { "1" })}
                    {(!row.wide).then(|| {
                        cell(row.second, row.second_title, false, "voice-num voice-second", "1")
                    })}
                </tr>
            }
        };
        view! {
            <table class="voice-table">
                <colgroup>
                    <col class="voice-col-name" />
                    <col class="voice-col-value" />
                    <col class="voice-col-second" />
                </colgroup>
                <tbody>
                    {top.into_iter().map(row_view).collect_view()}
                    <tr class="voice-subhead">
                        <th scope="col">"Formant"</th>
                        <td></td>
                        <th scope="col" class="voice-num voice-second">"Bandwidth"</th>
                    </tr>
                    {formants.into_iter().map(row_view).collect_view()}
                    <tr class="voice-gap"><td colspan="3"></td></tr>
                    {bottom.into_iter().map(row_view).collect_view()}
                </tbody>
            </table>
        }
    };

    move || {
        let empty = match file_kind.get() {
            FileKind::NoFile => Some("No file selected"),
            FileKind::Timeline => Some("Voice measures one recording, not a timeline"),
            FileKind::Live => Some("Voice measures recordings, not live input"),
            FileKind::File => None,
        };
        if let Some(message) = empty {
            return view! {
                <div class="sidebar-panel">
                    <div class="sidebar-panel-empty">{message}</div>
                </div>
            }
            .into_any();
        }
        view! {
            <div class="sidebar-panel voice-panel">
                <div class="voice-caption">{caption}</div>
                <div
                    class="voice-progress"
                    class:active=move || state.voice.progress().get().is_some()
                >
                    <div class="voice-progress-fill" style:width=progress_width></div>
                </div>
                <label class="setting-row voice-check-row">
                    <span class="setting-label">"Show on spectrogram"</span>
                    <input
                        type="checkbox"
                        class="setting-checkbox"
                        prop:checked=move || state.voice.show_on_spectrogram().get()
                        on:change=move |ev| {
                            state.voice.show_on_spectrogram().set(event_target_checked(&ev));
                        }
                    />
                </label>
                <div class="voice-setting">
                    <label class="setting-label" for="voice-ceiling">"Formants up to"</label>
                    <select
                        id="voice-ceiling"
                        class="setting-select voice-select"
                        on:change=move |ev| {
                            if let Some(c) = VoiceCeiling::from_key(&event_target_value(&ev)) {
                                state.voice.ceiling().set(c);
                            }
                        }
                    >
                        {VoiceCeiling::ALL
                            .into_iter()
                            .map(|c| {
                                view! {
                                    <option
                                        value=c.key()
                                        selected=move || state.voice.ceiling().get() == c
                                    >
                                        {c.label()}
                                    </option>
                                }
                            })
                            .collect_view()}
                    </select>
                    <div class="voice-hint">{pitch_range}</div>
                    {move || rate_note().map(|note| view! { <div class="voice-hint">{note}</div> })}
                </div>
                <div class="voice-message">{message}</div>
                {table}
                <div class="voice-actions">
                    <button
                        class="copy-report-btn"
                        title="Copy the measures as text"
                        on:click=copy
                    >
                        "Copy"
                    </button>
                </div>
            </div>
        }
        .into_any()
    }
}
