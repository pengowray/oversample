//! The browser mic's sound, from the audio thread to the page.
//!
//! An audio worklet (`js/mic-capture.js`) collects the sound in blocks and posts
//! them. While the page is busy the blocks wait in the message queue, so a busy
//! page gets its sound late and complete. (The `ScriptProcessorNode` used before
//! has two buffers that the audio thread writes over, whether or not the page has
//! read them.)
//!
//! Blocks can still be waiting when a recording stops: [`Capture::rest`] gives
//! the stopped recording the sound up to the stop.
//!
//! The browser itself loses sound when the computer is too busy to run the audio
//! thread. [`Clock`] measures how much.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AudioContext, AudioWorkletNode, AudioWorkletNodeOptions, ChannelCountMode,
    MediaStreamAudioSourceNode, MessageEvent,
};

const MODULE: &str = include_str!("../../js/mic-capture.js");

/// Length of a block. The live effects are made for blocks of about this length
/// (`mic_backend::AUDIO_PULL_INTERVAL_MS`).
const BLOCK_SECS: f64 = 0.08;

/// [`Capture::rest`] gives up when nothing has come from the audio thread in
/// `REST_QUIET_CHECKS` checks in a row, this far apart. One is not enough: after
/// the page was busy, a check can run before the messages that arrived meanwhile.
const REST_CHECK_MS: i32 = 1000;
const REST_QUIET_CHECKS: u32 = 2;

/// Measures the sound that the browser lost before the audio thread got it. When
/// the audio thread is not run in time, the audio context's clock stands still
/// for that time and the mic's sound is dropped. So the context's clock falls
/// behind the computer's by the time that was lost.
#[derive(Default)]
struct Clock {
    /// How far the context's clock was behind in the latest whole window (ms,
    /// from an unknown start).
    latest: Option<f64>,
    /// The sum of the changes in it of [`LEAST_STEP_MS`] or more.
    lost_ms: f64,
    /// Start of the current window on the computer's clock (ms), and the least
    /// the context's clock was behind in it. The least, because a block can also
    /// be late and lose nothing.
    window: Option<(f64, f64)>,
    frames: f64,
}

const CLOCK_WINDOW_MS: f64 = 2000.0;
/// A smaller change from one window to the next is two clocks that run at slightly
/// different rates (0.05% apart is 1 ms), and nothing is lost.
const LEAST_STEP_MS: f64 = 10.0;
/// Less than this is not reported, because blocks are late by different amounts:
/// this many seconds, and this part of the recording's length.
const LEAST_LOSS_SECS: f64 = 0.15;
const LEAST_LOSS_PART: f64 = 200e-6;

impl Clock {
    /// A block ended at frame `end` of the context, at `at` ms.
    fn block(&mut self, frames: usize, end: f64, at: f64, rate: f64) {
        self.frames += frames as f64;
        let behind = at - end / rate * 1000.0;
        match &mut self.window {
            Some((start, least)) if at - *start < CLOCK_WINDOW_MS => *least = least.min(behind),
            window => {
                if let Some((_, least)) = window.replace((at, behind)) {
                    let step = least - self.latest.replace(least).unwrap_or(least);
                    if step.abs() >= LEAST_STEP_MS {
                        self.lost_ms += step;
                    }
                }
            }
        }
    }

    /// `moved_ms`: how far the computer's clock was set forward meanwhile. A
    /// negative one is ignored: a clock set back in the last window is not in
    /// `lost_ms`, and would count as lost sound.
    fn lost_secs(&self, rate: f64, moved_ms: f64) -> Option<f64> {
        let lost = (self.lost_ms - moved_ms.max(0.0)) / 1000.0;
        let least = LEAST_LOSS_SECS + self.frames / rate * LEAST_LOSS_PART;
        (lost > least).then_some(lost)
    }
}

/// A stopped recording that waits for the end of its sound.
struct Waiting {
    id: u32,
    samples: Vec<f32>,
    clock: Clock,
    /// The audio thread has posted all of it.
    ended: bool,
    /// Resolves the promise that [`Capture::rest`] waits for.
    done: Option<js_sys::Function>,
}

#[derive(Default)]
struct Shared {
    /// Oldest first. A block belongs to the first one that has not ended.
    waiting: RefCell<Vec<Waiting>>,
    last_id: Cell<u32>,
    /// Messages received from the audio thread.
    received: Cell<u32>,
    /// The app has closed the mic: its sound is only for the waiting recordings.
    closed: Cell<bool>,
    /// For the recording that is being made.
    clock: RefCell<Clock>,
    /// [`computer_clock_setting`] when it began.
    clock_setting: Cell<f64>,
}

/// A message from `js/mic-capture.js` with sound.
struct Block {
    samples: Vec<f32>,
    /// The context's frame number after the last frame.
    end: f64,
    /// The computer's clock then, in ms.
    at: f64,
}

impl Block {
    fn read(data: &JsValue) -> Option<Self> {
        let field = |name: &str| js_sys::Reflect::get(data, &name.into()).ok();
        Some(Self {
            samples: field("samples")?
                .dyn_into::<js_sys::Float32Array>()
                .ok()?
                .to_vec(),
            end: field("end")?.as_f64()?,
            at: field("at")?.as_f64()?,
        })
    }
}

/// The end of a stopped recording.
#[derive(Default)]
pub(super) struct Rest {
    /// L and R in turn for 2 channels.
    pub samples: Vec<f32>,
    pub channels: u16,
    /// About how much sound the browser lost during the whole recording. Its
    /// parts are cut out: the recording is shorter by this much.
    pub lost_secs: Option<f64>,
}

impl Shared {
    /// Counts a block, and keeps its sound for the stopped recording that it
    /// belongs to, if any.
    fn add(&self, block: &Block, channels: u16, rate: f64) -> BlockFor {
        let frames = block.samples.len() / usize::from(channels);
        let mut waiting = self.waiting.borrow_mut();
        match waiting.iter_mut().find(|w| !w.ended) {
            Some(w) => {
                w.samples.extend_from_slice(&block.samples);
                w.clock.block(frames, block.end, block.at, rate);
                BlockFor::StoppedRecording
            }
            None => {
                let mut clock = self.clock.borrow_mut();
                clock.block(frames, block.end, block.at, rate);
                BlockFor::Live
            }
        }
    }

    /// The audio thread has answered request `id`, and so all before it.
    fn end(&self, id: u32) {
        for w in self.waiting.borrow_mut().iter_mut().filter(|w| w.id <= id) {
            w.ended = true;
            if let Some(done) = w.done.take() {
                let _ = done.call0(&JsValue::NULL);
            }
        }
    }

    fn take(&self, id: u32) -> Option<Waiting> {
        let mut waiting = self.waiting.borrow_mut();
        let place = waiting.iter().position(|w| w.id == id)?;
        Some(waiting.remove(place))
    }
}

/// Who a block of sound is for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum BlockFor {
    Live,
    /// It was made before the stop of a recording, which has been given it. Live
    /// listening can still play it.
    StoppedRecording,
}

/// The capture node of an open browser mic.
pub(super) struct Capture {
    node: AudioWorkletNode,
    channels: u16,
    rate: f64,
    port: web_sys::MessagePort,
    shared: Rc<Shared>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
}

impl Capture {
    /// Captures `channels` (1 or 2) channels of `source`. `on_block` gets each
    /// block, L and R in turn for 2 channels, until [`Capture::close`].
    pub(super) async fn new(
        ctx: &AudioContext,
        source: &MediaStreamAudioSourceNode,
        channels: u16,
        mut on_block: impl FnMut(&[f32], BlockFor) + 'static,
    ) -> Result<Self, JsValue> {
        add_module(ctx).await?;
        let rate = f64::from(ctx.sample_rate());
        let node = capture_node(ctx, channels)?;
        let port = node.port()?;
        let shared = Rc::new(Shared::default());
        let on_message = {
            let shared = shared.clone();
            Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                shared.received.set(shared.received.get().wrapping_add(1));
                let data = event.data();
                if let Some(id) = data.as_f64() {
                    shared.end(id as u32);
                    return;
                }
                let Some(block) = Block::read(&data) else {
                    return;
                };
                let whose = shared.add(&block, channels, rate);
                if !shared.closed.get() {
                    on_block(&block.samples, whose);
                }
            })
        };
        port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        source.connect_with_audio_node(&node)?;
        // Its output is silent. A node that leads nowhere may not be run.
        node.connect_with_audio_node(&ctx.destination())?;
        Ok(Self {
            node,
            channels,
            rate,
            port,
            shared,
            _on_message: on_message,
        })
    }

    /// A recording begins: sound lost before now is not counted in it.
    pub(super) fn recording_begins(&self) {
        self.shared.clock.take();
        self.shared.clock_setting.set(computer_clock_setting());
    }

    /// A recording stops: gives the sound made before this call that has not
    /// reached `on_block` yet. The blocks that come from now on are kept for it,
    /// until the audio thread says that it has posted everything.
    pub(super) fn rest(&self) -> impl Future<Output = Rest> + 'static {
        let shared = self.shared.clone();
        let id = shared.last_id.get() + 1;
        shared.last_id.set(id);
        let mut done = None;
        let ended = js_sys::Promise::new(&mut |resolve, _| done = Some(resolve));
        shared.waiting.borrow_mut().push(Waiting {
            id,
            samples: Vec::new(),
            clock: shared.clock.take(),
            ended: false,
            done,
        });
        let asked = self.port.post_message(&JsValue::from_f64(f64::from(id)));
        let (channels, rate) = (self.channels, self.rate);
        let clock_setting = shared.clock_setting.get();
        async move {
            let mut quiet_checks = 0;
            while asked.is_ok() {
                let before = shared.received.get();
                if ends_within(&ended, REST_CHECK_MS).await {
                    break;
                }
                if shared.received.get() != before {
                    quiet_checks = 0;
                    continue;
                }
                quiet_checks += 1;
                if quiet_checks == REST_QUIET_CHECKS {
                    log::warn!("The audio thread did not send the end of the recording");
                    break;
                }
            }
            shared.take(id).map_or_else(Rest::default, |w| Rest {
                samples: w.samples,
                channels,
                lost_secs: w
                    .clock
                    .lost_secs(rate, computer_clock_setting() - clock_setting),
            })
        }
    }

    /// From now on the sound goes only to recordings that have stopped.
    pub(super) fn close(&self) {
        self.shared.closed.set(true);
    }

    /// A stopped recording waits for the end of its sound.
    pub(super) fn is_awaited(&self) -> bool {
        !self.shared.waiting.borrow().is_empty()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.port.set_onmessage(None);
        self.port.close();
        let _ = self.node.disconnect();
    }
}

/// The computer's clock compared with the page's own, which nobody sets (ms). It
/// changes when the computer's clock is set, and on some systems by the time the
/// computer was asleep.
fn computer_clock_setting() -> f64 {
    let page = web_sys::window().and_then(|w| w.performance());
    page.map_or(0.0, |p| js_sys::Date::now() - p.now())
}

/// Whether `promise` resolves in `ms` milliseconds.
async fn ends_within(promise: &js_sys::Promise, ms: i32) -> bool {
    let limit = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_1(
                &resolve,
                ms,
                &JsValue::TRUE,
            );
        }
    });
    let first = js_sys::Promise::race(&js_sys::Array::of2(promise, &limit));
    !JsFuture::from(first).await.is_ok_and(|v| v.is_truthy())
}

/// Loads `js/mic-capture.js` in the context. It is part of the app's wasm, so it
/// needs no file of its own.
async fn add_module(ctx: &AudioContext) -> Result<(), JsValue> {
    let parts = js_sys::Array::of1(&MODULE.into());
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("text/javascript");
    let blob = web_sys::Blob::new_with_str_sequence_and_options(&parts, &options)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)?;
    let added = match ctx.audio_worklet().and_then(|w| w.add_module(&url)) {
        Ok(promise) => JsFuture::from(promise).await.map(|_| ()),
        Err(e) => Err(e),
    };
    let _ = web_sys::Url::revoke_object_url(&url);
    added
}

fn capture_node(ctx: &AudioContext, channels: u16) -> Result<AudioWorkletNode, JsValue> {
    let frames = (f64::from(ctx.sample_rate()) * BLOCK_SECS).ceil();
    let processor = js_sys::Object::new();
    js_sys::Reflect::set(&processor, &"channels".into(), &channels.into())?;
    js_sys::Reflect::set(&processor, &"frames".into(), &frames.into())?;
    let options = AudioWorkletNodeOptions::new();
    options.set_number_of_inputs(1);
    options.set_number_of_outputs(1);
    options.set_channel_count(u32::from(channels));
    // The browser mixes the mic to this many channels, or repeats a single one.
    options.set_channel_count_mode(ChannelCountMode::Explicit);
    options.set_processor_options(Some(&processor));
    AudioWorkletNode::new_with_options(ctx, "mic-capture", &options)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    /// 80 ms.
    const FRAMES: usize = 3_840;

    fn waiting(id: u32) -> Waiting {
        Waiting {
            id,
            samples: Vec::new(),
            clock: Clock::default(),
            ended: false,
            done: None,
        }
    }

    /// The rest of recording `id` after `blocks` have come.
    fn samples(shared: &Shared, id: u32) -> Vec<f32> {
        shared.take(id).unwrap().samples
    }

    fn add(shared: &Shared, sample: f32) -> BlockFor {
        let block = Block {
            samples: vec![sample],
            end: 0.0,
            at: 0.0,
        };
        shared.add(&block, 1, RATE)
    }

    #[test]
    fn a_block_goes_to_the_oldest_recording_that_waits() {
        let shared = Shared::default();
        assert_eq!(add(&shared, 0.1), BlockFor::Live);
        shared.waiting.borrow_mut().extend([waiting(1), waiting(2)]);
        assert_eq!(add(&shared, 0.2), BlockFor::StoppedRecording);
        shared.end(1);
        assert_eq!(add(&shared, 0.3), BlockFor::StoppedRecording);
        shared.end(2);
        assert_eq!(add(&shared, 0.4), BlockFor::Live);
        assert_eq!(samples(&shared, 1), [0.2]);
        assert_eq!(samples(&shared, 2), [0.3]);
        assert!(shared.waiting.borrow().is_empty());
    }

    #[test]
    fn a_late_answer_does_not_end_a_later_recording() {
        let shared = Shared::default();
        shared.waiting.borrow_mut().extend([waiting(1), waiting(2)]);
        // The wait for the first one was given up.
        assert!(samples(&shared, 1).is_empty());
        shared.end(1);
        assert_eq!(add(&shared, 0.5), BlockFor::StoppedRecording);
        assert_eq!(samples(&shared, 2), [0.5]);
    }

    /// The sound lost in `secs` seconds of blocks. `behind`: how far the
    /// context's clock is behind at each block, in ms.
    fn lost(secs: f64, behind: impl Fn(usize) -> f64) -> Option<f64> {
        let mut clock = Clock::default();
        for i in 1..=(secs / 0.08) as usize {
            let end = (i * FRAMES) as f64;
            clock.block(FRAMES, end, 5e9 + end / RATE * 1000.0 + behind(i), RATE);
        }
        clock.lost_secs(RATE, 0.0)
    }

    #[test]
    fn late_blocks_are_not_lost_sound() {
        assert_eq!(lost(20.0, |i| (i % 7) as f64 * 90.0), None);
        // An hour at a rate 0.1% apart: 3.6 s.
        assert_eq!(lost(3600.0, |i| i as f64 * 0.08), None);
        assert_eq!(lost(1.0, |_| 0.0), None);
    }

    #[test]
    fn a_clock_that_falls_behind_is_lost_sound() {
        // 25 times 18 ms, between seconds 4 and 6.
        let secs = lost(12.0, |i| (i.saturating_sub(50).min(25) * 18) as f64);
        assert!((secs.unwrap() - 0.45).abs() < 0.001);
    }

    #[test]
    fn a_computer_clock_that_is_set_forward_is_not_lost_sound() {
        let mut clock = Clock::default();
        for i in 1..=150 {
            let end = (i * FRAMES) as f64;
            let set = if i > 60 { 3000.0 } else { 0.0 };
            clock.block(FRAMES, end, 5e9 + end / RATE * 1000.0 + set, RATE);
        }
        assert_eq!(clock.lost_secs(RATE, 3000.0), None);
        assert!((clock.lost_secs(RATE, 0.0).unwrap() - 3.0).abs() < 0.001);
    }

    #[test]
    fn a_computer_clock_that_is_set_back_is_not_lost_sound() {
        let mut clock = Clock::default();
        for i in 1..=20 {
            let end = (i * FRAMES) as f64;
            let set = if i > 15 { -3000.0 } else { 0.0 };
            clock.block(FRAMES, end, 5e9 + end / RATE * 1000.0 + set, RATE);
        }
        assert_eq!(clock.lost_secs(RATE, -3000.0), None);
    }
}
