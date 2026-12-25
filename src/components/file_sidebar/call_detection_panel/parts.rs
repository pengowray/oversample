//! Controls shared by every method in the Call detection tab: the settings
//! button and the line under it that lists the settings in force, the
//! progress and Stop while a model runs, the pin that shows a row above the
//! spectrogram, the folds, and the section headings.

use crate::components::icons::Icon;
use crate::measure::now_ms;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::{html, prelude::*};
use wasm_bindgen::JsCast;

/// The gear button beside the method's main action. It opens the settings
/// inline, under the line that lists them, so they are never cut off at the
/// sidebar's edge and never sit behind another layer.
pub(super) fn settings_button(open: RwSignal<bool>) -> impl IntoView {
    view! {
        <button
            class="cd-gear"
            class:open=move || open.get()
            title="Settings"
            aria-label="Settings"
            aria-expanded=move || open.get().to_string()
            on:click=move |_| open.update(|v| *v = !*v)
        >
            <Icon kind=Icon::Settings />
        </button>
    }
}

/// The line listing the settings in force: facts separated by middle dots. It
/// wraps between facts, and in a fact that is longer than a line. A press on it
/// opens or closes the settings, like the gear.
fn facts_line(
    open: RwSignal<bool>,
    facts: impl Fn() -> Vec<String> + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <button
            class="cd-in-force"
            aria-expanded=move || open.get().to_string()
            title="Settings"
            on:click=move |_| open.update(|v| *v = !*v)
        >
            {move || {
                facts()
                    .into_iter()
                    .map(|f| view! { <span class="cd-fact">{f}</span> })
                    .collect::<Vec<_>>()
            }}
        </button>
    }
}

/// While the "Call detection results" overlay is switched off and a recording
/// is open: a note that says so, with the button that switches it on.
fn hidden_note(state: AppState) -> impl IntoView {
    move || {
        (!state.boxes_on() && state.current_file_id_tracked().is_some()).then(|| {
            view! {
                <div class="cd-hidden-note">
                    <span>"Results hidden"</span>
                    <button
                        class="psd-btn cd-show-results"
                        on:click=move |_| crate::overlays::Overlay::Detections.set_shown(state, true)
                    >
                        "Show"
                    </button>
                </div>
            }
        })
    }
}

/// The settings in force ([`facts_line`]), and under them whether the results
/// are hidden.
pub(super) fn in_force_line(
    state: AppState,
    open: RwSignal<bool>,
    facts: impl Fn() -> Vec<String> + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        {facts_line(open, facts)}
        {hidden_note(state)}
    }
}

/// The pin on a row: shows the row's species (or component, or the sound
/// clusters) in a row above the spectrogram, or removes it. A press on it
/// leaves the row's own click alone. Off while the "Call detection results"
/// overlay, which has those rows, is switched off (`off::pin`).
pub(super) fn pin_button(
    state: AppState,
    name: String,
    pinned: impl Fn() -> bool + Clone + Send + Sync + 'static,
    toggle: impl Fn() + 'static,
) -> impl IntoView {
    let (p1, p2, p3) = (pinned.clone(), pinned.clone(), pinned);
    let label = {
        let name = name.clone();
        move || {
            if p3() {
                format!("Remove {name} from above the spectrogram")
            } else {
                format!("Show {name} above the spectrogram")
            }
        }
    };
    view! {
        <button
            class="cd-pin"
            class:on=move || p1()
            class:disabled=move || crate::off::pin(state).is_some()
            aria-disabled=move || crate::off::aria(crate::off::pin(state))
            aria-pressed=move || p2().to_string()
            aria-label=label.clone()
            title=move || crate::off::title(state, label(), crate::off::pin(state))
            on:click=move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                if crate::off::refused(state, &ev, || crate::off::pin(state)) {
                    return;
                }
                toggle();
            }
        >
            <Icon kind=Icon::Pin />
        </button>
    }
}

/// Text that always has room for `longest`, so what is under it does not move
/// when the text changes.
pub(super) fn steady_text(text: String, longest: String) -> impl IntoView {
    view! { <span class="cd-steady" data-longest=longest><span>{text}</span></span> }
}

/// What a run is doing.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Busy {
    pub(super) text: String,
    /// The longest text the run can have. The row is always high enough for it.
    pub(super) longest: String,
    /// The share done, 0 to 1.
    pub(super) done: Option<f64>,
}

/// The longer of two texts.
pub(super) fn longer(a: String, b: String) -> String {
    if b.chars().count() > a.chars().count() {
        b
    } else {
        a
    }
}

/// False for the second click of a double click. Stop is where Analyse is, so
/// that click would undo what the first one did.
fn first_click(ev: &web_sys::MouseEvent) -> bool {
    ev.detail() < 2
}

fn stop_button(state: AppState, button: NodeRef<html::Button>) -> impl IntoView {
    view! {
        <button
            node_ref=button
            class="psd-btn detection-stop-btn"
            on:click=move |ev| if first_click(&ev) { crate::classifier::cancel(state) }
        >"Stop"</button>
    }
}

/// Empty while there is no share to show.
fn progress_bar(done: Option<f64>) -> impl IntoView {
    view! {
        <div class="detection-progress">
            {done.map(|share| view! {
                <div class="detection-progress-fill" style=format!("width:{:.1}%", share * 100.0)></div>
            })}
        </div>
    }
}

/// In place of the action, with no recording open. Reactive.
pub(super) fn no_recording(state: AppState) -> impl IntoView {
    use crate::region::Why;
    let why = match state.timeline.active().with(Option::is_some) {
        true => Why::Timeline,
        false => Why::NoRecording,
    };
    view! { <div class="detection-status-note">{why.text()}</div> }
}

/// In place of the action while its models are downloaded.
pub(super) fn download_progress(text: String, share: f64) -> impl IntoView {
    view! {
        <div class="cd-progress-text">{text}</div>
        {progress_bar(Some(share))}
    }
}

/// A run that another method started, in a method that starts none
/// ([`action_block`]): what it is doing, Stop, and a progress bar.
pub(super) fn busy_row(state: AppState, busy: Busy) -> impl IntoView {
    view! {
        <div class="detection-busy-row">
            {steady_text(busy.text, busy.longest)}
            {stop_button(state, NodeRef::new())}
        </div>
        {progress_bar(busy.done)}
    }
}

/// Keeps the keyboard focus on the button that takes the place of the one it
/// was on: Stop (`stop`) when a run starts, and when it ends the button of
/// `action` in the place of the one that was pressed. Only for the keyboard:
/// after a mouse click the space bar must still play the recording. Returns
/// what to call with each click on `action` or Stop.
fn keep_focus(
    runs: Memo<bool>,
    action: NodeRef<html::Div>,
    stop: NodeRef<html::Button>,
) -> impl Fn(&web_sys::MouseEvent) + Copy {
    // A run starts at once. A later one was not started by that key.
    const STARTS_WITHIN_MS: f64 = 1000.0;
    let key_ms = StoredValue::new(f64::NEG_INFINITY);
    let mouse_ms = StoredValue::new(f64::NEG_INFINITY);
    let pressed = StoredValue::new(0);
    let buttons = |action: &web_sys::HtmlDivElement| {
        let all = action.query_selector_all("button").ok();
        let all = all
            .into_iter()
            .flat_map(|l| (0..l.length()).map(move |i| l.item(i)));
        all.flatten().collect::<Vec<web_sys::Node>>()
    };
    let focused = || document().active_element();
    Effect::new(move |before: Option<bool>| {
        let runs = runs.get();
        if before.is_none_or(|b| b == runs) {
            return runs;
        }
        let by_key = match runs {
            true => now_ms() - key_ms.get_value() < STARTS_WITHIN_MS,
            // Stop, clicked with the mouse while it had the focus.
            false if now_ms() - mouse_ms.get_value() < STARTS_WITHIN_MS => false,
            false => focused().is_some_and(|e| {
                // No button is `:focus-visible` in a tab that is not in front.
                (stop.get_untracked()).is_some_and(|stop| e.is_same_node(Some(&stop)))
                    && (e.matches(":focus-visible").unwrap_or(false)
                        || key_ms.get_value().is_finite())
            }),
        };
        if by_key {
            request_animation_frame(move || {
                // The tab can be closed before this frame.
                let (Some(Some(action)), Some(Some(stop))) =
                    (action.try_get_untracked(), stop.try_get_untracked())
                else {
                    return;
                };
                let is_free = focused().is_none_or(|e| {
                    e.tag_name() == "BODY"
                        || e.is_same_node(Some(&stop))
                        || action.contains(Some(&e))
                });
                let to = match runs {
                    true => Some(stop.unchecked_into::<web_sys::Node>()),
                    false => {
                        let all = buttons(&action);
                        let place = pressed.try_get_value().unwrap_or(0);
                        all.get(place).or(all.first()).cloned()
                    }
                };
                let to = to.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
                if let Some(to) = to.filter(|_| is_free) {
                    // The user can have scrolled down to the results.
                    let options = web_sys::FocusOptions::new();
                    options.set_prevent_scroll(true);
                    let _ = to.focus_with_options(&options);
                }
            });
        }
        runs
    });
    move |ev| {
        let (key, mouse) = match ev.detail() {
            0 => (now_ms(), f64::NEG_INFINITY),
            _ => (f64::NEG_INFINITY, now_ms()),
        };
        key_ms.set_value(key);
        mouse_ms.set_value(mouse);
        let on = ev.target().and_then(|t| t.dyn_into::<web_sys::Node>().ok());
        if let Some((action, on)) = action.get_untracked().zip(on) {
            let place = buttons(&action).iter().position(|b| b.contains(Some(&on)));
            if let Some(place) = place {
                pressed.set_value(place);
            }
        }
    }
}

/// A key that is held down presses a button once. Stop gets the focus from
/// Analyse, so the next press would stop what the first one started.
fn no_key_repeat(ev: web_sys::KeyboardEvent) {
    if ev.repeat() && ev.key() == "Enter" {
        ev.prevent_default();
    }
}

/// The top of a method that runs a model: its action (`action`: Download,
/// Analyse) with the settings button beside it, and the settings in force.
/// While `busy` has a run, its progress bar, Stop and what it is doing are over
/// them. Both always have their room, also for `longest`, the longest text of a
/// run, so what is under them does not move when a run starts or ends. The
/// settings button stays in reach.
pub(super) fn action_block(
    state: AppState,
    settings_open: RwSignal<bool>,
    action: impl Fn() -> AnyView + Send + Sync + 'static,
    facts: impl Fn() -> Vec<String> + Send + Sync + 'static,
    busy: Memo<Option<Busy>>,
    longest: Memo<String>,
) -> impl IntoView {
    let runs = Memo::new(move |_| busy.with(Option::is_some));
    let text = move || busy.with(|b| b.as_ref().map(|b| b.text.clone()));
    let room = move || {
        let of_run = busy.with(|b| b.as_ref().map(|b| b.longest.clone()));
        longer(longest.get(), of_run.unwrap_or_default())
    };
    let (action_ref, stop_ref) = (NodeRef::new(), NodeRef::new());
    let clicked = keep_focus(runs, action_ref, stop_ref);
    // The second click of a double click on Stop is on the action.
    let before_click = move |ev: web_sys::MouseEvent| {
        if !first_click(&ev) {
            ev.stop_propagation();
        }
    };
    view! {
        <div
            class="cd-run"
            class:running=move || runs.get()
            on:click:capture=move |ev: web_sys::MouseEvent| clicked(&ev)
            on:keydown=no_key_repeat
        >
            <div class="cd-idle">
                <div class="cd-action-row">
                    <div class="cd-action" node_ref=action_ref on:click:capture=before_click>{action}</div>
                    {settings_button(settings_open)}
                </div>
                {facts_line(settings_open, facts)}
            </div>
            <div class="cd-busy">
                <div class="cd-busy-bar">
                    {move || progress_bar(busy.with(|b| b.as_ref().and_then(|b| b.done)))}
                    {stop_button(state, stop_ref)}
                </div>
                <div class="cd-busy-text cd-steady" data-longest=room>
                    {move || text().map(|t| view! { <span class="detection-busy-row">{t}</span> })}
                </div>
            </div>
        </div>
        {hidden_note(state)}
    }
}

/// A section heading with a fact on its right ("In this recording", "2
/// species, 16 windows").
pub(super) fn section_head(
    title: impl IntoView + 'static,
    right: impl IntoView + 'static,
    right_title: impl Fn() -> String + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <div class="cd-head">
            <span class="cd-head-title">{title}</span>
            <span class="cd-head-fact" title=right_title>{right}</span>
        </div>
    }
}

/// A fold: a heading that opens and closes what is under it. Closed until
/// opened; whether it is open is remembered on this device under `name`.
/// With `keep`, the content stays in the page while closed (hidden), for
/// content drawn by a script into its own element.
#[component]
pub(super) fn Fold(
    /// The name the open state is saved under.
    name: &'static str,
    #[prop(into)] title: Signal<String>,
    /// A grey tag after the title ("Experimental").
    #[prop(optional)]
    tag: Option<&'static str>,
    #[prop(optional)] keep: bool,
    /// Called with the new state when the fold opens or closes.
    #[prop(optional)]
    on_toggle: Option<Callback<bool>>,
    children: ChildrenFn,
) -> impl IntoView {
    let open = RwSignal::new(crate::settings::get_fold_open(name));
    let toggle = move |_| {
        let v = !open.get_untracked();
        open.set(v);
        crate::settings::set_fold_open(name, v);
        if let Some(cb) = on_toggle {
            cb.run(v);
        }
    };
    let body = if keep {
        view! {
            <div class="cd-fold-body" style:display=move || if open.get() { "" } else { "none" }>
                {children()}
            </div>
        }
        .into_any()
    } else {
        let children = StoredValue::new(children);
        view! {
            <Show when=move || open.get()>
                <div class="cd-fold-body">{children.with_value(|c| c())}</div>
            </Show>
        }
        .into_any()
    };
    view! {
        <div class="cd-fold" class:open=move || open.get() data-fold=name>
            <button
                class="fine-out-head cd-fold-head"
                class:open=move || open.get()
                aria-expanded=move || open.get().to_string()
                on:click=toggle
            >
                <Icon kind=Icon::ChevronRight />
                <span>{move || title.get()}</span>
                {tag.map(|t| view! { <span class="live-emb-tag">{t}</span> })}
            </button>
            {body}
        </div>
    }
}
