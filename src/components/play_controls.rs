use crate::state::store_fields::*;
use crate::state::{AppState, StatusLevel};
use crate::viewport;
use leptos::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// App-level toast display — always visible regardless of whether a file is open.
#[component]
pub fn ToastDisplay() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        // A live region that is always in the page, so screen readers read
        // out each toast when it appears.
        <div class="app-toast-container" role="status" aria-live="polite">
            // First, so the message toasts under it can come and go without
            // moving its button while the pointer is on the way to it.
            <ActionToastView />
            // Persistent "Buffering…" indicator while the streaming decoder
            // is behind the playhead. Distinct from transient status toasts
            // so it doesn't auto-dismiss.
            {move || state.playback.is_buffering().get().then(|| {
                view! {
                    <span class="status-toast status-toast-info">"Buffering\u{2026}"</span>
                }
            })}
            {move || state.status.message().get().map(|msg| {
                let state2 = state;
                wasm_bindgen_futures::spawn_local(async move {
                    let p = js_sys::Promise::new(&mut |resolve, _| {
                        if let Some(w) = web_sys::window() {
                            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 3000);
                        }
                    });
                    wasm_bindgen_futures::JsFuture::from(p).await.ok();
                    state2.status.message().set(None);
                });
                let cls = if state.status.level().get_untracked() == StatusLevel::Info {
                    "status-toast status-toast-info"
                } else {
                    "status-toast"
                };
                view! {
                    <span class=cls>{msg}</span>
                }
            })}
        </div>
    }
}

/// The toast with a button (`status.action_toast`), for example
/// "Closed a.wav [Undo] [×]".
#[component]
fn ActionToastView() -> impl IntoView {
    let state = expect_context::<AppState>();
    // Draw again only when a different toast replaces it, so a write that
    // leaves the toast as it was does not start a second timer or take focus
    // away from the button.
    let toast_id = Memo::new(move |_| {
        state
            .status
            .action_toast()
            .with(|t| t.as_ref().map(|t| t.id))
    });

    move || {
        toast_id.get()?;
        let toast = state.status.action_toast().get_untracked()?;
        let id = toast.id;
        // The timer stops while the pointer is over the toast or the toast
        // has keyboard focus, so it never closes while someone is using it.
        let hovered = Arc::new(AtomicBool::new(false));
        let focused = Arc::new(AtomicBool::new(false));
        if let Some(ms) = toast.timeout_ms {
            let (hovered, focused) = (hovered.clone(), focused.clone());
            wasm_bindgen_futures::spawn_local(async move {
                const TICK_MS: i32 = 250;
                let mut left = ms as i32;
                loop {
                    crate::web_util::sleep_ms(TICK_MS).await;
                    let shown = state
                        .status
                        .action_toast()
                        .try_with_untracked(|t| t.as_ref().map(|t| t.id))
                        .flatten();
                    if shown != Some(id) {
                        return;
                    }
                    if hovered.load(Ordering::Relaxed) || focused.load(Ordering::Relaxed) {
                        continue;
                    }
                    left -= TICK_MS;
                    if left <= 0 {
                        state.close_action_toast(id);
                        return;
                    }
                }
            });
        }
        if toast.focus_button {
            wasm_bindgen_futures::spawn_local(async move {
                crate::web_util::yield_now().await;
                focus_first(".action-toast .action-toast-btn");
            });
        }
        let (h_in, h_out, f_in, f_out) = (hovered.clone(), hovered, focused.clone(), focused);
        // The text is cut off with an ellipsis on a narrow screen, so the
        // whole text is also the tooltip.
        let title = toast.text.clone();
        Some(view! {
            <div
                class="action-toast"
                on:mouseenter=move |_| h_in.store(true, Ordering::Relaxed)
                on:mouseleave=move |_| h_out.store(false, Ordering::Relaxed)
                on:focusin=move |_| f_in.store(true, Ordering::Relaxed)
                on:focusout=move |_| f_out.store(false, Ordering::Relaxed)
                // The toast sits inside .main, whose click and touchstart
                // close the sidebars on a phone; the file list should stay
                // open to show the file that Undo brings back. The buttons
                // also stop their own click: pressing one removes the toast
                // and this listener with it before the click bubbles here.
                on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                // Escape closes the toast only. Stopped here so the window's
                // Escape handler (which stops live listening) does not run.
                on:keydown=move |ev: web_sys::KeyboardEvent| {
                    if ev.key() == "Escape" {
                        ev.stop_propagation();
                        ev.prevent_default();
                        state.close_action_toast(id);
                    }
                }
            >
                <span class="action-toast-text" title=title>{toast.text}</span>
                {toast.warning.map(|w| view! {
                    <span class="badge-warn action-toast-warning">{w}</span>
                })}
                <button
                    class="badge-btn action-toast-btn"
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        state.press_action_toast(id, ev.detail() == 0);
                    }
                >
                    {toast.button}
                </button>
                <button
                    class="action-toast-dismiss"
                    title="Dismiss"
                    aria-label="Dismiss"
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        state.close_action_toast(id);
                    }
                >
                    "\u{00D7}"
                </button>
            </div>
        })
    }
}

fn focus_first(selector: &str) {
    use wasm_bindgen::JsCast;
    let el = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.query_selector(selector).ok().flatten())
        .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
    if let Some(el) = el {
        let _ = el.focus();
    }
}

/// Bookmark popup — floated in main-overlays so it appears over the canvas.
#[component]
pub fn BookmarkPopup() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        {move || state.dialogs.bookmark_popup().get().then(|| {
            let bms = state.viewmode.bookmarks().get();
            let recent: Vec<_> = bms.iter().rev().take(8).cloned().collect();
            view! {
                <div class="bookmark-popup"
                    on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                >
                    <div class="bookmark-popup-title">"Bookmarks"</div>
                    {recent.into_iter().map(|bm| {
                        let t = bm.time;
                        let state2 = state;
                        view! {
                            <button class="bookmark-item"
                                on:click=move |_| {
                                    let zoom = state2.view.zoom_level().get_untracked();
                                    let files = state2.library.files().get_untracked();
                                    let idx = state2.library.current_index().get_untracked();
                                    let time_res = idx.and_then(|i| files.get(i))
                                        .map(|f| f.spectrogram.time_resolution)
                                        .unwrap_or(0.001);
                                    let canvas_w = 800.0_f64;
                                    let visible_time = viewport::visible_time(canvas_w, zoom, time_res);
                                    let new_scroll = (t - visible_time * 0.1).max(0.0);
                                    state2.suspend_follow();
                                    state2.view.scroll_offset().set(new_scroll);
                                    state2.dialogs.bookmark_popup().set(false);
                                }
                            >{crate::format_time::format_time_display(t, 2)}</button>
                        }
                    }).collect_view()}
                    <button class="bookmark-popup-close"
                        on:click=move |_| state.dialogs.bookmark_popup().set(false)
                    >"Dismiss"</button>
                </div>
            }
        })}
    }
}
