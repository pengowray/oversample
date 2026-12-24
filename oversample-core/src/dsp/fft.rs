use crate::audio::source::ChannelView;
use crate::canvas::colors::{dbfs_to_greyscale, magnitude_to_db};
use crate::dsp::depth_range::max_display_range_db;
use crate::dsp::spectrum_level::{
    auto_range_db, fft_size_for_bins, full_scale_db, noise_floor_dbfs,
};
use crate::types::{AudioData, PreviewImage, SpectrogramColumn, SpectrogramData};
use realfft::RealFftPlanner;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

thread_local! {
    static FFT_PLANNER: RefCell<RealFftPlanner<f32>> = RefCell::new(RealFftPlanner::new());
    static HANN_CACHE: RefCell<HashMap<usize, Vec<f32>>> = RefCell::new(HashMap::new());
}

/// Plan (and cache) a forward real FFT of `size` via the shared thread-local
/// planner. Single source of truth — other DSP modules call this instead of
/// each keeping their own `RealFftPlanner`.
pub fn plan_fft_forward(size: usize) -> Arc<dyn realfft::RealToComplex<f32>> {
    FFT_PLANNER.with(|p| p.borrow_mut().plan_fft_forward(size))
}

/// Plan (and cache) an inverse real FFT of `size` via the shared planner.
pub fn plan_fft_inverse(size: usize) -> Arc<dyn realfft::ComplexToReal<f32>> {
    FFT_PLANNER.with(|p| p.borrow_mut().plan_fft_inverse(size))
}

/// Symmetric Hann window of `size`, cached. Single source of truth — other DSP
/// modules call this instead of each keeping their own identical copy + cache.
pub fn hann_window(size: usize) -> Vec<f32> {
    HANN_CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(size)
            .or_insert_with(|| {
                (0..size)
                    .map(|i| {
                        0.5 * (1.0
                            - (2.0 * std::f32::consts::PI * i as f32 / (size - 1) as f32).cos())
                    })
                    .collect()
            })
            .clone()
    })
}

// ── Display columns ─────────────────────────────────────────────────────────
//
// A display column `c` is drawn over samples `c * hop .. (c + 1) * hop`. Its
// window is centred on the middle of that span: it covers samples
// `c * hop + hop / 2 - window / 2 .. c * hop + hop / 2 + window / 2`, with
// zeros where that is before sample 0 or past the end of the recording.
//
// Column `c` exists for every `c` with `c * hop` before the end of the
// recording: `display_column_count(len, hop)`, `ceil(len / hop)` columns, so
// the picture reaches the last sample. The last columns' windows run past the
// end and read zeros there.
//
// Put another way, display column `c` is frame `c` (the frame that starts at
// `c * hop`, as `compute_stft_columns` takes them) of the recording delayed by
// `centre_lead(window, hop)` samples, the delayed copy cut (or padded with
// zeros) to `display_frames_len(len, window, hop)` samples, whose whole frames
// are exactly the display columns. So code that works on frames gets display
// columns when it is given the delayed samples (`DelayedRead`,
// `delayed_copy`).
//
// A window no longer than the hop covers only the middle of its column, or
// (as long as the hop) reaches its ends with weights near 0, since a Hann
// window is near 0 at its own ends, so a click in the rest of the column
// would be drawn dim or not at all. Such a column is made from several
// windows instead, `column_step` samples apart, each centred on its own part
// of the column, joined by `column_pool`'s rule (`ColumnFrames`). Those
// windows are the display columns at the smaller step, so the notes above
// hold for them with the step in place of the hop: the lead is
// `centre_lead(window, step)` and the delayed recording is cut to
// `display_frames_len(len, window, step)`.

/// Samples by which display column `c`'s window starts before `c * hop`:
/// `window / 2 - hop / 2`. Negative when the hop is longer than the window.
pub fn centre_lead(window: usize, hop: usize) -> isize {
    (window / 2) as isize - (hop / 2) as isize
}

/// [`centre_lead`] in original samples for columns computed after display
/// resampling keeps every `m`-th sample: `window` and `hop` are in resampled
/// samples. A multiple of `m`, so the resampled samples stay on the same
/// original samples.
pub fn centre_lead_resampled(window: usize, hop: usize, m: usize) -> isize {
    centre_lead(window, hop) * m.max(1) as isize
}

/// Whole frames a recording of `len` samples holds at `hop` with a
/// `window`-sample window: `(len - window) / hop + 1`, or 0 when it is
/// shorter than a window. The count [`compute_stft_columns`] gives. Display
/// pictures have [`display_column_count`] columns instead.
pub fn stft_column_count(len: usize, window: usize, hop: usize) -> usize {
    if len < window || hop == 0 {
        0
    } else {
        (len - window) / hop + 1
    }
}

/// Display columns of a recording of `len` samples at `hop`: one for every
/// `c` with `c * hop < len`, so `ceil(len / hop)`, whatever the window.
pub fn display_column_count(len: usize, hop: usize) -> usize {
    if hop == 0 {
        0
    } else {
        len.div_ceil(hop)
    }
}

/// Length of the delayed recording (see the notes above) whose whole frames
/// of `window` samples at `hop` are the [`display_column_count`] display
/// columns: `(count - 1) * hop + window`, or 0 when there are none. Longer
/// or shorter than `len` by less than a window.
pub fn display_frames_len(len: usize, window: usize, hop: usize) -> usize {
    match display_column_count(len, hop) {
        0 => 0,
        n => (n - 1) * hop + window,
    }
}

/// [`display_frames_len`] in original samples for frames computed after
/// display resampling keeps every `m`-th sample: `window` and `hop` are in
/// resampled samples, and a display column is `hop * m` original samples.
/// Resampling a delayed recording of this length gives
/// `display_frames_len(.., window, hop)` resampled samples (the first of each
/// `m` is kept).
pub fn display_frames_len_resampled(len: usize, window: usize, hop: usize, m: usize) -> usize {
    let m = m.max(1);
    match display_column_count(len, hop * m) {
        0 => 0,
        n => ((n - 1) * hop + window - 1) * m + 1,
    }
}

/// Samples between the windows that make one display column at `hop` with a
/// `window`-sample window: `hop` when the window is longer than the hop (one
/// window per column), else at most a quarter of the window and a
/// whole fraction of `hop` (`two_size::short_sub_hop`, the step "Dual FFT"
/// takes for its short window, or the largest divisor of `hop` up to a
/// quarter window where that step does not divide it, as with a resampled
/// hop such as 170).
///
/// A quarter window apart, a click anywhere in the column is within an
/// eighth of a window of some window's centre, where a Hann window is above
/// 0.85 (1.4 dB down).
pub fn column_step(window: usize, hop: usize) -> usize {
    let hop = hop.max(1);
    if window > hop {
        return hop;
    }
    let step = super::two_size::short_sub_hop(hop, window);
    if hop % step == 0 {
        return step;
    }
    let quarter = (window / 4).max(1);
    (1..=quarter).rev().find(|d| hop % d == 0).unwrap_or(1)
}

/// How display columns are made from frames: windows of `window` samples,
/// `step` samples apart, and each group of `hop / step` of them joined into
/// one column ([`column_pool::PoolAcc`](super::column_pool::PoolAcc), the
/// rule of `pool_columns`, which keeps a steady tone and noise at their
/// level). With one window per column the frames are the columns.
///
/// The frames are read from the recording delayed by [`ColumnFrames::lead`]
/// and cut to [`ColumnFrames::frames_len`] (see the notes above), so frame
/// `k` is the display column `k` at hop `step`, and column `c` joins frames
/// `c * hop / step ..` of the same delayed recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnFrames {
    pub window: usize,
    /// Samples per display column.
    pub hop: usize,
    /// Samples between frames: a whole fraction of `hop`.
    pub step: usize,
}

impl ColumnFrames {
    /// Display columns at `hop` (see [`column_step`]).
    pub fn new(window: usize, hop: usize) -> Self {
        let hop = hop.max(1);
        ColumnFrames {
            window,
            hop,
            step: column_step(window, hop),
        }
    }

    /// Display columns of `factor` times `base_hop`, made as the zoomed-out
    /// levels make them: the frames of columns at `base_hop`, all joined in
    /// one group per column. With a window at least `base_hop` long that is
    /// one frame per `base_hop`, `factor` frames per column.
    pub fn pooled(window: usize, base_hop: usize, factor: usize) -> Self {
        let base_hop = base_hop.max(1);
        ColumnFrames {
            window,
            hop: base_hop * factor.max(1),
            step: column_step(window, base_hop),
        }
    }

    /// Frames joined into each column.
    pub fn per_column(&self) -> usize {
        self.hop / self.step
    }

    /// Samples the delayed recording starts before the recording, in
    /// original samples when the frames are taken after display resampling
    /// keeps every `m`-th sample (1 for none; `window`, `hop` and `step` are
    /// then in resampled samples). See [`centre_lead_resampled`].
    pub fn lead(&self, m: usize) -> isize {
        centre_lead_resampled(self.window, self.step, m)
    }

    /// Length of the delayed recording, in original samples, for a recording
    /// of `len` samples (see [`display_frames_len_resampled`]). Its frames
    /// make the [`display_column_count`]`(len, hop * m)` display columns.
    pub fn frames_len(&self, len: usize, m: usize) -> usize {
        display_frames_len_resampled(len, self.window, self.step, m)
    }

    /// Columns `col_start .. col_start + col_count` of `samples` (the
    /// delayed recording, or a slice of it that starts on a column), as
    /// many as its whole frames make. A last column with fewer frames than
    /// the others (the end of the recording) joins the frames there are.
    /// With one frame per column this is [`compute_stft_columns`].
    /// `time_offset` is the start of the column in `samples`.
    pub fn columns(
        &self,
        samples: &[f32],
        sample_rate: u32,
        col_start: usize,
        col_count: usize,
    ) -> Vec<SpectrogramColumn> {
        self.columns_iter(samples, sample_rate, col_start, col_count)
            .collect()
    }

    /// The columns of [`ColumnFrames::columns`], computed one at a time as
    /// they are taken, so a caller can stop between columns and go on later.
    pub fn columns_iter<'a>(
        &self,
        samples: &'a [f32],
        sample_rate: u32,
        col_start: usize,
        col_count: usize,
    ) -> FrameColumns<impl FnMut(usize, &mut [f32]) + 'a> {
        let step = self.step;
        FrameColumns::new(
            self.window,
            step,
            self.per_column().max(1),
            col_start..col_start.saturating_add(col_count),
            stft_column_count(samples.len(), self.window, step),
            sample_rate,
            move |k, frame: &mut [f32]| {
                frame.copy_from_slice(&samples[k * step..k * step + frame.len()])
            },
        )
    }
}

/// Columns made of `per` frames each, computed one at a time by
/// [`Iterator::next`]. Frames `0 .. frames` exist: `fill(k, frame)` puts
/// frame `k`'s samples (`fft_size` of them) in `frame`. Each column joins the
/// frames of it that exist (one frame is the column itself), and the columns
/// stop at the last frame. `time_offset` is the column's first frame's
/// start, `k * step / sample_rate`.
pub struct FrameColumns<F> {
    fill: F,
    step: usize,
    per: usize,
    frames: usize,
    next: usize,
    end: usize,
    sample_rate: u32,
    fft: Arc<dyn realfft::RealToComplex<f32>>,
    window: Vec<f32>,
    input: Vec<f32>,
    spectrum: Vec<realfft::num_complex::Complex<f32>>,
    scratch: Vec<realfft::num_complex::Complex<f32>>,
    frame: Vec<f32>,
    mags: Vec<f32>,
    acc: super::column_pool::PoolAcc,
}

impl<F: FnMut(usize, &mut [f32])> FrameColumns<F> {
    fn new(
        fft_size: usize,
        step: usize,
        per: usize,
        cols: std::ops::Range<usize>,
        frames: usize,
        sample_rate: u32,
        fill: F,
    ) -> Self {
        let end = cols.end.min(frames.div_ceil(per.max(1)));
        let size = fft_size.max(2);
        let fft = plan_fft_forward(size);
        let spectrum = fft.make_output_vec();
        let n_bins = spectrum.len();
        FrameColumns {
            fill,
            step,
            per: per.max(1),
            frames,
            next: cols.start,
            end,
            sample_rate,
            window: hann_window(size),
            input: fft.make_input_vec(),
            scratch: fft.make_scratch_vec(),
            spectrum,
            fft,
            frame: vec![0.0f32; size],
            mags: vec![0.0f32; n_bins],
            acc: super::column_pool::PoolAcc::new(if per > 1 { n_bins } else { 0 }),
        }
    }

    /// Columns still to come.
    pub fn remaining(&self) -> usize {
        self.end.saturating_sub(self.next)
    }

    /// The magnitudes of frame `k` in `self.mags`.
    fn frame_magnitudes(&mut self, k: usize) {
        (self.fill)(k, &mut self.frame);
        for (inp, (&s, &w)) in self
            .input
            .iter_mut()
            .zip(self.frame.iter().zip(self.window.iter()))
        {
            *inp = s * w;
        }
        self.fft
            .process_with_scratch(&mut self.input, &mut self.spectrum, &mut self.scratch)
            .expect("FFT failed");
        for (m, s) in self.mags.iter_mut().zip(&self.spectrum) {
            *m = norm(*s);
        }
    }
}

/// `c.norm()`. On wasm32 that calls libm's `hypotf`, which is not inlined
/// and is 4 to 5 times slower than the arithmetic around it, so this is the
/// same function written out (libm 0.2, `hypotf`), with the same result.
/// Other targets call their own `hypotf`, as before.
#[inline]
pub fn norm(c: realfft::num_complex::Complex<f32>) -> f32 {
    #[cfg(target_arch = "wasm32")]
    {
        hypotf(c.re, c.im)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        c.norm()
    }
}

/// libm's `hypotf` (musl's): the sum of squares in f64, rounded to f32,
/// then a correctly rounded square root, with scaling for very large and
/// very small values.
#[inline]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
fn hypotf(x: f32, y: f32) -> f32 {
    let x1p90 = f32::from_bits(0x6c80_0000);
    let x1p_90 = f32::from_bits(0x1280_0000);
    let mut uxi = x.to_bits() & 0x7fff_ffff;
    let mut uyi = y.to_bits() & 0x7fff_ffff;
    if uxi < uyi {
        std::mem::swap(&mut uxi, &mut uyi);
    }
    let mut x = f32::from_bits(uxi);
    let mut y = f32::from_bits(uyi);
    if uyi == 0xff << 23 {
        return y;
    }
    if uxi >= 0xff << 23 || uyi == 0 || uxi - uyi >= 25 << 23 {
        return x + y;
    }
    let mut z = 1.0f32;
    if uxi >= (0x7f + 60) << 23 {
        z = x1p90;
        x *= x1p_90;
        y *= x1p_90;
    } else if uyi < (0x7f - 60) << 23 {
        z = x1p_90;
        x *= x1p90;
        y *= x1p90;
    }
    z * ((x as f64 * x as f64 + y as f64 * y as f64) as f32).sqrt()
}

impl<F: FnMut(usize, &mut [f32])> Iterator for FrameColumns<F> {
    type Item = SpectrogramColumn;

    fn next(&mut self) -> Option<SpectrogramColumn> {
        if self.next >= self.end {
            return None;
        }
        let c = self.next;
        self.next += 1;
        let first = c * self.per;
        let magnitudes = if self.per == 1 {
            self.frame_magnitudes(first);
            self.mags.clone()
        } else {
            for k in first..(first + self.per).min(self.frames) {
                self.frame_magnitudes(k);
                self.acc.add(&self.mags);
            }
            self.acc.finish()
        };
        Some(SpectrogramColumn {
            magnitudes,
            time_offset: (first * self.step) as f64 / self.sample_rate as f64,
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining(), Some(self.remaining()))
    }
}

impl<F: FnMut(usize, &mut [f32])> ExactSizeIterator for FrameColumns<F> {}

/// Samples `start .. start + len` of `samples` delayed by `lead` and cut to
/// `end` samples: sample `j` of the result is `samples[start + j - lead]`, or
/// 0 where that is outside `samples`. The result stops at `end - start`.
/// Pass `display_frames_len(samples.len(), ..)` as `end` for display columns.
pub fn delayed_copy(
    samples: &[f32],
    lead: isize,
    start: usize,
    len: usize,
    end: usize,
) -> Vec<f32> {
    let n = len.min(end.saturating_sub(start));
    let mut out = vec![0.0f32; n];
    fill_frame(samples, start as isize - lead, &mut out);
    out
}

/// `out[i] = samples[start + i]`, with zeros outside `samples`.
fn fill_frame(samples: &[f32], start: isize, out: &mut [f32]) {
    let len = samples.len() as isize;
    let lo = start.clamp(0, len);
    let hi = (start + out.len() as isize).clamp(0, len);
    out.fill(0.0);
    if hi > lo {
        let at = (lo - start) as usize;
        out[at..at + (hi - lo) as usize].copy_from_slice(&samples[lo as usize..hi as usize]);
    }
}

/// How to read the recording for display samples `start .. start + len` of
/// a recording of `total` samples delayed by `lead` and cut to `end` samples
/// (see [`delayed_copy`]; `end` is normally [`display_frames_len`]), with
/// `pad_before` and `pad_after` more recording samples around them for a
/// transform that needs to settle. The read starts on a multiple of `align`
/// recording samples (counting the zeros before sample 0 as samples), so a
/// transform that works in blocks (pitch shift) puts them on the same samples
/// in every tile.
///
/// The steps: read [`DelayedRead::source_range`], remove the DC offset from
/// what was read, [`DelayedRead::assemble`] (zeros before sample 0 and past
/// the end), transform, then [`DelayedRead::extract`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DelayedRead {
    /// First recording sample of the assembled buffer. Negative when the
    /// buffer starts with zeros before the recording.
    pub buf_start: i64,
    /// Samples in the assembled buffer.
    pub buf_len: usize,
    /// Where display sample `start` is in the assembled buffer.
    pub offset: usize,
    /// Display samples [`DelayedRead::extract`] returns: `len`, cut at the
    /// end of the delayed recording, `end`.
    pub keep: usize,
    /// Samples in the recording.
    pub total: usize,
}

impl DelayedRead {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        start: usize,
        len: usize,
        lead: isize,
        total: usize,
        end: usize,
        pad_before: usize,
        pad_after: usize,
        align: usize,
    ) -> Self {
        let first = start as i64 - lead as i64;
        let align = align.max(1) as i64;
        let buf_start = (first - pad_before as i64).div_euclid(align) * align;
        let offset = (first - buf_start) as usize;
        let keep = len.min(end.saturating_sub(start));
        DelayedRead {
            buf_start,
            buf_len: offset + len + pad_after,
            offset,
            keep,
            total,
        }
    }

    /// The recording samples to read: first sample and count, inside
    /// `0..total`. The count is 0 when the buffer is all zeros.
    pub fn source_range(&self) -> (u64, usize) {
        let lo = self.buf_start.clamp(0, self.total as i64);
        let hi = (self.buf_start + self.buf_len as i64).clamp(0, self.total as i64);
        (lo as u64, (hi - lo) as usize)
    }

    /// The buffer from the samples read at [`DelayedRead::source_range`]:
    /// zeros before sample 0, then `read`, then zeros up to `buf_len` (past the
    /// end of the recording, or where a read came back short).
    pub fn assemble(&self, read: &[f32]) -> Vec<f32> {
        let mut buf = vec![0.0f32; self.buf_len];
        let at = (-self.buf_start).max(0) as usize;
        if at < buf.len() {
            let n = read.len().min(buf.len() - at);
            buf[at..at + n].copy_from_slice(&read[..n]);
        }
        buf
    }

    /// The display samples from an assembled (and transformed) buffer,
    /// [`DelayedRead::keep`] of them, zeros where `buf` is short.
    pub fn extract(&self, buf: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; self.keep];
        let end = (self.offset + self.keep).min(buf.len());
        if end > self.offset {
            out[..end - self.offset].copy_from_slice(&buf[self.offset..end]);
        }
        out
    }
}

/// Display columns `col_start .. col_start + col_count` of `samples` (a
/// whole recording, sample 0 first), each window centred on the middle of
/// its column as the notes above say. There are
/// [`display_column_count`]`(samples.len(), hop_size)` of them, the last
/// reaching the end of `samples`. `time_offset` is the start of the column,
/// `c * hop / sample_rate`.
///
/// With an FFT no longer than the hop, each column joins several windows (see
/// [`ColumnFrames`]); the same columns as [`ColumnFrames::columns`] of the
/// delayed recording. Those columns read further past their middle than one
/// window does, so a caller that computes the columns of a buffer that is
/// still growing (live input) must not count on a column being final once
/// its one window's samples have arrived.
pub fn compute_centred_stft_columns(
    samples: &[f32],
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    let frames = ColumnFrames::new(fft_size, hop_size);
    if frames.per_column() > 1 {
        let (step, lead) = (frames.step, frames.lead(1));
        return FrameColumns::new(
            fft_size,
            step,
            frames.per_column(),
            col_start..col_start.saturating_add(col_count),
            display_column_count(samples.len(), step),
            sample_rate,
            |k, frame: &mut [f32]| fill_frame(samples, (k * step) as isize - lead, frame),
        )
        .collect();
    }
    let total_cols = display_column_count(samples.len(), hop_size);
    let col_end = col_start.saturating_add(col_count).min(total_cols);
    if col_start >= col_end {
        return vec![];
    }
    let fft = plan_fft_forward(fft_size);
    let window = hann_window(fft_size);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let mut frame = vec![0.0f32; fft_size];
    let lead = centre_lead(fft_size, hop_size);

    let mut columns = Vec::with_capacity(col_end - col_start);
    for col_i in col_start..col_end {
        fill_frame(samples, (col_i * hop_size) as isize - lead, &mut frame);
        for (inp, (&s, &w)) in input.iter_mut().zip(frame.iter().zip(window.iter())) {
            *inp = s * w;
        }
        fft.process(&mut input, &mut spectrum).expect("FFT failed");
        columns.push(SpectrogramColumn {
            magnitudes: spectrum.iter().map(|c| c.norm()).collect(),
            time_offset: (col_i * hop_size) as f64 / sample_rate as f64,
        });
    }
    columns
}

/// Compute a spectrogram from audio data using a Short-Time Fourier Transform (STFT).
///
/// Uses a Hann window for spectral leakage reduction. Display columns: each
/// window is centred on its column (see [`compute_centred_stft_columns`]).
pub fn compute_spectrogram(audio: &AudioData, fft_size: usize, hop_size: usize) -> SpectrogramData {
    // Use the in-memory mono-mixed samples directly — allocating a fresh Vec
    // via read_region would duplicate up to a gigabyte for long audiobooks
    // that already fit in audio.samples (and OOM the WASM heap). For streaming
    // sources audio.samples is the head (~30s), which is all we need anyway.
    let samples: &[f32] = &audio.samples;
    let columns = compute_centred_stft_columns(
        samples,
        audio.sample_rate,
        fft_size,
        hop_size,
        0,
        usize::MAX,
    );

    let freq_resolution = audio.sample_rate as f64 / fft_size as f64;
    let time_resolution = hop_size as f64 / audio.sample_rate as f64;
    let max_freq = audio.sample_rate as f64 / 2.0;

    let total_columns = columns.len();
    SpectrogramData {
        columns: Arc::new(columns),
        total_columns,
        freq_resolution,
        time_resolution,
        max_freq,
        sample_rate: audio.sample_rate,
    }
}

/// Compute a partial spectrogram — only columns `col_start .. col_start + col_count`.
///
/// Identical FFT parameters to `compute_spectrogram`, so display columns
/// too.  Used for chunked async computation so the browser stays responsive
/// between chunks.
pub fn compute_spectrogram_partial(
    audio: &AudioData,
    fft_size: usize,
    hop_size: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    // Use audio.samples directly — same rationale as compute_spectrogram:
    // avoid allocating a duplicate Vec for multi-hour files.
    compute_centred_stft_columns(
        &audio.samples,
        audio.sample_rate,
        fft_size,
        hop_size,
        col_start,
        col_count,
    )
}

/// Compute STFT columns directly from a sample slice.
///
/// Like `compute_spectrogram_partial` but works on a raw `&[f32]` slice instead
/// of `&AudioData`, avoiding the need to wrap live recording buffers in `Arc<Vec<f32>>`.
///
/// Column `c` is the frame that starts at `samples[c * hop_size]`. For a
/// picture drawn on a time axis, give it delayed samples ([`DelayedRead`],
/// [`delayed_copy`]) or use [`compute_centred_stft_columns`], so each window is
/// centred on its column.
pub fn compute_stft_columns(
    samples: &[f32],
    sample_rate: u32,
    fft_size: usize,
    hop_size: usize,
    col_start: usize,
    col_count: usize,
) -> Vec<SpectrogramColumn> {
    if samples.len() < fft_size || col_count == 0 {
        return vec![];
    }

    let fft = FFT_PLANNER.with(|p| p.borrow_mut().plan_fft_forward(fft_size));
    let window = hann_window(fft_size);
    let mut input = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();

    let total_cols = (samples.len() - fft_size) / hop_size + 1;
    let col_end = (col_start + col_count).min(total_cols);

    let mut columns = Vec::with_capacity(col_end.saturating_sub(col_start));
    for col_i in col_start..col_end {
        let pos = col_i * hop_size;
        if pos + fft_size > samples.len() {
            break;
        }
        for (inp, (&s, &w)) in input
            .iter_mut()
            .zip(samples[pos..pos + fft_size].iter().zip(window.iter()))
        {
            *inp = s * w;
        }
        fft.process(&mut input, &mut spectrum).expect("FFT failed");
        let magnitudes: Vec<f32> = spectrum.iter().map(|c| c.norm()).collect();
        let time_offset = pos as f64 / sample_rate as f64;
        columns.push(SpectrogramColumn {
            magnitudes,
            time_offset,
        });
    }
    columns
}

/// Compute a fast low-resolution preview spectrogram as an RGBA pixel buffer.
/// Uses FFT=256 with a dynamic hop to produce roughly `target_width` columns.
/// `dc` is the recording's offset (`dc_offset`), removed from each frame; 0
/// keeps the samples as they are.
pub fn compute_preview(
    audio: &AudioData,
    target_width: u32,
    target_height: u32,
    dc: f32,
) -> PreviewImage {
    compute_view_preview(audio, ChannelView::MonoMix, target_width, target_height, dc)
}

/// [`compute_preview`] of one channel view. `view` is as `shown_view` gives
/// it, and `dc` is its offset.
pub fn compute_view_preview(
    audio: &AudioData,
    view: ChannelView,
    target_width: u32,
    target_height: u32,
    dc: f32,
) -> PreviewImage {
    // For streaming files, only the head samples are in memory — don't try to
    // read the entire multi-GB file. audio.samples contains the loaded portion.
    let total = if audio.source.is_fully_loaded() {
        audio.source.total_samples() as usize
    } else {
        audio.samples.len()
    };
    if total < 256 {
        // Too short for even one FFT frame
        return PreviewImage {
            width: 1,
            height: 1,
            pixels: Arc::new(vec![0, 0, 0, 255]),
        };
    }

    let fft_size = 256;
    let hop = (total / target_width as usize).max(fft_size);
    // Copy out only the frames the preview uses (about `target_width` of
    // them), so the offset can come off without copying the whole recording.
    let samples: &[f32] = &audio.samples;
    let mut frames = Vec::new();
    let mut pos = 0;
    while pos + fft_size <= samples.len() {
        if view == ChannelView::MonoMix {
            frames.extend_from_slice(&samples[pos..pos + fft_size]);
        } else {
            frames.extend(audio.source.read_region(view, pos as u64, fft_size));
        }
        pos += hop;
    }
    super::dc_offset::subtract_dc(&mut frames, dc);
    let columns = compute_stft_columns(
        &frames,
        audio.sample_rate,
        fft_size,
        fft_size,
        0,
        usize::MAX,
    );

    if columns.is_empty() {
        return PreviewImage {
            width: 1,
            height: 1,
            pixels: Arc::new(vec![0, 0, 0, 255]),
        };
    }

    let src_w = columns.len();
    let src_h = columns[0].magnitudes.len();
    let out_w = (src_w as u32).min(target_width);
    let out_h = (src_h as u32).min(target_height);

    // Same mapping as the main view at its default settings: dBFS, down to
    // the Auto range for this image's noise floor and the file's bit depth.
    let full_scale = full_scale_db(fft_size);
    let max_range = max_display_range_db(audio.metadata.bits_per_sample, audio.metadata.is_float);
    let range = auto_range_db(noise_floor_dbfs(&columns), max_range);

    let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];

    for x in 0..out_w {
        let src_col = (x as usize * src_w) / out_w as usize;
        let col = &columns[src_col.min(src_w - 1)];
        for y in 0..out_h {
            // Map output row to source bin (row 0 = highest freq)
            let src_bin = src_h - 1 - ((y as usize * src_h) / out_h as usize).min(src_h - 1);
            let mag = col.magnitudes[src_bin];
            let grey = dbfs_to_greyscale(magnitude_to_db(mag) - full_scale, range);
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

/// Compute a higher-resolution overview image by downsampling existing SpectrogramData.
/// Produces a ~1024×256 greyscale RGBA image (same format as PreviewImage),
/// mapped like [`compute_preview`]. `max_range_db` is the file's bit-depth
/// limit (`depth_range::max_display_range_db`).
pub fn compute_overview_from_spectrogram(
    data: &SpectrogramData,
    max_range_db: f32,
) -> Option<PreviewImage> {
    if data.columns.is_empty() {
        return None;
    }

    let src_w = data.columns.len();
    let src_h = data.columns[0].magnitudes.len();
    if src_h == 0 {
        return None;
    }

    let out_w = (src_w as u32).min(1024);
    let out_h = (src_h as u32).min(256);

    let full_scale = full_scale_db(fft_size_for_bins(src_h));
    let range = auto_range_db(noise_floor_dbfs(&data.columns), max_range_db);

    let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];

    for x in 0..out_w {
        let src_col = (x as usize * src_w) / out_w as usize;
        let col = &data.columns[src_col.min(src_w - 1)];
        let col_len = col.magnitudes.len();
        if col_len == 0 {
            continue;
        }
        for y in 0..out_h {
            let src_bin = src_h - 1 - ((y as usize * src_h) / out_h as usize).min(src_h - 1);
            let mag = col.magnitudes[src_bin.min(col_len - 1)];
            let grey = dbfs_to_greyscale(magnitude_to_db(mag) - full_scale, range);
            let idx = (y * out_w + x) as usize * 4;
            pixels[idx] = grey;
            pixels[idx + 1] = grey;
            pixels[idx + 2] = grey;
            pixels[idx + 3] = 255;
        }
    }

    Some(PreviewImage {
        width: out_w,
        height: out_h,
        pixels: Arc::new(pixels),
    })
}

/// FFT size and hop of [`PeakStrip`].
pub const PEAK_STRIP_FFT: usize = 256;

/// A small spectrogram of a whole recording that shows every call, for a scrub strip.
///
/// [`compute_preview`] takes one FFT frame per output column, so in a long recording it
/// misses most short calls. This analyses every frame (FFT [`PEAK_STRIP_FFT`], hop
/// [`PEAK_STRIP_FFT`]) and keeps, for each output column, the loudest value of each
/// frequency bin over the frames the column covers.
///
/// Built a block of frames at a time ([`PeakStrip::step`]), so a caller in a browser
/// can yield between blocks; then drawn with [`PeakStrip::image`].
pub struct PeakStrip {
    width: usize,
    frames: usize,
    next: usize,
    /// `width` columns of `PEAK_STRIP_FFT / 2 + 1` bins: the loudest magnitude.
    peaks: Vec<f32>,
}

impl PeakStrip {
    const BINS: usize = PEAK_STRIP_FFT / 2 + 1;

    /// A strip `width` columns wide for a recording of `total_samples`.
    pub fn new(total_samples: usize, width: usize) -> Self {
        let width = width.max(1);
        let frames = total_samples / PEAK_STRIP_FFT;
        PeakStrip {
            width,
            frames,
            next: 0,
            peaks: vec![0.0; width * Self::BINS],
        }
    }

    /// Whether every frame has been analysed.
    pub fn is_done(&self) -> bool {
        self.next >= self.frames
    }

    /// The share of frames analysed so far, 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.frames == 0 {
            1.0
        } else {
            self.next as f32 / self.frames as f32
        }
    }

    /// Analyses up to `max_frames` more frames of `samples` (the whole recording, as
    /// given to [`PeakStrip::new`]). Returns true once every frame is done.
    pub fn step(&mut self, samples: &[f32], max_frames: usize) -> bool {
        let fft = plan_fft_forward(PEAK_STRIP_FFT);
        let window = hann_window(PEAK_STRIP_FFT);
        let mut input = fft.make_input_vec();
        let mut spectrum = fft.make_output_vec();
        let end = (self.next + max_frames).min(self.frames);
        for frame in self.next..end {
            let pos = frame * PEAK_STRIP_FFT;
            let Some(chunk) = samples.get(pos..pos + PEAK_STRIP_FFT) else {
                break;
            };
            for (inp, (&s, &w)) in input.iter_mut().zip(chunk.iter().zip(window.iter())) {
                *inp = s * w;
            }
            if fft.process(&mut input, &mut spectrum).is_err() {
                continue;
            }
            let col = frame * self.width / self.frames.max(1);
            let peaks = &mut self.peaks[col * Self::BINS..(col + 1) * Self::BINS];
            for (p, c) in peaks.iter_mut().zip(spectrum.iter()) {
                *p = p.max(c.norm());
            }
        }
        self.next = end;
        self.is_done()
    }

    /// The strip as a greyscale RGBA image `height` rows tall (row 0 the highest
    /// frequency), from `lo_hz` up to the Nyquist frequency of `sample_rate`, mapped
    /// like the main view at its default settings (dBFS, the Auto range for this
    /// strip's noise floor, at most `max_range_db`). Columns with no frame (a
    /// recording shorter than the strip is wide) repeat the column before.
    pub fn image(
        &self,
        sample_rate: u32,
        height: u32,
        lo_hz: f64,
        max_range_db: f32,
    ) -> PreviewImage {
        let bins = Self::BINS;
        let nyquist = sample_rate as f64 / 2.0;
        let lo_bin = ((lo_hz.max(0.0) / nyquist) * (bins - 1) as f64).floor() as usize;
        let lo_bin = lo_bin.min(bins - 2);
        let shown = bins - lo_bin;
        let out_w = self.width;
        let out_h = (height as usize).max(1);
        // The last column with a frame in it, for each column.
        let filled: Vec<usize> = {
            let mut last = 0;
            (0..out_w)
                .map(|x| {
                    let has = self.peaks[x * bins..(x + 1) * bins]
                        .iter()
                        .any(|m| *m > 0.0);
                    if has {
                        last = x;
                    }
                    last
                })
                .collect()
        };
        let mag = |x: usize, bin: usize| self.peaks[filled[x] * bins + bin];
        let full_scale = full_scale_db(PEAK_STRIP_FFT);
        let floor = crate::dsp::spectrum_level::noise_floor_dbfs_by(out_w, shown, |x, b| {
            mag(x, lo_bin + b)
        })
        // The helper takes the FFT size from the number of bins it is given; these are
        // a crop of a PEAK_STRIP_FFT spectrum.
        .map(|nf| nf + full_scale_db(fft_size_for_bins(shown)) - full_scale);
        let range = auto_range_db(floor, max_range_db);
        let mut pixels = vec![0u8; out_w * out_h * 4];
        for y in 0..out_h {
            // Rows from the top: the bins a row covers, the loudest of them.
            let top = shown - (y * shown) / out_h;
            let bottom = shown - ((y + 1) * shown) / out_h;
            for x in 0..out_w {
                let m = (bottom..top.max(bottom + 1))
                    .map(|b| mag(x, lo_bin + b.min(shown - 1)))
                    .fold(0.0f32, f32::max);
                let grey = dbfs_to_greyscale(magnitude_to_db(m) - full_scale, range);
                let idx = (y * out_w + x) * 4;
                pixels[idx] = grey;
                pixels[idx + 1] = grey;
                pixels[idx + 2] = grey;
                pixels[idx + 3] = 255;
            }
        }
        PreviewImage {
            width: out_w as u32,
            height: out_h as u32,
            pixels: Arc::new(pixels),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::source::InMemorySource;
    use crate::types::{AudioData, AudioFormat, FileMetadata};

    /// The written-out `hypotf` gives libm's result bit for bit, ordinary
    /// values and the scaled, zero, infinite and NaN cases alike.
    #[test]
    fn hypotf_matches_libm() {
        let mut s: u32 = 12345;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        let special = [
            0.0f32,
            -0.0,
            1e-45,
            1e-30,
            1e-19,
            3.0,
            1e19,
            1e30,
            f32::MAX,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        let mut check = |x: f32, y: f32| {
            let (a, b) = (hypotf(x, y), libm::hypotf(x, y));
            assert!(
                a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()),
                "{x} {y}: {a} vs {b}"
            );
        };
        for &x in &special {
            for &y in &special {
                check(x, y);
            }
        }
        for _ in 0..2_000_000 {
            // Any bit pattern, and values of similar size.
            let x = f32::from_bits(next());
            check(x, f32::from_bits(next()));
            check(x, x * (next() as f32 / u32::MAX as f32));
        }
    }

    fn test_audio(samples: Vec<f32>, sample_rate: u32) -> AudioData {
        let samples = Arc::new(samples);
        let source = Arc::new(InMemorySource {
            samples: samples.clone(),
            raw_samples: None,
            sample_rate,
            channels: 1,
        });
        AudioData {
            duration_secs: samples.len() as f64 / sample_rate as f64,
            samples,
            source,
            sample_rate,
            channels: 1,
            metadata: FileMetadata {
                file_size: 0,
                format: AudioFormat::Unknown,
                bits_per_sample: 32,
                is_float: true,
                guano: None,
                data_offset: None,
                data_size: None,
                zc_data: None,
                time_expansion: None,
                wav: None,
            },
        }
    }

    #[test]
    fn test_spectrogram_basic() {
        let sample_rate = 44100u32;
        let freq = 1000.0f64;
        let num_samples = 4096;

        let samples: Vec<f32> = (0..num_samples)
            .map(|i| {
                let t = i as f64 / sample_rate as f64;
                (2.0 * std::f64::consts::PI * freq * t).sin() as f32
            })
            .collect();

        let audio = test_audio(samples, sample_rate);

        let result = compute_spectrogram(&audio, 1024, 512);
        assert!(!result.columns.is_empty());
        assert_eq!(result.sample_rate, sample_rate);

        // The peak bin should be near 1000 Hz
        let col = &result.columns[1]; // skip first column (edge effects)
        let peak_bin = col
            .magnitudes
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        let peak_freq = peak_bin as f64 * result.freq_resolution;
        let error = (peak_freq - freq).abs();
        assert!(
            error < result.freq_resolution * 2.0,
            "Peak at {peak_freq} Hz, expected ~{freq} Hz"
        );
    }

    #[test]
    fn preview_drops_the_offset_row() {
        // Noise on top of a large offset.
        let mut seed = 1u32;
        let samples: Vec<f32> = (0..96_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                0.05 + 0.01 * ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5)
            })
            .collect();
        let dc = crate::dsp::dc_offset::mean_outside_silence(&samples);
        let audio = test_audio(samples, 48_000);
        // Mean grey of row `y` (row 0 is the top, the last row is bin 0).
        let row_grey = |p: &PreviewImage, y: u32| {
            (0..p.width)
                .map(|x| p.pixels[((y * p.width + x) * 4) as usize] as f32)
                .sum::<f32>()
                / p.width as f32
        };
        let kept = compute_preview(&audio, 256, 128, 0.0);
        let removed = compute_preview(&audio, 256, 128, dc);
        let bottom = kept.height - 1;
        let middle = kept.height / 2;
        assert!(row_grey(&kept, bottom) > row_grey(&kept, middle) + 60.0);
        assert!(row_grey(&removed, bottom) < row_grey(&removed, middle) + 20.0);
        // Rows away from the offset stay as they were (rounding aside).
        assert!((row_grey(&kept, middle) - row_grey(&removed, middle)).abs() < 1.0);
    }

    #[test]
    fn peak_strip_shows_a_click_and_a_short_call_in_silence() {
        let rate = 384_000;
        // 10 s of silence with one click in the middle of frame 7000 (about 4.7 s),
        // and a 1 ms 40 kHz call starting part-way into frame 12001.
        let mut samples = vec![0.0f32; rate as usize * 10];
        let click = 7000 * PEAK_STRIP_FFT + PEAK_STRIP_FFT / 2;
        samples[click] = 0.8;
        let call = 12001 * PEAK_STRIP_FFT + 37;
        for i in 0..384 {
            let t = i as f32 / rate as f32;
            samples[call + i] = 0.5 * (2.0 * std::f32::consts::PI * 40_000.0 * t).sin();
        }
        let width = 300;
        let mut strip = PeakStrip::new(samples.len(), width);
        let mut steps = 0;
        while !strip.step(&samples, 1000) {
            steps += 1;
        }
        assert!(steps > 10, "built a block at a time");
        let img = strip.image(rate, 48, 15_000.0, 120.0);
        assert_eq!((img.width, img.height), (width as u32, 48));
        let column_max = |x: usize| {
            (0..img.height as usize)
                .map(|y| img.pixels[(y * width + x) * 4])
                .max()
                .unwrap()
        };
        let frames = samples.len() / PEAK_STRIP_FFT;
        let col_of = |sample: usize| (sample / PEAK_STRIP_FFT) * width / frames;
        let quiet = column_max(10);
        assert!(
            column_max(col_of(click)) > quiet + 50,
            "click column is bright"
        );
        assert!(
            column_max(col_of(call)) > quiet + 50,
            "call column is bright"
        );
        // The call is at 40 kHz: bright in the rows near 40 kHz, not at the top.
        let x = col_of(call);
        let row_of = |hz: f64| {
            let lo = 15_000.0;
            let hi = rate as f64 / 2.0;
            ((hi - hz) / (hi - lo) * img.height as f64) as usize
        };
        let at = |y: usize| img.pixels[(y * width + x) * 4];
        assert!(at(row_of(40_000.0)) > at(1) + 50);
    }
}
