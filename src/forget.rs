//! Dropping what was found and measured in a recording, when it is closed and
//! when its sound changes. The only place that does: a new store of results
//! for each file has a line here, unless `crate::measure` keeps them.

use crate::components::file_sidebar::call_detection_panel;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// The file `file` was closed.
pub fn closed(state: AppState, file: u64) {
    crate::live_state::forget_entry(&state, file);
    crate::canvas::tile_cache::file_closed(file);
    crate::canvas::note_fit::forget_file(file);
    crate::canvas::note_tiles::file_closed(file);
    crate::birds_heard::file_closed(file);
    crate::classifier::mic_readings::file_closed(file);
    new_sound(state, file);
}

/// The file's entry has another sound: a recording's entry gets the whole
/// recording.
pub fn new_sound(state: AppState, file: u64) {
    detections(state, file);
    crate::measure::forget_file(file);
    crate::channel_choice::forget_file(file);
    crate::source_layers::forget_file(file);
    let gain = state.gain;
    gain.selection_peak_cache().update(|c| c.forget_file(file));
    gain.processed_peak_cache().update(|c| c.forget_file(file));
    (state.spect.noise_floors()).maybe_update(|m| m.remove(&file).is_some());
}

/// The file is read at another sample rate, which moves every time in it.
/// What `crate::measure` keeps belongs to a rate: the old results are not
/// shown at the new rate, and are found again when it is changed back.
pub fn new_rate(state: AppState, file: u64) {
    detections(state, file);
}

/// Stops what detects in the file, and drops what the call detector and the
/// classifiers found, with all that was made from it.
fn detections(state: AppState, file: u64) {
    call_detection_panel::forget_file(state, file);
    crate::classifier::forget_file(state, file);
    crate::live_embedding::forget_file(state, file);
    crate::components::sound_groups::forget_file(file);
    crate::live_sounds::sound_changed(file);
}
