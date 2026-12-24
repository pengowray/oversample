//! The section for the file's GUANO metadata, or for the text tags of a file
//! that is not a WAV. Also what the panel offers to write to the GUANO block.

use super::position::lat_lon_rows;
use super::rows::{inline_row_wrapping, json_row, spacious_row, spacious_row_as};
use super::values::FieldKind;
use crate::components::device_drawing::DevicePictures;
use crate::state::store_fields::*;
use crate::state::{AppState, MetadataView};
use crate::types::AudioFormat;
use leptos::prelude::*;
use oversample_core::position::is_guano_position_key;

/// What the Info panel offers for file `f`'s GUANO
/// ([`crate::guano_write::action_for`]). Reads the file's saved changes, so
/// the panel is drawn again when one is added or taken back.
pub(super) fn guano_action(
    state: AppState,
    f: &crate::state::LoadedFile,
) -> Option<crate::guano_write::GuanoAction> {
    crate::guano_write::action_for(&crate::guano_write::GuanoFacts::of(
        // The desktop app only: Android reaches recordings through the
        // media store.
        state.is_tauri && !state.is_mobile_platform,
        f,
        state.annotations.store().with(|store| {
            store
                .get(f.id)
                .and_then(|set| set.file_edits.last().cloned())
        }),
    ))
}

/// The key of the GUANO row the recorder's picture goes beside: Make or Model,
/// whichever comes later in the block and is not empty.
fn guano_device_row(guano: &[(String, String)]) -> Option<String> {
    guano
        .iter()
        .rfind(|(k, v)| {
            (k.eq_ignore_ascii_case("Make") || k.eq_ignore_ascii_case("Model"))
                && !v.trim().is_empty()
        })
        .map(|(k, _)| k.clone())
}

/// The rows of `guano_fields`, under the headings that `guano_labels` gives
/// them. The recorder's and microphone's pictures go beside the rows that name
/// them, and the Position row with the map after the rows it belongs to.
pub(super) fn guano_section(
    guano_fields: &[(String, String)],
    format: AudioFormat,
    view_mode: MetadataView,
    pictures: &mut DevicePictures,
) -> impl IntoView {
    let has_guano = !guano_fields.is_empty();
    if has_guano {
        // A recording made in the app (format Rec) is a
        // WAV with Oversample's own GUANO block.
        let is_guano_source = matches!(
            format,
            AudioFormat::Wav | AudioFormat::W4v | AudioFormat::Rec
        );
        let default_section: &str = if is_guano_source {
            "Guano metadata"
        } else {
            "Audio file metadata"
        };
        let mut items: Vec<leptos::tachys::view::any_view::AnyView> = Vec::new();
        let (lat_lon, lat_lon_after) = lat_lon_rows(guano_fields, is_guano_source);
        let sections = super::super::guano_labels::guano_sections(guano_fields, is_guano_source);
        // The recorder's name is in two rows, Make and
        // Model. Its picture goes beside the later one.
        let device = oversample_core::device_hint::extract_device_claim(None, Some(guano_fields));
        let device_row = guano_device_row(guano_fields);
        for (i, section) in sections.into_iter().enumerate() {
            let heading_class = if i == 0 {
                "setting-group-title setting-group-title-major"
            } else {
                "setting-group-title setting-group-title-sub"
            };
            let badge = section.vendor.is_some().then(|| {
                view! { <span class="metadata-source-badge">"GUANO"</span> }
            });
            let heading = section.vendor.unwrap_or_else(|| default_section.to_string());
            items.push(view! {
                <div class=heading_class>{heading}{badge}</div>
            }.into_any());
            for r in section.rows {
                let after_lat_lon = lat_lon_after.as_deref() == Some(r.key.as_str());
                let named = if device_row.as_deref() == Some(r.key.as_str()) {
                    device.clone()
                } else {
                    matches!(r.key.as_str(), "Oversample|Mic|Name" | "Oversample|Mic|Audio Device")
                        .then(|| r.value.clone())
                };
                let row = if r.key == crate::synth_file::SETTINGS {
                    json_row(r.label, r.value, r.key, view_mode).into_any()
                } else if r.inline {
                    inline_row_wrapping(r.label, r.value, Some(r.key)).into_any()
                } else if is_guano_position_key(&r.key) {
                    // Matched by key, so a vendor's label
                    // ("Last Known Loc Position") gets the map too.
                    spacious_row_as(r.label, r.value, Some(r.key), view_mode, FieldKind::GpsPosition, None).into_any()
                } else {
                    spacious_row(r.label, r.value, Some(r.key), view_mode).into_any()
                };
                items.push(pictures.beside(named.as_deref(), row));
                // Loc|Lat and Loc|Lon are two rows; the
                // map goes in a Position row after them.
                if let (true, Some((lat, lon))) = (after_lat_lon, lat_lon) {
                    items.push(spacious_row_as(
                        "Position".into(),
                        format!("{lat:.5}, {lon:.5}"),
                        Some("From the Latitude and Longitude rows".into()),
                        view_mode,
                        FieldKind::GpsPosition,
                        None,
                    ).into_any());
                }
            }
        }
        view! {
            <div class="setting-group">
                {items}
            </div>
        }.into_any()
    } else {
        view! { <span></span> }.into_any()
    }
}
