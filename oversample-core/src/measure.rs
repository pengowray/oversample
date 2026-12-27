//! The form of every calculation that gives a result for a part of a sound: a
//! power spectrum, pitch, the levels of two channels.
//!
//! A [`Measure`] is worked out in pieces of the sound, and a part's result is
//! joined from its pieces. The app keeps the pieces (`src/measure/` there), so
//! a part that was measured before, or lies inside one that was, needs little
//! or no new work. The app also does everything else that these calculations
//! share: reading the samples, taking turns, stopping, progress, and dropping
//! results when the sound changes.
//!
//! A new kind of result is one implementation of [`Measure`] and a test with
//! [`testing::run`] and [`testing::run_in_one`] that the pieces give what the
//! whole gives.
//!
//! A [`Scan`] is for a calculation that can't be cut into such pieces: it
//! reads its sound from start to end and carries what it knows from one block
//! to the next, such as the noise floor so far or a sum that has to come out
//! the same to the last bit. The app does the same things for it, and keeps
//! its result as a whole.

pub mod worker;

use crate::audio::source::ChannelView;
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

/// Whether a part that ends inside a piece needs a piece of its own there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    /// Yes. For sums over the part: a spectrum, the number of samples at each
    /// level. Of the sound outside the part, only [`Cut::lead`] is read.
    Exact,
    /// No: whole pieces are measured, and [`Measure::join`] leaves out what is
    /// outside the part. For lists of times: pulses, the pitch of each frame.
    Whole,
}

/// How a sound is cut into pieces. Pieces are counted from the sound's first
/// sample, so two parts that overlap have pieces in common.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cut {
    /// Samples in a piece, at least 1.
    pub len: u64,
    /// Samples to read before each piece, for filters to settle on. They can
    /// be from before the part.
    pub lead: u64,
    /// Samples to read after each piece. With [`Edges::Exact`] none are from
    /// after the part.
    pub trail: u64,
    pub edges: Edges,
}

/// The samples of one piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    /// What the piece is about: `start..end`.
    pub start: u64,
    pub end: u64,
    /// What is read for it: `from..to`.
    pub from: u64,
    pub to: u64,
}

impl Span {
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }

    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
}

impl Cut {
    /// Pieces of `len` samples, each read with nothing around it.
    pub fn exact(len: u64) -> Self {
        Self {
            len,
            lead: 0,
            trail: 0,
            edges: Edges::Exact,
        }
    }

    /// The pieces for samples `start..end` of a sound of `total` samples, in
    /// time order.
    pub fn plan(&self, start: u64, end: u64, total: u64) -> Vec<Span> {
        let len = self.len.max(1);
        let end = end.min(total);
        if start >= end {
            return Vec::new();
        }
        let (lowest, highest) = match self.edges {
            Edges::Exact => (start, end),
            Edges::Whole => (0, total),
        };
        // A part too short for even one full window of sound (`trail`): one
        // piece, also when the end of a piece is inside it.
        if self.edges == Edges::Exact && end - start < self.trail {
            return vec![Span {
                start,
                end,
                from: start.saturating_sub(self.lead),
                to: end,
            }];
        }
        (start / len..end.div_ceil(len))
            .map(|i| {
                let start = (i * len).max(lowest);
                let end = ((i + 1) * len).min(highest);
                Span {
                    start,
                    end,
                    from: start.saturating_sub(self.lead),
                    to: (end + self.trail).min(highest),
                }
            })
            .collect()
    }

    /// A length for the pieces of a sound with `total` samples: `least`
    /// samples, doubled until there are at most `most` pieces. For a measure
    /// whose pieces take a lot of memory.
    pub fn len_for(least: u64, total: u64, most: u64) -> u64 {
        let mut len = least.max(1);
        while total.div_ceil(len) > most.max(1) {
            len *= 2;
        }
        len
    }
}

/// The sound that [`Measure::piece`] gets.
#[derive(Clone, Copy, Debug)]
pub struct PieceSound<'a> {
    pub rate: u32,
    /// Samples in the whole sound.
    pub total: u64,
    pub span: Span,
    /// With [`Edges::Exact`]: the piece is all of the part that is measured.
    /// A measure that needs more samples than the part has can then make do
    /// with what there is.
    pub alone: bool,
    /// One buffer for each of [`Measure::views`], with samples
    /// `span.from..span.to`.
    pub views: &'a [Vec<f32>],
}

impl PieceSound<'_> {
    /// The samples of view `i` that the piece is about.
    pub fn own(&self, i: usize) -> &[f32] {
        let skip = (self.span.start - self.span.from) as usize;
        let samples = &self.views[i];
        let from = skip.min(samples.len());
        let to = (skip + self.span.len() as usize).min(samples.len());
        &samples[from..to]
    }
}

/// How a calculation shares the computer with the screen and the sound.
pub trait Pace {
    /// Call this about every millisecond of work or more often. Waits when
    /// other work is due. `None`: the result is not needed any more. End the
    /// calculation then, with `?`.
    fn rest(&self) -> impl Future<Output = Option<()>>;

    /// Waits for `work` that is done elsewhere, in a worker for example. Other
    /// pieces are measured meanwhile.
    fn lend<T>(&self, work: impl Future<Output = T>) -> impl Future<Output = T> {
        work
    }
}

/// Never waits. For tests and for work outside the app.
pub struct NoPause;

impl Pace for NoPause {
    async fn rest(&self) -> Option<()> {
        Some(())
    }
}

/// The pieces of a part, for [`Measure::join`].
pub struct Pieces<'a, P> {
    pub rate: u32,
    /// Samples in the whole sound.
    pub total: u64,
    /// The part: `start..end`.
    pub start: u64,
    pub end: u64,
    /// The pieces measured so far, in time order. Some can be missing.
    pub pieces: &'a [(Span, Arc<P>)],
}

impl<P> Pieces<'_, P> {
    /// The part's start and end in seconds.
    pub fn secs(&self) -> (f64, f64) {
        let rate = f64::from(self.rate.max(1));
        (self.start as f64 / rate, self.end as f64 / rate)
    }
}

/// A calculation on a part of a sound.
pub trait Measure: Sized + 'static {
    /// Name in logs and tests, and for the worker. Each measure has another one.
    const NAME: &'static str;

    /// For a measure that a worker can do beside the page: see [`worker`].
    const WIRE: Option<worker::Wire<Self>> = None;

    /// What the pieces depend on besides the sound, for example the FFT size.
    /// A piece is used again only for equal settings.
    type Settings: Clone + PartialEq + 'static;

    /// What only the joining depends on, for example the frequencies to look
    /// for peaks in. A change needs no new pieces.
    type Join: Clone + PartialEq + 'static;

    /// What is kept for a piece.
    type Piece: 'static;

    /// The result for a part.
    type Out: 'static;

    fn cut(settings: &Self::Settings, rate: u32, total: u64) -> Cut;

    /// The channels to read when the user has chosen `view`, in a sound with
    /// `channels` channels.
    fn views(settings: &Self::Settings, view: ChannelView, channels: u32) -> Vec<ChannelView> {
        let _ = (settings, channels);
        vec![view]
    }

    /// Measure one piece. `None` only when [`Pace::rest`] gave `None`.
    fn piece(
        settings: &Self::Settings,
        sound: &PieceSound<'_>,
        pace: &impl Pace,
    ) -> impl Future<Output = Option<Self::Piece>>;

    /// Memory that a piece takes, in bytes.
    fn bytes(piece: &Self::Piece) -> usize;

    /// The result for the part from the pieces there are. Called again each
    /// time more of them are ready, so it has to be quick.
    fn join(
        settings: &Self::Settings,
        how: &Self::Join,
        pieces: &Pieces<'_, Self::Piece>,
    ) -> Self::Out;
}

/// A calculation that reads its sound in order, a block at a time. Use a
/// [`Measure`] where the sound can be cut into pieces that do not depend on
/// each other: a part of the sound then needs little new work.
pub trait Scan: Sized + 'static {
    /// Name in logs and tests. Each scan has another one.
    const NAME: &'static str;

    /// Keep the result until the file is closed. For small results that need
    /// the whole file read again. When false, the result can be dropped to
    /// make room for others.
    const STAYS: bool;

    /// What the result depends on besides the sound. For a scan of a part of
    /// the sound, also that part.
    type Settings: Clone + PartialEq + 'static;

    type Out: 'static;

    /// What to read next. Called first, and again after each reading has
    /// ended. Work that needs a whole reading goes here. `None` only when
    /// [`Pace::rest`] gave `None`.
    fn next(&mut self, pace: &impl Pace) -> impl Future<Output = Option<Next>>;

    /// The next block of the reading. The result must not depend on how the
    /// sound is divided into blocks. `None` only when [`Pace::rest`] gave
    /// `None`.
    fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> impl Future<Output = Option<()>>;

    /// The result for what was read so far, for a scan that is shown while it
    /// reads. Asked for before the first block, and then every half second.
    fn so_far(&mut self) -> Option<Self::Out> {
        None
    }

    /// The result, after [`Next::Done`].
    fn finish(self) -> Self::Out;

    /// Memory that a result takes, in bytes.
    fn bytes(out: &Self::Out) -> usize;
}

/// What a [`Scan`] does next.
#[derive(Clone, Debug, PartialEq)]
pub enum Next {
    Read(Reading),
    /// Nothing: the result is there.
    Done,
}

/// One reading of a sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub views: Vec<ChannelView>,
    /// The samples to read, first and one after the last, in order.
    pub spans: Vec<(u64, u64)>,
    /// How much of the scan's work is done before and after this reading, 0
    /// to 1.
    pub share: (f64, f64),
}

impl Reading {
    /// The whole of a sound with `total` samples, as all of the work.
    pub fn whole(views: Vec<ChannelView>, total: u64) -> Self {
        Self {
            views,
            spans: vec![(0, total)],
            share: (0.0, 1.0),
        }
    }
}

/// The samples of one block of a [`Reading`].
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// The first sample.
    pub at: u64,
    pub len: usize,
    /// One buffer for each view. `None`: the block could not be read. A
    /// buffer can be shorter than `len`, when a file ends before its header
    /// says.
    pub views: Option<&'a [Vec<f32>]>,
    /// The last block of one of [`Reading::spans`]: the next block does not
    /// follow on from this one.
    pub ends: bool,
}

impl<'a> Block<'a> {
    /// The samples of view `i`, and how many after them could not be read.
    pub fn view(&self, i: usize) -> (&'a [f32], u64) {
        let samples = self.views.map_or(&[][..], |v| &v[i][..]);
        let samples = &samples[..samples.len().min(self.len)];
        (samples, (self.len - samples.len()) as u64)
    }
}

/// Run `f` to its end now. For calculations that never have to wait, such as
/// those with [`NoPause`].
pub fn finish<T>(f: impl Future<Output = T>) -> T {
    let mut f = pin!(f);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
    }
}

/// For tests, and for programs without the app's queue.
pub mod testing {
    pub use super::finish;
    use super::*;

    /// Samples `start..end` of `views`, measured in the pieces the app uses.
    pub fn run<M: Measure>(
        settings: &M::Settings,
        how: &M::Join,
        views: &[Vec<f32>],
        rate: u32,
        (start, end): (u64, u64),
    ) -> M::Out {
        let total = views[0].len() as u64;
        let spans = M::cut(settings, rate, total).plan(start, end, total);
        run_spans::<M>(settings, how, views, rate, (start, end), &spans)
    }

    /// The same part measured as one piece.
    pub fn run_in_one<M: Measure>(
        settings: &M::Settings,
        how: &M::Join,
        views: &[Vec<f32>],
        rate: u32,
        (start, end): (u64, u64),
    ) -> M::Out {
        let total = views[0].len() as u64;
        let cut = M::cut(settings, rate, total);
        let from = start.saturating_sub(cut.lead);
        let to = match cut.edges {
            Edges::Exact => end,
            Edges::Whole => (end + cut.trail).min(total),
        };
        let span = Span {
            start,
            end,
            from,
            to,
        };
        run_spans::<M>(settings, how, views, rate, (start, end), &[span])
    }

    /// The result of `scan` on a sound with the channels that `view` gives,
    /// read in blocks of `len` samples. Samples in one of `missing` can't be
    /// read: a block with any of them is lost, so give whole blocks.
    pub fn scan_in_blocks<S: Scan>(
        mut scan: S,
        view: impl Fn(ChannelView) -> Vec<f32>,
        len: usize,
        missing: &[(u64, u64)],
    ) -> S::Out {
        while let Next::Read(reading) = finish(scan.next(&NoPause)).expect("a scan without a stop")
        {
            let views: Vec<Vec<f32>> = reading.views.iter().map(|v| view(*v)).collect();
            for (start, end) in reading.spans {
                let mut at = start;
                while at < end {
                    let to = (at + len as u64).min(end);
                    let read: Vec<Vec<f32>> = views
                        .iter()
                        .map(|v| v[at as usize..to as usize].to_vec())
                        .collect();
                    let lost = missing.iter().any(|m| m.0 < to && at < m.1);
                    let block = Block {
                        at,
                        len: (to - at) as usize,
                        views: (!lost).then_some(&read),
                        ends: to == end,
                    };
                    finish(scan.block(&block, &NoPause)).expect("a scan without a stop");
                    at = to;
                }
            }
        }
        scan.finish()
    }

    fn run_spans<M: Measure>(
        settings: &M::Settings,
        how: &M::Join,
        views: &[Vec<f32>],
        rate: u32,
        (start, end): (u64, u64),
        spans: &[Span],
    ) -> M::Out {
        let total = views[0].len() as u64;
        let pieces: Vec<_> = spans
            .iter()
            .map(|&span| {
                let read: Vec<Vec<f32>> = views
                    .iter()
                    .map(|v| v[span.from as usize..span.to as usize].to_vec())
                    .collect();
                let sound = PieceSound {
                    rate,
                    total,
                    span,
                    alone: spans.len() == 1,
                    views: &read,
                };
                let piece = finish(M::piece(settings, &sound, &NoPause))
                    .expect("a piece measured without a stop");
                (span, Arc::new(piece))
            })
            .collect();
        M::join(
            settings,
            how,
            &Pieces {
                rate,
                total,
                start,
                end,
                pieces: &pieces,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUT: Cut = Cut {
        len: 100,
        lead: 10,
        trail: 20,
        edges: Edges::Exact,
    };

    fn spans(cut: Cut, start: u64, end: u64, total: u64) -> Vec<[u64; 4]> {
        cut.plan(start, end, total)
            .iter()
            .map(|s| [s.from, s.start, s.end, s.to])
            .collect()
    }

    #[test]
    fn exact_pieces_end_where_the_part_does() {
        assert_eq!(
            spans(CUT, 50, 310, 1000),
            [
                [40, 50, 100, 120],
                [90, 100, 200, 220],
                [190, 200, 300, 310],
                [290, 300, 310, 310],
            ]
        );
    }

    #[test]
    fn whole_pieces_go_past_the_part_but_not_past_the_sound() {
        let cut = Cut {
            edges: Edges::Whole,
            ..CUT
        };
        assert_eq!(
            spans(cut, 50, 310, 330),
            [
                [0, 0, 100, 120],
                [90, 100, 200, 220],
                [190, 200, 300, 320],
                [290, 300, 330, 330],
            ]
        );
    }

    #[test]
    fn a_part_has_the_same_inner_pieces_as_the_whole() {
        let whole = CUT.plan(0, 1000, 1000);
        let part = CUT.plan(130, 870, 1000);
        // All but the first, and the last ones, whose trail is cut off.
        for s in &part[1..part.len() - 2] {
            assert!(whole.contains(s), "{s:?}");
        }
    }

    #[test]
    fn a_part_shorter_than_the_trail_is_one_piece() {
        assert_eq!(spans(CUT, 95, 105, 1000), [[85, 95, 105, 105]]);
        assert_eq!(CUT.plan(95, 115, 1000).len(), 2);
    }

    #[test]
    fn nothing_to_measure() {
        assert!(CUT.plan(10, 10, 100).is_empty());
        assert!(CUT.plan(100, 200, 100).is_empty());
        assert_eq!(spans(CUT, 40, 500, 60), [[30, 40, 60, 60]]);
    }

    #[test]
    fn a_block_says_what_is_missing() {
        let views = [vec![1.0, 2.0, 3.0], vec![4.0]];
        let block = Block {
            at: 10,
            len: 2,
            views: Some(&views),
            ends: false,
        };
        assert_eq!(block.view(0), (&[1.0, 2.0][..], 0));
        assert_eq!(block.view(1), (&[4.0][..], 1));
        let lost = Block {
            views: None,
            ..block
        };
        assert_eq!(lost.view(1), (&[][..], 2));
    }

    #[test]
    fn long_sounds_get_longer_pieces() {
        assert_eq!(Cut::len_for(1000, 10_000, 100), 1000);
        assert_eq!(Cut::len_for(1000, 1_000_000, 100), 16_000);
    }
}
