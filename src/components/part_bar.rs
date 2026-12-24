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
use crate::region::text::{facts, so_far};
use crate::region::{self, Auto, Channels, Found, Kind, Needs, Pick, Why, Work};
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState};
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
        Kind::Call if state.call_detection.detected().with(Vec::is_empty) => Some(Off::NoCalls),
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

#[component]
fn PartOption(
    pick: Pick,
    icon: Option<Icon>,
    label: &'static str,
    detail: Option<&'static str>,
    class: &'static str,
    #[prop(into)] off: Signal<Option<Off>>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let menu = expect_context::<MenuOpen>();
    let sel = move || state.region.pick().get() == pick;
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

fn annotate(state: AppState, part: &region::Part) {
    select(state, part);
    crate::components::overflow_menu::annotate_selection(&state);
}

fn zoom_to(state: AppState, part: &region::Part) {
    crate::view_zoom::zoom_to_selection(state, part.selection());
}

#[component]
fn PartMenu(needs: &'static Needs) -> impl IntoView {
    let state = expect_context::<AppState>();
    let no_part = Signal::derive(move || match region::find(state, needs) {
        Ok(f) if f.part.kind != Kind::Microphone => None,
        Ok(_) => Some(Off::StopListening),
        Err(_) => Some(Off::NoPart),
    });
    view! {
        <PartOption
            pick=Pick::Auto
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
                    icon=Some(kind.icon())
                    label=kind.label()
                    detail=kind.detail()
                    class=kind.class()
                    off=Signal::derive(move || kind_off(state, kind))
                />
            })
            .collect_view()}
        <hr/>
        <PartAction label="Select this part" off=no_part act=select/>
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
        let sel = move || state.region.channels().get() == view;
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
                    None => "Same as the Ch menu".to_string(),
                    Some(v) => name_of(v),
                }}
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
fn PartSteps(found: Memo<Result<Found, Why>>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let part = move || found.with(|f| f.as_ref().ok().map(|f| f.part.clone()));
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

#[component]
pub fn PartBar(needs: &'static Needs) -> impl IntoView {
    let state = expect_context::<AppState>();
    let found = Memo::new(move |_| region::find(state, needs));
    let kind = Memo::new(move |_| found.with(|f| f.as_ref().ok().map(|f| f.part.kind)));
    let locked = Memo::new(move |_| found.with(|f| f.as_ref().is_ok_and(|f| f.locked)));
    let work = move || state.region.work().get();

    let title = move || {
        // The choice, when there is no part, so that it can be seen and changed.
        let chosen = || state.region.pick().get().kind().filter(|k| needs.takes(*k));
        kind.get().or_else(chosen).map_or("Auto", Kind::label)
    };
    let is_auto = move || {
        found.with(|f| {
            f.as_ref()
                .is_ok_and(|f| f.auto && f.part.kind != Kind::Microphone)
        })
    };
    let line = move || match found.get() {
        Ok(f) => so_far(&f.part, work()).unwrap_or_else(|| facts(&f.part, (needs.uses_band)(state))),
        Err(why) => why.text(state.status.is_mobile().get()).to_string(),
    };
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
                    title="Part of the recording to measure"
                    label=ToChildren::to_children(move || view! {
                        <span class="part-icon">
                            {move || view! { <Icon kind=kind.get().map_or(Icon::Wave, Kind::icon)/> }}
                        </span>
                        <span class="part-name">
                            {title}
                            <Show when=is_auto><span class="part-auto">"auto"</span></Show>
                        </span>
                    })
                >
                    <PartMenu needs/>
                </MenuButton>
                <OffButton
                    class="part-lock"
                    title=Signal::derive(move || {
                        if locked.get() {
                            "Follow the choice at the left again".to_string()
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
                <span class="part-facts" title=line>{line}</span>
                {move || paused.get().then(|| view! {
                    <button
                        class="part-go-on"
                        on:click=move |_| state.region.go_on().update(|n| *n = n.wrapping_add(1))
                    >"Measure the rest"</button>
                })}
                {move || kind.get().is_some_and(Kind::is_item).then(|| view! { <PartSteps found/> })}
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
