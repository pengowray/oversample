//! Merging the scenes of two copies, scene by scene, by `id`. A scene is
//! merged whole:
//! - added on one side, or changed on one side: that side's;
//! - deleted on one side and unchanged on the other: deleted;
//! - deleted on one side and changed on the other: kept. Reported;
//! - changed on both sides: the copy with the later `modified_at`. Reported.
//!
//! An entry this version cannot read follows the same rules, by its `id`, or
//! by its content when it has none.

use super::{norm_time, short_hash, Conflict, MergeBase, MergeReport, Side, HASH_DIGITS};
use crate::annotations::AnnotationSet;
use crate::scenes::{SceneEntry, Scenes};
use std::collections::{BTreeMap, BTreeSet};
use yaml_serde::Value;

/// What the base keeps of a set's scenes: per scene, a hash of its content.
pub(super) fn base_of(scenes: &Scenes) -> BTreeMap<String, String> {
    scenes.entries.iter().map(|e| (key(e), hash(e))).collect()
}

fn key(e: &SceneEntry) -> String {
    match e.id() {
        Some(id) => id.to_string(),
        None => format!("no id: {}", hash(e)),
    }
}

/// Hash of what a scene holds, without its time of change. Numbers are
/// rounded, because converting them to another reading rate and back changes
/// their last digits (`super::rounded_json`).
fn hash(e: &SceneEntry) -> String {
    fn walk(v: &mut Value) {
        match v {
            Value::Number(_) => {
                let x = v.as_f64().unwrap_or_default();
                *v = Value::from(format!("{:.*e}", HASH_DIGITS - 1, x));
            }
            Value::Sequence(items) => items.iter_mut().for_each(walk),
            Value::Mapping(map) => map.iter_mut().for_each(|(_, x)| walk(x)),
            Value::Tagged(t) => walk(&mut t.value),
            _ => {}
        }
    }
    let mut v = yaml_serde::to_value(e).unwrap_or_default();
    if let Some(map) = v.as_mapping_mut() {
        map.shift_remove("modified_at");
    }
    walk(&mut v);
    short_hash(&yaml_serde::to_string(&v).unwrap_or_default())
}

fn name(e: &SceneEntry) -> String {
    match e {
        SceneEntry::Scene(s) => s.shown_name(),
        SceneEntry::Unreadable(_) => String::new(),
    }
}

/// The merged scenes of `a` and `b`. Conflicts go into `report`.
pub(super) fn merge(
    base: &MergeBase,
    a: &AnnotationSet,
    b: &AnnotationSet,
    report: &mut MergeReport,
) -> Scenes {
    let by_key = |s: &AnnotationSet| -> BTreeMap<String, SceneEntry> {
        s.scenes
            .entries
            .iter()
            .map(|e| (key(e), e.clone()))
            .collect()
    };
    let (ma, mb) = (by_key(a), by_key(b));
    let keys: BTreeSet<&String> = ma.keys().chain(mb.keys()).collect();
    let mut merged: BTreeMap<String, SceneEntry> = BTreeMap::new();
    for k in keys {
        let in_base = base.scenes.get(k);
        let kept = match (ma.get(k), mb.get(k)) {
            (Some(x), Some(y)) => {
                let (hx, hy) = (hash(x), hash(y));
                let time = |e: &SceneEntry| e.modified_at().map(norm_time);
                let later = if (time(x), &hx) >= (time(y), &hy) {
                    (Side::A, x)
                } else {
                    (Side::B, y)
                };
                match (in_base != Some(&hx), in_base != Some(&hy)) {
                    _ if hx == hy => later.1,
                    (true, false) => x,
                    (false, true) => y,
                    _ => {
                        report.conflicts.push(Conflict::SceneBothChanged {
                            id: k.clone(),
                            name: name(later.1),
                            kept: later.0,
                        });
                        later.1
                    }
                }
            }
            (Some(x), None) | (None, Some(x)) => match in_base {
                None => x,
                Some(h) if *h == hash(x) => {
                    if ma.contains_key(k) {
                        report.scene_removed_from_a = true;
                    } else {
                        report.scene_removed_from_b = true;
                    }
                    continue;
                }
                Some(_) => {
                    report.conflicts.push(Conflict::SceneChangedAndDeleted {
                        id: k.clone(),
                        name: name(x),
                        deleted_on: if ma.contains_key(k) { Side::B } else { Side::A },
                    });
                    x
                }
            },
            (None, None) => continue,
        };
        merged.insert(k.clone(), kept.clone());
    }

    let entries = in_order(merged, a, b);
    // A `scenes` in a form this version cannot read is kept only when there
    // is nothing it can read.
    let text = |v: &Value| yaml_serde::to_string(v).unwrap_or_default();
    let other = match (&a.scenes.other, &b.scenes.other) {
        _ if !entries.is_empty() => None,
        (Some(x), Some(y)) => Some(if text(x) >= text(y) { x } else { y }.clone()),
        (x, y) => x.clone().or_else(|| y.clone()),
    };
    Scenes { entries, other }
}

/// One copy's order when the result holds exactly that copy's scenes.
/// Otherwise the order of the copy changed later, then the scenes only the
/// other copy has. The same whichever copy is `a`.
fn in_order(
    mut merged: BTreeMap<String, SceneEntry>,
    a: &AnnotationSet,
    b: &AnnotationSet,
) -> Vec<SceneEntry> {
    let order_of = |s: &AnnotationSet| s.scenes.entries.iter().map(key).collect::<Vec<_>>();
    let (oa, ob) = (order_of(a), order_of(b));
    let is_all = |order: &[String]| {
        order.len() == merged.len() && order.iter().all(|k| merged.contains_key(k))
    };
    let order = match (is_all(&oa), is_all(&ob)) {
        (true, true) => oa.min(ob),
        (true, false) => oa,
        (false, true) => ob,
        (false, false) => {
            let time = |s: &AnnotationSet| s.modified_at.as_deref().map(norm_time);
            let (first, second) = if (time(a), &oa) >= (time(b), &ob) {
                (oa, ob)
            } else {
                (ob, oa)
            };
            first.into_iter().chain(second).collect()
        }
    };
    order.iter().filter_map(|k| merged.remove(k)).collect()
}
