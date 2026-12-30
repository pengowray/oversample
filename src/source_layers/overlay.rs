//! Drawing the source layers over the spectrogram. In the flat view they have
//! a canvas of their own above the spectrogram canvas, redrawn by its own
//! Effect, so the spectrogram's render Effect gains no subscriptions. In 3D
//! that render Effect draws them ([`draw`]) on the canvas that is laid over
//! the surface, with the same scroll and zoom as the surface.

use super::{
    cache, detail, live, target, Layer, HOP, SOURCE_LAYERS_COUNT, SOURCE_LAYERS_ROWS, TILE_COLUMNS,
};
use super::{tiles_for, DetailFrom, Strengths, Target, TILE_SAMPLES};
use crate::dsp::resonators::{bandwidth_without_gaps, middle_bandwidth_hz, ResonatorHybridMode};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Each layer's colour, its opacity where the network's picture is at full
/// brightness, and the power its brightness (0 to 1) is raised to for the
/// opacity: under 1 makes faint parts stronger. Lines are drawn on top and
/// most opaque; echo is the broadest picture, so it is drawn underneath
/// and more transparent (at 0.35 and without the boost it could not be seen
/// on bat calls).
///
/// The spectrogram under the layers is grey with every colour map ([`on`]), so
/// the layers have strong colours: white lines looked like loud parts of the
/// spectrogram. Clicks and echo are often side by side, so their colours are
/// far apart in hue and lightness, also for colour-blind people. (Magenta
/// clicks on amber echo were hard to tell apart.)
pub const STYLE: [([u8; 3], f32, f32); SOURCE_LAYERS_COUNT] = [
    ([0, 229, 255], 1.0, 0.6),  // Lines: cyan
    ([255, 205, 50], 0.9, 0.6), // Transients: gold
    ([140, 84, 255], 0.7, 0.6), // Echo: violet
];

/// Where lines or transients are over echo, their share of the pixel's colour
/// is this many times what usual alpha blending gives, up to all of it. With
/// usual blending a half opaque gold click over violet is grey.
const OVER_ECHO: f32 = 2.0;

/// How long, in ms, one redraw of the overlay may spend making tiles'
/// pictures before leaving the rest to the next frame. Making one took 0.3
/// ms (pooled 16 columns to a pixel) to 4 ms (not pooled) in Chrome, so a
/// view of 150 tiles whose pictures all change at once (a layer turned on or
/// off) fills in over two or three frames instead of stopping the page.
const MAKING_MS: f64 = 30.0;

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

/// Where a tile's picture goes on a canvas that shows `min_freq` to
/// `max_freq` (Hz) over `height` pixels, at `px_per_sec`, for a file at
/// `rate`. The overlay and the MP4 export both draw through this, so their
/// pictures line up with the spectrogram the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub rate: f64,
    pub min_freq: f64,
    pub max_freq: f64,
    pub height: f64,
    pub px_per_sec: f64,
}

impl Placement {
    /// Hz between rows. Row r is centred on r / 1024 of the Nyquist
    /// frequency, so the whole picture runs from half a row below 0 Hz to
    /// half a row below Nyquist.
    fn row_hz(&self) -> f64 {
        self.rate / 2.0 / SOURCE_LAYERS_ROWS as f64
    }

    /// How a tile's cells are pooled into pixels at this size.
    pub fn pool(&self) -> Pool {
        let tile_px = TILE_SAMPLES as f64 / self.rate * self.px_per_sec;
        let rows_per_px = (self.max_freq - self.min_freq) / self.row_hz() / self.height;
        Pool::for_size(tile_px, rows_per_px)
    }

    /// The rows that cover `min_freq` to `max_freq`, starting and ending at
    /// multiples of `pool.rows` so they pool evenly.
    pub fn rows(&self, pool: Pool) -> std::ops::Range<usize> {
        let row_hz = self.row_hz();
        let step = pool.rows.max(1);
        let lo = ((self.min_freq / row_hz + 0.5).floor().max(0.0) as usize).min(SOURCE_LAYERS_ROWS);
        let hi = ((self.max_freq / row_hz + 0.5).ceil().max(0.0) as usize).min(SOURCE_LAYERS_ROWS);
        let lo = lo / step * step;
        let hi = (hi.div_ceil(step) * step).min(SOURCE_LAYERS_ROWS).max(step);
        lo.min(hi - step)..hi
    }

    /// The top and the bottom of a picture of every row, in pixels.
    pub fn y_range(&self) -> (f64, f64) {
        self.y_of_rows(&(0..SOURCE_LAYERS_ROWS))
    }

    /// The top edge of the last of `rows` and the bottom edge of the first.
    fn y_of_rows(&self, rows: &std::ops::Range<usize>) -> (f64, f64) {
        let row_hz = self.row_hz();
        let y_of = |row: usize| {
            crate::canvas::spectrogram_renderer::freq_to_y(
                row as f64 * row_hz - row_hz / 2.0,
                self.min_freq,
                self.max_freq,
                self.height,
            )
        };
        (y_of(rows.end), y_of(rows.start))
    }

    /// Draws `img`, tile `tile`'s picture of `rows` (from [`blend_rows`]),
    /// with `scroll` seconds at the left edge.
    pub fn draw(
        &self,
        ctx: &CanvasRenderingContext2d,
        img: &HtmlCanvasElement,
        tile: u64,
        rows: std::ops::Range<usize>,
        scroll: f64,
    ) {
        let (y_top, y_bottom) = self.y_of_rows(&rows);
        // Column j is centred on sample tile * TILE_SAMPLES + j * HOP and is
        // HOP samples wide.
        let start_s = (tile as f64 * TILE_SAMPLES as f64 - HOP as f64 / 2.0) / self.rate;
        let end_s = start_s + TILE_SAMPLES as f64 / self.rate;
        let x0 = (start_s - scroll) * self.px_per_sec;
        let x1 = (end_s - scroll) * self.px_per_sec;
        let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
            img,
            x0,
            y_top,
            x1 - x0,
            y_bottom - y_top,
        );
    }
}

/// The shown layers blended into RGBA with straight alpha, top row first
/// (the highest frequency). Each pixel takes the brightest value of each
/// layer in its `pool` of cells, so a line one row thick does not fade when
/// the picture is drawn smaller than the tile. Echo goes underneath, then
/// transients, then lines; each layer's opacity comes from its brightness
/// and its [`STYLE`].
pub fn blend(layers: &[u8], strengths: Strengths, pool: Pool) -> Vec<u8> {
    blend_rows(layers, strengths, pool, 0..SOURCE_LAYERS_ROWS)
}

/// [`blend`] for tile rows `rows` only (0 is 0 Hz), which start and end at
/// multiples of `pool.rows` ([`Placement::rows`]).
pub fn blend_rows(
    layers: &[u8],
    strengths: Strengths,
    pool: Pool,
    rows: std::ops::Range<usize>,
) -> Vec<u8> {
    let shown = strengths.shown();
    let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
    let (w, h) = (TILE_COLUMNS / pool.cols, rows.len() / pool.rows);
    let mut brightest: [Vec<u8>; SOURCE_LAYERS_COUNT] = Default::default();
    for (i, out) in brightest.iter_mut().enumerate() {
        if !shown[i] {
            continue;
        }
        *out = vec![0u8; w * h];
        for y in 0..h {
            // Picture row y holds tile rows from the top down.
            let row0 = rows.end - (y + 1) * pool.rows;
            for x in 0..w {
                let col0 = x * pool.cols;
                let mut v = 0u8;
                for row in row0..row0 + pool.rows {
                    let start = i * plane + row * TILE_COLUMNS + col0;
                    for &c in &layers[start..start + pool.cols] {
                        v = v.max(c);
                    }
                }
                out[y * w + x] = v;
            }
        }
    }
    compose(&brightest, strengths, w * h, strength)
}

/// [`blend`] of the pictures packed by [`cache::pack_zeros`], without
/// unpacking them: only the bytes the packing kept are looked at, so a tile
/// that is mostly zeros blends quickly.
pub fn blend_packed(packed: &[u8], strengths: Strengths, pool: Pool) -> Vec<u8> {
    let shown = strengths.shown();
    let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
    let (w, h) = (TILE_COLUMNS / pool.cols, SOURCE_LAYERS_ROWS / pool.rows);
    let mut brightest: [Vec<u8>; SOURCE_LAYERS_COUNT] = Default::default();
    for (i, out) in brightest.iter_mut().enumerate() {
        if shown[i] {
            *out = vec![0u8; w * h];
        }
    }
    // Pools are powers of 2.
    let (col_shift, row_shift) = (pool.cols.trailing_zeros(), pool.rows.trailing_zeros());
    for (start, run) in cache::kept_runs(packed) {
        // The run, one tile row at a time.
        let (mut at, mut rest) = (start, run);
        while !rest.is_empty() {
            let i = at / plane;
            if i >= SOURCE_LAYERS_COUNT {
                break;
            }
            let row = at % plane / TILE_COLUMNS;
            let col0 = at % TILE_COLUMNS;
            let (part, tail) = rest.split_at((TILE_COLUMNS - col0).min(rest.len()));
            if shown[i] {
                // Picture row 0 is the top, the highest tile rows.
                let y = (SOURCE_LAYERS_ROWS - 1 - row) >> row_shift;
                let cells = &mut brightest[i][y * w..(y + 1) * w];
                for (col, &v) in (col0..).zip(part) {
                    let cell = &mut cells[col >> col_shift];
                    *cell = (*cell).max(v);
                }
            }
            at += part.len();
            rest = tail;
        }
    }
    compose(&brightest, strengths, w * h, strength)
}

/// The part of layer `i`'s full opacity (0 to 1) that a brightness of 0 to 1
/// has.
pub(super) fn strength(i: usize, brightness: f32) -> f32 {
    brightness.powf(STYLE[i].2)
}

/// RGBA pixels from each shown layer's value in each of `pixels` pixels:
/// echo underneath, then transients, then lines, each layer's opacity from
/// its value (`strength`, with values of 0 to 1), its [`STYLE`] and its slider
/// in the Spec menu (`strengths`), with the colours mixed as [`OVER_ECHO`] says.
pub(super) fn compose(
    values: &[Vec<u8>; SOURCE_LAYERS_COUNT],
    strengths: Strengths,
    pixels: usize,
    strength: fn(usize, f32) -> f32,
) -> Vec<u8> {
    // Each layer's opacity for each value.
    let opacity: [[f32; 256]; SOURCE_LAYERS_COUNT] = std::array::from_fn(|i| {
        let full = STYLE[i].1 * strengths.factor(i);
        std::array::from_fn(|v| (full * strength(i, v as f32 / 255.0)).min(1.0))
    });
    let shown = strengths.shown();
    let mut out = vec![0u8; pixels * 4];
    for p in 0..pixels {
        let (mut rgb, mut a) = ([0.0f32; 3], 0.0f32);
        for (layer, weight) in [
            (Layer::Lines, 1.0),
            (Layer::Transients, 1.0),
            (Layer::Echo, OVER_ECHO),
        ] {
            let i = layer.index();
            if !shown[i] {
                continue;
            }
            let v = values[i][p];
            if v == 0 {
                continue;
            }
            // This layer goes under what is already there. Straight alpha.
            let under = opacity[i][usize::from(v)];
            let na = a + under * (1.0 - a);
            let keep = (a / na * weight).min(1.0);
            for (c, &layer_c) in rgb.iter_mut().zip(&STYLE[i].0) {
                *c = *c * keep + f32::from(layer_c) * (1.0 - keep);
            }
            a = na;
        }
        if a == 0.0 {
            continue;
        }
        let o = p * 4;
        for (out, c) in out[o..o + 3].iter_mut().zip(rgb) {
            *out = (c + 0.5) as u8;
        }
        out[o + 3] = (a * 255.0 + 0.5) as u8;
    }
    out
}

/// Whether the main view has layers: the switch is on, and it is the
/// Spectrogram or the Resonators view ([`super::has_layers`]). The others keep
/// their colours. Tracks.
///
/// The spectrogram under the layers is then grey and dimmed ([`super::background`]), so that the only
/// colours in the picture are the layers' own: by a CSS filter in the flat
/// view (`.source-layers-canvas` in style.css) and by the shader in 3D. An MP4
/// export with the layers does it with a canvas filter.
pub fn on(state: AppState) -> bool {
    state.source_layers.enabled().get() && super::has_layers(state.viewmode.main_view().get())
}

/// A colour of a spectrogram that is drawn without a CSS filter, as [`on`]
/// says: grey, with its brightness multiplied by `background`.
pub fn under_layers([r, g, b]: [u8; 3], background: f64) -> [u8; 3] {
    // The same as grayscale(1) brightness(..) in style.css.
    let grey = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    [(grey * background as f32) as u8; 3]
}

/// The layers to draw now.
pub struct Wanted {
    target: Target,
    strengths: Strengths,
    detail_from: DetailFrom,
    /// The rows of the resonator tiles on screen, in the Resonators view.
    resonators: Option<(detail::resonators::Bank, usize)>,
}

/// What [`draw`] would draw, or `None` when the switch is off, every layer is
/// unticked, or the main view can't have layers. Tracks everything that
/// changes the layers' pictures, but not the view (the scroll, the zoom, the
/// frequencies in view and the canvas size).
pub fn wanted(state: AppState) -> Option<Wanted> {
    let sl = state.source_layers;
    if !on(state) {
        return None;
    }
    sl.tiles_ready().track();
    sl.pictures_left().track();
    let strengths = Strengths::now(state);
    let detail_from = sl.detail_from().get();
    let target = target(state)?;
    // The live view has no spectrogram tiles, so its layers are as the network gives them.
    let is_live = target.source.is_none();
    let detail_from = if is_live {
        DetailFrom::Model
    } else {
        detail_from
    };
    let resonators = resonator_rows(state, f64::from(target.rate)).filter(|_| !is_live);
    strengths.any().then_some(Wanted {
        target,
        strengths,
        detail_from,
        resonators,
    })
}

/// The bank that makes the resonator tiles and the number of their rows, in the
/// Resonators view. Tracks. (A change of the bank's other settings clears the
/// tiles, and the layers are drawn again when new ones come.)
fn resonator_rows(state: AppState, rate: f64) -> Option<(detail::resonators::Bank, usize)> {
    if state.viewmode.main_view().get() != crate::state::MainView::Resonators {
        return None;
    }
    let (lo, hi) = state
        .resonator
        .viewport_range()
        .get()
        .unwrap_or((0.0, rate / 2.0));
    let band = detail::resonators::Band { lo, hi };
    let lod = crate::canvas::tile_cache::select_lod(state.view.zoom_level().get());
    let rows = state.resonator.fft_mode().get().fft_for_lod(lod) / 2 + 1;
    let layout = state.resonator.layout().get_untracked();
    let range = state
        .resonator
        .viewport_range()
        .get_untracked()
        .map(|(lo, hi)| (lo as f32, hi as f32));
    let bandwidth_hz = middle_bandwidth_hz(
        rate as u32,
        bandwidth_without_gaps(
            state.resonator_bandwidth_hz_untracked(rate).max(1.0),
            rate as u32,
            layout,
            range,
            rows,
        ),
        state.resonator.alpha_mode().get_untracked(),
        state.resonator.q().get_untracked(),
        layout,
        range,
    );
    let clean = state.resonator.hybrid_mode().get_untracked() == ResonatorHybridMode::Clean;
    let bank = detail::resonators::Bank {
        band,
        bandwidth_hz,
        clean,
    };
    Some((bank, rows))
}

/// The part of the recording on a canvas `width` by `height` px, with
/// `scroll` seconds at the left edge.
pub struct View {
    pub width: f64,
    pub height: f64,
    pub scroll: f64,
    pub zoom: f64,
    /// Seconds in one spectrogram column, which is `zoom` px wide.
    pub time_res: f64,
    /// The lowest and highest frequency in view. `None`: 0 Hz and Nyquist.
    pub min_display: Option<f64>,
    pub max_display: Option<f64>,
}

/// Draws the computed tiles in view. Once this redraw has taken
/// [`MAKING_MS`], tiles' pictures that would have to be made wait for the
/// next frame, when `pictures_left` goes up.
pub fn draw(state: AppState, ctx: &CanvasRenderingContext2d, wanted: &Wanted, view: &View) {
    let &View {
        width,
        height,
        scroll,
        zoom,
        time_res,
        min_display,
        max_display,
    } = view;
    if width <= 0.0 || height <= 0.0 || time_res <= 0.0 || zoom <= 0.0 {
        return;
    }
    let Wanted {
        target: t,
        strengths,
        detail_from,
        resonators,
    } = wanted;
    let rate = f64::from(t.rate);
    let nyquist = rate / 2.0;
    let max_freq = max_display.unwrap_or(nyquist).min(nyquist);
    let min_freq = min_display.unwrap_or(0.0);
    if max_freq <= min_freq {
        return;
    }
    let visible = crate::viewport::visible_time(width, zoom, time_res);
    let place = Placement {
        rate,
        min_freq,
        max_freq,
        height,
        px_per_sec: zoom / time_res,
    };
    ctx.set_image_smoothing_enabled(true);
    let pool = place.pool();
    cache::begin_frame();
    let t0 = js_sys::Date::now();
    let mut waiting = false;
    // Zoomed in, the layers have the spectrogram's detail wherever its tiles
    // and the network's are computed, and the network's own pictures in the
    // rest of the view. The Resonators view has its own tiles, with more
    // detail where it is zoomed in to a band.
    let lod = match (resonators, detail_from) {
        (None, _) => detail_from.lod(zoom),
        (_, DetailFrom::Model) => None,
        (Some((bank, rows)), _) => {
            let lod = crate::canvas::tile_cache::select_lod(zoom);
            detail::resonators::is_finer(lod, bank.band, *rows, rate).then_some(lod)
        }
    };
    let rest = match lod {
        Some(lod) => {
            let stretch = detail::Stretch {
                sound: detail::Sound {
                    file_id: t.file_id,
                    view: t.view,
                    total: t.total,
                },
                lod,
                scroll,
                visible,
                strengths: *strengths,
            };
            let packed = |tile: u64, f: &mut dyn FnMut(&[u8])| {
                let key = cache::drawn_key(t, tile)?;
                cache::with_packed(&key, f).then_some(key.3)
            };
            let may_make = || js_sys::Date::now() - t0 < MAKING_MS;
            let (without, left) = match resonators {
                Some((bank, _)) => {
                    detail::resonators::draw(ctx, &place, &stretch, bank, &packed, &may_make)
                }
                None => detail::draw(ctx, &place, &stretch, &packed, &may_make),
            };
            waiting = left;
            Some(without)
        }
        _ => None,
    };
    // Tiles from the middle outwards. A tile whose picture waits is drawn
    // with its picture at its old pooling or strengths.
    let mut without = Vec::new();
    let mut draw_rest = || {
        for tile in tiles_for(scroll * rate, (scroll + visible) * rate, t.total) {
            let Some(key) = cache::drawn_key(t, tile) else {
                without.push(tile);
                continue;
            };
            let make = js_sys::Date::now() - t0 < MAKING_MS;
            let img = cache::canvas(&key, *strengths, pool, make).or_else(|| {
                if make {
                    return None;
                }
                waiting = true;
                cache::old_canvas(&key, *strengths)
            });
            let Some(img) = img else {
                continue;
            };
            place.draw(ctx, &img, tile, 0..SOURCE_LAYERS_ROWS, scroll);
        }
        // A recording that has just stopped: the tiles from before the stop.
        if let Some((of_live, origin)) = live::held(t) {
            draw_held(ctx, &place, &of_live, origin, scroll, &without, *strengths);
        }
    };
    match rest {
        Some(parts) => detail::draw_in_parts(ctx, &parts, height, draw_rest),
        None => draw_rest(),
    }
    if waiting {
        request_animation_frame(move || {
            let _ = state
                .source_layers
                .pictures_left()
                .try_update(|n| *n = n.wrapping_add(1));
        });
    }
}

/// Draws the live tiles `t` in the places of the recording's tiles `without`. The recording
/// starts at `origin` seconds of the live view.
fn draw_held(
    ctx: &CanvasRenderingContext2d,
    place: &Placement,
    t: &Target,
    origin: f64,
    scroll: f64,
    without: &[u64],
    strengths: Strengths,
) {
    if without.is_empty() {
        live::let_go();
        return;
    }
    let of_live = Placement {
        rate: f64::from(t.rate),
        ..*place
    };
    let pool = of_live.pool();
    for &tile in without {
        // Where [`Placement::draw`] puts the recording's own tile.
        let from = (tile * TILE_SAMPLES) as f64 - HOP as f64 / 2.0;
        let (start, secs) = (from / place.rate, TILE_SAMPLES as f64 / place.rate);
        ctx.save();
        ctx.begin_path();
        let x = (start - scroll) * place.px_per_sec;
        ctx.rect(x, 0.0, secs * place.px_per_sec, place.height);
        ctx.clip();
        let samples = |s: f64| (s + origin) * of_live.rate;
        for live_tile in tiles_for(samples(start), samples(start + secs), t.total) {
            let img = cache::drawn_key(t, live_tile)
                .and_then(|key| cache::canvas(&key, strengths, pool, true));
            if let Some(img) = img {
                of_live.draw(ctx, &img, live_tile, 0..SOURCE_LAYERS_ROWS, scroll + origin);
            }
        }
        ctx.restore();
    }
}

/// What the layers are doing, to write over the picture, so it can be read
/// without opening the View menu. Tracks the layers' state, not the view.
fn note(state: AppState) -> Option<String> {
    if !on(state) {
        return None;
    }
    let Some(t) = target(state) else {
        return super::blocked_note(state).map(str::to_string);
    };
    match state.source_layers.status().get() {
        super::Status::Idle => super::partial_view(state, &t).map(|seconds| {
            format!("Echo separation is drawn only in the middle of this view. To see it across the whole view, zoom in until it shows {}\u{a0}s or less.", super::menu::seconds_down(seconds))
        }),
        super::Status::Computing { done, total } => Some(format!(
            "Echo separation: {done} of {total} sections done"
        )),
        super::Status::ZoomedOut(seconds) => Some(format!(
            "Echo separation is drawn only in the middle of this view. To see it across the whole view, zoom in until it shows {}\u{a0}s or less.",
            super::menu::seconds_down(seconds)
        )),
        other => super::menu::status_text(other),
    }
}

/// See [`SourceLayersCanvas`].
pub type DrawnView = (f64, f64, Option<f64>, Option<f64>);

/// The overlay canvas. Goes inside `.chart-stage`, after the spectrogram
/// canvas. `size_tick` goes up when the spectrogram canvas is resized.
#[component]
pub fn SourceLayersCanvas(
    size_tick: RwSignal<u32>,
    /// Scroll, zoom, and the lowest and highest frequency, as the spectrogram was last drawn.
    /// It draws in the animation frame after a change, so with the app's own scroll the layers
    /// were a frame of scrolling ahead of it while a recording played.
    view: RwSignal<Option<DrawnView>>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();

    Effect::new(move || {
        let _ = size_tick.get();
        let view = view.get();
        let _ = state.viewmode.spectrogram_canvas_width().get();
        // Zoomed in, the layers take their detail from the spectrogram's
        // tiles, so they are drawn again when more tiles are computed.
        let zoom = view.map_or(1.0, |v| v.1);
        let resonators = state.viewmode.main_view().get() == crate::state::MainView::Resonators;
        let detail_from = state.source_layers.detail_from().get();
        if on(state)
            && (detail_from.lod(zoom).is_some()
                || resonators && detail_from == DetailFrom::Spectrogram)
        {
            state.viewmode.tile_ready_signal().track();
        }
        // In 3D the spectrogram's draw Effect draws the layers, on the canvas
        // that is laid over the surface.
        let wanted = if crate::view_3d::shown(state) {
            None
        } else {
            wanted(state)
        };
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
        let (Some(wanted), Some((scroll, zoom, min_display, max_display))) = (wanted, view) else {
            return;
        };
        let view = View {
            width: f64::from(w),
            height: f64::from(h),
            scroll,
            zoom,
            time_res: super::column_secs(state),
            min_display,
            max_display,
        };
        draw(state, &ctx, &wanted, &view);
    });

    // Only in the page while the overlay is on, so the spectrogram canvas
    // stays the only canvas in `.chart-stage` for everyone else.
    view! {
        <Show when=move || on(state)>
            <canvas class="source-layers-canvas" node_ref=canvas_ref/>
        </Show>
    }
}

/// [`note`] over the picture. An element of its own, so that no mark covers it.
#[component]
pub fn SourceLayersNote() -> impl IntoView {
    let state = expect_context::<AppState>();
    // Tracks the view too: whether the layers cover all of it changes with
    // the zoom.
    let text = Memo::new(move |_| {
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        state.viewmode.spectrogram_canvas_width().track();
        note(state)
    });
    move || {
        text.get()
            .map(|t| view! { <div class="source-layers-note">{t}</div> })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(min_freq: f64, max_freq: f64) -> Placement {
        Placement {
            rate: 192_000.0,
            min_freq,
            max_freq,
            height: 720.0,
            px_per_sec: 1000.0,
        }
    }

    #[test]
    fn rows_cover_the_frequency_range_in_whole_pools() {
        let one = Pool { cols: 1, rows: 1 };
        // 96 kHz over 1024 rows: 93.75 Hz a row.
        assert_eq!(place(0.0, 96_000.0).rows(one), 0..1024);
        assert_eq!(place(0.0, 24_000.0).rows(one), 0..257);
        assert_eq!(place(20_000.0, 60_000.0).rows(one), 213..641);
        let four = Pool { cols: 1, rows: 4 };
        assert_eq!(place(20_000.0, 60_000.0).rows(four), 212..644);
        // Nothing to show still gives one pool of rows inside the picture.
        assert_eq!(place(96_000.0, 100_000.0).rows(four), 1020..1024);
    }

    #[test]
    fn cropped_rows_blend_to_the_same_pixels() {
        let layers: Vec<u8> = (0..SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS)
            .map(|i| (i * 7 % 251) as u8)
            .collect();
        let pool = Pool { cols: 2, rows: 4 };
        let shown = Strengths::usual([true, false, true]);
        let full = blend(&layers, shown, pool);
        let part = blend_rows(&layers, shown, pool, 400..800);
        let w = TILE_COLUMNS / pool.cols * 4;
        // Picture rows run from the top: rows 800..1024 come first in full.
        let skip = (SOURCE_LAYERS_ROWS - 800) / pool.rows;
        assert_eq!(part.len(), 100 * w);
        assert_eq!(part[..], full[skip * w..(skip + 100) * w]);
    }

    #[test]
    fn a_half_opaque_line_over_echo_has_the_colour_of_lines() {
        let plane = SOURCE_LAYERS_ROWS * TILE_COLUMNS;
        let mut layers = vec![0u8; SOURCE_LAYERS_COUNT * plane];
        // The first two cells of the top row: echo, and echo with a line.
        let top = plane - TILE_COLUMNS;
        layers[Layer::Echo.index() * plane + top..][..2].fill(255);
        layers[Layer::Lines.index() * plane + top + 1] = 100;
        let rgba = blend(
            &layers,
            Strengths::usual([true; 3]),
            Pool { cols: 1, rows: 1 },
        );
        assert_eq!(rgba[..3], STYLE[Layer::Echo.index()].0);
        assert_eq!(rgba[4..7], STYLE[Layer::Lines.index()].0);
        assert!(rgba[7] > rgba[3]);
        assert_eq!(rgba[8..12], [0; 4]);
    }

    #[test]
    fn a_slider_makes_its_own_layer_stronger_or_fainter() {
        let values = [vec![40u8], vec![], vec![40u8]];
        let alpha =
            |lines: u8, echo: u8| compose(&values, Strengths([lines, 0, echo]), 1, strength)[3];
        assert!(alpha(100, 0) > alpha(50, 0) && alpha(200, 0) > alpha(100, 0));
        assert_eq!(alpha(0, 0), 0);
        let usual = f32::from(alpha(0, 100));
        assert!((f32::from(alpha(0, 200)) - 2.0 * usual).abs() <= 1.0);
        // Never more than opaque.
        let loud = [vec![255u8], vec![], vec![]];
        assert_eq!(compose(&loud, Strengths([200, 0, 0]), 1, strength)[3], 255);
    }

    #[test]
    fn packed_tiles_blend_to_the_same_pixels() {
        // Mostly zeros, as the network's pictures are.
        let layers: Vec<u8> = (0..SOURCE_LAYERS_COUNT * SOURCE_LAYERS_ROWS * TILE_COLUMNS)
            .map(|i| if i % 13 < 3 { (i * 7 % 251) as u8 } else { 0 })
            .collect();
        let packed = cache::pack_zeros(&layers);
        for pool in [
            Pool { cols: 1, rows: 1 },
            Pool { cols: 2, rows: 4 },
            Pool { cols: 16, rows: 16 },
        ] {
            for shown in [
                [true, true, true],
                [false, true, false],
                [true, false, true],
            ]
            .map(Strengths::usual)
            {
                assert_eq!(
                    blend_packed(&packed, shown, pool),
                    blend(&layers, shown, pool),
                    "{pool:?} {shown:?}"
                );
            }
        }
    }
}
