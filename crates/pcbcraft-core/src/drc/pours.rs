//! Copper pours in the design rule check.
//!
//! Poured copper is checked like the other copper, without a separate pass here: the pours are
//! entries of the clearance context (`clearance`: clearance to other-net objects, pour against pour
//! on one layer) and of the connectivity scan (`misc::short_circuits`: a pour touching another net).
//! This module adds the one check of its own: dead copper, islands of a pour that touch nothing else
//! of their net. It is reported as an UnRoutedNet warning, the rule that covers connections of a net.

use super::{DrcOptions, Severity, Violation};
use crate::board::conn_pours;
use crate::board::connectivity::{self, Connectivity};
use crate::model::rules::ObjectProps;
use crate::model::{BoardItem, NetId, Pcb};

/// Rule kind the dead-copper warnings are reported under.
const RULE: &str = "UnRoutedNet";

/// Dead-copper warnings of the board (none when the rule set disables UnRoutedNet for the net).
pub fn check(pcb: &Pcb, opts: &DrcOptions) -> Vec<Violation> {
    if !opts.only.is_empty() && !opts.only.iter().any(|k| k == RULE) {
        return vec![];
    }
    if !kind_active(pcb) {
        return vec![];
    }
    dead_violations(pcb, &connectivity::analyze(pcb))
}

/// The kind runs when the set has no rule of it or at least one of its rules is enabled (as `misc`).
fn kind_active(pcb: &Pcb) -> bool {
    let mut any = false;
    for r in pcb.rules.rules.iter().filter(|r| r.kind.kind_name() == RULE) {
        if r.enabled {
            return true;
        }
        any = true;
    }
    !any
}

/// Whether the UnRoutedNet rules apply to `net` (as `misc::applies`).
fn applies(pcb: &Pcb, net: NetId) -> bool {
    let any = pcb.rules.rules.iter().any(|r| r.kind.kind_name() == RULE);
    if !any {
        return true;
    }
    let props = match pcb.net(net) {
        Some(n) => ObjectProps {
            net: Some(n.name.clone()),
            net_classes: n.all_classes().map(str::to_string).collect(),
            ..Default::default()
        },
        None => ObjectProps::default(),
    };
    pcb.rules.rule_for(RULE, &props).is_some()
}

fn dead_violations(pcb: &Pcb, conn: &Connectivity) -> Vec<Violation> {
    conn_pours::dead_copper(pcb, conn)
        .into_iter()
        .filter(|d| applies(pcb, d.net))
        .map(|d| {
            let mut pours: Vec<usize> = d.islands.iter().map(|&(p, _)| p).collect();
            pours.sort_unstable();
            pours.dedup();
            let names: Vec<String> = pours.iter().filter_map(|&p| pcb.pours.get(p)).map(|p| p.name.clone()).collect();
            let net = pcb.net(d.net).map_or("(no net)".to_string(), |n| n.name.clone());
            Violation {
                rule: RULE.into(),
                severity: Severity::Warning,
                message: format!(
                    "Dead copper on {} ({}): {} island(s), {:.3} mm2, touching no other copper of the net (pour {})",
                    d.layer.name(),
                    net,
                    d.islands.len(),
                    d.area_mm2,
                    names.join(", ")
                ),
                items: pours.iter().map(|&p| BoardItem::Pour(p)).collect(),
                at: d.at,
                layer: Some(d.layer),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::run;
    use super::*;
    use crate::model::{Layer, Pour, PourPoly, Track};
    use crate::units::{Nm, Pt};

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Pt> {
        vec![[mm(x0), mm(y0)], [mm(x1), mm(y0)], [mm(x1), mm(y1)], [mm(x0), mm(y1)]]
    }

    /// A pour of `net` on Top, filled with the rectangle `(x0, y0, x1, y1)`.
    fn pour(p: &mut Pcb, net: NetId, (x0, y0, x1, y1): (f64, f64, f64, f64)) {
        p.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "P".into(),
            layer: Layer::Top,
            net,
            outline: rect(-10.0, -10.0, 10.0, 10.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![PourPoly {
                outer: rect(x0, y0, x1, y1),
                holes: vec![],
            }],
        });
    }

    fn track(p: &mut Pcb, net: NetId, y: f64) {
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: vec![[mm(-5.0), mm(y)], [mm(5.0), mm(y)]],
            net,
        });
    }

    fn only(rule: &str) -> DrcOptions {
        DrcOptions {
            only: vec![rule.into()],
            max: 0,
        }
    }

    #[test]
    fn pour_over_a_track_of_another_net_is_a_short() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        pour(&mut p, gnd, (-6.0, -2.0, 6.0, 2.0));
        track(&mut p, vcc, 0.0);
        let v = run(&p, &only("ShortCircuit"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            v[0].message.starts_with("Short circuit between") && v[0].message.contains("GND") && v[0].message.contains("VCC"),
            "{}",
            v[0].message
        );
        assert!(run(&p, &only("Clearance")).is_empty(), "overlap is a short, not a clearance gap");
    }

    #[test]
    fn pour_too_close_to_a_track_of_another_net_is_a_clearance_violation() {
        // The pour's edge is at y = 1.0; the VCC track (0.25 wide, centre y = 1.25) is 0.125 mm away.
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        pour(&mut p, gnd, (-6.0, -2.0, 6.0, 1.0));
        track(&mut p, vcc, 1.25);
        let v = run(&p, &only("Clearance"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(
            v[0].message.contains("Pour on Top Layer (GND)") && v[0].message.contains("Track on Top Layer (VCC)"),
            "{}",
            v[0].message
        );
        assert!(v[0].message.contains("0.125mm < 0.200mm"), "{}", v[0].message);
        assert!(run(&p, &only("ShortCircuit")).is_empty());
    }

    #[test]
    fn pour_clear_of_a_track_of_another_net_is_fine() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        pour(&mut p, gnd, (-6.0, -2.0, 6.0, 1.0));
        track(&mut p, vcc, 1.35);
        assert!(run(&p, &only("Clearance")).is_empty());
        assert!(run(&p, &only("ShortCircuit")).is_empty());
    }

    #[test]
    fn two_pours_of_different_nets_overlapping_short_and_close_ones_clash() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        let vcc = p.add_net("VCC", "Default");
        pour(&mut p, gnd, (-6.0, -2.0, 0.0, 2.0));
        pour(&mut p, vcc, (-1.0, -2.0, 6.0, 2.0));
        assert_eq!(run(&p, &only("ShortCircuit")).len(), 1);

        let mut q = Pcb::default();
        let gnd = q.add_net("GND", "Default");
        let vcc = q.add_net("VCC", "Default");
        pour(&mut q, gnd, (-6.0, -2.0, 0.0, 2.0));
        pour(&mut q, vcc, (0.1, -2.0, 6.0, 2.0));
        assert!(run(&q, &only("ShortCircuit")).is_empty());
        let v = run(&q, &only("Clearance"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert!(v[0].message.contains("0.100mm < 0.200mm"), "{}", v[0].message);
    }

    #[test]
    fn an_island_touching_nothing_is_dead_copper_warning() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        pour(&mut p, gnd, (20.0, 5.0, 22.0, 7.0));
        let v = run(&p, &only("UnRoutedNet"));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].severity, Severity::Warning);
        assert!(
            v[0].message.starts_with("Dead copper on Top Layer (GND): 1 island(s), 4.000 mm2"),
            "{}",
            v[0].message
        );
        assert_eq!(v[0].items, vec![BoardItem::Pour(0)]);
        // Not reported when the check is not asked for.
        assert!(run(&p, &only("Clearance")).is_empty());
    }

    #[test]
    fn a_track_on_the_island_makes_it_live() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        pour(&mut p, gnd, (20.0, 5.0, 22.0, 7.0));
        p.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.25),
            points: vec![[mm(21.0), mm(6.0)], [mm(30.0), mm(6.0)]],
            net: gnd,
        });
        assert!(run(&p, &only("UnRoutedNet")).is_empty());
    }

    #[test]
    fn dead_copper_is_not_reported_when_the_rule_is_disabled() {
        let mut p = Pcb::default();
        let gnd = p.add_net("GND", "Default");
        pour(&mut p, gnd, (20.0, 5.0, 22.0, 7.0));
        p.rules.set_enabled("UnRoutedNet", false).unwrap();
        assert!(check(&p, &DrcOptions::default()).is_empty());
    }
}
