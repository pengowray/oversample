//! The Data analysis tab: how the part of the file chosen in the bar above it
//! (`crate::region`) uses its bits, its levels, highest sound and wSNR, and
//! what the file's first samples say about the recorder and the bit depth.
//!
//! The tests are in `oversample-core` (`dsp/data_tests.rs`), and
//! `data_report::build` turns their results into rows: each answer first, and
//! under it how the test works, which samples it used and its numbers.

use crate::components::device_drawing::{DeviceDialog, DevicePictures, NamedRecorder};
use crate::dsp::data_tests::{
    file_test_samples, FileTests, Quality, Stored, Tally, MOST_SAMPLES_AT_ONCE,
};
use crate::measure::{follow, work_in_bar, Shown, Wanted};
use crate::off::{self, Off};
use crate::region::{self, tabs, Part, Work};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, RightSidebarTab};
use leptos::prelude::*;
use oversample_core::bit_charts::{BitCharts, BitUse, BitView};
use oversample_core::data_report::{
    self, DataReport, DeviceClaim, Group, GroupKey, LowGainInput, PartInput, ReportInput, Row,
    Scope, Tone,
};
use oversample_core::device_hint::{self, ClaimSource};
use oversample_core::erased_sort::SortErased;
use oversample_core::measure::Measure;
use std::collections::HashSet;
use std::sync::Arc;

/// The rows whose detail is open. The report is drawn again while more of the
/// part is measured, and they stay open.
type Opened = StoredValue<HashSet<String>>;

/// A result of the open file, not of one that was open before.
fn of_file<M: Measure>(
    shown: RwSignal<Option<Arc<Shown<M>>>, LocalStorage>,
    file: &LoadedFile,
) -> Option<Arc<Shown<M>>> {
    let sound = |s: &Shown<M>| s.part.sound.key;
    shown
        .get()
        .filter(|s| sound(s).file == Some(file.id) && sound(s).rate == file.audio.sample_rate)
}

#[component]
pub(crate) fn AnalysisPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    // How the bit charts show samples below zero.
    let bit_view: RwSignal<BitView> = RwSignal::new(
        settings::get_raw(keys::BIT_CHARTS)
            .and_then(|key| BitView::from_key(&key))
            .unwrap_or_default(),
    );
    let opened = Opened::default();

    let current_file = move || {
        let idx = state.library.current_index().get();
        state
            .library
            .files()
            .with(|files| idx.and_then(|i| files.get(i).cloned()))
    };
    // ZC files have no samples to test (the audio placeholder is silent). The
    // view shows ZC statistics instead.
    let stored = Memo::new(move |_| {
        let meta = &current_file()?.audio.metadata;
        meta.zc_data.is_none().then_some(Stored {
            bits: meta.bits_per_sample,
            is_float: meta.is_float,
        })
    });
    let part = Memo::new(move |_| {
        stored.get()?;
        region::shown_part(state, tabs::needs(state, RightSidebarTab::Analysis)?)
    });

    let file_tests = follow::<FileTests>(state, move || {
        let sound = part.get()?.sound;
        let stored = stored.get()?;
        let samples = file_test_samples(stored, sound.key.rate, sound.channels);
        Some(Wanted {
            part: Part::whole(sound).first(samples),
            settings: stored,
            join: (),
        })
    });
    let tally = follow::<Tally>(state, move || {
        Some(Wanted {
            part: part.get()?,
            settings: stored.get()?,
            join: (),
        })
    });
    let quality = follow::<Quality>(state, move || {
        Some(Wanted {
            part: part.get()?.first(MOST_SAMPLES_AT_ONCE),
            settings: (),
            join: (),
        })
    });
    let failed = Memo::new(move |_| {
        [file_tests.work, tally.work, quality.work]
            .iter()
            .any(|w| w.get() == Work::Failed)
    });
    work_in_bar(state, move || match failed.get() {
        true => Work::Failed,
        false => tally.work.get(),
    });
    let is_old = move || file_tests.is_old() || tally.is_old() || quality.is_old();

    // The Low-gain ADC rows read the whole file. Start that scan once the
    // other tests have results, and again if it stopped part-way.
    Effect::new(move || {
        let Some(file) = current_file() else { return };
        let ready =
            of_file(file_tests.shown, &file).is_some() && of_file(quality.shown, &file).is_some();
        if !ready || off::sound_is_partial(state) {
            return;
        }
        let status = crate::low_gain_scan::status(state, file.id);
        if status == crate::low_gain_scan::Status::NotStarted {
            untrack(|| crate::low_gain_scan::ensure(state, file.id));
        }
    });

    // Nothing until every test has a result, so the groups appear once, each
    // in its place.
    let report = Memo::new(move |_| -> Option<DataReport> {
        let file = current_file()?;
        let of_part = of_file(tally.shown, &file)?;
        let of_quality = of_file(quality.shown, &file)?;
        let of_start = of_file(file_tests.shown, &file)?;
        let tests = of_start.out.as_ref()?;
        let rate = f64::from(file.audio.sample_rate);
        let low_gain = crate::low_gain_scan::status(state, file.id);
        let part = &of_part.part;
        let wsnr_part = &of_quality.part;
        // The part it was cut from has the same start.
        let wsnr_is_short = wsnr_part.start == part.start && wsnr_part.end < part.end;
        Some(data_report::build(&ReportInput {
            sample_rate: file.audio.sample_rate,
            bits_per_sample: file.audio.metadata.bits_per_sample,
            is_float: file.audio.metadata.is_float,
            format: file.audio.metadata.format,
            about: about(&of_part),
            scope: Scope {
                analysed_secs: tests.samples as f64 / rate,
                total_secs: of_start.part.sound.total as f64 / rate,
                samples: tests.samples as usize,
                channels: file.audio.channels,
            },
            claim: device_claim(&file),
            part: Some(PartInput {
                whole_file: part.is_whole(),
                bits: &of_part.out.bits,
                levels: of_part.out.levels.as_ref(),
                highest: &of_part.out.highest,
            }),
            bit: Some(&tests.bits),
            lsb: Some(&tests.low_bits),
            pip: Some(&tests.pipistrelle),
            am: Some(&tests.audiomoth),
            float_grid: &tests.float_steps,
            low_gain: match &low_gain {
                crate::low_gain_scan::Status::Measuring => LowGainInput::Measuring,
                crate::low_gain_scan::Status::Checking(percent) => LowGainInput::Checking(*percent),
                crate::low_gain_scan::Status::Done(channels) => LowGainInput::Done(channels),
                // The Effect above starts the scan once the tests finish,
                // and again if it stopped, so the Bit depth note can say
                // that the whole file will be checked as soon as the float
                // step results arrive, which changes the group's rows
                // anyway. Without this, the note would appear later, and
                // move Bit depth's rows down a line.
                crate::low_gain_scan::Status::NotStarted
                    if crate::low_gain_scan::applies(&file) =>
                {
                    LowGainInput::Measuring
                }
                crate::low_gain_scan::Status::NotStarted => LowGainInput::None,
            },
            wsnr: of_quality.out.as_deref(),
            wsnr_secs: wsnr_is_short.then(|| wsnr_part.len_secs()),
            // Other sites' "Quality" (iNaturalist's "Research grade") rates
            // the identification, not the sound, so only Xeno-canto's is used.
            xc_rating: file.site_metadata.as_ref().and_then(|m| m.xc_rating()),
            bit_view: bit_view.get(),
        }))
    });

    // For the picture beside the Recorder row. Apart from the report, which is drawn
    // again while more of the part is measured.
    let recorder = Memo::new(move |_| {
        report.with(Option::is_some).then_some(())?;
        let file = current_file()?;
        Some(NamedRecorder::new(device_claim(&file)?.text, &file))
    });
    let device_dialog = RwSignal::new(None);

    let identical = Memo::new(move |_| crate::level_pass::current_channels_identical(state));
    let copy_report = move |_: web_sys::MouseEvent| {
        let Some(file) = current_file() else { return };
        let text = match zc_report_text(&file) {
            Some(zc) => zc,
            None => {
                let mut text = file_text(&file, identical.get_untracked());
                if let Some(r) = report.get_untracked() {
                    text.push('\n');
                    text.push_str(&data_report::to_text(&r));
                }
                text
            }
        };
        super::copy_to_clipboard(&text);
    };

    view! {
        <div class="sidebar-panel data-analysis">
            {move || {
                let Some(f) = current_file() else {
                    // The bar above says that no recording is open.
                    return ().into_any();
                };
                let copy = view! {
                    <button class="copy-report-btn" on:click=copy_report
                        title="Copy every result, with its numbers, as text">"Copy report"</button>
                };
                if f.audio.metadata.zc_data.is_some() {
                    return view! {
                        <div class="da-scope">{copy}</div>
                        {render_zc_file_info(&f)}
                    }.into_any();
                }
                let sum = FileSummary::of(&f, identical.get());
                let structure_notes: Vec<_> = f.audio.metadata.wav.as_ref()
                    .map(|w| w.notes.iter().map(super::metadata_panel::wav_note_view).collect())
                    .unwrap_or_default();
                let structure_group = (!structure_notes.is_empty()).then(|| view! {
                    <div class="setting-group">
                        <div class="setting-group-title">"File structure"</div>
                        {structure_notes}
                    </div>
                });
                view! {
                    <div class="da-scope">{copy}</div>
                    <div class="setting-group">
                        <div class="setting-group-title">"File"</div>
                        <div class="analysis-stats">
                            {stat_tile(sum.sample_rate, "Sample rate")}
                            {stat_tile(sum.channels, "Channels")}
                            {stat_tile(sum.bit_depth, "Bit depth")}
                            {stat_tile(sum.duration, "Duration")}
                            {stat_tile(sum.samples, "Samples")}
                        </div>
                    </div>
                    {structure_group}
                }.into_any()
            }}
            <div class="part-result" class:old=is_old>
                {move || recorder.get().and_then(|r| DevicePictures::of_recorder(&r, device_dialog))}
                {move || report.get().map(|r| {
                    r.groups
                        .iter()
                        .map(|g| group_view(state, g, r.bit_charts.as_ref(), bit_view, opened))
                        .collect_view()
                })}
            </div>
            // Where the results will appear. The bar says it when the audio
            // couldn't be read.
            {move || (tally.has_part() && !failed.get() && report.with(Option::is_none)).then(|| view! {
                <div class="da-status">"Running the tests\u{2026}"</div>
            })}
            <DeviceDialog open=device_dialog />
        </div>
    }
}

/// "Whole file, 2m10s, channel 1 of 2": what the report's text is about.
fn about(shown: &Shown<Tally>) -> String {
    let part = &shown.part;
    let mut text = format!("{}, {}", part.kind.label(), region::text::times(part));
    if part.sound.channels > 1 {
        if let crate::audio::source::ChannelView::Channel(i) = part.sound.key.view {
            text.push_str(&format!(", channel {} of {}", i + 1, part.sound.channels));
        }
    }
    if !shown.complete {
        let so_far = region::text::so_far(part, region::Work::Measuring(shown.out.samples));
        text.push_str(&so_far.map_or(String::new(), |t| format!(". {t}")));
    }
    text
}

fn stat_tile(value: String, label: &'static str) -> impl IntoView {
    view! {
        <div class="analysis-stat">
            <span class="analysis-stat-value">{value}</span>
            <span class="analysis-stat-label">{label}</span>
        </div>
    }
}

/// The recorder the file's metadata names, and which metadata names it:
/// GUANO first, then a Wildlife Acoustics chunk or another recorder's own
/// header block, then the site the file was downloaded from.
pub(super) fn device_claim(f: &LoadedFile) -> Option<DeviceClaim> {
    let meta = &f.audio.metadata;
    let guano = meta.guano.as_ref().map(|g| g.fields.as_slice());
    if let Some((text, ClaimSource::Guano)) =
        device_hint::extract_device_claim_with_source(None, guano)
    {
        return Some(DeviceClaim {
            text,
            source: "the file's GUANO metadata".into(),
        });
    }
    if let Some(wav) = meta.wav.as_ref() {
        let model = wav.wamd.as_ref().and_then(|w| {
            w.fields
                .iter()
                .find(|(k, _)| k == "Model")
                .map(|(_, v)| v.trim().to_string())
        });
        if let Some(model) = model.filter(|m| !m.is_empty()) {
            return Some(DeviceClaim {
                text: format!("Wildlife Acoustics {model}"),
                source: "the file's Wildlife Acoustics metadata".into(),
            });
        }
        if let Some(block) = wav.recorder_block.as_ref() {
            return Some(DeviceClaim {
                text: block.recorder.to_string(),
                source: "a header that only this recorder writes".into(),
            });
        }
    }
    let site = f.site_metadata.as_ref()?;
    let (text, _) =
        device_hint::extract_device_claim_with_source(Some(site.fields.as_slice()), None)?;
    Some(DeviceClaim {
        text,
        source: site.site.name().to_string(),
    })
}

// ── Report rows ─────────────────────────────────────────────────────────

fn group_view(
    state: AppState,
    group: &Group,
    charts: Option<&BitCharts>,
    bit_view: RwSignal<BitView>,
    opened: Opened,
) -> impl IntoView {
    let rows: Vec<_> = group
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let name = if row.label.is_empty() {
                i.to_string()
            } else {
                row.label.clone()
            };
            let headline = i == 0 && group.key == GroupKey::Bits;
            row_view(row, headline, opened, format!("{} {name}", group.title))
        })
        .collect();
    let charts = charts
        .filter(|_| group.key == GroupKey::SampleValues)
        .map(|c| bit_charts_view(state, c, bit_view));
    let note = group
        .note
        .clone()
        .map(|n| view! { <div class="da-group-note">{n}</div> });
    view! {
        <div class="setting-group">
            <div class="setting-group-title">{group.title}</div>
            {note}
            {rows}
            {charts}
        </div>
    }
}

/// One result. A row with an explanation is a `<details>`: pressing the
/// answer opens how it was measured, in place.
fn row_view(row: &Row, headline: bool, opened: Opened, name: String) -> AnyView {
    let tone = match row.tone {
        Tone::Plain => "",
        Tone::Confirmed => " da-confirmed",
        Tone::Warning => " da-warning",
        Tone::Muted => " da-muted",
    };
    let class = format!(
        "da-row{tone}{}{}",
        if headline { " da-headline" } else { "" },
        if row.provisional {
            " da-provisional"
        } else {
            ""
        }
    );
    let label =
        (!row.label.is_empty()).then(|| view! { <div class="da-label">{row.label.clone()}</div> });
    let badge = row
        .badge
        .clone()
        .map(|b| view! { <span class="da-badge">{b}</span> });
    let note = row
        .note
        .clone()
        .map(|n| view! { <div class="da-note">{n}</div> });
    let answer = view! {
        {label}
        <div class="da-value">{row.value.clone()}{badge}</div>
        {note}
    };
    let link = row.link.clone().map(|(text, url)| {
        view! {
            <div class="da-part">
                <div class="da-part-title">"Source"</div>
                <a href=url target="_blank" rel="noopener noreferrer">{text}</a>
            </div>
        }
    });
    if !row.has_detail() {
        return view! { <div class=class>{answer}{link}</div> }.into_any();
    }
    let reason = (!row.reason.is_empty()).then(|| {
        view! {
            <div class="da-part">
                <div class="da-part-title">"Reason"</div>
                {row.reason.clone()}
            </div>
        }
    });
    let how = (!row.how.is_empty()).then(|| {
        view! {
            <div class="da-part">
                <div class="da-part-title">"How this is measured"</div>
                {row.how.clone()}
            </div>
        }
    });
    let data = (!row.data.is_empty()).then(|| {
        view! {
            <div class="da-part">
                <div class="da-part-title">"Samples used"</div>
                {row.data.clone()}
            </div>
        }
    });
    let numbers = (!row.numbers.is_empty()).then(|| {
        let rows: Vec<_> = row
            .numbers
            .iter()
            .map(|(k, v)| view! { <tr><th>{k.clone()}</th><td>{v.clone()}</td></tr> })
            .collect();
        view! { <table class="da-numbers"><tbody>{rows}</tbody></table> }
    });
    let open = opened.with_value(|o| o.contains(&name));
    let on_toggle = move |ev: web_sys::Event| {
        let is_open = event_target::<web_sys::Element>(&ev).has_attribute("open");
        opened.try_update_value(|o| {
            if is_open {
                o.insert(name.clone());
            } else {
                o.remove(&name);
            }
        });
    };
    view! {
        <details class=class open=open on:toggle=on_toggle>
            <summary>{answer}</summary>
            <div class="da-detail">{reason}{how}{data}{numbers}{link}</div>
        </details>
    }
    .into_any()
}

// ── Bit charts ──────────────────────────────────────────────────────────

/// How often each bit of a sample is 1, and the choice of how samples below
/// zero are shown.
fn bit_charts_view(
    state: AppState,
    charts: &BitCharts,
    chosen: RwSignal<BitView>,
) -> impl IntoView {
    let shown = charts.view;
    let is_float = charts.is_float;
    let choices: Vec<_> = BitView::ALL
        .into_iter()
        .map(|view| {
            let off = (view.for_file(is_float) != view).then_some(Off::FloatFlip);
            let class = if off.is_some() {
                "psd-btn disabled"
            } else if view == shown {
                "psd-btn psd-btn-active"
            } else {
                "psd-btn"
            };
            view! {
                <button
                    class=class
                    aria-pressed=(view == shown).to_string()
                    aria-disabled=off::aria(off)
                    title=move || off::title(state, view.title(), off)
                    on:click=move |ev: web_sys::MouseEvent| {
                        if !off::refused(state, &ev, || off) {
                            settings::set_raw(keys::BIT_CHARTS, view.key());
                            chosen.set(view);
                        }
                    }
                >{view.label()}</button>
            }
        })
        .collect();
    let grids: Vec<_> = charts
        .charts
        .iter()
        .map(|chart| {
            let cells: Vec<_> = chart
                .cells
                .iter()
                .map(|cell| {
                    let class = match cell.bit_use {
                        BitUse::NoSound | BitUse::Sign | BitUse::UnusedTop | BitUse::Exponent => {
                            "bit-cell unused"
                        }
                        BitUse::InUse => "bit-cell used",
                        BitUse::Odd => "bit-cell used caution",
                        BitUse::AlwaysZero => "bit-cell zero-padded",
                        BitUse::AlwaysOne => "bit-cell used full",
                    };
                    let detail = cell.detail.clone();
                    // Touch screens show no tooltip: a tap shows the text.
                    view! {
                        <div class=class title=cell.detail.clone()
                            on:click=move |ev: web_sys::MouseEvent| {
                                off::explain(state, &ev, detail.clone())
                            }>
                            <span class="bit-label">{cell.label.clone()}</span>
                            <span class="bit-value">{cell.percent.clone()}</span>
                        </div>
                    }
                })
                .collect();
            view! {
                <div class="bit-sign-header">{chart.title.clone()}</div>
                <div class="bit-grid">{cells}</div>
            }
        })
        .collect();
    view! {
        <details class="da-row">
            <summary><div class="da-label">"How often each bit is 1"</div></summary>
            <div class="da-detail">
                <div class="da-part">{charts.help.clone()}</div>
            </div>
        </details>
        <div class="da-row bit-charts">
            <div class="bit-view-choice">
                <span class="da-label">"Samples below zero"</span>
                <div class="psd-btn-group" role="group" aria-label="Samples below zero">
                    {choices}
                </div>
            </div>
            {grids}
            <div class="bit-sign-header bit-zero">{charts.zero.clone()}</div>
        </div>
    }
}

// ── Copy report ─────────────────────────────────────────────────────────

fn file_text(f: &LoadedFile, identical: bool) -> String {
    let sum = FileSummary::of(f, identical);
    let mut text = format!(
        "File\n  Name: {}\n  Sample rate: {}\n  Channels: {}\n  Bit depth: {}\n  Duration: {}\n  Samples: {}\n",
        f.name, sum.sample_rate, sum.channels, sum.bit_depth, sum.duration, sum.samples
    );
    if let Some(w) = f
        .audio
        .metadata
        .wav
        .as_ref()
        .filter(|w| !w.notes.is_empty())
    {
        text.push_str("\nFile structure\n");
        for n in &w.notes {
            text.push_str(&format!("  {}\n", n.text));
            if let Some(detail) = &n.detail {
                text.push_str(&format!("    {detail}\n"));
            }
        }
    }
    text
}

/// The copied report for an Anabat zero-crossing file, or `None` for audio.
fn zc_report_text(f: &LoadedFile) -> Option<String> {
    let mut report = "=== Data analysis ===\n".to_string();
    {
        let file = Some(f);
        if let Some(ref f) = file {
            if let Some(zc) = f.audio.metadata.zc_data.as_ref() {
                let md = &zc.metadata;
                let total = zc.times_s.len();
                let on = zc.on_dot_count();
                let off = total.saturating_sub(on);
                let off_pct = if total > 0 {
                    off as f64 * 100.0 / total as f64
                } else {
                    0.0
                };
                let mut freqs: Vec<f64> = zc
                    .freqs_hz
                    .iter()
                    .zip(&zc.off_mask)
                    .filter_map(|(&f, &of)| (!of && f > 0.0).then_some(f))
                    .collect();
                freqs.sort_erased_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let dur_text = crate::format_time::format_duration(zc.duration_secs(), 3);
                report.push_str("=== Zero-crossing recording ===\n");
                report.push_str(&format!("  File type: {}\n", md.file_type));
                report.push_str(&format!("  {}\n", zc_dots_text(total, on, off, off_pct)));
                if let (Some(&min), Some(&max)) = (freqs.first(), freqs.last()) {
                    let mean = freqs.iter().sum::<f64>() / freqs.len() as f64;
                    let median = freqs[freqs.len() / 2];
                    report.push_str(&format!(
                        "  Frequency range: {:.1} to {:.1} kHz, mean {:.1} kHz, median {:.1} kHz, from {} on dots with a frequency\n",
                        min / 1000.0, max / 1000.0, mean / 1000.0, median / 1000.0, data_report::count(freqs.len() as u64),
                    ));
                }
                report.push_str(&format!("  Duration: {}\n", dur_text));
                report.push_str(&format!(
                    "  divratio: {}, vres: {}, res1: {} Hz\n",
                    md.divratio, md.vres, md.res1
                ));
                if let Some(ts) = md.timestamp {
                    report.push_str(&format!(
                        "  Recorded: {:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}\n",
                        ts.year,
                        ts.month,
                        ts.day,
                        ts.hour,
                        ts.minute,
                        ts.second,
                        ts.microseconds_total
                    ));
                }
                if !md.location.is_empty() {
                    report.push_str(&format!("  Location: {}\n", md.location));
                }
                if !md.species.is_empty() {
                    report.push_str(&format!("  Species:  {}\n", md.species));
                }
                if !md.tape.is_empty() {
                    report.push_str(&format!("  Tape:     {}\n", md.tape));
                }
                if !md.date.is_empty() {
                    report.push_str(&format!("  Date:     {}\n", md.date));
                }
                if !md.spec.is_empty() {
                    report.push_str(&format!("  Spec:     {}\n", md.spec));
                }
                if !md.note1.is_empty() {
                    report.push_str(&format!("  Note 1:   {}\n", md.note1));
                }
                if !md.note2.is_empty() {
                    report.push_str(&format!("  Note 2:   {}\n", md.note2));
                }
                if !md.id_code.is_empty() {
                    report.push_str(&format!("  ID:       {}\n", md.id_code));
                }
                if !md.gps.is_empty() {
                    report.push_str(&format!("  GPS:      {}\n", md.gps));
                }
                if !md.guano.is_empty() {
                    report.push_str("\nGUANO metadata:\n");
                    for (k, v) in &md.guano {
                        report.push_str(&format!("  {} = {}\n", k, v));
                    }
                }
                return Some(report);
            }
        }
    }
    None
}

// ============================================================================
// File summary and the Anabat ZC view.
// ============================================================================

/// The File section's values, as shown in the panel and in Copy report.
struct FileSummary {
    sample_rate: String,
    channels: String,
    bit_depth: String,
    duration: String,
    samples: String,
}

impl FileSummary {
    /// `identical`: the file has 2 channels that are the same.
    fn of(f: &crate::state::LoadedFile, identical: bool) -> Self {
        let sr = f.audio.sample_rate;
        Self {
            sample_rate: if sr % 1000 == 0 {
                format!("{} kHz", sr / 1000)
            } else {
                format!("{:.1} kHz", sr as f64 / 1000.0)
            },
            channels: match f.audio.channels {
                1 => "Mono".to_string(),
                2 if identical => "2 (identical)".to_string(),
                2 => "Stereo".to_string(),
                n => format!("{} ch", n),
            },
            bit_depth: f.audio.metadata.bit_depth_label(),
            duration: crate::format_time::format_duration(f.audio.duration_secs, 3),
            samples: data_report::count(f.audio.source.total_samples()),
        }
    }
}

/// "412 dots: 300 on, 112 off (27.2%)".
fn zc_dots_text(total: usize, on: usize, off: usize, off_pct: f64) -> String {
    let n = |v: usize| data_report::count(v as u64);
    format!(
        "{} dots: {} on, {} off ({off_pct:.1}%)",
        n(total),
        n(on),
        n(off)
    )
}

/// Render the analysis panel's File-info area for an Anabat .zc file.
/// The audio side of these recordings is a silent placeholder, so the
/// normal File / Signal / wSNR / Bit-Usage / LSB / Mic-Signatures
/// sections don't apply — we replace them with a ZC-specific view that
/// surfaces the dot count, frequency range, header metadata, and any
/// embedded GUANO key/values.
fn render_zc_file_info(f: &crate::state::LoadedFile) -> impl IntoView {
    let Some(zc) = f.audio.metadata.zc_data.as_ref() else {
        return view! { <span></span> }.into_any();
    };
    let md = &zc.metadata;

    // ── Top-level facts ────────────────────────────────────────────────
    let total = zc.times_s.len();
    let on = zc.on_dot_count();
    let off = total.saturating_sub(on);
    let duration = zc.duration_secs();
    let dur_text = crate::format_time::format_duration(duration, 3);

    // Compute frequency stats over ON dots with valid frequency.
    let mut freqs: Vec<f64> = zc
        .freqs_hz
        .iter()
        .zip(&zc.off_mask)
        .filter_map(|(&f, &off)| (!off && f > 0.0).then_some(f))
        .collect();
    freqs.sort_erased_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let freq_range = if freqs.is_empty() {
        None
    } else {
        let min = freqs[0];
        let max = freqs[freqs.len() - 1];
        let mean = freqs.iter().sum::<f64>() / freqs.len() as f64;
        let median = freqs[freqs.len() / 2];
        Some((min, max, mean, median))
    };

    // (Header-metadata rows moved to the Info/Metadata tab —
    // see `zc_header_section()` in metadata_panel/zero_crossing.rs.)

    let guano_views: Vec<_> = md
        .guano
        .iter()
        .map(|(k, v)| {
            view! {
                <div class="bit-depth-stat" style="margin-left: 1em;">
                    {format!("{} = {}", k, v)}
                </div>
            }
        })
        .collect();
    let has_guano = !md.guano.is_empty();

    let off_pct = if total > 0 {
        off as f64 * 100.0 / total as f64
    } else {
        0.0
    };
    let dot_summary = zc_dots_text(total, on, off, off_pct);
    let freq_lines: Vec<_> = freq_range
        .map(|(min, max, mean, median)| {
            vec![
                view! {
                    <div class="bit-depth-stat bit-depth-primary">
                        {format!("Frequency range: {:.1} to {:.1} kHz, mean {:.1} kHz",
                            min / 1000.0, max / 1000.0, mean / 1000.0)}
                    </div>
                }
                .into_any(),
                view! {
                    <div class="bit-depth-stat">
                        {format!("Median {:.1} kHz, from {} on dots with a frequency",
                            median / 1000.0, data_report::count(freqs.len() as u64))}
                    </div>
                }
                .into_any(),
            ]
        })
        .unwrap_or_default();

    let divratio_explanation = "divratio is the recorder's frequency division ratio. The \
         frequency of a dot is divratio \u{d7} 1,000,000 / (time from the dot before it to the \
         dot after it, in \u{b5}s).";
    let file_type_text = format!(
        "ZC file type {}, {}",
        md.file_type,
        if md.file_type >= 132 {
            "with a time stamp and GUANO metadata"
        } else {
            "with no time stamp"
        },
    );

    view! {
        <div>
            <div class="setting-group">
                <div class="setting-group-title" title="The file holds the time of each dot, not a waveform.">
                    "Zero-crossing recording"
                </div>
                <div class="bit-depth-stat bit-depth-primary">{dot_summary}</div>
                {freq_lines}
                <div class="bit-depth-stat">
                    {format!("Duration: {}", dur_text)}
                </div>
                <div class="wsnr-detail">{file_type_text}</div>
                <div class="bit-depth-stat" title=divratio_explanation>
                    {format!("divratio: {}, vres: {}, res1: {} Hz",
                        md.divratio, md.vres, md.res1)}
                </div>
            </div>

            {if has_guano {
                view! {
                    <div class="setting-group">
                        <div class="setting-group-title">
                            "GUANO metadata"
                        </div>
                        {guano_views}
                    </div>
                }.into_any()
            } else { view! { <span></span> }.into_any() }}
        </div>
    }.into_any()
}
