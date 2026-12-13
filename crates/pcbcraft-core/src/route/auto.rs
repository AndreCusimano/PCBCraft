//! Simple autorouter: routes every ratsnest connection (or the connections of some nets) with
//! `find_path`, shortest connections first. Passes after the first one rip up the routes of the
//! autorouter that block a connection that failed before, route that connection, and then route the
//! ripped nets again. Only routes made by this call are ever removed; the copper already on the board
//! is left alone.

use crate::board::connectivity::{analyze, ratsnest, RatLine};
use crate::model::{Footprint, Layer, NetId, PadLayers, Pcb, Track, Via};
use crate::route::{self, RouteRequest, RouteResult};
use crate::units::{Nm, Pt};
use std::collections::HashSet;

/// Most connections tried in one pass (each try is one finder call).
const MAX_CALLS_PER_PASS: usize = 2000;
/// Largest number of passes accepted.
const MAX_PASSES: u32 = 10;
/// Failed connections that get a rip-up attempt in one pass.
const MAX_RIPUPS_PER_PASS: usize = 20;
/// A route closer than this (mm, edge to edge) to a failed connection blocks its straight line.
const BLOCK_MM: f64 = 0.5;
/// Two points closer than this (nm, per axis) are the same point.
const TOL_NM: i64 = 2_000;

/// The routing function: `route::find_path` in the app; tests pass a straight-line finder.
pub type Finder = fn(&Pcb, &RouteRequest) -> Option<RouteResult>;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct AutoReport {
    /// Connections routed by this call that are still on the board at the end.
    pub routed: usize,
    /// Connections still open at the end (one message each).
    pub failed: usize,
    /// Nets whose autorouted routes were ripped up to make room for another connection.
    pub ripped: usize,
    pub messages: Vec<String>,
}

/// Routes the unrouted connections of `nets` (empty = all nets) into `pcb`.
pub fn autoroute(pcb: &mut Pcb, nets: &[NetId], passes: u32) -> AutoReport {
    autoroute_with(route::find_path, pcb, nets, passes)
}

/// `autoroute` with the routing function given (the seam the tests use).
pub fn autoroute_with(finder: Finder, pcb: &mut Pcb, nets: &[NetId], passes: u32) -> AutoReport {
    let mut run = Run {
        finder,
        nets,
        routed: vec![],
        calls: 0,
        ripped: 0,
    };
    let passes = passes.clamp(1, MAX_PASSES);
    let mut previous: Vec<Failure> = vec![];
    for pass in 1..=passes {
        run.calls = 0;
        if pass > 1 {
            run.rip_up(pcb, &previous);
        }
        let mut tried: HashSet<Key> = HashSet::new();
        let mut failures: Vec<Failure> = vec![];
        run.route_open(pcb, &mut tried, &mut failures);
        let done = failures.is_empty();
        previous = failures;
        if done {
            break;
        }
    }
    AutoReport {
        routed: run.routed.len(),
        failed: previous.len(),
        ripped: run.ripped,
        messages: previous.into_iter().map(|f| f.message).collect(),
    }
}

/// Routes made by this call, kept so that they can be ripped up.
#[derive(Clone, Debug)]
struct Routed {
    net: NetId,
    tracks: Vec<Track>,
    vias: Vec<Via>,
}

#[derive(Clone, Debug)]
struct Failure {
    line: RatLine,
    message: String,
}

type Key = (NetId, Pt, Pt);

struct Run<'a> {
    finder: Finder,
    nets: &'a [NetId],
    routed: Vec<Routed>,
    calls: usize,
    ripped: usize,
}

impl Run<'_> {
    /// Ratsnest lines of the nets to route, recomputed from the board as it is now.
    fn open_lines(&self, pcb: &Pcb) -> Vec<RatLine> {
        let conn = analyze(pcb);
        ratsnest(pcb, &conn)
            .into_iter()
            .filter(|l| self.nets.is_empty() || self.nets.contains(&l.net))
            .collect()
    }

    /// Routes open connections, shortest first, until none is left untried. Connections that fail
    /// are recorded (and not tried again in this pass).
    fn route_open(&mut self, pcb: &mut Pcb, tried: &mut HashSet<Key>, failures: &mut Vec<Failure>) {
        loop {
            let mut todo: Vec<RatLine> = self.open_lines(pcb).into_iter().filter(|l| !tried.contains(&key(l))).collect();
            if todo.is_empty() {
                break;
            }
            todo.sort_by(|x, y| length(x).total_cmp(&length(y)));
            if self.calls >= MAX_CALLS_PER_PASS {
                for line in todo {
                    let message = format!("{}: not tried, work limit reached", describe(pcb, &line));
                    failures.push(Failure { line, message });
                }
                break;
            }
            let line = todo.swap_remove(0);
            if let Err(why) = self.connect(pcb, line.net, line.a, line.b) {
                tried.insert(key(&line));
                let message = format!("{}: {why}", describe(pcb, &line));
                failures.push(Failure { line, message });
            }
        }
    }

    /// Rip-up for the connections that failed in the previous pass: the autorouted routes of the
    /// nets that cross their straight line are removed, the connection is routed, and the removed
    /// nets go back into the queue (they are routed again after it). If the connection still fails,
    /// the removed routes are put back.
    fn rip_up(&mut self, pcb: &mut Pcb, previous: &[Failure]) {
        for f in previous.iter().take(MAX_RIPUPS_PER_PASS) {
            if self.calls >= MAX_CALLS_PER_PASS {
                break;
            }
            let (a, b) = (f.line.a, f.line.b);
            let mut blockers: Vec<NetId> = vec![];
            for r in &self.routed {
                if r.net != f.line.net && !blockers.contains(&r.net) && route_near(r, a, b) {
                    blockers.push(r.net);
                }
            }
            if blockers.is_empty() {
                continue;
            }
            let mut saved: Vec<Routed> = vec![];
            let mut kept: Vec<Routed> = vec![];
            for r in std::mem::take(&mut self.routed) {
                if blockers.contains(&r.net) {
                    remove_routed(pcb, &r);
                    saved.push(r);
                } else {
                    kept.push(r);
                }
            }
            self.routed = kept;
            match self.connect(pcb, f.line.net, a, b) {
                Ok(()) => self.ripped += blockers.len(),
                Err(_) => {
                    for r in saved {
                        add_routed(pcb, &r);
                        self.routed.push(r);
                    }
                }
            }
        }
    }

    /// Routes one connection between two points of `net`. On success the copper is on the board and
    /// recorded; on failure the board is left as it was.
    fn connect(&mut self, pcb: &mut Pcb, net: NetId, a: Pt, b: Pt) -> Result<(), String> {
        self.calls += 1;
        let la = endpoint_layers(pcb, net, a);
        let lb = endpoint_layers(pcb, net, b);
        let req = route::request_for(pcb, net, a, la[0], b, lb);
        let before = open_count(pcb, net);
        let res = (self.finder)(pcb, &req).ok_or("the router found no path")?;
        if res.tracks.is_empty() && res.vias.is_empty() {
            return Err("the router returned an empty path".into());
        }
        let mut tracks = res.tracks;
        for t in &mut tracks {
            t.net = net;
        }
        let mut vias = res.vias;
        for v in &mut vias {
            v.net = net;
        }
        let (nt, nv) = (pcb.tracks.len(), pcb.vias.len());
        pcb.tracks.extend(tracks.iter().cloned());
        pcb.vias.extend(vias.iter().cloned());
        if open_count(pcb, net) >= before {
            pcb.tracks.truncate(nt);
            pcb.vias.truncate(nv);
            return Err("the path does not join the two points".into());
        }
        self.routed.push(Routed { net, tracks, vias });
        Ok(())
    }
}

fn key(l: &RatLine) -> Key {
    if l.a <= l.b {
        (l.net, l.a, l.b)
    } else {
        (l.net, l.b, l.a)
    }
}

fn length(l: &RatLine) -> f64 {
    let (a, b) = (mm(l.a), mm(l.b));
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn open_count(pcb: &Pcb, net: NetId) -> usize {
    ratsnest(pcb, &analyze(pcb)).iter().filter(|l| l.net == net).count()
}

fn describe(pcb: &Pcb, l: &RatLine) -> String {
    let name = pcb.net(l.net).map(|n| n.name.clone()).unwrap_or_else(|| format!("#{}", l.net.0));
    let (a, b) = (mm(l.a), mm(l.b));
    format!("Net {name} from ({:.3}, {:.3}) mm to ({:.3}, {:.3}) mm", a[0], a[1], b[0], b[1])
}

fn route_near(r: &Routed, a: Pt, b: Pt) -> bool {
    let (a, b) = (mm(a), mm(b));
    let tracks = r.tracks.iter().any(|t| {
        let half = t.width.mm64() / 2.0;
        t.points.windows(2).any(|w| seg_seg(mm(w[0]), mm(w[1]), a, b) < BLOCK_MM + half)
    });
    tracks || r.vias.iter().any(|v| point_seg(mm(v.pos), a, b) < BLOCK_MM + v.dia.mm64() / 2.0)
}

fn remove_routed(pcb: &mut Pcb, r: &Routed) {
    for t in &r.tracks {
        if let Some(i) = pcb.tracks.iter().position(|x| same_track(x, t)) {
            pcb.tracks.remove(i);
        }
    }
    for v in &r.vias {
        if let Some(i) = pcb.vias.iter().position(|x| same_via(x, v)) {
            pcb.vias.remove(i);
        }
    }
}

fn add_routed(pcb: &mut Pcb, r: &Routed) {
    pcb.tracks.extend(r.tracks.iter().cloned());
    pcb.vias.extend(r.vias.iter().cloned());
}

fn same_track(a: &Track, b: &Track) -> bool {
    a.layer == b.layer && a.width == b.width && a.net == b.net && a.points == b.points
}

fn same_via(a: &Via, b: &Via) -> bool {
    a.pos == b.pos && a.dia == b.dia && a.hole == b.hole && a.net == b.net
}

// ---------------------------------------------------------------- layers and points

/// Copper layers of the board, top to bottom (Top and Bottom when the stackup has none).
pub fn copper_layers(pcb: &Pcb) -> Vec<Layer> {
    let l = pcb.stackup.copper_layers();
    if l.is_empty() {
        vec![Layer::Top, Layer::Bottom]
    } else {
        l
    }
}

/// The copper layers a pad sits on (mirrored for a footprint on the bottom side).
pub fn pad_layers(fp: &Footprint, layers: PadLayers, copper: &[Layer]) -> Vec<Layer> {
    match layers {
        PadLayers::Top => vec![if fp.bottom { Layer::Bottom } else { Layer::Top }],
        PadLayers::Bottom => vec![if fp.bottom { Layer::Top } else { Layer::Bottom }],
        PadLayers::Through => copper.to_vec(),
    }
}

/// Board position of a point of a footprint's definition (same rule as the connectivity analysis).
pub fn pad_world(fp: &Footprint, v: Pt) -> Pt {
    let (mut x, y) = (v[0].mm64(), v[1].mm64());
    if fp.bottom {
        x = -x;
    }
    let (s, c) = (fp.rot_deg as f64).to_radians().sin_cos();
    [Nm::from_mm(fp.pos[0].mm64() + x * c - y * s), Nm::from_mm(fp.pos[1].mm64() + x * s + y * c)]
}

pub fn near(a: Pt, b: Pt) -> bool {
    (a[0].0 - b[0].0).abs() <= TOL_NM && (a[1].0 - b[1].0).abs() <= TOL_NM
}

pub fn mm(p: Pt) -> [f64; 2] {
    [p[0].mm64(), p[1].mm64()]
}

/// Layers where net `net` has copper at point `p`, in stackup order. Never empty: a point with no
/// copper of its own gives every copper layer.
pub fn endpoint_layers(pcb: &Pcb, net: NetId, p: Pt) -> Vec<Layer> {
    let copper = copper_layers(pcb);
    let mut out: Vec<Layer> = vec![];
    for fp in &pcb.footprints {
        let Some(def) = pcb.def_of(fp) else { continue };
        for pad in &def.pads {
            if near(pad_world(fp, pad.pos), p) && pcb.pad_net(fp, &pad.number) == net {
                out.extend(pad_layers(fp, pad.layers, &copper));
            }
        }
    }
    for t in pcb.tracks.iter().filter(|t| t.net == net) {
        if t.points.iter().any(|&q| near(q, p)) {
            out.push(t.layer);
        }
    }
    if pcb.vias.iter().any(|v| v.net == net && near(v.pos, p)) {
        out.extend(copper.iter().copied());
    }
    out.retain(|l| copper.contains(l));
    out.sort_by_key(|l| copper.iter().position(|c| c == l));
    out.dedup();
    if out.is_empty() {
        out = copper;
    }
    out
}

fn point_seg(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    (p[0] - (a[0] + t * dx)).hypot(p[1] - (a[1] + t * dy))
}

fn seg_seg(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> f64 {
    let o = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        return 0.0;
    }
    point_seg(a, c, d).min(point_seg(b, c, d)).min(point_seg(c, a, b)).min(point_seg(d, a, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, PadDef, PadShape};
    use std::cell::RefCell;

    thread_local! {
        /// Lengths (mm) of the connections the test finder was asked for, in call order.
        static ASKED: RefCell<Vec<f64>> = const { RefCell::new(vec![]) };
    }

    /// Straight-line finder for the tests: one track on the start layer, refused when the line
    /// touches a track of another net on that layer.
    fn straight(pcb: &Pcb, req: &RouteRequest) -> Option<RouteResult> {
        let (a, b) = (mm(req.start), mm(req.end));
        ASKED.with(|v| v.borrow_mut().push((a[0] - b[0]).hypot(a[1] - b[1])));
        if !req.end_layers.contains(&req.start_layer) {
            return None;
        }
        for t in &pcb.tracks {
            if t.net != req.net && t.layer == req.start_layer && t.points.windows(2).any(|w| seg_seg(mm(w[0]), mm(w[1]), a, b) < 0.05) {
                return None;
            }
        }
        let track = Track {
            locked: false,
            layer: req.start_layer,
            width: req.width,
            points: vec![req.start, req.end],
            net: req.net,
        };
        Some(RouteResult {
            tracks: vec![track],
            ..Default::default()
        })
    }

    fn never(_: &Pcb, _: &RouteRequest) -> Option<RouteResult> {
        None
    }

    /// A board with one single-pad footprint per (net, x, y) point, pads on Top.
    fn toy(pins: &[(&str, f64, f64)]) -> Pcb {
        let mut pcb = Pcb::default();
        let def = FootprintDef {
            layers: Default::default(),
            name: "PAD1".into(),
            description: String::new(),
            prefix: "U".into(),
            pads: vec![PadDef {
                number: "1".into(),
                pos: [Nm::ZERO; 2],
                size: [Nm::from_mm(1.0); 2],
                shape: PadShape::Rect,
                hole: Nm::ZERO,
                layers: PadLayers::Top,
                rot_deg: 0.0,
                paste: true,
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
        pcb.fp_defs.insert("PAD1".into(), def);
        for (i, &(net, x, y)) in pins.iter().enumerate() {
            let id = match pcb.net_by_name(net) {
                Some(id) => id,
                None => pcb.add_net(net, "Default"),
            };
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: "PAD1".into(),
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

    #[test]
    fn routes_every_rat_of_a_two_net_board() {
        let mut pcb = toy(&[("A", 10.0, 10.0), ("A", 30.0, 10.0), ("B", 10.0, 20.0), ("B", 30.0, 20.0)]);
        let report = autoroute_with(straight, &mut pcb, &[], 3);
        assert_eq!(report.routed, 2);
        assert_eq!(report.failed, 0);
        assert!(report.messages.is_empty());
        assert_eq!(pcb.tracks.len(), 2);
        assert!(pcb.tracks.iter().all(|t| !t.net.is_none()));
        assert!(ratsnest(&pcb, &analyze(&pcb)).is_empty(), "no rat left after routing");
    }

    #[test]
    fn connections_are_asked_shortest_first() {
        // Three one-connection nets, 25, 5 and 15 mm long, side by side (no crossings).
        let mut pcb = toy(&[
            ("L", 0.0, 0.0),
            ("L", 25.0, 0.0),
            ("S", 0.0, 10.0),
            ("S", 5.0, 10.0),
            ("M", 0.0, 20.0),
            ("M", 15.0, 20.0),
        ]);
        ASKED.with(|v| v.borrow_mut().clear());
        let report = autoroute_with(straight, &mut pcb, &[], 1);
        assert_eq!(report.routed, 3);
        let asked = ASKED.with(|v| v.borrow().clone());
        assert_eq!(asked.len(), 3);
        assert!(asked.windows(2).all(|w| w[0] <= w[1]), "asked in order {asked:?}");
    }

    #[test]
    fn only_the_given_nets_are_routed() {
        let mut pcb = toy(&[("A", 10.0, 10.0), ("A", 30.0, 10.0), ("B", 10.0, 20.0), ("B", 30.0, 20.0)]);
        let a = pcb.net_by_name("A").unwrap();
        let report = autoroute_with(straight, &mut pcb, &[a], 1);
        assert_eq!(report.routed, 1);
        assert!(pcb.tracks.iter().all(|t| t.net == a));
    }

    #[test]
    fn reports_one_message_per_failed_connection() {
        let mut pcb = toy(&[("A", 10.0, 10.0), ("A", 30.0, 10.0), ("B", 10.0, 20.0), ("B", 30.0, 20.0)]);
        let report = autoroute_with(never, &mut pcb, &[], 3);
        assert_eq!(report.routed, 0);
        assert_eq!(report.failed, 2);
        assert_eq!(report.messages.len(), 2);
        assert!(report.messages[0].starts_with("Net "), "{:?}", report.messages);
        assert!(pcb.tracks.is_empty());
    }

    #[test]
    fn rip_up_in_a_later_pass_frees_a_blocked_connection() {
        // B (10 mm) is shorter and crosses A's straight line, so A fails in pass 1.
        let mut pcb = toy(&[("A", 0.0, 0.0), ("A", 20.0, 0.0), ("B", 10.0, -5.0), ("B", 10.0, 5.0)]);
        let report = autoroute_with(straight, &mut pcb, &[], 1);
        assert_eq!((report.routed, report.failed), (1, 1));
        assert_eq!(pcb.tracks[0].net, pcb.net_by_name("B").unwrap());

        let mut pcb = toy(&[("A", 0.0, 0.0), ("A", 20.0, 0.0), ("B", 10.0, -5.0), ("B", 10.0, 5.0)]);
        let report = autoroute_with(straight, &mut pcb, &[], 2);
        let a = pcb.net_by_name("A").unwrap();
        assert_eq!(report.ripped, 1, "B was ripped up for A");
        assert_eq!(report.routed, 1);
        assert_eq!(report.failed, 1, "B cannot come back once A is in place");
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].net, a);
    }

    #[test]
    fn demo_board_open_connections_are_all_reported() {
        let mut pcb = crate::model::demo_pcb_with_nets();
        let open = ratsnest(&pcb, &analyze(&pcb)).len();
        assert!(open > 0, "the demo board has open connections");
        let tracks = pcb.tracks.len();
        let report = autoroute_with(never, &mut pcb, &[], 3);
        assert_eq!(report.failed, open);
        assert_eq!(report.messages.len(), open);
        assert_eq!(report.routed, 0);
        assert_eq!(pcb.tracks.len(), tracks, "a failing finder adds nothing");
    }

    #[test]
    fn copper_that_was_already_there_is_never_ripped() {
        // A user track of net B (already joining B's pads) sits across A's line. It is not an
        // autorouted route, so it is never ripped and A stays open.
        let mut pcb = toy(&[("A", 0.0, 0.0), ("A", 20.0, 0.0), ("B", 10.0, -5.0), ("B", 10.0, 5.0)]);
        let b = pcb.net_by_name("B").unwrap();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![[Nm::from_mm(10.0), Nm::from_mm(-5.0)], [Nm::from_mm(10.0), Nm::from_mm(5.0)]],
            net: b,
        });
        let report = autoroute_with(straight, &mut pcb, &[], 3);
        assert_eq!(report.ripped, 0);
        assert_eq!(report.routed, 0);
        assert_eq!(report.failed, 1);
        assert_eq!(pcb.tracks.len(), 1);
    }
}
