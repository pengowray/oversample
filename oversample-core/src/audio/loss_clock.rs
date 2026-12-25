//! Measures how much sound was lost before the app got it.

/// Compares the sound that arrived with the time that passed. Lost sound never
/// arrives, so from then on the sound's time is behind the computer's by the
/// length of the lost part.
#[derive(Clone, Debug, Default)]
pub struct LossClock {
    /// How far the sound was behind in the latest whole window (ms, from an
    /// unknown start).
    latest: Option<f64>,
    /// The sum of the changes in it of [`LEAST_STEP_MS`] or more.
    lost_ms: f64,
    window: Option<Window>,
}

#[derive(Clone, Copy, Debug)]
struct Window {
    /// Times of its first and last block on the computer's clock (ms).
    start: f64,
    last: f64,
    /// The least that the sound was behind in it. The least, because a block can
    /// also be late and lose nothing.
    least: f64,
}

const WINDOW_MS: f64 = 2000.0;
/// A smaller change from one window to the next is two clocks that run at slightly
/// different rates (0.05% apart is 1 ms), and nothing is lost.
const LEAST_STEP_MS: f64 = 10.0;
/// A window that the recording's end cuts off counts from this length.
const LEAST_LAST_WINDOW_MS: f64 = 500.0;
/// A smaller loss is not reported, because blocks are late by different amounts:
/// this many seconds, and this part of the recording's length.
const LEAST_LOSS_SECS: f64 = 0.15;
const LEAST_LOSS_PART: f64 = 200e-6;

impl LossClock {
    /// The least loss that is told from late blocks in `secs` of sound.
    pub fn least_loss_secs(secs: f64) -> f64 {
        LEAST_LOSS_SECS + secs * LEAST_LOSS_PART
    }

    /// A block of sound arrived at `at` ms on the computer's clock. `sound_ms`: the
    /// length of all sound up to its end, from any fixed start.
    pub fn block(&mut self, sound_ms: f64, at: f64) {
        let behind = at - sound_ms;
        match &mut self.window {
            Some(w) if at - w.start < WINDOW_MS => {
                w.least = w.least.min(behind);
                w.last = at;
            }
            _ => {
                self.end_window();
                self.window = Some(Window {
                    start: at,
                    last: at,
                    least: behind,
                });
            }
        }
    }

    /// Compares the current window with the one before it. The next block starts a
    /// new one. For a moment when sound is known to be lost: the sound before it
    /// and the sound after it are then in different windows.
    pub fn end_window(&mut self) {
        if let Some(w) = self.window.take() {
            let step = w.least - self.latest.replace(w.least).unwrap_or(w.least);
            if step.abs() >= LEAST_STEP_MS {
                self.lost_ms += step;
            }
        }
    }

    /// Ends the last window of a recording. It is left out when it is too short to
    /// tell late blocks from lost ones.
    pub fn end_last_window(&mut self) {
        if self
            .window
            .is_some_and(|w| w.last - w.start >= LEAST_LAST_WINDOW_MS)
        {
            self.end_window();
        }
    }

    /// The sound lost in the windows that have ended, in ms. Can be a little below 0.
    pub fn lost_ms(&self) -> f64 {
        self.lost_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 80 ms blocks for `secs`. `behind`: how late each is, in ms.
    fn clock(secs: f64, behind: impl Fn(usize) -> f64) -> LossClock {
        let mut clock = LossClock::default();
        for i in 1..=(secs / 0.08) as usize {
            let sound_ms = i as f64 * 80.0;
            clock.block(sound_ms, 5e9 + sound_ms + behind(i));
        }
        clock
    }

    #[test]
    fn a_loss_in_the_last_window_counts_when_the_window_is_long_enough() {
        // Windows of 2 s; 1 s of sound is lost after 4 s.
        let lost = |secs: f64| {
            let mut clock = clock(secs, |i| if i > 50 { 1000.0 } else { 0.0 });
            clock.end_last_window();
            clock.lost_ms()
        };
        assert_eq!(lost(4.4), 0.0);
        assert!((lost(5.0) - 1000.0).abs() < 1.0);
    }

    #[test]
    fn a_known_loss_ends_the_window_it_is_in() {
        // 0.3 s lost after 0.8 s, in a recording of 1.6 s: both are in one window.
        let behind = |i: usize| if i > 10 { 300.0 } else { 0.0 };
        let mut one_window = clock(1.6, behind);
        one_window.end_last_window();
        assert_eq!(one_window.lost_ms(), 0.0);

        let mut clock = LossClock::default();
        for i in 1..=20 {
            if i == 11 {
                clock.end_window();
            }
            let sound_ms = i as f64 * 80.0;
            clock.block(sound_ms, sound_ms + behind(i));
        }
        clock.end_last_window();
        assert!((clock.lost_ms() - 300.0).abs() < 1.0);
    }
}
