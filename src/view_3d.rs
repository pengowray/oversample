//! The 3D spectrogram: the main view's picture as a surface that leans back,
//! with louder sounds higher. The View bar's 3D switch turns it on.
//!
//! The surface only leans back; it turns only during a drag ([`Spin`]), and then swings
//! back. So a frequency is at the same height right across the picture, and the
//! front edge is as wide as the flat picture. The frequency strip on the left and the
//! time axis below stay correct, with the strip's frequencies moved by [`Floor`].
//! ("Open in 3D window" in a selection's menu opens a 3D picture that stays turned.)
//!
//! Seen from the front the surface gets narrower to the back, so it goes on past
//! both sides of the flat picture, as far as its back edge needs to fill the
//! width ([`Floor::side`]). The heights and the marks are drawn on canvases that
//! are that much wider. What is drawn over the spectrogram keeps the flat
//! picture's positions, with 0 at the left edge of the view, and asks [`across`]
//! how far it has to go on to the left and right.
//!
//! `js/spectrogram-3d.js` draws the surface with WebGL. The spectrogram's
//! draw Effect gives it the picture ([`draw`]).

use crate::canvas::spectrogram_renderer::{Colormap, ColormapMode};
use crate::state::store_fields::*;
use crate::state::{AppState, MainView};
use leptos::prelude::*;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

pub const DEFAULT_TILT_DEG: f64 = 45.0;
/// Seen from closer to straight above, calls lean away from the middle of the
/// picture, to the wrong times and frequencies.
pub const MIN_TILT_DEG: f64 = 20.0;
/// Further back, the far half of the frequencies is a thin line.
pub const MAX_TILT_DEG: f64 = 70.0;
pub const DEFAULT_HEIGHT_PCT: f64 = 30.0;
pub const MIN_HEIGHT_PCT: f64 = 5.0;
pub const MAX_HEIGHT_PCT: f64 = 80.0;
/// "See-through" in the 3D menu: 0 is off.
pub const MAX_SEE_THROUGH_PCT: f64 = 100.0;
/// "Front opacity" in the 3D menu.
pub const DEFAULT_FRONT_OPACITY_PCT: f64 = 10.0;
/// At 100 nothing would be see-through.
pub const MAX_FRONT_OPACITY_PCT: f64 = 90.0;

/// Distance from the eye to the front edge, in picture heights. Nearer makes
/// the back edge narrower.
const EYE_DISTANCE: f64 = 3.0;
/// How many points the grid may have. Phones have slower graphics chips.
const MAX_POINTS: f64 = 130_000.0;
const MAX_POINTS_MOBILE: f64 = 50_000.0;

/// Where silent points of the surface are on the screen. Positions are CSS px
/// from the top left corner, of the flat picture or of the 3D one.
///
/// The formulas are also in the vertex shader in `js/spectrogram-3d.js`:
/// change both together.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    width: f64,
    height: f64,
    cos: f64,
    sin: f64,
    distance: f64,
    /// Length of the surface from front to back. Longer than `height` when
    /// it leans back, so that it still fills most of the picture.
    depth: f64,
}

impl Floor {
    pub fn new(width: f64, height: f64, tilt_deg: f64) -> Self {
        let (sin, cos) = tilt_deg.to_radians().sin_cos();
        let mut floor = Self {
            width,
            height,
            cos,
            sin,
            distance: height * EYE_DISTANCE,
            depth: height,
        };
        // Room above the back edge for the highest sounds there.
        let back_edge = height * (1.0 - 0.2 * sin);
        floor.depth = floor.along(back_edge);
        floor
    }

    /// Distance along the surface from the front edge of the point seen `up`
    /// px above the picture's bottom edge.
    fn along(&self, up: f64) -> f64 {
        let mid = self.height / 2.0;
        // Never 0 or less for tilts up to MAX_TILT_DEG inside the picture.
        let slope = (self.cos * self.distance - (up - mid) * self.sin).max(1e-6);
        up * self.distance / slope
    }

    /// How much smaller things are at `along` than at the front edge.
    fn scale(&self, along: f64) -> f64 {
        self.distance / (self.distance + along * self.sin)
    }

    /// How far the surface goes on past the left and the right edge of the flat
    /// picture, so that its back edge is as wide as the screen. Whole px, for
    /// `viewport::whole_px_scroll`. Any height of the picture gives the same.
    pub fn side(&self) -> f64 {
        let back = self.scale(self.depth);
        (self.width / 2.0 * (1.0 / back - 1.0) - 1e-6)
            .ceil()
            .max(0.0)
    }

    /// The left and the right end of what is on the screen at height `y` of the
    /// flat picture.
    fn seen_at(&self, y: f64) -> (f64, f64) {
        let y = self.project_y(y);
        (self.unproject(0.0, y).0, self.unproject(self.width, y).0)
    }

    /// From the flat picture to the screen.
    pub fn project(&self, x: f64, y: f64) -> (f64, f64) {
        let along = (1.0 - y / self.height) * self.depth;
        let scale = self.scale(along);
        let mid_y = self.height / 2.0;
        let mid_x = self.width / 2.0;
        let up = mid_y + (along * self.cos - mid_y) * scale;
        (mid_x + (x - mid_x) * scale, self.height - up)
    }

    /// From the screen to the flat picture. A point past the back edge is
    /// above the flat picture (y below 0).
    pub fn unproject(&self, x: f64, y: f64) -> (f64, f64) {
        let along = self.along(self.height - y);
        let mid_x = self.width / 2.0;
        (
            mid_x + (x - mid_x) / self.scale(along),
            (1.0 - along / self.depth) * self.height,
        )
    }

    /// [`Self::project`] for a height alone. Any x gives the same result.
    pub fn project_y(&self, y: f64) -> f64 {
        self.project(0.0, y).1
    }

    /// [`Self::unproject`] for a height alone.
    pub fn unproject_y(&self, y: f64) -> f64 {
        self.unproject(0.0, y).1
    }
}

/// Whether the 3D switch applies to what the main view shows. Tracked.
///
/// Flow has colours that don't follow loudness, and Chromagram, Wave and Dots
/// are drawn by other code. Clips on several rows would be several surfaces.
pub fn available(state: AppState) -> bool {
    view_has_3d(state)
        && state
            .timeline
            .active()
            .with(|t| t.as_ref().is_none_or(|tl| tl.row_count <= 1))
}

/// Whether the chosen main view can be in 3D, whatever is open. Tracked.
pub fn view_has_3d(state: AppState) -> bool {
    matches!(
        state.viewmode.main_view().get(),
        MainView::Spectrogram | MainView::Resonators
    )
}

/// Whether the main view is in 3D now. Tracked.
pub fn shown(state: AppState) -> bool {
    state.spect.view_3d().get() && available(state)
}

/// The floor for a picture of this size, or `None` while the main view is
/// flat. Tracked.
pub fn floor(state: AppState, width: f64, height: f64) -> Option<Floor> {
    (shown(state) && height > 0.0).then(|| Floor::new(width, height, state.spect.tilt_3d().get()))
}

/// [`Floor::side`] of the main view, 0 while it is flat. Tracked.
pub fn side(state: AppState, width: f64) -> f64 {
    floor(state, width, 1.0).map_or(0.0, |f| f.side())
}

/// The left and the right end of what is on the screen at height `y`, for a view
/// `width` px wide: 0 and `width`, or further out with a `floor`.
pub fn seen_on(floor: Option<&Floor>, width: f64, y: f64) -> (f64, f64) {
    floor.map_or((0.0, width), |f| f.seen_at(y))
}

#[wasm_bindgen]
extern "C" {
    type View;

    #[wasm_bindgen(js_namespace = ["window", "oversampleSpectrogram3d"], js_name = create, catch)]
    fn create(canvas: &HtmlCanvasElement, fixed_scale: f64) -> Result<Option<View>, JsValue>;
    #[wasm_bindgen(method)]
    fn draw(
        this: &View,
        level: &HtmlCanvasElement,
        marks: &HtmlCanvasElement,
        colours: &js_sys::Uint8Array,
        balls: &js_sys::Float32Array,
        view: &[f64],
    );
    #[wasm_bindgen(method)]
    fn playhead(this: &View, x: f64);
    #[wasm_bindgen(method)]
    fn repaint(this: &View, x: f64);
    #[wasm_bindgen(method)]
    fn pick(this: &View, x: f64, y: f64) -> Option<Vec<f64>>;
    #[wasm_bindgen(method)]
    fn hold(this: &View, x: Option<f64>, y: Option<f64>);
    #[wasm_bindgen(method)]
    fn turn(this: &View, spin: f64, lean: f64);
    #[wasm_bindgen(method)]
    fn angle(this: &View) -> f64;
    #[wasm_bindgen(method, js_name = letGo)]
    fn let_go(this: &View);
    #[wasm_bindgen(method)]
    fn dispose(this: &View);
}

thread_local! {
    /// The surface on screen. There is one main view, so at most one.
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
    /// The grey spectrogram the heights come from.
    static LEVEL: RefCell<Option<Drawn>> = const { RefCell::new(None) };
    /// The marks that are laid over the surface.
    static MARKS: RefCell<Option<Drawn>> = const { RefCell::new(None) };
    /// The labels of the frame being drawn.
    static FLAT_LABELS: RefCell<Option<FlatLabels>> = const { RefCell::new(None) };
    /// The canvas of [`FlatLabels`].
    static LABELS: RefCell<Option<HtmlCanvasElement>> = const { RefCell::new(None) };
}

/// A canvas that is not in the page.
type Drawn = (HtmlCanvasElement, CanvasRenderingContext2d);

fn new_canvas(width: u32, height: u32) -> Option<HtmlCanvasElement> {
    let canvas = web_sys::window()?
        .document()?
        .create_element("canvas")
        .ok()?
        .dyn_into::<HtmlCanvasElement>()
        .ok()?;
    canvas.set_width(width);
    canvas.set_height(height);
    Some(canvas)
}

fn new_drawn(width: u32, height: u32) -> Option<Drawn> {
    let canvas = new_canvas(width, height)?;
    let ctx = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<CanvasRenderingContext2d>()
        .ok()?;
    Some((canvas, ctx))
}

/// The canvases to draw to for [`draw`]: the spectrogram, in grey, and the marks.
pub struct Canvases {
    pub level: CanvasRenderingContext2d,
    /// Clear, with x = 0 at the left edge of the view.
    pub marks: CanvasRenderingContext2d,
}

/// The [`Canvases`] for a view of `floor`'s size. Both are `floor.side()` px wider
/// at the left and at the right.
pub fn canvases(floor: &Floor) -> Option<Canvases> {
    let side = floor.side();
    let (width, height) = ((floor.width + 2.0 * side) as u32, floor.height as u32);
    let of = |kept: &RefCell<Option<Drawn>>| {
        let mut kept = kept.borrow_mut();
        if kept.is_none() {
            *kept = Some(new_drawn(width, height)?);
        }
        let (canvas, ctx) = kept.as_ref()?;
        if canvas.width() != width || canvas.height() != height {
            canvas.set_width(width);
            canvas.set_height(height);
        }
        Some(ctx.clone())
    };
    let level = LEVEL.with(of)?;
    let marks = MARKS.with(of)?;
    start_marks(&marks, side, f64::from(width), f64::from(height));
    Some(Canvases { level, marks })
}

/// Clears a marks canvas and puts x = 0 at the left edge of the view.
fn start_marks(ctx: &CanvasRenderingContext2d, side: f64, width: f64, height: f64) {
    let _ = ctx.set_transform(1.0, 0.0, 0.0, 1.0, side, 0.0);
    ctx.clear_rect(-side, 0.0, width, height);
}

/// Text in front of the surface. Text on the surface would be bent by every
/// bump and too small at the back.
struct FlatLabels {
    ctx: CanvasRenderingContext2d,
    floor: Floor,
    /// The x of the view's left edge for what draws now: 0, or [`Floor::side`] in
    /// [`from_left_end`].
    left: f64,
    /// Left, top, right and bottom of each label drawn in this frame.
    placed: Vec<[f64; 4]>,
}

/// While this is kept, [`fill_text`] draws in front of the surface.
pub struct FlatLabelsFrame;

impl Drop for FlatLabelsFrame {
    fn drop(&mut self) {
        FLAT_LABELS.with(|f| *f.borrow_mut() = None);
    }
}

/// Clears the labels and starts a frame's. `None` before [`View3dCanvas`] is
/// on the page.
pub fn flat_labels(floor: Floor, width: u32, height: u32) -> Option<FlatLabelsFrame> {
    let canvas = LABELS.with(|l| l.borrow().clone())?;
    flat_labels_on(&canvas, floor, width, height)
}

/// [`flat_labels`] on a given canvas. Keep the result only while drawing,
/// with no `await`: there is one set of labels at a time, and the main view
/// starts its own at each draw.
fn flat_labels_on(
    canvas: &HtmlCanvasElement,
    floor: Floor,
    width: u32,
    height: u32,
) -> Option<FlatLabelsFrame> {
    let ctx = canvas
        .get_context("2d")
        .ok()??
        .dyn_into::<CanvasRenderingContext2d>()
        .ok()?;
    if canvas.width() != width || canvas.height() != height {
        // This clears it too.
        canvas.set_width(width);
        canvas.set_height(height);
    } else {
        ctx.clear_rect(0.0, 0.0, width as f64, height as f64);
    }
    FLAT_LABELS.with(|f| {
        *f.borrow_mut() = Some(FlatLabels {
            ctx,
            floor,
            left: 0.0,
            placed: Vec::new(),
        })
    });
    Some(FlatLabelsFrame)
}

/// Whether overlays are being drawn for the 3D picture now.
pub fn drawing_marks() -> bool {
    FLAT_LABELS.with(|f| f.borrow().is_some())
}

/// The left and the right end of what is drawn over the spectrogram, for a view
/// `width` px wide: 0 and `width`, or in 3D the ends of the surface.
pub fn across(width: f64) -> (f64, f64) {
    FLAT_LABELS.with(|f| {
        f.borrow().as_ref().map_or((0.0, width), |flat| {
            let side = flat.floor.side();
            (-side, width + side)
        })
    })
}

/// As [`across`], but only what is on the screen at height `y` ([`seen_on`]): where a
/// handle or a label at the edge of the view goes.
pub fn seen_at(width: f64, y: f64) -> (f64, f64) {
    FLAT_LABELS.with(|f| seen_on(f.borrow().as_ref().map(|flat| &flat.floor), width, y))
}

/// Runs `draw`, which draws on `ctx` a picture as wide as the surface, with x = 0 at
/// the surface's left end. `side` is [`Floor::side`], or 0 in the flat view.
pub fn from_left_end<R>(ctx: &CanvasRenderingContext2d, side: f64, draw: impl FnOnce() -> R) -> R {
    if side == 0.0 {
        return draw();
    }
    let move_labels = |to: f64| {
        FLAT_LABELS.with(|f| {
            if let Some(flat) = f.borrow_mut().as_mut() {
                flat.left = to;
            }
        });
    };
    ctx.save();
    let _ = ctx.translate(-side, 0.0);
    move_labels(side);
    let drawn = draw();
    move_labels(0.0);
    ctx.restore();
    drawn
}

/// `ctx.fill_text` for text over the spectrogram. In 3D it is drawn in front
/// of the surface, at the point of the surface where the flat view has it,
/// and left out where it would cover another label: labels are closer
/// together at the back.
pub fn fill_text(ctx: &CanvasRenderingContext2d, text: &str, x: f64, y: f64) {
    fill_text_beside(ctx, text, (x, y), (0.0, 0.0));
}

/// [`fill_text`] at `offset` px from the point `at`. In 3D the offset stays
/// the same at any distance, as for buttons beside the same point.
pub fn fill_text_beside(
    ctx: &CanvasRenderingContext2d,
    text: &str,
    at: (f64, f64),
    offset: (f64, f64),
) {
    FLAT_LABELS.with(|f| {
        let mut f = f.borrow_mut();
        let Some(flat) = f.as_mut() else {
            let _ = ctx.fill_text(text, at.0 + offset.0, at.1 + offset.1);
            return;
        };
        let (x, y) = flat.floor.project(at.0 - flat.left, at.1);
        let (x, y) = (x + offset.0, y + offset.1);
        let to = &flat.ctx;
        to.set_font(&ctx.font());
        to.set_text_align(&ctx.text_align());
        to.set_text_baseline(&ctx.text_baseline());
        let Ok(m) = to.measure_text(text) else {
            return;
        };
        let spot = [
            x - m.actual_bounding_box_left(),
            y - m.actual_bounding_box_ascent(),
            x + m.actual_bounding_box_right(),
            y + m.actual_bounding_box_descent(),
        ];
        let covered = |p: &[f64; 4]| {
            spot[0] < p[2] + 2.0
                && spot[2] > p[0] - 2.0
                && spot[1] < p[3] + 2.0
                && spot[3] > p[1] - 2.0
        };
        if flat.placed.iter().any(covered) {
            return;
        }
        flat.placed.push(spot);
        to.set_global_alpha(ctx.global_alpha());
        to.set_line_join("round");
        to.set_line_width(3.0);
        to.set_stroke_style_str("rgba(0, 0, 0, 0.75)");
        let _ = to.stroke_text(text, x, y);
        if let Some(colour) = ctx.fill_style().as_string() {
            to.set_fill_style_str(&colour);
        }
        let _ = to.fill_text(text, x, y);
    });
}

/// What [`draw`] needs besides the pictures. Positions are from the left edge of the
/// view.
pub struct Frame {
    pub floor: Floor,
    /// Where the recording starts and ends, px from the left edge. The grid
    /// moves with the start. There is no surface before it or after the end.
    pub start_px: f64,
    pub end_px: f64,
    /// Height of the loudest sound, in percent of the picture's height.
    pub height_pct: f64,
    /// How far up the picture the low frequencies are see-through, in percent.
    pub see_through_pct: f64,
    /// How solid the see-through part is at the front edge, in percent.
    pub front_opacity_pct: f64,
    /// The colours, with the HFR band in fractions of the recording's range.
    pub colormap: ColormapMode,
    /// Under the source layers the surface is grey, at this brightness (0 to 1). The marks
    /// keep their colours.
    pub behind_layers: Option<f64>,
    /// The part of the recording's range that is in view, in fractions.
    pub crop_lo: f64,
    pub crop_hi: f64,
    pub mobile: bool,
    pub balls: Vec<Ball>,
}

/// A ball that lies on the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    /// Its place on the flat picture, px from the top left corner.
    pub x: f64,
    pub y: f64,
    /// Red, green and blue, 0 to 1.
    pub rgb: [f32; 3],
}

/// The balls as the script takes them: x from the surface's left end, y up from the
/// bottom edge, and the colour of each. The farthest come first, because a ball's smooth edge is
/// mixed with what is already drawn behind it.
fn ball_numbers(balls: &[Ball], side: f64, height: f64) -> Vec<f32> {
    let mut sorted: Vec<&Ball> = balls.iter().collect();
    sorted.sort_by(|a, b| a.y.total_cmp(&b.y));
    sorted
        .iter()
        .flat_map(|b| {
            let [r, g, blue] = b.rgb;
            [(b.x + side) as f32, (height - b.y) as f32, r, g, blue]
        })
        .collect()
}

/// Draws the surface from the [`canvases`], with the marks (the source layers and
/// the overlays, on a clear background) laid over it.
pub fn draw(frame: &Frame) {
    let canvas = |of: &RefCell<Option<Drawn>>| of.borrow().as_ref().map(|(c, _)| c.clone());
    let (Some(level), Some(marks)) = (LEVEL.with(canvas), MARKS.with(canvas)) else {
        return;
    };
    VIEW.with(|v| {
        if let Some(view) = v.borrow().as_ref() {
            draw_on(view, &level, &marks, frame);
        }
    });
}

fn draw_on(view: &View, level: &HtmlCanvasElement, marks: &HtmlCanvasElement, frame: &Frame) {
    let floor = &frame.floor;
    let max_points = if frame.mobile {
        MAX_POINTS_MOBILE
    } else {
        MAX_POINTS
    };
    // Whole pixels, as are the start and the phase: see
    // `viewport::whole_px_scroll`.
    let cell = (floor.width * floor.height / max_points)
        .sqrt()
        .round()
        .max(2.0);
    let side = floor.side();
    // One column more than fills the width, because the grid is moved left
    // by up to one cell. The script leaves out the points beside the screen.
    let nx = ((floor.width + 2.0 * side) / cell).ceil() + 2.0;
    let ny = (floor.height / cell).ceil() + 1.0;
    let start_px = frame.start_px.round() + side;
    let phase = (-start_px).rem_euclid(cell);

    let (colormap, band) = match frame.colormap {
        ColormapMode::Uniform(c) => (c, (-1.0, 2.0)),
        ColormapMode::HfrFocus {
            colormap,
            band_ff_lo_frac,
            band_ff_hi_frac,
        } => {
            let span = (frame.crop_hi - frame.crop_lo).max(1e-9);
            (
                colormap,
                (
                    (band_ff_lo_frac - frame.crop_lo) / span,
                    (band_ff_hi_frac - frame.crop_lo) / span,
                ),
            )
        }
    };
    view.draw(
        level,
        marks,
        &colours(colormap),
        &js_sys::Float32Array::from(&ball_numbers(&frame.balls, side, floor.height)[..]),
        &[
            floor.width,
            floor.height,
            floor.cos,
            floor.sin,
            floor.distance,
            floor.depth,
            floor.height * frame.height_pct / 100.0,
            nx,
            ny,
            cell,
            phase,
            band.0,
            band.1,
            start_px,
            frame.end_px + side,
            frame.behind_layers.unwrap_or(-1.0),
            side,
            frame.see_through_pct / 100.0,
            frame.front_opacity_pct / 100.0,
        ],
    );
}

/// A 3D picture of its own, for a video export: the surface, the grey
/// spectrogram its heights come from, the marks laid over it and the labels
/// in front. The main view's picture is not touched.
pub struct ExportSurface {
    view: View,
    surface: HtmlCanvasElement,
    level: Drawn,
    marks: Drawn,
    labels: HtmlCanvasElement,
    pub floor: Floor,
}

impl ExportSurface {
    /// `None` where WebGL 2 is unavailable.
    pub fn new(floor: Floor) -> Option<Self> {
        let (width, height) = (floor.width as u32, floor.height as u32);
        let surface = new_canvas(width, height)?;
        let view = create(&surface, 1.0).ok()??;
        let wide = width + 2 * floor.side() as u32;
        Some(Self {
            view,
            surface,
            level: new_drawn(wide, height)?,
            marks: new_drawn(wide, height)?,
            labels: new_canvas(width, height)?,
            floor,
        })
    }

    /// Where the spectrogram is drawn, in grey, [`Floor::side`] px wider at each side.
    pub fn level_ctx(&self) -> &CanvasRenderingContext2d {
        &self.level.1
    }

    /// Where a frame's marks are drawn: clear, with x = 0 at the left edge of the view.
    pub fn start_marks(&self) -> &CanvasRenderingContext2d {
        let (canvas, ctx) = &self.marks;
        let (width, height) = (f64::from(canvas.width()), f64::from(canvas.height()));
        start_marks(ctx, self.floor.side(), width, height);
        ctx
    }

    /// Starts a frame's labels: see [`flat_labels_on`].
    pub fn labels(&self) -> Option<FlatLabelsFrame> {
        let (width, height) = (self.surface.width(), self.surface.height());
        flat_labels_on(&self.labels, self.floor, width, height)
    }

    /// Draws the surface from the level and marks canvases, with the
    /// playhead at `playhead_x` px (below -1e5 for none).
    pub fn draw(&self, frame: &Frame, playhead_x: f64) {
        // `draw_on` paints at once, with this playhead.
        self.view.playhead(playhead_x);
        draw_on(&self.view, &self.level.0, &self.marks.0, frame);
    }

    /// Draws the last surface again with the playhead moved.
    pub fn move_playhead(&self, playhead_x: f64) {
        self.view.repaint(playhead_x);
    }

    /// Copies the picture to `ctx`. Call it straight after [`Self::draw`]
    /// or [`Self::move_playhead`], with no `await` between: the browser
    /// clears a WebGL canvas once it has been shown.
    pub fn copy_to(&self, ctx: &CanvasRenderingContext2d) {
        let _ = ctx.draw_image_with_html_canvas_element(&self.surface, 0.0, 0.0);
        let _ = ctx.draw_image_with_html_canvas_element(&self.labels, 0.0, 0.0);
    }
}

impl Drop for ExportSurface {
    fn drop(&mut self) {
        self.view.dispose();
    }
}

fn colours(colormap: Colormap) -> js_sys::Uint8Array {
    let mut rgba = [0u8; 256 * 4];
    for (grey, px) in rgba.chunks_exact_mut(4).enumerate() {
        let [r, g, b] = colormap.apply(grey as u8);
        px.copy_from_slice(&[r, g, b, 255]);
    }
    js_sys::Uint8Array::from(&rgba[..])
}

/// The flat picture's position under the pointer at `x`, `y` on the 3D
/// picture: the point of the surface seen there, or of the floor where there
/// is no surface. `None` while the main view is flat. Not tracked.
pub fn flat_position(
    state: AppState,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Option<(f64, f64)> {
    let floor = untrack(|| floor(state, width, height))?;
    let picked = VIEW.with(|v| v.borrow().as_ref().and_then(|view| view.pick(x, y)));
    Some(match picked.as_deref() {
        Some(&[across, up]) => (across * width, (1.0 - up) * height),
        _ => {
            let (fx, fy) = floor.unproject(x, y);
            (fx, fy.clamp(0.0, height))
        }
    })
}

/// Degrees of tilt for each px of a Shift+drag up or down.
const TILT_DEG_PER_PX: f64 = 0.25;
/// Degrees of spin for each px of a Shift+drag to the side: about 500 px for half a turn.
const SPIN_DEG_PER_PX: f64 = 0.35;

/// Tilts the picture for a drag of `dy` px (down is more) that started at
/// `start_tilt`.
pub fn drag_tilt(state: AppState, start_tilt: f64, dy: f64) {
    let tilt = (start_tilt + dy * TILT_DEG_PER_PX)
        .round()
        .clamp(MIN_TILT_DEG, MAX_TILT_DEG);
    if state.spect.tilt_3d().get_untracked() != tilt {
        state.spect.tilt_3d().set(tilt);
    }
}

/// The surface turned by the user, for as long as this is kept: like a record around the
/// point that they grabbed, to see its shape from the sides and from behind. Dropped, it
/// lets the surface swing back to its place.
///
/// The turn is only in `js/spectrogram-3d.js`. What is drawn over the picture at the
/// places of [`Floor`] is hidden meanwhile (`data-spinning` in style.css).
pub struct Spin {
    /// [`spin_deg`] at the start.
    from_deg: f64,
}

impl Spin {
    /// Holds the surface as it is now, also while it swings back from the last time, to turn
    /// it around what is seen at `at` (CSS px from the top left corner of the picture), or in
    /// the middle of the view.
    pub fn start(at: Option<(f64, f64)>) -> Self {
        let (x, y) = at.unzip();
        with_view(|view| view.hold(x, y));
        Self {
            from_deg: spin_deg(),
        }
    }

    /// For a drag of `dx` and `dy` px since [`Self::start`]. The front edge goes along with the
    /// pointer, and down leans the surface back more.
    pub fn drag(&self, dx: f64, dy: f64) {
        self.turn(dx * SPIN_DEG_PER_PX, dy);
    }

    /// For two fingers that have turned by `deg` degrees clockwise since [`Self::start`],
    /// and moved down by `dy` px. The surface turns with them.
    pub fn twist(&self, deg: f64, dy: f64) {
        self.turn(-deg, dy);
    }

    /// Spins it to `deg` degrees from its usual place.
    pub fn to(&self, deg: f64) {
        self.turn(deg - self.from_deg, 0.0);
    }

    fn turn(&self, deg: f64, dy: f64) {
        let lean = dy * TILT_DEG_PER_PX;
        with_view(|view| view.turn(deg.to_radians(), lean.to_radians()));
    }
}

impl Drop for Spin {
    fn drop(&mut self) {
        with_view(View::let_go);
    }
}

/// How far the surface is spun now, in degrees: more than 0 has moved the front edge to the
/// right. 0 at rest.
pub fn spin_deg() -> f64 {
    with_view(View::angle).unwrap_or(0.0).to_degrees()
}

fn with_view<R>(run: impl FnOnce(&View) -> R) -> Option<R> {
    VIEW.with(|v| v.borrow().as_ref().map(run))
}

pub fn save_tilt(state: AppState) {
    let tilt = state.spect.tilt_3d().get_untracked();
    crate::settings::set_raw(crate::settings::keys::TILT_3D, &tilt.to_string());
}

/// A strip beside the picture's floor: its heights match the picture's
/// frequencies. Tracked.
pub fn strip_floor(state: AppState, height: f64) -> Option<Floor> {
    // Heights don't depend on the picture's width.
    floor(state, 1.0, height)
}

/// The 3D picture, over the flat one, which is made see-through and still
/// takes the clicks. `redraw` goes up when the surface is ready to be drawn.
#[component]
pub fn View3dCanvas(redraw: RwSignal<u32>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let labels_ref = NodeRef::<leptos::html::Canvas>::new();

    Effect::new(move |_| {
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        match create(&canvas, 0.0) {
            Ok(Some(view)) => {
                VIEW.with(|v| *v.borrow_mut() = Some(view));
                LABELS.with(|l| *l.borrow_mut() = labels_ref.get_untracked().map(|c| c.into()));
                redraw.update(|n| *n = n.wrapping_add(1));
            }
            other => {
                if let Err(e) = other {
                    log::error!("3D spectrogram: {e:?}");
                }
                state.spect.view_3d().set(false);
                // Not tried again, with this message, each time the app opens.
                crate::settings::set_bool(crate::settings::keys::VIEW_3D, false);
                state.show_error_toast(
                    "The 3D view needs WebGL 2, which is turned off or unavailable here",
                );
            }
        }
    });
    on_cleanup(|| {
        LABELS.with(|l| *l.borrow_mut() = None);
        if let Some(view) = VIEW.with(|v| v.borrow_mut().take()) {
            view.dispose();
        }
    });

    // The playhead moves every frame. Only the surface is drawn again for it,
    // not the spectrogram (see the DOM playhead of the flat view).
    Effect::new(move |_| {
        redraw.track();
        let on = crate::components::playhead::is_shown(state);
        let x = if on {
            let playhead = state.playback.playhead_time().get();
            let scroll = state.view.scroll_offset().get();
            let zoom = state.view.zoom_level().get();
            let (time_res, _) = state.view_time_scale_untracked();
            (playhead - scroll) / time_res * zoom
        } else {
            -1e6
        };
        VIEW.with(|v| {
            if let Some(view) = v.borrow().as_ref() {
                view.playhead(x);
            }
        });
    });

    view! {
        <canvas node_ref=canvas_ref class="view-3d-canvas"></canvas>
        <canvas node_ref=labels_ref class="view-3d-labels"></canvas>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    #[test]
    fn the_farthest_balls_come_first() {
        let ball = |x, y| Ball {
            x,
            y,
            rgb: [1.0, 0.5, 0.0],
        };
        assert_eq!(
            ball_numbers(&[ball(1.0, 90.0), ball(2.0, 10.0)], 30.0, 100.0),
            [32.0, 90.0, 1.0, 0.5, 0.0, 31.0, 10.0, 1.0, 0.5, 0.0]
        );
    }

    #[test]
    fn no_tilt_is_the_flat_picture() {
        let f = Floor::new(1200.0, 600.0, 0.0);
        for p in [(0.0, 0.0), (1200.0, 600.0), (300.0, 450.0)] {
            assert!(close(f.project(p.0, p.1), p));
        }
    }

    #[test]
    fn the_front_edge_stays_where_the_time_axis_is() {
        for tilt in [20.0, 45.0, MAX_TILT_DEG] {
            let f = Floor::new(1200.0, 600.0, tilt);
            assert!(close(f.project(0.0, 600.0), (0.0, 600.0)));
            assert!(close(f.project(1200.0, 600.0), (1200.0, 600.0)));
        }
    }

    #[test]
    fn the_surface_fills_the_width_at_the_back() {
        assert_eq!(Floor::new(1200.0, 600.0, 0.0).side(), 0.0);
        for tilt in [20.0, 45.0, MAX_TILT_DEG] {
            let f = Floor::new(1200.0, 600.0, tilt);
            let side = f.side();
            // To the edge of the screen, and at most 1 px past it.
            let left = f.project(-side, 0.0).0;
            assert!(left <= 1e-6 && left > -1.0, "{tilt}: {left}");
            assert!(f.project(1200.0 + side, 0.0).0 >= 1200.0 - 1e-6);
            assert_eq!(side, Floor::new(1200.0, 1.0, tilt).side());
            let (from, to) = f.seen_at(0.0);
            assert!((from + side).abs() < 1.0 && (to - 1200.0 - side).abs() < 1.0);
            let front = f.seen_at(600.0);
            assert!(close(front, (0.0, 1200.0)), "{front:?}");
        }
    }

    #[test]
    fn unproject_reverses_project() {
        for tilt in [0.0, 20.0, 45.0, MAX_TILT_DEG] {
            let f = Floor::new(1200.0, 600.0, tilt);
            for p in [(0.0, 0.0), (1200.0, 10.0), (300.0, 450.0)] {
                let s = f.project(p.0, p.1);
                assert!(close(f.unproject(s.0, s.1), p), "{tilt} {p:?}");
            }
        }
    }

    #[test]
    fn the_back_edge_is_inside_the_picture_and_narrower() {
        let f = Floor::new(1200.0, 600.0, MAX_TILT_DEG);
        let (left, top) = f.project(0.0, 0.0);
        let (right, _) = f.project(1200.0, 0.0);
        assert!(top > 0.0 && top < 200.0, "{top}");
        assert!(left > 0.0 && right < 1200.0 && right - left > 400.0);
    }
}
