//! Exact distances between round copper objects (DRC clearance, H-fix).
//!
//! A round object is a centre line swept by a radius: a via or a round pad is a disc (a point
//! swept), a straight track segment is a stadium (a segment swept), an arc track is an arc swept.
//! The gap between two such objects is the distance between their centre lines minus both radii,
//! which is exact for any radii (the Minkowski sum of a set with a disc). No polygon is involved,
//! so a pair at exactly the clearance measures exactly the clearance.
//!
//! A polygon shape (rectangle, pour, region, ...) against a primitive is measured edge by edge
//! with the same primitive distance, which is exact for the polygon too. Only pairs of two
//! arbitrary polygons still go through `geom2d::distance`.
//!
//! Choice: arc tracks are the set of points within half the width of the arc's centre line, from
//! the start to the end angle, with round ends. That is the same set `geom2d::arc_sector` builds,
//! except where the width exceeds the radius (then the polygon fills the centre; the primitive
//! keeps the swept definition).

use super::geom2d::{self, Shape, V};
use super::padgeom;
use crate::model::{BoardItem, Layer, Pcb};
use crate::units::{Nm, Pt};
use std::f64::consts::TAU;

/// The centre line of a primitive.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Core {
    Point(V),
    Segment(V, V),
    /// Arc of the circle `c`, `rad`, from angle `a0` (radians, counter-clockwise) over `sweep`
    /// radians (`TAU` for a full circle).
    Arc {
        c: V,
        rad: f64,
        a0: f64,
        sweep: f64,
    },
}

/// A round object on one layer: its centre line swept by the radius `r` (nm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prim {
    core: Core,
    r: f64,
}

/// A disc (via, round pad) of radius `r`, centred on `c`. All in nm.
pub fn disc(c: V, r: f64) -> Prim {
    Prim { core: Core::Point(c), r }
}

/// A stadium: the segment `a`-`b` swept by `r` (a straight track segment with round ends).
pub fn stadium(a: V, b: V, r: f64) -> Prim {
    if a == b {
        return disc(a, r);
    }
    Prim { core: Core::Segment(a, b), r }
}

/// An arc track: the circle `c`, `rad`, from `start_deg` to `end_deg` counter-clockwise (equal
/// angles are a full turn, as in the editor), swept by the half width `hw`.
pub fn arc(c: V, rad: f64, start_deg: f64, end_deg: f64, hw: f64) -> Prim {
    let mut sweep = (end_deg - start_deg).rem_euclid(360.0);
    if sweep < 1e-3 {
        sweep = 360.0;
    }
    let sweep = if sweep >= 360.0 - 1e-3 { TAU } else { sweep.to_radians() };
    if rad <= 0.0 {
        return disc(c, hw);
    }
    Prim {
        core: Core::Arc {
            c,
            rad,
            a0: start_deg.to_radians(),
            sweep,
        },
        r: hw,
    }
}

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k]
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: V, b: V) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn len(a: V) -> f64 {
    dot(a, a).sqrt()
}

fn dist(a: V, b: V) -> f64 {
    len(sub(a, b))
}

fn mid(a: V, b: V) -> V {
    scale(add(a, b), 0.5)
}

/// Point of the circle `c`, `rad` at angle `ang` (radians).
fn arc_at(c: V, rad: f64, ang: f64) -> V {
    [c[0] + rad * ang.cos(), c[1] + rad * ang.sin()]
}

/// Ends of a partial arc (start and end point).
fn arc_ends(c: V, rad: f64, a0: f64, sweep: f64) -> [V; 2] {
    [arc_at(c, rad, a0), arc_at(c, rad, a0 + sweep)]
}

/// Whether the direction of `p` from the centre lies within the arc's angular range.
fn in_arc(p: V, c: V, a0: f64, sweep: f64) -> bool {
    if sweep >= TAU {
        return true;
    }
    let d = sub(p, c);
    let off = d[1].atan2(d[0]) - a0;
    off.rem_euclid(TAU) <= sweep
}

/// Distance from `p` to a segment and the nearest point of the segment.
fn pt_seg(p: V, a: V, b: V) -> (f64, V) {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = add(a, scale(ab, t));
    (dist(p, q), q)
}

/// Distance from `p` to an arc and the nearest point of the arc.
fn pt_arc(p: V, c: V, rad: f64, a0: f64, sweep: f64) -> (f64, V) {
    let d = sub(p, c);
    let dn = len(d);
    if dn > 0.0 && in_arc(p, c, a0, sweep) {
        let q = add(c, scale(d, rad / dn));
        return ((dn - rad).abs(), q);
    }
    // Outside the angular range (or at the centre): the nearest end.
    let ends = if sweep >= TAU {
        [arc_at(c, rad, a0), arc_at(c, rad, a0)]
    } else {
        arc_ends(c, rad, a0, sweep)
    };
    let (d0, d1) = (dist(p, ends[0]), dist(p, ends[1]));
    if d0 <= d1 {
        (d0, ends[0])
    } else {
        (d1, ends[1])
    }
}

/// Parameters in [0, 1] where the segment `a`-`b` meets the circle `c`, `rad`.
fn seg_circle_roots(a: V, b: V, c: V, rad: f64) -> Vec<f64> {
    let ab = sub(b, a);
    let qa = sub(a, c);
    let aa = dot(ab, ab);
    if aa <= 0.0 {
        return vec![];
    }
    let bb = 2.0 * dot(ab, qa);
    let cc = dot(qa, qa) - rad * rad;
    let disc = bb * bb - 4.0 * aa * cc;
    if disc < 0.0 {
        return vec![];
    }
    let s = disc.sqrt();
    [(-bb - s) / (2.0 * aa), (-bb + s) / (2.0 * aa)]
        .into_iter()
        .filter(|t| (0.0..=1.0).contains(t))
        .collect()
}

/// Intersections of two circles (none when they do not meet).
fn circle_circle(c1: V, r1: f64, c2: V, r2: f64) -> Vec<V> {
    let d = dist(c1, c2);
    if d <= 0.0 || d > r1 + r2 || d < (r1 - r2).abs() {
        return vec![];
    }
    let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
    let h = (r1 * r1 - a * a).max(0.0).sqrt();
    let u = scale(sub(c2, c1), 1.0 / d);
    let base = add(c1, scale(u, a));
    let perp = [-u[1], u[0]];
    vec![add(base, scale(perp, h)), sub(base, scale(perp, h))]
}

/// Nearest pair of a segment `a`-`b` and an arc: (distance, point on the segment, point on the arc).
fn seg_arc(a: V, b: V, c: V, rad: f64, a0: f64, sweep: f64) -> (f64, V, V) {
    let mut best = (f64::INFINITY, a, a);
    let mut keep = |d: f64, ps: V, pa: V| {
        if d < best.0 {
            best = (d, ps, pa);
        }
    };
    // Ends of the segment against the arc.
    for e in [a, b] {
        let (d, q) = pt_arc(e, c, rad, a0, sweep);
        keep(d, e, q);
    }
    // Ends of a partial arc against the segment.
    if sweep < TAU {
        for e in arc_ends(c, rad, a0, sweep) {
            let (d, q) = pt_seg(e, a, b);
            keep(d, q, e);
        }
    }
    // The point of the segment nearest the centre (the distance to the circle is smallest there
    // when the segment is outside the circle), and the points where the segment crosses the circle.
    let (_, foot) = pt_seg(c, a, b);
    let (d, q) = pt_arc(foot, c, rad, a0, sweep);
    keep(d, foot, q);
    for t in seg_circle_roots(a, b, c, rad) {
        let p = add(a, scale(sub(b, a), t));
        let (d, q) = pt_arc(p, c, rad, a0, sweep);
        keep(d, p, q);
    }
    best
}

/// Nearest pair of two arcs: (distance, point on the first, point on the second).
fn arc_arc(x: (V, f64, f64, f64), y: (V, f64, f64, f64)) -> (f64, V, V) {
    let (d1, px, qy) = arc_candidates(x, y);
    let (d2, py, qx) = arc_candidates(y, x);
    if d2 < d1 {
        (d2, qx, py)
    } else {
        (d1, px, qy)
    }
}

/// Nearest pair with the point on `x` among the candidates and the point on `y` exact: (distance,
/// point on x, point on y). The nearest pair of two curves has an end on one of them, or lies on
/// the line of the two centres (both radii along it), or is a crossing of the circles; each of
/// these is a candidate on `x`, so the best over both roles is exact.
fn arc_candidates(x: (V, f64, f64, f64), y: (V, f64, f64, f64)) -> (f64, V, V) {
    let (cx, rx, ax, sx) = x;
    let (cy, ry, ay, sy) = y;
    let mut cands: Vec<V> = vec![];
    if sx < TAU {
        cands.extend(arc_ends(cx, rx, ax, sx));
    }
    let dc = sub(cy, cx);
    let dn = len(dc);
    if dn > 0.0 {
        let u = scale(dc, 1.0 / dn);
        cands.push(add(cx, scale(u, rx)));
        cands.push(sub(cx, scale(u, rx)));
    }
    // Directions of the ends of `y` (covers concentric arcs, where the centre line is undefined).
    if sy < TAU {
        for e in arc_ends(cy, ry, ay, sy) {
            let de = sub(e, cx);
            let n = len(de);
            if n > 0.0 {
                cands.push(add(cx, scale(de, rx / n)));
            }
        }
    }
    cands.extend(circle_circle(cx, rx, cy, ry));
    let mut best = (f64::INFINITY, cx, cx);
    for p in cands {
        if !in_arc(p, cx, ax, sx) {
            continue;
        }
        let (d, q) = pt_arc(p, cy, ry, ay, sy);
        if d < best.0 {
            best = (d, p, q);
        }
    }
    best
}

/// Nearest pair of two segments: (distance, point on the first, point on the second).
fn seg_seg(a: V, b: V, c: V, d: V) -> (f64, V, V) {
    // Proper crossing: the segments meet at one point.
    let r = sub(b, a);
    let s = sub(d, c);
    let denom = cross(r, s);
    if denom != 0.0 {
        let t = cross(sub(c, a), s) / denom;
        let u = cross(sub(c, a), r) / denom;
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
            let p = add(a, scale(r, t));
            return (0.0, p, p);
        }
    }
    // Otherwise the nearest pair has an end on the other segment.
    let mut best = (f64::INFINITY, a, c);
    for (p, q0, q1, on_first) in [(a, c, d, true), (b, c, d, true), (c, a, b, false), (d, a, b, false)] {
        let (dd, q) = pt_seg(p, q0, q1);
        if dd < best.0 {
            best = if on_first { (dd, p, q) } else { (dd, q, p) };
        }
    }
    best
}

/// Nearest pair of two centre lines: (distance, point on the first, point on the second).
fn core_distance(x: &Core, y: &Core) -> (f64, V, V) {
    match (*x, *y) {
        (Core::Point(p), Core::Point(q)) => (dist(p, q), p, q),
        (Core::Point(p), Core::Segment(a, b)) => {
            let (d, q) = pt_seg(p, a, b);
            (d, p, q)
        }
        (Core::Segment(a, b), Core::Point(p)) => {
            let (d, q) = pt_seg(p, a, b);
            (d, q, p)
        }
        (Core::Point(p), Core::Arc { c, rad, a0, sweep }) => {
            let (d, q) = pt_arc(p, c, rad, a0, sweep);
            (d, p, q)
        }
        (Core::Arc { c, rad, a0, sweep }, Core::Point(p)) => {
            let (d, q) = pt_arc(p, c, rad, a0, sweep);
            (d, q, p)
        }
        (Core::Segment(a, b), Core::Segment(c, d)) => seg_seg(a, b, c, d),
        (Core::Segment(a, b), Core::Arc { c, rad, a0, sweep }) => seg_arc(a, b, c, rad, a0, sweep),
        (Core::Arc { c, rad, a0, sweep }, Core::Segment(a, b)) => {
            let (d, qs, qa) = seg_arc(a, b, c, rad, a0, sweep);
            (d, qa, qs)
        }
        (
            Core::Arc {
                c: cx,
                rad: rx,
                a0: ax,
                sweep: sx,
            },
            Core::Arc {
                c: cy,
                rad: ry,
                a0: ay,
                sweep: sy,
            },
        ) => arc_arc((cx, rx, ax, sx), (cy, ry, ay, sy)),
    }
}

/// A point of a centre line (for the containment test).
fn core_probe(c: &Core) -> V {
    match *c {
        Core::Point(p) | Core::Segment(p, _) => p,
        Core::Arc { c, rad, a0, .. } => arc_at(c, rad, a0),
    }
}

fn to_nm(p: V) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

/// Gap from the centre-line distance `d` (with the two radii), and the two points on the outlines.
fn finish(d: f64, qa: V, qb: V, ra: f64, rb: f64) -> (Nm, Pt, Pt) {
    let gap = d - ra - rb;
    if gap <= 0.0 || d <= 0.0 {
        let m = to_nm(mid(qa, qb));
        return (Nm(0), m, m);
    }
    let u = scale(sub(qb, qa), 1.0 / d);
    let pa = add(qa, scale(u, ra));
    let pb = sub(qb, scale(u, rb));
    (Nm(gap.round() as i64), to_nm(pa), to_nm(pb))
}

/// Gap between two round objects: (gap, point on the first, point on the second). Zero when they
/// overlap or touch. Exact.
pub fn distance(a: &Prim, b: &Prim) -> (Nm, Pt, Pt) {
    let (d, qa, qb) = core_distance(&a.core, &b.core);
    finish(d, qa, qb, a.r, b.r)
}

/// Whether `p` lies inside the ring (even-odd rule).
fn in_ring(ring: &[V], p: V) -> bool {
    let mut inside = false;
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (ring[i], ring[j]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Gap between a round object and a polygon shape: (gap, point on the object, point on the shape).
/// Measured edge by edge; zero when the object touches or lies in the shape.
pub fn shape_distance(a: &Prim, s: &Shape) -> (Nm, Pt, Pt) {
    let probe = core_probe(&a.core);
    let inside = s.iter().any(|poly| {
        let outer: Vec<V> = poly.outer.iter().map(|p| [p[0].0 as f64, p[1].0 as f64]).collect();
        in_ring(&outer, probe)
            && !poly
                .holes
                .iter()
                .any(|h| in_ring(&h.iter().map(|p| [p[0].0 as f64, p[1].0 as f64]).collect::<Vec<V>>(), probe))
    });
    if inside {
        let m = to_nm(probe);
        return (Nm(0), m, m);
    }
    let mut best: Option<(f64, V, V)> = None;
    for poly in s {
        let rings = std::iter::once(&poly.outer).chain(poly.holes.iter());
        for ring in rings {
            let n = ring.len();
            for i in 0..n {
                let u = ring[i];
                let v = ring[(i + 1) % n];
                let (u, v) = ([u[0].0 as f64, u[1].0 as f64], [v[0].0 as f64, v[1].0 as f64]);
                let (d, qa, qe) = core_distance(&a.core, &Core::Segment(u, v));
                if best.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
                    best = Some((d, qa, qe));
                }
            }
        }
    }
    match best {
        Some((d, qa, qe)) => finish(d, qa, qe, a.r, 0.0),
        None => (Nm(i64::MAX), [Nm::ZERO; 2], [Nm::ZERO; 2]),
    }
}

/// The round primitive of a copper object on `layer`, or None when the object is not one (or has
/// nothing on that layer). Track segments, arcs, vias and plain round or oval pads.
pub fn item_prim(pcb: &Pcb, item: BoardItem, layer: Layer) -> Option<Prim> {
    match item {
        BoardItem::TrackSeg { track, seg } => {
            let t = pcb.tracks.get(track)?;
            if t.layer != layer || seg + 1 >= t.points.len() {
                return None;
            }
            Some(stadium(geom2d::v(t.points[seg]), geom2d::v(t.points[seg + 1]), t.width.0 as f64 / 2.0))
        }
        BoardItem::Via(i) => {
            let v = pcb.vias.get(i)?;
            Some(disc(geom2d::v(v.pos), v.dia.0 as f64 / 2.0))
        }
        BoardItem::Arc(i) => {
            let a = pcb.arcs.get(i)?;
            if a.layer != layer {
                return None;
            }
            Some(arc(
                geom2d::v(a.center),
                a.radius.0 as f64,
                a.start_deg as f64,
                a.end_deg as f64,
                a.width.0 as f64 / 2.0,
            ))
        }
        BoardItem::Pad { fp, pad } => {
            let (a, b, r) = padgeom::round_copper_on(pcb, fp, pad, layer)?;
            Some(if a == b { disc(a, r) } else { stadium(a, b, r) })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::geom2d::{self, Polygon};

    fn nm(x: f64) -> f64 {
        x * 1e6
    }

    fn v(x: f64, y: f64) -> V {
        [nm(x), nm(y)]
    }

    fn gap_mm(g: (Nm, Pt, Pt)) -> f64 {
        g.0 .0 as f64 / 1e6
    }

    #[test]
    fn parallel_stadiums_at_the_exact_gap_are_exact() {
        // Two 0.2 mm tracks, centre lines 0.4 mm apart: copper gap 0.2 mm exactly.
        let a = stadium(v(0.0, 0.0), v(10.0, 0.0), nm(0.1));
        let b = stadium(v(0.0, 0.4), v(10.0, 0.4), nm(0.1));
        assert_eq!(distance(&a, &b).0, Nm(200_000));
        // One micrometre closer.
        let c = stadium(v(0.0, 0.399), v(10.0, 0.399), nm(0.1));
        assert_eq!(distance(&a, &c).0, Nm(199_000));
    }

    #[test]
    fn stadium_ends_are_round() {
        // Ends of two collinear tracks 0.3 mm apart (end to end): gap 0.3 - 0.2 = 0.1 mm.
        let a = stadium(v(0.0, 0.0), v(1.0, 0.0), nm(0.1));
        let b = stadium(v(1.3, 0.0), v(2.0, 0.0), nm(0.1));
        assert!((gap_mm(distance(&a, &b)) - 0.1).abs() < 1e-9);
        // Diagonal end-to-end: the round end is nearer than the corner of a square end would be.
        let c = stadium(v(1.0, 0.0), v(2.0, 0.0), nm(0.1));
        let d = stadium(v(1.0, 0.5), v(2.0, 0.5), nm(0.1));
        assert!((gap_mm(distance(&c, &d)) - 0.3).abs() < 1e-9);
    }

    #[test]
    fn via_to_round_pad_and_to_track() {
        let via = disc(v(0.0, 0.0), nm(0.25));
        let pad = disc(v(0.6, 0.0), nm(0.3));
        // 0.6 - 0.25 - 0.3 = 0.05 mm.
        assert_eq!(distance(&via, &pad).0, Nm(50_000));
        let track = stadium(v(-5.0, 0.6), v(5.0, 0.6), nm(0.1));
        // 0.6 - 0.25 - 0.1 = 0.25 mm.
        assert_eq!(distance(&via, &track).0, Nm(250_000));
    }

    #[test]
    fn arc_track_at_the_exact_clearance_is_exact() {
        // Arc of radius 5 mm, width 0.2 mm, from 0 to 90 degrees: its top end is (0, 5).
        // A horizontal track at y = 5.4 (centre) is 0.4 mm from that end: gap 0.2 mm.
        let arc_t = arc(v(0.0, 0.0), nm(5.0), 0.0, 90.0, nm(0.1));
        let tr = stadium(v(-10.0, 5.4), v(10.0, 5.4), nm(0.1));
        assert_eq!(distance(&arc_t, &tr).0, Nm(200_000));
        let closer = stadium(v(-10.0, 5.399), v(10.0, 5.399), nm(0.1));
        assert_eq!(distance(&arc_t, &closer).0, Nm(199_000));
    }

    #[test]
    fn arc_to_track_nearest_point_is_inside_the_sweep() {
        // The track passes beside the arc's middle (45 degrees): the nearest point is there.
        let arc_t = arc(v(0.0, 0.0), nm(5.0), 0.0, 90.0, nm(0.1));
        // Track through (4, 4) going down-right: perpendicular distance to the circle at 45 deg.
        let tr = stadium(v(3.0, 5.0), v(6.0, 2.0), nm(0.1));
        let (g, pa, _) = distance(&arc_t, &tr);
        // The track line x + y = 8 is 8 / sqrt(2) = 5.657 mm from the centre; the arc's 45 degree
        // point is 5 mm out, so the gap is 5.657 - 5 - 0.1 - 0.1 = 0.457 mm.
        assert!((g.0 as f64 / 1e6 - 0.457).abs() < 0.002, "gap {g:?}");
        // The point on the arc's outline is 0.1 mm out from the arc's 45 degree point (3.536, 3.536).
        assert!((pa[0].mm64() - 3.607).abs() < 0.01 && (pa[1].mm64() - 3.607).abs() < 0.01, "{pa:?}");
    }

    #[test]
    fn arcs_crossing_or_nearby_concentric() {
        // Two concentric arcs of radius 3 and 3.5 mm over the same angles: 0.5 mm radial gap minus
        // the widths 0.2 each: 0.5 - 0.1 - 0.1 = 0.3 mm.
        let a = arc(v(0.0, 0.0), nm(3.0), 0.0, 90.0, nm(0.1));
        let b = arc(v(0.0, 0.0), nm(3.5), 0.0, 90.0, nm(0.1));
        assert!((gap_mm(distance(&a, &b)) - 0.3).abs() < 1e-6);
        // A ring crossing the arc: zero.
        let c = arc(v(0.0, 0.0), nm(3.1), 45.0, 200.0, nm(0.1));
        assert_eq!(distance(&a, &c).0, Nm(0));
    }

    /// Brute force: the smallest distance between two sampled curves, minus the radii, in mm.
    fn sampled(a: &Prim, b: &Prim) -> f64 {
        fn points(p: &Prim) -> Vec<V> {
            match p.core {
                Core::Point(c) => vec![c],
                Core::Segment(a, b) => (0..=400).map(|i| add(a, scale(sub(b, a), i as f64 / 400.0))).collect(),
                Core::Arc { c, rad, a0, sweep } => (0..=2000).map(|i| arc_at(c, rad, a0 + sweep * i as f64 / 2000.0)).collect(),
            }
        }
        let (pa, pb) = (points(a), points(b));
        let mut best = f64::INFINITY;
        for x in &pa {
            for y in &pb {
                best = best.min(dist(*x, *y));
            }
        }
        (best - a.r - b.r) / 1e6
    }

    #[test]
    fn matches_sampling_on_mixed_pairs() {
        let items = [
            stadium(v(0.0, 0.0), v(4.0, 1.0), nm(0.15)),
            disc(v(2.0, 3.0), nm(0.4)),
            arc(v(1.0, -2.0), nm(2.5), 200.0, 320.0, nm(0.2)),
            arc(v(-1.0, 1.0), nm(1.5), 300.0, 60.0, nm(0.1)),
            stadium(v(-3.0, -3.0), v(-1.0, -5.0), nm(0.1)),
        ];
        for a in &items {
            for b in &items {
                let (got, _, _) = distance(a, b);
                let want = sampled(a, b);
                let g = got.0 as f64 / 1e6;
                // The sampling only overestimates (by at most a sample step, ~0.01 mm here).
                assert!(g <= want.max(0.0) + 1e-6, "{a:?} {b:?}: exact {g} above sampled {want}");
                assert!(g >= want.max(0.0) - 0.01, "{a:?} {b:?}: exact {g} far below sampled {want}");
            }
        }
    }

    #[test]
    fn polygon_shapes_are_measured_edge_by_edge() {
        // A square pad 0.6 mm wide with its right edge at x = 0.5, and a track 0.1 mm to its right
        // (centre line at x = 0.6 + 0.1 mm wide track: edge at 0.55) -> gap 0.05 mm.
        let square = vec![Polygon {
            outer: vec![
                [Nm::from_mm(-0.5), Nm::from_mm(-0.5)],
                [Nm::from_mm(0.5), Nm::from_mm(-0.5)],
                [Nm::from_mm(0.5), Nm::from_mm(0.5)],
                [Nm::from_mm(-0.5), Nm::from_mm(0.5)],
            ],
            holes: vec![],
        }];
        let t = stadium(v(0.6, -2.0), v(0.6, 2.0), nm(0.05));
        assert_eq!(shape_distance(&t, &square).0, Nm(50_000));
        // Compared with the polygon measure of the same pair.
        let poly_t = geom2d::poly(geom2d::capsule(v(0.6, -2.0), v(0.6, 2.0), nm(0.05)));
        let (pg, _, _) = geom2d::distance(&poly_t, &square);
        assert!((pg.0 - 50_000).abs() < 2_000);
        // A disc inside the square: zero.
        assert_eq!(shape_distance(&disc(v(0.0, 0.0), nm(0.1)), &square).0, Nm(0));
    }
}
