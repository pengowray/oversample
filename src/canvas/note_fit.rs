//! What the Chromagram fits itself to in each file: how sharp or flat its
//! notes are, and the octaves with notes.
//!
//! [`look_at_current`] measures both once for a file ([`crate::dsp::note_survey`]),
//! before its first tile is made. A long recording is looked at in a few
//! places only, so [`hear`] adds the octaves of loud notes in the tiles.
//!
//! Live sound is measured as it comes in ([`listen`]).

use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source;
use crate::canvas::note_tiles;
use crate::canvas::tile_work::{next_other_slice, now_ms};
use crate::dsp::note_survey::{self, LivePart, LiveSurvey, OctavesHeard, Survey};
use crate::dsp::notes::octaves_below_nyquist;
use crate::dsp::notes::NoteRun;
use crate::off;
use crate::state::store_fields::*;
use crate::state::{AppState, LoadedFile};
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use wasm_bindgen_futures::spawn_local;

/// Files with a higher sample rate than this are ultrasonic recordings.
const MUSIC_MAX_RATE: u32 = 100_000;

/// A file and the sound it has now.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileKey {
    file_id: u64,
    source: *const (),
    sample_rate: u32,
    total: u64,
}

impl FileKey {
    pub fn of(file: &LoadedFile) -> Self {
        Self {
            file_id: file.id,
            source: Arc::as_ptr(&file.audio.source).cast(),
            sample_rate: file.audio.sample_rate,
            total: file.audio.source.total_samples(),
        }
    }

    #[cfg(test)]
    pub fn of_nothing() -> Self {
        Self {
            file_id: 0,
            source: std::ptr::null(),
            sample_rate: 48_000,
            total: 0,
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Fit {
    /// How far the notes are above those with A4 = 440 Hz.
    pub cents: f32,
    /// The first octave with notes and how many there are to the last.
    pub octaves: (usize, usize),
    /// The level of the loudest note (dB). `None` when all of the file was
    /// looked at.
    grows_from: Option<f32>,
    pub sample_rate: u32,
}

thread_local! {
    /// `None` while a file is being looked at. File ids are never used twice.
    static FITS: RefCell<HashMap<FileKey, Option<Fit>>> = RefCell::new(HashMap::new());
    static LIVE: RefCell<Option<Live>> = const { RefCell::new(None) };
}

/// The file `file` was closed. Another sound of a file has another key.
pub fn forget_file(file: u64) {
    FITS.with_borrow_mut(|fits| fits.retain(|key, _| key.file_id != file));
}

/// What was heard since the microphone was opened.
struct Live {
    session: u32,
    /// Its entry in the file list.
    file_id: u64,
    sample_rate: u32,
    fit: Fit,
    /// `None` while a part of the sound is being measured.
    survey: Option<LiveSurvey>,
}

impl Live {
    fn new(session: u32, file_id: u64, sample_rate: u32) -> Self {
        let survey = LiveSurvey::new(
            sample_rate,
            searched(sample_rate),
            sample_rate <= MUSIC_MAX_RATE,
        );
        Self {
            session,
            file_id,
            sample_rate,
            fit: live_fit(&survey, sample_rate),
            survey: Some(survey),
        }
    }
}

fn live_fit(survey: &LiveSurvey, sample_rate: u32) -> Fit {
    let octaves = survey
        .octaves()
        .unwrap_or_else(|| without_notes(sample_rate));
    Fit {
        cents: survey.tuning(),
        octaves: (octaves.start, octaves.len()),
        grows_from: None,
        sample_rate,
    }
}

/// The octaves that are looked at: from C1 (33 Hz) up, or in ultrasonic
/// recordings from C8 (4.2 kHz) up.
pub fn searched(sample_rate: u32) -> Range<usize> {
    let there = octaves_below_nyquist(sample_rate);
    let first = if sample_rate > MUSIC_MAX_RATE { 8 } else { 1 };
    first.min(there - 1)..there
}

/// The octaves of a file without notes.
fn without_notes(sample_rate: u32) -> Range<usize> {
    let all = searched(sample_rate);
    if sample_rate > MUSIC_MAX_RATE {
        all
    } else {
        // Up to 4 kHz, near the highest note of a piano.
        all.start..all.end.min(8)
    }
}

/// The file's own notes are known.
pub fn was_looked_at(key: &FileKey) -> bool {
    FITS.with(|f| f.borrow().get(key).is_some_and(Option::is_some))
}

/// What is known about the file on screen. A recording has the values of its
/// live sound until it was looked at. Reactive.
pub fn current(state: AppState) -> Option<Fit> {
    let _ = state.viewmode.tile_ready_signal().get();
    let index = state.library.current_index().get()?;
    let key = state
        .library
        .files()
        .with(|files| files.get(index).map(FileKey::of))?;
    if off::sound_is_partial(state) {
        let session = state.mic.processing_gen().get();
        let heard = LIVE.with(|l| {
            let l = l.borrow();
            let l = l.as_ref()?;
            (l.session == session && l.sample_rate == key.sample_rate).then(|| l.fit.clone())
        });
        return Some(heard.unwrap_or_else(|| Live::new(session, key.file_id, key.sample_rate).fit));
    }
    let own = FITS.with(|f| f.borrow().get(&key).cloned().flatten());
    own.or_else(|| {
        LIVE.with(|l| {
            let l = l.borrow();
            let of_file = |l: &&Live| l.file_id == key.file_id && l.sample_rate == key.sample_rate;
            l.as_ref().filter(of_file).map(|l| l.fit.clone())
        })
    })
}

/// Looks at the file on screen, unless that was done or is being done.
/// Reactive.
pub fn look_at_current(state: AppState) {
    let index = state.library.current_index().get();
    if off::sound_is_partial(state) {
        return;
    }
    state.library.files().with(|files| {
        if let Some(file) = index.and_then(|i| files.get(i)) {
            look_at(state, file);
        }
    });
}

fn look_at(state: AppState, file: &LoadedFile) {
    let key = FileKey::of(file);
    let known = FITS.with(|f| {
        let mut f = f.borrow_mut();
        let known = f.contains_key(&key);
        f.entry(key).or_insert(None);
        known
    });
    if known {
        return;
    }
    let source = file.audio.source.clone();
    spawn_local(async move {
        let fit = measure(source.as_ref(), key).await;
        FITS.with(|f| f.borrow_mut().insert(key, Some(fit)));
        redraw(state);
    });
}

fn redraw(state: AppState) {
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
}

async fn measure(source: &dyn AudioSource, key: FileKey) -> Fit {
    let rate = key.sample_rate;
    let total = key.total as usize;
    let plan = Survey::plan(rate);
    let mut survey = Survey::new(rate);
    let places = note_survey::places(total);
    let whole = places.windows(2).all(|p| p[0].end == p[1].start);
    for place in places {
        let read = plan.samples_for(place.start, place.len(), total);
        // All channels together, so that each of them has the same rows.
        let samples = streaming_source::read_region_ready(
            source,
            ChannelView::MonoMix,
            read.start as u64,
            read.len(),
        );
        let Some(samples) = samples.await else {
            continue;
        };
        if rate <= MUSIC_MAX_RATE {
            survey.add_pitches(&samples);
        }
        let start = place.start * note_survey::HOP - read.start;
        let levels = levels_of(plan.run(samples, start, place.len())).await;
        survey.add_levels(&levels, place.len());
    }
    let octaves = survey
        .octaves(searched(rate))
        .unwrap_or_else(|| without_notes(rate));
    Fit {
        cents: survey.tuning(),
        octaves: (octaves.start, octaves.len()),
        grows_from: (!whole).then(|| survey.loudest(searched(rate))),
        sample_rate: rate,
    }
}

/// Does all of a run, a little in each frame.
async fn levels_of(mut run: NoteRun<'_>) -> Vec<f32> {
    loop {
        let end = next_other_slice().await + now_ms();
        while now_ms() < end {
            if !run.step() {
                return run.into_picture();
            }
        }
    }
}

/// Measures the live sound that came in since the last time, when it is about
/// a second. `there` are the samples in the mic's buffer, counted from the
/// start of the session. Reads no signals reactively.
pub fn listen(state: AppState, file: &LoadedFile, session: u32, there: Range<usize>) {
    let sample_rate = file.audio.sample_rate;
    let next = LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let live = match l.take() {
            Some(live)
                if live.session == session
                    && live.file_id == file.id
                    && live.sample_rate == sample_rate =>
            {
                live
            }
            _ => Live::new(session, file.id, sample_rate),
        };
        let live = l.insert(live);
        let part = live.survey.as_ref()?.next_part(there)?;
        Some((live.survey.take()?, part))
    });
    if let Some((survey, part)) = next {
        spawn_local(listen_to(state, session, survey, part));
    }
}

async fn listen_to(state: AppState, session: u32, mut survey: LiveSurvey, part: LivePart) {
    let samples = note_tiles::live_samples(state, part.read.clone());
    survey.hear_pitches(&part, &samples);
    let plan = survey.plan();
    let levels = levels_of(plan.run(samples, part.start(), part.cols.len())).await;
    survey.hear_levels(&part, &levels);
    let moved = LIVE.with(|l| {
        let mut l = l.borrow_mut();
        let Some(live) = l.as_mut().filter(|l| l.session == session) else {
            return false;
        };
        let fit = live_fit(&survey, live.sample_rate);
        live.survey = Some(survey);
        let moved = live.fit != fit;
        live.fit = fit;
        moved
    });
    if moved {
        redraw(state);
    }
}

/// Adds the octaves of the loud notes in some columns of a file that was not
/// looked at from start to end. `levels` are those of a tile, `hop` samples
/// for each column.
pub fn hear(key: FileKey, levels: &[f32], cols: usize, hop: usize) {
    FITS.with(|f| {
        let mut f = f.borrow_mut();
        let Some(Some(fit)) = f.get_mut(&key) else {
            return;
        };
        let Some(loudest) = fit.grows_from else {
            return;
        };
        let mut heard = OctavesHeard::default();
        heard.add(levels, cols);
        if let Some(more) = heard.loud_octaves(searched(key.sample_rate), loudest, hop) {
            let (first, count) = fit.octaves;
            let start = first.min(more.start);
            fit.octaves = (start, (first + count).max(more.end) - start);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_octaves_that_are_looked_at_depend_on_the_rate() {
        assert_eq!((searched(48_000), without_notes(48_000)), (1..11, 1..8));
        assert_eq!((searched(384_000), without_notes(384_000)), (8..14, 8..14));
        assert_eq!((searched(8_000), without_notes(8_000)), (1..8, 1..8));
        for rate in [1, 20, 40, 100] {
            assert!(!searched(rate).is_empty() && !without_notes(rate).is_empty());
        }
    }
}
