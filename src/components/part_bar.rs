//! The bar at the top of a sidebar tab that says which part of the sound the
//! tab is about, and changes it (`crate::region`).
//!
//! `RightSidebar` draws it for every tab that has `region::tabs::needs`, so a
//! tab cannot leave it out. It has the same height in every state.

use crate::audio::channel_layout::{choice_name, choices};
use crate::audio::source::ChannelView;
use crate::components::icons::Icon;
use crate::components::menu_button::{MenuButton, MenuOpen};
use crate::components::off_button::OffButton;
use crate::off::{self, Off};
use crate::region::step::{self, Dir};
use crate::region::text::{facts, so_far, why_auto};
use crate::region::{self, Auto, Channels, Found, Kind, Needs, Pick, Why, Work};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState};
use crate::web_util::at_reading_pace;
use leptos::prelude::*;

/// Why `kind` cannot be chosen now. Tracked.
fn kind_off(state: AppState, kind: Kind) -> Option<Off> {
    if state.library.current_index().get().is_none() {
        return Some(Off::NoRecording);
    }
    match kind {
        Kind::Selection if state.interaction.selection().get().is_none() => Some(Off::NoSelection),
        Kind::Annotation if state.annotations.selected_ids().with(Vec::is_empty) => {
            Some(Off::NoAnnotationSelected)
        }
        Kind::Annotation if region::annotated_selection(state).is_none() => {
            Some(Off::NoAnnotationTimes)
        }
        Kind::Call if !step::searched(state) => Some(Off::CallsNotSearched),
        Kind::Call if state.call_detection.detected().with(|c| c.is_empty()) => Some(Off::NoCalls),
        _ => None,
    }
}

/// What Auto is in this tab.
fn auto_detail(auto: Auto) -> &'static str {
    match auto {
        Auto::WholeFile => "Whole file in this tab",
        Auto::SelectedElseWhole => "Selection or annotation, else whole file",
        Auto::SelectedElseInView => "Selection or annotation, else in view",
        Auto::PlayingElseSelectedElseInView => {
            "Play position while playing, else selection or in view"
        }
    }
}

/// What the menu shows as chosen: the choice that the part shown came from.
fn shown_pick(state: AppState, found: &Result<Found, Why>) -> Pick {
    match found {
        Ok(f) if f.locked => Pick::ALL
            .into_iter()
            .find(|p| p.kind() == Some(f.part.kind))
            .unwrap_or_default(),
        Ok(f) if f.auto => Pick::Auto,
        _ => state.region.pick().get(),
    }
}

/// On a phone the sidebar covers the main view: close it to show what an
/// action did there.
fn show_main_view(state: AppState) {
    if state.status.is_mobile().get_untracked() {
        state.panels.right_collapsed().set(true);
    }
}

#[component]
fn PartOption(
    pick: Pick,
    /// The choice shown: see [`shown_pick`].
    shown: Memo<Pick>,
    icon: Option<Icon>,
    label: &'static str,
    detail: Option<&'static str>,
    class: &'static str,
    #[prop(into)] off: Signal<Option<Off>>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let menu = expect_context::<MenuOpen>();
    let sel = move || shown.get() == pick;
    view! {
        <button
            class=move || format!("layer-panel-opt part-opt {class}{}", off::class(off.get()))
            class:sel=sel
            role="option"
            aria-selected=move || sel().to_string()
            aria-disabled=move || off::aria(off.get())
            title=move || off::title(state, "", off.get())
            on:click=move |ev| {
                if off::refused(state, &ev, || off.get()) {
                    return;
                }
                region::choose(state, pick);
                menu.close();
            }
        >
            <span class="part-icon">{icon.map(|kind| view! { <Icon kind/> })}</span>
            <span>
                {label}
                {detail.map(|d| view! { <span class="part-opt-detail">{d}</span> })}
            </span>
        </button>
    }
}

/// "Select this part" and the others: what to do with the part shown.
#[component]
fn PartAction(
    label: &'static str,
    #[prop(into)] off: Signal<Option<Off>>,
    act: fn(AppState, &region::Part),
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let menu = expect_context::<MenuOpen>();
    view! {
        <OffButton
            class="layer-panel-opt part-opt"
            off=off
            on_press=Callback::new(move |_| {
                if let Some(part) = step::part_now(state) {
                    act(state, &part);
                }
                menu.close();
            })
        >
            <span class="part-icon"></span>
            <span>{label}</span>
        </OffButton>
    }
}

fn select(state: AppState, part: &region::Part) {
    state.interaction.selection().set(Some(part.selection()));
    state
        .interaction
        .active_focus()
        .set(Some(ActiveFocus::TransientSelection));
}

fn select_and_show(state: AppState, part: &region::Part) {
    select(state, part);
    show_main_view(state);
}

fn annotate(state: AppState, part: &region::Part) {
    select(state, part);
    crate::components::overflow_menu::annotate_selection(&state);
}

fn zoom_to(state: AppState, part: &region::Part) {
    crate::view_zoom::zoom_to_selection(state, part.selection());
    show_main_view(state);
}

#[component]
fn PartMenu(needs: &'static Needs, found: Memo<Result<Found, Why>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let no_part = Signal::derive(move || {
        found.with(|f| match f {
            Ok(f) if f.part.kind != Kind::Microphone => None,
            Ok(_) => Some(Off::StopListening),
            Err(_) => Some(Off::NoPart),
        })
    });
    let shown = Memo::new(move |_| found.with(|f| shown_pick(state, f)));
    let touch = state.status.is_mobile().get_untracked();
    view! {
        <PartOption
            pick=Pick::Auto
            shown
            icon=None
            label="Auto"
            detail=Some(auto_detail(needs.auto))
            class=""
            off=Signal::stored(None)
        />
        {Pick::ALL
            .into_iter()
            .filter_map(|pick| Some((pick, pick.kind()?)))
            .filter(|(_, kind)| needs.takes(*kind))
            .map(|(pick, kind)| view! {
                <PartOption
                    pick
                    shown
                    icon=Some(kind.icon())
                    label=kind.label()
                    detail=kind.detail(touch)
                    class=kind.class()
                    off=Signal::derive(move || kind_off(state, kind))
                />
            })
            .collect_view()}
        <hr/>
        <PartAction label="Select this part" off=no_part act=select_and_show/>
        <PartAction label="Annotate this part" off=no_part act=annotate/>
        <PartAction label="Zoom to this part" off=no_part act=zoom_to/>
    }
}

/// The channel choices for the sidebar, or the text when there is no choice.
#[component]
fn PartChannels(needs: &'static Needs, found: Memo<Result<Found, Why>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    // The open recording's channels: how many, and their layout.
    let layout = Memo::new(move |_| {
        let index = state.library.current_index().get()?;
        state.library.files().with(|files| {
            let source = &files.get(index)?.audio.source;
            Some((source.channel_count(), source.channel_layout()))
        })
    });
    let name_of = move |view: ChannelView| {
        let (count, layout) = layout.get().unwrap_or((1, None));
        match (view, count) {
            (ChannelView::Channel(0), 2) => "Left".to_string(),
            (ChannelView::Channel(1), 2) => "Right".to_string(),
            (ChannelView::Difference, _) => "Left minus right".to_string(),
            _ => choice_name(view, count, layout.as_ref()),
        }
    };
    let shown = move || {
        let of_part = found.with(|f| f.as_ref().ok().map(|f| f.part.sound.key.view));
        // Without a part, the channels that the next one will have.
        let next = || {
            let view = needs.view(state);
            let index = state.library.current_index().get()?;
            state
                .library
                .files()
                .with(|files| Some(files.get(index)?.audio.source.shown_view(view)))
        };
        of_part.or_else(next).map_or(String::new(), name_of)
    };
    // The channels without a choice in the bar.
    let own_choice = move || {
        let view = needs.view_with(state, None);
        let index = state.library.current_index().get();
        state.library.files().with(|files| {
            let file = index.and_then(|i| files.get(i));
            file.map_or(view, |f| f.audio.source.shown_view(view))
        })
    };
    let live = move || found.with(|f| f.as_ref().is_ok_and(|f| f.part.kind == Kind::Microphone));
    let options = Memo::new(move |_| {
        let Some((n, layout)) = layout.get().filter(|_| !live()) else {
            return Vec::new();
        };
        let (stereo, mono) = match n {
            0 | 1 => return Vec::new(),
            2 => (
                Vec::new(),
                vec![
                    ChannelView::MonoMix,
                    ChannelView::Channel(0),
                    ChannelView::Channel(1),
                    ChannelView::Difference,
                ],
            ),
            _ => choices(n, layout.as_ref()),
        };
        match needs.channels {
            Channels::Any => stereo.into_iter().chain(mono).collect(),
            Channels::One => (0..n).map(ChannelView::Channel).collect(),
            Channels::LeftAndRight => stereo,
            Channels::Detectors => Vec::new(),
        }
    });
    let option = move |view: Option<ChannelView>| {
        let menu = expect_context::<MenuOpen>();
        // A choice that this tab doesn't have is one of another tab's, or of
        // another file's.
        let sel = move || {
            let chosen = state.region.channels().get();
            chosen.filter(|v| options.with(|o| o.contains(v))) == view
        };
        view! {
            <button
                class="layer-panel-opt"
                class:sel=sel
                role="option"
                aria-selected=move || sel().to_string()
                on:click=move |_| {
                    state.region.channels().set(view);
                    menu.close();
                }
            >
                {move || match view {
                    None => format!("Auto: {}", name_of(own_choice())),
                    Some(v) => name_of(v),
                }}
                {view.is_none().then(|| view! {
                    <span class="part-opt-detail">"Follows the Channel menu"</span>
                })}
            </button>
        }
    };
    // Two channels with no menu are named together.
    let name = move || {
        let two = layout.get().is_some_and(|(n, _)| n == 2);
        if needs.channels == Channels::LeftAndRight && two {
            "Left and right".to_string()
        } else {
            shown()
        }
    };
    move || {
        if options.with(Vec::is_empty) {
            // Nothing to say of a recording with one channel.
            let one = layout.get().is_none_or(|(n, _)| n < 2) || live();
            return (!one)
                .then(|| view! { <div class="part-row"><span class="part-channels-text">{name}</span></div> })
                .into_any();
        }
        view! {
            <div class="part-row">
            <MenuButton
                class="part-channels"
                menu_class="part-channel-menu"
                title="Channels to measure"
                label=ToChildren::to_children(move || view! { <span class="part-channels-name">{name}</span> })
            >
                {option(None)}
                {move || options.get().into_iter().map(|v| option(Some(v))).collect_view()}
            </MenuButton>
            </div>
        }
        .into_any()
    }
}

/// The buttons for the previous and the next annotation, pulse or call.
#[component]
fn PartSteps(needs: &'static Needs, found: Memo<Result<Found, Why>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let part = move || {
        let shown = found.with(|f| f.as_ref().ok().map(|f| f.part.clone()));
        shown.or_else(|| region::before_first_pulse(state, needs))
    };
    let button = move |dir: Dir, icon: Icon, word: &'static str| {
        let off = Signal::derive(move || {
            let p = part()?;
            (step::has(state, &p, dir) == Some(false)).then_some(Off::NoMoreItems)
        });
        let busy = Memo::new(move |_| state.region.stepping().get() == Some(dir));
        let title = Signal::derive(move || {
            let kind = part().map_or("", |p| p.kind.label()).to_lowercase();
            if busy.get() {
                format!(
                    "Looking for the {} {kind}. Press to stop.",
                    word.to_lowercase()
                )
            } else {
                format!("{word} {kind}")
            }
        });
        view! {
            <OffButton
                class=Signal::derive(move || {
                    if busy.get() { "part-step busy" } else { "part-step" }.to_string()
                })
                title=title
                off=off
                on_press=Callback::new(move |_| {
                    if let Some(p) = untrack(part) {
                        step::step(state, &p, dir);
                    }
                })
            >
                <Icon kind=icon/>
            </OffButton>
        }
    };
    view! {
        <span class="part-steps">
            {button(Dir::Previous, Icon::ArrowLeft, "Previous")}
            {button(Dir::Next, Icon::ArrowRight, "Next")}
        </span>
    }
}

/// A measurement for the bar's part has taken a moment, or has stopped. A
/// quick one changes nothing in the bar. Tracked.
fn slow_work(state: AppState) -> Signal<bool> {
    const SLOW_MS: i32 = 300;
    let measures = Memo::new(move |_| matches!(state.region.work().get(), Work::Measuring(_)));
    let slow = RwSignal::new(false);
    let run = StoredValue::new(0u32);
    Effect::new(move |_| {
        let this = run.with_value(|r| r.wrapping_add(1));
        run.set_value(this);
        slow.set(false);
        if measures.get() {
            leptos::task::spawn_local(async move {
                crate::web_util::sleep_ms(SLOW_MS).await;
                if run.try_get_value() == Some(this) {
                    slow.set(true);
                }
            });
        }
    });
    Signal::derive(move || {
        slow.get() || matches!(state.region.work().get(), Work::Paused(_) | Work::Failed)
    })
}

#[component]
pub fn PartBar(needs: &'static Needs) -> impl IntoView {
    let state = expect_context::<AppState>();
    let found = Memo::new(move |_| region::find(state, needs));
    // Without a part, the kind that was chosen, so that it can be seen and
    // changed.
    let kind = Memo::new(move |_| {
        let chosen = || state.region.pick().get().kind().filter(|k| needs.takes(*k));
        found
            .with(|f| f.as_ref().ok().map(|f| f.part.kind))
            .or_else(chosen)
    });
    let locked = Memo::new(move |_| found.with(|f| f.as_ref().is_ok_and(|f| f.locked)));
    let work = move || state.region.work().get();

    let title = move || kind.get().map_or("Auto", Kind::label);
    let newest_line = move || match found.get() {
        Ok(f) if f.auto && f.part.kind != Kind::Microphone => {
            format!(
                "Auto\u{a0}\u{b7} {}",
                facts(&f.part, (needs.uses_band)(state))
            )
        }
        Ok(f) => facts(&f.part, (needs.uses_band)(state)),
        Err(why) => why.text().to_string(),
    };
    let line = at_reading_pace(
        move || (kind.get(), locked.get(), newest_line()),
        move |shown, newest| {
            (shown.0, shown.1) == (newest.0, newest.1) && state.playback.is_playing().get()
        },
    );
    let line = move || line.with(|l| l.2.clone());
    let is_slow = slow_work(state);
    // On the second line, in place of the facts that don't fit on the first.
    let note = move || {
        let f = found.get().ok()?;
        let so_far = so_far(&f.part, work()).filter(|_| is_slow.get());
        so_far.or_else(|| {
            let kind = state.region.pick().get().kind()?;
            let auto = f.auto && f.part.kind != Kind::Microphone;
            auto.then(|| why_auto(kind, needs.takes(kind)))
        })
    };
    let steps = Memo::new(move |_| {
        found.with(|f| match f {
            Ok(f) => f.part.kind.is_item(),
            Err(why) => matches!(why, Why::NoPulse | Why::LookingForPulse),
        })
    });
    let lock_off = Signal::derive(move || {
        found.with(|f| match f {
            Ok(f) if f.part.kind == Kind::Microphone => Some(Off::StopListening),
            Ok(_) => None,
            Err(_) => Some(Off::NoPart),
        })
    });
    // Share measured, 0 to 1. `None` while nothing is being measured.
    let share = move || {
        let part_len = found.with(|f| f.as_ref().ok().map(|f| f.part.len()))?;
        match work() {
            Work::Measuring(n) | Work::Paused(n) => Some(n as f64 / part_len.max(1) as f64),
            _ => None,
        }
    };
    let paused = Memo::new(move |_| matches!(work(), Work::Paused(_)));
    let left_out = move || {
        found.with(|f| match f {
            Ok(_) => false,
            Err(Why::ZeroCrossing) => needs.zero_crossing,
            Err(why) => needs.works_without && !why.is_no_item(),
        })
    };

    view! {
        <div
            class=move || format!("part-bar {}", kind.get().map_or("", Kind::class))
            style:display=move || if left_out() { "none" } else { "" }
            class:locked=move || locked.get()
        >
            <div class="part-row">
                <MenuButton
                    class="part-button"
                    menu_class="part-menu"
                    title=if needs.lists {
                        "Part of the recording to list"
                    } else {
                        "Part of the recording to measure"
                    }
                    label=ToChildren::to_children(move || view! {
                        <span class="part-icon">
                            {move || view! { <Icon kind=kind.get().map_or(Icon::Wave, Kind::icon)/> }}
                        </span>
                        <span class="part-name">
                            {title}
                        </span>
                    })
                >
                    <PartMenu needs found/>
                </MenuButton>
                <OffButton
                    class="part-lock"
                    title=Signal::derive(move || {
                        if locked.get() {
                            let back_to = state.region.pick().get().kind().map_or("Auto", Kind::label);
                            format!("Go back to \"{back_to}\"")
                        } else {
                            "Keep exactly this part while the selection, view or play position changes".to_string()
                        }
                    })
                    off=lock_off
                    on_press=Callback::new(move |_| {
                        if locked.get_untracked() {
                            region::unlock(state);
                        } else if let Ok(f) = found.get_untracked() {
                            region::lock(state, &f.part);
                        }
                    })
                >
                    {move || if locked.get() { "Unlock" } else { "Lock" }}
                </OffButton>
            </div>
            <div class="part-line">
                <span
                    class="part-facts"
                    class:with-note=move || note().is_some()
                    title=line
                >
                    <span class="part-times">{line}</span>
                    {move || note().map(|n| view! { <span class="part-note">{n}</span> })}
                </span>
                {move || paused.get().then(|| view! {
                    <button
                        class="part-go-on"
                        on:click=move |_| state.region.go_on().update(|n| *n = n.wrapping_add(1))
                    >"Measure the rest"</button>
                })}
                {move || steps.get().then(|| view! { <PartSteps needs found/> })}
            </div>
            <PartChannels needs found/>
            <div class="part-progress" class:on=move || share().is_some()>
                <div style:width=move || format!("{:.1}%", share().unwrap_or(0.0) * 100.0)></div>
            </div>
        </div>
    }
}

/// The part's place along the time axis of the spectrogram, while a tab is
/// open that shows a part. A DOM element, so it does not redraw the
/// spectrogram. Not for the whole file or the view, which would be a line
/// under all of it.
#[component]
pub fn PartMark() -> impl IntoView {
    let state = expect_context::<AppState>();
    let place = Memo::new(move |_| {
        let needs = region::open_tab(state)?;
        let found = region::find(state, needs).ok()?;
        let kind = found.part.kind;
        let plain = matches!(kind, Kind::WholeFile | Kind::InView);
        if (plain && !found.locked)
            || kind == Kind::Microphone
            || crate::view_3d::shown(state)
            || state.viewmode.clean_view().get()
        {
            return None;
        }
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        let w = state.viewmode.spectrogram_canvas_width().get();
        let (from, to) = crate::pip::focus::visible_range(state)?;
        let (start, end) = found.part.secs();
        let x = |t: f64| ((t - from) / (to - from) * w).clamp(0.0, w);
        (end > from && start < to).then(|| (x(start), (x(end) - x(start)).max(3.0), kind))
    });
    view! {
        <Show when=move || place.with(Option::is_some)>
            <div
                class=move || format!("part-mark {}", place.get().map_or("", |p| p.2.class()))
                style:left=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.0))
                style:width=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.1))
            ></div>
        </Show>
    }
}
