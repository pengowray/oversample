//! The section for the metadata of the site the file came from (Xeno-canto,
//! Wikimedia Commons, ...).

use super::rows::{open_link, spacious_row_as, spacious_row_showing};
use super::values::{classify, FieldKind};
use crate::components::device_drawing::DevicePictures;
use crate::components::synth_options::{open_page, SynthPage};
use crate::state::{AppState, MetadataView};
use crate::synth_file::{NOT_A_RECORDING, SYNTHETIC, TYPE_LABEL};
use leptos::prelude::*;

/// The fields the site gives for the recording, under the site's name. A picture of
/// the device or microphone goes beside the row that names it. The name of a
/// microphone that is part of the recorder opens the pictures instead.
pub(super) fn site_section(
    state: AppState,
    f: &crate::state::LoadedFile,
    view_mode: MetadataView,
    pictures: &mut DevicePictures,
) -> impl IntoView {
    let site = f.site_metadata.as_ref().map(|m| m.site.clone());
    let is_xc = f.site_metadata.as_ref().is_some_and(|m| m.is_xeno_canto());
    let (xc_fields, source_label) = f
        .site_metadata
        .as_ref()
        .map(|m| (m.fields.clone(), m.site.name().to_string()))
        .unwrap_or_default();
    let has_xc = !xc_fields.is_empty();
    let license_url = super::super::file_badges::get_xc_field(&xc_fields, "License URL");
    let mut items: Vec<AnyView> = Vec::with_capacity(xc_fields.len());
    for (key, value) in xc_fields {
        let label = site
            .as_ref()
            .map_or(key.as_str(), |s| s.field_label(&key))
            .to_string();
        // Xeno-canto recordists write their remarks in Markdown.
        let kind = if is_xc && key == "Remarks" {
            FieldKind::Markdown
        } else {
            classify(&label)
        };
        let open = open_link(kind, &value, license_url.as_deref());
        let device =
            matches!(key.as_str(), "Device" | "dvc" | "Microphone" | "mic").then(|| value.clone());
        let own_mic = matches!(key.as_str(), "Microphone" | "mic")
            .then(|| pictures.own_mic(&value))
            .flatten();
        if view_mode == MetadataView::Formatted
            && key == TYPE_LABEL
            && site.as_ref().is_some_and(|s| s.is_synth())
        {
            let body = view! {
                <div class="metadata-value-block">
                    {SYNTHETIC} " " <span class="metadata-aside">{NOT_A_RECORDING}</span>
                </div>
            };
            items.push(spacious_row_showing(body.into_any(), label, value, None, open).into_any());
            continue;
        }
        items.push(match own_mic {
            Some(name) => spacious_row_showing(name, label, value, None, open).into_any(),
            None => {
                let row = spacious_row_as(label, value, None, view_mode, kind, open);
                pictures.beside(device.as_deref(), row)
            }
        });
    }
    let synth_page = SynthPage::of_file(f.audio.metadata.guano.as_ref());
    has_xc.then(|| {
        view! {
            <div class="setting-group">
                <div class="setting-group-title setting-group-title-major">{source_label}</div>
                {items}
                {synth_page.map(|page| open_in_synth(state, page))}
            </div>
        }
    })
}

/// Opens the synthesizer that made the file, with the settings that the file was made from.
fn open_in_synth(state: AppState, page: SynthPage) -> impl IntoView {
    let label = format!("Open in {}", page.site.name());
    view! {
        <button
            class="hash-calc-btn synth-open-btn"
            title="Shows the settings of this sound, to change them and make a new sound"
            on:click=move |_| open_page(state, page.clone())
        >
            {label}
        </button>
    }
}
