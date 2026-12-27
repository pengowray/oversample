//! Opening and closing a scene.
//!
//! Opening writes the scene's settings into the app, after taking a snapshot
//! of the user's own ([`Session::own`]). Closing writes the snapshot back.
//! Both write, let the app's Effects run, and then check, because Effects
//! change some settings in answer to others.
//!
//! A scene belongs to the file it is in. [`leave_if_file_left`] runs at the
//! start of the Effects that save a file's settings when the open file
//! changes, so that they save the user's own settings and not the scene's.

use super::codec::{self, decode, encode, Encoded, Recording};
use super::keys::{Control, POSITION};
use super::{stored, Scene};
use crate::annotations::AnnotationId;
use crate::focus_stack::{BeforePeak, FocusLayer, FocusRange, HfrChoices};
use crate::setting_table::{self as settings_table, entry, snapshot, table, Role, Snapshot, Value};
use crate::state::store_fields::*;
use crate::state::{AppState, Selection};
use crate::te_correction::RateChange;
use crate::viewport;
use leptos::prelude::*;
use reactive_stores::Store;
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::sync::OnceLock;

/// The scene that is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenScene {
    pub file_id: u64,
    pub id: String,
}

/// What the scene bar and the notice show.
#[derive(Clone, Debug, Default, Store)]
pub struct SceneState {
    pub open: Option<OpenScene>,
    /// Controls with a setting that differs from the open scene's.
    pub changed: Vec<Control>,
    /// Those controls, and the changed settings that no bar control has.
    pub change_count: usize,
    /// The time shown or the selection differs from the scene's.
    pub moved: bool,
    /// The scene's name is being typed.
    pub naming: bool,
    pub notice: Option<Notice>,
    /// Goes up when a file's saved annotations have been read.
    pub file_read: u32,
}

/// The message after a scene closes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    /// With changes that were not saved: "Gain change" or "3 changes".
    Closed {
        changes: String,
    },
    Deleted,
}

/// A scene with its unsaved changes written into it.
#[derive(Clone)]
pub(super) struct WithChanges {
    pub scene: Scene,
    /// The [`MODEL_BOXES`] that were on when it closed.
    pub boxes_on: Vec<&'static str>,
}

/// What the notice's button needs.
#[derive(Clone)]
pub(super) struct Reopen {
    pub file_id: u64,
    pub scene: Scene,
    pub with_changes: Option<WithChanges>,
    /// Its place in the list, and whether the file opened with it.
    pub deleted_from: Option<(usize, bool)>,
}

pub(super) struct Session {
    pub file_id: u64,
    /// The scene as it is in the annotation set.
    pub scene: Scene,
    /// The user's own settings and position.
    own: Snapshot,
    own_layers: Vec<FocusLayer>,
    own_selected: Vec<AnnotationId>,
    /// The HFR band from before one was set around a peak.
    own_before_peak: Option<BeforePeak>,
    /// Whether the app chose the user's mode and PASS. A scene has its own,
    /// which the app must not change for a band or take for its own choice.
    own_choices: HfrChoices,
    /// The scene's settings as the app shows them. `None` until the Effects
    /// have run.
    pub baseline: Option<Encoded>,
    /// The scene is closed, and the user's settings are being checked.
    closing: bool,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    pub(super) static REOPEN: RefCell<Option<Reopen>> = const { RefCell::new(None) };
    /// Goes up when a scene opens, closes or is put back, so that work that
    /// waits for the Effects stops when newer work has begun.
    static EPOCH: Cell<u32> = const { Cell::new(0) };
}

/// Rounds of write, wait and check before a setting that keeps changing is
/// left as it is.
const ROUNDS: usize = 5;

pub(super) fn with_session<T>(f: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSION.with_borrow_mut(|s| s.as_mut().filter(|s| !s.closing).map(f))
}

pub(super) fn new_epoch() -> u32 {
    EPOCH.set(EPOCH.get().wrapping_add(1));
    EPOCH.get()
}

pub(super) fn is_current(epoch: u32) -> bool {
    EPOCH.get() == epoch
}

/// Lets the Effects that react to the last writes run. False when newer work
/// has begun meanwhile.
async fn settle(epoch: u32) -> bool {
    crate::web_util::sleep_ms(30).await;
    is_current(epoch)
}

/// The entries that opening a scene can change.
pub(super) fn touched(key: &str) -> bool {
    static KEYS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    KEYS.get_or_init(|| {
        let defaults = super::defaults::format_defaults();
        let companions = table().iter().filter(|e| e.role == Role::Companion);
        defaults
            .iter()
            .map(|(k, _)| k)
            .chain(companions.map(|e| e.key))
            .chain(POSITION.iter().map(|(k, _)| *k))
            .collect()
    })
    .contains(key)
}

fn is_position(key: &str) -> bool {
    POSITION.iter().any(|(k, _)| *k == key)
}

/// Whether scenes can be saved and opened now: one whole recording is open,
/// and the mic is off. Tracked.
pub fn available(state: AppState) -> bool {
    crate::off::one_recording(state).is_none()
        && !state.sound_in()
        && !crate::off::sound_is_partial(state)
}

pub(super) fn recording(state: AppState, file_id: u64) -> Option<Recording> {
    let idx = state.file_idx_for_id(file_id)?;
    state.library.files().with_untracked(|files| {
        files.get(idx).map(|f| Recording {
            nyquist: f64::from(f.audio.sample_rate) / 2.0,
            duration: f.audio.duration_secs,
        })
    })
}

/// The settings now that a scene holds. The HFR band is the one in force:
/// when a selected annotation or the Bat book has set one, that is what the
/// scene has to show.
pub(super) fn settings_now(state: AppState) -> Snapshot {
    let mut now = snapshot(state, |e| touched(e.key) && !is_position(e.key));
    let band = state
        .viewmode
        .focus_stack()
        .with_untracked(|f| f.effective_range_ignoring_hfr());
    now.insert("hear.hfr_band_hz", Value::new(band));
    now
}

/// The boxes that start a BirdNET model when they are turned on: Latent space,
/// Line drawing and Garden.
const MODEL_BOXES: [&str; 3] = ["view.pip.map", "view.pip.drawing", "view.pip.garden"];

/// The [`MODEL_BOXES`] that are on now.
fn boxes_on(state: AppState) -> Vec<&'static str> {
    let on = |key: &str| entry(key).is_some_and(|e| e.get(state) == Value::new(true));
    untrack(|| MODEL_BOXES.into_iter().filter(|key| on(key)).collect())
}

/// The settings of `scene`, for the app to take. A scene can come with a file
/// from someone else and must not start a model, so each of the
/// [`MODEL_BOXES`] shows only when it is on already, is in `boxes_on`, or was
/// on before the scene opened.
fn settings_of(
    scene: &Scene,
    rec: Recording,
    boxes_on: &[&'static str],
) -> (Snapshot, Vec<String>) {
    let (mut snap, problems) = decode(&scene.show, &scene.hear, rec);
    for key in MODEL_BOXES {
        let own =
            SESSION.with_borrow(|s| s.as_ref().is_some_and(|s| codec::read::<bool>(&s.own, key)));
        if !own && !boxes_on.contains(&key) {
            snap.insert(key, Value::new(false));
        }
    }
    if codec::lookup(&scene.show, &scene.hear, codec::VOICE_OVERLAY).is_none() {
        let own = SESSION.with_borrow(|s| {
            s.as_ref()
                .is_some_and(|s| codec::read::<bool>(&s.own, "overlays.voice"))
        });
        snap.insert("overlays.voice", Value::new(own));
    }
    (snap, problems)
}

/// The seconds in view.
pub(super) fn time_now(state: AppState) -> Option<(f64, f64)> {
    let v = crate::view_zoom::time_view(state)?;
    Some((v.scroll, v.scroll + v.visible()))
}

pub(super) fn range_now(state: AppState) -> Option<(f64, f64)> {
    state
        .interaction
        .selection()
        .with_untracked(|s| s.as_ref().map(|s| (s.time_start, s.time_end)))
}

/// Adds the scene's position to `snap`: zoom and scroll for the canvas as
/// wide as it is now. A scene that states no time shows the whole recording.
fn put_position(state: AppState, scene: &Scene, rec: Recording, snap: &mut Snapshot) {
    let length = rec.duration.max(0.0);
    if let Some(v) = crate::view_zoom::time_view(state) {
        let (start, end) = scene.time_secs().unwrap_or((0.0, length));
        let zoom = viewport::fit_zoom(v.canvas_w, v.time_res, end - start);
        snap.insert("view.zoom", Value::new(zoom));
        let start = start.clamp(
            -viewport::visible_time(v.canvas_w, zoom, v.time_res),
            length,
        );
        snap.insert("view.scroll_secs", Value::new(start));
    }
    let selection = scene.range_secs().and_then(|(a, b)| {
        let (time_start, time_end) = (a.clamp(0.0, length), b.clamp(0.0, length));
        (time_end > time_start).then_some(Selection {
            time_start,
            time_end,
            freq_low: None,
            freq_high: None,
        })
    });
    snap.insert("play.selection", Value::new(selection));
}

/// Writes `snap`, and writes again what the Effects changed. False when newer
/// work has begun.
async fn write_settings(state: AppState, snap: &Snapshot, epoch: u32) -> bool {
    for _ in 0..ROUNDS {
        for e in untrack(|| settings_table::apply(state, snap)).errors {
            log::warn!("Scene: {e}");
        }
        // Turning HFR on marked its start mode as the app's.
        set_app_choices(state, HfrChoices::default());
        if !settle(epoch).await {
            return false;
        }
        let now = snapshot(state, |e| snap.get(e.key).is_some());
        if settings_table::differences(state, snap, &now).is_empty() {
            break;
        }
    }
    true
}

/// How a scene is opened.
#[derive(Clone)]
pub(super) enum How {
    /// From the list.
    Listed,
    /// With changes that were not saved.
    Changed(WithChanges),
    /// Just saved from what is on screen: playback goes on and the view stays.
    JustSaved,
}

/// Opens the scene `id` of the open file. Does nothing when it is open.
pub fn open(state: AppState, id: &str) {
    let is_open = state
        .scenes
        .open()
        .with_untracked(|o| o.as_ref().is_some_and(|o| o.id == id));
    if !is_open {
        start(state, id, How::Listed);
    }
}

pub(super) fn start(state: AppState, id: &str, how: How) {
    let Some(file_id) = state.current_file_id() else {
        return;
    };
    let scene = state.annotations.store().with_untracked(|store| {
        let set = store.get(file_id)?;
        set.scenes.get(id).cloned()
    });
    let (Some(scene), Some(rec)) = (scene, recording(state, file_id)) else {
        return;
    };
    if !untrack(|| available(state)) {
        return;
    }
    let just_saved = matches!(how, How::JustSaved);
    if !just_saved {
        crate::audio::playback::stop(&state);
        state.panels.layer_panel_open().set(None);
    }
    let epoch = new_epoch();
    hold_own(state, file_id, &scene);
    stored::hold(true);
    clear_notice(state);
    reset_changes(state);
    state.scenes.open().set(Some(OpenScene {
        file_id,
        id: scene.id.clone(),
    }));

    if !just_saved {
        // The layers first: taking a selected annotation's band off by
        // itself can turn HFR off.
        set_layers(state, Vec::new());
        state.annotations.selected_ids().set(Vec::new());
    }
    let mut on = boxes_on(state);
    if let How::Changed(changed) = &how {
        on.extend(&changed.boxes_on);
    }
    let (mut snap, problems) = settings_of(&scene, rec, &on);
    for p in problems {
        log::warn!("Scene \"{}\": {p}", scene.shown_name());
    }
    if !just_saved {
        put_position(state, &scene, rec, &mut snap);
    }
    wasm_bindgen_futures::spawn_local(async move {
        if !write_settings(state, &snap, epoch).await {
            return;
        }
        set_baseline(state, rec);
        if let How::Changed(changed) = how {
            let (snap, _) = settings_of(&changed.scene, rec, &on);
            if !write_settings(state, &snap, epoch).await {
                return;
            }
        }
        super::watch::run(state, epoch).await;
    });
}

/// Takes the snapshot of the user's own settings, or keeps the one there is
/// when another scene is open.
fn hold_own(state: AppState, file_id: u64, scene: &Scene) {
    SESSION.with_borrow_mut(|session| match session {
        Some(s) => {
            s.scene = scene.clone();
            s.baseline = None;
            s.closing = false;
        }
        None => {
            *session = Some(Session {
                file_id,
                scene: scene.clone(),
                own: untrack(|| snapshot(state, |e| touched(e.key))),
                own_layers: state
                    .viewmode
                    .focus_stack()
                    .with_untracked(|f| f.focus_selections().1),
                own_selected: state.annotations.selected_ids().get_untracked(),
                own_before_peak: state
                    .viewmode
                    .focus_stack()
                    .with_untracked(|f| f.before_peak().cloned()),
                own_choices: state.viewmode.focus_stack().with_untracked(|f| f.choices()),
                baseline: None,
                closing: false,
            });
        }
    });
    set_app_choices(state, HfrChoices::default());
}

/// Marks the mode and PASS in force as the app's where `from` has them so. The
/// user's own are table entries.
fn set_app_choices(state: AppState, from: HfrChoices) {
    state.viewmode.focus_stack().update(|f| {
        f.set_app_mode(from.app_mode);
        f.set_app_pass(from.app_pass);
    });
}

fn set_baseline(state: AppState, rec: Recording) {
    let now = encode(&settings_now(state), rec);
    with_session(|s| s.baseline = Some(now));
}

/// Puts `layers` (a selected annotation's band, the Bat book's) over the
/// user's HFR band.
fn set_layers(state: AppState, layers: Vec<FocusLayer>) {
    let same = state
        .viewmode
        .focus_stack()
        .with_untracked(|f| f.focus_selections().1.len() == layers.len() && layers.is_empty());
    if same {
        return;
    }
    state.viewmode.focus_stack().update(|f| {
        let (user, _): (FocusRange, _) = f.focus_selections();
        f.set_focus_selections(user, layers);
    });
    untrack(|| state.sync_focus_outputs());
}

pub(super) fn reset_changes(state: AppState) {
    state.scenes.changed().set(Vec::new());
    state.scenes.change_count().set(0);
    state.scenes.moved().set(false);
    state.scenes.naming().set(false);
}

pub fn clear_notice(state: AppState) {
    REOPEN.set(None);
    if state.scenes.notice().with_untracked(Option::is_some) {
        state.scenes.notice().set(None);
    }
}

/// Undo in the bar: the scene's own values again. The position stays.
pub fn put_back(state: AppState) {
    let Some((file_id, scene)) = with_session(|s| (s.file_id, s.scene.clone())) else {
        return;
    };
    let Some(rec) = recording(state, file_id) else {
        return;
    };
    let epoch = new_epoch();
    let (snap, _) = settings_of(&scene, rec, &boxes_on(state));
    wasm_bindgen_futures::spawn_local(async move {
        if write_settings(state, &snap, epoch).await {
            set_baseline(state, rec);
            super::watch::run(state, epoch).await;
        }
    });
}

/// Closes the scene and puts the user's own settings back. A notice names
/// the changes that were not saved.
pub fn close(state: AppState) {
    let reopen = unsaved(state);
    end(state);
    if let Some((reopen, changes)) = reopen {
        notify(state, Notice::Closed { changes }, reopen);
    }
}

/// The open scene with its unsaved changes, and their text: "Gain change", or
/// "3 changes". `None` with no changes.
pub(super) fn unsaved(state: AppState) -> Option<(Reopen, String)> {
    let (controls, count) = super::edit::changes(state)?;
    if count == 0 {
        return None;
    }
    let (file_id, scene) = with_session(|s| (s.file_id, s.scene.clone()))?;
    let with_changes = super::edit::with_changes(state)?;
    let text = match (&controls[..], count) {
        ([one], 1) => format!("{} change", one.name()),
        (_, 1) => "1 change".to_string(),
        _ => format!("{count} changes"),
    };
    Some((
        Reopen {
            file_id,
            scene,
            with_changes: Some(WithChanges {
                scene: with_changes,
                boxes_on: boxes_on(state),
            }),
            deleted_from: None,
        },
        text,
    ))
}

pub(super) fn notify(state: AppState, notice: Notice, reopen: Reopen) {
    REOPEN.set(Some(reopen));
    state.scenes.notice().set(Some(notice));
}

/// Closes the scene without a notice.
pub(super) fn end(state: AppState) {
    let Some(own) = with_session(|s| {
        s.closing = true;
        s.own.clone()
    }) else {
        return;
    };
    crate::audio::playback::stop(&state);
    state.panels.layer_panel_open().set(None);
    let epoch = new_epoch();
    // Before `open` is cleared: the Effect that saves the frequency range to
    // the file waits for that.
    untrack(|| put_own_back(state, &own));
    state.scenes.open().set(None);
    reset_changes(state);
    wasm_bindgen_futures::spawn_local(async move {
        for round in 0..ROUNDS {
            if !settle(epoch).await {
                return;
            }
            let now = snapshot(state, |e| own.get(e.key).is_some());
            let left: Vec<&str> = own
                .iter()
                .filter(|(k, v)| now.get(k) != Some(v))
                .map(|(k, _)| k)
                .collect();
            if left.is_empty() {
                break;
            }
            if round + 1 == ROUNDS {
                log::warn!("After closing a scene, not as before: {}", left.join(", "));
            } else {
                untrack(|| put_own_back(state, &own));
            }
        }
        SESSION.set(None);
        stored::hold(false);
    });
}

/// Writes the user's settings, also the values whose Auto is on, so that
/// turning an Auto off later shows the number it had.
fn put_own_back(state: AppState, own: &Snapshot) {
    let (layers, selected, before_peak, choices) = SESSION.with_borrow(|s| {
        s.as_ref()
            .map(|s| {
                (
                    s.own_layers.clone(),
                    s.own_selected.clone(),
                    s.own_before_peak.clone(),
                    s.own_choices,
                )
            })
            .unwrap_or_default()
    });
    for e in settings_table::apply(state, own).errors {
        log::warn!("Scene: {e}");
    }
    for key in settings_table::apply_order().iter().map(|e| e.key) {
        let (Some(e), Some(v)) = (entry(key), own.get(key)) else {
            continue;
        };
        if e.is_governed_now(state) && e.get(state) != *v {
            if let Err(err) = e.set(state, v) {
                log::warn!("Scene: {err}");
            }
        }
    }
    if state.annotations.selected_ids().get_untracked() != selected {
        state.annotations.selected_ids().set(selected);
    }
    set_app_choices(state, HfrChoices::default());
    set_layers(state, layers);
    // Writing the band takes it away.
    if before_peak.is_some() {
        state
            .viewmode
            .focus_stack()
            .update(|f| f.set_before_peak(before_peak));
    }
    set_app_choices(state, choices);
}

/// "Close scene and keep these settings": the settings on screen become the
/// user's own, also the ones kept between sessions.
pub fn keep(state: AppState) {
    let Some(own) = with_session(|s| s.own.clone()) else {
        return;
    };
    new_epoch();
    SESSION.set(None);
    stored::hold(false);
    stored::write_changed(state, &own);
    state.panels.layer_panel_open().set(None);
    state.scenes.open().set(None);
    reset_changes(state);
}

/// Closes the scene at once, for a change that goes on right after: another
/// file, a timeline, the mic, or another reading rate. Nothing waits for the
/// Effects.
pub fn leave_now(state: AppState) {
    untrack(|| {
        // A scene that is closing already has had its notice.
        let reopen = unsaved(state);
        let Some(own) = SESSION.with_borrow(|s| s.as_ref().map(|s| s.own.clone())) else {
            return;
        };
        new_epoch();
        // First, because stopping scrolls back to where Play was pressed.
        if state.playback.is_playing().get_untracked() {
            crate::audio::playback::stop(&state);
        }
        put_own_back(state, &own);
        SESSION.set(None);
        stored::hold(false);
        state.scenes.open().set(None);
        reset_changes(state);
        if let Some((reopen, changes)) = reopen {
            notify(state, Notice::Closed { changes }, reopen);
        }
    })
}

/// [`leave_now`] when the open file is no longer the scene's. Every Effect
/// that saves a file's settings when the open file changes calls this first.
pub fn leave_if_file_left(state: AppState) {
    let file_id = SESSION.with_borrow(|s| s.as_ref().map(|s| s.file_id));
    if file_id.is_some() && file_id != state.current_file_id() {
        leave_now(state);
        // A closed file's scene can't be reopened.
        if file_id.and_then(|id| state.file_idx_for_id(id)).is_none() {
            clear_notice(state);
        }
    }
}

/// File `file_id` has left the file list, so its scene can't be reopened.
pub fn file_closed(state: AppState, file_id: u64) {
    if REOPEN.with_borrow(|r| r.as_ref().is_some_and(|r| r.file_id == file_id)) {
        clear_notice(state);
    }
}

/// The open recording is read at another rate now, so a scene that can be
/// reopened is converted too.
pub fn rate_changed(file_id: u64, rc: RateChange) {
    REOPEN.with_borrow_mut(|r| {
        if let Some(r) = r.as_mut().filter(|r| r.file_id == file_id) {
            r.scene.convert(rc);
            if let Some(changed) = &mut r.with_changes {
                changed.scene.convert(rc);
            }
        }
    });
}

/// Reopen scene, or Undo after a deletion.
pub fn reopen(state: AppState) {
    let Some(r) = REOPEN.take() else {
        return;
    };
    state.scenes.notice().set(None);
    wasm_bindgen_futures::spawn_local(async move {
        if state.current_file_id() != Some(r.file_id) {
            let Some(idx) = state.file_idx_for_id(r.file_id) else {
                return;
            };
            if state.timeline.active().with_untracked(Option::is_some) {
                crate::timeline::close(&state);
            }
            state.library.current_index().set(Some(idx));
            // The Effects bring back the file's own settings first.
            crate::web_util::sleep_ms(50).await;
        }
        if let Some((at, opens_file)) = r.deleted_from {
            super::edit::put_back_deleted(state, r.file_id, r.scene.clone(), at, opens_file);
        }
        let how = match r.with_changes {
            Some(changed) => How::Changed(changed),
            None => How::Listed,
        };
        start(state, &r.scene.id, how);
    });
}

/// Whether the notice's button can work now: not while the mic is on, and
/// not when the scene's file is closed. Tracked.
pub fn can_reopen(state: AppState) -> bool {
    let file = REOPEN.with_borrow(|r| r.as_ref().map(|r| r.file_id));
    let loaded = state
        .library
        .files()
        .with(|files| files.iter().any(|f| Some(f.id) == file));
    loaded && !state.sound_in()
}
