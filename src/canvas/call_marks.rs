//! The marks of the Call measurements tab over the spectrogram: each call's
//! path, where it starts, bends, is flattest and ends, and its name with its
//! peak frequency and length (`crate::call_figures`).
//!
//! The path is a thin line with a dark edge, so that the call under it can
//! still be seen. The call shown in the tab has the points, in the shapes that
//! the tab's table has beside their names. A species' typical call is a dashed
//! line.

use crate::call_figures::{text, CallPieces, OtherMarks, ShownCall};
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::canvas::voice_marks::MarksView;
use crate::dsp::call_shape::{CallFigures, CallsOfPart};
use std::f64::consts::TAU;
use web_sys::CanvasRenderingContext2d;

/// The line of the call in the tab, and of the others.
const SHOWN_COLOR: &str = "#ffffff";
const OTHER_COLOR: &str = "rgba(255, 255, 255, 0.75)";
/// Echoes, and sounds that are no bat calls.
const QUIET_COLOR: &str = "rgba(170, 170, 170, 0.75)";
const EDGE_COLOR: &str = "rgba(0, 0, 0, 0.7)";
/// The typical call of the bat book.
pub const TYPICAL_COLOR: &str = "#7fe3ff";
/// A call narrower than this is a dot at its peak: a line would cover it.
const LEAST_LINE_PX: f64 = 5.0;
/// Points are drawn from this width.
const LEAST_POINTS_PX: f64 = 24.0;
const DOT_RADIUS: f64 = 1.8;
const POINT_SIZE: f64 = 3.5;

/// An annotation of a call starts this near to it.
const SAME_START_S: f64 = 0.000_5;

const FONT: &str = "11px \"Segoe UI\", system-ui, sans-serif";
const LABEL_HEIGHT: f64 = 15.0;
const LABEL_PAD: f64 = 3.0;
const LABEL_BACK: &str = "rgba(0, 0, 0, 0.72)";
const LABEL_TEXT: &str = "#e6e6e6";
const LABEL_TEXT_QUIET: &str = "#a8a8a8";
const LABEL_TEXT_SHOWN: &str = "#ffffff";

/// A point of a call. Each has a shape of its own, here and in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPoint {
    Start,
    Knee,
    Characteristic,
    End,
}

impl CallPoint {
    /// The corners, from -1 to 1. `None`: a circle.
    fn corners(self) -> Option<&'static [(f64, f64)]> {
        match self {
            Self::Start => Some(&[(-1.0, -1.1), (1.1, 0.0), (-1.0, 1.1)]),
            Self::Knee => Some(&[(0.0, -1.3), (1.3, 0.0), (0.0, 1.3), (-1.3, 0.0)]),
            Self::Characteristic => None,
            Self::End => Some(&[(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]),
        }
    }

    /// The same shape for the table, in a view box of 10 by 10.
    pub fn svg_path(self) -> String {
        match self.corners() {
            Some(corners) => {
                let at = |(x, y): (f64, f64)| format!("{:.1} {:.1}", 5.0 + x * 3.2, 5.0 + y * 3.2);
                let all: Vec<String> = corners.iter().map(|&c| at(c)).collect();
                format!("M{}Z", all.join("L"))
            }
            None => "M1.6 5a3.4 3.4 0 1 0 6.8 0a3.4 3.4 0 1 0 -6.8 0Z".to_string(),
        }
    }
}

/// What is drawn over a view.
pub struct CallMarks<'a> {
    pub pieces: &'a CallPieces,
    /// The recording's sample rate.
    pub rate: u32,
    /// Sounds that are no bat calls too.
    pub others: OtherMarks,
    /// Where the annotations with a label start, seconds. A kept call has its
    /// name there, and none here.
    pub labelled: &'a [f64],
    /// The call in the open tab.
    pub shown: Option<&'a ShownCall>,
}

struct Placed {
    left: f64,
    top: f64,
    right: f64,
}

struct Painter<'a> {
    ctx: &'a CanvasRenderingContext2d,
    view: &'a MarksView,
    others: OtherMarks,
}

impl Painter<'_> {
    fn x(&self, t: f64) -> f64 {
        (t - self.view.scroll_s) * self.view.px_per_sec
    }

    fn y(&self, hz: f64) -> f64 {
        let v = self.view;
        freq_to_y(hz, v.min_freq, v.max_freq, v.height)
    }

    fn line(&self, points: impl Iterator<Item = (f64, f64)>) {
        self.ctx.begin_path();
        for (i, (t, hz)) in points.enumerate() {
            let (x, y) = (self.x(t), self.y(hz));
            if i == 0 {
                self.ctx.move_to(x, y);
            } else {
                self.ctx.line_to(x, y);
            }
        }
    }

    /// The path last begun, with a dark edge.
    fn stroke(&self, color: &str, width: f64) {
        self.ctx.set_stroke_style_str(EDGE_COLOR);
        self.ctx.set_line_width(width + 1.8);
        self.ctx.stroke();
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        self.ctx.stroke();
    }

    fn fill(&self, color: &str) {
        self.ctx.set_stroke_style_str(EDGE_COLOR);
        self.ctx.set_line_width(1.8);
        self.ctx.stroke();
        self.ctx.set_fill_style_str(color);
        self.ctx.fill();
    }

    fn point(&self, point: CallPoint, t: f64, hz: f64) {
        let (x, y) = (self.x(t), self.y(hz));
        self.ctx.begin_path();
        match point.corners() {
            Some(corners) => {
                for (i, (dx, dy)) in corners.iter().enumerate() {
                    let (x, y) = (x + dx * POINT_SIZE, y + dy * POINT_SIZE);
                    if i == 0 {
                        self.ctx.move_to(x, y);
                    } else {
                        self.ctx.line_to(x, y);
                    }
                }
                self.ctx.close_path();
            }
            None => {
                let _ = self.ctx.arc(x, y, POINT_SIZE, 0.0, TAU);
            }
        }
        self.fill(SHOWN_COLOR);
    }

    /// As in the tab's list: not counted in its medians.
    fn is_quiet(&self, c: &CallFigures) -> bool {
        c.is_echo() || (c.is_other() && self.others != OtherMarks::AsCalls)
    }

    fn call(&self, c: &CallFigures, is_shown: bool) {
        let width = (c.end_s - c.start_s) * self.view.px_per_sec;
        let color = match is_shown {
            true => SHOWN_COLOR,
            false if self.is_quiet(c) => QUIET_COLOR,
            false => OTHER_COLOR,
        };
        let Some(s) = c.sweep.as_ref().filter(|_| width >= LEAST_LINE_PX) else {
            // A click has all frequencies at once, and no path.
            let t = c.start_s + f64::from(c.loudest_at_s);
            let r = if is_shown {
                DOT_RADIUS * 1.7
            } else {
                DOT_RADIUS
            };
            self.ctx.begin_path();
            let _ = self
                .ctx
                .arc(self.x(t), self.y(f64::from(c.peak_hz)), r, 0.0, TAU);
            self.fill(color);
            return;
        };
        let at = |after: f32| c.start_s + f64::from(after);
        self.line(s.path.iter().map(|p| (at(p.at_s), f64::from(p.hz))));
        self.stroke(color, if is_shown { 1.6 } else { 1.1 });
        if !is_shown || width < LEAST_POINTS_PX {
            return;
        }
        let ends = s.path.first().zip(s.path.last());
        if let Some((first, last)) = ends {
            self.point(CallPoint::Start, at(first.at_s), f64::from(s.start_hz));
            self.point(CallPoint::End, at(last.at_s), f64::from(s.end_hz));
        }
        if let Some(k) = s.knee {
            self.point(CallPoint::Knee, at(k.at_s), f64::from(k.hz));
        }
        let flat = s.flattest;
        self.point(CallPoint::Characteristic, at(flat.at_s), f64::from(flat.hz));
    }

    /// The name and figures over the call, or under it at the top of the
    /// view. When that would cover another label, the name alone, and nothing
    /// when that would too.
    fn label(&self, c: &CallFigures, is_shown: bool, placed: &mut Vec<Placed>) {
        if !self.text_at(c, &text::label(c), is_shown, placed) {
            self.text_at(c, text::name(c), is_shown, placed);
        }
    }

    /// False when there is no room for it.
    fn text_at(
        &self,
        c: &CallFigures,
        text: &str,
        is_shown: bool,
        placed: &mut Vec<Placed>,
    ) -> bool {
        let v = self.view;
        let Ok(m) = self.ctx.measure_text(text) else {
            return false;
        };
        let width = m.width() + 2.0 * LABEL_PAD;
        let (from, to) = (self.x(c.start_s), self.x(c.end_s));
        if to < 0.0 || from > v.width {
            return false;
        }
        let most = (v.width - width - 2.0).max(v.axis_width);
        let left = ((from + to - width) / 2.0).clamp(v.axis_width, most);
        let (highest, lowest) = (self.y(f64::from(c.hi_hz)), self.y(f64::from(c.lo_hz)));
        let mut top = highest - LABEL_HEIGHT - 5.0;
        if top < 1.0 {
            top = lowest + 6.0;
        }
        if top < 1.0 || top + LABEL_HEIGHT > v.height {
            return false;
        }
        let new = Placed {
            left,
            top,
            right: left + width,
        };
        let is_free = placed.iter().all(|p| {
            new.right + 3.0 < p.left
                || p.right + 3.0 < new.left
                || (p.top - new.top).abs() >= LABEL_HEIGHT + 1.0
        });
        if !is_free {
            return false;
        }
        let middle = top + LABEL_HEIGHT / 2.0;
        // In 3D the box would be bent by the surface.
        if !crate::view_3d::drawing_marks() {
            self.ctx.set_fill_style_str(LABEL_BACK);
            self.ctx.fill_rect(left, top, width, LABEL_HEIGHT);
        }
        let color = match is_shown {
            true => LABEL_TEXT_SHOWN,
            false if self.is_quiet(c) => LABEL_TEXT_QUIET,
            false => LABEL_TEXT,
        };
        self.ctx.set_fill_style_str(color);
        crate::view_3d::fill_text(self.ctx, text, left + LABEL_PAD, middle);
        placed.push(new);
        true
    }

    fn typical(&self, typical: &crate::call_figures::book::Placed) {
        let dashes = js_sys::Array::of2(&5.0.into(), &4.0.into());
        let _ = self.ctx.set_line_dash(&dashes);
        self.line(typical.line.iter().copied());
        self.stroke(TYPICAL_COLOR, 1.6);
        let _ = self.ctx.set_line_dash(&js_sys::Array::new());
    }

    /// Beside the dashed line's end, so that the line is not taken for part of
    /// the recording.
    fn typical_name(&self, typical: &crate::call_figures::book::Placed, placed: &mut Vec<Placed>) {
        let Some(&(t, hz)) = typical.line.last() else {
            return;
        };
        let Ok(m) = self.ctx.measure_text(typical.name) else {
            return;
        };
        let width = m.width() + 2.0 * LABEL_PAD;
        let v = self.view;
        let left = self.x(t) + 7.0;
        let top = (self.y(hz) - LABEL_HEIGHT / 2.0).clamp(0.0, (v.height - LABEL_HEIGHT).max(0.0));
        if left < v.axis_width || left + width > v.width {
            return;
        }
        // Under the call's own label when it would cover it.
        let over = placed.iter().find(|p| {
            left < p.right && p.left < left + width && (p.top - top).abs() < LABEL_HEIGHT
        });
        let top = over.map_or(top, |p| p.top + LABEL_HEIGHT + 1.0);
        if !crate::view_3d::drawing_marks() {
            self.ctx.set_fill_style_str(LABEL_BACK);
            self.ctx.fill_rect(left, top, width, LABEL_HEIGHT);
        }
        self.ctx.set_fill_style_str(TYPICAL_COLOR);
        let middle = top + LABEL_HEIGHT / 2.0;
        crate::view_3d::fill_text(self.ctx, typical.name, left + LABEL_PAD, middle);
        placed.push(Placed {
            left,
            top,
            right: left + width,
        });
    }
}

pub fn draw_call_marks(ctx: &CanvasRenderingContext2d, marks: &CallMarks<'_>, view: &MarksView) {
    if view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq {
        return;
    }
    let (left, right) = crate::view_3d::across(view.width);
    let time_at = |x: f64| view.scroll_s + x / view.px_per_sec;
    let (from, to) = (time_at(left), time_at(right));
    let shown = marks.shown.map(|s| &s.call);
    let is_shown = |c: &CallFigures| shown.is_some_and(|s| s.start_s == c.start_s);
    let calls: Vec<&CallFigures> = CallsOfPart::all(marks.pieces, marks.rate)
        .filter(|c| marks.others != OtherMarks::Hidden || !c.is_other())
        .filter(|c| c.end_s > from && c.start_s < to && !is_shown(c))
        .collect();
    let shown = shown.filter(|c| c.end_s > from && c.start_s < to);

    ctx.save();
    ctx.begin_path();
    ctx.rect(left, 0.0, right - left, view.height);
    ctx.clip();
    ctx.set_line_join("round");
    ctx.set_line_cap("butt");
    ctx.set_font(FONT);
    ctx.set_text_align("left");
    ctx.set_text_baseline("middle");

    let is_labelled = |c: &CallFigures| {
        marks
            .labelled
            .iter()
            .any(|t| (t - c.start_s).abs() < SAME_START_S)
    };
    let p = Painter {
        ctx,
        view,
        others: marks.others,
    };
    let mut placed = Vec::new();
    for c in &calls {
        p.call(c, false);
    }
    if let Some(c) = shown {
        // Under the call's own line.
        let typical = marks.shown.and_then(|s| s.typical.as_ref());
        if let Some(t) = typical {
            p.typical(t);
        }
        p.call(c, true);
        // Its label first: it is never the one left out.
        if !is_labelled(c) {
            p.label(c, true, &mut placed);
        }
        if let Some(t) = typical {
            p.typical_name(t, &mut placed);
        }
    }
    // Calls before echoes, which get a label where there is room for one.
    for quiet in [false, true] {
        for c in calls.iter().filter(|c| p.is_quiet(c) == quiet) {
            if !is_labelled(c) {
                p.label(c, false, &mut placed);
            }
        }
    }
    ctx.restore();
}
