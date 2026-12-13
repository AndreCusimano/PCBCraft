//! Reference point first: Move (M), Mirror (X / Y) and Rotate (Space) of a board selection take a
//! reference point that the user picks on the canvas, marked by a cross at the pointer.
//!
//! - Move: the first click picks the point; the selection then follows the pointer so the point stays under it,
//!   and the next click drops it. Esc or a right-click puts it back where it was.
//! - Mirror X / Y: the click picks the point on the mirror line; the selection mirrors about it.
//! - Rotate: the click picks the centre; the selection turns a quarter turn counter-clockwise about it.
//!
//! Each run is one undo step (the board before the run is kept in `RefPick::start`). While a selection is dragged
//! with the left button, Space turns it and X / Y mirror it about the grab point (`drag_turn`, `drag_mirror`).
//! The state is plain data over the board, so the tests run without the canvas; `input`, `space` and `draw` are
//! called from `pcb/mod.rs`.

use super::edit::push_undo_snapshot;
use super::guides::{snap_cursor, snap_move};
use super::selection::{self, locked_count, locked_skipped_notice};
use super::{PView, PcbSel, PcbState, PcbTool};
use crate::model::{MirrorAxis, Pcb};
use crate::ui_kit::pal;
use crate::units::{pt_from_mm_f32, Nm, Pt};
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Painter, Pos2, Rect, Response, Stroke};

/// What a reference-point pick does with the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefOp {
    Move,
    MirrorX,
    MirrorY,
    Rotate,
}

/// A pick in progress: the selection and the board before it, the picked point (None until the first click)
/// and, for Move, the offset applied so far.
#[derive(Clone, Debug)]
pub struct RefPick {
    pub op: RefOp,
    pub sels: Vec<PcbSel>,
    pub start: Pcb,
    pub picked: Option<Pt>,
    pub applied: Pt,
}

const PICK_PROMPT: &str = "Pick the reference point";

fn pt_of(p: Pos2) -> Pt {
    pt_from_mm_f32([p.x, p.y])
}

/// Starts a pick for `op` on the selection of the Select tool. Nothing starts with no selection or while a pick or a
/// Place Selected Components run is on. The board does not change until the pick is made. The 3D view has no board
/// plane to pick on: there Rotate and the mirrors act at once about the centre of the selection (Move does nothing).
/// Returns whether the board changed (only in that 3D case).
pub fn begin(pcb: &mut Pcb, st: &mut PcbState, op: RefOp) -> bool {
    let sels = selection::selected(st);
    if sels.is_empty() || st.ref_pick.is_some() || st.reposition.is_some() {
        return false;
    }
    if st.view3d {
        return match op {
            RefOp::Move => false,
            RefOp::Rotate => super::edit::rotate_selected(pcb, st),
            RefOp::MirrorX => direct_mirror(pcb, st, MirrorAxis::X),
            RefOp::MirrorY => direct_mirror(pcb, st, MirrorAxis::Y),
        };
    }
    st.ref_pick = Some(RefPick {
        op,
        sels,
        start: pcb.clone(),
        picked: None,
        applied: [Nm::ZERO; 2],
    });
    st.notice = Some(PICK_PROMPT.into());
    false
}

/// A mirror about the grid-snapped centre of the selection, at once (the 3D view's X / Y). One undo step.
fn direct_mirror(pcb: &mut Pcb, st: &mut PcbState, axis: MirrorAxis) -> bool {
    let sels = selection::selected(st);
    let Some(c) = selection::turn_centre(pcb, &sels) else { return false };
    let before = pcb.clone();
    if selection::mirror_all(pcb, &sels, c, axis) {
        push_undo_snapshot(before, st);
        return true;
    }
    false
}

/// X / Y in the Select tool: a group drag mirrors about its grab point; a single dragged object is not mirrored
/// (nothing happens); otherwise the Mirror pick starts. Returns whether the board changed.
pub fn key_mirror(pcb: &mut Pcb, st: &mut PcbState, axis: MirrorAxis) -> bool {
    if st.ref_pick.is_some() {
        return false;
    }
    if st.multi_drag.group.is_some() {
        return drag_mirror(pcb, st, axis);
    }
    if st.drag.is_none() {
        let op = if axis == MirrorAxis::X { RefOp::MirrorX } else { RefOp::MirrorY };
        return begin(pcb, st, op);
    }
    false
}

/// Esc or a right-click: a Move that moved is put back to the board before it; the pick ends with no undo step.
/// Returns true when the board changed.
pub fn cancel(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let Some(rp) = st.ref_pick.take() else { return false };
    st.notice = None;
    if rp.applied != [Nm::ZERO; 2] {
        *pcb = rp.start;
        return true;
    }
    false
}

/// A click at `w` (board mm): picks the point of a pick that has none, drops a Move, or applies a Mirror or Rotate
/// about the point. One undo step per run. Returns true when the board changed.
pub fn click(pcb: &mut Pcb, st: &mut PcbState, w: Pos2, zoom: f32) -> bool {
    let Some(rp) = st.ref_pick.as_mut() else { return false };
    let p = pt_of(snap_cursor(pcb, w, zoom));
    if rp.op == RefOp::Move && rp.picked.is_none() {
        rp.picked = Some(p);
        rp.applied = [Nm::ZERO; 2];
        return false;
    }
    let Some(rp) = st.ref_pick.take() else { return false };
    st.notice = None;
    let changed = match rp.op {
        RefOp::Move => rp.applied != [Nm::ZERO; 2],
        RefOp::MirrorX => selection::mirror_all(pcb, &rp.sels, p, MirrorAxis::X),
        RefOp::MirrorY => selection::mirror_all(pcb, &rp.sels, p, MirrorAxis::Y),
        RefOp::Rotate => selection::rotate_all(pcb, &rp.sels, p, super::space_turn_deg(st.flip)),
    };
    st.notice = locked_skipped_notice(locked_count(pcb, &rp.sels));
    if changed {
        push_undo_snapshot(rp.start, st);
    }
    changed
}

/// Move after the point is picked: the selection moves so the point stays under the pointer (snapped with the
/// guides and the grid; pads are not a target, as the moved pads would hold the point where it is).
/// Returns true when the board changed.
pub fn follow(pcb: &mut Pcb, st: &mut PcbState, w: Pos2, zoom: f32) -> bool {
    let Some(rp) = st.ref_pick.as_mut() else { return false };
    let (RefOp::Move, Some(anchor)) = (rp.op, rp.picked) else { return false };
    let want_p = pt_of(snap_move(pcb, w, zoom));
    let want = [want_p[0] - anchor[0], want_p[1] - anchor[1]];
    let inc = [want[0] - rp.applied[0], want[1] - rp.applied[1]];
    if inc == [Nm::ZERO; 2] {
        return false;
    }
    rp.applied = want;
    selection::translate_all(pcb, &rp.sels, inc)
}

/// The canvas input of a pick, called once per frame while one runs. A tool change or a right-click ends it (a
/// Move is put back); the pointer follows a Move; a click picks or drops. Returns whether the board changed.
pub fn input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, cursor: Option<Pos2>, zoom: f32) -> bool {
    if st.tool != PcbTool::Select || resp.secondary_clicked() {
        return cancel(pcb, st);
    }
    let Some(w) = cursor else { return false };
    let mut changed = follow(pcb, st, w, zoom);
    if resp.clicked() {
        changed |= click(pcb, st, w, zoom);
    }
    changed
}

/// The point a drag turns and mirrors about: the grab point, where the press went on the selection.
fn grab_point(st: &PcbState) -> Option<Pt> {
    let (sg, applied) = st.multi_drag.group?;
    let s = pt_of(sg);
    Some([s[0] + applied[0], s[1] + applied[1]])
}

/// Runs `op` on the group drag about its grab point. The drag's undo snapshot (taken with its first change) is
/// recorded before the first change of the board, and kept when `op` changes nothing.
fn drag_op(pcb: &mut Pcb, st: &mut PcbState, op: impl FnOnce(&mut Pcb, &[PcbSel], Pt) -> bool) -> bool {
    let Some(c) = grab_point(st) else { return false };
    let sels = selection::selected(st);
    let before = st.drag.as_mut().and_then(|d| d.1.take());
    if op(pcb, &sels, c) {
        if let Some(b) = before {
            push_undo_snapshot(b, st);
        }
        true
    } else {
        if let (Some(b), Some(d)) = (before, st.drag.as_mut()) {
            d.1 = Some(b);
        }
        false
    }
}

/// Space while a selection is dragged as a group: turns the dragged objects a quarter turn about the grab point.
pub fn drag_turn(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let deg = super::space_turn_deg(st.flip);
    drag_op(pcb, st, |pcb, sels, c| selection::rotate_all(pcb, sels, c, deg))
}

/// X / Y while a selection is dragged as a group: mirrors the dragged objects about the grab point. A single
/// footprint (or any single dragged object) is not mirrored: its drag is not a group, so this does nothing.
pub fn drag_mirror(pcb: &mut Pcb, st: &mut PcbState, axis: MirrorAxis) -> bool {
    drag_op(pcb, st, |pcb, sels, c| selection::mirror_all(pcb, sels, c, axis))
}

/// Space in the Select tool. Ends nothing and does nothing special while a pick runs. In a group drag it turns the
/// dragged objects; in a single-object drag it turns that object as before; otherwise it starts the Rotate pick.
pub fn space(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if st.ref_pick.is_some() {
        return false;
    }
    if st.multi_drag.group.is_some() {
        return drag_turn(pcb, st);
    }
    if st.drag.is_some() {
        return super::edit::rotate_selected(pcb, st);
    }
    begin(pcb, st, RefOp::Rotate)
}

/// The pick's status line, drawn at the bottom centre of the canvas.
pub fn status_line(rp: &RefPick) -> String {
    match (rp.op, rp.picked) {
        (RefOp::Move, None) => format!("{PICK_PROMPT} to move from: the selection follows the pointer. Esc or right-click cancels"),
        (RefOp::Move, Some(_)) => "Click to drop the selection. Esc or right-click puts it back".into(),
        (RefOp::MirrorX, _) => format!("{PICK_PROMPT} on the mirror line (left to right). Esc cancels"),
        (RefOp::MirrorY, _) => format!("{PICK_PROMPT} on the mirror line (top to bottom). Esc cancels"),
        (RefOp::Rotate, _) => format!("{PICK_PROMPT} to turn about. Esc cancels"),
    }
}

/// Paints the cross at the snapped pointer and the status line while a pick runs.
pub fn draw(p: &Painter, pv: &PView, rect: Rect, pcb: &Pcb, st: &PcbState, hover: Option<Pos2>, zoom: f32) {
    let Some(rp) = st.ref_pick.as_ref() else { return };
    if let Some(w) = hover {
        let snapped = if rp.picked.is_some() {
            snap_move(pcb, w, zoom)
        } else {
            snap_cursor(pcb, w, zoom)
        };
        let c = pv.s(snapped);
        let (arm, col) = (9.0_f32, pal::ACCENT);
        let stroke = Stroke::new(1.5_f32, col);
        p.line_segment([c + vec2(-arm, 0.0), c + vec2(arm, 0.0)], stroke);
        p.line_segment([c + vec2(0.0, -arm), c + vec2(0.0, arm)], stroke);
        p.circle_stroke(c, 3.0_f32, Stroke::new(1.0_f32, Color32::WHITE));
    }
    let text = status_line(rp);
    let galley = p.layout_no_wrap(text.clone(), FontId::proportional(13.0), pal::TEXT);
    let size = galley.size() + vec2(16.0, 10.0);
    let at = pos2(rect.center().x - size.x / 2.0, rect.bottom() - 110.0 - size.y);
    let bg = Rect::from_min_size(at, size);
    p.rect_filled(bg, 4.0, Color32::from_rgba_unmultiplied(0x2e, 0x2e, 0x2e, 0xe6));
    p.text(
        pos2(bg.min.x + 8.0, bg.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        pal::TEXT,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Footprint, Pcb, Track, Via};
    use crate::model::{Layer, NetId};

    fn mm(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    fn p(x: f32, y: f32) -> Pos2 {
        pos2(x, y)
    }

    /// Snapping off: a pick lands exactly where the test clicks.
    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.snap_to = crate::model::SnapTargets {
            pads: false,
            grid: false,
            guides: false,
        };
        pcb
    }

    fn via(x: f64, y: f64) -> Via {
        Via {
            pos: mm(x, y),
            dia: Nm::from_mm(0.8),
            hole: Nm::from_mm(0.4),
            net: NetId::NONE,
            ..Default::default()
        }
    }

    fn fp_at(x: f64, y: f64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 1,
            footprint: "RES-0603".into(),
            designator: "R1".into(),
            comment: String::new(),
            pos: mm(x, y),
            rot_deg: 0.0,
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

    fn track(a: (f64, f64), b: (f64, f64)) -> Track {
        Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![mm(a.0, a.1), mm(b.0, b.1)],
            net: NetId::NONE,
        }
    }

    fn select(st: &mut PcbState, list: Vec<PcbSel>) {
        selection::select_list(st, list);
    }

    #[test]
    fn move_picks_then_follows_the_pointer_and_one_click_drops_it_as_one_undo_step() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        begin(&mut pcb, &mut st, RefOp::Move);
        assert!(st.ref_pick.is_some());
        // The first click picks the point (10, 10): nothing moves yet.
        assert!(!click(&mut pcb, &mut st, p(10.0, 10.0), 1.0));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0));
        // The pointer goes to (14, 12): the via follows by (4, 2) so the point is under the pointer.
        assert!(follow(&mut pcb, &mut st, p(14.0, 12.0), 1.0));
        assert_eq!(pcb.vias[0].pos, mm(14.0, 12.0));
        // Dropping: the board changed, and one undo step restores the start.
        assert!(click(&mut pcb, &mut st, p(14.0, 12.0), 1.0));
        assert!(st.ref_pick.is_none());
        assert_eq!(st.undo.len(), 1);
        assert_eq!(pcb.vias[0].pos, mm(14.0, 12.0));
        let before = st.undo.pop().unwrap();
        assert_eq!(before.vias[0].pos, mm(10.0, 10.0));
    }

    #[test]
    fn escape_during_a_move_restores_the_selection_and_records_nothing() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        pcb.tracks.push(track((0.0, 0.0), (5.0, 0.0)));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Track(0)]);
        begin(&mut pcb, &mut st, RefOp::Move);
        click(&mut pcb, &mut st, p(10.0, 10.0), 1.0);
        follow(&mut pcb, &mut st, p(20.0, 3.0), 1.0);
        assert_eq!(pcb.vias[0].pos, mm(20.0, 3.0));
        assert!(cancel(&mut pcb, &mut st));
        assert!(st.ref_pick.is_none());
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0));
        assert_eq!(pcb.tracks[0].points, vec![mm(0.0, 0.0), mm(5.0, 0.0)]);
        assert!(st.undo.is_empty());
    }

    #[test]
    fn cancelling_a_move_before_the_pick_changes_nothing() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        begin(&mut pcb, &mut st, RefOp::Move);
        assert!(!cancel(&mut pcb, &mut st));
        assert!(st.ref_pick.is_none());
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0));
    }

    #[test]
    fn mirror_x_mirrors_about_the_picked_vertical_line_in_one_undo_step() {
        let mut pcb = board();
        pcb.vias.push(via(20.0, 5.0));
        pcb.footprints.push(fp_at(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Fp(0)]);
        begin(&mut pcb, &mut st, RefOp::MirrorX);
        assert!(click(&mut pcb, &mut st, p(15.0, 0.0), 1.0));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 5.0));
        assert_eq!(pcb.footprints[0].pos, mm(20.0, 10.0));
        assert_eq!(pcb.footprints[0].rot_deg, 180.0);
        assert_eq!(st.undo.len(), 1);
        assert!(st.ref_pick.is_none());
    }

    #[test]
    fn mirror_y_mirrors_about_the_picked_horizontal_line() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 5.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        begin(&mut pcb, &mut st, RefOp::MirrorY);
        assert!(click(&mut pcb, &mut st, p(0.0, 15.0), 1.0));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 25.0));
    }

    #[test]
    fn rotate_turns_a_quarter_counter_clockwise_about_the_picked_point() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        begin(&mut pcb, &mut st, RefOp::Rotate);
        // Centre (12, 10): the via 2 mm left of it goes below it on the unflipped screen (9 o'clock to 6 o'clock).
        assert!(click(&mut pcb, &mut st, p(12.0, 10.0), 1.0));
        assert_eq!(pcb.vias[0].pos, mm(12.0, 12.0));
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn a_pick_with_no_selection_does_not_start() {
        let mut pcb = board();
        let mut st = PcbState::new();
        begin(&mut pcb, &mut st, RefOp::Rotate);
        assert!(st.ref_pick.is_none());
    }

    #[test]
    fn space_during_a_pick_does_nothing_special() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        begin(&mut pcb, &mut st, RefOp::Move);
        click(&mut pcb, &mut st, p(10.0, 10.0), 1.0);
        assert!(!space(&mut pcb, &mut st));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0));
        assert!(st.ref_pick.is_some());
    }

    #[test]
    fn space_with_a_selection_starts_the_rotate_pick() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0)]);
        assert!(!space(&mut pcb, &mut st));
        assert_eq!(st.ref_pick.as_ref().map(|r| r.op), Some(RefOp::Rotate));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 10.0), "the board waits for the pick");
    }

    #[test]
    fn the_3d_view_turns_at_once_about_the_selection_centre_without_a_pick() {
        let mut pcb = board();
        pcb.grid = Nm::from_mm(1.0);
        pcb.vias.push(via(10.0, 0.0));
        pcb.vias.push(via(20.0, 0.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Via(1)]);
        st.view3d = true;
        // Rotate: the group turns about its centre (15, 0) with no pick; one undo step.
        assert!(begin(&mut pcb, &mut st, RefOp::Rotate));
        assert!(st.ref_pick.is_none());
        assert_eq!(pcb.vias[0].pos, mm(15.0, 5.0));
        assert_eq!(pcb.vias[1].pos, mm(15.0, -5.0));
        assert_eq!(st.undo.len(), 1);
        // Mirror X about the same centre: the pair swaps sides of x = 15.
        assert!(begin(&mut pcb, &mut st, RefOp::MirrorX));
        assert_eq!(pcb.vias[0].pos, mm(15.0, 5.0));
        assert_eq!(st.undo.len(), 2);
        // Move does nothing in 3D.
        assert!(!begin(&mut pcb, &mut st, RefOp::Move));
        assert!(st.ref_pick.is_none());
    }

    #[test]
    fn a_group_drag_turns_about_the_grab_point_and_the_drag_goes_on() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 0.0));
        pcb.vias.push(via(10.0, 4.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Via(1)]);
        // The drag grabbed at (10, 0), not moved yet; the snapshot waits for the first change.
        st.drag = Some((eframe::egui::Vec2::ZERO, Some(pcb.clone())));
        st.multi_drag.group = Some((p(10.0, 0.0), [Nm::ZERO; 2]));
        assert!(drag_turn(&mut pcb, &mut st));
        // Turned about (10, 0) counter-clockwise on the screen: the via 4 mm below the grab point goes to 3 o'clock.
        assert_eq!(pcb.vias[1].pos, mm(14.0, 0.0));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 0.0), "the grab point stays put");
        assert_eq!(st.undo.len(), 1, "the drag's snapshot is the undo step of the turn");
        assert!(st.drag.as_ref().is_some_and(|d| d.1.is_none()));
        // A second turn in the same drag adds no undo step; the drag goes on with the pointer.
        assert!(drag_turn(&mut pcb, &mut st));
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn a_group_drag_after_a_move_turns_about_the_grab_point_under_the_pointer() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 0.0));
        pcb.vias.push(via(20.0, 0.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Via(1)]);
        st.drag = Some((eframe::egui::Vec2::ZERO, Some(pcb.clone())));
        // Grabbed at (10, 0) and moved by (2, 3): the grab point is now at (12, 3).
        st.multi_drag.group = Some((p(10.0, 0.0), [Nm::from_mm(2.0), Nm::from_mm(3.0)]));
        pcb.vias[0].pos = mm(12.0, 3.0);
        pcb.vias[1].pos = mm(22.0, 3.0);
        assert!(drag_turn(&mut pcb, &mut st));
        assert_eq!(pcb.vias[0].pos, mm(12.0, 3.0), "the point under the pointer does not move");
        assert_eq!(pcb.vias[1].pos, mm(12.0, -7.0));
    }

    #[test]
    fn a_group_drag_mirrors_about_the_grab_point() {
        let mut pcb = board();
        pcb.vias.push(via(10.0, 0.0));
        pcb.vias.push(via(14.0, 0.0));
        pcb.footprints.push(fp_at(10.0, 0.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Via(0), PcbSel::Via(1), PcbSel::Fp(0)]);
        st.drag = Some((eframe::egui::Vec2::ZERO, Some(pcb.clone())));
        st.multi_drag.group = Some((p(10.0, 0.0), [Nm::ZERO; 2]));
        assert!(drag_mirror(&mut pcb, &mut st, MirrorAxis::X));
        assert_eq!(pcb.vias[0].pos, mm(10.0, 0.0));
        assert_eq!(pcb.vias[1].pos, mm(6.0, 0.0));
        assert_eq!(pcb.footprints[0].pos, mm(10.0, 0.0));
        assert_eq!(pcb.footprints[0].rot_deg, 180.0, "the footprint turns to the mirrored angle, it is not flipped");
        assert!(!pcb.footprints[0].bottom);
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn a_single_dragged_footprint_is_not_mirrored_by_x_or_y() {
        let mut pcb = board();
        pcb.footprints.push(fp_at(10.0, 10.0));
        let mut st = PcbState::new();
        select(&mut st, vec![PcbSel::Fp(0)]);
        st.drag = Some((eframe::egui::Vec2::ZERO, Some(pcb.clone())));
        assert!(!drag_mirror(&mut pcb, &mut st, MirrorAxis::X));
        assert!(!drag_mirror(&mut pcb, &mut st, MirrorAxis::Y));
        assert_eq!(pcb.footprints[0].pos, mm(10.0, 10.0));
        assert_eq!(pcb.footprints[0].rot_deg, 0.0);
        assert!(st.undo.is_empty());
        assert!(st.drag.as_ref().is_some_and(|d| d.1.is_some()), "the drag keeps its snapshot");
    }
}
