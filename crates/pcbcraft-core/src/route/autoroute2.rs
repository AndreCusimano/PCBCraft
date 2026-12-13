//! Autorouter 2: negotiated-congestion routing with rip-up and reroute.
//!
//! Method (the public PathFinder-style idea of negotiated congestion): every connection is routed on
//! a grid of the signal layers. The cost of a step grows with the number of other nets it conflicts
//! with now (present congestion) and with the history of earlier conflicts at that place. In each
//! iteration all routes are ripped up and the connections are routed again, in a fixed order, with
//! the costs of the previous iteration. The present-congestion factor grows each iteration, until no
//! two nets conflict or the iteration limit or the time limit is reached.
//!
//! Clearances are exact, not grid-based: a candidate piece of copper is checked against the board
//! (`walk::obst::Field`, the same obstacle model as the walk-around finder) and against the routes of
//! this run (segment distances with the half widths and the rule clearances). Legalisation keeps a
//! conflict-free subset of the routes, routes the rest with the walk-around finder on the real board,
//! and finally removes any route that the clearance check (DRC) still flags.
//!
//! Grid: pitch = (width + clearance) / 2 (at least 0.05 mm), anchored at the board origin. Each end of a
//! connection snaps to the four grid corners around it, with a straight stub to the pad centre. Moves:
//! 8 directions on a layer (diagonal = √2 pitch), and a layer change at a node through a via (only
//! where the stackup has a drill pair covering both layers). Layer directions can prefer H or V.
//!
//! Ordering: critical connections first (diff-pair nets and nets of a non-default class), then shortest
//! first. Nets with a plane (a plane layer's net or a split) are skipped: the plane copper joins them.
//! Copper already on the board is never removed unless `protect_existing` is false (then the copper of
//! the selected nets is removed first, and what cannot be routed again stays open).

use crate::board::connectivity::{analyze, ratsnest, RatLine};
use crate::board::{geom2d, hdi, planes};
use crate::drc::{self, DrcOptions};
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetClass, NetId, Pcb, Track, Via};
use crate::route::auto::{self, endpoint_layers};
use crate::route::walk::obst::{net_props, Field, SAFETY_NM};
use crate::route::{self, RouteResult};
use crate::units::{Nm, Pt};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::time::{Duration, Instant};

/// Smallest grid pitch (nm): 0.05 mm.
const MIN_PITCH: f64 = 50_000.0;
/// Bucket size of the congestion index (nm).
const CELL: f64 = 1_000_000.0;
/// Margin around the two ends of a connection for the first search window (nm).
const WINDOW_MARGIN: f64 = 5_000_000.0;
/// Expanded nodes allowed per search window.
const MAX_EXPANDED: usize = 40_000;
/// Weight of the heuristic (weighted A*): paths may be a little longer than the best, and the search
/// expands far fewer nodes. The negotiation makes up the difference.
const HEURISTIC_WEIGHT: f64 = 1.5;
/// Largest number of negotiation iterations.
const MAX_ITERATIONS: u32 = 40;
/// Present-congestion factor of the first iteration; it grows by `PRES_GROWTH` each iteration.
const PRES_START: f64 = 0.5;
const PRES_GROWTH: f64 = 1.6;
/// History added to a node each time a route through it is in conflict.
const HIST_STEP: f64 = 1.0;
const SQRT2: f64 = std::f64::consts::SQRT_2;
const DIRS8: [(i32, i32); 8] = [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];

type P = [f64; 2];

/// Preferred direction of a signal layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayerDir {
    #[default]
    Any,
    Horizontal,
    Vertical,
}

/// Settings of one run.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Negotiation iterations (1..=40).
    pub passes: u32,
    /// Stop routing after this long (None = no limit). The copper routed so far is kept legal.
    pub time_limit: Option<Duration>,
    /// Keep the copper already on the board (default). When false, the copper of the selected nets
    /// is removed first and routed again.
    pub protect_existing: bool,
    /// Nets to route (empty = all nets).
    pub nets: Vec<NetId>,
    /// Preferred direction per signal layer, from the top layer; missing entries = Any.
    pub layer_dirs: Vec<LayerDir>,
    /// Alternate H and V over the signal layers, from the top (overrides `layer_dirs`).
    pub alternate_dirs: bool,
    /// Cost of a layer change, in mm of track.
    pub via_cost_mm: f64,
    /// Cost factor of a step against a layer's preferred direction.
    pub wrong_dir_factor: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            passes: 8,
            time_limit: Some(Duration::from_secs(60)),
            protect_existing: true,
            nets: vec![],
            layer_dirs: vec![],
            alternate_dirs: false,
            via_cost_mm: 2.0,
            wrong_dir_factor: 3.0,
        }
    }
}

/// Progress for a UI: sent after each connection of each iteration.
#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub iteration: u32,
    pub iterations: u32,
    pub routed: usize,
    pub total: usize,
    pub elapsed_s: f64,
}

/// Result of a run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Connections to route (planes excluded).
    pub total: usize,
    /// Connections routed and still on the board at the end.
    pub routed: usize,
    /// routed / total, in percent (100 when there is nothing to route).
    pub completion_pct: f64,
    /// One message per connection still open.
    pub unrouted: Vec<String>,
    /// Connections of plane nets, left to the plane copper.
    pub skipped_plane: usize,
    pub tracks_added: usize,
    pub vias_added: usize,
    pub length_mm: f64,
    /// Negotiation iterations run.
    pub iterations: u32,
    /// Connections routed by the walk-around finder in the legalisation.
    pub walkaround: usize,
    /// Routes removed by the final clearance check.
    pub dropped: usize,
    /// The time limit stopped the run.
    pub timed_out: bool,
}

// ---------------------------------------------------------------- public entry

/// Routes the open connections of `pcb` into it (tracks and vias are appended).
pub fn autoroute2(pcb: &mut Pcb, opts: &Options, progress: &mut dyn FnMut(&Progress)) -> Report {
    let started = Instant::now();
    let deadline = opts.time_limit.map(|t| started + t);
    let mut report = Report::default();
    let layers = signal_layers(pcb);
    if layers.is_empty() {
        report.completion_pct = 100.0;
        return report;
    }
    let plane = plane_nets(pcb);
    let selected = |n: NetId| opts.nets.is_empty() || opts.nets.contains(&n);

    if !opts.protect_existing {
        let sel = |n: NetId| n != NetId::NONE && !plane.contains(&n) && selected(n);
        pcb.tracks.retain(|t| !sel(t.net));
        pcb.vias.retain(|v| !sel(v.net));
    }

    let lines = ratsnest(pcb, &analyze(pcb));
    let mut conns: Vec<Conn> = vec![];
    for line in lines {
        if line.net == NetId::NONE || !selected(line.net) {
            continue;
        }
        if plane.contains(&line.net) {
            report.skipped_plane += 1;
            continue;
        }
        let critical =
            pcb.diff_pairs.iter().any(|d| d.positive == line.net || d.negative == line.net) || pcb.net(line.net).is_some_and(|n| n.class != NetClass::DEFAULT);
        conns.push(make_conn(pcb, &layers, line, critical));
    }
    conns.sort_by(|x, y| {
        x.rank
            .cmp(&y.rank)
            .then(x.len.total_cmp(&y.len))
            .then(x.line.net.cmp(&y.line.net))
            .then(x.line.a.cmp(&y.line.a))
            .then(x.line.b.cmp(&y.line.b))
    });
    let n = conns.len();
    report.total = n;
    if n == 0 {
        report.completion_pct = 100.0;
        return report;
    }

    let pitch = conns.iter().map(|c| c.pitch_hint).fold(f64::MAX, f64::min).max(MIN_PITCH);
    let reach = 2.0 * conns.iter().map(|c| c.half + c.clear.iter().copied().fold(0.0, f64::max)).fold(0.0, f64::max) + SAFETY_NM;
    let mut fields: HashMap<NetId, Field> = HashMap::new();
    for c in &conns {
        fields.entry(c.line.net).or_insert_with(|| Field::build(pcb, c.line.net, &layers, None));
    }
    let dirs: Vec<LayerDir> = (0..layers.len())
        .map(|li| {
            if opts.alternate_dirs {
                if li % 2 == 0 {
                    LayerDir::Horizontal
                } else {
                    LayerDir::Vertical
                }
            } else {
                opts.layer_dirs.get(li).copied().unwrap_or_default()
            }
        })
        .collect();

    // Negotiation and legalisation, on the board as it is now (nothing is written yet).
    let gw = grid_window(pcb, &conns, pitch);
    let (routes, reasons, iterations, timed_out) = {
        let mut router = Router {
            pcb,
            layers: &layers,
            dirs,
            spans: spans_for(pcb, &layers),
            pitch,
            via_cost: opts.via_cost_mm * 1e6,
            wrong: opts.wrong_dir_factor.max(1.0),
            reach,
            pres: PRES_START,
            fields,
            placed: (0..n).map(|_| None).collect(),
            buckets: HashMap::new(),
            gw,
            static_cache: RefCell::new(HashMap::new()),
            hist: vec![0.0; layers.len() * ((gw.i1 - gw.i0 + 1) as usize) * ((gw.j1 - gw.j0 + 1) as usize)],
            board: board_box(pcb),
            deadline,
            timed_out: Cell::new(false),
        };
        let mut reasons = vec![String::new(); n];
        let passes = opts.passes.clamp(1, MAX_ITERATIONS);
        let mut iterations = 0;
        for it in 1..=passes {
            if late(deadline) {
                router.timed_out.set(true);
                break;
            }
            iterations = it;
            router.reset();
            router.pres = PRES_START * PRES_GROWTH.powi(it as i32 - 1);
            for (k, c) in conns.iter().enumerate() {
                if late(deadline) {
                    router.timed_out.set(true);
                    break;
                }
                match router.route_one(c) {
                    Ok(r) => {
                        reasons[k].clear();
                        router.insert(k, r);
                    }
                    Err(why) => reasons[k] = why,
                }
                let routed = router.placed.iter().flatten().count();
                progress(&Progress {
                    iteration: it,
                    iterations: passes,
                    routed,
                    total: n,
                    elapsed_s: started.elapsed().as_secs_f64(),
                });
            }
            if router.timed_out.get() {
                break;
            }
            let bad = router.conflicted();
            if !bad.iter().any(|&b| b) {
                break;
            }
            for (k, b) in bad.iter().enumerate() {
                if *b {
                    if let Some(r) = &router.placed[k] {
                        for node in r.nodes.clone() {
                            let k = router.idx(node);
                            router.hist[k] += HIST_STEP;
                        }
                    }
                }
            }
        }

        // Legalisation: keep a conflict-free subset, in route order.
        let cand = std::mem::take(&mut router.placed);
        router.placed = (0..n).map(|_| None).collect();
        router.buckets.clear();
        for (k, slot) in cand.into_iter().enumerate() {
            if let Some(r) = slot {
                if router.conflict_free(&r) {
                    router.insert(k, r);
                } else {
                    reasons[k] = "removed to clear a clearance conflict with another route".into();
                }
            }
        }
        let placed = std::mem::take(&mut router.placed);
        (placed, reasons, iterations, router.timed_out.get())
    };
    report.iterations = iterations;
    report.timed_out = timed_out;

    // Commit: every committed route records its connection and owns its new copper.
    let mut meta: Vec<Meta> = vec![];
    let mut own_t: Vec<Option<usize>> = vec![None; pcb.tracks.len()];
    let mut own_v: Vec<Option<usize>> = vec![None; pcb.vias.len()];
    let mut reasons = reasons;
    for (k, slot) in routes.into_iter().enumerate() {
        if let Some(r) = slot {
            commit(pcb, &mut own_t, &mut own_v, &mut meta, k, r.tracks, r.vias);
        }
    }

    // Walk-around for the connections still open: the walk-around sees the committed copper.
    for k in 0..n {
        if meta.iter().any(|m| m.k == k) {
            continue;
        }
        if late(deadline) {
            report.timed_out = true;
            break;
        }
        let c = &conns[k];
        let ea = endpoint_layers(pcb, c.line.net, c.line.a);
        let eb = endpoint_layers(pcb, c.line.net, c.line.b);
        let req = route::request_for(pcb, c.line.net, c.line.a, ea[0], c.line.b, eb);
        let Some(RouteResult { tracks, vias, .. }) = route::find_path(pcb, &req) else {
            continue;
        };
        let before = open_for(pcb, c.line.net);
        let (tracks, vias): (Vec<Track>, Vec<Via>) = (
            tracks
                .into_iter()
                .map(|mut t| {
                    t.net = c.line.net;
                    t
                })
                .collect(),
            vias.into_iter()
                .map(|mut v| {
                    v.net = c.line.net;
                    v
                })
                .collect(),
        );
        let (nt, nv) = (pcb.tracks.len(), pcb.vias.len());
        pcb.tracks.extend(tracks.iter().cloned());
        pcb.vias.extend(vias.iter().cloned());
        if open_for(pcb, c.line.net) < before {
            own_t.resize(pcb.tracks.len(), None);
            own_v.resize(pcb.vias.len(), None);
            commit(pcb, &mut own_t, &mut own_v, &mut meta, k, tracks, vias);
            report.walkaround += 1;
            reasons[k].clear();
        } else {
            pcb.tracks.truncate(nt);
            pcb.vias.truncate(nv);
        }
    }

    // Final check with the real clearance rule: routes that still violate it are removed.
    for _ in 0..3 {
        let viol = drc::run(
            pcb,
            &DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        );
        let mut bad: Vec<usize> = vec![];
        for v in viol.iter().filter(|v| v.rule == "Clearance") {
            for it in &v.items {
                let owner = match *it {
                    BoardItem::TrackSeg { track, .. } => own_t.get(track).copied().flatten(),
                    BoardItem::Via(i) => own_v.get(i).copied().flatten(),
                    _ => None,
                };
                if let Some(ci) = owner {
                    if meta[ci].alive && !bad.contains(&ci) {
                        bad.push(ci);
                    }
                }
            }
        }
        if bad.is_empty() {
            break;
        }
        for ci in bad {
            meta[ci].alive = false;
            report.dropped += 1;
            reasons[meta[ci].k] = "removed by the final clearance check".into();
        }
        let keep_t: Vec<bool> = own_t.iter().map(|o| o.is_none_or(|ci| meta[ci].alive)).collect();
        let keep_v: Vec<bool> = own_v.iter().map(|o| o.is_none_or(|ci| meta[ci].alive)).collect();
        retain_mask(&mut pcb.tracks, &keep_t);
        retain_mask(&mut pcb.vias, &keep_v);
        retain_mask_vec(&mut own_t, &keep_t);
        retain_mask_vec(&mut own_v, &keep_v);
        // Owners now index the live records only; dead records keep their index but own nothing.
    }

    // Report.
    let mut alive_conn = vec![false; n];
    for m in meta.iter().filter(|m| m.alive) {
        alive_conn[m.k] = true;
        report.tracks_added += m.ntr;
        report.vias_added += m.nvi;
        report.length_mm += m.len;
    }
    report.routed = alive_conn.iter().filter(|&&a| a).count();
    report.completion_pct = 100.0 * report.routed as f64 / n as f64;
    for (k, c) in conns.iter().enumerate() {
        if !alive_conn[k] {
            let why = if reasons[k].is_empty() {
                if report.timed_out {
                    "not tried, time limit reached".to_string()
                } else {
                    "no path found".to_string()
                }
            } else {
                reasons[k].clone()
            };
            report.unrouted.push(format!("{}: {why}", describe(pcb, &c.line)));
        }
    }
    report
}

// ---------------------------------------------------------------- connections

/// One connection to route, with the per-net values it needs.
#[derive(Clone, Debug)]
struct Conn {
    line: RatLine,
    rank: u8,
    len: f64,
    /// Signal layers (indices into the run's layer list) where each end has copper.
    la: Vec<usize>,
    lb: Vec<usize>,
    width: Nm,
    via_dia: Nm,
    via_hole: Nm,
    /// Track clearance per signal layer, then the via clearance (last entry).
    clear: Vec<f64>,
    half: f64,
    via_r: f64,
    pitch_hint: f64,
}

/// Bookkeeping of one committed route.
#[derive(Clone, Debug)]
struct Meta {
    k: usize,
    ntr: usize,
    nvi: usize,
    len: f64,
    alive: bool,
}

fn make_conn(pcb: &Pcb, layers: &[Layer], line: RatLine, critical: bool) -> Conn {
    let ea = endpoint_layers(pcb, line.net, line.a);
    let eb = endpoint_layers(pcb, line.net, line.b);
    let sig = |ls: &[Layer]| -> Vec<usize> { ls.iter().filter_map(|l| layers.iter().position(|x| x == l)).collect() };
    let req = route::request_for(pcb, line.net, line.a, ea[0], line.b, eb.clone());
    let mut clear: Vec<f64> = layers.iter().map(|&l| clearance_of(pcb, line.net, Some(l))).collect();
    let min_clear = clear.iter().copied().fold(f64::MAX, f64::min);
    clear.push(clearance_of(pcb, line.net, None));
    let (a, b) = (auto::mm(line.a), auto::mm(line.b));
    Conn {
        la: sig(&ea),
        lb: sig(&eb),
        width: req.width,
        via_dia: req.via_dia,
        via_hole: req.via_hole,
        half: req.width.0 as f64 / 2.0,
        via_r: req.via_dia.0 as f64 / 2.0,
        clear,
        pitch_hint: (req.width.0 as f64 + min_clear) / 2.0,
        len: (a[0] - b[0]).hypot(a[1] - b[1]),
        rank: if critical { 0 } else { 1 },
        line,
    }
}

fn clearance_of(pcb: &Pcb, net: NetId, layer: Option<Layer>) -> f64 {
    pcb.rules.clearance(&net_props(pcb, net, layer), &ObjectProps::default()).0 as f64
}

/// Signal copper layers (planes excluded); all copper when there is no signal layer.
fn signal_layers(pcb: &Pcb) -> Vec<Layer> {
    let all = auto::copper_layers(pcb);
    let sig: Vec<Layer> = all.iter().copied().filter(|&l| !planes::is_plane(pcb, l)).collect();
    if sig.is_empty() {
        all
    } else {
        sig
    }
}

/// Nets with a plane: the net of a plane layer and the nets of its splits.
fn plane_nets(pcb: &Pcb) -> Vec<NetId> {
    let mut out: Vec<NetId> = vec![];
    for l in pcb.stackup.copper_layers() {
        if planes::is_plane(pcb, l) {
            let n = planes::plane_net(pcb, l);
            if n != NetId::NONE && !out.contains(&n) {
                out.push(n);
            }
        }
    }
    for s in &pcb.plane_splits {
        if s.net != NetId::NONE && !out.contains(&s.net) {
            out.push(s.net);
        }
    }
    out
}

/// For each pair of signal layers, the range of signal layer indices a via between them spans
/// (None when the stackup has no drill pair covering both).
fn spans_for(pcb: &Pcb, layers: &[Layer]) -> Vec<Vec<Option<(u8, u8)>>> {
    let stack = &pcb.stackup;
    layers
        .iter()
        .map(|&a| {
            layers
                .iter()
                .map(|&b| {
                    let d = hdi::choose_span(stack, a, b)?;
                    let (ca, cb) = (stack.copper_index(d.from)?, stack.copper_index(d.to)?);
                    let (lo, hi) = (ca.min(cb), ca.max(cb));
                    let inside: Vec<usize> = layers
                        .iter()
                        .enumerate()
                        .filter_map(|(i, &l)| stack.copper_index(l).filter(|&c| lo <= c && c <= hi).map(|_| i))
                        .collect();
                    Some((*inside.first()? as u8, *inside.last()? as u8))
                })
                .collect()
        })
        .collect()
}

/// The node range that covers the board and every connection end, with the search margin.
fn grid_window(pcb: &Pcb, conns: &[Conn], pitch: f64) -> Win {
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    let mut add = |p: P| {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    };
    for c in conns {
        add(pt_f(c.line.a));
        add(pt_f(c.line.b));
    }
    if let Some((blo, bhi)) = board_box(pcb) {
        add(blo);
        add(bhi);
    }
    let m = WINDOW_MARGIN + pitch;
    Win {
        i0: ((lo[0] - m) / pitch).floor() as i32,
        i1: ((hi[0] + m) / pitch).ceil() as i32,
        j0: ((lo[1] - m) / pitch).floor() as i32,
        j1: ((hi[1] + m) / pitch).ceil() as i32,
    }
}

/// Bounding box of the board (min, max) in nm, None when there is no board.
fn board_box(pcb: &Pcb) -> Option<(P, P)> {
    let pts: Vec<P> = geom2d::board_shape(pcb)
        .iter()
        .flat_map(|p| p.outer.iter())
        .map(|q| [q[0].0 as f64, q[1].0 as f64])
        .collect();
    if pts.is_empty() {
        return None;
    }
    let lo = [
        pts.iter().map(|p| p[0]).fold(f64::MAX, f64::min),
        pts.iter().map(|p| p[1]).fold(f64::MAX, f64::min),
    ];
    let hi = [
        pts.iter().map(|p| p[0]).fold(f64::MIN, f64::max),
        pts.iter().map(|p| p[1]).fold(f64::MIN, f64::max),
    ];
    Some((lo, hi))
}

fn late(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|d| Instant::now() >= d)
}

fn open_for(pcb: &Pcb, net: NetId) -> usize {
    ratsnest(pcb, &analyze(pcb)).iter().filter(|l| l.net == net).count()
}

fn describe(pcb: &Pcb, l: &RatLine) -> String {
    let name = pcb.net(l.net).map(|n| n.name.clone()).unwrap_or_else(|| format!("#{}", l.net.0));
    let (a, b) = (auto::mm(l.a), auto::mm(l.b));
    format!("Net {name} from ({:.3}, {:.3}) mm to ({:.3}, {:.3}) mm", a[0], a[1], b[0], b[1])
}

fn retain_mask<T>(v: &mut Vec<T>, keep: &[bool]) {
    let mut i = 0;
    v.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });
}

fn retain_mask_vec(v: &mut Vec<Option<usize>>, keep: &[bool]) {
    let mut i = 0;
    v.retain(|_| {
        let k = keep[i];
        i += 1;
        k
    });
}

/// Appends a committed route to the board and records its owner.
fn commit(pcb: &mut Pcb, own_t: &mut Vec<Option<usize>>, own_v: &mut Vec<Option<usize>>, meta: &mut Vec<Meta>, k: usize, tracks: Vec<Track>, vias: Vec<Via>) {
    let ci = meta.len();
    let len = tracks
        .iter()
        .map(|t| t.points.windows(2).map(|w| dist_nm(w[0], w[1])).sum::<f64>())
        .sum::<f64>()
        / 1e6;
    meta.push(Meta {
        k,
        ntr: tracks.len(),
        nvi: vias.len(),
        len,
        alive: true,
    });
    own_t.extend(std::iter::repeat_n(Some(ci), tracks.len()));
    own_v.extend(std::iter::repeat_n(Some(ci), vias.len()));
    pcb.tracks.extend(tracks);
    pcb.vias.extend(vias);
}

fn dist_nm(a: Pt, b: Pt) -> f64 {
    (a[0].0 as f64 - b[0].0 as f64).hypot(a[1].0 as f64 - b[1].0 as f64)
}

// ---------------------------------------------------------------- geometry on the grid

/// Distance of segment ab from segment cd (a point is a segment with a == b); 0 when they cross.
fn seg_dist(a: P, b: P, c: P, d: P) -> f64 {
    let o = |p: P, q: P, r: P| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (o1, o2, o3, o4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    if o1 * o2 < 0.0 && o3 * o4 < 0.0 {
        return 0.0;
    }
    pt_seg(a, c, d).min(pt_seg(b, c, d)).min(pt_seg(c, a, b)).min(pt_seg(d, a, b))
}

fn pt_seg(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    (p[0] - (a[0] + t * dx)).hypot(p[1] - (a[1] + t * dy))
}

fn dist(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn octile(a: P, b: P) -> f64 {
    let (dx, dy) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
    dx.max(dy) + (SQRT2 - 1.0) * dx.min(dy)
}

/// A piece of copper to test against the routes placed now (a point when a == b).
fn seg(net: NetId, lo: u8, hi: u8, a: P, b: P, half: f64, clear: f64) -> Item {
    Item {
        net,
        a,
        b,
        lo,
        hi,
        half,
        clear,
    }
}

/// A board point in nm as floats.
fn pt_f(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn to_nm(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

/// Drops repeated points and the middle point of every straight run.
fn simplify(pts: &[Pt]) -> Vec<Pt> {
    let mut dedup: Vec<Pt> = vec![];
    for &p in pts {
        if dedup.last() != Some(&p) {
            dedup.push(p);
        }
    }
    if dedup.len() <= 2 {
        return dedup;
    }
    let mut out = vec![dedup[0]];
    for k in 1..dedup.len() - 1 {
        let a = *out.last().expect("out is never empty");
        let (b, c) = (dedup[k], dedup[k + 1]);
        let (ux, uy) = ((b[0].0 - a[0].0) as i128, (b[1].0 - a[1].0) as i128);
        let (vx, vy) = ((c[0].0 - b[0].0) as i128, (c[1].0 - b[1].0) as i128);
        let cross = ux * vy - uy * vx;
        let dot = ux * vx + uy * vy;
        if !(cross == 0 && dot > 0) {
            out.push(b);
        }
    }
    out.push(*dedup.last().expect("dedup has two points"));
    out
}

// ---------------------------------------------------------------- the router

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Node {
    i: i32,
    j: i32,
    l: u8,
}

/// One piece of copper of a routed connection, as the congestion index sees it.
#[derive(Clone, Debug)]
struct Item {
    net: NetId,
    a: P,
    b: P,
    lo: u8,
    hi: u8,
    half: f64,
    clear: f64,
}

/// A connection routed in this iteration.
#[derive(Clone, Debug)]
struct Routed {
    tracks: Vec<Track>,
    vias: Vec<Via>,
    items: Vec<Item>,
    nodes: Vec<Node>,
}

/// Node range of a search.
#[derive(Clone, Copy, Debug)]
struct Win {
    i0: i32,
    i1: i32,
    j0: i32,
    j1: i32,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    Node(Node),
    Goal(Node),
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    f: f64,
    g: f64,
    seq: u64,
    kind: Kind,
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
    /// Max-heap on the smallest `f`; ties go to the earlier entry.
    fn cmp(&self, other: &Self) -> Ordering {
        other.f.total_cmp(&self.f).then_with(|| other.seq.cmp(&self.seq))
    }
}

struct Router<'a> {
    pcb: &'a Pcb,
    layers: &'a [Layer],
    dirs: Vec<LayerDir>,
    spans: Vec<Vec<Option<(u8, u8)>>>,
    pitch: f64,
    via_cost: f64,
    wrong: f64,
    reach: f64,
    /// Present-congestion factor of the current iteration.
    pres: f64,
    fields: HashMap<NetId, Field>,
    placed: Vec<Option<Routed>>,
    buckets: HashMap<(u8, i32, i32), Vec<(u32, u32)>>,
    /// Node range of the grid (every search window lies inside it) and the dense arrays over it.
    gw: Win,
    hist: Vec<f64>,
    /// Board obstacles of each net per directed grid edge (0 unknown, 1 clear, 2 blocked). The board does
    /// not change during a run, so the answer is kept for every iteration.
    static_cache: RefCell<HashMap<NetId, Vec<u8>>>,
    board: Option<(P, P)>,
    deadline: Option<Instant>,
    timed_out: Cell<bool>,
}

impl Router<'_> {
    fn pos(&self, n: Node) -> P {
        [n.i as f64 * self.pitch, n.j as f64 * self.pitch]
    }

    /// Dense index of a node inside the grid window.
    fn idx(&self, n: Node) -> usize {
        let ni = (self.gw.i1 - self.gw.i0 + 1) as usize;
        let nj = (self.gw.j1 - self.gw.j0 + 1) as usize;
        (n.l as usize * ni + (n.i - self.gw.i0) as usize) * nj + (n.j - self.gw.j0) as usize
    }

    /// Whether the board's obstacles let net `net` run the grid edge from `n` (direction `d` of
    /// DIRS8) to `p2` on the node's layer. Cached per net.
    fn edge_clear(&self, net: NetId, field: &Field, n: Node, d: usize, ends: (P, P), half: f64) -> bool {
        let (p, p2) = ends;
        let k = self.idx(n) * 8 + d;
        let len = self.grid_len() * 8;
        let mut cache = self.static_cache.borrow_mut();
        let v = cache.entry(net).or_insert_with(|| vec![0u8; len]);
        match v[k] {
            1 => true,
            2 => false,
            _ => {
                let ok = field.track_clear(n.l as usize, p, p2, half);
                v[k] = if ok { 1 } else { 2 };
                ok
            }
        }
    }

    /// Number of nodes of the grid window (all copper layers).
    fn grid_len(&self) -> usize {
        let ni = (self.gw.i1 - self.gw.i0 + 1) as usize;
        let nj = (self.gw.j1 - self.gw.j0 + 1) as usize;
        self.layers.len() * ni * nj
    }

    fn snap(&self, q: P) -> [(i32, i32); 4] {
        let i0 = (q[0] / self.pitch).floor() as i32;
        let j0 = (q[1] / self.pitch).floor() as i32;
        [(i0, j0), (i0 + 1, j0), (i0, j0 + 1), (i0 + 1, j0 + 1)]
    }

    fn dirfac(&self, li: usize, dx: i32, dy: i32) -> f64 {
        let diag = dx != 0 && dy != 0;
        match self.dirs[li] {
            LayerDir::Any => 1.0,
            LayerDir::Horizontal if !diag && dx == 0 => self.wrong,
            LayerDir::Vertical if !diag && dy == 0 => self.wrong,
            _ => 1.0,
        }
    }

    /// Cost of a step of length `base` from `a` to `b` with `conf` conflicts.
    fn cost(&self, base: f64, a: Node, b: Node, conf: usize) -> f64 {
        let h = 0.5 * (self.hist[self.idx(a)] + self.hist[self.idx(b)]);
        base * (1.0 + h) * (1.0 + self.pres * conf as f64)
    }

    fn cell_keys(&self, a: P, b: P, lo: u8, hi: u8) -> Vec<(u8, i32, i32)> {
        let r = self.reach;
        let x0 = ((a[0].min(b[0]) - r) / CELL).floor() as i32;
        let x1 = ((a[0].max(b[0]) + r) / CELL).floor() as i32;
        let y0 = ((a[1].min(b[1]) - r) / CELL).floor() as i32;
        let y1 = ((a[1].max(b[1]) + r) / CELL).floor() as i32;
        let mut out = vec![];
        for l in lo..=hi {
            for x in x0..=x1 {
                for y in y0..=y1 {
                    out.push((l, x, y));
                }
            }
        }
        out
    }

    /// Number of routes of other nets that a piece of copper (layers lo..=hi, segment ab, half width
    /// `half`, clearance `clear`) would come too close to.
    fn conflicts(&self, q: &Item) -> usize {
        let mut cand: Vec<(u32, u32)> = vec![];
        for key in self.cell_keys(q.a, q.b, q.lo, q.hi) {
            if let Some(v) = self.buckets.get(&key) {
                cand.extend(v.iter().copied());
            }
        }
        cand.sort_unstable();
        cand.dedup();
        cand.iter()
            .filter(|&&(c, k)| {
                let Some(r) = self.placed[c as usize].as_ref() else {
                    return false;
                };
                let it = &r.items[k as usize];
                it.net != q.net && it.lo <= q.hi && q.lo <= it.hi && seg_dist(q.a, q.b, it.a, it.b) < q.half + it.half + q.clear.max(it.clear) + SAFETY_NM
            })
            .count()
    }

    /// True when `r` conflicts with none of the routes placed now.
    fn conflict_free(&self, r: &Routed) -> bool {
        r.items.iter().all(|it| self.conflicts(it) == 0)
    }

    /// Which placed routes conflict with another route.
    fn conflicted(&self) -> Vec<bool> {
        self.placed
            .iter()
            .map(|slot| slot.as_ref().is_some_and(|r| r.items.iter().any(|it| self.conflicts(it) > 0)))
            .collect()
    }

    /// Places route `c` in the congestion index (its items are found through the buckets).
    fn insert(&mut self, c: usize, r: Routed) {
        for (k, it) in r.items.iter().enumerate() {
            for key in self.cell_keys(it.a, it.b, it.lo, it.hi) {
                self.buckets.entry(key).or_default().push((c as u32, k as u32));
            }
        }
        self.placed[c] = Some(r);
    }

    fn reset(&mut self) {
        self.placed.fill(None);
        self.buckets.clear();
    }

    /// Searches a path for connection `c` on the grid, first in a window around its ends, then over
    /// the whole board.
    fn route_one(&self, c: &Conn) -> Result<Routed, String> {
        if c.la.is_empty() || c.lb.is_empty() {
            return Err("no copper of the net on a routing layer at one end".into());
        }
        let Some(field) = self.fields.get(&c.line.net) else {
            return Err("no obstacle field".into());
        };
        let local = self.window_for(c, WINDOW_MARGIN);
        let mut wins = vec![local];
        if let Some(bw) = self.board {
            let whole = self.window_for_box(c, bw);
            if whole.i0 != local.i0 || whole.i1 != local.i1 || whole.j0 != local.j0 || whole.j1 != local.j1 {
                wins.push(whole);
            }
        }
        for w in wins {
            if let Some(path) = self.search(c, field, w) {
                return Ok(self.build(c, &path));
            }
            if self.timed_out.get() {
                return Err("time limit reached".into());
            }
        }
        Err("no path found on the grid (clearances and layer rules)".into())
    }

    fn window_for(&self, c: &Conn, margin: f64) -> Win {
        let (a, b) = (pt_f(c.line.a), pt_f(c.line.b));
        self.window_for_box(
            c,
            (
                [a[0].min(b[0]) - margin, a[1].min(b[1]) - margin],
                [a[0].max(b[0]) + margin, a[1].max(b[1]) + margin],
            ),
        )
    }

    fn window_for_box(&self, c: &Conn, bx: (P, P)) -> Win {
        let (a, b) = (pt_f(c.line.a), pt_f(c.line.b));
        let x0 = bx.0[0].min(a[0].min(b[0]));
        let y0 = bx.0[1].min(a[1].min(b[1]));
        let x1 = bx.1[0].max(a[0].max(b[0]));
        let y1 = bx.1[1].max(a[1].max(b[1]));
        Win {
            i0: (x0 / self.pitch).floor() as i32 - 1,
            i1: (x1 / self.pitch).ceil() as i32 + 1,
            j0: (y0 / self.pitch).floor() as i32 - 1,
            j1: (y1 / self.pitch).ceil() as i32 + 1,
        }
    }

    /// A* from the snapped start nodes to the snapped end nodes (the stubs to the pad centres are
    /// costed in). Returns the nodes from a start to an end.
    fn search(&self, c: &Conn, field: &Field, win: Win) -> Option<Vec<Node>> {
        let net = c.line.net;
        let inwin = |n: Node| n.i >= win.i0 && n.i <= win.i1 && n.j >= win.j0 && n.j <= win.j1;
        let (a, b) = (pt_f(c.line.a), pt_f(c.line.b));

        // Stubs: from a pad centre to a node on a layer where the pad has copper.
        let stubs = |end: P, layers: &[usize]| -> HashMap<Node, f64> {
            let mut out: HashMap<Node, f64> = HashMap::new();
            for &li in layers {
                for (i, j) in self.snap(end) {
                    let n = Node { i, j, l: li as u8 };
                    if !inwin(n) {
                        continue;
                    }
                    let p = self.pos(n);
                    if !field.track_clear(li, end, p, c.half) {
                        continue;
                    }
                    let conf = self.conflicts(&seg(net, li as u8, li as u8, end, p, c.half, c.clear[li]));
                    let g = self.cost(dist(end, p), n, n, conf);
                    let e = out.entry(n).or_insert(g);
                    if g < *e {
                        *e = g;
                    }
                }
            }
            out
        };
        let starts = stubs(a, &c.la);
        let goals = stubs(b, &c.lb);
        if starts.is_empty() || goals.is_empty() {
            return None;
        }

        let h = |n: Node| HEURISTIC_WEIGHT * octile(self.pos(n), b);
        let len = self.grid_len();
        let mut best: Vec<f64> = vec![f64::INFINITY; len];
        let mut parent: Vec<Option<Node>> = vec![None; len];
        let mut closed: Vec<bool> = vec![false; len];
        let mut heap: BinaryHeap<Entry> = BinaryHeap::new();
        let mut seq = 0u64;
        let mut starts: Vec<(Node, f64)> = starts.into_iter().collect();
        starts.sort_by(|x, y| x.0.i.cmp(&y.0.i).then(x.0.j.cmp(&y.0.j)).then(x.0.l.cmp(&y.0.l)));
        for (n, g) in starts {
            best[self.idx(n)] = g;
            heap.push(Entry {
                f: g + h(n),
                g,
                seq,
                kind: Kind::Node(n),
            });
            seq += 1;
        }
        let mut pops = 0usize;
        while let Some(e) = heap.pop() {
            match e.kind {
                Kind::Goal(n) => return Some(path_to(self, &parent, n)),
                Kind::Node(n) => {
                    if std::mem::replace(&mut closed[self.idx(n)], true) {
                        continue;
                    }
                    pops += 1;
                    if pops > MAX_EXPANDED {
                        return None;
                    }
                    if pops.is_multiple_of(512) && late(self.deadline) {
                        self.timed_out.set(true);
                        return None;
                    }
                    if let Some(&s) = goals.get(&n) {
                        heap.push(Entry {
                            f: e.g + s,
                            g: e.g + s,
                            seq,
                            kind: Kind::Goal(n),
                        });
                        seq += 1;
                    }
                    let li = n.l as usize;
                    let p = self.pos(n);
                    let mut relax = |n2: Node, g2: f64, heap: &mut BinaryHeap<Entry>, seq: &mut u64| {
                        if closed[self.idx(n2)] {
                            return;
                        }
                        let k2 = self.idx(n2);
                        if g2 < best[k2] - 1e-9 {
                            best[k2] = g2;
                            parent[k2] = Some(n);
                            heap.push(Entry {
                                f: g2 + h(n2),
                                g: g2,
                                seq: *seq,
                                kind: Kind::Node(n2),
                            });
                            *seq += 1;
                        }
                    };
                    for (d, (dx, dy)) in DIRS8.into_iter().enumerate() {
                        let n2 = Node {
                            i: n.i + dx,
                            j: n.j + dy,
                            l: n.l,
                        };
                        if !inwin(n2) {
                            continue;
                        }
                        let p2 = self.pos(n2);
                        if !self.edge_clear(net, field, n, d, (p, p2), c.half) {
                            continue;
                        }
                        let conf = self.conflicts(&seg(net, n.l, n.l, p, p2, c.half, c.clear[li]));
                        let diag = dx != 0 && dy != 0;
                        let base = self.pitch * if diag { SQRT2 } else { 1.0 } * self.dirfac(li, dx, dy);
                        let g2 = e.g + self.cost(base, n, n2, conf);
                        relax(n2, g2, &mut heap, &mut seq);
                    }
                    for lj in 0..self.layers.len() {
                        if lj == li {
                            continue;
                        }
                        let Some((lo, hi)) = self.spans[li][lj] else {
                            continue;
                        };
                        let n2 = Node { i: n.i, j: n.j, l: lj as u8 };
                        if !field.via_clear_layers(p, c.via_r, lo as usize, hi as usize) {
                            continue;
                        }
                        let conf = self.conflicts(&seg(net, lo, hi, p, p, c.via_r, c.clear[c.clear.len() - 1]));
                        let g2 = e.g + self.cost(self.via_cost, n, n2, conf);
                        relax(n2, g2, &mut heap, &mut seq);
                    }
                }
            }
        }
        None
    }

    /// Turns a node path into tracks and vias, and the items the index needs.
    fn build(&self, c: &Conn, path: &[Node]) -> Routed {
        let stack = &self.pcb.stackup;
        let net = c.line.net;
        let mut seq: Vec<(P, usize)> = vec![(pt_f(c.line.a), path[0].l as usize)];
        for n in path {
            seq.push((self.pos(*n), n.l as usize));
        }
        seq.push((pt_f(c.line.b), path[path.len() - 1].l as usize));

        // Runs of one layer, joined by vias where the layer changes.
        let mut runs: Vec<(usize, Vec<Pt>)> = vec![];
        let mut vias: Vec<(P, usize, usize)> = vec![];
        let mut cur_layer = seq[0].1;
        let mut cur: Vec<Pt> = vec![to_nm(seq[0].0)];
        let mut prev_layer = seq[0].1;
        for &(p, l) in &seq[1..] {
            if l != prev_layer {
                vias.push((p, prev_layer, l));
                runs.push((cur_layer, std::mem::take(&mut cur)));
                cur_layer = l;
            }
            cur.push(to_nm(p));
            prev_layer = l;
        }
        runs.push((cur_layer, cur));

        let mut tracks = vec![];
        let mut items = vec![];
        for (li, pts) in runs {
            let pts = simplify(&pts);
            if pts.len() < 2 {
                continue;
            }
            for w in pts.windows(2) {
                items.push(Item {
                    net,
                    a: [w[0][0].0 as f64, w[0][1].0 as f64],
                    b: [w[1][0].0 as f64, w[1][1].0 as f64],
                    lo: li as u8,
                    hi: li as u8,
                    half: c.width.0 as f64 / 2.0,
                    clear: c.clear[li],
                });
            }
            tracks.push(Track {
                locked: false,
                layer: self.layers[li],
                width: c.width,
                points: pts,
                net,
            });
        }

        let mut via_out = vec![];
        for (p, la, lb) in vias {
            let (lo, hi) = self.spans[la][lb].unwrap_or((la as u8, lb as u8));
            let (a, b) = (self.layers[la], self.layers[lb]);
            let span = hdi::choose_span(stack, a, b);
            let (dia, hole) = hdi::size_for_span(self.pcb, span.as_ref(), c.via_dia, c.via_hole);
            let (from, to) = hdi::span_for(stack, a, b);
            let q = to_nm(p);
            let qf = [q[0].0 as f64, q[1].0 as f64];
            items.push(Item {
                net,
                a: qf,
                b: qf,
                lo,
                hi,
                half: dia.0 as f64 / 2.0,
                clear: c.clear[c.clear.len() - 1],
            });
            via_out.push(Via {
                pos: q,
                dia,
                hole,
                net,
                from,
                to,
                ..Default::default()
            });
        }

        Routed {
            tracks,
            vias: via_out,
            items,
            nodes: path.to_vec(),
        }
    }
}

/// Nodes from the start of the search to `end`, following the parents.
fn path_to(r: &Router, parent: &[Option<Node>], end: Node) -> Vec<Node> {
    let mut v = vec![end];
    let mut cur = end;
    while let Some(p) = parent[r.idx(cur)] {
        v.push(p);
        cur = p;
        if v.len() > 4_000_000 {
            break;
        }
    }
    v.reverse();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::connectivity::analyze as an;
    use crate::drc::DrcOptions as DO;
    use crate::model::{Footprint, FootprintDef, PadDef, PadLayers, PadShape};

    /// A two-layer board (Through pads) with one single-pad footprint per (net, x, y) pin.
    fn board(w: f64, h: f64, pins: &[(&str, f64, f64)]) -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(w),
            board_h: Nm::from_mm(h),
            corner: Nm::ZERO,
            ..Pcb::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "TH".into(),
            description: String::new(),
            prefix: "U".into(),
            pads: vec![PadDef {
                number: "1".into(),
                pos: [Nm::ZERO; 2],
                size: [Nm::from_mm(1.2); 2],
                shape: PadShape::Rect,
                hole: Nm::from_mm(0.6),
                layers: PadLayers::Through,
                rot_deg: 0.0,
                paste: false,
                mask_expansion: Nm::ZERO,
                ..Default::default()
            }],
            graphics: vec![],
            courtyard: [[Nm::ZERO; 2]; 2],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.insert("TH".into(), def);
        for (i, &(net, x, y)) in pins.iter().enumerate() {
            let id = match pcb.net_by_name(net) {
                Some(id) => id,
                None => pcb.add_net(net, "Default"),
            };
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: "TH".into(),
                designator: format!("U{}", i + 1),
                comment: String::new(),
                pos: [Nm::from_mm(x), Nm::from_mm(y)],
                rot_deg: 0.0,
                bottom: false,
                component: String::new(),
                locked: false,
                pad_nets: vec![("1".into(), id)],
                sch_uid: 0,
                designator_style: None,
                designator_offset: None,
                designator_rot: 0.0,
                show_designator: None,
                hide_comment: false,
            });
        }
        pcb
    }

    /// Pins for a crossing bundle: `n` nets from a left column to a right column, in reverse order,
    /// so that every connection has to cross the others.
    fn crossing_bundle(n: usize) -> Vec<(String, f64, f64)> {
        let mut pins = vec![];
        for k in 0..n {
            let y = 3.0 + k as f64 * 2.2;
            pins.push((format!("N{k}"), 5.0, y));
            let ry = 3.0 + (n - 1 - k) as f64 * 2.2;
            pins.push((format!("N{k}"), 75.0, ry));
        }
        pins
    }

    fn pins_ref(v: &[(String, f64, f64)]) -> Vec<(&str, f64, f64)> {
        v.iter().map(|(n, x, y)| (n.as_str(), *x, *y)).collect()
    }

    fn clearance_violations(pcb: &Pcb) -> usize {
        drc::run(
            pcb,
            &DO {
                only: vec!["Clearance".into()],
                max: 0,
            },
        )
        .iter()
        .filter(|v| v.rule == "Clearance")
        .count()
    }

    fn open(pcb: &Pcb) -> usize {
        ratsnest(pcb, &an(pcb)).len()
    }

    /// The comparison with the old router is slow in a debug build (its walk-around runs for every
    /// open connection): run it with `cargo test --release autoroute2 -- --ignored --nocapture`.
    #[test]
    #[ignore = "slow in debug builds; run with --release --ignored"]
    fn completes_a_crossing_bundle_the_old_router_cannot_finish() {
        let pins = crossing_bundle(30);
        let base = board(80.0, 70.0, &pins_ref(&pins));
        let total = open(&base);
        assert_eq!(total, 30, "one connection per net");

        let mut old = base.clone();
        let old_rep = auto::autoroute(&mut old, &[], 3);
        let old_done = total - open(&old);

        let mut new = base.clone();
        let mut calls = 0usize;
        let rep = autoroute2(
            &mut new,
            &Options {
                passes: 8,
                time_limit: Some(Duration::from_secs(120)),
                ..Options::default()
            },
            &mut |_| calls += 1,
        );
        println!(
            "old autoroute: routed {old_done}/{total} (failed {}); autoroute2: routed {}/{total} ({:.1}%), vias {}, length {:.1} mm, iterations {}, walkaround {}, dropped {}",
            old_rep.failed, rep.routed, rep.completion_pct, rep.vias_added, rep.length_mm, rep.iterations, rep.walkaround, rep.dropped
        );
        assert!(calls > 0, "the progress callback is called");
        assert_eq!(rep.total, total);
        assert_eq!(rep.routed, total - rep.unrouted.len(), "every open connection is reported");
        assert_eq!(clearance_violations(&new), 0, "no clearance violation is left");
        assert!(rep.routed > old_done, "autoroute2 completes more ({} vs {old_done})", rep.routed);
    }

    #[test]
    fn protected_pre_routes_are_untouched() {
        let mut pcb = board(40.0, 30.0, &[("A", 5.0, 5.0), ("A", 35.0, 5.0), ("B", 5.0, 15.0), ("B", 35.0, 15.0)]);
        let b = pcb.net_by_name("B").unwrap();
        // The user's track of B joins its two pads, and crosses where A has to go.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![[Nm::from_mm(5.0), Nm::from_mm(15.0)], [Nm::from_mm(35.0), Nm::from_mm(15.0)]],
            net: b,
        });
        let before = pcb.tracks.clone();
        let before_vias = pcb.vias.clone();
        let rep = autoroute2(&mut pcb, &Options::default(), &mut |_| {});
        assert_eq!(pcb.tracks[..before.len()].len(), before.len());
        for (x, y) in pcb.tracks[..before.len()].iter().zip(&before) {
            assert_eq!((x.layer, x.width, &x.points, x.net), (y.layer, y.width, &y.points, y.net));
        }
        assert_eq!(pcb.vias.len() >= before_vias.len(), true);
        for (x, y) in pcb.vias.iter().zip(&before_vias) {
            assert_eq!((x.pos, x.dia, x.hole, x.net), (y.pos, y.dia, y.hole, y.net));
        }
        assert_eq!(rep.total, 1, "B is already joined, only A is open");
        assert_eq!(clearance_violations(&pcb), 0);
    }

    #[test]
    fn time_limit_is_respected() {
        let pins = crossing_bundle(30);
        let mut pcb = board(80.0, 70.0, &pins_ref(&pins));
        let t = Instant::now();
        let rep = autoroute2(
            &mut pcb,
            &Options {
                time_limit: Some(Duration::from_millis(1)),
                ..Options::default()
            },
            &mut |_| {},
        );
        assert!(t.elapsed() < Duration::from_secs(20), "stopped in time: {:?}", t.elapsed());
        assert!(rep.timed_out || rep.routed == rep.total);
        assert_eq!(rep.routed + rep.unrouted.len(), rep.total);
        assert_eq!(clearance_violations(&pcb), 0);
    }

    #[test]
    fn same_input_gives_the_same_result() {
        let pins = crossing_bundle(12);
        let base = board(80.0, 70.0, &pins_ref(&pins));
        let opts = Options {
            time_limit: None,
            ..Options::default()
        };
        let mut a = base.clone();
        let mut b = base.clone();
        let ra = autoroute2(&mut a, &opts, &mut |_| {});
        let rb = autoroute2(&mut b, &opts, &mut |_| {});
        assert_eq!(ra, rb);
        assert_eq!(a.tracks.len(), b.tracks.len());
        assert_eq!(a.vias.len(), b.vias.len());
    }

    #[test]
    fn plane_nets_are_skipped() {
        let mut pcb = board(40.0, 30.0, &[("GND", 5.0, 5.0), ("GND", 35.0, 5.0), ("S", 5.0, 15.0), ("S", 35.0, 15.0)]);
        let gnd = pcb.net_by_name("GND").unwrap();
        pcb.plane_splits.push(crate::model::PlaneSplit {
            layer: Layer::Bottom,
            net: gnd,
            outline: vec![],
        });
        let rep = autoroute2(&mut pcb, &Options::default(), &mut |_| {});
        assert_eq!(rep.skipped_plane, 1);
        assert_eq!(rep.total, 1);
        assert!(pcb.tracks.iter().all(|t| t.net != gnd));
    }
}
