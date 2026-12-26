//! The formants box: the first formant (F1) against the second (F2) of the
//! voice at the moment shown (`pip::focus`), drawn as phoneticians draw
//! vowels: F1 downwards and F2 to the left. A line shows the half second
//! before. Measured with the Voice tab's settings (`voice.settings`).
//!
//! A recording's formants are those of the Voice tab and the pitch strip, from
//! the same kept pieces (`VoiceOfPart`). While the piece at the moment shown is
//! not measured yet, and in live sound, the box measures the second around the
//! moment itself.
//!
//! Where there is speech, a second line is the last second's path through the
//! vowels as a small network hears them (`sound_models::Spoken`), with the names
//! of five vowels where they usually are. It goes on where noise hides the
//! formants. In live sound its end is up to half a second behind.

use super::{Frame, PipFrame};
use crate::dsp::speech_sounds::{SoundKind, Timed};
use crate::dsp::voice::{analyze_voice, VoiceFrame, VoiceOfPart, VoicePiece};
use crate::format_time::format_time_display;
use crate::measure::{ahead, now_ms, StripWanted};
use crate::pip::focus::{visible_range, Focus, SoundId, SoundKey, Why};
use crate::region::Sound;
use crate::sound_models::{SpeechHeard, Spoken};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::voice::VoiceSettings;
use crate::web_util::every;
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use wasm_bindgen::JsValue;

/// The chart follows the moment 20 times a second where the pieces are measured.
const TICK_MS: i32 = 50;
/// How often the box measures by itself.
const MEASURE_MS: f64 = 100.0;
/// How often the speech sounds are looked for.
const SPOKEN_MS: i32 = 100;
/// The pieces up to this far from the moment are measured too: in view while
/// nothing plays, and after the play position.
const AROUND_S: f64 = 10.0;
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

/// Length of the path through the vowels.
const PATH_S: f64 = 1.0;
/// A path has at least this many readings: one alone is no movement, and the
/// least sure.
const PATH_READINGS: usize = 2;
/// The frequency of F1 for the most closed vowel and the most open one, and of F2
/// for the front one and the back one: fitted to the app's own formants in clips
/// of people talking (`speech.py places` in `research/small-models/`). For the
/// "Adult speech" setting.
const F1_HZ: (f32, f32) = (350.0, 825.0);
const F2_HZ: (f32, f32) = (2540.0, 1080.0);
/// Vowels by their sound in English words: (name, openness, how far back), as
/// `VOWELS` in `speech.py` has them.
const NAMES: [(&str, f32, f32); 5] = [
    ("ee", 0.0, 0.0),
    ("oo", 0.0, 1.0),
    ("eh", 0.65, 0.0),
    ("aw", 0.65, 1.0),
    ("ah", 1.0, 0.7),
];

/// (F1, F2) in Hz for a place of a vowel. `scale`: how many times higher the
/// formants of this kind of voice are.
fn place_hz(open: f32, back: f32, scale: f32) -> (f32, f32) {
    let between = |(a, b): (f32, f32), t: f32| a * (b / a).powf(t) * scale;
    (between(F1_HZ, open), between(F2_HZ, back))
}

/// The vowels in the [`PATH_S`] before `at_s`: a line for each vowel, oldest
/// first.
fn path_to(sounds: &[Timed], at_s: f64, scale: f32) -> Vec<Vec<(f32, f32)>> {
    let step = 1.0 / SpeechHeard::per_second();
    let mut lines: Vec<(f64, Vec<_>)> = Vec::new();
    for (t, s) in sounds {
        // A reading is about the 20 ms around its time.
        if s.kind != SoundKind::Vowel || !(at_s - PATH_S..=at_s + step / 2.0).contains(t) {
            continue;
        }
        let place = place_hz(s.open, s.back, scale);
        match lines.last_mut() {
            Some((last, line)) if t - *last < 1.5 * step => {
                line.push(place);
                *last = *t;
            }
            _ => lines.push((*t, vec![place])),
        }
    }
    (lines.into_iter())
        .map(|(_, line)| line)
        .filter(|l| l.len() >= PATH_READINGS)
        .collect()
}

/// The voice at one moment, Hz.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Vowel {
    f0: Option<f32>,
    /// F1 to F4, as many as were found. Empty when there is no voice.
    formants: Vec<f32>,
    /// (F1, F2) of the frames up to the moment, oldest first. Empty when
    /// there is no voice at the moment.
    trail: Vec<(f32, f32)>,
    /// The path through the vowels. `None` without speech near the moment.
    path: Option<Vec<Vec<(f32, f32)>>>,
}

fn middle(mut v: Vec<f32>) -> Option<f32> {
    v.sort_unstable_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The voice at `at_s` in `frames`.
fn vowel_at<'a>(frames: impl Iterator<Item = &'a VoiceFrame> + Clone, at_s: f64) -> Vowel {
    let near: Vec<_> = frames
        .clone()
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
            .filter(|f| (at_s - TRAIL_S..=at_s).contains(&f.time_s))
            .filter_map(|f| Some((f.formants.first()?.freq_hz, f.formants.get(1)?.freq_hz)))
            .collect(),
        path: None,
    }
}

/// A value in the text under the chart, and the colour of the dot before it.
pub(super) type Fact = (Option<&'static str>, String);

/// Shown in place of the values.
const NO_VOICE: &str = "No voice detected";
/// The same, with a path through the vowels just heard: nothing, in a line as
/// high as the others.
const NOTHING_NOW: &str = "\u{a0}";
/// The same, with a voice setting that has no formants ("Bird").
pub(super) const NO_FORMANTS: &str = "Formants are off in the Voice tab";

impl Vowel {
    /// Adds the path through the vowels up to `moment`, where there is speech.
    fn with_path(
        mut self,
        focus: &Focus,
        moment: f64,
        settings: VoiceSettings,
        spoken: Option<&Spoken>,
    ) -> Self {
        self.path = spoken
            .filter(|s| s.has_speech(focus, moment - PATH_S))
            .map(|s| path_to(&s.sounds, moment, settings.formant_scale()));
        self
    }

    /// What to say with no [`Self::facts`].
    pub(super) fn why_none(&self) -> &'static str {
        match &self.path {
            Some(path) if !path.is_empty() => NOTHING_NOW,
            _ => NO_VOICE,
        }
    }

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
        let scale = settings.formant_scale();
        let names = (self.path.as_ref()).map(|_| {
            NAMES.map(|(name, open, back)| {
                let (f1, f2) = place_hz(open, back, scale);
                (name, f1, f2)
            })
        });
        serde_json::json!({
            "now": self.formants.get(..2),
            "trail": self.trail,
            "path": self.path,
            "names": names,
            // Speech has F1 up to about 1.2 kHz and F2 up to about 3.2 kHz;
            // other voices in proportion, as the Voice tab's settings are.
            "f1": 1200.0 * scale,
            "f2": 3200.0 * scale,
        })
        .to_string()
    }
}

/// The samples whose frames the chart shows for `focus`.
fn shown_span(focus: &Focus) -> (u64, u64) {
    (
        focus.sample(focus.at_s - TRAIL_S),
        focus.sample(focus.at_s + NEAR_S) + 1,
    )
}

/// The voice at `at_s` in kept pieces.
fn in_pieces(pieces: &[(oversample_core::measure::Span, Arc<VoicePiece>)], at_s: f64) -> Vowel {
    vowel_at(pieces.iter().flat_map(|(_, p)| p.frames()), at_s)
}

/// The voice at the moment of a recording, for a video: the pieces that are
/// missing are measured first. `None` without a recording, or when `wanted`
/// turns false.
pub(super) async fn measured_at(
    state: AppState,
    focus: &Focus,
    settings: VoiceSettings,
    spoken: Option<&Spoken>,
    wanted: &dyn Fn() -> bool,
) -> Option<(Vowel, f64)> {
    let sound = focus.recording()?;
    let pieces = &settings.of_pieces();
    let pieces =
        crate::measure::pieces::<VoiceOfPart>(state, &sound, pieces, shown_span(focus), wanted)
            .await?;
    let vowel = in_pieces(&pieces, focus.at_s);
    Some((
        vowel.with_path(focus, focus.at_s, settings, spoken),
        focus.at_s,
    ))
}

/// What the box asks the shared queue for.
#[derive(Clone, PartialEq)]
struct Near {
    sound: Sound,
    settings: VoiceSettings,
    /// Whole half seconds that have the frames shown.
    shown: (u64, u64),
    /// Samples before and after them.
    around: (u64, u64),
}

impl Near {
    fn of(state: AppState, focus: &Focus, settings: VoiceSettings) -> Option<Self> {
        settings.formants_up_to_hz?;
        let sound = focus.recording()?;
        if untrack(|| crate::off::sound_is_partial(state)) {
            return None;
        }
        let from = ((focus.at_s - TRAIL_S) * 2.0).floor() / 2.0;
        let to = ((focus.at_s + NEAR_S) * 2.0).ceil() / 2.0;
        // In whole seconds, so that this changes seldom.
        let (first, last) = match visible_range(state) {
            _ if focus.why == Why::Playing => (from, to + AROUND_S),
            Some((a, b)) => (
                (a - focus.view_offset_s).floor().max(from - AROUND_S),
                (b - focus.view_offset_s).ceil().min(to + AROUND_S),
            ),
            None => (from, to),
        };
        let shown = (focus.sample(from), focus.sample(to));
        Some(Self {
            sound,
            settings,
            shown,
            around: (
                shown.0.saturating_sub(focus.sample(first)),
                focus.sample(last).saturating_sub(shown.1),
            ),
        })
    }
}

/// What the chart shows, and what the box measured itself for it.
#[derive(Default)]
struct Measured {
    last: Option<(SoundId, f64, VoiceSettings)>,
    /// `last` is from the kept pieces.
    from_pieces: bool,
    /// When the box measured last, in ms.
    at_ms: f64,
    moment_s: f64,
    /// Times are the sound's own.
    frames: Vec<VoiceFrame>,
}

impl Measured {
    /// The voice at the focus and its time from the kept pieces, or `None`
    /// while one of them is missing.
    fn kept(
        &mut self,
        focus: &Focus,
        settings: VoiceSettings,
        spoken: Option<&Spoken>,
    ) -> Option<(Vowel, f64)> {
        let sound = focus.recording()?;
        let pieces = crate::measure::stored::<VoiceOfPart>(
            &sound,
            &settings.of_pieces(),
            shown_span(focus),
        )?;
        self.last = Some((focus.sound(), focus.at_s, settings));
        self.from_pieces = true;
        self.frames.clear();
        self.moment_s = f64::MIN;
        let vowel = in_pieces(&pieces, focus.at_s);
        Some((
            vowel.with_path(focus, focus.at_s, settings, spoken),
            focus.at_s,
        ))
    }

    /// The same measured here, or `None` when the picture stays.
    async fn step(
        &mut self,
        state: AppState,
        focus: &Focus,
        settings: VoiceSettings,
        spoken: Option<&Spoken>,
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
        self.from_pieces = false;
        self.moment_s = moment;
        let vowel = vowel_at(self.frames.iter(), moment);
        Some((vowel.with_path(focus, moment, settings, spoken), moment))
    }
}

#[component]
pub(super) fn FormantsBox(frame: Frame) -> impl IntoView {
    let state = expect_context::<AppState>();
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    let vowel = RwSignal::new(None::<Vowel>);
    let at = RwSignal::new(None::<f64>);
    let measured = Rc::new(RefCell::new(Measured::default()));

    // The speech sounds around the moment, in a loop of their own: the networks
    // take time, and the chart goes on without them.
    let spoken = Rc::new(RefCell::new(None::<Rc<Spoken>>));
    let seen = Rc::new(RefCell::new(None::<(SoundKey, u32)>));
    // What the chart shows, or tries to.
    let shown = Rc::new(RefCell::new(None::<Focus>));
    // New speech sounds: the chart is drawn again, also at the same moment.
    let again = Rc::new(Cell::new(false));
    let gone = Rc::new(Cell::new(false));
    let flag = StoredValue::new_local(gone.clone());
    // The pieces near the moment, which the loop below reads from the store.
    let near = RwSignal::new(None::<Near>);
    ahead::<VoiceOfPart>(state, move || {
        let near = near.get()?;
        Some(StripWanted {
            settings: near.settings.of_pieces(),
            sound: near.sound,
            view: near.shown,
            before: near.around.0,
            ahead: near.around.1,
        })
    });
    every(SPOKEN_MS, {
        let (shown, again, spoken) = (shown.clone(), again.clone(), spoken.clone());
        move || {
            let (shown, again, spoken) = (shown.clone(), again.clone(), spoken.clone());
            let (seen, gone) = (seen.clone(), gone.clone());
            async move {
                let formants = |s: VoiceSettings| s.formants_up_to_hz.is_some();
                let settings = state.voice.settings().try_get_untracked();
                let focus = shown.borrow().clone();
                let Some(focus) = focus.filter(|_| settings.is_some_and(formants)) else {
                    return;
                };
                if focus.why == Why::Live {
                    spoken.replace(Some(Rc::new(Spoken::live(state, &focus))));
                    return;
                }
                let want = Some((focus.key, focus.at_s.max(0.0) as u32));
                let is_new = seen.replace(want) != want;
                let has = (spoken.borrow().as_ref()).is_some_and(|s| s.is_for(&focus));
                // Not for each second that the pointer passes.
                if has || (is_new && focus.why != Why::Playing) {
                    return;
                }
                if focus.key.file.is_some() && untrack(|| crate::off::sound_is_partial(state)) {
                    return;
                }
                let close = |f: &Focus| f.key == focus.key && (f.at_s - focus.at_s).abs() < 3.0;
                let wanted = || !gone.get() && shown.borrow().as_ref().is_some_and(close);
                if let Some(new) = Spoken::around(state, &focus, false, &wanted).await {
                    spoken.replace(Some(Rc::new(new)));
                    again.set(true);
                }
            }
        }
    });

    every(TICK_MS, move || {
        let measured = measured.clone();
        let spoken = spoken.borrow().clone();
        let (shown, again) = (shown.clone(), again.clone());
        async move {
            let ask = |new: Option<Near>| {
                if near.try_with_untracked(|now| *now != new) == Some(true) {
                    near.set(new);
                }
            };
            let Some(mut focus) = Focus::now(state) else {
                shown.replace(None);
                ask(None);
                return;
            };
            let settings = state.voice.settings().get_untracked();
            let sound = focus.sound();
            let (last, from_pieces, at_ms) = {
                let m = measured.borrow();
                (m.last.clone(), m.from_pieces, m.at_ms)
            };
            // With no pointer the moment last shown stays while it is in view.
            let kept = focus.why == Why::Rest
                && (last.as_ref()).is_some_and(|(s, _, c)| *s == sound && *c == settings)
                && at
                    .try_get_untracked()
                    .flatten()
                    .zip(visible_range(state))
                    .is_some_and(|(t, (a, b))| (a..=b).contains(&t));
            if let Some((_, at_s, _)) = last.as_ref().filter(|_| kept) {
                focus.at_s = *at_s;
            }
            shown.replace(Some(focus.clone()));
            ask(Near::of(state, &focus, settings));
            let redraw = again.take();
            let same = !redraw && last == Some((sound, focus.at_s, settings));
            if same && from_pieces {
                return;
            }
            // Out of the cell while awaiting: a step never runs beside
            // another, so nothing else looks for it.
            let mut m = measured.take();
            let mut new = m.kept(&focus, settings, spoken.as_deref());
            if new.is_none() && !same && now_ms() - at_ms >= MEASURE_MS {
                m.at_ms = now_ms();
                new = m.step(state, &focus, settings, spoken.as_deref()).await;
            }
            measured.replace(m);
            if new.is_none() && redraw {
                again.set(true);
            }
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
        flag.try_with_value(|f| f.set(true));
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
        let vowel = vowel.get()?;
        let facts = vowel.facts();
        if facts.is_empty() {
            return Some(view! { <span class="pip-muted">{vowel.why_none()}</span> }.into_any());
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
            [
                frame(0.2, &[300.0, 2200.0]),
                frame(0.48, &[500.0, 1500.0, 2500.0]),
                frame(0.5, &[510.0, 1510.0]),
                frame(0.52, &[900.0, 1900.0]),
            ]
            .iter(),
            0.5,
        );
        // F3 is in one frame of three.
        assert_eq!(v.formants, [510.0, 1510.0]);
        assert_eq!(v.trail.len(), 3);
        assert_eq!(v.f0, Some(120.0));
    }

    #[test]
    fn a_path_has_a_line_for_each_vowel() {
        let sound = |t: f64, kind, open, back| {
            let s = crate::dsp::speech_sounds::SpeechSound {
                kind,
                sure: 1.0,
                open,
                back,
            };
            (t, s)
        };
        use SoundKind::{Hiss, Vowel};
        let sounds = [
            sound(0.01, Vowel, 0.0, 0.0),
            sound(0.03, Vowel, 0.0, 0.0),
            sound(1.13, Vowel, 0.0, 0.0),
            sound(1.15, Vowel, 1.0, 1.0),
            sound(1.17, Hiss, 0.0, 0.0),
            sound(1.19, Vowel, 0.5, 0.5),
            sound(1.21, Vowel, 0.5, 0.5),
            sound(1.31, Vowel, 0.5, 0.5),
        ];
        // The first two are too old, and the last is alone and later.
        let path = path_to(&sounds, 1.2, 1.0);
        assert_eq!(path.len(), 2);
        assert_eq!(path[0], [(F1_HZ.0, F2_HZ.0), (F1_HZ.1, F2_HZ.1)]);
        // A child's voice has higher formants.
        let (f1, _) = path_to(&sounds, 1.2, 1.5)[0][0];
        assert_eq!(f1, 1.5 * F1_HZ.0);
    }

    #[test]
    fn no_voice_gives_no_formants() {
        let v = vowel_at(
            [
                frame(0.2, &[300.0, 2200.0]),
                frame(0.49, &[]),
                frame(0.5, &[]),
            ]
            .iter(),
            0.5,
        );
        assert!(v.formants.is_empty() && v.trail.is_empty());
    }
}
