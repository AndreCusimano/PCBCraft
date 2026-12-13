//! Net-ties. A footprint may declare groups of its pads (`FootprintDef::net_ties`, pad numbers)
//! that are allowed to carry different nets: a net-tie component such as a 0-ohm bridge between AGND
//! and DGND. Its copper bridge is footprint graphics on a copper layer, drawn between the tied pads.
//!
//! Connectivity: the bridge is not a connection of the copper model, so the tied pads never join
//! into one cluster and the ratsnest keeps each net on its own pad. Touching pads of one tie group
//! are not a short (`exempt_pair`, used by `connectivity::scan` and the clearance check).
//! DRC: `drc::nettie` checks the bridge against the copper of other nets and warns about a group
//! whose pads do not join two different nets.
//!
//! Also here: the group checks shared by the MCP tools, and the helper that builds a two-pad net-tie
//! footprint (two SMD pads and a copper bridge on Top).

use crate::board::geom2d::{self, Polygon, Shape};
use crate::model::{BoardItem, Footprint, FootprintDef, FpGraphic, Layer, NetId, PadDef, PadLayers, PadShape, Pcb};
use crate::units::{Nm, Pt};

/// One net-tie group of a placed footprint: its pad numbers and the distinct nets they carry.
#[derive(Clone, Debug, PartialEq)]
pub struct TieGroup {
    pub pads: Vec<String>,
    pub nets: Vec<NetId>,
}

impl TieGroup {
    /// The group joins two different nets (the net-tie does its job).
    pub fn joins_two_nets(&self) -> bool {
        self.nets.len() >= 2
    }
}

/// Net-tie groups of the footprint at `fp` (index into `pcb.footprints`); empty when it has none.
pub fn groups_of(pcb: &Pcb, fp: usize) -> Vec<TieGroup> {
    let Some(f) = pcb.footprints.get(fp) else {
        return vec![];
    };
    let Some(def) = pcb.def_of(f) else {
        return vec![];
    };
    def.net_ties
        .iter()
        .map(|g| {
            let mut nets: Vec<NetId> = vec![];
            for num in g {
                let n = pcb.pad_net(f, num);
                if !n.is_none() && !nets.contains(&n) {
                    nets.push(n);
                }
            }
            TieGroup { pads: g.clone(), nets }
        })
        .collect()
}

/// Index of the net-tie group (of footprint definition `def`) that holds pad `number`.
fn group_index(def: &FootprintDef, number: &str) -> Option<usize> {
    def.net_ties.iter().position(|g| g.iter().any(|n| n == number))
}

/// True when `a` and `b` are two pads of the same footprint that belong to the same net-tie group.
/// Such pads may touch or be closer than the clearance without a short or a clearance violation.
pub fn exempt_pair(pcb: &Pcb, a: BoardItem, b: BoardItem) -> bool {
    let (BoardItem::Pad { fp: fa, pad: pa }, BoardItem::Pad { fp: fb, pad: pb }) = (a, b) else {
        return false;
    };
    if fa != fb || pa == pb {
        return false;
    }
    let Some(f) = pcb.footprints.get(fa) else {
        return false;
    };
    let Some(def) = pcb.def_of(f) else {
        return false;
    };
    match (def.pads.get(pa), def.pads.get(pb)) {
        (Some(x), Some(y)) => match (group_index(def, &x.number), group_index(def, &y.number)) {
            (Some(i), Some(j)) => i == j,
            _ => false,
        },
        _ => false,
    }
}

/// Checks net-tie groups before they are stored: every group has at least two different pads, every
/// pad number names a pad of the definition, and a pad is in one group only. An empty list clears them.
pub fn validate_groups(def: &FootprintDef, groups: &[Vec<String>]) -> Result<(), String> {
    let mut seen: Vec<&str> = vec![];
    for g in groups {
        let mut distinct: Vec<&str> = g.iter().map(String::as_str).collect();
        distinct.sort_unstable();
        distinct.dedup();
        if distinct.len() < 2 {
            return Err(format!("A net-tie group needs at least two different pads: {g:?}"));
        }
        for n in distinct {
            if !def.pads.iter().any(|p| p.number == n) {
                return Err(format!("{} has no pad '{n}'", def.name));
            }
            if seen.contains(&n) {
                return Err(format!("Pad '{n}' is in more than one net-tie group of {}", def.name));
            }
            seen.push(n);
        }
    }
    Ok(())
}

/// Every pad number of the definition's net-tie groups, in group order.
pub fn tied_numbers(def: &FootprintDef) -> Vec<String> {
    def.net_ties.iter().flatten().cloned().collect()
}

/// The copper bridge of footprint `fp`: footprint graphics on a copper layer, in board coordinates
/// (mirrored for a bottom footprint, turned, moved). One shape per layer; empty when there is none.
pub fn bridges(pcb: &Pcb, fp: usize) -> Vec<(Layer, Shape)> {
    let Some(f) = pcb.footprints.get(fp) else {
        return vec![];
    };
    let Some(def) = pcb.def_of(f) else {
        return vec![];
    };
    let mut out: Vec<(Layer, Shape)> = vec![];
    for g in &def.graphics {
        let (layer, pieces) = graphic_pieces(g);
        let layer = if f.bottom { mirror(layer) } else { layer };
        if !layer.is_copper() || pieces.is_empty() {
            continue;
        }
        let mut shape: Shape = vec![];
        for (a, b, r) in pieces {
            shape = geom2d::union(&shape, &capsule(to_board(f, a), to_board(f, b), r));
        }
        match out.iter_mut().find(|(l, _)| *l == layer) {
            Some((_, s)) => *s = geom2d::union(s, &shape),
            None => out.push((layer, shape)),
        }
    }
    out
}

/// A graphic as capsules (footprint-local end points and radius), with its layer.
fn graphic_pieces(g: &FpGraphic) -> (Layer, Vec<(Pt, Pt, f64)>) {
    match *g {
        FpGraphic::Rect { layer, .. } => (layer, g.primitives().iter().flat_map(|s| graphic_pieces(s).1).collect()),
        FpGraphic::Line { layer, a, b, width } => (layer, vec![(a, b, width.0 as f64 / 2.0)]),
        FpGraphic::Circle { layer, c, r, width } => {
            let pts: Vec<Pt> = (0..=36).map(|k| on_circle(c, r.0 as f64, (k as f64 * 10.0).to_radians())).collect();
            (layer, pts.windows(2).map(|w| (w[0], w[1], width.0 as f64 / 2.0)).collect())
        }
        FpGraphic::Arc {
            layer,
            c,
            r,
            start_deg,
            end_deg,
            width,
        } => {
            let sweep = (end_deg - start_deg).max(0.0) as f64;
            let n = ((sweep / 5.0).ceil() as usize).max(1);
            let pts: Vec<Pt> = (0..=n)
                .map(|k| on_circle(c, r.0 as f64, (start_deg as f64 + sweep * k as f64 / n as f64).to_radians()))
                .collect();
            (layer, pts.windows(2).map(|w| (w[0], w[1], width.0 as f64 / 2.0)).collect())
        }
    }
}

fn on_circle(c: Pt, r: f64, t: f64) -> Pt {
    [Nm(c[0].0 + (r * t.cos()).round() as i64), Nm(c[1].0 + (r * t.sin()).round() as i64)]
}

fn mirror(l: Layer) -> Layer {
    match l {
        Layer::Top => Layer::Bottom,
        Layer::Bottom => Layer::Top,
        other => other,
    }
}

/// Footprint-local point (nm) to board nm: mirrored for a bottom footprint, turned, moved.
fn to_board(f: &Footprint, p: Pt) -> [f64; 2] {
    let x = if f.bottom { -(p[0].0 as f64) } else { p[0].0 as f64 };
    let y = p[1].0 as f64;
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    [x * c - y * s + f.pos[0].0 as f64, x * s + y * c + f.pos[1].0 as f64]
}

fn round_pt(p: [f64; 2]) -> Pt {
    [Nm(p[0].round() as i64), Nm(p[1].round() as i64)]
}

/// A stadium of radius `r` (nm) around the segment a-b (nm), as a shape.
fn capsule(a: [f64; 2], b: [f64; 2], r: f64) -> Shape {
    let disc = |c: [f64; 2]| -> Shape {
        let ring: Vec<Pt> = (0..24)
            .map(|k| {
                let t = (k as f64 * 15.0).to_radians();
                round_pt([c[0] + r * t.cos(), c[1] + r * t.sin()])
            })
            .collect();
        vec![Polygon { outer: ring, holes: vec![] }]
    };
    let mut shape = geom2d::union(&disc(a), &disc(b));
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len > 0.0 {
        let (nx, ny) = (-dy / len * r, dx / len * r);
        let rect = vec![Polygon {
            outer: vec![
                round_pt([a[0] + nx, a[1] + ny]),
                round_pt([b[0] + nx, b[1] + ny]),
                round_pt([b[0] - nx, b[1] - ny]),
                round_pt([a[0] - nx, a[1] - ny]),
            ],
            holes: vec![],
        }];
        shape = geom2d::union(&shape, &rect);
    }
    shape
}

/// A net-tie footprint of two SMD pads "1" and "2" (rectangles of `pad` size) at -/+ `pitch / 2` on
/// the X axis, joined by a copper bridge of `bridge_width` on Top. `net_ties = [["1", "2"]]`.
pub fn two_pad_net_tie(name: &str, pitch: Nm, pad: [Nm; 2], bridge_width: Nm) -> FootprintDef {
    let half = pitch.0 / 2;
    let pad_at = |number: &str, x: i64| PadDef {
        number: number.into(),
        pos: [Nm(x), Nm::ZERO],
        size: pad,
        shape: PadShape::Rect,
        layers: PadLayers::Top,
        ..Default::default()
    };
    // The bridge runs from the inner edge of one pad to the inner edge of the other.
    let inner = half - pad[0].0 / 2;
    let court_x = half + pad[0].0 / 2 + Nm::from_mm(0.25).0;
    let court_y = pad[1].0 / 2 + Nm::from_mm(0.25).0;
    FootprintDef {
        layers: Default::default(),
        name: name.into(),
        description: "Net-tie: two pads joined by a copper bridge".into(),
        prefix: "NT".into(),
        pads: vec![pad_at("1", -half), pad_at("2", half)],
        graphics: vec![FpGraphic::Line {
            layer: Layer::Top,
            a: [Nm(-inner), Nm::ZERO],
            b: [Nm(inner), Nm::ZERO],
            width: bridge_width,
        }],
        courtyard: [[Nm(-court_x), Nm(-court_y)], [Nm(court_x), Nm(court_y)]],
        net_ties: vec![vec!["1".into(), "2".into()]],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Track;

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn tie_def() -> FootprintDef {
        two_pad_net_tie("NT2", mm(3.0), [mm(1.0), mm(1.0)], mm(0.3))
    }

    /// A board with the net-tie "NT2" at the origin; pad 1 on net `a`, pad 2 on net `b`.
    fn board(a: u32, b: u32) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.fp_defs.insert("NT2".into(), tie_def());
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
            pad_nets: vec![("1".into(), NetId(a)), ("2".into(), NetId(b))],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
        pcb
    }

    #[test]
    fn two_pad_builder_has_pads_bridge_and_group() {
        let d = tie_def();
        assert_eq!(d.pads.len(), 2);
        assert_eq!(d.pads[0].number, "1");
        assert!(d.pads[0].pos[0].0 < 0 && d.pads[1].pos[0].0 > 0);
        assert_eq!(d.net_ties, vec![vec!["1".to_string(), "2".to_string()]]);
        assert!(matches!(d.graphics[0], FpGraphic::Line { layer: Layer::Top, .. }));
        assert!(validate_groups(&d, &d.net_ties).is_ok());
    }

    #[test]
    fn groups_validation_rejects_bad_groups() {
        let d = tie_def();
        assert!(validate_groups(&d, &[vec!["1".into()]]).is_err(), "one pad is no net-tie");
        assert!(validate_groups(&d, &[vec!["1".into(), "9".into()]]).is_err(), "unknown pad");
        assert!(
            validate_groups(&d, &[vec!["1".into(), "2".into()], vec!["2".into(), "1".into()]]).is_err(),
            "pad in two groups"
        );
        assert!(validate_groups(&d, &[]).is_ok(), "no groups clears the net-ties");
    }

    #[test]
    fn groups_report_the_nets_they_join() {
        let g = groups_of(&board(1, 2), 0);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].nets, vec![NetId(1), NetId(2)]);
        assert!(g[0].joins_two_nets());
        let same = groups_of(&board(3, 3), 0);
        assert_eq!(same[0].nets, vec![NetId(3)]);
        assert!(!same[0].joins_two_nets());
        let open = groups_of(&board(0, 0), 0);
        assert!(open[0].nets.is_empty());
    }

    #[test]
    fn pads_of_one_group_are_exempt_from_each_other_only() {
        let mut pcb = board(1, 2);
        let (a, b) = (BoardItem::Pad { fp: 0, pad: 0 }, BoardItem::Pad { fp: 0, pad: 1 });
        assert!(exempt_pair(&pcb, a, b));
        assert!(!exempt_pair(&pcb, a, a), "a pad is not a pair with itself");
        // A third pad outside the group is not exempt.
        let mut def = tie_def();
        def.pads.push(PadDef {
            number: "3".into(),
            pos: [mm(0.0), mm(3.0)],
            ..Default::default()
        });
        pcb.fp_defs.insert("NT2".into(), def);
        assert!(!exempt_pair(&pcb, a, BoardItem::Pad { fp: 0, pad: 2 }));
        // A track is never exempt.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: mm(0.2),
            points: vec![[mm(0.0), mm(0.0)], [mm(1.0), mm(0.0)]],
            net: NetId(1),
        });
        assert!(!exempt_pair(&pcb, a, BoardItem::TrackSeg { track: 0, seg: 0 }));
    }

    #[test]
    fn bridge_is_copper_between_the_pads_and_mirrors_for_bottom() {
        let pcb = board(1, 2);
        let br = bridges(&pcb, 0);
        assert_eq!(br.len(), 1);
        let (layer, shape) = &br[0];
        assert_eq!(*layer, Layer::Top);
        // The bridge passes over the footprint origin: a 1 nm square there touches it.
        let origin = vec![Polygon {
            outer: vec![[Nm(0), Nm(0)], [Nm(1), Nm(0)], [Nm(1), Nm(1)]],
            holes: vec![],
        }];
        assert_eq!(geom2d::distance(shape, &origin).0 .0, 0);
        // A bottom footprint puts the same bridge on Bottom.
        let mut flipped = board(1, 2);
        flipped.footprints[0].bottom = true;
        assert_eq!(bridges(&flipped, 0)[0].0, Layer::Bottom);
    }
}
