//! Plane geometry for the path finder, in f64 nanometres: point and segment distances to
//! polygons and point-in-polygon tests. Kept apart from `board::geom2d` (integer, polygon-based)
//! because the search asks millions of "is this segment far enough from that polygon" questions.

pub type P = [f64; 2];

/// A filled polygon: `outer` ring, minus the `holes` rings. Rings have no repeated last point.
#[derive(Clone, Debug, Default)]
pub struct Poly {
    pub outer: Vec<P>,
    pub holes: Vec<Vec<P>>,
}

pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

pub fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

pub fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Octile distance: the shortest length of a path made of 45° steps from `a` to `b`.
pub fn octile(a: P, b: P) -> f64 {
    let (dx, dy) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
    dx.max(dy) + (std::f64::consts::SQRT_2 - 1.0) * dx.min(dy)
}

/// Whether the segment `a`-`b` is horizontal, vertical or at 45° (within a tiny tolerance).
pub fn is_octilinear(a: P, b: P) -> bool {
    let (dx, dy) = ((b[0] - a[0]).abs(), (b[1] - a[1]).abs());
    dx < 1.0 || dy < 1.0 || (dx - dy).abs() < 1.0
}

/// Even-odd test of `p` against one ring.
pub fn ring_contains(ring: &[P], p: P) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (ring[j], ring[i]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// `p` is on the filled part of the polygon.
pub fn poly_contains(poly: &Poly, p: P) -> bool {
    ring_contains(&poly.outer, p) && !poly.holes.iter().any(|h| ring_contains(h, p))
}

/// Distance from `p` to the segment `a`-`b`.
pub fn point_seg_dist(p: P, a: P, b: P) -> f64 {
    let d = sub(b, a);
    let len2 = d[0] * d[0] + d[1] * d[1];
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0.0, 1.0)
    };
    dist(p, add(a, scale(d, t)))
}

fn orient(a: P, b: P, c: P) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Distance between segments `a`-`b` and `c`-`d` (0 when they cross or touch).
pub fn seg_seg_dist(a: P, b: P, c: P, d: P) -> f64 {
    let (d1, d2) = (orient(c, d, a), orient(c, d, b));
    let (d3, d4) = (orient(a, b, c), orient(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0)) {
        return 0.0;
    }
    point_seg_dist(a, c, d)
        .min(point_seg_dist(b, c, d))
        .min(point_seg_dist(c, a, b))
        .min(point_seg_dist(d, a, b))
}

/// The rings of a polygon: outer first, then holes.
fn rings(poly: &Poly) -> impl Iterator<Item = &Vec<P>> {
    std::iter::once(&poly.outer).chain(poly.holes.iter())
}

/// Whether segment `a`-`b` stays at least `need` away from the filled part of `poly`.
pub fn seg_poly_clear(a: P, b: P, poly: &Poly, need: f64) -> bool {
    if poly_contains(poly, a) || poly_contains(poly, b) {
        return false;
    }
    for ring in rings(poly) {
        let n = ring.len();
        for i in 0..n {
            if seg_seg_dist(a, b, ring[i], ring[(i + 1) % n]) < need {
                return false;
            }
        }
    }
    true
}

/// Whether segment `a`-`b` stays at least `need` away from every edge of `edges`.
pub fn seg_edges_clear(a: P, b: P, edges: &[(P, P)], need: f64) -> bool {
    edges.iter().all(|&(c, d)| seg_seg_dist(a, b, c, d) >= need)
}

/// Edges of every ring of the polygons, as (start, end) pairs.
pub fn edges_of(polys: &[Poly]) -> Vec<(P, P)> {
    let mut out = Vec::new();
    for poly in polys {
        for ring in rings(poly) {
            let n = ring.len();
            out.extend((0..n).map(|i| (ring[i], ring[(i + 1) % n])));
        }
    }
    out
}

/// Bounding box (min, max) of a ring.
pub fn bbox(ring: &[P]) -> (P, P) {
    let mut lo = [f64::MAX, f64::MAX];
    let mut hi = [f64::MIN, f64::MIN];
    for p in ring {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, s: f64) -> Poly {
        Poly {
            outer: vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]],
            holes: vec![],
        }
    }

    #[test]
    fn distances() {
        let sq = square(0.0, 0.0, 10.0);
        assert!(!poly_contains(&sq, [-1.0, 5.0]));
        assert!(poly_contains(&sq, [5.0, 5.0]));
        // Above the square at 3 units: clear for need 2, not for need 4.
        assert!(seg_poly_clear([2.0, 13.0], [8.0, 13.0], &sq, 2.0));
        assert!(!seg_poly_clear([2.0, 13.0], [8.0, 13.0], &sq, 4.0));
        // Crossing the square.
        assert!(!seg_poly_clear([-5.0, 5.0], [15.0, 5.0], &sq, 0.5));
        // Inside a hole: the filled part is at least the hole's edge away.
        let holed = Poly {
            outer: square(0.0, 0.0, 10.0).outer,
            holes: vec![square(4.0, 4.0, 2.0).outer],
        };
        assert!(!poly_contains(&holed, [5.0, 5.0]));
        assert!((seg_seg_dist([0.0, 0.0], [10.0, 0.0], [0.0, 3.0], [10.0, 3.0]) - 3.0).abs() < 1e-9);
        assert!((point_seg_dist([3.0, 4.0], [0.0, 0.0], [0.0, 10.0]) - 3.0).abs() < 1e-9);
        assert!(is_octilinear([0.0, 0.0], [5.0, 5.0]));
        assert!(!is_octilinear([0.0, 0.0], [5.0, 3.0]));
    }
}
