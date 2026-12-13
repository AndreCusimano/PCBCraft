//! Walkaround path finding: a route goes around the copper of other nets, keep-outs and the
//! board edge, never pushes them. Search: A* on an octilinear grid over (x, y, copper layer).
//! Moves: 8 directions on a layer (cost = length), or a layer change through a via (cost = 10 grid
//! steps, only where a drill pair of the stackup covers both layers and the via fits on the copper
//! of that span: a microvia Top-Mid1 needs a laser pair, a through via fits every layer). When the search is near the end, it also
//! tries a direct octilinear connection to the exact end point. The result is simplified: each
//! layer run is cut into the fewest clear 45° (or 90°) pieces, and collinear points are merged.
//!
//! Grid: the step is `max(0.05 mm, (width + clearance) / 4)`, anchored at the start point, so the
//! start is a node. The search window is the bbox of start and end grown by 5 mm, then by 20 mm,
//! then the whole board; each window stops after 200 000 expanded nodes.

#[path = "walk_geom.rs"]
mod geom;
#[path = "walk_obst.rs"]
pub mod obst;

use super::{CornerStyle, RouteRequest, RouteResult};
use crate::board::{geom2d, hdi};
use crate::model::rules::ObjectProps;
use crate::model::{Pcb, Track, Via};
use crate::units::{Nm, Pt};
use geom::{bbox, dist, is_octilinear, octile, sub, P};
pub use obst::{net_props, Field};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// Smallest grid step (nm): 0.05 mm.
const MIN_STEP: f64 = 50_000.0;
/// Cost of a layer change, in grid steps.
const VIA_STEPS: f64 = 10.0;
/// Expanded nodes allowed per search window.
const MAX_EXPANDED: usize = 200_000;

thread_local! {
    /// Grid nodes one search may expand (`with_search_limit` lowers it for the interactive preview).
    static SEARCH_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_EXPANDED) };
}

/// Sets the search limit (see `with_search_limit`) and returns the one before.
pub fn set_search_limit(limit: usize) -> usize {
    SEARCH_LIMIT.with(|c| c.replace(limit))
}

/// Runs `f` with the path search limited to `limit` expanded nodes per window: the routing preview runs every
/// frame and must give up quickly on a way it cannot find (a full search into a blocked end took seconds).
pub fn with_search_limit<R>(limit: usize, f: impl FnOnce() -> R) -> R {
    let before = SEARCH_LIMIT.with(|c| c.replace(limit));
    let r = f();
    SEARCH_LIMIT.with(|c| c.set(before));
    r
}

/// Whether a track of the request's width cannot end at `req.end` on any of its end layers: the point lies in
/// copper of another net (or off the board), so no search can reach it.
pub fn end_blocked(pcb: &Pcb, req: &RouteRequest) -> bool {
    let layers = pcb.stackup.copper_layers();
    let field = Field::build(pcb, req.net, &layers, req.clearance.map(|c| c.0 as f64));
    let e = to_f(req.end);
    let half_w = req.width.0 as f64 / 2.0;
    !layers
        .iter()
        .enumerate()
        .any(|(li, l)| req.end_layers.contains(l) && field.track_clear(li, e, e, half_w))
}

/// Whether the straight legs through `pts` (on the request's start layer, with its width) keep clear of
/// every obstacle of other nets.
pub fn legs_clear(pcb: &Pcb, req: &RouteRequest, pts: &[Pt]) -> bool {
    let layers = pcb.stackup.copper_layers();
    let Some(li) = layers.iter().position(|l| *l == req.start_layer) else {
        return false;
    };
    let field = Field::build(pcb, req.net, &layers, req.clearance.map(|c| c.0 as f64));
    let half_w = req.width.0 as f64 / 2.0;
    pts.windows(2).all(|w| field.track_clear(li, to_f(w[0]), to_f(w[1]), half_w))
}
/// Search windows (margin around the bbox of start and end, nm); None = the whole board.
const WINDOW_MARGINS: [Option<f64>; 3] = [Some(5e6), Some(20e6), None];
/// Within this many grid steps (octile) of the end, a node tries a direct connection to it.
const GOAL_STEPS: f64 = 16.0;
/// How far ahead (in path points) the simplification looks for a clear shortcut.
const LOOKAHEAD: usize = 512;

const DIRS8: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
const DIRS4: [(i32, i32); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// A grid node: index offsets from the start point, and the copper layer index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    i: i32,
    j: i32,
    l: u8,
}

#[derive(Clone, Copy, Debug)]
enum Item {
    Node(Key),
    /// A direct connection from `from` to the end, the `cand`-th candidate of `candidates`.
    Goal {
        from: Key,
        cand: usize,
    },
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    f: f64,
    g: f64,
    item: Item,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    /// Min-heap on `f`; on ties the deeper node (larger `g`) first.
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.total_cmp(&self.f).then_with(|| self.g.total_cmp(&other.g))
    }
}

/// Everything one search needs.
struct Ctx<'a> {
    pcb: &'a Pcb,
    field: &'a Field,
    style: CornerStyle,
    dirs: &'static [(i32, i32)],
    start: P,
    end: P,
    start_li: usize,
    end_li: Vec<bool>,
    step: f64,
    half_w: f64,
    via_r: f64,
    allow_vias: bool,
    /// Copper index range (lo, hi) of the span a layer change from layer i to layer j takes, None
    /// when no drill pair covers both layers.
    spans: Vec<Vec<Option<(usize, usize)>>>,
}

impl Ctx<'_> {
    fn pos(&self, k: Key) -> P {
        [self.start[0] + k.i as f64 * self.step, self.start[1] + k.j as f64 * self.step]
    }
}

/// Finds a clearance-respecting path. None when no path exists within the search limits.
pub fn find_path(pcb: &Pcb, req: &RouteRequest) -> Option<RouteResult> {
    let layers = pcb.stackup.copper_layers();
    if req.width <= Nm::ZERO {
        return None;
    }
    // Width per copper layer: the impedance profile's where one applies. The search
    // keeps clearance for the widest of them, so every layer's track stays clear of the others.
    let search_width = crate::board::impwidth::layer_widths(pcb, req.net, &layers, req.width)
        .into_iter()
        .max()
        .unwrap_or(req.width);
    let start_li = layers.iter().position(|l| *l == req.start_layer)?;
    let end_li: Vec<bool> = layers.iter().map(|l| req.end_layers.contains(l)).collect();
    if !end_li.iter().any(|&e| e) {
        return None;
    }
    let clearance = req.clearance.map(|c| c.0 as f64);
    let field = Field::build(pcb, req.net, &layers, clearance);

    let w = search_width.0 as f64;
    let c = clearance.unwrap_or_else(|| pcb.rules.clearance(&net_props(pcb, req.net, None), &ObjectProps::default()).0 as f64);
    let step = MIN_STEP.max((w + c) / 4.0);
    let spans = layers
        .iter()
        .map(|&a| {
            layers
                .iter()
                .map(|&b| {
                    let d = hdi::choose_span(&pcb.stackup, a, b)?;
                    let (ia, ib) = (pcb.stackup.copper_index(d.from)?, pcb.stackup.copper_index(d.to)?);
                    Some((ia.min(ib), ia.max(ib)))
                })
                .collect()
        })
        .collect();
    let cx = Ctx {
        pcb,
        spans,
        field: &field,
        style: req.corners,
        dirs: if req.corners == CornerStyle::Orthogonal90 { &DIRS4 } else { &DIRS8 },
        start: to_f(req.start),
        end: to_f(req.end),
        start_li,
        end_li,
        step,
        half_w: w / 2.0,
        via_r: req.via_dia.0 as f64 / 2.0,
        allow_vias: req.allow_vias,
    };

    let (start, end) = (cx.start, cx.end);
    let pair = ([start[0].min(end[0]), start[1].min(end[1])], [start[0].max(end[0]), start[1].max(end[1])]);
    let board = board_box(pcb).unwrap_or(([pair.0[0] - 200e6, pair.0[1] - 200e6], [pair.1[0] + 200e6, pair.1[1] + 200e6]));
    for margin in WINDOW_MARGINS {
        let window = match margin {
            Some(m) => {
                let grown = ([pair.0[0] - m, pair.0[1] - m], [pair.1[0] + m, pair.1[1] + m]);
                (
                    [grown.0[0].max(board.0[0]), grown.0[1].max(board.0[1])],
                    [grown.1[0].min(board.1[0]), grown.1[1].min(board.1[1])],
                )
            }
            None => (
                [board.0[0].min(pair.0[0]), board.0[1].min(pair.0[1])],
                [board.1[0].max(pair.1[0]), board.1[1].max(pair.1[1])],
            ),
        };
        if let Some(path) = search(&cx, window) {
            return Some(build_result(&cx, req, path));
        }
    }
    None
}

fn to_f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_pt(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

/// Bounding box (min, max) of the board outline, None when there is no board.
fn board_box(pcb: &Pcb) -> Option<(P, P)> {
    let pts: Vec<P> = geom2d::board_shape(pcb).iter().flat_map(|p| p.outer.iter()).map(|&q| to_f(q)).collect();
    if pts.is_empty() {
        None
    } else {
        Some(bbox(&pts))
    }
}

/// The octilinear ways to join `a` to `b`, in order of preference. Each is the list of corners
/// between them (empty = one straight segment). `style` decides which shapes are allowed.
fn candidates(a: P, b: P, style: CornerStyle) -> Vec<Vec<P>> {
    let d = sub(b, a);
    let (sx, sy) = (d[0].signum(), d[1].signum());
    let m = d[0].abs().min(d[1].abs());
    let mut out = Vec::new();
    match style {
        CornerStyle::Orthogonal90 => {
            if d[0].abs() < 1.0 || d[1].abs() < 1.0 {
                out.push(vec![]);
            }
            // Horizontal first, then vertical; and the reverse.
            out.push(vec![[b[0], a[1]]]);
            out.push(vec![[a[0], b[1]]]);
        }
        // Arc corners route on the 45°/any grid; the arcs are put in afterwards.
        CornerStyle::Diagonal45 | CornerStyle::Any | CornerStyle::Arc45 | CornerStyle::ArcAny => {
            if matches!(style, CornerStyle::Any | CornerStyle::ArcAny) || is_octilinear(a, b) {
                out.push(vec![]);
            }
            // Diagonal first, then straight.
            out.push(vec![[a[0] + sx * m, a[1] + sy * m]]);
            // Straight first, then diagonal.
            out.push(vec![[b[0] - sx * m, b[1] - sy * m]]);
        }
    }
    out
}

/// Length of the polyline a - corners - b.
fn cand_len(a: P, corners: &[P], b: P) -> f64 {
    let mut len = 0.0;
    let mut prev = a;
    for &c in corners.iter().chain(std::iter::once(&b)) {
        len += dist(prev, c);
        prev = c;
    }
    len
}

/// Whether the polyline a - corners - b is clear for a track on copper layer `li`.
fn cand_clear(field: &Field, li: usize, a: P, corners: &[P], b: P, half_w: f64) -> bool {
    let mut prev = a;
    for &c in corners.iter().chain(std::iter::once(&b)) {
        // Zero-length legs are not tested: they are only points at the ends, which are checked by the legs around them.
        if dist(prev, c) >= 1.0 && !field.track_clear(li, prev, c, half_w) {
            return false;
        }
        prev = c;
    }
    true
}

/// A* over the grid. Returns the path as (point, layer index) from the start to the end; a layer
/// change is two consecutive entries at the same point.
fn search(cx: &Ctx, window: (P, P)) -> Option<Vec<(P, usize)>> {
    let inside = |p: P| p[0] >= window.0[0] && p[0] <= window.1[0] && p[1] >= window.0[1] && p[1] <= window.1[1];
    let h = |p: P| octile(p, cx.end);
    let start_key = Key {
        i: 0,
        j: 0,
        l: cx.start_li as u8,
    };
    let goal_range = GOAL_STEPS * cx.step;
    let via_cost = VIA_STEPS * cx.step;

    let mut best: HashMap<Key, f64> = HashMap::new();
    let mut parent: HashMap<Key, Key> = HashMap::new();
    let mut open = BinaryHeap::new();
    best.insert(start_key, 0.0);
    open.push(Entry {
        f: h(cx.start),
        g: 0.0,
        item: Item::Node(start_key),
    });
    let mut expanded = 0usize;

    while let Some(e) = open.pop() {
        match e.item {
            Item::Goal { from, cand } => {
                let p = cx.pos(from);
                let corners = &candidates(p, cx.end, cx.style)[cand];
                let mut path: Vec<(P, usize)> = chain(&parent, from).into_iter().map(|k| (cx.pos(k), k.l as usize)).collect();
                path.extend(corners.iter().map(|&c| (c, from.l as usize)));
                path.push((cx.end, from.l as usize));
                return Some(path);
            }
            Item::Node(k) => {
                if best.get(&k).is_some_and(|&g| g < e.g) {
                    continue;
                }
                expanded += 1;
                if expanded > SEARCH_LIMIT.with(|c| c.get()) {
                    return None;
                }
                let p = cx.pos(k);
                let li = k.l as usize;

                if cx.end_li[li] && octile(p, cx.end) <= goal_range {
                    for (cand, corners) in candidates(p, cx.end, cx.style).iter().enumerate() {
                        if cand_clear(cx.field, li, p, corners, cx.end, cx.half_w) {
                            let g = e.g + cand_len(p, corners, cx.end);
                            open.push(Entry {
                                f: g,
                                g,
                                item: Item::Goal { from: k, cand },
                            });
                        }
                    }
                }

                for &(di, dj) in cx.dirs {
                    let nk = Key {
                        i: k.i + di,
                        j: k.j + dj,
                        l: k.l,
                    };
                    let np = cx.pos(nk);
                    if !inside(np) {
                        continue;
                    }
                    let len = if di != 0 && dj != 0 { cx.step * std::f64::consts::SQRT_2 } else { cx.step };
                    let ng = e.g + len;
                    if best.get(&nk).is_some_and(|&g| g <= ng) {
                        continue;
                    }
                    if !cx.field.track_clear(li, p, np, cx.half_w) {
                        continue;
                    }
                    best.insert(nk, ng);
                    parent.insert(nk, k);
                    open.push(Entry {
                        f: ng + h(np),
                        g: ng,
                        item: Item::Node(nk),
                    });
                }

                if cx.allow_vias {
                    for l2 in 0..cx.field.layers.len() {
                        let Some((lo, hi)) = (l2 != li).then(|| cx.spans[li][l2]).flatten() else {
                            continue;
                        };
                        if !cx.field.via_clear_layers(p, cx.via_r, lo, hi) {
                            continue;
                        }
                        let nk = Key { i: k.i, j: k.j, l: l2 as u8 };
                        let ng = e.g + via_cost;
                        if best.get(&nk).is_some_and(|&g| g <= ng) {
                            continue;
                        }
                        best.insert(nk, ng);
                        parent.insert(nk, k);
                        open.push(Entry {
                            f: ng + h(p),
                            g: ng,
                            item: Item::Node(nk),
                        });
                    }
                }
            }
        }
    }
    None
}

/// The keys from the start to `k`, in order.
fn chain(parent: &HashMap<Key, Key>, mut k: Key) -> Vec<Key> {
    let mut out = vec![k];
    while let Some(&p) = parent.get(&k) {
        out.push(p);
        k = p;
    }
    out.reverse();
    out
}

/// Turns a grid path into tracks and vias: split at layer changes, simplify each run, measure.
fn build_result(cx: &Ctx, req: &RouteRequest, path: Vec<(P, usize)>) -> RouteResult {
    let mut runs: Vec<(usize, Vec<P>)> = Vec::new();
    let mut vias: Vec<(P, usize, usize)> = Vec::new();
    let mut cur = (path[0].1, vec![path[0].0]);
    for win in path.windows(2) {
        let (a, b) = (win[0], win[1]);
        if a.1 != b.1 {
            // A layer change happens in place.
            runs.push(cur);
            vias.push((a.0, a.1, b.1));
            cur = (b.1, vec![b.0]);
        } else {
            cur.1.push(b.0);
        }
    }
    runs.push(cur);

    let mut tracks = Vec::new();
    let mut length_nm = 0.0;
    for (li, pts) in runs {
        let pts = simplify(cx, li, tidy(pts));
        if pts.len() < 2 {
            continue;
        }
        length_nm += pts.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
        let layer = cx.field.layers[li];
        let width = crate::board::impwidth::width_on(cx.pcb, req.net, layer, req.width);
        tracks.push(Track {
            locked: false,
            layer,
            width,
            points: pts.iter().map(|&p| to_pt(p)).collect(),
            net: req.net,
        });
    }
    let stack = &cx.pcb.stackup;
    let vias = vias
        .into_iter()
        .map(|(p, la, lb)| {
            let (a, b) = (cx.field.layers[la], cx.field.layers[lb]);
            let span = hdi::choose_span(stack, a, b);
            let (dia, hole) = hdi::size_for_span(cx.pcb, span.as_ref(), req.via_dia, req.via_hole);
            let (from, to) = hdi::span_for(stack, a, b);
            Via {
                pos: to_pt(p),
                dia,
                hole,
                net: req.net,
                from,
                to,
                ..Default::default()
            }
        })
        .collect();
    RouteResult {
        tracks,
        vias,
        arcs: vec![],
        length_mm: length_nm / 1e6,
    }
}

/// Keeps the shortest clear way through the points of one layer run: from each kept point, the
/// farthest later point that a clear octilinear connection reaches is the next one.
fn simplify(cx: &Ctx, li: usize, pts: Vec<P>) -> Vec<P> {
    let n = pts.len();
    if n < 2 {
        return pts;
    }
    let mut out = vec![pts[0]];
    let mut i = 0;
    while i + 1 < n {
        let hi = (i + LOOKAHEAD).min(n - 1);
        let mut pick: Option<(usize, Vec<P>)> = None;
        'search: for j in (i + 1..=hi).rev() {
            for corners in candidates(pts[i], pts[j], cx.style) {
                if cand_clear(cx.field, li, pts[i], &corners, pts[j], cx.half_w) {
                    pick = Some((j, corners));
                    break 'search;
                }
            }
        }
        // The next point is always reachable: the grid segment to it was tested.
        let (j, corners) = pick.unwrap_or_else(|| (i + 1, vec![]));
        out.extend(corners);
        out.push(pts[j]);
        i = j;
    }
    tidy(out)
}

/// Hug: pulls a walkaround path tight against the obstacles, keeping its clearance. Each
/// corner `m` between `a` and `b` is replaced by a corner `p` (legs `a`-`p` and `p`-`b` along two
/// of the allowed directions) when that is shorter and both legs are clear. With `Any` corners a run
/// may also jump straight to the farthest later point a clear line reaches. Every new leg is tested
/// on the walk's own obstacle field; a point that cannot be tucked is kept as the walk gave it.
pub(super) fn hug(pcb: &Pcb, req: &RouteRequest, res: RouteResult) -> RouteResult {
    let layers = pcb.stackup.copper_layers();
    let field = Field::build(pcb, req.net, &layers, req.clearance.map(|c| c.0 as f64));
    let half_w = req.width.0 as f64 / 2.0;
    let free = matches!(req.corners, CornerStyle::Any | CornerStyle::ArcAny);
    let dirs: Vec<P> = if req.corners == CornerStyle::Orthogonal90 {
        DIRS4.iter()
    } else {
        DIRS8.iter()
    }
    .map(|&(i, j)| {
        let l = ((i * i + j * j) as f64).sqrt();
        [i as f64 / l, j as f64 / l]
    })
    .collect();
    let mut tracks = Vec::with_capacity(res.tracks.len());
    let mut length_nm = 0.0;
    for t in res.tracks {
        let pts: Vec<P> = t.points.iter().map(|&q| to_f(q)).collect();
        let pts = match field.layer_index(t.layer) {
            Some(li) => hug_run(&field, li, &pts, half_w, free, &dirs),
            None => pts,
        };
        length_nm += pts.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
        tracks.push(Track {
            locked: false,
            layer: t.layer,
            width: t.width,
            points: pts.into_iter().map(to_pt).collect(),
            net: t.net,
        });
    }
    RouteResult {
        tracks,
        vias: res.vias,
        arcs: res.arcs,
        length_mm: length_nm / 1e6,
    }
}

/// Passes of `hug_pass` over one layer run (each pass only shortens it, so the loop stops early).
const HUG_PASSES: usize = 4;

fn hug_run(field: &Field, li: usize, pts: &[P], half_w: f64, free: bool, dirs: &[P]) -> Vec<P> {
    let mut cur = pts.to_vec();
    for _ in 0..HUG_PASSES {
        let next = hug_pass(field, li, &cur, half_w, free, dirs);
        let before: f64 = cur.windows(2).map(|w| dist(w[0], w[1])).sum();
        let after: f64 = next.windows(2).map(|w| dist(w[0], w[1])).sum();
        let changed = next.len() != cur.len() || before - after > 1.0;
        cur = next;
        if !changed {
            break;
        }
    }
    tidy(cur)
}

/// One pass of `hug` over a run: from each point, a jump (`free` only) or a tucked corner, else the
/// next point as it is. The first and the last point stay.
fn hug_pass(field: &Field, li: usize, pts: &[P], half_w: f64, free: bool, dirs: &[P]) -> Vec<P> {
    let n = pts.len();
    if n < 2 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    let mut i = 0;
    while i + 1 < n {
        if free {
            let hi = (i + LOOKAHEAD).min(n - 1);
            if let Some(j) = (i + 2..=hi).rev().find(|&j| field.track_clear(li, pts[i], pts[j], half_w)) {
                out.push(pts[j]);
                i = j;
                continue;
            }
        }
        if i + 2 < n {
            let (a, m, b) = (pts[i], pts[i + 1], pts[i + 2]);
            if let Some(p) = tuck(field, li, a, b, half_w, dirs, dist(a, m) + dist(m, b)) {
                out.push(p);
                out.push(b);
                i += 2;
                continue;
            }
        }
        out.push(pts[i + 1]);
        i += 1;
    }
    out
}

/// The corner `p` of the shortest way from `a` to `b` with two straight legs along `dirs` (unit
/// vectors), when both legs are clear and the way is shorter than `old`.
fn tuck(field: &Field, li: usize, a: P, b: P, half_w: f64, dirs: &[P], old: f64) -> Option<P> {
    let d = sub(b, a);
    let mut best: Option<(f64, P)> = None;
    for u1 in dirs {
        for u2 in dirs {
            // a + s * u1 + t * u2 = b, with s and t the lengths of the two legs.
            let det = u1[0] * u2[1] - u2[0] * u1[1];
            if det.abs() < 1e-9 {
                continue;
            }
            let s = (d[0] * u2[1] - u2[0] * d[1]) / det;
            let t = (u1[0] * d[1] - u1[1] * d[0]) / det;
            let total = s + t;
            if s < 0.0 || t < 0.0 || total >= old - 1.0 || best.is_some_and(|(bt, _)| total >= bt) {
                continue;
            }
            let p = [a[0] + s * u1[0], a[1] + s * u1[1]];
            if field.track_clear(li, a, p, half_w) && field.track_clear(li, p, b, half_w) {
                best = Some((total, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Drops repeated points and points between two collinear neighbours that go the same way.
fn tidy(pts: Vec<P>) -> Vec<P> {
    let mut dedup: Vec<P> = Vec::with_capacity(pts.len());
    for p in pts {
        if dedup.last().is_none_or(|&q| dist(q, p) >= 1.0) {
            dedup.push(p);
        }
    }
    let mut out: Vec<P> = Vec::with_capacity(dedup.len());
    for p in dedup {
        while out.len() >= 2 {
            let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
            let (u, v) = (sub(b, a), sub(p, b));
            let cross = u[0] * v[1] - u[1] * v[0];
            let dot = u[0] * v[0] + u[1] * v[1];
            if cross.abs() <= 1e-6 * dist(a, b) * dist(b, p) && dot > 0.0 {
                out.pop();
            } else {
                break;
            }
        }
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::geom2d::{distance, item_shape};
    use crate::model::{BoardItem, Layer, NetId};
    use crate::route::request_for;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    /// A 80 x 60 mm two-layer board with the given nets; returns their ids.
    fn board(nets: &[&str]) -> (Pcb, Vec<NetId>) {
        let mut p = Pcb::default();
        let ids = nets.iter().map(|n| p.add_net(n, "Default")).collect();
        (p, ids)
    }

    fn wire(p: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.25),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
    }

    fn route(p: &Pcb, net: NetId, a: (f64, f64), b: (f64, f64), end_layers: Vec<Layer>) -> Option<RouteResult> {
        let req = request_for(p, net, pt(a.0, a.1), Layer::Top, pt(b.0, b.1), end_layers);
        find_path(p, &req)
    }

    /// The board with the result added, so that its tracks can be measured against the others.
    fn with_result(p: &Pcb, r: &RouteResult) -> Pcb {
        let mut q = p.clone();
        q.tracks.extend(r.tracks.iter().cloned());
        q.vias.extend(r.vias.iter().cloned());
        q
    }

    /// Smallest copper distance, on one layer, between the new copper (tracks and vias with index
    /// from `old_tracks` / `old_vias` on) and the old copper.
    fn min_gap(q: &Pcb, old_tracks: usize, old_vias: usize) -> Nm {
        let mut best = Nm(i64::MAX);
        for layer in [Layer::Top, Layer::Bottom] {
            let mut items: Vec<(bool, geom2d::Shape)> = Vec::new();
            for (t, tr) in q.tracks.iter().enumerate().filter(|(_, tr)| tr.layer == layer) {
                for s in 0..tr.points.len() - 1 {
                    items.push((t >= old_tracks, item_shape(q, BoardItem::TrackSeg { track: t, seg: s }, layer)));
                }
            }
            for v in 0..q.vias.len() {
                items.push((v >= old_vias, item_shape(q, BoardItem::Via(v), layer)));
            }
            for (_, a) in items.iter().filter(|x| x.0 && !x.1.is_empty()) {
                for (_, b) in items.iter().filter(|x| !x.0 && !x.1.is_empty()) {
                    best = best.min(distance(a, b).0);
                }
            }
        }
        best
    }

    fn all_octilinear(r: &RouteResult) -> bool {
        r.tracks.iter().all(|t| {
            t.points.windows(2).all(|w| {
                let (dx, dy) = ((w[1][0].0 - w[0][0].0).abs(), (w[1][1].0 - w[0][1].0).abs());
                dx <= 2 || dy <= 2 || (dx - dy).abs() <= 2
            })
        })
    }

    #[test]
    fn straight_path_on_empty_board() {
        let (p, ids) = board(&["SIG"]);
        let r = route(&p, ids[0], (10.0, 30.0), (30.0, 30.0), vec![Layer::Top]).expect("a path");
        assert_eq!(r.tracks.len(), 1);
        assert_eq!(r.tracks[0].points.len(), 2, "collinear points are merged");
        assert!(r.vias.is_empty());
        assert!((r.length_mm - 20.0).abs() < 1e-3, "length {}", r.length_mm);
        assert_eq!(r.tracks[0].net, ids[0]);
        assert_eq!(r.tracks[0].width, mm(0.25));
    }

    #[test]
    fn same_net_copper_is_not_an_obstacle() {
        let (mut p, ids) = board(&["SIG"]);
        wire(&mut p, ids[0], Layer::Top, &[(20.0, 5.0), (20.0, 25.0)]);
        let r = route(&p, ids[0], (10.0, 15.0), (30.0, 15.0), vec![Layer::Top]).expect("a path");
        assert!((r.length_mm - 20.0).abs() < 1e-3, "length {}", r.length_mm);
    }

    #[test]
    fn detours_around_another_net_keeping_clearance() {
        let (mut p, ids) = board(&["SIG", "OTHER"]);
        wire(&mut p, ids[1], Layer::Top, &[(20.0, 5.0), (20.0, 25.0)]);
        // Without vias the only way is around the wall (with vias it would run under it on Bottom).
        let mut req = request_for(&p, ids[0], pt(10.0, 15.0), Layer::Top, pt(30.0, 15.0), vec![Layer::Top]);
        req.allow_vias = false;
        let r = find_path(&p, &req).expect("a path");
        assert!(r.length_mm > 20.5, "detour expected, length {}", r.length_mm);
        assert!(r.vias.is_empty());
        assert!(all_octilinear(&r), "{:?}", r.tracks);
        let q = with_result(&p, &r);
        let gap = min_gap(&q, 1, 0);
        assert!(gap >= mm(0.2), "gap {} mm", gap.mm());
    }

    #[test]
    fn uses_a_via_to_cross_a_wall_on_top() {
        let (mut p, ids) = board(&["SIG", "WALL"]);
        // A wall across the whole board height, on Top only.
        wire(&mut p, ids[1], Layer::Top, &[(40.0, -5.0), (40.0, 65.0)]);
        let r = route(&p, ids[0], (20.0, 30.0), (60.0, 30.0), vec![Layer::Top, Layer::Bottom]).expect("a path");
        assert_eq!(r.vias.len(), 1, "one via to go under the wall");
        assert!(r.tracks.iter().any(|t| t.layer == Layer::Bottom));
        let q = with_result(&p, &r);
        let gap = min_gap(&q, 1, 0);
        assert!(gap >= mm(0.2), "gap {} mm", gap.mm());
    }

    #[test]
    fn fails_when_enclosed() {
        let (mut p, ids) = board(&["SIG", "FENCE"]);
        // A closed box of the other net on both layers around the start.
        let ring = [(5.0, 5.0), (15.0, 5.0), (15.0, 15.0), (5.0, 15.0), (5.0, 5.0)];
        wire(&mut p, ids[1], Layer::Top, &ring);
        wire(&mut p, ids[1], Layer::Bottom, &ring);
        assert!(route(&p, ids[0], (10.0, 10.0), (50.0, 50.0), vec![Layer::Top, Layer::Bottom]).is_none());
    }

    #[test]
    fn stays_inside_the_board_and_turns_at_45_degrees() {
        let (mut p, ids) = board(&["SIG", "OTHER"]);
        wire(&mut p, ids[1], Layer::Top, &[(40.0, 10.0), (40.0, 50.0)]);
        let r = route(&p, ids[0], (2.0, 30.0), (78.0, 30.0), vec![Layer::Top]).expect("a path");
        // Board 0..80 x 0..60; outline clearance 0.3 mm plus half the 0.25 mm width.
        let edge = 0.3 + 0.125;
        for t in &r.tracks {
            for q in &t.points {
                let (x, y) = (q[0].mm64(), q[1].mm64());
                assert!(x >= edge - 1e-6 && x <= 80.0 - edge + 1e-6, "x {x}");
                assert!(y >= edge - 1e-6 && y <= 60.0 - edge + 1e-6, "y {y}");
            }
        }
        assert!(all_octilinear(&r), "{:?}", r.tracks);
    }

    #[test]
    fn request_takes_sizes_from_the_rules() {
        let (p, ids) = board(&["SIG"]);
        let req = request_for(&p, ids[0], pt(1.0, 1.0), Layer::Top, pt(2.0, 2.0), vec![Layer::Bottom]);
        assert_eq!(req.width, mm(0.25), "preferred width of the Width rule");
        assert_eq!(req.via_dia, mm(0.5));
        assert_eq!(req.via_hole, mm(0.25));
        assert!(req.clearance.is_none());
        assert!(req.allow_vias);
        assert_eq!(req.corners, CornerStyle::Diagonal45);
    }

    /// Top to a point on Mid-Layer 1: with a laser Top-Mid1 pair the router places one microvia of
    /// that span, at the laser size; without it the layer change is a through via.
    #[test]
    fn a_layer_change_to_mid1_takes_a_laser_microvia_when_the_stackup_has_one() {
        use crate::model::{DrillPair, Stackup};
        let (mut p, ids) = board(&["N"]);
        p.stackup = Stackup::with_copper_layers(4);
        p.stackup.drill_pairs = vec![
            DrillPair {
                from: Layer::Top,
                to: Layer::Bottom,
                laser: false,
                backdrill: false,
            },
            DrillPair {
                from: Layer::Top,
                to: Layer::Mid(1),
                laser: true,
                backdrill: false,
            },
        ];
        let r = route(&p, ids[0], (10.0, 10.0), (30.0, 10.0), vec![Layer::Mid(1)]).expect("a route to Mid-Layer 1");
        assert_eq!(r.vias.len(), 1, "one layer change");
        let v = &r.vias[0];
        assert_eq!((v.from, v.to), (Layer::Top, Layer::Mid(1)), "the microvia span");
        assert_eq!(v.hole, mm(0.15), "laser hole (largest of the Microvia rule)");
        assert!(v.dia > v.hole);
        assert!(r.tracks.iter().all(|t| t.layer == Layer::Top || t.layer == Layer::Mid(1)));

        // Without the laser pair the same change is a through via (Top-Bottom, the RoutingVias hole 0.25 mm).
        p.stackup.drill_pairs.truncate(1);
        let r = route(&p, ids[0], (10.0, 10.0), (30.0, 10.0), vec![Layer::Mid(1)]).expect("a route through a hole");
        assert_eq!((r.vias[0].from, r.vias[0].to), (Layer::Top, Layer::Bottom));
        assert_eq!(r.vias[0].hole, mm(0.25));
    }
}
