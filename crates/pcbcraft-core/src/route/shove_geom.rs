//! Geometry helpers of push-and-shove: clearance conflicts between copper of different nets,
//! the board edge, and the 45° jog that moves a track segment sideways. Coordinates are f64 mm
//! where a direction is needed and integer nm (`Pt`) for stored points.

use crate::board::geom2d;
use crate::drc::ctx;
use crate::model::rules::{default_kind, RuleKind};
use crate::model::{BoardItem, Layer, Pcb};
use crate::units::{Nm, Pt};

pub type V = [f64; 2];

/// A pair of copper objects of different nets closer than their required clearance (touching or
/// overlapping included). `pa` is the nearest point on `a`, `pb` on `b` (mm).
#[derive(Clone, Debug)]
pub struct Conflict {
    pub a: BoardItem,
    pub b: BoardItem,
    pub layer: Layer,
    pub actual: Nm,
    pub required: Nm,
    pub pa: V,
    pub pb: V,
}

pub fn mm2(p: Pt) -> V {
    [p[0].mm64(), p[1].mm64()]
}

pub fn v_sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn v_add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1]]
}

pub fn v_scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k]
}

pub fn v_len(a: V) -> f64 {
    (a[0] * a[0] + a[1] * a[1]).sqrt()
}

pub fn v_dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

/// The unit vector of `a`, or None when `a` is (nearly) zero.
pub fn unit_or_none(a: V) -> Option<V> {
    let l = v_len(a);
    (l > 1e-12).then(|| v_scale(a, 1.0 / l))
}

/// Largest Clearance value of the enabled rules and of the default (an upper bound for any pair).
fn max_clearance(pcb: &Pcb) -> Nm {
    let mut max = match default_kind("Clearance") {
        Some(RuleKind::Clearance { min }) => min,
        _ => Nm::ZERO,
    };
    for r in pcb.rules.rules.iter().filter(|r| r.enabled) {
        if let RuleKind::Clearance { min } = &r.kind {
            max = max.max(*min);
        }
    }
    max
}

/// Every pair (one object `a` that is `active`, any `b`) of copper of different nets whose gap is
/// below the required clearance. A pair of two active objects is listed once. Gaps of 0 (overlap)
/// count as violations here, unlike the DRC report, because a shove must not leave them.
pub fn conflicts(pcb: &Pcb, active: &dyn Fn(BoardItem) -> bool) -> Vec<Conflict> {
    let ctx = ctx::build(pcb);
    let grow = max_clearance(pcb).0 as f64;
    let mut out = vec![];
    for lc in &ctx.layers {
        for (i, a) in lc.entries.iter().enumerate() {
            let a_act = active(a.item);
            if !a_act {
                continue;
            }
            let min = [a.bbox.0[0] - grow, a.bbox.0[1] - grow];
            let max = [a.bbox.1[0] + grow, a.bbox.1[1] + grow];
            let mut hits = lc.query(min, max);
            hits.sort_unstable();
            for j in hits {
                if j == i {
                    continue;
                }
                let b = &lc.entries[j];
                if active(b.item) && j < i {
                    continue;
                }
                if a.net == b.net {
                    continue;
                }
                let required = pcb.rules.clearance(&a.props, &b.props);
                if required.0 <= 0 {
                    continue;
                }
                let (actual, pa, pb) = geom2d::distance(&a.shape, &b.shape);
                if actual < required {
                    out.push(Conflict {
                        a: a.item,
                        b: b.item,
                        layer: lc.layer,
                        actual,
                        required,
                        pa: mm2(pa),
                        pb: mm2(pb),
                    });
                }
            }
        }
    }
    out
}

/// The copper layer on which `item` reaches outside the board (inset by its BoardOutlineClearance),
/// or None when it stays inside or the board has no shape.
pub fn outside_board(pcb: &Pcb, item: BoardItem) -> Option<(Layer, Nm)> {
    let board = geom2d::board_shape(pcb);
    if board.is_empty() {
        return None;
    }
    let props = pcb.item_props(item);
    let min = pcb.rules.board_outline_clearance(&props);
    let inset = if min.0 > 0 { geom2d::offset(&board, Nm(-min.0)) } else { board };
    let mut copper = pcb.stackup.copper_layers();
    if copper.is_empty() {
        copper = vec![Layer::Top, Layer::Bottom];
    }
    for layer in copper {
        let s = geom2d::item_shape(pcb, item, layer);
        if s.is_empty() {
            continue;
        }
        let out = geom2d::difference(&s, &inset);
        if geom2d::area_mm2(&out) > 1e-7 {
            return Some((layer, min));
        }
    }
    None
}

/// Whether vertex `idx` of track `track` is tied to other copper: a via or pad it touches, or another
/// track's copper. Anchored vertices must not move.
pub fn anchored(pcb: &Pcb, track: usize, idx: usize) -> bool {
    let Some(t) = pcb.tracks.get(track) else { return false };
    let Some(&q) = t.points.get(idx) else { return false };
    anchored_point(pcb, mm2(q), Some(track))
}

/// Whether the point `v` (mm) is tied to copper: a via or pad it touches, or a track other than
/// `skip` passing over it.
pub fn anchored_point(pcb: &Pcb, v: V, skip: Option<usize>) -> bool {
    const TOL: f64 = 1e-3;
    if pcb.vias.iter().any(|via| v_len(v_sub(v, mm2(via.pos))) <= via.dia.mm64() / 2.0 + TOL) {
        return true;
    }
    let mut layers = pcb.stackup.copper_layers();
    if layers.is_empty() {
        layers = vec![Layer::Top, Layer::Bottom];
    }
    for item in geom2d::all_items(pcb) {
        if let BoardItem::Pad { .. } = item {
            if layers.iter().any(|&layer| point_near_shape(&geom2d::item_shape(pcb, item, layer), v, TOL)) {
                return true;
            }
        }
    }
    for (ti, other) in pcb.tracks.iter().enumerate() {
        if Some(ti) == skip {
            continue;
        }
        let r = other.width.mm64() / 2.0 + TOL;
        if other.points.windows(2).any(|w| seg_dist(v, mm2(w[0]), mm2(w[1])) <= r) {
            return true;
        }
    }
    false
}

/// Distance from `p` to the segment a-b (mm).
fn seg_dist(p: V, a: V, b: V) -> f64 {
    let ab = v_sub(b, a);
    let l2 = v_dot(ab, ab);
    let t = if l2 > 0.0 { (v_dot(v_sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    v_len(v_sub(p, v_add(a, v_scale(ab, t))))
}

/// Whether `p` lies inside the shape or within `tol` mm of an outer outline.
fn point_near_shape(shape: &geom2d::Shape, p: V, tol: f64) -> bool {
    for poly in shape {
        let ring: Vec<V> = poly.outer.iter().map(|q| mm2(*q)).collect();
        let n = ring.len();
        if n < 3 {
            continue;
        }
        if (0..n).any(|i| seg_dist(p, ring[i], ring[(i + 1) % n]) <= tol) {
            return true;
        }
        let mut inside = false;
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                inside = !inside;
            }
        }
        if inside {
            return true;
        }
    }
    false
}

/// Moves segment `seg` of track `track` sideways by `h` mm towards `toward`, keeping its direction.
/// A free vertex moves with the segment. An anchored vertex (a pad, via or other track it touches)
/// stays, and a 45° jog leads from it to the moved line, so the neighbours bend. None when the segment
/// is too short for the jogs.
pub fn push_segment(pcb: &Pcb, track: usize, seg: usize, toward: V, h: f64) -> Option<Vec<Pt>> {
    let pts = &pcb.tracks.get(track)?.points;
    if seg + 1 >= pts.len() || h <= 0.0 {
        return None;
    }
    let p = mm2(pts[seg]);
    let q = mm2(pts[seg + 1]);
    let e = v_sub(q, p);
    let l = v_len(e);
    if l < 1e-9 {
        return None;
    }
    let u = v_scale(e, 1.0 / l);
    let mut n = [-u[1], u[0]];
    if v_dot(n, toward) < 0.0 {
        n = v_scale(n, -1.0);
    }
    // Joints of the track itself move with the segment (the neighbours bend); only vertices tied to
    // other copper stay.
    let free_s = !anchored(pcb, track, seg);
    let free_e = !anchored(pcb, track, seg + 1);
    if (!free_s || !free_e) && l < 2.0 * h + 1e-6 {
        return None;
    }
    let lift = |v: V| v_add(v, v_scale(n, h));
    let start: Vec<V> = if free_s { vec![lift(p)] } else { vec![p, v_add(p, v_scale(v_add(u, n), h))] };
    let end: Vec<V> = if free_e {
        vec![lift(q)]
    } else {
        vec![v_add(q, v_scale(v_add(v_scale(u, -1.0), n), h)), q]
    };
    let to_pt = |v: V| [Nm::from_mm(v[0]), Nm::from_mm(v[1])];
    let mut out: Vec<Pt> = pts[..seg].to_vec();
    out.extend(start.into_iter().map(to_pt));
    out.extend(end.into_iter().map(to_pt));
    out.extend_from_slice(&pts[seg + 2..]);
    Some(out)
}

/// Unit normal of segment `seg` of `points` (mm), or None for a zero-length segment.
pub fn seg_normal(points: &[Pt], seg: usize) -> Option<V> {
    let e = v_sub(mm2(*points.get(seg + 1)?), mm2(points[seg]));
    let l = v_len(e);
    (l > 1e-9).then(|| [-e[1] / l, e[0] / l])
}

/// Reference point of an item in mm (the centre of a via, the midpoint of a segment).
pub fn reference(pcb: &Pcb, item: BoardItem) -> V {
    match item {
        BoardItem::Via(i) => pcb.vias.get(i).map_or([0.0, 0.0], |v| mm2(v.pos)),
        BoardItem::TrackSeg { track, seg } => match pcb.tracks.get(track).and_then(|t| Some((t.points.get(seg)?, t.points.get(seg + 1)?))) {
            Some((a, b)) => v_scale(v_add(mm2(*a), mm2(*b)), 0.5),
            None => [0.0, 0.0],
        },
        _ => [0.0, 0.0],
    }
}
