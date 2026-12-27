use super::codec::{self, controls_of, decode, encode, lookup, put, Recording};
use super::keys::{fields, Control, Field, LEFT_OUT, POSITION};
use super::*;
use crate::annotations::AnnotationSet;
use crate::focus_stack::FocusRange;
use crate::pip::{LinePart, LinePartsOff};
use crate::setting_table::{checks, entry, table, Kept, Role, Snapshot, Unit, Value as Setting};
use crate::state::PlaybackMode;
use std::collections::HashSet;

mod file;

const REC: Recording = Recording {
    nyquist: 192_000.0,
    duration: 10.0,
};

fn yaml(text: &str) -> Mapping {
    yaml_serde::from_str(text).unwrap()
}

fn text(m: &Mapping) -> String {
    yaml_serde::to_string(m).unwrap()
}

/// `decode` of a `show` and a `hear` given as text.
fn read_scene(show: &str, hear: &str) -> (Snapshot, Vec<String>) {
    decode(&yaml(show), &yaml(hear), REC)
}

fn get<T: Clone + 'static>(s: &Snapshot, key: &str) -> T {
    codec::read(s, key)
}

/// Settings written into an empty scene.
fn written(s: &Snapshot) -> (Mapping, Mapping) {
    let (mut show, mut hear) = (Mapping::new(), Mapping::new());
    put(&mut show, &mut hear, s, REC, |_| true);
    (show, hear)
}

/// Every setting of the table is in a scene, or is left out for a stated
/// reason. When this fails for a new setting: give it a key in `scenes/keys`,
/// a default in `scenes/defaults.rs` and a row in the inventory, or a line in
/// `LEFT_OUT`.
#[test]
fn every_setting_has_a_key_or_a_reason() {
    let coded: HashSet<&str> = fields().iter().flat_map(|f| f.entries.clone()).collect();
    let named: HashSet<&str> = POSITION.iter().chain(LEFT_OUT).map(|(k, _)| *k).collect();
    for e in table().iter().filter(|e| e.role == Role::Setting) {
        assert!(
            coded.contains(e.key) != named.contains(e.key),
            "{}: needs a key in scenes::keys, or a line in LEFT_OUT",
            e.key
        );
    }
    for key in coded.iter().chain(&named) {
        assert!(entry(key).is_some(), "{key} is not in the setting table");
    }
    let defaults = super::defaults::format_defaults();
    for key in &coded {
        assert!(defaults.get(key).is_some(), "{key} has no format default");
    }
    for (key, v) in defaults.iter() {
        let e = entry(key).unwrap_or_else(|| panic!("{key} is not in the table"));
        assert_eq!(v.type_id(), e.value_type(), "{key}");
    }
}

/// A setting that a scene changes and that its control stores is not stored
/// while a scene is open, and "keep these settings" knows how to store it.
#[test]
fn every_stored_setting_has_a_writer() {
    for f in fields() {
        for key in &f.entries {
            if let Kept::LocalStorage(k) = entry(key).unwrap().kept {
                let known = super::stored::WRITERS.iter().any(|(w, _)| *w == k);
                assert!(known, "{key}: {k} has no writer in scenes::stored");
            }
        }
    }
}

#[test]
fn keys_are_unique_and_converted_by_unit() {
    let mut seen = HashSet::new();
    for f in fields() {
        assert!(seen.insert(f.path), "{} twice", f.path);
        let hz = f.entries.iter().any(|k| {
            entry(k).unwrap().unit == Unit::RecordingHz && !checks::NOT_CONVERTIBLE.contains(k)
        });
        assert_eq!(f.recording_hz, hz, "{}", f.path);
    }
}

#[test]
fn a_scene_with_nothing_in_it_is_the_defaults() {
    let (s, problems) = decode(&Mapping::new(), &Mapping::new(), REC);
    assert_eq!(problems, Vec::<String>::new());
    let (show, hear) = written(&s);
    assert_eq!(show, yaml("overlays: {voice: true}"));
    assert_eq!(text(&hear), "{}\n");
}

/// A scene without it is from before v0.5.600, and opens with the user's own.
#[test]
fn a_scene_always_says_whether_pitch_and_formants_show() {
    for on in [true, false] {
        let mut s = super::defaults::format_defaults();
        s.insert("overlays.voice", Setting::new(on));
        let (show, hear) = written(&s);
        let said = lookup(&show, &hear, codec::VOICE_OVERLAY);
        assert_eq!(said, Some(&Value::from(on)));
    }
}

/// Settings where `key` can be read: the mode that uses it, and its Auto off.
fn base_for(key: &str) -> Snapshot {
    let mut s = super::defaults::format_defaults();
    let mode = match key {
        k if k.starts_with("hear.het.") => PlaybackMode::Heterodyne,
        k if k.starts_with("hear.te.") => PlaybackMode::TimeExpansion,
        k if k.starts_with("hear.ps.") => PlaybackMode::PitchShift,
        k if k.starts_with("hear.zc.") => PlaybackMode::ZeroCrossing,
        _ => PlaybackMode::Normal,
    };
    if mode != PlaybackMode::Normal {
        s.insert("hear.mode", Setting::new(mode));
        s.insert("hear.hfr", Setting::new(true));
    }
    if key.starts_with("hear.het.comb.") || key == "hear.het.spacing_hz" {
        s.insert("hear.het.comb", Setting::new(true));
        s.insert("hear.het.carriers_auto", Setting::new(false));
    }
    if key.starts_with("hear.eq.") {
        s.insert(
            "hear.band_pass",
            Setting::new(crate::state::BandpassMode::On),
        );
    }
    if key == "hear.band_hz" {
        s.insert(
            "hear.band_pass",
            Setting::new(crate::state::BandpassMode::On),
        );
        s.insert(
            "hear.band_pass_follows",
            Setting::new(crate::state::BandpassRange::Locked),
        );
    }
    if key.starts_with("hear.formants.") {
        s.insert(
            "hear.band_pass_follows",
            Setting::new(crate::state::BandpassRange::Formants),
        );
    }
    // Every mode but 1:1 comes with HFR on.
    if key == "hear.mode" || key == "hear.gain.db_hfr_on" {
        s.insert("hear.hfr", Setting::new(true));
    }
    for auto in table().iter().filter(|e| e.key.ends_with("auto")) {
        let governs = entry(key)
            .and_then(|e| e.governor)
            .is_some_and(|g| g.by.contains(&auto.key));
        if governs {
            s.insert(auto.key, Setting::new(false));
        }
    }
    if key.starts_with("overlays.detections.min_confidence_") {
        use crate::state::DetectionMethod::*;
        s.insert(
            "overlays.detections.method",
            Setting::new(match key.rsplit('_').next() {
                Some("birdnet") => BirdNet,
                Some("perch") => Perch,
                _ => BirdNetV3,
            }),
        );
    }
    s
}

/// Values that are worked out or put away again when a scene is read, so
/// their sample can't come back by itself.
const NOT_ALONE: &[(&str, &str)] = &[("hear.mode_saved", "a Companion, not in the file")];

#[test]
fn every_default_and_sample_goes_through_yaml() {
    let mut skipped = Vec::new();
    for f in fields() {
        for key in &f.entries {
            if NOT_ALONE.iter().any(|(k, _)| k == key) {
                continue;
            }
            let e = entry(key).unwrap();
            for v in [e.default_value(), e.sample_value()] {
                let mut s = base_for(key);
                s.insert(key, v.clone());
                let (show, hear) = written(&s);
                // As text, as in a file.
                let (show, hear) = (yaml(&text(&show)), yaml(&text(&hear)));
                let (back, problems) = decode(&show, &hear, REC);
                assert_eq!(problems, Vec::<String>::new(), "{key} {v:?}");
                if back.get(key) != Some(&v) {
                    skipped.push(format!(
                        "{key}: {v:?} came back as {:?} from {}{}",
                        back.get(key),
                        text(&show),
                        text(&hear)
                    ));
                }
                // The scene is the same when saved again.
                assert_eq!(encode(&back, REC), encode(&s, REC), "{key} {v:?}");
            }
        }
    }
    assert!(skipped.is_empty(), "{}", skipped.join("\n"));
}

/// Rule 10 of the draft: `on`, `off`, `yes` and `no` read as true and false
/// in some YAML readers, so they are neither keys nor values.
#[test]
fn no_word_that_yaml_reads_as_true_or_false() {
    fn walk(v: &Value, path: &str) {
        let check = |s: &str| {
            assert!(
                !["on", "off", "yes", "no", "y", "n"].contains(&s.to_lowercase().as_str()),
                "{path}: {s}"
            );
        };
        match v {
            Value::String(s) => check(s),
            Value::Sequence(l) => l.iter().for_each(|v| walk(v, path)),
            Value::Mapping(m) => m.iter().for_each(|(k, v)| {
                check(k.as_str().unwrap());
                walk(v, path);
            }),
            _ => {}
        }
    }
    for f in fields() {
        f.path
            .split('.')
            .for_each(|p| walk(&Value::from(p), f.path));
        for key in &f.entries {
            for v in [
                entry(key).unwrap().default_value(),
                entry(key).unwrap().sample_value(),
            ] {
                let mut s = base_for(key);
                s.insert(key, v);
                if let Some(y) = encode(&s, REC).get(f.path) {
                    walk(y, f.path);
                }
            }
        }
    }
}

/// A value from someone else's file must not stop the app.
#[test]
fn bad_values_give_the_default_and_are_reported() {
    let bad = [
        "show: {view: 3}",
        "show: {freq_hz: 5}",
        "show: {range_db: loud}",
        "show: {fft: 3}",
        "show: {fft: 0}",
        "show: {three_d: {tilt_deg: .nan}}",
        "show: {contrast: .inf}",
        "hear: {hfr: maybe}",
        "hear: {mode: karaoke}",
        "hear: {mode: time_expansion, factor: .nan}",
        "hear: {hfr: true, gain: {db: [1]}}",
    ];
    for t in bad {
        let v: Value = yaml_serde::from_str(t).unwrap();
        let block = |k| {
            v.get(k)
                .and_then(Value::as_mapping)
                .cloned()
                .unwrap_or_default()
        };
        let (_, problems) = decode(&block("show"), &block("hear"), REC);
        assert_eq!(problems.len(), 1, "{t}: {problems:?}");
    }
}

/// Every kind of value at every key: nothing panics, and what comes out is
/// a value that the app's own controls could have set.
#[test]
fn any_value_at_any_key_is_safe() {
    let mut values: Vec<Value> = [
        "0",
        "-1",
        "1e300",
        "-1e300",
        ".nan",
        ".inf",
        "3",
        "''",
        "auto",
        "none",
        "true",
        "[]",
        "{}",
        "[1]",
        "[.nan, 5]",
        "[5, 1]",
        "[none, none]",
        "[1e300, -5]",
        "[0, 0]",
        "~",
        "!x 5",
        "18446744073709551615",
        "[a, b, c]",
        "{a: 1}",
    ]
    .iter()
    .map(|t| yaml_serde::from_str(t).unwrap())
    .collect();
    values.push(Value::Sequence(vec![Value::from(7); 100_000]));
    values.push(Value::Sequence(vec![Value::from("Myotis"); 100_000]));
    values.push(Value::from("x".repeat(1_000_000)));
    let finite = |s: &Snapshot, path: &str| {
        for (key, v) in s.iter() {
            let ok = v.get::<f64>().is_none_or(|x| x.is_finite())
                && v.get::<f32>().is_none_or(|x| x.is_finite())
                && v.get::<(f64, f64)>()
                    .is_none_or(|(a, b)| a <= b && b.is_finite());
            assert!(ok, "{path}: {key} is {v:?}");
        }
    };
    for f in fields() {
        for v in &values {
            for mode in [
                "direct",
                "heterodyne",
                "time_expansion",
                "pitch_shift",
                "zero_crossing",
            ] {
                let (mut show, mut hear) = (Mapping::new(), Mapping::new());
                hear.insert("mode".into(), mode.into());
                let mut value = v.clone();
                let parts: Vec<&str> = f.path.split('.').collect();
                for p in parts[2..].iter().rev() {
                    let mut m = Mapping::new();
                    m.insert((*p).into(), value);
                    value = Value::Mapping(m);
                }
                let root = if parts[0] == "show" {
                    &mut show
                } else {
                    &mut hear
                };
                root.insert(parts[1].into(), value);
                let (s, _) = decode(&show, &hear, REC);
                finite(&s, f.path);
                let short = |key: &str| {
                    if let Some(l) = s.get(key).and_then(Setting::get::<Vec<usize>>) {
                        assert!(l.len() <= 200, "{key}: {} items", l.len());
                    }
                };
                table().iter().for_each(|e| short(e.key));
                if !f.path.starts_with("hear.") {
                    break;
                }
            }
        }
    }
    // Also with no facts about the recording.
    let none = Recording {
        nyquist: 0.0,
        duration: 0.0,
    };
    decode(&yaml("freq_hz: [5, 9]"), &yaml("hfr: true"), none);
}

#[test]
fn numbers_out_of_range_go_to_the_nearest_allowed_one() {
    let (s, problems) = read_scene("three_d: {tilt_deg: 5000}", "gain: {db: 900}");
    assert_eq!(problems, Vec::<String>::new());
    assert!(get::<f64>(&s, "view.three_d_tilt_deg") <= 90.0);
    assert!(get::<f64>(&s, "hear.gain.db_hfr_off") <= 60.0);
    // A frequency range above what the recording holds.
    let (s, _) = read_scene("freq_hz: [300000, 400000]", "");
    assert_eq!(
        get::<(Option<f64>, Option<f64>)>(&s, "view.freq_range_hz"),
        (None, None)
    );
}

#[test]
fn the_mode_decides_what_factor_and_then_mean() {
    let (s, p) = read_scene("", "mode: time_expansion\nfactor: 16");
    assert_eq!(p, Vec::<String>::new());
    assert_eq!(get::<f64>(&s, "hear.te.factor"), 16.0);
    assert!(!get::<bool>(&s, "hear.te.factor_auto"));
    assert!(get::<bool>(&s, "hear.ps.factor_auto"));
    // The app has no HET, TE, PS or ZC without HFR.
    assert!(get::<bool>(&s, "hear.hfr"));
    let (s, _) = read_scene("", "mode: zero_crossing\nfactor: 16");
    assert_eq!(get::<f64>(&s, "hear.zc.division"), 16.0);
    assert!(get::<bool>(&s, "hear.te.factor_auto"));
}

/// The peak that the HFR band was set around is a key of its own, and a scene
/// from before that key has no peak.
#[test]
fn the_marked_peak_of_the_hfr_band_is_kept() {
    let band = |s: &Snapshot| get::<FocusRange>(s, "hear.hfr_band_hz");
    let mut s = super::defaults::format_defaults();
    let peak = FocusRange::new(44_500.0, 45_500.0).with_mark(Some(45_000.0));
    s.insert("hear.hfr_band_hz", Setting::new(peak));
    let (show, mut hear) = written(&s);
    assert_eq!(
        text(&hear),
        "hfr_band_hz:\n- 44500\n- 45500\nhfr_mark_hz: 45000\n"
    );
    let (back, problems) = decode(&show, &hear, REC);
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(band(&back), peak);

    // Read at a tenth of the rate, the peak is still in the band.
    let rc = crate::te_correction::RateChange::new(441_000, 44_100);
    codec::convert(&mut Mapping::new(), &mut hear, rc);
    assert_eq!(hear["hfr_mark_hz"].as_f64(), Some(4_500.0));

    let (none, problems) = read_scene("{}", "hfr_band_hz: [44500, 45500]");
    assert_eq!(problems, Vec::<String>::new());
    assert_eq!(band(&none), FocusRange::new(44_500.0, 45_500.0));

    let (outside, problems) = read_scene("{}", "hfr_band_hz: [44500, 45500]\nhfr_mark_hz: 60000");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(band(&outside), FocusRange::new(44_500.0, 45_500.0));
}

#[test]
fn an_auto_value_is_auto_whatever_the_app_worked_out() {
    let mut a = super::defaults::format_defaults();
    a.insert("hear.mode", Setting::new(PlaybackMode::Heterodyne));
    a.insert("hear.hfr", Setting::new(true));
    let mut b = a.clone();
    b.insert("hear.het.carrier_hz", Setting::new(33_000.0_f64));
    b.insert("view.range_db", Setting::new(71.0_f32));
    assert_eq!(encode(&a, REC), encode(&b, REC));
    b.insert("hear.het.carrier_auto", Setting::new(false));
    let changed = encode(&b, REC).changed_from(&encode(&a, REC));
    assert_eq!(changed.len(), 1);
    assert_eq!(controls_of(&changed), (vec![Control::Mode], 1));
}

#[test]
fn saving_a_change_leaves_the_rest_of_the_scene_as_it_was() {
    let mut show = yaml(
        "future: {a: [1, 2]}\nfreq_hz: [15000, 60000]\nfft: 9999\n\
         three_d: {spin: 4, tilt_deg: 30}\ntime_secs: [1, 2]\n",
    );
    let mut hear = yaml("mode: opera\nhfr: true\n");
    let (mut now, problems) = decode(&show, &hear, REC);
    assert_eq!(problems.len(), 2, "{problems:?}");
    let before = encode(&now, REC);
    now.insert("view.three_d_tilt_deg", Setting::new(60.0_f64));
    now.insert("hear.gain.db_hfr_on", Setting::new(6.0_f64));
    let changed = encode(&now, REC).changed_from(&before);
    let picked = |f: &Field| changed.iter().any(|c| c.path == f.path);
    put(&mut show, &mut hear, &now, REC, picked);
    // The keys and values this version does not know, and its position,
    // are still there.
    assert_eq!(
        show,
        yaml(
            "future: {a: [1, 2]}\nfreq_hz: [15000, 60000]\nfft: 9999\n\
             three_d: {spin: 4, tilt_deg: 60}\ntime_secs: [1, 2]\n"
        )
    );
    assert_eq!(hear.get("mode"), Some(&Value::from("opera")));
    assert_eq!(lookup(&show, &hear, "hear.gain.db"), Some(&Value::from(6)));
    // Back at its default, a key goes, and its block when nothing is left.
    now.insert("hear.gain.db_hfr_on", Setting::new(0.0_f64));
    put(&mut show, &mut hear, &now, REC, |f| {
        f.path == "hear.gain.db"
    });
    assert_eq!(hear.get("gain"), None);
}

/// Until version 0.5.588 the pitch range followed from "Formants up to", and
/// `pitch_hz` did not exist.
#[test]
fn a_scene_without_a_voice_pitch_range_keeps_the_one_it_had() {
    let pitch = |show: &str| {
        let (s, problems) = read_scene(show, "");
        assert_eq!(problems, Vec::<String>::new(), "{show}");
        get::<(f32, f32)>(&s, "overlays.voice.pitch_hz")
    };
    assert_eq!(pitch("{}"), (60.0, 600.0));
    assert_eq!(pitch("voice: {formants_up_to_hz: 22000}"), (240.0, 2400.0));
    assert_eq!(pitch("voice: {formants_up_to_hz: 2750}"), (30.0, 300.0));
    // Moved below the formant limit.
    assert_eq!(
        pitch("voice: {formants_up_to_hz: 2000, pitch_hz: [100, 9000]}"),
        (100.0, 2000.0)
    );
}

#[test]
fn every_voice_preset_comes_back_from_a_scene() {
    use crate::voice::{VoicePreset, VoiceSettings};
    let custom = VoiceSettings {
        pitch_hz: (60.0, 600.0),
        formants_up_to_hz: Some(8000.0),
        min_pause_s: 0.15,
    };
    let presets = VoicePreset::PEOPLE
        .into_iter()
        .chain(VoicePreset::ANIMALS)
        .map(VoicePreset::settings);
    for v in presets.chain([custom]) {
        let mut s = super::defaults::format_defaults();
        s.insert(
            "overlays.voice.formants_up_to",
            Setting::new(v.formants_up_to_hz),
        );
        s.insert("overlays.voice.pitch_hz", Setting::new(v.pitch_hz));
        s.insert("overlays.voice.min_pause_s", Setting::new(v.min_pause_s));
        let (show, hear) = written(&s);
        let (back, problems) = decode(&yaml(&text(&show)), &yaml(&text(&hear)), REC);
        assert_eq!(problems, Vec::<String>::new());
        let back = VoiceSettings {
            pitch_hz: get(&back, "overlays.voice.pitch_hz"),
            formants_up_to_hz: get(&back, "overlays.voice.formants_up_to"),
            min_pause_s: get(&back, "overlays.voice.min_pause_s"),
        };
        assert_eq!(back, v, "{}", text(&show));
    }
}

#[test]
fn a_scene_from_before_newer_line_drawing_parts_is_without_them() {
    let off = |show: &str| {
        let (s, problems) = read_scene(show, "{}");
        assert!(problems.is_empty(), "{problems:?}");
        get::<LinePartsOff>(&s, "view.pip.drawing_off")
    };
    let only = LinePartsOff::from_iter([
        LinePart::ToneOrNoise,
        LinePart::FlagColours,
        LinePart::Played,
    ]);
    assert_eq!(off("picture_in_picture: { line_drawing: true }"), only);
    // Also when the scene has a list of hidden parts, which can't name them.
    let older = off("picture_in_picture: { line_drawing_hidden: [older_lines] }");
    assert_eq!(older, only.with(LinePart::Older, true));
    // A scene with every part says that it has the newer ones.
    let mut s = super::defaults::format_defaults();
    s.insert(
        "view.pip.drawing_off",
        Setting::new(LinePartsOff::default()),
    );
    let show = text(&written(&s).0);
    assert!(show.contains("line_drawing_added:"), "{show}");
    assert!(!show.contains("line_drawing_hidden"), "{show}");
    assert_eq!(off(&show), LinePartsOff::default());
    // One newer part on, one older part off.
    let mixed = LinePartsOff::from_iter([LinePart::FlagColours, LinePart::Beats]);
    s.insert("view.pip.drawing_off", Setting::new(mixed));
    assert_eq!(off(&text(&written(&s).0)), mixed);
}

#[test]
fn the_older_words_for_gaps_between_calls_are_still_read() {
    for word in ["double_image", "split_rings"] {
        let show = format!("picture_in_picture: {{ line_drawing_hidden: [older_lines, {word}] }}");
        let (s, problems) = read_scene(&show, "{}");
        assert!(problems.is_empty(), "{problems:?}");
        let off = get::<LinePartsOff>(&s, "view.pip.drawing_off");
        assert!(off.has(LinePart::CallGaps) && off.has(LinePart::Older));
        let show = text(&written(&s).0);
        assert!(show.contains("call_gaps") && !show.contains(word), "{show}");
    }
}
