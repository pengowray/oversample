//! What kind of value a row has ([`classify`]), and functions that parse
//! values and format them as text: dates and UTC offsets, temperatures, JSON,
//! and the File section's format, bit depth, sample rate and file size.

use leptos::prelude::*;

/// Classify a metadata field by its display label. Drives formatted-mode
/// transforms (humanized dates, °F conversion, coordinate parsing, JSON
/// expansion) and is robust to both GUANO and XC field name variants.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum FieldKind {
    Date,
    Temperature,
    GpsPosition,
    /// A position the recorder's owner typed in (a D500X has no GPS).
    TypedPosition,
    License,
    /// Markdown text (Xeno-canto remarks). `classify` never returns this: the
    /// caller picks it for the one field it knows is Markdown.
    Markdown,
    None,
}

pub(super) fn classify(label: &str) -> FieldKind {
    let l = label.to_ascii_lowercase();
    if l == "date" || l == "recorded" || l == "timestamp" || l == "datetime" {
        FieldKind::Date
    } else if l.contains("temp") {
        FieldKind::Temperature
    } else if l == "gps position"
        || l == "coordinates"
        || l == "gps"
        || l == "loc position"
        || l == "position"
    {
        FieldKind::GpsPosition
    } else if l == "license" || l == "licence" || l == "lic" {
        FieldKind::License
    } else {
        FieldKind::None
    }
}

/// Parse a temperature value (string) into degrees Celsius.
/// Accepts e.g. "25", "25.5", "25C", "25 °C", "25°C". If the value
/// already contains "F", we assume Fahrenheit was intended and skip
/// the conversion.
fn parse_temp_c(value: &str) -> Option<f64> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let lower = v.to_ascii_lowercase();
    if lower.contains('f') && !lower.contains('c') {
        return None;
    }
    // Strip non-numeric trailing characters
    let num: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '.' || *c == '+')
        .collect();
    num.parse().ok()
}

/// Parse an ISO-ish date/time string into a JS epoch ms. Falls back to
/// js_sys::Date::parse which handles ISO 8601, RFC 2822, and a number
/// of looser shapes (incl. "2024-03-15").
pub(super) fn parse_date_ms(value: &str) -> Option<f64> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let ms = js_sys::Date::parse(v);
    if ms.is_nan() {
        None
    } else {
        Some(ms)
    }
}

/// Extract the UTC offset (in minutes) explicitly written in the
/// original timestamp string. Recognizes trailing `Z`, `+HH:MM`,
/// `-HH:MM`, `+HHMM`, `-HHMM`. Returns None if no offset is present.
pub(super) fn extract_tz_offset_minutes(value: &str) -> Option<i32> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    if v.ends_with('Z') || v.ends_with('z') {
        return Some(0);
    }
    // A timezone offset can only appear in the *time* portion. If there is no
    // time portion at all (a bare date like "2025-05-30"), there is no offset —
    // and scanning the whole string would mis-read the date's own "-" separators
    // (this is exactly how "2025-05-30" turned into the nonsensical "UTC-30:00":
    // the "30" after the last "-" was parsed as 30 hours). So bail out unless a
    // `T` or space separator marks where the time begins.
    let time_start = match v.find('T').or_else(|| v.find(' ')) {
        Some(i) => i + 1,
        None => return None,
    };
    let tail = &v[time_start..];
    let sign_idx = tail.rfind(|c: char| c == '+' || c == '-')?;
    let sign_char = tail.as_bytes()[sign_idx] as char;
    let off = &tail[sign_idx + 1..];
    let (h, m) = if let Some((h, m)) = off.split_once(':') {
        (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?)
    } else if off.len() == 4 {
        (off[..2].parse::<i32>().ok()?, off[2..].parse::<i32>().ok()?)
    } else if off.len() == 2 {
        (off.parse::<i32>().ok()?, 0)
    } else {
        return None;
    };
    // Reject implausible offsets. Real UTC offsets span −12:00..+14:00 with
    // minutes in 0..59 (e.g. +05:45 Nepal, +12:45 Chatham), so anything outside
    // that is a parse artefact rather than a real zone.
    if !(0..=14).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    let total = h * 60 + m;
    Some(if sign_char == '-' { -total } else { total })
}

pub(super) fn format_tz_offset(minutes: i32) -> String {
    if minutes == 0 {
        return "UTC".into();
    }
    let sign = if minutes < 0 { '-' } else { '+' };
    let m = minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", m / 60, m % 60)
}

/// Render a JS Date in a long, locale-sensitive format.
/// `tz_minutes`: if Some, render the date in that fixed UTC offset (so
/// the displayed wall-clock time matches the original timestamp string);
/// if None, render in the user's local time zone.
pub(super) fn format_date_long(ms: f64, had_time: bool, tz_minutes: Option<i32>) -> String {
    let opts = js_sys::Object::new();
    if had_time {
        let _ = js_sys::Reflect::set(&opts, &"dateStyle".into(), &"long".into());
        let _ = js_sys::Reflect::set(&opts, &"timeStyle".into(), &"medium".into());
    } else {
        let _ = js_sys::Reflect::set(&opts, &"dateStyle".into(), &"long".into());
    }
    let shifted_ms = match tz_minutes {
        Some(off) => {
            // Adjust the epoch so that the UTC reading at this offset
            // matches the wall-clock time in the original zone, then
            // force the formatter into UTC.
            let _ = js_sys::Reflect::set(&opts, &"timeZone".into(), &"UTC".into());
            ms + (off as f64) * 60_000.0
        }
        None => ms,
    };
    let d = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(shifted_ms));
    d.to_locale_string("default", &opts)
        .as_string()
        .unwrap_or_default()
}

/// "4 days ago" / "in 2 hours" style relative time.
pub(super) fn humanize_relative(ms: f64) -> String {
    let now = js_sys::Date::now();
    let delta_secs = (now - ms) / 1000.0;
    let abs = delta_secs.abs();
    let future = delta_secs < 0.0;
    let (n, unit) = if abs < 60.0 {
        (abs as i64, "second")
    } else if abs < 3600.0 {
        ((abs / 60.0) as i64, "minute")
    } else if abs < 86_400.0 {
        ((abs / 3600.0) as i64, "hour")
    } else if abs < 30.0 * 86_400.0 {
        ((abs / 86_400.0) as i64, "day")
    } else if abs < 365.0 * 86_400.0 {
        ((abs / (30.0 * 86_400.0)) as i64, "month")
    } else {
        ((abs / (365.0 * 86_400.0)) as i64, "year")
    };
    let plural = if n == 1 { "" } else { "s" };
    if future {
        format!("in {n} {unit}{plural}")
    } else if n == 0 {
        "just now".into()
    } else {
        format!("{n} {unit}{plural} ago")
    }
}

/// Try to extract a balanced JSON array/object from a string that may
/// contain a prefix or trailing junk. Returns the parsed Value if the
/// extracted slice round-trips through serde_json.
pub(super) fn extract_json(value: &str) -> Option<serde_json::Value> {
    let s = value.trim();
    let start = s.find(|c: char| c == '[' || c == '{')?;
    // Find the matching closing bracket using simple depth tracking
    // (good enough for the well-behaved JSON we see in GUANO).
    let bytes = s.as_bytes();
    let open = bytes[start] as char;
    let close = if open == '[' { ']' } else { '}' };
    let mut depth = 0i32;
    let mut end = None;
    let mut in_str = false;
    let mut esc = false;
    for (i, b) in bytes.iter().enumerate().skip(start) {
        let c = *b as char;
        if in_str {
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            x if x == open => depth += 1,
            x if x == close => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = end?;
    serde_json::from_str(&s[start..end]).ok()
}

/// Render an extracted JSON value as a small nested "k: v" block.
pub(super) fn json_block(json: &serde_json::Value) -> impl IntoView {
    fn line(key: String, val: String) -> impl IntoView {
        view! {
            <div class="metadata-json-line">
                <span class="metadata-json-key">{key}</span>
                <span class="metadata-json-sep">": "</span>
                <span class="metadata-json-val">{val}</span>
            </div>
        }
    }
    fn flatten_value(v: &serde_json::Value) -> String {
        match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Null => "null".into(),
            other => other.to_string(),
        }
    }
    let entries: Vec<_> = match json {
        serde_json::Value::Array(arr) => arr
            .iter()
            .flat_map(|v| match v {
                serde_json::Value::Object(map) => map
                    .iter()
                    .map(|(k, v)| line(k.clone(), flatten_value(v)).into_any())
                    .collect::<Vec<_>>(),
                other => vec![line(String::new(), flatten_value(other)).into_any()],
            })
            .collect(),
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(k, v)| line(k.clone(), flatten_value(v)).into_any())
            .collect(),
        other => vec![line(String::new(), flatten_value(other)).into_any()],
    };
    view! { <div class="metadata-json-block">{entries}</div> }
}

/// Parse a temperature value and return (°C string, °F string).
/// Both formatted to 0 dp when near-integer, otherwise 1 dp.
pub(super) fn format_temp_c_f(value: &str) -> Option<(String, String)> {
    let c = parse_temp_c(value)?;
    let f = c * 9.0 / 5.0 + 32.0;
    let fmt = |n: f64| {
        if (n - n.round()).abs() < 0.05 {
            format!("{n:.0}")
        } else {
            format!("{n:.1}")
        }
    };
    Some((
        format!("{}\u{00B0}C", fmt(c)),
        format!("{}\u{00B0}F", fmt(f)),
    ))
}

/// The Sample rate row's value: "384 kHz", "44.1 kHz", "38.4 kHz". The row never wraps,
/// so the space is an ordinary one, and the row's Copy button copies it as shown.
/// (`file_badges`, `suggestions` and `xc_browser` each have their own version; they
/// differ in spacing and precision.)
pub(super) fn sample_rate_row_value(hz: u32) -> String {
    format!("{} kHz", crate::format_units::sample_rate_khz_value(hz))
}

/// Format row: the container name, plus RF64 when the file uses 64-bit sizes.
pub(super) fn format_text(meta: &crate::types::FileMetadata) -> String {
    match &meta.wav {
        Some(w) if w.rf64 => format!("{} (RF64)", meta.format),
        _ => meta.format.to_string(),
    }
}

/// Bit depth row: "16-bit", "32-bit float", "Lossy", or "12-bit,
/// stored as 16-bit" when the file declares fewer significant bits than the
/// sample width.
pub(super) fn bit_depth_text(meta: &crate::types::FileMetadata) -> String {
    let float = if meta.is_float { " float" } else { "" };
    match (
        meta.pcm_bits(),
        meta.wav.as_ref().and_then(|w| w.valid_bits),
    ) {
        (Some(width), Some(valid)) => format!("{valid}-bit{float}, stored as {width}-bit"),
        _ => meta.bit_depth_label(),
    }
}

pub(super) fn format_file_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_tz_offset_minutes, format_tz_offset, sample_rate_row_value};

    #[test]
    fn the_sample_rate_row_has_an_ordinary_space() {
        assert_eq!(sample_rate_row_value(384_000), "384 kHz");
        assert_eq!(sample_rate_row_value(38_400), "38.4 kHz");
        assert_eq!(sample_rate_row_value(44_100), "44.1 kHz");
        assert_eq!(sample_rate_row_value(500_000), "500 kHz");
    }

    #[test]
    fn tz_offset_bare_date_is_none() {
        // The XC1008337 regression: a bare date must NOT yield a timezone
        // offset (the "-30" in "2025-05-30" was being read as UTC-30:00).
        assert_eq!(extract_tz_offset_minutes("2025-05-30"), None);
        assert_eq!(extract_tz_offset_minutes("1999-12-31"), None);
        assert_eq!(extract_tz_offset_minutes("2025-01-05"), None);
    }

    #[test]
    fn tz_offset_zulu() {
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45Z"), Some(0));
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45z"), Some(0));
    }

    #[test]
    fn tz_offset_colon_forms() {
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45+05:00"),
            Some(300)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45-05:00"),
            Some(-300)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45+05:30"),
            Some(330)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45-09:30"),
            Some(-570)
        );
        // Space separator instead of 'T'.
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30 10:30:45-05:00"),
            Some(-300)
        );
        // Odd-but-real three-quarter-hour zone (Chatham Islands, +12:45).
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45+12:45"),
            Some(765)
        );
    }

    #[test]
    fn tz_offset_compact_forms() {
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45+0530"),
            Some(330)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45-0530"),
            Some(-330)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45+05"),
            Some(300)
        );
        assert_eq!(
            extract_tz_offset_minutes("2025-05-30T10:30:45-08"),
            Some(-480)
        );
    }

    #[test]
    fn tz_offset_no_offset_present() {
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45"), None);
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30"), None);
    }

    #[test]
    fn tz_offset_invalid_or_empty() {
        assert_eq!(extract_tz_offset_minutes(""), None);
        assert_eq!(extract_tz_offset_minutes("   "), None);
        assert_eq!(extract_tz_offset_minutes("not a date"), None);
        // Implausible offsets are rejected rather than displayed.
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45+30:00"), None);
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45-99:99"), None);
        assert_eq!(extract_tz_offset_minutes("2025-05-30T10:30:45+05:99"), None);
    }

    #[test]
    fn format_offset_roundtrips() {
        assert_eq!(format_tz_offset(0), "UTC");
        assert_eq!(format_tz_offset(300), "UTC+05:00");
        assert_eq!(format_tz_offset(-300), "UTC-05:00");
        assert_eq!(format_tz_offset(330), "UTC+05:30");
        assert_eq!(format_tz_offset(-570), "UTC-09:30");
        assert_eq!(format_tz_offset(765), "UTC+12:45");
    }
}
