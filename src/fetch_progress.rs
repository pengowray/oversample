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

/// Reads `resp`'s body, calling `on_progress` before the first chunk and after each one.
pub async fn read_body(
    resp: &web_sys::Response,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>, String> {
    let total = content_length(resp);
    let Some(body) = resp.body() else {
        // No stream (an empty body): read it whole.
        let promise = resp.array_buffer().map_err(js_msg)?;
        let buf = JsFuture::from(promise).await.map_err(js_msg)?;
        let bytes = js_sys::Uint8Array::new(&buf).to_vec();
        on_progress(Progress::new(bytes.len() as u64, total));
        return Ok(bytes);
    };
    let reader: web_sys::ReadableStreamDefaultReader = body.get_reader().unchecked_into();
    // Capped, so a wrong length cannot reserve gigabytes up front.
    let mut bytes = Vec::with_capacity(total.unwrap_or(0).min(256 << 20) as usize);
    on_progress(Progress::new(0, total));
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
        on_progress(Progress::new(bytes.len() as u64, total));
    }
    Ok(bytes)
}

/// GETs `url` and reads the body with progress. Errors read like those of
/// `file_sidebar::fetch_bytes`: "HTTP 404", "fetch error: ...".
pub async fn fetch_bytes(
    url: &str,
    on_progress: &mut dyn FnMut(Progress),
) -> Result<Vec<u8>, String> {
    let window = web_sys::window().ok_or("No window")?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(url))
        .await
        .map_err(|e| format!("fetch error: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Response cast failed".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    read_body(&resp, on_progress).await
}

#[cfg(test)]
mod tests {
    use super::*;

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
