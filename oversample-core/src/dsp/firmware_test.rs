//! What the tests for one recorder's firmware ([`pipistrelle`](super::pipistrelle)
//! and [`audiomoth`](super::audiomoth)) share: the pieces of the audio they
//! read, and why a test can't apply to a file.

/// Samples in one piece.
pub const WINDOW: usize = 8192;
/// Samples left out at the start of the audio.
pub const WARMUP: usize = 1024;
/// Most pieces tested, spread evenly over the audio.
pub const MAX_WINDOWS: usize = 6;
/// Fewest samples a test needs.
pub const MIN_SAMPLES: usize = WARMUP + WINDOW * 2;

/// Why a test can't apply to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// The file does not hold 16-bit whole numbers.
    Format,
    /// The sample rate is not one that the firmware records at.
    SampleRate,
    /// Fewer than [`MIN_SAMPLES`] samples.
    TooShort,
    /// The lowest bits of every sample are 0, so AudioMoth's test can match
    /// whichever recorder made the file: every setting whose gain is no more
    /// than the samples' common factor fits.
    EmptyLowBits,
    /// Every piece is quieter than AudioMoth's test needs.
    TooQuiet,
    /// The samples of every piece hardly change, so Pipistrelle's test would
    /// match whichever recorder made the file.
    Silent,
}
