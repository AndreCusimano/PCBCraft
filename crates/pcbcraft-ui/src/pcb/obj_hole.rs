//! The editor side of `pcb_geom/obj_hole.rs`: the items that draw, read the editor state or test it. The rest is re-exported.

use super::edit::push_undo;
use super::{PView, PcbSel, PcbState};
use crate::model::*;
pub(crate) use crate::pcb_geom::obj_hole::*;
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, Nm};
use eframe::egui::{vec2, Color32, Painter, Pos2, Response, Shape, Stroke};

/// A closed outline drawn as dashes.
pub(super) fn dashed_closed(p: &Painter, pts: &[Pos2], col: Color32) {
    let stroke = Stroke::new(1.0_f32, col);
    let (mut on, mut left) = (true, DASH);
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        let len = a.distance(b);
        if len < 1e-6 {
            continue;
        }
        let dir = (b - a) / len;
        let mut t = 0.0_f32;
        while t < len {
            let step = left.min(len - t);
            if on {
                p.line_segment([a + dir * t, a + dir * (t + step)], stroke);
            }
            t += step;
            left -= step;
            if left <= 1e-4 {
                on = !on;
                left = if on { DASH } else { GAP };
            }
        }
    }
}

/// Draws every hole of the board (2D view, after the layers, so it shows whatever the copper).
/// Holes are filled with the Pad Holes colour, as pad holes are on the board and in the footprint canvas;
/// `copper` is the Top layer colour, for the copper ring of a plated hole.
pub(super) fn draw(p: &Painter, pv: &PView, pcb: &Pcb, copper: Color32) {
    let col = super::draw2d::PAD_HOLE;
    for h in &pcb.holes {
        let (a, b) = ends_mm(h);
        let (a, b) = (pv.s(p2(a)), pv.s(p2(b)));
        let r = h.diameter.mm() / 2.0 * pv.z();
        // Keep-out ring: dashed, outside the hole.
        if h.fab.keepout > Nm::ZERO {
            let ko = h.fab.keepout.mm() * pv.z();
            dashed_closed(p, &stadium_pts(a, b, r + ko, CAP_SEG), col);
        }
        // Plated: a copper ring just outside the wall.
        if h.fab.plated {
            p.add(Shape::closed_line(stadium_pts(a, b, r + 1.5, CAP_SEG), Stroke::new(1.5_f32, copper)));
        }
        p.add(Shape::convex_polygon(stadium_pts(a, b, r, CAP_SEG), col, Stroke::NONE));
        if a == b {
            // Centre cross, a little past the edge, as on a drill drawing (and the tool's icon).
            let c = a;
            let (x, s) = (r + 3.0_f32.max(r * 0.25), Stroke::new(1.0_f32, Color32::from_gray(0xd0)));
            p.line_segment([c - vec2(x, 0.0), c + vec2(x, 0.0)], s);
            p.line_segment([c - vec2(0.0, x), c + vec2(0.0, x)], s);
        }
    }
}

/// Highlight of the selected hole: an outline just outside it.
pub(super) fn draw_selection(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, hl: Color32) {
    let PcbSel::Hole(i) = sel else { return };
    let Some(h) = pcb.holes.get(i) else { return };
    let (a, b) = ends_mm(h);
    let r = h.diameter.mm() / 2.0 * pv.z() + 3.0;
    p.add(Shape::closed_line(stadium_pts(pv.s(p2(a)), pv.s(p2(b)), r, CAP_SEG), Stroke::new(1.5_f32, hl)));
}

/// Clicks of the Hole tool: each click places a hole of the remembered diameter and selects it.
pub(super) fn place_input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, at: Option<Pos2>, changed: &mut bool) {
    if !resp.clicked() {
        return;
    }
    let Some(p) = at else { return };
    push_undo(pcb, st);
    pcb.holes.push(BoardHole {
        shape: HoleShape::Round,
        fab: HoleFab::default(),
        net: NetId::NONE,
        locked: false,
        pos: pt_from_mm_f32([p.x, p.y]),
        diameter: Nm::from_mm_f32(st.hole_dia),
    });
    st.sel = PcbSel::Hole(pcb.holes.len() - 1);
    *changed = true;
}

#[cfg(test)]
mod tests {
    /// The hole under the point: the first of `hits`.
    fn hit(pcb: &Pcb, w: Pos2, tol: f32) -> Option<usize> {
        hits(pcb, w, tol).first().copied()
    }

    use super::*;
    use crate::pcb::selection;
    use crate::units::Nm;

    fn board_with_hole() -> Pcb {
        let mut pcb = Pcb {
            board_w: Nm::from_mm(40.0),
            board_h: Nm::from_mm(30.0),
            ..Pcb::default()
        };
        pcb.holes.push(BoardHole {
            shape: crate::model::HoleShape::Round,
            fab: crate::model::HoleFab::default(),
            net: crate::model::NetId::NONE,
            locked: false,
            pos: [Nm::from_mm(10.0), Nm::from_mm(12.0)],
            diameter: Nm::from_mm(3.2),
        });
        pcb
    }

    #[test]
    fn hole_is_hit_inside_its_diameter_only() {
        let pcb = board_with_hole();
        assert_eq!(hit(&pcb, Pos2::new(10.0, 12.0), 0.0), Some(0));
        assert_eq!(hit(&pcb, Pos2::new(11.5, 12.0), 0.0), Some(0), "1.6 mm radius");
        assert_eq!(hit(&pcb, Pos2::new(11.7, 12.0), 0.0), None);
        assert_eq!(hit(&pcb, Pos2::new(11.7, 12.0), 0.3), Some(0), "the tolerance widens the hit");
        let b = bbox(&pcb, 0).unwrap();
        assert!((b.width() - 3.2).abs() < 1e-4);
    }

    #[test]
    fn slot_is_hit_along_its_whole_length() {
        let mut pcb = board_with_hole();
        // A 2 mm wide slot of 8 mm overall along x, from (10,12): its centre line runs x 7..13.
        pcb.holes[0].diameter = Nm::from_mm(2.0);
        pcb.holes[0].shape = HoleShape::Slot {
            length: Nm::from_mm(8.0),
            rot_deg: 0.0,
        };
        assert_eq!(hit(&pcb, Pos2::new(12.5, 12.0), 0.0), Some(0), "near the far end");
        assert_eq!(hit(&pcb, Pos2::new(7.5, 12.0), 0.0), Some(0), "near the near end");
        assert_eq!(hit(&pcb, Pos2::new(10.0, 13.5), 0.0), None, "outside the width");
        assert_eq!(hit(&pcb, Pos2::new(14.5, 12.0), 0.0), None, "past the round end");
        let b = bbox(&pcb, 0).unwrap();
        assert!((b.width() - 8.0).abs() < 1e-4 && (b.height() - 2.0).abs() < 1e-4, "{b:?}");
    }

    #[test]
    fn hole_round_trips_through_serde_and_old_boards_load_without_it() {
        let pcb = board_with_hole();
        let text = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&text).unwrap();
        assert_eq!(back.holes, pcb.holes);
        assert_eq!(back.holes[0].diameter, Nm::from_mm(3.2));

        let mut v = serde_json::to_value(Pcb::default()).unwrap();
        v.as_object_mut().unwrap().remove("holes");
        let old: Pcb = serde_json::from_value(v).unwrap();
        assert!(old.holes.is_empty());
    }

    #[test]
    fn hole_is_selectable_and_moves_deletes_and_copies() {
        let mut pcb = board_with_hole();
        let mut st = PcbState::new();
        assert!(selection::exists(&pcb, PcbSel::Hole(0)));
        assert!(!selection::exists(&pcb, PcbSel::Hole(1)));
        assert!(selection::all_objects(&pcb).contains(&PcbSel::Hole(0)));

        // Move by 2 mm in x.
        assert!(selection::translate_all(&mut pcb, &[PcbSel::Hole(0)], [Nm::from_mm(2.0), Nm::ZERO]));
        assert_eq!(pcb.holes[0].pos[0], Nm::from_mm(12.0));

        // Copy and paste it back: a second hole with the same diameter, moved away.
        let items = selection::copy_objects(&pcb, &[PcbSel::Hole(0)]);
        assert!(selection::paste_objects(&mut pcb, &mut st, &items, Some(Pos2::new(30.0, 20.0))));
        assert_eq!(pcb.holes.len(), 2);
        assert_eq!(pcb.holes[1].diameter, Nm::from_mm(3.2));
        assert_eq!(st.sel, PcbSel::Hole(1));

        // Delete the first one.
        assert_eq!(selection::delete_objects(&mut pcb, &[PcbSel::Hole(0)]), 1);
        assert_eq!(pcb.holes.len(), 1);
        // The pasted copy sits centred on the paste point.
        let (x, y) = (pcb.holes[0].pos[0].mm(), pcb.holes[0].pos[1].mm());
        assert!((x - 30.0).abs() < 1e-3 && (y - 20.0).abs() < 1e-3, "at {x}, {y}");
    }
}
