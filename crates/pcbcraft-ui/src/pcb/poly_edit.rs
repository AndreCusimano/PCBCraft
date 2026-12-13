//! Vertices of a selected closed outline: copper pour, pour cutout, copper region outline, keep-out and board
//! graphic polygon. Each vertex has a handle; a drag moves one vertex; Ctrl (Cmd) + click on an edge inserts a
//! vertex there and drags it; Delete removes the selected vertex while the outline keeps three.
//!
//! Every change refills the pours (`board::pour::fill_all`) and is one undo step. A drag rebuilds the board from
//! the copy it started from each frame, as `vertex_drag` does. Board lines are edited by `vertex_drag` instead
//! (their ends are handles, and Ctrl+click splits them).

use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Stroke, StrokeKind};

use super::edit::push_undo;
use super::{PView, PcbSel, PcbState};
use crate::board::pour;
use crate::model::{BoardShapeKind, Pcb};
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Pt};

/// Fewest vertices an outline keeps (Delete stops there).
pub const MIN_VERTICES: usize = 3;

/// Fill of the selected vertex's handle; the other handles are white, as the room handles are.
const SELECTED: Color32 = Color32::from_rgb(0x20, 0x60, 0xff);

/// A vertex drag in progress: `k` is the vertex of `sel`, `start` the board the drag rebuilds from.
#[derive(Clone, Debug)]
pub struct PolyDrag {
    pub sel: PcbSel,
    pub start: Pcb,
    pub k: usize,
    /// True once the board before the drag is on the undo stack.
    pub pushed: bool,
    /// The point the vertex was last moved to.
    pub last: Option<Pt>,
}

/// The outline of `sel` when it is one of the editable kinds and has at least `MIN_VERTICES` points. None for a
/// locked object: like a locked track it shows no handles and takes no vertex edits.
fn ring(pcb: &Pcb, sel: PcbSel) -> Option<&Vec<Pt>> {
    if super::selection::is_locked(pcb, sel) {
        return None;
    }
    let r = match sel {
        PcbSel::Pour(i) => &pcb.pours.get(i)?.outline,
        PcbSel::PourCutout(i) => &pcb.pour_cutouts.get(i)?.points,
        PcbSel::Region(i) => &pcb.regions.get(i)?.outline,
        PcbSel::KeepOut(i) => &pcb.keepouts.get(i)?.outline,
        PcbSel::Graphic(i) => match &pcb.graphics.get(i)?.shape {
            BoardShapeKind::Polygon { points, .. } => points,
            _ => return None,
        },
        PcbSel::StitchArea(i) => &pcb.stitch_areas.get(i)?.outline,
        _ => return None,
    };
    (r.len() >= MIN_VERTICES).then_some(r)
}

fn ring_mut(pcb: &mut Pcb, sel: PcbSel) -> Option<&mut Vec<Pt>> {
    ring(pcb, sel)?;
    match sel {
        PcbSel::Pour(i) => Some(&mut pcb.pours[i].outline),
        PcbSel::PourCutout(i) => Some(&mut pcb.pour_cutouts[i].points),
        PcbSel::Region(i) => Some(&mut pcb.regions[i].outline),
        PcbSel::KeepOut(i) => Some(&mut pcb.keepouts[i].outline),
        PcbSel::Graphic(i) => match &mut pcb.graphics[i].shape {
            BoardShapeKind::Polygon { points, .. } => Some(points),
            _ => None,
        },
        PcbSel::StitchArea(i) => Some(&mut pcb.stitch_areas[i].outline),
        _ => None,
    }
}

/// The vertex of the selected outline under the board point `w` (mm) within `tol`, the nearest one when several are.
pub fn handle_at(pcb: &Pcb, sel: PcbSel, w: Pos2, tol: f32) -> Option<usize> {
    ring(pcb, sel)?
        .iter()
        .enumerate()
        .map(|(k, q)| (k, p2(pt_mm(*q)).distance(w)))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// Closest point of the segment `a`-`b` to `w`: its distance and the point itself (board mm).
fn project(a: Pos2, b: Pos2, w: Pos2) -> (f32, Pos2) {
    let e = b - a;
    let l2 = e.length_sq();
    let t = if l2 > 0.0 { ((w - a).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let q = a + e * t;
    (w.distance(q), q)
}

/// The edge of the selected outline under `w` within `tol` (board mm): the index a new vertex takes to sit on
/// that edge, and the point on the edge nearest `w`.
pub fn edge_at(pcb: &Pcb, sel: PcbSel, w: Pos2, tol: f32) -> Option<(usize, Pos2)> {
    let r = ring(pcb, sel)?;
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (p2(pt_mm(r[i])), p2(pt_mm(r[(i + 1) % n])));
            let (d, q) = project(a, b, w);
            (i, d, q)
        })
        .filter(|(_, d, _)| *d <= tol)
        .min_by(|x, y| x.1.total_cmp(&y.1))
        .map(|(i, _, q)| (i + 1, q))
}

/// A drag of vertex `k` of the selected outline, from the board as it is now.
pub fn begin(pcb: &Pcb, sel: PcbSel, k: usize) -> PolyDrag {
    PolyDrag {
        sel,
        start: pcb.clone(),
        k,
        pushed: false,
        last: None,
    }
}

/// Ctrl/Cmd press on an edge of the selected outline within `tol`: a vertex is inserted on the edge (snapped),
/// and the drag of that vertex starts. The insert and the drag are one undo step. None when the press is not on
/// an edge of an editable outline.
pub fn insert_at_press(pcb: &mut Pcb, st: &mut PcbState, press: Pos2, tol: f32) -> Option<PolyDrag> {
    let (at, on_edge) = edge_at(pcb, st.sel, press, tol)?;
    let snapped = super::guides::snap_cursor(pcb, on_edge, st.zoom);
    let p = pt_from_mm_f32([snapped.x, snapped.y]);
    let before = pcb.clone();
    ring_mut(pcb, st.sel)?.insert(at, p);
    pour::fill_all(pcb);
    push_undo(&before, st);
    Some(PolyDrag {
        sel: st.sel,
        start: pcb.clone(),
        k: at,
        pushed: true,
        last: Some(p),
    })
}

/// Moves the dragged vertex to `to` (board mm, already snapped by the editor). The board is rebuilt from the
/// drag's start copy, the pours are refilled, and the first move that changes it puts the board before the drag on
/// the undo stack. Returns true when the drag took a step.
pub fn step(pcb: &mut Pcb, st: &mut PcbState, to: Pos2) -> bool {
    let Some(mut pd) = st.poly_drag.take() else { return false };
    let t = pt_from_mm_f32([to.x, to.y]);
    if pd.last == Some(t) {
        st.poly_drag = Some(pd);
        return false;
    }
    *pcb = pd.start.clone();
    let moved = match ring_mut(pcb, pd.sel) {
        Some(r) if pd.k < r.len() => {
            r[pd.k] = t;
            true
        }
        _ => false,
    };
    if moved {
        pour::fill_all(pcb);
    }
    pd.last = Some(t);
    if moved && !pd.pushed {
        push_undo(&pd.start, st);
        pd.pushed = true;
    }
    st.poly_drag = Some(pd);
    true
}

/// Delete with a vertex selected (see `PcbState::poly_vert`): removes that vertex as one undo step. None when no
/// vertex of the selected outline is selected (Delete then removes the object). With only `MIN_VERTICES` left the
/// vertex stays and the status line says why; the result is Some(false) then.
pub fn delete_vertex(pcb: &mut Pcb, st: &mut PcbState) -> Option<bool> {
    let (sel, k) = st.poly_vert.take()?;
    if sel != st.sel {
        return None;
    }
    let n = ring(pcb, sel)?.len();
    if k >= n {
        return None;
    }
    if n <= MIN_VERTICES {
        st.notice = Some(format!("A polygon keeps at least {MIN_VERTICES} vertices"));
        st.poly_vert = Some((sel, k));
        return Some(false);
    }
    let before = pcb.clone();
    ring_mut(pcb, sel)?.remove(k);
    pour::fill_all(pcb);
    super::stitch_area::after_outline_edit(pcb, st, sel);
    push_undo(&before, st);
    Some(true)
}

/// The handles of the lone selected outline: a white square on every vertex (the selected vertex blue).
pub fn draw_handles(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    if super::selection::selected(st).len() != 1 {
        return;
    }
    let Some(r) = ring(pcb, st.sel) else { return };
    let picked = st.poly_vert.filter(|(s, _)| *s == st.sel).map(|(_, k)| k);
    for (k, q) in r.iter().enumerate() {
        let rect = Rect::from_center_size(pv.s(p2(pt_mm(*q))), vec2(7.0, 7.0));
        let fill = if picked == Some(k) { SELECTED } else { Color32::WHITE };
        p.rect_filled(rect, 0.0, fill);
        p.rect_stroke(rect, 0.0, Stroke::new(1.2_f32, Color32::from_gray(0x30)), StrokeKind::Inside);
    }
}
