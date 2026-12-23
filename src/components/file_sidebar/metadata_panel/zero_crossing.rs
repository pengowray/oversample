//! The Header metadata section: the text fields of an Anabat zero-crossing
//! file.

use super::rows::spacious_row;
use crate::state::MetadataView;
use leptos::prelude::*;

pub(super) fn zc_header_section(
    f: &crate::state::LoadedFile,
    view_mode: MetadataView,
) -> impl IntoView {
    let Some(zc) = f.audio.metadata.zc_data.as_ref() else {
        return view! { <span></span> }.into_any();
    };
    let md = &zc.metadata;

    let mut rows: Vec<(String, String)> = Vec::new();
    if !md.location.is_empty() {
        rows.push(("Location".into(), md.location.clone()));
    }
    if !md.species.is_empty() {
        rows.push(("Species".into(), md.species.clone()));
    }
    if !md.tape.is_empty() {
        rows.push(("Tape".into(), md.tape.clone()));
    }
    if !md.date.is_empty() {
        rows.push(("Date".into(), md.date.clone()));
    }
    if !md.spec.is_empty() {
        rows.push(("Spec".into(), md.spec.clone()));
    }
    if !md.note1.is_empty() {
        rows.push(("Note 1".into(), md.note1.clone()));
    }
    if !md.note2.is_empty() {
        rows.push(("Note 2".into(), md.note2.clone()));
    }
    if !md.id_code.is_empty() {
        rows.push(("ID".into(), md.id_code.clone()));
    }
    if !md.gps.is_empty() {
        rows.push(("GPS".into(), md.gps.clone()));
        if let Some((lat, lon)) = oversample_core::audio::zc::gps_position(&md.gps) {
            rows.push(("Position".into(), format!("{lat:.5}, {lon:.5}")));
        }
    }
    if let Some(ts) = md.timestamp {
        rows.push((
            "Recorded".into(),
            format!(
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:06}",
                ts.year, ts.month, ts.day, ts.hour, ts.minute, ts.second, ts.microseconds_total
            ),
        ));
    }

    if rows.is_empty() {
        return view! { <span></span> }.into_any();
    }

    let items: Vec<_> = rows
        .into_iter()
        .map(|(k, v)| spacious_row(k, v, None, view_mode).into_any())
        .collect();

    view! {
        <div class="setting-group">
            <div class="setting-group-title setting-group-title-major"
                 title="Fixed-header text fields embedded in the Anabat .zc binary.">
                "Header metadata"
            </div>
            {items}
        </div>
    }
    .into_any()
}
