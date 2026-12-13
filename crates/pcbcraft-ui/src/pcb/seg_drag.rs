//! Drag of a single selected track segment or board line in the Select tool (the editor side of
//! `board::drag_seg`).
//!
//! The drag keeps the board as it was when the press started. Each frame the board is rebuilt from that
//! copy with the offset the pointer has reached so far, so the shape never drifts. The first frame that
//! changes the board puts the copy on the undo stack: one drag is one undo step.

use super::edit::push_undo;
use super::{PcbSel, PcbState};
use crate::board::drag_seg;
use crate::model::Pcb;
use crate::units::{Nm, Pt};
use eframe::egui::Pos2;

/// A segment or line drag in progress.
#[derive(Clone, Debug)]
pub struct SegDrag {
    /// The board when the press started.
    pub start: Pcb,
    /// The object grabbed, as it was at the press (its index in `start`).
    pub grabbed: PcbSel,
    /// The object as it is now (its index can change when the track gains a joint).
    pub cur: PcbSel,
    /// The pointer position at the press, in board millimetres.
    pub press: Pos2,
    /// The offset applied to `start` last frame.
    pub applied: Pt,
    /// True once the start board is on the undo stack.
    pub pushed: bool,
}

fn endpoints(pcb: &Pcb, sel: PcbSel) -> Option<(Pt, Pt)> {
    match sel {
        PcbSel::TrackSeg(t, k) => {
            let p = &pcb.tracks.get(t)?.points;
            Some((*p.get(k)?, *p.get(k + 1)?))
        }
        PcbSel::Line(i) => pcb.lines.get(i).map(|l| (l.a, l.b)),
        _ => None,
    }
}

/// Starts a drag of `sel` at the pointer `press` (board mm). None for objects other than a track
/// segment or a board line, and for segments that have no length.
pub fn begin(pcb: &Pcb, sel: PcbSel, press: Pos2) -> Option<SegDrag> {
    let (a, b) = endpoints(pcb, sel)?;
    if a == b {
        return None;
    }
    Some(SegDrag {
        start: pcb.clone(),
        grabbed: sel,
        cur: sel,
        press,
        applied: [Nm::ZERO; 2],
        pushed: false,
    })
}

/// The offset for the pointer at `mouse`: the part of its move across the grabbed object, snapped to
/// `grid` (mm). None when the object is gone from the start board.
fn offset(sd: &SegDrag, mouse: Pos2, grid: f32) -> Option<Pt> {
    let (a, b) = endpoints(&sd.start, sd.grabbed)?;
    let e = [b[0].mm() - a[0].mm(), b[1].mm() - a[1].mm()];
    let l = (e[0] * e[0] + e[1] * e[1]).sqrt();
    if l <= 0.0 {
        return None;
    }
    let n = [-e[1] / l, e[0] / l];
    let raw = [mouse.x - sd.press.x, mouse.y - sd.press.y];
    let across = raw[0] * n[0] + raw[1] * n[1];
    let s = if grid > 0.0 { (across / grid).round() * grid } else { across };
    Some([Nm::from_mm_f32(n[0] * s), Nm::from_mm_f32(n[1] * s)])
}

/// Moves the board for the pointer at `mouse` (board mm). Returns true when the board changed. The
/// selection follows the moved object.
pub fn step(pcb: &mut Pcb, st: &mut PcbState, mouse: Pos2, grid: f32) -> bool {
    let Some(mut sd) = st.seg_drag.take() else { return false };
    let Some(delta) = offset(&sd, mouse, grid) else {
        st.seg_drag = Some(sd);
        return false;
    };
    if delta == sd.applied {
        st.seg_drag = Some(sd);
        return false;
    }
    *pcb = sd.start.clone();
    let moved = match sd.grabbed {
        PcbSel::TrackSeg(t, k) => drag_seg::drag_track_segment(pcb, t, k, delta).map(|k2| PcbSel::TrackSeg(t, k2)),
        PcbSel::Line(i) => drag_seg::drag_line(pcb, i, delta).then_some(PcbSel::Line(i)),
        _ => None,
    };
    if let Some(new) = moved {
        if !sd.pushed {
            push_undo(&sd.start, st);
            sd.pushed = true;
        }
        // The selection (and the multi list holding it) follow the moved object.
        for s in st.multi.iter_mut() {
            if *s == sd.cur {
                *s = new;
            }
        }
        st.sel = new;
        sd.cur = new;
    } else {
        // The move can't be made: the board stays as it was at the press.
        *pcb = sd.start.clone();
    }
    sd.applied = delta;
    st.seg_drag = Some(sd);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track};
    use eframe::egui::pos2;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![p(0.0, 0.0), p(0.0, 10.0), p(10.0, 10.0), p(10.0, 0.0)],
            net: crate::model::NetId(1),
        });
        pcb
    }

    #[test]
    fn a_drag_rebuilds_from_the_start_board_and_is_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 1);
        st.seg_drag = begin(&pcb, PcbSel::TrackSeg(0, 1), pos2(5.0, 10.0));
        // The pointer moves 3 mm up, then back to 1 mm: the second frame must not keep the first offset.
        assert!(step(&mut pcb, &mut st, pos2(5.0, 13.0), 0.1));
        assert_eq!(pcb.tracks[0].points[1][1].mm(), 13.0);
        assert!(step(&mut pcb, &mut st, pos2(5.0, 11.0), 0.1));
        assert_eq!(pcb.tracks[0].points.len(), 4);
        assert_eq!(pcb.tracks[0].points[1][1].mm(), 11.0);
        assert_eq!(pcb.tracks[0].points[2][1].mm(), 11.0);
        assert_eq!(st.undo.len(), 1, "one undo step for the whole drag");
        assert_eq!(st.sel, PcbSel::TrackSeg(0, 1));
        // The undo step is the board before the drag.
        assert_eq!(st.undo[0].tracks[0].points.len(), 4);
        assert_eq!(st.undo[0].tracks[0].points[1][1].mm(), 10.0);
    }

    #[test]
    fn a_pointer_move_along_the_segment_changes_nothing() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.seg_drag = begin(&pcb, PcbSel::TrackSeg(0, 1), pos2(5.0, 10.0));
        assert!(!step(&mut pcb, &mut st, pos2(8.0, 10.0), 0.1));
        assert!(st.undo.is_empty());
    }

    #[test]
    fn only_segments_and_lines_start_a_drag() {
        let pcb = board();
        assert!(begin(&pcb, PcbSel::Track(0), pos2(0.0, 0.0)).is_none());
        assert!(begin(&pcb, PcbSel::TrackSeg(0, 1), pos2(0.0, 0.0)).is_some());
        assert!(begin(&pcb, PcbSel::Line(0), pos2(0.0, 0.0)).is_none(), "there is no line on this board");
    }
}
