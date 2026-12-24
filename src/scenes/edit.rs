//! Changes to the scenes of the open file. Each is one step of Undo.

use super::apply::{self, How, Notice, OpenScene, Reopen};
use super::codec::{controls_of, decode, encode, lookup, put, VOICE_OVERLAY};
use super::keys::{Control, Field};
use super::{tidy_name, Scene};
use crate::annotations::{generate_uuid, now_iso8601, AnnotationSet};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use yaml_serde::{Mapping, Value};

/// The open file's scenes: id and name. Tracked.
pub fn listed(state: AppState) -> Vec<(String, String)> {
    let Some(file_id) = state.current_file_id_tracked() else {
        return Vec::new();
    };
    state.annotations.store().with(|store| {
        let scenes = store.get(file_id).map(|set| set.scenes.list());
        scenes
            .into_iter()
            .flatten()
            .map(|s| (s.id.clone(), s.shown_name()))
            .collect()
    })
}

/// Whether the open file has room for another scene. Tracked.
pub fn has_room(state: AppState) -> bool {
    state.current_file_id_tracked().is_some_and(|id| {
        state
            .annotations
            .store()
            .with(|store| store.get(id).is_none_or(|set| set.scenes.has_room()))
    })
}

/// Whether the file opens with the scene `id`. Tracked.
pub fn opens_file(state: AppState, id: &str) -> bool {
    state.current_file_id_tracked().is_some_and(|file| {
        state.annotations.store().with(|store| {
            store
                .get(file)
                .is_some_and(|set| set.open_with.as_deref() == Some(id))
        })
    })
}

/// Changes the annotation set of file `file_id` with `f`, as one step of
/// Undo, and saves it. The open scene's copy in the session follows.
fn change(state: AppState, file_id: u64, f: impl FnOnce(&mut AnnotationSet)) {
    let Some(new_set) = crate::kept::new_set(state, file_id) else {
        return;
    };
    state.snapshot_annotations();
    let mut scene = None;
    let open = open_id(state);
    state.annotations.store().update(|store| {
        let set = store.entry_or_insert_with(file_id, || new_set);
        f(set);
        set.set_scenes_version();
        scene = open.and_then(|id| set.scenes.get(&id).cloned());
    });
    if let Some(scene) = scene {
        apply::with_session(|s| s.scene = scene);
    }
    state.annotations.dirty().set(true);
}

fn open_id(state: AppState) -> Option<String> {
    state
        .scenes
        .open()
        .with_untracked(|o| o.as_ref().map(|o| o.id.clone()))
}

fn open_scene(state: AppState) -> Option<OpenScene> {
    state.scenes.open().get_untracked()
}

/// Saves what is on screen as a new scene, opens it and lets the user type
/// its name.
pub fn save_new(state: AppState) {
    let Some(file_id) = state.current_file_id() else {
        return;
    };
    if !untrack(|| apply::available(state) && has_room(state)) {
        return;
    }
    let Some(rec) = apply::recording(state, file_id) else {
        return;
    };
    let (mut show, mut hear) = (Mapping::new(), Mapping::new());
    let now = apply::settings_now(state);
    put(&mut show, &mut hear, &now, rec, |_| true);
    let mut scene = Scene {
        // The first part of a UUID: 32 bits, enough for one file's scenes.
        id: generate_uuid().chars().take(8).collect(),
        name: String::new(),
        modified_at: Some(now_iso8601()),
        show,
        hear,
        range: Value::Null,
        unknown: Default::default(),
    };
    scene.set_position(apply::time_now(state), apply::range_now(state));
    let id = scene.id.clone();
    change(state, file_id, |set| {
        scene.name = set.scenes.next_name();
        set.scenes.add(scene, None);
    });
    state.panels.layer_panel_open().set(None);
    apply::start(state, &id, How::JustSaved);
    state.scenes.naming().set(true);
}

/// The settings that differ from the open scene's: their keys. A box that the
/// scene has and that was held off when it opened (`apply::settings_of`) is
/// not a change when the user turns it on.
fn changed_fields(state: AppState) -> Option<Vec<&'static Field>> {
    let (file_id, baseline) = apply::with_session(|s| (s.file_id, s.baseline.clone()))?;
    let rec = apply::recording(state, file_id)?;
    let now = encode(&apply::settings_now(state), rec);
    let mut changed = now.changed_from(&baseline?);
    if !changed.is_empty() {
        let scene = apply::with_session(|s| decode(&s.scene.show, &s.scene.hear, rec).0)?;
        let not_as_saved = now.changed_from(&encode(&scene, rec));
        let unsaid =
            apply::with_session(|s| lookup(&s.scene.show, &s.scene.hear, VOICE_OVERLAY).is_none())?;
        changed.retain(|f| {
            (unsaid && f.path == VOICE_OVERLAY) || not_as_saved.iter().any(|n| n.path == f.path)
        });
    }
    Some(changed)
}

/// The bar controls with a changed setting, and the number of changes. `None`
/// with no scene open, or before it has settled.
pub(super) fn changes(state: AppState) -> Option<(Vec<Control>, usize)> {
    Some(controls_of(&changed_fields(state)?))
}

/// The open scene with the changes on screen written into it.
pub(super) fn with_changes(state: AppState) -> Option<Scene> {
    let changed = changed_fields(state)?;
    let (file_id, mut scene) = apply::with_session(|s| (s.file_id, s.scene.clone()))?;
    let rec = apply::recording(state, file_id)?;
    let now = apply::settings_now(state);
    put(&mut scene.show, &mut scene.hear, &now, rec, |f| {
        changed.iter().any(|c| c.path == f.path)
    });
    scene.modified_at = Some(now_iso8601());
    Some(scene)
}

/// Save changes: the changed settings go into the scene. Its position and
/// everything else in it stay.
pub fn save_change(state: AppState) {
    let (Some(open), Some(scene)) = (open_scene(state), with_changes(state)) else {
        return;
    };
    let Some(rec) = apply::recording(state, open.file_id) else {
        return;
    };
    change(state, open.file_id, |set| {
        if let Some(s) = set.scenes.get_mut(&open.id) {
            *s = scene;
        }
    });
    let now = encode(&apply::settings_now(state), rec);
    apply::with_session(|s| s.baseline = Some(now));
    state.scenes.changed().set(Vec::new());
    state.scenes.change_count().set(0);
}

/// Gives the open scene the name typed. An empty name keeps the old one.
pub fn rename(state: AppState, name: &str) {
    let Some(open) = open_scene(state) else {
        return;
    };
    let name = tidy_name(name);
    let old = apply::with_session(|s| s.scene.name.clone());
    if name.is_empty() || old.as_ref() == Some(&name) {
        return;
    }
    change(state, open.file_id, |set| {
        if let Some(s) = set.scenes.get_mut(&open.id) {
            s.name = name;
            s.modified_at = Some(now_iso8601());
        }
    });
}

/// "Save this position in the scene": the time shown and the selection.
pub fn save_position(state: AppState) {
    let Some(open) = open_scene(state) else {
        return;
    };
    let (time, range) = (apply::time_now(state), apply::range_now(state));
    change(state, open.file_id, |set| {
        if let Some(s) = set.scenes.get_mut(&open.id) {
            s.set_position(time, range);
            s.modified_at = Some(now_iso8601());
        }
    });
    state.scenes.moved().set(false);
}

/// "Open the file with this scene": on, or off again.
pub fn toggle_opens_file(state: AppState) {
    let Some(open) = open_scene(state) else {
        return;
    };
    change(state, open.file_id, |set| {
        let on = set.open_with.as_deref() == Some(open.id.as_str());
        set.open_with = (!on).then_some(open.id);
    });
}

/// Deletes the open scene and closes it.
pub fn delete(state: AppState) {
    let Some(open) = open_scene(state) else {
        return;
    };
    let with_changes = apply::unsaved(state).and_then(|(r, _)| r.with_changes);
    let mut removed = None;
    change(state, open.file_id, |set| {
        let opens_file = set.open_with.as_deref() == Some(open.id.as_str());
        if opens_file {
            set.open_with = None;
        }
        removed = set
            .scenes
            .remove(&open.id)
            .map(|(at, scene)| (at, opens_file, scene));
    });
    apply::end(state);
    if let Some((at, opens_file, scene)) = removed {
        let reopen = Reopen {
            file_id: open.file_id,
            scene,
            with_changes,
            deleted_from: Some((at, opens_file)),
        };
        apply::notify(state, Notice::Deleted, reopen);
    }
}

/// Undo of a deletion: the scene is in the list again, at its old place.
/// Nothing when Ctrl+Z has done it already.
pub(super) fn put_back_deleted(
    state: AppState,
    file_id: u64,
    scene: Scene,
    at: usize,
    opens_file: bool,
) {
    let there = state.annotations.store().with_untracked(|store| {
        store
            .get(file_id)
            .is_some_and(|set| set.scenes.get(&scene.id).is_some())
    });
    if there {
        return;
    }
    change(state, file_id, |set| {
        if opens_file && set.open_with.is_none() {
            set.open_with = Some(scene.id.clone());
        }
        set.scenes.add(scene, Some(at));
    });
}
