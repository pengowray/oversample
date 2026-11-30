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
}

impl PolarLevels {
    /// The angle at the middle of bin `index`, in radians.
    pub fn bin_angle(&self, index: usize) -> f32 {
        (index as f32 + 0.5) / self.mean_square.len() as f32 * PI
    }
}

/// Measures the polar level of `left` and `right` in `bins` angle bins. Uses
/// the frames both slices have. Each channel's mean is subtracted first, so a
/// DC offset in one channel does not tilt the result.
///
/// An odd `bins` puts equal channels in the middle of a bin. With an even
/// count they fall on the edge between two bins.
pub fn polar_levels(left: &[f32], right: &[f32], bins: usize) -> PolarLevels {
    let frames = left.len().min(right.len());
    let mut mean_square = vec![0.0f32; bins];
    if frames == 0 || bins == 0 {
        return PolarLevels {
            mean_square,
            correlation: None,
        };
    }
    let (left, right) = (&left[..frames], &right[..frames]);
    let mean_l = (left.iter().map(|&v| v as f64).sum::<f64>() / frames as f64) as f32;
    let mean_r = (right.iter().map(|&v| v as f64).sum::<f64>() / frames as f64) as f32;

    let mut sums = vec![0.0f64; bins];
    let (mut ll, mut rr, mut lr) = (0.0f64, 0.0f64, 0.0f64);
    let scale = bins as f32 / PI;
    for (&l, &r) in left.iter().zip(right) {
        let (l, r) = (l - mean_l, r - mean_r);
        let energy = l * l + r * r;
        if energy == 0.0 {
            continue;
        }
        ll += (l * l) as f64;
        rr += (r * r) as f64;
        lr += (l * r) as f64;
        let (mut x, mut y) = (r - l, l + r);
        if y < 0.0 {
            x = -x;
            y = -y;
        }
        let bin = ((y.atan2(x) * scale) as usize).min(bins - 1);
        sums[bin] += energy as f64;
    }
    for (out, sum) in mean_square.iter_mut().zip(&sums) {
        *out = (sum / frames as f64) as f32;
    }
    let correlation =
        (ll > 0.0 && rr > 0.0).then(|| (lr / (ll * rr).sqrt()).clamp(-1.0, 1.0) as f32);
    PolarLevels {
        mean_square,
        correlation,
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
}
