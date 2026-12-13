//! Gloss and retrace: shortens and smooths existing routes (fewer corners, 45°
//! chamfers) while keeping clearance; retrace re-applies rule widths to existing tracks.
//!
//! Gloss works per track polyline, in f64 nanometres (integer-valued), and only changes geometry
//! that stays clear of other-net copper (pads, vias, tracks, pours, board edge). Track end points
//! never move, layers never change, and a vertex that other same-net copper touches is kept.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};

type P = [f64; 2];

/// Cosine bound for a 90° corner (|cos| below this is a right angle).
const COS_TOL: f64 = 1e-4;
/// Sine bound for "continues straight" at a vertex.
const SIN_TOL: f64 = 1e-5;
/// Longest run of segments one shortcut may replace.
const MAX_SPAN: usize = 6;
/// Rounds of (shortcut, chamfer, merge) per track; each real change shortens the track, so this is a cap only.
const MAX_ROUNDS: usize = 16;
/// Most shortcuts applied to one track in one round.
const MAX_SHORTCUTS: usize = 1000;
/// Shortest leg of a one-bend shortcut (nm); shorter legs are the straight case.
const MIN_LEG: f64 = 2000.0;
/// Half-size of the square that stands for a point when testing whether same-net copper touches it (nm).
const POINT_HALF: f64 = 1000.0;
/// How far the outside-of-board area reaches beyond the board (nm).
const EDGE_MARGIN: f64 = 1_000_000.0;

fn f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_pt(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

fn round(p: P) -> P {
    [p[0].round(), p[1].round()]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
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
    dot(a, a).sqrt()
}

fn unit(a: P) -> P {
    let l = len(a);
    [a[0] / l, a[1] / l]
}

fn rotate(d: P, th: f64) -> P {
    let (c, s) = (th.cos(), th.sin());
    [d[0] * c - d[1] * s, d[0] * s + d[1] * c]
}

/// Whether a vector is horizontal, vertical or at 45° (within rounding to whole nanometres).
fn is_octilinear(r: P) -> bool {
    let (dx, dy) = (r[0].abs(), r[1].abs());
    let tol = 2.0 + 1e-6 * len(r);
    dx <= tol || dy <= tol || (dx - dy).abs() <= tol
}

/// The eight directions of an octilinear grid (unit vectors).
const OCT: [P; 8] = [
    [1.0, 0.0],
    [std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
    [0.0, 1.0],
    [-std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
    [-1.0, 0.0],
    [-std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2],
    [0.0, -1.0],
    [std::f64::consts::FRAC_1_SQRT_2, -std::f64::consts::FRAC_1_SQRT_2],
];

fn in_scope(net: NetId, nets: &[NetId]) -> bool {
    nets.is_empty() || nets.contains(&net)
}

fn shape_bb(s: &Shape) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for poly in s {
        for q in &poly.outer {
            b[0] = b[0].min(q[0].0 as f64);
            b[1] = b[1].min(q[1].0 as f64);
            b[2] = b[2].max(q[0].0 as f64);
            b[3] = b[3].max(q[1].0 as f64);
        }
    }
    b
}

fn boxes_apart(a: [f64; 4], b: [f64; 4], margin: f64) -> bool {
    a[0] - margin > b[2] || b[0] - margin > a[2] || a[1] - margin > b[3] || b[1] - margin > a[3]
}

/// A small square around `p`: overlaps a shape exactly when `p` is on its copper.
fn point_shape(p: P) -> Shape {
    let d = POINT_HALF;
    let ring = [[p[0] - d, p[1] - d], [p[0] + d, p[1] - d], [p[0] + d, p[1] + d], [p[0] - d, p[1] + d]];
    vec![Polygon {
        outer: ring.iter().map(|q| [Nm(q[0].round() as i64), Nm(q[1].round() as i64)]).collect(),
        holes: vec![],
    }]
}

/// Builds the copper shape of one straight piece through `geom2d::item_shape`, on a scratch board.
struct Shaper {
    scratch: Pcb,
}

impl Shaper {
    fn new() -> Shaper {
        let mut scratch = Pcb::default();
        scratch.tracks.push(crate::model::Track {
            locked: false,
            layer: Layer::Top,
            width: Nm(0),
            points: vec![[Nm(0), Nm(0)]; 2],
            net: NetId::NONE,
        });
        Shaper { scratch }
    }

    fn piece(&mut self, a: P, b: P, width: Nm, layer: Layer) -> Shape {
        let t = &mut self.scratch.tracks[0];
        t.layer = layer;
        t.width = width;
        t.points = vec![to_pt(a), to_pt(b)];
        geom2d::item_shape(&self.scratch, BoardItem::TrackSeg { track: 0, seg: 0 }, layer)
    }
}

/// Board-wide data shared by all the tracks of one run.
struct Env {
    shaper: Shaper,
    /// Everything outside the board (a large box minus the outline); `None` without an outline.
    outside: Option<Shape>,
}

impl Env {
    fn new(pcb: &Pcb) -> Env {
        let board = geom2d::board_shape(pcb);
        let outside = if board.is_empty() {
            None
        } else {
            let bb = shape_bb(&board);
            let m = EDGE_MARGIN;
            let (x0, y0, x1, y1) = (bb[0] - m, bb[1] - m, bb[2] + m, bb[3] + m);
            let rect = vec![Polygon {
                outer: vec![to_pt([x0, y0]), to_pt([x1, y0]), to_pt([x1, y1]), to_pt([x0, y1])],
                holes: vec![],
            }];
            let out = geom2d::difference(&rect, &board);
            (!out.is_empty()).then_some(out)
        };
        Env {
            shaper: Shaper::new(),
            outside,
        }
    }

    /// Whether one straight piece of `width` on `cx`'s layer keeps clearance from other-net copper
    /// and from the board edge, and does not touch it.
    fn piece_ok(&mut self, pcb: &Pcb, cx: &Ctx, a: P, b: P, width: Nm) -> bool {
        let shape = self.shaper.piece(a, b, width, cx.layer);
        if shape.is_empty() {
            return false;
        }
        let bb = shape_bb(&shape);
        for o in &cx.obstacles {
            let req = pcb.rules.clearance(&cx.props, &o.props).0 as f64;
            if boxes_apart(bb, o.bb, req) {
                continue;
            }
            let (d, _, _) = geom2d::distance(&shape, &o.shape);
            if d.0 <= 0 || (d.0 as f64) < req {
                return false;
            }
        }
        if let Some(out) = &self.outside {
            if cx.edge_min.0 > 0 {
                let (d, _, _) = geom2d::distance(&shape, out);
                if d < cx.edge_min {
                    return false;
                }
            }
        }
        true
    }
}

/// What a track's geometry must respect: its layer, width and rule properties, the other-net
/// copper on its layer, and the same-net copper it must stay joined to.
struct Ctx {
    layer: Layer,
    width: Nm,
    props: ObjectProps,
    edge_min: Nm,
    obstacles: Vec<Obstacle>,
    /// Same-net copper on the layer (with bounding boxes), except the track itself.
    anchors: Vec<([f64; 4], Shape)>,
}

struct Obstacle {
    shape: Shape,
    bb: [f64; 4],
    props: ObjectProps,
}

impl Ctx {
    fn build(pcb: &Pcb, ti: usize) -> Ctx {
        let t = &pcb.tracks[ti];
        let props = pcb.item_props(BoardItem::TrackSeg { track: ti, seg: 0 });
        let edge_min = pcb.rules.board_outline_clearance(&props);
        let mut obstacles = Vec::new();
        let mut anchors = Vec::new();
        for (item, shape) in geom2d::layer_items(pcb, t.layer) {
            if matches!(item, BoardItem::TrackSeg { track, .. } if track == ti) {
                continue;
            }
            let ip = pcb.item_props(item);
            if ip.net == props.net {
                anchors.push((shape_bb(&shape), shape));
            } else {
                let bb = shape_bb(&shape);
                obstacles.push(Obstacle { shape, bb, props: ip });
            }
        }
        Ctx {
            layer: t.layer,
            width: t.width,
            props,
            edge_min,
            obstacles,
            anchors,
        }
    }

    /// Whether same-net copper touches the point (its vertex must then stay).
    fn anchored(&self, p: P) -> bool {
        let sq = point_shape(p);
        let bb = [p[0] - POINT_HALF, p[1] - POINT_HALF, p[0] + POINT_HALF, p[1] + POINT_HALF];
        self.anchors.iter().any(|(ab, s)| {
            !boxes_apart(bb, *ab, 0.0) && {
                let (d, _, _) = geom2d::distance(&sq, s);
                d.0 == 0
            }
        })
    }
}

/// Drops repeated points and the vertices that lie straight between their neighbours (same
/// direction), unless the vertex is anchored. The copper does not change.
fn merge_path(pts: &[P], anchored: &dyn Fn(P) -> bool) -> Vec<P> {
    let n = pts.len();
    if n < 2 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for k in 1..n - 1 {
        let b = pts[k];
        let a = *out.last().unwrap();
        if a == b {
            continue;
        }
        let c = pts[k + 1];
        let (u, v) = (sub(b, a), sub(c, b));
        let straight = len(u) > 0.0 && len(v) > 0.0 && cross(u, v).abs() <= SIN_TOL * len(u) * len(v) && dot(u, v) > 0.0;
        if straight && !anchored(b) {
            continue;
        }
        out.push(b);
    }
    let last = pts[n - 1];
    if *out.last().unwrap() != last {
        out.push(last);
    }
    out
}

/// Replaces 90° corners by 45° chamfers of length one third of the shorter adjacent segment, when
/// the chamfer is clear and the corner is not anchored.
fn chamfer_path(pts: &[P], clear: &mut dyn FnMut(P, P) -> bool, anchored: &dyn Fn(P) -> bool) -> Vec<P> {
    let n = pts.len();
    if n < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for k in 1..n - 1 {
        let p = pts[k];
        let (u, v) = (sub(p, pts[k - 1]), sub(pts[k + 1], p));
        let (l1, l2) = (len(u), len(v));
        let mut done = false;
        if l1 > 0.0 && l2 > 0.0 && (dot(u, v) / (l1 * l2)).abs() <= COS_TOL && !anchored(p) {
            let c = l1.min(l2) / 3.0;
            let a = round(sub(p, scale(unit(u), c)));
            let b = round(add(p, scale(unit(v), c)));
            if clear(a, b) {
                out.push(a);
                out.push(b);
                done = true;
            }
        }
        if !done {
            out.push(p);
        }
    }
    out.push(pts[n - 1]);
    out
}

/// The best replacement of the sub-path `pts[i..=j]` by a straight or one-bend (45°) octilinear
/// connection that is shorter and clear. Returns the new interior points.
fn best_shortcut(pts: &[P], i: usize, j: usize, clear: &mut dyn FnMut(P, P) -> bool, anchored: &dyn Fn(P) -> bool) -> Option<Vec<P>> {
    if (i + 1..j).any(|k| anchored(pts[k])) {
        return None;
    }
    let (a, b) = (pts[i], pts[j]);
    let sub_len: f64 = (i..j).map(|k| len(sub(pts[k + 1], pts[k]))).sum();
    let r = sub(b, a);
    let mut cands: Vec<(f64, Vec<P>)> = Vec::new();
    if is_octilinear(r) {
        cands.push((len(r), vec![]));
    }
    for d1 in OCT {
        for turn in [std::f64::consts::FRAC_PI_4, -std::f64::consts::FRAC_PI_4] {
            let d2 = rotate(d1, turn);
            let det = cross(d1, d2);
            // a + t*d1 + s*d2 = b, by Cramer's rule.
            let t = cross(r, d2) / det;
            let s = cross(d1, r) / det;
            if t >= MIN_LEG && s >= MIN_LEG {
                cands.push((t + s, vec![round(add(a, scale(d1, t)))]));
            }
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0));
    for (l, mid) in cands {
        if l >= sub_len - 1.0 {
            break;
        }
        let mut prev = a;
        let mut ok = true;
        for &m in mid.iter().chain(std::iter::once(&b)) {
            if !clear(prev, m) {
                ok = false;
                break;
            }
            prev = m;
        }
        if ok {
            return Some(mid);
        }
    }
    None
}

/// Applies shortcuts until none is possible; a shortcut replaces at most `MAX_SPAN` segments.
fn shortcut_path(pts: &[P], clear: &mut dyn FnMut(P, P) -> bool, anchored: &dyn Fn(P) -> bool) -> Vec<P> {
    let mut pts = pts.to_vec();
    for _ in 0..MAX_SHORTCUTS {
        let n = pts.len();
        let mut found = None;
        'search: for i in 0..n {
            for j in (i + 2)..n.min(i + MAX_SPAN + 1) {
                if let Some(mid) = best_shortcut(&pts, i, j, clear, anchored) {
                    found = Some((i, j, mid));
                    break 'search;
                }
            }
        }
        let Some((i, j, mid)) = found else { break };
        let mut next = pts[..=i].to_vec();
        next.extend(mid);
        next.extend_from_slice(&pts[j..]);
        pts = next;
    }
    pts
}

/// Glosses one track. Returns its new points, or `None` when nothing changes.
fn gloss_track(pcb: &Pcb, ti: usize, env: &mut Env) -> Option<Vec<Pt>> {
    let cx = Ctx::build(pcb, ti);
    let width = cx.width;
    let orig: Vec<P> = pcb.tracks[ti].points.iter().map(|p| f(*p)).collect();
    let anch = |p: P| cx.anchored(p);
    let mut pts = orig.clone();
    for _ in 0..MAX_ROUNDS {
        let before = pts.clone();
        pts = merge_path(&pts, &anch);
        {
            let mut clear = |a: P, b: P| env.piece_ok(pcb, &cx, a, b, width);
            pts = shortcut_path(&pts, &mut clear, &anch);
            pts = chamfer_path(&pts, &mut clear, &anch);
        }
        pts = merge_path(&pts, &anch);
        if pts == before {
            break;
        }
    }
    if pts == orig {
        return None;
    }
    Some(pts.iter().map(|p| to_pt(*p)).collect())
}

/// Glosses the tracks of `nets` (empty = all). Returns the number of tracks changed.
pub fn gloss(pcb: &mut Pcb, nets: &[NetId]) -> usize {
    let mut env = Env::new(pcb);
    let mut changed = 0;
    for ti in 0..pcb.tracks.len() {
        if !in_scope(pcb.tracks[ti].net, nets) || pcb.tracks[ti].points.len() < 2 {
            continue;
        }
        if let Some(points) = gloss_track(pcb, ti, &mut env) {
            pcb.tracks[ti].points = points;
            changed += 1;
        }
    }
    changed
}

/// Sets every track of `nets` (empty = all) to its Width rule's preferred width where clearance allows.
pub fn retrace(pcb: &mut Pcb, nets: &[NetId]) -> usize {
    let mut env = Env::new(pcb);
    let mut changed = 0;
    for ti in 0..pcb.tracks.len() {
        let t = &pcb.tracks[ti];
        if !in_scope(t.net, nets) || t.points.len() < 2 {
            continue;
        }
        let preferred = pcb.rules.width(&pcb.item_props(BoardItem::TrackSeg { track: ti, seg: 0 })).1;
        if preferred == t.width || preferred <= Nm::ZERO {
            continue;
        }
        let pts: Vec<P> = t.points.iter().map(|p| f(*p)).collect();
        let cx = Ctx::build(pcb, ti);
        let ok = pts.windows(2).all(|w| env.piece_ok(pcb, &cx, w[0], w[1], preferred));
        if ok {
            pcb.tracks[ti].width = preferred;
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::{Track, Via};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(pcb: &mut Pcb, width: f64, pts: &[(f64, f64)], net: NetId) {
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(width),
            points: pts.iter().map(|(x, y)| mm(*x, *y)).collect(),
            net,
        });
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, dia: f64, net: NetId) {
        pcb.vias.push(Via {
            pos: mm(x, y),
            dia: Nm::from_mm(dia),
            hole: Nm::from_mm(dia / 2.0),
            net,
            ..Default::default()
        });
    }

    fn mm_pts(pcb: &Pcb, ti: usize) -> Vec<(f64, f64)> {
        pcb.tracks[ti].points.iter().map(|p| (p[0].mm64(), p[1].mm64())).collect()
    }

    /// Board with a 20 mm square outline, nets A and B.
    fn board() -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        pcb.board_w = Nm::from_mm(20.0);
        pcb.board_h = Nm::from_mm(20.0);
        let a = pcb.add_net("A", "Default");
        let b = pcb.add_net("B", "Default");
        (pcb, a, b)
    }

    fn staircase() -> Vec<(f64, f64)> {
        vec![(5.0, 5.0), (6.0, 5.0), (6.0, 6.0), (7.0, 6.0), (7.0, 7.0), (8.0, 7.0), (8.0, 8.0)]
    }

    /// Smallest copper gap (mm) between track `ti` and every via on the top layer.
    fn min_gap_to_vias(pcb: &Pcb, ti: usize) -> f64 {
        let mut best = f64::MAX;
        for seg in 0..pcb.tracks[ti].points.len() - 1 {
            let s = geom2d::item_shape(pcb, BoardItem::TrackSeg { track: ti, seg }, Layer::Top);
            for vi in 0..pcb.vias.len() {
                let v = geom2d::item_shape(pcb, BoardItem::Via(vi), Layer::Top);
                best = best.min(geom2d::distance(&s, &v).0 .0 as f64);
            }
        }
        best / 1e6
    }

    #[test]
    fn staircase_becomes_one_45_degree_segment_when_clear() {
        let (mut pcb, a, _) = board();
        track(&mut pcb, 0.25, &staircase(), a);
        assert_eq!(gloss(&mut pcb, &[]), 1);
        assert_eq!(mm_pts(&pcb, 0), vec![(5.0, 5.0), (8.0, 8.0)]);
    }

    #[test]
    fn obstacle_keeps_the_staircase_clear_of_it() {
        let (mut pcb, a, b) = board();
        track(&mut pcb, 0.25, &staircase(), a);
        // Sits on the straight diagonal, 0.5 mm from the staircase's legs: the diagonal is blocked.
        via(&mut pcb, 6.5, 6.5, 0.2, b);
        assert!(min_gap_to_vias(&pcb, 0) >= 0.2, "the input must be clear");
        gloss(&mut pcb, &[]);
        let pts = mm_pts(&pcb, 0);
        assert!(pts.len() > 2, "the diagonal through the via must not be used: {pts:?}");
        assert!(min_gap_to_vias(&pcb, 0) >= 0.2 - 1e-6, "gap {}", min_gap_to_vias(&pcb, 0));
    }

    #[test]
    fn track_ends_never_move() {
        let (mut pcb, a, b) = board();
        track(&mut pcb, 0.25, &staircase(), a);
        via(&mut pcb, 6.5, 6.5, 0.2, b);
        let (first, last) = (pcb.tracks[0].points[0], *pcb.tracks[0].points.last().unwrap());
        gloss(&mut pcb, &[]);
        assert_eq!(pcb.tracks[0].points[0], first);
        assert_eq!(*pcb.tracks[0].points.last().unwrap(), last);
    }

    #[test]
    fn chamfer_replaces_a_right_angle_by_a_45_degree_segment() {
        let pts: Vec<P> = vec![[0.0, 0.0], [3e6, 0.0], [3e6, 3e6]];
        let out = chamfer_path(&pts, &mut |_: P, _: P| true, &|_: P| false);
        assert_eq!(out, vec![[0.0, 0.0], [2e6, 0.0], [3e6, 1e6], [3e6, 3e6]]);
        // The new segment is at 45°.
        let d = sub(out[2], out[1]);
        assert!((d[0] - d[1]).abs() < 1e-6 && (d[0] - 1e6).abs() < 1e-6);
        // Not clear: the corner stays.
        let kept = chamfer_path(&pts, &mut |_: P, _: P| false, &|_: P| false);
        assert_eq!(kept, pts);
        // Anchored corner: it stays too.
        let anchored = chamfer_path(&pts, &mut |_: P, _: P| true, &|p: P| p == [3e6, 0.0]);
        assert_eq!(anchored, pts);
    }

    #[test]
    fn gloss_keeps_a_corner_anchored_by_its_own_net() {
        // The corner is joined to a via of the same net: it may be neither shortcut nor chamfered.
        let (mut pcb, a, _) = board();
        track(&mut pcb, 0.25, &[(5.0, 5.0), (8.0, 5.0), (8.0, 8.0)], a);
        via(&mut pcb, 8.0, 5.0, 0.6, a);
        assert_eq!(gloss(&mut pcb, &[]), 0);
        assert_eq!(mm_pts(&pcb, 0), vec![(5.0, 5.0), (8.0, 5.0), (8.0, 8.0)]);
    }

    #[test]
    fn retrace_widens_to_preferred_unless_clearance_breaks() {
        let (mut pcb, a, b) = board();
        track(&mut pcb, 0.2, &[(2.0, 10.0), (18.0, 10.0)], a);
        // Other net 0.42 mm away (centre to centre): at 0.25 mm the gap would be 0.195 mm.
        track(&mut pcb, 0.2, &[(0.0, 10.42), (20.0, 10.42)], b);
        assert_eq!(retrace(&mut pcb, &[a]), 0);
        assert_eq!(pcb.tracks[0].width, Nm::from_mm(0.2));
        // Moved away: the preferred 0.25 mm fits.
        pcb.tracks[1].points = vec![mm(0.0, 10.6), mm(20.0, 10.6)];
        assert_eq!(retrace(&mut pcb, &[a]), 1);
        assert_eq!(pcb.tracks[0].width, Nm::from_mm(0.25));
    }

    #[test]
    fn drc_clearance_stays_clean_after_gloss() {
        let (mut pcb, a, b) = board();
        track(&mut pcb, 0.25, &staircase(), a);
        via(&mut pcb, 6.5, 9.5, 0.4, b);
        track(&mut pcb, 0.25, &[(10.0, 5.0), (10.0, 14.0)], b);
        let opts = DrcOptions {
            only: vec!["Clearance".into()],
            max: 0,
        };
        assert!(drc::run(&pcb, &opts).is_empty());
        assert!(gloss(&mut pcb, &[a]) >= 1);
        let after = drc::run(&pcb, &opts);
        assert!(after.is_empty(), "after gloss: {after:?}");
    }
}
