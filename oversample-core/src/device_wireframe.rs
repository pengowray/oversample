//! Line drawings of the recorders in [`crate::devices`]: a shape's parts as
//! 3D line segments, turned and projected for the Info tab's drawing.
//!
//! Coordinates are the shape's: millimetres, x across, y up, z towards the
//! viewer. Projected points are in the same millimetres with y pointing down,
//! ready for an SVG `viewBox`.

use crate::devices::Part;

/// Straight lines that make up each circle.
pub const RING_SEGMENTS: usize = 16;
/// The resting view: turned about 30 degrees so the front and the right side
/// both show, and seen from about 20 degrees above.
pub const REST_YAW: f32 = -0.52;
pub const REST_PITCH: f32 = 0.35;
/// How far above or below the drawing can be turned, in radians (about 70
/// degrees). Past this the drawing is seen almost end on and stops reading as
/// the device.
pub const PITCH_LIMIT: f32 = 1.22;
/// The eye's distance from the drawing's centre, in multiples of the
/// drawing's radius. Large enough that the perspective stays light.
const EYE_DISTANCE: f32 = 5.0;

/// One straight line of a part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub a: [f32; 3],
    pub b: [f32; 3],
    /// Outward directions of the surfaces the line lies on: two for an edge
    /// between faces, the same one twice for a line on one surface. The line
    /// counts as in front when either surface faces the viewer.
    pub normals: [[f32; 3]; 2],
}

/// A projected line, in millimetres with y pointing down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub a: [f32; 2],
    pub b: [f32; 2],
    /// False when every surface the line lies on faces away from the viewer.
    pub front: bool,
}

/// A shape's segments, with the centre it turns about and the size of the
/// view that holds it at every angle.
#[derive(Clone, Debug, PartialEq)]
pub struct Wireframe {
    segments: Vec<Segment>,
    centre: [f32; 3],
    radius: f32,
}

impl Wireframe {
    /// None for an empty shape.
    pub fn new(shape: &[Part]) -> Option<Self> {
        let mut segments = Vec::new();
        for part in shape {
            part_segments(part, &mut segments);
        }
        if segments.is_empty() {
            return None;
        }
        // Turn about the middle of everything drawn, not the body's centre,
        // so a device with a tall microphone does not swing round as it turns.
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for s in &segments {
            for p in [s.a, s.b] {
                for i in 0..3 {
                    lo[i] = lo[i].min(p[i]);
                    hi[i] = hi[i].max(p[i]);
                }
            }
        }
        let centre = [0, 1, 2].map(|i| (lo[i] + hi[i]) / 2.0);
        let radius = segments
            .iter()
            .flat_map(|s| [s.a, s.b])
            .map(|p| len(sub(p, centre)))
            .fold(0.0, f32::max)
            .max(1.0);
        Some(Self {
            segments,
            centre,
            radius,
        })
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// Half the side of a square view, centred on 0, that holds the drawing
    /// at every angle. Fixed for a shape, so the drawing does not change size
    /// as it turns.
    pub fn half_extent(&self) -> f32 {
        // The furthest a point at `radius` from the centre can project, with
        // the eye at distance d: r * d / sqrt(d^2 - r^2).
        let d = EYE_DISTANCE;
        self.radius * d / (d * d - 1.0).sqrt()
    }

    /// The lines as seen after turning the shape by `yaw` about the vertical
    /// axis (positive turns the front towards the right) and then tipping it
    /// by `pitch` (positive shows more of the top). Radians.
    pub fn project(&self, yaw: f32, pitch: f32) -> Vec<Line> {
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let turn = |p: [f32; 3]| {
            let x = p[0] * cy + p[2] * sy;
            let z = -p[0] * sy + p[2] * cy;
            [x, p[1] * cp - z * sp, p[1] * sp + z * cp]
        };
        let eye = EYE_DISTANCE * self.radius;
        let flat = |p: [f32; 3]| {
            let k = eye / (eye - p[2]);
            [p[0] * k, -p[1] * k]
        };
        self.segments
            .iter()
            .map(|s| {
                let a = turn(sub(s.a, self.centre));
                let b = turn(sub(s.b, self.centre));
                let mid = [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
                let to_eye = [-mid[0], -mid[1], eye - mid[2]];
                let front = s.normals.iter().any(|&n| dot(turn(n), to_eye) > 0.0);
                Line {
                    a: flat(a),
                    b: flat(b),
                    front,
                }
            })
            .collect()
    }
}

/// SVG path data for the lines in front (`front` true) or behind.
pub fn svg_path(lines: &[Line], front: bool) -> String {
    use std::fmt::Write;
    let mut d = String::with_capacity(lines.len() * 24);
    for l in lines.iter().filter(|l| l.front == front) {
        let _ = write!(
            d,
            "M{:.1} {:.1}L{:.1} {:.1}",
            l.a[0], l.a[1], l.b[0], l.b[1]
        );
    }
    d
}

/// Box edges; cylinders and cones as a ring at each end and four lines along
/// the side; panels as rectangles.
pub fn part_segments(part: &Part, out: &mut Vec<Segment>) {
    match *part {
        Part::Box { at, size } => box_segments(at, size, out),
        Part::Panel { at, size } => box_segments(at, [size[0], size[1], 0.0], out),
        Part::Cylinder {
            at,
            axis,
            radius,
            length,
        } => {
            let a = axis as usize % 3;
            let mut half = [0.0; 3];
            half[a] = length / 2.0;
            let dir = unit_axis(a, 1.0);
            if length == 0.0 {
                // One circle, facing away from the body's centre.
                let n = unit_axis(a, side_of(at[a]));
                ring(at, dir, radius, n, None, out);
            } else {
                round(sub(at, half), add(at, half), radius, radius, out);
            }
        }
        Part::Cone {
            from,
            to,
            r_from,
            r_to,
        } => round(from, to, r_from, r_to, out),
    }
}

/// The 12 edges of a box, or the 4 of a flat one (a size of 0 on one axis).
fn box_segments(at: [f32; 3], size: [f32; 3], out: &mut Vec<Segment>) {
    let h = size.map(|s| s.abs() / 2.0);
    let flat = (0..3).find(|&i| h[i] == 0.0);
    // A flat rectangle is a face of its own, facing away from the body.
    let flat_normal = flat.map(|f| unit_axis(f, side_of(at[f])));
    let signs = |half: f32| {
        if half == 0.0 {
            &[1.0][..]
        } else {
            &[-1.0, 1.0][..]
        }
    };
    for i in 0..3 {
        if h[i] == 0.0 {
            continue;
        }
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        for &sj in signs(h[j]) {
            for &sk in signs(h[k]) {
                let mut a = at;
                a[i] -= h[i];
                a[j] += sj * h[j];
                a[k] += sk * h[k];
                let mut b = a;
                b[i] += 2.0 * h[i];
                let normals = match flat_normal {
                    Some(n) => [n, n],
                    None => [unit_axis(j, sj), unit_axis(k, sk)],
                };
                out.push(Segment { a, b, normals });
            }
        }
    }
}

/// A cylinder or cone from `p0` to `p1`. An end with radius 0 (a point) gets
/// no ring.
fn round(p0: [f32; 3], p1: [f32; 3], r0: f32, r1: f32, out: &mut Vec<Segment>) {
    let along = sub(p1, p0);
    let length = len(along);
    if length == 0.0 {
        return;
    }
    let w = scale(along, 1.0 / length);
    let (u, v) = basis(w);
    let side_normal = |t: f32| {
        let radial = add(scale(u, t.cos()), scale(v, t.sin()));
        norm(add(scale(radial, length), scale(w, r0 - r1)))
    };
    if r0 > 0.0 {
        ring(p0, w, r0, scale(w, -1.0), Some(&side_normal), out);
    }
    if r1 > 0.0 {
        ring(p1, w, r1, w, Some(&side_normal), out);
    }
    for q in 0..4 {
        let t = q as f32 * std::f32::consts::FRAC_PI_2;
        let radial = add(scale(u, t.cos()), scale(v, t.sin()));
        let n = side_normal(t);
        out.push(Segment {
            a: add(p0, scale(radial, r0)),
            b: add(p1, scale(radial, r1)),
            normals: [n, n],
        });
    }
}

/// A circle about `centre` square to `axis`. Each segment lies on the end
/// face (`face`) and, for a solid's end, on its side as well.
fn ring(
    centre: [f32; 3],
    axis: [f32; 3],
    radius: f32,
    face: [f32; 3],
    side_normal: Option<&dyn Fn(f32) -> [f32; 3]>,
    out: &mut Vec<Segment>,
) {
    let (u, v) = basis(axis);
    let step = std::f32::consts::TAU / RING_SEGMENTS as f32;
    let at = |t: f32| {
        add(
            centre,
            add(scale(u, radius * t.cos()), scale(v, radius * t.sin())),
        )
    };
    for n in 0..RING_SEGMENTS {
        let (t0, t1) = (n as f32 * step, (n + 1) as f32 * step);
        let side = side_normal.map_or(face, |f| f((t0 + t1) / 2.0));
        out.push(Segment {
            a: at(t0),
            b: at(t1),
            normals: [face, side],
        });
    }
}

/// Two unit vectors square to `w` and to each other.
fn basis(w: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let helper = if w[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = norm(cross(w, helper));
    (u, cross(w, u))
}

/// 1 for a part on the positive side of an axis or on the centre line, -1
/// on the negative side.
fn side_of(c: f32) -> f32 {
    if c < 0.0 {
        -1.0
    } else {
        1.0
    }
}

fn unit_axis(i: usize, sign: f32) -> [f32; 3] {
    let mut v = [0.0; 3];
    v[i] = sign;
    v
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f32; 3], k: f32) -> [f32; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

fn norm(a: [f32; 3]) -> [f32; 3] {
    let l = len(a);
    if l == 0.0 {
        a
    } else {
        scale(a, 1.0 / l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DEVICES;

    fn count(part: Part) -> usize {
        let mut out = Vec::new();
        part_segments(&part, &mut out);
        out.len()
    }

    #[test]
    fn each_part_kind_gives_its_lines() {
        let at = [0.0; 3];
        assert_eq!(
            count(Part::Box {
                at,
                size: [1.0, 2.0, 3.0]
            }),
            12
        );
        assert_eq!(
            count(Part::Box {
                at,
                size: [1.0, 0.0, 3.0]
            }),
            4
        );
        assert_eq!(
            count(Part::Panel {
                at,
                size: [1.0, 2.0]
            }),
            4
        );
        let cylinder = |length| Part::Cylinder {
            at,
            axis: 1,
            radius: 2.0,
            length,
        };
        assert_eq!(count(cylinder(5.0)), 2 * RING_SEGMENTS + 4);
        assert_eq!(count(cylinder(0.0)), RING_SEGMENTS);
        let cone = Part::Cone {
            from: [0.0; 3],
            to: [3.0, 4.0, 0.0],
            r_from: 2.0,
            r_to: 0.0,
        };
        assert_eq!(count(cone), RING_SEGMENTS + 4);
    }

    #[test]
    fn rings_have_their_radius() {
        let mut out = Vec::new();
        let from = [1.0, 2.0, 3.0];
        let to = [4.0, 6.0, 3.0];
        part_segments(
            &Part::Cone {
                from,
                to,
                r_from: 2.0,
                r_to: 1.0,
            },
            &mut out,
        );
        for s in &out[..RING_SEGMENTS] {
            assert!((len(sub(s.a, from)) - 2.0).abs() < 1e-4);
            // Square to the axis.
            assert!(dot(sub(s.a, from), sub(to, from)).abs() < 1e-3);
        }
        for s in &out[RING_SEGMENTS..2 * RING_SEGMENTS] {
            assert!((len(sub(s.a, to)) - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn a_box_hides_the_three_edges_at_its_far_corner() {
        let shape = [Part::Box {
            at: [0.0; 3],
            size: [40.0, 60.0, 20.0],
        }];
        let wf = Wireframe::new(&shape).unwrap();
        let rest = wf.project(REST_YAW, REST_PITCH);
        assert_eq!(rest.iter().filter(|l| !l.front).count(), 3);
        // Seen straight on, only the front face's 4 edges are in front.
        let straight = wf.project(0.0, 0.0);
        assert_eq!(straight.iter().filter(|l| l.front).count(), 4);
        // Seen straight on, the box fills its own width and height (the
        // front face is a little larger for the perspective).
        let max_x = straight.iter().map(|l| l.a[0].abs()).fold(0.0, f32::max);
        assert!(max_x > 20.0 && max_x < 22.0, "{max_x}");
    }

    #[test]
    fn turning_right_brings_the_right_side_forward() {
        let shape = [Part::Box {
            at: [0.0; 3],
            size: [40.0, 40.0, 40.0],
        }];
        let wf = Wireframe::new(&shape).unwrap();
        // Whether the edge from `a` to `b` in the model is drawn in front.
        let in_front = |yaw: f32, pitch: f32, a: [f32; 3], b: [f32; 3]| {
            let i = wf
                .segments()
                .iter()
                .position(|s| s.a == a && s.b == b)
                .unwrap();
            wf.project(yaw, pitch)[i].front
        };
        // The back edge of the right side shows only once the right side
        // faces the viewer.
        let back_right = ([20.0, -20.0, -20.0], [20.0, 20.0, -20.0]);
        assert!(!in_front(0.0, 0.0, back_right.0, back_right.1));
        assert!(in_front(REST_YAW, 0.0, back_right.0, back_right.1));
        // Positive pitch shows the top, and with it the top's back edge.
        let back_top = ([-20.0, 20.0, -20.0], [20.0, 20.0, -20.0]);
        assert!(!in_front(0.0, 0.0, back_top.0, back_top.1));
        assert!(in_front(0.0, REST_PITCH, back_top.0, back_top.1));
        // Up in the model is up on screen, which is negative y.
        let top = wf.project(0.0, 0.0);
        let highest = top.iter().map(|l| l.a[1]).fold(f32::INFINITY, f32::min);
        assert!(highest < -19.0);
    }

    #[test]
    fn every_device_drawing_stays_inside_its_view() {
        for d in DEVICES.iter().filter(|d| !d.shape.is_empty()) {
            let wf = Wireframe::new(d.shape).unwrap();
            let half = wf.half_extent();
            for yi in 0..24 {
                for pitch in [-PITCH_LIMIT, -0.6, 0.0, REST_PITCH, 0.9, PITCH_LIMIT] {
                    let yaw = yi as f32 * std::f32::consts::TAU / 24.0;
                    for l in wf.project(yaw, pitch) {
                        for p in [l.a, l.b] {
                            assert!(
                                p[0].abs() <= half * 1.001 && p[1].abs() <= half * 1.001,
                                "{} at yaw {yaw} pitch {pitch}: {p:?} outside {half}",
                                d.id
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn path_data_lists_each_line() {
        let lines = [
            Line {
                a: [0.0, 1.24],
                b: [2.0, -3.0],
                front: true,
            },
            Line {
                a: [5.0, 5.0],
                b: [6.0, 6.0],
                front: false,
            },
        ];
        assert_eq!(svg_path(&lines, true), "M0.0 1.2L2.0 -3.0");
        assert_eq!(svg_path(&lines, false), "M5.0 5.0L6.0 6.0");
        assert_eq!(Wireframe::new(&[]), None);
    }
}
