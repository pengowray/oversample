//! Shift+click and Shift+drag on a selection or a frequency band: the edge
//! nearest the pointer moves to the pointer, and the opposite edge stays
//! where it is. So a press outside makes the selection larger, and a press
//! inside makes it smaller.

use crate::components::axis_drag::freq_snap;
use crate::state::store_fields::*;
use crate::state::{ActiveFocus, AppState, Selection};
use leptos::prelude::*;

/// The shortest selection, in seconds, that a press can leave. The same
/// limit as for a newly dragged selection.
const MIN_SECS: f64 = 0.0001;
/// The narrowest band, in Hz, that the frequency strip sets.
const MIN_BAND_HZ: f64 = 500.0;

/// Which edges of a selection a Shift+press moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SelectionExtend {
    from: Selection,
    /// The time edge that stays, when the other one moves.
    time_anchor: Option<f64>,
    /// The frequency edge that stays, when the other one moves.
    freq_anchor: Option<f64>,
}

/// The edge of `lo..hi` that is farther from `x`.
pub fn far_edge(lo: f64, hi: f64, x: f64) -> f64 {
    if (x - lo).abs() < (x - hi).abs() {
        hi
    } else {
        lo
    }
}

impl SelectionExtend {
    /// For a press at time `t`, with the frequencies left as they are.
    pub fn time_only(sel: Selection, t: f64) -> Self {
        SelectionExtend {
            from: sel,
            time_anchor: Some(far_edge(sel.time_start, sel.time_end, t)),
            freq_anchor: None,
        }
    }

    /// For a press at `(t, f)`. Outside the selection, the edges that the
    /// point is past move. Inside it, only the edge nearest on screen moves;
    /// `px_per_sec` and `px_per_hz` give the distances on screen.
    pub fn at_point(sel: Selection, t: f64, f: f64, px_per_sec: f64, px_per_hz: f64) -> Self {
        let (Some(lo), Some(hi)) = (sel.freq_low, sel.freq_high) else {
            return Self::time_only(sel, t);
        };
        let past_time = t < sel.time_start || t > sel.time_end;
        let past_freq = f < lo || f > hi;
        let (move_time, move_freq) = if past_time || past_freq {
            (past_time, past_freq)
        } else {
            let time_px = (t - sel.time_start).min(sel.time_end - t) * px_per_sec;
            let freq_px = (f - lo).min(hi - f) * px_per_hz;
            (time_px <= freq_px, time_px > freq_px)
        };
        SelectionExtend {
            from: sel,
            time_anchor: move_time.then(|| far_edge(sel.time_start, sel.time_end, t)),
            freq_anchor: move_freq.then(|| far_edge(lo, hi, f)),
        }
    }

    /// The selection with the pointer at `(t, f)`. An edge dragged past the
    /// edge that stays comes out on its other side. An edge that would leave
    /// no length or no height stays where it was.
    pub fn to(&self, t: f64, f: f64) -> Selection {
        let mut sel = self.from;
        if let Some(anchor) = self.time_anchor.filter(|a| (t - a).abs() > MIN_SECS) {
            sel.time_start = anchor.min(t);
            sel.time_end = anchor.max(t);
        }
        if let Some(anchor) = self.freq_anchor.filter(|a| (f - a).abs() > 0.0) {
            sel.freq_low = Some(anchor.min(f));
            sel.freq_high = Some(anchor.max(f));
        }
        sel
    }
}

/// The selection that a Shift+press changes: `None` without Shift, for a
/// finger, or when nothing is selected.
pub fn selection_for_press(state: AppState, ev: &web_sys::PointerEvent) -> Option<Selection> {
    if !ev.shift_key() || ev.pointer_type() == "touch" {
        return None;
    }
    state.interaction.selection().get_untracked()
}

/// Shows the selection as the pointer moves.
pub fn show(state: AppState, sel: Selection) {
    if state.interaction.selection().get_untracked() != Some(sel) {
        state.interaction.selection().set(Some(sel));
    }
    let focus = Some(ActiveFocus::TransientSelection);
    if state.interaction.active_focus().get_untracked() != focus {
        state.interaction.active_focus().set(focus);
    }
}

/// The band on the frequency strip with its moving edge at `freq`, rounded
/// to the strip's 1 or 5 kHz steps and kept inside 0..`max_freq`. `None`
/// when that is narrower than the strip allows.
pub fn strip_band(anchor: f64, freq: f64, max_freq: f64) -> Option<(f64, f64)> {
    let step = freq_snap(freq, false);
    let edge = ((freq / step).round() * step).min(max_freq).max(0.0);
    ((edge - anchor).abs() > MIN_BAND_HZ).then(|| (anchor.min(edge), anchor.max(edge)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region() -> Selection {
        Selection {
            time_start: 1.0,
            time_end: 2.0,
            freq_low: Some(30_000.0),
            freq_high: Some(50_000.0),
        }
    }

    /// 1000 px for a second and 10 px for a kHz.
    fn press(t: f64, f: f64) -> Selection {
        SelectionExtend::at_point(region(), t, f, 1000.0, 0.01).to(t, f)
    }

    #[test]
    fn a_press_outside_moves_only_the_edges_it_is_past() {
        assert_eq!(
            press(3.0, 40_000.0),
            Selection {
                time_end: 3.0,
                ..region()
            }
        );
        assert_eq!(
            press(0.5, 40_000.0),
            Selection {
                time_start: 0.5,
                ..region()
            }
        );
        assert_eq!(
            press(1.5, 60_000.0),
            Selection {
                freq_high: Some(60_000.0),
                ..region()
            }
        );
        assert_eq!(
            press(0.5, 20_000.0),
            Selection {
                time_start: 0.5,
                freq_low: Some(20_000.0),
                ..region()
            }
        );
    }

    #[test]
    fn a_press_inside_moves_the_edge_nearest_on_screen() {
        // 50 px from the end, 100 px from the top and bottom.
        assert_eq!(
            press(1.95, 40_000.0),
            Selection {
                time_end: 1.95,
                ..region()
            }
        );
        // 500 px from both ends, 20 px from the bottom.
        assert_eq!(
            press(1.5, 32_000.0),
            Selection {
                freq_low: Some(32_000.0),
                ..region()
            }
        );
    }

    #[test]
    fn a_time_selection_stays_a_time_selection() {
        let sel = Selection {
            freq_low: None,
            freq_high: None,
            ..region()
        };
        let grown = SelectionExtend::at_point(sel, 3.0, 9_000.0, 1000.0, 0.01).to(3.0, 9_000.0);
        assert_eq!(
            grown,
            Selection {
                time_end: 3.0,
                ..sel
            }
        );
    }

    #[test]
    fn a_drag_past_the_edge_that_stays_turns_the_selection_over() {
        let e = SelectionExtend::time_only(region(), 1.9);
        let turned = e.to(0.25, 0.0);
        assert_eq!((turned.time_start, turned.time_end), (0.25, 1.0));
        assert_eq!(e.to(1.0, 0.0), region());
    }

    #[test]
    fn the_strip_moves_one_edge_of_the_band_and_keeps_the_other_exact() {
        assert_eq!(
            strip_band(22_300.0, 46_000.0, 96_000.0),
            Some((22_300.0, 45_000.0))
        );
        assert_eq!(
            strip_band(46_000.0, 18_700.0, 96_000.0),
            Some((19_000.0, 46_000.0))
        );
        assert_eq!(
            strip_band(10_000.0, 24_000.0, 22_050.0),
            Some((10_000.0, 22_050.0))
        );
        assert_eq!(strip_band(45_100.0, 44_000.0, 96_000.0), None);
    }
}
