//! Where the picture-in-picture boxes are and how large.

use super::PipBox;
use crate::settings::{self, keys};
use serde::{Deserialize, Serialize};

/// Gap between a box and the edges of the area the boxes move in, CSS px.
pub const EDGE: f64 = 8.0;
pub const MIN_W: f64 = 200.0;
pub const MIN_H: f64 = 130.0;

/// Height of the strip that has the boxes on phones, CSS px. The same number
/// is in style.css (`.pip-layer.strip`).
pub const STRIP_H: f64 = 132.0;
/// Least height left for the main view above the strip, its time axis (40 px)
/// included.
const VIEW_ABOVE_STRIP: f64 = 120.0;

/// Whether the boxes are in a strip under the time axis: on an upright phone,
/// where they would cover most of the spectrogram. `view_h` is the height of
/// the main view with the strip.
pub fn strip_fits(upright_phone: bool, view_h: f64) -> bool {
    upright_phone && view_h >= STRIP_H + VIEW_ABOVE_STRIP
}

/// One box's place. `x` and `y` are shares of the free room: 0 is at the left
/// or top edge and 1 at the right or bottom edge, so a box in a corner stays
/// in it when the window changes size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    /// Width and height in CSS px, or `None` until the user resizes the box:
    /// the size then follows the view's ([`default_size`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(f64, f64)>,
    /// The user has moved or resized the box.
    #[serde(default)]
    pub by_user: bool,
}

/// A box in px, from the top left of the area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub w: f64,
    pub h: f64,
}

/// Each box's place, by [`PipBox::index`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipPlaces([Place; PipBox::ALL.len()]);

impl Default for PipPlaces {
    fn default() -> Self {
        Self::each(default_place)
    }
}

impl PipPlaces {
    /// `of` for every box.
    fn each(of: impl Fn(PipBox) -> Place) -> Self {
        let mut all = [default_place(PipBox::Pulse); PipBox::ALL.len()];
        for b in PipBox::ALL {
            all[b.index()] = of(b);
        }
        Self(all)
    }

    pub fn get(&self, b: PipBox) -> Place {
        self.0[b.index()]
    }

    /// The box's place in an area of this size: as [`Self::get`], with two
    /// exceptions until the user moves the box. In a low area the power
    /// spectrum box starts at the left of the pulse box, at the top. Under it
    /// there is too little room, and the lower half of the spectrogram stays in
    /// sight. The line drawing box is as wide as the space between the two
    /// boxes beside it; in an area under 912 px they overlap,
    /// and on a phone held sideways it covers a part of the power spectrum box:
    /// there is no free place for a fifth box. The garden is a picture with many
    /// small parts, so its box starts larger than the others.
    pub fn get_in(&self, b: PipBox, area: (f64, f64)) -> Place {
        let place = self.get(b);
        if b == PipBox::Drawing && place == default_place(b) {
            let (w, h) = default_size(area);
            let between = (area.0 - 2.0 * w - 4.0 * EDGE).clamp(MIN_W, w);
            return Place {
                size: Some((between, h)),
                ..place
            };
        }
        if b == PipBox::Garden && place == default_place(b) {
            let (w, h) = area;
            return Place {
                size: Some((
                    (w * 0.6).clamp(MIN_W, 480.0),
                    (h * 0.56).clamp(MIN_H, 300.0),
                )),
                ..place
            };
        }
        if b != PipBox::Spectrum || place != default_place(b) || !is_low(area) {
            return place;
        }
        let pulse = default_place(PipBox::Pulse).rect(area);
        let beside = place.moved(area, pulse.left - EDGE - place.rect(area).w, EDGE);
        Place {
            by_user: false,
            ..beside
        }
    }

    pub fn set(&mut self, b: PipBox, place: Place) {
        self.0[b.index()] = place;
    }

    /// The saved places, with the default for a box that has none.
    pub fn load() -> Self {
        let saved: std::collections::HashMap<String, Place> = settings::get_raw(keys::PIP_PLACES)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self::each(|b| {
            saved
                .get(b.key())
                .copied()
                .filter(|p| p.x.is_finite() && p.y.is_finite())
                .unwrap_or_else(|| default_place(b))
        })
    }

    pub fn save(&self) {
        let all: std::collections::BTreeMap<&str, Place> = PipBox::ALL
            .iter()
            .map(|&b| (b.key(), self.get(b)))
            .collect();
        if let Ok(s) = serde_json::to_string(&all) {
            settings::set_raw(keys::PIP_PLACES, &s);
        }
    }
}

/// Each box starts in a corner of its own, so opening a second one covers none
/// of the first, and the fifth between the two at the bottom. The right side
/// first: the play position is at the left or in the middle of the view.
fn default_place(b: PipBox) -> Place {
    let (x, y) = match b {
        PipBox::Pulse => (1.0, 0.0),
        PipBox::Spectrum => (1.0, 1.0),
        PipBox::Map => (0.0, 0.0),
        PipBox::Formants => (0.0, 1.0),
        PipBox::Drawing => (0.5, 1.0),
        PipBox::Garden => (0.5, 0.0),
        PipBox::Birds => (0.0, 0.5),
    };
    Place {
        x,
        y,
        size: None,
        by_user: false,
    }
}

/// Too low for one box above another.
fn is_low((_, area_h): (f64, f64)) -> bool {
    area_h < 2.0 * MIN_H + 3.0 * EDGE
}

/// A box's size until the user changes it: 340 by 220 px on a desktop, less
/// in a small view so most of the spectrogram stays in sight.
fn default_size((area_w, area_h): (f64, f64)) -> (f64, f64) {
    let widest = if is_low((area_w, area_h)) {
        MIN_W
    } else {
        340.0
    };
    (
        (area_w * 0.6).clamp(MIN_W, widest),
        (area_h * 0.46).clamp(MIN_H, 220.0),
    )
}

impl Place {
    /// The box in an area of this size.
    pub fn rect(&self, area: (f64, f64)) -> Rect {
        let (w, h) = self.size.unwrap_or_else(|| default_size(area));
        let (max_w, max_h) = (area.0 - 2.0 * EDGE, area.1 - 2.0 * EDGE);
        let w = w.max(MIN_W).min(max_w).max(0.0);
        let h = h.max(MIN_H).min(max_h).max(0.0);
        Rect {
            left: EDGE + self.x.clamp(0.0, 1.0) * (max_w - w).max(0.0),
            top: EDGE + self.y.clamp(0.0, 1.0) * (max_h - h).max(0.0),
            w,
            h,
        }
    }

    /// The place with the box's top left corner at `left`, `top`.
    pub fn moved(&self, area: (f64, f64), left: f64, top: f64) -> Self {
        let r = self.rect(area);
        let share = |at: f64, room: f64| {
            if room > 0.0 {
                ((at - EDGE) / room).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        Self {
            x: share(left, area.0 - 2.0 * EDGE - r.w),
            y: share(top, area.1 - 2.0 * EDGE - r.h),
            size: self.size,
            by_user: true,
        }
    }

    /// The place after a corner of `from` (the box at the start of the drag)
    /// has moved by `dx`, `dy`. The opposite corner stays where it was.
    pub fn resized(area: (f64, f64), from: Rect, corner: Corner, dx: f64, dy: f64) -> Self {
        let (right, bottom) = (from.left + from.w, from.top + from.h);
        let (room_w, room_h) = (
            if corner.left {
                right - EDGE
            } else {
                area.0 - EDGE - from.left
            },
            if corner.top {
                bottom - EDGE
            } else {
                area.1 - EDGE - from.top
            },
        );
        let w = from.w + if corner.left { -dx } else { dx };
        let h = from.h + if corner.top { -dy } else { dy };
        let w = w.min(room_w).max(MIN_W);
        let h = h.min(room_h).max(MIN_H);
        let place = Self {
            x: 0.0,
            y: 0.0,
            size: Some((w, h)),
            by_user: true,
        };
        place.moved(
            area,
            if corner.left { right - w } else { from.left },
            if corner.top { bottom - h } else { from.top },
        )
    }
}

/// A corner of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub left: bool,
    pub top: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: (f64, f64) = (1200.0, 600.0);

    #[test]
    fn a_box_in_a_corner_stays_in_it_when_the_view_changes_size() {
        let p = default_place(PipBox::Pulse);
        for area in [AREA, (800.0, 400.0), (330.0, 500.0)] {
            let r = p.rect(area);
            assert_eq!(r.left + r.w, area.0 - EDGE);
            assert_eq!(r.top, EDGE);
        }
    }

    #[test]
    fn in_a_low_view_the_spectrum_starts_beside_the_pulse() {
        let mut places = PipPlaces::default();
        // Phones held sideways, 800 and 667 px wide.
        for area in [(615.0, 239.0), (482.0, 183.0)] {
            let rect = |p: &PipPlaces, b| p.get_in(b, area).rect(area);
            let (pulse, spectrum) = (
                rect(&places, PipBox::Pulse),
                rect(&places, PipBox::Spectrum),
            );
            assert!((spectrum.left + spectrum.w + EDGE - pulse.left).abs() < 1e-9);
            assert_eq!((spectrum.top, pulse.top), (EDGE, EDGE));
        }
        assert_eq!(
            places.get_in(PipBox::Spectrum, AREA),
            default_place(PipBox::Spectrum)
        );
        // Dragged into its corner, it stays there in a low view too.
        let area = (615.0, 239.0);
        places.set(
            PipBox::Spectrum,
            places
                .get_in(PipBox::Spectrum, area)
                .moved(area, 900.0, 900.0),
        );
        let r = places.get_in(PipBox::Spectrum, area).rect(area);
        assert_eq!((r.left + r.w, r.top + r.h), (area.0 - EDGE, area.1 - EDGE));
    }

    #[test]
    fn the_line_drawing_box_fits_between_its_neighbours() {
        let places = PipPlaces::each(default_place);
        for w in [920.0, 1000.0, 1200.0, 2000.0] {
            let rect = |b| places.get_in(b, (w, 600.0)).rect((w, 600.0));
            let (left, own, right) = (
                rect(PipBox::Formants),
                rect(PipBox::Drawing),
                rect(PipBox::Spectrum),
            );
            assert!(own.left >= left.left + left.w + EDGE - 1e-9, "{w}");
            assert!(own.left + own.w + EDGE <= right.left + 1e-9, "{w}");
            assert!(own.w >= MIN_W);
        }
    }

    #[test]
    fn a_strip_is_for_an_upright_phone() {
        assert!(strip_fits(true, 411.0));
        assert!(!strip_fits(true, 180.0));
        assert!(!strip_fits(false, 600.0));
    }

    #[test]
    fn moving_puts_the_corner_where_asked_and_keeps_the_box_inside() {
        let p = default_place(PipBox::Pulse);
        let r = p.moved(AREA, 100.0, 50.0).rect(AREA);
        assert!((r.left - 100.0).abs() < 1e-9 && (r.top - 50.0).abs() < 1e-9);
        let r = p.moved(AREA, -500.0, 5000.0).rect(AREA);
        assert_eq!((r.left, r.top + r.h), (EDGE, AREA.1 - EDGE));
    }

    #[test]
    fn resizing_keeps_the_opposite_corner() {
        let from = default_place(PipBox::Pulse).rect(AREA);
        let corner = Corner {
            left: true,
            top: false,
        };
        let r = Place::resized(AREA, from, corner, -100.0, 60.0).rect(AREA);
        assert!((r.w - from.w - 100.0).abs() < 1e-9 && (r.h - from.h - 60.0).abs() < 1e-9);
        assert!((r.left + r.w - from.left - from.w).abs() < 1e-9);
        assert!((r.top - from.top).abs() < 1e-9);
        // Smaller than the smallest size: the opposite corner still stays.
        let r = Place::resized(AREA, from, corner, 900.0, 0.0).rect(AREA);
        assert_eq!(r.w, MIN_W);
        assert!((r.left + r.w - from.left - from.w).abs() < 1e-9);
    }

    #[test]
    fn a_view_smaller_than_a_box_gives_no_negative_size() {
        let r = default_place(PipBox::Spectrum).rect((0.0, 0.0));
        assert_eq!((r.w, r.h), (0.0, 0.0));
    }
}
