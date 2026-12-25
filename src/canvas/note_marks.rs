//! The detected notes over the Chromagram: an outline for as long as a note is
//! held, with a thick left edge where it starts. The surer the network is of a
//! note, the stronger its outline.

use crate::dsp::detected_notes::Detected;
use crate::dsp::notes::NOTES;
use oversample_core::canvas::note_picture::{NoteLayout, NoteLook};
use web_sys::CanvasRenderingContext2d;

/// The MIDI number of the lowest note of octave 0, C0.
const C0: usize = 12;
/// Rows lower than this on average have room for the start and a line only (px).
const OUTLINE_FROM_PX: f64 = 6.0;
const START_PX: f64 = 2.0;
/// Fainter than the start, so that the note's own colours stand out.
const LINE: &str = "rgba(255, 255, 255, 0.75)";

/// Which part of the sound is in view.
#[derive(Clone, Copy, Debug)]
pub struct TimeAxis {
    /// Seconds at the left edge.
    pub from_s: f64,
    pub px_per_s: f64,
}

/// The row of a note, counted from the lowest in view.
fn row_of(midi: u8, look: &NoteLook) -> Option<usize> {
    let note = usize::from(midi).checked_sub(C0)?;
    match look.layout {
        NoteLayout::TwelveNotes => Some(note % NOTES),
        NoteLayout::PianoRoll => note
            .checked_sub(look.first_octave * NOTES)
            .filter(|r| *r < look.octaves * NOTES),
    }
}

/// How strongly a note is drawn: 0.3 at the lowest start reading that gives a
/// note, 1 from 0.8 on.
fn strength(sure: f32) -> f64 {
    (0.3 + 0.7 * (f64::from(sure) - 0.5) / 0.3).clamp(0.3, 1.0)
}

/// What is drawn in one row: a note, or notes that sound together there (in
/// "12 notes", from several octaves).
#[derive(Debug, PartialEq)]
struct Mark {
    row: usize,
    start_s: f64,
    end_s: f64,
    /// When each of its notes starts, and how sure the network is of it.
    starts: Vec<(f64, f32)>,
}

impl Mark {
    fn sure(&self) -> f32 {
        self.starts.iter().map(|s| s.1).fold(0.0, f32::max)
    }
}

/// The marks of the notes, which are in order of their starts.
fn marks(look: &NoteLook, notes: &[Detected]) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    for n in notes {
        let Some(row) = row_of(n.midi, look) else {
            continue;
        };
        let last = out.iter_mut().rev().find(|m| m.row == row);
        match last.filter(|m| n.start_s < m.end_s) {
            Some(m) => {
                m.end_s = m.end_s.max(n.end_s);
                m.starts.push((n.start_s, n.sure));
            }
            None => out.push(Mark {
                row,
                start_s: n.start_s,
                end_s: n.end_s,
                starts: vec![(n.start_s, n.sure)],
            }),
        }
    }
    out
}

pub fn draw(
    ctx: &CanvasRenderingContext2d,
    (width, height): (f64, f64),
    look: &NoteLook,
    axis: TimeAxis,
    notes: &[Detected],
) {
    let rows = match look.layout {
        NoteLayout::PianoRoll => look.octaves * NOTES,
        NoteLayout::TwelveNotes => NOTES,
    };
    if rows == 0 {
        return;
    }
    let each = height / rows as f64;
    // The same whole pixels as the keys (`note_keys::draw`).
    let edge = |row: usize| (height - row as f64 * each).round();
    let x_of = |s: f64| ((s - axis.from_s) * axis.px_per_s).round();
    // One kind of mark for all rows, which differ by a pixel in height.
    let outlined = each >= OUTLINE_FROM_PX;
    ctx.save();
    for m in marks(look, notes) {
        let (x, end) = (x_of(m.start_s), x_of(m.end_s));
        if end <= 0.0 || x >= width {
            continue;
        }
        let (top, bottom) = (edge(m.row + 1), edge(m.row));
        let (w, h) = ((end - x).max(START_PX + 1.0), bottom - top);
        ctx.set_global_alpha(strength(m.sure()));
        // Dark under the light line, which would be lost on a bright note.
        if outlined {
            for (line, colour) in [(3.0, "rgba(0, 0, 0, 0.55)"), (1.0, LINE)] {
                ctx.set_line_width(line);
                ctx.set_stroke_style_str(colour);
                ctx.stroke_rect(x + 0.5, top + 0.5, w - 1.0, h - 1.0);
            }
        } else {
            let middle = ((top + bottom) / 2.0).floor();
            ctx.set_fill_style_str("rgba(0, 0, 0, 0.55)");
            ctx.fill_rect(x, middle - 1.0, w, 3.0);
            ctx.set_fill_style_str(LINE);
            ctx.fill_rect(x, middle, w, 1.0);
        }
        ctx.set_fill_style_str("#fff");
        for (start, sure) in m.starts {
            ctx.set_global_alpha(strength(sure));
            ctx.fill_rect(x_of(start), top, START_PX, h.max(3.0));
        }
    }
    ctx.restore();
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::canvas::note_picture::NoteColours;

    fn look(layout: NoteLayout) -> NoteLook {
        NoteLook {
            layout,
            colours: NoteColours::Name,
            first_octave: 3,
            octaves: 2,
            cents: 0.0,
            floor_db: -35.0,
            gamma: 1.0,
            overtones_db: 0.0,
        }
    }

    #[test]
    fn a_note_is_in_the_row_of_its_name() {
        // A4 is 69: the 10th of the second octave from C3.
        let (roll, twelve) = (look(NoteLayout::PianoRoll), look(NoteLayout::TwelveNotes));
        assert_eq!(row_of(69, &roll), Some(21));
        assert_eq!(row_of(69, &twelve), Some(9));
        assert_eq!((row_of(47, &roll), row_of(72, &roll)), (None, None));
        assert_eq!((row_of(48, &roll), row_of(71, &roll)), (Some(0), Some(23)));
    }

    #[test]
    fn notes_of_two_octaves_share_a_mark_in_12_notes() {
        let note = |midi, start_s, end_s| Detected {
            midi,
            start_s,
            end_s,
            sure: 0.7,
        };
        let notes = [note(48, 0.0, 1.0), note(60, 0.5, 2.0), note(48, 3.0, 4.0)];
        let twelve = marks(&look(NoteLayout::TwelveNotes), &notes);
        let spans: Vec<_> = (twelve.iter())
            .map(|m| (m.row, m.start_s, m.end_s, m.starts.len()))
            .collect();
        assert_eq!(spans, [(0, 0.0, 2.0, 2), (0, 3.0, 4.0, 1)]);
        assert_eq!(marks(&look(NoteLayout::PianoRoll), &notes).len(), 3);
    }

    #[test]
    fn unsure_notes_are_faint() {
        assert!((strength(0.5) - 0.3).abs() < 1e-6);
        assert!(strength(0.6) > 0.5 && strength(0.9) == 1.0);
    }
}
