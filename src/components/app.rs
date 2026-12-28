use crate::audio::microphone;
use crate::audio::playback;
use crate::components::analysis_panel::AnalysisPanel;
use crate::components::annotation_label_editor::AnnotationLabelEditor;
use crate::components::bat_book_menu::BatBookEffects;
use crate::components::bottom_toolbar::BottomToolbar;
use crate::components::chromagram_view::ChromagramView;
use crate::components::file_sidebar::FileSidebar;
use crate::components::file_sidebar::{fetch_demo_index, load_single_demo};
use crate::components::hearing_bar::HearingBar;
use crate::components::modal::Modal;
use crate::components::overflow_menu::CanvasOverflowMenus;
use crate::components::overview::OverviewPanel;
use crate::components::play_controls::ToastDisplay;
use crate::components::right_sidebar::RightSidebar;
use crate::components::species_panel::SpeciesInfoCard;
use crate::components::spectrogram::Spectrogram;
use crate::components::toolbar::Toolbar;
use crate::components::view_bar::ViewBar;
use crate::components::waveform::Waveform;
use crate::components::wiki_browser::WikiBrowser;
use crate::components::xc_browser::XcBrowser;
use crate::components::zc_chart::ZcDotChart;
use crate::file_status::FileStatus;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{
    AppState, DisplayFilterMode, FileSettings, GainMode, MainView, MicStrategy, PlaybackMode,
};
use crate::viewport;
use crate::web_util::sleep_ms;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// Recognise the Wikimedia forms of the URL hash: `#commons:File:Foo.wav`,
/// `#wiki:<any wikimedia url>`, or a bare `#File:Foo.wav`. Returns the
/// percent-decoded target for `wikimedia::load_from_input`.
fn wikimedia_hash_target(hash: &str) -> Option<String> {
    const PREFIXES: &[&str] = &["commons:", "wiki:", "wikipedia:"];
    // `get` rather than slicing: the hash is arbitrary user text and a byte
    // index landing mid-character would panic.
    let rest = PREFIXES
        .iter()
        .find(|p| {
            hash.get(..p.len())
                .is_some_and(|h| h.eq_ignore_ascii_case(p))
        })
        .map(|p| &hash[p.len()..])
        .filter(|rest| !rest.is_empty())
        .or_else(|| {
            hash.get(..5)
                .is_some_and(|h| h.eq_ignore_ascii_case("File:"))
                .then_some(hash)
                .filter(|h| h.len() > 5)
        })?;
    // A URL carries its own percent-encoding that `parse_input` handles; only
    // bare titles need decoding here.
    Some(
        if rest.starts_with("http://") || rest.starts_with("https://") {
            rest.to_string()
        } else {
            crate::wikimedia::decode_component(rest)
        },
    )
}

/// Recognise the Australian Acoustic Observatory forms of the URL hash:
/// `#a2o:<A2O url>`, or an A2O url as the whole hash. Returns the url for
/// `a2o::load_from_input`.
fn a2o_hash_target(hash: &str) -> Option<String> {
    let rest = hash
        .get(..4)
        .filter(|h| h.eq_ignore_ascii_case("a2o:"))
        .map_or(hash, |_| &hash[4..]);
    crate::a2o::parse_link(rest).map(|_| rest.to_string())
}

thread_local! {
    /// The file whose view (scroll, selection, bookmarks, Back/Forward
    /// history) is in the view signals: `view_file` in [`App`].
    static VIEW_FILE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// The id of the file whose scroll position, selection, bookmarks and
/// Back/Forward history are in the view signals. Right after another file
/// becomes the open file, this is still the previous one, until the
/// file-switch Effect has stored its view and brought back the new file's.
pub(crate) fn view_file_id() -> Option<u64> {
    VIEW_FILE.get()
}

#[component]
pub fn App() -> impl IntoView {
    let state = AppState::new();
    provide_context(state);

    // Expose a read-only state snapshot on window for e2e (Playwright) specs.
    crate::test_hook::install(state);
    crate::te_correction::track_hfr_turn_on(state);
    // The Voice tab's measurement, kept running for its marks over the
    // spectrogram while another tab is shown.
    crate::voice::install(state);
    crate::pass_band::install(state);
    // Which part of the sound the sidebar's tabs show.
    crate::region::install(state);
    crate::channel_choice::install(state);
    crate::source_layers::install(state);
    crate::canvas::tile_scheduler::install(state);
    // Expose synth-test start/stop on window for e2e (dev/test feature).
    crate::audio::synthetic_mic::install_test_hooks(state);
    // Google Drive copies of annotations and projects (browser only).
    crate::cloud::sync::init(state);
    // Whether the signed-in account is a Find recordings site admin.
    crate::components::find_recordings::watch_site_admin(state);

    // Detect browser's default audio output sample rate. After the first
    // frame: making an audio context can be slow on a phone, and nothing on
    // the first screen needs the rate.
    wasm_bindgen_futures::spawn_local(async move {
        use web_sys::AudioContext;
        crate::web_util::after_next_paint().await;
        if let Ok(ctx) = AudioContext::new() {
            let rate = ctx.sample_rate() as u32;
            if rate > 0 {
                state.display.browser_sample_rate().set(rate);
            }
            let _ = ctx.close();
        }
    });

    // Auto-load demo sound from URL hash (e.g. #XC928094)
    if let Some(window) = web_sys::window() {
        if let Ok(hash) = window.location().hash() {
            let trimmed = hash.trim_start_matches('#');
            // Synthetic live-waterfall test signal, e.g. `#synthtest`,
            // `#synthtest-chirp`, `#synthtest-pulses-384` (signal[-rateKHz]).
            // No mic needed — drives the real listen pipeline for visual/perf
            // testing (see audio::synthetic_mic).
            if trimmed.len() >= 9 && trimmed[..9].eq_ignore_ascii_case("synthtest") {
                use crate::audio::synthetic_mic::{self, signal_from_str};
                let rest = trimmed[9..].trim_start_matches('-').to_ascii_lowercase();
                let mut parts = rest.split('-').filter(|s| !s.is_empty());
                let signal = signal_from_str(parts.next().unwrap_or("chirp"));
                let rate = parts
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .map(|khz| khz.clamp(8, 1000) * 1000)
                    .unwrap_or(256_000);
                wasm_bindgen_futures::spawn_local(async move {
                    // Let layout settle so the canvas width (→ zoom) is known.
                    sleep_ms(400).await;
                    synthetic_mic::start(state, signal, rate);
                });
            } else if trimmed.len() >= 3
                && trimmed[..2].eq_ignore_ascii_case("XC")
                && trimmed[2..].chars().all(|c| c.is_ascii_digit())
            {
                let xc_id = trimmed.to_uppercase();
                let load_id = state.loading_start(&xc_id);
                wasm_bindgen_futures::spawn_local(async move {
                    match fetch_demo_index().await {
                        Ok(entries) => {
                            let found = entries
                                .iter()
                                .find(|e| e.filename.to_uppercase().contains(&xc_id));
                            if let Some(entry) = found {
                                if let Err(e) = load_single_demo(entry, state, load_id).await {
                                    log::error!("Failed to load {}: {}", xc_id, e);
                                    state.show_error_toast(format!("Failed to load {}", xc_id));
                                }
                            } else {
                                // The live XC API is unavailable on the web build
                                // (no CORS / proxy — see xc_browser.rs), so point
                                // the user at the original recording instead.
                                let numeric = xc_id.trim_start_matches("XC");
                                state.show_info_toast(format!(
                                    "{} isn't in the included demo audio — view it at xeno-canto.org/{}",
                                    xc_id, numeric
                                ));
                            }
                        }
                        Err(e) => {
                            log::error!("Failed to fetch demo index: {e}");
                            state.show_error_toast("Could not load demo sounds index");
                        }
                    }
                    state.loading_done(load_id);
                });
            } else if let Some(target) = a2o_hash_target(trimmed) {
                // A2O deep links: `#a2o:<A2O url>`, or the A2O url itself.
                wasm_bindgen_futures::spawn_local(async move {
                    crate::a2o::load_from_input(state, &target).await;
                });
            } else if let Some(target) = wikimedia_hash_target(trimmed) {
                // Wikimedia deep links: `#commons:File:Foo.wav`, `#wiki:<url>`,
                // or a bare `#File:Foo.wav`.
                wasm_bindgen_futures::spawn_local(async move {
                    crate::wikimedia::load_from_input(state, &target).await;
                });
            }
        }
    }

    crate::page_zoom::restore();
    crate::close_warning::watch(state);

    crate::recovered::start(state);

    // Startup: check for USB device (delayed to ensure Tauri internals are ready)
    if state.is_tauri && state.mic.strategy().get_untracked() == MicStrategy::Ask {
        wasm_bindgen_futures::spawn_local(async move {
            // Wait 500ms for Tauri plugin system to initialize
            sleep_ms(500).await;
            // Check USB status without requesting permission
            microphone::check_usb_status(&state).await;
            microphone::query_mic_info(&state).await;

            // If no USB found on first try, retry after 2s (device may enumerate slowly)
            if !state.mic.usb_connected().get_untracked() {
                sleep_ms(2000).await;
                microphone::check_usb_status(&state).await;
                microphone::query_mic_info(&state).await;
            }
        });
    }

    // USB hotplug (Tauri/Android): the plugin PUSHES attach/detach into the
    // `window.__oversampleUsbHotplug` global registered below — no polling (see
    // lows #35; the old 3s checkUsbStatus poll was unregistered/permission-
    // rejected and silently did nothing, and coalesced events besides).
    if state.is_tauri {
        // Seed usb_connected once at startup (the plugin only pushes on *changes*).
        wasm_bindgen_futures::spawn_local(async move {
            microphone::query_mic_info(&state).await;
        });

        // Clear the mic-button "new device" badge once the user opens the chooser.
        Effect::new(move |_| {
            if state.mic.show_chooser().get() {
                state.mic.new_device_available().set(false);
            }
        });

        // Global the Android USB plugin calls (via webView.evaluateJavascript) on
        // hot-plug, with a `{event, product, deviceName}` object.
        let state_usb = state;
        let usb_cb = wasm_bindgen::closure::Closure::<dyn FnMut(wasm_bindgen::JsValue)>::new(
            move |detail: wasm_bindgen::JsValue| {
                let field = |k: &str| {
                    js_sys::Reflect::get(&detail, &wasm_bindgen::JsValue::from_str(k))
                        .ok()
                        .and_then(|v| v.as_string())
                        .unwrap_or_default()
                };
                let event = field("event");
                let product = field("product");
                let device_name = field("deviceName");
                wasm_bindgen_futures::spawn_local(async move {
                    microphone::handle_usb_hotplug(&state_usb, &event, &product, &device_name)
                        .await;
                });
            },
        );
        if let Some(win) = web_sys::window() {
            let _ = js_sys::Reflect::set(
                &win,
                &wasm_bindgen::JsValue::from_str("__oversampleUsbHotplug"),
                usb_cb.as_ref().unchecked_ref(),
            );
        }
        usb_cb.forget();
    }

    // The Batchi Bat Mic in browsers with WebUSB (not Tauri).
    crate::audio::webusb_mic::install(state);
    crate::audio::long_recovery::start(state);
    crate::closing::watch(state);

    // Live playback parameter switching: when any playback-relevant signal
    // changes while audio is playing, restart the stream from the current
    // playhead position with fresh parameters.
    {
        let first_run = std::cell::Cell::new(true);
        Effect::new(move |_| {
            // Subscribe to every playback-relevant signal (one place: state.rs).
            state.track_replay_params();

            if first_run.get() {
                first_run.set(false);
                return;
            }

            if state.playback.is_playing().get_untracked() {
                playback::schedule_replay_live(&state);
            }
        });
    }

    // Work beside the drawing takes short turns while the view moves or audio
    // plays, whichever main view is open.
    Effect::new(move |_| {
        crate::canvas::tile_work::set_playing(state.playback.is_playing().get());
    });
    Effect::new(move |before: Option<()>| {
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        let view = state.viewmode.main_view().get_untracked();
        let has_tiles = matches!(view, MainView::Spectrogram | MainView::Abstract)
            && state.timeline.active().with_untracked(Option::is_none);
        if before.is_some() && !has_tiles {
            crate::canvas::tile_work::note_other_view_moved();
        }
    });

    // Live-mode safety: when a playback-mode or filter parameter changes
    // while listening or recording, clear the live DSP state so PS overlap
    // buffers, HET filter delay lines, and the IIR bandpass warmup tail don't
    // carry artefacts from the previous mode into the new one. Also warns the
    // user when TimeExpansion is selected during live audio — TE falls through
    // to passthrough for the mic since it relies on AudioContext sample-rate
    // tricks that can't work for an unbounded live stream.
    {
        let first_run = std::cell::Cell::new(true);
        let prev_mode = std::cell::Cell::new(state.playback.mode().get_untracked());
        Effect::new(move |_| {
            // Subscribe to the params that require clearing live DSP buffers.
            let mode = state.track_live_reset_params();

            if first_run.get() {
                first_run.set(false);
                prev_mode.set(mode);
                return;
            }

            let live = state.sound_in_untracked();
            if live {
                crate::audio::microphone::clear_live_dsp_state(&state);

                if mode == crate::state::PlaybackMode::TimeExpansion && prev_mode.get() != mode {
                    state.show_info_toast(
                        "Time expansion applies to recordings only. Live audio plays at its own speed.",
                    );
                }
            }

            prev_mode.set(mode);
        });
    }

    // Auto-save project when dirty (debounced 2s)
    {
        use std::cell::RefCell;
        thread_local! {
            static AUTOSAVE_TIMER: RefCell<Option<i32>> = const { RefCell::new(None) };
        }
        fn cancel_autosave_timer() {
            AUTOSAVE_TIMER.with(|t| {
                if let Some(handle) = t.borrow_mut().take() {
                    web_sys::window().unwrap().clear_timeout_with_handle(handle);
                }
            });
        }
        Effect::new(move |_| {
            let dirty = state.project.dirty().get();
            let has_project = state.project.current().with(|p| p.is_some());
            if !dirty || !has_project {
                cancel_autosave_timer();
                return;
            }
            cancel_autosave_timer();
            let cb = wasm_bindgen::closure::Closure::once(move || {
                if state.project.dirty().get_untracked()
                    && state.project.current().with_untracked(|p| p.is_some())
                {
                    crate::components::file_sidebar::save_project_async(state);
                }
            });
            let handle = web_sys::window()
                .unwrap()
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    2000,
                )
                .unwrap_or(0);
            cb.forget();
            AUTOSAVE_TIMER.with(|t| {
                *t.borrow_mut() = Some(handle);
            });
        });
    }

    // Sync flow_enabled with main_view (Flow view → enabled, anything else → disabled)
    Effect::new(move |_| {
        let is_flow = state.viewmode.main_view().get() == MainView::Flow;
        state.flow.enabled().set(is_flow);
    });

    // When the user navigates onto a .zc file while sitting on a view that
    // would run DSP on the synthesised reconstruction (Resonators, Flow,
    // Chromagram, transformed spec), bounce back to the dot plot. The
    // initial-load path in loading.rs only catches first-load; this covers
    // file-list switching, project navigation, etc.
    //
    // The view the user had before either switch is kept in `zc_auto_from`
    // and comes back when a file that is not .zc becomes current while Dots
    // is still shown, so a WAV opened after a .zc file does not open in Dots.
    Effect::new(move |_| {
        let view = state.viewmode.main_view().get();
        if state.current_is_zc() {
            if !view.is_sensible_for_zc() {
                if state.viewmode.zc_auto_from().get_untracked().is_none() {
                    state.viewmode.zc_auto_from().set(Some(view));
                }
                state.viewmode.main_view().set(MainView::ZcChart);
            }
        } else if let Some(before) = state.viewmode.zc_auto_from().get_untracked() {
            state.viewmode.zc_auto_from().set(None);
            if view == MainView::ZcChart {
                state.viewmode.main_view().set(before);
            }
        }
    });

    // Toast when a USB mic gets plugged in (transition false → true). Pair this
    // with re-showing the file-panel "Mic detected" chip — the user might have
    // dismissed a previous one, but a fresh connect is worth surfacing again.
    {
        let prev_usb: StoredValue<bool> = StoredValue::new(false);
        Effect::new(move |_| {
            let now = state.mic.usb_connected().get();
            let was = prev_usb.get_value();
            prev_usb.set_value(now);
            if now && !was {
                state.mic.chip_dismissed().set(false);
                let name = state
                    .mic
                    .device_name()
                    .get_untracked()
                    .unwrap_or_else(|| "USB mic".to_string());
                // Not in place of a message about recovered recordings.
                if state.status.message().get_untracked().is_none() {
                    state.show_info_toast(format!("Mic detected: {name}"));
                }
            }
        });
    }

    // Guarantee the Android foreground-audio notification can't outlive capture:
    // stop it whenever it is no longer needed, no matter which path cleared the
    // state (normal stop, a mic-stream error, a USB disconnect…).
    // Starting it stays tied to the user gesture in microphone::do_start_* (Android
    // 14+ forbids starting a mic foreground service from the background), so this
    // effect only ever STOPS. Listening and recording are one value
    // (`live_state::Live`), so a listen<->record change never reads "both off".
    if state.is_tauri {
        Effect::new(move |_| {
            if !crate::audio::microphone::foreground_service_needed(&state) {
                wasm_bindgen_futures::spawn_local(async move {
                    crate::audio::microphone::stop_foreground_service(&state).await;
                });
            }
        });
    }

    // A file opened while a timeline is shown can be the channel file one of
    // its takes was missing. Rebuild the timeline so the take's empty place
    // shows that file and the Channel menu counts it. (Removing a file
    // rebuilds the timeline itself, after it has renumbered the files.)
    let file_count = Memo::new(move |_| state.library.files().with(|f| f.len()));
    Effect::new(move |prev: Option<usize>| {
        let count = file_count.get();
        if prev.is_some_and(|p| count > p) && state.timeline.active().get_untracked().is_some() {
            crate::timeline::rebuild_active(&state);
        }
        count
    });

    // Keep scroll valid for the active file/timeline when the viewport, zoom,
    // or target duration changes. Without this, switching to a shorter file or
    // resizing while a non-spectrogram view is active can leave scroll outside
    // the valid data window and the waveform view renders a blank canvas.
    //
    // `view_file` is the file whose scroll is in `scroll_offset`, set by the
    // file-switch Effect further down. Right after another file becomes the
    // open file, `scroll_offset` still holds the previous file's position.
    // Clamping it to the new file's length here would change it before the
    // file-switch Effect saves it for the previous file, so this Effect waits
    // until that Effect has run.
    let view_file: RwSignal<Option<u64>> = RwSignal::new(None);
    Effect::new(move |_| {
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        let here_fraction = state.here_fraction();
        let timeline = state.timeline.active().get();
        let files = state.library.files().get();
        let idx = state.library.current_index().get();
        let open_id = idx.and_then(|i| files.get(i)).map(|f| f.id);
        if view_file.get() != open_id {
            return;
        }

        let (time_res, duration) = if let Some(ref tl) = timeline {
            let time_res = tl
                .primary_segment()
                .and_then(|seg| files.get(seg.file_index))
                .map(|file| file.spectrogram.time_resolution)
                .unwrap_or(1.0);
            (time_res, tl.total_duration_secs)
        } else {
            idx.and_then(|i| files.get(i))
                .map(|file| (file.spectrogram.time_resolution, file.audio.duration_secs))
                .unwrap_or((1.0, 0.0))
        };

        let visible_time = viewport::visible_time(canvas_w, zoom, time_res);
        if visible_time <= 0.0 {
            return;
        }

        // During live recording/listening, use standard scroll bounds (no negative
        // lead-in) so the waterfall grows right from the left edge instead of
        // sliding leftward from a from-here offset.
        // Also use the waterfall's total duration (which grows indefinitely) instead
        // of the file's duration (which is capped at ~10s by the circular buffer trim).
        let is_live = state.live_view_shown();
        let effective_duration = if is_live {
            crate::canvas::live_waterfall::total_columns() as f64 * time_res
        } else {
            duration
        };
        let effective_here = here_fraction.filter(|_| !is_live);
        let clamped = viewport::clamp_scroll_for_mode(
            scroll,
            effective_duration,
            visible_time,
            effective_here,
        );
        if (clamped - scroll).abs() > f64::EPSILON {
            state.view.scroll_offset().set(clamped);
        }
    });

    // Sync focus_stack → band_ff_freq_lo/hi + hfr_enabled output signals.
    // The output signals are clamped to the active Nyquist (mic SR/2 when
    // listening/recording, current file's max_freq otherwise) so the band
    // can never exceed what the source can resolve. This keeps downstream
    // Effects (B, C, D in hfr_switch) working unchanged.
    //
    // We re-run when any input to the clamp changes: focus_stack itself,
    // current_file_index (file's Nyquist), mic_sample_rate (mic's Nyquist),
    // and whether the mic is heard or recording (which selects between them).
    // Also when a drag of the band ends: `listen::sync_with_band` waits for
    // that.
    Effect::new(move |_| {
        let _ = state.band_ff_in_drag();
        let _ = state.viewmode.focus_stack().get();
        let _ = state.library.current_index().get();
        let _ = state.mic.sample_rate().get();
        let _ = state.hearing_live();
        let _ = state.recording_now();
        state.resync_focus_outputs();
    });

    // Keep annotation-driven BandFF in sync regardless of whether selection happened
    // from the sidebar or directly on the canvas.
    Effect::new(move |_| {
        let _ = state.library.current_index().get();
        let _ = state.annotations.auto_focus().get();
        let _ = state.annotations.selected_ids().get();
        let _ = state.annotations.store().get();
        state.sync_annotation_auto_focus();
    });

    // The view of a picture of pitch-shifted audio (XForm with PS),
    // which fills only the bottom of the recording's range. `None` in every
    // other state.
    let heard_view = Memo::new(move |_| crate::heard_axis::heard_view(&state));

    // Per-file vertical zoom: on file switch, load the new file's stored
    // min/max_display_freq into the global signals. New files have None,
    // so they default to full range rather than inheriting the previous file.
    //
    // While the picture is of pitch-shifted audio the view is set to
    // `heard_view` instead: once when that state is entered, and again when
    // the factor or the file changes. Leaving the state loads the file's
    // stored range, which the Effect below left alone meanwhile.
    Effect::new(move |_| {
        let idx = state.library.current_index().get();
        crate::scenes::apply::leave_if_file_left(state);
        let (min, max) = if let Some(view) = heard_view.get() {
            (Some(0.0), Some(view.top_hz))
        } else if let Some(i) = idx {
            state.library.files().with_untracked(|files| {
                files
                    .get(i)
                    .map(shown_display_range)
                    .unwrap_or((None, None))
            })
        } else {
            (None, None)
        };
        if state.view.min_display_freq().get_untracked() != min {
            state.view.min_display_freq().set(min);
        }
        if state.view.max_display_freq().get_untracked() != max {
            state.view.max_display_freq().set(max);
        }
    });

    // Persist vertical zoom back to the current file whenever it changes.
    Effect::new(move |_| {
        let min = state.view.min_display_freq().get();
        let max = state.view.max_display_freq().get();
        // An open scene's range is not the file's. After "Close scene and
        // keep these settings" it is, and this runs again.
        if state.scenes.open().get().is_some() {
            return;
        }
        // The view of a picture of pitch-shifted audio, and the user's zoom
        // inside it, are not the file's range: they are not saved to the
        // file or shared with its group.
        if heard_view.get_untracked().is_some() {
            return;
        }
        let idx = state.library.current_index().get_untracked();
        if let Some(i) = idx {
            let needs_write = state.library.files().with_untracked(|files| {
                files
                    .get(i)
                    // Against the range as shown, not as stored: the full
                    // range shown in place of one above this file's top
                    // frequency is not a change, and saving it would wipe the
                    // range of the higher-rate file it is shared with.
                    .map(|f| shown_display_range(f) != (min, max))
                    .unwrap_or(false)
            });
            if needs_write {
                // Vertical zoom is a VIEWPORT setting: it follows the MULTITRACK
                // group (simultaneous channels of one recording → same frequency
                // content of interest), so switching tracks keeps the same window.
                // An original and its denoised copy share it too.
                // [cross-file state-scoping model]
                let mt_members = state.share_members(crate::scope::Setting::VerticalRange, i);
                state.library.files().update(|files| {
                    for &j in &mt_members {
                        if let Some(f) = files.get_mut(j) {
                            f.min_display_freq = min;
                            f.max_display_freq = max;
                        }
                    }
                });
            }
        }
    });

    // Measure each selected file's noise floor once, for the Auto range.
    Effect::new(move |_| state.measure_current_noise_floor());

    // Resolve display filter modes → effective display_* booleans.
    // When the DSP panel is enabled, the per-stage modes drive the existing
    // display_auto_gain / display_eq / display_noise_filter signals.
    Effect::new(move |_| {
        let enabled = state.display.xform_enabled().get();
        if !enabled {
            // Reset all display processing signals when DSP is off
            state.display.transform().set(false);
            state.display.eq().set(false);
            state.display.noise_filter().set(false);
            state.display.auto_gain().set(false);
            state.display.gain_boost().set(0.0);
            state.display.decimate_effective().set(0);
            return;
        }

        // EQ, noise (notch + spectral subtraction) and transform
        let stages = resolve_display_stages(&state);
        let xform_on = stages.mode;
        state.display.eq().set(stages.pass);
        state.display.noise_filter().set(stages.noise_filter());
        state.display.transform().set(xform_on);

        // Gain — compute display_gain_boost (dB) and display_auto_gain
        let gain_filter = state.display.filter_gain().get();
        let (gain_auto, boost) = match gain_filter {
            DisplayFilterMode::Off => (false, 0.0),
            DisplayFilterMode::Auto => {
                // Peak-normalize: boost quiet files so peak → −3 dBFS
                let auto_db = state.compute_auto_gain() as f32;
                (true, auto_db)
            }
            DisplayFilterMode::Same => {
                // Mirror whatever the playback gain pipeline does
                let manual = state.gain.db().get() as f32;
                match state.gain.mode().get() {
                    GainMode::Off => (false, 0.0),
                    GainMode::Manual => (false, manual),
                    GainMode::AutoPeak => {
                        let auto_db = state.compute_auto_gain() as f32;
                        (true, auto_db + manual)
                    }
                    GainMode::Adaptive => {
                        let auto_db = state.compute_auto_gain() as f32;
                        (true, auto_db + manual)
                    }
                }
            }
            DisplayFilterMode::Custom => (false, 0.0), // manual slider control
        };
        state.display.auto_gain().set(gain_auto);
        state.display.gain_boost().set(boost);

        // When Gain is Off, zero out the display gain offset
        if gain_filter == DisplayFilterMode::Off {
            state.spect.gain_db().set(0.0);
        }

        // Decimation — resolve effective target rate (0 = no decimation)
        let decim_rate = match state.display.filter_decimate().get() {
            DisplayFilterMode::Off => 0,
            DisplayFilterMode::Auto => {
                // Only decimate when xform display is active
                if xform_on {
                    44100
                } else {
                    0
                }
            }
            DisplayFilterMode::Same => {
                // Decimate to browser's native output sample rate so Web Audio doesn't resample
                let bsr = state.display.browser_sample_rate().get();
                if bsr > 0 {
                    bsr
                } else {
                    0
                }
            }
            DisplayFilterMode::Custom => state.display.decimate_rate().get(),
        };
        // The Resam rates are rates of the audio heard. Under TE the picture
        // is the recording's own, so the target becomes the recording rate
        // that is heard at that rate (48 kHz heard is 480 kHz at ×10).
        let decim_rate = if xform_on {
            crate::heard_axis::resample_target_in_recording(&state, decim_rate)
        } else {
            decim_rate
        };
        state.display.decimate_effective().set(decim_rate);
    });

    // (Auto-zoom Effect removed — decimation now controls the frequency axis via sample rate)

    // Auto-learn display noise floor when NR is Auto/Custom and a file is loaded.
    // Re-triggers when file changes or NR mode changes to Auto/Custom.
    {
        let learning: RwSignal<bool> = RwSignal::new(false);
        Effect::new(move |_| {
            let nr_mode = state.display.filter_nr().get();
            let enabled = state.display.xform_enabled().get();
            let file_idx = state.library.current_index().get();
            // `channel_choice::choose` clears the floor of the channels chosen
            // before.
            let channel_view = state.viewmode.channel_view().get();
            // Only auto-learn when DSP is enabled and NR is Auto or Custom
            if !enabled || !matches!(nr_mode, DisplayFilterMode::Auto | DisplayFilterMode::Custom) {
                return;
            }
            // Already have a floor for this file? Skip.
            if state.display.auto_noise_floor().get_untracked().is_some() {
                return;
            }
            if learning.get_untracked() {
                return;
            }
            let files = state.library.files().get_untracked();
            let Some(idx) = file_idx else {
                return;
            };
            let Some(file) = files.get(idx).cloned() else {
                return;
            };

            learning.set(true);
            let sample_rate = file.audio.sample_rate;
            // Learn from the first LEARN_SECS. The floor is a median, so calls
            // in the stretch do not raise it unless they fill over half of it,
            // which a 0.5 s stretch at the start of a bat pass often did.
            // Reuse the samples in memory: the mono mix, or the channels
            // chosen of a file with more than 2.
            let view = file.audio.source.measured_view(channel_view);
            let in_memory = file.audio.samples_of(view);
            let learn_secs = crate::dsp::spectral_sub::LEARN_SECS;
            let needed = (learn_secs * sample_rate as f64).ceil() as usize;
            let slice_len = needed.min(in_memory.len());
            let mut samples = in_memory[..slice_len].to_vec();
            let dc_target = crate::canvas::display_dc::DcTarget::of(&file);
            let source = file.audio.source.clone();

            wasm_bindgen_futures::spawn_local(async move {
                crate::canvas::tile_cache::yield_to_browser().await;
                // Learn from what the display draws: without the file's
                // offset. Otherwise the floor's lowest bin holds the offset
                // and darkens the display's now-quiet lowest row to black.
                let dc = crate::canvas::display_dc::offset(dc_target, source.as_ref(), view)
                    .await
                    .unwrap_or(0.0);
                crate::canvas::display_dc::subtract_dc(&mut samples, dc);
                let floor = crate::dsp::spectral_sub::learn_noise_floor_async(
                    &samples,
                    sample_rate,
                    learn_secs,
                    crate::canvas::tile_cache::yield_to_browser,
                )
                .await;
                if let Some(f) = floor {
                    state.display.auto_noise_floor().set(Some(f));
                }
                learning.set(false);
            });
        });
    }

    // Clear display auto noise floor when file changes.
    {
        // By id: a file's place in the list changes when another one is closed.
        let prev_file: std::cell::Cell<Option<u64>> = std::cell::Cell::new(None);
        Effect::new(move |_| {
            state.library.current_index().track();
            let file = state.current_file_id();
            if file != prev_file.get() {
                prev_file.set(file);
                state.display.auto_noise_floor().set(None);
            }
        });
    }

    // Save/restore per-file settings (gain, noise filter) when switching files.
    // Files in the same sequence group share settings.
    // Also resets HFR to OFF for each new file.
    //
    // We pin the "previous file" to its STABLE `LoadedFile.id`, not its
    // positional index: `remove_file_at` shifts indices (and so changes
    // `current_index`'s value) without changing WHICH file is current. Keying on
    // the index would mistake such a reindex for a switch and (a) save the
    // current globals onto a now-shifted neighbour, (b) discard the current
    // file's unsaved edits, and (c) reset its HFR/focus/annotation selection.
    {
        let prev_id: std::cell::Cell<Option<u64>> = std::cell::Cell::new(None);
        Effect::new(move |_| {
            let new_idx = state.library.current_index().get();
            crate::scenes::apply::leave_if_file_left(state);
            let new_id = new_idx.and_then(|i| {
                state
                    .library
                    .files()
                    .with_untracked(|f| f.get(i).map(|lf| lf.id))
            });

            let old_id = prev_id.get();
            prev_id.set(new_id);

            // Same file (incl. a pure reindex from removing some OTHER file):
            // nothing to save or restore.
            if old_id == new_id {
                return;
            }

            // (No gain swap here anymore: HFR is global and the gain is stored in
            // a fixed off/hfr orientation, so from_state/apply_to_state keep it
            // ear-safe under any HFR state.)

            // Resolve the outgoing file's CURRENT index by id (it may have
            // shifted; `None` means it was removed → nothing to save).
            let old_oi = old_id.and_then(|oid| {
                state
                    .library
                    .files()
                    .with_untracked(|f| f.iter().position(|lf| lf.id == oid))
            });

            // Save current settings (gain + noise settings) to the outgoing file
            // and its SEQUENTIAL group. These are AUDIO-CHARACTER settings: they
            // follow consecutive recordings from the same mic/session, NOT the
            // simultaneous channels of a multitrack recording (which have their
            // own levels/noise). An original and its denoised copy share the
            // gain but not the noise settings, so the two halves are written to
            // their own sets of files. [cross-file state-scoping model]
            if let Some(oi) = old_oi {
                let settings = FileSettings::from_state(&state);
                let groups = state.file_groups_untracked();
                let gain_members =
                    crate::scope::share_members(crate::scope::Setting::Gain, &groups, oi);
                let noise_members =
                    crate::scope::share_members(crate::scope::Setting::NoiseFilters, &groups, oi);
                state.library.files().update(|files| {
                    for &i in &gain_members {
                        if let Some(f) = files.get_mut(i) {
                            f.settings.set_gain_from(&settings);
                        }
                    }
                    for &i in &noise_members {
                        if let Some(f) = files.get_mut(i) {
                            f.settings.set_noise_filters_from(&settings);
                        }
                    }
                });
            }

            // Whether the incoming file shares `setting` with the outgoing one.
            let shares = |setting: crate::scope::Setting| match (old_oi, new_idx) {
                (Some(oi), Some(ni)) => state.share_members(setting, oi).contains(&ni),
                _ => false,
            };

            // A file that does not share the playhead opens stopped, with the
            // playhead at the start. Stopping comes before the outgoing
            // file's scroll is saved below: Stop puts the scroll back where
            // it was before Play, and that is the position to save. Left
            // playing, the audio carried on in the new file from the old
            // file's position, the view followed it, and the end of playback
            // then moved the new file to the old file's scroll position.
            if !shares(crate::scope::Setting::Playhead) {
                playback::stop_any(&state);
                state.playback.playhead_time().set(0.0);
                state.playback.last_start().set(None);
                state.playback.stop_returns_to().set(None);
            }

            // The selection is a time and frequency range in the outgoing
            // file. Each file has its own, shared with the files that show
            // the same recording at the same place (another channel, or the
            // denoised copy). Store the outgoing file's (to it and those
            // files) and bring back the incoming file's. A file shown for
            // the first time has none: the outgoing file's would be a box
            // left over from a different file, and Play would start from it.
            if let Some(oi) = old_oi {
                let members = state.share_members(crate::scope::Setting::Selection, oi);
                let ids = state.library.files().with_untracked(|files| {
                    members
                        .iter()
                        .filter_map(|&j| files.get(j).map(|f| f.id))
                        .collect::<Vec<u64>>()
                });
                let selection = state.interaction.selection().get_untracked();
                state.library.per_file_view().update(|m| {
                    for id in ids {
                        m.entry(id).or_default().selection = selection.clone();
                    }
                });
            }
            let incoming_selection = new_id.and_then(|nid| {
                state
                    .library
                    .per_file_view()
                    .with_untracked(|m| m.get(&nid).and_then(|s| s.selection.clone()))
            });
            state.interaction.selection().set(incoming_selection);

            // Genuine switch: clear the annotation selection (its focus override
            // is cleared below by the focus reset — note we do NOT call
            // pop_annotation_ff(), which would disable the now-global HFR), and
            // save the outgoing file's sidecar.
            state.annotations.selected_ids().set(Vec::new());
            if let Some(oi) = old_oi {
                crate::opfs::save_annotations(state, oi);
            }

            // The user's MANUAL focus RANGE is PerFile, shared only between an
            // original and its denoised copy: save the outgoing file's (to it
            // and the files it shares with), restore the incoming file's. Override layers
            // (bat-book / annotation) are transient — they follow the live
            // selection — so they're cleared on switch, not persisted. The HFR
            // MODE (on/off + saved playback/bandpass) is GLOBAL and persists.
            // [state-scoping: focus + HFR-global]
            if let Some(oid) = old_id {
                let (user_range, before_peak) = state
                    .viewmode
                    .focus_stack()
                    .with_untracked(|s| (s.user_range(), s.before_peak().cloned()));
                // `oid` itself is saved even if the file was removed.
                let mut focus_ids = vec![oid];
                if let Some(oi) = old_oi {
                    let members = state.share_members(crate::scope::Setting::FocusSelections, oi);
                    state.library.files().with_untracked(|files| {
                        focus_ids
                            .extend(members.iter().filter_map(|&j| files.get(j).map(|f| f.id)));
                    });
                }
                state.library.per_file_view().update(|m| {
                    for id in focus_ids {
                        m.entry(id).or_default().focus = Some(crate::state::FocusSnapshot {
                            user_range,
                            overrides: Vec::new(),
                            before_peak: before_peak.clone(),
                        });
                    }
                });
            }
            let incoming = new_id.and_then(|nid| {
                state.library.per_file_view().with_untracked(|m| {
                    m.get(&nid)
                        .and_then(|s| s.focus.as_ref())
                        .map(|f| (f.user_range, f.before_peak.clone()))
                })
            });
            let (incoming_range, incoming_before) =
                incoming.unwrap_or((crate::focus_stack::FocusRange::inactive(), None));
            // Keep the HFR mode (global); set the per-file user range and clear
            // the transient override layers.
            state.viewmode.focus_stack().update(|s| {
                s.set_focus_selections(incoming_range, Vec::new());
                s.set_before_peak(incoming_before);
            });
            // Re-derive the effective BandFF band for the new file's focus (and
            // keep the viewmode `hfr_enabled` mirror in sync).
            state.sync_focus_outputs();

            // Horizontal scroll is a VIEWPORT setting: PerFile, shared across the
            // MULTITRACK group (switch channels → stay at the same place) and
            // between an original and its denoised copy. Save the
            // outgoing file's position to it + its multitrack members; restore the
            // incoming file's, or reset to the start for a fresh/unrelated file.
            // (zoom_level is snapshotted too but kept global for now — deferred.)
            // [cross-file state-scoping: view position]
            if let Some(oi) = old_oi {
                let pos = crate::state::ViewPos {
                    scroll_offset: state.view.scroll_offset().get_untracked(),
                    zoom_level: state.view.zoom_level().get_untracked(),
                };
                let members = state.share_members(crate::scope::Setting::HorizontalScroll, oi);
                let mt_ids = state.library.files().with_untracked(|files| {
                    members
                        .iter()
                        .filter_map(|&j| files.get(j).map(|f| f.id))
                        .collect::<Vec<u64>>()
                });
                state.library.per_file_view().update(|m| {
                    for id in mt_ids {
                        m.entry(id).or_default().view = Some(pos);
                    }
                });
            }
            let incoming_view = new_id.and_then(|nid| {
                state
                    .library
                    .per_file_view()
                    .with_untracked(|m| m.get(&nid).and_then(|s| s.view))
            });
            state
                .view
                .scroll_offset()
                .set(incoming_view.map(|v| v.scroll_offset).unwrap_or(0.0));

            // The Back/Forward history and the bookmarks hold times in the
            // outgoing file. Each file has its own, shared with the files that
            // share its scroll position. Store the outgoing file's (to it and
            // those files) and bring back the incoming file's; a file shown
            // for the first time starts with none. Every way of changing the
            // open file comes through here, so none of them clears these.
            if let Some(oi) = old_oi {
                let ids_sharing = |setting: crate::scope::Setting| -> Vec<u64> {
                    let members = state.share_members(setting, oi);
                    state.library.files().with_untracked(|files| {
                        members
                            .iter()
                            .filter_map(|&j| files.get(j).map(|f| f.id))
                            .collect()
                    })
                };
                let history_ids = ids_sharing(crate::scope::Setting::ViewHistory);
                let bookmark_ids = ids_sharing(crate::scope::Setting::Bookmarks);
                let history = crate::state::ViewHistory {
                    entries: state.viewmode.nav_history().get_untracked(),
                    index: state.viewmode.nav_index().get_untracked(),
                };
                let bookmarks = state.viewmode.bookmarks().get_untracked();
                state.library.per_file_view().update(|m| {
                    for id in history_ids {
                        m.entry(id).or_default().history = history.clone();
                    }
                    for id in bookmark_ids {
                        m.entry(id).or_default().bookmarks = bookmarks.clone();
                    }
                });
            }
            let (history, bookmarks) = new_id
                .and_then(|nid| {
                    state.library.per_file_view().with_untracked(|m| {
                        m.get(&nid)
                            .map(|s| (s.history.clone(), s.bookmarks.clone()))
                    })
                })
                .unwrap_or_default();
            state.viewmode.nav_history().set(history.entries);
            state.viewmode.nav_index().set(history.index);
            state.viewmode.bookmarks().set(bookmarks);
            // (No HFR-exit reset on switch anymore: HFR is global, so playback
            // mode + bandpass persist; the per-file vertical-range Effect restores
            // min/max_display_freq.)

            // Restore settings from the incoming file (single restore boundary).
            if let Some(ni) = new_idx {
                let settings = state
                    .library
                    .files()
                    .with_untracked(|files| files.get(ni).map(|f| f.settings.clone()));
                if let Some(s) = settings {
                    s.apply_to_state(&state);
                }
            }

            // The playhead is shared by the channels of one recording, and by
            // an original and its denoised copy: if audio is playing, carry
            // on from the same position in the incoming file, so they can be
            // compared by ear. (Any other switch stopped playback above.)
            if state.playback.is_playing().get_untracked()
                && shares(crate::scope::Setting::Playhead)
            {
                playback::schedule_replay_live(&state);
            }

            // A closed file's stored view state is dropped.
            if let (Some(oid), None) = (old_id, old_oi) {
                state.library.per_file_view().update(|m| {
                    m.remove(&oid);
                });
            }

            // `scroll_offset` now belongs to the incoming file.
            view_file.set(new_id);
            VIEW_FILE.set(new_id);
        });
    }

    crate::scenes::watch::install(state);

    // Auto-save annotations to OPFS (browser) or central store (Tauri) when dirty.
    Effect::new(move |_| {
        let dirty = state.annotations.dirty().get();
        if !dirty {
            return;
        }
        state.annotations.dirty().set(false);
        let idx = match state.library.current_index().get_untracked() {
            Some(i) => i,
            None => return,
        };
        crate::opfs::save_annotations(state, idx);
    });

    // Whether the element with the focus got it from the keyboard (Tab) and not
    // from a click. Read when it gets the focus, because :focus-visible is also
    // true for a clicked element once a key is pressed.
    let focused_by_key = std::rc::Rc::new(std::cell::Cell::new(false));
    {
        let focused_by_key = focused_by_key.clone();
        let on_focus =
            Closure::<dyn Fn(web_sys::FocusEvent)>::new(move |ev: web_sys::FocusEvent| {
                let el = ev
                    .target()
                    .and_then(|t| t.dyn_into::<web_sys::Element>().ok());
                let by_key = el.is_some_and(|el| el.matches(":focus-visible").unwrap_or(true));
                focused_by_key.set(by_key);
            });
        let _ = web_sys::window()
            .unwrap()
            .add_event_listener_with_callback("focusin", on_focus.as_ref().unchecked_ref());
        on_focus.forget();
    }

    // Global keyboard shortcut: Space = play/pause
    let state_kb = state;
    let handler =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            // Desktop app: Ctrl with = / - / 0 zooms the page, also from a text box.
            if crate::page_zoom::handle_key(&ev) {
                return;
            }
            // While a dialog (a Modal) is open the shortcuts below do nothing.
            // The Modal closes itself on Escape (components/modal.rs).
            if crate::components::modal::any_open() {
                return;
            }
            // Ignore if focus is on an input/select/textarea
            if let Some(target) = ev.target() {
                if let Ok(el) = target.dyn_into::<web_sys::HtmlElement>() {
                    let tag = el.tag_name();
                    let key = ev.key();
                    let input_uses_key = match el.get_attribute("type").as_deref() {
                        // A slider has no use for Space and Escape, so they still
                        // play and close the menu after a slider is dragged.
                        Some("range") => !matches!(key.as_str(), " " | "Escape"),
                        // Space ticks a checkbox reached with Tab. After a
                        // click on a checkbox, Space plays.
                        Some("checkbox") => key == " " && focused_by_key.get(),
                        _ => true,
                    };
                    if (tag == "INPUT" && input_uses_key) || tag == "SELECT" || tag == "TEXTAREA" {
                        return;
                    }
                }
            }
            // While recording or listening live, Space stops the recording, or
            // else the listening, and never starts playback (one sound at a
            // time: Play is off while listening).
            if ev.key() == " " && state_kb.sound_in_untracked() {
                ev.prevent_default();
                let st = state_kb;
                wasm_bindgen_futures::spawn_local(async move {
                    if st.recording_now_untracked() {
                        microphone::toggle_record(&st).await;
                    } else {
                        microphone::toggle_listen(&st).await;
                    }
                });
            } else if ev.key() == " " {
                ev.prevent_default();
                let st = state_kb;
                let rule = || off::play(st, st.playback.is_playing().get());
                if !off::key_refused(st, ".play-main-btn", rule) {
                    playback::toggle_play(&st);
                }
            }
            if (ev.key() == "l" || ev.key() == "L")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                ev.prevent_default();
                let st = state_kb;
                if !off::key_refused(st, ".listen-btn", || off::listen(st)) {
                    wasm_bindgen_futures::spawn_local(async move {
                        microphone::toggle_listen(&st).await;
                    });
                }
            }
            if (ev.key() == "r" || ev.key() == "R")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                ev.prevent_default();
                let st = state_kb;
                if !off::key_refused(st, ".rec-btn", || off::record(st)) {
                    wasm_bindgen_futures::spawn_local(async move {
                        microphone::toggle_record(&st).await;
                    });
                }
            }
            if (ev.key() == "h" || ev.key() == "H")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                ev.prevent_default();
                state_kb.viewmode.hfr_enabled().update(|v| *v = !*v);
            }
            if (ev.key() == "b" || ev.key() == "B")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                ev.prevent_default();
                state_kb.bat_book.open().update(|v| *v = !*v);
            }
            // D = switch between a recording and its denoised copy.
            if (ev.key() == "d" || ev.key() == "D")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
                && state_kb.denoise_partner_untracked().is_some()
            {
                ev.prevent_default();
                state_kb.flip_denoise_pair();
            }
            // M = add a mark at the time beside the play controls. Shift+M = a
            // marker annotation there.
            if (ev.key() == "m" || ev.key() == "M")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                // If something else wants the key (label editor, etc.), skip.
                if state_kb.annotations.editing().get_untracked() {
                    return;
                }
                ev.prevent_default();
                if ev.shift_key() {
                    let t = playback::position(&state_kb);
                    crate::components::overflow_menu::add_marker_at_time(&state_kb, t);
                } else if !off::key_refused(state_kb, ".mark-btn", || off::no_recording(state_kb)) {
                    crate::marks::add(&state_kb);
                }
            }
            // Q = toggle frequency bounds on current selection or selected annotations (region ↔ segment)
            if (ev.key() == "q" || ev.key() == "Q")
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
            {
                if state_kb.toggle_q_freq_bounds() {
                    ev.prevent_default();
                }
            }
            // Ctrl+Z / Cmd+Z = Undo, Ctrl+Shift+Z / Cmd+Shift+Z / Ctrl+Y = Redo
            if (ev.key() == "z" || ev.key() == "Z")
                && (ev.ctrl_key() || ev.meta_key())
                && !ev.alt_key()
            {
                ev.prevent_default();
                if ev.shift_key() {
                    state_kb.redo_annotations();
                } else {
                    state_kb.undo_annotations();
                }
            }
            if ev.key() == "y"
                && (ev.ctrl_key() || ev.meta_key())
                && !ev.shift_key()
                && !ev.alt_key()
            {
                ev.prevent_default();
                state_kb.redo_annotations();
            }
            // Home = To start.
            if ev.key() == "Home" && !ev.ctrl_key() && !ev.meta_key() && !ev.shift_key() {
                ev.prevent_default();
                let rule = || off::start_playback(state_kb);
                if !off::key_refused(state_kb, ".to-start-btn", rule) {
                    playback::go_to_start(&state_kb);
                }
            }
            // Navigation: arrow keys, PgUp/PgDn, Ctrl+Home/End
            let is_ctrl = ev.ctrl_key() || ev.meta_key();
            let nav_action = match ev.key().as_str() {
                "ArrowLeft" | "ArrowRight" => Some(ev.key()),
                "PageUp" | "PageDown" => Some(ev.key()),
                "Home" | "End" if is_ctrl => Some(ev.key()),
                _ => None,
            };
            if let Some(key) = nav_action {
                ev.prevent_default();
                let files = state_kb.library.files().get_untracked();
                let timeline = state_kb.timeline.active().get_untracked();
                let (time_res, duration) = if let Some(ref tl) = timeline {
                    let tr = tl
                        .primary_segment()
                        .and_then(|s| files.get(s.file_index))
                        .map(|f| f.spectrogram.time_resolution)
                        .unwrap_or(1.0);
                    (tr, tl.total_duration_secs)
                } else {
                    let idx = state_kb
                        .library
                        .current_index()
                        .get_untracked()
                        .unwrap_or(0);
                    match files.get(idx) {
                        Some(file) => (file.spectrogram.time_resolution, file.audio.duration_secs),
                        None => (1.0, 0.0),
                    }
                };
                {
                    let zoom = state_kb.view.zoom_level().get_untracked();
                    let canvas_w = state_kb.viewmode.spectrogram_canvas_width().get_untracked();
                    let visible_time = viewport::visible_time(canvas_w, zoom, time_res);
                    let here_fraction = state_kb.here_fraction_untracked();
                    let (_min_scroll, max_scroll) =
                        viewport::scroll_bounds_for_mode(duration, visible_time, here_fraction);
                    let new_scroll = match key.as_str() {
                        "Home" => viewport::clamp_scroll_for_mode(
                            0.0,
                            duration,
                            visible_time,
                            here_fraction,
                        ),
                        "End" => max_scroll,
                        "ArrowLeft" => viewport::clamp_scroll_for_mode(
                            state_kb.view.scroll_offset().get_untracked() - visible_time * 0.2,
                            duration,
                            visible_time,
                            here_fraction,
                        ),
                        "ArrowRight" => viewport::clamp_scroll_for_mode(
                            state_kb.view.scroll_offset().get_untracked() + visible_time * 0.2,
                            duration,
                            visible_time,
                            here_fraction,
                        ),
                        "PageUp" => viewport::clamp_scroll_for_mode(
                            state_kb.view.scroll_offset().get_untracked() - visible_time * 0.8,
                            duration,
                            visible_time,
                            here_fraction,
                        ),
                        "PageDown" => viewport::clamp_scroll_for_mode(
                            state_kb.view.scroll_offset().get_untracked() + visible_time * 0.8,
                            duration,
                            visible_time,
                            here_fraction,
                        ),
                        _ => state_kb.view.scroll_offset().get_untracked(),
                    };
                    state_kb.suspend_follow();
                    state_kb.view.scroll_offset().set(new_scroll);
                }
            }
            if ev.key() == "Escape" {
                // An open toolbar menu (Channel, View, HFR and the others).
                if state_kb.panels.layer_panel_open().get_untracked().is_some() {
                    state_kb.panels.layer_panel_open().set(None);
                    return;
                }
                if state_kb.bat_book.info_open().get_untracked() {
                    state_kb.bat_book.info_open().set(false);
                    return;
                }
                if state_kb.sound_in_untracked() {
                    microphone::stop_all(&state_kb);
                }
            }
            // Backtick: activate clean view (hide overlays)
            if ev.key() == "`"
                && !ev.ctrl_key()
                && !ev.meta_key()
                && !ev.alt_key()
                && !state_kb.viewmode.clean_view().get_untracked()
            {
                state_kb.viewmode.clean_view().set(true);
            }
        });
    let window = web_sys::window().unwrap();
    let _ = window.add_event_listener_with_callback("keydown", handler.as_ref().unchecked_ref());
    handler.forget();

    // Keyup handler: release clean view on backtick release
    let state_ku = state;
    let keyup_handler =
        Closure::<dyn Fn(web_sys::KeyboardEvent)>::new(move |ev: web_sys::KeyboardEvent| {
            if ev.key() == "`" {
                state_ku.viewmode.clean_view().set(false);
            }
        });
    let _ =
        window.add_event_listener_with_callback("keyup", keyup_handler.as_ref().unchecked_ref());
    keyup_handler.forget();

    // Reset clean view if window loses focus (so it doesn't stick)
    let state_blur = state;
    let blur_handler = Closure::<dyn Fn()>::new(move || {
        state_blur.viewmode.clean_view().set(false);
    });
    let _ = window.add_event_listener_with_callback("blur", blur_handler.as_ref().unchecked_ref());
    blur_handler.forget();

    // Update is_mobile and sideways reactively on window resize.
    // On resize, layout is driven by the viewport's width, or its height on a
    // phone held sideways — the UA-based mobile detection only matters for the
    // initial load (before any resize events).
    {
        let state_resize = state;
        let on_resize = Closure::<dyn Fn()>::new(move || {
            let mobile = crate::state::is_mobile_viewport();
            let was_mobile = state_resize.status.is_mobile().get_untracked();
            let sideways = crate::state::is_sideways_phone();
            if sideways != state_resize.status.sideways().get_untracked() {
                state_resize.status.sideways().set(sideways);
            }
            if mobile != was_mobile {
                state_resize.status.is_mobile().set(mobile);
                if mobile {
                    // Switching to mobile: collapse sidebars (they become
                    // overlays), but keep Files open while no recording is
                    // open, as at start.
                    let empty = state_resize
                        .library
                        .current_index()
                        .get_untracked()
                        .is_none()
                        && state_resize
                            .timeline
                            .active()
                            .with_untracked(|t| t.is_none());
                    state_resize.panels.left_collapsed().set(!empty);
                    state_resize.panels.right_collapsed().set(true);
                } else {
                    // Switching to desktop: show left sidebar by default
                    state_resize.panels.left_collapsed().set(false);
                }
            }
        });
        let _ =
            window.add_event_listener_with_callback("resize", on_resize.as_ref().unchecked_ref());
        on_resize.forget();
    }

    // Files sidebar follows whether a recording is open. With none open
    // (at start, or after the last file is closed) it opens on every screen
    // size, since files are opened from it. On a phone or tablet it is an
    // overlay over the recording, so it closes when a recording opens, and it
    // does not cover a menu in use: choosing "None" in the Mic menu ends
    // listening, and with it the live recording.
    Effect::new(move |was_empty: Option<bool>| {
        let empty = state.no_recording_open();
        let mobile = state.status.is_mobile().get_untracked();
        let in_menu = mobile && state.panels.layer_panel_open().get_untracked().is_some();
        if empty && was_empty != Some(true) && !in_menu {
            state.panels.left_collapsed().set(false);
            if mobile {
                state.panels.right_collapsed().set(true);
            }
        } else if !empty && was_empty == Some(true) && mobile {
            state.panels.left_collapsed().set(true);
        }
        empty
    });

    let grid_style = move || {
        if state.status.sideways().get() {
            // The column of buttons (style.css: .app.sideways), then the rest.
            "grid-template-columns: var(--side-w) minmax(0, 1fr); grid-template-rows: auto minmax(0, 1fr)"
                .to_string()
        } else if state.status.is_mobile().get() {
            // Sidebars are position:fixed overlays, so single column for main content
            "grid-template-columns: 1fr; grid-template-rows: auto 1fr".to_string()
        } else {
            let left = if state.panels.left_collapsed().get() {
                0
            } else {
                state.panels.left_width().get() as i32
            };
            let right = if state.panels.right_collapsed().get() {
                0
            } else {
                state.panels.right_width().get() as i32
            };
            format!(
                "grid-template-columns: {}px 1fr {}px; grid-template-rows: auto 1fr",
                left, right
            )
        }
    };

    // Prevent browser from opening dropped files (navigating away from the app).
    // This also ensures the sidebar drop zone receives drop events reliably.
    {
        let doc = web_sys::window().unwrap().document().unwrap();
        let on_dragover = Closure::<dyn Fn(web_sys::Event)>::new(|ev: web_sys::Event| {
            ev.prevent_default();
        });
        let on_drop = Closure::<dyn Fn(web_sys::Event)>::new(|ev: web_sys::Event| {
            ev.prevent_default();
        });
        let _ =
            doc.add_event_listener_with_callback("dragover", on_dragover.as_ref().unchecked_ref());
        let _ = doc.add_event_listener_with_callback("drop", on_drop.as_ref().unchecked_ref());
        on_dragover.forget();
        on_drop.forget();
    }

    // Live-audio lifecycle across app background/foreground (Page Visibility API).
    // On hide during a live session we snapshot wall-clock + capture + audio-clock
    // state. On show we resume the (possibly OS-suspended) playback context and
    // reset the schedule cursor so listening jumps back to "now" rather than
    // replaying a multi-second backlog — then check whether capture / audible
    // output actually kept flowing while hidden and, if not, surface a one-time
    // battery-optimization hint.
    {
        use std::cell::Cell;
        use std::rc::Rc;

        /// Raise the one-time background-audio guidance hint when capture
        /// (recording) or audible output (listening) demonstrably stalled while
        /// the app was hidden. `het_now`/`het_hide` are the HET AudioContext clock
        /// at show/hide; a frozen clock means audible monitoring was suspended.
        fn maybe_warn_background_throttle(
            state: &AppState,
            wall_hide: f64,
            samples_hide: u64,
            het_now: Option<f64>,
            het_hide: f64,
        ) {
            // Only meaningful on mobile Tauri, and only nag once.
            if !state.is_mobile_app() {
                return;
            }
            if state.dialogs.background_hint_dismissed().get_untracked() {
                return;
            }
            if state.dialogs.background_audio_hint().get_untracked() {
                return;
            }

            let wall_elapsed = (js_sys::Date::now() - wall_hide) / 1000.0;
            // Need a non-trivial interval to judge — avoids false positives on a
            // quick app-switch where throttling never had time to bite.
            if wall_elapsed < 5.0 {
                return;
            }

            let sr = state.mic.sample_rate().get_untracked().max(1) as f64;
            let mut throttled = false;

            // Capture check (recording only — mic_samples_recorded isn't advanced
            // during listen-only): did samples keep pace with wall time?
            if state.recording_now_untracked() {
                let actual = state
                    .mic
                    .samples_recorded()
                    .get_untracked()
                    .saturating_sub(samples_hide) as f64;
                if actual < wall_elapsed * sr * 0.5 {
                    throttled = true;
                }
            }

            // Audible-output check (listening): did the audio clock advance?
            if state.hearing_live_untracked() {
                if let Some(now) = het_now {
                    if now - het_hide < wall_elapsed * 0.5 {
                        throttled = true;
                    }
                }
            }

            if throttled {
                state.dialogs.background_audio_hint().set(true);
            }
        }

        let state_vis = state;
        // (wall_ms_at_hide, recorded_samples_at_hide, het_clock_at_hide)
        let snapshot: Rc<Cell<Option<(f64, u64, f64)>>> = Rc::new(Cell::new(None));
        let doc_vis = web_sys::window().unwrap().document().unwrap();
        let on_visibility = Closure::<dyn Fn()>::new(move || {
            let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
                return;
            };
            let live = state_vis.sound_in_untracked();
            if doc.hidden() {
                if live {
                    let het = crate::audio::mic_backend::het_context_time().unwrap_or(0.0);
                    snapshot.set(Some((
                        js_sys::Date::now(),
                        state_vis.mic.samples_recorded().get_untracked(),
                        het,
                    )));
                } else {
                    snapshot.set(None);
                }
            } else {
                // Capture the audio clock BEFORE resume so it reflects the hidden
                // interval (resume is async and won't have advanced it yet).
                let het_now = crate::audio::mic_backend::het_context_time();
                crate::audio::mic_backend::resume_playback_context();
                if state_vis.hearing_live_untracked() {
                    crate::audio::mic_backend::stop_het_playback();
                }
                if let Some((wall_hide, samples_hide, het_hide)) = snapshot.take() {
                    maybe_warn_background_throttle(
                        &state_vis,
                        wall_hide,
                        samples_hide,
                        het_now,
                        het_hide,
                    );
                }
            }
        });
        let _ = doc_vis.add_event_listener_with_callback(
            "visibilitychange",
            on_visibility.as_ref().unchecked_ref(),
        );
        on_visibility.forget();
    }

    // Tauri: listen for native file drag-drop events (provides real filesystem paths)
    if state.is_tauri {
        let state_drop = state;
        #[derive(serde::Deserialize)]
        struct DragDropPayload {
            paths: Vec<String>,
        }
        #[derive(serde::Deserialize)]
        struct DragDropEvent {
            payload: DragDropPayload,
        }
        let callback = wasm_bindgen::closure::Closure::<dyn FnMut(wasm_bindgen::JsValue)>::new(
            move |ev: wasm_bindgen::JsValue| {
                // Payload shape: { event, payload: { paths: [...], position: {x, y} } }
                let Ok(event) = serde_wasm_bindgen::from_value::<DragDropEvent>(ev) else {
                    return;
                };
                let file_paths = event.payload.paths;
                if file_paths.is_empty() {
                    return;
                }

                log::info!("Tauri drag-drop: {} file(s)", file_paths.len());
                for path in file_paths {
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
                    // Filter to audio-ish extensions
                    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
                    if !matches!(
                        ext.as_str(),
                        "wav" | "w4v" | "flac" | "ogg" | "mp3" | "m4a" | "m4b"
                    ) {
                        log::info!("Skipping non-audio drop: {name}");
                        continue;
                    }
                    let state = state_drop;
                    let load_id = state.loading_start(&name);
                    let name_for_err = name.clone();
                    leptos::task::spawn_local(async move {
                        match crate::components::file_sidebar::load_native_file(
                            path, state, load_id,
                        )
                        .await
                        {
                            Ok(()) => {}
                            Err(e) => {
                                log::error!("Failed to load {}: {}", name_for_err, e);
                                state.show_error_toast(&format!(
                                    "Couldn't open {name_for_err}: {e}"
                                ));
                            }
                        }
                        state.loading_done(load_id);
                    });
                }
            },
        );
        crate::tauri_bridge::tauri_listen("tauri://drag-drop", callback);

        // Expose a global the Android notification "Stop" action calls (via
        // webView.evaluateJavascript from AudioServicePlugin) to tear down live
        // capture cleanly — finalizing/saving the recording and stopping the
        // foreground service. A native push is used (not a JS-timer poll) because
        // the user typically hits this while the app is backgrounded, where JS
        // timers are throttled but evaluateJavascript still runs.
        let state_stop = state;
        let stop_cb = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            log::info!("Native notification: stop capture requested");
            crate::audio::microphone::stop_all(&state_stop);
        });
        if let Some(win) = web_sys::window() {
            let _ = js_sys::Reflect::set(
                &win,
                &wasm_bindgen::JsValue::from_str("__oversampleStopCapture"),
                stop_cb.as_ref().unchecked_ref(),
            );
        }
        stop_cb.forget();
    }

    // Back button (Android/browser): close the dialog on top, or in the phone
    // layout the species card or a sidebar.
    // Registered unconditionally — harmless on desktop, needed if layout switches to mobile.
    {
        let state_back = state;
        let on_popstate = wasm_bindgen::closure::Closure::<dyn Fn(web_sys::Event)>::new(
            move |_: web_sys::Event| {
                if crate::components::modal::back_pressed() {
                    let _ = web_sys::window()
                        .unwrap()
                        .history()
                        .unwrap()
                        .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
                    return;
                }
                if !state_back.status.is_mobile().get_untracked() {
                    return;
                }
                if state_back.bat_book.info_open().get_untracked() {
                    // The species card is on top of everything else.
                    state_back.bat_book.info_open().set(false);
                    let _ = web_sys::window()
                        .unwrap()
                        .history()
                        .unwrap()
                        .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
                } else if !state_back.panels.right_collapsed().get_untracked() {
                    state_back.panels.right_collapsed().set(true);
                    let _ = web_sys::window()
                        .unwrap()
                        .history()
                        .unwrap()
                        .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
                } else if !state_back.panels.left_collapsed().get_untracked() {
                    state_back.panels.left_collapsed().set(true);
                    let _ = web_sys::window()
                        .unwrap()
                        .history()
                        .unwrap()
                        .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
                }
            },
        );
        let _ = window
            .add_event_listener_with_callback("popstate", on_popstate.as_ref().unchecked_ref());
        on_popstate.forget();
        // Push initial history entry so back button has something to pop
        let _ =
            window
                .history()
                .unwrap()
                .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", None);
    }

    // Monitor visualViewport.scale to detect pinch-zoom on mobile browsers.
    // When the user is zoomed in, we set viewport_zoomed so the UI can show a
    // zoom-out button and disable our custom pinch handler.
    {
        let state_vp = state;
        let check_zoom = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
            let vv_obj = js_sys::Reflect::get(
                &js_sys::global(),
                &wasm_bindgen::JsValue::from_str("visualViewport"),
            )
            .ok()
            .filter(|v| !v.is_undefined() && !v.is_null());
            let scale = vv_obj
                .as_ref()
                .and_then(|vv| {
                    js_sys::Reflect::get(vv, &wasm_bindgen::JsValue::from_str("scale")).ok()
                })
                .and_then(|s| s.as_f64())
                .unwrap_or(1.0);
            let zoomed = scale > 1.05;
            // Track visual viewport position for button placement
            if let Some(ref vv) = vv_obj {
                let offset_top =
                    js_sys::Reflect::get(vv, &wasm_bindgen::JsValue::from_str("offsetTop"))
                        .ok()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                let offset_left =
                    js_sys::Reflect::get(vv, &wasm_bindgen::JsValue::from_str("offsetLeft"))
                        .ok()
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0);
                let vp_width = js_sys::Reflect::get(vv, &wasm_bindgen::JsValue::from_str("width"))
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                state_vp.status.visual_viewport_rect().set((
                    offset_top,
                    offset_left,
                    vp_width,
                    scale,
                ));
            }
            let prev = state_vp.status.viewport_zoomed().get_untracked();
            state_vp.status.viewport_zoomed().set(zoomed);
            // Toggle body class so CSS can override touch-action on canvas areas
            if let Some(body) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.body())
            {
                if zoomed {
                    let _ = body.class_list().add_1("viewport-zoomed");
                } else {
                    let _ = body.class_list().remove_1("viewport-zoomed");
                }
            }
            // When zooming back out, clear any stale drag/interaction state so
            // a single touch doesn't get "stuck" acting like a pinch.
            if prev && !zoomed {
                state_vp.interaction.is_dragging().set(false);
                state_vp.interaction.spec_drag_handle().set(None);
                state_vp.annotations.drag_handle().set(None);
            }
        });
        let window = web_sys::window().unwrap();
        if let Ok(vv) =
            js_sys::Reflect::get(&window, &wasm_bindgen::JsValue::from_str("visualViewport"))
        {
            if !vv.is_undefined() && !vv.is_null() {
                // Listen to both "resize" and "scroll" — different platforms fire
                // different events during pinch-zoom gestures.
                let add_fn_val =
                    js_sys::Reflect::get(&vv, &wasm_bindgen::JsValue::from_str("addEventListener"))
                        .ok();
                if let Some(add_fn_val) = add_fn_val {
                    if let Ok(add_fn) = add_fn_val.dyn_into::<js_sys::Function>() {
                        let _ = add_fn.call2(
                            &vv,
                            &wasm_bindgen::JsValue::from_str("resize"),
                            check_zoom.as_ref(),
                        );
                        let _ = add_fn.call2(
                            &vv,
                            &wasm_bindgen::JsValue::from_str("scroll"),
                            check_zoom.as_ref(),
                        );
                    }
                }
            }
        }
        // Also re-check on every touchend — catches cases where visualViewport
        // events are delayed or don't fire (e.g. some Android WebViews).
        {
            let check_ref = check_zoom.as_ref().clone();
            let touchend_cb = wasm_bindgen::closure::Closure::<dyn Fn()>::new(move || {
                // Defer to next frame so the viewport scale has settled
                let check_ref2 = check_ref.clone();
                let _ = web_sys::window()
                    .unwrap()
                    .request_animation_frame(check_ref2.unchecked_ref());
            });
            let _ = window
                .add_event_listener_with_callback("touchend", touchend_cb.as_ref().unchecked_ref());
            touchend_cb.forget();
        }
        check_zoom.forget();
    }

    let app_class = move || {
        if state.status.sideways().get() {
            "app mobile sideways"
        } else if state.status.is_mobile().get() {
            "app mobile"
        } else {
            "app"
        }
    };

    view! {
        <div class=app_class style=grid_style>
            <Toolbar />
            <FileSidebar />
            {move || state.status.is_mobile().get().then(|| view! {
                <div
                    class=move || if !state.panels.left_collapsed().get() || !state.panels.right_collapsed().get() { "sidebar-backdrop open" } else { "sidebar-backdrop" }
                    on:click=move |_| {
                        state.panels.left_collapsed().set(true);
                        state.panels.right_collapsed().set(true);
                    }
                ></div>
            })}
            <MainArea />
            <RightSidebar />
            {move || state.dialogs.xc_browser_open().get().then(|| view! { <XcBrowser /> })}
            {move || state.dialogs.wiki_browser_open().get().then(|| view! { <WikiBrowser /> })}
            {move || state.dialogs.find_recordings_open().get().then(|| view! {
                <crate::components::find_recordings::FindRecordings />
            })}
            {move || state.dialogs.drive_recordings_open().get().then(|| view! {
                <crate::components::drive_recordings::DriveRecordings />
            })}
            <crate::components::close_dialog::CloseDialog />
            <crate::components::surface_3d::Surface3dDialog />
            <crate::components::synth_options::SynthPageDialog />
            <crate::components::hfr_tour::HfrTour />
            <crate::components::off_bubble::OffBubble />
            {cfg!(debug_assertions).then(|| view! {
                <div class="debug-build-banner"
                    title="This is an unoptimised WASM build. It runs slower and can hit spurious panics that don't happen in release builds. Rebuild with `trunk serve --release`."
                >
                    "\u{26A0} DEBUG WASM \u{2014} slow & unstable. Use "
                    <code>"trunk serve --release"</code>
                </div>
            })}
        </div>
    }
}

#[component]
fn MainArea() -> impl IntoView {
    let state = expect_context::<AppState>();
    // The views below are built again when another file is opened. By id: a file's
    // place in the list changes when another one is closed. The live entry has the
    // same id in the next session, so its views are also built again when it gets
    // sound and when its sound is dropped.
    let open_file = Memo::new(move |_| {
        let idx = state.library.current_index().get()?;
        state.library.files().with(|files| {
            files
                .get(idx)
                .map(|f| (f.id, f.status == FileStatus::Empty))
        })
    });
    let has_file = move || open_file.get().is_some() || state.timeline.active().get().is_some();

    // Click/tap anywhere in the main area closes open layer panels (and sidebar on mobile)
    let on_main_click = move |_: web_sys::MouseEvent| {
        state.panels.layer_panel_open().set(None);
        if state.status.is_mobile().get_untracked() {
            state.panels.left_collapsed().set(true);
            state.panels.right_collapsed().set(true);
        }
    };
    // touchstart also closes menus — needed because mobile touch handlers often
    // call preventDefault() which suppresses the synthetic click event
    let on_main_touchstart = move |_: web_sys::TouchEvent| {
        state.panels.layer_panel_open().set(None);
        if state.status.is_mobile().get_untracked() {
            state.panels.left_collapsed().set(true);
            state.panels.right_collapsed().set(true);
        }
    };

    view! {
        <div
            class="main"
            class:scene-open=move || crate::components::scene_bar::is_open(state)
            data-scene-changed=move || crate::components::scene_bar::changed_words(state)
            on:click=on_main_click
            on:touchstart=on_main_touchstart
        >
            <ToastDisplay />
            {move || {
                if has_file() {
                    view! {
                        // The Scenes button, or the open scene's bar.
                        <crate::components::scene_bar::SceneRow/>

                        // View Bar — visualization-layer controls (which view,
                        // which overlays, canvas tool)
                        // and the Hearing Bar — sound-output / DSP controls.
                        // On one line when the window is wide enough for both.
                        <div class="bars-row">
                            <ViewBar />
                            <HearingBar />
                        </div>

                        // Main view (takes remaining space)
                        <div class="main-view">
                            // Show the selected main view
                            {move || match state.viewmode.main_view().get() {
                                MainView::Spectrogram | MainView::Abstract | MainView::Flow | MainView::Resonators => view! { <Spectrogram /> }.into_any(),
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

                            // VU meter — red line on right edge during recording/listening
                            {move || {
                                let recording = state.recording_now();
                                let listening = state.hearing_live();
                                if !recording && !listening { return None; }
                                let level = state.mic.peak_level().get();
                                let height_pct = (level * 100.0).clamp(0.0, 100.0);
                                Some(view! {
                                    <div
                                        class="vu-meter"
                                        style:height=format!("{}%", height_pct)
                                    ></div>
                                })
                            }}

                            <crate::components::pip::PipLayer/>

                            // Floating overlay layer
                            <div class="main-overlays"
                                style:display=move || if state.viewmode.clean_view().get() { "none" } else { "" }
                            >
                                // Unsaved recording banner (web only)
                                {move || {
                                    if state.is_tauri { return None; }
                                    let files = state.library.files().get();
                                    let idx = state.library.current_index().get()?;
                                    let file = files.get(idx)?;
                                    if file.status != FileStatus::Unsaved { return None; }
                                    // The heading shows its upload to Google Drive.
                                    if crate::components::recording_uploads::heading_upload(state).is_some() {
                                        return None;
                                    }
                                    let file_id = file.id;
                                    Some(view! {
                                        <div
                                            class="unsaved-banner"
                                            on:click=move |_| crate::file_status::download_recording(state, file_id)
                                        >
                                            "Unsaved recording \u{2014} click to download"
                                        </div>
                                    })
                                }}
                                <CanvasOverflowMenus />
                                <AnnotationLabelEditor />
                            </div>

                        </div>

                        {move || state.panels.show_status_bar().get().then(|| view! { <AnalysisPanel /> })}
                        // The whole recording, over the play controls that move in it.
                        <OverviewPanel />
                    }.into_any()
                } else {
                    // Mobile: name the toolbar's Files button. The
                    // hint is only for when the Files sidebar has been closed:
                    // while it is open it covers the hint, which then showed
                    // in pieces at its edge.
                    let mobile = state.status.is_mobile().get();
                    let empty_msg = move || {
                        if !mobile {
                            Some(view! { "Drop WAV, FLAC or MP3 files into the sidebar" }.into_any())
                        } else if state.panels.left_collapsed().get() {
                            Some(view! { "Tap Files to load audio files" }.into_any())
                        } else {
                            None
                        }
                    };
                    view! {
                        // The View bar: its Bat book control works without a recording.
                        <div class="bars-row"><ViewBar /></div>
                        <div class="empty-state">
                            {empty_msg}
                        </div>
                    }.into_any()
                }
            }}
            <BottomToolbar />
            // Species card: the species text on phones and in small windows.
            <SpeciesInfoCard />
            <BatBookEffects />

            // Zoom-out button — appears when mobile viewport is pinch-zoomed in.
            // Uses absolute positioning relative to the visual viewport (not
            // position:fixed which anchors to the layout viewport and goes off-screen).
            {move || state.status.viewport_zoomed().get().then(|| {
                let btn_size = 44.0_f64;
                let margin = 10.0_f64;
                view! {
                    <button
                        class="zoom-out-btn"
                        title="Reset zoom"
                        style=move || {
                            let (off_top, off_left, vp_w, _scale) = state.status.visual_viewport_rect().get();
                            let top = off_top + margin;
                            let left = off_left + vp_w - btn_size - margin;
                            format!("top:{top}px;left:{left}px;")
                        }
                        on:click={
                            let state = state.clone();
                            move |_| {
                                // On Tauri (Android), call the native zoom plugin —
                                // it's the only thing that actually works.
                                // Android WebView ignores all JS-side meta viewport /
                                // documentElement.style.zoom tricks for resetting
                                // the visual viewport scale after page load.
                                if state.is_tauri {
                                    wasm_bindgen_futures::spawn_local(async {
                                        use crate::tauri_bridge::tauri_invoke_no_args;
                                        if let Err(e) = tauri_invoke_no_args("plugin:zoom|reset").await {
                                            log::warn!("plugin:zoom|reset failed: {}", e);
                                        }
                                    });
                                    return;
                                }
                                // Web fallback: try meta viewport replace + Chromium
                                // documentElement.style.zoom. These work on desktop
                                // browsers some of the time but are unreliable on
                                // mobile web. (Most users hit this code path through
                                // the Android app, which uses the native plugin above.)
                                let Some(window) = web_sys::window() else { return };
                                let Some(doc) = window.document() else { return };
                                if let Some(html_el) = doc
                                    .document_element()
                                    .and_then(|h| h.dyn_into::<web_sys::HtmlElement>().ok())
                                {
                                    let _ = html_el.style().set_property("zoom", "1");
                                }
                                if let Some(meta) = doc.query_selector("meta[name=viewport]")
                                    .ok().flatten()
                                {
                                    let original = meta.get_attribute("content").unwrap_or_default();
                                    let _ = meta.set_attribute(
                                        "content",
                                        "width=device-width, initial-scale=1, \
                                         maximum-scale=1, user-scalable=no",
                                    );
                                    let meta_clone = meta.clone();
                                    let doc_clone = doc.clone();
                                    let cb = wasm_bindgen::closure::Closure::once(move || {
                                        let _ = meta_clone.set_attribute("content", &original);
                                        if let Some(html_el) = doc_clone
                                            .document_element()
                                            .and_then(|h| h.dyn_into::<web_sys::HtmlElement>().ok())
                                        {
                                            let _ = html_el.style().remove_property("zoom");
                                        }
                                    });
                                    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                                        cb.as_ref().unchecked_ref(), 120,
                                    );
                                    cb.forget();
                                }
                            }
                        }
                    >
                        <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round">
                            <circle cx="11" cy="11" r="8"/>
                            <line x1="21" y1="21" x2="16.65" y2="16.65"/>
                            <line x1="8" y1="11" x2="14" y2="11"/>
                        </svg>
                    </button>
                }
            })}

            // Mic chooser modal (position:fixed, shown when show_mic_chooser is true)
            {move || state.mic.show_chooser().get().then(|| view! {
                <crate::components::mic_chooser::MicChooserModal />
            })}

            // Settings window. Before Privacy Settings, which opens from it
            // and has the same z-index: the later element is drawn on top.
            {move || state.dialogs.settings_open().get().then(|| view! {
                <crate::components::settings_modal::SettingsModal />
            })}

            // Privacy settings modal
            {move || state.dialogs.privacy_settings().get().then(|| view! {
                <crate::components::privacy_settings::PrivacySettingsModal />
            })}

            // "Ready to record" modal
            {move || (state.mic.record_ready_state().get() == crate::state::RecordReadyState::AwaitingConfirmation).then(|| {
                let on_ok = move |_: web_sys::MouseEvent| {
                    let st = state;
                    wasm_bindgen_futures::spawn_local(async move {
                        crate::audio::microphone::confirm_record_start(&st).await;
                    });
                };
                let on_cancel = move |_: web_sys::MouseEvent| {
                    crate::audio::microphone::cancel_record_start(&state);
                };
                // Not a Modal: the R, L and Space keys still work while it
                // shows, and Escape closes the mic (app.rs key handler).
                // Back is Cancel.
                crate::components::modal::close_on_back(Callback::new(move |_| {
                    crate::audio::microphone::cancel_record_start(&state)
                }));
                view! {
                    <div class="modal-overlay" on:click=on_cancel>
                        <div class="modal-dialog" style="width: min(90vw, 340px); text-align: center;" on:click=move |ev: web_sys::MouseEvent| ev.stop_propagation()>
                            <div style="padding: 24px 16px 8px;">
                                <div style="font-size: 16px; font-weight: 600; margin-bottom: 8px;">"Ready to record"</div>
                                <div style="font-size: 13px; color: #aaa; margin-bottom: 16px;">
                                    {move || state.mic.device_info().get().map(|info| info.name.clone()).unwrap_or_else(|| "Microphone".to_string())}
                                    " is ready"
                                </div>
                            </div>
                            <div style="display: flex; gap: 8px; justify-content: center; padding: 8px 16px 16px;">
                                <button class="setting-btn" style="padding: 6px 20px;" on:click=on_cancel>"Cancel"</button>
                                <button class="setting-btn" style="padding: 6px 20px; background: #c44; border-color: #c44; color: #fff; font-weight: 600;" on:click=on_ok>"Record"</button>
                            </div>
                        </div>
                    </div>
                }
            })}

            // Background-audio throttling guidance (one-time; raised by the
            // visibility watchdog when capture/monitoring stalled while hidden).
            {move || state.dialogs.background_audio_hint().get().then(|| {
                let on_settings = move |_: web_sys::MouseEvent| {
                    wasm_bindgen_futures::spawn_local(async move {
                        let _ = crate::tauri_bridge::tauri_invoke_no_args(
                            "plugin:audio-service|requestDisableBatteryOptimization",
                        ).await;
                    });
                    dismiss_background_hint(&state);
                };
                view! {
                    <Modal title="Background audio was interrupted" on_close=move |_| dismiss_background_hint(&state) class="modal-prompt">
                        <div class="modal-body">
                            "Android paused audio while the app was in the background. To keep listening and recording running when you switch apps or the screen turns off, allow unrestricted background activity for Oversample."
                        </div>
                        <div class="modal-actions">
                            <button class="setting-btn" on:click=move |_: web_sys::MouseEvent| dismiss_background_hint(&state)>"Not now"</button>
                            <button class="setting-btn modal-primary" on:click=on_settings>"Open settings"</button>
                        </div>
                    </Modal>
                }
            })}

            // Notification-permission rationale (Android; shown during mic setup
            // before the OS POST_NOTIFICATIONS prompt so the user understands why).
            {move || state.dialogs.notif_rationale().get().then(|| {
                view! {
                    <Modal title="Allow notifications?" on_close=move |_| dismiss_notif_rationale(&state, false) class="modal-prompt">
                        <div class="modal-body">
                            "While listening or recording, Oversample shows an ongoing notification so Android keeps capturing audio when the app is in the background or the screen is off. Next, Android will ask permission to show it — this app never sends promotional messages."
                        </div>
                        <div class="modal-actions">
                            <button class="setting-btn" on:click=move |_: web_sys::MouseEvent| dismiss_notif_rationale(&state, false)>"Not now"</button>
                            <button class="setting-btn modal-primary" on:click=move |_: web_sys::MouseEvent| dismiss_notif_rationale(&state, true)>"Continue"</button>
                        </div>
                    </Modal>
                }
            })}
        </div>
    }
}

/// Dismiss the background-audio guidance hint and persist that the user has seen
/// it (so it never auto-shows again). Shared by both modal buttons.
fn dismiss_background_hint(state: &AppState) {
    state.dialogs.background_audio_hint().set(false);
    state.dialogs.background_hint_dismissed().set(true);
    crate::settings::set_bool(crate::settings::keys::BG_AUDIO_HINT_DISMISSED, true);
}

/// Dismiss the notification-permission rationale (persisting that we've asked so
/// it never re-prompts). When `enable`, kick off the native POST_NOTIFICATIONS
/// request — the OS prompt now appears with the user already knowing why.
fn dismiss_notif_rationale(state: &AppState, enable: bool) {
    state.dialogs.notif_rationale().set(false);
    crate::audio::microphone::mark_notif_asked(state);
    if enable {
        let st = *state;
        wasm_bindgen_futures::spawn_local(async move {
            crate::audio::microphone::request_notification_permission(&st).await;
        });
    }
}

/// The XForm stages that are on, without Gain and Resampling: each row of
/// the menu together with the Hear bar control it is named after.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct DisplayStages {
    pub pass: bool,
    pub notch: bool,
    pub noise_reduction: bool,
    /// The playback mode, when it is not 1:1.
    pub mode: bool,
}

impl DisplayStages {
    fn noise_filter(self) -> bool {
        self.noise_reduction || self.notch
    }
}

/// Resolve the rows of the XForm menu into the stages that are on. Reads are
/// tracked, so the resolve Effect re-runs when a row or the playback setting
/// it mirrors changes.
pub(crate) fn resolve_display_stages(state: &AppState) -> DisplayStages {
    let pass = match state.display.filter_eq().get() {
        DisplayFilterMode::Off => false,
        // auto = show if playback EQ is on
        DisplayFilterMode::Auto | DisplayFilterMode::Same => state.filter.enabled().get(),
        DisplayFilterMode::Custom => false, // not yet implemented
    };
    let noise_reduction = match state.display.filter_nr().get() {
        DisplayFilterMode::Off => false,
        DisplayFilterMode::Auto | DisplayFilterMode::Custom => true,
        DisplayFilterMode::Same => state.noise_reduce.enabled().get(),
    };
    let notch = match state.display.filter_notch().get() {
        DisplayFilterMode::Off => false,
        // auto = show if playback notch is on
        DisplayFilterMode::Auto | DisplayFilterMode::Same => state.notch.enabled().get(),
        DisplayFilterMode::Custom => false,
    };
    let mode = match state.display.filter_transform().get() {
        DisplayFilterMode::Off => false,
        DisplayFilterMode::Auto => false, // auto = off for transform
        DisplayFilterMode::Same => state.playback.mode().get() != PlaybackMode::Normal,
        DisplayFilterMode::Custom => false, // not yet implemented
    };
    DisplayStages {
        pass,
        notch,
        noise_reduction,
        mode,
    }
}

/// Turn the XForm display-processing panel on. The per-stage rows keep the
/// settings they had (all "Same", mirror current playback, until the user
/// changes one). The display_* signals are resolved eagerly so the
/// spectrogram render Effect sees them immediately (rather than waiting a
/// tick for the resolve Effect).
pub fn enable_xform(state: &AppState) {
    state.display.xform_enabled().set(true);
    let stages = untrack(|| resolve_display_stages(state));
    state.display.eq().set(stages.pass);
    state.display.noise_filter().set(stages.noise_filter());
    state.display.transform().set(stages.mode);
}

/// Turn the XForm panel off and reset all derived display_* signals so the
/// spectrogram render Effect sees a consistent "no display processing" state.
pub fn disable_xform(state: &AppState) {
    state.display.xform_enabled().set(false);
    state.display.transform().set(false);
    state.display.eq().set(false);
    state.display.noise_filter().set(false);
    state.display.auto_gain().set(false);
    state.display.gain_boost().set(0.0);
    state.display.decimate_effective().set(0);
}

/// The frequency range to show for a file: its stored range, or the full
/// range when the stored one lies wholly above the file's top frequency. A
/// range shared from a file with a higher sample rate can do that, and it
/// would draw nothing.
fn shown_display_range(f: &crate::state::LoadedFile) -> (Option<f64>, Option<f64>) {
    range_within(
        f.min_display_freq,
        f.max_display_freq,
        f.spectrogram.max_freq,
    )
}

fn range_within(min: Option<f64>, max: Option<f64>, top: f64) -> (Option<f64>, Option<f64>) {
    match min {
        Some(lo) if top > 0.0 && lo >= top => (None, None),
        _ => (min, max),
    }
}

#[cfg(test)]
mod range_tests {
    use super::range_within;

    #[test]
    fn a_range_above_the_top_frequency_shows_the_full_range() {
        // 115 to 175 kHz, set on a 384 kHz file, in a 192 kHz file (top 96 kHz).
        assert_eq!(
            range_within(Some(115_000.0), Some(175_000.0), 96_000.0),
            (None, None)
        );
    }

    #[test]
    fn a_range_that_reaches_into_the_file_is_kept() {
        let kept = (Some(40_000.0), Some(175_000.0));
        assert_eq!(range_within(kept.0, kept.1, 96_000.0), kept);
        assert_eq!(
            range_within(None, Some(50_000.0), 96_000.0),
            (None, Some(50_000.0))
        );
    }

    #[test]
    fn an_unknown_top_frequency_changes_nothing() {
        let stored = (Some(115_000.0), Some(175_000.0));
        assert_eq!(range_within(stored.0, stored.1, 0.0), stored);
    }
}
