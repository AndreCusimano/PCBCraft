//! Track checks of the advanced DRC: the return path and acute angles.
//!
//! - ReturnPath (`RuleKind::ReturnPath { classes, max_gap_crossing }`): a track of a listed net class
//!   runs over a reference layer. The reference is the copper layer the track's profile names
//!   (`ImpedanceLayer::ref_above/ref_below`), else the neighbour copper layer that carries a reference
//!   (a plane with a net, then ground copper). The expected reference net is the plane's net on a
//!   plane layer; on a signal layer it is the ground copper (a net whose name contains "GND", or
//!   "VSS"/"GROUND"). Each track segment is sampled along its centre line; every run of samples that
//!   lies outside the reference copper and is longer than `max_gap_crossing` is a violation (a split
//!   of the plane, a void, the edge of the plane area, a missing reference).
//! - AcuteAngle (`RuleKind::AcuteAngle { min_deg }`, warning): two tracks of one net and layer meeting
//!   at a point (or the two sides of one corner) at an angle below `min_deg` (acid trap / sliver).
//!   The limit is the one of the rule that wins for the track's properties.

use super::clearance::describe;
use super::ctx::{self, Ctx};
use super::{DrcOptions, Severity, Violation};
use crate::board::geom2d::Shape;
use crate::board::planes;
use crate::model::rules::{ObjectProps, RuleKind, Scope};
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};
use std::collections::HashMap;

/// Spacing of the samples along a track when it is tested against the reference copper (mm).
const STEP_MM: f64 = 0.05;

/// A ring of a reference shape with its bounding box, in mm.
struct Ring {
    lo: [f64; 2],
    hi: [f64; 2],
    pts: Vec<[f64; 2]>,
}

impl Ring {
    fn new(pts: &[Pt]) -> Ring {
        let pts: Vec<[f64; 2]> = pts.iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect();
        let mut lo = [f64::MAX; 2];
        let mut hi = [f64::MIN; 2];
        for p in &pts {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        Ring { lo, hi, pts }
    }

    /// Even-odd test; the box is checked first, so most rings cost four comparisons.
    fn contains(&self, p: [f64; 2]) -> bool {
        if p[0] < self.lo[0] || p[0] > self.hi[0] || p[1] < self.lo[1] || p[1] > self.hi[1] {
            return false;
        }
        let mut inside = false;
        let mut j = self.pts.len() - 1;
        for i in 0..self.pts.len() {
            let (a, b) = (self.pts[i], self.pts[j]);
            if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
                inside = !inside;
            }
            j = i;
        }
        inside
    }
}

/// One outer ring with its holes.
struct Piece {
    outer: Ring,
    holes: Vec<Ring>,
}

fn pieces_of(shape: &Shape) -> Vec<Piece> {
    shape
        .iter()
        .filter(|p| p.outer.len() >= 3)
        .map(|p| Piece {
            outer: Ring::new(&p.outer),
            holes: p.holes.iter().filter(|h| h.len() >= 3).map(|h| Ring::new(h)).collect(),
        })
        .collect()
}

fn covered(pieces: &[Piece], p: [f64; 2]) -> bool {
    pieces.iter().any(|pc| pc.outer.contains(p) && !pc.holes.iter().any(|h| h.contains(p)))
}

/// The reference copper of one signal layer.
struct Reference {
    label: String,
    pieces: Vec<Piece>,
}

/// Ground by name: "GND" anywhere in the name, "VSS", or "GROUND".
pub fn is_ground_name(name: &str) -> bool {
    let u = name.to_ascii_uppercase();
    u.contains("GND") || u == "VSS" || u.contains("GROUND")
}

/// Copper layers of the stack-up, or Top and Bottom when the stack-up has none.
fn copper_order(pcb: &Pcb) -> Vec<Layer> {
    let copper = pcb.stackup.copper_layers();
    if copper.is_empty() {
        vec![Layer::Top, Layer::Bottom]
    } else {
        copper
    }
}

/// Ground copper of a layer, from the copper context (pours, fills, tracks of a ground net).
fn has_ground(pcb: &Pcb, ctx: &Ctx, layer: Layer) -> bool {
    ctx.layers
        .iter()
        .find(|l| l.layer == layer)
        .is_some_and(|l| l.entries.iter().any(|e| pcb.net(e.net).is_some_and(|n| is_ground_name(&n.name))))
}

/// The reference layer of a track on `layer`: the impedance profile's reference when one names it,
/// else the best neighbour (score: a plane with a net 2, ground copper 1, else 0; ties keep the
/// first neighbour, the one above).
fn reference_layer(pcb: &Pcb, ctx: &Ctx, layer: Layer) -> Option<Layer> {
    let mut cands: Vec<Layer> = vec![];
    for profile in &pcb.stackup.impedance {
        for il in profile.layers.iter().filter(|il| il.enabled && il.layer == layer) {
            for r in [il.ref_above, il.ref_below].into_iter().flatten() {
                if !cands.contains(&r) {
                    cands.push(r);
                }
            }
        }
    }
    if cands.is_empty() {
        let copper = copper_order(pcb);
        let i = copper.iter().position(|l| *l == layer)?;
        if i > 0 {
            cands.push(copper[i - 1]);
        }
        if i + 1 < copper.len() {
            cands.push(copper[i + 1]);
        }
    }
    let score = |c: Layer| {
        if planes::is_plane(pcb, c) && !planes::plane_net(pcb, c).is_none() {
            2
        } else if has_ground(pcb, ctx, c) {
            1
        } else {
            0
        }
    };
    cands
        .iter()
        .enumerate()
        .max_by_key(|(i, c)| (score(**c), std::cmp::Reverse(*i)))
        .map(|(_, c)| *c)
}

/// The reference copper of a signal layer for its tracks. None when the layer has no reference layer.
fn reference_for(pcb: &Pcb, ctx: &Ctx, layer: Layer) -> Option<Reference> {
    let r = reference_layer(pcb, ctx, layer)?;
    if planes::is_plane(pcb, r) {
        let net = planes::plane_net(pcb, r);
        if net.is_none() {
            return None;
        }
        let shape: Shape = planes::plane_copper(pcb, r)
            .into_iter()
            .filter(|(n, _)| *n == net)
            .flat_map(|(_, s)| s)
            .collect();
        let label = format!("{} plane", pcb.net(net).map_or("?".to_string(), |n| n.name.clone()));
        return Some(Reference {
            label: format!("{label} on {}", r.name()),
            pieces: pieces_of(&shape),
        });
    }
    let shape: Shape = ctx
        .layers
        .iter()
        .find(|l| l.layer == r)
        .map(|l| {
            l.entries
                .iter()
                .filter(|e| pcb.net(e.net).is_some_and(|n| is_ground_name(&n.name)))
                .flat_map(|e| e.shape.clone())
                .collect()
        })
        .unwrap_or_default();
    Some(Reference {
        label: format!("ground copper on {}", r.name()),
        pieces: pieces_of(&shape),
    })
}

/// Runs over the segment a -> b: the runs of samples outside the reference copper longer than
/// `max_gap_mm`, as (midpoint, length in mm).
fn uncovered_runs(pieces: &[Piece], a: Pt, b: Pt, max_gap_mm: f64) -> Vec<([f64; 2], f64)> {
    let (ax, ay) = (a[0].mm64(), a[1].mm64());
    let (bx, by) = (b[0].mm64(), b[1].mm64());
    let len = ((bx - ax).powi(2) + (by - ay).powi(2)).sqrt();
    if len <= 0.0 {
        return vec![];
    }
    let n = ((len / STEP_MM).ceil() as usize).max(1);
    let h = len / n as f64;
    let at = |k: usize| {
        let t = k as f64 / n as f64;
        [ax + (bx - ax) * t, ay + (by - ay) * t]
    };
    let mut out = vec![];
    let mut emit = |s: usize, e: usize| {
        let length = (e - s + 1) as f64 * h;
        if length > max_gap_mm + 1e-9 {
            let mid = at((s + e) / 2);
            out.push((mid, length));
        }
    };
    let mut start: Option<usize> = None;
    for k in 0..=n {
        let covered_here = covered(pieces, at(k));
        match (covered_here, start) {
            (false, None) => start = Some(k),
            (true, Some(s)) => {
                emit(s, k - 1);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        emit(s, n);
    }
    out
}

/// Return path violations of the tracks whose net class is in `classes` and whose properties match
/// `scope`, against `max_gap` (a run longer than this is reported).
pub fn return_path(pcb: &Pcb, ctx: &Ctx, classes: &[String], max_gap: Nm, scope: &Scope) -> Vec<Violation> {
    let mut refs: Vec<(Layer, Option<Reference>)> = vec![];
    let mut out = vec![];
    for (ti, t) in pcb.tracks.iter().enumerate() {
        for seg in 0..t.points.len().saturating_sub(1) {
            let item = BoardItem::TrackSeg { track: ti, seg };
            let props = pcb.item_props(item);
            if !props.net_classes.iter().any(|c| classes.contains(c)) || !scope.matches(&props) {
                continue;
            }
            if planes::is_plane(pcb, t.layer) {
                continue;
            }
            if !refs.iter().any(|(l, _)| *l == t.layer) {
                refs.push((t.layer, reference_for(pcb, ctx, t.layer)));
            }
            let Some(reference) = refs.iter().find(|(l, _)| *l == t.layer).and_then(|(_, r)| r.as_ref()) else {
                continue;
            };
            for (at, length) in uncovered_runs(&reference.pieces, t.points[seg], t.points[seg + 1], max_gap.mm64()) {
                out.push(Violation {
                    rule: "ReturnPath".into(),
                    severity: Severity::Error,
                    message: format!(
                        "Return path: {length:.3}mm of {} without {} reference under it",
                        describe(pcb, item, t.layer),
                        reference.label
                    ),
                    items: vec![item],
                    at: [Nm::from_mm(at[0]), Nm::from_mm(at[1])],
                    layer: Some(t.layer),
                });
            }
        }
    }
    out
}

/// The AcuteAngle limit that applies to a track's properties (the winning rule), if any.
fn acute_limit(pcb: &Pcb, props: &ObjectProps) -> Option<f32> {
    match pcb.rules.rule_for("AcuteAngle", props).map(|r| &r.kind) {
        Some(RuleKind::AcuteAngle { min_deg }) => Some(*min_deg),
        _ => None,
    }
}

/// One track end at a point: the unit direction towards the other point of the segment.
struct Leg {
    item: BoardItem,
    dir: [f64; 2],
}

/// Acute angles between track legs of one net and layer that meet at one point (warnings).
pub fn acute_angles(pcb: &Pcb) -> Vec<Violation> {
    let mut joints: HashMap<(Layer, NetId, i64, i64), Vec<Leg>> = HashMap::new();
    for (ti, t) in pcb.tracks.iter().enumerate() {
        if t.net.is_none() {
            continue;
        }
        let n = t.points.len();
        for k in 0..n {
            let p = t.points[k];
            let mut add = |q: Pt, seg: usize| {
                let (dx, dy) = ((q[0].0 - p[0].0) as f64, (q[1].0 - p[1].0) as f64);
                let l = (dx * dx + dy * dy).sqrt();
                if l > 0.0 {
                    let item = BoardItem::TrackSeg { track: ti, seg };
                    joints
                        .entry((t.layer, t.net, p[0].0, p[1].0))
                        .or_default()
                        .push(Leg { item, dir: [dx / l, dy / l] });
                }
            };
            if k > 0 {
                add(t.points[k - 1], k - 1);
            }
            if k + 1 < n {
                add(t.points[k + 1], k);
            }
        }
    }
    let mut keys: Vec<_> = joints.keys().copied().collect();
    keys.sort_unstable();
    let mut out = vec![];
    for key in keys {
        let legs = &joints[&key];
        if legs.len() < 2 {
            continue;
        }
        let (layer, _, x, y) = key;
        let at = [Nm(x), Nm(y)];
        for i in 0..legs.len() {
            for j in i + 1..legs.len() {
                let (a, b) = (&legs[i], &legs[j]);
                let Some(limit) = acute_limit(pcb, &pcb.item_props(a.item)) else { continue };
                let cos = (a.dir[0] * b.dir[0] + a.dir[1] * b.dir[1]).clamp(-1.0, 1.0);
                let deg = cos.acos().to_degrees() as f32;
                if deg < limit {
                    out.push(Violation {
                        rule: "AcuteAngle".into(),
                        severity: Severity::Warning,
                        message: format!(
                            "Acute angle {deg:.1}deg < {limit:.1}deg between {} and {}",
                            describe(pcb, a.item, layer),
                            describe(pcb, b.item, layer)
                        ),
                        items: vec![a.item, b.item],
                        at,
                        layer: Some(layer),
                    });
                }
            }
        }
    }
    out
}

/// Runs the return path rules (one check per enabled `ReturnPath` rule, over its scope) and the
/// acute angle rule (when one is enabled). Nothing runs without such a rule.
pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let wanted = |k: &str| opts.only.is_empty() || opts.only.iter().any(|o| o == k);
    let mut out = vec![];
    let return_rules: Vec<_> = pcb
        .rules
        .rules
        .iter()
        .filter(|r| r.enabled)
        .filter_map(|r| match &r.kind {
            RuleKind::ReturnPath { classes, max_gap_crossing } if wanted("ReturnPath") && !classes.is_empty() => {
                Some((&r.scope, classes.clone(), *max_gap_crossing))
            }
            _ => None,
        })
        .collect();
    if !return_rules.is_empty() {
        let ctx = ctx::build(pcb);
        for (scope, classes, max_gap) in &return_rules {
            out.extend(return_path(pcb, &ctx, classes, *max_gap, scope));
        }
    }
    let acute_on = pcb.rules.rules.iter().any(|r| r.enabled && matches!(r.kind, RuleKind::AcuteAngle { .. }));
    if acute_on && wanted("AcuteAngle") {
        out.extend(acute_angles(pcb));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, RuleSet};
    use crate::model::{Pcb, PlaneSplit, StackKind, Stackup, Track};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    /// A 4-layer board (Top, Mid1, Mid2, Bottom) with Mid1 a GND plane. The track on Top is classed
    /// "HS" (high speed) and the net is HSNET.
    fn board_with_gnd_plane() -> (Pcb, NetId, NetId) {
        let mut p = Pcb::default();
        p.stackup = Stackup::with_copper_layers(4);
        let gnd = p.add_net("GND", "Default");
        let hs = p.add_net("HSNET", "HS");
        for row in p.stackup.layers.iter_mut() {
            if row.kind == StackKind::Copper && row.layer == Some(Layer::Mid(1)) {
                row.plane = true;
                row.plane_net = gnd;
            }
        }
        (p, gnd, hs)
    }

    fn track(p: &mut Pcb, layer: Layer, net: NetId, points: Vec<Pt>) {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(0.2),
            points,
            net,
        });
    }

    fn rules_with(p: &mut Pcb, classes: &[&str], max_gap: f64) {
        p.rules
            .add(Rule {
                name: "Return path".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::ReturnPath {
                    classes: classes.iter().map(|c| c.to_string()).collect(),
                    max_gap_crossing: mm(max_gap),
                },
            })
            .unwrap();
    }

    fn run_return(p: &Pcb) -> Vec<Violation> {
        check(
            p,
            &DrcOptions {
                only: vec!["ReturnPath".into()],
                max: 0,
            },
        )
    }

    #[test]
    fn track_over_solid_plane_is_not_flagged() {
        let (mut p, _, hs) = board_with_gnd_plane();
        track(&mut p, Layer::Top, hs, vec![pt(10.0, 10.0), pt(30.0, 10.0)]);
        rules_with(&mut p, &["HS"], 0.0);
        let v = run_return(&p);
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn track_crossing_a_plane_split_is_flagged_with_its_location() {
        let (mut p, _gnd, hs) = board_with_gnd_plane();
        let vcc = p.add_net("VCC", "Default");
        // A VCC split across the whole board height at x = 18..20 mm (a 0.4 mm gap on each side of
        // its outline in the plane model).
        p.plane_splits.push(PlaneSplit {
            layer: Layer::Mid(1),
            net: vcc,
            outline: vec![pt(18.0, -5.0), pt(20.0, -5.0), pt(20.0, 60.0), pt(18.0, 60.0)],
        });
        track(&mut p, Layer::Top, hs, vec![pt(10.0, 10.0), pt(30.0, 10.0)]);
        rules_with(&mut p, &["HS"], 0.1);
        let v = run_return(&p);
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, "ReturnPath");
        assert_eq!(v[0].severity, Severity::Error);
        assert_eq!(v[0].layer, Some(Layer::Top));
        assert!(v[0].message.contains("GND plane on Mid-Layer 1"), "{}", v[0].message);
        // The gap is about 2 mm wide here (the split), and sits at x = 19 mm.
        let x = v[0].at[0].mm64();
        assert!((x - 19.0).abs() < 0.5, "{x}");
        // The gap is longer than a 5 mm threshold? No: 2 mm < 5 mm, so nothing is reported.
        let mut q = p.clone();
        q.rules = RuleSet::default_set();
        rules_with(&mut q, &["HS"], 5.0);
        assert!(run_return(&q).is_empty());
        // Other classes are not checked.
        let mut other = p.clone();
        other.rules = RuleSet::default_set();
        rules_with(&mut other, &["Power"], 0.1);
        assert!(run_return(&other).is_empty());
    }

    #[test]
    fn acute_angle_is_flagged_and_a_right_angle_is_not() {
        let mut p = Pcb::default();
        let n = p.add_net("SIG", "Default");
        // Two tracks meeting at (10, 10) 30 degrees apart (acute), and a right-angle corner at (30, 10).
        track(&mut p, Layer::Top, n, vec![pt(0.0, 0.0), pt(10.0, 10.0)]);
        let a = 195.0_f64.to_radians();
        track(&mut p, Layer::Top, n, vec![pt(10.0 + 10.0 * a.cos(), 10.0 + 10.0 * a.sin()), pt(10.0, 10.0)]);
        track(&mut p, Layer::Top, n, vec![pt(20.0, 10.0), pt(30.0, 10.0), pt(30.0, 20.0)]);
        p.rules
            .add(Rule {
                name: "Acute".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::AcuteAngle { min_deg: 90.0 },
            })
            .unwrap();
        let v = check(
            &p,
            &DrcOptions {
                only: vec!["AcuteAngle".into()],
                max: 0,
            },
        );
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].rule, "AcuteAngle");
        assert_eq!(v[0].severity, Severity::Warning);
        assert!(v[0].message.contains("30.0deg"), "{}", v[0].message);
        assert!((v[0].at[0].mm64() - 10.0).abs() < 1e-6 && (v[0].at[1].mm64() - 10.0).abs() < 1e-6);

        // Without an enabled AcuteAngle rule nothing is reported at all.
        p.rules.set_enabled("Acute", false).unwrap();
        assert!(check(&p, &DrcOptions::default()).iter().all(|x| x.rule != "AcuteAngle"));
    }
}
