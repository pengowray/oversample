//! Scenes in an annotation set: saving, loading, converting and merging.

use super::*;
use crate::annotations::VERSION_WITHOUT_SCENES;
use crate::cloud::rules::merge::{merge3, Conflict, MergeBase, Side};
use crate::cloud::rules::{annotation_fingerprint, content_fingerprint, merge_annotation_sets};
use crate::te_correction::RateChange;

const T0: &str = "2026-01-01T00:00:00.000Z";
const T1: &str = "2026-01-02T00:00:00.000Z";
const T2: &str = "2026-01-03T00:00:00.000Z";

const PLAIN: &str =
    "version: 3\nid: set\napp_version: 0.5.0\nmodified_at: 2026-01-01T00:00:00.000Z\n\
     file_identity:\n  filename: bat.wav\n  file_size: 1000\nannotations: []\n";

fn set(extra: &str) -> AnnotationSet {
    yaml_serde::from_str(&format!("{PLAIN}{extra}")).unwrap()
}

fn saved(s: &AnnotationSet) -> String {
    yaml_serde::to_string(s).unwrap()
}

fn scene(id: &str, name: &str, at: &str) -> Scene {
    Scene {
        id: id.into(),
        name: name.into(),
        modified_at: Some(at.into()),
        show: Mapping::new(),
        hear: Mapping::new(),
        range: Value::Null,
        unknown: Default::default(),
    }
}

fn with(scenes: Vec<Scene>, at: &str) -> AnnotationSet {
    let mut s = set("");
    s.modified_at = Some(at.into());
    scenes.into_iter().for_each(|x| s.scenes.add(x, None));
    s.set_scenes_version();
    s
}

fn names(s: &AnnotationSet) -> Vec<String> {
    s.scenes.list().map(Scene::shown_name).collect()
}

const SCENES: &str = "scenes:
- id: 7f3a9c21
  name: Two species
  modified_at: 2026-01-01T00:00:00.000Z
  show:
    freq_hz: [15000, 60000]
    time_secs: [1.2, 2.4]
    glow: {amount: 4}
  hear: {mode: heterodyne, freq_hz: 45000}
  range: [1.5, 1.9]
  caption: Kept
- just text
- id: noshow
  show: 5
open_with: 7f3a9c21
";

#[test]
fn a_file_without_scenes_stays_version_3_and_the_same_text() {
    let s = set("");
    let text = saved(&s);
    assert!(text.starts_with("version: 3\n"), "{text}");
    assert!(!text.contains("scenes") && !text.contains("open_with"));
    // Making a scene and taking it away again leaves the file as it was.
    let mut t = with(vec![scene("a", "A", T0)], T0);
    assert!(saved(&t).starts_with("version: 4\n"));
    t.scenes.remove("a");
    t.set_scenes_version();
    assert_eq!(t.version, VERSION_WITHOUT_SCENES);
    assert_eq!(saved(&t), text);
    // Fingerprints that were kept before there were scenes still hold.
    assert_eq!(annotation_fingerprint(&t), annotation_fingerprint(&s));
    assert_ne!(
        annotation_fingerprint(&with(vec![scene("a", "A", T0)], T0)),
        annotation_fingerprint(&s)
    );
}

#[test]
fn a_file_from_a_newer_app_keeps_its_version() {
    let mut s = set(SCENES);
    s.version = 9;
    s.set_scenes_version();
    assert_eq!(s.version, 9);
}

#[test]
fn everything_in_the_scenes_is_still_there_after_a_save() {
    let s = set(SCENES);
    assert_eq!(names(&s), ["Two species"]);
    assert_eq!(s.scenes.entries.len(), 3);
    assert_eq!(s.open_with.as_deref(), Some("7f3a9c21"));
    let value: Value = yaml_serde::from_str(&saved(&s)).unwrap();
    let before: Value = yaml_serde::from_str(SCENES).unwrap();
    assert_eq!(value.get("scenes"), before.get("scenes"));
    // A `scenes` that is not a list.
    let s = set("scenes: {a: 1}\nopen_with: 5\n");
    assert!(names(&s).is_empty() && !s.scenes.has_room() && s.open_with.is_none());
    assert!(saved(&s).contains("scenes:\n  a: 1"), "{}", saved(&s));
}

#[test]
fn names_are_one_short_line() {
    assert_eq!(tidy_name("  a\nb\t "), "a b");
    assert_eq!(tidy_name(&"x".repeat(500)).len(), MAX_NAME);
    assert_eq!(scene("a", " \n ", T0).shown_name(), "Scene");
    let mut s = with(
        vec![scene("a", "Scene 1", T0), scene("b", "Scene 3", T0)],
        T0,
    );
    assert_eq!(s.scenes.next_name(), "Scene 2");
    s.scenes.add(scene("c", "Scene 2", T0), None);
    assert_eq!(s.scenes.next_name(), "Scene 4");
}

#[test]
fn a_file_cannot_list_more_scenes_than_the_app_makes() {
    let many = (0..5_000).map(|i| scene(&i.to_string(), "x", T0)).collect();
    let s = with(many, T0);
    assert_eq!(s.scenes.list().count(), MAX_SCENES);
    assert!(!s.scenes.has_room());
    // The rest stay in the file.
    assert_eq!(s.scenes.entries.len(), 5_000);
}

#[test]
fn hz_and_seconds_follow_the_reading_rate_and_come_back() {
    let first = set(SCENES);
    let mut s = first.clone();
    let rc = RateChange::new(44_100, 441_000);
    rc.annotation_set(&mut s);
    let x = s.scenes.get("7f3a9c21").unwrap();
    let list = |v: &Value| -> Vec<f64> {
        let l = v.as_sequence().unwrap();
        l.iter().map(|v| v.as_f64().unwrap()).collect()
    };
    assert_eq!(list(&x.show["freq_hz"]), [150_000.0, 600_000.0]);
    assert_eq!(list(&x.show["time_secs"]), [0.12, 0.24]);
    assert_eq!(x.hear["freq_hz"].as_f64(), Some(450_000.0));
    assert_eq!(x.range_secs(), Some((0.15, 0.19)));
    rc.inverse().annotation_set(&mut s);
    assert_eq!(s.scenes, first.scenes);
    // Words stay words.
    let mut m = yaml("hfr_band_hz: auto\nband_hz: [none, 60000]");
    codec::convert(&mut Mapping::new(), &mut m, rc);
    assert_eq!(m, yaml("hfr_band_hz: auto\nband_hz: [none, 600000]"));
}

#[test]
fn a_scene_changed_on_one_side_is_that_sides() {
    let b = with(vec![scene("a", "A", T0), scene("b", "B", T0)], T0);
    let base = MergeBase::of(&b);
    let x = with(vec![scene("a", "A2", T1), scene("b", "B", T0)], T1);
    let y = with(vec![scene("b", "B", T0), scene("c", "C", T1)], T2);
    // `y` deleted "a", which `x` changed: kept.
    let (m, r) = merge3(&base, &x, &y);
    assert_eq!(m.version, 4);
    let mut got = names(&m);
    got.sort();
    assert_eq!(got, ["A2", "B", "C"]);
    assert_eq!(
        r.conflicts,
        vec![Conflict::SceneChangedAndDeleted {
            id: "a".into(),
            name: "A2".into(),
            deleted_on: Side::B
        }]
    );
    // Deleted and unchanged on the other side: gone, with `open_with`.
    let mut x = b.clone();
    x.open_with = Some("a".into());
    let y = with(vec![scene("b", "B", T0)], T2);
    let (m, r) = merge3(&base, &x, &y);
    assert_eq!(names(&m), ["B"]);
    assert_eq!(m.open_with, None);
    assert!(r.dropped_from(Side::A) && !r.dropped_from(Side::B));
}

#[test]
fn a_scene_changed_on_both_sides_is_the_later_one_whole() {
    let b = with(vec![scene("a", "A", T0)], T0);
    let base = MergeBase::of(&b);
    let x = with(vec![scene("a", "early", T1)], T2);
    let y = with(vec![scene("a", "late", T2)], T1);
    for (p, q, kept) in [(&x, &y, Side::B), (&y, &x, Side::A)] {
        let (m, r) = merge3(&base, p, q);
        assert_eq!(names(&m), ["late"]);
        assert!(matches!(&r.conflicts[..],
            [Conflict::SceneBothChanged { kept: k, .. }] if *k == kept));
        assert!(r.dropped_from(kept.other()));
    }
    // The same change on both sides at different times is no conflict.
    let y = with(vec![scene("a", "early", T2)], T1);
    let (m, r) = merge3(&base, &x, &y);
    assert!(r.conflicts.is_empty());
    assert_eq!(m.scenes.get("a").unwrap().modified_at.as_deref(), Some(T2));
}

#[test]
fn the_opening_scene_is_the_side_that_changed_it() {
    let b = with(vec![scene("a", "A", T0), scene("b", "B", T0)], T0);
    let base = MergeBase::of(&b);
    let mut x = b.clone();
    x.open_with = Some("a".into());
    let (m, _) = merge3(&base, &x, &b);
    assert_eq!(m.open_with.as_deref(), Some("a"));
    let mut y = b.clone();
    y.open_with = Some("b".into());
    y.modified_at = Some(T2.into());
    for (p, q) in [(&x, &y), (&y, &x)] {
        let (m, r) = merge3(&base, p, q);
        assert_eq!(m.open_with.as_deref(), Some("b"));
        assert!(r.conflicts.is_empty());
    }
}

#[test]
fn a_stored_base_from_before_scenes_still_loads() {
    let old = r#"{"fp":"x","annotations":{}}"#;
    let base: MergeBase = serde_json::from_str(old).unwrap();
    let x = with(vec![scene("a", "A", T1)], T1);
    let (m, r) = merge3(&base, &x, &set(""));
    assert_eq!(names(&m), ["A"]);
    assert!(r.conflicts.is_empty());
    // A base without scenes is written as before.
    let text = serde_json::to_string(&MergeBase::of(&set(""))).unwrap();
    assert!(!text.contains("scenes") && !text.contains("open_with"));
}

#[test]
fn without_a_base_no_scene_is_lost() {
    let drive = with(vec![scene("a", "Drive's", T0)], T0);
    let mut local = with(vec![scene("a", "Here", T1), scene("b", "B", T1)], T1);
    local.open_with = Some("b".into());
    let m = merge_annotation_sets(drive, &local);
    assert_eq!(names(&m), ["Drive's", "B"]);
    assert_eq!(m.open_with.as_deref(), Some("b"));
    let m = merge_annotation_sets(set(""), &local);
    assert_eq!((m.version, names(&m).len()), (4, 2));
}

#[test]
fn a_merge_does_not_depend_on_which_copy_is_which() {
    // Every pair of copies made from 3 scenes: each scene as it was, renamed
    // early, renamed late, or deleted; and a new one on some.
    let copy = |n: usize, side: &str| {
        let mut list = Vec::new();
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            match n / 4_usize.pow(i as u32) % 4 {
                0 => list.push(scene(id, id, T0)),
                1 => list.push(scene(id, side, T1)),
                2 => list.push(scene(id, side, T2)),
                _ => {}
            }
        }
        if n % 5 == 0 {
            list.insert(0, scene(&format!("new-{side}"), "n", T1));
        }
        if n % 7 == 0 {
            list.reverse();
        }
        let mut s = with(list, if n % 2 == 0 { T1 } else { T2 });
        s.open_with = ["a", "b"].get(n % 3).map(|s| s.to_string());
        s
    };
    let base = MergeBase::of(&copy(0, "base"));
    for i in 0..64 {
        for j in 0..64 {
            let (x, y) = (copy(i, "x"), copy(j, "y"));
            let (xy, _) = merge3(&base, &x, &y);
            let (yx, _) = merge3(&base, &y, &x);
            assert_eq!(
                content_fingerprint(&xy),
                content_fingerprint(&yx),
                "{i} {j}"
            );
            let (again, _) = merge3(&base, &x, &xy);
            assert_eq!(
                content_fingerprint(&again),
                content_fingerprint(&xy),
                "{i} {j}"
            );
        }
    }
}

/// Ids are hex digits, so some look like a number in YAML.
#[test]
fn an_id_that_looks_like_a_number_stays_text() {
    for id in ["15476649", "12e45678", "00000012", "1e100000"] {
        let mut s = with(vec![scene(id, "A", T0)], T0);
        s.open_with = Some(id.into());
        let back: AnnotationSet = yaml_serde::from_str(&saved(&s)).unwrap();
        assert!(back.scenes.get(id).is_some(), "{id}: {}", saved(&s));
        assert_eq!(back.open_with.as_deref(), Some(id));
    }
}
