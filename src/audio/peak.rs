use crate::audio::source::ChannelView;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::collections::HashMap;

const CHUNK_SIZE: usize = 256 * 1024; // 256K samples per chunk

/// Key for the selection peak cache: (file_index, start_sample, end_sample,
/// and the view measured, from `AudioSource::measured_view`).
/// Using sample indices avoids floating-point comparison issues.
type SelectionPeakKey = (usize, u64, u64, ChannelView);

/// LRU-style cache for recently computed selection peaks.
/// Keeps the most recent entries so switching between selections is instant.
const MAX_CACHE_ENTRIES: usize = 16;

/// Shared cache for selection peak values. Stored as a signal so reactive
/// code can subscribe to updates.
#[derive(Clone, Debug, Default)]
pub struct PeakCache {
    entries: HashMap<SelectionPeakKey, Option<f64>>,
    /// Insertion order for LRU eviction.
    order: Vec<SelectionPeakKey>,
}

impl PeakCache {
    pub fn get(&self, key: &SelectionPeakKey) -> Option<&Option<f64>> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: SelectionPeakKey, value: Option<f64>) {
        if !self.entries.contains_key(&key) {
            self.order.push(key);
            // Evict oldest if over capacity
            while self.order.len() > MAX_CACHE_ENTRIES {
                let old = self.order.remove(0);
                self.entries.remove(&old);
            }
        }
        self.entries.insert(key, value);
    }

    /// Invalidate all entries for a given file index (e.g. when file is replaced).
    pub fn invalidate_file(&mut self, file_index: usize) {
        self.order.retain(|k| k.0 != file_index);
        self.entries.retain(|k, _| k.0 != file_index);
    }
}

thread_local! {
    /// Selection peaks being measured, so repeated lookups while a scan runs
    /// don't start more. Not reactive on purpose: lookups happen inside
    /// reactive reads.
    static SELECTION_IN_FLIGHT: std::cell::RefCell<std::collections::HashSet<SelectionPeakKey>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

fn peak_db_of(peak: f32) -> Option<f64> {
    (peak > 1e-10).then(|| 20.0 * (peak as f64).log10())
}

/// Start an async selection peak computation. The result is stored in the
/// selection peak cache signal. If already cached, does nothing.
///
/// The peak is of the mono mix, or for a file with more than 2 channels, of
/// what each speaker gets for `view`. A streamed file's samples are loaded before
/// they are read; if part of the selection can't be loaded, nothing is
/// stored and Auto gain keeps using the first-30 s peak. A selection of the
/// whole file takes the whole-file reading's peak once it has finished.
pub fn start_selection_peak_scan(
    state: AppState,
    file_index: usize,
    start_sample: u64,
    end_sample: u64,
    view: ChannelView,
) {
    let key: SelectionPeakKey = (file_index, start_sample, end_sample, view);

    // Already cached, or being measured?
    if state
        .gain
        .selection_peak_cache()
        .with_untracked(|c| c.get(&key).is_some())
        || SELECTION_IN_FLIGHT.with(|f| f.borrow().contains(&key))
    {
        return;
    }

    let Some((id, sr, source)) = state.library.files().with_untracked(|files| {
        files
            .get(file_index)
            .map(|f| (f.id, f.audio.sample_rate, f.audio.source.clone()))
    }) else {
        return;
    };
    let total_file_samples = source.total_samples();

    // The whole file: the whole-file reading may have the peak already.
    if start_sample == 0 && end_sample >= total_file_samples {
        let whole = untrack(|| crate::level_pass::levels(id, sr))
            .filter(|l| l.whole_file())
            .and_then(|l| l.played_peak(view));
        if let Some(peak) = whole {
            state
                .gain
                .selection_peak_cache()
                .update(|c| c.insert(key, peak_db_of(peak)));
            return;
        }
    }

    let len = (end_sample - start_sample) as usize;
    let streaming = crate::audio::streaming_source::is_streaming(source.as_ref());

    // For small selections of a file held in memory (< 2 chunks), compute
    // synchronously: fast enough.
    if !streaming && len <= CHUNK_SIZE * 2 {
        let peak = source
            .played_views(view)
            .into_iter()
            .flat_map(|v| source.read_region(v, start_sample, len))
            .fold(0.0f32, |peak, s| peak.max(s.abs()));
        state
            .gain
            .selection_peak_cache()
            .update(|c| c.insert(key, peak_db_of(peak)));
        return;
    }

    SELECTION_IN_FLIGHT.with(|f| f.borrow_mut().insert(key));
    leptos::task::spawn_local(async move {
        let peak = selection_peak(state, key, sr, total_file_samples, source).await;
        SELECTION_IN_FLIGHT.with(|f| f.borrow_mut().remove(&key));
        if let Some(peak) = peak {
            state
                .gain
                .selection_peak_cache()
                .update(|c| c.insert(key, peak_db_of(peak)));
        }
    });
}

/// The peak of the selection `key`, read a piece at a time. `None`
/// when the file was closed or changed, the selection changed, or part of it
/// could not be loaded.
async fn selection_peak(
    state: AppState,
    key: SelectionPeakKey,
    sr: u32,
    total_file_samples: u64,
    source: std::sync::Arc<dyn crate::audio::source::AudioSource>,
) -> Option<f32> {
    let (file_index, start_sample, end_sample, view) = key;
    let views = source.played_views(view);
    let end_sample = end_sample.min(total_file_samples);
    let mut peak: f32 = 0.0;
    let mut offset = start_sample;
    while offset < end_sample {
        let chunk_len = ((end_sample - offset) as usize).min(CHUNK_SIZE);
        let mut samples = None;
        // One more try after a failed load.
        for attempt in 0..2 {
            if attempt > 0 {
                crate::web_util::sleep_ms(200).await;
            }
            samples = crate::audio::streaming_source::read_views_ready(
                source.as_ref(),
                &views,
                offset,
                chunk_len,
            )
            .await
            .views;
            if samples.is_some() {
                break;
            }
        }
        let Some(samples) = samples else {
            log::warn!(
                "selection peak: samples at {:.1} s could not be loaded; peak not measured",
                offset as f64 / sr as f64
            );
            return None;
        };
        peak = samples
            .iter()
            .flatten()
            .fold(peak, |peak, s| peak.max(s.abs()));
        offset += chunk_len as u64;

        // Yield to keep UI responsive
        crate::web_util::yield_now().await;

        // Stop if the file was closed or changed, or another selection was made.
        let still_valid = state.library.files().with_untracked(|files| {
            files.get(file_index).is_some_and(|f| {
                f.audio.sample_rate == sr && f.audio.source.total_samples() == total_file_samples
            })
        });
        let same_selection = state
            .interaction
            .selection()
            .get_untracked()
            .is_some_and(|sel| {
                (sel.time_start * sr as f64) as u64 == key.1
                    && (sel.time_end * sr as f64) as u64 == key.2
            });
        if !still_valid || !same_selection {
            return None;
        }
    }
    Some(peak)
}

/// Seconds of audio the processed peak covers when nothing is selected, from
/// the start of the file, like the "30s" peak source.
pub(crate) const PROCESSED_PEAK_SECS: f64 = 30.0;

/// Seconds processed between yields to the browser.
const PROCESSED_SLICE_SECS: f64 = 2.0;

/// Processed peak for each file (by `LoadedFile::id`): the fingerprint of the
/// DSP settings it was measured with, and the peak in dBFS (`None` when the
/// processed audio was silent). One entry per file; a new fingerprint
/// replaces the old one.
#[derive(Clone, Debug, Default)]
pub struct ProcessedPeakCache {
    entries: HashMap<u64, (u64, Option<f64>)>,
}

impl ProcessedPeakCache {
    /// The peak measured for `file_id` with these DSP settings, if any.
    pub fn get(&self, file_id: u64, fingerprint: u64) -> Option<Option<f64>> {
        self.entries
            .get(&file_id)
            .filter(|(fp, _)| *fp == fingerprint)
            .map(|(_, peak)| *peak)
    }

    fn insert(&mut self, file_id: u64, fingerprint: u64, peak_db: Option<f64>) {
        self.entries.insert(file_id, (fingerprint, peak_db));
    }

    /// Forget the peak of `file_id` (its sound has changed).
    pub fn forget_file(&mut self, file_id: u64) {
        self.entries.remove(&file_id);
    }
}

thread_local! {
    /// The (file id, fingerprint) being scanned, so repeated lookups while a
    /// scan runs don't start more. Not reactive on purpose: lookups happen
    /// inside reactive reads.
    static PROCESSED_IN_FLIGHT: std::cell::Cell<Option<(u64, u64)>> =
        const { std::cell::Cell::new(None) };
}

/// Fingerprint of everything that changes the processed audio: the playback
/// parameters (with gain off, including the selection's band), the channel
/// view and the time range measured.
pub(crate) fn processed_fingerprint(
    params: &crate::audio::streaming_playback::PlaybackParams,
    view: ChannelView,
    range_secs: (f64, f64),
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{params:?}|{view:?}|{range_secs:?}").hash(&mut h);
    h.finish()
}

/// Measure the true peak ([`crate::dsp::true_peak`]) of `range_secs` after
/// the playback filters and mode, before gain, in the background, and store it in `processed_peak_cache`.
/// `params` must come from `snapshot_dsp_params`. Runs in 2 s slices with a
/// yield between them; stops if the file is closed or gets another sound.
pub(crate) fn start_processed_peak_scan(
    state: AppState,
    file_id: u64,
    view: ChannelView,
    range_secs: (f64, f64),
    fingerprint: u64,
    params: crate::audio::streaming_playback::PlaybackParams,
) {
    if PROCESSED_IN_FLIGHT.with(|f| f.get()) == Some((file_id, fingerprint)) {
        return;
    }
    let Some((source, sr, duration)) = state.library.files().with_untracked(|files| {
        files.iter().find(|f| f.id == file_id).map(|f| {
            (
                f.audio.source.clone(),
                f.audio.sample_rate,
                f.audio.duration_secs,
            )
        })
    }) else {
        return;
    };
    PROCESSED_IN_FLIGHT.with(|f| f.set(Some((file_id, fingerprint))));

    leptos::task::spawn_local(async move {
        let views = crate::audio::streaming_playback::output_views(
            source.as_ref(),
            view,
            sr,
            &params,
        );
        let end = range_secs.1.min(duration);
        let mut peak: f32 = 0.0;
        let mut t = range_secs.0.max(0.0);
        // Set when part of the range could not be loaded. The peak is then
        // stored as unknown, so Auto gain uses the raw first-30 s peak.
        let mut unread = false;
        while t < end {
            let t1 = (t + PROCESSED_SLICE_SECS).min(end);
            let mut bufs = None;
            // One more try after a failed load.
            for attempt in 0..2 {
                if attempt > 0 {
                    crate::web_util::sleep_ms(200).await;
                }
                bufs = crate::audio::export::process_region_ready(
                    source.as_ref(),
                    &views,
                    sr,
                    t,
                    t1,
                    &params,
                    |_| true,
                )
                .await
                .ok();
                if bufs.is_some() {
                    break;
                }
            }
            let Some(bufs) = bufs else {
                log::warn!(
                    "processed peak: audio at {t:.1} s could not be loaded; peak not measured"
                );
                unread = true;
                break;
            };
            for buf in bufs {
                peak = peak.max(crate::dsp::true_peak::true_peak(&buf));
            }
            t = t1;
            crate::canvas::tile_cache::yield_to_browser().await;
            if !state.file_has_source(file_id, &source) {
                PROCESSED_IN_FLIGHT.with(|f| f.set(None));
                // What shows the peak looks again, and starts on the file's new
                // sound when it is still open.
                state
                    .gain
                    .processed_peak_cache()
                    .update(|c| c.forget_file(file_id));
                return;
            }
        }
        let peak_db = if unread { None } else { peak_db_of(peak) };
        PROCESSED_IN_FLIGHT.with(|f| f.set(None));
        state
            .gain
            .processed_peak_cache()
            .update(|c| c.insert(file_id, fingerprint, peak_db));
    });
}
