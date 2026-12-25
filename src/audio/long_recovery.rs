//! Brings back the long recordings of the browser that were not saved when their tab
//! was closed or the browser crashed.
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
use crate::audio::wav::WavWriteFormat;
use crate::audio::wav_encoder::{chunks_after_samples, recording_start_marker};
use crate::opfs_audio::{self, LeftRecording, StoredFiles};
use crate::state::{AppState, LoadingStage};
use std::collections::BTreeMap;
use wasm_bindgen_futures::JsFuture;

/// The file with [`End`].
pub(super) const END: &str = "end.json";
/// The file with what the recording has after its pieces.
pub(super) const END_SOUND: &str = "end.bin";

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

    /// The metadata of a recording whose end is lost. It is `secs` long, of which
    /// `missing_secs` are silence in place of pieces that are not there.
    fn guano_without_end(&self, secs: f64, missing_secs: f64) -> GuanoMetadata {
        let mut guano = GuanoMetadata::new();
        for (key, value) in &self.guano {
            match key.as_str() {
                "Length" => guano.add(key, &format!("{secs:.6}")),
                _ => guano.add(key, value),
            };
        }
        guano.add(
            "Oversample|Audio|Recovered",
            "The browser closed during the recording. Its last seconds may be missing.",
        );
        if missing_secs > 0.0 {
            guano.add(
                "Oversample|Audio|Silence for missing sound",
                &format!("{missing_secs:.1}"),
            );
        }
        guano
    }
}

/// What a recording that has stopped has after its pieces.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct End {
    pub name: String,
    /// How many pieces come before it.
    pub pieces: usize,
    /// Bytes of its samples in [`END_SOUND`].
    pub sound_bytes: u64,
    /// Bytes of the chunks after them there.
    pub after_bytes: u64,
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
    let count = pieces.unwrap_or_else(|| sizes.keys().next_back().map_or(0, |last| last + 1));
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
    /// The recording was still being made.
    without_end: bool,
    missing_secs: f64,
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
            .filter(|end| end.sound_bytes + end.after_bytes == sound.size() as u64)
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
    let (name, after_bytes) = match &end {
        Some((end, sound)) => {
            sound_bytes += end.sound_bytes;
            sequence.push(sound);
            (end.name.clone(), end.after_bytes)
        }
        None => {
            let guano = about.guano_without_end(secs(sound_bytes), missing_secs);
            let markers = recording_start_marker(about.preroll);
            let after = chunks_after_samples(sound_bytes, Some(&guano), &markers);
            sequence.push(&js_sys::Uint8Array::from(after.as_slice()));
            (about.name.clone(), after.len() as u64)
        }
    };
    if sound_bytes == bytes(&silent) {
        return Ok(None);
    }
    let frames = sound_bytes / align;
    let file = wav_file(&fmt, frames, &sequence, after_bytes, &name)?;
    Ok(Some(Recovered {
        file,
        name,
        sample_rate: fmt.sample_rate,
        preroll: about.preroll,
        data_end: crate::audio::wav::WRITE_HEADER_LEN as u64 + data_bytes(&fmt, frames),
        without_end: end.is_none(),
        missing_secs,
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
    wasm_bindgen_futures::spawn_local(async move {
        open_all(state, opfs_audio::left_recordings().await).await;
        open_all(state, opfs_audio::left_by_closing_tabs().await).await;
    });
}

async fn open_all(state: AppState, left: Vec<LeftRecording>) {
    let mut report = Report::default();
    for LeftRecording { stored, files } in left {
        let stored = StoredFiles::of(stored);
        let recording = match recovered(&files).await {
            Ok(Some(recording)) => recording,
            // Deletes the folder.
            Ok(None) => continue,
            Err(e) => {
                stored.leave();
                report.failed(e);
                continue;
            }
        };
        let (without_end, missing_secs) = (recording.without_end, recording.missing_secs);
        let row = state.loading_start(&recording.name);
        state.loading_update(row, LoadingStage::Streaming);
        match open_left_recording(state, recording, stored.clone()).await {
            Ok(()) => {
                report.count += 1;
                report.without_end |= without_end;
                report.missing_secs += missing_secs;
            }
            Err(e) => {
                stored.leave();
                report.failed(e);
            }
        }
        state.loading_done(row);
    }
    let to_drive = crate::cloud::recordings::choice_now().is_on();
    let text = report.text(to_drive);
    if report.error.is_some() {
        state.show_error_toast(text);
    } else if !text.is_empty() {
        state.show_info_toast(text);
    }
}

/// What is said about the recordings.
#[derive(Default)]
struct Report {
    count: usize,
    without_end: bool,
    missing_secs: f64,
    /// Why the last one that could not be opened was not.
    error: Option<String>,
}

impl Report {
    fn failed(&mut self, error: String) {
        log::error!("An unsaved recording can't be opened: {error}");
        self.error = Some(error);
    }

    /// `to_drive`: new recordings are saved to Google Drive, and so are these.
    fn text(&self, to_drive: bool) -> String {
        let mut text = Vec::new();
        if self.count > 0 {
            let (recordings, their, them) = match self.count {
                1 => ("recording", "Its", "it"),
                _ => ("recordings", "Their", "them"),
            };
            text.push(format!("Recovered {} unsaved {recordings}.", self.count));
            if self.without_end {
                text.push(format!("{their} last seconds may be missing."));
            }
            if self.missing_secs >= 0.05 {
                text.push(format!(
                    "About {:.1} s of sound is missing.",
                    self.missing_secs
                ));
            }
            if !to_drive {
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
        let guano = about().guano_without_end(20.5, 0.0);
        let get = |key: &str| {
            let of_key = guano.fields.iter().filter(|(k, _)| k == key);
            of_key.map(|(_, v)| v.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(get("Length"), ["20.500000"]);
        assert_eq!(get("Make"), ["Batchi"]);
        assert_eq!(get("Oversample|Audio|Recovered").len(), 1);
        assert_eq!(guano.fields[0].0, "GUANO|Version");
        assert_eq!(guano.fields.len(), 4);
        assert_eq!(about().guano_without_end(20.5, 3.0).fields.len(), 5);
    }

    #[test]
    fn a_description_is_read_as_it_was_written() {
        let text = serde_json::to_string(&about()).unwrap();
        let read: About = serde_json::from_str(&text).unwrap();
        assert_eq!(read.format(), about().format());
        assert_eq!((read.guano, read.piece_bytes), (about().guano, 100));
    }

    #[test]
    fn the_message() {
        let report = |count, without_end, missing_secs| Report {
            count,
            without_end,
            missing_secs,
            error: None,
        };
        assert_eq!(report(0, false, 0.0).text(false), "");
        assert_eq!(
            report(1, false, 0.0).text(false),
            "Recovered 1 unsaved recording. Download it to keep it."
        );
        assert_eq!(
            report(1, true, 0.0).text(true),
            "Recovered 1 unsaved recording. Its last seconds may be missing."
        );
        assert_eq!(
            report(2, true, 12.0).text(false),
            "Recovered 2 unsaved recordings. Their last seconds may be missing. \
             About 12.0 s of sound is missing. Download them to keep them."
        );
        let failed = Report {
            error: Some("no description".into()),
            ..Report::default()
        };
        assert_eq!(
            failed.text(false),
            "Couldn't open an unsaved recording: no description"
        );
    }
}
