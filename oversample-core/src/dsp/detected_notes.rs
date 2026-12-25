//! Musical notes from the readings of Basic Pitch, a small network
//! (`oversample_ipc::sound_models`): for every 11.6 ms, how sure it is that
//! each of a piano's 88 notes sounds, and that each of them starts.
//!
//! A note begins at a peak of its start reading and lasts until its other
//! reading stays low. On made music with known notes, 71% of the notes that
//! are [`Detected::SURE`] are right (pitch, and start within 200 ms), and 72%
//! of the played notes are found. Choirs and slow strings are the worst: their
//! notes have no clear start (`research/small-models/README.md`).

use crate::measure::Span;
use std::sync::Arc;

/// Notes in a reading, and the MIDI number of the lowest: A0.
pub const NOTES: usize = 88;
pub const LOWEST: usize = 21;

/// A start reading this high begins a note.
const START: u8 = byte(0.5);
/// A note lasts while its reading is this high.
const HELD: u8 = byte(0.3);
/// It is over when the reading has been lower for this many frames (128 ms).
const GAP: usize = 11;
/// Shorter ones are left out (frames; 58 ms).
const LEAST: usize = 5;

const fn byte(x: f32) -> u8 {
    (x * 255.0 + 0.5) as u8
}

/// The readings of one piece of a sound, [`NOTES`] values for each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NoteReadings {
    held: Vec<u8>,
    starts: Vec<u8>,
}

impl NoteReadings {
    /// From the network's numbers: for each frame [`NOTES`] of how sure it is
    /// that a note sounds, then as many that it starts.
    pub fn new(readings: &[f32]) -> Self {
        let mut out = Self::default();
        for frame in readings.chunks_exact(2 * NOTES) {
            let (held, starts) = frame.split_at(NOTES);
            out.held.extend(held.iter().map(|x| byte(x.clamp(0.0, 1.0))));
            out.starts.extend(starts.iter().map(|x| byte(x.clamp(0.0, 1.0))));
        }
        out
    }

    pub fn frames(&self) -> usize {
        self.held.len() / NOTES
    }

    pub fn bytes(&self) -> usize {
        self.held.len() + self.starts.len()
    }
}

/// A note that was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detected {
    /// 60 is middle C, 69 is A4.
    pub midi: u8,
    pub start_s: f64,
    pub end_s: f64,
    /// How sure the network is of the start, 0.5 to 1.
    pub sure: f32,
}

impl Detected {
    /// From this much of [`Detected::sure`] on, a note is more often right
    /// than wrong.
    pub const SURE: f32 = 0.6;
}

/// The notes in pieces of a sound at `rate`, by their start. The pieces are in
/// time order. `per_second`: frames a second. A note that goes over the border of
/// two pieces is one note. One that began before the first piece is missing.
pub fn notes_in(pieces: &[(Span, Arc<NoteReadings>)], rate: u32, per_second: f64) -> Vec<Detected> {
    let mut out = Vec::new();
    let mut rest = pieces;
    while let Some(((first, _), _)) = rest.split_first() {
        let together = 1 + rest.windows(2).take_while(|w| w[0].0.end == w[1].0.start).count();
        let (run, after) = rest.split_at(together);
        let from_s = first.start as f64 / f64::from(rate.max(1));
        let held = run.iter().flat_map(|(_, r)| r.held.iter().copied()).collect();
        let starts: Vec<u8> = run.iter().flat_map(|(_, r)| r.starts.iter().copied()).collect();
        find(held, &starts, |frame, end, midi, sure| {
            out.push(Detected {
                midi,
                start_s: from_s + frame as f64 / per_second,
                end_s: from_s + end as f64 / per_second,
                sure,
            });
        });
        rest = after;
    }
    out.sort_by(by_start);
    out
}

/// The notes in sound that goes on coming in, from the microphone. Readings are
/// added as they are made, and the notes among the newest ones are found again.
#[derive(Clone, Debug)]
pub struct GrowingNotes {
    /// Readings a second.
    per_second: f64,
    /// The newest readings, and the number of the first of them.
    kept: NoteReadings,
    first: usize,
    /// Notes that start before this reading are not looked for again.
    settled: usize,
    /// By their start.
    notes: Vec<Detected>,
}

impl GrowingNotes {
    /// Readings kept, s. A note that is held longer ends here.
    const KEPT_S: f64 = 20.0;
    /// Of the readings kept, the first ones are there only for the notes that began
    /// before the others: a start can't be told from its last half.
    const EDGE_S: f64 = 1.0;

    pub fn new(per_second: f64) -> Self {
        Self {
            per_second,
            kept: NoteReadings::default(),
            first: 0,
            settled: 0,
            notes: Vec::new(),
        }
    }

    /// The number of the reading to add next. 0 before there are any.
    pub fn next(&self) -> usize {
        self.first + self.kept.frames()
    }

    /// Adds readings, of which the first is number `from`. If some are missing before
    /// it, the notes that were held end there.
    pub fn add(&mut self, from: usize, mut new: NoteReadings) {
        if from != self.next() {
            self.kept = NoteReadings::default();
            self.first = from;
            self.settled = from;
        }
        self.kept.held.append(&mut new.held);
        self.kept.starts.append(&mut new.starts);
        let (first, settled) = (self.first, self.settled);
        let time = |frame: usize| (first + frame) as f64 / self.per_second;
        let settled_s = settled as f64 / self.per_second;
        let notes = &mut self.notes;
        notes.retain(|n| n.start_s < settled_s);
        let before = notes.len();
        find(self.kept.held.clone(), &self.kept.starts, |frame, end, midi, sure| {
            if first + frame >= settled {
                notes.push(Detected {
                    midi,
                    start_s: time(frame),
                    end_s: time(end),
                    sure,
                });
            }
        });
        self.notes[before..].sort_by(by_start);
        let readings = |s: f64| (s * self.per_second) as usize;
        let extra = self.kept.frames().saturating_sub(readings(Self::KEPT_S));
        // Not at each call.
        if extra > readings(1.0) {
            self.kept.held.drain(..extra * NOTES);
            self.kept.starts.drain(..extra * NOTES);
            self.first += extra;
            self.settled = self.settled.max(self.first + readings(Self::EDGE_S));
        }
    }

    pub fn notes(&self) -> &[Detected] {
        &self.notes
    }

    /// The time up to which there are readings, s.
    pub fn until_s(&self) -> f64 {
        self.next() as f64 / self.per_second
    }
}

fn by_start(a: &Detected, b: &Detected) -> std::cmp::Ordering {
    a.start_s.total_cmp(&b.start_s).then(a.midi.cmp(&b.midi))
}

/// Calls `found` with each note's first frame, the frame after its last, its
/// MIDI number and how sure its start is.
fn find(mut held: Vec<u8>, starts: &[u8], mut found: impl FnMut(usize, usize, u8, f32)) {
    let frames = starts.len() / NOTES;
    let start = |t: usize, n: usize| starts[t * NOTES + n];
    // The last ones first: a note ends where the next one of its pitch begins,
    // and has then taken what is held after that.
    let mut here = Vec::new();
    for t in (1..frames.saturating_sub(1)).rev() {
        here.extend((0..NOTES).filter(|&n| {
            let s = start(t, n);
            s >= START && s > start(t - 1, n) && s >= start(t + 1, n)
        }));
        // The surest first: it takes what its neighbours have.
        here.sort_by_key(|&n| std::cmp::Reverse(start(t, n)));
        for n in here.drain(..) {
            let (mut end, mut low) = (t + 1, 0);
            while end < frames && low < GAP {
                low = if held[end * NOTES + n] < HELD { low + 1 } else { 0 };
                end += 1;
            }
            end -= low;
            if end < t + LEAST {
                continue;
            }
            // Its neighbours are the same sound, a little sharp or flat.
            for k in t..end {
                let row = &mut held[k * NOTES..(k + 1) * NOTES];
                row[n.saturating_sub(1)..(n + 2).min(NOTES)].fill(0);
            }
            found(t, end, (LOWEST + n) as u8, f32::from(start(t, n)) / 255.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 1000;
    const PER_SECOND: f64 = 100.0;

    /// `frames` frames with these notes: first frame, end, MIDI, start reading.
    fn readings(frames: usize, notes: &[(usize, usize, usize, f32)]) -> Vec<f32> {
        let mut r = vec![0.0; frames * 2 * NOTES];
        for &(from, to, midi, sure) in notes {
            for t in from..to {
                r[t * 2 * NOTES + midi - LOWEST] = 0.8;
            }
            r[from * 2 * NOTES + NOTES + midi - LOWEST] = sure;
        }
        r
    }

    fn pieces(r: &[f32], len: usize) -> Vec<(Span, Arc<NoteReadings>)> {
        r.chunks(len * 2 * NOTES)
            .enumerate()
            .map(|(i, c)| {
                let (start, end) = ((i * len * 10) as u64, ((i + 1) * len * 10) as u64);
                let span = Span { start, end, from: start, to: end };
                (span, Arc::new(NoteReadings::new(c)))
            })
            .collect()
    }

    fn found(pieces: &[(Span, Arc<NoteReadings>)]) -> Vec<(u8, i64, i64)> {
        let ms = |s: f64| (s * 1000.0).round() as i64;
        (notes_in(pieces, RATE, PER_SECOND).iter())
            .map(|n| (n.midi, ms(n.start_s), ms(n.end_s)))
            .collect()
    }

    #[test]
    fn notes_have_their_pitch_start_and_end_however_the_sound_is_cut() {
        let r = readings(
            200,
            &[(10, 60, 60, 0.9), (60, 90, 60, 0.7), (30, 140, 69, 0.6), (150, 160, 108, 0.5)],
        );
        let all = [(60, 100, 600), (69, 300, 1400), (60, 600, 900), (108, 1500, 1600)];
        for len in [200, 100, 37] {
            assert_eq!(found(&pieces(&r, len)), all, "{len}");
        }
        assert!((notes_in(&pieces(&r, 50), RATE, PER_SECOND)[0].sure - 0.9).abs() < 0.01);
    }

    #[test]
    fn unsure_starts_and_blips_are_left_out() {
        let r = readings(100, &[(10, 40, 60, 0.4), (50, 53, 64, 0.9)]);
        assert_eq!(found(&pieces(&r, 100)), []);
    }

    #[test]
    fn of_two_neighbours_that_start_together_the_surer_is_the_note() {
        let r = readings(100, &[(10, 40, 60, 0.6), (10, 40, 61, 0.9)]);
        assert_eq!(found(&pieces(&r, 100)), [(61, 100, 400)]);
    }

    /// 60 s with a note every 0.4 s, and one that is held for 5 s now and then.
    fn long() -> Vec<f32> {
        let mut notes: Vec<_> = (0..149)
            .map(|i| (40 * i + 5, 40 * i + 35, 40 + i % 30, 0.6 + (i % 4) as f32 / 10.0))
            .collect();
        notes.extend((0..9).map(|i| (650 * i + 20, 650 * i + 520, 90, 0.9)));
        readings(6000, &notes)
    }

    #[test]
    fn notes_of_growing_sound_are_those_of_the_whole() {
        let r = long();
        let whole = notes_in(&pieces(&r, 6000), RATE, PER_SECOND);
        assert_eq!(whole.len(), 149 + 9);
        for len in [31, 142] {
            let mut g = GrowingNotes::new(PER_SECOND);
            for new in r.chunks(len * 2 * NOTES) {
                g.add(g.next(), NoteReadings::new(new));
                assert!(g.kept.frames() <= 2100 + len);
            }
            assert_eq!(g.notes(), whole, "{len}");
            assert_eq!(g.until_s(), 60.0);
        }
    }

    #[test]
    fn sound_that_was_not_heard_ends_the_notes_before_it() {
        let r = readings(150, &[(10, 140, 60, 0.9), (120, 150, 72, 0.9)]);
        let part = |a: usize, b: usize| NoteReadings::new(&r[a * 2 * NOTES..b * 2 * NOTES]);
        let mut g = GrowingNotes::new(PER_SECOND);
        g.add(0, part(0, 50));
        for at in (100..150).step_by(10) {
            g.add(at, part(at, at + 10));
        }
        let got: Vec<_> = g.notes().iter().map(|n| (n.midi, n.start_s, n.end_s)).collect();
        assert_eq!(got, [(60, 0.1, 0.5), (72, 1.2, 1.5)]);
    }

    #[test]
    fn a_missing_piece_ends_the_notes_before_it() {
        let r = readings(150, &[(10, 140, 60, 0.9)]);
        let mut p = pieces(&r, 50);
        assert_eq!(found(&p), [(60, 100, 1400)]);
        p.remove(1);
        assert_eq!(found(&p), [(60, 100, 500)]);
    }
}
