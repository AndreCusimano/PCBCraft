//! B-spline / NURBS curves and surfaces: evaluation (de Boor / Cox–de Boor basis
//! functions), derivatives for normals, knot vectors from STEP's (multiplicities, knots) form, rational
//! weights (homogeneous coordinates), inversion (point → parameters) and tolerance-driven sampling.
//! Clean-room: textbook material (Cox–de Boor recursion, rational B-splines as homogeneous coordinates).
//!
//! Conventions: a curve with `n` control points and degree `p` has `n + p + 1` knots; its domain is
//! `[knots[p], knots[n]]`. Surfaces are the tensor product with `points[u][v]`.

use super::p21::{Param, P21};

/// A B-spline curve: degree, control points (x, y, z), weights (empty = non-rational), full knot vector.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub degree: usize,
    pub points: Vec<[f64; 3]>,
    pub weights: Vec<f64>,
    pub knots: Vec<f64>,
}

/// A B-spline surface: degrees (u, v), control net `points[u][v]`, weights (same shape or empty),
/// full knot vectors in u and v.
#[derive(Clone, Debug, PartialEq)]
pub struct Surface {
    pub degree: (usize, usize),
    pub points: Vec<Vec<[f64; 3]>>,
    pub weights: Vec<Vec<f64>>,
    pub knots_u: Vec<f64>,
    pub knots_v: Vec<f64>,
    /// The coarse grid of `invert` (it depends only on the surface), built on first use.
    pub seeds: SeedCache,
}

/// Lazily built seed grid of a surface: (point, u, v) on a regular (G + 1)² parameter grid. It is a
/// cache, so two surfaces compare equal whatever their caches hold.
#[derive(Clone, Default)]
pub struct SeedCache(std::cell::OnceCell<Vec<(V3, f64, f64)>>, std::cell::OnceCell<f64>);

impl PartialEq for SeedCache {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for SeedCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SeedCache")
    }
}

type V3 = [f64; 3];

/// Largest degree evaluated with stack buffers (higher degrees fall back to heap buffers).
const MAX_DEG: usize = 15;

/// Expands STEP's (multiplicities, distinct knots) into a full knot vector.
/// Non-positive multiplicities contribute nothing; a length mismatch uses the shorter list.
pub fn expand_knots(mults: &[i64], knots: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for (m, k) in mults.iter().zip(knots) {
        for _ in 0..(*m).max(0) {
            out.push(*k);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Small vector helpers
// ---------------------------------------------------------------------------------------------

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mul(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn dist2(a: V3, b: V3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

/// Distance from `p` to the segment `a`–`b`.
fn dist_to_segment(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    if l2 <= 0.0 {
        return norm(sub(p, a));
    }
    let t = (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0);
    norm(sub(p, add(a, mul(ab, t))))
}

// ---------------------------------------------------------------------------------------------
// Basis functions
// ---------------------------------------------------------------------------------------------

/// Index `k` of the knot span with `knots[k] <= t < knots[k + 1]`; at the upper end of the domain the
/// last span `n` is returned. `n` is the number of control points minus one.
fn find_span(p: usize, knots: &[f64], n: usize, t: f64) -> usize {
    if t >= knots[n + 1] {
        return n;
    }
    if t <= knots[p] {
        return p;
    }
    let (mut lo, mut hi) = (p, n + 1);
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if t < knots[mid] {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    lo
}

/// `basis_funs` into `n` (at least `p + 1` long) without allocating for degrees up to `MAX_DEG`.
fn basis_into(knots: &[f64], k: usize, t: f64, p: usize, n: &mut [f64]) {
    if p > MAX_DEG {
        let (mut l, mut r) = (vec![0.0; p + 1], vec![0.0; p + 1]);
        return basis_core(knots, k, t, p, n, &mut l, &mut r);
    }
    let (mut l, mut r) = ([0.0; MAX_DEG + 1], [0.0; MAX_DEG + 1]);
    basis_core(knots, k, t, p, n, &mut l, &mut r)
}

fn basis_core(knots: &[f64], k: usize, t: f64, p: usize, n: &mut [f64], left: &mut [f64], right: &mut [f64]) {
    n[0] = 1.0;
    for j in 1..=p {
        left[j] = t - knots[k + 1 - j];
        right[j] = knots[k + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let den = right[r + 1] + left[j - r];
            let temp = if den != 0.0 { n[r] / den } else { 0.0 };
            n[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        n[j] = saved;
    }
}

/// First basis index, values and first derivatives of the `p + 1` non-zero basis functions at `t`.
/// Derivative: `N'_{i,p} = p (N_{i,p-1}/(u_{i+p}-u_i) - N_{i+1,p-1}/(u_{i+p+1}-u_{i+1}))`.
fn basis_with_deriv(knots: &[f64], nctrl: usize, p: usize, t: f64) -> (usize, Vec<f64>, Vec<f64>) {
    let (mut n, mut dn) = (vec![0.0; p + 1], vec![0.0; p + 1]);
    let first = basis_deriv_into(knots, nctrl, p, t, &mut n, &mut dn);
    (first, n, dn)
}

/// `basis_with_deriv` into `n` and `dn` (at least `p + 1` long); returns the first basis index. No
/// allocation for degrees up to `MAX_DEG`.
fn basis_deriv_into(knots: &[f64], nctrl: usize, p: usize, t: f64, n: &mut [f64], dn: &mut [f64]) -> usize {
    let k = find_span(p, knots, nctrl - 1, t);
    basis_into(knots, k, t, p, n);
    dn[..=p].fill(0.0);
    if p > 0 {
        let mut heap = Vec::new();
        let mut stack = [0.0; MAX_DEG + 1];
        let l: &mut [f64] = if p > MAX_DEG {
            heap.resize(p + 1, 0.0);
            &mut heap
        } else {
            &mut stack
        };
        basis_into(knots, k, t, p - 1, l);
        for r in 0..=p {
            let i = k - p + r;
            let a = if r >= 1 { l[r - 1] } else { 0.0 };
            let b = if r < p { l[r] } else { 0.0 };
            let d1 = knots[i + p] - knots[i];
            let d2 = knots[i + p + 1] - knots[i + 1];
            let t1 = if d1 > 0.0 { a / d1 } else { 0.0 };
            let t2 = if d2 > 0.0 { b / d2 } else { 0.0 };
            dn[r] = p as f64 * (t1 - t2);
        }
    }
    k - p
}

// ---------------------------------------------------------------------------------------------
// Curves
// ---------------------------------------------------------------------------------------------

/// Cheap shape check used on every evaluation (the public constructors validate the knots fully).
fn curve_shape_ok(c: &Curve) -> bool {
    let n = c.points.len();
    n > c.degree && c.knots.len() == n + c.degree + 1 && (c.weights.is_empty() || c.weights.len() == n)
}

/// Full validation: shape plus non-decreasing knots.
fn curve_valid(c: &Curve) -> bool {
    curve_shape_ok(c) && c.knots.windows(2).all(|w| w[0] <= w[1])
}

fn curve_domain_of(c: &Curve) -> (f64, f64) {
    (c.knots[c.degree], c.knots[c.points.len()])
}

/// Homogeneous evaluation: returns `(A, W, A', W')` with `C = A / W` (rational) and the same
/// derivatives with respect to the parameter. Non-rational curves have `W = 1`.
fn curve_homog(c: &Curve, t: f64) -> (V3, f64, V3, f64) {
    let (first, n, dn) = basis_with_deriv(&c.knots, c.points.len(), c.degree, t);
    let (mut a, mut w, mut da, mut dw) = ([0.0; 3], 0.0, [0.0; 3], 0.0);
    for r in 0..=c.degree {
        let i = first + r;
        let wi = if c.weights.is_empty() { 1.0 } else { c.weights[i] };
        let p = mul(c.points[i], wi);
        let b = n[r];
        let db = dn[r];
        a = add(a, mul(p, b));
        w += wi * b;
        da = add(da, mul(p, db));
        dw += wi * db;
    }
    (a, w, da, dw)
}

/// Point on a curve at parameter t (clamped to the knot range).
pub fn curve_point(c: &Curve, t: f64) -> [f64; 3] {
    if !curve_shape_ok(c) {
        return [0.0; 3];
    }
    let (lo, hi) = curve_domain_of(c);
    let t = t.clamp(lo, hi);
    let (a, w, _, _) = curve_homog(c, t);
    if w == 0.0 {
        a
    } else {
        mul(a, 1.0 / w)
    }
}

/// First derivative dC/dt at parameter t (clamped to the knot range); quotient rule for rational curves.
pub fn curve_derivative(c: &Curve, t: f64) -> [f64; 3] {
    if !curve_shape_ok(c) {
        return [0.0; 3];
    }
    let (lo, hi) = curve_domain_of(c);
    let t = t.clamp(lo, hi);
    let (a, w, da, dw) = curve_homog(c, t);
    if w == 0.0 {
        return [0.0; 3];
    }
    let s = mul(a, 1.0 / w);
    mul(sub(da, mul(s, dw)), 1.0 / w)
}

/// Distance test used by the adaptive refinement: the midpoint and 7 interior points of `[a, b]`
/// lie within `tol` of the chord `f(a)`–`f(b)`.
fn chord_ok(f: &dyn Fn(f64) -> V3, a: f64, b: f64, tol: f64) -> bool {
    let pa = f(a);
    let pb = f(b);
    (1..8).all(|k| {
        let t = a + (b - a) * k as f64 / 8.0;
        dist_to_segment(f(t), pa, pb) <= tol
    })
}

/// Upper bound on the number of samples produced along one direction.
const MAX_SAMPLES: usize = 4000;

/// Adaptive bisection of `[a, b]`: pushes every accepted parameter up to and including `b` onto
/// `out` (the caller has already pushed `a`).
fn refine(a: f64, b: f64, ok: &dyn Fn(f64, f64) -> bool, depth: u32, out: &mut Vec<f64>) {
    if depth >= 24 || out.len() >= MAX_SAMPLES || ok(a, b) {
        out.push(b);
        return;
    }
    let m = 0.5 * (a + b);
    refine(a, m, ok, depth + 1, out);
    refine(m, b, ok, depth + 1, out);
}

/// Unique knot values strictly inside `(lo, hi)`, framed by `lo` and `hi`: the span breakpoints.
fn knot_breaks(knots: &[f64], lo: f64, hi: f64) -> Vec<f64> {
    let mut v = vec![lo];
    for &k in knots {
        if k > lo && k < hi && k > *v.last().unwrap_or(&lo) {
            v.push(k);
        }
    }
    v.push(hi);
    v
}

/// Curve parameters, sorted, from the domain start to its end, so that the chord between
/// consecutive samples deviates from the curve by at most `tol_mm` (checked at interior points of
/// every chord). Starts from the knot spans and bisects where the curve bends too much.
pub fn curve_length_samples(c: &Curve, tol_mm: f64) -> Vec<f64> {
    if !curve_shape_ok(c) {
        return vec![0.0, 1.0];
    }
    let (lo, hi) = curve_domain_of(c);
    let f = |t: f64| curve_point(c, t);
    let ok = |a: f64, b: f64| chord_ok(&f, a, b, tol_mm);
    let breaks = knot_breaks(&c.knots, lo, hi);
    let mut out = vec![breaks[0]];
    for w in breaks.windows(2) {
        refine(w[0], w[1], &ok, 0, &mut out);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Surfaces
// ---------------------------------------------------------------------------------------------

/// Cheap shape check (rows, knot counts, weight shape); knots' ordering is checked on conversion.
fn surface_shape_ok(s: &Surface) -> bool {
    let Some(first) = s.points.first() else {
        return false;
    };
    let nu = s.points.len();
    let nv = first.len();
    let (pu, pv) = s.degree;
    nv > 0
        && s.points.iter().all(|r| r.len() == nv)
        && nu > pu
        && nv > pv
        && s.knots_u.len() == nu + pu + 1
        && s.knots_v.len() == nv + pv + 1
        && (s.weights.is_empty() || (s.weights.len() == nu && s.weights.iter().all(|r| r.len() == nv)))
}

fn surface_valid(s: &Surface) -> bool {
    surface_shape_ok(s) && s.knots_u.windows(2).all(|w| w[0] <= w[1]) && s.knots_v.windows(2).all(|w| w[0] <= w[1])
}

/// Period of each parameter of a closed surface: the domain width in a direction whose first and last
/// control rows (u) or columns (v) coincide, so that the two boundary curves of the direction are the
/// same curve and the surface wraps around. 0 for an open direction (or a malformed net).
pub fn closed_periods(s: &Surface) -> [f64; 2] {
    if !surface_shape_ok(s) {
        return [0.0, 0.0];
    }
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    let nu = s.points.len();
    let nv = s.points[0].len();
    // Non-rational nets have no weights: every weight is 1.
    let weight = |i: usize, j: usize| s.weights.get(i).and_then(|r| r.get(j)).copied().unwrap_or(1.0);
    let same_point = |i: usize, j: usize, k: usize, l: usize| -> bool {
        let (a, b) = (s.points[i][j], s.points[k][l]);
        let (wa, wb) = (weight(i, j), weight(k, l));
        (0..3).all(|c| (a[c] - b[c]).abs() <= 1e-9 * (1.0 + a[c].abs())) && (wa - wb).abs() <= 1e-9 * (1.0 + wa.abs())
    };
    let closed_u = nu >= 3 && (0..nv).all(|j| same_point(0, j, nu - 1, j));
    let closed_v = nv >= 3 && (0..nu).all(|i| same_point(i, 0, i, nv - 1));
    [if closed_u { u1 - u0 } else { 0.0 }, if closed_v { v1 - v0 } else { 0.0 }]
}

/// Parameter domain ((u0, u1), (v0, v1)) of a surface.
pub fn surface_domain(s: &Surface) -> ((f64, f64), (f64, f64)) {
    if !surface_shape_ok(s) {
        return ((0.0, 1.0), (0.0, 1.0));
    }
    let (pu, pv) = s.degree;
    let nu = s.points.len();
    let nv = s.points[0].len();
    ((s.knots_u[pu], s.knots_u[nu]), (s.knots_v[pv], s.knots_v[nv]))
}

/// Point S, and partial derivatives Su, Sv, at (u, v) (assumed inside the domain). The partials come
/// from the derivative of the basis functions, which is the same as using derivative control points.
/// Rational: S = A / W with the quotient rule applied to each partial.
fn surface_eval(s: &Surface, u: f64, v: f64) -> (V3, V3, V3) {
    let (pu, pv) = s.degree;
    if pu > MAX_DEG || pv > MAX_DEG {
        let (fu, nu, dnu) = basis_with_deriv(&s.knots_u, s.points.len(), pu, u);
        let (fv, mv, dmv) = basis_with_deriv(&s.knots_v, s.points[0].len(), pv, v);
        return surface_sum(s, (fu, &nu, &dnu), (fv, &mv, &dmv));
    }
    let mut b = [[0.0; MAX_DEG + 1]; 4];
    let [nu, dnu, mv, dmv] = &mut b;
    let fu = basis_deriv_into(&s.knots_u, s.points.len(), pu, u, nu, dnu);
    let fv = basis_deriv_into(&s.knots_v, s.points[0].len(), pv, v, mv, dmv);
    surface_sum(s, (fu, nu, dnu), (fv, mv, dmv))
}

/// The tensor sums of `surface_eval` from the basis values and derivatives of both directions.
fn surface_sum(s: &Surface, (fu, nu, dnu): (usize, &[f64], &[f64]), (fv, mv, dmv): (usize, &[f64], &[f64])) -> (V3, V3, V3) {
    let (pu, pv) = s.degree;
    let (mut a, mut w) = ([0.0; 3], 0.0);
    let (mut au, mut wu) = ([0.0; 3], 0.0);
    let (mut av, mut wv) = ([0.0; 3], 0.0);
    for r in 0..=pu {
        for q in 0..=pv {
            let (i, j) = (fu + r, fv + q);
            let wt = if s.weights.is_empty() { 1.0 } else { s.weights[i][j] };
            let p = mul(s.points[i][j], wt);
            let b = nu[r] * mv[q];
            let bu = dnu[r] * mv[q];
            let bv = nu[r] * dmv[q];
            a = add(a, mul(p, b));
            w += wt * b;
            au = add(au, mul(p, bu));
            wu += wt * bu;
            av = add(av, mul(p, bv));
            wv += wt * bv;
        }
    }
    if w == 0.0 {
        return ([0.0; 3], [0.0; 3], [0.0; 3]);
    }
    let s0 = mul(a, 1.0 / w);
    let su = mul(sub(au, mul(s0, wu)), 1.0 / w);
    let sv = mul(sub(av, mul(s0, wv)), 1.0 / w);
    (s0, su, sv)
}

/// Unit cross product of two partials, or None when they are (numerically) parallel or zero. The test
/// is relative to the longer partial, so a collapsed row (a pole) is detected even when roundoff leaves
/// a tiny non-zero partial.
fn nondegenerate(a: V3, b: V3) -> Option<V3> {
    let c = cross(a, b);
    let m = norm(a).max(norm(b));
    let cn = norm(c);
    if m > 0.0 && cn > 1e-9 * m * m {
        Some(mul(c, 1.0 / cn))
    } else {
        None
    }
}

/// Unit normal at (u, v). At degenerate points (poles, collapsed rows) the normals of nearby
/// parameters are averaged, with growing offsets, so the result is the limit of the normal.
fn normal_at(s: &Surface, u: f64, v: f64, su: V3, sv: V3) -> V3 {
    if let Some(n) = nondegenerate(su, sv) {
        return n;
    }
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    let (du, dv) = (u1 - u0, v1 - v0);
    for h in [1e-6, 1e-4, 1e-3, 1e-2, 1e-1] {
        let mut acc = [0.0; 3];
        for (uu, vv) in [(u + h * du, v), (u - h * du, v), (u, v + h * dv), (u, v - h * dv)] {
            let uu = uu.clamp(u0, u1);
            let vv = vv.clamp(v0, v1);
            if uu == u && vv == v {
                continue;
            }
            let (_, a, b) = surface_eval(s, uu, vv);
            if let Some(n) = nondegenerate(a, b) {
                acc = add(acc, n);
            }
        }
        if norm(acc) > 1e-9 {
            return mul(acc, 1.0 / norm(acc));
        }
    }
    [0.0, 0.0, 1.0]
}

/// Point and unit normal on a surface at (u, v) (clamped to the domain). The normal is Su x Sv.
pub fn surface_point(s: &Surface, u: f64, v: f64) -> ([f64; 3], [f64; 3]) {
    if !surface_shape_ok(s) {
        return ([0.0; 3], [0.0, 0.0, 1.0]);
    }
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    let u = u.clamp(u0, u1);
    let v = v.clamp(v0, v1);
    let (p, su, sv) = surface_eval(s, u, v);
    (p, normal_at(s, u, v, su, sv))
}

/// Closest parameters (u, v) of a 3D point on the surface (Newton from a coarse grid), for mapping
/// trimming loops given in 3D into the parameter plane.
///
/// A 17x17 grid picks the four closest seeds; each is refined by damped Gauss–Newton on the squared
/// distance (a backtracking step keeps the distance decreasing, parameters stay in the domain). The
/// best result wins. A point off the surface returns the closest point on its boundary-clamped set.
pub fn invert(s: &Surface, p: [f64; 3]) -> (f64, f64) {
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    if !surface_shape_ok(s) {
        return (u0, v0);
    }
    const G: usize = 16;
    let grid = s.seeds.0.get_or_init(|| {
        let mut g = Vec::with_capacity((G + 1) * (G + 1));
        for i in 0..=G {
            for j in 0..=G {
                let u = u0 + (u1 - u0) * i as f64 / G as f64;
                let v = v0 + (v1 - v0) * j as f64 / G as f64;
                g.push((surface_eval(s, u, v).0, u, v));
            }
        }
        g
    });
    // The four closest seeds, in the order a stable sort by distance would give them.
    let top = closest_four(grid.iter().map(|(q, u, v)| (dist2(*q, p), *u, *v)));
    let mut best = (f64::INFINITY, top[0].1, top[0].2);
    for &(_, u, v) in &top {
        let (uu, vv, d) = newton_invert(s, p, u, v, (u0, u1), (v0, v1));
        if d < best.0 {
            best = (d, uu, vv);
        }
    }
    (best.1, best.2)
}

/// `invert` with a hint: the parameters of a point close to `p` (the previous point of a trimming
/// loop). Newton from the hint is kept when it lands on `p` (within 1e-7 of the surface's size);
/// otherwise the full grid search of `invert` runs. Consecutive loop points are close, so most points
/// skip the 17x17 grid and its four Newton runs.
pub fn invert_near(s: &Surface, p: [f64; 3], hint: Option<(f64, f64)>) -> (f64, f64) {
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    if let Some((hu, hv)) = hint.filter(|_| surface_shape_ok(s)) {
        let (lo, hi) = (u0.min(u1), u0.max(u1));
        let (vlo, vhi) = (v0.min(v1), v0.max(v1));
        let (u, v, d) = newton_invert(s, p, hu.clamp(lo, hi), hv.clamp(vlo, vhi), (u0, u1), (v0, v1));
        let size = *s.seeds.1.get_or_init(|| surface_size(s));
        if d <= (1e-7 * size).powi(2) {
            return (u, v);
        }
    }
    invert(s, p)
}

/// Diagonal of the box around the control points (the surface lies inside their hull).
fn surface_size(s: &Surface) -> f64 {
    let mut lo = [f64::MAX; 3];
    let mut hi = [f64::MIN; 3];
    for q in s.points.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if lo[0] > hi[0] {
        return 0.0;
    }
    norm(sub(hi, lo))
}

/// The four entries with the smallest first value (by `total_cmp`), in the order a stable sort gives:
/// among equal values the earlier entry comes first. Needs at least four entries.
fn closest_four(items: impl Iterator<Item = (f64, f64, f64)>) -> Vec<(f64, f64, f64)> {
    let mut top: Vec<(f64, f64, f64)> = Vec::with_capacity(5);
    for it in items {
        // After the last entry that is not greater (ties keep their arrival order).
        let at = top.iter().position(|t| it.0.total_cmp(&t.0) == std::cmp::Ordering::Less).unwrap_or(top.len());
        if at < 4 {
            top.insert(at, it);
            top.truncate(4);
        }
    }
    top
}

/// Damped Gauss–Newton on f(u, v) = |S(u, v) - p|^2. Returns (u, v, f).
fn newton_invert(s: &Surface, p: V3, mut u: f64, mut v: f64, (u0, u1): (f64, f64), (v0, v1): (f64, f64)) -> (f64, f64, f64) {
    let d2 = |u: f64, v: f64| {
        let (q, _, _) = surface_eval(s, u, v);
        dist2(q, p)
    };
    let mut cur = d2(u, v);
    let scale = (u1 - u0).abs() + (v1 - v0).abs();
    for _ in 0..60 {
        let (q, su, sv) = surface_eval(s, u, v);
        let r = sub(q, p);
        let g0 = dot(r, su);
        let g1 = dot(r, sv);
        let a = dot(su, su);
        let b = dot(su, sv);
        let c = dot(sv, sv);
        if a + c < 1e-30 {
            break;
        }
        let lam = 1e-12 * (a + c);
        let (a2, c2) = (a + lam, c + lam);
        let det = a2 * c2 - b * b;
        if det.is_nan() || det <= 0.0 {
            break;
        }
        let du = -(c2 * g0 - b * g1) / det;
        let dv = -(a2 * g1 - b * g0) / det;
        let mut step = 1.0;
        let mut moved = false;
        for _ in 0..30 {
            let nu = (u + step * du).clamp(u0, u1);
            let nv = (v + step * dv).clamp(v0, v1);
            let nd = d2(nu, nv);
            if nd < cur {
                let delta = (nu - u).abs() + (nv - v).abs();
                u = nu;
                v = nv;
                cur = nd;
                moved = true;
                if delta <= 1e-13 * scale.max(1e-300) {
                    return (u, v, cur);
                }
                break;
            }
            step *= 0.5;
        }
        if !moved {
            break;
        }
    }
    (u, v, cur)
}

/// Sample parameters (u grid, v grid) of a surface so that the chord error of the tensor grid is at
/// most `tol_mm`. The grids start from the knot spans; each span is bisected while an iso-line through
/// five positions of the other parameter (the edges, the quarter and the middle) deviates from its
/// chord by more than the tolerance. Curvature therefore sets the density, and flat directions stay
/// coarse (a linear direction keeps just its two ends).
pub fn surface_samples(s: &Surface, tol_mm: f64) -> (Vec<f64>, Vec<f64>) {
    if !surface_shape_ok(s) {
        return (vec![0.0, 1.0], vec![0.0, 1.0]);
    }
    let ((u0, u1), (v0, v1)) = surface_domain(s);
    let lines_v: Vec<f64> = (0..=4).map(|k| v0 + (v1 - v0) * k as f64 / 4.0).collect();
    let lines_u: Vec<f64> = (0..=4).map(|k| u0 + (u1 - u0) * k as f64 / 4.0).collect();

    let ok_u = |a: f64, b: f64| lines_v.iter().all(|&v| chord_ok(&|t| surface_eval(s, t, v).0, a, b, tol_mm));
    let ok_v = |a: f64, b: f64| lines_u.iter().all(|&u| chord_ok(&|t| surface_eval(s, u, t).0, a, b, tol_mm));

    let mut us = vec![u0];
    let ub = knot_breaks(&s.knots_u, u0, u1);
    for w in ub.windows(2) {
        refine(w[0], w[1], &ok_u, 0, &mut us);
    }
    let mut vs = vec![v0];
    let vb = knot_breaks(&s.knots_v, v0, v1);
    for w in vb.windows(2) {
        refine(w[0], w[1], &ok_v, 0, &mut vs);
    }
    (us, vs)
}

// ---------------------------------------------------------------------------------------------
// STEP (ISO 10303-42 B-spline entities) → Curve / Surface
// ---------------------------------------------------------------------------------------------

/// How the knot vector of an entity without explicit knots is formed.
#[derive(Clone, Copy)]
enum Basis {
    /// Clamped, single span (BEZIER_*).
    Bezier,
    /// Clamped with equally spaced interior knots (QUASI_UNIFORM_*, and plain B_SPLINE_* without knots).
    Quasi,
    /// Equally spaced knots 0, 1, 2, ... (UNIFORM_*); not clamped.
    Uniform,
}

fn basis_of(name: &str) -> Basis {
    match name {
        "BEZIER_CURVE" | "BEZIER_SURFACE" => Basis::Bezier,
        "UNIFORM_CURVE" | "UNIFORM_SURFACE" => Basis::Uniform,
        _ => Basis::Quasi,
    }
}

/// Knot vector of length `n + p + 1` for `n` control points of degree `p`.
fn default_knots(basis: Basis, n: usize, p: usize) -> Result<Vec<f64>, String> {
    if n <= p {
        return Err(format!("{n} control points is too few for degree {p}"));
    }
    Ok(match basis {
        Basis::Bezier => {
            if n != p + 1 {
                return Err(format!("a Bezier with degree {p} needs {} points, found {n}", p + 1));
            }
            let mut k = vec![0.0; p + 1];
            k.extend(vec![1.0; p + 1]);
            k
        }
        Basis::Quasi => {
            let mut k = vec![0.0; p + 1];
            for i in 1..(n - p) {
                k.push(i as f64 / (n - p) as f64);
            }
            k.extend(vec![1.0; p + 1]);
            k
        }
        Basis::Uniform => (0..(n + p + 1)).map(|i| i as f64).collect(),
    })
}

fn num(p: &Param) -> Option<f64> {
    match p {
        Param::Real(x) => Some(*x),
        Param::Int(i) => Some(*i as f64),
        Param::Typed(_, v) => num(v),
        _ => None,
    }
}

fn int(p: &Param) -> Option<i64> {
    match p {
        Param::Int(i) => Some(*i),
        Param::Real(x) if x.fract() == 0.0 => Some(*x as i64),
        Param::Typed(_, v) => int(v),
        _ => None,
    }
}

fn list(p: &Param) -> Option<&[Param]> {
    match p {
        Param::List(v) => Some(v),
        _ => None,
    }
}

fn real_list(p: &Param) -> Result<Vec<f64>, String> {
    list(p)
        .ok_or("expected a list of reals")?
        .iter()
        .map(|q| num(q).ok_or_else(|| format!("not a real: {q:?}")))
        .collect()
}

fn int_list(p: &Param) -> Result<Vec<i64>, String> {
    list(p)
        .ok_or("expected a list of integers")?
        .iter()
        .map(|q| int(q).ok_or_else(|| format!("not an integer: {q:?}")))
        .collect()
}

/// Index of the first attribute after the optional REPRESENTATION_ITEM label (`''` or `$`).
fn label_offset(params: &[Param]) -> usize {
    match params.first() {
        Some(Param::Str(_)) | Some(Param::Null) | Some(Param::Derived) => 1,
        _ => 0,
    }
}

/// The coordinates of a CARTESIAN_POINT reference (2D points get z = 0).
fn point_of(file: &P21, p: &Param) -> Result<V3, String> {
    let Param::Ref(id) = p else {
        return Err(format!("expected a point reference, found {p:?}"));
    };
    let e = file.get(*id).ok_or_else(|| format!("#{id}: no such entity"))?;
    if e.name() != "CARTESIAN_POINT" {
        return Err(format!("#{id}: expected CARTESIAN_POINT, found {}", e.name()));
    }
    let xs = real_list(e.params().get(1).ok_or_else(|| format!("#{id}: no coordinates"))?)?;
    match xs.as_slice() {
        [x, y] => Ok([*x, *y, 0.0]),
        [x, y, z] => Ok([*x, *y, *z]),
        _ => Err(format!("#{id}: {} coordinates", xs.len())),
    }
}

fn points_of(file: &P21, p: &Param) -> Result<Vec<V3>, String> {
    list(p).ok_or("expected a list of points")?.iter().map(|q| point_of(file, q)).collect()
}

fn grid_of(file: &P21, p: &Param) -> Result<Vec<Vec<V3>>, String> {
    list(p)
        .ok_or("expected a list of point lists")?
        .iter()
        .map(|row| points_of(file, row))
        .collect()
}

fn weight_grid(p: &Param) -> Result<Vec<Vec<f64>>, String> {
    list(p).ok_or("expected a list of weight lists")?.iter().map(real_list).collect()
}

fn attr(id: u64, params: &[Param], i: usize) -> Result<&Param, String> {
    params.get(i).ok_or_else(|| format!("#{id}: missing attribute {i}"))
}

fn degree_of(id: u64, p: &Param) -> Result<usize, String> {
    match int(p) {
        Some(d) if d >= 0 => Ok(d as usize),
        _ => Err(format!("#{id}: bad degree {p:?}")),
    }
}

/// Converts a B-spline curve entity (simple or complex instance) into a [`Curve`].
///
/// Accepted forms: B_SPLINE_CURVE_WITH_KNOTS (knots from multiplicities), BEZIER_CURVE,
/// QUASI_UNIFORM_CURVE, UNIFORM_CURVE and plain B_SPLINE_CURVE (knots built from the basis kind), with an
/// optional RATIONAL_B_SPLINE_CURVE part carrying the weights. In a complex instance the degree and the
/// points sit in the B_SPLINE_CURVE part, and the knots in B_SPLINE_CURVE_WITH_KNOTS, which then has only
/// its own attributes (multiplicities, knots, knot spec).
pub fn curve_from_step(file: &P21, id: u64) -> Result<Curve, String> {
    const BASES: [&str; 4] = ["B_SPLINE_CURVE", "UNIFORM_CURVE", "QUASI_UNIFORM_CURVE", "BEZIER_CURVE"];
    let e = file.get(id).ok_or_else(|| format!("#{id}: no such entity"))?;
    let (kind, params) = if e.parts.len() == 1 {
        (e.name(), e.params())
    } else {
        BASES
            .iter()
            .find_map(|k| e.part(k).map(|p| (*k, p)))
            .ok_or_else(|| format!("#{id}: {} is not a B-spline curve", e.name()))?
    };
    if !(BASES.contains(&kind) || kind == "B_SPLINE_CURVE_WITH_KNOTS") {
        return Err(format!("#{id}: {} is not a B-spline curve", e.name()));
    }
    let off = label_offset(params);
    let degree = degree_of(id, attr(id, params, off)?)?;
    let points = points_of(file, attr(id, params, off + 1)?)?;
    let knots = if let Some(kp) = e.part("B_SPLINE_CURVE_WITH_KNOTS") {
        let (mi, ki) = if e.parts.len() == 1 { (off + 5, off + 6) } else { (0, 1) };
        let mults = int_list(attr(id, kp, mi)?)?;
        let knots = real_list(attr(id, kp, ki)?)?;
        if mults.len() != knots.len() {
            return Err(format!("#{id}: {} multiplicities for {} knots", mults.len(), knots.len()));
        }
        expand_knots(&mults, &knots)
    } else {
        default_knots(basis_of(kind), points.len(), degree).map_err(|m| format!("#{id}: {m}"))?
    };
    let weights = match e.part("RATIONAL_B_SPLINE_CURVE").and_then(|w| w.first()) {
        Some(w) => real_list(w)?,
        None => vec![],
    };
    let c = Curve {
        degree,
        points,
        weights,
        knots,
    };
    if !curve_valid(&c) {
        return Err(format!("#{id}: inconsistent B-spline curve (knots, points or weights)"));
    }
    Ok(c)
}

/// Converts a B-spline surface entity (simple or complex instance) into a [`Surface`].
///
/// Accepted forms: B_SPLINE_SURFACE_WITH_KNOTS, BEZIER_SURFACE, QUASI_UNIFORM_SURFACE, UNIFORM_SURFACE and
/// plain B_SPLINE_SURFACE, with an optional RATIONAL_B_SPLINE_SURFACE part (weights per point, same grid).
/// Complex instances split the layout as the curves do: degrees and points in B_SPLINE_SURFACE, knots in
/// B_SPLINE_SURFACE_WITH_KNOTS (u multiplicities, v multiplicities, u knots, v knots, knot spec).
pub fn surface_from_step(file: &P21, id: u64) -> Result<Surface, String> {
    const BASES: [&str; 4] = ["B_SPLINE_SURFACE", "UNIFORM_SURFACE", "QUASI_UNIFORM_SURFACE", "BEZIER_SURFACE"];
    let e = file.get(id).ok_or_else(|| format!("#{id}: no such entity"))?;
    let (kind, params) = if e.parts.len() == 1 {
        (e.name(), e.params())
    } else {
        BASES
            .iter()
            .find_map(|k| e.part(k).map(|p| (*k, p)))
            .ok_or_else(|| format!("#{id}: {} is not a B-spline surface", e.name()))?
    };
    if !(BASES.contains(&kind) || kind == "B_SPLINE_SURFACE_WITH_KNOTS") {
        return Err(format!("#{id}: {} is not a B-spline surface", e.name()));
    }
    let off = label_offset(params);
    let du = degree_of(id, attr(id, params, off)?)?;
    let dv = degree_of(id, attr(id, params, off + 1)?)?;
    let points = grid_of(file, attr(id, params, off + 2)?)?;
    let nu = points.len();
    let nv = points.first().map_or(0, |r| r.len());
    let (knots_u, knots_v) = if let Some(kp) = e.part("B_SPLINE_SURFACE_WITH_KNOTS") {
        let (iu, iv, ku, kv) = if e.parts.len() == 1 {
            (off + 7, off + 8, off + 9, off + 10)
        } else {
            (0, 1, 2, 3)
        };
        let um = int_list(attr(id, kp, iu)?)?;
        let vm = int_list(attr(id, kp, iv)?)?;
        let uk = real_list(attr(id, kp, ku)?)?;
        let vk = real_list(attr(id, kp, kv)?)?;
        if um.len() != uk.len() || vm.len() != vk.len() {
            return Err(format!("#{id}: multiplicities and knots differ in length"));
        }
        (expand_knots(&um, &uk), expand_knots(&vm, &vk))
    } else {
        let basis = basis_of(kind);
        (
            default_knots(basis, nu, du).map_err(|m| format!("#{id}: {m}"))?,
            default_knots(basis, nv, dv).map_err(|m| format!("#{id}: {m}"))?,
        )
    };
    let weights = match e.part("RATIONAL_B_SPLINE_SURFACE").and_then(|w| w.first()) {
        Some(w) => weight_grid(w)?,
        None => vec![],
    };
    let s = Surface {
        degree: (du, dv),
        points,
        weights,
        knots_u,
        knots_v,
        seeds: Default::default(),
    };
    if !surface_valid(&s) {
        return Err(format!("#{id}: inconsistent B-spline surface (knots, grid or weights)"));
    }
    Ok(s)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interop::step::p21::{Entity, Param, P21};
    use std::collections::HashMap;
    use std::f64::consts::FRAC_1_SQRT_2;

    const EPS: f64 = 1e-9;

    fn close(a: V3, b: V3, eps: f64) -> bool {
        dist2(a, b).sqrt() <= eps
    }

    // ---- hand-built curves and surfaces -------------------------------------------------------

    /// Quarter of the unit circle as a rational quadratic (weights 1, sqrt(2)/2, 1).
    fn quarter_circle() -> Curve {
        Curve {
            degree: 2,
            points: vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            weights: vec![1.0, FRAC_1_SQRT_2, 1.0],
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        }
    }

    /// Cubic Bezier (single span) with control points (0,0), (1,2), (2,2), (3,0).
    fn cubic_bezier() -> Curve {
        Curve {
            degree: 3,
            points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 2.0, 0.0], [3.0, 0.0, 0.0]],
            weights: vec![],
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        }
    }

    /// Bilinear patch: S(u, v) = (u, v, 0).
    #[test]
    fn closest_four_is_the_head_of_a_stable_sort() {
        let vals = [3.0, 1.0, 2.0, 1.0, 0.5, 2.0, 1.0, 9.0, 0.5];
        let items: Vec<(f64, f64, f64)> = vals.iter().enumerate().map(|(i, d)| (*d, i as f64, 0.0)).collect();
        let mut sorted = items.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert_eq!(closest_four(items.into_iter()), sorted[..4].to_vec());
    }

    #[test]
    fn invert_gives_the_same_answer_with_the_cached_grid() {
        let s = cylinder(2.0, 3.0);
        let p = surface_point(&s, 0.3, 0.7).0;
        let first = invert(&s, p);
        assert!(s.seeds.0.get().is_some(), "the grid is kept");
        assert_eq!(invert(&s, p), first);
        let fresh = cylinder(2.0, 3.0);
        assert_eq!(invert(&fresh, p), first);
        assert!((first.0 - 0.3).abs() < 1e-6 && (first.1 - 0.7).abs() < 1e-6, "{first:?}");
    }

    fn bilinear() -> Surface {
        Surface {
            degree: (1, 1),
            points: vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]],
            weights: vec![],
            knots_u: vec![0.0, 0.0, 1.0, 1.0],
            knots_v: vec![0.0, 0.0, 1.0, 1.0],
            seeds: Default::default(),
        }
    }

    /// Quarter cylinder of radius `r` and height `h`: u follows the rational quarter circle, v the height.
    fn cylinder(r: f64, h: f64) -> Surface {
        let ring = [[r, 0.0], [r, r], [0.0, r]];
        let w = [1.0, FRAC_1_SQRT_2, 1.0];
        let points = ring.iter().map(|c| vec![[c[0], c[1], 0.0], [c[0], c[1], h]]).collect();
        Surface {
            degree: (2, 1),
            points,
            weights: w.iter().map(|x| vec![*x, *x]).collect(),
            knots_u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            knots_v: vec![0.0, 0.0, 1.0, 1.0],
            seeds: Default::default(),
        }
    }

    /// Cone with its apex in row u = 0 (all points equal to (0,0,1)) and a unit circle at u = 1.
    /// The apex is a degenerate point: Sv vanishes there.
    fn cone() -> Surface {
        let apex = [0.0, 0.0, 1.0];
        let ring = [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let w = [1.0, FRAC_1_SQRT_2, 1.0];
        Surface {
            degree: (1, 2),
            points: vec![vec![apex; 3], ring.to_vec()],
            weights: vec![vec![1.0, 1.0, 1.0], w.to_vec()],
            knots_u: vec![0.0, 0.0, 1.0, 1.0],
            knots_v: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            seeds: Default::default(),
        }
    }

    // ---- independent reference: naive Cox–de Boor recursion --------------------------------

    fn naive_n(i: usize, p: usize, t: f64, k: &[f64]) -> f64 {
        if p == 0 {
            return if k[i] <= t && t < k[i + 1] { 1.0 } else { 0.0 };
        }
        let mut r = 0.0;
        let d1 = k[i + p] - k[i];
        if d1 > 0.0 {
            r += (t - k[i]) / d1 * naive_n(i, p - 1, t, k);
        }
        let d2 = k[i + p + 1] - k[i + 1];
        if d2 > 0.0 {
            r += (k[i + p + 1] - t) / d2 * naive_n(i + 1, p - 1, t, k);
        }
        r
    }

    fn naive_point(c: &Curve, t: f64) -> V3 {
        let (mut a, mut w) = ([0.0; 3], 0.0);
        for i in 0..c.points.len() {
            let wi = if c.weights.is_empty() { 1.0 } else { c.weights[i] };
            let b = naive_n(i, c.degree, t, &c.knots) * wi;
            a = add(a, mul(c.points[i], b));
            w += b;
        }
        mul(a, 1.0 / w)
    }

    // ---- knots --------------------------------------------------------------------------------

    #[test]
    fn expand_knots_repeats_by_multiplicity() {
        assert_eq!(expand_knots(&[3, 1, 3], &[0.0, 0.5, 1.0]), vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]);
        assert_eq!(expand_knots(&[2, 0, 1], &[-1.0, 7.0, 9.0]), vec![-1.0, -1.0, 9.0]);
        assert!(expand_knots(&[], &[]).is_empty());
    }

    // ---- evaluation -----------------------------------------------------------------------------

    #[test]
    fn quarter_circle_points_lie_on_the_circle() {
        let c = quarter_circle();
        for i in 0..=400 {
            let t = i as f64 / 400.0;
            let p = curve_point(&c, t);
            let r = (p[0] * p[0] + p[1] * p[1]).sqrt();
            assert!((r - 1.0).abs() < EPS, "t={t}: radius {r}");
            assert!(p[2].abs() < EPS);
            assert!(p[0] >= -EPS && p[1] >= -EPS, "t={t}: outside the quarter");
        }
        assert!(close(curve_point(&c, 0.0), [1.0, 0.0, 0.0], EPS));
        assert!(close(curve_point(&c, 1.0), [0.0, 1.0, 0.0], EPS));
        // Hand value: at t = 1/2 the middle point is (sqrt(2)/2, sqrt(2)/2).
        assert!(close(curve_point(&c, 0.5), [FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0], EPS));
    }

    #[test]
    fn cubic_matches_hand_computed_values() {
        let c = cubic_bezier();
        // Bernstein form at t = 1/4: coefficients 27/64, 27/64, 9/64, 1/64.
        // x = 27/64*0 + 27/64*1 + 9/64*2 + 1/64*3 = 48/64 = 0.75
        // y = 27/64*0 + 27/64*2 + 9/64*2 + 0 = 72/64 = 1.125
        assert!(close(curve_point(&c, 0.25), [0.75, 1.125, 0.0], EPS));
        // t = 1/2: (P0 + 3P1 + 3P2 + P3)/8 = (1.5, 1.5)
        assert!(close(curve_point(&c, 0.5), [1.5, 1.5, 0.0], EPS));
        // Derivative at 1/2: 3[(1/4)(P1-P0) + (1/2)(P2-P1) + (1/4)(P3-P2)] = 3(1, 0) = (3, 0)
        assert!(close(curve_derivative(&c, 0.5), [3.0, 0.0, 0.0], EPS));
        // Clamping: below and above the domain.
        assert!(close(curve_point(&c, -5.0), [0.0, 0.0, 0.0], EPS));
        assert!(close(curve_point(&c, 5.0), [3.0, 0.0, 0.0], EPS));
    }

    #[test]
    fn interior_knots_agree_with_naive_recursion() {
        let c = Curve {
            degree: 3,
            points: vec![[0.0, 0.0, 0.0], [1.0, 3.0, 0.5], [2.5, -1.0, 1.0], [4.0, 2.0, 0.0], [5.0, 0.5, -2.0]],
            weights: vec![],
            knots: vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
        };
        let r = Curve {
            weights: vec![1.0, 0.6, 2.0, 1.3, 0.8],
            ..c.clone()
        };
        for i in 1..100 {
            let t = i as f64 / 100.0;
            assert!(close(curve_point(&c, t), naive_point(&c, t), 1e-12), "t={t}");
            assert!(close(curve_point(&r, t), naive_point(&r, t), 1e-12), "rational t={t}");
        }
    }

    #[test]
    fn linear_degree_one_is_piecewise_linear() {
        // Knots 0,0,1,2,2: the curve goes P0 -> P1 -> P2 over [0, 2].
        let c = Curve {
            degree: 1,
            points: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0]],
            weights: vec![],
            knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
        };
        assert!(close(curve_point(&c, 0.5), [1.0, 0.0, 0.0], EPS));
        assert!(close(curve_point(&c, 1.5), [2.0, 1.0, 0.0], EPS));
        assert!(close(curve_derivative(&c, 0.5), [2.0, 0.0, 0.0], EPS));
    }

    #[test]
    fn derivative_matches_finite_differences() {
        let c = quarter_circle();
        let h = 1e-6;
        for i in 1..20 {
            let t = i as f64 / 20.0;
            let num = mul(sub(curve_point(&c, t + h), curve_point(&c, t - h)), 1.0 / (2.0 * h));
            assert!(close(curve_derivative(&c, t), num, 1e-6), "t={t}");
        }
    }

    // ---- surfaces -------------------------------------------------------------------------------

    #[test]
    fn bilinear_patch_point_and_normal() {
        let s = bilinear();
        assert_eq!(surface_domain(&s), ((0.0, 1.0), (0.0, 1.0)));
        let (p, n) = surface_point(&s, 0.3, 0.6);
        assert!(close(p, [0.3, 0.6, 0.0], EPS));
        assert!(close(n, [0.0, 0.0, 1.0], EPS));
    }

    #[test]
    fn cylinder_normals_are_radial() {
        let (r, h) = (2.0, 3.0);
        let s = cylinder(r, h);
        for i in 0..=20 {
            for j in 0..=10 {
                let (u, v) = (i as f64 / 20.0, j as f64 / 10.0);
                let (p, n) = surface_point(&s, u, v);
                assert!((p[0] * p[0] + p[1] * p[1]).sqrt() - r < 1e-9, "u={u} v={v}");
                assert!((p[2] - v * h).abs() < 1e-9);
                let radial = [p[0] / r, p[1] / r, 0.0];
                assert!(dot(n, radial) > 1.0 - 1e-9, "u={u} v={v}: normal {n:?}");
                assert!((norm(n) - 1.0).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn cone_apex_uses_neighbouring_normals() {
        let s = cone();
        // The generator from the apex to the rim point (c, s, 0) has normal (c, s, 1)/sqrt(2).
        for v in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let (rim, _) = surface_point(&s, 1.0, v);
            let expected = mul([rim[0], rim[1], 1.0], FRAC_1_SQRT_2);
            // At the apex Sv = 0; the normal must still be finite, unit and perpendicular to the generator.
            let (p, n) = surface_point(&s, 0.0, v);
            assert!(close(p, [0.0, 0.0, 1.0], 1e-9));
            assert!((norm(n) - 1.0).abs() < 1e-9);
            assert!(dot(n, expected).abs() > 1.0 - 1e-9, "v={v}: {n:?} vs {expected:?}");
        }
    }

    // ---- inversion ----------------------------------------------------------------------------

    #[test]
    fn invert_round_trip() {
        let s = cylinder(2.0, 3.0);
        for &(u, v) in &[(0.3, 0.6), (0.05, 0.1), (0.9, 0.95), (0.5, 0.0)] {
            let (p, _) = surface_point(&s, u, v);
            let (uu, vv) = invert(&s, p);
            let (q, _) = surface_point(&s, uu, vv);
            assert!(close(q, p, 1e-9), "({u},{v}) -> ({uu},{vv})");
            assert!((uu - u).abs() < 1e-6 && (vv - v).abs() < 1e-6, "({u},{v}) -> ({uu},{vv})");
        }
        let b = bilinear();
        let (uu, vv) = invert(&b, [0.2, 0.7, 0.0]);
        assert!((uu - 0.2).abs() < 1e-8 && (vv - 0.7).abs() < 1e-8);
        // A point far away maps into the domain.
        let (uu, vv) = invert(&b, [5.0, -5.0, 9.0]);
        assert!((0.0..=1.0).contains(&uu) && (0.0..=1.0).contains(&vv));
    }

    // ---- sampling -----------------------------------------------------------------------------

    #[test]
    fn curve_samples_respect_the_chord_tolerance() {
        let c = quarter_circle();
        let tol = 1e-3;
        let ts = curve_length_samples(&c, tol);
        assert_eq!(ts.first(), Some(&0.0));
        assert_eq!(ts.last(), Some(&1.0));
        assert!(ts.windows(2).all(|w| w[0] < w[1]));
        // The sagitta of a chord spanning angle a on a unit circle is 1 - cos(a/2) ~ a^2/8, so a
        // quarter circle needs roughly sqrt(8 tol) ~ 0.09 rad steps: a few tens of samples.
        assert!(ts.len() > 8 && ts.len() < 300, "{} samples", ts.len());
        for w in ts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let m = a + 0.3 * (b - a);
            let dev = dist_to_segment(curve_point(&c, m), curve_point(&c, a), curve_point(&c, b));
            assert!(dev <= tol + 1e-12, "[{a},{b}] deviates {dev}");
        }
        assert!(curve_length_samples(&c, 0.1).len() < ts.len());
    }

    #[test]
    fn surface_samples_respect_the_chord_tolerance() {
        let s = cylinder(2.0, 3.0);
        let tol = 0.01;
        let (us, vs) = surface_samples(&s, tol);
        assert!(us.len() > 4, "{} u samples", us.len());
        assert_eq!(vs, vec![0.0, 1.0], "a straight direction keeps its ends");
        for &v in &[0.0, 0.37, 1.0] {
            for w in us.windows(2) {
                let (a, b) = (w[0], w[1]);
                let m = a + 0.5 * (b - a);
                let f = |t: f64| surface_point(&s, t, v).0;
                let dev = dist_to_segment(f(m), f(a), f(b));
                assert!(dev <= tol + 1e-9, "u in [{a},{b}] at v={v}: deviation {dev}");
            }
        }
        let (fine, _) = surface_samples(&s, 0.001);
        assert!(fine.len() > us.len());
    }

    // ---- STEP conversion ----------------------------------------------------------------------

    fn reals(v: &[f64]) -> Param {
        Param::List(v.iter().map(|x| Param::Real(*x)).collect())
    }

    fn ints(v: &[i64]) -> Param {
        Param::List(v.iter().map(|x| Param::Int(*x)).collect())
    }

    fn refs(v: &[u64]) -> Param {
        Param::List(v.iter().map(|x| Param::Ref(*x)).collect())
    }

    fn label() -> Param {
        Param::Str(String::new())
    }

    fn simple(id: u64, name: &str, params: Vec<Param>) -> (u64, Entity) {
        (
            id,
            Entity {
                id,
                parts: vec![(name.to_string(), params)],
            },
        )
    }

    fn complex(id: u64, parts: Vec<(&str, Vec<Param>)>) -> (u64, Entity) {
        let parts = parts.into_iter().map(|(n, p)| (n.to_string(), p)).collect();
        (id, Entity { id, parts })
    }

    fn point(id: u64, p: V3) -> (u64, Entity) {
        simple(id, "CARTESIAN_POINT", vec![label(), reals(&p)])
    }

    fn file(items: Vec<(u64, Entity)>) -> P21 {
        let entities: HashMap<u64, Entity> = items.into_iter().collect();
        P21 {
            header: vec![],
            entities,
            schemas: vec![],
        }
    }

    /// Points for a grid, with ids starting at `base`; returns the entities and the STEP list of rows.
    fn grid_entities(base: u64, grid: &[Vec<V3>]) -> (Vec<(u64, Entity)>, Param) {
        let mut items = Vec::new();
        let mut rows = Vec::new();
        let mut next = base;
        for row in grid {
            let mut ids = Vec::new();
            for p in row {
                items.push(point(next, *p));
                ids.push(next);
                next += 1;
            }
            rows.push(refs(&ids));
        }
        (items, Param::List(rows))
    }

    fn quarter_points() -> Vec<(u64, Entity)> {
        vec![point(1, [1.0, 0.0, 0.0]), point(2, [1.0, 1.0, 0.0]), point(3, [0.0, 1.0, 0.0])]
    }

    #[test]
    fn rational_quarter_circle_from_complex_instance() {
        let mut items = quarter_points();
        items.push(complex(
            10,
            vec![
                ("BOUNDED_CURVE", vec![]),
                (
                    "B_SPLINE_CURVE",
                    vec![
                        Param::Int(2),
                        refs(&[1, 2, 3]),
                        Param::Enum("UNSPECIFIED".into()),
                        Param::Enum("F".into()),
                        Param::Enum("F".into()),
                    ],
                ),
                (
                    "B_SPLINE_CURVE_WITH_KNOTS",
                    vec![ints(&[3, 3]), reals(&[0.0, 1.0]), Param::Enum("UNSPECIFIED".into())],
                ),
                ("CURVE", vec![]),
                ("GEOMETRIC_REPRESENTATION_ITEM", vec![]),
                ("RATIONAL_B_SPLINE_CURVE", vec![reals(&[1.0, FRAC_1_SQRT_2, 1.0])]),
                ("REPRESENTATION_ITEM", vec![label()]),
            ],
        ));
        let f = file(items);
        let c = curve_from_step(&f, 10).expect("curve");
        assert_eq!(c, quarter_circle());
        for i in 0..=50 {
            let p = curve_point(&c, i as f64 / 50.0);
            assert!(((p[0] * p[0] + p[1] * p[1]) - 1.0).abs() < EPS);
        }
    }

    #[test]
    fn bezier_and_quasi_uniform_curves_from_step() {
        let pts = [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 2.0, 0.0], [3.0, 0.0, 0.0]];
        let (mut items, _) = grid_entities(20, &[pts.to_vec()]);
        let ids: Vec<u64> = (20..24).collect();
        items.push(simple(
            30,
            "BEZIER_CURVE",
            vec![
                Param::Int(3),
                refs(&ids),
                Param::Enum("UNSPECIFIED".into()),
                Param::Enum("F".into()),
                Param::Enum("F".into()),
            ],
        ));
        items.push(simple(31, "QUASI_UNIFORM_CURVE", vec![label(), Param::Int(2), refs(&ids)]));
        items.push(simple(32, "UNIFORM_CURVE", vec![label(), Param::Int(2), refs(&ids)]));
        let f = file(items);

        let b = curve_from_step(&f, 30).expect("bezier");
        assert_eq!(b.knots, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert!(close(curve_point(&b, 0.25), [0.75, 1.125, 0.0], EPS));

        let q = curve_from_step(&f, 31).expect("quasi");
        assert_eq!(q.knots, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]);
        assert_eq!(curve_point(&q, 0.0), pts[0]);
        assert!(close(curve_point(&q, 1.0), pts[3], EPS));

        let u = curve_from_step(&f, 32).expect("uniform");
        assert_eq!(u.knots, vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        // Uniform (unclamped) domain is [knots[2], knots[4]] = [2, 4]; it does not pass through the ends.
        assert_eq!(curve_point(&u, 2.0), naive_point(&u, 2.0));
        assert!(close(curve_point(&u, 3.0), naive_point(&u, 3.0), 1e-12));
    }

    #[test]
    fn curve_from_step_rejects_bad_input() {
        let f = file(vec![point(1, [0.0, 0.0, 0.0])]);
        assert!(curve_from_step(&f, 99).is_err());
        assert!(curve_from_step(&f, 1).is_err());
        // Knot count does not match the points.
        let (mut items, _) = grid_entities(20, &[vec![[0.0; 3], [1.0; 3], [2.0; 3]]]);
        items.push(simple(
            40,
            "B_SPLINE_CURVE_WITH_KNOTS",
            vec![
                label(),
                Param::Int(2),
                refs(&[20, 21, 22]),
                Param::Enum("UNSPECIFIED".into()),
                Param::Enum("F".into()),
                Param::Enum("F".into()),
                ints(&[3, 2]),
                reals(&[0.0, 1.0]),
                Param::Enum("UNSPECIFIED".into()),
            ],
        ));
        assert!(curve_from_step(&file(items), 40).is_err());
    }

    #[test]
    fn rational_cylinder_surface_from_step_matches_direct() {
        let s = cylinder(2.0, 3.0);
        let (mut items, grid_p) = grid_entities(100, &s.points);
        let wgrid = Param::List(s.weights.iter().map(|r| reals(r)).collect());
        items.push(complex(
            200,
            vec![
                (
                    "B_SPLINE_SURFACE",
                    vec![
                        Param::Int(2),
                        Param::Int(1),
                        grid_p,
                        Param::Enum("UNSPECIFIED".into()),
                        Param::Enum("F".into()),
                        Param::Enum("F".into()),
                        Param::Enum("F".into()),
                    ],
                ),
                (
                    "B_SPLINE_SURFACE_WITH_KNOTS",
                    vec![
                        ints(&[3, 3]),
                        ints(&[2, 2]),
                        reals(&[0.0, 1.0]),
                        reals(&[0.0, 1.0]),
                        Param::Enum("UNSPECIFIED".into()),
                    ],
                ),
                ("RATIONAL_B_SPLINE_SURFACE", vec![wgrid]),
                ("REPRESENTATION_ITEM", vec![label()]),
            ],
        ));
        let f = file(items);
        let conv = surface_from_step(&f, 200).expect("surface");
        assert_eq!(conv.degree, (2, 1));
        assert_eq!(conv.knots_u, s.knots_u);
        assert_eq!(conv.knots_v, s.knots_v);
        for &(u, v) in &[(0.0, 0.0), (0.2, 0.5), (0.7, 0.9), (1.0, 1.0)] {
            let (p1, n1) = surface_point(&s, u, v);
            let (p2, n2) = surface_point(&conv, u, v);
            assert!(close(p1, p2, 1e-12) && close(n1, n2, 1e-12));
        }
    }

    #[test]
    fn bezier_surface_without_label_from_step() {
        let grid = vec![vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]], vec![[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]]];
        let (mut items, grid_p) = grid_entities(10, &grid);
        items.push(simple(
            50,
            "BEZIER_SURFACE",
            vec![
                Param::Int(1),
                Param::Int(1),
                grid_p,
                Param::Enum("UNSPECIFIED".into()),
                Param::Enum("F".into()),
                Param::Enum("F".into()),
                Param::Enum("F".into()),
            ],
        ));
        let s = surface_from_step(&file(items), 50).expect("bezier surface");
        assert_eq!(s.knots_u, vec![0.0, 0.0, 1.0, 1.0]);
        assert!(close(surface_point(&s, 0.3, 0.6).0, [0.3, 0.6, 0.0], EPS));
    }

    #[test]
    fn surface_from_step_rejects_non_surfaces() {
        let f = file(vec![point(1, [0.0, 0.0, 0.0])]);
        assert!(surface_from_step(&f, 1).is_err());
        assert!(surface_from_step(&f, 2).is_err());
    }
}
