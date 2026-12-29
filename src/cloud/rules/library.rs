//! Rules for the list of recordings in Google Drive (`cloud::drive_library`):
//! the date of a recording, the order of the list and what its rows say. No
//! network and no browser here, so the tests run on the host.

use super::upload::Sound;
use crate::components::file_sidebar::{date_from_filename, mb};
use crate::format_time::format_duration_compact;
use crate::format_units::sample_rate_khz;
use crate::kept::{local_date_time, makers::date_text};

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
    pub date: Date,
    /// [`Date::iso`] as a time stamp, for the order of the list.
    pub date_ms: f64,
    /// Not known for recordings that older versions of the app uploaded.
    pub sound: Option<Sound>,
    /// Its page in Google Drive.
    pub link: Option<String>,
}

/// What is known of when a recording was made, as ISO 8601.
#[derive(Clone, Debug, PartialEq)]
pub enum Date {
    /// From the name: the local time of the device that recorded it, without a
    /// zone.
    Time(String),
    /// The name has only the day.
    Day(String),
    /// The name has no date. This is when Drive got the file, in UTC.
    Uploaded(String),
}

impl Date {
    pub fn of(name: &str, created_time: &str) -> Date {
        match date_from_filename(name) {
            Some(date) if date.contains('T') => Date::Time(date),
            Some(date) => Date::Day(date),
            None => Date::Uploaded(created_time.to_string()),
        }
    }

    /// The date and time, for the browser: local time when it has no zone. A day
    /// counts from its start.
    pub fn iso(&self) -> String {
        match self {
            Date::Time(date) | Date::Uploaded(date) => date.clone(),
            Date::Day(day) => format!("{day}T00:00:00"),
        }
    }

    fn text(&self) -> Option<String> {
        match self {
            Date::Time(date) => Some(local_date_time(date, ", ")),
            Date::Day(day) => Some(date_text(day)),
            Date::Uploaded(date) if date.is_empty() => None,
            Date::Uploaded(date) => Some(format!("Uploaded {}", local_date_time(date, ", "))),
        }
    }
}

/// Newest first.
pub fn sort(list: &mut [Recording]) {
    list.sort_by(|a, b| {
        b.date_ms
            .total_cmp(&a.date_ms)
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
    let mut facts: Vec<String> = r.date.text().into_iter().collect();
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

/// The modification time for the opened file: when the recording ended, as where
/// it was recorded, or else when Drive got it.
pub fn file_time_ms(r: &Recording) -> f64 {
    let length_ms = match (&r.date, r.sound) {
        (Date::Time(_) | Date::Day(_), Some(sound)) => sound.seconds * 1000.0,
        _ => 0.0,
    };
    // Not a number: the time is not known.
    (r.date_ms + length_ms).max(0.0)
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

    const CREATED: &str = "2026-12-10T08:15:00.000Z";

    fn recording(id: &str, name: &str, date_ms: f64) -> Recording {
        Recording {
            id: id.into(),
            name: name.into(),
            size: Some(1_048_620),
            date: Date::of(name, CREATED),
            date_ms,
            sound: Some(Sound {
                seconds: 2.048,
                sample_rate: 256_000,
            }),
            link: None,
        }
    }

    #[test]
    fn the_date_is_the_one_in_the_name() {
        let of = |name| Date::of(name, CREATED);
        let time = Date::Time("2026-12-09T14:32:05".into());
        assert_eq!(of("batcap_20261209_143205.wav"), time);
        assert_eq!(of("batcap_20261209_143205-2.wav"), time);
        assert_eq!(of("Eurasian_Wigeon_20261209_143205.wav"), time);
        // No time of day, or none that exists.
        let day = Date::Day("2026-12-09".into());
        assert_eq!(of("walk_20261209.wav"), day);
        assert_eq!(of("batcap_20261209_256199.wav"), day);
        assert_eq!(day.iso(), "2026-12-09T00:00:00");
        // No date.
        let uploaded = Date::Uploaded(CREATED.into());
        assert_eq!(of("batcap_20261399_143205.wav"), uploaded);
        assert_eq!(of("Garden, Ōkami.wav"), uploaded);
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
        r.date = Date::Day("2026-11-02".into());
        assert_eq!(text(&r), "2 Nov 2026");
        r.date = Date::Uploaded(CREATED.into());
        assert_eq!(text(&r), "Uploaded 10 Dec 2026, 08:15");
        r.date = Date::Uploaded(String::new());
        assert_eq!(text(&r), "");
    }

    #[test]
    fn the_file_ends_when_the_recording_ended() {
        let r = recording("1", "batcap_20261209_143205.wav", 1_000.0);
        assert_eq!(file_time_ms(&r), 3_048.0);
        // The upload was after the end.
        let mut r = recording("1", "a.wav", 9_000.0);
        assert_eq!(file_time_ms(&r), 9_000.0);
        r.date_ms = f64::NAN;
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
