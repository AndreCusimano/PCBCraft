//! Polygon helpers in board millimetres (f32): area, point-in-polygon, ear-clipping triangulation.
//! Shared by copper regions, keep-outs, rooms and polygon board outlines.

use eframe::egui::Pos2;

pub fn orient(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Twice the signed area (shoelace) / 2: positive when the polygon runs counter-clockwise in y-up terms.
pub fn signed_area(poly: &[Pos2]) -> f32 {
    let n = poly.len();
    (0..n).map(|i| poly[i].x * poly[(i + 1) % n].y - poly[(i + 1) % n].x * poly[i].y).sum::<f32>() / 2.0
}

pub fn polygon_area(poly: &[Pos2]) -> f32 {
    signed_area(poly).abs()
}

/// Even-odd rule, so concave and self-touching outlines work.
pub fn point_in_polygon(poly: &[Pos2], p: Pos2) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn in_tri(a: Pos2, b: Pos2, c: Pos2, q: Pos2) -> bool {
    // a, b, c counter-clockwise (orient > 0)
    orient(a, b, q) >= 0.0 && orient(b, c, q) >= 0.0 && orient(c, a, q) >= 0.0
}

/// Splits a polygon into triangles by ear clipping. Returns index triples into `poly`: a polygon
/// with n vertices gives n - 2 triangles (none below 3 vertices).
///
/// A corner is a strict ear when it is convex and no other vertex lies in its triangle. Only the
/// vertices that are not strictly convex ("blockers") can lie inside an ear of a simple polygon, so an
/// ear test checks just those, and the ring is kept as a linked list: clipping an ear only changes the
/// convexity of its two neighbours. The scan resumes at the clipped corner's neighbour, so most ears
/// are found in a few steps. When no strict ear exists, the first corner that is not reflex is clipped
/// (the relaxed rule), and as a last resort the current corner.
pub fn triangulate(poly: &[Pos2]) -> Vec<[usize; 3]> {
    let n = poly.len();
    if n < 3 {
        return vec![];
    }
    let mut idx: Vec<usize> = (0..n).collect();
    if signed_area(poly) < 0.0 {
        idx.reverse();
    }
    // Ring positions 0..n (in `idx` order) as a doubly linked circular list.
    let at = |k: usize| poly[idx[k]];
    let mut prv: Vec<usize> = (0..n).map(|k| (k + n - 1) % n).collect();
    let mut nxt: Vec<usize> = (0..n).map(|k| (k + 1) % n).collect();
    let convex = |prv: &[usize], nxt: &[usize], k: usize| orient(at(prv[k]), at(k), at(nxt[k])) > 1e-6;
    let mut blocker: Vec<bool> = (0..n).map(|k| !convex(&prv, &nxt, k)).collect();
    let mut blockers: Vec<usize> = (0..n).filter(|&k| blocker[k]).collect();
    let mut out = Vec::with_capacity(n - 2);
    let mut left = n;
    let mut cur = 0usize;
    while left > 3 {
        // Strict pass from `cur`: convex corner with no blocker inside its triangle.
        let mut found = None;
        let mut k = cur;
        for _ in 0..left {
            if convex(&prv, &nxt, k) {
                let (p, q) = (prv[k], nxt[k]);
                let (a, b, c) = (at(p), at(k), at(q));
                let clear = !blockers.iter().any(|&j| blocker[j] && j != p && j != k && j != q && in_tri(a, b, c, at(j)));
                if clear {
                    found = Some(k);
                    break;
                }
            }
            k = nxt[k];
        }
        // Relaxed pass: any corner that is not reflex. Last resort: the current corner.
        let k = found.unwrap_or_else(|| {
            let mut j = cur;
            for _ in 0..left {
                if orient(at(prv[j]), at(j), at(nxt[j])) >= 0.0 {
                    return j;
                }
                j = nxt[j];
            }
            cur
        });
        let (p, q) = (prv[k], nxt[k]);
        out.push([idx[p], idx[k], idx[q]]);
        nxt[p] = q;
        prv[q] = p;
        blocker[k] = false;
        left -= 1;
        cur = p;
        for x in [p, q] {
            let b = !convex(&prv, &nxt, x);
            if b && !blocker[x] {
                blocker[x] = true;
                blockers.push(x);
            } else if !b {
                blocker[x] = false;
            }
        }
        if blockers.len() > 2 * left + 16 {
            blockers.retain(|&j| blocker[j]);
        }
    }
    // The last three corners, from the current one.
    let a = cur;
    let (b, c) = (nxt[a], nxt[nxt[a]]);
    out.push([idx[a], idx[b], idx[c]]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A saw-tooth comb with `n` teeth: 2n + 3 vertices, concave at every valley.
    pub(crate) fn comb(n: usize) -> Vec<Pos2> {
        let p = |x: f32, y: f32| Pos2::new(x, y);
        let mut pts = vec![p(0.0, 0.0), p(2.0 * n as f32, 0.0)];
        for i in (0..n).rev() {
            pts.push(p(2.0 * i as f32 + 2.0, 2.0));
            pts.push(p(2.0 * i as f32 + 1.0, 10.0));
        }
        pts.push(p(0.0, 2.0));
        pts
    }

    fn tri_area_sum(poly: &[Pos2], tris: &[[usize; 3]]) -> f64 {
        tris.iter()
            .map(|t| {
                let (a, b, c) = (poly[t[0]], poly[t[1]], poly[t[2]]);
                (((b.x - a.x) as f64) * ((c.y - a.y) as f64) - ((c.x - a.x) as f64) * ((b.y - a.y) as f64)).abs() / 2.0
            })
            .sum()
    }

    /// A star with `n` vertices (n even) whose radius alternates between 10 and 6: every other vertex is reflex.
    pub(crate) fn star(n: usize) -> Vec<Pos2> {
        (0..n)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                let r = if i % 2 == 0 { 10.0 } else { 6.0 };
                Pos2::new(r * a.cos(), r * a.sin())
            })
            .collect()
    }

    fn check_big(name: &str, poly: &[Pos2]) {
        let t0 = std::time::Instant::now();
        let tris = triangulate(poly);
        let ms = t0.elapsed().as_secs_f64() * 1e3;
        eprintln!("triangulate {}-vertex {name}: {ms:.1} ms", poly.len());
        assert_eq!(tris.len(), poly.len() - 2);
        let area = polygon_area(poly) as f64;
        let sum = tri_area_sum(poly, &tris);
        assert!((sum - area).abs() <= 1e-3 * area, "{name}: triangles cover {sum} of {area}");
        assert!(ms < 200.0, "{name}: triangulation took {ms} ms");
    }

    #[test]
    fn big_comb_triangulates_fast_and_covers_its_area() {
        let poly = comb(2000);
        assert_eq!(poly.len(), 4003);
        check_big("comb", &poly);
    }

    /// A 100 x 100 square with `k` evenly spaced points on each side (collinear corners, as a
    /// pour outline gets after clipping): the ears at the corners are blocked by the points on the sides.
    pub(crate) fn collinear_square(k: usize) -> Vec<Pos2> {
        let mut pts = vec![];
        let side = |a: Pos2, b: Pos2, pts: &mut Vec<Pos2>| {
            for i in 0..k {
                let t = i as f32 / k as f32;
                pts.push(Pos2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
        };
        let (c0, c1, c2, c3) = (Pos2::new(0.0, 0.0), Pos2::new(100.0, 0.0), Pos2::new(100.0, 100.0), Pos2::new(0.0, 100.0));
        side(c0, c1, &mut pts);
        side(c1, c2, &mut pts);
        side(c2, c3, &mut pts);
        side(c3, c0, &mut pts);
        pts
    }

    #[test]
    fn big_collinear_square_triangulates_fast_and_covers_its_area() {
        check_big("collinear square", &collinear_square(1000));
    }

    /// A star-shaped ring of `n` vertices with pseudo-random radii in 3..10 (many reflex corners).
    pub(crate) fn random_star(n: usize) -> Vec<Pos2> {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let r = 3.0 + 7.0 * ((seed >> 33) as f32 / (1u64 << 31) as f32);
                let a = std::f32::consts::TAU * i as f32 / n as f32;
                Pos2::new(r * a.cos(), r * a.sin())
            })
            .collect()
    }

    #[test]
    fn big_random_star_triangulates_fast_and_covers_its_area() {
        check_big("random star", &random_star(4000));
    }

    #[test]
    fn big_star_triangulates_fast_and_covers_its_area() {
        check_big("star", &star(4000));
    }
}
