//! A small map of where a recording was made, for the Info panel: the app's
//! own country outlines ([`super::countries`]) round the position, with no
//! tile server and no network request.
//!
//! The view is the land the position is on (the ring of the country's outline
//! that contains it, so France's map is mainland France, not France with
//! French Guiana), padded, with a smallest and largest size. Longitude is
//! scaled by cos(latitude) at the position, so a country far north is not
//! drawn too wide. Rings that cross the view on the far side of the 180°
//! meridian are drawn shifted by 360°.
//!
//! Paths are in a [`WIDTH`] by [`HEIGHT`] box. Points outside the view (with a
//! margin) are moved onto the margin's edge, which keeps the land filled in
//! the view while dropping most of a big country's points, and points closer
//! than [`MIN_STEP`] to the last one kept are dropped.

use std::cell::RefCell;
use std::rc::Rc;

use super::countries::{self, ring_contains, ring_distance2};

/// Size of the map's box (SVG viewBox units). 3:2 suits the narrow Info
/// panel without making a tall country's map too tall.
pub const WIDTH: f32 = 300.0;
pub const HEIGHT: f32 = 200.0;

/// Smallest view, in degrees of latitude from top to bottom: about 330 km,
/// so a small country or island shows its neighbours and coast.
const MIN_SPAN: f32 = 3.0;
/// Largest view, in degrees of latitude: Australia's mainland fits.
const MAX_SPAN: f32 = 40.0;
/// View for a position at sea, or on land that the outlines miss: wide
/// enough that the nearest coast usually shows.
const SEA_SPAN: f32 = 30.0;
/// Space round the land in the view, as a share of its size on each side.
const PAD: f32 = 0.15;
/// The marker is kept at least this share of the view from its edges.
const MARKER_MARGIN: f32 = 0.1;
/// Points closer than this to the last point kept are dropped (box units;
/// the map is drawn about 180 to 300 px wide, so this is under a pixel).
const MIN_STEP: f32 = 1.0;
/// How far outside the view points are kept before being moved onto the
/// edge, as a share of the view.
const EDGE: f32 = 0.25;

/// The map for one position.
#[derive(Clone, Debug, PartialEq)]
pub struct LocatorMap {
    /// SVG path data for the country the position is in (empty when none).
    pub home: String,
    /// SVG path data for all other land in view. Both paths are even-odd:
    /// holes are rings of their own.
    pub land: String,
    /// The position, in box units.
    pub marker: (f32, f32),
    /// The country the position is in, for showing to the user.
    pub country: Option<&'static str>,
}

/// The view: projected x is longitude times `k`.
struct View {
    k: f32,
    x0: f32,
    y_top: f32,
    span_x: f32,
    span_y: f32,
}

impl View {
    fn to_box(&self, lon: f32, lat: f32) -> (f32, f32) {
        (
            (lon * self.k - self.x0) / self.span_x * WIDTH,
            (self.y_top - lat) / self.span_y * HEIGHT,
        )
    }

    /// The longitude and latitude at the middle of the view.
    fn centre(&self) -> (f32, f32) {
        (
            (self.x0 + self.span_x / 2.0) / self.k,
            self.y_top - self.span_y / 2.0,
        )
    }

    /// Whether a lon/lat box, shifted by `shift` degrees of longitude, comes
    /// within the kept margin of the view.
    fn meets(&self, b: [f32; 4], shift: f32) -> bool {
        let (x_min, y_min) = self.to_box(b[0] + shift, b[3]);
        let (x_max, y_max) = self.to_box(b[2] + shift, b[1]);
        let (ex, ey) = (EDGE * WIDTH, EDGE * HEIGHT);
        x_max >= -ex && x_min <= WIDTH + ex && y_max >= -ey && y_min <= HEIGHT + ey
    }
}

fn ring_bbox(ring: &[f32]) -> [f32; 4] {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in ring.chunks_exact(2) {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

/// The ring of country `i` that the position is on: the smallest ring that
/// contains it, or else the nearest ring.
fn home_ring(i: usize, lon: f32, lat: f32) -> Option<&'static [f32]> {
    let rings = countries::outline_at(i).rings;
    let area = |r: &[f32]| {
        let b = ring_bbox(r);
        (b[2] - b[0]) * (b[3] - b[1])
    };
    rings
        .iter()
        .filter(|r| ring_contains(r, lon, lat))
        .min_by(|a, b| area(a).total_cmp(&area(b)))
        .or_else(|| {
            rings
                .iter()
                .min_by(|a, b| ring_distance2(a, lon, lat).total_cmp(&ring_distance2(b, lon, lat)))
        })
        .map(Vec::as_slice)
}

/// The view for a position, given the lon/lat box of the land it is on.
fn view_for(lon: f32, lat: f32, land: Option<[f32; 4]>) -> View {
    let k = lat.to_radians().cos().max(0.2);
    let (mx, my) = (lon * k, lat);
    // Centre and size of the land in projected units, or a fixed view.
    let (cx, cy, wx, wy) = match land {
        Some(b) => {
            let (x0, x1) = (b[0] * k, b[2] * k);
            let (wx, wy) = (x1 - x0, b[3] - b[1]);
            (
                (x0 + x1) / 2.0,
                (b[1] + b[3]) / 2.0,
                wx * (1.0 + 2.0 * PAD),
                wy * (1.0 + 2.0 * PAD),
            )
        }
        None => (mx, my, SEA_SPAN, SEA_SPAN),
    };
    let aspect = WIDTH / HEIGHT;
    let span_y = wy.max(wx / aspect).clamp(MIN_SPAN, MAX_SPAN);
    let span_x = span_y * aspect;
    // Keep the marker in view, away from the edges, when the land is larger
    // than the largest view or the position is off its outline.
    let keep = |c: f32, m: f32, span: f32| {
        let reach = span * (0.5 - MARKER_MARGIN);
        c.clamp(m - reach, m + reach)
    };
    let (cx, cy) = (keep(cx, mx, span_x), keep(cy, my, span_y));
    View {
        k,
        x0: cx - span_x / 2.0,
        y_top: cy + span_y / 2.0,
        span_x,
        span_y,
    }
}

/// Appends one ring, shifted by `shift` degrees of longitude, to `d`.
fn push_ring(d: &mut String, view: &View, ring: &[f32], shift: f32) {
    let (lo_x, hi_x) = (-EDGE * WIDTH, (1.0 + EDGE) * WIDTH);
    let (lo_y, hi_y) = (-EDGE * HEIGHT, (1.0 + EDGE) * HEIGHT);
    let mut pts: Vec<(f32, f32)> = Vec::new();
    // The edges of the margin a point lies on, one bit each (a corner is on
    // two).
    let edges = |p: (f32, f32)| {
        (p.0 == lo_x) as u8
            | ((p.0 == hi_x) as u8) << 1
            | ((p.1 == lo_y) as u8) << 2
            | ((p.1 == hi_y) as u8) << 3
    };
    for p in ring.chunks_exact(2) {
        let (x, y) = view.to_box(p[0] + shift, p[1]);
        let q = (x.clamp(lo_x, hi_x), y.clamp(lo_y, hi_y));
        if let Some(&last) = pts.last() {
            if (q.0 - last.0).hypot(q.1 - last.1) < MIN_STEP {
                continue;
            }
            // A run of points along one edge needs only its two ends. All
            // three must share the edge, or a corner would be cut off.
            if pts.len() >= 2 {
                let before = pts[pts.len() - 2];
                if edges(before) & edges(last) & edges(q) != 0 {
                    *pts.last_mut().unwrap() = q;
                    continue;
                }
            }
        }
        pts.push(q);
    }
    if pts.len() < 3 {
        return;
    }
    // A ring with every point beyond the margin is either away from the view
    // (dropped) or round all of it, as South Africa's outline is round a map
    // of Lesotho: then its points, moved onto the margin's edge, fill the view.
    let outside = pts
        .iter()
        .all(|p| p.0 <= lo_x || p.0 >= hi_x || p.1 <= lo_y || p.1 >= hi_y);
    if outside {
        let (lon, lat) = view.centre();
        if !ring_contains(ring, lon - shift, lat) {
            return;
        }
    }
    for (i, (x, y)) in pts.iter().enumerate() {
        d.push(if i == 0 { 'M' } else { 'L' });
        d.push_str(&format!("{x:.1} {y:.1}"));
    }
    d.push('Z');
}

/// The map for a position in decimal degrees.
pub fn locator_map(lat: f64, lon: f64) -> LocatorMap {
    let (lat, lon) = (lat as f32, lon as f32);
    let home = countries::country_index_at(lat, lon);
    let land = home.and_then(|i| home_ring(i, lon, lat)).map(ring_bbox);
    let view = view_for(lon, lat, land);
    let mut home_d = String::new();
    let mut land_d = String::new();
    for i in 0..countries::outline_count() {
        let c = countries::outline_at(i);
        for shift in [0.0, -360.0, 360.0] {
            if !view.meets(c.bbox, shift) {
                continue;
            }
            let d = if Some(i) == home {
                &mut home_d
            } else {
                &mut land_d
            };
            for ring in c.rings {
                if view.meets(ring_bbox(ring), shift) {
                    push_ring(d, &view, ring, shift);
                }
            }
        }
    }
    LocatorMap {
        home: home_d,
        land: land_d,
        marker: view.to_box(lon, lat),
        country: home.map(|i| super::country_code::outline_name(countries::outline_at(i).names)),
    }
}

thread_local! {
    /// The last few maps drawn: the Info panel is drawn again on every change
    /// to the file list.
    static CACHE: RefCell<Vec<((u64, u64), Rc<LocatorMap>)>> = const { RefCell::new(Vec::new()) };
}

/// [`locator_map`], kept for the last few positions asked for.
pub fn locator_map_cached(lat: f64, lon: f64) -> Rc<LocatorMap> {
    let key = (lat.to_bits(), lon.to_bits());
    CACHE.with(|c| {
        if let Some((_, m)) = c.borrow().iter().find(|(k, _)| *k == key) {
            return m.clone();
        }
        let m = Rc::new(locator_map(lat, lon));
        let mut c = c.borrow_mut();
        if c.len() >= 4 {
            c.remove(0);
        }
        c.push((key, m.clone()));
        m
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The marker is inside the box, away from the edges.
    fn marker_inside(m: &LocatorMap) {
        let (x, y) = m.marker;
        let (mx, my) = (MARKER_MARGIN * WIDTH * 0.99, MARKER_MARGIN * HEIGHT * 0.99);
        assert!(
            x >= mx && x <= WIDTH - mx && y >= my && y <= HEIGHT - my,
            "marker {x} {y}"
        );
    }

    /// The degrees of latitude the view spans, from the path's size: points
    /// per box unit are known from WIDTH and HEIGHT only through the view, so
    /// this goes through `view_for` with the same land.
    fn span_of(lat: f32, lon: f32) -> f32 {
        let home = countries::country_index_at(lat, lon);
        let land = home.and_then(|i| home_ring(i, lon, lat)).map(ring_bbox);
        view_for(lon, lat, land).span_y
    }

    #[test]
    fn estonia() {
        // The Anabat Scout recording's last known position.
        let m = locator_map(59.007432, 27.243728);
        assert_eq!(m.country, Some("Estonia"));
        marker_inside(&m);
        assert!(!m.home.is_empty() && !m.land.is_empty());
        // Mainland Estonia is about 2.2 degrees from south to north; with
        // its islands, padding and the 3:2 box the view is a few degrees.
        let span = span_of(59.007432, 27.243728);
        assert!((3.0..8.0).contains(&span), "{span}");
        // Russia's outline crosses Asia; only the part near the view is kept.
        assert!(m.land.len() < 60_000, "{}", m.land.len());
    }

    #[test]
    fn france_is_mainland_france() {
        let m = locator_map(48.85, 2.35);
        assert_eq!(m.country, Some("France"));
        marker_inside(&m);
        let span = span_of(48.85, 2.35);
        // Not the box round French Guiana and Réunion as well.
        assert!(span < 15.0, "{span}");
    }

    #[test]
    fn large_countries_are_limited_to_the_largest_view() {
        for (lat, lon) in [(64.0, 100.0), (61.2, -149.9), (-25.0, 134.0)] {
            let m = locator_map(lat, lon);
            marker_inside(&m);
            assert!(span_of(lat as f32, lon as f32) <= MAX_SPAN);
        }
    }

    #[test]
    fn small_islands_and_the_sea() {
        // Malta: the smallest view.
        let m = locator_map(35.90, 14.51);
        assert_eq!(m.country, Some("Malta"));
        assert_eq!(span_of(35.90, 14.51), MIN_SPAN);
        marker_inside(&m);
        // Mid-Atlantic: a fixed view with no country, wide enough to show
        // Brazil's coast.
        let m = locator_map(0.0, -30.0);
        assert_eq!(m.country, None);
        assert!(m.home.is_empty() && !m.land.is_empty());
        marker_inside(&m);
    }

    #[test]
    fn land_across_the_180_degree_meridian_is_drawn() {
        // Fiji's Taveuni, at 179.9 E; Vanua Levu's eastern end and the Lau
        // islands are past 180.
        let m = locator_map(-16.85, 179.95);
        assert_eq!(m.country, Some("Fiji"));
        marker_inside(&m);
        let xs: Vec<f32> = m
            .home
            .split(|c| c == 'M' || c == 'L' || c == 'Z')
            .filter_map(|p| p.split(' ').next()?.parse().ok())
            .collect();
        assert!(
            xs.iter().any(|&x| x > m.marker.0 + 1.0),
            "nothing east of 180"
        );
    }

    #[test]
    fn land_round_the_whole_view_is_drawn() {
        // Lesotho is inside South Africa: the map of Lesotho is all land,
        // so South Africa's path is drawn though none of its points is near.
        let m = locator_map(-29.3, 27.5);
        assert_eq!(m.country, Some("Lesotho"));
        // Moved onto the corners of the margin round the view.
        assert!(!m.land.is_empty());
    }

    #[test]
    fn a_ring_round_the_whole_view_fills_it() {
        let view = view_for(0.0, 0.0, None);
        // A square 100 degrees across: no point is near the view.
        let square = [-50.0, -50.0, 50.0, -50.0, 50.0, 50.0, -50.0, 50.0];
        let mut d = String::new();
        push_ring(&mut d, &view, &square, 0.0);
        assert_eq!(d, "M-75.0 250.0L375.0 250.0L375.0 -50.0L-75.0 -50.0Z");
        // The same square away from the view is left out.
        let away = [60.0, 0.0, 70.0, 0.0, 70.0, 10.0, 60.0, 10.0];
        let mut d = String::new();
        push_ring(&mut d, &view, &away, 0.0);
        assert_eq!(d, "");
    }

    #[test]
    fn same_position_reuses_the_map() {
        let a = locator_map_cached(59.0, 27.2);
        let b = locator_map_cached(59.0, 27.2);
        assert!(Rc::ptr_eq(&a, &b));
    }
}
