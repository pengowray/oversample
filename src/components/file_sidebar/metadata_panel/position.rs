//! A position's coordinates, map and links, and the position in GUANO's
//! `Loc|Lat` and `Loc|Lon` rows.

use leptos::prelude::*;
use oversample_core::position::parse_lat_lon;

/// The position in GUANO's `Loc|Lat` and `Loc|Lon` rows, and the key of
/// whichever of the two comes last in the file, for a Position row with the
/// map after it.
pub(super) fn lat_lon_rows(
    fields: &[(String, String)],
    labelled: bool,
) -> (Option<(f64, f64)>, Option<String>) {
    let at = |key: &str| {
        fields
            .iter()
            .position(|(k, _)| k.trim().eq_ignore_ascii_case(key))
    };
    let (Some(i), Some(j), true) = (at("Loc|Lat"), at("Loc|Lon"), labelled) else {
        return (None, None);
    };
    let p = parse_lat_lon(&format!("{} {}", fields[i].1.trim(), fields[j].1.trim()));
    (p, p.map(|_| fields[i.max(j)].0.clone()))
}

/// A position's coordinates, the country they are in, a map of the country
/// round them with a marker, and links to open the place in OpenStreetMap or
/// Google Maps. The map is drawn from the app's own country outlines
/// (`recording_place::map`), so showing it sends nothing over the network.
/// The links send the position only when one is clicked.
pub(super) fn gps_block(lat: f64, lon: f64, note: Option<&'static str>) -> impl IntoView {
    use crate::recording_place::map::{locator_map_cached, HEIGHT, WIDTH};
    let osm = format!("https://www.openstreetmap.org/?mlat={lat}&mlon={lon}#map=10/{lat}/{lon}");
    let gmaps = format!("https://www.google.com/maps?q={lat},{lon}");
    let coord_text = format!("{lat:.5}, {lon:.5}");
    let map = locator_map_cached(lat, lon);
    let country = map.country;
    let hover = match country {
        Some(c) => format!("{coord_text} ({c})"),
        None => coord_text.clone(),
    };
    let label = match country {
        Some(c) => format!("Map of {c} with the position marked"),
        None => "Map with the position marked".to_string(),
    };
    let (mx, my) = map.marker;
    view! {
        <div class="metadata-value-block">{coord_text}</div>
        {country.map(|c| view! { <div class="metadata-value-relative">{c}</div> })}
        {note.map(|n| view! { <div class="metadata-value-relative">{n}</div> })}
        <div class="metadata-map" data-testid="info-map" title=hover role="img" aria-label=label>
            <svg viewBox=format!("0 0 {WIDTH} {HEIGHT}") preserveAspectRatio="xMidYMid meet">
                <path class="metadata-map-land" fill-rule="evenodd" d=map.land.clone() />
                <path class="metadata-map-home" fill-rule="evenodd" d=map.home.clone() />
                // A ring, so a small island under it still shows.
                <circle class="metadata-map-marker-edge" cx=format!("{mx:.1}") cy=format!("{my:.1}") r="6" />
                <circle class="metadata-map-marker" cx=format!("{mx:.1}") cy=format!("{my:.1}") r="6"
                    data-lat=lat.to_string() data-lon=lon.to_string() />
            </svg>
        </div>
        <div class="metadata-map-links">
            <a href=osm target="_blank" rel="noopener noreferrer">"OpenStreetMap"</a>
            <span class="metadata-map-link-sep">"\u{00B7}"</span>
            <a href=gmaps target="_blank" rel="noopener noreferrer">"Google Maps"</a>
        </div>
    }
}
