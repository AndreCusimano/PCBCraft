//! The board as polygons: every object's copper / silk / mask shape on each layer,
//! unions per layer and per net, offsets (clearance), distances. Coordinates are integer nm
//! (`Pt`), polygons with holes. Uses the `i_overlay` crate for boolean operations.

use super::padgeom;
use crate::model::*;
use crate::units::{Nm, Pt};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::Overlay;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::angle::Angle;
use i_overlay::i_float::int::point::IntPoint;
use i_overlay::i_shape::int::shape::IntShapes;
use i_overlay::mesh::int::arc::ArcOptions;
use i_overlay::mesh::int::outline::offset::IntOutlineOffset;
use i_overlay::mesh::int::style::{IntLineJoin, IntOutlineStyle};
use std::f64::consts::PI;

/// A closed polygon (outer ring counter-clockwise, no repeated last point) with holes (clockwise).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Polygon {
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

/// Several disjoint polygons.
pub type Shape = Vec<Polygon>;

/// Arc / circle approximation: maximum distance between the true curve and the polygon.
pub const ARC_TOLERANCE: Nm = Nm(5_000);

/// Tolerance of the round joins made by `offset`; finer than `ARC_TOLERANCE` so that small
/// offsets keep their area (an offset square of 1 mm by 0.1 mm is within 0.03 % of the true area).
const OFFSET_TOLERANCE: Nm = Nm(1_000);

/// Fewest segments of a full circle, however small the circle.
const MIN_SEGMENTS: usize = 24;
/// Most segments of a full circle.
const MAX_SEGMENTS: usize = 1024;

/// A point in f64 nanometres (used while a primitive is built; rounded to `Pt` at the end).
pub type V = [f64; 2];

// ---------------------------------------------------------------- primitives

/// Segments of a full circle of radius `r` (nm) so that the inscribed polygon is within
/// `ARC_TOLERANCE` of the circle.
fn full_segments(r: f64) -> usize {
    let tol = ARC_TOLERANCE.0 as f64;
    if r <= tol {
        return MIN_SEGMENTS;
    }
    let n = (PI / (1.0 - tol / r).acos()).ceil() as usize;
    n.clamp(MIN_SEGMENTS, MAX_SEGMENTS)
}

/// Vertex radius factor for an `n`-gon: the vertices sit a little outside the circle so that the
/// polygon has the circle's area (the deviation stays below `ARC_TOLERANCE`).
fn vertex_factor(n: usize) -> f64 {
    let n = n as f64;
    (PI / (n / 2.0 * (2.0 * PI / n).sin())).sqrt()
}

/// Points of an arc from `a0` to `a1` (radians, counter-clockwise), inclusive, with the same
/// spacing as a full circle of `full` segments. The ends of a partial arc sit exactly on the
/// circle, so the straight sides they join keep their true position.
fn arc_points(c: V, r: f64, a0: f64, a1: f64, full: usize) -> Vec<V> {
    let sweep = a1 - a0;
    let whole = sweep.abs() >= 2.0 * PI - 1e-9;
    let steps = ((sweep.abs() / (2.0 * PI)) * full as f64).ceil().max(1.0) as usize;
    let rv = r * vertex_factor(full);
    (0..=steps)
        .map(|k| {
            let a = a0 + sweep * k as f64 / steps as f64;
            let rk = if !whole && (k == 0 || k == steps) { r } else { rv };
            [c[0] + rk * a.cos(), c[1] + rk * a.sin()]
        })
        .collect()
}

/// A full circle as a polygon (no repeated point).
pub fn circle(c: V, r: f64) -> Vec<V> {
    let n = full_segments(r);
    let mut pts = arc_points(c, r, 0.0, 2.0 * PI, n);
    pts.pop();
    pts
}

/// Stadium: the convex hull of two discs of radius `r` centred on `a` and `b`. Convex, so the
/// outline is built directly.
pub fn capsule(a: V, b: V, r: f64) -> Vec<V> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return circle(a, r);
    }
    let n = full_segments(r);
    let phi = dy.atan2(dx) + PI / 2.0; // direction of the left-hand normal
                                       // Around b from +normal through the forward direction to -normal, then around a back.
    let mut pts = arc_points(b, r, phi, phi - PI, n);
    pts.extend(arc_points(a, r, phi - PI, phi - 2.0 * PI, n));
    pts
}

/// Rounded rectangle centred on the origin, half sizes `hw`, `hh`, corner radius `r`.
pub fn rounded_rect(hw: f64, hh: f64, r: f64) -> Vec<V> {
    let r = r.clamp(0.0, hw.min(hh));
    if r <= 0.0 {
        return vec![[hw, -hh], [hw, hh], [-hw, hh], [-hw, -hh]];
    }
    let n = full_segments(r);
    let mut pts = Vec::new();
    let corners = [
        ([hw - r, -(hh - r)], -PI / 2.0),
        ([hw - r, hh - r], 0.0),
        ([-(hw - r), hh - r], PI / 2.0),
        ([-(hw - r), -(hh - r)], PI),
    ];
    for (c, a0) in corners {
        // Quarter turn, both ends included; the next corner starts where this one ends.
        pts.extend(arc_points(c, r, a0, a0 + PI / 2.0, n));
    }
    pts
}

/// Rounds every corner of a closed polygon with a circular arc of radius `r`; the straight sides stay.
/// Convex and concave corners alike: at a corner the arc touches both sides at a distance `r / tan(t/2)`
/// from the corner, where `t` is the angle between the two sides. That distance is capped at half of
/// each adjacent side, so neighbouring arcs never overlap and the radius shrinks on short sides.
/// `r <= 0`, straight corners and spikes stay sharp. The points come in perimeter order, one run per corner.
pub fn fillet_polygon(pts: &[V], r: f64) -> Vec<V> {
    let n = pts.len();
    if r <= 0.0 || n < 3 {
        return pts.to_vec();
    }
    let unit = |v: V| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt();
        if l < 1e-12 {
            ([0.0, 0.0], 0.0)
        } else {
            ([v[0] / l, v[1] / l], l)
        }
    };
    let mut out = Vec::new();
    for i in 0..n {
        let p = pts[i];
        let a = pts[(i + n - 1) % n];
        let b = pts[(i + 1) % n];
        let (ua, la) = unit([a[0] - p[0], a[1] - p[1]]);
        let (ub, lb) = unit([b[0] - p[0], b[1] - p[1]]);
        let theta = (ua[0] * ub[0] + ua[1] * ub[1]).clamp(-1.0, 1.0).acos();
        let half = theta / 2.0;
        if la < 1e-9 || lb < 1e-9 || half < 1e-6 || PI - theta < 1e-6 {
            out.push(p);
            continue;
        }
        let d = (r / half.tan()).min(la / 2.0).min(lb / 2.0);
        let rr = d * half.tan();
        let t1 = [p[0] + ua[0] * d, p[1] + ua[1] * d];
        let t2 = [p[0] + ub[0] * d, p[1] + ub[1] * d];
        let (bis, _) = unit([ua[0] + ub[0], ua[1] + ub[1]]);
        let dc = rr / half.sin();
        let c = [p[0] + bis[0] * dc, p[1] + bis[1] * dc];
        let a1 = (t1[1] - c[1]).atan2(t1[0] - c[0]);
        let a2 = (t2[1] - c[1]).atan2(t2[0] - c[0]);
        let mut sweep = a2 - a1;
        while sweep > PI {
            sweep -= 2.0 * PI;
        }
        while sweep < -PI {
            sweep += 2.0 * PI;
        }
        let steps = ((sweep.abs() / (2.0 * PI)) * full_segments(rr) as f64).ceil().max(1.0) as usize;
        for k in 0..=steps {
            let t = a1 + sweep * k as f64 / steps as f64;
            out.push([c[0] + rr * t.cos(), c[1] + rr * t.sin()]);
        }
    }
    out
}

/// Arc track of radius `r` and width `w` between `start_deg` and `end_deg`, counter-clockwise in
/// board coordinates; `end == start` is a full turn, as in the editor. The ends are round, like
/// straight tracks (`capsule`) and like the Gerber writer's stroke: an annular sector plus a disc of
/// diameter `w` at each end.
fn arc_sector(c: V, r: f64, w: f64, start_deg: f64, end_deg: f64) -> Shape {
    let mut sweep = (end_deg - start_deg).rem_euclid(360.0);
    if sweep < 1e-3 {
        sweep = 360.0;
    }
    let (ro, ri) = (r + w / 2.0, r - w / 2.0);
    let s = start_deg.to_radians();
    let d = sweep.to_radians();
    let full = full_segments(ro);
    if sweep >= 360.0 - 1e-3 {
        let outer = circle(c, ro);
        let holes = if ri > 0.0 { vec![pts_to_pt(&circle(c, ri))] } else { vec![] };
        return vec![Polygon {
            outer: pts_to_pt(&outer),
            holes,
        }];
    }
    let mut ring = arc_points(c, ro, s, s + d, full);
    if ri > 0.0 {
        let mut inner = arc_points(c, ri, s, s + d, full);
        inner.reverse();
        ring.extend(inner);
    } else {
        ring.push(c);
    }
    let sector = poly(ring);
    let end_cap = |deg: f64| {
        let a = deg.to_radians();
        poly(circle([c[0] + r * a.cos(), c[1] + r * a.sin()], w / 2.0))
    };
    let caps = union(&end_cap(start_deg), &end_cap(end_deg));
    union(&sector, &caps)
}

/// Rectangle with corners `min`/`max` turned by `deg` about its centre (board coordinates).
fn turned_rect(min: V, max: V, deg: f64) -> Vec<V> {
    let c = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0];
    let h = [(max[0] - min[0]).abs() / 2.0, (max[1] - min[1]).abs() / 2.0];
    [[-h[0], -h[1]], [h[0], -h[1]], [h[0], h[1]], [-h[0], h[1]]]
        .map(|q| {
            let t = rot(q, deg as f32);
            [c[0] + t[0], c[1] + t[1]]
        })
        .to_vec()
}

/// Turns a point by `deg` degrees with the sense of `sheet::rot_deg_v` (a quarter turn maps +x to +y).
/// Multiples of 90 are exact.
pub fn rot(p: V, deg: f32) -> V {
    let q = deg as f64 / 90.0;
    let (s, c) = if (q - q.round()).abs() < 1e-4 {
        match (q.round() as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    } else {
        let r = (deg as f64).to_radians();
        (r.sin(), r.cos())
    };
    [p[0] * c - p[1] * s, p[0] * s + p[1] * c]
}

/// Footprint frame to board frame: mirrored for a bottom footprint, turned, then moved.
pub fn place(fp: &Footprint, p: V) -> V {
    let p = if fp.bottom { [-p[0], p[1]] } else { p };
    let r = rot(p, fp.rot_deg);
    [r[0] + fp.pos[0].0 as f64, r[1] + fp.pos[1].0 as f64]
}

pub fn v(p: Pt) -> V {
    [p[0].0 as f64, p[1].0 as f64]
}

fn pt_of(p: V) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

fn pts_to_pt(ring: &[V]) -> Vec<Pt> {
    ring.iter().map(|p| pt_of(*p)).collect()
}

pub fn poly(ring: Vec<V>) -> Shape {
    if ring.len() < 3 {
        return vec![];
    }
    vec![Polygon {
        outer: pts_to_pt(&ring),
        holes: vec![],
    }]
}

// ---------------------------------------------------------------- items

fn text_box(t: &PcbText) -> Vec<V> {
    // Same estimate as the editor's text rectangle: 0.62 em per character, 1.2 lines high.
    let h = t.height.0 as f64;
    let w = t.text.chars().count() as f64 * h * 0.62;
    let anchor = resolve_anchor(t.style.as_ref(), (TbAlign::Center, TbVAlign::Middle));
    let (lo, hi) = anchored_box(v(t.pos), w, h * 1.2, anchor);
    vec![[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]]
}

/// Shape of one object on one layer (empty if the object has nothing there). Pads use their
/// shape, size, rotation and the footprint's position/rotation/side; tracks are stadium shapes per
/// segment; vias and round pads are circles; mask layers use pad size + mask expansion; paste
/// layers SMD pads.
pub fn item_shape(pcb: &Pcb, item: BoardItem, layer: Layer) -> Shape {
    match item {
        BoardItem::Pad { fp, pad } => padgeom::pad_shape_on(pcb, fp, pad, layer),
        BoardItem::TrackSeg { track, seg } => {
            let Some(t) = pcb.tracks.get(track) else { return vec![] };
            if t.layer != layer || seg + 1 >= t.points.len() {
                return vec![];
            }
            poly(capsule(v(t.points[seg]), v(t.points[seg + 1]), t.width.0 as f64 / 2.0))
        }
        BoardItem::Via(i) => {
            let Some(via) = pcb.vias.get(i) else { return vec![] };
            // A blind, buried or micro via is only on its span's copper and open mask sides.
            if !super::hdi::via_on(pcb, via, layer) {
                return vec![];
            }
            // Copper: the drilled-out diameter. Mask: that grown by the via's mask expansion on
            // this side, or nothing when the via is tented here.
            let radius = match layer {
                l if l.is_copper() => via.dia.0 as f64 / 2.0,
                Layer::TopSolder | Layer::BottomSolder => match super::maskpaste::via_mask_expansion(pcb, via, layer == Layer::BottomSolder) {
                    Some(e) => via.dia.0 as f64 / 2.0 + e.0 as f64,
                    None => return vec![],
                },
                _ => return vec![],
            };
            poly(circle(v(via.pos), radius))
        }
        BoardItem::Arc(i) => {
            let Some(a) = pcb.arcs.get(i) else { return vec![] };
            if a.layer != layer {
                return vec![];
            }
            arc_sector(v(a.center), a.radius.0 as f64, a.width.0 as f64, a.start_deg as f64, a.end_deg as f64)
        }
        BoardItem::Fill(i) => {
            let Some(f) = pcb.fills.get(i) else { return vec![] };
            if f.layer != layer {
                return vec![];
            }
            poly(turned_rect(v(f.min), v(f.max), f.rot_deg as f64))
        }
        BoardItem::Region(i) => {
            let Some(r) = pcb.regions.get(i) else { return vec![] };
            if r.layer != layer || r.outline.len() < 3 {
                return vec![];
            }
            let raw = vec![Polygon {
                outer: r.outline.clone(),
                holes: r.cutouts.iter().filter(|c| c.len() >= 3).cloned().collect(),
            }];
            normalize(&raw)
        }
        // A pour's filled copper (computed by `board::pour`); empty until it is filled.
        BoardItem::Pour(i) => {
            let Some(p) = pcb.pours.get(i) else { return vec![] };
            if p.layer != layer {
                return vec![];
            }
            super::pour::poly_shape(&p.filled)
        }
        BoardItem::Text(i) => {
            let Some(t) = pcb.texts.get(i) else { return vec![] };
            if t.layer != layer {
                return vec![];
            }
            poly(text_box(t))
        }
        BoardItem::Line(i) => {
            let Some(l) = pcb.lines.get(i) else { return vec![] };
            if l.layer != layer {
                return vec![];
            }
            poly(capsule(v(l.a), v(l.b), l.width.0 as f64 / 2.0))
        }
        BoardItem::KeepOut(i) => {
            let Some(k) = pcb.keepouts.get(i) else { return vec![] };
            // A keep-out without a layer lives on the Keep-Out layer.
            if k.layer.unwrap_or(Layer::KeepOut) != layer || k.outline.len() < 3 {
                return vec![];
            }
            vec![Polygon {
                outer: k.outline.clone(),
                holes: vec![],
            }]
        }
        // The outline is not on a layer: see `board_shape`.
        BoardItem::Outline => vec![],
    }
}

/// Every object of the board, pads included, in a stable order.
pub fn all_items(pcb: &Pcb) -> Vec<BoardItem> {
    let mut out = Vec::new();
    for (fi, f) in pcb.footprints.iter().enumerate() {
        if let Some(def) = pcb.def_of(f) {
            out.extend((0..def.pads.len()).map(|pad| BoardItem::Pad { fp: fi, pad }));
        }
    }
    for (track, t) in pcb.tracks.iter().enumerate() {
        out.extend((0..t.points.len().saturating_sub(1)).map(|seg| BoardItem::TrackSeg { track, seg }));
    }
    out.extend((0..pcb.vias.len()).map(BoardItem::Via));
    out.extend((0..pcb.arcs.len()).map(BoardItem::Arc));
    out.extend((0..pcb.fills.len()).map(BoardItem::Fill));
    out.extend((0..pcb.regions.len()).map(BoardItem::Region));
    out.extend((0..pcb.texts.len()).map(BoardItem::Text));
    out.extend((0..pcb.lines.len()).map(BoardItem::Line));
    out.extend((0..pcb.keepouts.len()).map(BoardItem::KeepOut));
    out
}

/// Every object with something on `layer`, with its shape.
pub fn layer_items(pcb: &Pcb, layer: Layer) -> Vec<(BoardItem, Shape)> {
    all_items(pcb)
        .into_iter()
        .filter_map(|it| {
            let s = item_shape(pcb, it, layer);
            (!s.is_empty()).then_some((it, s))
        })
        .collect()
}

/// Union of everything on `layer`, the filled pours included (`all_items` leaves them out, since
/// the pour fill itself avoids the other copper). The Gerber writer draws the same set.
pub fn layer_shape(pcb: &Pcb, layer: Layer) -> Shape {
    let mut all: Shape = layer_items(pcb, layer).into_iter().flat_map(|(_, s)| s).collect();
    for pour in pcb.pours.iter().filter(|p| p.layer == layer) {
        all.extend(pour.filled.iter().map(|f| Polygon {
            outer: f.outer.clone(),
            holes: f.holes.clone(),
        }));
    }
    normalize(&all)
}

/// The board outline as a shape (rounded rectangle or polygon), with cut-outs if any.
pub fn board_shape(pcb: &Pcb) -> Shape {
    if !pcb.has_board() {
        return vec![];
    }
    match &pcb.outline {
        Some(ring) if ring.len() >= 3 => normalize(&poly(ring.iter().map(|p| v(*p)).collect())),
        Some(_) => vec![],
        None => {
            let (w, h) = (pcb.board_w.0 as f64, pcb.board_h.0 as f64);
            if w <= 0.0 || h <= 0.0 {
                return vec![];
            }
            let ring = rounded_rect(w / 2.0, h / 2.0, pcb.corner.0 as f64);
            let ring: Vec<V> = ring.into_iter().map(|p| [p[0] + w / 2.0, p[1] + h / 2.0]).collect();
            poly(ring)
        }
    }
}

// ---------------------------------------------------------------- i_overlay bridge

fn signed_area2(ring: &[Pt]) -> i128 {
    let n = ring.len();
    (0..n)
        .map(|i| {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            a[0].0 as i128 * b[1].0 as i128 - b[0].0 as i128 * a[1].0 as i128
        })
        .sum()
}

/// A ring as integer points, reversed when needed so that its signed area is positive (`ccw`)
/// or negative. The overlay engine's NonZero rule then sees outers and holes with opposite signs.
fn ring_to_int(ring: &[Pt], ccw: bool) -> Vec<IntPoint<i64>> {
    let mut out: Vec<IntPoint<i64>> = ring.iter().map(|p| IntPoint::new(p[0].0, p[1].0)).collect();
    let area = signed_area2(ring);
    if area != 0 && (area > 0) != ccw {
        out.reverse();
    }
    out
}

fn to_int(s: &Shape) -> IntShapes<i64> {
    s.iter()
        .filter(|p| p.outer.len() >= 3)
        .map(|p| {
            let mut contours = vec![ring_to_int(&p.outer, true)];
            contours.extend(p.holes.iter().filter(|h| h.len() >= 3).map(|h| ring_to_int(h, false)));
            contours
        })
        .collect()
}

fn ring_from_int(v: Vec<IntPoint<i64>>) -> Vec<Pt> {
    v.into_iter().map(|p| [Nm(p.x), Nm(p.y)]).collect()
}

fn from_int(s: IntShapes<i64>) -> Shape {
    s.into_iter()
        .filter_map(|sh| {
            let mut it = sh.into_iter();
            let outer = ring_from_int(it.next()?);
            let holes = it.map(ring_from_int).collect();
            Some(Polygon { outer, holes })
        })
        .collect()
}

fn run(subj: &IntShapes<i64>, clip: &IntShapes<i64>, rule: OverlayRule) -> Shape {
    from_int(Overlay::from_subj_and_clip(subj, clip).overlay(rule, FillRule::NonZero))
}

/// The shape as one clean set of disjoint polygons (overlaps merged, orientations fixed).
pub fn normalize(a: &Shape) -> Shape {
    let none: IntShapes<i64> = Vec::new();
    run(&to_int(a), &none, OverlayRule::Union)
}

/// Union of two shapes.
pub fn union(a: &Shape, b: &Shape) -> Shape {
    run(&to_int(a), &to_int(b), OverlayRule::Union)
}

/// `a` without `b`.
pub fn difference(a: &Shape, b: &Shape) -> Shape {
    run(&to_int(a), &to_int(b), OverlayRule::Difference)
}

/// Where both `a` and `b` are.
pub fn intersection(a: &Shape, b: &Shape) -> Shape {
    run(&to_int(a), &to_int(b), OverlayRule::Intersect)
}

/// Round-join step (radians) whose chord error on a join of radius `r` (nm) is within `tol`.
fn join_step(r: f64, tol: f64) -> f64 {
    let step = if r > tol { 2.0 * (1.0 - tol / r).acos() } else { PI / 4.0 };
    step.clamp(2.0 * PI / 1024.0, PI / 4.0)
}

/// Grows (`delta` > 0) or shrinks a shape with round corners.
pub fn offset(a: &Shape, delta: Nm) -> Shape {
    if a.is_empty() {
        return vec![];
    }
    if delta == Nm::ZERO {
        return normalize(a);
    }
    let step = join_step(delta.0.unsigned_abs() as f64, OFFSET_TOLERANCE.0 as f64);
    let Some(angle) = Angle::from_radians(step) else { return vec![] };
    let join = IntLineJoin::Round(ArcOptions {
        max_step: angle,
        rotation_precision: 5,
    });
    let style = IntOutlineStyle::new(delta.0).line_join(join);
    match to_int(a).outline(&style) {
        Ok(s) => from_int(s),
        Err(_) => vec![],
    }
}

// ---------------------------------------------------------------- distance and area

/// Edges of every ring of a shape, as (a, b) point pairs.
fn edges(a: &Shape) -> Vec<(Pt, Pt)> {
    let mut out = Vec::new();
    for p in a {
        for ring in std::iter::once(&p.outer).chain(p.holes.iter()) {
            let n = ring.len();
            out.extend((0..n).map(|i| (ring[i], ring[(i + 1) % n])));
        }
    }
    out
}

fn cross(o: [i128; 2], a: [i128; 2], b: [i128; 2]) -> i128 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn wide(p: Pt) -> [i128; 2] {
    [p[0].0 as i128, p[1].0 as i128]
}

fn on_segment(p: [i128; 2], a: [i128; 2], b: [i128; 2]) -> bool {
    p[0] >= a[0].min(b[0]) && p[0] <= a[0].max(b[0]) && p[1] >= a[1].min(b[1]) && p[1] <= a[1].max(b[1])
}

/// Exact test: the segments share at least one point (touching counts).
fn segments_touch(a: Pt, b: Pt, c: Pt, d: Pt) -> bool {
    let (a, b, c, d) = (wide(a), wide(b), wide(c), wide(d));
    let d1 = cross(c, d, a).signum();
    let d2 = cross(c, d, b).signum();
    let d3 = cross(a, b, c).signum();
    let d4 = cross(a, b, d).signum();
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    (d1 == 0 && on_segment(a, c, d)) || (d2 == 0 && on_segment(b, c, d)) || (d3 == 0 && on_segment(c, a, b)) || (d4 == 0 && on_segment(d, a, b))
}

/// Nearest point of segment `a`-`b` to `p`, and the distance to it.
fn nearest_on(p: V, a: V, b: V) -> (f64, V) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    let q = [a[0] + t * dx, a[1] + t * dy];
    ((p[0] - q[0]).hypot(p[1] - q[1]), q)
}

/// Point of intersection of two segments known to touch (a point on both).
fn touch_point(a: Pt, b: Pt, c: Pt, d: Pt) -> V {
    let (av, bv, cv, dv) = (v(a), v(b), v(c), v(d));
    for (p, s0, s1) in [(av, cv, dv), (bv, cv, dv), (cv, av, bv), (dv, av, bv)] {
        if on_segment(wide(pt_of(p)), wide(pt_of(s0)), wide(pt_of(s1))) {
            return p;
        }
    }
    // A proper crossing: intersect the two lines.
    let (r, s) = ([bv[0] - av[0], bv[1] - av[1]], [dv[0] - cv[0], dv[1] - cv[1]]);
    let den = r[0] * s[1] - r[1] * s[0];
    if den == 0.0 {
        return av;
    }
    let t = ((cv[0] - av[0]) * s[1] - (cv[1] - av[1]) * s[0]) / den;
    [av[0] + t * r[0], av[1] + t * r[1]]
}

/// Even-odd test of `p` against one ring (exact integer arithmetic).
fn ring_contains(ring: &[Pt], p: Pt) -> bool {
    let mut inside = false;
    let n = ring.len();
    let (px, py) = (p[0].0 as i128, p[1].0 as i128);
    for i in 0..n {
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let (ay, by) = (a[1].0 as i128, b[1].0 as i128);
        if (ay > py) != (by > py) {
            let (ax, bx) = (a[0].0 as i128, b[0].0 as i128);
            let dy = by - ay;
            // The crossing lies to the right of p exactly when t * dy < 0.
            let t = (px - ax) * dy - (py - ay) * (bx - ax);
            if t * dy < 0 {
                inside = !inside;
            }
        }
    }
    inside
}

/// `p` is on the filled part of the shape.
pub fn shape_contains(a: &Shape, p: Pt) -> bool {
    a.iter()
        .any(|poly| ring_contains(&poly.outer, p) && !poly.holes.iter().any(|h| ring_contains(h, p)))
}

/// Smallest distance between two shapes (0 if they overlap) and the two nearest points.
/// `Nm(i64::MAX)` when either shape is empty.
pub fn distance(a: &Shape, b: &Shape) -> (Nm, Pt, Pt) {
    let none = (Nm(i64::MAX), [Nm::ZERO; 2], [Nm::ZERO; 2]);
    if a.is_empty() || b.is_empty() {
        return none;
    }
    let (ea, eb) = (edges(a), edges(b));
    let mut best: Option<(f64, V, V)> = None;
    let consider = |d: f64, pa: V, pb: V, best: &mut Option<(f64, V, V)>| {
        if best.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
            *best = Some((d, pa, pb));
        }
    };
    for &(p, q) in &ea {
        for &(r, s) in &eb {
            if segments_touch(p, q, r, s) {
                let t = pt_of(touch_point(p, q, r, s));
                return (Nm::ZERO, t, t);
            }
            // Disjoint segments: the closest pair has an endpoint on one of them.
            for (e, other0, other1, from_a) in [(p, r, s, true), (q, r, s, true), (r, p, q, false), (s, p, q, false)] {
                let (d, near) = nearest_on(v(e), v(other0), v(other1));
                let (pa, pb) = if from_a { (v(e), near) } else { (near, v(e)) };
                consider(d, pa, pb, &mut best);
            }
        }
    }
    // No boundaries meet: the shapes are apart, or one lies inside the other.
    for pa in a {
        if let Some(p) = pa.outer.first() {
            if shape_contains(b, *p) {
                return (Nm::ZERO, *p, *p);
            }
        }
    }
    for pb in b {
        if let Some(p) = pb.outer.first() {
            if shape_contains(a, *p) {
                return (Nm::ZERO, *p, *p);
            }
        }
    }
    match best {
        Some((d, pa, pb)) => (Nm(d.round() as i64), pt_of(pa), pt_of(pb)),
        None => none,
    }
}

/// Area in mm² (outer rings minus holes).
pub fn area_mm2(a: &Shape) -> f64 {
    let area = |ring: &[Pt]| signed_area2(ring).abs();
    let total: i128 = a.iter().map(|p| area(&p.outer) - p.holes.iter().map(|h| area(h)).sum::<i128>()).sum();
    total as f64 / 2.0 / (1e6 * 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn square(x: f64, y: f64, s: f64) -> Shape {
        vec![Polygon {
            outer: vec![mm(x, y), mm(x + s, y), mm(x + s, y + s), mm(x, y + s)],
            holes: vec![],
        }]
    }

    fn pad(number: &str, x: f64, y: f64, w: f64, h: f64, shape: PadShape, layers: PadLayers) -> PadDef {
        PadDef {
            number: number.into(),
            pos: mm(x, y),
            size: [Nm::from_mm(w), Nm::from_mm(h)],
            shape,
            hole: Nm::ZERO,
            layers,
            rot_deg: 0.0,
            paste: layers == PadLayers::Top,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// A board with one footprint definition "T" holding the given pads, placed at `pos` with `rot`.
    fn board_with(pads: Vec<PadDef>, pos: (f64, f64), rot: f32, bottom: bool) -> Pcb {
        let mut pcb = Pcb::default();
        let def = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            description: String::new(),
            prefix: "T".into(),
            pads,
            graphics: vec![],
            courtyard: [mm(-5.0, -5.0), mm(5.0, 5.0)],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("T".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "T".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(pos.0, pos.1),
            rot_deg: rot,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    fn smd_rect(x: f64, y: f64, w: f64, h: f64) -> PadDef {
        pad("1", x, y, w, h, PadShape::Rect, PadLayers::Top)
    }

    fn pad_area(pcb: &Pcb, layer: Layer) -> f64 {
        area_mm2(&item_shape(pcb, BoardItem::Pad { fp: 0, pad: 0 }, layer))
    }

    fn assert_rel(got: f64, want: f64, rel: f64) {
        assert!((got - want).abs() <= want.abs() * rel, "got {got}, want {want} (rel {rel})");
    }

    #[test]
    fn rect_pad_area_is_its_size() {
        let pcb = board_with(vec![smd_rect(0.0, 0.0, 1.0, 1.0)], (10.0, 10.0), 0.0, false);
        assert_rel(pad_area(&pcb, Layer::Top), 1.0, 1e-6);
        // Only on its own side's copper, and on the top paste and mask.
        assert_eq!(pad_area(&pcb, Layer::Bottom), 0.0);
        assert_rel(pad_area(&pcb, Layer::TopPaste), 1.0, 1e-6);
        // The mask opening grows by the rule default (0.05 mm per side) and keeps sharp corners, as
        // the Gerber rectangle aperture does.
        assert_rel(pad_area(&pcb, Layer::TopSolder), 1.1 * 1.1, 1e-6);
        assert_eq!(pad_area(&pcb, Layer::BottomPaste), 0.0);
    }

    #[test]
    fn rotated_rect_pad_keeps_its_area_and_moves() {
        for rot in [30.0_f32, 45.0, 90.0] {
            let mut def_pad = smd_rect(0.0, 0.0, 2.0, 1.0);
            def_pad.rot_deg = rot;
            let pcb = board_with(vec![def_pad], (10.0, 10.0), 0.0, false);
            assert_rel(pad_area(&pcb, Layer::Top), 2.0, 1e-6);
        }
        // Footprint rotation by 90 turns a 2 x 1 pad into a 1 x 2 one (bounding box check).
        let pcb = board_with(vec![smd_rect(0.0, 0.0, 2.0, 1.0)], (10.0, 10.0), 90.0, false);
        let s = item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
        let xs: Vec<f64> = s[0].outer.iter().map(|p| p[0].mm64()).collect();
        let ys: Vec<f64> = s[0].outer.iter().map(|p| p[1].mm64()).collect();
        let w = xs.iter().cloned().fold(f64::MIN, f64::max) - xs.iter().cloned().fold(f64::MAX, f64::min);
        let h = ys.iter().cloned().fold(f64::MIN, f64::max) - ys.iter().cloned().fold(f64::MAX, f64::min);
        assert_rel(w, 1.0, 1e-6);
        assert_rel(h, 2.0, 1e-6);
    }

    #[test]
    fn bottom_footprint_mirrors_and_moves_smd_pads_to_bottom() {
        let pcb = board_with(vec![smd_rect(1.0, 0.0, 1.0, 1.0)], (10.0, 10.0), 0.0, true);
        assert_eq!(pad_area(&pcb, Layer::Top), 0.0);
        assert_rel(pad_area(&pcb, Layer::Bottom), 1.0, 1e-6);
        let s = item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Bottom);
        // The pad at +1 mm is mirrored to x = 9 mm.
        let cx: f64 = s[0].outer.iter().map(|p| p[0].mm64()).sum::<f64>() / 4.0;
        assert_rel(cx, 9.0, 1e-9);
    }

    #[test]
    fn disc_area_is_pi_r_squared() {
        let mut pcb = Pcb::default();
        pcb.stackup = Stackup::with_copper_layers(4);
        pcb.vias.push(Via {
            pos: mm(0.0, 0.0),
            dia: Nm::from_mm(2.0),
            hole: Nm::from_mm(1.0),
            net: NetId::NONE,
            ..Default::default()
        });
        let a = area_mm2(&item_shape(&pcb, BoardItem::Via(0), Layer::Top));
        assert_rel(a, PI, 1e-4);
        // Every copper layer; the bottom mask opening is the disc grown by the 0.05 mm rule default.
        assert_rel(area_mm2(&item_shape(&pcb, BoardItem::Via(0), Layer::Mid(1))), PI, 1e-4);
        assert_rel(area_mm2(&item_shape(&pcb, BoardItem::Via(0), Layer::BottomSolder)), PI * 1.05 * 1.05, 1e-4);
    }

    #[test]
    fn disc_points_stay_within_arc_tolerance() {
        let r = 1.0e6; // 1 mm
        let ring = circle([0.0, 0.0], r);
        let worst = ring.iter().map(|p| (p[0].hypot(p[1]) - r).abs()).fold(0.0, f64::max);
        assert!(worst <= ARC_TOLERANCE.0 as f64, "worst {worst} nm");
        // Edge midpoints are the furthest from the circle on the inside.
        let n = ring.len();
        let mid = [(ring[0][0] + ring[1][0]) / 2.0, (ring[0][1] + ring[1][1]) / 2.0];
        assert!(r - mid[0].hypot(mid[1]) <= ARC_TOLERANCE.0 as f64, "midpoint too far in ({n} points)");
    }

    #[test]
    fn capsule_area_is_length_times_width_plus_disc() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(0.0, 0.0), mm(10.0, 0.0)],
            net: NetId::NONE,
        });
        let a = area_mm2(&item_shape(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, Layer::Top));
        assert_rel(a, 10.0 * 0.2 + PI * 0.01, 1e-4);
        assert_eq!(area_mm2(&item_shape(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, Layer::Bottom)), 0.0);
    }

    #[test]
    fn union_of_two_overlapping_squares() {
        let a = square(0.0, 0.0, 1.0);
        let b = square(0.5, 0.0, 1.0);
        let u = union(&a, &b);
        assert_rel(area_mm2(&u), 1.5, 1e-9);
        assert_eq!(u.len(), 1);
        assert_rel(area_mm2(&intersection(&a, &b)), 0.5, 1e-9);
        assert_rel(area_mm2(&difference(&a, &b)), 0.5, 1e-9);
    }

    #[test]
    fn difference_with_a_hole() {
        let big = square(0.0, 0.0, 4.0);
        let small = square(1.0, 1.0, 2.0);
        let d = difference(&big, &small);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].holes.len(), 1);
        assert_rel(area_mm2(&d), 12.0, 1e-9);
    }

    #[test]
    fn offset_square_has_round_corners() {
        let s = square(0.0, 0.0, 1.0);
        let g = offset(&s, Nm::from_mm(0.1));
        let want = 1.2 * 1.2 - (4.0 - PI) * 0.01;
        assert_rel(area_mm2(&g), want, 1e-3);
        // Shrinking the same square by 0.1 gives a 0.8 mm square.
        assert_rel(area_mm2(&offset(&s, Nm::from_mm(-0.1))), 0.64, 1e-9);
    }

    #[test]
    fn distance_between_pads_and_overlap() {
        let a = square(0.0, 0.0, 1.0);
        let b = square(2.0, 0.0, 1.0);
        let (d, pa, pb) = distance(&a, &b);
        assert_eq!(d, Nm::from_mm(1.0));
        assert_eq!(pa[0], Nm::from_mm(1.0));
        assert_eq!(pb[0], Nm::from_mm(2.0));
        // Overlapping, touching and one inside the other are all zero.
        assert_eq!(distance(&a, &square(0.5, 0.5, 1.0)).0, Nm::ZERO);
        assert_eq!(distance(&a, &square(1.0, 0.0, 1.0)).0, Nm::ZERO);
        assert_eq!(distance(&a, &square(0.25, 0.25, 0.5)).0, Nm::ZERO);
        // Diagonal gap: 1 mm in x and 1 mm in y is sqrt(2) mm.
        let (dd, _, _) = distance(&a, &square(2.0, 2.0, 1.0));
        assert_rel(dd.mm64(), 2f64.sqrt(), 1e-6);
    }

    #[test]
    fn distance_of_a_shape_inside_a_hole_is_not_zero() {
        let big = difference(&square(0.0, 0.0, 4.0), &square(1.0, 1.0, 2.0));
        let inner = square(1.25, 1.25, 0.5);
        let (d, _, _) = distance(&big, &inner);
        assert_rel(d.mm64(), 0.25, 1e-6);
    }

    #[test]
    fn pad_distance_from_the_model() {
        // Two 1 mm pads whose edges are 1 mm apart (centres 2 mm apart).
        let pcb = board_with(vec![smd_rect(-1.0, 0.0, 1.0, 1.0), smd_rect(1.0, 0.0, 1.0, 1.0)], (10.0, 10.0), 0.0, false);
        let a = item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
        let b = item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 1 }, Layer::Top);
        let (d, _, _) = distance(&a, &b);
        assert_eq!(d, Nm::from_mm(1.0));
    }

    #[test]
    fn mask_expansion_grows_the_pad() {
        let mut p = smd_rect(0.0, 0.0, 1.0, 1.0);
        p.mask_expansion = Nm::from_mm(0.1);
        let pcb = board_with(vec![p], (10.0, 10.0), 0.0, false);
        let mask = pad_area(&pcb, Layer::TopSolder);
        assert_rel(mask, 1.2 * 1.2, 1e-6);
        // The copper is unchanged.
        assert_rel(pad_area(&pcb, Layer::Top), 1.0, 1e-6);
    }

    #[test]
    fn board_shape_of_a_rounded_rectangle() {
        let pcb = Pcb {
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(64.0),
            corner: Nm::from_mm(4.0),
            ..Pcb::default()
        };
        let want = 5120.0 - (4.0 - PI) * 16.0;
        assert_rel(area_mm2(&board_shape(&pcb)), want, 1e-5);
        let square = Pcb {
            board_w: Nm::from_mm(10.0),
            board_h: Nm::from_mm(5.0),
            corner: Nm::ZERO,
            ..Pcb::default()
        };
        assert_rel(area_mm2(&board_shape(&square)), 50.0, 1e-9);
    }

    #[test]
    fn board_outline_polygon_is_its_own_shape() {
        let l = vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 4.0), mm(4.0, 4.0), mm(4.0, 10.0), mm(0.0, 10.0)];
        let pcb = Pcb {
            outline: Some(l),
            ..Pcb::default()
        };
        assert_rel(area_mm2(&board_shape(&pcb)), 64.0, 1e-9);
    }
}

#[cfg(test)]
mod fillet_tests {
    use super::*;

    fn area(p: &[V]) -> f64 {
        (0..p.len())
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            / 2.0
    }

    fn square() -> Vec<V> {
        vec![[1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0]]
    }

    #[test]
    fn radius_zero_keeps_the_polygon() {
        assert_eq!(fillet_polygon(&square(), 0.0), square());
    }

    #[test]
    fn a_rectangle_loses_the_corner_area_of_its_radius() {
        // Each convex corner loses r^2 (1 - pi/4) of area.
        let r = 0.5;
        let got = area(&fillet_polygon(&square(), r)).abs();
        let want = 4.0 - 4.0 * r * r * (1.0 - std::f64::consts::PI / 4.0);
        assert!((got - want).abs() < 0.01 * want, "{got} vs {want}");
    }

    #[test]
    fn a_big_radius_is_limited_to_half_the_short_side() {
        // A 2 x 2 square with radius 50: each corner is limited to the half side (1), so the result is the
        // unit circle and nothing lies outside the square.
        let pts = fillet_polygon(&square(), 50.0);
        assert!(pts.iter().all(|p| p[0].abs() <= 1.0 + 1e-9 && p[1].abs() <= 1.0 + 1e-9));
        assert!(
            pts.iter().all(|p| ((p[0] * p[0] + p[1] * p[1]).sqrt() - 1.0).abs() < 1e-6),
            "on the unit circle"
        );
    }

    #[test]
    fn a_concave_corner_is_filled_with_an_arc() {
        // An L whose inner corner (1, 1) is concave. Rounding it adds material, so the area grows.
        let l = vec![[0.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0], [1.0, 2.0], [0.0, 2.0]];
        // Five convex corners lose r^2 (1 - pi/4) each; the concave one gains the same piece back.
        let before = area(&l).abs();
        let rounded = fillet_polygon(&l, 0.5);
        assert!(rounded.len() > l.len(), "the corners get arc points");
        let after = area(&rounded).abs();
        let piece = 0.25 * (1.0 - std::f64::consts::PI / 4.0);
        let want = before - 4.0 * piece;
        assert!((after - want).abs() < 0.02, "{after} vs {want}");
        assert!(rounded
            .iter()
            .all(|p| p[0] >= -1e-9 && p[1] >= -1e-9 && p[0] <= 2.0 + 1e-9 && p[1] <= 2.0 + 1e-9));
    }

    #[test]
    fn a_straight_point_gets_no_arc() {
        let pts = vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let out = fillet_polygon(&pts, 0.3);
        assert!(out.iter().any(|p| *p == [1.0, 0.0]), "the straight point is kept");
    }
}
