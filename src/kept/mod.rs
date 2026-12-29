//! Kept sets: a program's results written into the recording's annotations
//! by Keep, with a record of what made them.
//!
//! - [`record`]: the record saved in the `.batm` file (`generated`).
//! - [`makers`]: what each program records, and its text.
//! - [`current`]: Keep for each program, from the results it has now.
//! - [`beside`]: what the sets next to a new one already have.
//! - [`regenerate`]: the program run again with a record's settings.
//! - [`measured`]: all of this for the results of a `Measure`. A new kind of
//!   result starts there.
//!
//! Every Keep goes through [`keep`]: it snapshots the set for undo, takes out
//! the annotations the program kept before, adds the new ones and puts the
//! record in. The record is part of the annotation set, so undo and redo
//! take it back and forth with the annotations.

pub mod beside;
pub mod current;
pub mod makers;
pub mod measured;
pub mod record;
pub mod regenerate;
#[cfg(test)]
mod tests;

pub use record::{ChannelsRead, GeneratedEntry, KeptRecord, KeptRecords};

use crate::annotations::{Annotation, AnnotationId, AnnotationKind, AnnotationSet};
use crate::call_annotations::{remove_annotations_where, AnnotateWhat};
use crate::classifier::{ClassifierRun, Method};
use crate::part_of::{self, PartOf};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::annotation_tags::AUTO;
use std::cell::RefCell;
use std::collections::HashMap;

/// The undo shortcut on this platform.
pub fn undo_keys() -> &'static str {
    let is_mac = web_sys::window()
        .and_then(|w| w.navigator().user_agent().ok())
        .is_some_and(|ua| ua.contains("Mac"));
    if is_mac {
        "Cmd+Z"
    } else {
        "Ctrl+Z"
    }
}

/// The sentence that says how to undo: "Undo with Ctrl+Z." On a phone or
/// tablet, which has no keyboard, it names the menu that has Undo (the
/// toolbar's "…" button) instead.
pub fn undo_hint(state: AppState) -> String {
    if crate::web_util::touch_device(state) {
        "Undo is in the \u{2026} menu.".to_string()
    } else {
        format!("Undo with {}.", undo_keys())
    }
}

/// "1 annotation", "8 annotations".
pub fn annotations_text(n: usize) -> String {
    if n == 1 {
        "1 annotation".to_string()
    } else {
        format!("{n} annotations")
    }
}

thread_local! {
    static CALL_WHAT: ArcRwSignal<AnnotateWhat> = ArcRwSignal::new(AnnotateWhat::Calls);
    static CALL_BAT_ONLY: ArcRwSignal<bool> = ArcRwSignal::new(true);
    static COMBINED_NOISE: ArcRwSignal<bool> = ArcRwSignal::new(false);
    static MERGE: RefCell<HashMap<Method, ArcRwSignal<Option<bool>>>> = RefCell::new(HashMap::new());
}

/// The Keep options, shared by the Call detection tab and the Keep buttons
/// on the overlay rows. They last for the session.
pub mod options {
    use super::*;

    /// In-built detector: what to keep.
    pub fn call_what() -> ArcRwSignal<AnnotateWhat> {
        CALL_WHAT.with(Clone::clone)
    }

    /// In-built detector: "Bat calls only".
    pub fn call_bat_only() -> ArcRwSignal<bool> {
        CALL_BAT_ONLY.with(Clone::clone)
    }

    /// Birds and bats: "Include noise".
    pub fn combined_noise() -> ArcRwSignal<bool> {
        COMBINED_NOISE.with(Clone::clone)
    }

    /// A classifier's "Merge neighbours" (true) or "One per window" (false).
    /// `None` until the user chooses: then see [`merges`].
    pub fn merge(method: Method) -> ArcRwSignal<Option<bool>> {
        MERGE.with(|m| {
            m.borrow_mut()
                .entry(method)
                .or_insert_with(|| ArcRwSignal::new(None))
                .clone()
        })
    }

    /// Keep merges the neighbours of `run`. Without a `choice` it does so for
    /// BattyBirdNET, whose 0.56 s windows make many annotations for one pass,
    /// and for readings of live sound alone, which overlap: there is about one
    /// for each second.
    pub fn merges(choice: Option<bool>, run: &ClassifierRun) -> bool {
        choice.unwrap_or(run.method == Method::Bats || run.analysed_windows() == 0)
    }
}

/// What a Keep did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kept {
    pub added: usize,
    pub removed: usize,
}

impl Kept {
    /// The toast after a Keep: "9 annotations kept. 8 earlier annotations
    /// removed. Undo with Ctrl+Z." ([`undo_hint`]).
    pub fn toast(self, state: AppState, verb: &str) -> String {
        let mut t = format!("{} {verb}.", annotations_text(self.added));
        if self.removed > 0 {
            let earlier = if self.removed == 1 {
                "1 earlier annotation".to_string()
            } else {
                format!("{} earlier annotations", self.removed)
            };
            t.push_str(&format!(" {earlier} removed. {}", undo_hint(state)));
        }
        t
    }
}

/// A new, empty annotation set for file `file_id`.
pub(crate) fn new_set(state: AppState, file_id: u64) -> Option<AnnotationSet> {
    state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file_id).map(|f| {
            let id = f.identity.clone().unwrap_or_else(|| {
                crate::file_identity::identity_layer1(&f.name, f.audio.metadata.file_size)
            });
            AnnotationSet::new_with_metadata(id, &f.audio, f.cached_peak_db, f.cached_full_peak_db)
        })
    })
}

/// True for a program that keeps the results of any one sound once: a
/// classifier, and Birds and bats. A Keep of theirs replaces every set of the
/// same program whose part shares some sound with the new one
/// ([`same_sound`]). A measured set is a result of its own part, so two that
/// overlap stay.
pub fn one_set_per_sound(id: &str) -> bool {
    use makers::Maker::*;
    matches!(makers::maker_of(id), Classifier(_) | BirdsAndBats)
}

/// True when the sets `a` and `b` (`auto` values) are of one program and
/// share some of the recording.
pub fn same_sound(a: &str, b: &str) -> bool {
    let ((program_a, a), (program_b, b)) = (part_of::split_id(a), part_of::split_id(b));
    program_a == program_b && part_of::overlap(a, b)
}

/// The annotations that a Keep of the sets `ids` replaces, for a program with
/// [`one_set_per_sound`].
pub fn replaced_by(ids: &[String]) -> impl Fn(&Annotation) -> bool + '_ {
    move |a| record::auto_value(a).is_some_and(|v| ids.iter().any(|id| same_sound(id, &v)))
}

/// Keep `annotations` in file `file_id`, which must be the current file, in
/// place of the annotations `replaces` picks, with a record for each of their
/// sets (none for a program that has none). Undo takes it all back.
pub fn keep(
    state: AppState,
    file_id: u64,
    annotations: Vec<Annotation>,
    replaces: impl Fn(&Annotation) -> bool,
    records: impl IntoIterator<Item = KeptRecord>,
) -> Option<Kept> {
    if annotations.is_empty() || state.current_file_id() != Some(file_id) {
        return None;
    }
    let new_set = new_set(state, file_id)?;
    let added = annotations.len();
    state.snapshot_annotations();
    let mut removed = 0;
    let mut remaining: Vec<AnnotationId> = Vec::new();
    state.annotations.store().update(|store| {
        let set = store.entry_or_insert_with(file_id, || new_set);
        removed = remove_annotations_where(&mut set.annotations, &replaces);
        set.annotations.extend(annotations);
        for r in records {
            set.generated.put(r);
        }
        set.generated.prune(&set.annotations);
        remaining = set.annotations.iter().map(|a| a.id.clone()).collect();
    });
    if removed > 0 {
        state
            .annotations
            .selected_ids()
            .update(|ids| ids.retain(|id| remaining.contains(id)));
    }
    state.annotations.dirty().set(true);
    state.annotations.visible().set(true);
    Some(Kept { added, removed })
}

/// Remove the annotations tagged `auto=<id>` from the current file, and
/// their record. Undo puts them back.
pub fn remove_set(state: AppState, id: &str) {
    let Some(file_id) = state.current_file_id() else {
        return;
    };
    let has = state.annotations.store().with_untracked(|s| {
        s.get(file_id).is_some_and(|set| {
            set.annotations
                .iter()
                .any(|a| record::auto_value(a).as_deref() == Some(id))
        })
    });
    if !has {
        return;
    }
    state.snapshot_annotations();
    let mut removed = 0;
    let mut left: Vec<AnnotationId> = Vec::new();
    state.annotations.store().update(|store| {
        if let Some(set) = store.get_mut(file_id) {
            removed = remove_annotations_where(&mut set.annotations, |a| {
                record::auto_value(a).as_deref() == Some(id)
            });
            set.generated.remove(id);
            left = set.annotations.iter().map(|a| a.id.clone()).collect();
        }
    });
    // Not inside the store's update: the store is locked while it runs.
    state
        .annotations
        .selected_ids()
        .update(|ids| ids.retain(|i| left.contains(i)));
    state.annotations.dirty().set(true);
    state.show_info_toast(format!(
        "{} removed. {}",
        annotations_text(removed),
        undo_hint(state)
    ));
}

/// Annotations that a Keep would replace.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Existing {
    pub count: usize,
    /// The `auto` values of their sets.
    pub ids: Vec<String>,
    /// When they were kept, for those with a record: each time once.
    pub made_at: Vec<String>,
    /// Some have no record.
    pub no_record: bool,
    /// How many new sets there are, when some of these are of sound that no
    /// new set is of. Otherwise 0.
    pub wider_than: usize,
}

/// The annotations in the current file that `picks` picks. Reactive.
pub fn existing(state: AppState, picks: impl Fn(&Annotation) -> bool) -> Existing {
    let mut out = Existing::default();
    let Some(file) = state.current_file_id_tracked() else {
        return out;
    };
    state.annotations.store().with(|s| {
        let Some(set) = s.get(file) else {
            return;
        };
        for a in set.annotations.iter().filter(|a| picks(a)) {
            out.count += 1;
            match record::auto_value(a) {
                Some(id) if !out.ids.contains(&id) => out.ids.push(id),
                _ => {}
            }
        }
        for id in &out.ids {
            let made = set
                .generated
                .record_for(id, &set.annotations)
                .and_then(|e| e.made_at());
            match made {
                Some(t) if !out.made_at.iter().any(|m| m == t) => out.made_at.push(t.to_string()),
                Some(_) => {}
                None => out.no_record = true,
            }
        }
    });
    out
}

/// The annotations in the current file that a Keep of the sets `ids`
/// replaces ([`replaced_by`]). `read`: the times (seconds, in order and apart)
/// that a set of the whole recording has results for, when that is not all of
/// it. Reactive.
pub fn existing_sets(state: AppState, ids: &[String], read: Option<&[(f64, f64)]>) -> Existing {
    let parts: Vec<PartOf> = ids.iter().map(|id| part_of::split_id(id).1).collect();
    let mut out = existing(state, replaced_by(ids));
    let beyond = |a: &Annotation| {
        let old = record::auto_value(a).and_then(|v| part_of::split_id(&v).1);
        !parts.iter().any(|new| match (new, old) {
            (None, _) => read.is_none_or(|read| covered(a, read)),
            (Some(new), Some(old)) => new.0 <= old.0 && old.1 <= new.1,
            (Some(_), None) => false,
        })
    };
    let picks = replaced_by(ids);
    if existing(state, |a| picks(a) && beyond(a)).count > 0 {
        out.wider_than = ids.len();
    }
    out
}

/// All of the time of `a` is in `times`, which are in order and apart.
fn covered(a: &Annotation, times: &[(f64, f64)]) -> bool {
    let AnnotationKind::Region(r) = &a.kind else {
        return true;
    };
    let first = times.partition_point(|t| t.1 <= r.time_start);
    let shared: f64 = (times[first..].iter())
        .take_while(|t| t.0 < r.time_end)
        .map(|t| t.1.min(r.time_end) - t.0.max(r.time_start))
        .sum();
    shared >= r.time_end - r.time_start - 0.01
}

/// The note before a Keep that replaces annotations: "Replaces the 8
/// annotations kept on 9 Dec 2026 at 14:32, including any you edited. Undo
/// with Ctrl+Z." ([`undo_hint`]). Those without a record are named by their
/// tags. `None` when there are none.
pub fn replaces_note(state: AppState, existing: &Existing) -> Option<String> {
    replaces_text(existing).map(|text| format!("{text} {}", undo_hint(state)))
}

fn replaces_text(existing: &Existing) -> Option<String> {
    let what = match existing.count {
        0 => return None,
        1 => "the annotation".to_string(),
        n => format!("the {n} annotations"),
    };
    let which = match existing.made_at.as_slice() {
        [] => {
            let tags: Vec<String> = existing
                .ids
                .iter()
                .map(|id| format!("#{AUTO}={id}"))
                .collect();
            format!("tagged {}", tags.join(" or "))
        }
        [t] if !existing.no_record => format!("kept on {}", local_date_time(t, " at ")),
        _ => "kept earlier".to_string(),
    };
    let including = match existing.wider_than {
        0 => "any you edited",
        1 => "those outside the analysed part and any you edited",
        _ => "those outside the analysed parts and any you edited",
    };
    Some(format!("Replaces {what} {which}, including {including}."))
}

/// A record's date and time in the browser's time zone, 24-hour, with
/// `between` between them: "9 Dec 2026, 14:32" or "9 Dec 2026 at 14:32".
/// Outside the browser (tests) the time is the record's own, in UTC.
pub fn local_date_time(iso: &str, between: &str) -> String {
    #[cfg(target_arch = "wasm32")]
    {
        let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_str(iso));
        if !d.get_time().is_nan() {
            const MONTHS: [&str; 12] = [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ];
            return format!(
                "{} {} {}{between}{:02}:{:02}",
                d.get_date(),
                MONTHS[(d.get_month() as usize).min(11)],
                d.get_full_year(),
                d.get_hours(),
                d.get_minutes()
            );
        }
    }
    match makers::time_text(iso) {
        Some(t) => format!("{}{between}{t}", makers::date_text(iso)),
        None => makers::date_text(iso),
    }
}
