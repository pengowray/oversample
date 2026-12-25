//! One sound being made by a synthesizer: Batsune (`crate::bat_voice`) or
//! BirdNET dream (`crate::birdnet_dream`). Each sound gets a worker of its own.
//!
//! A synthesizer can't be interrupted while it works, so dropping the
//! [`Render`] ends its worker.

use futures_channel::oneshot;
use std::cell::RefCell;
use std::future::Future;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{MessageEvent, Worker};

/// A finished sound.
pub struct Sound {
    /// A WAV file.
    pub wav: Vec<u8>,
    /// The file name. A synthesizer gives one name to one sound only.
    pub file_name: String,
}

impl Sound {
    /// A worker's answer as a sound, or why it is none.
    pub fn new(wav: Vec<u8>, file_name: Option<String>) -> Result<Sound, String> {
        if wav.is_empty() {
            return Err("the synthesizer gave an empty file".to_string());
        }
        let file_name = file_name.ok_or("the synthesizer gave no file name")?;
        Ok(Sound { wav, file_name })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RenderError {
    /// The render was dropped, or a later [`Render::wait`] gets its sound.
    Stopped,
    Failed(String),
}

type Answer = Rc<RefCell<Option<oneshot::Sender<Result<Sound, RenderError>>>>>;

/// Reads a worker's message: the sound, why it failed, or None for a message
/// that is neither (progress).
pub type ReadMessage = fn(&JsValue) -> Option<Result<Sound, String>>;

/// A sound being made. Dropping it ends its worker.
pub struct Render {
    worker: Worker,
    answer: Answer,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_error: Closure<dyn FnMut(web_sys::Event)>,
}

impl Render {
    /// Sends `job` to a new worker running the script at `url`.
    pub fn start(url: &str, job: &JsValue, read: ReadMessage) -> Result<Render, String> {
        let worker = Worker::new(url).map_err(|e| format!("{e:?}"))?;
        let answer: Answer = Rc::new(RefCell::new(None));
        let send = |answer: &Answer, value: Result<Sound, String>| {
            if let Some(tx) = answer.borrow_mut().take() {
                let _ = tx.send(value.map_err(RenderError::Failed));
            }
        };
        let to = answer.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |ev: MessageEvent| {
            if let Some(value) = read(&ev.data()) {
                send(&to, value);
            }
        });
        let to = answer.clone();
        let on_error = Closure::<dyn FnMut(web_sys::Event)>::new(move |ev: web_sys::Event| {
            let message = ev
                .dyn_ref::<web_sys::ErrorEvent>()
                .map(|e| e.message())
                .filter(|m| !m.is_empty())
                .unwrap_or_else(|| "the synthesizer did not load".to_string());
            send(&to, Err(message));
        });
        worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        // Made before the job is sent, so that the worker ends if that fails.
        let render = Render {
            worker,
            answer,
            _on_message: on_message,
            _on_error: on_error,
        };
        render
            .worker
            .post_message(job)
            .map_err(|e| format!("{e:?}"))?;
        Ok(render)
    }

    /// The sound, when it is done. The sound goes to the last caller: an
    /// earlier `wait` ends with [`RenderError::Stopped`].
    pub fn wait(&self) -> impl Future<Output = Result<Sound, RenderError>> {
        let (tx, rx) = oneshot::channel();
        *self.answer.borrow_mut() = Some(tx);
        async move { rx.await.unwrap_or(Err(RenderError::Stopped)) }
    }
}

impl Drop for Render {
    fn drop(&mut self) {
        self.worker.terminate();
        // dropping the sender ends the wait
        self.answer.borrow_mut().take();
    }
}
