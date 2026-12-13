//! Align and distribute. Works on object bounding boxes; the callers translate their objects by
//! the returned offsets.
//!
//! Conventions: boxes are `[min_x, min_y, max_x, max_y]`. "Top" is the smallest `y` (screen convention,
//! y grows downwards), "Bottom" the largest. Offsets are `(dx, dy)` to add to each box.

use crate::model::{Pcb, Sheet};
use crate::pcb_geom::fp_bbox;
use crate::sheet_geom::world_bbox;
use crate::units::Nm;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignOp {
    Left,
    Right,
    Top,
    Bottom,
    HCenter,
    VCenter,
    DistributeH,
    DistributeV,
}

/// Boxes as [min_x, min_y, max_x, max_y]; returns one (dx, dy) per box.
///
/// - Left/Right/Top/Bottom: every box's min/max edge goes to the extreme edge of the group.
/// - HCenter/VCenter: every box centre goes to the centre of the group's bounding box.
/// - DistributeH/V: the two extreme boxes (by min edge) stay; the others are placed in order so
///   the gaps between neighbouring boxes are all equal. Fewer than three boxes: nothing moves.
pub fn align(boxes: &[[f64; 4]], op: AlignOp) -> Vec<(f64, f64)> {
    let mut out = vec![(0.0, 0.0); boxes.len()];
    if boxes.is_empty() {
        return out;
    }
    let min_of = |k: usize| boxes.iter().map(|b| b[k]).fold(f64::INFINITY, f64::min);
    let max_of = |k: usize| boxes.iter().map(|b| b[k]).fold(f64::NEG_INFINITY, f64::max);
    match op {
        AlignOp::Left => {
            let t = min_of(0);
            for (o, b) in out.iter_mut().zip(boxes) {
                o.0 = t - b[0];
            }
        }
        AlignOp::Right => {
            let t = max_of(2);
            for (o, b) in out.iter_mut().zip(boxes) {
                o.0 = t - b[2];
            }
        }
        AlignOp::Top => {
            let t = min_of(1);
            for (o, b) in out.iter_mut().zip(boxes) {
                o.1 = t - b[1];
            }
        }
        AlignOp::Bottom => {
            let t = max_of(3);
            for (o, b) in out.iter_mut().zip(boxes) {
                o.1 = t - b[3];
            }
        }
        AlignOp::HCenter => {
            let t = (min_of(0) + max_of(2)) / 2.0;
            for (o, b) in out.iter_mut().zip(boxes) {
                o.0 = t - (b[0] + b[2]) / 2.0;
            }
        }
        AlignOp::VCenter => {
            let t = (min_of(1) + max_of(3)) / 2.0;
            for (o, b) in out.iter_mut().zip(boxes) {
                o.1 = t - (b[1] + b[3]) / 2.0;
            }
        }
        AlignOp::DistributeH => distribute(boxes, 0, &mut out),
        AlignOp::DistributeV => distribute(boxes, 1, &mut out),
    }
    out
}

/// Equal gaps along one axis (`axis` 0 = x, 1 = y). The extreme boxes stay where they are.
fn distribute(boxes: &[[f64; 4]], axis: usize, out: &mut [(f64, f64)]) {
    let n = boxes.len();
    if n < 3 {
        return;
    }
    let (lo, hi) = (axis, axis + 2);
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| boxes[a][lo].total_cmp(&boxes[b][lo]).then(a.cmp(&b)));
    let (first, last) = (idx[0], idx[n - 1]);
    let inner = &idx[1..n - 1];
    let sizes: f64 = inner.iter().map(|&i| boxes[i][hi] - boxes[i][lo]).sum();
    let gap = (boxes[last][lo] - boxes[first][hi] - sizes) / (n - 1) as f64;
    let mut cursor = boxes[first][hi];
    for &i in inner {
        let new_lo = cursor + gap;
        let d = new_lo - boxes[i][lo];
        if axis == 0 {
            out[i].0 = d;
        } else {
            out[i].1 = d;
        }
        cursor = new_lo + (boxes[i][hi] - boxes[i][lo]);
    }
}

fn rect4(r: emath::Rect) -> [f64; 4] {
    [r.min.x as f64, r.min.y as f64, r.max.x as f64, r.max.y as f64]
}

/// Indices of the footprints with these designators, in the order given (duplicates dropped).
fn footprint_indices(pcb: &Pcb, designators: &[String]) -> Result<Vec<usize>, String> {
    let mut out = vec![];
    for d in designators {
        let i = pcb
            .footprints
            .iter()
            .position(|f| f.designator == *d)
            .ok_or_else(|| format!("No component with designator '{d}' on this PCB"))?;
        if !out.contains(&i) {
            out.push(i);
        }
    }
    Ok(out)
}

/// Aligns or distributes footprints by their courtyard boxes (`fp_bbox`). Needs at least two.
/// Locked footprints take part in the reference box but are not moved. Returns the number moved.
pub fn align_footprints(pcb: &mut Pcb, designators: &[String], op: AlignOp) -> Result<usize, String> {
    let idx = footprint_indices(pcb, designators)?;
    if idx.len() < 2 {
        return Err("Align needs at least two components".into());
    }
    let boxes: Vec<[f64; 4]> = idx.iter().map(|&i| rect4(fp_bbox(pcb, &pcb.footprints[i]))).collect();
    let offs = align(&boxes, op);
    let mut moved = 0;
    for (&i, (dx, dy)) in idx.iter().zip(offs) {
        let fp = &mut pcb.footprints[i];
        if fp.locked || (dx == 0.0 && dy == 0.0) {
            continue;
        }
        fp.pos[0] += Nm::from_mm(dx);
        fp.pos[1] += Nm::from_mm(dy);
        moved += 1;
    }
    Ok(moved)
}

/// Moves footprints so their origins sit on the nearest multiple of `grid` (exact integer nm).
/// Locked footprints are skipped. Returns the number moved.
pub fn align_to_grid(pcb: &mut Pcb, designators: &[String], grid: Nm) -> Result<usize, String> {
    if grid.0 <= 0 {
        return Err("The grid must be a positive distance".into());
    }
    let idx = footprint_indices(pcb, designators)?;
    let g = grid.0;
    let snap = |v: Nm| {
        let (q, r) = (v.0.div_euclid(g), v.0.rem_euclid(g));
        Nm(if 2 * r >= g { q + 1 } else { q } * g)
    };
    let mut moved = 0;
    for i in idx {
        let fp = &mut pcb.footprints[i];
        if fp.locked {
            continue;
        }
        let new = [snap(fp.pos[0]), snap(fp.pos[1])];
        if new != fp.pos {
            fp.pos = new;
            moved += 1;
        }
    }
    Ok(moved)
}

/// Aligns or distributes schematic parts by their symbol boxes (`world_bbox`). Needs at least two.
/// A designator that names several parts (multi-part symbols) puts each of those parts in the group.
/// Returns the number of parts moved.
pub fn align_parts(sheet: &mut Sheet, designators: &[String], op: AlignOp) -> Result<usize, String> {
    let mut idx: Vec<usize> = vec![];
    for d in designators {
        let found: Vec<usize> = sheet.parts.iter().enumerate().filter(|(_, p)| p.designator == *d).map(|(i, _)| i).collect();
        if found.is_empty() {
            return Err(format!("No part with designator '{d}' on this schematic"));
        }
        for i in found {
            if !idx.contains(&i) {
                idx.push(i);
            }
        }
    }
    if idx.len() < 2 {
        return Err("Align needs at least two parts".into());
    }
    let boxes: Vec<[f64; 4]> = idx.iter().map(|&i| rect4(world_bbox(sheet, &sheet.parts[i]))).collect();
    let offs = align(&boxes, op);
    let mut moved = 0;
    for (&i, (dx, dy)) in idx.iter().zip(offs) {
        if dx == 0.0 && dy == 0.0 {
            continue;
        }
        let p = &mut sheet.parts[i];
        p.pos[0] += dx as f32;
        p.pos[1] += dy as f32;
        moved += 1;
    }
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{demo_pcb, demo_sheet};

    fn close(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    /// A 2x2 box at (0,0), a 4x1 box at (10,5) and a 3x3 box at (20,-2).
    fn three() -> Vec<[f64; 4]> {
        vec![[0.0, 0.0, 2.0, 2.0], [10.0, 5.0, 14.0, 6.0], [20.0, -2.0, 23.0, 1.0]]
    }

    #[test]
    fn left_and_right_edges() {
        // Leftmost min x is 0.
        let o = align(&three(), AlignOp::Left);
        assert!(close(o[0], (0.0, 0.0)) && close(o[1], (-10.0, 0.0)) && close(o[2], (-20.0, 0.0)));
        // Rightmost max x is 23.
        let o = align(&three(), AlignOp::Right);
        assert!(close(o[0], (21.0, 0.0)) && close(o[1], (9.0, 0.0)) && close(o[2], (0.0, 0.0)));
    }

    #[test]
    fn top_and_bottom_edges() {
        // Smallest min y is -2 (third box).
        let o = align(&three(), AlignOp::Top);
        assert!(close(o[0], (0.0, -2.0)) && close(o[1], (0.0, -7.0)) && close(o[2], (0.0, 0.0)));
        // Largest max y is 6 (second box).
        let o = align(&three(), AlignOp::Bottom);
        assert!(close(o[0], (0.0, 4.0)) && close(o[1], (0.0, 0.0)) && close(o[2], (0.0, 5.0)));
    }

    #[test]
    fn centres_go_to_the_centre_of_the_group() {
        // Group x range 0..23, centre 11.5: centres are 1, 12 and 21.5.
        let o = align(&three(), AlignOp::HCenter);
        assert!(close(o[0], (10.5, 0.0)) && close(o[1], (-0.5, 0.0)) && close(o[2], (-10.0, 0.0)));
        // Group y range -2..6, centre 2: centres are 1, 5.5 and -0.5.
        let o = align(&three(), AlignOp::VCenter);
        assert!(close(o[0], (0.0, 1.0)) && close(o[1], (0.0, -3.5)) && close(o[2], (0.0, 2.5)));
    }

    #[test]
    fn distribute_three_boxes_with_equal_gaps() {
        // x: extremes at 0 and 20 (the 2-wide box at 0 and the 3-wide box at 20 stay), the 4-wide box in
        // the middle: gap = (20 - 2 - 4) / 2 = 7, so it moves to 9..13.
        let o = align(&three(), AlignOp::DistributeH);
        assert!(close(o[0], (0.0, 0.0)) && close(o[1], (-1.0, 0.0)) && close(o[2], (0.0, 0.0)));
        // y: extremes are the 3-tall box at -2 and the 1-tall box at 5; the 2-tall box at 0 goes to 2..4,
        // a gap of 1 on both sides.
        let b = [[0.0, -2.0, 3.0, 1.0], [0.0, 0.0, 2.0, 2.0], [0.0, 5.0, 1.0, 6.0]];
        let o = align(&b, AlignOp::DistributeV);
        assert!(close(o[0], (0.0, 0.0)) && close(o[1], (0.0, 2.0)) && close(o[2], (0.0, 0.0)));
    }

    /// Applies offsets to boxes and returns the resulting boxes.
    fn moved(boxes: &[[f64; 4]], offs: &[(f64, f64)]) -> Vec<[f64; 4]> {
        boxes.iter().zip(offs).map(|(b, o)| [b[0] + o.0, b[1] + o.1, b[2] + o.0, b[3] + o.1]).collect()
    }

    #[test]
    fn distribute_with_unequal_sizes_keeps_gaps_equal() {
        // Widths 1, 4, 1, 2 spanning 0..22 with the ends fixed.
        let b = [[0.0, 0.0, 1.0, 1.0], [3.0, 0.0, 7.0, 1.0], [8.0, 0.0, 9.0, 1.0], [20.0, 0.0, 22.0, 1.0]];
        let out = moved(&b, &align(&b, AlignOp::DistributeH));
        // Ends unchanged.
        assert!((out[0][0] - 0.0).abs() < 1e-9 && (out[3][2] - 22.0).abs() < 1e-9);
        let gaps: Vec<f64> = out.windows(2).map(|w| w[1][0] - w[0][2]).collect();
        let want = (20.0 - 1.0 - 5.0) / 3.0;
        assert!(gaps.iter().all(|g| (g - want).abs() < 1e-9), "gaps {gaps:?}");
    }

    #[test]
    fn distribute_needs_three_and_handles_empty() {
        let two = [[0.0, 0.0, 1.0, 1.0], [5.0, 0.0, 6.0, 1.0]];
        assert!(align(&two, AlignOp::DistributeH).iter().all(|o| *o == (0.0, 0.0)));
        assert!(align(&[], AlignOp::Left).is_empty());
    }

    fn designators(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn pcb_pos(pcb: &Pcb, des: &str) -> (f64, f64) {
        let f = pcb.footprints.iter().find(|f| f.designator == des).unwrap();
        (f.pos[0].mm64(), f.pos[1].mm64())
    }

    #[test]
    fn board_left_moves_only_the_named_footprint() {
        let mut pcb = demo_pcb();
        let before: Vec<(f64, f64)> = ["SW1", "U1", "R1", "R2", "C1"].iter().map(|d| pcb_pos(&pcb, d)).collect();
        // R1 and R2 are the same footprint, so the left-edge offset is exactly 24 - 56 = -32 mm.
        let n = align_footprints(&mut pcb, &designators(&["R1", "R2"]), AlignOp::Left).unwrap();
        assert_eq!(n, 1);
        assert!((pcb_pos(&pcb, "R2").0 - 24.0).abs() < 1e-3);
        assert!((pcb_pos(&pcb, "R2").1 - 30.0).abs() < 1e-9);
        assert_eq!(pcb_pos(&pcb, "R1"), before[2]);
        for (k, d) in ["SW1", "U1", "C1"].iter().enumerate() {
            let i = [0, 1, 4][k];
            assert_eq!(pcb_pos(&pcb, d), before[i]);
        }
    }

    #[test]
    fn board_top_aligns_the_courtyards_not_the_origins() {
        let mut pcb = demo_pcb();
        // U1 (DIP-8) and J1 (HDR-1x4, rotated) have different courtyards: after Top their min y must match.
        align_footprints(&mut pcb, &designators(&["U1", "J1"]), AlignOp::Top).unwrap();
        let top = |d: &str| {
            let f = pcb.footprints.iter().find(|f| f.designator == d).unwrap();
            fp_bbox(&pcb, f).min.y
        };
        assert!((top("U1") - top("J1")).abs() < 1e-3);
    }

    #[test]
    fn board_distribute_keeps_the_extremes() {
        let mut pcb = demo_pcb();
        let (sw1, sw2) = (pcb_pos(&pcb, "SW1"), pcb_pos(&pcb, "SW2"));
        // SW1 (x 14) and SW2 (x 66) are the extremes; R1 (24) and U1 (40) go in between.
        let n = align_footprints(&mut pcb, &designators(&["SW1", "SW2", "R1", "U1"]), AlignOp::DistributeH).unwrap();
        assert!(n >= 1);
        assert_eq!(pcb_pos(&pcb, "SW1"), sw1);
        assert_eq!(pcb_pos(&pcb, "SW2"), sw2);
        let xs: Vec<f64> = ["SW1", "R1", "U1", "SW2"].iter().map(|d| pcb_pos(&pcb, d).0).collect();
        assert!(xs.windows(2).all(|w| w[1] > w[0]), "not in order: {xs:?}");
    }

    #[test]
    fn board_errors() {
        let mut pcb = demo_pcb();
        assert!(align_footprints(&mut pcb, &designators(&["R1", "NOPE"]), AlignOp::Left).is_err());
        assert!(align_footprints(&mut pcb, &designators(&["R1"]), AlignOp::Left).is_err());
        assert!(align_footprints(&mut pcb, &designators(&["R1", "R1"]), AlignOp::Left).is_err());
    }

    #[test]
    fn board_locked_footprint_is_not_moved() {
        let mut pcb = demo_pcb();
        let r2 = pcb.footprints.iter().position(|f| f.designator == "R2").unwrap();
        pcb.footprints[r2].locked = true;
        let before = pcb_pos(&pcb, "R2");
        let n = align_footprints(&mut pcb, &designators(&["R1", "R2"]), AlignOp::Left).unwrap();
        assert_eq!(n, 0);
        assert_eq!(pcb_pos(&pcb, "R2"), before);
    }

    #[test]
    fn align_to_grid_snaps_origins_to_the_grid() {
        let mut pcb = demo_pcb();
        let r1 = pcb.footprints.iter().position(|f| f.designator == "R1").unwrap();
        pcb.footprints[r1].pos = [Nm::from_mm(24.1), Nm::from_mm(30.2)];
        // 0.25 mm grid: 24.1 -> 24.00 (96.4 rounds to 96), 30.2 -> 30.25 (120.8 rounds to 121).
        let n = align_to_grid(&mut pcb, &designators(&["R1", "C1"]), Nm::from_mm(0.25)).unwrap();
        assert_eq!(n, 1, "C1 is already on the grid");
        assert_eq!(pcb.footprints[r1].pos, [Nm::from_mm(24.0), Nm::from_mm(30.25)]);
    }

    #[test]
    fn align_to_grid_skips_locked_and_checks_grid() {
        let mut pcb = demo_pcb();
        let sw1 = pcb.footprints.iter().position(|f| f.designator == "SW1").unwrap();
        pcb.footprints[sw1].pos = [Nm::from_mm(14.1), Nm::from_mm(14.1)];
        pcb.footprints[sw1].locked = true;
        assert_eq!(align_to_grid(&mut pcb, &designators(&["SW1"]), Nm::from_mm(0.25)).unwrap(), 0);
        assert_eq!(pcb.footprints[sw1].pos, [Nm::from_mm(14.1), Nm::from_mm(14.1)]);
        assert!(align_to_grid(&mut pcb, &designators(&["SW1"]), Nm(0)).is_err());
        assert!(align_to_grid(&mut pcb, &designators(&["NOPE"]), Nm::from_mm(0.25)).is_err());
    }

    #[test]
    fn sheet_top_aligns_symbol_boxes_and_moves_only_named_parts() {
        let mut sheet = demo_sheet();
        let before_u1 = sheet.parts.iter().find(|p| p.designator == "U1").unwrap().pos;
        let r2_top = world_bbox(&sheet, sheet.parts.iter().find(|p| p.designator == "R2").unwrap()).min.y;
        let n = align_parts(&mut sheet, &designators(&["R2", "D1"]), AlignOp::Top).unwrap();
        assert!(n <= 1);
        let d1 = sheet.parts.iter().find(|p| p.designator == "D1").unwrap();
        assert!((world_bbox(&sheet, d1).min.y - r2_top).abs() < 1e-3);
        assert_eq!(sheet.parts.iter().find(|p| p.designator == "U1").unwrap().pos, before_u1);
    }

    #[test]
    fn sheet_distribute_v_keeps_gaps_equal() {
        let mut sheet = demo_sheet();
        let names = designators(&["R1", "C1", "U1"]);
        align_parts(&mut sheet, &names, AlignOp::DistributeV).unwrap();
        let mut boxes: Vec<[f64; 4]> = names
            .iter()
            .map(|d| {
                let r = world_bbox(&sheet, sheet.parts.iter().find(|p| p.designator == *d).unwrap());
                [r.min.x as f64, r.min.y as f64, r.max.x as f64, r.max.y as f64]
            })
            .collect();
        boxes.sort_by(|a, b| a[1].total_cmp(&b[1]));
        let gaps: Vec<f64> = boxes.windows(2).map(|w| w[1][1] - w[0][3]).collect();
        assert!((gaps[0] - gaps[1]).abs() < 1e-3, "gaps {gaps:?}");
    }

    #[test]
    fn sheet_errors() {
        let mut sheet = demo_sheet();
        assert!(align_parts(&mut sheet, &designators(&["R1", "NOPE"]), AlignOp::Left).is_err());
        assert!(align_parts(&mut sheet, &designators(&["R1"]), AlignOp::Left).is_err());
    }
}
