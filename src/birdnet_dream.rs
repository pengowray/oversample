//! BirdNET dream: a song for each species BirdNET+ V3.0 knows, made by a small
//! synthesizer whose settings were searched until BirdNET+ V3.0 took the sound
//! for the species. Written in `research/latent-dream`, whose script makes
//! `synths/dream/`:
//! - `names.bin`: which species have a song ([`Names`]);
//! - `worker.js`: makes a species' song, for the Recordings library's preview
//!   and Load (`components/find_recordings/synth.rs`);
//! - `index.html`: the page with every setting, shown in the library's Options
//!   dialog (`find_recordings/synth_options.rs`).

use crate::synth_render::{Render, Sound};
use js_sys::{Object, Reflect, Uint8Array};
use std::cell::RefCell;
use std::sync::Arc;
use wasm_bindgen::JsValue;

const WORKER_URL: &str = concat!("synths/dream/worker.js?v=", env!("OVERSAMPLE_VERSION"));
const NAMES_URL: &str = concat!("synths/dream/names.bin?v=", env!("OVERSAMPLE_VERSION"));

/// Sample rate of the songs, Hz.
pub const SAMPLE_RATE: u32 = 32_000;

/// A species' song: its place in the song list, and BirdNET+ V3.0's confidence, in
/// percent, that the song is the species.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Song {
    pub row: u16,
    pub percent: u8,
}

/// The species that have a song, by scientific name. A species with several names
/// has an entry for each.
///
/// The file (`names.bin`) is little endian: "DRN1", the number of entries as u32, then
/// for each entry the hash of the name (u32, sorted), then each row (u16), then
/// each percentage (u8).
#[derive(Debug, PartialEq)]
pub struct Names {
    hashes: Vec<u32>,
    songs: Vec<Song>,
}

const MAGIC: &[u8; 4] = b"DRN1";

/// FNV-1a, 32 bit, of the lowercase name.
fn hash(name: &str) -> u32 {
    name.to_lowercase().bytes().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

impl Names {
    pub fn read(bytes: &[u8]) -> Result<Names, String> {
        let (head, body) = bytes.split_at_checked(8).ok_or("names.bin is too short")?;
        if &head[..4] != MAGIC {
            return Err("names.bin is not a list of names".to_string());
        }
        let n = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if n.checked_mul(7) != Some(body.len()) {
            return Err(format!("names.bin has the wrong length for {n} names"));
        }
        let (hashes, rest) = body.split_at(n * 4);
        let (rows, percents) = rest.split_at(n * 2);
        let hashes: Vec<u32> = hashes
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        if !hashes.is_sorted() {
            return Err("names.bin is not sorted".to_string());
        }
        let songs = rows
            .chunks_exact(2)
            .zip(percents)
            .map(|(r, &percent)| Song {
                row: u16::from_le_bytes([r[0], r[1]]),
                percent,
            })
            .collect();
        Ok(Names { hashes, songs })
    }

    /// The song of the species with this scientific name ("Turdus merula").
    pub fn find(&self, scientific: &str) -> Option<Song> {
        let i = self.hashes.binary_search(&hash(scientific)).ok()?;
        self.songs.get(i).copied()
    }
}

thread_local! {
    /// The names, kept once they are fetched.
    static NAMES: RefCell<Option<Arc<Names>>> = const { RefCell::new(None) };
}

/// The names, if they were fetched already.
pub fn names_fetched() -> Option<Arc<Names>> {
    NAMES.with(|n| n.borrow().clone())
}

pub async fn fetch_names() -> Result<Arc<Names>, String> {
    if let Some(names) = names_fetched() {
        return Ok(names);
    }
    let bytes = crate::fetch_progress::fetch_bytes(NAMES_URL, &mut |_| {}).await?;
    let names = Arc::new(Names::read(&bytes)?);
    NAMES.with(|n| *n.borrow_mut() = Some(names.clone()));
    Ok(names)
}

fn read(data: &JsValue) -> Option<Result<Sound, String>> {
    let get = |name: &str| Reflect::get(data, &name.into()).unwrap_or(JsValue::UNDEFINED);
    if let Some(error) = get("error").as_string() {
        return Some(Err(error));
    }
    let wav = get("wav");
    if wav.is_undefined() {
        return None;
    }
    let wav = Uint8Array::new(&wav).to_vec();
    Some(Sound::new(wav, get("fileName").as_string()))
}

/// Starts making the song in `row`. `name` and `latin` are the library's names of the
/// species, for the file's name and metadata; `name` is empty when it has no English one.
pub fn make(row: u16, name: &str, latin: &str) -> Result<Render, String> {
    let job = Object::new();
    let fields: [(&str, JsValue); 3] = [
        ("row", row.into()),
        ("name", name.into()),
        ("latin", latin.into()),
    ];
    for (key, value) in fields {
        let _ = Reflect::set(&job, &key.into(), &value);
    }
    Render::start(WORKER_URL, &job, read)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A names.bin with these (name, row, percent) entries.
    fn file(entries: &[(&str, u16, u8)]) -> Vec<u8> {
        let mut entries: Vec<(u32, u16, u8)> =
            entries.iter().map(|(n, r, p)| (hash(n), *r, *p)).collect();
        entries.sort();
        let mut out = MAGIC.to_vec();
        out.extend((entries.len() as u32).to_le_bytes());
        entries.iter().for_each(|e| out.extend(e.0.to_le_bytes()));
        entries.iter().for_each(|e| out.extend(e.1.to_le_bytes()));
        entries.iter().for_each(|e| out.push(e.2));
        out
    }

    #[test]
    fn hashes_are_fnv_1a() {
        // The published test values of FNV-1a, 32 bit.
        assert_eq!(hash(""), 0x811c_9dc5);
        assert_eq!(hash("a"), 0xe40c_292c);
        assert_eq!(hash("foobar"), 0xbf9c_f968);
        assert_eq!(hash("Turdus Merula"), hash("turdus merula"));
    }

    #[test]
    fn songs_are_found_by_name() {
        let names = Names::read(&file(&[
            ("Turdus merula", 9000, 88),
            ("Astur cooperii", 3, 12),
            ("Accipiter cooperii", 3, 12),
        ]))
        .unwrap();
        let song = |row, percent| Some(Song { row, percent });
        assert_eq!(names.find("Turdus merula"), song(9000, 88));
        assert_eq!(names.find("turdus merula"), song(9000, 88));
        assert_eq!(names.find("Accipiter cooperii"), song(3, 12));
        assert_eq!(names.find("Astur cooperii"), song(3, 12));
        assert_eq!(names.find("Turdus"), None);
        assert_eq!(Names::read(&file(&[])).unwrap().find("Turdus merula"), None);
    }

    #[test]
    fn damaged_files_are_refused() {
        let good = file(&[("Turdus merula", 1, 2), ("Pica pica", 3, 4)]);
        assert!(Names::read(&good).is_ok());
        assert!(Names::read(&good[..good.len() - 1]).is_err());
        assert!(Names::read(&good[..6]).is_err());
        assert!(Names::read(b"<!DOCTYPE html>").is_err());
        let mut unsorted = good.clone();
        unsorted[8..16].rotate_left(4);
        assert!(Names::read(&unsorted).is_err());
        let mut huge = good;
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Names::read(&huge).is_err());
    }
}
