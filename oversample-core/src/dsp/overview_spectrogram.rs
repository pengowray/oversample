//! The whole-file Spectrogram overview of a long file: about 1024 short
//! spectra spread evenly over the file, mapped to a greyscale image.
//!
//! Column `c` is the spectrum of the [`OVERVIEW_FFT`] mono-mix samples from
//! frame `c * hop`, with the file's display DC offset removed. The samples
//! can be added in pieces from the start of the file to its end
//! ([`OverviewColumns::push`]), so the columns can be computed while the file
//! is read for other reasons, and the image of the part read so far can be
//! drawn at any time.

use crate::canvas::colors::{dbfs_to_greyscale, magnitude_to_db};
use crate::dsp::dc_offset::subtract_dc;
use crate::dsp::depth_range::max_display_range_db;
use crate::dsp::fft::compute_stft_columns;
use crate::dsp::spectrum_level::{auto_range_db, full_scale_db, noise_floor_dbfs_by};
use crate::types::PreviewImage;
use std::sync::Arc;

/// Samples in each column's spectrum.
pub const OVERVIEW_FFT: usize = 512;
/// Columns aimed for across the whole file.
const TARGET_COLS: usize = 1024;
/// Most rows in the image.
const TARGET_HEIGHT: u32 = 256;

/// Frames between the starts of neighbouring columns for a file of
/// `total` frames.
pub fn overview_hop(total: u64) -> usize {
    (total as usize / TARGET_COLS).max(OVERVIEW_FFT)
}

/// Columns for a file of `total` frames: one for each window of
/// [`OVERVIEW_FFT`] frames that fits in the file. 0 for a file shorter than
/// one window.
pub fn overview_column_count(total: u64) -> usize {
    let total = total as usize;
    if total < OVERVIEW_FFT {
        return 0;
    }
    (total - OVERVIEW_FFT) / overview_hop(total as u64) + 1
}

/// The spectrum of one column's window.
pub fn overview_column(window: &[f32], dc: f32, sample_rate: u32) -> Vec<f32> {
    let mut samples = window.to_vec();
    subtract_dc(&mut samples, dc);
    compute_stft_columns(&samples, sample_rate, OVERVIEW_FFT, OVERVIEW_FFT, 0, 1)
        .into_iter()
        .next()
        .map(|c| c.magnitudes)
        .unwrap_or_else(|| vec![0.0; OVERVIEW_FFT / 2 + 1])
}

/// The overview image of columns `mags` (the first of a file's `cols`), with
/// the brightness range set from their own noise floor and the file's bit
/// depth ([`overview_range_db`]). Pixel columns for columns not computed yet
/// are left empty (transparent). `None` when nothing above silence has been
/// computed.
pub fn overview_image(
    mags: &[Vec<f32>],
    cols: usize,
    bits_per_sample: u16,
    is_float: bool,
) -> Option<PreviewImage> {
    let range = overview_range_db(mags, bits_per_sample, is_float)?;
    Some(overview_image_in_range(mags, cols, range))
}

/// [`overview_image`], or a black image when the columns are all silent: one
/// channel of a file can be silent when the others are not. `None` when there
/// are no columns.
pub fn overview_image_or_black(
    mags: &[Vec<f32>],
    cols: usize,
    bits_per_sample: u16,
    is_float: bool,
) -> Option<PreviewImage> {
    // Any range gives black for silence.
    const RANGE_DB: f32 = 60.0;
    (!mags.is_empty()).then(|| {
        overview_image(mags, cols, bits_per_sample, is_float)
            .unwrap_or_else(|| overview_image_in_range(mags, cols, RANGE_DB))
    })
}

/// The brightness range, in dB, for columns `mags`: the Auto range for their
/// own noise floor and the file's bit depth. `None` when they are all silent.
pub fn overview_range_db(mags: &[Vec<f32>], bits_per_sample: u16, is_float: bool) -> Option<f32> {
    let global_max = mags
        .iter()
        .flat_map(|m| m.iter().copied())
        .fold(0.0f32, f32::max);
    if mags.is_empty() || global_max <= 0.0 {
        return None;
    }
    let noise_floor = noise_floor_dbfs_by(mags.len(), mags[0].len(), |c, b| {
        mags[c].get(b).copied().unwrap_or(0.0)
    });
    Some(auto_range_db(
        noise_floor,
        max_display_range_db(bits_per_sample, is_float),
    ))
}

/// The overview image of columns `mags` (the first of a file's `cols`), dBFS
/// mapped to grey down to `range_db` below full scale. `mags` must not be
/// empty.
pub fn overview_image_in_range(mags: &[Vec<f32>], cols: usize, range_db: f32) -> PreviewImage {
    let src_w = cols.max(mags.len());
    let src_h = mags[0].len();
    let out_w = (src_w as u32).min(TARGET_COLS as u32);
    let out_h = (src_h as u32).min(TARGET_HEIGHT);
    let full_scale = full_scale_db(OVERVIEW_FFT);
    let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];
    for x in 0..out_w {
        let src_col = (x as usize * src_w) / out_w as usize;
        let Some(col) = mags.get(src_col.min(src_w - 1)) else {
            // Not computed yet: left empty.
            continue;
        };
        for y in 0..out_h {
            let src_bin = src_h - 1 - ((y as usize * src_h) / out_h as usize).min(src_h - 1);
            let mag = col.get(src_bin).copied().unwrap_or(0.0);
            let grey = dbfs_to_greyscale(magnitude_to_db(mag) - full_scale, range_db);
            let idx = (y * out_w + x) as usize * 4;
            pixels[idx] = grey;
            pixels[idx + 1] = grey;
            pixels[idx + 2] = grey;
            pixels[idx + 3] = 255;
        }
    }
    PreviewImage {
        width: out_w,
        height: out_h,
        pixels: Arc::new(pixels),
    }
}

/// Pixel columns of an image `width` pixels wide whose columns have all been
/// computed, when `done` of the file's `cols` columns have.
pub fn image_columns_done(width: u32, cols: usize, done: usize) -> u32 {
    if done >= cols || cols == 0 {
        return width;
    }
    // Pixel x shows column x * cols / width.
    ((done * width as usize).div_ceil(cols) as u32).min(width)
}

/// The columns of a file's overview, computed as its mono mix is read from
/// start to end.
#[derive(Clone, Debug)]
pub struct OverviewColumns {
    total: u64,
    hop: usize,
    cols: usize,
    sample_rate: u32,
    dc: f32,
    mags: Vec<Vec<f32>>,
    /// Frame of `carry[0]`.
    carry_start: u64,
    /// The last samples added, up to one window less one sample. A column
    /// whose window starts in one piece and ends in the next takes its first
    /// samples from here.
    carry: Vec<f32>,
}

impl OverviewColumns {
    /// Columns for a file of `total` frames, read at `sample_rate`, with
    /// display DC offset `dc`. `None` for a file shorter than one window.
    pub fn new(total: u64, sample_rate: u32, dc: f32) -> Option<Self> {
        let cols = overview_column_count(total);
        (cols > 0).then(|| OverviewColumns {
            total,
            hop: overview_hop(total),
            cols,
            sample_rate,
            dc,
            mags: Vec::with_capacity(cols),
            carry_start: 0,
            carry: Vec::new(),
        })
    }

    /// Columns in the whole file.
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Columns computed so far, from the first.
    pub fn done(&self) -> usize {
        self.mags.len()
    }

    pub fn is_complete(&self) -> bool {
        self.mags.len() >= self.cols
    }

    /// Frames of the file these columns are planned for.
    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn set_dc(&mut self, dc: f32) {
        self.dc = dc;
    }

    /// Memory that they take.
    pub fn bytes(&self) -> usize {
        self.mags
            .iter()
            .map(|m| std::mem::size_of_val(&m[..]))
            .sum()
    }

    /// The spectra computed so far.
    pub fn mags(&self) -> &[Vec<f32>] {
        &self.mags
    }

    /// Adds the mono-mix `samples` from frame `start`, the frame after the
    /// last one added. Computes every column whose window ends in them.
    pub fn push(&mut self, start: u64, samples: &[f32]) {
        if start != self.carry_start + self.carry.len() as u64 {
            // The samples kept do not end at `start`, so no window can start
            // in them and end in these.
            self.carry.clear();
            self.carry_start = start;
        }
        let end = start + samples.len() as u64;
        let have_from = self.carry_start;
        while !self.is_complete() {
            let c = self.mags.len();
            let from = (c * self.hop) as u64;
            let to = from + OVERVIEW_FFT as u64;
            if to > end {
                break;
            }
            if from < have_from {
                // Part of the window was not read: drawn as silence.
                self.mags.push(vec![0.0; OVERVIEW_FFT / 2 + 1]);
                continue;
            }
            let column = if from >= start {
                let i = (from - start) as usize;
                overview_column(&samples[i..i + OVERVIEW_FFT], self.dc, self.sample_rate)
            } else {
                let i = (from - self.carry_start) as usize;
                let mut window = Vec::with_capacity(OVERVIEW_FFT);
                window.extend_from_slice(&self.carry[i..]);
                window.extend_from_slice(&samples[..OVERVIEW_FFT - window.len()]);
                overview_column(&window, self.dc, self.sample_rate)
            };
            self.mags.push(column);
        }
        // Keep the last samples, where the next column's window can start.
        let keep = OVERVIEW_FFT - 1;
        if samples.len() >= keep {
            self.carry.clear();
            self.carry
                .extend_from_slice(&samples[samples.len() - keep..]);
        } else {
            self.carry.extend_from_slice(samples);
            let excess = self.carry.len().saturating_sub(keep);
            self.carry.drain(..excess);
        }
        self.carry_start = end - self.carry.len() as u64;
    }

    /// Frames `[start, start + len)` could not be read: columns whose
    /// windows include any of them are drawn as silence.
    pub fn gap(&mut self, start: u64, len: u64) {
        if len == 0 {
            return;
        }
        let end = start + len;
        self.carry.clear();
        self.carry_start = end;
        while !self.is_complete() {
            let from = (self.mags.len() * self.hop) as u64;
            if from + OVERVIEW_FFT as u64 > end {
                break;
            }
            self.mags.push(vec![0.0; OVERVIEW_FFT / 2 + 1]);
        }
    }

    /// The reading has reached the end of the file: columns whose windows
    /// run past it (when the file turned out shorter than planned) are drawn
    /// as silence.
    pub fn finish(&mut self) {
        while !self.is_complete() {
            self.mags.push(vec![0.0; OVERVIEW_FFT / 2 + 1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(len: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                0.3 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin() + 0.01
            })
            .collect()
    }

    /// Columns computed straight from the whole file, as the overview of a
    /// file held in memory is.
    fn direct(samples: &[f32], dc: f32) -> Vec<Vec<f32>> {
        let total = samples.len() as u64;
        let hop = overview_hop(total);
        (0..overview_column_count(total))
            .map(|c| overview_column(&samples[c * hop..c * hop + OVERVIEW_FFT], dc, 48_000))
            .collect()
    }

    #[test]
    fn pieces_of_any_size_give_the_same_columns() {
        for total in [511usize, 512, 513, 1_000, 600_001, 1_048_576 + 700] {
            let samples = tone(total);
            let want = direct(&samples, 0.01);
            for piece in [1usize, 300, 511, 512, 4_096, 524_288] {
                let Some(mut cols) = OverviewColumns::new(total as u64, 48_000, 0.01) else {
                    assert!(want.is_empty());
                    continue;
                };
                let mut at = 0;
                while at < total {
                    let n = piece.min(total - at);
                    cols.push(at as u64, &samples[at..at + n]);
                    at += n;
                }
                assert!(cols.is_complete(), "total {total}, piece {piece}");
                assert_eq!(cols.mags(), &want[..], "total {total}, piece {piece}");
            }
        }
    }

    #[test]
    fn a_gap_draws_its_columns_as_silence() {
        let total = 600_000usize;
        let samples = tone(total);
        let want = direct(&samples, 0.0);
        let hop = overview_hop(total as u64);
        let mut cols = OverviewColumns::new(total as u64, 48_000, 0.0).unwrap();
        cols.push(0, &samples[..200_000]);
        cols.gap(200_000, 100_000);
        cols.push(300_000, &samples[300_000..]);
        assert!(cols.is_complete());
        for (c, got) in cols.mags().iter().enumerate() {
            let from = c * hop;
            let to = from + OVERVIEW_FFT;
            if to > 200_000 && from < 300_000 {
                assert!(got.iter().all(|&m| m == 0.0), "column {c}");
            } else {
                assert_eq!(got, &want[c], "column {c}");
            }
        }
    }

    #[test]
    fn the_image_of_part_of_the_file_matches_the_whole_image_there() {
        let total = 2_000_000usize;
        let samples = tone(total);
        let mut cols = OverviewColumns::new(total as u64, 48_000, 0.0).unwrap();
        cols.push(0, &samples[..total / 2]);
        let half: Vec<Vec<f32>> = cols.mags().to_vec();
        cols.push((total / 2) as u64, &samples[total / 2..]);
        let range = overview_range_db(cols.mags(), 16, false).unwrap();
        let whole = overview_image(cols.mags(), cols.cols(), 16, false).unwrap();
        assert_eq!(
            image_columns_done(whole.width, cols.cols(), cols.done()),
            whole.width
        );
        // In the same brightness range, the part read is drawn exactly as in
        // the whole image, and the rest is empty.
        let part = overview_image_in_range(&half, cols.cols(), range);
        let read = image_columns_done(part.width, cols.cols(), half.len());
        assert!(read > 0 && read < part.width);
        assert_eq!((part.width, part.height), (whole.width, whole.height));
        for y in 0..part.height as usize {
            for x in 0..part.width as usize {
                let i = (y * part.width as usize + x) * 4;
                if x < read as usize {
                    assert_eq!(
                        &part.pixels[i..i + 4],
                        &whole.pixels[i..i + 4],
                        "pixel ({x}, {y})"
                    );
                } else {
                    assert_eq!(part.pixels[i + 3], 0, "pixel ({x}, {y})");
                }
            }
        }
    }
}
