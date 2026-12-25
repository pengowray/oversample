//! The time, and the waits between two slices of work.

#[cfg(not(test))]
pub(crate) use crate::canvas::tile_work::now_ms;
#[cfg(not(test))]
pub(super) use crate::canvas::tile_work::{next_other_slice, next_scan_slice};
#[cfg(test)]
pub(crate) use without_browser::now_ms;
#[cfg(test)]
pub(super) use without_browser::{next_other_slice, next_scan_slice};

/// The unit tests run without a browser. Each look at the clock is a
/// millisecond later, and each slice ends at the next [`Pace::rest`].
///
/// [`Pace::rest`]: oversample_core::measure::Pace::rest
#[cfg(test)]
mod without_browser {
    use std::cell::Cell;
    use std::task::Poll;

    thread_local! {
        static NOW: Cell<f64> = const { Cell::new(0.0) };
    }

    pub fn now_ms() -> f64 {
        NOW.with(|n| n.replace(n.get() + 1.0))
    }

    /// Other tasks run, then this one goes on.
    pub async fn next_scan_slice(_: Option<i32>) -> f64 {
        let mut waited = false;
        std::future::poll_fn(|_| {
            if std::mem::replace(&mut waited, true) {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
        0.0
    }

    pub async fn next_other_slice() -> f64 {
        next_scan_slice(None).await
    }
}
