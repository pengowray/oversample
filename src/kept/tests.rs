use super::makers::{self, call_parts, CallKeep};
use super::record::{to_file_value, ChannelMix, ChannelsRead, GeneratedEntry, KeptRecord};
use crate::annotations::{Annotation, AnnotationSet};
use crate::audio::source::ChannelView;
use crate::call_annotations::AnnotateWhat;
use crate::dsp::call_detect::{CallScanParams, DETECTOR_ID};
use oversample_core::audio::channel_layout::{self, ChannelLayout};

const T1: &str = "2026-12-09T08:10:00.000Z";
const T2: &str = "2026-12-09T09:00:00.000Z";

fn tagged(id: &str, tag: &str, created: &str) -> Annotation {
    serde_json::from_value(serde_json::json!({
        "id": id, "type": "Region", "time_start": 1.0, "time_end": 1.1,
        "tags": ["call", tag], "created_at": created, "modified_at": created,
    }))
    .unwrap()
}

fn set_yaml(generated: &str, annotations: &[Annotation]) -> AnnotationSet {
    let mut text = String::from(
        "version: 3\nid: set\napp_version: 0.5.0\nfile_identity:\n  filename: bat.wav\n  file_size: 1000\n",
    );
    text.push_str(generated);
    let mut set: AnnotationSet = yaml_serde::from_str(&text).unwrap();
    set.annotations = annotations.to_vec();
    set
}

fn call_record(made_at: &str) -> KeptRecord {
    let params = CallScanParams {
        min_call_ms: 1.3,
        threshold_db: 12.5,
        ..CallScanParams::default()
    };
    KeptRecord::new(
        DETECTOR_ID,
        made_at,
        384_000,
        &ChannelsRead {
            channels: vec![1, 2],
            mix: Some(ChannelMix::Average),
        },
        to_file_value(&CallKeep {
            what: AnnotateWhat::TrainsWithCalls,
            bat_calls_only: true,
        }),
        to_file_value(&params),
    )
}

fn auto(id: &str) -> String {
    format!("auto={id}")
}

#[test]
fn a_record_is_written_with_its_settings_and_read_back() {
    let mut set = set_yaml("", &[tagged("a", &auto(DETECTOR_ID), T1)]);
    set.generated.put(call_record(T1));
    let text = yaml_serde::to_string(&set).unwrap();
    // Numbers keep the digits they were set with.
    assert!(text.contains("min_call_ms: 1.3\n"), "{text}");
    assert!(text.contains("threshold_db: 12.5\n"), "{text}");
    assert!(text.contains("what: trains_with_calls"), "{text}");
    assert!(text.contains("channel_mix: average"), "{text}");
    // `generated` comes before `noise_profile` and after the annotations.
    assert!(text.find("generated:").unwrap() > text.find("annotations:").unwrap());
    let back: AnnotationSet = yaml_serde::from_str(&text).unwrap();
    assert_eq!(back.generated, set.generated);
    let Some(GeneratedEntry::Record(r)) = back.generated.record_for(DETECTOR_ID, &back.annotations)
    else {
        panic!("no record");
    };
    let (params, kept) = call_parts(r).unwrap();
    assert_eq!(params.min_call_ms, 1.3);
    assert_eq!(params.threshold_db, 12.5);
    assert_eq!(kept.what, AnnotateWhat::TrainsWithCalls);
}

#[test]
fn the_detector_settings_are_written_under_these_names() {
    let v = to_file_value(&CallScanParams::default());
    let yaml_serde::Value::Mapping(m) = v else {
        panic!("not a map");
    };
    let keys: Vec<&str> = m.keys().filter_map(|k| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "min_bat_hz",
            "threshold_db",
            "release_db",
            "min_call_ms",
            "merge_gap_ms",
            "max_call_ms",
            "range_db",
            "contour_margin_hz",
            "contour_range_db",
            "trains",
        ]
    );
    let trains = &m[&yaml_serde::Value::from("trains")];
    let yaml_serde::Value::Mapping(t) = trains else {
        panic!("trains not a map");
    };
    let keys: Vec<&str> = t.keys().filter_map(|k| k.as_str()).collect();
    assert_eq!(keys, ["max_gap_s", "max_freq_step_hz", "min_calls"]);
}

#[test]
fn keys_this_version_does_not_know_are_written_back() {
    let annotations = [tagged("a", &auto(DETECTOR_ID), T1)];
    let generated = format!(
        "generated:\n- id: {DETECTOR_ID}\n  made_at: {T1}\n  sample_rate_hz: 384000\n  channels: [1]\n  future_key: 7\n  kept: {{what: calls, bat_calls_only: true}}\n  settings:\n    threshold_db: 9.0\n    new_setting: on\n"
    );
    let set = set_yaml(&generated, &annotations);
    let text = yaml_serde::to_string(&set).unwrap();
    assert!(text.contains("future_key: 7"), "{text}");
    assert!(text.contains("new_setting: on"), "{text}");
    // Missing settings take their defaults; the unknown one is ignored.
    let Some(GeneratedEntry::Record(r)) = set.generated.record_for(DETECTOR_ID, &annotations)
    else {
        panic!("no record");
    };
    let (params, _) = call_parts(r).unwrap();
    assert_eq!(params.threshold_db, 9.0);
    assert_eq!(params.min_bat_hz, CallScanParams::default().min_bat_hz);
}

#[test]
fn records_this_version_cannot_read_still_load_and_are_kept() {
    let annotations = [tagged("a", &auto(DETECTOR_ID), T1)];
    for odd in [
        // Settings that are not a map.
        format!("- id: {DETECTOR_ID}\n  made_at: {T1}\n  settings: 5\n"),
        // Channels in another form.
        format!("- id: {DETECTOR_ID}\n  made_at: {T1}\n  channels: {{left: 1}}\n"),
        // An entry that is not a record.
        "- 42\n".to_string(),
    ] {
        let set = set_yaml(&format!("generated:\n{odd}"), &annotations);
        assert_eq!(set.generated.entries.len(), 1, "{odd}");
        let text = yaml_serde::to_string(&set).unwrap();
        let back: AnnotationSet = yaml_serde::from_str(&text).unwrap();
        assert_eq!(back.generated, set.generated, "{odd}");
    }
    // Settings that are not a map: the date shows, Regenerate is not offered.
    let set = set_yaml(
        &format!("generated:\n- id: {DETECTOR_ID}\n  made_at: {T1}\n  settings: 5\n"),
        &annotations,
    );
    let entry = set.generated.record_for(DETECTOR_ID, &annotations).unwrap();
    assert_eq!(entry.made_at(), Some(T1));
    if let GeneratedEntry::Record(r) = entry {
        assert!(call_parts(r).is_none());
        assert!(makers::summary(r).is_none());
    }
    // A `generated` that is not a list is kept as it was.
    let set = set_yaml("generated:\n  calls-4: {made_at: x}\n", &annotations);
    assert!(set.generated.entries.is_empty());
    let text = yaml_serde::to_string(&set).unwrap();
    assert!(text.contains("calls-4:"), "{text}");
}

#[test]
fn a_classifier_is_written_with_the_name_of_its_tag() {
    use crate::classifier::Method;
    for (method, name) in [
        (Method::BirdNet, "birdnet"),
        (Method::Perch, "perch2"),
        (Method::BirdNetV3, "birdnet-v3"),
        (Method::Bats, "battybirdnet"),
    ] {
        let settings = makers::ClassifierSettings {
            method: Some(method),
            step_s: 3.0,
            ..Default::default()
        };
        let text = yaml_serde::to_string(&settings).unwrap();
        assert!(text.contains(&format!("method: {name}\n")), "{text}");
        let back: makers::ClassifierSettings = yaml_serde::from_str(&text).unwrap();
        assert_eq!(back.method, Some(method));
    }
    // A name this version does not know: no method, the rest still read.
    let back: makers::ClassifierSettings =
        yaml_serde::from_str("method: birdnet-v9\nstep_s: 1.5\n").unwrap();
    assert_eq!(back.method, None);
    assert_eq!(back.step_s, 1.5);
    let back: makers::ClassifierSettings = yaml_serde::from_str("step_s: 1.5\n").unwrap();
    assert_eq!(back.method, None);
}

#[test]
fn a_low_gain_record_as_the_app_writes_it_is_read_back_as_a_record() {
    // Copied from a file the app wrote: no `kept` and no `settings`.
    let annotations = [tagged("a", "auto=low-gain-1", T1)];
    let generated = format!(
        "generated:\n- id: low-gain-1\n  made_at: {T1}\n  app_version: 0.5.506\n  sample_rate_hz: 192000\n  channels:\n  - 1\n  - 2\n  channel_mix: separate\n"
    );
    let set = set_yaml(&generated, &annotations);
    let Some(GeneratedEntry::Record(r)) = set.generated.record_for("low-gain-1", &annotations)
    else {
        panic!("not read as a record");
    };
    assert_eq!(r.sample_rate_hz, Some(192_000));
    let text = yaml_serde::to_string(&set).unwrap();
    assert!(!text.contains("kept:"), "{text}");
    assert!(!text.contains("settings:"), "{text}");
}

#[test]
fn records_of_annotations_no_longer_there_are_dropped() {
    let mut set = set_yaml("", &[tagged("a", &auto(DETECTOR_ID), T1)]);
    set.generated.put(call_record(T1));
    set.generated.prune(&set.annotations);
    assert_eq!(set.generated.entries.len(), 1);
    // Replaced by an older version, which kept the record but made new
    // annotations: the times differ.
    set.annotations = vec![tagged("b", &auto(DETECTOR_ID), T2)];
    assert!(set
        .generated
        .record_for(DETECTOR_ID, &set.annotations)
        .is_none());
    set.generated.prune(&set.annotations);
    assert!(set.generated.is_empty());
    // Removed.
    let mut set = set_yaml("", &[tagged("a", &auto(DETECTOR_ID), T1)]);
    set.generated.put(call_record(T1));
    set.annotations.clear();
    set.generated.prune(&set.annotations);
    assert!(set.generated.is_empty());
    let text = yaml_serde::to_string(&set).unwrap();
    assert!(!text.contains("generated"), "{text}");
}

#[test]
fn a_time_expansion_correction_leaves_records_alone() {
    let mut set = set_yaml("", &[tagged("a", &auto(DETECTOR_ID), T1)]);
    set.generated.put(call_record(T1));
    let before = set.generated.clone();
    crate::te_correction::RateChange::new(38_400, 384_000).annotation_set(&mut set);
    assert_eq!(set.generated, before);
}

#[test]
fn every_channel_choice_is_written_and_read_back_as_the_same_channels() {
    let layouts: Vec<(u32, Option<ChannelLayout>)> = vec![
        (1, None),
        (2, None),
        (4, None),
        (6, ChannelLayout::from_mask(0x3f, 6)),
        (8, None),
    ];
    for (count, layout) in &layouts {
        let (stereo, mono) = channel_layout::choices(*count, layout.as_ref());
        for view in stereo.into_iter().chain(mono) {
            let read = ChannelsRead::of_view(view, *count, layout.as_ref());
            let back = read.view(*count, layout.as_ref());
            let want = if *count <= 2 {
                ChannelView::MonoMix
            } else {
                channel_layout::explicit(view, *count, layout.as_ref())
            };
            assert_eq!(back, Some(want), "{count} channels, {view:?}: {read:?}");
        }
    }
    // Channels the file does not have.
    let read = ChannelsRead {
        channels: vec![5],
        mix: None,
    };
    assert_eq!(read.view(2, None), None);
}

#[test]
fn the_channels_text_names_what_was_read() {
    let text = |channels: Vec<u32>, mix| makers::channels_text(&ChannelsRead { channels, mix });
    assert_eq!(text(vec![1], None), None);
    assert_eq!(text(vec![3], None).as_deref(), Some("Channel 3"));
    assert_eq!(
        text(vec![1, 2], Some(ChannelMix::Average)).as_deref(),
        Some("Channels 1 + 2 mixed")
    );
    assert_eq!(
        text((1..=6).collect(), Some(ChannelMix::StereoMix)).as_deref(),
        Some("Stereo mix of 6 channels")
    );
    assert_eq!(
        text(vec![1, 2], Some(ChannelMix::Separate)).as_deref(),
        Some("Channels 1 and 2 separately")
    );
}

#[test]
fn the_summary_and_differences_use_units() {
    let r = call_record(T1);
    assert_eq!(
        makers::summary(&r).unwrap(),
        "Lowest bat frequency 16\u{a0}kHz \u{b7} Threshold 12.5\u{a0}dB"
    );
    let (recorded, _) = call_parts(&r).unwrap();
    let now = CallScanParams {
        threshold_db: 9.0,
        ..recorded.clone()
    };
    assert_eq!(
        makers::call_differences(&recorded, &now),
        vec![(
            "Threshold",
            "12.5\u{a0}dB".to_string(),
            "9\u{a0}dB".to_string()
        )]
    );
    assert_eq!(makers::date_text(T1), "9 Dec 2026");
    assert!(makers::older_detector("calls-1"));
    assert!(!makers::older_detector(DETECTOR_ID));
}

#[test]
fn an_import_brings_records_of_sets_that_have_none_here() {
    let here = tagged("a", &auto(DETECTOR_ID), T1);
    let imported = tagged("b", &auto(DETECTOR_ID), T2);
    let mut theirs = set_yaml("", std::slice::from_ref(&imported));
    theirs.generated.put(call_record(T2));
    // No record here: the imported one comes, for its own annotations.
    let mut mine = set_yaml("", std::slice::from_ref(&here));
    mine.annotations.push(imported.clone());
    mine.generated
        .add_missing(theirs.generated.clone(), &mine.annotations);
    assert!(mine
        .generated
        .record_for(DETECTOR_ID, &mine.annotations)
        .is_some());
    // A record here stays.
    let mut mine = set_yaml("", &[here]);
    mine.generated.put(call_record(T1));
    mine.annotations.push(imported);
    mine.generated
        .add_missing(theirs.generated, &mine.annotations);
    assert_eq!(mine.generated.entries.len(), 1);
    assert_eq!(mine.generated.entries[0].made_at(), Some(T1));
}
