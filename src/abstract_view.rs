//! The Abstract view: a kind of spectrogram drawn from what the first layers of
//! BirdNET+ V3.0 make of the sound. Lines that rise, fall or stay level, clicks,
//! and textures for harmonics, pulses and noise, on the main view's own time and
//! frequency axes. The Strokes style of the Line drawing box has the same
//! strokes and textures, drawn by the same script (`js/line-strokes.js`).
//!
//! The `Spectrogram` component draws it over a grey spectrogram, which shows
//! where the model has not read the sound yet and above what it hears, and
//! under everything else (selections, annotations, the playhead).
//! `components::abstract_view` runs the model and makes the pictures with a
//! [`Maker`]. An MP4 export has pictures of its own ([`ForVideo`]).
//!
//! A picture is a tile of [`TILE_PX`] px at whole px of the recording at this
//! zoom, so that tiles meet without a line between them. It is drawn in spans
//! of at most [`SPAN_S`], each as soon as all of its moments are read, and
//! again when a better reading of one of them comes.
//!
//! The model hears up to 15 kHz. For higher sound it gets the recording [`SLOWED`]
//! times slower ([`Focus::slowed`]), and hears up to 150 kHz of it. The
//! script and the readings then have the slowed sound's times and
//! frequencies, and only this file knows the recording's.

use crate::classifier::moments;
use crate::line_feed::{Feed, SPARE_S};
use crate::pip::focus::{Focus, SoundId, SoundKey};
use crate::pip::{LinePart, LinePartsOff};
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use crate::timeline::TimelineView;
use crate::web_util::call_js;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

mod video;
pub use video::ForVideo;

pub const TILE_PX: u32 = 256;
/// The longest part drawn at once, s: the script keeps 16 s of sound and uses
/// the 6 s before a part for its levels.
const SPAN_S: f64 = 2.5;
/// Further out than this, in px for each second that the model hears, a stroke
/// is much less than a pixel long and the view would need many minutes of
/// readings.
const LEAST_PX_PER_S: f64 = 4.0;
/// The highest frequency the model hears, Hz (`HIGH` in js/line-sound.js).
const HEARD_HZ: f64 = 15_000.0;
/// How many times slower the model gets a sound to hear more of it.
const SLOWED: u32 = 10;
/// The script needs this much of the sound after a part, s.
const AFTER_S: f64 = 0.35;
/// The most px of all pictures together: 64 MB.
const MOST_PX: usize = 16_000_000;
/// After a change of zoom the old pictures are shown stretched for this long
/// before new ones are made, ms, so that none is made for a zoom in between.
const SETTLE_MS: f64 = 120.0;
/// How many earlier zooms, ranges or settings are drawn under pictures that are
/// not all made yet.
const OLD_SETS: usize = 4;
/// How dark the grey spectrogram is made.
const DIMMED: &str = "rgba(16, 16, 16, 0.62)";
/// The same for live sound, whose spectrogram is brighter.
const DIMMED_LIVE: &str = "rgba(16, 16, 16, 0.8)";

/// Which frequencies of a recording the model gets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hears {
    /// `High` when more than half of the frequencies in view are above
    /// [`HEARD_HZ`], else `Low`. Not by the sample rate: birds are often
    /// recorded at 96 kHz and more.
    #[default]
    Auto,
    /// Up to 15 kHz: the sound as it is.
    Low,
    /// Up to 150 kHz: the sound played 10 times slower.
    High,
}

impl Hears {
    pub const ALL: [Hears; 3] = [Self::Auto, Self::Low, Self::High];

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Low => "low",
            Self::High => "high",
        }
    }

    pub fn from_key(s: &str) -> Self {
        (Self::ALL.into_iter().find(|h| h.key() == s)).unwrap_or_default()
    }

    /// The highest frequency drawn, with `lo` to `hi` Hz in view.
    pub fn limit(self, lo: f64, hi: f64) -> &'static str {
        match self.slow(lo, hi) {
            1 => "15\u{a0}kHz",
            _ => "150\u{a0}kHz",
        }
    }

    fn slow(self, lo: f64, hi: f64) -> u32 {
        match self {
            Self::Low => 1,
            Self::High => SLOWED,
            Self::Auto if hi - HEARD_HZ > HEARD_HZ - lo => SLOWED,
            Self::Auto => 1,
        }
    }
}

/// The parts of the picture with a switch in the View menu.
pub const PARTS: [LinePart; 5] = [
    LinePart::Rising,
    LinePart::Falling,
    LinePart::Level,
    LinePart::Click,
    LinePart::Textures,
];

/// Where a sound is drawn: a part of the canvas, with times and frequencies of
/// the recording.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// x of the sound's start, px. It is left of the canvas when the view starts
    /// later.
    pub start_x: f64,
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub height: f64,
    pub px_per_s: f64,
    pub min_freq: f64,
    pub max_freq: f64,
}

/// A sound in view.
#[derive(Clone)]
struct Clip {
    /// As the model gets it.
    focus: Focus,
    place: Place,
    off: LinePartsOff,
}

/// What a picture depends on, besides the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    px_per_s: f64,
    height: u32,
    min_freq: f64,
    max_freq: f64,
    off: LinePartsOff,
}

struct Tile {
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    /// For each span, what its picture was made from.
    spans: Vec<Option<u64>>,
}

/// The pictures of a sound with one look, by their number from its start.
struct Set {
    sound: SoundId,
    look: Look,
    tiles: HashMap<u32, Tile>,
}

#[derive(Default)]
struct View {
    clips: Vec<Clip>,
    /// Those used last are at the end.
    sets: Vec<Set>,
    /// When the look last changed, ms.
    changed_at: f64,
    /// The microphone's sound last shown. Its picture stays while the recording
    /// is saved.
    live: Option<Focus>,
}

thread_local! {
    static VIEW: RefCell<View> = RefCell::default();
    static MAKERS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl Clip {
    fn new(state: AppState, focus: Focus, place: Place) -> Self {
        let hears = state.viewmode.abstract_hears().get_untracked();
        Self {
            focus: focus.slowed(hears.slow(place.min_freq, place.max_freq)),
            place,
            off: state.viewmode.abstract_off().get_untracked(),
        }
    }

    fn slow(&self) -> f64 {
        f64::from(self.focus.slow)
    }

    /// px for each second that the model hears.
    fn px_per_s(&self) -> f64 {
        self.place.px_per_s / self.slow()
    }

    fn is_too_far_out(&self) -> bool {
        self.px_per_s() < LEAST_PX_PER_S
    }

    fn look(&self) -> Look {
        Look {
            px_per_s: self.place.px_per_s,
            height: self.place.height.round() as u32,
            min_freq: self.place.min_freq,
            max_freq: self.place.max_freq,
            off: self.off,
        }
    }

    /// The end of the sound that can be drawn now, in the model's seconds.
    fn end_s(&self) -> f64 {
        let end = self.focus.end as f64 / f64::from(self.focus.key.rate);
        match self.focus.key.file {
            Some(_) => end,
            // In steps, so that the newest picture is not made in every frame.
            None => ((end - AFTER_S) * 6.0).floor() / 6.0,
        }
    }

    /// The moments that the picture in view needs, without those that have no
    /// reading yet or never get one. None in an entry that has no sound: it waits for Monitor or Record.
    fn moments(&self) -> Option<(u32, u32)> {
        if self.focus.end == 0 {
            return None;
        }
        // Whole spans: a span is drawn once all of it is read, also the part of
        // it outside the view.
        let span_px = f64::from(TILE_PX) / self.spans() as f64;
        let at = |spans: f64| spans * span_px / self.px_per_s();
        let last = moments::last_moment(&self.focus);
        let from = at(((self.place.left - self.place.start_x) / span_px).floor()).max(0.0);
        let to = at(((self.place.right - self.place.start_x) / span_px).ceil()) - 1e-6;
        let (from, to) = (moments::moment_at(from), moments::moment_at(to).min(last));
        (from <= to).then_some((from, to))
    }

    /// The tiles in view, and one on each side.
    fn tiles(&self) -> std::ops::RangeInclusive<u32> {
        let end = self.end_s() * self.px_per_s() / f64::from(TILE_PX);
        let at = |x: f64| (x - self.place.start_x) / f64::from(TILE_PX);
        let first = (at(self.place.left) - 1.0).max(0.0) as u32;
        let last = (at(self.place.right) + 1.0).min(end).max(0.0) as u32;
        first..=last
    }

    /// How many spans a tile has.
    fn spans(&self) -> usize {
        let tile_s = f64::from(TILE_PX) / self.px_per_s();
        ((tile_s / SPAN_S).ceil() as usize).next_power_of_two()
    }

    /// What the picture of the model's seconds `from` to `to` is made from now.
    fn readings(&self, from: f64, to: f64) -> Option<u64> {
        let last = moments::last_moment(&self.focus);
        let at = |s: f64| moments::moment_at(s).min(last);
        let shown = at(from)..=at(to - 1e-6);
        let around = at(from - 1.0 / 3.0)..=at(to + 1.0 / 3.0);
        moments::readings_id(self.focus.key, shown, around)
    }
}

/// A part of a picture to be drawn.
struct Job {
    clip: Clip,
    tile: u32,
    span: usize,
    /// In the model's seconds, and the px in the tile.
    from: f64,
    to: f64,
    x: f64,
    wide: f64,
    readings: u64,
}

/// Forget what was in view. The `Spectrogram` component's drawing starts with it.
pub fn begin() {
    VIEW.with_borrow_mut(|v| v.clips.clear());
}

/// Draws the open recording, with `scroll` seconds of it left of the canvas.
pub fn draw_file(
    state: AppState,
    ctx: &CanvasRenderingContext2d,
    file: Option<&LoadedFile>,
    place: Place,
) {
    let view = state.viewmode.channel_view().get_untracked();
    if let Some(focus) = file.and_then(|f| Focus::playing(f, view, 0.0)) {
        draw(state, ctx, focus, place);
    }
}

/// Draws the microphone's sound.
pub fn draw_live(state: AppState, ctx: &CanvasRenderingContext2d, place: Place) {
    let live = state.sound_in_untracked().then(|| Focus::live(state));
    let focus = VIEW.with_borrow_mut(|v| {
        if let Some(Some(now)) = live {
            v.live = Some(now);
        }
        v.live.clone()
    });
    if let Some(focus) = focus {
        draw(state, ctx, focus, place);
    }
}

/// Draws the clips of a timeline. `place` is of the whole canvas, with the
/// timeline's start.
pub fn draw_timeline(
    state: AppState,
    ctx: &CanvasRenderingContext2d,
    timeline: &TimelineView,
    files: &[LoadedFile],
    place: Place,
) {
    let frame = crate::components::spectrogram_timeline::TimelineFrame {
        display_w: place.right,
        display_h: place.height,
        scroll: -place.start_x / place.px_per_s,
        px_per_sec: place.px_per_s,
        row_count: timeline.row_count,
    };
    let to_s = frame.scroll + place.right / place.px_per_s;
    for clip in timeline.segments_in_range(frame.scroll, to_s) {
        let rect = frame.clip_rect(clip.timeline_offset_secs, clip.duration_secs, clip.row);
        if let Some(rect) = rect {
            let of_clip = Place {
                start_x: rect.start_x,
                left: rect.left,
                right: rect.right,
                top: rect.row_top,
                height: rect.row_h,
                ..place
            };
            draw_file(state, ctx, files.get(clip.file_index), of_clip);
        }
    }
}

fn draw(state: AppState, ctx: &CanvasRenderingContext2d, focus: Focus, place: Place) {
    let clip = Clip::new(state, focus, place);
    VIEW.with_borrow_mut(|v| {
        v.show(&clip);
        v.draw(ctx, &clip);
        v.clips.push(clip);
    });
}

/// Darkens the grey spectrogram in `clip`'s place, and calls `then` to draw over
/// it.
fn darken(ctx: &CanvasRenderingContext2d, clip: &Clip, then: impl FnOnce()) {
    let place = &clip.place;
    ctx.save();
    ctx.begin_path();
    ctx.rect(
        place.left,
        place.top,
        place.right - place.left,
        place.height,
    );
    ctx.clip();
    ctx.set_fill_style_str(match clip.focus.key.file {
        Some(_) => DIMMED,
        None => DIMMED_LIVE,
    });
    ctx.fill_rect(
        place.left,
        place.top,
        place.right - place.left,
        place.height,
    );
    then();
    ctx.restore();
}

impl View {
    /// Makes the set of `clip`'s pictures the one used last.
    fn show(&mut self, clip: &Clip) {
        if clip.is_too_far_out() {
            return;
        }
        let (sound, look) = (clip.focus.sound(), clip.look());
        let own = |s: &Set| s.sound == sound && s.look == look;
        match self.sets.iter().position(own) {
            Some(i) => {
                let set = self.sets.remove(i);
                self.sets.push(set);
            }
            None => {
                self.changed_at = crate::canvas::tile_work::now_ms();
                self.sets.push(Set {
                    sound,
                    look,
                    tiles: HashMap::new(),
                });
            }
        }
    }

    /// Draws `clip`, whose set was used last ([`View::show`]).
    fn draw(&self, ctx: &CanvasRenderingContext2d, clip: &Clip) {
        darken(ctx, clip, || {
            if !clip.is_too_far_out() {
                self.draw_pictures(ctx, clip);
            }
        });
    }

    fn draw_pictures(&self, ctx: &CanvasRenderingContext2d, clip: &Clip) {
        let sound = clip.focus.sound();
        let place = &clip.place;
        let whole = |t: &Tile| t.spans.iter().all(Option::is_some);
        let set = self.sets.last();
        let all = set.is_some_and(|s| clip.tiles().all(|n| s.tiles.get(&n).is_some_and(whole)));
        // Until the new pictures are made the last ones that there are, stretched.
        // Several, because live sound older than the buffer gets no new ones.
        let mut old: Vec<&Set> = Vec::new();
        if !all {
            let others = self.sets.iter().rev().skip(1);
            old.extend(
                others
                    .filter(|s| s.sound == sound && !s.tiles.is_empty())
                    .take(OLD_SETS),
            );
        }
        let y_of = |f: f64| place.height * (place.max_freq - f) / (place.max_freq - place.min_freq);
        for set in old.into_iter().rev().chain(set) {
            let px = f64::from(TILE_PX) * place.px_per_s / set.look.px_per_s;
            let (y0, y1) = (y_of(set.look.max_freq), y_of(set.look.min_freq));
            let x0 = place.start_x.round();
            for (n, tile) in &set.tiles {
                let x = x0 + f64::from(*n) * px;
                if x < place.right && x + px > place.left {
                    let (y, high) = (place.top + y0, y1 - y0);
                    let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(
                        &tile.canvas,
                        x,
                        y,
                        px,
                        high,
                    );
                }
            }
        }
    }

    /// The next part to draw: first those that have no picture, from the play
    /// position or the left on, then with `again` those with an older one.
    fn next(&self, playhead_s: Option<f64>, again: bool) -> Option<Job> {
        let mut older = None;
        for clip in self.clips.iter().filter(|c| !c.is_too_far_out()) {
            let (sound, look) = (clip.focus.sound(), clip.look());
            let own = |s: &&Set| s.sound == sound && s.look == look;
            let set = self.sets.iter().find(own)?;
            let tiles = clip.tiles();
            let tile_s = f64::from(TILE_PX) / clip.px_per_s();
            let start = playhead_s.map_or(0.0, |s| s * clip.slow() / tile_s) as u32;
            let start = if tiles.contains(&start) {
                start
            } else {
                *tiles.start()
            };
            let count = clip.spans();
            let first_s = readable_from(&clip.focus);
            for n in (start..=*tiles.end()).chain(*tiles.start()..start) {
                let tile = set.tiles.get(&n);
                for span in 0..count {
                    let part = tile_s / count as f64;
                    let from = f64::from(n) * tile_s + span as f64 * part;
                    let to = (from + part).min(clip.end_s());
                    if to - from < 1e-4 {
                        break;
                    }
                    if from < first_s {
                        continue;
                    }
                    let Some(readings) = clip.readings(from, to) else {
                        continue;
                    };
                    // The newest part of live sound gets longer.
                    let readings = readings ^ (to * 1000.0) as u64;
                    let drawn = tile.and_then(|t| t.spans[span]);
                    let done = drawn == Some(readings) || !again || older.is_some();
                    if drawn.is_some() && done {
                        continue;
                    }
                    let px = f64::from(TILE_PX) / count as f64;
                    let job = Job {
                        clip: clip.clone(),
                        tile: n,
                        span,
                        from,
                        to,
                        x: span as f64 * px,
                        wide: px * (to - from) / part,
                        readings,
                    };
                    if drawn.is_none() {
                        return Some(job);
                    }
                    older = Some(job);
                }
            }
        }
        older
    }

    /// Drops the pictures that were used longest ago, and of the sets in view
    /// those far from it.
    fn trim(&mut self) {
        let px = |s: &Set| s.tiles.len() * (TILE_PX * s.look.height) as usize;
        let mut all: usize = self.sets.iter().map(px).sum();
        while all > MOST_PX && self.sets.len() > self.clips.len().max(1) {
            all -= px(&self.sets.remove(0));
        }
        if all > MOST_PX {
            for clip in &self.clips {
                let (sound, look, near) = (clip.focus.sound(), clip.look(), clip.tiles());
                let own = |s: &&mut Set| s.sound == sound && s.look == look;
                if let Some(set) = self.sets.iter_mut().find(own) {
                    set.tiles.retain(|n, _| near.contains(n));
                }
            }
        }
        // Zooming leaves empty ones.
        let last = self.sets.len().saturating_sub(self.clips.len().max(1));
        let mut i = 0;
        self.sets.retain(|s| {
            i += 1;
            i > last || !s.tiles.is_empty()
        });
    }
}

/// Draws parts of pictures, with the sound as the script has it.
struct Painter {
    feed: Feed,
    el: JsValue,
}

/// Makes the pictures of the view on screen.
pub struct Maker {
    painter: Painter,
    /// Goes up with each new one.
    number: u32,
}

/// What [`Maker::make`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Made {
    /// There is nothing to do, or the sound can't be read now.
    Nothing,
    /// A slice of the measuring that the next picture needs.
    Slice,
    Picture,
}

impl Maker {
    pub fn new() -> Self {
        Self {
            painter: Painter::new(),
            number: MAKERS.with(|m| {
                m.set(m.get() + 1);
                m.get()
            }),
        }
    }

    /// Does a slice of the work for the next part of a picture that is missing or
    /// has a newer reading.
    pub async fn make(&mut self, state: AppState) -> Made {
        let playhead = playhead_s(state);
        let now = crate::canvas::tile_work::now_ms();
        let job = VIEW.with_borrow(|v| {
            let settled = now - v.changed_at > SETTLE_MS || v.sets.len() <= v.clips.len();
            settled.then(|| v.next(playhead, true)).flatten()
        });
        let Some(job) = job else {
            return Made::Nothing;
        };
        if !self.painter.has_sound(state, &job).await {
            return Made::Nothing;
        }
        VIEW.with_borrow_mut(|v| self.painter.draw(v, &job))
            .unwrap_or(Made::Nothing)
    }
}

impl Painter {
    fn new() -> Self {
        Self {
            feed: Feed::default(),
            el: js_sys::Object::new().into(),
        }
    }

    /// Gives the script the sound and the readings for `job`. False when the
    /// sound can't be read now.
    async fn has_sound(&mut self, state: AppState, job: &Job) -> bool {
        let focus = &job.clip.focus;
        let end_s = job.to + AFTER_S - 0.05;
        while self.feed.send_sound(state, focus, end_s, &self.el).await {}
        let there = self.feed.has_sound(focus, end_s);
        if there {
            let read = |m| moments::details(focus.key, m);
            let layers = |m, sent| moments::layers(focus.key, m, sent);
            self.feed.send_readings(end_s, &self.el, read, layers);
        }
        there
    }

    /// Does a slice of the work for `job`.
    fn draw(&self, view: &mut View, job: &Job) -> Option<Made> {
        let look = job.clip.look();
        let sound = job.clip.focus.sound();
        // The view may have moved on while the sound was read.
        let set = (view.sets.iter_mut()).find(|s| s.sound == sound && s.look == look)?;
        if !set.tiles.contains_key(&job.tile) {
            set.tiles
                .insert(job.tile, Tile::new(look.height, job.clip.spans())?);
        }
        let tile = set.tiles.get_mut(&job.tile)?;
        let slow = job.clip.slow();
        let place = js_sys::Object::new();
        for (name, value) in [
            ("x", job.x),
            ("wide", job.wide),
            ("high", f64::from(look.height)),
            ("lo", look.min_freq / slow),
            ("hi", look.max_freq / slow),
            ("z", line_size(job.clip.px_per_s(), f64::from(look.height))),
        ] {
            let _ = js_sys::Reflect::set(&place, &name.into(), &value.into());
        }
        let drawn = call_js(
            "oversampleLineDrawing",
            "abstract",
            &[
                &self.el,
                &tile.ctx,
                &job.from.into(),
                &job.to.into(),
                &place,
                &look.off.text().into(),
            ],
        )?;
        if !drawn.is_truthy() {
            return Some(Made::Slice);
        }
        tile.spans[job.span] = Some(job.readings);
        view.trim();
        Some(Made::Picture)
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        call_js("oversampleLineDrawing", "dispose", &[&self.el]);
    }
}

impl Drop for Maker {
    fn drop(&mut self) {
        // When another recording is opened the next view is there already.
        if MAKERS.with(std::cell::Cell::get) == self.number {
            VIEW.with_borrow_mut(|v| *v = View::default());
            moments::in_view(Vec::new());
        }
    }
}

impl Tile {
    fn new(height: u32, spans: usize) -> Option<Self> {
        let canvas: HtmlCanvasElement = web_sys::window()?
            .document()?
            .create_element("canvas")
            .ok()?
            .dyn_into()
            .ok()?;
        canvas.set_width(TILE_PX);
        canvas.set_height(height.max(1));
        let ctx = canvas.get_context("2d").ok()??.dyn_into().ok()?;
        Some(Self {
            canvas,
            ctx,
            spans: vec![None; spans],
        })
    }
}

/// The first second of the sound, as the model gets it, that a picture can start
/// at. The live buffer drops its oldest sound, and a new [`Feed`] starts a little
/// after it.
fn readable_from(focus: &Focus) -> f64 {
    match focus.first() {
        0 => 0.0,
        first => first as f64 / f64::from(focus.key.rate) + SPARE_S,
    }
}

/// The size of the lines: thinner in a low view, and when a stroke is short.
fn line_size(px_per_s: f64, height: f64) -> f64 {
    (px_per_s / 90.0).min(height / 420.0).clamp(0.3, 1.3)
}

/// Where the open recording plays. `None` in a timeline, whose times are not those
/// of its recordings.
fn playhead_s(state: AppState) -> Option<f64> {
    let playing = state.playback.is_playing().get_untracked();
    (playing && state.timeline.active().with_untracked(Option::is_none))
        .then(|| state.playback.playhead_time().get_untracked())
}

/// What the view says about itself, over the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Note {
    #[default]
    Nothing,
    /// A stroke would be too small to see.
    ZoomIn,
    /// This much of the sound in view is read, percent.
    Read(u8),
}

/// What the model has to read next for what is in view, and what to say
/// meanwhile.
pub fn wanted(state: AppState) -> (Option<(Focus, u32)>, Note) {
    VIEW.with_borrow(|v| {
        if !v.clips.is_empty() && v.clips.iter().all(Clip::is_too_far_out) {
            return (None, Note::ZoomIn);
        }
        moments::in_view(v.clips.iter().map(|c| c.focus.key).collect());
        let playhead = playhead_s(state);
        let (mut next, mut read, mut all) = (None, 0, 0);
        for clip in v.clips.iter().filter(|c| !c.is_too_far_out()) {
            let Some((from, to)) = clip.moments() else {
                continue;
            };
            // Read once it is saved.
            if crate::line_feed::is_partial(state, &clip.focus) {
                continue;
            }
            let key: SoundKey = clip.focus.key;
            all += to - from + 1;
            read += (from..=to).filter(|m| moments::is_read(key, *m)).count() as u32;
            if next.is_some() || (key.file.is_none() && !state.sound_in_untracked()) {
                continue;
            }
            // While a recording plays the view scrolls on: half a view more.
            let ahead = playhead.map_or(0, |_| (to - from) / 2);
            let to = (to + ahead).min(moments::last_moment(&clip.focus));
            let start = playhead
                .map(|s| moments::moment_at(s * clip.slow()))
                .filter(|m| (from..=to).contains(m))
                .unwrap_or(from);
            let window = moments::wanted_between(&clip.focus, start, from, to);
            next = window.map(|w| (clip.focus.clone(), w));
        }
        let live = v.clips.iter().any(|c| c.focus.key.file.is_none());
        let note = match (read * 100).checked_div(all) {
            Some(percent) if read < all && !live => Note::Read(percent as u8),
            _ => Note::Nothing,
        };
        (next, note)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_gets_a_slower_sound_when_most_of_the_view_is_above_what_it_hears() {
        for (lo, hi, slow) in [
            (0.0, 24_000.0, 1),
            (0.0, 48_000.0, 10),
            (0.0, 192_000.0, 10),
            // Zoomed in on a bird and on a bat in the same recording.
            (1000.0, 9000.0, 1),
            (20_000.0, 35_000.0, 10),
        ] {
            assert_eq!(Hears::Auto.slow(lo, hi), slow, "{lo} to {hi}");
            assert_eq!(Hears::Low.slow(lo, hi), 1);
            assert_eq!(Hears::High.slow(lo, hi), 10);
        }
        for h in Hears::ALL {
            assert_eq!(Hears::from_key(h.key()), h);
        }
    }

    #[test]
    fn the_model_reads_all_that_the_pieces_in_view_are_made_from() {
        for px_per_s in [5.0, 31.0, 75.0, 260.0, 2000.0] {
            for (start_x, right) in [(0.0, 298.0), (-431.0, 1123.0)] {
                let clip = Clip {
                    focus: Focus::of_test(1, 48_000, 1000.0),
                    place: Place {
                        start_x,
                        left: 0.0,
                        right,
                        top: 0.0,
                        height: 300.0,
                        px_per_s,
                        min_freq: 0.0,
                        max_freq: 24_000.0,
                    },
                    off: LinePartsOff::default(),
                };
                let (from, to) = clip.moments().unwrap();
                let span_px = f64::from(TILE_PX) / clip.spans() as f64;
                let mut x = start_x;
                while x < right {
                    if x + span_px > 0.0 {
                        let s = |x: f64| (x - start_x) / px_per_s;
                        let first = moments::moment_at(s(x) + 1e-6);
                        let last = moments::moment_at(s(x + span_px) - 1e-5);
                        assert!(from <= first && last <= to, "{px_per_s} px/s at {x} px");
                    }
                    x += span_px;
                }
            }
        }
    }

    #[test]
    fn lines_are_thinner_in_a_low_or_zoomed_out_view() {
        assert_eq!(line_size(1000.0, 2000.0), 1.3);
        assert_eq!(line_size(5.0, 600.0), 0.3);
        assert!(line_size(1000.0, 210.0) == 0.5);
    }
}
