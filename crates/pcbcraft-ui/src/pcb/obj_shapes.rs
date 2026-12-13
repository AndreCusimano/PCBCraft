//! Board notes and graphic shapes (format 28): drawing, hit tests, placement tools, Properties rows and the
//! MCP calls for them. The geometry (outlines, bounding boxes, moves, turns) is in `model::objects` so the
//! outputs share it; the notes are drawn here only and never reach an output (see `output::gerber`).
//! The shared board code calls in from `obj_graphics`, `selection` and `mod`.

use super::edit::push_undo;
use super::origin;
use super::poly::{point_in_polygon, triangulate};
use super::text_style::{colour_of, font_of};
use super::{PView, PcbSel, PcbState, PcbTool};
use crate::canvas::note_resize;
use crate::lod;
use crate::model::objects::rotate_pt;
use crate::model::*;
use crate::sheet::{p2, seg_dist};
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{self, pos2, vec2, Align, Color32, Mesh, Painter, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui};
use serde_json::{json, Value};

/// Default stroke width of a new graphic shape, mm.
pub const SHAPE_W_MM: f32 = 0.2;
/// Default text height of a note, mm.
const NOTE_TEXT_MM: f32 = 1.5;
/// Colours of a note: pale yellow like a schematic note, with an amber edge.
const NOTE_FILL: Color32 = Color32::from_rgb(0xff, 0xff, 0xc0);
const NOTE_EDGE: Color32 = Color32::from_rgb(0xc9, 0x93, 0x1a);

/// The placement tools of the graphic shapes. Each places a `BoardShapeKind` with the click sequence of the
/// schematic tool of the same name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)] // off-bar shape tools (MCP and old habits); their placement code stays
pub enum ShapeTool {
    Circle,
    Ellipse,
    EllArc,
    Rect,
    // Off the bar: the rectangle has a corner radius, and a closed line is the polygon (`draw_cmds`). The placement
    // code stays; old shapes of these kinds still load, draw and edit.
    RoundRect,
    Polygon,
    Bezier,
    /// A picture: chosen by a file dialog, then placed by two corners (or one click at native size).
    Image,
}

impl ShapeTool {
    pub fn name(self) -> &'static str {
        match self {
            ShapeTool::Circle => "Place Full Circle",
            ShapeTool::Ellipse => "Place Ellipse",
            ShapeTool::EllArc => "Place Elliptical Arc",
            ShapeTool::Rect => "Place Rectangle",
            ShapeTool::RoundRect => "Place Round Rectangle",
            ShapeTool::Polygon => "Place Polygon",
            ShapeTool::Bezier => "Place Bezier",
            ShapeTool::Image => "Place Image",
        }
    }
}

/// Name of a shape in the Properties title and the MCP calls.
pub fn shape_name(k: &BoardShapeKind) -> &'static str {
    match k {
        BoardShapeKind::Circle { .. } => "Full Circle",
        BoardShapeKind::Ellipse { .. } => "Ellipse",
        BoardShapeKind::EllArc { .. } => "Elliptical Arc",
        BoardShapeKind::Rect { .. } => "Rectangle",
        BoardShapeKind::RoundRect { .. } => "Round Rectangle",
        BoardShapeKind::Polygon { .. } => "Polygon",
        BoardShapeKind::Bezier { .. } => "Bezier",
        BoardShapeKind::Image { .. } => "Image",
    }
}

/// The far corner of a picture placed at its native size (300 dpi) from `a`, quarter turns `rot` as stored.
pub fn native_corner(a: Pos2, px: [u32; 2], rot: u8) -> Pos2 {
    let (w, h) = if rot % 2 == 1 { (px[1], px[0]) } else { (px[0], px[1]) };
    let mm_per_px = 25.4 / 300.0;
    a + vec2(w as f32 * mm_per_px, h as f32 * mm_per_px)
}

/// Layers the Properties combos offer for lines, shapes and dimensions: the copper layers of the stackup, then
/// every non-copper layer the editor knows (overlays, paste, solder, mechanical, keep-out, courtyard, ...).
pub fn board_layers(pcb: &Pcb) -> Vec<Layer> {
    let copper = pcb.stackup.copper_layers();
    Layer::all_known().into_iter().filter(|l| !l.is_copper() || copper.contains(l)).collect()
}

fn shown(st: &PcbState, l: Layer) -> bool {
    st.is_visible(l) && (!st.single_layer || l == st.layer || l == Layer::MultiLayer || l == Layer::Mechanical(1))
}

fn mm_pos(p: [f64; 2]) -> Pos2 {
    pos2(p[0] as f32, p[1] as f32)
}

fn mm_of(p: Pt) -> Pos2 {
    p2(pt_mm(p))
}

fn to_pt(p: Pos2) -> Pt {
    pt_from_mm_f32([p.x, p.y])
}

/// The outline of a shape in board millimetres (screen-free), as points.
fn outline_pos(k: &BoardShapeKind) -> (Vec<Pos2>, bool) {
    let (pts, closed) = k.outline_mm();
    (pts.into_iter().map(mm_pos).collect(), closed)
}

/// Box of a note in board millimetres.
pub fn note_rect(n: &BoardNote) -> Rect {
    Rect::from_min_max(mm_of(n.min), mm_of(n.max))
}

/// The centre of a note's box, in board millimetres (where the view goes).
pub fn note_centre(n: &BoardNote) -> Pos2 {
    note_rect(n).center()
}

/// A note box, or a rectangle's box (`graphic`), resized by one of its handles (`note_resize`): the object, the
/// handle, the box in board millimetres at the start of the drag, and the board before the first move (the one
/// undo step).
pub struct NoteResize {
    pub idx: usize,
    pub handle: note_resize::Handle,
    pub start: Rect,
    pub before: Option<Pcb>,
    pub graphic: bool,
    /// Height per unit of width the box keeps; None = free. Shift frees it during a drag.
    pub ratio: Option<f32>,
}

/// The corners of a rectangle-like shape (`Rect` or `RoundRect`), the shapes with resize handles.
fn box_of(k: &BoardShapeKind) -> Option<(Pt, Pt)> {
    match k {
        BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => Some((*min, *max)),
        _ => None,
    }
}

/// The box of the lone selected rectangle (board mm), when it is one.
fn selected_box(pcb: &Pcb, st: &PcbState) -> Option<(usize, Rect)> {
    let PcbSel::Graphic(i) = st.sel else { return None };
    // A locked shape shows no handles (like a locked track).
    if super::selection::selected(st).len() != 1 || super::selection::is_locked(pcb, st.sel) {
        return None;
    }
    let (lo, hi) = box_of(&pcb.graphics.get(i)?.shape)?;
    Some((i, Rect::from_min_max(mm_of(lo), mm_of(hi))))
}

/// The eight handle points of the lone selected rectangle, in board mm (none for other objects).
pub(super) fn shape_handles(pcb: &Pcb, st: &PcbState) -> Option<Vec<(note_resize::Handle, Pos2)>> {
    let (_, r) = selected_box(pcb, st)?;
    Some(note_resize::handles(r).to_vec())
}

/// The handle of the lone selected rectangle under `w` (within `tol`, board mm): its index and the handle.
pub(super) fn shape_handle_at(pcb: &Pcb, st: &PcbState, w: Pos2, tol: f32) -> Option<(usize, note_resize::Handle)> {
    let (i, r) = selected_box(pcb, st)?;
    Some((i, note_resize::handle_at(r, w, tol)?))
}

/// The resize of rectangle `i` by handle `h`, from the board as it is now.
pub(super) fn shape_resize_start(pcb: &Pcb, i: usize, h: note_resize::Handle) -> NoteResize {
    let (lo, hi) = box_of(&pcb.graphics[i].shape).unwrap_or(([Nm::ZERO; 2], [Nm::ZERO; 2]));
    // A picture keeps its shape when a corner is dragged, and on an edge when its Keep aspect is on.
    let corner = matches!(
        h,
        note_resize::Handle::NW | note_resize::Handle::NE | note_resize::Handle::SE | note_resize::Handle::SW
    );
    let ratio = match &pcb.graphics[i].shape {
        BoardShapeKind::Image { rot, px, keep_aspect, .. } if corner || *keep_aspect => note_resize::picture_ratio(*px, *rot),
        _ => None,
    };
    NoteResize {
        idx: i,
        handle: h,
        start: Rect::from_min_max(mm_of(lo), mm_of(hi)),
        before: Some(pcb.clone()),
        graphic: true,
        ratio,
    }
}

/// Puts the box of the resized object at `r` (board mm): a note's box, or a rectangle's corners. True when it changed.
pub(super) fn set_resize_rect(pcb: &mut Pcb, nd: &NoteResize, r: Rect) -> bool {
    if !nd.graphic {
        return set_note_rect(pcb, nd.idx, r);
    }
    let (lo, hi) = (to_pt(r.min), to_pt(r.max));
    let Some(g) = pcb.graphics.get_mut(nd.idx) else { return false };
    match &mut g.shape {
        BoardShapeKind::Rect { min, max, .. } | BoardShapeKind::RoundRect { min, max, .. } | BoardShapeKind::Image { min, max, .. } => {
            if *min == lo && *max == hi {
                return false;
            }
            *min = lo;
            *max = hi;
            true
        }
        _ => false,
    }
}

/// The handle of the selected note under `w` (within `tol`, board mm): the note's index and the handle. Only a lone
/// selected note has handles.
pub(super) fn note_handle_at(pcb: &Pcb, st: &PcbState, w: Pos2, tol: f32) -> Option<(usize, note_resize::Handle)> {
    let PcbSel::Note(i) = st.sel else { return None };
    if super::selection::selected(st).len() != 1 || super::selection::is_locked(pcb, st.sel) {
        return None;
    }
    let h = note_resize::handle_at(note_rect(pcb.notes.get(i)?), w, tol)?;
    Some((i, h))
}

/// The resize of note `i` by handle `h`, from the board as it is now.
pub(super) fn note_resize_start(pcb: &Pcb, i: usize, h: note_resize::Handle) -> NoteResize {
    NoteResize {
        idx: i,
        handle: h,
        start: note_rect(&pcb.notes[i]),
        before: Some(pcb.clone()),
        graphic: false,
        ratio: None,
    }
}

/// Puts note `i`'s box at `r` (board mm). True when it changed.
pub(super) fn set_note_rect(pcb: &mut Pcb, i: usize, r: Rect) -> bool {
    let (min, max) = (pt_from_mm_f32([r.min.x, r.min.y]), pt_from_mm_f32([r.max.x, r.max.y]));
    let Some(n) = pcb.notes.get_mut(i) else { return false };
    if n.min == min && n.max == max {
        return false;
    }
    n.min = min;
    n.max = max;
    true
}

// ---------------------------------------------------------------- drawing

/// Draws the graphic shapes of the visible layers and the notes (2D only; the 3D view and the outputs skip them).
pub(super) fn draw_2d(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    let view = super::draw2d::view_box(pv, p.clip_rect());
    use super::obj_kind::BoardKind;
    for g in pcb.graphics.iter().filter(|_| st.kind_shown(BoardKind::Other)) {
        if !shown(st, g.layer) {
            continue;
        }
        let Some((lo, hi)) = g.shape.bbox_mm() else { continue };
        if !Rect::from_min_max(mm_pos(lo), mm_pos(hi)).intersects(view) {
            continue;
        }
        if matches!(g.shape, BoardShapeKind::Image { .. }) {
            draw_board_picture(p, pv, &g.shape, g.width.mm(), st.color(g.layer));
            continue;
        }
        draw_outline_or_fill(p, pv, &g.shape, g.width.mm(), st.color(g.layer));
    }
    for n in pcb.notes.iter().filter(|_| st.kind_shown(BoardKind::Texts)) {
        let r = note_rect(n);
        if r.intersects(view) {
            draw_note(p, pv, n);
        }
    }
}

/// A picture in its box (its corners in drawing order), with a border stroked at `width_mm` when it has one.
fn draw_board_picture(p: &Painter, pv: &PView, k: &BoardShapeKind, width_mm: f32, col: Color32) {
    let BoardShapeKind::Image { rot, data, name, border, .. } = k else { return };
    let (pts, _) = outline_pos(k);
    if pts.len() != 4 {
        return;
    }
    let corners = [pv.s(pts[0]), pv.s(pts[1]), pv.s(pts[2]), pv.s(pts[3])];
    crate::sheet::draw_picture(p, corners, *rot, data, name, col);
    if *border {
        p.add(Shape::closed_line(corners.to_vec(), Stroke::new((width_mm * pv.z()).max(1.0), col)));
    }
}

/// A shape at its layer colour: a solid area when filled, else its outline stroked at `width_mm`.
fn draw_outline_or_fill(p: &Painter, pv: &PView, k: &BoardShapeKind, width_mm: f32, col: Color32) {
    let (pts, closed) = outline_pos(k);
    let screen: Vec<Pos2> = pts.iter().map(|q| pv.s(*q)).collect();
    if screen.len() < 2 {
        return;
    }
    if k.is_filled() {
        fill_poly(p, &screen, col);
        return;
    }
    let w = (width_mm * pv.z()).max(1.0);
    let mut line = screen;
    if closed {
        line.push(line[0]);
    }
    crate::ui_kit::thick_polyline(p, &line, w, col);
}

fn fill_poly(p: &Painter, pts: &[Pos2], col: Color32) {
    let tris = triangulate(pts);
    if tris.is_empty() {
        return;
    }
    let mut mesh = Mesh::default();
    for q in pts {
        mesh.colored_vertex(*q, col);
    }
    for t in tris {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    p.add(Shape::mesh(mesh));
}

/// A note: a pale yellow box with its text wrapped to the box, the text placed by the note's anchor.
fn draw_note(p: &Painter, pv: &PView, n: &BoardNote) {
    let r = note_rect(n);
    let sr = Rect::from_two_pos(pv.s(r.min), pv.s(r.max));
    p.rect_filled(sr, 0.0, NOTE_FILL);
    p.rect_stroke(sr, 0.0, Stroke::new(1.0_f32, NOTE_EDGE), StrokeKind::Inside);
    // The text never leaves the box: what does not fit is hidden at its edges.
    let clipped = p.with_clip_rect(sr.shrink(1.0).intersect(p.clip_rect()));
    let p = &clipped;
    let style = n.style.as_ref();
    let px = style.and_then(|s| s.size).unwrap_or(NOTE_TEXT_MM) * pv.z();
    if n.text.is_empty() || px < 4.0 {
        return;
    }
    let (align, valign) = resolve_anchor(style, (TbAlign::Left, TbVAlign::Top));
    let font = font_of(style, px);
    let col = colour_of(style, Color32::BLACK);
    let wrap = (sr.width() - 4.0).max(1.0);
    let halign = match align {
        TbAlign::Left => Align::Min,
        TbAlign::Center => Align::Center,
        TbAlign::Right => Align::Max,
    };
    let (galley, scale) = lod::layout_aligned_ob(p, &n.text, &font, col, wrap, halign);
    let block = galley.size() * scale;
    let inner = match align {
        TbAlign::Left => sr.min.x + 2.0,
        TbAlign::Center => sr.center().x,
        TbAlign::Right => sr.max.x - 2.0,
    };
    let inner_y = match valign {
        TbVAlign::Top => sr.min.y + 2.0,
        TbVAlign::Middle => sr.center().y,
        TbVAlign::Bottom => sr.max.y - 2.0,
    };
    let top_left = pos2(inner, inner_y) - crate::sheet::text_style::anchor_offset(align, valign, block.x, block.y);
    lod::paint_skewed(p, top_left, &galley, scale, 0.0, super::text_style::skew_of(style));
}

/// The live outline of the shape or note being placed, under the pointer.
pub(super) fn preview(p: &Painter, pv: &PView, st: &PcbState, cursor: Option<Pos2>) {
    let Some(c) = cursor else { return };
    match st.tool {
        PcbTool::Note => {
            let Some(&a) = st.route.first() else { return };
            let sr = Rect::from_two_pos(pv.s(a), pv.s(c));
            p.rect_filled(sr, 0.0, NOTE_FILL.gamma_multiply(0.5));
            p.rect_stroke(sr, 0.0, Stroke::new(1.0_f32, NOTE_EDGE), StrokeKind::Inside);
        }
        PcbTool::Shape(k) => {
            let Some(kind) = preview_kind(k, &st.route, c) else { return };
            let col = st.color(st.layer);
            draw_outline_or_fill(p, pv, &kind, SHAPE_W_MM, col.gamma_multiply(0.8));
        }
        _ => {}
    }
}

/// The shape a placement would make with the cursor at `c` (for the preview only).
fn preview_kind(k: ShapeTool, route: &[Pos2], c: Pos2) -> Option<BoardShapeKind> {
    let pts = |v: &[Pos2]| v.iter().map(|q| to_pt(*q)).collect::<Vec<Pt>>();
    match k {
        // A picture's preview is its box; it is drawn by the placement (not yet a shape).
        ShapeTool::Image => None,
        ShapeTool::Rect | ShapeTool::RoundRect => {
            let a = *route.first()?;
            let (min, max) = (pos2(a.x.min(c.x), a.y.min(c.y)), pos2(a.x.max(c.x), a.y.max(c.y)));
            Some(if k == ShapeTool::Rect {
                BoardShapeKind::Rect {
                    min: to_pt(min),
                    max: to_pt(max),
                    filled: false,
                    r: crate::units::Nm::ZERO,
                }
            } else {
                BoardShapeKind::RoundRect {
                    min: to_pt(min),
                    max: to_pt(max),
                    r: round_radius(min, max),
                    filled: false,
                }
            })
        }
        ShapeTool::Circle => {
            let o = *route.first()?;
            Some(BoardShapeKind::Circle {
                c: to_pt(o),
                r: Nm::from_mm_f32(o.distance(c)),
                filled: false,
            })
        }
        ShapeTool::Ellipse => {
            let o = *route.first()?;
            Some(BoardShapeKind::Ellipse {
                c: to_pt(o),
                rx: Nm::from_mm_f32((c.x - o.x).abs()),
                ry: Nm::from_mm_f32((c.y - o.y).abs()),
                filled: false,
            })
        }
        ShapeTool::EllArc => {
            if route.len() < 4 {
                return None;
            }
            let (o, xr, yr, s) = (route[0], route[1], route[2], route[3]);
            let r = [(xr.x - o.x).abs(), (yr.y - o.y).abs()];
            let start = ell_angle(s, o, r);
            let end = start + (ell_angle(c, o, r) - start).rem_euclid(360.0);
            Some(BoardShapeKind::EllArc {
                c: to_pt(o),
                rx: Nm::from_mm_f32(r[0]),
                ry: Nm::from_mm_f32(r[1]),
                start_deg: start,
                end_deg: end,
            })
        }
        ShapeTool::Polygon => {
            let mut v = pts(route);
            v.push(to_pt(c));
            (v.len() >= 3).then_some(BoardShapeKind::Polygon { points: v, filled: false })
        }
        ShapeTool::Bezier => {
            let mut v = pts(route);
            v.push(to_pt(c));
            (v.len() >= 2).then_some(BoardShapeKind::Bezier { points: v })
        }
    }
}

/// Corner radius of a round rectangle: a fifth of its shorter side, at most 2.5 mm.
fn round_radius(min: Pos2, max: Pos2) -> Nm {
    let side = (max.x - min.x).min(max.y - min.y);
    Nm::from_mm_f32((side * 0.2).clamp(0.0, 2.5))
}

/// The parametric angle (degrees) of point `p` on the ellipse of centre `c` and radii `r`.
fn ell_angle(p: Pos2, c: Pos2, r: [f32; 2]) -> f32 {
    ((p.y - c.y) / r[1]).atan2((p.x - c.x) / r[0]).to_degrees()
}

// ---------------------------------------------------------------- hit tests and selection

/// The graphic shapes under `w` (outline within half its width, or inside a filled one), last drawn first.
pub(super) fn graphic_hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<PcbSel> {
    let mut out = vec![];
    for (i, g) in pcb.graphics.iter().enumerate().rev() {
        let (pts, closed) = outline_pos(&g.shape);
        if pts.len() < 2 {
            continue;
        }
        if g.shape.is_filled() && point_in_polygon(&pts, w) {
            out.push(PcbSel::Graphic(i));
            continue;
        }
        let t = g.width.mm() / 2.0 + tol;
        let n = pts.len();
        let segs = if closed { n } else { n - 1 };
        if (0..segs).any(|k| seg_dist(w, pts[k], pts[(k + 1) % n]) <= t) {
            out.push(PcbSel::Graphic(i));
        }
    }
    out
}

/// The notes under `w`: anywhere in their boxes, last first.
pub(super) fn note_hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<PcbSel> {
    pcb.notes
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, n)| note_rect(n).expand(tol).contains(w))
        .map(|(i, _)| PcbSel::Note(i))
        .collect()
}

/// Board millimetres of a note's or shape's bounding box.
pub(super) fn bbox(pcb: &Pcb, sel: PcbSel) -> Option<Rect> {
    match sel {
        PcbSel::Graphic(i) => pcb
            .graphics
            .get(i)
            .and_then(|g| g.shape.bbox_mm())
            .map(|(lo, hi)| Rect::from_min_max(mm_pos(lo), mm_pos(hi))),
        PcbSel::Note(i) => pcb.notes.get(i).map(note_rect),
        _ => None,
    }
}

/// The point a drag grabs: the anchor of a shape, the first corner of a note.
pub(super) fn anchor(pcb: &Pcb, sel: PcbSel) -> Option<Pt> {
    match sel {
        PcbSel::Graphic(i) => pcb.graphics.get(i).map(|g| g.shape.anchor()),
        PcbSel::Note(i) => pcb.notes.get(i).map(|n| n.min),
        _ => None,
    }
}

/// Moves a shape or note so that its anchor lands on `to`. False when nothing moves.
pub(super) fn drag_to(pcb: &mut Pcb, sel: PcbSel, to: Pt) -> bool {
    let Some(from) = anchor(pcb, sel) else { return false };
    let d = [Nm(to[0].0 - from[0].0), Nm(to[1].0 - from[1].0)];
    if d == [Nm::ZERO; 2] {
        return false;
    }
    match sel {
        PcbSel::Graphic(i) => pcb.graphics[i].shape.translate(d),
        PcbSel::Note(i) => {
            let n = &mut pcb.notes[i];
            for q in [&mut n.min, &mut n.max] {
                q[0] = Nm(q[0].0 + d[0].0);
                q[1] = Nm(q[1].0 + d[1].0);
            }
        }
        _ => return false,
    }
    true
}

/// Moves a shape or note by `d` (board nanometres), for the selection's group moves and the arrow keys.
pub(super) fn shift(pcb: &mut Pcb, sel: PcbSel, d: Pt) {
    match sel {
        PcbSel::Graphic(i) => pcb.graphics[i].shape.translate(d),
        PcbSel::Note(i) => {
            let n = &mut pcb.notes[i];
            for q in [&mut n.min, &mut n.max] {
                q[0] = Nm(q[0].0 + d[0].0);
                q[1] = Nm(q[1].0 + d[1].0);
            }
        }
        _ => {}
    }
}

/// Turns a shape about `c` by `deg`; a note keeps its box and turns its centre about `c`.
pub(super) fn turn(pcb: &mut Pcb, sel: PcbSel, c: Pt, deg: f32) {
    match sel {
        PcbSel::Graphic(i) => pcb.graphics[i].shape.turn_about(c, deg),
        PcbSel::Note(i) => {
            let n = &mut pcb.notes[i];
            let centre = [Nm((n.min[0].0 + n.max[0].0) / 2), Nm((n.min[1].0 + n.max[1].0) / 2)];
            let target = rotate_pt(centre, c, deg);
            let d = [Nm(target[0].0 - centre[0].0), Nm(target[1].0 - centre[1].0)];
            for q in [&mut n.min, &mut n.max] {
                q[0] = Nm(q[0].0 + d[0].0);
                q[1] = Nm(q[1].0 + d[1].0);
            }
        }
        _ => {}
    }
}

/// Report line for Reports > Measure Selected Objects.
pub(super) fn measure(pcb: &Pcb, sel: PcbSel) -> Option<String> {
    match sel {
        PcbSel::Graphic(i) => pcb.graphics.get(i).map(|g| {
            format!(
                "{} on {}: width {}{}",
                shape_name(&g.shape),
                g.layer.name(),
                crate::units::len_label(g.width.mm64(), true),
                if g.shape.is_filled() { ", filled" } else { "" }
            )
        }),
        PcbSel::Note(i) => pcb.notes.get(i).map(|n| format!("Note: {}", n.text.lines().next().unwrap_or(""))),
        _ => None,
    }
}

// ---------------------------------------------------------------- placing tools

/// Click handling for the note and the shape tools. Each tool's clicks are those of its schematic twin.
pub(super) fn tool_click(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, at: Option<Pos2>, changed: &mut bool) {
    let tool = st.tool;
    if resp.secondary_clicked() {
        match tool {
            PcbTool::Shape(ShapeTool::Polygon | ShapeTool::Bezier) => finish_path(pcb, st, changed),
            _ => st.route.clear(),
        }
        return;
    }
    if !resp.clicked() {
        return;
    }
    let Some(p) = at else { return };
    let dbl = resp.double_clicked();
    match tool {
        PcbTool::Note => match st.route.first().copied() {
            None => st.route.push(p),
            Some(a) => {
                st.route.clear();
                if a.distance(p) > 1e-3 {
                    let (min, max) = (pos2(a.x.min(p.x), a.y.min(p.y)), pos2(a.x.max(p.x), a.y.max(p.y)));
                    push_undo(pcb, st);
                    pcb.notes.push(BoardNote {
                        locked: false,
                        min: to_pt(min),
                        max: to_pt(max),
                        text: "Note".into(),
                        style: None,
                    });
                    st.sel = PcbSel::Note(pcb.notes.len() - 1);
                    *changed = true;
                }
            }
        },
        PcbTool::Shape(k) => shape_click(pcb, st, k, p, dbl, changed),
        _ => {}
    }
}

/// One click of a shape tool. Two-click shapes complete on the second click; curves and polygons take a
/// click per corner and end on a double-click, a right-click or Enter.
fn shape_click(pcb: &mut Pcb, st: &mut PcbState, k: ShapeTool, p: Pos2, dbl: bool, changed: &mut bool) {
    let layer = st.layer;
    let width = Nm::from_mm(SHAPE_W_MM as f64);
    match k {
        ShapeTool::Polygon | ShapeTool::Bezier => {
            if st.route.last().is_none_or(|l| l.distance(p) >= 1e-4) {
                st.route.push(p);
            }
            if dbl {
                finish_path(pcb, st, changed);
            }
        }
        ShapeTool::Rect | ShapeTool::RoundRect => match st.route.first().copied() {
            None => st.route.push(p),
            Some(a) => {
                st.route.clear();
                if a.distance(p) > 1e-3 {
                    let (min, max) = (pos2(a.x.min(p.x), a.y.min(p.y)), pos2(a.x.max(p.x), a.y.max(p.y)));
                    let shape = if k == ShapeTool::Rect {
                        BoardShapeKind::Rect {
                            min: to_pt(min),
                            max: to_pt(max),
                            filled: false,
                            r: crate::units::Nm::ZERO,
                        }
                    } else {
                        BoardShapeKind::RoundRect {
                            min: to_pt(min),
                            max: to_pt(max),
                            r: round_radius(min, max),
                            filled: false,
                        }
                    };
                    place_shape(pcb, st, layer, width, shape, changed);
                }
            }
        },
        ShapeTool::Image => {
            // The first click chooses the picture (a cancelled dialog changes nothing); the next two place it.
            let Some(pic) = st.picture.clone() else {
                if let Some(Ok(pic)) = crate::sheet::pick_picture() {
                    st.picture = Some(pic);
                }
                return;
            };
            match st.route.first().copied() {
                None => st.route.push(p),
                Some(a) => {
                    st.route.clear();
                    let b = if a.distance(p) < 1e-3 { native_corner(a, pic.px, 0) } else { p };
                    let (min, max) = crate::sheet::picture_box(a, b, pic.px, true, 0);
                    let shape = BoardShapeKind::Image {
                        min: to_pt(min),
                        max: to_pt(max),
                        rot: 0,
                        keep_aspect: true,
                        px: pic.px,
                        name: pic.name,
                        data: pic.data,
                        border: false,
                    };
                    place_shape(pcb, st, layer, width, shape, changed);
                    st.picture = None;
                }
            }
        }
        ShapeTool::Circle => match st.route.first().copied() {
            None => st.route.push(p),
            Some(o) => {
                st.route.clear();
                let r = o.distance(p);
                if r > 1e-3 {
                    place_shape(
                        pcb,
                        st,
                        layer,
                        width,
                        BoardShapeKind::Circle {
                            c: to_pt(o),
                            r: Nm::from_mm_f32(r),
                            filled: false,
                        },
                        changed,
                    );
                }
            }
        },
        ShapeTool::Ellipse => match st.route.first().copied() {
            None => st.route.push(p),
            Some(o) => {
                st.route.clear();
                let (rx, ry) = ((p.x - o.x).abs(), (p.y - o.y).abs());
                if rx > 1e-3 && ry > 1e-3 {
                    let shape = BoardShapeKind::Ellipse {
                        c: to_pt(o),
                        rx: Nm::from_mm_f32(rx),
                        ry: Nm::from_mm_f32(ry),
                        filled: false,
                    };
                    place_shape(pcb, st, layer, width, shape, changed);
                }
            }
        },
        ShapeTool::EllArc => {
            // Centre, X radius point, Y radius point, start point, then the end point (the click after the start).
            let len = st.route.len();
            if len < 4 {
                let ok = match len {
                    1 => p.x != st.route[0].x,
                    2 => p.y != st.route[0].y,
                    _ => true,
                };
                if ok {
                    st.route.push(p);
                }
                return;
            }
            let (o, xr, yr, s) = (st.route[0], st.route[1], st.route[2], st.route[3]);
            st.route.clear();
            let r = [(xr.x - o.x).abs(), (yr.y - o.y).abs()];
            if r[0] <= 1e-3 || r[1] <= 1e-3 {
                return;
            }
            let start = ell_angle(s, o, r);
            let end = start + (ell_angle(p, o, r) - start).rem_euclid(360.0);
            let shape = BoardShapeKind::EllArc {
                c: to_pt(o),
                rx: Nm::from_mm_f32(r[0]),
                ry: Nm::from_mm_f32(r[1]),
                start_deg: start,
                end_deg: end,
            };
            place_shape(pcb, st, layer, width, shape, changed);
        }
    }
}

/// Ends the polygon or Bezier being drawn (double-click, right-click or Enter). A polygon needs three corners;
/// a Bezier keeps its complete segments (a trailing control point is dropped).
fn finish_path(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    let route = std::mem::take(&mut st.route);
    let pts: Vec<Pt> = route.iter().map(|q| to_pt(*q)).collect();
    let layer = st.layer;
    let width = Nm::from_mm(SHAPE_W_MM as f64);
    match st.tool {
        PcbTool::Shape(ShapeTool::Polygon) if pts.len() >= 3 => {
            place_shape(pcb, st, layer, width, BoardShapeKind::Polygon { points: pts, filled: false }, changed);
        }
        PcbTool::Shape(ShapeTool::Bezier) if pts.len() >= 4 => {
            let n = 4 + (pts.len() - 4) / 3 * 3;
            place_shape(pcb, st, layer, width, BoardShapeKind::Bezier { points: pts[..n].to_vec() }, changed);
        }
        _ => {}
    }
}

/// Enter ends a polygon or a Bezier being drawn.
pub(super) fn enter(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    if matches!(st.tool, PcbTool::Shape(ShapeTool::Polygon | ShapeTool::Bezier)) {
        finish_path(pcb, st, changed);
    }
}

fn place_shape(pcb: &mut Pcb, st: &mut PcbState, layer: Layer, width: Nm, shape: BoardShapeKind, changed: &mut bool) {
    push_undo(pcb, st);
    pcb.graphics.push(BoardGraphic {
        locked: false,
        layer,
        width,
        shape,
    });
    st.sel = PcbSel::Graphic(pcb.graphics.len() - 1);
    *changed = true;
}

// ---------------------------------------------------------------- copper from filled shapes

/// A filled closed shape on a copper layer is copper: graphic `i` becomes a copper fill when it is a square-cornered
/// rectangle, and a solid region of its outline otherwise (a closed line, a round rectangle, a circle, an ellipse).
/// The new object is on no net (Properties sets it). Called when a shape's Filled or Layer changes, so the copper
/// object is made in the same undo step as the edit. Returns the new object, None when `i` stays a graphic.
pub(super) fn copper_of_filled(pcb: &mut Pcb, i: usize) -> Option<PcbSel> {
    let g = pcb.graphics.get(i)?;
    if !g.layer.is_copper() || !g.shape.is_filled() || matches!(g.shape, BoardShapeKind::Image { .. }) {
        return None;
    }
    let layer = g.layer;
    let made = match &g.shape {
        BoardShapeKind::Rect { min, max, r, .. } if *r == Nm::ZERO => {
            pcb.fills.push(Fill {
                layer,
                net: NetId::NONE,
                min: *min,
                max: *max,
                rot_deg: 0.0,
                locked: false,
            });
            PcbSel::Fill(pcb.fills.len() - 1)
        }
        shape => {
            let (pts, closed) = shape.outline_mm();
            if !closed || pts.len() < 3 {
                return None;
            }
            let outline = pts.iter().map(|q| [Nm::from_mm(q[0]), Nm::from_mm(q[1])]).collect();
            pcb.regions.push(Region {
                locked: false,
                layer,
                net: NetId::NONE,
                outline,
                cutouts: vec![],
                generated: None,
            });
            PcbSel::Region(pcb.regions.len() - 1)
        }
    };
    pcb.graphics.remove(i);
    Some(made)
}

/// `copper_of_filled` for every graphic of the selection (after an edit of one or several shapes). The selection
/// follows: a converted shape is replaced by its copper object, the graphics after it move down. True when one was
/// converted.
pub(super) fn copper_of_filled_selection(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let sels = super::selection::selected(st);
    let mut graphics: Vec<usize> = sels.iter().filter_map(|s| if let PcbSel::Graphic(i) = s { Some(*i) } else { None }).collect();
    graphics.sort_unstable();
    // From the last, so the indices still to visit do not move.
    let mut made: Vec<(usize, PcbSel)> = vec![];
    for &i in graphics.iter().rev() {
        if let Some(s) = copper_of_filled(pcb, i) {
            made.push((i, s));
        }
    }
    if made.is_empty() {
        return false;
    }
    let follow = |s: PcbSel| match s {
        PcbSel::Graphic(i) => match made.iter().find(|(j, _)| *j == i) {
            Some((_, to)) => *to,
            None => PcbSel::Graphic(i - made.iter().filter(|(j, _)| *j < i).count()),
        },
        other => other,
    };
    st.sel = follow(st.sel);
    st.multi = st.multi.iter().map(|s| follow(*s)).collect();
    true
}

// ---------------------------------------------------------------- Properties

fn nm_row(ui: &mut Ui, v: &mut Nm, mm: bool) -> bool {
    let mut shown = if mm { v.mm() } else { v.mm() / 0.0254 };
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(if mm { 0.05 } else { 2.0 })
            .suffix(if mm { " mm" } else { " mil" }),
    );
    if r.changed() {
        *v = Nm::from_mm_f32(if mm { shown } else { shown * 0.0254 });
    }
    r.changed()
}

/// Rows of a rectangle: its first corner, Width and Height (the sides, the second corner moves), and the corner
/// radius, kept between 0 and half the shorter side. True when a value changed.
fn rect_rows(ui: &mut Ui, disp: Pt, min: &mut Pt, max: &mut Pt, r: &mut Nm, mm: bool) -> bool {
    let mut changed = super::props_board::point_row(ui, "sh_start_min", "Start (X/Y)", disp, min, mm);
    let mut w = Nm(max[0].0 - min[0].0);
    if ui_kit::prop_row(ui, "Width", |ui| nm_row(ui, &mut w, mm)) {
        max[0] = Nm(min[0].0 + w.0.max(Nm::from_mm(0.01).0));
        changed = true;
    }
    let mut h = Nm(max[1].0 - min[1].0);
    if ui_kit::prop_row(ui, "Height", |ui| nm_row(ui, &mut h, mm)) {
        max[1] = Nm(min[1].0 + h.0.max(Nm::from_mm(0.01).0));
        changed = true;
    }
    let half = Nm((max[0].0 - min[0].0).min(max[1].0 - min[1].0) / 2);
    if ui_kit::prop_row(ui, "Corner radius", |ui| nm_row(ui, r, mm)) {
        *r = Nm(r.0.clamp(0, half.0.max(0)));
        changed = true;
    }
    changed
}

/// Properties of a graphic shape or a note. Edits are undone like the other objects'.
pub(super) fn properties_ui(ui: &mut Ui, pcb: &mut Pcb, st: &PcbState, mm: bool) -> bool {
    let mut changed = false;
    let disp = origin::display_origin(pcb);
    let layers = board_layers(pcb);
    match st.sel {
        PcbSel::Graphic(i) if i < pcb.graphics.len() => {
            let g = &mut pcb.graphics[i];
            ui.label(ui_kit::bold_text(shape_name(&g.shape)));
            ui.separator();
            // A locked shape keeps its geometry, layer and look: only its Lock flag (after the shape rows) can change.
            let locked = g.locked;
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Layer", |ui| super::props_track::layer_field(ui, "gr_layer", &mut g.layer, &layers, st));
                // A rectangle's Width and Height are its sides, so its stroke is the "Line Width".
                let stroke = match g.shape {
                    BoardShapeKind::Rect { .. } => "Line Width",
                    BoardShapeKind::Image { .. } => "Border Width",
                    _ => "Width",
                };
                changed |= ui_kit::prop_row(ui, stroke, |ui| nm_row(ui, &mut g.width, mm));
                match &mut g.shape {
                    BoardShapeKind::Circle { c, r, filled } => {
                        changed |= super::props_board::point_row(ui, "sh_centre_c", "Centre (X/Y)", disp, c, mm);
                        changed |= ui_kit::prop_row(ui, "Radius", |ui| nm_row(ui, r, mm));
                        changed |= ui_kit::prop_row(ui, "Filled", |ui| ui.checkbox(filled, "").changed());
                    }
                    BoardShapeKind::Ellipse { c, rx, ry, filled } => {
                        changed |= super::props_board::point_row(ui, "sh_centre_c", "Centre (X/Y)", disp, c, mm);
                        changed |= ui_kit::prop_row(ui, "X Radius", |ui| nm_row(ui, rx, mm));
                        changed |= ui_kit::prop_row(ui, "Y Radius", |ui| nm_row(ui, ry, mm));
                        changed |= ui_kit::prop_row(ui, "Filled", |ui| ui.checkbox(filled, "").changed());
                    }
                    BoardShapeKind::EllArc { c, rx, ry, start_deg, end_deg } => {
                        changed |= super::props_board::point_row(ui, "sh_centre_c", "Centre (X/Y)", disp, c, mm);
                        changed |= ui_kit::prop_row(ui, "X Radius", |ui| nm_row(ui, rx, mm));
                        changed |= ui_kit::prop_row(ui, "Y Radius", |ui| nm_row(ui, ry, mm));
                        changed |= ui_kit::prop_row(ui, "Start Angle", |ui| ui.add(egui::DragValue::new(start_deg).speed(1.0).suffix("°")).changed());
                        changed |= ui_kit::prop_row(ui, "End Angle", |ui| ui.add(egui::DragValue::new(end_deg).speed(1.0).suffix("°")).changed());
                    }
                    BoardShapeKind::Rect { min, max, filled, r } => {
                        changed |= rect_rows(ui, disp, min, max, r, mm);
                        changed |= ui_kit::prop_row(ui, "Filled", |ui| ui.checkbox(filled, "").changed());
                    }
                    BoardShapeKind::RoundRect { min, max, r, filled } => {
                        changed |= super::props_board::point_row(ui, "sh_start_min", "Start (X/Y)", disp, min, mm);
                        changed |= super::props_board::point_row(ui, "sh_end_max", "End (X/Y)", disp, max, mm);
                        changed |= ui_kit::prop_row(ui, "Corner Radius", |ui| nm_row(ui, r, mm));
                        changed |= ui_kit::prop_row(ui, "Filled", |ui| ui.checkbox(filled, "").changed());
                    }
                    BoardShapeKind::Polygon { points, filled } => {
                        ui_kit::prop_row(ui, "Vertices", |ui| ui.label(points.len().to_string()));
                        changed |= ui_kit::prop_row(ui, "Filled", |ui| ui.checkbox(filled, "").changed());
                    }
                    BoardShapeKind::Bezier { points } => {
                        ui_kit::prop_row(ui, "Points", |ui| ui.label(points.len().to_string()));
                    }
                    BoardShapeKind::Image {
                        min,
                        max,
                        rot,
                        keep_aspect,
                        px,
                        name,
                        data,
                        border,
                    } => {
                        // X / Y moves the whole picture; Width and Height resize it, keeping its shape when asked.
                        let mut pos = *min;
                        if ui_kit::prop_row(ui, "X / Y", |ui| origin::edit_xy(ui, disp, &mut pos, mm)) {
                            let (dx, dy) = (pos[0].0 - min[0].0, pos[1].0 - min[1].0);
                            *min = pos;
                            max[0] = Nm(max[0].0 + dx);
                            max[1] = Nm(max[1].0 + dy);
                            changed = true;
                        }
                        let ratio = note_resize::picture_ratio(*px, *rot).filter(|_| *keep_aspect);
                        let mut w = Nm(max[0].0 - min[0].0);
                        if ui_kit::prop_row(ui, "Width", |ui| nm_row(ui, &mut w, mm)) {
                            max[0] = Nm(min[0].0 + w.0.max(Nm::from_mm(0.01).0));
                            if let Some(k) = ratio {
                                let wmm = max[0].mm64() - min[0].mm64();
                                max[1] = Nm(min[1].0 + Nm::from_mm(wmm * k as f64).0);
                            }
                            changed = true;
                        }
                        let mut h = Nm(max[1].0 - min[1].0);
                        if ui_kit::prop_row(ui, "Height", |ui| nm_row(ui, &mut h, mm)) {
                            max[1] = Nm(min[1].0 + h.0.max(Nm::from_mm(0.01).0));
                            if let Some(k) = ratio {
                                max[0] = Nm(min[0].0 + Nm::from_mm((max[1].mm64() - min[1].mm64()) / k as f64).0);
                            }
                            changed = true;
                        }
                        changed |= ui_kit::prop_row(ui, "Keep aspect", |ui| ui.checkbox(keep_aspect, "").changed());
                        changed |= ui_kit::prop_row(ui, "Border", |ui| ui.checkbox(border, "").changed());
                        ui_kit::prop_row(ui, "File", |ui| ui.label(format!("{} ({} x {} px)", name, px[0], px[1])));
                        changed |= ui_kit::prop_row(ui, "", |ui| {
                            if ui.button("Replace\u{2026}").clicked() {
                                if let Some(Ok(pic)) = crate::sheet::pick_picture() {
                                    *name = pic.name;
                                    *data = pic.data;
                                    *px = pic.px;
                                    return true;
                                }
                            }
                            false
                        });
                        ui_kit::prop_row(ui, "Output", |ui| ui.label(ui_kit::bold_text("not exported to Gerber")));
                    }
                }
            });
            changed |= ui_kit::lock_row(ui, &mut g.locked);
        }
        PcbSel::Note(i) if i < pcb.notes.len() => {
            let n = &mut pcb.notes[i];
            let locked = n.locked;
            ui.label(ui_kit::bold_text("Note"));
            ui.separator();
            // A locked note keeps its box and text: only its Lock flag (after the Location) can change.
            ui.add_enabled_ui(!locked, |ui| {
                changed |= super::props_board::point_row(ui, "sh_start_n_min", "Start (X/Y)", disp, &mut n.min, mm);
                changed |= super::props_board::point_row(ui, "sh_end_n_max", "End (X/Y)", disp, &mut n.max, mm);
            });
            changed |= ui_kit::lock_row(ui, &mut n.locked);
            ui.add_enabled_ui(!locked, |ui| {
                changed |= crate::canvas::text_style_ui::TextEditor::new(
                    ("pcb_note", i),
                    &mut n.style,
                    (TbAlign::Left, TbVAlign::Top),
                    crate::canvas::text_style_ui::HeightUnit::board(mm),
                )
                .text(crate::canvas::text_style_ui::TextSrc::Lines(&mut n.text))
                .height(crate::canvas::text_style_ui::HeightSrc::Style(NOTE_TEXT_MM))
                .line_align(true)
                .show(ui);
            });
        }
        _ => {}
    }
    changed
}

// ---------------------------------------------------------------- MCP

fn tool_schema(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}})
}

/// Tool schemas of the note and the shape placements (appended to the list of the graphic tools).
pub fn mcp_tools() -> Vec<Value> {
    let num = |d: &str| json!({"type": "number", "description": d});
    let layer = json!({"type": "string", "description": "Layer name, e.g. 'Top Overlay', 'Mechanical 1', 'Top Layer'. Default: Mechanical 1"});
    vec![
        tool_schema(
            "place_board_note",
            "Place a note (a box with wrapped text) on a PCB. Notes are shown in the editor and the Notes tab of the Messages panel; they are never plotted or exported.",
            json!({"document": {"type": "string"}, "text": {"type": "string", "description": "The note text; line breaks are kept"},
                   "x1": num("left mm"), "y1": num("top mm"), "x2": num("right mm"), "y2": num("bottom mm")}),
            &["x1", "y1", "x2", "y2"],
        ),
        tool_schema(
            "place_board_shape",
            "Place a graphic shape on a PCB layer. kind: circle (x, y, r), ellipse (x, y, rx, ry), elliptical_arc (x, y, rx, ry, start_deg, end_deg), \
             rectangle or round_rectangle (x1, y1, x2, y2; round_rectangle also radius), polygon or bezier (points). Filled applies to circle, ellipse, \
             rectangle, round_rectangle and polygon.",
            json!({
                "document": {"type": "string"},
                "kind": {"type": "string", "enum": ["circle", "ellipse", "elliptical_arc", "rectangle", "round_rectangle", "polygon", "bezier"]},
                "layer": layer,
                "width": num("Stroke width, mm (default 0.2)"),
                "filled": {"type": "boolean", "description": "Solid area (default false)"},
                "x": num("centre x, mm"), "y": num("centre y, mm"), "r": num("radius, mm"),
                "rx": num("X radius, mm"), "ry": num("Y radius, mm"),
                "start_deg": num("start angle, degrees"), "end_deg": num("end angle, degrees"),
                "x1": num("mm"), "y1": num("mm"), "x2": num("mm"), "y2": num("mm"), "radius": num("corner radius, mm"),
                "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "description": "Corners ([x, y] mm) for polygons; control and end points for beziers"}
            }),
            &["document", "kind"],
        ),
    ]
}

fn need(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number) is required"))
}

fn points_of(a: &Value) -> Result<Vec<Pt>, String> {
    let arr = a.get("points").and_then(Value::as_array).ok_or("'points' must be a list of [x, y]")?;
    arr.iter()
        .map(|p| {
            let q = p.as_array().ok_or("'points' must be a list of [x, y]")?;
            let x = q.first().and_then(Value::as_f64).ok_or("'points' must be a list of [x, y]")?;
            let y = q.get(1).and_then(Value::as_f64).ok_or("'points' must be a list of [x, y]")?;
            Ok([Nm::from_mm(x), Nm::from_mm(y)])
        })
        .collect()
}

/// The note and shape placements of the MCP server. Runs inside one undoable edit of the board.
pub fn mcp_place(tool: &str, a: &Value, pcb: &mut Pcb) -> Result<Value, String> {
    match tool {
        "place_board_note" => {
            let text = a.get("text").and_then(Value::as_str).unwrap_or("Note").to_string();
            let (min, max) = (
                [Nm::from_mm(need(a, "x1")?), Nm::from_mm(need(a, "y1")?)],
                [Nm::from_mm(need(a, "x2")?), Nm::from_mm(need(a, "y2")?)],
            );
            let min2 = [Nm(min[0].0.min(max[0].0)), Nm(min[1].0.min(max[1].0))];
            let max2 = [Nm(min[0].0.max(max[0].0)), Nm(min[1].0.max(max[1].0))];
            pcb.notes.push(BoardNote {
                locked: false,
                min: min2,
                max: max2,
                text,
                style: None,
            });
            Ok(json!({"index": pcb.notes.len() - 1}))
        }
        "place_board_shape" => {
            let kind = a.get("kind").and_then(Value::as_str).ok_or("'kind' is required")?;
            let filled = a.get("filled").and_then(Value::as_bool).unwrap_or(false);
            let width = a.get("width").and_then(Value::as_f64).unwrap_or(SHAPE_W_MM as f64).max(0.01);
            let mm = |k: &str| -> Result<Nm, String> { Ok(Nm::from_mm(need(a, k)?)) };
            let shape = match kind {
                "circle" => BoardShapeKind::Circle {
                    c: [mm("x")?, mm("y")?],
                    r: mm("r")?,
                    filled,
                },
                "ellipse" => BoardShapeKind::Ellipse {
                    c: [mm("x")?, mm("y")?],
                    rx: mm("rx")?,
                    ry: mm("ry")?,
                    filled,
                },
                "elliptical_arc" => BoardShapeKind::EllArc {
                    c: [mm("x")?, mm("y")?],
                    rx: mm("rx")?,
                    ry: mm("ry")?,
                    start_deg: need(a, "start_deg")? as f32,
                    end_deg: need(a, "end_deg")? as f32,
                },
                "rectangle" | "round_rectangle" => {
                    let (x1, y1, x2, y2) = (need(a, "x1")?, need(a, "y1")?, need(a, "x2")?, need(a, "y2")?);
                    let (min, max) = (
                        [Nm::from_mm(x1.min(x2)), Nm::from_mm(y1.min(y2))],
                        [Nm::from_mm(x1.max(x2)), Nm::from_mm(y1.max(y2))],
                    );
                    if kind == "rectangle" {
                        let r = Nm::from_mm(a.get("radius").and_then(Value::as_f64).unwrap_or(0.0).max(0.0));
                        BoardShapeKind::Rect { min, max, filled, r }
                    } else {
                        let r = a.get("radius").and_then(Value::as_f64).unwrap_or(0.5);
                        BoardShapeKind::RoundRect {
                            min,
                            max,
                            r: Nm::from_mm(r.max(0.0)),
                            filled,
                        }
                    }
                }
                "polygon" => {
                    let points = points_of(a)?;
                    if points.len() < 3 {
                        return Err("A polygon needs at least three [x, y] points".into());
                    }
                    BoardShapeKind::Polygon { points, filled }
                }
                "bezier" => {
                    let points = points_of(a)?;
                    if points.len() < 4 || (points.len() - 4) % 3 != 0 {
                        return Err("A bezier needs 4 points, then 3 more for each further segment".into());
                    }
                    BoardShapeKind::Bezier { points }
                }
                other => return Err(format!("Unknown shape kind '{other}'")),
            };
            let layer = match a.get("layer").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                None => Layer::Mechanical(1),
                Some(s) => Layer::from_name(s).ok_or_else(|| format!("Unknown layer '{s}'"))?,
            };
            let name = shape_name(&shape);
            pcb.graphics.push(BoardGraphic {
                locked: false,
                layer,
                width: Nm::from_mm(width),
                shape,
            });
            Ok(json!({"index": pcb.graphics.len() - 1, "kind": name, "layer": layer.name()}))
        }
        _ => Err(format!("Unknown tool {tool}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcb_with_graphic(shape: BoardShapeKind) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::Mechanical(2),
            width: Nm::from_mm(0.2),
            shape,
        });
        pcb
    }

    #[test]
    fn a_full_circle_samples_its_radius() {
        let k = BoardShapeKind::Circle {
            c: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            r: Nm::from_mm(2.0),
            filled: false,
        };
        let (pts, closed) = k.outline_mm();
        assert!(closed && pts.len() >= 36);
        for q in &pts {
            assert!((((q[0] - 10.0).powi(2) + (q[1] - 10.0).powi(2)).sqrt() - 2.0).abs() < 1e-6);
        }
        let (lo, hi) = k.bbox_mm().expect("box");
        assert!((lo[0] - 8.0).abs() < 1e-3 && (hi[1] - 12.0).abs() < 1e-3);
    }

    #[test]
    fn a_turned_circle_moves_its_centre_about_the_pivot() {
        let mut k = BoardShapeKind::Circle {
            c: [Nm::from_mm(12.0), Nm::from_mm(10.0)],
            r: Nm::from_mm(1.0),
            filled: false,
        };
        k.turn_about([Nm::from_mm(10.0), Nm::from_mm(10.0)], 90.0);
        let BoardShapeKind::Circle { c, .. } = k else { panic!("still a circle") };
        assert!((c[0].mm() - 10.0).abs() < 1e-5 && (c[1].mm() - 12.0).abs() < 1e-5, "{c:?}");
    }

    #[test]
    fn a_click_sequence_makes_a_circle_on_the_current_layer() {
        let mut pcb = Pcb::default();
        let mut st = PcbState::new();
        st.tool = PcbTool::Shape(ShapeTool::Circle);
        st.layer = Layer::Mechanical(3);
        let mut changed = false;
        shape_click(&mut pcb, &mut st, ShapeTool::Circle, pos2(5.0, 5.0), false, &mut changed);
        assert!(pcb.graphics.is_empty(), "the centre alone places nothing");
        shape_click(&mut pcb, &mut st, ShapeTool::Circle, pos2(8.0, 5.0), false, &mut changed);
        assert_eq!(pcb.graphics.len(), 1);
        assert_eq!(pcb.graphics[0].layer, Layer::Mechanical(3));
        assert_eq!(pcb.graphics[0].width, Nm::from_mm(0.2));
        assert_eq!(st.sel, PcbSel::Graphic(0));
    }

    #[test]
    fn a_polygon_needs_three_corners_and_a_bezier_keeps_whole_segments() {
        let mut pcb = Pcb::default();
        let mut st = PcbState::new();
        let mut changed = false;
        st.route = vec![pos2(0.0, 0.0), pos2(4.0, 0.0)];
        finish_path(&mut pcb, &mut st, &mut changed);
        st.tool = PcbTool::Shape(ShapeTool::Polygon);
        finish_path(&mut pcb, &mut st, &mut changed);
        assert!(pcb.graphics.is_empty(), "two corners are not a polygon");
        st.tool = PcbTool::Shape(ShapeTool::Bezier);
        st.route = (0..6).map(|k| pos2(k as f32, 0.0)).collect();
        finish_path(&mut pcb, &mut st, &mut changed);
        let BoardShapeKind::Bezier { points } = &pcb.graphics[0].shape else {
            panic!("a bezier")
        };
        assert_eq!(points.len(), 4, "a trailing control point is dropped");
    }

    #[test]
    fn a_note_is_found_in_its_box_and_moves_with_its_corner() {
        let mut pcb = Pcb::default();
        pcb.notes.push(BoardNote {
            locked: false,
            min: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            max: [Nm::from_mm(20.0), Nm::from_mm(14.0)],
            text: "n".into(),
            style: None,
        });
        assert_eq!(note_hits(&pcb, pos2(15.0, 12.0), 0.0).first().copied(), Some(PcbSel::Note(0)));
        assert_eq!(note_hits(&pcb, pos2(25.0, 12.0), 0.0).first().copied(), None);
        assert!(drag_to(&mut pcb, PcbSel::Note(0), [Nm::from_mm(12.0), Nm::from_mm(10.0)]));
        assert_eq!(pcb.notes[0].min[0], Nm::from_mm(12.0));
        assert_eq!(pcb.notes[0].max[0], Nm::from_mm(22.0), "the box keeps its size");
    }

    #[test]
    fn a_note_resizes_by_its_south_east_handle_and_keeps_its_corner() {
        let mut pcb = Pcb::default();
        pcb.notes.push(BoardNote {
            locked: false,
            min: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            max: [Nm::from_mm(20.0), Nm::from_mm(14.0)],
            text: "n".into(),
            style: None,
        });
        let mut st = PcbState::new();
        st.sel = PcbSel::Note(0);
        // The south-east handle sits on the corner (20, 14); a press there is a resize.
        let (i, h) = note_handle_at(&pcb, &st, pos2(20.0, 14.0), 0.5).expect("the corner is a handle");
        assert_eq!((i, h), (0, note_resize::Handle::SE));
        let nd = note_resize_start(&pcb, i, h);
        assert_eq!(nd.start, Rect::from_min_max(pos2(10.0, 10.0), pos2(20.0, 14.0)));
        // Dragged to (26, 18) (already snapped by the editor): the north-west corner stays, the box grows.
        let r = note_resize::resize(nd.start, nd.handle, pos2(26.0, 18.0), 1.0);
        assert!(set_note_rect(&mut pcb, 0, r));
        assert_eq!(pcb.notes[0].min, [Nm::from_mm(10.0), Nm::from_mm(10.0)]);
        assert_eq!(pcb.notes[0].max, [Nm::from_mm(26.0), Nm::from_mm(18.0)]);
        assert!(!set_note_rect(&mut pcb, 0, r), "the same box changes nothing (no undo step)");
        // The middle of the box is not a handle: a press there moves the note.
        assert!(note_handle_at(&pcb, &st, pos2(18.0, 14.0), 0.5).is_none());
        // Two selected objects: no handles.
        st.multi = vec![PcbSel::Note(0), PcbSel::Note(0)];
        assert!(note_handle_at(&pcb, &st, pos2(26.0, 18.0), 0.5).is_none());
    }

    #[test]
    fn a_filled_rectangle_is_hit_inside_and_an_open_line_only_on_its_stroke() {
        let filled = pcb_with_graphic(BoardShapeKind::Rect {
            min: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            max: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            filled: true,
            r: crate::units::Nm::ZERO,
        });
        assert_eq!(graphic_hits(&filled, pos2(5.0, 5.0), 0.0).first().copied(), Some(PcbSel::Graphic(0)));
        let open = pcb_with_graphic(BoardShapeKind::Rect {
            min: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            max: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
            filled: false,
            r: crate::units::Nm::ZERO,
        });
        assert_eq!(
            graphic_hits(&open, pos2(5.0, 5.0), 0.0).first().copied(),
            None,
            "the middle of an open box is empty"
        );
        assert_eq!(graphic_hits(&open, pos2(0.0, 5.0), 0.0).first().copied(), Some(PcbSel::Graphic(0)));
    }

    #[test]
    fn the_layer_list_has_copper_of_the_stackup_and_the_non_copper_layers() {
        let pcb = Pcb::default();
        let layers = board_layers(&pcb);
        assert!(layers.contains(&Layer::Top) && layers.contains(&Layer::Bottom));
        assert!(layers.contains(&Layer::TopOverlay) && layers.contains(&Layer::Mechanical(16)));
        for l in layers.iter().filter(|l| l.is_copper()) {
            assert!(pcb.stackup.copper_layers().contains(l), "{} is a copper layer of the stackup", l.name());
        }
    }

    #[test]
    fn every_shape_and_note_roundtrips_through_json() {
        let mm = Nm::from_mm;
        let p = |x: f64, y: f64| [mm(x), mm(y)];
        let shapes = vec![
            BoardShapeKind::Circle {
                c: p(1.0, 2.0),
                r: mm(3.0),
                filled: true,
            },
            BoardShapeKind::Ellipse {
                c: p(1.0, 2.0),
                rx: mm(3.0),
                ry: mm(1.0),
                filled: false,
            },
            BoardShapeKind::EllArc {
                c: p(1.0, 2.0),
                rx: mm(3.0),
                ry: mm(1.0),
                start_deg: 10.0,
                end_deg: 200.0,
            },
            BoardShapeKind::Rect {
                min: p(0.0, 0.0),
                max: p(5.0, 4.0),
                filled: false,
                r: crate::units::Nm::ZERO,
            },
            BoardShapeKind::RoundRect {
                min: p(0.0, 0.0),
                max: p(5.0, 4.0),
                r: mm(1.0),
                filled: true,
            },
            BoardShapeKind::Polygon {
                points: vec![p(0.0, 0.0), p(5.0, 0.0), p(2.0, 3.0)],
                filled: true,
            },
            BoardShapeKind::Bezier {
                points: vec![p(0.0, 0.0), p(1.0, 2.0), p(3.0, 2.0), p(4.0, 0.0)],
            },
        ];
        for shape in shapes {
            let g = BoardGraphic {
                locked: false,
                layer: Layer::Mechanical(4),
                width: mm(0.2),
                shape,
            };
            let json = serde_json::to_string(&g).expect("writes");
            let back: BoardGraphic = serde_json::from_str(&json).expect("reads");
            assert_eq!(back, g, "{json}");
        }
        let n = BoardNote {
            locked: false,
            min: p(1.0, 1.0),
            max: p(9.0, 5.0),
            text: "a\nb".into(),
            style: None,
        };
        let back: BoardNote = serde_json::from_str(&serde_json::to_string(&n).expect("writes")).expect("reads");
        assert_eq!(back, n);
    }

    #[test]
    fn a_filled_round_rectangle_keeps_its_corners_inside_its_box() {
        let mm = Nm::from_mm;
        let k = BoardShapeKind::RoundRect {
            min: [mm(0.0), mm(0.0)],
            max: [mm(10.0), mm(4.0)],
            r: mm(9.0),
            filled: true,
        };
        let (pts, closed) = k.outline_mm();
        assert!(closed);
        // The radius is clamped to half the short side, so no point leaves the box.
        assert!(pts.iter().all(|q| q[0] >= -1e-9 && q[0] <= 10.0 + 1e-9 && q[1] >= -1e-9 && q[1] <= 4.0 + 1e-9));
        assert!(k.is_filled());
    }

    #[test]
    fn a_quarter_turn_swaps_an_ellipses_radii() {
        let mm = Nm::from_mm;
        let mut k = BoardShapeKind::Ellipse {
            c: [mm(0.0), mm(0.0)],
            rx: mm(3.0),
            ry: mm(1.0),
            filled: false,
        };
        k.turn_about([mm(0.0), mm(0.0)], 90.0);
        let BoardShapeKind::Ellipse { rx, ry, .. } = k else {
            panic!("still an ellipse")
        };
        assert_eq!((rx, ry), (mm(1.0), mm(3.0)));
    }

    #[test]
    fn a_rectangle_resizes_by_its_handles_and_keeps_the_opposite_corner() {
        let mut pcb = Pcb::default();
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: Nm::from_mm(0.2),
            shape: BoardShapeKind::Rect {
                min: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
                max: [Nm::from_mm(20.0), Nm::from_mm(14.0)],
                filled: false,
                r: Nm::ZERO,
            },
        });
        let mut st = PcbState::new();
        st.sel = PcbSel::Graphic(0);
        let (i, h) = shape_handle_at(&pcb, &st, pos2(20.0, 14.0), 0.5).expect("the corner is a handle");
        assert_eq!((i, h), (0, note_resize::Handle::SE));
        let nd = shape_resize_start(&pcb, i, h);
        let r = note_resize::resize(nd.start, nd.handle, pos2(26.0, 18.0), 1.0);
        assert!(set_resize_rect(&mut pcb, &nd, r));
        let BoardShapeKind::Rect { min, max, .. } = &pcb.graphics[0].shape else {
            panic!("still a rectangle")
        };
        assert_eq!((*min, *max), ([Nm::from_mm(10.0), Nm::from_mm(10.0)], [Nm::from_mm(26.0), Nm::from_mm(18.0)]));
        assert!(!set_resize_rect(&mut pcb, &nd, r), "the same box changes nothing (no second undo step)");
    }

    #[test]
    fn a_rectangle_without_a_radius_reads_as_square_and_a_radius_rounds_its_outline() {
        // A file saved before the corner radius has no "r": it reads as 0.
        let old: BoardShapeKind = serde_json::from_str(r#"{"Rect":{"min":[0,0],"max":[10000000,5000000],"filled":false}}"#).expect("an old rectangle");
        let BoardShapeKind::Rect { r, .. } = old else { panic!("a rectangle") };
        assert_eq!(r, Nm::ZERO);
        let square = pcb_with_graphic(BoardShapeKind::Rect {
            min: [Nm::ZERO; 2],
            max: [Nm::from_mm(10.0), Nm::from_mm(5.0)],
            filled: false,
            r: Nm::ZERO,
        });
        assert_eq!(outline_pos(&square.graphics[0].shape).0.len(), 4);
        let rounded = pcb_with_graphic(BoardShapeKind::Rect {
            min: [Nm::ZERO; 2],
            max: [Nm::from_mm(10.0), Nm::from_mm(5.0)],
            filled: false,
            r: Nm::from_mm(1.0),
        });
        let (pts, closed) = outline_pos(&rounded.graphics[0].shape);
        assert!(closed && pts.len() > 8, "four corner arcs");
        // The corner radius is kept to half the shorter side.
        let big = BoardShapeKind::Rect {
            min: [Nm::ZERO; 2],
            max: [Nm::from_mm(10.0), Nm::from_mm(4.0)],
            filled: false,
            r: Nm::from_mm(9.0),
        };
        let (bp, _) = big.outline_mm();
        assert!(bp.iter().all(|q| q[0] >= -1e-6 && q[0] <= 10.0 + 1e-6 && q[1] >= -1e-6 && q[1] <= 4.0 + 1e-6));
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;
    use crate::canvas::note_resize::resize_ratio;
    use crate::pcb::edit::{delete_selected, undo};
    use crate::pcb::PcbState;

    /// A 48 x 24 pixel picture, as base64 PNG bytes.
    fn png_b64() -> String {
        let img = image::RgbaImage::from_fn(48, 24, |x, y| image::Rgba([(x * 5) as u8, 90, (y * 9) as u8, 255]));
        let mut cur = std::io::Cursor::new(vec![]);
        img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        base64_encode(&cur.into_inner())
    }

    fn board_with_picture() -> Pcb {
        let mut pcb = Pcb::default();
        pcb.graphics.push(BoardGraphic {
            locked: false,
            layer: Layer::TopOverlay,
            width: Nm::from_mm(0.2),
            shape: BoardShapeKind::Image {
                min: [Nm::from_mm(10.0), Nm::from_mm(10.0)],
                max: [Nm::from_mm(58.0), Nm::from_mm(34.0)],
                rot: 0,
                keep_aspect: true,
                px: [48, 24],
                name: "logo.png".into(),
                data: png_b64(),
                border: false,
            },
        });
        pcb
    }

    #[test]
    fn a_board_picture_resizes_by_its_corner_and_keeps_its_shape() {
        let mut pcb = board_with_picture();
        let mut st = PcbState::new();
        st.sel = PcbSel::Graphic(0);
        let (i, h) = shape_handle_at(&pcb, &st, pos2(58.0, 34.0), 0.5).expect("the south-east handle");
        let nd = shape_resize_start(&pcb, i, h);
        assert_eq!(nd.ratio, Some(0.5));
        let r = resize_ratio(nd.start, nd.handle, pos2(70.0, 34.0), 1.0, nd.ratio);
        assert!(set_resize_rect(&mut pcb, &nd, r));
        let BoardShapeKind::Image { min, max, .. } = &pcb.graphics[0].shape else {
            panic!("a picture")
        };
        let (w, hgt) = (max[0].mm64() - min[0].mm64(), max[1].mm64() - min[1].mm64());
        assert!((hgt - w * 0.5).abs() < 1e-3, "w {w} h {hgt}");
        assert!((w - 60.0).abs() < 1e-3, "the dragged corner sets the size");
    }

    #[test]
    fn a_board_picture_deletes_and_undo_brings_it_back() {
        let mut pcb = board_with_picture();
        let mut st = PcbState::new();
        st.sel = PcbSel::Graphic(0);
        assert!(delete_selected(&mut pcb, &mut st));
        assert!(pcb.graphics.is_empty());
        assert!(undo(&mut pcb, &mut st));
        assert!(matches!(pcb.graphics.first().map(|g| &g.shape), Some(BoardShapeKind::Image { .. })));
    }

    #[test]
    fn a_board_picture_is_an_other_object_in_the_selection_filter() {
        let name = super::super::props_board::FILTERS[super::super::props_board::filter_slot(PcbSel::Graphic(0))];
        assert_eq!(name, "Other");
    }

    #[test]
    fn a_board_picture_prints_to_pdf_and_svg() {
        let pcb = board_with_picture();
        let page = crate::output::plot::plot_board(&pcb, &[Layer::TopOverlay], false);
        assert!(page.prims.iter().any(|p| matches!(p, crate::output::plot::Prim::Image { .. })));
        let pdf = String::from_utf8_lossy(&crate::output::pdf::write(std::slice::from_ref(&page), "t")).into_owned();
        assert!(pdf.contains("/Subtype /Image") && pdf.contains("/DCTDecode"));
        let svg = crate::output::svg::write(&page);
        assert!(svg.contains("<image ") && svg.contains("data:image/jpeg;base64,"));
    }
}
