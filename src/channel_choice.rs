//! The channel choice for files with more than 2 channels: the peak that Auto
//! gain uses for it, and the pictures of the file that follow it.
//!
//! The app has one choice for all files (`viewmode.channel_view`). Each file's
//! source gives what it means for that file (`AudioSource::resolve_view`), and
//! the tiles, the Wave view and playback read through the source. What is
//! made once when a file is opened is made again here for another choice: the
//! preview, the whole-file overview and the noise floor of the Auto range.
//!
//! Results measured from a file's audio (detected calls, the classifiers'
//! windows, noise) are kept under the channels they were read from
//! ([`MeasuredChannels`], [`measured`]).
//!
//! For files with 1 or 2 channels only [`set`] is used.

use crate::audio::source::{ChannelView, DEFAULT_ANALYSIS_WINDOW_SECS};
use crate::canvas::display_dc::{self, DcTarget};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, LoadedFile};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::dsp::overview_spectrogram::{
    overview_column, overview_column_count, overview_hop, overview_image_or_black, OVERVIEW_FFT,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A file and the channels of it that call detection and the classifiers
/// read: what their results are kept under. The classifiers read the mono mix
/// of a file with 1 or 2 channels (`AudioSource::measured_view`), and the
/// in-built detector the chosen channel ([`searched`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeasuredChannels {
    pub file: u64,
    pub view: ChannelView,
}

impl MeasuredChannels {
    /// The mono mix of file `file`.
    pub const fn mono(file: u64) -> Self {
        MeasuredChannels {
            file,
            view: ChannelView::MonoMix,
        }
    }

    /// The sound that they are read of, at its present rate. Reactive.
    pub fn sound(self, state: AppState) -> Option<Sound> {
        state.library.files().track();
        Sound::of_file(state, self.file, |_| Some(self.view))
    }
}

thread_local! {
    /// The [`MeasuredChannels`] now of each file with more than 2 channels. Set
    /// by [`install`]. A choice that changes no such file's channels does
    /// not notify what reads it.
    static MEASURED: Cell<Option<Memo<Vec<MeasuredChannels>>>> = const { Cell::new(None) };
    /// The view each file's pictures show, with the sample rate they were
    /// made at, by file id. File ids are never reused.
    static SHOWN: RefCell<HashMap<u64, (u32, ChannelView)>> = RefCell::new(HashMap::new());
    /// The peak in dBFS of the first 30 s as played, by file id, sample rate
    /// and view. `None` when it is silent.
    static FIRST_PEAKS: RefCell<HashMap<(u64, u32, ChannelView), Option<f64>>> =
        RefCell::new(HashMap::new());
}

/// The [`MeasuredChannels`] of the files with more than 2 channels when the
/// app's choice is `view`.
fn measured_now(files: &[LoadedFile], view: ChannelView) -> Vec<MeasuredChannels> {
    files
        .iter()
        .filter(|f| f.audio.source.channel_count() > 2)
        .map(|f| MeasuredChannels {
            file: f.id,
            view: f.audio.source.measured_view(view),
        })
        .collect()
}

/// The channels of file `file` that call detection and the classifiers read
/// with the present choice. Reactive. Do not call it inside an update of
/// `library`.
pub fn measured(state: AppState, file: u64) -> MeasuredChannels {
    let find = |all: &Vec<MeasuredChannels>| all.iter().find(|c| c.file == file).copied();
    let found = match MEASURED.get() {
        Some(m) => m.with(find),
        // Before `install`.
        None => {
            let view = state.viewmode.channel_view().get();
            find(&state.library.files().with(|f| measured_now(f, view)))
        }
    };
    found.unwrap_or(MeasuredChannels::mono(file))
}

/// [`measured`] without tracking.
pub fn measured_untracked(state: AppState, file: u64) -> MeasuredChannels {
    untrack(|| measured(state, file))
}

/// The channels of file `file` that the in-built call detector searches.
/// Under Birds and bats they are those of the classifiers ([`measured`]). Else
/// they are the ones that the Calls tab lists the calls of, also one channel
/// of a stereo file, so that the boxes and trains are of the same calls.
/// Reactive. Do not call it inside an update of `library`.
pub fn searched(state: AppState, file: u64) -> MeasuredChannels {
    if state.call_detection.method().get() != DetectionMethod::Combined
        && state.current_file_id_tracked() == Some(file)
    {
        let view = crate::region::tabs::bat_calls().view(state);
        let sound = Sound::of_file(state, file, |source| Some(source.shown_view(view)));
        if let Some(sound) = sound {
            return MeasuredChannels {
                file,
                view: sound.key.view,
            };
        }
    }
    measured(state, file)
}

/// True while `channels` is what is read of the current file. A scan of
/// `channels` goes on only while this is true.
pub fn is_current(state: AppState, channels: MeasuredChannels) -> bool {
    state.current_file_id() == Some(channels.file)
        && measured_untracked(state, channels.file) == channels
}

/// Choose `view` for a file with more than 2 channels. While audio plays,
/// playback goes on with the new channels (`track_replay_params`).
pub fn choose(state: AppState, view: ChannelView) {
    // The Wave view and the overview tell buffers apart by their address,
    // which a new view's buffer can have from an old one.
    crate::canvas::waveform_renderer::clear_wave_mip();
    crate::components::overview::clear_wave_cache();
    // A gain held back while playing was for the channels chosen before.
    if state.gain.held_auto_db().get_untracked().is_some() {
        state.gain.held_auto_db().set(None);
    }
    // Learned again from the new channels when the display uses it.
    state.display.auto_noise_floor().set(None);
    set(state, view);
}

/// Set the choice and draw the tiles again, for a file with any number of
/// channels.
pub fn set(state: AppState, view: ChannelView) {
    let before = state.viewmode.channel_view().get_untracked();
    state.viewmode.channel_view().set(view);
    crate::canvas::tile_cache::clear_all_caches();
    // Files whose call detection and classifiers now read other channels.
    let mut other_channels = Vec::new();
    // Tiles are also made from the columns kept for each file.
    state.library.files().with_untracked(|files| {
        for file in files {
            let source = &file.audio.source;
            if source.shown_view(before) != source.shown_view(view) {
                crate::canvas::spectral_store::forget_columns(file.id);
            }
            if source.measured_view(before) != source.measured_view(view) {
                other_channels.push(file.id);
            }
        }
    });
    crate::classifier::channels_changed(state, &other_channels);
    redraw(state);
}

fn redraw(state: AppState) {
    state
        .viewmode
        .tile_ready_signal()
        .update(|n| *n = n.wrapping_add(1));
}

/// Makes the Memo that [`measured`] reads, and starts the Effect that keeps
/// the pictures of files with more than 2 channels in step with the choice.
/// Call once at startup.
pub fn install(state: AppState) {
    MEASURED.set(Some(Memo::new(move |_| {
        let view = state.viewmode.channel_view().get();
        state.library.files().with(|f| measured_now(f, view))
    })));
    Effect::new(move || {
        let view = state.viewmode.channel_view().get();
        let files: Vec<(u64, u32, ChannelView)> = state.library.files().with(|files| {
            files
                .iter()
                .filter(|f| f.audio.channels > 2)
                .map(|f| (f.id, f.audio.sample_rate, f.audio.source.shown_view(view)))
                .collect()
        });
        for (id, rate, view) in files {
            let before = SHOWN.with(|s| s.borrow_mut().insert(id, (rate, view)));
            if before == Some((rate, view)) {
                continue;
            }
            if before.is_some() {
                // Measured again when the new pictures arrive below.
                state.spect.noise_floors().update(|m| {
                    m.remove(&id);
                });
            }
            crate::level_pass::show_view(state, id, view);
            spawn_local(make_pictures(state, id, rate, view));
        }
    });
}

/// Makes the preview of `view` and, for a file held in memory, its whole-file
/// overview. A streamed file's overview comes from `level_pass`.
async fn make_pictures(state: AppState, id: u64, rate: u32, view: ChannelView) {
    let Some((audio, target)) = state.library.files().with_untracked(|files| {
        files
            .iter()
            .find(|f| f.id == id)
            .map(|f| (f.audio.clone(), DcTarget::of(f)))
    }) else {
        return;
    };
    let source = audio.source.as_ref();
    let dc = display_dc::offset(target, source, view)
        .await
        .unwrap_or(0.0);
    let still_shown = || SHOWN.with(|s| s.borrow().get(&id) == Some(&(rate, view)));

    let preview = crate::dsp::fft::compute_view_preview(&audio, view, 256, 128, dc);
    let mut overview = None;
    if source.is_fully_loaded() {
        let total = source.total_samples();
        let (cols, hop) = (overview_column_count(total), overview_hop(total));
        let mut mags = Vec::with_capacity(cols);
        for c in 0..cols {
            if c % 128 == 127 {
                crate::web_util::yield_now().await;
                if !still_shown() {
                    return;
                }
            }
            let window = source.read_region(view, (c * hop) as u64, OVERVIEW_FFT);
            mags.push(overview_column(&window, dc, rate));
        }
        let meta = &audio.metadata;
        overview = overview_image_or_black(&mags, cols, meta.bits_per_sample, meta.is_float);
    }
    if !still_shown() {
        return;
    }
    state.library.files().update(|files| {
        let file = files
            .iter_mut()
            .find(|f| f.id == id && f.audio.sample_rate == rate);
        if let Some(f) = file {
            f.preview = Some(preview);
            if overview.is_some() {
                f.overview_image = overview;
            }
        }
    });
    redraw(state);
}

fn peak_db(peak: f32) -> Option<f64> {
    (peak > 1e-10).then(|| 20.0 * f64::from(peak).log10())
}

/// Forget the peaks of `file`'s first 30 s. For `crate::forget`.
pub fn forget_file(file: u64) {
    FIRST_PEAKS.with(|p| p.borrow_mut().retain(|(id, ..), _| *id != file));
}

/// The peak in dBFS of the first 30 s: of the mono mix, or for a file with
/// more than 2 channels, of what each speaker gets with the present choice.
/// Tracks the choice.
pub fn first_30s_peak_db(state: &AppState, file: &LoadedFile) -> Option<f64> {
    if file.audio.channels <= 2 {
        return file.cached_peak_db;
    }
    let source = &file.audio.source;
    let rate = file.audio.sample_rate;
    let view = source.shown_view(state.viewmode.channel_view().get());
    let key = (file.id, rate, view);
    if let Some(known) = FIRST_PEAKS.with(|p| p.borrow().get(&key).copied()) {
        return known;
    }
    // A streamed file holds this much of itself in memory.
    let len = (DEFAULT_ANALYSIS_WINDOW_SECS * f64::from(rate)) as usize;
    let len = len.min(file.audio.samples.len());
    let peak = peak_db(head_peak(source.as_ref(), view, len));
    FIRST_PEAKS.with(|p| p.borrow_mut().insert(key, peak));
    peak
}

/// The highest sample value that playing `view` sends to either speaker, over
/// the first `len` frames of `source`.
pub fn head_peak(
    source: &dyn crate::audio::source::AudioSource,
    view: ChannelView,
    len: usize,
) -> f32 {
    source
        .played_views(view)
        .into_iter()
        .flat_map(|v| source.read_region(v, 0, len))
        .fold(0.0, |peak, s| peak.max(s.abs()))
}

/// [`first_30s_peak_db`] for the whole file, or `None` until the whole file
/// has been read.
pub fn whole_file_peak_db(state: &AppState, file: &LoadedFile) -> Option<f64> {
    if file.audio.channels <= 2 {
        return file.cached_full_peak_db;
    }
    let view = file
        .audio
        .source
        .shown_view(state.viewmode.channel_view().get());
    crate::level_pass::levels(file.id, file.audio.sample_rate, &file.audio.source)
        .filter(|l| l.whole_file())
        .and_then(|l| l.played_peak(view))
        .and_then(peak_db)
}
