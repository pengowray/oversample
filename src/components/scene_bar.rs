//! Scenes on screen (`crate::scenes`): the "Scenes" button on the overview's
//! row, the violet bar that takes that row's place while a scene is open, and
//! the notice after a scene closes.
//!
//!   ┌──────────────────────────────────────────────────────────────┐
//!   │ Scene  First calls ▾        [Save changes] [Undo] [× Close scene] │
//!   └──────────────────────────────────────────────────────────────┘
//!
//! The View and Hear bars take their violet tint from `.main.scene-open`, and
//! a control with a changed setting its outline from `data-scene-changed` on
//! the same element (`changed_words`). Both are in `style.css`.

use crate::components::icons::Icon;
use crate::components::layer_panel::{layer_opt_class, toggle_panel};
use crate::components::popup::{Align, PopupPanel, Side};
use crate::off;
use crate::scenes::apply::{self, Notice};
use crate::scenes::{edit, MAX_NAME};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlElement, KeyboardEvent, MouseEvent, TouchEvent};

/// How long the notice after a scene closes stays.
const NOTICE_MS: i32 = 8000;

/// The open scene's id. Tracked.
fn open_id(state: AppState) -> Option<String> {
    state
        .scenes
        .open()
        .with(|o| o.as_ref().map(|o| o.id.clone()))
}

/// Whether a scene is open. Tracked.
pub fn is_open(state: AppState) -> bool {
    state.scenes.open().with(Option::is_some)
}

/// The changed controls as words for the `data-scene-changed` attribute.
/// Tracked.
pub fn changed_words(state: AppState) -> Option<String> {
    state.scenes.changed().with(|changed| {
        let words: Vec<_> = changed.iter().map(|c| c.css()).collect();
        (!words.is_empty()).then(|| words.join(" "))
    })
}

/// Moves the keyboard focus to the first button of the menu when the button
/// that opened it was pressed with a key: the menu is at the end of the page,
/// far from it in the tab order.
fn focus_menu_after_key(ev: &MouseEvent) {
    if ev.detail() != 0 {
        return;
    }
    wasm_bindgen_futures::spawn_local(async {
        // The menu is hidden until it has been placed, one frame after it
        // opens.
        crate::web_util::sleep_ms(50).await;
        let first = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.query_selector(".scene-menu button").ok().flatten())
            .and_then(|el| el.dyn_into::<HtmlElement>().ok());
        if let Some(first) = first {
            let _ = first.focus();
        }
    });
}

/// The menu under the "Scenes" button or under the open scene's name.
#[component]
fn SceneMenu(
    /// Where the menu goes, and what gets the focus back after Escape.
    anchor: NodeRef<leptos::html::Div>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open_sig =
        Signal::derive(move || state.panels.layer_panel_open().get() == Some(LayerPanel::Scenes));
    let on_key = move |ev: KeyboardEvent| {
        if ev.key() == "Escape" {
            ev.stop_propagation();
            state.panels.layer_panel_open().set(None);
            let button = anchor
                .get_untracked()
                .and_then(|el| el.query_selector("button").ok().flatten())
                .and_then(|el| el.dyn_into::<HtmlElement>().ok());
            if let Some(button) = button {
                let _ = button.focus();
            }
        }
    };
    view! {
        <PopupPanel
            is_open=is_open_sig
            anchor=anchor
            preferred_side=Side::Below
            preferred_align=Align::Start
            class="layer-panel scene-menu"
        >
            <div on:keydown=on_key>
                {move || scene_rows(state)}
                {move || if is_open(state) {
                    open_scene_rows(state).into_any()
                } else {
                    save_row(state, "Save these settings as a scene").into_any()
                }}
            </div>
        </PopupPanel>
    }
}

/// The file's scenes, with a tick on the open one, and the line under them.
fn scene_rows(state: AppState) -> impl IntoView {
    let open = open_id(state);
    let scenes = edit::listed(state);
    let any = !scenes.is_empty();
    let has_open = open.is_some();
    let rows: Vec<_> = scenes
        .into_iter()
        .map(|(id, name)| {
            let sel = open.as_ref() == Some(&id);
            let title = name.clone();
            view! {
                <button
                    class=layer_opt_class(sel)
                    aria-current=sel.then_some("true")
                    title=title
                    on:click=move |_| {
                        state.panels.layer_panel_open().set(None);
                        apply::open(state, &id);
                    }
                >
                    {has_open.then(|| tick(sel))}
                    <span class="scene-menu-name">{name}</span>
                </button>
            }
        })
        .collect();
    view! {
        {rows}
        {any.then(|| view! { <div class="layer-panel-divider"></div> })}
    }
}

/// The column for a tick, in a menu where some row can have one.
fn tick(on: bool) -> impl IntoView {
    view! {
        <span class="scene-menu-tick">{on.then(|| view! { <Icon kind=Icon::Check/> })}</span>
    }
}

/// "Save these settings as a scene" and "Save as a new scene", off when the
/// recording has as many scenes as it can.
fn save_row(state: AppState, label: &'static str) -> impl IntoView {
    let in_open_menu = is_open(state);
    view! {
        <button
            class=move || format!("layer-panel-opt{}", off::class(off::new_scene(state)))
            aria-disabled=move || off::aria(off::new_scene(state))
            title=move || {
                let t = off::title(state, "", off::new_scene(state));
                (!t.is_empty()).then_some(t)
            }
            on:click=move |ev: MouseEvent| {
                if !off::refused(state, &ev, || off::new_scene(state)) {
                    edit::save_new(state);
                }
            }
        >
            {in_open_menu.then(|| tick(false))}
            {label}
        </button>
    }
}

/// The rest of the menu under the open scene's name.
fn open_scene_rows(state: AppState) -> impl IntoView {
    let close_menu = move || state.panels.layer_panel_open().set(None);
    let opens_file =
        Memo::new(move |_| open_id(state).is_some_and(|id| edit::opens_file(state, &id)));
    let row = |label: &'static str, press: Callback<()>| {
        view! {
            <button class="layer-panel-opt" on:click=move |_| press.run(())>
                {tick(false)}
                {label}
            </button>
        }
    };
    view! {
        {row("Rename scene", Callback::new(move |()| {
            close_menu();
            state.scenes.naming().set(true);
        }))}
        {row("Delete scene", Callback::new(move |()| {
            close_menu();
            edit::delete(state);
        }))}
        {save_row(state, "Save as a new scene")}
        {move || state.scenes.moved().get().then(|| {
            row("Save this position in the scene", Callback::new(move |()| {
                close_menu();
                edit::save_position(state);
            }))
        })}
        <button
            class="layer-panel-opt"
            aria-pressed=move || opens_file.get().to_string()
            on:click=move |_| {
                close_menu();
                edit::toggle_opens_file(state);
            }
        >
            {move || tick(opens_file.get())}
            "Open the file with this scene"
        </button>
        <div class="layer-panel-divider"></div>
        {row("Close scene and keep these settings", Callback::new(move |()| {
            close_menu();
            apply::keep(state);
        }))}
    }
}

/// The row over the VIEW and HEAR bars: the Scenes button, or the bar of the open scene.
#[component]
pub fn SceneRow() -> impl IntoView {
    let state = expect_context::<AppState>();
    let shown = move || !state.viewmode.clean_view().get();
    view! {
        <Show when=move || shown() && is_open(state)>
            <SceneBar/>
        </Show>
        <Show when=move || shown() && !is_open(state) && apply::available(state)>
            <div
                class="scenes-row"
                on:click=|ev: MouseEvent| ev.stop_propagation()
                on:touchstart=|ev: TouchEvent| ev.stop_propagation()
            >
                <ScenesButton/>
            </div>
        </Show>
    }
}

/// "Scenes" or "Scenes (3)", while no scene is open.
#[component]
fn ScenesButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let anchor = NodeRef::<leptos::html::Div>::new();
    let menu_open = move || state.panels.layer_panel_open().get() == Some(LayerPanel::Scenes);
    let count = Memo::new(move |_| edit::listed(state).len());
    view! {
        <div class="scenes-control" node_ref=anchor>
            <button
                class="scenes-btn"
                class:open=menu_open
                aria-expanded=move || menu_open().to_string()
                on:click=move |ev: MouseEvent| {
                    toggle_panel(&state, LayerPanel::Scenes);
                    focus_menu_after_key(&ev);
                }
            >
                <span class="scenes-btn-face">
                    {move || match count.get() {
                        0 => "Scenes".to_string(),
                        n => format!("Scenes ({n})"),
                    }}
                    <Icon kind=Icon::ChevronDown/>
                </span>
            </button>
            <SceneMenu anchor=anchor/>
        </div>
    }
}

/// The bar while a scene is open.
#[component]
fn SceneBar() -> impl IntoView {
    let state = expect_context::<AppState>();
    let naming = move || state.scenes.naming().get();
    let changed = Memo::new(move |_| state.scenes.change_count().get() > 0);
    view! {
        <div
            class="scene-bar"
            role="group"
            aria-label="Scene"
            on:click=|ev: MouseEvent| ev.stop_propagation()
            on:touchstart=|ev: TouchEvent| ev.stop_propagation()
        >
            <span class="scene-bar-label">"Scene"</span>
            <Show when=naming fallback=|| view! { <NameButton/> }>
                <NameField/>
            </Show>
            <span class="scene-bar-space"></span>
            <Show when=move || changed.get() && !naming()>
                <button class="scene-bar-btn primary" on:click=move |_| edit::save_change(state)>
                    "Save changes"
                </button>
                <button class="scene-bar-btn" on:click=move |_| apply::put_back(state)>
                    "Undo"
                </button>
            </Show>
            // The same element in every state: leaving the name field by
            // pressing it must still close the scene.
            <button
                class="scene-bar-btn scene-bar-close"
                class:while-naming=naming
                aria-label="Close scene"
                on:click=move |_| apply::close(state)
            >
                <Icon kind=Icon::Close/>
                <span class="scene-bar-close-text">"Close scene"</span>
            </button>
        </div>
    }
}

/// The open scene's name, which opens its menu.
#[component]
fn NameButton() -> impl IntoView {
    let state = expect_context::<AppState>();
    let anchor = NodeRef::<leptos::html::Div>::new();
    let menu_open = move || state.panels.layer_panel_open().get() == Some(LayerPanel::Scenes);
    let name = Memo::new(move |_| open_name(state));
    view! {
        <div class="scene-name" node_ref=anchor>
            <button
                class="scene-name-btn"
                class:open=menu_open
                aria-expanded=move || menu_open().to_string()
                title=move || name.get()
                on:click=move |ev: MouseEvent| {
                    toggle_panel(&state, LayerPanel::Scenes);
                    focus_menu_after_key(&ev);
                }
            >
                <span class="scene-name-text">{move || name.get()}</span>
                <Icon kind=Icon::ChevronDown/>
            </button>
            <SceneMenu anchor=anchor/>
        </div>
    }
}

/// The open scene's name. Tracked.
fn open_name(state: AppState) -> String {
    let open = open_id(state);
    edit::listed(state)
        .into_iter()
        .find(|(id, _)| Some(id) == open.as_ref())
        .map(|(_, name)| name)
        .unwrap_or_default()
}

/// The field for the scene's name. Enter, "Done" and leaving the field keep
/// what is typed. Escape keeps the name the scene had.
#[component]
fn NameField() -> impl IntoView {
    let state = expect_context::<AppState>();
    let field = NodeRef::<leptos::html::Input>::new();
    let id = untrack(|| open_id(state));
    let start = untrack(|| open_name(state));
    // Removing the field from the page takes the focus from it too, also when
    // another scene is open by then.
    let still_naming = {
        let id = id.clone();
        move || {
            state
                .scenes
                .naming()
                .try_get_untracked()
                .unwrap_or_default()
                && untrack(|| open_id(state)) == id
        }
    };
    let done = {
        let still_naming = still_naming.clone();
        move || {
            if !still_naming() {
                return;
            }
            let typed = field.get_untracked().map(|f| f.value()).unwrap_or_default();
            edit::rename(state, &typed);
            state.scenes.naming().set(false);
        }
    };
    let on_key = {
        let done = done.clone();
        move |ev: KeyboardEvent| {
            let key = ev.key();
            if ev.is_composing() || !matches!(key.as_str(), "Enter" | "Escape") {
                return;
            }
            // Or the app's shortcuts would get the key once the field is gone.
            ev.stop_propagation();
            ev.prevent_default();
            if key == "Enter" {
                done();
            } else {
                state.scenes.naming().set(false);
            }
            focus_name_button();
        }
    };
    Effect::new(move |_| {
        if let Some(f) = field.get() {
            // After the field is in the page.
            wasm_bindgen_futures::spawn_local(async move {
                crate::web_util::sleep_ms(0).await;
                let _ = f.focus();
                f.select();
            });
        }
    });
    let on_blur = done.clone();
    view! {
        <input
            node_ref=field
            class="scene-name-field"
            type="text"
            aria-label="Scene name"
            maxlength=MAX_NAME.to_string()
            autocomplete="off"
            prop:value=start
            on:keydown=on_key
            on:blur=move |_| on_blur()
        />
        <button class="scene-bar-btn primary" on:click=move |_| done()>"Done"</button>
    }
}

fn focus_name_button() {
    wasm_bindgen_futures::spawn_local(async {
        crate::web_util::sleep_ms(0).await;
        let button = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.query_selector(".scene-name-btn").ok().flatten())
            .and_then(|el| el.dyn_into::<HtmlElement>().ok());
        if let Some(button) = button {
            let _ = button.focus();
        }
    });
}

/// The notice after a scene closes with changes that were not saved, or after
/// it is deleted. In the app's toast container.
#[component]
pub fn SceneNotice() -> impl IntoView {
    let state = expect_context::<AppState>();
    // Counts the notices, so that a timer only takes down its own.
    let shown = StoredValue::new(0u32);
    Effect::new(move |_| {
        if state.scenes.notice().with(Option::is_none) {
            return;
        }
        shown.update_value(|n| *n = n.wrapping_add(1));
        let this = shown.get_value();
        wasm_bindgen_futures::spawn_local(async move {
            crate::web_util::sleep_ms(NOTICE_MS).await;
            if shown.try_get_value() == Some(this) {
                apply::clear_notice(state);
            }
        });
    });
    move || {
        state.scenes.notice().get().map(|notice| {
            let (text, button, short) = match notice {
                Notice::Closed { changes } => (
                    format!("Scene closed. {changes} not saved."),
                    "Reopen scene",
                    "Reopen",
                ),
                Notice::Deleted => ("Scene deleted.".to_string(), "Undo", "Undo"),
            };
            view! {
                <div class="scene-notice" role="status">
                    <span>{text}</span>
                    {move || apply::can_reopen(state).then(|| view! {
                        <button
                            class="scene-bar-btn"
                            on:click=move |ev: MouseEvent| {
                                ev.stop_propagation();
                                apply::reopen(state);
                            }
                        >
                            {move || if state.status.is_mobile().get() { short } else { button }}
                        </button>
                    })}
                </div>
            }
        })
    }
}
