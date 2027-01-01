//! "Voice" sidebar tab: pitch, formants and other voice measures of the part
//! chosen in the bar above it (`crate::region`), and their settings.

use super::voice_settings::VoiceSettingRows;
use crate::components::off_button::OffButton;
use crate::dsp::voice::{
    PausesBy, SpeechOfPart, VoiceCycles, VoiceOfPart, VoiceSummary, VoiceTrials, MIN_CYCLES,
    MIN_SYLLABLES_FOR_RATE,
};
use crate::kept::measured;
use crate::measure::{follow, work_in_bar, Wanted};
use crate::off::Off;
use crate::region::{self, tabs, Work};
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use crate::voice::text::{grouped, hz, hz_value, khz_text, pitch_text, secs_text};
use crate::voice::{fit, SpeechFile, VoiceResult, VoiceSettings};
use crate::web_util::at_reading_pace;
use leptos::prelude::*;
use std::sync::Arc;

/// A signed whole number with a real minus sign.
fn signed(v: f32) -> String {
    let r = v.round() as i64;
    if r < 0 {
        format!("\u{2212}{}", -r)
    } else {
        r.to_string()
    }
}

fn cm(v: f32) -> String {
    if v >= 10.0 {
        format!("{:.0}\u{a0}cm", v)
    } else {
        format!("{:.1}\u{a0}cm", v)
    }
}

/// What a row's value depends on, so that a missing value can be left
/// blank when the line above the table already says why.
#[derive(Clone, Copy, PartialEq)]
enum Needs {
    /// Always has a value ("Voiced 0%").
    Nothing,
    /// Needs voiced frames.
    Voice,
    /// Needs voiced frames whose single cycles can be followed. Measured only
    /// when formants are (`VoiceSettings::formants_up_to_hz`).
    Cycles,
    /// Needs frames with formants.
    Formants,
}

/// One row of a table: name, value, and (formant rows only) bandwidth. A
/// `None` value shows `missing`, unless the line above the table gives the
/// reason for the whole group (see [`Blank`]).
struct Row {
    name: &'static str,
    value: Option<String>,
    /// Muted words after the value ("excl. pauses").
    note: Option<&'static str>,
    second: Option<String>,
    /// What the row is: its tooltip, and shown by a press on its name.
    about: String,
    /// Added to `about`: how this value was measured, or why there is none.
    detail: Option<String>,
    /// Shown for a `None` value.
    missing: &'static str,
    needs: Needs,
    mark: Option<Mark>,
}

/// The mark on the spectrogram or the pitch strip that a row is about, drawn
/// beside its name, so the table is the marks' legend.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    /// F1 to F4 (0 to 3).
    Formant(usize),
    Syllable,
    Pause,
}

impl Row {
    fn one(
        name: &'static str,
        needs: Needs,
        about: impl Into<String>,
        value: Option<String>,
    ) -> Self {
        Self {
            name,
            value,
            note: None,
            second: None,
            about: about.into(),
            detail: None,
            missing: "not found",
            needs,
            mark: None,
        }
    }

    fn explanation(&self) -> String {
        match &self.detail {
            Some(detail) => format!("{} {detail}", self.about),
            None => self.about.clone(),
        }
    }
}

/// Which missing values the line above the table explains, so their cells
/// are left blank instead of each saying "not found".
#[derive(Clone, Copy, PartialEq)]
enum Blank {
    None,
    /// "No voiced sound in this part."
    NoVoice,
    /// Voiced, but every voiced frame's pitch is above the limit at which
    /// formants are measured. Holds the limit in Hz.
    PitchAboveFormantLimit(f32),
}

impl Blank {
    fn of(r: &VoiceResult) -> Self {
        let s = &r.summary;
        if s.f0_median_hz.is_none() {
            return Self::NoVoice;
        }
        let limit = r.track.params.formant_f0_limit_hz;
        let no_formants =
            r.settings.formants_up_to_hz.is_some() && s.formant_medians.iter().all(Option::is_none);
        let all_above = r
            .track
            .frames
            .iter()
            .filter_map(|f| f.f0_hz)
            .all(|f0| f0 > limit);
        if no_formants && all_above {
            Self::PitchAboveFormantLimit(limit)
        } else {
            Self::None
        }
    }

    /// True when a missing value of a row that `needs` this is explained
    /// by the line above the table.
    fn covers(self, needs: Needs) -> bool {
        match self {
            Self::None => false,
            Self::NoVoice => needs != Needs::Nothing,
            Self::PitchAboveFormantLimit(_) => needs == Needs::Formants,
        }
    }
}

/// The rows of the panel's tables, in order.
struct Rows {
    pitch: Vec<Row>,
    /// How the voice sounds apart from its pitch.
    sound: Vec<Row>,
    formants: Vec<Row>,
    spectrum: Vec<Row>,
    syllables: Vec<Row>,
    /// The warning beside the heading of `syllables`: how far the background
    /// is below the voice, in dB, when that is too little to trust them.
    noise: Option<(f64, PausesBy)>,
}

fn rows(r: Option<&VoiceResult>) -> Rows {
    let s = r.map(|r| &r.summary);
    let get = |f: fn(&VoiceSummary) -> Option<String>| s.and_then(f);
    let pitch = vec![
        Row::one(
            "Pitch",
            Needs::Voice,
            "The median pitch. Half of the time the pitch is higher, half of the time it is \
             lower. Parts where no pitch was found are left out.",
            get(|s| s.f0_median_hz.map(hz)),
        ),
        Row::one(
            "Pitch range",
            Needs::Voice,
            "90% of the pitch values are in this range. The lowest 5% and the highest 5% are \
             left out.",
            get(|s| {
                s.f0_p5_hz.zip(s.f0_p95_hz).map(|(lo, hi)| {
                    // A steady pitch: "120 Hz", not "120 to 120 Hz".
                    let (lo, hi) = (hz_value(lo), hz_value(hi));
                    if lo == hi {
                        format!("{lo}\u{a0}Hz")
                    } else {
                        format!("{lo} to {hi}\u{a0}Hz")
                    }
                })
            }),
        ),
        Row {
            missing: "too little voice",
            ..Row::one(
                "Pitch variation",
                Needs::Voice,
                "How much the pitch varies: the middle 60% of the pitch values are within a range \
                 of this size. A monotone voice has a low value, a sing-song voice a high one. \
                 12 semitones are an octave (twice the frequency).",
                get(|s| {
                    s.variation
                        .pitch_span_st
                        .map(|v| format!("{v:.1}\u{a0}semitones"))
                }),
            )
        },
        pitch_move_row(
            "Pitch rise speed",
            "How fast the pitch goes up: the median speed of the pitch rises. Only continuous \
             rises of 1 semitone or more are counted. 12 semitones are an octave.",
            ["1 rise was", "rises were", "no rises"],
            s.map(|s| {
                let v = &s.variation;
                (v.rises, v.rise_st_per_s)
            }),
        ),
        pitch_move_row(
            "Pitch fall speed",
            "How fast the pitch goes down: the median speed of the pitch falls. Only continuous \
             falls of 1 semitone or more are counted. 12 semitones are an octave.",
            ["1 fall was", "falls were", "no falls"],
            s.map(|s| {
                let v = &s.variation;
                (v.falls, v.fall_st_per_s)
            }),
        ),
    ];
    let sound = vec![
        Row::one(
            "Voiced",
            Needs::Nothing,
            "How much of the measured part has a pitch. Silence, noise, whispering and \
             consonants such as s have no pitch.",
            get(|s| s.voiced_fraction.map(share_text)),
        ),
        Row {
            missing: "too little voice",
            ..Row::one(
                "Loudness variation",
                Needs::Voice,
                "How much the loudness varies: the middle 60% of the loudness values are within a \
                 range of this size. Pauses and sounds without a pitch, like \"s\", are left out. \
                 Automatic gain control in a recorder or phone makes the value lower.",
                get(|s| s.variation.level_span_db.map(|v| format!("{v:.1}\u{a0}dB"))),
            )
        },
        Row::one(
            "Harmonics to noise",
            Needs::Voice,
            "How much stronger the harmonics (the regularly repeating part of the voice) are \
             than breath and other noise. At 0\u{a0}dB, both are equally strong.",
            get(|s| s.hnr_median_db.map(|v| format!("{}\u{a0}dB", signed(v)))),
        ),
        cycle_row(
            "Jitter (RAP)",
            "How much vocal cord cycles vary in duration, measured over three cycles at a time.",
            "The real jitter can be up to twice as high, depending on the vowel and the pitch.",
            r,
            |c| (c.jitter, c.measured),
        ),
        cycle_row(
            "Shimmer (APQ3)",
            "How much vocal cord cycles vary in amplitude, measured over three cycles at a time.",
            "The real shimmer can be up to 30% lower or up to twice as high, depending on the \
             vowel and the pitch.",
            r,
            |c| (c.shimmer, c.measured_shimmer),
        ),
        h1_h2_row(s),
    ];
    let formants = [
        (
            "F1",
            "The lowest formant, a resonance of the throat and mouth: its median frequency and \
             width (bandwidth). F1 and F2 mostly decide which vowel is heard.",
        ),
        (
            "F2",
            "The 2nd lowest formant, a resonance of the throat and mouth: its median frequency \
             and width (bandwidth). F1 and F2 mostly decide which vowel is heard.",
        ),
        (
            "F3",
            "The 3rd lowest formant, a resonance of the throat and mouth: its median frequency \
             and width (bandwidth). A formant makes nearby frequencies louder.",
        ),
        (
            "F4",
            "The 4th lowest formant, a resonance of the throat and mouth: its median frequency \
             and width (bandwidth). A formant makes nearby frequencies louder.",
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, about))| {
        let f = s.and_then(|s| s.formant_medians[i]);
        Row {
            second: f.map(|f| hz(f.bandwidth_hz)),
            mark: Some(Mark::Formant(i)),
            ..Row::one(name, Needs::Formants, about, f.map(|f| hz(f.freq_hz)))
        }
    })
    .collect();
    let spectrum = vec![
        Row::one(
            "Formant spacing",
            Needs::Formants,
            "The typical distance between neighbouring formants (resonances of the throat and \
             mouth), calculated from the formants that were found.",
            get(|s| s.formant_spacing_hz.map(hz)),
        ),
        Row::one(
            "Vocal tract length",
            Needs::Formants,
            "Estimated length from the vocal cords to the lips, calculated from the formant \
             spacing. Wider formant spacing means a shorter vocal tract.",
            get(|s| s.vocal_tract_cm.map(cm)),
        ),
        Row::one(
            "Spectral centroid",
            Needs::Voice,
            "The average frequency of the parts that have a pitch. Stronger frequencies count \
             more. A brighter voice has a higher spectral centroid.",
            get(|s| s.centroid_hz.map(hz)),
        ),
        Row::one(
            "Spectral tilt",
            Needs::Voice,
            "How the strength of the voice's harmonics changes with each octave upward. A more \
             negative number means weaker high harmonics.",
            get(|s| {
                s.tilt_db_per_octave
                    .map(|v| format!("{}\u{a0}dB/octave", signed(v)))
            }),
        ),
    ];
    // Without formants their rows are left out, not empty.
    let formants_on = r.is_none_or(|r| r.settings.formants_up_to_hz.is_some());
    let shown = |mut rows: Vec<Row>| {
        rows.retain(|r| formants_on || !matches!(r.needs, Needs::Formants | Needs::Cycles));
        rows
    };
    Rows {
        pitch,
        sound: shown(sound),
        formants: shown(formants),
        spectrum: shown(spectrum),
        syllables: syllable_rows(r),
        noise: r.and_then(|r| Some((r.rhythm.too_noisy_db()?, r.rhythm.pauses_by))),
    }
}

/// "42%", and "under 1%" for a share that is not zero but rounds to it.
fn share_text(share: f32) -> String {
    let percent = share * 100.0;
    if percent > 0.0 && percent < 0.5 {
        "under 1%".to_string()
    } else {
        format!("{percent:.0}%")
    }
}

/// Jitter and shimmer: "about 0.5%", "about 2%". On synthetic vowels they
/// read from half to 1.4 times the true value (see `dsp::voice::cycles`), so
/// more digits would mean nothing.
fn about_percent(share: f32) -> String {
    let percent = share * 100.0;
    if percent < 0.05 {
        "under 0.1%".to_string()
    } else if percent < 1.95 {
        format!("about {percent:.1}%")
    } else {
        format!("about {percent:.0}%")
    }
}

/// Jitter or shimmer. `error` is where the real value can be, from the results
/// for synthetic vowels in `dsp::voice::cycles`; `measure` gives the value and
/// how many cycles it is from.
fn cycle_row(
    name: &'static str,
    about: &'static str,
    error: &'static str,
    r: Option<&VoiceResult>,
    measure: fn(&VoiceCycles) -> (Option<f32>, usize),
) -> Row {
    let cycles = r.map(|r| &r.cycles);
    let value = cycles.and_then(|c| measure(c).0).map(about_percent);
    let short = cycles.is_some_and(|c| c.followed < MIN_CYCLES);
    let detail = cycles.map(|c| {
        if value.is_some() {
            format!(
                "{error} {} of {} cycles were clear enough to measure.",
                grouped(measure(c).1 as i64),
                grouped(c.followed as i64)
            )
        } else if short {
            format!("At least {MIN_CYCLES} vocal cord cycles are needed.")
        } else {
            "Too few cycles are clear enough to measure. Possible causes are noise, echo or a \
             very rough voice."
                .to_string()
        }
    });
    Row {
        detail,
        missing: if short {
            "too little voice"
        } else {
            "unclear voice"
        },
        ..Row::one(name, Needs::Cycles, about, value)
    }
}

/// The speed of the pitch rises or falls. `moves` is how many there are, and
/// their speed in semitones per second. The words are for 1 of them, for
/// several and for none.
fn pitch_move_row(
    name: &'static str,
    about: &'static str,
    [one, several, none]: [&'static str; 3],
    moves: Option<(usize, Option<f32>)>,
) -> Row {
    let (count, speed) = moves.unwrap_or_default();
    Row {
        detail: speed.map(|_| match count {
            1 => format!("{one} counted."),
            _ => format!("{} {several} counted.", grouped(count as i64)),
        }),
        missing: none,
        ..Row::one(
            name,
            Needs::Voice,
            about,
            speed.map(|v| format!("{}\u{a0}semitones/s", grouped(v.round() as i64))),
        )
    }
}

/// The first harmonic over the second.
fn h1_h2_row(s: Option<&VoiceSummary>) -> Row {
    let value = s.and_then(|s| s.h1_h2_db);
    let no_f1 = s.is_some_and(|s| s.formant_medians[0].is_none());
    Row {
        detail: s.map(|_| {
            if value.is_some() {
                "A recorder's low-cut filter makes the value too low.".to_string()
            } else if no_f1 {
                "This can only be measured where the first formant (F1) is found.".to_string()
            } else {
                "This can only be measured in vowels where F1 is well above the second harmonic, \
                 so mostly not in \"ee\" or \"oo\", or in high voices."
                    .to_string()
            }
        }),
        missing: if s.is_some_and(|s| s.variation.pitch_span_st.is_none()) {
            "too little voice"
        } else if no_f1 {
            "F1 not found"
        } else {
            "F1 too low"
        },
        ..Row::one(
            "Harmonics H1\u{2212}H2",
            Needs::Formants,
            "How much stronger the first harmonic (H1, at the pitch) is than the second (H2, an \
             octave higher), with the effect of the formants removed. A breathy voice has a higher \
             value, a creaky or pressed voice a lower one.",
            value.map(|v| {
                let plus = if v.round() >= 1.0 { "+" } else { "" };
                format!("{plus}{}\u{a0}dB", signed(v))
            }),
        )
    }
}

/// Names and values here fit on one line in the default sidebar (220 px), which
/// has 191 px for the widest name ("Time per syllable", 95 px) and the widest
/// value of any row ("too few syllables", 93 px). The notes are smaller text
/// (`.voice-note`): at the values' size, "0.29 s excl. pauses" is 103 px.
fn syllable_rows(r: Option<&VoiceResult>) -> Vec<Row> {
    let s = r.map(|r| &r.summary);
    // `None` when no voiced sound is long enough to be a syllable.
    let share = s.and_then(|s| s.paused_share);
    let settings = r.map_or_else(VoiceSettings::default, |r| r.settings);
    let min_pause = secs_text(settings.min_pause_s);
    // The rate includes the pauses and the time per syllable does not. Said
    // beside the values, only when there are pauses.
    let note = |text: &'static str| s.filter(|s| s.pauses > 0).map(|_| text);
    let per_syllable = |row: Row| Row {
        detail: s
            .filter(|s| s.syllables < MIN_SYLLABLES_FOR_RATE)
            .map(|_| format!("At least {MIN_SYLLABLES_FOR_RATE} syllables are needed.")),
        missing: "too few syllables",
        ..row
    };
    vec![
        Row {
            mark: Some(Mark::Syllable),
            ..Row::one(
                "Syllables",
                Needs::Voice,
                "An estimate. Each loudness peak that has a pitch is counted as one syllable. \
                 Syllables that run together in fast speech are counted as one.",
                s.filter(|s| s.syllables > 0).map(|s| {
                    if s.syllables < MIN_SYLLABLES_FOR_RATE {
                        s.syllables.to_string()
                    } else {
                        format!("about {}", s.syllables)
                    }
                }),
            )
        },
        per_syllable(Row {
            note: note("incl. pauses"),
            ..Row::one(
                "Syllable rate",
                Needs::Voice,
                "The number of syllables divided by the time from the first to the last sound of \
                 the voice, pauses included.",
                s.and_then(|s| s.syllables_per_s)
                    .map(|v| format!("{v:.1}/s")),
            )
        }),
        per_syllable(Row {
            note: note("excl. pauses"),
            ..Row::one(
                "Time per syllable",
                Needs::Voice,
                format!(
                    "The average time per syllable, without the pauses (gaps of {min_pause}\u{a0}s \
                     or more). Shorter gaps are included."
                ),
                s.and_then(|s| s.syllable_len_s)
                    .map(|v| format!("{v:.2}\u{a0}s")),
            )
        }),
        Row {
            mark: Some(Mark::Pause),
            detail: r.map(|r| pauses_by_text(r).to_string()),
            ..Row::one(
                "Pauses",
                Needs::Voice,
                format!(
                    "Gaps of {min_pause}\u{a0}s or more in the voice. The percentage is their \
                     share of the time from the first to the last sound of the voice."
                ),
                s.zip(share).map(|(s, share)| {
                    if s.pauses == 0 {
                        "none".to_string()
                    } else {
                        format!("{} ({:.0}% of time)", s.pauses, share * 100.0)
                    }
                }),
            )
        },
        Row {
            missing: if share.is_some() {
                "no pauses"
            } else {
                "not found"
            },
            ..Row::one(
                "Median pause",
                Needs::Voice,
                "The median length of the pauses. Half of the pauses are shorter and half are \
                 longer.",
                s.and_then(|s| s.pause_median_s)
                    .map(|v| format!("{v:.2}\u{a0}s")),
            )
        },
    ]
}

/// How the pauses were found.
fn pauses_by_text(r: &VoiceResult) -> &'static str {
    match r.rhythm.pauses_by {
        PausesBy::Speech => "Found with the Silero speech detector.",
        PausesBy::Loudness if r.no_speech_model => {
            "Found by loudness and pitch, because the speech detector couldn't be loaded."
        }
        PausesBy::Loudness => {
            "Found by loudness and pitch, because less than half of the voiced sound was detected \
             as speech."
        }
    }
}

/// The explanation of the warning beside "Syllables and pauses".
fn noise_title(db: f64, by: PausesBy) -> String {
    let what = match by {
        PausesBy::Loudness => "The app may miss syllables and pauses or count extra pauses",
        PausesBy::Speech => "The app may miss syllables or count extra pauses",
    };
    format!(
        "{what}, because the background noise is only {db:.0}\u{a0}dB below the loud parts of \
         the voice. Try a part of the recording with less noise."
    )
}

#[component]
pub(crate) fn VoicePanel() -> impl IntoView {
    let state = expect_context::<AppState>();
    crate::voice::tab_opened(state);
    let is_open = Memo::new(move |_| crate::voice::open_sound(state).is_some());

    let part = Memo::new(move |_| region::shown_part(state, tabs::needs(state, RightSidebarTab::Voice)?));
    let voice = follow::<VoiceOfPart>(state, move || {
        let settings = state.voice.settings().get();
        Some(Wanted {
            part: part.get()?,
            settings: settings.of_pieces(),
            join: settings.min_pause_s,
        })
    });
    let speech = follow::<SpeechOfPart>(state, move || {
        let SpeechFile::Loaded(net) = state.voice.speech_file().get() else {
            return None;
        };
        Some(Wanted {
            part: part.get()?,
            settings: net,
            join: (),
        })
    });
    // The table needs both, so the bar shows as much as both have.
    work_in_bar(state, move || {
        let work = voice.work.get();
        match state.voice.speech_file().get() {
            SpeechFile::Loaded(_) => work.and(speech.work.get()),
            SpeechFile::Missing => work,
            _ if part.with(Option::is_none) => work,
            _ => work.and(Work::Measuring(0)),
        }
    });
    // The file with the speech network is asked for again after a failure.
    Effect::new(move |_| {
        part.track();
        crate::voice::load_speech_file(state);
    });
    Effect::new(move |_| {
        let Some(v) = voice.shown.get() else { return };
        let settings = state.voice.settings().get();
        if v.settings != settings.of_pieces() || v.join != settings.min_pause_s {
            return;
        }
        let speech = speech.shown.get();
        let speech = match (state.voice.speech_file().get(), speech.as_deref()) {
            (SpeechFile::Missing, _) => None,
            (SpeechFile::Loaded(_), Some(s)) => Some(s),
            _ => return,
        };
        if let Some(r) = VoiceResult::of(&v, settings, speech) {
            state.voice.result().set(Some(Arc::new(r)));
        }
    });

    // The part with each preset of the group, for the one to suggest. After
    // the tab's own numbers, and only until there is enough to choose from. A
    // view that follows playback keeps the trial from before.
    let follows_playback = Memo::new(move |_| {
        let in_view = part.with(|p| p.as_ref().is_some_and(|p| p.kind == region::Kind::InView));
        in_view && state.playback.is_playing().get()
    });
    let tried = RwSignal::new(None::<region::Part>);
    let trials = follow::<VoiceTrials>(state, move || {
        let settings = state.voice.settings().get();
        let group = settings.preset()?.group();
        if follows_playback.get() {
            return None;
        }
        let part = part.get().filter(|p| !p.kind.is_moment())?;
        let has_voice = voice.shown.with(|v| {
            v.as_ref().is_some_and(|v| {
                v.complete
                    && v.part == part
                    && v.settings == settings.of_pieces()
                    && fit::has_voice(&v.out.track)
            })
        });
        let speech_done = match state.voice.speech_file().get() {
            SpeechFile::Loaded(_) => speech
                .shown
                .with(|s| s.as_ref().is_some_and(|s| s.complete && s.part == part)),
            SpeechFile::Missing => true,
            _ => false,
        };
        let again = tried.with(|t| t.as_ref() == Some(&part));
        Some(Wanted {
            part,
            settings: fit::trials(group).filter(|_| has_voice && speech_done && !again)?,
            join: (),
        })
    });
    Effect::new(move |_| {
        let done = trials.shown.with(|t| {
            let t = t.as_ref().filter(|t| t.complete || fit::enough(&t.out))?;
            Some(t.part.clone())
        });
        if tried.with_untracked(|t| *t != done) {
            tried.set(done);
        }
    });
    let suggested = Memo::new(move |_| {
        let now = state.voice.settings().get().preset()?;
        let part = part.get()?;
        let follows = follows_playback.get();
        trials.shown.with(|t| {
            let t = t.as_ref().filter(|t| {
                let same_view = t.part.kind == part.kind && t.part.sound == part.sound;
                t.part == part || (follows && same_view)
            })?;
            let known = t.complete || fit::enough(&t.out);
            known.then(|| fit::better(now.group(), now, &t.out))?
        })
    });

    let file_rate = Memo::new(move |_| {
        let index = state.library.current_index().get()?;
        state
            .library
            .files()
            .with(|files| files.get(index).map(|f| f.audio.sample_rate))
    });

    // The result in the table. The pitch strip's marks use the newest.
    let shown = at_reading_pace(
        move || state.voice.result().get(),
        move |shown, newest| match (shown, newest) {
            (Some(a), Some(b)) => {
                let same = a.part.kind == b.part.kind && a.part.sound == b.part.sound;
                same && a.settings == b.settings && state.playback.is_playing().get()
            }
            _ => false,
        },
    );

    // One line above the table when the numbers need it.
    let message = move || -> Option<String> {
        let r = shown.get()?;
        if r.track.frames.is_empty() {
            return Some("Too short to measure.".to_string());
        }
        match Blank::of(&r) {
            Blank::None => None,
            Blank::NoVoice => Some("No voiced sound in this part.".to_string()),
            Blank::PitchAboveFormantLimit(limit) => Some(format!(
                "Formants are measured only where the pitch is {}\u{a0}Hz or lower.",
                hz_value(limit)
            )),
        }
    };

    // Shown when the file's rate is too low for the highest frequency looked
    // for.
    let rate_note = move || {
        let rate = file_rate.get()?;
        let wanted = state.voice.settings().get().top_hz();
        let top = rate as f32 / 2.0;
        (top < wanted).then(|| {
            format!(
                "This recording's highest frequency is {}.",
                crate::format_units::khz(top.round() as i64, 2)
            )
        })
    };

    // What Keep saves, once both measures have the whole part.
    let to_keep = move || {
        let not_all = || crate::off::not_all_measured(state);
        let v = voice.shown.get().ok_or_else(not_all)?;
        if v.part.sound.key.file.is_none() {
            return Err(Off::StopListening);
        }
        let settings = state.voice.settings().get();
        let is_now = v.settings == settings.of_pieces() && v.join == settings.min_pause_s;
        if !v.complete || !is_now || voice.is_old() {
            return Err(not_all());
        }
        let heard = match state.voice.speech_file().get() {
            SpeechFile::Loaded(_) => {
                let heard = speech
                    .shown
                    .get()
                    .filter(|s| s.complete && s.part == v.part && !speech.is_old());
                Some(heard.ok_or_else(not_all)?)
            }
            SpeechFile::Missing => None,
            SpeechFile::NotLoaded | SpeechFile::Expected => return Err(not_all()),
        };
        if v.out.track.frames.iter().all(|f| f.f0_hz.is_none()) {
            return Err(Off::NoVoice);
        }
        Ok((v, heard))
    };
    let keep_off = Signal::derive(move || to_keep().err());
    let keep_title = Signal::derive(move || {
        let shown = voice.shown.get();
        shown
            .and_then(|v| measured::replaces_note(state, &v))
            .unwrap_or_else(|| {
                let formants = state.voice.settings().get().formants_up_to_hz;
                let of_each = formants.map_or("", |_| ", the bandwidth of each formant");
                format!("Add annotations for the pitch range{of_each} and each pause")
            })
    });
    let keep = Callback::new(move |_| {
        if let Ok((v, heard)) = untrack(to_keep) {
            measured::keep_shown(state, &v, &heard.map(|s| s.out.clone()));
        }
    });

    let copy = move |_| {
        let result = shown.get_untracked();
        // The setting that the values are from: a measurement with a new one
        // may still be running.
        let settings = result
            .as_deref()
            .map(|r| r.settings)
            .unwrap_or_else(|| state.voice.settings().get_untracked());
        let mut text = String::from("Voice\n");
        if let Some(r) = &result {
            let facts = region::text::facts(&r.part, false);
            text.push_str(&format!("{}: {facts}\n", r.part.kind.label()));
            let work = state.region.work().get_untracked();
            if let Some(so_far) = region::text::so_far(&r.part, work) {
                text.push_str(&format!("{so_far}\n"));
            }
        }
        text.push_str(&format!(
            "Voice of: {}\nPitch looked for: {}\n",
            settings.name(),
            pitch_text(settings)
        ));
        if let Some(hz) = settings.formants_up_to_hz {
            text.push_str(&format!("Formants up to: {}\u{a0}kHz\n", khz_text(hz)));
        }
        text.push_str(&format!(
            "Shortest pause: {}\u{a0}s\n",
            secs_text(settings.min_pause_s)
        ));
        if let Some(m) = message() {
            text.push_str(&m);
            text.push('\n');
        }
        let Some(result) = result.as_deref() else {
            super::copy_to_clipboard(text.trim_end());
            return;
        };
        let blank = Blank::of(result);
        let rows = rows(Some(result));
        // Rows left blank in the table are left out: the line above says why.
        let line = |row: &Row, second_name: &str| {
            let value = match (&row.value, blank.covers(row.needs)) {
                (Some(v), _) => match row.note {
                    Some(note) => format!("{v} {note}"),
                    None => v.clone(),
                },
                (None, true) => return String::new(),
                (None, false) => row.missing.to_string(),
            };
            match &row.second {
                Some(second) => format!("{}: {value} ({second_name}{second})\n", row.name),
                None => format!("{}: {value}\n", row.name),
            }
        };
        for row in rows.pitch.iter().chain(&rows.sound) {
            text.push_str(&line(row, ""));
        }
        for row in &rows.formants {
            text.push_str(&line(row, "bandwidth: "));
        }
        for row in &rows.spectrum {
            text.push_str(&line(row, ""));
        }
        if let Some((db, _)) = rows.noise {
            text.push_str(&format!(
                "Syllable and pause values are unreliable: noise is {db:.0}\u{a0}dB below the \
                 loud parts of the \
                 voice\n"
            ));
        }
        for row in &rows.syllables {
            text.push_str(&line(row, ""));
        }
        if result.summary.pauses > 0 {
            text.push_str(match result.rhythm.pauses_by {
                PausesBy::Speech => "Pauses found with: Silero VAD 6.3\n",
                PausesBy::Loudness => "Pauses found with: loudness and pitch\n",
            });
        }
        super::copy_to_clipboard(text.trim_end());
    };

    let table = move || {
        let result = shown.get();
        let blank = result.as_deref().map_or(Blank::None, Blank::of);
        let rows = rows(result.as_deref());
        // Before the first result the value cells are empty. Afterwards a
        // missing value says "not found" or why it is missing, unless the
        // line above the table gives the reason for its whole group; then the
        // cell is blank and the row stays, so nothing moves.
        let measured = result.is_some();
        let cell = move |row: Row| {
            let note = row
                .note
                .map(|n| view! { <span class="voice-note">" "{n}</span> });
            match (row.value, measured && !blank.covers(row.needs)) {
                (Some(value), _) => view! { <td class="voice-num">{value}{note}</td> }.into_any(),
                (None, true) => {
                    view! { <td class="voice-num voice-missing">{row.missing}</td> }.into_any()
                }
                (None, false) => view! { <td class="voice-num"></td> }.into_any(),
            }
        };
        let name = move |row: &Row| {
            use crate::canvas::voice_marks::{FormantDots, PAUSE_COLOR, SYLLABLE_COLOR};
            // A formant's dot is before its name, in a column of its own.
            // The other two are after it, so the names stay in line.
            let (class, color) = match row.mark {
                Some(Mark::Formant(i)) => ("voice-swatch", FormantDots::on_screen(state).colors[i]),
                Some(Mark::Syllable) => ("voice-mark voice-mark-syllable", SYLLABLE_COLOR),
                Some(Mark::Pause) => ("voice-mark voice-mark-pause", PAUSE_COLOR),
                None => ("", ""),
            };
            let mark = row
                .mark
                .map(|_| view! { <span class=class style:background-color=color></span> });
            let (before, after) = match row.mark {
                Some(Mark::Formant(_)) => (mark, None),
                _ => (None, mark),
            };
            // A button, so that Enter can press it (Space plays, as everywhere
            // in the app). The press is handled by the row.
            view! {
                <th scope="row">
                    {before}
                    <button class="voice-name">{row.name}</button>
                    {after}
                </th>
            }
        };
        // A tap anywhere on a row shows its explanation, which is also its
        // tooltip. The bubble is over other rows, so it names this one.
        let press = move |row: &Row| {
            let text = format!("{}: {}", row.name, row.explanation());
            move |ev: web_sys::MouseEvent| crate::off::explain(state, &ev, text.clone())
        };
        // Name and value: every row but the formants.
        let two = move |row: Row| {
            let (text, press) = (row.explanation(), press(&row));
            view! {
                <tr title=text on:click=press>
                    {name(&row)}
                    {cell(row)}
                </tr>
            }
        };
        // Name, frequency and bandwidth. A bandwidth exists only with its
        // frequency, so a missing one is blank: the row says "not found"
        // once.
        let three = move |mut row: Row| {
            let second = row.second.take();
            let (text, press) = (row.explanation(), press(&row));
            view! {
                <tr title=text on:click=press>
                    {name(&row)}
                    {cell(row)}
                    <td class="voice-num voice-second">{second}</td>
                </tr>
            }
        };
        view! {
            <table class="voice-table">
                <tbody>{rows.pitch.into_iter().map(two).collect_view()}</tbody>
            </table>
            <table class="voice-table voice-sound">
                <tbody>{rows.sound.into_iter().map(two).collect_view()}</tbody>
            </table>
            {(!rows.formants.is_empty()).then(|| view! {
                <table class="voice-table voice-formants">
                    <colgroup>
                        <col class="voice-col-formant" />
                        <col class="voice-col-freq" />
                        <col class="voice-col-bandwidth" />
                    </colgroup>
                    <thead>
                        <tr class="voice-subhead">
                            <th scope="col">"Formant"</th>
                            <td></td>
                            <th scope="col" class="voice-num">"Bandwidth"</th>
                        </tr>
                    </thead>
                    <tbody>{rows.formants.into_iter().map(three).collect_view()}</tbody>
                </table>
            })}
            <table class="voice-table">
                <tbody>{rows.spectrum.into_iter().map(two).collect_view()}</tbody>
            </table>
            <table class="voice-table voice-syllables">
                <thead>
                    <tr class="voice-subhead">
                        <th scope="colgroup" colspan="2">
                            <div class="voice-subhead-line">
                                <span>"Syllables and pauses"</span>
                                {rows
                                    .noise
                                    .map(|(db, by)| {
                                        view! {
                                            <button
                                                class="voice-warning"
                                                title=noise_title(db, by)
                                                on:click=move |ev| {
                                                    crate::off::explain(state, &ev, noise_title(db, by));
                                                }
                                            >
                                                "Unreliable (noise)"
                                            </button>
                                        }
                                    })}
                            </div>
                        </th>
                    </tr>
                </thead>
                <tbody>{rows.syllables.into_iter().map(two).collect_view()}</tbody>
            </table>
        }
    };

    // Without a recording, the bar above says why there is nothing here.
    view! {
        <Show when=move || is_open.get()>
            <div class="sidebar-panel voice-panel">
                <crate::components::overlay_row::OverlayRow
                    overlay=crate::overlays::Overlay::Voice
                    no_settings=true
                />
                <div class="voice-setting">
                    <VoiceSettingRows suggested=suggested />
                    {move || rate_note().map(|note| view! { <div class="voice-hint">{note}</div> })}
                </div>
                <div class="part-result" class:old=move || voice.is_old() || speech.is_old()>
                    <div class="voice-message">{message}</div>
                    {table}
                </div>
                <div class="voice-actions">
                    <OffButton
                        class="analysis-full-btn"
                        title=keep_title
                        off=keep_off
                        on_press=keep
                    >"Keep as annotations"</OffButton>
                    <button
                        class="copy-report-btn"
                        title="Copy the measures as text"
                        on:click=copy
                    >
                        "Copy"
                    </button>
                </div>
            </div>
        </Show>
    }
}
