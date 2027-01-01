//! Read-only state snapshot exposed on `window.__oversample_test()` for end-to-
//! end (Playwright) assertions. Installed once at startup.
//!
//! This is intentionally always-on (the e2e harness runs the `--release`
//! build), but it is harmless in production: it only *reads* signals via
//! `get_untracked` and returns a plain JS object — there are no setters and no
//! reactive subscriptions, so it can't affect app behavior.
//!
//! `install` also installs `window.__oversample_classifier`
//! (`crate::classifier::test_hook`), which is not read-only: it can start model
//! downloads and runs through the classifier API. And it installs
//! `window.__oversample_read_rms` ([`install_read_rms`]), which reads the
//! current file's samples. It changes no state the app shows, but reading a
//! streamed file loads the chunks it reads into that file's chunk cache, as
//! playback would. And it installs `window.__oversample_fake_wide_mic`
//! ([`install_fake_wide_mic`]), which makes the mic menu show its Channels row
//! as for a USB device with more than 2 channels. That one does change mic
//! state; nothing in the app calls it. And it installs
//! `window.__oversample_stream_gain` ([`install_stream_gain`]), which reads
//! the playing stream's gain node. And it installs
//! `window.__oversample_setting_table` ([`install_setting_table`]), which runs
//! the checks of `crate::setting_table`: they write every setting in the
//! table and put the values back, so they change what the app shows and
//! plays while they run. Nothing in the app calls it. And it installs
//! `window.__oversample_scenes` ([`install_scenes`]), which returns every
//! setting as text and can set them all. And it installs
//! `window.__oversample_results` ([`results`]), which gives what was measured
//! over the whole open file.

mod results;

use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

fn set(obj: &js_sys::Object, key: &str, val: JsValue) {
    let _ = js_sys::Reflect::set(obj, &JsValue::from_str(key), &val);
}

fn opt_f64(v: Option<f64>) -> JsValue {
    match v {
        Some(x) => JsValue::from_f64(x),
        None => JsValue::NULL,
    }
}

/// Install `window.__oversample_test`, a zero-arg function returning a snapshot
/// of view, current-file and live-capture state used by the e2e specs.
pub fn install(state: AppState) {
    crate::classifier::test_hook::install(state);
    let Some(window) = web_sys::window() else {
        return;
    };
    install_read_rms(state, &window);
    install_fake_wide_mic(state, &window);
    install_stream_gain(&window);
    install_streaming_hooks(state, &window);
    install_setting_table(state, &window);
    install_scenes(state, &window);
    results::install(state, &window);

    let cb = Closure::wrap(Box::new(move || -> JsValue {
        use crate::canvas::live_waterfall as wf;
        let o = js_sys::Object::new();
        {
            // The part the open sidebar tab shows, and the pieces kept.
            let part = crate::region::step::part_now(state);
            let kind = part.as_ref().map(|p| format!("{:?}", p.kind));
            set(&o, "partKind", kind.map_or(JsValue::NULL, JsValue::from));
            set(&o, "partStart", opt_f64(part.as_ref().map(|p| p.secs().0)));
            set(&o, "partEnd", opt_f64(part.as_ref().map(|p| p.secs().1)));
            let work = format!("{:?}", state.region.work().get_untracked());
            set(&o, "partWork", JsValue::from(work));
            set(
                &o,
                "measureBytes",
                JsValue::from_f64(crate::measure::size() as f64),
            );
        }
        // View
        set(
            &o,
            "scrollOffset",
            JsValue::from_f64(state.view.scroll_offset().get_untracked()),
        );
        set(
            &o,
            "zoom",
            JsValue::from_f64(state.view.zoom_level().get_untracked()),
        );
        set(
            &o,
            "minFreq",
            opt_f64(state.view.min_display_freq().get_untracked()),
        );
        set(
            &o,
            "maxFreq",
            opt_f64(state.view.max_display_freq().get_untracked()),
        );
        // The Back/Forward history of view positions, and the marks.
        set(
            &o,
            "navIndex",
            JsValue::from_f64(state.viewmode.nav_index().get_untracked() as f64),
        );
        set(
            &o,
            "navLength",
            JsValue::from_f64(state.viewmode.nav_history().get_untracked().len() as f64),
        );
        let bookmarks = js_sys::Array::new();
        for bm in state.viewmode.bookmarks().get_untracked() {
            bookmarks.push(&JsValue::from_f64(bm.time));
        }
        set(&o, "bookmarks", bookmarks.into());
        // The open file, its per-file settings, and playback.
        let files = state.library.files().get_untracked();
        let name_of = |id: Option<u64>| {
            id.and_then(|id| files.iter().find(|f| f.id == id))
                .map_or(JsValue::NULL, |f| JsValue::from_str(&f.name))
        };
        // Every file in the list, with those that Undo can still bring back.
        let list = js_sys::Array::new();
        for f in &files {
            let file = js_sys::Object::new();
            set(&file, "id", JsValue::from_f64(f.id as f64));
            set(&file, "name", JsValue::from_str(&f.name));
            set(&file, "closing", JsValue::from_bool(f.closing.is_some()));
            list.push(&file);
        }
        set(&o, "files", list.into());
        let current = state
            .library
            .current_index()
            .get_untracked()
            .and_then(|i| files.get(i));
        set(&o, "currentFile", name_of(current.map(|f| f.id)));
        set(&o, "currentFileId", opt_f64(current.map(|f| f.id as f64)));
        set(
            &o,
            "gainDb",
            JsValue::from_f64(state.gain.db().get_untracked()),
        );
        set(
            &o,
            "gainMode",
            JsValue::from_str(&format!("{:?}", state.gain.mode().get_untracked())),
        );
        set(
            &o,
            "notchEnabled",
            JsValue::from_bool(state.notch.enabled().get_untracked()),
        );
        set(
            &o,
            "noiseReduceEnabled",
            JsValue::from_bool(state.noise_reduce.enabled().get_untracked()),
        );
        // The typical calls over the spectrogram, that of the open call first.
        let typical = js_sys::Array::new();
        if let Some(shown) = state.call_figures.shown().get_untracked() {
            let open = shown.typical.iter().map(|t| (shown.call.start_s, t));
            let beside = shown.beside.iter().map(|b| (b.call.start_s, &b.typical));
            for (start_s, t) in open.chain(beside) {
                let call = js_sys::Object::new();
                set(&call, "name", JsValue::from_str(&t.name));
                set(&call, "start", JsValue::from_f64(start_s));
                typical.push(&call);
            }
        }
        set(&o, "typicalCalls", typical.into());
        let focus = state
            .viewmode
            .focus_stack()
            .with_untracked(|s| s.user_range());
        set(&o, "focusRange", JsValue::from_str(&format!("{focus:?}")));
        // Playback mode and HET settings. HFR on/off and its band are
        // `hfrOn`, `hfrBandLo` and `hfrBandHi`, further down.
        set(
            &o,
            "playbackMode",
            JsValue::from_str(&format!("{:?}", state.playback.mode().get_untracked())),
        );
        set(
            &o,
            "hetFreq",
            JsValue::from_f64(state.transform.het_frequency().get_untracked()),
        );
        set(
            &o,
            "hetCutoff",
            JsValue::from_f64(state.transform.het_cutoff().get_untracked()),
        );
        set(
            &o,
            "hetComb",
            JsValue::from_bool(state.transform.het_ssb_comb().get_untracked()),
        );
        let tuning = state.transform.het_comb().get_untracked();
        for (name, hz) in [
            ("combWidth", tuning.width_hz),
            ("combEdge", tuning.edge_hz),
            ("combHeardLo", tuning.heard_lo_hz),
            ("combStep", tuning.step_hz),
            ("psOffset", state.transform.ps_offset_hz().get_untracked()),
        ] {
            set(&o, name, JsValue::from_f64(hz));
        }
        // The factors added to the mode, as stored (see factor.rs).
        let after = state
            .transform
            .after()
            .get_untracked()
            .of(state.playback.mode().get_untracked());
        set(&o, "afterPitch", JsValue::from_f64(after.pitch.signed()));
        set(&o, "afterTe", JsValue::from_f64(after.te));
        // The current file: its rate and duration, the top of its
        // spectrogram's frequency axis, whether its overview image is built,
        // and what is drawn on it.
        let current = state.library.current_index().get_untracked().and_then(|i| {
            state.library.files().with_untracked(|files| {
                files.get(i).map(|f| {
                    (
                        f.id,
                        f.audio.sample_rate,
                        f.audio.duration_secs,
                        f.spectrogram.max_freq,
                        f.audio.channels,
                        f.overview_image.is_some(),
                        f.spectrogram.time_resolution,
                    )
                })
            })
        });
        if let Some((id, rate, duration, max_freq, channels, overview_ready, time_res)) = current {
            set(&o, "channels", JsValue::from_f64(f64::from(channels)));
            set(&o, "sampleRate", JsValue::from_f64(f64::from(rate)));
            set(&o, "duration", JsValue::from_f64(duration));
            // Seconds across the main view, which starts at `scrollOffset`.
            let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
            let zoom = state.view.zoom_level().get_untracked();
            set(
                &o,
                "visibleTime",
                JsValue::from_f64(crate::viewport::visible_time(canvas_w, zoom, time_res)),
            );
            // Tiles of the source layers in view, and those with pictures.
            let (tiles, drawn) = crate::source_layers::tiles_in_view(state);
            set(&o, "layerTiles", JsValue::from_f64(f64::from(tiles)));
            set(&o, "layerTilesDrawn", JsValue::from_f64(f64::from(drawn)));
            let (run, network) = crate::source_layers::fast::run_ms();
            set(&o, "layerRunMs", JsValue::from_f64(run));
            set(&o, "layerNetworkMs", JsValue::from_f64(network));
            set(&o, "fileMaxFreq", JsValue::from_f64(max_freq));
            // Seconds per spectrogram column: px per second is zoom / timeRes.
            set(&o, "timeRes", JsValue::from_f64(time_res));
            set(&o, "overviewReady", JsValue::from_bool(overview_ready));
            // The current file's saved peaks (mono mix, dBFS): the first 30 s
            // and the whole file. null until measured.
            let (peak, full_peak) = state.library.files().with_untracked(|files| {
                files
                    .iter()
                    .find(|f| f.id == id)
                    .map(|f| (f.cached_peak_db, f.cached_full_peak_db))
                    .unwrap_or_default()
            });
            let db = |v: Option<f64>| v.map(JsValue::from_f64).unwrap_or(JsValue::NULL);
            set(&o, "peakDb", db(peak));
            set(&o, "fullPeakDb", db(full_peak));
            let lo = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
            let hi = state
                .view
                .max_display_freq()
                .get_untracked()
                .unwrap_or(max_freq);
            set(&o, "displayFreqLo", JsValue::from_f64(lo));
            set(&o, "displayFreqHi", JsValue::from_f64(hi));
            let anns = js_sys::Array::new();
            state.annotations.store().with_untracked(|store| {
                for a in store
                    .get(id)
                    .map(|s| s.annotations.as_slice())
                    .unwrap_or(&[])
                {
                    if let crate::annotations::AnnotationKind::Region(r) = &a.kind {
                        let ao = js_sys::Object::new();
                        set(&ao, "timeStart", JsValue::from_f64(r.time_start));
                        set(&ao, "timeEnd", JsValue::from_f64(r.time_end));
                        set(&ao, "freqLow", opt_f64(r.freq_low));
                        set(&ao, "freqHigh", opt_f64(r.freq_high));
                        anns.push(&ao);
                    }
                }
            });
            set(&o, "regions", anns.into());
        }
        let selection = state.interaction.selection().get_untracked();
        set(
            &o,
            "selection",
            match selection {
                Some(sel) => {
                    let so = js_sys::Object::new();
                    set(&so, "timeStart", JsValue::from_f64(sel.time_start));
                    set(&so, "timeEnd", JsValue::from_f64(sel.time_end));
                    set(&so, "freqLow", opt_f64(sel.freq_low));
                    set(&so, "freqHigh", opt_f64(sel.freq_high));
                    so.into()
                }
                None => JsValue::NULL,
            },
        );
        set(
            &o,
            "isPlaying",
            JsValue::from_bool(state.playback.is_playing().get_untracked()),
        );
        set(
            &o,
            "playheadTime",
            JsValue::from_f64(state.playback.playhead_time().get_untracked()),
        );
        // Paused, and the time that "Last play start" goes to.
        set(
            &o,
            "paused",
            JsValue::from_bool(
                state
                    .playback
                    .held()
                    .with_untracked(|h| h.as_ref().is_some_and(|h| h.paused)),
            ),
        );
        set(
            &o,
            "lastPlayStart",
            opt_f64(state.playback.last_start().get_untracked()),
        );
        // The file the newest audio stream reads from.
        set(
            &o,
            "streamFile",
            name_of(crate::audio::playback::stream_file_id()),
        );
        // What the newest audio stream plays: its range, mode and main setting.
        set(
            &o,
            "lastStream",
            match crate::audio::playback::stream_info() {
                Some(info) => {
                    let so = js_sys::Object::new();
                    set(&so, "startSecs", JsValue::from_f64(info.start_secs));
                    set(&so, "endSecs", JsValue::from_f64(info.end_secs));
                    set(&so, "mode", JsValue::from_str(&format!("{:?}", info.mode)));
                    set(&so, "hetFreq", JsValue::from_f64(info.het_freq));
                    set(&so, "teFactor", JsValue::from_f64(info.te_factor));
                    set(&so, "psFactor", JsValue::from_f64(info.ps_factor));
                    set(&so, "zcFactor", JsValue::from_f64(info.zc_factor));
                    set(&so, "bandLow", opt_f64(info.band.map(|b| b.0)));
                    set(&so, "bandHigh", opt_f64(info.band.map(|b| b.1)));
                    so.into()
                }
                None => JsValue::NULL,
            },
        );
        // What the Find recordings dialog's last downloaded preview played, and the
        // state of the audio context it plays through.
        set(
            &o,
            "findPreview",
            match crate::components::find_recordings::last_preview_played() {
                Some(info) => {
                    let so = js_sys::Object::new();
                    set(&so, "mode", JsValue::from_str(info.mode));
                    set(&so, "factor", JsValue::from_f64(info.factor));
                    set(&so, "startSecs", JsValue::from_f64(info.start_secs));
                    set(
                        &so,
                        "ctxState",
                        crate::audio::streaming_playback::context_state()
                            .map_or(JsValue::NULL, |s| JsValue::from_str(&s)),
                    );
                    so.into()
                }
                None => JsValue::NULL,
            },
        );
        // The open timeline: the files its clips show for the chosen channel,
        // the takes left empty because that channel's file is not loaded, and
        // the files the newest timeline audio stream reads from.
        let names = |ids: &mut dyn Iterator<Item = u64>| -> JsValue {
            let arr = js_sys::Array::new();
            for id in ids {
                arr.push(&name_of(Some(id)));
            }
            arr.into()
        };
        if let Some(tl) = state.timeline.active().get_untracked() {
            set(
                &o,
                "timelineFiles",
                names(
                    &mut tl
                        .segments
                        .iter()
                        .filter_map(|s| files.get(s.file_index).map(|f| f.id)),
                ),
            );
            let missing = js_sys::Array::new();
            for m in &tl.missing {
                missing.push(&JsValue::from_str(&m.take));
            }
            set(&o, "timelineMissing", missing.into());
            // Where each clip starts, and how long the timeline is, in seconds.
            let starts = js_sys::Array::new();
            for seg in &tl.segments {
                starts.push(&JsValue::from_f64(seg.timeline_offset_secs));
            }
            set(&o, "timelineStarts", starts.into());
            // The row each clip is on, and the one row that plays alone.
            let rows = js_sys::Array::new();
            for seg in &tl.segments {
                rows.push(&JsValue::from_f64(seg.row as f64));
            }
            set(&o, "timelineRows", rows.into());
            set(
                &o,
                "timelineOnlyRow",
                state
                    .timeline
                    .only_row()
                    .get_untracked()
                    .map_or(JsValue::NULL, |r| JsValue::from_f64(r as f64)),
            );
            set(
                &o,
                "timelineDuration",
                JsValue::from_f64(tl.total_duration_secs),
            );
            // Seconds across the main view and the frequencies it shows,
            // from the clip with the highest sample rate, as on one file.
            if let Some(primary) = tl.primary_segment().and_then(|s| files.get(s.file_index)) {
                let canvas_w = state.viewmode.spectrogram_canvas_width().get_untracked();
                let zoom = state.view.zoom_level().get_untracked();
                set(
                    &o,
                    "visibleTime",
                    JsValue::from_f64(crate::viewport::visible_time(
                        canvas_w,
                        zoom,
                        primary.spectrogram.time_resolution,
                    )),
                );
                let max_freq = primary.spectrogram.max_freq;
                let lo = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
                let hi = state
                    .view
                    .max_display_freq()
                    .get_untracked()
                    .unwrap_or(max_freq)
                    .min(max_freq);
                set(&o, "displayFreqLo", JsValue::from_f64(lo));
                set(&o, "displayFreqHi", JsValue::from_f64(hi));
            }
        }
        set(
            &o,
            "timelineStreamFiles",
            names(&mut crate::audio::playback::stream_timeline_file_ids().into_iter()),
        );
        // The HFR band in force (0 to 0 when HFR is off).
        set(
            &o,
            "hfrBandLo",
            JsValue::from_f64(state.filter.band_ff_freq_lo().get_untracked()),
        );
        set(
            &o,
            "hfrBandHi",
            JsValue::from_f64(state.filter.band_ff_freq_hi().get_untracked()),
        );
        // The peak that band was set around, or null.
        set(
            &o,
            "hfrBandMark",
            state
                .filter
                .band_ff_mark()
                .get_untracked()
                .map_or(JsValue::NULL, JsValue::from_f64),
        );
        // The PASS (bandpass) band, whether HFR is on, and whether the
        // "Playing 1:1" card above Play is showing.
        set(
            &o,
            "passBandLo",
            JsValue::from_f64(state.filter.freq_low().get_untracked()),
        );
        set(
            &o,
            "passBandHi",
            JsValue::from_f64(state.filter.freq_high().get_untracked()),
        );
        set(
            &o,
            "hfrOn",
            JsValue::from_bool(state.viewmode.hfr_enabled().get_untracked()),
        );
        set(
            &o,
            "hfrNudge",
            JsValue::from_bool(state.dialogs.hfr_nudge().get_untracked()),
        );
        set(
            &o,
            "gainNudge",
            JsValue::from_bool(state.dialogs.gain_nudge().get_untracked()),
        );
        // Peak level (dBFS) of the start of the current stream with gain off;
        // null until measured or when silent.
        set(
            &o,
            "outputPeakDb",
            crate::audio::streaming_playback::last_output_level()
                .and_then(|r| r.peak_db)
                .map_or(JsValue::NULL, JsValue::from_f64),
        );
        // The newest stream: its number, its Auto gain (what its chunks were
        // made with, the change since, and the master gain node's value now;
        // null without Peak gain), and how far ahead of the audio clock it
        // kept (`minLeadSecs` null until a chunk after the first ones).
        set(
            &o,
            "streamGeneration",
            JsValue::from_f64(f64::from(
                crate::audio::streaming_playback::stream_generation(),
            )),
        );
        set(
            &o,
            "streamAutoGain",
            match crate::audio::streaming_playback::stream_auto_gain() {
                Some((base_db, trim_db, value)) => {
                    let so = js_sys::Object::new();
                    set(&so, "baseDb", JsValue::from_f64(base_db));
                    set(&so, "trimDb", JsValue::from_f64(trim_db));
                    set(&so, "value", JsValue::from_f64(f64::from(value)));
                    so.into()
                }
                None => JsValue::NULL,
            },
        );
        let health = crate::audio::streaming_playback::stream_health();
        let ho = js_sys::Object::new();
        set(&ho, "chunks", JsValue::from_f64(f64::from(health.chunks)));
        set(
            &ho,
            "minLeadSecs",
            if health.min_lead_secs.is_finite() {
                JsValue::from_f64(health.min_lead_secs)
            } else {
                JsValue::NULL
            },
        );
        set(
            &ho,
            "lateChunks",
            JsValue::from_f64(f64::from(health.late_chunks)),
        );
        set(&o, "streamHealth", ho.into());
        set(
            &o,
            "isBuffering",
            JsValue::from_bool(state.playback.is_buffering().get_untracked()),
        );
        // The current file's whole-file reading (`level_pass`): null before it
        // starts.
        let current = state.library.current_index().get_untracked().and_then(|i| {
            state.library.files().with_untracked(|files| {
                let audio = |f: &crate::state::LoadedFile| (f.audio.sample_rate, f.audio.source.clone());
                files.get(i).map(|f| (i, f.id, audio(f)))
            })
        });
        let current_key = current.as_ref().map(|(i, id, (rate, _))| (*i, *id, *rate));
        let levels = current.and_then(|(_, id, (rate, source))| {
            crate::level_pass::levels(id, rate, &source)
        });
        set(
            &o,
            "levelPass",
            match levels {
                Some(l) => {
                    let lo = js_sys::Object::new();
                    set(&lo, "framesRead", JsValue::from_f64(l.frames_read as f64));
                    set(&lo, "total", JsValue::from_f64(l.total as f64));
                    set(&lo, "done", JsValue::from_bool(l.done));
                    set(&lo, "wholeFile", JsValue::from_bool(l.whole_file()));
                    set(&lo, "ultrasound", JsValue::from_bool(l.ultrasound));
                    set(&lo, "elapsedMs", JsValue::from_f64(l.elapsed_ms));
                    let ch = js_sys::Array::new();
                    for c in &l.channels {
                        let co = js_sys::Object::new();
                        set(&co, "peak", JsValue::from_f64(f64::from(c.raw_peak())));
                        set(&co, "rms", JsValue::from_f64(c.rms));
                        ch.push(&co);
                    }
                    set(&lo, "channels", ch.into());
                    lo.into()
                }
                None => JsValue::NULL,
            },
        );
        // The selection's peak (mono mix, dBFS) as the "Sel" peak source
        // measured it: null until measured, `{ db: null }` when silent or
        // not measurable.
        set(
            &o,
            "selectionPeak",
            match (current_key, state.interaction.selection().get_untracked()) {
                (Some((idx, id, rate)), Some(sel)) => {
                    let view = state.viewmode.channel_view().get_untracked();
                    let view = state.library.files().with_untracked(|files| {
                        files
                            .get(idx)
                            .map_or(view, |f| f.audio.source.measured_view(view))
                    });
                    let key = (
                        id,
                        (sel.time_start * rate as f64) as u64,
                        (sel.time_end * rate as f64) as u64,
                        view,
                    );
                    match state
                        .gain
                        .selection_peak_cache()
                        .with_untracked(|c| c.get(&key).copied())
                    {
                        Some(db) => {
                            let so = js_sys::Object::new();
                            set(&so, "db", opt_f64(db));
                            so.into()
                        }
                        None => JsValue::NULL,
                    }
                }
                _ => JsValue::NULL,
            },
        );
        // Chunks decoded by streamed MP3, Ogg and FLAC files, and chunks
        // read by streamed WAV files, since the page loaded.
        set(
            &o,
            "streamChunkDecodes",
            JsValue::from_f64(crate::audio::streaming_chunks::chunk_decode_count() as f64),
        );
        // The unfinished Spectrogram overview of a streamed file as last
        // drawn: `{ fileId, read }`, `read` the part of its width (0 to 1)
        // drawn from the part of the file read so far; null before one is
        // drawn.
        set(
            &o,
            "overviewSpectRead",
            match crate::components::overview::drawn_spectrogram_read() {
                Some((id, read)) => {
                    let so = js_sys::Object::new();
                    set(&so, "fileId", JsValue::from_f64(id as f64));
                    set(&so, "read", JsValue::from_f64(read));
                    so.into()
                }
                None => JsValue::NULL,
            },
        );
        // The waveform overview as last drawn: `{ fileId, draws, columns }`,
        // with the number of times it has been drawn and one `[min, max]`
        // (without gain) per pixel column, `null` for a column drawn as not
        // read.
        set(
            &o,
            "overviewWave",
            match crate::components::overview::drawn_wave() {
                Some((id, columns, draws)) => {
                    let wo = js_sys::Object::new();
                    set(&wo, "fileId", JsValue::from_f64(id as f64));
                    set(&wo, "draws", JsValue::from_f64(draws as f64));
                    let arr = js_sys::Array::new();
                    for col in columns {
                        arr.push(&match col {
                            Some((lo, hi)) => js_sys::Array::of2(
                                &JsValue::from_f64(lo as f64),
                                &JsValue::from_f64(hi as f64),
                            )
                            .into(),
                            None => JsValue::NULL,
                        });
                    }
                    set(&wo, "columns", arr.into());
                    wo.into()
                }
                None => JsValue::NULL,
            },
        );
        // The waveform of a streamed file, or of any file after XForm, as last
        // drawn in the Wave view or below the spectrogram: `{ fileId, mode,
        // draws, firstTime, secsPerPx, bands, standIn }`. With `standIn` it is
        // the wave of the settings before. `mode` is "wave", "split"
        // (below, inside, above the band, then the whole wave), "lanes",
        // "left-right" or "zc"; `bands` holds per band one `[min, max]`
        // (without gain; for "zc" the rate in Hz twice) per pixel column
        // from `firstTime` s, `secsPerPx` apart, `null` where not read.
        set(
            &o,
            "waveView",
            crate::canvas::wave_streamed::with_drawn(|drawn, draws| match drawn {
                Some(d) => {
                    let wo = js_sys::Object::new();
                    set(&wo, "fileId", JsValue::from_f64(d.file_id as f64));
                    set(&wo, "mode", JsValue::from_str(d.mode));
                    set(&wo, "draws", JsValue::from_f64(draws as f64));
                    set(&wo, "firstTime", JsValue::from_f64(d.first_time));
                    set(&wo, "secsPerPx", JsValue::from_f64(d.secs_per_px));
                    set(&wo, "standIn", JsValue::from_bool(d.stand_in));
                    let bands = js_sys::Array::new();
                    for band in &d.bands {
                        let arr = js_sys::Array::new();
                        for col in band {
                            arr.push(&match col {
                                Some((lo, hi)) => js_sys::Array::of2(
                                    &JsValue::from_f64(*lo as f64),
                                    &JsValue::from_f64(*hi as f64),
                                )
                                .into(),
                                None => JsValue::NULL,
                            });
                        }
                        bands.push(&arr);
                    }
                    set(&wo, "bands", bands.into());
                    wo.into()
                }
                None => JsValue::NULL,
            }),
        );
        // Live capture
        let listening = state.hearing_live_untracked();
        let recording = state.recording_now_untracked();
        let live_active = wf::is_active();
        set(&o, "listening", JsValue::from_bool(listening));
        set(&o, "recording", JsValue::from_bool(recording));
        set(&o, "liveActive", JsValue::from_bool(live_active));
        // The views show the live picture and not the open file
        // (`AppState::live_view_shown`).
        set(
            &o,
            "liveViewShown",
            JsValue::from_bool(state.live_view_shown()),
        );
        // Seconds of the live view before the live buffer's first sample.
        let mic_rate = state.mic.sample_rate().get_untracked();
        set(
            &o,
            "liveRingBase",
            JsValue::from_f64(if mic_rate > 0 {
                crate::audio::mic_backend::live_ring_base() as f64 / f64::from(mic_rate)
            } else {
                0.0
            }),
        );
        // The rate at which the app reads the mic's sound.
        set(&o, "micSampleRate", JsValue::from_f64(f64::from(mic_rate)));
        // Samples in the live buffer (the ring the live waveform reads).
        set(
            &o,
            "liveRingSamples",
            JsValue::from_f64(
                crate::audio::mic_backend::with_live_samples(state.is_tauri, |s| s.len()) as f64,
            ),
        );
        // What the heard-frequency readouts describe (`heard_map::heard_now`):
        // live audio or not, the mode heard and its heard / recorded ratio.
        let (hearing_live, heard) = untrack(|| {
            (
                crate::heard_map::hearing_live(state),
                crate::heard_map::heard_now(state),
            )
        });
        set(&o, "hearingLive", JsValue::from_bool(hearing_live));
        set(
            &o,
            "heardMode",
            JsValue::from_str(&format!("{:?}", heard.mode)),
        );
        set(&o, "heardScale", JsValue::from_f64(heard.map.scale));
        set(&o, "heardCarrierHz", opt_f64(heard.het_carrier_hz));
        set(&o, "liveTotalTime", JsValue::from_f64(wf::total_time()));
        // Top of the live waterfall's frequency range, in Hz.
        set(&o, "liveMaxFreq", JsValue::from_f64(wf::max_freq()));
        set(
            &o,
            "liveDataCols",
            JsValue::from_f64(state.mic.live_data_cols().get_untracked() as f64),
        );
        set(
            &o,
            "recordingTargetScroll",
            JsValue::from_f64(state.mic.recording_target_scroll().get_untracked()),
        );
        let pan_until = state.mic.scroll_user_pan_until().get_untracked();
        set(&o, "scrollUserPanUntil", JsValue::from_f64(pan_until));
        // Derived: is the live waterfall auto-follow currently engaged?
        let now = js_sys::Date::now();
        let following = (listening || recording) && live_active && now >= pan_until;
        set(&o, "following", JsValue::from_bool(following));
        // The overview's displayed window [axisStart, axisStart+span] (live only).
        if let Some((axis_start, span)) = crate::components::overview::live_overview_window(&state)
        {
            set(&o, "overviewAxisStart", JsValue::from_f64(axis_start));
            set(&o, "overviewSpan", JsValue::from_f64(span));
        }
        o.into()
    }) as Box<dyn Fn() -> JsValue>);

    let _ = js_sys::Reflect::set(
        &window,
        &JsValue::from_str("__oversample_test"),
        cb.as_ref().unchecked_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}

/// Install `window.__oversample_read_rms(start, len)`: a Promise of the RMS
/// of the current file's samples (mono mix) from frame `start` for `len`
/// frames, or of `null` when no file is open or the frames could not be
/// read. The frames are read the way playback reads them
/// ([`crate::audio::streaming_source::read_region_ready`]), so a streamed
/// file loads them from disk when they are not in memory. The e2e specs use
/// it to check that a streamed file still reads its samples after its rate
/// changed for a time-expansion correction.
fn install_read_rms(state: AppState, window: &web_sys::Window) {
    use crate::audio::source::ChannelView;
    let cb = Closure::wrap(Box::new(move |start: f64, len: f64| -> js_sys::Promise {
        let source = state.library.files().with_untracked(|files| {
            let idx = state.library.current_index().get_untracked()?;
            files.get(idx).map(|f| f.audio.source.clone())
        });
        wasm_bindgen_futures::future_to_promise(async move {
            let Some(source) = source else {
                return Ok(JsValue::NULL);
            };
            let samples = crate::audio::streaming_source::read_region_ready(
                source.as_ref(),
                ChannelView::MonoMix,
                start.max(0.0) as u64,
                len.max(0.0) as usize,
            )
            .await;
            Ok(match samples {
                Some(s) if !s.is_empty() => {
                    let sum: f64 = s.iter().map(|x| f64::from(*x) * f64::from(*x)).sum();
                    JsValue::from_f64((sum / s.len() as f64).sqrt())
                }
                _ => JsValue::NULL,
            })
        })
    }) as Box<dyn Fn(f64, f64) -> js_sys::Promise>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_read_rms"),
        cb.as_ref().unchecked_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}

/// Install `window.__oversample_stream_gain()`: the playing stream's master
/// gain node value (linear), or null without a stream that uses Peak gain.
/// Cheap enough to call every few milliseconds, to follow a gain change.
fn install_stream_gain(window: &web_sys::Window) {
    let cb = Closure::wrap(Box::new(move || -> JsValue {
        crate::audio::streaming_playback::stream_auto_gain()
            .map_or(JsValue::NULL, |(_, _, value)| {
                JsValue::from_f64(f64::from(value))
            })
    }) as Box<dyn Fn() -> JsValue>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_stream_gain"),
        cb.as_ref().unchecked_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}

/// Install the hooks the streamed-file specs use:
///
/// - `__oversample_set_stream_threshold(bytes | null)`: stream files of at
///   least `bytes` once decoded (null: the normal 512 MB), so a spec can
///   stream a file small enough to make in the test.
/// - `__oversample_read_samples(start, len, channel?)`: a Promise of the
///   current file's samples (Float32Array) from frame `start`, loaded as
///   playback loads them, or null. Channel `channel` (from 0), or the mono
///   mix when it is left out.
/// - `__oversample_clear_stream_cache()`: drop the current file's decoded
///   chunks, so the next reads decode them again. True for a file decoded
///   chunk by chunk.
/// - `__oversample_tile_peak_hz(secs)`: the frequency (Hz) of the loudest bin
///   of the main view's computed spectrogram column at `secs`, or null when
///   that tile is not computed.
/// - `__oversample_preload_off()`: no background preload of tiles starts after
///   this call, so only the views ask for tiles.
/// - `__oversample_view_tiles(n)`: the zoom level of the main view's tiles as
///   `lod`, and `points`: for `n` places across the view, the level of the
///   tile that is drawn there (`lod`, or a coarser one while that is not
///   computed), or null when no tile is. `full` counts the places that have
///   the full tile of `lod`, not a quick picture of it.
/// - `__oversample_overview_image()`: the current file's whole-file
///   Spectrogram overview image as `{ width, height, pixels }` (RGBA rows,
///   top row the highest frequency), or null while it is not built.
/// - `__oversample_capture_playback()` then `__oversample_playback_capture()`:
///   the first chunk playback makes after the call, as
///   `{ pos, rate, channel, samples }` (`pos` is the first frame it plays;
///   `channel` is 0 when left and right are played, else null for the view
///   chosen for playback), or null.
/// - `__oversample_take_wf_diag()`: the Wave view's draw counters since the
///   last call (`effectRuns`, `effectMs`, `readMs`, ...), then resets them.
fn install_streaming_hooks(state: AppState, window: &web_sys::Window) {
    use crate::audio::source::ChannelView;
    let current_source = move || {
        state.library.files().with_untracked(|files| {
            let idx = state.library.current_index().get_untracked()?;
            files.get(idx).map(|f| f.audio.source.clone())
        })
    };
    let put = |name: &str, f: &JsValue| {
        let _ = js_sys::Reflect::set(window, &JsValue::from_str(name), f);
    };

    let cb = Closure::wrap(Box::new(move |bytes: JsValue| {
        let bytes = bytes.as_f64().map(|b| b.max(0.0) as u64);
        crate::components::file_sidebar::streaming_load::set_test_streaming_threshold(bytes);
    }) as Box<dyn Fn(JsValue)>);
    put("__oversample_set_stream_threshold", cb.as_ref());
    cb.forget();

    // How long Undo can bring back a file that is closed after this call.
    let cb = Closure::wrap(Box::new(move |ms: f64| {
        crate::closing::set_undo_time(ms as i32);
    }) as Box<dyn Fn(f64)>);
    put("__oversample_set_undo_time", cb.as_ref());
    cb.forget();

    // How long the mic stays open when nothing uses it, from its next use on.
    let cb = Closure::wrap(Box::new(move |ms: f64| {
        crate::audio::microphone::set_keep_open_time(ms as i32);
    }) as Box<dyn Fn(f64)>);
    put("__oversample_set_keep_open_time", cb.as_ref());
    cb.forget();

    // Sizes from which a recording is long, of its pieces, and what the live buffers
    // keep, so that a test's recording can be short.
    let cb = Closure::wrap(Box::new(move |memory_max: f64, piece: f64, frames: f64| {
        crate::audio::long_recording::set_test_sizes(Some(
            crate::audio::long_recording::TestSizes {
                memory_max: memory_max as usize,
                piece_bytes: piece as usize,
                kept_frames: frames as usize,
            },
        ));
    }) as Box<dyn Fn(f64, f64, f64)>);
    put("__oversample_set_long_recording", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(
        move |start: f64, len: f64, channel: JsValue| -> js_sys::Promise {
            let source = current_source();
            let view = channel
                .as_f64()
                .map_or(ChannelView::MonoMix, |c| ChannelView::Channel(c as u32));
            wasm_bindgen_futures::future_to_promise(async move {
                let Some(source) = source else {
                    return Ok(JsValue::NULL);
                };
                let samples = crate::audio::streaming_source::read_region_ready(
                    source.as_ref(),
                    view,
                    start.max(0.0) as u64,
                    len.max(0.0) as usize,
                )
                .await;
                Ok(samples.map_or(JsValue::NULL, |s| {
                    js_sys::Float32Array::from(s.as_slice()).into()
                }))
            })
        },
    ) as Box<dyn Fn(f64, f64, JsValue) -> js_sys::Promise>);
    put("__oversample_read_samples", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move || -> bool {
        current_source()
            .is_some_and(|s| crate::audio::streaming_source::clear_stream_cache(s.as_ref()))
    }) as Box<dyn Fn() -> bool>);
    put("__oversample_clear_stream_cache", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move || -> JsValue {
        let (draws, draw_ms, read_ms, effect_ms, effect_runs, mip_calls, _, spp) =
            crate::canvas::waveform_renderer::take_wf_diag();
        let o = js_sys::Object::new();
        for (k, v) in [
            ("draws", draws as f64),
            ("drawMs", draw_ms),
            ("readMs", read_ms),
            ("effectMs", effect_ms),
            ("effectRuns", effect_runs as f64),
            ("mipCalls", mip_calls as f64),
            ("spp", spp),
        ] {
            let _ = js_sys::Reflect::set(&o, &JsValue::from_str(k), &JsValue::from_f64(v));
        }
        o.into()
    }) as Box<dyn Fn() -> JsValue>);
    put("__oversample_take_wf_diag", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move |secs: f64| -> JsValue {
        use crate::canvas::tile_cache::{borrow_tile, BASELINE_HOP, LOD_BASELINE, TILE_COLS};
        let Some(idx) = state.library.current_index().get_untracked() else {
            return JsValue::NULL;
        };
        let Some((id, rate)) = state
            .library
            .files()
            .with_untracked(|files| files.get(idx).map(|f| (f.id, f.audio.sample_rate)))
        else {
            return JsValue::NULL;
        };
        let col = (secs * rate as f64 / BASELINE_HOP as f64).round().max(0.0) as usize;
        borrow_tile(id, LOD_BASELINE, col / TILE_COLS, |tile| {
            let r = &tile.rendered;
            let (w, h) = (r.width as usize, r.height as usize);
            let c = col % TILE_COLS;
            if c >= w || h < 2 || r.db_data.len() < w * h {
                return JsValue::NULL;
            }
            let row = (0..h)
                .max_by(|&a, &b| r.db_data[a * w + c].total_cmp(&r.db_data[b * w + c]))
                .unwrap_or(0);
            // Row 0 is the highest frequency, Nyquist.
            JsValue::from_f64((h - 1 - row) as f64 / (h - 1) as f64 * rate as f64 / 2.0)
        })
        .unwrap_or(JsValue::NULL)
    }) as Box<dyn Fn(f64) -> JsValue>);
    put("__oversample_tile_peak_hz", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(
        Box::new(crate::canvas::tile_cache::turn_preload_off) as Box<dyn Fn()>
    );
    put("__oversample_preload_off", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move |n: f64| -> JsValue {
        use crate::canvas::tile_cache::{
            get_tile, has_full_tile, lod_ratio, select_lod, TILE_COLS,
        };
        let Some(idx) = state.library.current_index().get_untracked() else {
            return JsValue::NULL;
        };
        let Some((id, time_res)) = state
            .library
            .files()
            .with_untracked(|files| files.get(idx).map(|f| (f.id, f.spectrogram.time_resolution)))
        else {
            return JsValue::NULL;
        };
        let zoom = state.view.zoom_level().get_untracked();
        let lod = select_lod(zoom);
        let first = state.view.scroll_offset().get_untracked() / time_res;
        let cols = state.viewmode.spectrogram_canvas_width().get_untracked() / zoom;
        let points = js_sys::Array::new();
        let n = n.max(1.0) as usize;
        let mut full = 0;
        for i in 0..n {
            let col = (first + cols * (i as f64 + 0.5) / n as f64).max(0.0);
            let tile = |l: u8| (col * lod_ratio(l)) as usize / TILE_COLS;
            let has = |l: u8| get_tile(id, l, tile(l)).is_some();
            let level = std::iter::once(lod).chain((0..lod).rev()).find(|&l| has(l));
            points.push(&level.map_or(JsValue::NULL, |l| JsValue::from_f64(f64::from(l))));
            full += usize::from(has_full_tile(id, lod, tile(lod)));
        }
        let out = js_sys::Object::new();
        set(&out, "lod", JsValue::from_f64(f64::from(lod)));
        set(&out, "points", points.into());
        set(&out, "full", JsValue::from_f64(full as f64));
        out.into()
    }) as Box<dyn Fn(f64) -> JsValue>);
    put("__oversample_view_tiles", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move || -> JsValue {
        let image = state.library.files().with_untracked(|files| {
            let idx = state.library.current_index().get_untracked()?;
            files.get(idx)?.overview_image.clone()
        });
        let Some(image) = image else {
            return JsValue::NULL;
        };
        let o = js_sys::Object::new();
        set(&o, "width", JsValue::from_f64(f64::from(image.width)));
        set(&o, "height", JsValue::from_f64(f64::from(image.height)));
        set(
            &o,
            "pixels",
            js_sys::Uint8Array::from(image.pixels.as_slice()).into(),
        );
        o.into()
    }) as Box<dyn Fn() -> JsValue>);
    put("__oversample_overview_image", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move || {
        crate::audio::streaming_playback::arm_test_capture();
    }) as Box<dyn Fn()>);
    put("__oversample_capture_playback", cb.as_ref());
    cb.forget();

    let cb = Closure::wrap(Box::new(move || -> JsValue {
        let Some(c) = crate::audio::streaming_playback::take_test_capture() else {
            return JsValue::NULL;
        };
        let o = js_sys::Object::new();
        set(&o, "pos", JsValue::from_f64(c.pos as f64));
        set(&o, "rate", JsValue::from_f64(f64::from(c.source_rate)));
        let channel = if c.stereo {
            JsValue::from_f64(0.0)
        } else {
            JsValue::NULL
        };
        set(&o, "channel", channel);
        set(
            &o,
            "samples",
            js_sys::Float32Array::from(c.samples.as_slice()).into(),
        );
        o.into()
    }) as Box<dyn Fn() -> JsValue>);
    put("__oversample_playback_capture", cb.as_ref());
    cb.forget();
}

/// Install `window.__oversample_fake_wide_mic(name, channels, names, report)`:
/// the mic becomes a raw USB device called `name` with `channels` channels,
/// the channel names in the array `names` (may be empty) and the X8 input
/// report in the byte array `report` (or null). For the e2e specs of the
/// Channels list, which no browser can show otherwise. No audio is opened.
fn install_fake_wide_mic(state: AppState, window: &web_sys::Window) {
    let cb = Closure::wrap(Box::new(
        move |name: String, channels: u32, names: js_sys::Array, report: JsValue| {
            let names: Vec<String> = names.iter().filter_map(|n| n.as_string()).collect();
            let report = report
                .dyn_ref::<js_sys::Array>()
                .map(|a| a.iter().map(|b| b.as_f64().unwrap_or(0.0) as u8).collect())
                .and_then(|bytes: Vec<u8>| {
                    oversample_core::audio::x8_report::parse_x8_report(&bytes).ok()
                });
            state
                .mic
                .backend()
                .set(Some(crate::state::MicBackend::RawUsb));
            state.mic.device_name().set(Some(name));
            state.mic.usb_device_channels().set(channels);
            state.mic.usb_channel_names().set(names);
            state.mic.usb_x8_report().set(report);
        },
    ) as Box<dyn Fn(String, u32, js_sys::Array, JsValue)>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_fake_wide_mic"),
        cb.as_ref(),
    );
    cb.forget();
}

/// Install `window.__oversample_scenes(step)`: a Promise of JSON text from
/// [`crate::scenes::checks::run`]. For `e2e/scenes.spec.ts`.
fn install_scenes(state: AppState, window: &web_sys::Window) {
    let cb = Closure::wrap(Box::new(move |step: String| -> js_sys::Promise {
        wasm_bindgen_futures::future_to_promise(async move {
            let json = crate::scenes::checks::run(state, &step).await;
            Ok(JsValue::from_str(&json))
        })
    }) as Box<dyn Fn(String) -> js_sys::Promise>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_scenes"),
        cb.as_ref().unchecked_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}

/// Install `window.__oversample_setting_table(step)`: a Promise of
/// `{ failures, notes }` (arrays of strings) from the check `step` of
/// [`crate::setting_table::checks::run`]. For `e2e/setting_table.spec.ts`.
fn install_setting_table(state: AppState, window: &web_sys::Window) {
    let cb = Closure::wrap(Box::new(move |step: String| -> js_sys::Promise {
        wasm_bindgen_futures::future_to_promise(async move {
            let report = crate::setting_table::checks::run(state, &step).await;
            let strings = |list: Vec<String>| {
                list.into_iter()
                    .map(|s| JsValue::from_str(&s))
                    .collect::<js_sys::Array>()
            };
            let o = js_sys::Object::new();
            set(&o, "failures", strings(report.failures).into());
            set(&o, "notes", strings(report.notes).into());
            Ok(o.into())
        })
    }) as Box<dyn Fn(String) -> js_sys::Promise>);
    let _ = js_sys::Reflect::set(
        window,
        &JsValue::from_str("__oversample_setting_table"),
        cb.as_ref().unchecked_ref(),
    );
    cb.forget(); // keep the closure alive for the page lifetime
}
