//! Drag of one vertex of a selected track or board line, and the split of a selected segment at a Ctrl (or
//! Cmd) press (the editor side of `board::vertex_edit`).
//!
//! As in `seg_drag`, the drag keeps the board as it was when it started and rebuilds it each frame from that
//! copy, so the shape never drifts. One drag is one undo step; a split at the press and the drag after it
//! are one step too (the undo entry is the board before the split).
//!
//! With several tracks selected, the end of each other selected track on the same side as the grabbed end
//! moves by the same delta (the stretch). After a drag or a move of selected tracks, two collinear segments
//! that now meet end to end are merged (`board::track_merge`), and the selection follows.

use super::edit::push_undo;
use super::{selection, PView, PcbSel, PcbState};
use crate::board::track_merge::{self, MergeMap};
use crate::board::vertex_edit::{self as ve, Vertex};
use crate::canvas::hover_cursor;
use crate::model::Pcb;
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Stroke, StrokeKind};

/// A vertex drag in progress.
#[derive(Clone, Debug)]
pub struct VertDrag {
    /// The board the drag rebuilds from (already split, when the drag began with a split).
    pub start: Pcb,
    /// The vertex grabbed, as it is in `start`.
    pub grabbed: Vertex,
    /// The other selected tracks' ends that move by the same delta as `grabbed` (see `stretch_targets`).
    pub stretch: Vec<Vertex>,
    /// True once the board before the drag is on the undo stack.
    pub pushed: bool,
    /// The point the vertex was last moved to.
    pub last: Option<Pt>,
}

/// The vertices of the selection that show a handle: every point of a track, the two ends of a segment or a
/// board line. Empty for other objects.
pub fn handles(pcb: &Pcb, sel: PcbSel) -> Vec<Vertex> {
    match sel {
        PcbSel::Track(t) => pcb
            .tracks
            .get(t)
            .map(|tr| (0..tr.points.len()).map(|k| Vertex::Track { track: t, k }).collect())
            .unwrap_or_default(),
        PcbSel::TrackSeg(t, k) => match pcb.tracks.get(t) {
            Some(tr) if k + 1 < tr.points.len() => vec![Vertex::Track { track: t, k }, Vertex::Track { track: t, k: k + 1 }],
            _ => vec![],
        },
        PcbSel::Line(i) if i < pcb.lines.len() => vec![Vertex::Line { line: i, end_b: false }, Vertex::Line { line: i, end_b: true }],
        _ => vec![],
    }
}

/// True for a whole track or a track segment.
fn is_track(s: PcbSel) -> bool {
    matches!(s, PcbSel::Track(_) | PcbSel::TrackSeg(..))
}

/// The selected objects that show handles: the primary one (any kind) and the other selected tracks.
/// Locked objects show none.
fn handle_sels(pcb: &Pcb, st: &PcbState) -> Vec<PcbSel> {
    let mut sels = vec![st.sel];
    sels.extend(selection::selected(st).into_iter().filter(|s| *s != st.sel && is_track(*s)));
    sels.retain(|s| !selection::is_locked(pcb, *s));
    sels
}

/// The handle of the selection under the board point `w` (mm) within `tol`, the nearest one when several are.
pub fn handle_at(pcb: &Pcb, sel: PcbSel, w: Pos2, tol: f32) -> Option<Vertex> {
    handles(pcb, sel)
        .into_iter()
        .filter_map(|v| {
            let [x, y] = pt_mm(ve::pos(pcb, v)?);
            let d = Pos2::new(x, y).distance(w);
            (d <= tol).then_some((v, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(v, _)| v)
}

/// The pointer cursor over a track or line handle: the resize cursor along the track (or line) at a path end, the
/// all-scroll cross at a track's middle vertex (see `hover_cursor::vertex_cursor`). None when the vertex is gone.
pub fn handle_cursor(pcb: &Pcb, v: Vertex) -> Option<eframe::egui::CursorIcon> {
    let [hx, hy] = pt_mm(ve::pos(pcb, v)?);
    let dirs: Vec<[f32; 2]> = match v {
        Vertex::Track { track, k } => {
            let pts = &pcb.tracks.get(track)?.points;
            [k.checked_sub(1), Some(k + 1)]
                .into_iter()
                .flatten()
                .filter_map(|j| pts.get(j))
                .map(|q| {
                    let [x, y] = pt_mm(*q);
                    [x - hx, y - hy]
                })
                .collect()
        }
        Vertex::Line { line, end_b } => {
            let l = pcb.lines.get(line)?;
            let [x, y] = pt_mm(if end_b { l.a } else { l.b });
            vec![[x - hx, y - hy]]
        }
    };
    Some(hover_cursor::vertex_cursor(&dirs))
}

/// The handle under `w` among the selection's (see `handle_sels`), the nearest one when several are.
pub fn handle_in_selection(pcb: &Pcb, st: &PcbState, w: Pos2, tol: f32) -> Option<Vertex> {
    handle_sels(pcb, st)
        .into_iter()
        .flat_map(|s| handles(pcb, s))
        .filter_map(|v| {
            let [x, y] = pt_mm(ve::pos(pcb, v)?);
            let d = Pos2::new(x, y).distance(w);
            (d <= tol).then_some((v, d))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(v, _)| v)
}

/// The end of each other selected track that follows a drag of `grabbed`: on every track, the end farther
/// out along the grabbed segment's direction (away from its neighbour), so for horizontal tracks dragged by
/// their right end, each track's right end. One vertex per track; the grabbed track and locked tracks are
/// left out.
pub fn stretch_targets(pcb: &Pcb, grabbed: Vertex, sels: &[PcbSel]) -> Vec<Vertex> {
    let Vertex::Track { track, k } = grabbed else { return vec![] };
    let Some(t) = pcb.tracks.get(track) else { return vec![] };
    let n = t.points.len();
    if n < 2 {
        return vec![];
    }
    let (g, nb) = (t.points[k], if k + 1 < n { t.points[k + 1] } else { t.points[k - 1] });
    if g == nb {
        return vec![];
    }
    let d = [(g[0].0 - nb[0].0) as f64, (g[1].0 - nb[1].0) as f64];
    let proj = |q: Pt| (q[0].0 - g[0].0) as f64 * d[0] + (q[1].0 - g[1].0) as f64 * d[1];
    let mut out: Vec<Vertex> = vec![];
    for s in sels {
        let (ti, cands) = match *s {
            PcbSel::Track(ti) => match pcb.tracks.get(ti) {
                Some(tr) if tr.points.len() >= 2 => (ti, vec![0, tr.points.len() - 1]),
                _ => continue,
            },
            PcbSel::TrackSeg(ti, sk) => match pcb.tracks.get(ti) {
                Some(tr) if sk + 1 < tr.points.len() => (ti, vec![sk, sk + 1]),
                _ => continue,
            },
            _ => continue,
        };
        if ti == track || pcb.tracks[ti].locked || out.iter().any(|v| matches!(v, Vertex::Track { track, .. } if *track == ti)) {
            continue;
        }
        let pts = &pcb.tracks[ti].points;
        if let Some(best) = cands.into_iter().max_by(|&a, &b| proj(pts[a]).total_cmp(&proj(pts[b]))) {
            out.push(Vertex::Track { track: ti, k: best });
        }
    }
    out
}

/// Distance in board mm from `w` to the segment `a`-`b`.
fn dist_to_seg(a: Pt, b: Pt, w: Pos2) -> f32 {
    let [ax, ay] = pt_mm(a);
    let [bx, by] = pt_mm(b);
    let (ex, ey) = (bx - ax, by - ay);
    let l2 = ex * ex + ey * ey;
    let t = if l2 > 0.0 {
        (((w.x - ax) * ex + (w.y - ay) * ey) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (px, py) = (ax + ex * t, ay + ey * t);
    ((w.x - px).powi(2) + (w.y - py).powi(2)).sqrt()
}

/// A drag of vertex `v` while the objects `sels` are selected: the other selected tracks stretch with it.
pub fn begin_with(pcb: &Pcb, v: Vertex, sels: &[PcbSel]) -> VertDrag {
    VertDrag {
        start: pcb.clone(),
        grabbed: v,
        stretch: stretch_targets(pcb, v, sels),
        pushed: false,
        last: None,
    }
}

/// Ctrl/Cmd press on the middle of the selected segment or line `st.sel`, within `tol` (board mm) of it:
/// the object gets a new vertex at the press point, the board is split there, and the drag of that vertex
/// starts. None when the selection is not a segment or line, or the press is not on it (or at its ends).
pub fn split_at_press(pcb: &mut Pcb, st: &mut PcbState, press: Pos2, tol: f32) -> Option<VertDrag> {
    let at = pt_from_mm_f32([press.x, press.y]);
    let (a, b) = match st.sel {
        PcbSel::TrackSeg(t, k) => {
            let p = &pcb.tracks.get(t)?.points;
            (*p.get(k)?, *p.get(k + 1)?)
        }
        PcbSel::Line(i) => {
            let l = pcb.lines.get(i)?;
            (l.a, l.b)
        }
        _ => return None,
    };
    if dist_to_seg(a, b, press) > tol {
        return None;
    }
    let before = pcb.clone();
    let grabbed = match st.sel {
        PcbSel::TrackSeg(t, k) => Vertex::Track {
            track: t,
            k: ve::split_track_segment(pcb, t, k, at)?,
        },
        PcbSel::Line(i) => {
            ve::split_line(pcb, i, at)?;
            Vertex::Line { line: i, end_b: true }
        }
        _ => return None,
    };
    push_undo(&before, st);
    Some(VertDrag {
        start: pcb.clone(),
        grabbed,
        stretch: vec![],
        pushed: true,
        last: None,
    })
}

/// Moves the board for the pointer at `to` (board mm, already snapped by the editor). Returns true when the
/// drag took a step. The first step that moves the vertex puts the board before the drag on the undo stack.
/// The stretch targets move by the same delta as the grabbed vertex (each one unless it already moved with a
/// connected neighbour).
pub fn step(pcb: &mut Pcb, st: &mut PcbState, to: Pos2) -> bool {
    let Some(mut vd) = st.vert_drag.take() else { return false };
    let t = pt_from_mm_f32([to.x, to.y]);
    if vd.last == Some(t) {
        st.vert_drag = Some(vd);
        return false;
    }
    *pcb = vd.start.clone();
    let moved = match vd.grabbed {
        Vertex::Track { track, k } => ve::move_track_vertex(pcb, track, k, t).is_some(),
        Vertex::Line { line, end_b } => ve::move_line_vertex(pcb, line, end_b, t),
    };
    if moved {
        if let Some(old) = ve::pos(&vd.start, vd.grabbed) {
            let delta = [t[0].0 - old[0].0, t[1].0 - old[1].0];
            for v in &vd.stretch {
                let Vertex::Track { track, k } = *v else { continue };
                let Some(o) = ve::pos(&vd.start, *v) else { continue };
                if ve::pos(pcb, *v) != Some(o) {
                    continue;
                }
                ve::move_track_vertex(pcb, track, k, [Nm(o[0].0 + delta[0]), Nm(o[1].0 + delta[1])]);
            }
        }
    }
    vd.last = Some(t);
    if moved && !vd.pushed {
        push_undo(&vd.start, st);
        vd.pushed = true;
    }
    st.vert_drag = Some(vd);
    true
}

/// The selection object `s` after a merge.
fn remap_sel(map: &MergeMap, s: PcbSel) -> PcbSel {
    match s {
        PcbSel::Track(t) => map.track(t).map_or(s, PcbSel::Track),
        PcbSel::TrackSeg(t, k) => map.seg(t, k).map_or(s, |(nt, nk)| PcbSel::TrackSeg(nt, nk)),
        _ => s,
    }
}

/// The points of the selected tracks, as they are now: the joints a merge after an edit may use.
fn selected_track_points(pcb: &Pcb, sels: &[PcbSel]) -> Vec<Pt> {
    let mut out = vec![];
    for s in sels {
        match *s {
            PcbSel::Track(t) => out.extend(pcb.tracks.get(t).map(|tr| tr.points.clone()).unwrap_or_default()),
            PcbSel::TrackSeg(t, k) => out.extend(
                pcb.tracks
                    .get(t)
                    .and_then(|tr| Some([*tr.points.get(k)?, *tr.points.get(k + 1)?]))
                    .unwrap_or_default(),
            ),
            _ => {}
        }
    }
    out
}

/// After a drag or a move of the selected tracks: merges the collinear pairs that now meet end to end at
/// their points (`track_merge`), and moves the selection onto the merged tracks. True when a merge happened.
pub fn merge_after_edit(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let sels = selection::selected(st);
    let at = selected_track_points(pcb, &sels);
    if at.is_empty() {
        return false;
    }
    let before = pcb.tracks.len();
    let map = track_merge::merge_collinear_tracks(pcb, Some(&at));
    if pcb.tracks.len() == before {
        return false;
    }
    st.sel = remap_sel(&map, st.sel);
    let mut multi: Vec<PcbSel> = vec![];
    for s in st.multi.clone() {
        let n = remap_sel(&map, s);
        if !multi.contains(&n) {
            multi.push(n);
        }
    }
    st.multi = multi;
    true
}

/// The handles of the selected tracks: a white square on each vertex of the primary track or segment, and on
/// the ends of the other selected tracks (the same squares as the polygon handles).
pub fn draw_handles(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    for s in handle_sels(pcb, st) {
        for v in handles(pcb, s) {
            let Some(q) = ve::pos(pcb, v) else { continue };
            let rect = Rect::from_center_size(pv.s(p2(pt_mm(q))), vec2(7.0, 7.0));
            p.rect_filled(rect, 0.0, Color32::WHITE);
            p.rect_stroke(rect, 0.0, Stroke::new(1.2_f32, Color32::from_gray(0x30)), StrokeKind::Inside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Layer, Track};
    use crate::units::Nm;
    use eframe::egui::pos2;

    fn board() -> Pcb {
        let mut pcb = Pcb::default();
        let p = |x: f64, y: f64| [Nm::from_mm(x), Nm::from_mm(y)];
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![p(0.0, 0.0), p(0.0, 10.0), p(10.0, 10.0)],
            net: crate::model::NetId(1),
        });
        pcb
    }

    #[test]
    fn handles_follow_the_selection() {
        let pcb = board();
        assert_eq!(handles(&pcb, PcbSel::TrackSeg(0, 0)).len(), 2);
        assert_eq!(handles(&pcb, PcbSel::Track(0)).len(), 3);
        assert!(handles(&pcb, PcbSel::TrackSeg(0, 2)).is_empty(), "no segment after the last point");
        assert_eq!(
            handle_at(&pcb, PcbSel::TrackSeg(0, 0), pos2(0.1, 10.1), 0.5),
            Some(Vertex::Track { track: 0, k: 1 })
        );
        assert_eq!(handle_at(&pcb, PcbSel::TrackSeg(0, 0), pos2(5.0, 0.0), 0.5), None, "a middle is not a handle");
        assert_eq!(
            handle_at(&pcb, PcbSel::TrackSeg(0, 1), pos2(0.0, 0.0), 0.5),
            None,
            "a vertex of another segment is not shown"
        );
    }

    #[test]
    fn a_drag_rebuilds_from_the_start_board_and_is_one_undo_step() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 0);
        st.vert_drag = Some(begin_with(&pcb, Vertex::Track { track: 0, k: 1 }, &[]));
        assert!(step(&mut pcb, &mut st, pos2(4.0, 12.0)));
        assert_eq!(pcb.tracks[0].points[1], [Nm::from_mm(4.0), Nm::from_mm(12.0)]);
        // A second position replaces the first: the board is rebuilt from the start, not moved twice.
        assert!(step(&mut pcb, &mut st, pos2(6.0, 11.0)));
        assert_eq!(pcb.tracks[0].points[1], [Nm::from_mm(6.0), Nm::from_mm(11.0)]);
        assert!(!step(&mut pcb, &mut st, pos2(6.0, 11.0)), "the same point again changes nothing");
        assert_eq!(st.undo.len(), 1, "one undo step for the whole drag");
        assert_eq!(
            st.undo[0].tracks[0].points[1],
            [Nm::from_mm(0.0), Nm::from_mm(10.0)],
            "the undo step is the board before the drag"
        );
    }

    #[test]
    fn ctrl_press_on_the_middle_splits_and_drags_the_new_vertex() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 0);
        // The press at (0, 4) is on the middle of the first segment (0,0)-(0,10).
        let vd = split_at_press(&mut pcb, &mut st, pos2(0.0, 4.0), 0.5).expect("splits");
        assert_eq!(pcb.tracks[0].points.len(), 4, "the segment became two");
        assert_eq!(vd.grabbed, Vertex::Track { track: 0, k: 1 });
        assert_eq!(st.undo.len(), 1, "the split is on the undo stack");
        assert_eq!(st.undo[0].tracks[0].points.len(), 3, "and the undo step is the board before it");
        st.vert_drag = Some(vd);
        assert!(step(&mut pcb, &mut st, pos2(3.0, 4.0)));
        // The new vertex (index 1) is the one moved; the far end of the old segment stays.
        assert_eq!(pcb.tracks[0].points[1], [Nm::from_mm(3.0), Nm::from_mm(4.0)], "the new vertex is the one moved");
        assert_eq!(pcb.tracks[0].points[2], [Nm::from_mm(0.0), Nm::from_mm(10.0)]);
        assert_eq!(st.undo.len(), 1, "split and drag are one undo step");
    }

    #[test]
    fn a_press_off_the_segment_or_at_its_end_does_not_split() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 0);
        assert!(split_at_press(&mut pcb, &mut st, pos2(3.0, 4.0), 0.5).is_none(), "3 mm off the segment");
        assert!(split_at_press(&mut pcb, &mut st, pos2(0.0, 0.0), 0.5).is_none(), "the end is not a split point");
        assert_eq!(pcb.tracks[0].points.len(), 3, "nothing was split");
        assert!(st.undo.is_empty(), "and nothing was pushed");
        let mut st2 = PcbState::new();
        st2.sel = PcbSel::Track(0);
        assert!(
            split_at_press(&mut pcb, &mut st2, pos2(0.0, 4.0), 0.5).is_none(),
            "only a segment or line splits"
        );
    }

    /// Four horizontal 10 mm tracks, 1 mm apart, nets 1..4, from x = 0 to x = 10.
    fn parallel_board() -> Pcb {
        let mut pcb = Pcb::default();
        for i in 0..4 {
            let y = i as f64;
            pcb.tracks.push(Track {
                locked: false,
                layer: Layer::Top,
                width: Nm::from_mm(0.25),
                points: vec![p(0.0, y), p(10.0, y)],
                net: crate::model::NetId(i as u32 + 1),
            });
        }
        pcb
    }

    fn p(x: f64, y: f64) -> Pt {
        [Nm::from_mm(x), Nm::from_mm(y)]
    }

    #[test]
    fn a_connected_neighbour_end_follows_the_dragged_end() {
        let mut pcb = board();
        // A same-net track starting on the far end (10, 10) of the first track.
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![p(10.0, 10.0), p(20.0, 10.0)],
            net: crate::model::NetId(1),
        });
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 1);
        st.vert_drag = Some(begin_with(&pcb, Vertex::Track { track: 0, k: 2 }, &[]));
        assert!(step(&mut pcb, &mut st, pos2(12.0, 10.0)));
        assert_eq!(pcb.tracks[0].points[2], p(12.0, 10.0));
        assert_eq!(pcb.tracks[1].points[0], p(12.0, 10.0), "the connected neighbour follows");
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn four_parallel_tracks_stretch_by_the_same_delta_at_the_right_end() {
        let mut pcb = parallel_board();
        let sels: Vec<PcbSel> = (0..4).map(PcbSel::Track).collect();
        let mut st = PcbState::new();
        st.sel = PcbSel::Track(0);
        st.multi = sels.clone();
        // The right end of track 0 is its vertex 1; its neighbour is vertex 0, so the drag is outward (+x).
        st.vert_drag = Some(begin_with(&pcb, Vertex::Track { track: 0, k: 1 }, &sels));
        assert_eq!(st.vert_drag.as_ref().map(|v| v.stretch.len()), Some(3), "the other three tracks stretch");
        assert!(step(&mut pcb, &mut st, pos2(11.0, 0.0)));
        for (i, t) in pcb.tracks.iter().enumerate() {
            assert_eq!(t.points[0], p(0.0, i as f64), "the left ends stay");
            assert_eq!(t.points[1], p(11.0, i as f64), "track {i}: right end moved by +1 mm");
        }
        // A second position is rebuilt from the start, not added to the first.
        assert!(step(&mut pcb, &mut st, pos2(10.5, 0.0)));
        assert_eq!(pcb.tracks[3].points[1], p(10.5, 3.0));
        assert_eq!(st.undo.len(), 1, "one undo step for the whole stretch");
        assert_eq!(st.undo[0].tracks[3].points[1], p(10.0, 3.0), "the undo step is the board before the drag");
    }

    #[test]
    fn a_stretch_takes_the_end_on_the_grabbed_side_and_skips_locked_tracks() {
        let mut pcb = parallel_board();
        pcb.tracks[2].locked = true;
        // Dragging the left end of track 0 (vertex 0, neighbour vertex 1) pulls the other left ends.
        let sels = [PcbSel::Track(0), PcbSel::Track(1), PcbSel::Track(2), PcbSel::Track(3)];
        let targets = stretch_targets(&pcb, Vertex::Track { track: 0, k: 0 }, &sels);
        assert_eq!(
            targets,
            vec![Vertex::Track { track: 1, k: 0 }, Vertex::Track { track: 3, k: 0 }],
            "left ends, locked track left out"
        );
        let mut st = PcbState::new();
        st.vert_drag = Some(begin_with(&pcb, Vertex::Track { track: 0, k: 0 }, &sels));
        assert!(step(&mut pcb, &mut st, pos2(-1.0, 0.0)));
        assert_eq!(pcb.tracks[1].points[0], p(-1.0, 1.0));
        assert_eq!(pcb.tracks[2].points[0], p(0.0, 2.0), "locked track unchanged");
    }

    #[test]
    fn a_mixed_selection_moves_only_the_tracks() {
        let mut pcb = parallel_board();
        // A via far from every track, and a pad-less selection of it: it must not move.
        pcb.vias.push(crate::model::Via {
            pos: p(5.0, 20.0),
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: crate::model::NetId(9),
            ..Default::default()
        });
        let sels = [PcbSel::Track(0), PcbSel::Track(1), PcbSel::Via(0)];
        let mut st = PcbState::new();
        st.sel = PcbSel::Track(0);
        st.multi = sels.to_vec();
        assert_eq!(
            handle_in_selection(&pcb, &st, pos2(10.0, 0.0), 0.1),
            Some(Vertex::Track { track: 0, k: 1 }),
            "a handle of the primary"
        );
        assert_eq!(
            handle_in_selection(&pcb, &st, pos2(10.0, 1.0), 0.1),
            Some(Vertex::Track { track: 1, k: 1 }),
            "a handle of another selected track"
        );
        assert_eq!(handle_in_selection(&pcb, &st, pos2(10.0, 2.0), 0.1), None, "an unselected track has none");
        st.vert_drag = Some(begin_with(&pcb, Vertex::Track { track: 0, k: 1 }, &sels));
        assert!(step(&mut pcb, &mut st, pos2(11.0, 0.0)));
        assert_eq!(pcb.tracks[1].points[1], p(11.0, 1.0));
        assert_eq!(pcb.vias[0].pos, p(5.0, 20.0), "the via is not moved by a handle drag");
    }

    #[test]
    fn a_merge_after_an_edit_moves_the_selection_onto_the_merged_track() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![p(0.0, 0.0), p(2.0, 0.0)],
            net: crate::model::NetId(1),
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.25),
            points: vec![p(2.0, 0.0), p(4.0, 0.0)],
            net: crate::model::NetId(1),
        });
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(1, 0);
        st.multi = vec![PcbSel::TrackSeg(0, 0), PcbSel::TrackSeg(1, 0)];
        assert!(merge_after_edit(&mut pcb, &mut st));
        assert_eq!(pcb.tracks.len(), 1);
        assert_eq!(st.sel, PcbSel::TrackSeg(0, 0), "the selection follows the merged segment");
        assert_eq!(st.multi, vec![PcbSel::TrackSeg(0, 0)], "and the two selected halves are one entry");
        // Nothing left to merge: no change.
        assert!(!merge_after_edit(&mut pcb, &mut st));
    }

    #[test]
    fn a_corner_after_an_edit_is_left_alone() {
        let mut pcb = board();
        let mut st = PcbState::new();
        st.sel = PcbSel::TrackSeg(0, 0);
        assert!(!merge_after_edit(&mut pcb, &mut st), "a single corner track has nothing to merge");
        assert_eq!(pcb.tracks[0].points.len(), 3);
    }
}
