//! The boxes in an MP4 export (`crate::audio::video_export`): at their place
//! in the main view, scaled to the video, without the title bar's buttons.
//!
//! What a box shows is worked out for the frame's time in the recording by
//! the same steps as on screen (`Focus::playing`). Their clock is the video's:
//! ms since its first frame.

use super::drawing::ForVideo;
use super::drawing_bats::Hears;
use super::formants::{self, Vowel};
use super::garden::ForVideo as Garden;
use super::pulse::{self, Found, Look, Search, Shot};
use super::sound_icons::{self, SoundIcon};
use super::spectrum;
use super::{name, COMPACT_UNDER};
use crate::canvas::voice_marks::FormantDots;
use crate::classifier::moments::InUse;
use crate::components::line_model::VideoModel;
use crate::format_time::format_time_display;
use crate::live_embedding::{self, Grade, VideoReadings};
use crate::pip::focus::{Bands, Focus};
use crate::pip::place::{PipPlaces, Rect, EDGE, MIN_H, MIN_W};
use crate::pip::{Marked, PipBox};
use crate::sound_models::Spoken;
use crate::source_layers::inset::Inset;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use crate::voice::VoiceSettings;
use crate::web_util::call_js;
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, HtmlElement};

/// Whether the main view shows a box, so a video can. Tracked.
pub fn offered(state: AppState) -> bool {
    state.library.current_index().get().is_some()
        && !state.viewmode.clean_view().get()
        && PipBox::ALL.into_iter().any(|b| b.shown(state))
}

/// Whether an MP4 export has the boxes: the user's own tick, else as the main
/// view. Tracked.
pub fn wanted(state: AppState) -> bool {
    offered(state) && state.export.video_pip().get().unwrap_or(true)
}

/// Ms of video between two pictures of the charts, as on screen.
const CHART_TICK_MS: f64 = 100.0;
/// The video's kHz labels at the left and time labels at the bottom, px. The
/// boxes stay clear of them, as they do on screen.
const LABELS_W: f64 = 50.0;
const LABELS_H: f64 = 22.0;
/// The same in the main view (`.pip-layer` in style.css).
const VIEW_LABELS: (f64, f64) = (57.0, 24.0);

/// Room round a box for its shadow, in the box's own px.
const SHADOW: f64 = 16.0;
const FONT: &str = "\"Segoe UI\", system-ui, -apple-system, sans-serif";
const FONT_PX: f64 = 11.0;
const INK: &str = "#ccc";
const MUTED: &str = "#999";

/// The size of the area the boxes are in on screen, or `None` when they are
/// not over the picture: in a phone's strip.
fn view_area() -> Option<(f64, f64)> {
    let el = web_sys::window()?
        .document()?
        .query_selector(".pip-layer:not(.strip)")
        .ok()??;
    let (w, h) = (f64::from(el.client_width()), f64::from(el.client_height()));
    (w > 0.0 && h > 0.0).then_some((w, h))
}

/// Where the boxes `kinds` go in a video of `w` by `h` px, and how many of
/// its px there are for one px of a box on screen. `view` is [`view_area`].
fn places_in(
    places: &PipPlaces,
    kinds: &[PipBox],
    view: Option<(f64, f64)>,
    (w, h): (f64, f64),
) -> (Vec<Rect>, f64) {
    let area = (w - LABELS_W, h - LABELS_H);
    // Text of 11 px is readable in a video 720 px high, and no smaller.
    let least = (h / 720.0).max(1.0);
    let Some(view) = view else {
        let own = (area.0 / least, area.1 / least);
        let all = PipPlaces::default();
        let rects = kinds
            .iter()
            .map(|&b| scaled(all.get_in(b, own).rect(own), (least, least)))
            .collect();
        return (rects, least);
    };
    let by = (w / (view.0 + VIEW_LABELS.0), h / (view.1 + VIEW_LABELS.1));
    let scale = by.0.min(by.1).max(least);
    let rects = kinds
        .iter()
        .map(|&b| {
            let r = places.get_in(b, view).rect(view);
            let (bw, bh) = (
                (r.w * by.0).max(MIN_W * scale).min(area.0),
                (r.h * by.1).max(MIN_H * scale).min(area.1),
            );
            // A corner box stays the same way from its corner.
            let share = |at: f64, size: f64, room: f64| {
                let free = room - 2.0 * EDGE - size;
                if free > 0.0 {
                    ((at - EDGE) / free).clamp(0.0, 1.0)
                } else {
                    0.0
                }
            };
            let edge = EDGE * scale;
            let put = |share: f64, size: f64, room: f64| {
                (edge + share * (room - 2.0 * edge - size)).clamp(0.0, (room - size).max(0.0))
            };
            Rect {
                left: LABELS_W + put(share(r.left, r.w, view.0), bw, area.0),
                top: put(share(r.top, r.h, view.1), bh, area.1),
                w: bw,
                h: bh,
            }
        })
        .collect();
    (rects, scale)
}

fn scaled(r: Rect, (x, y): (f64, f64)) -> Rect {
    Rect {
        left: LABELS_W + r.left * x,
        top: r.top * y,
        w: r.w * x,
        h: r.h * y,
    }
}

/// The part of a video from `at_ms` on, for a note.
pub(super) fn part_from(at_ms: f64) -> String {
    match at_ms / 1000.0 {
        0.0..1.0 => "in the whole video".to_string(),
        at_s => format!("after {} in the video", format_time_display(at_s, 0)),
    }
}

/// The boxes of a video.
pub(crate) struct VideoBoxes {
    state: AppState,
    file: LoadedFile,
    bands: Bands,
    boxes: Vec<VideoBox>,
}

impl VideoBoxes {
    /// The boxes that are on now, for a video of `size` px whose picture has
    /// the frequencies `axis`, Hz, and which plays the times `range` (s) of the
    /// recording at `speed` times normal speed. `layers`: the video's source
    /// layers. Gives also a note when a box is left out. Waits for BirdNET when
    /// a box needs it; `None` when the export was cancelled meanwhile.
    pub(crate) async fn new(
        state: AppState,
        file: LoadedFile,
        size: (f64, f64),
        axis: (f64, f64),
        range: (f64, f64),
        speed: f64,
        layers: Option<Inset>,
    ) -> Option<(Self, Option<String>)> {
        let mut kinds: Vec<PipBox> =
            // Birds heard is of the live mic, not of the recording.
            untrack(|| {
                (PipBox::ALL.into_iter())
                    .filter(|&b| b != PipBox::Birds && b.shown(state))
                    .collect()
            });
        let mut left_out = Vec::new();
        // So that closing a box on screen does not stop its model before the
        // video's own box is made.
        let reads = |b: &PipBox| matches!(b, PipBox::Drawing | PipBox::Garden);
        let _in_use = kinds.iter().any(reads).then(InUse::new);
        let mut _model = None;
        let mut garden = None;
        let mut no_birdnet = None;
        let drawing_style = state.viewmode.pip_drawing_style().get_untracked();
        let hears = Hears::at_speed(state, file.audio.sample_rate, speed);
        for kind in kinds.clone() {
            let ready = match kind {
                PipBox::Map => live_embedding::ready_for_video(state, &file, range, speed)
                    .await
                    .map(|keep| _model = Some(keep)),
                PipBox::Drawing => match VideoModel::ready(state).await {
                    Err(why) if ForVideo::can_do_without(state, drawing_style, hears).await => {
                        no_birdnet = Some(why);
                        Ok(())
                    }
                    ready => ready,
                },
                PipBox::Garden => match hidden_element("") {
                    Some(el) => (Garden::open(state, el, file.audio.sample_rate).await)
                        .map(|g| garden = Some(g)),
                    None => Err("it could not be opened".to_string()),
                },
                PipBox::Pulse | PipBox::Spectrum | PipBox::Formants | PipBox::Birds => Ok(()),
            };
            if let Err(why) = ready {
                kinds.retain(|&b| b != kind);
                left_out.push(format!(
                    "The {} box is not in the video: {why}.",
                    name(kind)
                ));
            }
            if state.export.cancel().get_untracked() {
                return None;
            }
        }
        let note = (!left_out.is_empty()).then(|| left_out.join(" "));
        let (rects, scale) = state
            .viewmode
            .pip_places()
            .with_untracked(|p| places_in(p, &kinds, view_area(), size));
        let boxes = kinds
            .into_iter()
            .zip(rects)
            .filter_map(|(kind, rect)| {
                if kind == PipBox::Garden {
                    let body = Body::Garden(Box::new(garden.take()?));
                    return VideoBox::with(kind, rect, scale, body);
                }
                let mut b = VideoBox::new(state, &file, kind, rect, scale, speed, &layers)?;
                if let Body::Drawing(d) = &mut b.body {
                    if let Some(why) = no_birdnet.take() {
                        d.without(why);
                    }
                }
                Some(b)
            })
            .collect();
        let bands = Bands {
            axis: (Some(axis.0), Some(axis.1)),
            hfr: Bands::now(state).hfr,
        };
        Some((
            Self {
                state,
                file,
                bands,
                boxes,
            },
            note,
        ))
    }

    /// Brings the boxes to the video's frame at `now` ms, whose playhead is at
    /// `at_s` seconds in the recording.
    pub(crate) async fn step(&mut self, now: f64, at_s: f64) {
        let view = self.state.viewmode.channel_view().get_untracked();
        let Some(focus) = Focus::playing(&self.file, view, at_s) else {
            return;
        };
        for b in &mut self.boxes {
            b.step(self.state, &focus, self.bands, now).await;
        }
    }

    /// How many of the video's pixels change in every frame: the Garden's.
    pub(crate) fn moving_pixels(&self) -> f64 {
        let garden = |b: &&VideoBox| b.kind == PipBox::Garden;
        let boxes = self.boxes.iter().filter(garden);
        boxes.map(|b| b.rect.w * b.rect.h).sum()
    }

    /// What to tell the user about the boxes once the video is made.
    pub(crate) fn note(&self) -> Option<String> {
        let notes = self.boxes.iter().filter_map(|b| match &b.body {
            Body::Drawing(d) => d.note(),
            Body::Garden(g) => g.note(),
            _ => None,
        });
        let notes: Vec<_> = notes.collect();
        (!notes.is_empty()).then(|| notes.join(" "))
    }

    /// Draws the outline of the pulse in the pulse box on a spectrogram of
    /// `size` px that shows the times `times`. In 3D `floor` gives the
    /// surface's places.
    pub(crate) fn draw_pulse_mark(
        &self,
        ctx: &CanvasRenderingContext2d,
        (w, h): (f64, f64),
        times: (f64, f64),
        floor: Option<&crate::view_3d::Floor>,
    ) {
        let found = self.boxes.iter().find_map(|b| match &b.body {
            Body::Pulse(p) => p.marked.map(|m| (m, b.scale)),
            _ => None,
        });
        let (Some((m, scale)), (Some(lo), Some(hi))) = (found, self.bands.axis) else {
            return;
        };
        let Some((x, mark_w, top, bottom)) = pulse::mark_place(&m, times, (lo, hi), w, scale)
        else {
            return;
        };
        let pad = pulse::MARK_PAD * scale;
        let (y0, y1) = (top / 100.0 * h - pad, bottom / 100.0 * h + pad);
        ctx.save();
        ctx.begin_path();
        ctx.rect(0.0, 0.0, w, h);
        ctx.clip();
        ctx.set_line_width(scale);
        if let Some(floor) = floor {
            ctx.begin_path();
            for (x, y) in [(x, y0), (x + mark_w, y0), (x + mark_w, y1), (x, y1)] {
                let (x, y) = floor.project(x, y);
                ctx.line_to(x, y);
            }
            ctx.close_path();
            ctx.set_line_join("round");
            ctx.set_stroke_style_str("rgba(255, 255, 255, 0.85)");
            ctx.stroke();
        } else {
            // The dark line is round the light one.
            for (out, colour) in [
                (-0.5 * scale, "rgba(255, 255, 255, 0.75)"),
                (0.5 * scale, "rgba(0, 0, 0, 0.5)"),
            ] {
                ctx.set_stroke_style_str(colour);
                ctx.stroke_rect(x - out, y0 - out, mark_w + 2.0 * out, y1 - y0 + 2.0 * out);
            }
        }
        ctx.restore();
    }

    /// Draws the boxes on the video's picture.
    pub(crate) fn draw(&self, ctx: &CanvasRenderingContext2d) {
        for b in &self.boxes {
            let room = SHADOW * b.scale;
            let (x, y) = ((b.rect.left - room).round(), (b.rect.top - room).round());
            for canvas in [&b.back, &b.canvas] {
                let _ = ctx.draw_image_with_html_canvas_element(canvas, x, y);
            }
        }
    }
}

struct PulseBody {
    look: Look,
    search: Search,
    shot: Option<Arc<Shot>>,
    layers: Option<Inset>,
    marked: Option<Marked>,
}

struct SpectrumBody {
    shown: spectrum::Shown,
    chart: ChartHost,
    next_ms: f64,
}

struct FormantsBody {
    spoken: Option<Spoken>,
    settings: VoiceSettings,
    dots: FormantDots,
    /// The voice drawn last, and when it is.
    vowel: Option<(Vowel, f64)>,
    chart: ChartHost,
    next_ms: f64,
}

struct MapBody {
    readings: VideoReadings,
    facts: live_embedding::Facts,
    host: MapHost,
}

enum Body {
    Pulse(Box<PulseBody>),
    Spectrum(Box<SpectrumBody>),
    Formants(Box<FormantsBody>),
    Map(Box<MapBody>),
    Drawing(Box<ForVideo>),
    Garden(Box<Garden>),
}

/// A canvas with room for a box and its shadow. Its context is set to the
/// box's own px, from the box's top left corner.
fn box_canvas(rect: Rect, scale: f64) -> Option<(HtmlCanvasElement, CanvasRenderingContext2d)> {
    let canvas: HtmlCanvasElement = element("canvas")?;
    canvas.set_width((rect.w + 2.0 * SHADOW * scale).round() as u32);
    canvas.set_height((rect.h + 2.0 * SHADOW * scale).round() as u32);
    let ctx: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    let room = SHADOW * scale;
    ctx.set_transform(scale, 0.0, 0.0, scale, room, room).ok()?;
    Some((canvas, ctx))
}

/// A box's shadow, border and background.
fn draw_back(ctx: &CanvasRenderingContext2d, (w, h): (f64, f64), scale: f64) {
    ctx.save();
    ctx.set_shadow_color("rgba(0, 0, 0, 0.7)");
    // The canvas does not scale a shadow with the rest.
    ctx.set_shadow_blur(14.0 * scale);
    ctx.set_shadow_offset_y(2.0 * scale);
    ctx.set_fill_style_str("#4a4a4a");
    rounded(ctx, (0.0, 0.0, w, h), 6.0);
    ctx.fill();
    ctx.restore();
    fill_background(ctx, (w, h));
}

/// The box inside its border.
fn fill_background(ctx: &CanvasRenderingContext2d, (w, h): (f64, f64)) {
    ctx.set_fill_style_str("#101010");
    rounded(ctx, (1.0, 1.0, w - 2.0, h - 2.0), 5.0);
    ctx.fill();
}

/// One box.
struct VideoBox {
    kind: PipBox,
    /// Its place in the video, px.
    rect: Rect,
    /// Video px for one px of the box.
    scale: f64,
    /// The box's background, border and shadow. Drawn once: in Chromium a
    /// shadow drawn again with each new picture got darker every time, also
    /// on a canvas that had been cleared.
    back: HtmlCanvasElement,
    /// The box as drawn last, the same size as `back`.
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    /// The most lines of text the box has had. Kept, so the picture above the
    /// text does not change its height from one moment to the next.
    lines: usize,
    drawn: bool,
    body: Body,
}

impl VideoBox {
    fn new(
        state: AppState,
        file: &LoadedFile,
        kind: PipBox,
        rect: Rect,
        scale: f64,
        speed: f64,
        layers: &Option<Inset>,
    ) -> Option<Self> {
        let body = match kind {
            PipBox::Pulse => Body::Pulse(Box::new(PulseBody {
                look: untrack(|| Look::now(state)),
                search: Search::on(state),
                shot: None,
                layers: layers.clone(),
                marked: None,
            })),
            PipBox::Spectrum => Body::Spectrum(Box::new(SpectrumBody {
                shown: Default::default(),
                chart: ChartHost::new("spectrum")?,
                next_ms: 0.0,
            })),
            PipBox::Formants => Body::Formants(Box::new(FormantsBody {
                spoken: None,
                settings: state.voice.settings().get_untracked(),
                dots: untrack(|| FormantDots::on_screen(state)),
                vowel: None,
                chart: ChartHost::new("formants")?,
                next_ms: 0.0,
            })),
            PipBox::Map => Body::Map(Box::new(MapBody {
                readings: VideoReadings::new(state, file, speed),
                facts: Default::default(),
                host: MapHost::new()?,
            })),
            PipBox::Drawing => {
                let hears = Hears::at_speed(state, file.audio.sample_rate, speed);
                Body::Drawing(Box::new(ForVideo::new(state, hidden_element("")?, hears)))
            }
            PipBox::Garden | PipBox::Birds => return None,
        };
        Self::with(kind, rect, scale, body)
    }

    fn with(kind: PipBox, rect: Rect, scale: f64, body: Body) -> Option<Self> {
        let (back, back_ctx) = box_canvas(rect, scale)?;
        draw_back(&back_ctx, (rect.w / scale, rect.h / scale), scale);
        let (canvas, ctx) = box_canvas(rect, scale)?;
        Some(Self {
            kind,
            rect,
            scale,
            back,
            canvas,
            ctx,
            lines: 1,
            drawn: false,
            body,
        })
    }

    /// Width and height in the box's own px.
    fn size(&self) -> (f64, f64) {
        (self.rect.w / self.scale, self.rect.h / self.scale)
    }

    fn layout(&self) -> Layout {
        let typical = match &self.body {
            Body::Pulse(p) => p.look.typical_text(),
            _ => None,
        };
        Layout::new(self.kind, self.size(), self.lines, typical)
    }

    async fn step(&mut self, state: AppState, focus: &Focus, bands: Bands, now: f64) {
        let due = |next_ms: &mut f64| {
            // The frames' times are a hair to either side of a tick.
            let due = now + 1.0 >= *next_ms;
            if due {
                *next_ms = now + CHART_TICK_MS;
            }
            due
        };
        // The json of a new picture of a chart or the map.
        let new = match &mut self.body {
            Body::Pulse(p) => {
                let old = p.shot.clone();
                match p.search.step(state, focus, bands, now, old).await {
                    Found::Pulse(shot) => p.shot = Some(Arc::new(shot)),
                    Found::Nothing | Found::NotYet if self.drawn => return,
                    Found::Nothing | Found::NotYet => {}
                }
                None
            }
            Body::Spectrum(s) => {
                let made = match due(&mut s.next_ms) {
                    true => s.shown.step(state, focus, bands).await,
                    false => None,
                };
                made.map(|m| s.shown.chart(&m))
            }
            Body::Formants(f) => {
                let made = match due(&mut f.next_ms) {
                    true => {
                        let wanted = || !state.export.cancel().get_untracked();
                        let has = (f.spoken.as_ref()).is_some_and(|s| s.is_for(focus));
                        if !has && f.settings.formants_up_to_hz.is_some() {
                            f.spoken = Spoken::around(state, focus, true, &wanted).await;
                        }
                        let spoken = f.spoken.as_ref();
                        formants::measured_at(state, focus, f.settings, spoken, &wanted).await
                    }
                    false => None,
                };
                made.map(|made| {
                    let json = made.0.chart(f.settings);
                    f.vowel = Some(made);
                    json
                })
            }
            Body::Map(m) => {
                let made = m.readings.step(state, focus, now).await;
                made.map(|made| {
                    m.facts = made.facts;
                    made.json
                })
            }
            Body::Drawing(d) => {
                d.step(state, focus, now).await;
                None
            }
            Body::Garden(g) => {
                g.step(state, focus, now).await;
                None
            }
        };
        let always = matches!(
            self.body,
            Body::Pulse(_) | Body::Drawing(_) | Body::Garden(_)
        );
        if new.is_none() && self.drawn && !always {
            return;
        }
        self.redraw(state, new).await;
        self.drawn = true;
    }

    /// Draws the box. `new` is what the chart or the map shows from now on.
    async fn redraw(&mut self, state: AppState, new: Option<String>) {
        // Again when the text under the picture takes more room than before.
        for last in [false, false, true] {
            let made_for = self.layout();
            let picture = self.picture(state, &made_for, new.as_deref()).await;
            let l = self.layout();
            let lines = l.wrap(&self.ctx, self.text());
            if l.grows {
                self.lines = self.lines.max(lines.len());
            }
            let l = self.layout();
            if l.picture != made_for.picture && !last {
                continue;
            }
            self.frame(&l);
            if let Some(canvas) = picture {
                let (x, y, w, h) = l.picture;
                self.ctx.save();
                if self.kind == PipBox::Garden {
                    // Up to the box's border, which is round below.
                    let (w, h) = self.size();
                    rounded(&self.ctx, (1.0, 1.0, w - 2.0, h - 2.0), 5.0);
                    self.ctx.clip();
                }
                let _ = self
                    .ctx
                    .draw_image_with_html_canvas_element_and_dw_and_dh(&canvas, x, y, w, h);
                self.ctx.restore();
            }
            if let Body::Pulse(p) = &self.body {
                if p.shot.is_none() {
                    self.centred(&l, pulse::NONE_YET);
                }
            }
            self.write(&l, &lines);
            return;
        }
    }

    /// The box's picture at the size `l` gives it.
    async fn picture(
        &mut self,
        state: AppState,
        l: &Layout,
        new: Option<&str>,
    ) -> Option<HtmlCanvasElement> {
        let (_, _, w, h) = l.picture;
        let scale = self.scale;
        match &mut self.body {
            Body::Pulse(p) => {
                let shot = p.shot.as_ref()?;
                let canvas: HtmlCanvasElement = element("canvas")?;
                canvas.set_width((w * scale).round() as u32);
                canvas.set_height((h * scale).round() as u32);
                let ctx: CanvasRenderingContext2d =
                    canvas.get_context("2d").ok()??.dyn_into().ok()?;
                let _ = ctx.scale(scale, scale);
                let wanted = || !state.export.cancel().get_untracked();
                p.marked = None;
                if let Some(layout) = pulse::Layout::new((w, h), scale, shot, &p.look) {
                    let made = layout.wait(state, shot, &wanted).await?;
                    let layers = p.layers.as_ref();
                    p.marked = Some(layout.draw(&ctx, shot, &p.look, &made, layers).0);
                }
                Some(canvas)
            }
            Body::Spectrum(s) => s.chart.picture(new?, (w, h), scale).await,
            Body::Formants(f) => f.chart.picture(new?, (w, h), scale).await,
            Body::Map(m) => m.host.picture(state, new, (w, h), scale).await,
            Body::Drawing(d) => {
                set_size(d.element(), (w, h));
                d.picture(scale)
            }
            Body::Garden(g) => {
                set_size(g.element(), (w, h));
                g.picture(scale)
            }
        }
    }

    /// Muted text after the name: the time shown.
    fn detail(&self) -> String {
        match &self.body {
            Body::Pulse(p) => p.shot.as_ref().map_or(String::new(), |s| s.when()),
            Body::Spectrum(s) => s.shown.when(),
            Body::Formants(f) => f
                .vowel
                .as_ref()
                .map_or(String::new(), |(_, at)| format_time_display(*at, 2)),
            Body::Map(_) | Body::Drawing(_) | Body::Garden(_) => String::new(),
        }
    }

    /// The text under the picture.
    fn text(&self) -> Vec<Item> {
        match &self.body {
            Body::Pulse(_) | Body::Spectrum(_) | Body::Garden(_) => Vec::new(),
            Body::Map(m) => {
                let mut items = words(Some(&m.facts.text));
                if m.facts.grade == Grade::Low {
                    items.extend(words(Some("low")));
                }
                if m.facts.grade != Grade::Sure {
                    items.iter_mut().for_each(|i| i.colour = MUTED);
                }
                items
            }
            Body::Drawing(d) => d
                .facts()
                .map(|f| f.words())
                .unwrap_or_default()
                .into_iter()
                .map(|(icons, word)| Item {
                    icons,
                    ..Item::new(word)
                })
                .collect(),
            Body::Formants(f) if f.settings.formants_up_to_hz.is_none() => vec![Item {
                colour: MUTED,
                ..Item::new(formants::NO_FORMANTS)
            }],
            Body::Formants(f) => {
                let Some((v, _)) = &f.vowel else {
                    return Vec::new();
                };
                let facts = v.facts(f.dots);
                if facts.is_empty() {
                    return vec![Item {
                        colour: MUTED,
                        ..Item::new(v.why_none())
                    }];
                }
                facts
                    .into_iter()
                    .map(|(dot, text)| Item {
                        dot,
                        ..Item::new(text)
                    })
                    .collect()
            }
        }
    }

    /// The box without its picture: an empty background and the title bar.
    fn frame(&self, l: &Layout) {
        let ctx = &self.ctx;
        let (w, h) = self.size();
        fill_background(ctx, (w, h));

        ctx.set_text_align("left");
        ctx.set_text_baseline("middle");
        let mid = 1.0 + l.head / 2.0;
        ctx.set_font(&format!("600 {FONT_PX}px {FONT}"));
        ctx.set_fill_style_str("#ddd");
        let name = match name(self.kind).split_once(' ') {
            Some((first, _)) if self.kind == PipBox::Pulse && l.narrow => first,
            _ => name(self.kind),
        };
        let _ = ctx.fill_text(name, l.head_x, mid);
        let x = l.head_x + width(ctx, name) + l.head_gap;
        ctx.set_font(&format!("{FONT_PX}px {FONT}"));
        let detail = self.detail();
        if x + width(ctx, &detail) <= w - 6.0 {
            ctx.set_fill_style_str(MUTED);
            let _ = ctx.fill_text(&detail, x, mid);
        }
    }

    /// Muted text in the middle of the picture's place.
    fn centred(&self, l: &Layout, text: &str) {
        let (x, y, w, h) = l.picture;
        self.ctx.set_text_align("center");
        self.ctx.set_fill_style_str(MUTED);
        let _ = self.ctx.fill_text(text, x + w / 2.0, y + h / 2.0);
        self.ctx.set_text_align("left");
    }

    /// The lines under the picture, and the typical call's.
    fn write(&self, l: &Layout, lines: &[Vec<Item>]) {
        let ctx = &self.ctx;
        let mut y = l.text_y + l.line / 2.0;
        for line in lines.iter().take(l.most_lines) {
            let mut x = l.text_x;
            for (i, item) in line.iter().enumerate() {
                if i > 0 {
                    x += l.item_gap(ctx);
                }
                if let Some(dot) = item.dot {
                    ctx.set_fill_style_str(dot);
                    ctx.begin_path();
                    let _ = ctx.arc(x + 3.5, y, 3.5, 0.0, std::f64::consts::TAU);
                    ctx.fill();
                }
                for (i, icon) in item.icons.iter().enumerate() {
                    let x = x + i as f64 * sound_icons::WIDTH_PX;
                    let _ = icon.draw(ctx, x, y, item.colour);
                }
                ctx.set_fill_style_str(item.colour);
                let _ = ctx.fill_text(&item.text, x + item.mark_w(), y);
                x += item.width(ctx);
            }
            y += l.line;
        }
        if let Some(text) = l.typical.as_ref().filter(|_| lines.len() < l.most_lines) {
            ctx.set_fill_style_str(MUTED);
            let _ = ctx.fill_text_with_max_width(text, l.text_x, y + 1.0, l.text_w);
        }
    }
}

/// A piece of text that is not broken over two lines.
struct Item {
    /// The colour of a dot before it.
    dot: Option<&'static str>,
    /// The icons before it.
    icons: &'static [SoundIcon],
    text: String,
    colour: &'static str,
}

impl Item {
    fn new(text: impl Into<String>) -> Self {
        Self {
            dot: None,
            icons: &[],
            text: text.into(),
            colour: INK,
        }
    }

    /// Width of the dot or icons, with the space after them.
    fn mark_w(&self) -> f64 {
        let dot = self.dot.map_or(0.0, |_| 11.0);
        dot + self.icons.len() as f64 * sound_icons::WIDTH_PX
    }

    fn width(&self, ctx: &CanvasRenderingContext2d) -> f64 {
        self.mark_w() + width(ctx, &self.text)
    }
}

/// `text` word by word. A no-break space does not end a word.
fn words(text: Option<&str>) -> Vec<Item> {
    text.unwrap_or_default()
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(Item::new)
        .collect()
}

fn width(ctx: &CanvasRenderingContext2d, text: &str) -> f64 {
    ctx.measure_text(text).map_or(0.0, |m| m.width())
}

/// Where the parts of a box are, in its own px from its top left corner. As
/// `.pip-box` and the rules after it in style.css.
struct Layout {
    narrow: bool,
    head: f64,
    head_x: f64,
    head_gap: f64,
    /// Left, top, width and height.
    picture: (f64, f64, f64, f64),
    text_x: f64,
    text_y: f64,
    text_w: f64,
    line: f64,
    /// Lines there is room for, the typical call's included.
    most_lines: usize,
    /// The text's place grows with its lines.
    grows: bool,
    typical: Option<String>,
    /// The text is values side by side, not words.
    values: bool,
    /// There is room for the icons of the kinds of sound.
    icons: bool,
}

impl Layout {
    fn new(
        kind: PipBox,
        (w, h): (f64, f64),
        lines: usize,
        typical: Option<(String, String)>,
    ) -> Self {
        let compact = h < COMPACT_UNDER;
        // The rules for a box up to 235 px wide, which has a border.
        let narrow = w - 2.0 <= 235.0;
        let typical = typical
            .filter(|_| !(narrow && compact))
            .map(|(name, kind)| if narrow { name } else { name + &kind });
        let (head, head_x, head_gap) = if compact {
            (26.0, 7.0, 4.0)
        } else {
            (24.0, 9.0, 6.0)
        };
        let (pad_x, pad_bottom) = if compact { (5.0, 3.0) } else { (6.0, 5.0) };
        let line = if compact { 13.0 } else { FONT_PX * 1.35 };
        // The garden goes up to the border.
        let garden = kind == PipBox::Garden;
        let (pad_x, pad_bottom) = if garden {
            (0.0, 0.0)
        } else {
            (pad_x, pad_bottom)
        };
        // The pulse box has only the typical call's line.
        let no_text = matches!(kind, PipBox::Pulse | PipBox::Spectrum | PipBox::Garden);
        let lines = if no_text { 0 } else { lines };
        let fixed = compact && !no_text;
        let (text_h, above) = if fixed {
            (26.0, 1.0)
        } else if lines == 0 && typical.is_none() {
            (0.0, 0.0)
        } else {
            let rows = lines as f64 * line + typical.as_ref().map_or(0.0, |_| line + 1.0);
            let above = if compact { 1.0 } else { 2.0 };
            (rows + above, above)
        };
        let indent = if compact { 0.0 } else { 2.0 };
        let right = if compact { 0.0 } else { 10.0 };
        let left = 1.0 + pad_x;
        let inside = w - 2.0 * left;
        let bottom = h - 1.0 - pad_bottom - text_h;
        Self {
            narrow,
            head,
            head_x,
            head_gap,
            picture: (left, 1.0 + head, inside, (bottom - 1.0 - head).max(0.0)),
            text_x: left + indent,
            text_y: bottom + above,
            text_w: inside - indent - right,
            line,
            most_lines: if fixed {
                2
            } else {
                lines + usize::from(typical.is_some())
            },
            grows: !fixed,
            typical,
            values: kind == PipBox::Formants,
            icons: w - 2.0 > 180.0,
        }
    }

    fn item_gap(&self, ctx: &CanvasRenderingContext2d) -> f64 {
        if self.values {
            12.0
        } else {
            width(ctx, " ")
        }
    }

    /// `items` in lines as wide as the box's text.
    fn wrap(&self, ctx: &CanvasRenderingContext2d, items: Vec<Item>) -> Vec<Vec<Item>> {
        ctx.set_font(&format!("{FONT_PX}px {FONT}"));
        let gap = self.item_gap(ctx);
        let mut lines: Vec<Vec<Item>> = Vec::new();
        let mut used = 0.0;
        for mut item in items {
            if !self.icons {
                item.icons = &[];
            }
            let w = item.width(ctx);
            match lines.last_mut() {
                Some(line) if used + gap + w <= self.text_w => {
                    line.push(item);
                    used += gap + w;
                }
                _ => {
                    lines.push(vec![item]);
                    used = w;
                }
            }
        }
        lines
    }
}

fn rounded(ctx: &CanvasRenderingContext2d, (x, y, w, h): (f64, f64, f64, f64), r: f64) {
    ctx.begin_path();
    ctx.move_to(x + r, y);
    let _ = ctx.arc_to(x + w, y, x + w, y + h, r);
    let _ = ctx.arc_to(x + w, y + h, x, y + h, r);
    let _ = ctx.arc_to(x, y + h, x, y, r);
    let _ = ctx.arc_to(x, y, x + w, y, r);
    ctx.close_path();
}

fn element<T: JsCast>(tag: &str) -> Option<T> {
    web_sys::window()?
        .document()?
        .create_element(tag)
        .ok()?
        .dyn_into()
        .ok()
}

/// An element in the page and out of sight. A chart takes its size from the
/// element it is in.
fn hidden_element(class: &str) -> Option<HtmlElement> {
    let el: HtmlElement = element("div")?;
    el.set_class_name(class);
    let _ = el.set_attribute("aria-hidden", "true");
    let _ = el.set_attribute("data-pip-video", "");
    let _ = el.set_attribute(
        "style",
        "position:fixed;left:-10000px;top:0;pointer-events:none",
    );
    web_sys::window()?
        .document()?
        .body()?
        .append_child(&el)
        .ok()?;
    Some(el)
}

fn set_size(el: &HtmlElement, (w, h): (f64, f64)) {
    let style = el.style();
    let _ = style.set_property("width", &format!("{w}px"));
    let _ = style.set_property("height", &format!("{h}px"));
}

/// Calls a function of the page's scripts that may give a promise, and waits
/// for it.
async fn call_and_wait(object: &str, function: &str, args: &[&JsValue]) -> Option<JsValue> {
    let given = call_js(object, function, args)?;
    match given.dyn_into::<js_sys::Promise>() {
        Ok(promise) => JsFuture::from(promise).await.ok(),
        Err(value) => Some(value),
    }
}

/// A chart of `js/pip-charts.js` out of sight.
struct ChartHost {
    el: HtmlElement,
    /// Its function there.
    function: &'static str,
}

impl ChartHost {
    fn new(function: &'static str) -> Option<Self> {
        Some(Self {
            el: hidden_element("")?,
            function,
        })
    }

    async fn picture(&self, json: &str, size: (f64, f64), scale: f64) -> Option<HtmlCanvasElement> {
        const CHARTS: &str = "oversamplePipCharts";
        set_size(&self.el, size);
        call_and_wait(CHARTS, self.function, &[&self.el, &json.into()]).await?;
        call_js(CHARTS, "picture", &[&self.el, &scale.into()])?
            .dyn_into()
            .ok()
    }
}

impl Drop for ChartHost {
    fn drop(&mut self) {
        call_js("oversamplePipCharts", "dispose", &[&self.el]);
        self.el.remove();
    }
}

/// The map of `live-embedding.js` out of sight.
struct MapHost {
    outer: HtmlElement,
    el: HtmlElement,
    /// It has its species and the part of the map that is shown on screen.
    ready: bool,
}

impl MapHost {
    fn new() -> Option<Self> {
        // The classes that give the map its size.
        let outer = hidden_element("pip-map")?;
        let el: HtmlElement = element("div")?;
        el.set_class_name("pip-map-host");
        outer.append_child(&el).ok()?;
        Some(Self {
            outer,
            el,
            ready: false,
        })
    }

    async fn picture(
        &mut self,
        state: AppState,
        json: Option<&str>,
        size: (f64, f64),
        scale: f64,
    ) -> Option<HtmlCanvasElement> {
        set_size(&self.outer, size);
        let (species, places) = if self.ready {
            (JsValue::NULL, JsValue::NULL)
        } else {
            live_embedding::species_for_video()?
        };
        let none;
        let json = match json {
            Some(json) => json,
            None => {
                none = live_embedding::no_reading_for_video(state);
                &none
            }
        };
        let promise = live_embedding::call("update", &[&self.el, &json.into(), &species, &places])?;
        JsFuture::from(promise.dyn_into::<js_sys::Promise>().ok()?)
            .await
            .ok()?;
        if !self.ready {
            live_embedding::copy_map_view(&self.el);
            self.ready = true;
        }
        live_embedding::call("picture", &[&self.el, &scale.into()])?
            .dyn_into()
            .ok()
    }
}

impl Drop for MapHost {
    fn drop(&mut self) {
        live_embedding::call("dispose", &[&self.el]);
        self.outer.remove();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: (f64, f64) = (1280.0, 720.0);

    fn right(r: &Rect) -> f64 {
        r.left + r.w
    }

    #[test]
    fn boxes_keep_their_corners_and_share_of_the_view() {
        let view = (1343.0, 776.0);
        let (rects, scale) = places_in(&PipPlaces::default(), &PipBox::ALL, Some(view), VIDEO);
        assert_eq!(scale, 1.0);
        // Pulse, power spectrum, formants, map.
        assert_eq!((right(&rects[0]), rects[0].top), (1272.0, 8.0));
        assert_eq!(right(&rects[1]), 1272.0);
        assert_eq!(rects[1].top + rects[1].h, 690.0);
        assert_eq!((rects[3].left, rects[3].top), (58.0, 8.0));
        let on_screen = PipPlaces::default().get(PipBox::Pulse).rect(view);
        let share = on_screen.w / (view.0 + 57.0);
        assert!((rects[0].w / 1280.0 - share).abs() < 1e-9);
    }

    #[test]
    fn text_is_as_large_in_a_larger_video() {
        let view = (1343.0, 776.0);
        let (small, a) = places_in(&PipPlaces::default(), &PipBox::ALL, Some(view), VIDEO);
        let (large, b) = places_in(
            &PipPlaces::default(),
            &PipBox::ALL,
            Some(view),
            (1920.0, 1080.0),
        );
        assert_eq!((a, b), (1.0, 1.5));
        assert!((large[0].w / small[0].w - 1.5).abs() < 1e-9);
    }

    #[test]
    fn boxes_of_a_phone_s_strip_get_the_default_places() {
        let (rects, _) = places_in(&PipPlaces::default(), &PipBox::ALL, None, VIDEO);
        assert_eq!((right(&rects[0]), rects[0].top), (1272.0, 8.0));
        assert_eq!((rects[2].left, rects[2].top + rects[2].h), (58.0, 690.0));
    }

    #[test]
    fn boxes_stay_inside_a_small_video() {
        for view in [Some((1343.0, 776.0)), Some((300.0, 200.0)), None] {
            let (rects, _) = places_in(&PipPlaces::default(), &PipBox::ALL, view, (360.0, 400.0));
            for r in rects {
                assert!(r.left >= 0.0 && right(&r) <= 360.0, "{r:?}");
                assert!(r.top >= 0.0 && r.top + r.h <= 400.0, "{r:?}");
                assert!(r.w >= MIN_W && r.h >= MIN_H, "{r:?}");
            }
        }
    }

    #[test]
    fn the_text_is_under_the_picture_and_inside_the_box() {
        for (w, h) in [(306.0, 198.0), (200.0, 130.0), (240.0, 160.0)] {
            for kind in PipBox::ALL {
                let typical = (kind == PipBox::Pulse).then(|| ("a".into(), "b".into()));
                let l = Layout::new(kind, (w, h), 1, typical);
                let (_, y, _, picture_h) = l.picture;
                assert!(picture_h > 40.0, "{kind:?} {w}x{h}: {picture_h}");
                assert!(y + picture_h <= l.text_y);
                let end = l.text_y + l.most_lines as f64 * l.line;
                assert!(end <= h, "{kind:?} {w}x{h}: {end}");
            }
        }
    }
}
