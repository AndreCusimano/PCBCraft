//! Wire editing: break a wire at a point, join wires at plain joints, rubber-band wire ends
//! to a moved part's pins, delete a wire segment and remove zero-length pieces.
//!
//! Rubber band (`drag_connected`), Manhattan rule: a wire end that sat on one of the part's pins
//! moves with the pin. If the segment at that end was horizontal (or vertical) before the move and
//! would be diagonal after it, one corner is inserted next to the moved end so that the moved leg
//! is vertical (or horizontal) and the rest of the wire keeps its direction. Interior corners never
//! move.

use super::edit::push_undo;
use super::geom::{p2, pins_world, seg_dist, snap_to};
use super::{Sel, SheetState};
use crate::canvas::note_resize;
use crate::model::*;
use eframe::egui::{Pos2, Vec2};

/// Distance (sheet units) within which a point counts as being on a wire, pin or end.
const EPS: f32 = 0.5;

fn same(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < EPS
}

fn project(p: Pos2, a: Pos2, b: Pos2) -> Pos2 {
    let ab = b - a;
    if ab.length_sq() == 0.0 {
        return a;
    }
    let t = ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0);
    a + ab * t
}

/// The first wire segment within `EPS` of `p`: (wire, segment, `p` projected onto the segment).
fn segment_at(sheet: &Sheet, p: Pos2) -> Option<(usize, usize, Pos2)> {
    for (wi, w) in sheet.wires.iter().enumerate() {
        for (k, s) in w.points.windows(2).enumerate() {
            let (a, b) = (p2(s[0]), p2(s[1]));
            if seg_dist(p, a, b) < EPS {
                return Some((wi, k, project(p, a, b)));
            }
        }
    }
    None
}

/// True when a pin, a junction or a segment of a wire not in `skip` lies at `p`.
fn connected_at(sheet: &Sheet, p: Pos2, skip: &[usize]) -> bool {
    sheet.parts.iter().any(|part| pins_world(sheet, part).iter().any(|q| q.distance(p) < EPS))
        || sheet.junctions.iter().any(|j| p2(j.pos).distance(p) < EPS)
        || sheet
            .wires
            .iter()
            .enumerate()
            .any(|(k, w)| !skip.contains(&k) && w.points.windows(2).any(|s| seg_dist(p, p2(s[0]), p2(s[1])) < EPS))
}

/// A planned break: wire index, first piece, second piece.
type Split = (usize, Vec<[f32; 2]>, Vec<[f32; 2]>);

/// Where a break at `at` would go. Snaps to the grid first and falls back to the raw point. A point
/// at a wire end is not a break.
fn plan_break(sheet: &Sheet, at: [f32; 2], o: Pos2) -> Option<Split> {
    let raw = p2(at);
    let g = sheet.grid;
    let candidates = if g > 0.0 { vec![snap_to(raw, g, o), raw] } else { vec![raw] };
    let (wi, k, p) = candidates.into_iter().find_map(|c| segment_at(sheet, c))?;
    let pts = &sheet.wires[wi].points;
    let pt = [p.x, p.y];
    if same(pts[0], pt) || same(*pts.last()?, pt) {
        return None;
    }
    let (left, right) = if same(pts[k], pt) {
        (pts[..=k].to_vec(), pts[k..].to_vec())
    } else if same(pts[k + 1], pt) {
        (pts[..=k + 1].to_vec(), pts[k + 1..].to_vec())
    } else {
        let mut left = pts[..=k].to_vec();
        left.push(pt);
        let mut right = vec![pt];
        right.extend_from_slice(&pts[k + 1..]);
        (left, right)
    };
    Some((wi, left, right))
}

fn apply_break(sheet: &mut Sheet, wi: usize, left: Vec<[f32; 2]>, right: Vec<[f32; 2]>) {
    sheet.wires[wi].points = left;
    sheet.wires.insert(
        wi + 1,
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: right,
        },
    );
}

/// Splits the wire under `at` into two wires there. Returns true if a wire was split.
pub fn break_wire(sheet: &mut Sheet, at: [f32; 2]) -> bool {
    break_wire_on(sheet, at, Pos2::ZERO)
}

/// `break_wire` with the snap grid through `o` (the grid origin).
pub fn break_wire_on(sheet: &mut Sheet, at: [f32; 2], o: Pos2) -> bool {
    match plan_break(sheet, at, o) {
        Some((wi, left, right)) => {
            apply_break(sheet, wi, left, right);
            true
        }
        None => false,
    }
}

/// Edit > Break Wire: breaks the wire under the cursor, or the selected wire at the cursor (or at
/// the middle of its longest segment when the cursor is not on it). One undo step.
pub fn break_selected(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let at = match st.sel {
        Sel::Wire(wi) => {
            let on_sel = st.cursor.and_then(|c| segment_at(sheet, c)).filter(|(w, _, _)| *w == wi).map(|(_, _, p)| p);
            on_sel.or_else(|| {
                let w = sheet.wires.get(wi)?;
                let (a, b) = w
                    .points
                    .windows(2)
                    .map(|s| (p2(s[0]), p2(s[1])))
                    .max_by(|x, y| x.0.distance(x.1).partial_cmp(&y.0.distance(y.1)).unwrap_or(std::cmp::Ordering::Equal))?;
                Some(a + (b - a) * 0.5)
            })
        }
        _ => st.cursor,
    };
    let Some(at) = at else { return false };
    let o = st.grid_origin(sheet);
    let Some((wi, left, right)) = plan_break(sheet, [at.x, at.y], o) else {
        return false;
    };
    push_undo(sheet, st);
    apply_break(sheet, wi, left, right);
    st.sel = Sel::Wire(wi);
    true
}

/// Removes the corner `k` of a wire if it lies straight between its neighbours and nothing else
/// connects there. Returns the number removed.
fn drop_collinear(sheet: &mut Sheet) -> usize {
    let mut removed = 0;
    for wi in 0..sheet.wires.len() {
        let mut k = 1;
        loop {
            let pts = &sheet.wires[wi].points;
            if k + 1 >= pts.len() {
                break;
            }
            let (a, b, c) = (p2(pts[k - 1]), p2(pts[k]), p2(pts[k + 1]));
            let (u, v) = (b - a, c - b);
            let straight = (u.x * v.y - u.y * v.x).abs() < 1e-3 && u.dot(v) > 0.0;
            if straight && !connected_at(sheet, b, &[wi]) {
                sheet.wires[wi].points.remove(k);
                removed += 1;
            } else {
                k += 1;
            }
        }
    }
    removed
}

/// Finds two wire ends (wire, end, wire, end; end 0 = first point, 1 = last) at the same point with
/// nothing else there: no pin, junction or third wire.
fn find_plain_joint(sheet: &Sheet) -> Option<(usize, usize, usize, usize)> {
    let end = |w: usize, e: usize| {
        let pts = &sheet.wires[w].points;
        if e == 0 {
            pts[0]
        } else {
            pts[pts.len() - 1]
        }
    };
    let n = sheet.wires.len();
    for i in 0..n {
        for j in i + 1..n {
            for ei in 0..2 {
                for ej in 0..2 {
                    let (p, q) = (end(i, ei), end(j, ej));
                    if same(p, q) && !connected_at(sheet, p2(p), &[i, j]) {
                        return Some((i, ei, j, ej));
                    }
                }
            }
        }
    }
    None
}

/// Merges wires that share an end where no other wire, pin or junction is at that point, and
/// removes collinear corners and zero-length pieces. Returns the number of merges.
pub fn join_wires(sheet: &mut Sheet) -> usize {
    remove_zero_length(sheet);
    let mut merges = 0;
    while let Some((i, ei, j, ej)) = find_plain_joint(sheet) {
        // Orient both wires so the joint is the end of `a` and the start of `b`.
        let mut a = sheet.wires[i].points.clone();
        if ei == 0 {
            a.reverse();
        }
        let mut b = sheet.wires[j].points.clone();
        if ej == 1 {
            b.reverse();
        }
        a.extend_from_slice(&b[1..]);
        sheet.wires[i].points = a;
        sheet.wires.remove(j);
        merges += 1;
    }
    drop_collinear(sheet);
    merges
}

/// Corner to insert when an end moved off an orthogonal segment: `old_*` are the end and its
/// neighbour before the move, `new_*` after. None when the segment stays orthogonal.
fn corner(old_end: [f32; 2], old_nb: [f32; 2], new_end: [f32; 2], new_nb: [f32; 2]) -> Option<[f32; 2]> {
    let horizontal = (old_end[1] - old_nb[1]).abs() < EPS;
    let vertical = (old_end[0] - old_nb[0]).abs() < EPS;
    if !horizontal && !vertical {
        return None;
    }
    let aligned = (new_end[0] - new_nb[0]).abs() < EPS || (new_end[1] - new_nb[1]).abs() < EPS;
    if aligned {
        return None;
    }
    Some(if horizontal { [new_end[0], new_nb[1]] } else { [new_nb[0], new_end[1]] })
}

/// After moving part `part` by (dx, dy), moves the wire ends that were on its pins (rubber band).
/// Returns how many wire ends moved. Call it with the incremental delta of each drag step.
pub fn drag_connected(sheet: &mut Sheet, part: usize, dx: f32, dy: f32) -> usize {
    if dx == 0.0 && dy == 0.0 {
        return 0;
    }
    let d = Vec2::new(dx, dy);
    // The part has already moved: its old pins are the new ones minus the delta.
    let old: Vec<Pos2> = match sheet.parts.get(part) {
        Some(p) => pins_world(sheet, p).into_iter().map(|q| q - d).collect(),
        None => return 0,
    };
    let on_pin = |q: [f32; 2]| old.iter().any(|pin| pin.distance(p2(q)) < EPS);
    let mut moved = 0;
    for w in sheet.wires.iter_mut() {
        let n = w.points.len();
        if n < 2 {
            continue;
        }
        let orig = w.points.clone();
        let (s_on, e_on) = (on_pin(orig[0]), on_pin(orig[n - 1]));
        if !s_on && !e_on {
            continue;
        }
        let mut pts = orig.clone();
        if s_on {
            pts[0] = [orig[0][0] + dx, orig[0][1] + dy];
            moved += 1;
        }
        if e_on {
            pts[n - 1] = [orig[n - 1][0] + dx, orig[n - 1][1] + dy];
            moved += 1;
        }
        if s_on {
            if let Some(c) = corner(orig[0], orig[1], pts[0], pts[1]) {
                pts.insert(1, c);
            }
        }
        if e_on {
            let l = pts.len();
            if let Some(c) = corner(orig[n - 1], orig[n - 2], pts[l - 1], pts[l - 2]) {
                pts.insert(l - 1, c);
            }
        }
        // A moved end that landed on its neighbour leaves a repeated point: drop it.
        pts.dedup_by(|a, b| same(*a, *b));
        w.points = pts;
    }
    moved
}

/// Deletes segment `seg` (from point `seg` to `seg + 1`) of wire `wire`. The wire is split into the
/// pieces left on either side; pieces with fewer than two points are dropped.
pub fn delete_segment(sheet: &mut Sheet, wire: usize, seg: usize) -> bool {
    let Some(w) = sheet.wires.get(wire) else { return false };
    let Some(pieces) = split_at_segment(&w.points, seg, false) else {
        return false;
    };
    sheet.wires.remove(wire);
    for (at, piece) in pieces.into_iter().enumerate() {
        sheet.wires.insert(
            wire + at,
            Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: piece,
            },
        );
    }
    true
}

/// The paths left when segment `seg` of the path `pts` is taken out (wires and drawn lines). An open path splits
/// into the pieces on either side, those with fewer than two points dropped. A closed path (`closed`: its last point
/// joins the first; segment `n - 1` is that join) opens into one path that starts after the segment and runs round
/// to its start. None when there is no such segment.
pub fn split_at_segment(pts: &[[f32; 2]], seg: usize, closed: bool) -> Option<Vec<Vec<[f32; 2]>>> {
    let n = pts.len();
    if closed {
        if n < 3 || seg >= n {
            return None;
        }
        let open: Vec<[f32; 2]> = (1..=n).map(|j| pts[(seg + j) % n]).collect();
        return Some(vec![open]);
    }
    if seg + 1 >= n {
        return None;
    }
    Some([pts[..=seg].to_vec(), pts[seg + 1..].to_vec()].into_iter().filter(|p| p.len() >= 2).collect())
}

/// Removes repeated points in wires and wires with fewer than two points. Returns the number of
/// points and wires removed.
pub fn remove_zero_length(sheet: &mut Sheet) -> usize {
    let mut removed = 0;
    for w in sheet.wires.iter_mut() {
        let before = w.points.len();
        w.points.dedup_by(|a, b| same(*a, *b));
        removed += before - w.points.len();
    }
    let before = sheet.wires.len();
    sheet.wires.retain(|w| w.points.len() >= 2);
    removed + (before - sheet.wires.len())
}

// ---------------------------------------------------------------- dragging

/// Points of the dragged set at the start: pins of dragged parts, anchors of other dragged objects.
fn moved_points(sheet: &Sheet, set: &[Sel]) -> Vec<Pos2> {
    let mut pts = vec![];
    for &s in set {
        match s {
            Sel::Part(i) => {
                if let Some(p) = sheet.parts.get(i) {
                    pts.extend(pins_world(sheet, p));
                }
            }
            Sel::Wire(_) | Sel::SheetEntry(..) | Sel::None => {}
            other => pts.extend(super::obj_ops::anchor(sheet, other)),
        }
    }
    pts
}

/// True when something that stays put connects at `p`: a pin of a part not in `set`, a junction,
/// a label, port or off-sheet connector not in `set`, or a wire (other than `wi`) not in `set`.
fn anchor_at(sheet: &Sheet, set: &[Sel], wi: usize, p: Pos2) -> bool {
    let near = |q: [f32; 2]| p2(q).distance(p) < EPS;
    sheet
        .parts
        .iter()
        .enumerate()
        .any(|(i, part)| !set.contains(&Sel::Part(i)) && pins_world(sheet, part).iter().any(|q| q.distance(p) < EPS))
        || sheet.junctions.iter().enumerate().any(|(i, j)| !set.contains(&Sel::Junction(i)) && near(j.pos))
        || sheet.labels.iter().enumerate().any(|(i, l)| !set.contains(&Sel::Label(i)) && near(l.pos))
        || sheet.ports.iter().enumerate().any(|(i, l)| !set.contains(&Sel::Port(i)) && near(l.pos))
        || sheet
            .off_sheets
            .iter()
            .enumerate()
            .any(|(i, l)| !set.contains(&Sel::OffSheet(i)) && near(l.pos))
        || sheet
            .wires
            .iter()
            .enumerate()
            .any(|(k, w)| k != wi && !set.contains(&Sel::Wire(k)) && w.points.windows(2).any(|s| seg_dist(p, p2(s[0]), p2(s[1])) < EPS))
}

/// Two-segment (L) path from `from` to `to`, `horizontal_first` picks the leg that leaves `from`.
fn l_path(from: [f32; 2], to: [f32; 2], horizontal_first: bool) -> Vec<[f32; 2]> {
    if (from[0] - to[0]).abs() < EPS || (from[1] - to[1]).abs() < EPS {
        return vec![from, to];
    }
    let c = if horizontal_first { [to[0], from[1]] } else { [from[0], to[1]] };
    vec![from, c, to]
}

/// The wire `orig` with its first point moved to `new_end`: everything up to the first anchor is
/// replaced by an L; the rest is kept.
fn rebuild_from_start(sheet: &Sheet, set: &[Sel], wi: usize, orig: &[[f32; 2]], new_end: [f32; 2]) -> Vec<[f32; 2]> {
    let n = orig.len();
    let ak = (1..n).find(|&k| k == n - 1 || anchor_at(sheet, set, wi, p2(orig[k]))).unwrap_or(n - 1);
    let dx = (orig[1][0] - orig[0][0]).abs();
    let dy = (orig[1][1] - orig[0][1]).abs();
    let horizontal_first = dy <= dx;
    let mut pts = l_path(new_end, orig[ak], horizontal_first);
    pts.extend_from_slice(&orig[ak + 1..]);
    pts.dedup_by(|a, b| same(*a, *b));
    pts
}

/// The sheet after dragging `set` by `by` (total since the start of the drag), rebuilt from `start`.
/// Wires with one end on a dragged pin or anchor become an L from the moved end to the first
/// anchor; wires with both ends on the set move whole. `detach` (Ctrl): wires stay where they were.
/// A label, port or off-sheet connector in the middle of a wire gets an L wire to its new place.
pub fn drag_result(start: &Sheet, set: &[Sel], by: Vec2, detach: bool) -> Sheet {
    let mut out = start.clone();
    super::selection::move_group_plain(&mut out, set, by);
    let moved = moved_points(start, set);
    // Wires in the set move whole: their ends and the points on their segments (a T stem ending on
    // a moved wire) move with them.
    let set_wires: Vec<&Wire> = set
        .iter()
        .filter_map(|s| match s {
            Sel::Wire(i) => start.wires.get(*i),
            _ => None,
        })
        .collect();
    let on_moved_wire = |q: Pos2| set_wires.iter().any(|w| w.points.windows(2).any(|s| seg_dist(q, p2(s[0]), p2(s[1])) < EPS));
    let on_moved = |q: [f32; 2]| moved.iter().any(|m| m.distance(p2(q)) < EPS) || on_moved_wire(p2(q));
    if !detach && by != Vec2::ZERO {
        // A dot, net label, port or off-sheet connector on a moved point or wire goes with it.
        let carried = |pos: [f32; 2]| [pos[0] + by.x, pos[1] + by.y];
        for (i, j) in start.junctions.iter().enumerate() {
            if !set.contains(&Sel::Junction(i)) && on_moved(j.pos) {
                out.junctions[i].pos = carried(j.pos);
            }
        }
        for (i, l) in start.labels.iter().enumerate() {
            if !set.contains(&Sel::Label(i)) && on_moved(l.pos) {
                out.labels[i].pos = carried(l.pos);
            }
        }
        for (i, x) in start.ports.iter().enumerate() {
            if !set.contains(&Sel::Port(i)) && on_moved(x.pos) {
                out.ports[i].pos = carried(x.pos);
            }
        }
        for (i, x) in start.off_sheets.iter().enumerate() {
            if !set.contains(&Sel::OffSheet(i)) && on_moved(x.pos) {
                out.off_sheets[i].pos = carried(x.pos);
            }
        }
    }
    for (wi, w) in start.wires.iter().enumerate() {
        if set.contains(&Sel::Wire(wi)) || w.points.len() < 2 {
            continue;
        }
        let n = w.points.len();
        let (s_on, e_on) = (on_moved(w.points[0]), on_moved(w.points[n - 1]));
        if detach {
            out.wires[wi] = w.clone();
            continue;
        }
        if s_on == e_on {
            continue; // untouched, or both ends moved: already whole
        }
        let pts = if s_on {
            let ne = [w.points[0][0] + by.x, w.points[0][1] + by.y];
            rebuild_from_start(start, set, wi, &w.points, ne)
        } else {
            let rev: Vec<[f32; 2]> = w.points.iter().rev().copied().collect();
            let ne = [rev[0][0] + by.x, rev[0][1] + by.y];
            let mut p = rebuild_from_start(start, set, wi, &rev, ne);
            p.reverse();
            p
        };
        out.wires[wi].points = pts;
    }
    if !detach && by != Vec2::ZERO {
        for &s in set {
            if !matches!(s, Sel::Label(_) | Sel::Port(_) | Sel::OffSheet(_)) {
                continue;
            }
            let Some(a) = super::obj_ops::anchor(start, s) else { continue };
            let a = [a.x, a.y];
            let on_end = start
                .wires
                .iter()
                .any(|w| w.points.len() >= 2 && (same(w.points[0], a) || same(w.points[w.points.len() - 1], a)));
            let on_mid = start
                .wires
                .iter()
                .enumerate()
                .any(|(wi, w)| !set.contains(&Sel::Wire(wi)) && w.points.windows(2).any(|s| seg_dist(p2(a), p2(s[0]), p2(s[1])) < EPS));
            if !on_end && on_mid {
                out.wires.push(Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: l_path(a, [a[0] + by.x, a[1] + by.y], true),
                });
            }
        }
    }
    out
}

/// One step of a drag in the editor: rebuilds the sheet from the start. Pushes the undo step on the
/// first real move. Returns true when the sheet was rewritten.
pub(super) fn drag_step(sheet: &mut Sheet, d: &mut super::Drag, total: Vec2, detach: bool, undo: &mut Vec<Sheet>, redo: &mut Vec<Sheet>) -> bool {
    if d.last == Some((total, detach)) || (d.last.is_none() && total == Vec2::ZERO) {
        return false;
    }
    if let Some(b) = d.before.take() {
        undo.push(b);
        redo.clear();
    }
    *sheet = drag_result(&d.start, &d.set, total, detach);
    d.last = Some((total, detach));
    true
}

/// Space during a drag of a set: the drag's start is turned a quarter turn counter-clockwise about the grab point
/// (`Drag::origin`, the anchor under the press, which stays where it is), so every later step keeps the turn. The
/// drag stays one undo step. False when the set is empty.
pub(super) fn drag_turn(sheet: &mut Sheet, d: &mut super::Drag, undo: &mut Vec<Sheet>, redo: &mut Vec<Sheet>) -> bool {
    drag_transform(sheet, d, undo, redo, super::selection::turn_about)
}

/// X or Y during a drag of a set: the drag's start is mirrored about the grab point (`Drag::origin`), as `drag_turn`.
pub(super) fn drag_mirror(sheet: &mut Sheet, d: &mut super::Drag, undo: &mut Vec<Sheet>, redo: &mut Vec<Sheet>, axis: MirrorAxis) -> bool {
    drag_transform(sheet, d, undo, redo, |start, set, c| super::selection::mirror_about(start, set, c, axis))
}

/// Applies `f` (a turn or a mirror about the grab point) to the drag's start, then rebuilds the sheet on screen from the
/// new start at the pointer's move so far. One undo step (the first change takes `before`).
fn drag_transform(
    sheet: &mut Sheet,
    d: &mut super::Drag,
    undo: &mut Vec<Sheet>,
    redo: &mut Vec<Sheet>,
    f: impl FnOnce(&mut Sheet, &[Sel], Pos2) -> bool,
) -> bool {
    let mut start = d.start.clone();
    if d.set.is_empty() || !f(&mut start, &d.set, d.origin) {
        return false;
    }
    if let Some(b) = d.before.take() {
        undo.push(b);
        redo.clear();
    }
    // The sheet on screen is the start moved by the drag so far: rebuild it from the new start at that move.
    let (total, detach) = d.last.unwrap_or((Vec2::ZERO, false));
    d.start = start;
    *sheet = drag_result(&d.start, &d.set, total, detach);
    d.last = None;
    true
}

/// End of a drag: removes repeated points and zero-length wires and merges aligned neighbours.
pub fn finish_drag(sheet: &mut Sheet) -> Vec<Option<usize>> {
    let map = merge_collinear(sheet);
    super::connect::refresh_auto_junctions(sheet);
    map
}

// ---------------------------------------------------------------- vertex handles and merging (w10-d)

/// Handle positions shown on the selected wire `wi`: every vertex, or only the two ends of segment `seg`.
/// Each is (point index, position).
pub fn vertex_handles(sheet: &Sheet, wi: usize, seg: Option<usize>) -> Vec<(usize, Pos2)> {
    let Some(w) = sheet.wires.get(wi) else { return vec![] };
    let idx: Vec<usize> = match seg {
        Some(k) => vec![k, k + 1],
        None => (0..w.points.len()).collect(),
    };
    idx.into_iter().filter_map(|k| w.points.get(k).map(|q| (k, p2(*q)))).collect()
}

/// The point index of the vertex handle of wire `wi` under `p` (within `tol`), if any.
pub fn vertex_hit(sheet: &Sheet, wi: usize, seg: Option<usize>, p: Pos2, tol: f32) -> Option<usize> {
    vertex_handles(sheet, wi, seg).into_iter().find(|(_, q)| q.distance(p) <= tol).map(|(k, _)| k)
}

/// The pointer cursor over the vertex handle `k` of wire `wi`: the resize cursor of the segment when the vertex
/// is a path end, the all-scroll cross at a corner or in the middle of a path (see `hover_cursor::vertex_cursor`).
pub fn vertex_cursor(sheet: &Sheet, wi: usize, k: usize) -> Option<eframe::egui::CursorIcon> {
    path_vertex_cursor(&sheet.wires.get(wi)?.points, k, false)
}

/// The cursor over vertex `k` of the path `pts` (a wire or a drawn line; `closed` joins the last point to the first,
/// so every vertex of a closed path is a corner).
pub fn path_vertex_cursor(pts: &[[f32; 2]], k: usize, closed: bool) -> Option<eframe::egui::CursorIcon> {
    let p = *pts.get(k)?;
    let n = pts.len();
    let (prev, next) = if closed && n >= 3 {
        (Some((k + n - 1) % n), Some((k + 1) % n))
    } else {
        (k.checked_sub(1), Some(k + 1))
    };
    let dirs: Vec<[f32; 2]> = [prev, next]
        .into_iter()
        .flatten()
        .filter_map(|j| pts.get(j))
        .map(|q| [q[0] - p[0], q[1] - p[1]])
        .collect();
    Some(crate::canvas::hover_cursor::vertex_cursor(&dirs))
}

/// The sheet after vertex `k` of drawn line or polygon `di` moved to `to` (snapped by the caller), rebuilt from
/// `start` for one step of the drag. A drawn line goes anywhere: only that vertex moves (no elbows, as wires get).
pub fn drawing_vertex_result(start: &Sheet, di: usize, k: usize, to: [f32; 2]) -> Sheet {
    let mut out = start.clone();
    if let Some(SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. }) = out.drawings.get_mut(di) {
        if let Some(q) = points.get_mut(k) {
            *q = to;
        }
    }
    out
}

/// The wire with an end at `p` (the first one found), else the wire whose segment passes `p`.
pub fn wire_ending_at(sheet: &Sheet, p: Pos2) -> Option<usize> {
    sheet
        .wires
        .iter()
        .position(|w| w.points.len() >= 2 && (p2(w.points[0]).distance(p) < EPS || p2(w.points[w.points.len() - 1]).distance(p) < EPS))
        .or_else(|| segment_at(sheet, p).map(|(wi, _, _)| wi))
}

/// Number of places where the path goes back on itself (a reversal of direction along one line).
fn reversals(pts: &[[f32; 2]]) -> usize {
    pts.windows(3)
        .filter(|t| {
            let (u, v) = (p2(t[1]) - p2(t[0]), p2(t[2]) - p2(t[1]));
            (u.x * v.y - u.y * v.x).abs() < 1e-3 && u.dot(v) < 0.0
        })
        .count()
}

/// The points of a wire with vertex `k` moved to `to`, kept orthogonal: each side that is not aligned with the moved
/// vertex gets one elbow. The elbow keeps the leg at the neighbour horizontal when the old segment was horizontal, and
/// vertical otherwise. The other elbow is taken when that one would make the path go back on itself.
fn move_vertex_points(pts: &[[f32; 2]], k: usize, to: [f32; 2]) -> Vec<[f32; 2]> {
    let n = pts.len();
    let old = pts[k];
    // Elbow options between neighbour `nb` and the moved vertex, preferred first. Both keep the path orthogonal.
    let side = |nb: usize| -> Vec<Option<[f32; 2]>> {
        let q = pts[nb];
        if (q[0] - to[0]).abs() < EPS || (q[1] - to[1]).abs() < EPS {
            return vec![None];
        }
        let horizontal_leg = [to[0], q[1]];
        let vertical_leg = [q[0], to[1]];
        if (q[1] - old[1]).abs() < EPS {
            vec![Some(horizontal_leg), Some(vertical_leg)]
        } else {
            vec![Some(vertical_leg), Some(horizontal_leg)]
        }
    };
    let left = if k > 0 { side(k - 1) } else { vec![None] };
    let right = if k + 1 < n { side(k + 1) } else { vec![None] };
    let build = |l: Option<[f32; 2]>, r: Option<[f32; 2]>| {
        let mut out: Vec<[f32; 2]> = pts[..k].to_vec();
        out.extend(l);
        out.push(to);
        out.extend(r);
        out.extend_from_slice(&pts[k + 1..]);
        out.dedup_by(|a, b| same(*a, *b));
        out
    };
    let mut best: Option<(usize, Vec<[f32; 2]>)> = None;
    for l in &left {
        for r in &right {
            let cand = build(*l, *r);
            let score = reversals(&cand);
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                best = Some((score, cand));
            }
        }
    }
    best.map(|(_, p)| p).unwrap_or_else(|| build(None, None))
}

/// The sheet after dragging vertex `k` of wire `wi` to `to` (snapped by the caller), rebuilt from `start` for one step
/// of the drag. Other wires and objects stay where they are; a wire end that sat on a pin is not followed.
#[cfg(test)]
pub fn vertex_drag_result(start: &Sheet, wi: usize, k: usize, to: [f32; 2]) -> Sheet {
    stretch_result(start, wi, k, &[], to)
}

/// The handles of a multi-selection: every vertex of each wire in `wires`, as (wire, point index, position).
pub fn multi_vertex_handles(sheet: &Sheet, wires: &[usize]) -> Vec<(usize, usize, Pos2)> {
    wires
        .iter()
        .flat_map(|&wi| vertex_handles(sheet, wi, None).into_iter().map(move |(k, q)| (wi, k, q)))
        .collect()
}

/// The (wire, point index) of the handle of a wire in `wires` under `p` (within `tol`), if any.
pub fn multi_vertex_hit(sheet: &Sheet, wires: &[usize], p: Pos2, tol: f32) -> Option<(usize, usize)> {
    multi_vertex_handles(sheet, wires)
        .into_iter()
        .find(|(_, _, q)| q.distance(p) <= tol)
        .map(|(wi, k, _)| (wi, k))
}

/// The vertices that move along with the dragged vertex `(wi, k)` when a handle drag stretches the selected wires
/// `wires` (`wi` among them). At most one vertex per other wire:
/// - the dragged vertex is an end of its wire: in each other wire, the end on the same side along the dragged end
///   segment's direction (the end with the larger projection on it; a tie takes the last point).
/// - the dragged vertex is an inner corner: in each other wire with the same number of points, the vertex with the same
///   index. A wire with another number of points is left alone.
///
/// Returns the pairs (wire, point index), without `(wi, k)`.
pub fn stretch_partners(sheet: &Sheet, wi: usize, k: usize, wires: &[usize]) -> Vec<(usize, usize)> {
    let Some(w) = sheet.wires.get(wi) else { return vec![] };
    let n = w.points.len();
    if n < 2 || k >= n {
        return vec![];
    }
    let mut others: Vec<usize> = vec![];
    for &o in wires {
        if o != wi && o < sheet.wires.len() && !others.contains(&o) {
            others.push(o);
        }
    }
    let mut out = vec![];
    if k == 0 || k == n - 1 {
        // The end segment's direction, from its neighbour to the dragged end.
        let nb = if k == 0 { 1 } else { n - 2 };
        let dir = p2(w.points[k]) - p2(w.points[nb]);
        if dir.length() < EPS {
            return vec![];
        }
        let u = dir / dir.length();
        for o in others {
            let pts = &sheet.wires[o].points;
            if pts.len() < 2 {
                continue;
            }
            let along = |q: [f32; 2]| q[0] * u.x + q[1] * u.y;
            let (first, last) = (along(pts[0]), along(pts[pts.len() - 1]));
            // The later end along `u`; a tie within EPS goes to the last point.
            let end = if last + EPS >= first { pts.len() - 1 } else { 0 };
            out.push((o, end));
        }
    } else {
        for o in others {
            if sheet.wires[o].points.len() == n {
                out.push((o, k));
            }
        }
    }
    out
}

/// The sheet after a stretch: vertex `(wi, k)` moves to `to` (snapped by the caller) and each partner vertex (from
/// `stretch_partners`) moves by the same delta. Each wire is re-routed as `vertex_drag_result` does, so the paths stay
/// orthogonal. Built from `start`; no other object moves, and nothing is merged (the caller ends the drag).
pub fn stretch_result(start: &Sheet, wi: usize, k: usize, partners: &[(usize, usize)], to: [f32; 2]) -> Sheet {
    let mut out = start.clone();
    let Some(from) = start.wires.get(wi).and_then(|w| w.points.get(k)).copied() else {
        return out;
    };
    let delta = [to[0] - from[0], to[1] - from[1]];
    let mut moves: Vec<(usize, usize, [f32; 2])> = vec![(wi, k, to)];
    for &(pw, pk) in partners {
        if let Some(q) = start.wires.get(pw).and_then(|w| w.points.get(pk)) {
            moves.push((pw, pk, [q[0] + delta[0], q[1] + delta[1]]));
        }
    }
    for (mw, mk, target) in moves {
        let pts = move_vertex_points(&start.wires[mw].points, mk, target);
        if pts.len() >= 2 {
            out.wires[mw].points = pts;
        }
    }
    out
}

/// One step of a vertex-handle drag (`super::VertexDrag`): the sheet is rebuilt from the press's start with the vertex
/// at `to` and its partners moved by the same delta. The first real change pushes the start as one undo step. Returns
/// true when the sheet changed.
pub(super) fn vertex_drag_step(sheet: &mut Sheet, vd: &mut super::VertexDrag, undo: &mut Vec<Sheet>, redo: &mut Vec<Sheet>, to: [f32; 2]) -> bool {
    if vd.drawing {
        // A vertex of a drawn line: only that point moves.
        let next = drawing_vertex_result(&vd.start, vd.wi, vd.k, to);
        if next.drawings.get(vd.wi) == sheet.drawings.get(vd.wi) {
            return false;
        }
        if !vd.pushed {
            undo.push(vd.start.clone());
            redo.clear();
            vd.pushed = true;
        }
        *sheet = next;
        return true;
    }
    let next = stretch_result(&vd.start, vd.wi, vd.k, &vd.partners, to);
    if next.wires.iter().map(|w| &w.points).eq(sheet.wires.iter().map(|w| &w.points)) {
        return false;
    }
    if !vd.pushed {
        undo.push(vd.start.clone());
        redo.clear();
        vd.pushed = true;
    }
    *sheet = next;
    true
}

/// True when nothing but the wires `skip` is connected at `p`: no pin, junction, other wire, net label, port, off-sheet
/// connector, bus or bus entry.
fn joint_free(sheet: &Sheet, p: Pos2, skip: &[usize]) -> bool {
    let on_bus = sheet
        .buses
        .iter()
        .any(|b| b.points.iter().any(|q| p2(*q).distance(p) < EPS) || b.points.windows(2).any(|s| seg_dist(p, p2(s[0]), p2(s[1])) < EPS));
    !connected_at(sheet, p, skip) && !super::connect::object_point(sheet, p) && !on_bus && !sheet.labels.iter().any(|l| p2(l.pos).distance(p) < EPS)
}

/// Shrinks a back-track at the end of wire `wi`: when the last point lies on the line of the last piece, between the
/// piece's start and its turn, that last point is cut so the wire stops at the turn's far side (its outer extent).
/// Nothing may be connected at the cut point. Returns true when a point was cut.
fn trim_end_backtrack(sheet: &mut Sheet, wi: usize) -> bool {
    let mut cut = false;
    loop {
        let pts = &sheet.wires[wi].points;
        let n = pts.len();
        if n < 3 {
            break;
        }
        let (a, b, c) = (p2(pts[n - 3]), p2(pts[n - 2]), p2(pts[n - 1]));
        let (ab, ac) = (b - a, c - a);
        let collinear = (ab.x * ac.y - ab.y * ac.x).abs() <= 1e-3 * ab.length() * ac.length();
        let between = ac.dot(ab) >= 0.0 && ac.length() < ab.length() - EPS;
        if !(collinear && between) || !joint_free(sheet, c, &[wi]) {
            break;
        }
        sheet.wires[wi].points.pop();
        cut = true;
    }
    cut
}

/// Finds two wires `i` and `j` (ends `ei`, `ej`: 0 = first point, 1 = last) that meet at one point, go straight on
/// through it (their pieces at the joint are opposite) and have nothing else connected there.
fn find_straight_joint(sheet: &Sheet) -> Option<(usize, usize, usize, usize)> {
    let end = |w: usize, e: usize| {
        let pts = &sheet.wires[w].points;
        if e == 0 {
            pts[0]
        } else {
            pts[pts.len() - 1]
        }
    };
    // The point next to end `e` of wire `w`, inside the wire.
    let next = |w: usize, e: usize| {
        let pts = &sheet.wires[w].points;
        if e == 0 {
            pts[1]
        } else {
            pts[pts.len() - 2]
        }
    };
    let n = sheet.wires.len();
    for i in 0..n {
        for j in i + 1..n {
            for ei in 0..2 {
                for ej in 0..2 {
                    let (p, q) = (end(i, ei), end(j, ej));
                    if !same(p, q) {
                        continue;
                    }
                    let (oi, oj) = (p2(next(i, ei)) - p2(p), p2(next(j, ej)) - p2(p));
                    let straight = oi.dot(oj) < 0.0 && (oi.x * oj.y - oi.y * oj.x).abs() <= 1e-3 * oi.length() * oj.length();
                    if straight && joint_free(sheet, p2(p), &[i, j]) {
                        return Some((i, ei, j, ej));
                    }
                }
            }
        }
    }
    None
}

/// Normalises the wires after a placement, a drag or a vertex move. Inside a wire: zero-length pieces go, a collinear
/// corner goes, and a back-track at either end shrinks to the outer extent. Two wires that meet end to end, straight
/// through, with nothing else at the joint (`joint_free`), become one wire; it keeps the properties of the lower-indexed
/// wire. Returns the index map from before to after: `map[old]` is the new index of that wire, or None when it was
/// dropped (zero-length); a merged-away wire maps to the wire it merged into.
pub fn merge_collinear(sheet: &mut Sheet) -> Vec<Option<usize>> {
    let n0 = sheet.wires.len();
    // Original index of each current wire, kept in step with `sheet.wires`.
    let mut ids: Vec<usize> = (0..n0).collect();
    // (removed, kept) original indices, in the order the merges happened.
    let mut merged_into: Vec<(usize, usize)> = vec![];
    let mut k = 0;
    while k < sheet.wires.len() {
        sheet.wires[k].points.dedup_by(|a, b| same(*a, *b));
        if sheet.wires[k].points.len() < 2 {
            sheet.wires.remove(k);
            ids.remove(k);
        } else {
            k += 1;
        }
    }
    for wi in 0..sheet.wires.len() {
        trim_end_backtrack(sheet, wi);
        sheet.wires[wi].points.reverse();
        trim_end_backtrack(sheet, wi);
        sheet.wires[wi].points.reverse();
    }
    drop_collinear(sheet);
    while let Some((i, ei, j, ej)) = find_straight_joint(sheet) {
        // Orient both wires so the joint is the end of `a` and the start of `b`.
        let mut a = sheet.wires[i].points.clone();
        if ei == 0 {
            a.reverse();
        }
        let mut b = sheet.wires[j].points.clone();
        if ej == 1 {
            b.reverse();
        }
        a.extend_from_slice(&b[1..]);
        let (keep, drop) = (i.min(j), i.max(j));
        sheet.wires[keep].points = a;
        sheet.wires.remove(drop);
        merged_into.push((ids[drop], ids[keep]));
        ids.remove(drop);
    }
    drop_collinear(sheet);
    let mut map: Vec<Option<usize>> = vec![None; n0];
    for (new, &orig) in ids.iter().enumerate() {
        map[orig] = Some(new);
    }
    // A merge that happened later can have taken the wire this one merged into: follow the chain back to the end.
    for &(gone, kept) in merged_into.iter().rev() {
        map[gone] = map[kept];
    }
    map
}

/// Follows a selection through the index map of `merge_collinear`: a wire merged into another selects that one, a
/// dropped wire clears its selection, and later wires move down. Duplicates in `multi` are removed. Returns true when
/// the selection changed.
pub fn remap_selection(sel: &mut Sel, multi: &mut Vec<Sel>, map: &[Option<usize>]) -> bool {
    let to = |s: Sel| -> Option<Sel> {
        match s {
            Sel::Wire(i) => match map.get(i) {
                Some(m) => m.map(Sel::Wire),
                None => Some(s),
            },
            _ => Some(s),
        }
    };
    let before = (*sel, multi.clone());
    *sel = to(*sel).unwrap_or(Sel::None);
    let mut out: Vec<Sel> = vec![];
    for s in multi.iter().filter_map(|&s| to(s)) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    *multi = out;
    before != (*sel, multi.clone())
}

/// True when point `p` of wire `wi` is held by something that stays put: a pin, a junction, a port
/// or off-sheet connector, or the middle of another wire (a T this wire ends on). The end of another
/// wire at `p` is not held: it follows the move (`follow_moved`).
fn held(sheet: &Sheet, p: Pos2, wi: usize) -> bool {
    let through = sheet.wires.iter().enumerate().any(|(k, o)| {
        k != wi
            && o.points.len() >= 2
            && p2(o.points[0]).distance(p) >= EPS
            && p2(o.points[o.points.len() - 1]).distance(p) >= EPS
            && o.points.windows(2).any(|s| seg_dist(p, p2(s[0]), p2(s[1])) < EPS)
    });
    sheet.parts.iter().any(|part| pins_world(sheet, part).iter().any(|q| q.distance(p) < EPS))
        || sheet.junctions.iter().any(|j| p2(j.pos).distance(p) < EPS)
        || through
        || super::connect::object_point(sheet, p)
}

/// The sheet after resizing sheet symbol `idx` by its handle `h` to `to`, rebuilt from `start` (one step of the
/// resize). Wire ends that sat on an entry's hot point move to the new point, with one elbow where the wire would
/// turn diagonal (the leg leaving an entry is horizontal on a left or right edge, vertical on a top or bottom one).
/// Junctions, net labels, ports and off-sheet connectors on a moved hot point move with it.
pub fn resize_symbol_result(start: &Sheet, idx: usize, h: note_resize::Handle, to: Pos2, grid: f32) -> Sheet {
    let mut out = start.clone();
    let Some(old) = start.sheet_symbols.get(idx) else { return out };
    let new = super::obj_sheet::resize_symbol(old, h, to, grid);
    // Each entry that moved: its old hot point, its new one, and whether its leg leaves horizontally.
    let moved: Vec<(Pos2, Pos2, bool)> = old
        .entries
        .iter()
        .zip(&new.entries)
        .map(|(a, b)| {
            (
                super::obj_sheet::entry_pos(old, a),
                super::obj_sheet::entry_pos(&new, b),
                matches!(a.side, EntrySide::Left | EntrySide::Right),
            )
        })
        .filter(|(a, b, _)| a.distance(*b) >= EPS)
        .collect();
    out.sheet_symbols[idx] = new;
    follow_hot_points(start, &mut out, &moved);
    out
}

/// The sheet after moving entry `ei` of sheet symbol `si` to where `to` lands on its block (`sheet_links::place_entry`:
/// the nearest edge, a grid offset, a free step), rebuilt from `start`. The wire ends on its old hot point move to the
/// new one, with an elbow where the leg would turn diagonal. Nothing changes when no edge has a free step.
pub fn move_entry_result(start: &Sheet, si: usize, ei: usize, to: Pos2, grid: f32) -> Sheet {
    let mut out = start.clone();
    let Some(sym) = start.sheet_symbols.get(si) else { return out };
    let Some(e) = sym.entries.get(ei) else { return out };
    let Some((side, offset)) = super::sheet_links::place_entry(sym, ei, to, grid) else {
        return out;
    };
    let old = super::obj_sheet::entry_pos(sym, e);
    let mut new_sym = sym.clone();
    new_sym.entries[ei].side = side;
    new_sym.entries[ei].offset = offset;
    let new = super::obj_sheet::entry_pos(&new_sym, &new_sym.entries[ei]);
    if old.distance(new) < EPS {
        return out;
    }
    let moved = [(old, new, matches!(side, EntrySide::Left | EntrySide::Right))];
    out.sheet_symbols[si] = new_sym;
    follow_hot_points(start, &mut out, &moved);
    out
}

/// Moves the points that sat on the hot points of entries (`moved`: old point, new point, whether the leg leaving the
/// new point is horizontal) to the new points: the wire ends and points on them (one elbow where a segment turns
/// diagonal), and the junctions, net labels, ports and off-sheet connectors on them. `out` is the sheet being built
/// from `start`.
fn follow_hot_points(start: &Sheet, out: &mut Sheet, moved: &[(Pos2, Pos2, bool)]) {
    let moved_at = |p: [f32; 2]| moved.iter().find(|(a, _, _)| a.distance(p2(p)) < EPS).copied();
    for w in out.wires.iter_mut() {
        if !w.points.iter().any(|&q| moved_at(q).is_some()) {
            continue;
        }
        // The points with the moved ends replaced, each with the leg direction of its entry (None: not moved).
        let pts: Vec<([f32; 2], Option<bool>)> = w
            .points
            .iter()
            .map(|&q| match moved_at(q) {
                Some((_, b, horizontal)) => ([b.x, b.y], Some(horizontal)),
                None => (q, None),
            })
            .collect();
        // Where a segment with a moved end is no longer axis-aligned, one elbow makes it two axis-aligned legs.
        let mut fixed: Vec<[f32; 2]> = Vec::with_capacity(pts.len() + 2);
        for k in 0..pts.len() {
            if k > 0 {
                let ((a, la), (b, lb)) = (pts[k - 1], pts[k]);
                if (la.is_some() || lb.is_some()) && (a[0] - b[0]).abs() >= EPS && (a[1] - b[1]).abs() >= EPS {
                    let horizontal = la.or(lb).unwrap_or(true);
                    fixed.push(if horizontal { [b[0], a[1]] } else { [a[0], b[1]] });
                }
            }
            fixed.push(pts[k].0);
        }
        fixed.dedup_by(|a, b| same(*a, *b));
        w.points = fixed;
    }
    for (i, j) in start.junctions.iter().enumerate() {
        if let Some((_, b, _)) = moved_at(j.pos) {
            out.junctions[i].pos = [b.x, b.y];
        }
    }
    for (i, l) in start.labels.iter().enumerate() {
        if let Some((_, b, _)) = moved_at(l.pos) {
            out.labels[i].pos = [b.x, b.y];
        }
    }
    for (i, x) in start.ports.iter().enumerate() {
        if let Some((_, b, _)) = moved_at(x.pos) {
            out.ports[i].pos = [b.x, b.y];
        }
    }
    for (i, x) in start.off_sheets.iter().enumerate() {
        if let Some((_, b, _)) = moved_at(x.pos) {
            out.off_sheets[i].pos = [b.x, b.y];
        }
    }
}

/// After the segment `a`-`b` of wire `wi` moved by `v`: the other wires' ends on it move with it
/// (an end that met a moved end, or a T stem on the segment), with a corner where the stem turns,
/// and junction dots on it move too. `a_moves` / `b_moves` say whether that end moved (a held end
/// stays put, and so do the ends on it).
fn follow_moved(sheet: &mut Sheet, wi: usize, (a, b): (Pos2, Pos2), v: Vec2, (a_moves, b_moves): (bool, bool)) {
    let moves = |q: Pos2| -> bool {
        if q.distance(a) < EPS {
            return a_moves;
        }
        if q.distance(b) < EPS {
            return b_moves;
        }
        seg_dist(q, a, b) < EPS
    };
    for (k, o) in sheet.wires.iter_mut().enumerate() {
        let n = o.points.len();
        if k == wi || n < 2 {
            continue;
        }
        let orig = o.points.clone();
        let (s_on, e_on) = (moves(p2(orig[0])), moves(p2(orig[n - 1])));
        if !s_on && !e_on {
            continue;
        }
        let mut pts = orig.clone();
        if s_on {
            pts[0] = [orig[0][0] + v.x, orig[0][1] + v.y];
        }
        if e_on {
            pts[n - 1] = [orig[n - 1][0] + v.x, orig[n - 1][1] + v.y];
        }
        if s_on {
            if let Some(c) = corner(orig[0], orig[1], pts[0], pts[1]) {
                pts.insert(1, c);
            }
        }
        if e_on {
            let l = pts.len();
            if let Some(c) = corner(orig[n - 1], orig[n - 2], pts[l - 1], pts[l - 2]) {
                pts.insert(l - 1, c);
            }
        }
        pts.dedup_by(|x, y| same(*x, *y));
        o.points = pts;
    }
    // Dots and the net labels, ports and off-sheet connectors on the moved points go with them.
    let shift = |pos: &mut [f32; 2]| {
        if moves(p2(*pos)) {
            *pos = [pos[0] + v.x, pos[1] + v.y];
        }
    };
    sheet.junctions.iter_mut().for_each(|j| shift(&mut j.pos));
    sheet.labels.iter_mut().for_each(|l| shift(&mut l.pos));
    sheet.ports.iter_mut().for_each(|x| shift(&mut x.pos));
    sheet.off_sheets.iter_mut().for_each(|x| shift(&mut x.pos));
}

/// Moves segment `seg` of wire `wi` across its direction: a horizontal segment by `dy`, a vertical
/// one by `dx` (the other component is ignored). The neighbouring pieces stretch or shrink, so the
/// wire stays orthogonal and joined. If the segment starts or ends on a held point (a pin, a junction,
/// another wire), a short stub keeps that point where it was. Returns the index of the moved
/// segment after the move (it changes when a stub is added or dropped), or None when `seg` is not
/// a segment that can move.
pub fn drag_segment(sheet: &mut Sheet, wi: usize, seg: usize, dx: f32, dy: f32) -> Option<usize> {
    let pts = sheet.wires.get(wi)?.points.clone();
    let (n, k) = (pts.len(), seg);
    if k + 1 >= n {
        return None;
    }
    let (a, b) = (p2(pts[k]), p2(pts[k + 1]));
    let horizontal = (a.y - b.y).abs() < 0.01 && (a.x - b.x).abs() >= 0.01;
    let vertical = (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() >= 0.01;
    if !horizontal && !vertical {
        return None;
    }
    let v = if horizontal { Vec2::new(0.0, dy) } else { Vec2::new(dx, 0.0) };
    if v == Vec2::ZERO {
        return Some(k);
    }
    let (av, bv) = (a + v, b + v);
    let start_stub = k == 0 && held(sheet, a, wi);
    let end_stub = k + 2 == n && held(sheet, b, wi);
    let q = |p: Pos2| [p.x, p.y];
    let (mut out, mut idx) = (pts.clone(), k);
    match (start_stub, end_stub) {
        // [a, a+v, b+v, b]: the stubs keep both held ends in place.
        (true, true) => {
            out = vec![pts[0], q(av), q(bv), pts[1]];
            idx = 1;
        }
        (true, false) => {
            out = vec![pts[0], q(av), q(bv)];
            out.extend_from_slice(&pts[2..]);
            idx = 1;
        }
        (false, true) => {
            out = pts[..k].to_vec();
            out.extend([q(av), q(bv), pts[k + 1]]);
        }
        (false, false) => {
            out[k] = q(av);
            out[k + 1] = q(bv);
        }
    }
    // A neighbour piece that shrank to nothing leaves a repeated point: drop it.
    if idx >= 1 && same(out[idx - 1], out[idx]) {
        out.remove(idx - 1);
        idx -= 1;
    }
    if idx + 2 < out.len() && same(out[idx + 1], out[idx + 2]) {
        out.remove(idx + 2);
    }
    sheet.wires[wi].points = out;
    follow_moved(sheet, wi, (a, b), v, (!start_stub, !end_stub));
    Some(idx)
}

/// Moves point `k` of wire `wi` to `to` (typed in Properties). An end uses the rubber-band rule of `drag_result`:
/// the wire becomes an L from the new end to its first anchor. Another wire ending on the old point is rebuilt the
/// same way, and dots, labels, ports and off-sheet connectors on the old point go with it. An inner point keeps the
/// wire orthogonal by an elbow on each side that is not aligned. True when the sheet changed.
pub fn move_wire_point(sheet: &mut Sheet, wi: usize, k: usize, to: [f32; 2]) -> bool {
    let Some(w) = sheet.wires.get(wi) else { return false };
    let pts = w.points.clone();
    let n = pts.len();
    if k >= n || same(pts[k], to) {
        return false;
    }
    let old = pts[k];
    let start = sheet.clone();
    let mut out: Vec<[f32; 2]>;
    if k == 0 || k + 1 == n {
        let fwd = k == 0;
        let oriented: Vec<[f32; 2]> = if fwd { pts.clone() } else { pts.iter().rev().copied().collect() };
        out = rebuild_from_start(&start, &[], wi, &oriented, to);
        if !fwd {
            out.reverse();
        }
    } else {
        out = pts.clone();
        out[k] = to;
        let prev = pts[k - 1];
        let next = pts[k + 1];
        let mut fixed = vec![];
        fixed.extend_from_slice(&out[..k]);
        if prev[0] != to[0] && prev[1] != to[1] {
            fixed.push([to[0], prev[1]]);
        }
        fixed.push(to);
        if next[0] != to[0] && next[1] != to[1] {
            fixed.push([next[0], to[1]]);
        }
        fixed.extend_from_slice(&out[k + 1..]);
        out = fixed;
    }
    out.dedup_by(|a, b| same(*a, *b));
    if out.len() < 2 {
        return false;
    }
    sheet.wires[wi].points = out;
    for (j, other) in start.wires.iter().enumerate() {
        if j == wi || other.points.len() < 2 {
            continue;
        }
        let m = other.points.len();
        let at_start = same(other.points[0], old);
        let at_end = same(other.points[m - 1], old);
        if at_start == at_end {
            continue;
        }
        let rebuilt = if at_start {
            rebuild_from_start(&start, &[], j, &other.points, to)
        } else {
            let rev: Vec<[f32; 2]> = other.points.iter().rev().copied().collect();
            let mut p = rebuild_from_start(&start, &[], j, &rev, to);
            p.reverse();
            p
        };
        sheet.wires[j].points = rebuilt;
    }
    let carry = |pos: &mut [f32; 2]| {
        if same(*pos, old) {
            *pos = to;
        }
    };
    sheet.junctions.iter_mut().for_each(|x| carry(&mut x.pos));
    sheet.labels.iter_mut().for_each(|x| carry(&mut x.pos));
    sheet.ports.iter_mut().for_each(|x| carry(&mut x.pos));
    sheet.off_sheets.iter_mut().for_each(|x| carry(&mut x.pos));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Library;
    use crate::netlist::extract;

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    fn sheet_with(wires: Vec<Wire>) -> Sheet {
        Sheet {
            grid: 10.0,
            wires,
            ..Sheet::default()
        }
    }

    fn all_orthogonal(s: &Sheet) -> bool {
        s.wires
            .iter()
            .all(|w| w.points.windows(2).all(|p| (p[0][0] - p[1][0]).abs() < EPS || (p[0][1] - p[1][1]).abs() < EPS))
    }

    #[test]
    fn break_in_the_middle_makes_two_wires() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0)])]);
        assert!(break_wire(&mut s, [40.0, 0.0]));
        assert_eq!(s.wires.len(), 2);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
        assert_eq!(s.wires[1].points, vec![[40.0, 0.0], [100.0, 0.0]]);
    }

    #[test]
    fn break_snaps_to_grid_and_splits_at_a_corner() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])]);
        // 41.2 snaps to 40 on the grid; the break is on the first leg.
        assert!(break_wire(&mut s, [41.2, 0.3]));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
        assert_eq!(s.wires[1].points, vec![[40.0, 0.0], [100.0, 0.0], [100.0, 50.0]]);
        // Breaking at an existing corner shares that corner.
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])]);
        assert!(break_wire(&mut s, [100.0, 0.0]));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [100.0, 0.0]]);
        assert_eq!(s.wires[1].points, vec![[100.0, 0.0], [100.0, 50.0]]);
    }

    #[test]
    fn break_at_an_end_or_off_wire_does_nothing() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0)])]);
        assert!(!break_wire(&mut s, [0.0, 0.0]), "a wire end is not a break");
        assert!(!break_wire(&mut s, [50.0, 30.0]), "off the wire");
        assert_eq!(s.wires.len(), 1);
    }

    #[test]
    fn join_merges_collinear_neighbours() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (50.0, 0.0)]), wire(&[(50.0, 0.0), (100.0, 0.0)])]);
        assert_eq!(join_wires(&mut s), 1);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [100.0, 0.0]], "the collinear joint point is dropped");
    }

    #[test]
    fn join_keeps_an_l_corner() {
        let mut s = sheet_with(vec![wire(&[(50.0, 0.0), (0.0, 0.0)]), wire(&[(50.0, 0.0), (50.0, 50.0)])]);
        assert_eq!(join_wires(&mut s), 1);
        assert_eq!(s.wires[0].points.len(), 3);
    }

    #[test]
    fn join_respects_a_third_wire_at_the_joint() {
        // Three wire ends meet at (50, 0): a T, not a plain joint.
        let mut s = sheet_with(vec![
            wire(&[(0.0, 0.0), (50.0, 0.0)]),
            wire(&[(50.0, 0.0), (100.0, 0.0)]),
            wire(&[(50.0, -50.0), (50.0, 0.0)]),
        ]);
        assert_eq!(join_wires(&mut s), 0);
        assert_eq!(s.wires.len(), 3);
        // A wire running across the joint (its interior, not an end) also blocks it.
        let mut s = sheet_with(vec![
            wire(&[(0.0, 0.0), (50.0, 0.0)]),
            wire(&[(50.0, 0.0), (100.0, 0.0)]),
            wire(&[(50.0, -30.0), (50.0, 30.0)]),
        ]);
        assert_eq!(join_wires(&mut s), 0);
    }

    #[test]
    fn join_respects_a_junction_at_the_joint() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (50.0, 0.0)]), wire(&[(50.0, 0.0), (100.0, 0.0)])]);
        s.junctions.push(Junction::at([50.0, 0.0]));
        assert_eq!(join_wires(&mut s), 0);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn space_during_a_drag_turns_the_part_once_and_the_drag_keeps_going() {
        use super::super::{Drag, Sel};
        use eframe::egui::{pos2, vec2};
        let mut sheet = Sheet::default();
        sheet.parts.push(Part {
            pos: [100.0, 100.0],
            ..Part::default()
        });
        let start = sheet.clone();
        let mut d = Drag {
            grab: vec2(0.0, 0.0),
            before: Some(start.clone()),
            start,
            set: vec![Sel::Part(0)],
            origin: pos2(100.0, 100.0),
            last: None,
        };
        let (mut undo, mut redo) = (vec![], vec![]);
        assert!(drag_step(&mut sheet, &mut d, vec2(10.0, 0.0), false, &mut undo, &mut redo));
        assert_eq!(sheet.parts[0].pos, [110.0, 100.0]);
        // Space: the part turns about its own anchor, where it is on screen; the move so far stays.
        assert!(drag_turn(&mut sheet, &mut d, &mut undo, &mut redo));
        assert_eq!((sheet.parts[0].rot, sheet.parts[0].pos), (3, [110.0, 100.0]), "counter-clockwise");
        // One undo step for the whole drag, holding the sheet from before it.
        assert_eq!(undo.len(), 1);
        assert_eq!(undo[0].parts[0].pos, [100.0, 100.0]);
        assert_eq!(undo[0].parts[0].rot, 0);
        // The drag goes on from the turned start: a further move keeps the turn.
        assert!(drag_step(&mut sheet, &mut d, vec2(20.0, 0.0), false, &mut undo, &mut redo));
        assert_eq!((sheet.parts[0].rot, sheet.parts[0].pos), (3, [120.0, 100.0]));
        assert_eq!(undo.len(), 1, "the drag is still one undo step");
        // An empty set gives no turn.
        let mut none = Drag {
            grab: vec2(0.0, 0.0),
            before: None,
            start: sheet.clone(),
            set: vec![],
            origin: pos2(0.0, 0.0),
            last: None,
        };
        assert!(!drag_turn(&mut sheet, &mut none, &mut undo, &mut redo));
    }

    #[test]
    fn drag_connected_moves_the_end_on_a_pin_and_keeps_it_orthogonal() {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        s.parts.push(Part {
            uid: 0,
            symbol: "Resistor".into(),
            pos: [200.0, 250.0],
            rot: 0,
            designator: "R1".into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        });
        s.ensure_defs();
        let pin = pins_world(&s, &s.parts[0])[1];
        // Horizontal leg leaving the pin, then a vertical leg down.
        s.wires.push(wire(&[(pin.x, pin.y), (pin.x + 60.0, pin.y), (pin.x + 60.0, pin.y + 60.0)]));
        assert!(all_orthogonal(&s));

        s.parts[0].pos[1] += 30.0;
        assert_eq!(drag_connected(&mut s, 0, 0.0, 30.0), 1);
        let pts = &s.wires[0].points;
        assert_eq!(pts[0], [pin.x, pin.y + 30.0], "the end follows the pin");
        assert_eq!(pts[1], [pin.x, pin.y], "one corner keeps the leg vertical");
        assert_eq!(pts[2], [pin.x + 60.0, pin.y]);
        assert!(all_orthogonal(&s));

        // A vertical leg leaving the pin: moving the part sideways keeps it orthogonal too.
        let pin = pins_world(&s, &s.parts[0])[1];
        s.wires.clear();
        s.wires.push(wire(&[(pin.x, pin.y), (pin.x, pin.y - 60.0), (pin.x + 60.0, pin.y - 60.0)]));
        s.parts[0].pos[0] += 30.0;
        assert_eq!(drag_connected(&mut s, 0, 30.0, 0.0), 1);
        assert!(all_orthogonal(&s));
        assert_eq!(s.wires[0].points[0], [pin.x + 30.0, pin.y]);
    }

    #[test]
    fn drag_connected_ignores_wires_away_from_the_pins() {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        s.parts.push(Part {
            uid: 0,
            symbol: "Resistor".into(),
            pos: [200.0, 250.0],
            rot: 0,
            designator: "R1".into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        });
        s.ensure_defs();
        s.wires.push(wire(&[(0.0, 0.0), (0.0, 100.0)]));
        s.parts[0].pos[1] += 30.0;
        assert_eq!(drag_connected(&mut s, 0, 0.0, 30.0), 0);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [0.0, 100.0]]);
        assert_eq!(drag_connected(&mut s, 0, 0.0, 0.0), 0);
    }

    #[test]
    fn zero_length_cleanup() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (0.0, 0.0)]), wire(&[(0.0, 0.0), (0.0, 0.0), (10.0, 0.0)])]);
        // First wire: one repeated point, left with one point, so the wire goes (1 point + 1 wire).
        // Second wire: one repeated point (1 point).
        assert_eq!(remove_zero_length(&mut s), 1 + 1 + 1);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [10.0, 0.0]]);
        assert_eq!(remove_zero_length(&mut s), 0);
    }

    #[test]
    fn delete_segment_splits_the_polyline() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 10.0)])]);
        assert!(delete_segment(&mut s, 0, 1));
        assert_eq!(s.wires.len(), 2);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [10.0, 0.0]]);
        assert_eq!(s.wires[1].points, vec![[20.0, 0.0], [20.0, 10.0]]);
        // Deleting the first segment leaves only the rest of the wire.
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0)])]);
        assert!(delete_segment(&mut s, 0, 0));
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[10.0, 0.0], [20.0, 0.0]]);
        assert!(!delete_segment(&mut s, 0, 5), "no such segment");
    }

    fn junction_at(s: &Sheet, p: [f32; 2]) -> bool {
        s.junctions.iter().any(|j| j.pos == p)
    }

    #[test]
    fn an_l_wire_joined_end_to_end_follows_the_moved_segment() {
        // A: (0,0)-(100,0)-(100,50); B starts where A ends: (100,50)-(150,50)-(150,100).
        let mut s = sheet_with(vec![
            wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)]),
            wire(&[(100.0, 50.0), (150.0, 50.0), (150.0, 100.0)]),
        ]);
        assert_eq!(drag_segment(&mut s, 0, 1, 20.0, 0.0), Some(1));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [120.0, 0.0], [120.0, 50.0]]);
        assert_eq!(
            s.wires[1].points,
            vec![[120.0, 50.0], [150.0, 50.0], [150.0, 100.0]],
            "B's end follows A's moved end"
        );
        assert!(all_orthogonal(&s));
    }

    #[test]
    fn a_t_stem_and_its_dot_follow_the_bar() {
        // Bar A runs across; stem B comes down onto its middle, with the automatic dot there.
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0)]), wire(&[(50.0, -50.0), (50.0, 0.0)])]);
        s.junctions.push(Junction {
            color: None,
            locked: false,
            size: Default::default(),
            pos: [50.0, 0.0],
            auto: true,
        });
        assert_eq!(drag_segment(&mut s, 0, 0, 0.0, 20.0), Some(0));
        assert_eq!(s.wires[0].points, vec![[0.0, 20.0], [100.0, 20.0]]);
        assert_eq!(s.wires[1].points, vec![[50.0, -50.0], [50.0, 20.0]], "the stem's end slides with the bar");
        assert!(junction_at(&s, [50.0, 20.0]) && !junction_at(&s, [50.0, 0.0]), "the dot moves with the T");
        finish_drag(&mut s);
        let spots = super::super::connect::junction_spots(&s);
        assert_eq!(spots, vec![eframe::egui::pos2(50.0, 20.0)], "the T is still a T, so the dot stays");
        assert_eq!(s.junctions.len(), 1);
    }

    #[test]
    fn moving_a_wire_with_a_t_stem_moves_the_stem_and_its_dot() {
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (100.0, 0.0)]), wire(&[(50.0, -50.0), (50.0, 0.0)])]);
        let mut s = s;
        s.junctions.push(Junction {
            color: None,
            locked: false,
            size: Default::default(),
            pos: [50.0, 0.0],
            auto: true,
        });
        let r = drag_result(&s, &[Sel::Wire(0)], Vec2::new(0.0, 20.0), false);
        assert_eq!(r.wires[0].points, vec![[0.0, 20.0], [100.0, 20.0]]);
        assert_eq!(r.wires[1].points, vec![[50.0, -50.0], [50.0, 20.0]]);
        assert!(junction_at(&r, [50.0, 20.0]));
        // Ctrl: the stem stays where it was, and so does the dot.
        let r = drag_result(&s, &[Sel::Wire(0)], Vec2::new(0.0, 20.0), true);
        assert_eq!(r.wires[1].points, vec![[50.0, -50.0], [50.0, 0.0]]);
        assert!(junction_at(&r, [50.0, 0.0]));
    }

    #[test]
    fn a_segment_drag_keeps_the_netlist_of_the_demo() {
        // Every segment of the demo's wires moved a little across its direction: the connectivity
        // (the nets and the pins on them) must not change.
        let project = crate::model::demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.name == "DemoBoard.PrjPcb")
            .unwrap();
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-wire-tests-unused"), false);
        let before = extract(&project, &lib);
        let idx = project.docs.iter().position(|d| matches!(d.kind, DocKind::Sheet(_))).unwrap();
        let DocKind::Sheet(sheet) = &project.docs[idx].kind else { unreachable!() };
        let start: Sheet = (**sheet).clone();
        for wi in 0..start.wires.len() {
            for k in 0..start.wires[wi].points.len().saturating_sub(1) {
                for d in [10.0f32, -10.0] {
                    let mut s = start.clone();
                    if drag_segment(&mut s, wi, k, d, d).is_none() {
                        continue;
                    }
                    finish_drag(&mut s);
                    assert!(all_orthogonal(&s), "wire {wi} segment {k} by {d}");
                    let mut moved = project.clone();
                    moved.docs[idx].kind = DocKind::Sheet(Box::new(s));
                    assert_eq!(extract(&moved, &lib), before, "wire {wi} segment {k} by {d}");
                }
            }
        }
    }

    #[test]
    fn break_then_join_restores_the_demo_netlist() {
        let mut project = crate::model::demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.name == "DemoBoard.PrjPcb")
            .unwrap();
        let lib = Library::open(std::env::temp_dir().join("pcbcraft-wire-tests-unused"), false);
        let before = extract(&project, &lib);
        let sheet = project
            .docs
            .iter_mut()
            .find_map(|d| match &mut d.kind {
                DocKind::Sheet(s) => Some(&mut **s),
                _ => None,
            })
            .unwrap();
        // Demo wire 3 runs from (200, 290) to (360, 290).
        assert!(break_wire(sheet, [280.0, 290.0]));
        assert_eq!(join_wires(sheet), 1);
        assert_eq!(extract(&project, &lib), before);
    }

    fn res_sheet() -> Sheet {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        for (i, x) in [200.0f32, 400.0].iter().enumerate() {
            s.parts.push(Part {
                uid: 0,
                symbol: "Resistor".into(),
                pos: [*x, 250.0],
                rot: 0,
                designator: format!("R{}", i + 1),
                value: "10k".into(),
                description: String::new(),
                component: String::new(),
                mirror_x: false,
                mirror_y: false,
                part: 0,
                params: vec![],
                ..Default::default()
            });
        }
        s.ensure_defs();
        s
    }

    #[test]
    fn zigzag_drag_leaves_at_most_two_segments_to_the_anchor() {
        let mut s = res_sheet();
        let pin = pins_world(&s, &s.parts[0])[1];
        let far = pins_world(&s, &s.parts[1])[0];
        s.wires.push(wire(&[(pin.x, pin.y), (far.x, far.y)]));
        let start = s.clone();
        let mut by = Vec2::ZERO;
        for i in 0..20 {
            by += Vec2::new(if i % 2 == 0 { 30.0 } else { -10.0 }, if i % 3 == 0 { -20.0 } else { 10.0 });
            let r = drag_result(&start, &[Sel::Part(0)], by, false);
            assert!(r.wires[0].points.len() <= 3, "step {i}: {:?}", r.wires[0].points);
            assert!(all_orthogonal(&r));
            s = r;
        }
        finish_drag(&mut s);
        assert!(s.wires[0].points.len() <= 3);
        assert_eq!(*s.wires[0].points.last().unwrap(), [far.x, far.y]);
        assert_eq!(s.wires[0].points[0], [pin.x + by.x, pin.y + by.y]);
    }

    #[test]
    fn ctrl_drag_leaves_wires_alone() {
        let mut s = res_sheet();
        let pin = pins_world(&s, &s.parts[0])[1];
        s.wires.push(wire(&[(pin.x, pin.y), (pin.x + 50.0, pin.y)]));
        let r = drag_result(&s, &[Sel::Part(0)], Vec2::new(0.0, 40.0), true);
        assert_eq!(r.wires[0].points, s.wires[0].points);
        assert_eq!(r.parts[0].pos, [200.0, 290.0]);
        // Without Ctrl the end follows.
        let r = drag_result(&s, &[Sel::Part(0)], Vec2::new(0.0, 40.0), false);
        assert_eq!(r.wires[0].points[0], [pin.x, pin.y + 40.0]);
    }

    #[test]
    fn wire_between_two_pins_of_the_dragged_part_moves_whole() {
        let mut s = res_sheet();
        let p = pins_world(&s, &s.parts[0]);
        s.wires
            .push(wire(&[(p[0].x, p[0].y), (p[0].x, p[0].y - 30.0), (p[1].x, p[0].y - 30.0), (p[1].x, p[1].y)]));
        let r = drag_result(&s, &[Sel::Part(0)], Vec2::new(20.0, 10.0), false);
        let o = &s.wires[0].points;
        for (a, b) in r.wires[0].points.iter().zip(o) {
            assert_eq!(*a, [b[0] + 20.0, b[1] + 10.0]);
        }
    }

    #[test]
    fn group_drag_keeps_inner_wires_and_rebuilds_outer_ones() {
        let mut s = res_sheet();
        let a = pins_world(&s, &s.parts[0]);
        let b = pins_world(&s, &s.parts[1]);
        s.wires.push(wire(&[(a[1].x, a[1].y), (b[0].x, b[0].y)]));
        s.wires.push(wire(&[(a[0].x, a[0].y), (a[0].x - 50.0, a[0].y)]));
        let set = [Sel::Part(0), Sel::Part(1)];
        let r = drag_result(&s, &set, Vec2::new(0.0, 30.0), false);
        assert_eq!(r.wires[0].points, vec![[a[1].x, a[1].y + 30.0], [b[0].x, b[0].y + 30.0]]);
        assert_eq!(r.wires[1].points[0], [a[0].x, a[0].y + 30.0]);
        assert_eq!(*r.wires[1].points.last().unwrap(), [a[0].x - 50.0, a[0].y]);
        assert!(r.wires[1].points.len() <= 3);
    }

    #[test]
    fn label_on_a_wire_end_drags_the_wire() {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        s.wires.push(wire(&[(0.0, 0.0), (100.0, 0.0)]));
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [100.0, 0.0],
            text: "A".into(),
            style: None,
        });
        let r = drag_result(&s, &[Sel::Label(0)], Vec2::new(30.0, 40.0), false);
        assert_eq!(r.wires.len(), 1);
        assert_eq!(r.wires[0].points, vec![[0.0, 0.0], [0.0, 40.0], [130.0, 40.0]]);
        assert_eq!(r.labels[0].pos, [130.0, 40.0]);
    }

    #[test]
    fn label_mid_segment_gets_an_l_wire() {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        s.wires.push(wire(&[(0.0, 0.0), (100.0, 0.0)]));
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [50.0, 0.0],
            text: "A".into(),
            style: None,
        });
        let r = drag_result(&s, &[Sel::Label(0)], Vec2::new(30.0, 40.0), false);
        assert_eq!(r.wires.len(), 2);
        assert_eq!(r.wires[0].points, s.wires[0].points);
        assert_eq!(r.wires[1].points, vec![[50.0, 0.0], [80.0, 0.0], [80.0, 40.0]]);
        let r = drag_result(&s, &[Sel::Label(0)], Vec2::new(30.0, 40.0), true);
        assert_eq!(r.wires.len(), 1);
    }

    #[test]
    fn finish_drag_merges_aligned_pieces() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (10.0, 0.0), (10.0, 0.0), (50.0, 0.0), (50.0, 30.0)])]);
        finish_drag(&mut s);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [50.0, 0.0], [50.0, 30.0]]);
    }
}

#[cfg(test)]
mod segment_drag_tests {
    use super::*;

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    fn orthogonal(s: &Sheet) -> bool {
        s.wires
            .iter()
            .all(|w| w.points.windows(2).all(|p| (p[0][0] - p[1][0]).abs() < EPS || (p[0][1] - p[1][1]).abs() < EPS))
    }

    #[test]
    fn dragging_a_middle_horizontal_segment_keeps_its_neighbours_joined() {
        let mut s = Sheet {
            grid: 10.0,
            wires: vec![wire(&[(0.0, 0.0), (0.0, 50.0), (100.0, 50.0), (100.0, 100.0)])],
            ..Sheet::default()
        };
        assert_eq!(drag_segment(&mut s, 0, 1, 0.0, 20.0), Some(1));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [0.0, 70.0], [100.0, 70.0], [100.0, 100.0]]);
        assert!(orthogonal(&s));
    }

    #[test]
    fn a_vertical_segment_moves_in_x_and_ignores_y() {
        let mut s = Sheet {
            grid: 10.0,
            wires: vec![wire(&[(0.0, 0.0), (0.0, 50.0), (100.0, 50.0)])],
            ..Sheet::default()
        };
        assert_eq!(drag_segment(&mut s, 0, 0, 20.0, 5.0), Some(0));
        assert_eq!(s.wires[0].points, vec![[20.0, 0.0], [20.0, 50.0], [100.0, 50.0]]);
        assert!(orthogonal(&s));
    }

    #[test]
    fn an_end_segment_on_a_junction_gets_a_stub_and_comes_back() {
        let mut s = Sheet {
            grid: 10.0,
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])],
            junctions: vec![Junction::at([0.0, 0.0])],
            ..Sheet::default()
        };
        assert_eq!(drag_segment(&mut s, 0, 0, 0.0, 20.0), Some(1), "the stub is added before the moved segment");
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [0.0, 20.0], [100.0, 20.0], [100.0, 50.0]]);
        assert!(orthogonal(&s));
        // Moving back removes the stub again; the held end never moved.
        assert_eq!(drag_segment(&mut s, 0, 1, 0.0, -20.0), Some(0));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [100.0, 0.0], [100.0, 50.0]]);
    }

    #[test]
    fn an_end_segment_on_a_junction_at_the_far_end_keeps_that_end() {
        let mut s = Sheet {
            grid: 10.0,
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])],
            junctions: vec![Junction::at([100.0, 50.0])],
            ..Sheet::default()
        };
        assert_eq!(drag_segment(&mut s, 0, 1, 20.0, 0.0), Some(1));
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [120.0, 0.0], [120.0, 50.0], [100.0, 50.0]]);
        assert!(orthogonal(&s));
    }

    #[test]
    fn a_diagonal_or_missing_segment_does_not_move() {
        let mut s = Sheet {
            grid: 10.0,
            wires: vec![wire(&[(0.0, 0.0), (30.0, 40.0)])],
            ..Sheet::default()
        };
        assert_eq!(drag_segment(&mut s, 0, 0, 5.0, 5.0), None);
        assert_eq!(drag_segment(&mut s, 0, 3, 5.0, 5.0), None);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [30.0, 40.0]]);
    }

    /// A sheet with the symbol of 60 x 40 at (100, 100) and one output entry on its right edge at offset 10 (hot point
    /// (160, 110)), and a wire from that point out to the right and down.
    fn symbol_with_wire() -> Sheet {
        let s = SheetSymbol {
            locked: false,
            pos: [100.0, 100.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: "C.SchDoc".into(),
            entries: vec![SheetEntry {
                name: "OUT".into(),
                side: EntrySide::Right,
                offset: 10.0,
                io: PortIo::Output,
                len: None,
            }],
            colours: Default::default(),
            link: Default::default(),
        };
        Sheet {
            grid: 10.0,
            sheet_symbols: vec![s],
            wires: vec![wire(&[(160.0, 110.0), (180.0, 110.0), (180.0, 150.0)])],
            ..Sheet::default()
        }
    }

    #[test]
    fn a_wire_on_an_entry_follows_the_entry_when_the_box_is_resized() {
        // North handle up by 10: the entry moves with the top edge to (160, 100), and the wire gets one elbow.
        let start = symbol_with_wire();
        let out = resize_symbol_result(&start, 0, note_resize::Handle::N, Pos2::new(130.0, 90.0), 10.0);
        assert_eq!(out.sheet_symbols[0].pos, [100.0, 90.0]);
        let pts = &out.wires[0].points;
        assert_eq!(pts[0], [160.0, 100.0], "the wire end is on the moved hot point");
        assert_eq!(pts.last(), Some(&[180.0, 150.0]), "the far end stays");
        for k in 1..pts.len() {
            let (a, b) = (pts[k - 1], pts[k]);
            assert!(a[0] == b[0] || a[1] == b[1], "every leg is axis-aligned: {a:?} -> {b:?}");
        }
    }

    #[test]
    fn a_wire_on_an_entry_stays_put_when_the_entry_does_not_move() {
        // The east handle changes only the right edge: the output still sits at offset 10 on that edge, now at x = 200.
        let start = symbol_with_wire();
        let out = resize_symbol_result(&start, 0, note_resize::Handle::E, Pos2::new(200.0, 120.0), 10.0);
        assert_eq!(out.wires[0].points[0], [200.0, 110.0]);
        assert_eq!(out.wires[0].points[1], [180.0, 110.0], "the next point is the old corner");
    }

    #[test]
    fn a_wire_on_an_entry_follows_the_entry_when_it_is_moved_to_another_side() {
        // The output sits on the right edge at offset 10 (160, 110). Dragged to the top edge near x 130: it lands at
        // offset 30 (130, 100), and the wire end follows, with one elbow to the old corner (180, 110).
        let start = symbol_with_wire();
        let out = move_entry_result(&start, 0, 0, Pos2::new(130.0, 95.0), 10.0);
        let e = &out.sheet_symbols[0].entries[0];
        assert_eq!((e.side, e.offset), (EntrySide::Top, 30.0));
        let pts = &out.wires[0].points;
        assert_eq!(pts[0], [130.0, 100.0], "the wire end is on the new hot point");
        assert_eq!(pts.last(), Some(&[180.0, 150.0]), "the far end stays");
        for k in 1..pts.len() {
            let (a, b) = (pts[k - 1], pts[k]);
            assert!(a[0] == b[0] || a[1] == b[1], "every leg is axis-aligned: {a:?} -> {b:?}");
        }
    }

    #[test]
    fn moving_an_entry_onto_a_taken_step_moves_it_to_the_nearest_free_one() {
        let mut start = symbol_with_wire();
        start.sheet_symbols[0].entries.push(SheetEntry {
            name: "X".into(),
            side: EntrySide::Right,
            offset: 20.0,
            io: PortIo::Input,
            len: None,
        });
        // Dropped on the right edge at 19: the step 20 is taken by X, so OUT takes 10 (the nearest free step is 10).
        let out = move_entry_result(&start, 0, 0, Pos2::new(165.0, 119.0), 10.0);
        assert_eq!(out.sheet_symbols[0].entries[0].offset, 10.0);
        assert_eq!(out.sheet_symbols[0].entries[0].side, EntrySide::Right);
        assert_eq!(out.wires[0].points[0], [160.0, 110.0], "unchanged: the entry stays where it was");
    }
}

#[cfg(test)]
mod merge_tests {
    use super::*;

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    fn sheet_with(wires: Vec<Wire>) -> Sheet {
        Sheet {
            grid: 10.0,
            wires,
            ..Sheet::default()
        }
    }

    #[test]
    fn two_horizontal_pieces_of_one_wire_become_one_segment() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
    }

    #[test]
    fn two_horizontal_pieces_of_two_wires_become_one_wire() {
        let mut a = wire(&[(0.0, 0.0), (20.0, 0.0)]);
        a.net_no = 7;
        let mut b = wire(&[(20.0, 0.0), (40.0, 0.0)]);
        b.net_no = 9;
        let mut s = sheet_with(vec![a, b]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
        assert_eq!(s.wires[0].net_no, 7, "the first wire's properties are kept");
    }

    #[test]
    fn merged_wire_keeps_the_properties_of_the_lower_index_wire() {
        // Same geometry, the piece that starts at the joint comes first in the list.
        let mut b = wire(&[(20.0, 0.0), (40.0, 0.0)]);
        b.net_no = 9;
        let mut a = wire(&[(0.0, 0.0), (20.0, 0.0)]);
        a.net_no = 7;
        let mut s = sheet_with(vec![b, a]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].net_no, 9);
        let pts = &s.wires[0].points;
        assert!(pts.first() == Some(&[0.0, 0.0]) || pts.last() == Some(&[0.0, 0.0]));
        assert!(pts.contains(&[40.0, 0.0]) && pts.len() == 2);
    }

    #[test]
    fn vertical_pieces_merge_too() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (0.0, 20.0)]), wire(&[(0.0, 20.0), (0.0, 40.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 1);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [0.0, 40.0]]);
    }

    #[test]
    fn a_corner_is_not_merged() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0)]), wire(&[(20.0, 0.0), (20.0, 20.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn a_third_wire_end_at_the_joint_blocks_the_merge() {
        let mut s = sheet_with(vec![
            wire(&[(0.0, 0.0), (20.0, 0.0)]),
            wire(&[(20.0, 0.0), (40.0, 0.0)]),
            wire(&[(20.0, -20.0), (20.0, 0.0)]),
        ]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 3);
    }

    #[test]
    fn a_t_wire_through_the_middle_point_blocks_the_merge() {
        let mut s = sheet_with(vec![
            wire(&[(0.0, 0.0), (20.0, 0.0)]),
            wire(&[(20.0, 0.0), (40.0, 0.0)]),
            wire(&[(20.0, -20.0), (20.0, 20.0)]),
        ]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 3);
    }

    #[test]
    fn a_junction_blocks_the_merge() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0)]), wire(&[(20.0, 0.0), (40.0, 0.0)])]);
        s.junctions.push(Junction::at([20.0, 0.0]));
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn a_net_label_at_the_joint_blocks_the_merge() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0)]), wire(&[(20.0, 0.0), (40.0, 0.0)])]);
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [20.0, 0.0],
            text: "A".into(),
            style: None,
        });
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn a_pin_at_the_joint_blocks_the_merge() {
        let mut s = Sheet {
            grid: 10.0,
            ..Sheet::default()
        };
        s.symbols.insert("Resistor".into(), crate::model::builtin_symbol("Resistor").unwrap());
        s.parts.push(Part {
            symbol: "Resistor".into(),
            pos: [200.0, 250.0],
            ..Part::default()
        });
        let pin = pins_world(&s, &s.parts[0])[0];
        let (x, y) = (pin.x, pin.y);
        s.wires.push(wire(&[(x - 20.0, y), (x, y)]));
        s.wires.push(wire(&[(x, y), (x + 20.0, y)]));
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn opposite_overlapping_wires_are_not_merged() {
        // Two wires that overlap on the same line but do not meet end to end: left alone.
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (40.0, 0.0)]), wire(&[(20.0, 0.0), (60.0, 0.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
        // Two wires that meet at an end but go back over each other: not a straight joint either.
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (40.0, 0.0)]), wire(&[(40.0, 0.0), (20.0, 0.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 2);
    }

    #[test]
    fn a_back_track_at_the_end_of_one_wire_shrinks_to_its_outer_extent() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (40.0, 0.0), (20.0, 0.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
        // The same at the start.
        let mut s = sheet_with(vec![wire(&[(20.0, 0.0), (0.0, 0.0), (40.0, 0.0)])]);
        merge_collinear(&mut s);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
    }

    #[test]
    fn a_back_track_is_kept_when_a_junction_sits_on_its_end() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (40.0, 0.0), (20.0, 0.0)])]);
        s.junctions.push(Junction::at([20.0, 0.0]));
        merge_collinear(&mut s);
        assert_eq!(s.wires[0].points.len(), 3);
    }

    #[test]
    fn a_vertex_cursor_follows_the_path_end_and_a_corner_is_all_scroll() {
        use eframe::egui::CursorIcon;
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)])]);
        assert_eq!(vertex_cursor(&s, 0, 0), Some(CursorIcon::ResizeHorizontal), "the end of a horizontal segment");
        assert_eq!(vertex_cursor(&s, 0, 2), Some(CursorIcon::ResizeVertical), "the end of a vertical segment");
        assert_eq!(vertex_cursor(&s, 0, 1), Some(CursorIcon::AllScroll), "a corner");
        assert_eq!(vertex_cursor(&s, 0, 9), None, "no such vertex");
    }

    #[test]
    fn vertex_hit_finds_the_vertex_and_respects_the_selected_segment() {
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)])]);
        let p = |x: f32, y: f32| eframe::egui::pos2(x, y);
        assert_eq!(vertex_hit(&s, 0, None, p(20.0, 1.0), 2.0), Some(1));
        assert_eq!(vertex_hit(&s, 0, None, p(0.0, 0.0), 2.0), Some(0));
        assert_eq!(vertex_hit(&s, 0, None, p(10.0, 0.0), 2.0), None, "the wire body is not a handle");
        // With only segment 0 selected, its two ends are the handles; the far end is not.
        assert_eq!(vertex_hit(&s, 0, Some(0), p(20.0, 20.0), 2.0), None);
        assert_eq!(vertex_hit(&s, 0, Some(0), p(20.0, 0.0), 2.0), Some(1));
    }

    #[test]
    fn dragging_a_corner_keeps_the_path_orthogonal_without_a_back_track() {
        // The corner (20,0) moves right: the horizontal leg grows and the vertical leg is re-routed.
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)])]);
        let r = vertex_drag_result(&s, 0, 1, [30.0, 0.0]);
        assert_eq!(r.wires[0].points, vec![[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [20.0, 20.0]]);
        assert_eq!(reversals(&r.wires[0].points), 0);
        assert_eq!(s.wires[0].points.len(), 3, "the start sheet is untouched");
    }

    #[test]
    fn dragging_an_end_lengthens_the_segment_and_leaves_other_wires() {
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0)]), wire(&[(100.0, 100.0), (120.0, 100.0)])]);
        let r = vertex_drag_result(&s, 0, 1, [40.0, 0.0]);
        assert_eq!(r.wires[0].points, vec![[0.0, 0.0], [40.0, 0.0]]);
        assert_eq!(r.wires[1].points, s.wires[1].points);
    }

    #[test]
    fn a_vertex_moved_onto_its_line_is_merged_after_the_drag() {
        // (0,0)-(20,0)-(20,20): dragging the corner down to (20,0)... moved to (40,0) and then the end is pulled back
        // onto the line: finish_drag merges the straight pieces.
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)])]);
        let mut r = vertex_drag_result(&s, 0, 1, [30.0, 0.0]);
        merge_collinear(&mut r);
        assert_eq!(
            r.wires[0].points,
            vec![[0.0, 0.0], [30.0, 0.0], [40.0, 0.0]]
                .into_iter()
                .take(0)
                .chain([[0.0, 0.0], [40.0, 0.0]])
                .collect::<Vec<[f32; 2]>>()
        );
    }

    #[test]
    fn the_selection_names_the_merged_wire_and_later_wires_shift_down() {
        // Wire 2 merges into wire 1 (the lower index); wire 3 moves down to 2.
        let mut s = sheet_with(vec![
            wire(&[(100.0, 0.0), (120.0, 0.0)]),
            wire(&[(0.0, 0.0), (20.0, 0.0)]),
            wire(&[(20.0, 0.0), (40.0, 0.0)]),
            wire(&[(200.0, 0.0), (210.0, 0.0)]),
        ]);
        let map = merge_collinear(&mut s);
        assert_eq!(s.wires.len(), 3);
        assert_eq!(map, vec![Some(0), Some(1), Some(1), Some(2)]);
        // The selected piece that was merged away now names the wire it merged into.
        let mut sel = Sel::Wire(2);
        let mut multi = vec![Sel::Wire(2), Sel::Wire(3)];
        assert!(remap_selection(&mut sel, &mut multi, &map));
        assert_eq!(sel, Sel::Wire(1));
        assert_eq!(s.wires[1].points, vec![[0.0, 0.0], [40.0, 0.0]], "the selection names the merged wire");
        assert_eq!(multi, vec![Sel::Wire(1), Sel::Wire(2)], "duplicates collapse and later wires shift down");
        // A selection that was not touched keeps its meaning when nothing changed.
        let mut sel = Sel::Wire(0);
        let mut multi = vec![];
        assert!(!remap_selection(&mut sel, &mut multi, &[Some(0), Some(1)]));
        assert_eq!(sel, Sel::Wire(0));
    }

    #[test]
    fn a_selected_zero_length_wire_is_dropped_from_the_selection() {
        let mut s = sheet_with(vec![wire(&[(0.0, 0.0), (0.0, 0.0)]), wire(&[(50.0, 0.0), (60.0, 0.0)])]);
        let map = merge_collinear(&mut s);
        assert_eq!(map, vec![None, Some(0)]);
        let mut sel = Sel::Wire(0);
        let mut multi = vec![];
        assert!(remap_selection(&mut sel, &mut multi, &map));
        assert_eq!(sel, Sel::None);
    }

    fn pts_of(s: &Sheet) -> Vec<Vec<[f32; 2]>> {
        s.wires.iter().map(|w| w.points.clone()).collect()
    }

    /// Four horizontal wires, one above the other, 20 units long, separate nets (y = 0, 10, 20, 30).
    fn four_rows() -> Sheet {
        let mut s = sheet_with((0..4).map(|i| wire(&[(0.0, 10.0 * i as f32), (20.0, 10.0 * i as f32)])).collect());
        for (i, w) in s.wires.iter_mut().enumerate() {
            w.net_no = i as u32 + 1;
        }
        s
    }

    #[test]
    fn stretching_the_right_end_of_one_row_moves_every_selected_right_end() {
        let s = four_rows();
        let sel = [0, 1, 2, 3];
        // The right end of wire 1 moves three grid steps (30 units) to the right.
        let partners = stretch_partners(&s, 1, 1, &sel);
        assert_eq!(partners, vec![(0, 1), (2, 1), (3, 1)]);
        let mut r = stretch_result(&s, 1, 1, &partners, [50.0, 10.0]);
        assert_eq!(
            pts_of(&r),
            vec![
                vec![[0.0, 0.0], [50.0, 0.0]],
                vec![[0.0, 10.0], [50.0, 10.0]],
                vec![[0.0, 20.0], [50.0, 20.0]],
                vec![[0.0, 30.0], [50.0, 30.0]]
            ]
        );
        assert_eq!(merge_collinear(&mut r).len(), 4, "parallel rows never merge");
        assert_eq!(r.wires.len(), 4);
    }

    #[test]
    fn stretching_the_left_end_moves_every_selected_left_end() {
        let s = four_rows();
        let partners = stretch_partners(&s, 2, 0, &[0, 1, 2, 3]);
        assert_eq!(partners, vec![(0, 0), (1, 0), (3, 0)]);
        let mut r = stretch_result(&s, 2, 0, &partners, [-30.0, 20.0]);
        assert_eq!(
            pts_of(&r),
            vec![
                vec![[-30.0, 0.0], [20.0, 0.0]],
                vec![[-30.0, 10.0], [20.0, 10.0]],
                vec![[-30.0, 20.0], [20.0, 20.0]],
                vec![[-30.0, 30.0], [20.0, 30.0]]
            ]
        );
        assert_eq!(merge_collinear(&mut r).len(), 4);
    }

    #[test]
    fn stretching_vertical_wires_moves_the_bottom_ends_together() {
        let s = sheet_with((0..3).map(|i| wire(&[(10.0 * i as f32, 0.0), (10.0 * i as f32, 20.0)])).collect());
        let partners = stretch_partners(&s, 1, 1, &[0, 1, 2]);
        assert_eq!(partners, vec![(0, 1), (2, 1)]);
        let r = stretch_result(&s, 1, 1, &partners, [10.0, 50.0]);
        assert_eq!(
            pts_of(&r),
            vec![vec![[0.0, 0.0], [0.0, 50.0]], vec![[10.0, 0.0], [10.0, 50.0]], vec![[20.0, 0.0], [20.0, 50.0]]]
        );
        // The top end (the other side) is the one that moves when that end is dragged.
        let up = stretch_partners(&s, 0, 0, &[0, 1, 2]);
        assert_eq!(up, vec![(1, 0), (2, 0)]);
    }

    #[test]
    fn a_wire_with_a_corner_takes_part_by_index_and_the_others_by_their_end() {
        // A: corner at (20,0); C: corner at (20,30) with the same point count; B: a straight wire (other count).
        let a = wire(&[(0.0, 0.0), (20.0, 0.0), (20.0, 20.0)]);
        let b = wire(&[(0.0, 10.0), (20.0, 10.0)]);
        let c = wire(&[(0.0, 30.0), (20.0, 30.0), (20.0, 40.0)]);
        let s = sheet_with(vec![a, b, c]);
        let partners = stretch_partners(&s, 0, 1, &[0, 1, 2]);
        assert_eq!(partners, vec![(2, 1)], "only the wire with the same number of points takes the corner");
        let r = stretch_result(&s, 0, 1, &partners, [30.0, 0.0]);
        assert_eq!(r.wires[0].points, vec![[0.0, 0.0], [30.0, 0.0], [30.0, 20.0], [20.0, 20.0]]);
        assert_eq!(r.wires[2].points[1], [30.0, 30.0], "the corner of the other wire moves by the same delta");
        assert_eq!(reversals(&r.wires[2].points), 0);
        assert_eq!(r.wires[1].points, s.wires[1].points, "the straight wire is left alone");
    }

    #[test]
    fn a_single_wire_drag_has_no_partners_and_matches_the_plain_move() {
        let s = sheet_with(vec![wire(&[(0.0, 0.0), (20.0, 0.0)]), wire(&[(0.0, 10.0), (20.0, 10.0)])]);
        assert!(stretch_partners(&s, 0, 1, &[0]).is_empty());
        assert_eq!(
            stretch_result(&s, 0, 1, &[], [40.0, 0.0]).wires[0].points,
            vertex_drag_result(&s, 0, 1, [40.0, 0.0]).wires[0].points
        );
    }

    #[test]
    fn handles_of_a_multi_selection_win_over_the_body() {
        let s = four_rows();
        let p = |x: f32, y: f32| eframe::egui::pos2(x, y);
        assert_eq!(multi_vertex_hit(&s, &[0, 1, 2, 3], p(20.0, 10.0), 2.0), Some((1, 1)));
        assert_eq!(
            multi_vertex_hit(&s, &[0, 1, 2, 3], p(10.0, 10.0), 2.0),
            None,
            "the body of a wire is not a handle"
        );
        assert_eq!(
            multi_vertex_hit(&s, &[0, 2], p(20.0, 10.0), 2.0),
            None,
            "a wire that is not selected shows no handle"
        );
        assert_eq!(multi_vertex_handles(&s, &[0, 1]).len(), 4);
    }

    #[test]
    fn one_handle_drag_is_one_undo_step_and_only_wires_move() {
        let s = four_rows();
        let partners = stretch_partners(&s, 1, 1, &[0, 1, 2, 3]);
        let mut vd = super::super::VertexDrag {
            wi: 1,
            k: 1,
            partners,
            start: s.clone(),
            pushed: false,
            drawing: false,
        };
        let mut sheet = s.clone();
        let (mut undo, mut redo) = (vec![], vec![]);
        assert!(vertex_drag_step(&mut sheet, &mut vd, &mut undo, &mut redo, [30.0, 10.0]));
        assert!(vertex_drag_step(&mut sheet, &mut vd, &mut undo, &mut redo, [50.0, 10.0]));
        assert!(
            !vertex_drag_step(&mut sheet, &mut vd, &mut undo, &mut redo, [50.0, 10.0]),
            "the same step changes nothing"
        );
        assert!(vertex_drag_step(&mut sheet, &mut vd, &mut undo, &mut redo, [60.0, 10.0]));
        assert_eq!(undo.len(), 1, "the whole drag is one undo step, the start");
        assert_eq!(undo[0].wires.iter().map(|w| w.points.clone()).collect::<Vec<_>>(), pts_of(&s));
        assert_eq!(sheet.wires[3].points[1], [60.0, 30.0]);
        assert_eq!(sheet.wires[0].points[1], [60.0, 0.0]);
    }

    #[test]
    fn a_body_drag_of_the_selection_still_moves_all_of_it() {
        let s = four_rows();
        let set = [Sel::Wire(0), Sel::Wire(1)];
        let r = drag_result(&s, &set, Vec2::new(30.0, 0.0), false);
        assert_eq!(r.wires[0].points, vec![[30.0, 0.0], [50.0, 0.0]]);
        assert_eq!(r.wires[1].points, vec![[30.0, 10.0], [50.0, 10.0]]);
        assert_eq!(r.wires[2].points, s.wires[2].points);
    }

    #[test]
    fn a_stretch_leaves_a_selected_label_where_it_is() {
        let mut s = four_rows();
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [20.0, 10.0],
            text: "N1".into(),
            style: None,
        });
        // The label sits on the right end of wire 1: the stretch moves that wire's end, the label stays on its point.
        let partners = stretch_partners(&s, 1, 1, &[0, 1, 2, 3]);
        let r = stretch_result(&s, 1, 1, &partners, [50.0, 10.0]);
        assert_eq!(r.labels[0].pos, [20.0, 10.0]);
    }
}
