//! One `fetch` helper for the cloud module.

use crate::web_util::within;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortController, AbortSignal, Blob, ReadableStreamDefaultReader, Response};

/// What a request sends.
pub enum Body {
    Text(String),
    Bytes(js_sys::Uint8Array),
}

/// A request to send.
pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Vec<(&'a str, String)>,
    pub body: Option<Body>,
    /// Names of the response headers the caller reads ([`Reply::header`]).
    pub read_headers: &'a [&'a str],
    /// The caller wants the body of a reply with one of these statuses as a
    /// file ([`Reply::blob`]). The body of any other success is not read then.
    pub blob_for: &'a [u16],
    /// Stops the request. It then ends as [`NoResponse`].
    pub signal: Option<&'a AbortSignal>,
    /// Send the browser's cookies for the URL's site (the Oversample API's
    /// sign-in session).
    pub with_cookies: bool,
    /// Let the request finish after the page is hidden or closed. Browsers
    /// refuse bodies over 64 KB with this set, so it is only used for small
    /// ones.
    pub keepalive: bool,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Self {
        Self {
            method,
            url,
            headers: Vec::new(),
            body: None,
            read_headers: &[],
            blob_for: &[],
            signal: None,
            with_cookies: false,
            keepalive: false,
        }
    }

    pub fn header(mut self, name: &'a str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    pub fn body(mut self, body: String) -> Self {
        self.body = Some(Body::Text(body));
        self
    }
}

/// The status and text of a response.
pub struct Reply {
    pub status: u16,
    pub body: String,
    /// The body, for the statuses of [`Request::blob_for`].
    pub blob: Option<Blob>,
    /// Those of [`Request::read_headers`] the response has and the browser lets
    /// the page read.
    headers: Vec<(String, String)>,
}

impl Reply {
    /// A response header, by the name given in [`Request::read_headers`].
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Largest body sent with `keepalive` (browsers allow 64 KB in all).
const KEEPALIVE_MAX_BYTES: usize = 60_000;

/// How long the server may be silent: until it answers a request that has no
/// body, and between two pieces of an answer. A connection that is lost while the
/// device sleeps or changes its network can give no error at all.
const SILENCE_MS: i32 = 30_000;

/// The same until the server answers a request that has a body, which has to be
/// sent first. The largest body is a part of a recording (8 MiB): at less than
/// 14 kB/s it takes longer, and the upload goes on from what Drive has by then.
const SILENCE_AFTER_BODY_MS: i32 = 600_000;

/// No response: offline, the server could not be reached or was silent for
/// too long, the browser blocked the response, or its body broke off.
#[derive(Clone, Copy, Debug)]
pub struct NoResponse;

/// Ends its request when it is dropped, which does nothing to one that has ended.
struct Running(AbortController);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Running {
    /// End the request also when `signal` is aborted.
    fn stop_with(&self, signal: &AbortSignal) -> Result<(), JsValue> {
        let abort = js_sys::Reflect::get(&self.0, &"abort".into())?;
        let abort = abort.dyn_into::<js_sys::Function>()?.bind0(&self.0);
        signal.add_event_listener_with_callback("abort", &abort)
    }
}

/// Send `req`.
pub async fn send(req: Request<'_>) -> Result<Reply, NoResponse> {
    let window = web_sys::window().ok_or(NoResponse)?;
    let init = web_sys::RequestInit::new();
    init.set_method(req.method);
    let headers = web_sys::Headers::new().map_err(|_| NoResponse)?;
    for (name, value) in &req.headers {
        headers.set(name, value).map_err(|_| NoResponse)?;
    }
    init.set_headers(&headers);
    if req.with_cookies {
        init.set_credentials(web_sys::RequestCredentials::Include);
    }
    let small = match &req.body {
        None => true,
        Some(Body::Text(t)) => t.len() < KEEPALIVE_MAX_BYTES,
        Some(Body::Bytes(_)) => false,
    };
    if req.keepalive && small {
        let _ = js_sys::Reflect::set(&init, &"keepalive".into(), &JsValue::TRUE);
    }
    let running = Running(AbortController::new().map_err(|_| NoResponse)?);
    if let Some(signal) = req.signal {
        if signal.aborted() {
            return Err(NoResponse);
        }
        running.stop_with(signal).map_err(|_| NoResponse)?;
    }
    init.set_signal(Some(&running.0.signal()));
    match &req.body {
        None => {}
        Some(Body::Text(text)) => init.set_body(&JsValue::from_str(text)),
        Some(Body::Bytes(bytes)) => init.set_body(bytes),
    }
    let answer = JsFuture::from(window.fetch_with_str_and_init(req.url, &init));
    let limit = match req.body {
        None => SILENCE_MS,
        Some(_) => SILENCE_AFTER_BODY_MS,
    };
    let resp: Response = within(limit, answer)
        .await
        .ok_or(NoResponse)?
        .map_err(|_| NoResponse)?
        .dyn_into()
        .map_err(|_| NoResponse)?;
    let headers = req
        .read_headers
        .iter()
        .filter_map(|&n| Some((n.to_string(), resp.headers().get(n).ok()??)))
        .collect();
    let status = resp.status();
    let mut blob = None;
    let mut body = String::new();
    if req.blob_for.contains(&status) {
        blob = Some(read_body(&resp).await?);
    } else if !resp.ok() || req.blob_for.is_empty() {
        let text = JsFuture::from(read_body(&resp).await?.text()).await;
        body = text.ok().and_then(|t| t.as_string()).unwrap_or_default();
    }
    Ok(Reply {
        status,
        body,
        blob,
        headers,
    })
}

/// The body of `resp`, read piece by piece to notice when no more arrives.
async fn read_body(resp: &Response) -> Result<Blob, NoResponse> {
    let pieces = js_sys::Array::new();
    if let Some(body) = resp.body() {
        let reader: ReadableStreamDefaultReader = body.get_reader().unchecked_into();
        loop {
            let piece = within(SILENCE_MS, JsFuture::from(reader.read()))
                .await
                .ok_or(NoResponse)?
                .map_err(|_| NoResponse)?;
            let get = |name: &str| js_sys::Reflect::get(&piece, &name.into());
            if get("done").map_err(|_| NoResponse)?.is_truthy() {
                break;
            }
            pieces.push(&get("value").map_err(|_| NoResponse)?);
        }
    }
    Blob::new_with_u8_array_sequence(&pieces).map_err(|_| NoResponse)
}

/// `encodeURIComponent`.
pub fn encode(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}
