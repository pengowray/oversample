//! The pitch strip: a short strip between the spectrogram and its time axis
//! with the pitch line, on the spectrogram's time scale.
//!
//! It is there while "Pitch and formants" is on and a recording is open
//! (`voice::StripShows`); where it has no line to draw it says why, so it
//! does not come and go with the sound. The spectrogram gives up the strip's
//! height, so nothing below it moves.
//!
//! Its frequency scale is logarithmic and is the pitch range of the Voice
//! tab's settings, so it stays the same while the picture moves.
//!
//! The line is drawn from the measured pieces in view, which are measured
//! ahead of the view (`voice::install`). Along the bottom edge, below the
//! lowest pitch, are the syllables and pauses that the Voice tab counted in
//! its part: a tick at each syllable's loudest moment and a bar as long as
//! each pause. The tab's table has the same two marks beside "Syllables" and
//! "Pauses".
//!
//! Along the top edge, where there is speech, are the kinds of speech sound that
//! a small network hears (`crate::sound_models`). A kind the network is not sure
//! of is faint. Their room is there also without speech, so the line stays where
//! it is.
//!
//! The canvas Effect does not read the playhead; the playhead is the shared
//! DOM overlay (`Playhead`), mounted in the strip as in the spectrogram.

use crate::canvas::voice_marks::{PAUSE_COLOR, PITCH_COLOR, SYLLABLE_COLOR};
use crate::components::file_sidebar::pitch_text;
use crate::components::playhead::Playhead;
use crate::dsp::speech_sounds::{stretches, SoundKind, Stretch};
use crate::dsp::voice::{VoiceFrame, VoicePiece};
use crate::sound_models::SpeechHeard;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::{StripShows, VoiceResult, VoiceStrip};
use leptos::prelude::*;
use oversample_core::measure::Span;
use std::sync::Arc;
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

/// Room above the highest value, so the line and the top label are not cut by
/// the strip's edge.
const PAD_TOP: f64 = SOUNDS_H + 7.0;
/// Height of the row of speech sounds.
const SOUNDS_H: f64 = 12.0;
/// Room on both sides of a kind's name in its stretch.
const NAME_PAD: f64 = 3.0;
const NAME_FONT: &str = "10px \"Segoe UI\", system-ui, sans-serif";
/// Room below the lowest value, for the syllables and pauses.
const PAD_BOTTOM: f64 = 11.0;
/// Height of a syllable's tick and of a pause's bar, and the room under both.
const TICK_H: f64 = 6.0;
const TICK_W: f64 = 2.0;
const PAUSE_H: f64 = 3.0;
const MARKS_BOTTOM: f64 = 1.0;
/// Syllables closer than this on average (CSS px) are not drawn: the ticks
/// would touch and could not be counted.
const MIN_SYLLABLE_GAP: f64 = 5.0;
/// The pointer is on a syllable's tick up to this far from it, in CSS px, and
/// a finger up to this far.
const TICK_REACH: f64 = 4.0;
const TICK_REACH_TOUCH: f64 = 12.0;
/// Room the readout needs beside the pointer; with less it goes on the left.
const READOUT_W: f64 = 260.0;
/// Round values the scale labels are chosen from, in Hz.
const NICE: [f64; 33] = [
    20.0, 25.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 100.0, 120.0, 150.0, 200.0, 250.0, 300.0,
    400.0, 500.0, 600.0, 800.0, 1000.0, 1200.0, 1500.0, 2000.0, 2500.0, 3000.0, 4000.0, 5000.0,
    6000.0, 8000.0, 10_000.0, 12_000.0, 15_000.0, 20_000.0, 25_000.0,
];
/// Most labels on the scale.
const MAX_TICKS: usize = 4;
/// Labels closer than this (CSS px, centre to centre) would touch: 10 px
/// text plus room.
const MIN_TICK_GAP: f64 = 14.0;

const GRID_COLOR: &str = "rgba(143, 216, 255, 0.16)";
const SELECTION_EDGE: &str = "rgba(255, 255, 255, 0.55)";
const OUTSIDE_FILL: &str = "#050505";
const INSIDE_FILL: &str = "#101418";

/// The strip's frequency scale: lowest and highest Hz shown, and the
/// labelled values.
#[derive(Clone, Debug, PartialEq)]
struct Scale {
    lo: f64,
    hi: f64,
    ticks: Vec<f64>,
}

impl Scale {
    fn of((lo, hi): (f32, f32)) -> Self {
        let (lo, hi) = (f64::from(lo), f64::from(hi));
        Self {
            lo,
            hi,
            ticks: ticks(lo, hi),
        }
    }

    /// The labelled values that fit a strip `height` px high: at least
    /// [`MIN_TICK_GAP`] px apart.
    fn ticks_for(&self, height: f64) -> Vec<f64> {
        let mut out: Vec<f64> = Vec::new();
        for &v in &self.ticks {
            let y = self.y(v, height);
            if out
                .last()
                .is_none_or(|&last| (self.y(last, height) - y).abs() >= MIN_TICK_GAP)
            {
                out.push(v);
            }
        }
        out
    }

    /// Height in the strip (0 at the top) of `hz`.
    fn y(&self, hz: f64, height: f64) -> f64 {
        let t = (hz / self.lo).ln() / (self.hi / self.lo).ln();
        PAD_TOP + (1.0 - t) * (height - PAD_TOP - PAD_BOTTOM)
    }
}

/// Up to [`MAX_TICKS`] round values between `lo` and `hi`, spread evenly on
/// the log scale.
fn ticks(lo: f64, hi: f64) -> Vec<f64> {
    let inside: Vec<f64> = NICE
        .iter()
        .copied()
        .filter(|&v| v >= lo && v <= hi)
        .collect();
    if inside.len() <= MAX_TICKS {
        return inside;
    }
    let min_gap = (hi / lo).ln() / (MAX_TICKS as f64 + 0.5);
    let mut out: Vec<f64> = Vec::new();
    for v in inside {
        if out.last().is_none_or(|&last| (v / last).ln() >= min_gap) {
            out.push(v);
        }
    }
    out.truncate(MAX_TICKS);
    out
}

/// "118 Hz at 1.42 s".
fn readout(f0: Option<f32>, t: f64) -> String {
    let at = if t < 60.0 {
        format!("{t:.2}\u{a0}s")
    } else {
        crate::format_time::format_time_display(t, 2)
    };
    match f0 {
        Some(f) => format!("{:.0}\u{a0}Hz at {at}", f),
        None => format!("Unvoiced at {at}"),
    }
}

/// The name in the row, the name with examples, and the colour. The names are in
/// the row where they fit, and always in the readout, because the colours of
/// some kinds are alike to a colour-blind viewer. Silence is left empty.
fn look(kind: SoundKind) -> Option<(&'static str, &'static str, &'static str)> {
    Some(match kind {
        SoundKind::Vowel => ("vowel", "Vowel", "#f0b429"),
        SoundKind::Hiss => ("hiss", "Hiss (s, sh, f)", "#e35d9c"),
        SoundKind::Stop => ("stop", "Stop (p, t, k)", "#f4f4f4"),
        SoundKind::Nasal => ("nasal", "Nasal (m, n, ng)", "#3fa7a0"),
        SoundKind::Glide => ("glide", "Glide (l, r, w, y)", "#8f9cf0"),
        SoundKind::Silence => return None,
    })
}

/// Whether there is room for the syllables' ticks at this zoom.
fn syllables_fit(result: &VoiceResult, sec_per_px: f64) -> bool {
    let at = &result.rhythm.syllables_s;
    match (at.first(), at.last()) {
        (Some(a), Some(b)) if at.len() > 1 => {
            (b - a) / (at.len() - 1) as f64 / sec_per_px >= MIN_SYLLABLE_GAP
        }
        _ => true,
    }
}

type Measured = Vec<(Span, Arc<VoicePiece>)>;

/// The frame nearest to `t`, when one is within a frame's distance.
fn frame_at(pieces: &Measured, t: f64, hop_s: f64) -> Option<&VoiceFrame> {
    let nearest = |frames| near(frames, t);
    pieces
        .iter()
        .filter_map(|(_, p)| nearest(p.frames()))
        .min_by(|a, b| (a.time_s - t).abs().total_cmp(&(b.time_s - t).abs()))
        .filter(|f| (f.time_s - t).abs() <= hop_s)
}

fn near(frames: &[VoiceFrame], t: f64) -> Option<&VoiceFrame> {
    let i = frames.partition_point(|f| f.time_s < t);
    [i.checked_sub(1), Some(i)]
        .into_iter()
        .flatten()
        .filter_map(|i| frames.get(i))
        .min_by(|a, b| (a.time_s - t).abs().total_cmp(&(b.time_s - t).abs()))
}

/// The readout at `t` seconds: the pause or the syllable there (up to `reach`
/// CSS px away), or the pitch. `None` where nothing was measured.
#[allow(clippy::too_many_arguments)]
fn readout_at(
    pieces: &Measured,
    sounds: &[Stretch],
    counted: Option<&VoiceResult>,
    hop_s: f64,
    t: f64,
    sec_per_px: f64,
    reach: f64,
) -> Option<String> {
    let start = counted.map_or(0.0, |r| r.part.secs().0);
    let rel = t - start;
    let pause =
        counted.and_then(|r| (r.rhythm.pauses_s.iter()).find(|(a, b)| (*a..=*b).contains(&rel)));
    if let Some((a, b)) = pause {
        return Some(format!("Pause, {} long", crate::voice::secs_text(b - a)));
    }
    let syllable = counted
        .filter(|r| syllables_fit(r, sec_per_px))
        .and_then(|r| {
            r.rhythm
                .syllables_s
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - rel).abs().total_cmp(&(*b - rel).abs()))
        })
        .filter(|(_, at)| (*at - rel).abs() <= reach * sec_per_px);
    let t = syllable.map_or(t, |(_, at)| start + at);
    let pitch = readout(frame_at(pieces, t, hop_s)?.f0_hz, t);
    let sound = (sounds.iter())
        .find(|s| (s.start_s..s.end_s).contains(&t))
        .and_then(|s| look(s.kind));
    let name = match (syllable, sound) {
        (Some((i, _)), _) => format!("Syllable {}", i + 1),
        (None, Some((_, name, _))) => name.to_string(),
        (None, None) => return Some(pitch),
    };
    Some(format!("{name}: {}", pitch.replace("Unvoiced", "unvoiced")))
}

/// What the strip says where it has no line.
fn strip_text(state: AppState, strip: VoiceStrip) -> Option<String> {
    let says = |text: &str| Some(text.to_string());
    match strip.shows.get() {
        StripShows::Nothing => None,
        StripShows::TooLong => says("Zoom in to see the pitch"),
        StripShows::OtherSound => says("Pitch is not shown while XForm is on"),
        StripShows::Pitch => {
            let measuring = strip.measured.measuring.get();
            strip.measured.pieces.with(|pieces| {
                if pieces.is_empty() {
                    return measuring.then(|| "Measuring\u{2026}".to_string());
                }
                let (from, to) = crate::voice::view_secs(state)?;
                let voiced = pieces.iter().any(|(_, p)| {
                    let frames = p.frames();
                    let first = frames.partition_point(|f| f.time_s < from);
                    (frames[first..].iter())
                        .take_while(|f| f.time_s <= to)
                        .any(|f| f.f0_hz.is_some())
                });
                (!voiced && !measuring).then(|| {
                    let range = pitch_text(state.voice.settings().get());
                    format!("No pitch from {range} here")
                })
            })
        }
    }
}

#[component]
pub fn PitchStrip() -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let size_tick = RwSignal::new(0u32);
    // Text and position (a CSS declaration) of the readout.
    let hover: RwSignal<Option<(String, String)>> = RwSignal::new(None);

    let strip = expect_context::<VoiceStrip>();
    let on = Memo::new(move |_| strip.shows.get() != StripShows::Nothing);
    let text = Memo::new(move |_| strip_text(state, strip));
    let scale = Memo::new(move |_| Scale::of(state.voice.settings().get().pitch_hz));
    let hop_s = move || f64::from(state.voice.settings().get().params().hop_s);
    let sounds =
        Memo::new(move |_| (strip.sounds).with(|s| stretches(s, SpeechHeard::per_second())));
    // The syllables and pauses that the Voice tab counted, unless its settings
    // have changed since.
    let counted = move || {
        let r = state.voice.result().get()?;
        (r.settings == state.voice.settings().get()).then_some(r)
    };

    // Seconds per CSS pixel, and the time at the left edge.
    let time_axis = move || -> Option<(f64, f64)> {
        let zoom = state.view.zoom_level().get();
        let scroll = state.view.scroll_offset().get();
        let idx = state.library.current_index().get()?;
        let time_res = state
            .library
            .files()
            .with_untracked(|f| f.get(idx).map(|f| f.spectrogram.time_resolution))?;
        (zoom > 0.0).then(|| (time_res / zoom, scroll))
    };

    Effect::new(move |_| {
        let _ = size_tick.get();
        let _ = state.viewmode.spectrogram_canvas_width().get();
        let selection = state.interaction.selection().get();
        let axis = time_axis();
        let (counted, scale, hop_s) = (counted(), scale.get(), hop_s());
        strip.measured.pieces.track();
        sounds.track();
        let Some((sec_per_px, scroll)) = axis.filter(|_| on.get()) else {
            return;
        };
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let r = parent.get_bounding_client_rect();
        let (w, h) = (r.width().floor(), r.height().floor());
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let dpr = web_sys::window()
            .map_or(1.0, |w| w.device_pixel_ratio())
            .max(1.0);
        let (pw, ph) = ((w * dpr).round() as u32, (h * dpr).round() as u32);
        if canvas.width() != pw || canvas.height() != ph {
            canvas.set_width(pw);
            canvas.set_height(ph);
        }
        let Ok(Some(ctx)) = canvas.get_context("2d") else {
            return;
        };
        let Ok(ctx) = ctx.dyn_into::<CanvasRenderingContext2d>() else {
            return;
        };
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        strip.measured.pieces.with(|pieces| {
            Drawing {
                ctx: &ctx,
                scale: &scale,
                scroll,
                sec_per_px,
                w,
                h,
            }
            .draw(
                pieces,
                &sounds.read_untracked(),
                hop_s,
                counted.as_deref(),
                selection.map(|s| (s.time_start, s.time_end)),
            );
        });
    });

    // Width and height changes (sidebars, window) redraw.
    Effect::new(move |_| {
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(parent) = canvas.parent_element() else {
            return;
        };
        let cb = wasm_bindgen::closure::Closure::<dyn Fn(js_sys::Array)>::new(move |_| {
            if let Some(v) = size_tick.try_get_untracked() {
                size_tick.set(v.wrapping_add(1));
            }
        });
        if let Ok(observer) = web_sys::ResizeObserver::new(cb.as_ref().unchecked_ref()) {
            observer.observe(&parent);
            let _ = js_sys::Reflect::set(
                &parent,
                &wasm_bindgen::JsValue::from_str("__pitch_strip_obs"),
                &observer,
            );
        }
        cb.forget();
    });

    // The readout stays after a tap. It is about one place in the picture, so
    // it goes when the picture moves or is measured again.
    Effect::new(move |_| {
        time_axis();
        strip.measured.pieces.track();
        sounds.track();
        state.voice.result().track();
        if hover.with_untracked(Option::is_some) {
            hover.set(None);
        }
    });

    let on_move = move |ev: web_sys::PointerEvent| {
        let reach = if ev.pointer_type() == "touch" {
            TICK_REACH_TOUCH
        } else {
            TICK_REACH
        };
        let found = (|| {
            let canvas = canvas_ref.get_untracked()?;
            let canvas: &HtmlCanvasElement = canvas.as_ref();
            let rect = canvas.get_bounding_client_rect();
            let x = ev.client_x() as f64 - rect.left();
            let (sec_per_px, scroll) = untrack(time_axis)?;
            let t = scroll + x * sec_per_px;
            let (counted, hop_s) = untrack(|| (counted(), hop_s()));
            let text = strip.measured.pieces.with_untracked(|pieces| {
                let sounds = sounds.read_untracked();
                readout_at(
                    pieces,
                    &sounds,
                    counted.as_deref(),
                    hop_s,
                    t,
                    sec_per_px,
                    reach,
                )
            })?;
            let from_right = rect.width() - x;
            let place = if from_right < READOUT_W && x > from_right {
                format!("right: {:.0}px", from_right + 10.0)
            } else {
                format!("left: {:.0}px", x + 10.0)
            };
            Some((text, place))
        })();
        hover.set(found);
    };

    // Label positions: (value, top in CSS px). The strip's height comes
    // from CSS; read it when the scale or size changes.
    let labels = move || -> Vec<(String, f64)> {
        let _ = size_tick.get();
        if !on.get() {
            return Vec::new();
        }
        let scale = scale.get();
        let h = canvas_ref
            .get()
            .and_then(|c| {
                let c: &HtmlCanvasElement = c.as_ref();
                c.parent_element()
            })
            .map_or(0.0, |p| p.get_bounding_client_rect().height());
        if h <= 0.0 {
            return Vec::new();
        }
        scale
            .ticks_for(h)
            .into_iter()
            .map(|v| (format!("{v:.0}"), scale.y(v, h)))
            .collect()
    };

    view! {
        <div
            class="pitch-strip-row"
            style:display=move || if on.get() { "flex" } else { "none" }
        >
            <div class="view-bottom-corner pitch-strip-scale">
                {move || {
                    sounds
                        .with(|s| !s.is_empty())
                        .then(|| view! { <span class="pitch-strip-sounds">"Speech"</span> })
                }}
                // Beside the numbers, off the pitch line.
                <span class="pitch-strip-caption">"Pitch"<br/>"Hz"</span>
                {move || {
                    labels()
                        .into_iter()
                        .map(|(text, top)| {
                            view! {
                                <span class="pitch-strip-tick" style:top=format!("{top:.1}px")>
                                    {text}
                                </span>
                            }
                        })
                        .collect_view()
                }}
            </div>
            <div class="pitch-strip-stage">
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerleave=move |ev: web_sys::PointerEvent| {
                        if ev.pointer_type() != "touch" {
                            hover.set(None);
                        }
                    }
                    on:pointerdown=on_move
                />
                {move || {
                    hover
                        .get()
                        .map(|(text, place)| {
                            view! {
                                <span class="score-strips-tip pitch-strip-tip" style=place>
                                    {text}
                                </span>
                            }
                        })
                }}
                {move || {
                    text.get().map(|t| view! { <span class="pitch-strip-text">{t}</span> })
                }}
                <Playhead/>
            </div>
        </div>
    }
}

/// The strip's picture: where it is in time, and its size in CSS px.
struct Drawing<'a> {
    ctx: &'a CanvasRenderingContext2d,
    scale: &'a Scale,
    scroll: f64,
    sec_per_px: f64,
    w: f64,
    h: f64,
}

impl Drawing<'_> {
    fn x(&self, t: f64) -> f64 {
        (t - self.scroll) / self.sec_per_px
    }

    fn y(&self, hz: f32) -> f64 {
        let hz = f64::from(hz).clamp(self.scale.lo, self.scale.hi);
        self.scale.y(hz, self.h)
    }

    fn draw(
        &self,
        pieces: &Measured,
        sounds: &[Stretch],
        hop_s: f64,
        counted: Option<&VoiceResult>,
        selection: Option<(f64, f64)>,
    ) {
        let Self { ctx, w, h, .. } = *self;
        ctx.set_fill_style_str(OUTSIDE_FILL);
        ctx.fill_rect(0.0, 0.0, w, h);

        // What is measured is a little lighter than the rest.
        ctx.set_fill_style_str(INSIDE_FILL);
        for (_, piece) in pieces {
            if let (Some(a), Some(b)) = (piece.frames().first(), piece.frames().last()) {
                let half = hop_s / 2.0;
                let (a, b) = (
                    self.x(a.time_s - half).floor(),
                    self.x(b.time_s + half).ceil(),
                );
                let (a, b) = (a.max(0.0), b.min(w));
                if b > a {
                    ctx.fill_rect(a, 0.0, b - a, h);
                }
            }
        }

        // Faint lines at the labelled values.
        ctx.set_stroke_style_str(GRID_COLOR);
        ctx.set_line_width(1.0);
        ctx.begin_path();
        for v in self.scale.ticks_for(h) {
            let y = self.scale.y(v, h).round() + 0.5;
            ctx.move_to(0.0, y);
            ctx.line_to(w, y);
        }
        ctx.stroke();

        self.speech_sounds(sounds);
        if let Some((a, b)) = selection {
            self.selection_edges(a, b);
        }
        if let Some(r) = counted {
            self.syllables_and_pauses(r);
        }

        ctx.set_line_join("round");
        ctx.set_line_cap("round");
        ctx.set_stroke_style_str(PITCH_COLOR);
        ctx.set_line_width(2.0);
        ctx.begin_path();
        let (from, to) = (self.scroll, self.scroll + w * self.sec_per_px);
        let frames = pieces.iter().flat_map(|(_, p)| {
            let f = p.frames();
            // One more at each end, so the line runs to the edge.
            let a = f.partition_point(|f| f.time_s < from).saturating_sub(1);
            let b = (f.partition_point(|f| f.time_s <= to) + 1).min(f.len());
            &f[a..b]
        });
        if hop_s / self.sec_per_px >= 0.5 {
            self.pitch_line(frames, hop_s);
        } else {
            self.pitch_ranges(frames);
        }
        ctx.stroke();
    }

    /// Along the top edge.
    fn speech_sounds(&self, sounds: &[Stretch]) {
        let (ctx, w) = (self.ctx, self.w);
        ctx.set_font(NAME_FONT);
        ctx.set_text_baseline("middle");
        let to = self.scroll + w * self.sec_per_px;
        let first = sounds.partition_point(|s| s.end_s <= self.scroll);
        for s in sounds[first..].iter().take_while(|s| s.start_s < to) {
            let Some((name, _, colour)) = look(s.kind) else {
                continue;
            };
            let (a, b) = (self.x(s.start_s).max(0.0), self.x(s.end_s).min(w));
            // Between two of one colour, a dark line.
            let wide = (b - a - 1.0).max(0.5);
            ctx.set_global_alpha(0.25 + 0.75 * f64::from(s.sure));
            ctx.set_fill_style_str(colour);
            ctx.fill_rect(a, 0.0, wide, SOUNDS_H);
            ctx.set_global_alpha(1.0);
            // Most stretches are too short for a name, which needs 20 px.
            let fits = wide > 20.0
                && (ctx.measure_text(name)).is_ok_and(|m| m.width() + 2.0 * NAME_PAD <= wide);
            if fits {
                ctx.set_fill_style_str(if s.sure > 0.55 { "#000" } else { "#fff" });
                let _ = ctx.fill_text(name, a + NAME_PAD, SOUNDS_H / 2.0 + 0.5);
            }
        }
    }

    /// The selection's edges cross the strip as they cross the spectrogram.
    fn selection_edges(&self, a: f64, b: f64) {
        let ctx = self.ctx;
        ctx.set_stroke_style_str(SELECTION_EDGE);
        let _ = ctx.set_line_dash(&js_sys::Array::of2(&3.0.into(), &3.0.into()));
        ctx.begin_path();
        for t in [a, b] {
            let x = self.x(t).round() + 0.5;
            if (0.0..=self.w).contains(&x) {
                ctx.move_to(x, 0.0);
                ctx.line_to(x, self.h);
            }
        }
        ctx.stroke();
        let _ = ctx.set_line_dash(&js_sys::Array::new());
    }

    /// Along the bottom edge.
    fn syllables_and_pauses(&self, r: &VoiceResult) {
        let (ctx, w) = (self.ctx, self.w);
        let start = r.part.secs().0;
        let bottom = self.h - MARKS_BOTTOM;
        ctx.set_fill_style_str(PAUSE_COLOR);
        for (a, b) in &r.rhythm.pauses_s {
            let (a, b) = (self.x(start + a).max(0.0), self.x(start + b).min(w));
            if b > a {
                ctx.fill_rect(a, bottom - PAUSE_H, (b - a).max(1.0), PAUSE_H);
            }
        }
        if syllables_fit(r, self.sec_per_px) {
            ctx.set_fill_style_str(SYLLABLE_COLOR);
            for at in &r.rhythm.syllables_s {
                let x = self.x(start + at);
                if (0.0..=w).contains(&x) {
                    ctx.fill_rect((x - TICK_W / 2.0).round(), bottom - TICK_H, TICK_W, TICK_H);
                }
            }
        }
    }

    /// A line from frame to frame, broken where there is no pitch.
    fn pitch_line<'f>(&self, frames: impl Iterator<Item = &'f VoiceFrame>, hop_s: f64) {
        let mut before: Option<f64> = None;
        for f in frames {
            let Some(hz) = f.f0_hz else {
                before = None;
                continue;
            };
            let (x, y) = (self.x(f.time_s), self.y(hz));
            if before.is_some_and(|t| f.time_s - t < 1.5 * hop_s) {
                self.ctx.line_to(x, y);
            } else {
                self.ctx.move_to(x, y);
                // A single frame is a dot.
                self.ctx.line_to(x, y);
            }
            before = Some(f.time_s);
        }
    }

    /// With several frames on a pixel: from the lowest to the highest pitch
    /// of each pixel column.
    fn pitch_ranges<'f>(&self, frames: impl Iterator<Item = &'f VoiceFrame>) {
        let mut column: Option<(f64, f64, f64)> = None;
        let line = |(x, top, bottom): (f64, f64, f64)| {
            self.ctx.move_to(x + 0.5, top);
            self.ctx.line_to(x + 0.5, bottom);
        };
        for f in frames {
            let Some(hz) = f.f0_hz else { continue };
            let (x, y) = (self.x(f.time_s).floor(), self.y(hz));
            column = Some(match column {
                Some((at, top, bottom)) if at == x => (x, top.min(y), bottom.max(y)),
                other => {
                    other.into_iter().for_each(line);
                    (x, y, y)
                }
            });
        }
        column.into_iter().for_each(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_the_pitch_range() {
        for preset in (crate::voice::VoicePreset::PEOPLE.into_iter())
            .chain(crate::voice::VoicePreset::ANIMALS)
        {
            let range = preset.settings().pitch_hz;
            let s = Scale::of(range);
            assert_eq!((s.lo as f32, s.hi as f32), range);
            let labels = s.ticks_for(88.0);
            assert!(
                (2..=MAX_TICKS).contains(&labels.len()),
                "{range:?} {labels:?}"
            );
            // The labels cover at least half of the scale.
            let y = |v: Option<&f64>| s.y(*v.unwrap(), 88.0);
            assert!(
                y(labels.first()) - y(labels.last()) > 26.0,
                "{range:?} {labels:?}"
            );
        }
    }
}
