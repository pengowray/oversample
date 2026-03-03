use leptos::prelude::*;
use crate::state::AppState;

#[component]
pub(crate) fn DebugLogPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    view! {
        <div class="sidebar-panel">
            <div class="setting-group">
                <div class="setting-group-title">"Debug"</div>
                <div class="setting-row">
                    <button
                        class="setting-button"
                        on:click=move |_| {
                            let text = state.debug_log_text();
                            crate::components::file_sidebar::copy_to_clipboard(&text);
                            state.show_info_toast("Debug log copied");
                        }
                    >"Copy log"</button>
                    <button
                        class="setting-button"
                        on:click=move |_| {
                            state.clear_debug_log();
                            state.show_info_toast("Debug log cleared");
                        }
                    >"Clear"</button>
                </div>
                <div class="debug-log-box">
                    {move || {
                        let entries = state.debug_log_entries.get();
                        if entries.is_empty() {
                            view! { <div class="debug-log-empty">"No events yet"</div> }.into_any()
                        } else {
                            view! {
                                <pre class="debug-log-text">{entries.join("\n")}</pre>
                            }.into_any()
                        }
                    }}
                </div>
            </div>
        </div>
    }
}
