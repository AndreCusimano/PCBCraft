//! Triangle-mesh contact tests for the 3D clearance checks: exact triangle-triangle
//! intersection (separating axes), triangle distances (closest points of vertex-triangle and
//! edge-edge pairs), a bounding-volume hierarchy per mesh and a best-first search over two
//! hierarchies that stops at a limit distance. Meshes are treated as closed solids for the
//! containment test (a body inside another one is an overlap). Units: the caller's (mm here).

use super::Mesh;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

pub type V3 = [f64; 3];
pub type Tri = [V3; 3];

/// Gap below which two projections count as touching (mm). Touching surfaces intersect.
const TOUCH_TOL: f64 = 1e-9;
/// Triangles at most in one leaf of the hierarchy.
const LEAF: usize = 4;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dist(a: V3, b: V3) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}
fn centroid(t: &Tri) -> V3 {
    mul(add(add(t[0], t[1]), t[2]), 1.0 / 3.0)
}

/// Closest point to `p` on the segment `a`-`b` (Ericson, "Real-Time Collision Detection" 5.1.2).
pub fn closest_on_segment(p: V3, a: V3, b: V3) -> V3 {
    let ab = sub(b, a);
    let len2 = dot(ab, ab);
    if len2 <= 0.0 {
        return a;
    }
    let t = (dot(sub(p, a), ab) / len2).clamp(0.0, 1.0);
    add(a, mul(ab, t))
}

/// Closest point to `p` on the triangle `t` (Ericson 5.1.5: the regions of the vertices and
/// edges; the guards keep it defined for slivers).
pub fn closest_on_triangle(p: V3, t: &Tri) -> V3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 && d1 - d3 > 0.0 {
        return add(a, mul(ab, d1 / (d1 - d3)));
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 && d2 - d6 > 0.0 {
        return add(a, mul(ac, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    let edge = (d4 - d3) + (d5 - d6);
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 && edge > 0.0 {
        return add(b, mul(sub(c, b), (d4 - d3) / edge));
    }
    let denom = va + vb + vc;
    if denom <= 0.0 {
        return a; // degenerate triangle (the hierarchy leaves these out); stay defined
    }
    let v = vb / denom;
    let w = vc / denom;
    add(a, add(mul(ab, v), mul(ac, w)))
}

/// Closest points of the segments `p1`-`q1` and `p2`-`q2` (Ericson 5.1.9): the two points.
pub fn closest_segments(p1: V3, q1: V3, p2: V3, q2: V3) -> (V3, V3) {
    let d1 = sub(q1, p1);
    let d2 = sub(q2, p2);
    let r = sub(p1, p2);
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    let (s, t);
    if a <= 1e-300 && e <= 1e-300 {
        s = 0.0;
        t = 0.0;
    } else if a <= 1e-300 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 1e-300 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut ss = if denom > 0.0 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut tt = (b * ss + f) / e;
            if tt < 0.0 {
                tt = 0.0;
                ss = (-c / a).clamp(0.0, 1.0);
            } else if tt > 1.0 {
                tt = 1.0;
                ss = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = ss;
            t = tt;
        }
    }
    (add(p1, mul(d1, s)), add(p2, mul(d2, t)))
}

/// Distance from `p` to the triangle `t`, and the closest point on it.
pub fn point_triangle(p: V3, t: &Tri) -> (f64, V3) {
    let c = closest_on_triangle(p, t);
    (dist(p, c), c)
}

/// Whether the projections of `a` and `b` on `axis` are apart by more than `TOUCH_TOL`.
/// A zero axis separates nothing.
fn separated(axis: V3, a: &Tri, b: &Tri) -> bool {
    let len2 = dot(axis, axis);
    if len2 < 1e-30 {
        return false;
    }
    let (mut amin, mut amax) = (f64::MAX, f64::MIN);
    let (mut bmin, mut bmax) = (f64::MAX, f64::MIN);
    for v in a {
        let d = dot(*v, axis);
        amin = amin.min(d);
        amax = amax.max(d);
    }
    for v in b {
        let d = dot(*v, axis);
        bmin = bmin.min(d);
        bmax = bmax.max(d);
    }
    let gap = if amax < bmin {
        bmin - amax
    } else if bmax < amin {
        amin - bmax
    } else {
        0.0
    };
    gap / len2.sqrt() > TOUCH_TOL
}

/// Whether two triangles share a point. Touching counts: a shared vertex, a shared edge or a
/// coplanar overlap. Separating axis test: the two face normals, the nine edge-edge cross
/// products, and the in-plane normal of each edge (which separates coplanar triangles).
pub fn tri_tri_intersect(a: &Tri, b: &Tri) -> bool {
    let ea = [sub(a[1], a[0]), sub(a[2], a[1]), sub(a[0], a[2])];
    let eb = [sub(b[1], b[0]), sub(b[2], b[1]), sub(b[0], b[2])];
    let na = cross(ea[0], sub(a[2], a[0]));
    let nb = cross(eb[0], sub(b[2], b[0]));
    if separated(na, a, b) || separated(nb, a, b) {
        return false;
    }
    for e in &ea {
        for f in &eb {
            if separated(cross(*e, *f), a, b) {
                return false;
            }
        }
    }
    for e in &ea {
        if separated(cross(*e, na), a, b) {
            return false;
        }
    }
    for f in &eb {
        if separated(cross(*f, nb), a, b) {
            return false;
        }
    }
    true
}

/// Distance between two triangles with the closest points (`a`'s point first). Intersecting
/// triangles give 0 and the centroid of `a` as the contact point. Otherwise the minimum is over
/// the vertex-triangle pairs (both ways) and the nine edge-edge pairs.
pub fn tri_tri_distance(a: &Tri, b: &Tri) -> (f64, V3, V3) {
    if tri_tri_intersect(a, b) {
        let c = centroid(a);
        return (0.0, c, c);
    }
    let mut best = (f64::MAX, a[0], b[0]);
    let mut keep = |d: f64, pa: V3, pb: V3| {
        if d < best.0 {
            best = (d, pa, pb);
        }
    };
    for v in a {
        let (d, c) = point_triangle(*v, b);
        keep(d, *v, c);
    }
    for v in b {
        let (d, c) = point_triangle(*v, a);
        keep(d, c, *v);
    }
    for i in 0..3 {
        for j in 0..3 {
            let (pa, pb) = closest_segments(a[i], a[(i + 1) % 3], b[j], b[(j + 1) % 3]);
            keep(dist(pa, pb), pa, pb);
        }
    }
    best
}

/// Distance between two axis-aligned boxes (0 when they overlap or touch).
pub fn box_distance(alo: V3, ahi: V3, blo: V3, bhi: V3) -> f64 {
    let mut s = 0.0;
    for k in 0..3 {
        let gap = (blo[k] - ahi[k]).max(alo[k] - bhi[k]).max(0.0);
        s += gap * gap;
    }
    s.sqrt()
}

fn in_box(p: V3, lo: V3, hi: V3) -> bool {
    (0..3).all(|k| p[k] >= lo[k] && p[k] <= hi[k])
}

fn tri_box(t: &Tri) -> (V3, V3) {
    let mut lo = t[0];
    let mut hi = t[0];
    for v in &t[1..] {
        for k in 0..3 {
            lo[k] = lo[k].min(v[k]);
            hi[k] = hi[k].max(v[k]);
        }
    }
    (lo, hi)
}

/// Moller-Trumbore ray-triangle hit with the ray parameter > 0.
fn ray_hits(o: V3, d: V3, t: &Tri) -> bool {
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-15 {
        return false;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return false;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return false;
    }
    dot(e2, q) * inv > 1e-12
}

/// Slab test of a ray (origin `o`, direction `d`, parameter >= 0) against a box.
fn ray_box(o: V3, d: V3, lo: V3, hi: V3) -> bool {
    let (mut t0, mut t1) = (0.0f64, f64::MAX);
    for k in 0..3 {
        if d[k].abs() < 1e-18 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / d[k];
        let (mut a, mut b) = ((lo[k] - o[k]) * inv, (hi[k] - o[k]) * inv);
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug)]
struct Node {
    lo: V3,
    hi: V3,
    /// Children (inner nodes only).
    left: u32,
    right: u32,
    /// Triangle range of a leaf; `count` 0 marks an inner node.
    start: u32,
    count: u32,
}

struct Item {
    tri: Tri,
    lo: V3,
    hi: V3,
    c: V3,
}

/// Bounding volume hierarchy of the triangles of one mesh (or several). Zero-area triangles are
/// left out: they cannot be part of a closed surface.
#[derive(Clone, Debug, Default)]
pub struct Bvh {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
}

impl Bvh {
    /// The hierarchy of the triangles given (median split on the widest centroid axis).
    pub fn new(input: Vec<Tri>) -> Bvh {
        let mut items: Vec<Item> = input
            .into_iter()
            .filter(|t| {
                let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                dot(n, n) > 1e-24
            })
            .map(|tri| {
                let (lo, hi) = tri_box(&tri);
                let c = centroid(&tri);
                Item { tri, lo, hi, c }
            })
            .collect();
        let mut nodes = Vec::new();
        if !items.is_empty() {
            build(&mut items, 0, &mut nodes);
        }
        Bvh {
            tris: items.into_iter().map(|i| i.tri).collect(),
            nodes,
        }
    }

    /// The hierarchy of the triangles of several meshes. Positions are used as they are: the
    /// caller has already put the meshes in the coordinates of the check.
    pub fn from_meshes(meshes: &[Mesh]) -> Bvh {
        let mut tris = Vec::new();
        for m in meshes {
            for t in m.indices.as_chunks::<3>().0 {
                let p = |i: u32| m.positions.get(i as usize).map(|v| v.map(f64::from));
                if let (Some(a), Some(b), Some(c)) = (p(t[0]), p(t[1]), p(t[2])) {
                    tris.push([a, b, c]);
                }
            }
        }
        Bvh::new(tris)
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.tris.len()
    }

    /// Bounds (min, max); None when there are no triangles.
    pub fn bounds(&self) -> Option<(V3, V3)> {
        self.nodes.first().map(|n| (n.lo, n.hi))
    }

    /// Whether `p` lies inside the closed surface: parity of the surface crossings of a ray.
    pub fn contains(&self, p: V3) -> bool {
        let Some((lo, hi)) = self.bounds() else {
            return false;
        };
        if !in_box(p, lo, hi) {
            return false;
        }
        // A fixed direction that is not axis-aligned: a ray through an edge is unlikely.
        let d = {
            let v = [0.3712, 0.5571, 0.7427];
            mul(v, 1.0 / dot(v, v).sqrt())
        };
        let mut hits = 0usize;
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let n = self.nodes[i as usize];
            if !ray_box(p, d, n.lo, n.hi) {
                continue;
            }
            if n.count > 0 {
                for t in &self.tris[n.start as usize..(n.start + n.count) as usize] {
                    if ray_hits(p, d, t) {
                        hits += 1;
                    }
                }
            } else {
                stack.push(n.left);
                stack.push(n.right);
            }
        }
        hits % 2 == 1
    }
}

fn build(items: &mut [Item], base: u32, nodes: &mut Vec<Node>) -> u32 {
    let idx = nodes.len() as u32;
    let (mut lo, mut hi) = (items[0].lo, items[0].hi);
    let (mut clo, mut chi) = (items[0].c, items[0].c);
    for it in items.iter() {
        for k in 0..3 {
            lo[k] = lo[k].min(it.lo[k]);
            hi[k] = hi[k].max(it.hi[k]);
            clo[k] = clo[k].min(it.c[k]);
            chi[k] = chi[k].max(it.c[k]);
        }
    }
    nodes.push(Node {
        lo,
        hi,
        left: 0,
        right: 0,
        start: base,
        count: items.len() as u32,
    });
    if items.len() <= LEAF {
        return idx;
    }
    let axis = (0..3).max_by(|&a, &b| (chi[a] - clo[a]).total_cmp(&(chi[b] - clo[b]))).unwrap_or(0);
    let mid = items.len() / 2;
    items.select_nth_unstable_by(mid, |a, b| a.c[axis].total_cmp(&b.c[axis]));
    let (l, r) = items.split_at_mut(mid);
    let li = build(l, base, nodes);
    let ri = build(r, base + mid as u32, nodes);
    let n = &mut nodes[idx as usize];
    n.left = li;
    n.right = ri;
    n.count = 0;
    idx
}

/// The closest approach found by `mesh_distance`: distance and the two points (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closest {
    pub distance: f64,
    pub a: V3,
    pub b: V3,
}

/// A pair of nodes to open, with the lower bound of their distance.
#[derive(Clone, Copy)]
struct Pending {
    d: f64,
    a: u32,
    b: u32,
}

impl PartialEq for Pending {
    fn eq(&self, o: &Self) -> bool {
        self.d == o.d
    }
}
impl Eq for Pending {}
impl PartialOrd for Pending {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Pending {
    // Reversed, so that the max-heap pops the smallest distance first.
    fn cmp(&self, o: &Self) -> Ordering {
        o.d.total_cmp(&self.d)
    }
}

/// Closest approach of two meshes, searched only up to `limit` (inclusive). Returns None when
/// the surfaces are further apart than `limit` (early exit: node pairs further apart than the
/// best distance so far are never opened). Distance 0 when the surfaces touch or cross, or when
/// one mesh lies inside the other.
pub fn mesh_distance(a: &Bvh, b: &Bvh, limit: f64) -> Option<Closest> {
    let (Some(ra), Some(rb)) = (a.nodes.first(), b.nodes.first()) else {
        return None;
    };
    let mut best: Option<Closest> = None;
    let mut heap = BinaryHeap::new();
    heap.push(Pending {
        d: box_distance(ra.lo, ra.hi, rb.lo, rb.hi),
        a: 0,
        b: 0,
    });
    while let Some(p) = heap.pop() {
        let bound = best.map_or(limit, |c| c.distance);
        if p.d > bound {
            break;
        }
        let na = a.nodes[p.a as usize];
        let nb = b.nodes[p.b as usize];
        if na.count > 0 && nb.count > 0 {
            for ta in &a.tris[na.start as usize..(na.start + na.count) as usize] {
                for tb in &b.tris[nb.start as usize..(nb.start + nb.count) as usize] {
                    let (d, pa, pb) = tri_tri_distance(ta, tb);
                    if d <= best.map_or(limit, |c| c.distance) {
                        best = Some(Closest { distance: d, a: pa, b: pb });
                    }
                }
            }
            continue;
        }
        // Open the inner node (the larger one when both are inner); its children join the queue.
        let open_a = na.count == 0 && (nb.count > 0 || extent(na) >= extent(nb));
        if open_a {
            for child in [na.left, na.right] {
                let c = a.nodes[child as usize];
                let d = box_distance(c.lo, c.hi, nb.lo, nb.hi);
                if d <= best.map_or(limit, |x| x.distance) {
                    heap.push(Pending { d, a: child, b: p.b });
                }
            }
        } else {
            for child in [nb.left, nb.right] {
                let c = b.nodes[child as usize];
                let d = box_distance(na.lo, na.hi, c.lo, c.hi);
                if d <= best.map_or(limit, |x| x.distance) {
                    heap.push(Pending { d, a: p.a, b: child });
                }
            }
        }
    }
    if best.is_some_and(|c| c.distance <= 0.0) {
        return best;
    }
    // No surface contact: one mesh may still lie inside the other, which is an overlap of the
    // bodies with distance 0. One vertex decides it, since the surfaces do not meet.
    if let Some(p) = a.tris.first().map(|t| t[0]) {
        if b.contains(p) {
            return Some(Closest { distance: 0.0, a: p, b: p });
        }
    }
    if let Some(p) = b.tris.first().map(|t| t[0]) {
        if a.contains(p) {
            return Some(Closest { distance: 0.0, a: p, b: p });
        }
    }
    best
}

fn extent(n: Node) -> f64 {
    (0..3).map(|k| n.hi[k] - n.lo[k]).fold(0.0, f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(a: V3, b: V3, c: V3) -> Tri {
        [a, b, c]
    }

    /// Axis-aligned box as 12 outward-facing triangles.
    fn boxed(lo: V3, hi: V3) -> Vec<Tri> {
        let corner = |x: usize, y: usize, z: usize| [[lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]];
        let quad = |a: [usize; 3], b: [usize; 3], c: [usize; 3], d: [usize; 3]| {
            vec![
                tri(corner(a[0], a[1], a[2]), corner(b[0], b[1], b[2]), corner(c[0], c[1], c[2])),
                tri(corner(a[0], a[1], a[2]), corner(c[0], c[1], c[2]), corner(d[0], d[1], d[2])),
            ]
        };
        let mut out = Vec::new();
        out.extend(quad([0, 0, 0], [0, 1, 0], [0, 1, 1], [0, 0, 1])); // x = lo
        out.extend(quad([1, 0, 0], [1, 0, 1], [1, 1, 1], [1, 1, 0])); // x = hi
        out.extend(quad([0, 0, 0], [0, 0, 1], [1, 0, 1], [1, 0, 0])); // y = lo
        out.extend(quad([0, 1, 0], [1, 1, 0], [1, 1, 1], [0, 1, 1])); // y = hi
        out.extend(quad([0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0])); // z = lo
        out.extend(quad([0, 0, 1], [0, 1, 1], [1, 1, 1], [1, 0, 1])); // z = hi
        out
    }

    fn bvh_box(lo: V3, hi: V3) -> Bvh {
        Bvh::new(boxed(lo, hi))
    }

    #[test]
    fn coplanar_overlapping_triangles_intersect() {
        let a = tri([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
        let b = tri([1.0, 0.5, 0.0], [3.0, 0.5, 0.0], [1.0, 2.5, 0.0]);
        assert!(tri_tri_intersect(&a, &b));
        assert_eq!(tri_tri_distance(&a, &b).0, 0.0);
    }

    #[test]
    fn coplanar_separated_triangles_do_not_intersect() {
        let a = tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = tri([3.0, 0.0, 0.0], [4.0, 0.0, 0.0], [3.0, 1.0, 0.0]);
        assert!(!tri_tri_intersect(&a, &b));
        let (d, _, _) = tri_tri_distance(&a, &b);
        assert!((d - 2.0).abs() < 1e-9, "{d}");
    }

    #[test]
    fn coplanar_triangles_touching_along_an_edge_intersect() {
        let a = tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = tri([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]);
        assert!(tri_tri_intersect(&a, &b));
        assert_eq!(tri_tri_distance(&a, &b).0, 0.0);
    }

    #[test]
    fn triangles_touching_at_a_vertex_intersect() {
        let a = tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = tri([1.0, 0.0, 0.0], [2.0, 0.0, 1.0], [2.0, 0.0, -1.0]);
        assert!(tri_tri_intersect(&a, &b));
    }

    #[test]
    fn parallel_planes_give_the_gap() {
        let a = tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let b = tri([0.0, 0.0, 0.25], [1.0, 0.0, 0.25], [0.0, 1.0, 0.25]);
        assert!(!tri_tri_intersect(&a, &b));
        let (d, pa, pb) = tri_tri_distance(&a, &b);
        assert!((d - 0.25).abs() < 1e-9);
        assert!(pa[2].abs() < 1e-9 && (pb[2] - 0.25).abs() < 1e-9);
    }

    #[test]
    fn piercing_triangle_intersects() {
        let a = tri([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]);
        let b = tri([0.5, 0.5, -1.0], [0.5, 0.5, 1.0], [1.5, 0.5, 0.0]);
        assert!(tri_tri_intersect(&a, &b));
    }

    #[test]
    fn point_triangle_regions() {
        let t = tri([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((point_triangle([0.2, 0.2, 1.0], &t).0 - 1.0).abs() < 1e-12); // above the face
        assert!((point_triangle([2.0, 0.0, 0.0], &t).0 - 1.0).abs() < 1e-12); // beyond vertex b
        assert!((point_triangle([0.5, -1.0, 0.0], &t).0 - 1.0).abs() < 1e-12); // beyond edge ab
    }

    #[test]
    fn segment_pairs() {
        let (a, b) = closest_segments([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [1.0, -1.0, 0.5], [1.0, 1.0, 0.5]);
        assert!((dist(a, b) - 0.5).abs() < 1e-12);
        let (a, b) = closest_segments([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 1.0, 0.0], [4.0, 1.0, 0.0]);
        assert!((dist(a, b) - 5.0f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn two_overlapping_boxes_collide() {
        let a = bvh_box([0.0; 3], [1.0; 3]);
        let b = bvh_box([0.5; 3], [1.5; 3]);
        let c = mesh_distance(&a, &b, 0.0).expect("overlap");
        assert_eq!(c.distance, 0.0);
    }

    #[test]
    fn box_inside_box_is_an_overlap() {
        let outer = bvh_box([-5.0; 3], [5.0; 3]);
        let inner = bvh_box([0.0; 3], [1.0; 3]);
        assert_eq!(mesh_distance(&outer, &inner, 0.0).map(|c| c.distance), Some(0.0));
        assert_eq!(mesh_distance(&inner, &outer, 0.0).map(|c| c.distance), Some(0.0));
    }

    #[test]
    fn boxes_0_3_mm_apart_violate_0_5_but_not_0_2() {
        let a = bvh_box([0.0; 3], [1.0; 3]);
        let b = bvh_box([1.3, 0.0, 0.0], [2.3, 1.0, 1.0]);
        let c = mesh_distance(&a, &b, 0.5).expect("0.3 mm is inside 0.5 mm");
        assert!((c.distance - 0.3).abs() < 1e-9, "{}", c.distance);
        assert!(mesh_distance(&a, &b, 0.2).is_none(), "0.3 mm is not inside 0.2 mm");
    }

    #[test]
    fn diagonal_gap_is_the_edge_to_edge_distance() {
        let a = bvh_box([0.0; 3], [1.0; 3]);
        let b = bvh_box([2.0, 2.0, 0.0], [3.0, 3.0, 1.0]);
        let c = mesh_distance(&a, &b, 2.0).expect("within 2");
        assert!((c.distance - 2.0f64.sqrt()).abs() < 1e-9, "{}", c.distance);
    }

    #[test]
    fn far_apart_meshes_return_none() {
        let a = bvh_box([0.0; 3], [1.0; 3]);
        let b = bvh_box([10.0; 3], [11.0; 3]);
        assert!(mesh_distance(&a, &b, 1.0).is_none());
        assert!(Bvh::default().is_empty());
        assert!(mesh_distance(&a, &Bvh::default(), 1.0).is_none());
    }

    #[test]
    fn hierarchy_agrees_with_brute_force() {
        // Twelve small boxes in a row against one box: the hierarchy finds the all-pairs minimum.
        let mut row = Vec::new();
        for i in 0..12 {
            let x = i as f64 * 0.9;
            row.extend(boxed([x, 0.0, 0.0], [x + 0.5, 0.5, 0.5]));
        }
        let target = boxed([4.0, 1.0, 0.0], [4.5, 1.5, 0.5]);
        let fast = mesh_distance(&Bvh::new(row.clone()), &Bvh::new(target.clone()), 10.0)
            .expect("close enough")
            .distance;
        let mut brute = f64::MAX;
        for t in &row {
            for u in &target {
                brute = brute.min(tri_tri_distance(t, u).0);
            }
        }
        assert!((fast - brute).abs() < 1e-9, "{fast} vs {brute}");
    }

    #[test]
    fn containment_by_ray_parity() {
        let b = bvh_box([0.0; 3], [2.0; 3]);
        assert!(b.contains([1.0, 1.0, 1.0]));
        assert!(!b.contains([3.0, 1.0, 1.0]));
        assert!(!b.contains([-0.5, -0.5, -0.5]));
    }
}
