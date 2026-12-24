//! How a wave is drawn on a canvas, the same way at every zoom.
//!
//! - From [`LINE_BELOW`] samples per pixel: a bar in each pixel column, from
//!   the lowest to the highest sample there. Each bar touches the one before
//!   it, so a steep wave is one line and not separate dashes.
//! - Below that: a line through the samples, each at its own time, so that a
//!   sample wider than a pixel is not drawn as a step.
//!
//! Every waveform of the Wave view is drawn with these functions.

use web_sys::CanvasRenderingContext2d;

/// Width of a wave's line in pixels, and the least height of its bars.
pub(crate) const LINE: f64 = 1.5;

/// Below this many samples per pixel a wave is a line through its samples.
/// `wave_cells` has cells of one sample there.
pub(crate) const LINE_BELOW: f64 = 4.0;

/// Top and bottom of a wave in one pixel column, in pixels.
pub(crate) type Extent = (f64, f64);

/// Where a wave is drawn, and how high.
#[derive(Clone, Copy)]
pub(crate) struct Lane {
    /// The y of a sample of 0.
    pub mid: f64,
    /// Pixels per unit.
    pub scale: f64,
    /// The wave is cut off this many pixels above and below `mid`.
    pub half: f64,
    /// Width of the line in pixels: [`LINE`], or less for low lanes.
    pub line: f64,
}

impl Lane {
    /// A wave that only the edge of the canvas cuts off.
    pub fn open(mid: f64, scale: f64) -> Self {
        Self {
            mid,
            scale,
            half: f64::INFINITY,
            line: LINE,
        }
    }

    pub fn y(&self, value: f32) -> f64 {
        let y = self.mid - f64::from(value) * self.scale;
        y.clamp(self.mid - self.half, self.mid + self.half)
    }
}

/// The extent of a wave in each pixel column, from its min and max there.
/// Each touches the column before it and is at least a line's width high.
pub(crate) fn extents(
    values: impl Iterator<Item = Option<(f32, f32)>>,
    lane: Lane,
) -> impl Iterator<Item = Option<Extent>> {
    let mut before: Option<(f32, f32)> = None;
    values.map(move |value| {
        let Some((mut lo, mut hi)) = value else {
            before = None;
            return None;
        };
        if let Some((lo_before, hi_before)) = before.replace((lo, hi)) {
            lo = lo.min(hi_before);
            hi = hi.max(lo_before);
        }
        let (top, bottom) = (lane.y(hi), lane.y(lo));
        let more = (lane.line - (bottom - top)).max(0.0) / 2.0;
        Some((top - more, bottom + more))
    })
}

/// Fill the columns `(x, extent)`, each one pixel wide.
pub(crate) fn fill(
    ctx: &CanvasRenderingContext2d,
    columns: impl Iterator<Item = (f64, Extent)>,
    colour: &str,
) {
    ctx.set_fill_style_str(colour);
    ctx.begin_path();
    for (x, (top, bottom)) in columns {
        if bottom > top {
            ctx.rect(x, top, 1.0, bottom - top);
        }
    }
    ctx.fill();
}

/// Draw a wave from its min and max in each pixel column. `None`: nothing is
/// known there.
pub(crate) fn columns(
    ctx: &CanvasRenderingContext2d,
    columns: impl Iterator<Item = (f64, Option<(f32, f32)>)> + Clone,
    lane: Lane,
    colour: &str,
) {
    let extents = extents(columns.clone().map(|c| c.1), lane);
    let known = columns.zip(extents).filter_map(|((x, _), e)| Some((x, e?)));
    fill(ctx, known, colour);
}

/// Draw a line through the points `(x, y)`, with a gap where `y` is `None`.
pub(crate) fn line(
    ctx: &CanvasRenderingContext2d,
    points: impl Iterator<Item = (f64, Option<f64>)>,
    width: f64,
    colour: &str,
) {
    ctx.set_stroke_style_str(colour);
    ctx.set_line_width(width);
    // A corner at a sharp peak would reach far past the sample.
    ctx.set_line_join("round");
    ctx.begin_path();
    let mut pen_down = false;
    for (x, y) in points {
        match y {
            Some(y) if pen_down => ctx.line_to(x, y),
            Some(y) => ctx.move_to(x, y),
            None => {}
        }
        pen_down = y.is_some();
    }
    ctx.stroke();
    ctx.set_line_join("miter");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(values: &[Option<(f32, f32)>], lane: Lane) -> Vec<Option<Extent>> {
        extents(values.iter().copied(), lane).collect()
    }

    #[test]
    fn a_steep_wave_has_no_gaps_between_columns() {
        let values = [(0.0, 0.1), (0.5, 0.6), (-0.9, -0.8), (-0.8, -0.8)].map(Some);
        let steep = all(&values, Lane::open(100.0, 100.0));
        for pair in steep.windows(2) {
            let (a, b) = (pair[0].unwrap(), pair[1].unwrap());
            assert!(a.0 <= b.1 + 1e-4 && b.0 <= a.1 + 1e-4, "{a:?} and {b:?}");
        }
        // A flat wave has the width of a line.
        let (top, bottom) = steep[3].unwrap();
        assert!((bottom - top - LINE).abs() < 1e-4);
    }

    #[test]
    fn a_column_with_nothing_known_is_not_bridged() {
        let values = [Some((0.0, 0.1)), None, Some((0.5, 0.6))];
        let gap = all(&values, Lane::open(100.0, 100.0));
        assert_eq!(gap[1], None);
        assert!((gap[2].unwrap().1 - 50.0).abs() < 1e-4);
    }

    #[test]
    fn a_loud_wave_stays_in_its_lane() {
        let lane = Lane {
            half: 20.0,
            ..Lane::open(100.0, 1000.0)
        };
        assert_eq!(all(&[Some((-1.0, 1.0))], lane), [Some((80.0, 120.0))]);
    }
}
