//! Net-tie checks, run by `drc::run` after the other copper checks.
//!
//! - The copper bridge of a net-tie footprint (footprint graphics on a copper layer) is not checked
//!   against its own tied pads: they are the bridge's ends. Its own pads' nets, and copper of those
//!   nets, are not violations either.
//! - Copper of any OTHER net touching the bridge is a ShortCircuit (gap 0), or a Clearance violation
//!   (gap below the rule's clearance).
//! - A net-tie group whose pads do not carry two different nets is a NetTie warning.
//!
//! Pad-to-pad pairs inside one group are exempt from the connectivity and clearance checks in
//! `board::conn_ties::exempt_pair`; this module only adds what the bridge does.

use super::ctx;
use super::{DrcOptions, Severity, Violation};
use crate::board::conn_ties::{self, TieGroup};
use crate::board::geom2d;
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, NetId, Pcb};
use crate::units::Nm;

/// Rule name of the net-tie warning (no rule kind of its own).
const NET_TIE: &str = "NetTie";

pub fn check(pcb: &Pcb, _opts: &DrcOptions) -> Vec<Violation> {
    let mut out = vec![];
    let tied: Vec<usize> = (0..pcb.footprints.len())
        .filter(|&i| pcb.def_of(&pcb.footprints[i]).is_some_and(|d| !d.net_ties.is_empty()))
        .collect();
    if tied.is_empty() {
        return out;
    }
    let ctx = ctx::build(pcb);
    for fi in tied {
        let Some(f) = pcb.footprints.get(fi) else {
            continue;
        };
        let Some(def) = pcb.def_of(f) else { continue };
        let groups = conn_ties::groups_of(pcb, fi);
        for (group, numbers) in groups.iter().zip(&def.net_ties) {
            if !group.joins_two_nets() {
                out.push(warn_not_joining(pcb, fi, group, numbers));
            }
        }
        // Pads of every group are the bridge's own ends; their nets are its own.
        let numbers = conn_ties::tied_numbers(def);
        let own: Vec<NetId> = groups.iter().flat_map(|g| g.nets.iter().copied()).collect();
        let tied_items: Vec<BoardItem> = def
            .pads
            .iter()
            .enumerate()
            .filter(|(_, p)| numbers.contains(&p.number))
            .map(|(pi, _)| BoardItem::Pad { fp: fi, pad: pi })
            .collect();
        for (layer, shape) in conn_ties::bridges(pcb, fi) {
            if shape.is_empty() {
                continue;
            }
            let Some(lc) = ctx.layers.iter().find(|l| l.layer == layer) else {
                continue;
            };
            let bridge = ObjectProps {
                layer: Some(layer),
                footprint: Some(def.name.clone()),
                ..Default::default()
            };
            let tie = format!("net-tie {} ({}) bridge", f.designator, def.name);
            for e in &lc.entries {
                if tied_items.contains(&e.item) || own.contains(&e.net) {
                    continue;
                }
                let (actual, pa, pb) = geom2d::distance(&shape, &e.shape);
                if actual == Nm(i64::MAX) {
                    continue;
                }
                let at = [Nm((pa[0].0 + pb[0].0) / 2), Nm((pa[1].0 + pb[1].0) / 2)];
                let other = describe(pcb, e.item, e.net);
                if actual.0 <= 0 {
                    if pcb.rules.short_circuit_allowed(&bridge, &e.props) {
                        continue;
                    }
                    out.push(Violation {
                        rule: "ShortCircuit".into(),
                        severity: Severity::Error,
                        message: format!("Short circuit between {tie} and {other}"),
                        items: vec![e.item],
                        at,
                        layer: Some(layer),
                    });
                    continue;
                }
                let required = pcb.rules.clearance(&bridge, &e.props);
                if actual >= required {
                    continue;
                }
                out.push(Violation {
                    rule: "Clearance".into(),
                    severity: Severity::Error,
                    message: format!("Clearance {:.3}mm < {:.3}mm between {tie} and {other}", actual.mm64(), required.mm64()),
                    items: vec![e.item],
                    at,
                    layer: Some(layer),
                });
            }
        }
    }
    out
}

/// NetTie warning for a group whose pads carry fewer than two different nets.
fn warn_not_joining(pcb: &Pcb, fi: usize, group: &TieGroup, numbers: &[String]) -> Violation {
    let f = &pcb.footprints[fi];
    let def = pcb.def_of(f);
    let nets = if group.nets.is_empty() {
        "none of its pads has a net".to_string()
    } else {
        let names: Vec<String> = group.nets.iter().map(|&n| pcb.net(n).map_or("?".to_string(), |n| n.name.clone())).collect();
        format!("they carry only {}", names.join(", "))
    };
    let items = numbers
        .iter()
        .filter_map(|n| def.and_then(|d| d.pads.iter().position(|p| &p.number == n)))
        .map(|pad| BoardItem::Pad { fp: fi, pad })
        .collect();
    Violation {
        rule: NET_TIE.into(),
        severity: Severity::Warning,
        message: format!(
            "Net-tie {} does not join two different nets: pads {} ({nets})",
            f.designator,
            numbers.join(", ")
        ),
        items,
        at: f.pos,
        layer: None,
    }
}

/// Short name of an object for messages, with its net, e.g. "track (GND)", "pad U1-3 (VCC)".
fn describe(pcb: &Pcb, item: BoardItem, net: NetId) -> String {
    let what = match item {
        BoardItem::Pad { fp, pad } => match pcb.footprints.get(fp) {
            Some(f) => {
                let number = pcb.def_of(f).and_then(|d| d.pads.get(pad)).map_or("?".to_string(), |p| p.number.clone());
                format!("pad {}-{}", f.designator, number)
            }
            None => "pad".to_string(),
        },
        BoardItem::TrackSeg { .. } => "track".into(),
        BoardItem::Via(_) => "via".into(),
        BoardItem::Arc(_) => "arc".into(),
        BoardItem::Fill(_) => "fill".into(),
        BoardItem::Region(_) => "region".into(),
        BoardItem::Pour(_) => "pour".into(),
        _ => "copper".into(),
    };
    match pcb.net(net) {
        Some(n) => format!("{what} ({})", n.name),
        None => what,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::conn_ties::two_pad_net_tie;
    use crate::model::{Footprint, Layer, Track};
    use crate::units::Pt;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    /// A board with the net-tie "NT2" (pads 1 and 2 at -/+1.5 mm, 1 mm square, bridge 0.25 mm on Top,
    /// from x = -1 to x = 1) at the origin. Nets: 0 = AGND, 1 = DGND; `None` = pad without a net.
    /// Returns the board and the two nets.
    fn board(pad1: Option<usize>, pad2: Option<usize>) -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        let nets = [pcb.add_net("AGND", "Default"), pcb.add_net("DGND", "Default")];
        let def = two_pad_net_tie("NT2", mm(3.0), [mm(1.0), mm(1.0)], mm(0.25));
        pcb.fp_defs.insert("NT2".into(), def);
        let net_of = |k: Option<usize>| k.map_or(NetId::NONE, |i| nets[i]);
        let pad_nets = vec![("1".to_string(), net_of(pad1)), ("2".to_string(), net_of(pad2))];
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "NT2".into(),
            designator: "T1".into(),
            comment: String::new(),
            pos: [Nm::ZERO; 2],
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
        (pcb, nets[0], nets[1])
    }

    fn track(pcb: &mut Pcb, net: NetId, y: f64, x0: f64, x1: f64) {
        let pt = |x: f64| -> Pt { [mm(x), mm(y)] };
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: vec![pt(x0), pt(x1)],
            net,
        });
    }

    fn rules_of(v: &[Violation]) -> Vec<String> {
        v.iter().map(|x| x.rule.clone()).collect()
    }

    #[test]
    fn bridge_between_its_own_pads_is_silent() {
        // Two different nets joined by the bridge: the bridge touches its pads, which is no violation.
        let (pcb, _, _) = board(Some(0), Some(1));
        let v = check(&pcb, &DrcOptions::default());
        assert!(v.is_empty(), "{v:?}");
    }

    #[test]
    fn other_net_copper_across_the_bridge_is_a_short() {
        let (mut pcb, _, _) = board(Some(0), Some(1));
        let c = pcb.add_net("VCC", "Default");
        // A VCC track across the bridge (y = 0 at the bridge centre line).
        track(&mut pcb, c, 0.0, -3.0, 3.0);
        let v = check(&pcb, &DrcOptions::default());
        assert_eq!(rules_of(&v), vec!["ShortCircuit".to_string()], "{v:?}");
        assert!(v[0].message.contains("net-tie T1") && v[0].message.contains("VCC"), "{}", v[0].message);
    }

    #[test]
    fn other_net_copper_near_the_bridge_is_a_clearance_violation() {
        let (mut pcb, _, _) = board(Some(0), Some(1));
        let c = pcb.add_net("VCC", "Default");
        // Centre lines 0.35 mm apart, 0.25 mm wide: gap 0.1 mm, below the 0.2 mm default.
        track(&mut pcb, c, 0.35, -3.0, 3.0);
        let v = check(&pcb, &DrcOptions::default());
        assert_eq!(rules_of(&v), vec!["Clearance".to_string()], "{v:?}");
    }

    #[test]
    fn own_net_copper_on_the_bridge_is_not_a_violation() {
        let (mut pcb, a, _) = board(Some(0), Some(1));
        // A track of AGND (the group's own net) lying on the bridge.
        track(&mut pcb, a, 0.0, -0.5, 0.5);
        assert!(check(&pcb, &DrcOptions::default()).is_empty());
    }

    #[test]
    fn group_on_one_net_or_no_net_warns() {
        let (pcb, _, _) = board(Some(0), Some(0));
        let v = check(&pcb, &DrcOptions::default());
        assert_eq!(rules_of(&v), vec!["NetTie".to_string()], "{v:?}");
        assert_eq!(v[0].severity, Severity::Warning);
        assert!(v[0].message.contains("does not join two different nets"));
        let (pcb, _, _) = board(None, None);
        assert_eq!(rules_of(&check(&pcb, &DrcOptions::default())), vec!["NetTie".to_string()]);
    }

    #[test]
    fn board_without_net_ties_has_no_nettie_violations() {
        let mut pcb = Pcb::default();
        let n = pcb.add_net("GND", "Default");
        track(&mut pcb, n, 0.0, 0.0, 5.0);
        assert!(check(&pcb, &DrcOptions::default()).is_empty());
    }
}
