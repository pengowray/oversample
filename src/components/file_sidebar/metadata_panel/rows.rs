//! The rows the sections are made of: one-line rows, rows with the value under
//! the label, and the File section's Path row. Also how a row shows its value
//! in the Formatted and Original views, and which address its open button
//! opens.

use super::dates::date_block;
use super::position::gps_block;
use super::values::{
    classify, extract_json, format_file_size, format_temp_c_f, json_block, FieldKind,
};
use crate::state::{AppState, MetadataView};
use leptos::prelude::*;
use oversample_core::position::parse_lat_lon;

/// Inline (single-line) metadata row — used by the File section.
pub(super) fn inline_row(
    label: String,
    value: String,
    label_title: Option<String>,
) -> impl IntoView {
    inline_row_class(label, value, label_title, "")
}

/// An inline row whose value wraps onto more lines when it is too long to fit
/// beside the label. Used for Oversample's GUANO rows, where a mic name can be
/// long.
pub(super) fn inline_row_wrapping(
    label: String,
    value: String,
    label_title: Option<String>,
) -> impl IntoView {
    inline_row_class(label, value, label_title, " metadata-row-wraps")
}

fn inline_row_class(
    label: String,
    value: String,
    label_title: Option<String>,
    extra_class: &'static str,
) -> impl IntoView {
    let value_for_copy = value.clone();
    let value_for_title = value.clone();
    let on_copy = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        super::super::copy_to_clipboard(&value_for_copy);
    };
    view! {
        <div class=format!("setting-row metadata-row metadata-row-inline{extra_class}")>
            <span class="setting-label" title=label_title.unwrap_or_default()>{label}</span>
            <span class="setting-value metadata-value" title=value_for_title>{value}</span>
            <button class="copy-btn" on:click=on_copy title="Copy">{"\u{2398}"}</button>
        </div>
    }
}

/// The File section's Path row (desktop): the full path under the label,
/// wrapping between folder names, so the file name at the end always shows.
/// Copy is always shown, as in the hash rows, so it can be reached by touch.
pub(super) fn path_row(state: AppState, path: String) -> impl IntoView {
    let for_copy = path.clone();
    let for_open = path.clone();
    let on_copy = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        super::super::copy_to_clipboard(&for_copy);
    };
    let on_open = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        crate::recording_folder::open_containing(state, for_open.clone());
    };
    let folder = crate::recording_folder::head_and_tail(&path).0;
    view! {
        <div class="metadata-row path-row" data-testid="info-path-row">
            <div class="path-row-head">
                <span class="setting-label">"Path"</span>
                <button class="hash-calc-btn path-open-btn" title=folder on:click=on_open>
                    "Open folder"
                </button>
                <button class="copy-btn copy-btn-spacious" on:click=on_copy title="Copy">{"\u{2398}"}</button>
            </div>
            <div class="path-row-value path-text" title=path.clone()>
                {crate::recording_folder::path_view(&path)}
            </div>
        </div>
    }
}

/// Spacious row (key on its own line, value beneath). Used for all
/// sections other than the File summary. Honors the Formatted/Original
/// view mode for value rendering.
pub(super) fn spacious_row(
    label: String,
    value: String,
    label_title: Option<String>,
    view_mode: MetadataView,
) -> impl IntoView {
    let kind = classify(&label);
    let open = open_link(kind, &value, None);
    spacious_row_as(label, value, label_title, view_mode, kind, open)
}

/// A spacious row whose value is formatted as `kind`, whatever its label, and
/// whose open-in-new-tab button opens `open`.
pub(super) fn spacious_row_as(
    label: String,
    value: String,
    label_title: Option<String>,
    view_mode: MetadataView,
    kind: FieldKind,
    open: Option<String>,
) -> impl IntoView {
    let body = render_value_body(&label, &value, kind, view_mode);
    spacious_row_showing(body, label, value, label_title, open)
}

/// A spacious row that shows `body` for its value. Copy still copies `value`.
pub(super) fn spacious_row_showing(
    body: AnyView,
    label: String,
    value: String,
    label_title: Option<String>,
    open: Option<String>,
) -> impl IntoView {
    let value_for_copy = value;
    let on_copy = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        super::super::copy_to_clipboard(&value_for_copy);
    };

    let open = open.map(|href| {
        view! {
            <a class="copy-btn copy-btn-spacious open-link-btn" href=href target="_blank"
                rel="noopener noreferrer" title="Open in new tab">{"\u{2197}"}</a>
        }
    });

    view! {
        <div class="metadata-row metadata-row-spacious">
            <div class="metadata-key-line">
                <span class="metadata-key" title=label_title.unwrap_or_default()>{label}</span>
                {open}
                <button class="copy-btn copy-btn-spacious" on:click=on_copy title="Copy">{"\u{2398}"}</button>
            </div>
            {body}
        </div>
    }
}

/// The row of a long JSON value: its size, or in the Original view the text in a box that
/// scrolls. Copy is always shown, because the row is there to copy the text from.
pub(super) fn json_row(
    label: String,
    value: String,
    label_title: String,
    view_mode: MetadataView,
) -> impl IntoView {
    let for_copy = value.clone();
    let on_copy = move |ev: web_sys::MouseEvent| {
        ev.stop_propagation();
        super::super::copy_to_clipboard(&for_copy);
    };
    let body = if view_mode == MetadataView::Original {
        view! { <div class="metadata-value-block metadata-json-text" tabindex="0">{value}</div> }
            .into_any()
    } else {
        let size = format_file_size(value.len() as u64);
        view! { <div class="metadata-value-block">{format!("JSON, {size}")}</div> }.into_any()
    };
    view! {
        <div class="metadata-row metadata-row-spacious">
            <div class="metadata-key-line">
                <span class="metadata-key" title=label_title>{label}</span>
                <button class="hash-calc-btn" on:click=on_copy title="Copy the settings as JSON">
                    "Copy"
                </button>
            </div>
            {body}
        </div>
    }
}

/// The address a row's open-in-new-tab button opens: the value, when it is
/// one web address. A License row opens the licence's page from
/// `license_link`, so Xeno-canto's "//creativecommons.org/..." values, short
/// CC names and Commons' "License URL" field get a button too.
pub(super) fn open_link(kind: FieldKind, value: &str, license_url: Option<&str>) -> Option<String> {
    match kind {
        FieldKind::License => crate::license::license_link(value, license_url),
        _ => web_link(value),
    }
}

/// The value as a link to open, when the whole value is one http or https URL.
fn web_link(value: &str) -> Option<String> {
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    ((lower.starts_with("https://") || lower.starts_with("http://"))
        && !v.contains(char::is_whitespace))
    .then(|| v.to_string())
}

/// Render the value portion of a spacious row according to view mode
/// and detected field kind.
fn render_value_body(
    label: &str,
    value: &str,
    kind: FieldKind,
    view_mode: MetadataView,
) -> leptos::tachys::view::any_view::AnyView {
    // Values with line breaks (Xeno-canto remarks) keep them.
    let raw_class = if value.contains('\n') {
        "metadata-value-block metadata-value-lines"
    } else {
        "metadata-value-block"
    };
    let raw = || {
        view! {
            <div class=raw_class title=value.to_string()>{value.to_string()}</div>
        }
        .into_any()
    };

    if view_mode == MetadataView::Original {
        return raw();
    }

    match kind {
        FieldKind::Date => date_block(value).into_any(),
        FieldKind::Temperature => {
            if let Some((c, f)) = format_temp_c_f(value) {
                view! {
                    <div class="metadata-value-block">
                        {c}
                        " "
                        <span class="metadata-aside">"("{f}")"</span>
                    </div>
                }
                .into_any()
            } else {
                raw()
            }
        }
        FieldKind::GpsPosition | FieldKind::TypedPosition => {
            let note = (kind == FieldKind::TypedPosition).then_some("Typed into the recorder");
            if let Some((lat, lon)) = parse_lat_lon(value) {
                gps_block(lat, lon, note).into_any()
            } else {
                raw()
            }
        }
        FieldKind::License => {
            // The short label, with the value as sent below it when it differs
            // by more than letter case ("CC0 1.0" over "CC0"; "CC BY-SA 4.0"
            // and "CC BY-SA 3.0 de" once).
            let short = crate::license::parse_cc_license(value)
                .filter(|s| !s.eq_ignore_ascii_case(value.trim()));
            if let Some(short) = short {
                view! {
                    <div class="metadata-value-block">{short}</div>
                    <div class="metadata-value-subtle" title=value.to_string()>{value.to_string()}</div>
                }.into_any()
            } else {
                raw()
            }
        }
        // Markdown is turned into elements, never inserted as HTML, so raw
        // HTML in the text shows as text and only http(s) links are links.
        FieldKind::Markdown => {
            let blocks = crate::markdown::parse(value);
            // Text with nothing to show once parsed (only a link reference
            // definition, say) keeps its raw form rather than a blank row.
            if blocks.is_empty() {
                return raw();
            }
            view! {
                <div class="metadata-value-block metadata-markdown">
                    {crate::markdown::markdown_view(&blocks)}
                </div>
            }
            .into_any()
        }
        FieldKind::None => {
            // Try JSON expansion (e.g. Wildlife Acoustics "Audio settings")
            if value.trim_start().starts_with('[') || value.trim_start().starts_with('{') {
                if let Some(j) = extract_json(value) {
                    return view! {
                        <div class="metadata-value-block metadata-value-json">
                            {json_block(&j)}
                        </div>
                    }
                    .into_any();
                }
            }
            let _ = label;
            raw()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{open_link, FieldKind};

    #[test]
    fn license_rows_link_to_the_licence() {
        let gnu = "http://www.gnu.org/copyleft/fdl.html";
        for (value, license_url, href) in [
            // Xeno-canto sends addresses without "https:".
            (
                "//creativecommons.org/licenses/by-nc-sa/4.0/",
                None,
                Some("https://creativecommons.org/licenses/by-nc-sa/4.0/"),
            ),
            // Short CC names from the search server and Commons.
            (
                "CC BY-SA 4.0",
                None,
                Some("https://creativecommons.org/licenses/by-sa/4.0/"),
            ),
            // Commons' License URL field.
            ("GFDL", Some(gnu), Some(gnu)),
            ("Fair use", None, None),
        ] {
            assert_eq!(
                open_link(FieldKind::License, value, license_url).as_deref(),
                href,
                "{value}"
            );
        }
        // Other rows open only a value that is a web address.
        assert_eq!(
            open_link(FieldKind::None, "https://xeno-canto.org/1064993", None).as_deref(),
            Some("https://xeno-canto.org/1064993")
        );
        assert_eq!(
            open_link(
                FieldKind::None,
                "//creativecommons.org/licenses/by/4.0/",
                None
            ),
            None
        );
        assert_eq!(open_link(FieldKind::None, "CC BY-SA 4.0", Some(gnu)), None);
    }
}
