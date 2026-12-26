//! Rules for uploading a recording to Google Drive in parts (a "resumable
//! upload"): which part comes next, what a reply means, how long to wait
//! before trying again, and what the user is told. No network and no browser
//! here, so the tests run on the host.
//!
//! How Drive's resumable upload works
//! (<https://developers.google.com/workspace/drive/api/guides/manage-uploads>):
//! 1. A POST with the file's name and size gives a session address
//!    (`Location`). It is good for a week.
//! 2. Each PUT to that address sends one part. Drive answers 308 and says in
//!    `Range` how much of the file it has. It can have less than was sent.
//! 3. The PUT that ends the file gets 200 or 201 with the new file's details.
//! 4. After a break, a PUT with `Content-Range: bytes */<size>` and no body
//!    asks how much Drive has.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// Size of a part. Drive takes multiples of 256 KiB only, except for the
/// last part. It is also the most that one native read gives
/// (`tauri_bridge::NATIVE_READ_PART`).
pub const PART_BYTES: u64 = 8 * 1024 * 1024;

/// Drive forgets a session after a week. An older one is not asked about.
pub const SESSION_MAX_AGE_MS: f64 = 6.5 * 24.0 * 3600.0 * 1000.0;

/// Where a queued recording's WAV is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Source {
    /// A file on this device (desktop, and older Android versions).
    Path { path: String },
    /// A recording in Android's shared storage (`content://`).
    Shared { uri: String },
    /// In this page's memory only (every recording in a browser, and "To
    /// memory" in the apps). Such an entry is not written to the stored queue.
    Memory,
}

/// The upload session of a recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub url: String,
    pub started_ms: f64,
}

/// Why an upload stopped. It is tried again when the user presses Retry, and
/// at the next start of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The Drive storage is full.
    Full,
    /// Drive refused the upload.
    Refused,
    /// The recording's file can't be read, for example because its disk is not
    /// connected.
    Unreadable,
}

/// A recording whose file could not be read for this long leaves the queue.
const UNREADABLE_MAX_MS: f64 = 7.0 * 24.0 * 3600.0 * 1000.0;

/// What Drive's list of recordings shows besides the file's name and size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub seconds: f64,
    /// Hz.
    pub sample_rate: u32,
}

impl Sound {
    /// From the first bytes of a WAV file of `size` bytes.
    pub fn from_wav(head: &[u8], size: u64) -> Option<Self> {
        let header =
            oversample_core::audio::wav::parse_wav_header_with_file_size(head, Some(size)).ok()?;
        (header.sample_rate > 0 && header.total_frames > 0).then(|| Sound {
            seconds: header.total_frames as f64 / header.sample_rate as f64,
            sample_rate: header.sample_rate,
        })
    }

    /// The properties of the file in Drive (`appProperties`).
    pub fn properties(&self) -> [(&'static str, String); 2] {
        [
            (SECONDS_PROPERTY, format!("{:.3}", self.seconds)),
            (RATE_PROPERTY, self.sample_rate.to_string()),
        ]
    }

    pub fn from_properties(properties: &BTreeMap<String, String>) -> Option<Self> {
        let sound = Sound {
            seconds: properties.get(SECONDS_PROPERTY)?.parse().ok()?,
            sample_rate: properties.get(RATE_PROPERTY)?.parse().ok()?,
        };
        (sound.seconds.is_finite() && sound.seconds > 0.0 && sound.sample_rate > 0).then_some(sound)
    }
}

const SECONDS_PROPERTY: &str = "osSeconds";
const RATE_PROPERTY: &str = "osRate";

/// A recording that is to be uploaded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Names the entry in the stored queue.
    pub id: String,
    /// The Google account it goes to (its Drive `permissionId`). Empty: the one
    /// that is signed in, whose id is not known yet.
    pub account: String,
    /// File name in Drive.
    pub name: String,
    pub size: u64,
    pub source: Source,
    pub queued_ms: f64,
    /// An upload was started before. Drive can then have the whole file,
    /// although its last answer never came.
    #[serde(default)]
    pub tried: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
    /// When its file could not be read for the first time, if it still can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreadable_ms: Option<f64>,
    #[serde(skip)]
    pub stopped: Option<Stopped>,
}

impl Entry {
    /// The session to go on with at `now_ms`, if there is one Drive still
    /// knows.
    pub fn usable_session(&self, now_ms: f64) -> Option<&Session> {
        self.session
            .as_ref()
            .filter(|s| now_ms - s.started_ms < SESSION_MAX_AGE_MS)
    }

    /// Whether to give up on the recording, whose file can't be read at
    /// `now_ms` either. Its disk or folder can come back before that.
    pub fn is_gone(&self, now_ms: f64) -> bool {
        self.unreadable_ms
            .is_some_and(|since| now_ms - since > UNREADABLE_MAX_MS)
    }
}

/// The queue to store: `mine`, and the entries of `stored` that this run of the
/// app does not know (`known`: the ids that it read or wrote before). They are
/// from another window of the desktop app.
pub fn merge_stored(mine: Vec<Entry>, stored: Vec<Entry>, known: &HashSet<String>) -> Vec<Entry> {
    let mut merged = mine;
    merged.extend(stored.into_iter().filter(|e| !known.contains(&e.id)));
    merged
}

/// The bytes to send next, when Drive has `have` of `size`: start and length.
pub fn next_part(have: u64, size: u64) -> (u64, u64) {
    let start = have.min(size);
    (start, PART_BYTES.min(size - start))
}

/// `Content-Range` of a part.
pub fn content_range(start: u64, len: u64, size: u64) -> String {
    debug_assert!(len > 0);
    format!("bytes {start}-{}/{size}", start + len - 1)
}

/// `Content-Range` of the question how much Drive has.
pub fn status_range(size: u64) -> String {
    format!("bytes */{size}")
}

/// How many bytes Drive has, from the `Range` of a 308 reply ("bytes=0-999"
/// is 1000 bytes). No `Range`: none.
pub fn bytes_held(range: Option<&str>) -> Option<u64> {
    let Some(range) = range else {
        return Some(0);
    };
    let last = range.trim().strip_prefix("bytes=")?.strip_prefix("0-")?;
    last.trim().parse::<u64>().ok()?.checked_add(1)
}

/// What a reply to a part, or to the question how much Drive has, means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartReply {
    /// Drive has this many bytes and wants the rest.
    Have(u64),
    /// The file is complete.
    Done,
    /// Drive does not know the session (any more): start a new one.
    SessionGone,
    /// Worth trying again later.
    TryLater,
    /// The access token has to be renewed.
    TokenRefused,
    Full,
    Refused(u16),
}

pub fn part_reply(status: u16, range: Option<&str>, body: &str) -> PartReply {
    match status {
        200 | 201 => PartReply::Done,
        308 => bytes_held(range).map_or(PartReply::SessionGone, PartReply::Have),
        401 => PartReply::TokenRefused,
        403 if body.contains("storageQuotaExceeded") => PartReply::Full,
        403 if is_rate_limit(body) => PartReply::TryLater,
        404 | 410 => PartReply::SessionGone,
        408 | 429 | 500..=599 => PartReply::TryLater,
        s => PartReply::Refused(s),
    }
}

/// Google's reasons for a 403 that mean "too many requests", which passes.
pub fn is_rate_limit(body: &str) -> bool {
    body.contains("ateLimitExceeded")
}

/// A percentage of `size`, 99 at most: 100 would read as uploaded.
pub fn percent(have: u64, size: u64) -> u8 {
    if size == 0 {
        return 0;
    }
    (have as f64 / size as f64 * 100.0).min(99.0) as u8
}

/// How long to wait before try number `tries` + 1, after `tries` in a row
/// failed: 5 s, then twice as long each time, 5 minutes at most.
pub fn retry_delay_ms(tries: u32) -> i32 {
    const FIRST_MS: i32 = 5_000;
    const MOST_MS: i32 = 5 * 60_000;
    FIRST_MS
        .saturating_mul(1 << tries.saturating_sub(1).min(10))
        .min(MOST_MS)
}

/// The queued recording to upload next for `account`: the oldest that has
/// not stopped.
pub fn next_entry<'a>(
    entries: impl IntoIterator<Item = &'a Entry>,
    account: &str,
) -> Option<&'a Entry> {
    entries
        .into_iter()
        .filter(|e| e.account == account && e.stopped.is_none())
        .min_by(|a, b| {
            a.queued_ms
                .total_cmp(&b.queued_ms)
                .then_with(|| a.id.cmp(&b.id))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, account: &str, queued_ms: f64) -> Entry {
        Entry {
            id: id.into(),
            account: account.into(),
            name: format!("{id}.wav"),
            size: 1000,
            source: Source::Path {
                path: format!("/rec/{id}.wav"),
            },
            queued_ms,
            tried: false,
            session: None,
            unreadable_ms: None,
            stopped: None,
        }
    }

    #[test]
    fn entries_of_another_window_stay_in_the_stored_queue() {
        let known: HashSet<String> = ["a", "b"].map(String::from).into();
        let stored = vec![
            entry("a", "x", 1.0),
            entry("b", "x", 2.0),
            entry("c", "x", 3.0),
        ];
        // "b" was uploaded here, "c" is from the other window.
        let merged = merge_stored(vec![entry("a", "x", 1.0)], stored, &known);
        let ids: Vec<&str> = merged.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"]);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_given_up_after_a_week() {
        const DAY_MS: f64 = 24.0 * 3600.0 * 1000.0;
        let mut e = entry("a", "x", 0.0);
        assert!(!e.is_gone(100.0 * DAY_MS));
        e.unreadable_ms = Some(DAY_MS);
        assert!(!e.is_gone(7.0 * DAY_MS));
        assert!(e.is_gone(8.5 * DAY_MS));
    }

    #[test]
    fn the_length_and_rate_go_to_drive_and_back() {
        use oversample_core::audio::wav::{header_bytes, WavWriteFormat};
        let format = WavWriteFormat {
            sample_rate: 384_000,
            channels: 2,
            bits_per_sample: 16,
            is_float: false,
        };
        let data = 384_000 * 4 * 3 / 2;
        let head = header_bytes(&format, data, 0);
        let sound = Sound::from_wav(&head, head.len() as u64 + data).unwrap();
        assert_eq!((sound.seconds, sound.sample_rate), (1.5, 384_000));
        let properties = sound.properties().map(|(k, v)| (k.to_string(), v)).into();
        assert_eq!(Sound::from_properties(&properties), Some(sound));
        assert_eq!(Sound::from_properties(&BTreeMap::new()), None);
        assert_eq!(Sound::from_wav(b"not a WAV file", 14), None);
    }

    #[test]
    fn parts_are_multiples_of_256_kib_and_cover_the_file() {
        assert_eq!(PART_BYTES % (256 * 1024), 0);
        let size = 2 * PART_BYTES + 5;
        let mut have = 0;
        let mut sent = Vec::new();
        while have < size {
            let (start, len) = next_part(have, size);
            assert_eq!(start, have);
            assert!(len > 0);
            sent.push(content_range(start, len, size));
            have += len;
        }
        assert_eq!(
            sent,
            [
                "bytes 0-8388607/16777221",
                "bytes 8388608-16777215/16777221",
                "bytes 16777216-16777220/16777221",
            ]
        );
        assert_eq!(next_part(size, size), (size, 0));
        assert_eq!(status_range(size), "bytes */16777221");
    }

    #[test]
    fn a_308_says_how_much_drive_has() {
        assert_eq!(bytes_held(Some("bytes=0-999")), Some(1000));
        assert_eq!(bytes_held(None), Some(0));
        assert_eq!(bytes_held(Some("nonsense")), None);
        assert_eq!(
            part_reply(308, Some("bytes=0-262143"), ""),
            PartReply::Have(262_144)
        );
    }

    #[test]
    fn replies_that_end_wait_or_stop() {
        assert_eq!(part_reply(200, None, "{}"), PartReply::Done);
        assert_eq!(part_reply(201, None, "{}"), PartReply::Done);
        assert_eq!(part_reply(404, None, ""), PartReply::SessionGone);
        assert_eq!(part_reply(410, None, ""), PartReply::SessionGone);
        assert_eq!(part_reply(503, None, ""), PartReply::TryLater);
        assert_eq!(part_reply(429, None, ""), PartReply::TryLater);
        assert_eq!(
            part_reply(403, None, r#"{"reason":"userRateLimitExceeded"}"#),
            PartReply::TryLater
        );
        assert_eq!(
            part_reply(403, None, r#"{"reason":"rateLimitExceeded"}"#),
            PartReply::TryLater
        );
        assert_eq!(
            part_reply(403, None, r#"{"reason":"storageQuotaExceeded"}"#),
            PartReply::Full
        );
        assert_eq!(part_reply(403, None, "{}"), PartReply::Refused(403));
        assert_eq!(part_reply(401, None, ""), PartReply::TokenRefused);
    }

    #[test]
    fn the_percentage_reaches_100_only_when_drive_has_the_file() {
        assert_eq!(percent(0, 1000), 0);
        assert_eq!(percent(435, 1000), 43);
        assert_eq!(percent(1000, 1000), 99);
        assert_eq!(percent(0, 0), 0);
        // Past 32 bits.
        assert_eq!(percent(5 << 30, 10 << 30), 50);
    }

    #[test]
    fn waits_get_longer_up_to_five_minutes() {
        assert_eq!(retry_delay_ms(0), 5_000);
        assert_eq!(retry_delay_ms(1), 5_000);
        assert_eq!(retry_delay_ms(2), 10_000);
        assert_eq!(retry_delay_ms(4), 40_000);
        assert_eq!(retry_delay_ms(7), 300_000);
        assert_eq!(retry_delay_ms(u32::MAX), 300_000);
    }

    #[test]
    fn the_oldest_waiting_recording_of_the_account_is_next() {
        let mut stopped = entry("a", "1", 1.0);
        stopped.stopped = Some(Stopped::Full);
        let all = [
            stopped,
            entry("b", "2", 2.0),
            entry("d", "1", 4.0),
            entry("c", "1", 3.0),
        ];
        assert_eq!(next_entry(&all, "1").unwrap().id, "c");
        assert_eq!(next_entry(&all, "2").unwrap().id, "b");
        assert!(next_entry(&all, "3").is_none());
    }

    #[test]
    fn a_week_old_session_is_not_used() {
        let mut e = entry("a", "1", 0.0);
        assert!(e.usable_session(0.0).is_none());
        e.session = Some(Session {
            url: "https://example.org/s".into(),
            started_ms: 1000.0,
        });
        assert!(e.usable_session(2000.0).is_some());
        assert!(e.usable_session(1000.0 + SESSION_MAX_AGE_MS).is_none());
    }

    #[test]
    fn an_entry_survives_the_stored_queue() {
        let mut e = entry("a", "1", 5.0);
        e.tried = true;
        e.source = Source::Shared {
            uri: "content://media/external/audio/media/12".into(),
        };
        let text = serde_json::to_string(&e).unwrap();
        assert_eq!(serde_json::from_str::<Entry>(&text).unwrap(), e);
        assert!(!text.contains("session"));
    }

    /// Android uploads with rules of its own, in Kotlin (`UploadRules.kt`). Its
    /// tests read the same cases.
    #[test]
    fn the_rules_give_what_the_shared_cases_say() {
        use serde_json::Value;
        let all: Value = serde_json::from_str(include_str!("upload_cases.json")).unwrap();
        let cases = |name: &str| {
            let list = all[name].as_array().unwrap();
            assert!(!list.is_empty());
            list
        };
        let number = |v: &Value| v.as_u64().unwrap();
        let ms = |v: &Value| v.as_f64().unwrap();

        for c in cases("nextPart") {
            let want = (number(&c["start"]), number(&c["length"]));
            let got = next_part(number(&c["have"]), number(&c["size"]));
            assert_eq!(got, want, "{c}");
        }
        for c in cases("contentRange") {
            let (start, length) = (number(&c["start"]), number(&c["length"]));
            assert_eq!(content_range(start, length, number(&c["size"])), c["text"]);
        }
        for c in cases("statusRange") {
            assert_eq!(status_range(number(&c["size"])), c["text"]);
        }
        for c in cases("bytesHeld") {
            assert_eq!(bytes_held(c["range"].as_str()), c["bytes"].as_u64(), "{c}");
        }
        for c in cases("partReply") {
            let status = number(&c["status"]) as u16;
            let got = part_reply(status, c["range"].as_str(), c["body"].as_str().unwrap());
            let want = match c["reply"].as_str().unwrap() {
                "have" => PartReply::Have(number(&c["bytes"])),
                "done" => PartReply::Done,
                "sessionGone" => PartReply::SessionGone,
                "tryLater" => PartReply::TryLater,
                "tokenRefused" => PartReply::TokenRefused,
                "full" => PartReply::Full,
                "refused" => PartReply::Refused(status),
                other => panic!("{other}"),
            };
            assert_eq!(got, want, "{c}");
        }
        for c in cases("percent") {
            let got = percent(number(&c["have"]), number(&c["size"]));
            assert_eq!(u64::from(got), number(&c["percent"]), "{c}");
        }
        for c in cases("sessionUsable") {
            let mut e = entry("a", "1", 0.0);
            e.session = Some(Session {
                url: "https://example.org/s".into(),
                started_ms: ms(&c["startedMs"]),
            });
            let usable = e.usable_session(ms(&c["nowMs"])).is_some();
            assert_eq!(usable, c["usable"], "{c}");
        }
        for c in cases("givenUp") {
            let mut e = entry("a", "1", 0.0);
            e.unreadable_ms = c["unreadableMs"].as_f64();
            assert_eq!(e.is_gone(ms(&c["nowMs"])), c["givenUp"], "{c}");
        }
        for c in cases("nextEntry") {
            let entries: Vec<Entry> = c["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| {
                    let text = |name: &str| e[name].as_str().unwrap();
                    let mut new = entry(text("id"), text("account"), ms(&e["queuedMs"]));
                    new.stopped = (e["stopped"] == true).then_some(Stopped::Refused);
                    new
                })
                .collect();
            let next = next_entry(&entries, c["account"].as_str().unwrap());
            assert_eq!(next.map(|e| e.id.as_str()), c["next"].as_str(), "{c}");
        }
    }
}
