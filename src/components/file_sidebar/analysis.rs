use crate::audio::source::{ChannelView, DEFAULT_ANALYSIS_WINDOW_SECS};
use crate::dsp::bit_analysis::{self, BitAnalysis};
use crate::dsp::lsb_autocorr::{self, LsbAutocorrResult, LsbVerdict};
use crate::dsp::pipistrelle::{self, PipistrelleResult};
use crate::dsp::wsnr;
use crate::off::{self, Off};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile, RightSidebarTab};
use leptos::prelude::*;
use oversample_core::bit_charts::{BitCharts, BitUse, BitView};
use oversample_core::data_report::{
    self, DataReport, DeviceClaim, Group, GroupKey, LevelStats, LowGainInput, ReportInput, Row,
    Scope, Tone, WholeLevels,
};
use oversample_core::device_hint::{self, ClaimSource};
use oversample_core::dsp::audiomoth::{self, AudioMothResult};
use oversample_core::dsp::effective_nyquist::{self, EffectiveNyquistResult};
use oversample_core::dsp::float_grid::{self, FloatGridResult};
use oversample_core::erased_sort::SortErased;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// The Data analysis tab. It runs the tests in `oversample-core` on the
/// current file and shows `data_report::build`'s rows: each answer first,
/// and under it how the test works, which samples it used and its numbers.
/// What `last_computed` is for the open recording. Tracks only
/// `off::sound_is_partial`.
fn computed_key(state: AppState) -> Option<(u64, u32, usize)> {
    let partial = crate::off::sound_is_partial(state);
    let idx = state.library.current_index().get_untracked()?;
    state.library.files().with_untracked(|files| {
        let audio = &files.get(idx)?.audio;
        let sound = std::sync::Arc::as_ptr(&audio.source) as *const () as usize;
        Some((
            files[idx].id,
            audio.sample_rate,
            if partial { 0 } else { sound },
        ))
    })
}

#[component]
pub(crate) fn AnalysisPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    // Async analysis results — None means "not yet computed" or "computing"
    let analysis: RwSignal<Option<BitAnalysis>> = RwSignal::new(None);
    let wsnr_result: RwSignal<Option<wsnr::WsnrResult>> = RwSignal::new(None);
    let lsb_result: RwSignal<Option<LsbAutocorrResult>> = RwSignal::new(None);
    let pipistrelle_result: RwSignal<Option<PipistrelleResult>> = RwSignal::new(None);
    let nyquist_result: RwSignal<Option<EffectiveNyquistResult>> = RwSignal::new(None);
    let audiomoth_result: RwSignal<Option<AudioMothResult>> = RwSignal::new(None);
    // One result per channel. Empty until computed, and for files that aren't 32-bit float.
    let float_grid_results: RwSignal<Vec<FloatGridResult>> = RwSignal::new(Vec::new());
    let levels: RwSignal<Option<LevelStats>> = RwSignal::new(None);
    // Which samples the results above were computed from.
    let scope: RwSignal<Option<Scope>> = RwSignal::new(None);
    // How the bit charts show samples below zero.
    let bit_view: RwSignal<BitView> = RwSignal::new(
        settings::get_raw(keys::BIT_CHARTS)
            .and_then(|key| BitView::from_key(&key))
            .unwrap_or_default(),
    );
    let is_computing = RwSignal::new(false);
    // The run that is going is "Analyse whole file".
    let full_running = RwSignal::new(false);
    // The file (by id) and the sample rate the results are for. The rate
    // changes when the user corrects the file's time expansion, and results
    // such as wSNR depend on it.
    // The last number is the address of the file's sound, which is replaced when
    // a recording is finished. It is 0 until then, while the sound is only a part
    // of the recording.
    let last_computed: RwSignal<Option<(u64, u32, usize)>> = RwSignal::new(None);
    let compute_gen = RwSignal::new(0u32);

    let clear_results = move || {
        analysis.set(None);
        wsnr_result.set(None);
        lsb_result.set(None);
        pipistrelle_result.set(None);
        nyquist_result.set(None);
        audiomoth_result.set(None);
        float_grid_results.set(Vec::new());
        levels.set(None);
        scope.set(None);
    };

    // Run every test on the first 30 s, or on the whole file.
    let run_analysis = move |full_file: bool| {
        let files = state.library.files().get_untracked();
        let idx = state.library.current_index().get_untracked();
        let file = idx.and_then(|i| files.get(i).cloned());
        let Some(file) = file else {
            return;
        };

        // A new file or rate: the old results are not for it. "Analyse
        // whole file" keeps the first 30 s results on screen until the whole
        // file's replace them, so the report does not empty and fill again.
        if !full_file {
            clear_results();
        }
        last_computed.set(untrack(|| computed_key(state)));
        compute_gen.update(|g| *g += 1);
        let generation = compute_gen.get_untracked();

        let sample_rate = file.audio.sample_rate;
        let bits_per_sample = file.audio.metadata.bits_per_sample;
        let is_float = file.audio.metadata.is_float;
        let total = file.audio.source.total_samples() as usize;
        // ZC files have no continuous waveform (the audio placeholder is
        // silent), so no test applies. The view shows ZC statistics instead.
        let Some(first_part) = planned_scope(&file) else {
            is_computing.set(false);
            full_running.set(false);
            return;
        };
        is_computing.set(true);
        full_running.set(full_file);

        let len = if full_file { total } else { first_part.samples };

        // Channel 1 on its own, not a mix. Averaging two channels makes
        // sample values that neither channel holds, which changes every
        // bit-level result.
        let channels = file.audio.channels;
        let view = if channels > 1 {
            ChannelView::Channel(0)
        } else {
            ChannelView::MonoMix
        };
        let scope_of = move |samples: usize| Scope {
            analysed_secs: samples as f64 / sample_rate as f64,
            total_secs: total as f64 / sample_rate as f64,
            samples,
            channels,
        };
        if !full_file {
            scope.set(Some(first_part));
        }
        // The float step test is run on each channel.
        let float_grid = is_float && bits_per_sample == 32;
        let views: Vec<ChannelView> = if float_grid && channels > 1 {
            (0..channels).map(ChannelView::Channel).collect()
        } else {
            vec![view]
        };
        // The whole-file reading's figures for channel 1, when it has
        // finished and the whole file is analysed.
        let whole = (len == total)
            .then(|| untrack(|| crate::level_pass::levels(file.id, sample_rate)))
            .flatten()
            .filter(|l| l.whole_file())
            .and_then(|l| l.channels.first().cloned());
        let source = file.audio.source.clone();

        spawn_local(async move {
            // Between tests: let the browser draw, and stop if another run
            // has started or the panel is gone.
            let live = move || compute_gen.try_get_untracked() == Some(generation);
            // A streamed file's samples are loaded a piece at a time. If a
            // piece can't be loaded, the tests use the part before it.
            let Some(mut read) = crate::audio::piece_read::read_views_in_pieces(
                source.as_ref(),
                &views,
                0,
                len,
                live,
            )
            .await
            else {
                return;
            };
            let other_channels = read.split_off(1);
            let samples: Arc<Vec<f32>> = Arc::new(read.pop().unwrap_or_default());
            let duration_secs = samples.len() as f64 / sample_rate as f64;
            let analysed = scope_of(samples.len());
            let level_stats = match whole {
                Some(whole) if samples.len() == len => Some(whole),
                _ => LevelStats::measure(&samples),
            };
            let float_grid_channels: Vec<&[f32]> = if float_grid {
                std::iter::once(samples.as_slice())
                    .chain(other_channels.iter().map(Vec::as_slice))
                    .collect()
            } else {
                Vec::new()
            };

            // Each test, after letting the browser draw. Stops if another
            // run has started or the panel is gone.
            macro_rules! step {
                ($value:expr) => {{
                    yield_to_browser().await;
                    if !live() {
                        return;
                    }
                    let value = $value;
                    if !live() {
                        return;
                    }
                    value
                }};
            }
            let bit = step!(bit_analysis::analyze_bits(
                &samples,
                bits_per_sample,
                is_float,
                duration_secs
            ));
            let wsnr = step!(wsnr::analyze_wsnr(&samples, sample_rate));
            let lsb = step!(lsb_autocorr::analyze_lsb_autocorr(
                &samples,
                bits_per_sample,
                is_float
            ));
            let pip = step!(pipistrelle::detect(
                &samples,
                sample_rate,
                bits_per_sample,
                is_float
            ));
            let nyq = step!(effective_nyquist::detect(
                &samples,
                sample_rate,
                bits_per_sample,
                is_float
            ));
            let lsb_is_zero_padded = matches!(lsb.verdict, LsbVerdict::ZeroPaddedNBit { .. });
            let am = step!(audiomoth::detect(
                &samples,
                sample_rate,
                bits_per_sample,
                is_float,
                lsb_is_zero_padded,
            ));
            let mut grid_results = Vec::with_capacity(float_grid_channels.len());
            for channel_samples in &float_grid_channels {
                grid_results.push(step!(float_grid::detect(
                    channel_samples,
                    bits_per_sample,
                    is_float,
                )));
            }

            // Every result at once, so each group appears once, in its
            // place. The Recorder group at the top uses every test, and
            // other groups appear between groups already shown when their
            // test ends, so results shown as each test ended moved the
            // groups under them several times in the first seconds.
            scope.set(Some(analysed));
            levels.set(level_stats);
            analysis.set(Some(bit));
            wsnr_result.set(Some(wsnr));
            lsb_result.set(Some(lsb));
            pipistrelle_result.set(Some(pip));
            nyquist_result.set(Some(nyq));
            audiomoth_result.set(Some(am));
            float_grid_results.set(grid_results);
            is_computing.set(false);
            full_running.set(false);
        });
    };

    // Only compute expensive analysis when the Analysis tab is active
    Effect::new(move || {
        let tab = state.panels.right_tab().get();
        state.library.files().track(); // subscribe without cloning the Vec
        state.library.current_index().track();

        if tab != RightSidebarTab::Analysis {
            return;
        }

        // Already computed for this file at this rate
        let key = computed_key(state);
        if key.is_some() && key == last_computed.get_untracked() {
            return;
        }
        if key.is_none() {
            clear_results();
            last_computed.set(None);
            is_computing.set(false);
            full_running.set(false);
            return;
        }
        run_analysis(false);
        // Measured from when the file opened; this starts it again if the
        // sample rate has changed since.
        if let Some((id, ..)) = key {
            crate::level_pass::ensure(state, id);
        }
    });

    // The Low-gain ADC rows read the whole file. Start that scan once the
    // other tests have finished, and again if it stopped part-way.
    Effect::new(move || {
        if is_computing.get() || scope.get().is_none() || crate::off::sound_is_partial(state) {
            return;
        }
        let Some(key) = last_computed.get() else {
            return;
        };
        if crate::low_gain_scan::status(key.0, key.1) == crate::low_gain_scan::Status::NotStarted {
            untrack(|| crate::low_gain_scan::ensure(state, key.0));
        }
    });

    let current_file = move || {
        let idx = state.library.current_index().get();
        state
            .library
            .files()
            .with(|files| idx.and_then(|i| files.get(i).cloned()))
    };

    // The report for the results so far. Rows appear as each test finishes.
    let report = Memo::new(move |_| -> Option<DataReport> {
        let file = current_file()?;
        let scope = scope.get()?;
        let bit = analysis.get();
        let lsb = lsb_result.get();
        let pip = pipistrelle_result.get();
        let am = audiomoth_result.get();
        let nyq = nyquist_result.get();
        let grid = float_grid_results.get();
        let low_gain = crate::low_gain_scan::status(file.id, file.audio.sample_rate);
        let wsnr = wsnr_result.get();
        let levels = levels.get();
        // The tests use channel 1 (or the mono mix of a mono file); so does
        // the Level group's whole-file reading. `channels[0]` is that one.
        let whole = crate::level_pass::levels(file.id, file.audio.sample_rate);
        let whole_levels = match whole.as_deref() {
            Some(w) if w.whole_file() => match w.channels.first() {
                Some(lv) => WholeLevels::Done(lv),
                None => WholeLevels::None,
            },
            Some(w) if !w.done => WholeLevels::Reading {
                levels: w.channels.first(),
                secs: w.frames_read as f64 / file.audio.sample_rate as f64,
            },
            Some(_) => WholeLevels::Stopped,
            None => WholeLevels::Reading {
                levels: None,
                secs: 0.0,
            },
        };
        Some(data_report::build(&ReportInput {
            sample_rate: file.audio.sample_rate,
            bits_per_sample: file.audio.metadata.bits_per_sample,
            is_float: file.audio.metadata.is_float,
            format: file.audio.metadata.format,
            scope,
            claim: device_claim(&file),
            levels: levels.as_ref(),
            bit: bit.as_ref(),
            lsb: lsb.as_ref(),
            pip: pip.as_ref(),
            am: am.as_ref(),
            nyq: nyq.as_ref(),
            float_grid: &grid,
            low_gain: match &low_gain {
                crate::low_gain_scan::Status::Measuring => LowGainInput::Measuring,
                crate::low_gain_scan::Status::Checking(percent) => LowGainInput::Checking(*percent),
                crate::low_gain_scan::Status::Done(channels) => LowGainInput::Done(channels),
                // The Effect above starts the scan once the tests finish,
                // and again if it stopped, so the Bit depth note can say
                // that the whole file will be checked as soon as the float
                // step results arrive, which changes the group's rows
                // anyway. Without this, the note would appear later, when
                // the tests end, and move Bit depth's rows down a line.
                crate::low_gain_scan::Status::NotStarted
                    if crate::low_gain_scan::applies(&file) =>
                {
                    LowGainInput::Measuring
                }
                crate::low_gain_scan::Status::NotStarted => LowGainInput::None,
            },
            whole_levels,
            wsnr: wsnr.as_ref(),
            // Other sites' "Quality" (iNaturalist's "Research grade") rates
            // the identification, not the sound, so only Xeno-canto's is used.
            xc_rating: file.site_metadata.as_ref().and_then(|m| m.xc_rating()),
            bit_view: bit_view.get(),
        }))
    });

    let copy_report = move |_: web_sys::MouseEvent| {
        let Some(file) = current_file() else { return };
        let text = match zc_report_text(&file) {
            Some(zc) => zc,
            None => {
                let mut text = file_text(&file);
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
                    return view! { <div class="sidebar-panel-empty">"No file selected"</div> }.into_any();
                };
                let copy = view! {
                    <button class="copy-report-btn" on:click=copy_report
                        title="Copy every result, with its numbers, as text">"Copy report"</button>
                };
                if f.audio.metadata.zc_data.is_some() {
                    return view! {
                        <div class="da-scope"><span></span>{copy}</div>
                        {render_zc_file_info(&f)}
                    }.into_any();
                }
                // The line and the buttons under it keep their size in
                // every state, so nothing under them moves: the line is the
                // part the results shown are from (or will be, before the
                // first results), and "Running the tests…" is under the
                // report, where the results appear.
                let first_part = planned_scope(&f);
                let scope_text = scope.get().or(first_part).map(|s| s.line()).unwrap_or_default();
                let whole_analysed = scope.get().is_some_and(|s| s.whole_file());
                let computing = is_computing.get();
                // Shown while only part of a longer file is analysed, after
                // Copy report so that removing it once the whole file is
                // analysed moves nothing. Disabled while tests run rather
                // than added when they end, so nothing under it moves.
                let full_btn = first_part
                    .filter(|s| !s.whole_file() && !whole_analysed)
                    .map(|_| {
                        let running_full = full_running.get();
                        // Both labels fill the same cell, so the button is
                        // as wide as the longer one whichever is shown.
                        let (idle, busy) = if running_full {
                            ("da-btn-label da-btn-label-off", "da-btn-label")
                        } else {
                            ("da-btn-label", "da-btn-label da-btn-label-off")
                        };
                        view! {
                            <button class="analysis-full-btn" on:click=move |_| run_analysis(true)
                                disabled=computing
                                title=computing.then_some("Running the tests\u{2026}")>
                                <span class=idle>"Analyse whole file"</span>
                                <span class=busy>"Analysing\u{2026}"</span>
                            </button>
                        }
                    });
                let sum = FileSummary::of(&f);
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
                    <div class="da-scope">
                        <div class="da-scope-text">{scope_text}</div>
                        <div class="da-scope-buttons">{copy}{full_btn}</div>
                    </div>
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
            {move || {
                let Some(r) = report.get() else { return ().into_any() };
                r.groups
                    .iter()
                    .map(|g| group_view(state, g, r.bit_charts.as_ref(), bit_view))
                    .collect_view()
                    .into_any()
            }}
            // Under the last group, where the results will appear. The
            // "Analyse whole file" button says when that run is going.
            {move || (is_computing.get() && !full_running.get()).then(|| view! {
                <div class="da-status">"Running the tests\u{2026}"</div>
            })}
        </div>
    }
}

/// The part of the file the tests read at first: the first 30 s, or the
/// whole file when it is shorter. `None` for a file with no samples to test
/// (an empty file, or a zero-crossing file).
fn planned_scope(file: &LoadedFile) -> Option<Scope> {
    let total = file.audio.source.total_samples() as usize;
    if total == 0 || file.audio.metadata.zc_data.is_some() {
        return None;
    }
    let sample_rate = file.audio.sample_rate as f64;
    let samples = total.min((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate) as usize);
    Some(Scope {
        analysed_secs: samples as f64 / sample_rate,
        total_secs: total as f64 / sample_rate,
        samples,
        channels: file.audio.channels,
    })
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
) -> impl IntoView {
    let rows: Vec<_> = group
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| row_view(row, i == 0 && group.key == GroupKey::Bits))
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
fn row_view(row: &Row, headline: bool) -> AnyView {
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
    view! {
        <details class=class>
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

fn file_text(f: &LoadedFile) -> String {
    let sum = FileSummary::of(f);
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
    fn of(f: &crate::state::LoadedFile) -> Self {
        let sr = f.audio.sample_rate;
        Self {
            sample_rate: if sr % 1000 == 0 {
                format!("{} kHz", sr / 1000)
            } else {
                format!("{:.1} kHz", sr as f64 / 1000.0)
            },
            channels: match f.audio.channels {
                1 => "Mono".to_string(),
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

/// Yield once to the browser event loop via a zero-duration setTimeout.
async fn yield_to_browser() {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        let win = web_sys::window().unwrap();
        let cb = Closure::once_into_js(move || {
            let _ = resolve.call0(&JsValue::NULL);
        });
        let _ = win.set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), 0);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}
