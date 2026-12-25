//! The Date section, the rows that show a date, and the dates read from file
//! names and from a D500X's File Time.

use super::values::{
    extract_tz_offset_minutes, format_date_long, format_tz_offset, humanize_relative, parse_date_ms,
};
use crate::state::MetadataView;
use leptos::prelude::*;

/// Render a parsed date with the original UTC offset, a localized
/// "Local: ..." line if the local interpretation differs, and a
/// humanized relative-time hint.
pub(super) fn date_block(value: &str) -> impl IntoView {
    let Some(ms) = parse_date_ms(value) else {
        return view! {
            <div class="metadata-value-block" title=value.to_string()>{value.to_string()}</div>
        }
        .into_any();
    };
    let had_time = value.contains('T') || value.contains(':');
    let orig_tz = extract_tz_offset_minutes(value);
    let rel = humanize_relative(ms);

    let primary_str = match orig_tz {
        Some(off) => format!(
            "{} {}",
            format_date_long(ms, had_time, Some(off)),
            format_tz_offset(off)
        ),
        // A bare date with no explicit zone (e.g. "2025-05-30") is parsed as UTC
        // midnight; render it in UTC too so it doesn't slip to the previous day
        // for viewers west of Greenwich.
        None if !had_time => format_date_long(ms, had_time, Some(0)),
        None => format_date_long(ms, had_time, None),
    };

    // A distinct "Local:" interpretation exists only when the original timestamp
    // pinned a specific tz AND that tz differs from the viewer's local tz.
    let local_line = orig_tz.and_then(|off| {
        let local_offset =
            -(js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms)).get_timezone_offset() as i32);
        if local_offset == off {
            return None;
        }
        Some(format!(
            "Local: {} {}",
            format_date_long(ms, had_time, None),
            format_tz_offset(local_offset),
        ))
    });

    let Some(local_str) = local_line else {
        return view! {
            <div class="metadata-value-block">{primary_str}</div>
            <div class="metadata-value-relative">{rel}</div>
        }
        .into_any();
    };

    // The local line is shown by default only for recent recordings (within the
    // last week); older ones start hidden. Either way the primary date is a
    // toggle — click it to show/hide the local interpretation.
    let within_week = {
        let age = js_sys::Date::now() - ms; // ms; positive = in the past
        age.abs() <= 7.0 * 86_400_000.0
    };
    let show_local = RwSignal::new(within_week);

    view! {
        <div
            class="metadata-value-block metadata-date-toggle"
            title="Click to toggle local time"
            on:click=move |_| show_local.update(|v| *v = !*v)
        >{primary_str}</div>
        {move || show_local.get().then({
            let local_str = local_str.clone();
            move || view! { <div class="metadata-value-local">{local_str}</div> }
        })}
        <div class="metadata-value-relative">{rel}</div>
    }
    .into_any()
}

/// Parse an 8- or 14-digit `YYYYMMDD[HHMMSS]` run into an ISO string, with
/// sanity bounds on each field. Returns None if it's not a plausible date.
fn parse_ymd_run(run: &str) -> Option<String> {
    if run.len() != 8 && run.len() != 14 {
        return None;
    }
    let y: i32 = run[0..4].parse().ok()?;
    let m: u32 = run[4..6].parse().ok()?;
    let d: u32 = run[6..8].parse().ok()?;
    if !(1990..=2100).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    if run.len() == 8 {
        return Some(format!("{y:04}-{m:02}-{d:02}"));
    }
    let hh: u32 = run[8..10].parse().ok()?;
    let mm: u32 = run[10..12].parse().ok()?;
    let ss: u32 = run[12..14].parse().ok()?;
    if hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    Some(format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}"))
}

/// Extract an ISO-ish datestamp embedded in a filename. Recognizes the common
/// recorder patterns `YYYYMMDD`, `YYYYMMDDHHMMSS`, and `YYYYMMDD[_-T ]HHMMSS`
/// (e.g. "PREFIX_20210630_223015.wav", "20240115.WAV"). Field bounds reject
/// most non-date digit runs. Returns the first plausible match.
pub(crate) fn date_from_filename(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    let n = chars.len();
    let is_d = |c: char| c.is_ascii_digit();
    let mut i = 0;
    while i < n {
        if !is_d(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && is_d(chars[i]) {
            i += 1;
        }
        let run_len = i - start;
        if run_len == 8 || run_len == 14 {
            let run: String = chars[start..i].iter().collect();
            if let Some(iso) = parse_ymd_run(&run) {
                // A bare YYYYMMDD may be followed by a separator + HHMMSS.
                if run_len == 8 && i < n && matches!(chars[i], '_' | '-' | 'T' | ' ') {
                    let t_start = i + 1;
                    let mut t_end = t_start;
                    while t_end < n && is_d(chars[t_end]) {
                        t_end += 1;
                    }
                    if t_end - t_start == 6 {
                        let t: String = chars[t_start..t_end].iter().collect();
                        let hh: u32 = t[0..2].parse().ok()?;
                        let mm: u32 = t[2..4].parse().ok()?;
                        let ss: u32 = t[4..6].parse().ok()?;
                        if hh <= 23 && mm <= 59 && ss <= 59 {
                            return Some(format!("{iso}T{hh:02}:{mm:02}:{ss:02}"));
                        }
                    }
                }
                return Some(iso);
            }
        }
    }
    None
}

/// A spacious row whose value is always rendered as a date (so the source label
/// can be descriptive, e.g. "GUANO timestamp", without relying on `classify`).
pub(super) fn date_row(label: String, value: String, view_mode: MetadataView) -> impl IntoView {
    let value_for_copy = value.clone();
    let on_copy = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        super::super::copy_to_clipboard(&value_for_copy);
    };
    let body = if view_mode == MetadataView::Original {
        view! { <div class="metadata-value-block" title=value.clone()>{value.clone()}</div> }
            .into_any()
    } else {
        date_block(&value).into_any()
    };
    view! {
        <div class="metadata-row metadata-row-spacious">
            <div class="metadata-key-line">
                <span class="metadata-key">{label}</span>
                <button class="copy-btn copy-btn-spacious" on:click=on_copy title="Copy">{"\u{2398}"}</button>
            </div>
            {body}
        </div>
    }
}

/// D500X "YYMMDD hh:mm:ss" as ISO 8601, assuming 20YY.
fn d500x_time_iso(v: &str) -> Option<String> {
    let (date, time) = v.trim().split_once(' ')?;
    if date.len() != 6 || !date.bytes().all(|b| b.is_ascii_digit()) || time.len() != 8 {
        return None;
    }
    Some(format!(
        "20{}-{}-{}T{}",
        &date[0..2],
        &date[2..4],
        &date[4..6],
        time
    ))
}

/// "Date" section: every date we can pull from the file's metadata, in rough
/// order of trust. Filesystem (created/modified) timestamps and the XC download
/// date need platform plumbing and are a follow-up.
pub(super) fn date_section(f: &crate::state::LoadedFile, view_mode: MetadataView) -> impl IntoView {
    let mut rows: Vec<(String, String)> = Vec::new();

    // 1. Datestamp embedded in the filename.
    if let Some(d) = date_from_filename(&f.name) {
        rows.push(("Filename".to_string(), d));
    }

    // 2. GUANO timestamp + any other date/time fields.
    if let Some(guano) = &f.audio.metadata.guano {
        for (k, v) in &guano.fields {
            if v.trim().is_empty() {
                continue;
            }
            let kl = k.to_ascii_lowercase();
            if kl == "timestamp" {
                rows.push(("GUANO timestamp".to_string(), v.clone()));
            } else if kl.contains("date") {
                rows.push((format!("GUANO {k}"), v.clone()));
            }
        }
    }

    // 2b. Recording time from a recorder's own metadata block (D500X writes
    // "File Time: YYMMDD hh:mm:ss").
    if let Some(block) = f
        .audio
        .metadata
        .wav
        .as_ref()
        .and_then(|w| w.recorder_block.as_ref())
    {
        if let Some((_, v)) = block.fields.iter().find(|(k, _)| k == "File Time") {
            let value = d500x_time_iso(v).unwrap_or_else(|| v.clone());
            rows.push((format!("{} file time", block.recorder), value));
        }
    }

    // 2c. Wildlife Acoustics timestamp ("2019-08-15 22:12:11-05:00"), unless the
    // GUANO timestamp above is the same.
    if let Some(wamd) = f.audio.metadata.wav.as_ref().and_then(|w| w.wamd.as_ref()) {
        let guano = f
            .audio
            .metadata
            .guano
            .as_ref()
            .map(|g| g.fields.as_slice())
            .unwrap_or_default();
        if let Some((_, v)) = wamd.fields.iter().find(|(k, _)| k == "Timestamp") {
            if !crate::audio::wamd::same_in_guano("Timestamp", v, guano) {
                rows.push((
                    format!("{} timestamp", wamd.recorder),
                    v.replacen(' ', "T", 1),
                ));
            }
        }
    }

    // 3. Recording date (+ time) and upload date from the site the file came
    // from (Xeno-canto, Wikimedia Commons, ...).
    if let Some(site_meta) = &f.site_metadata {
        let get = |key: &str| {
            site_meta
                .fields
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.clone())
                .filter(|v| !v.trim().is_empty())
        };
        let date_label = format!("{} date", site_meta.site.name());
        match (get("Date"), get("Time")) {
            (Some(d), Some(t)) => rows.push((date_label, format!("{d}T{t}"))),
            (Some(d), None) => rows.push((date_label, d)),
            _ => {}
        }
        if let Some(u) = get("Uploaded").or_else(|| get("Upload date")) {
            rows.push(("Uploaded".to_string(), u));
        }
    }

    let any = !rows.is_empty();
    let items: Vec<_> = rows
        .into_iter()
        .map(|(label, value)| date_row(label, value, view_mode).into_any())
        .collect();
    if any {
        view! {
            <div class="setting-group">
                <div class="setting-group-title setting-group-title-major">"Date"</div>
                {items}
            </div>
        }
        .into_any()
    } else {
        view! { <span></span> }.into_any()
    }
}

#[cfg(test)]
mod tests {
    use super::date_from_filename;

    #[test]
    fn filename_date_patterns() {
        assert_eq!(
            date_from_filename("20240115.WAV").as_deref(),
            Some("2024-01-15")
        );
        assert_eq!(
            date_from_filename("PREFIX_20210630_223015.wav").as_deref(),
            Some("2021-06-30T22:30:15"),
        );
        assert_eq!(
            date_from_filename("20210630223015.wav").as_deref(),
            Some("2021-06-30T22:30:15"),
        );
        assert_eq!(
            date_from_filename("AUDIOMOTH-20231101T080000.wav").as_deref(),
            Some("2023-11-01T08:00:00"),
        );
    }

    #[test]
    fn filename_date_rejects_non_dates() {
        // Too-large month/day, out-of-range year, random digit runs.
        assert_eq!(date_from_filename("track123456789.wav"), None);
        assert_eq!(date_from_filename("99999999.wav"), None);
        assert_eq!(date_from_filename("18000101.wav"), None); // year < 1990
        assert_eq!(date_from_filename("XC1008337.wav"), None); // XC id, not a date
        assert_eq!(date_from_filename("recording.wav"), None);
    }
}
