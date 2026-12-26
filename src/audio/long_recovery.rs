//! Brings back the recordings of the browser that were not saved when their tab was
//! closed or the browser crashed.
//!
//! The pieces of such a recording are in a folder of the browser's storage
//! ([`crate::audio::long_recording`]) with [`About`], which is written before the first
//! piece, and [`End`], which is written after the stop. A recording that was still
//! being made has no end: the sound since its last piece is lost. The folder is
//! deleted when the recording's entry is closed, and [`About`] when the recording is
//! saved.

use crate::audio::guano::GuanoMetadata;
use crate::audio::live_recording::open_left_recording;
use crate::audio::long_recording::{data_bytes, wav_file};
use crate::audio::streaming_source::too_long_to_show;
use crate::audio::wav::WavWriteFormat;
use crate::audio::wav_encoder::{chunks_after_samples, recording_start_marker};
use crate::cloud::recordings::{self, ForDrive};
use crate::opfs_audio::{self, LeftRecording, StoredFiles};
use crate::state::{AppState, LoadingStage};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use wasm_bindgen_futures::JsFuture;

/// The file with [`End`].
pub(super) const END: &str = "end.json";
/// The file with the samples after its pieces.
pub(super) const END_SOUND: &str = "end.bin";
/// A file that is there when a piece or the end could not be written. Without [`End`],
/// nobody knows how much sound that was.
pub(super) const NOT_STORED: &str = "not-stored";
/// Said in a tab that had its recordings taken over (Safari, after Back).
pub(crate) const TAKEN: &str =
    "This tab's unsaved recordings are now open in another tab. Save them there.";
/// The file with [`DriveNote`].
const DRIVE: &str = "drive.json";

/// What the next page has to know about a recording to make its WAV file.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct About {
    pub name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    pub is_float: bool,
    /// Frames of pre-roll at its start.
    pub preroll: usize,
    /// Its GUANO metadata, with the length it had when this was written.
    pub guano: Vec<(String, String)>,
    /// Bytes of each piece.
    pub piece_bytes: u64,
    /// The Google account that recordings went to when it began.
    #[serde(default)]
    pub drive: Option<String>,
}

impl About {
    /// A recording in the format `fmt`, without a name or metadata.
    pub fn of(fmt: &WavWriteFormat) -> Self {
        Self {
            name: String::new(),
            sample_rate: fmt.sample_rate,
            channels: fmt.channels,
            bits_per_sample: fmt.bits_per_sample,
            is_float: fmt.is_float,
            preroll: 0,
            guano: Vec::new(),
            piece_bytes: 0,
            drive: None,
        }
    }

    pub fn format(&self) -> WavWriteFormat {
        WavWriteFormat {
            sample_rate: self.sample_rate,
            channels: self.channels,
            bits_per_sample: self.bits_per_sample,
            is_float: self.is_float,
        }
    }

    /// Whether it is uploaded when nothing was decided about it before its tab was
    /// closed: when its tab and this page (`now`) have the same choice. Another tab can
    /// have changed the stored choice since.
    fn for_drive(&self, now: Option<String>) -> Option<String> {
        now.filter(|account| !account.is_empty() && self.drive.as_ref() == Some(account))
    }

    /// The metadata of a recording whose end is lost, and which is `secs` long without
    /// it. `not_stored`: not all of it could be written.
    fn guano_without_end(&self, secs: f64, not_stored: bool) -> GuanoMetadata {
        let mut guano = GuanoMetadata::new();
        for (key, value) in &self.guano {
            match key.as_str() {
                "Length" => guano.add(key, &format!("{secs:.6}")),
                _ => guano.add(key, value),
            };
        }
        guano.add(
            "Oversample|Audio|Recovered",
            &format!(
                "The browser closed before the recording was saved. {}",
                end_text(1, not_stored)
            ),
        );
        guano
    }
}

/// What a recording that has stopped has after its pieces.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct End {
    pub name: String,
    /// How many pieces come before it.
    pub pieces: usize,
    /// Bytes of [`END_SOUND`].
    pub sound_bytes: u64,
    /// The GUANO metadata of the whole recording.
    pub guano: Vec<(String, String)>,
    /// The Google account it is uploaded to, unless there is a [`DriveNote`].
    #[serde(default)]
    pub drive: Option<String>,
}

/// What was decided about the upload of a recording after its stop.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct DriveNote {
    /// The account it is uploaded to. `None`: it is not uploaded.
    pub account: Option<String>,
    /// The upload's id, which its file in Drive has too. The next page finds that file
    /// with it when the tab was closed before Drive's answer came.
    #[serde(default)]
    pub upload: Option<String>,
}

impl DriveNote {
    /// With an upload but no account, it waits until the account is known.
    fn is_cancelled(&self) -> bool {
        self.account.is_none() && self.upload.is_none()
    }
}

thread_local! {
    /// The notes that are not written yet, by entry in the file list.
    static DRIVE_NOTES: RefCell<Vec<(u64, DriveNote)>> = const { RefCell::new(Vec::new()) };
    /// The newest note of each entry whose folder another tab can have: written when this
    /// page has the folder again ([`when_back`]).
    static LATE_NOTES: RefCell<HashMap<u64, DriveNote>> = RefCell::new(HashMap::new());
}

/// Without an id nobody knows later which account it was.
pub(super) fn known_account(account: Option<String>) -> Option<String> {
    account.filter(|account| !account.is_empty())
}

/// Keeps `note` for entry `file_id`, for when the next page has to bring it back. For an
/// entry without files in the browser's storage this does nothing.
pub(crate) fn note_drive(file_id: u64, mut note: DriveNote) {
    note.account = known_account(note.account);
    if opfs_audio::is_entry_lost(file_id) {
        LATE_NOTES.with_borrow_mut(|late| late.insert(file_id, note));
        wasm_bindgen_futures::spawn_local(when_back(file_id));
        return;
    }
    let writing = DRIVE_NOTES.with_borrow_mut(|notes| {
        notes.push((file_id, note));
        notes.len() > 1
    });
    if writing {
        return;
    }
    // One after another, so that the newest is the last one.
    wasm_bindgen_futures::spawn_local(async {
        while let Some((file_id, note)) = DRIVE_NOTES.with_borrow(|n| n.first().cloned()) {
            // Lost since the note was made.
            if opfs_audio::is_entry_lost(file_id) {
                let newer = DRIVE_NOTES.with_borrow_mut(|notes| {
                    notes.remove(0);
                    notes.iter().any(|(id, _)| *id == file_id)
                });
                if !newer {
                    LATE_NOTES.with_borrow_mut(|late| {
                        late.entry(file_id).or_insert(note);
                    });
                    wasm_bindgen_futures::spawn_local(when_back(file_id));
                }
                continue;
            }
            for files in opfs_audio::files_of(file_id) {
                if let Err(e) = write_drive_note(&files, &note).await {
                    log::warn!("Not stored whether a recording is uploaded: {e}");
                }
            }
            DRIVE_NOTES.with_borrow_mut(|notes| notes.remove(0));
        }
    });
}

async fn write_drive_note(files: &StoredFiles, note: &DriveNote) -> Result<(), String> {
    // Of a recording that is saved, another tab needs to know only that its upload was
    // cancelled.
    if (files.is_settled() && !note.is_cancelled()) || !opfs_audio::has_storage() {
        return Ok(());
    }
    let stored = files.folder().await;
    let text = serde_json::to_string(note).map_err(|e| e.to_string())?;
    let bytes = js_sys::Uint8Array::from(text.as_bytes());
    opfs_audio::write_file(&stored, DRIVE, &bytes).await?;
    Ok(())
}

/// Another tab can have taken over the recording in entry `file_id`, and upload it: this
/// page goes on with its upload when it has the recording again.
async fn when_back(file_id: u64) {
    let stored = loop {
        opfs_audio::until_entry_ours(file_id).await;
        let mut stored = None;
        for files in opfs_audio::files_of(file_id) {
            let text = opfs_audio::read_text(&files.folder().await, DRIVE).await;
            stored = text.and_then(|text| serde_json::from_str::<DriveNote>(&text).ok());
        }
        // The user can have left the page again.
        if !opfs_audio::is_entry_lost(file_id) {
            break stored;
        }
    };
    // What the user chose here meanwhile is newer.
    let late = LATE_NOTES.with_borrow_mut(|late| late.remove(&file_id));
    if let Some(late) = &late {
        note_drive(file_id, late.clone());
    }
    let note = late.or(stored);
    let cancelled = note.as_ref().is_some_and(|note| note.is_cancelled());
    recordings::go_on(file_id, note.and_then(|note| note.upload), cancelled);
}

pub(super) fn piece_name(at: usize) -> String {
    format!("recording-{at}.pcm")
}

fn piece_number(name: &str) -> Option<usize> {
    name.strip_prefix("recording-")?
        .strip_suffix(".pcm")?
        .parse()
        .ok()
}

/// A part of the recording's samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The first `bytes` bytes of piece `at`.
    Piece { at: usize, bytes: u64 },
    /// In place of a piece that could not be written or read.
    Silence { bytes: u64 },
}

impl Part {
    fn bytes(self) -> u64 {
        match self {
            Part::Piece { bytes, .. } | Part::Silence { bytes } => bytes,
        }
    }
}

/// The samples that the pieces give. `sizes`: the bytes of each piece that is there.
/// `pieces`: how many there were, when it is known.
fn parts(about: &About, sizes: &BTreeMap<usize, u64>, pieces: Option<usize>) -> Vec<Part> {
    let whole = about.piece_bytes;
    let align = u64::from(about.format().block_align()).max(1);
    // A crash can also leave an empty file.
    let last = sizes.iter().rfind(|(_, size)| **size >= align);
    let count = pieces.unwrap_or_else(|| last.map_or(0, |(last, _)| last + 1));
    let mut parts = Vec::new();
    for at in 0..count {
        // A crash during a write leaves a part of the piece.
        let bytes = sizes
            .get(&at)
            .map_or(0, |size| size.min(&whole) / align * align);
        if bytes > 0 {
            parts.push(Part::Piece { at, bytes });
        }
        let last = pieces.is_none() && at + 1 == count;
        if bytes < whole && !last {
            parts.push(Part::Silence {
                bytes: whole - bytes,
            });
        }
    }
    parts
}

/// A recording of a closed tab, as a WAV file.
pub(crate) struct Recovered {
    pub file: web_sys::File,
    pub name: String,
    pub sample_rate: u32,
    pub preroll: usize,
    /// Where the samples end in the file.
    pub data_end: u64,
    for_drive: ForDrive,
    found: Found,
}

/// What is known about a recording's sound.
#[derive(Clone, Debug, Default)]
struct Found {
    /// The tab was closed before the end was written.
    without_end: bool,
    /// Not all of it could be written.
    not_stored: bool,
    /// Seconds of silence in place of missing pieces.
    missing_secs: f64,
    /// Why the app can't show all of it.
    too_long: Option<String>,
}

/// Makes the file of a recording. `None` when none of its sound was written.
async fn recovered(files: &[web_sys::File]) -> Result<Option<Recovered>, String> {
    let pieces: BTreeMap<usize, &web_sys::File> = files
        .iter()
        .filter_map(|f| Some((piece_number(&f.name())?, f)))
        .collect();
    let find = |name: &str| files.iter().find(|f| f.name() == name);
    if pieces.is_empty() && find(END).is_none() {
        // The browser crashed before the first piece was written.
        return Ok(None);
    }
    let about = find(opfs_audio::MARK).ok_or("no description")?;
    let about: About = serde_json::from_str(&text(about).await?).map_err(|e| e.to_string())?;
    let fmt = about.format();
    if about.piece_bytes == 0 || fmt.block_align() == 0 || fmt.sample_rate == 0 {
        return Err("the description has no format".to_string());
    }

    let mut end = None;
    if let (Some(file), Some(sound)) = (find(END), find(END_SOUND)) {
        // Not whole when the browser crashed during its write.
        let known: Option<End> = serde_json::from_str(&text(file).await?).ok();
        end = known
            .filter(|end| end.sound_bytes == sound.size() as u64)
            .map(|end| (end, sound));
    }

    let sizes = pieces
        .iter()
        .map(|(at, f)| (*at, f.size() as u64))
        .collect();
    let parts = parts(&about, &sizes, end.as_ref().map(|(end, _)| end.pieces));
    let bytes = |of: &[Part]| of.iter().map(|part| part.bytes()).sum::<u64>();
    let align = u64::from(fmt.block_align());
    let secs = |bytes: u64| (bytes / align) as f64 / f64::from(fmt.sample_rate);
    let silent: Vec<Part> = parts
        .iter()
        .copied()
        .filter(|part| matches!(part, Part::Silence { .. }))
        .collect();
    let missing_secs = secs(bytes(&silent));

    let sequence = js_sys::Array::new();
    // One for all: the browser keeps it once.
    let silence = match silent.is_empty() {
        true => None,
        false => Some(opfs_audio::silence(about.piece_bytes)?),
    };
    for part in &parts {
        let of: Option<&web_sys::Blob> = match part {
            Part::Piece { at, .. } => pieces.get(at).map(|file| file.as_ref()),
            Part::Silence { .. } => silence.as_ref(),
        };
        let (of, bytes) = (of.ok_or("a piece is missing")?, part.bytes());
        let part = if of.size() as u64 == bytes {
            of.clone()
        } else {
            of.slice_with_f64_and_f64(0.0, bytes as f64)
                .map_err(|e| format!("{e:?}"))?
        };
        sequence.push(&part);
    }

    let mut sound_bytes = bytes(&parts);
    let not_stored = find(NOT_STORED).is_some();
    let (name, mut guano) = match &end {
        Some((end, sound)) => {
            sound_bytes += end.sound_bytes;
            sequence.push(sound);
            let fields = end.guano.clone();
            (&end.name, GuanoMetadata { fields })
        }
        None => {
            let guano = about.guano_without_end(secs(sound_bytes), not_stored);
            (&about.name, guano)
        }
    };
    if sound_bytes == bytes(&silent) {
        return Ok(None);
    }
    if missing_secs > 0.0 {
        guano.add(
            "Oversample|Audio|Silence for missing sound",
            &format!("{missing_secs:.1} s"),
        );
    }
    let markers = recording_start_marker(about.preroll);
    let after = chunks_after_samples(sound_bytes, Some(&guano), &markers);
    sequence.push(&js_sys::Uint8Array::from(after.as_slice()));

    let for_drive = match find(DRIVE) {
        Some(file) => {
            // Not whole when the browser crashed during its write.
            let note: Option<DriveNote> = serde_json::from_str(&text(file).await?).ok();
            let note = note.unwrap_or_default();
            let whole = end.is_some() && missing_secs == 0.0;
            ForDrive::again(note.account, note.upload, whole)
        }
        None => ForDrive::to(match &end {
            Some((end, _)) => end.drive.clone(),
            None => about.for_drive(recordings::choice_now().account()),
        }),
    };
    let name = name.clone();
    let frames = sound_bytes / align;
    let file = wav_file(&fmt, frames, &sequence, after.len() as u64, &name)?;
    Ok(Some(Recovered {
        file,
        name,
        sample_rate: fmt.sample_rate,
        preroll: about.preroll,
        data_end: crate::audio::wav::WRITE_HEADER_LEN as u64 + data_bytes(&fmt, frames),
        for_drive,
        found: Found {
            without_end: end.is_none(),
            not_stored,
            missing_secs,
            too_long: too_long_to_show(frames, fmt.sample_rate),
        },
    }))
}

async fn text(file: &web_sys::File) -> Result<String, String> {
    let text = JsFuture::from(file.text()).await;
    let text = text.map_err(|e| format!("read: {e:?}"))?;
    text.as_string().ok_or_else(|| "no text".to_string())
}

/// Call once, when the page loads: adds the recordings of closed tabs that were not
/// saved to the file list, and deletes what else those tabs left behind, which can be
/// some GB.
pub fn start(state: AppState) {
    if !opfs_audio::has_storage() {
        return;
    }
    opfs_audio::on_files_lost(|entries| {
        recordings::hold(&entries);
        for file_id in entries {
            wasm_bindgen_futures::spawn_local(when_back(file_id));
        }
    });
    opfs_audio::on_files_taken(move |_| state.show_error_toast(TAKEN));
    wasm_bindgen_futures::spawn_local(async move {
        open_all(state, opfs_audio::left_recordings().await).await;
        open_all(state, opfs_audio::left_by_closing_tabs().await).await;
    });
}

async fn open_all(state: AppState, left: Vec<LeftRecording>) {
    let mut report = Report::default();
    for left in left {
        let stored = left.stored();
        let recording = match recovered(&left.files).await {
            Ok(Some(recording)) => recording,
            // Deletes the folder.
            Ok(None) => continue,
            Err(e) => {
                stored.leave();
                report.failed(e);
                continue;
            }
        };
        let (found, for_drive) = (recording.found.clone(), recording.for_drive.clone());
        let row = state.loading_start(&recording.name);
        state.loading_update(row, LoadingStage::Streaming);
        let to_drive = for_drive.can_start();
        let name = recording.name.clone();
        match open_left_recording(state, recording, for_drive, stored.clone()).await {
            Ok(()) => report.opened(&name, found, to_drive),
            Err(e) => {
                stored.leave();
                report.failed(e);
            }
        }
        state.loading_done(row);
    }
    let text = report.text();
    if report.error.is_some() {
        state.show_error_toast(text);
    } else if !text.is_empty() {
        state.show_info_toast(text);
    }
}

/// What can be missing at the end of `count` recordings.
fn end_text(count: usize, not_stored: bool) -> String {
    let their = if count == 1 { "Its" } else { "Their" };
    match (not_stored, count) {
        (false, _) => format!("{their} last seconds may be missing."),
        (true, 1) => "Its end may be missing, because not all of it could be stored.".into(),
        (true, _) => "Their ends may be missing, because not all of them could be stored.".into(),
    }
}

/// What is said about the recordings.
#[derive(Default)]
struct Report {
    count: usize,
    /// Of any of them; the seconds of all.
    found: Found,
    /// The name, and why the app can't show all of it.
    too_long: Vec<(String, String)>,
    /// One of them is not uploaded to Google Drive.
    to_download: bool,
    /// Why the last one that could not be opened was not.
    error: Option<String>,
}

impl Report {
    fn opened(&mut self, name: &str, found: Found, to_drive: bool) {
        self.count += 1;
        self.found.without_end |= found.without_end;
        // Of one that has its end, `missing_secs` says all.
        self.found.not_stored |= found.without_end && found.not_stored;
        self.found.missing_secs += found.missing_secs;
        if let Some(text) = found.too_long {
            self.too_long.push((name.to_string(), text));
        }
        self.to_download |= !to_drive;
    }

    fn failed(&mut self, error: String) {
        log::error!("An unsaved recording can't be opened: {error}");
        self.error = Some(error);
    }

    fn text(&self) -> String {
        let mut text = Vec::new();
        if self.count > 0 {
            let (recordings, them) = match self.count {
                1 => ("recording", "it"),
                _ => ("recordings", "them"),
            };
            text.push(format!("Recovered {} unsaved {recordings}.", self.count));
            if self.found.without_end {
                text.push(end_text(self.count, self.found.not_stored));
            }
            let missing = self.found.missing_secs;
            if missing >= 60.0 {
                let minutes = (missing / 60.0).round();
                text.push(format!("About {minutes} min of sound is missing."));
            } else if missing >= 0.05 {
                text.push(format!("About {missing:.1} s of sound is missing."));
            }
            for (name, why) in &self.too_long {
                text.push(match self.count {
                    1 => why.clone(),
                    _ => format!("{name}: {why}"),
                });
            }
            if self.to_download {
                text.push(format!("Download {them} to keep {them}."));
            }
        }
        if let Some(error) = &self.error {
            text.push(format!(
                "Couldn't open an unsaved recording: {}",
                error.trim_end_matches('.')
            ));
        }
        text.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about() -> About {
        About {
            piece_bytes: 100,
            guano: vec![
                ("GUANO|Version".into(), "1.0".into()),
                ("Length".into(), "12.000000".into()),
                ("Make".into(), "Batchi".into()),
            ],
            ..About::of(&WavWriteFormat::for_f32_samples(1_000, 2, 16, false))
        }
    }

    fn of(sizes: &[(usize, u64)], pieces: Option<usize>) -> Vec<Part> {
        parts(&about(), &sizes.iter().copied().collect(), pieces)
    }

    fn piece(at: usize, bytes: u64) -> Part {
        Part::Piece { at, bytes }
    }

    #[test]
    fn whole_pieces_follow_each_other() {
        let whole = [piece(0, 100), piece(1, 100)];
        assert_eq!(of(&[(1, 100), (0, 100)], None), whole);
        assert_eq!(of(&[(1, 100), (0, 100)], Some(2)), whole);
        assert_eq!(of(&[], None), []);
        assert_eq!(of(&[], Some(0)), []);
    }

    #[test]
    fn the_last_piece_can_be_cut_off_at_a_whole_frame() {
        assert_eq!(
            of(&[(0, 100), (1, 43)], None),
            [piece(0, 100), piece(1, 40)]
        );
        assert_eq!(of(&[(0, 100), (1, 3)], None), [piece(0, 100)]);
        assert_eq!(of(&[(0, 100), (4, 0)], None), [piece(0, 100)]);
    }

    #[test]
    fn silence_keeps_the_time_of_the_sound_after_missing_pieces() {
        let silence = |bytes| Part::Silence { bytes };
        assert_eq!(
            of(&[(1, 42), (2, 100)], None),
            [silence(100), piece(1, 40), silence(60), piece(2, 100)]
        );
        // The end is known, so that sound comes after them.
        assert_eq!(
            of(&[(0, 100)], Some(3)),
            [piece(0, 100), silence(100), silence(100)]
        );
    }

    #[test]
    fn numbers_of_pieces_come_from_their_names() {
        assert_eq!(piece_number(&piece_name(0)), Some(0));
        assert_eq!(piece_number(&piece_name(1234)), Some(1234));
        for name in [opfs_audio::MARK, END, END_SOUND, "recording-.pcm"] {
            assert_eq!(piece_number(name), None, "{name}");
        }
    }

    #[test]
    fn metadata_of_a_recording_without_its_end() {
        let guano = about().guano_without_end(20.5, false);
        let get = |key: &str| {
            let of_key = guano.fields.iter().filter(|(k, _)| k == key);
            of_key.map(|(_, v)| v.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(get("Length"), ["20.500000"]);
        assert_eq!(get("Make"), ["Batchi"]);
        assert_eq!(
            get("Oversample|Audio|Recovered"),
            ["The browser closed before the recording was saved. Its last seconds may be missing."]
        );
        assert_eq!(guano.fields[0].0, "GUANO|Version");
        assert_eq!(guano.fields.len(), 4);
    }

    #[test]
    fn a_cut_recording_goes_to_drive_only_when_its_tab_had_the_same_choice() {
        let went_to = |drive: Option<&str>| About {
            drive: drive.map(String::from),
            ..about()
        };
        let now = |account: &str| Some(account.to_string());
        assert_eq!(went_to(Some("a")).for_drive(now("a")), now("a"));
        assert_eq!(went_to(Some("a")).for_drive(now("b")), None);
        assert_eq!(went_to(Some("a")).for_drive(None), None);
        assert_eq!(went_to(None).for_drive(now("a")), None);
        assert_eq!(went_to(Some("")).for_drive(now("")), None);
    }

    #[test]
    fn a_description_is_read_as_it_was_written() {
        let text = serde_json::to_string(&about()).unwrap();
        let read: About = serde_json::from_str(&text).unwrap();
        assert_eq!(read.format(), about().format());
        assert_eq!((read.guano, read.piece_bytes), (about().guano, 100));
    }

    #[test]
    fn a_note_of_an_older_version_has_no_upload() {
        let read = |text: &str| serde_json::from_str::<DriveNote>(text).unwrap();
        let old = read(r#"{"account":"a"}"#);
        assert_eq!((old.account.as_deref(), old.upload), (Some("a"), None));
        let new = read(r#"{"account":"a","upload":"b"}"#);
        assert_eq!(new.upload.as_deref(), Some("b"));
        assert!(!new.is_cancelled());
        assert!(!read(r#"{"account":null,"upload":"b"}"#).is_cancelled());
        assert!(DriveNote::default().is_cancelled());
    }

    #[test]
    fn the_message() {
        let without_end = |not_stored| Found {
            without_end: true,
            not_stored,
            ..Found::default()
        };
        let missing = |missing_secs| Found {
            missing_secs,
            ..Found::default()
        };
        let text = |all: &[(Found, bool)]| {
            let mut report = Report::default();
            for (found, to_drive) in all {
                report.opened("a.wav", found.clone(), *to_drive);
            }
            report.text()
        };
        assert_eq!(text(&[]), "");
        assert_eq!(
            text(&[(Found::default(), false)]),
            "Recovered 1 unsaved recording. Download it to keep it."
        );
        assert_eq!(
            text(&[(without_end(false), true)]),
            "Recovered 1 unsaved recording. Its last seconds may be missing."
        );
        assert_eq!(
            text(&[(without_end(true), true)]),
            "Recovered 1 unsaved recording. Its end may be missing, because not all of it \
             could be stored."
        );
        assert_eq!(
            text(&[(without_end(false), true), (missing(12.0), false)]),
            "Recovered 2 unsaved recordings. Their last seconds may be missing. \
             About 12.0 s of sound is missing. Download them to keep them."
        );
        assert_eq!(
            text(&[(missing(7_190.0), true)]),
            "Recovered 1 unsaved recording. About 120 min of sound is missing."
        );
        // The first has its end, and the second lacks only the last seconds.
        let with_end = Found {
            not_stored: true,
            ..missing(10.0)
        };
        assert_eq!(
            text(&[(with_end, true), (without_end(false), true)]),
            "Recovered 2 unsaved recordings. Their last seconds may be missing. \
             About 10.0 s of sound is missing."
        );
        let too_long = Found {
            too_long: too_long_to_show(1 << 33, 384_000),
            ..Found::default()
        };
        assert_eq!(
            text(&[(too_long.clone(), true), (Found::default(), true)]),
            "Recovered 2 unsaved recordings. a.wav: Only the first 3 h 5 min of this recording \
             can be shown and played. Its file has all of it."
        );
        assert_eq!(
            text(&[(too_long, false)]),
            "Recovered 1 unsaved recording. Only the first 3 h 5 min of this recording can be \
             shown and played. Its file has all of it. Download it to keep it."
        );
        let failed = Report {
            error: Some("no description".into()),
            ..Report::default()
        };
        assert_eq!(
            failed.text(),
            "Couldn't open an unsaved recording: no description"
        );
    }
}
