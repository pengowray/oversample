// The bottom bar: playback at the left, the mic and recording at the right.
//
//   [Play in other modes] [Play] [Rewind] [Stop] [Mark] [time] [Channel] [Order]
//   ... [Monitor] [Record]
//
// Play, Rewind, Mark, Monitor and Record are `ActionButton`s: what they do is in the top
// row, and the options are in a menu under it. The overview is over this bar
// (`overview.rs`), so that the marks and the play position are beside the controls.
//
// What changes the sound (HFR, band, PASS, gain) is in `HearingBar`, and what changes the
// picture in `ViewBar`.

use crate::audio::microphone;
use crate::audio::source::ChannelView;
use crate::components::action_button::ActionButton;
use crate::components::channel_menu::WideChannelRow;
use crate::components::file_channel_menu::{file_channels, FileChannelMenu};
use crate::components::icons::Icon;
use crate::components::layer_panel::{close_when_off, layer_opt_class, toggle_panel};
use crate::components::mic_menu::ListenButton;
use crate::components::play_buttons::{is_open, toggles, PlayButtons};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::components::record_menu::RecordMenu;
use crate::off;
use crate::project::Arrangement;
use crate::record_to::{self, RecordTo};
use crate::state::store_fields::*;
use crate::state::{AppState, Bar, ChannelMode, LayerPanel, MicBackend, MicPendingAction};
use leptos::prelude::*;
use oversample_core::audio::channel_labels::ChannelLabels;
use wasm_bindgen::prelude::*;

#[component]
pub fn BottomToolbar() -> impl IntoView {
    let state = expect_context::<AppState>();
    // ── Recording timer ──
    let interval_id: StoredValue<Option<i32>> = StoredValue::new(None);
    Effect::new(move |_| {
        let recording = state.recording_now();
        if recording {
            let cb = Closure::<dyn FnMut()>::new(move || {
                state.mic.timer_tick().update(|n| *n = n.wrapping_add(1));
            });
            if let Some(window) = web_sys::window() {
                if let Ok(id) = window.set_interval_with_callback_and_timeout_and_arguments_0(
                    cb.as_ref().unchecked_ref(),
                    100,
                ) {
                    interval_id.set_value(Some(id));
                }
            }
            cb.forget();
        } else if let Some(id) = interval_id.get_value() {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(id);
            }
            interval_id.set_value(None);
        }
    });

    // ── Drag-to-resize state ──
    let max_height = RwSignal::new(Option::<f64>::None); // None = auto (no constraint)
    let drag_active = StoredValue::new(false);
    let drag_start_y = StoredValue::new(0.0f64);
    let drag_start_height = StoredValue::new(0.0f64);
    let toolbar_node = NodeRef::<leptos::html::Div>::new();
    let order_anchor = NodeRef::<leptos::html::Div>::new();

    // Mouse/touch handlers for drag resize
    let on_handle_pointerdown = move |ev: web_sys::PointerEvent| {
        ev.prevent_default();
        ev.stop_propagation();
        drag_active.set_value(true);
        drag_start_y.set_value(ev.client_y() as f64);
        // Get current toolbar height
        if let Some(el) = toolbar_node.get() {
            let rect = el.get_bounding_client_rect();
            drag_start_height.set_value(rect.height());
        }
        // Capture pointer on the target
        if let Some(target) = ev.target() {
            if let Ok(el) = target.dyn_into::<web_sys::Element>() {
                let _ = el.set_pointer_capture(ev.pointer_id());
            }
        }
    };

    let on_handle_pointermove = move |ev: web_sys::PointerEvent| {
        if !drag_active.get_value() {
            return;
        }
        ev.prevent_default();
        let delta = drag_start_y.get_value() - ev.client_y() as f64; // dragging up = positive
        let new_height = (drag_start_height.get_value() + delta).clamp(48.0, 400.0);
        max_height.set(Some(new_height));
    };

    let on_handle_pointerup = move |ev: web_sys::PointerEvent| {
        if !drag_active.get_value() {
            return;
        }
        drag_active.set_value(false);
        // Release pointer capture
        if let Some(target) = ev.target() {
            if let Ok(el) = target.dyn_into::<web_sys::Element>() {
                let _ = el.release_pointer_capture(ev.pointer_id());
            }
        }
    };

    // Double-click resets to auto height
    let on_handle_dblclick = move |_: web_sys::MouseEvent| {
        max_height.set(None);
    };

    view! {
        <div class=move || if state.status.is_mobile().get() { "bottom-toolbar mobile" } else { "bottom-toolbar" }
            class:panel-open=move || matches!(state.panels.layer_panel_open().get().map(LayerPanel::bar), Some(Bar::Transport))
            node_ref=toolbar_node
            style=move || {
                // Inline z-index is the load-bearing lift: keeps combo dropdowns
                // above .main-overlays (z-index: 20) immediately and across all
                // views, regardless of :has() invalidation quirks or Leptos
                // class-diff timing. Matches the CSS-backup rule at line ~1793.
                // Scoped to transport-bar panels so opening a Hearing/View bar
                // popup doesn't also lift this bar (which would otherwise win
                // DOM order and cover the real popup).
                let mut s = if matches!(state.panels.layer_panel_open().get().map(LayerPanel::bar), Some(Bar::Transport)) {
                    String::from("z-index: 25;")
                } else {
                    String::new()
                };
                if let Some(h) = max_height.get() {
                    s.push_str(&format!("max-height: {h}px; overflow-y: auto;"));
                }
                s
            }
            on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
        >
            // ── Drag handle for vertical resize ──
            <div class="bottom-toolbar-drag-handle"
                on:pointerdown=on_handle_pointerdown
                on:pointermove=on_handle_pointermove
                on:pointerup=on_handle_pointerup
                on:pointercancel=on_handle_pointerup
                on:dblclick=on_handle_dblclick
                title="Drag to resize toolbar, double-click to reset"
            >
                <div class="bottom-toolbar-drag-grip"></div>
            </div>

            <PlayButtons/>

            // ── Channel / Track selector ──
            // Always rendered; greys out and reads "Mono" when there's only one
            // channel and no multitrack timeline (so its slot is reserved and
            // users can see the option exists).
            {
                // A timeline of multitrack recordings: the channels it can
                // show, and the one it shows now (`None` when its clips show
                // different channels). `None` for any other timeline or file.
                let timeline_tracks = move || {
                    state.timeline.active().with(|t| {
                        t.as_ref()
                            .filter(|tv| !tv.tracks.is_empty())
                            .map(|tv| tv.shown_track.clone())
                    })
                };
                // Channels to choose from (`off::channel`).
                let ch_off = Memo::new(move |_| off::channel(state));
                close_when_off(
                    is_open(state, LayerPanel::Channel),
                    ch_off.into(),
                    toggles(state, LayerPanel::Channel),
                );
                // A file with more than 2 channels has its own menu.
                let wide = Memo::new(move |_| file_channels(state));
                // The choice as the current file can use it: one made for a
                // file with more channels is Stereo here.
                let shown_choice = move || {
                    let view = state.viewmode.channel_view().get();
                    let idx = state.library.current_index().get();
                    state.library.files().with(|files| {
                        idx.and_then(|i| files.get(i))
                            .map_or(view, |f| f.audio.source.resolve_view(view))
                    })
                };
                let anchor = NodeRef::<leptos::html::Div>::new();
                view! {
                <div node_ref=anchor class="field-slot" style="position:relative">
                    <button
                        class=move || {
                            if ch_off.get().is_some() { "layer-btn field-btn ch-btn disabled" }
                            else if state.panels.layer_panel_open().get() == Some(LayerPanel::Channel) { "layer-btn field-btn ch-btn open" }
                            else { "layer-btn field-btn ch-btn" }
                        }
                        aria-disabled=move || off::aria(ch_off.get())
                        on:click=move |ev| {
                            if !off::refused(state, &ev, || ch_off.get()) {
                                toggle_panel(&state, LayerPanel::Channel);
                            }
                        }
                        title=move || {
                            if let Some(file) = wide.get() { return file.button_title(state); }
                            let title = if timeline_tracks().is_some() {
                                "Channel shown on the timeline"
                            } else {
                                "Channel view"
                            };
                            off::title(state, title, ch_off.get())
                        }
                    >
                        <span class="layer-btn-category">"Channel"</span>
                        <span class="layer-btn-value">{move || {
                            if ch_off.get().is_some() { return "Mono".to_string(); }
                            // A multitrack timeline: the channel its clips show.
                            if let Some(shown) = timeline_tracks() {
                                return match shown {
                                    Some(label) => crate::timeline::track_short_name(&label),
                                    // The clips show different channels.
                                    // Not "Mixed": that reads as the
                                    // channels mixed down into one.
                                    None => "Varies".to_string(),
                                };
                            }
                            if let Some(file) = wide.get() { return file.button_text(state); }
                            match shown_choice() {
                                ChannelView::MonoMix => "L+R",
                                ChannelView::Channel(0) => "L",
                                ChannelView::Channel(_) => "R",
                                ChannelView::Difference => "L-R",
                                _ => "Stereo",
                            }.to_string()
                        }}</span>
                    </button>
                    <PopupPanel
                        is_open=Signal::derive(move || {
                            state.panels.layer_panel_open().get() == Some(LayerPanel::Channel) && wide.get().is_none()
                        })
                        anchor=anchor
                        preferred_side=Side::Above
                        preferred_align=Align::Start
                        extra_style="min-width:100px;"
                    >
                        {
                            let set_ch = move |cv: ChannelView| {
                                move |_: web_sys::MouseEvent| {
                                    crate::channel_choice::set(state, cv);
                                    state.panels.layer_panel_open().set(None);
                                }
                            };

                            // Check if current file is stereo
                            let files = state.library.files().get_untracked();
                            let idx = state.library.current_index().get_untracked();
                            let is_stereo = idx.and_then(|i| files.get(i)).map(|f| f.audio.channels).unwrap_or(1) == 2;

                            // The channels a multitrack timeline can show.
                            let (tracks, take_count) = state.timeline.active().with_untracked(|t| {
                                t.as_ref().map(|tv| (tv.tracks.clone(), tv.take_count)).unwrap_or_default()
                            });

                            view! {
                                <div class="layer-panel-title">"Channel"</div>
                                {if is_stereo {
                                    Some(view! {
                                        <button
                                            class=move || layer_opt_class(shown_choice() == ChannelView::Stereo)
                                            on:click=set_ch(ChannelView::Stereo)
                                        >"Stereo"</button>
                                        <button
                                            class=move || layer_opt_class(shown_choice() == ChannelView::MonoMix)
                                            on:click=set_ch(ChannelView::MonoMix)
                                        >"Mono (L+R)"</button>
                                        <button
                                            class=move || layer_opt_class(shown_choice() == ChannelView::Channel(0))
                                            on:click=set_ch(ChannelView::Channel(0))
                                        >"Left"</button>
                                        <button
                                            class=move || layer_opt_class(shown_choice() == ChannelView::Channel(1))
                                            on:click=set_ch(ChannelView::Channel(1))
                                        >"Right"</button>
                                        <button
                                            class=move || layer_opt_class(shown_choice() == ChannelView::Difference)
                                            on:click=set_ch(ChannelView::Difference)
                                        >"Diff (L-R)"</button>
                                    })
                                } else {
                                    None
                                }}
                                // One option per channel of the multitrack
                                // recordings on the timeline. Choosing one
                                // makes every clip show that channel's file.
                                {tracks.into_iter().map(|track| {
                                    let label = track.label.clone();
                                    let label_for_class = label.clone();
                                    // Said only when some recordings lack
                                    // this channel: their place on the
                                    // timeline will be empty.
                                    let partly_loaded = (track.takes_loaded < take_count).then(|| {
                                        format!("File open for {} of {} recordings", track.takes_loaded, take_count)
                                    });
                                    view! {
                                        <button
                                            class=move || layer_opt_class(
                                                timeline_tracks().flatten().as_deref() == Some(label_for_class.as_str())
                                            )
                                            on:click=move |_: web_sys::MouseEvent| {
                                                crate::timeline::set_track(&state, Some(label.clone()));
                                                state.panels.layer_panel_open().set(None);
                                            }
                                        >
                                            <span class="preset-main">{crate::timeline::track_name(&track.label)}</span>
                                            {partly_loaded.map(|note| view! { <span class="preset-sub">{note}</span> })}
                                        </button>
                                    }
                                }).collect::<Vec<_>>()}
                            }
                        }
                    </PopupPanel>
                    <FileChannelMenu file=wide anchor=anchor/>
                </div>
                }
            }

            // ── Files on the timeline: where each file goes ──
            // Shown only while a timeline is open. It sits in this bar
            // because the bar holds what decides the order things play in.
            <Show when=move || state.timeline.active().with(|t| t.is_some())>
                <div class="timeline-order-chip" node_ref=order_anchor>
                    <button
                        class=move || {
                            if state.panels.layer_panel_open().get() == Some(LayerPanel::TimelineFiles) { "layer-btn field-btn open" }
                            else { "layer-btn field-btn" }
                        }
                        on:click=move |_| toggle_panel(&state, LayerPanel::TimelineFiles)
                        title="The order of the files on the timeline"
                    >
                        <span class="layer-btn-category">"Order"</span>
                        // The same words as the menu's options.
                        <span class="layer-btn-value">{move || {
                            match state.timeline.arrangement().get() {
                                Arrangement::RecordingTime => "At their recorded times".to_string(),
                                Arrangement::InTurn { gap_secs } if gap_secs > 0.0 => {
                                    format!("One after another, {}\u{a0}s pause", crate::timeline::pause_text(gap_secs))
                                }
                                Arrangement::InTurn { .. } => "One after another".to_string(),
                                Arrangement::Together => "All start together".to_string(),
                            }
                        }}</span>
                    </button>
                    <PopupPanel
                        is_open=is_open(state, LayerPanel::TimelineFiles)
                        anchor=order_anchor
                        preferred_side=Side::Above
                        preferred_align=Align::Start
                        extra_style="min-width:170px;"
                    >
                        {
                            let choose = move |a: Arrangement| {
                                move |_: web_sys::MouseEvent| {
                                    crate::timeline::set_arrangement(&state, a);
                                    state.panels.layer_panel_open().set(None);
                                }
                            };
                            let is = move |a: Arrangement| {
                                move || layer_opt_class(state.timeline.arrangement().get() == a)
                            };
                            let in_turn = |gap_secs: f64| Arrangement::InTurn { gap_secs };
                            view! {
                                <div class="layer-panel-title">"Order of the files"</div>
                                <button class=is(Arrangement::RecordingTime) on:click=choose(Arrangement::RecordingTime)
                                >"At their recorded times"</button>
                                <button class=is(in_turn(0.0)) on:click=choose(in_turn(0.0))
                                >"One after another"</button>
                                {crate::timeline::PAUSE_CHOICES_SECS.iter().map(|&gap| view! {
                                    <button class=is(in_turn(gap)) on:click=choose(in_turn(gap))
                                    >{format!("One after another, {}\u{a0}s pause", crate::timeline::pause_text(gap))}</button>
                                }).collect::<Vec<_>>()}
                                // For files recorded at the same time:
                                // each file gets a row of its own.
                                <button class=is(Arrangement::Together) on:click=choose(Arrangement::Together)
                                >"All start together"</button>
                            }
                        }
                    </PopupPanel>
                </div>
            </Show>

            // ── A2O clip: add the audio before or after it ──
            <crate::components::a2o_add::A2oAddButtons/>

            // Monitor and Record at the right end, each with its menu under it.
            <div class="capture-group">
                <ListenButton/>
                <RecordButton/>
            </div>
        </div>
    }
}

#[component]
fn RecordButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let recording = Memo::new(move |_| state.recording_now());
    let starting = Memo::new(move |_| {
        !recording.get() && microphone::shows_starting(&state, MicPendingAction::Record)
    });
    let name = Signal::derive(move || {
        if starting.get() {
            return "Readying\u{2026}".to_string();
        }
        if !recording.get() {
            return "Record".to_string();
        }
        let _ = state.mic.timer_tick().get();
        let start = state.recording_started_ms_untracked().unwrap_or(0.0);
        let length =
            crate::format_time::format_duration_compact((js_sys::Date::now() - start) / 1000.0);
        format!("Stop {length}")
    });
    let record_to = Memo::new(move |_| record_to::chosen(state));
    // Recordings should go to Google Drive, but can't now. The menu says why.
    let drive_blocked = Memo::new(move |_| {
        record_to.get() == RecordTo::Drive
            && crate::components::recording_uploads::blocked_by(state).is_some()
    });
    let press = Callback::new(move |()| {
        wasm_bindgen_futures::spawn_local(async move {
            microphone::toggle_record(&state).await;
        });
    });
    // Held while listening: the recording begins with the seconds before the press.
    let hold = Callback::new(move |()| {
        wasm_bindgen_futures::spawn_local(async move {
            if state.hearing_live_untracked() {
                microphone::toggle_record_with_preroll(&state).await;
            } else {
                microphone::toggle_record(&state).await;
            }
        });
    });
    view! {
        <ActionButton
            class="record-action"
            top_class=Signal::derive(move || {
                if recording.get() { "rec-btn mic-recording" } else { "rec-btn" }.to_string()
            })
            icon=Signal::derive(move || Some(if recording.get() { Icon::Stop } else { Icon::Record }))
            name=name
            on=recording
            busy=starting
            title=Signal::derive(move || if recording.get() {
                "Stop recording (R)"
            } else {
                "Record (R). Hold while monitoring to include the seconds before."
            }.to_string())
            press=press
            hold=hold
            off=Signal::derive(move || off::record(state))
            value=Signal::derive(move || match record_to.get() {
                RecordTo::File => "To file",
                RecordTo::Memory if record_to::is_browser(state) => "To browser",
                RecordTo::Memory => "To memory",
                RecordTo::Drive => "To Drive",
                RecordTo::Nowhere => "Monitor only",
            }.to_string())
            value_mark=ViewFn::from(move || drive_blocked.get().then(|| view! {
                <span class="icon-warning"><Icon kind=Icon::CloudOff/></span>
            }))
            menu_class="record-to-btn"
            menu_title=Signal::derive(move || match record_to.get() {
                RecordTo::Drive if drive_blocked.get() => "Where recordings are saved. New recordings are not saved to Google Drive now.",
                RecordTo::Drive => "Where recordings are saved: Google Drive",
                _ => "Where recordings are saved",
            }.to_string())
            is_open=is_open(state, LayerPanel::RecordMode)
            toggle_menu=toggles(state, LayerPanel::RecordMode)
            align=Align::End
            panel_style="min-width: 280px;"
        >
            <RecordMenu/>
        </ActionButton>
    }
}

/// Mic menu, "Format": what the mic is opened with.
#[component]
pub fn MicFormat() -> impl IntoView {
    let state = expect_context::<AppState>();
    view! {
        <div class="mic-format">
            <div class="layer-panel-slider-row het-text-row">
                <label style="font-size: 11px;">"Max sample rate"</label>
                <MaxSampleRateSelect />
            </div>
            <div class="layer-panel-slider-row het-text-row">
                <label style="font-size: 11px;">"Max bit depth"</label>
                <select class="mic-menu-select"
                    on:change=move |ev| {
                        if let Ok(val) = leptos::prelude::event_target_value(&ev).parse::<u16>() {
                            state.mic.max_bit_depth().set(val);
                            restart_native_listening(state);
                        }
                    }
                >
                    <option value="0" selected=move || state.mic.max_bit_depth().get() == 0>"Auto"</option>
                    <option value="16" selected=move || state.mic.max_bit_depth().get() == 16>"16-bit"</option>
                    <option value="24" selected=move || state.mic.max_bit_depth().get() == 24>"24-bit"</option>
                    <option value="32" selected=move || state.mic.max_bit_depth().get() == 32>"32-bit"</option>
                </select>
            </div>
            {move || match wide_picker_channels(&state) {
                Some(n) => {
                    // Read here so another device with the same channel
                    // count gets its own channel names.
                    let labels = wide_picker_labels(&state, n);
                    let sources = wide_picker_sources(&state, n);
                    view! { <WideChannelRow channels=n labels=labels sources=sources /> }.into_any()
                }
                None => view! {
            <div class="layer-panel-slider-row het-text-row">
                <label style="font-size: 11px;" title=move || if state.mic.backend().get() == Some(MicBackend::WebUsb) {
                    "Mono records the left microphone only, with half the USB data. Stereo records the left and right microphones as separate channels, and the live spectrogram shows them averaged."
                } else {
                    "Mono averages left and right into one channel. Stereo keeps them separate. A one-channel mic is mono either way. On a 2-channel interface with one mic plugged in, use Mono. The live spectrogram shows left and right averaged."
                }>"Channels"</label>
                <select class="mic-menu-select"
                    on:change=move |ev| {
                        let val = leptos::prelude::event_target_value(&ev);
                        let mode = ChannelMode::from_key(&val);
                        state.mic.channel_mode().set(mode);
                        crate::settings::set_raw(crate::settings::keys::MIC_CHANNEL_MODE, mode.key());
                        restart_listening(state);
                    }
                >
                    <option value="mono" selected=move || state.mic.channel_mode().get() == ChannelMode::Mono>"Mono"</option>
                    <option value="stereo" selected=move || state.mic.channel_mode().get() == ChannelMode::Stereo>"Stereo"</option>
                </select>
            </div>
                }.into_any(),
            }}
            <div class="layer-panel-slider-row het-text-row">
                <label style="font-size: 11px;">"Pre-roll buffer"</label>
                <select class="mic-menu-select"
                    on:change=move |ev| {
                        if let Ok(val) = leptos::prelude::event_target_value(&ev).parse::<u32>() {
                            state.mic.preroll_buffer_secs().set(val);
                        }
                    }
                >
                    <option value="2" selected=move || state.mic.preroll_buffer_secs().get() == 2>"2s"</option>
                    <option value="5" selected=move || state.mic.preroll_buffer_secs().get() == 5>"5s"</option>
                    <option value="10" selected=move || state.mic.preroll_buffer_secs().get() == 10>"10s"</option>
                    <option value="15" selected=move || state.mic.preroll_buffer_secs().get() == 15>"15s"</option>
                    <option value="20" selected=move || state.mic.preroll_buffer_secs().get() == 20>"20s"</option>
                    <option value="30" selected=move || state.mic.preroll_buffer_secs().get() == 30>"30s"</option>
                </select>
            </div>
        </div>
    }
}

/// Restart live listening (not a recording) so a new channel setting applies
/// straight away.
pub(super) fn restart_listening(state: AppState) {
    if state.hearing_live_untracked() && !state.recording_now_untracked() {
        wasm_bindgen_futures::spawn_local(async move {
            crate::audio::microphone::toggle_listen(&state).await;
            crate::audio::microphone::toggle_listen(&state).await;
        });
    }
}

/// [`restart_listening`], for a setting that the browser's mics don't use.
fn restart_native_listening(state: AppState) {
    if matches!(state.mic.backend().get_untracked(), Some(MicBackend::Cpal | MicBackend::RawUsb)) {
        restart_listening(state);
    }
}

/// The rates the Max sample rate list offers when the chosen mic's are not
/// known (no native mic listed yet, Direct USB, the browser).
const DEFAULT_MAX_RATES: [u32; 7] = oversample_ipc::mic::COMMON_RATES;

/// The chosen native mic's hardware rates, or `None` when they are not known.
fn known_mic_rates(state: &AppState) -> Option<Vec<u32>> {
    let native = state.is_tauri
        && !matches!(
            state.mic.backend().get(),
            Some(MicBackend::RawUsb | MicBackend::Browser)
        );
    // The WebUSB mic has one fixed rate.
    let native = native || state.mic.backend().get() == Some(MicBackend::WebUsb);
    let rates = state.mic.hardware_rates().get();
    (native && !rates.is_empty()).then_some(rates)
}

/// The Max sample rate list: Auto and the chosen mic's hardware rates when
/// they are known, otherwise Auto and [`DEFAULT_MAX_RATES`].
///
/// A saved maximum that the mic does not have shows as the rate the mic opens
/// at for it (`rate_used`). The saved maximum is kept, so a mic with higher
/// rates chosen later still gets it. A mic with one rate shows that rate in a
/// disabled list: Auto and the rate would record the same.
#[component]
fn MaxSampleRateSelect() -> impl IntoView {
    let state = expect_context::<AppState>();
    let on_change = move |ev: leptos::ev::Event| {
        if let Ok(val) = leptos::prelude::event_target_value(&ev).parse::<u32>() {
            state.mic.max_sample_rate().set(val);
            restart_native_listening(state);
        }
    };
    move || {
        let saved = state.mic.max_sample_rate().get();
        let (rates, shown) = match known_mic_rates(&state) {
            Some(rates) if rates.len() == 1 => {
                let rate = rates[0];
                // The tooltip is on a wrapper: some browsers (WebKitGTK, the
                // Linux desktop app's) show none on a disabled control. A
                // finger shows none at all, so the entry says it too.
                // The dimming tells it apart from the lists beside it.
                return view! {
                    <span title=format!(
                        "This microphone has only one sample rate: {}",
                        crate::format_units::sample_rate_khz(rate)
                    )>
                        <select class="mic-menu-select" disabled=true>
                            <option value=rate.to_string() selected=true>
                                {format!("{} (only rate)", crate::format_units::sample_rate_short(rate))}
                            </option>
                        </select>
                    </span>
                }
                .into_any();
            }
            Some(rates) => {
                let shown = oversample_ipc::mic::rate_used(&rates, saved).unwrap_or(0);
                (rates, shown)
            }
            None => {
                // A rate chosen from an earlier mic's list stays listed, so
                // the list shows the maximum the next mic is opened with.
                let mut rates = DEFAULT_MAX_RATES.to_vec();
                if saved != 0 && !rates.contains(&saved) {
                    rates.push(saved);
                    rates.sort_unstable();
                }
                (rates, saved)
            }
        };
        view! {
            <select class="mic-menu-select" on:change=on_change>
                <option value="0" selected=shown == 0>"Auto"</option>
                {rates
                    .into_iter()
                    .map(|r| view! {
                        <option value=r.to_string() selected=shown == r>
                            {crate::format_units::sample_rate_short(r)}
                        </option>
                    })
                    .collect_view()}
            </select>
        }
        .into_any()
    }
}

/// The channel count of the USB or native device the mic uses, when it has
/// more than 2 channels (so the Channels row lists them), or `None`.
fn wide_picker_channels(state: &AppState) -> Option<u32> {
    let n = match state.mic.backend().get() {
        Some(MicBackend::Cpal) => state.mic.cpal_device_channels().get(),
        Some(MicBackend::Browser | MicBackend::WebUsb) => 0,
        Some(MicBackend::RawUsb) | None => state.mic.usb_device_channels().get(),
    };
    (n > 2).then_some(n)
}

/// The channel names for the Channels row of a device with `channels`
/// channels: the names a USB device reported (raw USB only), then the
/// built-in names for the mic's device name, or `None`.
fn wide_picker_labels(state: &AppState, channels: u32) -> Option<ChannelLabels> {
    let device = state.mic.device_name().get();
    let reported = match state.mic.backend().get() {
        Some(MicBackend::RawUsb) | None => state.mic.usb_channel_names().get(),
        Some(MicBackend::Cpal | MicBackend::Browser | MicBackend::WebUsb) => Vec::new(),
    };
    oversample_core::audio::channel_labels::device_channel_labels(
        &reported,
        device.as_deref().unwrap_or(""),
        channels,
    )
}

/// What each channel of the mic's device carries, when a patched X8 sent its
/// input report (raw USB only, all 8 channels).
fn wide_picker_sources(state: &AppState, channels: u32) -> Option<Vec<Option<String>>> {
    if channels != 8 || !matches!(state.mic.backend().get(), Some(MicBackend::RawUsb) | None) {
        return None;
    }
    state
        .mic
        .usb_x8_report()
        .with(|r| r.as_ref().map(|r| r.channel_sources()))
}
