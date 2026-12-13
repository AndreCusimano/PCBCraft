//! Negative plane layers: solid copper of the plane net minus clearances
//! (anti-pads) around objects of other nets, with thermal reliefs for connected pads/vias and split
//! areas (`Pcb::plane_splits`).
//!
//! Model of one plane layer:
//! - Plane area = board outline shrunk by `PLANE_EDGE_PULLBACK`. Each `PlaneSplit` outline, clipped to
//!   that area, is the copper of its net; the rest belongs to the layer's `plane_net`. Every split
//!   line is a gap of `SPLIT_GAP` (half of it on each side of the outline).
//! - A drilled object (through pad, via whose span includes the layer, footprint NPTH) or other copper
//!   of the layer (tracks, arcs, fills, regions, pours) of a different net, or with no net, is an
//!   anti-pad: its copper grown by `PLANE_CLEARANCE`.
//! - A drilled pad or via of the plane's own net is connected through a thermal relief: a clear ring
//!   from the copper edge out to `r + THERMAL_AIR_GAP + THERMAL_SPOKE_LENGTH`, crossed by
//!   `THERMAL_SPOKES` copper spokes `THERMAL_SPOKE_WIDTH` wide.
//!
//! TODO: the clearance, pullback and thermal values are constants for now; they should become rule
//! kinds in `model/rules.rs` (a plane clearance and a plane-to-edge rule) so that the rules editor
//! and DRC see them.

use crate::board::geom2d::{self as g, Polygon, Shape};
use crate::board::pour::item_net;
use crate::model::{BoardItem, Footprint, Layer, NetId, Pcb, StackKind};
use crate::units::{Nm, Pt};
use std::f64::consts::TAU;

/// Plane copper pulled back from the board outline.
pub const PLANE_EDGE_PULLBACK: Nm = Nm(500_000);
/// Power plane clearance: from the plane copper to a hole, pad or copper of another net.
pub const PLANE_CLEARANCE: Nm = Nm(500_000);
/// Gap across a split line (half on each side of the split outline).
pub const SPLIT_GAP: Nm = Nm(400_000);
/// Thermal relief: number of spokes, their width, the air gap and the spoke length (see module doc).
pub const THERMAL_SPOKES: u8 = 4;
pub const THERMAL_SPOKE_WIDTH: Nm = Nm(300_000);
pub const THERMAL_AIR_GAP: Nm = Nm(250_000);
pub const THERMAL_SPOKE_LENGTH: Nm = Nm(300_000);

/// Segments of a round clearance or hole polygon.
const DISC_SEGMENTS: usize = 64;

/// True when `layer` is a copper row of the stackup drawn as a negative plane.
pub fn is_plane(pcb: &Pcb, layer: Layer) -> bool {
    plane_row(pcb, layer).is_some()
}

/// The net the plane layer is given to where no split applies; `NetId::NONE` when `layer` isn't a plane.
pub fn plane_net(pcb: &Pcb, layer: Layer) -> NetId {
    plane_row(pcb, layer).map_or(NetId::NONE, |r| r.plane_net)
}

fn plane_row(pcb: &Pcb, layer: Layer) -> Option<&crate::model::StackLayer> {
    pcb.stackup
        .layers
        .iter()
        .find(|r| r.kind == StackKind::Copper && r.layer == Some(layer) && r.plane)
}

/// The positive copper of a plane layer, one shape per net (layer net and each split's net).
/// Empty when `layer` isn't a plane layer.
pub fn plane_copper(pcb: &Pcb, layer: Layer) -> Vec<(NetId, Shape)> {
    if !is_plane(pcb, layer) {
        return vec![];
    }
    let objects = clearing_objects(pcb, layer);
    let antipads: Vec<Shape> = objects.iter().map(|o| g::offset(&o.copper, PLANE_CLEARANCE)).collect();
    let mut out: Vec<(NetId, Shape)> = Vec::new();
    for (net, area) in plane_areas(pcb, layer) {
        let clear = clearance_for(&objects, &antipads, net);
        let copper = g::difference(&area, &clear);
        match out.iter_mut().find(|(n, _)| *n == net) {
            Some((_, s)) => s.extend(copper),
            None => out.push((net, copper)),
        }
    }
    out.retain(|(_, s)| !s.is_empty());
    out.into_iter().map(|(n, s)| (n, g::union(&s, &vec![]))).collect()
}

/// What a negative-film output draws on a plane layer: the clearances, split lines and thermal
/// relief gaps (the areas WITHOUT copper inside the board outline).
pub fn plane_negative(pcb: &Pcb, layer: Layer) -> Shape {
    if !is_plane(pcb, layer) {
        return vec![];
    }
    let copper: Shape = plane_copper(pcb, layer).into_iter().flat_map(|(_, s)| s).collect();
    g::difference(&g::board_shape(pcb), &copper)
}

/// Area of the copper of each net on a plane layer, in mm² (one entry per net, the plane net first).
pub fn plane_net_areas(pcb: &Pcb, layer: Layer) -> Vec<(NetId, f64)> {
    plane_copper(pcb, layer).into_iter().map(|(n, s)| (n, g::area_mm2(&s))).collect()
}

// ---------------------------------------------------------------- areas

/// The plane area split between nets, before any clearance: (net, area) pairs, the layer's net first
/// and then one entry per split (nets may repeat).
fn plane_areas(pcb: &Pcb, layer: Layer) -> Vec<(NetId, Shape)> {
    let Some(row) = plane_row(pcb, layer) else { return vec![] };
    let area = g::offset(&g::board_shape(pcb), -PLANE_EDGE_PULLBACK);
    if area.is_empty() {
        return vec![];
    }
    let mut cuts: Vec<(NetId, Shape)> = Vec::new();
    for s in pcb.plane_splits.iter().filter(|s| s.layer == layer && s.outline.len() >= 3) {
        let outline: Shape = vec![Polygon {
            outer: s.outline.clone(),
            holes: vec![],
        }];
        let cut = g::intersection(&area, &outline);
        if cut.is_empty() {
            continue;
        }
        match cuts.iter_mut().find(|(n, _)| *n == s.net) {
            Some((_, c)) => c.extend(cut),
            None => cuts.push((s.net, cut)),
        }
    }
    let all_cuts: Shape = cuts.iter().flat_map(|(_, c)| c.iter().cloned()).collect();
    let all_cuts = g::union(&all_cuts, &vec![]);
    let half_gap = Nm(SPLIT_GAP.0 / 2);
    let mut out = vec![(row.plane_net, g::difference(&area, &g::offset(&all_cuts, half_gap)))];
    for (net, cut) in cuts {
        out.push((net, g::offset(&cut, -half_gap)));
    }
    out
}

// ---------------------------------------------------------------- objects that clear the plane

/// An object on a plane layer that takes copper away from the plane.
struct Obj {
    net: NetId,
    /// Centre of a drilled object (its thermal relief is built around it); None for other copper.
    center: Option<[f64; 2]>,
    /// The object's copper on this layer, with its hole when drilled.
    copper: Shape,
}

/// Every drilled object of the layer (pads, vias, NPTH) and the other copper of the layer.
fn clearing_objects(pcb: &Pcb, layer: Layer) -> Vec<Obj> {
    let mut out = Vec::new();
    for (fi, f) in pcb.footprints.iter().enumerate() {
        let Some(def) = pcb.def_of(f) else { continue };
        for (pi, pad) in def.pads.iter().enumerate() {
            let item = BoardItem::Pad { fp: fi, pad: pi };
            let copper = g::item_shape(pcb, item, layer);
            let drilled = pad.hole.0 > 0;
            if copper.is_empty() && !drilled {
                continue;
            }
            let centre = fp_point(f, pad.pos);
            let mut shape = copper;
            if drilled {
                shape = g::union(&[shape, disc(centre, pad.hole.0 as f64 / 2.0)].concat(), &vec![]);
            }
            out.push(Obj {
                net: item_net(pcb, item),
                center: drilled.then_some(centre),
                copper: shape,
            });
        }
        for (c, d) in &def.npth {
            out.push(Obj {
                net: NetId::NONE,
                center: Some(fp_point(f, *c)),
                copper: disc(fp_point(f, *c), d.0 as f64 / 2.0),
            });
        }
    }
    for v in &pcb.vias {
        if !v.on_layer(layer, &pcb.stackup) {
            continue;
        }
        let c = [v.pos[0].0 as f64, v.pos[1].0 as f64];
        let mut shape = disc(c, v.dia.0 as f64 / 2.0);
        if v.hole.0 > 0 {
            shape = g::union(&[shape, disc(c, v.hole.0 as f64 / 2.0)].concat(), &vec![]);
        }
        out.push(Obj {
            net: v.net,
            center: Some(c),
            copper: shape,
        });
    }
    for (item, shape) in g::layer_items(pcb, layer) {
        if matches!(
            item,
            BoardItem::TrackSeg { .. } | BoardItem::Arc(_) | BoardItem::Fill(_) | BoardItem::Region(_) | BoardItem::Pour(_)
        ) {
            out.push(Obj {
                net: item_net(pcb, item),
                center: None,
                copper: shape,
            });
        }
    }
    out
}

/// The clear area (anti-pads and thermal rings) that cuts the plane of `net`.
fn clearance_for(objects: &[Obj], antipads: &[Shape], net: NetId) -> Shape {
    let mut parts: Vec<Shape> = Vec::new();
    for (o, anti) in objects.iter().zip(antipads) {
        let same = !net.is_none() && o.net == net;
        if !same {
            parts.push(anti.clone());
        } else if let Some(c) = o.center {
            // Same net: a drilled pad or via is joined through spokes; other copper needs nothing.
            parts.push(thermal(c, core_radius(&o.copper, c)));
        }
    }
    let flat: Shape = parts.into_iter().flatten().collect();
    g::union(&flat, &vec![])
}

/// Largest distance from `c` to a vertex of the copper (the core the spokes start from).
fn core_radius(copper: &Shape, c: [f64; 2]) -> f64 {
    copper
        .iter()
        .flat_map(|p| p.outer.iter())
        .map(|q| (q[0].0 as f64 - c[0]).hypot(q[1].0 as f64 - c[1]))
        .fold(0.0, f64::max)
}

/// Thermal relief clear area around a core of radius `r` at `c`: the ring from `r` to
/// `r + air gap + spoke length`, less the spokes.
fn thermal(c: [f64; 2], r: f64) -> Shape {
    let outer_r = r + THERMAL_AIR_GAP.0 as f64 + THERMAL_SPOKE_LENGTH.0 as f64;
    let ring = g::difference(&disc(c, outer_r), &disc(c, r));
    let len = outer_r + 0.1 * 1e6;
    let hw = THERMAL_SPOKE_WIDTH.0 as f64 / 2.0;
    let spokes: Shape = (0..THERMAL_SPOKES as usize)
        .map(|k| {
            let a = TAU * k as f64 / THERMAL_SPOKES as f64;
            let (d, n) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
            let q = |t: f64, u: f64| pt_round(c[0] + d[0] * t + n[0] * u, c[1] + d[1] * t + n[1] * u);
            Polygon {
                outer: vec![q(0.0, -hw), q(len, -hw), q(len, hw), q(0.0, hw)],
                holes: vec![],
            }
        })
        .collect();
    g::difference(&ring, &spokes)
}

// ---------------------------------------------------------------- small geometry helpers

/// A round polygon of radius `r` (nm) at `c`.
fn disc(c: [f64; 2], r: f64) -> Shape {
    let outer = (0..DISC_SEGMENTS)
        .map(|k| {
            let a = TAU * k as f64 / DISC_SEGMENTS as f64;
            pt_round(c[0] + r * a.cos(), c[1] + r * a.sin())
        })
        .collect();
    vec![Polygon { outer, holes: vec![] }]
}

fn pt_round(x: f64, y: f64) -> Pt {
    [Nm(x.round() as i64), Nm(y.round() as i64)]
}

/// A footprint-frame point in board nanometres (mirrored for a bottom footprint, turned, moved).
fn fp_point(f: &Footprint, p: Pt) -> [f64; 2] {
    let x = if f.bottom { -(p[0].0 as f64) } else { p[0].0 as f64 };
    let y = p[1].0 as f64;
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    [f.pos[0].0 as f64 + x * c - y * s, f.pos[1].0 as f64 + x * s + y * c]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FootprintDef, Net, NetClass, PadDef, PadLayers, PadShape, PlaneSplit, Stackup};

    const GND: NetId = NetId(1);
    const SIG: NetId = NetId(2);
    const VCC: NetId = NetId(3);

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    /// A 40 x 30 mm board, four copper layers; Mid-Layer 1 is the GND plane.
    fn board() -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(30.0),
            corner: Nm::ZERO,
            stackup: Stackup::with_copper_layers(4),
            ..Pcb::default()
        };
        for (id, name) in [(GND, "GND"), (SIG, "SIG"), (VCC, "VCC")] {
            pcb.nets.push(Net {
                classes: vec![],
                id,
                name: name.into(),
                class: NetClass::DEFAULT.into(),
                color: None,
            });
        }
        let row = pcb.stackup.layers.iter_mut().find(|r| r.layer == Some(Layer::Mid(1))).unwrap();
        row.plane = true;
        row.plane_net = GND;
        pcb
    }

    /// A through pad of 1.6 mm copper and 0.8 mm hole of net `net` at (x, y), in footprint "TH".
    fn add_th_pad(pcb: &mut Pcb, x: f64, y: f64, net: NetId) {
        let def = FootprintDef {
            layers: Default::default(),
            name: "TH".into(),
            prefix: "TH".into(),
            pads: vec![PadDef {
                number: "1".into(),
                pos: mm(0.0, 0.0),
                size: [Nm::from_mm(1.6), Nm::from_mm(1.6)],
                shape: PadShape::Round,
                hole: Nm::from_mm(0.8),
                layers: PadLayers::Through,
                ..Default::default()
            }],
            courtyard: [mm(-1.0, -1.0), mm(1.0, 1.0)],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.entry("TH".into()).or_insert(def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "TH".into(),
            designator: format!("TH{}", pcb.footprints.len() + 1),
            comment: String::new(),
            pos: mm(x, y),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![("1".into(), net)],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        });
    }

    /// True when `p` (nm) lies inside the shape (even-odd over outers and holes).
    pub fn inside(s: &Shape, p: [f64; 2]) -> bool {
        let in_ring = |ring: &[Pt]| {
            let mut c = false;
            let n = ring.len();
            for i in 0..n {
                let (a, b) = (ring[i], ring[(i + 1) % n]);
                let (ax, ay, bx, by) = (a[0].0 as f64, a[1].0 as f64, b[0].0 as f64, b[1].0 as f64);
                if (ay > p[1]) != (by > p[1]) && p[0] < (bx - ax) * (p[1] - ay) / (by - ay) + ax {
                    c = !c;
                }
            }
            c
        };
        s.iter().any(|poly| in_ring(&poly.outer) && !poly.holes.iter().any(|h| in_ring(h)))
    }

    fn at(x: f64, y: f64) -> [f64; 2] {
        [x * 1e6, y * 1e6]
    }

    fn copper_of(pcb: &Pcb, layer: Layer, net: NetId) -> Shape {
        plane_copper(pcb, layer).into_iter().filter(|(n, _)| *n == net).flat_map(|(_, s)| s).collect()
    }

    #[test]
    fn plane_is_pulled_back_from_the_edge() {
        let pcb = board();
        let copper = copper_of(&pcb, Layer::Mid(1), GND);
        assert!(inside(&copper, at(20.0, 15.0)));
        assert!(!inside(&copper, at(0.2, 15.0)), "the edge pullback is clear");
        assert!(inside(&copper, at(0.8, 15.0)));
    }

    #[test]
    fn non_plane_layer_has_no_planes() {
        let pcb = board();
        assert!(plane_copper(&pcb, Layer::Top).is_empty());
        assert!(plane_negative(&pcb, Layer::Top).is_empty());
    }

    #[test]
    fn through_pad_of_another_net_gets_an_anti_pad() {
        let mut pcb = board();
        add_th_pad(&mut pcb, 20.0, 15.0, SIG);
        let copper = copper_of(&pcb, Layer::Mid(1), GND);
        // Pad radius 0.8 mm, clearance 0.5 mm: the anti-pad reaches 1.3 mm from the centre.
        assert!(!inside(&copper, at(20.0, 15.0)), "the hole is clear");
        assert!(!inside(&copper, at(21.2, 15.0)), "inside the anti-pad");
        assert!(inside(&copper, at(21.6, 15.0)), "outside the anti-pad");
        // The same spot is not clear on the plane of its own net, and the negative shows the clearance.
        let neg = plane_negative(&pcb, Layer::Mid(1));
        assert!(inside(&neg, at(20.0, 15.0)));
        assert!(!inside(&neg, at(25.0, 15.0)));
    }

    #[test]
    fn same_net_pad_gets_four_thermal_spokes() {
        let mut pcb = board();
        add_th_pad(&mut pcb, 20.0, 15.0, GND);
        let copper = copper_of(&pcb, Layer::Mid(1), GND);
        // Core radius 0.8 mm, ring to 0.8 + 0.25 + 0.3 = 1.35 mm. Spokes lie on the axes.
        let mid = 1.1;
        for k in 0..8 {
            let a = (k as f64) * std::f64::consts::FRAC_PI_4;
            let p = at(20.0 + mid * a.cos(), 15.0 + mid * a.sin());
            let on_spoke = k % 2 == 0;
            assert_eq!(inside(&copper, p), on_spoke, "angle {k} * 45 degrees");
        }
        // Beyond the ring the plane is solid again.
        assert!(inside(
            &copper,
            at(20.0 + 1.6 * std::f64::consts::FRAC_1_SQRT_2, 15.0 + 1.6 * std::f64::consts::FRAC_1_SQRT_2)
        ));
        // Thermal relief leaves the pad's own copper connected: the centre is copper.
        assert!(inside(&copper, at(20.0, 15.0)));
    }

    #[test]
    fn split_area_is_a_separate_net_island() {
        let mut pcb = board();
        pcb.plane_splits.push(PlaneSplit {
            layer: Layer::Mid(1),
            net: VCC,
            outline: vec![mm(0.0, 0.0), mm(15.0, 0.0), mm(15.0, 30.0), mm(0.0, 30.0)],
        });
        let vcc = copper_of(&pcb, Layer::Mid(1), VCC);
        let gnd = copper_of(&pcb, Layer::Mid(1), GND);
        assert!(inside(&vcc, at(5.0, 15.0)));
        assert!(!inside(&gnd, at(5.0, 15.0)));
        assert!(inside(&gnd, at(25.0, 15.0)));
        assert!(!inside(&vcc, at(25.0, 15.0)));
        // The split line is a gap of SPLIT_GAP (0.4 mm) centred on x = 15.
        assert!(!inside(&vcc, at(14.9, 15.0)) && !inside(&gnd, at(14.9, 15.0)));
        assert!(inside(&vcc, at(14.7, 15.0)) && inside(&gnd, at(15.3, 15.0)));
        assert_eq!(plane_copper(&pcb, Layer::Mid(1)).len(), 2);
    }

    #[test]
    fn negative_is_the_board_minus_the_copper() {
        let mut pcb = board();
        add_th_pad(&mut pcb, 20.0, 15.0, SIG);
        let neg = plane_negative(&pcb, Layer::Mid(1));
        let copper: Shape = plane_copper(&pcb, Layer::Mid(1)).into_iter().flat_map(|(_, s)| s).collect();
        for p in [at(20.0, 15.0), at(5.0, 5.0), at(0.2, 15.0), at(39.8, 29.8)] {
            assert_eq!(inside(&neg, p), !inside(&copper, p) && inside(&g::board_shape(&pcb), p), "{p:?}");
        }
    }

    #[test]
    fn plane_net_areas_report_each_net() {
        let mut pcb = board();
        pcb.plane_splits.push(PlaneSplit {
            layer: Layer::Mid(1),
            net: VCC,
            outline: vec![mm(0.0, 0.0), mm(10.0, 0.0), mm(10.0, 30.0), mm(0.0, 30.0)],
        });
        let areas = plane_net_areas(&pcb, Layer::Mid(1));
        assert_eq!(areas.len(), 2);
        let vcc = areas.iter().find(|(n, _)| *n == VCC).unwrap().1;
        let gnd = areas.iter().find(|(n, _)| *n == GND).unwrap().1;
        assert!(vcc > 0.0 && gnd > vcc * 2.0, "vcc {vcc} gnd {gnd}");
    }
}
