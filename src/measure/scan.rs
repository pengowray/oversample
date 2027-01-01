//! Runs a [`Scan`] over a recording. Its result stays in the store.

use super::clock::now_ms;
use super::queue::{self, Line, PieceKey, Priority, Slices, Urgency, ASKED, OPENED};
use super::store::{self, Asked};
use crate::audio::streaming_source::{read_views_ready, CHUNK_FRAMES};
use crate::pip::focus::SoundId;
use crate::region::Sound;
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use leptos::prelude::*;
use oversample_core::measure::{Block, Next, Pace, Scan};
use std::rc::Rc;
use std::thread::LocalKey;

/// Frames read at a time: one chunk of a streamed file. Two would be decoded
/// without a pause between them.
const BLOCK: u64 = CHUNK_FRAMES as u64;
/// A result that is not complete is shown this often.
const SHOW_EVERY_MS: f64 = 500.0;

/// Which scan of which sound it is.
struct Which<S: Scan> {
    sound: SoundId,
    settings: S::Settings,
}

impl<S: Scan> PartialEq for Which<S> {
    fn eq(&self, other: &Self) -> bool {
        self.sound == other.sound && self.settings == other.settings
    }
}

/// A wish for a scan's result. [`store::going`] tells of it from when it is made, so
/// make it before the task that waits for it. Several wishes share one reading
/// of the sound, which goes on while one of them is wanted.
pub struct Ask<S: Scan> {
    sound: Sound,
    settings: S::Settings,
    asked: Asked<S>,
}

impl<S: Scan> Ask<S> {
    /// `progress` is called with the share of the work that is done, 0 to 1,
    /// also while another task does the reading.
    pub fn new(sound: Sound, settings: S::Settings, progress: impl Fn(f64) + 'static) -> Self {
        let asked = Asked::new(sound.id(), settings.clone(), Rc::new(progress));
        Self {
            sound,
            settings,
            asked,
        }
    }

    /// The result, for a tab or a button: the one that is there, or a new
    /// one. `None`: it is not `wanted` any more, or the sound was closed.
    /// `priority` is asked for again and again, and counts while the recording
    /// is the one on screen: scans of others wait for it. `make` gives the
    /// scan, when its turn has come.
    pub async fn scan(
        self,
        state: AppState,
        priority: impl Fn() -> Priority + 'static,
        wanted: &dyn Fn() -> bool,
        make: impl FnOnce() -> S,
    ) -> Option<Rc<S::Out>> {
        let urgency = on_screen(state, self.sound.key.file, priority);
        let open = || self.sound.is_open(state);
        let wanted = || wanted() && open();
        run(&self, &ASKED, urgency, (&wanted, &open), make).await
    }

    /// The same for a scan that every recording gets when it is opened. The
    /// one on screen goes first.
    pub async fn scan_opened(
        self,
        state: AppState,
        make: impl FnOnce() -> S,
    ) -> Option<Rc<S::Out>> {
        let urgency = on_screen(state, self.sound.key.file, || Priority::Tab);
        let open = || self.sound.is_open(state);
        run(&self, &OPENED, urgency, (&open, &open), make).await
    }
}

/// `priority` while `file` is the recording on screen, else after all others.
pub(super) fn on_screen(
    state: AppState,
    file: Option<u64>,
    priority: impl Fn() -> Priority + 'static,
) -> Urgency {
    Urgency::worked_out(move || match state.current_file_id() == file {
        true => priority(),
        false => Priority::Ahead,
    })
}

/// For the results that `tab` shows: they come first while it is open.
pub fn of_tab(state: AppState, tab: RightSidebarTab) -> impl Fn() -> Priority + Clone + 'static {
    move || match state.panels.right_tab().try_get_untracked() == Some(tab) {
        true => Priority::Tab,
        false => Priority::Ahead,
    }
}

/// `open`: the sound is still there. `wanted`: that, and somebody needs the
/// result.
async fn run<S: Scan>(
    ask: &Ask<S>,
    line: &'static LocalKey<Line>,
    urgency: Urgency,
    (wanted, open): (&dyn Fn() -> bool, &dyn Fn() -> bool),
    make: impl FnOnce() -> S,
) -> Option<Rc<S::Out>> {
    let source = ask.sound.source.as_deref()?;
    let (id, settings, asked) = (ask.sound.id(), &ask.settings, &ask.asked);
    let there = || store::look_untracked::<S>(&id, settings).0.finished();
    if let Some(out) = there() {
        return Some(out);
    }
    let slices = Slices::in_line(line, urgency, wanted);
    let which = Which::<S> {
        sound: id.clone(),
        settings: settings.clone(),
    };
    let _turn = queue::take_turn(&slices, PieceKey::new(which)).await.ok()?;
    // Read by another caller while this one waited.
    if let Some(out) = there() {
        return Some(out);
    }
    let began = now_ms();
    asked.progress(0.0);
    let mut scan = make();
    // Readers find at once what the scan will fill.
    if let Some(out) = scan.so_far() {
        asked.put(Rc::new(out), false);
    }
    let mut shown = f64::NEG_INFINITY;
    loop {
        slices.pause().await?;
        let next = scan.next(&slices).await?;
        if !open() {
            return None;
        }
        let Next::Read(reading) = next else {
            break;
        };
        let samples: u64 = reading.spans.iter().map(|(from, to)| to - from).sum();
        let mut done = 0;
        for (mut at, end) in reading.spans {
            while at < end {
                slices.rest().await?;
                if !open() {
                    return None;
                }
                let len = BLOCK.min(end - at) as usize;
                slices.end();
                let read = read_views_ready(source, &reading.views, at, len).await;
                slices.go_on_after_reading();
                if !open() {
                    return None;
                }
                let block = Block {
                    at,
                    len,
                    views: read.views.as_deref(),
                    ends: at + len as u64 == end,
                };
                scan.block(&block, &slices).await?;
                at += len as u64;
                done += len as u64;
                let (from, to) = reading.share;
                asked.progress(from + (to - from) * done as f64 / samples as f64);
                let now = now_ms();
                if now - shown >= SHOW_EVERY_MS && at < end {
                    if let Some(out) = scan.so_far() {
                        asked.put(Rc::new(out), false);
                    }
                    shown = now;
                }
            }
        }
    }
    let out = Rc::new(scan.finish());
    asked.put(out.clone(), true);
    log::info!(
        "{} of file {}: read in {:.0} ms, {:.0} ms of it work",
        S::NAME,
        id.file().unwrap_or(0),
        now_ms() - began,
        slices.worked_ms(),
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::store::{going, look, Going};
    use super::*;
    use crate::audio::source::{AudioSource, ChannelView, InMemorySource};
    use crate::pip::focus::SoundKey;
    use oversample_core::measure::Reading;
    use std::cell::{Cell, RefCell};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Waker};

    /// Adds up the samples, in two readings. The result stays with an even
    /// `TEST`.
    struct Sum<const TEST: u32> {
        total: u64,
        readings: u32,
        sum: f64,
        lost: u64,
    }

    impl<const TEST: u32> Scan for Sum<TEST> {
        const NAME: &'static str = "sum";
        const STAYS: bool = TEST % 2 == 0;
        type Settings = u32;
        type Out = (f64, u64);

        async fn next(&mut self, _: &impl Pace) -> Option<Next> {
            self.readings += 1;
            let share = match self.readings {
                1 => (0.0, 0.5),
                2 => (0.5, 1.0),
                _ => return Some(Next::Done),
            };
            Some(Next::Read(Reading {
                share,
                ..Reading::whole(vec![ChannelView::MonoMix], self.total)
            }))
        }

        async fn block(&mut self, block: &Block<'_>, pace: &impl Pace) -> Option<()> {
            let (samples, lost) = block.view(0);
            self.lost += lost;
            for part in samples.chunks(1 << 18) {
                self.sum += part.iter().map(|s| f64::from(*s)).sum::<f64>();
                pace.rest().await?;
            }
            Some(())
        }

        fn so_far(&mut self) -> Option<(f64, u64)> {
            Some((self.sum, self.lost))
        }

        fn finish(self) -> (f64, u64) {
            (self.sum, self.lost)
        }

        fn bytes(_: &(f64, u64)) -> usize {
            60 << 20
        }
    }

    const BLOCKS: u64 = 3;

    fn sound(file: u64) -> Sound {
        let total = BLOCKS * BLOCK;
        let source: Arc<dyn AudioSource> = Arc::new(InMemorySource {
            samples: Arc::new(vec![1.0; total as usize]),
            raw_samples: None,
            sample_rate: 48_000,
            channels: 1,
        });
        Sound {
            key: SoundKey {
                file: Some(file),
                session: 0,
                rate: 48_000,
                view: ChannelView::MonoMix,
            },
            total,
            channels: 1,
            source: Some(source),
            slow: 1,
        }
    }

    type Running = Pin<Box<dyn Future<Output = ()>>>;

    /// Polls each task once, `rounds` times.
    fn poll(tasks: &mut Vec<Running>, rounds: usize) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..rounds {
            tasks.retain_mut(|t| !t.as_mut().poll(&mut cx).is_ready());
        }
    }

    fn finish(mut tasks: Vec<Running>) {
        poll(&mut tasks, 200);
        assert!(tasks.is_empty(), "a scan never ended");
    }

    type Log = Rc<RefCell<Vec<String>>>;

    /// [`asks_as`] with a priority that stays the same.
    fn asks<const TEST: u32>(
        name: &'static str,
        sound: &Sound,
        priority: Priority,
        needed: (&Rc<Cell<bool>>, &Rc<Cell<bool>>),
        log: &Log,
    ) -> Running {
        asks_as::<TEST>(name, sound, Urgency::new(priority), needed, log)
    }

    /// A task that asks for the sum of `sound`, and writes down when its scan
    /// is made and what it got.
    fn asks_as<const TEST: u32>(
        name: &'static str,
        sound: &Sound,
        urgency: Urgency,
        (wanted, open): (&Rc<Cell<bool>>, &Rc<Cell<bool>>),
        log: &Log,
    ) -> Running {
        let (wanted, open, log) = (wanted.clone(), open.clone(), log.clone());
        let last = Rc::new(Cell::new(0.0));
        let done = last.clone();
        let ask = Ask::<Sum<TEST>>::new(sound.clone(), 0, move |share| last.set(share));
        Box::pin(async move {
            let make = || {
                log.borrow_mut().push(format!("{name} reads"));
                Sum {
                    total: BLOCKS * BLOCK,
                    readings: 0,
                    sum: 0.0,
                    lost: 0,
                }
            };
            let wanted: &dyn Fn() -> bool = &|| wanted.get() && open.get();
            let out = run(&ask, &ASKED, urgency, (wanted, &|| open.get()), make).await;
            drop(ask);
            let got = out.map_or("nothing".into(), |out| format!("{}", out.0));
            // Progress reaches those who wait for another's reading too.
            assert!(got == "nothing" || name == "c" || done.get() == 1.0);
            log.borrow_mut().push(format!("{name}: {got}"));
        })
    }

    fn yes() -> Rc<Cell<bool>> {
        Rc::new(Cell::new(true))
    }

    /// Twice 3 blocks of ones.
    fn all() -> String {
        (2 * BLOCKS * BLOCK).to_string()
    }

    #[test]
    fn two_callers_share_one_reading() {
        let (sound, log) = (sound(1), Log::default());
        let (first, second) = (yes(), yes());
        let mut tasks = vec![
            asks::<0>("a", &sound, Priority::Tab, (&first, &yes()), &log),
            asks::<0>("b", &sound, Priority::Tab, (&second, &yes()), &log),
        ];
        poll(&mut tasks, 5);
        assert!(matches!(going::<Sum<0>>(&sound.id(), &0), Going::Reading(s) if s > 0.0));
        // The first needs it no more. The second does, so it goes on.
        first.set(false);
        finish(tasks);
        let all = all();
        assert_eq!(
            *log.borrow(),
            ["a reads".into(), format!("a: {all}"), format!("b: {all}")]
        );
        // It is there for the next one, also at once.
        let later = vec![asks::<0>(
            "c",
            &sound,
            Priority::Tab,
            (&yes(), &yes()),
            &log,
        )];
        finish(later);
        assert_eq!(*log.borrow().last().unwrap(), format!("c: {all}"));
        assert!(look::<Sum<0>>(&sound.id(), &0).finished);
        assert!(look::<Sum<0>>(&sound.id(), &1).out.is_none());
    }

    #[test]
    fn a_scan_that_nobody_wants_stops_and_leaves_nothing() {
        let (sound, log) = (sound(2), Log::default());
        for closed in [false, true] {
            let (wanted, open) = (yes(), yes());
            let mut tasks = vec![
                asks::<2>("a", &sound, Priority::Tab, (&wanted, &open), &log),
                asks::<2>("b", &sound, Priority::Tab, (&wanted, &open), &log),
            ];
            poll(&mut tasks, 5);
            // What it has so far can be shown.
            let now = look::<Sum<2>>(&sound.id(), &0);
            assert!(now.out.is_some() && !now.finished);
            if closed { &open } else { &wanted }.set(false);
            finish(tasks);
            assert!(look::<Sum<2>>(&sound.id(), &0).out.is_none());
            assert_eq!(going::<Sum<2>>(&sound.id(), &0), Going::No);
        }
        assert!(!log.borrow().iter().any(|l| l.contains(&all())), "{log:?}");
    }

    #[test]
    fn a_more_urgent_scan_goes_between_the_blocks_of_another() {
        let log = Log::default();
        let mut tasks = vec![asks::<4>(
            "tab",
            &sound(1),
            Priority::Tab,
            (&yes(), &yes()),
            &log,
        )];
        poll(&mut tasks, 4);
        let other = asks::<4>("other", &sound(2), Priority::Tab, (&yes(), &yes()), &log);
        let button = asks::<4>("button", &sound(3), Priority::Asked, (&yes(), &yes()), &log);
        tasks.extend([other, button]);
        finish(tasks);
        let all = all();
        assert_eq!(
            *log.borrow(),
            [
                "tab reads".to_string(),
                "button reads".into(),
                format!("button: {all}"),
                format!("tab: {all}"),
                "other reads".into(),
                format!("other: {all}"),
            ]
        );
    }

    /// A long search goes on while another recording is on screen.
    #[test]
    fn a_scan_that_became_less_urgent_lets_another_go_first() {
        let log = Log::default();
        let on_screen = yes();
        let now = on_screen.clone();
        let urgency = Urgency::worked_out(move || match now.get() {
            true => Priority::Tab,
            false => Priority::Ahead,
        });
        let long = asks_as::<10>("long", &sound(1), urgency, (&yes(), &yes()), &log);
        let mut tasks = vec![long];
        poll(&mut tasks, 4);
        on_screen.set(false);
        let new = asks::<10>("new", &sound(2), Priority::Tab, (&yes(), &yes()), &log);
        tasks.push(new);
        finish(tasks);
        let all = all();
        assert_eq!(
            *log.borrow(),
            [
                "long reads".to_string(),
                "new reads".into(),
                format!("new: {all}"),
                format!("long: {all}"),
            ]
        );
    }

    #[test]
    fn a_result_that_stays_is_dropped_with_its_file_only() {
        let log = Log::default();
        let sounds: Vec<Sound> = (1..4).map(sound).collect();
        // 60 MB each.
        for s in &sounds {
            finish(vec![asks::<6>(
                "s",
                s,
                Priority::Tab,
                (&yes(), &yes()),
                &log,
            )]);
            finish(vec![asks::<7>(
                "s",
                s,
                Priority::Tab,
                (&yes(), &yes()),
                &log,
            )]);
        }
        let stays = |i: usize| look::<Sum<6>>(&sounds[i].id(), &0).finished;
        let goes = |i: usize| look::<Sum<7>>(&sounds[i].id(), &0).finished;
        assert_eq!([stays(0), stays(1), stays(2)], [true; 3]);
        assert_eq!([goes(0), goes(1), goes(2)], [false, false, true]);
        store::forget_file(1);
        store::forget_file(3);
        assert_eq!([stays(0), stays(1), stays(2)], [false, true, false]);
        assert!(!goes(2));
        store::forget_file(2);
        assert_eq!(store::size(), 0);
    }

    /// The rate of a recording was corrected, and the correction removed.
    #[test]
    fn a_result_is_found_again_at_the_rate_it_was_made_at() {
        let log = Log::default();
        let first = sound(8);
        finish(vec![asks::<8>(
            "a",
            &first,
            Priority::Tab,
            (&yes(), &yes()),
            &log,
        )]);
        let at = |sound: &Sound, rate| {
            let source = sound.source.as_ref().unwrap().with_sample_rate(rate);
            Sound {
                key: SoundKey { rate, ..sound.key },
                source: Some(source.unwrap()),
                ..sound.clone()
            }
        };
        let corrected = at(&first, 480_000);
        let back = at(&corrected, 48_000);
        assert!(!look::<Sum<8>>(&corrected.id(), &0).finished);
        assert!(look::<Sum<8>>(&back.id(), &0).finished);
        // Another recording with equal samples.
        assert!(!look::<Sum<8>>(&sound(8).id(), &0).finished);
    }
}
