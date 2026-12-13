//! Via stitching: a grid of vias of one net inside an area (or the whole board), kept
//! out of other nets' copper by the clearance rule.

use crate::board::geom2d::{self, Polygon, Shape};
use crate::board::shield::{self, Area, ShieldOpts};
use crate::model::{BoardItem, NetId, ObjectProps, Pcb, StitchArea, Via, ViaStack};
use crate::units::{Nm, Pt};

/// Polygon sides used for the discs of vias and holes (circumscribed, so the true disc is inside).
const DISC_SIDES: usize = 32;

/// Area below which a leftover sliver of a boolean operation is treated as nothing (mm²).
const SLIVER_MM2: f64 = 1e-6;

/// A copper or hole object that a stitching via must keep its distance from.
struct Obstacle {
    shape: Shape,
    /// Minimum distance from the via's disc to this object.
    clearance: Nm,
    bb: [f64; 4],
}

/// A disc of radius `r` (nm) around `c`, as a polygon that contains the true disc.
pub fn disc(c: [f64; 2], r: f64) -> Shape {
    let step = std::f64::consts::TAU / DISC_SIDES as f64;
    let rv = r / (std::f64::consts::PI / DISC_SIDES as f64).cos();
    let outer = (0..DISC_SIDES)
        .map(|k| {
            let a = step * k as f64;
            [Nm((c[0] + rv * a.cos()).round() as i64), Nm((c[1] + rv * a.sin()).round() as i64)]
        })
        .collect();
    vec![Polygon { outer, holes: vec![] }]
}

pub fn bbox(s: &Shape) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in s {
        for q in &p.outer {
            b[0] = b[0].min(q[0].0 as f64);
            b[1] = b[1].min(q[1].0 as f64);
            b[2] = b[2].max(q[0].0 as f64);
            b[3] = b[3].max(q[1].0 as f64);
        }
    }
    b
}

fn near(a: [f64; 4], b: [f64; 4], margin: f64) -> bool {
    a[0] - margin <= b[2] && b[0] - margin <= a[2] && a[1] - margin <= b[3] && b[1] - margin <= a[3]
}

pub fn net_of(pcb: &Pcb, item: BoardItem) -> NetId {
    match item {
        BoardItem::Pad { fp, pad } => {
            let Some(f) = pcb.footprints.get(fp) else {
                return NetId::NONE;
            };
            let Some(def) = pcb.def_of(f) else {
                return NetId::NONE;
            };
            def.pads.get(pad).map_or(NetId::NONE, |p| pcb.pad_net(f, &p.number))
        }
        BoardItem::TrackSeg { track, .. } => pcb.tracks.get(track).map_or(NetId::NONE, |t| t.net),
        BoardItem::Via(i) => pcb.vias.get(i).map_or(NetId::NONE, |v| v.net),
        BoardItem::Arc(i) => pcb.arcs.get(i).map_or(NetId::NONE, |a| a.net),
        BoardItem::Fill(i) => pcb.fills.get(i).map_or(NetId::NONE, |f| f.net),
        BoardItem::Region(i) => pcb.regions.get(i).map_or(NetId::NONE, |r| r.net),
        BoardItem::Pour(i) => pcb.pours.get(i).map_or(NetId::NONE, |p| p.net),
        _ => NetId::NONE,
    }
}

/// A drilled hole of the board, as a stitching via must keep clear of it.
pub struct HoleGeom {
    /// Centre (board nm).
    pub centre: [f64; 2],
    /// The drill: a disc, or a stadium for a slot.
    pub shape: Shape,
    /// Ring around the hole where no copper may be (a mechanical hole's keep-out); zero for none.
    pub keepout: Nm,
    /// The via this hole is the drill of (index into `Pcb::vias`).
    pub via: Option<usize>,
}

/// A stadium from `a` to `b` (end centres, footprint or board frame) of radius `r`.
fn capsule_shape(a: [f64; 2], b: [f64; 2], r: f64) -> Shape {
    geom2d::poly(geom2d::capsule(a, b, r))
}

/// Every hole of the board: vias, the drills of through-hole pads (round or slotted, at the pad's position, not at
/// the centre of its copper), the non-plated holes of footprints and the board's mechanical holes (`Pcb::holes`,
/// round or slotted, with their keep-out ring).
pub fn holes(pcb: &Pcb) -> Vec<HoleGeom> {
    let mut out = Vec::new();
    for (i, v) in pcb.vias.iter().enumerate() {
        if v.hole.0 > 0 {
            let c = geom2d::v(v.pos);
            out.push(HoleGeom {
                centre: c,
                shape: disc(c, v.hole.0 as f64 / 2.0),
                keepout: Nm::ZERO,
                via: Some(i),
            });
        }
    }
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            if pad.hole.0 <= 0 {
                continue;
            }
            let at = geom2d::v(pad.pos);
            let c = geom2d::place(f, at);
            let w = pad.hole.0 as f64;
            let shape = if pad.slot.0 as f64 > w {
                // The slot's end centres in the footprint frame, placed like the pad.
                let d = geom2d::rot([(pad.slot.0 as f64 - w) / 2.0, 0.0], pad.rot_deg + pad.hole_rot_deg);
                capsule_shape(
                    geom2d::place(f, [at[0] - d[0], at[1] - d[1]]),
                    geom2d::place(f, [at[0] + d[0], at[1] + d[1]]),
                    w / 2.0,
                )
            } else {
                disc(c, w / 2.0)
            };
            out.push(HoleGeom {
                centre: c,
                shape,
                keepout: Nm::ZERO,
                via: None,
            });
        }
        for (pos, dia) in &def.npth {
            if dia.0 > 0 {
                let c = geom2d::place(f, geom2d::v(*pos));
                out.push(HoleGeom {
                    centre: c,
                    shape: disc(c, dia.0 as f64 / 2.0),
                    keepout: Nm::ZERO,
                    via: None,
                });
            }
        }
    }
    for h in &pcb.holes {
        if h.diameter.0 <= 0 {
            continue;
        }
        let c = geom2d::v(h.pos);
        let w = h.diameter.0 as f64;
        let shape = match h.shape {
            crate::model::HoleShape::Slot { length, rot_deg } if length.0 as f64 > w => {
                let d = geom2d::rot([(length.0 as f64 - w) / 2.0, 0.0], rot_deg);
                capsule_shape([c[0] - d[0], c[1] - d[1]], [c[0] + d[0], c[1] + d[1]], w / 2.0)
            }
            _ => disc(c, w / 2.0),
        };
        out.push(HoleGeom {
            centre: c,
            shape,
            keepout: h.fab.keepout,
            via: None,
        });
    }
    out
}

/// Places a grid of vias of `net` (pitch `pitch`, diameter `via_dia`, drill `via_hole`) over `area`
/// (a polygon in board coordinates) or the whole board when `area` is `None`, inset by the board
/// outline clearance. A via is placed only where its whole disc lies in the area and keeps the
/// clearance rule from other nets' copper and from every hole. Returns how many were placed.
pub fn stitch(pcb: &mut Pcb, net: NetId, area: Option<Vec<Pt>>, pitch: Nm, via_dia: Nm, via_hole: Nm) -> usize {
    if pitch.0 <= 0 || via_dia.0 <= 0 || net.is_none() || pcb.net(net).is_none() {
        return 0;
    }
    let edge = pcb.rules.board_outline_clearance(&ObjectProps::default());
    let board = geom2d::board_shape(pcb);
    if board.is_empty() {
        return 0;
    }
    let mut allowed = geom2d::offset(&board, Nm(-edge.0));
    if let Some(ring) = area.filter(|r| r.len() >= 3) {
        allowed = geom2d::intersection(&allowed, &vec![Polygon { outer: ring, holes: vec![] }]);
    }
    if allowed.is_empty() {
        return 0;
    }
    let ab = bbox(&allowed);

    // Obstacles: copper of other nets on every copper layer, and every hole.
    let (name, classes) = {
        let n = pcb.net(net).expect("checked above");
        (n.name.clone(), n.all_classes().map(str::to_string).collect())
    };
    let via_props = ObjectProps {
        net: Some(name),
        net_classes: classes,
        layer: None,
        ..Default::default()
    };
    let copper = pcb.stackup.copper_layers();
    let mut obstacles: Vec<Obstacle> = Vec::new();
    for item in geom2d::all_items(pcb) {
        if net_of(pcb, item) == net {
            continue;
        }
        let mut shape: Shape = Vec::new();
        for &layer in &copper {
            shape.extend(geom2d::item_shape(pcb, item, layer));
        }
        if shape.is_empty() {
            continue;
        }
        let clearance = pcb.rules.clearance(&via_props, &pcb.item_props(item));
        let bb = bbox(&shape);
        obstacles.push(Obstacle { shape, clearance, bb });
    }
    let hole_clearance = pcb.rules.clearance(&via_props, &ObjectProps::default());
    for h in holes(pcb) {
        let bb = bbox(&h.shape);
        obstacles.push(Obstacle {
            shape: h.shape,
            clearance: Nm(hole_clearance.0.max(h.keepout.0)),
            bb,
        });
    }
    let max_clearance = obstacles.iter().map(|o| o.clearance.0).max().unwrap_or(0) as f64;
    // Stitching vias are through holes: the stackup must define the through span.
    let (span_from, span_to) = crate::board::hdi::through_span(&pcb.stackup);
    if !crate::board::hdi::is_defined_span(&pcb.stackup, span_from, span_to) {
        return 0;
    }

    // Grid aligned to the board origin, one via per node that fits.
    let r = via_dia.0 as f64 / 2.0;
    let p = pitch.0;
    let mut placed: Vec<[f64; 2]> = Vec::new();
    let mut count = 0;
    let x0 = (ab[0] / p as f64).floor() as i64;
    let x1 = (ab[2] / p as f64).ceil() as i64;
    let y0 = (ab[1] / p as f64).floor() as i64;
    let y1 = (ab[3] / p as f64).ceil() as i64;
    for iy in y0..=y1 {
        for ix in x0..=x1 {
            let c = [(ix * p) as f64, (iy * p) as f64];
            let bb_c = [c[0] - r, c[1] - r, c[0] + r, c[1] + r];
            if bb_c[0] < ab[0] || bb_c[1] < ab[1] || bb_c[2] > ab[2] || bb_c[3] > ab[3] {
                continue;
            }
            let d = disc(c, r);
            if geom2d::area_mm2(&geom2d::difference(&d, &allowed)) > SLIVER_MM2 {
                continue;
            }
            // Keep off the vias placed so far (no overlapping copper).
            if placed.iter().any(|q| (q[0] - c[0]).hypot(q[1] - c[1]) < 2.0 * r) {
                continue;
            }
            let mut ok = true;
            for o in &obstacles {
                if !near(bb_c, o.bb, max_clearance) {
                    continue;
                }
                let (dist, _, _) = geom2d::distance(&d, &o.shape);
                if dist.0 < o.clearance.0 {
                    ok = false;
                    break;
                }
            }
            if !ok {
                continue;
            }
            pcb.vias.push(Via {
                pos: [Nm(c[0].round() as i64), Nm(c[1].round() as i64)],
                dia: via_dia,
                hole: via_hole,
                net,
                from: span_from,
                to: span_to,
                ..Default::default()
            });
            placed.push(c);
            count += 1;
        }
    }
    count
}

// ---------------------------------------------------------------- stitching areas

/// What making the vias of a stitching area gave.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AreaReport {
    pub placed: usize,
    /// Grid positions refused by the clearances, the boundary or the board edge.
    pub rejected: usize,
}

/// The outline of the board as one polygon (board nm): what an area made without Constrain Area holds.
pub fn board_polygon(pcb: &Pcb) -> Vec<Pt> {
    geom2d::board_shape(pcb)
        .into_iter()
        .max_by_key(|p| p.outer.len())
        .map(|p| p.outer)
        .unwrap_or_default()
}

/// The largest pad diameter of an area's via style (what the clearances are kept from).
fn widest_pad(a: &StitchArea) -> Nm {
    match &a.stack {
        ViaStack::Simple => a.dia,
        ViaStack::TopMidBottom { top, mid, bottom } => a.dia.max(*top).max(*mid).max(*bottom),
        ViaStack::Full(list) => list.iter().map(|(_, d)| *d).fold(a.dia, Nm::max),
    }
}

/// The placement options of an area's vias.
fn area_opts(a: &StitchArea) -> ShieldOpts {
    ShieldOpts {
        shield: a.net,
        pitch: a.grid,
        via_dia: widest_pad(a),
        via_hole: a.hole,
        require_plane: false,
        gap: None,
        width: None,
        min_clear: Some(a.clearance),
    }
}

/// The keep-away zones of stitching area `idx` (`shield::keepaway`): the band along its outline and the zones round
/// the objects inside it where its vias' copper may not go. Its own vias are left out (they are what is placed).
/// None when the area cannot be stitched (no net, a bad size).
pub fn keepaway_of(pcb: &Pcb, idx: usize) -> Option<(Shape, Shape)> {
    let a = pcb.stitch_areas.get(idx)?;
    let mut board = pcb.clone();
    board.vias.retain(|v| v.stitch_area != Some(a.id));
    shield::keepaway(&board, &area_opts(a), &a.outline, a.boundary_clearance).ok()
}

/// Most lattice nodes an area may have (a finer grid is refused).
const MAX_NODES: usize = 1_000_000;

/// The point of the outline's bounding box the lattice of `a` is anchored to (its anchor, top left when "Anchor
/// pattern to" is off), plus the offset: a lattice node sits there. Board nm; the board's y axis points down.
pub fn lattice_origin(a: &StitchArea) -> [f64; 2] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for q in &a.outline {
        let (x, y) = (q[0].0 as f64, q[1].0 as f64);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    if a.outline.is_empty() {
        b = [0.0; 4];
    }
    let u = a.anchor.unwrap_or(crate::model::Anchor::TopLeft).unit();
    let pick = |lo: f64, hi: f64, k: f64| (lo + hi) / 2.0 + k * (hi - lo) / 2.0;
    [pick(b[0], b[2], u[0]) + a.offset[0].0 as f64, pick(b[1], b[3], u[1]) + a.offset[1].0 as f64]
}

/// The nodes of the via lattice of `a` over its outline's bounding box, row by row from the top: rows one Grid apart,
/// columns one Grid apart, every other row shifted by half a Grid with Stagger; one node on `lattice_origin`.
pub fn lattice(a: &StitchArea) -> Result<Vec<[f64; 2]>, String> {
    let p = a.grid.0 as f64;
    if p <= 0.0 || a.outline.len() < 3 {
        return Err("The grid must be above zero and the area needs three corners".into());
    }
    let o = lattice_origin(a);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for q in &a.outline {
        for k in 0..2 {
            lo[k] = lo[k].min(q[k].0 as f64);
            hi[k] = hi[k].max(q[k].0 as f64);
        }
    }
    let (y0, y1) = (((lo[1] - o[1]) / p).floor() as i64, ((hi[1] - o[1]) / p).ceil() as i64);
    let cols = ((hi[0] - lo[0]) / p).ceil() + 2.0;
    if (y1 - y0 + 1) as f64 * cols > MAX_NODES as f64 {
        return Err("The grid is too fine for this area".into());
    }
    let mut out = Vec::new();
    for j in y0..=y1 {
        let shift = if a.stagger && j.rem_euclid(2) == 1 { p / 2.0 } else { 0.0 };
        let (x0, x1) = (((lo[0] - o[0] - shift) / p).floor() as i64, ((hi[0] - o[0] - shift) / p).ceil() as i64);
        for i in x0..=x1 {
            out.push([o[0] + shift + i as f64 * p, o[1] + j as f64 * p]);
        }
    }
    Ok(out)
}

/// Makes the vias of stitching area `idx` again: its vias are taken off, then a via goes on each node of its lattice
/// (`lattice`: Grid, Stagger, anchor and Offset) that lies `boundary_clearance` inside its outline, inside the board, and keeps its
/// clearance (`StitchArea::clearance`, or the clearance rule when larger) from every track, pad, via, hole and
/// copper of other nets. The new vias name the area, take its via style, drill pair, tenting and lock. When the
/// grid cannot be made (no net, a bad size) the old vias are put back and the error is returned.
pub fn regenerate(pcb: &mut Pcb, idx: usize) -> Result<AreaReport, String> {
    let a = pcb.stitch_areas.get(idx).cloned().ok_or("No such stitching area")?;
    if a.whole_board {
        let outline = board_polygon(pcb);
        if outline.len() >= 3 {
            pcb.stitch_areas[idx].outline = outline;
        }
    }
    let a = pcb.stitch_areas[idx].clone();
    let before = pcb.vias.clone();
    pcb.vias.retain(|v| v.stitch_area != Some(a.id));
    let opts = area_opts(&a);
    let start = pcb.vias.len();
    let res = lattice(&a).and_then(|pts| shield::stitch_at(pcb, &opts, &Area::Outline(a.outline.clone()), a.boundary_clearance, &pts));
    match res {
        Ok(rep) => {
            for v in &mut pcb.vias[start..] {
                v.stitch_area = Some(a.id);
                v.dia = a.dia;
                v.stack = a.stack.clone();
                v.from = a.from;
                v.to = a.to;
                v.template = a.template.clone();
                v.tented = a.tented;
                v.locked = a.locked;
            }
            Ok(AreaReport {
                placed: rep.vias.len(),
                rejected: rep.rejected,
            })
        }
        Err(e) => {
            pcb.vias = before;
            Err(e)
        }
    }
}

/// Adds a stitching area (its id is set here) and makes its vias. Returns its index and the report; on an error
/// the board is left as it was.
pub fn add_area(pcb: &mut Pcb, mut area: StitchArea) -> Result<(usize, AreaReport), String> {
    area.id = pcb.next_stitch_id();
    if area.whole_board && area.outline.len() < 3 {
        area.outline = board_polygon(pcb);
    }
    if area.outline.len() < 3 {
        return Err("The stitching area needs at least three corners".into());
    }
    pcb.stitch_areas.push(area);
    let idx = pcb.stitch_areas.len() - 1;
    match regenerate(pcb, idx) {
        Ok(rep) => Ok((idx, rep)),
        Err(e) => {
            pcb.stitch_areas.pop();
            Err(e)
        }
    }
}

/// Removes stitching area `idx` and its vias. Returns how many vias went.
pub fn remove_area(pcb: &mut Pcb, idx: usize) -> usize {
    let Some(a) = pcb.stitch_areas.get(idx) else { return 0 };
    let id = a.id;
    let n = pcb.vias.len();
    pcb.vias.retain(|v| v.stitch_area != Some(id));
    pcb.stitch_areas.remove(idx);
    n - pcb.vias.len()
}

/// Moves stitching area `idx` by `d` with its vias and its grid (the pattern stays as it is; an area that was the
/// whole board becomes an area of its own). False when it is locked, missing or `d` is zero.
pub fn translate_area(pcb: &mut Pcb, idx: usize, d: Pt) -> bool {
    let Some(a) = pcb.stitch_areas.get_mut(idx) else { return false };
    if a.locked || d == [Nm::ZERO; 2] {
        return false;
    }
    let add = |p: &mut Pt| {
        p[0] += d[0];
        p[1] += d[1];
    };
    // The offset is taken from the anchor point of the outline's box, which moves with the outline.
    a.outline.iter_mut().for_each(add);
    a.whole_board = false;
    let id = a.id;
    for v in pcb.vias.iter_mut().filter(|v| v.stitch_area == Some(id)) {
        add(&mut v.pos);
    }
    true
}

/// Index of the stitching area a via belongs to.
pub fn area_of_via(pcb: &Pcb, via: usize) -> Option<usize> {
    pcb.vias.get(via)?.stitch_area.and_then(|id| pcb.stitch_area_index(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn square(x: f64, y: f64, s: f64) -> Vec<Pt> {
        vec![mm(x, y), mm(x + s, y), mm(x + s, y + s), mm(x, y + s)]
    }

    /// Board with two nets; the 10 mm square area at (20, 20) lies well inside the 80 x 60 board.
    fn board() -> (Pcb, NetId, NetId) {
        let mut pcb = Pcb::default();
        let gnd = pcb.add_net("GND", "Default");
        let sig = pcb.add_net("SIG", "Default");
        (pcb, gnd, sig)
    }

    #[test]
    fn empty_area_gets_a_grid_of_vias() {
        let (mut pcb, gnd, _) = board();
        // Centres at 22, 24, 26, 28 mm on each axis: the 0.4 mm radius must stay inside 20..30.
        let n = stitch(
            &mut pcb,
            gnd,
            Some(square(20.0, 20.0, 10.0)),
            Nm::from_mm(2.0),
            Nm::from_mm(0.8),
            Nm::from_mm(0.4),
        );
        assert_eq!(n, 16);
        assert_eq!(pcb.vias.len(), 16);
        assert!(pcb.vias.iter().all(|v| v.net == gnd && v.dia == Nm::from_mm(0.8) && v.hole == Nm::from_mm(0.4)));
    }

    #[test]
    fn whole_board_stitching_stays_off_the_edge() {
        let (mut pcb, gnd, _) = board();
        let n = stitch(&mut pcb, gnd, None, Nm::from_mm(10.0), Nm::from_mm(0.8), Nm::from_mm(0.4));
        // Grid 0, 10, ..., 80 by 0, 10, ..., 60; the board edge (and its clearance) drops the border.
        assert!(n > 0);
        for v in &pcb.vias {
            assert!(
                v.pos[0].mm64() > 0.5 && v.pos[0].mm64() < 79.5 && v.pos[1].mm64() > 0.5 && v.pos[1].mm64() < 59.5,
                "{:?}",
                v.pos
            );
        }
    }

    #[test]
    fn no_via_over_another_net_track() {
        let (mut pcb, gnd, sig) = board();
        // SIG track across the area at y = 24 mm.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![mm(15.0, 24.0), mm(35.0, 24.0)],
            net: sig,
        });
        let n = stitch(
            &mut pcb,
            gnd,
            Some(square(20.0, 20.0, 10.0)),
            Nm::from_mm(2.0),
            Nm::from_mm(0.8),
            Nm::from_mm(0.4),
        );
        assert_eq!(n, 12);
        assert!(pcb.vias.iter().all(|v| (v.pos[1].mm64() - 24.0).abs() > 0.1));
    }

    #[test]
    fn no_via_in_a_pad_of_another_net() {
        let (mut pcb, gnd, sig) = board();
        pcb.vias.push(Via {
            pos: mm(24.0, 24.0),
            dia: Nm::from_mm(1.0),
            hole: Nm::from_mm(0.5),
            net: sig,
            ..Default::default()
        });
        let n = stitch(
            &mut pcb,
            gnd,
            Some(square(20.0, 20.0, 10.0)),
            Nm::from_mm(2.0),
            Nm::from_mm(0.8),
            Nm::from_mm(0.4),
        );
        // The other-net via's copper (radius 0.5) and the clearance 0.2 block the centre at 24/24.
        assert_eq!(n, 15);
        assert!(pcb.vias.iter().all(|v| !(v.net == gnd && v.pos == mm(24.0, 24.0))));
    }

    #[test]
    fn unknown_net_or_bad_pitch_places_nothing() {
        let (mut pcb, _, _) = board();
        assert_eq!(stitch(&mut pcb, NetId(99), None, Nm::from_mm(2.0), Nm::from_mm(0.8), Nm::from_mm(0.4)), 0);
        let gnd = NetId(1);
        assert_eq!(stitch(&mut pcb, gnd, None, Nm::ZERO, Nm::from_mm(0.8), Nm::from_mm(0.4)), 0);
        assert!(pcb.vias.is_empty());
    }

    // ------------------------------------------------------------ stitching areas

    /// Distance (nm) from `p` to segment a-b.
    fn seg_d(p: [f64; 2], a: Pt, b: Pt) -> f64 {
        let (a, b) = ([a[0].0 as f64, a[1].0 as f64], [b[0].0 as f64, b[1].0 as f64]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l2 = dx * dx + dy * dy;
        let t = if l2 > 0.0 {
            (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dy * t)
    }

    fn ring_d(p: [f64; 2], ring: &[Pt]) -> f64 {
        (0..ring.len()).map(|k| seg_d(p, ring[k], ring[(k + 1) % ring.len()])).fold(f64::MAX, f64::min)
    }

    fn inside(p: [f64; 2], ring: &[Pt]) -> bool {
        let mut c = false;
        let n = ring.len();
        for k in 0..n {
            let (a, b) = (ring[k], ring[(k + n - 1) % n]);
            let (ax, ay, bx, by) = (a[0].0 as f64, a[1].0 as f64, b[0].0 as f64, b[1].0 as f64);
            if (ay > p[1]) != (by > p[1]) && p[0] < (bx - ax) * (p[1] - ay) / (by - ay) + ax {
                c = !c;
            }
        }
        c
    }

    /// A board cut away from the origin (x 0..80, y 20..60 mm), GND and SIG, a SIG track and a GND pad-like via
    /// inside the area, and a pentagon area (not a box) with a 0.3 mm boundary clearance.
    fn area_board() -> (Pcb, NetId, NetId, StitchArea) {
        let (mut pcb, gnd, sig) = board();
        pcb.set_outline(vec![mm(0.0, 20.0), mm(80.0, 20.0), mm(80.0, 60.0), mm(0.0, 60.0)]).unwrap();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.3),
            points: vec![mm(15.0, 40.0), mm(45.0, 40.0)],
            net: sig,
        });
        // A hand-placed GND via (same net): the stitching keeps the clearance from it too.
        pcb.vias.push(Via {
            pos: mm(30.0, 33.0),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: gnd,
            ..Default::default()
        });
        let area = StitchArea {
            outline: vec![mm(20.0, 28.0), mm(40.0, 28.0), mm(44.0, 40.0), mm(30.0, 52.0), mm(16.0, 40.0)],
            net: gnd,
            grid: Nm::from_mm(1.5),
            offset: mm(0.25, 0.4),
            stagger: true,
            clearance: Nm::from_mm(0.5),
            boundary_clearance: Nm::from_mm(0.3),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            ..Default::default()
        };
        (pcb, gnd, sig, area)
    }

    #[test]
    fn area_vias_keep_grid_stagger_offset_boundary_and_clearance() {
        let (mut pcb, gnd, _, area) = area_board();
        let ring = area.outline.clone();
        let (idx, rep) = add_area(&mut pcb, area).unwrap();
        let a = pcb.stitch_areas[idx].clone();
        assert_eq!(a.id, 1);
        let members: Vec<Via> = pcb.vias.iter().filter(|v| v.stitch_area == Some(a.id)).cloned().collect();
        assert_eq!(members.len(), rep.placed);
        assert!(rep.placed > 30, "placed {}", rep.placed);
        assert!(rep.rejected > 0, "the track, the via and the boundary refuse some nodes");
        let (p, dy) = (1.5e6, 1.5e6);
        let r = 0.3e6;
        // The lattice starts at the top-left corner of the outline's box (16, 28) plus the offset (0.25, 0.4).
        let (ox, oy) = (16.25e6, 28.4e6);
        for v in &members {
            let c = [v.pos[0].0 as f64, v.pos[1].0 as f64];
            assert_eq!(v.net, gnd);
            assert_eq!((v.dia, v.hole), (Nm::from_mm(0.6), Nm::from_mm(0.3)));
            // Grid: rows on origin + k * Grid; columns on origin (+ half a Grid on odd rows) + k * Grid.
            let row = ((c[1] - oy) / dy).round();
            assert!((c[1] - oy - row * dy).abs() < 2.0, "row of {c:?}");
            let shift = if (row as i64).rem_euclid(2) == 1 { p / 2.0 } else { 0.0 };
            let col = (c[0] - ox - shift) / p;
            assert!((col - col.round()).abs() * p < 2.0, "column of {c:?}");
            // Inside the area and the boundary clearance away from its outline.
            assert!(inside(c, &ring), "{c:?} outside the area");
            assert!(ring_d(c, &ring) >= r + 0.3e6 - 10.0, "{c:?} too near the boundary: {}", ring_d(c, &ring));
            // The 0.5 mm clearance from the SIG track (0.15 mm half width) and the hand-placed GND via (0.4 mm radius).
            assert!(
                seg_d(c, mm(15.0, 40.0), mm(45.0, 40.0)) >= r + 0.15e6 + 0.5e6 - 10.0,
                "{c:?} too near the track"
            );
            assert!((c[0] - 30e6).hypot(c[1] - 33e6) >= r + 0.4e6 + 0.5e6 - 10.0, "{c:?} too near the GND via");
        }
        // Neighbours keep the clearance between their pads.
        for (i, a) in members.iter().enumerate() {
            for b in &members[i + 1..] {
                let d = ((a.pos[0].0 - b.pos[0].0) as f64).hypot((a.pos[1].0 - b.pos[1].0) as f64);
                assert!(d >= 2.0 * r + 0.5e6 - 10.0, "{:?} and {:?} are {d} nm apart", a.pos, b.pos);
            }
        }
        // DRC agrees: no clearance error.
        let errs: Vec<String> = crate::drc::run(
            &pcb,
            &crate::drc::DrcOptions {
                only: vec!["Clearance".into()],
                max: 0,
            },
        )
        .into_iter()
        .map(|v| v.message)
        .collect();
        assert!(errs.is_empty(), "{errs:?}");
    }

    /// The keep-away zones: the boundary band inside the outline, the clearance round the SIG track and the hand-placed
    /// GND via (grown by the area's clearance), nothing round the area's own vias, and no via centre in a zone.
    #[test]
    fn keepaway_zones_are_the_band_and_the_grown_objects() {
        let (mut pcb, _, _, area) = area_board();
        let (i, _) = add_area(&mut pcb, area).unwrap();
        let (band, zones) = keepaway_of(&pcb, i).expect("zones");
        let at = |s: &Shape, x: f64, y: f64| geom2d::shape_contains(s, mm(x, y));
        // The band: 0.3 mm inside the outline (the edge from (20, 28) to (40, 28)), not 0.5 mm in.
        assert!(at(&band, 30.0, 28.2) && !at(&band, 30.0, 28.5) && !at(&band, 30.0, 27.9));
        // The track at y = 40 (half width 0.15) grown by 0.5 mm: 0.6 mm off its axis is in, 0.7 mm is out.
        assert!(at(&zones, 30.0, 40.6) && !at(&zones, 30.0, 40.7));
        // The hand-placed via (radius 0.4) at (30, 33): 0.85 mm off its centre is in, 1.0 mm is out.
        assert!(at(&zones, 30.85, 33.0) && !at(&zones, 31.0, 33.0));
        // The area's own vias make no zone; no via copper reaches into a zone.
        let id = pcb.stitch_areas[i].id;
        for &k in &pcb.stitch_vias(id) {
            let c = pcb.vias[k].pos;
            assert!(!at(&zones, c[0].mm64(), c[1].mm64()) && !at(&band, c[0].mm64(), c[1].mm64()), "{c:?}");
        }
        assert!(!zones.is_empty() && geom2d::area_mm2(&zones) < 40.0, "{}", geom2d::area_mm2(&zones));
    }

    /// Every via of an area stands on a node of its lattice (no via is moved off it), for each anchor and with Stagger.
    #[test]
    fn pattern_points_are_on_the_lattice() {
        use crate::model::Anchor;
        for anchor in [None, Some(Anchor::Centre), Some(Anchor::BottomRight), Some(Anchor::TopCentre)] {
            for stagger in [false, true] {
                let (mut pcb, _, _, mut area) = area_board();
                area.anchor = anchor;
                area.stagger = stagger;
                let (i, rep) = add_area(&mut pcb, area).unwrap();
                let a = pcb.stitch_areas[i].clone();
                let nodes = lattice(&a).unwrap();
                let o = lattice_origin(&a);
                assert!(
                    nodes.iter().any(|n| (n[0] - o[0]).abs() < 1.0 && (n[1] - o[1]).abs() < 1.0),
                    "a node on the anchor"
                );
                let vias: Vec<[f64; 2]> = pcb.stitch_vias(a.id).iter().map(|&k| geom2d::v(pcb.vias[k].pos)).collect();
                assert_eq!(vias.len(), rep.placed);
                assert!(rep.placed > 30 && rep.rejected > 0, "{rep:?}");
                assert_eq!(rep.placed + rep.rejected, nodes.len(), "each node is kept or dropped once");
                let p = a.grid.0 as f64;
                for v in &vias {
                    assert!(
                        nodes.iter().any(|n| (n[0] - v[0]).abs() <= 1.0 && (n[1] - v[1]).abs() <= 1.0),
                        "{v:?} is off the lattice"
                    );
                    let row = ((v[1] - o[1]) / p).round();
                    assert!((v[1] - o[1] - row * p).abs() <= 1.0);
                    let shift = if stagger && (row as i64).rem_euclid(2) == 1 { p / 2.0 } else { 0.0 };
                    let col = (v[0] - o[0] - shift) / p;
                    assert!((col - col.round()).abs() * p <= 1.0, "{v:?} column, anchor {anchor:?} stagger {stagger}");
                }
            }
        }
    }

    /// With the anchor in the centre, an empty symmetric area gets a pattern symmetric about the centre (both axes).
    #[test]
    fn centre_anchor_is_symmetric_on_a_symmetric_empty_area() {
        let (mut pcb, gnd, _) = board();
        let area = StitchArea {
            outline: square(20.0, 20.0, 10.3),
            net: gnd,
            grid: Nm::from_mm(1.0),
            stagger: false,
            anchor: Some(crate::model::Anchor::Centre),
            boundary_clearance: Nm::from_mm(0.2),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            ..Default::default()
        };
        let (i, rep) = add_area(&mut pcb, area.clone()).unwrap();
        let id = pcb.stitch_areas[i].id;
        let c = 25.15e6;
        let vias: Vec<[f64; 2]> = pcb.stitch_vias(id).iter().map(|&k| geom2d::v(pcb.vias[k].pos)).collect();
        // Nodes at the centre and +-1..4 mm: 4.6 mm of room each side for the 0.3 mm radius plus 0.2 mm.
        assert_eq!(rep.placed, 81);
        for v in &vias {
            for m in [[2.0 * c - v[0], v[1]], [v[0], 2.0 * c - v[1]]] {
                assert!(
                    vias.iter().any(|w| (w[0] - m[0]).abs() <= 1.0 && (w[1] - m[1]).abs() <= 1.0),
                    "no mirror of {v:?}"
                );
            }
        }
        assert!(vias.iter().any(|v| (v[0] - c).abs() <= 1.0 && (v[1] - c).abs() <= 1.0), "a via on the centre");
        // Top-left (the default) starts at the corner instead: no via on the centre (it is 5.15 mm from the corner).
        let mut tl = area;
        tl.anchor = None;
        remove_area(&mut pcb, i);
        let (j, _) = add_area(&mut pcb, tl).unwrap();
        let id = pcb.stitch_areas[j].id;
        assert!(pcb.stitch_vias(id).iter().all(|&k| (geom2d::v(pcb.vias[k].pos)[0] - c).abs() > 1.0));
    }

    /// Mounting holes (round and slotted), a footprint's NPTH and a hand-placed via of the stitching net: every
    /// stitching via keeps the clearance from each drill with its copper and the hole-to-hole gap with its own drill.
    #[test]
    fn area_vias_keep_clear_of_every_hole() {
        use crate::model::{BoardHole, HoleFab, HoleShape};
        let (mut pcb, gnd, _) = board();
        pcb.holes.push(BoardHole {
            pos: mm(30.0, 30.0),
            diameter: Nm::from_mm(3.2),
            shape: HoleShape::Round,
            fab: HoleFab::default(),
            net: NetId::NONE,
            locked: false,
        });
        pcb.holes.push(BoardHole {
            pos: mm(24.0, 36.0),
            diameter: Nm::from_mm(1.0),
            shape: HoleShape::Slot {
                length: Nm::from_mm(3.0),
                rot_deg: 0.0,
            },
            fab: HoleFab {
                keepout: Nm::from_mm(0.6),
                ..Default::default()
            },
            net: NetId::NONE,
            locked: false,
        });
        pcb.vias.push(Via {
            pos: mm(35.3, 24.3),
            dia: Nm::from_mm(0.5),
            hole: Nm::from_mm(0.4),
            net: gnd,
            ..Default::default()
        });
        let area = StitchArea {
            outline: square(20.0, 20.0, 20.0),
            net: gnd,
            grid: Nm::from_mm(0.8),
            stagger: false,
            clearance: Nm::from_mm(0.05),
            dia: Nm::from_mm(0.45),
            hole: Nm::from_mm(0.3),
            ..Default::default()
        };
        add_area(&mut pcb, area).unwrap();
        let h2h = 0.25e6; // the default HoleToHoleClearance
        let (r, rh) = (0.225e6, 0.15e6);
        let members: Vec<[f64; 2]> = pcb.vias.iter().filter(|v| v.stitch_area.is_some()).map(|v| geom2d::v(v.pos)).collect();
        assert!(members.len() > 200, "{}", members.len());
        for c in &members {
            // The round mounting hole (radius 1.6 mm): copper clearance and hole to hole.
            let d = (c[0] - 30e6).hypot(c[1] - 30e6) - 1.6e6;
            assert!(d - r >= 0.05e6 - 10.0 && d - rh >= h2h - 10.0, "{c:?} is {d} nm from the mounting hole");
            // The slot (3 mm long, 1 mm wide: end centres 23 and 25 mm at y 36) and its 0.6 mm keep-out ring.
            let ds = seg_d(*c, mm(23.0, 36.0), mm(25.0, 36.0)) - 0.5e6;
            assert!(ds - r >= 0.6e6 - 10.0, "{c:?} is {ds} nm from the slot");
            // The hand-placed via's drill (radius 0.2 mm) wider than the hole-to-hole gap allows with its small pad.
            let dv = (c[0] - 35.3e6).hypot(c[1] - 24.3e6) - 0.2e6;
            assert!(dv - rh >= h2h - 10.0, "{c:?} is {dv} nm from the via's drill");
        }
        let errs: Vec<String> = crate::drc::run(
            &pcb,
            &crate::drc::DrcOptions {
                only: vec!["HoleToHoleClearance".into()],
                max: 0,
            },
        )
        .into_iter()
        .map(|v| v.message)
        .collect();
        assert!(errs.is_empty(), "{errs:?}");
    }

    #[test]
    fn a_larger_clearance_drops_the_vias_near_other_objects() {
        let (mut pcb, _, _, mut area) = area_board();
        area.clearance = Nm::from_mm(0.1);
        let (i, near) = add_area(&mut pcb, area.clone()).unwrap();
        remove_area(&mut pcb, i);
        area.clearance = Nm::from_mm(1.5);
        let (_, far) = add_area(&mut pcb, area).unwrap();
        assert!(far.placed < near.placed, "{} vs {}", far.placed, near.placed);
    }

    #[test]
    fn regenerate_replaces_the_area_vias_and_keeps_others() {
        let (mut pcb, _, _, area) = area_board();
        let (i, first) = add_area(&mut pcb, area).unwrap();
        let hand = pcb.vias.iter().filter(|v| v.stitch_area.is_none()).count();
        pcb.stitch_areas[i].grid = Nm::from_mm(3.0);
        pcb.stitch_areas[i].locked = true;
        pcb.stitch_areas[i].tented = [true, true];
        let second = regenerate(&mut pcb, i).unwrap();
        assert!(second.placed < first.placed);
        let id = pcb.stitch_areas[i].id;
        assert_eq!(pcb.stitch_vias(id).len(), second.placed);
        assert!(pcb
            .vias
            .iter()
            .filter(|v| v.stitch_area == Some(id))
            .all(|v| v.locked && v.tented == [true, true]));
        assert_eq!(pcb.vias.iter().filter(|v| v.stitch_area.is_none()).count(), hand, "the hand-placed via stays");
        // A bad value leaves the vias as they were.
        pcb.stitch_areas[i].hole = Nm::from_mm(0.9);
        assert!(regenerate(&mut pcb, i).is_err());
        assert_eq!(pcb.stitch_vias(id).len(), second.placed);
    }

    #[test]
    fn move_and_remove_take_the_vias_along_and_lock_refuses() {
        let (mut pcb, _, _, area) = area_board();
        let (i, rep) = add_area(&mut pcb, area).unwrap();
        let id = pcb.stitch_areas[i].id;
        let before: Vec<Pt> = pcb.stitch_vias(id).iter().map(|&k| pcb.vias[k].pos).collect();
        let d = mm(2.0, -1.0);
        assert!(translate_area(&mut pcb, i, d));
        let after: Vec<Pt> = pcb.stitch_vias(id).iter().map(|&k| pcb.vias[k].pos).collect();
        assert_eq!(after, before.iter().map(|p| [p[0] + d[0], p[1] + d[1]]).collect::<Vec<_>>());
        assert_eq!(pcb.stitch_areas[i].outline[0], mm(22.0, 27.0));
        assert_eq!(pcb.stitch_areas[i].offset, mm(0.25, 0.4), "the offset is from the anchor, which moved along");
        // The lattice moved with the area: made again, the vias stay on the nodes they were moved with.
        let mut orig = pcb.stitch_areas[i].clone();
        orig.outline.iter_mut().for_each(|p| *p = [p[0] - d[0], p[1] - d[1]]);
        let (l0, l1) = (lattice(&orig).unwrap(), lattice(&pcb.stitch_areas[i]).unwrap());
        assert_eq!(l0.len(), l1.len());
        assert!(l0
            .iter()
            .zip(&l1)
            .all(|(a, b)| (a[0] + d[0].0 as f64 - b[0]).abs() < 1.0 && (a[1] + d[1].0 as f64 - b[1]).abs() < 1.0));
        pcb.stitch_areas[i].locked = true;
        assert!(!translate_area(&mut pcb, i, d));
        assert_eq!(area_of_via(&pcb, pcb.stitch_vias(id)[0]), Some(i));
        assert_eq!(remove_area(&mut pcb, i), rep.placed);
        assert!(pcb.stitch_areas.is_empty());
        assert_eq!(pcb.vias.len(), 1, "only the hand-placed via is left");
    }

    #[test]
    fn whole_board_area_follows_the_board_outline() {
        let (mut pcb, gnd, _, _) = area_board();
        let area = StitchArea {
            whole_board: true,
            net: gnd,
            grid: Nm::from_mm(5.0),
            ..Default::default()
        };
        let (i, rep) = add_area(&mut pcb, area).unwrap();
        assert!(rep.placed > 20);
        let ring = pcb.stitch_areas[i].outline.clone();
        assert!(ring.len() >= 4);
        assert!(
            ring.iter().all(|p| p[1] >= Nm::from_mm(20.0) - Nm(1000)),
            "the outline is the board's (y 20..60)"
        );
        assert!(pcb.vias.iter().filter(|v| v.stitch_area.is_some()).all(|v| v.pos[1] > Nm::from_mm(20.0)));
    }
}
