//! Net lengths, differential pairs and matched-length groups.
//!
//! Lengths are routed copper only: track segments, copper arcs and, per via, the barrel. Straight
//! pad-to-pad distances (ratsnest) are not counted.

use crate::board::geom2d::{self, Shape};
use crate::board::xsignals;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, DiffPair, Layer, LengthGroup, NetId, Pcb, Via};
use crate::units::{Nm, Pt, NM_PER_MM};
use std::collections::HashMap;

/// Sampling step of the uncoupled-length check of a differential pair, mm.
const SAMPLE_MM: f64 = 0.1;
/// Tolerance around the nominal centre-to-centre spacing (width + gap) for a segment to count as
/// coupled, mm.
pub const COUPLING_TOL_MM: f64 = 0.1;
/// A meander bump of height h adds `2h(sqrt2 - 1)` of length over the straight run it replaces.
const BUMP_GAIN: f64 = 2.0 * (std::f64::consts::SQRT_2 - 1.0);
/// Tolerance of `tune_net` against the requested target, mm.
const TUNE_TOL_MM: f64 = 0.5;

type F2 = (f64, f64);

fn f2(p: Pt) -> F2 {
    (p[0].mm64(), p[1].mm64())
}

fn dist(a: F2, b: F2) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Distance from `p` to the segment `a`-`b` (mm).
fn point_segment_distance(p: F2, a: F2, b: F2) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

fn polyline_len(points: &[Pt]) -> f64 {
    points.windows(2).map(|w| dist(f2(w[0]), f2(w[1]))).sum()
}

/// Length of a copper arc: radius times the sweep. A sweep of 360 degrees or more is a full circle.
pub fn arc_len(radius: Nm, start_deg: f32, end_deg: f32) -> f64 {
    let sweep = (end_deg as f64 - start_deg as f64).abs();
    let sweep = if sweep >= 360.0 { 360.0 } else { sweep };
    radius.mm64() * sweep.to_radians()
}

/// Copper layers the net's tracks touch at a via (a track counts when it passes within the via
/// radius plus half its width). Pads and arcs are not considered.
fn via_layers(pcb: &Pcb, net: NetId, via: &Via) -> Vec<Layer> {
    let centre = f2(via.pos);
    let mut out: Vec<Layer> = vec![];
    for t in pcb.tracks.iter().filter(|t| t.net == net && t.layer.is_copper()) {
        if out.contains(&t.layer) {
            continue;
        }
        let reach = via.dia.mm64() / 2.0 + t.width.mm64() / 2.0;
        let touches = match t.points.as_slice() {
            [] => false,
            [only] => dist(centre, f2(*only)) <= reach,
            pts => pts.windows(2).any(|w| point_segment_distance(centre, f2(w[0]), f2(w[1])) <= reach),
        };
        if touches {
            out.push(t.layer);
        }
    }
    out
}

/// Barrel length of a via that the routed copper uses to change layer: the copper and dielectric
/// between the two outermost layers the net's tracks reach at it (mask and silkscreen rows excluded).
/// A via whose net reaches fewer than two of its layers does not change layer, so it has no barrel
/// here (0).
fn via_barrel_mm(pcb: &Pcb, via: &Via, used: &[Layer]) -> f64 {
    let spanned: Vec<(usize, Layer)> = used
        .iter()
        .filter(|l| via.on_layer(**l, &pcb.stackup))
        .filter_map(|l| pcb.stackup.copper_index(*l).map(|i| (i, *l)))
        .collect();
    let (Some(outer), Some(inner)) = (spanned.iter().min_by_key(|(i, _)| *i), spanned.iter().max_by_key(|(i, _)| *i)) else {
        return 0.0;
    };
    if spanned.len() < 2 || outer.0 == inner.0 {
        return 0.0;
    }
    crate::board::hdi::span_thickness(&pcb.stackup, outer.1, inner.1).mm64()
}

/// Routed copper length of a net, split by kind (mm): `tracks_mm` = track segments and copper arcs,
/// `via_mm` = the barrel of each via that changes layer (see `via_barrel_mm`), `total_mm` = both.
/// Pad-to-pad straight distances are not included.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NetLength {
    pub tracks_mm: f64,
    pub via_mm: f64,
    pub total_mm: f64,
}

/// The routed length of a net, split (see `NetLength`).
pub fn net_length_parts(pcb: &Pcb, net: NetId) -> NetLength {
    let tracks: f64 = pcb.tracks.iter().filter(|t| t.net == net).map(|t| polyline_len(&t.points)).sum();
    let arcs: f64 = pcb
        .arcs
        .iter()
        .filter(|a| a.net == net && a.layer.is_copper())
        .map(|a| arc_len(a.radius, a.start_deg, a.end_deg))
        .sum();
    let vias: f64 = pcb
        .vias
        .iter()
        .filter(|v| v.net == net)
        .map(|v| via_barrel_mm(pcb, v, &via_layers(pcb, net, v)))
        .sum();
    let tracks_mm = tracks + arcs;
    NetLength {
        tracks_mm,
        via_mm: vias,
        total_mm: tracks_mm + vias,
    }
}

/// Routed copper length of a net in mm (`net_length_parts(..).total_mm`).
pub fn net_length(pcb: &Pcb, net: NetId) -> f64 {
    net_length_parts(pcb, net).total_mm
}

/// Track segments of a net as (layer, start, end).
fn segments(pcb: &Pcb, net: NetId) -> Vec<(Layer, F2, F2)> {
    pcb.tracks
        .iter()
        .filter(|t| t.net == net)
        .flat_map(|t| t.points.windows(2).map(move |w| (t.layer, f2(w[0]), f2(w[1]))))
        .collect()
}

/// Length (mm) of the track segments of `p` that have no segment of `n` on the same layer at
/// `nominal_mm` from them (within `COUPLING_TOL_MM`). Each segment of `p` is sampled at the middle of
/// steps of at most `SAMPLE_MM`; a sample is uncoupled when its nearest `n` segment on that layer is
/// outside the band, and the step length counts toward the total.
fn uncoupled_mm(pcb: &Pcb, p: NetId, n: NetId, nominal_mm: f64) -> f64 {
    let n_segs = segments(pcb, n);
    let mut total = 0.0;
    for (layer, a, b) in segments(pcb, p) {
        let len = dist(a, b);
        if len == 0.0 {
            continue;
        }
        let steps = (len / SAMPLE_MM).ceil().max(1.0) as usize;
        let step = len / steps as f64;
        for i in 0..steps {
            let t = (i as f64 + 0.5) / steps as f64;
            let q = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
            let nearest = n_segs
                .iter()
                .filter(|(l, _, _)| *l == layer)
                .map(|(_, c, d)| point_segment_distance(q, *c, *d))
                .fold(f64::INFINITY, f64::min);
            if !(nearest.is_finite() && (nearest - nominal_mm).abs() <= COUPLING_TOL_MM) {
                total += step;
            }
        }
    }
    total
}

/// Differential pairs found by net name. Patterns (case-insensitive), positive suffix first:
/// `X_P`/`X_N`, `X+`/`X-`, `XP`/`XN`. The base `X` must end in a letter or digit (so `_P` alone is
/// not a pair) and the matching negative net must exist. Each positive net gives at most one pair;
/// the first pattern that fits is used.
/// Returns (base name, positive net, negative net); nets already in a pair are listed too.
pub fn find_diff_pairs_by_name(pcb: &Pcb) -> Vec<(String, NetId, NetId)> {
    const PATTERNS: [(&str, &str); 3] = [("_P", "_N"), ("+", "-"), ("P", "N")];
    let mut out = vec![];
    for net in &pcb.nets {
        let up = net.name.to_ascii_uppercase();
        for (pos, neg) in PATTERNS {
            let Some(base) = up.strip_suffix(pos) else { continue };
            if !base.ends_with(|c: char| c.is_ascii_alphanumeric()) {
                continue;
            }
            let want = format!("{base}{neg}");
            if let Some(other) = pcb.nets.iter().find(|m| m.name.to_ascii_uppercase() == want) {
                // ASCII upper-casing keeps byte lengths, so the slice matches the original name.
                out.push((net.name[..base.len()].to_string(), net.id, other.id));
                break;
            }
        }
    }
    out
}

/// Registers a differential pair. Both nets must exist, be different, and not be in another pair;
/// the name must be new.
pub fn add_diff_pair(pcb: &mut Pcb, name: &str, p: &str, n: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the pair needs a name".into());
    }
    if pcb.diff_pairs.iter().any(|d| d.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a differential pair called '{name}' already exists"));
    }
    let positive = pcb.net_by_name(p).ok_or_else(|| format!("No net called '{p}'"))?;
    let negative = pcb.net_by_name(n).ok_or_else(|| format!("No net called '{n}'"))?;
    if positive == negative {
        return Err("the positive and negative nets must be different".into());
    }
    for net in [positive, negative] {
        if let Some(d) = pcb.diff_pairs.iter().find(|d| d.positive == net || d.negative == net) {
            let who = pcb.net(net).map_or("?", |x| x.name.as_str()).to_string();
            return Err(format!("net '{who}' is already in differential pair '{}'", d.name));
        }
    }
    pcb.diff_pairs.push(DiffPair {
        name: name.into(),
        positive,
        negative,
    });
    Ok(())
}

/// Report per differential pair: (name, P length mm, N length mm, uncoupled length mm).
/// The uncoupled length is the length of P's track segments with no N segment on the same layer
/// at the nominal spacing (width + gap of the DiffPairsRouting rule for P's net, +/- 0.1 mm).
/// Compare it with the rule's `max_uncoupled` to get a pass/fail.
pub fn diff_pair_report(pcb: &Pcb) -> Vec<(String, f64, f64, f64)> {
    pcb.diff_pairs
        .iter()
        .map(|dp| {
            let props = ObjectProps {
                net: pcb.net(dp.positive).map(|n| n.name.clone()),
                ..Default::default()
            };
            let (width, gap, _) = pcb.rules.diff_pair(&props);
            let nominal = width.mm64() + gap.mm64();
            (
                dp.name.clone(),
                net_length(pcb, dp.positive),
                net_length(pcb, dp.negative),
                uncoupled_mm(pcb, dp.positive, dp.negative, nominal),
            )
        })
        .collect()
}

/// Registers a matched-length group. Every net must exist and the name must be new. `target` in mm;
/// 0 means "the longest net of the group".
pub fn add_length_group(pcb: &mut Pcb, name: &str, nets: &[&str], target: f64) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the group needs a name".into());
    }
    if pcb.length_groups.iter().any(|g| g.name.eq_ignore_ascii_case(name)) {
        return Err(format!("a length group called '{name}' already exists"));
    }
    if nets.is_empty() {
        return Err("a length group needs at least one net".into());
    }
    if !(target.is_finite() && target >= 0.0) {
        return Err("the target must be a length of 0 or more (0 = the longest net)".into());
    }
    let mut ids: Vec<NetId> = vec![];
    for &n in nets {
        let id = pcb.net_by_name(n).ok_or_else(|| format!("No net called '{n}'"))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    pcb.length_groups.push(LengthGroup {
        name: name.into(),
        nets: ids,
        target_mm: target,
    });
    Ok(())
}

/// Report per net of every matched-length group: (group name, net name, length mm, target mm,
/// within tolerance). The target is the group's target, or the longest net when the group has 0.
/// Tolerance is the MatchedLengths rule for the net.
pub fn matched_length_report(pcb: &Pcb) -> Vec<(String, String, f64, f64, bool)> {
    let mut out = vec![];
    for g in &pcb.length_groups {
        let lens: Vec<(String, f64, Nm)> = g
            .nets
            .iter()
            .filter_map(|&id| {
                let name = pcb.net(id)?.name.clone();
                let len = net_length(pcb, id);
                let tol = pcb.rules.matched_length(&ObjectProps {
                    net: Some(name.clone()),
                    ..Default::default()
                });
                Some((name, len, tol))
            })
            .collect();
        let longest = lens.iter().map(|x| x.1).fold(0.0, f64::max);
        let target = if g.target_mm > 0.0 { g.target_mm } else { longest };
        for (name, len, tol) in lens {
            let ok = (len - target).abs() <= tol.mm64() + 1e-9;
            out.push((g.name.clone(), name, len, target, ok));
        }
    }
    out
}

/// Adds a serpentine (alternating bumps with 45-degree corners) of `extra_mm` of length to the
/// longest straight segment of the polyline, and returns the new polyline. The first and last
/// points are kept, and so is every other point.
///
/// Each bump has height `h <= amplitude`; the number of bumps is the smallest that keeps `h` within
/// `amplitude`. A bump's flat top is `spacing` long. The meander is centred on the segment, so it
/// needs `2.414 * extra_mm + bumps * spacing` of segment length. When that does not fit, or the input
/// has no positive segment, or `extra_mm`/`amplitude` is not positive, the points come back unchanged.
/// The bumps follow the segment direction, so the new legs are at 45 degrees to it: a segment at a
/// multiple of 45 degrees gives only 45-degree multiples. No clearance is checked.
pub fn meander(points: &[Pt], extra_mm: f64, amplitude: Nm, spacing: Nm) -> Vec<Pt> {
    let unchanged = points.to_vec();
    if points.len() < 2 || !(extra_mm > 0.0 && extra_mm.is_finite()) || amplitude <= Nm::ZERO {
        return unchanged;
    }
    let mut best: Option<(usize, f64)> = None;
    for (i, w) in points.windows(2).enumerate() {
        let len = dist(f2(w[0]), f2(w[1]));
        if len > 0.0 && best.is_none_or(|(_, b)| len > b) {
            best = Some((i, len));
        }
    }
    let Some((i, seg_len)) = best else { return unchanged };
    let (a, b) = (f2(points[i]), f2(points[i + 1]));
    let (ux, uy) = ((b.0 - a.0) / seg_len, (b.1 - a.1) / seg_len);
    let (nx, ny) = (-uy, ux);

    let k = (extra_mm / (BUMP_GAIN * amplitude.mm64())).ceil().max(1.0) as usize;
    let h = extra_mm / (k as f64 * BUMP_GAIN);
    let w = spacing.mm64().max(0.0);
    let span = k as f64 * (2.0 * h + w);
    if span > seg_len {
        return unchanged;
    }
    let x0 = (seg_len - span) / 2.0;
    // Point at `s` along the segment and `t` along its normal, from the segment start.
    let at = |s: f64, t: f64| -> Pt { [Nm::from_mm(a.0 + ux * s + nx * t), Nm::from_mm(a.1 + uy * s + ny * t)] };

    let mut mid: Vec<Pt> = vec![at(x0, 0.0)];
    for j in 0..k {
        let s0 = x0 + j as f64 * (2.0 * h + w);
        let side = if j % 2 == 0 { 1.0 } else { -1.0 };
        mid.push(at(s0 + h, side * h));
        mid.push(at(s0 + h + w, side * h));
        mid.push(at(s0 + 2.0 * h + w, 0.0));
    }

    let mut out: Vec<Pt> = Vec::with_capacity(points.len() + mid.len());
    let push = |out: &mut Vec<Pt>, p: Pt| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    for &p in &points[..=i] {
        push(&mut out, p);
    }
    for p in mid {
        push(&mut out, p);
    }
    for &p in &points[i + 1..] {
        push(&mut out, p);
    }
    out
}

/// Relative tolerance of the centre-to-centre spacing of a coupled run (10 % of `gap_c2c`).
const COUPLED_TOL: f64 = 0.1;

/// A run where two polylines are parallel and in the same direction at the pair spacing: segment `i`
/// of P and segment `j` of N, overlapping over `lo..hi` (mm along P's segment from its start).
struct CoupledRun {
    i: usize,
    j: usize,
    a0: F2,
    u: F2,
    nrm: F2,
    /// +1 when N is on the `nrm` side of P, -1 when it is on the other side.
    side: f64,
    lo: f64,
    hi: f64,
}

impl CoupledRun {
    /// The world point at `s` along P's segment and `t` across it (t = 0 on P, t = gap on N).
    fn at(&self, s: f64, t: f64) -> F2 {
        (
            self.a0.0 + self.u.0 * s + self.nrm.0 * self.side * t,
            self.a0.1 + self.u.1 * s + self.nrm.1 * self.side * t,
        )
    }
}

/// The parallel runs of P and N at `gap` (centre to centre, both ends of the N segment within
/// `COUPLED_TOL`, same direction, overlapping).
fn coupled_runs(p: &[Pt], n: &[Pt], gap: f64) -> Vec<CoupledRun> {
    let mut out = vec![];
    for i in 0..p.len() - 1 {
        let (a0, a1) = (f2(p[i]), f2(p[i + 1]));
        let la = dist(a0, a1);
        if la == 0.0 {
            continue;
        }
        let u = ((a1.0 - a0.0) / la, (a1.1 - a0.1) / la);
        let nrm = (-u.1, u.0);
        let across = |q: F2| (q.0 - a0.0) * nrm.0 + (q.1 - a0.1) * nrm.1;
        let along = |q: F2| (q.0 - a0.0) * u.0 + (q.1 - a0.1) * u.1;
        for j in 0..n.len() - 1 {
            let (b0, b1) = (f2(n[j]), f2(n[j + 1]));
            if dist(b0, b1) == 0.0 || along(b1) <= along(b0) {
                continue;
            }
            let side = across(b0).signum();
            let near_gap = |d: f64| d.signum() == side && (d.abs() - gap).abs() <= COUPLED_TOL * gap;
            if !(near_gap(across(b0)) && near_gap(across(b1))) {
                continue;
            }
            let lo = along(b0).max(0.0);
            let hi = along(b1).min(la);
            if hi - lo <= 0.0 {
                continue;
            }
            out.push(CoupledRun {
                i,
                j,
                a0,
                u,
                nrm,
                side,
                lo,
                hi,
            });
        }
    }
    out
}

/// The centre line of a coupled accordion in the run's frame (s along P, t across with the centre at
/// gap / 2): the straight part `lo..hi` with `k` bumps of height `h`, flat tops `w`, the first bump
/// starting at `x0`. Bumps alternate side, both tracks bump together.
fn coupled_centre(run: &CoupledRun, k: usize, h: f64, w: f64, x0: f64, gap: f64) -> Vec<F2> {
    let d = gap / 2.0;
    let mut c: Vec<F2> = vec![(run.lo, d), (x0, d)];
    for j in 0..k {
        let s0 = x0 + j as f64 * (2.0 * h + w);
        let side = if j % 2 == 0 { 1.0 } else { -1.0 };
        c.push((s0 + h, d + side * h));
        c.push((s0 + h + w, d + side * h));
        c.push((s0 + 2.0 * h + w, d));
    }
    c.push((run.hi, d));
    c.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12);
    c
}

/// Offsets a polyline (frame coordinates) by `e` along its left normal, with mitred corners: every
/// offset segment is parallel to its centre segment at distance `|e|`. The ends use the normal of
/// their own segment.
fn offset_mitred(c: &[F2], e: f64) -> Vec<F2> {
    let m = c.len();
    let normal = |a: F2, b: F2| {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let l = dx.hypot(dy);
        (-dy / l, dx / l)
    };
    let segs: Vec<F2> = c.windows(2).map(|w| normal(w[0], w[1])).collect();
    (0..m)
        .map(|k| {
            let nn = if k == 0 {
                segs[0]
            } else if k == m - 1 {
                segs[m - 2]
            } else {
                let (n1, n2) = (segs[k - 1], segs[k]);
                let den = 1.0 + n1.0 * n2.0 + n1.1 * n2.1;
                ((n1.0 + n2.0) / den, (n1.1 + n2.1) / den)
            };
            (c[k].0 + e * nn.0, c[k].1 + e * nn.1)
        })
        .collect()
}

/// Replaces segment `seg` of `pts` (its two ends are kept) by `mid`, without repeated points.
fn splice_segment(pts: &[Pt], seg: usize, mid: &[Pt]) -> Vec<Pt> {
    let mut out: Vec<Pt> = Vec::with_capacity(pts.len() + mid.len());
    for &p in pts[..=seg].iter().chain(mid.iter()).chain(pts[seg + 1..].iter()) {
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    out
}

/// Both tracks of a run with `k` bumps of height `h` and flat tops `w`, the bumps starting at `x0`.
#[allow(clippy::too_many_arguments)]
fn coupled_build(p: &[Pt], n: &[Pt], run: &CoupledRun, k: usize, h: f64, w: f64, x0: f64, gap: f64) -> (Vec<Pt>, Vec<Pt>) {
    let c = coupled_centre(run, k, h, w, x0, gap);
    let d = gap / 2.0;
    let world = |frame: Vec<F2>| -> Vec<Pt> {
        frame
            .into_iter()
            .map(|(s, t)| {
                let q = run.at(s, t);
                [Nm::from_mm(q.0), Nm::from_mm(q.1)]
            })
            .collect()
    };
    let p_mid = world(offset_mitred(&c, -d));
    let n_mid = world(offset_mitred(&c, d));
    (splice_segment(p, run.i, &p_mid), splice_segment(n, run.j, &n_mid))
}

/// Coupled meander of a differential pair: one accordion on the centre line between a parallel run
/// of the P and N polylines (`p_pts`, `n_pts`, their centre lines, `gap_c2c` = width + gap apart),
/// offset to both sides by half the spacing so the two tracks keep the same centre-to-centre distance
/// along the bumps, the 45-degree legs included. Both tracks bump together on the same side.
///
/// The run is the parallel segment pair nearest `at` when given, else the longest one. Each bump has
/// height `h` with `2 * gap_c2c <= h <= amplitude`, so the inner track keeps a vertical leg. The flat
/// top on the centre line is `spacing + gap_c2c` (so it is never shorter than `spacing + gap_c2c`). The bump count is the
/// fewest that reaches `extra_mm`, and `h` is solved so that the AVERAGE added length of the two
/// polylines is `extra_mm` (within bisection precision). The first and last points of both polylines
/// are kept. Returns None when there is no such run, or the bumps do not fit on it, or the height
/// needed is below `2 * gap_c2c`, or the inputs are not positive.
pub fn meander_pair(p_pts: &[Pt], n_pts: &[Pt], extra_mm: f64, amplitude: Nm, spacing: Nm, gap_c2c: Nm, at: Option<Pt>) -> Option<(Vec<Pt>, Vec<Pt>)> {
    let gap = gap_c2c.mm64();
    if p_pts.len() < 2 || n_pts.len() < 2 || !(extra_mm > 0.0 && extra_mm.is_finite()) || amplitude <= Nm::ZERO || gap.is_nan() || gap <= 0.0 {
        return None;
    }
    let runs = coupled_runs(p_pts, n_pts, gap);
    let run = match at {
        Some(q) => {
            let q = f2(q);
            let dist_to = |r: &CoupledRun| point_segment_distance(q, r.at(r.lo, gap / 2.0), r.at(r.hi, gap / 2.0));
            runs.into_iter().min_by(|x, y| dist_to(x).total_cmp(&dist_to(y)))?
        }
        None => runs.into_iter().max_by(|x, y| (x.hi - x.lo).total_cmp(&(y.hi - y.lo)))?,
    };
    let amp = amplitude.mm64();
    let h_min = 2.0 * gap;
    if amp < h_min {
        return None;
    }
    let w = spacing.mm64().max(0.0) + gap;
    let span_max = run.hi - run.lo;
    // A straight lead-in of at least this much stays at each end of the bumps (the end corners need it).
    const LEAD_MM: f64 = 1e-4;
    // The largest height of k bumps that fits the run with the lead-ins (bounded by the amplitude).
    let h_fit = |k: usize| -> f64 { amp.min((span_max / k as f64 - w) / 2.0 - LEAD_MM) };
    let (lp, ln) = (polyline_len(p_pts), polyline_len(n_pts));
    // The bumps are centred on the run for their height.
    let build = |k: usize, h: f64| -> (Vec<Pt>, Vec<Pt>) {
        let span = k as f64 * (2.0 * h + w);
        coupled_build(p_pts, n_pts, &run, k, h, w, run.lo + (span_max - span) / 2.0, gap)
    };
    // Average added length of the two polylines for k bumps of height h.
    let added = |k: usize, h: f64| -> f64 {
        let (np, nn) = build(k, h);
        0.5 * ((polyline_len(&np) - lp) + (polyline_len(&nn) - ln))
    };
    // The fewest bumps that reach the extra at the largest height that fits (more bumps fit less height).
    let mut k = 1usize;
    while h_fit(k) >= h_min && added(k, h_fit(k)) < extra_mm {
        k += 1;
    }
    let h_top = h_fit(k);
    if h_top < h_min || added(k, h_top) < extra_mm || added(k, h_min) > extra_mm {
        return None;
    }
    // Bisection on h in [2 gap, h_top]; the added length grows with h.
    let (mut h_lo, mut h_hi) = (h_min, h_top);
    for _ in 0..80 {
        let mid = 0.5 * (h_lo + h_hi);
        if added(k, mid) < extra_mm {
            h_lo = mid;
        } else {
            h_hi = mid;
        }
    }
    Some(build(k, 0.5 * (h_lo + h_hi)))
}

/// Lengthens a net to `target_mm` by meandering the longest track of the net (on its longest
/// segment, see `meander`). Returns the new net length. Errors when the net has no track, when it is
/// already at or above the target, or when the meander does not fit (nothing is changed then).
/// No clearance is checked; run DRC afterwards.
pub fn tune_net(pcb: &mut Pcb, net: NetId, target_mm: f64, amplitude: Nm, spacing: Nm) -> Result<f64, String> {
    let name = pcb.net(net).map(|n| n.name.clone()).ok_or("No such net")?;
    if !(target_mm.is_finite() && target_mm > 0.0) {
        return Err("the target length must be positive".into());
    }
    if amplitude <= Nm::ZERO {
        return Err("the meander amplitude must be positive".into());
    }
    if spacing < Nm::ZERO {
        return Err("the meander spacing must not be negative".into());
    }
    let current = net_length(pcb, net);
    let extra = target_mm - current;
    if extra < 0.0 && -extra > TUNE_TOL_MM {
        return Err(format!("'{name}' is already {current:.3} mm, longer than the target {target_mm:.3} mm"));
    }
    if extra.abs() <= TUNE_TOL_MM {
        return Ok(current);
    }
    let idx = pcb
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.net == net && t.points.len() >= 2)
        .max_by(|(_, x), (_, y)| polyline_len(&x.points).total_cmp(&polyline_len(&y.points)))
        .map(|(i, _)| i)
        .ok_or_else(|| format!("'{name}' has no track to meander"))?;
    let before = pcb.tracks[idx].points.clone();
    pcb.tracks[idx].points = meander(&before, extra, amplitude, spacing);
    let after = net_length(pcb, net);
    if (after - target_mm).abs() > TUNE_TOL_MM {
        pcb.tracks[idx].points = before;
        let longest = pcb.tracks[idx].points.windows(2).map(|w| dist(f2(w[0]), f2(w[1]))).fold(0.0, f64::max);
        return Err(format!(
            "the meander does not fit: reached {after:.3} mm, target {target_mm:.3} mm; the longest segment of the track is {longest:.3} mm, try a smaller amplitude or spacing, or a second track"
        ));
    }
    Ok(after)
}

// ---------------------------------------------------------------- tuning to a target
//
// `tune_to` lengthens a net, an xSignal or a differential pair to a target. The bumps are placed on
// track segments that have room: each candidate pattern is checked against the other copper of its
// layer (clearance of the rules, same-net copper only kept apart), and the whole result is checked
// again with the Clearance DRC afterwards. A pattern too long for one segment is split over several.
// A pair's legs get the same offset bumps (coupled), then the residual skew goes on the shorter leg.

/// A length within this many mm of the target needs no tuning.
pub const TUNE_EPS_MM: f64 = 0.01;
/// The final length must be within this many mm of the target.
pub const TUNE_ACCEPT_MM: f64 = 0.05;
/// Most segments a single gain is split over.
const MAX_SPLIT: usize = 4;
/// Most lobes of one pattern.
const MAX_LOBES: usize = 400;
/// Bisection steps when solving the bump height.
const SOLVE_STEPS: usize = 60;
/// Coupled segment pairs tried per pair tuning.
const MAX_COUPLED_PAIRS: usize = 16;
/// A distance this much short of a clearance (nm) still passes: the rule is checked at the nm.
const CLEAR_SLACK_NM: i64 = 1_000;
/// Pieces of one polyline closer than this along it (mm) are one corner, not a self-approach.
const LOCAL_MM: f64 = 1.0;

/// Shape of the bumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneStyle {
    /// Alternating 45-degree bumps (the classic meander).
    Accordion,
    /// Alternating rectangular U lobes with legs `spacing` apart and axis gaps of `spacing`.
    Trombone,
    /// One-sided triangular teeth, `spacing` wide.
    Sawtooth,
}

impl TuneStyle {
    /// Parses "accordion" (or "meander"), "trombone" or "sawtooth", any case.
    pub fn parse(s: &str) -> Option<TuneStyle> {
        match s.trim().to_ascii_lowercase().as_str() {
            "accordion" | "meander" => Some(TuneStyle::Accordion),
            "trombone" => Some(TuneStyle::Trombone),
            "sawtooth" => Some(TuneStyle::Sawtooth),
            _ => None,
        }
    }
}

/// Parameters of one tuning: the bump style, the largest bump height (`amplitude`), the bump width
/// (`spacing`) and the smallest corner radius (`min_radius`, 0 = sharp corners).
#[derive(Clone, Copy, Debug)]
pub struct TuneSpec {
    pub style: TuneStyle,
    pub amplitude: Nm,
    pub spacing: Nm,
    pub min_radius: Nm,
}

/// What `tune_to` lengthens: a net, an xSignal (index into `Pcb::xsignals`) or a differential pair
/// (index into `Pcb::diff_pairs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneTarget {
    Net(NetId),
    XSignal(usize),
    Pair(usize),
}

/// Result of `tune_to`: the final length of each leg (net or xSignal name) and the number of bumps
/// placed.
#[derive(Clone, Debug, PartialEq)]
pub struct TuneOutcome {
    pub lengths: Vec<(String, f64)>,
    pub placed: usize,
}

/// A track segment: track index, segment index, length mm.
#[derive(Clone, Copy, Debug)]
struct SegRef {
    ti: usize,
    si: usize,
    len: f64,
}

fn seg_ref(pcb: &Pcb, ti: usize, si: usize) -> SegRef {
    let t = &pcb.tracks[ti];
    SegRef {
        ti,
        si,
        len: dist(f2(t.points[si]), f2(t.points[si + 1])),
    }
}

/// Copper segments of a net.
fn net_segs(pcb: &Pcb, net: NetId) -> Vec<SegRef> {
    let mut out = vec![];
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if t.net != net || !t.layer.is_copper() {
            continue;
        }
        out.extend((0..t.points.len().saturating_sub(1)).map(|si| seg_ref(pcb, ti, si)));
    }
    out
}

/// Clearance margin kept free at the ends of a segment for the bumps: twice its width plus 0.1 mm.
fn margin_of(pcb: &Pcb, s: SegRef) -> f64 {
    2.0 * pcb.tracks[s.ti].width.mm64() + 0.1
}

fn sub(a: F2, b: F2) -> F2 {
    (a.0 - b.0, a.1 - b.1)
}

fn add(a: F2, b: F2) -> F2 {
    (a.0 + b.0, a.1 + b.1)
}

fn scale(a: F2, k: f64) -> F2 {
    (a.0 * k, a.1 * k)
}

fn dot(a: F2, b: F2) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn vlen(a: F2) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: F2) -> F2 {
    let l = vlen(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        (0.0, 0.0)
    }
}

fn poly_len_f(pts: &[F2]) -> f64 {
    pts.windows(2).map(|w| vlen(sub(w[1], w[0]))).sum()
}

/// Pattern raw points in the segment frame: s along the segment from its start, t across (mm).
/// Starts at (0,0) and ends at (span,0).
fn pattern_raw(style: TuneStyle, k: usize, h: f64, w: f64, sign: f64) -> Vec<F2> {
    let mut v = vec![(0.0, 0.0)];
    for j in 0..k {
        let jf = j as f64;
        let alt = if j % 2 == 0 { sign } else { -sign };
        match style {
            TuneStyle::Accordion => {
                let s0 = jf * (2.0 * h + w);
                v.push((s0 + h, alt * h));
                v.push((s0 + h + w, alt * h));
                v.push((s0 + 2.0 * h + w, 0.0));
            }
            TuneStyle::Trombone => {
                let x = 2.0 * jf * w;
                if j > 0 {
                    v.push((x, 0.0));
                }
                v.push((x, alt * h));
                v.push((x + w, alt * h));
                v.push((x + w, 0.0));
            }
            TuneStyle::Sawtooth => {
                let x = jf * w;
                v.push((x + w / 2.0, sign * h));
                v.push((x + w, 0.0));
            }
        }
    }
    v
}

/// Turns the corners of a polyline into arcs of radius `r` (the first and last points stay). A
/// corner's radius shrinks when its legs are too short for it.
fn round_corners(pts: &[F2], r: f64) -> Vec<F2> {
    let n = pts.len();
    if r <= 0.0 || n < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for i in 1..n - 1 {
        let (p, q, s) = (pts[i], pts[i - 1], pts[i + 1]);
        let (lq, ls) = (vlen(sub(q, p)), vlen(sub(s, p)));
        if lq < 1e-12 || ls < 1e-12 {
            out.push(p);
            continue;
        }
        let (u1, u2) = (scale(sub(q, p), 1.0 / lq), scale(sub(s, p), 1.0 / ls));
        let phi = dot(u1, u2).clamp(-1.0, 1.0).acos();
        if phi > std::f64::consts::PI - 1e-6 || phi < 1e-6 {
            out.push(p);
            continue;
        }
        let half = phi / 2.0;
        let ri = r.min(lq.min(ls) / 2.0 * half.tan());
        let t = ri / half.tan();
        let bis = unit(add(u1, u2));
        let c = add(p, scale(bis, ri / half.sin()));
        let t1 = add(p, scale(u1, t));
        let t2 = add(p, scale(u2, t));
        let a1 = (t1.1 - c.1).atan2(t1.0 - c.0);
        let a2 = (t2.1 - c.1).atan2(t2.0 - c.0);
        let mut sweep = a2 - a1;
        while sweep > std::f64::consts::PI {
            sweep -= 2.0 * std::f64::consts::PI;
        }
        while sweep <= -std::f64::consts::PI {
            sweep += 2.0 * std::f64::consts::PI;
        }
        let steps = ((sweep.abs() / (std::f64::consts::PI / 16.0)).ceil() as usize).max(2);
        out.push(t1);
        for m in 1..steps {
            let ang = a1 + sweep * m as f64 / steps as f64;
            out.push((c.0 + ri * ang.cos(), c.1 + ri * ang.sin()));
        }
        out.push(t2);
    }
    out.push(pts[n - 1]);
    out
}

/// A pattern with its rounded corners: `extra` is the length it adds over its span.
#[derive(Clone, Debug)]
struct Pat {
    pts: Vec<F2>,
    span: f64,
    extra: f64,
}

fn make_pat(style: TuneStyle, k: usize, h: f64, w: f64, r: f64, sign: f64) -> Pat {
    let raw = pattern_raw(style, k, h, w, sign);
    let span = raw.last().map_or(0.0, |p| p.0);
    let pts = round_corners(&raw, r);
    let extra = poly_len_f(&pts) - span;
    Pat { pts, span, extra }
}

/// Bump height h in (0, hmax] that gives `need` extra length with `k` lobes, or None when even
/// `hmax` gives less.
fn solve_h(style: TuneStyle, k: usize, w: f64, r: f64, sign: f64, need: f64, hmax: f64) -> Option<f64> {
    if make_pat(style, k, hmax, w, r, sign).extra < need {
        return None;
    }
    let (mut lo, mut hi) = (0.0, hmax);
    for _ in 0..SOLVE_STEPS {
        let mid = 0.5 * (lo + hi);
        if make_pat(style, k, mid, w, r, sign).extra < need {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(hi)
}

/// A pattern choice: the pattern, its side, lobe count and bump height.
#[derive(Clone, Debug)]
struct Cand {
    pat: Pat,
}

/// Patterns that give `need` extra length on a segment of `seg_len` with `margin` kept free at
/// each end, fewest lobes first (the largest bumps), both sides.
fn candidates(spec: &TuneSpec, need: f64, seg_len: f64, margin: f64) -> Vec<Cand> {
    let (w, r, amp) = (spec.spacing.mm64(), spec.min_radius.mm64(), spec.amplitude.mm64());
    let mut out = vec![];
    for sign in [1.0, -1.0] {
        let per_lobe = make_pat(spec.style, 1, amp, w, r, sign).extra;
        if per_lobe <= 0.0 {
            continue;
        }
        let k0 = ((need / per_lobe).ceil() as usize).max(1);
        // Rounded corners give less per lobe than the sharp pattern, so more lobes may be needed.
        for k in k0..k0 + 24 {
            if k > MAX_LOBES {
                break;
            }
            let Some(h) = solve_h(spec.style, k, w, r, sign, need, amp) else { continue };
            let pat = make_pat(spec.style, k, h, w, r, sign);
            if pat.span > seg_len - 2.0 * margin {
                break;
            }
            out.push(Cand { pat });
        }
    }
    out
}

/// Places a pattern on a segment with its centre at `centre` (mm along the segment). The planned
/// polyline is the segment's ends with the pattern between them.
fn place(pcb: &Pcb, s: SegRef, cand: &Cand, centre: f64, margin: f64) -> Option<Planned> {
    let t = &pcb.tracks[s.ti];
    let (pa, pb) = (t.points[s.si], t.points[s.si + 1]);
    let (a, b) = (f2(pa), f2(pb));
    let len = s.len;
    if len <= 0.0 {
        return None;
    }
    let u = scale(sub(b, a), 1.0 / len);
    let nrm = (-u.1, u.0);
    let x0 = centre - cand.pat.span / 2.0;
    if x0 < margin || x0 + cand.pat.span > len - margin {
        return None;
    }
    let mut pts = vec![pa];
    for &(sx, tt) in &cand.pat.pts {
        let x = x0 + sx;
        pts.push([Nm::from_mm(a.0 + u.0 * x + nrm.0 * tt), Nm::from_mm(a.1 + u.1 * x + nrm.1 * tt)]);
    }
    pts.push(pb);
    Some(Planned { ti: s.ti, si: s.si, pts })
}

/// A segment replaced by a planned polyline: its ends are kept (first and last point).
#[derive(Clone, Debug)]
struct Planned {
    ti: usize,
    si: usize,
    pts: Vec<Pt>,
}

/// Copper of one layer for the clearance checks: each item with its net and box (mm).
struct Obs {
    item: BoardItem,
    shape: Shape,
    net: NetId,
    bb: [f64; 4],
}

struct Ctx {
    obs: HashMap<Layer, Vec<Obs>>,
}

fn shape_bb(s: &Shape) -> [f64; 4] {
    let mut bb = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for poly in s {
        for p in &poly.outer {
            let q = f2(*p);
            bb = [bb[0].min(q.0), bb[1].min(q.1), bb[2].max(q.0), bb[3].max(q.1)];
        }
    }
    bb
}

fn boxes_hit(a: [f64; 4], b: [f64; 4], pad: f64) -> bool {
    a[0] - pad <= b[2] && b[0] - pad <= a[2] && a[1] - pad <= b[3] && b[1] - pad <= a[3]
}

fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else { return NetId::NONE };
            let Some(p) = pcb.def_of(f).and_then(|d| d.pads.get(pad)) else {
                return NetId::NONE;
            };
            pcb.pad_net(f, &p.number)
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(NetId::NONE, |a| a.net),
        _ => NetId::NONE,
    }
}

impl Ctx {
    fn new(pcb: &Pcb) -> Ctx {
        let mut obs = HashMap::new();
        for layer in pcb.stackup.copper_layers() {
            let v = geom2d::layer_items(pcb, layer)
                .into_iter()
                .map(|(item, shape)| Obs {
                    item,
                    net: item_net(pcb, item),
                    bb: shape_bb(&shape),
                    shape,
                })
                .collect();
            obs.insert(layer, v);
        }
        Ctx { obs }
    }
}

/// Props of a track on a layer for the rules (net and net class; layer).
fn track_props(pcb: &Pcb, net: NetId, layer: Layer) -> ObjectProps {
    ObjectProps {
        net: pcb.net(net).map(|n| n.name.clone()),
        net_classes: pcb.net(net).map_or_else(Vec::new, |n| n.all_classes().map(str::to_string).collect()),
        layer: Some(layer),
        ..Default::default()
    }
}

/// A new track segment of a plan, with what the clearance checks need.
struct NewSeg {
    plan: usize,
    j: usize,
    /// Distance along its polyline from the polyline's first point, mm.
    s: f64,
    ti: usize,
    si: usize,
    net: NetId,
    layer: Layer,
    props: ObjectProps,
    shape: Shape,
    bb: [f64; 4],
}

/// Clearance a new segment needs from an item: 1 nm for the same net (no overlap), the rule's
/// clearance (less the slack) otherwise.
fn need_clear(pcb: &Pcb, new: &NewSeg, net: NetId, item: BoardItem) -> Nm {
    if net == new.net {
        return Nm(1);
    }
    let c = pcb.rules.clearance(&new.props, &pcb.item_props(item));
    Nm((c.0 - CLEAR_SLACK_NM).max(1))
}

/// Whether the planned polylines keep the clearances against the copper of the layers and against
/// each other. The original segments they replace (and their neighbours on the track) are not
/// obstacles; the straight ends of a planned polyline are on the old segment and are not checked.
fn plan_ok(pcb: &Pcb, ctx: &Ctx, plans: &[Planned]) -> bool {
    let mut excluded: Vec<(usize, usize)> = vec![];
    let mut news: Vec<NewSeg> = vec![];
    for (pi, p) in plans.iter().enumerate() {
        let Some(t) = pcb.tracks.get(p.ti) else { return false };
        excluded.push((p.ti, p.si));
        if p.si > 0 {
            excluded.push((p.ti, p.si - 1));
        }
        excluded.push((p.ti, p.si + 1));
        if p.pts.iter().any(|q| !pcb.board_contains(*q)) {
            return false;
        }
        let m = p.pts.len();
        if m < 4 {
            return false;
        }
        let props = track_props(pcb, t.net, t.layer);
        let mut s = 0.0;
        for j in 0..m - 1 {
            let (a, b) = (f2(p.pts[j]), f2(p.pts[j + 1]));
            // The straight ends (j = 0 and j = m - 2) lie on the old segment and are not checked.
            if j >= 1 && j + 2 < m {
                let shape = geom2d::poly(geom2d::capsule(a_v(a), a_v(b), t.width.0 as f64 / 2.0));
                let bb = shape_bb(&shape);
                news.push(NewSeg {
                    plan: pi,
                    j,
                    s,
                    ti: p.ti,
                    si: p.si,
                    net: t.net,
                    layer: t.layer,
                    props: props.clone(),
                    shape,
                    bb,
                });
            }
            s += vlen(sub(b, a));
        }
    }
    for nw in &news {
        let Some(obs) = ctx.obs.get(&nw.layer) else { continue };
        for o in obs {
            if let BoardItem::TrackSeg { track, seg } = o.item {
                if excluded.contains(&(track, seg)) {
                    continue;
                }
            }
            if !boxes_hit(nw.bb, o.bb, 1.0) {
                continue;
            }
            let req = need_clear(pcb, nw, o.net, o.item);
            if geom2d::distance(&nw.shape, &o.shape).0 < req {
                return false;
            }
        }
    }
    for x in 0..news.len() {
        for y in x + 1..news.len() {
            let (a, b) = (&news[x], &news[y]);
            // Pieces of one polyline less than LOCAL_MM apart along it are one corner: a rounded
            // corner's first chords sit within one track width of the leg they leave.
            if a.plan == b.plan && (a.j.abs_diff(b.j) <= 1 || (a.s - b.s).abs() < LOCAL_MM) {
                continue;
            }
            if a.plan != b.plan && a.ti == b.ti && a.si.abs_diff(b.si) <= 1 {
                continue;
            }
            if !boxes_hit(a.bb, b.bb, 0.0) || a.layer != b.layer {
                continue;
            }
            let req = if a.net == b.net {
                Nm(1)
            } else {
                Nm((pcb.rules.clearance(&a.props, &b.props).0 - CLEAR_SLACK_NM).max(1))
            };
            if geom2d::distance(&a.shape, &b.shape).0 < req {
                return false;
            }
        }
    }
    true
}

fn a_v(p: F2) -> geom2d::V {
    [p.0 * NM_PER_MM, p.1 * NM_PER_MM]
}

/// Writes planned polylines into the tracks: the inner points replace the segment's interior. Higher
/// indices go first so the earlier ones stay valid.
fn apply(pcb: &mut Pcb, mut plans: Vec<Planned>) {
    plans.sort_by_key(|p| std::cmp::Reverse((p.ti, p.si)));
    for p in plans {
        let t = &mut pcb.tracks[p.ti];
        let mut new = t.points[..=p.si].to_vec();
        new.extend_from_slice(&p.pts[1..p.pts.len() - 1]);
        new.extend_from_slice(&t.points[p.si + 1..]);
        t.points = new;
    }
}

/// Tries items in order. With one item the gain goes to the first that takes it; with more the
/// gain is split evenly over the first `n` items that take their share (n = 2..=MAX_SPLIT).
fn split_search<T>(items: &[T], need: f64, try_one: impl Fn(&T, f64) -> Option<Vec<Planned>>, ok_all: impl Fn(&[Planned]) -> bool) -> Option<Vec<Planned>> {
    for n in 1..=MAX_SPLIT {
        if n == 1 {
            for it in items {
                if let Some(p) = try_one(it, need) {
                    return Some(p);
                }
            }
            continue;
        }
        let mut got: Vec<Planned> = vec![];
        let mut count = 0;
        for it in items {
            if count == n {
                break;
            }
            if let Some(p) = try_one(it, need / n as f64) {
                got.extend(p);
                count += 1;
            }
        }
        if count == n && ok_all(&got) {
            return Some(got);
        }
    }
    None
}

/// Plans `need` extra length on one leg (a list of its segments).
fn plan_leg(pcb: &Pcb, ctx: &Ctx, segs: &[SegRef], need: f64, spec: &TuneSpec) -> Option<Vec<Planned>> {
    let mut segs = segs.to_vec();
    segs.sort_by(|a, b| b.len.total_cmp(&a.len));
    split_search(
        &segs,
        need,
        |s, need| {
            let margin = margin_of(pcb, *s);
            for cand in candidates(spec, need, s.len, margin) {
                let Some(p) = place(pcb, *s, &cand, s.len / 2.0, margin) else { continue };
                let one = vec![p];
                if plan_ok(pcb, ctx, &one) {
                    return Some(one);
                }
            }
            None
        },
        |all| plan_ok(pcb, ctx, all),
    )
}

/// Segment pairs of two legs that run parallel, `nominal` mm apart on one layer, in the same
/// direction, and overlap enough for a bump.
fn coupled_pairs(pcb: &Pcb, ps: &[SegRef], ns: &[SegRef], nominal: f64) -> Vec<(SegRef, SegRef)> {
    let mut ps = ps.to_vec();
    ps.sort_by(|a, b| b.len.total_cmp(&a.len));
    let mut out = vec![];
    for p in &ps {
        let tp = &pcb.tracks[p.ti];
        let (a, b) = (f2(tp.points[p.si]), f2(tp.points[p.si + 1]));
        let u = unit(sub(b, a));
        let nrm = (-u.1, u.0);
        let margin = margin_of(pcb, *p);
        for q in ns {
            let tq = &pcb.tracks[q.ti];
            if tq.layer != tp.layer {
                continue;
            }
            let (c, d) = (f2(tq.points[q.si]), f2(tq.points[q.si + 1]));
            let uq = unit(sub(d, c));
            if dot(u, uq) < 0.9998 {
                continue;
            }
            let mid_q = scale(add(c, d), 0.5);
            let dperp = dot(sub(mid_q, a), nrm);
            if (dperp.abs() - nominal).abs() > COUPLING_TOL_MM {
                continue;
            }
            let (s0, s1) = (dot(sub(c, a), u), dot(sub(d, a), u));
            let (lo, hi) = (s0.min(s1).max(0.0), s0.max(s1).min(p.len));
            if hi - lo < 2.0 * margin {
                continue;
            }
            out.push((*p, *q));
            if out.len() >= MAX_COUPLED_PAIRS {
                return out;
            }
        }
    }
    out
}

/// Plans `need` extra length on a pair's two legs together: bumps on the first leg, and the same
/// bumps offset on the second leg (miter offset, so the legs stay apart as they were).
fn plan_coupled(pcb: &Pcb, ctx: &Ctx, pairs: &[(SegRef, SegRef)], need: f64, spec: &TuneSpec) -> Option<Vec<Planned>> {
    split_search(
        pairs,
        need,
        |&(p, q), need| {
            let mp = margin_of(pcb, p);
            let mq = margin_of(pcb, q);
            let tp = &pcb.tracks[p.ti];
            let tq = &pcb.tracks[q.ti];
            let (a, b) = (f2(tp.points[p.si]), f2(tp.points[p.si + 1]));
            let u = unit(sub(b, a));
            let nrm = (-u.1, u.0);
            let (c, d) = (f2(tq.points[q.si]), f2(tq.points[q.si + 1]));
            let uq = unit(sub(d, c));
            let mid_q = scale(add(c, d), 0.5);
            let dperp = dot(sub(mid_q, a), nrm);
            let side = if dperp >= 0.0 { 1.0 } else { -1.0 };
            let gap = dperp.abs();
            for cand in candidates(spec, need, p.len, mp) {
                let Some(pp) = place(pcb, p, &cand, p.len / 2.0, mp) else { continue };
                let m = pp.pts.len();
                let mut q_pts = vec![tq.points[q.si]];
                let mut ok = true;
                for i in 1..m - 1 {
                    let (x, y, z) = (f2(pp.pts[i - 1]), f2(pp.pts[i]), f2(pp.pts[i + 1]));
                    let d1 = unit(sub(y, x));
                    let d2 = unit(sub(z, y));
                    let l1 = (-d1.1, d1.0);
                    let l2 = (-d2.1, d2.0);
                    let denom = 1.0 + dot(l1, l2);
                    if denom < 1e-6 {
                        ok = false;
                        break;
                    }
                    let miter = scale(add(l1, l2), 1.0 / denom);
                    let o = add(y, scale(miter, side * gap));
                    let sq = dot(sub(o, c), uq);
                    if sq < mq || sq > q.len - mq {
                        ok = false;
                        break;
                    }
                    q_pts.push([Nm::from_mm(o.0), Nm::from_mm(o.1)]);
                }
                if !ok {
                    continue;
                }
                q_pts.push(tq.points[q.si + 1]);
                let both = vec![
                    pp,
                    Planned {
                        ti: q.ti,
                        si: q.si,
                        pts: q_pts,
                    },
                ];
                if plan_ok(pcb, ctx, &both) {
                    return Some(both);
                }
            }
            None
        },
        |all| plan_ok(pcb, ctx, all),
    )
}

/// Clearance errors of the board (the Clearance DRC rule).
fn clearance_errors(pcb: &Pcb) -> usize {
    crate::drc::run(
        pcb,
        &crate::drc::DrcOptions {
            only: vec!["Clearance".into()],
            max: 0,
        },
    )
    .len()
}

/// Tunes one leg (its measured length and segments) to `target`. Returns its final length and the
/// number of bumps placed.
/// Measures a leg: its length and its track segments.
type Measure = dyn Fn(&Pcb) -> Result<(f64, Vec<SegRef>), String>;

fn tune_leg(pcb: &mut Pcb, measure: &Measure, target: f64, spec: &TuneSpec) -> Result<(f64, usize), String> {
    let (cur, segs) = measure(pcb)?;
    let need = target - cur;
    if need.abs() <= TUNE_EPS_MM {
        return Ok((cur, 0));
    }
    if need < 0.0 {
        return Err(format!("already {cur:.3} mm, longer than the target {target:.3} mm"));
    }
    let ctx = Ctx::new(pcb);
    let plans = plan_leg(pcb, &ctx, &segs, need, spec).ok_or_else(|| {
        format!(
            "no room for {need:.3} mm of bumps on the segments (style {:?}, amplitude {:.3} mm, spacing {:.3} mm): try a larger amplitude, another style, or segments with room",
            spec.style,
            spec.amplitude.mm64(),
            spec.spacing.mm64()
        )
    })?;
    let placed = plans.len();
    apply(pcb, plans);
    Ok((measure(pcb)?.0, placed))
}

fn check_accept(name: &str, len: f64, target: f64) -> Result<(), String> {
    if (len - target).abs() > TUNE_ACCEPT_MM {
        Err(format!("'{name}' reached {len:.3} mm, not the target {target:.3} mm"))
    } else {
        Ok(())
    }
}

fn tune_pair(pcb: &mut Pcb, i: usize, target: f64, spec: &TuneSpec) -> Result<TuneOutcome, String> {
    let dp = pcb.diff_pairs.get(i).cloned().ok_or("No such differential pair")?;
    let (pid, nid) = (dp.positive, dp.negative);
    let pname = pcb.net(pid).map_or(String::new(), |n| n.name.clone());
    let nname = pcb.net(nid).map_or(String::new(), |n| n.name.clone());
    let (lp, ln) = (net_length(pcb, pid), net_length(pcb, nid));
    let longer = lp.max(ln);
    if longer > target + TUNE_EPS_MM {
        return Err(format!(
            "the pair '{}' is already {longer:.3} mm, longer than the target {target:.3} mm",
            dp.name
        ));
    }
    let mut placed = 0;
    let gc = target - longer;
    if gc > TUNE_EPS_MM {
        let (w, g, _) = pcb.rules.diff_pair(&ObjectProps {
            net: Some(pname.clone()),
            ..Default::default()
        });
        let nominal = w.mm64() + g.mm64();
        let pairs = coupled_pairs(pcb, &net_segs(pcb, pid), &net_segs(pcb, nid), nominal);
        let ctx = Ctx::new(pcb);
        let plans = plan_coupled(pcb, &ctx, &pairs, gc, spec).ok_or_else(|| {
            format!(
                "no room to tune the pair '{}' together: its legs need parallel segments {nominal:.3} mm apart with room for the bumps",
                dp.name
            )
        })?;
        placed += plans.len();
        apply(pcb, plans);
    }
    // Residual skew: each leg goes to the target on its own (the shorter one gets the bumps).
    let mp = move |p: &Pcb| -> Result<(f64, Vec<SegRef>), String> { Ok((net_length(p, pid), net_segs(p, pid))) };
    let mn = move |p: &Pcb| -> Result<(f64, Vec<SegRef>), String> { Ok((net_length(p, nid), net_segs(p, nid))) };
    let (fp, a1) = tune_leg(pcb, &mp, target, spec)?;
    let (fn_, a2) = tune_leg(pcb, &mn, target, spec)?;
    check_accept(&pname, fp, target)?;
    check_accept(&nname, fn_, target)?;
    Ok(TuneOutcome {
        lengths: vec![(pname, fp), (nname, fn_)],
        placed: placed + a1 + a2,
    })
}

fn run_target(pcb: &mut Pcb, target: TuneTarget, t: f64, spec: &TuneSpec) -> Result<TuneOutcome, String> {
    match target {
        TuneTarget::Net(net) => {
            let name = pcb.net(net).map(|n| n.name.clone()).ok_or("No such net")?;
            let m = move |p: &Pcb| -> Result<(f64, Vec<SegRef>), String> { Ok((net_length(p, net), net_segs(p, net))) };
            let (len, placed) = tune_leg(pcb, &m, t, spec)?;
            check_accept(&name, len, t)?;
            Ok(TuneOutcome {
                lengths: vec![(name, len)],
                placed,
            })
        }
        TuneTarget::XSignal(i) => {
            let xs = pcb.xsignals.get(i).cloned().ok_or("No such xSignal")?;
            let m = move |p: &Pcb| -> Result<(f64, Vec<SegRef>), String> {
                let xp = xsignals::xsignal_path(p, &xs)?;
                let segs: Vec<SegRef> = xp.segments.iter().map(|&(ti, si)| seg_ref(p, ti, si)).collect();
                Ok((xp.length_mm, segs))
            };
            let (len, placed) = tune_leg(pcb, &m, t, spec)?;
            check_accept(&xs_name(pcb, i), len, t)?;
            Ok(TuneOutcome {
                lengths: vec![(xs_name(pcb, i), len)],
                placed,
            })
        }
        TuneTarget::Pair(i) => tune_pair(pcb, i, t, spec),
    }
}

fn xs_name(pcb: &Pcb, i: usize) -> String {
    pcb.xsignals.get(i).map_or(String::new(), |x| x.name.clone())
}

/// Tunes a net, an xSignal or a differential pair to `target_mm` with bumps of `spec`. A pair's
/// legs are bumped together first (the coupled part), then each leg goes to the target on its own.
/// Final lengths are within `TUNE_ACCEPT_MM`. Nothing changes on error; the Clearance DRC error
/// count must not grow.
pub fn tune_to(pcb: &mut Pcb, target: TuneTarget, target_mm: f64, spec: &TuneSpec) -> Result<TuneOutcome, String> {
    if !(target_mm.is_finite() && target_mm > 0.0) {
        return Err("the target length must be positive".into());
    }
    if spec.amplitude <= Nm::ZERO {
        return Err("the amplitude must be positive".into());
    }
    if spec.spacing <= Nm::ZERO {
        return Err("the spacing must be positive".into());
    }
    if spec.min_radius < Nm::ZERO {
        return Err("the minimum radius must not be negative".into());
    }
    let base = clearance_errors(pcb);
    let saved = pcb.tracks.clone();
    let res = run_target(pcb, target, target_mm, spec).and_then(|out| {
        let after = clearance_errors(pcb);
        if after > base {
            Err(format!("the bumps would add {} clearance error(s); nothing changed", after - base))
        } else {
            Ok(out)
        }
    });
    match res {
        Ok(out) => Ok(out),
        Err(e) => {
            pcb.tracks = saved;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A board with the given nets (all in class "Default").
    fn board(names: &[&str]) -> (Pcb, Vec<NetId>) {
        let mut pcb = Pcb::default();
        let ids = names.iter().map(|n| pcb.add_net(n, "Default")).collect();
        (pcb, ids)
    }

    fn track(pcb: &mut Pcb, net: NetId, layer: Layer, width: f64, pts: &[(f64, f64)]) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(width),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn lengths_of_tracks_and_arcs() {
        let (mut pcb, ids) = board(&["A", "B"]);
        let a = ids[0];
        track(&mut pcb, a, Layer::Top, 0.2, &[(0.0, 0.0), (3.0, 0.0), (3.0, 4.0)]);
        // Half circle of radius 2 mm on copper: pi * 2.
        pcb.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Top,
            net: a,
            center: pt(0.0, 0.0),
            radius: Nm::from_mm(2.0),
            start_deg: 0.0,
            end_deg: 180.0,
            width: Nm::from_mm(0.2),
        });
        // A track of another net must not count.
        track(&mut pcb, ids[1], Layer::Bottom, 0.2, &[(0.0, 0.0), (10.0, 0.0)]);
        // Track 3 + 4 mm, half circle of radius 2 mm; the other net's 10 mm track is not counted.
        let expect = 3.0 + 4.0 + 2.0 * std::f64::consts::PI;
        assert!(close(net_length(&pcb, a), expect), "{}", net_length(&pcb, a));
    }

    #[test]
    fn via_barrel_is_added_when_the_net_has_copper_on_both_sides() {
        let (mut pcb, ids) = board(&["A"]);
        let a = ids[0];
        track(&mut pcb, a, Layer::Top, 0.2, &[(0.0, 0.0), (5.0, 0.0)]);
        track(&mut pcb, a, Layer::Bottom, 0.2, &[(5.0, 0.0), (10.0, 0.0)]);
        pcb.vias.push(Via {
            pos: pt(5.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: a,
            ..Default::default()
        });
        let top = pcb.stackup.layers.iter().position(|r| r.layer == Some(Layer::Top)).unwrap();
        let bot = pcb.stackup.layers.iter().position(|r| r.layer == Some(Layer::Bottom)).unwrap();
        let barrel: f64 = pcb.stackup.layers[top..=bot].iter().map(|r| r.thickness.mm64()).sum();
        assert!(barrel > 1.0 && barrel < 1.6, "barrel {barrel}");
        assert!(close(net_length(&pcb, a), 10.0 + barrel));

        // A via with copper on one layer only has no barrel.
        let (mut one, ids) = board(&["B"]);
        let b = ids[0];
        track(&mut one, b, Layer::Top, 0.2, &[(0.0, 0.0), (5.0, 0.0)]);
        one.vias.push(Via {
            pos: pt(5.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: b,
            ..Default::default()
        });
        assert!(close(net_length(&one, b), 5.0));
    }

    #[test]
    fn a_blind_via_has_the_barrel_of_its_span_only() {
        let (mut pcb, ids) = board(&["A"]);
        pcb.stackup = crate::model::Stackup::with_copper_layers(4);
        let a = ids[0];
        track(&mut pcb, a, Layer::Top, 0.2, &[(0.0, 0.0), (5.0, 0.0)]);
        track(&mut pcb, a, Layer::Mid(1), 0.2, &[(5.0, 0.0), (10.0, 0.0)]);
        pcb.vias.push(Via {
            pos: pt(5.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: a,
            from: Layer::Top,
            to: Layer::Mid(1),
            ..Default::default()
        });
        let span = crate::board::hdi::span_thickness(&pcb.stackup, Layer::Top, Layer::Mid(1)).mm64();
        assert!(close(net_length(&pcb, a), 10.0 + span), "{}", net_length(&pcb, a));
    }

    #[test]
    fn diff_pair_names_are_found_with_each_pattern() {
        let (pcb, _) = board(&["USB_P", "USB_N", "CLK+", "CLK-", "ETHP", "ETHN", "LONE_P", "_P", "_N", "GND"]);
        let mut found: Vec<(String, String, String)> = find_diff_pairs_by_name(&pcb)
            .into_iter()
            .map(|(base, p, n)| (base, pcb.net(p).unwrap().name.clone(), pcb.net(n).unwrap().name.clone()))
            .collect();
        found.sort();
        assert_eq!(
            found,
            vec![
                ("CLK".to_string(), "CLK+".to_string(), "CLK-".to_string()),
                ("ETH".to_string(), "ETHP".to_string(), "ETHN".to_string()),
                ("USB".to_string(), "USB_P".to_string(), "USB_N".to_string()),
            ]
        );
    }

    #[test]
    fn add_diff_pair_checks_nets_and_conflicts() {
        let (mut pcb, _) = board(&["P1", "N1", "P2", "N2"]);
        assert!(add_diff_pair(&mut pcb, "D1", "P1", "missing").is_err());
        assert!(add_diff_pair(&mut pcb, "D1", "P1", "P1").is_err());
        add_diff_pair(&mut pcb, "D1", "P1", "N1").unwrap();
        assert!(add_diff_pair(&mut pcb, "D2", "P1", "N2").is_err(), "net already paired");
        assert!(add_diff_pair(&mut pcb, "D1", "P2", "N2").is_err(), "name taken");
        add_diff_pair(&mut pcb, "D2", "P2", "N2").unwrap();
        assert_eq!(pcb.diff_pairs.len(), 2);
    }

    #[test]
    fn parallel_pair_has_no_uncoupled_length_and_diverging_pair_has_some() {
        let (mut pcb, ids) = board(&["P", "N"]);
        let (p, n) = (ids[0], ids[1]);
        // Width 0.2 and gap 0.2 by default: nominal spacing 0.4 mm.
        track(&mut pcb, p, Layer::Top, 0.2, &[(0.0, 0.0), (10.0, 0.0)]);
        track(&mut pcb, n, Layer::Top, 0.2, &[(0.0, 0.4), (10.0, 0.4)]);
        add_diff_pair(&mut pcb, "D", "P", "N").unwrap();
        let r = diff_pair_report(&pcb);
        assert_eq!(r.len(), 1);
        assert!(close(r[0].1, 10.0) && close(r[0].2, 10.0));
        assert!(r[0].3 < 1e-9, "uncoupled {}", r[0].3);

        // N diverges from 0.4 mm to 3 mm over 10 mm: the far part is uncoupled.
        let (mut pcb, ids) = board(&["P", "N"]);
        track(&mut pcb, ids[0], Layer::Top, 0.2, &[(0.0, 0.0), (10.0, 0.0)]);
        track(&mut pcb, ids[1], Layer::Top, 0.2, &[(0.0, 0.4), (10.0, 3.0)]);
        add_diff_pair(&mut pcb, "D", "P", "N").unwrap();
        let u = diff_pair_report(&pcb)[0].3;
        assert!(u > 5.0 && u < 10.0, "uncoupled {u}");
    }

    #[test]
    fn matched_groups_use_longest_or_target_and_rule_tolerance() {
        let (mut pcb, ids) = board(&["A", "B", "C"]);
        track(&mut pcb, ids[0], Layer::Top, 0.2, &[(0.0, 0.0), (10.0, 0.0)]);
        track(&mut pcb, ids[1], Layer::Top, 0.2, &[(0.0, 1.0), (11.8, 1.0)]);
        track(&mut pcb, ids[2], Layer::Top, 0.2, &[(0.0, 2.0), (12.0, 2.0)]);
        add_length_group(&mut pcb, "G", &["A", "B", "C"], 0.0).unwrap();
        let r = matched_length_report(&pcb);
        assert_eq!(r.len(), 3);
        assert!(r.iter().all(|x| close(x.3, 12.0)));
        let ok: Vec<bool> = r.iter().map(|x| x.4).collect();
        assert_eq!(ok, vec![false, true, true], "A is 2 mm short, B 0.2 mm, C is the target");

        add_length_group(&mut pcb, "T", &["A"], 10.0).unwrap();
        let t = matched_length_report(&pcb).into_iter().find(|x| x.0 == "T").unwrap();
        assert!(close(t.3, 10.0) && t.4);
        assert!(add_length_group(&mut pcb, "X", &["nope"], 0.0).is_err());
    }

    fn path_len(p: &[Pt]) -> f64 {
        polyline_len(p)
    }

    fn all_45_multiples(p: &[Pt]) -> bool {
        p.windows(2).all(|w| {
            let (dx, dy) = (w[1][0].mm64() - w[0][0].mm64(), w[1][1].mm64() - w[0][1].mm64());
            if dx.hypot(dy) < 1e-6 {
                return true;
            }
            let ang = dy.atan2(dx).to_degrees().rem_euclid(45.0);
            ang < 0.01 || (45.0 - ang) < 0.01
        })
    }

    #[test]
    fn meander_adds_the_length_keeps_ends_and_uses_45_degree_angles() {
        let line = vec![pt(0.0, 0.0), pt(20.0, 0.0), pt(20.0, 5.0)];
        for &(extra, amp, sp) in &[(2.0, 0.5, 0.4), (6.0, 1.0, 0.3), (0.5, 0.2, 0.2)] {
            let out = meander(&line, extra, Nm::from_mm(amp), Nm::from_mm(sp));
            assert_eq!(out.first(), line.first());
            assert_eq!(out.last(), line.last());
            let added = path_len(&out) - path_len(&line);
            assert!((added - extra).abs() <= extra * 0.01, "extra {extra}: added {added}");
            assert!(all_45_multiples(&out), "{out:?}");
        }
        // The first segment is the longest here, so the meander lands on it and the corner stays.
        let out = meander(&line, 2.0, Nm::from_mm(0.5), Nm::from_mm(0.4));
        assert!(out.contains(&pt(20.0, 0.0)));
    }

    #[test]
    fn meander_returns_the_input_when_it_cannot_fit() {
        let short = vec![pt(0.0, 0.0), pt(1.0, 0.0)];
        assert_eq!(meander(&short, 5.0, Nm::from_mm(1.0), Nm::from_mm(0.4)), short);
        assert_eq!(meander(&short, 0.0, Nm::from_mm(1.0), Nm::from_mm(0.4)), short);
    }

    #[test]
    fn tune_net_reaches_the_target_and_reports_errors() {
        let (mut pcb, ids) = board(&["CLK"]);
        let n = ids[0];
        track(&mut pcb, n, Layer::Top, 0.2, &[(0.0, 0.0), (30.0, 0.0), (30.0, 10.0)]);
        let len = tune_net(&mut pcb, n, 45.0, Nm::from_mm(1.0), Nm::from_mm(0.4)).unwrap();
        assert!((len - 45.0).abs() <= 0.5, "len {len}");
        assert!((net_length(&pcb, n) - len).abs() < 1e-9);
        // Track ends are kept.
        let pts = &pcb.tracks[0].points;
        assert_eq!(pts.first(), Some(&pt(0.0, 0.0)));
        assert_eq!(pts.last(), Some(&pt(30.0, 10.0)));

        assert!(tune_net(&mut pcb, n, 10.0, Nm::from_mm(1.0), Nm::from_mm(0.4)).is_err(), "already longer");
        let before = pcb.tracks[0].points.clone();
        assert!(tune_net(&mut pcb, n, 500.0, Nm::from_mm(1.0), Nm::from_mm(0.4)).is_err(), "does not fit");
        assert_eq!(pcb.tracks[0].points, before, "failed tune changes nothing");
        assert!(tune_net(&mut pcb, n, 45.0, Nm::ZERO, Nm::from_mm(0.4)).is_err());
    }

    /// Smallest and largest distance from a sample of `a` (20 per segment, skipping `margin` mm at each
    /// end of a segment) to the polyline `b`. Samples are taken on `a` and on `b` by the caller.
    fn sampled_distance_range(a: &[Pt], b: &[Pt], margin: f64) -> (f64, f64) {
        let (mut lo, mut hi) = (f64::INFINITY, 0.0f64);
        for w in a.windows(2) {
            let (p0, p1) = (f2(w[0]), f2(w[1]));
            let len = dist(p0, p1);
            for k in 0..=20 {
                let t = k as f64 / 20.0;
                if t * len < margin || (1.0 - t) * len < margin {
                    continue;
                }
                let q = (p0.0 + (p1.0 - p0.0) * t, p0.1 + (p1.1 - p0.1) * t);
                let d = b
                    .windows(2)
                    .map(|s| point_segment_distance(q, f2(s[0]), f2(s[1])))
                    .fold(f64::INFINITY, f64::min);
                lo = lo.min(d);
                hi = hi.max(d);
            }
        }
        (lo, hi)
    }

    #[test]
    fn coupled_meander_keeps_the_spacing_the_ends_and_the_added_length() {
        let p_line = vec![pt(0.0, 0.0), pt(30.0, 0.0)];
        let n_line = vec![pt(0.0, 0.3), pt(30.0, 0.3)];
        let gap = Nm::from_mm(0.3);
        let (np, nn) = meander_pair(&p_line, &n_line, 3.0, Nm::from_mm(1.0), Nm::from_mm(0.4), gap, None).expect("fits on 30 mm");
        assert_eq!(np.first(), p_line.first());
        assert_eq!(np.last(), p_line.last());
        assert_eq!(nn.first(), n_line.first());
        assert_eq!(nn.last(), n_line.last());
        assert!(np.len() > 2 && nn.len() > 2, "bumps were added");

        // Centre-to-centre distance along each track, sampled, to the other track. Along the legs (0.15 mm
        // away from every corner) it is 0.3 within 0.005. At a mitred corner the outer vertex of one track
        // is 0.3 / cos(22.5 deg) = 0.325 from the other track's nearest point (the inner vertex is exactly
        // 0.3 from its segment): the mitre never brings the tracks closer than 0.3 and never farther than that.
        for (a, b) in [(&np, &nn), (&nn, &np)] {
            let (leg_lo, leg_hi) = sampled_distance_range(a, b, 0.15);
            assert!(leg_lo > 0.3 - 0.005 && leg_hi < 0.3 + 0.005, "leg distance range {leg_lo}..{leg_hi}");
            let (all_lo, all_hi) = sampled_distance_range(a, b, 0.0);
            assert!(all_lo > 0.3 - 0.001, "never closer than the spacing: {all_lo}");
            assert!(all_hi < 0.3 / 22.5f64.to_radians().cos() + 0.002, "corner vertices: {all_hi}");
        }
        let added_p = polyline_len(&np) - polyline_len(&p_line);
        let added_n = polyline_len(&nn) - polyline_len(&n_line);
        let avg = (added_p + added_n) / 2.0;
        assert!((avg - 3.0).abs() < 0.02, "average added {avg} (p {added_p}, n {added_n})");
        assert!(all_45_multiples(&np) && all_45_multiples(&nn));
    }

    #[test]
    fn coupled_meander_returns_none_when_the_run_is_too_short_or_too_tight() {
        let p_line = vec![pt(0.0, 0.0), pt(3.0, 0.0)];
        let n_line = vec![pt(0.0, 0.3), pt(3.0, 0.3)];
        let gap = Nm::from_mm(0.3);
        assert!(
            meander_pair(&p_line, &n_line, 3.0, Nm::from_mm(1.0), Nm::from_mm(0.4), gap, None).is_none(),
            "3 mm run"
        );
        // No parallel run: the N track is 2 mm away, not at the pair spacing.
        let far = vec![pt(0.0, 2.0), pt(30.0, 2.0)];
        let long = vec![pt(0.0, 0.0), pt(30.0, 0.0)];
        assert!(
            meander_pair(&long, &far, 3.0, Nm::from_mm(1.0), Nm::from_mm(0.4), gap, None).is_none(),
            "no coupled run"
        );
        // A 0.01 mm extra needs a bump below 2 * gap.
        assert!(
            meander_pair(&long, &n_line, 0.01, Nm::from_mm(1.0), Nm::from_mm(0.4), gap, None).is_none(),
            "tiny extra"
        );
        assert!(meander_pair(&long, &n_line, 0.0, Nm::from_mm(1.0), Nm::from_mm(0.4), gap, None).is_none());
    }
}

#[cfg(test)]
mod net_length_tests {
    use super::*;
    use crate::model::{Layer, Track};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn track(pcb: &mut Pcb, net: NetId, layer: Layer, pts: &[(f64, f64)]) {
        pcb.tracks.push(Track {
            locked: false,
            layer,
            width: Nm::from_mm(0.2),
            points: pts.iter().map(|&(x, y)| pt(x, y)).collect(),
            net,
        });
    }

    #[test]
    fn straight_track_is_its_length() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (3.0, 4.0)]);
        let len = net_length_parts(&pcb, n);
        assert!((len.tracks_mm - 5.0).abs() < 1e-9);
        assert_eq!(len.via_mm, 0.0);
        assert!((len.total_mm - 5.0).abs() < 1e-9);
    }

    #[test]
    fn y_shaped_net_counts_all_three_branches() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("N", "Default");
        // Three branches of 2, 3 and 4 mm from the junction at the origin.
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (2.0, 0.0)]);
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (0.0, 3.0)]);
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (-4.0, 0.0)]);
        // Another net's track is not counted.
        let other = pcb.add_net("O", "Default");
        track(&mut pcb, other, Layer::Top, &[(0.0, 0.0), (10.0, 0.0)]);
        assert!((net_length(&pcb, n) - 9.0).abs() < 1e-9);
    }

    #[test]
    fn via_between_two_layers_adds_the_stackup_height_between_them() {
        let mut pcb = Pcb::default();
        pcb.stackup = crate::model::Stackup::with_copper_layers(4);
        let n = pcb.add_net("N", "Default");
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)]);
        track(&mut pcb, n, Layer::Mid(1), &[(5.0, 0.0), (10.0, 0.0)]);
        pcb.vias.push(Via {
            pos: pt(5.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: n,
            from: Layer::Top,
            to: Layer::Bottom,
            ..Default::default()
        });
        // The via is declared through, but the copper reaches Top and Mid 1 only: the barrel is Top..Mid 1.
        let height = crate::board::hdi::span_thickness(&pcb.stackup, Layer::Top, Layer::Mid(1)).mm64();
        let len = net_length_parts(&pcb, n);
        assert!((len.tracks_mm - 10.0).abs() < 1e-9);
        assert!((len.via_mm - height).abs() < 1e-9, "{} vs {height}", len.via_mm);
        assert!((len.total_mm - (10.0 + height)).abs() < 1e-9);
    }

    #[test]
    fn via_joining_the_outermost_layers_spans_the_whole_stack() {
        let mut pcb = Pcb::default();
        pcb.stackup = crate::model::Stackup::with_copper_layers(4);
        let n = pcb.add_net("N", "Default");
        track(&mut pcb, n, Layer::Top, &[(0.0, 0.0), (5.0, 0.0)]);
        track(&mut pcb, n, Layer::Bottom, &[(5.0, 0.0), (10.0, 0.0)]);
        // Copper on a middle layer at the same place must not shorten the barrel (outermost are Top and Bottom).
        track(&mut pcb, n, Layer::Mid(1), &[(5.0, 0.0), (5.0, 1.0)]);
        pcb.vias.push(Via {
            pos: pt(5.0, 0.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: n,
            from: Layer::Top,
            to: Layer::Bottom,
            ..Default::default()
        });
        let height = crate::board::hdi::span_thickness(&pcb.stackup, Layer::Top, Layer::Bottom).mm64();
        let len = net_length_parts(&pcb, n);
        assert!((len.via_mm - height).abs() < 1e-9);
        assert!((len.tracks_mm - 11.0).abs() < 1e-9);
    }
}
