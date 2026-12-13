//! Schematic side of net highlight and cross probe.
//!
//! Which wires belong to a net: `wires_connected_to` walks the same joins the netlist uses
//! (`netlist::extract`): a point on a wire joins it, a wire corner on another wire joins the two
//! (T or end to end), and a junction joins every wire through it. Two wires that only cross stay
//! apart. A net's wires are the wires connected to its seed points: its pins on this sheet (from
//! the netlist), its net labels and the pins of power symbols with its name (`net_seeds`).
//! The highlight is drawn in `draw`; a Ctrl+click on the schematic sets `pick` and the app resolves
//! the net name with `net_name_at`. `counterpart_index` is the cross probe lookup.

use super::geom::{p2, pins_world, seg_dist};
use crate::model::*;
use ecolor::Color32;
use emath::Pos2;

/// Colour of a highlighted net on the schematic.
pub const HL: Color32 = Color32::from_rgb(0x3c, 0xd0, 0xff);

/// Strength of the objects that are not on the highlighted net (1 = full colour), as on the board.
pub const DIM_LEVEL: f32 = 0.3;

/// Distance under which a point is on a wire or pin (sheet units); the netlist uses the same.
pub const TOL: f32 = 0.01;

pub fn same(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).abs() <= TOL && (a[1] - b[1]).abs() <= TOL
}

/// True when `p` lies on the wire `pts` (on one of its segments; a one-point wire is that point).
pub fn on_pts(pts: &[[f32; 2]], p: [f32; 2]) -> bool {
    match pts {
        [only] => same(*only, p),
        _ => pts.windows(2).any(|s| seg_dist(p2(p), p2(s[0]), p2(s[1])) <= TOL),
    }
}

/// True when wires `a` and `b` of the sheet are joined (see the module comment).
pub fn joined(sheet: &Sheet, a: usize, b: usize) -> bool {
    let (pa, pb) = (&sheet.wires[a].points, &sheet.wires[b].points);
    pa.iter().any(|q| on_pts(pb, *q)) || pb.iter().any(|q| on_pts(pa, *q)) || sheet.junctions.iter().any(|j| on_pts(pa, j.pos) && on_pts(pb, j.pos))
}

/// Indices (ascending) of the wires connected to point `p`: the wires through it and every wire
/// joined to those, transitively. A point at a crossing of two wires with no junction joins neither.
pub fn wires_connected_to(sheet: &Sheet, p: [f32; 2]) -> Vec<usize> {
    let n = sheet.wires.len();
    let mut seen = vec![false; n];
    let mut todo: Vec<usize> = (0..n).filter(|&i| on_pts(&sheet.wires[i].points, p)).collect();
    for &i in &todo {
        seen[i] = true;
    }
    let mut k = 0;
    while k < todo.len() {
        let i = todo[k];
        k += 1;
        let next: Vec<usize> = (0..n).filter(|&j| !seen[j] && joined(sheet, i, j)).collect();
        for j in next {
            seen[j] = true;
            todo.push(j);
        }
    }
    todo.sort_unstable();
    todo
}

/// Wires of a net: the union of the wires connected to each seed point.
pub fn net_wires(sheet: &Sheet, seeds: &[[f32; 2]]) -> Vec<usize> {
    let mut out: Vec<usize> = seeds.iter().flat_map(|p| wires_connected_to(sheet, *p)).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Points where net `name` touches this sheet: `pins` (the netlist's pins of the net on this
/// sheet), its net labels, and the pins of power symbols whose value is `name`.
pub fn net_seeds(sheet: &Sheet, name: &str, pins: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mut out: Vec<[f32; 2]> = pins.to_vec();
    out.extend(sheet.labels.iter().filter(|l| l.text == name).map(|l| l.pos));
    for part in sheet.parts.iter().filter(|p| p.value == name && sheet.is_power(p)) {
        out.extend(pins_world(sheet, part).iter().map(|q| [q.x, q.y]));
    }
    out
}

/// Name of the net at point `p` (an exact pin, power symbol pin, or wire point): a netlist pin
/// (`pins`: net name and position per pin of this sheet) first, then a power symbol, then a net
/// label on the wires that touch `p` (or at `p`).
pub fn net_name_at(sheet: &Sheet, p: [f32; 2], pins: &[(String, [f32; 2])]) -> Option<String> {
    if let Some((name, _)) = pins.iter().find(|(_, q)| same(*q, p)) {
        return Some(name.clone());
    }
    for part in sheet.parts.iter().filter(|q| sheet.is_power(q)) {
        if pins_world(sheet, part).iter().any(|q| same([q.x, q.y], p)) && !part.value.is_empty() {
            return Some(part.value.clone());
        }
    }
    let wires = wires_connected_to(sheet, p);
    // A netlist pin lying on one of those wires names them too (a wire with no label of its own).
    if let Some((name, _)) = pins.iter().find(|(_, q)| wires.iter().any(|&i| on_pts(&sheet.wires[i].points, *q))) {
        return Some(name.clone());
    }
    sheet
        .labels
        .iter()
        .find(|l| !l.text.is_empty() && (same(l.pos, p) || wires.iter().any(|&i| on_pts(&sheet.wires[i].points, l.pos))))
        .map(|l| l.text.clone())
}

/// Index of the counterpart of an object: the first item whose link key (`uid`, 0 = none) equals
/// `uid`, otherwise the first one with the same designator. Items are (link key, designator).
pub fn counterpart_index(uid: u64, designator: &str, items: &[(u64, &str)]) -> Option<usize> {
    if uid != 0 {
        if let Some(i) = items.iter().position(|(u, _)| *u == uid) {
            return Some(i);
        }
    }
    if designator.is_empty() {
        return None;
    }
    items.iter().position(|(_, d)| *d == designator)
}

/// The point of the wire `pts` nearest to `w` (on its segments; a one-point wire is that point).
pub fn nearest_on_wire(pts: &[[f32; 2]], w: Pos2) -> Option<Pos2> {
    match pts {
        [] => None,
        [only] => Some(p2(*only)),
        _ => pts
            .windows(2)
            .map(|s| {
                let (a, b) = (p2(s[0]), p2(s[1]));
                let ab = b - a;
                let t = if ab.length_sq() > 0.0 {
                    ((w - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q = a + ab * t;
                (q, q.distance(w))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .map(|(q, _)| q),
    }
}
