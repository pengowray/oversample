//! The playback controls of the bottom bar: Play, Rewind, Stop, Mark and the time.
//!
//! The extra Play buttons, one for each other mode chosen with Ctrl+click under MODE, are
//! before Play. What the buttons do is in `audio::playback` and `crate::marks`.

use crate::audio::microphone;
use crate::audio::playback::{self, PlayStart, RewindTo};
use crate::components::action_button::ActionButton;
use crate::components::icons::Icon;
use crate::components::layer_panel::{layer_opt_class, menu_opt_class, toggle_panel};
use crate::components::mode_button::ModeBucket;
use crate::components::off_button::OffButton;
use crate::format_time::format_time_display;
use crate::marks;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel, MicPendingAction, PlayStartMode, PlaybackMode};
use crate::web_util::{at_pace, at_reading_pace};
use leptos::prelude::*;
use oversample_core::erased_sort::SortErased;
use web_sys::MouseEvent;

/// Whether `panel` is the open menu.
pub fn is_open(state: AppState, panel: LayerPanel) -> Signal<bool> {
    Signal::derive(move || state.panels.layer_panel_open().get() == Some(panel))
}

/// Opens or closes `panel`.
pub fn toggles(state: AppState, panel: LayerPanel) -> Callback<()> {
    Callback::new(move |()| toggle_panel(&state, panel))
}

fn close_menu(state: AppState) {
    state.panels.layer_panel_open().set(None);
}

/// 1:1 with a band that is all above human hearing: Play gives no sound.
fn inaudible(state: AppState, mode: PlaybackMode) -> bool {
    let lo = state.filter.band_ff_freq_lo().get();
    let hi = state.filter.band_ff_freq_hi().get();
    mode == PlaybackMode::Normal && hi > lo && lo >= crate::dsp::ultrasonic::HEARING_LIMIT_HZ
}

/// Plays in `mode`, from where the Play menu says. The mode Play had goes to the extra
/// buttons, so each chosen mode still has one button.
fn play_in_mode(state: AppState, mode: PlaybackMode) {
    if !playback::can_play_untracked(&state) {
        return;
    }
    // This also turns HFR on again after 1:1 (`HfrAfterNormal`).
    playback::stop_any(&state);
    let before = state.playback.mode().get_untracked();
    let bucket = ModeBucket::from_mode;
    if bucket(mode) != bucket(before) {
        state.playback.modes_extra().update(|extras| {
            extras.retain(|m| bucket(*m) != bucket(mode));
            if !extras.iter().any(|m| bucket(*m) == bucket(before)) {
                extras.push(before);
            }
        });
    }
    state.playback.mode().set(mode);
    // 1:1 plays without HFR, which comes back when it ends.
    if mode == PlaybackMode::Normal && state.viewmode.hfr_enabled().get_untracked() {
        state.playback.paused_hfr_for_normal().set(true);
        state.toggle_hfr();
    }
    playback::play_from_start_setting(&state);
}

/// Turns HFR on again when 1:1, for which [`play_in_mode`] turned it off, has ended. A
/// pause is not the end.
fn hfr_after_normal(state: AppState) {
    Effect::new(move || {
        let paused = state
            .playback
            .held()
            .with(|h| h.as_ref().is_some_and(|h| h.paused));
        let ended = !state.playback.is_playing().get() && !paused;
        if ended && state.playback.paused_hfr_for_normal().get_untracked() {
            state.playback.paused_hfr_for_normal().set(false);
            if !state.viewmode.hfr_enabled().get_untracked() {
                state.toggle_hfr();
            }
        }
    });
}

#[component]
pub fn PlayButtons() -> impl IntoView {
    let state = expect_context::<AppState>();
    hfr_after_normal(state);
    view! {
        <ExtraPlayButtons/>
        <crate::components::hfr_tour::HfrNudge/>
        <crate::components::gain_nudge::GainNudge/>
        <PlayButton/>
        <RewindButton/>
        <StopButton/>
        <MarkButton/>
        <PlayTime/>
    }
}

#[component]
fn ExtraPlayButtons() -> impl IntoView {
    let state = expect_context::<AppState>();
    move || {
        let mut extras = state.playback.modes_extra().get();
        // Always in the same order: only the two modes that change places move.
        extras.sort_erased_by_key(|m| ModeBucket::from_mode(*m));
        let button = move |mode: PlaybackMode| {
            let label = ModeBucket::from_mode(mode).label();
            // A play button with a setting of its own can play in this mode.
            let playing_here = move || {
                state.playback.is_playing().get()
                    && crate::heard_map::playing_setting(state)
                        .and_then(|setting| setting.mode())
                        .unwrap_or_else(|| state.playback.mode().get())
                        == mode
            };
            let off = move || off::play(state, playing_here());
            view! {
                <button
                    class=move || format!("layer-btn play-mode-extra{}", off::class(off()))
                    class:active=playing_here
                    class:inaudible-warning=move || inaudible(state, mode)
                    aria-disabled=move || off::aria(off())
                    title=move || off::title(state, format!("Play in {label} mode"), off())
                    on:click=move |ev: MouseEvent| {
                        if off::refused(state, &ev, off) {
                            return;
                        }
                        if untrack(playing_here) {
                            playback::pause(&state);
                        } else {
                            play_in_mode(state, mode);
                        }
                    }
                >
                    <span class="layer-btn-value"><Icon kind=Icon::Play/></span>
                    <span class="layer-btn-category">{label}</span>
                </button>
            }
        };
        extras.into_iter().map(button).collect_view()
    }
}

#[component]
fn PlayButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let playing = Signal::derive(move || state.playback.is_playing().get());
    let paused = Memo::new(move |_| {
        state
            .playback
            .held()
            .with(|h| h.as_ref().is_some_and(|h| h.paused))
    });
    let held = Memo::new(move |_| state.playback.held().with(Option::is_some));
    Effect::new(move |_| playback::forget_place_out_of_view(&state));
    Effect::new(move |before| playback::end_pause_for_selection(&state, before));
    // Named also when it is 1:1, if other modes have a button or 1:1 gives no sound.
    let tag = Signal::derive(move || {
        let mode = state.playback.mode().get();
        let alone = state.playback.modes_extra().with(Vec::is_empty);
        if mode == PlaybackMode::Normal && alone && !inaudible(state, mode) {
            String::new()
        } else {
            ModeBucket::from_mode(mode).label().to_string()
        }
    });
    let from = Memo::new(move |_| {
        // Not shown while playing, and the view scrolls then.
        if playing.get() {
            return "";
        }
        playback::track_play_start(&state);
        match playback::play_start(&state).0 {
            PlayStart::FileStart => "From start",
            PlayStart::Here => "From here",
            PlayStart::Selection => "Selection",
        }
    });
    // Nothing under Pause: "From here" read as "Pause from here" to the user. The bar of
    // a phone held sideways has no room for `PlayTime`, so it has the time there.
    let at_pace_shown = at_reading_pace(
        move || {
            (playing.get() && state.status.sideways().get())
                .then(|| state.playback.playhead_time().get())
        },
        |shown, newest| shown.is_some() && newest.is_some(),
    );
    let playing_at = RwSignal::new(None);
    Effect::new(move |_| playing_at.set(at_pace_shown.get()));
    let value = Signal::derive(move || {
        if let Some(at) = playing_at.get() {
            format_time_display(at, 2)
        } else if held.get() {
            let at = state.playback.playhead_time().get();
            format!("From {}", format_time_display(at, 2))
        } else {
            from.get().to_string()
        }
    });
    let choose = move |mode: PlayStartMode| {
        // The next Play starts there, not where the playhead is.
        if !state.playback.is_playing().get_untracked() {
            playback::stop_any(&state);
        }
        state.playback.start_mode().set(mode);
        close_menu(state);
    };
    let option = move |mode: PlayStartMode, name: &'static str| {
        view! {
            <button
                class=move || layer_opt_class(state.playback.start_mode().get() == mode)
                on:click=move |_| choose(mode)
            >{name}</button>
        }
    };
    view! {
        <ActionButton
            class="play-action"
            top_class="play-main-btn"
            icon=Signal::derive(move || Some(if playing.get() { Icon::Pause } else { Icon::Play }))
            name=Signal::derive(move || {
                let name = if playing.get() {
                    "Pause"
                } else if paused.get() {
                    "Continue"
                } else {
                    "Play"
                };
                name.to_string()
            })
            tag=tag
            tag_warning=Signal::derive(move || inaudible(state, state.playback.mode().get()))
            on=playing
            title="Play or pause (Space)"
            press=Callback::new(move |()| playback::toggle_play(&state))
            off=Signal::derive(move || off::play(state, playing.get()))
            value=value
            menu_class="play-from-btn"
            menu_title="Where Play starts"
            menu_off=Signal::derive(move || off::no_recording(state))
            is_open=is_open(state, LayerPanel::PlayMode)
            toggle_menu=toggles(state, LayerPanel::PlayMode)
            panel_style="min-width: 210px;"
        >
            <div class="layer-panel-title">"Play from"</div>
            {option(PlayStartMode::Auto, "Auto")}
            {option(PlayStartMode::All, "Start of recording")}
            {option(PlayStartMode::FromHere, "Here (dashed line)")}
            <button
                class=move || {
                    let active = state.playback.start_mode().get() == PlayStartMode::Selected;
                    menu_opt_class(active, off::play_selected(state))
                }
                aria-disabled=move || off::aria(off::play_selected(state))
                title=move || off::title(state, "", off::play_selected(state))
                on:click=move |ev| {
                    if !off::refused(state, &ev, || off::play_selected(state)) {
                        if let Some((kind, _)) = untrack(|| off::selected(state)) {
                            state.interaction.active_focus().set(Some(kind));
                        }
                        choose(PlayStartMode::Selected);
                    }
                }
            >"Selection"</button>
            <hr />
            <div class="layer-panel-title">"Playhead position"</div>
            <crate::components::playhead_position::PlayheadPositionButtons/>
        </ActionButton>
    }
}

#[component]
fn RewindButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let go = move |to: f64| {
        playback::go_to(&state, to);
        close_menu(state);
    };
    let off = Signal::derive(move || off::start_playback(state));
    // Where the next press goes.
    let at_pace_shown = at_reading_pace(
        move || {
            playback::track_rewind(&state);
            playback::rewind_to(&state)
        },
        move |_, _| state.playback.is_playing().get_untracked(),
    );
    let next = RwSignal::new(untrack(|| playback::rewind_to(&state)));
    Effect::new(move |_| {
        let now = at_pace_shown.get();
        next.maybe_update(|next| std::mem::replace(next, now) != now);
    });
    let place = move |name: &'static str, class: &'static str, at: Option<f64>, none: &'static str| {
        view! {
            <button
                class=format!("layer-panel-opt {class}")
                disabled=at.is_none()
                on:click=move |_| if let Some(at) = at { go(at) }
            >
                {name}
                <span class="opt-time">
                    {at.map_or(none.to_string(), |t| format_time_display(t, 2))}
                </span>
            </button>
        }
    };
    view! {
        <ActionButton
            class="rewind-action"
            top_class="rewind-btn"
            icon=Signal::stored(Some(Icon::SkipStart))
            name="Rewind"
            title=Signal::derive(move || {
                let to = match next.get() {
                    RewindTo::PlayStart(_) => "Go back to where playback started",
                    RewindTo::Selection(_) => "Go to the start of the selection",
                    RewindTo::FileStart(_) => "Go to the start of the recording",
                };
                format!("{to} (Home)")
            })
            press=Callback::new(move |()| playback::rewind(&state))
            off=off
            value=Signal::derive(move || {
                let (text, short) = match next.get() {
                    RewindTo::PlayStart(at) => {
                        // A longer time has fewer decimals: the row is 64 px wide on a phone.
                        let decimals = match at {
                            t if t < 60.0 => 2,
                            t if t < 3600.0 => 1,
                            _ => 0,
                        };
                        let at = format_time_display(at, decimals);
                        (format!("To {at}"), at)
                    }
                    RewindTo::Selection(_) => ("To selection".into(), "Selection".into()),
                    RewindTo::FileStart(_) => ("To start".into(), "Start".into()),
                };
                // The row of a phone held sideways is 43 px wide.
                if state.status.sideways().get() { short } else { text }
            })
            menu_class="go-to-btn"
            menu_title="Other places to go to"
            menu_off=off
            is_open=is_open(state, LayerPanel::GoTo)
            toggle_menu=toggles(state, LayerPanel::GoTo)
            panel_style="min-width: 210px;"
        >
            <div class="layer-panel-title">"Go to"</div>
            {move || place("Last play start", "last-start-opt", state.playback.last_start().get(), "Not played yet")}
            {move || {
                playback::track_play_start(&state);
                let start = playback::selection_to_play(&state).map(|s| s.time_start);
                place("Start of selection", "selection-start-opt", start, "No selection")
            }}
            <button
                class="layer-panel-opt"
                on:click=move |_| {
                    playback::go_to_file_start(&state);
                    close_menu(state);
                }
            >"Start of recording"</button>
        </ActionButton>
    }
}

#[component]
fn StopButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let idle = move || {
        !microphone::stop_is_for_mic(&state)
            && !state.playback.is_playing().get()
            && state.playback.held().with(Option::is_none)
    };
    let press = move |_| {
        if untrack(|| microphone::stop_is_for_mic(&state)) {
            wasm_bindgen_futures::spawn_local(async move {
                microphone::stop_live(&state).await;
            });
        } else {
            playback::stop_and_return(&state);
        }
    };
    // In the order of `stop_live`.
    let title = move || {
        if !microphone::stop_is_for_mic(&state) {
            return "Stop, and go back to where playback started".to_string();
        }
        let does = if state.recording_now() && !microphone::recording_was_cancelled(&state) {
            "Stop recording"
        } else if microphone::is_starting(&state, MicPendingAction::Record) {
            "Cancel recording"
        } else if state.sound_in() {
            "Stop monitoring"
        } else if microphone::is_starting(&state, MicPendingAction::Arm) {
            "Cancel new live recording"
        } else {
            "Cancel monitoring"
        };
        let key = if microphone::space_is_for_mic(&state) { " (Space)" } else { "" };
        format!("{does}{key}")
    };
    view! {
        <button
            class="layer-btn stop-btn"
            disabled=idle
            title=title
            on:click=press
        >
            <span class="layer-btn-value"><Icon kind=Icon::Stop/></span>
            <span class="layer-btn-category">"Stop"</span>
        </button>
    }
}

#[component]
fn MarkButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let count = Memo::new(move |_| state.viewmode.bookmarks().with(Vec::len));
    let rows = move || {
        let marks = state.viewmode.bookmarks().get();
        let row = move |(i, mark): (usize, crate::state::Bookmark)| {
            view! {
                <div class="mark-row">
                    <button
                        class="layer-panel-opt mark-row-go"
                        on:click=move |_| marks::go_to(&state, mark.time)
                    >
                        <span class="mark-number">{i + 1}</span>
                        {format_time_display(mark.time, 2)}
                    </button>
                    <button
                        class="mark-row-delete"
                        aria-label=format!("Delete mark {}", i + 1)
                        title="Delete mark"
                        on:click=move |_| marks::remove(&state, i)
                    ><Icon kind=Icon::Close/></button>
                </div>
            }
        };
        marks.into_iter().enumerate().map(row).collect_view()
    };
    view! {
        <ActionButton
            class="mark-action"
            top_class="mark-btn"
            icon=Signal::stored(Some(Icon::Flag))
            name="Mark"
            title="Mark this time (M)"
            press=Callback::new(move |()| marks::add(&state))
            off=Signal::derive(move || off::no_recording(state))
            value=Signal::derive(move || marks::count_text(count.get()))
            menu_class="marks-list-btn"
            menu_title="List of marks"
            menu_off=Signal::derive(move || off::no_recording(state))
            is_open=is_open(state, LayerPanel::Marks)
            toggle_menu=toggles(state, LayerPanel::Marks)
            panel_style="min-width: 210px;"
        >
            <div class="layer-panel-title">"Marks"</div>
            <Show
                when=move || count.get() != 0
                fallback=|| view! { <div class="marks-empty">"No marks yet. Press Mark or M to add one."</div> }
            >
                <div class="mark-rows">{rows}</div>
                <hr />
                <OffButton
                    class="layer-panel-opt marks-keep"
                    off=Signal::derive(move || off::one_recording(state))
                    on_press=Callback::new(move |_| {
                        marks::keep_as_annotations(&state);
                        close_menu(state);
                    })
                >"Keep as annotations"</OffButton>
                <button
                    class="layer-panel-opt marks-delete-all"
                    on:click=move |_| {
                        marks::remove_all(&state);
                        close_menu(state);
                    }
                >"Delete all marks"</button>
            </Show>
        </ActionButton>
    }
}

/// The time changes this often: it is compared with the playhead beside it, so it is
/// quicker than other numbers.
const CLOCK_MS: f64 = 100.0;

/// The play position and the length of what is open.
#[component]
fn PlayTime() -> impl IntoView {
    let state = expect_context::<AppState>();
    let now = at_pace(
        CLOCK_MS,
        move || {
            let playing = state.playback.is_playing().get();
            state.playback.held().track();
            state.playback.playhead_time().track();
            state.mic.live_data_cols().track();
            playback::track_play_start(&state);
            state.library.files().track();
            let moves = playing || state.sound_in();
            (moves, playback::position(&state), playback::length(&state))
        },
        |shown, newest| shown.0 && newest.0,
    );
    let text = move |seconds: f64| format_time_display(seconds.max(0.0), 2);
    view! {
        <div class="play-time" class:none=move || state.no_recording_open()>
            <span class="play-time-now">{move || text(now.get().1)}</span>
            <span class="play-time-length">
                {move || match now.get().2 {
                    _ if state.mic_shown() => "live".to_string(),
                    length => format!("of {}", text(length)),
                }}
            </span>
        </div>
    }
}
