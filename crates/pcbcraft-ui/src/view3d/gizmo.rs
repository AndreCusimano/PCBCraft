//! The on-canvas move / rotate gizmo of the 3D views, drawn over the GL canvas with the egui painter.
//!
//! - **Move**: three arrows along the world axes X, Y, Z (red, green, blue) and three plane handles,
//!   small squares between two arrows (XY, YZ, ZX). Dragging an arrow moves along its axis: the pointer
//!   is projected onto the axis line through the pointer's camera ray, so the value is exact in
//!   perspective too. Dragging a plane handle moves in that plane (the ray meets the plane).
//! - **Rotate**: three rings about X, Y and Z. Dragging a ring turns about its axis by the angle the
//!   pointer sweeps around the gizmo centre on the screen, accumulated frame by frame (more than 180° is
//!   fine). Positive is counter-clockwise seen from the + side of the axis. The swept sector is drawn.
//!
//! The gizmo has a constant size in pixels. The handle under the pointer is highlighted, the dragged
//! one stays highlighted, and its value is written next to it ("X 12.50 mm", "Z 45.0°").
//!
//! **Snapping** (as CAD3D: Shift gives round steps of the total shown): Shift snaps to 1 mm and 5°,
//! Ctrl (Cmd on macOS) to 0.1 mm and 1°; otherwise the value is rounded to 0.01 mm and 0.1°.
//!
//! Use: `Gizmo::hit` on hover / press, `Gizmo::begin` on a press over a handle, `Gesture::update` on
//! every drag frame, then `Gesture::translation` / `Gesture::rotation` applied to the placement the item
//! had when the gesture began (so rounding never accumulates). `paint` draws it.

use super::{add, cross, dot, len, mul, norm, sub, Camera, V3};
use eframe::egui::{pos2, vec2, Color32, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind};
use std::f32::consts::{PI, TAU};

/// Length of an arrow on the screen (points).
pub const ARROW_PX: f32 = 78.0;
/// Radius of the rotation rings on the screen (points).
pub const RING_PX: f32 = 66.0;
/// The plane handles span this part of the arrow length (from the centre).
const PLANE_FROM: f32 = 0.30;
const PLANE_TO: f32 = 0.50;
/// Distance from a handle within which the pointer takes it (points).
pub const HIT_PX: f32 = 7.0;
/// The arrow shaft starts this far from the centre (part of the arrow length), so the centre is free.
const SHAFT_FROM: f32 = 0.12;
/// An axis seen nearly end-on is too short on the screen to drag along: no arrow below this (points).
const MIN_ARROW_PX: f32 = 12.0;

pub const AXIS_COL: [Color32; 3] = [
    Color32::from_rgb(0xe0, 0x4a, 0x4a),
    Color32::from_rgb(0x4c, 0xb8, 0x4c),
    Color32::from_rgb(0x48, 0x7c, 0xf0),
];
/// Colour of the handle under the pointer or being dragged.
pub const HOT: Color32 = Color32::from_rgb(0xff, 0xd2, 0x3c);

/// Which of the two gizmos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Move,
    Rotate,
}

/// A handle: the arrow along axis `k`, the plane handle of the plane normal to axis `k`, or the ring about
/// axis `k`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    Arrow(usize),
    Plane(usize),
    Ring(usize),
}

impl Grip {
    /// The axis colour of the handle (a plane handle takes the colour of its normal).
    pub fn colour(self) -> Color32 {
        match self {
            Grip::Arrow(k) | Grip::Plane(k) | Grip::Ring(k) => AXIS_COL[k.min(2)],
        }
    }
}

fn unit(k: usize) -> V3 {
    let mut v = [0.0; 3];
    v[k.min(2)] = 1.0;
    v
}

/// Screen point of world point `p` (None behind the camera).
pub fn to_screen(cam: &Camera, rect: Rect, p: V3) -> Option<Pos2> {
    let n = cam.project(rect.aspect_ratio(), p);
    if !n.iter().all(|v| v.is_finite()) || n[2] < -1.0 || n[2] > 1.0 {
        return None;
    }
    Some(pos2(rect.center().x + n[0] * rect.width() / 2.0, rect.center().y - n[1] * rect.height() / 2.0))
}

/// Camera ray (origin, unit direction) through screen point `pos`.
pub fn ray_at(cam: &Camera, rect: Rect, pos: Pos2) -> (V3, V3) {
    let x = (pos.x - rect.min.x) / rect.width() * 2.0 - 1.0;
    let y = 1.0 - (pos.y - rect.min.y) / rect.height() * 2.0;
    cam.ray(rect.aspect_ratio(), x, y)
}

/// Screen points per mm at world point `p` (along the camera's right axis).
pub fn px_per_mm(cam: &Camera, rect: Rect, p: V3) -> f32 {
    let (r, _, _) = cam.axes();
    match (to_screen(cam, rect, p), to_screen(cam, rect, add(p, r))) {
        (Some(a), Some(b)) => (b - a).length().max(1e-4),
        _ => 1.0,
    }
}

/// Distance in points from `p` to the segment `a`-`b`.
pub fn seg_px(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (p - (a + ab * t)).length()
}

/// Whether `p` is inside the convex polygon `q` (any winding).
fn inside(q: &[Pos2], p: Pos2) -> bool {
    let (mut pos, mut neg) = (false, false);
    for i in 0..q.len() {
        let (a, b) = (q[i], q[(i + 1) % q.len()]);
        let c = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        pos |= c > 0.0;
        neg |= c < 0.0;
    }
    !(pos && neg)
}

/// Rotates `v` about the unit axis `k` by `a` radians (Rodrigues).
fn rotate(v: V3, k: V3, a: f32) -> V3 {
    let (s, c) = a.sin_cos();
    add(add(mul(v, c), mul(cross(k, v), s)), mul(k, dot(k, v) * (1.0 - c)))
}

/// Rounds `v` to a multiple of `step` (no "-0").
fn snap(v: f32, step: f32) -> f32 {
    let s = (v / step).round() * step;
    if s == 0.0 {
        0.0
    } else {
        s
    }
}

/// A length rounded by the modifiers: Shift 1 mm, Ctrl 0.1 mm, else 0.01 mm.
pub fn snap_mm(mm: f32, shift: bool, ctrl: bool) -> f32 {
    snap(
        mm,
        if shift {
            1.0
        } else if ctrl {
            0.1
        } else {
            0.01
        },
    )
}

/// An angle in degrees rounded by the modifiers: Shift 5°, Ctrl 1°, else 0.1°.
pub fn snap_deg(deg: f32, shift: bool, ctrl: bool) -> f32 {
    snap(
        deg,
        if shift {
            5.0
        } else if ctrl {
            1.0
        } else {
            0.1
        },
    )
}

/// Parameter (mm) of the point of the line `origin + dir·t` closest to the ray through `at`: the pointer
/// projected on the axis line, exact in perspective. None when the axis runs along the ray.
fn axis_probe(origin: V3, dir: V3, cam: &Camera, rect: Rect, at: Pos2) -> Option<f32> {
    let (eye, ray) = ray_at(cam, rect, at);
    let w = sub(origin, eye);
    let (b, d, e) = (dot(dir, ray), dot(dir, w), dot(ray, w));
    let den = 1.0 - b * b;
    (den.abs() > 1e-6).then(|| (b * e - d) / den)
}

/// The point where the ray through `at` meets the plane through `origin` with normal `n`.
fn plane_probe(origin: V3, n: V3, cam: &Camera, rect: Rect, at: Pos2) -> Option<V3> {
    let (eye, ray) = ray_at(cam, rect, at);
    let den = dot(ray, n);
    if den.abs() < 1e-4 {
        return None;
    }
    let t = dot(sub(origin, eye), n) / den;
    Some(add(eye, mul(ray, t)))
}

/// Screen angle of `at` about `c` (radians, y down).
fn screen_angle(c: Pos2, at: Pos2) -> f32 {
    (at.y - c.y).atan2(at.x - c.x)
}

/// The gizmo: where it is and which one it is. The axes are the world axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gizmo {
    pub center: V3,
    pub mode: Mode,
}

impl Gizmo {
    pub fn new(center: V3, mode: Mode) -> Gizmo {
        Gizmo { center, mode }
    }

    /// Arrow length and ring radius in mm at the gizmo's distance from the camera.
    fn sizes(&self, cam: &Camera, rect: Rect) -> (f32, f32) {
        let k = 1.0 / px_per_mm(cam, rect, self.center);
        (ARROW_PX * k, RING_PX * k)
    }

    /// End of the arrow along axis `k` (world).
    #[cfg(test)]
    pub fn arrow_end(&self, cam: &Camera, rect: Rect, k: usize) -> V3 {
        add(self.center, mul(unit(k), self.sizes(cam, rect).0))
    }

    /// The arrow of axis `k` on the screen (shaft start, end), when it is long enough to drag.
    pub fn arrow_screen(&self, cam: &Camera, rect: Rect, k: usize) -> Option<(Pos2, Pos2)> {
        let (l, _) = self.sizes(cam, rect);
        let a = to_screen(cam, rect, add(self.center, mul(unit(k), l * SHAFT_FROM)))?;
        let b = to_screen(cam, rect, add(self.center, mul(unit(k), l)))?;
        ((b - a).length() >= MIN_ARROW_PX * (1.0 - SHAFT_FROM)).then_some((a, b))
    }

    /// Corners (world) of the plane handle normal to axis `k`: the square between the other two arrows.
    pub fn plane_quad(&self, cam: &Camera, rect: Rect, k: usize) -> [V3; 4] {
        let (l, _) = self.sizes(cam, rect);
        let (a, b) = (unit((k + 1) % 3), unit((k + 2) % 3));
        let p = |s: f32, t: f32| add(self.center, add(mul(a, s * l), mul(b, t * l)));
        [
            p(PLANE_FROM, PLANE_FROM),
            p(PLANE_TO, PLANE_FROM),
            p(PLANE_TO, PLANE_TO),
            p(PLANE_FROM, PLANE_TO),
        ]
    }

    /// The plane handle on the screen, when it is not seen edge-on.
    fn plane_screen(&self, cam: &Camera, rect: Rect, k: usize) -> Option<Vec<Pos2>> {
        let q: Vec<Pos2> = self.plane_quad(cam, rect, k).iter().map(|p| to_screen(cam, rect, *p)).collect::<Option<_>>()?;
        let area = 0.5 * (0..4).map(|i| q[i].x * q[(i + 1) % 4].y - q[(i + 1) % 4].x * q[i].y).sum::<f32>().abs();
        (area > 30.0).then_some(q)
    }

    /// `n + 1` points (world) around the ring about axis `k`.
    pub fn ring_points(&self, cam: &Camera, rect: Rect, k: usize, n: usize) -> Vec<V3> {
        let (_, r) = self.sizes(cam, rect);
        let (a, b) = (unit((k + 1) % 3), unit((k + 2) % 3));
        (0..=n)
            .map(|j| {
                let t = TAU * j as f32 / n as f32;
                add(self.center, add(mul(a, r * t.cos()), mul(b, r * t.sin())))
            })
            .collect()
    }

    /// The handle under screen point `at`: in Move the plane handles first (they lie inside the arrows'
    /// corner), then the nearest arrow; in Rotate the nearest ring.
    pub fn hit(&self, cam: &Camera, rect: Rect, at: Pos2) -> Option<Grip> {
        match self.mode {
            Mode::Move => {
                for k in 0..3 {
                    if self.plane_screen(cam, rect, k).is_some_and(|q| inside(&q, at)) {
                        return Some(Grip::Plane(k));
                    }
                }
                (0..3)
                    .filter_map(|k| {
                        let (a, b) = self.arrow_screen(cam, rect, k)?;
                        // The head reaches past the end of the shaft.
                        let head = b + (b - a).normalized() * 14.0;
                        let d = seg_px(at, a, head);
                        (d <= HIT_PX).then_some((d, k))
                    })
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .map(|(_, k)| Grip::Arrow(k))
            }
            Mode::Rotate => (0..3)
                .filter_map(|k| {
                    let pts: Vec<Pos2> = self.ring_points(cam, rect, k, 48).into_iter().filter_map(|p| to_screen(cam, rect, p)).collect();
                    let d = pts.windows(2).map(|w| seg_px(at, w[0], w[1])).fold(f32::MAX, f32::min);
                    (d <= HIT_PX).then_some((d, k))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .map(|(_, k)| Grip::Ring(k)),
        }
    }

    /// Starts dragging `grip` with the pointer at `at`. None when the view does not allow it (an axis
    /// along the line of sight, a plane seen edge-on, the centre behind the camera).
    pub fn begin(&self, cam: &Camera, rect: Rect, grip: Grip, at: Pos2) -> Option<Gesture> {
        let mut g = Gesture {
            grip,
            center: self.center,
            start: [0.0; 3],
            start_dir: [0.0; 3],
            last: 0.0,
            sign: 1.0,
            raw: [0.0; 3],
            value: [0.0; 3],
        };
        match grip {
            Grip::Arrow(k) => g.start[0] = axis_probe(self.center, unit(k), cam, rect, at)?,
            Grip::Plane(k) => g.start = plane_probe(self.center, unit(k), cam, rect, at)?,
            Grip::Ring(k) => {
                let c = to_screen(cam, rect, self.center)?;
                g.last = screen_angle(c, at);
                // Seen from the + side of the axis, counter-clockwise on the screen (y down) is a falling
                // screen angle.
                g.sign = if dot(sub(cam.eye(), self.center), unit(k)) >= 0.0 { -1.0 } else { 1.0 };
                // Where the sector starts: the pointer's direction in the ring's plane (or the first axis
                // of the plane when the plane is seen edge-on).
                let a = unit((k + 1) % 3);
                g.start_dir = plane_probe(self.center, unit(k), cam, rect, at)
                    .map(|p| sub(p, self.center))
                    .filter(|d| len(*d) > 1e-6)
                    .map_or(a, norm);
            }
        }
        Some(g)
    }
}

/// A drag of a gizmo handle. It keeps the centre of when it began, so the measure is stable while the
/// item moves; the caller applies `translation` / `rotation` to the placement of when it began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gesture {
    pub grip: Grip,
    pub center: V3,
    /// Arrow: the pointer's parameter on the axis at the start ([0]); plane: the start point.
    start: V3,
    /// Ring: the direction in the ring's plane where the sector starts.
    start_dir: V3,
    /// Ring: the screen angle of the last frame, and screen-angle sign.
    last: f32,
    sign: f32,
    /// Unrounded value: mm along the axis ([0]), the plane move (world), or radians ([0]).
    raw: V3,
    /// Rounded value: mm ([0]) for an arrow, the move (world mm) for a plane, degrees ([0]) for a ring.
    value: V3,
}

impl Gesture {
    /// Updates the gesture with the pointer at `at` and the snapping modifiers. A frame where the view
    /// does not allow a measure keeps the value.
    pub fn update(&mut self, cam: &Camera, rect: Rect, at: Pos2, shift: bool, ctrl: bool) {
        match self.grip {
            Grip::Arrow(k) => {
                if let Some(t) = axis_probe(self.center, unit(k), cam, rect, at) {
                    self.raw[0] = t - self.start[0];
                }
                self.value = [snap_mm(self.raw[0], shift, ctrl), 0.0, 0.0];
            }
            Grip::Plane(k) => {
                if let Some(p) = plane_probe(self.center, unit(k), cam, rect, at) {
                    self.raw = sub(p, self.start);
                    self.raw[k] = 0.0;
                }
                self.value = self.raw.map(|v| snap_mm(v, shift, ctrl));
            }
            Grip::Ring(_) => {
                if let Some(c) = to_screen(cam, rect, self.center) {
                    let a = screen_angle(c, at);
                    // The change since the last frame, brought into (-π, π]: the angle accumulates.
                    let d = (a - self.last + PI).rem_euclid(TAU) - PI;
                    self.raw[0] += d * self.sign;
                    self.last = a;
                }
                self.value = [snap_deg(self.raw[0].to_degrees(), shift, ctrl), 0.0, 0.0];
            }
        }
    }

    /// The move of the gesture (world mm); zero for a ring.
    pub fn translation(&self) -> V3 {
        match self.grip {
            Grip::Arrow(k) => mul(unit(k), self.value[0]),
            Grip::Plane(_) => self.value,
            Grip::Ring(_) => [0.0; 3],
        }
    }

    /// The turn of the gesture: the axis and the angle in degrees (None for a move).
    pub fn rotation(&self) -> Option<(usize, f32)> {
        match self.grip {
            Grip::Ring(k) => Some((k, self.value[0])),
            _ => None,
        }
    }

    /// The value as written next to the handle.
    pub fn label(&self) -> String {
        const N: [&str; 3] = ["X", "Y", "Z"];
        match self.grip {
            Grip::Arrow(k) => format!("{} {:.2} mm", N[k], self.value[0]),
            Grip::Plane(k) => {
                let (a, b) = ((k + 1) % 3, (k + 2) % 3);
                let (a, b) = (a.min(b), a.max(b));
                format!("{}{} {:.2}, {:.2} mm", N[a], N[b], self.value[a], self.value[b])
            }
            Grip::Ring(k) => format!("{} {:.1}°", N[k], self.value[0]),
        }
    }
}

/// Paints the gizmo. `hover` is the handle under the pointer, `gesture` the drag in progress (its handle
/// stays highlighted, the others are dimmed, and the value is written next to it).
pub fn paint(p: &Painter, cam: &Camera, rect: Rect, g: &Gizmo, hover: Option<Grip>, gesture: Option<&Gesture>) {
    let Some(c) = to_screen(cam, rect, g.center) else { return };
    let active = gesture.map(|d| d.grip);
    let hot = |grip: Grip| active == Some(grip) || (active.is_none() && hover == Some(grip));
    let dim = |grip: Grip| active.is_some_and(|a| a != grip);
    let col = |grip: Grip| {
        if hot(grip) {
            HOT
        } else if dim(grip) {
            grip.colour().gamma_multiply(0.35)
        } else {
            grip.colour()
        }
    };
    let mut label_at = c + vec2(14.0, -14.0);
    match g.mode {
        Mode::Rotate => {
            let toward = norm(sub(cam.eye(), g.center));
            for k in 0..3 {
                let grip = Grip::Ring(k);
                let pts = g.ring_points(cam, rect, k, 64);
                let w: f32 = if hot(grip) { 4.0 } else { 2.2 };
                let colour = col(grip);
                // The far half of a ring is drawn fainter.
                for s in pts.windows(2) {
                    let (Some(a), Some(b)) = (to_screen(cam, rect, s[0]), to_screen(cam, rect, s[1])) else {
                        continue;
                    };
                    let front = dot(sub(s[0], g.center), toward) >= -1e-6;
                    p.line_segment([a, b], Stroke::new(w, if front { colour } else { colour.gamma_multiply(0.4) }));
                }
            }
            // The swept sector of the drag.
            if let Some(d) = gesture {
                if let Grip::Ring(k) = d.grip {
                    let (_, r) = g.sizes(cam, rect);
                    let ang = d.value[0].to_radians();
                    let steps = ((ang.abs() / TAU * 64.0).ceil() as usize).clamp(1, 128);
                    let rim: Vec<Pos2> = (0..=steps)
                        .filter_map(|j| to_screen(cam, rect, add(d.center, mul(rotate(d.start_dir, unit(k), ang * j as f32 / steps as f32), r))))
                        .collect();
                    let fill = HOT.gamma_multiply(0.25);
                    for w in rim.windows(2) {
                        p.add(Shape::convex_polygon(vec![c, w[0], w[1]], fill, Stroke::NONE));
                    }
                    if let (Some(first), Some(last)) = (rim.first(), rim.last()) {
                        p.line_segment([c, *first], Stroke::new(1.5_f32, HOT));
                        p.line_segment([c, *last], Stroke::new(1.5_f32, HOT));
                        label_at = *last + (*last - c).normalized() * 16.0;
                    }
                }
            }
        }
        Mode::Move => {
            // Plane handles under the arrows.
            for k in 0..3 {
                let grip = Grip::Plane(k);
                let Some(q) = g.plane_screen(cam, rect, k) else { continue };
                let colour = col(grip);
                p.add(Shape::convex_polygon(
                    q.clone(),
                    colour.gamma_multiply(if hot(grip) { 0.55 } else { 0.3 }),
                    Stroke::new(1.2_f32, colour),
                ));
            }
            for k in 0..3 {
                let grip = Grip::Arrow(k);
                let Some((a, b)) = g.arrow_screen(cam, rect, k) else { continue };
                let colour = col(grip);
                let w: f32 = if hot(grip) { 4.0 } else { 2.6 };
                p.line_segment([c, b], Stroke::new(w, colour));
                let dir = (b - a).normalized();
                let side = vec2(-dir.y, dir.x);
                let tip = b + dir * 16.0;
                p.add(Shape::convex_polygon(vec![tip, b + side * 6.5, b - side * 6.5], colour, Stroke::NONE));
                if active == Some(grip) {
                    label_at = tip + dir * 10.0;
                }
            }
            if let Some(Grip::Plane(k)) = active {
                if let Some(q) = g.plane_screen(cam, rect, k) {
                    label_at = q[2] + vec2(10.0, -10.0);
                }
            }
            p.circle_filled(c, 3.5, Color32::from_gray(0xf0));
        }
    }
    if let Some(d) = gesture {
        let galley = p.layout_no_wrap(d.label(), FontId::proportional(12.0), Color32::WHITE);
        let r = Rect::from_min_size(label_at, galley.size() + vec2(10.0, 4.0));
        let r = r.translate(vec2((rect.max.x - 4.0 - r.max.x).min(0.0), (rect.max.y - 4.0 - r.max.y).min(0.0)));
        p.rect_filled(r, 3.0, Color32::from_black_alpha(200));
        p.rect_stroke(r, 3.0, Stroke::new(1.0_f32, HOT), StrokeKind::Inside);
        p.galley(r.min + vec2(5.0, 2.0), galley, Color32::WHITE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))
    }

    /// The iso camera looking at the origin from 200 mm.
    fn iso() -> Camera {
        Camera {
            target: [0.0; 3],
            yaw: -30.0,
            pitch: 35.0,
            distance: 200.0,
            perspective: true,
        }
    }

    /// Straight down on the XY plane (x right, y up on the screen).
    fn top() -> Camera {
        Camera {
            target: [0.0; 3],
            yaw: 0.0,
            pitch: 90.0,
            distance: 200.0,
            perspective: false,
        }
    }

    fn sp(cam: &Camera, p: V3) -> Pos2 {
        to_screen(cam, rect(), p).unwrap()
    }

    #[test]
    fn the_tip_of_each_arrow_takes_that_arrow() {
        for cam in [iso(), Camera { perspective: false, ..iso() }] {
            let g = Gizmo::new([0.0; 3], Mode::Move);
            for k in 0..3 {
                let (_, b) = g.arrow_screen(&cam, rect(), k).unwrap();
                assert_eq!(g.hit(&cam, rect(), b), Some(Grip::Arrow(k)), "axis {k}");
            }
            // Far from every handle: nothing.
            assert_eq!(g.hit(&cam, rect(), pos2(10.0, 10.0)), None);
        }
    }

    #[test]
    fn the_centre_of_a_plane_square_takes_the_plane() {
        let cam = iso();
        let g = Gizmo::new([5.0, -3.0, 2.0], Mode::Move);
        for k in 0..3 {
            let q = g.plane_quad(&cam, rect(), k);
            let mid = mul(add(q[0], q[2]), 0.5);
            assert_eq!(g.hit(&cam, rect(), sp(&cam, mid)), Some(Grip::Plane(k)), "plane {k}");
        }
    }

    #[test]
    fn a_point_on_a_ring_takes_that_ring_and_move_has_no_rings() {
        let cam = iso();
        let g = Gizmo::new([0.0; 3], Mode::Rotate);
        for k in 0..3 {
            // A point of the ring that is not where two rings cross (they meet on the axes).
            let p = g.ring_points(&cam, rect(), k, 8)[1];
            assert_eq!(g.hit(&cam, rect(), sp(&cam, p)), Some(Grip::Ring(k)), "ring {k}");
        }
        assert_eq!(g.hit(&cam, rect(), sp(&cam, [0.0; 3])), None, "the centre is not on a ring");
        let mv = Gizmo { mode: Mode::Move, ..g };
        let on_ring = g.ring_points(&cam, rect(), 2, 8)[3];
        assert_ne!(mv.hit(&cam, rect(), sp(&cam, on_ring)), Some(Grip::Ring(2)));
    }

    #[test]
    fn an_axis_seen_end_on_has_no_arrow() {
        let cam = top();
        let g = Gizmo::new([0.0; 3], Mode::Move);
        assert!(g.arrow_screen(&cam, rect(), 2).is_none(), "z points at the eye");
        assert!(g.arrow_screen(&cam, rect(), 0).is_some());
        // The XZ and YZ planes are edge-on from the top: only the XY square can be taken.
        let c = sp(&cam, [0.0; 3]);
        let xy = g.plane_quad(&cam, rect(), 2);
        assert_eq!(g.hit(&cam, rect(), sp(&cam, mul(add(xy[0], xy[2]), 0.5))), Some(Grip::Plane(2)));
        assert_ne!(g.hit(&cam, rect(), c), Some(Grip::Plane(0)));
    }

    #[test]
    fn dragging_an_arrow_follows_the_axis_exactly_in_perspective() {
        let cam = iso();
        let g = Gizmo::new([0.0; 3], Mode::Move);
        let start = g.arrow_screen(&cam, rect(), 0).unwrap().1;
        let mut d = g.begin(&cam, rect(), Grip::Arrow(0), start).unwrap();
        let tip = g.arrow_end(&cam, rect(), 0);
        // The pointer goes to where the tip moved 10 mm along x is drawn.
        d.update(&cam, rect(), sp(&cam, add(tip, [10.0, 0.0, 0.0])), false, false);
        let t = d.translation();
        assert!((t[0] - 10.0).abs() < 0.05 && t[1] == 0.0 && t[2] == 0.0, "{t:?}");
        assert!(d.rotation().is_none());
        assert!(d.label().starts_with("X 10."), "{}", d.label());
    }

    #[test]
    fn shift_and_ctrl_snap_the_value() {
        assert_eq!(snap_mm(10.37, true, false), 10.0);
        assert!((snap_mm(10.37, false, true) - 10.4).abs() < 1e-5);
        assert!((snap_mm(10.373, false, false) - 10.37).abs() < 1e-5);
        assert_eq!(snap_deg(47.0, true, false), 45.0);
        assert_eq!(snap_deg(47.4, false, true), 47.0);
        assert_eq!(snap_mm(-0.001, false, false), 0.0, "no -0");
        // In a gesture: Shift gives whole millimetres.
        let cam = top();
        let g = Gizmo::new([0.0; 3], Mode::Move);
        let start = sp(&cam, [20.0, 0.0, 0.0]);
        let mut d = g.begin(&cam, rect(), Grip::Arrow(0), start).unwrap();
        d.update(&cam, rect(), sp(&cam, [27.4, 0.0, 0.0]), true, false);
        assert_eq!(d.translation(), [7.0, 0.0, 0.0]);
    }

    #[test]
    fn a_plane_drag_moves_in_the_plane_only() {
        let cam = iso();
        let g = Gizmo::new([0.0; 3], Mode::Move);
        let q = g.plane_quad(&cam, rect(), 2);
        let mid = mul(add(q[0], q[2]), 0.5);
        let mut d = g.begin(&cam, rect(), Grip::Plane(2), sp(&cam, mid)).unwrap();
        d.update(&cam, rect(), sp(&cam, add(mid, [4.0, -3.0, 0.0])), false, false);
        let t = d.translation();
        assert!((t[0] - 4.0).abs() < 0.05 && (t[1] + 3.0).abs() < 0.05 && t[2] == 0.0, "{t:?}");
        assert!(d.label().starts_with("XY "), "{}", d.label());
    }

    #[test]
    fn a_quarter_turn_counter_clockwise_from_above_is_plus_90_about_z() {
        let cam = top();
        let g = Gizmo::new([0.0; 3], Mode::Rotate);
        // From the top, +x is right and +y up: a/ the ring point on +x, then up to +y through 45°.
        let r = 30.0;
        let at = |deg: f32| sp(&cam, [r * deg.to_radians().cos(), r * deg.to_radians().sin(), 0.0]);
        let mut d = g.begin(&cam, rect(), Grip::Ring(2), at(0.0)).unwrap();
        for deg in [30.0, 60.0, 90.0] {
            d.update(&cam, rect(), at(deg), false, false);
        }
        let (k, a) = d.rotation().unwrap();
        assert_eq!(k, 2);
        assert!((a - 90.0).abs() < 0.2, "{a}");
        // On past 180°: the angle keeps adding up.
        for deg in [150.0, 210.0, 270.0] {
            d.update(&cam, rect(), at(deg), true, false);
        }
        assert_eq!(d.rotation().unwrap().1, 270.0);
        assert_eq!(d.translation(), [0.0; 3]);
    }
}
