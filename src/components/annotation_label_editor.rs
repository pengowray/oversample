use crate::annotations::{AnnotationId, AnnotationKind, Region};
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::components::file_sidebar::settings_panel::{delete_annotation, update_annotation_label};
use crate::components::overflow_menu::chart_canvas_box;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// Region `id` of file `file_id`, and whether the app gave it its label. Reactive.
fn region_of(state: AppState, file_id: u64, id: &AnnotationId) -> Option<(Region, bool)> {
    state.annotations.store().with(|store| {
        let annotations = &store.get(file_id)?.annotations;
        let ann = annotations.iter().find(|a| a.id == *id)?;
        match &ann.kind {
            AnnotationKind::Region(r) => Some((r.clone(), ann.label_default.unwrap_or(false))),
            _ => None,
        }
    })
}

/// Floating label editor anchored to the selected annotation's top-left corner on the spectrogram.
/// Shown when `state.annotations.editing()` is true and exactly one annotation is selected.
#[component]
pub fn AnnotationLabelEditor() -> impl IntoView {
    let state = expect_context::<AppState>();

    // The annotation. A new input is made only when this changes: the text typed so far
    // is in the input, and much else can change while the user types, such as the file
    // list.
    let edited = Memo::new(move |_| {
        if !state.annotations.editing().get() {
            return None;
        }
        let ids = state.annotations.selected_ids().get();
        let [id] = ids.as_slice() else {
            return None;
        };
        let file_id = state.current_file_id_tracked()?;
        region_of(state, file_id, id).map(|_| (file_id, id.clone()))
    });

    // Its top left corner, in pixels.
    let corner = move |file_id: u64, id: &AnnotationId| {
        let (region, _) = region_of(state, file_id, id)?;
        let (time_res, file_max_freq) = state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == file_id)?;
            Some((file.spectrogram.time_resolution, file.spectrogram.max_freq))
        })?;

        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let canvas_w = state.viewmode.spectrogram_canvas_width().get();
        let min_freq = state.view.min_display_freq().get().unwrap_or(0.0);
        let max_freq = state.view.max_display_freq().get().unwrap_or(file_max_freq);
        let chart = chart_canvas_box();
        let canvas_h = chart.height;

        let visible_time = (canvas_w / zoom) * time_res;
        let start_time = scroll;
        let px_per_sec = canvas_w / visible_time;
        let y0 = match region.freq_high {
            Some(fh) => freq_to_y(fh, min_freq, max_freq, canvas_h).max(0.0),
            None => 0.0,
        };

        let floor = crate::view_3d::floor(state, canvas_w, canvas_h);
        let (left, _) = crate::view_3d::seen_on(floor.as_ref(), canvas_w, y0);
        let x0 = ((region.time_start - start_time) * px_per_sec).max(left);
        let (x0, y0) = floor.map_or((x0, y0), |f| f.project(x0, y0));
        Some((x0 + chart.left, y0 + chart.top))
    };

    view! {
        {move || {
            let (file_id, id) = edited.get()?;
            let (region, is_default) = untrack(|| region_of(state, file_id, &id))?;
            let initial = region.label.filter(|_| !is_default).unwrap_or_default();
            let id_corner = id.clone();
            let style = move || {
                corner(file_id, &id_corner).map(|(x, y)| {
                    format!("position: absolute; left: {:.0}px; top: {:.0}px;", x + 2.0, y + 1.0)
                })
            };
            let id_enter = id.clone();
            let id_blur = id.clone();
            let id_esc = id.clone();
            let input_ref = NodeRef::<leptos::html::Input>::new();
            Effect::new(move |_| {
                if let Some(el) = input_ref.get() {
                    let _ = el.focus();
                    let _ = el.select();
                }
            });
            let save_from = move |el: &web_sys::HtmlInputElement, aid: &AnnotationId| {
                let val = el.value();
                let label = if val.trim().is_empty() { None } else { Some(val.trim().to_string()) };
                update_annotation_label(state, aid, label);
                state.annotations.is_new_edit().set(false);
                state.annotations.editing().set(false);
            };
            Some(view! {
                <input
                    class="annotation-inline-label-editor"
                    type="text"
                    placeholder="Label..."
                    node_ref=input_ref
                    prop:value=initial
                    style=style
                    on:click=|ev: web_sys::MouseEvent| ev.stop_propagation()
                    on:mousedown=|ev: web_sys::MouseEvent| ev.stop_propagation()
                    on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                    on:keydown=move |ev: web_sys::KeyboardEvent| {
                        if ev.key() == "Enter" {
                            ev.prevent_default();
                            let input = ev.target().unwrap().unchecked_into::<web_sys::HtmlInputElement>();
                            save_from(&input, &id_enter);
                        } else if ev.key() == "Escape" {
                            ev.prevent_default();
                            ev.stop_propagation();
                            if state.annotations.is_new_edit().get_untracked() {
                                delete_annotation(state, &id_esc);
                            }
                            state.annotations.is_new_edit().set(false);
                            state.annotations.editing().set(false);
                        }
                    }
                    on:focusout=move |ev: web_sys::FocusEvent| {
                        if !state.annotations.editing().get_untracked() { return; }
                        let input = ev.target().unwrap().unchecked_into::<web_sys::HtmlInputElement>();
                        save_from(&input, &id_blur);
                    }
                />
            })
        }}
    }
}
