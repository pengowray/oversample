//! Reading a long region of a file a piece at a time, for measurements that
//! need every sample of it at once (wSNR and the firmware tests of the Data
//! analysis tab). A streamed file's chunk cache holds 128 MB, so a long region
//! is loaded and read in pieces.

use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_source::{is_streaming, read_views_ready};

/// Frames read at a time: two chunks of a streamed WAV file's cache.
pub const PIECE_FRAMES: usize = 1 << 19;

/// Load and read `[start, start + len)` for each of `views`, a piece at a
/// time. Stops at the first piece that can't be loaded (after one more
/// try), so the vectors can be shorter than `len`; they are all the same
/// length. `None` when `live()` returns false after a piece: the caller no
/// longer wants the samples. A streamed file gives the browser a turn
/// between pieces; a file held in memory is read straight through.
pub async fn read_views_in_pieces(
    source: &dyn AudioSource,
    views: &[ChannelView],
    start: u64,
    len: usize,
    live: impl Fn() -> bool,
) -> Option<Vec<Vec<f32>>> {
    let streaming = is_streaming(source);
    let mut out: Vec<Vec<f32>> = views.iter().map(|_| Vec::with_capacity(len)).collect();
    let mut at = 0usize;
    while at < len {
        let n = PIECE_FRAMES.min(len - at);
        let mut read = None;
        for attempt in 0..2 {
            if attempt > 0 {
                crate::web_util::sleep_ms(200).await;
                if !live() {
                    return None;
                }
            }
            read = read_views_ready(source, views, start + at as u64, n)
                .await
                .views;
            if read.is_some() {
                break;
            }
        }
        if !live() {
            return None;
        }
        let Some(read) = read else {
            log::warn!(
                "samples from frame {} could not be loaded; read stops there",
                start + at as u64
            );
            break;
        };
        let got = read.iter().map(Vec::len).min().unwrap_or(0);
        for (o, r) in out.iter_mut().zip(&read) {
            o.extend_from_slice(&r[..got]);
        }
        at += n;
        // Past the end of the file.
        if got < n {
            break;
        }
        if streaming {
            crate::web_util::yield_now().await;
            if !live() {
                return None;
            }
        }
    }
    Some(out)
}
