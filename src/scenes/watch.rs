//! What runs by itself: finding changes while a scene is open, closing it
//! when the mic or a timeline starts, following Undo and Google Drive, and
//! opening the scene a file names in `open_with`.

use super::apply::{self, How};
use super::codec::{decode, encode};
use super::Scene;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;

/// Time between two looks at the settings. They are read without tracking,
/// so nothing runs in between, also while playing or scrolling.
const LOOK_MS: i32 = 150;

/// Looks for changes until another scene opens or this one closes.
pub(super) async fn run(state: AppState, epoch: u32) {
    while apply::is_current(epoch) {
        look(state);
        crate::web_util::sleep_ms(LOOK_MS).await;
    }
}

fn look(state: AppState) {
    let Some((controls, count)) = super::edit::changes(state) else {
        return;
    };
    if state.scenes.changed().with_untracked(|c| *c != controls) {
        state.scenes.changed().set(controls);
    }
    if state.scenes.change_count().get_untracked() != count {
        state.scenes.change_count().set(count);
    }
    let moved = has_moved(state);
    if state.scenes.moved().get_untracked() != moved {
        state.scenes.moved().set(moved);
    }
}

/// Whether the time shown or the selection differs from the scene's, by more
/// than a pixel or so.
fn has_moved(state: AppState) -> bool {
    let Some((time, range)) = apply::with_session(|s| (s.scene.time_secs(), s.scene.range_secs()))
    else {
        return false;
    };
    let differs = |a: Option<(f64, f64)>, b: Option<(f64, f64)>, within: f64| match (a, b) {
        (Some(a), Some(b)) => (a.0 - b.0).abs() > within || (a.1 - b.1).abs() > within,
        (a, b) => a.is_some() != b.is_some(),
    };
    let now = apply::time_now(state);
    let pixel = now.map_or(0.0, |(a, b)| (b - a) / 500.0);
    // A canvas with no size yet shows no time.
    (now.is_some() && differs(now, time, pixel)) || differs(apply::range_now(state), range, 1e-6)
}

/// The Effects. Called once, when the app starts.
pub fn install(state: AppState) {
    // The mic and timelines have no scenes. Another open file is caught
    // earlier (`apply::leave_if_file_left`).
    Effect::new(move |_| {
        if state.sound_in() || state.timeline.active().with(Option::is_some) {
            apply::leave_now(state);
        }
    });
    // Undo, redo, a Google Drive copy or an import can change or remove the
    // open scene.
    Effect::new(move |_| {
        let Some(open) = state.scenes.open().get() else {
            return;
        };
        let scene = state.annotations.store().with(|store| {
            let set = store.get(open.file_id)?;
            set.scenes.get(&open.id).cloned()
        });
        if state.current_file_id() == Some(open.file_id) {
            follow(state, scene);
        }
    });
    // Scenes to open files with.
    Effect::new(move |_| {
        let open = state.current_file_id_tracked();
        let _ = state.scenes.file_read().get();
        if let Some(file_id) = open {
            open_waiting(state, file_id);
        }
    });
}

/// The open scene is now `scene` in the annotation set. The settings on
/// screen stay: what differs from the scene shows as a change.
fn follow(state: AppState, scene: Option<Scene>) {
    let Some((file_id, old, settled)) =
        apply::with_session(|s| (s.file_id, s.scene.clone(), s.baseline.is_some()))
    else {
        return;
    };
    let Some(scene) = scene else {
        apply::end(state);
        return;
    };
    if scene == old {
        return;
    }
    if !settled {
        apply::start(state, &scene.id, How::Listed);
        return;
    }
    let Some(rec) = apply::recording(state, file_id) else {
        return;
    };
    let encoded = |s: &Scene| encode(&decode(&s.show, &s.hear, rec).0, rec);
    let new = encoded(&scene);
    let differs = new.changed_from(&encoded(&old));
    apply::with_session(|s| {
        if let Some(b) = &mut s.baseline {
            b.take(&new, &differs);
        }
        s.scene = scene;
    });
    look(state);
}

/// Where a file is with the scene it opens with.
#[derive(Clone, PartialEq)]
enum OpenWith {
    /// Its annotations are read: open this scene when the file is shown.
    Waiting(String),
    Done,
}

thread_local! {
    static OPEN_WITH: RefCell<HashMap<u64, OpenWith>> = RefCell::new(HashMap::new());
}

/// The saved annotations of file `file_id` have been read and are in the
/// store. The first time, the scene they name is opened, or waits until the
/// file is shown.
pub fn annotations_read(state: AppState, file_id: u64) {
    let scene = state.annotations.store().with_untracked(|store| {
        let set = store.get(file_id)?;
        let id = set.open_with.clone()?;
        set.scenes.get(&id).map(|_| id)
    });
    let first = OPEN_WITH.with_borrow_mut(|m| {
        if m.contains_key(&file_id) {
            return false;
        }
        m.insert(file_id, scene.map_or(OpenWith::Done, OpenWith::Waiting));
        true
    });
    if first {
        state.scenes.file_read().update(|n| *n = n.wrapping_add(1));
    }
}

/// Opens the scene that file `file_id`, which is shown now, waits with. Not
/// before the file has loaded and is read at its saved rate, and the view has
/// a size.
fn open_waiting(state: AppState, file_id: u64) {
    let waiting = OPEN_WITH.with_borrow(|m| match m.get(&file_id) {
        Some(OpenWith::Waiting(id)) => Some(id.clone()),
        _ => None,
    });
    let Some(id) = waiting else {
        return;
    };
    wasm_bindgen_futures::spawn_local(async move {
        // Up to a minute, for a large file.
        for _ in 0..600 {
            crate::web_util::sleep_ms(100).await;
            let still =
                OPEN_WITH.with_borrow(|m| m.get(&file_id) == Some(&OpenWith::Waiting(id.clone())));
            if !still || state.current_file_id() != Some(file_id) {
                return;
            }
            let loading = state.library.files().with_untracked(|files| {
                files
                    .iter()
                    .any(|f| f.id == file_id && f.loading_id.is_some())
            });
            let ready = !loading
                && !crate::te_correction::saved_rate_pending(file_id)
                && crate::view_zoom::time_view(state).is_some();
            if !ready {
                continue;
            }
            OPEN_WITH.with_borrow_mut(|m| m.insert(file_id, OpenWith::Done));
            // A scene the user opened meanwhile stays.
            if state.scenes.open().with_untracked(Option::is_none) {
                apply::open(state, &id);
            }
            return;
        }
    });
}
