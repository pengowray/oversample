//! The spectrogram picture of one pulse in the detail of the main view's Dual
//! FFT: the long window and the short one together ([`super::two_size`]).
//!
//! It takes about ten times as long as [`super::pulse_find::picture`], so the
//! app makes it ahead of time where it can, as a [`Measure`] whose pieces it
//! keeps.

use super::column_pool::pool_db_columns;
use super::pulse_find::{Frame, Picture, LOWEST_DB};
use super::two_size::{margin_cols, short_size_for_hop, Advance, TwoSizeColumns, LONG};
use crate::measure::worker::Wire;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces};
use serde::{Deserialize, Serialize};

/// Columns closer than this many samples are all but equal: the short window
/// has 256 samples.
const LEAST_HOP: usize = 16;
/// With columns further apart, a short call could fall between two of them.
/// More are computed then, and joined.
const MOST_HOP: usize = 512;

/// Which picture. The app keeps one for each set of these.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PulsePicture {
    /// The sample at the picture's left edge. Negative when the picture begins
    /// before the sound.
    left: i64,
    /// Samples for each column computed.
    hop: usize,
    /// Columns computed for each column of the picture.
    joined: usize,
    cols: usize,
    rows: usize,
    lo_hz: f64,
    hi_hz: f64,
}

impl PulsePicture {
    /// The picture for `frame`, whose times are from the start of the sound,
    /// with at most about `cols` columns, and `rows` rows. It can go on a
    /// little further than the frame: see [`PulsePicture::frame`].
    pub fn new(frame: Frame, rate: u32, (cols, rows): (usize, usize)) -> Self {
        let rate = f64::from(rate);
        let samples = (frame.span_s * rate).max(1.0);
        let each = samples / cols.max(1) as f64;
        let joined = (each / MOST_HOP as f64).ceil().max(1.0) as usize;
        // Rounded down, so that there are not fewer columns than asked for.
        let hop = ((each / joined as f64) as usize).max(LEAST_HOP);
        Self {
            left: (frame.start_s * rate).round() as i64,
            hop,
            joined,
            cols: (samples / (hop * joined) as f64).ceil() as usize,
            rows: rows.max(1),
            lo_hz: frame.lo_hz,
            hi_hz: frame.hi_hz.max(frame.lo_hz + 1.0),
        }
    }

    /// What the finished picture covers.
    pub fn frame(&self, rate: u32) -> Frame {
        let rate = f64::from(rate);
        Frame {
            start_s: self.left as f64 / rate,
            span_s: (self.cols * self.samples_each()) as f64 / rate,
            lo_hz: self.lo_hz,
            hi_hz: self.hi_hz,
        }
    }

    /// The same picture of a sound that begins at sample `first` of this one.
    pub fn from_sample(self, first: i64) -> Self {
        Self {
            left: self.left - first,
            ..self
        }
    }

    fn samples_each(&self) -> usize {
        self.hop * self.joined
    }

    /// The first sample that the columns read, and how many. The first can be
    /// negative, and the last after the sound's end.
    fn reads(&self) -> (i64, usize) {
        let margin = margin_cols(short_size_for_hop(self.hop), self.hop);
        // Each column's windows are centred on its middle.
        let first = self.left - (margin * self.hop + LONG / 2) as i64 + (self.hop / 2) as i64;
        let columns = self.cols * self.joined + 2 * margin;
        (first, columns * self.hop + LONG)
    }

    /// The part of a sound of `total` samples to measure for it.
    pub fn span(&self, total: u64) -> (u64, u64) {
        let (first, len) = self.reads();
        let end = first + len as i64;
        (
            (first.max(0) as u64).min(total),
            (end.max(0) as u64).min(total),
        )
    }
}

/// [`PulsePicture`] as a measure of its own [`PulsePicture::span`].
pub struct PulsePictures;

impl Measure for PulsePictures {
    const NAME: &'static str = "pulse pictures";
    const WIRE: Option<Wire<Self>> = Some(Wire::short());
    type Settings = PulsePicture;
    type Join = ();
    type Piece = Picture;
    type Out = Option<Picture>;

    fn cut(_: &PulsePicture, _rate: u32, total: u64) -> Cut {
        // All of the span in one piece.
        Cut {
            len: total.max(1),
            lead: 0,
            trail: 0,
            edges: Edges::Exact,
        }
    }

    async fn piece(
        asked: &PulsePicture,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<Picture> {
        // Silence before the sound and after it.
        let (first, len) = asked.reads();
        let mut samples = vec![0.0f32; len];
        let own = sound.own(0);
        let at = (sound.span.start as i64 - first).max(0) as usize;
        let count = own.len().min(len.saturating_sub(at));
        samples[at.min(len)..][..count].copy_from_slice(&own[..count]);
        pace.rest().await?;

        let (hop, rows) = (asked.hop, asked.rows);
        let short = short_size_for_hop(hop);
        let wide = asked.cols * asked.joined;
        let mut columns = TwoSizeColumns::new(
            &samples,
            sound.rate,
            hop,
            short,
            margin_cols(short, hop),
            wide,
        );
        let places = rows_of(asked, sound.rate);
        let mut db = vec![LOWEST_DB; wide * rows];
        let mut x = 0;
        loop {
            match columns.advance() {
                Advance::Column(c) => {
                    for (y, place) in places.iter().enumerate() {
                        db[y * wide + x] = place.level(&c.magnitudes);
                    }
                    x += 1;
                }
                Advance::Working => {}
                Advance::Done => break,
            }
            pace.rest().await?;
        }
        Some(Picture {
            cols: asked.cols,
            rows,
            db: match asked.joined {
                1 => db,
                n => pool_db_columns(&db, wide, n),
            },
        })
    }

    fn bytes(piece: &Picture) -> usize {
        piece.db.capacity() * 4
    }

    fn join(_: &PulsePicture, _: &(), pieces: &Pieces<'_, Picture>) -> Option<Picture> {
        pieces.pieces.first().map(|(_, p)| (**p).clone())
    }
}

/// Where a row of the picture is in the bins of a column.
enum Row {
    /// The strongest of these bins, both included.
    Bins(usize, usize),
    /// Between a bin and the next one.
    Between(usize, f32),
    /// Over half the sample rate.
    None,
}

impl Row {
    fn level(&self, magnitudes: &[f32]) -> f32 {
        let bin = |k: usize| magnitudes.get(k).copied().unwrap_or(0.0);
        let m = match *self {
            Row::Bins(a, b) => (a..=b).map(bin).fold(0.0, f32::max),
            Row::Between(k, f) => bin(k) * (1.0 - f) + bin(k + 1) * f,
            Row::None => 0.0,
        };
        (20.0 * m.max(1e-10).log10()).max(LOWEST_DB)
    }
}

/// From the highest frequency.
fn rows_of(asked: &PulsePicture, rate: u32) -> Vec<Row> {
    let last = LONG / 2;
    let bins_per_hz = LONG as f64 / f64::from(rate);
    let range_hz = asked.hi_hz - asked.lo_hz;
    let edge = |y: usize| (asked.hi_hz - y as f64 / asked.rows as f64 * range_hz) * bins_per_hz;
    (0..asked.rows)
        .map(|y| {
            let (top, bottom) = (edge(y), edge(y + 1));
            if bottom > last as f64 {
                return Row::None;
            }
            let (a, b) = (bottom.ceil().max(0.0) as usize, top.floor() as usize);
            if a <= b {
                Row::Bins(a, b.min(last))
            } else {
                let middle = ((top + bottom) / 2.0).max(0.0);
                Row::Between(middle as usize, middle.fract() as f32)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::pulse_find::measure;
    use crate::measure::testing::run;
    use std::f64::consts::TAU;

    const RATE: u32 = 256_000;

    /// A falling call of 5 ms, from 80 to 40 kHz, that starts at `at_s`.
    fn call(secs: f64, at_s: f64) -> Vec<f32> {
        let rate = f64::from(RATE);
        let mut phase = 0.0;
        (0..(secs * rate) as usize)
            .map(|i| {
                let u = (i as f64 / rate - at_s) / 0.005;
                if !(0.0..1.0).contains(&u) {
                    return 0.0;
                }
                phase += TAU * (80_000.0 - 40_000.0 * u) / rate;
                (phase.sin() * (std::f64::consts::PI * u).sin() * 0.5) as f32
            })
            .collect()
    }

    fn frame(start_s: f64, span_s: f64) -> Frame {
        Frame {
            start_s,
            span_s,
            lo_hz: 20_000.0,
            hi_hz: 100_000.0,
        }
    }

    fn made(sound: &[f32], asked: &PulsePicture) -> Picture {
        let span = asked.span(sound.len() as u64);
        run::<PulsePictures>(asked, &(), &[sound.to_vec()], RATE, span).expect("a picture")
    }

    #[test]
    fn a_call_is_where_it_is_in_the_sound() {
        let sound = call(0.2, 0.1);
        let asked = PulsePicture::new(frame(0.095, 0.02), RATE, (260, 160));
        let pic = made(&sound, &asked);
        assert_eq!(pic.db.len(), pic.cols * pic.rows);
        let covers = asked.frame(RATE);
        assert!((covers.start_s - 0.095).abs() < 1e-5 && covers.span_s >= 0.02);
        let m = measure(&pic, covers, (0.099, 0.106), (20_000.0, 100_000.0));
        // The middle of the call is the loudest.
        assert!((m.peak_hz - 60_000.0).abs() < 4_000.0, "{m:?}");
        assert!(
            (m.start_s - 0.1).abs() < 0.001 && (m.end_s - 0.105).abs() < 0.001,
            "{m:?}"
        );
    }

    #[test]
    fn a_picture_can_begin_before_the_sound() {
        let sound = call(0.05, 0.0);
        let asked = PulsePicture::new(frame(-0.004, 0.02), RATE, (260, 160));
        let pic = made(&sound, &asked);
        let m = measure(&pic, asked.frame(RATE), (0.0, 0.006), (20_000.0, 100_000.0));
        assert!((m.peak_hz - 60_000.0).abs() < 4_000.0, "{m:?}");
        assert!(m.start_s.abs() < 0.001, "{m:?}");
    }

    #[test]
    fn a_long_picture_has_every_short_call() {
        // 2.5 s in 260 columns: each is 10 ms, longer than the call.
        let sound = call(2.6, 1.3);
        let asked = PulsePicture::new(frame(0.0, 2.5), RATE, (260, 160));
        assert!(asked.joined > 1);
        let pic = made(&sound, &asked);
        let m = measure(&pic, asked.frame(RATE), (1.25, 1.35), (20_000.0, 100_000.0));
        assert!(m.peak_db - m.quiet_db > 40.0, "{m:?}");
    }
}
