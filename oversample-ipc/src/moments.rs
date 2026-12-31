//! What BirdNET+ V3.0 hears in each 1/3 s: from the model's 9 readings of a
//! 3 s window ([`V3_STEPS`]) to a place on 12 axes and how near that place is
//! to each of 10 regions of its latent space, with how it differs from others
//! in the same region. Beside the axes, 26 directions towards uncommon kinds of
//! sound ([`MARKS`]). How the axes, regions, traits and directions were found,
//! and what they stand for: `research/latent-decode/README.md`.
//!
//! The numbers are in `v3-moments.bin`, made by
//! `research/latent-decode/bundle.py`.

use crate::classifier::{V3_EMBEDDING_LEN, V3_STEPS};

/// Moments in a second.
pub const PER_SECOND: u32 = 3;
pub const AXES: usize = 12;
pub const REGIONS: usize = 10;
/// The regions of music and of people talking.
pub const MUSIC: usize = 1;
pub const PEOPLE: usize = 8;
/// The region of an animal's calls.
pub const CALLS: usize = 7;
/// The region of faint outdoor noise.
pub const QUIET: usize = 9;
/// Directions inside each region that its moments spread along most.
pub const TRAITS: usize = 2;
/// Uncommon kinds of sound, in the order of `js/line-marks.js`, which draws
/// them, and `research/latent-decode/bundle.py`.
pub const MARKS: [&str; 26] = [
    "chords",
    "two-notes",
    "slides",
    "caws",
    "talking",
    "rising",
    "music",
    "low-whistle",
    "machines",
    "whistle-buzz",
    "night-insects",
    "hiss",
    "water",
    "falling",
    "clatter",
    "rasping",
    "chirps",
    "squeaks",
    "high-buzz",
    "frogs",
    "cricket-trill",
    "rustling",
    "click-bursts",
    "wind",
    "level-whistles",
    "long-hiss",
];
/// Where the marks' values start in what [`Table::details`] gives.
pub const FIRST_MARK: usize = REGIONS + REGIONS * TRAITS + 2;
/// Values [`Table::details`] gives.
pub const DETAILS: usize = FIRST_MARK + MARKS.len();
/// The marks "talking" and "music".
const TALKING_MARK: usize = FIRST_MARK + 4;
const MUSIC_MARK: usize = FIRST_MARK + 6;
/// The largest value of a mark in [`Table::details`].
const FARTHEST: f32 = 3.0;
/// Values in a [`Place`].
pub const PLACE: usize = AXES + MARKS.len();
/// The steps of a window that read a moment as other windows do. The first
/// two and last two hear too little of the sound on one side of them
/// (`steps_check.txt`).
pub const MIDDLE: std::ops::Range<usize> = 2..7;
/// How fast a region's share falls with the squared distance from it.
const SPREAD: f32 = 0.03;

/// A moment's place on the axes, then how far out it is towards each of
/// [`MARKS`]: 0 at the 97th percentile of all moments, 1 at the 99.5th.
pub type Place = [f32; PLACE];

/// Whether `details` ([`Table::details`]) has enough of people or music in it for
/// [`tell_apart`] to change it.
pub fn has_talk_or_music(details: &[f32; DETAILS]) -> bool {
    details[MUSIC] + details[PEOPLE] >= 0.1
        || details[TALKING_MARK] > 0.0
        || details[MUSIC_MARK] > 0.0
}

/// `details` with people and music told apart by another network
/// (`sound_models::SoundModel::Players`), which is `speech` and `music` sure of them, 0 to
/// 1. BirdNET has one class for all music, and hears it in most talking: in 30 audiobooks
/// the drawing said "music" in 52% of the seconds, and with this in none
/// (`oversample-ipc/examples/talk_music.rs`).
///
/// Only a reading with some of either in it is changed ([`has_talk_or_music`]), so other
/// sounds keep the kind that BirdNET gives them.
pub fn tell_apart(details: &[f32; DETAILS], speech: f32, music: f32) -> [f32; DETAILS] {
    /// People have at least this share where there is speech, also with music behind it.
    const LEAST: f32 = 0.5;
    let mut out = *details;
    if details[..REGIONS].iter().sum::<f32>() <= 0.0 || !has_talk_or_music(details) {
        return out;
    }
    let sure = |x: f32| {
        let x = ((x - 0.3) / 0.3).clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let (speech, music) = (sure(speech), sure(music));
    let (only_speech, only_music) = (speech * (1.0 - music), music * (1.0 - speech));
    let to_people = details[MUSIC] * only_speech - details[PEOPLE] * only_music;
    out[MUSIC] -= to_people;
    out[PEOPLE] += to_people;
    out[MUSIC_MARK] *= 1.0 - only_speech;
    out[TALKING_MARK] *= 1.0 - only_music;
    let least = LEAST * speech;
    let sum: f32 = out[..REGIONS].iter().sum();
    let others = sum - out[PEOPLE];
    if out[PEOPLE] < least && others > 0.0 {
        let less = (sum - least).max(0.0) / others;
        out[..REGIONS].iter_mut().for_each(|w| *w *= less);
        out[PEOPLE] = least;
    }
    out
}

/// The regions of a moment without BirdNET, from the tags of the network for voices and
/// instruments (`sound_models::TAGS`, `tag` gives one of them, 0 to 1). It has no traits,
/// movement or marks. Birds are "animal calls", because the tags don't say whether there are
/// many. The kind of line is the one that BirdNET chooses for most of speech, music, single
/// birds, insects, frogs, rain and cars, and often [`QUIET`] for faint sounds.
pub fn from_tags(tag: impl Fn(&str) -> f32) -> [f32; DETAILS] {
    let most = |names: &[&str]| names.iter().map(|n| tag(n)).fold(0.0, f32::max);
    // From "Rain" on, 0.5 is the level from which a tag counts as heard.
    let scaled = |name: &str| ((tag(name) - 0.25) * 2.0).clamp(0.0, 1.0);
    let mut out = [0.0; DETAILS];
    out[0] = tag("Insects");
    // Wind has some of it.
    out[MUSIC] = (most(&["Music", "Singing"]) - 0.15).max(0.0) / 0.85;
    out[2] = tag("Weather").max(scaled("Rain"));
    out[3] = scaled("Thunder");
    out[4] = 0.6 * scaled("Clicks");
    out[5] = tag("Machines").max(0.8 * scaled("Engine"));
    out[7] = most(&["Birds", "Frogs", "Mammals"]);
    out[PEOPLE] = tag("Speech").max(0.8 * scaled("Crowd"));
    // The one that is left when no tag is over it.
    out[QUIET] = 0.2;
    let sum: f32 = out[..REGIONS].iter().sum();
    out[..REGIONS].iter_mut().for_each(|w| *w /= sum);
    out
}

pub struct Table {
    /// Per step, what its position in the window adds whatever the sound,
    /// plus the mean reading: subtracted from it.
    offset: Vec<f32>,
    axes: Vec<f32>,
    centres: [[f32; AXES]; REGIONS],
    /// Each region's mean place, and its traits' directions over their
    /// standard deviations.
    middles: Vec<f32>,
    traits: Vec<f32>,
    /// The two directions that sounds move along most inside a recording,
    /// over their standard deviations.
    moves: Vec<f32>,
    /// The marks' directions, and what is subtracted along each.
    marks: Vec<f32>,
    marks_from: Vec<f32>,
}

fn dot(a: &[f32], b: impl Iterator<Item = f32>) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl Table {
    /// Read `v3-moments.bin`: per block its scale (f32) and its values
    /// (i16, times the scale), little-endian. The blocks are the fields of
    /// [`Table`], in order.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut at = 0;
        let mut block = |len: usize| -> Option<Vec<f32>> {
            let raw = bytes.get(at..at + 4 + 2 * len)?;
            at += 4 + 2 * len;
            let scale = f32::from_le_bytes(raw[..4].try_into().ok()?);
            Some(
                raw[4..]
                    .chunks_exact(2)
                    .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) * scale)
                    .collect(),
            )
        };
        let offset = block(V3_STEPS * V3_EMBEDDING_LEN)?;
        let axes = block(AXES * V3_EMBEDDING_LEN)?;
        let flat = block(REGIONS * AXES)?;
        let middles = block(REGIONS * AXES)?;
        let traits = block(REGIONS * TRAITS * AXES)?;
        let moves = block(2 * AXES)?;
        let marks = block(MARKS.len() * V3_EMBEDDING_LEN)?;
        let marks_from = block(MARKS.len())?;
        if at != bytes.len() {
            return None;
        }
        let mut centres = [[0.0; AXES]; REGIONS];
        for (c, row) in centres.iter_mut().zip(flat.chunks_exact(AXES)) {
            c.copy_from_slice(row);
        }
        Some(Self {
            offset,
            axes,
            centres,
            middles,
            traits,
            moves,
            marks,
            marks_from,
        })
    }

    /// The place of `reading` ([`V3_EMBEDDING_LEN`] values), which is step
    /// `step` of its window. `None` for a reading of no sound (all 0).
    pub fn place(&self, step: usize, reading: &[f32]) -> Option<Place> {
        // The square root keeps the few largest values from deciding
        // everything, and only the direction counts, not the length.
        let length = reading.iter().map(|v| v.max(0.0)).sum::<f32>().sqrt();
        if length < 1e-6 {
            return None;
        }
        let offset = self.offset.chunks_exact(V3_EMBEDDING_LEN).nth(step)?;
        let reading: Vec<f32> = reading
            .iter()
            .zip(offset)
            .map(|(v, o)| v.max(0.0).sqrt() / length - o)
            .collect();
        let mut place = [0.0; PLACE];
        let directions = self.axes.chunks_exact(V3_EMBEDDING_LEN);
        let directions = directions.chain(self.marks.chunks_exact(V3_EMBEDDING_LEN));
        for (p, d) in place.iter_mut().zip(directions) {
            *p = dot(&reading, d.iter().copied());
        }
        for (p, from) in place[AXES..].iter_mut().zip(&self.marks_from) {
            *p -= from;
        }
        Some(place)
    }

    /// Each region's share of `place`, 0 to 1, adding up to 1.
    pub fn regions(&self, place: &Place) -> [f32; REGIONS] {
        let far = self.centres.map(|c| {
            c.iter()
                .zip(place)
                .map(|(a, b)| (a - b) * (a - b))
                .sum::<f32>()
        });
        let nearest = far.iter().copied().fold(f32::INFINITY, f32::min);
        let near = far.map(|d| (-(d - nearest) / SPREAD).exp());
        let sum: f32 = near.iter().sum();
        near.map(|n| n / sum)
    }

    /// What the drawings use of `place`: each region's share, then for each
    /// region its [`TRAITS`] (how the place differs from the region's mean,
    /// in standard deviations), then the place on the two directions of
    /// movement, then how far out it is towards each of [`MARKS`], 0 to
    /// [`FARTHEST`].
    pub fn details(&self, place: &Place) -> [f32; DETAILS] {
        let mut out = [0.0; DETAILS];
        out[..REGIONS].copy_from_slice(&self.regions(place));
        for (i, direction) in self.traits.chunks_exact(AXES).enumerate() {
            let middle = &self.middles[i / TRAITS * AXES..][..AXES];
            out[REGIONS + i] = dot(direction, place.iter().zip(middle).map(|(p, m)| p - m));
        }
        for (i, direction) in self.moves.chunks_exact(AXES).enumerate() {
            out[REGIONS + REGIONS * TRAITS + i] = dot(direction, place.iter().copied());
        }
        for (out, far) in out[FIRST_MARK..].iter_mut().zip(&place[AXES..]) {
            *out = far.clamp(0.0, FARTHEST);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_is_told_from_music() {
        let mut heard = [0.0; DETAILS];
        (heard[MUSIC], heard[PEOPLE], heard[2]) = (0.6, 0.1, 0.3);
        (heard[MUSIC_MARK], heard[TALKING_MARK]) = (0.8, 0.4);
        let sum = |r: &[f32; DETAILS]| r[..REGIONS].iter().sum::<f32>();
        // An audiobook, a song without words, and talking over music.
        let talk = tell_apart(&heard, 0.8, 0.02);
        assert_eq!((talk[MUSIC], talk[MUSIC_MARK]), (0.0, 0.0));
        assert!((talk[PEOPLE] - 0.7).abs() < 1e-6 && talk[TALKING_MARK] == 0.4);
        let tune = tell_apart(&heard, 0.02, 0.8);
        assert!((tune[MUSIC] - 0.7).abs() < 1e-6 && tune[TALKING_MARK] == 0.0);
        let both = tell_apart(&heard, 0.8, 0.8);
        assert_eq!((both[PEOPLE], both[MUSIC_MARK]), (0.5, 0.8));
        assert!(both[MUSIC] > 0.3);
        for r in [talk, tune, both] {
            assert!((sum(&r) - 1.0).abs() < 1e-5, "{}", sum(&r));
        }
        // The network is sure of neither.
        assert_eq!(tell_apart(&heard, 0.2, 0.3), heard);
        // Rain stays rain, and no sound stays no sound.
        let mut rain = [0.0; DETAILS];
        rain[2] = 1.0;
        assert_eq!(tell_apart(&rain, 0.9, 0.0), rain);
        assert_eq!(tell_apart(&[0.0; DETAILS], 0.9, 0.9), [0.0; DETAILS]);
        assert_eq!((MARKS[4], MARKS[6]), ("talking", "music"));
    }

    fn table() -> Table {
        Table::parse(include_bytes!(
            "../../research/latent-decode/v3-moments.bin"
        ))
        .unwrap()
    }

    #[test]
    fn a_region_s_centre_is_mostly_that_region() {
        let t = table();
        for (i, c) in t.centres.iter().enumerate() {
            let mut p: Place = [0.0; PLACE];
            p[..AXES].copy_from_slice(c);
            let r = t.regions(&p);
            assert!((r.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            assert!(r[i] > 0.5, "region {i}: {r:?}");
        }
    }

    #[test]
    fn loudness_does_not_move_a_reading_and_silence_has_no_place() {
        let t = table();
        let reading: Vec<f32> = (0..V3_EMBEDDING_LEN).map(|i| (i % 7) as f32).collect();
        let louder: Vec<f32> = reading.iter().map(|v| v * 4.0).collect();
        let (a, b) = (t.place(4, &reading).unwrap(), t.place(4, &louder).unwrap());
        assert!(a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-4));
        assert!(t.place(4, &vec![0.0; V3_EMBEDDING_LEN]).is_none());
    }

    #[test]
    fn traits_are_0_at_a_region_s_mean_and_1_a_standard_deviation_away() {
        let t = table();
        for r in 0..REGIONS {
            let mut p: Place = [0.0; PLACE];
            p[..AXES].copy_from_slice(&t.middles[r * AXES..][..AXES]);
            let at = REGIONS + r * TRAITS;
            assert!(t.details(&p)[at..][..TRAITS].iter().all(|v| v.abs() < 1e-3));
            // The directions are of length 1 / SD.
            let d = &t.traits[r * TRAITS * AXES..][..AXES];
            let square: f32 = d.iter().map(|v| v * v).sum();
            for (p, d) in p.iter_mut().zip(d) {
                *p += d / square;
            }
            let out = t.details(&p);
            assert!(
                (out[at] - 1.0).abs() < 1e-3 && out[at + 1].abs() < 1e-2,
                "{out:?}"
            );
        }
    }

    #[test]
    fn a_mark_is_0_up_to_its_start_and_grows_along_its_direction() {
        let t = table();
        for (i, from) in t.marks_from.iter().enumerate() {
            // The place of a reading `far` along the mark's direction.
            let d = &t.marks[i * V3_EMBEDDING_LEN..][..V3_EMBEDDING_LEN];
            let square: f32 = d.iter().map(|v| v * v).sum();
            let at = |far: f32| {
                let x: Vec<f32> = d.iter().map(|v| v * (far + from) / square).collect();
                let mut p: Place = [0.0; PLACE];
                p[AXES + i] = dot(&x, d.iter().copied()) - from;
                t.details(&p)[FIRST_MARK + i]
            };
            assert_eq!(at(-1.0), 0.0, "{}", MARKS[i]);
            assert!((at(1.0) - 1.0).abs() < 1e-3, "{}: {}", MARKS[i], at(1.0));
            assert_eq!(at(9.0), FARTHEST);
        }
    }

    /// The table's script and the drawing's have the same marks in the same
    /// order.
    #[test]
    fn the_scripts_have_the_same_marks() {
        let ids = |text: &str, from: &str, to: &str| -> Vec<String> {
            let list = text.split_once(from).unwrap().1.split_once(to).unwrap().0;
            list.lines()
                .filter_map(|l| Some(l.split_once('"')?.1.split_once('"')?.0.to_string()))
                .collect()
        };
        let py = include_str!("../../research/latent-decode/bundle.py");
        assert_eq!(ids(py, "MARKS = {", "\n}"), MARKS);
        let js = include_str!("../../js/line-marks.js");
        assert_eq!(ids(js, "const MARKS = [", "\n  ]"), MARKS);
    }

    #[test]
    fn a_file_of_another_length_is_refused() {
        assert!(Table::parse(&[0; 100]).is_none());
    }

    #[test]
    fn the_tags_give_a_region_and_the_quiet_one_without_any() {
        let top = |tags: &[(&str, f32)]| {
            let of = |name: &str| tags.iter().find(|t| t.0 == name).map_or(0.0, |t| t.1);
            let out = from_tags(of);
            let sum: f32 = out[..REGIONS].iter().sum();
            assert!((sum - 1.0).abs() < 1e-5);
            assert_eq!(out[REGIONS..], [0.0; DETAILS - REGIONS]);
            (0..REGIONS).max_by(|&a, &b| out[a].total_cmp(&out[b]))
        };
        assert_eq!(top(&[]), Some(QUIET));
        assert_eq!(top(&[("Speech", 0.9), ("Music", 0.3)]), Some(PEOPLE));
        assert_eq!(top(&[("Singing", 0.8)]), Some(MUSIC));
        assert_eq!(top(&[("Music", 0.3), ("Thunder", 0.4)]), Some(3));
        assert_eq!(top(&[("Music", 0.3)]), Some(QUIET));
        // Below the level from which it counts as heard.
        assert_eq!(top(&[("Rain", 0.3)]), Some(QUIET));
    }
}
