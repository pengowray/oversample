// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Streamed sources that decode their file one chunk at a time.
//!
//! A [`ChunkedSource`] keeps the first 30 s of the file in memory. Any other
//! chunk of [`CHUNK_FRAMES`] frames is decoded when it is read, by a
//! [`ChunkDecoder`] that can start anywhere in the file, and goes to an LRU
//! cache. A chunk that was evicted is decoded again the next time it is read,
//! so every part of the file can be read in any order.
//!
//! Chunk `k` always holds frames `k * CHUNK_FRAMES ..` of the file: the
//! decoder places samples by their position in the file, never by how much it
//! has decoded so far.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use super::streaming_source::{mix_to_mono, CachedChunk, ChunkCache, CHUNK_FRAMES};
use crate::audio::channel_layout::ChannelLayout;
use crate::audio::source::{
    read_mixed, view_read, AudioSource, ChannelView, ViewRead, DEFAULT_ANALYSIS_WINDOW_SECS,
};

/// Decodes any span of frames of one file.
#[allow(async_fn_in_trait)] // only used single-threaded, with spawn_local
pub trait ChunkDecoder {
    /// Decode frames `[start, end)`: exactly `(end - start) * channels`
    /// interleaved samples. Parts that fail to decode are zeros, and the
    /// decoder logs them. `Err` when nothing usable could be decoded.
    async fn decode_span(&self, start: u64, end: u64) -> Result<Vec<f32>, String>;
}

thread_local! {
    /// Chunks decoded by every chunked source, and chunks read by streamed
    /// WAV files, since the page loaded. The end-to-end tests read it to
    /// check that decoding stops once nothing reads the file, and how often
    /// each chunk is read.
    static CHUNK_DECODES: Cell<u64> = const { Cell::new(0) };
}

/// Chunks decoded by every chunked source and read by streamed WAV files so
/// far.
pub fn chunk_decode_count() -> u64 {
    CHUNK_DECODES.with(|c| c.get())
}

/// Count one chunk read by a streamed WAV file.
pub(crate) fn count_wav_chunk_read() {
    CHUNK_DECODES.with(|c| c.set(c.get() + 1));
}

/// A streamed file read through a [`ChunkDecoder`].
pub struct ChunkedSource<D> {
    decoder: D,
    /// Format name for log lines ("MP3", "Ogg", "FLAC").
    label: &'static str,
    sample_rate: u32,
    channels: u32,
    layout: Option<ChannelLayout>,
    total_frames: u64,
    head_mono: Arc<Vec<f32>>,
    head_raw: Option<Arc<Vec<f32>>>,
    head_frames: usize,
    cache: RefCell<ChunkCache>,
    /// Chunks whose decode failed. They are not decoded again, so a damaged
    /// part of a file is logged once and reads stop asking for it.
    failed: RefCell<HashSet<u64>>,
}

// SAFETY: required by AudioSource: Send + Sync, but this holds RefCell
// caches and decoder state, so it is NOT inherently Sync. Sound ONLY because
// the app is single-threaded (WASM) and the source is touched from that one
// thread. Invariant: never call a read_* method while an internal
// cache.borrow_mut() is alive (see the ChannelView::Difference recursion in
// read_samples).
unsafe impl<D> Send for ChunkedSource<D> {}
unsafe impl<D> Sync for ChunkedSource<D> {}

impl<D> std::fmt::Debug for ChunkedSource<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChunkedSource")
            .field("format", &self.label)
            .field("total_frames", &self.total_frames)
            .field("head_frames", &self.head_frames)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish()
    }
}

impl<D: ChunkDecoder> ChunkedSource<D> {
    /// Decode the first 30 s of the file (or all of it, if shorter) into
    /// memory and make the source. `total_frames` is the file's exact length,
    /// and `layout` is for files with more than 2 channels.
    pub(crate) async fn open(
        decoder: D,
        label: &'static str,
        sample_rate: u32,
        channels: u32,
        layout: Option<ChannelLayout>,
        total_frames: u64,
    ) -> Result<Self, String> {
        let ch = channels.max(1) as usize;
        let head_target =
            ((DEFAULT_ANALYSIS_WINDOW_SECS * sample_rate as f64) as u64).min(total_frames);
        let mut head = Vec::with_capacity(head_target as usize * ch);
        let mut at = 0u64;
        while at < head_target {
            let end = (at + CHUNK_FRAMES as u64).min(head_target);
            head.extend_from_slice(&decoder.decode_span(at, end).await?);
            at = end;
            crate::canvas::tile_cache::yield_to_browser().await;
        }
        let (head_mono, head_raw) = if ch == 1 {
            (head, None)
        } else {
            (mix_to_mono(&head, ch), Some(head))
        };
        let head_frames = head_mono.len();
        Ok(Self {
            decoder,
            label,
            sample_rate,
            channels: ch as u32,
            layout,
            total_frames,
            head_mono: Arc::new(head_mono),
            head_raw: head_raw.map(Arc::new),
            head_frames,
            cache: RefCell::new(ChunkCache::new()),
            failed: RefCell::new(HashSet::new()),
        })
    }

    /// The mono mix of the first 30 s, shared with the source.
    pub fn head_mono(&self) -> Arc<Vec<f32>> {
        self.head_mono.clone()
    }

    /// Hold at most `max_bytes` of decoded chunks, dropping the ones held
    /// now. Tests use a small budget to make chunks get evicted.
    #[cfg(test)]
    pub(crate) fn set_cache_budget(&self, max_bytes: usize) {
        *self.cache.borrow_mut() = ChunkCache::with_budget(max_bytes);
    }

    /// Drop every decoded chunk. The next read decodes them again.
    #[cfg(test)]
    pub(crate) fn decoder(&self) -> &D {
        &self.decoder
    }

    pub fn clear_cache(&self) {
        self.cache.borrow_mut().clear();
    }

    /// Frames `[start, end)` of chunk `idx`.
    fn chunk_span(&self, idx: u64) -> (u64, u64) {
        let start = idx * CHUNK_FRAMES as u64;
        (start, (start + CHUNK_FRAMES as u64).min(self.total_frames))
    }

    /// True when `[start_frame, start_frame + len)` can be read without
    /// returning silence for missing chunks.
    pub fn region_ready(&self, start_frame: u64, len: usize) -> bool {
        let end = (start_frame + len as u64).min(self.total_frames);
        self.cache
            .borrow()
            .covers(self.head_frames as u64, start_frame, end)
    }

    /// Decode every chunk of `[start_frame, start_frame + len)` that is not
    /// cached. Every chunk of the region is held until the end and put back
    /// if a later decode (this one's or another task's) evicted it, so a read
    /// straight after this returns real samples.
    pub async fn prefetch_region(&self, start_frame: u64, len: usize) {
        let end_frame = (start_frame + len as u64).min(self.total_frames);
        if end_frame <= self.head_frames as u64 {
            return;
        }
        let fetch_start = start_frame.max(self.head_frames as u64);
        let first_chunk = fetch_start / CHUNK_FRAMES as u64;
        let last_chunk = (end_frame - 1) / CHUNK_FRAMES as u64;

        let mut held: Vec<(u64, Rc<CachedChunk>)> = Vec::new();
        for idx in first_chunk..=last_chunk {
            if let Some(chunk) = self.cache.borrow_mut().get_rc(idx) {
                held.push((idx, chunk));
                continue;
            }
            if self.failed.borrow().contains(&idx) {
                continue;
            }
            let (start, end) = self.chunk_span(idx);
            CHUNK_DECODES.with(|c| c.set(c.get() + 1));
            match self.decoder.decode_span(start, end).await {
                Ok(samples) => {
                    let ch = self.channels as usize;
                    let complete = samples.len() == (end - start) as usize * ch;
                    if !complete {
                        log::warn!(
                            "{}: chunk {} decoded {} of {} frames",
                            self.label,
                            idx,
                            samples.len() / ch,
                            end - start
                        );
                    }
                    let (mono, raw) = if ch == 1 {
                        (samples, None)
                    } else {
                        (mix_to_mono(&samples, ch), Some(samples))
                    };
                    let chunk = Rc::new(CachedChunk {
                        mono,
                        raw,
                        complete,
                    });
                    self.cache.borrow_mut().insert_rc(idx, chunk.clone());
                    held.push((idx, chunk));
                }
                Err(e) => {
                    log::warn!(
                        "{}: could not decode frames {}..{} (chunk {}): {}",
                        self.label,
                        start,
                        end,
                        idx,
                        e
                    );
                    self.failed.borrow_mut().insert(idx);
                }
            }
            if idx < last_chunk {
                crate::canvas::tile_cache::yield_to_browser().await;
            }
        }

        // No await from here on.
        let mut cache = self.cache.borrow_mut();
        for (idx, chunk) in held {
            if cache.contains(idx) {
                cache.touch(idx);
            } else {
                cache.insert_rc(idx, chunk);
            }
        }
    }
}

impl<D> ChunkedSource<D> {
    fn read_head_mono(&self, start: u64, buf: &mut [f32]) -> usize {
        let start = start as usize;
        let n = buf.len().min(self.head_frames.saturating_sub(start));
        buf[..n].copy_from_slice(&self.head_mono[start..start + n]);
        n
    }

    fn read_head_channel(&self, ch: u32, start: u64, buf: &mut [f32]) -> usize {
        let start = start as usize;
        let n = buf.len().min(self.head_frames.saturating_sub(start));
        if let Some(raw) = &self.head_raw {
            let channels = self.channels as usize;
            for (i, out) in buf[..n].iter_mut().enumerate() {
                *out = raw[(start + i) * channels + ch as usize];
            }
        } else {
            buf[..n].copy_from_slice(&self.head_mono[start..start + n]);
        }
        n
    }

    /// Read cached frames from `start` into `buf`, one channel (`Some`) or
    /// the mono mix (`None`). Frames that are not cached read as silence.
    fn read_cached(&self, ch: Option<u32>, start: u64, buf: &mut [f32]) -> usize {
        let end = (start + buf.len() as u64).min(self.total_frames);
        if end <= start {
            return 0;
        }
        let total_to_read = (end - start) as usize;
        let channels = self.channels as usize;
        let mut written = 0usize;
        let mut cache = self.cache.borrow_mut();
        while written < total_to_read {
            let frame = start + written as u64;
            let idx = frame / CHUNK_FRAMES as u64;
            let offset = (frame % CHUNK_FRAMES as u64) as usize;
            let chunk_end = ((idx + 1) * CHUNK_FRAMES as u64).min(self.total_frames);
            let to_read = ((chunk_end - frame) as usize).min(total_to_read - written);
            let out = &mut buf[written..written + to_read];
            out.fill(0.0);
            if let Some(chunk) = cache.get(idx) {
                match (ch, &chunk.raw) {
                    (Some(c), Some(raw)) => {
                        let avail = (raw.len() / channels).saturating_sub(offset).min(to_read);
                        for (i, o) in out[..avail].iter_mut().enumerate() {
                            *o = raw[(offset + i) * channels + c as usize];
                        }
                    }
                    _ => {
                        let avail = chunk.mono.len().saturating_sub(offset).min(to_read);
                        out[..avail].copy_from_slice(&chunk.mono[offset..offset + avail]);
                    }
                }
            }
            written += to_read;
        }
        total_to_read
    }

    /// Read `buf.len()` frames from `start`, from the head and the cache.
    fn read_view(&self, ch: Option<u32>, start: u64, buf: &mut [f32]) -> usize {
        let head_end = self.head_frames as u64;
        let end = start + buf.len() as u64;
        let read_head = |b: &mut [f32], s: u64| match ch {
            Some(c) => self.read_head_channel(c, s, b),
            None => self.read_head_mono(s, b),
        };
        if end <= head_end {
            read_head(buf, start)
        } else if start >= head_end {
            self.read_cached(ch, start, buf)
        } else {
            let head_part = (head_end - start) as usize;
            read_head(&mut buf[..head_part], start);
            self.read_cached(ch, head_end, &mut buf[head_part..]);
            buf.len()
        }
    }
}

impl<D: 'static> AudioSource for ChunkedSource<D> {
    fn total_samples(&self) -> u64 {
        self.total_frames
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channel_count(&self) -> u32 {
        self.channels
    }

    fn channel_layout(&self) -> Option<ChannelLayout> {
        self.layout
    }

    fn is_fully_loaded(&self) -> bool {
        false
    }

    fn read_samples(&self, channel: ChannelView, start: u64, buf: &mut [f32]) -> usize {
        let end = (start + buf.len() as u64).min(self.total_frames);
        if end <= start {
            return 0;
        }
        let total_len = (end - start) as usize;
        let buf = &mut buf[..total_len];
        let channel = match view_read(self, channel) {
            ViewRead::Direct(view) => view,
            ViewRead::Mixed(parts) => return read_mixed(self, &parts, start, buf),
        };
        match channel {
            ChannelView::Channel(ch) => self.read_view(Some(ch), start, buf),
            ChannelView::Difference => {
                // Each read below releases its cache borrow before returning,
                // so these calls do not overlap a borrow.
                let mut left = vec![0.0f32; total_len];
                let mut right = vec![0.0f32; total_len];
                self.read_view(Some(0), start, &mut left);
                self.read_view(Some(1), start, &mut right);
                for (o, (l, r)) in buf.iter_mut().zip(left.iter().zip(&right)) {
                    *o = l - r;
                }
                total_len
            }
            _ => self.read_view(None, start, buf),
        }
    }

    fn as_contiguous(&self) -> Option<&[f32]> {
        None
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// Minimal executor for the sources' async methods in host tests. Off-WASM
/// the awaited futures (in-memory "reads" and the no-op `yield_to_browser`)
/// never park, so polling with a no-op waker drives them to completion.
#[cfg(test)]
pub(crate) fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    const VTABLE: RawWakerVTable = RawWakerVTable::new(
        |_| RawWaker::new(std::ptr::null(), &VTABLE),
        |_| {},
        |_| {},
        |_| {},
    );
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    //! Checks shared by the host tests of the chunked sources: every frame
    //! read in several orders, with eviction, against a reference decode.

    use super::*;
    use crate::audio::streaming_source::read_views_ready;

    /// Per-channel reference samples (interleaved) and its channel count.
    pub(crate) struct Reference {
        pub interleaved: Vec<f32>,
        pub channels: usize,
    }

    impl Reference {
        /// Every channel of a full in-memory decode by the loader, the way a
        /// file that is not streamed is read.
        pub fn full_decode(bytes: &[u8]) -> Reference {
            let audio = crate::audio::loader::load_audio(bytes).expect("full decode");
            let ch = audio.source.channel_count() as usize;
            let n = audio.source.total_samples() as usize;
            let per: Vec<Vec<f32>> = (0..ch as u32)
                .map(|c| audio.source.read_region(ChannelView::Channel(c), 0, n))
                .collect();
            let mut interleaved = Vec::with_capacity(n * ch);
            for i in 0..n {
                for p in &per {
                    interleaved.push(p[i]);
                }
            }
            Reference {
                interleaved,
                channels: ch,
            }
        }

        pub fn frames(&self) -> u64 {
            (self.interleaved.len() / self.channels) as u64
        }

        fn channel(&self, ch: usize, start: u64, len: usize) -> Vec<f32> {
            (0..len)
                .map(|i| self.interleaved[(start as usize + i) * self.channels + ch])
                .collect()
        }

        fn mono(&self, start: u64, len: usize) -> Vec<f32> {
            (0..len)
                .map(|i| {
                    let f = (start as usize + i) * self.channels;
                    self.interleaved[f..f + self.channels].iter().sum::<f32>()
                        / self.channels as f32
                })
                .collect()
        }
    }

    /// Largest absolute difference and its frame, or `None` when equal.
    fn worst(a: &[f32], b: &[f32]) -> Option<(usize, f32)> {
        a.iter()
            .zip(b)
            .map(|(x, y)| (x - y).abs())
            .enumerate()
            .filter(|(_, d)| *d > 0.0)
            .max_by(|x, y| x.1.total_cmp(&y.1))
    }

    /// Read `[start, start + len)` through `read_views_ready` (every channel
    /// and the mono mix) and compare it with the reference. `tol` is the
    /// largest difference allowed.
    pub(crate) fn check_region<D: ChunkDecoder + 'static>(
        src: &ChunkedSource<D>,
        reference: &Reference,
        start: u64,
        len: usize,
        tol: f32,
        what: &str,
    ) {
        let mut views: Vec<ChannelView> = (0..reference.channels as u32)
            .map(ChannelView::Channel)
            .collect();
        views.push(ChannelView::MonoMix);
        let read = block_on(read_views_ready(src, &views, start, len))
            .views
            .unwrap_or_else(|| panic!("{what}: frames {start}+{len} not ready"));
        let len = len.min((reference.frames() - start) as usize);
        for (vi, got) in read.iter().enumerate() {
            assert_eq!(got.len(), len, "{what}: view {vi} length at {start}");
            let want = if vi < reference.channels {
                reference.channel(vi, start, len)
            } else {
                reference.mono(start, len)
            };
            if let Some((i, d)) = worst(got, &want) {
                assert!(
                    d <= tol,
                    "{what}: view {vi} differs by {d} at frame {} (read from {start})",
                    start + i as u64
                );
            }
        }
    }

    /// Read the whole file forward, backward, in a scattered order, after
    /// clearing the cache, and with a cache too small to hold two chunks,
    /// comparing every frame with the reference each time.
    pub(crate) fn check_every_order<D: ChunkDecoder + 'static>(
        src: &ChunkedSource<D>,
        reference: &Reference,
        tol: f32,
    ) {
        assert_eq!(
            src.total_samples(),
            reference.frames(),
            "length differs from the full decode"
        );
        assert!(!src.length_is_estimated());
        let total = src.total_samples();
        const PIECE: u64 = 100_000; // not a divisor of CHUNK_FRAMES
        let pieces: Vec<u64> = (0..total.div_ceil(PIECE)).map(|i| i * PIECE).collect();
        let len_at = |at: u64| PIECE.min(total - at) as usize;

        for &at in &pieces {
            check_region(src, reference, at, len_at(at), tol, "forward");
        }
        for &at in pieces.iter().rev() {
            check_region(src, reference, at, len_at(at), tol, "backward");
        }
        src.clear_cache();
        // A fixed scattered order: every piece once, jumping both ways.
        let n = pieces.len();
        let step = (n / 2 + 1..n).find(|s| gcd(*s, n) == 1).unwrap_or(1);
        for k in 0..n {
            let at = pieces[(k * step) % n];
            check_region(src, reference, at, len_at(at), tol, "scattered");
        }
        // A cache that holds two chunks (one read's worth): reads going
        // backward decode chunks that were evicted.
        let two_chunks = 2 * CHUNK_FRAMES * 4 * (reference.channels + 1);
        src.set_cache_budget(two_chunks);
        for &at in pieces.iter().rev().step_by(3) {
            check_region(src, reference, at, len_at(at), tol, "evicted");
        }
        src.set_cache_budget(128 * 1024 * 1024);
        // Reads across the end of the head and up to the last frame.
        let head = src.head_frames as u64;
        if head > 1000 && head < total {
            check_region(src, reference, head - 1000, 2000, tol, "head edge");
        }
        check_region(src, reference, total - 1, 1, tol, "last frame");
    }

    /// Files named by `STREAM_TEST_FILES` (files or folders, separated by
    /// `:`), keeping those with extension `ext` from folders.
    pub(crate) fn files_from_env(ext: &str) -> Vec<std::path::PathBuf> {
        let Ok(list) = std::env::var("STREAM_TEST_FILES") else {
            eprintln!("STREAM_TEST_FILES is not set");
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in list.split(':').filter(|s| !s.is_empty()) {
            let path = std::path::PathBuf::from(item);
            if path.is_dir() {
                let mut found: Vec<_> = std::fs::read_dir(&path)
                    .expect("read folder")
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)))
                    .collect();
                found.sort();
                out.extend(found);
            } else {
                out.push(path);
            }
        }
        out
    }

    fn gcd(a: usize, b: usize) -> usize {
        if b == 0 {
            a
        } else {
            gcd(b, a % b)
        }
    }
}
