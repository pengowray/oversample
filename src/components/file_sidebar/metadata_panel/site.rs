//! The section for the metadata of the site the file came from (Xeno-canto,
//! Wikimedia Commons, ...).

use super::rows::{open_link, spacious_row_as};
use super::values::{classify, FieldKind};
use crate::components::device_drawing::DeviceDrawings;
use crate::state::MetadataView;
use leptos::prelude::*;

/// The fields the site gives for the recording, under the site's name. A
/// device's or microphone's drawing goes after the row that names it.
pub(super) fn site_section(
    f: &crate::state::LoadedFile,
    view_mode: MetadataView,
    drawings: &mut DeviceDrawings,
) -> impl IntoView {
    let site = f.site_metadata.as_ref().map(|m| m.site.clone());
    let is_xc = f.site_metadata.as_ref().is_some_and(|m| m.is_xeno_canto());
    let (xc_fields, source_label) = f.site_metadata.as_ref()
        .map(|m| (m.fields.clone(), m.site.name().to_string()))
        .unwrap_or_default();
    let has_xc = !xc_fields.is_empty();
    let license_url = super::super::file_badges::get_xc_field(&xc_fields, "License URL");
    let mut items: Vec<AnyView> = Vec::with_capacity(xc_fields.len() + 1);
    for (key, value) in xc_fields {
        let label = site.as_ref()
            .map_or(key.as_str(), |s| s.field_label(&key))
            .to_string();
        // Xeno-canto recordists write their remarks in Markdown.
        let kind = if is_xc && key == "Remarks" {
            FieldKind::Markdown
        } else {
            classify(&label)
        };
        let open = open_link(kind, &value, license_url.as_deref());
        let drawing = matches!(key.as_str(), "Device" | "dvc" | "Microphone" | "mic")
            .then(|| drawings.under(&value))
            .flatten();
        items.push(spacious_row_as(label, value, None, view_mode, kind, open).into_any());
        items.extend(drawing);
    }
    has_xc.then(|| view! {
        <div class="setting-group">
            <div class="setting-group-title setting-group-title-major">{source_label}</div>
            {items}
        </div>
    })
}
