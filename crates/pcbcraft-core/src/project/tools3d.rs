//! The 3D tools shared by the 3D views (the assembly document now, the board's 3D view later):
//! selection, Move and Rotate, measurements (distance, angle, diameter) and mates (assembly
//! constraints). Everything here works on triangle meshes in world coordinates (mm, z up) and
//! on items placed by an offset and a rotation (`AssemblyItem`); there is no UI here (the tool bar
//! and the canvas are in `app/bar3d.rs` and the views).
//!
//! Picking finds the triangle under the pointer, then the feature near the hit point: a vertex or
//! an edge of that triangle when the pointer is within a few pixels of it, else the face. A face is
//! grown over its smooth neighbours: when every normal of the region is the same it is a plane,
//! when the normals all lie across one axis it is a cylinder (axis and radius fitted from the
//! region's points).

use crate::mesh3d::Mesh;
use crate::model::{AssemblyItem, Feature3, Mate, MateKind};
use crate::units::Nm;
use std::collections::HashMap;

type V3 = [f32; 3];
type M3 = [[f32; 3]; 3];

// ---------------------------------------------------------------- vector helpers

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V3, k: f32) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: V3) -> f32 {
    dot(a, a).sqrt()
}
fn norm(a: V3) -> V3 {
    let l = len(a);
    if l < 1e-12 {
        [0.0, 0.0, 1.0]
    } else {
        mul(a, 1.0 / l)
    }
}
fn mat_mul(a: &M3, b: &M3) -> M3 {
    let mut out = [[0.0; 3]; 3];
    for (i, row) in out.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    out
}
fn apply(m: &M3, v: V3) -> V3 {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}
fn transpose(m: &M3) -> M3 {
    [[m[0][0], m[1][0], m[2][0]], [m[0][1], m[1][1], m[2][1]], [m[0][2], m[1][2], m[2][2]]]
}
/// A unit vector across `a`.
fn any_perp(a: V3) -> V3 {
    let t = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    norm(cross(a, t))
}

/// Rotation of `angle` radians about the unit axis `k` (Rodrigues).
pub fn axis_angle(k: V3, angle: f32) -> M3 {
    let k = norm(k);
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    let [x, y, z] = k;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

/// The smallest rotation taking unit direction `u` onto unit direction `v`.
pub fn rotation_between(u: V3, v: V3) -> M3 {
    let (u, v) = (norm(u), norm(v));
    let c = dot(u, v).clamp(-1.0, 1.0);
    if c > 1.0 - 1e-7 {
        return axis_angle([0.0, 0.0, 1.0], 0.0);
    }
    let k = if c < -1.0 + 1e-7 { any_perp(u) } else { cross(u, v) };
    axis_angle(k, c.acos())
}

// ---------------------------------------------------------------- item transforms

/// Rotation matrix of an item (degrees about x, then y, then z), the same as `assembly_ops::rotation`.
pub fn rotation(rot_deg: [f32; 3]) -> M3 {
    let (sx, cx) = rot_deg[0].to_radians().sin_cos();
    let (sy, cy) = rot_deg[1].to_radians().sin_cos();
    let (sz, cz) = rot_deg[2].to_radians().sin_cos();
    let rx = [[1.0, 0.0, 0.0], [0.0, cx, -sx], [0.0, sx, cx]];
    let ry = [[cy, 0.0, sy], [0.0, 1.0, 0.0], [-sy, 0.0, cy]];
    let rz = [[cz, -sz, 0.0], [sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat_mul(&rz, &mat_mul(&ry, &rx))
}

/// Angles (degrees about x, y, z, applied in that order) of rotation `r`: the inverse of `rotation`.
pub fn euler_deg(r: &M3) -> [f32; 3] {
    let sy = (-r[2][0]).clamp(-1.0, 1.0);
    let y = sy.asin();
    let (x, z) = if sy.abs() > 0.99999 {
        (0.0, (-r[0][1]).atan2(r[1][1]))
    } else {
        (r[2][1].atan2(r[2][2]), r[1][0].atan2(r[0][0]))
    };
    let tidy = |a: f32| {
        let d = a.to_degrees();
        let d = if d.abs() < 1e-4 { 0.0 } else { d };
        (d * 1e4).round() / 1e4
    };
    [tidy(x), tidy(y), tidy(z)]
}

/// Placement of an item: world = r · local + t (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub r: M3,
    pub t: V3,
}

impl Place {
    pub fn of(item: &AssemblyItem) -> Place {
        Place {
            r: rotation(item.rot_deg),
            t: [item.offset[0].mm(), item.offset[1].mm(), item.offset[2].mm()],
        }
    }
    /// Writes the placement back into the item (offset in nm, angles in degrees).
    pub fn store(&self, item: &mut AssemblyItem) {
        item.offset = self.t.map(|v| Nm::from_mm((v as f64 * 1e4).round() / 1e4));
        item.rot_deg = euler_deg(&self.r);
    }
    pub fn to_world(self, p: V3) -> V3 {
        add(apply(&self.r, p), self.t)
    }
    pub fn to_local(self, p: V3) -> V3 {
        apply(&transpose(&self.r), sub(p, self.t))
    }
    /// Rotates the placement by `q` about the world point `pivot`.
    pub fn rotate_about(&mut self, q: &M3, pivot: V3) {
        self.r = mat_mul(q, &self.r);
        self.t = add(apply(q, sub(self.t, pivot)), pivot);
    }
    pub fn translate(&mut self, v: V3) {
        self.t = add(self.t, v);
    }
    /// `f` (in the item's coordinates) in world coordinates.
    pub fn feature_to_world(&self, f: &Feature3) -> Feature3 {
        match *f {
            Feature3::Point { p } => Feature3::Point { p: self.to_world(p) },
            Feature3::Line { p, q } => Feature3::Line {
                p: self.to_world(p),
                q: self.to_world(q),
            },
            Feature3::Plane { p, n } => Feature3::Plane {
                p: self.to_world(p),
                n: apply(&self.r, n),
            },
            Feature3::Cylinder { p, d, r } => Feature3::Cylinder {
                p: self.to_world(p),
                d: apply(&self.r, d),
                r,
            },
        }
    }
    /// `f` (world coordinates) in the item's coordinates.
    pub fn feature_to_local(&self, f: &Feature3) -> Feature3 {
        let rt = transpose(&self.r);
        match *f {
            Feature3::Point { p } => Feature3::Point { p: self.to_local(p) },
            Feature3::Line { p, q } => Feature3::Line {
                p: self.to_local(p),
                q: self.to_local(q),
            },
            Feature3::Plane { p, n } => Feature3::Plane {
                p: self.to_local(p),
                n: apply(&rt, n),
            },
            Feature3::Cylinder { p, d, r } => Feature3::Cylinder {
                p: self.to_local(p),
                d: apply(&rt, d),
                r,
            },
        }
    }
}

// ---------------------------------------------------------------- tools and their state

/// A measurement tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasureKind {
    Distance,
    Angle,
    Diameter,
}

/// The tool of a 3D view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Tool3 {
    #[default]
    Select,
    Move,
    Rotate,
    Measure(MeasureKind),
    Mate(MateKind),
}

impl Tool3 {
    pub fn name(self) -> &'static str {
        match self {
            Tool3::Select => "Select",
            Tool3::Move => "Move",
            Tool3::Rotate => "Rotate",
            Tool3::Measure(MeasureKind::Distance) => "Measure Distance",
            Tool3::Measure(MeasureKind::Angle) => "Measure Angle",
            Tool3::Measure(MeasureKind::Diameter) => "Measure Diameter",
            Tool3::Mate(k) => mate_name(k),
        }
    }
    /// What the status line asks for while the tool waits for picks (`have` picks made).
    pub fn prompt(self, have: usize) -> &'static str {
        match (self, have) {
            (Tool3::Select, _) => "Click an item to select it; drag to orbit, right-drag to pan, wheel to zoom",
            (Tool3::Move, _) => "Drag an arrow or a plane square (Shift: 1 mm, Ctrl: 0.1 mm), or the item, or type the distances",
            (Tool3::Rotate, _) => "Drag a ring to turn the item (Shift: 5°, Ctrl: 1°), or type the angles",
            (Tool3::Measure(MeasureKind::Diameter), 0) => "Pick a cylindrical face, or the first of three points on a circle",
            (Tool3::Measure(MeasureKind::Diameter), _) => "Pick the next point on the circle",
            (Tool3::Measure(_), 0) | (Tool3::Mate(_), 0) => "Pick the first vertex, edge or face",
            (Tool3::Measure(_), _) => "Pick the second vertex, edge or face",
            (Tool3::Mate(_), _) => "Pick a vertex, edge or face of the item to move",
        }
    }
}

pub fn mate_name(k: MateKind) -> &'static str {
    match k {
        MateKind::Coincident => "Coincident",
        MateKind::Parallel => "Parallel",
        MateKind::Perpendicular => "Perpendicular",
        MateKind::Concentric => "Concentric",
        MateKind::Distance => "Distance",
        MateKind::Angle => "Angle",
    }
}

pub const MATE_KINDS: [MateKind; 6] = [
    MateKind::Coincident,
    MateKind::Parallel,
    MateKind::Perpendicular,
    MateKind::Concentric,
    MateKind::Distance,
    MateKind::Angle,
];

/// A feature picked in the view: the item it is on and the feature in world coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pick {
    pub item: usize,
    pub world: Feature3,
}

/// A measurement shown on the canvas: its text, drawn at the middle of the segment `a`-`b`
/// (a dimension line between the measured features; `a == b` for a value without a line).
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    pub label: String,
    pub a: V3,
    pub b: V3,
}

/// State of the 3D tools of one view.
#[derive(Clone, Debug, Default)]
pub struct ToolState {
    pub tool: Tool3,
    /// The selected item.
    pub sel: Option<usize>,
    /// Picks of the measurement or mate being made.
    pub picks: Vec<Pick>,
    /// Measurements on the canvas (cleared by Clear Measurements or Esc with no pick pending).
    pub results: Vec<Measurement>,
    /// Feature under the pointer (drawn as a hint while a picking tool is on).
    pub hover: Option<Feature3>,
    /// Typed values of Move (mm) and Rotate (degrees) about x, y, z.
    pub typed: [f64; 3],
    /// Axis that Move and Rotate drag along / about (0 x, 1 y, 2 z; None = free move in the view plane).
    pub axis: Option<usize>,
    /// Value of the next Distance (mm) or Angle (degrees) mate.
    pub mate_value: f64,
    /// Last message of a tool (a mate that could not be solved, say).
    pub message: String,
}

impl ToolState {
    /// Switches tool; picks of the old tool are dropped.
    pub fn set_tool(&mut self, t: Tool3) {
        if self.tool != t {
            self.picks.clear();
            self.message.clear();
        }
        self.tool = t;
    }
    /// Esc: drops the pending picks first, then the measurements, then goes back to Select.
    /// Returns false when there was nothing to end.
    pub fn escape(&mut self) -> bool {
        if !self.picks.is_empty() {
            self.picks.clear();
        } else if self.tool != Tool3::Select {
            self.tool = Tool3::Select;
        } else if !self.results.is_empty() {
            self.results.clear();
        } else {
            return false;
        }
        true
    }
    /// The item at `i` was removed: indices above it move down.
    pub fn item_removed(&mut self, i: usize) {
        self.sel = match self.sel {
            Some(s) if s == i => None,
            Some(s) if s > i => Some(s - 1),
            s => s,
        };
        self.picks.clear();
    }
    /// Adds pick `p` for the measurement tool `k`; returns the measurement once enough picks are in.
    pub fn add_measure_pick(&mut self, k: MeasureKind, p: Pick) -> Option<Measurement> {
        self.picks.push(p);
        let m = match k {
            MeasureKind::Diameter => {
                if let [Pick {
                    world: Feature3::Cylinder { p, d, r },
                    ..
                }] = self.picks.as_slice()
                {
                    let e = add(*p, mul(any_perp(*d), *r));
                    Some(Measurement {
                        label: format!("Ø {:.3} mm", 2.0 * r),
                        a: e,
                        b: e,
                    })
                } else if self.picks.len() == 3 {
                    let pts: Vec<V3> = self.picks.iter().map(|p| feature_point(&p.world)).collect();
                    match circle_3(pts[0], pts[1], pts[2]) {
                        Some((c, r)) => Some(Measurement {
                            label: format!("Ø {:.3} mm", 2.0 * r),
                            a: c,
                            b: c,
                        }),
                        None => {
                            self.message = "The three points are on one line".into();
                            self.picks.clear();
                            return None;
                        }
                    }
                } else {
                    None
                }
            }
            MeasureKind::Distance | MeasureKind::Angle if self.picks.len() == 2 => {
                let (a, b) = (self.picks[0].world, self.picks[1].world);
                if k == MeasureKind::Distance {
                    let (d, pa, pb) = distance(&a, &b);
                    Some(Measurement {
                        label: format!("{d:.3} mm"),
                        a: pa,
                        b: pb,
                    })
                } else {
                    match angle_deg(&a, &b) {
                        Some(g) => {
                            let (pa, pb) = (feature_point(&a), feature_point(&b));
                            Some(Measurement {
                                label: format!("{g:.2}°"),
                                a: pa,
                                b: pb,
                            })
                        }
                        None => {
                            self.message = "An angle needs two edges, faces or axes (not a vertex)".into();
                            self.picks.clear();
                            return None;
                        }
                    }
                }
            }
            _ => None,
        };
        if m.is_some() {
            self.picks.clear();
            self.message.clear();
        }
        if let Some(m) = &m {
            self.results.push(m.clone());
        }
        m
    }
}

// ---------------------------------------------------------------- picking

/// Möller–Trumbore ray / triangle test; the distance along unit `d` when hit in front of `o`.
pub fn hit_triangle(o: V3, d: V3, a: V3, b: V3, c: V3) -> Option<f32> {
    let (e1, e2) = (sub(b, a), sub(c, a));
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t > 1e-6).then_some(t)
}

/// A triangle hit by a ray: the mesh, the triangle (index of its first index) and the hit point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub mesh: usize,
    pub tri: usize,
    pub point: V3,
    pub dist: f32,
}

/// The nearest triangle of `meshes` hit by the ray `o` + t·`d` (unit `d`); meshes for which
/// `skip(i)` is true are left out.
pub fn ray_hit(meshes: &[&Mesh], o: V3, d: V3, skip: &dyn Fn(usize) -> bool) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for (mi, m) in meshes.iter().enumerate() {
        if skip(mi) {
            continue;
        }
        for (ti, t) in m.indices.chunks(3).enumerate().filter(|(_, t)| t.len() == 3) {
            let (a, b, c) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
            if let Some(dist) = hit_triangle(o, d, a, b, c) {
                if best.is_none_or(|h| dist < h.dist) {
                    best = Some(Hit {
                        mesh: mi,
                        tri: ti * 3,
                        point: add(o, mul(d, dist)),
                        dist,
                    });
                }
            }
        }
    }
    best
}

/// Whether the ray `o` + t·`d` (t >= 0) passes through the box `lo`-`hi` grown by `pad` (slab test).
pub fn ray_meets_box(o: V3, d: V3, lo: V3, hi: V3, pad: f32) -> bool {
    let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
    for k in 0..3 {
        let (a, b) = (lo[k] - pad, hi[k] + pad);
        if d[k].abs() < 1e-12 {
            if o[k] < a || o[k] > b {
                return false;
            }
            continue;
        }
        let (mut s0, mut s1) = ((a - o[k]) / d[k], (b - o[k]) / d[k]);
        if s0 > s1 {
            std::mem::swap(&mut s0, &mut s1);
        }
        t0 = t0.max(s0);
        t1 = t1.min(s1);
        if t0 > t1 {
            return false;
        }
    }
    true
}

/// `ray_hit` over meshes kept in their item's own coordinates: mesh `i` is placed by `places[i]`, and
/// its box `bounds[i]` (item coordinates) skips the meshes the ray misses. The hit point is in world
/// coordinates; the distances are the same as for the placed meshes (the placements are rigid).
pub fn ray_hit_placed(meshes: &[&Mesh], places: &[Place], bounds: &[(V3, V3)], o: V3, d: V3, skip: &dyn Fn(usize) -> bool) -> Option<Hit> {
    let mut best: Option<Hit> = None;
    for (mi, m) in meshes.iter().enumerate() {
        if skip(mi) {
            continue;
        }
        let place = places.get(mi).copied().unwrap_or(Place {
            r: rotation([0.0; 3]),
            t: [0.0; 3],
        });
        let (lo_, ld) = (place.to_local(o), apply(&transpose(&place.r), d));
        if let Some((lo, hi)) = bounds.get(mi) {
            if !ray_meets_box(lo_, ld, *lo, *hi, 1e-3) {
                continue;
            }
        }
        if let Some(h) = ray_hit(&[*m], lo_, ld, &|_| false) {
            if best.is_none_or(|b| h.dist < b.dist) {
                best = Some(Hit {
                    mesh: mi,
                    tri: h.tri,
                    point: add(o, mul(d, h.dist)),
                    dist: h.dist,
                });
            }
        }
    }
    best
}

fn tri(m: &Mesh, t: usize) -> [V3; 3] {
    [
        m.positions[m.indices[t] as usize],
        m.positions[m.indices[t + 1] as usize],
        m.positions[m.indices[t + 2] as usize],
    ]
}

fn tri_normal(t: &[V3; 3]) -> V3 {
    norm(cross(sub(t[1], t[0]), sub(t[2], t[0])))
}

/// Distance from `p` to the segment `a`-`b`.
fn seg_dist(p: V3, a: V3, b: V3) -> f32 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 < 1e-12 { 0.0 } else { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) };
    len(sub(p, add(a, mul(ab, t))))
}

/// The feature at hit point `hit` of triangle `t` of mesh `m`: a vertex within `tol` (mm), else an
/// edge within `tol`, else the face (plane or cylinder, see the module notes).
pub fn feature_at(m: &Mesh, t: usize, hit: V3, tol: f32) -> Feature3 {
    feature_at_tri(m, t, hit, tol).unwrap_or_else(|| face_at(m, t, hit))
}

/// The vertex or edge of triangle `t` within `tol` of `hit`, or None (no face search: cheap enough
/// for every pointer move).
pub fn feature_at_cheap(m: &Mesh, t: usize, hit: V3, tol: f32) -> Option<Feature3> {
    feature_at_tri(m, t, hit, tol)
}

fn feature_at_tri(m: &Mesh, t: usize, hit: V3, tol: f32) -> Option<Feature3> {
    let v = tri(m, t);
    if let Some(p) = v
        .iter()
        .copied()
        .filter(|p| len(sub(*p, hit)) <= tol)
        .min_by(|a, b| len(sub(*a, hit)).total_cmp(&len(sub(*b, hit))))
    {
        return Some(Feature3::Point { p });
    }
    let edges = [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])];
    edges
        .iter()
        .copied()
        .filter(|(a, b)| seg_dist(hit, *a, *b) <= tol)
        .min_by(|a, b| seg_dist(hit, a.0, a.1).total_cmp(&seg_dist(hit, b.0, b.1)))
        .map(|(p, q)| Feature3::Line { p, q })
}

/// Key of a vertex position for welding (the meshes repeat corner vertices per face).
fn weld_key(p: V3) -> [i64; 3] {
    p.map(|v| (v as f64 * 1e4).round() as i64)
}

/// The face of mesh `m` that triangle `t` belongs to: a plane, or a cylinder when the smooth region
/// around it is curved about one axis.
pub fn face_at(m: &Mesh, t: usize, hit: V3) -> Feature3 {
    let n0 = tri_normal(&tri(m, t));
    let plane = Feature3::Plane { p: hit, n: n0 };
    // Edges (welded vertex pairs) -> triangles.
    let mut edge_tris: HashMap<([i64; 3], [i64; 3]), Vec<usize>> = HashMap::new();
    let ntri = m.indices.len() / 3;
    if ntri > 400_000 {
        return plane;
    }
    for k in 0..ntri {
        let v = tri(m, k * 3).map(weld_key);
        for (a, b) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])] {
            let key = if a < b { (a, b) } else { (b, a) };
            edge_tris.entry(key).or_default().push(k);
        }
    }
    // Flood over smooth neighbours (normals within 30° of each other).
    let smooth = 30f32.to_radians().cos();
    let mut seen = vec![false; ntri];
    let start = t / 3;
    seen[start] = true;
    let mut stack = vec![start];
    let mut region = vec![];
    while let Some(k) = stack.pop() {
        region.push(k);
        if region.len() > 50_000 {
            break;
        }
        let tv = tri(m, k * 3);
        let nk = tri_normal(&tv);
        let v = tv.map(weld_key);
        for (a, b) in [(v[0], v[1]), (v[1], v[2]), (v[2], v[0])] {
            let key = if a < b { (a, b) } else { (b, a) };
            for &j in edge_tris.get(&key).into_iter().flatten() {
                if !seen[j] && dot(tri_normal(&tri(m, j * 3)), nk) >= smooth {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    let normals: Vec<V3> = region.iter().map(|k| tri_normal(&tri(m, k * 3))).collect();
    let flat = 2f32.to_radians().cos();
    if normals.iter().all(|n| dot(*n, n0) >= flat) {
        return plane;
    }
    // Curved: the axis is across the normal most unlike n0 and n0; every normal must be across it.
    // (Largest cross product: on a full cylinder the most unlike normal is the opposite one.)
    let far = normals
        .iter()
        .copied()
        .max_by(|a, b| len(cross(*a, n0)).total_cmp(&len(cross(*b, n0))))
        .unwrap_or(n0);
    let axis = norm(cross(n0, far));
    if len(cross(n0, far)) < 1e-4 || normals.iter().any(|n| dot(*n, axis).abs() > 0.1) {
        return plane;
    }
    // Circle fit (Kåsa) of the region's points in the plane across the axis.
    let (u, w) = (any_perp(axis), cross(axis, any_perp(axis)));
    let mut pts: Vec<V3> = region.iter().flat_map(|k| tri(m, k * 3)).collect();
    pts.dedup();
    let o = pts[0];
    let xy: Vec<(f64, f64)> = pts.iter().map(|p| (dot(sub(*p, o), u) as f64, dot(sub(*p, o), w) as f64)).collect();
    let Some((cx, cy, r)) = fit_circle(&xy) else { return plane };
    let c = add(o, add(mul(u, cx as f32), mul(w, cy as f32)));
    // The axis point nearest the hit point, so the feature sits where it was picked.
    let c = add(c, mul(axis, dot(sub(hit, c), axis)));
    Feature3::Cylinder { p: c, d: axis, r: r as f32 }
}

/// Least-squares circle through 2D points: centre and radius (None for fewer than 3 or collinear points).
pub fn fit_circle(pts: &[(f64, f64)]) -> Option<(f64, f64, f64)> {
    if pts.len() < 3 {
        return None;
    }
    // Solve [x y 1]·[a b c] = x² + y² in least squares; centre (a/2, b/2), r² = c + a²/4 + b²/4.
    let mut m = [[0f64; 3]; 3];
    let mut rhs = [0f64; 3];
    for &(x, y) in pts {
        let row = [x, y, 1.0];
        let z = x * x + y * y;
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += row[i] * row[j];
            }
            rhs[i] += row[i] * z;
        }
    }
    let s = solve3(m, rhs)?;
    let (cx, cy) = (s[0] / 2.0, s[1] / 2.0);
    let r2 = s[2] + cx * cx + cy * cy;
    (r2 > 0.0).then(|| (cx, cy, r2.sqrt()))
}

fn solve3(m: [[f64; 3]; 3], r: [f64; 3]) -> Option<[f64; 3]> {
    let det = |m: &[[f64; 3]; 3]| {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    };
    let d = det(&m);
    if d.abs() < 1e-12 {
        return None;
    }
    let mut out = [0.0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let mut mk = m;
        for i in 0..3 {
            mk[i][k] = r[i];
        }
        *o = det(&mk) / d;
    }
    Some(out)
}

/// Circle through three points: centre and radius (None when they are on one line).
pub fn circle_3(a: V3, b: V3, c: V3) -> Option<(V3, f32)> {
    let (ab, ac) = (sub(b, a), sub(c, a));
    let n = cross(ab, ac);
    let n2 = dot(n, n);
    if n2 < 1e-12 {
        return None;
    }
    let to_c = mul(add(mul(cross(n, ab), dot(ac, ac)), mul(cross(ac, n), dot(ab, ab))), 0.5 / n2);
    Some((add(a, to_c), len(to_c)))
}

// ---------------------------------------------------------------- measurements

/// A point of a feature: the vertex, the middle of an edge, the face point, the axis point.
pub fn feature_point(f: &Feature3) -> V3 {
    match *f {
        Feature3::Point { p } | Feature3::Plane { p, .. } | Feature3::Cylinder { p, .. } => p,
        Feature3::Line { p, q } => mul(add(p, q), 0.5),
    }
}

/// The direction of a feature: an edge's direction, a face's normal, a cylinder's axis (None for a vertex).
pub fn feature_dir(f: &Feature3) -> Option<V3> {
    match *f {
        Feature3::Point { .. } => None,
        Feature3::Line { p, q } => Some(norm(sub(q, p))),
        Feature3::Plane { n, .. } => Some(norm(n)),
        Feature3::Cylinder { d, .. } => Some(norm(d)),
    }
}

/// Nearest point to `x` on the infinite line through `p` along unit `d`.
fn on_line(x: V3, p: V3, d: V3) -> V3 {
    add(p, mul(d, dot(sub(x, p), d)))
}

/// Distance between two features and the two points it is measured between. Edges and axes count
/// as infinite lines, faces as infinite planes; two planes or a line and a plane that are not
/// parallel are measured from the second feature's point to the first.
pub fn distance(a: &Feature3, b: &Feature3) -> (f32, V3, V3) {
    use Feature3::*;
    let line = |f: &Feature3| match *f {
        Line { p, q } => Some((p, norm(sub(q, p)))),
        Cylinder { p, d, .. } => Some((p, norm(d))),
        _ => None,
    };
    let out = |pa: V3, pb: V3| (len(sub(pb, pa)), pa, pb);
    match (a, b) {
        (Point { p }, Point { p: q }) => out(*p, *q),
        (Plane { p, n }, other) => {
            let x = feature_point(other);
            let n = norm(*n);
            out(sub(x, mul(n, dot(sub(x, *p), n))), x)
        }
        (other, Plane { p, n }) => {
            let x = feature_point(other);
            let n = norm(*n);
            out(x, sub(x, mul(n, dot(sub(x, *p), n))))
        }
        _ => match (line(a), line(b)) {
            (Some((p, d)), Some((q, e))) => {
                let w = sub(p, q);
                let (dd, de, ee) = (dot(d, d), dot(d, e), dot(e, e));
                let den = dd * ee - de * de;
                if den.abs() < 1e-8 {
                    // Parallel: the foot of q on line a.
                    out(on_line(q, p, d), q)
                } else {
                    let s = (de * dot(e, w) - ee * dot(d, w)) / den;
                    let t = (dd * dot(e, w) - de * dot(d, w)) / den;
                    out(add(p, mul(d, s)), add(q, mul(e, t)))
                }
            }
            (Some((p, d)), None) => {
                let x = feature_point(b);
                out(on_line(x, p, d), x)
            }
            (None, Some((q, e))) => {
                let x = feature_point(a);
                out(x, on_line(x, q, e))
            }
            (None, None) => out(feature_point(a), feature_point(b)),
        },
    }
}

/// Angle (degrees, 0..90) between the directions of two features; None when one is a vertex.
pub fn angle_deg(a: &Feature3, b: &Feature3) -> Option<f32> {
    let (d, e) = (feature_dir(a)?, feature_dir(b)?);
    // An edge against a face: the angle to the face (90° minus the angle to its normal).
    let c = dot(d, e).abs().clamp(0.0, 1.0);
    let g = c.acos().to_degrees();
    let mixed = matches!(a, Feature3::Plane { .. }) != matches!(b, Feature3::Plane { .. });
    Some(if mixed { 90.0 - g } else { g })
}

// ---------------------------------------------------------------- mates

/// Moves the placement `mv` (of the item whose feature `fb` is, in that item's coordinates) so the
/// mate of `kind` with the fixed world feature `fa` holds. `value` is the distance (mm) or angle
/// (degrees). Errors name a pair of features the mate cannot join.
pub fn solve_pair(kind: MateKind, fa: &Feature3, fb_local: &Feature3, mv: &mut Place, value: f64) -> Result<(), String> {
    use Feature3::*;
    let fb = mv.feature_to_world(fb_local);
    let is_dir = |f: &Feature3| !matches!(f, Point { .. });
    match kind {
        MateKind::Parallel | MateKind::Perpendicular | MateKind::Angle => {
            if !is_dir(fa) || !is_dir(&fb) {
                return Err(format!("{} needs two edges, faces or axes", mate_name(kind)));
            }
            let (da, db) = (feature_dir(fa).unwrap_or_default(), feature_dir(&fb).unwrap_or_default());
            let target = match kind {
                MateKind::Parallel => {
                    if dot(da, db) < 0.0 {
                        mul(da, -1.0)
                    } else {
                        da
                    }
                }
                MateKind::Perpendicular => {
                    let t = sub(db, mul(da, dot(db, da)));
                    if len(t) < 1e-6 {
                        any_perp(da)
                    } else {
                        norm(t)
                    }
                }
                _ => {
                    let k = cross(da, db);
                    let k = if len(k) < 1e-6 { any_perp(da) } else { norm(k) };
                    apply(&axis_angle(k, (value as f32).to_radians()), da)
                }
            };
            mv.rotate_about(&rotation_between(db, target), feature_point(&fb));
            Ok(())
        }
        MateKind::Concentric => {
            let axis = |f: &Feature3| match *f {
                Cylinder { p, d, .. } => Some((p, norm(d))),
                Line { p, q } => Some((p, norm(sub(q, p)))),
                _ => None,
            };
            let (Some((pa, da)), Some((pb, db))) = (axis(fa), axis(&fb)) else {
                return Err("Concentric needs two cylindrical faces or edges".into());
            };
            let target = if dot(da, db) < 0.0 { mul(da, -1.0) } else { da };
            mv.rotate_about(&rotation_between(db, target), pb);
            let pb = feature_point(&mv.feature_to_world(fb_local));
            mv.translate(sub(on_line(pb, pa, da), pb));
            Ok(())
        }
        MateKind::Coincident | MateKind::Distance => {
            let gap = if kind == MateKind::Distance { value as f32 } else { 0.0 };
            match (fa, &fb) {
                (Plane { p: pa, n: na }, Plane { n: nb, .. }) => {
                    // Faces against each other: opposite normals, then `gap` apart along the fixed normal.
                    let na = norm(*na);
                    let pb = feature_point(&fb);
                    mv.rotate_about(&rotation_between(*nb, mul(na, -1.0)), pb);
                    let pb = feature_point(&mv.feature_to_world(fb_local));
                    mv.translate(mul(na, dot(sub(*pa, pb), na) + gap));
                }
                (Plane { p: pa, n: na }, other) | (other, Plane { p: pa, n: na }) => {
                    // A point, edge or axis onto (or `gap` off) a face: lines are first turned into the plane.
                    let na = norm(*na);
                    let b_is_plane = matches!(fb, Plane { .. });
                    if let (false, Some(d)) = (b_is_plane, feature_dir(other)) {
                        let t = sub(d, mul(na, dot(d, na)));
                        if len(t) > 1e-6 {
                            mv.rotate_about(&rotation_between(d, norm(t)), feature_point(other));
                        }
                    }
                    let now = mv.feature_to_world(fb_local);
                    if b_is_plane {
                        // The moving item's face onto the fixed point or line.
                        let (pb, nb) = match now {
                            Plane { p, n } => (p, norm(n)),
                            _ => unreachable!(),
                        };
                        let x = feature_point(other);
                        mv.translate(mul(nb, dot(sub(x, pb), nb) - gap));
                    } else {
                        let x = feature_point(&now);
                        mv.translate(mul(na, dot(sub(*pa, x), na) + gap));
                    }
                }
                (Point { p: pa }, Point { p: pb }) => {
                    let d = sub(*pb, *pa);
                    let dir = if len(d) > 1e-6 { norm(d) } else { [1.0, 0.0, 0.0] };
                    mv.translate(sub(add(*pa, mul(dir, gap)), *pb));
                }
                _ => {
                    // Lines, axes and points: lines are made parallel, then the point goes onto the line.
                    let line = |f: &Feature3| match *f {
                        Line { p, q } => Some((p, norm(sub(q, p)))),
                        Cylinder { p, d, .. } => Some((p, norm(d))),
                        _ => None,
                    };
                    if let (Some((_, da)), Some((pb, db))) = (line(fa), line(&fb)) {
                        let target = if dot(da, db) < 0.0 { mul(da, -1.0) } else { da };
                        mv.rotate_about(&rotation_between(db, target), pb);
                    }
                    let now = mv.feature_to_world(fb_local);
                    let x = feature_point(&now);
                    let goal = match line(fa) {
                        Some((pa, da)) => on_line(x, pa, da),
                        None => match line(&now) {
                            // A fixed point and a moving line: the line goes through the point.
                            Some((pb, db)) => sub(x, sub(on_line(feature_point(fa), pb, db), feature_point(fa))),
                            None => feature_point(fa),
                        },
                    };
                    let d = sub(goal, x);
                    let dir = if len(d) > 1e-6 {
                        norm(d)
                    } else {
                        any_perp(feature_dir(&now).unwrap_or([0.0, 0.0, 1.0]))
                    };
                    mv.translate(add(d, mul(dir, -gap)));
                }
            }
            Ok(())
        }
    }
}

/// Solves `mate` on `items`: item `b` moves, or `a` when `b` is locked. Both locked is an error.
pub fn solve_mate(items: &mut [AssemblyItem], mate: &Mate) -> Result<(), String> {
    let (ia, ib) = (mate.a.item, mate.b.item);
    if ia >= items.len() || ib >= items.len() {
        return Err("The mate names an item that is not in the assembly".into());
    }
    if ia == ib {
        return Err("A mate joins two different items".into());
    }
    let (fixed, moving) = if !items[ib].locked {
        (mate.a, mate.b)
    } else if !items[ia].locked {
        (mate.b, mate.a)
    } else {
        return Err(format!("{} and {} are both locked", items[ia].name, items[ib].name));
    };
    let fa = Place::of(&items[fixed.item]).feature_to_world(&fixed.feature);
    let mut mv = Place::of(&items[moving.item]);
    solve_pair(mate.kind, &fa, &moving.feature, &mut mv, mate.value)?;
    mv.store(&mut items[moving.item]);
    Ok(())
}

/// Solves every mate in order, a few passes so mates that share an item settle. Returns the
/// messages of the mates that could not be solved.
pub fn solve_all(items: &mut [AssemblyItem], mates: &[Mate]) -> Vec<String> {
    let mut errs = vec![];
    for pass in 0..4 {
        for (i, m) in mates.iter().enumerate() {
            if let Err(e) = solve_mate(items, m) {
                if pass == 0 {
                    errs.push(format!("Mate {}: {e}", i + 1));
                }
            }
        }
    }
    errs
}

/// Mates after item `i` was removed: the mates of that item are dropped, higher indices move down.
pub fn mates_after_remove(mates: &[Mate], i: usize) -> Vec<Mate> {
    mates
        .iter()
        .filter(|m| m.a.item != i && m.b.item != i)
        .map(|m| {
            let mut m = *m;
            for r in [&mut m.a, &mut m.b] {
                if r.item > i {
                    r.item -= 1;
                }
            }
            m
        })
        .collect()
}

// ---------------------------------------------------------------- boxes

/// The 12 edges of a box given by its 8 corners (`box_corners` order).
pub const BOX_EDGES: [(usize, usize); 12] = [(0, 1), (1, 3), (3, 2), (2, 0), (4, 5), (5, 7), (7, 6), (6, 4), (0, 4), (1, 5), (2, 6), (3, 7)];

/// Corners of the box around the points of `meshes` in the item's own axes (`place`): the box
/// turns with the item. None when there is no point.
pub fn item_box<'a>(meshes: impl Iterator<Item = &'a Mesh>, place: &Place) -> Option<[V3; 8]> {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut any = false;
    for m in meshes {
        for p in &m.positions {
            let l = place.to_local(*p);
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(l[k]);
            }
            any = true;
        }
    }
    if !any {
        return None;
    }
    let c = |i: usize| {
        place.to_world([
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ])
    };
    Some([c(0), c(1), c(2), c(3), c(4), c(5), c(6), c(7)])
}

/// `item_box` from the boxes of the item's meshes in its own coordinates (no pass over the vertices):
/// the corners of their union, placed by `place`.
pub fn item_box_local(bounds: impl Iterator<Item = (V3, V3)>, place: &Place) -> Option<[V3; 8]> {
    let mut lo = [f32::MAX; 3];
    let mut hi = [f32::MIN; 3];
    let mut any = false;
    for (a, b) in bounds {
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(b[k]);
        }
        any = true;
    }
    if !any {
        return None;
    }
    let c = |i: usize| {
        place.to_world([
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ])
    };
    Some([c(0), c(1), c(2), c(3), c(4), c(5), c(6), c(7)])
}

/// Centre of a box.
pub fn box_center(b: &[V3; 8]) -> V3 {
    mul(add(b[0], b[7]), 0.5)
}

/// A box mesh for the tests of other modules (see `tests::cube`).
#[cfg(any(test, feature = "test-support"))]
pub fn tests_cube(lo: V3, hi: V3) -> Mesh {
    tests::cube(lo, hi)
}

#[cfg(any(test, feature = "test-support"))]
pub mod tests {
    use super::*;
    #[cfg(test)]
    use crate::model::AssemblySource;
    #[cfg(test)]
    use crate::model::MateRef;

    #[cfg(test)]
    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[cfg(test)]
    fn close3(a: V3, b: V3) -> bool {
        len(sub(a, b)) < 1e-3
    }

    /// Axis-aligned box from `lo` to `hi`, two triangles per face, outward winding.
    pub fn cube(lo: V3, hi: V3) -> Mesh {
        let c = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        let faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let mut m = Mesh {
            positions: vec![],
            normals: vec![],
            indices: vec![],
            color: [200; 4],
        };
        for f in faces {
            let base = m.positions.len() as u32;
            for k in f {
                m.positions.push(c(k));
                m.normals.push([0.0; 3]);
            }
            m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    #[cfg(test)]
    /// Cylinder about z: radius `r`, from z0 to z1, `n` facets (side only).
    fn cylinder(r: f32, z0: f32, z1: f32, n: usize) -> Mesh {
        let mut m = Mesh {
            positions: vec![],
            normals: vec![],
            indices: vec![],
            color: [200; 4],
        };
        for i in 0..n {
            let a = |k: usize| (k as f32 / n as f32) * std::f32::consts::TAU;
            let (a0, a1) = (a(i), a(i + 1));
            let p = |ang: f32, z: f32| [r * ang.cos(), r * ang.sin(), z];
            let base = m.positions.len() as u32;
            m.positions.extend([p(a0, z0), p(a1, z0), p(a1, z1), p(a0, z1)]);
            m.normals.extend([[0.0; 3]; 4]);
            m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        m
    }

    #[cfg(test)]
    fn item(name: &str) -> AssemblyItem {
        crate::project::assembly_ops::new_item(name, AssemblySource::Model { path: format!("{name}.stl") })
    }

    #[test]
    fn euler_angles_round_trip() {
        for r in [[0.0, 0.0, 0.0], [10.0, 20.0, 30.0], [-45.0, 30.0, 170.0], [90.0, 0.0, 0.0], [0.0, 0.0, -90.0]] {
            let m = rotation(r);
            let back = rotation(euler_deg(&m));
            for i in 0..3 {
                for j in 0..3 {
                    assert!(close(m[i][j], back[i][j]), "{r:?}");
                }
            }
        }
    }

    #[test]
    fn rotation_between_maps_u_onto_v() {
        for (u, v) in [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, 0.0, 1.0], [0.0, 0.0, -1.0]),
            ([1.0, 1.0, 0.0], [0.0, 0.3, 1.0]),
        ] {
            assert!(close3(apply(&rotation_between(u, v), norm(u)), norm(v)));
        }
    }

    #[test]
    fn ray_hit_and_features_on_a_cube() {
        let m = cube([0.0; 3], [10.0, 10.0, 10.0]);
        let h = ray_hit(&[&m], [3.0, 4.0, 50.0], [0.0, 0.0, -1.0], &|_| false).unwrap();
        assert!(close3(h.point, [3.0, 4.0, 10.0]));
        // The top face is a plane with +z normal.
        match feature_at(&m, h.tri, h.point, 0.2) {
            Feature3::Plane { n, .. } => assert!(close3(n, [0.0, 0.0, 1.0])),
            f => panic!("{f:?}"),
        }
        // Near a corner: the vertex; near an edge: the edge.
        let h = ray_hit(&[&m], [9.9, 9.95, 50.0], [0.0, 0.0, -1.0], &|_| false).unwrap();
        assert!(matches!(feature_at(&m, h.tri, h.point, 0.2), Feature3::Point { p } if close3(p, [10.0, 10.0, 10.0])));
        let h = ray_hit(&[&m], [5.0, 9.95, 50.0], [0.0, 0.0, -1.0], &|_| false).unwrap();
        assert!(matches!(feature_at(&m, h.tri, h.point, 0.2), Feature3::Line { .. }));
        // Skipped meshes are not hit.
        assert!(ray_hit(&[&m], [3.0, 4.0, 50.0], [0.0, 0.0, -1.0], &|_| true).is_none());
    }

    #[test]
    fn a_faceted_cylinder_is_found_with_its_axis_and_radius() {
        let m = cylinder(3.0, 0.0, 8.0, 48);
        let h = ray_hit(&[&m], [20.0, 0.1, 4.0], [-1.0, 0.0, 0.0], &|_| false).unwrap();
        match face_at(&m, h.tri, h.point) {
            Feature3::Cylinder { p, d, r } => {
                assert!(dot(d, [0.0, 0.0, 1.0]).abs() > 0.999, "{d:?}");
                assert!((r - 3.0).abs() < 0.05, "{r}");
                assert!(p[0].abs() < 0.05 && p[1].abs() < 0.05, "{p:?}");
            }
            f => panic!("{f:?}"),
        }
    }

    #[test]
    fn distances_between_features() {
        let top = Feature3::Plane {
            p: [0.0, 0.0, 10.0],
            n: [0.0, 0.0, 1.0],
        };
        let bottom = Feature3::Plane {
            p: [5.0, 5.0, 0.0],
            n: [0.0, 0.0, -1.0],
        };
        assert!(close(distance(&top, &bottom).0, 10.0));
        let pt = Feature3::Point { p: [1.0, 2.0, 3.0] };
        assert!(close(distance(&pt, &Feature3::Point { p: [4.0, 6.0, 3.0] }).0, 5.0));
        assert!(close(distance(&pt, &top).0, 7.0));
        assert!(close(distance(&top, &pt).0, 7.0));
        let l1 = Feature3::Line {
            p: [0.0, 0.0, 0.0],
            q: [10.0, 0.0, 0.0],
        };
        let l2 = Feature3::Line {
            p: [0.0, 3.0, 4.0],
            q: [10.0, 3.0, 4.0],
        };
        assert!(close(distance(&l1, &l2).0, 5.0));
        let skew = Feature3::Line {
            p: [0.0, 0.0, 2.0],
            q: [0.0, 10.0, 2.0],
        };
        assert!(close(distance(&l1, &skew).0, 2.0));
        assert!(close(angle_deg(&l1, &skew).unwrap(), 90.0));
        assert!(close(angle_deg(&top, &bottom).unwrap(), 0.0));
        assert!(close(angle_deg(&l1, &top).unwrap(), 0.0), "an edge lying along a face is at 0°");
        assert!(angle_deg(&pt, &top).is_none());
    }

    #[test]
    fn diameter_from_a_cylinder_or_three_points() {
        let mut st = ToolState::default();
        let m = st
            .add_measure_pick(
                MeasureKind::Diameter,
                Pick {
                    item: 0,
                    world: Feature3::Cylinder {
                        p: [0.0; 3],
                        d: [0.0, 0.0, 1.0],
                        r: 2.5,
                    },
                },
            )
            .unwrap();
        assert_eq!(m.label, "Ø 5.000 mm");
        for p in [[4.0, 0.0, 0.0], [0.0, 4.0, 0.0]] {
            assert!(st
                .add_measure_pick(
                    MeasureKind::Diameter,
                    Pick {
                        item: 0,
                        world: Feature3::Point { p }
                    }
                )
                .is_none());
        }
        let m = st
            .add_measure_pick(
                MeasureKind::Diameter,
                Pick {
                    item: 0,
                    world: Feature3::Point { p: [-4.0, 0.0, 0.0] },
                },
            )
            .unwrap();
        assert_eq!(m.label, "Ø 8.000 mm");
        assert_eq!(st.results.len(), 2);
        assert!(st.escape() && st.results.is_empty(), "Esc clears the measurements when no pick is pending");
    }

    #[test]
    fn coincident_faces_put_the_moving_box_on_top() {
        let mut items = vec![item("Base"), item("Lid")];
        items[1].offset = [Nm::from_mm(30.0), Nm::from_mm(5.0), Nm::from_mm(-7.0)];
        items[1].rot_deg = [0.0, 90.0, 0.0];
        // Top face of the base (z = 10) and the bottom face of the lid (its local z = 0, normal -z).
        let mate = Mate {
            kind: MateKind::Coincident,
            a: MateRef {
                item: 0,
                feature: Feature3::Plane {
                    p: [0.0, 0.0, 10.0],
                    n: [0.0, 0.0, 1.0],
                },
            },
            b: MateRef {
                item: 1,
                feature: Feature3::Plane {
                    p: [0.0, 0.0, 0.0],
                    n: [0.0, 0.0, -1.0],
                },
            },
            value: 0.0,
        };
        solve_mate(&mut items, &mate).unwrap();
        let place = Place::of(&items[1]);
        let f = place.feature_to_world(&mate.b.feature);
        let Feature3::Plane { p, n } = f else { panic!() };
        assert!(close3(norm(n), [0.0, 0.0, -1.0]), "{n:?}");
        assert!(close(p[2], 10.0), "{p:?}");
        assert_eq!(items[0].offset, [Nm::ZERO; 3], "the first item stays");
        // Distance mate: 2 mm above.
        let dist = Mate {
            kind: MateKind::Distance,
            value: 2.0,
            ..mate
        };
        solve_mate(&mut items, &dist).unwrap();
        let Feature3::Plane { p, .. } = Place::of(&items[1]).feature_to_world(&mate.b.feature) else {
            panic!()
        };
        assert!(close(p[2], 12.0), "{p:?}");
    }

    #[test]
    fn a_locked_item_stays_and_the_other_moves() {
        let mut items = vec![item("A"), item("B")];
        items[1].locked = true;
        items[0].offset[0] = Nm::from_mm(4.0);
        let mate = Mate {
            kind: MateKind::Coincident,
            a: MateRef {
                item: 0,
                feature: Feature3::Point { p: [0.0; 3] },
            },
            b: MateRef {
                item: 1,
                feature: Feature3::Point { p: [1.0, 2.0, 3.0] },
            },
            value: 0.0,
        };
        solve_mate(&mut items, &mate).unwrap();
        assert_eq!(items[1].offset, [Nm::ZERO; 3]);
        assert!(close3(Place::of(&items[0]).t, [1.0, 2.0, 3.0]));
        items[0].locked = true;
        assert!(solve_mate(&mut items, &mate).is_err());
    }

    #[test]
    fn concentric_parallel_perpendicular_and_angle() {
        let mut items = vec![item("Shaft"), item("Wheel")];
        items[1].offset = [Nm::from_mm(10.0), Nm::from_mm(10.0), Nm::ZERO];
        items[1].rot_deg = [90.0, 0.0, 0.0];
        let axis_a = Feature3::Cylinder {
            p: [0.0; 3],
            d: [0.0, 0.0, 1.0],
            r: 1.0,
        };
        let axis_b = Feature3::Cylinder {
            p: [0.0; 3],
            d: [0.0, 0.0, 1.0],
            r: 1.0,
        };
        let mate = Mate {
            kind: MateKind::Concentric,
            a: MateRef { item: 0, feature: axis_a },
            b: MateRef { item: 1, feature: axis_b },
            value: 0.0,
        };
        solve_mate(&mut items, &mate).unwrap();
        let Feature3::Cylinder { p, d, .. } = Place::of(&items[1]).feature_to_world(&axis_b) else {
            panic!()
        };
        assert!(dot(norm(d), [0.0, 0.0, 1.0]).abs() > 0.9999, "{d:?}");
        assert!(p[0].abs() < 1e-3 && p[1].abs() < 1e-3, "{p:?}");

        let ea = Feature3::Line {
            p: [0.0; 3],
            q: [1.0, 0.0, 0.0],
        };
        let eb = Feature3::Line {
            p: [0.0; 3],
            q: [0.0, 1.0, 1.0],
        };
        for (kind, value, want) in [
            (MateKind::Parallel, 0.0, 0.0),
            (MateKind::Perpendicular, 0.0, 90.0),
            (MateKind::Angle, 30.0, 30.0),
        ] {
            let m = Mate {
                kind,
                a: MateRef { item: 0, feature: ea },
                b: MateRef { item: 1, feature: eb },
                value,
            };
            solve_mate(&mut items, &m).unwrap();
            let g = angle_deg(&ea, &Place::of(&items[1]).feature_to_world(&eb)).unwrap();
            assert!((g - want).abs() < 0.05, "{kind:?}: {g}");
        }
        assert!(solve_mate(
            &mut items,
            &Mate {
                kind: MateKind::Parallel,
                a: MateRef {
                    item: 0,
                    feature: Feature3::Point { p: [0.0; 3] }
                },
                b: MateRef { item: 1, feature: eb },
                value: 0.0
            }
        )
        .is_err());
    }

    #[test]
    fn removing_an_item_drops_and_renumbers_mates() {
        let r = |item| MateRef {
            item,
            feature: Feature3::Point { p: [0.0; 3] },
        };
        let m = |a, b| Mate {
            kind: MateKind::Coincident,
            a: r(a),
            b: r(b),
            value: 0.0,
        };
        let left = mates_after_remove(&[m(0, 1), m(1, 2), m(0, 2)], 1);
        assert_eq!(left, vec![m(0, 1)]);
        let mut st = ToolState {
            sel: Some(2),
            ..Default::default()
        };
        st.item_removed(1);
        assert_eq!(st.sel, Some(1));
        st.item_removed(1);
        assert_eq!(st.sel, None);
    }

    #[test]
    fn item_box_turns_with_the_item() {
        let mut it = item("Box");
        it.rot_deg = [0.0, 0.0, 90.0];
        it.offset = [Nm::from_mm(5.0), Nm::ZERO, Nm::ZERO];
        let place = Place::of(&it);
        let mut m = cube([0.0; 3], [4.0, 2.0, 1.0]);
        for p in &mut m.positions {
            *p = place.to_world(*p);
        }
        let b = item_box(std::iter::once(&m), &place).unwrap();
        // The local x edge (4 mm long) now runs along world y.
        assert!(close(len(sub(b[1], b[0])), 4.0));
        assert!(close(sub(b[1], b[0])[1].abs(), 4.0));
        assert!(close3(box_center(&b), place.to_world([2.0, 1.0, 0.5])));
    }
}
