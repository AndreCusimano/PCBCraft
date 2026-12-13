//! Clearance rule: copper-to-copper gap between objects of different nets, checked per copper layer.
//!
//! Rules of the check:
//! - Objects of the same net never violate. `NetId::NONE` is a net of its own ("no net"): two
//!   objects without a net are the same net, an object without a net against a netted one is a
//!   different net.
//! - The required gap is `pcb.rules.clearance(a, b)`: the winning enabled Clearance rule for the
//!   pair (scopes in either order), or the 0.2 mm default.
//! - Pairs with a gap of exactly 0 (touching or overlapping copper of different nets) are not
//!   reported here: they are shorts, for the ShortCircuit check.
//! - Pads of one footprint count like any other pads (different nets).
//! - Only objects on the same copper layer are compared; a through-hole pad and a via count on every
//!   copper layer they touch; a SMD pad only on its own side.

use super::ctx::{self, Ctx};
use super::{matrix, DrcOptions, Severity, Violation};
use crate::model::rules::{default_kind, RuleKind};
use crate::model::{BoardItem, Layer, Pcb};
use crate::units::{Nm, Pt};

/// One clearance violation with its numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub a: BoardItem,
    pub b: BoardItem,
    pub layer: Layer,
    /// Measured gap.
    pub actual: Nm,
    /// Required gap (the winning rule's minimum).
    pub required: Nm,
    /// Midpoint of the two nearest points.
    pub at: Pt,
}

/// Clearance violations of the board, one per offending pair and layer.
pub fn check(pcb: &Pcb, _opts: &DrcOptions) -> Vec<Violation> {
    let ctx = ctx::build(pcb);
    gaps(pcb, &ctx).iter().map(|g| violation(pcb, g)).collect()
}

/// Every pair of copper objects of different nets closer than their required clearance (gap > 0).
pub fn gaps(pcb: &Pcb, ctx: &Ctx) -> Vec<Gap> {
    // Broad phase: boxes grown by the largest clearance any pair can need.
    let grow = max_clearance(pcb).0 as f64;
    let mut out = vec![];
    for lc in &ctx.layers {
        for (i, a) in lc.entries.iter().enumerate() {
            if crate::drc::cancelled() {
                // The partial list is dropped by `run_cancellable`.
                return out;
            }
            let min = [a.bbox.0[0] - grow, a.bbox.0[1] - grow];
            let max = [a.bbox.1[0] + grow, a.bbox.1[1] + grow];
            let mut hits: Vec<usize> = lc.query(min, max).into_iter().filter(|&j| j > i).collect();
            hits.sort_unstable();
            for j in hits {
                let b = &lc.entries[j];
                if a.net == b.net || crate::board::conn_ties::exempt_pair(pcb, a.item, b.item) {
                    continue;
                }
                let required = pcb
                    .rules
                    .clearance(&a.props, &b.props)
                    .max(matrix::class_clearance(&pcb.rules, &a.props, &b.props));
                let (actual, pa, pb) = ctx::distance(a, b);
                if actual.0 <= 0 || actual >= required {
                    continue;
                }
                let mid = |k: usize| Nm((pa[k].0 + pb[k].0) / 2);
                out.push(Gap {
                    a: a.item,
                    b: b.item,
                    layer: lc.layer,
                    actual,
                    required,
                    at: [mid(0), mid(1)],
                });
            }
        }
    }
    out
}

/// Largest Clearance value of the enabled rules and of the default: an upper bound for any pair.
pub(super) fn max_clearance(pcb: &Pcb) -> Nm {
    let mut max = match default_kind("Clearance") {
        Some(RuleKind::Clearance { min }) => min,
        _ => Nm::ZERO,
    };
    for r in pcb.rules.rules.iter().filter(|r| r.enabled) {
        if let RuleKind::Clearance { min } = &r.kind {
            max = max.max(*min);
        }
    }
    max.max(matrix::max_value(&pcb.rules))
}

fn violation(pcb: &Pcb, g: &Gap) -> Violation {
    let message = format!(
        "Clearance {:.3}mm < {:.3}mm between {} and {}",
        g.actual.mm64(),
        g.required.mm64(),
        describe(pcb, g.a, g.layer),
        describe(pcb, g.b, g.layer)
    );
    Violation {
        rule: "Clearance".into(),
        severity: Severity::Error,
        message,
        items: vec![g.a, g.b],
        at: g.at,
        layer: Some(g.layer),
    }
}

/// Short name of an object for messages, e.g. "Track on Top Layer (GND)", "Pad U1-3 (VCC)",
/// "Via (OUT)", "Via" when it has no net.
pub(super) fn describe(pcb: &Pcb, item: BoardItem, layer: Layer) -> String {
    let what = match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => {
                let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or("?".to_string(), |p| p.number.clone());
                format!("Pad {}-{}", f.designator, number)
            }
            None => "Pad".to_string(),
        },
        BoardItem::TrackSeg { .. } => format!("Track on {}", layer.name()),
        BoardItem::Via(_) => "Via".to_string(),
        BoardItem::Arc(_) => format!("Arc on {}", layer.name()),
        BoardItem::Fill(_) => format!("Fill on {}", layer.name()),
        BoardItem::Region(_) => format!("Region on {}", layer.name()),
        BoardItem::Pour(_) => format!("Pour on {}", layer.name()),
        BoardItem::Text(_) | BoardItem::Line(_) | BoardItem::KeepOut(_) | BoardItem::Outline => "Object".to_string(),
    };
    match pcb.net(ctx::net_of(pcb, item)) {
        Some(n) => format!("{what} ({})", n.name),
        None => what,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::rules::{Rule, Scope};
    use crate::model::{Footprint, FootprintDef, NetId, PadDef, PadLayers, PadShape, Track, Via};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    /// A horizontal track from x=0 to x=10 mm at height `y`.
    fn track(p: &mut Pcb, net: NetId, layer: Layer, y: f64, width: f64) {
        p.tracks.push(Track {
            locked: false,
            layer,
            width: mm(width),
            points: vec![pt(0.0, y), pt(10.0, y)],
            net,
        });
    }

    /// Two tracks on Top, 0.1 mm apart (centre lines 0.35 mm apart, 0.25 mm wide), GND and VCC.
    fn two_tracks(gap_centres: f64) -> Pcb {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        track(&mut p, gnd, Layer::Top, 0.0, 0.25);
        track(&mut p, vcc, Layer::Top, gap_centres, 0.25);
        p
    }

    fn fp_def(pads: Vec<PadDef>) -> FootprintDef {
        let zero: Pt = [Nm(0), Nm(0)];
        FootprintDef {
            layers: Default::default(),
            name: "R_0603".into(),
            description: String::new(),
            prefix: "R".into(),
            pads,
            graphics: vec![],
            courtyard: [zero, zero],
            npth: vec![],
            bodies: vec![],
            show_designator: true,
            ..Default::default()
        }
    }

    fn smd(number: &str, x: f64, layers: PadLayers) -> PadDef {
        PadDef {
            number: number.into(),
            pos: pt(x, 0.0),
            size: [mm(0.6), mm(0.6)],
            shape: PadShape::Rect,
            hole: Nm(0),
            layers,
            rot_deg: 0.0,
            paste: true,
            mask_expansion: mm(0.05),
            ..Default::default()
        }
    }

    /// A footprint "R1" at the origin with the given pad nets.
    fn add_fp(p: &mut Pcb, def: FootprintDef, pad_nets: Vec<(String, NetId)>) {
        let zero: Pt = [Nm(0), Nm(0)];
        p.fp_defs.insert(def.name.clone(), def.clone());
        p.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: def.name,
            designator: "R1".into(),
            comment: String::new(),
            pos: zero,
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets,
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    #[test]
    fn two_tracks_too_close_give_one_violation_with_the_numbers() {
        let p = two_tracks(0.35);
        let g = gaps(&p, &ctx::build(&p));
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].layer, Layer::Top);
        assert!((g[0].actual.0 - 100_000).abs() < 2_000, "gap {:?}", g[0].actual);
        assert_eq!(g[0].required, mm(0.2));

        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].rule, "Clearance");
        assert_eq!(v[0].severity, Severity::Error);
        assert_eq!(v[0].items.len(), 2);
        assert_eq!(v[0].layer, Some(Layer::Top));
        assert!(v[0].message.contains("0.100mm < 0.200mm"), "{}", v[0].message);
        assert!(v[0].message.contains("Track on Top Layer (GND)"), "{}", v[0].message);
        assert!(v[0].message.contains("Track on Top Layer (VCC)"), "{}", v[0].message);
        // The marker sits midway between the two facing edges (0.125 and 0.225 mm): y = 0.175 mm.
        assert!((v[0].at[1].mm64() - 0.175).abs() < 0.01, "{:?}", v[0].at);
    }

    #[test]
    fn tracks_three_tenths_apart_are_fine() {
        let p = two_tracks(0.55);
        assert!(check(&p, &DrcOptions::default()).is_empty());
    }

    #[test]
    fn same_net_close_is_fine() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        track(&mut p, gnd, Layer::Top, 0.0, 0.25);
        track(&mut p, gnd, Layer::Top, 0.35, 0.25);
        assert!(check(&p, &DrcOptions::default()).is_empty());
    }

    #[test]
    fn net_specific_rule_triggers_where_the_default_would_not() {
        // Gap 0.3 mm: fine for the 0.2 mm default, not for a 0.5 mm rule on net HV.
        let mut p = Pcb::default();
        let hv = p.add_net("HV", "Default");
        let gnd = p.add_net("GND", "Default");
        track(&mut p, hv, Layer::Top, 0.0, 0.25);
        track(&mut p, gnd, Layer::Top, 0.55, 0.25);
        assert!(check(&p, &DrcOptions::default()).is_empty());

        p.rules
            .add(Rule {
                name: "HV clearance".into(),
                enabled: true,
                priority: 1,
                scope: Scope::Net("HV".into()),
                scope2: Scope::All,
                kind: RuleKind::Clearance { min: mm(0.5) },
            })
            .unwrap();
        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.300mm < 0.500mm"), "{}", v[0].message);
    }

    #[test]
    fn via_close_to_a_pad_of_another_net() {
        // Pad 1 (GND) at the origin, 0.6 mm square on Top; via (VCC) 0.5 mm wide centred 0.6 mm
        // away: gap = 0.6 - 0.3 - 0.25 = 0.05 mm.
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        let def = fp_def(vec![smd("1", 0.0, PadLayers::Top)]);
        add_fp(&mut p, def, vec![("1".into(), gnd)]);
        p.vias.push(Via {
            pos: pt(0.6, 0.0),
            dia: mm(0.5),
            hole: mm(0.3),
            net: vcc,
            ..Default::default()
        });

        let g = gaps(&p, &ctx::build(&p));
        assert_eq!(g.len(), 1, "{g:?}");
        assert!((g[0].actual.0 - 50_000).abs() < 2_000, "gap {:?}", g[0].actual);
        let v = check(&p, &DrcOptions::default());
        assert!(v[0].message.contains("Pad R1-1 (GND)"), "{}", v[0].message);
        assert!(v[0].message.contains("Via (VCC)"), "{}", v[0].message);
    }

    #[test]
    fn pads_on_different_layers_do_not_interact() {
        // SMD pad on Top (GND); a VCC track 0.1 mm from its edge, on Bottom: no violation.
        // The same track on Top does violate.
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        let def = fp_def(vec![smd("1", 0.0, PadLayers::Top)]);
        add_fp(&mut p, def, vec![("1".into(), gnd)]);
        track(&mut p, vcc, Layer::Bottom, 0.45, 0.1);
        assert!(check(&p, &DrcOptions::default()).is_empty());

        p.tracks[0].layer = Layer::Top;
        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.100mm < 0.200mm"), "{}", v[0].message);
    }

    #[test]
    fn pads_of_one_footprint_with_different_nets() {
        // Pads 1 (GND) and 2 (VCC) at x = 0 and 0.7 mm, 0.6 mm wide: gap 0.1 mm.
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        let def = fp_def(vec![smd("1", 0.0, PadLayers::Top), smd("2", 0.7, PadLayers::Top)]);
        add_fp(&mut p, def, vec![("1".into(), gnd), ("2".into(), vcc)]);
        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            v[0].message.contains("Pad R1-1 (GND)") && v[0].message.contains("Pad R1-2 (VCC)"),
            "{}",
            v[0].message
        );
    }

    #[test]
    fn objects_without_a_net_form_one_net_and_differ_from_netted_ones() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        track(&mut p, NetId::NONE, Layer::Top, 0.0, 0.25);
        track(&mut p, NetId::NONE, Layer::Top, 0.35, 0.25);
        assert!(check(&p, &DrcOptions::default()).is_empty(), "two no-net tracks are one net");

        track(&mut p, gnd, Layer::Top, -0.35, 0.25);
        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("Track on Top Layer (GND)"), "{}", v[0].message);
    }

    #[test]
    fn overlapping_different_nets_are_shorts_not_clearance() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        track(&mut p, gnd, Layer::Top, 0.0, 0.25);
        track(&mut p, vcc, Layer::Top, 0.1, 0.25);
        assert!(check(&p, &DrcOptions::default()).is_empty());
    }

    /// Result on the demo board: none. (Before the demo's nets were made consistent, the OUT track
    /// on Bottom ended on SW2 pad 2, which had no net, and gave one violation.)
    #[test]
    fn demo_board_clearance() {
        let demo = crate::model::demo_pcb_with_nets();
        let v = check(&demo, &DrcOptions::default());
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn tracks_at_exactly_the_clearance_are_clean() {
        // Width 0.25 mm: centre lines 0.45 mm apart leave exactly the 0.2 mm clearance.
        let p = two_tracks(0.45);
        assert!(check(&p, &DrcOptions::default()).is_empty());
        let ctx = ctx::build(&p);
        let e = &ctx.layers[0].entries;
        let (g, _, _) = ctx::distance(&e[0], &e[1]);
        assert_eq!(g, mm(0.2), "exact gap");
    }

    #[test]
    fn one_micrometre_inside_the_clearance_is_a_violation() {
        let p = two_tracks(0.449);
        let v = check(&p, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.199mm < 0.200mm"), "{}", v[0].message);
    }

    #[test]
    fn arc_track_at_exactly_the_clearance_is_clean() {
        // Arc of radius 5 mm from 0 to 90 degrees (its top end is (0, 5)), width 0.2 mm; a track of
        // 0.2 mm at y = 5.4 mm is 0.2 mm from the arc's end cap.
        let mut p = Pcb::default();
        let a = p.add_net("A", "Default");
        let b = p.add_net("B", "Default");
        p.arcs.push(crate::model::BoardArc {
            locked: false,
            layer: Layer::Top,
            net: a,
            center: pt(0.0, 0.0),
            radius: mm(5.0),
            start_deg: 0.0,
            end_deg: 90.0,
            width: mm(0.2),
        });
        track(&mut p, b, Layer::Top, 5.4, 0.2);
        let v = check(&p, &DrcOptions::default());
        assert!(v.is_empty(), "{v:?}");
        // 1 um closer: one violation with the measured gap.
        let mut q = p.clone();
        q.tracks[0].points = vec![pt(0.0, 5.399), pt(10.0, 5.399)];
        let v = check(&q, &DrcOptions::default());
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.199mm < 0.200mm"), "{}", v[0].message);
    }

    #[test]
    fn differential_pair_at_its_nominal_gap_is_clean() {
        // P and N, 0.2 mm wide, centre lines 0.4 mm apart (gap 0.2 mm), with a round bend.
        let mut p = Pcb::default();
        let pn = p.add_net("P", "Default");
        let nn = p.add_net("N", "Default");
        let w = mm(0.2);
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: w,
            points: vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0)],
            net: pn,
        });
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: w,
            points: vec![pt(0.0, 0.4), pt(9.6, 0.4), pt(9.6, 10.0)],
            net: nn,
        });
        let v = check(&p, &DrcOptions::default());
        assert!(v.is_empty(), "{v:?}");
    }
}
