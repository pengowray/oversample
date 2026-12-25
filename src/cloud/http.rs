//! One `fetch` helper for the cloud module.

use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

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
    pub signal: Option<&'a web_sys::AbortSignal>,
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
    pub blob: Option<web_sys::Blob>,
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

/// No response at all: offline, the server could not be reached, or the
/// browser blocked the response. Also when a body that is wanted as a file
/// breaks off.
#[derive(Clone, Copy, Debug)]
pub struct NoResponse;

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
    init.set_signal(req.signal);
    match &req.body {
        None => {}
        Some(Body::Text(text)) => init.set_body(&JsValue::from_str(text)),
        Some(Body::Bytes(bytes)) => init.set_body(bytes),
    }
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(req.url, &init))
        .await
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
        let read = JsFuture::from(resp.blob().map_err(|_| NoResponse)?).await;
        blob = Some(
            read.map_err(|_| NoResponse)?
                .dyn_into()
                .map_err(|_| NoResponse)?,
        );
    } else if resp.ok() && !req.blob_for.is_empty() {
        if let Some(unwanted) = resp.body() {
            let _ = unwanted.cancel();
        }
    } else if let Ok(text) = resp.text() {
        body = JsFuture::from(text)
            .await
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default();
    }
    Ok(Reply {
        status,
        body,
        blob,
        headers,
    })
}

/// `encodeURIComponent`.
pub fn encode(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}
