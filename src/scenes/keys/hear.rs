//! The keys of `hear`: `docs/settings-inventory.md` 2.3 to 2.7.
//!
//! `freq_hz`, `factor` and `then` hold the values of the scene's own mode,
//! and `het` and `ps` apply only in those modes. A scene does not state the
//! values of the other modes, so opening it gives them their defaults.

use super::parts::{choice, field, float, or_auto, set, switch};
use super::show::MAX_HZ;
use super::{Control, Field};
use crate::audio::source::ChannelView;
use crate::dsp::filters::BandMode;
use crate::dsp::formant_follow::{FormantGaps, FORMANTS, WIDTH_HZ};
use crate::dsp::pitch_shift::PitchFactor;
use crate::focus_stack::FocusRange;
use crate::scenes::codec::{num, number, pair, read, Recording};
use crate::setting_table::Snapshot;
use crate::state::*;
use yaml_serde::Value as Yaml;

const HFR: Option<Control> = Some(Control::Hfr);
const MODE: Option<Control> = Some(Control::Mode);
const PASS: Option<Control> = Some(Control::Pass);
const GAIN: Option<Control> = Some(Control::Gain);
const NOISE: Option<Control> = Some(Control::Noise);

/// Highest channel number read from a file.
const MAX_CHANNEL: u64 = 1024;
/// Largest pitch shift or time expansion.
const MAX_FACTOR: f64 = 256.0;

fn mode(s: &Snapshot) -> PlaybackMode {
    read(s, "hear.mode")
}

fn het(s: &Snapshot) -> bool {
    mode(s) == PlaybackMode::Heterodyne
}

pub(super) fn fields() -> Vec<Field> {
    let mut out = vec![
        channels(),
        choice(
            "hear.mode",
            "hear.mode",
            MODE,
            &[
                (PlaybackMode::Normal, "direct"),
                (PlaybackMode::Heterodyne, "heterodyne"),
                (PlaybackMode::TimeExpansion, "time_expansion"),
                (PlaybackMode::PitchShift, "pitch_shift"),
                (PlaybackMode::ZeroCrossing, "zero_crossing"),
            ],
        ),
    ];
    out.extend(mode_values());
    out.extend(band());
    out.extend(gain_and_noise());
    out
}

/// A factor: 1 to 256, or -256 to -1 for faster and higher. Between -1 and 1
/// is no change.
fn factor(y: &Yaml) -> Result<f64, String> {
    let x = number(y, -MAX_FACTOR, MAX_FACTOR)?;
    Ok(if x.abs() < 1.0 { 1.0 } else { x })
}

fn time_factor(path: &'static str, key: &'static str) -> Field {
    field(
        path,
        &[key],
        MODE,
        move |s| Some(num(read::<f64>(s, key))),
        move |y, s| {
            set(s, key, factor(y)?);
            Ok(())
        },
    )
}

fn pitch_factor(path: &'static str, key: &'static str) -> Field {
    field(
        path,
        &[key],
        MODE,
        move |s| Some(num(read::<PitchFactor>(s, key).signed())),
        move |y, s| {
            set(s, key, PitchFactor::from_signed(factor(y)?));
            Ok(())
        },
    )
}

/// One key whose settings depend on the mode: the field for the mode in use,
/// if it has one.
fn by_mode(path: &'static str, modes: Vec<(PlaybackMode, Field)>) -> Field {
    let mut entries: Vec<&'static str> = Vec::new();
    for (_, f) in &modes {
        entries.extend(&f.entries);
    }
    let modes = std::sync::Arc::new(modes);
    let write = modes.clone();
    let pick = |modes: &[(PlaybackMode, Field)], s: &Snapshot| {
        let now = mode(s);
        modes.iter().position(|(m, _)| *m == now)
    };
    Field {
        path,
        entries,
        control: MODE,
        recording_hz: false,
        write: Box::new(move |s, rec| pick(&write, s).and_then(|i| (write[i].1.write)(s, rec))),
        read: Box::new(move |y, s| match pick(&modes, s) {
            Some(i) => (modes[i].1.read)(y, s),
            None => Ok(()),
        }),
    }
}

fn mode_values() -> Vec<Field> {
    const FACTOR: &str = "hear.factor";
    const PITCH: &str = "hear.then.pitch_shift";
    const TE: &str = "hear.then.time_expansion";
    vec![
        or_auto(
            "hear.het.carrier_auto",
            float("hear.freq_hz", "hear.het.carrier_hz", MODE, (0.0, MAX_HZ)),
        )
        .hz()
        .when(het),
        by_mode(
            FACTOR,
            vec![
                (
                    PlaybackMode::TimeExpansion,
                    or_auto("hear.te.factor_auto", time_factor(FACTOR, "hear.te.factor")),
                ),
                (
                    PlaybackMode::PitchShift,
                    or_auto(
                        "hear.ps.factor_auto",
                        pitch_factor(FACTOR, "hear.ps.factor"),
                    ),
                ),
                (
                    PlaybackMode::ZeroCrossing,
                    float(FACTOR, "hear.zc.division", MODE, (2.0, 32.0)),
                ),
            ],
        ),
        by_mode(
            PITCH,
            vec![
                (
                    PlaybackMode::Heterodyne,
                    or_auto(
                        "hear.het.then_pitch_auto",
                        pitch_factor(PITCH, "hear.het.then_pitch"),
                    ),
                ),
                (
                    PlaybackMode::TimeExpansion,
                    pitch_factor(PITCH, "hear.te.then_pitch"),
                ),
                (
                    PlaybackMode::ZeroCrossing,
                    pitch_factor(PITCH, "hear.zc.then_pitch"),
                ),
            ],
        ),
        by_mode(
            TE,
            vec![
                (
                    PlaybackMode::Heterodyne,
                    time_factor(TE, "hear.het.then_te"),
                ),
                (PlaybackMode::PitchShift, time_factor(TE, "hear.ps.then_te")),
                (
                    PlaybackMode::ZeroCrossing,
                    time_factor(TE, "hear.zc.then_te"),
                ),
            ],
        ),
        carriers().when(het),
        or_auto(
            "hear.het.range_auto",
            float(
                "hear.het.range_hz",
                "hear.het.range_hz",
                MODE,
                (1_000.0, 30_000.0),
            ),
        )
        .when(het),
        float(
            "hear.het.spacing_hz",
            "hear.het.spacing_hz",
            MODE,
            (5_000.0, 100_000.0),
        )
        .hz()
        .when(|s| het(s) && !read::<bool>(s, "hear.het.carriers_auto")),
        float(
            "hear.het.comb.band_width_hz",
            "hear.het.comb.band_width_hz",
            MODE,
            (2_000.0, 20_000.0),
        )
        .hz()
        .when(het),
        comb_part("hear.het.comb.edge_hz", 0.0).hz().when(het),
        float(
            "hear.het.comb.heard_low_hz",
            "hear.het.comb.heard_low_hz",
            MODE,
            (100.0, 10_000.0),
        )
        .when(het),
        comb_part("hear.het.comb.step_hz", 500.0).when(het),
        switch(
            "hear.het.comb.left_to_right",
            "hear.het.comb.left_to_right",
            MODE,
        )
        .when(het),
        float(
            "hear.ps.offset_hz",
            "hear.ps.offset_hz",
            MODE,
            (-10_000.0, 10_000.0),
        )
        .when(|s| mode(s) == PlaybackMode::PitchShift),
    ]
}

/// A part of the comb that goes up to one band width. 0, or `least` and up.
fn comb_part(key: &'static str, least: f64) -> Field {
    field(
        key,
        &[key],
        MODE,
        move |s| Some(num(read::<f64>(s, key))),
        move |y, s| {
            let width: f64 = read(s, "hear.het.comb.band_width_hz");
            let x = number(y, 0.0, width)?;
            set(s, key, if x < least / 2.0 { 0.0 } else { x.max(least) });
            Ok(())
        },
    )
}

/// `auto`, 1 to 5, or `comb`.
fn carriers() -> Field {
    const AUTO: &str = "hear.het.carriers_auto";
    const COUNT: &str = "hear.het.carrier_count";
    const COMB: &str = "hear.het.comb";
    field(
        "hear.het.carriers",
        &[AUTO, COUNT, COMB],
        MODE,
        |s| {
            Some(if read::<bool>(s, AUTO) {
                Yaml::from("auto")
            } else if read::<bool>(s, COMB) {
                Yaml::from("comb")
            } else {
                Yaml::from(read::<u32>(s, COUNT))
            })
        },
        |y, s| {
            match y.as_str() {
                Some("auto") => set(s, AUTO, true),
                Some("comb") => {
                    set(s, AUTO, false);
                    set(s, COMB, true);
                }
                _ => {
                    let n = number(y, 1.0, 5.0)?.round() as u32;
                    set(s, AUTO, false);
                    set(s, COMB, false);
                    set(s, COUNT, n);
                }
            }
            Ok(())
        },
    )
}

/// True while the band-pass has edges of its own, not the HFR band's.
fn own_edges(s: &Snapshot) -> bool {
    read::<BandpassMode>(s, "hear.band_pass") != BandpassMode::Auto
        && read::<BandpassRange>(s, "hear.band_pass_follows") == BandpassRange::Locked
}

fn follows_formants(s: &Snapshot) -> bool {
    read::<BandpassRange>(s, "hear.band_pass_follows") == BandpassRange::Formants
}

/// The numbers of the formants: `[1, 2]`.
fn formant_picks() -> Field {
    const KEY: &str = "hear.formants.picks";
    field(
        KEY,
        &[KEY],
        PASS,
        |s| {
            let picks = read::<[bool; FORMANTS]>(s, KEY);
            let numbers = (1..=FORMANTS as u64).filter(|n| picks[*n as usize - 1]);
            Some(Yaml::Sequence(numbers.map(Yaml::from).collect()))
        },
        |y, s| {
            let mut picks = [false; FORMANTS];
            for n in y.as_sequence().ok_or("not a list")? {
                let n = n.as_u64().and_then(|n| usize::try_from(n).ok());
                let pick = n.and_then(|n| picks.get_mut(n.checked_sub(1)?));
                *pick.ok_or("not a number from 1 to 4")? = true;
            }
            if !picks.contains(&true) {
                return Err("no formant".into());
            }
            set(s, KEY, picks);
            Ok(())
        },
    )
}

/// In Auto the app sets the band-pass's quality and levels itself.
fn by_hand(s: &Snapshot) -> bool {
    read::<BandpassMode>(s, "hear.band_pass") != BandpassMode::Auto
}

fn band() -> Vec<Field> {
    const DB: (f64, f64) = (-60.0, 6.0);
    vec![
        switch("hear.hfr", "hear.hfr", HFR),
        hfr_band(),
        hfr_mark(),
        choice(
            "hear.band_pass",
            "hear.band_pass",
            PASS,
            &[
                (BandpassMode::Off, "none"),
                (BandpassMode::Auto, "auto"),
                (BandpassMode::On, "manual"),
            ],
        ),
        choice(
            "hear.band_pass_follows",
            "hear.band_pass_follows",
            PASS,
            &[
                (BandpassRange::FollowFocus, "hfr_band"),
                (BandpassRange::Locked, "locked"),
                (BandpassRange::Formants, "formants"),
            ],
        ),
        formant_picks().when(follows_formants),
        float(
            "hear.formants.width_hz",
            "hear.formants.width_hz",
            PASS,
            WIDTH_HZ,
        )
        .when(follows_formants),
        choice(
            "hear.formants.gaps",
            "hear.formants.gaps",
            PASS,
            &[
                (FormantGaps::Hold, "last_band"),
                (FormantGaps::Mute, "silence"),
                (FormantGaps::All, "all_sound"),
            ],
        )
        .when(follows_formants),
        band_hz().when(own_edges),
        choice(
            "hear.band_pass_quality",
            "hear.band_pass_quality",
            PASS,
            &[
                (FilterQuality::Fast, "fast"),
                (FilterQuality::Spectral, "hq"),
            ],
        )
        .when(by_hand),
        field(
            "hear.eq.bands",
            &["hear.eq.bands"],
            PASS,
            |s| {
                Some(Yaml::from(match read::<BandMode>(s, "hear.eq.bands") {
                    BandMode::TwoBand => 2,
                    BandMode::ThreeBand => 3,
                    BandMode::FourBand => 4,
                }))
            },
            |y, s| {
                let bands = match y.as_u64() {
                    Some(2) => BandMode::TwoBand,
                    Some(3) => BandMode::ThreeBand,
                    Some(4) => BandMode::FourBand,
                    _ => return Err("not 3 or 4".into()),
                };
                set(s, "hear.eq.bands", bands);
                Ok(())
            },
        ),
        float("hear.eq.above_db", "hear.eq.above_db", PASS, DB).when(by_hand),
        float("hear.eq.harmonics_db", "hear.eq.harmonics_db", PASS, DB),
        float("hear.eq.band_db", "hear.eq.band_db", PASS, DB).when(by_hand),
        float("hear.eq.below_db", "hear.eq.below_db", PASS, DB).when(by_hand),
    ]
}

/// `[low, high]`, or `auto` when the recording has no band set: HFR then
/// picks one when it is turned on.
fn hfr_band() -> Field {
    const KEY: &str = "hear.hfr_band_hz";
    field(
        KEY,
        &[KEY],
        HFR,
        |s| {
            let r = read::<FocusRange>(s, KEY);
            Some(if r.is_active() {
                Yaml::Sequence(vec![num(r.lo), num(r.hi)])
            } else {
                Yaml::from("auto")
            })
        },
        |y, s| {
            let range = if y.as_str() == Some("auto") {
                FocusRange::inactive()
            } else {
                let (lo, hi) = pair(y)?;
                FocusRange::new(number(lo, 0.0, MAX_HZ)?, number(hi, 0.0, MAX_HZ)?)
            };
            if y.as_str() != Some("auto") && !range.is_active() {
                return Err("the high edge is not above the low edge".into());
            }
            set(s, KEY, range);
            Ok(())
        },
    )
    .hz()
}

/// The peak that the HFR band was set around, or `none`. Part of the same
/// setting as the band, so it is read after the band.
fn hfr_mark() -> Field {
    const BAND: &str = "hear.hfr_band_hz";
    field(
        "hear.hfr_mark_hz",
        &[BAND],
        HFR,
        |s| {
            let mark = read::<FocusRange>(s, BAND).mark;
            Some(mark.map_or_else(|| Yaml::from("none"), num))
        },
        |y, s| {
            let mut band = read::<FocusRange>(s, BAND);
            band.mark = None;
            if y.as_str() != Some("none") {
                band = band.with_mark(Some(number(y, 0.0, MAX_HZ)?));
                if band.mark.is_none() {
                    return Err("outside the HFR band".into());
                }
            }
            set(s, BAND, band);
            Ok(())
        },
    )
    .hz()
}

/// `[low, high]`, with `none` for a side that is not filtered. `none` alone
/// leaves both sides open. The app holds an open edge as 0 Hz or the
/// recording's highest frequency.
fn band_hz() -> Field {
    const KEY: &str = "hear.band_hz";
    let mut f = field(
        KEY,
        &[KEY],
        PASS,
        |_| None,
        |y, s| {
            let open = (0.0, MAX_HZ);
            let edges = if y.as_str() == Some("none") {
                open
            } else {
                let (lo, hi) = pair(y)?;
                let edge = |v: &Yaml, open: f64| match v.as_str() {
                    Some("none") => Ok(open),
                    _ => number(v, 0.0, MAX_HZ),
                };
                (edge(lo, open.0)?, edge(hi, open.1)?)
            };
            if edges.1 <= edges.0 {
                return Err("the high edge is not above the low edge".into());
            }
            set(s, KEY, edges);
            Ok(())
        },
    )
    .hz();
    f.write = Box::new(|s, rec: Recording| {
        let (lo, hi) = read::<(f64, f64)>(s, KEY);
        let none = || Yaml::from("none");
        let low = if lo <= 0.0 { none() } else { num(lo) };
        let high = if hi >= rec.nyquist { none() } else { num(hi) };
        Some(Yaml::Sequence(vec![low, high]))
    });
    f
}

fn gain_and_noise() -> Vec<Field> {
    vec![
        choice(
            "hear.gain.mode",
            "hear.gain.mode",
            GAIN,
            &[
                (GainMode::Off, "none"),
                (GainMode::Manual, "manual"),
                (GainMode::AutoPeak, "peak"),
                (GainMode::Adaptive, "agc"),
            ],
        ),
        gain_db(),
        choice(
            "hear.gain.peak_from",
            "hear.gain.peak_from",
            GAIN,
            &[
                (PeakSource::First30s, "first_30s"),
                (PeakSource::FullWave, "whole"),
                (PeakSource::Selection, "selection"),
                (PeakSource::Processed, "processed"),
            ],
        ),
        switch("hear.noise.notch", "hear.noise.notch", NOISE),
        switch("hear.noise.reduction", "hear.noise.reduction", NOISE),
        float(
            "hear.noise.reduction_strength",
            "hear.noise.reduction_strength",
            NOISE,
            (0.0, 2.0),
        ),
    ]
}

/// The gain for the scene's HFR state. The gain for the other state is not
/// in the scene and starts at 0.
fn gain_db() -> Field {
    const OFF: &str = "hear.gain.db_hfr_off";
    const ON: &str = "hear.gain.db_hfr_on";
    let key = |s: &Snapshot| if read::<bool>(s, "hear.hfr") { ON } else { OFF };
    field(
        "hear.gain.db",
        &[OFF, ON],
        GAIN,
        move |s| Some(num(read::<f64>(s, key(s)))),
        move |y, s| {
            let key = key(s);
            set(s, key, number(y, -12.0, 60.0)?);
            Ok(())
        },
    )
}

/// Channels are counted from 1, as in `generated`.
fn channels() -> Field {
    const KEY: &str = "hear.channels";
    const WORDS: &[(ChannelView, &str)] = &[
        (ChannelView::Stereo, "stereo"),
        (ChannelView::MonoMix, "mono"),
        (ChannelView::Channel(0), "left"),
        (ChannelView::Channel(1), "right"),
        (ChannelView::Difference, "difference"),
        (ChannelView::StereoMix, "stereo_mix"),
    ];
    field(
        KEY,
        &[KEY],
        Some(Control::Channels),
        |s| match read::<ChannelView>(s, KEY) {
            ChannelView::Channel(c) if c > 1 => Some(Yaml::from(c + 1)),
            ChannelView::Pair(a, b) => {
                Some(Yaml::Sequence(vec![Yaml::from(a + 1), Yaml::from(b + 1)]))
            }
            view => super::parts::name_of(WORDS, &view),
        },
        |y, s| {
            let one = |y: &Yaml| match y.as_u64() {
                Some(n) if (1..=MAX_CHANNEL).contains(&n) => Ok(n as u32 - 1),
                _ => Err(String::from("not a channel number")),
            };
            let view = if y.is_sequence() {
                let (a, b) = pair(y)?;
                ChannelView::Pair(one(a)?, one(b)?)
            } else if y.is_number() {
                ChannelView::Channel(one(y)?)
            } else {
                super::parts::from_name(WORDS, y)?
            };
            set(s, KEY, view);
            Ok(())
        },
    )
}
