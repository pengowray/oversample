use super::makers::{self, call_parts, CallKeep};
use super::record::{to_file_value, ChannelMix, ChannelsRead, GeneratedEntry, KeptRecord};
use crate::annotations::{Annotation, AnnotationKind, AnnotationSet};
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
        (DETECTOR_ID, None),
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
            "lowest_bat_hz",
            "threshold_db",
            "end_threshold_db",
            "min_call_ms",
            "min_gap_ms",
            "max_call_ms",
            "freq_range_db",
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
fn the_names_v0_5_509_wrote_are_still_read() {
    let annotations = [tagged("a", &auto(DETECTOR_ID), T1)];
    let generated = format!(
        "generated:\n- id: {DETECTOR_ID}\n  made_at: {T1}\n  sample_rate_hz: 384000\n  channels: [1]\n  kept: {{what: calls, bat_calls_only: true}}\n  settings:\n    min_bat_hz: 9000.0\n    release_db: 4.5\n    merge_gap_ms: 3.0\n    range_db: 18.0\n"
    );
    let set = set_yaml(&generated, &annotations);
    let Some(GeneratedEntry::Record(r)) = set.generated.record_for(DETECTOR_ID, &annotations)
    else {
        panic!("no record");
    };
    let (params, _) = call_parts(r).unwrap();
    assert_eq!(params.min_bat_hz, 9000.0);
    assert_eq!(params.release_db, 4.5);
    assert_eq!(params.merge_gap_ms, 3.0);
    assert_eq!(params.range_db, 18.0);
    // Written back under the new names.
    let text = yaml_serde::to_string(&to_file_value(&params)).unwrap();
    assert!(text.contains("lowest_bat_hz: 9000"), "{text}");
    assert!(!text.contains("min_bat_hz"), "{text}");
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
        assert!(makers::summary(r, 48_000).is_none());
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

fn classifier_record(id: &str, settings: &str, kept: &str) -> KeptRecord {
    let (program, part) = crate::part_of::split_id(id);
    let mut r = KeptRecord::new(
        (&program, part),
        T1,
        48_000,
        &ChannelsRead {
            channels: vec![1],
            mix: None,
        },
        yaml_serde::from_str(kept).unwrap(),
        yaml_serde::from_str(settings).unwrap(),
    );
    r.app_version = "0.5.509".into();
    r
}

#[test]
fn a_classifier_record_names_the_run_to_make_again() {
    use crate::classifier::{BatRegion, BatScope, ModelChoice};
    let r = classifier_record(
        "battybirdnet-USA-EAST",
        "{method: battybirdnet, model_urls: [a, b], step_s: 3.0, region: USA-EAST}",
        "{min_confidence: 0.25, merge_neighbours: true}",
    );
    let (choice, s, k) = makers::classifier_parts(&r).unwrap();
    assert_eq!(choice, ModelChoice::Bats(BatScope::Region(BatRegion::UsaEast)));
    assert_eq!(s.step_s, 3.0);
    assert_eq!(k.min_confidence, 0.25);
    assert!(k.merge_neighbours && !k.mark_unlikely_here);
    // A region this version does not know, and BattyBirdNET without one.
    for settings in [
        "{method: battybirdnet, step_s: 3.0, region: Atlantis}",
        "{method: battybirdnet, step_s: 3.0}",
    ] {
        let r = classifier_record("battybirdnet", settings, "{min_confidence: 0.25}");
        assert!(makers::classifier_parts(&r).is_none(), "{settings}");
    }
    let r = classifier_record(
        "birdnet-v3",
        "{method: birdnet-v3, step_s: 1.5}",
        "{min_confidence: 0.5}",
    );
    assert_eq!(
        makers::classifier_parts(&r).unwrap().0,
        ModelChoice::BirdNetV3
    );
    // Not a classifier.
    assert!(makers::classifier_parts(&call_record(T1)).is_none());
}

#[test]
fn battybirdnet_rows_name_each_model_file_and_the_region_once() {
    use crate::classifier::{catalog, BatRegion};
    let rows = |r: &KeptRecord| -> Vec<(&'static str, String)> {
        makers::all_rows(r).unwrap().into_iter().flat_map(|(_, rows)| rows).collect()
    };
    let head = catalog::bat_head(BatRegion::Uk);
    let r = classifier_record(
        "battybirdnet-UK",
        &format!(
            "{{method: battybirdnet, model_urls: ['{}', '{}'], step_s: 0.5625, region: UK}}",
            catalog::BACKBONE.url,
            head.url
        ),
        "{min_confidence: 0.25, merge_neighbours: true}",
    );
    let rows = rows(&r);
    assert!(rows.contains(&("BirdNET V2.4 model", catalog::BACKBONE.id.to_string())));
    assert!(rows.contains(&("Bat classifier", head.id.to_string())));
    assert!(rows.contains(&("Region", "UK".to_string())), "{rows:?}");
    assert!(makers::summary(&r, 48_000).unwrap().ends_with("Region UK"));

    let all = classifier_record(
        "battybirdnet-all",
        &format!(
            "{{method: battybirdnet, model_urls: ['{}'], step_s: 0.5625, region: all}}",
            catalog::BACKBONE.url
        ),
        "{min_confidence: 0.25}",
    );
    let all_rows = makers::all_rows(&all).unwrap();
    let flat: Vec<_> = all_rows.into_iter().flat_map(|(_, rows)| rows).collect();
    // One file: the row is just "Model".
    assert!(flat.contains(&("Model", catalog::BACKBONE.id.to_string())));
    assert!(flat.contains(&("Region", "All".to_string())));
    assert!(makers::summary(&all, 48_000).unwrap().ends_with(" \u{00B7} All regions"));
}

#[test]
fn mark_birds_unlikely_here_is_written_only_when_on() {
    let on = makers::ClassifierKeep {
        min_confidence: 0.5,
        merge_neighbours: false,
        mark_unlikely_here: true,
    };
    let text = yaml_serde::to_string(&on).unwrap();
    assert!(text.contains("mark_unlikely_here: true"), "{text}");
    let off = makers::ClassifierKeep {
        mark_unlikely_here: false,
        ..on
    };
    let text = yaml_serde::to_string(&off).unwrap();
    assert!(!text.contains("mark_unlikely_here"), "{text}");
    let back: makers::ClassifierKeep = yaml_serde::from_str(&text).unwrap();
    assert_eq!(back, off);
}

#[test]
fn a_set_made_with_another_model_version_may_differ() {
    use crate::classifier::catalog::BIRDNET_V3;
    let now = format!("{{method: birdnet-v3, model_urls: ['{}'], step_s: 3.0}}", BIRDNET_V3.url);
    let r = classifier_record("birdnet-v3", &now, "{min_confidence: 0.5}");
    assert_eq!(super::regenerate::may_differ(&r), None);
    let old = now.replace("034628824d8f0762c2b37c14825654693f83dbde", "0000");
    assert_ne!(old, now);
    let r = classifier_record("birdnet-v3", &old, "{min_confidence: 0.5}");
    assert_eq!(
        super::regenerate::may_differ(&r).as_deref(),
        Some("Made with a different BirdNET+ V3.0 model file than this version of Oversample uses. Regenerate may give different results.")
    );
    assert_eq!(super::regenerate::may_differ(&call_record(T1)), None);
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
fn a_set_of_a_part_has_its_samples_in_the_record_and_in_the_tag() {
    let id = "birdnet@480000-1113600";
    let r = classifier_record(
        id,
        "{method: birdnet, step_s: 3.0, unfinished: true}",
        "{min_confidence: 0.25}",
    );
    assert_eq!((r.id.as_str(), r.samples), (id, Some((480_000, 1_113_600))));
    assert!(makers::classifier_parts(&r).unwrap().1.unfinished);
    assert_eq!(
        makers::summary(&r, 48_000).unwrap(),
        "10.000s\u{2013}23.200s \u{b7} Minimum confidence 0.25 \u{b7} Step 3\u{a0}s"
    );
    // After a correction for time expansion: the same samples, and the times
    // that the annotations then have.
    assert!(makers::summary(&r, 480_000)
        .unwrap()
        .starts_with("1.000s\u{2013}2.320s \u{b7} "));
    // With the model file that this version uses.
    let url = crate::classifier::catalog::BACKBONE.url;
    let mut stopped = r.clone();
    stopped.settings["model_urls"] = vec![url].into();
    assert_eq!(
        super::regenerate::may_differ(&stopped).unwrap(),
        "Kept before the analysis was complete. Regenerate may find more."
    );
    let mut set = set_yaml("", &[tagged("a", &auto(id), T1)]);
    set.generated.put(r.clone());
    let text = yaml_serde::to_string(&set).unwrap();
    assert!(text.contains(&format!("- id: {id}\n")), "{text}");
    let back: AnnotationSet = yaml_serde::from_str(&text).unwrap();
    let Some(GeneratedEntry::Record(read)) = back.generated.record_for(id, &back.annotations)
    else {
        panic!("no record");
    };
    assert_eq!(read, &r);
    // Nothing is written for the whole recording and a finished Analyse.
    let whole = classifier_record("birdnet", "{step_s: 3.0}", "{min_confidence: 0.25}");
    let settings: makers::ClassifierSettings = makers::read(&whole.settings).unwrap();
    let text = yaml_serde::to_string(&whole).unwrap()
        + &yaml_serde::to_string(&to_file_value(&settings)).unwrap();
    assert!(!text.contains("samples") && !text.contains("unfinished"));
}

#[test]
fn every_program_is_found_by_the_id_of_a_part() {
    use crate::classifier::Method;
    use makers::{maker_of, Maker};
    assert_eq!(
        maker_of("birdnet-v3@0-9"),
        Maker::Classifier(Method::BirdNetV3)
    );
    let bats = crate::part_of::set_id("battybirdnet-uk", Some((0, 9)));
    assert_eq!(maker_of(&bats), Maker::Classifier(Method::Bats));
    // The versions before sets of parts, which take an id that starts like
    // this for a set of the whole recording.
    assert!(!bats.starts_with("battybirdnet-"));
    assert_eq!(maker_of("birds-and-bats@0-9"), Maker::BirdsAndBats);
    // These are always of the whole recording.
    assert_eq!(maker_of("calls-4@0-9"), Maker::Other);
    assert_eq!(maker_of("low-gain-1@0-9"), Maker::Other);
}

/// Parts of 48 kHz: 10 to 30 s was kept, then 15 to 20 s.
#[test]
fn keep_replaces_the_sets_that_share_sound_with_the_new_ones() {
    let inner = ["birdnet@720000-960000".to_string()];
    let replaced = |new: &[String], old: &str| {
        super::one_set_per_sound(old) && super::replaced_by(new)(&tagged("a", &auto(old), T1))
    };
    assert!(replaced(&inner, "birdnet@480000-1440000"));
    assert!(replaced(&inner, "birdnet@720000-960000"));
    // A set without a part is of the whole recording, both ways.
    assert!(replaced(&inner, "birdnet"));
    assert!(replaced(&["birdnet".to_string()], "birdnet@480000-1440000"));
    // The next part, and another program.
    assert!(!replaced(&inner, "birdnet@960000-1440000"));
    assert!(!replaced(&inner, "birdnet-v3@480000-1440000"));
    assert!(!replaced(&inner, "calls-4"));
    assert!(!super::one_set_per_sound("power-peaks-1@0-9"));
}

/// A set of the whole recording from the window at the play position alone, or
/// from an Analyse that was stopped at 9 s.
#[test]
fn annotations_outside_the_times_read_are_known() {
    let kept = |start: f64, end: f64| {
        let mut a = tagged("a", &auto("birdnet"), T1);
        let AnnotationKind::Region(r) = &mut a.kind else {
            panic!("not a region")
        };
        (r.time_start, r.time_end) = (start, end);
        a
    };
    let window = [(0.0, 3.0)];
    let stopped = [(0.0, 3.0), (3.0, 6.0), (6.0, 9.0)];
    for (start, end, in_window, in_stopped) in [
        (0.0, 3.0, true, true),
        (1.5, 6.0, false, true),
        (0.0, 18.0, false, false),
        (100.0, 103.0, false, false),
    ] {
        let a = kept(start, end);
        assert_eq!(super::covered(&a, &window), in_window, "{start} to {end}");
        assert_eq!(super::covered(&a, &stopped), in_stopped, "{start} to {end}");
    }
    assert!(!super::covered(&kept(0.0, 3.0), &[]));
}

#[test]
fn the_note_before_keep_says_what_goes() {
    use super::{replaces_text, Existing};
    let mut old = Existing {
        count: 8,
        ids: vec!["birdnet".into()],
        made_at: vec![T1.into()],
        ..Default::default()
    };
    let text = |old: &Existing| replaces_text(old).unwrap();
    assert_eq!(
        text(&old),
        "Replaces the 8 annotations kept on 9 Dec 2026 at 08:10, including any you edited."
    );
    old.wider_than = 1;
    assert_eq!(
        text(&old),
        "Replaces the 8 annotations kept on 9 Dec 2026 at 08:10, including those outside the analysed part and any you edited."
    );
    let earlier = "Replaces the 8 annotations kept earlier, including";
    // Some of them have no record, so the time is not of all of them.
    old.no_record = true;
    assert!(text(&old).starts_with(earlier));
    old.no_record = false;
    old.made_at.push(T2.into());
    assert!(text(&old).starts_with(earlier));
    // None has one: the tags are those of the annotations, not of the new
    // set.
    old.made_at.clear();
    old.ids.push("birdnet@0-900".into());
    assert!(text(&old).starts_with(
        "Replaces the 8 annotations tagged #auto=birdnet or #auto=birdnet@0-900, including"
    ));
    old.count = 0;
    assert_eq!(replaces_text(&old), None);
}

#[test]
fn the_summary_and_differences_use_units() {
    let r = call_record(T1);
    assert_eq!(
        makers::summary(&r, 384_000).unwrap(),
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
    assert_eq!(makers::time_text(T1).as_deref(), Some("08:10"));
    assert_eq!(makers::time_text("2026-12-09"), None);
    assert_eq!(super::local_date_time(T1, ", "), "9 Dec 2026, 08:10");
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

#[test]
fn a_birds_and_bats_record_names_each_stage_to_run_again() {
    let settings = "detector: calls-4
calls: {}
noise_scan: {finished: true, low_gain: false}
birdnet_v3: {method: birdnet-v3, model_urls: [v3.onnx], step_s: 3.0, min_confidence: 0.25}
bird_boxes: {model_urls: [just-bird.onnx], min_confidence: 0.3, one_box_per: phrase}
battybirdnet: {method: battybirdnet, model_urls: [a, b], step_s: 3.0, region: UK, min_confidence: 0.5}
";
    let r = classifier_record(makers::BIRDS_AND_BATS_ID, settings, "include_noise: true");
    let plan = makers::combined_parts(&r).expect("a full record");
    assert!(plan.calls.is_some());
    assert_eq!(
        plan.noise,
        makers::NoiseScanKept {
            finished: true,
            low_gain: false
        }
    );
    assert_eq!(plan.birdnet_v3.as_ref().map(|v| v.1), Some(0.25));
    assert_eq!(plan.bird_boxes, Some((0.3, makers::BoxPer::Phrase)));
    assert_eq!(plan.battybirdnet.as_ref().map(|b| b.2), Some(0.5));
    assert!(plan.keep.include_noise);
    // Shown in the Settings list.
    let flat: Vec<(&str, String)> = makers::all_rows(&r)
        .unwrap()
        .into_iter()
        .flat_map(|(_, rows)| rows)
        .collect();
    assert!(flat.contains(&("Detector", "calls-4".to_string())));
    assert!(flat.contains(&("Minimum box confidence", "0.30".to_string())));
    assert!(flat.contains(&("One box per", "Phrase".to_string())));
}

#[test]
fn an_older_birds_and_bats_record_says_what_it_is_missing() {
    // As v0.5.511 wrote it: no detector, noise scan, V3 minimum or box settings.
    let settings = "calls: {}
birdnet_v3: {method: birdnet-v3, model_urls: [v3.onnx], step_s: 3.0}
bird_boxes: {model_urls: [just-bird.onnx]}
";
    let r = classifier_record(makers::BIRDS_AND_BATS_ID, settings, "include_noise: false");
    assert_eq!(
        makers::combined_parts(&r),
        Err(makers::CombinedProblem::Missing(vec![
            "Detector",
            "Noise scan",
            "BirdNET+ V3.0 minimum confidence",
            "Bird box settings"
        ]))
    );
    // It still loads and lists what it has.
    assert!(makers::all_rows(&r).is_some());
    // Kept while a stage was still running.
    let r = classifier_record(
        makers::BIRDS_AND_BATS_ID,
        "noise_scan: {finished: false}\nunfinished: true\n",
        "include_noise: false",
    );
    assert_eq!(
        makers::combined_parts(&r),
        Err(makers::CombinedProblem::Unfinished)
    );
}
