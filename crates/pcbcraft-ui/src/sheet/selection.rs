//! Multi-selection in the schematic editor. `SheetState.sel` stays the primary object; `SheetState.multi`
//! holds the whole set when it has two or more objects. This file has the set handling, rectangle
//! selection, group move / rotate / delete / copy / paste, the highlight of a group and its
//! Properties panel. The pure helpers (`objects_in_rect`, `selection_bbox`) are also used by MCP.

use super::draw::dashed_rect;
use super::edit::{next_designator, next_part_designator, push_undo};
use super::geom::{self, label_rect, p2, pins_world, rot_v, seg_dist, world_bbox};
use super::text_style;
use super::{highlight, obj_graphic, obj_ops, obj_sheet, sheet_links, wire_edit, Sel, SheetState, View};
use super::{obj_point, part_text};
use crate::model::*;
use crate::ui_kit;
use eframe::egui::{vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

/// Distance a pasted or duplicated group is offset when no place is given, in sheet units.
const DUP_OFFSET: f32 = 30.0;

/// Rectangle selection in progress (a left drag that starts on empty space).
#[derive(Clone, Debug)]
pub struct Rubber {
    pub a: Pos2,
    pub b: Pos2,
    /// The selection the rectangle adds to (Shift was held), empty when it replaces it.
    pub base: Vec<Sel>,
}

/// A rectangle dragged right-to-left selects what it touches; left-to-right, only what is inside.
pub fn is_touching(a: Pos2, b: Pos2) -> bool {
    b.x < a.x
}

/// The selected objects: the whole set when there are two or more, else the primary object alone.
pub fn current(st: &SheetState) -> Vec<Sel> {
    if st.multi.len() >= 2 {
        st.multi.clone()
    } else if st.sel != Sel::None {
        vec![st.sel]
    } else {
        vec![]
    }
}

/// Makes `v` the selection, with `primary` as the primary object when it is in `v`. One object is
/// just the primary; `multi` is kept only for two or more.
pub fn store(st: &mut SheetState, v: Vec<Sel>, primary: Sel) {
    let mut out: Vec<Sel> = vec![];
    for s in v {
        if s != Sel::None && !out.contains(&s) {
            out.push(s);
        }
    }
    if out.len() >= 2 {
        st.sel = if out.contains(&primary) { primary } else { out[out.len() - 1] };
        st.multi = out;
    } else {
        st.multi.clear();
        st.sel = out.first().copied().unwrap_or(Sel::None);
    }
}

/// Drops the parts of the set that no longer exist, and the set itself when the primary object is
/// not in it any more (the selection was changed elsewhere). Called before each frame.
pub fn sync(sheet: &Sheet, st: &mut SheetState) {
    st.multi.retain(|s| obj_ops::bbox(sheet, *s).is_some());
    if st.multi.len() < 2 || !st.multi.contains(&st.sel) {
        st.multi.clear();
    }
    // A segment selection is only valid for a single selected wire or drawn line that still has that segment.
    let valid = match st.wire_seg {
        Some(k) => st.multi.is_empty() && path_of(sheet, st.sel).is_some_and(|(pts, closed)| k < segment_count(pts, closed)),
        None => false,
    };
    if !valid {
        st.wire_seg = None;
    }
}

/// Shift+click: adds the object to the selection, or removes it when it is already there.
pub fn toggle(st: &mut SheetState, s: Sel) {
    if s == Sel::None {
        return;
    }
    let mut v = current(st);
    match v.iter().position(|x| *x == s) {
        Some(i) => {
            v.remove(i);
            let primary = v.last().copied().unwrap_or(Sel::None);
            store(st, v, primary);
        }
        None => {
            v.push(s);
            store(st, v, s);
        }
    }
}

/// Every object of the sheet, parts first. Sheet entries are left out: they belong to their symbol.
/// The name of a kind of object, for the status line of a pick.
pub fn kind_name(s: Sel) -> &'static str {
    match s {
        Sel::None => "Nothing",
        Sel::Part(_) => "Part",
        Sel::Wire(_) => "Wire",
        Sel::Label(_) => "Net Label",
        Sel::Junction(_) => "Junction",
        Sel::NoErc(_) => "No ERC",
        Sel::ParamSet(_) => "Parameter Set",
        Sel::DiffPairMark(_) => "Differential Pair Mark",
        Sel::Port(_) => "Port",
        Sel::OffSheet(_) => "Off Sheet Connector",
        Sel::Bus(_) => "Bus",
        Sel::BusEntry(_) => "Bus Entry",
        Sel::SheetSymbol(_) => "Sheet Symbol",
        Sel::SheetEntry(..) => "Sheet Entry",
        Sel::Text(_) => "Text",
        Sel::Note(_) => "Note",
        Sel::Drawing(_) => "Drawing",
        Sel::PartText(_, super::part_text::PartTextKind::Designator) => "Designator",
        Sel::PartText(_, super::part_text::PartTextKind::Comment) => "Comment",
    }
}

pub fn all_objects(sheet: &Sheet) -> Vec<Sel> {
    let mut v: Vec<Sel> = (0..sheet.parts.len()).map(Sel::Part).collect();
    v.extend((0..sheet.wires.len()).map(Sel::Wire));
    v.extend((0..sheet.labels.len()).map(Sel::Label));
    v.extend((0..sheet.junctions.len()).map(Sel::Junction));
    v.extend((0..sheet.no_ercs.len()).map(Sel::NoErc));
    v.extend((0..sheet.param_sets.len()).map(Sel::ParamSet));
    v.extend((0..sheet.diff_marks.len()).map(Sel::DiffPairMark));
    v.extend((0..sheet.ports.len()).map(Sel::Port));
    v.extend((0..sheet.off_sheets.len()).map(Sel::OffSheet));
    v.extend((0..sheet.texts.len()).map(Sel::Text));
    v.extend((0..sheet.buses.len()).map(Sel::Bus));
    v.extend((0..sheet.bus_entries.len()).map(Sel::BusEntry));
    v.extend((0..sheet.sheet_symbols.len()).map(Sel::SheetSymbol));
    v.extend((0..sheet.notes.len()).map(Sel::Note));
    v.extend((0..sheet.drawings.len()).map(Sel::Drawing));
    v
}

/// Whether the object's kind is switched on in the Properties filter (the same test `hit` makes): the kind
/// comes from `obj_kind::SheetKind::of`, the mapping the visibility uses too.
fn filter_ok(sheet: &Sheet, s: Sel, f: &[bool; 12]) -> bool {
    super::obj_kind::allowed(sheet, s, f)
}

/// Whether segment `a`-`b` touches rectangle `r` (an end inside, or a crossing of an edge).
fn seg_touches(a: Pos2, b: Pos2, r: Rect) -> bool {
    if r.contains(a) || r.contains(b) {
        return true;
    }
    let c = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let cross = |p: Pos2, q: Pos2, s: Pos2| (q - p).x * (s - p).y - (q - p).y * (s - p).x;
    (0..4).any(|k| {
        let (p3, p4) = (c[k], c[(k + 1) % 4]);
        let (d1, d2) = (cross(p3, p4, a), cross(p3, p4, b));
        let (d3, d4) = (cross(a, b, p3), cross(a, b, p4));
        d1 * d2 <= 0.0 && d3 * d4 <= 0.0
    })
}

fn in_rect(sheet: &Sheet, s: Sel, r: Rect, touching: bool) -> bool {
    if let Sel::Wire(i) = s {
        let Some(w) = sheet.wires.get(i) else {
            return false;
        };
        let pts: Vec<Pos2> = w.points.iter().map(|q| p2(*q)).collect();
        return if touching {
            pts.iter().any(|q| r.contains(*q)) || pts.windows(2).any(|e| seg_touches(e[0], e[1], r))
        } else {
            !pts.is_empty() && pts.iter().all(|q| r.contains(*q))
        };
    }
    let Some(b) = obj_ops::bbox(sheet, s) else {
        return false;
    };
    if touching {
        r.intersects(b)
    } else {
        r.min.x <= b.min.x && r.min.y <= b.min.y && b.max.x <= r.max.x && b.max.y <= r.max.y
    }
}

/// Every object the band and Ctrl+A take: `all_objects`, with the designator and the comment of each part
/// that shows one (they are objects of their own, under the Texts chip), and the entries of the sheet symbols.
pub fn selectable_objects(sheet: &Sheet) -> Vec<Sel> {
    let mut v = all_objects(sheet);
    for (si, sy) in sheet.sheet_symbols.iter().enumerate() {
        v.extend((0..sy.entries.len()).map(|ei| Sel::SheetEntry(si, ei)));
    }
    for i in 0..sheet.parts.len() {
        for kind in [part_text::PartTextKind::Designator, part_text::PartTextKind::Comment] {
            if part_text::text_rect(sheet, i, kind).is_some() {
                v.push(Sel::PartText(i, kind));
            }
        }
    }
    v
}

/// Objects in the rectangle from `min` to `max` (any order). Inside mode takes the objects wholly
/// inside; touching mode takes every object the rectangle crosses or touches.
pub fn objects_in_rect(sheet: &Sheet, min: Pos2, max: Pos2, touching: bool) -> Vec<Sel> {
    let r = Rect::from_two_pos(min, max);
    selectable_objects(sheet).into_iter().filter(|s| in_rect(sheet, *s, r, touching)).collect()
}

/// Bounds of a set of objects. None when none of them has bounds.
pub fn selection_bbox(sheet: &Sheet, sels: &[Sel]) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    for s in sels {
        if let Some(b) = obj_ops::bbox(sheet, *s) {
            out = Some(out.map_or(b, |o| o.union(b)));
        }
    }
    out
}

/// The objects of `list` whose kind the filter shows (Find Similar results, Tab growth).
pub fn keep_shown(sheet: &Sheet, f: &[bool; 12], list: Vec<Sel>) -> Vec<Sel> {
    list.into_iter().filter(|s| filter_ok(sheet, *s, f)).collect()
}

/// Ctrl+A: every object of the kinds that the filter shows.
pub fn select_all(sheet: &Sheet, st: &mut SheetState) {
    let v: Vec<Sel> = selectable_objects(sheet)
        .into_iter()
        .filter(|s| filter_ok(sheet, *s, &super::obj_kind::pick_mask(&st.filter, &st.vis)))
        .collect();
    let primary = v.last().copied().unwrap_or(Sel::None);
    store(st, v, primary);
}

/// Ends a rectangle drag: selects what the rectangle takes (added to the base when Shift was held).
pub(super) fn finish_rubber(sheet: &Sheet, st: &mut SheetState, rb: Rubber) {
    let found = keep_shown(
        sheet,
        &super::obj_kind::pick_mask(&st.filter, &st.vis),
        objects_in_rect(sheet, rb.a, rb.b, is_touching(rb.a, rb.b)),
    );
    let primary = found.last().copied().or(rb.base.last().copied()).unwrap_or(Sel::None);
    let mut v = rb.base;
    v.extend(found);
    store(st, v, primary);
}

// ---------------------------------------------------------------- moving, rotating

/// Applies the point map `f` to one object. `turns` is the quarter-turn count of the map (0 for a
/// move): parts, ports, texts and sheet symbols also turn with it.
fn map_obj(sheet: &mut Sheet, s: Sel, f: &dyn Fn(Pos2) -> Pos2, turns: u8, mirror: Option<MirrorAxis>) {
    match s {
        Sel::Part(i) => {
            if let Some(p) = sheet.parts.get_mut(i) {
                put(f, &mut p.pos);
                // A mirror flips the symbol on its own frame (before the turn): the flag of that axis flips and
                // the turn takes the opposite sense, so the part reads as the mirror of the picture.
                match mirror {
                    Some(MirrorAxis::X) => p.mirror_x = !p.mirror_x,
                    Some(MirrorAxis::Y) => p.mirror_y = !p.mirror_y,
                    None => {}
                }
                p.rot = turned_rot(p.rot, turns, mirror, false, true);
            }
        }
        Sel::Wire(i) => {
            if let Some(w) = sheet.wires.get_mut(i) {
                w.points.iter_mut().for_each(|q| put(f, q));
            }
        }
        Sel::Label(i) => {
            if let Some(x) = sheet.labels.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, false, false);
            }
        }
        Sel::Junction(i) => {
            if let Some(x) = sheet.junctions.get_mut(i) {
                put(f, &mut x.pos);
            }
        }
        Sel::NoErc(i) => {
            if let Some(x) = sheet.no_ercs.get_mut(i) {
                put(f, &mut x.pos);
            }
        }
        Sel::ParamSet(i) => {
            if let Some(x) = sheet.param_sets.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, true, false);
            }
        }
        Sel::DiffPairMark(i) => {
            if let Some(x) = sheet.diff_marks.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, true, false);
            }
        }
        Sel::Port(i) => {
            if let Some(x) = sheet.ports.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, true, false);
            }
        }
        Sel::OffSheet(i) => {
            if let Some(x) = sheet.off_sheets.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, true, false);
            }
        }
        Sel::Text(i) => {
            if let Some(x) = sheet.texts.get_mut(i) {
                put(f, &mut x.pos);
                x.rot = turned_rot(x.rot, turns, mirror, false, false);
            }
        }
        Sel::Bus(i) => {
            if let Some(x) = sheet.buses.get_mut(i) {
                x.points.iter_mut().for_each(|q| put(f, q));
            }
        }
        Sel::BusEntry(i) => {
            if let Some(x) = sheet.bus_entries.get_mut(i) {
                put(f, &mut x.a);
                put(f, &mut x.b);
            }
        }
        Sel::SheetSymbol(i) => map_sheet_symbol(sheet, i, f, turns, mirror),
        Sel::Note(i) => {
            if let Some(x) = sheet.notes.get_mut(i) {
                let (a, b) = (f(p2(x.min)), f(p2(x.max)));
                x.min = [a.x.min(b.x), a.y.min(b.y)];
                x.max = [a.x.max(b.x), a.y.max(b.y)];
            }
        }
        Sel::Drawing(i) => {
            if let Some(d) = sheet.drawings.get_mut(i) {
                map_drawing(d, f, turns, mirror);
            }
        }
        // Moved after the parts (see `apply`).
        Sel::PartText(..) | Sel::SheetEntry(..) | Sel::None => {}
    }
}

fn put(f: &dyn Fn(Pos2) -> Pos2, q: &mut [f32; 2]) {
    let r = f(p2(*q));
    *q = [r.x, r.y];
}

/// The quarter-turn count of an object after a turn (`turns`) or a mirror (`mirror`). A `directional` object points
/// along its own +x, so a mirror reflects its direction (x: 2 - r, y: -r); a `flagged` part keeps its flags for the
/// caller and takes the opposite sense; any other object keeps its turn under a mirror (a text stays readable).
pub(super) fn turned_rot(rot: u8, turns: u8, mirror: Option<MirrorAxis>, directional: bool, flagged: bool) -> u8 {
    let r = rot % 4;
    match mirror {
        None => (r + turns) % 4,
        Some(_) if flagged => (4 - r) % 4,
        Some(_) if !directional => r,
        Some(MirrorAxis::X) => (6 - r) % 4,
        Some(MirrorAxis::Y) => (4 - r) % 4,
    }
}

/// The angle (degrees) of a point of an arc after a mirror about its axis.
fn mirror_deg(a: f32, axis: MirrorAxis) -> f32 {
    match axis {
        MirrorAxis::X => 180.0 - a,
        MirrorAxis::Y => -a,
    }
}

fn map_drawing(d: &mut SchDrawing, f: &dyn Fn(Pos2) -> Pos2, turns: u8, mirror: Option<MirrorAxis>) {
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } => points.iter_mut().for_each(|q| put(f, q)),
        SchDrawing::Rect { min, max, .. } => {
            let (a, b) = (f(p2(*min)), f(p2(*max)));
            *min = [a.x.min(b.x), a.y.min(b.y)];
            *max = [a.x.max(b.x), a.y.max(b.y)];
        }
        SchDrawing::Ellipse { c, r, .. } => {
            put(f, c);
            if turns % 2 == 1 {
                *r = [r[1], r[0]];
            }
        }
        SchDrawing::Arc { c, start_deg, end_deg, .. } => {
            put(f, c);
            if let Some(m) = mirror {
                // A mirror reverses the sweep: the mirrored end becomes the start (the sweep length is kept).
                let (a, b) = (*start_deg, *end_deg);
                *start_deg = mirror_deg(b, m);
                *end_deg = mirror_deg(a, m);
            } else {
                *start_deg += 90.0 * turns as f32;
                *end_deg += 90.0 * turns as f32;
            }
        }
        SchDrawing::Circle { c, .. } => put(f, c),
        SchDrawing::EllArc { c, r, start_deg, end_deg, .. } => {
            put(f, c);
            if turns % 2 == 1 {
                *r = [r[1], r[0]];
            }
            if let Some(m) = mirror {
                let (a, b) = (*start_deg, *end_deg);
                *start_deg = mirror_deg(b, m);
                *end_deg = mirror_deg(a, m);
            } else {
                *start_deg += 90.0 * turns as f32;
                *end_deg += 90.0 * turns as f32;
            }
        }
        SchDrawing::RoundRect { min, max, rx, ry, .. } => {
            let (a, b) = (f(p2(*min)), f(p2(*max)));
            *min = [a.x.min(b.x), a.y.min(b.y)];
            *max = [a.x.max(b.x), a.y.max(b.y)];
            if turns % 2 == 1 {
                std::mem::swap(rx, ry);
            }
        }
        SchDrawing::Bezier { points, .. } => points.iter_mut().for_each(|q| put(f, q)),
        SchDrawing::Image { min, max, rot, .. } => {
            let (a, b) = (f(p2(*min)), f(p2(*max)));
            *min = [a.x.min(b.x), a.y.min(b.y)];
            *max = [a.x.max(b.x), a.y.max(b.y)];
            *rot = turned_rot(*rot, turns, mirror, false, false);
        }
    }
}

/// Moves or turns a sheet symbol through its centre. Its entries follow: after a turn each entry
/// goes to the edge its mapped point lies on.
fn map_sheet_symbol(sheet: &mut Sheet, i: usize, f: &dyn Fn(Pos2) -> Pos2, turns: u8, mirror: Option<MirrorAxis>) {
    let Some(s) = sheet.sheet_symbols.get_mut(i) else {
        return;
    };
    let old = s.clone();
    let c = f(p2(old.pos) + vec2(old.size[0], old.size[1]) / 2.0);
    let size = if turns % 2 == 1 { [old.size[1], old.size[0]] } else { old.size };
    s.size = size;
    s.pos = [c.x - size[0] / 2.0, c.y - size[1] / 2.0];
    if turns != 0 || mirror.is_some() {
        for e in s.entries.iter_mut() {
            let q = f(p2(e.point(&old)));
            let (side, offset) = edge_of(q, s.pos, size);
            e.side = side;
            e.offset = offset;
        }
    }
}

/// The edge of the box at `pos` (size `size`) nearest to `q`, and the distance of `q` along it.
fn edge_of(q: Pos2, pos: [f32; 2], size: [f32; 2]) -> (EntrySide, f32) {
    let (x0, y0) = (pos[0], pos[1]);
    let (x1, y1) = (x0 + size[0], y0 + size[1]);
    let d = [(q.x - x0).abs(), (x1 - q.x).abs(), (q.y - y0).abs(), (y1 - q.y).abs()];
    let k = (0..4).min_by(|&a, &b| d[a].total_cmp(&d[b])).unwrap_or(0);
    match k {
        0 => (EntrySide::Left, q.y - y0),
        1 => (EntrySide::Right, q.y - y0),
        2 => (EntrySide::Top, q.x - x0),
        _ => (EntrySide::Bottom, q.x - x0),
    }
}

/// Moves or turns a group of objects with the point map `f`, as one edit.
///
/// Wires that are not in the group follow: a wire with both ends on moved points (pins of moved
/// parts or anchors of moved objects) moves entirely; a wire with one end on a moved object has that
/// end moved. Pins of moved parts that only touch one end of a wire are the job of
/// `wire_edit::drag_connected` when moving; when turning, the end is moved here.
fn apply(sheet: &mut Sheet, set: &[Sel], f: &dyn Fn(Pos2) -> Pos2, turns: u8, shift: Option<Vec2>, mirror: Option<MirrorAxis>) {
    // A turn or a mirror moves the pins of the parts in the group: the wires on them follow (see `end_moves`).
    let turned = turns != 0 || mirror.is_some();
    let mut pin_pts: Vec<Pos2> = vec![];
    let mut obj_pts: Vec<Pos2> = vec![];
    let mut parts: Vec<usize> = vec![];
    for &s in set {
        match s {
            Sel::Part(i) => {
                if let Some(p) = sheet.parts.get(i) {
                    parts.push(i);
                    pin_pts.extend(pins_world(sheet, p));
                }
            }
            Sel::Wire(_) | Sel::SheetEntry(..) | Sel::None | Sel::PartText(..) => {}
            other => obj_pts.extend(obj_ops::anchor(sheet, other)),
        }
    }
    let near = |p: [f32; 2], pts: &[Pos2]| pts.iter().any(|q| q.distance(p2(p)) < 0.5);
    let on_moved = |p: [f32; 2]| near(p, &pin_pts) || near(p, &obj_pts);
    let end_moves = |p: [f32; 2]| {
        if !turned {
            near(p, &obj_pts)
        } else {
            on_moved(p)
        }
    };

    let mut whole: Vec<usize> = vec![];
    let mut ends: Vec<(usize, bool, Pos2)> = vec![];
    for (wi, w) in sheet.wires.iter().enumerate() {
        if set.contains(&Sel::Wire(wi)) || w.points.len() < 2 {
            continue;
        }
        let (first, last) = (w.points[0], w.points[w.points.len() - 1]);
        if on_moved(first) && on_moved(last) {
            whole.push(wi);
            continue;
        }
        if end_moves(first) {
            ends.push((wi, false, f(p2(first))));
        }
        if end_moves(last) {
            ends.push((wi, true, f(p2(last))));
        }
    }

    // Part texts keep their place on the map: their targets are taken before the parts move, and their
    // offsets are set from the parts' new default spots afterwards.
    let texts: Vec<(usize, part_text::PartTextKind, Pos2)> = set
        .iter()
        .filter_map(|s| match *s {
            Sel::PartText(i, k) => part_text::anchor(sheet, i, k).map(|a| (i, k, f(a))),
            _ => None,
        })
        .collect();
    // A sheet entry moved on its own slides along the edge of its block (see `sheet_links::slide_entry`),
    // and the wire ends on it follow. An entry whose block moves in the same group moves with the block.
    let moved_blocks: Vec<usize> = set.iter().filter_map(|s| if let Sel::SheetSymbol(i) = *s { Some(i) } else { None }).collect();
    let slides: Vec<(usize, usize, Pos2)> = if !turned {
        set.iter()
            .filter_map(|s| match *s {
                Sel::SheetEntry(si, ei) if !moved_blocks.contains(&si) => {
                    let sy = sheet.sheet_symbols.get(si)?;
                    let old = obj_sheet::entry_pos(sy, sy.entries.get(ei)?);
                    Some((si, ei, old))
                }
                _ => None,
            })
            .collect()
    } else {
        vec![]
    };
    for &s in set {
        map_obj(sheet, s, f, turns, mirror);
    }
    let grid = sheet.grid.max(1.0);
    for (si, ei, old) in slides {
        let target = f(old);
        let Some(sy) = sheet.sheet_symbols.get_mut(si) else { continue };
        sheet_links::slide_entry(sy, ei, target, grid);
        let new = obj_sheet::entry_pos(sy, &sy.entries[ei]);
        for (wi, w) in sheet.wires.iter_mut().enumerate() {
            if set.contains(&Sel::Wire(wi)) {
                continue;
            }
            for q in w.points.iter_mut() {
                if p2(*q).distance(old) < 0.5 {
                    *q = [new.x, new.y];
                }
            }
        }
    }
    for (i, k, target) in texts {
        part_text::move_anchor_to(sheet, i, k, target);
        part_text::turn_text(sheet, i, k, turns);
    }
    for wi in whole {
        if let Some(w) = sheet.wires.get_mut(wi) {
            w.points.iter_mut().for_each(|q| put(f, q));
        }
    }
    for (wi, last, np) in ends {
        if let Some(w) = sheet.wires.get_mut(wi) {
            let k = if last { w.points.len() - 1 } else { 0 };
            w.points[k] = [np.x, np.y];
        }
    }
    // A directive whose stem lands on a wire attaches to that wire's net.
    for &s in set {
        super::obj_directive::settle_on_wire(sheet, s);
    }
    if let Some(by) = shift {
        for i in parts {
            wire_edit::drag_connected(sheet, i, by.x, by.y);
        }
    }
}

/// Moves the group by `by` (no undo step: the caller pushes one).
pub fn move_group(sheet: &mut Sheet, set: &[Sel], by: Vec2) {
    apply(sheet, set, &|p: Pos2| p + by, 0, Some(by), None);
}

/// Moves the group by `by` and leaves the wires that touch it on one side only: the caller
/// (`wire_edit::drag_result`) rebuilds those. Wires with both ends on the group move whole.
pub(super) fn move_group_plain(sheet: &mut Sheet, set: &[Sel], by: Vec2) {
    apply(sheet, set, &|p: Pos2| p + by, 0, None, None);
}

/// The centre a group turns about: the centre of its bounds, snapped to the sheet grid through `origin` (the
/// grid's start), so grid points stay on the grid after a turn. None when the group has no bounds.
pub(super) fn turn_centre(sheet: &Sheet, set: &[Sel], origin: Pos2) -> Option<Pos2> {
    let c = selection_bbox(sheet, set)?.center();
    Some(super::geom::snap_to(c, sheet.grid.max(1.0), origin))
}

/// Turns the group a quarter turn counter-clockwise about `c`.
pub(super) fn turn_about(sheet: &mut Sheet, set: &[Sel], c: Pos2) -> bool {
    apply(sheet, set, &|p: Pos2| c + rot_v(p - c, CCW_TURNS), CCW_TURNS, None, None);
    true
}

/// Space on a sheet entry: a quarter turn counter-clockwise about the centre of its block, so the connection point goes
/// round the block and the entry lands on the edge nearest its new point (Left, Bottom, Right, Top, as a turn). False
/// when the entry does not exist.
pub(super) fn turn_entry(sheet: &mut Sheet, si: usize, ei: usize) -> bool {
    let Some(sy) = sheet.sheet_symbols.get_mut(si) else {
        return false;
    };
    let Some(e) = sy.entries.get(ei) else {
        return false;
    };
    let c = p2(sy.pos) + vec2(sy.size[0], sy.size[1]) / 2.0;
    let q = obj_sheet::entry_pos(sy, e);
    let (side, offset) = edge_of(c + rot_v(q - c, CCW_TURNS), sy.pos, sy.size);
    let e = &mut sy.entries[ei];
    e.side = side;
    e.offset = offset;
    true
}

/// Mirrors the group about `c` (X: the vertical line through `c`, Y: the horizontal one). No undo step: the caller pushes one.
pub(super) fn mirror_about(sheet: &mut Sheet, set: &[Sel], c: Pos2, axis: MirrorAxis) -> bool {
    apply(sheet, set, &|p: Pos2| mirror_pt(p, c, axis), 0, None, Some(axis));
    true
}

/// Quarter turns (in the stored clockwise count, `rot_v`) of one counter-clockwise Space turn.
const CCW_TURNS: u8 = 3;

/// True when the object is locked (its `locked` flag, or the flag of the graphic / part it belongs to). A locked
/// object is not moved, dragged, rotated or deleted with the mouse or keys; Properties still edits it.
pub fn is_locked(sheet: &Sheet, s: Sel) -> bool {
    match s {
        Sel::None => false,
        Sel::Part(i) | Sel::PartText(i, _) => sheet.parts.get(i).is_some_and(|p| p.locked),
        Sel::Wire(i) => sheet.wires.get(i).is_some_and(|w| w.locked),
        Sel::Label(i) => sheet.labels.get(i).is_some_and(|l| l.locked),
        Sel::Junction(i) => sheet.junctions.get(i).is_some_and(|j| j.locked),
        Sel::NoErc(i) => sheet.no_ercs.get(i).is_some_and(|n| n.locked),
        Sel::ParamSet(i) => sheet.param_sets.get(i).is_some_and(|p| p.locked),
        Sel::DiffPairMark(i) => sheet.diff_marks.get(i).is_some_and(|d| d.locked),
        Sel::Port(i) => sheet.ports.get(i).is_some_and(|p| p.locked),
        Sel::OffSheet(i) => sheet.off_sheets.get(i).is_some_and(|o| o.locked),
        Sel::Bus(i) => sheet.buses.get(i).is_some_and(|b| b.locked),
        Sel::BusEntry(i) => sheet.bus_entries.get(i).is_some_and(|b| b.locked),
        // A sheet entry moves along its symbol's border: it is locked with the symbol.
        Sel::SheetSymbol(i) | Sel::SheetEntry(i, _) => sheet.sheet_symbols.get(i).is_some_and(|x| x.locked),
        Sel::Text(i) => sheet.texts.get(i).is_some_and(|t| t.locked),
        Sel::Note(i) => sheet.notes.get(i).is_some_and(|n| n.locked),
        Sel::Drawing(i) => sheet.drawings.get(i).is_some_and(drawing_locked),
    }
}

/// The lock of a graphic (every kind keeps it in its `ext`).
fn drawing_locked(d: &SchDrawing) -> bool {
    match d {
        SchDrawing::Line { ext, .. }
        | SchDrawing::Rect { ext, .. }
        | SchDrawing::Polygon { ext, .. }
        | SchDrawing::Ellipse { ext, .. }
        | SchDrawing::Arc { ext, .. }
        | SchDrawing::Circle { ext, .. }
        | SchDrawing::EllArc { ext, .. }
        | SchDrawing::RoundRect { ext, .. }
        | SchDrawing::Bezier { ext, .. }
        | SchDrawing::Image { ext, .. } => ext.locked,
    }
}

/// The selection without its locked objects.
pub fn unlocked(sheet: &Sheet, set: &[Sel]) -> Vec<Sel> {
    set.iter().copied().filter(|s| !is_locked(sheet, *s)).collect()
}

/// The status line for locked objects a command left alone: "1 locked object was not moved"; None when `n` is 0.
pub fn locked_notice(n: usize, verb: &str) -> Option<String> {
    match n {
        0 => None,
        1 => Some(format!("1 locked object was not {verb}")),
        n => Some(format!("{n} locked objects were not {verb}")),
    }
}

/// Moves the current selection by `by`. One undo step. Locked objects stay where they are.
pub fn move_selection(sheet: &mut Sheet, st: &mut SheetState, by: Vec2) -> bool {
    let all = current(st);
    let set = unlocked(sheet, &all);
    st.notice = locked_notice(all.len() - set.len(), "moved").or(st.notice.take());
    if set.is_empty() || selection_bbox(sheet, &set).is_none() {
        return false;
    }
    push_undo(sheet, st);
    move_group(sheet, &set, by);
    true
}

/// Rotates the current selection (Space). One undo step. Locked objects keep their turn.
pub(super) fn rotate_selection(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let all = current(st);
    let set = unlocked(sheet, &all);
    st.notice = locked_notice(all.len() - set.len(), "rotated").or(st.notice.take());
    let Some(c) = turn_centre(sheet, &set, st.grid_origin(sheet)) else {
        return false;
    };
    push_undo(sheet, st);
    turn_about(sheet, &set, c)
}

/// Mirrors the current selection (X: left-right, Y: top-bottom) about the grid-snapped centre of its bounds. One undo
/// step. Locked objects stay where they are.
pub fn mirror_selection(sheet: &mut Sheet, st: &mut SheetState, axis: MirrorAxis) -> bool {
    let all = current(st);
    let set = unlocked(sheet, &all);
    st.notice = locked_notice(all.len() - set.len(), "mirrored").or(st.notice.take());
    let Some(c) = turn_centre(sheet, &set, st.grid_origin(sheet)) else {
        return false;
    };
    push_undo(sheet, st);
    mirror_about(sheet, &set, c, axis)
}

/// The point `p` mirrored across the line through `c`: x = c.x for `X`, y = c.y for `Y`.
pub fn mirror_pt(p: Pos2, c: Pos2, axis: MirrorAxis) -> Pos2 {
    match axis {
        MirrorAxis::X => Pos2::new(2.0 * c.x - p.x, p.y),
        MirrorAxis::Y => Pos2::new(p.x, 2.0 * c.y - p.y),
    }
}

// ---------------------------------------------------------------- deleting, copying

/// Order in which a group is removed: sheet entries first (they index their symbol), then each kind
/// from the highest index down, so that the lower indices stay valid.
fn remove_key(s: Sel) -> (u8, std::cmp::Reverse<usize>, std::cmp::Reverse<usize>) {
    match s {
        Sel::SheetEntry(a, b) => (0, std::cmp::Reverse(a), std::cmp::Reverse(b)),
        // Part texts go before any part is removed (they index their part).
        Sel::PartText(i, k) => (0, std::cmp::Reverse(i), std::cmp::Reverse(k as usize)),
        _ => (1, std::cmp::Reverse(index_of(s)), std::cmp::Reverse(0)),
    }
}

fn index_of(s: Sel) -> usize {
    match s {
        Sel::PartText(i, _) => i,
        Sel::Part(i)
        | Sel::Wire(i)
        | Sel::Label(i)
        | Sel::Junction(i)
        | Sel::NoErc(i)
        | Sel::ParamSet(i)
        | Sel::DiffPairMark(i)
        | Sel::Port(i)
        | Sel::OffSheet(i) => i,
        Sel::Text(i) | Sel::Bus(i) | Sel::BusEntry(i) | Sel::SheetSymbol(i) | Sel::Note(i) | Sel::Drawing(i) => i,
        Sel::SheetEntry(a, _) => a,
        Sel::None => 0,
    }
}

/// Deletes every selected object (any mix of kinds). One undo step. Locked objects stay.
pub fn delete_group(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let all = current(st);
    let free = unlocked(sheet, &all);
    st.notice = locked_notice(all.len() - free.len(), "deleted").or(st.notice.take());
    let mut set: Vec<Sel> = free.into_iter().filter(|s| obj_ops::bbox(sheet, *s).is_some()).collect();
    if set.is_empty() {
        return false;
    }
    push_undo(sheet, st);
    set.sort_by_key(|s| remove_key(*s));
    for s in set {
        obj_ops::remove(sheet, s);
    }
    st.sel = Sel::None;
    st.multi.clear();
    true
}

fn take_clone<T: Clone>(out: &mut Vec<T>, src: Option<&T>) {
    if let Some(x) = src {
        out.push(x.clone());
    }
}

/// A sheet holding copies of the given objects (and the symbol definitions of its parts), for the
/// clipboard. Sheet entries are not copied on their own.
pub fn extract(sheet: &Sheet, set: &[Sel]) -> Sheet {
    let mut out = Sheet::default();
    for &s in set {
        match s {
            Sel::Part(i) => {
                if let Some(p) = sheet.parts.get(i) {
                    out.parts.push(p.clone());
                    if let Some(d) = sheet.symbols.get(&p.symbol) {
                        out.symbols.entry(p.symbol.clone()).or_insert_with(|| d.clone());
                    }
                }
            }
            Sel::Wire(i) => take_clone(&mut out.wires, sheet.wires.get(i)),
            Sel::Label(i) => take_clone(&mut out.labels, sheet.labels.get(i)),
            Sel::Junction(i) => take_clone(&mut out.junctions, sheet.junctions.get(i)),
            Sel::NoErc(i) => take_clone(&mut out.no_ercs, sheet.no_ercs.get(i)),
            Sel::ParamSet(i) => take_clone(&mut out.param_sets, sheet.param_sets.get(i)),
            Sel::DiffPairMark(i) => take_clone(&mut out.diff_marks, sheet.diff_marks.get(i)),
            Sel::Port(i) => take_clone(&mut out.ports, sheet.ports.get(i)),
            Sel::OffSheet(i) => take_clone(&mut out.off_sheets, sheet.off_sheets.get(i)),
            Sel::Text(i) => take_clone(&mut out.texts, sheet.texts.get(i)),
            Sel::Bus(i) => take_clone(&mut out.buses, sheet.buses.get(i)),
            Sel::BusEntry(i) => take_clone(&mut out.bus_entries, sheet.bus_entries.get(i)),
            Sel::SheetSymbol(i) => take_clone(&mut out.sheet_symbols, sheet.sheet_symbols.get(i)),
            Sel::Note(i) => take_clone(&mut out.notes, sheet.notes.get(i)),
            Sel::Drawing(i) => take_clone(&mut out.drawings, sheet.drawings.get(i)),
            Sel::PartText(..) | Sel::SheetEntry(..) | Sel::None => {}
        }
    }
    // Entries copied without their sheet symbol: each symbol gets a copy holding just its entries.
    let mut loose: Vec<(usize, usize)> = set
        .iter()
        .filter_map(|s| match *s {
            Sel::SheetEntry(si, ei) if !set.contains(&Sel::SheetSymbol(si)) => Some((si, ei)),
            _ => None,
        })
        .collect();
    loose.sort_unstable();
    let mut last: Option<usize> = None;
    for (si, ei) in loose {
        let Some(e) = sheet.sheet_symbols.get(si).and_then(|sym| sym.entries.get(ei)) else {
            continue;
        };
        if last == Some(si) {
            if let Some(sym) = out.sheet_symbols.last_mut() {
                sym.entries.push(e.clone());
            }
        } else if let Some(sym) = sheet.sheet_symbols.get(si) {
            let mut copy = sym.clone();
            copy.entries = vec![e.clone()];
            out.sheet_symbols.push(copy);
            last = Some(si);
        }
    }
    out
}

/// Adds the objects of `clip` to `sheet`, moved by `by`. Parts become new objects (uid 0) with new
/// designators; sheet symbols get new designators. Returns the new objects.
pub(crate) fn append(sheet: &mut Sheet, clip: &Sheet, by: Vec2, others: &[String]) -> Vec<Sel> {
    append_as(sheet, clip, by, false, others)
}

/// As `append`. `moved`: the clip was cut, so a multi-part component keeps its group and its designator (it is the
/// same component, on this sheet now); otherwise (a copy) every group gets a new one, a new designator too.
pub(crate) fn append_as(sheet: &mut Sheet, clip: &Sheet, by: Vec2, moved: bool, others: &[String]) -> Vec<Sel> {
    let mv = |q: [f32; 2]| [q[0] + by.x, q[1] + by.y];
    for (k, d) in &clip.symbols {
        sheet.symbols.entry(k.clone()).or_insert_with(|| d.clone());
    }
    let mut out: Vec<Sel> = vec![];
    // Group of the clip -> the group it has here, and the designator the group has here.
    let mut groups: std::collections::HashMap<u64, (u64, String)> = std::collections::HashMap::new();
    for p in &clip.parts {
        let mut p = p.clone();
        p.uid = 0;
        p.pos = mv(p.pos);
        sheet.use_symbol(&p.symbol);
        if p.group != 0 {
            let (group, designator) = match groups.get(&p.group) {
                Some(g) => g.clone(),
                None => {
                    let group = if moved { p.group } else { super::multipart::new_group_id() };
                    let prefix = sheet.prefix_of(&p).to_string();
                    // the designator stays when no other component of the project has it
                    let taken = sheet.parts.iter().any(|q| q.designator == p.designator && q.group != p.group) || others.contains(&p.designator);
                    let kept = moved && !taken;
                    let designator = if kept {
                        p.designator.clone()
                    } else {
                        next_part_designator(sheet, others, &prefix)
                    };
                    groups.insert(p.group, (group, designator.clone()));
                    (group, designator)
                }
            };
            p.group = group;
            p.designator = designator;
        } else if !sheet.is_power(&p) {
            // A cut part keeps its designator when no other part of the project has it; a copy gets the next free one.
            let taken = sheet.parts.iter().any(|q| q.designator == p.designator) || others.contains(&p.designator);
            if !(moved && !taken && !p.designator.is_empty()) {
                let prefix = sheet.prefix_of(&p).to_string();
                p.designator = next_part_designator(sheet, others, &prefix);
            }
        }
        sheet.parts.push(p);
        out.push(Sel::Part(sheet.parts.len() - 1));
    }
    for w in &clip.wires {
        let mut w = w.clone();
        w.points.iter_mut().for_each(|q| *q = mv(*q));
        sheet.wires.push(w);
        out.push(Sel::Wire(sheet.wires.len() - 1));
    }
    for l in &clip.labels {
        let mut l = l.clone();
        l.pos = mv(l.pos);
        sheet.labels.push(l);
        out.push(Sel::Label(sheet.labels.len() - 1));
    }
    for j in &clip.junctions {
        sheet.junctions.push(Junction {
            color: None,
            locked: false,
            size: Default::default(),
            pos: mv(j.pos),
            auto: j.auto,
        });
        out.push(Sel::Junction(sheet.junctions.len() - 1));
    }
    for n in &clip.no_ercs {
        sheet.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec![],
            pos: mv(n.pos),
        });
        out.push(Sel::NoErc(sheet.no_ercs.len() - 1));
    }
    for d in &clip.param_sets {
        sheet.param_sets.push(ParamSet {
            locked: false,
            pos: mv(d.pos),
            rot: d.rot,
            class: d.class.clone(),
        });
        out.push(Sel::ParamSet(sheet.param_sets.len() - 1));
    }
    for m in &clip.diff_marks {
        sheet.diff_marks.push(DiffPairMark {
            locked: false,
            pos: mv(m.pos),
            rot: m.rot,
        });
        out.push(Sel::DiffPairMark(sheet.diff_marks.len() - 1));
    }
    for p in &clip.ports {
        let mut p = p.clone();
        p.pos = mv(p.pos);
        sheet.ports.push(p);
        out.push(Sel::Port(sheet.ports.len() - 1));
    }
    for o in &clip.off_sheets {
        let mut o = o.clone();
        o.pos = mv(o.pos);
        sheet.off_sheets.push(o);
        out.push(Sel::OffSheet(sheet.off_sheets.len() - 1));
    }
    for t in &clip.texts {
        let mut t = t.clone();
        t.pos = mv(t.pos);
        sheet.texts.push(t);
        out.push(Sel::Text(sheet.texts.len() - 1));
    }
    for b in &clip.buses {
        let mut b = b.clone();
        b.points.iter_mut().for_each(|q| *q = mv(*q));
        sheet.buses.push(b);
        out.push(Sel::Bus(sheet.buses.len() - 1));
    }
    for e in &clip.bus_entries {
        let mut e = e.clone();
        e.a = mv(e.a);
        e.b = mv(e.b);
        sheet.bus_entries.push(e);
        out.push(Sel::BusEntry(sheet.bus_entries.len() - 1));
    }
    for s in &clip.sheet_symbols {
        let mut s = s.clone();
        s.pos = mv(s.pos);
        let taken = sheet.sheet_symbols.iter().any(|x| x.designator == s.designator);
        if !(moved && !taken && !s.designator.is_empty()) {
            s.designator = next_designator(sheet.sheet_symbols.iter().map(|x| x.designator.as_str()), "U");
        }
        sheet.sheet_symbols.push(s);
        out.push(Sel::SheetSymbol(sheet.sheet_symbols.len() - 1));
    }
    for n in &clip.notes {
        let mut n = n.clone();
        n.min = mv(n.min);
        n.max = mv(n.max);
        sheet.notes.push(n);
        out.push(Sel::Note(sheet.notes.len() - 1));
    }
    for d in &clip.drawings {
        let mut d = d.clone();
        obj_graphic::translate_drawing(&mut d, by);
        sheet.drawings.push(d);
        out.push(Sel::Drawing(sheet.drawings.len() - 1));
    }
    out
}

/// The point of a clipboard group that the pointer holds while it is pasted: the anchor (snap point) of its first object
/// that has one, in `all_objects` order; the top-left corner of its bounds when none has one. None for an empty group.
pub(super) fn paste_reference(clip: &Sheet) -> Option<Pos2> {
    let objects = all_objects(clip);
    objects
        .iter()
        .find_map(|&s| obj_ops::anchor(clip, s))
        .or_else(|| selection_bbox(clip, &objects).map(|r| r.min))
}

/// Pastes a group copied with `extract`. With `at`, the group's reference point (`paste_reference`, the anchor of its
/// first object) goes there, so it sits on the grid when `at` does; the other objects keep their offsets. Without it,
/// the copy is offset from the original. One undo step; the copy is selected.
pub fn paste_selection(sheet: &mut Sheet, st: &mut SheetState, clip: &Sheet, at: Option<Pos2>) -> bool {
    paste_selection_as(sheet, st, clip, at, false)
}

/// As `paste_selection`; `moved` when the clip was cut (see `append_as`).
pub fn paste_selection_as(sheet: &mut Sheet, st: &mut SheetState, clip: &Sheet, at: Option<Pos2>, moved: bool) -> bool {
    let Some(reference) = paste_reference(clip) else {
        return false;
    };
    let by = match at {
        Some(p) => p - reference,
        None => vec2(DUP_OFFSET, DUP_OFFSET),
    };
    push_undo(sheet, st);
    let added = append_as(sheet, clip, by, moved, &st.other_designators);
    let primary = added.last().copied().unwrap_or(Sel::None);
    store(st, added, primary);
    // Pasted wires may make T joints or joints of three ends with the wires already there.
    super::connect::refresh_auto_junctions(sheet);
    true
}

/// Ctrl+R on a group: a copy offset from the originals, selected.
pub(super) fn duplicate_selection(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let set = current(st);
    let clip = extract(sheet, &set);
    paste_selection(sheet, st, &clip, None)
}

// ---------------------------------------------------------------- drawing

/// Highlights one selected object (the primary one and every other member of the set).
/// The box (corners, sheet units, in order around the text) and the anchor point of a text-like selection: a free
/// text, a net label or a part's designator or comment. None for the other objects.
pub(super) fn text_outline(sheet: &Sheet, sel: Sel) -> Option<([Pos2; 4], Pos2)> {
    match sel {
        Sel::Text(i) => {
            let t = sheet.texts.get(i)?;
            let at = p2(t.pos);
            let corners = match &t.style {
                Some(s) => text_style::sheet_corners(at, &t.text, t.size, s, t.rot),
                None => geom::rect_corners(obj_point::text_rect(t)),
            };
            Some((corners, at))
        }
        Sel::Label(i) => {
            // The hotspot is the label's connection point (on the grid), not the text's anchor square.
            let l = sheet.labels.get(i)?;
            let hot = p2(l.pos);
            if text_style::label_is_plain(l) {
                Some((geom::rect_corners(label_rect(l)), hot))
            } else {
                let (at, s, rot) = text_style::label_frame(l);
                Some((text_style::sheet_corners(at, &l.text, text_style::size_or(Some(&s), 8.0), &s, rot), hot))
            }
        }
        Sel::PartText(i, k) => part_text::outline(sheet, i, k),
        _ => None,
    }
}

pub(super) fn draw_selected(p: &Painter, v: &View, sheet: &Sheet, sel: Sel, stroke: Stroke, wire_width: f32, col: Color32) {
    if let Some((corners, anchor)) = text_outline(sheet, sel) {
        let (corners, anchor) = (corners.map(|q| v.to_screen(q)), v.to_screen(anchor));
        ui_kit::paint_text_selection(p, corners, anchor, col);
        // Net labels have no size handle: the selection is the box and the hotspot mark only.
        if !matches!(sel, Sel::Label(_)) {
            crate::canvas::text_handle::paint(p, corners, anchor, col);
        }
        return;
    }
    match sel {
        Sel::Part(i) if i < sheet.parts.len() => {
            dashed_rect(p, v, world_bbox(sheet, &sheet.parts[i]).expand(3.0), stroke);
        }
        Sel::Wire(i) if i < sheet.wires.len() => {
            let pts: Vec<Pos2> = sheet.wires[i].points.iter().map(|q| v.to_screen(p2(*q))).collect();
            p.add(Shape::line(pts.clone(), Stroke::new(wire_width + 4.0, col.gamma_multiply(0.45))));
            for q in pts {
                p.rect_filled(Rect::from_center_size(q, vec2(6.0, 6.0)), 0.0, col);
            }
        }
        // A drawing is outlined along its shape.
        Sel::Drawing(i) if sheet.drawings.get(i).is_some_and(|d| !matches!(d, SchDrawing::Image { .. })) => {
            draw_selected_path(p, v, &sheet.drawings[i], wire_width, col);
        }
        other => obj_ops::draw_selection(p, v, sheet, other, stroke),
    }
}

/// The rectangle of a selection in progress: solid when it selects what is inside, dashed when it
/// selects what it touches.
pub(super) fn draw_rubber(p: &Painter, v: &View, rb: &Rubber, col: Color32) {
    let r = Rect::from_two_pos(rb.a, rb.b);
    let s = Rect::from_min_max(v.to_screen(r.min), v.to_screen(r.max));
    p.rect_filled(s, 0.0, col.gamma_multiply(0.12));
    if is_touching(rb.a, rb.b) {
        dashed_rect(p, v, r, Stroke::new(1.0_f32, col));
    } else {
        p.rect_stroke(s, 0.0, Stroke::new(1.0_f32, col), StrokeKind::Inside);
    }
}

// ---------------------------------------------------------------- wire segments and nets

/// Tolerance (sheet units) for a segment to count as horizontal or vertical.
const SEG_EPS: f32 = 0.01;

/// The vertex path of an object that is selected segment by segment, as wires are: a wire, or a drawn line or polygon
/// (`closed`: its last point joins the first). None for every other object.
pub fn path_of(sheet: &Sheet, s: Sel) -> Option<(&[[f32; 2]], bool)> {
    match s {
        Sel::Wire(i) => Some((&sheet.wires.get(i)?.points, false)),
        Sel::Drawing(i) => match sheet.drawings.get(i)? {
            SchDrawing::Line { points, .. } => Some((points, false)),
            SchDrawing::Polygon { points, .. } => Some((points, true)),
            _ => None,
        },
        _ => None,
    }
}

/// Number of segments of a path: one less than its points, or as many as its points when it is closed.
pub fn segment_count(pts: &[[f32; 2]], closed: bool) -> usize {
    match (closed && pts.len() >= 3, pts.len()) {
        (true, n) => n,
        (false, n) => n.saturating_sub(1),
    }
}

/// The two ends of segment `k` of a path (`path_of`); the closing segment of a closed path ends at its first point.
pub fn segment_ends(pts: &[[f32; 2]], closed: bool, k: usize) -> Option<(Pos2, Pos2)> {
    (k < segment_count(pts, closed)).then(|| (p2(pts[k]), p2(pts[(k + 1) % pts.len()])))
}

/// Index of the segment of the path of `s` (a wire, a drawn line or polygon) nearest to `p`, within `tol`.
pub fn path_segment_at(sheet: &Sheet, s: Sel, p: Pos2, tol: f32) -> Option<usize> {
    let (pts, closed) = path_of(sheet, s)?;
    (0..segment_count(pts, closed))
        .filter_map(|k| segment_ends(pts, closed, k).map(|(a, b)| (k, seg_dist(p, a, b))))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| k)
}

/// The segment picked on the lone selected drawn line or polygon, as (drawing, segment). None otherwise.
pub fn drawing_segment(sheet: &Sheet, st: &SheetState) -> Option<(usize, usize)> {
    if st.multi.len() >= 2 {
        return None;
    }
    match (st.sel, st.wire_seg) {
        (Sel::Drawing(d), Some(k)) if path_of(sheet, st.sel).is_some_and(|(pts, closed)| k < segment_count(pts, closed)) => Some((d, k)),
        _ => None,
    }
}

/// Double-click on drawn line `di`: the whole polyline, with the lines chained to it end to end (as Tab selects
/// them, `select_connected`). The clicked line is the primary object.
pub fn select_polyline(sheet: &Sheet, st: &mut SheetState, di: usize) {
    let list = super::select_connected::grow(sheet, &[Sel::Drawing(di)], 1);
    store(st, list, Sel::Drawing(di));
    st.wire_seg = None;
}

/// The selected wire segment as (wire, segment): exactly one wire is selected and one of its
/// segments is picked. None otherwise.
pub fn single_segment(sheet: &Sheet, st: &SheetState) -> Option<(usize, usize)> {
    if st.multi.len() >= 2 {
        return None;
    }
    match (st.sel, st.wire_seg) {
        (Sel::Wire(w), Some(k)) if sheet.wires.get(w).is_some_and(|x| k + 1 < x.points.len()) => Some((w, k)),
        _ => None,
    }
}

/// Midpoint of segment `k` of wire `wi`: where a press on the segment grabs it.
pub fn segment_mid(sheet: &Sheet, wi: usize, k: usize) -> Option<Pos2> {
    let pts = &sheet.wires.get(wi)?.points;
    Some(p2(*pts.get(k)?).lerp(p2(*pts.get(k + 1)?), 0.5))
}

/// Offset that moves segment `k` of wire `wi` across its direction so that it passes through the
/// perpendicular coordinate of `target`: a horizontal segment moves in y only, a vertical one in x
/// only. Zero for a diagonal or zero-length segment.
pub fn segment_offset(sheet: &Sheet, wi: usize, k: usize, target: Pos2) -> Vec2 {
    let Some(pts) = sheet.wires.get(wi).map(|w| &w.points) else {
        return Vec2::ZERO;
    };
    let (Some(a), Some(b)) = (pts.get(k), pts.get(k + 1)) else {
        return Vec2::ZERO;
    };
    let (a, b) = (p2(*a), p2(*b));
    let horizontal = (a.y - b.y).abs() < SEG_EPS && (a.x - b.x).abs() >= SEG_EPS;
    let vertical = (a.x - b.x).abs() < SEG_EPS && (a.y - b.y).abs() >= SEG_EPS;
    if horizontal {
        vec2(0.0, target.y - a.y)
    } else if vertical {
        vec2(target.x - a.x, 0.0)
    } else {
        Vec2::ZERO
    }
}

/// The electrical net of wire `wi` on this sheet, as (wire indices, net label indices), both
/// ascending. The wires are those joined to `wi` (corners, T joints, junctions; see `highlight`),
/// extended by name: a net label, port, off-sheet connector or power symbol on the net brings in
/// every other object of the same name on the sheet, and so on until nothing new is found.
pub fn net_members(sheet: &Sheet, wi: usize) -> (Vec<usize>, Vec<usize>) {
    let Some(start) = sheet.wires.get(wi).and_then(|w| w.points.first()) else {
        return (vec![], vec![]);
    };
    let mut wires = highlight::wires_connected_to(sheet, *start);
    let mut names: Vec<String> = vec![];
    let touches = |wires: &[usize], p: [f32; 2]| highlight::net_wires(sheet, &[p]).iter().any(|i| wires.contains(i));
    loop {
        let before = (wires.len(), names.len());
        let mut found: Vec<String> = vec![];
        for l in sheet.labels.iter().filter(|l| touches(&wires, l.pos)) {
            found.push(l.text.clone());
        }
        for x in sheet.ports.iter().filter(|x| touches(&wires, x.pos)) {
            found.push(x.name.clone());
        }
        for x in sheet.off_sheets.iter().filter(|x| touches(&wires, x.pos)) {
            found.push(x.name.clone());
        }
        for part in sheet.parts.iter().filter(|p| sheet.is_power(p)) {
            if pins_world(sheet, part).iter().any(|q| touches(&wires, [q.x, q.y])) {
                found.push(part.value.clone());
            }
        }
        for n in found {
            if !n.is_empty() && !names.contains(&n) {
                names.push(n);
            }
        }
        let mut seeds: Vec<[f32; 2]> = vec![];
        seeds.extend(sheet.labels.iter().filter(|l| names.contains(&l.text)).map(|l| l.pos));
        seeds.extend(sheet.ports.iter().filter(|x| names.contains(&x.name)).map(|x| x.pos));
        seeds.extend(sheet.off_sheets.iter().filter(|x| names.contains(&x.name)).map(|x| x.pos));
        for part in sheet.parts.iter().filter(|p| sheet.is_power(p) && names.contains(&p.value)) {
            seeds.extend(pins_world(sheet, part).iter().map(|q| [q.x, q.y]));
        }
        for i in highlight::net_wires(sheet, &seeds) {
            if !wires.contains(&i) {
                wires.push(i);
            }
        }
        wires.sort_unstable();
        if (wires.len(), names.len()) == before {
            break;
        }
    }
    let labels = (0..sheet.labels.len()).filter(|&i| names.contains(&sheet.labels[i].text)).collect();
    (wires, labels)
}

/// Double-click on wire `wi`: selects its whole net (`net_members`). The clicked wire is the
/// primary object.
pub fn select_net(sheet: &Sheet, st: &mut SheetState, wi: usize) {
    let (wires, labels) = net_members(sheet, wi);
    let mut v: Vec<Sel> = wires.into_iter().map(Sel::Wire).collect();
    v.extend(labels.into_iter().map(Sel::Label));
    store(st, v, Sel::Wire(wi));
    st.wire_seg = None;
}

/// Delete with one wire segment selected: removes that segment only (the wire is split around it).
/// One undo step.
pub fn delete_segment_selected(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let done = if let Some((d, k)) = drawing_segment(sheet, st) {
        // A segment of a drawn line or polygon: the line splits round it, a polygon opens there.
        push_undo(sheet, st);
        super::obj_graphic::delete_path_segment(sheet, d, k)
    } else if let Some((w, k)) = single_segment(sheet, st) {
        push_undo(sheet, st);
        wire_edit::delete_segment(sheet, w, k)
    } else {
        return false;
    };
    st.sel = Sel::None;
    st.multi.clear();
    st.wire_seg = None;
    done
}

/// The selection look of a drawn path (a line or polygon, or the sampled outline of another drawing): the shape
/// outlined along its path in the selection colour, not a box round it.
pub(super) fn draw_selected_path(p: &Painter, v: &View, d: &SchDrawing, wire_width: f32, col: Color32) {
    let mut pts: Vec<Pos2> = super::obj_graphic::world_points(d).into_iter().map(|q| v.to_screen(q)).collect();
    if super::obj_graphic::is_closed(d) {
        if let Some(&f) = pts.first() {
            pts.push(f);
        }
    }
    p.add(Shape::line(pts, Stroke::new(wire_width + 4.0, col.gamma_multiply(0.45))));
}

/// The selection look of one segment `k` of drawn line or polygon `di`: the path outlined faintly, the segment as a
/// wire segment is (`draw_selected_segment`).
pub(super) fn draw_selected_drawing_segment(p: &Painter, v: &View, sheet: &Sheet, di: usize, k: usize, wire_width: f32, col: Color32) {
    let Some((pts, closed)) = path_of(sheet, Sel::Drawing(di)) else { return };
    let Some((a, b)) = segment_ends(pts, closed, k) else { return };
    let mut path: Vec<Pos2> = pts.iter().map(|q| v.to_screen(p2(*q))).collect();
    if closed {
        path.push(path[0]);
    }
    p.add(Shape::line(path, Stroke::new(wire_width + 2.0, col.gamma_multiply(0.2))));
    p.line_segment([v.to_screen(a), v.to_screen(b)], Stroke::new(wire_width + 4.0, col.gamma_multiply(0.45)));
}

/// Highlights one wire segment (`k` to `k + 1` of wire `wi`) with handles at its two ends.
pub(super) fn draw_selected_segment(p: &Painter, v: &View, sheet: &Sheet, wi: usize, k: usize, wire_width: f32, col: Color32) {
    let Some(w) = sheet.wires.get(wi) else { return };
    let (Some(a), Some(b)) = (w.points.get(k), w.points.get(k + 1)) else { return };
    let (sa, sb) = (v.to_screen(p2(*a)), v.to_screen(p2(*b)));
    p.line_segment([sa, sb], Stroke::new(wire_width + 4.0, col.gamma_multiply(0.45)));
    for q in [sa, sb] {
        p.rect_filled(Rect::from_center_size(q, vec2(6.0, 6.0)), 0.0, col);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::part_text::PartTextKind;
    use crate::sheet::{Fit, Tool};
    use eframe::egui::pos2;

    fn part(x: f32, y: f32, des: &str) -> Part {
        Part {
            uid: 7,
            symbol: "Resistor".into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            description: String::new(),
            component: String::new(),
            mirror_x: false,
            mirror_y: false,
            part: 0,
            params: vec![],
            ..Default::default()
        }
    }

    /// Two resistors R1 and R2 at (100,100) and (300,100), a wire far to the right and a label.
    fn sheet() -> Sheet {
        let mut s = Sheet {
            parts: vec![part(100.0, 100.0, "R1"), part(300.0, 100.0, "R2")],
            wires: vec![Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[500.0, 100.0], [600.0, 100.0]],
            }],
            labels: vec![NetLabel {
                locked: false,
                rot: 0,
                pos: [150.0, 160.0],
                text: "NET1".into(),
                style: None,
            }],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    #[test]
    fn paste_across_sheets_renumbers_a_part_whose_designator_is_used_on_another_sheet() {
        let res = crate::model::builtin_symbols()
            .into_iter()
            .find(|d| d.name == "Resistor")
            .expect("a resistor symbol");
        let resistor = |des: &str| Part {
            symbol: res.name.clone(),
            designator: des.into(),
            ..Default::default()
        };
        // The project has R1 and R2 on other sheets; this sheet has R3.
        let others = vec!["R1".to_string(), "R2".to_string()];
        let mut clip = Sheet::default();
        clip.symbols.insert(res.name.clone(), res.clone());
        clip.parts = vec![resistor("R2"), resistor("R1")];
        let mut dst = Sheet::default();
        dst.parts.push(resistor("R3"));
        // A cut keeps its designators when nothing else has them: both clash, so both get new numbers.
        let added = append_as(&mut dst, &clip, vec2(0.0, 0.0), true, &others);
        assert_eq!(added.len(), 2);
        let des: Vec<&str> = dst.parts.iter().map(|p| p.designator.as_str()).collect();
        assert_eq!(des, ["R3", "R4", "R5"], "{des:?}");

        // A cut whose designator is free on the project keeps it.
        let mut free = Sheet::default();
        let mut clip2 = Sheet::default();
        clip2.symbols.insert(res.name.clone(), res.clone());
        clip2.parts.push(resistor("R9"));
        append_as(&mut free, &clip2, vec2(0.0, 0.0), true, &others);
        assert_eq!(free.parts[0].designator, "R9");

        // A copy gets the next free number of the whole project.
        let mut copy_dst = Sheet::default();
        let mut st = state();
        st.other_designators = others.clone();
        let mut clip3 = Sheet::default();
        clip3.symbols.insert(res.name.clone(), res.clone());
        clip3.parts.push(resistor("R1"));
        assert!(paste_selection(&mut copy_dst, &mut st, &clip3, None));
        assert_eq!(copy_dst.parts[0].designator, "R3");
    }

    fn state() -> SheetState {
        let mut st = SheetState::new();
        st.fit = Fit::None;
        st.tool = Tool::Select;
        st
    }

    #[test]
    fn rect_inside_takes_only_what_is_wholly_inside() {
        let s = sheet();
        let b0 = world_bbox(&s, &s.parts[0]);
        let inside = objects_in_rect(&s, b0.min - vec2(20.0, 20.0), b0.max + vec2(20.0, 20.0), false);
        assert!(inside.contains(&Sel::Part(0)));
        assert!(!inside.contains(&Sel::Part(1)));
        // The wire reaches past the rectangle's right edge, so it is not inside.
        let across = objects_in_rect(&s, pos2(450.0, 50.0), pos2(550.0, 150.0), false);
        assert!(across.is_empty());
    }

    #[test]
    fn rect_touching_takes_what_it_crosses() {
        let s = sheet();
        let b0 = world_bbox(&s, &s.parts[0]);
        // Only a sliver of R1 is inside: touching takes it, inside does not.
        let (min, max) = (pos2(b0.max.x - 1.0, b0.min.y - 40.0), pos2(b0.max.x + 40.0, b0.max.y + 40.0));
        assert!(!objects_in_rect(&s, min, max, false).contains(&Sel::Part(0)));
        assert!(objects_in_rect(&s, min, max, true).contains(&Sel::Part(0)));
        // The wire is crossed with no end inside the rectangle, so touching takes it.
        let across = objects_in_rect(&s, pos2(520.0, 50.0), pos2(580.0, 150.0), true);
        assert_eq!(across, vec![Sel::Wire(0)]);
        assert!(objects_in_rect(&s, pos2(520.0, 50.0), pos2(580.0, 150.0), false).is_empty());
        // A right-to-left drag is touching: the mode comes from the drag direction.
        assert!(is_touching(pos2(550.0, 50.0), pos2(450.0, 150.0)));
        assert!(!is_touching(pos2(450.0, 50.0), pos2(550.0, 150.0)));
    }

    #[test]
    fn rubber_band_replaces_or_adds_to_the_selection() {
        let s = sheet();
        let mut st = state();
        st.sel = Sel::Wire(0);
        let rb = Rubber {
            a: pos2(0.0, 0.0),
            b: pos2(250.0, 300.0),
            base: vec![],
        };
        finish_rubber(&s, &mut st, rb);
        assert_eq!(
            current(&st),
            vec![
                Sel::Part(0),
                Sel::Label(0),
                Sel::PartText(0, PartTextKind::Designator),
                Sel::PartText(0, PartTextKind::Comment)
            ]
        );
        let base = current(&st);
        let rb = Rubber {
            a: pos2(260.0, 0.0),
            b: pos2(350.0, 300.0),
            base,
        };
        finish_rubber(&s, &mut st, rb);
        // The band takes the parts and their designators and comments (the Texts chip shows those too).
        assert_eq!(
            current(&st),
            vec![
                Sel::Part(0),
                Sel::Label(0),
                Sel::PartText(0, PartTextKind::Designator),
                Sel::PartText(0, PartTextKind::Comment),
                Sel::Part(1),
                Sel::PartText(1, PartTextKind::Designator),
                Sel::PartText(1, PartTextKind::Comment)
            ]
        );
        assert_eq!(st.sel, Sel::PartText(1, PartTextKind::Comment), "the last object found is the primary one");
    }

    #[test]
    fn toggle_and_sync_keep_the_set_consistent() {
        let mut s = sheet();
        let mut st = state();
        toggle(&mut st, Sel::Part(0));
        toggle(&mut st, Sel::Part(1));
        assert_eq!(current(&st), vec![Sel::Part(0), Sel::Part(1)]);
        toggle(&mut st, Sel::Part(0));
        assert_eq!(current(&st), vec![Sel::Part(1)]);
        assert!(st.multi.is_empty());
        toggle(&mut st, Sel::Wire(0));
        sync(&s, &mut st);
        assert_eq!(st.multi.len(), 2);
        // Index gone: the member is dropped and the set falls back to the primary object.
        s.wires.clear();
        sync(&s, &mut st);
        assert!(st.multi.is_empty());
    }

    #[test]
    fn a_locked_object_is_not_moved_rotated_or_deleted_but_the_rest_is() {
        let mut s = sheet();
        let mut st = state();
        assert!(s.parts.len() >= 2, "the test sheet has two parts");
        let at0 = s.parts[0].pos;
        s.parts[0].locked = true;
        assert!(is_locked(&s, Sel::Part(0)));
        assert!(!is_locked(&s, Sel::Part(1)));
        // A moved group leaves its locked part where it is.
        store(&mut st, vec![Sel::Part(0), Sel::Part(1)], Sel::Part(0));
        let before1 = s.parts[1].pos;
        assert!(move_selection(&mut s, &mut st, vec2(0.0, 40.0)));
        assert_eq!(s.parts[0].pos, at0, "the locked part stays");
        assert_ne!(s.parts[1].pos, before1, "the free part moves");
        assert!(st.notice.as_deref().is_some_and(|n| n.contains("1 locked object")));
        // Alone, a locked part does not move.
        store(&mut st, vec![], Sel::Part(0));
        assert!(!move_selection(&mut s, &mut st, vec2(10.0, 0.0)));
        assert_eq!(s.parts[0].pos, at0);
        assert_eq!(locked_notice(0, "moved"), None);
        assert_eq!(locked_notice(2, "deleted").as_deref(), Some("2 locked objects were not deleted"));
    }

    #[test]
    fn group_move_is_one_undo_step_and_takes_wires_between_moved_pins() {
        let mut s = sheet();
        let mut st = state();
        // A wire from the right pin of R1 to the left pin of R2 (not selected), both parts selected.
        let (r1, r2) = (pins_world(&s, &s.parts[0])[1], pins_world(&s, &s.parts[1])[0]);
        s.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: vec![[r1.x, r1.y], [r1.x + 20.0, r1.y - 30.0], [r2.x, r2.y]],
        });
        store(&mut st, vec![Sel::Part(0), Sel::Part(1)], Sel::Part(0));
        let before_wire = s.wires[1].points.clone();
        assert!(move_selection(&mut s, &mut st, vec2(0.0, 40.0)));
        assert_eq!(st.undo.len(), 1, "one undo step for the whole group");
        assert_eq!(s.parts[0].pos, [100.0, 140.0]);
        assert_eq!(s.parts[1].pos, [300.0, 140.0]);
        let moved = &s.wires[1].points;
        assert_eq!(moved.len(), before_wire.len());
        for (a, b) in moved.iter().zip(&before_wire) {
            assert_eq!([a[0], a[1]], [b[0], b[1] + 40.0], "the wire moved entirely");
        }
        // The wire that is not attached to the group stays where it was.
        assert_eq!(s.wires[0].points, vec![[500.0, 100.0], [600.0, 100.0]]);
    }

    #[test]
    fn mixed_delete_removes_every_kind_in_one_step() {
        let mut s = sheet();
        s.junctions.push(Junction::at([50.0, 50.0]));
        let mut st = state();
        store(
            &mut st,
            vec![Sel::Part(0), Sel::Wire(0), Sel::Label(0), Sel::Junction(0), Sel::Part(1)],
            Sel::Part(0),
        );
        assert!(delete_group(&mut s, &mut st));
        assert!(s.parts.is_empty() && s.wires.is_empty() && s.labels.is_empty() && s.junctions.is_empty());
        assert_eq!(st.undo.len(), 1);
        assert_eq!(st.sel, Sel::None);
        assert!(st.multi.is_empty());
        assert!(!delete_group(&mut s, &mut st), "nothing left to delete");
    }

    #[test]
    fn group_rotate_keeps_the_relative_layout() {
        let mut s = sheet();
        s.parts[1].pos = [200.0, 140.0];
        s.parts[0].pos = [100.0, 100.0];
        let mut st = state();
        let set = vec![Sel::Part(0), Sel::Part(1), Sel::Label(0)];
        store(&mut st, set.clone(), Sel::Part(0));
        let d = Vec2::new(s.parts[1].pos[0] - s.parts[0].pos[0], s.parts[1].pos[1] - s.parts[0].pos[1]);
        let l = Vec2::new(s.labels[0].pos[0] - s.parts[0].pos[0], s.labels[0].pos[1] - s.parts[0].pos[1]);
        assert!(rotate_selection(&mut s, &mut st));
        assert_eq!(st.undo.len(), 1);
        let d2 = Vec2::new(s.parts[1].pos[0] - s.parts[0].pos[0], s.parts[1].pos[1] - s.parts[0].pos[1]);
        let l2 = Vec2::new(s.labels[0].pos[0] - s.parts[0].pos[0], s.labels[0].pos[1] - s.parts[0].pos[1]);
        assert!((d2 - rot_v(d, 3)).length() < 1e-3, "{d2:?}");
        assert!((l2 - rot_v(l, 3)).length() < 1e-3, "{l2:?}");
        assert_eq!(s.parts[0].rot, 3, "one Space turns a part counter-clockwise");
        assert_eq!(s.parts[1].rot, 3);
        // Parts only: four turns bring everything back.
        let mut t = sheet();
        t.parts[1].pos = [200.0, 140.0];
        let mut st2 = state();
        store(&mut st2, vec![Sel::Part(0), Sel::Part(1)], Sel::Part(0));
        for _ in 0..4 {
            assert!(rotate_selection(&mut t, &mut st2));
        }
        assert!((t.parts[0].pos[0] - 100.0).abs() < 1e-3 && (t.parts[0].pos[1] - 100.0).abs() < 1e-3);
        assert!((t.parts[1].pos[0] - 200.0).abs() < 1e-3 && (t.parts[1].pos[1] - 140.0).abs() < 1e-3);
        assert_eq!(t.parts[0].rot, 0);
    }

    #[test]
    fn copy_and_paste_give_parts_new_designators() {
        let mut s = sheet();
        let mut st = state();
        store(&mut st, vec![Sel::Part(0), Sel::Part(1)], Sel::Part(1));
        let clip = extract(&s, &current(&st));
        assert_eq!(clip.parts.len(), 2);
        assert!(paste_selection(&mut s, &mut st, &clip, Some(pos2(700.0, 300.0))));
        assert_eq!(s.parts.len(), 4);
        assert_eq!(s.parts[2].designator, "R3");
        assert_eq!(s.parts[3].designator, "R4");
        assert_eq!(s.parts[2].uid, 0, "a paste is a new object");
        assert_eq!(current(&st), vec![Sel::Part(2), Sel::Part(3)]);
        // The first pasted part's anchor (its snap point) went to the place given.
        let a = super::obj_ops::anchor(&s, Sel::Part(2)).unwrap();
        assert!((a.x - 700.0).abs() < 1e-3 && (a.y - 300.0).abs() < 1e-3);
        // Pasting into an empty sheet numbers from 1 again.
        let mut empty = Sheet::default();
        assert!(paste_selection(&mut empty, &mut st, &clip, None));
        assert_eq!(empty.parts[0].designator, "R1");
        assert_eq!(empty.parts[1].designator, "R2");
        assert!(empty.symbols.contains_key("Resistor"));
    }

    #[test]
    fn duplicate_of_a_group_offsets_it_and_is_one_undo_step() {
        let mut s = sheet();
        let mut st = state();
        store(&mut st, vec![Sel::Part(0), Sel::Label(0)], Sel::Label(0));
        assert!(duplicate_selection(&mut s, &mut st));
        assert_eq!(s.parts.len(), 3);
        assert_eq!(s.labels.len(), 2);
        assert_eq!(s.labels[1].pos, [180.0, 190.0]);
        assert_eq!(st.undo.len(), 1);
        assert_eq!(st.multi.len(), 2);
    }

    #[test]
    fn select_all_follows_the_filter() {
        let s = sheet();
        let mut st = state();
        select_all(&s, &mut st);
        // Two parts, their designators and comments, the wire and the label.
        assert_eq!(current(&st).len(), 8);
        st.filter[super::super::obj_kind::SheetKind::Wires.idx()] = false;
        select_all(&s, &mut st);
        assert_eq!(current(&st).len(), 7);
        assert!(!current(&st).contains(&Sel::Wire(0)));
    }

    /// Number of objects of every kind (a sheet symbol counts once, however many entries).
    fn total(s: &Sheet) -> usize {
        s.parts.len()
            + s.wires.len()
            + s.labels.len()
            + s.junctions.len()
            + s.no_ercs.len()
            + s.ports.len()
            + s.off_sheets.len()
            + s.texts.len()
            + s.buses.len()
            + s.bus_entries.len()
            + s.sheet_symbols.len()
            + s.notes.len()
            + s.drawings.len()
    }

    /// A sheet with one object of `kind`, and that object's selection.
    fn sample(kind: &str) -> (Sheet, Sel) {
        let mut s = Sheet::default();
        let sel = match kind {
            "part" => {
                s.parts.push(part(100.0, 100.0, "R1"));
                s.ensure_defs();
                Sel::Part(0)
            }
            "wire" => {
                s.wires.push(Wire {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    net_no: 0,
                    points: vec![[100.0, 100.0], [200.0, 100.0], [200.0, 150.0]],
                });
                Sel::Wire(0)
            }
            "label" => {
                s.labels.push(NetLabel {
                    locked: false,
                    rot: 0,
                    pos: [100.0, 100.0],
                    text: "N1".into(),
                    style: None,
                });
                Sel::Label(0)
            }
            "junction" => {
                s.junctions.push(Junction::at([100.0, 100.0]));
                Sel::Junction(0)
            }
            "no_erc" => {
                s.no_ercs.push(NoErc {
                    color: None,
                    locked: false,
                    suppress: vec![],
                    pos: [100.0, 100.0],
                });
                Sel::NoErc(0)
            }
            "port" => {
                s.ports.push(Port {
                    locked: false,
                    pos: [100.0, 100.0],
                    name: "P".into(),
                    io: PortIo::Input,
                    rot: 0,
                    width: 40.0,
                    style: None,
                });
                Sel::Port(0)
            }
            "off_sheet" => {
                s.off_sheets.push(OffSheet {
                    locked: false,
                    pos: [100.0, 100.0],
                    name: "GND".into(),
                    rot: 0,
                    style: None,
                });
                Sel::OffSheet(0)
            }
            "text" => {
                s.texts.push(SchText {
                    locked: false,
                    pos: [100.0, 100.0],
                    text: "Note here".into(),
                    size: 8.0,
                    rot: 0,
                    style: None,
                });
                Sel::Text(0)
            }
            "bus" => {
                s.buses.push(Bus {
                    color: None,
                    locked: false,
                    width: Default::default(),
                    points: vec![[100.0, 100.0], [300.0, 100.0]],
                });
                Sel::Bus(0)
            }
            "bus_entry" => {
                s.bus_entries.push(BusEntry {
                    locked: false,
                    a: [100.0, 100.0],
                    b: [110.0, 110.0],
                });
                Sel::BusEntry(0)
            }
            "sheet_symbol" | "sheet_entry" => {
                let entry = |name: &str, side: EntrySide, offset: f32| SheetEntry {
                    name: name.into(),
                    side,
                    offset,
                    io: PortIo::Input,
                    len: None,
                };
                s.sheet_symbols.push(SheetSymbol {
                    locked: false,
                    pos: [100.0, 100.0],
                    size: [60.0, 40.0],
                    designator: "U1".into(),
                    child: "Child.SchDoc".into(),
                    entries: vec![entry("A", EntrySide::Left, 10.0), entry("B", EntrySide::Right, 20.0)],
                    colours: Default::default(),
                    link: Default::default(),
                });
                if kind == "sheet_entry" {
                    Sel::SheetEntry(0, 1)
                } else {
                    Sel::SheetSymbol(0)
                }
            }
            "note" => {
                s.notes.push(SchNote {
                    locked: false,
                    collapsed: false,
                    fill: None,
                    border: None,
                    min: [100.0, 100.0],
                    max: [160.0, 140.0],
                    text: "n".into(),
                    style: None,
                });
                Sel::Note(0)
            }
            "drawing_polygon" => {
                // A concave (L-shaped) filled polygon.
                s.drawings.push(SchDrawing::Polygon {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    points: vec![[100.0, 100.0], [200.0, 100.0], [200.0, 120.0], [120.0, 120.0], [120.0, 180.0], [100.0, 180.0]],
                    filled: true,
                });
                Sel::Drawing(0)
            }
            "drawing_line" => {
                s.drawings.push(SchDrawing::Line {
                    color: None,
                    ext: Default::default(),
                    points: vec![[100.0, 100.0], [220.0, 130.0]],
                    width: 1.0,
                });
                Sel::Drawing(0)
            }
            "drawing_rect" => {
                s.drawings.push(SchDrawing::Rect {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    min: [100.0, 100.0],
                    max: [160.0, 120.0],
                    filled: false,
                });
                Sel::Drawing(0)
            }
            other => panic!("no sample for {other}"),
        };
        (s, sel)
    }

    const KINDS: [&str; 16] = [
        "part",
        "wire",
        "label",
        "junction",
        "no_erc",
        "port",
        "off_sheet",
        "text",
        "bus",
        "bus_entry",
        "sheet_symbol",
        "sheet_entry",
        "note",
        "drawing_polygon",
        "drawing_line",
        "drawing_rect",
    ];

    #[test]
    fn copy_paste_round_trip_for_every_kind() {
        let at = pos2(1000.0, 500.0);
        for kind in KINDS {
            let (src, sel) = sample(kind);
            let before = total(&src);
            let mut st = state();
            store(&mut st, vec![sel], sel);

            // Copy from `src`, paste into another sheet at `at`.
            let clip = extract(&src, &current(&st));
            let mut dst = Sheet::default();
            let mut st2 = state();
            assert!(paste_selection(&mut dst, &mut st2, &clip, Some(at)), "{kind}: paste refused");
            assert_eq!(total(&src), before, "{kind}: copy changed the source");
            assert_eq!(total(&dst), 1, "{kind}: one object pasted");
            let new = current(&st2);
            assert_eq!(new.len(), 1, "{kind}: the paste is selected");
            // An entry pastes as its sheet symbol (the entry's own box is inside it).
            let src_obj = if kind == "sheet_entry" { Sel::SheetSymbol(0) } else { sel };
            let a = obj_ops::bbox(&src, src_obj).unwrap();
            let b = obj_ops::bbox(&dst, new[0]).unwrap();
            // The pointer holds the anchor (snap point) of the copied object; one without an anchor keeps its corner.
            let got = obj_ops::anchor(&dst, new[0]).unwrap_or(b.min);
            assert!((got - at).length() < 1e-3, "{kind}: pasted at {got:?}, wanted {at:?}");
            assert!((b.size() - a.size()).length() < 1e-3, "{kind}: size changed");

            // A second paste makes another copy: the clipboard keeps its contents.
            assert!(paste_selection(&mut dst, &mut st2, &clip, Some(pos2(2000.0, 2000.0))), "{kind}: second paste");
            assert_eq!(total(&dst), 2, "{kind}: second copy");

            // Cut: copy, then delete from the source.
            let mut cut = src.clone();
            let mut st3 = state();
            store(&mut st3, vec![sel], sel);
            assert!(crate::sheet::edit::delete_selected(&mut cut, &mut st3), "{kind}: delete");
            if kind == "sheet_entry" {
                assert_eq!(cut.sheet_symbols[0].entries.len(), 1, "{kind}: only the entry goes");
            } else {
                assert_eq!(total(&cut), 0, "{kind}: cut leaves nothing");
            }
        }
    }

    #[test]
    fn copied_sheet_entry_comes_with_its_symbol_and_the_symbol_keeps_all_entries() {
        let (src, _) = sample("sheet_entry");
        let clip = extract(&src, &[Sel::SheetEntry(0, 1)]);
        assert_eq!(clip.sheet_symbols.len(), 1);
        assert_eq!(clip.sheet_symbols[0].entries.len(), 1);
        assert_eq!(clip.sheet_symbols[0].entries[0].name, "B");
        // Two entries of one symbol, copied together: one symbol with both.
        let both = extract(&src, &[Sel::SheetEntry(0, 0), Sel::SheetEntry(0, 1)]);
        assert_eq!(both.sheet_symbols.len(), 1);
        assert_eq!(both.sheet_symbols[0].entries.len(), 2);
        // The symbol together with an entry: the symbol copy keeps all its entries, none doubled.
        let whole = extract(&src, &[Sel::SheetSymbol(0), Sel::SheetEntry(0, 1)]);
        assert_eq!(whole.sheet_symbols.len(), 1);
        assert_eq!(whole.sheet_symbols[0].entries.len(), 2);
    }

    #[test]
    fn pasted_part_takes_its_symbol_into_the_new_sheet() {
        let (src, sel) = sample("part");
        let clip = extract(&src, &[sel]);
        let mut dst = Sheet::default();
        assert!(paste_selection(&mut dst, &mut state(), &clip, None));
        assert!(dst.symbols.contains_key("Resistor"));
        assert_eq!(dst.parts[0].uid, 0, "a paste is a new object");
    }
}

#[cfg(test)]
mod segment_tests {
    use super::*;
    use crate::model::{Junction, NetLabel};
    use crate::sheet::geom_hit::hit;
    use eframe::egui::pos2;

    fn wire(pts: &[(f32, f32)]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: pts.iter().map(|&(x, y)| [x, y]).collect(),
        }
    }

    #[test]
    fn a_click_picks_the_segment_under_the_cursor() {
        let s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])],
            ..Sheet::default()
        };
        assert_eq!(hit(&s, pos2(100.0, 25.0), 2.0, &[true; 12]), Sel::Wire(0));
        assert_eq!(path_segment_at(&s, Sel::Wire(0), pos2(100.0, 25.0), 2.0), Some(1));
        assert_eq!(path_segment_at(&s, Sel::Wire(0), pos2(40.0, 0.5), 2.0), Some(0));
        assert_eq!(path_segment_at(&s, Sel::Wire(0), pos2(40.0, 30.0), 2.0), None, "off the wire");
    }

    #[test]
    fn double_click_takes_the_joined_net_and_not_another() {
        // w0 runs across; w1 is a T on it; w2 continues w0 at its end. w3 is another net.
        let s = Sheet {
            wires: vec![
                wire(&[(0.0, 0.0), (100.0, 0.0)]),
                wire(&[(50.0, -50.0), (50.0, 0.0)]),
                wire(&[(100.0, 0.0), (100.0, 50.0)]),
                wire(&[(0.0, 200.0), (100.0, 200.0)]),
            ],
            ..Sheet::default()
        };
        assert_eq!(net_members(&s, 1), (vec![0, 1, 2], vec![]));
        let mut st = SheetState::new();
        select_net(&s, &mut st, 1);
        assert_eq!(st.multi, vec![Sel::Wire(0), Sel::Wire(1), Sel::Wire(2)]);
        assert_eq!(st.sel, Sel::Wire(1), "the clicked wire is the primary object");
        assert_eq!(st.wire_seg, None);
    }

    #[test]
    fn same_named_labels_join_nets_and_the_labels_are_selected() {
        let mut s = Sheet {
            wires: vec![
                wire(&[(0.0, 0.0), (100.0, 0.0)]),
                wire(&[(100.0, 0.0), (100.0, 50.0)]),
                wire(&[(0.0, 200.0), (100.0, 200.0)]),
                wire(&[(0.0, 300.0), (10.0, 300.0)]),
            ],
            ..Sheet::default()
        };
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [100.0, 50.0],
            text: "VCC".into(),
            style: None,
        });
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, 200.0],
            text: "VCC".into(),
            style: None,
        });
        s.labels.push(NetLabel {
            locked: false,
            rot: 0,
            pos: [0.0, 300.0],
            text: "GND".into(),
            style: None,
        });
        assert_eq!(net_members(&s, 0), (vec![0, 1, 2], vec![0, 1]), "the second VCC label brings its wire in");
        assert_eq!(net_members(&s, 3), (vec![3], vec![2]));
    }

    #[test]
    fn delete_with_a_segment_selected_splits_only_that_wire() {
        let mut s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.0), (20.0, 10.0)])],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        st.sel = Sel::Wire(0);
        st.wire_seg = Some(1);
        assert!(delete_segment_selected(&mut s, &mut st));
        assert_eq!(s.wires.len(), 2);
        assert_eq!(s.wires[0].points, vec![[0.0, 0.0], [10.0, 0.0]]);
        assert_eq!(s.wires[1].points, vec![[20.0, 0.0], [20.0, 10.0]]);
        assert_eq!(st.sel, Sel::None);
        assert_eq!(st.undo.len(), 1, "one undo step");
    }

    #[test]
    fn a_segment_selection_is_dropped_when_it_no_longer_applies() {
        let s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (10.0, 0.0)])],
            junctions: vec![Junction::at([0.0, 0.0])],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        st.sel = Sel::Wire(0);
        st.wire_seg = Some(4);
        sync(&s, &mut st);
        assert_eq!(st.wire_seg, None, "no such segment");
        st.wire_seg = Some(0);
        st.multi = vec![Sel::Wire(0), Sel::Junction(0)];
        sync(&s, &mut st);
        assert_eq!(st.wire_seg, None, "a group selection has no segment");
    }

    #[test]
    fn segment_offset_is_perpendicular_only() {
        let s = Sheet {
            wires: vec![wire(&[(0.0, 0.0), (100.0, 0.0), (100.0, 50.0)])],
            ..Sheet::default()
        };
        assert_eq!(segment_offset(&s, 0, 0, pos2(37.0, 12.0)), Vec2::new(0.0, 12.0), "horizontal moves in y");
        assert_eq!(segment_offset(&s, 0, 1, pos2(90.0, 5.0)), Vec2::new(-10.0, 0.0), "vertical moves in x");
    }
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;
    use crate::sheet::multipart;
    use crate::sheet::part_text::{default_spot, PartTextKind};
    use eframe::egui::pos2;

    fn res(x: f32, y: f32, des: &str) -> Part {
        Part {
            symbol: "Resistor".into(),
            pos: [x, y],
            designator: des.into(),
            value: "10k".into(),
            ..Default::default()
        }
    }

    /// Two resistors, R1 and R3 (the next free number is R4).
    fn two_resistors() -> Sheet {
        let mut s = Sheet {
            parts: vec![res(100.0, 100.0, "R1"), res(300.0, 100.0, "R3")],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    /// A sheet with one placed dual op-amp (parts A and B, one group, designator U1).
    fn dual_sheet() -> (Sheet, Vec<usize>) {
        let def = multipart::test_dual_opamp();
        let mut s = Sheet::default();
        s.symbols.insert(def.name.clone(), def.clone());
        let idx = multipart::place_group(&mut s, &def.name.clone(), &def, [100.0, 100.0], 0, "U1", "", "", &[]);
        (s, idx)
    }

    #[test]
    fn copy_then_paste_numbers_the_copy_next_and_one_undo_step() {
        let mut s = two_resistors();
        let mut st = SheetState::new();
        let clip = extract(&s, &[Sel::Part(0)]);
        let undo = st.undo.len();
        assert!(paste_selection_as(&mut s, &mut st, &clip, Some(pos2(500.0, 300.0)), false));
        assert_eq!(s.parts[2].designator, "R4", "a copy gets the next free number; the original keeps R1");
        assert_eq!(s.parts[0].designator, "R1");
        assert_eq!(st.undo.len(), undo + 1, "one paste is one undo step");
        let a = super::obj_ops::anchor(&s, Sel::Part(2)).unwrap();
        assert!(
            (a.x - 500.0).abs() < 1e-3 && (a.y - 300.0).abs() < 1e-3,
            "the copy's anchor went to the place given"
        );
    }

    #[test]
    fn cut_then_paste_keeps_the_designator() {
        let mut s = two_resistors();
        let mut st = SheetState::new();
        let clip = extract(&s, &[Sel::Part(0)]);
        s.parts.remove(0);
        assert!(paste_selection_as(&mut s, &mut st, &clip, Some(pos2(500.0, 300.0)), true));
        assert_eq!(s.parts.last().unwrap().designator, "R1", "the first paste after a cut keeps R1");
    }

    #[test]
    fn a_cut_part_whose_designator_is_taken_gets_a_new_one() {
        let s = two_resistors();
        let mut st = SheetState::new();
        let clip = extract(&s, &[Sel::Part(0)]);
        let mut other = Sheet {
            parts: vec![res(0.0, 0.0, "R1")],
            ..Sheet::default()
        };
        other.ensure_defs();
        assert!(paste_selection_as(&mut other, &mut st, &clip, None, true));
        assert_eq!(other.parts[1].designator, "R2");
    }

    #[test]
    fn a_copied_group_stays_together_with_a_new_group_and_designator() {
        let (mut s, idx) = dual_sheet();
        let old_group = s.parts[idx[0]].group;
        assert_ne!(old_group, 0);
        let mut st = SheetState::new();
        let set: Vec<Sel> = idx.iter().map(|&i| Sel::Part(i)).collect();
        let clip = extract(&s, &set);
        assert!(paste_selection_as(&mut s, &mut st, &clip, Some(pos2(400.0, 100.0)), false));
        let (a, b) = (s.parts[2].clone(), s.parts[3].clone());
        assert_ne!(a.group, 0);
        assert_ne!(a.group, old_group, "a copy is a new component");
        assert_eq!(a.group, b.group, "both parts stay together");
        assert_ne!(a.designator, s.parts[0].designator, "the copy has its own designator");
        assert_eq!(a.designator, b.designator, "the two parts share it");
        assert_eq!((a.part, b.part), (1, 2));
    }

    #[test]
    fn a_cut_group_keeps_its_group_and_designator() {
        let (mut s, idx) = dual_sheet();
        let old_group = s.parts[idx[0]].group;
        let old_des = s.parts[idx[0]].designator.clone();
        let set: Vec<Sel> = idx.iter().map(|&i| Sel::Part(i)).collect();
        let clip = extract(&s, &set);
        s.parts.clear();
        let mut st = SheetState::new();
        assert!(paste_selection_as(&mut s, &mut st, &clip, Some(pos2(400.0, 100.0)), true));
        assert_eq!(s.parts[0].group, old_group);
        assert_eq!(s.parts[1].group, old_group);
        assert_eq!(s.parts[0].designator, old_des);
    }

    #[test]
    fn part_b_designator_sits_beside_its_own_body() {
        let (s, _) = dual_sheet();
        let a = world_bbox(&s, &s.parts[0]);
        let b = world_bbox(&s, &s.parts[1]);
        assert!(b.min.x >= a.max.x, "part B's box is its own, to the right of part A's");
        let da = default_spot(&s, 0, PartTextKind::Designator).unwrap().at[0] - a.min.x;
        let db = default_spot(&s, 1, PartTextKind::Designator).unwrap().at[0] - b.min.x;
        assert!(
            (da - db).abs() < 1e-3,
            "each part's designator sits at the same place on its body: {da} vs {db}"
        );
        let at = default_spot(&s, 1, PartTextKind::Designator).unwrap().at[0];
        assert!(at >= b.min.x - 1e-3 && at <= b.max.x + 1e-3, "part B's designator is on part B, not at x {at}");
    }
}

#[cfg(test)]
mod filter_tests {
    use super::*;
    use crate::sheet::{Fit, Tool};
    use eframe::egui::pos2;

    fn part(x: f32, y: f32, des: &str) -> Part {
        Part {
            uid: 7,
            symbol: "Resistor".into(),
            pos: [x, y],
            rot: 0,
            designator: des.into(),
            value: "10k".into(),
            ..Default::default()
        }
    }

    /// Two resistors on a horizontal row and a wire between them, all inside one rectangle.
    fn sheet() -> Sheet {
        let mut s = Sheet {
            parts: vec![part(100.0, 100.0, "R1"), part(300.0, 100.0, "R2")],
            wires: vec![Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[150.0, 100.0], [250.0, 100.0]],
            }],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    fn state() -> SheetState {
        let mut st = SheetState::new();
        st.fit = Fit::None;
        st.tool = Tool::Select;
        st
    }

    #[test]
    fn band_with_wires_off_takes_only_the_parts() {
        let s = sheet();
        let mut st = state();
        st.filter[1] = false; // Wires
        let rb = Rubber {
            a: pos2(40.0, 40.0),
            b: pos2(400.0, 160.0),
            base: vec![],
        };
        finish_rubber(&s, &mut st, rb);
        let got = current(&st);
        assert!(got.contains(&Sel::Part(0)) && got.contains(&Sel::Part(1)), "{got:?}");
        assert!(!got.iter().any(|x| matches!(x, Sel::Wire(_))), "{got:?}");
        st.filter[1] = true;
        let rb = Rubber {
            a: pos2(40.0, 40.0),
            b: pos2(400.0, 160.0),
            base: vec![],
        };
        finish_rubber(&s, &mut st, rb);
        assert!(current(&st).contains(&Sel::Wire(0)));
    }

    #[test]
    fn ctrl_a_with_wires_off_has_no_wire_and_a_wire_click_picks_nothing() {
        let s = sheet();
        let mut st = state();
        st.filter[1] = false;
        select_all(&s, &mut st);
        let got = current(&st);
        assert!(got.contains(&Sel::Part(0)) && !got.iter().any(|x| matches!(x, Sel::Wire(_))), "{got:?}");
        assert_eq!(super::super::geom_hit::hit(&s, pos2(200.0, 100.0), 2.0, &st.filter), Sel::None);
    }
}

#[cfg(test)]
mod picture_filter_tests {
    use super::*;

    #[test]
    fn a_schematic_picture_is_a_drawing_object() {
        let mut s = Sheet::default();
        s.drawings.push(SchDrawing::Image {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [48.0, 24.0],
            rot: 0,
            keep_aspect: true,
            px: [48, 24],
            name: String::new(),
            data: String::new(),
            border: false,
        });
        let mut f = [false; 12];
        f[super::super::obj_kind::SheetKind::Drawings.idx()] = true;
        assert!(filter_ok(&s, Sel::Drawing(0), &f), "Drawing Objects lets a picture through");
        f[super::super::obj_kind::SheetKind::Drawings.idx()] = false;
        f[super::super::obj_kind::SheetKind::Other.idx()] = true;
        assert!(!filter_ok(&s, Sel::Drawing(0), &f), "Other does not");
    }
}

#[cfg(test)]
mod band_kind_tests {
    use super::*;
    use crate::model::{SchNote, SchText, Wire};
    use crate::sheet::geom_hit::hits;
    use crate::sheet::panels::FILTERS;
    use crate::sheet::part_text::PartTextKind;
    use eframe::egui::pos2;

    /// Only the chip named `kind` is on in the Properties filter.
    fn only(kind: &str) -> [bool; 12] {
        let i = FILTERS.iter().position(|f| *f == kind).expect("a filter chip");
        let mut f = [false; 12];
        f[i] = true;
        f
    }

    /// A resistor at (100, 100) with a wire through it, a free text and a note, all apart.
    fn sheet() -> Sheet {
        let mut s = Sheet {
            parts: vec![Part {
                uid: 1,
                symbol: "Resistor".into(),
                pos: [100.0, 100.0],
                rot: 0,
                designator: "R1".into(),
                value: "10k".into(),
                ..Default::default()
            }],
            wires: vec![Wire {
                color: None,
                locked: false,
                width: Default::default(),
                net_no: 0,
                points: vec![[60.0, 100.0], [140.0, 100.0]],
            }],
            texts: vec![SchText {
                locked: false,
                pos: [400.0, 60.0],
                text: "TP1".into(),
                size: 10.0,
                rot: 0,
                style: None,
            }],
            notes: vec![SchNote {
                locked: false,
                collapsed: false,
                fill: None,
                border: None,
                min: [400.0, 200.0],
                max: [480.0, 240.0],
                text: "note".into(),
                style: None,
            }],
            ..Sheet::default()
        };
        s.ensure_defs();
        s
    }

    #[test]
    fn with_only_texts_on_ctrl_a_takes_every_text_designator_and_comment() {
        let s = sheet();
        let mut st = SheetState::new();
        st.filter = only("Texts");
        select_all(&s, &mut st);
        let got = current(&st);
        assert!(got.contains(&Sel::Text(0)), "{got:?}");
        assert!(got.contains(&Sel::Note(0)), "{got:?}");
        assert!(got.contains(&Sel::PartText(0, PartTextKind::Designator)), "{got:?}");
        assert!(!got.iter().any(|x| matches!(x, Sel::Part(_) | Sel::Wire(_))), "{got:?}");
    }

    #[test]
    fn with_only_texts_on_a_band_takes_the_texts_designators_and_notes() {
        let s = sheet();
        let f = only("Texts");
        let got = keep_shown(&s, &f, objects_in_rect(&s, pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0), false));
        assert!(got.contains(&Sel::Text(0)), "{got:?}");
        assert!(got.contains(&Sel::Note(0)), "{got:?}");
        assert!(got.contains(&Sel::PartText(0, PartTextKind::Designator)), "{got:?}");
        assert!(!got.iter().any(|x| matches!(x, Sel::Part(_) | Sel::Wire(_))), "{got:?}");
    }

    #[test]
    fn a_designator_and_a_comment_are_texts_under_the_texts_chip_and_the_parameters_chip() {
        let s = sheet();
        let at = part_text::text_rect(&s, 0, PartTextKind::Designator).expect("the designator is shown").center();
        assert_eq!(
            hits(&s, at, 1.0, &only("Texts")).first().copied(),
            Some(Sel::PartText(0, PartTextKind::Designator))
        );
        assert_eq!(
            hits(&s, at, 1.0, &only("Parameters")).first().copied(),
            Some(Sel::PartText(0, PartTextKind::Designator))
        );
        assert!(hits(&s, at, 1.0, &only("Wires")).is_empty(), "no chip of texts: nothing under the text");
    }

    #[test]
    fn a_stack_on_the_sheet_cycles_through_the_part_and_the_wire_below_it() {
        let s = sheet();
        let f = [true; 12];
        // The wire runs through the resistor: the part is the top object, the wire the next one down.
        let got: Vec<Sel> = hits(&s, pos2(100.0, 100.0), 1.0, &f)
            .into_iter()
            .filter(|x| !matches!(x, Sel::PartText(..)))
            .collect();
        assert_eq!(got, vec![Sel::Part(0), Sel::Wire(0)]);
        let mut cycle = None;
        let stack = [Sel::Part(0), Sel::Wire(0)];
        let picks: Vec<Sel> = (0..3)
            .map(|_| crate::util::pick::pick(&mut cycle, pos2(100.0, 100.0), 1.0, &stack, true).expect("a pick").0)
            .collect();
        assert_eq!(picks, vec![Sel::Part(0), Sel::Wire(0), Sel::Part(0)]);
        // Wires off: the part is the only candidate and the cycle has nothing to walk.
        let mut f = [true; 12];
        f[1] = false;
        let got: Vec<Sel> = hits(&s, pos2(100.0, 100.0), 1.0, &f)
            .into_iter()
            .filter(|x| !matches!(x, Sel::PartText(..)))
            .collect();
        assert_eq!(got, vec![Sel::Part(0)]);
    }
}

#[cfg(test)]
mod sheet_entry_band_tests {
    use super::*;
    use crate::model::{EntrySide, PortIo, SheetColours, SheetEntry, SheetLink, SheetSymbol};
    use crate::sheet::panels::FILTERS;
    use eframe::egui::pos2;

    fn sheet() -> Sheet {
        Sheet {
            sheet_symbols: vec![SheetSymbol {
                locked: false,
                pos: [100.0, 100.0],
                size: [60.0, 40.0],
                designator: "U1".into(),
                child: "C.SchDoc".into(),
                entries: vec![
                    SheetEntry {
                        name: "VIN".into(),
                        side: EntrySide::Left,
                        offset: 10.0,
                        io: PortIo::Input,
                        len: None,
                    },
                    SheetEntry {
                        name: "VOUT".into(),
                        side: EntrySide::Right,
                        offset: 10.0,
                        io: PortIo::Output,
                        len: None,
                    },
                ],
                colours: SheetColours::default(),
                link: SheetLink::default(),
            }],
            ..Sheet::default()
        }
    }

    #[test]
    fn with_only_sheet_entries_on_ctrl_a_and_a_band_take_the_entries() {
        let s = sheet();
        let mut only = [false; 12];
        only[FILTERS.iter().position(|f| *f == "Sheet Entries").expect("chip")] = true;
        let mut st = SheetState::new();
        st.filter = only;
        select_all(&s, &mut st);
        assert_eq!(current(&st), vec![Sel::SheetEntry(0, 0), Sel::SheetEntry(0, 1)]);
        let band = keep_shown(&s, &only, objects_in_rect(&s, pos2(-1000.0, -1000.0), pos2(1000.0, 1000.0), false));
        assert_eq!(band, vec![Sel::SheetEntry(0, 0), Sel::SheetEntry(0, 1)]);
    }
}
