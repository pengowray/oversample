//! Bat call detection on spectrogram columns.
//!
//! [`CallDetector`] takes the [`Column`]s of a
//! [`SpectrumAnalyzer`](super::spectrum::SpectrumAnalyzer) with the same `N`
//! and reports each call it finds as a [`CallEvent`].
//!
//! For each bin it keeps a noise floor: the bin's average level in dB plus its
//! average deviation from that level. A bin whose level jumps around, as
//! noise does, gets a floor well above its average; a bin with a steady
//! level, such as a tone, gets a floor just above it. The floor adapts slowly
//! while no call is in progress, so a steady tone (such as 38 kHz electrical
//! hum) or steady insect noise raises the floor in its own bins and stops
//! counting as a call.
//!
//! A bat that calls at one frequency for much of the time, as horseshoe bats do,
//! can raise the floor there until its calls are under it. The floor is
//! therefore at most [`MAX_OVER_QUIET_DB`] over the level that the bin is under
//! for a quarter of the time.
//!
//! Each bin's excess over its floor is averaged with its two neighbours. This
//! evens out random noise peaks and barely changes an FM sweep, whose energy
//! spreads over many bins; a pure tone reads about 4 dB lower.
//!
//! A column is loud when that averaged excess is above the threshold (default
//! 12 dB) somewhere in the band of interest (default 15 kHz to 1 kHz below
//! Nyquist). A call starts on a loud column and continues while columns stay
//! above the lower release threshold (default 9 dB). Calls separated by less
//! than the merge gap (default 2 ms) are joined into one, and calls shorter
//! than the minimum (default 1 ms) are dropped.
//!
//! An echo can cancel a call for a moment. A gap of up to [`ECHO_GAP_MS`] is
//! therefore part of the call when the sound after it has the frequency that
//! the call had before it and is about as loud ([`CallDetector::gaps`]). The next call of a feeding
//! buzz starts at a higher frequency than the one before ended at.
//!
//! A call also ends when it is [`FALL_DB`] under its own peak. What follows is
//! its reverberation, which in a loud call can last longer than any call. A new
//! call starts in it only with a rise of [`RISE_DB`].
//!
//! A sound that keeps a call going for longer than the maximum call length
//! (default 100 ms), such as a tone that switches on, is treated as
//! background: it is not reported, and the floor adapts to it.
//!
//! Times are column centres. The FFT window spreads each call in time, so at
//! high signal-to-noise ratios a call can start up to half a window early and
//! end up to half a window late (1.3 ms each for `N = 512` at 192 kHz).
//!
//! A call's frequency range is measured from its peak: it covers the bins
//! that came within 20 dB of the peak (settable), in one unbroken stretch of
//! frequencies through the peak. Measuring from the threshold instead would
//! let the FFT window's side lobes, and the spread of an abrupt start or
//! end, widen a loud call's range far beyond its own frequencies; taking
//! every loud bin would add any separate sound at the same moment, such as
//! an insect at 20 kHz under a bat at 46 kHz.
//!
//! The first [`SETTLE_MS`] after construction or [`CallDetector::reset`] are
//! used only to learn the floor. At the start of a recording the scanner then
//! goes back and searches them too, with [`CallDetector::with_median_floor`].
//!
//! Ported from the X8 bat app's `bat-dsp` crate. The logic is unchanged; the
//! fixed-size arrays became `Vec`s sized from `N`, and the top of the default
//! band moved from a fixed 95 kHz (the X8's limit at 192 kHz, which lost
//! horseshoe bats calling above 100 kHz) to [`default_band_hi_hz`]: 1 kHz
//! below Nyquist, which is still 95 kHz at 192 kHz.

use super::spectrum::Column;

pub const DEFAULT_BAND_LO_HZ: f32 = 15_000.0;
/// The default band stops this far below Nyquist.
pub const BAND_TOP_MARGIN_HZ: f32 = 1_000.0;
pub const DEFAULT_THRESHOLD_DB: f32 = 12.0;
pub const DEFAULT_RELEASE_DB: f32 = 9.0;
pub const DEFAULT_MIN_CALL_MS: f32 = 1.0;
pub const DEFAULT_MERGE_GAP_MS: f32 = 2.0;
pub const DEFAULT_MAX_CALL_MS: f32 = 100.0;
pub const DEFAULT_FLOOR_TIME_S: f32 = 0.5;
/// Bins more than this far below the call's peak are left out of its
/// frequency range.
pub const DEFAULT_RANGE_DB: f32 = 20.0;

/// The frequency range is tracked at levels this far apart above the
/// threshold, so the range for any cutoff can be picked when the call ends.
const RANGE_STEP_DB: f32 = 3.0;
const RANGE_LEVELS: usize = 24;
/// Gaps up to this many bins inside a call's range are bridged.
const RANGE_GAP_BINS: usize = 2;
/// The audible band checked during a call: bats are silent here, while
/// birds, voices, footsteps, pecking and other everyday sounds are not.
pub const DEFAULT_AUDIBLE_BAND_HZ: (f32, f32) = (2_000.0, 12_000.0);

/// The longest gap that an echo makes in a call.
pub const ECHO_GAP_MS: f32 = 3.5;
/// How much the frequency can differ on the two sides of such a gap, as a
/// share of it.
const ECHO_GAP_SHARE: f32 = 0.03;
/// An echo is at least this much quieter than its call, dB.
pub const ECHO_UNDER_DB: f32 = 10.0;
/// A call ends when it is this far under its own peak, dB, also when it is still
/// above the release threshold: what follows is reverberation.
const FALL_DB: f32 = 30.0;
/// A new call in that reverberation is this much louder than it, dB.
const RISE_DB: f32 = 10.0;
/// How many columns the rest of a call has to get that loud.
const RISE_COLUMNS: usize = 2;

/// Time after construction or reset during which the detector only learns
/// the floor and reports nothing.
pub const SETTLE_MS: f32 = 50.0;

/// The mean deviation of noise levels in dB is this many times the median one.
const MEAN_OVER_MEDIAN: f32 = 1.3;

/// Smallest deviation the floor allows for, in dB, so a bin with a very
/// steady level does not get a floor right at that level.
const MIN_SPREAD_DB: f32 = 0.5;

/// The floor is at most this far over a bin's quiet level (`quiet_db`), in dB.
const MAX_OVER_QUIET_DB: f32 = 30.0;

/// How often each level occurred in each bin lately, for the level that the bin
/// is under for a quarter of the time.
///
/// The floor is learned from columns without a call. A bat that calls at one
/// frequency for half of the time can raise the floor there until its calls are
/// under it, and then they raise it further. A quarter of the time is silent
/// also between such calls.
///
/// Where the sound between the calls was replaced by digital silence, the level
/// says nothing about the noise, and the floor is not lowered to it.
#[derive(Clone, Debug)]
struct QuietLevels {
    /// For each bin, a count for each step of `STEP_DB` from `LEAST_DB` up.
    counts: Vec<[f32; Self::STEPS]>,
    /// The columns counted, and those of digital silence. Older ones count less.
    sounding: f32,
    silent: f32,
    columns: u32,
}

impl QuietLevels {
    const STEPS: usize = 64;
    const STEP_DB: f32 = 3.0;
    const LEAST_DB: f32 = -180.0;
    /// Older columns count less: by this factor each `UPDATE_COLUMNS`.
    const KEEP: f32 = 0.97;
    const UPDATE_COLUMNS: u32 = 64;
    const QUIET_SHARE: f32 = 0.25;

    fn new(bins: usize) -> Self {
        Self {
            counts: vec![[0.0; Self::STEPS]; bins],
            sounding: 0.0,
            silent: 0.0,
            columns: 0,
        }
    }

    /// Adds a column. True when it is time to look at the levels again.
    fn add(&mut self, db: &[f32]) -> bool {
        for (counts, &x) in self.counts.iter_mut().zip(db) {
            let step = ((x - Self::LEAST_DB) / Self::STEP_DB).max(0.0) as usize;
            counts[step.min(Self::STEPS - 1)] += 1.0;
        }
        self.sounding += 1.0;
        self.is_time()
    }

    /// Adds a column of digital silence. True as for [`add`](Self::add).
    fn add_silent(&mut self) -> bool {
        self.silent += 1.0;
        self.is_time()
    }

    fn is_time(&mut self) -> bool {
        self.columns = self.columns.wrapping_add(1);
        self.columns.is_multiple_of(Self::UPDATE_COLUMNS)
    }

    /// Whether the quiet level is that of the noise.
    fn has_noise(&self) -> bool {
        self.silent < Self::QUIET_SHARE * (self.silent + self.sounding)
    }

    /// The bin's quiet level, in dB.
    fn quiet_db(&self, bin: usize) -> f32 {
        let counts = &self.counts[bin];
        let quarter = counts.iter().sum::<f32>() * Self::QUIET_SHARE;
        let mut under = 0.0;
        for (step, n) in counts.iter().enumerate() {
            if under + n >= quarter && *n > 0.0 {
                let part = (quarter - under) / n;
                return Self::LEAST_DB + (step as f32 + part) * Self::STEP_DB;
            }
            under += n;
        }
        f32::INFINITY
    }

    fn age(&mut self) {
        for n in self.counts.iter_mut().flatten() {
            *n *= Self::KEEP;
        }
        self.sounding *= Self::KEEP;
        self.silent *= Self::KEEP;
    }
}

/// Top of the default detection band: [`BAND_TOP_MARGIN_HZ`] below Nyquist.
pub fn default_band_hi_hz(sample_rate: f32) -> f32 {
    sample_rate * 0.5 - BAND_TOP_MARGIN_HZ
}

/// A detected call. Sample indices are the analyzer's.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CallEvent {
    /// Centre of the first loud column.
    pub start_sample: u64,
    /// Centre of the last column above the release threshold.
    pub end_sample: u64,
    /// Frequency where the call rose highest above the floor, interpolated
    /// between bins.
    pub peak_freq_hz: f32,
    /// How far the call rose above the floor at that frequency, in dB.
    pub peak_db_above_floor: f32,
    /// How far the audible band (default [`DEFAULT_AUDIBLE_BAND_HZ`]) rose above its own
    /// floor during the call, averaged across the band, in the loudest
    /// column. Near 0 for a bat call; high when an audible sound came at the
    /// same moment, which usually means the detection was that sound.
    pub audible_db_above_floor: f32,
    /// Lowest bin frequency of the call's range: the unbroken stretch of
    /// frequencies through the peak that came within the range setting
    /// (default 20 dB) of the peak, and above the threshold, during the call.
    pub min_freq_hz: f32,
    /// Highest bin frequency of the call's range.
    pub max_freq_hz: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    /// Learning the floor until this sample; nothing is detected.
    Settling {
        until: u64,
    },
    Idle,
    /// Call in progress; the last column was above the release threshold.
    Active,
    /// Call in progress; columns have been below the release threshold since
    /// the call's `end`.
    Gap,
    /// Loud for longer than a call lasts; the floor adapts until the band is
    /// below the release threshold.
    Background,
}

/// The call in progress.
#[derive(Clone, Debug)]
struct Call {
    start: u64,
    /// Centre of the last column above the release threshold.
    end: u64,
    peak_db: f32,
    peak_freq_hz: f32,
    /// Bin of the peak.
    peak_bin: usize,
    /// Loudest frequency in the last column above the release threshold.
    last_hz: f32,
    /// Gaps after which the same frequency went on: from the last loud column
    /// before to the first one after.
    gaps: Vec<(u64, u64)>,
    /// Highest average excess across the audible band in any column.
    audible_db: f32,
    /// Words per level in `reached`.
    words: usize,
    /// For each level, the bins whose averaged excess reached
    /// `threshold_db + level * RANGE_STEP_DB` in any column of the call, as a
    /// bit set: `RANGE_LEVELS` sets of `words` words each.
    reached: Vec<u64>,
}

impl Call {
    fn new(bins: usize) -> Self {
        let words = bins.div_ceil(64);
        Self {
            start: 0,
            end: 0,
            peak_db: f32::MIN,
            peak_freq_hz: 0.0,
            peak_bin: 0,
            last_hz: 0.0,
            gaps: Vec::new(),
            audible_db: f32::MIN,
            words,
            reached: vec![0; words * RANGE_LEVELS],
        }
    }

    /// Start a new call at `t`, reusing the bit sets.
    fn restart(&mut self, t: u64) {
        self.start = t;
        self.end = t;
        self.peak_db = f32::MIN;
        self.peak_freq_hz = 0.0;
        self.peak_bin = 0;
        self.last_hz = 0.0;
        self.gaps.clear();
        self.audible_db = f32::MIN;
        self.reached.fill(0);
    }

    fn level(&self, level: usize) -> &[u64] {
        &self.reached[level * self.words..(level + 1) * self.words]
    }

    fn set(&mut self, level: usize, k: usize) {
        self.reached[level * self.words + k / 64] |= 1 << (k % 64);
    }
}

fn bit(bits: &[u64], k: usize) -> bool {
    bits[k / 64] & (1 << (k % 64)) != 0
}

/// What one column shows in the band.
struct Scan {
    /// Highest averaged excess over the floor, in dB, and its bin.
    peak_db: f32,
    peak_bin: usize,
}

/// Detects bat calls in the columns of an `N`-point
/// [`SpectrumAnalyzer`](super::spectrum::SpectrumAnalyzer).
#[derive(Clone, Debug)]
pub struct CallDetector {
    sample_rate: f32,
    /// `N / 2`: the last bin.
    last_bin: usize,
    bin_hz: f32,
    band_hz: (f32, f32),
    band_bins: (usize, usize),
    audible_band_hz: (f32, f32),
    threshold_db: f32,
    release_db: f32,
    range_db: f32,
    min_call_ms: f32,
    min_call: u64,
    merge_gap_ms: f32,
    merge_gap: u64,
    echo_gap: u64,
    max_call_ms: f32,
    max_call: u64,
    settle: u64,
    floor_time_s: f32,
    /// Floor adaptation rate per sample: 1 / (time constant × sample rate).
    floor_rate: f32,
    /// Average level of each bin, in dB.
    mean: Vec<f32>,
    /// Average absolute deviation from `mean`, in dB.
    spread: Vec<f32>,
    floor_updates: u32,
    quiet: QuietLevels,
    last_centre: Option<u64>,
    /// The lowest level since the call in progress went quiet.
    low_db: f32,
    /// The reverberation of the last call goes on: since when, and the lowest
    /// level so far.
    tail: Option<(u64, f32)>,
    /// Samples are missing before the next column; see [`gap`](Self::gap).
    after_gap: bool,
    state: State,
    call: Call,
    /// See [`gaps`](Self::gaps).
    gaps: Vec<(u64, u64)>,
    /// Columns of a sound that may be the rest of the call in progress, and is
    /// getting louder.
    held: Vec<(u64, Vec<f32>)>,
    /// Working space for [`extend`](Self::extend): each bin's averaged excess.
    excess: Vec<f32>,
}

impl CallDetector {
    /// A detector with the default settings, for the columns of an
    /// `fft_size`-point analyzer.
    pub fn new(sample_rate: f32, fft_size: usize) -> Self {
        let bins = fft_size / 2 + 1;
        let mut det = Self {
            sample_rate,
            last_bin: fft_size / 2,
            bin_hz: sample_rate / fft_size as f32,
            band_hz: (0.0, 0.0),
            band_bins: (0, 0),
            audible_band_hz: DEFAULT_AUDIBLE_BAND_HZ,
            threshold_db: DEFAULT_THRESHOLD_DB,
            release_db: DEFAULT_RELEASE_DB,
            range_db: DEFAULT_RANGE_DB,
            min_call_ms: 0.0,
            min_call: 0,
            merge_gap_ms: 0.0,
            merge_gap: 0,
            echo_gap: 0,
            max_call_ms: 0.0,
            max_call: 0,
            settle: 0,
            floor_time_s: 0.0,
            floor_rate: 0.0,
            mean: vec![0.0; bins],
            spread: vec![MIN_SPREAD_DB; bins],
            floor_updates: 0,
            quiet: QuietLevels::new(fft_size / 2 + 1),
            last_centre: None,
            low_db: f32::INFINITY,
            tail: None,
            after_gap: false,
            state: State::Idle,
            call: Call::new(bins),
            gaps: Vec::new(),
            held: Vec::new(),
            excess: vec![f32::MIN; bins],
        };
        det.settle = det.ms_to_samples(SETTLE_MS);
        det.echo_gap = det.ms_to_samples(ECHO_GAP_MS);
        det.set_band(DEFAULT_BAND_LO_HZ, default_band_hi_hz(sample_rate));
        det.set_min_call_ms(DEFAULT_MIN_CALL_MS);
        det.set_merge_gap_ms(DEFAULT_MERGE_GAP_MS);
        det.set_max_call_ms(DEFAULT_MAX_CALL_MS);
        det.set_floor_time(DEFAULT_FLOOR_TIME_S);
        det.reset();
        det
    }

    /// Bin spacing in Hz: sample rate / N.
    pub fn bin_hz(&self) -> f32 {
        self.bin_hz
    }

    /// Frequency range searched for calls, in Hz. Bins outside it still keep
    /// their floors, so the band can change without relearning.
    pub fn set_band(&mut self, lo_hz: f32, hi_hz: f32) {
        let (lo_hz, hi_hz) = if lo_hz <= hi_hz {
            (lo_hz, hi_hz)
        } else {
            (hi_hz, lo_hz)
        };
        self.band_hz = (lo_hz, hi_hz);
        // `as usize` saturates, so negative frequencies give bin 0.
        let last = self.last_bin;
        let bin_hz = self.bin_hz;
        let bin = |hz: f32| ((hz / bin_hz + 0.5) as usize).min(last);
        self.band_bins = (bin(lo_hz), bin(hi_hz));
    }

    pub fn band(&self) -> (f32, f32) {
        self.band_hz
    }

    /// The audible band measured during each call, in Hz; see
    /// [`CallEvent::audible_db_above_floor`].
    pub fn set_audible_band(&mut self, lo_hz: f32, hi_hz: f32) {
        self.audible_band_hz = (lo_hz.min(hi_hz), lo_hz.max(hi_hz));
    }

    pub fn audible_band(&self) -> (f32, f32) {
        self.audible_band_hz
    }

    /// dB above the floor that starts a call.
    pub fn set_threshold_db(&mut self, db: f32) {
        self.threshold_db = db;
    }

    pub fn threshold_db(&self) -> f32 {
        self.threshold_db
    }

    /// dB above the floor that keeps a call going once started. Set it below
    /// the threshold.
    pub fn set_release_db(&mut self, db: f32) {
        self.release_db = db;
    }

    pub fn release_db(&self) -> f32 {
        self.release_db
    }

    /// How far below the call's peak, in dB, a bin can be and still count
    /// towards the call's frequency range (default 20 dB). Measured in 3 dB
    /// steps, rounding towards the peak.
    pub fn set_range_db(&mut self, db: f32) {
        self.range_db = db.max(0.0);
    }

    pub fn range_db(&self) -> f32 {
        self.range_db
    }

    /// Calls shorter than this, from `start_sample` to `end_sample`, are
    /// dropped.
    pub fn set_min_call_ms(&mut self, ms: f32) {
        self.min_call_ms = ms;
        self.min_call = self.ms_to_samples(ms);
    }

    pub fn min_call_ms(&self) -> f32 {
        self.min_call_ms
    }

    /// Quiet gaps shorter than this join the calls on either side. A call is
    /// reported once this long has passed after its `end_sample`.
    pub fn set_merge_gap_ms(&mut self, ms: f32) {
        self.merge_gap_ms = ms;
        self.merge_gap = self.ms_to_samples(ms);
    }

    pub fn merge_gap_ms(&self) -> f32 {
        self.merge_gap_ms
    }

    /// Sounds loud for longer than this are treated as background, not calls.
    pub fn set_max_call_ms(&mut self, ms: f32) {
        self.max_call_ms = ms;
        self.max_call = self.ms_to_samples(ms);
    }

    pub fn max_call_ms(&self) -> f32 {
        self.max_call_ms
    }

    /// Time constant of the floor's adaptation, in seconds (at least 1 ms).
    pub fn set_floor_time(&mut self, seconds: f32) {
        self.floor_time_s = seconds.max(0.001);
        self.floor_rate = 1.0 / (self.floor_time_s * self.sample_rate);
    }

    pub fn floor_time(&self) -> f32 {
        self.floor_time_s
    }

    /// Forget the floor and any call in progress, and settle again.
    pub fn reset(&mut self) {
        self.mean.fill(0.0);
        self.spread.fill(MIN_SPREAD_DB);
        self.floor_updates = 0;
        self.quiet = QuietLevels::new(self.last_bin + 1);
        self.last_centre = None;
        self.low_db = f32::INFINITY;
        self.tail = None;
        self.after_gap = false;
        self.held.clear();
        self.state = State::Settling { until: 0 };
    }

    /// A detector with the same settings that knows the floor of `columns`, a
    /// short stretch of sound, and has not searched them. The floor is from each
    /// bin's median level, which a call in less than half of the columns hardly
    /// changes.
    pub fn with_median_floor(&self, columns: &[(u64, Vec<f32>)]) -> Self {
        let mut det = self.clone();
        det.reset();
        let mut levels = vec![0.0f32; columns.len()];
        let middle = levels.len() / 2;
        if levels.is_empty() {
            return det;
        }
        for k in 0..=self.last_bin {
            for (level, (_, db)) in levels.iter_mut().zip(columns) {
                *level = db[k];
            }
            let median = *levels.select_nth_unstable_by(middle, f32::total_cmp).1;
            for level in &mut levels {
                *level = (*level - median).abs();
            }
            let away = *levels.select_nth_unstable_by(middle, f32::total_cmp).1;
            det.mean[k] = median;
            det.spread[k] = (away * MEAN_OVER_MEDIAN).max(MIN_SPREAD_DB);
        }
        det.floor_updates = columns.len() as u32;
        det.last_centre = Some(columns[0].0);
        det.state = State::Idle;
        det
    }

    /// True from the first loud column of a call until the call ends,
    /// including short gaps that may still be merged. A call that turns out
    /// shorter than the minimum is active while it lasts but not reported.
    pub fn is_active(&self) -> bool {
        matches!(self.state, State::Active | State::Gap)
    }

    /// Start sample of the call in progress.
    pub fn active_start(&self) -> Option<u64> {
        self.is_active().then_some(self.call.start)
    }

    /// The floor for one bin, in dB.
    pub fn floor_db(&self, bin: usize) -> f32 {
        self.mean[bin] + self.spread[bin]
    }

    /// Feed the next column. Returns a call that has just ended, if any.
    ///
    /// A call ends once the merge gap has passed after its `end_sample`, so
    /// it is reported that much later.
    pub fn process(&mut self, column: &Column<'_>) -> Option<CallEvent> {
        let db = column.db;
        debug_assert_eq!(db.len(), self.last_bin + 1);
        let t = column.centre_sample;
        let after_gap = std::mem::take(&mut self.after_gap);
        let dt = match self.last_centre {
            // A time step as long as the gap would pull the floor most of the
            // way to this one column, and that column may hold a call.
            Some(_) if after_gap => 0,
            Some(prev) => t.saturating_sub(prev),
            None => {
                self.state = State::Settling {
                    until: t + self.settle,
                };
                0
            }
        };
        self.last_centre = Some(t);
        if self.quiet.add(db) {
            if self.quiet.has_noise() {
                self.limit_floor();
            }
            self.quiet.age();
        }

        let scan = self.scan(db);
        let mut event = None;
        match self.state {
            State::Settling { until } => {
                self.adapt(db, dt);
                if t >= until {
                    self.state = State::Idle;
                }
            }
            State::Idle => self.idle(db, &scan, t, dt),
            // The first column after a gap decides what happens to a call that
            // was in progress when the gap began.
            State::Active
                if after_gap
                    && (scan.peak_db <= self.threshold_db
                        || t.saturating_sub(self.call.end) > self.max_call) =>
            {
                event = self.finish();
                self.idle(db, &scan, t, dt);
            }
            State::Active => {
                if t.saturating_sub(self.call.start) > self.max_call {
                    self.state = State::Background;
                    self.adapt(db, dt);
                } else if scan.peak_db > self.keep_db() {
                    self.extend(db, &scan, t);
                } else {
                    self.low_db = scan.peak_db;
                    self.state = State::Gap;
                }
            }
            State::Gap => event = self.after_quiet(db, &scan, t, dt),
            State::Background => {
                self.adapt(db, dt);
                if scan.peak_db <= self.release_db {
                    self.state = State::Idle;
                }
            }
        }
        event
    }

    /// A column after the call in progress went quiet.
    fn after_quiet(&mut self, db: &[f32], scan: &Scan, t: u64, dt: u64) -> Option<CallEvent> {
        // The sound after the gap has begun, if it was not loud enough yet.
        let begun = self.held.first().map_or(t, |h| h.0);
        let since_end = t.saturating_sub(self.call.end);
        // The quiet time before the sound.
        let quiet = begun.saturating_sub(self.call.end).saturating_sub(dt);
        let is_loud = scan.peak_db > self.threshold_db.max(self.keep_db());
        if !is_loud {
            self.low_db = self.low_db.min(scan.peak_db);
        }
        if is_loud && quiet < self.echo_gap && self.has_frequency(db, scan) {
            if scan.peak_db > self.call.peak_db - ECHO_UNDER_DB {
                self.call.gaps.push((self.call.end, begun));
                for (t, db) in std::mem::take(&mut self.held) {
                    let scan = self.scan(&db);
                    self.extend(&db, &scan, t);
                }
                self.extend(db, scan, t);
                self.state = State::Active;
                return None;
            }
            if quiet >= self.merge_gap && self.held.len() < RISE_COLUMNS {
                self.held.push((t, db.to_vec()));
                return None;
            }
        }
        if is_loud && quiet < self.merge_gap {
            self.extend(db, scan, t);
            self.state = State::Active;
            return None;
        }
        if since_end < self.merge_gap {
            return None;
        }
        if !is_loud && since_end < self.echo_gap && self.held.is_empty() {
            if scan.peak_db <= self.release_db {
                self.adapt(db, dt);
            }
            return None;
        }
        // Another sound, or none.
        let event = self.finish();
        for (at, db) in std::mem::take(&mut self.held) {
            let scan = self.scan(&db);
            match self.state {
                State::Active => self.extend(&db, &scan, at),
                _ => self.idle(&db, &scan, at, dt),
            }
        }
        match self.state {
            State::Active if scan.peak_db > self.keep_db() => self.extend(db, scan, t),
            State::Active => {
                self.low_db = scan.peak_db;
                self.state = State::Gap;
            }
            _ => self.idle(db, scan, t, dt),
        }
        event
    }

    /// The gaps that an echo made in the call last returned: the last loud
    /// column before each and the first one after it.
    pub fn gaps(&self) -> &[(u64, u64)] {
        &self.gaps
    }

    /// Whether a column has the frequency that the call in progress had last.
    fn has_frequency(&self, db: &[f32], scan: &Scan) -> bool {
        let hz = peak_position(db, scan.peak_bin) * self.bin_hz;
        (hz - self.call.last_hz).abs() <= ECHO_GAP_SHARE * self.call.last_hz
    }

    /// End a call in progress now (at the end of a recording, say) and
    /// return it if it is long enough.
    pub fn flush(&mut self) -> Option<CallEvent> {
        if self.is_active() {
            self.finish()
        } else {
            None
        }
    }

    /// Samples are missing between the last column and the next, because input
    /// was lost or analysis was paused. Call this once or more during the gap,
    /// with the analyzer restarted so that no column spans it.
    ///
    /// A call that had already gone quiet ends now and is returned if it is long
    /// enough. A call that was still loud stays in progress until the first column
    /// after the gap:
    /// - If that column is below the threshold, the call ended during the gap. It
    ///   is returned then, at the length it had reached.
    /// - If that column is above the threshold, the sound is taken to have continued,
    ///   and the call's length includes the gap. A steady sound therefore reaches the
    ///   longest call length and becomes background however often gaps cut it, and it
    ///   is not reported in pieces. The cost is that a call cut by a gap, and a second
    ///   call already sounding just after the gap, are reported as one call.
    /// - If the gap alone is longer than the longest call, the call is reported, and
    ///   the sound after the gap starts a new one.
    ///
    /// The floor is kept, because the background changes slowly, so there is no
    /// settling time after a gap and a call starting just after one is still found.
    /// A sound treated as background stays background until it goes quiet.
    pub fn gap(&mut self) -> Option<CallEvent> {
        self.after_gap = true;
        self.held.clear();
        if self.state == State::Gap {
            self.finish()
        } else {
            None
        }
    }

    /// The next column is digital silence: a [`gap`](Self::gap) where nothing is
    /// missing.
    pub fn silence(&mut self) -> Option<CallEvent> {
        if self.quiet.add_silent() {
            self.quiet.age();
        }
        self.gap()
    }

    fn ms_to_samples(&self, ms: f32) -> u64 {
        (ms.max(0.0) * 0.001 * self.sample_rate) as u64
    }

    /// Find the band's peak excess over the floor, averaged over 3 bins.
    fn scan(&self, db: &[f32]) -> Scan {
        let mut scan = Scan {
            peak_db: f32::MIN,
            peak_bin: self.band_bins.0,
        };
        self.for_each_excess(db, |k, e| {
            if e > scan.peak_db {
                scan.peak_db = e;
                scan.peak_bin = k;
            }
        });
        scan
    }

    /// Call `f(bin, excess)` for each bin in the band, with each bin's excess
    /// over its floor averaged with its two neighbours.
    fn for_each_excess(&self, db: &[f32], mut f: impl FnMut(usize, f32)) {
        let mean = &self.mean;
        let spread = &self.spread;
        let last = self.last_bin;
        let excess = |k: usize| db[k] - mean[k] - spread[k];
        let (lo, hi) = self.band_bins;
        let mut prev = excess(lo.saturating_sub(1));
        let mut cur = excess(lo);
        for k in lo..=hi {
            let next = excess((k + 1).min(last));
            f(k, (prev + cur + next) * (1.0 / 3.0));
            prev = cur;
            cur = next;
        }
    }

    /// Move the floor towards this column. Starts as a running average, so
    /// the first columns settle it quickly, then becomes an exponential
    /// average with the floor time constant.
    fn adapt(&mut self, db: &[f32], dt: u64) {
        if self.floor_updates == 0 {
            self.mean.copy_from_slice(db);
        } else {
            let running = 1.0 / (self.floor_updates as f32 + 1.0);
            let rate = running.max(dt as f32 * self.floor_rate).min(1.0);
            let pairs = self.mean.iter_mut().zip(self.spread.iter_mut());
            for ((m, s), &x) in pairs.zip(db) {
                let d = x - *m;
                *m += rate * d;
                *s = (*s + rate * (d.abs() - *s)).max(MIN_SPREAD_DB);
            }
        }
        self.floor_updates = self.floor_updates.saturating_add(1);
    }

    /// Lowers the floor of each bin where it is far over the quiet level.
    fn limit_floor(&mut self) {
        for bin in 0..=self.last_bin {
            let over = self.floor_db(bin) - (self.quiet.quiet_db(bin) + MAX_OVER_QUIET_DB);
            if over > 0.0 {
                // The deviation is too high for the same reason as the level.
                let spread = (self.spread[bin] - over / 2.0).max(MIN_SPREAD_DB);
                self.mean[bin] -= over - (self.spread[bin] - spread);
                self.spread[bin] = spread;
            }
        }
    }

    /// Handle a column with no call in progress.
    fn idle(&mut self, db: &[f32], scan: &Scan, t: u64, dt: u64) {
        self.state = State::Idle;
        let is_new = self.is_over_tail(scan.peak_db);
        if scan.peak_db > self.threshold_db && is_new {
            self.call.restart(t);
            self.extend(db, scan, t);
            self.state = State::Active;
        } else if self
            .tail
            .is_none_or(|(since, _)| t.saturating_sub(since) > self.max_call)
        {
            self.adapt(db, dt);
        }
    }

    /// The level above which the call in progress goes on.
    fn keep_db(&self) -> f32 {
        self.release_db.max(self.call.peak_db - FALL_DB)
    }

    /// Whether a column's level is not the reverberation of the last call.
    fn is_over_tail(&mut self, peak_db: f32) -> bool {
        let Some((since, low)) = self.tail else {
            return true;
        };
        if peak_db <= self.release_db || peak_db > low + RISE_DB {
            self.tail = None;
            return true;
        }
        self.tail = Some((since, low.min(peak_db)));
        false
    }

    /// Add a column above the release threshold to the call in progress.
    ///
    /// Which bins reached each level is recorded, because which level to
    /// report depends on the call's peak, which is known only at the end.
    /// Measuring from the call's peak keeps a loud call's range to its own
    /// frequencies: the FFT window's side lobes, and the spread of an abrupt
    /// start or end, clear the threshold far from them, but stay well below
    /// the peak.
    fn extend(&mut self, db: &[f32], scan: &Scan, t: u64) {
        let mut excess = std::mem::take(&mut self.excess);
        self.for_each_excess(db, |k, e| excess[k] = e);
        let threshold = self.threshold_db;
        let bin_hz = self.bin_hz;
        let last = self.last_bin;
        let call = &mut self.call;
        call.end = t;
        call.last_hz = peak_position(db, scan.peak_bin) * bin_hz;
        if scan.peak_db > call.peak_db {
            call.peak_db = scan.peak_db;
            call.peak_bin = scan.peak_bin;
            call.peak_freq_hz = peak_position(db, scan.peak_bin) * bin_hz;
        }
        // Average excess across the audible band.
        let (a0, a1) = (
            (self.audible_band_hz.0 / bin_hz) as usize,
            ((self.audible_band_hz.1 / bin_hz) as usize).min(last),
        );
        if a1 > a0 {
            let (mean, spread) = (&self.mean, &self.spread);
            let sum: f32 = (a0..a1).map(|k| db[k] - mean[k] - spread[k]).sum();
            call.audible_db = call.audible_db.max(sum / (a1 - a0) as f32);
        }
        let (lo, hi) = self.band_bins;
        for (k, &e) in excess.iter().enumerate().take(hi + 1).skip(lo) {
            if e > threshold {
                let top = (((e - threshold) / RANGE_STEP_DB) as usize).min(RANGE_LEVELS - 1);
                for level in 0..=top {
                    call.set(level, k);
                }
            }
        }
        self.excess = excess;
    }

    /// The call's frequency range at `level`, in bins: the stretch of bins
    /// that reached that level and runs unbroken (bridging gaps of up to
    /// `RANGE_GAP_BINS`) through the peak bin. A separate sound at the same
    /// moment in another part of the band, such as an insect at 20 kHz under
    /// a bat at 46 kHz, is left out.
    fn range_through_peak(&self, level: usize) -> (usize, usize) {
        let c = &self.call;
        let bits = c.level(level);
        let (lo, hi) = self.band_bins;
        let (mut a, mut b) = (c.peak_bin, c.peak_bin);
        let mut gap = 0;
        for k in (lo..c.peak_bin).rev() {
            if bit(bits, k) {
                a = k;
                gap = 0;
            } else {
                gap += 1;
                if gap > RANGE_GAP_BINS {
                    break;
                }
            }
        }
        gap = 0;
        for k in c.peak_bin + 1..=hi {
            if bit(bits, k) {
                b = k;
                gap = 0;
            } else {
                gap += 1;
                if gap > RANGE_GAP_BINS {
                    break;
                }
            }
        }
        (a, b)
    }

    fn finish(&mut self) -> Option<CallEvent> {
        self.state = State::Idle;
        self.tail = (self.low_db > self.release_db && self.low_db.is_finite())
            .then_some((self.call.end, self.low_db));
        self.low_db = f32::INFINITY;
        std::mem::swap(&mut self.gaps, &mut self.call.gaps);
        let c = &self.call;
        // The lowest level at or above (peak - range_db), and at most the
        // highest level any bin reached.
        let cutoff = (c.peak_db - self.range_db - self.threshold_db).max(0.0);
        let mut level = ((cutoff / RANGE_STEP_DB).ceil() as usize).min(RANGE_LEVELS - 1);
        while level > 0 && !bit(c.level(level), c.peak_bin) {
            level -= 1;
        }
        let (a, b) = self.range_through_peak(level);
        let c = &self.call;
        (c.end.saturating_sub(c.start) >= self.min_call).then_some(CallEvent {
            start_sample: c.start,
            end_sample: c.end,
            peak_freq_hz: c.peak_freq_hz,
            peak_db_above_floor: c.peak_db,
            audible_db_above_floor: c.audible_db,
            min_freq_hz: a as f32 * self.bin_hz,
            max_freq_hz: b as f32 * self.bin_hz,
        })
    }
}

/// Position of a peak near bin `k`, in bins, from a parabola through the dB
/// values of `k` and its neighbours. Returns `k` if it is not a local maximum.
pub(crate) fn peak_position(db: &[f32], k: usize) -> f32 {
    if k == 0 || k + 1 >= db.len() {
        return k as f32;
    }
    let (a, b, c) = (db[k - 1], db[k], db[k + 1]);
    let curve = a - 2.0 * b + c;
    if b < a || b < c || curve >= 0.0 {
        return k as f32;
    }
    k as f32 + (0.5 * (a - c) / curve).clamp(-0.5, 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::call_detect::spectrum::SpectrumAnalyzer;
    use crate::dsp::call_detect::test_util::{chirp, noise, sine, Butterworth};

    const FS: f32 = 192_000.0;
    const N: usize = 512;

    fn ms(t: f32) -> usize {
        (t * 0.001 * FS) as usize
    }

    fn new_detector() -> CallDetector {
        CallDetector::new(FS, N)
    }

    /// Run `x` through a 512-point analyzer and `det` in 480-sample blocks.
    fn detect(det: &mut CallDetector, x: &[f32]) -> Vec<CallEvent> {
        let mut an = SpectrumAnalyzer::new(FS, N);
        let mut events = Vec::new();
        for block in x.chunks(480) {
            an.push(block, |c| events.extend(det.process(c)));
        }
        events.extend(det.flush());
        events
    }

    fn add(x: &mut [f32], at: usize, s: &[f32]) {
        for (a, b) in x[at..].iter_mut().zip(s) {
            *a += b;
        }
    }

    /// 80 kHz down to 40 kHz in 5 ms.
    fn fm_call(amp: f32) -> Vec<f32> {
        chirp(FS, 80_000.0, 40_000.0, amp, ms(5.0))
    }

    fn assert_near(sample: u64, expect: usize, what: &str) {
        let err_ms = (sample as f32 - expect as f32) / FS * 1000.0;
        assert!(err_ms.abs() <= 1.0, "{what} off by {err_ms} ms");
    }

    #[test]
    fn the_default_band_stops_1_khz_below_nyquist() {
        assert_eq!(new_detector().band(), (15_000.0, 95_000.0));
        assert_eq!(
            CallDetector::new(384_000.0, 1024).band(),
            (15_000.0, 191_000.0)
        );
    }

    #[test]
    fn finds_an_fm_sweep_in_noise_once_with_its_times_and_range() {
        // Call at -20 dBFS in noise at -35 dBFS RMS.
        let mut x = noise(0.03, ms(300.0), 1);
        let t0 = ms(150.0);
        add(&mut x, t0, &fm_call(0.1));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 1, "{events:?}");
        let e = events[0];
        assert_near(e.start_sample, t0, "start");
        assert_near(e.end_sample, t0 + ms(5.0), "end");
        assert!((35_000.0..=45_000.0).contains(&e.min_freq_hz), "{e:?}");
        assert!((75_000.0..=85_000.0).contains(&e.max_freq_hz), "{e:?}");
        assert!((40_000.0..=80_000.0).contains(&e.peak_freq_hz), "{e:?}");
        assert!(e.peak_db_above_floor > DEFAULT_THRESHOLD_DB, "{e:?}");
    }

    #[test]
    fn a_loud_abrupt_call_reports_its_own_frequency_range() {
        // 42 dB above the floor, with no fade in or out: the FFT window's side
        // lobes clear the threshold well outside 40 to 80 kHz.
        let mut x = noise(0.003, ms(300.0), 3);
        let t0 = ms(150.0);
        add(&mut x, t0, &fm_call(0.1));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 1, "{events:?}");
        let e = events[0];
        assert!((35_000.0..=45_000.0).contains(&e.min_freq_hz), "{e:?}");
        assert!((75_000.0..=85_000.0).contains(&e.max_freq_hz), "{e:?}");
    }

    #[test]
    fn a_separate_sound_at_the_same_time_stays_out_of_the_range() {
        // A 60 to 45 kHz call over a quieter 20 kHz tone burst of the same length.
        let mut x = noise(0.003, ms(300.0), 4);
        let t0 = ms(150.0);
        add(&mut x, t0, &chirp(FS, 60_000.0, 45_000.0, 0.1, ms(6.0)));
        add(&mut x, t0, &sine(FS, 20_000.0, 0.03, ms(6.0)));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 1, "{events:?}");
        let e = events[0];
        assert!(e.min_freq_hz > 40_000.0, "{e:?}");
        assert!((55_000.0..=65_000.0).contains(&e.max_freq_hz), "{e:?}");
    }

    #[test]
    fn white_noise_alone_gives_no_events() {
        for (amp, seed) in [(0.03, 7), (0.3, 8)] {
            let events = detect(&mut new_detector(), &noise(amp, ms(2000.0), seed));
            assert!(events.is_empty(), "noise {amp}: {events:?}");
        }
    }

    #[test]
    fn steady_38khz_tone_is_absorbed_and_a_call_on_top_is_found() {
        let len = ms(1500.0);
        let mut x = noise(0.03, len, 3);
        add(&mut x, 0, &sine(FS, 38_000.0, 0.1, len));
        let t0 = ms(1200.0);
        add(&mut x, t0, &fm_call(0.1));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
        assert!(events[0].min_freq_hz > 38_500.0, "{:?}", events[0]);
    }

    #[test]
    fn tone_switching_on_is_treated_as_background() {
        let len = ms(2000.0);
        let mut x = noise(0.03, len, 4);
        let on = ms(300.0);
        add(&mut x, on, &sine(FS, 38_000.0, 0.3, len - on));
        let t0 = ms(1500.0);
        add(&mut x, t0, &fm_call(0.1));
        let mut det = new_detector();
        let events = detect(&mut det, &x);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
        // The tone's bins now have a floor near the tone's level.
        let tone_bin = (38_000.0 / (FS / N as f32) + 0.5) as usize;
        assert!(
            det.floor_db(tone_bin) > -16.0,
            "floor {}",
            det.floor_db(tone_bin)
        );
    }

    #[test]
    fn steady_insect_band_noise_is_absorbed() {
        // Loud noise from 20 to 35 kHz, all the time.
        let len = ms(1500.0);
        let mut band = noise(0.5, len, 5);
        let mut hp = Butterworth::highpass(4, FS, 20_000.0);
        let mut lp = Butterworth::lowpass(4, FS, 35_000.0);
        hp.process_in_place(&mut band);
        lp.process_in_place(&mut band);
        let mut x = noise(0.03, len, 6);
        add(&mut x, 0, &band);
        let t0 = ms(1000.0);
        add(&mut x, t0, &chirp(FS, 80_000.0, 50_000.0, 0.1, ms(5.0)));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
    }

    #[test]
    fn two_calls_20_ms_apart_give_two_events() {
        let mut x = noise(0.03, ms(300.0), 9);
        let (t0, t1) = (ms(150.0), ms(170.0));
        add(&mut x, t0, &fm_call(0.1));
        add(&mut x, t1, &fm_call(0.1));
        let events = detect(&mut new_detector(), &x);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_near(events[0].start_sample, t0, "first start");
        assert_near(events[1].start_sample, t1, "second start");
    }

    #[test]
    fn calls_closer_than_the_merge_gap_are_joined() {
        // Two 3 ms pulses with 6 ms between them.
        let pulse = chirp(FS, 70_000.0, 60_000.0, 0.1, ms(3.0));
        let mut x = noise(0.03, ms(300.0), 10);
        let (t0, t1) = (ms(150.0), ms(159.0));
        add(&mut x, t0, &pulse);
        add(&mut x, t1, &pulse);

        assert_eq!(detect(&mut new_detector(), &x).len(), 2);

        let mut det = new_detector();
        det.set_merge_gap_ms(10.0);
        let events = detect(&mut det, &x);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
        assert_near(events[0].end_sample, t1 + ms(3.0), "end");
    }

    #[test]
    fn calls_shorter_than_the_minimum_are_dropped() {
        let mut x = noise(0.03, ms(300.0), 11);
        add(&mut x, ms(150.0), &fm_call(0.1));
        let mut det = new_detector();
        det.set_min_call_ms(10.0);
        assert!(detect(&mut det, &x).is_empty());
    }

    #[test]
    fn calls_outside_the_band_are_ignored() {
        let mut x = noise(0.03, ms(300.0), 12);
        add(&mut x, ms(150.0), &fm_call(0.1));
        let mut det = new_detector();
        det.set_band(15_000.0, 35_000.0);
        assert!(detect(&mut det, &x).is_empty());
    }

    /// Run `x` through the analyzer and detector, leaving out `gap` samples at
    /// `at` as a host does when it skips analysis or loses input. The missing
    /// samples are taken out of the signal, so what follows joins it abruptly.
    fn detect_with_gap(x: &[f32], at: usize, gap: usize, hop: usize) -> Vec<CallEvent> {
        let mut an = SpectrumAnalyzer::new(FS, N);
        an.set_hop(hop);
        let mut det = new_detector();
        let mut events = Vec::new();
        for block in x[..at].chunks(256) {
            an.push(block, |c| events.extend(det.process(c)));
        }
        events.extend(det.gap());
        an.skip(gap as u64);
        for block in x[at + gap..].chunks(256) {
            an.push(block, |c| events.extend(det.process(c)));
        }
        events.extend(det.flush());
        events
    }

    /// 88 kHz for 18 ms, with soft ends.
    fn constant_call(amp: f32) -> Vec<f32> {
        let mut x = sine(FS, 88_000.0, amp, ms(18.0));
        let (n, edge) = (x.len(), ms(1.0));
        for i in 0..edge {
            x[i] *= i as f32 / edge as f32;
            x[n - 1 - i] *= i as f32 / edge as f32;
        }
        x
    }

    #[test]
    fn calls_at_one_frequency_do_not_hide_the_next_ones() {
        // The recording starts in a call, so the floor is learned from it.
        let mut x = noise(0.0003, ms(2000.0), 5);
        for i in 0..50 {
            add(&mut x, ms(40.0) * i, &constant_call(0.3));
        }
        let events = detect(&mut new_detector(), &x);
        let whole = |e: &&CallEvent| e.end_sample - e.start_sample > ms(14.0) as u64;
        let late = events.iter().filter(|e| e.start_sample > ms(200.0) as u64);
        // 45 calls start after 200 ms.
        assert!(late.filter(whole).count() >= 43, "{events:?}");
    }

    #[test]
    fn a_loud_call_with_long_reverberation_is_found() {
        let mut x = noise(0.0003, ms(1200.0), 6);
        add(&mut x, ms(500.0), &fm_call(0.5));
        // 200 ms of sound at the end of the call, from 20 dB under it, that loses
        // 30 dB in the first 100 ms.
        let mut tail = sine(FS, 41_000.0, 0.05, ms(200.0));
        for (i, v) in tail.iter_mut().enumerate() {
            *v *= 10f32.powf(-1.5 * i as f32 / ms(100.0) as f32);
        }
        add(&mut x, ms(505.0), &tail);
        let events = detect(&mut new_detector(), &x);
        let [call] = events[..] else {
            panic!("{events:?}")
        };
        assert_near(call.start_sample, ms(500.0), "start");
        assert!(call.end_sample < ms(600.0) as u64, "{call:?}");
    }

    /// Quiet ultrasonic noise under a loud 1 kHz tone. Jumping out of the tone
    /// at any phase makes a step, whose click is far above that noise.
    fn noise_under_a_loud_tone(len: usize, seed: u32) -> Vec<f32> {
        let mut x = noise(0.0003, len, seed);
        add(&mut x, 0, &sine(FS, 1_000.0, 0.05, len));
        x
    }

    #[test]
    fn a_gap_invents_no_call_and_keeps_the_floor() {
        let x = noise_under_a_loud_tone(ms(1500.0), 21);
        // Gaps from a fraction of a window to a quarter of a second, none a
        // whole number of the tone's periods.
        for gap in [100, 700, ms(30.0) + 50, ms(250.0) + 50] {
            let events = detect_with_gap(&x, ms(800.0), gap, 192);
            assert!(events.is_empty(), "gap of {gap} samples: {events:?}");
        }
    }

    #[test]
    fn without_a_restart_the_same_jump_is_a_false_call() {
        // The check that the test above tests something: the same signal and
        // jump, with no analyzer skip and no detector gap, gives false detections.
        let x = noise_under_a_loud_tone(ms(1500.0), 21);
        let at = ms(800.0);
        let joined: Vec<f32> = x[..at].iter().chain(&x[at + 700..]).copied().collect();
        let mut an = SpectrumAnalyzer::new(FS, N);
        an.set_hop(192);
        let mut det = new_detector();
        let mut events = Vec::new();
        for block in joined.chunks(256) {
            an.push(block, |c| events.extend(det.process(c)));
        }
        assert!(!events.is_empty());
    }

    #[test]
    fn a_sound_still_there_after_a_gap_stays_one_call() {
        // An 80 ms tone burst with 30 ms of it missing: one detection across the gap.
        let mut x = noise(0.03, ms(600.0), 22);
        let t0 = ms(300.0);
        add(&mut x, t0, &sine(FS, 50_000.0, 0.1, ms(80.0)));
        let events = detect_with_gap(&x, t0 + ms(30.0), ms(30.0), 192);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
        assert_near(events[0].end_sample, t0 + ms(80.0), "end");
    }

    #[test]
    fn a_call_that_ends_during_a_gap_is_reported_at_the_length_it_had_reached() {
        let mut x = noise(0.03, ms(600.0), 29);
        let t0 = ms(300.0);
        add(&mut x, t0, &sine(FS, 50_000.0, 0.1, ms(10.0)));
        let events = detect_with_gap(&x, t0 + ms(6.0), ms(30.0), 192);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
        assert!(events[0].end_sample <= (t0 + ms(6.0)) as u64, "{events:?}");
    }

    #[test]
    fn a_new_call_after_a_gap_longer_than_a_call_is_reported_separately() {
        let mut x = noise(0.03, ms(800.0), 30);
        let t0 = ms(300.0);
        let gap = ms(150.0);
        add(&mut x, t0, &sine(FS, 50_000.0, 0.1, ms(10.0)));
        add(
            &mut x,
            t0 + ms(6.0) + gap,
            &sine(FS, 50_000.0, 0.1, ms(10.0)),
        );
        let events = detect_with_gap(&x, t0 + ms(6.0), gap, 192);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(events[0].end_sample <= (t0 + ms(6.0)) as u64, "{events:?}");
    }

    /// Run `x` through the analyzer and detector with `skip` samples missing out of
    /// every `period`, as when analysis is skipped again and again.
    fn detect_with_repeated_gaps(x: &[f32], period: usize, skip: usize) -> Vec<CallEvent> {
        let mut an = SpectrumAnalyzer::new(FS, N);
        an.set_hop(192);
        let mut det = new_detector();
        let mut events = Vec::new();
        for (i, block) in x.chunks(256).enumerate() {
            let at = i * 256;
            if at % period < skip {
                events.extend(det.gap());
                an.skip(block.len() as u64);
            } else {
                an.push(block, |c| events.extend(det.process(c)));
            }
        }
        events.extend(det.flush());
        events
    }

    #[test]
    fn a_steady_sound_becomes_background_however_often_gaps_cut_it() {
        // Gaps from just under the longest call length apart to well under it.
        for (period, skip) in [
            (ms(99.0), ms(16.0)),
            (ms(60.0), ms(16.0)),
            (ms(30.0), ms(10.0)),
        ] {
            let mut x = noise(0.003, ms(10_000.0), 31);
            add(&mut x, ms(5_000.0), &sine(FS, 46_000.0, 0.05, ms(5_000.0)));
            let events = detect_with_repeated_gaps(&x, period, skip);
            assert!(
                events.is_empty(),
                "gaps of {skip} every {period}: {events:?}"
            );
        }
    }

    #[test]
    fn a_call_starting_just_after_a_gap_is_found_at_its_true_time() {
        let mut x = noise(0.03, ms(600.0), 23);
        let at = ms(300.0);
        let gap = ms(50.0);
        // Far enough after the jump for a whole window before the call.
        let t0 = at + gap + ms(5.0);
        add(&mut x, t0, &fm_call(0.1));
        let events = detect_with_gap(&x, at, gap, 192);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_near(events[0].start_sample, t0, "start");
    }

    #[test]
    fn a_long_gap_does_not_pull_the_floor_to_the_next_column() {
        // After a long gap the first column holds a loud call. The floor must
        // stay where it was, so the next call is still found.
        let mut x = noise(0.03, ms(4000.0), 24);
        let at = ms(400.0);
        let gap = ms(2500.0);
        let t0 = at + gap;
        add(&mut x, t0, &sine(FS, 50_000.0, 0.3, ms(5.0)));
        let t1 = t0 + ms(80.0);
        add(&mut x, t1, &fm_call(0.1));
        let events = detect_with_gap(&x, at, gap, 192);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_near(events[1].start_sample, t1, "second call");
    }

    #[test]
    fn calls_of_1_ms_are_found_at_hop_192() {
        // At hop 192 two loud columns span the 1 ms minimum.
        let mut x = noise(0.003, ms(1000.0), 25);
        let starts: Vec<usize> = (0..10).map(|i| ms(100.0) + i * ms(80.0) + i * 37).collect();
        for &t in &starts {
            let c = chirp(FS, 80_000.0, 40_000.0, 0.024, ms(1.0));
            add(&mut x, t, &c);
        }
        let mut an = SpectrumAnalyzer::new(FS, N);
        an.set_hop(192);
        let mut det = new_detector();
        let mut events = Vec::new();
        for block in x.chunks(256) {
            an.push(block, |c| events.extend(det.process(c)));
        }
        assert_eq!(events.len(), starts.len(), "{events:?}");
    }

    #[test]
    fn white_noise_alone_gives_no_events_at_hop_192() {
        for (amp, seed) in [(0.003, 26), (0.03, 27), (0.3, 28)] {
            let x = noise(amp, ms(30_000.0), seed);
            let mut an = SpectrumAnalyzer::new(FS, N);
            an.set_hop(192);
            let mut det = new_detector();
            let mut events = Vec::new();
            for block in x.chunks(256) {
                an.push(block, |c| events.extend(det.process(c)));
            }
            assert!(events.is_empty(), "noise {amp}: {events:?}");
        }
    }

    #[test]
    fn is_active_from_the_first_loud_column_until_the_call_ends() {
        let mut x = noise(0.03, ms(300.0), 13);
        let t0 = ms(150.0);
        add(&mut x, t0, &fm_call(0.1));
        let mut an = SpectrumAnalyzer::new(FS, N);
        let mut det = new_detector();
        let mut active = Vec::new();
        let mut events = Vec::new();
        an.push(&x, |c| {
            events.extend(det.process(c));
            active.push((c.centre_sample, det.active_start()));
        });
        assert_eq!(events.len(), 1);
        let e = events[0];
        let first = active.iter().find(|(_, a)| a.is_some()).unwrap();
        assert_eq!(first.0, e.start_sample);
        assert_eq!(first.1, Some(e.start_sample));
        // Active until the merge gap after the end has passed, then not.
        let last = active.iter().rev().find(|(_, a)| a.is_some()).unwrap();
        assert!(last.0 >= e.end_sample);
        assert!(last.0 < e.end_sample + ms(ECHO_GAP_MS) as u64);
    }
}
