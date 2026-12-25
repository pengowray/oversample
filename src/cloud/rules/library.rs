//! Rules for the list of recordings in Google Drive (`cloud::drive_library`):
//! when a recording was made, the order of the list and what its rows say. No
//! network and no browser here, so the tests run on the host.

use super::upload::Sound;
use crate::components::file_sidebar::{date_from_filename, mb};
use crate::format_time::format_duration_compact;
use crate::format_units::sample_rate_khz;

/// How long to wait before a part of a recording is asked for again, after each
/// try that got no answer.
pub const RETRY_MS: [i32; 4] = [2_000, 4_000, 8_000, 16_000];

/// A recording in Google Drive.
#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    /// Its id in Drive.
    pub id: String,
    pub name: String,
    pub size: Option<u64>,
    /// When it was made ([`recorded_at`]).
    pub recorded: String,
    /// The same as a time stamp, for the order of the list.
    pub recorded_ms: f64,
    /// Not known for recordings that older versions of the app uploaded.
    pub sound: Option<Sound>,
    /// Its page in Google Drive.
    pub link: Option<String>,
}

/// When recording `name` was made, as ISO 8601: the time in its name, which is
/// the local time of the device that recorded it and has no zone, or else the
/// time Drive got the file, in UTC.
pub fn recorded_at(name: &str, created_time: &str) -> String {
    date_from_filename(name)
        .filter(|date| date.contains('T'))
        .unwrap_or_else(|| created_time.to_string())
}

/// Newest first.
pub fn sort(list: &mut [Recording]) {
    list.sort_by(|a, b| {
        b.recorded_ms
            .total_cmp(&a.recorded_ms)
            .then_with(|| b.name.cmp(&a.name))
    });
}

/// Add `recording` to a sorted list, in place of what the list has of it.
pub fn put(list: &mut Vec<Recording>, recording: Recording) {
    list.retain(|r| r.id != recording.id);
    list.push(recording);
    sort(list);
}

/// What the row says under the name: "9 Dec 2026, 14:32 · 2.0s · 256 kHz ·
/// 1.0 MB", without what is not known. A line breaks only at a dot.
pub fn facts(r: &Recording) -> String {
    let mut facts = Vec::new();
    if !r.recorded.is_empty() {
        facts.push(crate::kept::local_date_time(&r.recorded, ", "));
    }
    if let Some(sound) = r.sound {
        facts.push(format_duration_compact(sound.seconds));
        facts.push(sample_rate_khz(sound.sample_rate));
    }
    facts.extend(r.size.map(mb));
    facts
        .iter()
        .map(|f| f.replace(' ', "\u{a0}"))
        .collect::<Vec<_>>()
        .join("\u{a0}\u{b7} ")
}

/// The modification time that the WAV has where it was recorded: when the
/// recording ended.
pub fn file_time_ms(r: &Recording) -> f64 {
    let length_ms = r.sound.map_or(0.0, |s| s.seconds * 1000.0);
    // Not a number: the time is not known.
    (r.recorded_ms + length_ms).max(0.0)
}

/// Where file `name` would be in `folder`. `None` for a name that leads to
/// another folder.
pub fn path_in(folder: &str, name: &str) -> Option<String> {
    if folder.is_empty() || name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return None;
    }
    let separator = if folder.contains('/') { '/' } else { '\\' };
    let folder = folder.trim_end_matches(separator);
    Some(format!("{folder}{separator}{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::rules::upload::{next_part, percent, PART_BYTES};

    fn recording(id: &str, name: &str, recorded_ms: f64) -> Recording {
        Recording {
            id: id.into(),
            name: name.into(),
            size: Some(1_048_620),
            recorded: recorded_at(name, "2026-12-10T08:15:00.000Z"),
            recorded_ms,
            sound: Some(Sound {
                seconds: 2.048,
                sample_rate: 256_000,
            }),
            link: None,
        }
    }

    #[test]
    fn the_time_is_the_one_in_the_name() {
        let created = "2026-12-10T08:15:00.000Z";
        let at = |name| recorded_at(name, created);
        assert_eq!(at("batcap_20261209_143205.wav"), "2026-12-09T14:32:05");
        assert_eq!(at("batcap_20261209_143205-2.wav"), "2026-12-09T14:32:05");
        // No time of day, no real date, or no date.
        assert_eq!(at("walk_20261209.wav"), created);
        assert_eq!(at("batcap_20261399_143205.wav"), created);
        assert_eq!(at("batcap_20261209_256199.wav"), created);
        assert_eq!(at("Garden, Ōkami.wav"), created);
    }

    #[test]
    fn newest_first_and_by_name_at_the_same_time() {
        let mut list = vec![
            recording("1", "a.wav", 100.0),
            recording("2", "c.wav", 300.0),
            recording("3", "b.wav", 100.0),
            recording("4", "unknown.wav", 200.0),
        ];
        sort(&mut list);
        let ids: Vec<_> = list.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["2", "4", "3", "1"]);
    }

    #[test]
    fn a_new_recording_gets_its_place_and_no_second_row() {
        let mut list = vec![
            recording("1", "a.wav", 300.0),
            recording("2", "b.wav", 100.0),
        ];
        put(&mut list, recording("3", "c.wav", 200.0));
        put(&mut list, recording("2", "b.wav", 400.0));
        let ids: Vec<_> = list.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["2", "1", "3"]);
    }

    #[test]
    fn a_row_says_what_is_known() {
        let mut r = recording("1", "batcap_20261209_143205.wav", 0.0);
        let text = |r: &Recording| facts(r).replace('\u{a0}', " ");
        assert_eq!(text(&r), "9 Dec 2026, 14:32 · 2.0s · 256 kHz · 1.0 MB");
        assert_eq!(facts(&r).matches(' ').count(), 3);
        r.sound = None;
        assert_eq!(text(&r), "9 Dec 2026, 14:32 · 1.0 MB");
        r.size = None;
        assert_eq!(text(&r), "9 Dec 2026, 14:32");
    }

    #[test]
    fn the_file_ends_when_the_recording_ended() {
        let mut r = recording("1", "a.wav", 1_000.0);
        assert_eq!(file_time_ms(&r), 3_048.0);
        r.recorded_ms = f64::NAN;
        assert_eq!(file_time_ms(&r), 0.0);
    }

    #[test]
    fn a_name_can_not_lead_out_of_the_folder() {
        let name = "batcap_20261209_143205.wav";
        assert_eq!(
            path_in("/home/ann/Music/Oversample/", name).as_deref(),
            Some("/home/ann/Music/Oversample/batcap_20261209_143205.wav")
        );
        assert_eq!(
            path_in(r"C:\Users\Ann\Music", name).as_deref(),
            Some(r"C:\Users\Ann\Music\batcap_20261209_143205.wav")
        );
        for name in ["../a.wav", "..", "b/a.wav", r"b\a.wav", ""] {
            assert_eq!(path_in("/home/ann", name), None, "{name}");
        }
    }

    #[test]
    fn the_parts_are_the_whole_recording() {
        for size in [
            1,
            PART_BYTES - 1,
            PART_BYTES,
            PART_BYTES + 1,
            3 * PART_BYTES + 7,
        ] {
            let mut have = 0;
            let mut parts = 0;
            while have < size {
                let (start, len) = next_part(have, size);
                assert_eq!(start, have);
                assert!(len > 0 && len <= PART_BYTES);
                have += len;
                parts += 1;
                assert!(percent(have, size) < 100);
            }
            assert_eq!(have, size);
            assert_eq!(parts, size.div_ceil(PART_BYTES));
        }
    }
}
