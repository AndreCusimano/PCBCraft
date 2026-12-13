//! Multi-trace (bus) routing. Several
//! connections whose start pads sit along one row are routed as parallel tracks on one copper
//! layer, keeping their order and a constant pitch.
//!
//! Method: the start row gives the bus direction (snapped to 0/45/90°) and the member order.
//! Each row gets a straight stub (the lanes start `s0` away from the row). A virtual fat track as
//! wide as the whole bus (`(n-1)·pitch + width`) is routed with `find_path` between the two stub
//! ends, which keeps the Clearance rule to other nets for the outer lanes. Member k then runs on
//! the polyline offset of that guide by its lane distance (mitred offsets: parallel runs keep the
//! pitch, 45° corners keep it perpendicular). Each pad reaches its lane through a fan: straight
//! out of the row, then one 45° leg. A member whose lane or fan is blocked is routed on its own
//! with `find_path` and reported as a warning.
//!
//! v1 limits: one layer per bus (no vias); the row must be 0/45/90° (other rows snap); the end
//! row must face the start row (the bus turns on its end stub); board-edge clearance of the fans
//! and stubs is not checked (the guide is).

use super::{find_path, request_for, CornerStyle, RouteRequest};
use crate::board::geom2d;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb, Track};
use crate::units::{Nm, Pt};

/// A point or vector in nanometres.
type P = [f64; 2];

/// Added to the default pitch (nm, 20 µm) so that rounding never makes a gap smaller than the
/// Clearance rule; same margin as the path finder.
const SAFETY_NM: f64 = 20_000.0;
/// Points closer than this (nm) are one point.
const MERGE_NM: f64 = 1_000.0;
/// Lengths of the free guide stub beyond the lane origins, in units of the lane height `s0`.
const STUB_STEPS: [f64; 3] = [1.0, 2.0, 4.0];

/// One connection of the bus: its net and its two pad centres.
#[derive(Clone, Debug, PartialEq)]
pub struct BusMember {
    pub net: NetId,
    pub start: Pt,
    pub end: Pt,
}

#[derive(Clone, Debug, PartialEq)]
pub struct BusRequest {
    pub members: Vec<BusMember>,
    pub layer: Layer,
    /// Track width (None: the widest preferred width of the members' Width rules).
    pub width: Option<Nm>,
    /// Centre-to-centre pitch (None: width + clearance + 20 µm).
    pub pitch: Option<Nm>,
}

/// How one member was routed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    /// On its lane of the bus.
    OnBus,
    /// Its lane was blocked: routed on its own with `find_path`.
    Individual,
    /// Not routed at all (no path, even on its own).
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemberOutcome {
    pub net: NetId,
    pub lane: Lane,
    /// Length of the member's copper in mm (0 when failed).
    pub length_mm: f64,
}

#[derive(Clone, Debug, Default)]
pub struct BusResult {
    /// The tracks added, grouped by member in bus order.
    pub tracks: Vec<Track>,
    /// One entry per member, in bus order.
    pub members: Vec<MemberOutcome>,
    pub warnings: Vec<String>,
    pub pitch: Nm,
    pub width: Nm,
}

fn pf(p: Pt) -> P {
    [p[0].0 as f64, p[1].0 as f64]
}

fn tp(p: P) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

fn sub(a: P, b: P) -> P {
    [a[0] - b[0], a[1] - b[1]]
}

fn add(a: P, b: P) -> P {
    [a[0] + b[0], a[1] + b[1]]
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

fn unit(v: P) -> Option<P> {
    let l = dot(v, v).sqrt();
    (l > 1e-9).then(|| scale(v, 1.0 / l))
}

/// Left normal (rotated +90°).
fn left(u: P) -> P {
    [-u[1], u[0]]
}

fn centroid(ps: &[P]) -> P {
    let n = ps.len() as f64;
    scale(ps.iter().fold([0.0, 0.0], |a, &q| add(a, q)), 1.0 / n)
}

fn net_props(pcb: &Pcb, net: NetId) -> ObjectProps {
    match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

fn net_name(pcb: &Pcb, net: NetId) -> String {
    pcb.net(net).map_or_else(|| "?".to_string(), |n| n.name.clone())
}

/// Net of a board object (`NetId::NONE` for none).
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
        _ => none,
    }
}

/// A copy of the board in which every net of `nets` is `into`: the path finder then treats the
/// whole bus as one net, so its pads and copper are not obstacles for the guide. Search only.
fn merged_board(pcb: &Pcb, nets: &[NetId], into: NetId) -> Pcb {
    let re = |n: &mut NetId| {
        if nets.contains(n) {
            *n = into;
        }
    };
    let mut q = pcb.clone();
    for t in &mut q.tracks {
        re(&mut t.net);
    }
    for v in &mut q.vias {
        re(&mut v.net);
    }
    for a in &mut q.arcs {
        re(&mut a.net);
    }
    for f in &mut q.fills {
        re(&mut f.net);
    }
    for r in &mut q.regions {
        re(&mut r.net);
    }
    for fp in &mut q.footprints {
        for (_, net) in &mut fp.pad_nets {
            re(net);
        }
    }
    q
}

/// The start-row direction: the two farthest start pads, snapped to 0/45/90°.
fn row_direction(s: &[P]) -> Option<P> {
    let (mut best, mut bd) = ((0, 1), -1.0);
    for i in 0..s.len() {
        for j in i + 1..s.len() {
            let d = dist(s[i], s[j]);
            if d > bd {
                bd = d;
                best = (i, j);
            }
        }
    }
    let v = sub(s[best.1], s[best.0]);
    if dist(s[best.0], s[best.1]) < 1.0 {
        return None;
    }
    let step = std::f64::consts::FRAC_PI_4;
    let a = (v[1].atan2(v[0]) / step).round() * step;
    Some([a.cos(), a.sin()])
}

/// The polyline `c` moved by `s` along its left normal, with mitred corners. None when a short
/// leg would reverse.
fn offset(c: &[P], s: f64) -> Option<Vec<P>> {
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

/// The points from `from` (not included) to `to` (included) on a 45° fan: one 45° leg out of the
/// pad, sideways by the lateral offset `a` and outwards by |a|, then straight along `u` into `to`.
/// Diagonals leaving neighbouring pads are then one pad pitch apart (they never converge), which
/// is what keeps the fan clear of the next member. None when `to` is behind `from`, or the lateral
/// offset does not fit before `to`.
fn fan(from: P, to: P, u: P) -> Option<Vec<P>> {
    let v = sub(to, from);
    let b = dot(v, u);
    let a = dot(v, left(u));
    if b < -MERGE_NM {
        return None;
    }
    let r = a.abs();
    if b - r < -MERGE_NM {
        return None;
    }
    if r <= MERGE_NM || b - r <= MERGE_NM {
        return Some(vec![to]);
    }
    let corner = add(add(from, scale(left(u), a)), scale(u, r));
    Some(vec![corner, to])
}

/// Straightens the guide: a point of its middle (the two stub ends stay fixed) is dropped when a
/// 45°/90° connection to a later point keeps the envelope clear. Short legs left by the path
/// finder around obstacles are what makes the mitred offset of an outer lane reverse.
fn smooth(g: Vec<P>, clear: &dyn Fn(&[P]) -> bool) -> Vec<P> {
    let n = g.len();
    if n < 5 {
        return g;
    }
    // Indices kept: 0, 1 (start stub), n-2, n-1 (end stub); the middle may be shortcut.
    let mut out = vec![g[0], g[1]];
    let mut i = 1;
    while i < n - 2 {
        let mut picked: Option<(usize, Vec<P>)> = None;
        for j in (i + 2..=n - 2).rev() {
            let (a, b) = (g[i], g[j]);
            let d = sub(b, a);
            let m = d[0].abs().min(d[1].abs());
            let (sx, sy) = (d[0].signum(), d[1].signum());
            let straight = d[0].abs() < MERGE_NM || d[1].abs() < MERGE_NM || (d[0].abs() - d[1].abs()).abs() < MERGE_NM;
            let mut options: Vec<Vec<P>> = Vec::new();
            if straight {
                options.push(vec![]);
            }
            options.push(vec![[a[0] + sx * m, a[1] + sy * m]]);
            options.push(vec![[b[0] - sx * m, b[1] - sy * m]]);
            for corners in options {
                let mut pts = vec![a];
                pts.extend(corners.iter().copied());
                pts.push(b);
                if clear(&pts) {
                    picked = Some((j, corners));
                    break;
                }
            }
            if picked.is_some() {
                break;
            }
        }
        match picked {
            Some((j, corners)) => {
                out.extend(corners);
                out.push(g[j]);
                i = j;
            }
            None => {
                out.push(g[i + 1]);
                i += 1;
            }
        }
    }
    out.push(g[n - 2]);
    out.push(g[n - 1]);
    tidy(out)
}

/// Drops consecutive points closer than MERGE_NM.
fn tidy(pts: Vec<P>) -> Vec<P> {
    let mut out: Vec<P> = Vec::with_capacity(pts.len());
    for p in pts {
        if out.last().is_none_or(|&q| dist(q, p) >= MERGE_NM) {
            out.push(p);
        }
    }
    out
}

/// One segment of a track as a shape on `layer`.
fn seg_shape(t: &Track, seg: usize, layer: Layer) -> geom2d::Shape {
    let mut q = Pcb::default();
    q.tracks.push(t.clone());
    geom2d::item_shape(&q, BoardItem::TrackSeg { track: 0, seg }, layer)
}

/// Shapes (one per segment) of a track, on `layer`.
fn track_shapes(t: &Track, layer: Layer) -> Vec<geom2d::Shape> {
    (0..t.points.len().saturating_sub(1)).map(|s| seg_shape(t, s, layer)).collect()
}

/// Copper obstacles of the board on `layer` for the clearance checks: (net, props, shape).
type Item = (NetId, ObjectProps, geom2d::Shape);

/// Routes the bus. Returns the tracks and the outcome of every member. Err when no guide
/// (the bus as a whole) fits between the rows, or the request is malformed.
pub fn route_bus(pcb: &Pcb, req: &BusRequest) -> Result<BusResult, String> {
    let n = req.members.len();
    let layer = req.layer;
    if n < 2 {
        return Err("A bus needs at least two connections".into());
    }
    if !layer.is_copper() || !pcb.stackup.copper_layers().contains(&layer) {
        return Err(format!("{} is not a copper layer of this board", layer.name()));
    }
    for (i, m) in req.members.iter().enumerate() {
        if m.net.is_none() {
            return Err("Every bus connection needs a net".into());
        }
        if req.members[..i].iter().any(|o| o.net == m.net) {
            return Err(format!("Net {} appears twice in the bus", net_name(pcb, m.net)));
        }
    }

    // Width: the largest preferred width of the members, unless given. Pitch: width + clearance.
    let props: Vec<ObjectProps> = req.members.iter().map(|m| net_props(pcb, m.net)).collect();
    let width = match req.width {
        Some(w) => w,
        None => req
            .members
            .iter()
            .map(|m| request_for(pcb, m.net, m.start, layer, m.end, vec![layer]).width)
            .max()
            .unwrap_or(Nm::ZERO),
    };
    if width <= Nm::ZERO {
        return Err("The bus width must be positive".into());
    }
    let mut clr = Nm::ZERO;
    for i in 0..n {
        for j in i + 1..n {
            clr = clr.max(pcb.rules.clearance(&props[i], &props[j]));
        }
    }
    let min_pitch = width + clr;
    let pitch = match req.pitch {
        Some(p) => p,
        None => Nm(min_pitch.0 + SAFETY_NM as i64),
    };
    if pitch < min_pitch {
        return Err(format!("The pitch {:.3} mm is below width + clearance ({:.3} mm)", pitch.mm(), min_pitch.mm()));
    }
    let pitch_f = pitch.0 as f64;

    let s: Vec<P> = req.members.iter().map(|m| pf(m.start)).collect();
    let e: Vec<P> = req.members.iter().map(|m| pf(m.end)).collect();
    let cs = centroid(&s);
    let ce = centroid(&e);
    let t = row_direction(&s).ok_or("The start pads are all at one point: a bus needs a row of pads")?;
    let p = left(t);

    // Bus order: the members along the start row.
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| dot(sub(s[a], cs), t).total_cmp(&dot(sub(s[b], cs), t)).then(a.cmp(&b)));
    let mid = (n as f64 - 1.0) / 2.0;
    let lane_x = |k: usize| (k as f64 - mid) * pitch_f;

    // Lane height: every pad must reach its lane through a 45° fan.
    let dx = (0..n)
        .map(|k| {
            let m = order[k];
            (dot(sub(s[m], cs), t) - lane_x(k)).abs().max((dot(sub(e[m], ce), t) - lane_x(k)).abs())
        })
        .fold(0.0, f64::max);
    let s0 = dx + pitch_f;

    // The guide: a virtual track as wide as the bus, routed on the board with every member net
    // merged into the first one (their own pads and copper are not obstacles for it).
    let nets: Vec<NetId> = req.members.iter().map(|m| m.net).collect();
    let net0 = req.members[0].net;
    let search = merged_board(pcb, &nets, net0);
    let width_env = Nm(((n - 1) as f64 * pitch_f).round() as i64 + width.0);
    let pref = if dot(sub(ce, cs), p) >= 0.0 { 1.0 } else { -1.0 };
    // The end stub points back toward the start row.
    let ne = scale(p, if dot(sub(cs, ce), p) >= 0.0 { 1.0 } else { -1.0 });

    // Copper of the board on the layer, for the clearance checks of new copper.
    let mut items: Vec<Item> = Vec::new();
    for it in geom2d::all_items(pcb) {
        let shape = geom2d::item_shape(pcb, it, layer);
        if !shape.is_empty() {
            items.push((item_net(pcb, it), pcb.item_props(it), shape));
        }
    }

    // The envelope of a guide must keep the Clearance rule to every other net (bus members are
    // not obstacles to it).
    let env_clear = |pts: &[P]| -> bool {
        let tr = Track {
            locked: false,
            layer,
            width: width_env,
            points: pts.iter().map(|&q| tp(q)).collect(),
            net: net0,
        };
        clash(&tr, layer, &nets, &props[0], &items, pcb).is_none()
    };

    // Extra clearance around the envelope (0, one pitch, two pitches): a wider margin makes the
    // path turn round an obstacle corner on a wider radius, so the inner lanes keep legs long
    // enough for their offsets.
    let base_clr = pcb.rules.clearance(&props[0], &ObjectProps::default());
    let mut cands: Vec<(P, Vec<P>)> = Vec::new();
    'search: for side in [pref, -pref] {
        let ns = scale(p, side);
        for mult in STUB_STEPS {
            for extra in [0.0, pitch_f, 2.0 * pitch_f] {
                let stub = s0 * mult;
                let g0 = add(cs, scale(ns, s0));
                let g1 = add(cs, scale(ns, s0 + stub));
                let e1 = add(ce, scale(ne, s0 + stub));
                let e0 = add(ce, scale(ne, s0));
                let mut rq = request_for(&search, net0, tp(g1), layer, tp(e1), vec![layer]);
                rq.width = width_env;
                rq.allow_vias = false;
                rq.corners = CornerStyle::Diagonal45;
                rq.clearance = Some(Nm(base_clr.0 + extra as i64));
                let Some(res) = find_path(&search, &rq) else { continue };
                if res.tracks.len() != 1 || !res.vias.is_empty() {
                    continue;
                }
                let mut g = vec![g0];
                g.extend(res.tracks[0].points.iter().map(|&q| pf(q)));
                g.push(e0);
                let g = smooth(tidy(g), &env_clear);
                let sg = if dot(left(ns), t) >= 0.0 { 1.0 } else { -1.0 };
                let all_ok = (0..n).all(|k| offset(&g, sg * lane_x(k)).is_some());
                cands.push((ns, g));
                if all_ok {
                    break 'search;
                }
            }
        }
    }
    // Of the guides found, keep the one that lets the most lanes be offset: a short leg of the
    // path can be too short for the mitred offset of an outer lane (it would reverse).
    let lanes_ok = |ns: P, g: &[P]| -> usize {
        let sg = if dot(left(ns), t) >= 0.0 { 1.0 } else { -1.0 };
        (0..n).filter(|&k| offset(g, sg * lane_x(k)).is_some()).count()
    };
    let guide = cands.into_iter().fold(None, |best: Option<(usize, (P, Vec<P>))>, (ns, g)| {
        let score = lanes_ok(ns, &g);
        match best {
            Some((b, _)) if b >= score => best,
            _ => Some((score, (ns, g))),
        }
    });
    let Some((_, (ns, g))) = guide else {
        return Err(format!(
            "No way for {n} traces of width {:.3} mm at pitch {:.3} mm between the two rows: the other copper blocks the whole bus",
            width.mm(),
            pitch.mm()
        ));
    };
    // Lane k sits at (k - mid)·pitch along the row at the start, and the offset sign follows it.
    let sigma = if dot(left(ns), t) >= 0.0 { 1.0 } else { -1.0 };

    let mut work = pcb.clone();
    let mut tracks: Vec<Track> = Vec::new();
    let mut members: Vec<MemberOutcome> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for (k, &m) in order.iter().enumerate() {
        let member = &req.members[m];
        let name = net_name(pcb, member.net);
        let lane_track = offset(&g, sigma * lane_x(k)).and_then(|off| {
            let mut pts: Vec<P> = vec![s[m]];
            pts.extend(fan(s[m], off[0], ns)?);
            pts.extend(off[1..].iter().copied());
            let fe = fan(e[m], *off.last()?, ne)?;
            for q in fe[..fe.len() - 1].iter().rev() {
                pts.push(*q);
            }
            pts.push(e[m]);
            let pts = tidy(pts);
            (pts.len() >= 2).then(|| Track {
                locked: false,
                layer,
                width,
                points: pts.into_iter().map(tp).collect(),
                net: member.net,
            })
        });

        let mut why: Option<String> = match &lane_track {
            None => Some("no clear fan or lane".to_string()),
            Some(track) => clash(track, layer, &[member.net], &props[m], &items, pcb),
        };
        if let (None, Some(track)) = (&why, &lane_track) {
            let mine = ObjectProps {
                layer: Some(layer),
                ..net_props(pcb, member.net)
            };
            let shapes = track_shapes(track, layer);
            for sh in shapes {
                items.push((member.net, mine.clone(), sh));
            }
            work.tracks.push(track.clone());
            let len = track_len(track);
            tracks.push(track.clone());
            members.push(MemberOutcome {
                net: member.net,
                lane: Lane::OnBus,
                length_mm: len,
            });
            continue;
        }
        let reason = why.take().unwrap_or_default();

        // Blocked lane: route this member on its own.
        let mut rq: RouteRequest = request_for(&work, member.net, member.start, layer, member.end, vec![layer]);
        rq.allow_vias = false;
        match find_path(&work, &rq) {
            Some(res) if res.vias.is_empty() => {
                warnings.push(format!("{name}: cannot follow the bus ({reason}); routed individually"));
                let mut len = 0.0;
                for track in res.tracks {
                    let mine = ObjectProps {
                        layer: Some(layer),
                        ..net_props(pcb, member.net)
                    };
                    for sh in track_shapes(&track, layer) {
                        items.push((member.net, mine.clone(), sh));
                    }
                    len += track_len(&track);
                    work.tracks.push(track.clone());
                    tracks.push(track);
                }
                members.push(MemberOutcome {
                    net: member.net,
                    lane: Lane::Individual,
                    length_mm: len,
                });
            }
            _ => {
                warnings.push(format!("{name}: cannot follow the bus ({reason}) and has no route of its own; left unrouted"));
                members.push(MemberOutcome {
                    net: member.net,
                    lane: Lane::Failed,
                    length_mm: 0.0,
                });
            }
        }
    }

    Ok(BusResult {
        tracks,
        members,
        warnings,
        pitch,
        width,
    })
}

/// Length of a track in mm.
fn track_len(t: &Track) -> f64 {
    t.points.windows(2).map(|w| dist(pf(w[0]), pf(w[1]))).sum::<f64>() / 1e6
}

/// The first reason a new track of `net` breaks the clearance to other copper, None when clear.
fn clash(track: &Track, layer: Layer, skip: &[NetId], mine_props: &ObjectProps, items: &[Item], pcb: &Pcb) -> Option<String> {
    let mine = ObjectProps {
        layer: Some(layer),
        ..mine_props.clone()
    };
    for sh in track_shapes(track, layer) {
        if sh.is_empty() {
            continue;
        }
        for (inet, props, other) in items {
            if skip.contains(inet) {
                continue;
            }
            let need = pcb.rules.clearance(&mine, props);
            if geom2d::distance(&sh, other).0 < need {
                return Some(format!("clearance to {}", net_name(pcb, *inet)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drc::{self, DrcOptions};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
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

    /// Four connections: starts on the row y = 10, ends on the row y = 40, at a 2.54 mm pin pitch.
    fn header_bus(p: &mut Pcb, names: &[&str]) -> Vec<BusMember> {
        names
            .iter()
            .enumerate()
            .map(|(k, name)| {
                let net = p.add_net(name, "Default");
                let x = 20.0 + 2.54 * k as f64;
                BusMember {
                    net,
                    start: pt(x, 10.0),
                    end: pt(x, 40.0),
                }
            })
            .collect()
    }

    fn polyline(t: &Track) -> Vec<P> {
        t.points.iter().map(|&q| pf(q)).collect()
    }

    /// Distance from `p` to a polyline (mm).
    fn dist_to_line(p: P, line: &[P]) -> f64 {
        line.windows(2)
            .map(|w| {
                let (a, b) = (w[0], w[1]);
                let d = sub(b, a);
                let l2 = dot(d, d).max(1e-12);
                let t = (dot(sub(p, a), d) / l2).clamp(0.0, 1.0);
                dist(p, add(a, scale(d, t)))
            })
            .fold(f64::MAX, f64::min)
            / 1e6
    }

    /// Points of a polyline every `step` nm along it.
    fn samples(line: &[P], step: f64) -> Vec<P> {
        let mut out = Vec::new();
        for w in line.windows(2) {
            let len = dist(w[0], w[1]);
            let n = (len / step).ceil().max(1.0) as usize;
            for i in 0..n {
                out.push(add(w[0], scale(sub(w[1], w[0]), i as f64 / n as f64)));
            }
        }
        out.push(*line.last().unwrap());
        out
    }

    /// The board with the bus tracks added.
    fn with(p: &Pcb, r: &BusResult) -> Pcb {
        let mut q = p.clone();
        q.tracks.extend(r.tracks.iter().cloned());
        q
    }

    /// Track of `net` in a bus result.
    fn track_of(r: &BusResult, net: NetId) -> &Track {
        r.tracks.iter().find(|t| t.net == net).expect("a track for the net")
    }

    #[test]
    fn four_trace_bus_around_an_obstacle() {
        let mut p = Pcb::default();
        let members = header_bus(&mut p, &["D0", "D1", "D2", "D3"]);
        let wall = p.add_net("WALL", "Default");
        // A wall of another net between the rows, longer than the bus is wide.
        wire(&mut p, wall, Layer::Top, &[(18.0, 25.0), (32.0, 25.0)]);
        let req = BusRequest {
            members: members.clone(),
            layer: Layer::Top,
            width: None,
            pitch: None,
        };
        let r = route_bus(&p, &req).expect("a bus");
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert!(r.members.iter().all(|m| m.lane == Lane::OnBus), "{:?}", r.members);
        assert_eq!(r.tracks.len(), 4);
        let pitch = r.pitch.mm64();
        eprintln!("bus pitch {pitch:.4} mm, width {:.4} mm", r.width.mm64());

        // Every track starts at its start pad and ends at its end pad.
        for m in &members {
            let t = track_of(&r, m.net);
            assert!(dist(pf(t.points[0]), pf(m.start)) < 2.0, "start of {:?}", m.net);
            assert!(dist(pf(*t.points.last().unwrap()), pf(m.end)) < 2.0, "end of {:?}", m.net);
        }

        // Order preserved: at y = 32 each member crosses once, and left to right they keep the start order.
        let mut cross: Vec<(f64, usize)> = Vec::new();
        for (k, m) in members.iter().enumerate() {
            let line = polyline(track_of(&r, m.net));
            let xs: Vec<f64> = line
                .windows(2)
                .filter(|w| (w[0][1] - 32e6) * (w[1][1] - 32e6) <= 0.0 && w[0][1] != w[1][1])
                .map(|w| w[0][0] + (32e6 - w[0][1]) * (w[1][0] - w[0][0]) / (w[1][1] - w[0][1]))
                .collect();
            assert_eq!(xs.len(), 1, "member {k} crosses y=32 {} times", xs.len());
            cross.push((xs[0], k));
        }
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        let order: Vec<usize> = cross.iter().map(|c| c.1).collect();
        assert_eq!(order, vec![0, 1, 2, 3], "order at y=32");

        // Pitch along the coupled part: samples of member k that lie within 1.5 pitch of member k+1
        // are at exactly the pitch from it (the lanes are parallel offsets).
        let mut coupled = 0usize;
        let mut exact = 0usize;
        for k in 0..3 {
            let a = polyline(track_of(&r, members[k].net));
            let b = polyline(track_of(&r, members[k + 1].net));
            for q in samples(&a, 0.05e6) {
                let d = dist_to_line(q, &b);
                if d < 1.5 * pitch {
                    coupled += 1;
                    if (d - pitch).abs() < 0.002 {
                        exact += 1;
                    }
                }
            }
        }
        eprintln!("coupled samples {coupled}, at pitch {exact}");
        assert!(coupled > 200, "a coupled part exists ({coupled})");
        assert!(exact as f64 >= 0.6 * coupled as f64, "pitch kept on {exact} of {coupled} samples");

        // Clearance and no crossings: the whole board passes the design-rule check.
        let q = with(&p, &r);
        let v = drc::run(&q, &DrcOptions::default());
        assert!(v.is_empty(), "DRC: {:?}", v.iter().map(|x| &x.message).collect::<Vec<_>>());
    }

    #[test]
    fn a_given_pitch_is_used() {
        let mut p = Pcb::default();
        let members = header_bus(&mut p, &["D0", "D1", "D2", "D3"]);
        let req = BusRequest {
            members,
            layer: Layer::Top,
            width: Some(mm(0.25)),
            pitch: Some(mm(0.6)),
        };
        let r = route_bus(&p, &req).expect("a bus");
        assert_eq!(r.pitch, mm(0.6));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        let a = polyline(&r.tracks[1]);
        let b = polyline(&r.tracks[2]);
        let d = dist_to_line(a[a.len() / 2], &b);
        assert!((d - 0.6).abs() < 0.002, "distance {d}");
    }

    #[test]
    fn a_pitch_below_width_plus_clearance_is_refused() {
        let mut p = Pcb::default();
        let members = header_bus(&mut p, &["D0", "D1"]);
        let req = BusRequest {
            members,
            layer: Layer::Top,
            width: Some(mm(0.25)),
            pitch: Some(mm(0.3)),
        };
        assert!(route_bus(&p, &req).is_err());
    }

    #[test]
    fn a_member_with_a_blocked_lane_is_reported() {
        let mut p = Pcb::default();
        let members = header_bus(&mut p, &["D0", "D1", "D2", "D3"]);
        let block = p.add_net("BLOCK", "Default");
        // A foreign stub across the end pad of the last member: that member cannot be reached.
        let (x, y) = (members[3].end[0].mm64(), members[3].end[1].mm64());
        wire(&mut p, block, Layer::Top, &[(x, y - 0.5), (x, y + 0.5)]);
        let req = BusRequest {
            members: members.clone(),
            layer: Layer::Top,
            width: None,
            pitch: None,
        };
        let r = route_bus(&p, &req).expect("a bus");
        assert_eq!(r.members[3].lane, Lane::Failed, "{:?}", r.members);
        assert!(r.warnings.iter().any(|w| w.contains("D3")), "{:?}", r.warnings);
        assert!(r.members[..3].iter().all(|m| m.lane == Lane::OnBus), "{:?}", r.members);
    }
}
