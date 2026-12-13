//! Component placement tools: arrange components inside a rectangle or room, align to
//! grid, swap, and simple automatic placement (row packing by size, grouped by connectivity).
//!
//! Geometry: a component's footprint is its courtyard box (from the definition, turned and mirrored
//! like the part), in board nanometres. The same convention as `pcb::geom::fp_bbox`, computed here
//! in exact integer nanometres because `pcb::geom` is private to the PCB editor.
//! Locked footprints are never moved by anything in this file.

use crate::model::{Footprint, FootprintDef, NetId, Pcb};
use crate::units::{Nm, Pt};
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// An axis-aligned box in board nanometres (min and max corners).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bx {
    pub min: Pt,
    pub max: Pt,
}

impl Bx {
    fn size(&self) -> (Nm, Nm) {
        (self.max[0] - self.min[0], self.max[1] - self.min[1])
    }
}

/// Area of a size in nm² (i128: a 100 mm square is 1e26 nm²).
fn area_nm2(size: (Nm, Nm)) -> i128 {
    size.0 .0 as i128 * size.1 .0 as i128
}

fn gap_of(gap_mm: f64) -> Nm {
    Nm::from_mm(gap_mm.max(0.0))
}

/// Courtyard box of a placed footprint. A zero box at the origin when the definition is missing.
fn courtyard_box(fp: &Footprint, def: Option<&FootprintDef>) -> Bx {
    let Some(def) = def else { return Bx { min: fp.pos, max: fp.pos } };
    let [a, b] = def.courtyard;
    let (s, c) = (fp.rot_deg as f64).to_radians().sin_cos();
    let mut min = fp.pos;
    let mut max = fp.pos;
    for cx in [a[0], b[0]] {
        for cy in [a[1], b[1]] {
            // Mirror first (bottom side), then turn, as `pcb::geom::fx` does.
            let x = if fp.bottom { -cx.mm64() } else { cx.mm64() };
            let y = cy.mm64();
            let (rx, ry) = (x * c - y * s, x * s + y * c);
            let p = [fp.pos[0] + Nm::from_mm(rx), fp.pos[1] + Nm::from_mm(ry)];
            min = [min[0].min(p[0]), min[1].min(p[1])];
            max = [max[0].max(p[0]), max[1].max(p[1])];
        }
    }
    Bx { min, max }
}

fn box_of(pcb: &Pcb, i: usize) -> Bx {
    let fp = &pcb.footprints[i];
    courtyard_box(fp, pcb.def_of(fp))
}

/// Index of the first footprint with this designator (case ignored).
fn find_fp(pcb: &Pcb, designator: &str) -> Option<usize> {
    pcb.footprints.iter().position(|f| f.designator.eq_ignore_ascii_case(designator))
}

/// Indices of the footprints named by `designators`, in input order, without duplicates. Unknown
/// designators are left out.
fn indices_of(pcb: &Pcb, designators: &[String]) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::new();
    for d in designators {
        if let Some(i) = find_fp(pcb, d) {
            if !out.contains(&i) {
                out.push(i);
            }
        }
    }
    out
}

fn names(pcb: &Pcb, idx: &[usize]) -> Vec<String> {
    idx.iter().map(|&i| pcb.footprints[i].designator.clone()).collect()
}

/// Shelf packing: `sizes` in the order given, into `area`, with `gap` between neighbours (no margin
/// at the area edges). Returns the min corner of each item, or `None` for the items that did not fit;
/// later items are still tried.
fn shelf(sizes: &[(Nm, Nm)], area: Bx, gap: Nm) -> Vec<Option<Pt>> {
    let (aw, ah) = area.size();
    let mut out = Vec::with_capacity(sizes.len());
    let mut x = area.min[0];
    let mut y = area.min[1];
    // Height of the current row; `None` while the row is empty.
    let mut row_h: Option<Nm> = None;
    for &(w, h) in sizes {
        if w > aw || h > ah {
            out.push(None);
            continue;
        }
        if x + w > area.max[0] {
            let Some(rh) = row_h else {
                out.push(None);
                continue;
            };
            y = y + rh + gap;
            x = area.min[0];
            row_h = None;
        }
        if y + h > area.max[1] {
            out.push(None);
            continue;
        }
        out.push(Some([x, y]));
        x = x + w + gap;
        row_h = Some(row_h.map_or(h, |r| r.max(h)));
    }
    out
}

/// Packs the footprints `idx` (locked ones are skipped) into `area`, largest courtyard first, and moves
/// them so their boxes sit at the packed spots. Returns the indices that did not fit (not moved).
fn pack_into(pcb: &mut Pcb, idx: &[usize], area: Bx, gap: Nm) -> Vec<usize> {
    let mut items: Vec<(usize, Bx)> = idx.iter().filter(|&&i| !pcb.footprints[i].locked).map(|&i| (i, box_of(pcb, i))).collect();
    // Stable sort: equal areas keep the order given.
    items.sort_by_key(|(_, b)| Reverse(area_nm2(b.size())));
    let sizes: Vec<(Nm, Nm)> = items.iter().map(|(_, b)| b.size()).collect();
    let spots = shelf(&sizes, area, gap);
    let mut over = Vec::new();
    for ((i, b), spot) in items.into_iter().zip(spots) {
        match spot {
            Some(p) => {
                let f = &mut pcb.footprints[i];
                f.pos = [f.pos[0] + (p[0] - b.min[0]), f.pos[1] + (p[1] - b.min[1])];
            }
            None => over.push(i),
        }
    }
    over
}

/// Packs the given components (designators) in rows inside the rectangle `min`..`max` with `gap`
/// between courtyards (no margin at the rectangle edges). Components are placed largest courtyard
/// first; rotation and side are kept, only the position changes. Returns the designators that did
/// not fit; they stay where they were. Locked footprints and unknown designators are skipped (they
/// are not in the returned list either; the MCP tool reports them).
pub fn arrange_in_rect(pcb: &mut Pcb, designators: &[String], min: Pt, max: Pt, gap_mm: f64) -> Vec<String> {
    let idx = indices_of(pcb, designators);
    let over = pack_into(pcb, &idx, Bx { min, max }, gap_of(gap_mm));
    names(pcb, &over)
}

/// Bounding box of a polygon's points, or `None` for an empty polygon.
fn bounds(pts: &[Pt]) -> Option<(Pt, Pt)> {
    let first = *pts.first()?;
    Some(pts.iter().fold((first, first), |(lo, hi), p| {
        ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
    }))
}

/// Arranges the components of a room (`Room.components`, footprint uids) inside the bounding box of
/// its outline. Returns the designators that did not fit. An unknown room index gives an empty list.
pub fn arrange_in_room(pcb: &mut Pcb, room: usize, gap_mm: f64) -> Vec<String> {
    let Some(r) = pcb.rooms.get(room) else { return vec![] };
    let Some((min, max)) = bounds(&r.outline) else { return vec![] };
    let idx: Vec<usize> = pcb
        .footprints
        .iter()
        .enumerate()
        .filter(|(_, f)| r.components.contains(&f.uid))
        .map(|(i, _)| i)
        .collect();
    let over = pack_into(pcb, &idx, Bx { min, max }, gap_of(gap_mm));
    names(pcb, &over)
}

/// Swaps the positions, rotations and sides of two components. Fails for unknown designators, the
/// same component twice, or a locked component (nothing changes then).
pub fn swap(pcb: &mut Pcb, a: &str, b: &str) -> Result<(), String> {
    let ia = find_fp(pcb, a).ok_or_else(|| format!("No component {a}"))?;
    let ib = find_fp(pcb, b).ok_or_else(|| format!("No component {b}"))?;
    if ia == ib {
        return Err(format!("{a} and {b} are the same component"));
    }
    for i in [ia, ib] {
        if pcb.footprints[i].locked {
            return Err(format!("{} is locked", pcb.footprints[i].designator));
        }
    }
    let state = |f: &Footprint| (f.pos, f.rot_deg, f.bottom);
    let (sa, sb) = (state(&pcb.footprints[ia]), state(&pcb.footprints[ib]));
    for (i, (pos, rot, bottom)) in [(ia, sb), (ib, sa)] {
        let f = &mut pcb.footprints[i];
        f.pos = pos;
        f.rot_deg = rot;
        f.bottom = bottom;
    }
    Ok(())
}

/// Rounds a coordinate to the nearest multiple of `g` (halves up).
fn snap_value(v: i64, g: i64) -> i64 {
    (v + g / 2).div_euclid(g) * g
}

/// Moves components to the nearest grid point (`Pcb::grid`), by their origin. Locked footprints stay.
/// Returns the number moved.
pub fn snap_to_grid(pcb: &mut Pcb, designators: &[String]) -> usize {
    let g = pcb.grid.0;
    if g <= 0 {
        return 0;
    }
    let mut moved = 0;
    for i in indices_of(pcb, designators) {
        let f = &mut pcb.footprints[i];
        if f.locked {
            continue;
        }
        let snapped = [Nm(snap_value(f.pos[0].0, g)), Nm(snap_value(f.pos[1].0, g))];
        if snapped != f.pos {
            f.pos = snapped;
            moved += 1;
        }
    }
    moved
}

/// Whether a net is a ground or supply net, judged by its name: GND in any form, VCC/VDD/VBUS/VIN and
/// similar names, names starting with + or V+, rails such as 3V3, 5V, 1V8 and V3P3.
pub fn is_power_net(name: &str) -> bool {
    let u = name.trim().to_ascii_uppercase();
    if u.contains("GND") {
        return true;
    }
    const PREFIXES: [&str; 9] = ["VCC", "VDD", "VBUS", "VEE", "VSS", "VIN", "VOUT", "VBAT", "V+"];
    if u.starts_with('+') || PREFIXES.iter().any(|p| u.starts_with(p)) {
        return true;
    }
    let b = u.as_bytes();
    let rail_digit_first = b.first().is_some_and(u8::is_ascii_digit) && u.contains('V');
    let rail_v_digit = b.len() > 1 && b[0] == b'V' && b[1].is_ascii_digit();
    rail_digit_first || rail_v_digit
}

/// Footprints grouped by connectivity, as indices. Two footprints are joined when a pad of each is on
/// the same net. Ground and power nets (`is_power_net`) with more than 8 pads are ignored, so a
/// ground return does not join the whole board into one group. Only pads (`pad_nets`) count; tracks
/// are not looked at. Groups are sorted largest first; members keep footprint order.
fn clusters_idx(pcb: &Pcb) -> Vec<Vec<usize>> {
    let n = pcb.footprints.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut on_net: BTreeMap<NetId, Vec<usize>> = BTreeMap::new();
    let mut pads: BTreeMap<NetId, usize> = BTreeMap::new();
    for (i, f) in pcb.footprints.iter().enumerate() {
        for (_, net) in &f.pad_nets {
            if net.is_none() {
                continue;
            }
            *pads.entry(*net).or_default() += 1;
            let list = on_net.entry(*net).or_default();
            if list.last() != Some(&i) {
                list.push(i);
            }
        }
    }
    for (net, members) in &on_net {
        let name = pcb.net(*net).map_or("", |n| n.name.as_str());
        if is_power_net(name) && pads[net] > 8 {
            continue;
        }
        let Some((&first, rest)) = members.split_first() else { continue };
        for &m in rest {
            let (ra, rb) = (root(&mut parent, first), root(&mut parent, m));
            if ra != rb {
                parent[rb] = ra;
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..n {
        let r = root(&mut parent, i);
        groups.entry(r).or_default().push(i);
    }
    let mut out: Vec<Vec<usize>> = groups.into_values().collect();
    out.sort_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    out
}

/// Groups of components connected by nets, largest group first (see `clusters_idx` for the rules on
/// ground and power nets). Each component appears in exactly one group; unconnected components are
/// groups of one.
pub fn cluster_by_connectivity(pcb: &Pcb) -> Vec<Vec<String>> {
    clusters_idx(pcb)
        .into_iter()
        .map(|c| c.iter().map(|&i| pcb.footprints[i].designator.clone()).collect())
        .collect()
}

/// Region sizes tried for a cluster, as multiples of its total courtyard area (with gaps).
const REGION_FACTORS: [f64; 6] = [1.0, 1.25, 1.5, 2.0, 2.5, 3.0];

/// A near-square region (mm) of `area_mm2`, at least as wide as the widest part and no wider than
/// `width_limit_mm`.
fn region_dims(area_mm2: f64, max_w_mm: f64, max_h_mm: f64, width_limit_mm: f64) -> (Nm, Nm) {
    let w = area_mm2.sqrt().max(max_w_mm).min(width_limit_mm).max(1e-6);
    let h = (area_mm2 / w).max(max_h_mm);
    (Nm::from_mm(w), Nm::from_mm(h))
}

/// A simple automatic placer. Clusters (`cluster_by_connectivity`, largest first) each get a region
/// sized from their courtyard areas; the regions are shelf-packed into `area` (default: the board's
/// bounds, `Pcb::board_bounds`, also when its outline does not start at the origin), and each cluster is arranged inside its region with
/// `arrange_in_rect`, largest courtyard first. Not an optimal placement: it ignores the wiring
/// inside a cluster, the board outline and the locked footprints (which are never moved, and may
/// end up under a placed part). Returns the designators that could not be placed; they stay where
/// they were.
pub fn auto_place(pcb: &mut Pcb, area: Option<(Pt, Pt)>, gap_mm: f64) -> Vec<String> {
    let gap = gap_of(gap_mm);
    let (min, max) = area.or_else(|| pcb.board_bounds()).unwrap_or_default();
    let area_box = Bx { min, max };
    let aw_mm = area_box.size().0.mm64();
    let groups: Vec<Vec<usize>> = clusters_idx(pcb)
        .into_iter()
        .map(|c| c.into_iter().filter(|&i| !pcb.footprints[i].locked).collect::<Vec<usize>>())
        .filter(|c| !c.is_empty())
        .collect();
    let mut leftover: Vec<usize> = Vec::new();
    // (members largest first, region size)
    let mut sized: Vec<(Vec<usize>, (Nm, Nm))> = Vec::new();
    for mut g in groups {
        g.sort_by_key(|&i| Reverse(area_nm2(box_of(pcb, i).size())));
        let sizes: Vec<(Nm, Nm)> = g.iter().map(|&i| box_of(pcb, i).size()).collect();
        let gap_mm64 = gap.mm64();
        let total: f64 = sizes.iter().map(|(w, h)| (w.mm64() + gap_mm64) * (h.mm64() + gap_mm64)).sum();
        let max_w = sizes.iter().map(|s| s.0.mm64()).fold(0.0, f64::max);
        let max_h = sizes.iter().map(|s| s.1.mm64()).fold(0.0, f64::max);
        let mut dims = None;
        for f in REGION_FACTORS {
            let d = region_dims(total * f, max_w, max_h, aw_mm);
            let local = Bx {
                min: [Nm::ZERO, Nm::ZERO],
                max: [d.0, d.1],
            };
            if shelf(&sizes, local, gap).iter().all(Option::is_some) {
                dims = Some(d);
                break;
            }
        }
        // Nothing fits: the largest region; whatever overflows is reported as not placed.
        let dims = dims.unwrap_or_else(|| region_dims(total * REGION_FACTORS[REGION_FACTORS.len() - 1], max_w, max_h, aw_mm));
        sized.push((g, dims));
    }
    let region_sizes: Vec<(Nm, Nm)> = sized.iter().map(|(_, d)| *d).collect();
    let spots = shelf(&region_sizes, area_box, gap);
    for ((members, (rw, rh)), spot) in sized.into_iter().zip(spots) {
        match spot {
            Some(p) => {
                let region = Bx {
                    min: p,
                    max: [p[0] + rw, p[1] + rh],
                };
                leftover.extend(pack_into(pcb, &members, region, gap));
            }
            None => leftover.extend(members),
        }
    }
    names(pcb, &leftover)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, NetClass, Room};

    fn fp(des: &str, name: &str, x: f64, y: f64, rot_deg: f32) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: name.into(),
            designator: des.into(),
            comment: String::new(),
            pos: [Nm::from_mm(x), Nm::from_mm(y)],
            rot_deg,
            bottom: false,
            component: String::new(),
            locked: false,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    /// A board with the given footprints and the built-in definitions they use.
    fn board(fps: Vec<Footprint>) -> Pcb {
        let mut pcb = Pcb {
            footprints: fps,
            ..Pcb::default()
        };
        pcb.ensure_defs();
        pcb
    }

    fn mm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [mm(x), mm(y)]
    }

    fn boxes(pcb: &Pcb) -> Vec<(String, Bx)> {
        (0..pcb.footprints.len())
            .map(|i| (pcb.footprints[i].designator.clone(), box_of(pcb, i)))
            .collect()
    }

    fn bx_of(pcb: &Pcb, des: &str) -> Bx {
        box_of(pcb, find_fp(pcb, des).unwrap())
    }

    /// Gap between two boxes: the larger of the separations on x and y (negative = overlap).
    fn separation(a: Bx, b: Bx) -> Nm {
        [b.min[0] - a.max[0], a.min[0] - b.max[0], b.min[1] - a.max[1], a.min[1] - b.max[1]]
            .into_iter()
            .max()
            .unwrap()
    }

    fn overlaps(a: Bx, b: Bx) -> bool {
        a.min[0] < b.max[0] && b.min[0] < a.max[0] && a.min[1] < b.max[1] && b.min[1] < a.max[1]
    }

    fn inside(b: Bx, min: Pt, max: Pt) -> bool {
        b.min[0] >= min[0] && b.min[1] >= min[1] && b.max[0] <= max[0] && b.max[1] <= max[1]
    }

    #[test]
    fn courtyard_box_turns_with_the_part() {
        // RES-0603 courtyard is +-1.6 x +-0.95 mm.
        let pcb = board(vec![fp("R1", "RES-0603", 10.0, 20.0, 0.0), fp("R2", "RES-0603", 10.0, 20.0, 90.0)]);
        let b0 = bx_of(&pcb, "R1");
        assert_eq!(b0.min, pt(8.4, 19.05));
        assert_eq!(b0.max, pt(11.6, 20.95));
        let b90 = bx_of(&pcb, "R2");
        assert_eq!(b90.min, pt(9.05, 18.4));
        assert_eq!(b90.max, pt(10.95, 21.6));
        // Mirrored parts keep the same box (the courtyard is symmetric).
        let mut f = fp("R3", "RES-0603", 10.0, 20.0, 0.0);
        f.bottom = true;
        let pcb2 = board(vec![f]);
        assert_eq!(bx_of(&pcb2, "R3"), b0);
    }

    #[test]
    fn shelf_places_four_parts_without_overlap_inside_the_rect() {
        let pcb_fps = vec![
            fp("SW1", "KEY-SWITCH", 0.0, 0.0, 0.0),
            fp("U1", "DIP-8", 0.0, 0.0, 0.0),
            fp("C1", "CAP-0603", 0.0, 0.0, 90.0),
            fp("R1", "RES-0603", 0.0, 0.0, 0.0),
        ];
        let mut pcb = board(pcb_fps);
        let des: Vec<String> = ["SW1", "U1", "C1", "R1"].iter().map(|s| s.to_string()).collect();
        let (min, max) = (pt(0.0, 0.0), pt(40.0, 30.0));
        let over = arrange_in_rect(&mut pcb, &des, min, max, 0.25);
        assert!(over.is_empty(), "overflow: {over:?}");
        let all = boxes(&pcb);
        for (d, b) in &all {
            assert!(inside(*b, min, max), "{d} outside: {b:?}");
        }
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                assert!(!overlaps(all[i].1, all[j].1), "{} overlaps {}", all[i].0, all[j].0);
                assert!(separation(all[i].1, all[j].1) >= mm(0.25) - Nm(1), "{} too close to {}", all[i].0, all[j].0);
            }
        }
        // Rotation is kept.
        assert_eq!(pcb.footprints[2].rot_deg, 90.0);
    }

    #[test]
    fn overflow_is_reported_and_those_parts_stay_put() {
        // RES-0603 is 3.2 x 1.9 mm. In 7 x 4 mm with 0.5 mm gap: two fit in the first row, the rest do not.
        let mut pcb = board(vec![
            fp("R1", "RES-0603", 50.0, 50.0, 0.0),
            fp("R2", "RES-0603", 50.0, 50.0, 0.0),
            fp("R3", "RES-0603", 60.0, 60.0, 0.0),
            fp("R4", "RES-0603", 70.0, 70.0, 0.0),
        ]);
        let des: Vec<String> = ["R1", "R2", "R3", "R4"].iter().map(|s| s.to_string()).collect();
        let over = arrange_in_rect(&mut pcb, &des, pt(0.0, 0.0), pt(7.0, 4.0), 0.5);
        assert_eq!(over, vec!["R3".to_string(), "R4".to_string()]);
        assert_eq!(pcb.footprints[2].pos, pt(60.0, 60.0));
        assert_eq!(pcb.footprints[3].pos, pt(70.0, 70.0));
        for d in ["R1", "R2"] {
            let b = bx_of(&pcb, d);
            assert!(inside(b, pt(0.0, 0.0), pt(7.0, 4.0)));
        }
    }

    #[test]
    fn swap_exchanges_position_rotation_and_side() {
        let mut pcb = board(vec![fp("R1", "RES-0603", 10.0, 10.0, 0.0), fp("R2", "CAP-0603", 30.0, 5.0, 90.0)]);
        pcb.footprints[1].bottom = true;
        swap(&mut pcb, "r1", "R2").unwrap();
        let (a, b) = (&pcb.footprints[0], &pcb.footprints[1]);
        assert_eq!((a.pos, a.rot_deg, a.bottom), (pt(30.0, 5.0), 90.0, true));
        assert_eq!((b.pos, b.rot_deg, b.bottom), (pt(10.0, 10.0), 0.0, false));
        assert_eq!(a.designator, "R1");
        assert!(swap(&mut pcb, "R1", "R1").is_err());
        assert!(swap(&mut pcb, "R1", "NOPE").is_err());
    }

    #[test]
    fn swap_refuses_locked_and_leaves_both_alone() {
        let mut pcb = board(vec![fp("R1", "RES-0603", 10.0, 10.0, 0.0), fp("R2", "RES-0603", 30.0, 5.0, 0.0)]);
        pcb.footprints[1].locked = true;
        assert!(swap(&mut pcb, "R1", "R2").is_err());
        assert_eq!(pcb.footprints[0].pos, pt(10.0, 10.0));
        assert_eq!(pcb.footprints[1].pos, pt(30.0, 5.0));
    }

    #[test]
    fn locked_footprints_are_not_moved_by_arrange_snap_or_auto_place() {
        let mut pcb = board(vec![
            fp("R1", "RES-0603", 33.3, 21.7, 0.0),
            fp("R2", "RES-0603", 12.1, 9.9, 0.0),
            fp("R3", "RES-0603", 2.2, 2.2, 0.0),
        ]);
        pcb.footprints[0].locked = true;
        let des: Vec<String> = ["R1", "R2"].iter().map(|s| s.to_string()).collect();
        arrange_in_rect(&mut pcb, &des, pt(0.0, 0.0), pt(20.0, 20.0), 0.25);
        assert_eq!(pcb.footprints[0].pos, pt(33.3, 21.7));
        snap_to_grid(&mut pcb, &des);
        assert_eq!(pcb.footprints[0].pos, pt(33.3, 21.7));
        let over = auto_place(&mut pcb, Some((pt(0.0, 0.0), pt(50.0, 50.0))), 0.25);
        assert!(over.is_empty());
        assert_eq!(pcb.footprints[0].pos, pt(33.3, 21.7));
    }

    #[test]
    fn snap_rounds_to_the_board_grid() {
        let mut pcb = board(vec![
            fp("R1", "RES-0603", 1.13, 2.0, 0.0),
            fp("R2", "RES-0603", 1.1, 2.0, 0.0),
            fp("R3", "RES-0603", 5.0, 5.0, 0.0),
        ]);
        pcb.grid = mm(0.25);
        let des: Vec<String> = ["R1", "R2", "R3"].iter().map(|s| s.to_string()).collect();
        assert_eq!(snap_to_grid(&mut pcb, &des), 2);
        assert_eq!(pcb.footprints[0].pos, pt(1.25, 2.0));
        assert_eq!(pcb.footprints[1].pos, pt(1.0, 2.0));
        assert_eq!(pcb.footprints[2].pos, pt(5.0, 5.0));
    }

    #[test]
    fn arrange_in_room_uses_the_outline_box() {
        let mut pcb = board(vec![
            fp("R1", "RES-0603", 90.0, 90.0, 0.0),
            fp("R2", "RES-0603", 90.0, 90.0, 0.0),
            fp("R3", "RES-0603", 90.0, 90.0, 0.0),
        ]);
        for (i, f) in pcb.footprints.iter_mut().enumerate() {
            f.uid = 100 + i as u64;
        }
        pcb.rooms.push(Room {
            locked: false,
            name: "Analog".into(),
            bottom: false,
            outline: vec![pt(0.0, 0.0), pt(20.0, 0.0), pt(20.0, 10.0), pt(0.0, 10.0)],
            components: vec![100, 101],
            sheet: String::new(),
        });
        let over = arrange_in_room(&mut pcb, 0, 0.25);
        assert!(over.is_empty());
        assert_eq!(pcb.footprints[2].pos, pt(90.0, 90.0));
        for d in ["R1", "R2"] {
            assert!(inside(bx_of(&pcb, d), pt(0.0, 0.0), pt(20.0, 10.0)), "{d} outside the room");
        }
        assert!(arrange_in_room(&mut pcb, 5, 0.25).is_empty());
    }

    #[test]
    fn connectivity_clusters_skip_big_power_nets() {
        let mut pcb = board(vec![
            fp("R1", "RES-0603", 0.0, 0.0, 0.0),
            fp("R2", "RES-0603", 5.0, 0.0, 0.0),
            fp("C1", "CAP-0603", 10.0, 0.0, 0.0),
            fp("C2", "CAP-0603", 15.0, 0.0, 0.0),
        ]);
        let sig = pcb.add_net("SIG", NetClass::DEFAULT);
        let gnd = pcb.add_net("GND", NetClass::DEFAULT);
        let rail = pcb.add_net("3V3", NetClass::DEFAULT);
        pcb.footprints[0].pad_nets = vec![("1".into(), sig)];
        pcb.footprints[1].pad_nets = vec![("2".into(), sig)];
        // GND joins C1 and C2 (2 pads, so it counts); the 3V3 rail has one pad and joins nothing.
        pcb.footprints[2].pad_nets = vec![("1".into(), gnd), ("2".into(), rail)];
        pcb.footprints[3].pad_nets = vec![("1".into(), gnd)];
        let clusters = cluster_by_connectivity(&pcb);
        // Equal sizes: the group holding the first footprint comes first.
        assert_eq!(
            clusters,
            vec![vec!["R1".to_string(), "R2".to_string()], vec!["C1".to_string(), "C2".to_string()]]
        );

        // Ten pads on GND: ignored, so nothing joins through it.
        let mut big: Vec<Footprint> = (0..10).map(|i| fp(&format!("U{i}"), "RES-0603", i as f64 * 5.0, 0.0, 0.0)).collect();
        for f in &mut big {
            f.pad_nets = vec![("1".into(), gnd)];
        }
        let big_pcb = {
            let mut p = board(big);
            p.nets = pcb.nets.clone();
            p
        };
        assert_eq!(cluster_by_connectivity(&big_pcb).len(), 10);
    }

    #[test]
    fn power_net_names() {
        for n in ["GND", "AGND", "+5V", "VCC", "3V3", "1V8", "VBUS", "V+"] {
            assert!(is_power_net(n), "{n}");
        }
        for n in ["SDA", "OUT", "SIG_IN", "RESET"] {
            assert!(!is_power_net(n), "{n}");
        }
    }

    #[test]
    fn auto_place_on_the_demo_board_fits_every_unlocked_part_without_overlap() {
        let mut pcb = demo_pcb();
        let (min, max) = pcb.board_bounds().unwrap();
        assert_eq!(min, pt(0.0, 0.0));
        let over = auto_place(&mut pcb, None, 0.25);
        assert!(over.is_empty(), "not placed: {over:?}");
        let all = boxes(&pcb);
        for (d, b) in &all {
            assert!(inside(*b, min, max), "{d} outside the board: {b:?}");
        }
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                assert!(!overlaps(all[i].1, all[j].1), "{} overlaps {}", all[i].0, all[j].0);
            }
        }
    }

    #[test]
    fn auto_place_keeps_parts_inside_an_outline_away_from_the_origin() {
        let mut pcb = demo_pcb();
        pcb.set_outline(vec![pt(10.0, 20.0), pt(90.0, 20.0), pt(90.0, 84.0), pt(10.0, 84.0)]).unwrap();
        let over = auto_place(&mut pcb, None, 0.25);
        assert!(over.is_empty(), "not placed: {over:?}");
        for (d, b) in &boxes(&pcb) {
            assert!(inside(*b, pt(10.0, 20.0), pt(90.0, 84.0)), "{d} outside the board: {b:?}");
        }
    }

    #[test]
    fn auto_place_reports_what_does_not_fit() {
        let mut pcb = board(vec![
            fp("SW1", "KEY-SWITCH", 0.0, 0.0, 0.0),
            fp("SW2", "KEY-SWITCH", 0.0, 0.0, 0.0),
            fp("SW3", "KEY-SWITCH", 0.0, 0.0, 0.0),
        ]);
        // A 15 mm square cannot hold three 14.4 mm key switches side by side.
        let over = auto_place(&mut pcb, Some((pt(0.0, 0.0), pt(15.0, 15.0))), 0.25);
        assert!(!over.is_empty());
        assert!(over.len() < 3);
    }
}
