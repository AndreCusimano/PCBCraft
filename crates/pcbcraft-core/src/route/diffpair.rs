//! Differential-pair routing. The P and N connections of a pair are routed as one
//! centre line: `find_path` finds a clear path for a copper track as wide as the pair (its outer
//! edges), then the centre line is offset by ±(width + gap) / 2, so the P and N tracks are `gap`
//! apart edge to edge on every parallel run. Short fan-outs join each pad to the offset ends.
//!
//! v1 limits: both tracks stay on one copper layer (no vias); the pair's own copper is not an
//! obstacle for its own route (the router sees P and N as one net); 45° corners are mitred, and
//! the search width includes the mitre allowance so the outer corners keep the clearance too.
//! Everything placed is checked again against the Clearance rule of the other nets.

use super::{find_path, request_for, RouteResult};
use crate::board::connectivity::{self, RatLine};
use crate::board::geom2d;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, DiffPair, Layer, NetId, Pcb, Track};
use crate::units::{Nm, Pt};

/// A point or vector in nanometres.
pub type P = [f64; 2];

/// Points closer than this (nm, 1 µm) are one point; a fan-out shorter than this is not drawn.
pub const MERGE_NM: f64 = 1_000.0;

/// Outer corner distance of a 45° mitre, relative to the offset: 1 / cos(22.5°).
pub fn miter_factor() -> f64 {
    1.0 / std::f64::consts::FRAC_PI_8.cos()
}

pub fn pf(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

pub fn tp(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

pub fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

pub fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

pub fn scale(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

pub fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub fn dist(a: P, b: P) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

pub fn mid(a: P, b: P) -> P {
    scale(add(a, b), 0.5)
}

pub fn unit(v: P) -> Option<P> {
    let l = dot(v, v).sqrt();
    (l > 1e-9).then(|| scale(v, 1.0 / l))
}

/// Left normal of a direction (rotated +90°).
pub fn left(u: P) -> P {
    [-u[1], u[0]]
}

/// Properties of a net for the rules (name and class).
pub fn net_props(pcb: &Pcb, net: NetId) -> ObjectProps {
    match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

/// Net of a board object (`NetId::NONE` for none). Same rules as the path finder's obstacles.
pub fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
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
        _ => none,
    }
}

/// A copy of the board in which the N copper and N pads belong to P. The path finder then treats
/// both nets of the pair as its own copper (not as obstacles), so the centre line can run between
/// the two pads. The copy is only used for the search.
pub fn search_board(pcb: &Pcb, p: NetId, n: NetId) -> Pcb {
    let mut q = pcb.clone();
    for t in &mut q.tracks {
        if t.net == n {
            t.net = p;
        }
    }
    for v in &mut q.vias {
        if v.net == n {
            v.net = p;
        }
    }
    for a in &mut q.arcs {
        if a.net == n {
            a.net = p;
        }
    }
    for f in &mut q.fills {
        if f.net == n {
            f.net = p;
        }
    }
    for r in &mut q.regions {
        if r.net == n {
            r.net = p;
        }
    }
    for fp in &mut q.footprints {
        for (_, net) in &mut fp.pad_nets {
            if *net == n {
                *net = p;
            }
        }
    }
    q
}

/// The polyline `c` moved by `s` along its left normal (negative = right), with mitred corners.
/// None when a short leg would reverse (the offset cannot be drawn).
pub fn offset(c: &[P], s: f64) -> Option<Vec<P>> {
    let m = c.len();
    if m < 2 {
        return None;
    }
    let units: Vec<P> = c.windows(2).map(|w| unit(sub(w[1], w[0]))).collect::<Option<_>>()?;
    let normals: Vec<P> = units.iter().map(|&u| left(u)).collect();
    let mut out = Vec::with_capacity(m);
    out.push(add(c[0], scale(normals[0], s)));
    for i in 1..m - 1 {
        let (n1, n2) = (normals[i - 1], normals[i]);
        // The mitre vector (n1 + n2) / (1 + n1·n2) keeps both adjacent offset lines at distance |s|.
        let den = 1.0 + dot(n1, n2);
        if den < 1e-6 {
            return None;
        }
        out.push(add(c[i], scale(scale(add(n1, n2), 1.0 / den), s)));
    }
    out.push(add(c[m - 1], scale(normals[m - 2], s)));
    for i in 0..m - 1 {
        if dot(sub(out[i + 1], out[i]), units[i]) <= 0.0 {
            return None;
        }
    }
    Some(out)
}

/// The track points of one P or N line: pad, offset path, pad (merged where they coincide).
pub fn pair_line(start: P, mid_pts: &[P], end: P) -> Vec<Pt> {
    let mut pts: Vec<P> = Vec::with_capacity(mid_pts.len() + 2);
    for q in std::iter::once(start).chain(mid_pts.iter().copied()).chain(std::iter::once(end)) {
        if pts.last().is_none_or(|&l| dist(l, q) >= MERGE_NM) {
            pts.push(q);
        }
    }
    pts.into_iter().map(tp).collect()
}

pub fn length_mm(t: &Track) -> f64 {
    t.points.windows(2).map(|w| dist(pf(w[0]), pf(w[1]))).sum::<f64>() / 1e6
}

pub fn one_track(t: Track) -> RouteResult {
    let length_mm = length_mm(&t);
    RouteResult {
        tracks: vec![t],
        vias: vec![],
        arcs: vec![],
        length_mm,
    }
}

/// Pad centres of one connection, in nanometres.
#[derive(Clone, Copy, Debug)]
pub struct Ends {
    pub p_start: P,
    pub n_start: P,
    pub p_end: P,
    pub n_end: P,
}

/// Whether `v` (a signed distance of a pad from the centre line) is on the side `want` (±1).
/// Distances below MERGE_NM count as on the line, which passes.
pub fn on_side(v: f64, want: f64) -> bool {
    v.abs() < MERGE_NM || v * want > 0.0
}

/// Replaces every corner that turns more than 45° (up to 90°) by two 45° corners, cutting half of
/// the shorter leg at each end. None when a corner turns more than 90° (not drawn by the walk).
pub fn chamfer(c: &[P]) -> Option<Vec<P>> {
    let m = c.len();
    if m < 2 {
        return None;
    }
    let mut out = vec![c[0]];
    for i in 1..m - 1 {
        let (prev, cur, next) = (c[i - 1], c[i], c[i + 1]);
        let (a, b) = (unit(sub(cur, prev))?, unit(sub(next, cur))?);
        let turn = dot(a, b).clamp(-1.0, 1.0).acos();
        if turn <= std::f64::consts::FRAC_PI_4 + 1e-3 {
            out.push(cur);
            continue;
        }
        if turn > std::f64::consts::FRAC_PI_2 + 1e-3 {
            return None;
        }
        let k = 0.5 * dist(prev, cur).min(dist(cur, next));
        out.push(sub(cur, scale(a, k)));
        out.push(add(cur, scale(b, k)));
    }
    out.push(c[m - 1]);
    Some(out)
}

/// Routes the pair on one copper layer. The centre line is a straight stub perpendicular to the
/// pad pair at each end (length 2·(width + gap), so the pad pairs stay square to the first and last
/// legs), joined by a path found with the walk-around router from the start stub's end to the end
/// stub's start. Both stub directions are tried. None when no option gives a clear pair.
pub fn route_on_layer(pcb: &Pcb, search: &Pcb, p: NetId, n: NetId, e: &Ends, (width, gap): (f64, f64), layer: Layer) -> Option<(RouteResult, RouteResult)> {
    let d = (width + gap) / 2.0;
    // The centre line is searched with the outer edges of the pair as its width: 2·width + gap
    // (2d + width), grown by the mitre allowance of 45° corners.
    let wide = 2.0 * d * miter_factor() + width;
    let stub = 2.0 * (width + gap);
    let cs = mid(e.p_start, e.n_start);
    let ce = mid(e.p_end, e.n_end);
    let perp_s = left(unit(sub(e.p_start, e.n_start))?);
    let perp_e = left(unit(sub(e.p_end, e.n_end))?);
    for t0 in [perp_s, scale(perp_s, -1.0)] {
        for v in [perp_e, scale(perp_e, -1.0)] {
            let s0 = add(cs, scale(t0, stub));
            let e0 = sub(ce, scale(v, stub));
            let mut req = request_for(search, p, tp(s0), layer, tp(e0), vec![layer]);
            req.width = Nm(wide.round() as i64);
            req.allow_vias = false;
            let Some(res) = find_path(search, &req) else { continue };
            if res.tracks.len() != 1 || !res.vias.is_empty() {
                continue;
            }
            let mut c = vec![cs];
            c.extend(res.tracks[0].points.iter().map(|&q| pf(q)));
            c.push(ce);
            let Some(c) = chamfer(&c) else { continue };
            if let Some(pair) = build_pair(pcb, p, n, e, &c, (width, gap), layer) {
                return Some(pair);
            }
        }
    }
    None
}

/// Builds the P and N tracks along the centre line `c` (stubs, path, chamfered corners). None when
/// the sides, the offsets, the clearance to other nets or the P-N spacing fail.
pub fn build_pair(pcb: &Pcb, p: NetId, n: NetId, e: &Ends, c: &[P], (width, gap): (f64, f64), layer: Layer) -> Option<(RouteResult, RouteResult)> {
    let d = (width + gap) / 2.0;
    let m = c.len();
    if m < 2 {
        return None;
    }

    // P is on the left of the travel direction at the start (k = +1) or on the right (k = -1);
    // N on the other side. The end pads must agree with that, or the tracks would cross.
    let (u0, um) = (unit(sub(c[1], c[0]))?, unit(sub(c[m - 1], c[m - 2]))?);
    let (l0, lm) = (left(u0), left(um));
    let k = if dot(sub(e.p_start, c[0]), l0) >= 0.0 { 1.0 } else { -1.0 };
    // The pad pairs must be square to the end legs: otherwise a pad lies along the travel
    // direction, its fan-out folds across the other one, and the sides cannot be told apart.
    let square = |a: P, b: P, u: P| dot(sub(a, b), u).abs() < MERGE_NM;
    let sides_ok = square(e.p_start, e.n_start, u0)
        && square(e.p_end, e.n_end, um)
        && on_side(dot(sub(e.p_start, c[0]), l0), k)
        && on_side(dot(sub(e.n_start, c[0]), l0), -k)
        && on_side(dot(sub(e.p_end, c[m - 1]), lm), k)
        && on_side(dot(sub(e.n_end, c[m - 1]), lm), -k);
    if !sides_ok {
        return None;
    }

    let pp = offset(c, k * d)?;
    let nn = offset(c, -k * d)?;
    let w = Nm(width.round() as i64);
    let tp_track = Track {
        locked: false,
        layer,
        width: w,
        points: pair_line(e.p_start, &pp, e.p_end),
        net: p,
    };
    let tn_track = Track {
        locked: false,
        layer,
        width: w,
        points: pair_line(e.n_start, &nn, e.n_end),
        net: n,
    };
    if !clear_of_others(pcb, &[tp_track.clone(), tn_track.clone()], p, n, layer) {
        return None;
    }
    if !spacing_ok(&[tp_track.clone(), tn_track.clone()], gap, layer) {
        return None;
    }
    Some((one_track(tp_track), one_track(tn_track)))
}

/// Whether the new P and N tracks are at least `gap` apart edge to edge (1 µm tolerance). A pad
/// pair that is not square to the first leg of the centre line can leave its fan-out closer than
/// the gap; such a route is refused rather than returned tight.
pub fn spacing_ok(new: &[Track], gap: f64, layer: Layer) -> bool {
    let mut q = Pcb::default();
    q.tracks.extend(new.iter().cloned());
    let (a, b) = (seg_shapes_of(&q, new[0].net, layer), seg_shapes_of(&q, new[1].net, layer));
    a.iter().all(|x| b.iter().all(|y| geom2d::distance(x, y).0 .0 as f64 + MERGE_NM >= gap))
}

/// Shapes of the segments of the tracks of `net` in `q` on `layer`.
pub fn seg_shapes_of(q: &Pcb, net: NetId, layer: Layer) -> Vec<geom2d::Shape> {
    let mut out = Vec::new();
    for (t, tr) in q.tracks.iter().enumerate().filter(|(_, tr)| tr.net == net && tr.layer == layer) {
        for s in 0..tr.points.len().saturating_sub(1) {
            out.push(geom2d::item_shape(q, BoardItem::TrackSeg { track: t, seg: s }, layer));
        }
    }
    out
}

/// Whether the new tracks keep the Clearance rule to every item of another net on `layer`. The
/// pair's own nets (P and N) are not checked here: their spacing is the pair's gap.
pub fn clear_of_others(pcb: &Pcb, new: &[Track], p: NetId, n: NetId, layer: Layer) -> bool {
    let mut q = pcb.clone();
    let first = q.tracks.len();
    q.tracks.extend(new.iter().cloned());
    let others: Vec<(ObjectProps, geom2d::Shape)> = geom2d::all_items(&q)
        .into_iter()
        .filter(|&it| {
            let net = item_net(&q, it);
            net != p && net != n
        })
        .filter_map(|it| {
            let s = geom2d::item_shape(&q, it, layer);
            (!s.is_empty()).then(|| (q.item_props(it), s))
        })
        .collect();
    let mine = ObjectProps {
        layer: Some(layer),
        ..net_props(&q, p)
    };
    for (i, t) in new.iter().enumerate() {
        for seg in 0..t.points.len().saturating_sub(1) {
            let s = geom2d::item_shape(&q, BoardItem::TrackSeg { track: first + i, seg }, layer);
            if s.is_empty() {
                continue;
            }
            for (props, o) in &others {
                if geom2d::distance(&s, o).0 < q.rules.clearance(&mine, props) {
                    return false;
                }
            }
        }
    }
    true
}

/// Routes one connection of a pair: P from `p_start` to `p_end`, N from `n_start` to `n_end`.
/// Width and gap come from the DiffPairsRouting rule of P. The layer is the first copper layer
/// where the whole pair fits (the pads must be on it: no vias in v1). Returns the P and N tracks,
/// or None when no clear route exists.
pub fn route_pair(pcb: &Pcb, p: NetId, n: NetId, p_start: Pt, n_start: Pt, p_end: Pt, n_end: Pt) -> Option<(RouteResult, RouteResult)> {
    if p.is_none() || n.is_none() || p == n {
        return None;
    }
    let (width, gap, _) = pcb.rules.diff_pair(&net_props(pcb, p));
    if width <= Nm::ZERO || gap < Nm::ZERO {
        return None;
    }
    let search = search_board(pcb, p, n);
    let ends = Ends {
        p_start: pf(p_start),
        n_start: pf(n_start),
        p_end: pf(p_end),
        n_end: pf(n_end),
    };
    pcb.stackup
        .copper_layers()
        .into_iter()
        .find_map(|layer| route_on_layer(pcb, &search, p, n, &ends, (width.0 as f64, gap.0 as f64), layer))
}

/// The connections of a pair as pad positions `[P start, N start, P end, N end]`: the ratsnest
/// lines of P and of N, paired by their nearest ends (greedily, shortest pair first). Errors when
/// P and N do not have the same number of open connections.
pub fn connections(pcb: &Pcb, pair: &DiffPair) -> Result<Vec<[Pt; 4]>, String> {
    let (p, n) = (pair.positive, pair.negative);
    let rats = connectivity::ratsnest(pcb, &connectivity::analyze(pcb));
    let pl: Vec<RatLine> = rats.iter().filter(|r| r.net == p).cloned().collect();
    let nl: Vec<RatLine> = rats.iter().filter(|r| r.net == n).cloned().collect();
    if pl.len() != nl.len() {
        return Err(format!(
            "'{}' has {} missing connections for P and {} for N; the two must match to be paired",
            pair.name,
            pl.len(),
            nl.len()
        ));
    }

    // Candidate pairings of P and N connections, cheapest first; each line is used once.
    let mut cands: Vec<(f64, usize, usize, bool)> = Vec::new();
    for (i, a) in pl.iter().enumerate() {
        for (j, b) in nl.iter().enumerate() {
            let (pa, pb, na, nb) = (pf(a.a), pf(a.b), pf(b.a), pf(b.b));
            let straight = dist(pa, na) + dist(pb, nb);
            let flipped = dist(pa, nb) + dist(pb, na);
            cands.push((straight.min(flipped), i, j, flipped < straight));
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)));
    let (mut used_p, mut used_n) = (vec![false; pl.len()], vec![false; nl.len()]);
    let mut pairs = Vec::new();
    for (_, i, j, flip) in cands {
        if !used_p[i] && !used_n[j] {
            used_p[i] = true;
            used_n[j] = true;
            pairs.push((i, j, flip));
        }
    }

    Ok(pairs
        .into_iter()
        .map(|(i, j, flip)| {
            let (na, nb) = if flip { (nl[j].b, nl[j].a) } else { (nl[j].a, nl[j].b) };
            [pl[i].a, na, pl[i].b, nb]
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn wire(p: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.25),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
    }

    /// Shapes of the track segments of `net` on `layer`.
    fn seg_shapes(q: &Pcb, net: NetId, layer: Layer) -> Vec<geom2d::Shape> {
        let mut out = vec![];
        for (t, tr) in q.tracks.iter().enumerate().filter(|(_, tr)| tr.net == net && tr.layer == layer) {
            for s in 0..tr.points.len() - 1 {
                out.push(geom2d::item_shape(q, BoardItem::TrackSeg { track: t, seg: s }, layer));
            }
        }
        out
    }

    /// Smallest copper distance (mm) between the segments of `a` and of `b` on `layer`.
    fn min_gap(q: &Pcb, a: NetId, b: NetId, layer: Layer) -> f64 {
        let (sa, sb) = (seg_shapes(q, a, layer), seg_shapes(q, b, layer));
        let mut best = f64::INFINITY;
        for x in &sa {
            for y in &sb {
                best = best.min(geom2d::distance(x, y).0.mm64());
            }
        }
        best
    }

    /// The board with the results added (as the caller would add them).
    fn with(p: &Pcb, pair: &(RouteResult, RouteResult)) -> Pcb {
        let mut q = p.clone();
        q.tracks.extend(pair.0.tracks.iter().cloned());
        q.tracks.extend(pair.1.tracks.iter().cloned());
        q
    }

    fn mm_pts(t: &Track) -> Vec<(f64, f64)> {
        t.points.iter().map(|q| (q[0].mm64(), q[1].mm64())).collect()
    }

    /// Straight pair along y = 30: P pad at (10, 30.2) and (30, 30.2), N pads at y = 29.8.
    fn straight(p: &Pcb, pn: NetId, nn: NetId) -> Option<(RouteResult, RouteResult)> {
        route_pair(p, pn, nn, pt(10.0, 30.2), pt(10.0, 29.8), pt(30.0, 30.2), pt(30.0, 29.8))
    }

    #[test]
    fn straight_pair_on_an_empty_board_keeps_the_gap_exactly() {
        let (p, ids) = board(&["DP_P", "DP_N"]);
        let r = straight(&p, ids[0], ids[1]).expect("a pair");
        assert_eq!(r.0.tracks.len(), 1);
        assert_eq!(r.1.tracks.len(), 1);
        assert_eq!(r.0.tracks[0].net, ids[0]);
        assert_eq!(r.1.tracks[0].net, ids[1]);
        assert_eq!(r.0.tracks[0].width, mm(0.2), "DiffPairsRouting width");
        // P at y = 30.2 and N at y = 29.8, both straight from x = 10 to x = 30.
        for (t, y) in [(&r.0.tracks[0], 30.2), (&r.1.tracks[0], 29.8)] {
            // Stubs add collinear points; the run is still straight from x = 10 to x = 30.
            let pts = mm_pts(t);
            assert!((pts[0].0 - 10.0).abs() < 1e-6 && (pts.last().unwrap().0 - 30.0).abs() < 1e-6, "{pts:?}");
            assert!(pts.iter().all(|q| (q.1 - y).abs() < 1e-6), "{pts:?}");
        }
        let q = with(&p, &r);
        let gap = min_gap(&q, ids[0], ids[1], Layer::Top);
        assert!((gap - 0.2).abs() < 0.001, "P-N gap {gap} mm, want 0.2 (rule gap)");
        assert!((r.0.length_mm - 20.0).abs() < 1e-3 && (r.1.length_mm - 20.0).abs() < 1e-3);
    }

    #[test]
    fn offset_of_a_90_degree_turn_keeps_the_spacing_and_the_inner_leg_is_shorter() {
        // East 20 mm, then north 20 mm: a left turn, so P (left) is the inner side.
        let c: Vec<P> = [pt(10.0, 30.0), pt(30.0, 30.0), pt(30.0, 50.0)].iter().map(|&q| pf(q)).collect();
        let d = 0.2e6;
        let p = offset(&c, d).expect("P");
        let n = offset(&c, -d).expect("N");
        // Inner corner for P at (29.8, 30.2); outer corner for N at (30.2, 29.8).
        assert!(dist(p[1], [29.8e6, 30.2e6]) < 1.0, "{p:?}");
        assert!(dist(n[1], [30.2e6, 29.8e6]) < 1.0, "{n:?}");
        let len = |v: &[P]| v.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
        let (lp, ln) = (len(&p), len(&n));
        assert!((lp - 39.6e6).abs() < 1.0 && (ln - 40.4e6).abs() < 1.0, "lengths {lp} {ln}");
        assert!(lp < ln, "inner shorter");
        // Spacing 2d (= width + gap = 0.4 mm) on both legs.
        assert!(((p[0][1] - n[0][1]).abs() - 0.4e6).abs() < 1.0);
        assert!(((p[2][0] - n[2][0]).abs() - 0.4e6).abs() < 1.0);
    }

    /// The pair turns 90° (east, then north at the end pads) around a wall of another net that
    /// blocks the diagonal. Every leg keeps the gap, and P and N keep the clearance to the wall.
    #[test]
    fn pair_turns_90_degrees_around_a_wall() {
        let (mut p, ids) = board(&["DP_P", "DP_N", "WALL"]);
        wire(&mut p, ids[2], Layer::Top, &[(18.0, 35.0), (18.0, 60.0)]);
        wire(&mut p, ids[2], Layer::Bottom, &[(18.0, 35.0), (18.0, 60.0)]);
        // Start pads square to east (P on the left of travel), end pads square to north: a left
        // turn, so P is on the west (left) side at the end too.
        let r = route_pair(&p, ids[0], ids[1], pt(10.0, 30.2), pt(10.0, 29.8), pt(29.8, 50.0), pt(30.2, 50.0)).expect("a bent pair");
        let q = with(&p, &r);
        let layer = r.0.tracks[0].layer;
        let gap = min_gap(&q, ids[0], ids[1], layer);
        assert!((gap - 0.2).abs() < 0.001, "P-N gap {gap}");
        assert!(min_gap(&q, ids[0], ids[2], layer) >= 0.2 - 1e-6, "P clears the wall");
        assert!(min_gap(&q, ids[1], ids[2], layer) >= 0.2 - 1e-6, "N clears the wall");
        // The turn: some leg runs east-west and some leg runs north-south.
        let pts = mm_pts(&r.0.tracks[0]);
        let horiz = pts.windows(2).any(|w| (w[0].1 - w[1].1).abs() < 1e-6 && (w[0].0 - w[1].0).abs() > 1.0);
        let vert = pts.windows(2).any(|w| (w[0].0 - w[1].0).abs() < 1e-6 && (w[0].1 - w[1].1).abs() > 1.0);
        assert!(horiz && vert, "{pts:?}");
    }

    /// A block of another net on both layers, between the pads: the pair goes around its end
    /// with its gap kept on every leg and the clearance to the block kept.
    #[test]
    fn pair_detours_around_a_block() {
        let (mut p, ids) = board(&["DP_P", "DP_N", "BLOCK"]);
        wire(&mut p, ids[2], Layer::Top, &[(20.0, 20.0), (20.0, 40.0)]);
        wire(&mut p, ids[2], Layer::Bottom, &[(20.0, 20.0), (20.0, 40.0)]);
        let r = straight(&p, ids[0], ids[1]).expect("a detour");
        let layer = r.0.tracks[0].layer;
        assert!(r.0.length_mm > 20.5, "P detours, length {}", r.0.length_mm);
        assert!(r.1.length_mm > 20.5, "N detours, length {}", r.1.length_mm);
        let q = with(&p, &r);
        assert!((min_gap(&q, ids[0], ids[1], layer) - 0.2).abs() < 0.001, "P-N gap");
        assert!(min_gap(&q, ids[0], ids[2], layer) >= 0.2 - 1e-6, "P clears the block");
        assert!(min_gap(&q, ids[1], ids[2], layer) >= 0.2 - 1e-6, "N clears the block");
    }

    #[test]
    fn one_blocked_layer_routes_on_the_other_or_detours_on_the_same() {
        // Only the Top layer is blocked. The pair routes on Top around the block, or on Bottom
        // straight; either way the gap is exact on the layer it uses.
        let (mut p, ids) = board(&["DP_P", "DP_N", "BLOCK"]);
        wire(&mut p, ids[2], Layer::Top, &[(20.0, 20.0), (20.0, 40.0)]);
        let r = straight(&p, ids[0], ids[1]).expect("a route");
        let layer = r.0.tracks[0].layer;
        if layer == Layer::Bottom {
            assert!((r.0.length_mm - 20.0).abs() < 1e-3);
        } else {
            assert!(r.0.length_mm > 20.0);
        }
        let q = with(&p, &r);
        assert!((min_gap(&q, ids[0], ids[1], layer) - 0.2).abs() < 0.001);
    }

    #[test]
    fn blocked_pair_returns_none() {
        let (mut p, ids) = board(&["DP_P", "DP_N", "FENCE"]);
        // A closed box of another net around the start, on both layers.
        let ring = [(5.0, 5.0), (15.0, 5.0), (15.0, 15.0), (5.0, 15.0), (5.0, 5.0)];
        wire(&mut p, ids[2], Layer::Top, &ring);
        wire(&mut p, ids[2], Layer::Bottom, &ring);
        let r = route_pair(&p, ids[0], ids[1], pt(10.0, 10.2), pt(10.0, 9.8), pt(50.0, 50.2), pt(50.0, 49.8));
        assert!(r.is_none());
    }
}
