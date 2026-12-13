//! The schematic objects as a whole: hit-testing, bounds, moving, deleting, duplicating, rotating,
//! placement with the object tools, and the drawing layers. Each kind lives in its own `obj_*`
//! file; this one dispatches on `Sel` and `ObjTool`.
pub(crate) use super::obj_bounds::bbox;

use super::draw::{dashed_rect, Pass, SchColors};
use super::edit::{next_designator, push_undo};
use super::geom::p2;
use super::obj_bus;
use super::obj_directive;
use super::obj_graphic;
use super::obj_point;
use super::obj_sheet;
use super::part_text;
use super::{finish_wire, ObjTool, Sel, SheetState, Tool, View};
use crate::model::*;
use crate::power_ports;
use crate::route::modes::corner_point;
use crate::route::CornerStyle;
use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Stroke, Vec2};

// Filter slots (see `panels::FILTERS`) for the kinds that have no slot of their own in geom.rs.
const F_BUS: usize = super::obj_kind::SheetKind::Buses.idx();
const F_SHEET: usize = super::obj_kind::SheetKind::SheetSymbols.idx();
const F_ENTRY: usize = super::obj_kind::SheetKind::SheetEntries.idx();
const F_PORT: usize = super::obj_kind::SheetKind::Ports.idx();
const F_TEXT: usize = super::obj_kind::SheetKind::Texts.idx();
const F_PARAM: usize = super::obj_kind::SheetKind::Parameters.idx();
const F_DRAW: usize = super::obj_kind::SheetKind::Drawings.idx();
const F_OTHER: usize = super::obj_kind::SheetKind::Other.idx();

/// Distance a duplicate is offset from its original, in sheet units.
const DUP_OFFSET: f32 = 30.0;

impl ObjTool {
    pub fn name(self) -> &'static str {
        match self {
            ObjTool::NoErc => "Place No ERC",
            ObjTool::ParamSet => "Place Parameter Set",
            ObjTool::DiffPairMark => "Place Differential Pair",
            ObjTool::Port => "Place Port",
            ObjTool::OffSheet => "Place Off Sheet Connector",
            ObjTool::Bus => "Place Bus",
            ObjTool::BusEntry => "Place Bus Entry",
            ObjTool::SheetSymbol => "Place Sheet Symbol",
            ObjTool::SheetEntry => "Place Sheet Entry",
            ObjTool::Text => "Place Text",
            ObjTool::Note => "Place Note",
            ObjTool::Line => "Place Line",
            ObjTool::Rect => "Place Rectangle",
            ObjTool::Polygon => "Place Polygon",
            ObjTool::Ellipse => "Place Ellipse",
            ObjTool::Arc => "Place Arc",
            ObjTool::FullCircle => "Place Full Circle",
            ObjTool::EllArc => "Place Elliptical Arc",
            ObjTool::RoundRect => "Place Round Rectangle",
            ObjTool::Bezier => "Place Bezier",
            ObjTool::Picture => "Place Graphic",
        }
    }

    #[cfg(test)]
    pub fn hint(self) -> &'static str {
        match self {
            ObjTool::NoErc => "Click to place. Esc stops.",
            ObjTool::ParamSet | ObjTool::DiffPairMark => "Click on a wire to attach it to that wire's net. Space rotates. Esc stops.",
            ObjTool::Port | ObjTool::OffSheet | ObjTool::Text => "Click to place. Space rotates. Esc stops.",
            ObjTool::Bus | ObjTool::Line | ObjTool::Polygon => "Click to add corners. Double-click, right-click or Esc finishes.",
            ObjTool::BusEntry => "Click on a bus, then a second point for the 45 degree entry. Esc stops.",
            ObjTool::SheetSymbol | ObjTool::Note | ObjTool::Rect => "Click the first corner, then the opposite corner.",
            ObjTool::SheetEntry => "Click on an edge of a sheet symbol to add an entry. Esc stops.",
            ObjTool::Ellipse => "Click the centre, then a point that sets the radii.",
            ObjTool::Arc => "Click the centre, then the start point, then the end point.",
            ObjTool::FullCircle => "Click the centre, then a point on the circle.",
            ObjTool::EllArc => "Click the centre, the X radius, the Y radius, then the start and end points.",
            ObjTool::RoundRect => "Click the first corner, then the opposite corner. Space turns it. Esc stops.",
            ObjTool::Bezier => "Click the end points and the two control points of each curve. Double-click, right-click or Esc finishes.",
            ObjTool::Picture => "Click to choose a picture, then click two corners. Space turns it. Esc stops.",
        }
    }
}

/// One click with an object tool.
pub(super) struct Click {
    /// Snapped point under the pointer.
    pub p: Pos2,
    /// Unsnapped pointer position, for hitting edges.
    pub raw: Pos2,
    pub grid: f32,
    /// Distance within which an edge or bus counts as hit.
    pub reach: f32,
    /// Rotation to place with (quarter turns).
    pub rot: u8,
}

// ---------------------------------------------------------------- hit-testing

/// The objects drawn over the wires, in pick order: sheet symbols and their entries, ports, texts,
/// junctions, bus entries and buses. Checked before the wires.
pub(super) fn hits_front(sheet: &Sheet, w: Pos2, tol: f32, f: &[bool; 12]) -> Vec<Sel> {
    let mut out = vec![];
    for (si, s) in sheet.sheet_symbols.iter().enumerate().rev() {
        if f[F_ENTRY] {
            if let Some(e) = obj_sheet::entry_hit(s, w, tol) {
                out.push(Sel::SheetEntry(si, e));
            }
        }
        if f[F_SHEET] && obj_sheet::body_hit(s, w, tol) {
            out.push(Sel::SheetSymbol(si));
        }
    }
    if f[F_PORT] {
        out.extend(
            sheet
                .ports
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_point::boxed(w, obj_point::port_bbox_at(x, super::port_io::connected_far(sheet, x)), tol))
                .map(|(i, _)| Sel::Port(i)),
        );
        out.extend(
            sheet
                .off_sheets
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_point::boxed(w, obj_point::off_sheet_bbox(x), tol))
                .map(|(i, _)| Sel::OffSheet(i)),
        );
    }
    if f[F_TEXT] {
        out.extend(
            sheet
                .texts
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_point::boxed(w, obj_point::text_rect(x), tol))
                .map(|(i, _)| Sel::Text(i)),
        );
    }
    if f[F_OTHER] {
        out.extend(
            sheet
                .junctions
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_point::near(w, p2(x.pos), tol))
                .map(|(i, _)| Sel::Junction(i)),
        );
        out.extend(
            sheet
                .no_ercs
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_point::near(w, p2(x.pos), tol))
                .map(|(i, _)| Sel::NoErc(i)),
        );
        out.extend(
            sheet
                .diff_marks
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_directive::hit(obj_directive::diff_mark_bbox(x), w, tol))
                .map(|(i, _)| Sel::DiffPairMark(i)),
        );
    }
    if f[F_PARAM] {
        out.extend(
            sheet
                .param_sets
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, x)| obj_directive::hit(obj_directive::param_set_bbox(x), w, tol))
                .map(|(i, _)| Sel::ParamSet(i)),
        );
    }
    if f[F_BUS] {
        out.extend(
            sheet
                .bus_entries
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, e)| obj_bus::entry_hit(e, w, tol))
                .map(|(i, _)| Sel::BusEntry(i)),
        );
        out.extend(
            sheet
                .buses
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, b)| obj_bus::bus_hit(b, w, tol))
                .map(|(i, _)| Sel::Bus(i)),
        );
    }
    out
}

/// The notes and drawings under `w`, in pick order: behind the wires, so checked after them.
pub(super) fn hits_back(sheet: &Sheet, w: Pos2, tol: f32, f: &[bool; 12]) -> Vec<Sel> {
    let mut out = vec![];
    if f[F_TEXT] {
        out.extend(
            sheet
                .notes
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, n)| obj_point::boxed(w, obj_graphic::note_rect(n), tol))
                .map(|(i, _)| Sel::Note(i)),
        );
    }
    if f[F_DRAW] {
        out.extend(
            sheet
                .drawings
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, d)| obj_graphic::drawing_hit(d, w, tol))
                .map(|(i, _)| Sel::Drawing(i)),
        );
    }
    out
}

// ---------------------------------------------------------------- bounds, moving, removing

/// The point that follows the pointer when the object is dragged. None when it cannot be dragged.
pub(super) fn anchor(sheet: &Sheet, sel: Sel) -> Option<Pos2> {
    Some(match sel {
        Sel::Part(i) => p2(sheet.parts.get(i)?.pos),
        Sel::Label(i) => p2(sheet.labels.get(i)?.pos),
        Sel::Junction(i) => p2(sheet.junctions.get(i)?.pos),
        Sel::NoErc(i) => p2(sheet.no_ercs.get(i)?.pos),
        Sel::ParamSet(i) => p2(sheet.param_sets.get(i)?.pos),
        Sel::DiffPairMark(i) => p2(sheet.diff_marks.get(i)?.pos),
        Sel::Port(i) => p2(sheet.ports.get(i)?.pos),
        Sel::OffSheet(i) => p2(sheet.off_sheets.get(i)?.pos),
        Sel::Text(i) => p2(sheet.texts.get(i)?.pos),
        Sel::PartText(i, k) => part_text::anchor(sheet, i, k)?,
        Sel::Bus(i) => p2(*sheet.buses.get(i)?.points.first()?),
        Sel::BusEntry(i) => p2(sheet.bus_entries.get(i)?.a),
        Sel::SheetSymbol(i) => p2(sheet.sheet_symbols.get(i)?.pos),
        Sel::Note(i) => p2(sheet.notes.get(i)?.min),
        Sel::Drawing(i) => *obj_graphic::world_points(sheet.drawings.get(i)?).first()?,
        Sel::Wire(_) | Sel::SheetEntry(..) | Sel::None => return None,
    })
}

fn nudge(q: &mut [f32; 2], by: Vec2) {
    q[0] += by.x;
    q[1] += by.y;
}

/// Moves the object by `by`. Wires and sheet entries do not move this way.
#[cfg(test)]
pub(super) fn translate(sheet: &mut Sheet, sel: Sel, by: Vec2) {
    match sel {
        Sel::Part(i) => {
            if let Some(x) = sheet.parts.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::Label(i) => {
            if let Some(x) = sheet.labels.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::Junction(i) => {
            if let Some(x) = sheet.junctions.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::NoErc(i) => {
            if let Some(x) = sheet.no_ercs.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::ParamSet(i) => {
            if let Some(x) = sheet.param_sets.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::DiffPairMark(i) => {
            if let Some(x) = sheet.diff_marks.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::Port(i) => {
            if let Some(x) = sheet.ports.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::OffSheet(i) => {
            if let Some(x) = sheet.off_sheets.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::Text(i) => {
            if let Some(x) = sheet.texts.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::PartText(i, k) => part_text::nudge(sheet, i, k, by),
        Sel::Bus(i) => {
            if let Some(x) = sheet.buses.get_mut(i) {
                x.points.iter_mut().for_each(|q| nudge(q, by));
            }
        }
        Sel::BusEntry(i) => {
            if let Some(x) = sheet.bus_entries.get_mut(i) {
                nudge(&mut x.a, by);
                nudge(&mut x.b, by);
            }
        }
        Sel::SheetSymbol(i) => {
            if let Some(x) = sheet.sheet_symbols.get_mut(i) {
                nudge(&mut x.pos, by);
            }
        }
        Sel::Note(i) => {
            if let Some(x) = sheet.notes.get_mut(i) {
                nudge(&mut x.min, by);
                nudge(&mut x.max, by);
            }
        }
        Sel::Drawing(i) => {
            if let Some(x) = sheet.drawings.get_mut(i) {
                obj_graphic::translate_drawing(x, by);
            }
        }
        Sel::Wire(i) => {
            if let Some(x) = sheet.wires.get_mut(i) {
                x.points.iter_mut().for_each(|q| nudge(q, by));
            }
        }
        Sel::SheetEntry(..) | Sel::None => {}
    }
}

fn take<T>(v: &mut Vec<T>, i: usize) {
    if i < v.len() {
        v.remove(i);
    }
}

/// Removes the selected object (any kind). Returns false when nothing is there.
pub(super) fn remove(sheet: &mut Sheet, sel: Sel) -> bool {
    if bbox(sheet, sel).is_none() {
        return false;
    }
    match sel {
        Sel::Part(i) => take(&mut sheet.parts, i),
        Sel::Wire(i) => take(&mut sheet.wires, i),
        Sel::Label(i) => take(&mut sheet.labels, i),
        Sel::Junction(i) => take(&mut sheet.junctions, i),
        Sel::NoErc(i) => take(&mut sheet.no_ercs, i),
        Sel::ParamSet(i) => take(&mut sheet.param_sets, i),
        Sel::DiffPairMark(i) => take(&mut sheet.diff_marks, i),
        Sel::Port(i) => take(&mut sheet.ports, i),
        Sel::OffSheet(i) => take(&mut sheet.off_sheets, i),
        Sel::Text(i) => take(&mut sheet.texts, i),
        // Deleting a designator or a comment hides it (the part stays).
        Sel::PartText(i, k) => {
            if let Some(p) = sheet.parts.get_mut(i) {
                match k {
                    part_text::PartTextKind::Designator => p.hide_designator = true,
                    part_text::PartTextKind::Comment => p.hide_comment = true,
                }
            }
        }
        Sel::Bus(i) => take(&mut sheet.buses, i),
        Sel::BusEntry(i) => take(&mut sheet.bus_entries, i),
        Sel::SheetSymbol(i) => take(&mut sheet.sheet_symbols, i),
        Sel::SheetEntry(s, e) => {
            if let Some(sy) = sheet.sheet_symbols.get_mut(s) {
                take(&mut sy.entries, e);
            }
        }
        Sel::Note(i) => take(&mut sheet.notes, i),
        Sel::Drawing(i) => take(&mut sheet.drawings, i),
        Sel::None => {}
    }
    true
}

/// Pushes a copy of element `i` (shifted by `shift`) and returns its index.
fn copy_of<T: Clone>(v: &mut Vec<T>, i: usize, shift: impl FnOnce(&mut T)) -> Option<usize> {
    let mut x = v.get(i)?.clone();
    shift(&mut x);
    v.push(x);
    Some(v.len() - 1)
}

/// Duplicates the selected object of the kinds handled here (parts and labels are copied by the
/// caller). The copy is offset and selected; one undo step.
pub(super) fn duplicate(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let sel = st.sel;
    if bbox(sheet, sel).is_none() || matches!(sel, Sel::Part(_) | Sel::Label(_) | Sel::Wire(_) | Sel::SheetEntry(..)) {
        return false;
    }
    let d = vec2(DUP_OFFSET, DUP_OFFSET);
    push_undo(sheet, st);
    let new = match sel {
        Sel::Junction(i) => copy_of(&mut sheet.junctions, i, |x| nudge(&mut x.pos, d)).map(Sel::Junction),
        Sel::NoErc(i) => copy_of(&mut sheet.no_ercs, i, |x| nudge(&mut x.pos, d)).map(Sel::NoErc),
        Sel::ParamSet(i) => copy_of(&mut sheet.param_sets, i, |x| nudge(&mut x.pos, d)).map(Sel::ParamSet),
        Sel::DiffPairMark(i) => copy_of(&mut sheet.diff_marks, i, |x| nudge(&mut x.pos, d)).map(Sel::DiffPairMark),
        Sel::Port(i) => copy_of(&mut sheet.ports, i, |x| nudge(&mut x.pos, d)).map(Sel::Port),
        Sel::OffSheet(i) => copy_of(&mut sheet.off_sheets, i, |x| nudge(&mut x.pos, d)).map(Sel::OffSheet),
        Sel::Text(i) => copy_of(&mut sheet.texts, i, |x| nudge(&mut x.pos, d)).map(Sel::Text),
        Sel::Bus(i) => copy_of(&mut sheet.buses, i, |x| x.points.iter_mut().for_each(|q| nudge(q, d))).map(Sel::Bus),
        Sel::BusEntry(i) => copy_of(&mut sheet.bus_entries, i, |x| {
            nudge(&mut x.a, d);
            nudge(&mut x.b, d);
        })
        .map(Sel::BusEntry),
        Sel::SheetSymbol(i) => {
            let des = next_designator(sheet.sheet_symbols.iter().map(|s| s.designator.as_str()), "U");
            copy_of(&mut sheet.sheet_symbols, i, |x| {
                nudge(&mut x.pos, d);
                x.designator = des;
            })
            .map(Sel::SheetSymbol)
        }
        Sel::Note(i) => copy_of(&mut sheet.notes, i, |x| {
            nudge(&mut x.min, d);
            nudge(&mut x.max, d);
        })
        .map(Sel::Note),
        Sel::Drawing(i) => copy_of(&mut sheet.drawings, i, |x| obj_graphic::translate_drawing(x, d)).map(Sel::Drawing),
        _ => None,
    };
    match new {
        Some(s) => {
            st.sel = s;
            true
        }
        None => {
            st.undo.pop();
            false
        }
    }
}

/// Turns the selected port, off-sheet connector, text or part text a quarter turn counter-clockwise (about its
/// anchor). One undo step.
pub(super) fn rotate(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    // A sheet entry turns round its block's centre (it moves to the next edge); see `selection::turn_entry`.
    if let Sel::SheetEntry(si, ei) = st.sel {
        if sheet.sheet_symbols.get(si).is_some_and(|s| s.entries.get(ei).is_some()) {
            push_undo(sheet, st);
            return super::selection::turn_entry(sheet, si, ei);
        }
        return false;
    }
    // A round rectangle or a picture turns about the centre of its box.
    if let Sel::Drawing(i) = st.sel {
        if sheet
            .drawings
            .get(i)
            .is_some_and(|d| matches!(d, SchDrawing::RoundRect { .. } | SchDrawing::Image { .. }))
        {
            push_undo(sheet, st);
            return sheet.drawings[i].turn();
        }
        return false;
    }
    if bbox(sheet, st.sel).is_none()
        || !matches!(
            st.sel,
            Sel::Port(_) | Sel::OffSheet(_) | Sel::Text(_) | Sel::Label(_) | Sel::PartText(..) | Sel::ParamSet(_) | Sel::DiffPairMark(_)
        )
    {
        return false;
    }
    push_undo(sheet, st);
    let rot: &mut u8 = match st.sel {
        Sel::Port(i) => &mut sheet.ports[i].rot,
        Sel::OffSheet(i) => &mut sheet.off_sheets[i].rot,
        Sel::Text(i) => &mut sheet.texts[i].rot,
        // A net label turns about its connection point (the point stays on the wire).
        Sel::Label(i) => &mut sheet.labels[i].rot,
        Sel::PartText(i, k) => {
            super::part_text::turn_text(sheet, i, k, 3);
            return true;
        }
        Sel::ParamSet(i) => &mut sheet.param_sets[i].rot,
        Sel::DiffPairMark(i) => &mut sheet.diff_marks[i].rot,
        _ => return false,
    };
    *rot = turn_ccw_rot(*rot);
    true
}

// ---------------------------------------------------------------- placement

/// Places a point object: one undo step, the new object selected.
fn place(sheet: &mut Sheet, st: &mut SheetState, add: impl FnOnce(&mut Sheet) -> Sel) -> bool {
    push_undo(sheet, st);
    st.sel = add(sheet);
    true
}

/// The corner a wire or bus takes from `last` to `p`: the L corner, horizontal first, or vertical first
/// when `flipped` (Space). None when the two points share an x or a y.
pub(super) fn orth_corner(last: Pos2, p: Pos2, flipped: bool) -> Option<Pos2> {
    corner_point([last.x as f64, last.y as f64], [p.x as f64, p.y as f64], CornerStyle::Orthogonal90, flipped).map(|c| pos2(c[0] as f32, c[1] as f32))
}

/// What a click does to a polyline being drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PathStep {
    /// A corner was added (or the click was ignored).
    Added,
    /// The click repeats the last corner (the second click of a double-click): the line ends there.
    Finish,
    /// The click is on the first corner of a line of three or more corners: it closes into a polygon.
    Close,
}

/// The corner between the last corner `last` and the click `p` of a polyline tool: buses turn at right angles like
/// wires; a line follows its corner mode (`SheetState::line_corners`, Space flips it); a polygon goes anywhere.
fn path_corner(st: &SheetState, k: ObjTool, last: Pos2, p: Pos2) -> Option<Pos2> {
    match k {
        ObjTool::Bus => orth_corner(last, p, st.corner_flip),
        ObjTool::Line => crate::app::draw_cmds::line_corner(last, p, st.line_corners, st.corner_flip),
        _ => None,
    }
}

/// Adds a corner to a polyline being drawn (`PathStep`). A click on the first corner of a line closes it: the corner
/// mode's corner is added on the way there, and the first corner is not repeated.
fn path_point(st: &mut SheetState, p: Pos2, k: ObjTool) -> PathStep {
    let Some(last) = st.wire.last().copied() else {
        st.wire.push(p);
        return PathStep::Added;
    };
    if last == p {
        return PathStep::Finish;
    }
    let corner = path_corner(st, k, last, p);
    if k == ObjTool::Line && st.wire.first() == Some(&p) {
        // Closing needs three corners in all; a click back on the first of two points is ignored.
        if st.wire.len() + usize::from(corner.is_some()) < 3 {
            return PathStep::Added;
        }
        st.wire.extend(corner);
        return PathStep::Close;
    }
    st.wire.extend(corner);
    st.wire.push(p);
    PathStep::Added
}

/// Backspace (or Delete) while a polyline, wire or Bezier is being drawn: takes its last corner back. True when a
/// corner was taken (the key then deletes nothing).
pub(super) fn take_back_corner(st: &mut SheetState) -> bool {
    let drawing = matches!(
        st.tool,
        Tool::Wire | Tool::Obj(ObjTool::Bus | ObjTool::Line | ObjTool::Polygon | ObjTool::Bezier)
    );
    if !drawing || st.wire.is_empty() {
        return false;
    }
    st.wire.pop();
    true
}

/// Closes the line in progress into an unfilled polygon (one undo step, selected). Its look can be filled in
/// Properties.
fn close_line(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    let pts: Vec<[f32; 2]> = st.wire.iter().map(|q| [q.x, q.y]).collect();
    st.wire.clear();
    if pts.len() < 3 {
        return false;
    }
    place(sheet, st, |s| {
        s.drawings.push(SchDrawing::Polygon {
            color: None,
            ext: Default::default(),
            width: 1.0,
            points: pts,
            filled: false,
        });
        Sel::Drawing(s.drawings.len() - 1)
    })
}

/// Finishes the polyline or two-click shape in progress (double-click, right-click or Esc). A
/// polyline with enough corners is kept as one undo step; anything else is dropped.
pub(super) fn finish_path(sheet: &mut Sheet, st: &mut SheetState, changed: &mut bool) {
    match st.tool {
        Tool::Wire => finish_wire(sheet, st, changed),
        Tool::Obj(k @ (ObjTool::Bus | ObjTool::Line | ObjTool::Polygon)) => {
            let need = if k == ObjTool::Polygon { 3 } else { 2 };
            if st.wire.len() >= need {
                let pts: Vec<[f32; 2]> = st.wire.iter().map(|q| [q.x, q.y]).collect();
                push_undo(sheet, st);
                st.sel = match k {
                    ObjTool::Bus => {
                        sheet.buses.push(Bus {
                            color: None,
                            locked: false,
                            width: Default::default(),
                            points: pts,
                        });
                        Sel::Bus(sheet.buses.len() - 1)
                    }
                    ObjTool::Line => {
                        sheet.drawings.push(SchDrawing::Line {
                            color: None,
                            ext: Default::default(),
                            points: pts,
                            width: 1.0,
                        });
                        Sel::Drawing(sheet.drawings.len() - 1)
                    }
                    _ => {
                        sheet.drawings.push(SchDrawing::Polygon {
                            color: None,
                            ext: Default::default(),
                            width: 1.0,
                            points: pts,
                            filled: false,
                        });
                        Sel::Drawing(sheet.drawings.len() - 1)
                    }
                };
                *changed = true;
            }
            st.wire.clear();
        }
        // A Bezier chain keeps its complete segments; a trailing control point or end point is dropped.
        Tool::Obj(ObjTool::Bezier) => {
            let n = bezier_len(st.wire.len());
            if n >= 4 {
                let pts: Vec<[f32; 2]> = st.wire[..n].iter().map(|q| [q.x, q.y]).collect();
                push_undo(sheet, st);
                sheet.drawings.push(SchDrawing::Bezier {
                    ext: Default::default(),
                    points: pts,
                    width: 1.0,
                    color: None,
                });
                st.sel = Sel::Drawing(sheet.drawings.len() - 1);
                *changed = true;
            }
            st.wire.clear();
        }
        _ => st.wire.clear(),
    }
}

/// Two-click shapes: the first click stores the corner, the second completes the box. Returns the
/// normalised corners when the shape is complete.
fn two_corners(st: &mut SheetState, p: Pos2) -> Option<(Pos2, Pos2)> {
    match st.wire.first().copied() {
        None => {
            st.wire.push(p);
            None
        }
        Some(a) => {
            st.wire.clear();
            (a != p).then(|| (pos2(a.x.min(p.x), a.y.min(p.y)), pos2(a.x.max(p.x), a.y.max(p.y))))
        }
    }
}

/// The parametric angle (degrees) of point `p` on the ellipse of centre `c` and radii `r`.
pub(crate) fn ell_angle(p: Pos2, c: Pos2, r: [f32; 2]) -> f32 {
    ((p.y - c.y) / r[1]).atan2((p.x - c.x) / r[0]).to_degrees()
}

/// A round rectangle from two opposite corners, its corner radius a fifth of the shorter side (at most 10 units),
/// turned `rot` quarter turns about its centre.
fn round_rect_from(a: Pos2, b: Pos2, rot: u8) -> SchDrawing {
    let (min, max) = (pos2(a.x.min(b.x), a.y.min(b.y)), pos2(a.x.max(b.x), a.y.max(b.y)));
    let r = ((max.x - min.x).min(max.y - min.y) * 0.2).min(10.0);
    let mut d = SchDrawing::RoundRect {
        ext: Default::default(),
        min: [min.x, min.y],
        max: [max.x, max.y],
        rx: r,
        ry: r,
        filled: false,
        width: 1.0,
        color: None,
    };
    for _ in 0..rot % 4 {
        d.turn();
    }
    d
}

/// Handles one click with an object tool. Returns true when the sheet changed.
pub(super) fn click(sheet: &mut Sheet, st: &mut SheetState, k: ObjTool, c: Click) -> bool {
    let p = c.p;
    let at = [p.x, p.y];
    match k {
        ObjTool::NoErc => place(sheet, st, |s| {
            s.no_ercs.push(NoErc {
                color: None,
                locked: false,
                suppress: vec![],
                pos: at,
            });
            Sel::NoErc(s.no_ercs.len() - 1)
        }),
        // The stem point goes onto the wire under the pointer when there is one (the directive then belongs to
        // that wire's net); otherwise it stays on the grid point and the netlist warns that it is on no net.
        ObjTool::ParamSet => {
            let stem = obj_directive::snap_to_wires(sheet, c.raw, obj_directive::SNAP).map_or(at, |q| [q.x, q.y]);
            place(sheet, st, |s| {
                s.param_sets.push(ParamSet {
                    locked: false,
                    pos: stem,
                    rot: c.rot,
                    class: String::new(),
                });
                Sel::ParamSet(s.param_sets.len() - 1)
            })
        }
        ObjTool::DiffPairMark => {
            let stem = obj_directive::snap_to_wires(sheet, c.raw, obj_directive::SNAP).map_or(at, |q| [q.x, q.y]);
            place(sheet, st, |s| {
                s.diff_marks.push(DiffPairMark {
                    locked: false,
                    pos: stem,
                    rot: c.rot,
                });
                Sel::DiffPairMark(s.diff_marks.len() - 1)
            })
        }
        ObjTool::Port => place(sheet, st, |s| {
            let name = format!("NET{}", s.ports.len() + 1);
            // A new port is as long as its name, rounded up to a grid step.
            let width = super::flag::snap_up(super::flag::flag_len(&name, super::flag::PORT_TEXT), s.grid);
            s.ports.push(Port {
                locked: false,
                pos: at,
                name,
                io: PortIo::Unspecified,
                rot: c.rot,
                width,
                style: None,
            });
            Sel::Port(s.ports.len() - 1)
        }),
        ObjTool::OffSheet => place(sheet, st, |s| {
            let name = format!("NET{}", s.off_sheets.len() + 1);
            s.off_sheets.push(OffSheet {
                locked: false,
                pos: at,
                name,
                rot: c.rot,
                style: None,
            });
            Sel::OffSheet(s.off_sheets.len() - 1)
        }),
        ObjTool::Text => place(sheet, st, |s| {
            s.texts.push(SchText {
                locked: false,
                pos: at,
                text: "Text".into(),
                size: 8.0,
                rot: c.rot,
                style: None,
            });
            Sel::Text(s.texts.len() - 1)
        }),
        ObjTool::Bus | ObjTool::Line | ObjTool::Polygon => match path_point(st, p, k) {
            PathStep::Added => false,
            PathStep::Close => close_line(sheet, st),
            PathStep::Finish => {
                let mut changed = false;
                finish_path(sheet, st, &mut changed);
                changed
            }
        },
        ObjTool::BusEntry => {
            // First click: a point on a bus. Second click: the entry runs from there at 45 degrees
            // towards the second point, one grid step long.
            match st.wire.first().copied() {
                None => {
                    if let Some(q) = obj_bus::nearest_on_bus(sheet, c.raw, c.reach) {
                        st.wire.push(q);
                    }
                    false
                }
                Some(a) => {
                    st.wire.clear();
                    let sx = if p.x < a.x { -1.0 } else { 1.0 };
                    let sy = if p.y < a.y { -1.0 } else { 1.0 };
                    let b = a + vec2(sx, sy) * c.grid;
                    place(sheet, st, |s| {
                        s.bus_entries.push(BusEntry {
                            locked: false,
                            a: [a.x, a.y],
                            b: [b.x, b.y],
                        });
                        Sel::BusEntry(s.bus_entries.len() - 1)
                    })
                }
            }
        }
        ObjTool::SheetSymbol => match two_corners(st, p) {
            Some((min, max)) => {
                // Drawn unlinked: the Component Sheet window then links it to a document (`pick_child`), and
                // its entries come from that document's ports. Cancel takes the block away again.
                let placed = place(sheet, st, |s| {
                    let designator = next_designator(s.sheet_symbols.iter().map(|x| x.designator.as_str()), "U");
                    s.sheet_symbols.push(SheetSymbol {
                        locked: false,
                        pos: [min.x, min.y],
                        size: [max.x - min.x, max.y - min.y],
                        designator,
                        child: String::new(),
                        entries: vec![],
                        colours: SheetColours::default(),
                        link: Default::default(),
                    });
                    Sel::SheetSymbol(s.sheet_symbols.len() - 1)
                });
                if let Sel::SheetSymbol(i) = st.sel {
                    st.pick_child = Some(i);
                }
                placed
            }
            None => false,
        },
        ObjTool::Note => match two_corners(st, p) {
            Some((min, max)) => place(sheet, st, |s| {
                s.notes.push(SchNote {
                    locked: false,
                    collapsed: false,
                    fill: None,
                    border: None,
                    min: [min.x, min.y],
                    max: [max.x, max.y],
                    text: "Note".into(),
                    style: None,
                });
                Sel::Note(s.notes.len() - 1)
            }),
            None => false,
        },
        ObjTool::Rect => match two_corners(st, p) {
            Some((min, max)) => place(sheet, st, |s| {
                s.drawings.push(SchDrawing::Rect {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    min: [min.x, min.y],
                    max: [max.x, max.y],
                    filled: false,
                });
                Sel::Drawing(s.drawings.len() - 1)
            }),
            None => false,
        },
        ObjTool::Ellipse => match st.wire.first().copied() {
            None => {
                st.wire.push(p);
                false
            }
            Some(o) => {
                st.wire.clear();
                let r = [(p.x - o.x).abs(), (p.y - o.y).abs()];
                if r[0] > 0.0 && r[1] > 0.0 {
                    place(sheet, st, |s| {
                        s.drawings.push(SchDrawing::Ellipse {
                            color: None,
                            ext: Default::default(),
                            width: 1.0,
                            c: [o.x, o.y],
                            r,
                            filled: false,
                        });
                        Sel::Drawing(s.drawings.len() - 1)
                    })
                } else {
                    false
                }
            }
        },
        ObjTool::Arc => {
            if st.wire.len() < 2 {
                st.wire.push(p);
                return false;
            }
            let (o, s) = (st.wire[0], st.wire[1]);
            st.wire.clear();
            let r = o.distance(s);
            if r <= 0.0 {
                return false;
            }
            let start = (s.y - o.y).atan2(s.x - o.x).to_degrees();
            let sweep = ((p.y - o.y).atan2(p.x - o.x).to_degrees() - start).rem_euclid(360.0);
            place(sheet, st, |sh| {
                sh.drawings.push(SchDrawing::Arc {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    c: [o.x, o.y],
                    r,
                    start_deg: start,
                    end_deg: start + sweep,
                });
                Sel::Drawing(sh.drawings.len() - 1)
            })
        }
        ObjTool::FullCircle => match st.wire.first().copied() {
            None => {
                st.wire.push(p);
                false
            }
            Some(o) => {
                st.wire.clear();
                let r = o.distance(p);
                r > 0.0
                    && place(sheet, st, |s| {
                        s.drawings.push(SchDrawing::Circle {
                            ext: Default::default(),
                            c: [o.x, o.y],
                            r,
                            filled: false,
                            width: 1.0,
                            color: None,
                        });
                        Sel::Drawing(s.drawings.len() - 1)
                    })
            }
        },
        ObjTool::EllArc => {
            // Centre, X radius point, Y radius point, start point, then the end point. The radii come from the
            // offsets of the second and third points; the angles are parametric (on the ellipse).
            let len = st.wire.len();
            if len < 4 {
                let ok = match len {
                    1 => p.x != st.wire[0].x,
                    2 => p.y != st.wire[0].y,
                    _ => true,
                };
                if ok {
                    st.wire.push(p);
                }
                return false;
            }
            let (o, xr, yr, s) = (st.wire[0], st.wire[1], st.wire[2], st.wire[3]);
            st.wire.clear();
            let r = [(xr.x - o.x).abs(), (yr.y - o.y).abs()];
            let start = ell_angle(s, o, r);
            let end = start + (ell_angle(p, o, r) - start).rem_euclid(360.0);
            place(sheet, st, |sh| {
                sh.drawings.push(SchDrawing::EllArc {
                    ext: Default::default(),
                    c: [o.x, o.y],
                    r,
                    start_deg: start,
                    end_deg: end,
                    width: 1.0,
                    color: None,
                });
                Sel::Drawing(sh.drawings.len() - 1)
            })
        }
        ObjTool::RoundRect => match st.wire.first().copied() {
            None => {
                st.wire.push(p);
                false
            }
            Some(a) => {
                st.wire.clear();
                a != p
                    && place(sheet, st, |s| {
                        s.drawings.push(round_rect_from(a, p, c.rot));
                        Sel::Drawing(s.drawings.len() - 1)
                    })
            }
        },
        ObjTool::Bezier => {
            // A click on the last point (double-click, or the same spot twice) finishes the chain.
            if st.wire.last() == Some(&p) {
                let mut changed = false;
                finish_path(sheet, st, &mut changed);
                return changed;
            }
            st.wire.push(p);
            false
        }
        ObjTool::Picture => {
            // The first click chooses the picture (a cancelled dialog changes nothing); the next two place it.
            if st.picture.is_none() {
                if let Some(Ok(pic)) = obj_graphic::pick_picture() {
                    st.picture = Some(pic);
                }
                return false;
            }
            let Some(pic) = st.picture.clone() else { return false };
            match st.wire.first().copied() {
                None => {
                    st.wire.push(p);
                    false
                }
                Some(a) => {
                    st.wire.clear();
                    // A second click on the first one places the picture at its native size (300 dpi).
                    let b = if a.distance(p) < 1e-3 {
                        obj_graphic::native_corner(a, pic.px, c.rot)
                    } else {
                        p
                    };
                    let (min, max) = obj_graphic::picture_box(a, b, pic.px, true, c.rot);
                    place(sheet, st, |s| {
                        s.drawings.push(SchDrawing::Image {
                            ext: Default::default(),
                            min: [min.x, min.y],
                            max: [max.x, max.y],
                            rot: c.rot % 4,
                            keep_aspect: true,
                            px: pic.px,
                            name: pic.name.clone(),
                            data: pic.data.clone(),
                            border: false,
                        });
                        Sel::Drawing(s.drawings.len() - 1)
                    })
                }
            }
        }
        ObjTool::SheetEntry => {
            // The nearest edge of a sheet symbol under the pointer; the entry sits on the snapped
            // offset along it.
            let best = sheet
                .sheet_symbols
                .iter()
                .enumerate()
                .filter_map(|(i, s)| obj_sheet::edge_at(s, c.raw, c.reach).map(|(side, d, off)| (d, i, side, off)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, si, side, off)) = best else { return false };
            let r = obj_sheet::sym_rect(&sheet.sheet_symbols[si]);
            let len = if matches!(side, EntrySide::Left | EntrySide::Right) {
                r.height()
            } else {
                r.width()
            };
            let offset = ((off / c.grid).round() * c.grid).clamp(0.0, len);
            let taken = sheet.sheet_symbols[si]
                .entries
                .iter()
                .any(|e| e.side == side && (e.offset - offset).abs() < 0.5);
            if taken {
                return false;
            }
            place(sheet, st, |s| {
                let sy = &mut s.sheet_symbols[si];
                let name = format!("NET{}", sy.entries.len() + 1);
                sy.entries.push(SheetEntry {
                    name,
                    side,
                    offset,
                    io: PortIo::Unspecified,
                    len: None,
                });
                Sel::SheetEntry(si, sy.entries.len() - 1)
            })
        }
    }
}

/// Shows what the next click would place: the polyline or box in progress, up to the pointer.
pub(super) fn draw_ghost(pt: &Painter, v: &View, st: &SheetState, hover: Option<Pos2>, col: Color32, grid: f32) {
    let Tool::Obj(k) = st.tool else { return };
    let Some(p) = hover else { return };
    let stroke = Stroke::new(v.zoom.clamp(1.0, 4.0), col);
    let line = |pts: Vec<Pos2>| {
        pt.add(eframe::egui::Shape::line(pts.iter().map(|q| v.to_screen(*q)).collect(), stroke));
    };
    match k {
        ObjTool::Bus | ObjTool::Line | ObjTool::Polygon => {
            if st.wire.is_empty() {
                return;
            }
            let mut pts = st.wire.clone();
            let last = *pts.last().unwrap();
            pts.extend(path_corner(st, k, last, p));
            pts.push(p);
            line(pts);
            // On the first corner of a line that can close: a ring says a click closes it.
            if k == ObjTool::Line && st.wire.len() >= 2 && st.wire.first() == Some(&p) {
                pt.circle_stroke(v.to_screen(p), 6.0, stroke);
            }
        }
        ObjTool::Rect | ObjTool::Note | ObjTool::SheetSymbol => {
            if let Some(a) = st.wire.first().copied() {
                let r = Rect::from_two_pos(a, p);
                line(vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()]);
            }
        }
        ObjTool::Ellipse => {
            if let Some(o) = st.wire.first().copied() {
                let r = [(p.x - o.x).abs(), (p.y - o.y).abs()];
                let d = SchDrawing::Ellipse {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    c: [o.x, o.y],
                    r,
                    filled: false,
                };
                obj_graphic::draw_drawing(pt, v, &d, col);
            }
        }
        ObjTool::Arc => match st.wire.len() {
            1 => line(vec![st.wire[0], p]),
            2 => {
                let (o, s) = (st.wire[0], st.wire[1]);
                let start = (s.y - o.y).atan2(s.x - o.x).to_degrees();
                let sweep = ((p.y - o.y).atan2(p.x - o.x).to_degrees() - start).rem_euclid(360.0);
                let d = SchDrawing::Arc {
                    color: None,
                    ext: Default::default(),
                    width: 1.0,
                    c: [o.x, o.y],
                    r: o.distance(s),
                    start_deg: start,
                    end_deg: start + sweep,
                };
                obj_graphic::draw_drawing(pt, v, &d, col);
            }
            _ => {}
        },
        ObjTool::BusEntry => {
            if let Some(a) = st.wire.first().copied() {
                let sx = if p.x < a.x { -1.0 } else { 1.0 };
                let sy = if p.y < a.y { -1.0 } else { 1.0 };
                line(vec![a, a + vec2(sx, sy) * grid]);
            }
        }
        ObjTool::FullCircle => {
            if let Some(o) = st.wire.first().copied() {
                let d = SchDrawing::Circle {
                    ext: Default::default(),
                    c: [o.x, o.y],
                    r: o.distance(p),
                    filled: false,
                    width: 1.0,
                    color: None,
                };
                obj_graphic::draw_drawing(pt, v, &d, col);
            }
        }
        ObjTool::EllArc => {
            // Guides while the points come in: the centre to the pointer, then the ellipse with the radii set so
            // far, then the arc from the start point to the pointer.
            let w = &st.wire;
            match w.len() {
                0 => {}
                1 => line(vec![w[0], p]),
                2 => {
                    let r = [(w[1].x - w[0].x).abs(), (p.y - w[0].y).abs()];
                    let d = SchDrawing::Ellipse {
                        color: None,
                        ext: Default::default(),
                        width: 1.0,
                        c: [w[0].x, w[0].y],
                        r,
                        filled: false,
                    };
                    obj_graphic::draw_drawing(pt, v, &d, col);
                }
                3 => {
                    let r = [(w[1].x - w[0].x).abs(), (w[2].y - w[0].y).abs()];
                    let d = SchDrawing::Ellipse {
                        color: None,
                        ext: Default::default(),
                        width: 1.0,
                        c: [w[0].x, w[0].y],
                        r,
                        filled: false,
                    };
                    obj_graphic::draw_drawing(pt, v, &d, col);
                }
                _ => {
                    let (o, r) = (w[0], [(w[1].x - w[0].x).abs(), (w[2].y - w[0].y).abs()]);
                    let start = ell_angle(w[3], o, r);
                    let end = start + (ell_angle(p, o, r) - start).rem_euclid(360.0);
                    let d = SchDrawing::EllArc {
                        ext: Default::default(),
                        c: [o.x, o.y],
                        r,
                        start_deg: start,
                        end_deg: end,
                        width: 1.0,
                        color: None,
                    };
                    obj_graphic::draw_drawing(pt, v, &d, col);
                }
            }
        }
        ObjTool::RoundRect => {
            if let Some(a) = st.wire.first().copied() {
                obj_graphic::draw_drawing(pt, v, &round_rect_from(a, p, st.rot), col);
            }
        }
        ObjTool::Bezier => {
            // The curve so far, its control polygon, and the pointer as the next point.
            if st.wire.is_empty() {
                return;
            }
            let mut pts = st.wire.clone();
            pts.push(p);
            let done: Vec<[f32; 2]> = pts.iter().map(|q| [q.x, q.y]).collect();
            let curve = bezier_samples(&done);
            if curve.len() > 1 {
                line(curve.into_iter().map(|q| pos2(q[0], q[1])).collect());
            }
            line(pts);
        }
        ObjTool::Picture => {
            if let (Some(pic), Some(a)) = (st.picture.as_ref(), st.wire.first().copied()) {
                let (min, max) = obj_graphic::picture_box(a, p, pic.px, true, st.rot);
                line(vec![min, pos2(max.x, min.y), max, pos2(min.x, max.y), min]);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- drawing

/// The objects of this module in one pass over the sheet (`Pass`). Fill: note boxes, drawing fills,
/// sheet-symbol and port bodies. Line: notes, drawings, buses, entries, sheet symbols, ports, off-sheet
/// connectors, No-ERC marks and junctions. Text: notes, sheet-symbol and port names, free texts.
/// `inline` is the field open over a name (if any): the name of its object is not drawn in the Text pass.
pub(super) fn draw_pass(pt: &Painter, v: &View, sheet: &Sheet, c: &SchColors, pass: Pass, inline: Option<&super::inline_name::InlineName>) {
    for n in &sheet.notes {
        obj_graphic::draw_note(pt, v, n, c, &sheet.param_scope, pass);
    }
    for d in &sheet.drawings {
        obj_graphic::draw_drawing_pass(pt, v, d, c.border, pass);
    }
    if pass == Pass::Line {
        for b in &sheet.buses {
            obj_bus::draw_bus(pt, v, b, c);
        }
        for e in &sheet.bus_entries {
            obj_bus::draw_entry(pt, v, e, c);
        }
    }
    for s in &sheet.sheet_symbols {
        obj_sheet::draw_sheet_symbol(pt, v, s, c, sheet.grid, pass);
    }
    for (i, p) in sheet.ports.iter().enumerate() {
        // The name of a port under the inline field is left out of the Text pass.
        if pass == Pass::Text && super::inline_name::hides_name(inline, Sel::Port(i)) {
            continue;
        }
        obj_point::draw_port(pt, v, p, super::port_io::connected_far(sheet, p), pass);
    }
    for o in &sheet.off_sheets {
        obj_point::draw_off_sheet(pt, v, o, c, pass);
    }
    for t in &sheet.texts {
        obj_point::draw_text(pt, v, t, c, &sheet.param_scope, pass);
    }
    // The directives are drawn from their effective definitions (the user's edit, else the built-in drawing).
    let (ps, dp, ne) = (
        power_ports::directive_def(power_ports::PARAM_SET),
        power_ports::directive_def(power_ports::DIFF_PAIR),
        power_ports::directive_def(power_ports::NO_ERC),
    );
    for d in &sheet.param_sets {
        obj_directive::draw_param_set(pt, v, d, &ps, c, pass);
    }
    for m in &sheet.diff_marks {
        obj_directive::draw_diff_mark(pt, v, m, &dp, c, pass);
    }
    if pass == Pass::Line {
        for n in &sheet.no_ercs {
            obj_point::draw_no_erc(pt, v, n, &ne, c);
        }
        for j in &sheet.junctions {
            obj_point::draw_junction(pt, v, j, c);
        }
    }
}

/// Dashed outline of a selected object of the kinds in this module.
pub(super) fn draw_selection(pt: &Painter, v: &View, sheet: &Sheet, sel: Sel, stroke: Stroke) {
    if let Some(bb) = bbox(sheet, sel) {
        dashed_rect(pt, v, bb.expand(3.0), stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::geom_hit::hit;
    use eframe::egui::pos2;

    const ALL: [bool; 12] = [true; 12];

    /// One of every object, spread out so the hit points do not overlap.
    fn full_sheet() -> Sheet {
        let mut s = Sheet::default();
        s.junctions.push(Junction::at([10.0, 10.0]));
        s.no_ercs.push(NoErc {
            color: None,
            locked: false,
            suppress: vec![],
            pos: [30.0, 10.0],
        });
        s.ports.push(Port {
            locked: false,
            pos: [50.0, 10.0],
            name: "IN".into(),
            io: PortIo::Input,
            rot: 0,
            width: 40.0,
            style: None,
        });
        s.off_sheets.push(OffSheet {
            locked: false,
            pos: [10.0, 40.0],
            name: "SIG".into(),
            rot: 0,
            style: None,
        });
        s.texts.push(SchText {
            locked: false,
            pos: [60.0, 40.0],
            text: "Hello".into(),
            size: 8.0,
            rot: 0,
            style: None,
        });
        s.buses.push(Bus {
            color: None,
            locked: false,
            width: Default::default(),
            points: vec![[10.0, 80.0], [100.0, 80.0]],
        });
        s.bus_entries.push(BusEntry {
            locked: false,
            a: [40.0, 80.0],
            b: [50.0, 90.0],
        });
        s.sheet_symbols.push(SheetSymbol {
            locked: false,
            pos: [150.0, 20.0],
            size: [60.0, 40.0],
            designator: "U1".into(),
            child: "Power.SchDoc".into(),
            entries: vec![SheetEntry {
                name: "VIN".into(),
                side: EntrySide::Left,
                offset: 10.0,
                io: PortIo::Input,
                len: None,
            }],
            colours: Default::default(),
            link: Default::default(),
        });
        s.notes.push(SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [150.0, 100.0],
            max: [200.0, 130.0],
            text: "Check this".into(),
            style: None,
        });
        s.drawings.push(SchDrawing::Rect {
            color: None,
            ext: Default::default(),
            width: 1.0,
            min: [10.0, 150.0],
            max: [60.0, 180.0],
            filled: false,
        });
        s
    }

    fn sel_at(sheet: &Sheet, w: Pos2) -> Sel {
        hit(sheet, w, 2.0, &ALL)
    }

    #[test]
    fn an_entry_and_its_flag_win_over_the_sheet_symbol_they_sit_on() {
        let s = full_sheet();
        // The connection point of VIN is on the left edge at (150, 30); its flag runs into the block.
        let first = |w: Pos2| crate::sheet::geom_hit::hits(&s, w, 2.0, &ALL).first().copied();
        assert_eq!(first(pos2(150.0, 30.0)), Some(Sel::SheetEntry(0, 0)), "the connection point");
        assert_eq!(first(pos2(156.0, 30.0)), Some(Sel::SheetEntry(0, 0)), "the flag inside the block");
        assert!(
            crate::sheet::geom_hit::hits(&s, pos2(156.0, 30.0), 2.0, &ALL).contains(&Sel::SheetSymbol(0)),
            "the block is still under it"
        );
        assert_eq!(first(pos2(180.0, 40.0)), Some(Sel::SheetSymbol(0)), "the empty body of the block");
        assert_eq!(first(pos2(150.0, 36.0)), Some(Sel::SheetSymbol(0)), "the edge away from the entry");
    }

    #[test]
    fn the_outline_of_an_entry_is_its_whole_flag_and_name() {
        let s = full_sheet();
        let sy = &s.sheet_symbols[0];
        let b = bbox(&s, Sel::SheetEntry(0, 0)).unwrap();
        assert!(b.contains(pos2(150.0, 30.0)), "the connection point on the border");
        assert!(b.contains(obj_sheet::entry_inner_end(sy, &sy.entries[0])), "the inner end");
        assert!(b.contains(obj_sheet::entry_text_rect(sy, &sy.entries[0]).center()), "the name");
        assert!(b.width() > 6.0 * 2.0, "the flag, not the 6 x 6 hotspot: {b:?}");
    }

    #[test]
    fn every_object_is_hit_at_its_anchor() {
        let s = full_sheet();
        assert_eq!(sel_at(&s, pos2(10.0, 10.0)), Sel::Junction(0));
        assert_eq!(sel_at(&s, pos2(30.0, 10.0)), Sel::NoErc(0));
        assert_eq!(sel_at(&s, pos2(55.0, 10.0)), Sel::Port(0));
        assert_eq!(sel_at(&s, pos2(20.0, 40.0)), Sel::OffSheet(0));
        assert_eq!(sel_at(&s, pos2(62.0, 39.0)), Sel::Text(0));
        assert_eq!(sel_at(&s, pos2(70.0, 80.0)), Sel::Bus(0));
        assert_eq!(sel_at(&s, pos2(45.0, 85.0)), Sel::BusEntry(0));
        assert_eq!(sel_at(&s, pos2(180.0, 40.0)), Sel::SheetSymbol(0));
        assert_eq!(sel_at(&s, pos2(150.0, 20.0 + 10.0)), Sel::SheetEntry(0, 0));
        assert_eq!(sel_at(&s, pos2(175.0, 115.0)), Sel::Note(0));
        assert_eq!(sel_at(&s, pos2(35.0, 150.0)), Sel::Drawing(0));
        assert_eq!(sel_at(&s, pos2(400.0, 400.0)), Sel::None);
    }

    #[test]
    fn filters_switch_kinds_off() {
        let s = full_sheet();
        let mut f = ALL;
        f[F_BUS] = false;
        assert_eq!(hit(&s, pos2(70.0, 80.0), 2.0, &f), Sel::None);
    }

    #[test]
    fn bounds_and_anchor_exist_for_every_kind() {
        let s = full_sheet();
        for sel in [
            Sel::Junction(0),
            Sel::NoErc(0),
            Sel::Port(0),
            Sel::OffSheet(0),
            Sel::Text(0),
            Sel::Bus(0),
            Sel::BusEntry(0),
            Sel::SheetSymbol(0),
            Sel::SheetEntry(0, 0),
            Sel::Note(0),
            Sel::Drawing(0),
        ] {
            assert!(bbox(&s, sel).is_some(), "{sel:?} has bounds");
        }
        assert!(bbox(&s, Sel::Port(3)).is_none());
        assert!(anchor(&s, Sel::SheetEntry(0, 0)).is_none());
    }

    #[test]
    fn translate_moves_the_object() {
        let mut s = full_sheet();
        translate(&mut s, Sel::Bus(0), vec2(5.0, -5.0));
        assert_eq!(s.buses[0].points[0], [15.0, 75.0]);
        translate(&mut s, Sel::SheetSymbol(0), vec2(10.0, 0.0));
        assert_eq!(s.sheet_symbols[0].pos, [160.0, 20.0]);
    }

    #[test]
    fn delete_removes_each_kind() {
        let mut s = full_sheet();
        for sel in [
            Sel::Junction(0),
            Sel::Port(0),
            Sel::Bus(0),
            Sel::SheetEntry(0, 0),
            Sel::Note(0),
            Sel::Drawing(0),
        ] {
            assert!(remove(&mut s, sel));
        }
        assert!(s.junctions.is_empty() && s.ports.is_empty() && s.buses.is_empty());
        assert!(s.sheet_symbols[0].entries.is_empty());
        assert!(!remove(&mut s, Sel::Port(0)), "nothing left to delete");
    }

    #[test]
    fn duplicate_copies_and_offsets_and_is_one_undo_step() {
        let mut s = full_sheet();
        let mut st = SheetState::new();
        st.sel = Sel::Port(0);
        assert!(duplicate(&mut s, &mut st));
        assert_eq!(s.ports.len(), 2);
        assert_eq!(s.ports[1].pos, [80.0, 40.0]);
        assert_eq!(st.sel, Sel::Port(1));
        assert_eq!(st.undo.len(), 1);
        st.sel = Sel::SheetSymbol(0);
        assert!(duplicate(&mut s, &mut st));
        assert_eq!(s.sheet_symbols[1].designator, "U2");
        st.sel = Sel::SheetEntry(0, 0);
        assert!(!duplicate(&mut s, &mut st), "entries are not duplicated alone");
        assert_eq!(st.undo.len(), 2, "a refused duplicate leaves no undo step");
    }

    #[test]
    fn rotate_turns_ports_and_texts_only() {
        let mut s = full_sheet();
        let mut st = SheetState::new();
        st.sel = Sel::Port(0);
        assert!(rotate(&mut s, &mut st));
        assert_eq!(s.ports[0].rot, 3, "one Space turns a port counter-clockwise");
        st.sel = Sel::Junction(0);
        assert!(!rotate(&mut s, &mut st));
    }

    #[test]
    fn no_erc_click_places_one_undo_step() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        assert!(click_at(&mut s, &mut st, ObjTool::NoErc, pos2(20.0, 30.0)));
        assert_eq!(
            s.no_ercs,
            vec![NoErc {
                color: None,
                locked: false,
                suppress: vec![],
                pos: [20.0, 30.0]
            }]
        );
        assert_eq!(st.sel, Sel::NoErc(0));
        assert_eq!(st.undo.len(), 1);
    }

    fn click_at(s: &mut Sheet, st: &mut SheetState, k: ObjTool, p: Pos2) -> bool {
        click(
            s,
            st,
            k,
            Click {
                p,
                raw: p,
                grid: 10.0,
                reach: 3.0,
                rot: 0,
            },
        )
    }

    #[test]
    fn bus_is_drawn_with_corners_and_finished_by_repeating_the_last_point() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        st.set_tool(Tool::Obj(ObjTool::Bus));
        click_at(&mut s, &mut st, ObjTool::Bus, pos2(0.0, 0.0));
        click_at(&mut s, &mut st, ObjTool::Bus, pos2(50.0, 30.0));
        assert!(s.buses.is_empty(), "still drawing");
        // Clicking the last corner again finishes the bus.
        assert!(click_at(&mut s, &mut st, ObjTool::Bus, pos2(50.0, 30.0)));
        assert_eq!(s.buses[0].points, vec![[0.0, 0.0], [50.0, 0.0], [50.0, 30.0]]);
        assert_eq!(st.sel, Sel::Bus(0));
    }

    #[test]
    fn sheet_symbol_is_two_corners_and_gets_a_designator() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        click_at(&mut s, &mut st, ObjTool::SheetSymbol, pos2(100.0, 50.0));
        assert!(s.sheet_symbols.is_empty());
        assert!(click_at(&mut s, &mut st, ObjTool::SheetSymbol, pos2(60.0, 80.0)));
        let sy = &s.sheet_symbols[0];
        assert_eq!(sy.pos, [60.0, 50.0]);
        assert_eq!(sy.size, [40.0, 30.0]);
        assert_eq!(sy.designator, "U1");
    }

    #[test]
    fn sheet_entry_click_on_an_edge_adds_an_entry_on_that_side() {
        let mut s = Sheet {
            sheet_symbols: vec![SheetSymbol {
                locked: false,
                pos: [100.0, 100.0],
                size: [60.0, 40.0],
                designator: "U1".into(),
                child: "C.SchDoc".into(),
                entries: vec![],
                colours: Default::default(),
                link: Default::default(),
            }],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        // Right edge (x = 160), 30 units down from the top: snapped to the grid.
        let p = pos2(161.0, 131.0);
        let c = Click {
            p: pos2(160.0, 130.0),
            raw: p,
            grid: 10.0,
            reach: 3.0,
            rot: 0,
        };
        assert!(click(&mut s, &mut st, ObjTool::SheetEntry, c));
        let e = &s.sheet_symbols[0].entries[0];
        assert_eq!(e.side, EntrySide::Right);
        assert_eq!(e.offset, 30.0);
        assert_eq!(obj_sheet::entry_pos(&s.sheet_symbols[0], e), pos2(160.0, 130.0));
        assert_eq!(st.sel, Sel::SheetEntry(0, 0));
        // A click away from every edge adds nothing.
        let far = Click {
            p: pos2(120.0, 120.0),
            raw: pos2(120.0, 120.0),
            grid: 10.0,
            reach: 3.0,
            rot: 0,
        };
        assert!(!click(&mut s, &mut st, ObjTool::SheetEntry, far));
    }

    #[test]
    fn bus_entry_starts_on_the_bus_and_runs_at_45_degrees() {
        let mut s = Sheet {
            buses: vec![Bus {
                color: None,
                locked: false,
                width: Default::default(),
                points: vec![[0.0, 0.0], [100.0, 0.0]],
            }],
            ..Sheet::default()
        };
        let mut st = SheetState::new();
        // Off the bus: nothing is started.
        click_at(&mut s, &mut st, ObjTool::BusEntry, pos2(40.0, 30.0));
        assert!(st.wire.is_empty());
        click_at(&mut s, &mut st, ObjTool::BusEntry, pos2(41.0, 1.0));
        assert_eq!(st.wire, vec![pos2(41.0, 0.0)]);
        assert!(click_at(&mut s, &mut st, ObjTool::BusEntry, pos2(60.0, 20.0)));
        assert_eq!(s.bus_entries[0].a, [41.0, 0.0]);
        assert_eq!(s.bus_entries[0].b, [51.0, 10.0]);
    }

    #[test]
    fn ellipse_and_arc_take_their_clicks() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        click_at(&mut s, &mut st, ObjTool::Ellipse, pos2(0.0, 0.0));
        assert!(click_at(&mut s, &mut st, ObjTool::Ellipse, pos2(30.0, 20.0)));
        assert!(matches!(s.drawings[0], SchDrawing::Ellipse { r: [30.0, 20.0], .. }));
        click_at(&mut s, &mut st, ObjTool::Arc, pos2(0.0, 0.0));
        click_at(&mut s, &mut st, ObjTool::Arc, pos2(10.0, 0.0));
        assert!(click_at(&mut s, &mut st, ObjTool::Arc, pos2(0.0, 10.0)));
        let SchDrawing::Arc { r, start_deg, end_deg, .. } = s.drawings[1] else {
            panic!("arc")
        };
        assert_eq!(r, 10.0);
        assert_eq!(start_deg, 0.0);
        assert!((end_deg - 90.0).abs() < 1e-3);
    }

    #[test]
    fn full_sheet_survives_a_serde_round_trip() {
        let s = full_sheet();
        let json = serde_json::to_string(&s).expect("sheet serialises");
        let back: Sheet = serde_json::from_str(&json).expect("sheet reads back");
        assert_eq!(serde_json::to_string(&back).unwrap(), json);
        assert_eq!(back.sheet_symbols[0].entries.len(), 1);
        assert_eq!(back.drawings.len(), 1);
        assert_eq!(back.bus_entries[0].b, [50.0, 90.0]);
    }

    #[test]
    fn every_tool_has_a_name_and_hint() {
        let all = [
            ObjTool::NoErc,
            ObjTool::Port,
            ObjTool::OffSheet,
            ObjTool::Bus,
            ObjTool::BusEntry,
            ObjTool::SheetSymbol,
            ObjTool::SheetEntry,
            ObjTool::Text,
            ObjTool::Note,
            ObjTool::Line,
            ObjTool::Rect,
            ObjTool::Polygon,
            ObjTool::Ellipse,
            ObjTool::Arc,
            ObjTool::FullCircle,
            ObjTool::EllArc,
            ObjTool::RoundRect,
            ObjTool::Bezier,
            ObjTool::Picture,
        ];
        for k in all {
            assert!(k.name().starts_with("Place "));
            assert!(!k.hint().is_empty());
        }
    }

    fn only_drawing(s: &Sheet) -> SchDrawing {
        assert_eq!(s.drawings.len(), 1, "one drawing placed");
        s.drawings[0].clone()
    }

    #[test]
    fn full_circle_is_centre_then_a_point_on_it() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        st.set_tool(Tool::Obj(ObjTool::FullCircle));
        assert!(!click_at(&mut s, &mut st, ObjTool::FullCircle, pos2(0.0, 0.0)));
        assert!(click_at(&mut s, &mut st, ObjTool::FullCircle, pos2(30.0, 40.0)));
        assert_eq!(
            only_drawing(&s),
            SchDrawing::Circle {
                ext: Default::default(),
                c: [0.0, 0.0],
                r: 50.0,
                filled: false,
                width: 1.0,
                color: None
            }
        );
        assert_eq!(st.undo.len(), 1);
    }

    #[test]
    fn elliptical_arc_takes_centre_radii_then_start_and_end() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        click_at(&mut s, &mut st, ObjTool::EllArc, pos2(0.0, 0.0));
        click_at(&mut s, &mut st, ObjTool::EllArc, pos2(20.0, 5.0));
        click_at(&mut s, &mut st, ObjTool::EllArc, pos2(3.0, 10.0));
        click_at(&mut s, &mut st, ObjTool::EllArc, pos2(0.0, 10.0));
        assert!(click_at(&mut s, &mut st, ObjTool::EllArc, pos2(-20.0, 0.0)));
        let SchDrawing::EllArc { c, r, start_deg, end_deg, .. } = only_drawing(&s) else {
            panic!("an elliptical arc")
        };
        assert_eq!(c, [0.0, 0.0]);
        assert_eq!(r, [20.0, 10.0], "the radii are the offsets of the X and Y points");
        assert!((start_deg - 90.0).abs() < 1e-3, "{start_deg}");
        assert!((end_deg - 180.0).abs() < 1e-3, "{end_deg}");
    }

    #[test]
    fn round_rectangle_is_two_corners_with_a_default_radius() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        click_at(&mut s, &mut st, ObjTool::RoundRect, pos2(40.0, 20.0));
        assert!(click_at(&mut s, &mut st, ObjTool::RoundRect, pos2(0.0, 0.0)));
        // The shorter side is 20; a fifth of it.
        assert_eq!(
            only_drawing(&s),
            SchDrawing::RoundRect {
                ext: Default::default(),
                min: [0.0, 0.0],
                max: [40.0, 20.0],
                rx: 4.0,
                ry: 4.0,
                filled: false,
                width: 1.0,
                color: None
            }
        );
    }

    #[test]
    fn bezier_takes_four_points_then_finishes_on_a_repeated_point() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        st.set_tool(Tool::Obj(ObjTool::Bezier));
        for p in [pos2(0.0, 0.0), pos2(10.0, 30.0), pos2(20.0, 30.0)] {
            assert!(!click_at(&mut s, &mut st, ObjTool::Bezier, p));
        }
        // The fourth point ends the first curve; a second click on it (a double-click) finishes the chain.
        assert!(!click_at(&mut s, &mut st, ObjTool::Bezier, pos2(30.0, 0.0)));
        assert!(s.drawings.is_empty(), "still drawing");
        assert!(click_at(&mut s, &mut st, ObjTool::Bezier, pos2(30.0, 0.0)));
        assert_eq!(
            only_drawing(&s),
            SchDrawing::Bezier {
                ext: Default::default(),
                points: vec![[0.0, 0.0], [10.0, 30.0], [20.0, 30.0], [30.0, 0.0]],
                width: 1.0,
                color: None
            }
        );
    }

    #[test]
    fn bezier_finished_early_keeps_only_complete_segments() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        st.set_tool(Tool::Obj(ObjTool::Bezier));
        for p in [
            pos2(0.0, 0.0),
            pos2(10.0, 30.0),
            pos2(20.0, 30.0),
            pos2(30.0, 0.0),
            pos2(40.0, 30.0),
            pos2(50.0, 30.0),
        ] {
            click_at(&mut s, &mut st, ObjTool::Bezier, p);
        }
        // Right-click (or Esc) finishes; the two trailing points do not make a segment.
        let mut changed = false;
        finish_path(&mut s, &mut st, &mut changed);
        assert!(changed);
        let SchDrawing::Bezier { points, .. } = only_drawing(&s) else {
            panic!("a bezier")
        };
        assert_eq!(points.len(), 4);
        // A chain with less than one curve is dropped.
        click_at(&mut s, &mut st, ObjTool::Bezier, pos2(0.0, 0.0));
        finish_path(&mut s, &mut st, &mut changed);
        assert_eq!(s.drawings.len(), 1);
    }

    #[test]
    fn graphic_places_the_chosen_picture_between_two_corners() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        st.picture = Some(super::super::obj_graphic::demo_logo());
        click_at(&mut s, &mut st, ObjTool::Picture, pos2(0.0, 0.0));
        assert!(click_at(&mut s, &mut st, ObjTool::Picture, pos2(30.0, 10.0)));
        let SchDrawing::Image {
            min,
            max,
            keep_aspect,
            px,
            name,
            rot,
            ..
        } = only_drawing(&s)
        else {
            panic!("a picture")
        };
        // 48 x 24 pixels: the second corner sets the width and the height follows at the picture's shape.
        assert_eq!((min, max), ([0.0, 0.0], [30.0, 15.0]));
        assert!(keep_aspect);
        assert_eq!((px, name.as_str(), rot), ([48, 24], "logo.png", 0));
    }

    #[test]
    fn space_turns_a_round_rectangle_being_placed_and_a_selected_picture() {
        let mut s = Sheet::default();
        let mut st = SheetState::new();
        // Turned while placing: the box is taller than wide.
        let turned = Click {
            p: pos2(0.0, 0.0),
            raw: pos2(0.0, 0.0),
            grid: 10.0,
            reach: 3.0,
            rot: 1,
        };
        click(&mut s, &mut st, ObjTool::RoundRect, turned);
        let end = Click {
            p: pos2(40.0, 20.0),
            raw: pos2(40.0, 20.0),
            grid: 10.0,
            reach: 3.0,
            rot: 1,
        };
        assert!(click(&mut s, &mut st, ObjTool::RoundRect, end));
        let SchDrawing::RoundRect { min, max, .. } = only_drawing(&s) else {
            panic!("a round rectangle")
        };
        assert_eq!((min, max), ([10.0, -10.0], [30.0, 30.0]));
        // Selected: Space turns it about its centre (one undo step more).
        st.sel = Sel::Drawing(0);
        let undo = st.undo.len();
        assert!(rotate(&mut s, &mut st));
        assert_eq!(st.undo.len(), undo + 1);
        let SchDrawing::RoundRect { min, max, .. } = only_drawing(&s) else { panic!() };
        assert_eq!((min, max), ([0.0, 0.0], [40.0, 20.0]));
    }
}

#[cfg(test)]
mod corner_tests {
    use super::*;

    #[test]
    fn a_wire_corner_goes_horizontal_first_or_vertical_first_by_the_space_toggle() {
        let (a, b) = (pos2(0.0, 0.0), pos2(30.0, 20.0));
        assert_eq!(orth_corner(a, b, false), Some(pos2(30.0, 0.0)), "horizontal first");
        assert_eq!(orth_corner(a, b, true), Some(pos2(0.0, 20.0)), "vertical first");
        assert_eq!(orth_corner(a, pos2(30.0, 0.0), true), None, "one line needs no corner");
    }
}
