//! The tests of the Data analysis tab as [`Measure`]s.
//!
//! - [`Tally`]: how often each bit is 1, the levels and the highest sound, for
//!   any part of a file. Its pieces add up, so a long file needs no buffer for
//!   all its samples.
//! - [`Quality`]: wSNR of a part, which needs the part's samples together.
//! - [`FileTests`]: what tells the recorder and the true bit depth. These are
//!   about the file, so the app runs them on its first samples.

use super::audiomoth::{self, AudioMothResult};
use super::bit_analysis::{BitAnalysis, BitTally};
use super::effective_nyquist::{self, EffectiveNyquistResult};
use super::float_grid::{self, FloatGridResult};
use super::level_stats::{LevelAccumulator, LevelStats};
use super::lsb_autocorr::{self, LsbAutocorrResult, LsbVerdict};
use super::pipistrelle::{self, PipistrelleResult};
use super::psd::{Psd, PsdSum};
use super::wsnr::{self, WsnrResult};
use crate::audio::source::ChannelView;
use crate::measure::{Cut, Edges, Measure, Pace, PieceSound, Pieces};
use std::sync::Arc;

/// How the file stores its samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored {
    /// 0 for a lossy file.
    pub bits: u16,
    pub is_float: bool,
}

/// Most samples that [`Quality`] and [`FileTests`] take, since they need them
/// in one buffer: 30 s at 500 kHz, or 5 minutes at 48 kHz. The filters of
/// [`Quality`] need four more buffers of this size.
pub const MOST_SAMPLES_AT_ONCE: u64 = 15_000_000;

/// The samples [`FileTests`] are run on, from a file's start: 30 s, or less for
/// a 32-bit float file with many channels, as there is a buffer for each.
pub fn file_test_samples(stored: Stored, rate: u32, channels: u32) -> u64 {
    /// In all buffers, 256 MB.
    const MOST_IN_ALL: u64 = 64 << 20;
    let buffers = FileTests::views(&stored, ChannelView::Channel(0), channels).len() as u64;
    (30 * u64::from(rate))
        .min(MOST_SAMPLES_AT_ONCE)
        .min(MOST_IN_ALL / buffers.max(1))
}

// ── Counts and levels ───────────────────────────────────────────────────

/// Bits, levels and highest sound of a part.
pub struct Tally;

pub struct TallyPiece {
    bits: BitTally,
    levels: LevelAccumulator,
    spectrum: PsdSum,
}

/// The figures of [`Tally`] for the pieces there are.
pub struct TallyOut {
    pub samples: u64,
    pub bits: BitAnalysis,
    pub levels: Option<LevelStats>,
    pub highest: EffectiveNyquistResult,
}

/// Samples counted between two pauses. A multiple of the 512-sample pieces
/// that the noise floor is measured in.
const RUN: usize = 4_096;

/// Least samples in a piece.
const PIECE: u64 = 1 << 20;

/// Most pieces of a file.
const MOST_PIECES: u64 = 1_024;

/// In a 24-bit file longer than this, the sample values that occur are not
/// collected: each piece could need 2 MB for them, and a file this long has
/// enough different values in any case.
const MOST_24_BIT_VALUES: u64 = 32 * PIECE;

impl Measure for Tally {
    const NAME: &'static str = "data tally";
    type Settings = Stored;
    type Join = ();
    type Piece = TallyPiece;
    type Out = TallyOut;

    fn cut(_: &Stored, _rate: u32, total: u64) -> Cut {
        Cut {
            len: Cut::len_for(PIECE, total, MOST_PIECES),
            lead: 0,
            trail: effective_nyquist::NFFT as u64,
            edges: Edges::Exact,
        }
    }

    async fn piece(
        stored: &Stored,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<TallyPiece> {
        let coverage = stored.bits != 24 || sound.total <= MOST_24_BIT_VALUES;
        let mut bits = BitTally::new(stored.bits, stored.is_float, coverage);
        let mut levels = LevelAccumulator::new();
        for run in sound.own(0).chunks(RUN) {
            bits.push(run);
            levels.push(run);
            pace.rest().await?;
        }
        let spectrum = Psd::piece(&effective_nyquist::NFFT, sound, pace).await?;
        Some(TallyPiece {
            bits,
            levels,
            spectrum,
        })
    }

    fn bytes(piece: &TallyPiece) -> usize {
        piece.bits.bytes() + 512 * 4 + Psd::bytes(&piece.spectrum)
    }

    fn join(stored: &Stored, _: &(), pieces: &Pieces<'_, TallyPiece>) -> TallyOut {
        let mut bits = BitTally::new(stored.bits, stored.is_float, true);
        let mut levels = LevelAccumulator::new();
        for (i, (_, p)) in pieces.pieces.iter().enumerate() {
            if i == 0 {
                bits = p.bits.clone();
            } else {
                bits.add(&p.bits);
            }
            levels.add(&p.levels);
        }
        let samples = levels.samples() as u64;
        let spectrum = Psd::join_sums(
            effective_nyquist::NFFT,
            None,
            pieces.rate,
            pieces.pieces.iter().map(|(_, p)| &p.spectrum),
        );
        TallyOut {
            samples,
            bits: bits.analysis(samples as f64 / f64::from(pieces.rate.max(1))),
            levels: levels.stats(),
            highest: effective_nyquist::of_spectrum(
                &spectrum,
                samples,
                stored.bits,
                stored.is_float,
            ),
        }
    }
}

// ── wSNR ────────────────────────────────────────────────────────────────

/// Weighted signal-to-noise ratio of a part of at most
/// [`MOST_SAMPLES_AT_ONCE`].
pub struct Quality;

/// One piece for the whole sound, so a part is measured at once.
fn in_one(total: u64) -> Cut {
    Cut::exact(total.max(1))
}

impl Measure for Quality {
    const NAME: &'static str = "wsnr";
    type Settings = ();
    type Join = ();
    type Piece = WsnrResult;
    type Out = Option<Arc<WsnrResult>>;

    fn cut(_: &(), _rate: u32, total: u64) -> Cut {
        in_one(total)
    }

    async fn piece(_: &(), sound: &PieceSound<'_>, pace: &impl Pace) -> Option<WsnrResult> {
        wsnr::analyze_wsnr_with(sound.own(0), sound.rate, pace).await
    }

    fn bytes(_: &WsnrResult) -> usize {
        1_024
    }

    fn join(_: &(), _: &(), pieces: &Pieces<'_, WsnrResult>) -> Self::Out {
        pieces.pieces.first().map(|p| p.1.clone())
    }
}

// ── The recorder and the bit depth ──────────────────────────────────────

/// The tests about the recorder and the true bit depth. The first view is the
/// channel they are for. For 32-bit float files all channels are read, for
/// the float step test.
pub struct FileTests;

pub struct FileTestResults {
    pub samples: u64,
    pub bits: BitAnalysis,
    pub low_bits: LsbAutocorrResult,
    pub pipistrelle: PipistrelleResult,
    pub audiomoth: AudioMothResult,
    /// Per channel. Empty for files that are not 32-bit float.
    pub float_steps: Vec<FloatGridResult>,
}

impl Stored {
    fn has_float_steps(self) -> bool {
        self.is_float && self.bits == 32
    }
}

impl Measure for FileTests {
    const NAME: &'static str = "file tests";
    type Settings = Stored;
    type Join = ();
    type Piece = FileTestResults;
    type Out = Option<Arc<FileTestResults>>;

    fn cut(_: &Stored, _rate: u32, total: u64) -> Cut {
        in_one(total)
    }

    fn views(stored: &Stored, view: ChannelView, channels: u32) -> Vec<ChannelView> {
        let all = (0..channels).map(ChannelView::Channel);
        let steps = all.filter(|_| stored.has_float_steps());
        std::iter::once(view).chain(steps).collect()
    }

    async fn piece(
        stored: &Stored,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<FileTestResults> {
        let Stored { bits, is_float } = *stored;
        let samples = sound.own(0);
        let mut tally = BitTally::new(bits, is_float, true);
        for run in samples.chunks(RUN) {
            tally.push(run);
            pace.rest().await?;
        }
        let low_bits =
            lsb_autocorr::analyze_lsb_autocorr_with(samples, bits, is_float, pace).await?;
        let pipistrelle = pipistrelle::detect(samples, sound.rate, bits, is_float);
        pace.rest().await?;
        let zero_padded = matches!(low_bits.verdict, LsbVerdict::ZeroPaddedNBit { .. });
        let audiomoth = audiomoth::detect(samples, sound.rate, bits, is_float, zero_padded);
        let mut float_steps = Vec::new();
        for channel in 1..sound.views.len() {
            let own = sound.own(channel);
            float_steps.push(float_grid::detect_with(own, bits, is_float, pace).await?);
        }
        Some(FileTestResults {
            samples: samples.len() as u64,
            bits: tally.analysis(samples.len() as f64 / f64::from(sound.rate.max(1))),
            low_bits,
            pipistrelle,
            audiomoth,
            float_steps,
        })
    }

    fn bytes(piece: &FileTestResults) -> usize {
        8_192 * (1 + piece.float_steps.len())
    }

    fn join(_: &Stored, _: &(), pieces: &Pieces<'_, FileTestResults>) -> Self::Out {
        pieces.pieces.first().map(|p| p.1.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::testing::{run, run_in_one};

    /// Noise of 16-bit steps with a tone, longer than two pieces.
    fn sound() -> Vec<f32> {
        let mut seed = 3u32;
        (0..(5 * PIECE / 2))
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = ((seed >> 16) as i32 - 32_768) as f32 / 512.0;
                let tone = (i as f32 * 0.7).sin() * 3_000.0;
                (noise + tone).round() / 32_768.0
            })
            .collect()
    }

    const STORED: Stored = Stored {
        bits: 16,
        is_float: false,
    };

    #[test]
    fn the_tally_of_pieces_is_that_of_the_whole() {
        let views = [sound()];
        let total = views[0].len() as u64;
        for span in [(0, total), (300_000, total - 77)] {
            let a = run::<Tally>(&STORED, &(), &views, 384_000, span);
            let b = run_in_one::<Tally>(&STORED, &(), &views, 384_000, span);
            assert_eq!(a.samples, span.1 - span.0);
            assert_eq!(a.samples, b.samples);
            assert_eq!(a.bits.positive_counts, b.bits.positive_counts);
            assert_eq!(a.bits.negative_counts, b.bits.negative_counts);
            assert_eq!(a.bits.zero_total, b.bits.zero_total);
            assert_eq!(a.bits.summary, b.bits.summary);
            let values = |t: &TallyOut| t.bits.value_coverage.as_ref().map(|v| v.unique_count);
            assert_eq!(values(&a), values(&b));
            let (la, lb) = (a.levels.unwrap(), b.levels.unwrap());
            assert_eq!((la.min, la.max), (lb.min, lb.max));
            assert_eq!((la.at_min, la.at_max), (lb.at_min, lb.at_max));
            assert!((la.rms - lb.rms).abs() < 1e-9 && (la.dc - lb.dc).abs() < 1e-9);
            assert_eq!(a.highest.verdict, b.highest.verdict);
        }
    }

    #[test]
    fn a_tally_is_what_the_tests_say_of_the_same_samples() {
        let samples = sound();
        let part = &samples[300_000..900_000];
        let views = [samples.clone()];
        let t = run::<Tally>(&STORED, &(), &views, 384_000, (300_000, 900_000));
        let bits = super::super::bit_analysis::analyze_bits(part, 16, false, 600.0 / 384.0);
        assert_eq!(t.bits.positive_counts, bits.positive_counts);
        assert_eq!(t.bits.effective_bits, bits.effective_bits);
        assert_eq!(t.levels, LevelStats::measure(part));
        let highest = effective_nyquist::detect(part, 384_000, 16, false);
        assert_eq!(t.highest.effective_hz, highest.effective_hz);
    }

    #[test]
    fn the_file_tests_fit_in_memory() {
        let float = Stored {
            bits: 32,
            is_float: true,
        };
        assert_eq!(file_test_samples(STORED, 384_000, 64), 11_520_000);
        assert_eq!(file_test_samples(float, 48_000, 2), 1_440_000);
        let many = file_test_samples(float, 192_000, 64);
        assert!(many * 65 * 4 <= 256 << 20 && many > 500_000);
    }

    #[test]
    fn a_float_file_has_its_steps_for_each_channel() {
        let stored = Stored {
            bits: 32,
            is_float: true,
        };
        let asked = FileTests::views(&stored, ChannelView::Channel(1), 2);
        assert_eq!(
            asked,
            [1, 0, 1].map(ChannelView::Channel).to_vec(),
            "the channel of the other tests, then all of them"
        );
        assert_eq!(
            FileTests::views(&STORED, ChannelView::Channel(1), 2).len(),
            1
        );
        let one: Vec<f32> = sound()[..96_000].to_vec();
        let views = [one.clone(), one.clone(), one];
        let r = run::<FileTests>(&stored, &(), &views, 96_000, (0, 96_000)).unwrap();
        assert_eq!(r.float_steps.len(), 2);
        assert_eq!(r.samples, 96_000);
    }

    #[test]
    fn wsnr_of_a_part_is_that_of_its_samples() {
        let samples: Vec<f32> = sound()[..144_000].to_vec();
        let part = wsnr::analyze_wsnr(&samples[24_000..120_000], 48_000);
        let q = run::<Quality>(&(), &(), &[samples], 48_000, (24_000, 120_000)).unwrap();
        assert_eq!(format!("{q:?}"), format!("{part:?}"));
    }
}
