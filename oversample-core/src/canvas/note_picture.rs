//! The colours of the Chromagram view, from the note levels of
//! [`crate::dsp::notes`].

use crate::canvas::colors::oklch_rgb;
use crate::dsp::notes::{MUSIC_OCTAVES, NOTES, ROWS_PER_NOTE, ROWS_PER_OCTAVE, SILENT_DB};

/// What the rows of the Chromagram are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoteLayout {
    /// Every note of every octave, from low to high.
    #[default]
    PianoRoll,
    /// The 12 note names. Each shows its loudest octave.
    TwelveNotes,
}

impl NoteLayout {
    pub const ALL: &'static [Self] = &[Self::PianoRoll, Self::TwelveNotes];

    pub fn label(self) -> &'static str {
        match self {
            Self::PianoRoll => "Piano roll",
            Self::TwelveNotes => "12 notes",
        }
    }
}

/// What the colour of a note says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum NoteColours {
    #[default]
    Name,
    Octave,
    /// Only how loud it is.
    Warm,
}

impl NoteColours {
    pub const ALL: &'static [Self] = &[Self::Name, Self::Octave, Self::Warm];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Pitch Class",
            Self::Octave => "Octave",
            Self::Warm => "Warm",
        }
    }
}

/// Everything but the levels that decides how a picture looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteLook {
    pub layout: NoteLayout,
    pub colours: NoteColours,
    pub first_octave: usize,
    pub octaves: usize,
    /// How far the notes are above those with A4 = 440 Hz. The levels were
    /// measured for it; the picture does not depend on it.
    pub cents: f32,
    /// Below 0. A level this far under the loudest is black.
    pub floor_db: f32,
    pub gamma: f32,
    /// 0 or below. Added to the level of a note that can be an overtone of a
    /// louder one ([`dim_overtones`]).
    pub overtones_db: f32,
}

impl NoteLook {
    pub fn rows(&self) -> usize {
        match self.layout {
            NoteLayout::PianoRoll => self.octaves * ROWS_PER_OCTAVE,
            NoteLayout::TwelveNotes => NOTES,
        }
    }
}

/// A loud note also raises the rows beside it, which can belong to the next
/// note name. There it has no peak, and is shown this much darker (dB).
const NOT_THE_PEAK_DB: f32 = 15.0;

/// The overtones that are looked for: 2 to 8 times the frequency.
const OVERTONES: std::ops::RangeInclusive<usize> = 2..=8;
/// A note is dimmed when its level is under one of these below the level of a
/// note it can be an overtone of, by the full amount from the second on (dB).
const OVERTONE_UNDER_DB: (f32, f32) = (4.0, 16.0);

/// `levels` with the notes that can be overtones made darker by up to
/// `by_db` (below 0).
///
/// A played note at the pitch of another one's overtone looks the same and is
/// dimmed too, so they are not removed. In four pieces with known notes, 12 dB
/// raised the part of the light that was on played notes from 0.34 to 0.44 in
/// the mean, and 7 % of the played notes went under 0.3 of the full
/// brightness.
///
/// Only notes of music count as the lower note: the harmonics of a bat's call
/// stay as they are.
fn dim_overtones(levels: &[f32], cols: usize, by_db: f32) -> Vec<f32> {
    let rows = levels.len() / cols;
    // As in `levels`, row 0 is the highest here.
    let first_low = rows.saturating_sub(MUSIC_OCTAVES * ROWS_PER_OCTAVE);
    // The highest level of a row and the two beside it, because an overtone
    // is not always exactly at the pitch of a row.
    let mut near = levels.to_vec();
    for row in first_low..rows {
        for beside in [row.wrapping_sub(1), row + 1] {
            if let Some(beside) = levels
                .get(beside.wrapping_mul(cols)..)
                .and_then(|l| l.get(..cols))
            {
                for (n, b) in near[row * cols..][..cols].iter_mut().zip(beside) {
                    *n = n.max(*b);
                }
            }
        }
    }
    let up: Vec<usize> = OVERTONES
        .map(|n| ((n as f32).log2() * ROWS_PER_OCTAVE as f32).round() as usize)
        .collect();
    let mut out = levels.to_vec();
    let mut lower = vec![SILENT_DB; cols];
    for (row, out) in out.chunks_exact_mut(cols).enumerate() {
        lower.fill(SILENT_DB);
        for low in up
            .iter()
            .map(|up| row + up)
            .filter(|low| (first_low..rows).contains(low))
        {
            for (l, n) in lower.iter_mut().zip(&near[low * cols..][..cols]) {
                *l = l.max(*n);
            }
        }
        let (from, full) = OVERTONE_UNDER_DB;
        for (level, lower) in out.iter_mut().zip(&lower) {
            *level += by_db * ((lower - *level - from) / (full - from)).clamp(0.0, 1.0);
        }
    }
    out
}

/// The RGBA picture of `cols` columns of levels, laid out as
/// `NoteRun::into_picture` returns them. `loudest` has the level for each
/// column that gets the full brightness.
pub fn note_picture(levels: &[f32], cols: usize, loudest: &[f32], look: &NoteLook) -> Vec<u8> {
    let mut out = vec![0u8; look.rows() * cols * 4];
    if cols == 0 {
        return out;
    }
    let dimmed;
    let levels = if look.overtones_db < 0.0 {
        dimmed = dim_overtones(levels, cols, look.overtones_db);
        &dimmed
    } else {
        levels
    };
    let all_rows = levels.len() / cols;
    // Row 0 of `levels` is the highest.
    let row_from_lowest = |row: usize| {
        all_rows
            .checked_sub(row + 1)
            .map(|at| &levels[at * cols..][..cols])
    };
    let first = look.first_octave * ROWS_PER_OCTAVE;
    let mut paint = |row: usize, hue: usize, levels: &[f32]| {
        let colours = ramp(look.colours, hue, look.gamma);
        let at = (look.rows() - 1 - row) * cols * 4;
        for ((px, level), top) in out[at..][..cols * 4]
            .chunks_exact_mut(4)
            .zip(levels)
            .zip(loudest)
        {
            let part = 1.0 - (level - top) / look.floor_db;
            px.copy_from_slice(&colours[(part.clamp(0.0, 1.0) * 255.0) as usize]);
        }
    };
    match look.layout {
        NoteLayout::PianoRoll => {
            let silent = vec![SILENT_DB; cols];
            for row in 0..look.rows() {
                let hue = match look.colours {
                    NoteColours::Octave => look.first_octave + row / ROWS_PER_OCTAVE,
                    _ => row / ROWS_PER_NOTE % NOTES,
                };
                paint(row, hue, row_from_lowest(first + row).unwrap_or(&silent));
            }
        }
        NoteLayout::TwelveNotes => {
            for name in 0..NOTES {
                let mut most = vec![SILENT_DB; cols];
                for octave in 0..look.octaves {
                    let note = first + octave * ROWS_PER_OCTAVE + name * ROWS_PER_NOTE;
                    for row in note..note + ROWS_PER_NOTE {
                        let Some(here) = row_from_lowest(row) else {
                            break;
                        };
                        let below = row.checked_sub(1).and_then(row_from_lowest).unwrap_or(here);
                        let above = row_from_lowest(row + 1).unwrap_or(here);
                        for (c, most) in most.iter_mut().enumerate() {
                            let peak = here[c] >= below[c] && here[c] >= above[c];
                            let own = here[c] - if peak { 0.0 } else { NOT_THE_PEAK_DB };
                            *most = most.max(own);
                        }
                    }
                }
                paint(name, name, &most);
            }
        }
    }
    out
}

/// The hue of a note name or octave, in turns. A turn has the 12 names, so
/// neighbouring notes have neighbouring colours and a note has the same colour
/// in every octave.
fn hue_turns(hue: usize) -> f32 {
    // C is red.
    0.07 + (hue % NOTES) as f32 / NOTES as f32
}

/// The colour of a note's name, for labels.
pub fn note_colour(name: usize) -> [u8; 3] {
    oklch_rgb(0.8, 0.13, hue_turns(name))
}

/// The colours from black to the loudest. All hues have the same lightness, so
/// a blue note does not look quieter than a yellow one.
fn ramp(colours: NoteColours, hue: usize, gamma: f32) -> [[u8; 4]; 256] {
    std::array::from_fn(|i| {
        let part = (i as f32 / 255.0).powf(gamma);
        let [r, g, b] = match colours {
            NoteColours::Warm => {
                // Dark red through orange to pale yellow.
                oklch_rgb(
                    0.95 * part,
                    0.17 * (part * (1.25 - part) * 2.4).min(1.0),
                    0.06 + 0.22 * part,
                )
            }
            _ => {
                // The loudest quarter gets paler, so that it stands out.
                let pale = ((part - 0.75) * 4.0).max(0.0);
                oklch_rgb(
                    0.86 * part,
                    0.16 * part.sqrt() * (1.0 - 0.35 * pale),
                    hue_turns(hue),
                )
            }
        };
        [r, g, b, 255]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(layout: NoteLayout) -> NoteLook {
        NoteLook {
            layout,
            colours: NoteColours::Name,
            first_octave: 1,
            cents: 0.0,
            octaves: 2,
            cents: 0.0,
            floor_db: -40.0,
            gamma: 1.0,
            overtones_db: 0.0,
        }
    }

    /// Levels of 4 octaves and 1 column with one note.
    fn one_note(note: usize, level: f32) -> Vec<f32> {
        let mut levels = vec![SILENT_DB; 4 * ROWS_PER_OCTAVE];
        let rows = levels.len();
        levels[rows - 1 - (note * ROWS_PER_NOTE + 1)] = level;
        levels
    }

    fn lit(picture: &[u8]) -> Vec<usize> {
        let px = picture.chunks(4);
        px.enumerate()
            .filter(|(_, p)| p[..3].iter().any(|&v| v > 0))
            .map(|(i, _)| i)
            .collect()
    }

    #[test]
    fn a_piano_roll_has_low_notes_at_the_bottom() {
        let look = look(NoteLayout::PianoRoll);
        // The lowest note in view (C1), and one below the view.
        let picture = note_picture(&one_note(12, -10.0), 1, &[-10.0], &look);
        assert_eq!(lit(&picture), [look.rows() - 2]);
        assert_eq!(
            lit(&note_picture(&one_note(11, -10.0), 1, &[-10.0], &look)),
            []
        );
    }

    #[test]
    fn twelve_notes_join_the_octaves_in_view() {
        let look = look(NoteLayout::TwelveNotes);
        for note in [12 + 9, 24 + 9] {
            let picture = note_picture(&one_note(note, -10.0), 1, &[-10.0], &look);
            assert_eq!(lit(&picture), [NOTES - 1 - 9]);
        }
        assert_eq!(
            lit(&note_picture(&one_note(36 + 9, -10.0), 1, &[-10.0], &look)),
            []
        );
    }

    #[test]
    fn overtones_are_dimmed_and_other_notes_are_not() {
        let dimmed = |first_note: usize, up: usize, under: f32| {
            let mut levels = vec![SILENT_DB; 12 * ROWS_PER_OCTAVE];
            let rows = levels.len();
            levels[rows - 1 - (first_note * ROWS_PER_NOTE + 1)] = -10.0;
            let at = rows - 1 - ((first_note + up) * ROWS_PER_NOTE + 1);
            levels[at] = -10.0 - under;
            let out = dim_overtones(&levels, 1, -12.0);
            assert_eq!(out[rows - 1 - (first_note * ROWS_PER_NOTE + 1)], -10.0);
            out[at] - levels[at]
        };
        // An octave, and an octave and a fifth, above C3.
        assert_eq!((dimmed(36, 12, 20.0), dimmed(36, 19, 20.0)), (-12.0, -12.0));
        // As loud as the lower note, or a third above it.
        assert_eq!((dimmed(36, 12, 0.0), dimmed(36, 4, 20.0)), (0.0, 0.0));
        // Of a call at 17 kHz.
        assert_eq!(dimmed(120, 12, 20.0), 0.0);
    }

    #[test]
    fn the_floor_is_black() {
        let look = look(NoteLayout::PianoRoll);
        let shown =
            |level| !lit(&note_picture(&one_note(20, level), 1, &[-10.0], &look)).is_empty();
        assert!(shown(-45.0) && !shown(-50.0));
    }
}
