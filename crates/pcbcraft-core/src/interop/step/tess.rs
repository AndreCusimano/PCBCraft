//! B-rep → triangles: walks MANIFOLD_SOLID_BREP / BREP_WITH_VOIDS / FACETED_BREP /
//! SHELL_BASED_SURFACE_MODEL → shells → ADVANCED_FACE (FACE_BOUND loops of ORIENTED_EDGE / EDGE_CURVE with
//! LINE, CIRCLE, ELLIPSE, B_SPLINE_CURVE*), tessellates PLANE, CYLINDRICAL_, CONICAL_, SPHERICAL_,
//! TOROIDAL_SURFACE, SURFACE_OF_REVOLUTION / LINEAR_EXTRUSION and B-spline surfaces (via `nurbs`),
//! applies the assembly placements (REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION, MAPPED_ITEM) and the
//! colours (STYLED_ITEM → COLOUR_RGB), and the length unit (SI_UNIT / CONVERSION_BASED_UNIT → mm).
//!
//! Method per face: each edge is sampled once (adaptive, chordal tolerance), the loops are mapped into the
//! surface parameter plane (periodic angles unwrapped, holes shifted to the outer loop's period), the region
//! is triangulated (bridge holes, ear clipping) and then refined uniformly (1 → 4 splits) until the
//! chordal error of every triangle is within the tolerance. Failing faces are skipped and counted by
//! surface type; the faces are never allowed to panic the whole file.
//!
//! Clean-room: from the public descriptions of the STEP B-rep entities. No code from other programs.

use super::nurbs;
use super::p21::{self, Entity, Param, P21};
use crate::interop::Imported;
use crate::mesh3d::Mesh;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::PI;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

type V = [f64; 3];
type M4 = [[f64; 4]; 4];
type Uv = [f64; 2];

const TWO_PI: f64 = 2.0 * PI;
const GREY: [u8; 4] = [180, 180, 180, 255];
/// Refinement stops at this many triangles per face (the face is kept coarser, and counted).
const MAX_FACE_TRIS: usize = 200_000;
const MAX_PASSES: u32 = 40;
const MAX_CURVE_DEPTH: u32 = 24;
const MAX_CURVE_POINTS: usize = 20_000;
const MAX_NEST: usize = 48;
const EPS: f64 = 1e-12;

// ---------------------------------------------------------------- vectors and matrices

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: V, s: f64) -> V {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}
fn dist(a: V, b: V) -> f64 {
    len(sub(a, b))
}
fn unit(a: V) -> V {
    let l = len(a);
    if l > 1e-300 {
        mul(a, 1.0 / l)
    } else {
        a
    }
}
fn avg2(a: V, b: V) -> V {
    mul(add(a, b), 0.5)
}
fn avg3(a: V, b: V, c: V) -> V {
    mul(add(add(a, b), c), 1.0 / 3.0)
}
/// `v` made perpendicular to the unit vector `z`, normalised (zero when `v` is parallel to `z`).
fn orth(v: V, z: V) -> V {
    unit(sub(v, mul(z, dot(v, z))))
}
fn perp(z: V) -> V {
    orth(if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }, z)
}

fn m_id() -> M4 {
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]
}
fn m_mul(a: &M4, b: &M4) -> M4 {
    let mut c = [[0.0; 4]; 4];
    for (i, row) in c.iter_mut().enumerate() {
        for (j, cell) in row.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    c
}
/// Inverse of an affine matrix (rotation/scale part by cofactors, translation by -R^-1 t).
fn m_inv(m: &M4) -> M4 {
    let a = |i: usize, j: usize| m[i][j];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.abs() < 1e-300 {
        return m_id();
    }
    let mut r = [[0.0; 4]; 4];
    r[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) / det;
    r[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) / det;
    r[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) / det;
    r[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) / det;
    r[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) / det;
    r[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) / det;
    r[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) / det;
    r[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) / det;
    r[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) / det;
    let shift: [f64; 3] = std::array::from_fn(|i| -(0..3).map(|j| r[i][j] * m[j][3]).sum::<f64>());
    for (i, t) in shift.iter().enumerate() {
        r[i][3] = *t;
    }
    r[3][3] = 1.0;
    r
}
fn m_pt(m: &M4, p: V) -> V {
    std::array::from_fn(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
}
/// Normal transform with the inverse-transpose of the linear part (`inv` = `m_inv(m)`).
fn m_nrm(inv: &M4, n: V) -> V {
    unit(std::array::from_fn(|i| (0..3).map(|j| inv[j][i] * n[j]).sum()))
}

// ---------------------------------------------------------------- Part 21 access helpers

static NULL: Param = Param::Null;

fn at(ps: &[Param], i: usize) -> &Param {
    ps.get(i).unwrap_or(&NULL)
}
fn rid(p: &Param) -> Option<u64> {
    if let Param::Ref(i) = p {
        Some(*i)
    } else {
        None
    }
}
fn list(p: &Param) -> &[Param] {
    if let Param::List(v) = p {
        v
    } else {
        &[]
    }
}
fn refs_slice(items: &[Param]) -> Vec<u64> {
    items.iter().filter_map(rid).collect()
}
fn refs_of(p: &Param) -> Vec<u64> {
    refs_slice(list(p))
}
fn real(p: &Param) -> Option<f64> {
    match p {
        Param::Real(x) => Some(*x),
        Param::Int(i) => Some(*i as f64),
        Param::Typed(_, b) => real(b),
        _ => None,
    }
}
fn reals_of(p: &Param) -> Vec<f64> {
    list(p).iter().filter_map(real).collect()
}
/// `.T.` / `.TRUE.` (the enum text may or may not keep its dots).
fn flag(p: &Param) -> bool {
    matches!(p, Param::Enum(s) if matches!(s.trim_matches('.'), "T" | "TRUE"))
}
fn ent(f: &P21, id: u64) -> Result<&Entity, String> {
    f.get(id).ok_or_else(|| format!("#{id} is missing"))
}
fn has(e: &Entity, name: &str) -> bool {
    e.parts.iter().any(|p| p.0 == name)
}
/// The parameters of part `name` of a complex instance, or of the simple instance itself.
fn parts_or_params<'e>(e: &'e Entity, name: &str) -> &'e [Param] {
    match e.part(name) {
        Some(p) => p,
        None => e.params(),
    }
}
fn attr<'e>(e: &'e Entity, name: &str, i: usize) -> &'e Param {
    at(parts_or_params(e, name), i)
}
fn aref(e: &Entity, name: &str, i: usize) -> Result<u64, String> {
    rid(attr(e, name, i)).ok_or_else(|| format!("{}: attribute {i} is not a reference", e.name()))
}
fn areal(e: &Entity, name: &str, i: usize) -> Result<f64, String> {
    real(attr(e, name, i)).ok_or_else(|| format!("{}: attribute {i} is not a number", e.name()))
}
fn coords(p: &Param) -> Option<V> {
    let r = reals_of(p);
    match r.len() {
        2 => Some([r[0], r[1], 0.0]),
        n if n >= 3 => Some([r[0], r[1], r[2]]),
        _ => None,
    }
}
fn point_at(f: &P21, id: u64) -> Result<V, String> {
    let e = ent(f, id)?;
    coords(attr(e, "CARTESIAN_POINT", 1)).ok_or_else(|| format!("#{id} is not a point"))
}
fn dir_at(f: &P21, id: u64) -> Result<V, String> {
    let e = ent(f, id)?;
    let d = unit(coords(attr(e, "DIRECTION", 1)).ok_or_else(|| format!("#{id} is not a direction"))?);
    if len(d) < 0.5 {
        return Err(format!("#{id} is a zero direction"));
    }
    Ok(d)
}
fn vertex_at(f: &P21, id: u64) -> Result<V, String> {
    let e = ent(f, id)?;
    point_at(f, aref(e, "VERTEX_POINT", 1)?)
}
/// VECTOR(name, orientation, magnitude) as a vector.
fn vector_at(f: &P21, id: u64) -> Result<V, String> {
    let e = ent(f, id)?;
    let d = dir_at(f, aref(e, "VECTOR", 1)?)?;
    let m = areal(e, "VECTOR", 2)?;
    Ok(mul(d, m))
}

/// Local frame of an AXIS2_PLACEMENT_3D (origin, z = axis, x = ref direction, y = z × x).
#[derive(Clone, Copy, Debug)]
struct Frame {
    o: V,
    x: V,
    y: V,
    z: V,
}

fn frame_at(f: &P21, id: u64) -> Result<Frame, String> {
    let e = ent(f, id)?;
    let o = point_at(f, aref(e, "AXIS2_PLACEMENT_3D", 1)?)?;
    let z = match rid(attr(e, "AXIS2_PLACEMENT_3D", 2)) {
        Some(d) => dir_at(f, d)?,
        None => [0.0, 0.0, 1.0],
    };
    let x0 = match rid(attr(e, "AXIS2_PLACEMENT_3D", 3)) {
        Some(d) => dir_at(f, d)?,
        None => perp(z),
    };
    let x = orth(x0, z);
    if len(x) < 0.5 {
        return Err(format!("#{id} has a degenerate placement"));
    }
    let y = cross(z, x);
    Ok(Frame { o, x, y, z })
}
fn frame_m(fr: &Frame) -> M4 {
    [
        [fr.x[0], fr.y[0], fr.z[0], fr.o[0]],
        [fr.x[1], fr.y[1], fr.z[1], fr.o[1]],
        [fr.x[2], fr.y[2], fr.z[2], fr.o[2]],
        [0.0, 0.0, 0.0, 1.0],
    ]
}
/// AXIS1_PLACEMENT(name, location, axis): origin and unit axis.
fn axis1_at(f: &P21, id: u64) -> Result<(V, V), String> {
    let e = ent(f, id)?;
    let o = point_at(f, aref(e, "AXIS1_PLACEMENT", 1)?)?;
    let a = match rid(attr(e, "AXIS1_PLACEMENT", 2)) {
        Some(d) => dir_at(f, d)?,
        None => [0.0, 0.0, 1.0],
    };
    Ok((o, a))
}
/// ITEM_DEFINED_TRANSFORMATION(name, desc, item1, item2): maps item1's frame onto item2's frame.
fn transform_at(f: &P21, id: u64) -> Option<M4> {
    let e = ent(f, id).ok()?;
    let a = frame_at(f, aref(e, "ITEM_DEFINED_TRANSFORMATION", 2).ok()?).ok()?;
    let b = frame_at(f, aref(e, "ITEM_DEFINED_TRANSFORMATION", 3).ok()?).ok()?;
    Some(m_mul(&frame_m(&b), &m_inv(&frame_m(&a))))
}

// ---------------------------------------------------------------- curves

/// Edge and profile curves: the analytic kinds and B-splines (through `nurbs`).
#[derive(Clone)]
enum Curve {
    Line { p: V, d: V },
    Circle { f: Frame, r: f64 },
    Ellipse { f: Frame, a: f64, b: f64 },
    Bspline(nurbs::Curve),
}

impl Curve {
    fn domain(&self) -> (f64, f64) {
        match self {
            Curve::Line { .. } => (-1e5, 1e5),
            Curve::Circle { .. } | Curve::Ellipse { .. } => (0.0, TWO_PI),
            Curve::Bspline(c) => {
                let p = c.degree;
                (c.knots[p], c.knots[c.knots.len() - p - 1])
            }
        }
    }
    fn eval(&self, t: f64) -> V {
        match self {
            Curve::Line { p, d } => add(*p, mul(*d, t)),
            Curve::Circle { f, r } => add(f.o, add(mul(f.x, r * t.cos()), mul(f.y, r * t.sin()))),
            Curve::Ellipse { f, a, b } => add(f.o, add(mul(f.x, a * t.cos()), mul(f.y, b * t.sin()))),
            Curve::Bspline(c) => nurbs::curve_point(c, t),
        }
    }
    /// Parameter of the point of the curve nearest to `p` (exact for the analytic kinds).
    fn param_of(&self, p: V) -> f64 {
        match self {
            Curve::Line { d, .. } => {
                let q = sub(p, self.eval(0.0));
                dot(q, *d) / dot(*d, *d).max(1e-300)
            }
            Curve::Circle { f, .. } => {
                let q = sub(p, f.o);
                dot(q, f.y).atan2(dot(q, f.x))
            }
            Curve::Ellipse { f, a, b } => {
                let q = sub(p, f.o);
                (dot(q, f.y) / b).atan2(dot(q, f.x) / a)
            }
            Curve::Bspline(_) => argmin(self.domain(), &|t| {
                let d = sub(self.eval(t), p);
                dot(d, d)
            }),
        }
    }
}

/// Parameter minimising `g` on `dom`: a coarse scan, then golden-section in the best bracket.
fn argmin(dom: (f64, f64), g: &dyn Fn(f64) -> f64) -> f64 {
    const N: usize = 128;
    let (a, b) = dom;
    let at_i = |i: usize| a + (b - a) * i as f64 / N as f64;
    let (mut bi, mut bv) = (0usize, f64::INFINITY);
    for i in 0..=N {
        let v = g(at_i(i));
        if v < bv {
            bv = v;
            bi = i;
        }
    }
    let mut lo = at_i(bi.saturating_sub(1));
    let mut hi = at_i((bi + 1).min(N));
    let gr = (5f64.sqrt() - 1.0) / 2.0;
    let mut c = hi - gr * (hi - lo);
    let mut d = lo + gr * (hi - lo);
    let (mut gc, mut gd) = (g(c), g(d));
    for _ in 0..60 {
        if gc < gd {
            hi = d;
            d = c;
            gd = gc;
            c = hi - gr * (hi - lo);
            gc = g(c);
        } else {
            lo = c;
            c = d;
            gc = gd;
            d = lo + gr * (hi - lo);
            gd = g(d);
        }
    }
    let t = 0.5 * (lo + hi);
    if g(t) <= bv {
        t
    } else {
        at_i(bi)
    }
}

/// Points of `f` on [a, b] (a may be above b) with the midpoint of every piece within `tol` of its chord.
fn sample_curve(f: &dyn Fn(f64) -> V, a: f64, b: f64, tol: f64, n0: usize) -> Vec<V> {
    let n0 = n0.max(1);
    let mut out = vec![f(a)];
    let (mut ta, mut pa) = (a, out[0]);
    for i in 1..=n0 {
        let tb = a + (b - a) * i as f64 / n0 as f64;
        let pb = if i == n0 { f(b) } else { f(tb) };
        refine_curve(f, ta, pa, tb, pb, tol, 0, &mut out);
        ta = tb;
        pa = pb;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn refine_curve(f: &dyn Fn(f64) -> V, t0: f64, p0: V, t1: f64, p1: V, tol: f64, depth: u32, out: &mut Vec<V>) {
    let tm = 0.5 * (t0 + t1);
    let pm = f(tm);
    if depth >= MAX_CURVE_DEPTH || out.len() >= MAX_CURVE_POINTS || dist(pm, avg2(p0, p1)) <= tol {
        out.push(p1);
        return;
    }
    refine_curve(f, t0, p0, tm, pm, tol, depth + 1, out);
    refine_curve(f, tm, pm, t1, p1, tol, depth + 1, out);
}

/// Parameter range of an edge curve from its start vertex to its end vertex (direction included).
fn arc_range(c: &Curve, vs: V, ve: V, same: bool, closed: bool) -> (f64, f64) {
    match c {
        Curve::Circle { .. } | Curve::Ellipse { .. } => {
            let ts = c.param_of(vs);
            if closed {
                return if same { (ts, ts + TWO_PI) } else { (ts, ts - TWO_PI) };
            }
            let te = c.param_of(ve);
            let mut sw = (te - ts).rem_euclid(TWO_PI);
            if !same {
                sw -= TWO_PI;
            }
            (ts, ts + sw)
        }
        Curve::Bspline(_) => {
            let (d0, d1) = c.domain();
            if closed {
                return if same { (d0, d1) } else { (d1, d0) };
            }
            (c.param_of(vs), c.param_of(ve))
        }
        Curve::Line { .. } => (c.param_of(vs), c.param_of(ve)),
    }
}

/// Follows SURFACE_CURVE / SEAM_CURVE wrappers to the 3D curve entity.
fn follow_curve(f: &P21, id: u64) -> Result<u64, String> {
    let mut id = id;
    for _ in 0..8 {
        let e = ent(f, id)?;
        let wrapper = ["SURFACE_CURVE", "SEAM_CURVE", "INTERSECTION_CURVE", "BOUNDED_SURFACE_CURVE"]
            .into_iter()
            .find(|n| has(e, n));
        match wrapper {
            Some(n) => id = aref(e, n, 1)?,
            None => return Ok(id),
        }
    }
    Err("too many nested curve wrappers".into())
}

fn curve_of(f: &P21, id: u64) -> Result<Curve, String> {
    let g = follow_curve(f, id)?;
    let e = ent(f, g)?;
    if has(e, "LINE") {
        let p = point_at(f, aref(e, "LINE", 1)?)?;
        let d = vector_at(f, aref(e, "LINE", 2)?)?;
        return Ok(Curve::Line { p, d });
    }
    if has(e, "CIRCLE") {
        let fr = frame_at(f, aref(e, "CIRCLE", 1)?)?;
        return Ok(Curve::Circle {
            f: fr,
            r: areal(e, "CIRCLE", 2)?,
        });
    }
    if has(e, "ELLIPSE") {
        let fr = frame_at(f, aref(e, "ELLIPSE", 1)?)?;
        return Ok(Curve::Ellipse {
            f: fr,
            a: areal(e, "ELLIPSE", 2)?,
            b: areal(e, "ELLIPSE", 3)?,
        });
    }
    if BSPLINE_CURVES.iter().any(|k| has(e, k)) {
        return Ok(Curve::Bspline(nurbs::curve_from_step(f, g)?));
    }
    if has(e, "TRIMMED_CURVE") {
        // Edges only use their vertices, so the basis curve serves them; a trimmed profile is not exact.
        return curve_of(f, aref(e, "TRIMMED_CURVE", 1)?);
    }
    Err(format!("unsupported curve {}", e.name()))
}

/// B-spline curve kinds (simple or complex instances), as read by `nurbs::curve_from_step`.
const BSPLINE_CURVES: [&str; 5] = [
    "B_SPLINE_CURVE_WITH_KNOTS",
    "UNIFORM_CURVE",
    "QUASI_UNIFORM_CURVE",
    "BEZIER_CURVE",
    "B_SPLINE_CURVE",
];
/// B-spline surface kinds, as read by `nurbs::surface_from_step`.
const BSPLINE_SURFACES: [&str; 5] = [
    "B_SPLINE_SURFACE_WITH_KNOTS",
    "UNIFORM_SURFACE",
    "QUASI_UNIFORM_SURFACE",
    "BEZIER_SURFACE",
    "B_SPLINE_SURFACE",
];

// ---------------------------------------------------------------- surfaces

enum Surf {
    Plane(Frame),
    Cyl {
        f: Frame,
        r: f64,
    },
    Cone {
        f: Frame,
        r: f64,
        sa: f64,
        ca: f64,
    },
    Sphere {
        f: Frame,
        r: f64,
    },
    Torus {
        f: Frame,
        big: f64,
        small: f64,
    },
    /// Revolution of `prof` (in the half-plane at angle 0 of `f`) about `f.z`; u = angle, v = profile parameter.
    Revol {
        f: Frame,
        prof: Curve,
    },
    /// Extrusion of `prof` along the unit `d`; u = profile parameter, v = distance.
    Extr {
        d: V,
        prof: Curve,
    },
    /// The surface and its period in u and v (0 when open; see `nurbs::closed_periods`).
    Bspline(nurbs::Surface, [f64; 2]),
}

fn radial(f: &Frame, u: f64) -> V {
    add(mul(f.x, u.cos()), mul(f.y, u.sin()))
}

fn revol_point(f: &Frame, prof: &Curve, u: f64, v: f64) -> V {
    let q = sub(prof.eval(v), f.o);
    let a = dot(q, f.z);
    let r = sub(q, mul(f.z, a));
    let rot = add(mul(r, u.cos()), mul(cross(f.z, r), u.sin()));
    add(add(f.o, mul(f.z, a)), rot)
}

/// Normal by central differences of the parametrisation (for the surfaces without a closed form).
fn num_normal(g: &dyn Fn(f64, f64) -> V, u: f64, v: f64) -> V {
    let h = 1e-6;
    let su = mul(sub(g(u + h, v), g(u - h, v)), 1.0 / (2.0 * h));
    let sv = mul(sub(g(u, v + h), g(u, v - h)), 1.0 / (2.0 * h));
    let n = cross(su, sv);
    if len(n) > 1e-300 {
        unit(n)
    } else {
        [0.0, 0.0, 1.0]
    }
}

impl Surf {
    /// Point and unit surface normal (not flipped by the face's sense) at (u, v).
    fn eval(&self, u: f64, v: f64) -> (V, V) {
        match self {
            Surf::Plane(f) => (add(add(f.o, mul(f.x, u)), mul(f.y, v)), f.z),
            Surf::Cyl { f, r } => {
                let e = radial(f, u);
                (add(add(f.o, mul(e, *r)), mul(f.z, v)), e)
            }
            Surf::Cone { f, r, sa, ca } => {
                let e = radial(f, u);
                let p = add(add(f.o, mul(e, r + v * sa)), mul(f.z, v * ca));
                (p, sub(mul(e, *ca), mul(f.z, *sa)))
            }
            Surf::Sphere { f, r } => {
                let n = add(mul(radial(f, u), v.cos()), mul(f.z, v.sin()));
                (add(f.o, mul(n, *r)), n)
            }
            Surf::Torus { f, big, small } => {
                let e = radial(f, u);
                let n = add(mul(e, v.cos()), mul(f.z, v.sin()));
                let p = add(f.o, add(mul(e, big + small * v.cos()), mul(f.z, small * v.sin())));
                (p, n)
            }
            Surf::Revol { f, prof } => {
                let p = revol_point(f, prof, u, v);
                (p, num_normal(&|a, b| revol_point(f, prof, a, b), u, v))
            }
            Surf::Extr { d, prof } => {
                let p = add(prof.eval(u), mul(*d, v));
                (p, num_normal(&|a, b| add(prof.eval(a), mul(*d, b)), u, v))
            }
            Surf::Bspline(s, per) => {
                // A closed direction is evaluated inside its domain: parameters across the seam wrap around.
                let ((u0, _), (v0, _)) = nurbs::surface_domain(s);
                let wrap = |x: f64, x0: f64, p: f64| if p > 0.0 { x0 + (x - x0).rem_euclid(p) } else { x };
                nurbs::surface_point(s, wrap(u, u0, per[0]), wrap(v, v0, per[1]))
            }
        }
    }

    /// Parameters (u, v) of a point of the surface (the nearest one for the procedural kinds).
    fn inv(&self, p: V) -> Uv {
        match self {
            Surf::Plane(f) => {
                let d = sub(p, f.o);
                [dot(d, f.x), dot(d, f.y)]
            }
            Surf::Cyl { f, .. } => {
                let d = sub(p, f.o);
                [dot(d, f.y).atan2(dot(d, f.x)), dot(d, f.z)]
            }
            Surf::Cone { f, r, sa, ca } => {
                let d = sub(p, f.o);
                let u = dot(d, f.y).atan2(dot(d, f.x));
                let rho = dot(d, f.x) * u.cos() + dot(d, f.y) * u.sin();
                [u, (rho - r) * sa + dot(d, f.z) * ca]
            }
            Surf::Sphere { f, .. } => {
                let d = sub(p, f.o);
                let rho = (dot(d, f.x).powi(2) + dot(d, f.y).powi(2)).sqrt();
                [dot(d, f.y).atan2(dot(d, f.x)), dot(d, f.z).atan2(rho)]
            }
            Surf::Torus { f, big, .. } => {
                let d = sub(p, f.o);
                let u = dot(d, f.y).atan2(dot(d, f.x));
                let rho = dot(d, f.x) * u.cos() + dot(d, f.y) * u.sin();
                [u, dot(d, f.z).atan2(rho - big)]
            }
            Surf::Revol { f, prof } => {
                let q = sub(p, f.o);
                let (ap, rp) = axial_radial(f, q);
                let t = argmin(prof.domain(), &|t| {
                    let (a, r) = axial_radial(f, sub(prof.eval(t), f.o));
                    (a - ap).powi(2) + (r - rp).powi(2)
                });
                let c = sub(prof.eval(t), f.o);
                let phi_p = radial_angle(f, q);
                let phi_c = radial_angle(f, c);
                [phi_p - phi_c, t]
            }
            Surf::Extr { d, prof } => {
                let t = argmin(prof.domain(), &|t| {
                    let w = sub(prof.eval(t), p);
                    let w = sub(w, mul(*d, dot(w, *d)));
                    dot(w, w)
                });
                [t, dot(sub(p, prof.eval(t)), *d)]
            }
            Surf::Bspline(s, _) => {
                let (u, v) = nurbs::invert(s, p);
                let ((u0, u1), (v0, v1)) = nurbs::surface_domain(s);
                [u.clamp(u0.min(u1), u0.max(u1)), v.clamp(v0.min(v1), v0.max(v1))]
            }
        }
    }

    /// `inv` with the parameters of a nearby point (the previous point of a loop) as a hint: B-splines
    /// start Newton there (see `nurbs::invert_near`); the other kinds have closed forms.
    fn inv_near(&self, p: V, hint: Option<Uv>) -> Uv {
        match self {
            Surf::Bspline(s, _) => {
                let (u, v) = nurbs::invert_near(s, p, hint.map(|h| (h[0], h[1])));
                let ((u0, u1), (v0, v1)) = nurbs::surface_domain(s);
                [u.clamp(u0.min(u1), u0.max(u1)), v.clamp(v0.min(v1), v0.max(v1))]
            }
            _ => self.inv(p),
        }
    }

    /// Period of each parameter (0 when open): 2π for the periodic analytic kinds, the domain width for a
    /// closed B-spline direction. Loops are unwrapped by these.
    fn periods(&self) -> [f64; 2] {
        match self {
            Surf::Bspline(_, per) => *per,
            _ => {
                let (a, b) = self.periodic();
                [if a { TWO_PI } else { 0.0 }, if b { TWO_PI } else { 0.0 }]
            }
        }
    }

    /// Which parameters are periodic (their values are unwrapped by 2π along a loop).
    fn periodic(&self) -> (bool, bool) {
        match self {
            Surf::Plane(_) | Surf::Bspline(..) => (false, false),
            Surf::Cyl { .. } | Surf::Cone { .. } | Surf::Sphere { .. } | Surf::Revol { .. } => (true, false),
            Surf::Torus { .. } => (true, true),
            Surf::Extr { prof, .. } => (matches!(prof, Curve::Circle { .. } | Curve::Ellipse { .. }), false),
        }
    }
}

fn axial_radial(f: &Frame, q: V) -> (f64, f64) {
    let a = dot(q, f.z);
    (a, len(sub(q, mul(f.z, a))))
}
fn radial_angle(f: &Frame, q: V) -> f64 {
    let a = dot(q, f.z);
    let r = sub(q, mul(f.z, a));
    dot(r, f.y).atan2(dot(r, f.x))
}

/// Radians of a plane angle of the file. Without a declared unit the value is radians, unless it cannot be
/// a half-angle in radians (above π/2 and at most 90): then it is degrees.
fn to_radians(v: f64, unit: Option<f64>) -> f64 {
    match unit {
        Some(k) => v * k,
        None if v > PI / 2.0 && v <= 90.0 => v.to_radians(),
        None => v,
    }
}

fn surface_of(f: &P21, id: u64, angle_unit: Option<f64>) -> Result<Surf, String> {
    let e = ent(f, id)?;
    if has(e, "PLANE") {
        return Ok(Surf::Plane(frame_at(f, aref(e, "PLANE", 1)?)?));
    }
    if has(e, "CYLINDRICAL_SURFACE") {
        let fr = frame_at(f, aref(e, "CYLINDRICAL_SURFACE", 1)?)?;
        return Ok(Surf::Cyl {
            f: fr,
            r: areal(e, "CYLINDRICAL_SURFACE", 2)?,
        });
    }
    if has(e, "CONICAL_SURFACE") {
        let fr = frame_at(f, aref(e, "CONICAL_SURFACE", 1)?)?;
        let ang = to_radians(areal(e, "CONICAL_SURFACE", 3)?, angle_unit);
        return Ok(Surf::Cone {
            f: fr,
            r: areal(e, "CONICAL_SURFACE", 2)?,
            sa: ang.sin(),
            ca: ang.cos(),
        });
    }
    if has(e, "SPHERICAL_SURFACE") {
        let fr = frame_at(f, aref(e, "SPHERICAL_SURFACE", 1)?)?;
        return Ok(Surf::Sphere {
            f: fr,
            r: areal(e, "SPHERICAL_SURFACE", 2)?,
        });
    }
    if has(e, "TOROIDAL_SURFACE") {
        let fr = frame_at(f, aref(e, "TOROIDAL_SURFACE", 1)?)?;
        return Ok(Surf::Torus {
            f: fr,
            big: areal(e, "TOROIDAL_SURFACE", 2)?,
            small: areal(e, "TOROIDAL_SURFACE", 3)?,
        });
    }
    if has(e, "SURFACE_OF_REVOLUTION") {
        let prof = curve_of(f, aref(e, "SURFACE_OF_REVOLUTION", 1)?)?;
        let (o, a) = axis1_at(f, aref(e, "SURFACE_OF_REVOLUTION", 2)?)?;
        let x = perp(a);
        let fr = Frame { o, x, y: cross(a, x), z: a };
        return Ok(Surf::Revol { f: fr, prof });
    }
    if has(e, "SURFACE_OF_LINEAR_EXTRUSION") {
        let prof = curve_of(f, aref(e, "SURFACE_OF_LINEAR_EXTRUSION", 1)?)?;
        let d = unit(vector_at(f, aref(e, "SURFACE_OF_LINEAR_EXTRUSION", 2)?)?);
        return Ok(Surf::Extr { d, prof });
    }
    if BSPLINE_SURFACES.iter().any(|k| has(e, k)) {
        let s = nurbs::surface_from_step(f, id)?;
        let per = nurbs::closed_periods(&s);
        return Ok(Surf::Bspline(s, per));
    }
    Err(format!("unsupported surface {}", e.name()))
}

fn surface_kind(f: &P21, face: u64) -> String {
    ent(f, face)
        .ok()
        .and_then(|e| rid(attr(e, "ADVANCED_FACE", 2)).and_then(|g| f.get(g)).map(|g| g.name().to_string()))
        .unwrap_or_else(|| "UNKNOWN".into())
}

// ---------------------------------------------------------------- edges and loops

/// Polyline of an EDGE_CURVE from its start vertex to its end vertex (both included).
fn edge_polyline(f: &P21, eid: u64, tol: f64) -> Result<Vec<V>, String> {
    let e = ent(f, eid)?;
    if e.name() != "EDGE_CURVE" && !has(e, "EDGE_CURVE") {
        return Err(format!("#{eid} is {} not EDGE_CURVE", e.name()));
    }
    let (vid_s, vid_e) = (aref(e, "EDGE_CURVE", 1)?, aref(e, "EDGE_CURVE", 2)?);
    let vs = vertex_at(f, vid_s)?;
    let ve = vertex_at(f, vid_e)?;
    let gid = follow_curve(f, aref(e, "EDGE_CURVE", 3)?)?;
    let same = flag(attr(e, "EDGE_CURVE", 4));
    let ge = ent(f, gid)?;
    if has(ge, "LINE") {
        // Straight edges are cut into pieces about 50 tolerances long: the faces beside them then start
        // from roughly square triangles instead of long slivers (shared edges stay identical).
        let n = ((dist(vs, ve) / (50.0 * tol)).ceil() as usize).clamp(1, 2000);
        return Ok((0..=n)
            .map(|k| match k {
                0 => vs,
                _ if k == n => ve,
                _ => add(vs, mul(sub(ve, vs), k as f64 / n as f64)),
            })
            .collect());
    }
    let curve = curve_of(f, gid)?;
    // A closed edge (a full circle) starts and ends at one vertex. The coincidence test uses a tiny
    // length, not the chordal tolerance: a short arc (chord below the tolerance) is still an arc.
    let closed = vid_s == vid_e || dist(vs, ve) <= coincident_len(tol);
    let (ts, te) = arc_range(&curve, vs, ve, same, closed);
    let n0 = match &curve {
        Curve::Bspline(c) => (2 * c.points.len()).max(8),
        _ => 8,
    };
    let mut pts = sample_curve(&|t| curve.eval(t), ts, te, tol, n0);
    let last = pts.len() - 1;
    pts[0] = vs;
    pts[last] = ve;
    Ok(pts)
}

/// Length under which two points count as one (closed loops and edges); far below the tolerance.
fn coincident_len(tol: f64) -> f64 {
    1e-3 * tol
}

/// Mapping of a point list to the (u, v) plane of `surf`, with periodic values unwrapped along the loop.
fn map_loops(surf: &Surf, loops: &[Vec<V>]) -> Vec<Vec<Uv>> {
    let per = surf.periods();
    let mut uvs: Vec<Vec<Uv>> = loops
        .iter()
        .map(|l| {
            let mut out: Vec<Uv> = Vec::with_capacity(l.len());
            let mut prev_raw: Option<Uv> = None;
            for p in l {
                let mut uv = surf.inv_near(*p, prev_raw);
                prev_raw = Some(uv);
                if let Some(prev) = out.last() {
                    for ax in 0..2 {
                        if per[ax] > 0.0 {
                            uv[ax] -= per[ax] * ((uv[ax] - prev[ax]) / per[ax]).round();
                        }
                    }
                }
                out.push(uv);
            }
            out
        })
        .collect();
    // Holes sit in the same period as the outer loop.
    let areas: Vec<f64> = uvs.iter().map(|r| signed_area(r)).collect();
    if let Some(outer) = (0..uvs.len()).max_by(|&a, &b| areas[a].abs().total_cmp(&areas[b].abs())) {
        let co = centre(&uvs[outer]);
        for (i, ring) in uvs.iter_mut().enumerate() {
            if i == outer {
                continue;
            }
            let c = centre(ring);
            for ax in 0..2 {
                if per[ax] > 0.0 {
                    let shift = per[ax] * ((co[ax] - c[ax]) / per[ax]).round();
                    for uv in ring.iter_mut() {
                        uv[ax] += shift;
                    }
                }
            }
        }
    }
    uvs
}

/// A band of a periodic surface bounded by two loops that each wind once around the period (two full
/// circles of a cylinder, cone or torus, with no seam edge in the boundary) is a rectangle in parameter
/// space whose left and right sides are the same line. The rectangle is cut open by two seam lines, one
/// from the start of the first loop to the nearest point of the second, and the two loops and the seams
/// become one boundary ring. Both copies of a seam are the same 3D curve, so the mesh stays closed.
/// Faces with other periodic loop sets are left as they are.
fn cut_periodic_band(surf: &Surf, loops: &mut Vec<Vec<V>>, uvs: &mut Vec<Vec<Uv>>) {
    const SEAM_STEPS: usize = 8;
    let per = surf.periods()[0];
    if per <= 0.0 || loops.len() < 2 {
        return;
    }
    let span = |r: &[Uv]| r[r.len() - 1][0] - r[0][0];
    let winding: Vec<i64> = uvs.iter().map(|r| (span(r) / per).round() as i64).collect();
    let wound: Vec<usize> = (0..loops.len()).filter(|&i| winding[i] != 0).collect();
    if wound.len() != 2 || wound.iter().any(|&i| winding[i].abs() != 1) {
        return;
    }
    // Both winding loops are taken in the increasing-u sense (a reversed loop has the opposite span).
    for &i in &wound {
        if winding[i] < 0 {
            loops[i].reverse();
            uvs[i].reverse();
        }
    }
    let (ia, ib) = (wound[0], wound[1]);
    let (la, ua) = (loops[ia].clone(), uvs[ia].clone());
    let (lb, ub) = (loops[ib].clone(), uvs[ib].clone());
    let (na, nb) = (la.len(), lb.len());
    let (a, va) = (ua[0][0], ua[0][1]);
    // The vertex of the second loop nearest to the seam line (u distance taken around the period).
    let du = |u: f64| (u - a) - per * ((u - a) / per).round();
    let j = (0..nb).min_by(|&x, &y| du(ub[x][0]).abs().total_cmp(&du(ub[y][0]).abs())).unwrap_or(0);
    // The seam vertex is taken in the period of the first loop's start: the seams then join a+2π to uj+2π
    // and uj to a over a short arc (a raw value a whole period away would make them span the band).
    let (uj, vb) = (ub[j][0] - per * ((ub[j][0] - a) / per).round(), ub[j][1]);
    let mut ring3: Vec<V> = Vec::with_capacity(na + nb + 2 * SEAM_STEPS + 2);
    let mut ringuv: Vec<Uv> = Vec::with_capacity(na + nb + 2 * SEAM_STEPS + 2);
    // First loop, from its start (u = a) once around to a + 2π.
    for k in 0..na {
        ring3.push(la[k]);
        ringuv.push(ua[k]);
    }
    ring3.push(la[0]);
    ringuv.push([a + per, va]);
    // Seam up from (a + 2π, va) to (uj + 2π, vb).
    let seam = |p: Uv, q: Uv, out3: &mut Vec<V>, outuv: &mut Vec<Uv>| {
        for m in 1..SEAM_STEPS {
            let t = m as f64 / SEAM_STEPS as f64;
            let uv = [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t];
            out3.push(surf.eval(uv[0], uv[1]).0);
            outuv.push(uv);
        }
    };
    seam([a + per, va], [uj + per, vb], &mut ring3, &mut ringuv);
    // Second loop backwards from its vertex j (u = uj + 2π) once around to uj.
    let w_at = |p: i64| -> f64 {
        let n = nb as i64;
        let k = p.rem_euclid(n) as usize;
        ub[k][0] + per * p.div_euclid(n) as f64
    };
    let base = w_at(j as i64);
    for t in 0..nb as i64 {
        let p = j as i64 - t;
        let k = p.rem_euclid(nb as i64) as usize;
        ring3.push(lb[k]);
        ringuv.push([w_at(p) - base + uj + per, ub[k][1]]);
    }
    // Back at the vertex j, now at u = uj, then the seam down from (uj, vb) to (a, va).
    ring3.push(lb[j]);
    ringuv.push([uj, vb]);
    seam([uj, vb], [a, va], &mut ring3, &mut ringuv);
    let keep: Vec<usize> = (0..loops.len()).filter(|i| *i != ia && *i != ib).collect();
    let mut new_loops: Vec<Vec<V>> = keep.iter().map(|&i| loops[i].clone()).collect();
    let mut new_uvs: Vec<Vec<Uv>> = keep.iter().map(|&i| uvs[i].clone()).collect();
    new_loops.push(ring3);
    new_uvs.push(ringuv);
    *loops = new_loops;
    *uvs = new_uvs;
}

/// A sphere face bounded by one constant-latitude circle covers the whole polar cap. In parameter space
/// that cap is a strip reaching to the pole, which is a line rather than a point: the pole is added as
/// two corners of the loop, (u_end, pole) and (u_start, pole), after the loop's closing point.
/// The cap is the one the loop's vector area points at (flipped by the face sense).
fn add_polar_caps(surf: &Surf, same: bool, loops: &mut [Vec<V>], uvs: &mut [Vec<Uv>]) {
    let Surf::Sphere { f, .. } = surf else { return };
    if loops.len() != 1 || uvs[0].len() < 3 {
        return;
    }
    let l = &uvs[0];
    let (vmin, vmax) = l.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), p| (a.min(p[1]), b.max(p[1])));
    let (ua, ue) = (l[0][0], l[l.len() - 1][0]);
    if vmax - vmin > 1e-6 || (ue - ua).abs() < PI {
        return;
    }
    // Vector area of the loop (Newell), along the loop's own sense.
    let pts = &loops[0];
    let area = pts.iter().zip(pts.iter().cycle().skip(1)).fold([0.0; 3], |acc, (a, b)| add(acc, cross(*a, *b)));
    let flip = if same { 1.0 } else { -1.0 };
    let sign = flip * if dot(area, f.z) >= 0.0 { 1.0 } else { -1.0 };
    let vp = if sign > 0.0 { PI / 2.0 } else { -PI / 2.0 };
    let turn = if ue >= ua { TWO_PI } else { -TWO_PI };
    let v0 = l[0][1];
    let first = pts[0];
    loops[0].push(first);
    uvs[0].push([ua + turn, v0]);
    loops[0].push(surf.eval(ua + turn, vp).0);
    uvs[0].push([ua + turn, vp]);
    loops[0].push(surf.eval(ua, vp).0);
    uvs[0].push([ua, vp]);
}

/// Removes the zero-area slits and spikes of a ring: a corner where the boundary turns straight back along
/// itself (an out-and-back slit, as two outline stretches that lie within the sampling tolerance leave) and
/// a repeated corner. They enclose no area and only make the ear clipping fail. One corner at a time.
fn clean_spikes(uv: &[Uv], ring: &mut Vec<usize>) {
    'again: while ring.len() > 3 {
        let n = ring.len();
        for i in 0..n {
            let (pa, pb, pc) = (uv[ring[(i + n - 1) % n]], uv[ring[i]], uv[ring[(i + 1) % n]]);
            let repeated = same_uv(pa, pb) || same_uv(pb, pc);
            let ab = [pb[0] - pa[0], pb[1] - pa[1]];
            let bc = [pc[0] - pb[0], pc[1] - pb[1]];
            let flat = cross2(pa, pb, pc).abs() <= 1e-9 * dist2(pa, pb).sqrt() * dist2(pb, pc).sqrt();
            let back = ab[0] * bc[0] + ab[1] * bc[1] < 0.0;
            if repeated || (flat && back) {
                ring.remove(i);
                continue 'again;
            }
        }
        break;
    }
}

fn signed_area(r: &[Uv]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        * 0.5
}
fn signed_area_idx(uv: &[Uv], ring: &[usize]) -> f64 {
    let pts: Vec<Uv> = ring.iter().map(|&i| uv[i]).collect();
    signed_area(&pts)
}
fn centre(r: &[Uv]) -> Uv {
    let n = r.len().max(1) as f64;
    [r.iter().map(|p| p[0]).sum::<f64>() / n, r.iter().map(|p| p[1]).sum::<f64>() / n]
}

// ---------------------------------------------------------------- triangulation

/// Vertices of a face in the making: parameter values and their 3D positions.
struct Pool {
    uv: Vec<Uv>,
    p3: Vec<V>,
}

struct FaceMesh {
    pos: Vec<V>,
    nrm: Vec<V>,
    tris: Vec<[usize; 3]>,
    capped: bool,
}

fn same_uv(a: Uv, b: Uv) -> bool {
    a[0] == b[0] && a[1] == b[1]
}
/// Squared distance in the parameter plane.
fn dist2(a: Uv, b: Uv) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}
fn cross2(o: Uv, a: Uv, b: Uv) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}
/// Proper crossing of the segments ab and cd (touching ends do not count).
fn crosses(a: Uv, b: Uv, c: Uv, d: Uv) -> bool {
    let d1 = cross2(c, d, a);
    let d2 = cross2(c, d, b);
    let d3 = cross2(a, b, c);
    let d4 = cross2(a, b, d);
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// Joins the holes to the outer ring with bridges (each hole through its rightmost vertex to a visible
/// vertex of the ring). The outer ring must be CCW and the holes CW.
fn bridge(uv: &[Uv], outer: Vec<usize>, mut holes: Vec<Vec<usize>>) -> Result<Vec<usize>, String> {
    let max_u = |r: &Vec<usize>| r.iter().map(|&i| uv[i][0]).fold(f64::NEG_INFINITY, f64::max);
    holes.sort_by(|a, b| max_u(b).total_cmp(&max_u(a)));
    let mut ring = outer;
    for hi in 0..holes.len() {
        let hole = holes[hi].clone();
        let mi = (0..hole.len()).max_by(|&i, &j| uv[hole[i]][0].total_cmp(&uv[hole[j]][0])).unwrap_or(0);
        let m = hole[mi];
        let mut cands: Vec<usize> = (0..ring.len()).collect();
        let d2 = |a: Uv, b: Uv| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
        cands.sort_by(|&i, &j| d2(uv[ring[i]], uv[m]).total_cmp(&d2(uv[ring[j]], uv[m])));
        let obstacles: Vec<&Vec<usize>> = std::iter::once(&ring).chain(holes[hi..].iter()).collect();
        let visible = |v: usize| {
            let (pm, pv) = (uv[m], uv[v]);
            // A bridge may not cross an edge nor run through another vertex (touching loops).
            let through = |q: Uv| {
                let inside_box = q[0] >= pm[0].min(pv[0]) - 1e-12
                    && q[0] <= pm[0].max(pv[0]) + 1e-12
                    && q[1] >= pm[1].min(pv[1]) - 1e-12
                    && q[1] <= pm[1].max(pv[1]) + 1e-12;
                let scale = dist2(pm, pv).sqrt().max(1e-300);
                inside_box && cross2(pm, pv, q).abs() <= 1e-12 * scale && !same_uv(q, pm) && !same_uv(q, pv)
            };
            obstacles.iter().all(|l| {
                let n = l.len();
                (0..n).all(|k| {
                    let (p, q) = (l[k], l[(k + 1) % n]);
                    let (pp, pq) = (uv[p], uv[q]);
                    let shares = same_uv(pp, pm) || same_uv(pp, pv) || same_uv(pq, pm) || same_uv(pq, pv);
                    (shares || !crosses(pm, pv, pp, pq)) && !(through(pp) || through(pq))
                })
            })
        };
        let j = cands.into_iter().find(|&j| visible(ring[j])).ok_or("no visible bridge for a hole")?;
        let v = ring[j];
        let mut new = Vec::with_capacity(ring.len() + hole.len() + 2);
        new.extend_from_slice(&ring[..=j]);
        for k in 0..=hole.len() {
            new.push(hole[(mi + k) % hole.len()]);
        }
        new.push(v);
        new.extend_from_slice(&ring[j + 1..]);
        ring = new;
    }
    Ok(ring)
}

/// Ear clipping of a CCW ring (indices into the pool). Among the valid ears the one with the shortest
/// diagonal (3D) is clipped first: this gives strips of short triangles instead of long fans.
/// Returns n - 2 triangles.
fn ear_clip(pool: &Pool, ring: &[usize]) -> Result<Vec<[usize; 3]>, String> {
    let uv = &pool.uv;
    let mut v = ring.to_vec();
    let mut out = Vec::with_capacity(v.len());
    // What each corner is (it depends only on the corner and its two neighbours, so a clip changes it for
    // the two neighbours of the clipped corner only): strictly convex, convex within EPS, and the key of
    // its diagonal.
    #[derive(Clone, Copy)]
    struct Corner {
        strict: bool,
        convex: bool,
        key: f64,
    }
    let corner_of = |v: &[usize], i: usize| -> Corner {
        let n = v.len();
        let (pa, pb, pc) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
        let (a, b, c) = (uv[pa], uv[pb], uv[pc]);
        let cr = cross2(a, b, c);
        // Strictly convex corners first: a straight corner (a collinear point on a boundary run) makes a
        // zero-area triangle, which would leave its diagonal used by one triangle too many.
        let strict = cr > 1e-9 * dist2(a, b).sqrt() * dist2(b, c).sqrt();
        // Shortest 3D diagonal (compact triangles), but a diagonal that wraps in parameter space (its two
        // ends are copies of one seam point) is only taken when nothing else is valid.
        let du = (uv[pa][0] - uv[pc][0]).abs().max((uv[pa][1] - uv[pc][1]).abs());
        let key = if du < 1.0 { dist(pool.p3[pa], pool.p3[pc]) } else { 1e9 + du };
        Corner {
            strict,
            convex: cr >= -EPS,
            key,
        }
    };
    let mut info: Vec<Corner> = (0..v.len()).map(|i| corner_of(&v, i)).collect();
    while v.len() > 3 {
        let n = v.len();
        let any_strict = info.iter().any(|c| c.strict);
        // Candidates in the order of a stable sort by key (ties by position), taken one at a time: the
        // first one is nearly always an ear, so the list is not sorted for every clip.
        let mut cands: Vec<(f64, usize)> = (0..n)
            .filter(|&i| if any_strict { info[i].strict } else { info[i].convex })
            .map(|i| (info[i].key, i))
            .collect();
        let mut clipped = false;
        while !cands.is_empty() {
            let at = (0..cands.len())
                .min_by(|&x, &y| cands[x].0.total_cmp(&cands[y].0).then(cands[x].1.cmp(&cands[y].1)))
                .unwrap_or(0);
            let (_, i) = cands.swap_remove(at);
            let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            if is_ear(uv, &v, a, b, c) {
                out.push([a, b, c]);
                v.remove(i);
                info.remove(i);
                let m = v.len();
                for j in [(i + m - 1) % m, i % m] {
                    info[j] = corner_of(&v, j);
                }
                clipped = true;
                break;
            }
        }
        if !clipped {
            return Err("triangulation failed (self-overlapping boundary)".into());
        }
    }
    if v.len() == 3 {
        out.push([v[0], v[1], v[2]]);
    }
    Ok(out)
}

fn is_ear(uv: &[Uv], v: &[usize], a: usize, b: usize, c: usize) -> bool {
    let (pa, pb, pc) = (uv[a], uv[b], uv[c]);
    if cross2(pa, pb, pc) < -EPS {
        return false;
    }
    for &p in v {
        if p == a || p == b || p == c {
            continue;
        }
        let q = uv[p];
        if same_uv(q, pa) || same_uv(q, pb) || same_uv(q, pc) {
            continue;
        }
        let inside = cross2(pa, pb, q) >= -EPS && cross2(pb, pc, q) >= -EPS && cross2(pc, pa, q) >= -EPS;
        if inside {
            return false;
        }
    }
    true
}

/// Chordal error of a triangle: the surface against the triangle at its centroid and edge midpoints.
fn tri_err(surf: &Surf, pool: &Pool, t: &[usize; 3]) -> f64 {
    let [a, b, c] = *t;
    let (ua, ub, uc) = (pool.uv[a], pool.uv[b], pool.uv[c]);
    let (pa, pb, pc) = (pool.p3[a], pool.p3[b], pool.p3[c]);
    let cu = [(ua[0] + ub[0] + uc[0]) / 3.0, (ua[1] + ub[1] + uc[1]) / 3.0];
    let mut e = dist(surf.eval(cu[0], cu[1]).0, avg3(pa, pb, pc));
    for (x, y, px, py) in [(ua, ub, pa, pb), (ub, uc, pb, pc), (uc, ua, pc, pa)] {
        let m = [(x[0] + y[0]) * 0.5, (x[1] + y[1]) * 0.5];
        e = e.max(dist(surf.eval(m[0], m[1]).0, avg2(px, py)));
    }
    e
}

fn midpoint(surf: &Surf, pool: &mut Pool, mids: &mut HashMap<(usize, usize), usize>, a: usize, b: usize) -> usize {
    let key = if a < b { (a, b) } else { (b, a) };
    if let Some(&m) = mids.get(&key) {
        return m;
    }
    let uv = [(pool.uv[a][0] + pool.uv[b][0]) * 0.5, (pool.uv[a][1] + pool.uv[b][1]) * 0.5];
    let p = surf.eval(uv[0], uv[1]).0;
    pool.uv.push(uv);
    pool.p3.push(p);
    let m = pool.uv.len() - 1;
    mids.insert(key, m);
    m
}

/// Triangles of a face with the triangles on every edge (kept up to date by the bisection).
#[derive(Default)]
struct Tris {
    t: Vec<[usize; 3]>,
    adj: HashMap<(usize, usize), Vec<usize>>,
    /// The loops' own segments (edge keys): refinement never splits them.
    fixed: HashSet<(usize, usize)>,
}

fn edge_key(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

impl Tris {
    fn new(t: Vec<[usize; 3]>) -> Tris {
        let mut out = Tris::default();
        for tri in t {
            out.add(tri);
        }
        out
    }
    fn add(&mut self, tri: [usize; 3]) {
        let i = self.t.len();
        self.t.push(tri);
        for k in 0..3 {
            self.adj.entry(edge_key(tri[k], tri[(k + 1) % 3])).or_default().push(i);
        }
    }
    fn set(&mut self, i: usize, tri: [usize; 3]) {
        let old = self.t[i];
        for k in 0..3 {
            if let Some(v) = self.adj.get_mut(&edge_key(old[k], old[(k + 1) % 3])) {
                v.retain(|&j| j != i);
            }
        }
        self.t[i] = tri;
        for k in 0..3 {
            self.adj.entry(edge_key(tri[k], tri[(k + 1) % 3])).or_default().push(i);
        }
    }
    fn on_edge(&self, a: usize, b: usize) -> Vec<usize> {
        self.adj.get(&edge_key(a, b)).cloned().unwrap_or_default()
    }
}

fn same_edge(x: (usize, usize), y: (usize, usize)) -> bool {
    (x.0 == y.0 && x.1 == y.1) || (x.0 == y.1 && x.1 == y.0)
}

/// The edge to bisect: the one whose midpoint lies furthest from the surface's chord (its sagitta),
/// then the longest one. Bisecting a straight edge (sagitta 0) does not reduce the error.
/// Boundary edges (the loops' own segments) are never split: the neighbouring faces use the same
/// sampled points, so splitting them here would leave a T-junction in the shell.
fn pick_edge(surf: &Surf, pool: &Pool, t: [usize; 3], fixed: &HashSet<(usize, usize)>) -> Option<(usize, usize)> {
    let edges = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])];
    let score = |a: usize, b: usize| {
        let m = [(pool.uv[a][0] + pool.uv[b][0]) * 0.5, (pool.uv[a][1] + pool.uv[b][1]) * 0.5];
        let sag = dist(surf.eval(m[0], m[1]).0, avg2(pool.p3[a], pool.p3[b]));
        (sag, dist(pool.p3[a], pool.p3[b]))
    };
    edges
        .iter()
        .filter(|e| !fixed.contains(&edge_key(e.0, e.1)))
        .max_by(|x, y| {
            let (sx, lx) = score(x.0, x.1);
            let (sy, ly) = score(y.0, y.1);
            sx.total_cmp(&sy).then(lx.total_cmp(&ly))
        })
        .copied()
}

/// Splits the edge ab at its midpoint in every triangle that has it. Both triangles on an edge are split,
/// so the mesh stays conforming without splitting any neighbouring edge (a recursive split of the
/// neighbours' edges grows exponentially with the depth).
fn bisect(surf: &Surf, pool: &mut Pool, mids: &mut HashMap<(usize, usize), usize>, tris: &mut Tris, a: usize, b: usize) {
    let idx = tris.on_edge(a, b);
    if idx.is_empty() {
        return;
    }
    let m = midpoint(surf, pool, mids, a, b);
    for &i in &idx {
        let t = tris.t[i];
        let k = (0..3).find(|&k| same_edge((t[k], t[(k + 1) % 3]), (a, b))).unwrap_or(0);
        let (p, q, r) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        tris.set(i, [p, m, r]);
        tris.add([m, q, r]);
    }
}

/// Triangulates a face: boundary loops (3D, already sampled) with their parameter values.
fn triangulate(surf: &Surf, same: bool, loops3: &[Vec<V>], loopsuv: &[Vec<Uv>], tol: f64) -> Result<FaceMesh, String> {
    let mut pool = Pool { uv: vec![], p3: vec![] };
    let mut rings: Vec<Vec<usize>> = Vec::new();
    for (l3, luv) in loops3.iter().zip(loopsuv) {
        let mut ring: Vec<usize> = Vec::new();
        for (k, uv) in luv.iter().enumerate() {
            if let Some(&last) = ring.last() {
                if same_uv(pool.uv[last], *uv) {
                    continue;
                }
            }
            pool.uv.push(*uv);
            pool.p3.push(l3[k]);
            ring.push(pool.uv.len() - 1);
        }
        if ring.len() > 1 && same_uv(pool.uv[ring[0]], pool.uv[ring[ring.len() - 1]]) {
            ring.pop();
        }
        clean_spikes(&pool.uv, &mut ring);
        if ring.len() >= 3 {
            rings.push(ring);
        }
    }
    if rings.is_empty() {
        return Err("the boundary has no usable loop".into());
    }
    // The loops' own segments: the only edges that the refinement must not split.
    let fixed: HashSet<(usize, usize)> = rings
        .iter()
        .flat_map(|r| (0..r.len()).map(move |k| edge_key(r[k], r[(k + 1) % r.len()])))
        .collect();
    let areas: Vec<f64> = rings.iter().map(|r| signed_area_idx(&pool.uv, r)).collect();
    let outer = (0..rings.len()).max_by(|&a, &b| areas[a].abs().total_cmp(&areas[b].abs())).unwrap_or(0);
    for (i, r) in rings.iter_mut().enumerate() {
        let want_ccw = i == outer;
        if (areas[i] > 0.0) != want_ccw {
            r.reverse();
        }
    }
    let outer_ring = rings.remove(outer);
    let ring = bridge(&pool.uv, outer_ring, rings)?;
    let mut tris = Tris::new(ear_clip(&pool, &ring)?);
    tris.fixed = fixed;
    let mut capped = false;
    let mut mids: HashMap<(usize, usize), usize> = HashMap::new();
    for _ in 0..MAX_PASSES {
        let bad: Vec<(usize, usize)> = tris
            .t
            .iter()
            .filter(|t| tri_err(surf, &pool, t) > tol)
            .filter_map(|t| pick_edge(surf, &pool, *t, &tris.fixed))
            .collect();
        if bad.is_empty() {
            break;
        }
        if tris.t.len() >= MAX_FACE_TRIS {
            capped = true;
            break;
        }
        for (a, b) in bad {
            bisect(surf, &mut pool, &mut mids, &mut tris, a, b);
        }
    }
    let tris = tris.t;
    let sign = if same { 1.0 } else { -1.0 };
    let nrm: Vec<V> = pool.uv.iter().map(|uv| mul(surf.eval(uv[0], uv[1]).1, sign)).collect();
    let pos = pool.p3;
    let mut out = Vec::with_capacity(tris.len());
    for [a, b, c] in tris {
        let g = cross(sub(pos[b], pos[a]), sub(pos[c], pos[a]));
        // Zero-width triangles (two corners at one point, as the refinement of a seam can leave) cover no
        // area and would be drawn twice over their neighbours' edges: they are dropped.
        let longest = dist(pos[a], pos[b]).max(dist(pos[b], pos[c])).max(dist(pos[c], pos[a]));
        if len(g) < coincident_len(tol) * longest.max(f64::MIN_POSITIVE) {
            continue;
        }
        let e = add(add(nrm[a], nrm[b]), nrm[c]);
        out.push(if dot(g, e) < 0.0 { [a, c, b] } else { [a, b, c] });
    }
    Ok(FaceMesh { pos, nrm, tris: out, capped })
}

// ---------------------------------------------------------------- the walk over the file

/// Tessellation state: sampled edges and faces are kept so shared edges and repeated placements are done once.
struct Tess<'a> {
    f: &'a P21,
    tol: f64,
    /// Radians per plane-angle unit of the file (None: no unit declared).
    angle_unit: Option<f64>,
    edges: HashMap<u64, Result<Rc<Vec<V>>, String>>,
    faces: HashMap<u64, Option<Rc<FaceMesh>>>,
    /// Faces that failed, by surface type: (count, first error).
    failures: BTreeMap<String, (usize, String)>,
    capped: usize,
}

impl Tess<'_> {
    fn new(f: &P21, tol: f64) -> Tess<'_> {
        Tess {
            f,
            tol,
            angle_unit: p21::angle_scale_to_rad(f),
            edges: HashMap::new(),
            faces: HashMap::new(),
            failures: BTreeMap::new(),
            capped: 0,
        }
    }

    fn edge_pts(&mut self, eid: u64) -> Result<Rc<Vec<V>>, String> {
        if let Some(r) = self.edges.get(&eid) {
            return r.clone();
        }
        let r = edge_polyline(self.f, eid, self.tol).map(Rc::new);
        self.edges.insert(eid, r.clone());
        r
    }

    /// Boundary points of an EDGE_LOOP, following each ORIENTED_EDGE.
    fn loop_points(&mut self, le: &Entity) -> Result<Vec<V>, String> {
        let mut out: Vec<V> = Vec::new();
        // An edge followed at once by itself reversed is a fold (a slit out to a pole and back, as some
        // sphere faces have): it encloses no area, so both uses are dropped.
        let mut oes: Vec<(u64, bool)> = Vec::new();
        for oid in refs_of(attr(le, "EDGE_LOOP", 1)) {
            let oe = ent(self.f, oid)?;
            let item = (aref(oe, "ORIENTED_EDGE", 3)?, flag(attr(oe, "ORIENTED_EDGE", 4)));
            if oes.last() == Some(&(item.0, !item.1)) {
                oes.pop();
            } else {
                oes.push(item);
            }
        }
        for (eid, orient) in oes {
            let pts = self.edge_pts(eid)?;
            let mut seq: Vec<V> = pts.iter().copied().collect();
            if !orient {
                seq.reverse();
            }
            if let Some(last) = out.last() {
                if dist(*last, seq[0]) > 10.0 * self.tol {
                    return Err("the edges of a loop do not connect".into());
                }
            }
            let skip = usize::from(!out.is_empty());
            out.extend(seq.into_iter().skip(skip));
        }
        if out.len() > 1 && dist(out[0], out[out.len() - 1]) <= coincident_len(self.tol) {
            out.pop();
        }
        Ok(out)
    }

    fn build_face(&mut self, id: u64) -> Result<FaceMesh, String> {
        let f = self.f;
        let e = ent(f, id)?;
        if e.name() != "ADVANCED_FACE" {
            return Err(format!("#{id} is {} not ADVANCED_FACE", e.name()));
        }
        let bounds = refs_of(attr(e, "ADVANCED_FACE", 1));
        let surf = surface_of(f, aref(e, "ADVANCED_FACE", 2)?, self.angle_unit)?;
        let same = flag(attr(e, "ADVANCED_FACE", 3));
        let mut loops: Vec<Vec<V>> = Vec::new();
        for b in bounds {
            let be = ent(f, b)?;
            if !(has(be, "FACE_BOUND") || has(be, "FACE_OUTER_BOUND")) {
                continue;
            }
            let le = ent(f, aref(be, "FACE_BOUND", 1)?)?;
            let mut pts = if has(le, "POLY_LOOP") {
                poly_loop_points(f, le)?
            } else if has(le, "EDGE_LOOP") {
                self.loop_points(le)?
            } else {
                continue;
            };
            // The bound's orientation flag: .F. means the loop runs against its edges' direction.
            if !flag(attr(be, "FACE_BOUND", 2)) {
                pts.reverse();
            }
            if pts.len() >= 3 {
                loops.push(pts);
            }
        }
        if loops.is_empty() {
            return Err("no edge loop".into());
        }
        let mut uvs = map_loops(&surf, &loops);
        cut_periodic_band(&surf, &mut loops, &mut uvs);
        add_polar_caps(&surf, same, &mut loops, &mut uvs);
        triangulate(&surf, same, &loops, &uvs, self.tol)
    }

    /// Tessellation of one ADVANCED_FACE (cached). Failures are counted and reported, never raised.
    fn face(&mut self, id: u64) -> Option<Rc<FaceMesh>> {
        if let Some(c) = self.faces.get(&id) {
            return c.clone();
        }
        let res = catch_unwind(AssertUnwindSafe(|| self.build_face(id))).unwrap_or_else(|_| Err("internal error while tessellating".into()));
        let out = match res {
            Ok(fm) => {
                if fm.capped {
                    self.capped += 1;
                }
                Some(Rc::new(fm))
            }
            Err(e) => {
                let kind = surface_kind(self.f, id);
                let slot = self.failures.entry(kind).or_insert((0, format!("#{id}: {e}")));
                slot.0 += 1;
                None
            }
        };
        self.faces.insert(id, out.clone());
        out
    }
}

/// Corners of a POLY_LOOP (straight edges, as written by faceted B-reps): the points in order, without
/// a repeated closing point.
fn poly_loop_points(f: &P21, le: &Entity) -> Result<Vec<V>, String> {
    let mut out = refs_of(attr(le, "POLY_LOOP", 1))
        .into_iter()
        .map(|id| point_at(f, id))
        .collect::<Result<Vec<V>, String>>()?;
    if out.len() > 1 && dist(out[0], out[out.len() - 1]) <= EPS {
        out.pop();
    }
    Ok(out)
}

/// Faces of a brep item (solid, shell or face); Err for items that carry no faces.
fn item_faces(f: &P21, id: u64) -> Result<Vec<u64>, String> {
    let e = ent(f, id)?;
    fn shell_faces(f: &P21, sid: u64) -> Result<Vec<u64>, String> {
        let se = ent(f, sid)?;
        if has(se, "CLOSED_SHELL") || has(se, "OPEN_SHELL") {
            let name = if has(se, "CLOSED_SHELL") { "CLOSED_SHELL" } else { "OPEN_SHELL" };
            Ok(refs_of(attr(se, name, 1)))
        } else if has(se, "ORIENTED_CLOSED_SHELL") {
            match se
                .params()
                .iter()
                .filter_map(rid)
                .find(|&r| ent(f, r).map(|x| has(x, "CLOSED_SHELL")).unwrap_or(false))
            {
                Some(closed) => shell_faces(f, closed),
                None => Err(format!("#{sid} has no closed shell")),
            }
        } else {
            Err(format!("#{sid} is not a shell"))
        }
    }

    if has(e, "MANIFOLD_SOLID_BREP") || has(e, "FACETED_BREP") {
        let name = if has(e, "MANIFOLD_SOLID_BREP") {
            "MANIFOLD_SOLID_BREP"
        } else {
            "FACETED_BREP"
        };
        return shell_faces(f, aref(e, name, 1)?);
    }
    if has(e, "BREP_WITH_VOIDS") {
        let mut shells = vec![aref(e, "BREP_WITH_VOIDS", 1)?];
        shells.extend(refs_of(attr(e, "BREP_WITH_VOIDS", 2)));
        let mut out = Vec::new();
        for s in shells {
            out.extend(shell_faces(f, s)?);
        }
        return Ok(out);
    }
    if has(e, "SHELL_BASED_SURFACE_MODEL") {
        let mut out = Vec::new();
        for s in refs_of(attr(e, "SHELL_BASED_SURFACE_MODEL", 1)) {
            out.extend(shell_faces(f, s)?);
        }
        return Ok(out);
    }
    if has(e, "CLOSED_SHELL") || has(e, "OPEN_SHELL") {
        return shell_faces(f, id);
    }
    if has(e, "ADVANCED_FACE") {
        return Ok(vec![id]);
    }
    Err(format!("{} carries no B-rep faces", e.name()))
}

fn is_brep(e: &Entity) -> bool {
    [
        "MANIFOLD_SOLID_BREP",
        "BREP_WITH_VOIDS",
        "FACETED_BREP",
        "SHELL_BASED_SURFACE_MODEL",
        "CLOSED_SHELL",
        "OPEN_SHELL",
        "ADVANCED_FACE",
    ]
    .iter()
    .any(|n| has(e, n))
}

/// Items of a representation: the list at attribute 1 of any `*REPRESENTATION` instance (not a relation,
/// context or map).
fn items_of(e: &Entity) -> Option<Vec<u64>> {
    for (name, ps) in &e.parts {
        let excluded = ["RELATIONSHIP", "CONTEXT", "MAP", "ITEM", "DEFINITION"].iter().any(|x| name.contains(x));
        if name.contains("REPRESENTATION") && !excluded {
            if let Param::List(items) = at(ps, 1) {
                return Some(refs_slice(items));
            }
        }
    }
    None
}

/// True when representation `rep` holds a B-rep item directly.
fn carries_brep(f: &P21, rep: u64) -> bool {
    f.get(rep)
        .and_then(items_of)
        .is_some_and(|items| items.iter().any(|i| f.get(*i).is_some_and(is_brep)))
}

/// Every brep item with its placement (world = placement · item coordinates), walking from the root
/// representations (those that are not the child of a relation or the map of a mapped item).
fn placements(f: &P21, warnings: &mut Vec<String>) -> Vec<(u64, M4)> {
    let mut children: HashMap<u64, Vec<(u64, M4)>> = HashMap::new();
    let mut is_child: HashSet<u64> = HashSet::new();
    for e in f.all("REPRESENTATION_RELATIONSHIP") {
        let (Ok(r1), Ok(r2)) = (aref(e, "REPRESENTATION_RELATIONSHIP", 2), aref(e, "REPRESENTATION_RELATIONSHIP", 3)) else {
            continue;
        };
        let t = match e.part("REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION") {
            Some(tp) => match rid(at(tp, 0)).and_then(|id| transform_at(f, id)) {
                Some(m) => m,
                None => {
                    warnings.push(format!("#{}: a placement has no usable transform; taken as identity", e.id));
                    m_id()
                }
            },
            None => m_id(),
        };
        children.entry(r2).or_default().push((r1, t));
        is_child.insert(r1);
    }
    // Standalone SHAPE_REPRESENTATION_RELATIONSHIP (no transform): the usual way an assembly part's
    // representation links to its B-rep representation (Solid Edge, SolidWorks, ...). Without it the
    // B-rep rep is a root of its own and is drawn once at the origin, whatever the assembly places.
    // The complex entities of REPRESENTATION_RELATIONSHIP also carry this part; they are read above.
    for e in f.all("SHAPE_REPRESENTATION_RELATIONSHIP") {
        if has(e, "REPRESENTATION_RELATIONSHIP") {
            continue;
        }
        let (Ok(r1), Ok(r2)) = (aref(e, "SHAPE_REPRESENTATION_RELATIONSHIP", 2), aref(e, "SHAPE_REPRESENTATION_RELATIONSHIP", 3)) else {
            continue;
        };
        // The side that holds the B-rep is the child; the other side is the parent.
        let (parent, child) = if carries_brep(f, r1) && !carries_brep(f, r2) { (r2, r1) } else { (r1, r2) };
        children.entry(parent).or_default().push((child, m_id()));
        is_child.insert(child);
    }
    for e in f.all("MAPPED_ITEM") {
        if let Ok(src) = aref(e, "MAPPED_ITEM", 1) {
            if let Ok(se) = ent(f, src) {
                if let Ok(mapped) = aref(se, "REPRESENTATION_MAP", 1) {
                    is_child.insert(mapped);
                }
            }
        }
    }
    let mut reps: Vec<u64> = f.entities.values().filter(|e| items_of(e).is_some()).map(|e| e.id).collect();
    reps.sort_unstable();
    // A root with no relation children and no mapped items only lists its breps where they were modelled.
    let lone = |root: u64| {
        !children.contains_key(&root)
            && f.get(root)
                .and_then(items_of)
                .is_some_and(|items| !items.iter().any(|i| f.get(*i).is_some_and(|ie| has(ie, "MAPPED_ITEM"))))
    };
    let (mut out, mut loose) = (Vec::new(), Vec::new());
    for root in reps.into_iter().filter(|r| !is_child.contains(r)) {
        let into = if lone(root) { &mut loose } else { &mut out };
        walk(f, root, m_id(), &children, 0, into, warnings);
    }
    // A part's solid listed again in a standalone representation (a SHAPE_DEFINITION_REPRESENTATION of the part
    // next to its B-rep rep, as Creo writes): the assembly already places that solid, so the unplaced copy, in
    // the part's own axes, is not drawn too (it would show as a second, wrongly turned body).
    let placed: HashSet<u64> = out.iter().map(|(id, _)| *id).collect();
    out.extend(loose.into_iter().filter(|(id, _)| !placed.contains(id)));
    // One solid can sit in two top-level representations of the same product (SHAPE_DEFINITION_REPRESENTATION
    // of both an ADVANCED_BREP_SHAPE_REPRESENTATION and a SHAPE_REPRESENTATION): the same brep at the same
    // place is drawn once, not twice (a doubled copy). Distinct placements of one brep are kept.
    let mut drawn: HashSet<(u64, [i64; 12])> = HashSet::new();
    out.retain(|(id, m)| {
        let key: [i64; 12] = std::array::from_fn(|k| (m[k / 4][k % 4] * 1e6).round() as i64);
        drawn.insert((*id, key))
    });
    out
}

fn walk(f: &P21, rep: u64, m: M4, children: &HashMap<u64, Vec<(u64, M4)>>, depth: usize, out: &mut Vec<(u64, M4)>, warnings: &mut Vec<String>) {
    if depth > MAX_NEST {
        warnings.push("the assembly is nested too deeply; the rest is skipped".into());
        return;
    }
    let Ok(e) = ent(f, rep) else { return };
    if let Some(items) = items_of(e) {
        for it in items {
            let Some(ie) = f.get(it) else { continue };
            if has(ie, "MAPPED_ITEM") {
                let (Ok(src), Ok(tgt)) = (aref(ie, "MAPPED_ITEM", 1), aref(ie, "MAPPED_ITEM", 2)) else {
                    continue;
                };
                let Ok(se) = ent(f, src) else { continue };
                let (Ok(origin), Ok(mapped)) = (aref(se, "REPRESENTATION_MAP", 0), aref(se, "REPRESENTATION_MAP", 1)) else {
                    continue;
                };
                match (frame_at(f, tgt), frame_at(f, origin)) {
                    (Ok(tf), Ok(of)) => {
                        let t = m_mul(&frame_m(&tf), &m_inv(&frame_m(&of)));
                        walk(f, mapped, m_mul(&m, &t), children, depth + 1, out, warnings);
                    }
                    _ => warnings.push(format!("#{it}: a mapped item has a bad placement")),
                }
            } else if is_brep(ie) {
                out.push((it, m));
            }
        }
    }
    if let Some(ch) = children.get(&rep) {
        for (c, t) in ch {
            walk(f, *c, m_mul(&m, t), children, depth + 1, out, warnings);
        }
    }
}

// ---------------------------------------------------------------- entry point

/// Tessellates every B-rep item of a STEP file into meshes (mm, the file's axes), one per colour.
/// `tol_mm` is the chordal tolerance. Faces that cannot be tessellated are skipped and reported.
pub fn tessellate(file: &P21, tol_mm: f64) -> Result<Imported<Vec<Mesh>>, String> {
    if !(tol_mm.is_finite() && tol_mm > 0.0) {
        return Err(format!("the tolerance must be a positive number of mm, not {tol_mm}"));
    }
    let mut warnings = Vec::new();
    if !file.entities.values().any(|e| has(e, "LENGTH_UNIT")) {
        warnings.push("no length unit in the file: millimetres assumed".into());
    }
    let scale = p21::unit_scale_to_mm(file);
    let mut tess = Tess::new(file, tol_mm / scale);
    let colours = p21::colours(file);
    let items = placements(file, &mut warnings);
    if items.is_empty() {
        warnings.push("no B-rep solid or shell found".into());
    }
    let mut groups: BTreeMap<[u8; 4], Mesh> = BTreeMap::new();
    for (item, m) in items {
        let faces = match item_faces(file, item) {
            Ok(f) => f,
            Err(e) => {
                warnings.push(format!("#{item}: {e}"));
                continue;
            }
        };
        let inv = m_inv(&m);
        let item_col = colours.get(&item).copied();
        for face in faces {
            let Some(fm) = tess.face(face) else { continue };
            let col = colours.get(&face).copied().or(item_col).unwrap_or(GREY);
            let g = groups.entry(col).or_insert_with(|| Mesh { color: col, ..Mesh::default() });
            let base = g.positions.len() as u32;
            for (p, n) in fm.pos.iter().zip(&fm.nrm) {
                let q = mul(m_pt(&m, *p), scale);
                g.positions.push([q[0] as f32, q[1] as f32, q[2] as f32]);
                let nn = m_nrm(&inv, *n);
                g.normals.push([nn[0] as f32, nn[1] as f32, nn[2] as f32]);
            }
            for t in &fm.tris {
                g.indices.extend(t.iter().map(|&i| base + i as u32));
            }
        }
    }
    for (kind, (n, first)) in &tess.failures {
        warnings.push(format!("{n} {kind} face(s) skipped, first error: {first}"));
    }
    if tess.capped > 0 {
        warnings.push(format!("{} face(s) kept coarser than the tolerance (triangle limit)", tess.capped));
    }
    let value: Vec<Mesh> = groups.into_values().filter(|m| !m.indices.is_empty()).collect();
    Ok(Imported { value, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test-only Part 21 reader for the fixtures below: `#n=NAME(args);` and complex `#n=(A(..) B(..));`.
    fn read(text: &str) -> P21 {
        let mut f = P21::default();
        for stmt in text.split(';') {
            let s = stmt.trim();
            if !s.starts_with('#') {
                continue;
            }
            let eq = s.find('=').expect("'=' in instance");
            let id: u64 = s[1..eq].parse().expect("instance id");
            let mut lx = Lx {
                s: s[eq + 1..].as_bytes(),
                i: 0,
            };
            let parts = lx.instance();
            f.entities.insert(id, Entity { id, parts });
        }
        f
    }

    struct Lx<'a> {
        s: &'a [u8],
        i: usize,
    }

    impl Lx<'_> {
        fn ws(&mut self) {
            while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
                self.i += 1;
            }
        }
        fn peek(&mut self) -> u8 {
            self.ws();
            *self.s.get(self.i).unwrap_or(&0)
        }
        fn instance(&mut self) -> Vec<(String, Vec<Param>)> {
            if self.peek() == b'(' {
                self.i += 1;
                let mut parts = Vec::new();
                loop {
                    match self.peek() {
                        b')' => {
                            self.i += 1;
                            break;
                        }
                        b',' => self.i += 1,
                        _ => {
                            let name = self.name();
                            let args = self.args();
                            parts.push((name, args));
                        }
                    }
                }
                parts
            } else {
                let name = self.name();
                let args = self.args();
                vec![(name, args)]
            }
        }
        fn name(&mut self) -> String {
            self.ws();
            let st = self.i;
            while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'_') {
                self.i += 1;
            }
            String::from_utf8_lossy(&self.s[st..self.i]).into_owned()
        }
        fn args(&mut self) -> Vec<Param> {
            self.ws();
            assert_eq!(self.s[self.i], b'(');
            self.i += 1;
            let mut out = Vec::new();
            loop {
                match self.peek() {
                    b')' => {
                        self.i += 1;
                        break;
                    }
                    b',' => self.i += 1,
                    _ => out.push(self.value()),
                }
            }
            out
        }
        fn value(&mut self) -> Param {
            match self.peek() {
                b'(' => Param::List(self.args()),
                b'#' => {
                    self.i += 1;
                    let st = self.i;
                    while self.s[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                    Param::Ref(String::from_utf8_lossy(&self.s[st..self.i]).parse().unwrap())
                }
                b'\'' => {
                    self.i += 1;
                    let st = self.i;
                    while self.s[self.i] != b'\'' {
                        self.i += 1;
                    }
                    self.i += 1;
                    Param::Str(String::from_utf8_lossy(&self.s[st..self.i - 1]).into_owned())
                }
                b'.' => {
                    self.i += 1;
                    let name = self.name();
                    self.i += 1;
                    Param::Enum(name)
                }
                b'$' => {
                    self.i += 1;
                    Param::Null
                }
                b'*' => {
                    self.i += 1;
                    Param::Derived
                }
                b'A'..=b'Z' => {
                    let name = self.name();
                    let mut args = self.args();
                    let inner = if args.len() == 1 { args.remove(0) } else { Param::List(args) };
                    Param::Typed(name, Box::new(inner))
                }
                _ => {
                    let st = self.i;
                    while self.i < self.s.len() && b"+-.0123456789eE".contains(&self.s[self.i]) {
                        self.i += 1;
                    }
                    let t = String::from_utf8_lossy(&self.s[st..self.i]).into_owned();
                    if t.contains(['.', 'e', 'E']) {
                        Param::Real(t.parse().expect("real"))
                    } else {
                        Param::Int(t.parse().expect("int"))
                    }
                }
            }
        }
    }

    /// Writes a small B-rep as STEP text, one instance per statement.
    #[derive(Default)]
    struct Gen {
        s: String,
        n: u64,
        verts: HashMap<[i64; 3], u64>,
        edges: HashMap<(u64, u64), (u64, u64)>,
        last_solid: u64,
        /// The SI_UNIT written with the representation (empty = no unit entity).
        unit: String,
    }

    impl Gen {
        fn new() -> Gen {
            Gen {
                unit: "SI_UNIT(.MILLI.,.METRE.)".into(),
                ..Gen::default()
            }
        }
        fn emit(&mut self, body: String) -> u64 {
            self.n += 1;
            self.s += &format!("#{}={};\n", self.n, body);
            self.n
        }
        fn num(x: f64) -> String {
            format!("{x:?}")
        }
        fn triple(v: V) -> String {
            format!("({},{},{})", Self::num(v[0]), Self::num(v[1]), Self::num(v[2]))
        }
        fn point(&mut self, p: V) -> u64 {
            self.emit(format!("CARTESIAN_POINT('',{})", Self::triple(p)))
        }
        fn dir(&mut self, d: V) -> u64 {
            self.emit(format!("DIRECTION('',{})", Self::triple(d)))
        }
        fn axis(&mut self, o: V, z: V, x: V) -> u64 {
            let (po, pz, px) = (self.point(o), self.dir(z), self.dir(x));
            self.emit(format!("AXIS2_PLACEMENT_3D('',#{po},#{pz},#{px})"))
        }
        fn vertex(&mut self, p: V) -> u64 {
            let key = [(p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64, (p[2] * 1e6).round() as i64];
            if let Some(&v) = self.verts.get(&key) {
                return v;
            }
            let pt = self.point(p);
            let v = self.emit(format!("VERTEX_POINT('',#{pt})"));
            self.verts.insert(key, v);
            v
        }
        /// Straight edge between a and b (created once). Returns the edge and whether traversing a→b agrees.
        fn step(&mut self, a: V, b: V) -> (u64, bool) {
            let (va, vb) = (self.vertex(a), self.vertex(b));
            let key = (va.min(vb), va.max(vb));
            let (e, start) = match self.edges.get(&key) {
                Some(&x) => x,
                None => {
                    let pnt = self.point(a);
                    let d = unit(sub(b, a));
                    let dv = self.dir(d);
                    let vec = self.emit(format!("VECTOR('',#{dv},{})", Self::num(len(sub(b, a)))));
                    let line = self.emit(format!("LINE('',#{pnt},#{vec})"));
                    let e = self.emit(format!("EDGE_CURVE('',#{va},#{vb},#{line},.T.)"));
                    self.edges.insert(key, (e, va));
                    (e, va)
                }
            };
            (e, start == va)
        }
        /// Full circle edge (one vertex at c + r·x) traversed CCW about `axis`.
        fn circle(&mut self, c: V, axis: V, x: V, r: f64) -> (u64, V) {
            let ax = self.axis(c, axis, x);
            let cir = self.emit(format!("CIRCLE('',#{ax},{})", Self::num(r)));
            let start = add(c, mul(x, r));
            let v = self.vertex(start);
            (self.emit(format!("EDGE_CURVE('',#{v},#{v},#{cir},.T.)")), start)
        }
        /// Loop of a polygon, CCW about `n`.
        fn ring(&mut self, pts: &[V], n: V) -> Vec<(u64, bool)> {
            let mut p = pts.to_vec();
            if dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), n) < 0.0 {
                p.reverse();
            }
            (0..p.len()).map(|i| self.step(p[i], p[(i + 1) % p.len()])).collect()
        }
        fn bound(&mut self, ring: &[(u64, bool)]) -> u64 {
            let oes: Vec<String> = ring
                .iter()
                .map(|(e, o)| format!("#{}", self.emit(format!("ORIENTED_EDGE('',*,*,#{e},.{}.)", if *o { "T" } else { "F" }))))
                .collect();
            let lp = self.emit(format!("EDGE_LOOP('',({}))", oes.join(",")));
            self.emit(format!("FACE_OUTER_BOUND('',#{lp},.T.)"))
        }
        fn face(&mut self, bounds: &[u64], surface: String, same: bool) -> u64 {
            let bs: Vec<String> = bounds.iter().map(|b| format!("#{b}")).collect();
            let sf = self.emit(surface);
            self.emit(format!("ADVANCED_FACE('',({}),#{sf},.{}.)", bs.join(","), if same { "T" } else { "F" }))
        }
        fn plane(&mut self, o: V, n: V) -> String {
            let ax = self.axis(o, n, perp(n));
            format!("PLANE('',#{ax})")
        }
        /// A planar polygon face with outward normal `n`.
        fn poly_face(&mut self, pts: &[V], n: V) -> u64 {
            let c = pts.iter().fold([0.0; 3], |a, p| add(a, *p));
            let c = mul(c, 1.0 / pts.len() as f64);
            let r = self.ring(pts, n);
            let b = self.bound(&r);
            let pl = self.plane(c, n);
            self.face(&[b], pl, true)
        }
        fn finish(&mut self, faces: &[u64], name: &str) -> u64 {
            let fs: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
            let sh = self.emit(format!("CLOSED_SHELL('',({}))", fs.join(",")));
            let sol = self.emit(format!("MANIFOLD_SOLID_BREP('{name}',#{sh})"));
            self.last_solid = sol;
            if !self.unit.is_empty() {
                let u = self.unit.clone();
                self.emit(format!("(LENGTH_UNIT() NAMED_UNIT(*) {u})"));
            }
            self.emit(format!("SHAPE_REPRESENTATION('',(#{sol}),$)"))
        }
    }

    /// Axis-aligned box [0,l]×[0,w]×[0,h] as six planar faces with outward normals; returns its representation.
    fn box_into(g: &mut Gen, l: f64, w: f64, h: f64) -> u64 {
        let c = |x: f64, y: f64, z: f64| [x, y, z];
        let quads: [(V, [V; 4]); 6] = [
            ([0.0, 0.0, -1.0], [c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, w, 0.0), c(0.0, w, 0.0)]),
            ([0.0, 0.0, 1.0], [c(0.0, 0.0, h), c(l, 0.0, h), c(l, w, h), c(0.0, w, h)]),
            ([0.0, -1.0, 0.0], [c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, 0.0, h), c(0.0, 0.0, h)]),
            ([0.0, 1.0, 0.0], [c(0.0, w, 0.0), c(l, w, 0.0), c(l, w, h), c(0.0, w, h)]),
            ([-1.0, 0.0, 0.0], [c(0.0, 0.0, 0.0), c(0.0, w, 0.0), c(0.0, w, h), c(0.0, 0.0, h)]),
            ([1.0, 0.0, 0.0], [c(l, 0.0, 0.0), c(l, w, 0.0), c(l, w, h), c(l, 0.0, h)]),
        ];
        let fs: Vec<u64> = quads.iter().map(|(n, q)| g.poly_face(q, *n)).collect();
        g.finish(&fs, "box")
    }

    fn box_step(l: f64, w: f64, h: f64) -> String {
        let mut g = Gen::new();
        box_into(&mut g, l, w, h);
        g.s
    }

    fn cylinder_step(r: f64, h: f64) -> String {
        let mut g = Gen::new();
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let (top, ptop) = g.circle([0.0, 0.0, h], z, x, r);
        let (bot, pbot) = g.circle([0.0, 0.0, 0.0], z, x, r);
        // Lateral loop CCW seen from outside: top (against its definition), down the seam, bottom with it, up.
        let (s1, o1) = g.step(ptop, pbot);
        let (s2, o2) = g.step(pbot, ptop);
        let lateral = [(top, false), (s1, o1), (bot, true), (s2, o2)];
        let lb = g.bound(&lateral);
        let cyl = format!("CYLINDRICAL_SURFACE('',#{},{})", g.axis([0.0; 3], z, x), Gen::num(r));
        let cyl_face = g.face(&[lb], cyl, true);
        let tb = g.bound(&[(top, true)]);
        let pl_top = g.plane([0.0, 0.0, h], z);
        let top_face = g.face(&[tb], pl_top, true);
        let bb = g.bound(&[(bot, false)]);
        let pl_bot = g.plane([0.0; 3], [0.0, 0.0, -1.0]);
        let bot_face = g.face(&[bb], pl_bot, true);
        g.finish(&[cyl_face, top_face, bot_face], "cylinder");
        g.s
    }

    /// Plate l×w×h with a through hole of radius r at (cx, cy).
    fn plate_step(l: f64, w: f64, h: f64, cx: f64, cy: f64, r: f64) -> String {
        let mut g = Gen::new();
        let c = |x: f64, y: f64, z: f64| [x, y, z];
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let mut fs = Vec::new();
        // Sides.
        fs.push(g.poly_face(&[c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, 0.0, h), c(0.0, 0.0, h)], [0.0, -1.0, 0.0]));
        fs.push(g.poly_face(&[c(l, 0.0, 0.0), c(l, w, 0.0), c(l, w, h), c(l, 0.0, h)], [1.0, 0.0, 0.0]));
        fs.push(g.poly_face(&[c(0.0, w, 0.0), c(l, w, 0.0), c(l, w, h), c(0.0, w, h)], [0.0, 1.0, 0.0]));
        fs.push(g.poly_face(&[c(0.0, 0.0, 0.0), c(0.0, w, 0.0), c(0.0, w, h), c(0.0, 0.0, h)], [-1.0, 0.0, 0.0]));
        // Top and bottom: outer rectangle plus the hole circle.
        let rect_top = [c(0.0, 0.0, h), c(l, 0.0, h), c(l, w, h), c(0.0, w, h)];
        let rect_bot = [c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, w, 0.0), c(0.0, w, 0.0)];
        let ro = g.ring(&rect_top, z);
        let (hc_top, _) = g.circle([cx, cy, h], z, x, r);
        let bo = g.bound(&ro);
        let bi = g.bound(&[(hc_top, true)]);
        let pl = g.plane([0.0, 0.0, h], z);
        fs.push(g.face(&[bo, bi], pl, true));
        let ro = g.ring(&rect_bot, [0.0, 0.0, -1.0]);
        let (hc_bot, _) = g.circle([cx, cy, 0.0], z, x, r);
        let bo = g.bound(&ro);
        let bi = g.bound(&[(hc_bot, false)]);
        let pl = g.plane([0.0; 3], [0.0, 0.0, -1.0]);
        fs.push(g.face(&[bo, bi], pl, true));
        // Hole wall: the outward (axis) loop reversed, because the surface normal points into the hole.
        let (ht, pt) = g.circle([cx, cy, h], z, x, r);
        let (hb, pb) = g.circle([cx, cy, 0.0], z, x, r);
        let (s1, o1) = g.step(pt, pb);
        let (s2, o2) = g.step(pb, pt);
        let outward = [(ht, false), (s1, o1), (hb, true), (s2, o2)];
        let reversed: Vec<(u64, bool)> = outward.iter().rev().map(|(e, o)| (*e, !o)).collect();
        let lb = g.bound(&reversed);
        let hole = format!("CYLINDRICAL_SURFACE('',#{},{})", g.axis([cx, cy, 0.0], z, x), Gen::num(r));
        fs.push(g.face(&[lb], hole, false));
        g.finish(&fs, "plate");
        g.s
    }

    fn area_and_volume(meshes: &[Mesh]) -> (f64, f64) {
        let (mut area, mut vol) = (0.0, 0.0);
        for m in meshes {
            for t in m.indices.chunks(3) {
                let p = |i: u32| {
                    let q = m.positions[i as usize];
                    [q[0] as f64, q[1] as f64, q[2] as f64]
                };
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                area += len(cross(sub(b, a), sub(c, a))) * 0.5;
                vol += dot(a, cross(b, c)) / 6.0;
            }
        }
        (area, vol)
    }

    fn run(text: &str, tol: f64) -> Imported<Vec<Mesh>> {
        tessellate(&read(text), tol).expect("tessellation")
    }

    fn rel_close(a: f64, b: f64, rel: f64) -> bool {
        (a - b).abs() <= rel * b.abs().max(1e-9)
    }

    /// A cylinder band with no seam edge: its lateral face is bounded by two full circles only.
    #[test]
    fn cylinder_band_bounded_by_two_full_circles_has_the_area_of_its_lateral_surface() {
        let (r, h) = (1.0, 2.0);
        let mut g = Gen::new();
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let (top, _) = g.circle([0.0, 0.0, h], z, x, r);
        let (bot, _) = g.circle([0.0, 0.0, 0.0], z, x, r);
        let tb = g.bound(&[(top, false)]);
        let bb = g.bound(&[(bot, true)]);
        let cyl = format!("CYLINDRICAL_SURFACE('',#{},{})", g.axis([0.0; 3], z, x), Gen::num(r));
        let face = g.face(&[tb, bb], cyl, true);
        g.emit(format!("SHAPE_REPRESENTATION('',(#{face}),$)"));
        let out = run(&g.s, 0.01);
        assert!(out.warnings.iter().all(|w| !w.contains("skipped")), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 2.0 * PI * r * h, 0.01), "lateral area {area}");
    }

    /// A square with a round hole, the hole's bound flagged .F. (its loop runs against the edge direction).
    #[test]
    fn plane_with_a_hole_in_a_reversed_bound_has_the_area_of_the_square_minus_the_hole() {
        let mut g = Gen::new();
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let c = |x: f64, y: f64, z: f64| [x, y, z];
        let ring = g.ring(&[c(0.0, 0.0, 0.0), c(10.0, 0.0, 0.0), c(10.0, 10.0, 0.0), c(0.0, 10.0, 0.0)], z);
        let outer = g.bound(&ring);
        let (hole, _) = g.circle([5.0, 5.0, 0.0], z, x, 2.0);
        let oe = g.emit(format!("ORIENTED_EDGE('',*,*,#{hole},.T.)"));
        let hl = g.emit(format!("EDGE_LOOP('',(#{oe}))"));
        let hb = g.emit(format!("FACE_BOUND('',#{hl},.F.)"));
        let pl = g.plane([0.0; 3], z);
        let face = g.face(&[outer, hb], pl, true);
        g.emit(format!("SHAPE_REPRESENTATION('',(#{face}),$)"));
        let out = run(&g.s, 0.01);
        assert!(out.warnings.iter().all(|w| !w.contains("skipped")), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 100.0 - PI * 4.0, 0.005), "area {area}");
    }

    /// The same square loop listed backwards with every oriented edge flagged the other way: the same face,
    /// its triangles facing +z like the plane it lies on.
    #[test]
    fn a_loop_of_reversed_oriented_edges_is_the_same_face() {
        let mut g = Gen::new();
        let z = [0.0, 0.0, 1.0];
        let c = |x: f64, y: f64, z: f64| [x, y, z];
        let ring = g.ring(&[c(0.0, 0.0, 0.0), c(10.0, 0.0, 0.0), c(10.0, 10.0, 0.0), c(0.0, 10.0, 0.0)], z);
        let reversed: Vec<(u64, bool)> = ring.iter().rev().map(|(e, o)| (*e, !o)).collect();
        let b = g.bound(&reversed);
        let pl = g.plane([0.0; 3], z);
        let face = g.face(&[b], pl, true);
        g.emit(format!("SHAPE_REPRESENTATION('',(#{face}),$)"));
        let out = run(&g.s, 0.01);
        assert!(out.warnings.iter().all(|w| !w.contains("skipped")), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 100.0, 1e-6), "area {area}");
        for m in &out.value {
            for t in m.indices.chunks(3) {
                let p = |i: u32| {
                    let q = m.positions[i as usize];
                    [q[0] as f64, q[1] as f64, q[2] as f64]
                };
                let n = cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
                assert!(n[2] > 0.0, "a triangle faces down: {n:?}");
            }
        }
    }

    /// A short arc (radius 0.01 mm, chord under the 0.01 mm tolerance) is an arc, not a full circle.
    #[test]
    fn a_short_arc_shorter_than_the_tolerance_is_not_taken_for_a_full_circle() {
        let mut g = Gen::new();
        let z = [0.0, 0.0, 1.0];
        let x = [1.0, 0.0, 0.0];
        let r = 0.01;
        let a = [10.0 + r, 0.0, 0.0];
        let ang = 40f64.to_radians();
        let bp = [10.0 + r * ang.cos(), r * ang.sin(), 0.0];
        let ax = g.axis([10.0, 0.0, 0.0], z, x);
        let cir = g.emit(format!("CIRCLE('',#{ax},{})", Gen::num(r)));
        let (va, vb) = (g.vertex(a), g.vertex(bp));
        let arc = g.emit(format!("EDGE_CURVE('',#{va},#{vb},#{cir},.T.)"));
        let (e1, o1) = g.step([0.0, 0.0, 0.0], a);
        let (e3, o3) = g.step(bp, [0.0, 10.0, 0.0]);
        let (e4, o4) = g.step([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]);
        let b = g.bound(&[(e1, o1), (arc, true), (e3, o3), (e4, o4)]);
        let pl = g.plane([0.0; 3], z);
        let face = g.face(&[b], pl, true);
        g.emit(format!("SHAPE_REPRESENTATION('',(#{face}),$)"));
        let out = run(&g.s, 0.01);
        assert!(out.warnings.iter().all(|w| !w.contains("skipped")), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        // Shoelace area of the polygon through the arc's end points (the arc adds a sliver well under 1e-3 mm²).
        assert!(rel_close(area, 50.07, 1e-3), "area {area}");
    }

    #[test]
    fn cube_has_the_area_volume_and_outward_normals_of_a_box() {
        let out = run(&box_step(10.0, 20.0, 30.0), 0.01);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let (area, vol) = area_and_volume(&out.value);
        assert!(rel_close(area, 2200.0, 1e-6), "area {area}");
        assert!(rel_close(vol, 6000.0, 1e-6), "volume {vol}");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &out.value {
            let (l, h) = m.bounds();
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(h[k]);
            }
        }
        assert_eq!(lo, [0.0, 0.0, 0.0]);
        assert_eq!(hi, [10.0, 20.0, 30.0]);
        // Every normal points away from the centre of the box.
        for m in &out.value {
            for (p, n) in m.positions.iter().zip(&m.normals) {
                let d = [p[0] as f64 - 5.0, p[1] as f64 - 10.0, p[2] as f64 - 15.0];
                assert!(dot(d, [n[0] as f64, n[1] as f64, n[2] as f64]) > 0.0);
            }
        }
    }

    #[test]
    fn cylinder_with_its_seam_has_the_area_and_volume_of_a_cylinder() {
        // Radius 5, height 5: elongated triangles stay moderate here. Very tall cylinders at this
        // tolerance overshoot the area (inscribed meshes of skinny triangles). The refinement splits only
        // the edge that is out of tolerance, which leaves skinnier triangles than the old recursive split
        // did: the overshoot here is ~1.4 % with every chordal error still within the tolerance.
        let out = run(&cylinder_step(5.0, 5.0), 0.01);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let (area, vol) = area_and_volume(&out.value);
        let exp_area = 2.0 * PI * 25.0 + 2.0 * PI * 5.0 * 5.0;
        assert!(rel_close(area, exp_area, 2e-2), "area {area} vs {exp_area}");
        assert!(rel_close(vol, PI * 25.0 * 5.0, 5e-3), "volume {vol}");
        for m in &out.value {
            for (p, n) in m.positions.iter().zip(&m.normals) {
                if (n[2] as f64).abs() < 0.5 {
                    let d = [p[0] as f64, p[1] as f64, 0.0];
                    assert!(dot(d, [n[0] as f64, n[1] as f64, 0.0]) > 0.0, "{p:?} {n:?}");
                }
            }
        }
    }

    #[test]
    fn plate_with_a_hole_has_the_area_and_volume_of_the_plate_minus_the_hole() {
        let (l, w, h, r) = (40.0, 30.0, 5.0, 4.0);
        let out = run(&plate_step(l, w, h, 20.0, 15.0, r), 0.01);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let (area, vol) = area_and_volume(&out.value);
        let exp_area = 2.0 * (l * w - PI * r * r) + 2.0 * (l + w) * h + 2.0 * PI * r * h;
        let exp_vol = (l * w - PI * r * r) * h;
        assert!(rel_close(area, exp_area, 2e-3), "area {area} vs {exp_area}");
        assert!(rel_close(vol, exp_vol, 2e-3), "volume {vol} vs {exp_vol}");
    }

    /// Edges used by other than two triangles, after merging the vertices that share a position (every
    /// face has its own vertices). A closed shell has none: each edge is shared by exactly two faces.
    fn edges_not_shared_by_two(meshes: &[Mesh]) -> usize {
        let mut ids: HashMap<[i64; 3], usize> = HashMap::new();
        let mut uses: HashMap<(usize, usize), usize> = HashMap::new();
        for m in meshes {
            let canon: Vec<usize> = m
                .positions
                .iter()
                .map(|p| {
                    let key = p.map(|c| (f64::from(c) * 1e5).round() as i64);
                    let next = ids.len();
                    *ids.entry(key).or_insert(next)
                })
                .collect();
            for t in m.indices.chunks(3) {
                let v = [canon[t[0] as usize], canon[t[1] as usize], canon[t[2] as usize]];
                for k in 0..3 {
                    let (a, b) = (v[k], v[(k + 1) % 3]);
                    if a != b {
                        *uses.entry((a.min(b), a.max(b))).or_default() += 1;
                    }
                }
            }
        }
        uses.values().filter(|&&n| n != 2).count()
    }

    /// Faces that meet along an edge share its sampled points, and refinement never splits an edge of a
    /// loop: a closed solid has no open edges (no T-junction cracks) and no duplicate faces.
    #[test]
    fn closed_solids_are_watertight_across_their_faces() {
        let cases = [
            ("box", box_step(2.0, 3.0, 4.0)),
            ("cylinder", cylinder_step(1.5, 4.0)),
            ("plate with a hole", plate_step(10.0, 6.0, 1.0, 5.0, 3.0, 1.2)),
        ];
        for (name, text) in cases {
            let imp = run(&text, 0.01);
            assert!(imp.warnings.is_empty(), "{name}: {:?}", imp.warnings);
            assert_eq!(edges_not_shared_by_two(&imp.value), 0, "{name} has open or doubled edges");
        }
    }

    #[test]
    fn length_unit_in_metres_scales_to_mm() {
        let mut g = Gen::new();
        g.unit = "SI_UNIT($,.METRE.)".into();
        box_into(&mut g, 0.01, 0.02, 0.03);
        let out = run(&g.s, 0.01);
        let (_, vol) = area_and_volume(&out.value);
        assert!(rel_close(vol, 6000.0, 1e-6), "volume {vol}");
    }

    #[test]
    fn a_placed_rep_and_a_mapped_item_are_moved_by_their_transforms() {
        // The cube rep is placed by a relation at +100 x and, through MAPPED_ITEM, at +200 y.
        let mut g = Gen::new();
        let rep = box_into(&mut g, 10.0, 10.0, 10.0);
        let (o, z, x) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let a_child = g.axis(o, z, x);
        let a_parent = g.axis([100.0, 0.0, 0.0], z, x);
        let idt = g.emit(format!("ITEM_DEFINED_TRANSFORMATION('','',#{a_child},#{a_parent})"));
        let a_origin = g.axis(o, z, x);
        let a_target = g.axis([0.0, 200.0, 0.0], z, x);
        let map = g.emit(format!("REPRESENTATION_MAP(#{a_origin},#{rep})"));
        let mapped = g.emit(format!("MAPPED_ITEM('',#{map},#{a_target})"));
        let parent = g.emit(format!("SHAPE_REPRESENTATION('',(#{mapped}),$)"));
        g.emit(format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{rep},#{parent}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())"
        ));
        let out = run(&g.s, 0.01);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 2.0 * 600.0, 1e-6), "two cubes expected, area {area}");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &out.value {
            let (l, h) = m.bounds();
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(h[k]);
            }
        }
        assert_eq!(lo, [0.0, 0.0, 0.0]);
        assert_eq!(hi, [110.0, 210.0, 10.0]);
    }

    #[test]
    fn standalone_shape_relation_links_the_brep_and_each_instance_is_placed_once() {
        // The Solid Edge layout of a pin header: the B-rep sits in its own rep, linked to the part rep by a
        // plain SHAPE_REPRESENTATION_RELATIONSHIP; the part rep is placed twice in the assembly.
        let mut g = Gen::new();
        let brep = box_into(&mut g, 10.0, 10.0, 10.0);
        let (o, z, x) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let a_item = g.axis(o, z, x);
        let part = g.emit(format!("SHAPE_REPRESENTATION('',(#{a_item}),$)"));
        g.emit(format!("SHAPE_REPRESENTATION_RELATIONSHIP('','',#{part},#{brep})"));
        let a_child = g.axis(o, z, x);
        let a_here = g.axis([100.0, 0.0, 0.0], z, x);
        let a_there = g.axis([0.0, 200.0, 0.0], z, x);
        let idt1 = g.emit(format!("ITEM_DEFINED_TRANSFORMATION('','',#{a_child},#{a_here})"));
        let idt2 = g.emit(format!("ITEM_DEFINED_TRANSFORMATION('','',#{a_child},#{a_there})"));
        let asm_item = g.axis(o, z, x);
        let asm = g.emit(format!("SHAPE_REPRESENTATION('',(#{asm_item}),$)"));
        for idt in [idt1, idt2] {
            g.emit(format!(
                "(REPRESENTATION_RELATIONSHIP('','',#{part},#{asm}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())"
            ));
        }
        let out = run(&g.s, 0.01);
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        // Two boxes, one at +100 x and one at +200 y; none left at the origin.
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 2.0 * 600.0, 1e-6), "two boxes expected, area {area}");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &out.value {
            let (l, h) = m.bounds();
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(h[k]);
            }
        }
        assert_eq!(lo, [0.0, 0.0, 0.0]);
        assert_eq!(hi, [110.0, 210.0, 10.0]);
    }

    #[test]
    fn one_solid_in_two_top_level_representations_is_drawn_once() {
        // A brep held by two root representations (an ADVANCED_BREP and a plain SHAPE_REPRESENTATION, both
        // defined for the product) must not be drawn twice.
        let mut g = Gen::new();
        box_into(&mut g, 10.0, 10.0, 10.0);
        let solid = g.last_solid;
        g.emit(format!("SHAPE_REPRESENTATION('',(#{solid}),$)"));
        let out = run(&g.s, 0.01);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 600.0, 1e-6), "one box expected, area {area}");
    }

    #[test]
    fn a_solid_placed_by_the_assembly_is_not_drawn_again_from_a_standalone_rep() {
        // Creo: the part's B-rep rep is placed (turned Y-up to Z-up) by the assembly, and the same solid is listed
        // again in a plain SHAPE_REPRESENTATION of the part. Only the placed copy is drawn.
        let mut g = Gen::new();
        let rep = box_into(&mut g, 10.0, 20.0, 5.0);
        let solid = g.last_solid;
        g.emit(format!("SHAPE_REPRESENTATION('',(#{solid}),$)"));
        let (o, z, x) = ([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let a_child = g.axis(o, z, x);
        let a_parent = g.axis(o, [0.0, -1.0, 0.0], x);
        let idt = g.emit(format!("ITEM_DEFINED_TRANSFORMATION('','',#{a_child},#{a_parent})"));
        let asm_item = g.axis(o, z, x);
        let asm = g.emit(format!("SHAPE_REPRESENTATION('',(#{asm_item}),$)"));
        g.emit(format!(
            "(REPRESENTATION_RELATIONSHIP('','',#{rep},#{asm}) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{idt}) SHAPE_REPRESENTATION_RELATIONSHIP())"
        ));
        let out = run(&g.s, 0.01);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 2.0 * (200.0 + 50.0 + 100.0), 1e-6), "one box expected, area {area}");
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for m in &out.value {
            let (l, h) = m.bounds();
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(h[k]);
            }
        }
        assert_eq!((lo[2], hi[2]), (0.0, 20.0), "the turned copy: its 20 mm side is now the height");
    }

    #[test]
    fn styled_solid_takes_its_colour_and_unstyled_is_grey() {
        let mut g = Gen::new();
        box_into(&mut g, 10.0, 10.0, 10.0);
        let solid = g.last_solid;
        let col = g.emit("COLOUR_RGB('',1.,0.,0.)".into());
        let fac = g.emit(format!("FILL_AREA_STYLE_COLOUR('',#{col})"));
        let fa = g.emit(format!("FILL_AREA_STYLE('',(#{fac}))"));
        let sfa = g.emit(format!("SURFACE_STYLE_FILL_AREA(#{fa})"));
        let psa = g.emit(format!("PRESENTATION_STYLE_ASSIGNMENT((#{sfa}))"));
        g.emit(format!("STYLED_ITEM('',(#{psa}),#{solid})"));
        let out = run(&g.s, 0.01);
        assert_eq!(out.value.len(), 1, "one colour group");
        assert_eq!(out.value[0].color, [255, 0, 0, 255]);
        let plain = run(&box_step(10.0, 10.0, 10.0), 0.01);
        assert_eq!(plain.value[0].color, GREY);
    }

    #[test]
    fn a_face_with_an_unknown_surface_is_skipped_and_reported() {
        let mut g = Gen::new();
        let c = |x: f64, y: f64, z: f64| [x, y, z];
        let (l, w, h) = (10.0, 10.0, 10.0);
        let quads: [(V, [V; 4]); 6] = [
            ([0.0, 0.0, -1.0], [c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, w, 0.0), c(0.0, w, 0.0)]),
            ([0.0, 0.0, 1.0], [c(0.0, 0.0, h), c(l, 0.0, h), c(l, w, h), c(0.0, w, h)]),
            ([0.0, -1.0, 0.0], [c(0.0, 0.0, 0.0), c(l, 0.0, 0.0), c(l, 0.0, h), c(0.0, 0.0, h)]),
            ([0.0, 1.0, 0.0], [c(0.0, w, 0.0), c(l, w, 0.0), c(l, w, h), c(0.0, w, h)]),
            ([-1.0, 0.0, 0.0], [c(0.0, 0.0, 0.0), c(0.0, w, 0.0), c(0.0, w, h), c(0.0, 0.0, h)]),
            ([1.0, 0.0, 0.0], [c(l, 0.0, 0.0), c(l, w, 0.0), c(l, w, h), c(l, 0.0, h)]),
        ];
        let mut fs = Vec::new();
        for (k, (n, q)) in quads.iter().enumerate() {
            if k == 1 {
                // The top face on an offset surface of its plane, which the reader does not know.
                let r = g.ring(q, *n);
                let b = g.bound(&r);
                let pl_text = g.plane([0.0, 0.0, h], *n);
                let pl = g.emit(pl_text);
                fs.push(g.face(&[b], format!("OFFSET_SURFACE('',#{pl},.T.)"), true));
            } else {
                fs.push(g.poly_face(q, *n));
            }
        }
        g.finish(&fs, "box");
        let out = run(&g.s, 0.01);
        assert!(out.warnings.iter().any(|w| w.contains("OFFSET_SURFACE")), "{:?}", out.warnings);
        let (area, _) = area_and_volume(&out.value);
        assert!(rel_close(area, 500.0, 1e-6), "five faces expected, area {area}");
    }

    #[test]
    fn surfaces_invert_their_own_points() {
        let fr = Frame {
            o: [1.0, 2.0, 3.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        };
        let fr2 = Frame {
            o: [0.0; 3],
            x: unit([1.0, 1.0, 0.0]),
            y: unit([-1.0, 1.0, 0.0]),
            z: [0.0, 0.0, 1.0],
        };
        let line = Curve::Line {
            p: [2.0, 0.0, 0.0],
            d: [0.0, 0.0, 4.0],
        };
        let circ = Curve::Circle { f: fr2, r: 3.0 };
        let surfs = [
            Surf::Cyl { f: fr, r: 2.5 },
            Surf::Cone {
                f: fr,
                r: 1.0,
                sa: 0.3f64.sin(),
                ca: 0.3f64.cos(),
            },
            Surf::Sphere { f: fr, r: 4.0 },
            Surf::Torus { f: fr, big: 5.0, small: 1.0 },
            Surf::Revol { f: fr2, prof: line.clone() },
            Surf::Extr {
                d: [0.0, 0.0, 1.0],
                prof: circ.clone(),
            },
        ];
        for s in &surfs {
            for &(u, v) in &[(0.3, 0.2), (1.9, -0.7), (4.0, 0.9)] {
                let (p, _) = s.eval(u, v);
                let [u2, v2] = s.inv(p);
                let (p2, _) = s.eval(u2, v2);
                assert!(dist(p, p2) < 1e-6, "roundtrip {p:?} {p2:?}");
            }
        }
    }

    #[test]
    fn ear_clipping_with_a_hole_covers_the_square_minus_the_hole() {
        // Square 10×10 with a 4×4 hole, CCW outer and CW hole.
        let uv: Vec<Uv> = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [0.0, 10.0],
            [3.0, 3.0],
            [3.0, 7.0],
            [7.0, 7.0],
            [7.0, 3.0],
        ];
        let outer = vec![0, 1, 2, 3];
        let hole = vec![4, 5, 6, 7];
        let ring = bridge(&uv, outer, vec![hole]).unwrap();
        let tris = ear_clip(
            &Pool {
                p3: uv.iter().map(|q| [q[0], q[1], 0.0]).collect(),
                uv: uv.clone(),
            },
            &ring,
        )
        .unwrap();
        assert_eq!(tris.len(), 8);
        let area: f64 = tris.iter().map(|t| cross2(uv[t[0]], uv[t[1]], uv[t[2]]).abs() * 0.5).sum();
        assert!((area - 84.0).abs() < 1e-9, "area {area}");
    }

    #[test]
    fn argmin_finds_the_minimum_of_a_parabola() {
        let t = argmin((-5.0, 5.0), &|t| (t - 1.25).powi(2));
        assert!((t - 1.25).abs() < 1e-6, "{t}");
    }

    /// Every installed KiCad STEP model (100 spread over the library), read end to end. Run with
    /// `cargo test --release -- --ignored step_models_installed --nocapture`.
    /// Prints the faces skipped by surface type. Needs the parser (`p21::parse`).
    /// A closed B-spline surface (cubic in u, first and last control rows equal: the u boundaries are one
    /// closed curve; a quadratic would retrace itself), an open one (last row moved) and the entities they
    /// use. Hand-written STEP.
    const CLOSED_BSPLINE_STEP: &str = "\
#11=CARTESIAN_POINT('',(10.,0.,0.));
#12=CARTESIAN_POINT('',(10.,0.,5.));
#13=CARTESIAN_POINT('',(0.,10.,0.));
#14=CARTESIAN_POINT('',(0.,10.,5.));
#15=CARTESIAN_POINT('',(-10.,-5.,0.));
#16=CARTESIAN_POINT('',(-10.,-5.,5.));
#10=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,((#11,#12),(#13,#14),(#15,#16),(#11,#12)),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
#20=B_SPLINE_SURFACE_WITH_KNOTS('',3,1,((#11,#12),(#13,#14),(#15,#16),(#15,#16)),.UNSPECIFIED.,.F.,.F.,.F.,(4,4),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);
";

    #[test]
    fn closed_bspline_loop_is_unwrapped_across_its_seam() {
        let file = read(CLOSED_BSPLINE_STEP);
        let surf = surface_of(&file, 10, None).unwrap();
        let Surf::Bspline(s, per) = &surf else { panic!("not a B-spline") };
        assert_eq!(*per, [1.0, 0.0], "closed in u, open in v");
        let Ok(Surf::Bspline(_, open)) = surface_of(&file, 20, None) else {
            panic!("not a B-spline")
        };
        assert_eq!(open, [0.0, 0.0], "a net whose ends differ is not periodic");
        // A loop that runs from u = 0.7 to u = 1.3, across the seam u = 0 ≡ 1: 3D points are sampled on it.
        let pts: Vec<V> = (0..=40)
            .map(|k| {
                let u = 0.7 + 0.6 * k as f64 / 40.0;
                nurbs::surface_point(s, u.rem_euclid(1.0), 0.5).0
            })
            .collect();
        let uvs = map_loops(&surf, &[pts]);
        let jump = uvs[0].windows(2).map(|w| (w[1][0] - w[0][0]).abs()).fold(0.0, f64::max);
        assert!(jump < 0.05, "the parameter jumps by {jump} at the seam: the loop was not unwrapped");
        let span = uvs[0][uvs[0].len() - 1][0] - uvs[0][0][0];
        assert!((span - 0.6).abs() < 0.05, "the loop should cover 0.6 of the domain, covers {span}");
    }

    #[test]
    fn a_zero_area_slit_is_removed_from_a_ring_before_triangulation() {
        // Unit square whose bottom edge runs out to (0.8, 0) and back to (0.6, 0): a slit with no area.
        let uv: Vec<Uv> = vec![[0.0, 0.0], [0.5, 0.0], [0.8, 0.0], [0.6, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut ring: Vec<usize> = (0..uv.len()).collect();
        clean_spikes(&uv, &mut ring);
        assert_eq!(ring, vec![0, 1, 3, 4, 5, 6]);
        let pts: Vec<Uv> = ring.iter().map(|&i| uv[i]).collect();
        assert!((signed_area(&pts) - 1.0).abs() < 1e-12);
        // A repeated corner goes too; a plain square is left alone.
        let mut dup: Vec<usize> = vec![0, 1, 1, 2, 3];
        let sq: Vec<Uv> = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        clean_spikes(&sq, &mut dup);
        assert_eq!(dup, vec![0, 1, 2, 3]);
        let mut plain: Vec<usize> = vec![0, 1, 2, 3];
        clean_spikes(&sq, &mut plain);
        assert_eq!(plain, vec![0, 1, 2, 3]);
    }
}
