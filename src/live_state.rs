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
    /// live document that waits for Monitor or Record. Also a listen entry for
    /// a moment while it is taken down, or an entry whose start failed. Do
    /// not read "empty" from it: check the entry.
    Armed { entry: u64 },
    /// A recording has stopped. Its entry stays the live entry until its save
    /// puts the saved sound in (`StoppedRecording::end_live`). No check tells
    /// this from `Armed`: the name only says why the entry is still live.
    Stopped { entry: u64 },
    /// Sound comes in and is heard, and is not recorded.
    Listening { entry: Option<u64> },
    /// Sound is recorded. `origin`: where the recording's first sample is in the live
    /// view's time.
    Recording {
        entry: Option<u64>,
        started_ms: f64,
        to_memory: bool,
        monitor: Monitor,
        origin: Origin,
    },
}

/// Monitor during a recording.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Monitor {
    Off,
    /// It was on when the recording began. Live sound is not heard, so that the mic does
    /// not record it from the speakers, and Monitor starts again after the recording.
    AfterStop,
    /// Live sound is heard too, because the user pressed Monitor during the recording.
    On,
}

/// Where a recording's first sample is in the live view's time (seconds since
/// the first sample in the live buffer after it was last cleared).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Origin {
    /// At this many seconds. Below 0 when the recording began before the live
    /// view's first sample.
    Secs(f64),
    /// The native mic gave the place of the recording's first frame among the
    /// frames the page reads from it (`first`). The place of the live view's
    /// first frame may not be known yet when the recording starts, so seconds
    /// are worked out at the stop. `preroll`: frames of pre-roll asked for.
    /// `estimate`: seconds, from the page's buffer at the start, used when the
    /// place given is not believable.
    NativeFrame {
        first: u64,
        rate: u32,
        preroll: u64,
        estimate: f64,
    },
}

/// Seconds before the live view's first frame that a native recording can
/// start, besides its pre-roll: frames pulled while the recording started and
/// not kept, with a wide margin.
const NATIVE_EARLY_SECS: f64 = 2.0;

impl Origin {
    /// In seconds. `buffer_start`: the place of the live view's first frame
    /// among the native mic's frames (`mic_backend::native_buffer_start`).
    /// `None` when that is not known: no frame has reached the live view.
    /// `live_end`: the end of the live buffer, in the live view's seconds. A
    /// native place that puts the start before the pre-roll and the margin, or
    /// after the buffer's end, means the page and the native side counted
    /// different frames: the estimate is used.
    pub fn secs(self, buffer_start: Option<u64>, live_end: f64) -> Option<f64> {
        match self {
            Origin::Secs(secs) => Some(secs),
            Origin::NativeFrame {
                first,
                rate,
                preroll,
                estimate,
            } => {
                let start = buffer_start?;
                if rate == 0 {
                    return None;
                }
                let rate = f64::from(rate);
                let secs = (first as f64 - start as f64) / rate;
                let earliest = -(preroll as f64 / rate + NATIVE_EARLY_SECS);
                Some(if (earliest..=live_end).contains(&secs) {
                    secs
                } else {
                    estimate
                })
            }
        }
    }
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
            Live::Recording { monitor, .. } => monitor == Monitor::On,
            _ => false,
        }
    }

    /// Sound comes in and goes to the file `open`, the one open in the views,
    /// or no file is open.
    fn is_open(self, open: Option<u64>) -> bool {
        self.sound_in() && (open.is_none() || open == self.entry())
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
                origin,
                ..
            } => Live::Recording {
                entry,
                started_ms,
                to_memory,
                monitor: if on { Monitor::On } else { Monitor::Off },
                origin,
            },
            other => other,
        }
    }

    /// A recording starts in the live entry, and live sound is not heard.
    fn with_recording_on(self, started_ms: f64, to_memory: bool, origin: Origin) -> Live {
        Live::Recording {
            entry: self.entry(),
            started_ms,
            to_memory,
            monitor: if self.heard() { Monitor::AfterStop } else { Monitor::Off },
            origin,
        }
    }

    /// Monitor was on before the recording that is being made, and starts again after it.
    fn monitor_waits(self) -> bool {
        matches!(self, Live::Recording { monitor: Monitor::AfterStop, .. })
    }

    /// Monitor goes on after the recording that is being made.
    fn with_monitor_after(self) -> Live {
        match self {
            Live::Recording { entry, started_ms, to_memory, monitor: Monitor::Off, origin } => {
                let monitor = Monitor::AfterStop;
                Live::Recording { entry, started_ms, to_memory, monitor, origin }
            }
            other => other,
        }
    }

    /// The recording stops. Its entry stays the live entry, and listening goes
    /// on when live sound was heard. Nothing changes when no recording is made.
    fn with_recording_off(self) -> Live {
        match self {
            Live::Recording {
                entry,
                monitor: Monitor::On,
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
                origin,
                ..
            } => Live::Recording {
                entry,
                started_ms,
                to_memory,
                monitor,
                origin,
            },
        }
    }
}

/// The part of its sound that a stopped recording's entry has until it gets the
/// saved sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryPart {
    /// "To file" in the apps: the last seconds, the only sound that the page
    /// keeps. It can't be played.
    LastSeconds,
    /// "To memory", and any recording in the browser: the sound that had reached
    /// the page at the stop ([`crate::audio::live_recording::give_received_sound`]).
    /// It can be played. The end of the recording can be missing, and playback
    /// waits there for the saved sound.
    Received,
}

/// A recording that has stopped, until its native stop has ended and its entry
/// has all of its sound. The record is removed when it is not `stopping` and has
/// neither a `part` nor a `live_view`.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    /// Unique per save (a counter), so a save can remove its own record.
    pub id: u32,
    /// The recording's entry (file id). None: it had no entry.
    pub entry: Option<u64>,
    /// The recording's length in seconds at the stop, shown while it is saved.
    pub length: Option<f64>,
    /// The part of the sound that the entry has. None: it has the saved sound,
    /// the save has failed, or there is no entry.
    pub part: Option<EntryPart>,
    /// The recording is being stopped and saved ([`AppState::saves_running`]).
    pub stopping: bool,
    /// The entry shows the live view of the session with this
    /// `MicState::processing_gen` ([`AppState::live_view_shown`]) until it has
    /// the saved sound.
    pub live_view: Option<u32>,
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
    mic_shown: Memo<bool>,
    saves_running: Memo<bool>,
    /// Entry, part and length of each save whose entry has only a part.
    being_saved: Memo<Vec<(u64, EntryPart, Option<f64>)>>,
}

impl LiveMemos {
    pub fn new(
        mic: Store<crate::state::MicState>,
        library: Store<crate::state::LibraryState>,
        timeline: Store<crate::state::TimelineState>,
    ) -> Self {
        let entry = Memo::new(move |_| mic.live().get().entry());
        let open = Memo::new(move |_| {
            let at = library.current_index().get()?;
            library.files().with(|files| files.get(at).map(|f| f.id))
        });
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
            mic_shown: Memo::new(move |_| {
                timeline.active().with(Option::is_none) && mic.live().get().is_open(open.get())
            }),
            saves_running: Memo::new(move |_| {
                mic.saves().with(|saves| saves.iter().any(|s| s.stopping))
            }),
            being_saved: Memo::new(move |_| {
                mic.saves().with(|saves| {
                    saves
                        .iter()
                        .filter_map(|s| Some((s.entry?, s.part?, s.length)))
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

    /// The mic is what is open: sound comes in, and no other file and no
    /// timeline is open. Ask this, and not [`Self::sound_in`], for anything that
    /// is shown about the open sound: with the mic on, the user can open another
    /// file. Tracked.
    pub fn mic_shown(&self) -> bool {
        self.live_memos.mic_shown.get()
    }

    /// [`Self::mic_shown`] without tracking.
    pub fn mic_shown_untracked(&self) -> bool {
        self.timeline.active().with_untracked(Option::is_none)
            && (self.mic.live().get_untracked()).is_open(self.current_file_id())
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

    /// Monitor was on before the recording that is being made, and starts again after it.
    pub fn monitor_waits_untracked(&self) -> bool {
        self.mic.live().get_untracked().monitor_waits()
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

    /// The views show the live waterfall and the live ring, in the live view's
    /// time, and not the open file: the waterfall exists, no timeline is open,
    /// and the open file is the live entry while sound comes in, or the entry of
    /// a stopped recording that does not have its saved sound yet and whose
    /// waterfall this is. Untracked.
    pub fn live_view_shown(&self) -> bool {
        crate::canvas::live_waterfall::is_active()
            && self.timeline.active().with_untracked(Option::is_none)
            && self.current_file_id().is_some_and(|open| {
                let live = self.mic.live().get_untracked();
                let gen = self.mic.processing_gen().get_untracked();
                (live.sound_in() && live.entry() == Some(open))
                    || self
                        .mic
                        .saves()
                        .with_untracked(|saves| shows_live_view(saves, open, gen))
            })
    }

    /// [`Self::live_view_shown`], tracked. The waterfall itself is not
    /// tracked: it is made and cleared with the changes that are.
    pub fn live_view_shown_tracked(&self) -> bool {
        let open = self.current_file_id_tracked();
        let no_timeline = self.timeline.active().with(Option::is_none);
        let sound_in = self.sound_in();
        let entry = self.live_entry();
        let gen = self.mic.processing_gen().get();
        let kept = open.is_some_and(|open| {
            self.mic
                .saves()
                .with(|saves| shows_live_view(saves, open, gen))
        });
        crate::canvas::live_waterfall::is_active()
            && no_timeline
            && open.is_some()
            && ((sound_in && entry == open) || kept)
    }

    /// The live waterfall and ring are kept for a stopped recording's entry
    /// that does not have its saved sound yet. Untracked.
    pub fn live_picture_kept(&self) -> bool {
        let gen = self.mic.processing_gen().get_untracked();
        self.mic
            .saves()
            .with_untracked(|saves| saves.iter().any(|s| s.live_view == Some(gen)))
    }

    /// Where the recording being made started in the live view's time.
    /// Untracked.
    pub fn recording_origin_untracked(&self) -> Option<Origin> {
        match self.mic.live().get_untracked() {
            Live::Recording { origin, .. } => Some(origin),
            _ => None,
        }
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

    /// The entry `file_id` is of a recording that has stopped, and has only a
    /// part of its sound until the save ends. Tracked.
    pub fn being_saved(&self, file_id: u64) -> bool {
        self.saved_part(file_id).is_some()
    }

    /// The part that the entry `file_id` has while [`Self::being_saved`].
    /// Tracked.
    pub fn saved_part(&self, file_id: u64) -> Option<EntryPart> {
        self.live_memos.being_saved.with(|saves| {
            saves
                .iter()
                .find(|&&(entry, ..)| entry == file_id)
                .map(|&(_, part, _)| part)
        })
    }

    /// The length at the stop of the recording that [`Self::being_saved`]
    /// finds, in seconds. Tracked.
    pub fn being_saved_length(&self, file_id: u64) -> Option<f64> {
        self.live_memos.being_saved.with(|saves| {
            saves
                .iter()
                .find(|&&(entry, ..)| entry == file_id)
                .and_then(|&(.., length)| length)
        })
    }

    /// Some stopped recording's entry has only a part of its sound. Tracked.
    pub fn any_being_saved(&self) -> bool {
        self.live_memos.being_saved.with(|saves| !saves.is_empty())
    }

    /// [`Self::being_saved`] without tracking.
    pub fn being_saved_untracked(&self, file_id: u64) -> bool {
        self.saved_part_untracked(file_id).is_some()
    }

    /// [`Self::saved_part`] without tracking.
    pub fn saved_part_untracked(&self, file_id: u64) -> Option<EntryPart> {
        self.mic.saves().with_untracked(|saves| {
            saves
                .iter()
                .filter(|s| s.entry == Some(file_id))
                .find_map(|s| s.part)
        })
    }
}

/// Writes `new`, unless it is what is there.
fn set(state: &AppState, new: Live) {
    if state.mic.live().get_untracked() != new {
        state.mic.live().set(new);
    }
}

/// Whether `entry` belongs to a stopped recording that is being stopped or
/// saved.
fn saving(state: &AppState) -> impl Fn(u64) -> bool {
    let state = *state;
    move |entry| {
        state.mic.saves().with_untracked(|saves| {
            saves
                .iter()
                .any(|s| s.entry == Some(entry) && (s.stopping || s.part.is_some()))
        })
    }
}

/// Whether the save of a stopped recording whose entry is `entry` keeps the
/// live view of the session `gen` on it.
fn shows_live_view(saves: &[Save], entry: u64, gen: u32) -> bool {
    saves
        .iter()
        .any(|s| s.entry == Some(entry) && s.live_view == Some(gen))
}

/// Live sound heard or not. During a recording this is the monitor.
pub(crate) fn set_hearing(state: &AppState, on: bool) {
    let live = state.mic.live().get_untracked();
    set(state, live.with_heard(on, saving(state)));
}

/// A recording starts in the live entry, at `started_ms`, with its first sample
/// at `origin` in the live view. Live sound is not heard until the recording stops, or
/// Monitor is pressed.
pub(crate) fn recording_on(state: &AppState, started_ms: f64, origin: Origin) {
    let to_memory = state.mic.last_to_memory().get_untracked();
    let live = state.mic.live().get_untracked();
    set(state, live.with_recording_on(started_ms, to_memory, origin));
}

/// Monitor goes on after the recording that is being made, as when it was on before.
pub(crate) fn monitor_after(state: &AppState) {
    let live = state.mic.live().get_untracked();
    set(state, live.with_monitor_after());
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

/// The file `id` has left the file list: it is no longer the live entry, and
/// no stopped recording's live view is kept for it.
pub(crate) fn forget_entry(state: &AppState, id: u64) {
    if state.live_entry_untracked() == Some(id) {
        set_entry(state, None);
    }
    let kept: Vec<(u32, u32)> = state.mic.saves().with_untracked(|saves| {
        saves
            .iter()
            .filter(|s| s.entry == Some(id))
            .filter_map(|s| Some((s.id, s.live_view?)))
            .collect()
    });
    for (save, gen) in kept {
        update_save(state, save, |s| s.live_view = None);
        crate::audio::live_recording::clear_live_picture(state, gen);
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
            saves.retain(|s| s.stopping || s.part.is_some() || s.live_view.is_some());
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

/// Keeps a stopped recording's entry in [`AppState::being_saved`], from the stop
/// until it has the saved sound or the save has failed.
pub(crate) struct BeingSavedMark {
    state: AppState,
    id: u32,
}

impl Drop for BeingSavedMark {
    fn drop(&mut self) {
        update_save(&self.state, self.id, |s| s.part = None);
    }
}

/// Keeps a stopped recording's live view on its entry ([`Save::live_view`])
/// until the entry has the saved sound, or until it is dropped: then the live
/// picture is cleared.
pub(crate) struct LiveViewMark {
    state: AppState,
    id: u32,
    gen: u32,
}

impl Drop for LiveViewMark {
    fn drop(&mut self) {
        // Nothing to do once the app's state is gone.
        let Some(held) = self.state.mic.saves().try_with_untracked(|saves| {
            saves
                .iter()
                .any(|s| s.id == self.id && s.live_view.is_some())
        }) else {
            return;
        };
        if held {
            update_save(&self.state, self.id, |s| s.live_view = None);
            crate::audio::live_recording::clear_live_picture(&self.state, self.gen);
        }
    }
}

/// What [`start_save`] gives: marks that are dropped as the save goes on.
pub(crate) struct SaveMarks {
    pub stop: StopMark,
    pub being_saved: Option<BeingSavedMark>,
    pub live_view: Option<LiveViewMark>,
}

/// Records the save of the recording that stops now, in the live entry.
/// `length`: of the recording, in seconds. Its entry has only a part of the sound
/// ([`EntryPart`]) until it gets the saved sound: a "To memory" recording's
/// samples are still to be fetched from the native side, and a browser
/// recording's last samples are still on their way to the page. An entry
/// keeps the live view until it has the saved sound ([`LiveViewMark`]), or
/// until a new live session takes the live view.
pub(crate) fn start_save(state: &AppState, length: Option<f64>) -> SaveMarks {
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
    let part = entry.map(|_| {
        let long = crate::audio::mic_backend::recording_is_long();
        if long || state.is_tauri && !to_memory {
            EntryPart::LastSeconds
        } else {
            EntryPart::Received
        }
    });
    let gen = state.mic.processing_gen().get_untracked();
    // A recording heard while it was made goes on as listening, in a new
    // session with its own entry: the gen then moves on, and the recording's
    // entry no longer shows this live view.
    let live_view = (entry.is_some() && crate::canvas::live_waterfall::is_active()).then_some(gen);
    state.mic.saves().update(|saves| {
        saves.push(Save {
            id,
            entry,
            length,
            part,
            stopping: true,
            live_view,
        })
    });
    let state = *state;
    SaveMarks {
        stop: StopMark { state, id },
        being_saved: part.map(|_| BeingSavedMark { state, id }),
        live_view: live_view.map(|gen| LiveViewMark { state, id, gen }),
    }
}

/// The entry `file_id` has the saved sound of its recording: it no longer
/// shows the live view. The caller clears the live picture.
pub(crate) fn entry_has_sound(state: &AppState, file_id: u64) {
    let ids: Vec<u32> = state.mic.saves().with_untracked(|saves| {
        saves
            .iter()
            .filter(|s| (s.part.is_some() || s.live_view.is_some()) && s.entry == Some(file_id))
            .map(|s| s.id)
            .collect()
    });
    for id in ids {
        update_save(state, id, |s| {
            s.part = None;
            s.live_view = None;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{shows_live_view, Live, Monitor, Origin, Save};

    /// The values the mic's state had before `Live`: listening, recording and
    /// the live entry.
    fn fields(live: Live) -> (bool, bool, Option<u64>) {
        (live.heard(), live.recording(), live.entry())
    }

    #[test]
    fn the_mic_is_open_while_no_other_file_is() {
        for live in all() {
            assert_eq!(live.is_open(None), live.sound_in(), "{live:?}");
            for file in [1, 2, 3] {
                let its_own = live.entry() == Some(file);
                assert_eq!(
                    live.is_open(Some(file)),
                    live.sound_in() && its_own,
                    "{live:?}"
                );
            }
        }
    }

    fn all() -> Vec<Live> {
        let mut out = vec![Live::Off];
        for entry in [1, 2] {
            out.push(Live::Armed { entry });
            out.push(Live::Stopped { entry });
        }
        for entry in [None, Some(1), Some(2)] {
            out.push(Live::Listening { entry });
            for monitor in [Monitor::Off, Monitor::AfterStop, Monitor::On] {
                out.push(Live::Recording {
                    entry,
                    started_ms: 5.0,
                    to_memory: false,
                    monitor,
                    origin: Origin::Secs(2.5),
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
            let new = live.with_recording_on(7.0, true, Origin::Secs(0.0));
            assert_eq!(fields(new), (false, true, entry), "{live:?}");
        }
    }

    #[test]
    fn monitor_starts_again_after_a_recording_only_when_it_was_on_and_not_pressed_since() {
        for live in all() {
            let recording = live.with_recording_on(7.0, true, Origin::Secs(0.0));
            assert_eq!(recording.monitor_waits(), live.heard(), "{live:?}");
            for on in [false, true] {
                assert!(!recording.with_heard(on, |_| false).monitor_waits(), "{live:?}");
            }
            assert!(!recording.with_recording_off().monitor_waits(), "{live:?}");
            assert!(recording.with_monitor_after().monitor_waits());
            let heard = recording.with_heard(true, |_| false);
            assert_eq!(heard.with_monitor_after(), heard);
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
            monitor: Monitor::Off,
            origin: Origin::Secs(0.0),
        };
        assert_eq!(recording.with_recording_off(), Live::Stopped { entry: 4 });
        let monitored = Live::Recording {
            entry: Some(4),
            started_ms: 1.0,
            to_memory: false,
            monitor: Monitor::On,
            origin: Origin::Secs(0.0),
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

    #[test]
    fn the_origin_of_a_native_recording_is_known_once_the_live_view_has_a_frame() {
        let origin = Origin::NativeFrame {
            first: 96_000,
            rate: 48_000,
            preroll: 0,
            estimate: 9.0,
        };
        assert_eq!(origin.secs(None, 10.0), None);
        // The live view began 0.5 s before the recording.
        assert_eq!(origin.secs(Some(72_000), 10.0), Some(0.5));
        // Frames read before the live view's first one were not kept: the
        // recording began 0.25 s before it.
        assert_eq!(origin.secs(Some(108_000), 10.0), Some(-0.25));
        assert_eq!(Origin::Secs(3.0).secs(None, 0.0), Some(3.0));
    }

    #[test]
    fn a_native_origin_outside_the_live_buffer_gives_way_to_the_estimate() {
        let origin = |first| Origin::NativeFrame {
            first,
            rate: 48_000,
            // 1 s of pre-roll.
            preroll: 48_000,
            estimate: 4.5,
        };
        let start = Some(480_000);
        // Up to the pre-roll and 2 s before the live view's first frame.
        assert_eq!(origin(336_000).secs(start, 20.0), Some(-3.0));
        assert_eq!(origin(335_999).secs(start, 20.0), Some(4.5));
        // Up to the end of the live buffer.
        assert_eq!(origin(1_440_000).secs(start, 20.0), Some(20.0));
        assert_eq!(origin(1_440_048).secs(start, 20.0), Some(4.5));
        // With no rate there are no seconds.
        let no_rate = Origin::NativeFrame {
            first: 0,
            rate: 0,
            preroll: 0,
            estimate: 1.0,
        };
        assert_eq!(no_rate.secs(start, 20.0), None);
    }

    #[test]
    fn a_hearing_change_keeps_the_recordings_origin() {
        let recording = Live::Recording {
            entry: Some(1),
            started_ms: 1.0,
            to_memory: false,
            monitor: Monitor::Off,
            origin: Origin::Secs(4.0),
        };
        for on in [false, true] {
            let Live::Recording { origin, .. } = recording.with_heard(on, |_| false) else {
                panic!("still recording");
            };
            assert_eq!(origin, Origin::Secs(4.0));
        }
    }

    #[test]
    fn the_live_view_stays_on_its_own_entry_and_session() {
        let save = |entry, live_view| Save {
            id: 0,
            entry: Some(entry),
            length: None,
            part: None,
            stopping: false,
            live_view,
        };
        let saves = [save(3, Some(7)), save(4, None)];
        assert!(shows_live_view(&saves, 3, 7));
        // A new session has a waterfall of its own.
        assert!(!shows_live_view(&saves, 3, 8));
        // Another entry, or an entry whose recording has its sound.
        assert!(!shows_live_view(&saves, 5, 7));
        assert!(!shows_live_view(&saves, 4, 7));
    }
}
