//! The parts the diagrams share: their measures, axes, drags and Snap list.

use super::preview::{begin_preview, end_preview};
use crate::components::hfr_switch::nyquist_for_current;
use crate::dsp::ultrasonic::HEARING_LIMIT_HZ;
use crate::state::store_fields::*;
use crate::state::{AppState, OutputSnap};
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;

// Measures are in viewBox units.

pub(super) const VB_W: f64 = 330.0;
pub(super) const VB_H: f64 = 232.0;
pub(super) const TOP: f64 = 18.0;
pub(super) const BOT: f64 = 208.0;
pub(super) const IN_X: f64 = 50.0;
pub(super) const IN_W: f64 = 24.0;
pub(super) const OUT_X: f64 = 198.0;
pub(super) const OUT_W: f64 = 56.0;

/// The pointer has to rest this long during a drag before the settings are
/// written (and the spectrogram and playback follow).
const COMMIT_IDLE_MS: i32 = 140;

/// Tops the heard axis can have above [`HEARING_LIMIT_HZ`], in Hz. The
/// smallest that leaves room above the heard band is used.
const HIGH_TOPS: [f64; 4] = [50_000.0, 100_000.0, 200_000.0, 500_000.0];

pub(super) fn y_of(hz: f64, top_hz: f64) -> f64 {
    BOT - (hz / top_hz.max(1.0)).clamp(0.0, 1.0) * (BOT - TOP)
}

/// The top of the heard axis for a band heard up to `heard_hi`: what people
/// can hear, 0 to 20 kHz, whenever the band is inside it. With a scale that
/// followed the band, a band moved up could be drawn lower than before.
pub(super) fn heard_top_for(heard_hi: f64) -> f64 {
    if heard_hi <= HEARING_LIMIT_HZ + 50.0 {
        return HEARING_LIMIT_HZ;
    }
    HIGH_TOPS
        .into_iter()
        .find(|top| heard_hi <= top * 0.9)
        .unwrap_or(HIGH_TOPS[HIGH_TOPS.len() - 1])
}

/// "5.0 kHz", or "800 Hz" under 1 kHz.
pub(super) fn freq_label(hz: f64) -> String {
    if hz < 995.0 {
        format!("{:.0}\u{00A0}Hz", (hz / 10.0).round() * 10.0)
    } else {
        format!("{:.1}\u{00A0}kHz", hz / 1000.0)
    }
}

/// A whole number of kHz without decimals, others with one: "40", "37.5".
pub(super) fn khz_number(hz: f64) -> String {
    let khz = hz / 1000.0;
    if (khz - khz.round()).abs() < 0.05 {
        format!("{:.0}", khz)
    } else {
        format!("{khz:.1}")
    }
}

/// The ribbon from a band of the recording column to a band of the heard
/// column: an S-curve along each edge.
pub(super) fn ribbon_path(in_lo_y: f64, in_hi_y: f64, out_lo_y: f64, out_hi_y: f64) -> String {
    let (x0, x1) = (IN_X + IN_W, OUT_X);
    let m = (x0 + x1) / 2.0;
    format!(
        "M{x0},{in_hi_y:.1} C{m},{in_hi_y:.1} {m},{out_hi_y:.1} {x1},{out_hi_y:.1} \
         L{x1},{out_lo_y:.1} C{m},{out_lo_y:.1} {m},{in_lo_y:.1} {x0},{in_lo_y:.1} Z"
    )
}

/// Follow the pointer until it is released: `on_move` gets each clientY,
/// `on_end` runs once at release or cancel, or when `on_move` returns false.
fn drag_on_window(on_move: impl Fn(f64) -> bool + 'static, on_end: impl Fn() + 'static) {
    type Listener = Rc<RefCell<Option<Closure<dyn FnMut(web_sys::PointerEvent)>>>>;
    let Some(win) = web_sys::window() else {
        return;
    };
    let move_slot: Listener = Rc::new(RefCell::new(None));
    let end_slot: Listener = Rc::new(RefCell::new(None));
    let (win2, move_slot2, end_slot2) = (win.clone(), move_slot.clone(), end_slot.clone());
    let end = Rc::new(move || {
        if let Some(m) = move_slot2.borrow_mut().take() {
            let _ = win2.remove_event_listener_with_callback("pointermove", m.as_ref().unchecked_ref());
        }
        if let Some(u) = end_slot2.borrow_mut().take() {
            for name in ["pointerup", "pointercancel"] {
                let _ = win2.remove_event_listener_with_callback(name, u.as_ref().unchecked_ref());
            }
            on_end();
        }
    });
    let end_on_move = end.clone();
    let move_cb = Closure::<dyn FnMut(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
        if !on_move(e.client_y() as f64) {
            end_on_move();
        }
    });
    let end_cb = Closure::<dyn FnMut(web_sys::PointerEvent)>::new(move |_: web_sys::PointerEvent| end());
    let _ = win.add_event_listener_with_callback("pointermove", move_cb.as_ref().unchecked_ref());
    for name in ["pointerup", "pointercancel"] {
        let _ = win.add_event_listener_with_callback(name, end_cb.as_ref().unchecked_ref());
    }
    *move_slot.borrow_mut() = Some(move_cb);
    *end_slot.borrow_mut() = Some(end_cb);
}

/// A setting that is changed by dragging in a diagram.
///
/// A drag does not write the playback settings on every pointer move. The
/// diagram follows the pointer from a draft value; the settings are written
/// when the pointer rests for [`COMMIT_IDLE_MS`] and when it is released.
/// Each write redraws every XForm tile, so writing on every move would blank
/// the spectrogram for the whole drag.
#[derive(Clone, Copy)]
pub(super) struct Draft<T: Send + Sync + 'static> {
    value: RwSignal<Option<T>>,
    dragging: RwSignal<bool>,
}

impl<T: Copy + PartialEq + Send + Sync + 'static> Draft<T> {
    pub(super) fn new() -> Self {
        Self {
            value: RwSignal::new(None),
            dragging: RwSignal::new(false),
        }
    }

    /// The value under the pointer during a drag, and `set` otherwise.
    pub(super) fn or(self, set: T) -> T {
        self.value.get().unwrap_or(set)
    }

    /// The top of the heard axis for a band heard up to `heard_hi`. It stays
    /// as it is during a drag, so that the handle stays under the pointer.
    pub(super) fn heard_top(self, heard_hi: impl Fn() -> f64 + Send + Sync + 'static) -> Memo<f64> {
        Memo::new(move |prev: Option<&f64>| match prev {
            Some(prev) if self.dragging.get() => *prev,
            _ => heard_top_for(heard_hi()),
        })
    }

    /// Follow the pointer until it is released. `to_value` gives the value
    /// for a clientY and `commit` writes it. `commit` also runs from a timer,
    /// when the panel and its signals may have gone.
    pub(super) fn drag(
        self,
        state: AppState,
        to_value: impl Fn(f64) -> T + 'static,
        commit: impl Fn(T) + Copy + 'static,
    ) {
        self.dragging.set(true);
        begin_preview(&state);
        let moves = Rc::new(Cell::new(0u32));
        let moves_end = moves.clone();
        // `to_value` maps the pointer with what was playing when the drag
        // began: live audio or a recording (`heard_map::played_map`). When
        // live listening starts or stops, the drag ends with the last value,
        // the one under the pointer in the picture the user was looking at.
        let live = crate::heard_map::hearing_live_untracked(state);
        let on_move = move |client_y: f64| {
            if state.mic.listening().try_get_untracked() != Some(live) {
                return false;
            }
            let value = to_value(client_y);
            if self.value.try_set(Some(value)).is_some() {
                return false; // the panel closed
            }
            let n = moves.get().wrapping_add(1);
            moves.set(n);
            let moves = moves.clone();
            spawn_local(async move {
                crate::web_util::sleep_ms(COMMIT_IDLE_MS).await;
                if moves.get() == n {
                    commit(value);
                }
            });
            true
        };
        let on_end = move || {
            moves_end.set(moves_end.get().wrapping_add(1));
            if let Some(Some(value)) = self.value.try_get_untracked() {
                commit(value);
            }
            self.value.try_set(None);
            self.dragging.try_set(false);
            end_preview(&state);
        };
        drag_on_window(on_move, on_end);
    }
}

/// Half the sample rate of the open recording.
pub(super) fn nyquist_memo(state: AppState) -> Memo<f64> {
    Memo::new(move |_| {
        let _ = state.library.current_index().get();
        state.library.files().track();
        // While listening, the input's rate (`nyquist_for_current`).
        state.mic.listening().track();
        state.mic.sample_rate().track();
        nyquist_for_current(state).max(1_000.0)
    })
}

/// "÷10", or "×2" when the heard frequencies are higher.
pub(super) fn scale_text(scale: f64) -> String {
    if scale > 1.0 {
        format!("\u{00d7}{}", crate::factor::number(scale))
    } else {
        format!("\u{00f7}{}", crate::factor::number(1.0 / scale.max(1e-9)))
    }
}

/// "then ÷2": what the pitch shift and time expansion added to the mode do
/// to its output. None when they change nothing. Every diagram says "then".
pub(super) fn after_text(scale: f64) -> Option<String> {
    ((scale - 1.0).abs() > 1e-9).then(|| format!("then {}", scale_text(scale)))
}

/// Hz of the heard axis at a clientY, for a diagram whose wrapper is `el`.
pub(super) fn heard_hz_at(el: &web_sys::HtmlElement, top_hz: f64) -> impl Fn(f64) -> f64 + Copy {
    let rect = el.get_bounding_client_rect();
    let per_px = VB_H / rect.height().max(1.0);
    let top_px = rect.top();
    move |client_y: f64| {
        let y = (client_y - top_px) * per_px;
        ((BOT - y) / (BOT - TOP)).clamp(0.0, 1.0) * top_hz
    }
}

/// Column headings, the two columns' frames and their tick labels.
pub(super) fn axes_view(nyquist: Signal<f64>, top: Signal<f64>) -> impl IntoView {
    let in_ticks = move || {
        let nyq = nyquist.get();
        let step = [5_000.0, 10_000.0, 25_000.0, 50_000.0, 100_000.0]
            .into_iter()
            .find(|s| nyq / s <= 4.5)
            .unwrap_or(100_000.0);
        let mut ticks = vec![];
        let mut hz = 0.0;
        while hz < nyq * 0.9 {
            ticks.push(hz);
            hz += step;
        }
        ticks.push(nyq);
        ticks
            .into_iter()
            .map(|hz| {
                let y = y_of(hz, nyq);
                view! {
                    <line x1=IN_X - 4.0 x2=IN_X y1=y y2=y stroke="#555"/>
                    <text class="fine-out-tick" x=IN_X - 7.0 y=y + 3.0 text-anchor="end">{khz_number(hz)}</text>
                }
            })
            .collect::<Vec<_>>()
    };
    let out_ticks = move || {
        let top = top.get();
        let parts = if (top - 20_000.0).abs() < 1.0 { 4 } else { 5 };
        (0..=parts)
            .map(|i| {
                let hz = top * i as f64 / parts as f64;
                let y = y_of(hz, top);
                view! {
                    <line x1=OUT_X x2=OUT_X + OUT_W y1=y y2=y stroke="#2c2c2c"/>
                    <line x1=OUT_X + OUT_W x2=OUT_X + OUT_W + 4.0 y1=y y2=y stroke="#555"/>
                    <text class="fine-out-tick" x=OUT_X + OUT_W + 8.0 y=y + 3.0>{khz_number(hz)}</text>
                }
            })
            .collect::<Vec<_>>()
    };
    // The part of the heard column that is too high to hear.
    let inaudible = move || {
        let top = top.get();
        (top > HEARING_LIMIT_HZ).then(|| {
            view! {
                <rect class="fine-out-inaudible" x=OUT_X y=TOP width=OUT_W height=y_of(HEARING_LIMIT_HZ, top) - TOP/>
                <text class="fine-out-warning" x=OUT_X + OUT_W + 28.0 y=TOP + 3.0>"Too high"</text>
                <text class="fine-out-warning" x=OUT_X + OUT_W + 28.0 y=TOP + 14.0>"to hear"</text>
            }
        })
    };
    view! {
        <text class="fine-out-col" x=IN_X + IN_W / 2.0 y="10" text-anchor="middle">"RECORDING"</text>
        <text class="fine-out-col" x=OUT_X + OUT_W / 2.0 y="10" text-anchor="middle">"HEARD"</text>
        <rect x=IN_X y=TOP width=IN_W height=BOT - TOP fill="#1f1f1f" stroke="#333"/>
        <rect x=OUT_X y=TOP width=OUT_W height=BOT - TOP fill="#1f1f1f" stroke="#333"/>
        {inaudible}
        {in_ticks}
        {out_ticks}
        <text class="fine-out-tick" x=IN_X - 7.0 y=VB_H - 6.0 text-anchor="end">"kHz"</text>
        <text class="fine-out-tick" x=OUT_X + OUT_W + 8.0 y=VB_H - 6.0>"kHz"</text>
    }
}

/// The Snap setting. `options` are (value, label) pairs; a setting that is
/// not among them shows as the last one (HET has one snap for both of the
/// factor snaps).
pub(super) fn snap_select(state: AppState, options: &'static [(OutputSnap, &'static str)]) -> impl IntoView {
    let shown = move || {
        let snap = state.viewmode.output_snap().get();
        options
            .iter()
            .find(|(s, _)| *s == snap)
            .unwrap_or(&options[options.len() - 1])
            .1
    };
    let on_change = move |ev: web_sys::Event| {
        let value = event_target_value(&ev);
        if let Some((snap, _)) = options.iter().find(|(_, label)| *label == value) {
            state.viewmode.output_snap().set(*snap);
        }
    };
    view! {
        <label class="fine-out-snap">
            "Snap"
            <select on:change=on_change>
                // `selected` on the option, not `value` on the select: the
                // select's value is set before its options exist.
                {options.iter().map(|(_, label)| view! {
                    <option value=*label selected=move || shown() == *label>{*label}</option>
                }).collect::<Vec<_>>()}
            </select>
        </label>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_heard_axis_is_what_people_can_hear_or_has_room_above_the_band() {
        assert_eq!(heard_top_for(500.0), 20_000.0);
        assert_eq!(heard_top_for(20_000.0), 20_000.0);
        assert_eq!(heard_top_for(21_000.0), 50_000.0);
        assert_eq!(heard_top_for(46_000.0), 100_000.0);
        assert_eq!(heard_top_for(1e9), 500_000.0);
    }

    #[test]
    fn what_is_added_to_the_mode_is_named_when_it_changes_something() {
        assert_eq!(after_text(1.0), None);
        assert_eq!(after_text(0.5).unwrap(), "then \u{00f7}2");
        assert_eq!(after_text(2.0).unwrap(), "then \u{00d7}2");
    }
}
