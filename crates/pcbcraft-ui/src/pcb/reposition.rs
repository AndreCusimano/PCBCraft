//! Place Selected Components: the footprints linked to the
//! selected schematic components are queued in designator order and attached to the cursor one at a
//! time. A click places the attached footprint and attaches the next one; Esc or a right-click stops
//! and leaves the rest where they were. Each placement is one undo step.
//!
//! The queue logic is plain data over the board (`queue_for`, `start`, `click`, `stop`), so it is
//! testable without the canvas; the canvas calls `input` once per frame while a run is active.

use super::edit::push_undo_snapshot;
use super::PcbState;
use crate::model::{Footprint, Pcb};
use crate::output::bom::natural_cmp;
use crate::units::{pt_from_mm_f32, Pt};
use eframe::egui::{Pos2, Response};

/// The placement-relevant pose of a footprint: restored when a run stops before its placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pos: Pt,
    rot_deg: f32,
    bottom: bool,
}

impl Pose {
    fn of(f: &Footprint) -> Self {
        Pose {
            pos: f.pos,
            rot_deg: f.rot_deg,
            bottom: f.bottom,
        }
    }
    fn apply(self, f: &mut Footprint) {
        f.pos = self.pos;
        f.rot_deg = self.rot_deg;
        f.bottom = self.bottom;
    }
}

/// The footprints of a run in placement order: (footprint index, designator at queue time). The
/// designator guards the index: a footprint that is no longer there is skipped.
pub type Queue = Vec<(usize, String)>;

/// A running Place Selected Components: the queue, the footprint on the cursor and the counts.
#[derive(Clone, Debug)]
pub struct Reposition {
    queue: Queue,
    /// The next queue entry to attach.
    next: usize,
    /// The footprint on the cursor: its index, and its pose before the run moved it.
    attached: Option<(usize, Pose)>,
    /// Designator of the footprint on the cursor (status bar).
    current: String,
    placed: usize,
    total: usize,
}

/// The queue for the footprints `idx` of `pcb`: natural designator order, duplicates dropped, and the
/// locked ones left out (their designators are returned for the message).
pub fn queue_for(pcb: &Pcb, idx: &[usize]) -> (Queue, Vec<String>) {
    let mut items: Vec<(usize, String, bool)> = Vec::new();
    for &i in idx {
        if items.iter().any(|(j, _, _)| *j == i) {
            continue;
        }
        if let Some(f) = pcb.footprints.get(i) {
            items.push((i, f.designator.clone(), f.locked));
        }
    }
    items.sort_by(|a, b| natural_cmp(&a.1, &b.1).then(a.0.cmp(&b.0)));
    let locked = items.iter().filter(|x| x.2).map(|x| x.1.clone()).collect();
    let queue = items.into_iter().filter(|x| !x.2).map(|(i, d, _)| (i, d)).collect();
    (queue, locked)
}

impl Reposition {
    /// Attaches the next footprint of the queue that is still there and not locked. Returns false
    /// when the queue is used up.
    fn attach_next(&mut self, pcb: &Pcb) -> bool {
        while self.next < self.queue.len() {
            let (i, des) = self.queue[self.next].clone();
            self.next += 1;
            if let Some(f) = pcb.footprints.get(i).filter(|f| f.designator == des && !f.locked) {
                self.attached = Some((i, Pose::of(f)));
                self.current = des;
                return true;
            }
        }
        self.attached = None;
        false
    }
}

/// The status bar text of a run: "Placing R3 (3 of 12) - click to place, Esc to stop".
pub fn status_line(rp: &Reposition) -> String {
    format!("Placing {} ({} of {}) — click to place, Esc to stop", rp.current, rp.placed + 1, rp.total)
}

/// Starts a run over the footprints `queue` and attaches the first one. Returns the number of
/// footprints to place (0 starts nothing).
pub fn start(pcb: &Pcb, st: &mut PcbState, queue: Queue) -> usize {
    if queue.is_empty() {
        return 0;
    }
    let total = queue.len();
    let mut rp = Reposition {
        queue,
        next: 0,
        attached: None,
        current: String::new(),
        placed: 0,
        total,
    };
    if !rp.attach_next(pcb) {
        return 0;
    }
    st.reposition = Some(rp);
    total
}

/// Moves the footprint on the cursor to `cursor`. Returns whether it moved.
pub fn follow(pcb: &mut Pcb, st: &PcbState, cursor: Pos2) -> bool {
    let Some(rp) = st.reposition.as_ref() else { return false };
    let Some((i, _)) = rp.attached else { return false };
    let Some(f) = pcb.footprints.get_mut(i) else { return false };
    let pos = pt_from_mm_f32([cursor.x, cursor.y]);
    if f.pos == pos {
        return false;
    }
    f.pos = pos;
    true
}

/// Places the footprint on the cursor (one undo step: the board as it was before the run moved it)
/// and attaches the next one. The run ends when the queue is used up. Returns whether the board changed.
pub fn click(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let Some(mut rp) = st.reposition.take() else { return false };
    let Some((i, orig)) = rp.attached else {
        st.reposition = None;
        return false;
    };
    // The undo snapshot is the board with this footprint back at its pose before the run.
    let mut before = pcb.clone();
    if let Some(f) = before.footprints.get_mut(i) {
        orig.apply(f);
    }
    push_undo_snapshot(before, st);
    rp.placed += 1;
    if !rp.attach_next(pcb) {
        // Queue used up: the run is over.
        st.reposition = None;
    } else {
        st.reposition = Some(rp);
    }
    true
}

/// Stops the run (Esc, right-click, undo). The footprint on the cursor goes back to its pose before the
/// run; the placed ones stay and the rest are left where they were. Returns whether the board changed.
pub fn stop(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let Some(rp) = st.reposition.take() else { return false };
    match rp.attached {
        Some((i, orig)) => {
            if let Some(f) = pcb.footprints.get_mut(i) {
                let changed = Pose::of(f) != orig;
                orig.apply(f);
                return changed;
            }
            false
        }
        None => false,
    }
}

/// Space turns the footprint on the cursor (the same step as Space while placing a component).
pub fn turn(pcb: &mut Pcb, st: &PcbState) -> bool {
    let Some((i, _)) = st.reposition.as_ref().and_then(|rp| rp.attached) else {
        return false;
    };
    match pcb.footprints.get_mut(i) {
        Some(f) => {
            f.rot_deg = (f.rot_deg + super::space_turn_deg(st.flip)).rem_euclid(360.0);
            true
        }
        None => false,
    }
}

/// L flips the footprint on the cursor to the other side of the board.
pub fn flip_side(pcb: &mut Pcb, st: &PcbState) -> bool {
    let Some((i, _)) = st.reposition.as_ref().and_then(|rp| rp.attached) else {
        return false;
    };
    match pcb.footprints.get_mut(i) {
        Some(f) => {
            f.bottom = !f.bottom;
            true
        }
        None => false,
    }
}

/// Paints the run's status line in a box at the top left of the canvas (the status bar of the board).
pub fn draw_status(p: &eframe::egui::Painter, rect: eframe::egui::Rect, st: &PcbState) {
    use eframe::egui::{pos2, vec2, Align2, Color32, FontId};
    let Some(rp) = st.reposition.as_ref() else { return };
    let text = status_line(rp);
    // Bottom centre of the canvas, clear of the floating toolbar at the top and the layer bar at the bottom.
    let galley = p.layout_no_wrap(text.clone(), FontId::proportional(13.0), crate::ui_kit::pal::TEXT);
    let size = galley.size() + vec2(16.0, 10.0);
    let at = pos2(rect.center().x - size.x / 2.0, rect.bottom() - 110.0 - size.y);
    let bg = eframe::egui::Rect::from_min_size(at, size);
    p.rect_filled(bg, 4.0, Color32::from_rgba_unmultiplied(0x2e, 0x2e, 0x2e, 0xe6));
    p.text(
        pos2(bg.min.x + 8.0, bg.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        crate::ui_kit::pal::TEXT,
    );
}

/// The canvas input of a run, in place of the tool's input: follows the cursor, places on a click,
/// stops on a right-click, and turns or flips with Space and L. Returns whether the board changed.
pub fn input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, cursor: Option<Pos2>, keys: (bool, bool)) -> bool {
    let mut changed = false;
    let (space, l) = keys;
    if space {
        changed |= turn(pcb, st);
    }
    if l {
        changed |= flip_side(pcb, st);
    }
    if let Some(c) = cursor {
        changed |= follow(pcb, st, c);
    }
    if resp.secondary_clicked() {
        return stop(pcb, st) | changed;
    }
    if resp.clicked() {
        changed |= click(pcb, st);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcb::edit;

    fn fp(des: &str, locked: bool) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid: 0,
            footprint: "R_0603".into(),
            designator: des.into(),
            comment: String::new(),
            pos: pt_from_mm_f32([1.0, 1.0]),
            rot_deg: 0.0,
            bottom: false,
            component: String::new(),
            locked,
            pad_nets: vec![],
            sch_uid: 0,
            designator_style: None,
            designator_offset: None,
            designator_rot: 0.0,
            show_designator: None,
            hide_comment: false,
        }
    }

    fn board(des: &[(&str, bool)]) -> Pcb {
        let mut p = Pcb::default();
        p.footprints = des.iter().map(|(d, l)| fp(d, *l)).collect();
        p
    }

    fn cursor_at(x: f32, y: f32) -> Pos2 {
        Pos2::new(x, y)
    }

    #[test]
    fn queue_is_in_natural_designator_order() {
        let pcb = board(&[("R10", false), ("R2", false), ("C1", false), ("R1", false)]);
        let (q, locked) = queue_for(&pcb, &[0, 1, 2, 3]);
        let names: Vec<&str> = q.iter().map(|(_, d)| d.as_str()).collect();
        assert_eq!(names, vec!["C1", "R1", "R2", "R10"]);
        assert!(locked.is_empty());
    }

    #[test]
    fn queue_skips_locked_footprints_and_reports_them() {
        let pcb = board(&[("R1", false), ("R2", true), ("R3", false)]);
        let (q, locked) = queue_for(&pcb, &[2, 1, 0, 1]);
        let names: Vec<&str> = q.iter().map(|(_, d)| d.as_str()).collect();
        assert_eq!(names, vec!["R1", "R3"], "the duplicate of R2 is dropped too");
        assert_eq!(locked, vec!["R2".to_string()]);
    }

    #[test]
    fn a_run_attaches_places_and_ends_with_the_queue() {
        let mut pcb = board(&[("R1", false), ("R2", false), ("R3", false)]);
        let mut st = PcbState::new();
        let (q, _) = queue_for(&pcb, &[0, 1, 2]);
        assert_eq!(start(&pcb, &mut st, q), 3);
        let rp = st.reposition.as_ref().unwrap();
        assert_eq!(status_line(rp), "Placing R1 (1 of 3) — click to place, Esc to stop");

        assert!(follow(&mut pcb, &st, cursor_at(5.0, 6.0)));
        assert!(click(&mut pcb, &mut st));
        assert_eq!(
            status_line(st.reposition.as_ref().unwrap()),
            "Placing R2 (2 of 3) — click to place, Esc to stop"
        );
        assert_eq!(pcb.footprints[0].pos, pt_from_mm_f32([5.0, 6.0]));

        assert!(click(&mut pcb, &mut st));
        assert_eq!(
            status_line(st.reposition.as_ref().unwrap()),
            "Placing R3 (3 of 3) — click to place, Esc to stop"
        );
        assert!(click(&mut pcb, &mut st));
        assert!(st.reposition.is_none(), "the queue used up ends the run");
        assert!(!click(&mut pcb, &mut st), "a click with no run changes nothing");
    }

    #[test]
    fn each_placement_is_one_undo_step_and_undo_restores_the_pose() {
        let mut pcb = board(&[("R1", false), ("R2", false)]);
        let mut st = PcbState::new();
        let (q, _) = queue_for(&pcb, &[0, 1]);
        start(&pcb, &mut st, q);
        follow(&mut pcb, &st, cursor_at(3.0, 3.0));
        click(&mut pcb, &mut st);
        follow(&mut pcb, &st, cursor_at(8.0, 8.0));
        click(&mut pcb, &mut st);
        assert_eq!(st.undo.len(), 2, "one step per placement");
        assert_eq!(pcb.footprints[1].pos, pt_from_mm_f32([8.0, 8.0]));

        assert!(edit::undo(&mut pcb, &mut st));
        assert_eq!(pcb.footprints[1].pos, pt_from_mm_f32([1.0, 1.0]), "last placement undone");
        assert_eq!(pcb.footprints[0].pos, pt_from_mm_f32([3.0, 3.0]), "the earlier one stays");
    }

    #[test]
    fn stop_restores_the_attached_footprint_and_keeps_the_placed_ones() {
        let mut pcb = board(&[("R1", false), ("R2", false), ("R3", false)]);
        let mut st = PcbState::new();
        let (q, _) = queue_for(&pcb, &[0, 1, 2]);
        start(&pcb, &mut st, q);
        follow(&mut pcb, &st, cursor_at(4.0, 4.0));
        click(&mut pcb, &mut st);
        // R2 is on the cursor: rotate and move it, then stop.
        assert!(turn(&mut pcb, &st));
        follow(&mut pcb, &st, cursor_at(9.0, 9.0));
        assert!(stop(&mut pcb, &mut st));
        assert!(st.reposition.is_none());
        assert_eq!(pcb.footprints[0].pos, pt_from_mm_f32([4.0, 4.0]), "placed stays");
        assert_eq!(pcb.footprints[1].pos, pt_from_mm_f32([1.0, 1.0]), "attached one goes back");
        assert_eq!(pcb.footprints[1].rot_deg, 0.0);
        assert_eq!(pcb.footprints[2].pos, pt_from_mm_f32([1.0, 1.0]), "the rest never moved");
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn l_flips_the_attached_footprint_and_space_turns_it() {
        let mut pcb = board(&[("R1", false)]);
        let mut st = PcbState::new();
        let (q, _) = queue_for(&pcb, &[0]);
        start(&pcb, &mut st, q);
        assert!(flip_side(&mut pcb, &st));
        assert!(pcb.footprints[0].bottom);
        assert!(turn(&mut pcb, &st));
        assert_eq!(pcb.footprints[0].rot_deg, 270.0, "a turn of -90 from 0 on the unflipped board");
    }

    #[test]
    fn a_footprint_removed_during_the_run_is_skipped() {
        let mut pcb = board(&[("R1", false), ("R2", false), ("R3", false)]);
        let mut st = PcbState::new();
        let (q, _) = queue_for(&pcb, &[0, 1, 2]);
        start(&pcb, &mut st, q);
        // R2 is gone before the first placement: index 1 now holds R3, so R2's entry no longer matches
        // and R3's index is out of range. The run ends after R1 without touching the other footprints.
        pcb.footprints.remove(1);
        assert!(click(&mut pcb, &mut st));
        assert!(st.reposition.is_none());
        assert_eq!(pcb.footprints.len(), 2);
    }
}
