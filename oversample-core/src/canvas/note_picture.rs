//! The colours of the Chromagram view, from the note levels of
//! [`crate::dsp::notes`].

use crate::canvas::colors::oklch_rgb;
use crate::dsp::notes::{NOTES, ROWS_PER_NOTE, ROWS_PER_OCTAVE, SILENT_DB};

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
    /// Below 0. A level this far under the loudest is black.
    pub floor_db: f32,
    pub gamma: f32,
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

/// The RGBA picture of `cols` columns of levels, laid out as
/// `NoteRun::into_picture` returns them. `loudest` has the level for each
/// column that gets the full brightness.
pub fn note_picture(levels: &[f32], cols: usize, loudest: &[f32], look: &NoteLook) -> Vec<u8> {
    let mut out = vec![0u8; look.rows() * cols * 4];
    if cols == 0 {
        return out;
    }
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
            octaves: 2,
            floor_db: -40.0,
            gamma: 1.0,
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
    fn the_floor_is_black() {
        let look = look(NoteLayout::PianoRoll);
        let shown =
            |level| !lit(&note_picture(&one_note(20, level), 1, &[-10.0], &look)).is_empty();
        assert!(shown(-45.0) && !shown(-50.0));
    }
}
