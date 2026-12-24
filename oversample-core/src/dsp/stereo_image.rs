//! Polar level of a stereo signal: how much energy arrives from each direction
//! between the two channels, plus the correlation of the channels.
//!
//! Each frame is one point with `x = (R - L) / sqrt(2)` and
//! `y = (L + R) / sqrt(2)`. A point below the horizontal axis is mirrored
//! through the origin, so every point has an angle from 0 to pi:
//!
//! - pi/2 (straight up): L and R are equal
//! - 3pi/4 (up and left): left channel only
//! - pi/4 (up and right): right channel only
//! - 0 or pi (flat): L and R are equal with opposite polarity

use crate::audio::source::{ChannelView, StereoChoice};
use crate::dsp::filters::butterworth_bandpass;
use crate::measure::{Cut, Measure, Pace, PieceSound, Pieces};
use std::f32::consts::PI;

/// Result of [`polar_levels`].
#[derive(Clone, Debug, PartialEq)]
pub struct PolarLevels {
    /// One value per angle bin, from angle 0 (right, opposite polarity) to pi
    /// (left, opposite polarity). Each value is the bin's share of the mean
    /// square of the signal: the sum of `L^2 + R^2` over the frames in the
    /// bin, divided by the number of frames read. The values add up to the
    /// mean of `L^2 + R^2`.
    pub mean_square: Vec<f32>,
    /// Correlation of the two channels, -1 to +1. `None` when either channel
    /// is silent.
    pub correlation: Option<f32>,
    /// Left and right are the same in every frame.
    pub identical: bool,
}

impl PolarLevels {
    /// The angle at the middle of bin `index`, in radians.
    pub fn bin_angle(&self, index: usize) -> f32 {
        (index as f32 + 0.5) / self.mean_square.len() as f32 * PI
    }
}

/// Sums over frames that [`PolarLevels`] is worked out from. The sums of
/// several stretches add up to those of all of them.
#[derive(Clone, Debug, PartialEq)]
pub struct PolarSums {
    frames: u64,
    /// `L^2 + R^2` of the frames in each angle bin.
    bins: Vec<f64>,
    ll: f64,
    rr: f64,
    lr: f64,
    /// Frames in which left and right are not the same.
    different: u64,
}

impl PolarSums {
    pub fn new(bins: usize) -> Self {
        Self {
            frames: 0,
            bins: vec![0.0; bins],
            ll: 0.0,
            rr: 0.0,
            lr: 0.0,
            different: 0,
        }
    }

    /// The mean of each channel, for [`PolarSums::add`].
    pub fn means(left: &[f32], right: &[f32]) -> (f32, f32) {
        let mean = |v: &[f32]| {
            (v.iter().map(|&v| f64::from(v)).sum::<f64>() / v.len().max(1) as f64) as f32
        };
        (mean(left), mean(right))
    }

    /// Adds the frames both slices have, with `means` taken away from them.
    pub fn add(&mut self, left: &[f32], right: &[f32], (mean_l, mean_r): (f32, f32)) {
        let last = self.bins.len().saturating_sub(1);
        if self.bins.is_empty() {
            return;
        }
        let scale = self.bins.len() as f32 / PI;
        self.frames += left.len().min(right.len()) as u64;
        for (&l, &r) in left.iter().zip(right) {
            self.different += u64::from(l != r);
            let (l, r) = (l - mean_l, r - mean_r);
            let energy = l * l + r * r;
            if energy == 0.0 {
                continue;
            }
            self.ll += f64::from(l * l);
            self.rr += f64::from(r * r);
            self.lr += f64::from(l * r);
            let (mut x, mut y) = (r - l, l + r);
            if y < 0.0 {
                x = -x;
                y = -y;
            }
            let bin = ((y.atan2(x) * scale) as usize).min(last);
            self.bins[bin] += f64::from(energy);
        }
    }

    pub fn merge(&mut self, other: &PolarSums) {
        self.frames += other.frames;
        for (a, b) in self.bins.iter_mut().zip(&other.bins) {
            *a += b;
        }
        self.ll += other.ll;
        self.rr += other.rr;
        self.lr += other.lr;
        self.different += other.different;
    }

    pub fn levels(&self) -> PolarLevels {
        let frames = self.frames.max(1) as f64;
        PolarLevels {
            mean_square: self.bins.iter().map(|s| (s / frames) as f32).collect(),
            correlation: (self.ll > 0.0 && self.rr > 0.0)
                .then(|| (self.lr / (self.ll * self.rr).sqrt()).clamp(-1.0, 1.0) as f32),
            identical: self.frames > 0 && self.different == 0,
        }
    }
}

/// Measures the polar level of `left` and `right` in `bins` angle bins. Uses
/// the frames both slices have. Each channel's mean is subtracted first, so a
/// DC offset in one channel does not tilt the result.
///
/// An odd `bins` puts equal channels in the middle of a bin. With an even
/// count they fall on the edge between two bins.
pub fn polar_levels(left: &[f32], right: &[f32], bins: usize) -> PolarLevels {
    let mut sums = PolarSums::new(bins);
    sums.add(left, right, PolarSums::means(left, right));
    sums.levels()
}

/// Settings of [`StereoImage`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StereoSettings {
    pub bins: usize,
    /// Keep only these frequencies, Hz.
    pub band: Option<(f64, f64)>,
}

/// The polar levels of a part: its left and right channel, or of a sound with
/// more channels what the chosen view plays left and right.
pub struct StereoImage;

/// Samples before a piece that the band-pass filter settles on.
const WARM_UP: u64 = 4_096;
/// Frames between two pauses.
const BLOCK: usize = 16_384;

/// The left and the right side of `view` in a sound with `channels` channels.
/// A view that is heard in mono gives the stereo mix.
pub fn sides(view: ChannelView, channels: u32) -> [ChannelView; 2] {
    let choice = match view {
        _ if channels <= 2 => return [ChannelView::Channel(0), ChannelView::Channel(1)],
        ChannelView::Stereo => StereoChoice::Standard,
        ChannelView::Pair(a, b) => StereoChoice::Pair(a, b),
        _ => StereoChoice::Mix,
    };
    [ChannelView::Left(choice), ChannelView::Right(choice)]
}

impl Measure for StereoImage {
    const NAME: &'static str = "stereo image";
    type Settings = StereoSettings;
    type Join = ();
    type Piece = PolarSums;
    type Out = PolarLevels;

    fn cut(s: &StereoSettings, _rate: u32, _total: u64) -> Cut {
        Cut {
            lead: if s.band.is_some() { WARM_UP } else { 0 },
            ..Cut::exact(1 << 18)
        }
    }

    fn views(_: &StereoSettings, view: ChannelView, channels: u32) -> Vec<ChannelView> {
        sides(view, channels).to_vec()
    }

    async fn piece(
        s: &StereoSettings,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> Option<PolarSums> {
        let mut own = [Vec::new(), Vec::new()];
        for (i, own) in own.iter_mut().enumerate() {
            *own = match s.band {
                Some((low, high)) => {
                    let mut all = butterworth_bandpass(&sound.views[i], sound.rate, low, high);
                    let skip = (sound.span.start - sound.span.from) as usize;
                    all.drain(..skip.min(all.len()));
                    all
                }
                None => sound.own(i).to_vec(),
            };
            pace.rest().await?;
        }
        let [left, right] = own;
        let means = PolarSums::means(&left, &right);
        let mut sums = PolarSums::new(s.bins);
        for (l, r) in left.chunks(BLOCK).zip(right.chunks(BLOCK)) {
            sums.add(l, r, means);
            pace.rest().await?;
        }
        Some(sums)
    }

    fn bytes(piece: &PolarSums) -> usize {
        std::mem::size_of::<PolarSums>() + piece.bins.len() * 8
    }

    fn join(s: &StereoSettings, _: &(), pieces: &Pieces<'_, PolarSums>) -> PolarLevels {
        let mut all = PolarSums::new(s.bins);
        for (_, p) in pieces.pieces {
            all.merge(p);
        }
        all.levels()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINS: usize = 91;

    fn tone(len: usize) -> Vec<f32> {
        (0..len).map(|i| (i as f32 * 0.37).sin() * 0.5).collect()
    }

    /// The angle of the bin holding the most energy, in degrees.
    fn loudest_angle_deg(levels: &PolarLevels) -> f32 {
        let index = levels
            .mean_square
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        levels.bin_angle(index).to_degrees()
    }

    #[test]
    fn equal_channels_point_straight_up() {
        let t = tone(4096);
        let levels = polar_levels(&t, &t, BINS);
        assert!((loudest_angle_deg(&levels) - 90.0).abs() < 1.0);
        assert!(levels.correlation.unwrap() > 0.999);
        assert!(levels.identical);
    }

    #[test]
    fn one_different_frame_is_not_identical() {
        let t = tone(4096);
        let mut other = t.clone();
        other[2000] += 1.0 / 32_768.0;
        let levels = polar_levels(&t, &other, BINS);
        assert!(levels.correlation.unwrap() > 0.9999);
        assert!(!levels.identical);
    }

    #[test]
    fn left_only_points_up_and_left() {
        let t = tone(4096);
        let silent = vec![0.0; t.len()];
        let levels = polar_levels(&t, &silent, BINS);
        assert!((loudest_angle_deg(&levels) - 135.0).abs() < 1.5);
        assert_eq!(levels.correlation, None);
    }

    #[test]
    fn right_only_points_up_and_right() {
        let t = tone(4096);
        let silent = vec![0.0; t.len()];
        let levels = polar_levels(&silent, &t, BINS);
        assert!((loudest_angle_deg(&levels) - 45.0).abs() < 1.5);
    }

    #[test]
    fn opposite_polarity_lies_flat() {
        let t = tone(4096);
        let inverted: Vec<f32> = t.iter().map(|v| -v).collect();
        let levels = polar_levels(&t, &inverted, BINS);
        let angle = loudest_angle_deg(&levels);
        assert!(!(2.0..=178.0).contains(&angle), "angle {angle}");
        assert!(levels.correlation.unwrap() < -0.999);
    }

    #[test]
    fn bins_add_up_to_the_mean_square() {
        let l = tone(4096);
        let r: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.11).cos() * 0.2).collect();
        let levels = polar_levels(&l, &r, BINS);
        let total: f32 = levels.mean_square.iter().sum();
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        let (ml, mr) = (mean(&l), mean(&r));
        let expected = l
            .iter()
            .zip(&r)
            .map(|(a, b)| (a - ml).powi(2) + (b - mr).powi(2))
            .sum::<f32>()
            / l.len() as f32;
        assert!((total - expected).abs() < expected * 1e-3);
    }

    #[test]
    fn dc_offset_in_one_channel_does_not_tilt_the_result() {
        let t = tone(4096);
        let offset: Vec<f32> = t.iter().map(|v| v + 0.3).collect();
        let levels = polar_levels(&t, &offset, BINS);
        assert!((loudest_angle_deg(&levels) - 90.0).abs() < 1.0);
    }

    #[test]
    fn empty_input_gives_no_levels() {
        let levels = polar_levels(&[], &[], BINS);
        assert!(levels.mean_square.iter().all(|&v| v == 0.0));
        assert_eq!(levels.correlation, None);
    }

    #[test]
    fn a_part_is_the_same_in_pieces() {
        use crate::measure::testing::{run, run_in_one};
        let rate = 192_000;
        let wave = |f: f32, len: u32| -> Vec<f32> {
            (0..len)
                .map(|i| (i as f32 * f / rate as f32 * std::f32::consts::TAU).sin())
                .collect()
        };
        let len = 700_000;
        // 30 kHz at the left, 60 kHz in both.
        let (low, high) = (wave(30_000.0, len), wave(60_000.0, len));
        let left: Vec<f32> = low
            .iter()
            .zip(&high)
            .map(|(a, b)| a * 0.5 + b * 0.2)
            .collect();
        let right: Vec<f32> = high.iter().map(|b| b * 0.2).collect();
        let views = [left, right];
        for band in [None, Some((20_000.0, 40_000.0)), Some((50_000.0, 70_000.0))] {
            let s = StereoSettings { bins: BINS, band };
            let part = (150_000, 690_000);
            let a = run::<StereoImage>(&s, &(), &views, rate, part);
            let b = run_in_one::<StereoImage>(&s, &(), &views, rate, part);
            for (x, y) in a.mean_square.iter().zip(&b.mean_square) {
                assert!((x - y).abs() < 1e-3, "{band:?}: {x} {y}");
            }
            let c = (a.correlation.unwrap(), b.correlation.unwrap());
            assert!((c.0 - c.1).abs() < 1e-3, "{band:?}: {c:?}");
        }
        let at = |band| {
            let s = StereoSettings { bins: BINS, band };
            loudest_angle_deg(&run::<StereoImage>(&s, &(), &views, rate, (0, 40_000)))
        };
        assert!((at(Some((20_000.0, 40_000.0))) - 135.0).abs() < 8.0);
        assert!((at(Some((50_000.0, 70_000.0))) - 90.0).abs() < 8.0);
    }
}
