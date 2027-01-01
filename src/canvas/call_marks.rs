//! The marks of the Calls tab over the spectrogram: each call's
//! path, where it starts, bends, is flattest and ends, and its name with its
//! peak frequency and length (`crate::call_figures`).
//!
//! The path is a thin line with a dark edge, so that the call under it can
//! still be seen. The call shown in the tab has the points, in the shapes that
//! the tab's table has beside their names. A species' typical call is a dashed
//! line, over the call in the tab and over one call of each other bat.
//!
//! [`draw_pointed`] shows one figure of a call, or of all calls, while the
//! pointer is on it in the tab.

use crate::call_figures::{book, text, CallPieces, OtherMarks, Pointed, PointedAt, ShownCall};
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::canvas::voice_marks::MarksView;
use crate::dsp::call_shape::{CallFigures, CallsOfPart, PathPoint};
use std::cell::{Cell, RefCell};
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
/// The figure under the pointer: a colour that no other mark of a call has.
const POINTED_COLOR: &str = "#ffe14d";
const POINTED_WIDTH: f64 = 1.5;
const POINTED_SIZE: f64 = 6.0;
/// Its lines go on this far beside the call, so that they can be seen when the
/// call is a pixel wide.
const POINTED_BESIDE_PX: f64 = 14.0;
/// The same for a figure of every call, where the calls are near each other.
const EACH_BESIDE_PX: f64 = 4.0;
/// The usual range of a frequency.
const USUAL_BACK: &str = "rgba(255, 225, 77, 0.16)";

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

/// What a figure of a call is measured on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measured {
    Length,
    Peak,
    Point(CallPoint),
    Sweep,
    AboveNoise,
    Harmonics,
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

impl Placed {
    fn is_free_of(&self, placed: &[Placed]) -> bool {
        placed.iter().all(|p| {
            self.right + 3.0 < p.left
                || p.right + 3.0 < self.left
                || (p.top - self.top).abs() >= LABEL_HEIGHT + 1.0
        })
    }
}

/// For a figure of every call: what leaves no room for a call's value.
#[derive(Default)]
struct Crowd {
    placed: RefCell<Vec<Placed>>,
    /// Where the next call starts.
    next_x: Cell<f64>,
}

struct Painter<'a> {
    ctx: &'a CanvasRenderingContext2d,
    view: &'a MarksView,
    others: OtherMarks,
    /// `None`: one call is pointed at, and its value is always drawn.
    crowd: Option<Crowd>,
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
        self.point_as(point, (t, hz), POINT_SIZE, SHOWN_COLOR);
    }

    fn point_as(&self, point: CallPoint, (t, hz): (f64, f64), size: f64, color: &str) {
        let (x, y) = (self.x(t), self.y(hz));
        self.ctx.begin_path();
        match point.corners() {
            Some(corners) => {
                for (i, (dx, dy)) in corners.iter().enumerate() {
                    let (x, y) = (x + dx * size, y + dy * size);
                    if i == 0 {
                        self.ctx.move_to(x, y);
                    } else {
                        self.ctx.line_to(x, y);
                    }
                }
                self.ctx.close_path();
            }
            None => {
                let _ = self.ctx.arc(x, y, size, 0.0, TAU);
            }
        }
        self.fill(color);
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
    /// False then.
    fn label(&self, c: &CallFigures, is_shown: bool, placed: &mut Vec<Placed>) -> bool {
        self.text_at(c, &text::label(c), is_shown, placed)
            || self.text_at(c, text::name(c), is_shown, placed)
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
        if !new.is_free_of(placed) {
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

    fn typical(&self, typical: &book::Placed) {
        let dashes = js_sys::Array::of2(&5.0.into(), &4.0.into());
        let _ = self.ctx.set_line_dash(&dashes);
        self.line(typical.line.iter().copied());
        self.stroke(TYPICAL_COLOR, 1.6);
        let _ = self.ctx.set_line_dash(&js_sys::Array::new());
    }

    /// The species' name, beside the dashed line's end so that the line is not
    /// taken for part of the recording. Where that covers another text or the
    /// `open` call: under or over the call. `label`: the call's own label is the
    /// last one in `placed`.
    fn typical_name(
        &self,
        (call, typical): (&CallFigures, &book::Placed),
        open: Option<&CallFigures>,
        label: bool,
        placed: &mut Vec<Placed>,
    ) {
        let Some(&(t, hz)) = typical.line.last() else {
            return;
        };
        let Ok(m) = self.ctx.measure_text(&typical.name) else {
            return;
        };
        let width = m.width() + 2.0 * LABEL_PAD;
        let v = self.view;
        if self.x(call.end_s) < v.axis_width || self.x(call.start_s) > v.width {
            return;
        }
        let most = (v.width - width - 2.0).max(v.axis_width);
        let after = self.x(t) + 7.0;
        let at_end = self.y(hz) - LABEL_HEIGHT / 2.0;
        let at_end = at_end.clamp(0.0, (v.height - LABEL_HEIGHT).max(0.0));
        let line = typical.line.iter().map(|(_, hz)| self.y(*hz));
        let lowest = line.fold(self.y(f64::from(call.lo_hz)), f64::max);
        let under_call = (self.x(call.start_s).clamp(v.axis_width, most), lowest + 6.0);
        let own = placed.last().filter(|_| label);
        let under_label = own.map(|l| (after, l.top + LABEL_HEIGHT + 1.0));
        let over_label = own.map(|l| (l.left.min(most), l.top - LABEL_HEIGHT - 1.0));
        let covers_open = |p: &Placed| {
            open.is_some_and(|c| {
                p.left < self.x(c.end_s)
                    && self.x(c.start_s) < p.right
                    && p.top < self.y(f64::from(c.lo_hz))
                    && self.y(f64::from(c.hi_hz)) < p.top + LABEL_HEIGHT
            })
        };
        let places = [
            Some((after, at_end)),
            under_label,
            Some(under_call),
            over_label,
        ];
        let new = places.into_iter().flatten().find_map(|(left, top)| {
            let new = Placed {
                left,
                top,
                right: left + width,
            };
            let is_in_view = left >= v.axis_width
                && new.right <= v.width
                && top >= 0.0
                && top + LABEL_HEIGHT <= v.height;
            (is_in_view && new.is_free_of(placed) && !covers_open(&new)).then_some(new)
        });
        let Some(new) = new else { return };
        if !crate::view_3d::drawing_marks() {
            self.ctx.set_fill_style_str(LABEL_BACK);
            self.ctx.fill_rect(new.left, new.top, width, LABEL_HEIGHT);
        }
        self.ctx.set_fill_style_str(TYPICAL_COLOR);
        let middle = new.top + LABEL_HEIGHT / 2.0;
        crate::view_3d::fill_text(self.ctx, &typical.name, new.left + LABEL_PAD, middle);
        placed.push(new);
    }
}

impl Painter<'_> {
    /// One figure of a call: where it is, and its value.
    fn pointed(&self, c: &CallFigures, figure: Measured) {
        let (from, to) = (self.x(c.start_s), self.x(c.end_s));
        let right = to + self.beside();
        let at = |after: f32| c.start_s + f64::from(after);
        let sweep = c.sweep.as_ref();
        match figure {
            Measured::Length => {
                let (top, bottom) = (self.y(f64::from(c.hi_hz)), self.y(f64::from(c.lo_hz)));
                // At the bottom of the view there is no room under the call.
                let level = (bottom + 14.0).min(self.view.height - 8.0);
                // On every call, lines up to its top would cover the calls.
                let top = match self.crowd {
                    Some(_) => level,
                    None => top,
                };
                self.ctx.begin_path();
                for x in [from, to] {
                    self.ctx.move_to(x, top - 6.0);
                    self.ctx.line_to(x, level + 5.0);
                }
                self.ctx.move_to(from, level);
                self.ctx.line_to(to, level);
                self.stroke(POINTED_COLOR, POINTED_WIDTH);
                let value = format!("{}\u{a0}ms", text::ms(c.length_ms()));
                self.value(&value, (from, to + 6.0), ((from + to) / 2.0, level));
            }
            Measured::Peak => {
                let middle = (c.start_s + c.end_s) / 2.0;
                self.frequency(c, middle, f64::from(c.peak_hz));
            }
            Measured::Point(point) => {
                let Some(s) = sweep else { return };
                let place = match point {
                    CallPoint::Start => Some((c.start_s, s.start_hz)),
                    CallPoint::Knee => s.knee.map(|k| (at(k.at_s), k.hz)),
                    CallPoint::Characteristic => Some((at(s.flattest.at_s), s.flattest.hz)),
                    CallPoint::End => Some((c.end_s, s.end_hz)),
                };
                let Some((t, hz)) = place else { return };
                let hz = f64::from(hz);
                self.frequency(c, t, hz);
                let size = match self.crowd {
                    Some(_) => POINT_SIZE,
                    None => POINTED_SIZE,
                };
                self.point_as(point, (t, hz), size, POINTED_COLOR);
            }
            Measured::Sweep => {
                let Some(s) = sweep else { return };
                let (start, end) = (f64::from(s.start_hz), f64::from(s.end_hz));
                self.line([(c.start_s, start), (c.end_s, end)].into_iter());
                self.stroke(POINTED_COLOR, POINTED_WIDTH);
                let value = format!("{}\u{a0}kHz/ms", text::rate(f64::from(s.rate)));
                let middle = (self.y(start) + self.y(end)) / 2.0;
                self.value(&value, (from, right), ((from + to) / 2.0, middle));
            }
            Measured::AboveNoise => {
                let near = |p: &&PathPoint| (p.at_s - c.loudest_at_s).abs();
                let hz = sweep
                    .and_then(|s| s.path.iter().min_by(|a, b| near(a).total_cmp(&near(b))))
                    .map_or(c.peak_hz, |p| p.hz);
                let (x, y) = (self.x(at(c.loudest_at_s)), self.y(f64::from(hz)));
                self.ctx.begin_path();
                let _ = self.ctx.arc(x, y, POINTED_SIZE + 2.0, 0.0, TAU);
                self.stroke(POINTED_COLOR, POINTED_WIDTH);
                let value = format!("{:.0}\u{a0}dB above noise", c.over_noise_db);
                self.value(&value, (from.min(x - POINTED_SIZE), right), (x, y));
            }
            Measured::Harmonics => {
                let Some((s, measured)) = sweep.and_then(|s| Some((s, s.harmonic?))) else {
                    return;
                };
                let all = s.harmonics.iter().map(|h| h.number);
                for number in all.chain([measured]) {
                    let times = f64::from(number) / f64::from(measured);
                    let hz = |p: &PathPoint| f64::from(p.hz) * times;
                    self.line(s.path.iter().map(|p| (at(p.at_s), hz(p))));
                    self.stroke(POINTED_COLOR, POINTED_WIDTH);
                    if let Some(last) = s.path.last() {
                        let end = (to, self.y(hz(last)));
                        self.value(&text::ordinal(number), (from, right), end);
                    }
                }
            }
        }
    }

    /// A line at `hz` from the frequency scale to the call, which has it at `t`.
    fn frequency(&self, c: &CallFigures, t: f64, hz: f64) {
        let y = self.y(hz);
        let from = match self.crowd {
            Some(_) => self.x(c.start_s) - self.beside(),
            None => crate::view_3d::seen_at(self.view.width, y).0,
        };
        let right = self.x(c.end_s) + self.beside();
        self.ctx.begin_path();
        self.ctx.move_to(from, y);
        self.ctx.line_to(right, y);
        self.stroke(POINTED_COLOR, 1.0);
        let value = format!("{}\u{a0}kHz", text::khz(hz));
        self.value(&value, (self.x(c.start_s), right), (self.x(t), y));
    }

    /// The value of what is marked at `x`, `y`: beside the call, which is between
    /// `ends`, or where the call fills the view, above the mark.
    fn value(&self, text: &str, ends: (f64, f64), (x, y): (f64, f64)) {
        let v = self.view;
        let Ok(m) = self.ctx.measure_text(text) else {
            return;
        };
        if y < 0.0 || y > v.height {
            return;
        }
        let width = m.width() + 2.0 * LABEL_PAD;
        let (before, after) = (ends.0 - 9.0 - width, ends.1 + 3.0);
        let half = LABEL_HEIGHT / 2.0;
        if let Some(crowd) = &self.crowd {
            if after >= v.axis_width && after + width <= crowd.next_x.get().min(v.width) {
                self.value_at(text, after, y, width);
            }
            return;
        }
        let over = y - POINTED_SIZE - LABEL_HEIGHT;
        let (left, middle) = if after + width <= v.width {
            (after, y)
        } else if before >= v.axis_width {
            (before, y)
        } else {
            let most = (v.width - width).max(v.axis_width);
            let left = (x - width / 2.0).clamp(v.axis_width, most);
            let under = y + POINTED_SIZE + LABEL_HEIGHT;
            (left, if over >= half { over } else { under })
        };
        self.value_at(text, left, middle, width);
    }

    /// In a crowd, not over another value.
    fn value_at(&self, text: &str, left: f64, middle: f64, width: f64) {
        let half = LABEL_HEIGHT / 2.0;
        let middle = middle.clamp(half, (self.view.height - half).max(half));
        if let Some(crowd) = &self.crowd {
            let new = Placed {
                left,
                top: middle - half,
                right: left + width,
            };
            if !new.is_free_of(&crowd.placed.borrow()) {
                return;
            }
            crowd.placed.borrow_mut().push(new);
        }
        if !crate::view_3d::drawing_marks() {
            self.ctx.set_fill_style_str(LABEL_BACK);
            self.ctx.fill_rect(left, middle - half, width, LABEL_HEIGHT);
        }
        self.ctx.set_fill_style_str(POINTED_COLOR);
        crate::view_3d::fill_text(self.ctx, text, left + LABEL_PAD, middle);
    }

    /// How far a figure's lines go on beside the call.
    fn beside(&self) -> f64 {
        match self.crowd {
            Some(_) => EACH_BESIDE_PX,
            None => POINTED_BESIDE_PX,
        }
    }

    /// The median as a line over the whole view, on the usual range.
    fn median(&self, khz: f64, usual_khz: Option<(f64, f64)>) {
        let y = |khz: f64| self.y(khz * 1000.0);
        let (left, right) = crate::view_3d::across(self.view.width);
        if let Some((from, to)) = usual_khz {
            self.ctx.set_fill_style_str(USUAL_BACK);
            self.ctx
                .fill_rect(left, y(to), right - left, y(from) - y(to));
        }
        let median = y(khz);
        self.ctx.begin_path();
        self.ctx.move_to(left, median);
        self.ctx.line_to(right, median);
        self.stroke(POINTED_COLOR, 1.0);
        let text = format!("median {}\u{a0}kHz", text::khz(khz * 1000.0));
        let Ok(m) = self.ctx.measure_text(&text) else {
            return;
        };
        if median < 0.0 || median > self.view.height {
            return;
        }
        let from = crate::view_3d::seen_at(self.view.width, median).0;
        let left = from.max(self.view.axis_width) + 4.0;
        let middle = Self::text_on_line(median);
        self.value_at(&text, left, middle, m.width() + 2.0 * LABEL_PAD);
    }

    /// The middle of a text on a level line. In 3D a text has no dark back, and
    /// is over the line.
    fn text_on_line(y: f64) -> f64 {
        match crate::view_3d::drawing_marks() {
            true => y - LABEL_HEIGHT * 0.7,
            false => y,
        }
    }

    /// Times as lines with ends, all at one height.
    fn times<'t>(&self, times: impl Iterator<Item = &'t (f64, f64, String)>, under_hz: f32) {
        let lowest = self.view.height - LABEL_HEIGHT;
        let level = (self.y(f64::from(under_hz)) + 1.5 * LABEL_HEIGHT).clamp(LABEL_HEIGHT, lowest);
        for (from, to, text) in times {
            let (from, to) = (self.x(*from), self.x(*to));
            self.ctx.begin_path();
            self.ctx.move_to(from, level);
            self.ctx.line_to(to, level);
            for x in [from, to] {
                self.ctx.move_to(x, level - 5.0);
                self.ctx.line_to(x, level + 5.0);
            }
            self.stroke(POINTED_COLOR, POINTED_WIDTH);
            let Ok(m) = self.ctx.measure_text(text) else {
                continue;
            };
            let width = m.width() + 2.0 * LABEL_PAD;
            let left = (from + to - width) / 2.0;
            if left >= self.view.axis_width && left + width <= self.view.width {
                // Under a line that is too short for it, so that both ends are seen.
                let middle = match width + 12.0 <= to - from {
                    true => Self::text_on_line(level),
                    false => level + LABEL_HEIGHT,
                };
                self.value_at(text, left, middle, width);
            }
        }
    }
}

/// The view's part of the canvas, and how lines and text are drawn in it.
/// `ctx` is saved first.
fn set_up(ctx: &CanvasRenderingContext2d, view: &MarksView, (left, right): (f64, f64)) {
    ctx.save();
    ctx.begin_path();
    ctx.rect(left, 0.0, right - left, view.height);
    ctx.clip();
    ctx.set_line_join("round");
    ctx.set_line_cap("butt");
    ctx.set_font(FONT);
    ctx.set_text_align("left");
    ctx.set_text_baseline("middle");
}

/// The figure that the pointer is on in the tab, over all other marks. Drawn
/// also while the marks of the calls are off.
pub fn draw_pointed(ctx: &CanvasRenderingContext2d, pointed: &Pointed, view: &MarksView) {
    if view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq {
        return;
    }
    let ends = crate::view_3d::across(view.width);
    let time_at = |x: f64| view.scroll_s + x / view.px_per_sec;
    let (first, last) = (time_at(ends.0), time_at(ends.1));
    let in_view = |from: f64, to: f64| to >= first && from <= last;
    let painter = |crowd| Painter {
        ctx,
        view,
        others: OtherMarks::Hidden,
        crowd,
    };
    set_up(ctx, view, ends);
    match &pointed.what {
        PointedAt::Call(c, figure) => {
            if in_view(c.start_s, c.end_s) {
                painter(None).pointed(c, *figure);
            }
        }
        PointedAt::Calls {
            calls,
            figure,
            median_khz,
            usual_khz,
        } => {
            let p = painter(Some(Crowd::default()));
            if let Some(khz) = median_khz {
                p.median(*khz, *usual_khz);
            }
            let mut seen = calls
                .iter()
                .filter(|c| in_view(c.start_s, c.end_s))
                .peekable();
            while let Some(c) = seen.next() {
                let next = seen.peek().map_or(f64::INFINITY, |n| p.x(n.start_s));
                if let Some(crowd) = &p.crowd {
                    crowd.next_x.set(next);
                }
                p.pointed(c, *figure);
            }
        }
        PointedAt::Times { each, under_hz } => {
            let p = painter(Some(Crowd::default()));
            let seen = each.iter().filter(|(from, to, _)| in_view(*from, *to));
            p.times(seen, *under_hz);
        }
    }
    ctx.restore();
}

pub fn draw_call_marks(ctx: &CanvasRenderingContext2d, marks: &CallMarks<'_>, view: &MarksView) {
    if view.px_per_sec <= 0.0 || view.max_freq <= view.min_freq {
        return;
    }
    let (left, right) = crate::view_3d::across(view.width);
    let time_at = |x: f64| view.scroll_s + x / view.px_per_sec;
    let (from, to) = (time_at(left), time_at(right));
    let in_view = |c: &CallFigures| c.end_s > from && c.start_s < to;
    let shown = marks.shown.map(|s| &s.call);
    // The calls of other bats with a typical call. Like the call in the tab, they
    // are drawn also when the calls in view are not measured.
    let beside = marks.shown.map_or(&[][..], |s| &s.beside);
    let is_drawn = |c: &CallFigures| {
        let mut own = shown.into_iter().chain(beside.iter().map(|b| &b.call));
        own.any(|s| s.start_s == c.start_s)
    };
    let calls: Vec<&CallFigures> = CallsOfPart::all(marks.pieces, marks.rate)
        .filter(|c| marks.others != OtherMarks::Hidden || !c.is_other())
        .filter(|c| in_view(c) && !is_drawn(c))
        .collect();
    let shown = shown.filter(|c| in_view(c));
    let beside = || beside.iter().filter(|b| in_view(&b.call));

    set_up(ctx, view, (left, right));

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
        crowd: None,
    };
    let mut placed = Vec::new();
    for c in &calls {
        p.call(c, false);
    }
    for b in beside() {
        // Under the call's own line.
        p.typical(&b.typical);
        p.call(&b.call, false);
    }
    if let Some(c) = shown {
        // Under the call's own line.
        let typical = marks.shown.and_then(|s| s.typical.as_ref());
        if let Some(t) = typical {
            p.typical(t);
        }
        p.call(c, true);
        // Its label first: it is never the one left out.
        let has_label = !is_labelled(c) && p.label(c, true, &mut placed);
        if let Some(t) = typical {
            p.typical_name((c, t), None, has_label, &mut placed);
        }
    }
    for b in beside() {
        let has_label = !is_labelled(&b.call) && p.label(&b.call, false, &mut placed);
        p.typical_name((&b.call, &b.typical), shown, has_label, &mut placed);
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
