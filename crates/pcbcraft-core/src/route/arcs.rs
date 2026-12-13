//! Curved routing: tangent arcs at the corners of tracks, the reverse ("make 45°": arcs
//! back into sharp corners), any-angle smoothing (string pulling), and the post-processing of
//! `find_path` results for `CornerStyle::Arc45` / `ArcAny`.
//!
//! A corner at vertex V between pieces with deflection φ gets the arc of radius r tangent to both
//! pieces; its tangent points lie t = r·tan(φ/2) from V. The radius starts at the rule's maximum and
//! shrinks (×0.8, down to the minimum) until the tangent fits on both pieces and every chord of the
//! arc keeps clearance (the router's obstacle field, plus the chord's sagitta). A corner where no
//! radius fits stays sharp. A vertex that same-net copper touches keeps its corner, and so do the
//! ends of a track, so every connection survives.
//!
//! Geometry is f64 nanometres, rounded to whole nanometres at the end. The arc is stored as
//! `BoardArc` (centre, radius, angles in degrees as f32); the track ends next to it are set to the
//! arc's own end points, so track and arc meet to within a nanometre.

use super::walk::obst::{net_props, Field};
use super::{CornerStyle, RouteRequest, RouteResult};
use crate::board::geom2d::{self, Polygon, Shape};
use crate::model::{BoardArc, BoardItem, Layer, NetId, Pcb, Track};
use crate::units::{Nm, Pt};

type P = [f64; 2];

/// Corners with less deflection than this (radians, 2°) stay sharp.
const MIN_DEFLECT: f64 = 2.0 * std::f64::consts::PI / 180.0;
/// Shortest tangent length (nm); shorter corners stay sharp.
const MIN_TANGENT: f64 = 10_000.0;
/// Largest sweep of one chord of a sampled arc (degrees).
const CHORD_DEG: f64 = 5.0;
/// Radius factor of one shrink step.
const SHRINK: f64 = 0.8;
/// Share of a piece one tangent may use when the piece's other end is also a rounded corner.
const SHARE_SHARED: f64 = 0.45;
/// Share of a piece one tangent may use when the piece's other end is a fixed point.
const SHARE_FREE: f64 = 0.9;
/// Points closer than this (nm) are one point.
const SAME_NM: f64 = 1.0;
/// Extra reach (nm) of the same-net copper test around a corner or a point.
const ANCHOR_MARGIN: f64 = 50_000.0;
/// How far ahead (in points) a string-pulling jump may reach.
const LOOKAHEAD: usize = 512;
/// Tolerance (nm) when an arc end is matched to a track end.
const END_TOL: f64 = 1_000.0;

fn f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_pt(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn len(a: P) -> f64 {
    a[0].hypot(a[1])
}

fn dist(a: P, b: P) -> f64 {
    len(sub(a, b))
}

fn unit(a: P) -> P {
    let l = len(a);
    if l < 1e-12 {
        [0.0, 0.0]
    } else {
        scale(a, 1.0 / l)
    }
}

/// Angle between the piece a→v and the piece v→b (0 = straight on).
fn deflection(a: P, v: P, b: P) -> f64 {
    dot(unit(sub(v, a)), unit(sub(b, v))).clamp(-1.0, 1.0).acos()
}

/// Point of a circle at `deg` degrees (counter-clockwise from +x, board coordinates), as `BoardArc` uses.
fn arc_point(center: P, radius: f64, deg: f64) -> P {
    let a = deg.to_radians();
    [center[0] + radius * a.cos(), center[1] + radius * a.sin()]
}

/// The two end points of a `BoardArc` (start, end), in nanometres.
pub fn arc_ends(a: &BoardArc) -> (P, P) {
    let c = f(a.center);
    let r = a.radius.0 as f64;
    (arc_point(c, r, a.start_deg as f64), arc_point(c, r, a.end_deg as f64))
}

/// Length (mm) of a `BoardArc`.
pub fn arc_len_mm(a: &BoardArc) -> f64 {
    a.radius.mm64() * ((a.end_deg as f64 - a.start_deg as f64).abs()).to_radians()
}

/// A tangent arc at one corner: the arc as stored (centre and radius in whole nanometres, angles
/// in degrees as `BoardArc` keeps them), and the points where it meets the incoming and the
/// outgoing piece.
#[derive(Clone, Debug)]
pub struct Corner {
    pub center: P,
    pub radius: f64,
    pub start_deg: f32,
    pub end_deg: f32,
    pub p_in: P,
    pub p_out: P,
}

/// The tangent arc at vertex `v` between `a` (before) and `b` (after) with radius `r` (nm), and
/// its tangent length. None for a straight vertex or a tangent that is too short.
fn tangent_arc(a: P, v: P, b: P, r: f64) -> Option<(Corner, f64)> {
    let u = unit(sub(v, a));
    let w = unit(sub(b, v));
    let phi = dot(u, w).clamp(-1.0, 1.0).acos();
    let turn = cross(u, w);
    if phi < MIN_DEFLECT || turn == 0.0 {
        return None;
    }
    let s = turn.signum();
    let t = r * (phi / 2.0).tan();
    if t < MIN_TANGENT {
        return None;
    }
    let t1 = sub(v, scale(u, t));
    let t2 = add(v, scale(w, t));
    // The centre lies on the inside of the turn, at distance r from the tangent point t1.
    let c_raw = add(t1, scale([-u[1], u[0]], s * r));
    let center = [c_raw[0].round(), c_raw[1].round()];
    let radius = r.round();
    let ang = |p: P| (p[1] - center[1]).atan2(p[0] - center[0]);
    let (a1, a2) = (ang(t1), ang(t2));
    // Counter-clockwise from `start` to `end`: the minor arc.
    let (start, end) = if s > 0.0 { (a1, a1 + phi) } else { (a2, a2 + phi) };
    let start_deg = start.to_degrees() as f32;
    let end_deg = end.to_degrees() as f32;
    let (in_deg, out_deg) = if s > 0.0 { (start_deg, end_deg) } else { (end_deg, start_deg) };
    let corner = Corner {
        center,
        radius,
        start_deg,
        end_deg,
        p_in: arc_point(center, radius, in_deg as f64),
        p_out: arc_point(center, radius, out_deg as f64),
    };
    Some((corner, t))
}

/// Chord points of a corner's arc (at most CHORD_DEG per chord) and the sagitta of one chord.
fn sample(c: &Corner) -> (Vec<P>, f64) {
    let (s0, s1) = (c.start_deg as f64, c.end_deg as f64);
    let sweep = s1 - s0;
    let n = (sweep / CHORD_DEG).ceil().max(1.0) as usize;
    let pts = (0..=n).map(|k| arc_point(c.center, c.radius, s0 + sweep * k as f64 / n as f64)).collect();
    let sag = c.radius * (1.0 - (sweep.to_radians() / n as f64 / 2.0).cos());
    (pts, sag)
}

fn arc_clear(c: &Corner, clear: &dyn Fn(P, P, f64) -> bool) -> bool {
    let (pts, sag) = sample(c);
    pts.windows(2).all(|w| clear(w[0], w[1], sag))
}

/// The largest radius in `rmax`, shrinking towards `rmin`, whose arc fits in `tmax` on both pieces
/// and keeps clearance.
fn fit_corner(a: P, v: P, b: P, rmin: f64, rmax: f64, tmax: f64, clear: &dyn Fn(P, P, f64) -> bool) -> Option<Corner> {
    let mut r = rmax;
    loop {
        if let Some((c, t)) = tangent_arc(a, v, b, r) {
            if t <= tmax && arc_clear(&c, clear) {
                return Some(c);
            }
        }
        if r <= rmin {
            return None;
        }
        r = (r * SHRINK).max(rmin);
    }
}

/// Rounds the corners of one polyline. Returns the pieces of track between the arcs (point lists,
/// in order) and the arcs: `corners[i]` joins `pieces[i]` to `pieces[i + 1]`.
/// `clear(a, b, extra)` tests a straight piece with `extra` added to the half width;
/// `anchored(p, reach)` tells whether same-net copper comes within `reach` of `p`.
fn round_polyline(
    pts: &[P],
    rmin: f64,
    rmax: f64,
    half_w: f64,
    clear: &dyn Fn(P, P, f64) -> bool,
    anchored: &dyn Fn(P, f64) -> bool,
) -> (Vec<Vec<P>>, Vec<Corner>) {
    let n = pts.len();
    if n < 3 || rmax <= 0.0 {
        return (vec![pts.to_vec()], vec![]);
    }
    let rmin = rmin.min(rmax);
    let seg = |i: usize| dist(pts[i], pts[i + 1]);
    // A corner may be rounded when it really turns and no same-net copper touches the part of the
    // pieces that the arc would remove.
    let cand: Vec<bool> = (0..n)
        .map(|i| {
            if i == 0 || i + 1 >= n {
                return false;
            }
            let phi = deflection(pts[i - 1], pts[i], pts[i + 1]);
            if phi < MIN_DEFLECT {
                return false;
            }
            let reach = (rmax * (phi / 2.0).tan()).min(seg(i - 1).min(seg(i))) + half_w + ANCHOR_MARGIN;
            !anchored(pts[i], reach)
        })
        .collect();
    let mut chosen: Vec<Option<Corner>> = vec![None; n];
    for i in 1..n - 1 {
        if !cand[i] {
            continue;
        }
        let share_l = if cand[i - 1] { SHARE_SHARED } else { SHARE_FREE };
        let share_r = if cand[i + 1] { SHARE_SHARED } else { SHARE_FREE };
        let tmax = (seg(i - 1) * share_l).min(seg(i) * share_r);
        chosen[i] = fit_corner(pts[i - 1], pts[i], pts[i + 1], rmin, rmax, tmax, clear);
    }
    let mut pieces = Vec::new();
    let mut corners = Vec::new();
    let mut cur = vec![pts[0]];
    for (i, &p) in pts.iter().enumerate().take(n - 1).skip(1) {
        match chosen[i].take() {
            Some(c) => {
                cur.push(c.p_in);
                pieces.push(std::mem::take(&mut cur));
                cur.push(c.p_out);
                corners.push(c);
            }
            None => cur.push(p),
        }
    }
    cur.push(pts[n - 1]);
    pieces.push(cur);
    (pieces, corners)
}

/// Any-angle smoothing (string pulling): from each kept point, the farthest later point that a
/// straight piece reaches clear of other-net copper is the next kept point. Kept points are the
/// ends and the vertices that same-net copper touches; they are never jumped over.
fn smooth_points(cx: &Round, layer: Layer, own: Option<usize>, pts: &[P]) -> Vec<P> {
    let n = pts.len();
    let Some(li) = cx.field.layer_index(layer) else { return pts.to_vec() };
    if n < 3 {
        return pts.to_vec();
    }
    let keep: Vec<bool> = (0..n)
        .map(|k| k == 0 || k + 1 == n || cx.anchors.touches(layer, cx.net, pts[k], cx.half_w + ANCHOR_MARGIN, own))
        .collect();
    let mut out = vec![pts[0]];
    let mut i = 0;
    while i + 1 < n {
        // A jump may not pass a kept point: it lands at or before the next one.
        let next_keep = (i + 1..n).find(|&k| keep[k]).unwrap_or(n - 1);
        let hi = (i + LOOKAHEAD).min(next_keep).min(n - 1);
        let mut j = i + 1;
        for cand in (i + 2..=hi).rev() {
            if cx.field.track_clear(li, pts[i], pts[cand], cx.half_w) {
                j = cand;
                break;
            }
        }
        out.push(pts[j]);
        i = j;
    }
    out
}

/// Copper of the board on the given layers with its net, for the "stays joined" test.
pub struct Anchors {
    layers: Vec<(Layer, Vec<Anchor>)>,
}

struct Anchor {
    net: NetId,
    track: Option<usize>,
    bb: [f64; 4],
    shape: Shape,
}

fn shape_bb(s: &Shape) -> [f64; 4] {
    let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for poly in s {
        for q in &poly.outer {
            let (x, y) = (q[0].0 as f64, q[1].0 as f64);
            bb = [bb[0].min(x), bb[1].min(y), bb[2].max(x), bb[3].max(y)];
        }
    }
    bb
}

fn square(bb: [f64; 4]) -> Shape {
    let ring = [[bb[0], bb[1]], [bb[2], bb[1]], [bb[2], bb[3]], [bb[0], bb[3]]];
    vec![Polygon {
        outer: ring.iter().map(|q| to_pt(*q)).collect(),
        holes: vec![],
    }]
}

/// Net of a board object (`NetId::NONE` for none), as the router's obstacle field reads it.
fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    let none = NetId::NONE;
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(fo) => pcb.def_of(fo).and_then(|d| d.pads.get(pad)).map_or(none, |p| pcb.pad_net(fo, &p.number)),
            None => none,
        },
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(none, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(none, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(none, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(none, |fl| fl.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(none, |r| r.net),
        _ => none,
    }
}

impl Anchors {
    pub fn new(pcb: &Pcb, layers: &[Layer]) -> Anchors {
        let layers = layers
            .iter()
            .map(|&l| {
                let items = geom2d::layer_items(pcb, l)
                    .into_iter()
                    .map(|(item, shape)| Anchor {
                        net: item_net(pcb, item),
                        track: match item {
                            BoardItem::TrackSeg { track, .. } => Some(track),
                            _ => None,
                        },
                        bb: shape_bb(&shape),
                        shape,
                    })
                    .collect();
                (l, items)
            })
            .collect();
        Anchors { layers }
    }

    /// Whether copper of `net` other than track `own` comes within `reach` of `p` on `layer`.
    pub fn touches(&self, layer: Layer, net: NetId, p: P, reach: f64, own: Option<usize>) -> bool {
        if net == NetId::NONE {
            return false;
        }
        let Some((_, items)) = self.layers.iter().find(|(l, _)| *l == layer) else {
            return false;
        };
        let bb = [p[0] - reach, p[1] - reach, p[0] + reach, p[1] + reach];
        let sq = square(bb);
        items.iter().any(|a| {
            a.net == net
                && !(a.track.is_some() && a.track == own)
                && a.bb[0] <= bb[2]
                && a.bb[2] >= bb[0]
                && a.bb[1] <= bb[3]
                && a.bb[3] >= bb[1]
                && geom2d::distance(&sq, &a.shape).0 == Nm(0)
        })
    }
}

/// What rounding one track needs: the obstacles of its net, the same-net copper, the radii and the width.
struct Round<'a> {
    field: &'a Field,
    anchors: &'a Anchors,
    net: NetId,
    rmin: f64,
    rmax: f64,
    half_w: f64,
}

fn round_on(cx: &Round, layer: Layer, own: Option<usize>, pts: &[P]) -> (Vec<Vec<P>>, Vec<Corner>) {
    let Some(li) = cx.field.layer_index(layer) else {
        return (vec![pts.to_vec()], vec![]);
    };
    let clear = |a: P, b: P, extra: f64| cx.field.track_clear(li, a, b, cx.half_w + extra);
    let anchored = |p: P, reach: f64| cx.anchors.touches(layer, cx.net, p, reach, own);
    round_polyline(pts, cx.rmin, cx.rmax, cx.half_w, &clear, &anchored)
}

/// Drops repeated points (within SAME_NM).
fn dedupe(pts: &[Pt]) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(pts.len());
    for &p in pts {
        let q = f(p);
        if out.last().is_none_or(|&l| dist(l, q) >= SAME_NM) {
            out.push(q);
        }
    }
    out
}

/// The track pieces (whole nanometres) of a rounded polyline; pieces with less than two points drop out.
fn tracks_of(pieces: &[Vec<P>], layer: Layer, width: Nm, net: NetId) -> Vec<Track> {
    pieces
        .iter()
        .filter_map(|p| {
            let mut pts: Vec<Pt> = Vec::new();
            for &q in p {
                let r = to_pt(q);
                if pts.last() != Some(&r) {
                    pts.push(r);
                }
            }
            (pts.len() >= 2).then_some(Track {
                locked: false,
                layer,
                width,
                points: pts,
                net,
            })
        })
        .collect()
}

fn arc_of(c: &Corner, layer: Layer, width: Nm, net: NetId) -> BoardArc {
    BoardArc {
        locked: false,
        layer,
        net,
        center: to_pt(c.center),
        radius: Nm(c.radius as i64),
        start_deg: c.start_deg,
        end_deg: c.end_deg,
        width,
    }
}

/// (min, max) radius in nm of a net's corners, from the RoutingCorners rule; `max_override` replaces the maximum.
fn radii_of(pcb: &Pcb, net: NetId, max_override: Option<Nm>) -> (f64, f64) {
    let (_, rmin, rmax) = pcb.rules.routing_corners(&net_props(pcb, net, None));
    let max = max_override.unwrap_or(rmax).0 as f64;
    (rmin.0 as f64, max)
}

/// The post-processing of `find_path` for `CornerStyle::Arc45` / `ArcAny`: an any-angle route is
/// smoothed first, then the corners of its tracks are rounded with the RoutingCorners radii.
/// Vias and the start and end points are kept.
pub fn post_process(pcb: &Pcb, req: &RouteRequest, res: RouteResult) -> RouteResult {
    let layers = pcb.stackup.copper_layers();
    let field = Field::build(pcb, req.net, &layers, req.clearance.map(|c| c.0 as f64));
    let anchors = Anchors::new(pcb, &layers);
    let (rmin, rmax) = radii_of(pcb, req.net, None);
    let smooth = req.corners == CornerStyle::ArcAny;
    let mut out = RouteResult {
        vias: res.vias,
        ..Default::default()
    };
    for t in res.tracks {
        let cx = Round {
            field: &field,
            anchors: &anchors,
            net: req.net,
            rmin,
            rmax,
            half_w: t.width.0 as f64 / 2.0,
        };
        let pts = dedupe(&t.points);
        let pts = if smooth { smooth_points(&cx, t.layer, None, &pts) } else { pts };
        let (pieces, corners) = round_on(&cx, t.layer, None, &pts);
        out.tracks.extend(tracks_of(&pieces, t.layer, t.width, req.net));
        out.arcs.extend(corners.iter().map(|c| arc_of(c, t.layer, t.width, req.net)));
    }
    let track_mm: f64 = out
        .tracks
        .iter()
        .map(|t| t.points.windows(2).map(|w| dist(f(w[0]), f(w[1]))).sum::<f64>())
        .sum::<f64>()
        / 1e6;
    out.length_mm = track_mm + out.arcs.iter().map(arc_len_mm).sum::<f64>();
    out
}

/// What a track command changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArcReport {
    /// Tracks replaced by pieces and arcs (or smoothed).
    pub tracks: usize,
    /// Arcs made.
    pub corners: usize,
}

/// "Make arcs": rounds the corners of the given tracks (indices into `pcb.tracks`). `radius`
/// overrides the rule's maximum radius (the minimum stays the rule's, capped by it). With `smooth`,
/// each track is first string-pulled to fewer any-angle pieces. Tracks without a net are left alone.
/// Each changed track is replaced by its pieces and the new arcs.
pub fn round_tracks(pcb: &mut Pcb, tracks: &[usize], radius: Option<Nm>, smooth: bool) -> ArcReport {
    let layers = pcb.stackup.copper_layers();
    let anchors = Anchors::new(pcb, &layers);
    let mut wanted: Vec<usize> = tracks
        .iter()
        .copied()
        .filter(|&ti| pcb.tracks.get(ti).is_some_and(|t| t.net != NetId::NONE))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    // One obstacle field per net.
    let mut fields: Vec<(NetId, Field, f64, f64)> = Vec::new();
    let mut plans: Vec<(usize, Vec<Track>, Vec<BoardArc>)> = Vec::new();
    let mut report = ArcReport::default();
    for &ti in &wanted {
        let t = pcb.tracks[ti].clone();
        if !fields.iter().any(|(n, ..)| *n == t.net) {
            let field = Field::build(pcb, t.net, &layers, None);
            let (rmin, rmax) = radii_of(pcb, t.net, radius);
            fields.push((t.net, field, rmin.min(rmax), rmax));
        }
        let (_, field, rmin, rmax) = fields.iter().find(|(n, ..)| *n == t.net).expect("field built above");
        let cx = Round {
            field,
            anchors: &anchors,
            net: t.net,
            rmin: *rmin,
            rmax: *rmax,
            half_w: t.width.0 as f64 / 2.0,
        };
        let original = dedupe(&t.points);
        let pts = if smooth {
            smooth_points(&cx, t.layer, Some(ti), &original)
        } else {
            original.clone()
        };
        let (pieces, corners) = round_on(&cx, t.layer, Some(ti), &pts);
        if corners.is_empty() && pts.len() == original.len() {
            continue;
        }
        report.tracks += 1;
        report.corners += corners.len();
        let new_tracks = tracks_of(&pieces, t.layer, t.width, t.net);
        let new_arcs = corners.iter().map(|c| arc_of(c, t.layer, t.width, t.net)).collect();
        plans.push((ti, new_tracks, new_arcs));
    }
    // Remove the replaced tracks (highest index first), then add their pieces and arcs.
    let mut remove: Vec<usize> = plans.iter().map(|p| p.0).collect();
    remove.sort_unstable_by(|a, b| b.cmp(a));
    for ti in remove {
        pcb.tracks.remove(ti);
    }
    for (_, new_tracks, new_arcs) in plans {
        pcb.tracks.extend(new_tracks);
        pcb.arcs.extend(new_arcs);
    }
    report
}

/// The track end at point `e` of the same net, layer and width: (track index, whether it is the
/// start, the neighbouring point along the track). None when there is no such end, or more than one.
fn track_end_at(pcb: &Pcb, net: NetId, layer: Layer, width: Nm, e: P) -> Option<(usize, bool, P)> {
    let mut found = None;
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if t.net != net || t.layer != layer || t.width != width || t.points.len() < 2 {
            continue;
        }
        let n = t.points.len();
        for (at_start, idx, nb) in [(true, 0, 1), (false, n - 1, n - 2)] {
            if dist(f(t.points[idx]), e) <= END_TOL {
                if found.is_some() {
                    return None;
                }
                found = Some((ti, at_start, f(t.points[nb])));
            }
        }
    }
    found
}

/// The corner point where the two tracks at the arc's ends would meet, beyond the arc.
fn corner_of(pcb: &Pcb, ai: usize) -> Option<(usize, usize, P)> {
    let a = &pcb.arcs[ai];
    let (e0, e1) = arc_ends(a);
    let (ta, _, nba) = track_end_at(pcb, a.net, a.layer, a.width, e0)?;
    let (tb, _, nbb) = track_end_at(pcb, a.net, a.layer, a.width, e1)?;
    if ta == tb {
        return None;
    }
    // Each track runs away from the arc along (end - neighbour); the corner is where those lines meet.
    let da = sub(e0, nba);
    let db = sub(e1, nbb);
    let den = cross(da, db);
    if den.abs() < 1e-9 * len(da) * len(db) {
        return None;
    }
    let s = cross(sub(e1, e0), db) / den;
    let v = add(e0, scale(da, s));
    if dot(sub(v, e0), da) <= 0.0 || dot(sub(v, e1), db) <= 0.0 {
        return None;
    }
    Some((ta, tb, v))
}

/// "Make 45°": turns the arcs of `nets` (all nets when None) back into sharp corners, where two
/// tracks of the same net, layer and width meet them. The two tracks are joined into one at the
/// corner. Returns how many arcs were turned back.
pub fn straighten_arcs(pcb: &mut Pcb, nets: Option<&[NetId]>) -> usize {
    let mut count = 0;
    loop {
        let found = (0..pcb.arcs.len()).find_map(|ai| {
            let a = &pcb.arcs[ai];
            if a.net == NetId::NONE || !a.layer.is_copper() || nets.is_some_and(|ns| !ns.contains(&a.net)) {
                return None;
            }
            corner_of(pcb, ai).map(|c| (ai, c))
        });
        let Some((ai, (ta, tb, v))) = found else { break };
        let (e0, e1) = arc_ends(&pcb.arcs[ai]);
        // Orient track A to end at e0 and track B to start at e1, then join them at the corner.
        let mut a_pts = pcb.tracks[ta].points.clone();
        if dist(f(a_pts[0]), e0) <= END_TOL {
            a_pts.reverse();
        }
        let mut b_pts = pcb.tracks[tb].points.clone();
        if dist(f(*b_pts.last().expect("two points")), e1) <= END_TOL {
            b_pts.reverse();
        }
        let mut merged: Vec<Pt> = a_pts[..a_pts.len() - 1].to_vec();
        merged.push(to_pt(v));
        merged.extend_from_slice(&b_pts[1..]);
        pcb.tracks[ta].points = merged;
        pcb.tracks.remove(tb);
        pcb.arcs.remove(ai);
        count += 1;
    }
    count
}

/// "Smooth": string-pulls the given tracks to fewer any-angle pieces (no corners are made).
/// Returns the number of tracks changed.
pub fn smooth_tracks(pcb: &mut Pcb, tracks: &[usize]) -> usize {
    round_tracks(pcb, tracks, Some(Nm(0)), true).tracks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::geom2d::{distance, item_shape};
    use crate::model::{BoardItem, Layer, NetId, Pcb, Track};
    use crate::route::{find_path, request_for, CornerStyle};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    fn board(nets: &[&str]) -> (Pcb, Vec<NetId>) {
        let mut p = Pcb::default();
        let ids = nets.iter().map(|n| p.add_net(n, "Default")).collect();
        (p, ids)
    }

    fn wire(p: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) -> usize {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.25),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
        p.tracks.len() - 1
    }

    /// Smallest copper distance (mm) between the items `a` and the items `b` on layer `l`.
    fn gap_mm(p: &Pcb, l: Layer, a: &[BoardItem], b: &[BoardItem]) -> f64 {
        let mut best = f64::MAX;
        for &x in a {
            for &y in b {
                let (sx, sy) = (item_shape(p, x, l), item_shape(p, y, l));
                if sx.is_empty() || sy.is_empty() {
                    continue;
                }
                best = best.min(distance(&sx, &sy).0.mm64());
            }
        }
        best
    }

    /// Track segments and arcs of the board, except the track `skip`.
    fn items_except(p: &Pcb, skip: usize) -> Vec<BoardItem> {
        let mut v: Vec<BoardItem> = Vec::new();
        for (ti, t) in p.tracks.iter().enumerate() {
            if ti == skip {
                continue;
            }
            v.extend((0..t.points.len().saturating_sub(1)).map(|seg| BoardItem::TrackSeg { track: ti, seg }));
        }
        v.extend((0..p.arcs.len()).map(BoardItem::Arc));
        v
    }

    fn near(a: P, b: Pt) -> bool {
        (a[0] - b[0].0 as f64).abs() <= 1.0 && (a[1] - b[1].0 as f64).abs() <= 1.0
    }

    #[test]
    fn l_track_becomes_line_arc_line_with_tangent_arc() {
        let (mut p, ids) = board(&["SIG"]);
        wire(&mut p, ids[0], Layer::Top, &[(10.0, 20.0), (20.0, 20.0), (20.0, 30.0)]);
        let rep = round_tracks(&mut p, &[0], Some(mm(2.0)), false);
        assert_eq!(rep, ArcReport { tracks: 1, corners: 1 });
        assert_eq!(p.tracks.len(), 2, "two straight pieces");
        assert_eq!(p.arcs.len(), 1);
        let arc = p.arcs[0].clone();
        assert_eq!(arc.radius, mm(2.0));
        // Tangent arc of radius 2 at the corner (20, 20): centre (18, 22), a quarter circle.
        assert!(near(f(arc.center), pt(18.0, 22.0)), "centre {:?}", arc.center);
        assert!((arc.end_deg - arc.start_deg - 90.0).abs() < 1e-3, "sweep {}", arc.end_deg - arc.start_deg);
        // Both pieces end on the arc, to the nanometre.
        let (e0, e1) = arc_ends(&arc);
        let (first, second) = (p.tracks[0].points.clone(), p.tracks[1].points.clone());
        let ok = (near(e0, *first.last().unwrap()) && near(e1, second[0])) || (near(e1, *first.last().unwrap()) && near(e0, second[0]));
        assert!(ok, "arc ends {e0:?} {e1:?}, track ends {first:?} {second:?}");
        // Track ends stay where they were.
        assert_eq!(first[0], pt(10.0, 20.0));
        assert_eq!(*second.last().unwrap(), pt(20.0, 30.0));
        // Length: two 8 mm lines and a 2 mm quarter circle.
        let expect = 8.0 + 8.0 + 2.0 * std::f64::consts::PI / 2.0;
        let got = crate::board::length::net_length(&p, ids[0]);
        assert!((got - expect).abs() < 1e-4, "{got} vs {expect}");
    }

    #[test]
    fn straighten_restores_the_sharp_corner() {
        let (mut p, ids) = board(&["SIG"]);
        wire(&mut p, ids[0], Layer::Top, &[(10.0, 20.0), (20.0, 20.0), (20.0, 30.0)]);
        round_tracks(&mut p, &[0], Some(mm(2.0)), false);
        assert_eq!(straighten_arcs(&mut p, None), 1);
        assert!(p.arcs.is_empty());
        assert_eq!(p.tracks.len(), 1, "the pieces are joined again");
        assert!(
            near(f(p.tracks[0].points[1]), pt(20.0, 20.0)) && p.tracks[0].points.len() == 3,
            "{:?}",
            p.tracks[0].points
        );
    }

    #[test]
    fn arc_keeps_clearance_by_shrinking_the_radius() {
        let (mut p, ids) = board(&["SIG", "OTHER"]);
        wire(&mut p, ids[0], Layer::Top, &[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)]);
        // A small other-net track on the arc of radius 2 about (28, 22) (its midpoint is at (29.414, 20.586)).
        wire(&mut p, ids[1], Layer::Top, &[(29.414, 20.586), (29.42, 20.592)]);
        round_tracks(&mut p, &[0], Some(mm(2.0)), false);
        assert_eq!(p.arcs.len(), 1, "a smaller arc still fits");
        let r = p.arcs[0].radius.mm();
        assert!(r < 2.0 && r >= 0.5, "radius {r}");
        // Rounding removed track 0 and appended its pieces, so the obstacle is found by its net.
        let obstacle = p.tracks.iter().position(|t| t.net == ids[1]).expect("the obstacle");
        let gap = gap_mm(&p, Layer::Top, &items_except(&p, obstacle), &[BoardItem::TrackSeg { track: obstacle, seg: 0 }]);
        assert!(gap >= 0.2, "gap {gap} mm");
    }

    #[test]
    fn corner_stays_sharp_when_no_radius_fits() {
        let (mut p, ids) = board(&["SIG", "OTHER"]);
        let t = wire(&mut p, ids[0], Layer::Top, &[(20.0, 20.0), (30.0, 20.0), (30.0, 30.0)]);
        // The rule allows only radius 2 mm, and an other-net track sits on that arc (midpoint (29.414, 20.586)).
        let rule = p.rules.rules.iter_mut().find(|r| r.name == "RoutingCorners").expect("default rule");
        rule.kind = crate::model::RuleKind::RoutingCorners {
            style: crate::model::CornerShape::Arc45,
            radius_min: mm(2.0),
            radius_max: mm(2.0),
        };
        wire(&mut p, ids[1], Layer::Top, &[(29.414, 20.586), (29.42, 20.592)]);
        let rep = round_tracks(&mut p, &[t], None, false);
        assert_eq!(rep.corners, 0);
        assert!(p.arcs.is_empty());
        assert_eq!(p.tracks[0].points.len(), 3, "track unchanged");
    }

    #[test]
    fn any_angle_smoothing_shortens_a_zigzag() {
        let (mut p, ids) = board(&["SIG"]);
        let zig = [
            (5.0, 30.0),
            (7.0, 32.0),
            (9.0, 30.0),
            (11.0, 32.0),
            (13.0, 30.0),
            (15.0, 32.0),
            (17.0, 30.0),
            (30.0, 30.0),
        ];
        wire(&mut p, ids[0], Layer::Top, &zig);
        let before = crate::board::length::net_length(&p, ids[0]);
        assert_eq!(smooth_tracks(&mut p, &[0]), 1);
        assert_eq!(p.tracks.len(), 1);
        assert_eq!(p.tracks[0].points, vec![pt(5.0, 30.0), pt(30.0, 30.0)]);
        let after = crate::board::length::net_length(&p, ids[0]);
        assert!(after < before - 1.0, "{before} -> {after}");
        assert!((after - 25.0).abs() < 1e-6);
    }

    #[test]
    fn find_path_with_arc_corners_is_joined_and_clear() {
        let (mut p, ids) = board(&["SIG", "WALL"]);
        wire(&mut p, ids[1], Layer::Top, &[(40.0, -5.0), (40.0, 45.0)]);
        let mut req = request_for(&p, ids[0], pt(10.0, 30.0), Layer::Top, pt(60.0, 30.0), vec![Layer::Top]);
        req.allow_vias = false;
        req.corners = CornerStyle::Arc45;
        let r = find_path(&p, &req).expect("a detour");
        assert!(!r.arcs.is_empty(), "the detour has corners to round");
        let mut q = p.clone();
        let wall = q.tracks.len() - 1;
        q.tracks.extend(r.tracks.iter().cloned());
        q.arcs.extend(r.arcs.iter().cloned());
        let gap = gap_mm(&q, Layer::Top, &items_except(&q, wall), &[BoardItem::TrackSeg { track: wall, seg: 0 }]);
        assert!(gap >= 0.2, "gap {gap} mm");
        let track_mm: f64 = r
            .tracks
            .iter()
            .map(|t| t.points.windows(2).map(|w| dist(f(w[0]), f(w[1]))).sum::<f64>())
            .sum::<f64>()
            / 1e6;
        let expect = track_mm + r.arcs.iter().map(arc_len_mm).sum::<f64>();
        assert!((r.length_mm - expect).abs() < 1e-6, "{} vs {}", r.length_mm, expect);
    }

    #[test]
    fn rule_sets_the_corner_style_of_requests() {
        let (mut p, ids) = board(&["SIG"]);
        let req = request_for(&p, ids[0], pt(1.0, 1.0), Layer::Top, pt(2.0, 2.0), vec![Layer::Top]);
        assert_eq!(req.corners, CornerStyle::Diagonal45, "default");
        let rule = p.rules.rules.iter_mut().find(|r| r.name == "RoutingCorners").expect("default rule");
        rule.kind = crate::model::RuleKind::RoutingCorners {
            style: crate::model::CornerShape::ArcAny,
            radius_min: mm(0.5),
            radius_max: mm(3.0),
        };
        let req = request_for(&p, ids[0], pt(1.0, 1.0), Layer::Top, pt(2.0, 2.0), vec![Layer::Top]);
        assert_eq!(req.corners, CornerStyle::ArcAny);
    }

    #[test]
    fn arc_joins_its_tracks_in_connectivity() {
        let (mut p, ids) = board(&["SIG"]);
        wire(&mut p, ids[0], Layer::Top, &[(10.0, 20.0), (20.0, 20.0), (20.0, 30.0)]);
        round_tracks(&mut p, &[0], Some(mm(2.0)), false);
        let conn = crate::board::connectivity::analyze(&p);
        let cluster = conn
            .clusters
            .iter()
            .find(|c| c.items.contains(&BoardItem::Arc(0)))
            .expect("the arc is in a cluster");
        assert!(cluster.items.contains(&BoardItem::TrackSeg { track: 0, seg: 0 }));
        assert!(cluster.items.contains(&BoardItem::TrackSeg { track: 1, seg: 0 }));
    }
}
