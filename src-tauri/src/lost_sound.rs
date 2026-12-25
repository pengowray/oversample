//! Works out how much sound a recording lacks because it never reached the app.
//!
//! Most losses give no error, or one that does not say how much was lost, so the
//! sound that arrived is compared with the time that passed ([`LossClock`]):
//!
//! - cpal reports an overrun (`ErrorKind::Xrun`) without its length. On Android it
//!   can't report one: AAudio's count stays at 0 for the kind of stream cpal opens.
//!   A disconnect ends the recording ([`LossMeter::mic_gone`]).
//! - A USB mic read by the app (`usb_audio.rs`) loses sound without any error when
//!   the reading thread is late and no transfer is waiting, and while a stalled
//!   stream is started again.
//!
//! Failed USB packets are counted, because a few of them at a time are too short
//! for the clock to see.
//!
//! Sound lost during the pre-roll is not counted: the count starts when Record is
//! pressed.

use oversample_core::audio::loss_clock::LossClock;
use oversample_ipc::mic::{LostSound, RecordingSource};

/// No sound for this long before the stop means that the mic had stopped sending
/// it. Blocks normally arrive several times a second.
const MIC_STOPPED_MS: f64 = 1000.0;

/// The least loss that is reported when it is certain that sound was lost. The
/// message and the metadata give tenths of a second.
const LEAST_CERTAIN_SECS: f64 = 0.05;

/// The sound that arrived for the current recording.
#[derive(Clone, Debug, Default)]
pub struct LossMeter {
    clock: LossClock,
    /// Frames that arrived, and those that failed packets would have had.
    frames: f64,
    failed_frames: f64,
    /// When the latest block arrived ([`now_ms`]).
    last_block: Option<f64>,
    /// The audio system said that it dropped sound.
    overrun: bool,
    /// The mic was disconnected, which ended the recording.
    mic_gone: bool,
}

impl LossMeter {
    /// `frames` frames arrived at `at` ms.
    pub fn block(&mut self, frames: usize, sample_rate: u32, at: f64) {
        self.frames += frames as f64;
        self.clock
            .block(self.frames / f64::from(sample_rate) * 1000.0, at);
        self.last_block = Some(at);
    }

    /// Packets failed that would have had `frames` frames. Called before
    /// [`Self::block`] for the packets that arrived with them.
    pub fn failed(&mut self, frames: f64) {
        self.frames += frames;
        self.failed_frames += frames;
    }

    /// The audio system reports that it dropped sound.
    pub fn overrun(&mut self) {
        self.overrun = true;
        self.clock.end_window();
    }

    /// The mic was disconnected. The recording ends with the last block, so the time
    /// from then to the stop is not missing from it.
    pub fn mic_gone(&mut self) {
        self.mic_gone = true;
    }

    /// How long before `now` the recording ended, in ms: 0 unless the mic was
    /// disconnected.
    pub fn ended_before(&self, now: f64) -> f64 {
        match self.last_block {
            Some(last) if self.mic_gone => (now - last).max(0.0),
            _ => 0.0,
        }
    }

    /// What a recording that stops at `now` ms lacks. `None` when it lacks nothing,
    /// or too little to tell from late blocks.
    pub fn at_stop(
        &self,
        source: RecordingSource,
        sample_rate: u32,
        now: f64,
    ) -> Option<LostSound> {
        let now = now - self.ended_before(now);
        let mut clock = self.clock.clone();
        if self.overrun {
            clock.end_window();
        } else {
            clock.end_last_window();
        }
        let rate = f64::from(sample_rate.max(1));
        let least = if self.overrun {
            LEAST_CERTAIN_SECS
        } else {
            LossClock::least_loss_secs(self.frames / rate)
        };
        let measured = Some(clock.lost_ms() / 1000.0).filter(|&secs| secs > least);
        let silent_ms = self.last_block.map_or(0.0, |last| now - last);
        let mic_stopped = silent_ms >= MIC_STOPPED_MS;
        let secs = measured.unwrap_or(0.0)
            + self.failed_frames / rate
            + if mic_stopped { silent_ms / 1000.0 } else { 0.0 };
        (secs >= LEAST_CERTAIN_SECS).then_some(LostSound {
            source,
            secs,
            mic_stopped,
        })
    }
}

/// The computer's clock in ms, from any fixed start. It also counts the time that
/// the computer was asleep, and setting the time of day does not change it.
pub fn now_ms() -> f64 {
    #[cfg(unix)]
    {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
        // On macOS this one counts the time asleep.
        #[cfg(target_vendor = "apple")]
        const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC_RAW;
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
        const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is valid for writes. The clock exists on every system the
        // app runs on; if it did not, `ts` would stay 0 and nothing would be
        // reported.
        unsafe { libc::clock_gettime(CLOCK, &mut ts) };
        ts.tv_sec as f64 * 1000.0 + ts.tv_nsec as f64 / 1e6
    }
    // Windows counts the time asleep in `Instant`.
    #[cfg(not(unix))]
    {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;
    /// 20 ms.
    const FRAMES: usize = 960;

    /// Blocks of 20 ms for `secs`, each `late` ms after its sound.
    fn meter(secs: f64, late: impl Fn(usize) -> f64) -> (LossMeter, f64) {
        let mut meter = LossMeter::default();
        let mut now = 0.0;
        for i in 1..=(secs * 50.0) as usize {
            now = 7e6 + i as f64 * 20.0 + late(i);
            meter.block(FRAMES, RATE, now);
        }
        (meter, now)
    }

    fn at_stop(meter: &LossMeter, now: f64) -> Option<LostSound> {
        meter.at_stop(RecordingSource::Cpal, RATE, now)
    }

    #[test]
    fn a_whole_recording_lacks_nothing() {
        let (meter, now) = meter(20.0, |_| 0.0);
        assert_eq!(at_stop(&meter, now + 20.0), None);
        // Blocks that arrive late, up to 0.6 s, and then all at once.
        let (meter, now) = self::meter(20.0, |i| (30 - i % 31) as f64 * 20.0);
        assert_eq!(at_stop(&meter, now + 20.0), None);
        // The mic's clock is 0.1% slow, for an hour: 3.6 s.
        let (meter, now) = self::meter(3600.0, |i| i as f64 * 0.02);
        assert_eq!(at_stop(&meter, now + 20.0), None);
        assert_eq!(at_stop(&LossMeter::default(), 1e9), None);
    }

    #[test]
    fn sound_that_never_arrives_is_missing() {
        let (meter, now) = meter(10.0, |i| if i > 200 { 1500.0 } else { 0.0 });
        let lost = at_stop(&meter, now + 20.0).unwrap();
        assert!((lost.secs - 1.5).abs() < 0.01, "{lost:?}");
        assert!(!lost.mic_stopped);
        assert_eq!(lost.source, RecordingSource::Cpal);
    }

    /// 0.1 s is too little to tell from late blocks, unless the audio system says
    /// that it dropped sound.
    #[test]
    fn a_reported_overrun_makes_a_short_loss_certain() {
        let run = |reported: bool| {
            let mut meter = LossMeter::default();
            let mut now = 0.0;
            for i in 1..=60 {
                if reported && i == 31 {
                    meter.overrun();
                }
                now = i as f64 * 20.0 + if i > 30 { 100.0 } else { 0.0 };
                meter.block(FRAMES, RATE, now);
            }
            at_stop(&meter, now)
        };
        assert_eq!(run(false), None);
        assert!((run(true).unwrap().secs - 0.1).abs() < 0.001);
    }

    #[test]
    fn an_overrun_that_lost_nothing_is_not_reported() {
        let (mut meter, now) = meter(3.0, |_| 0.0);
        meter.overrun();
        meter.block(FRAMES, RATE, now + 20.0);
        assert_eq!(at_stop(&meter, now + 30.0), None);
    }

    #[test]
    fn a_mic_that_stops_before_the_recording_is_reported() {
        let (meter, now) = meter(5.0, |_| 0.0);
        let lost = at_stop(&meter, now + 12_000.0).unwrap();
        assert!(lost.mic_stopped);
        assert!((lost.secs - 12.0).abs() < 0.01, "{lost:?}");
        assert_eq!(at_stop(&meter, now + 900.0), None);
    }

    /// The recording ends when the mic is disconnected, however late the stop is.
    #[test]
    fn a_disconnected_mic_ends_the_recording() {
        let (mut meter, now) = meter(5.0, |_| 0.0);
        assert_eq!(meter.ended_before(now + 12_000.0), 0.0);
        meter.mic_gone();
        assert_eq!(at_stop(&meter, now + 12_000.0), None);
        assert_eq!(meter.ended_before(now + 12_000.0), 12_000.0);
        // Sound that was lost before that is still missing.
        let (mut meter, now) = self::meter(10.0, |i| if i > 200 { 1500.0 } else { 0.0 });
        meter.mic_gone();
        let lost = at_stop(&meter, now + 12_000.0).unwrap();
        assert!((lost.secs - 1.5).abs() < 0.01, "{lost:?}");
        assert!(!lost.mic_stopped);
        assert_eq!(LossMeter::default().ended_before(1e9), 0.0);
    }

    #[test]
    fn failed_packets_are_counted_once() {
        // One packet of 1 ms in every 20 ms fails, for 10 s.
        let mut meter = LossMeter::default();
        let mut now = 0.0;
        for i in 1..=500 {
            now = i as f64 * 20.0;
            meter.failed(48.0);
            meter.block(FRAMES - 48, RATE, now);
        }
        let lost = meter.at_stop(RecordingSource::Usb, RATE, now).unwrap();
        assert!((lost.secs - 0.5).abs() < 0.001, "{lost:?}");
        // 20 ms in all is too little to give in tenths of a second.
        let (mut meter, now) = self::meter(5.0, |_| 0.0);
        meter.failed(960.0);
        assert_eq!(at_stop(&meter, now), None);
    }

    #[test]
    fn the_clock_runs_in_milliseconds() {
        let start = now_ms();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let took = now_ms() - start;
        assert!((50.0..5000.0).contains(&took), "{took}");
    }
}
