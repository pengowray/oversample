//! Drawing the source layers over the spectrogram: a canvas of its own above
//! the spectrogram canvas, redrawn by its own Effect, so the spectrogram's
//! render Effect gains no subscriptions.

use super::{cache, target, Layer, HOP, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS, TILE_COLUMNS};
use super::{tiles_for, TILE_SAMPLES};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Each layer's colour, its opacity where the network's picture is at full
/// brightness, and the power its brightness (0 to 1) is raised to for the
/// opacity: under 1 makes faint parts stronger. Lines are drawn on top and
/// most opaque; echo is the broadest picture, so it is drawn underneath,
/// most transparent and without the boost. Cyan, magenta and amber are far
/// apart in hue. Cyan is close to the teal of viridis, so over loud calls
/// in that colour map the lines are only a little brighter than the
/// spectrogram; the Voice marks use white and magenta there
/// (`canvas::voice_marks`).
pub const STYLE: [([u8; 3], f32, f32); SOURCE_LAYERS_COUNT] = [
    ([0, 229, 255], 1.0, 0.6),   // Lines: cyan
    ([255, 70, 215], 0.9, 0.6),  // Transients: magenta
    ([255, 166, 50], 0.35, 1.0), // Echo: amber
];

/// CSS colour of a layer, for its swatch.
pub fn css_color(layer: Layer) -> String {
    let [r, g, b] = STYLE[layer.index()].0;
    format!("rgb({r}, {g}, {b})")
}

/// How many columns and rows of a tile go into one pixel of its picture:
/// powers of 2, so a picture is rebuilt only when the zoom crosses one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    pub cols: usize,
    pub rows: usize,
}

impl Pool {
    /// The largest power of 2, 1 to 16, that is at most `cells_per_px`.
    fn factor(cells_per_px: f64) -> usize {
        let mut f = 1;
        while f < 16 && (f * 2) as f64 <= cells_per_px {
            f *= 2;
        }
        f
    }

    /// For a tile drawn `width_px` wide, with `rows_per_px` of its rows in
    /// each pixel of height.
    pub fn for_size(width_px: f64, rows_per_px: f64) -> Pool {
        Pool {
            cols: Self::factor(TILE_COLUMNS as f64 / width_px.max(1e-9)),
            rows: Self::factor(rows_per_px),
        }
    }
}

/// The shown layers blended into RGBA with straight alpha, top row first
/// (the highest frequency). Each pixel takes the brightest value of each
/// layer in its `pool` of cells, so a line one row thick does not fade when
/// the picture is drawn smaller than the tile. Echo goes underneath, then
/// transients, then lines; each layer's opacity comes from its brightness
/// and its [`STYLE`].
pub fn blend(layers: &[u8], shown: [bool; SOURCE_LAYERS_COUNT], pool: Pool) -> Vec<u8> {
    let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
    let (w, h) = (TILE_COLUMNS / pool.cols, SOURCE_LAYERS_ROWS / pool.rows);
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        // Picture row y holds tile rows from the top down.
        let row0 = SOURCE_LAYERS_ROWS - (y + 1) * pool.rows;
        for x in 0..w {
            let col0 = x * pool.cols;
            let (mut r, mut g, mut b, mut a) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for layer in [Layer::Echo, Layer::Transients, Layer::Lines] {
                let i = layer.index();
                if !shown[i] {
                    continue;
                }
                let mut v = 0u8;
                for row in row0..row0 + pool.rows {
                    let start = i * plane + row * TILE_COLUMNS + col0;
                    for &c in &layers[start..start + pool.cols] {
                        v = v.max(c);
                    }
                }
                if v == 0 {
                    continue;
                }
                let (rgb, opacity, power) = STYLE[i];
                let la = opacity * (f32::from(v) / 255.0).powf(power);
                // Straight-alpha "over".
                let na = la + a * (1.0 - la);
                let keep = a * (1.0 - la);
                r = (f32::from(rgb[0]) * la + r * keep) / na;
                g = (f32::from(rgb[1]) * la + g * keep) / na;
                b = (f32::from(rgb[2]) * la + b * keep) / na;
                a = na;
            }
            let o = (y * w + x) * 4;
            out[o] = r as u8;
            out[o + 1] = g as u8;
            out[o + 2] = b as u8;
            out[o + 3] = (a * 255.0 + 0.5) as u8;
        }
    }
    out
}

/// The overlay canvas. Goes inside `.chart-stage`, after the spectrogram
/// canvas. `size_tick` goes up when the spectrogram canvas is resized.
#[component]
pub fn SourceLayersCanvas(size_tick: RwSignal<u32>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let sl = state.source_layers;

    Effect::new(move || {
        let _ = size_tick.get();
        let _ = sl.tiles_ready().get();
        let shown = sl.shown().get();
        let on = sl.enabled().get() && sl.available().get() == Some(true);
        let scroll = state.view.scroll_offset().get();
        let zoom = state.view.zoom_level().get();
        let min_display = state.view.min_display_freq().get();
        let max_display = state.view.max_display_freq().get();
        let _ = state.viewmode.spectrogram_canvas_width().get();
        let t = if on { target(state) } else { None };
        let Some(canvas_el) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas_el.as_ref();
        let Some(ctx) = canvas
            .get_context("2d")
            .ok()
            .flatten()
            .and_then(|c| c.dyn_into::<CanvasRenderingContext2d>().ok())
        else {
            return;
        };
        // The same size as the spectrogram canvas, which takes its
        // parent's box in CSS pixels.
        let (w, h) = canvas.parent_element().map_or((0, 0), |p| {
            let r = p.get_bounding_client_rect();
            (r.width() as u32, r.height() as u32)
        });
        if canvas.width() != w || canvas.height() != h {
            canvas.set_width(w);
            canvas.set_height(h);
        }
        ctx.clear_rect(0.0, 0.0, f64::from(w), f64::from(h));
        let Some(t) = t else {
            return;
        };
        if w == 0 || h == 0 || !shown.iter().any(|&s| s) {
            return;
        }
        let index = state.library.current_index().get_untracked();
        let time_res = state.library.files().with_untracked(|files| {
            index
                .and_then(|i| files.get(i))
                .map(|f| f.spectrogram.time_resolution)
                .unwrap_or(1.0)
        });
        if time_res <= 0.0 || zoom <= 0.0 {
            return;
        }
        let rate = f64::from(t.rate);
        let nyquist = rate / 2.0;
        let max_freq = max_display.unwrap_or(nyquist).min(nyquist);
        let min_freq = min_display.unwrap_or(0.0);
        if max_freq <= min_freq {
            return;
        }
        let px_per_sec = zoom / time_res;
        let visible = crate::viewport::visible_time(f64::from(w), zoom, time_res);
        let h = f64::from(h);
        // Row r is centred on r / 1024 of the Nyquist frequency, so the
        // picture runs from half a row below 0 Hz to half a row below
        // Nyquist.
        let row_hz = nyquist / SOURCE_LAYERS_ROWS as f64;
        let y_of =
            |f: f64| crate::canvas::spectrogram_renderer::freq_to_y(f, min_freq, max_freq, h);
        let y_top = y_of(nyquist - row_hz / 2.0);
        let y_bottom = y_of(-row_hz / 2.0);
        ctx.set_image_smoothing_enabled(true);
        let tile_px = TILE_SAMPLES as f64 / rate * px_per_sec;
        let rows_per_px = (max_freq - min_freq) / row_hz / h;
        let pool = Pool::for_size(tile_px, rows_per_px);
        for tile in tiles_for(scroll * rate, (scroll + visible) * rate, t.total) {
            let Some(img) = cache::canvas(&cache::key(&t, tile), shown, pool) else {
                continue;
            };
            // Column j is centred on sample tile * TILE_SAMPLES + j * HOP and
            // is HOP samples wide.
            let start_s = (tile as f64 * TILE_SAMPLES as f64 - HOP as f64 / 2.0) / rate;
            let end_s = start_s + TILE_SAMPLES as f64 / rate;
            let x0 = (start_s - scroll) * px_per_sec;
            let x1 = (end_s - scroll) * px_per_sec;
            let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
                &img,
                x0,
                y_top,
                x1 - x0,
                y_bottom - y_top,
            );
        }
    });

    // Only in the page while the overlay is on, so the spectrogram canvas
    // stays the only canvas in `.chart-stage` for everyone else.
    view! {
        <Show when=move || sl.enabled().get() && sl.available().get() == Some(true)>
            <canvas class="source-layers-canvas" node_ref=canvas_ref/>
        </Show>
    }
}
