//! What the mic is doing ([`Live`]) and the recordings that are being saved
//! ([`Save`]). The rest of the app reads them through the questions below
//! (methods on [`AppState`]) and changes them only through the functions here.

use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use reactive_stores::Store;
use std::cell::Cell;

/// What the mic is doing, and which entry in the file list shows it. Entries
/// are file ids (`LoadedFile::id`).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Live {
    #[default]
    Off,
    /// No sound comes in, and `entry` is the live entry: usually an empty
    /// live document that waits for Listen or Record. Also a listen entry for
    /// a moment while it is taken down, or an entry whose start failed. Do
    /// not read "empty" from it: check the entry.
    Armed { entry: u64 },
    /// A recording has stopped. Its entry stays the live entry until its save
    /// puts the saved sound in (`StoppedRecording::end_live`). No check tells
    /// this from `Armed`: the name only says why the entry is still live.
    Stopped { entry: u64 },
    /// Sound comes in and is heard, and is not recorded.
    Listening { entry: Option<u64> },
    /// Sound is recorded. `monitor`: it is also heard (Listen on during a
    /// recording).
    Recording {
        entry: Option<u64>,
        started_ms: f64,
        to_memory: bool,
        monitor: bool,
    },
}

impl Live {
    /// The live entry.
    pub fn entry(self) -> Option<u64> {
        match self {
            Live::Off => None,
            Live::Armed { entry } | Live::Stopped { entry } => Some(entry),
            Live::Listening { entry } | Live::Recording { entry, .. } => entry,
        }
    }

    /// Sound comes in: listening or recording.
    pub fn sound_in(self) -> bool {
        matches!(self, Live::Listening { .. } | Live::Recording { .. })
    }

    /// Live sound is heard.
    pub fn heard(self) -> bool {
        match self {
            Live::Listening { .. } => true,
            Live::Recording { monitor, .. } => monitor,
            _ => false,
        }
    }

    /// A recording is being made.
    pub fn recording(self) -> bool {
        matches!(self, Live::Recording { .. })
    }

    /// No sound comes in, and `entry` stays the live entry. `saving`: the
    /// entry belongs to a recording that has stopped.
    fn idle(entry: Option<u64>, saving: bool) -> Live {
        match entry {
            None => Live::Off,
            Some(entry) if saving => Live::Stopped { entry },
            Some(entry) => Live::Armed { entry },
        }
    }

    /// Live sound heard (`on`) or not. During a recording only the monitor
    /// changes. `saving` says whether an entry belongs to a stopped recording.
    fn with_heard(self, on: bool, saving: impl Fn(u64) -> bool) -> Live {
        match self {
            Live::Off | Live::Armed { .. } | Live::Stopped { .. } if on => Live::Listening {
                entry: self.entry(),
            },
            Live::Listening { entry } if !on => {
                Live::idle(entry, entry.is_some_and(|id| saving(id)))
            }
            Live::Recording {
                entry,
                started_ms,
                to_memory,
                ..
            } => Live::Recording {
                entry,
                started_ms,
                to_memory,
                monitor: on,
            },
            other => other,
        }
    }

    /// A recording starts in the live entry, and live sound is not heard.
    fn with_recording_on(self, started_ms: f64, to_memory: bool) -> Live {
        Live::Recording {
            entry: self.entry(),
            started_ms,
            to_memory,
            monitor: false,
        }
    }

    /// The recording stops. Its entry stays the live entry, and listening goes
    /// on when the monitor was on. Nothing changes when no recording is made.
    fn with_recording_off(self) -> Live {
        match self {
            Live::Recording {
                entry,
                monitor: true,
                ..
            } => Live::Listening { entry },
            Live::Recording { entry, .. } => Live::idle(entry, true),
            other => other,
        }
    }

    /// Another live entry, or none.
    fn with_entry(self, entry: Option<u64>) -> Live {
        match self {
            Live::Off | Live::Armed { .. } | Live::Stopped { .. } => {
                if entry == self.entry() {
                    self
                } else {
                    Live::idle(entry, false)
                }
            }
            Live::Listening { .. } => Live::Listening { entry },
            Live::Recording {
                started_ms,
                to_memory,
                monitor,
                ..
            } => Live::Recording {
                entry,
                started_ms,
                to_memory,
                monitor,
            },
        }
    }
}

/// A recording that has stopped, until its native stop has ended and its entry
/// has all of its sound. The record is removed when both `stopping` and
/// `to_file` are false.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// Unique per save (a counter), so a save can remove its own record.
    pub id: u32,
    /// The recording's entry (file id). None: it had no entry.
    pub entry: Option<u64>,
    /// The recording's length in seconds at the stop, shown while it is saved.
    pub length: Option<f64>,
    /// "To file" in the apps: the entry has only the last seconds of the sound
    /// until it gets the saved sound. Only with an entry.
    pub to_file: bool,
    /// The recording is being stopped and saved ([`AppState::saves_running`]).
    pub stopping: bool,
}

/// The tracked answers, made once with the app's state. Each one notifies only
/// when its answer changes.
#[derive(Clone, Copy)]
pub struct LiveMemos {
    sound_in: Memo<bool>,
    heard: Memo<bool>,
    recording: Memo<bool>,
    entry: Memo<Option<u64>>,
    index: Memo<Option<usize>>,
    saves_running: Memo<bool>,
    /// Entry and length of each save with `to_file`.
    being_saved: Memo<Vec<(u64, Option<f64>)>>,
}

impl LiveMemos {
    pub fn new(
        mic: Store<crate::state::MicState>,
        library: Store<crate::state::LibraryState>,
    ) -> Self {
        let entry = Memo::new(move |_| mic.live().get().entry());
        Self {
            sound_in: Memo::new(move |_| mic.live().get().sound_in()),
            heard: Memo::new(move |_| mic.live().get().heard()),
            recording: Memo::new(move |_| mic.live().get().recording()),
            entry,
            index: Memo::new(move |_| {
                let id = entry.get()?;
                library
                    .files()
                    .with(|files| files.iter().position(|f| f.id == id))
            }),
            saves_running: Memo::new(move |_| {
                mic.saves().with(|saves| saves.iter().any(|s| s.stopping))
            }),
            being_saved: Memo::new(move |_| {
                mic.saves().with(|saves| {
                    saves
                        .iter()
                        .filter(|s| s.to_file)
                        .filter_map(|s| Some((s.entry?, s.length)))
                        .collect()
                })
            }),
        }
    }
}

impl AppState {
    /// Sound comes in: listening or recording. Tracked.
    pub fn sound_in(&self) -> bool {
        self.live_memos.sound_in.get()
    }

    /// [`Self::sound_in`] without tracking.
    pub fn sound_in_untracked(&self) -> bool {
        self.mic.live().get_untracked().sound_in()
    }

    /// Live sound is heard: listening, also during a recording. Tracked.
    pub fn hearing_live(&self) -> bool {
        self.live_memos.heard.get()
    }

    /// [`Self::hearing_live`] without tracking.
    pub fn hearing_live_untracked(&self) -> bool {
        self.mic.live().get_untracked().heard()
    }

    /// [`Self::hearing_live_untracked`], or None once the app's state is gone.
    pub fn try_hearing_live_untracked(&self) -> Option<bool> {
        self.mic.live().try_get_untracked().map(Live::heard)
    }

    /// A recording is being made. Tracked.
    pub fn recording_now(&self) -> bool {
        self.live_memos.recording.get()
    }

    /// [`Self::recording_now`] without tracking.
    pub fn recording_now_untracked(&self) -> bool {
        self.mic.live().get_untracked().recording()
    }

    /// Id of the live entry: armed, listening, recording, or a stopped
    /// recording until its save ends. Tracked.
    pub fn live_entry(&self) -> Option<u64> {
        self.live_memos.entry.get()
    }

    /// [`Self::live_entry`] without tracking.
    pub fn live_entry_untracked(&self) -> Option<u64> {
        self.mic.live().get_untracked().entry()
    }

    /// Place of the live entry in the file list. Tracked. Do not call it inside
    /// an update of the file list.
    pub fn live_index(&self) -> Option<usize> {
        self.live_memos.index.get()
    }

    /// [`Self::live_index`] without tracking.
    pub fn live_index_untracked(&self) -> Option<usize> {
        self.file_idx_for_id(self.live_entry_untracked()?)
    }

    /// The main view shows the live waterfall: sound comes in and the
    /// waterfall exists. Untracked.
    pub fn live_view_shown(&self) -> bool {
        self.sound_in_untracked() && crate::canvas::live_waterfall::is_active()
    }

    /// When the recording being made started, in ms since the epoch. Untracked.
    pub fn recording_started_ms_untracked(&self) -> Option<f64> {
        match self.mic.live().get_untracked() {
            Live::Recording { started_ms, .. } => Some(started_ms),
            _ => None,
        }
    }

    /// The recording being made, or else the last one, is "To memory". Native
    /// mics only. Tracked.
    pub fn recording_to_memory(&self) -> bool {
        self.mic.last_to_memory().get()
    }

    /// [`Self::recording_to_memory`] without tracking.
    pub fn recording_to_memory_untracked(&self) -> bool {
        self.mic.last_to_memory().get_untracked()
    }

    /// A stopped recording is still being stopped and saved. Tracked.
    pub fn saves_running(&self) -> bool {
        self.live_memos.saves_running.get()
    }

    /// [`Self::saves_running`] without tracking.
    pub fn saves_running_untracked(&self) -> bool {
        self.mic
            .saves()
            .with_untracked(|saves| saves.iter().any(|s| s.stopping))
    }

    /// The entry `file_id` is of a "To file" recording that has stopped, and
    /// has only the last seconds of its sound until the save ends. Tracked.
    pub fn being_saved(&self, file_id: u64) -> bool {
        self.live_memos
            .being_saved
            .with(|saves| saves.iter().any(|&(entry, _)| entry == file_id))
    }

    /// The length at the stop of the recording that [`Self::being_saved`]
    /// finds, in seconds. Tracked.
    pub fn being_saved_length(&self, file_id: u64) -> Option<f64> {
        self.live_memos.being_saved.with(|saves| {
            saves
                .iter()
                .find(|&&(entry, _)| entry == file_id)
                .and_then(|&(_, length)| length)
        })
    }

    /// Some "To file" recording's entry has only the last seconds of its
    /// sound. Tracked.
    pub fn any_being_saved(&self) -> bool {
        self.live_memos.being_saved.with(|saves| !saves.is_empty())
    }

    /// [`Self::being_saved`] without tracking.
    pub fn being_saved_untracked(&self, file_id: u64) -> bool {
        self.mic
            .saves()
            .with_untracked(|saves| saves.iter().any(|s| s.to_file && s.entry == Some(file_id)))
    }
}

/// Writes `new`, unless it is what is there.
fn set(state: &AppState, new: Live) {
    if state.mic.live().get_untracked() != new {
        state.mic.live().set(new);
    }
}

/// Whether `entry` belongs to a stopped recording.
fn saving(state: &AppState) -> impl Fn(u64) -> bool {
    let state = *state;
    move |entry| {
        state
            .mic
            .saves()
            .with_untracked(|saves| saves.iter().any(|s| s.entry == Some(entry)))
    }
}

/// Live sound heard or not. During a recording this is the monitor.
pub(crate) fn set_hearing(state: &AppState, on: bool) {
    let live = state.mic.live().get_untracked();
    set(state, live.with_heard(on, saving(state)));
}

/// A recording starts in the live entry, at `started_ms`. Live sound is not
/// heard until Listen is pressed again.
pub(crate) fn recording_on(state: &AppState, started_ms: f64) {
    let to_memory = state.mic.last_to_memory().get_untracked();
    let live = state.mic.live().get_untracked();
    set(state, live.with_recording_on(started_ms, to_memory));
}

/// The recording, if one is made, stops. Its entry stays the live entry.
pub(crate) fn recording_off(state: &AppState) {
    let live = state.mic.live().get_untracked();
    set(state, live.with_recording_off());
}

/// Another live entry, or none.
pub(crate) fn set_entry(state: &AppState, entry: Option<u64>) {
    let live = state.mic.live().get_untracked();
    set(state, live.with_entry(entry));
}

/// The file `id` has left the file list: it is no longer the live entry.
pub(crate) fn forget_entry(state: &AppState, id: u64) {
    if state.live_entry_untracked() == Some(id) {
        set_entry(state, None);
    }
}

thread_local! {
    static NEXT_SAVE_ID: Cell<u32> = const { Cell::new(0) };
}

/// Changes the save `id`, and removes it when it has ended.
fn update_save(state: &AppState, id: u32, change: impl Fn(&mut Save)) {
    let changes = state.mic.saves().with_untracked(|saves| {
        saves.iter().find(|s| s.id == id).is_some_and(|s| {
            let mut changed = s.clone();
            change(&mut changed);
            changed != *s
        })
    });
    if changes {
        state.mic.saves().update(|saves| {
            if let Some(s) = saves.iter_mut().find(|s| s.id == id) {
                change(s);
            }
            saves.retain(|s| s.stopping || s.to_file);
        });
    }
}

/// Counts a stopped recording in [`AppState::saves_running`] until it is
/// dropped.
pub(crate) struct StopMark {
    state: AppState,
    id: u32,
}

impl Drop for StopMark {
    fn drop(&mut self) {
        update_save(&self.state, self.id, |s| s.stopping = false);
    }
}

/// Keeps the entry of a "To file" recording in [`AppState::being_saved`], from the
/// stop until its entry has the saved sound or the save has failed.
pub(crate) struct BeingSavedMark {
    state: AppState,
    id: u32,
}

impl Drop for BeingSavedMark {
    fn drop(&mut self) {
        update_save(&self.state, self.id, |s| s.to_file = false);
    }
}

/// Records the save of the recording that stops now, in the live entry.
/// `length`: of the recording, in seconds. A "To file" recording in the apps
/// gets a [`BeingSavedMark`] when it has an entry. The entry of a "To memory"
/// recording, or of one in the browser, has all its sound already.
pub(crate) fn start_save(
    state: &AppState,
    length: Option<f64>,
) -> (StopMark, Option<BeingSavedMark>) {
    let id = NEXT_SAVE_ID.with(|n| {
        let id = n.get();
        n.set(id.wrapping_add(1));
        id
    });
    let live = state.mic.live().get_untracked();
    let to_memory = matches!(
        live,
        Live::Recording {
            to_memory: true,
            ..
        }
    );
    let entry = live.entry();
    let to_file = state.is_tauri && !to_memory && entry.is_some();
    state.mic.saves().update(|saves| {
        saves.push(Save {
            id,
            entry,
            length,
            to_file,
            stopping: true,
        })
    });
    let state = *state;
    let being_saved = to_file.then_some(BeingSavedMark { state, id });
    (StopMark { state, id }, being_saved)
}

/// The entry `file_id` has the saved sound of its recording.
pub(crate) fn entry_has_sound(state: &AppState, file_id: u64) {
    let ids: Vec<u32> = state.mic.saves().with_untracked(|saves| {
        saves
            .iter()
            .filter(|s| s.to_file && s.entry == Some(file_id))
            .map(|s| s.id)
            .collect()
    });
    for id in ids {
        update_save(state, id, |s| s.to_file = false);
    }
}

#[cfg(test)]
mod tests {
    use super::Live;

    /// The values the mic's state had before `Live`: listening, recording and
    /// the live entry.
    fn fields(live: Live) -> (bool, bool, Option<u64>) {
        (live.heard(), live.recording(), live.entry())
    }

    fn all() -> Vec<Live> {
        let mut out = vec![Live::Off];
        for entry in [1, 2] {
            out.push(Live::Armed { entry });
            out.push(Live::Stopped { entry });
        }
        for entry in [None, Some(1), Some(2)] {
            out.push(Live::Listening { entry });
            for monitor in [false, true] {
                out.push(Live::Recording {
                    entry,
                    started_ms: 5.0,
                    to_memory: false,
                    monitor,
                });
            }
        }
        out
    }

    #[test]
    fn hearing_changes_only_listening() {
        for live in all() {
            for on in [false, true] {
                for saving in [false, true] {
                    let (_, recording, entry) = fields(live);
                    let new = live.with_heard(on, |_| saving);
                    assert_eq!(fields(new), (on, recording, entry), "{live:?} {on}");
                }
            }
        }
    }

    #[test]
    fn recording_on_turns_listening_off() {
        for live in all() {
            let (_, _, entry) = fields(live);
            let new = live.with_recording_on(7.0, true);
            assert_eq!(fields(new), (false, true, entry), "{live:?}");
        }
    }

    #[test]
    fn recording_off_changes_only_recording() {
        for live in all() {
            let (heard, _, entry) = fields(live);
            let new = live.with_recording_off();
            assert_eq!(fields(new), (heard, false, entry), "{live:?}");
            if !live.recording() {
                assert_eq!(new, live);
            }
        }
    }

    #[test]
    fn entry_changes_only_the_entry() {
        for live in all() {
            for entry in [None, Some(1), Some(3)] {
                let (heard, recording, _) = fields(live);
                let new = live.with_entry(entry);
                assert_eq!(fields(new), (heard, recording, entry), "{live:?}");
            }
        }
    }

    #[test]
    fn a_stopped_recording_keeps_its_entry() {
        let recording = Live::Recording {
            entry: Some(4),
            started_ms: 1.0,
            to_memory: false,
            monitor: false,
        };
        assert_eq!(recording.with_recording_off(), Live::Stopped { entry: 4 });
        let monitored = Live::Recording {
            entry: Some(4),
            started_ms: 1.0,
            to_memory: false,
            monitor: true,
        };
        assert_eq!(
            monitored.with_recording_off(),
            Live::Listening { entry: Some(4) }
        );
        assert_eq!(
            Live::Listening { entry: Some(4) }.with_heard(false, |_| true),
            Live::Stopped { entry: 4 }
        );
    }
}
