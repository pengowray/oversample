//! The pulse box: the newest pulse of the sound, enlarged, and beside it or
//! on top of it the typical call of the species chosen in the Bat book, on
//! the same ms and kHz scale.
//!
//! `search` chooses the pulse, `picture` draws it. The picture is computed from
//! the samples, not taken from the spectrogram's tiles, which at a zoomed-out
//! level have too few columns for the pulse's shape. It has the detail of Dual
//! FFT, and the source layers where the main view has them. Pictures are made
//! before they are shown: that of the next pulse while a recording plays, and
//! those of the pulses in view while it does not.
//!
//! The picture changes only when another pulse comes. All pulses of a
//! recording have one scale (`pip::scale`) and start at the same place. The
//! mouse wheel sets its ms for as long as the recording is open. No
//! text about the pulse is under the picture: when there was, a second line of
//! it made the picture lower. The outline on the spectrogram is round what the
//! picture shows.

mod picture;
mod search;

pub(super) use picture::{Layout, Look};
pub(super) use search::{Found, Search, Shot};

use super::near::Near;
use super::{now_ms, Frame, PipFrame};
use crate::components::species_panel::sized_context;
use crate::dsp::pulse_find::{Picture, Pulse, PulseBand, Pulses};
use crate::dsp::pulse_picture::{PulsePicture, PulsePictures};
use crate::measure::{ahead, prepare, stored, Priority, Worked};
use crate::off::{self, Off};
use crate::pip::focus::{view_scales, visible_range, Bands, Focus, Opened, SoundId, Why};
use crate::pip::scale::Scale;
use crate::pip::Marked;
use crate::region::pulses::band_of;
use crate::settings::{self, keys};
use crate::source_layers::inset::Inset;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::web_util::every;
use leptos::prelude::*;
use picture::{ms_text, Drawn, LOW_H};
use search::zoom_now;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use web_sys::HtmlCanvasElement;

const TICK_MS: i32 = 30;
/// Pictures made ahead while nothing plays: those of the pulses in view that
/// are nearest to the moment shown. One takes up to 0.4 MB.
const MOST_AHEAD: usize = 48;
/// A picture that takes longer than this is not ready for each pulse of a
/// playing recording. All pulses then keep the quick picture while sound goes
/// on, for [`TOO_SLOW_MS`]: with some of them finished, the picture changed its
/// look from pulse to pulse, and a slow device drew fewer frames.
const MOST_WORK_MS: f64 = 100.0;
/// The same for a picture made in the worker, which takes no time from the page,
/// and for live sound, where the time has the waits between the work in it.
const MOST_WAIT_MS: f64 = 250.0;
const TOO_SLOW_MS: f64 = 10_000.0;
/// How far the wheel turns for one step of the time scale, px. A notch of a
/// mouse wheel is 50 to 120.
const WHEEL_STEP_PX: f64 = 50.0;
/// Shown while sound goes on and no pulse has come.
pub(super) const NONE_YET: &str = "No pulse found yet";

#[component]
pub(super) fn PulseBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let canvas_ref = NodeRef::<leptos::html::Canvas>::new();
    let body_ref = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((0.0, 0.0));
    crate::components::track_size::track_size(move || body_ref.get().map(Into::into), size);
    let compact = frame.compact;
    let shot = RwSignal::new_local(None::<Arc<Shot>>);
    // Kept with Lock: a pulse of a recording is locked for the sidebar's tabs
    // too. One of live sound or of a timeline is kept in this box only.
    let locked = Memo::new(move |_| crate::region::locked_pulse(state));
    let kept_here = RwSignal::new(false);
    let is_locked = Memo::new(move |_| kept_here.get() || locked.with(Option::is_some));
    let for_all_tabs = move || !state.mic_shown() && state.timeline.active().with(Option::is_none);
    // Whether the search has looked at the present sound at least once.
    let searched = RwSignal::new(false);
    let on_top = state.viewmode.pip_call_on_pulse();
    let sound_on = Memo::new(move |_| state.playback.is_playing().get() || state.mic_shown());

    let look = Memo::new(move |_| Look::now(state));
    let zoom = Memo::new(move |_| zoom_now(state));

    // ── Finding the pulse ────────────────────────────────────────────────
    let search = Rc::new(RefCell::new(Search::default()));
    // The pulses near the moment, which the search reads from the store.
    let near = RwSignal::new(None::<(Near, PulseBand)>);
    ahead::<Pulses>(state, move || {
        let (near, band) = near.get()?;
        Some(near.wanted(band))
    });
    // What the search says of the pictures to make ahead: the next pulse of a
    // playing recording, and the scale.
    let coming = Rc::new(Cell::new((None, None)));
    let tell = coming.clone();
    every(TICK_MS, move || {
        let (search, coming) = (search.clone(), tell.clone());
        async move {
            coming.set((None, None));
            let shown = shot.try_get_untracked().flatten();
            if let Some(shown) = shown {
                let mut s = search.take();
                s.zoom = zoom.try_get_untracked().flatten();
                let new = s.with_zoom(state, &shown).await;
                search.replace(s);
                if let Some(new) = new {
                    let _ = shot.try_set(Some(Arc::new(new)));
                }
            }
            if kept_here.try_get_untracked() != Some(false) {
                return;
            }
            if let Some(part) = locked.try_get_untracked().flatten() {
                let there = shot.with_untracked(|s| s.as_ref().is_some_and(|s| s.shows(&part)));
                if !there {
                    let mut s = search.take();
                    let new = s.locked(state, &part).await;
                    search.replace(s);
                    if let Some(new) = new {
                        let _ = shot.try_set(Some(Arc::new(new)));
                        let _ = searched.try_set(true);
                    }
                }
                return;
            }
            let Some(focus) = Focus::now(state) else {
                // Between two clips of a timeline.
                if searched.try_get_untracked() == Some(false) {
                    searched.set(true);
                }
                return;
            };
            let new = search::near(state, &focus).map(|near| {
                let band = untrack(|| band_of(state, Bands::now(state), focus.key.rate));
                (near, band)
            });
            if near.try_with_untracked(|now| *now != new) == Some(true) {
                near.set(new);
            }
            let old = shot.try_get_untracked().flatten();
            let sound = focus.sound();
            if old.as_ref().is_some_and(|o| o.sound != sound) {
                shot.set(None);
                searched.set(false);
            }
            // Out of the cell while awaiting: a step never runs beside
            // another, so nothing else looks for it.
            let mut s = search.take();
            let found = s
                .step(
                    state,
                    &focus,
                    Bands::now(state),
                    now_ms(),
                    old.filter(|o| o.sound == sound),
                )
                .await;
            coming.set((s.next(), s.scale_now(&sound)));
            search.replace(s);
            match found {
                Found::Pulse(new) => {
                    let _ = shot.try_set(Some(Arc::new(new)));
                    let _ = searched.try_set(true);
                }
                Found::Nothing => {
                    if searched.try_get_untracked() == Some(false) {
                        searched.set(true);
                    }
                }
                Found::NotYet => {}
            }
        }
    });

    // ── Making its picture ───────────────────────────────────────────────
    // The finished picture of the pulse shown, when the store has none.
    let missing = Rc::new(RefCell::new(None::<(Arc<Shot>, PulsePicture)>));
    // That of live sound, which is not in the store, and the pulse it is of.
    let of_live = RwSignal::new_local(None::<(Arc<Shot>, PulsePicture, Arc<Picture>)>);
    let made = RwSignal::new(0u32);
    let too_slow_until = StoredValue::new(0.0);
    let too_slow = move || {
        sound_on.try_get_untracked() == Some(true)
            && too_slow_until
                .try_get_value()
                .is_some_and(|until| now_ms() < until)
    };
    let made_in = move |Worked { page_ms, worker_ms }: Worked| {
        if page_ms > MOST_WORK_MS || worker_ms > MOST_WAIT_MS {
            too_slow_until.try_set_value(now_ms() + TOO_SLOW_MS);
        }
    };
    every(TICK_MS, {
        let missing = missing.clone();
        move || {
            let missing = missing.clone();
            async move {
                let Some((of, asked)) = missing.borrow().clone() else {
                    return;
                };
                // Live, a pulse that goes on is a new shot with the same start.
                let same = |now: &(Arc<Shot>, PulsePicture)| {
                    Arc::ptr_eq(&now.0.samples, &of.samples) && now.1 == asked
                };
                let wanted = || missing.borrow().as_ref().is_some_and(same);
                if too_slow() {
                    return;
                }
                let ready = if let Some(sound) = of.recording(state) {
                    let span = asked.span(sound.total);
                    let first = Priority::InView;
                    let took =
                        prepare::<PulsePictures>(state, &sound, &asked, span, first, &wanted).await;
                    made_in(took);
                    stored::<PulsePictures>(&sound, &asked, span).is_some()
                } else {
                    let started = now_ms();
                    let new = picture::of_live(&of, &asked).await;
                    made_in(Worked {
                        page_ms: 0.0,
                        worker_ms: now_ms() - started,
                    });
                    let ready = new.is_some();
                    if let Some(new) = new {
                        let _ = of_live.try_set(Some((of.clone(), asked, Arc::new(new))));
                    }
                    ready
                };
                // Also when it can't be made, so that it is not tried again and
                // again.
                if wanted() {
                    missing.replace(None);
                }
                if ready {
                    let _ = made.try_update(|n| *n = n.wrapping_add(1));
                }
            }
        }
    });

    // ── Making pictures ahead ────────────────────────────────────────────
    let made_ahead = Rc::new(RefCell::new(Ahead::default()));
    every(TICK_MS, move || {
        let (made_ahead, coming) = (made_ahead.clone(), coming.clone());
        async move {
            let (Some(size), Some(look)) = (size.try_get_untracked(), look.try_get_untracked())
            else {
                return;
            };
            let (next, Some(scale)) = coming.get() else {
                return;
            };
            let Some(focus) = Focus::now(state).filter(|_| !too_slow()) else {
                return;
            };
            let pulses = match focus.why {
                Why::Live => return,
                Why::Playing => next.into_iter().collect(),
                Why::Pointer | Why::Rest => search::in_view(state, &focus, MOST_AHEAD),
            };
            let same = (focus.sound(), scale, size, look.clone());
            let todo = made_ahead.borrow_mut().first_of(same, pulses.into_iter());
            let Some((pulse, sound)) = todo.zip(focus.recording()) else {
                return;
            };
            let Some(shot) = Shot::of(state, &sound, pulse, scale).await else {
                return;
            };
            let Some(layout) = Layout::new(size, 1.0, &shot, &look) else {
                return;
            };
            let why = focus.why;
            // While it plays, until the play position has passed it.
            let wanted = move || {
                Focus::now(state).is_some_and(|f| {
                    f.sound() == shot.sound
                        && f.why == why
                        && (why != Why::Playing || f.at_s < pulse.end_s + 0.5)
                })
            };
            let span = layout.asked.span(sound.total);
            let (asked, last) = (&layout.asked, Priority::Ahead);
            let took = prepare::<PulsePictures>(state, &sound, asked, span, last, &wanted).await;
            made_in(took);
        }
    });

    // ── Drawing it ───────────────────────────────────────────────────────
    let mark = RwSignal::new(None::<Marked>);
    let drawn = RwSignal::new(None::<Drawn>);
    Effect::new(move |_| {
        let (w, h) = size.get();
        let current = shot.get();
        let look = look.get();
        made.track();
        let Some(canvas) = canvas_ref.get() else {
            return;
        };
        let canvas: &HtmlCanvasElement = canvas.as_ref();
        let Some(ctx) = sized_context(canvas, w, h) else {
            return;
        };
        ctx.clear_rect(0.0, 0.0, w, h);
        let done = current.and_then(|s| {
            let layers = Inset::of_view(state, &s.sound);
            let layout = Layout::new((w, h), 1.0, &s, &look)?;
            let asked = layout.asked;
            // While a pulse of live sound goes on, its last picture stays until
            // the one with more of it is made. With a quick one in between, the
            // box would flicker.
            let live = of_live.with_untracked(|l| {
                let (of, made_for, picture) = l.as_ref()?;
                let is_whole = Arc::ptr_eq(&of.samples, &s.samples) && *made_for == asked;
                if !is_whole && (too_slow() || !of.goes_on_in(&s)) {
                    return None;
                }
                let layout = Layout::new((w, h), 1.0, of, &look)?;
                let fits = layout.asked == *made_for;
                fits.then(|| (of.clone(), layout, picture.clone(), is_whole))
            });
            missing.replace(None);
            let (s, layout, finished) = match live {
                Some((of, layout, picture, is_whole)) => {
                    if !is_whole {
                        missing.replace(Some((s, asked)));
                    }
                    let made = layout.made(&of, picture);
                    (of, layout, Some(made))
                }
                None => {
                    let kept = layout.kept(state, &s);
                    if kept.is_none() {
                        missing.replace(Some((s.clone(), asked)));
                    }
                    (s, layout, kept)
                }
            };
            // Read by the tests.
            let detail = finished.as_ref().map_or("quick", |_| "full");
            let _ = canvas.set_attribute("data-detail", detail);
            let spectrogram = finished.unwrap_or_else(|| layout.quick(&s));
            Some(layout.draw(&ctx, &s, &look, &spectrogram, layers.as_ref()))
        });
        mark.set(done.as_ref().map(|m| m.0));
        drawn.set(done.map(|m| m.1));
    });

    // ── The picture's place on the spectrogram ───────────────────────────
    Effect::new(move |_| state.viewmode.pip_pulse_mark().set(mark.get()));
    on_cleanup(move || state.viewmode.pip_pulse_mark().set(None));

    // ── Text ─────────────────────────────────────────────────────────────
    let pointer = RwSignal::new(None::<(f64, f64)>);
    let on_move = move |ev: web_sys::PointerEvent| {
        if let Some(c) = canvas_ref.get_untracked() {
            let r = c.get_bounding_client_rect();
            pointer.set(Some((
                f64::from(ev.client_x()) - r.left(),
                f64::from(ev.client_y()) - r.top(),
            )));
        }
    };
    let readout = move || {
        let (x, y) = pointer.get()?;
        let d = drawn.get()?;
        let (px, py) = (x - d.plot.0, y - d.plot.1);
        if px < 0.0 || px > d.plot.2 || py < 0.0 || py > d.plot.3 {
            return None;
        }
        let khz = (d.hi_hz - py / d.plot.3 * (d.hi_hz - d.lo_hz)) / 1000.0;
        let from_start = d.left_s + px / d.px_per_s;
        let on_pulse = from_start >= 0.0 && d.typical_x.is_none_or(|at| px < at);
        let khz = format!("{khz:.1}\u{a0}kHz");
        Some(if on_pulse {
            format!("{khz}, {} from start", ms_text(from_start))
        } else {
            khz
        })
    };
    // Turned down, the picture has more time in it, as in the main view.
    let turned = StoredValue::new(0.0);
    let on_wheel = move |ev: web_sys::WheelEvent| {
        // Sideways, the phone's strip scrolls to the other boxes.
        if ev.delta_y().abs() <= ev.delta_x().abs() {
            return;
        }
        ev.prevent_default();
        let Some(scale) = shot.with_untracked(|s| s.as_ref().map(|s| s.scale)) else {
            return;
        };
        let px = match ev.delta_mode() {
            web_sys::WheelEvent::DOM_DELTA_PIXEL => 1.0,
            _ => 33.0,
        };
        // A pinch on a touchpad comes as Ctrl with small steps.
        let pinch = if ev.ctrl_key() { 8.0 } else { 1.0 };
        let mut sum = turned.get_value();
        if sum * ev.delta_y() < 0.0 {
            sum = 0.0;
        }
        sum += ev.delta_y() * px * pinch;
        if sum.abs() >= WHEEL_STEP_PX {
            // The picture can be a step behind the wheel.
            let at = Scale {
                span_s: zoom.get_untracked().unwrap_or(scale.span_s),
                ..scale
            };
            let open = untrack(|| Opened::now(state));
            let span_s = at.next_span_s(sum < 0.0);
            state.viewmode.pip_pulse_zoom().set(Some((open, span_s)));
            sum = 0.0;
        }
        turned.set_value(sum);
    };
    let typical_line = move || look.with(Look::typical_text);
    // In the title bar, where no text changes the picture's size.
    let detail = Signal::derive(move || {
        readout().unwrap_or_else(|| shot.with(|s| s.as_ref().map_or(String::new(), |s| s.when())))
    });
    let empty = move || {
        (searched.get() && shot.with(Option::is_none)).then(|| {
            if sound_on.get() {
                NONE_YET
            } else if state.status.is_mobile().get() {
                "No pulse found. Scroll the spectrogram to a pulse."
            } else {
                "No pulse found. Point at a pulse in the spectrogram."
            }
        })
    };

    let overlay_button = move || {
        view! {
            <button
                class="pip-toggle"
                class:on=move || on_top.get()
                aria-pressed=move || on_top.get().to_string()
                title=move || {
                    if on_top.get() {
                        "Draw the typical call beside the pulse"
                    } else {
                        "Draw the typical call on top of the pulse"
                    }
                }
                on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                on:click=move |_| {
                    let on = !on_top.get_untracked();
                    on_top.set(on);
                    settings::set_bool(keys::PIP_CALL_ON_PULSE, on);
                }
            >"Overlay"</button>
        }
    };
    let lock_off = Memo::new(move |_| {
        (shot.with(Option::is_none) && !is_locked.get()).then_some(Off::NoPulseShown)
    });
    // In a low box Overlay is here too: there is no line for it below.
    let head_buttons = view! {
        {move || (compact.get() && typical_line().is_some()).then(overlay_button)}
        <button
            class=move || format!("pip-toggle{}", off::class(lock_off.get()))
            class:on=move || is_locked.get()
            aria-pressed=move || is_locked.get().to_string()
            aria-disabled=move || off::aria(lock_off.get())
            title=move || {
                let title = if is_locked.get() {
                    "Show new pulses again"
                } else if for_all_tabs() {
                    "Keep this pulse here and in the sidebar"
                } else {
                    "Keep this pulse here"
                };
                off::title(state, title, lock_off.get())
            }
            on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
            on:click=move |ev| {
                if off::refused(state, &ev, || lock_off.get()) {
                    return;
                }
                if is_locked.get_untracked() {
                    kept_here.set(false);
                    if locked.with_untracked(Option::is_some) {
                        crate::region::unlock(state);
                    }
                } else if let Some(s) = shot.get_untracked() {
                    if untrack(for_all_tabs) {
                        crate::region::pulses::lock(state, &s.pulse);
                    } else {
                        kept_here.set(true);
                    }
                }
            }
        >"Lock"</button>
    }
    .into_any();

    view! {
        <PipFrame frame=frame detail=detail tools=head_buttons>
            <div class="pip-picture" node_ref=body_ref on:wheel=on_wheel>
                <canvas
                    node_ref=canvas_ref
                    on:pointermove=on_move
                    on:pointerleave=move |_| pointer.set(None)
                />
                {move || empty().map(|t| view! { <div class="pip-empty">{t}</div> })}
                // On the line of the ms bar, at the other end of it.
                <Show when=move || zoom.get().is_some()>
                    <button
                        class="pip-toggle pip-auto-scale"
                        class:right=move || size.get().1 < LOW_H
                        title="Back to the automatic time scale"
                        on:click=move |_| state.viewmode.pip_pulse_zoom().set(None)
                    >"Auto"</button>
                </Show>
            </div>
            <Show when=move || typical_line().is_some()>
                <div class="pip-text">
                    <div class="pip-typical">
                        <span class="pip-typical-name">
                            {move || typical_line().map(|t| t.0)}
                            <span class="pip-typical-kind">{move || typical_line().map(|t| t.1)}</span>
                        </span>
                        {move || (!compact.get()).then(overlay_button)}
                    </div>
                </div>
            </Show>
        </PipFrame>
    }
}

/// Which pictures have been made ahead.
#[derive(Default)]
struct Ahead {
    /// What they were made for. With another scale, size or look they are other
    /// pictures.
    made_for: Option<(SoundId, Scale, (f64, f64), Look)>,
    /// When the pulses start, in microseconds.
    done: Vec<i64>,
}

impl Ahead {
    /// The first of `pulses` whose picture has not been asked for yet.
    fn first_of(
        &mut self,
        made_for: (SoundId, Scale, (f64, f64), Look),
        mut pulses: impl Iterator<Item = Pulse>,
    ) -> Option<Pulse> {
        if self.made_for.as_ref() != Some(&made_for) {
            self.made_for = Some(made_for);
            self.done.clear();
        }
        let id = |p: &Pulse| (p.start_s * 1e6).round() as i64;
        let new = pulses.find(|p| !self.done.contains(&id(p)))?;
        self.done.push(id(&new));
        Some(new)
    }
}

/// Room between the outline and what it is round, px.
pub(super) const MARK_PAD: f64 = 3.0;

/// Where the outline of the box's picture goes in a flat spectrogram `w` px wide that
/// shows the times `from` to `to` and the frequencies `lo` to `hi`: its left
/// edge and width in px, and the picture's top and bottom in percent of the
/// height. `scale`: px of the picture for one px on screen. `None` when it is
/// outside the picture.
pub(super) fn mark_place(
    m: &Marked,
    (from, to): (f64, f64),
    (lo, hi): (f64, f64),
    w: f64,
    scale: f64,
) -> Option<(f64, f64, f64, f64)> {
    let x = |t: f64| (t - from) / (to - from) * w;
    // At least 8 px wide: zoomed out, the picture is under a pixel.
    let pad = MARK_PAD * scale;
    let (x0, x1) = (x(m.from_s) - pad, x(m.to_s) + pad);
    let grow = (8.0 * scale - (x1 - x0)).max(0.0) / 2.0;
    let (x0, x1) = (x0 - grow, x1 + grow);
    let y = |hz: f64| ((hi - hz) / (hi - lo)).clamp(0.0, 1.0) * 100.0;
    (x1 > 0.0 && x0 < w).then(|| (x0, x1 - x0, y(m.hi_hz), y(m.lo_hz)))
}

/// An outline on the spectrogram round what the box shows enlarged. DOM
/// elements, so a new pulse does not redraw the spectrogram.
#[component]
pub fn PulseMark() -> impl IntoView {
    let state = expect_context::<AppState>();
    // In the flat picture: left and width in px, top and bottom in percent.
    let flat = Memo::new(move |_| {
        let m = state.viewmode.pip_pulse_mark().get()?;
        // On a scale of heard values the place is another one.
        if crate::heard_axis::heard_axis(&state).is_some() || state.viewmode.clean_view().get() {
            return None;
        }
        let w = state.viewmode.spectrogram_canvas_width().get();
        state.view.scroll_offset().track();
        state.view.zoom_level().track();
        let (_, top_hz) = view_scales(state)?;
        let lo = state.view.min_display_freq().get().unwrap_or(0.0);
        let hi = state.view.max_display_freq().get().unwrap_or(top_hz);
        mark_place(&m, visible_range(state)?, (lo, hi), w, 1.0)
    });
    let place = Memo::new(move |_| flat.get().filter(|_| !crate::view_3d::shown(state)));
    // In 3D: the four corners on the surface.
    let corners = Memo::new(move |_| {
        let (x, w, top, bottom) = flat.get()?;
        let height = crate::components::overflow_menu::chart_canvas_box().height;
        let floor = crate::view_3d::floor(
            state,
            state.viewmode.spectrogram_canvas_width().get(),
            height,
        )?;
        let (y0, y1) = (
            top / 100.0 * height - MARK_PAD,
            bottom / 100.0 * height + MARK_PAD,
        );
        Some(
            [(x, y0), (x + w, y0), (x + w, y1), (x, y1)]
                .map(|(x, y)| floor.project(x, y))
                .map(|(x, y)| format!("{x:.1},{y:.1}"))
                .join(" "),
        )
    });
    view! {
        <Show when=move || corners.get().is_some()>
            <svg class="pip-pulse-mark-3d">
                <polygon points=move || corners.get()/>
            </svg>
        </Show>
        <Show when=move || place.get().is_some()>
            <div
                class="pip-pulse-mark"
                style:left=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.0))
                style:width=move || format!("{:.1}px", place.get().map_or(0.0, |p| p.1))
                style:top=move || format!("calc({:.2}% - 3px)", place.get().map_or(0.0, |p| p.2))
                style:bottom=move || {
                    format!("calc({:.2}% - 3px)", 100.0 - place.get().map_or(0.0, |p| p.3))
                }
            ></div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_have_units() {
        assert_eq!(ms_text(0.0052), "5.2\u{a0}ms");
        assert_eq!(ms_text(0.005), "5\u{a0}ms");
        assert_eq!(ms_text(0.048), "48\u{a0}ms");
        assert_eq!(ms_text(1.25), "1.25\u{a0}s");
    }
}
