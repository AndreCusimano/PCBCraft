//! Copper connectivity of a board: which objects touch, which net each cluster
//! carries, the ratsnest (shortest missing connections) and shorts.
//!
//! Geometry works in f64 millimetres. Every copper item becomes one or more shapes (a capsule for
//! segments, vias and round or oval pads, a polygon for rectangular pads, fills and regions, a chain
//! of capsules for arcs). Shapes that share a copper layer and overlap join their items.

use crate::board::conn_planes;
use crate::board::conn_pours;
use crate::model::{BoardItem, Footprint, Layer, NetId, PadDef, PadLayers, PadShape, Pcb};
use crate::units::{Nm, Pt};
use rstar::primitives::{GeomWithData, Rectangle};
use rstar::{RTree, AABB};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// A set of copper objects that touch each other (on a shared layer, or through a via / through-hole pad).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Cluster {
    pub items: Vec<BoardItem>,
    /// Nets of the items in the cluster (more than one = short circuit).
    pub nets: Vec<NetId>,
    /// The pour islands of the cluster, as (pour index, island index) (see `conn_pours`).
    #[serde(default)]
    pub islands: Vec<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Connectivity {
    pub clusters: Vec<Cluster>,
}

/// One missing connection, between the nearest points of two clusters of the same net.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RatLine {
    pub net: NetId,
    pub a: Pt,
    pub b: Pt,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Short {
    pub nets: (NetId, NetId),
    pub a: BoardItem,
    pub b: BoardItem,
    /// A point where the two touch.
    pub at: Pt,
}

/// Groups the copper objects of `pcb` into clusters. Two objects touch when their copper shapes
/// overlap on a common copper layer; vias and through-hole pads are on every copper layer.
pub fn analyze(pcb: &Pcb) -> Connectivity {
    analyze_areas(pcb, &conn_planes::areas(pcb))
}

/// `analyze` with the plane copper given (`conn_planes::areas`); tests use fake planes this way.
pub fn analyze_areas(pcb: &Pcb, areas: &[(Layer, NetId, crate::board::geom2d::Shape)]) -> Connectivity {
    let s = scan_with(pcb, areas);
    let mut index: HashMap<usize, usize> = HashMap::new();
    let mut clusters: Vec<Cluster> = vec![];
    for (i, &item) in s.items.iter().enumerate() {
        let ci = *index.entry(s.root[i]).or_insert_with(|| {
            clusters.push(Cluster::default());
            clusters.len() - 1
        });
        let net = s.nets[i];
        let c = &mut clusters[ci];
        if let Some(&isl) = s.islands.get(&i) {
            c.islands.push(isl);
        }
        // A pour has one item per island: it is listed once in a cluster.
        if matches!(item, BoardItem::Pour(_)) && c.items.contains(&item) {
            continue;
        }
        c.items.push(item);
        if !net.is_none() && !c.nets.contains(&net) {
            c.nets.push(net);
        }
    }
    for c in &mut clusters {
        c.nets.sort();
    }
    Connectivity { clusters }
}

/// Ratsnest: for every net, a minimum spanning tree between its clusters (and its unconnected pads),
/// using the nearest pair of points between clusters.
pub fn ratsnest(pcb: &Pcb, conn: &Connectivity) -> Vec<RatLine> {
    // One node per cluster that carries the net, holding the anchor points of its items on that net.
    let mut nodes: BTreeMap<NetId, Vec<Vec<P>>> = BTreeMap::new();
    let islands = conn_pours::by_key(pcb);
    for c in &conn.clusters {
        // Dead copper (pour islands touching nothing) is no connection, so it is no node.
        if conn_pours::is_dead(c) {
            continue;
        }
        let mut by_net: BTreeMap<NetId, Vec<P>> = BTreeMap::new();
        for &item in &c.items {
            let net = item_net(pcb, item);
            if !net.is_none() {
                by_net.entry(net).or_default().extend(item_anchors(pcb, item));
            }
        }
        // Pour islands: their outline corners, on the pour's net.
        for key in &c.islands {
            if let Some(isl) = islands.get(key).filter(|i| !i.net.is_none()) {
                by_net.entry(isl.net).or_default().extend(conn_pours::anchors_mm(isl));
            }
        }
        for (net, pts) in by_net {
            nodes.entry(net).or_default().push(pts);
        }
    }

    let mut out = vec![];
    for (net, mut nd) in nodes {
        nd.retain(|pts| !pts.is_empty());
        let k = nd.len();
        if k < 2 {
            continue;
        }
        // Every pair of nodes, weighted by the nearest pair of anchor points; Kruskal keeps k - 1.
        let mut edges: Vec<(f64, usize, usize, P, P)> = Vec::with_capacity(k * (k - 1) / 2);
        for i in 0..k {
            for j in i + 1..k {
                let mut best = (f64::INFINITY, [0.0; 2], [0.0; 2]);
                for &p in &nd[i] {
                    for &q in &nd[j] {
                        let d = dist(p, q);
                        if d < best.0 {
                            best = (d, p, q);
                        }
                    }
                }
                edges.push((best.0, i, j, best.1, best.2));
            }
        }
        edges.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
        let mut dsu = Dsu::new(k);
        let mut taken = 0;
        for (_, i, j, p, q) in edges {
            if taken + 1 == k {
                break;
            }
            if dsu.union(i, j) {
                taken += 1;
                out.push(RatLine { net, a: to_pt(p), b: to_pt(q) });
            }
        }
    }
    out
}

/// Nets with more than one cluster (not fully routed), with the number of missing connections.
pub fn unrouted(pcb: &Pcb, conn: &Connectivity) -> Vec<(NetId, usize)> {
    let _ = pcb;
    let mut count: BTreeMap<NetId, usize> = BTreeMap::new();
    for c in conn.clusters.iter().filter(|c| !conn_pours::is_dead(c)) {
        for &net in &c.nets {
            *count.entry(net).or_default() += 1;
        }
    }
    count.into_iter().filter(|&(_, n)| n > 1).map(|(net, n)| (net, n - 1)).collect()
}

/// Copper of different nets touching.
pub fn shorts(pcb: &Pcb, conn: &Connectivity) -> Vec<Short> {
    let _ = conn;
    let Scan { items, nets, pairs, .. } = scan(pcb);
    pairs
        .into_iter()
        .map(|(i, j, at)| Short {
            nets: (nets[i], nets[j]),
            a: items[i],
            b: items[j],
            at: to_pt(at),
        })
        .collect()
}

/// Ratsnest kept between frames. The lines are recomputed only when the board's edit counter
/// (`PcbState::edit_gen`) changes; the counter is bumped by every edit, so a frame costs one
/// comparison instead of a hash of the whole board. There is no hash fallback: a board changed
/// without a bump keeps its old lines until the next bump.
#[derive(Clone, Debug, Default)]
pub struct RatsnestCache {
    key: Option<u64>,
    lines: Vec<RatLine>,
}

impl RatsnestCache {
    /// The lines as last computed by `lines` (empty before the first call).
    pub fn cached(&self) -> &[RatLine] {
        &self.lines
    }

    /// The lines for `pcb` at edit counter `gen`: recomputed when `gen` differs from the last call.
    pub fn lines(&mut self, pcb: &Pcb, gen: u64) -> &[RatLine] {
        if self.key != Some(gen) {
            let conn = analyze(pcb);
            self.lines = ratsnest(pcb, &conn);
            self.key = Some(gen);
        }
        &self.lines
    }
}

// ---------------------------------------------------------------- geometry (millimetres)

type P = [f64; 2];

/// Overlap tolerance in millimetres (1 nm).
const EPS: f64 = 1e-6;
/// Largest angle between the chords that sample an arc.
const ARC_STEP_DEG: f64 = 5.0;

fn mm(p: Pt) -> P {
    [p[0].mm64(), p[1].mm64()]
}

fn to_pt(p: P) -> Pt {
    [Nm::from_mm(p[0]), Nm::from_mm(p[1])]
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

fn dist(a: P, b: P) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

fn mid(a: P, b: P) -> P {
    scale(add(a, b), 0.5)
}

/// Cross product of (a - o) and (b - o): the side of `b` seen from `o` towards `a`.
fn cross(o: P, a: P, b: P) -> f64 {
    let (u, v) = (sub(a, o), sub(b, o));
    u[0] * v[1] - u[1] * v[0]
}

/// Turns `v` by `deg` degrees (counter-clockwise on paper, +x towards +y as in `rot_deg_v`).
fn rot_v(v: P, deg: f64) -> P {
    let (s, c) = deg.to_radians().sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c]
}

/// A footprint-local point in board millimetres: mirrored for the bottom side, turned, then moved.
fn fp_point(fp: &Footprint, v: P) -> P {
    let v = if fp.bottom { [-v[0], v[1]] } else { v };
    add(mm(fp.pos), rot_v(v, fp.rot_deg as f64))
}

fn bounds_of(pts: &[P]) -> (P, P) {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Closest point of segment a-b to p: (distance, point on the segment).
fn point_seg(p: P, a: P, b: P) -> (f64, P) {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = add(a, scale(ab, t));
    (dist(p, q), q)
}

/// Closest points of segments p1-q1 and p2-q2: (distance, point on the first, point on the second).
/// Crossing segments give distance 0 and the crossing point.
fn seg_seg(p1: P, q1: P, p2: P, q2: P) -> (f64, P, P) {
    let (d1, d2) = (cross(p2, q2, p1), cross(p2, q2, q1));
    let (d3, d4) = (cross(p1, q1, p2), cross(p1, q1, q2));
    if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
        let x = add(p1, scale(sub(q1, p1), d1 / (d1 - d2)));
        return (0.0, x, x);
    }
    // Touching or parallel: the nearest pair has an end point on the other segment.
    let mut best = (f64::INFINITY, p1, p2);
    for (p, a, b, swapped) in [(p1, p2, q2, false), (q1, p2, q2, false), (p2, p1, q1, true), (q2, p1, q1, true)] {
        let (d, c) = point_seg(p, a, b);
        if d < best.0 {
            best = if swapped { (d, c, p) } else { (d, p, c) };
        }
    }
    best
}

/// Even-odd test of a point against a ring (the ring is closed implicitly).
fn in_ring(p: P, ring: &[P]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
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

fn in_poly(p: P, outer: &[P], holes: &[Vec<P>]) -> bool {
    in_ring(p, outer) && !holes.iter().any(|h| in_ring(p, h))
}

fn edges(ring: &[P]) -> impl Iterator<Item = (P, P)> + '_ {
    (0..ring.len()).map(move |i| (ring[i], ring[(i + 1) % ring.len()]))
}

/// Gap between two shapes, 0 when they overlap, with a point of contact (or the nearest point).
fn gap(a: &Geo, b: &Geo) -> (f64, P) {
    match (a, b) {
        (Geo::Cap { a: a1, b: b1, r: r1 }, Geo::Cap { a: a2, b: b2, r: r2 }) => {
            let (d, p, q) = seg_seg(*a1, *b1, *a2, *b2);
            ((d - r1 - r2).max(0.0), mid(p, q))
        }
        (Geo::Cap { .. }, Geo::Poly { .. }) => cap_poly(a, b),
        (Geo::Poly { .. }, Geo::Cap { .. }) => cap_poly(b, a),
        (Geo::Poly { outer: oa, holes: ha }, Geo::Poly { outer: ob, holes: hb }) => {
            for &v in oa {
                if in_poly(v, ob, hb) {
                    return (0.0, v);
                }
            }
            for &v in ob {
                if in_poly(v, oa, ha) {
                    return (0.0, v);
                }
            }
            let mut best = (f64::INFINITY, [0.0; 2]);
            for ra in std::iter::once(oa.as_slice()).chain(ha.iter().map(Vec::as_slice)) {
                for rb in std::iter::once(ob.as_slice()).chain(hb.iter().map(Vec::as_slice)) {
                    for (a1, b1) in edges(ra) {
                        for (a2, b2) in edges(rb) {
                            let (d, p, q) = seg_seg(a1, b1, a2, b2);
                            if d < best.0 {
                                best = (d, mid(p, q));
                            }
                        }
                    }
                }
            }
            (best.0, best.1)
        }
    }
}

/// Capsule against polygon (`cap` is a `Geo::Cap`, `poly` a `Geo::Poly`).
fn cap_poly(cap: &Geo, poly: &Geo) -> (f64, P) {
    let (Geo::Cap { a, b, r }, Geo::Poly { outer, holes }) = (cap, poly) else {
        return (f64::INFINITY, [0.0; 2]);
    };
    for end in [*a, *b] {
        if in_poly(end, outer, holes) {
            return (0.0, end);
        }
    }
    let mut best = (f64::INFINITY, [0.0; 2]);
    for ring in std::iter::once(outer.as_slice()).chain(holes.iter().map(Vec::as_slice)) {
        for (u, v) in edges(ring) {
            let (d, p, q) = seg_seg(*a, *b, u, v);
            if d - r < best.0 {
                best = (d - r, mid(p, q));
            }
        }
    }
    (best.0.max(0.0), best.1)
}

/// The outline of one shape on a copper layer.
#[derive(Clone, Debug)]
enum Geo {
    /// Segment a-b grown by radius r (a disc when a == b).
    Cap { a: P, b: P, r: f64 },
    /// Filled polygon with cutouts; the rings are in millimetres.
    Poly { outer: Vec<P>, holes: Vec<Vec<P>> },
}

impl Geo {
    fn bounds(&self) -> (P, P) {
        match self {
            Geo::Cap { a, b, r } => {
                let (lo, hi) = bounds_of(&[*a, *b]);
                ([lo[0] - r, lo[1] - r], [hi[0] + r, hi[1] + r])
            }
            Geo::Poly { outer, .. } => bounds_of(outer),
        }
    }
}

/// One piece of copper: an item index into `Scan::items`, the layer it is on, and its outline.
struct Shape {
    item: usize,
    layer: Layer,
    geo: Geo,
    min: P,
    max: P,
}

// ---------------------------------------------------------------- building the shapes

/// Copper layers of the stackup, top to bottom (Top and Bottom when the stackup has none).
fn copper_layers(pcb: &Pcb) -> Vec<Layer> {
    let c = pcb.stackup.copper_layers();
    if c.is_empty() {
        vec![Layer::Top, Layer::Bottom]
    } else {
        c
    }
}

/// Footprint-local outline of a pad, in board millimetres.
fn pad_geo(fp: &Footprint, pad: &PadDef) -> Geo {
    let c = mm(pad.pos);
    let (w, h) = (pad.size[0].mm64(), pad.size[1].mm64());
    let rot = pad.rot_deg as f64;
    match pad.shape {
        PadShape::Round => {
            let p = fp_point(fp, c);
            Geo::Cap { a: p, b: p, r: w / 2.0 }
        }
        PadShape::Slot => {
            // A stadium: the round ends sit on the long axis of the pad.
            let (axis, half, r) = if w >= h {
                (rot_v([1.0, 0.0], rot), (w - h) / 2.0, h / 2.0)
            } else {
                (rot_v([0.0, 1.0], rot), (h - w) / 2.0, w / 2.0)
            };
            Geo::Cap {
                a: fp_point(fp, add(c, scale(axis, -half))),
                b: fp_point(fp, add(c, scale(axis, half))),
                r,
            }
        }
        PadShape::Rect | PadShape::Custom => {
            let corners = [[-w / 2.0, -h / 2.0], [w / 2.0, -h / 2.0], [w / 2.0, h / 2.0], [-w / 2.0, h / 2.0]];
            let outline = crate::board::geom2d::fillet_polygon(&corners, pad.corner_radius.mm64());
            Geo::Poly {
                outer: outline.iter().map(|&q| fp_point(fp, add(c, rot_v(q, rot)))).collect(),
                holes: vec![],
            }
        }
    }
}

/// Corners of a fill (before its rotation about its centre), in board millimetres.
fn fill_corners(min: Pt, max: Pt, rot_deg: f32) -> Vec<P> {
    let (lo, hi) = (mm(min), mm(max));
    let c = scale(add(lo, hi), 0.5);
    let h = scale(sub(hi, lo), 0.5);
    [[-h[0], -h[1]], [h[0], -h[1]], [h[0], h[1]], [-h[0], h[1]]]
        .iter()
        .map(|&q| add(c, rot_v(q, rot_deg as f64)))
        .collect()
}

/// Points of an arc on its circle, from the start angle to the end angle.
fn arc_points(center: Pt, radius: Nm, start_deg: f32, end_deg: f32) -> Vec<P> {
    let (c, r) = (mm(center), radius.mm64());
    let sweep = (end_deg - start_deg).max(0.0) as f64;
    let n = ((sweep / ARC_STEP_DEG).ceil() as usize).max(1);
    (0..=n)
        .map(|k| {
            let a = (start_deg as f64 + sweep * k as f64 / n as f64).to_radians();
            add(c, [r * a.cos(), r * a.sin()])
        })
        .collect()
}

/// Adds an item with its shapes. The item is kept even when it has no shape (it is then alone).
fn push_item(items: &mut Vec<BoardItem>, shapes: &mut Vec<Shape>, item: BoardItem, parts: Vec<(Layer, Geo)>) {
    let idx = items.len();
    items.push(item);
    for (layer, geo) in parts {
        let (min, max) = geo.bounds();
        shapes.push(Shape {
            item: idx,
            layer,
            geo,
            min,
            max,
        });
    }
}

/// Every copper item of the board, in a fixed order (pads, tracks, vias, arcs, fills, regions), and its shapes.
/// Item index -> (pour index, island index), for the pour islands.
type IslandIds = HashMap<usize, (usize, usize)>;

fn collect(pcb: &Pcb) -> (Vec<BoardItem>, Vec<Shape>, IslandIds) {
    let copper = copper_layers(pcb);
    let (mut items, mut shapes) = (vec![], vec![]);
    // Item index -> (pour index, island index), for the pour islands.
    let mut island_of: HashMap<usize, (usize, usize)> = HashMap::new();

    for (fi, fp) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(fp) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            let layers = match pad.layers {
                PadLayers::Top => vec![if fp.bottom { Layer::Bottom } else { Layer::Top }],
                PadLayers::Bottom => vec![if fp.bottom { Layer::Top } else { Layer::Bottom }],
                PadLayers::Through => copper.clone(),
            };
            let geo = pad_geo(fp, pad);
            let parts = layers.into_iter().map(|l| (l, geo.clone())).collect();
            push_item(&mut items, &mut shapes, BoardItem::Pad { fp: fi, pad: pi }, parts);
        }
    }

    for (ti, t) in pcb.tracks.iter().enumerate() {
        if !copper.contains(&t.layer) {
            continue;
        }
        let pts: Vec<P> = t.points.iter().map(|&q| mm(q)).collect();
        let r = t.width.mm64() / 2.0;
        if pts.len() == 1 {
            push_item(
                &mut items,
                &mut shapes,
                BoardItem::TrackSeg { track: ti, seg: 0 },
                vec![(t.layer, Geo::Cap { a: pts[0], b: pts[0], r })],
            );
        }
        for (si, w) in pts.windows(2).enumerate() {
            let geo = Geo::Cap { a: w[0], b: w[1], r };
            push_item(&mut items, &mut shapes, BoardItem::TrackSeg { track: ti, seg: si }, vec![(t.layer, geo)]);
        }
    }

    for (vi, v) in pcb.vias.iter().enumerate() {
        let p = mm(v.pos);
        // A via touches the copper of its span only (a blind via does not reach the far side).
        let parts = copper
            .iter()
            .filter(|&&l| super::hdi::via_on(pcb, v, l))
            .map(|&l| {
                (
                    l,
                    Geo::Cap {
                        a: p,
                        b: p,
                        r: v.dia.mm64() / 2.0,
                    },
                )
            })
            .collect();
        push_item(&mut items, &mut shapes, BoardItem::Via(vi), parts);
    }

    for (ai, a) in pcb.arcs.iter().enumerate() {
        if !copper.contains(&a.layer) {
            continue;
        }
        let pts = arc_points(a.center, a.radius, a.start_deg, a.end_deg);
        let r = a.width.mm64() / 2.0;
        let parts = pts.windows(2).map(|w| (a.layer, Geo::Cap { a: w[0], b: w[1], r })).collect();
        push_item(&mut items, &mut shapes, BoardItem::Arc(ai), parts);
    }

    for (fi, f) in pcb.fills.iter().enumerate() {
        if !copper.contains(&f.layer) {
            continue;
        }
        let outer = fill_corners(f.min, f.max, f.rot_deg);
        push_item(
            &mut items,
            &mut shapes,
            BoardItem::Fill(fi),
            vec![(f.layer, Geo::Poly { outer, holes: vec![] })],
        );
    }

    // Each filled island of a pour is an item of its own (see `conn_pours`), so islands that do not touch stay apart.
    for isl in conn_pours::islands(pcb) {
        if !copper.contains(&isl.layer) {
            continue;
        }
        let geo = Geo::Poly {
            outer: isl.outer.iter().map(|&x| mm(x)).collect(),
            holes: isl.holes.iter().map(|h| h.iter().map(|&x| mm(x)).collect()).collect(),
        };
        island_of.insert(items.len(), (isl.pour, isl.index));
        push_item(&mut items, &mut shapes, BoardItem::Pour(isl.pour), vec![(isl.layer, geo)]);
    }

    for (ri, r) in pcb.regions.iter().enumerate() {
        if !copper.contains(&r.layer) {
            continue;
        }
        let geo = match r.outline.len() {
            0 => None,
            1 | 2 => {
                let pts: Vec<P> = r.outline.iter().map(|&q| mm(q)).collect();
                let b = *pts.last().unwrap_or(&[0.0; 2]);
                Some(Geo::Cap { a: pts[0], b, r: 0.0 })
            }
            _ => Some(Geo::Poly {
                outer: r.outline.iter().map(|&q| mm(q)).collect(),
                holes: r.cutouts.iter().filter(|h| h.len() >= 3).map(|h| h.iter().map(|&q| mm(q)).collect()).collect(),
            }),
        };
        let parts = geo.map(|g| (r.layer, g)).into_iter().collect();
        push_item(&mut items, &mut shapes, BoardItem::Region(ri), parts);
    }

    (items, shapes, island_of)
}

/// Net of a copper item (`NetId::NONE` for none, or for an item that is not copper).
fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    let none = NetId::NONE;
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(none, |p| pcb.pad_net(f, &p.number)),
            None => none,
        },
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(none, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(none, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(none, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(none, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(none, |r| r.net),
        BoardItem::Pour(i) => pcb.pours.get(i).map_or(none, |p| p.net),
        _ => none,
    }
}

/// Points where other objects can connect to an item: pad centres, track and arc ends, via centres,
/// fill corners and region vertices (board millimetres).
fn item_anchors(pcb: &Pcb, item: BoardItem) -> Vec<P> {
    match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(vec![], |p| vec![fp_point(f, mm(p.pos))]),
            None => vec![],
        },
        BoardItem::TrackSeg { track, seg } => match pcb.tracks.get(track) {
            Some(t) => t.points.iter().skip(seg).take(2).map(|&q| mm(q)).collect(),
            None => vec![],
        },
        BoardItem::Via(i) => pcb.vias.get(i).map_or(vec![], |v| vec![mm(v.pos)]),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(vec![], |a| {
            let pts = arc_points(a.center, a.radius, a.start_deg, a.end_deg);
            vec![pts[0], pts[pts.len() - 1]]
        }),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(vec![], |f| fill_corners(f.min, f.max, f.rot_deg)),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(vec![], |r| r.outline.iter().map(|&q| mm(q)).collect()),
        _ => vec![],
    }
}

// ---------------------------------------------------------------- the scan

struct Dsu {
    parent: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Dsu {
        Dsu { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    /// Joins the sets of `a` and `b`; false when they were already one set. The lower index stays the root.
    fn union(&mut self, a: usize, b: usize) -> bool {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra == rb {
            return false;
        }
        let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
        self.parent[hi] = lo;
        true
    }
}

/// The result of the broad and narrow phases over one board.
struct Scan {
    items: Vec<BoardItem>,
    nets: Vec<NetId>,
    /// Per item, the representative of its cluster.
    root: Vec<usize>,
    /// Pairs of items of different nets that touch: (item, item, a point of contact), sorted.
    pairs: Vec<(usize, usize, P)>,
    /// Every pair of touching items (indices into `items`), in the order found.
    touch: Vec<(usize, usize)>,
    /// Item index -> (pour index, island index), for the pour islands.
    islands: HashMap<usize, (usize, usize)>,
}

fn scan(pcb: &Pcb) -> Scan {
    scan_with(pcb, &conn_planes::areas(pcb))
}

fn scan_with(pcb: &Pcb, areas: &[(Layer, NetId, crate::board::geom2d::Shape)]) -> Scan {
    let (items, shapes, islands) = collect(pcb);
    let nets: Vec<NetId> = items.iter().map(|&it| item_net(pcb, it)).collect();
    let mut dsu = Dsu::new(items.len());
    // Plane copper joins the items of its net that touch it (conn_planes).
    for (a, b) in conn_planes::joins(pcb, &items, &nets, areas) {
        dsu.union(a, b);
    }

    let tree = RTree::bulk_load(
        shapes
            .iter()
            .enumerate()
            .map(|(i, s)| GeomWithData::new(Rectangle::from_corners(s.min, s.max), i))
            .collect(),
    );
    let mut pairs: HashMap<(usize, usize), P> = HashMap::new();
    let mut touch: Vec<(usize, usize)> = vec![];
    for (i, s) in shapes.iter().enumerate() {
        let env = AABB::from_corners([s.min[0] - EPS, s.min[1] - EPS], [s.max[0] + EPS, s.max[1] + EPS]);
        for hit in tree.locate_in_envelope_intersecting(&env) {
            let j = hit.data;
            // Each pair is visited once, from its lower shape index.
            if j <= i {
                continue;
            }
            let t = &shapes[j];
            if t.layer != s.layer || t.item == s.item {
                continue;
            }
            let (d, at) = gap(&s.geo, &t.geo);
            if d > EPS {
                continue;
            }
            // Net-tie: touching pads of one tie group are not a connection nor a short (conn_ties).
            if super::conn_ties::exempt_pair(pcb, items[s.item], items[t.item]) {
                continue;
            }
            dsu.union(s.item, t.item);
            touch.push((s.item, t.item));
            let (na, nb) = (nets[s.item], nets[t.item]);
            if !na.is_none() && !nb.is_none() && na != nb {
                pairs.entry((s.item.min(t.item), s.item.max(t.item))).or_insert(at);
            }
        }
    }

    let root = (0..items.len()).map(|i| dsu.find(i)).collect();
    let mut pairs: Vec<(usize, usize, P)> = pairs.into_iter().map(|((a, b), p)| (a, b, p)).collect();
    pairs.sort_by_key(|&(a, b, _)| (a, b));
    Scan {
        items,
        nets,
        root,
        pairs,
        touch,
        islands,
    }
}

/// The copper items of `pcb` (as `analyze` lists them) and every pair of them that touches, as
/// indices into that list. Path walks over the copper use it.
pub fn contacts(pcb: &Pcb) -> (Vec<BoardItem>, Vec<(usize, usize)>) {
    let s = scan(pcb);
    (s.items, s.touch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, Track, Via};

    fn pad(num: &str, x: f64, y: f64, w: f64, h: f64, shape: PadShape, layers: PadLayers) -> PadDef {
        PadDef {
            number: num.into(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            size: [Nm::from_mm(w), Nm::from_mm(h)],
            shape,
            hole: Nm::ZERO,
            layers,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    fn def(name: &str, pads: Vec<PadDef>) -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: name.into(),
            description: String::new(),
            prefix: "U".into(),
            pads,
            graphics: vec![],
            courtyard: [[Nm::from_mm(-5.0), Nm::from_mm(-5.0)], [Nm::from_mm(5.0), Nm::from_mm(5.0)]],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        }
    }

    /// A board holding the footprint definition `name` (no footprint placed yet).
    fn board_with(name: &str, pads: Vec<PadDef>) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert(name.into(), def(name, pads));
        pcb
    }

    fn place(pcb: &mut Pcb, name: &str, x: f64, y: f64, rot_deg: f32, bottom: bool, nets: &[(&str, u32)]) -> usize {
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: name.into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg,
            bottom,
            component: String::new(),
            locked: false,
            pad_nets: nets.iter().map(|&(p, n)| (p.to_string(), NetId(n))).collect(),
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb.footprints.len() - 1
    }

    fn track(pcb: &mut Pcb, layer: Layer, width: f64, pts: &[(f64, f64)], net: u32) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: pts.iter().map(|&(x, y)| [Nm::from_mm(x), Nm::from_mm(y)]).collect(),
            net: NetId(net),
        });
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, dia: f64, net: u32) {
        pcb.vias.push(Via {
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            dia: Nm::from_mm(dia),
            hole: Nm::from_mm(0.3),
            net: NetId(net),
            ..Default::default()
        });
    }

    /// Board with footprint "P2" placed at the origin: 1 mm SMD pads (Top) "1" at x = -5 and "2" at x = 5.
    fn two_pads(net1: u32, net2: u32) -> Pcb {
        let mut pcb = board_with(
            "P2",
            vec![
                pad("1", -5.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top),
                pad("2", 5.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top),
            ],
        );
        place(&mut pcb, "P2", 0.0, 0.0, 0.0, false, &[("1", net1), ("2", net2)]);
        pcb
    }

    fn near(p: Pt, x: f64, y: f64) -> bool {
        (mm(p)[0] - x).abs() < 1e-5 && (mm(p)[1] - y).abs() < 1e-5
    }

    #[test]
    fn two_pads_joined_by_a_track_are_one_cluster() {
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (5.0, 0.0)], 1);
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 1);
        assert_eq!(conn.clusters[0].items.len(), 3);
        assert_eq!(conn.clusters[0].nets, vec![NetId(1)]);
        assert!(ratsnest(&pcb, &conn).is_empty());
        assert!(unrouted(&pcb, &conn).is_empty());
    }

    #[test]
    fn a_gap_is_two_clusters_and_one_rat_line() {
        let mut pcb = two_pads(1, 1);
        // The track stops at x = 2; the second pad starts at x = 4.5.
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (2.0, 0.0)], 1);
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 2);
        let rats = ratsnest(&pcb, &conn);
        assert_eq!(rats.len(), 1);
        assert_eq!(rats[0].net, NetId(1));
        assert!(near(rats[0].a, 2.0, 0.0), "a = {:?}", rats[0].a);
        assert!(near(rats[0].b, 5.0, 0.0), "b = {:?}", rats[0].b);
        assert_eq!(unrouted(&pcb, &conn), vec![(NetId(1), 1)]);
    }

    #[test]
    fn via_joins_top_and_bottom_tracks() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 1);
        track(&mut pcb, Layer::Bottom, 0.25, &[(5.0, 0.0), (10.0, 0.0)], 1);
        // Same spot, different copper layers: no contact without a via.
        assert_eq!(analyze(&pcb).clusters.len(), 2);
        via(&mut pcb, 5.0, 0.0, 0.6, 1);
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 1);
        assert_eq!(conn.clusters[0].items.len(), 3);
    }

    #[test]
    fn through_hole_pad_joins_layers() {
        let mut both = board_with("TH", vec![pad("1", 0.0, 0.0, 1.6, 1.6, PadShape::Round, PadLayers::Through)]);
        place(&mut both, "TH", 0.0, 0.0, 0.0, false, &[("1", 1)]);
        track(&mut both, Layer::Top, 0.25, &[(-3.0, 0.0), (0.0, 0.0)], 1);
        track(&mut both, Layer::Bottom, 0.25, &[(0.0, 0.0), (3.0, 0.0)], 1);
        assert_eq!(analyze(&both).clusters.len(), 1);

        // The same pad on Top only does not reach the bottom track.
        let mut top = board_with("TH", vec![pad("1", 0.0, 0.0, 1.6, 1.6, PadShape::Round, PadLayers::Top)]);
        place(&mut top, "TH", 0.0, 0.0, 0.0, false, &[("1", 1)]);
        track(&mut top, Layer::Top, 0.25, &[(-3.0, 0.0), (0.0, 0.0)], 1);
        track(&mut top, Layer::Bottom, 0.25, &[(0.0, 0.0), (3.0, 0.0)], 1);
        assert_eq!(analyze(&top).clusters.len(), 2);
    }

    #[test]
    fn smd_top_pad_does_not_touch_a_bottom_track() {
        let mut pcb = board_with("S", vec![pad("1", 0.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top)]);
        place(&mut pcb, "S", 0.0, 0.0, 0.0, false, &[]);
        track(&mut pcb, Layer::Bottom, 0.25, &[(-2.0, 0.0), (2.0, 0.0)], 0);
        assert_eq!(analyze(&pcb).clusters.len(), 2);

        // Mirrored to the bottom side, the same pad is on Bottom and does touch it.
        let mut flipped = board_with("S", vec![pad("1", 0.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top)]);
        place(&mut flipped, "S", 0.0, 0.0, 0.0, true, &[]);
        track(&mut flipped, Layer::Bottom, 0.25, &[(-2.0, 0.0), (2.0, 0.0)], 0);
        assert_eq!(analyze(&flipped).clusters.len(), 1);
    }

    #[test]
    fn rotated_rect_pad_overlap_follows_the_rotation() {
        // A 4 x 0.4 mm pad; a short track at (1, 1) lies on its axis only when the pad is turned 45 degrees.
        let track_at_diag = |pcb: &mut Pcb| track(pcb, Layer::Top, 0.1, &[(1.0, 1.0), (1.05, 1.0)], 0);
        let make = |pad_rot: f32, fp_rot: f32| {
            let mut p = pad("1", 0.0, 0.0, 4.0, 0.4, PadShape::Rect, PadLayers::Top);
            p.rot_deg = pad_rot;
            let mut pcb = board_with("R", vec![p]);
            place(&mut pcb, "R", 0.0, 0.0, fp_rot, false, &[]);
            track_at_diag(&mut pcb);
            analyze(&pcb).clusters.len()
        };
        assert_eq!(make(45.0, 0.0), 1, "pad turned 45 degrees");
        assert_eq!(make(0.0, 45.0), 1, "footprint turned 45 degrees");
        assert_eq!(make(0.0, 0.0), 2, "unturned pad");
    }

    #[test]
    fn touching_nets_make_a_short() {
        let mut pcb = two_pads(1, 2);
        // The net 1 track runs over the net 2 pad.
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (5.0, 0.0)], 1);
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 1);
        assert_eq!(conn.clusters[0].nets, vec![NetId(1), NetId(2)]);
        let found = shorts(&pcb, &conn);
        assert_eq!(found.len(), 1);
        let mut nets = [found[0].nets.0 .0, found[0].nets.1 .0];
        nets.sort();
        assert_eq!(nets, [1, 2]);
        // The contact is on the net 2 pad, between x = 4.5 and 5.5.
        assert!(mm(found[0].at)[0] > 4.4 && mm(found[0].at)[0] < 5.6, "at {:?}", found[0].at);
    }

    #[test]
    fn mst_of_four_pads_gives_three_lines() {
        let mut pcb = board_with("Q", vec![pad("1", 0.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top)]);
        for (x, y) in [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)] {
            place(&mut pcb, "Q", x, y, 0.0, false, &[("1", 1)]);
        }
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 4);
        let rats = ratsnest(&pcb, &conn);
        assert_eq!(rats.len(), 3);
        // The minimum spanning tree of a square uses three of its sides.
        let total: f64 = rats.iter().map(|r| dist(mm(r.a), mm(r.b))).sum();
        assert!((total - 30.0).abs() < 1e-4, "total {total}");
        assert_eq!(unrouted(&pcb, &conn), vec![(NetId(1), 3)]);
    }

    #[test]
    fn fill_and_region_join_what_they_cover() {
        let mut pcb = Pcb::default();
        pcb.fills.push(crate::model::Fill {
            locked: false,
            layer: Layer::Top,
            net: NetId(1),
            min: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            max: [Nm::from_mm(4.0), Nm::from_mm(4.0)],
            rot_deg: 0.0,
        });
        track(&mut pcb, Layer::Top, 0.25, &[(2.0, 2.0), (8.0, 2.0)], 1);
        assert_eq!(analyze(&pcb).clusters.len(), 1);

        // A square region with a square hole: a via in the hole does not touch it, one in the copper does.
        let pt = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        let mut reg = Pcb::default();
        reg.regions.push(crate::model::Region {
            locked: false,
            layer: Layer::Top,
            net: NetId(1),
            outline: vec![pt(10.0, 0.0), pt(20.0, 0.0), pt(20.0, 10.0), pt(10.0, 10.0)],
            cutouts: vec![vec![pt(12.0, 2.0), pt(18.0, 2.0), pt(18.0, 8.0), pt(12.0, 8.0)]],
            generated: None,
        });
        via(&mut reg, 15.0, 5.0, 0.6, 1);
        assert_eq!(analyze(&reg).clusters.len(), 2);
        let mut reg2 = reg.clone();
        reg2.vias[0].pos = [Nm::from_mm(11.0), Nm::from_mm(5.0)];
        assert_eq!(analyze(&reg2).clusters.len(), 1);
    }

    #[test]
    fn arc_ends_connect_to_tracks() {
        let mut pcb = Pcb::default();
        pcb.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId(1),
            center: [Nm::ZERO, Nm::ZERO],
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: Nm::from_mm(0.5),
        });
        // Its end is at (0, 5).
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 5.0), (0.0, 8.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, -1.0), (0.0, -3.0)], 1);
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 2);
        assert_eq!(conn.clusters[0].items.len(), 2);
    }

    #[test]
    fn many_tracks_are_analysed_without_a_quadratic_blow_up() {
        // 500 parallel tracks 0.5 mm apart: no contacts, so 500 clusters and no ratsnest.
        let mut pcb = Pcb::default();
        for i in 0..500 {
            let y = i as f64 * 0.5;
            track(&mut pcb, Layer::Top, 0.2, &[(0.0, y), (10.0, y)], 0);
        }
        let conn = analyze(&pcb);
        assert_eq!(conn.clusters.len(), 500);
        assert!(ratsnest(&pcb, &conn).is_empty());
    }

    #[test]
    fn cache_returns_the_same_lines_until_the_edit_counter_changes() {
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (2.0, 0.0)], 1);
        let mut cache = RatsnestCache::default();
        assert_eq!(cache.lines(&pcb, 0).len(), 1);
        assert_eq!(cache.lines(&pcb, 0).len(), 1);
        // Moving the end onto the second pad joins it, but the counter did not change: the cache holds.
        pcb.tracks[0].points[1] = [Nm::from_mm(5.0), Nm::ZERO];
        assert_eq!(cache.lines(&pcb, 0).len(), 1);
        // An edit bumps the counter: the lines are recomputed, and no line is left.
        assert!(cache.lines(&pcb, 1).is_empty());
    }

    #[test]
    fn net_tie_pads_touching_on_two_nets_are_no_short_and_stay_separate() {
        // A net-tie "NT" whose pads 1 and 2 touch at x = 0 on nets 1 and 2 (pitch 1 mm, 1 mm pads).
        let mut pcb = Pcb::default();
        let one = Nm::from_mm(1.0);
        let tie = crate::board::conn_ties::two_pad_net_tie("NT", one, [one, one], Nm::from_mm(0.25));
        pcb.fp_defs.insert("NT".into(), tie);
        place(&mut pcb, "NT", 0.0, 0.0, 0.0, false, &[("1", 1), ("2", 2)]);
        // Net 1 has one more pad at x = -10, net 2 one at x = 10: each net needs one connection.
        pcb.fp_defs
            .insert("S".into(), def("S", vec![pad("1", 0.0, 0.0, 1.0, 1.0, PadShape::Rect, PadLayers::Top)]));
        place(&mut pcb, "S", -10.0, 0.0, 0.0, false, &[("1", 1)]);
        place(&mut pcb, "S", 10.0, 0.0, 0.0, false, &[("1", 2)]);
        let conn = analyze(&pcb);
        assert!(shorts(&pcb, &conn).is_empty(), "the tie pads are not a short");
        let mut nets: Vec<u32> = ratsnest(&pcb, &conn).iter().map(|r| r.net.0).collect();
        nets.sort();
        assert_eq!(nets, vec![1, 2], "each net keeps its own connection");
        // Without the net-tie the same pads are a short.
        pcb.fp_defs.get_mut("NT").unwrap().net_ties.clear();
        assert_eq!(shorts(&pcb, &analyze(&pcb)).len(), 1);
    }

    #[test]
    fn a_filled_pour_of_the_net_joins_its_pads_and_an_unfilled_one_does_not() {
        use crate::model::{Pour, PourPoly};
        let mut pcb = two_pads(1, 1);
        assert_eq!(ratsnest(&pcb, &analyze(&pcb)).len(), 1);
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            vec![
                [Nm::from_mm(x0), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y0)],
                [Nm::from_mm(x1), Nm::from_mm(y1)],
                [Nm::from_mm(x0), Nm::from_mm(y1)],
            ]
        };
        let mut pour = Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId(1),
            outline: rect(-6.0, -2.0, 6.0, 2.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        };
        // Not filled yet: it is no copper, so the ratsnest is unchanged.
        pcb.pours.push(pour.clone());
        assert_eq!(ratsnest(&pcb, &analyze(&pcb)).len(), 1);
        // Filled over both pads: the pads are one cluster, no line is left.
        pour.filled = vec![PourPoly {
            outer: rect(-6.0, -2.0, 6.0, 2.0),
            holes: vec![],
        }];
        pcb.pours[0] = pour;
        let conn = analyze(&pcb);
        assert!(ratsnest(&pcb, &conn).is_empty());
        assert!(conn.clusters.iter().any(|c| c.items.contains(&BoardItem::Pour(0))));
    }

    /// A four-layer board: a blind Top-Mid1 via joins a Top track to a Mid1 track; a Bottom track
    /// passes under it on net 1. The via must not touch the Bottom track.
    #[test]
    fn a_blind_via_does_not_connect_the_layers_it_does_not_span() {
        let mut pcb = two_pads(1, 1);
        pcb.stackup = crate::model::Stackup::with_copper_layers(4);
        pcb.stackup.drill_pairs = vec![crate::model::DrillPair {
            from: Layer::Top,
            to: Layer::Mid(1),
            laser: false,
            backdrill: false,
        }];
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (0.0, 0.0)], 1);
        track(&mut pcb, Layer::Bottom, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 1);
        pcb.vias.push(Via {
            pos: [Nm::ZERO; 2],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(1),
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Default::default()
        });
        let joins = |c: &Connectivity| {
            c.clusters
                .iter()
                .any(|k| k.items.contains(&BoardItem::TrackSeg { track: 0, seg: 0 }) && k.items.contains(&BoardItem::TrackSeg { track: 1, seg: 0 }))
        };
        let blind = analyze(&pcb);
        assert!(!joins(&blind), "the Bottom track is not joined to the Top track through the blind via");
        assert!(blind
            .clusters
            .iter()
            .any(|c| c.items.contains(&BoardItem::Via(0)) && c.items.contains(&BoardItem::TrackSeg { track: 0, seg: 0 })));
        // The same via as a through hole does join them.
        pcb.vias[0].to = Layer::Bottom;
        assert!(joins(&analyze(&pcb)));
    }
}
