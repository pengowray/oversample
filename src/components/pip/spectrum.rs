//! The power spectrum box: level against frequency for 50 ms of sound at the
//! moment shown (`pip::focus`), and the highest level at each frequency over
//! the last 2 s. Drawn by `js/pip-charts.js`.

use super::{every, Frame, PipFrame};
use crate::dsp::moment_spectrum::{self, MomentSpectrum};
use crate::format_time::format_time_display;
use crate::format_units::khz;
use crate::pip::focus::{band, visible_range, Focus, SoundKey, Why};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use wasm_bindgen::JsValue;

/// Ten times a second: ECharts takes a few ms for each picture.
const TICK_MS: i32 = 100;
/// Length of sound in the "Now" line.
const NOW_S: f64 = 0.05;
/// How far back the highest levels go.
const RECENT_S: f64 = 2.0;
/// Most new sound read at once. A longer way on is a jump.
const MOST_S: f64 = 0.5;
/// Levels below this frequency are left out: a recording's DC offset is
/// there, often louder than any sound.
const LOWEST_HZ: f64 = 300.0;
/// Points in a line: about one for each CSS px of a large box.
const POINTS: usize = 400;

/// What the box remembers between pictures.
#[derive(Default)]
struct Shown {
    key: Option<SoundKey>,
    /// The time of the last picture, in the sound and in the main view.
    at_s: f64,
    view_at_s: f64,
    khz: (f64, f64),
    /// Where the loudest frequency is looked for, Hz, and whether that is
    /// the HFR band.
    band: ((f32, f32), bool),
    /// The sound goes on: the picture has 2 s of highest levels.
    going: bool,
    db: Option<(f64, f64)>,
    /// The highest levels of each stretch read in the last 2 s, with its end.
    recent: VecDeque<(f64, Vec<f32>)>,
}

#[component]
pub(super) fn SpectrumBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    // Hz, dB, and whether it is the loudest of the HFR band only.
    let peak = RwSignal::new(None::<(f64, f32, bool)>);
    let at = RwSignal::new(None::<f64>);
    let shown = Rc::new(RefCell::new(Shown::default()));
    every(TICK_MS, move || {
        let shown = shown.clone();
        async move {
            let Some(focus) = Focus::now(state) else {
                return;
            };
            let mut s = shown.take();
            let new = s.step(state, &focus).await;
            if let (Some(new), Some(el)) = (new, chart_ref.try_get_untracked().flatten()) {
                let json = s.chart(&new);
                crate::web_util::call_js(
                    "oversamplePipCharts",
                    "spectrum",
                    &[&JsValue::from(el), &JsValue::from_str(&json)],
                );
                let (band, hfr) = s.band;
                let _ = peak.try_set(loudest(&new, band).map(|(hz, db)| (hz, db, hfr)));
                let _ = at.try_set(Some(s.view_at_s));
            }
            shown.replace(s);
        }
    });
    on_cleanup(move || {
        if let Some(el) = chart_ref.try_get_untracked().flatten() {
            crate::web_util::call_js("oversamplePipCharts", "dispose", &[&JsValue::from(el)]);
        }
    });
    let when = Signal::derive(move || {
        at.get()
            .map_or(String::new(), |t| format_time_display(t, 2))
    });
    view! {
        <PipFrame frame=frame detail=when>
            <div class="pip-chart" node_ref=chart_ref></div>
            <div class="pip-text">
                <div class="pip-facts">{move || peak.get().map(|(hz, db, hfr)| {
                    // Every sample 0: no frequency is the loudest.
                    if db <= moment_spectrum::SILENT_DB {
                        let text = if hfr { "No sound in the HFR band" } else { "No sound" };
                        return text.to_string();
                    }
                    let what = if hfr { "Loudest in the HFR band:" } else { "Loudest at" };
                    format!("{what} {}, {}\u{a0}dB", khz(hz as i64, 1), minus(db))
                })}</div>
            </div>
        </PipFrame>
    }
}

/// A level without decimals, with a minus sign.
fn minus(db: f32) -> String {
    format!("{db:.0}").replace('-', "\u{2212}")
}

/// The loudest frequency from `lo` to `hi` Hz.
fn loudest(s: &MomentSpectrum, (lo, hi): (f32, f32)) -> Option<(f64, f32)> {
    s.mean_db
        .iter()
        .enumerate()
        .map(|(i, &db)| (i as f64 * s.step_hz, db))
        .filter(|(hz, _)| (f64::from(lo)..=f64::from(hi)).contains(hz))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// The dB range for levels from `low` to `high`, in tens: `before` while the
/// levels are in it and use enough of it, so the scale stays put.
fn db_range(before: Option<(f64, f64)>, low: f64, high: f64) -> (f64, f64) {
    if let Some((a, b)) = before {
        if high <= b && high > b - 25.0 && low >= a - 5.0 && low < a + 30.0 {
            return (a, b);
        }
    }
    let top = ((high + 4.0) / 10.0).ceil() * 10.0;
    let bottom = ((low - 3.0) / 10.0).floor() * 10.0;
    (bottom.clamp(top - 120.0, top - 40.0), top)
}

impl Shown {
    /// The spectrum at the focus, or `None` when the picture stays.
    async fn step(&mut self, state: AppState, focus: &Focus) -> Option<MomentSpectrum> {
        let going = matches!(focus.why, Why::Playing | Why::Live);
        let rate = focus.key.rate;
        let same_sound = self.key == Some(focus.key);
        let khz = view_khz(state, rate);
        let band = (
            band(state, rate),
            state.viewmode.hfr_enabled().get_untracked(),
        );
        // With no pointer the moment last shown stays while it is in view.
        let kept = same_sound
            && focus.why == Why::Rest
            && visible_range(state).is_some_and(|(a, b)| (a..=b).contains(&self.view_at_s));
        let at_s = if kept { self.at_s } else { focus.at_s };
        if same_sound && !going && khz == self.khz && band == self.band && at_s == self.at_s {
            return None;
        }
        let on = at_s - self.at_s;
        if same_sound && going && on == 0.0 {
            return None;
        }
        if !(same_sound && going && (0.0..MOST_S).contains(&on)) {
            self.recent.clear();
        }
        // All the sound since the last picture, so no call is left out of
        // the highest levels.
        let (from, to) = match focus.why {
            Why::Pointer | Why::Rest => (at_s - NOW_S / 2.0, at_s + NOW_S / 2.0),
            _ if self.recent.is_empty() => (at_s - NOW_S, at_s),
            _ => (self.at_s.min(at_s - NOW_S), at_s),
        };
        let (start, end) = (focus.sample(from), focus.sample(to));
        let samples = focus
            .read(state, start, end.saturating_sub(start) as usize)
            .await?;
        let new = moment_spectrum::of(&samples, rate, (NOW_S * f64::from(rate)) as usize)?;
        self.key = Some(focus.key);
        self.at_s = at_s;
        self.view_at_s = at_s + focus.view_offset_s;
        self.khz = khz;
        self.band = band;
        self.going = going;
        self.recent.push_back((at_s, new.max_db.clone()));
        while self
            .recent
            .front()
            .is_some_and(|(t, _)| *t < at_s - RECENT_S)
        {
            self.recent.pop_front();
        }
        Some(new)
    }

    /// What `js/pip-charts.js` draws.
    fn chart(&mut self, new: &MomentSpectrum) -> String {
        let (lo, hi) = self.khz;
        let bin = |khz: f64| (khz * 1000.0 / new.step_hz).round() as usize;
        let first = bin(lo).max((LOWEST_HZ / new.step_hz).ceil() as usize);
        let last = bin(hi).min(new.mean_db.len().saturating_sub(1));
        let highest: Vec<f32> = (first..=last.max(first))
            .map(|i| {
                self.recent
                    .iter()
                    .filter_map(|(_, db)| db.get(i))
                    .fold(f32::MIN, |a, &b| a.max(b))
            })
            .collect();
        let now = new.mean_db.get(first..=last).unwrap_or_default();
        let group = highest.len().div_ceil(POINTS).max(1);
        let points = |db: &[f32]| -> Vec<(f64, f64)> {
            db.chunks(group)
                .enumerate()
                .map(|(i, c)| {
                    let mid = first as f64 + (i * group) as f64 + (c.len() - 1) as f64 / 2.0;
                    let top = c.iter().copied().fold(f32::MIN, f32::max);
                    (
                        (mid * new.step_hz / 10.0).round() / 100.0,
                        f64::from((top * 10.0).round() / 10.0),
                    )
                })
                .collect()
        };
        let mut sorted = now.to_vec();
        sorted.sort_unstable_by(f32::total_cmp);
        let low = sorted.get(sorted.len() / 10).copied().unwrap_or(-100.0);
        let high = highest.iter().copied().fold(-100.0, f32::max);
        let db = db_range(self.db, f64::from(low), f64::from(high));
        self.db = Some(db);
        serde_json::json!({
            "now": points(now),
            "recent": points(&highest),
            // Paused, only the 50 ms at the moment shown are read.
            "names": if self.going { ["Peaks, last 2 s", "Now"] } else { ["Highest", "Average"] },
            "khz": [lo, hi],
            "db": [db.0, db.1],
        })
        .to_string()
    }
}

/// The main view's frequency range, kHz.
fn view_khz(state: AppState, rate: u32) -> (f64, f64) {
    let top = f64::from(rate) / 2.0;
    let lo = state.view.min_display_freq().get_untracked().unwrap_or(0.0);
    let hi = state.view.max_display_freq().get_untracked().unwrap_or(top);
    let hi = hi.min(top);
    if hi - lo < 100.0 {
        return (0.0, top / 1000.0);
    }
    (lo / 1000.0, hi / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_db_scale_stays_for_small_changes() {
        let a = db_range(None, -92.0, -31.0);
        assert_eq!(a, (-100.0, -20.0));
        assert_eq!(db_range(Some(a), -85.0, -40.0), a);
        // Louder than the top, and much quieter.
        assert_eq!(db_range(Some(a), -92.0, -10.0).1, 0.0);
        assert_eq!(db_range(Some(a), -92.0, -60.0).1, -50.0);
    }
}
