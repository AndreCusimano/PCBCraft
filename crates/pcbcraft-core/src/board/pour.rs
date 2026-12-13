//! Copper pours: fill = outline ∩ board − (other nets' copper grown by the pour
//! clearance) − keep-outs − drills, with thermal-relief spokes or direct connection to same-net pads,
//! islands without a same-net pad removed, areas below the minimum removed.
//!
//! `fill_all` refills the pours in priority order: a pour avoids the filled copper of the pours
//! that were filled before it (lower priority, same layer, other net).

use crate::board::geom2d::{self as g, Polygon, Shape};
use crate::model::*;
use crate::units::{Nm, Pt};
use std::f64::consts::{PI, TAU};

/// Segments of the round holes (drills) cut out of a pour.
const DISC_SEGMENTS: usize = 48;

/// The filled copper of a pour as a shape (islands with their holes).
pub fn poly_shape(filled: &[PourPoly]) -> Shape {
    filled
        .iter()
        .map(|p| Polygon {
            outer: p.outer.clone(),
            holes: p.holes.clone(),
        })
        .collect()
}

/// Area of the filled copper of a pour in mm².
pub fn filled_area_mm2(pour: &Pour) -> f64 {
    g::area_mm2(&poly_shape(&pour.filled))
}

/// Union of several shapes as one clean set of disjoint polygons.
fn union_all(shapes: &[Shape]) -> Shape {
    let all: Shape = shapes.concat();
    if all.is_empty() {
        return vec![];
    }
    g::union(&all, &Vec::new())
}

fn pt_round(x: f64, y: f64) -> Pt {
    [Nm(x.round() as i64), Nm(y.round() as i64)]
}

/// Properties a pour's rules are matched against (its net and layer).
fn pour_props(pcb: &Pcb, pour: &Pour) -> ObjectProps {
    let (net, net_classes) = match pcb.net(pour.net) {
        Some(n) => (Some(n.name.clone()), n.all_classes().map(str::to_string).collect()),
        None => (None, vec![]),
    };
    ObjectProps {
        net,
        net_classes,
        layer: Some(pour.layer),
        ..Default::default()
    }
}

/// The net of a copper object (`NetId::NONE` for objects without one).
pub fn item_net(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else { return NetId::NONE };
            let Some(p) = pcb.def_of(f).and_then(|d| d.pads.get(pad)) else {
                return NetId::NONE;
            };
            f.pad_nets.iter().find(|(n, _)| *n == p.number).map_or(NetId::NONE, |(_, id)| *id)
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(NetId::NONE, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(NetId::NONE, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(NetId::NONE, |r| r.net),
        _ => NetId::NONE,
    }
}

/// How a same-net pad or via joins pour `pour`: the object's own setting first, then the pour's, then the
/// Plane / Polygon Connect rule (`PadConnect::Rule`, the value returned here when neither overrides).
pub fn connect_mode(pcb: &Pcb, pour: &Pour, item: BoardItem) -> PadConnect {
    let object = match item {
        BoardItem::Pad { fp, pad } => pcb.footprints.get(fp).and_then(|f| {
            let num = &pcb.def_of(f)?.pads.get(pad)?.number;
            f.pad_connect.iter().find(|(n, _)| n == num).map(|(_, c)| *c)
        }),
        BoardItem::Via(i) => pcb.vias.get(i).map(|v| v.connect),
        _ => None,
    }
    .unwrap_or(PadConnect::Rule);
    if object.is_rule() {
        pour.pad_connect
    } else {
        object
    }
}

/// Spokes of a thermal relief: `n` bars of `width` from the centre of a pad outward, turned with
/// the pad (the first edge of its outline gives the base direction). They reach past the air-gap ring.
fn spokes_of(pad: &Shape, width: Nm, n: u8, gap: Nm) -> Shape {
    let Some(ring) = pad.first().map(|p| &p.outer) else { return vec![] };
    if ring.len() < 3 || n == 0 {
        return vec![];
    }
    let pts: Vec<[f64; 2]> = ring.iter().map(|p| [p[0].0 as f64, p[1].0 as f64]).collect();
    let k = pts.len() as f64;
    let c = [pts.iter().map(|p| p[0]).sum::<f64>() / k, pts.iter().map(|p| p[1]).sum::<f64>() / k];
    let rmax = pts.iter().map(|p| (p[0] - c[0]).hypot(p[1] - c[1])).fold(0.0, f64::max);
    let base = (pts[1][1] - pts[0][1]).atan2(pts[1][0] - pts[0][0]);
    let len = rmax + 2.0 * gap.0 as f64;
    let hw = width.0 as f64 / 2.0;
    (0..n as usize)
        .map(|s| {
            let a = base + TAU * s as f64 / n as f64;
            let (d, nr) = ([a.cos(), a.sin()], [-a.sin(), a.cos()]);
            let q = |t: f64, u: f64| pt_round(c[0] + d[0] * t + nr[0] * u, c[1] + d[1] * t + nr[1] * u);
            Polygon {
                outer: vec![q(0.0, -hw), q(len, -hw), q(len, hw), q(0.0, hw)],
                holes: vec![],
            }
        })
        .collect()
}

/// A round hole as a polygon.
fn disc(c: [f64; 2], r: f64) -> Polygon {
    let outer = (0..DISC_SEGMENTS)
        .map(|k| {
            let a = TAU * k as f64 / DISC_SEGMENTS as f64;
            pt_round(c[0] + r * a.cos(), c[1] + r * a.sin())
        })
        .collect();
    Polygon { outer, holes: vec![] }
}

/// A mechanical hole's outline grown by `grow` on every side: a circle for a round hole, a stadium of the
/// slot's overall length and width (turned about its centre) for a slot.
fn hole_outline(h: &BoardHole, grow: Nm) -> Polygon {
    let c = [h.pos[0].0 as f64, h.pos[1].0 as f64];
    let r = h.diameter.0 as f64 / 2.0 + grow.0 as f64;
    let HoleShape::Slot { length, rot_deg } = &h.shape else { return disc(c, r) };
    let half = (length.0 as f64 / 2.0 - h.diameter.0 as f64 / 2.0).max(0.0);
    let (s, co) = (f64::from(*rot_deg).to_radians().sin(), f64::from(*rot_deg).to_radians().cos());
    let arc = |cx: f64, a0: f64| {
        (0..=DISC_SEGMENTS / 2).map(move |k| {
            let a = a0 + PI * k as f64 / (DISC_SEGMENTS / 2) as f64;
            (cx + r * a.cos(), r * a.sin())
        })
    };
    let outer = arc(half, -PI / 2.0)
        .chain(arc(-half, PI / 2.0))
        .map(|(x, y)| pt_round(c[0] + x * co - y * s, c[1] + x * s + y * co))
        .collect();
    Polygon { outer, holes: vec![] }
}

/// The copper of `solid` that a hatch keeps: bars `track` wide and `grid` apart (centre to centre) at 0 and 90
/// degrees over the pour's outline, plus a border `track` wide along the outline. A grid that is not wider than
/// the track, or a track of zero, leaves the solid copper as it is.
pub fn hatch(solid: &Shape, outline: &[Pt], track: Nm, grid: Nm) -> Shape {
    if solid.is_empty() || outline.len() < 3 || track.0 <= 0 || grid.0 <= track.0 {
        return solid.clone();
    }
    let xs: Vec<i64> = outline.iter().map(|p| p[0].0).collect();
    let ys: Vec<i64> = outline.iter().map(|p| p[1].0).collect();
    let (x0, x1) = (*xs.iter().min().unwrap_or(&0) as f64, *xs.iter().max().unwrap_or(&0) as f64);
    let (y0, y1) = (*ys.iter().min().unwrap_or(&0) as f64, *ys.iter().max().unwrap_or(&0) as f64);
    let (w, g) = (track.0 as f64, grid.0 as f64);
    let rect = |a: f64, b: f64, c: f64, d: f64| Polygon {
        outer: vec![pt_round(a, b), pt_round(c, b), pt_round(c, d), pt_round(a, d)],
        holes: vec![],
    };
    let mut bars: Shape = Vec::new();
    let mut y = y0;
    while y <= y1 + g {
        bars.push(rect(x0 - w, y - w / 2.0, x1 + w, y + w / 2.0));
        y += g;
    }
    let mut x = x0;
    while x <= x1 + g {
        bars.push(rect(x - w / 2.0, y0 - w, x + w / 2.0, y1 + w));
        x += g;
    }
    let outer: Shape = vec![Polygon {
        outer: outline.to_vec(),
        holes: vec![],
    }];
    let border = g::difference(&outer, &g::offset(&outer, -track));
    g::intersection(solid, &union_all(&[bars, border]))
}

/// A footprint-frame point in board nanometres (mirrored for a bottom footprint, turned, moved).
fn fp_point(f: &Footprint, p: Pt) -> [f64; 2] {
    let x = if f.bottom { -(p[0].0 as f64) } else { p[0].0 as f64 };
    let y = p[1].0 as f64;
    let (s, c) = (f.rot_deg as f64).to_radians().sin_cos();
    [f.pos[0].0 as f64 + x * c - y * s, f.pos[1].0 as f64 + x * s + y * c]
}

/// The area a pour may fill, before any copper is taken out: outline ∩ board shrunk by the board
/// outline clearance.
fn pour_area(pcb: &Pcb, pour: &Pour, edge: Nm) -> Shape {
    let board = g::board_shape(pcb);
    let board = if edge.0 > 0 { g::offset(&board, -edge) } else { board };
    let outline: Shape = vec![Polygon {
        outer: pour.outline.clone(),
        holes: vec![],
    }];
    g::intersection(&outline, &board)
}

/// Copper of the pours filled before pour `index` (other nets, same layer), grown by the pour clearance.
fn earlier_copper(pcb: &Pcb, index: usize) -> Shape {
    let Some(me) = pcb.pours.get(index) else { return vec![] };
    let key = (me.priority, index);
    let clear = pcb.rules.pour_clearance(&pour_props(pcb, me));
    let mut parts = Vec::new();
    for (j, p) in pcb.pours.iter().enumerate() {
        if (p.priority, j) >= key || p.layer != me.layer {
            continue;
        }
        if me.net != NetId::NONE && p.net == me.net {
            continue;
        }
        let s = poly_shape(&p.filled);
        if !s.is_empty() {
            parts.push(g::offset(&s, clear));
        }
    }
    union_all(&parts)
}

/// Fill of pour `index`, avoiding `earlier` (copper already taken by pours filled before it).
fn fill_with(pcb: &Pcb, index: usize, earlier: &Shape) -> Vec<PourPoly> {
    let Some(pour) = pcb.pours.get(index) else { return vec![] };
    if pour.outline.len() < 3 {
        return vec![];
    }
    let props = pour_props(pcb, pour);
    let clear = pcb.rules.pour_clearance(&props);
    let edge = pcb.rules.board_outline_clearance(&props);
    let (thermal, spoke_w, gap, spokes) = pcb.rules.pour_connect(&props);
    let area = pour_area(pcb, pour, edge);
    if area.is_empty() {
        return vec![];
    }

    let own = pour.net != NetId::NONE;
    if matches!(pour.fill_mode, PourFill::None) {
        return vec![];
    }
    // `cut`: copper and holes the pour keeps away from. `rings`: air-gap rings around thermally
    // connected same-net pads, and `bridges`: the spokes that cross them. `connected`: same-net copper.
    let mut cut: Vec<Shape> = vec![earlier.clone()];
    let mut rings: Vec<Shape> = Vec::new();
    let mut bridges: Vec<Shape> = Vec::new();
    let mut connected: Vec<Shape> = Vec::new();
    for item in g::all_items(pcb) {
        let s = g::item_shape(pcb, item, pour.layer);
        if s.is_empty() {
            continue;
        }
        let same_net = own && item_net(pcb, item) == pour.net;
        let mode = if same_net { connect_mode(pcb, pour, item) } else { PadConnect::NoConnect };
        if same_net && mode != PadConnect::NoConnect {
            let relief = match mode {
                PadConnect::Relief => true,
                PadConnect::Rule => thermal && matches!(item, BoardItem::Pad { .. }),
                _ => false,
            };
            if relief {
                rings.push(g::offset(&s, gap));
                bridges.push(spokes_of(&s, spoke_w, spokes, gap));
            }
            connected.push(s);
            continue;
        }
        // Not joined (other net, or No Connect): kept clear.
        // Pair clearance: the larger of the pour clearance and the copper clearance of the pair.
        let pair = pcb.rules.clearance(&props, &pcb.item_props(item));
        let c = if pair.0 > clear.0 { pair } else { clear };
        cut.push(g::offset(&s, c));
    }
    for k in &pcb.keepouts {
        if !k.rules.copper_pours || k.outline.len() < 3 || k.layer.is_some_and(|l| l != pour.layer) {
            continue;
        }
        cut.push(vec![Polygon {
            outer: k.outline.clone(),
            holes: vec![],
        }]);
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for (c, d) in &def.npth {
            cut.push(vec![disc(fp_point(f, *c), d.0 as f64 / 2.0 + clear.0 as f64)]);
        }
    }
    // Polygon Pour Cutouts of this layer (or Multi-Layer ones) stay empty; mechanical holes keep the pour clearance (as NPTH).
    for c in &pcb.pour_cutouts {
        if c.on_layer(pour.layer) && c.points.len() >= 3 {
            cut.push(vec![Polygon {
                outer: c.points.clone(),
                holes: vec![],
            }]);
        }
    }
    // Holes keep the pour clear by the pour clearance, or by their keep-out ring when that is wider.
    for h in &pcb.holes {
        cut.push(vec![hole_outline(h, clear.max(h.fab.keepout))]);
    }

    let free = g::difference(&area, &union_all(&cut));
    if free.is_empty() {
        return vec![];
    }
    let mut result = g::difference(&free, &union_all(&rings));
    let bridge = union_all(&bridges);
    if !bridge.is_empty() {
        result = g::union(&result, &g::intersection(&bridge, &free));
    }
    if let PourFill::Hatched { track, grid } = pour.fill_mode {
        result = hatch(&result, &pour.outline, track, grid);
    }

    // Islands are removed only when the net has copper on this layer to connect them to; a pour of
    // a net with no copper yet stays whole, so it shows its outline until the board is routed.
    let prune = own && pour.remove_islands && !connected.is_empty();
    let mut out = Vec::new();
    for island in result {
        let one: Shape = vec![island.clone()];
        if prune && !connected.iter().any(|c| g::distance(&one, c).0 == Nm::ZERO) {
            continue;
        }
        if g::area_mm2(&one) < pour.min_area_mm2 {
            continue;
        }
        out.push(PourPoly {
            outer: island.outer,
            holes: island.holes,
        });
    }
    out
}

/// The filled copper of pour `index` (outer rings and holes), given the pours filled before it.
/// The copper of those earlier pours is read from their `filled` lists, so run `fill_all` after
/// changing a pour to keep them current.
pub fn fill(pcb: &Pcb, index: usize) -> Vec<PourPoly> {
    fill_with(pcb, index, &earlier_copper(pcb, index))
}

/// Refills every pour in priority order (lower number first; later pours avoid earlier ones of
/// other nets). Stores the result in `Pour::filled`.
pub fn fill_all(pcb: &mut Pcb) {
    let mut order: Vec<usize> = (0..pcb.pours.len()).collect();
    order.sort_by_key(|&i| (pcb.pours[i].priority, i));
    for i in order {
        let filled = fill(pcb, i);
        pcb.pours[i].filled = filled;
    }
    remove_dead_islands(pcb);
}

/// Drops the islands of pours with `remove_dead` set that are dead copper (they touch no other copper
/// of their net). Dead islands touch nothing, so dropping them does not change the connectivity.
fn remove_dead_islands(pcb: &mut Pcb) {
    if !pcb.pours.iter().any(|p| p.remove_dead) {
        return;
    }
    let conn = crate::board::connectivity::analyze(pcb);
    let mut gone: Vec<(usize, usize)> = crate::board::conn_pours::dead_copper(pcb, &conn).into_iter().flat_map(|d| d.islands).collect();
    gone.sort_unstable();
    for (pi, ii) in gone.into_iter().rev() {
        if pcb.pours.get(pi).is_some_and(|p| p.remove_dead) && ii < pcb.pours[pi].filled.len() {
            pcb.pours[pi].filled.remove(ii);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Pt> {
        vec![mm(x0, y0), mm(x1, y0), mm(x1, y1), mm(x0, y1)]
    }

    /// An 80 x 60 mm board with square corners and three nets: GND (1), VCC (2), SIG (3).
    fn board() -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(60.0),
            corner: Nm::ZERO,
            ..Pcb::default()
        };
        for (id, name) in [(1, "GND"), (2, "VCC"), (3, "SIG")] {
            pcb.nets.push(Net {
                classes: vec![],
                id: NetId(id),
                name: name.into(),
                class: NetClass::DEFAULT.into(),
                color: None,
            });
        }
        pcb
    }

    const GND: NetId = NetId(1);
    const VCC: NetId = NetId(2);
    const SIG: NetId = NetId(3);

    fn pour(layer: Layer, net: NetId, outline: Vec<Pt>, priority: u32) -> Pour {
        Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "P".into(),
            layer,
            net,
            outline,
            priority,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        }
    }

    fn track(net: NetId, a: Pt, b: Pt) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![a, b],
            net,
        }
    }

    /// One pad (number "1", 1.5 mm square) of net `net` at (x, y), in a footprint "P".
    fn add_pad(pcb: &mut Pcb, x: f64, y: f64, net: NetId) {
        let def = FootprintDef {
            layers: Default::default(),
            name: "P".into(),
            description: String::new(),
            prefix: "P".into(),
            pads: vec![PadDef {
                number: "1".into(),
                pos: mm(0.0, 0.0),
                size: [Nm::from_mm(1.5), Nm::from_mm(1.5)],
                shape: PadShape::Rect,
                hole: Nm::ZERO,
                layers: PadLayers::Top,
                rot_deg: 0.0,
                paste: false,
                mask_expansion: Nm::ZERO,
                ..Default::default()
            }],
            graphics: vec![],
            courtyard: [mm(-1.0, -1.0), mm(1.0, 1.0)],
            npth: vec![],
            bodies: vec![],
            show_designator: false,
            ..Default::default()
        };
        pcb.fp_defs.entry("P".into()).or_insert(def);
        pcb.footprints.push(Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "P".into(),
            designator: format!("P{}", pcb.footprints.len() + 1),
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

    fn filled_shape(pcb: &Pcb, i: usize) -> Shape {
        poly_shape(&pcb.pours[i].filled)
    }

    fn assert_rel(got: f64, want: f64, rel: f64) {
        assert!((got - want).abs() <= want.abs() * rel, "got {got}, want {want} (rel {rel})");
    }

    /// Area of a whole-board GND pour on an empty board: the board less the 0.3 mm edge clearance.
    const EMPTY_BOARD_AREA: f64 = 79.4 * 59.4;

    #[test]
    fn rectangle_pour_on_empty_board_is_inside_the_edge_clearance() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        fill_all(&mut pcb);
        assert_eq!(pcb.pours[0].filled.len(), 1);
        assert!(pcb.pours[0].filled[0].holes.is_empty());
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA, 1e-6);
    }

    #[test]
    fn a_track_of_another_net_cuts_a_channel_of_width_w_plus_twice_the_clearance() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        pcb.tracks.push(track(SIG, mm(10.0, 30.0), mm(70.0, 30.0)));
        fill_all(&mut pcb);
        // Clearance 0.3 mm (PolygonClearance default) around a 0.25 mm track: the channel is 0.85 mm
        // wide with round ends of radius 0.425 mm, 60 mm long.
        let r = 0.125 + 0.3;
        let channel = 60.0 * 2.0 * r + std::f64::consts::PI * r * r;
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA - channel, 1e-3);
        // Nothing of the pour is left inside the channel.
        let channel_shape = g::item_shape(&pcb, BoardItem::TrackSeg { track: 0, seg: 0 }, Layer::Top);
        assert_eq!(g::area_mm2(&g::intersection(&channel_shape, &filled_shape(&pcb, 0))), 0.0);
    }

    #[test]
    fn same_net_pad_gets_four_spokes_and_direct_connection_gets_none() {
        let mut pcb = board();
        add_pad(&mut pcb, 40.0, 30.0, GND);
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        fill_all(&mut pcb);
        let pad = g::item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
        // The air-gap ring around the pad (0.25 mm) that the pour does not cover; the spokes split it.
        let ring = g::difference(&g::offset(&pad, Nm::from_mm(0.25)), &pad);
        let gaps = g::difference(&ring, &filled_shape(&pcb, 0));
        assert_eq!(gaps.len(), 4, "one gap per side of the pad, cut by four spokes");
        // The spokes reach the pad: the pour island touches it.
        assert_eq!(g::distance(&filled_shape(&pcb, 0), &pad).0, Nm::ZERO);

        pcb.rules.rules.iter_mut().for_each(|r| {
            if let RuleKind::PourConnect { thermal, .. } = &mut r.kind {
                *thermal = false;
            }
        });
        fill_all(&mut pcb);
        assert!(g::difference(&ring, &filled_shape(&pcb, 0)).is_empty(), "direct connection has no gap");
    }

    #[test]
    fn islands_without_a_same_net_pad_are_removed() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        // A signal track down the whole board splits the pour into a left and a right island.
        pcb.tracks.push(track(SIG, mm(40.0, -5.0), mm(40.0, 65.0)));
        fill_all(&mut pcb);
        assert_eq!(pcb.pours[0].filled.len(), 2, "no GND copper to connect to: the pour stays whole");

        // A GND pad on the left island: the right island has nothing of GND and goes.
        add_pad(&mut pcb, 20.0, 30.0, GND);
        fill_all(&mut pcb);
        assert_eq!(pcb.pours[0].filled.len(), 1);
        assert!(filled_area_mm2(&pcb.pours[0]) > 2000.0);

        // Without island removal both islands stay.
        pcb.pours[0].remove_islands = false;
        fill_all(&mut pcb);
        assert_eq!(pcb.pours[0].filled.len(), 2);

        // Islands below the minimum area go, connected or not.
        pcb.pours[0].min_area_mm2 = 1.0e4;
        fill_all(&mut pcb);
        assert!(pcb.pours[0].filled.is_empty());
    }

    #[test]
    fn lower_priority_fills_first_and_the_other_net_keeps_clear() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        pcb.pours.push(pour(Layer::Top, VCC, rect(0.0, 0.0, 80.0, 60.0), 1));
        fill_all(&mut pcb);
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA, 1e-6);
        assert!(pcb.pours[1].filled.is_empty(), "the GND pour took the whole board");

        pcb.pours[0].priority = 1;
        pcb.pours[1].priority = 0;
        fill_all(&mut pcb);
        assert!(pcb.pours[0].filled.is_empty());
        assert_rel(filled_area_mm2(&pcb.pours[1]), EMPTY_BOARD_AREA, 1e-6);

        // The same net does not cut itself: both pours fill the board.
        pcb.pours[0].net = VCC;
        fill_all(&mut pcb);
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA, 1e-6);
        assert_rel(filled_area_mm2(&pcb.pours[1]), EMPTY_BOARD_AREA, 1e-6);
    }

    #[test]
    fn pour_on_another_layer_does_not_block_this_one() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        pcb.pours.push(pour(Layer::Bottom, VCC, rect(0.0, 0.0, 80.0, 60.0), 1));
        fill_all(&mut pcb);
        assert_rel(filled_area_mm2(&pcb.pours[1]), EMPTY_BOARD_AREA, 1e-6);
    }

    #[test]
    fn filled_copper_is_an_item_on_its_layer_only() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        fill_all(&mut pcb);
        let on_top = g::item_shape(&pcb, BoardItem::Pour(0), Layer::Top);
        assert_rel(g::area_mm2(&on_top), EMPTY_BOARD_AREA, 1e-6);
        assert!(g::item_shape(&pcb, BoardItem::Pour(0), Layer::Bottom).is_empty());
    }

    #[test]
    fn a_polygon_cutout_in_the_middle_of_a_pour_has_no_copper() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        let square = rect(35.0, 25.0, 45.0, 35.0);
        pcb.pour_cutouts.push(PourCutout {
            locked: false,
            layer: Layer::Top,
            points: square.clone(),
        });
        fill_all(&mut pcb);
        let hole: Shape = vec![Polygon { outer: square, holes: vec![] }];
        assert_eq!(g::area_mm2(&g::intersection(&hole, &filled_shape(&pcb, 0))), 0.0, "no copper in the cutout");
        // The rest of the board is still filled: the cutout is taken out of the board area.
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA - 100.0, 1e-3);

        // A cutout on another layer does not touch this pour.
        pcb.pour_cutouts[0].layer = Layer::Bottom;
        fill_all(&mut pcb);
        assert_rel(filled_area_mm2(&pcb.pours[0]), EMPTY_BOARD_AREA, 1e-6);
    }

    #[test]
    fn a_multi_layer_cutout_clears_a_top_and_a_bottom_pour() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        pcb.pours.push(pour(Layer::Bottom, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        let square = rect(35.0, 25.0, 45.0, 35.0);
        pcb.pour_cutouts.push(PourCutout {
            locked: false,
            layer: Layer::MultiLayer,
            points: square.clone(),
        });
        fill_all(&mut pcb);
        let hole: Shape = vec![Polygon { outer: square, holes: vec![] }];
        for i in 0..2 {
            assert_eq!(
                g::area_mm2(&g::intersection(&hole, &filled_shape(&pcb, i))),
                0.0,
                "no copper in the cutout on pour {i}"
            );
            assert_rel(filled_area_mm2(&pcb.pours[i]), EMPTY_BOARD_AREA - 100.0, 1e-3);
        }
    }

    #[test]
    fn a_hole_keeps_the_pour_clear_of_it() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Round,
            fab: crate::model::HoleFab::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: mm(20.0, 20.0),
            diameter: Nm::from_mm(3.2),
        });
        fill_all(&mut pcb);
        let hole = disc(
            [Nm::from_mm(20.0).0 as f64, Nm::from_mm(20.0).0 as f64],
            Nm::from_mm(1.6).0 as f64 + Nm::from_mm(0.3).0 as f64,
        );
        assert_eq!(g::area_mm2(&g::intersection(&vec![hole], &filled_shape(&pcb, 0))), 0.0);
    }

    #[test]
    fn pours_round_trip_through_serde_and_old_boards_load_without_them() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 20.0, 20.0), 3));
        fill_all(&mut pcb);
        let text = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&text).unwrap();
        assert_eq!(back.pours, pcb.pours);
        assert!(!back.pours[0].filled.is_empty());

        let mut v = serde_json::to_value(board()).unwrap();
        v.as_object_mut().unwrap().remove("pours");
        let old: Pcb = serde_json::from_value(v).unwrap();
        assert!(old.pours.is_empty());
    }

    #[test]
    fn a_pour_on_a_board_with_no_shape_fills_nothing() {
        let mut pcb = Pcb {
            no_board: true,
            board_w: Nm::from_mm(80.0),
            board_h: Nm::from_mm(60.0),
            ..Pcb::default()
        };
        let corner = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.pours.push(Pour {
            locked: false,
            fill_mode: crate::model::PourFill::Solid,
            pad_connect: crate::model::PadConnect::Rule,
            name: "GND".into(),
            layer: Layer::Top,
            net: NetId::NONE,
            outline: vec![corner(0.0, 0.0), corner(10.0, 0.0), corner(10.0, 10.0), corner(0.0, 10.0)],
            priority: 0,
            remove_dead: false,
            remove_islands: true,
            min_area_mm2: 0.0,
            filled: vec![],
        });
        fill_all(&mut pcb);
        assert!(pcb.pours[0].filled.is_empty(), "no board, no copper");
    }

    /// A small probe square at (x, y) in mm, as a shape.
    fn probe(x: f64, y: f64) -> Shape {
        vec![Polygon {
            outer: rect(x - 0.01, y - 0.01, x + 0.01, y + 0.01),
            holes: vec![],
        }]
    }

    /// The air-gap ring around the pad at (40, 30) that the pour may not cover, less what the pour covers.
    fn pad_gaps(pcb: &Pcb) -> Shape {
        let pad = g::item_shape(pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
        let ring = g::difference(&g::offset(&pad, Nm::from_mm(0.25)), &pad);
        g::difference(&ring, &filled_shape(pcb, 0))
    }

    #[test]
    fn hatched_pour_keeps_a_grid_and_a_border() {
        let mut pcb = board();
        let mut p = pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0);
        p.fill_mode = crate::model::PourFill::Hatched {
            track: Nm::from_mm(1.0),
            grid: Nm::from_mm(5.0),
        };
        pcb.pours.push(p);
        fill_all(&mut pcb);
        // Bars 1 mm wide, 5 mm apart in both directions cover 1 - (4/5)^2 = 36 % of the board, plus the border.
        let area = filled_area_mm2(&pcb.pours[0]);
        assert!(area > 0.30 * EMPTY_BOARD_AREA && area < 0.42 * EMPTY_BOARD_AREA, "area {area}");
        let filled = filled_shape(&pcb, 0);
        assert_eq!(g::area_mm2(&g::intersection(&probe(12.5, 12.5), &filled)), 0.0, "middle of a gap is empty");
        assert!(g::area_mm2(&g::intersection(&probe(0.6, 30.0), &filled)) > 0.0, "the border is copper");
        assert!(g::area_mm2(&g::intersection(&probe(10.0, 30.0), &filled)) > 0.0, "a bar is copper");
    }

    #[test]
    fn no_fill_has_no_copper_and_does_not_block_other_pours() {
        let mut pcb = board();
        let mut p = pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0);
        p.fill_mode = crate::model::PourFill::None;
        pcb.pours.push(p);
        pcb.pours.push(pour(Layer::Top, VCC, rect(0.0, 0.0, 80.0, 60.0), 1));
        fill_all(&mut pcb);
        assert!(pcb.pours[0].filled.is_empty());
        assert_rel(filled_area_mm2(&pcb.pours[1]), EMPTY_BOARD_AREA, 1e-6);
    }

    #[test]
    fn no_connect_keeps_a_same_net_pad_clear_without_spokes() {
        let mut pcb = board();
        add_pad(&mut pcb, 40.0, 30.0, GND);
        let mut p = pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0);
        p.pad_connect = crate::model::PadConnect::NoConnect;
        pcb.pours.push(p);
        fill_all(&mut pcb);
        let pad = g::item_shape(&pcb, BoardItem::Pad { fp: 0, pad: 0 }, Layer::Top);
        let ring = g::difference(&g::offset(&pad, Nm::from_mm(0.3)), &pad);
        assert!(
            g::area_mm2(&g::intersection(&ring, &filled_shape(&pcb, 0))) < 1e-6,
            "clearance all round, no spokes"
        );
    }

    #[test]
    fn pour_connect_overrides_the_rule_and_the_object_overrides_the_pour() {
        use crate::model::PadConnect::{Direct, NoConnect, Relief};
        let mut pcb = board();
        add_pad(&mut pcb, 40.0, 30.0, GND);
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        // The rule is thermal (default): four spokes.
        fill_all(&mut pcb);
        assert_eq!(pad_gaps(&pcb).len(), 4);
        // The pour says Direct: no gap at all, although the rule is thermal.
        pcb.pours[0].pad_connect = Direct;
        fill_all(&mut pcb);
        assert!(g::area_mm2(&pad_gaps(&pcb)) < 1e-6);
        // The pad says Relief over the pour's Direct.
        pcb.footprints[0].pad_connect = vec![("1".into(), Relief)];
        fill_all(&mut pcb);
        assert_eq!(pad_gaps(&pcb).len(), 4);
        // The pad says Direct over the pour's Relief.
        pcb.footprints[0].pad_connect = vec![("1".into(), Direct)];
        pcb.pours[0].pad_connect = Relief;
        fill_all(&mut pcb);
        assert!(g::area_mm2(&pad_gaps(&pcb)) < 1e-6);
        // The pad says No Connect over everything: clearance, no spokes.
        pcb.footprints[0].pad_connect = vec![("1".into(), NoConnect)];
        fill_all(&mut pcb);
        assert_eq!(pad_gaps(&pcb).len(), 1, "a single clearance ring, cut by nothing");
    }

    #[test]
    fn a_via_joins_directly_unless_it_says_otherwise() {
        use crate::model::PadConnect::{NoConnect, Relief};
        let mut pcb = board();
        pcb.vias.push(Via {
            pos: mm(40.0, 30.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: GND,
            ..Via::default()
        });
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        let via_gaps = |pcb: &Pcb| {
            let via = g::item_shape(pcb, BoardItem::Via(0), Layer::Top);
            let ring = g::difference(&g::offset(&via, Nm::from_mm(0.25)), &via);
            g::difference(&ring, &filled_shape(pcb, 0))
        };
        fill_all(&mut pcb);
        assert!(g::area_mm2(&via_gaps(&pcb)) < 1e-6, "a via is direct under the rule");
        pcb.vias[0].connect = NoConnect;
        fill_all(&mut pcb);
        assert!(g::area_mm2(&via_gaps(&pcb)) > 0.1, "No Connect keeps the clearance");
        pcb.vias[0].connect = Relief;
        fill_all(&mut pcb);
        assert_eq!(via_gaps(&pcb).len(), 4, "Relief on the via gives four spokes");
    }

    #[test]
    fn a_hole_keepout_ring_is_cut_from_the_pour() {
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        let fab = crate::model::HoleFab {
            keepout: Nm::from_mm(1.0),
            ..Default::default()
        };
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Round,
            fab,
            net: NetId::NONE,
            locked: false,
            pos: mm(20.0, 20.0),
            diameter: Nm::from_mm(3.2),
        });
        fill_all(&mut pcb);
        // Hole radius 1.6 mm + keep-out 1.0 mm: 1.8 mm from the centre is cut, 2.8 mm is copper.
        assert_eq!(g::area_mm2(&g::intersection(&probe(21.8, 20.0), &filled_shape(&pcb, 0))), 0.0);
        assert!(g::area_mm2(&g::intersection(&probe(22.8, 20.0), &filled_shape(&pcb, 0))) > 0.0);
    }

    #[test]
    fn a_slot_is_cut_with_its_keepout_ring() {
        use crate::model::HoleShape::Slot;
        let mut pcb = board();
        pcb.pours.push(pour(Layer::Top, GND, rect(0.0, 0.0, 80.0, 60.0), 0));
        let fab = crate::model::HoleFab {
            keepout: Nm::from_mm(0.5),
            ..Default::default()
        };
        // 2 mm wide, 6 mm long, along x: the ends are 3 mm from the centre, the keep-out adds 0.5 mm.
        let shape = Slot {
            length: Nm::from_mm(6.0),
            rot_deg: 0.0,
        };
        pcb.holes.push(BoardHole {
            shape,
            fab,
            net: NetId::NONE,
            locked: false,
            pos: mm(20.0, 20.0),
            diameter: Nm::from_mm(2.0),
        });
        fill_all(&mut pcb);
        let filled = filled_shape(&pcb, 0);
        assert_eq!(g::area_mm2(&g::intersection(&probe(23.3, 20.0), &filled)), 0.0, "inside the end keep-out");
        assert!(g::area_mm2(&g::intersection(&probe(23.8, 20.0), &filled)) > 0.0, "beyond the end keep-out");
        assert_eq!(g::area_mm2(&g::intersection(&probe(20.0, 21.3), &filled)), 0.0, "inside the side keep-out");
        assert!(g::area_mm2(&g::intersection(&probe(20.0, 21.8), &filled)) > 0.0, "beyond the side keep-out");
    }
}
