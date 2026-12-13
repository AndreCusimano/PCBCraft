//! Push-and-shove, complete. A new route (tracks and vias) is inserted and every
//! movable copper object of another net that it collides with is pushed out of the way:
//!
//! - a via moves along the push direction, and the track ends tied to it move with it;
//! - a track segment is moved sideways by the missing clearance, and its free ends get 45-degree
//!   joints (anchored ends, i.e. ones tied to a pad, via or other track, stay put). Several
//!   candidate detours are tried (both sides, both joint choices) and the one that clears the
//!   pusher and the fixed copper is kept;
//! - a crossed track is pushed like any other segment: the crossing is resolved on whichever side
//!   needs less room, which moves the whole track past the pusher's end;
//! - an arc is offset radially when its ends are free and the push is radial, otherwise it becomes
//!   a polyline (5 degree steps) that is pushed as a track in the next round.
//!
//! Pushes run in rounds: each round lists the clearance conflicts of the active objects (the new
//! copper and everything already moved), so a chain of pushes is followed link by link. A pushed
//! segment that would collide with fixed copper (pads, fills, regions, pours) or with the board
//! edge is walked around instead (`route::walk`, the same router as the Walkaround mode). When
//! that fails too, the whole shove fails and the board is restored (transactional).
//!
//! Model: copper objects are the geom2d shapes per layer (capsules for tracks, circles for vias,
//! sectors for arcs), so the clearance test is the one the DRC uses. Clean-room, written from the
//! general public idea of push-and-shove routing.

use super::shove_geom::{anchored, anchored_point, conflicts, mm2, outside_board, reference, unit_or_none, v_add, v_dot, v_len, v_scale, v_sub, Conflict, V};
use super::{walk, CornerStyle, RouteRequest, RouterMode};
use crate::board::geom2d::{self, Shape};
use crate::drc::ctx;
use crate::model::rules::ObjectProps;
use crate::model::{BoardArc, BoardItem, Layer, NetId, Pcb, Track, Via};
use crate::units::{Nm, Pt};
use std::collections::BTreeSet;
use std::f64::consts::PI;
use std::ops::Range;

/// Most rounds of pushing before the shove gives up.
pub const MAX_ROUNDS: usize = 60;
/// Most distinct objects that one shove may move.
pub const MAX_MOVED: usize = 200;
/// Extra gap added to every push so rounding does not leave objects just touching (10 µm).
const MARGIN_MM: f64 = 0.01;
/// Arc to polyline step, degrees.
const ARC_STEP_DEG: f64 = 5.0;

/// What a shove changed. Indices refer to the board after the shove.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShoveOutcome {
    /// The new tracks and vias that were inserted.
    pub added_tracks: Vec<usize>,
    pub added_vias: Vec<usize>,
    /// Existing objects that were moved (a converted arc's polyline counts as a moved track).
    pub moved_tracks: Vec<usize>,
    pub moved_vias: Vec<usize>,
    /// Arcs whose radius was changed in place.
    pub moved_arcs: Vec<usize>,
    /// Arcs replaced by polylines (removed from the board).
    pub converted_arcs: usize,
}

/// The movable object behind a board item. Pads and other fixed copper map to None.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Obj {
    Track(usize),
    Via(usize),
    Arc(usize),
}

fn movable(item: BoardItem) -> Option<Obj> {
    match item {
        BoardItem::TrackSeg { track, .. } => Some(Obj::Track(track)),
        BoardItem::Via(i) => Some(Obj::Via(i)),
        BoardItem::Arc(i) => Some(Obj::Arc(i)),
        _ => None,
    }
}

/// Whether a placed track or via is locked (format 36): the shove treats it as fixed copper.
fn locked_obj(pcb: &Pcb, o: Obj) -> bool {
    match o {
        Obj::Track(t) => pcb.tracks.get(t).is_some_and(|t| t.locked),
        Obj::Via(v) => pcb.vias.get(v).is_some_and(|v| v.locked),
        Obj::Arc(_) => false,
    }
}

/// The objects taking part in a shove: the new ones and the ones moved so far.
struct Active {
    new_t: BTreeSet<usize>,
    new_v: BTreeSet<usize>,
    moved_t: BTreeSet<usize>,
    moved_v: BTreeSet<usize>,
    moved_a: BTreeSet<usize>,
}

impl Active {
    fn new(t: Range<usize>, v: Range<usize>) -> Self {
        Active {
            new_t: t.collect(),
            new_v: v.collect(),
            moved_t: BTreeSet::new(),
            moved_v: BTreeSet::new(),
            moved_a: BTreeSet::new(),
        }
    }

    fn is_new(&self, o: Obj) -> bool {
        match o {
            Obj::Track(t) => self.new_t.contains(&t),
            Obj::Via(v) => self.new_v.contains(&v),
            Obj::Arc(_) => false,
        }
    }

    fn has(&self, item: BoardItem) -> bool {
        match movable(item) {
            Some(Obj::Track(t)) => self.new_t.contains(&t) || self.moved_t.contains(&t),
            Some(Obj::Via(v)) => self.new_v.contains(&v) || self.moved_v.contains(&v),
            Some(Obj::Arc(a)) => self.moved_a.contains(&a),
            None => false,
        }
    }

    fn count(&self) -> usize {
        self.moved_t.len() + self.moved_v.len() + self.moved_a.len()
    }

    /// Every item of the active objects (all segments of an active track).
    fn items(&self, pcb: &Pcb) -> Vec<BoardItem> {
        let mut out = vec![];
        for &t in self.new_t.iter().chain(self.moved_t.iter()) {
            if let Some(tr) = pcb.tracks.get(t) {
                out.extend((0..tr.points.len().saturating_sub(1)).map(|seg| BoardItem::TrackSeg { track: t, seg }));
            }
        }
        out.extend(self.new_v.iter().chain(self.moved_v.iter()).map(|&v| BoardItem::Via(v)));
        out.extend(self.moved_a.iter().map(|&a| BoardItem::Arc(a)));
        out
    }

    /// Keeps the arc indices right after arc `i` has been removed from the board.
    fn arc_removed(&mut self, i: usize) {
        self.moved_a = self.moved_a.iter().filter(|&&j| j != i).map(|&j| if j > i { j - 1 } else { j }).collect();
    }
}

/// Inserts `tracks`/`vias` into `pcb`, pushing other nets' copper out of the way. On failure the
/// board is left unchanged and the reason returned. Undo is the caller's (one snapshot per edit).
pub fn shove_items(pcb: &mut Pcb, tracks: &[Track], vias: &[Via]) -> Result<ShoveOutcome, String> {
    let before = pcb.clone();
    let mut first: Option<String> = None;
    // Two attempts: the second one prefers the other side on ties (a different ordering of pushes).
    for flip in [false, true] {
        match run(pcb, tracks, vias, flip) {
            Ok(o) => return Ok(o),
            Err(e) => {
                first.get_or_insert(e);
                *pcb = before.clone();
            }
        }
    }
    *pcb = before;
    Err(first.unwrap_or_default())
}

/// Routes `req` in `mode` and inserts it.
/// - Walkaround and Hug: the walk-around path (`route::walk`), added as it is. Hug is the same
///   search for now; no tighter hugging yet.
/// - Ignore: the straight/45-degree line of the request, added without a clearance check.
/// - Push: the same line, shoved in with `shove_items`.
pub fn shove_route(pcb: &mut Pcb, req: &RouteRequest, mode: RouterMode) -> Result<ShoveOutcome, String> {
    if req.width <= Nm::ZERO {
        return Err("The width must be positive".into());
    }
    if req.end_layers.is_empty() {
        return Err("The route has no end layer".into());
    }
    if !pcb.stackup.copper_layers().contains(&req.start_layer) {
        return Err(format!("This board has no {}", req.start_layer.name()));
    }
    match mode {
        RouterMode::Walkaround | RouterMode::Hug => {
            let r = walk::find_path(pcb, req).ok_or("No walk-around path was found")?;
            Ok(add_plain(pcb, &r.tracks, &r.vias))
        }
        RouterMode::Ignore => {
            let (tracks, vias) = route_objects(req)?;
            Ok(add_plain(pcb, &tracks, &vias))
        }
        RouterMode::Push => {
            let (tracks, vias) = route_objects(req)?;
            shove_items(pcb, &tracks, &vias)
        }
    }
}

/// Appends tracks and vias without any check.
fn add_plain(pcb: &mut Pcb, tracks: &[Track], vias: &[Via]) -> ShoveOutcome {
    let (t0, v0) = (pcb.tracks.len(), pcb.vias.len());
    pcb.tracks.extend_from_slice(tracks);
    pcb.vias.extend_from_slice(vias);
    ShoveOutcome {
        added_tracks: (t0..pcb.tracks.len()).collect(),
        added_vias: (v0..pcb.vias.len()).collect(),
        ..Default::default()
    }
}

/// The copper of the request's straight or 45-degree line on the start layer, plus a via at the
/// end when the end is not on that layer.
fn route_objects(req: &RouteRequest) -> Result<(Vec<Track>, Vec<Via>), String> {
    let pts = corner_points(req);
    let mut tracks = vec![];
    if pts.len() >= 2 {
        tracks.push(Track {
            locked: false,
            layer: req.start_layer,
            width: req.width,
            points: pts,
            net: req.net,
        });
    }
    let mut vias = vec![];
    if !req.end_layers.contains(&req.start_layer) {
        if !req.allow_vias {
            return Err("The end is not reachable on the start layer and vias are not allowed".into());
        }
        vias.push(Via {
            pos: req.end,
            dia: req.via_dia,
            hole: req.via_hole,
            net: req.net,
            from: req.start_layer,
            to: req.end_layers[0],
            ..Default::default()
        });
    }
    if tracks.is_empty() && vias.is_empty() {
        return Err("The route has no length".into());
    }
    Ok((tracks, vias))
}

/// Corner points from start to end: a 45-degree leg first (Diagonal45 and Arc45), an L with the
/// horizontal leg first (Orthogonal90), or the straight line (Any and ArcAny).
fn corner_points(req: &RouteRequest) -> Vec<Pt> {
    let (s, e) = (req.start, req.end);
    let mid: Vec<Pt> = match req.corners {
        CornerStyle::Diagonal45 | CornerStyle::Arc45 => {
            let dx = e[0].0 - s[0].0;
            let dy = e[1].0 - s[1].0;
            let k = dx.abs().min(dy.abs());
            vec![[Nm(s[0].0 + k * dx.signum()), Nm(s[1].0 + k * dy.signum())]]
        }
        CornerStyle::Orthogonal90 => vec![[e[0], s[1]]],
        CornerStyle::Any | CornerStyle::ArcAny => vec![],
    };
    let mut pts = vec![s];
    pts.extend(mid);
    pts.push(e);
    pts.dedup();
    pts
}

/// One round-trip of the engine on a copy of the board (the caller restores on error).
fn run(pcb: &mut Pcb, tracks: &[Track], vias: &[Via], flip: bool) -> Result<ShoveOutcome, String> {
    let (t0, v0) = (pcb.tracks.len(), pcb.vias.len());
    pcb.tracks.extend_from_slice(tracks);
    pcb.vias.extend_from_slice(vias);
    let mut act = Active::new(t0..pcb.tracks.len(), v0..pcb.vias.len());
    let mut converted = 0usize;
    let mut settled = false;
    for _ in 0..MAX_ROUNDS {
        let found = conflicts(pcb, &|it| act.has(it));
        if found.is_empty() {
            settled = true;
            break;
        }
        let mut done = BTreeSet::new();
        let mut pending = vec![];
        for c in &found {
            resolve(pcb, &mut act, c, &mut done, &mut pending, flip)?;
            if act.count() > MAX_MOVED {
                return Err(format!("The push would move more than {MAX_MOVED} objects"));
            }
        }
        converted += convert_arcs(pcb, &mut act, pending);
    }
    if !settled {
        return Err(format!("The copper could not be pushed clear within {MAX_ROUNDS} rounds"));
    }
    finish(pcb, &mut act, t0..t0 + tracks.len(), v0..v0 + vias.len(), converted)
}

/// Pushes the movable side of one conflict away from the other side.
fn resolve(pcb: &mut Pcb, act: &mut Active, c: &Conflict, done: &mut BTreeSet<Obj>, pending: &mut Vec<usize>, flip: bool) -> Result<(), String> {
    // A locked track or via is fixed copper: the shove walks around it or fails, it never pushes it.
    let pushable = |item: BoardItem| movable(item).filter(|o| !act.is_new(*o) && !locked_obj(pcb, *o));
    let (pusher, pushed, pusher_near, pushed_near) = if pushable(c.b).is_some() {
        (c.a, c.b, c.pa, c.pb)
    } else if pushable(c.a).is_some() {
        (c.b, c.a, c.pb, c.pa)
    } else {
        let (ma, mb) = (movable(c.a), movable(c.b));
        if ma.is_some() && mb.is_some() {
            return Err(format!(
                "The new copper collides with itself: {} and {}",
                describe(pcb, c.a),
                describe(pcb, c.b)
            ));
        }
        let (fixed, new) = if mb.is_none() { (c.b, c.a) } else { (c.a, c.b) };
        return Err(format!(
            "{} is in the way: {} would violate clearance {:.3} < {:.3} mm, and {} cannot move",
            describe(pcb, fixed),
            describe(pcb, new),
            c.actual.mm64(),
            c.required.mm64(),
            describe(pcb, fixed)
        ));
    };
    let pushed_obj = movable(pushed).expect("pushable side is movable");
    if !done.insert(pushed_obj) {
        return Ok(());
    }
    let layer = c.layer;
    let pusher_shape = geom2d::item_shape(pcb, pusher, layer);
    let pushed_shape = geom2d::item_shape(pcb, pushed, layer);
    if pusher_shape.is_empty() || pushed_shape.is_empty() {
        return Ok(());
    }
    let base = push_dir(pcb, pusher, pushed, pusher_near, pushed_near);
    let req = c.required;
    match (pushed_obj, pushed) {
        (Obj::Via(i), _) => push_via(pcb, act, i, &pusher_shape, &pushed_shape, req, base, flip),
        (Obj::Track(t), BoardItem::TrackSeg { seg, .. }) => push_track(pcb, act, t, seg, pusher, &pusher_shape, &pushed_shape, layer, req, flip),
        (Obj::Arc(i), _) => push_arc(pcb, act, i, pending, &pusher_shape, &pushed_shape, req, base, pushed_near),
        _ => Err("internal: a movable object without its item".into()),
    }
}

/// Unit direction from the pusher to the pushed object (the centres when they touch or overlap).
fn push_dir(pcb: &Pcb, pusher: BoardItem, pushed: BoardItem, pusher_near: V, pushed_near: V) -> V {
    if let Some(d) = unit_or_none(v_sub(pushed_near, pusher_near)) {
        return d;
    }
    if let Some(d) = unit_or_none(v_sub(reference(pcb, pushed), reference(pcb, pusher))) {
        return d;
    }
    [1.0, 0.0]
}

/// The two push directions in order of preference.
fn signs(flip: bool) -> [f64; 2] {
    if flip {
        [-1.0, 1.0]
    } else {
        [1.0, -1.0]
    }
}

/// Range of the projections of a shape's outline points on `n`.
fn proj_range(shape: &Shape, n: V) -> Option<(f64, f64)> {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    for poly in shape {
        for q in &poly.outer {
            let d = v_dot(mm2(*q), n);
            lo = lo.min(d);
            hi = hi.max(d);
        }
    }
    (lo <= hi).then_some((lo, hi))
}

/// How far `pushed` must move along `n` (away from `pusher`) to clear it by `req`.
fn clear_h(pusher: &Shape, pushed: &Shape, n: V, req: Nm) -> Option<f64> {
    let (_, hi) = proj_range(pusher, n)?;
    let (lo, _) = proj_range(pushed, n)?;
    Some(hi - lo + req.mm64() + MARGIN_MM)
}

/// Pushes a via along the cheapest direction and drags the track ends tied to it.
#[allow(clippy::too_many_arguments)]
fn push_via(pcb: &mut Pcb, act: &mut Active, i: usize, pusher: &Shape, pushed: &Shape, req: Nm, base: V, flip: bool) -> Result<(), String> {
    let pos = pcb.vias[i].pos;
    let what = describe(pcb, BoardItem::Via(i));
    if arc_at(pcb, mm2(pos)) {
        return Err(format!("{what} cannot move: an arc is attached to it"));
    }
    let mut best: Option<(f64, V)> = None;
    for s in signs(flip) {
        let n = v_scale(base, s);
        if let Some(h) = clear_h(pusher, pushed, n, req) {
            if best.is_none_or(|(bh, _)| h < bh) {
                best = Some((h, n));
            }
        }
    }
    let Some((h, n)) = best else {
        return Err(format!("{what} cannot be pushed aside"));
    };
    let np = to_pt(v_add(mm2(pos), v_scale(n, h.max(MARGIN_MM))));
    pcb.vias[i].pos = np;
    // The track ends tied to the via follow it.
    for t in 0..pcb.tracks.len() {
        let mut touched = false;
        for p in pcb.tracks[t].points.iter_mut() {
            if *p == pos {
                *p = np;
                touched = true;
            }
        }
        if touched && !act.new_t.contains(&t) {
            act.moved_t.insert(t);
        }
    }
    act.moved_v.insert(i);
    Ok(())
}

/// Whether an arc ends at `v` (mm).
fn arc_at(pcb: &Pcb, v: V) -> bool {
    pcb.arcs.iter().any(|a| {
        let c = mm2(a.center);
        let r = a.radius.mm64();
        [a.start_deg, a.end_deg].iter().any(|&d| {
            let th = (d as f64).to_radians();
            v_len(v_sub(v, [c[0] + r * th.cos(), c[1] + r * th.sin()])) < 1e-3
        })
    })
}

/// A scored detour: (fixed collisions, pusher collisions, displacement, points, first fixed hit).
type Candidate = (usize, usize, f64, Vec<Pt>, Option<BoardItem>);

/// Pushes segment `seg` of track `t`: the candidate detours are scored by the collisions they leave
/// with the pusher and with fixed copper; a detour with fixed collisions (or with pusher collisions)
/// is replaced by a walk-around of the original segment when the walk finds one.
#[allow(clippy::too_many_arguments)]
fn push_track(
    pcb: &mut Pcb,
    act: &mut Active,
    t: usize,
    seg: usize,
    pusher: BoardItem,
    pusher_shape: &Shape,
    pushed_shape: &Shape,
    layer: Layer,
    req: Nm,
    flip: bool,
) -> Result<(), String> {
    let pts = pcb.tracks[t].points.clone();
    let what = describe(pcb, BoardItem::TrackSeg { track: t, seg });
    if seg + 1 >= pts.len() {
        return Err(format!("{what} cannot be pushed aside: no such segment"));
    }
    let p = mm2(pts[seg]);
    let q = mm2(pts[seg + 1]);
    let e = v_sub(q, p);
    let l = v_len(e);
    if l < 1e-9 {
        return Err(format!("{what} cannot be pushed aside: it has no length"));
    }
    let u = v_scale(e, 1.0 / l);
    let nrm = [-u[1], u[0]];
    let anch = (anchored(pcb, t, seg), anchored(pcb, t, seg + 1));
    let net = pcb.tracks[t].net;
    let obst = fixed_obstacles(pcb, layer, net, pusher);
    // Best candidate: (fixed collisions, pusher collisions, displacement, points).
    let mut best: Option<Candidate> = None;
    for s in signs(flip) {
        let n = v_scale(nrm, s);
        let Some(h) = clear_h(pusher_shape, pushed_shape, n, req) else { continue };
        let h = h.max(MARGIN_MM);
        for (vs, ve) in [(Jog::Out, Jog::Out), (Jog::In, Jog::In), (Jog::Out, Jog::In), (Jog::In, Jog::Out)] {
            let Some(cand) = detour(pcb, &pts, seg, n, h, vs, ve, anch) else { continue };
            let (bf, bp, first) = count_bad(pcb, t, &cand, layer, net, pusher, pusher_shape, req, &obst);
            let better = match &best {
                None => true,
                Some(b) => (bf, bp) < (b.0, b.1) || ((bf, bp) == (b.0, b.1) && h < b.2),
            };
            if better {
                best = Some((bf, bp, h, cand, first));
            }
        }
    }
    let chosen: Vec<Pt> = match best {
        Some((0, 0, _, cand, _)) => cand,
        Some((bf, bp, _, cand, first)) => match walk_segment(pcb, t, seg) {
            Some(w) => w,
            None if bf > 0 => {
                let blocker = first.map(|b| describe(pcb, b)).unwrap_or_else(|| "fixed copper".into());
                return Err(format!(
                    "{what} cannot be pushed aside: its detour would hit {blocker}, and no walk-around fits"
                ));
            }
            None => {
                let _ = bp;
                cand
            }
        },
        None => walk_segment(pcb, t, seg).ok_or_else(|| format!("{what} cannot be pushed aside: no room for its 45-degree joints"))?,
    };
    pcb.tracks[t].points = chosen;
    if !act.new_t.contains(&t) {
        act.moved_t.insert(t);
    }
    Ok(())
}

/// A joint kind at a segment end: `Out` leads away from the segment span, `In` back into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Jog {
    Out,
    In,
}

/// The detour of segment `seg` shifted by `h` along `n`: the shifted segment with its ends joined to
/// the track. Anchored ends keep their point and get a 45-degree joint; free ends with a neighbour
/// meet the shifted line on a 45-degree line from the neighbour; free track ends just move.
#[allow(clippy::too_many_arguments)]
fn detour(pcb: &Pcb, pts: &[Pt], seg: usize, n: V, h: f64, start: Jog, end: Jog, anch: (bool, bool)) -> Option<Vec<Pt>> {
    let _ = pcb;
    let p = mm2(pts[seg]);
    let q = mm2(pts[seg + 1]);
    let e = v_sub(q, p);
    let l = v_len(e);
    if l < 1e-9 {
        return None;
    }
    let u = v_scale(e, 1.0 / l);
    // The shifted line: n . x = c.
    let c = v_dot(n, p) + h;
    let (head, s_pt): (Vec<V>, V) = if anch.0 {
        let sign = if start == Jog::Out { -1.0 } else { 1.0 };
        let k = unit_or_none(v_add(n, v_scale(u, sign)))?;
        let kn = v_dot(n, k);
        if kn < 1e-9 {
            return None;
        }
        let kp = v_add(p, v_scale(k, h / kn));
        (vec![p, kp], kp)
    } else if seg > 0 {
        let j = joint_from(mm2(pts[seg - 1]), n, c, |j| v_dot(v_sub(j, p), u) <= 1e-9)?;
        (vec![j], j)
    } else {
        let s = v_add(p, v_scale(n, h));
        (vec![s], s)
    };
    let (tail, e_pt): (Vec<V>, V) = if anch.1 {
        let sign = if end == Jog::Out { 1.0 } else { -1.0 };
        let k = unit_or_none(v_add(n, v_scale(u, sign)))?;
        let kn = v_dot(n, k);
        if kn < 1e-9 {
            return None;
        }
        let kq = v_add(q, v_scale(k, h / kn));
        (vec![kq, q], kq)
    } else if seg + 2 < pts.len() {
        let j = joint_from(mm2(pts[seg + 2]), n, c, |j| v_dot(v_sub(j, q), u) >= -1e-9)?;
        (vec![j], j)
    } else {
        let s = v_add(q, v_scale(n, h));
        (vec![s], s)
    };
    if v_dot(v_sub(e_pt, s_pt), u) <= 1e-9 {
        return None;
    }
    let mut out: Vec<Pt> = pts[..seg].to_vec();
    out.extend(head.into_iter().map(to_pt));
    out.extend(tail.into_iter().map(to_pt));
    out.extend_from_slice(&pts[seg + 2..]);
    Some(out)
}

/// The point on the shifted line (`n . x = c`) reached from `nb` on the shortest of the eight
/// 45-degree directions, that also satisfies `ok`.
fn joint_from(nb: V, n: V, c: f64, ok: impl Fn(V) -> bool) -> Option<V> {
    let mut best: Option<(f64, V)> = None;
    for k in 0..8 {
        let a = k as f64 * PI / 4.0;
        let d = [a.cos(), a.sin()];
        let nd = v_dot(n, d);
        if nd < 1e-9 {
            continue;
        }
        let s = (c - v_dot(n, nb)) / nd;
        if s <= 1e-9 {
            continue;
        }
        let j = v_add(nb, v_scale(d, s));
        if !ok(j) {
            continue;
        }
        if best.is_none_or(|(bs, _)| s < bs) {
            best = Some((s, j));
        }
    }
    best.map(|b| b.1)
}

/// A fixed copper object of another net on the layer, with what the scoring needs.
struct Obst {
    item: BoardItem,
    props: ObjectProps,
    shape: Shape,
    bbox: ([f64; 2], [f64; 2]),
}

fn shape_bbox(shape: &Shape) -> Option<([f64; 2], [f64; 2])> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for poly in shape {
        for q in &poly.outer {
            let p = mm2(*q);
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
    }
    (lo[0] <= hi[0]).then_some((lo, hi))
}

fn boxes_meet(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2]), grow: f64) -> bool {
    (0..2).all(|k| a.0[k] <= b.1[k] + grow && b.0[k] <= a.1[k] + grow)
}

/// Fixed copper (pads, fills, regions, pours) of nets other than `net`, except `pusher`.
fn fixed_obstacles(pcb: &Pcb, layer: Layer, net: NetId, pusher: BoardItem) -> Vec<Obst> {
    geom2d::layer_items(pcb, layer)
        .into_iter()
        .filter(|(item, _)| *item != pusher && matches!(item, BoardItem::Pad { .. } | BoardItem::Fill(_) | BoardItem::Region(_) | BoardItem::Pour(_)))
        .filter(|(item, _)| ctx::net_of(pcb, *item) != net)
        .filter_map(|(item, shape)| {
            let bbox = shape_bbox(&shape)?;
            Some(Obst {
                item,
                props: pcb.item_props(item),
                shape,
                bbox,
            })
        })
        .collect()
}

/// Scores a candidate for track `t`: (fixed collisions incl. board edge, collisions with the pusher,
/// the first fixed object hit). The track is set to the candidate while scoring, then restored.
#[allow(clippy::too_many_arguments)]
fn count_bad(
    pcb: &mut Pcb,
    t: usize,
    cand: &[Pt],
    layer: Layer,
    net: NetId,
    pusher: BoardItem,
    pusher_shape: &Shape,
    req: Nm,
    obst: &[Obst],
) -> (usize, usize, Option<BoardItem>) {
    let _ = (net, pusher);
    let orig = std::mem::replace(&mut pcb.tracks[t].points, cand.to_vec());
    let (mut bf, mut bp, mut first) = (0usize, 0usize, None);
    let grow = req.mm64();
    for k in 0..cand.len().saturating_sub(1) {
        let item = BoardItem::TrackSeg { track: t, seg: k };
        let shape = geom2d::item_shape(pcb, item, layer);
        if shape.is_empty() {
            continue;
        }
        if geom2d::distance(&shape, pusher_shape).0 < req {
            bp += 1;
        }
        if outside_board(pcb, item).is_some() {
            bf += 1;
            first.get_or_insert(item);
        }
        let Some(bb) = shape_bbox(&shape) else { continue };
        let props = pcb.item_props(item);
        for o in obst {
            if !boxes_meet(bb, o.bbox, grow) {
                continue;
            }
            let c = pcb.rules.clearance(&props, &o.props);
            if c.0 <= 0 {
                continue;
            }
            if geom2d::distance(&shape, &o.shape).0 < c {
                bf += 1;
                first.get_or_insert(o.item);
            }
        }
    }
    pcb.tracks[t].points = orig;
    (bf, bp, first)
}

/// The segment `seg` of track `t` re-routed by the walk-around router, with the segment cut out of
/// the board for the search. None when the walk finds no path.
fn walk_segment(pcb: &Pcb, t: usize, seg: usize) -> Option<Vec<Pt>> {
    let tr = pcb.tracks.get(t)?;
    let pts = &tr.points;
    if seg + 1 >= pts.len() {
        return None;
    }
    let mut tmp = pcb.clone();
    tmp.tracks[t].points = pts[..=seg].to_vec();
    tmp.tracks.push(Track {
        locked: false,
        layer: tr.layer,
        width: tr.width,
        points: pts[seg + 1..].to_vec(),
        net: tr.net,
    });
    let req = RouteRequest {
        net: tr.net,
        start: pts[seg],
        start_layer: tr.layer,
        end: pts[seg + 1],
        end_layers: vec![tr.layer],
        width: tr.width,
        clearance: None,
        allow_vias: false,
        via_dia: Nm::from_mm(0.6),
        via_hole: Nm::from_mm(0.3),
        corners: CornerStyle::Diagonal45,
    };
    let r = walk::find_path(&tmp, &req)?;
    let mut mid: Vec<Pt> = vec![];
    for piece in &r.tracks {
        for &p in &piece.points {
            if mid.last() != Some(&p) {
                mid.push(p);
            }
        }
    }
    if mid.len() < 2 {
        return None;
    }
    *mid.first_mut()? = pts[seg];
    *mid.last_mut()? = pts[seg + 1];
    let mut out = pts[..seg].to_vec();
    out.extend(mid);
    out.extend_from_slice(&pts[seg + 2..]);
    Some(out)
}

/// Pushes arc `i` away from the pusher: its radius changes when its ends are free and the push is
/// radial; otherwise it is queued for conversion to a polyline.
#[allow(clippy::too_many_arguments)]
fn push_arc(
    pcb: &mut Pcb,
    act: &mut Active,
    i: usize,
    pending: &mut Vec<usize>,
    pusher: &Shape,
    pushed: &Shape,
    req: Nm,
    base: V,
    pushed_near: V,
) -> Result<(), String> {
    let arc = pcb.arcs[i].clone();
    let center = mm2(arc.center);
    let r = arc.radius.mm64();
    let w = arc.width.mm64();
    let ends: Vec<V> = [arc.start_deg, arc.end_deg]
        .iter()
        .map(|&d| {
            let th = (d as f64).to_radians();
            [center[0] + r * th.cos(), center[1] + r * th.sin()]
        })
        .collect();
    let ends_free = ends.iter().all(|&v| !anchored_point(pcb, v, None));
    if let Some(rhat) = unit_or_none(v_sub(pushed_near, center)) {
        let dot = v_dot(rhat, base);
        if dot.abs() > 0.5 && ends_free {
            if let Some(h) = clear_h(pusher, pushed, base, req) {
                let r2 = r + h.max(MARGIN_MM) / dot;
                if r2 > w / 2.0 + 0.01 {
                    pcb.arcs[i].radius = Nm::from_mm(r2);
                    act.moved_a.insert(i);
                    return Ok(());
                }
            }
        }
    }
    pending.push(i);
    Ok(())
}

/// Replaces the queued arcs by polylines (appended as moved tracks) and removes the arcs.
fn convert_arcs(pcb: &mut Pcb, act: &mut Active, pending: Vec<usize>) -> usize {
    let mut idx = pending;
    idx.sort_unstable();
    idx.dedup();
    idx.reverse();
    for &i in &idx {
        let tr = arc_track(&pcb.arcs[i]);
        act.moved_t.insert(pcb.tracks.len());
        pcb.tracks.push(tr);
        pcb.arcs.remove(i);
        act.arc_removed(i);
    }
    idx.len()
}

/// The polyline of an arc (counter-clockwise from start to end), as a track.
fn arc_track(a: &BoardArc) -> Track {
    let mut sweep = (a.end_deg as f64 - a.start_deg as f64).rem_euclid(360.0);
    if sweep < 1e-3 {
        sweep = 360.0;
    }
    let steps = ((sweep / ARC_STEP_DEG).ceil() as usize).max(2);
    let c = mm2(a.center);
    let r = a.radius.mm64();
    let points = (0..=steps)
        .map(|k| {
            let th = (a.start_deg as f64 + sweep * k as f64 / steps as f64).to_radians();
            to_pt([c[0] + r * th.cos(), c[1] + r * th.sin()])
        })
        .collect();
    Track {
        locked: false,
        layer: a.layer,
        width: a.width,
        points,
        net: a.net,
    }
}

/// The final checks (board edge, keep-outs), tidying of the moved tracks, removal of degenerate
/// tracks, and the outcome with the indices after the shove.
fn finish(pcb: &mut Pcb, act: &mut Active, new_t: Range<usize>, new_v: Range<usize>, converted: usize) -> Result<ShoveOutcome, String> {
    for item in act.items(pcb) {
        if let Some((layer, min)) = outside_board(pcb, item) {
            return Err(format!(
                "{} would leave the board on {} (board edge clearance {:.3} mm)",
                describe(pcb, item),
                layer.name(),
                min.mm64()
            ));
        }
    }
    check_keepouts(pcb, act)?;
    let touched: Vec<usize> = act.new_t.iter().chain(act.moved_t.iter()).copied().collect();
    for t in touched {
        tidy_track(pcb, t);
    }
    let dead: Vec<usize> = (0..pcb.tracks.len())
        .filter(|&t| pcb.tracks[t].points.len() < 2 && (act.new_t.contains(&t) || act.moved_t.contains(&t)))
        .collect();
    let map = remove_tracks(pcb, &dead);
    let remap = |s: &BTreeSet<usize>| -> Vec<usize> { s.iter().filter_map(|&i| map.get(i).copied().flatten()).collect() };
    let added_tracks: Vec<usize> = new_t.filter_map(|i| map.get(i).copied().flatten()).collect();
    Ok(ShoveOutcome {
        added_tracks,
        added_vias: new_v.collect(),
        moved_tracks: remap(&act.moved_t),
        moved_vias: act.moved_v.iter().copied().collect(),
        moved_arcs: act.moved_a.iter().copied().collect(),
        converted_arcs: converted,
    })
}

/// Errors when an active object enters a keep-out that forbids tracks or vias on its layer.
fn check_keepouts(pcb: &Pcb, act: &Active) -> Result<(), String> {
    for (ki, k) in pcb.keepouts.iter().enumerate() {
        let Some(kl) = k.layer else { continue };
        if !kl.is_copper() {
            continue;
        }
        let kshape = geom2d::item_shape(pcb, BoardItem::KeepOut(ki), kl);
        if kshape.is_empty() {
            continue;
        }
        for item in act.items(pcb) {
            let forbidden = match item {
                BoardItem::TrackSeg { .. } => k.rules.tracks,
                BoardItem::Via(_) => k.rules.vias,
                _ => false,
            };
            if !forbidden {
                continue;
            }
            let s = geom2d::item_shape(pcb, item, kl);
            if s.is_empty() {
                continue;
            }
            if geom2d::area_mm2(&geom2d::intersection(&s, &kshape)) > 1e-7 {
                return Err(format!("{} would enter a keep-out area on {}", describe(pcb, item), kl.name()));
            }
        }
    }
    Ok(())
}

/// Removes repeated points, and the interior vertices that lie on a straight line and are not tied
/// to other copper (the geometry does not change).
fn tidy_track(pcb: &mut Pcb, t: usize) {
    const SAME_NM: i64 = 2;
    let mut out: Vec<Pt> = vec![];
    for &p in &pcb.tracks[t].points {
        let same = out
            .last()
            .is_some_and(|q: &Pt| (q[0].0 - p[0].0).abs() <= SAME_NM && (q[1].0 - p[1].0).abs() <= SAME_NM);
        if !same {
            out.push(p);
        }
    }
    pcb.tracks[t].points = out;
    let mut i = 1;
    while i + 1 < pcb.tracks[t].points.len() {
        let pts = &pcb.tracks[t].points;
        let (a, b, c) = (mm2(pts[i - 1]), mm2(pts[i]), mm2(pts[i + 1]));
        let (d1, d2) = (v_sub(b, a), v_sub(c, b));
        let cross = d1[0] * d2[1] - d1[1] * d2[0];
        let straight = v_dot(d1, d2) > 0.0 && cross.abs() <= 1e-9 * v_len(d1) * v_len(d2);
        if straight && !anchored(pcb, t, i) {
            pcb.tracks[t].points.remove(i);
        } else {
            i += 1;
        }
    }
}

/// Removes the tracks marked dead; returns the old-to-new index map.
fn remove_tracks(pcb: &mut Pcb, dead: &[usize]) -> Vec<Option<usize>> {
    let n = pcb.tracks.len();
    let mut keep = vec![true; n];
    for &d in dead {
        keep[d] = false;
    }
    let mut map = vec![None; n];
    let mut k = 0;
    for i in 0..n {
        if keep[i] {
            map[i] = Some(k);
            k += 1;
        }
    }
    let mut j = 0;
    pcb.tracks.retain(|_| {
        let r = keep[j];
        j += 1;
        r
    });
    map
}

fn to_pt(v: V) -> Pt {
    [Nm::from_mm(v[0]), Nm::from_mm(v[1])]
}

/// Short name of an object for messages, e.g. "track on Top Layer (VCC)", "pad R1-1 (GND)".
fn describe(pcb: &Pcb, item: BoardItem) -> String {
    let net_of = |n: NetId| pcb.net(n).map(|n| format!(" ({})", n.name)).unwrap_or_default();
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => {
                let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or("?".to_string(), |p| p.number.clone());
                let net = f.pad_nets.iter().find(|(n, _)| *n == number).map_or(NetId::NONE, |(_, id)| *id);
                format!("pad {}-{}{}", f.designator, number, net_of(net))
            }
            None => "pad".into(),
        },
        BoardItem::TrackSeg { track, .. } => match pcb.tracks.get(track) {
            Some(t) => format!("track on {}{}", t.layer.name(), net_of(t.net)),
            None => "track".into(),
        },
        BoardItem::Via(i) => match pcb.vias.get(i) {
            Some(v) => format!("via{}", net_of(v.net)),
            None => "via".into(),
        },
        BoardItem::Arc(i) => match pcb.arcs.get(i) {
            Some(a) => format!("arc on {}{}", a.layer.name(), net_of(a.net)),
            None => "arc".into(),
        },
        other => format!("{other:?}").to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};
    use crate::model::rules::{Rule, RuleKind, Scope};
    use crate::model::{BoardArc, Fill, Footprint, NetClass};

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.board_w = Nm::from_mm(40.0);
        pcb.board_h = Nm::from_mm(40.0);
        pcb.ensure_def("RES-0603");
        pcb
    }

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(net: NetId, pts: &[(f64, f64)]) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        }
    }

    fn via(net: NetId, x: f64, y: f64) -> Via {
        Via {
            pos: pt(x, y),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net,
            ..Default::default()
        }
    }

    /// A 0603 part whose pad "1" (on `net`) is centred at (x, y) mm.
    fn part(pcb: &mut Pcb, des: &str, x: f64, y: f64, net: NetId) -> usize {
        let off = pcb.fp_defs.get("RES-0603").unwrap().pads[0].pos;
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "RES-0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x) - off[0], Nm::from_mm(y) - off[1]],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), net)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.footprints.len() - 1
    }

    /// The board must be clean of clearance and board-edge violations after a successful shove.
    fn assert_clean(pcb: &Pcb) {
        let v = drc::run(
            pcb,
            &DrcOptions {
                only: vec!["Clearance".into(), "BoardOutlineClearance".into()],
                max: 0,
            },
        );
        assert!(v.is_empty(), "{v:?}");
    }

    fn seg_gap(pcb: &Pcb, a: BoardItem, b: BoardItem) -> f64 {
        let sa = geom2d::item_shape(pcb, a, Layer::Top);
        let sb = geom2d::item_shape(pcb, b, Layer::Top);
        geom2d::distance(&sa, &sb).0.mm64()
    }

    #[test]
    fn straight_track_crossed_by_a_new_track_is_shoved_sideways() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(15.0, 5.0), (15.0, 15.0)]));
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the crossed track is shoved");
        assert_eq!(r.moved_tracks, vec![0]);
        assert_eq!(r.added_tracks, vec![1]);
        assert_clean(&pcb);
        assert!(seg_gap(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, BoardItem::TrackSeg { track: 1, seg: 0 }) >= 0.2 - 1e-6);
    }

    #[test]
    fn crossing_track_tied_to_pads_gets_45_degree_joints_around_the_pusher() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        part(&mut pcb, "R1", 15.0, 14.0, a);
        part(&mut pcb, "R2", 15.0, 26.0, a);
        pcb.tracks.push(track(a, &[(15.0, 14.0), (15.0, 26.0)]));
        let new = track(b, &[(5.0, 20.0), (25.0, 20.0)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the crossing track goes around the new track's end");
        assert_eq!(r.moved_tracks, vec![0]);
        assert_clean(&pcb);
        // The pads still hold the track's ends.
        assert_eq!(pcb.tracks[0].points.first().copied(), Some(pt(15.0, 14.0)));
        assert_eq!(pcb.tracks[0].points.last().copied(), Some(pt(15.0, 26.0)));
    }

    #[test]
    fn a_chain_of_three_parallel_tracks_is_pushed() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        let d = pcb.add_net("D", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 10.4), (25.0, 10.4)]));
        pcb.tracks.push(track(c, &[(5.0, 10.86), (25.0, 10.86)]));
        pcb.tracks.push(track(d, &[(5.0, 11.32), (25.0, 11.32)]));
        assert_clean(&pcb);
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the chain shove succeeds");
        assert_eq!(r.moved_tracks, vec![0, 1, 2]);
        assert_clean(&pcb);
    }

    #[test]
    fn a_via_is_pushed_and_its_track_end_follows() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.vias.push(via(a, 15.0, 10.3));
        pcb.tracks.push(track(a, &[(5.0, 10.3), (15.0, 10.3)]));
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the via and its track are pushed");
        assert_eq!(r.moved_vias, vec![0]);
        assert!(r.moved_tracks.contains(&0));
        assert!(pcb.vias[0].pos[1].mm64() > 10.3, "the via moved away from the new track");
        assert_eq!(pcb.tracks[0].points.last().copied(), Some(pcb.vias[0].pos), "the track still ends at the via");
        assert_clean(&pcb);
    }

    #[test]
    fn a_track_pushed_into_fixed_copper_is_walked_around_or_rolled_back() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        // A fill of net C across the board, just below the existing track.
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: c,
            min: pt(0.5, 8.5),
            max: pt(39.5, 9.7),
            rot_deg: 0.0,
        });
        pcb.tracks.push(track(a, &[(5.0, 10.0), (25.0, 10.0)]));
        let before = pcb.clone();
        let new = track(b, &[(5.0, 10.4), (25.0, 10.4)]);
        match shove_items(&mut pcb, &[new], &[]) {
            // The walk found a way round the new track (above it): the board is clean.
            Ok(r) => {
                assert_eq!(r.moved_tracks, vec![0]);
                assert_clean(&pcb);
                let fill_gap = geom2d::distance(
                    &geom2d::item_shape(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, Layer::Top),
                    &geom2d::item_shape(&pcb, BoardItem::Fill(0), Layer::Top),
                )
                .0
                .mm64();
                assert!(fill_gap >= 0.2 - 1e-6, "{fill_gap}");
            }
            // Nothing fits: the board is restored.
            Err(e) => {
                assert!(e.contains("cannot be pushed aside"), "{e}");
                assert_eq!(pcb.tracks.len(), before.tracks.len());
                assert_eq!(pcb.tracks[0].points, before.tracks[0].points);
            }
        }
    }

    #[test]
    fn a_pad_in_the_way_of_the_new_track_fails_and_rolls_back() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let c = pcb.add_net("C", NetClass::DEFAULT);
        part(&mut pcb, "R1", 15.0, 10.3, c);
        pcb.tracks.push(track(a, &[(5.0, 20.0), (25.0, 20.0)]));
        let before = pcb.tracks.clone();
        let new = track(b, &[(5.0, 10.0), (25.0, 10.0)]);
        let err = shove_items(&mut pcb, &[new], &[]).expect_err("the pad blocks the new track");
        assert!(err.contains("pad R1-1"), "{err}");
        assert_eq!(pcb.tracks.len(), before.len());
        assert_eq!(pcb.tracks[0].points, before[0].points);
    }

    #[test]
    fn an_arc_is_pushed_by_offsetting_its_radius() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        // A quarter arc whose top end is at (15, 10) and is free.
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: a,
            center: pt(15.0, 5.0),
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.25),
        });
        let new = track(b, &[(5.0, 10.3), (25.0, 10.3)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the arc is pushed");
        assert_eq!(r.moved_arcs, vec![0]);
        assert_eq!(r.converted_arcs, 0);
        let rad = pcb.arcs[0].radius.mm64();
        assert!(rad < 5.0 - 0.1 && rad > 4.7, "radius {rad}");
        assert_clean(&pcb);
    }

    #[test]
    fn an_arc_tied_to_a_pad_is_converted_to_segments_and_pushed() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        // The pad sits on the arc's start end, away from the new track.
        part(&mut pcb, "R1", 20.0, 5.0, a);
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: a,
            center: pt(15.0, 5.0),
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.25),
        });
        let new = track(b, &[(5.0, 10.3), (25.0, 10.3)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the converted arc is pushed");
        assert_eq!(r.converted_arcs, 1);
        assert!(pcb.arcs.is_empty());
        assert_clean(&pcb);
    }

    #[test]
    fn collinear_vertices_are_tidied() {
        let mut pcb = board();
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let new = track(b, &[(5.0, 5.0), (10.0, 5.0), (15.0, 5.0), (15.0, 5.0), (25.0, 5.0)]);
        let r = shove_items(&mut pcb, &[new], &[]).expect("the track is added");
        assert_eq!(r.added_tracks, vec![0]);
        assert_eq!(pcb.tracks[0].points, vec![pt(5.0, 5.0), pt(25.0, 5.0)]);
    }

    #[test]
    fn push_mode_adds_the_straight_route_when_free() {
        let mut pcb = board();
        let b = pcb.add_net("B", NetClass::DEFAULT);
        let req = request(&pcb, b, (5.0, 5.0), (15.0, 15.0));
        let r = shove_route(&mut pcb, &req, RouterMode::Push).expect("the route is added");
        assert_eq!(r.added_tracks.len(), 1);
        assert_eq!(pcb.tracks[0].points, vec![pt(5.0, 5.0), pt(15.0, 15.0)]);
        assert_clean(&pcb);
    }

    #[test]
    fn push_mode_pushes_a_track_in_the_way() {
        let mut pcb = board();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 10.0), (25.0, 10.0)]));
        let req = request(&pcb, b, (5.0, 20.0), (25.0, 20.0));
        let before = pcb.tracks.len();
        shove_route(&mut pcb, &req, RouterMode::Push).expect("the route shoves the track");
        assert_eq!(pcb.tracks.len(), before + 1);
        assert_clean(&pcb);
        // Walkaround goes around instead, and ignore adds the line as it is.
        let mut other = board();
        let a2 = other.add_net("A", NetClass::DEFAULT);
        let b2 = other.add_net("B", NetClass::DEFAULT);
        other.tracks.push(track(a2, &[(5.0, 10.0), (25.0, 10.0)]));
        let req2 = request(&other, b2, (5.0, 20.0), (25.0, 20.0));
        let w = shove_route(&mut other, &req2, RouterMode::Walkaround).expect("walkaround finds a path");
        assert_eq!(w.added_tracks.len(), 1);
        let mut ign = board();
        let b3 = ign.add_net("B", NetClass::DEFAULT);
        let ign_req = request(&ign, b3, (5.0, 20.0), (25.0, 20.0));
        shove_route(&mut ign, &ign_req, RouterMode::Ignore).expect("ignore adds the line");
        assert_eq!(ign.tracks.len(), 1);
    }

    #[test]
    fn push_mode_fails_against_a_pad_and_leaves_the_board_unchanged() {
        let mut pcb = board();
        let c = pcb.add_net("C", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        part(&mut pcb, "R1", 15.0, 10.0, c);
        let req = request(&pcb, b, (5.0, 10.0), (25.0, 10.0));
        let before = pcb.clone();
        assert!(shove_route(&mut pcb, &req, RouterMode::Push).is_err());
        assert_eq!(pcb.tracks.len(), before.tracks.len());
        assert_eq!(pcb.vias.len(), before.vias.len());
    }

    /// A request from `a` to `b` (mm) on the Top layer with the Clearance and Width rules.
    fn request(pcb: &Pcb, net: NetId, a: (f64, f64), b: (f64, f64)) -> RouteRequest {
        super::super::request_for(pcb, net, pt(a.0, a.1), Layer::Top, pt(b.0, b.1), vec![Layer::Top])
    }

    #[test]
    fn leaving_the_board_is_refused_or_walked_around_and_stays_clean() {
        let mut pcb = board();
        pcb.rules
            .add(Rule {
                name: "Edge".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::BoardOutlineClearance { min: Nm::from_mm(0.5) },
            })
            .unwrap();
        let a = pcb.add_net("A", NetClass::DEFAULT);
        let b = pcb.add_net("B", NetClass::DEFAULT);
        pcb.tracks.push(track(a, &[(5.0, 0.65), (25.0, 0.65)]));
        let before = pcb.clone();
        let new = track(b, &[(5.0, 1.05), (25.0, 1.05)]);
        match shove_items(&mut pcb, &[new], &[]) {
            Ok(_) => assert_clean(&pcb),
            Err(_) => assert_eq!(pcb.tracks[0].points, before.tracks[0].points),
        }
    }
}
