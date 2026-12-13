//! xSignals and length groups.
//!
//! An xSignal is a signal path from one pin to another through two-pin series parts (designator
//! R, C, L or FB followed by digits, with two pads). Its length is the copper on the path: the
//! shortest copper route between the two pins. The route may cross a series part (the part itself
//! has no length) but never the pins of another component, so stubs to other pins do not count.
//! Track segments, copper arcs and via barrels count. Pad-to-die length is not counted.

use crate::board::geom2d::{self, Shape};
use crate::board::length;
use crate::board::padgeom;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb, XSignal};
use crate::units::{Nm, Pt};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Most series parts one xSignal may cross when xSignals are created automatically.
pub const MAX_SERIES_PARTS: usize = 6;

/// A pin: (footprint index in `Pcb::footprints`, pad index in its definition).
pub type Pin = (usize, usize);

/// Result of an xSignal length query.
#[derive(Clone, Debug, PartialEq)]
pub struct XPath {
    pub length_mm: f64,
    /// Track segments on the path as (track index, segment index); tuning works on these.
    pub segments: Vec<(usize, usize)>,
    /// Vias crossed.
    pub vias: usize,
    /// Designators of the series parts crossed, in order of the path.
    pub parts: Vec<String>,
}

fn mm(p: Pt) -> [f64; 2] {
    [p[0].mm64(), p[1].mm64()]
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Distance from point `p` to the segment `a`-`c` (mm).
fn point_seg(p: [f64; 2], a: [f64; 2], c: [f64; 2]) -> f64 {
    let (dx, dy) = (c[0] - a[0], c[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    };
    dist(p, [a[0] + t * dx, a[1] + t * dy])
}

/// Rounds a point to 1 micrometre, the key used to join copper ends.
fn key(p: Pt) -> [i64; 2] {
    [(p[0].0 + 500).div_euclid(1000), (p[1].0 + 500).div_euclid(1000)]
}

/// Axis-aligned box of a shape in mm: (min x, min y, max x, max y).
fn bb_of(s: &Shape) -> [f64; 4] {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for poly in s {
        for p in &poly.outer {
            let q = mm(*p);
            bb[0] = bb[0].min(q[0]);
            bb[1] = bb[1].min(q[1]);
            bb[2] = bb[2].max(q[0]);
            bb[3] = bb[3].max(q[1]);
        }
    }
    bb
}

fn bb_hit(a: [f64; 4], b: [f64; 4], pad: f64) -> bool {
    a[0] - pad <= b[2] && b[0] - pad <= a[2] && a[1] - pad <= b[3] && b[1] - pad <= a[3]
}

/// Designator index lookup.
pub fn footprint_index(pcb: &Pcb, des: &str) -> Option<usize> {
    pcb.footprints.iter().position(|f| f.designator == des)
}

/// Pad index in the definition of footprint `fi`, by pad number.
pub fn pad_index(pcb: &Pcb, fi: usize, number: &str) -> Option<usize> {
    pcb.def_of(pcb.footprints.get(fi)?)?.pads.iter().position(|p| p.number == number)
}

/// The pin of designator `des` and pad `pad`.
pub fn find_pin(pcb: &Pcb, des: &str, pad: &str) -> Result<Pin, String> {
    let fi = footprint_index(pcb, des).ok_or_else(|| format!("No component {des}"))?;
    let pi = pad_index(pcb, fi, pad).ok_or_else(|| format!("No pad {pad} on {des}"))?;
    Ok((fi, pi))
}

/// Net of a pin (`NetId::NONE` when it has none).
pub fn pin_net(pcb: &Pcb, pin: Pin) -> NetId {
    let Some(f) = pcb.footprints.get(pin.0) else { return NetId::NONE };
    let Some(p) = pcb.def_of(f).and_then(|d| d.pads.get(pin.1)) else {
        return NetId::NONE;
    };
    pcb.pad_net(f, &p.number)
}

/// Centre of a pin on the board, in nm.
pub fn pin_pos(pcb: &Pcb, pin: Pin) -> Option<Pt> {
    let f = pcb.footprints.get(pin.0)?;
    let p = pcb.def_of(f)?.pads.get(pin.1)?;
    let v = geom2d::place(f, geom2d::v(p.pos));
    Some([Nm(v[0].round() as i64), Nm(v[1].round() as i64)])
}

/// Designator and pad number of a pin.
pub fn pin_label(pcb: &Pcb, pin: Pin) -> (String, String) {
    let des = pcb.footprints.get(pin.0).map_or(String::new(), |f| f.designator.clone());
    let num = pcb
        .footprints
        .get(pin.0)
        .and_then(|f| pcb.def_of(f))
        .and_then(|d| d.pads.get(pin.1))
        .map_or(String::new(), |p| p.number.clone());
    (des, num)
}

/// A series part: designator R, C, L or FB followed by a digit, with exactly two pads.
pub fn is_series(pcb: &Pcb, fi: usize) -> bool {
    let Some(f) = pcb.footprints.get(fi) else { return false };
    let d = f.designator.to_ascii_uppercase();
    let rest = ["FB", "R", "C", "L"].iter().find_map(|p| d.strip_prefix(p));
    matches!(rest, Some(r) if r.starts_with(|c: char| c.is_ascii_digit())) && pcb.def_of(f).is_some_and(|def| def.pads.len() == 2)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// Copper end point (net, layer, position).
    Vertex,
    /// Via barrel centre.
    Hub,
    /// Pad of a component. Series pins may be crossed; other pins are only the end of a route.
    Pin { series: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Link {
    Track(usize, usize),
    Arc,
    ViaBarrel,
    Pad,
    Part(usize),
}

#[derive(Clone, Copy, Debug)]
struct Edge {
    to: usize,
    cost: f64,
    link: Link,
}

/// Copper graph of a board: track ends and junctions, arcs, via barrels, pads and series parts.
#[derive(Default)]
pub struct Graph {
    kinds: Vec<Kind>,
    adj: Vec<Vec<Edge>>,
    pins: HashMap<Pin, usize>,
}

/// A track segment: (net, layer, track, segment, start, end, box in mm).
type SegInfo = (NetId, Layer, usize, usize, Pt, Pt, [f64; 4]);

struct Builder {
    g: Graph,
    verts: HashMap<(NetId, Layer, [i64; 2]), usize>,
    vlist: Vec<(NetId, Layer, Pt, usize)>,
}

impl Builder {
    fn node(&mut self, k: Kind) -> usize {
        self.g.kinds.push(k);
        self.g.adj.push(vec![]);
        self.g.kinds.len() - 1
    }

    fn vertex(&mut self, net: NetId, layer: Layer, p: Pt) -> usize {
        let k = (net, layer, key(p));
        if let Some(&n) = self.verts.get(&k) {
            return n;
        }
        let n = self.node(Kind::Vertex);
        self.verts.insert(k, n);
        self.vlist.push((net, layer, p, n));
        n
    }

    fn link(&mut self, a: usize, b: usize, cost: f64, link: Link) {
        self.g.adj[a].push(Edge { to: b, cost, link });
        self.g.adj[b].push(Edge { to: a, cost, link });
    }
}

/// Builds the copper graph of the board (all nets at once; edges only join copper of one net).
pub fn build(pcb: &Pcb) -> Graph {
    let mut b = Builder {
        g: Graph::default(),
        verts: HashMap::new(),
        vlist: vec![],
    };
    let mut segs: Vec<SegInfo> = vec![];
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if !t.layer.is_copper() || t.net.is_none() {
            continue;
        }
        for si in 0..t.points.len().saturating_sub(1) {
            let (p, q) = (t.points[si], t.points[si + 1]);
            let (pa, qa) = (mm(p), mm(q));
            let bb = [pa[0].min(qa[0]), pa[1].min(qa[1]), pa[0].max(qa[0]), pa[1].max(qa[1])];
            segs.push((t.net, t.layer, ti, si, p, q, bb));
            let (x, y) = (b.vertex(t.net, t.layer, p), b.vertex(t.net, t.layer, q));
            b.link(x, y, dist(pa, qa), Link::Track(ti, si));
        }
    }
    // Copper arcs: their ends are vertices, the length is radius times sweep.
    for arc in &pcb.arcs {
        if !arc.layer.is_copper() || arc.net.is_none() {
            continue;
        }
        let r = arc.radius.mm64();
        let c = mm(arc.center);
        let at = |deg: f32| -> Pt {
            let t = (deg as f64).to_radians();
            [Nm::from_mm(c[0] + r * t.cos()), Nm::from_mm(c[1] + r * t.sin())]
        };
        let sweep = ((arc.end_deg - arc.start_deg) as f64).abs().min(360.0);
        let x = b.vertex(arc.net, arc.layer, at(arc.start_deg));
        let y = b.vertex(arc.net, arc.layer, at(arc.end_deg));
        b.link(x, y, r * sweep.to_radians(), Link::Arc);
    }
    // A track end lying on the middle of another segment of the same net joins it (T junction).
    let vlist = b.vlist.clone();
    for &(net, layer, p, node) in &vlist {
        let pm = mm(p);
        for &(snet, slayer, ti, si, a, c, bb) in &segs {
            if snet != net || slayer != layer || key(a) == key(p) || key(c) == key(p) {
                continue;
            }
            if !bb_hit([pm[0], pm[1], pm[0], pm[1]], bb, 0.001) {
                continue;
            }
            if point_seg(pm, mm(a), mm(c)) < 0.001 {
                let na = b.vertex(net, layer, a);
                let nc = b.vertex(net, layer, c);
                b.link(node, na, dist(pm, mm(a)), Link::Track(ti, si));
                b.link(node, nc, dist(pm, mm(c)), Link::Track(ti, si));
            }
        }
    }
    // Pads: a pad joins the copper ends inside it. A segment that crosses a pad without an end in it
    // joins both of its ends.
    let layers = pcb.stackup.copper_layers();
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pd) in def.pads.iter().enumerate() {
            let net = pcb.pad_net(f, &pd.number);
            if net.is_none() {
                continue;
            }
            let pin = b.node(Kind::Pin { series: is_series(pcb, fi) });
            b.g.pins.insert((fi, pi), pin);
            for &layer in &layers {
                let shape = padgeom::pad_shape_on(pcb, fi, pi, layer);
                if shape.is_empty() {
                    continue;
                }
                let pbb = bb_of(&shape);
                for &(snet, slayer, ti, si, p, q, sbb) in &segs {
                    if snet != net || slayer != layer || !bb_hit(pbb, sbb, 0.05) {
                        continue;
                    }
                    let seg_shape = geom2d::item_shape(pcb, BoardItem::TrackSeg { track: ti, seg: si }, layer);
                    if geom2d::distance(&shape, &seg_shape).0 != Nm::ZERO {
                        continue;
                    }
                    let inside = |pt: Pt| geom2d::distance(&shape, &geom2d::poly(geom2d::circle(geom2d::v(pt), 1000.0))).0 == Nm::ZERO;
                    let (ip, iq) = (inside(p), inside(q));
                    let ends: Vec<Pt> = if ip || iq {
                        [(ip, p), (iq, q)].into_iter().filter(|x| x.0).map(|x| x.1).collect()
                    } else {
                        vec![p, q]
                    };
                    for e in ends {
                        let v = b.vertex(net, layer, e);
                        b.link(pin, v, 0.0, Link::Pad);
                    }
                }
            }
        }
    }
    // Vias: a hub on the barrel, joined to the copper ends of the via's net inside its span.
    for v in &pcb.vias {
        if v.net.is_none() {
            continue;
        }
        let barrel = crate::board::hdi::span_thickness(&pcb.stackup, v.from, v.to).mm64();
        let spans = v.layers(&pcb.stackup);
        let (c, r) = (mm(v.pos), v.dia.mm64() / 2.0 + 1e-6);
        let hub = b.node(Kind::Hub);
        for &(net, layer, p, node) in &b.vlist.clone() {
            if net == v.net && spans.contains(&layer) && dist(mm(p), c) <= r {
                b.link(hub, node, barrel / 2.0, Link::ViaBarrel);
            }
        }
    }
    // Series parts: their two pins are joined at no length.
    for fi in 0..pcb.footprints.len() {
        if !is_series(pcb, fi) {
            continue;
        }
        if let (Some(&x), Some(&y)) = (b.g.pins.get(&(fi, 0)), b.g.pins.get(&(fi, 1))) {
            b.link(x, y, 0.0, Link::Part(fi));
        }
    }
    b.g
}

/// The shortest route between two nodes, as found by `Graph::shortest`.
struct Route {
    length_mm: f64,
    segments: Vec<(usize, usize)>,
    vias: usize,
    parts: Vec<usize>,
}

impl Graph {
    /// Dijkstra from `from` to `to`. Pins of components other than series parts are not crossed.
    fn shortest(&self, from: usize, to: usize) -> Option<Route> {
        let n = self.kinds.len();
        let mut dist = vec![f64::INFINITY; n];
        let mut prev: Vec<Option<(usize, Link)>> = vec![None; n];
        let mut heap = BinaryHeap::new();
        dist[from] = 0.0;
        heap.push(Reverse((0u64, from)));
        while let Some(Reverse((bits, u))) = heap.pop() {
            if bits > dist[u].to_bits() {
                continue;
            }
            if u == to {
                break;
            }
            if u != from && self.kinds[u] == (Kind::Pin { series: false }) {
                continue;
            }
            for e in &self.adj[u] {
                let nd = dist[u] + e.cost;
                if nd < dist[e.to] {
                    dist[e.to] = nd;
                    prev[e.to] = Some((u, e.link));
                    heap.push(Reverse((nd.to_bits(), e.to)));
                }
            }
        }
        if !dist[to].is_finite() {
            return None;
        }
        let (mut segments, mut parts, mut via_edges) = (vec![], vec![], 0usize);
        let mut cur = to;
        while cur != from {
            let (p, link) = prev[cur]?;
            match link {
                Link::Track(t, s) => {
                    if !segments.contains(&(t, s)) {
                        segments.push((t, s));
                    }
                }
                Link::Part(fi) => parts.push(fi),
                Link::ViaBarrel => via_edges += 1,
                Link::Arc | Link::Pad => {}
            }
            cur = p;
        }
        segments.reverse();
        parts.reverse();
        Some(Route {
            length_mm: dist[to],
            segments,
            vias: via_edges / 2,
            parts,
        })
    }
}

/// Copper path between two pins (`(designator, pad number)` each), shortest through series parts.
pub fn path_between(pcb: &Pcb, from: (&str, &str), to: (&str, &str)) -> Result<XPath, String> {
    let a = find_pin(pcb, from.0, from.1)?;
    let b = find_pin(pcb, to.0, to.1)?;
    if a == b {
        return Err("the two ends are the same pin".into());
    }
    let g = build(pcb);
    let (Some(&na), Some(&nb)) = (g.pins.get(&a), g.pins.get(&b)) else {
        return Err(format!("pin {}.{} or {}.{} has no net", from.0, from.1, to.0, to.1));
    };
    let r = g
        .shortest(na, nb)
        .ok_or_else(|| format!("no copper path from {}.{} to {}.{}", from.0, from.1, to.0, to.1))?;
    Ok(XPath {
        length_mm: r.length_mm,
        segments: r.segments,
        vias: r.vias,
        parts: r.parts.iter().map(|&fi| pcb.footprints[fi].designator.clone()).collect(),
    })
}

/// Length of an xSignal (its copper path, see the module docs).
pub fn xsignal_path(pcb: &Pcb, xs: &XSignal) -> Result<XPath, String> {
    path_between(pcb, (&xs.from.0, &xs.from.1), (&xs.to.0, &xs.to.1))
}

/// The search state of `create_xsignals`: pins per net, the end component, the start pin, the series
/// parts crossed so far, and the routes found as (start pin, end pin).
struct Walk<'a> {
    pcb: &'a Pcb,
    net_pins: &'a HashMap<NetId, Vec<Pin>>,
    end_fi: usize,
    start: Pin,
    parts: Vec<usize>,
    out: Vec<(Pin, Pin)>,
}

impl Walk<'_> {
    /// Walks the pins of `net` (reached through pin `entry`): a pin of the end component closes a
    /// route; a series pin takes the walk across its part to the other pad's net.
    fn run(&mut self, net: NetId, entry: Pin) {
        let Some(pins) = self.net_pins.get(&net) else { return };
        for &q in pins {
            if q == entry || q == self.start {
                continue;
            }
            if q.0 == self.end_fi {
                if !self.out.contains(&(self.start, q)) {
                    self.out.push((self.start, q));
                }
                continue;
            }
            if !is_series(self.pcb, q.0) || self.parts.contains(&q.0) || self.parts.len() >= MAX_SERIES_PARTS {
                continue;
            }
            let other = (q.0, 1 - q.1);
            let onet = pin_net(self.pcb, other);
            if onet.is_none() {
                continue;
            }
            self.parts.push(q.0);
            self.run(onet, other);
            self.parts.pop();
        }
    }
}

/// Creates xSignals between two components: one for every pin pair joined by a chain of two-pin
/// series parts (or by a shared net). Pairs already defined are skipped. Returns the new names.
pub fn create_xsignals(pcb: &mut Pcb, a: &str, b: &str) -> Result<Vec<String>, String> {
    let ai = footprint_index(pcb, a).ok_or_else(|| format!("No component {a}"))?;
    let bi = footprint_index(pcb, b).ok_or_else(|| format!("No component {b}"))?;
    if ai == bi {
        return Err("the two components must be different".into());
    }
    let mut net_pins: HashMap<NetId, Vec<Pin>> = HashMap::new();
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pd) in def.pads.iter().enumerate() {
            let n = pcb.pad_net(f, &pd.number);
            if !n.is_none() {
                net_pins.entry(n).or_default().push((fi, pi));
            }
        }
    }
    let mut found: Vec<(Pin, Pin)> = vec![];
    let n_pads = pcb.def_of(&pcb.footprints[ai]).map_or(0, |d| d.pads.len());
    for pi in 0..n_pads {
        let start = (ai, pi);
        let net = pin_net(pcb, start);
        if net.is_none() {
            continue;
        }
        let mut w = Walk {
            pcb,
            net_pins: &net_pins,
            end_fi: bi,
            start,
            parts: vec![],
            out: vec![],
        };
        w.run(net, start);
        found.extend(w.out);
    }
    let mut names = vec![];
    for (s, t) in found {
        let (sd, sn) = pin_label(pcb, s);
        let (td, tn) = pin_label(pcb, t);
        let exists = pcb
            .xsignals
            .iter()
            .any(|x| x.from == (sd.clone(), sn.clone()) && x.to == (td.clone(), tn.clone()));
        if exists {
            continue;
        }
        let name = format!("{sd}.{sn}-{td}.{tn}");
        pcb.xsignals.push(XSignal {
            name: name.clone(),
            from: (sd, sn),
            to: (td, tn),
            group: String::new(),
        });
        names.push(name);
    }
    Ok(names)
}

/// A group member while the report is built: (kind, name, Ok((length, tolerance, position)) or
/// Err(reason)).
type Member = (&'static str, String, Result<(f64, Nm, Pt), String>);

/// One member of a length group, as reported.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupRow {
    pub group: String,
    pub member: String,
    /// "Net" or "xSignal".
    pub kind: &'static str,
    pub length_mm: f64,
    /// The group's target (its own, or the longest member when the group has 0).
    pub target_mm: f64,
    pub delta_mm: f64,
    pub tolerance_mm: f64,
    pub within: bool,
    /// Where to mark the member (a point of its copper or pin).
    pub at: Pt,
    /// Why the member has no length (an xSignal without a path), if so.
    pub error: Option<String>,
}

/// Every member of every length group: nets of the group and xSignals whose `group` is its name.
/// Tolerance is the MatchedLengths rule of the member's net.
pub fn group_report(pcb: &Pcb) -> Vec<GroupRow> {
    let mut out = vec![];
    for g in &pcb.length_groups {
        let mut members: Vec<Member> = vec![];
        for &id in &g.nets {
            let Some(net) = pcb.net(id) else { continue };
            let props = ObjectProps {
                net: Some(net.name.clone()),
                net_classes: net.all_classes().map(str::to_string).collect(),
                ..Default::default()
            };
            let tol = pcb.rules.matched_length(&props);
            let at = pcb
                .tracks
                .iter()
                .find(|t| t.net == id)
                .and_then(|t| t.points.first().copied())
                .unwrap_or([Nm::ZERO; 2]);
            members.push(("Net", net.name.clone(), Ok((length::net_length(pcb, id), tol, at))));
        }
        for xs in pcb.xsignals.iter().filter(|x| x.group == g.name) {
            let pin = find_pin(pcb, &xs.from.0, &xs.from.1).ok();
            let res = xsignal_path(pcb, xs).map(|p| {
                let net = pin.map_or(NetId::NONE, |x| pin_net(pcb, x));
                let props = ObjectProps {
                    net: pcb.net(net).map(|n| n.name.clone()),
                    net_classes: pcb.net(net).map_or_else(Vec::new, |n| n.all_classes().map(str::to_string).collect()),
                    ..Default::default()
                };
                let at = pin.and_then(|x| pin_pos(pcb, x)).unwrap_or([Nm::ZERO; 2]);
                (p.length_mm, pcb.rules.matched_length(&props), at)
            });
            members.push(("xSignal", xs.name.clone(), res));
        }
        let longest = members.iter().filter_map(|m| m.2.as_ref().ok().map(|x| x.0)).fold(0.0, f64::max);
        let target = if g.target_mm > 0.0 { g.target_mm } else { longest };
        for (kind, member, res) in members {
            let row = match res {
                Ok((len, tol, at)) => {
                    let delta = len - target;
                    GroupRow {
                        group: g.name.clone(),
                        member,
                        kind,
                        length_mm: len,
                        target_mm: target,
                        delta_mm: delta,
                        tolerance_mm: tol.mm64(),
                        within: delta.abs() <= tol.mm64() + 1e-9,
                        at,
                        error: None,
                    }
                }
                Err(e) => GroupRow {
                    group: g.name.clone(),
                    member,
                    kind,
                    length_mm: 0.0,
                    target_mm: target,
                    delta_mm: 0.0,
                    tolerance_mm: 0.0,
                    within: false,
                    at: [Nm::ZERO; 2],
                    error: Some(e),
                },
            };
            out.push(row);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::length::{self, TuneSpec, TuneStyle, TuneTarget};
    use crate::model::{Footprint, FootprintDef, LengthGroup, PadDef, PadLayers, PadShape, Track};
    use crate::units::Nm;

    /// Test coordinates are offset by 20 mm so that bumps stay on the default board (0..80 x 0..60).
    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x + 20.0), Nm::from_mm(y + 20.0)]
    }

    /// Footprint definition with square SMD pads (0.6 mm) at the given positions.
    fn def(name: &str, pads: &[(&str, f64, f64)]) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            pads: pads
                .iter()
                .map(|&(n, x, y)| PadDef {
                    number: n.into(),
                    // Relative to the footprint origin: no board offset.
                    pos: [Nm::from_mm(x), Nm::from_mm(y)],
                    size: [Nm::from_mm(0.6), Nm::from_mm(0.6)],
                    shape: PadShape::Rect,
                    layers: PadLayers::Top,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn place_fp(pcb: &mut Pcb, def_name: &str, des: &str, x: f64, y: f64, nets: &[(&str, NetId)]) {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: def_name.into(),
            designator: des.into(),
            comment: String::new(),
            pos: p(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: nets.iter().map(|&(n, id)| (n.to_string(), id)).collect(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    fn track(pcb: &mut Pcb, net: NetId, pts: &[(f64, f64)], width: f64) {
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(width),
            points: pts.iter().map(|&(x, y)| p(x, y)).collect(),
            net,
        });
    }

    /// U1.5 --A-- R3.1 R3.2 --B-- U2.7, with a 10 mm track on A and 15 mm on B (25 mm in all).
    fn chain_board() -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        let a = pcb.add_net("A", "Default");
        let b = pcb.add_net("B", "Default");
        pcb.fp_defs.insert("ONE".into(), def("ONE", &[("5", 0.0, 0.0)]));
        pcb.fp_defs.insert("ONE7".into(), def("ONE7", &[("7", 0.0, 0.0)]));
        pcb.fp_defs.insert("R2".into(), def("R2", &[("1", -1.0, 0.0), ("2", 1.0, 0.0)]));
        place_fp(&mut pcb, "ONE", "U1", 0.0, 0.0, &[("5", a)]);
        place_fp(&mut pcb, "R2", "R3", 11.0, 0.0, &[("1", a), ("2", b)]);
        place_fp(&mut pcb, "ONE7", "U2", 27.0, 0.0, &[("7", b)]);
        track(&mut pcb, a, &[(0.0, 0.0), (10.0, 0.0)], 0.2);
        track(&mut pcb, b, &[(12.0, 0.0), (27.0, 0.0)], 0.2);
        (pcb, a, b)
    }

    fn spec(style: TuneStyle, amp: f64, spacing: f64, radius: f64) -> TuneSpec {
        TuneSpec {
            style,
            amplitude: Nm::from_mm(amp),
            spacing: Nm::from_mm(spacing),
            min_radius: Nm::from_mm(radius),
        }
    }

    fn drc_clearance(pcb: &Pcb) -> usize {
        crate::drc::run(
            pcb,
            &crate::drc::DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        )
        .len()
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn xsignal_runs_through_a_series_resistor() {
        let (pcb, _, _) = chain_board();
        let xp = path_between(&pcb, ("U1", "5"), ("U2", "7")).expect("path");
        assert!(close(xp.length_mm, 25.0, 1e-6), "length {}", xp.length_mm);
        assert_eq!(xp.parts, vec!["R3".to_string()]);
        assert_eq!(xp.segments.len(), 2);
        assert_eq!(xp.vias, 0);
    }

    #[test]
    fn stubs_to_other_copper_are_not_on_the_path() {
        let (mut pcb, a, _) = chain_board();
        // A stub off the middle of net A, dead-ended: it is not on the way from U1.5 to U2.7.
        track(&mut pcb, a, &[(5.0, 0.0), (5.0, 4.0)], 0.2);
        let xp = path_between(&pcb, ("U1", "5"), ("U2", "7")).expect("path");
        assert!(close(xp.length_mm, 25.0, 1e-6), "stub counted: {}", xp.length_mm);
        // A pad of an IC in the middle of the path is not crossed (the route ends there).
        assert!(path_between(&pcb, ("U1", "5"), ("R3", "2")).is_ok());
    }

    #[test]
    fn create_xsignals_finds_the_chain_once() {
        let (mut pcb, _, _) = chain_board();
        let names = create_xsignals(&mut pcb, "U1", "U2").expect("create");
        assert_eq!(names, vec!["U1.5-U2.7".to_string()]);
        assert_eq!(pcb.xsignals[0].from, ("U1".to_string(), "5".to_string()));
        assert_eq!(pcb.xsignals[0].to, ("U2".to_string(), "7".to_string()));
        assert!(create_xsignals(&mut pcb, "U1", "U2").expect("again").is_empty());
        assert_eq!(pcb.xsignals.len(), 1);
    }

    #[test]
    fn group_report_mixes_nets_and_xsignals() {
        let (mut pcb, a, _) = chain_board();
        create_xsignals(&mut pcb, "U1", "U2").unwrap();
        pcb.xsignals[0].group = "DDR".into();
        pcb.length_groups.push(LengthGroup {
            name: "DDR".into(),
            nets: vec![a],
            target_mm: 0.0,
        });
        let rows = group_report(&pcb);
        assert_eq!(rows.len(), 2, "{rows:?}");
        let xs = rows.iter().find(|r| r.kind == "xSignal").unwrap();
        let net = rows.iter().find(|r| r.kind == "Net").unwrap();
        assert!(close(xs.length_mm, 25.0, 1e-6) && xs.within, "{xs:?}");
        assert!(close(xs.target_mm, 25.0, 1e-6));
        assert!(close(net.length_mm, 10.0, 1e-6) && !net.within, "{net:?}");
        assert!(close(net.delta_mm, -15.0, 1e-6));
        // A target of its own overrides the longest member.
        pcb.length_groups[0].target_mm = 10.0;
        let rows = group_report(&pcb);
        assert!(rows.iter().find(|r| r.kind == "Net").unwrap().within);
        assert!(!rows.iter().find(|r| r.kind == "xSignal").unwrap().within);
    }

    #[test]
    fn net_is_tuned_to_target_without_clearance_errors() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        let m = pcb.add_net("M", "Default");
        track(&mut pcb, n, &[(0.0, 0.0), (30.0, 0.0)], 0.2);
        // 2 mm away: an accordion alternates sides, so its 0.9 mm bumps need that room.
        track(&mut pcb, m, &[(0.0, 2.0), (30.0, 2.0)], 0.2);
        let before = drc_clearance(&pcb);
        let out = length::tune_to(&mut pcb, TuneTarget::Net(n), 36.0, &spec(TuneStyle::Accordion, 1.0, 0.4, 0.0)).expect("tune");
        assert!(close(out.lengths[0].1, 36.0, 0.05), "{out:?}");
        assert!(close(length::net_length(&pcb, n), 36.0, 0.05));
        assert!(out.placed >= 1);
        assert_eq!(drc_clearance(&pcb), before, "tuning added clearance errors");
    }

    #[test]
    fn every_style_and_a_rounded_radius_reach_the_target() {
        for (style, radius) in [
            (TuneStyle::Accordion, 0.0),
            (TuneStyle::Trombone, 0.0),
            (TuneStyle::Sawtooth, 0.0),
            (TuneStyle::Accordion, 0.2),
        ] {
            let mut pcb = Pcb::default();
            let n = pcb.add_net("N", "Default");
            track(&mut pcb, n, &[(0.0, 0.0), (40.0, 0.0), (40.0, 10.0)], 0.2);
            // The track is 50 mm long; the target adds 5.3 mm.
            let out =
                length::tune_to(&mut pcb, TuneTarget::Net(n), 55.3, &spec(style, 1.2, 0.5, radius)).unwrap_or_else(|e| panic!("{style:?} r{radius}: {e}"));
            assert!(close(out.lengths[0].1, 55.3, 0.05), "{style:?} r{radius}: {out:?}");
        }
    }

    #[test]
    fn xsignal_is_tuned_through_the_series_part() {
        let (mut pcb, _, _) = chain_board();
        create_xsignals(&mut pcb, "U1", "U2").unwrap();
        let out = length::tune_to(&mut pcb, TuneTarget::XSignal(0), 30.0, &spec(TuneStyle::Accordion, 2.0, 0.4, 0.0)).expect("tune");
        let xp = path_between(&pcb, ("U1", "5"), ("U2", "7")).unwrap();
        assert!(close(xp.length_mm, 30.0, 0.05), "{}", xp.length_mm);
        assert!(close(out.lengths[0].1, xp.length_mm, 1e-9));
        assert_eq!(xp.parts, vec!["R3".to_string()]);
    }

    #[test]
    fn tuning_that_does_not_fit_changes_nothing() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        track(&mut pcb, n, &[(0.0, 0.0), (5.0, 0.0)], 0.2);
        let saved = pcb.tracks.clone();
        assert!(length::tune_to(&mut pcb, TuneTarget::Net(n), 80.0, &spec(TuneStyle::Accordion, 1.0, 0.4, 0.0)).is_err());
        assert_eq!(pcb.tracks[0].points, saved[0].points);
        assert!(
            length::tune_to(&mut pcb, TuneTarget::Net(n), 2.0, &spec(TuneStyle::Accordion, 1.0, 0.4, 0.0)).is_err(),
            "already longer"
        );
    }

    #[test]
    fn pair_is_tuned_together_and_stays_coupled() {
        let mut pcb = Pcb::default();
        let pn = pcb.add_net("P", "Default");
        let nn = pcb.add_net("N", "Default");
        // Width 0.2 and gap 0.2: the nominal 0.4 mm centre spacing, the gap exactly the clearance.
        track(&mut pcb, pn, &[(0.0, 0.0), (30.0, 0.0)], 0.2);
        track(&mut pcb, nn, &[(0.0, 0.4), (30.0, 0.4)], 0.2);
        length::add_diff_pair(&mut pcb, "D", "P", "N").unwrap();
        // Bump tops are 1.0 mm: narrower tops than the 0.4 mm gap fold over when offset to the second leg.
        let out = length::tune_to(&mut pcb, TuneTarget::Pair(0), 35.0, &spec(TuneStyle::Accordion, 2.0, 1.0, 0.0)).expect("pair");
        for (name, len) in &out.lengths {
            assert!(close(*len, 35.0, 0.05), "{name} {len}");
        }
        let rep = length::diff_pair_report(&pcb);
        assert!(rep[0].3 < 0.5, "legs drifted apart: uncoupled {}", rep[0].3);
    }

    #[test]
    fn pair_skew_is_compensated_on_the_shorter_leg() {
        let mut pcb = Pcb::default();
        let pn = pcb.add_net("P", "Default");
        let nn = pcb.add_net("N", "Default");
        track(&mut pcb, pn, &[(0.0, 0.0), (30.0, 0.0)], 0.2);
        track(&mut pcb, nn, &[(0.0, 0.4), (28.0, 0.4)], 0.2);
        length::add_diff_pair(&mut pcb, "D", "P", "N").unwrap();
        let out = length::tune_to(&mut pcb, TuneTarget::Pair(0), 33.0, &spec(TuneStyle::Accordion, 2.0, 1.0, 0.0)).expect("pair");
        for (name, len) in &out.lengths {
            assert!(close(*len, 33.0, 0.05), "{name} {len}");
        }
        assert!(close(length::net_length(&pcb, pn), 33.0, 0.05));
        assert!(close(length::net_length(&pcb, nn), 33.0, 0.05));
    }
}
