//! The method that the Calls tab has until the user picks one: the in-built
//! detector for a recording that can have bat calls, which finds and measures
//! them at once, and BirdNET+ V3.0 for others and for live sound.

use crate::state::store_fields::*;
use crate::state::{AppState, DetectionMethod};
use leptos::prelude::*;
use oversample_ipc::classifier::BATS_MIN_SOURCE_RATE;

/// The method for a recording at `rate`. `None`: nothing is open.
fn for_rate(rate: Option<u32>) -> DetectionMethod {
    match rate {
        Some(rate) if rate >= BATS_MIN_SOURCE_RATE => DetectionMethod::Inbuilt,
        _ => DetectionMethod::default(),
    }
}

/// The user's own choice. It stays for all recordings of this session.
pub fn pick(state: AppState, method: DetectionMethod) {
    state.call_detection.method_picked().set(true);
    change(state, method);
}

fn change(state: AppState, method: DetectionMethod) {
    if state.call_detection.method().get_untracked() != method {
        state.call_detection.method().set(method);
        state.call_detection.selected_window().set(None);
    }
}

/// Starts the Effect that chooses the method for each recording that is
/// opened. Call once at startup.
pub fn install(state: AppState) {
    let open = Memo::new(move |_| {
        let id = state.current_file_id_tracked()?;
        state.library.files().with(|files| {
            let file = files.iter().find(|f| f.id == id)?;
            Some((id, file.audio.sample_rate))
        })
    });
    // A scene has a method of its own, and closing it puts back the one from
    // before, which can be that of another recording.
    let in_scene = Memo::new(move |_| state.scenes.open().with(Option::is_some));
    Effect::new(move |_| {
        let open = open.get();
        if in_scene.get() || state.call_detection.method_picked().get_untracked() {
            return;
        }
        // Not tracked: a recording keeps the list of birds it had while it was
        // made, until the user opens another file.
        let live = state.live_entry_untracked();
        let recorded = open.filter(|(id, _)| live != Some(*id));
        change(state, for_rate(recorded.map(|(_, rate)| rate)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_with_room_for_bat_calls_start_with_the_in_built_method() {
        assert_eq!(for_rate(Some(96_000)), DetectionMethod::Inbuilt);
        assert_eq!(for_rate(Some(384_000)), DetectionMethod::Inbuilt);
        assert_eq!(for_rate(Some(48_000)), DetectionMethod::BirdNetV3);
        assert_eq!(for_rate(None), DetectionMethod::BirdNetV3);
    }
}
