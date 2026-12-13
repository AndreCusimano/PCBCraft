//! Track editing operations: un-route, slice, drag with angle keeping, loop removal.
//!
//! Tracks are polylines. Connectivity comes from `connectivity::contacts`: the touching pairs of
//! copper items (track segments, vias, pads, ...). Geometry works in f64 millimetres and is rounded
//! back to whole nanometres when it is stored.

use crate::board::connectivity::{self, contacts};
use crate::model::{BoardItem, NetId, Pcb, Track};
use crate::units::{Nm, Pt};
use std::collections::{BTreeSet, HashMap, VecDeque};

type P = [f64; 2];

/// Tolerance in millimetres (1 nm).
const EPS: f64 = 1e-6;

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

fn cross(a: P, b: P) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn len(a: P) -> f64 {
    dot(a, a).sqrt()
}

fn dist(a: P, b: P) -> f64 {
    len(sub(a, b))
}

/// Distance from `p` to the segment a-b.
fn point_seg_dist(p: P, a: P, b: P) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 { (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    dist(p, add(a, scale(ab, t)))
}

/// Parameter `t` (0..=1) along p1-q1 where it crosses p2-q2, or None when they don't cross.
fn crossing(p1: P, q1: P, p2: P, q2: P) -> Option<f64> {
    let (d1, d2) = (sub(q1, p1), sub(q2, p2));
    let den = cross(d1, d2);
    if den.abs() < 1e-12 {
        return None;
    }
    let w = sub(p2, p1);
    let t = cross(w, d2) / den;
    let u = cross(w, d1) / den;
    let ok = |x: f64| (-EPS..=1.0 + EPS).contains(&x);
    (ok(t) && ok(u)).then_some(t.clamp(0.0, 1.0))
}

/// Adjacency lists of the contact graph.
fn adjacency(n: usize, touch: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut adj = vec![vec![]; n];
    for &(a, b) in touch {
        adj[a].push(b);
        adj[b].push(a);
    }
    adj
}

fn polyline_len(pts: &[P]) -> f64 {
    pts.windows(2).map(|w| dist(w[0], w[1])).sum()
}

fn remove_tracks(pcb: &mut Pcb, idx: &BTreeSet<usize>) -> usize {
    let mut i = 0;
    pcb.tracks.retain(|_| {
        let keep = !idx.contains(&i);
        i += 1;
        keep
    });
    idx.len()
}

fn remove_vias(pcb: &mut Pcb, idx: &BTreeSet<usize>) -> usize {
    let mut i = 0;
    pcb.vias.retain(|_| {
        let keep = !idx.contains(&i);
        i += 1;
        keep
    });
    idx.len()
}

/// Removes all tracks and vias (Un-Route All). Returns the number of objects removed.
pub fn unroute_all(pcb: &mut Pcb) -> usize {
    let n = pcb.tracks.len() + pcb.vias.len();
    pcb.tracks.clear();
    pcb.vias.clear();
    n
}

/// Removes tracks/vias of one net.
pub fn unroute_net(pcb: &mut Pcb, net: NetId) -> usize {
    if net.is_none() {
        return 0;
    }
    let (t0, v0) = (pcb.tracks.len(), pcb.vias.len());
    pcb.tracks.retain(|t| t.net != net);
    pcb.vias.retain(|v| v.net != net);
    (t0 - pcb.tracks.len()) + (v0 - pcb.vias.len())
}

/// Removes the copper connected to the pads of one component: the tracks and vias of the nets of its
/// pads that touch them, followed through vias and track junctions, stopping at any other pad.
/// Returns the number of tracks and vias removed.
pub fn unroute_component(pcb: &mut Pcb, designator: &str) -> usize {
    let (items, touch) = contacts(pcb);
    let mut nets: Vec<NetId> = vec![];
    let mut starts = vec![];
    for (i, &it) in items.iter().enumerate() {
        let BoardItem::Pad { fp, pad } = it else { continue };
        let Some(f) = pcb.footprints.get(fp) else { continue };
        if f.designator != designator {
            continue;
        }
        let net = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or(NetId::NONE, |p| pcb.pad_net(f, &p.number));
        if !net.is_none() && !nets.contains(&net) {
            nets.push(net);
        }
        starts.push(i);
    }
    if starts.is_empty() {
        return 0;
    }

    let adj = adjacency(items.len(), &touch);
    let mut seen = vec![false; items.len()];
    let mut queue: VecDeque<usize> = VecDeque::new();
    for &s in &starts {
        seen[s] = true;
        queue.push_back(s);
    }
    let (mut tracks, mut vias) = (BTreeSet::new(), BTreeSet::new());
    while let Some(i) = queue.pop_front() {
        for &j in &adj[i] {
            if seen[j] {
                continue;
            }
            match items[j] {
                // The chain ends at another pad: the pad is reached, not passed.
                BoardItem::Pad { .. } => seen[j] = true,
                BoardItem::TrackSeg { track, .. } if nets.contains(&pcb.tracks[track].net) => {
                    seen[j] = true;
                    tracks.insert(track);
                    queue.push_back(j);
                }
                BoardItem::Via(v) if nets.contains(&pcb.vias[v].net) => {
                    seen[j] = true;
                    vias.insert(v);
                    queue.push_back(j);
                }
                _ => {}
            }
        }
    }
    remove_vias(pcb, &vias) + remove_tracks(pcb, &tracks)
}

/// Removes the tracks of the connection under point `at`: the track segments of the same net that
/// join the track nearest to `at`, up to the pads and vias at both ends. Returns the tracks removed.
pub fn unroute_connection(pcb: &mut Pcb, at: Pt) -> usize {
    let p = mm(at);
    let (items, touch) = contacts(pcb);
    let mut best: Option<(f64, usize)> = None;
    for (i, it) in items.iter().enumerate() {
        let BoardItem::TrackSeg { track, seg } = *it else { continue };
        let t = &pcb.tracks[track];
        let a = mm(t.points[seg]);
        let b = mm(*t.points.get(seg + 1).unwrap_or(&t.points[seg]));
        let d = point_seg_dist(p, a, b) - t.width.mm64() / 2.0;
        if d <= EPS && best.is_none_or(|b| d < b.0) {
            best = Some((d, i));
        }
    }
    let Some((_, start)) = best else { return 0 };
    let BoardItem::TrackSeg { track: t0, .. } = items[start] else { return 0 };
    let net = pcb.tracks[t0].net;

    let adj = adjacency(items.len(), &touch);
    let mut seen = vec![false; items.len()];
    seen[start] = true;
    let mut queue = VecDeque::from([start]);
    let mut tracks = BTreeSet::from([t0]);
    while let Some(i) = queue.pop_front() {
        for &j in &adj[i] {
            if seen[j] {
                continue;
            }
            // Only track segments carry the chain on; pads and vias are its ends.
            if let BoardItem::TrackSeg { track, .. } = items[j] {
                if pcb.tracks[track].net == net {
                    seen[j] = true;
                    tracks.insert(track);
                    queue.push_back(j);
                }
            }
        }
    }
    remove_tracks(pcb, &tracks)
}

/// Cuts every track crossed by the line a-b, removing the part between the two cut points of each
/// (Slice Tracks). Returns the number of tracks cut.
///
/// Each crossing removes the track's length within half its width on either side of the crossing,
/// so the gap between the two pieces equals the track width.
pub fn slice_tracks(pcb: &mut Pcb, a: Pt, b: Pt) -> usize {
    let (a, b) = (mm(a), mm(b));
    let mut replace: HashMap<usize, Vec<Track>> = HashMap::new();
    for (ti, t) in pcb.tracks.iter().enumerate() {
        let pts: Vec<P> = t.points.iter().map(|&q| mm(q)).collect();
        if pts.len() < 2 {
            continue;
        }
        let half = t.width.mm64() / 2.0;
        // Length along the track at each vertex.
        let mut cum = Vec::with_capacity(pts.len());
        cum.push(0.0);
        for w in pts.windows(2) {
            let l = cum[cum.len() - 1] + dist(w[0], w[1]);
            cum.push(l);
        }
        let mut cuts: Vec<(f64, f64)> = vec![];
        for (i, w) in pts.windows(2).enumerate() {
            if let Some(u) = crossing(w[0], w[1], a, b) {
                let s = cum[i] + u * dist(w[0], w[1]);
                cuts.push((s - half, s + half));
            }
        }
        if cuts.is_empty() {
            continue;
        }
        cuts.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = vec![];
        for (lo, hi) in cuts {
            match merged.last_mut() {
                Some(m) if lo <= m.1 => m.1 = m.1.max(hi),
                _ => merged.push((lo, hi)),
            }
        }
        // The pieces are what lies between the cut intervals.
        let total = cum[cum.len() - 1];
        let mut keep: Vec<(f64, f64)> = vec![];
        let mut start = 0.0;
        for (lo, hi) in merged {
            if lo > start {
                keep.push((start, lo.min(total)));
            }
            start = start.max(hi);
        }
        if total > start {
            keep.push((start, total));
        }
        let mut pieces = vec![];
        for (s0, s1) in keep {
            if s1 - s0 <= EPS {
                continue;
            }
            let mut out: Vec<P> = vec![point_at(&pts, &cum, s0)];
            for k in 1..pts.len() - 1 {
                if cum[k] > s0 + EPS && cum[k] < s1 - EPS {
                    out.push(pts[k]);
                }
            }
            out.push(point_at(&pts, &cum, s1));
            out.dedup_by(|x, y| dist(*x, *y) < EPS);
            if out.len() >= 2 {
                pieces.push(Track {
                    locked: false,
                    layer: t.layer,
                    width: t.width,
                    points: out.into_iter().map(to_pt).collect(),
                    net: t.net,
                });
            }
        }
        replace.insert(ti, pieces);
    }
    if replace.is_empty() {
        return 0;
    }
    let cut = replace.len();
    let old = std::mem::take(&mut pcb.tracks);
    for (ti, t) in old.into_iter().enumerate() {
        match replace.remove(&ti) {
            Some(pieces) => pcb.tracks.extend(pieces),
            None => pcb.tracks.push(t),
        }
    }
    cut
}

/// The point at length `s` along a polyline with cumulative lengths `cum`.
fn point_at(pts: &[P], cum: &[f64], s: f64) -> P {
    for k in 0..pts.len() - 1 {
        if s <= cum[k + 1] {
            let l = cum[k + 1] - cum[k];
            let t = if l > 0.0 { ((s - cum[k]) / l).clamp(0.0, 1.0) } else { 0.0 };
            return add(pts[k], scale(sub(pts[k + 1], pts[k]), t));
        }
    }
    pts[pts.len() - 1]
}

/// The points that replace the vertex `orig` on one side of a dragged segment, listed from `anchor`
/// (the far end of the neighbour, which stays put) to the moved segment.
///
/// The neighbour keeps its direction `dir` from `anchor`: its new end is where it meets the moved line
/// (through `moved`, direction `e`). When that point would lie behind `anchor` (the neighbour would
/// have zero or negative length), a 45-degree segment leaves `orig` towards the moved line instead,
/// and the neighbour keeps its original end.
pub fn join_side(anchor: P, dir: P, orig: P, moved: P, e: P) -> Option<Vec<P>> {
    let den = cross(dir, e);
    if den.abs() > 1e-12 {
        let t = cross(sub(moved, anchor), e) / den;
        if t > EPS {
            return Some(vec![add(anchor, scale(dir, t))]);
        }
    }
    let u = scale(dir, 1.0 / len(dir));
    let perp = [-u[1], u[0]];
    for r in [add(u, perp), sub(u, perp)] {
        let r = scale(r, 1.0 / len(r));
        let den = cross(r, e);
        if den.abs() < 1e-12 {
            continue;
        }
        // orig + k·r lies on the moved line.
        let k = cross(sub(moved, orig), e) / den;
        if k > EPS {
            return Some(vec![orig, add(orig, scale(r, k))]);
        }
    }
    None
}

/// The new vertex list of a polyline after moving segment `s` by `d`, or None when it can't be done.
fn dragged(pts: &[P], s: usize, d: P) -> Option<Vec<P>> {
    let n = pts.len();
    let (a0, b0) = (pts[s], pts[s + 1]);
    let e = sub(b0, a0);
    let (pa, pb) = (add(a0, d), add(b0, d));
    if n == 2 {
        return Some(vec![pa, pb]);
    }
    // An end of the track (no neighbour on that side) keeps its outer point.
    let left = if s == 0 {
        vec![a0]
    } else {
        join_side(pts[s - 1], sub(a0, pts[s - 1]), a0, pa, e)?
    };
    let right = if s + 2 >= n {
        vec![b0]
    } else {
        let mut r = join_side(pts[s + 2], sub(b0, pts[s + 2]), b0, pb, e)?;
        r.reverse();
        r
    };
    let mut out = pts[..s].to_vec();
    out.extend(left);
    out.extend(right);
    out.extend_from_slice(&pts[s + 2..]);
    Some(out)
}

/// Moves segment `seg` of track `track` by `delta`, keeping the neighbouring segments' angles
/// (adjusting their lengths, inserting 45° joints where needed).
///
/// The moved segment keeps its direction. Each neighbour keeps its direction too: the shared end
/// slides along the neighbour. A track end keeps its outer point. Returns false when the track or
/// segment doesn't exist or the move can't be made with a 45° joint.
pub fn drag_segment(pcb: &mut Pcb, track: usize, seg: usize, delta: Pt) -> bool {
    let Some(t) = pcb.tracks.get(track) else { return false };
    if seg + 1 >= t.points.len() {
        return false;
    }
    let pts: Vec<P> = t.points.iter().map(|&q| mm(q)).collect();
    let Some(new) = dragged(&pts, seg, mm(delta)) else { return false };
    let mut out: Vec<Pt> = vec![];
    for p in new {
        let q = to_pt(p);
        if out.last() != Some(&q) {
            out.push(q);
        }
    }
    if out.len() < 2 {
        return false;
    }
    pcb.tracks[track].points = out;
    true
}

/// Number of clusters of the board that carry `net`.
fn net_clusters(pcb: &Pcb, net: NetId) -> usize {
    connectivity::analyze(pcb).clusters.iter().filter(|c| c.nets.contains(&net)).count()
}

/// Removes redundant loops of one net: a track whose removal keeps the net's clusters as they are
/// is redundant (its connection is made another way). The longest such tracks go first.
/// Returns the number of tracks removed.
pub fn remove_loops(pcb: &mut Pcb, net: NetId) -> usize {
    if net.is_none() {
        return 0;
    }
    let mut removed = 0;
    loop {
        let base = net_clusters(pcb, net);
        let mut cands: Vec<(f64, usize)> = pcb
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.net == net)
            .map(|(i, t)| (polyline_len(&t.points.iter().map(|&q| mm(q)).collect::<Vec<_>>()), i))
            .collect();
        cands.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        let mut hit = None;
        for (_, i) in cands {
            let t = pcb.tracks.remove(i);
            let n = net_clusters(pcb, net);
            pcb.tracks.insert(i, t);
            if n == base {
                hit = Some(i);
                break;
            }
        }
        match hit {
            Some(i) => {
                pcb.tracks.remove(i);
                removed += 1;
            }
            None => break,
        }
    }
    removed
}

/// Drops repeated points and points in the middle of a straight run (exact, in whole nanometres).
/// Returns the number of points removed.
fn clean_points(points: &mut Vec<Pt>) -> usize {
    let before = points.len();
    let mut res: Vec<Pt> = Vec::with_capacity(points.len());
    for &p in points.iter() {
        if res.last() == Some(&p) {
            continue;
        }
        while res.len() >= 2 {
            let (a, b) = (res[res.len() - 2], res[res.len() - 1]);
            let u = [(b[0].0 - a[0].0) as i128, (b[1].0 - a[1].0) as i128];
            let v = [(p[0].0 - b[0].0) as i128, (p[1].0 - b[1].0) as i128];
            let straight = u[0] * v[1] - u[1] * v[0] == 0 && u[0] * v[0] + u[1] * v[1] > 0;
            if !straight {
                break;
            }
            res.pop();
        }
        res.push(p);
    }
    *points = res;
    before - points.len()
}

/// The polyline of two tracks that share an end (same layer, width and net), or None.
fn join_tracks(a: &Track, b: &Track) -> Option<Vec<Pt>> {
    if a.layer != b.layer || a.width != b.width || a.net != b.net {
        return None;
    }
    let (pa, pb) = (&a.points, &b.points);
    let (al, bf, bl, af) = (pa[pa.len() - 1], pb[0], pb[pb.len() - 1], pa[0]);
    let join = |x: &[Pt], y: &[Pt]| x.iter().chain(y[1..].iter()).copied().collect::<Vec<Pt>>();
    if al == bf {
        return Some(join(pa, pb));
    }
    if bl == af {
        return Some(join(pb, pa));
    }
    if al == bl {
        let mut r = pb.clone();
        r.reverse();
        return Some(join(pa, &r));
    }
    if af == bf {
        let mut r = pa.clone();
        r.reverse();
        return Some(join(&r, pb));
    }
    None
}

/// Merges collinear consecutive points and joins tracks that share an end on the same layer/width/net.
/// Returns the number of points removed plus the number of tracks joined.
pub fn clean_tracks(pcb: &mut Pcb) -> usize {
    let mut changes = 0;
    for t in pcb.tracks.iter_mut() {
        changes += clean_points(&mut t.points);
    }
    let before = pcb.tracks.len();
    pcb.tracks.retain(|t| t.points.len() >= 2);
    changes += before - pcb.tracks.len();

    'again: loop {
        let n = pcb.tracks.len();
        for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                if let Some(mut merged) = join_tracks(&pcb.tracks[i], &pcb.tracks[j]) {
                    changes += 1 + clean_points(&mut merged);
                    pcb.tracks[i].points = merged;
                    pcb.tracks.remove(j);
                    continue 'again;
                }
            }
        }
        break;
    }
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, FootprintDef, Layer, PadDef, PadLayers, PadShape, Via};

    fn pad(num: &str, x: f64, y: f64) -> PadDef {
        PadDef {
            number: num.into(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            shape: PadShape::Rect,
            hole: Nm::ZERO,
            layers: PadLayers::Top,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// A board with the footprint "P2" placed at `(x, y)` with designator `des`; pads `1` and `2` sit at
    /// -5 and +5 mm on x (relative to the placement), with the given nets.
    fn add_p2(pcb: &mut Pcb, des: &str, x: f64, y: f64, nets: (u32, u32)) {
        if !pcb.fp_defs.contains_key("P2") {
            pcb.fp_defs.insert(
                "P2".into(),
                FootprintDef {
                    layers: Default::default(),
                    name: "P2".into(),
                    description: String::new(),
                    prefix: "U".into(),
                    pads: vec![pad("1", -5.0, 0.0), pad("2", 5.0, 0.0)],
                    graphics: vec![],
                    courtyard: [[Nm::from_mm(-6.0), Nm::from_mm(-1.0)], [Nm::from_mm(6.0), Nm::from_mm(1.0)]],
                    npth: vec![],
                    bodies: vec![],
                    show_designator: false,
                    ..Default::default()
                },
            );
        }
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "P2".into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), NetId(nets.0)), ("2".into(), NetId(nets.1))],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    /// Board with `U1` at the origin: pads 1 (net `n1`) at x = -5 and 2 (net `n2`) at x = 5.
    fn two_pads(n1: u32, n2: u32) -> Pcb {
        let mut pcb = Pcb::default();
        add_p2(&mut pcb, "U1", 0.0, 0.0, (n1, n2));
        pcb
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

    fn via(pcb: &mut Pcb, x: f64, y: f64, net: u32) {
        pcb.vias.push(Via {
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId(net),
            ..Default::default()
        });
    }

    fn pts_mm(t: &Track) -> Vec<(f64, f64)> {
        t.points.iter().map(|&q| (round(q[0].mm64()), round(q[1].mm64()))).collect()
    }

    fn round(v: f64) -> f64 {
        (v * 1e5).round() / 1e5
    }

    #[test]
    fn un_route_all_and_net() {
        let mut pcb = two_pads(1, 2);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (0.0, 0.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 2);
        via(&mut pcb, 0.0, 3.0, 1);
        assert_eq!(unroute_net(&mut pcb, NetId(1)), 2);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].net, NetId(2));
        assert_eq!(pcb.vias.len(), 0);
        assert_eq!(unroute_all(&mut pcb), 1);
        assert!(pcb.tracks.is_empty() && pcb.vias.is_empty());
    }

    #[test]
    fn un_route_component_stops_at_other_pads() {
        // U1 pad 1 (net 1) at (-5,0); U2 pad 1 (net 1) at (15,0). Net 1 runs U1 -> U2 (ends on U2's pad),
        // a stub hangs off U1's pad, and net 3 runs far away. U2's pad 2 has a net 2 stub.
        let mut pcb = two_pads(1, 2);
        add_p2(&mut pcb, "U2", 20.0, 0.0, (1, 2));
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (15.0, 0.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (-5.0, 5.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(25.0, 0.0), (30.0, 0.0)], 2);
        track(&mut pcb, Layer::Top, 0.25, &[(40.0, 0.0), (50.0, 0.0)], 3);
        assert_eq!(unroute_component(&mut pcb, "U1"), 2);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pcb.tracks[0].net, NetId(2));
        assert_eq!(pcb.tracks[1].net, NetId(3));
    }

    #[test]
    fn un_route_component_follows_vias() {
        // Net 1: U1 pad 1 -> track -> via at (0,3) -> track on Bottom -> U1 pad 2 is not on net 1 here.
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (0.0, 0.0)], 1);
        via(&mut pcb, 0.0, 0.0, 1);
        track(&mut pcb, Layer::Bottom, 0.25, &[(0.0, 0.0), (0.0, 8.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(10.0, 0.0), (10.0, 4.0)], 4);
        assert_eq!(unroute_component(&mut pcb, "U1"), 3);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].net, NetId(4));
        assert!(pcb.vias.is_empty());
    }

    #[test]
    fn un_route_connection_stops_at_vias() {
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (0.0, 0.0)], 1);
        via(&mut pcb, 0.0, 0.0, 1);
        track(&mut pcb, Layer::Bottom, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 1);
        // The point is on the second half: only the Bottom track goes.
        assert_eq!(unroute_connection(&mut pcb, [Nm::from_mm(3.0), Nm::ZERO]), 1);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pcb.tracks[0].layer, Layer::Top);
        assert_eq!(pcb.vias.len(), 1);
        // A point off every track does nothing.
        assert_eq!(unroute_connection(&mut pcb, [Nm::from_mm(3.0), Nm::from_mm(3.0)]), 0);
    }

    #[test]
    fn slice_splits_one_track_with_a_gap_of_its_width() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (10.0, 0.0)], 1);
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        assert_eq!(slice_tracks(&mut pcb, p(5.0, -2.0), p(5.0, 2.0)), 1);
        assert_eq!(pcb.tracks.len(), 2);
        let (a, b) = (pts_mm(&pcb.tracks[0]), pts_mm(&pcb.tracks[1]));
        assert_eq!(a, vec![(0.0, 0.0), (4.875, 0.0)]);
        assert_eq!(b, vec![(5.125, 0.0), (10.0, 0.0)]);
        assert_eq!(b[0].0 - a[1].0, 0.25);
        // A line that misses the track cuts nothing.
        assert_eq!(slice_tracks(&mut pcb, p(0.0, 5.0), p(10.0, 5.0)), 0);
        assert_eq!(pcb.tracks.len(), 2);
    }

    #[test]
    fn slice_keeps_the_bends_between_the_cuts() {
        let mut pcb = Pcb::default();
        // An L with its corner at (10,0): the line crosses only the horizontal leg, at x = 5, so the
        // corner and the vertical leg survive in the second piece.
        track(&mut pcb, Layer::Top, 0.2, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], 1);
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        assert_eq!(slice_tracks(&mut pcb, p(5.0, -2.0), p(5.0, 2.0)), 1);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (4.9, 0.0)]);
        assert_eq!(pts_mm(&pcb.tracks[1]), vec![(5.1, 0.0), (10.0, 0.0), (10.0, 10.0)]);
    }

    #[test]
    fn drag_keeps_neighbour_directions() {
        // Z-shape: the middle (vertical) segment moves by (2, 1). The neighbours keep their horizontal
        // direction: their shared ends slide along their own lines, to x = 12 and y = 10.
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)], 1);
        let d = [Nm::from_mm(2.0), Nm::from_mm(1.0)];
        assert!(drag_segment(&mut pcb, 0, 1, d));
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (12.0, 0.0), (12.0, 10.0), (20.0, 10.0)]);
        let pts = pts_mm(&pcb.tracks[0]);
        // Directions of the outer segments: still horizontal.
        assert!((pts[1].1 - pts[0].1).abs() < 1e-9);
        assert!((pts[3].1 - pts[2].1).abs() < 1e-9);
    }

    #[test]
    fn drag_inserts_a_45_degree_joint_when_a_neighbour_would_fold() {
        // A straight run: the middle segment moves 5 mm up, parallel to its neighbour, so the neighbour
        // can't follow. A 45-degree segment leaves the old corner instead.
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)], 1);
        assert!(drag_segment(&mut pcb, 0, 1, [Nm::from_mm(0.0), Nm::from_mm(5.0)]));
        let pts = pts_mm(&pcb.tracks[0]);
        assert_eq!(pts, vec![(0.0, 0.0), (10.0, 0.0), (15.0, 5.0), (20.0, 0.0)]);
        let (u, v) = ((15.0 - 10.0, 5.0), (1.0, 0.0));
        let cos = (u.0 * v.0 + u.1 * v.1) / ((u.0 * u.0 + u.1 * u.1) as f64).sqrt();
        assert!((cos - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6, "cos {cos}");
    }

    #[test]
    fn drag_of_a_missing_segment_fails() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (10.0, 0.0)], 1);
        assert!(!drag_segment(&mut pcb, 0, 1, [Nm::ZERO, Nm::from_mm(1.0)]));
        assert!(!drag_segment(&mut pcb, 3, 0, [Nm::ZERO, Nm::from_mm(1.0)]));
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (10.0, 0.0)]);
    }

    #[test]
    fn loop_removal_keeps_the_short_route() {
        // Two routes between the same pads: the straight one and a longer detour. The detour goes.
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (5.0, 0.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (-5.0, 5.0), (5.0, 5.0), (5.0, 0.0)], 1);
        assert_eq!(remove_loops(&mut pcb, NetId(1)), 1);
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(-5.0, 0.0), (5.0, 0.0)]);
        let conn = connectivity::analyze(&pcb);
        assert_eq!(conn.clusters.len(), 1);
        assert!(connectivity::unrouted(&pcb, &conn).is_empty());
        // Nothing redundant left.
        assert_eq!(remove_loops(&mut pcb, NetId(1)), 0);
    }

    #[test]
    fn loop_removal_keeps_a_needed_track() {
        // A single route between the pads is the only connection: nothing goes.
        let mut pcb = two_pads(1, 1);
        track(&mut pcb, Layer::Top, 0.25, &[(-5.0, 0.0), (5.0, 0.0)], 1);
        assert_eq!(remove_loops(&mut pcb, NetId(1)), 0);
        assert_eq!(pcb.tracks.len(), 1);
    }

    #[test]
    fn clean_merges_collinear_points_and_joins_tracks() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(5.0, 0.0), (10.0, 0.0), (10.0, 0.0), (10.0, 4.0)], 1);
        // A track of another net is not joined.
        track(&mut pcb, Layer::Top, 0.25, &[(10.0, 4.0), (12.0, 4.0)], 2);
        clean_tracks(&mut pcb);
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(0.0, 0.0), (10.0, 0.0), (10.0, 4.0)]);
        assert_eq!(pts_mm(&pcb.tracks[1]), vec![(10.0, 4.0), (12.0, 4.0)]);
    }

    #[test]
    fn clean_joins_reversed_tracks_and_keeps_bends() {
        let mut pcb = Pcb::default();
        track(&mut pcb, Layer::Top, 0.25, &[(10.0, 0.0), (5.0, 0.0)], 1);
        track(&mut pcb, Layer::Top, 0.25, &[(0.0, 0.0), (5.0, 0.0)], 1);
        track(&mut pcb, Layer::Bottom, 0.25, &[(5.0, 0.0), (5.0, 3.0)], 1);
        clean_tracks(&mut pcb);
        // The two Top tracks meet at (5,0) and form one straight track; the Bottom one stays.
        assert_eq!(pcb.tracks.len(), 2);
        assert_eq!(pts_mm(&pcb.tracks[0]), vec![(10.0, 0.0), (0.0, 0.0)]);
        assert_eq!(pcb.tracks[1].layer, Layer::Bottom);
    }
}
