//! The section for a recorder's own metadata block: a D500X header or a
//! Wildlife Acoustics `wamd` chunk.

use super::rows::{spacious_row, spacious_row_as};
use super::values::FieldKind;
use crate::components::device_drawing::DeviceDrawings;
use crate::state::MetadataView;
use leptos::prelude::*;

/// A recorder's own metadata block (a D500X header, a Wildlife Acoustics `wamd`
/// chunk) as a section titled "<recorder> metadata". Kaleidoscope copies most `wamd`
/// fields into the file's GUANO block, so rows with the same value as `guano` are
/// folded into one closed "Same values as Guano metadata (N fields)" row, which keeps
/// each value on screen once and still lets the user check the chunk's full contents.
/// The recorder's drawing goes after the Model row, or under the heading when
/// there is no such row.
pub(super) fn recorder_section(
    block: Option<crate::types::RecorderBlock>,
    guano: &[(String, String)],
    view_mode: MetadataView,
    drawings: &mut DeviceDrawings,
) -> impl IntoView {
    let Some(block) = block else {
        return view! { <span></span> }.into_any();
    };
    let (same, differ): (Vec<_>, Vec<_>) = block
        .fields
        .into_iter()
        .partition(|(k, v)| crate::audio::wamd::same_in_guano(k, v, guano));
    // A D500X writes its position as two rows of degrees, minutes and seconds.
    // The map goes in a Position row straight after them.
    let position = oversample_core::audio::wav::d500x_position(&differ);
    let position_after = differ
        .iter()
        .rposition(|(k, _)| k.eq_ignore_ascii_case("LAT") || k.eq_ignore_ascii_case("LON"));
    let mut items: Vec<_> = Vec::with_capacity(differ.len() + 2);
    if !differ.iter().any(|(k, _)| k == "Model") {
        items.extend(drawings.under(block.recorder));
    }
    for (i, (k, v)) in differ.into_iter().enumerate() {
        let drawing = (k == "Model")
            .then(|| drawings.under(&v))
            .flatten();
        items.push(spacious_row(k, v, None, view_mode).into_any());
        items.extend(drawing);
        if let (Some((lat, lon)), true) = (position, position_after == Some(i)) {
            // The owner types the position into a D500X (it has no GPS), so
            // the row says so under the coordinates.
            items.push(
                spacious_row_as(
                    "Position".into(),
                    format!("{lat:.5}, {lon:.5}"),
                    Some("From the LAT and LON rows".into()),
                    view_mode,
                    FieldKind::TypedPosition,
                    None,
                )
                .into_any(),
            );
        }
    }
    let folded = (!same.is_empty()).then(|| {
        let n = same.len();
        let label = format!(
            "Same values as Guano metadata ({n} field{})",
            if n == 1 { "" } else { "s" }
        );
        let rows: Vec<_> = same
            .into_iter()
            .map(|(k, v)| spacious_row(k, v, None, view_mode).into_any())
            .collect();
        view! {
            <details class="metadata-same">
                <summary>{label}</summary>
                {rows}
            </details>
        }
    });
    view! {
        <div class="setting-group">
            <div class="setting-group-title setting-group-title-major">
                {format!("{} metadata", block.recorder)}
            </div>
            {items}
            {folded}
        </div>
    }
    .into_any()
}
