//! Copper pours in connectivity.
//!
//! Every filled island of a pour (`Pour::filled`, one `PourPoly`) is a copper item of its own, so
//! islands that do not touch stay apart: a pad is joined to a pour only where its copper touches one
//! of the islands. A cluster that holds only pour islands of one net touches nothing else of that
//! net; it is "dead copper". Dead copper takes no part in the ratsnest or the unrouted count, and
//! the DRC reports it (`drc::pours`).
//!
//! `connectivity` calls `islands` while it collects the copper, `is_dead` while it builds the
//! ratsnest and the unrouted count, and `dead_copper` for the reports.

use crate::board::connectivity::{Cluster, Connectivity};
use crate::board::geom2d::{self, Polygon};
use crate::model::{BoardItem, Layer, NetId, Pcb};
use crate::units::{Nm, Pt};
use std::collections::HashMap;

/// One filled island of a pour: its outline and cutouts in board coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    /// Index into `Pcb::pours`.
    pub pour: usize,
    /// Index into the pour's `filled` list.
    pub index: usize,
    pub layer: Layer,
    /// Net of the pour (`NetId::NONE` for a pour without a net).
    pub net: NetId,
    pub outer: Vec<Pt>,
    pub holes: Vec<Vec<Pt>>,
}

/// Every filled island of every pour, in pour order. A pour that is not filled yet has none.
pub fn islands(pcb: &Pcb) -> Vec<Island> {
    let mut out = vec![];
    for (pi, p) in pcb.pours.iter().enumerate() {
        for (k, q) in p.filled.iter().enumerate() {
            if q.outer.len() < 3 {
                continue;
            }
            out.push(Island {
                pour: pi,
                index: k,
                layer: p.layer,
                net: p.net,
                outer: q.outer.clone(),
                holes: q.holes.clone(),
            });
        }
    }
    out
}

/// The islands keyed by (pour index, island index).
pub fn by_key(pcb: &Pcb) -> HashMap<(usize, usize), Island> {
    islands(pcb).into_iter().map(|i| ((i.pour, i.index), i)).collect()
}

/// The points other copper can connect to an island at, for the ratsnest: its outline corners, in
/// board millimetres.
pub fn anchors_mm(island: &Island) -> Vec<[f64; 2]> {
    island.outer.iter().map(|q| [q[0].mm64(), q[1].mm64()]).collect()
}

/// True for a cluster that holds only pour islands and at most one net: nothing of that net, and no
/// other copper, touches it. A cluster that also holds a pad, track, via, arc, fill or region is not dead.
pub fn is_dead(c: &Cluster) -> bool {
    !c.items.is_empty() && c.items.iter().all(|i| matches!(i, BoardItem::Pour(_))) && c.nets.len() <= 1
}

/// One dead cluster: islands of a netted pour that touch no other copper of their net.
#[derive(Clone, Debug, PartialEq)]
pub struct DeadCopper {
    pub net: NetId,
    pub layer: Layer,
    /// Centre of the outline of the first island, in board nanometres.
    pub at: Pt,
    /// Area of the islands in mm² (holes taken out).
    pub area_mm2: f64,
    /// (pour index, island index) of every island of the cluster.
    pub islands: Vec<(usize, usize)>,
}

/// The dead copper of the board, from `conn` (`connectivity::analyze`). Islands of a pour without a
/// net are not reported.
pub fn dead_copper(pcb: &Pcb, conn: &Connectivity) -> Vec<DeadCopper> {
    let keyed = by_key(pcb);
    let mut out = vec![];
    for c in conn.clusters.iter().filter(|c| is_dead(c) && !c.nets.is_empty()) {
        let parts: Vec<&Island> = c.islands.iter().filter_map(|k| keyed.get(k)).collect();
        let Some(first) = parts.first() else { continue };
        let (lo, hi) = bounds(&first.outer);
        let at = [Nm((lo[0].0 + hi[0].0) / 2), Nm((lo[1].0 + hi[1].0) / 2)];
        let shape: geom2d::Shape = parts
            .iter()
            .map(|i| Polygon {
                outer: i.outer.clone(),
                holes: i.holes.clone(),
            })
            .collect();
        out.push(DeadCopper {
            net: c.nets[0],
            layer: first.layer,
            at,
            area_mm2: geom2d::area_mm2(&shape),
            islands: c.islands.clone(),
        });
    }
    out
}

/// Min and max corners of a ring.
fn bounds(ring: &[Pt]) -> (Pt, Pt) {
    let mut lo = ring[0];
    let mut hi = ring[0];
    for q in ring {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::connectivity::{analyze, ratsnest, unrouted};
    use crate::model::{Footprint, FootprintDef, PadDef, PadLayers, PadShape, Pour, PourPoly};

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Pt> {
        vec![
            [Nm::from_mm(x0), Nm::from_mm(y0)],
            [Nm::from_mm(x1), Nm::from_mm(y0)],
            [Nm::from_mm(x1), Nm::from_mm(y1)],
            [Nm::from_mm(x0), Nm::from_mm(y1)],
        ]
    }

    /// Footprint "P2" at the origin: 1 mm Top pads "1" at x = -5 and "2" at x = 5, both on `net`.
    fn two_pads(net: u32) -> Pcb {
        let pad = |n: &str, x: f64| PadDef {
            number: n.into(),
            pos: [Nm::from_mm(x), Nm::ZERO],
            size: [Nm::from_mm(1.0), Nm::from_mm(1.0)],
            shape: PadShape::Rect,
            layers: PadLayers::Top,
            paste: true,
            ..Default::default()
        };
        let def = FootprintDef {
            layers: Default::default(),
            name: "P2".into(),
            prefix: "U".into(),
            pads: vec![pad("1", -5.0), pad("2", 5.0)],
            courtyard: [[Nm::from_mm(-6.0), Nm::from_mm(-2.0)], [Nm::from_mm(6.0), Nm::from_mm(2.0)]],
            ..Default::default()
        };
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("P2".into(), def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "P2".into(),
            designator: "U1".into(),
            comment: String::new(),
            pos: [Nm::ZERO, Nm::ZERO],
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), NetId(net)), ("2".into(), NetId(net))],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    /// A pour of `net` on Top whose filled islands are the given rectangles.
    fn pour_with(pcb: &mut Pcb, net: u32, islands: &[(f64, f64, f64, f64)]) {
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId(net),
            outline: rect(-30.0, -10.0, 30.0, 10.0),
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: islands
                .iter()
                .map(|&(a, b, c, d)| PourPoly {
                    outer: rect(a, b, c, d),
                    holes: vec![],
                })
                .collect(),
        });
    }

    #[test]
    fn pads_joined_only_by_a_pour_have_no_ratsnest() {
        let mut pcb = two_pads(1);
        assert_eq!(ratsnest(&pcb, &analyze(&pcb)).len(), 1, "two pads, no copper: one line");
        // One island spanning both pads.
        pour_with(&mut pcb, 1, &[(-6.0, -2.0, 6.0, 2.0)]);
        let conn = analyze(&pcb);
        assert!(ratsnest(&pcb, &conn).is_empty());
        assert!(unrouted(&pcb, &conn).is_empty());
        assert!(dead_copper(&pcb, &conn).is_empty());
    }

    #[test]
    fn two_islands_of_one_pour_that_do_not_touch_do_not_join_the_pads() {
        // Each island holds one pad; the islands are 4 mm apart. Before the islands were items of
        // their own, the pour joined both pads and the ratsnest was empty.
        let mut pcb = two_pads(1);
        pour_with(&mut pcb, 1, &[(-6.0, -2.0, -2.0, 2.0), (2.0, -2.0, 6.0, 2.0)]);
        let conn = analyze(&pcb);
        let rats = ratsnest(&pcb, &conn);
        assert_eq!(rats.len(), 1, "{rats:?}");
        assert_eq!(unrouted(&pcb, &conn), vec![(NetId(1), 1)]);
        assert!(dead_copper(&pcb, &conn).is_empty(), "both islands touch a pad");
    }

    #[test]
    fn an_island_touching_nothing_is_dead_copper_and_not_a_connection() {
        let mut pcb = two_pads(1);
        // The pads have their own islands (not joined), plus a third island far from both.
        pour_with(&mut pcb, 1, &[(-6.0, -2.0, -2.0, 2.0), (2.0, -2.0, 6.0, 2.0), (20.0, 5.0, 22.0, 7.0)]);
        let conn = analyze(&pcb);
        let dead = dead_copper(&pcb, &conn);
        assert_eq!(dead.len(), 1, "{dead:?}");
        assert_eq!(dead[0].net, NetId(1));
        assert_eq!(dead[0].layer, Layer::Top);
        assert_eq!(dead[0].islands, vec![(0, 2)]);
        assert!((dead[0].area_mm2 - 4.0).abs() < 1e-6, "area {}", dead[0].area_mm2);
        // The dead island is no node: still one line between the pads, and one missing connection.
        let rats = ratsnest(&pcb, &conn);
        assert_eq!(rats.len(), 1, "{rats:?}");
        assert!(rats[0].a[0].mm64() < 0.0 && rats[0].b[0].mm64() > 0.0, "line from pad to pad: {rats:?}");
        assert_eq!(unrouted(&pcb, &conn), vec![(NetId(1), 1)]);
    }

    #[test]
    fn a_dead_island_of_a_pour_without_a_net_is_not_reported() {
        let mut pcb = two_pads(1);
        pour_with(&mut pcb, 0, &[(20.0, 5.0, 22.0, 7.0)]);
        assert!(dead_copper(&pcb, &analyze(&pcb)).is_empty());
    }
}
