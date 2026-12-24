//! Results of a [`Measure`] kept as annotations.
//!
//! For a measure whose results can be kept, write a [`KeptMeasure`] for it
//! and add it to [`PROGRAMS`]. That gives it all of these:
//!
//! - [`keep_shown`], for the tab's Keep button;
//! - the record in the `.batm` file, with the part, the channels, the sample
//!   rate and the settings;
//! - its name, its settings, Regenerate and Remove in the Annotations tab;
//! - undo, and the merge of two copies of the file.
//!
//! A recording has one set for each part: keeping the same part again
//! replaces its set, and another part gets a set of its own. So the `auto`
//! tag has the part's samples after the program's id
//! (`auto=power-peaks-1@480000-1113600`), or the id alone for the whole file.

use super::makers::{read, Row};
use super::record::{to_file_value, ChannelsRead, KeptRecord};
use super::{current, keep, Kept};
use crate::annotations::{now_iso8601, Annotation, AnnotationId, AnnotationKind, Group, Region};
use crate::format_time::format_time_range;
use crate::measure::{self, Shown};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use oversample_core::annotation_tags::AUTO;
use oversample_core::measure::Measure;
use serde::{de::DeserializeOwned, Serialize};
use std::future::Future;
use std::pin::Pin;

/// Every measure whose results can be kept.
pub static PROGRAMS: [Program; 1] = [Program::of::<crate::power_spectrum::PowerSpectrum>()];

/// A [`Measure`] whose results can be kept as annotations.
pub trait KeptMeasure: Measure {
    /// The start of its `auto` tag's value, such as `power-peaks-1`. It gets
    /// a new number when the same settings give other results than before.
    const ID: &'static str;
    /// Its name in the Annotations tab.
    const TITLE: &'static str;
    /// The settings as they are in the file.
    type Saved: Serialize + DeserializeOwned;

    fn save(settings: &Self::Settings, join: &Self::Join) -> Self::Saved;

    /// The settings to measure with again, or why that can't be done, as the
    /// end of the line "Can't regenerate: …".
    fn load(saved: Self::Saved) -> Result<(Self::Settings, Self::Join), String>;

    /// The settings with their names and units, the most important first.
    fn rows(saved: &Self::Saved) -> Vec<Row>;

    /// The result as annotations. None: nothing was found.
    fn annotate(out: &Self::Out, set: &mut NewSet);
}

/// The annotations of a set that is being made.
pub struct NewSet {
    tag: String,
    now: String,
    /// The part measured, seconds.
    pub part: (f64, f64),
    group: Option<AnnotationId>,
    list: Vec<Annotation>,
    new_id: fn() -> AnnotationId,
}

impl NewSet {
    fn new(id: &str, now: &str, part: (f64, f64)) -> Self {
        Self {
            tag: format!("{AUTO}={id}"),
            now: now.to_string(),
            part,
            group: None,
            list: Vec::new(),
            new_id: AnnotationId::new,
        }
    }

    /// Put the annotations that come after this in a new group.
    pub fn group(&mut self, label: &str) {
        self.group = None;
        self.add(AnnotationKind::Group(Group {
            label: Some(label.to_string()),
            color: None,
            collapsed: Some(false),
        }));
        self.group = self.list.last().map(|a| a.id.clone());
    }

    /// A region with the times `from` to `to`, seconds, and the frequencies
    /// `band`, Hz.
    pub fn region(
        &mut self,
        (from, to): (f64, f64),
        band: Option<(f64, f64)>,
        label: String,
        colour: Option<&str>,
    ) {
        self.add(AnnotationKind::Region(Region {
            time_start: from,
            time_end: to,
            freq_low: band.map(|b| b.0),
            freq_high: band.map(|b| b.1),
            label: Some(label),
            color: colour.map(str::to_string),
            locked: None,
        }));
    }

    fn add(&mut self, kind: AnnotationKind) {
        self.list.push(Annotation {
            id: (self.new_id)(),
            kind,
            created_at: self.now.clone(),
            modified_at: self.now.clone(),
            notes: None,
            parent_id: self.group.clone(),
            sort_order: self.group.is_some().then_some(self.list.len() as f64),
            tags: vec![self.tag.clone()],
            label_default: None,
            play: None,
            unknown: Default::default(),
        });
    }
}

/// The `auto` value of `program`'s set for samples `part` of a recording
/// with `total` samples.
fn set_id(program: &str, (start, end): (u64, u64), total: u64) -> String {
    if start == 0 && end >= total {
        program.to_string()
    } else {
        format!("{program}@{start}-{end}")
    }
}

/// The annotations and the record of `out`. `None`: nothing was found.
fn make<M: KeptMeasure>(
    sound: &Sound,
    part: (u64, u64),
    (settings, join): (&M::Settings, &M::Join),
    out: &M::Out,
) -> Option<(Vec<Annotation>, KeptRecord)> {
    let id = set_id(M::ID, part, sound.total);
    let now = now_iso8601();
    let rate = sound.rate();
    let mut set = NewSet::new(&id, &now, (part.0 as f64 / rate, part.1 as f64 / rate));
    M::annotate(out, &mut set);
    if set.list.is_empty() {
        return None;
    }
    let layout = sound.source.as_ref().and_then(|s| s.channel_layout());
    let mut record = KeptRecord::new(
        &id,
        &now,
        sound.key.rate,
        &ChannelsRead::of_shown(sound.key.view, sound.channels, layout.as_ref()),
        yaml_serde::Value::Null,
        to_file_value(&M::save(settings, join)),
    );
    record.samples = (id != M::ID).then_some(part);
    Some((set.list, record))
}

/// Keep the result a tab shows, in place of the set kept before for the same
/// part. Says what it did in a toast.
pub fn keep_shown<M: KeptMeasure>(state: AppState, shown: &Shown<M>) {
    let part = &shown.part;
    let Some(file) = part.sound.key.file else {
        return;
    };
    let made = make::<M>(
        &part.sound,
        (part.start, part.end),
        (&shown.settings, &shown.join),
        &shown.out,
    );
    let kept = made.and_then(|(annotations, record)| {
        let id = record.id.clone();
        keep(state, file, annotations, current::tagged(&id), Some(record))
    });
    if let Some(k) = kept {
        state.show_info_toast(k.toast(state, "kept"));
    }
}

/// The note for a tab's Keep button when Keep replaces a set
/// ([`super::replaces_note`]). `None` when there is none for this part.
/// Reactive.
pub fn replaces_note<M: KeptMeasure>(state: AppState, shown: &Shown<M>) -> Option<String> {
    let part = &shown.part;
    let id = set_id(M::ID, (part.start, part.end), part.sound.total);
    let (count, made_at) = super::existing(state, current::tagged(&id));
    super::replaces_note(state, count, made_at.as_deref(), &format!("#{AUTO}={id}"))
}

/// What a Regenerate gives a program.
pub struct Again {
    pub state: AppState,
    pub file: u64,
    pub record: KeptRecord,
    /// Called with the share done, 0 to 1.
    pub done: Box<dyn Fn(f64)>,
    /// False when the user stopped it.
    pub alive: Box<dyn Fn() -> bool>,
}

/// `None` when stopped, or the sound could not be read; `Some(None)` when
/// nothing was found.
type Outcome = Option<Option<Kept>>;

async fn run_again<M: KeptMeasure>(a: Again) -> Outcome {
    let (settings, join) = M::load(read(&a.record.settings)?).ok()?;
    let channels = a.record.channels_read()?;
    let sound = Sound::of_file(a.state, a.file, |source| {
        channels.view(source.channel_count(), source.channel_layout().as_ref())
    })?;
    let (start, end) = a.record.samples.unwrap_or((0, sound.total));
    let part = (start.min(sound.total), end.min(sound.total));
    let out =
        measure::get_with_progress::<M>(a.state, &sound, &settings, &join, part, &a.alive, &a.done)
            .await?;
    if !(a.alive)() {
        return None;
    }
    let Some((annotations, record)) = make::<M>(&sound, part, (&settings, &join), &out) else {
        return Some(None);
    };
    let id = a.record.id.clone();
    Some(keep(
        a.state,
        a.file,
        annotations,
        current::tagged(&id),
        Some(record),
    ))
}

/// A [`KeptMeasure`] without its type, for a table of them.
pub struct Program {
    pub id: &'static str,
    pub title: &'static str,
    /// The settings in a record. `None` when they can't be read.
    pub rows: fn(&KeptRecord) -> Option<Vec<Row>>,
    /// Why a record can't be regenerated. `Err(None)`: its settings can't be
    /// read.
    pub check: fn(&KeptRecord) -> Result<(), Option<String>>,
    pub again: fn(Again) -> Pin<Box<dyn Future<Output = Outcome>>>,
}

impl Program {
    const fn of<M: KeptMeasure>() -> Self {
        Self {
            id: M::ID,
            title: M::TITLE,
            rows: |r| Some(M::rows(&read(&r.settings)?)),
            check: |r| {
                let saved = read(&r.settings).ok_or(None)?;
                M::load(saved).map(|_| ()).map_err(Some)
            },
            again: |a| Box::pin(run_again::<M>(a)),
        }
    }

    /// The program that made the set with the `auto` value `id`.
    pub fn of_set(id: &str) -> Option<&'static Self> {
        let program = id.split_once('@').map_or(id, |(program, _)| program);
        PROGRAMS.iter().find(|p| p.id == program)
    }

    /// The part measured and the settings, on one line: "1.250–2.900s · NFFT
    /// 2048".
    pub fn summary(&self, record: &KeptRecord) -> Option<String> {
        let part = record
            .samples
            .zip(record.sample_rate_hz)
            .map(|((a, b), rate)| {
                let rate = f64::from(rate.max(1));
                format_time_range(a as f64 / rate, b as f64 / rate, 3)
            });
        let settings = (self.rows)(record)?
            .into_iter()
            .map(|(name, value)| format!("{name} {value}"));
        Some(
            part.or(Some("Whole file".to_string()))
                .into_iter()
                .chain(settings.take(2))
                .collect::<Vec<_>>()
                .join(" \u{b7} "),
        )
    }
}

impl PartialEq for Program {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Program {}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_part_has_a_set_of_its_own() {
        assert_eq!(set_id("x-1", (0, 900), 900), "x-1");
        assert_eq!(set_id("x-1", (100, 900), 900), "x-1@100-900");
        for p in &PROGRAMS {
            for id in [p.id.to_string(), set_id(p.id, (5, 80), 900)] {
                assert_eq!(Program::of_set(&id), Some(p));
                // The value can be written as a tag and read back.
                let tag = oversample_core::annotation_tags::Tag::from_stored(&format!("auto={id}"));
                assert_eq!(tag.value.as_deref(), Some(id.as_str()));
            }
        }
        assert_eq!(Program::of_set("calls-4"), None);
    }

    #[test]
    fn the_annotations_of_a_set_have_its_tag_and_time() {
        let mut set = NewSet::new("x-1", "2026-12-24T01:00:00.000Z", (1.0, 2.0));
        // `AnnotationId::new` needs a browser.
        set.new_id = || {
            use std::sync::atomic::{AtomicU32, Ordering};
            static NEXT: AtomicU32 = AtomicU32::new(0);
            NEXT.fetch_add(1, Ordering::Relaxed).to_string().into()
        };
        set.group("All");
        set.region((1.0, 2.0), Some((10.0, 20.0)), "One".into(), None);
        set.region((1.0, 2.0), None, "Two".into(), Some("#fff"));
        let [group, one, two] = &set.list[..] else {
            panic!()
        };
        assert!(set
            .list
            .iter()
            .all(|a| a.tags == ["auto=x-1"] && a.created_at == "2026-12-24T01:00:00.000Z"));
        assert_eq!(group.parent_id, None);
        assert_eq!(one.parent_id.as_ref(), Some(&group.id));
        assert_eq!(two.parent_id.as_ref(), Some(&group.id));
        assert!(one.sort_order < two.sort_order);
    }
}
