//! The piano keys at the left edge of the Chromagram, the line at each C, and
//! which note is at a height in the view.

use crate::dsp::notes::{note_hz, tuned, NOTES, NOTE_NAMES};
use crate::format_units;
use oversample_core::canvas::note_picture::{NoteLayout, NoteLook};
use web_sys::CanvasRenderingContext2d;

/// How wide the keys are (px). The 12 notes have their names on them.
pub fn keys_width(layout: NoteLayout) -> f64 {
    match layout {
        NoteLayout::PianoRoll => 22.0,
        NoteLayout::TwelveNotes => 32.0,
    }
}

/// The white keys of a piano roll have their names when the rows are at least
/// this high (px). The capitals of a 10 px font are 7 px high.
const NAMED_FROM_PX: f64 = 8.5;

/// Octaves from this one up (4.2 kHz) are above a piano's range: their lines
/// have the frequency beside the name.
const FIRST_OCTAVE_IN_KHZ: usize = 8;

const WHITE_KEY: &str = "#b4b4b4";
const BLACK_KEY: &str = "#1d1d1d";

fn is_black(name: usize) -> bool {
    matches!(name, 1 | 3 | 6 | 8 | 10)
}

/// A row of the view for one note.
#[derive(Clone, PartialEq, Debug)]
pub struct NoteAt {
    /// Of the row, from the top of the view (px).
    pub top: f64,
    pub height: f64,
    /// "A4 440 Hz". `None` where the name is on the key.
    pub text: Option<String>,
}

/// The note at `y` px from the top of a view `height` px high.
pub fn note_at(y: f64, height: f64, look: &NoteLook) -> Option<NoteAt> {
    let rows = semitones(look);
    if rows == 0 || height <= 0.0 || !(0.0..height).contains(&y) {
        return None;
    }
    let each = height / rows as f64;
    let row = ((height - y) / each).ceil() as usize - 1;
    let name = NOTE_NAMES[row % NOTES];
    let text = match look.layout {
        NoteLayout::TwelveNotes => None,
        NoteLayout::PianoRoll => {
            let note = look.first_octave * NOTES + row;
            let hz = (note_hz(note as f64) * tuned(look.cents)).round() as i64;
            let hz = if hz < 1000 {
                format!("{hz}\u{a0}Hz")
            } else {
                format_units::khz(hz, 2)
            };
            Some(format!("{name}{} {hz}", note / NOTES))
        }
    };
    Some(NoteAt {
        top: height - (row + 1) as f64 * each,
        height: each,
        text,
    })
}

fn semitones(look: &NoteLook) -> usize {
    match look.layout {
        NoteLayout::PianoRoll => look.octaves * NOTES,
        NoteLayout::TwelveNotes => NOTES,
    }
}

/// The name on a white key, with the octave's number for a C. `None` for black
/// keys and when there is no room.
fn name_on_key(row: usize, each: f64, look: &NoteLook) -> Option<String> {
    let name = row % NOTES;
    if look.layout != NoteLayout::PianoRoll || each < NAMED_FROM_PX || is_black(name) {
        return None;
    }
    let name = NOTE_NAMES[name];
    Some(if row.is_multiple_of(NOTES) {
        format!("{name}{}", look.first_octave + row / NOTES)
    } else {
        name.to_string()
    })
}

/// The text beside the key of a C: its name, unless that is on the key, and
/// the frequency where that says more than the name.
fn text_beside(octave: usize, named: bool, cents: f32) -> Option<String> {
    let name = (!named).then(|| format!("C{octave}"));
    let hz = (octave >= FIRST_OCTAVE_IN_KHZ).then(|| {
        let hz = note_hz((octave * NOTES) as f64) * tuned(cents);
        format_units::khz(hz.round() as i64, 1)
    });
    match (name, hz) {
        (Some(name), Some(hz)) => Some(format!("{name} {hz}")),
        (name, hz) => name.or(hz),
    }
}

/// Draws the keys and lines over the picture.
pub fn draw(ctx: &CanvasRenderingContext2d, width: f64, height: f64, look: &NoteLook) {
    let rows = semitones(look);
    if rows == 0 {
        return;
    }
    let keys = keys_width(look.layout);
    let each = height / rows as f64;
    // The top edge of a row, on whole pixels.
    let edge = |row: usize| (height - row as f64 * each).round();

    // The rows of the black keys are a little lighter, as in a piano roll.
    ctx.set_fill_style_str("rgba(255, 255, 255, 0.045)");
    for row in (0..rows).filter(|r| is_black(r % NOTES)) {
        ctx.fill_rect(keys, edge(row + 1), width, edge(row) - edge(row + 1));
    }

    ctx.set_fill_style_str(WHITE_KEY);
    ctx.fill_rect(0.0, 0.0, keys, height);
    ctx.set_text_baseline("middle");
    for row in 0..rows {
        let name = row % NOTES;
        let (top, bottom) = (edge(row + 1), edge(row));
        if is_black(name) {
            ctx.set_fill_style_str(BLACK_KEY);
            let long = if look.layout == NoteLayout::TwelveNotes {
                keys
            } else {
                keys * 0.6
            };
            ctx.fill_rect(0.0, top, long, bottom - top);
            // Two white keys meet in the middle of the black one.
            ctx.fill_rect(long, ((top + bottom) / 2.0).round(), keys - long, 1.0);
        } else if name == 0 || name == 5 {
            // B and C, E and F have no black key between them.
            ctx.set_fill_style_str(BLACK_KEY);
            ctx.fill_rect(0.0, bottom - 1.0, keys, 1.0);
        }
        if look.layout == NoteLayout::TwelveNotes {
            ctx.set_font("12px sans-serif");
            ctx.set_text_align("center");
            ctx.set_fill_style_str(if is_black(name) { "#ddd" } else { "#111" });
            let _ = ctx.fill_text(NOTE_NAMES[name], keys / 2.0, (top + bottom) / 2.0);
        }
        if let Some(name) = name_on_key(row, each, look) {
            ctx.set_font("10px sans-serif");
            ctx.set_text_align("right");
            ctx.set_fill_style_str("#111");
            let _ = ctx.fill_text(&name, keys - 2.0, (top + bottom) / 2.0);
        }
    }
    if look.layout == NoteLayout::PianoRoll {
        for row in (0..rows).step_by(NOTES) {
            let octave = look.first_octave + row / NOTES;
            let bottom = edge(row);
            if row > 0 {
                ctx.set_fill_style_str("rgba(255, 255, 255, 0.16)");
                ctx.fill_rect(keys, bottom - 1.0, width, 1.0);
            }
            let Some(text) = text_beside(octave, each >= NAMED_FROM_PX, look.cents) else {
                continue;
            };
            ctx.set_font("11px sans-serif");
            ctx.set_text_align("left");
            // A dark edge, because notes are drawn under the name.
            ctx.set_line_width(3.0);
            ctx.set_stroke_style_str("rgba(0, 0, 0, 0.8)");
            let _ = ctx.stroke_text(&text, keys + 5.0, bottom - 8.0);
            ctx.set_fill_style_str("rgba(255, 255, 255, 0.75)");
            let _ = ctx.fill_text(&text, keys + 5.0, bottom - 8.0);
        }
    }
    ctx.set_text_align("start");
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::canvas::note_picture::NoteColours;

    fn look(layout: NoteLayout) -> NoteLook {
        NoteLook {
            layout,
            colours: NoteColours::Name,
            first_octave: 1,
            octaves: 7,
            cents: 0.0,
            floor_db: -35.0,
            gamma: 1.0,
            overtones_db: 0.0,
        }
    }

    #[test]
    fn white_keys_have_names_when_there_is_room() {
        let roll = look(NoteLayout::PianoRoll);
        let names = |each| {
            (0..24)
                .filter_map(|row| name_on_key(row, each, &roll))
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(names(12.0), "C1 D E F G A B C2 D E F G A B");
        assert_eq!(names(7.0), "");
        assert_eq!(name_on_key(0, 40.0, &look(NoteLayout::TwelveNotes)), None);
        assert_eq!(text_beside(4, false, 0.0).as_deref(), Some("C4"));
        assert_eq!(text_beside(4, true, 0.0), None);
        let ultrasonic = |named| text_beside(11, named, 0.0).unwrap();
        assert_eq!(ultrasonic(false), "C11 33.5\u{a0}kHz");
        assert_eq!(ultrasonic(true), "33.5\u{a0}kHz");
    }

    #[test]
    fn heights_have_the_names_of_their_notes() {
        let roll = look(NoteLayout::PianoRoll);
        let text = |y| note_at(y, 840.0, &roll).and_then(|n| n.text);
        // 10 px for each of 84 notes, from C1 at the bottom.
        assert_eq!(text(839.0).as_deref(), Some("C1 33\u{a0}Hz"));
        assert_eq!(text(840.0 - 10.0 * 45.5).as_deref(), Some("A4 440\u{a0}Hz"));
        assert_eq!(text(0.0).as_deref(), Some("B7 3.95\u{a0}kHz"));
        assert_eq!((text(840.0), text(-1.0)), (None, None));
        let sharp = NoteLook {
            cents: 30.0,
            ..roll
        };
        let a4 = note_at(840.0 - 10.0 * 45.5, 840.0, &sharp).unwrap();
        assert_eq!(a4.text.as_deref(), Some("A4 448\u{a0}Hz"));
        let twelve = note_at(839.0, 840.0, &look(NoteLayout::TwelveNotes)).unwrap();
        assert_eq!((twelve.text, twelve.height), (None, 70.0));
    }
}
