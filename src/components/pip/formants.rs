//! The formants box: the first formant (F1) against the second (F2) of the
//! voice at the moment shown (`pip::focus`), drawn as phoneticians draw
//! vowels: F1 downwards and F2 to the left. A line shows the half second
//! before. Measured with the Voice tab's settings (`voice.settings`).

use super::{Frame, PipFrame};
use crate::dsp::voice::{analyze_voice, VoiceFrame};
use crate::format_time::format_time_display;
use crate::pip::focus::{visible_range, Focus, SoundId, Why};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::VoiceSettings;
use crate::web_util::every;
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsValue;

/// Ten times a second.
const TICK_MS: i32 = 100;
/// Length of the line behind the present vowel.
const TRAIL_S: f64 = 0.5;
/// Read before the line's start: the loudest frame there sets what counts as
/// silence.
const BEFORE_S: f64 = 0.4;
/// Read after the moment shown, in recordings: the measurement's window.
const AFTER_S: f64 = 0.05;
/// Read again before the new sound while it goes on: the pitch path needs some
/// frames to settle.
const OVERLAP_S: f64 = 0.15;
/// A longer way on than this is a jump, not the same sound going on.
const MOST_S: f64 = 0.4;
/// The values shown are the middle ones of the frames this close to the
/// moment.
const NEAR_S: f64 = 0.03;

/// The voice at one moment, Hz.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Vowel {
    f0: Option<f32>,
    /// F1 to F4, as many as were found. Empty when there is no voice.
    formants: Vec<f32>,
    /// (F1, F2) of the frames up to the moment, oldest first. Empty when
    /// there is no voice at the moment.
    trail: Vec<(f32, f32)>,
}

fn middle(mut v: Vec<f32>) -> Option<f32> {
    v.sort_unstable_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The voice at `at_s` in `frames`.
fn vowel_at(frames: &[VoiceFrame], at_s: f64) -> Vowel {
    let near: Vec<_> = frames
        .iter()
        .filter(|f| (f.time_s - at_s).abs() <= NEAR_S)
        .collect();
    let formants = (0..4)
        .map_while(|k| {
            let found: Vec<f32> = near
                .iter()
                .filter_map(|f| f.formants.get(k))
                .map(|f| f.freq_hz)
                .collect();
            // In one frame of several it may be a wrong one.
            (found.len() * 2 >= near.len()).then(|| middle(found))?
        })
        .collect::<Vec<_>>();
    if formants.is_empty() {
        return Vowel::default();
    }
    Vowel {
        f0: middle(near.iter().filter_map(|f| f.f0_hz).collect()),
        formants,
        trail: frames
            .iter()
            .filter(|f| (at_s - TRAIL_S..=at_s).contains(&f.time_s))
            .filter_map(|f| Some((f.formants.first()?.freq_hz, f.formants.get(1)?.freq_hz)))
            .collect(),
    }
}

/// A value in the text under the chart, and the colour of the dot before it.
pub(super) type Fact = (Option<&'static str>, String);

/// Shown in place of the values.
pub(super) const NO_VOICE: &str = "No voice detected";
/// The same, with a voice setting that has no formants ("Bird").
pub(super) const NO_FORMANTS: &str = "Formants are off in the Voice tab";

impl Vowel {
    /// F1 to F4 in the colours of the marks on the spectrogram, and the
    /// pitch. Empty when there is no voice.
    pub(super) fn facts(&self) -> Vec<Fact> {
        if self.formants.is_empty() {
            return Vec::new();
        }
        self.formants
            .iter()
            .zip(crate::canvas::voice_marks::formant_colors())
            .enumerate()
            .map(|(k, (hz, colour))| (Some(colour), format!("F{} {hz:.0}", k + 1)))
            .chain(self.f0.map(|hz| (None, format!("Pitch {hz:.0}\u{a0}Hz"))))
            .collect()
    }

    /// What `js/pip-charts.js` draws.
    pub(super) fn chart(&self, settings: VoiceSettings) -> String {
        serde_json::json!({
            "now": self.formants.get(..2),
            "trail": self.trail,
            // Speech has F1 up to about 1.2 kHz and F2 up to about 3.2 kHz;
            // other voices in proportion, as the Voice tab's settings are.
            "f1": 1200.0 * settings.formant_scale(),
            "f2": 3200.0 * settings.formant_scale(),
        })
        .to_string()
    }
}

/// What has been measured of the sound, up to the moment last shown.
#[derive(Default)]
pub(super) struct Measured {
    last: Option<(SoundId, f64, VoiceSettings)>,
    moment_s: f64,
    /// Times are the sound's own.
    frames: Vec<VoiceFrame>,
}

impl Measured {
    /// The voice at the focus and its time, or `None` when the picture stays.
    pub(super) async fn step(
        &mut self,
        state: AppState,
        focus: &Focus,
        settings: VoiceSettings,
    ) -> Option<(Vowel, f64)> {
        let (sound, rate) = (focus.sound(), focus.key.rate);
        let after = if focus.why == Why::Live { 0.0 } else { AFTER_S };
        // Live, the newest frame with a whole window is this much back.
        let moment = if focus.why == Why::Live {
            focus.at_s - AFTER_S
        } else {
            focus.at_s
        };
        let from = moment - TRAIL_S - BEFORE_S;
        // While the sound goes on, only what is new is measured.
        let goes_on = matches!(focus.why, Why::Playing | Why::Live)
            && self
                .last
                .as_ref()
                .is_some_and(|(s, _, c)| *s == sound && *c == settings)
            && (0.0..MOST_S).contains(&(moment - self.moment_s));
        let keep_to = if goes_on { self.moment_s } else { f64::MIN };
        self.frames.retain(|f| (from..keep_to).contains(&f.time_s));
        let start = focus.sample(from.max(keep_to - OVERLAP_S));
        let end = focus.sample(focus.at_s + after);
        let samples = focus
            .read(state, start, end.saturating_sub(start) as usize)
            .await?;
        let mut params = settings.params();
        params.reference_level_db = self
            .frames
            .iter()
            .map(|f| f.level_db)
            .max_by(f32::total_cmp);
        let start_s = start as f64 / f64::from(rate);
        self.frames.extend(
            analyze_voice(&samples, rate, &params)
                .frames
                .into_iter()
                .map(|mut f| {
                    f.time_s += start_s;
                    f
                })
                .filter(|f| f.time_s >= keep_to),
        );
        self.last = Some((sound, focus.at_s, settings));
        self.moment_s = moment;
        Some((vowel_at(&self.frames, moment), moment))
    }
}

#[component]
pub(super) fn FormantsBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    let vowel = RwSignal::new(None::<Vowel>);
    let at = RwSignal::new(None::<f64>);
    let measured = Rc::new(RefCell::new(Measured::default()));
    every(TICK_MS, move || {
        let measured = measured.clone();
        async move {
            let Some(focus) = Focus::now(state) else {
                return;
            };
            let settings = state.voice.settings().get_untracked();
            let sound = focus.sound();
            let last = measured.borrow().last.clone();
            // With no pointer the moment last shown stays while it is in view.
            let kept = focus.why == Why::Rest
                && (last.as_ref()).is_some_and(|(s, _, c)| *s == sound && *c == settings)
                && at
                    .try_get_untracked()
                    .flatten()
                    .zip(visible_range(state))
                    .is_some_and(|(t, (a, b))| (a..=b).contains(&t));
            if kept || last == Some((sound, focus.at_s, settings)) {
                return;
            }
            // Out of the cell while awaiting: a step never runs beside
            // another, so nothing else looks for it.
            let mut m = measured.take();
            let new = m.step(state, &focus, settings).await;
            measured.replace(m);
            let Some((now, moment)) = new else {
                return;
            };
            if let Some(el) = chart_ref.try_get_untracked().flatten() {
                crate::web_util::call_js(
                    "oversamplePipCharts",
                    "formants",
                    &[&JsValue::from(el), &JsValue::from_str(&now.chart(settings))],
                );
            }
            let _ = vowel.try_set(Some(now));
            let _ = at.try_set(Some(moment + focus.view_offset_s));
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
    let facts = move || {
        if state.voice.settings().get().formants_up_to_hz.is_none() {
            return Some(view! { <span class="pip-muted">{NO_FORMANTS}</span> }.into_any());
        }
        let facts = vowel.get()?.facts();
        if facts.is_empty() {
            return Some(view! { <span class="pip-muted">{NO_VOICE}</span> }.into_any());
        }
        Some(
            facts
                .into_iter()
                .map(|(colour, text)| {
                    view! {
                        <span class="pip-value">
                            {colour.map(|c| view! { <i style:background=c></i> })}
                            {text}
                        </span>
                    }
                })
                .collect_view()
                .into_any(),
        )
    };
    view! {
        <PipFrame frame=frame detail=when>
            <div class="pip-chart" node_ref=chart_ref></div>
            <div class="pip-text">
                <div class="pip-facts pip-values">{facts}</div>
            </div>
        </PipFrame>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::voice::Formant;

    fn frame(time_s: f64, formants: &[f32]) -> VoiceFrame {
        VoiceFrame {
            time_s,
            level_db: -20.0,
            f0_hz: (!formants.is_empty()).then_some(120.0),
            voicing: 0.9,
            hnr_db: Some(15.0),
            formants: formants
                .iter()
                .map(|&freq_hz| Formant {
                    freq_hz,
                    bandwidth_hz: 80.0,
                })
                .collect(),
            centroid_hz: None,
            tilt_db_per_octave: None,
            harmonics: Some(10),
            h1_h2_db: None,
        }
    }

    #[test]
    fn a_vowel_is_the_middle_of_the_frames_near_the_moment() {
        let v = vowel_at(
            &[
                frame(0.2, &[300.0, 2200.0]),
                frame(0.48, &[500.0, 1500.0, 2500.0]),
                frame(0.5, &[510.0, 1510.0]),
                frame(0.52, &[900.0, 1900.0]),
            ],
            0.5,
        );
        // F3 is in one frame of three.
        assert_eq!(v.formants, [510.0, 1510.0]);
        assert_eq!(v.trail.len(), 3);
        assert_eq!(v.f0, Some(120.0));
    }

    #[test]
    fn no_voice_gives_no_formants() {
        let v = vowel_at(
            &[
                frame(0.2, &[300.0, 2200.0]),
                frame(0.49, &[]),
                frame(0.5, &[]),
            ],
            0.5,
        );
        assert!(v.formants.is_empty() && v.trail.is_empty());
    }
}
