//! Negative plane layers: checks of the plane copper (`board::planes::plane_copper`)
//! against the other objects of the board.
//!
//! - ShortCircuit: an object whose net differs from the plane area's net (or that has no net)
//!   touches the plane copper. Respects the ShortCircuit rule's `allowed` flag.
//! - Clearance: such an object is closer to the plane than its clearance rule requires.
//! - PlaneConnect (warning, no rule kind of its own): a plane area with no object of its net
//!   connected to it (a split with no connections), or an object of the plane's net that lies in
//!   its own area but does not touch the plane (its thermal relief was cut off, or no connect).
//!
//! The areas of a split are the ones of `Pcb::plane_splits`; outside every split, the plane is the
//! layer's `StackLayer::plane_net`.

use super::clearance::{describe, max_clearance};
use super::ctx::{self, Ctx};
use super::{matrix, DrcOptions, Severity, Violation};
use crate::board::conn_planes;
use crate::board::geom2d::{self, Shape};
use crate::board::planes;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};

/// Kind name of the plane connection warnings (no rule kind).
pub const PLANE_CONNECT: &str = "PlaneConnect";

/// Runs the plane checks of the board (no plane layer: nothing).
pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    let wanted = |k: &str| opts.only.is_empty() || opts.only.iter().any(|o| o == k);
    if pcb.stackup.plane_layers().is_empty() || !(wanted("ShortCircuit") || wanted("Clearance") || wanted(PLANE_CONNECT)) {
        return vec![];
    }
    let ctx = ctx::build(pcb);
    let areas: Vec<(Layer, NetId, Shape)> = pcb
        .stackup
        .plane_layers()
        .into_iter()
        .flat_map(|l| planes::plane_copper(pcb, l).into_iter().map(move |(n, s)| (l, n, s)))
        .collect();
    check_with(pcb, &ctx, &areas)
}

/// The plane checks against the given plane copper, `(layer, net, shape)` as `conn_planes::areas`
/// gives it. `ctx` is the copper context of the board (`ctx::build`).
pub fn check_with(pcb: &Pcb, ctx: &Ctx, areas: &[(Layer, NetId, Shape)]) -> Vec<Violation> {
    let grow = max_clearance(pcb).0 as f64;
    let mut out = vec![];
    for (layer, net, area) in areas {
        if net.is_none() {
            continue;
        }
        let Some(lc) = ctx.layers.iter().find(|l| l.layer == *layer) else { continue };
        let Some((lo, hi)) = conn_planes::bounds(area) else { continue };
        let (lo, hi) = ([lo[0].0 as f64, lo[1].0 as f64], [hi[0].0 as f64, hi[1].0 as f64]);
        let plane = net_props(pcb, *net);
        let plane_name = format!("Plane {} on {}", net_name(pcb, *net), layer.name());
        let mut connected = false;
        for e in &lc.entries {
            let near = e.bbox.1[0] >= lo[0] - grow && e.bbox.0[0] <= hi[0] + grow && e.bbox.1[1] >= lo[1] - grow && e.bbox.0[1] <= hi[1] + grow;
            if !near {
                continue;
            }
            if e.net == *net {
                if !geom2d::intersection(&e.shape, area).is_empty() {
                    connected = true;
                }
                continue;
            }
            let (actual, pa, pb) = geom2d::distance(area, &e.shape);
            let at = mid(pa, pb);
            if actual.0 <= 0 {
                if !pcb.rules.short_circuit_allowed(&plane, &e.props) {
                    out.push(Violation {
                        rule: "ShortCircuit".into(),
                        severity: Severity::Error,
                        message: format!("Short circuit between {} and {}", plane_name, describe(pcb, e.item, *layer)),
                        items: vec![e.item],
                        at,
                        layer: Some(*layer),
                    });
                }
                continue;
            }
            let required = pcb.rules.clearance(&e.props, &plane).max(matrix::class_clearance(&pcb.rules, &e.props, &plane));
            if actual < required {
                out.push(Violation {
                    rule: "Clearance".into(),
                    severity: Severity::Error,
                    message: format!(
                        "Clearance {:.3}mm < {:.3}mm between {} and {}",
                        actual.mm64(),
                        required.mm64(),
                        plane_name,
                        describe(pcb, e.item, *layer)
                    ),
                    items: vec![e.item],
                    at,
                    layer: Some(*layer),
                });
            }
        }
        if !connected {
            out.push(warning(
                format!("{plane_name} has no connections"),
                vec![],
                [Nm(((lo[0] + hi[0]) / 2.0) as i64), Nm(((lo[1] + hi[1]) / 2.0) as i64)],
                *layer,
            ));
        }
    }
    out.extend(unconnected_objects(pcb, ctx, areas));
    out
}

/// Objects of a plane's net that lie in that plane's area but touch none of its copper.
fn unconnected_objects(pcb: &Pcb, ctx: &Ctx, areas: &[(Layer, NetId, Shape)]) -> Vec<Violation> {
    let mut out = vec![];
    for lc in &ctx.layers {
        if !pcb.stackup.plane_layers().contains(&lc.layer) {
            continue;
        }
        for e in &lc.entries {
            if e.net.is_none() {
                continue;
            }
            let c = [(e.bbox.0[0] + e.bbox.1[0]) / 2.0, (e.bbox.0[1] + e.bbox.1[1]) / 2.0];
            let owner = area_owner(pcb, lc.layer, c);
            if owner != e.net {
                continue;
            }
            let on_plane = areas
                .iter()
                .filter(|(l, n, _)| *l == lc.layer && *n == owner)
                .any(|(_, _, a)| !geom2d::intersection(&e.shape, a).is_empty());
            if !on_plane {
                out.push(warning(
                    format!(
                        "{} is not connected to plane {} on {} (no thermal connection)",
                        describe(pcb, e.item, lc.layer),
                        net_name(pcb, owner),
                        lc.layer.name()
                    ),
                    vec![e.item],
                    [Nm(c[0] as i64), Nm(c[1] as i64)],
                    lc.layer,
                ));
            }
        }
    }
    out
}

/// The net whose plane covers point `p` (nm) on `layer`: the split holding it, else the layer's plane net.
fn area_owner(pcb: &Pcb, layer: Layer, p: [f64; 2]) -> NetId {
    for s in pcb.plane_splits.iter().filter(|s| s.layer == layer) {
        if in_ring(p, &s.outline) {
            return s.net;
        }
    }
    pcb.stackup.layers.iter().find(|r| r.layer == Some(layer)).map_or(NetId::NONE, |r| r.plane_net)
}

/// Even-odd test of a point (nm) against a ring of points.
fn in_ring(p: [f64; 2], ring: &[Pt]) -> bool {
    let n = ring.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = ([ring[i][0].0 as f64, ring[i][1].0 as f64], [ring[j][0].0 as f64, ring[j][1].0 as f64]);
        if (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn mid(a: Pt, b: Pt) -> Pt {
    [Nm((a[0].0 + b[0].0) / 2), Nm((a[1].0 + b[1].0) / 2)]
}

fn warning(message: String, items: Vec<BoardItem>, at: Pt, layer: Layer) -> Violation {
    Violation {
        rule: PLANE_CONNECT.into(),
        severity: Severity::Warning,
        message,
        items,
        at,
        layer: Some(layer),
    }
}

fn net_props(pcb: &Pcb, id: NetId) -> ObjectProps {
    match pcb.net(id) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    }
}

fn net_name(pcb: &Pcb, id: NetId) -> String {
    pcb.net(id).map(|n| n.name.clone()).unwrap_or_else(|| "(no net)".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::geom2d::Polygon;
    use crate::model::{Stackup, Via};

    fn pt(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A fake plane area: a rectangle with square holes (what `plane_copper` would return).
    fn fake_area(x0: f64, y0: f64, x1: f64, y1: f64, holes: &[(f64, f64, f64)]) -> Shape {
        let sq = |x: f64, y: f64, r: f64| vec![pt(x - r, y - r), pt(x + r, y - r), pt(x + r, y + r), pt(x - r, y + r)];
        vec![Polygon {
            outer: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)],
            holes: holes.iter().map(|&(x, y, r)| sq(x, y, r)).collect(),
        }]
    }

    fn via(pcb: &mut Pcb, x: f64, y: f64, net: NetId) {
        pcb.vias.push(Via {
            pos: pt(x, y),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net,
            ..Default::default()
        });
    }

    /// Four-layer board; net 1 is the plane net of Mid-Layer 1 (a flagged plane row).
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        let gnd = pcb.add_net("GND", "Default");
        pcb.add_net("VCC", "Default");
        pcb.stackup = Stackup::with_copper_layers(4);
        let row = pcb.stackup.layers.iter_mut().find(|r| r.layer == Some(Layer::Mid(1))).expect("Mid-Layer 1");
        row.plane = true;
        row.plane_net = gnd;
        pcb
    }

    fn areas(net: NetId, shape: Shape) -> Vec<(Layer, NetId, Shape)> {
        vec![(Layer::Mid(1), net, shape)]
    }

    fn run(pcb: &Pcb, areas: &[(Layer, NetId, Shape)]) -> Vec<Violation> {
        let ctx = ctx::build(pcb);
        check_with(pcb, &ctx, areas)
    }

    fn count(v: &[Violation], rule: &str) -> usize {
        v.iter().filter(|x| x.rule == rule).count()
    }

    #[test]
    fn a_via_of_another_net_on_the_plane_is_a_short() {
        let mut pcb = board();
        let vcc = NetId(2);
        via(&mut pcb, 0.0, 0.0, vcc);
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[])));
        assert_eq!(count(&v, "ShortCircuit"), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Error);
        assert_eq!(v[0].items.len(), 1);
    }

    #[test]
    fn a_short_can_be_allowed_by_a_rule() {
        use crate::model::rules::{Rule, RuleKind, Scope};
        let mut pcb = board();
        via(&mut pcb, 0.0, 0.0, NetId(2));
        pcb.rules
            .add(Rule {
                name: "allow".into(),
                enabled: true,
                priority: 1,
                scope: Scope::All,
                scope2: Scope::All,
                kind: RuleKind::ShortCircuit { allowed: true },
            })
            .unwrap();
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[])));
        assert_eq!(count(&v, "ShortCircuit"), 0);
    }

    #[test]
    fn an_object_inside_the_clearance_of_the_plane_is_a_clearance_violation() {
        let mut pcb = board();
        // The plane ends at x = 5; the via (dia 0.6, radius 0.3) centre at x = 5.35 leaves a gap of 0.05.
        via(&mut pcb, 5.35, 0.0, NetId(2));
        let plane = areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[]));
        let v = run(&pcb, &plane);
        assert_eq!(count(&v, "Clearance"), 1, "{v:?}");
        // At 0.5 mm the gap (0.2 mm) is the default clearance: not a violation.
        let mut far = board();
        via(&mut far, 5.8, 0.0, NetId(2));
        assert_eq!(count(&run(&far, &plane), "Clearance"), 0);
    }

    #[test]
    fn a_plane_with_no_connections_is_a_warning() {
        let pcb = board();
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[])));
        let warn: Vec<_> = v.iter().filter(|x| x.rule == PLANE_CONNECT && x.message.contains("no connections")).collect();
        assert_eq!(warn.len(), 1, "{v:?}");
        assert_eq!(warn[0].severity, Severity::Warning);
    }

    #[test]
    fn a_via_of_the_plane_net_inside_the_plane_is_connected() {
        let mut pcb = board();
        via(&mut pcb, 1.0, 1.0, NetId(1));
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[])));
        assert_eq!(count(&v, PLANE_CONNECT), 0, "{v:?}");
    }

    #[test]
    fn a_via_of_the_plane_net_cut_off_from_its_plane_is_reported() {
        // The via is in the plane's area but a clearance hole (no connect) surrounds it.
        let mut pcb = board();
        via(&mut pcb, 1.0, 1.0, NetId(1));
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[(1.0, 1.0, 0.8)])));
        let cut: Vec<_> = v.iter().filter(|x| x.rule == PLANE_CONNECT && x.message.contains("not connected")).collect();
        assert_eq!(cut.len(), 1, "{v:?}");
        assert_eq!(cut[0].items.len(), 1);
    }

    #[test]
    fn a_via_of_the_plane_net_in_another_split_is_not_its_own_plane() {
        // The split of net 2 covers the via: the via is not expected to connect to net 1's plane there.
        let mut pcb = board();
        via(&mut pcb, 1.0, 1.0, NetId(1));
        pcb.plane_splits.push(crate::model::PlaneSplit {
            layer: Layer::Mid(1),
            net: NetId(2),
            outline: vec![pt(0.0, 0.0), pt(3.0, 0.0), pt(3.0, 3.0), pt(0.0, 3.0)],
        });
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[(1.0, 1.0, 0.8)])));
        // Only net 1's own area warns (it has no connection); the via is not judged against net 2's split.
        assert_eq!(count(&v, PLANE_CONNECT), 1, "{v:?}");
        assert!(v.iter().any(|x| x.message.contains("has no connections")));
        assert!(v.iter().all(|x| !x.message.contains("not connected")));
    }

    #[test]
    fn an_object_of_the_plane_net_is_never_a_short_with_its_own_plane() {
        let mut pcb = board();
        via(&mut pcb, 0.0, 0.0, NetId(1));
        let v = run(&pcb, &areas(NetId(1), fake_area(-5.0, -5.0, 5.0, 5.0, &[])));
        assert_eq!(count(&v, "ShortCircuit") + count(&v, "Clearance"), 0, "{v:?}");
    }
}
