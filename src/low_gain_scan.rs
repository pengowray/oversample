//! Where each channel of a 32-bit float file was on a dual-ADC recorder's
//! low-gain ADC, over the whole file ([`LowGainScan`]). Data analysis shows
//! the result as its Low-gain ADC rows, and Birds and bats as boxes and list
//! rows. They and Regenerate of kept low-gain stretches share one scan
//! (`crate::measure::scan`), whose result stays until the file is closed.
//!
//! The scan stops when its file is no longer the current file, or when none
//! of them wants it; it starts again from the beginning the next time.

use crate::measure::{self, Ask, Going, Priority};
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod, LoadedFile, RightSidebarTab};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::source::ChannelView;
pub use oversample_core::dsp::float_grid::LowGainChannel;
use oversample_core::dsp::float_grid::LowGainScan;
use std::rc::Rc;

/// How far the scan of a file has got.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not started, or stopped part-way.
    NotStarted,
    /// Started, with no progress yet.
    Measuring,
    /// Running: the percent of the whole scan done. The first reading (every
    /// channel's steps) is the first half and the second one (the stretches)
    /// the second, so a file with no second reading goes from 50% to done.
    Checking(u32),
    /// Per channel.
    Done(Rc<Vec<LowGainChannel>>),
}

/// True for a file the scan can read: 32-bit float with a known length.
pub fn applies(file: &LoadedFile) -> bool {
    let m = &file.audio.metadata;
    m.is_float
        && m.bits_per_sample == 32
        && m.zc_data.is_none()
        && file.audio.source.total_samples() > 0
        && !file.audio.source.length_is_estimated()
}

/// Every channel is read, whichever the user has chosen.
fn sound(state: AppState, file: u64) -> Option<Sound> {
    Sound::of_file(state, file, |_| Some(ChannelView::MonoMix))
}

/// The result for file `file` at its present sample rate, once its scan has
/// finished. Reactive.
pub fn result(state: AppState, file: u64) -> Option<Rc<Vec<LowGainChannel>>> {
    measure::look::<LowGainScan>(&sound(state, file)?.id(), &()).finished()
}

/// How far the scan of file `file` at its present sample rate has got.
/// Reactive, and follows the progress of both readings.
pub fn status(state: AppState, file: u64) -> Status {
    if let Some(done) = result(state, file) {
        return Status::Done(done);
    }
    let going = sound(state, file).map(|s| measure::going::<LowGainScan>(&s.id(), &()));
    match going.unwrap_or(Going::No) {
        Going::No => Status::NotStarted,
        Going::Waiting => Status::Measuring,
        Going::Reading(share) => Status::Checking((share * 100.0).round() as u32),
    }
}

/// True while file `file` is the current file and the Data analysis tab, or
/// Birds and bats in the Call detection tab, wants its result.
fn wanted(state: AppState, file: u64) -> bool {
    if state.current_file_id() != Some(file) {
        return false;
    }
    match state.panels.right_tab().get_untracked() {
        RightSidebarTab::Analysis => true,
        RightSidebarTab::CallDetection => {
            state.call_detection.method().get_untracked() == DetectionMethod::Combined
                && crate::classifier::combined::scans(state, file).of_whole()
        }
        _ => false,
    }
}

/// Start the scan of file `file` (the current file) for the open tab, unless
/// it has finished or is running at the file's present sample rate.
pub fn ensure(state: AppState, file: u64) {
    if untrack(|| status(state, file)) != Status::NotStarted {
        return;
    }
    spawn_local(async move {
        let wanted = move || wanted(state, file);
        read(state, file, || Priority::Tab, &wanted, |_| {}).await;
    });
}

/// The result, from the scan that is there or a new one. `progress` is called
/// with the share done, 0 to 1. `None` when `wanted` turns false first, or
/// the file has no such scan ([`applies`]).
pub async fn read(
    state: AppState,
    file: u64,
    priority: impl Fn() -> Priority + 'static,
    wanted: &dyn Fn() -> bool,
    progress: impl Fn(f64) + 'static,
) -> Option<Rc<Vec<LowGainChannel>>> {
    let applies = (state.library.files())
        .with_untracked(|files| files.iter().find(|f| f.id == file).is_some_and(applies));
    let sound = sound(state, file).filter(|_| applies)?;
    let (rate, channels, total) = (sound.key.rate, sound.channels, sound.total);
    let new = || LowGainScan::new(rate, channels, total);
    let ask = Ask::new(sound, (), progress);
    ask.scan(state, priority, wanted, new).await
}
