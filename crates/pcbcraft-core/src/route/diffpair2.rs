//! Differential pairs on several layers. Builds on `diffpair` (one copper layer, no
//! vias, the pair's centre line offset to P and N):
//!
//! - Width and gap per layer: the impedance profile that applies to the pair (its `applies_to`
//!   names the pair, else the net class of P or N) gives the track width of each layer it configures;
//!   a layer it does not configure gets the width solved for the profile target. Without a profile,
//!   the DiffPairsRouting rule gives width and gap.
//! - Layer change: a connection that has no clear single-layer route is routed as two halves joined
//!   by a pair of vias placed side by side across the direction of travel (pitch = via diameter +
//!   the Clearance rule). The span of the vias is a drill pair of the stackup, chosen for both layers.
//!   One layer change per connection.
//! - Checks (`check_pair`): the P and N lengths, their skew (the input for length tuning), the
//!   uncoupled length (copper of one net with no partner at the pair spacing, fan-outs included) against
//!   the rule's `max_uncoupled`, and the copper gaps of P and N closer than the gap of their layer.

use super::diffpair::{self, connections, dist, left, mid, net_props, pf, search_board, tp, Ends, MERGE_NM, P};
use super::request_for;
use crate::board::{geom2d, hdi, impedance, length, padgeom, prim};
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, DiffPair, DrillPair, ImpedanceLayer, ImpedanceProfile, Layer, NetId, Pcb, Track, Via};
use crate::units::{Nm, Pt};

/// Couplings within this distance of the nominal pair spacing count as coupled (nm, 0.1 mm).
const COUPLING_TOL_NM: f64 = 100_000.0;
/// Sample step along a segment for the uncoupled length (nm, 0.1 mm).
const SAMPLE_NM: f64 = 100_000.0;
/// Layer-change candidates: where along the pair the via pair sits, the sideways shifts (in pitches)
/// and the side of P, tried in this order.
const VIA_T: [f64; 5] = [0.5, 0.35, 0.65, 0.2, 0.8];
const VIA_LAT: [f64; 3] = [0.0, 1.0, -1.0];
/// Extra centre-to-centre distance of the via pair over diameter + Clearance (nm, 10 um).
const VIA_PITCH_MARGIN_NM: f64 = 10_000.0;
/// Tolerance of the gap check (nm, 1 um): the gap is measured exactly on the track centre lines
/// (`board::prim`), so only the rounding of the integer nanometre coordinates is left.
const GAP_TOL_NM: f64 = 1_000.0;

/// Width and gap of a pair on one layer, and where they come from.
#[derive(Clone, Debug, PartialEq)]
pub struct PairGeom {
    pub width: Nm,
    pub gap: Nm,
    /// "profile 'X'", "profile 'X' (solved)" or "rule DiffPairsRouting".
    pub source: String,
}

/// One routed connection of a pair: the P and N tracks, the two vias of a layer change (none on
/// one layer), the layers used and the geometry of each.
#[derive(Clone, Debug)]
pub struct ConnRoute {
    pub p: Vec<Track>,
    pub n: Vec<Track>,
    pub vias: Vec<Via>,
    pub layers: Vec<Layer>,
    pub geoms: Vec<(Layer, PairGeom)>,
}

/// What `route_pair_ml` did for a pair.
#[derive(Clone, Debug, Default)]
pub struct PairMlReport {
    pub pair: String,
    pub connections: usize,
    pub tracks_added: usize,
    pub vias_added: usize,
    pub layer_changes: usize,
    pub routes: Vec<ConnRoute>,
}

/// A place where P and N copper come closer than the gap of their layer.
#[derive(Clone, Debug, PartialEq)]
pub struct GapViolation {
    pub layer: Layer,
    pub required_mm: f64,
    pub found_mm: f64,
}

/// Coupling and matching report of one pair (all connections of P and N together).
#[derive(Clone, Debug, PartialEq)]
pub struct PairCheck {
    pub pair: String,
    pub p_mm: f64,
    pub n_mm: f64,
    /// |P length - N length| in mm: the skew that length tuning must remove.
    pub skew_mm: f64,
    /// Length of the coupled copper of the shorter of P and N (mm).
    pub coupled_mm: f64,
    /// Larger of the uncoupled lengths of P and N (mm).
    pub uncoupled_mm: f64,
    /// The rule's `max_uncoupled` (mm).
    pub max_uncoupled_mm: f64,
    pub uncoupled_ok: bool,
    pub gap_violations: Vec<GapViolation>,
}

// ---------------------------------------------------------------------------------------------
// Width and gap
// ---------------------------------------------------------------------------------------------

/// The impedance profile that applies to the pair: one naming the pair, else one naming the net
/// class of P or N (the `applies_to` list of each profile).
pub fn profile_for_pair<'a>(pcb: &'a Pcb, dp: &DiffPair) -> Option<&'a ImpedanceProfile> {
    let profiles = &pcb.stackup.impedance;
    let names = |p: &ImpedanceProfile, s: &str| p.applies_to.iter().any(|a| a.trim().eq_ignore_ascii_case(s));
    if let Some(p) = profiles.iter().find(|p| names(p, &dp.name)) {
        return Some(p);
    }
    let classes: Vec<String> = [dp.positive, dp.negative].iter().filter_map(|&n| pcb.net(n)).map(|n| n.class.clone()).collect();
    profiles.iter().find(|p| classes.iter().any(|c| names(p, c)))
}

/// Width and gap of the pair on `layer`: the applying profile's enabled entry for the layer (its gap
/// when it has one, else the rule's), or the width solved for the profile target on this layer's
/// reference planes; the DiffPairsRouting rule when no profile applies or none can be solved.
pub fn pair_geom(pcb: &Pcb, dp: &DiffPair, layer: Layer) -> PairGeom {
    let (rw, rg, _) = pcb.rules.diff_pair(&net_props(pcb, dp.positive));
    let rule = PairGeom {
        width: rw,
        gap: rg,
        source: "rule DiffPairsRouting".into(),
    };
    let Some(prof) = profile_for_pair(pcb, dp) else {
        return rule;
    };
    if let Some(g) = prof.layers.iter().find(|g| g.layer == layer && g.enabled && g.width > Nm::ZERO) {
        let gap = if g.gap > Nm::ZERO { g.gap } else { rg };
        return PairGeom {
            width: g.width,
            gap,
            source: format!("profile '{}'", prof.name),
        };
    }
    let (above, below) = impedance::default_refs(&pcb.stackup, layer);
    let geom = ImpedanceLayer {
        layer,
        enabled: true,
        width: rw,
        gap: rg,
        coplanar_gap: Nm::ZERO,
        ref_above: above,
        ref_below: below,
    };
    match impedance::solve_width(&pcb.stackup, prof.kind, &geom, prof.target_ohm as f64) {
        Some(w) => PairGeom {
            width: w,
            gap: rg,
            source: format!("profile '{}' (solved)", prof.name),
        },
        None => rule,
    }
}

// ---------------------------------------------------------------------------------------------
// Copper at a point
// ---------------------------------------------------------------------------------------------

/// Whether `at` lies inside the bounding box of `shape` (1 µm tolerance).
fn inside(shape: &geom2d::Shape, at: P) -> bool {
    shape.iter().any(|poly| {
        if poly.outer.is_empty() {
            return false;
        }
        let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
        for q in &poly.outer {
            let p = pf(*q);
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (0..2).all(|k| at[k] >= lo[k] - MERGE_NM && at[k] <= hi[k] + MERGE_NM)
    })
}

/// Copper layers where `net` has copper at `at`: a pad of the net covering the point, a track end
/// there, or a via of the net (its span). Copper order, top to bottom.
pub fn layers_at(pcb: &Pcb, net: NetId, at: P) -> Vec<Layer> {
    let cu = pcb.stackup.copper_layers();
    let near = |q: Pt| dist(pf(q), at) <= MERGE_NM;
    let mut found: Vec<Layer> = vec![];
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pd) in def.pads.iter().enumerate() {
            if pcb.pad_net(f, &pd.number) != net {
                continue;
            }
            for &l in &cu {
                if inside(&padgeom::pad_shape_on(pcb, fi, pi, l), at) {
                    found.push(l);
                }
            }
        }
    }
    for t in pcb.tracks.iter().filter(|t| t.net == net && cu.contains(&t.layer)) {
        if t.points.first().is_some_and(|&q| near(q)) || t.points.last().is_some_and(|&q| near(q)) {
            found.push(t.layer);
        }
    }
    for v in pcb.vias.iter().filter(|v| v.net == net && near(v.pos)) {
        found.extend(v.layers(&pcb.stackup));
    }
    cu.into_iter().filter(|l| found.contains(l)).collect()
}

/// The layers of `allow` (not planes) where both ends of a connection have copper.
fn both_layers(pcb: &Pcb, p: NetId, a_p: Pt, n: NetId, a_n: Pt, allow: &[Layer]) -> Vec<Layer> {
    let planes = pcb.stackup.plane_layers();
    let (lp, ln) = (layers_at(pcb, p, pf(a_p)), layers_at(pcb, n, pf(a_n)));
    lp.into_iter().filter(|l| ln.contains(l) && allow.contains(l) && !planes.contains(l)).collect()
}

// ---------------------------------------------------------------------------------------------
// Routing
// ---------------------------------------------------------------------------------------------

/// The via of the pair at `at` for net `net`, spanning the drill pair `span`.
fn via_at(at: P, net: NetId, dia: Nm, hole: Nm, span: &DrillPair) -> Via {
    Via {
        pos: tp(at),
        dia,
        hole,
        net,
        from: span.from,
        to: span.to,
        ..Default::default()
    }
}

/// Whether the new tracks keep the gap of their layer to the copper of the partner net already on
/// the board (the two connections of a pair must not come closer than the pair gap either).
fn cross_ok(pcb: &Pcb, p: NetId, n: NetId, new: &[Track], gap: &dyn Fn(Layer) -> Nm) -> bool {
    let mut q = pcb.clone();
    let first = q.tracks.len();
    q.tracks.extend(new.iter().cloned());
    for i in first..q.tracks.len() {
        let (net, layer, segs) = (q.tracks[i].net, q.tracks[i].layer, q.tracks[i].points.len().saturating_sub(1));
        let partner = if net == p { n } else { p };
        let need = gap(layer).0 as f64;
        let own: Vec<_> = (0..segs)
            .map(|s| geom2d::item_shape(&q, BoardItem::TrackSeg { track: i, seg: s }, layer))
            .collect();
        for j in 0..first {
            if q.tracks[j].net != partner || q.tracks[j].layer != layer {
                continue;
            }
            for s in 0..q.tracks[j].points.len().saturating_sub(1) {
                let b = geom2d::item_shape(&q, BoardItem::TrackSeg { track: j, seg: s }, layer);
                if own.iter().any(|a| (geom2d::distance(a, &b).0 .0 as f64) + MERGE_NM < need) {
                    return false;
                }
            }
        }
    }
    true
}

/// Whether the new vias keep the Clearance rule to every item of another net (own pair included)
/// on each layer they reach. `tracks` are the new tracks of the connection.
fn clear_vias(pcb: &Pcb, tracks: &[Track], vias: &[Via]) -> bool {
    let mut q = pcb.clone();
    q.tracks.extend(tracks.iter().cloned());
    let first = q.vias.len();
    q.vias.extend(vias.iter().cloned());
    let items = geom2d::all_items(&q);
    for i in first..q.vias.len() {
        let v = q.vias[i].clone();
        for layer in v.layers(&q.stackup) {
            let vs = geom2d::item_shape(&q, BoardItem::Via(i), layer);
            if vs.is_empty() {
                continue;
            }
            let mine = ObjectProps {
                layer: Some(layer),
                ..net_props(&q, v.net)
            };
            for &it in &items {
                if it == BoardItem::Via(i) || diffpair::item_net(&q, it) == v.net {
                    continue;
                }
                let s = geom2d::item_shape(&q, it, layer);
                if s.is_empty() {
                    continue;
                }
                if geom2d::distance(&vs, &s).0 < q.rules.clearance(&mine, &q.item_props(it)) {
                    return false;
                }
            }
        }
    }
    true
}

/// Routes one connection `[P start, N start, P end, N end]`: first on one layer where both ends have
/// copper, else as two halves joined by a via pair. None when neither works on the allowed layers.
fn route_connection(pcb: &Pcb, dp: &DiffPair, c: [Pt; 4], allow: &[Layer]) -> Option<ConnRoute> {
    let (p, n) = (dp.positive, dp.negative);
    let [ps, ns, pe, ne] = c;
    let search = search_board(pcb, p, n);
    let gap_of = |l: Layer| pair_geom(pcb, dp, l).gap;
    let geom_pair = |l: Layer| {
        let g = pair_geom(pcb, dp, l);
        (g.width.0 as f64, g.gap.0 as f64)
    };
    let e = Ends {
        p_start: pf(ps),
        n_start: pf(ns),
        p_end: pf(pe),
        n_end: pf(ne),
    };
    let sl = both_layers(pcb, p, ps, n, ns, allow);
    let el = both_layers(pcb, p, pe, n, ne, allow);

    // One layer.
    for &l in sl.iter().filter(|l| el.contains(l)) {
        let Some((rp, rn)) = diffpair::route_on_layer(pcb, &search, p, n, &e, geom_pair(l), l) else {
            continue;
        };
        let all: Vec<Track> = rp.tracks.iter().chain(&rn.tracks).cloned().collect();
        if cross_ok(pcb, p, n, &all, &gap_of) {
            return Some(ConnRoute {
                p: rp.tracks,
                n: rn.tracks,
                vias: vec![],
                layers: vec![l],
                geoms: vec![(l, pair_geom(pcb, dp, l))],
            });
        }
    }

    // Two layers: the centre line runs straight from the start pads to the end pads, with the via
    // pair across it at a point between them.
    let (cs, ce) = (mid(pf(ps), pf(ns)), mid(pf(pe), pf(ne)));
    let u = super::diffpair::unit(sub2(ce, cs))?;
    let lu = left(u);
    let sgn0 = if dot2(sub2(pf(ps), cs), lu) >= 0.0 { 1.0 } else { -1.0 };
    let gap_via = pcb.rules.clearance(&net_props(pcb, p), &net_props(pcb, n));
    for &l1 in &sl {
        for &l2 in &el {
            if l1 == l2 {
                continue;
            }
            let Some(span) = hdi::choose_span(&pcb.stackup, l1, l2) else {
                continue;
            };
            let req = request_for(pcb, p, ps, l1, pe, vec![l2]);
            let (vd, vh) = hdi::size_for_span(pcb, Some(&span), req.via_dia, req.via_hole);
            // Via diameter + the Clearance rule (+ VIA_PITCH_MARGIN_NM): with the pair gap equal to
            // the Clearance, a via then sits exactly at the clearance from the partner track, so the
            // margin keeps it clear after rounding.
            let pitch = (vd.0 + gap_via.0) as f64 + VIA_PITCH_MARGIN_NM;
            let (g1, g2) = (geom_pair(l1), geom_pair(l2));
            for &t in &VIA_T {
                for &lat in &VIA_LAT {
                    for &sg in &[sgn0, -sgn0] {
                        let cv = add2(add2(cs, scale2(sub2(ce, cs), t)), scale2(lu, lat * pitch));
                        // The vias sit at the via pitch across the centre line; each half runs to the
                        // pair spacing of its own layer, and the tracks fan out to the vias at the end.
                        let (vp, vn) = (add2(cv, scale2(lu, sg * pitch / 2.0)), sub2(cv, scale2(lu, sg * pitch / 2.0)));
                        let (d1, d2) = ((g1.0 + g1.1) / 2.0, (g2.0 + g2.1) / 2.0);
                        let at1 = |k: f64| (add2(cv, scale2(lu, sg * k)), sub2(cv, scale2(lu, sg * k)));
                        let (pe1, ne1) = at1(d1);
                        let (ps2, ns2) = at1(d2);
                        let e1 = Ends {
                            p_start: e.p_start,
                            n_start: e.n_start,
                            p_end: pe1,
                            n_end: ne1,
                        };
                        let e2 = Ends {
                            p_start: ps2,
                            n_start: ns2,
                            p_end: e.p_end,
                            n_end: e.n_end,
                        };
                        let Some((ap, an)) = diffpair::route_on_layer(pcb, &search, p, n, &e1, g1, l1) else {
                            continue;
                        };
                        let Some((bp, bn)) = diffpair::route_on_layer(pcb, &search, p, n, &e2, g2, l2) else {
                            continue;
                        };
                        let (mut p1, mut p2) = (ap.tracks, bp.tracks);
                        let (mut n1, mut n2) = (an.tracks, bn.tracks);
                        if p1.len() != 1 || p2.len() != 1 || n1.len() != 1 || n2.len() != 1 {
                            continue;
                        }
                        p1[0].points.push(tp(vp));
                        p2[0].points.insert(0, tp(vp));
                        n1[0].points.push(tp(vn));
                        n2[0].points.insert(0, tp(vn));
                        let ptr: Vec<Track> = p1.into_iter().chain(p2).collect();
                        let ntr: Vec<Track> = n1.into_iter().chain(n2).collect();
                        let vias = vec![via_at(vp, p, vd, vh, &span), via_at(vn, n, vd, vh, &span)];
                        let all: Vec<Track> = ptr.iter().chain(&ntr).cloned().collect();
                        if clear_vias(pcb, &all, &vias) && cross_ok(pcb, p, n, &all, &gap_of) {
                            return Some(ConnRoute {
                                p: ptr,
                                n: ntr,
                                vias,
                                layers: vec![l1, l2],
                                geoms: vec![(l1, pair_geom(pcb, dp, l1)), (l2, pair_geom(pcb, dp, l2))],
                            });
                        }
                    }
                }
            }
        }
    }
    None
}

/// Routes every connection of the pair `pair_name` on the board, on the layers `allow_layers` (empty =
/// all copper layers), and adds the tracks and vias. Width and gap per layer come from `pair_geom`.
/// On failure the board is left unchanged.
pub fn route_pair_ml(pcb: &mut Pcb, pair_name: &str, allow_layers: &[Layer]) -> Result<PairMlReport, String> {
    let name = pair_name.trim();
    let dp = pcb
        .diff_pairs
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or_else(|| format!("No differential pair called '{name}'"))?;
    let allow: Vec<Layer> = if allow_layers.is_empty() {
        pcb.stackup.copper_layers()
    } else {
        allow_layers.to_vec()
    };
    let conns = connections(pcb, &dp)?;
    let before = pcb.clone();
    let mut rep = PairMlReport {
        pair: dp.name.clone(),
        ..Default::default()
    };
    for c in conns {
        match route_connection(pcb, &dp, c, &allow) {
            Some(r) => {
                rep.connections += 1;
                rep.tracks_added += r.p.len() + r.n.len();
                rep.vias_added += r.vias.len();
                rep.layer_changes += r.vias.len() / 2;
                pcb.tracks.extend(r.p.iter().cloned());
                pcb.tracks.extend(r.n.iter().cloned());
                pcb.vias.extend(r.vias.iter().cloned());
                rep.routes.push(r);
            }
            None => {
                *pcb = before;
                return Err(format!(
                    "No clear route for '{}' between ({}, {}) and ({}, {}) on {} allowed copper layer(s); a layer change needs a drill span of the stackup",
                    dp.name,
                    c[0][0].mm64(),
                    c[0][1].mm64(),
                    c[2][0].mm64(),
                    c[2][1].mm64(),
                    allow.len()
                ));
            }
        }
    }
    Ok(rep)
}

// ---------------------------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------------------------

/// Track segments of `net` as (layer, start, end) in nanometres.
fn segs(pcb: &Pcb, net: NetId) -> Vec<(Layer, P, P)> {
    pcb.tracks
        .iter()
        .filter(|t| t.net == net)
        .flat_map(|t| t.points.windows(2).map(move |w| (t.layer, pf(w[0]), pf(w[1]))))
        .collect()
}

/// Distance from `q` to the segment `a`..`b` (nm).
fn point_seg(q: P, a: P, b: P) -> f64 {
    let ab = sub2(b, a);
    let l2 = dot2(ab, ab);
    let t = if l2 <= 0.0 { 0.0 } else { (dot2(sub2(q, a), ab) / l2).clamp(0.0, 1.0) };
    dist(q, add2(a, scale2(ab, t)))
}

/// Length (mm) of the copper of `net` that has no copper of `partner` on the same layer at the pair
/// spacing (width + gap of that layer, within 0.1 mm). Sampled along each segment.
fn uncoupled_mm(pcb: &Pcb, dp: &DiffPair, net: NetId, partner: NetId) -> f64 {
    let other = segs(pcb, partner);
    let mut total = 0.0;
    for (layer, a, b) in segs(pcb, net) {
        let len = dist(a, b);
        if len == 0.0 {
            continue;
        }
        let g = pair_geom(pcb, dp, layer);
        let nominal = (g.width.0 + g.gap.0) as f64;
        let steps = (len / SAMPLE_NM).ceil().max(1.0) as usize;
        let step = len / steps as f64;
        for i in 0..steps {
            let t = (i as f64 + 0.5) / steps as f64;
            let q = add2(a, scale2(sub2(b, a), t));
            let nearest = other
                .iter()
                .filter(|(l, _, _)| *l == layer)
                .map(|&(_, c, d)| point_seg(q, c, d))
                .fold(f64::INFINITY, f64::min);
            if !(nearest.is_finite() && (nearest - nominal).abs() <= COUPLING_TOL_NM) {
                total += step;
            }
        }
    }
    total / 1e6
}

/// Copper gaps of P and N closer than the gap of their layer (edge to edge, 1 µm tolerance), one
/// entry per layer with the smallest distance found.
fn gap_violations(pcb: &Pcb, dp: &DiffPair) -> Vec<GapViolation> {
    let mut out = vec![];
    for layer in pcb.stackup.copper_layers() {
        let need = pair_geom(pcb, dp, layer).gap.0 as f64;
        let prims = |net: NetId| -> Vec<prim::Prim> {
            let mut v = vec![];
            for (t, tr) in pcb.tracks.iter().enumerate().filter(|(_, tr)| tr.net == net && tr.layer == layer) {
                for s in 0..tr.points.len().saturating_sub(1) {
                    v.extend(prim::item_prim(pcb, BoardItem::TrackSeg { track: t, seg: s }, layer));
                }
            }
            v
        };
        let (sp, sn) = (prims(dp.positive), prims(dp.negative));
        let mut best = f64::INFINITY;
        for a in &sp {
            for b in &sn {
                best = best.min(prim::distance(a, b).0 .0 as f64);
            }
        }
        if best.is_finite() && best + GAP_TOL_NM < need {
            out.push(GapViolation {
                layer,
                required_mm: need / 1e6,
                found_mm: best / 1e6,
            });
        }
    }
    out
}

/// |length P - length N| in mm: the skew of a pair before any length tuning.
pub fn pair_skew_mm(pcb: &Pcb, dp: &DiffPair) -> f64 {
    (length::net_length(pcb, dp.positive) - length::net_length(pcb, dp.negative)).abs()
}

/// The coupling and matching report of one pair.
pub fn check_pair(pcb: &Pcb, dp: &DiffPair) -> PairCheck {
    let p_mm = length::net_length(pcb, dp.positive);
    let n_mm = length::net_length(pcb, dp.negative);
    let unc_p = uncoupled_mm(pcb, dp, dp.positive, dp.negative);
    let unc_n = uncoupled_mm(pcb, dp, dp.negative, dp.positive);
    let max = pcb.rules.diff_pair(&net_props(pcb, dp.positive)).2.mm64();
    let uncoupled = unc_p.max(unc_n);
    PairCheck {
        pair: dp.name.clone(),
        p_mm,
        n_mm,
        skew_mm: (p_mm - n_mm).abs(),
        coupled_mm: (p_mm - unc_p).min(n_mm - unc_n).max(0.0),
        uncoupled_mm: uncoupled,
        max_uncoupled_mm: max,
        uncoupled_ok: uncoupled <= max + 1e-9,
        gap_violations: gap_violations(pcb, dp),
    }
}

/// `check_pair` for every pair of the board.
pub fn check_all(pcb: &Pcb) -> Vec<PairCheck> {
    pcb.diff_pairs.iter().map(|dp| check_pair(pcb, dp)).collect()
}

fn sub2(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn add2(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
}

fn scale2(a: P, k: f64) -> P {
    [a[0] * k, a[1] * k]
}

fn dot2(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::length::add_diff_pair;
    use crate::drc::{self, DrcOptions};
    use crate::model::{Footprint, FootprintDef, ImpedanceKind, PadDef, PadLayers, PadShape, Stackup};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// Smallest copper distance (mm) between the segments of `a` and of `b` on `layer`.
    fn min_gap(q: &Pcb, a: NetId, b: NetId, layer: Layer) -> f64 {
        let prims = |net: NetId| -> Vec<prim::Prim> {
            let mut v = vec![];
            for (t, tr) in q.tracks.iter().enumerate().filter(|(_, tr)| tr.net == net && tr.layer == layer) {
                for s in 0..tr.points.len() - 1 {
                    v.extend(prim::item_prim(q, BoardItem::TrackSeg { track: t, seg: s }, layer));
                }
            }
            v
        };
        let (sa, sb) = (prims(a), prims(b));
        let mut best = f64::INFINITY;
        for x in &sa {
            for y in &sb {
                best = best.min(prim::distance(x, y).0.mm64());
            }
        }
        best
    }

    fn pad(num: &str, x: f64, y: f64, layers: PadLayers) -> PadDef {
        PadDef {
            number: num.into(),
            pos: [mm(x), mm(y)],
            size: [mm(0.2), mm(0.2)],
            shape: PadShape::Rect,
            hole: Nm::ZERO,
            layers,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: Nm::ZERO,
            ..Default::default()
        }
    }

    /// A 4-layer board with the pair DP (P, N). Footprint A at x = 10 has its pads on `la`,
    /// footprint B at x = 30 on `lb`; pad 1 (P) at y + 0.2 and pad 2 (N) at y - 0.2, with y = 30.
    fn two_footprints(la: PadLayers, lb: PadLayers) -> (Pcb, NetId, NetId) {
        two_footprints_at(la, lb, 0.2, 0.2)
    }

    /// As `two_footprints`, with the pads of A at y +- `half_a` and those of B at y +- `half_b`.
    fn two_footprints_at(la: PadLayers, lb: PadLayers, half_a: f64, half_b: f64) -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb {
            stackup: Stackup::with_copper_layers(4),
            ..Default::default()
        };
        let (p, n) = (pcb.add_net("DP_P", "Default"), pcb.add_net("DP_N", "Default"));
        for (name, layers, x, half) in [("FA", la, 10.0, half_a), ("FB", lb, 30.0, half_b)] {
            pcb.fp_defs.insert(
                name.into(),
                FootprintDef {
                    layers: Default::default(),
                    name: name.into(),
                    description: String::new(),
                    prefix: "U".into(),
                    pads: vec![pad("1", 0.0, half, layers), pad("2", 0.0, -half, layers)],
                    graphics: vec![],
                    courtyard: [[mm(-2.0), mm(-2.0)], [mm(2.0), mm(2.0)]],
                    npth: vec![],
                    bodies: vec![],
                    show_designator: false,
                    ..Default::default()
                },
            );
            pcb.footprints.push(Footprint {
                pad_connect: vec![],
                pad_classes: vec![],
                uid: 0,
                footprint: name.into(),
                designator: name.into(),
                comment: String::new(),
                pos: [mm(x), mm(30.0)],
                rot_deg: 0.0,
                bottom: false,
                component: String::new(),
                locked: false,
                pad_nets: vec![("1".into(), p), ("2".into(), n)],
                sch_uid: 0,
                designator_style: None,
                designator_offset: None,
                designator_rot: 0.0,
                show_designator: None,
                hide_comment: false,
            });
        }
        add_diff_pair(&mut pcb, "DP", "DP_P", "DP_N").expect("pair");
        (pcb, p, n)
    }

    fn dp_of(pcb: &Pcb) -> DiffPair {
        pcb.diff_pairs[0].clone()
    }

    fn wire(p: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.2),
            points: pts.iter().map(|&(x, y)| [mm(x), mm(y)]).collect(),
            net,
        });
    }

    fn profile(name: &str, applies: &str, layers: Vec<ImpedanceLayer>) -> ImpedanceProfile {
        ImpedanceProfile {
            name: name.into(),
            kind: ImpedanceKind::Differential,
            target_ohm: 100.0,
            tolerance_pct: 10.0,
            layers,
            applies_to: vec![applies.into()],
        }
    }

    fn entry(layer: Layer, width: f64, gap: f64) -> ImpedanceLayer {
        ImpedanceLayer {
            layer,
            enabled: true,
            width: mm(width),
            gap: mm(gap),
            coplanar_gap: Nm::ZERO,
            ref_above: None,
            ref_below: None,
        }
    }

    #[test]
    fn top_to_bottom_pair_uses_a_via_pair_with_the_gap_kept_on_both_layers() {
        let (mut pcb, p, n) = two_footprints(PadLayers::Top, PadLayers::Bottom);
        let rep = route_pair_ml(&mut pcb, "dp", &[]).expect("routes on two layers");
        assert_eq!(rep.connections, 1);
        assert_eq!(rep.vias_added, 2, "one via per track");
        assert_eq!(rep.layer_changes, 1);
        assert_eq!(rep.routes[0].layers, vec![Layer::Top, Layer::Bottom]);
        // The via pair is side by side: centre distance = via diameter + the Clearance rule.
        let (a, b) = (&pcb.vias[0], &pcb.vias[1]);
        let clr = pcb.rules.clearance(&net_props(&pcb, p), &net_props(&pcb, n));
        let pitch = dist(pf(a.pos), pf(b.pos));
        let want = (a.dia.0 + clr.0) as f64;
        assert!(
            pitch >= want - 1.0 && pitch <= want + 50_000.0,
            "pitch {pitch} nm, want dia + clearance {want} nm"
        );
        // Through span, both vias on the same span (Top-Bottom of the default stackup).
        assert!(pcb.vias.iter().all(|v| v.from == Layer::Top && v.to == Layer::Bottom));
        // P and N each have one track on Top and one on Bottom.
        for net in [p, n] {
            for layer in [Layer::Top, Layer::Bottom] {
                assert_eq!(pcb.tracks.iter().filter(|t| t.net == net && t.layer == layer).count(), 1);
            }
        }
        // The gap is the nominal 0.2 mm on both layers, to the 1 um of GAP_TOL_NM (exact geometry).
        let top = min_gap(&pcb, p, n, Layer::Top);
        assert!((0.2 - 0.001..0.2015).contains(&top), "Top gap {top}");
        let bottom = min_gap(&pcb, p, n, Layer::Bottom);
        assert!((0.2 - 0.001..0.2015).contains(&bottom), "Bottom gap {bottom}");
        // Matching and coupling: same length, no gap violations, uncoupled part small.
        let c = check_pair(&pcb, &dp_of(&pcb));
        assert!(c.skew_mm < 0.01, "skew {}", c.skew_mm);
        assert!(c.gap_violations.is_empty(), "{:?}", c.gap_violations);
        assert!(c.uncoupled_mm < 1.0, "uncoupled {}", c.uncoupled_mm);
        assert!(c.uncoupled_ok);
        // DRC: no clearance or connectivity problems from the new copper.
        let only: Vec<String> = ["Clearance", "ShortCircuit", "UnroutedNet"].iter().map(|s| s.to_string()).collect();
        // Nothing at all: the P-N corners sit at the nominal gap, which the DRC measures exactly.
        let v = drc::run(&pcb, &DrcOptions { only, ..Default::default() });
        let msgs: Vec<String> = v.iter().map(|x| x.message.clone()).collect();
        assert!(msgs.is_empty(), "DRC: {msgs:?}");
    }

    #[test]
    fn one_layer_when_both_ends_share_a_layer_and_no_vias() {
        let (mut pcb, _, _) = two_footprints(PadLayers::Top, PadLayers::Top);
        let rep = route_pair_ml(&mut pcb, "DP", &[]).expect("routes");
        assert_eq!(rep.vias_added, 0);
        assert_eq!(rep.routes[0].layers, vec![Layer::Top]);
    }

    #[test]
    fn allowed_layers_limit_the_layer_change() {
        let (mut pcb, _, _) = two_footprints(PadLayers::Top, PadLayers::Bottom);
        let before = pcb.tracks.len();
        assert!(route_pair_ml(&mut pcb, "DP", &[Layer::Top]).is_err());
        assert_eq!(pcb.tracks.len(), before, "board unchanged on failure");
        assert!(pcb.vias.is_empty());
    }

    #[test]
    fn profile_gives_width_and_gap_on_its_layers_and_a_solved_width_elsewhere() {
        // Pads at the pair spacing of each layer's profile entry (width + gap), so the fan-outs are square.
        let (mut pcb, p, n) = two_footprints_at(PadLayers::Top, PadLayers::Bottom, 0.275, 0.225);
        pcb.stackup.impedance = vec![profile("DIFF100", "DP", vec![entry(Layer::Top, 0.3, 0.25), entry(Layer::Bottom, 0.2, 0.25)])];
        let dp = dp_of(&pcb);
        let top = pair_geom(&pcb, &dp, Layer::Top);
        assert_eq!(top.width, mm(0.3));
        assert_eq!(top.gap, mm(0.25));
        assert_eq!(top.source, "profile 'DIFF100'");
        // A layer the profile does not configure (Mid1) gets the width solved for the 100 ohm target.
        let mid = pair_geom(&pcb, &dp, Layer::Mid(1));
        assert!(mid.source.contains("solved"), "{}", mid.source);
        let (above, below) = impedance::default_refs(&pcb.stackup, Layer::Mid(1));
        let geom = ImpedanceLayer {
            ref_above: above,
            ref_below: below,
            ..entry(Layer::Mid(1), mid.width.mm64(), mid.gap.mm64())
        };
        let z = impedance::calc(&pcb.stackup, ImpedanceKind::Differential, &geom)
            .and_then(|r| r.zdiff)
            .expect("zdiff");
        assert!((z - 100.0).abs() < 1.0, "solved width gives {z} ohm");

        let rep = route_pair_ml(&mut pcb, "DP", &[]).expect("routes");
        assert_eq!(rep.routes[0].layers, vec![Layer::Top, Layer::Bottom]);
        let top = min_gap(&pcb, p, n, Layer::Top);
        assert!((0.25 - 0.001..0.2515).contains(&top), "Top gap from the profile {top}");
        let w = pcb.tracks.iter().find(|t| t.net == p && t.layer == Layer::Top).map(|t| t.width);
        assert_eq!(w, Some(mm(0.3)), "Top track width from the profile");
    }

    #[test]
    fn profile_applies_by_net_class_too() {
        let (mut pcb, p, _) = two_footprints(PadLayers::Top, PadLayers::Top);
        let class = pcb.net(p).expect("net").class.clone();
        pcb.stackup.impedance = vec![profile("CL", &class, vec![entry(Layer::Top, 0.35, 0.3)])];
        let g = pair_geom(&pcb, &dp_of(&pcb), Layer::Top);
        assert_eq!(g.width, mm(0.35));
        assert_eq!(g.gap, mm(0.3));
    }

    #[test]
    fn lone_track_is_all_uncoupled_and_over_the_limit() {
        let (mut pcb, p, _) = two_footprints(PadLayers::Top, PadLayers::Top);
        wire(&mut pcb, p, Layer::Top, &[(10.0, 30.2), (30.0, 30.2)]);
        let c = check_pair(&pcb, &dp_of(&pcb));
        assert!((c.uncoupled_mm - 20.0).abs() < 0.01, "uncoupled {}", c.uncoupled_mm);
        assert!(!c.uncoupled_ok, "20 mm is over the 5 mm default");
        assert!((c.skew_mm - 20.0).abs() < 0.01);
        assert!((pair_skew_mm(&pcb, &dp_of(&pcb)) - 20.0).abs() < 0.01);
    }

    #[test]
    fn parallel_tracks_closer_than_the_gap_are_reported() {
        let (mut pcb, p, n) = two_footprints(PadLayers::Top, PadLayers::Top);
        wire(&mut pcb, p, Layer::Top, &[(12.0, 30.0), (28.0, 30.0)]);
        wire(&mut pcb, n, Layer::Top, &[(12.0, 29.7), (28.0, 29.7)]);
        let c = check_pair(&pcb, &dp_of(&pcb));
        assert_eq!(c.gap_violations.len(), 1, "{:?}", c.gap_violations);
        let v = &c.gap_violations[0];
        assert_eq!(v.layer, Layer::Top);
        assert!((v.required_mm - 0.2).abs() < 1e-6);
        assert!((v.found_mm - 0.1).abs() < 0.001, "found {}", v.found_mm);
    }
}
