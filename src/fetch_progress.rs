//! Downloads that report how many bytes have arrived, for progress bars.
//!
//! The body is read with the response's `ReadableStream` reader, a chunk at a time.
//! The total comes from `Content-Length`, which browsers let a page read for any
//! response, cross-origin ones included.

use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Bytes received so far, and the size of the whole download if it is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub received: u64,
    /// None when the server sent no length, and when more bytes have arrived than it
    /// said: `Content-Length` counts the compressed body, the reader gives the bytes
    /// after decompression.
    pub total: Option<u64>,
}

impl Progress {
    pub fn new(received: u64, total: Option<u64>) -> Self {
        Progress {
            received,
            total: total.filter(|t| *t > 0 && received <= *t),
        }
    }

    /// Whole percent received, 0 to 100, when the total is known.
    pub fn percent(self) -> Option<u32> {
        self.total.map(|t| {
            ((self.received as f64 / t as f64) * 100.0)
                .floor()
                .min(100.0) as u32
        })
    }
}

/// The response's `Content-Length`, if it sent one.
pub fn content_length(resp: &web_sys::Response) -> Option<u64> {
    resp.headers()
        .get("Content-Length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse().ok())
}

fn js_msg(e: wasm_bindgen::JsValue) -> String {
    e.as_string()
        .or_else(|| {
            js_sys::Reflect::get(&e, &"message".into())
                .ok()
                .and_then(|m| m.as_string())
        })
        .unwrap_or_else(|| format!("{e:?}"))
}

/// The error of a download that its caller stopped ([`read_body_while`]).
pub const STOPPED: &str = "download stopped";

/// Reads `resp`'s body, calling `on_progress` before the first chunk and after each one.
pub async fn read_body(
    resp: &web_sys::Response,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>, String> {
    read_body_while(resp, &mut |p| {
        on_progress(p);
        true
    })
    .await
}

/// [`read_body`], stopped when `on_progress` returns false: the download is
/// cancelled and the result is `Err(STOPPED)`. The first call, before any bytes,
/// already has the length the server sent, so a caller can refuse a file that is too
/// large before it downloads.
pub async fn read_body_while(
    resp: &web_sys::Response,
    on_progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Vec<u8>, String> {
    let total = content_length(resp);
    let Some(body) = resp.body() else {
        // No stream (an empty body): read it whole.
        let promise = resp.array_buffer().map_err(js_msg)?;
        let buf = JsFuture::from(promise).await.map_err(js_msg)?;
        let bytes = js_sys::Uint8Array::new(&buf).to_vec();
        if !on_progress(Progress::new(bytes.len() as u64, total)) {
            return Err(STOPPED.into());
        }
        return Ok(bytes);
    };
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    let stop = |reader: &web_sys::ReadableStreamDefaultReader| {
        let _ = reader.cancel();
        Err(STOPPED.to_string())
    };
    if !on_progress(Progress::new(0, total)) {
        return stop(&reader);
    }
    // Capped, so a wrong length cannot reserve gigabytes up front.
    let mut bytes = Vec::with_capacity(total.unwrap_or(0).min(256 << 20) as usize);
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(js_msg)?;
        let done = js_sys::Reflect::get(&chunk, &"done".into())
            .ok()
            .and_then(|d| d.as_bool())
            .unwrap_or(true);
        if done {
            break;
        }
        let value: js_sys::Uint8Array = js_sys::Reflect::get(&chunk, &"value".into())
            .map_err(js_msg)?
            .unchecked_into();
        let start = bytes.len();
        bytes.resize(start + value.length() as usize, 0);
        value.copy_to(&mut bytes[start..]);
        if !on_progress(Progress::new(bytes.len() as u64, total)) {
            return stop(&reader);
        }
    }
    Ok(bytes)
}

/// GETs `url` and reads the body with progress. Errors read like those of
/// `file_sidebar::fetch_bytes`: "HTTP 404", "fetch error: ...".
pub async fn fetch_bytes(
    url: &str,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>, String> {
    fetch_bytes_while(url, &mut |p| {
        on_progress(p);
        true
    })
    .await
}

/// [`fetch_bytes`], stopped when `on_progress` returns false ([`read_body_while`]).
pub async fn fetch_bytes_while(
    url: &str,
    on_progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Vec<u8>, String> {
    fetch_bytes_checked(url, on_progress)
        .await
        .map_err(String::from)
}

/// Why a download failed: a refusal for now (HTTP 429), which says when to try again,
/// or anything else, as [`fetch_bytes`] words it.
#[derive(Clone, Debug, PartialEq)]
pub enum FetchError {
    TooManyRequests(Refused),
    Failed(String),
}

/// A refusal for now (HTTP 429).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Refused {
    /// The seconds of the server's `Retry-After`, when it sent them.
    pub retry_after: Option<u64>,
    /// Oversample's server has reached its download limit for the file's source, for
    /// all users together (its body has `"limit": "download"`). Otherwise it is the
    /// limit for this user's address.
    pub download_limit: bool,
}

/// Whether the body of a 429 from Oversample's server is its download limit for a
/// source: `{"error": "...", "limit": "download", ...}`.
pub fn is_download_limit(body: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(body)
        .is_ok_and(|v| v.get("limit").and_then(|l| l.as_str()) == Some("download"))
}

/// The [`Refused`] of a 429 response, reading its body.
async fn refused(resp: &web_sys::Response) -> Refused {
    let retry_after = retry_after(resp);
    let body = match resp.text() {
        Ok(p) => JsFuture::from(p)
            .await
            .ok()
            .and_then(|v| v.as_string())
            .unwrap_or_default(),
        Err(_) => String::new(),
    };
    Refused {
        retry_after,
        download_limit: is_download_limit(&body),
    }
}

impl From<FetchError> for String {
    fn from(e: FetchError) -> Self {
        match e {
            FetchError::TooManyRequests(_) => "HTTP 429".to_string(),
            FetchError::Failed(m) => m,
        }
    }
}

/// The seconds of a response's `Retry-After`. The date form is not read. Another
/// site's header is readable only when it lists it in `Access-Control-Expose-Headers`,
/// as the search server does.
pub fn retry_after(resp: &web_sys::Response) -> Option<u64> {
    parse_retry_after(&resp.headers().get("retry-after").ok().flatten()?)
}

fn parse_retry_after(v: &str) -> Option<u64> {
    v.trim().parse().ok()
}

/// [`fetch_bytes_while`], telling a refusal for now (HTTP 429) from other failures.
pub async fn fetch_bytes_checked(
    url: &str,
    on_progress: &mut dyn FnMut(Progress) -> bool,
) -> Result<Vec<u8>, FetchError> {
    let failed = |m: String| FetchError::Failed(m);
    let window = web_sys::window().ok_or_else(|| failed("No window".into()))?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| failed(format!("fetch error: {e:?}")))?
        .dyn_into()
        .map_err(|_| failed("Response cast failed".to_string()))?;
    if resp.status() == 429 {
        return Err(FetchError::TooManyRequests(refused(&resp).await));
    }
    if !resp.ok() {
        return Err(failed(format!("HTTP {}", resp.status())));
    }
    read_body_while(&resp, on_progress).await.map_err(failed)
}

/// Asks `url` for its first byte, to learn why an `<audio>` element could not play it,
/// since the element does not say. `Some` if the server refuses for now (HTTP 429);
/// `None` for any other answer.
pub async fn refused_for_now(url: &str) -> Option<Refused> {
    let window = web_sys::window()?;
    let init = web_sys::RequestInit::new();
    let headers = web_sys::Headers::new().ok()?;
    headers.set("Range", "bytes=0-0").ok()?;
    init.set_headers(&headers);
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(url, &init))
        .await
        .ok()?
        .dyn_into()
        .ok()?;
    if resp.status() == 429 {
        // A short JSON body, which says which limit it is.
        return Some(refused(&resp).await);
    }
    if let Some(body) = resp.body() {
        // Only the status is wanted.
        let _ = body.cancel();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_limit_bodies() {
        assert!(is_download_limit(
            r#"{"error":"...","limit":"download","host":"inaturalist","source":"iNaturalist","window":"day"}"#
        ));
        assert!(!is_download_limit(
            r#"{"error":"Too many requests. Try again in 2 seconds."}"#
        ));
        assert!(!is_download_limit(""));
        assert!(!is_download_limit("<html>429</html>"));
    }

    #[test]
    fn retry_after_seconds() {
        assert_eq!(parse_retry_after("6"), Some(6));
        assert_eq!(parse_retry_after(" 12 "), Some(12));
        assert_eq!(parse_retry_after("Wed, 21 Oct 2026 07:28:00 GMT"), None);
    }

    #[test]
    fn percent_is_whole_and_capped() {
        assert_eq!(Progress::new(0, Some(1000)).percent(), Some(0));
        assert_eq!(Progress::new(999, Some(1000)).percent(), Some(99));
        assert_eq!(Progress::new(1000, Some(1000)).percent(), Some(100));
        assert_eq!(Progress::new(500, None).percent(), None);
    }

    #[test]
    fn a_total_passed_or_zero_is_dropped() {
        // Compressed responses: more bytes arrive than Content-Length said.
        assert_eq!(Progress::new(1500, Some(1000)).total, None);
        assert_eq!(Progress::new(0, Some(0)).total, None);
        assert_eq!(Progress::new(10, Some(1000)).total, Some(1000));
    }
}
