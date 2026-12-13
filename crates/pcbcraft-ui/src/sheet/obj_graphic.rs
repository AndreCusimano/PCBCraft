//! Notes (boxes with wrapped text) and drawing objects (lines, rectangles, polygons, ellipses and
//! arcs). They carry no electrical meaning.

use super::draw::{min_text_px, on_screen, pts_seen, Pass, SchColors, PASSES};
use super::geom::{p2, seg_dist};
use super::{NoteDrag, Sel, SheetState, View};
use crate::canvas::note_resize;
use crate::model::*;
use eframe::egui::epaint::Vertex;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Context, FontId, Id, Mesh, Painter, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions, Vec2};

const ELLIPSE_STEPS: usize = 48;
/// Edge of a note (sticky-note amber) and its folded corner: the fold's size in sheet units, its fill.
const NOTE_EDGE: Color32 = Color32::from_rgb(0xc9, 0x93, 0x1a);
const NOTE_FOLD: f32 = 6.0;
/// Size of a collapsed note's icon at its top-left corner, in sheet units.
const COLLAPSED_W: f32 = 6.0;
const COLLAPSED_H: f32 = 7.5;
const NOTE_FOLD_FILL: Color32 = Color32::from_rgb(0xf3, 0xe2, 0x9a);
const ARC_STEPS: usize = 32;

pub fn note_rect(n: &SchNote) -> Rect {
    Rect::from_min_max(p2(n.min), p2(n.max))
}

/// The handle of the selected note under the sheet point `w` (within `tol`): the note's index and the handle. Only a
/// lone selected note has handles.
pub(super) fn note_handle_at(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> Option<(usize, note_resize::Handle)> {
    let Sel::Note(i) = st.sel else { return None };
    if !st.multi.is_empty() {
        return None;
    }
    let h = note_resize::handle_at(note_rect(sheet.notes.get(i)?), w, tol)?;
    Some((i, h))
}

/// A picture resized by one of its handles: the drawing, the handle, the box at the start of the drag, the height
/// per unit of width the box keeps (None: free), and the sheet before the first move (the undo step).
pub struct PicDrag {
    pub idx: usize,
    pub handle: note_resize::Handle,
    pub start: Rect,
    pub ratio: Option<f32>,
    pub before: Option<Sheet>,
}

/// The handle of the lone selected picture under the sheet point `w` (within `tol`): the drawing's index and handle.
pub fn pic_handle_at(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> Option<(usize, note_resize::Handle)> {
    let Sel::Drawing(i) = st.sel else { return None };
    if !st.multi.is_empty() {
        return None;
    }
    let (SchDrawing::Image { min, max, .. } | SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. }) = sheet.drawings.get(i)? else {
        return None;
    };
    let h = note_resize::handle_at(Rect::from_min_max(p2(*min), p2(*max)), w, tol)?;
    Some((i, h))
}

/// The resize of picture `i` by handle `h`. A corner keeps the picture's shape (the default); an edge keeps it only
/// when the picture's Keep aspect is on.
pub fn pic_drag_start(sheet: &Sheet, i: usize, h: note_resize::Handle) -> PicDrag {
    let (min, max) = match &sheet.drawings[i] {
        SchDrawing::Image { min, max, .. } | SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. } => (*min, *max),
        _ => unreachable!("a box"),
    };
    let corner = matches!(
        h,
        note_resize::Handle::NW | note_resize::Handle::NE | note_resize::Handle::SE | note_resize::Handle::SW
    );
    // Only a picture keeps a shape; a rectangle or round rectangle resizes freely.
    let ratio = match &sheet.drawings[i] {
        SchDrawing::Image { rot, px, keep_aspect, .. } if corner || *keep_aspect => note_resize::picture_ratio(*px, *rot),
        _ => None,
    };
    PicDrag {
        idx: i,
        handle: h,
        start: Rect::from_min_max(p2(min), p2(max)),
        ratio,
        before: Some(sheet.clone()),
    }
}

/// The drag that resizes note `i` by handle `h`: the box as it is now, and the sheet before the first move.
pub(super) fn note_drag_start(sheet: &Sheet, i: usize, h: note_resize::Handle) -> NoteDrag {
    NoteDrag {
        idx: i,
        handle: h,
        start: note_rect(&sheet.notes[i]),
        before: Some(sheet.clone()),
    }
}

/// One pass (`Pass`) of a note: its box fill, its outline, or its text.
pub fn draw_note(pt: &Painter, v: &View, n: &SchNote, c: &SchColors, scope: &crate::project::params::ParamScope, pass: Pass) {
    let r = note_rect(n);
    if !on_screen(pt, v, r) {
        return;
    }
    let corners = || -> Vec<Pos2> {
        [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()]
            .iter()
            .map(|&q| v.to_screen(q))
            .collect()
    };
    // The note's own fill and border colours (None: the sheet's note fill and the amber edge).
    let paper = n.fill.map(crate::ui_kit::rgb_colour).unwrap_or(c.note_fill);
    let edge = n.border.map(crate::ui_kit::rgb_colour).unwrap_or(NOTE_EDGE);
    if n.collapsed {
        // Collapsed: only a small note icon at the top-left corner (the box still takes clicks, as before).
        if let Pass::Line = pass {
            let icon = Rect::from_min_size(r.min, vec2(COLLAPSED_W, COLLAPSED_H));
            let zoom = v.zoom.clamp(1.0, 2.0);
            let ic = [icon.left_top(), icon.right_top(), icon.right_bottom(), icon.left_bottom()]
                .iter()
                .map(|&q| v.to_screen(q))
                .collect::<Vec<_>>();
            pt.add(Shape::convex_polygon(ic, paper, Stroke::new(zoom, edge)));
            let lines = (1..=2).map(|k| {
                let y = icon.min.y + COLLAPSED_H * (0.3 + 0.2 * k as f32);
                [v.to_screen(pos2(icon.min.x + 1.5, y)), v.to_screen(pos2(icon.max.x - 1.5, y))]
            });
            for l in lines {
                pt.line_segment(l, Stroke::new(zoom, edge));
            }
        }
        return;
    }
    match pass {
        Pass::Fill => {
            pt.add(Shape::convex_polygon(corners(), paper, Stroke::NONE));
            return;
        }
        Pass::Line => {
            // A sticky note: an amber edge and a folded top-right corner, so a note stands out from the sheet's objects.
            let zoom = v.zoom.clamp(1.0, 2.0);
            pt.add(Shape::closed_line(corners(), Stroke::new(1.5 * zoom, edge)));
            let k = NOTE_FOLD.min(r.width() * 0.5).min(r.height() * 0.5);
            let at = |x: f32, y: f32| v.to_screen(pos2(x, y));
            let fold = [at(r.max.x - k, r.min.y), at(r.max.x - k, r.min.y + k), at(r.max.x, r.min.y + k)];
            pt.add(Shape::convex_polygon(vec![fold[0], fold[2], fold[1]], NOTE_FOLD_FILL, Stroke::new(zoom, edge)));
            return;
        }
        Pass::Text => {}
    }
    // The text never leaves the box: what does not fit is hidden at its edges.
    let sr = Rect::from_two_pos(v.to_screen(r.min), v.to_screen(r.max)).shrink(1.0);
    let clipped = pt.with_clip_rect(sr.intersect(pt.clip_rect()));
    let pt = &clipped;
    let text = crate::project::params::expand(&n.text, scope);
    let Some(s) = &n.style else {
        let px = 8.0 * v.zoom;
        if px >= min_text_px() && !text.is_empty() {
            let wrap = ((r.width() - 4.0) * v.zoom).max(1.0);
            let (galley, scale) = crate::lod::layout_ob(pt, &text, &FontId::proportional(px), c.label, wrap);
            crate::lod::paint_scaled(pt, v.to_screen(r.min + vec2(2.0, 2.0)), &galley, scale);
        }
        return;
    };
    // With a style the text block sits in the box at the chosen anchor (lines aligned to the anchor's column).
    let size = super::text_style::size_or(Some(s), 8.0);
    let px = size * v.zoom;
    if px < min_text_px() || text.is_empty() {
        return;
    }
    let wrap = ((r.width() - 4.0) * v.zoom).max(1.0);
    let halign = match s.align {
        TbAlign::Left => eframe::egui::Align::Min,
        TbAlign::Center => eframe::egui::Align::Center,
        TbAlign::Right => eframe::egui::Align::Max,
    };
    let (galley, scale) = crate::lod::layout_aligned_ob(
        pt,
        &text,
        &super::text_style::font_id(s, px),
        super::text_style::colour(s, c.label),
        wrap,
        halign,
    );
    let block = galley.size() * scale;
    let x = match s.align {
        TbAlign::Left => r.min.x + 2.0,
        TbAlign::Center => r.center().x,
        TbAlign::Right => r.max.x - 2.0,
    };
    let y = match s.valign {
        TbVAlign::Top => r.min.y + 2.0,
        TbVAlign::Middle => r.center().y,
        TbVAlign::Bottom => r.max.y - 2.0,
    };
    let inner = pos2(x, y);
    let top_left = v.to_screen(inner) - super::text_style::anchor_offset(s.align, s.valign, block.x, block.y);
    if s.italic {
        crate::lod::paint_slanted(pt, top_left, &galley, scale, 0.0, super::text_style::ITALIC_SKEW);
    } else {
        crate::lod::paint_scaled(pt, top_left, &galley, scale);
    }
}

/// Points of a drawing in sheet coordinates. Curves are sampled; a rectangle gives its corners.
pub fn world_points(d: &SchDrawing) -> Vec<Pos2> {
    if let Some(pts) = d.new_kind_points() {
        return pts.into_iter().map(p2).collect();
    }
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } => points.iter().map(|q| p2(*q)).collect(),
        SchDrawing::Rect { min, max, .. } => vec![pos2(min[0], min[1]), pos2(max[0], min[1]), pos2(max[0], max[1]), pos2(min[0], max[1])],
        SchDrawing::Ellipse { c, r, .. } => (0..ELLIPSE_STEPS)
            .map(|i| {
                let a = std::f32::consts::TAU * i as f32 / ELLIPSE_STEPS as f32;
                pos2(c[0] + r[0] * a.cos(), c[1] + r[1] * a.sin())
            })
            .collect(),
        SchDrawing::Arc { c, r, start_deg, end_deg, .. } => (0..=ARC_STEPS)
            .map(|i| {
                let a = (start_deg + (end_deg - start_deg) * i as f32 / ARC_STEPS as f32).to_radians();
                pos2(c[0] + r * a.cos(), c[1] + r * a.sin())
            })
            .collect(),
        // The kinds of format 25 returned above.
        _ => vec![],
    }
}

/// Closed shapes have an outline that joins its last point to its first.
pub(super) fn is_closed(d: &SchDrawing) -> bool {
    matches!(
        d,
        SchDrawing::Rect { .. }
            | SchDrawing::Polygon { .. }
            | SchDrawing::Ellipse { .. }
            | SchDrawing::Circle { .. }
            | SchDrawing::RoundRect { .. }
            | SchDrawing::Image { .. }
    )
}

fn is_filled(d: &SchDrawing) -> bool {
    match d {
        SchDrawing::Rect { filled, .. } | SchDrawing::Polygon { filled, .. } | SchDrawing::Ellipse { filled, .. } => *filled,
        SchDrawing::Circle { filled, .. } | SchDrawing::RoundRect { filled, .. } => *filled,
        // A picture is solid: a click anywhere in its box picks it.
        SchDrawing::Image { .. } => true,
        _ => false,
    }
}

/// The line width, own colour and extra settings of a drawing.
pub fn meta(d: &SchDrawing) -> Option<(f32, Option<[u8; 3]>, &DrawExt)> {
    match d {
        SchDrawing::Line { width, color, ext, .. }
        | SchDrawing::Rect { width, color, ext, .. }
        | SchDrawing::Polygon { width, color, ext, .. }
        | SchDrawing::Ellipse { width, color, ext, .. }
        | SchDrawing::Arc { width, color, ext, .. }
        | SchDrawing::Circle { width, color, ext, .. }
        | SchDrawing::EllArc { width, color, ext, .. }
        | SchDrawing::RoundRect { width, color, ext, .. }
        | SchDrawing::Bezier { width, color, ext, .. } => Some((*width, *color, ext)),
        SchDrawing::Image { .. } => None,
    }
}

/// The line width (sheet units, None = the sheet's default width) and the colour of a drawing: its own colour
/// when it has one, else `col`.
fn stroke_of(d: &SchDrawing, col: Color32) -> (Option<f32>, Color32) {
    match meta(d) {
        Some((w, color, _)) => (Some(w), color.map(|[r, g, b]| Color32::from_rgb(r, g, b)).unwrap_or(col)),
        None => (None, col),
    }
}

/// The fill of a filled shape: its fill colour when set (half see-through when transparent), else the line colour
/// faded as before.
fn fill_of(d: &SchDrawing, col: Color32) -> Color32 {
    let ext = meta(d).map(|m| m.2.clone()).unwrap_or_default();
    match ext.fill_color {
        Some(c) => {
            let base = Color32::from_rgb(c[0], c[1], c[2]);
            if ext.transparent {
                base.gamma_multiply(0.5)
            } else {
                base
            }
        }
        None if ext.transparent => col.gamma_multiply(0.125),
        None => col.gamma_multiply(0.25),
    }
}

/// Draws an outline path in the drawing's line style: solid, dashed or dotted.
fn outline(pt: &Painter, path: Vec<Pos2>, closed: bool, stroke: Stroke, style: LineStyle, zoom: f32) {
    if style == LineStyle::Solid {
        pt.add(if closed {
            Shape::closed_line(path, stroke)
        } else {
            Shape::line(path, stroke)
        });
        return;
    }
    let mut path = path;
    if closed {
        if let Some(&first) = path.first() {
            path.push(first);
        }
    }
    let (dash, gap) = if style == LineStyle::Dashed { (4.0, 3.0) } else { (1.0, 2.0) };
    pt.extend(Shape::dashed_line(&path, stroke, dash * zoom, gap * zoom));
}

pub fn drawing_bbox(d: &SchDrawing) -> Rect {
    Rect::from_points(&world_points(d))
}

/// Even-odd ray test: is `w` inside the polygon `pts`?
fn point_in_poly(pts: &[Pos2], w: Pos2) -> bool {
    let n = pts.len();
    if n < 3 {
        return false;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (pts[i], pts[j]);
        if (a.y > w.y) != (b.y > w.y) && w.x < (b.x - a.x) * (w.y - a.y) / (b.y - a.y) + a.x {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// True when `w` is on the outline of the drawing, or inside a filled closed shape.
pub fn drawing_hit(d: &SchDrawing, w: Pos2, tol: f32) -> bool {
    let pts = world_points(d);
    let closed = is_closed(d);
    let on_outline = if closed {
        (0..pts.len()).any(|i| seg_dist(w, pts[i], pts[(i + 1) % pts.len()]) <= tol)
    } else {
        pts.windows(2).any(|s| seg_dist(w, s[0], s[1]) <= tol)
    };
    on_outline || (closed && is_filled(d) && point_in_poly(&pts, w))
}

/// Draws a drawing object in all its passes (fill, then outline).
pub fn draw_drawing(pt: &Painter, v: &View, d: &SchDrawing, col: Color32) {
    for pass in PASSES {
        draw_drawing_pass(pt, v, d, col, pass);
    }
}

/// One pass (`Pass`) of a drawing object: the fill of a filled closed shape, or its outline and line.
/// Drawings carry no text.
pub fn draw_drawing_pass(pt: &Painter, v: &View, d: &SchDrawing, col: Color32, pass: Pass) {
    if pass == Pass::Text {
        return;
    }
    let pts: Vec<Pos2> = world_points(d).into_iter().map(|q| v.to_screen(q)).collect();
    if !pts_seen(pt, &pts) {
        return;
    }
    if let SchDrawing::Image { rot, name, data, border, .. } = d {
        // A picture is drawn in the fill pass (under the lines); its outline is the picture's own edge, or a thin
        // border when the picture has one.
        if pass == Pass::Fill && pts.len() == 4 {
            draw_picture(pt, [pts[0], pts[1], pts[2], pts[3]], *rot, data, name, col);
        } else if pass != Pass::Fill && *border && pts.len() == 4 {
            pt.add(Shape::closed_line(pts.clone(), Stroke::new(1.0_f32, col)));
        }
        return;
    }
    let (line, col) = stroke_of(d, col);
    let width = match line {
        Some(w) => (w * v.zoom).clamp(1.0, 4.0),
        None => v.zoom.clamp(1.0, 2.0),
    };
    let stroke = Stroke::new(width, col);
    let style = meta(d).map(|m| m.2.line_style).unwrap_or_default();
    match (pass, is_closed(d), is_filled(d)) {
        (Pass::Fill, true, true) => fill_polygon(pt, &pts, fill_of(d, col)),
        (Pass::Fill, _, _) => {}
        (_, closed, _) => outline(pt, pts, closed, stroke, style, v.zoom.clamp(1.0, 2.0)),
    }
}

/// Cross product of (b - a) and (c - a): positive when a, b, c turn counter-clockwise.
fn turn(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// Triangles of a simple polygon (concave or convex, either winding), by ear clipping. Returns
/// index triples into `pts`; together they cover the polygon's area exactly. Fewer than three
/// points give nothing. A self-intersecting outline may leave part of its area uncovered.
pub fn triangulate(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return vec![];
    }
    let area2: f32 = (0..n).map(|i| turn([0.0, 0.0], pts[i], pts[(i + 1) % n])).sum();
    // Work counter-clockwise: an ear is a convex corner with no other vertex inside its triangle.
    let mut idx: Vec<usize> = (0..n).collect();
    if area2 < 0.0 {
        idx.reverse();
    }
    let mut out = vec![];
    while idx.len() > 3 {
        let m = idx.len();
        let ear = (0..m).find(|&i| {
            let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
            let (a, b, c) = (pts[ia], pts[ib], pts[ic]);
            if turn(a, b, c) <= 0.0 {
                return false;
            }
            !idx.iter().any(|&j| {
                let p = pts[j];
                j != ia && j != ib && j != ic && p != a && p != b && p != c && {
                    // Inside or on the edges of abc (counter-clockwise triangle).
                    turn(a, b, p) >= 0.0 && turn(b, c, p) >= 0.0 && turn(c, a, p) >= 0.0
                }
            })
        });
        let Some(i) = ear else {
            // No ear: a flat corner (repeated or straight point) adds no area, so it goes. Otherwise
            // the outline crosses itself and the rest is left out.
            let m = idx.len();
            match (0..m).find(|&i| turn(pts[idx[(i + m - 1) % m]], pts[idx[i]], pts[idx[(i + 1) % m]]).abs() <= 1e-6) {
                Some(i) => {
                    idx.remove(i);
                    continue;
                }
                None => break,
            }
        };
        let m = idx.len();
        out.push([idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]]);
        idx.remove(i);
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// Fills a polygon of any simple shape (concave included) with one colour. A convex fill would
/// cover the notches of a concave outline.
pub fn fill_polygon(pt: &Painter, pts: &[Pos2], col: Color32) {
    let coords: Vec<[f32; 2]> = pts.iter().map(|q| [q.x, q.y]).collect();
    let tris = triangulate(&coords);
    if tris.is_empty() {
        return;
    }
    let mut mesh = Mesh::default();
    for q in pts {
        mesh.colored_vertex(*q, col);
    }
    for [a, b, c] in tris {
        mesh.add_triangle(a as u32, b as u32, c as u32);
    }
    pt.add(Shape::mesh(mesh));
}

/// Delete with segment `k` of drawn line or polygon `di` selected: a line splits into the pieces on either side (a
/// piece of one point goes), a polygon opens into a line there (`wire_edit::split_at_segment`). The pieces keep the
/// drawing's look. False when there is no such segment.
pub fn delete_path_segment(sheet: &mut Sheet, di: usize, k: usize) -> bool {
    let Some(d) = sheet.drawings.get(di).cloned() else { return false };
    let (pts, closed, width, color, ext) = match d {
        SchDrawing::Line { points, width, color, ext } => (points, false, width, color, ext),
        SchDrawing::Polygon { points, width, color, ext, .. } => (points, true, width, color, ext),
        _ => return false,
    };
    let Some(pieces) = super::wire_edit::split_at_segment(&pts, k, closed) else {
        return false;
    };
    sheet.drawings.remove(di);
    for (at, points) in pieces.into_iter().enumerate() {
        sheet.drawings.insert(
            di + at,
            SchDrawing::Line {
                points,
                width,
                color,
                ext: ext.clone(),
            },
        );
    }
    true
}

/// The corner radii of a rectangle (0, 0) or a round rectangle; None for the other kinds.
pub fn corner_radius(d: &SchDrawing) -> Option<(f32, f32)> {
    match d {
        SchDrawing::Rect { .. } => Some((0.0, 0.0)),
        SchDrawing::RoundRect { rx, ry, .. } => Some((*rx, *ry)),
        _ => None,
    }
}

/// Sets the corner radii of a rectangle: the Rectangle command has one shape, and its radius decides the kind kept
/// in the file. A radius above 0 makes a `RoundRect`, both radii 0 a plain `Rect` again; the box, line and fill stay.
/// Negative radii count as 0. False when `d` is no rectangle or nothing changed.
pub fn set_corner_radius(d: &mut SchDrawing, rx: f32, ry: f32) -> bool {
    let (rx, ry) = (rx.max(0.0), ry.max(0.0));
    let next = match d.clone() {
        SchDrawing::Rect {
            min,
            max,
            filled,
            width,
            color,
            ext,
        } if rx > 0.0 || ry > 0.0 => SchDrawing::RoundRect {
            min,
            max,
            rx,
            ry,
            filled,
            width,
            color,
            ext,
        },
        SchDrawing::RoundRect {
            min,
            max,
            filled,
            width,
            color,
            ext,
            ..
        } if rx <= 0.0 && ry <= 0.0 => SchDrawing::Rect {
            min,
            max,
            filled,
            width,
            color,
            ext,
        },
        SchDrawing::RoundRect {
            min,
            max,
            filled,
            width,
            color,
            ext,
            ..
        } => SchDrawing::RoundRect {
            min,
            max,
            rx,
            ry,
            filled,
            width,
            color,
            ext,
        },
        _ => return false,
    };
    let changed = next != *d;
    *d = next;
    changed
}

pub fn translate_drawing(d: &mut SchDrawing, by: Vec2) {
    let mv = |q: &mut [f32; 2]| {
        q[0] += by.x;
        q[1] += by.y;
    };
    match d {
        SchDrawing::Line { points, .. } | SchDrawing::Polygon { points, .. } => points.iter_mut().for_each(mv),
        SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. } | SchDrawing::Image { min, max, .. } => {
            mv(min);
            mv(max);
        }
        SchDrawing::Ellipse { c, .. } | SchDrawing::Arc { c, .. } | SchDrawing::Circle { c, .. } | SchDrawing::EllArc { c, .. } => mv(c),
        SchDrawing::Bezier { points, .. } => points.iter_mut().for_each(mv),
    }
}

// ---------------------------------------------------------------- pictures

/// A picture chosen for placement: the file's name, the base64 of its bytes and its size in pixels.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    pub name: String,
    pub data: String,
    pub px: [u32; 2],
}

/// The picture in file `path` (PNG or JPEG). The error text is the message to show.
pub fn load_picture(path: &std::path::Path) -> Result<Picture, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    let px = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .ok_or_else(|| "The file is not a PNG or JPEG picture".to_string())?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Picture {
        name,
        data: base64_encode(&bytes),
        px: [px.0, px.1],
    })
}

/// A file dialog for a PNG or JPEG picture. None when the person cancels; `Some(Err)` when the file is not usable.
pub fn pick_picture() -> Option<Result<Picture, String>> {
    let path = rfd::FileDialog::new()
        .set_title("Choose a picture")
        .add_filter("Pictures", &["png", "jpg", "jpeg"])
        .pick_file()?;
    Some(load_picture(&path))
}

/// The box of a picture placed from the corners `a` and `b`. With `keep_aspect` the height follows the width
/// at the picture's pixel ratio (the second corner sets the direction). `rot` odd turns the box.
pub fn picture_box(a: Pos2, b: Pos2, px: [u32; 2], keep_aspect: bool, rot: u8) -> (Pos2, Pos2) {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    let (w, mut h) = (dx, dy);
    if keep_aspect && px[0] > 0 && px[1] > 0 {
        // The height per unit of width: the picture's own, or its inverse when it is turned a quarter.
        let ratio = px[1] as f32 / px[0] as f32;
        h = if rot % 2 == 1 { w / ratio } else { w * ratio };
    }
    let sx = if b.x < a.x { -1.0 } else { 1.0 };
    let sy = if b.y < a.y { -1.0 } else { 1.0 };
    let far = pos2(a.x + sx * w, a.y + sy * h);
    (pos2(a.x.min(far.x), a.y.min(far.y)), pos2(a.x.max(far.x), a.y.max(far.y)))
}

/// The far corner of a picture placed at its native size from `a`: 300 dpi, and a schematic unit is 10 mil, so one
/// pixel is a third of a unit. A quarter turn swaps the sides.
pub fn native_corner(a: Pos2, px: [u32; 2], rot: u8) -> Pos2 {
    let (w, h) = if rot % 2 == 1 { (px[1], px[0]) } else { (px[0], px[1]) };
    a + vec2(w as f32 / 3.0, h as f32 / 3.0)
}

/// Where a picture's texture corners go: displayed corner k (top-left, top-right, bottom-right, bottom-left)
/// shows texture corner `k - rot`.
const TEX_CORNERS: [Pos2; 4] = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)];

/// A picture in the four corners of its box (top-left, top-right, bottom-right, bottom-left on screen), turned `rot`
/// quarter turns. Also used by the board's 2D view.
pub(crate) fn draw_picture(pt: &Painter, corners: [Pos2; 4], rot: u8, data: &str, name: &str, col: Color32) {
    match texture_of(pt.ctx(), data, name) {
        Some(tex) => {
            let mut mesh = Mesh::with_texture(tex.id());
            for (k, q) in corners.iter().enumerate() {
                let uv = TEX_CORNERS[(k + 4 - rot as usize % 4) % 4];
                mesh.vertices.push(Vertex {
                    pos: *q,
                    uv,
                    color: Color32::WHITE,
                });
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            pt.add(Shape::mesh(mesh));
        }
        None => {
            // Not a picture this build can draw: the box with the file name.
            pt.add(Shape::closed_line(corners.to_vec(), Stroke::new(1.0_f32, col)));
            pt.text(corners[0] + vec2(2.0, 2.0), Align2::LEFT_TOP, name, FontId::proportional(10.0), col);
        }
    }
}

/// The texture of a picture given as base64 bytes, decoded once and kept in the egui memory (a failure too).
pub(crate) fn texture_of(ctx: &Context, data: &str, name: &str) -> Option<TextureHandle> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    let key = Id::new(("sch_picture_texture", h.finish()));
    if let Some(cached) = ctx.data_mut(|d| d.get_temp::<Option<TextureHandle>>(key)) {
        return cached;
    }
    let tex = (|| {
        let bytes = base64_decode(data)?;
        let rgba = image::load_from_memory(&bytes).ok()?.to_rgba8();
        let (w, hgt) = rgba.dimensions();
        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, hgt as usize], rgba.as_raw());
        Some(ctx.load_texture(name.to_string(), ci, TextureOptions::LINEAR))
    })();
    ctx.data_mut(|d| d.insert_temp(key, tex.clone()));
    tex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rectangle_outline_and_fill() {
        let outline = SchDrawing::Rect {
            color: None,
            ext: Default::default(),
            width: 1.0,
            min: [0.0, 0.0],
            max: [100.0, 50.0],
            filled: false,
        };
        assert!(drawing_hit(&outline, pos2(50.0, 0.5), 1.0));
        assert!(!drawing_hit(&outline, pos2(50.0, 25.0), 1.0));
        let filled = SchDrawing::Rect {
            color: None,
            ext: Default::default(),
            width: 1.0,
            min: [0.0, 0.0],
            max: [100.0, 50.0],
            filled: true,
        };
        assert!(drawing_hit(&filled, pos2(50.0, 25.0), 1.0));
    }

    #[test]
    fn line_and_polygon_hits() {
        let line = SchDrawing::Line {
            color: None,
            ext: Default::default(),
            points: vec![[0.0, 0.0], [10.0, 10.0]],
            width: 1.0,
        };
        assert!(drawing_hit(&line, pos2(5.0, 5.2), 0.5));
        let tri = SchDrawing::Polygon {
            color: None,
            ext: Default::default(),
            width: 1.0,
            points: vec![[0.0, 0.0], [40.0, 0.0], [0.0, 40.0]],
            filled: true,
        };
        assert!(drawing_hit(&tri, pos2(5.0, 5.0), 0.5));
        assert!(!drawing_hit(&tri, pos2(30.0, 30.0), 0.5));
    }

    #[test]
    fn ellipse_and_arc_hits() {
        let e = SchDrawing::Ellipse {
            color: None,
            ext: Default::default(),
            width: 1.0,
            c: [0.0, 0.0],
            r: [20.0, 10.0],
            filled: false,
        };
        assert!(drawing_hit(&e, pos2(20.0, 0.0), 0.5));
        assert!(!drawing_hit(&e, pos2(0.0, 0.0), 0.5));
        let arc = SchDrawing::Arc {
            color: None,
            ext: Default::default(),
            width: 1.0,
            c: [0.0, 0.0],
            r: 10.0,
            start_deg: 0.0,
            end_deg: 90.0,
        };
        assert!(drawing_hit(&arc, pos2(0.0, 10.0), 0.5));
        assert!(!drawing_hit(&arc, pos2(-10.0, 0.0), 0.5));
    }

    #[test]
    fn a_rectangle_corner_radius_round_trips_through_the_round_rectangle() {
        let ext = DrawExt {
            line_style: LineStyle::Dashed,
            ..DrawExt::default()
        };
        let rect = SchDrawing::Rect {
            color: Some([1, 2, 3]),
            ext: ext.clone(),
            width: 2.0,
            min: [0.0, 0.0],
            max: [40.0, 20.0],
            filled: true,
        };
        let mut d = rect.clone();
        assert_eq!(corner_radius(&d), Some((0.0, 0.0)));
        assert!(set_corner_radius(&mut d, 5.0, 5.0));
        assert_eq!(
            d,
            SchDrawing::RoundRect {
                color: Some([1, 2, 3]),
                ext,
                width: 2.0,
                min: [0.0, 0.0],
                max: [40.0, 20.0],
                rx: 5.0,
                ry: 5.0,
                filled: true
            }
        );
        assert!(drawing_hit(&d, pos2(20.0, 10.0), 0.5), "still filled");
        assert!(!drawing_hit(&d, pos2(0.3, 0.3), 0.2), "the corner is round");
        assert!(set_corner_radius(&mut d, 3.0, 4.0));
        assert_eq!(corner_radius(&d), Some((3.0, 4.0)));
        assert!(set_corner_radius(&mut d, 0.0, -1.0));
        assert_eq!(d, rect, "back to the very same rectangle");
        assert!(!set_corner_radius(&mut d, 0.0, 0.0), "no change");
        let mut line = SchDrawing::Line {
            color: None,
            ext: Default::default(),
            points: vec![[0.0, 0.0], [1.0, 1.0]],
            width: 1.0,
        };
        assert!(!set_corner_radius(&mut line, 2.0, 2.0) && corner_radius(&line).is_none());
        // A saved rectangle with a radius reads back as the round rectangle it was.
        let json = serde_json::to_string(&SchDrawing::RoundRect {
            color: None,
            ext: Default::default(),
            width: 1.0,
            min: [0.0, 0.0],
            max: [4.0, 4.0],
            rx: 1.0,
            ry: 1.0,
            filled: false,
        })
        .unwrap();
        assert!(matches!(serde_json::from_str::<SchDrawing>(&json).unwrap(), SchDrawing::RoundRect { rx, .. } if rx == 1.0));
    }

    #[test]
    fn translate_moves_every_point() {
        let mut d = SchDrawing::Arc {
            color: None,
            ext: Default::default(),
            width: 1.0,
            c: [1.0, 1.0],
            r: 5.0,
            start_deg: 0.0,
            end_deg: 90.0,
        };
        translate_drawing(&mut d, vec2(10.0, -2.0));
        let SchDrawing::Arc { c, .. } = d else { unreachable!() };
        assert_eq!(c, [11.0, -1.0]);
    }

    fn shoelace(pts: &[[f32; 2]]) -> f32 {
        let n = pts.len();
        ((0..n).map(|i| turn([0.0, 0.0], pts[i], pts[(i + 1) % n])).sum::<f32>() / 2.0).abs()
    }

    /// Does triangle `t` of `pts` contain `p` (edges included)?
    fn tri_has(pts: &[[f32; 2]], t: [usize; 3], p: [f32; 2]) -> bool {
        let (a, b, c) = (pts[t[0]], pts[t[1]], pts[t[2]]);
        let s = turn(a, b, c).signum();
        turn(a, b, p) * s >= 0.0 && turn(b, c, p) * s >= 0.0 && turn(c, a, p) * s >= 0.0
    }

    #[test]
    fn triangulation_of_a_concave_polygon_keeps_its_area() {
        // An L: 700 units of area, with a notch in the top-right corner.
        let l = [[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [10.0, 10.0], [10.0, 40.0], [0.0, 40.0]];
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 4);
        let sum: f32 = tris.iter().map(|t| turn(l[t[0]], l[t[1]], l[t[2]]).abs() / 2.0).sum();
        assert!((sum - 700.0).abs() < 1e-2, "{sum}");
        assert!((sum - shoelace(&l)).abs() < 1e-2);
        // The notch is outside every triangle; the arm is inside one.
        assert!(!tris.iter().any(|&t| tri_has(&l, t, [30.0, 30.0])));
        assert!(tris.iter().any(|&t| tri_has(&l, t, [5.0, 30.0])));
        // The same shape clockwise.
        let mut rev = l;
        rev.reverse();
        let tris = triangulate(&rev);
        let sum: f32 = tris.iter().map(|t| turn(rev[t[0]], rev[t[1]], rev[t[2]]).abs() / 2.0).sum();
        assert!((sum - 700.0).abs() < 1e-2);
    }

    #[test]
    fn triangulation_of_a_star_and_of_simple_shapes() {
        // A ten-point star (deep notches): 10 corners give 8 triangles, area preserved.
        let star: Vec<[f32; 2]> = (0..10)
            .map(|i| {
                let r = if i % 2 == 0 { 10.0 } else { 4.0 };
                let a = std::f32::consts::TAU * i as f32 / 10.0;
                [50.0 + r * a.cos(), 50.0 + r * a.sin()]
            })
            .collect();
        let tris = triangulate(&star);
        assert_eq!(tris.len(), 8);
        let sum: f32 = tris.iter().map(|t| turn(star[t[0]], star[t[1]], star[t[2]]).abs() / 2.0).sum();
        assert!((sum - shoelace(&star)).abs() < 1e-2, "{sum} vs {}", shoelace(&star));

        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!(triangulate(&square).len(), 2);
        assert!(triangulate(&[[0.0, 0.0], [1.0, 1.0]]).is_empty());
        // A repeated corner adds no area and does not stop the work.
        let dup = [[0.0, 0.0], [10.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let tris = triangulate(&dup);
        let sum: f32 = tris.iter().map(|t| turn(dup[t[0]], dup[t[1]], dup[t[2]]).abs() / 2.0).sum();
        assert!((sum - 100.0).abs() < 1e-2, "{sum}");
    }

    #[test]
    fn note_rect_is_its_corners() {
        let n = SchNote {
            locked: false,
            collapsed: false,
            fill: None,
            border: None,
            min: [10.0, 20.0],
            max: [30.0, 60.0],
            text: "x".into(),
            style: None,
        };
        assert_eq!(note_rect(&n).size(), vec2(20.0, 40.0));
    }

    #[test]
    fn hit_tests_of_the_new_kinds() {
        let circle = SchDrawing::Circle {
            ext: Default::default(),
            c: [0.0, 0.0],
            r: 10.0,
            filled: false,
            width: 1.0,
            color: None,
        };
        assert!(drawing_hit(&circle, pos2(10.0, 0.0), 0.5));
        assert!(!drawing_hit(&circle, pos2(0.0, 0.0), 0.5), "an unfilled circle is hit on its line only");
        let disc = SchDrawing::Circle {
            ext: Default::default(),
            c: [0.0, 0.0],
            r: 10.0,
            filled: true,
            width: 1.0,
            color: None,
        };
        assert!(drawing_hit(&disc, pos2(2.0, 2.0), 0.5));

        let arc = SchDrawing::EllArc {
            ext: Default::default(),
            c: [0.0, 0.0],
            r: [20.0, 10.0],
            start_deg: 0.0,
            end_deg: 90.0,
            width: 1.0,
            color: None,
        };
        assert!(drawing_hit(&arc, pos2(20.0, 0.0), 0.5));
        assert!(!drawing_hit(&arc, pos2(-20.0, 0.0), 0.5), "outside the sweep");

        let rr = SchDrawing::RoundRect {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [40.0, 20.0],
            rx: 5.0,
            ry: 5.0,
            filled: true,
            width: 1.0,
            color: None,
        };
        assert!(drawing_hit(&rr, pos2(20.0, 10.0), 0.5));
        assert!(!drawing_hit(&rr, pos2(0.5, 0.5), 0.2), "the cut corner is outside");

        let bez = SchDrawing::Bezier {
            ext: Default::default(),
            points: vec![[0.0, 0.0], [10.0, 30.0], [20.0, 30.0], [30.0, 0.0]],
            width: 1.0,
            color: None,
        };
        assert!(drawing_hit(&bez, pos2(15.0, 22.5), 0.5));
        assert!(!drawing_hit(&bez, pos2(15.0, 0.0), 0.5));

        let pic = SchDrawing::Image {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [30.0, 15.0],
            rot: 0,
            keep_aspect: true,
            px: [48, 24],
            name: String::new(),
            data: String::new(),
            border: false,
        };
        assert!(drawing_hit(&pic, pos2(15.0, 7.0), 0.5), "a picture is hit inside its box");
        assert!(!drawing_hit(&pic, pos2(40.0, 7.0), 0.5));
    }

    #[test]
    fn bounds_and_moves_follow_the_new_points() {
        let mut bez = SchDrawing::Bezier {
            ext: Default::default(),
            points: vec![[0.0, 0.0], [10.0, 30.0], [20.0, 30.0], [30.0, 0.0]],
            width: 1.0,
            color: None,
        };
        let bb = drawing_bbox(&bez);
        assert!(bb.min.x.abs() < 1e-3 && (bb.max.x - 30.0).abs() < 1e-3 && bb.max.y > 20.0, "{bb:?}");
        translate_drawing(&mut bez, vec2(5.0, 0.0));
        let SchDrawing::Bezier { points, .. } = &bez else { unreachable!() };
        assert_eq!(points[0], [5.0, 0.0]);
        assert_eq!(points[3], [35.0, 0.0]);
        let mut circle = SchDrawing::Circle {
            ext: Default::default(),
            c: [1.0, 1.0],
            r: 5.0,
            filled: false,
            width: 1.0,
            color: None,
        };
        translate_drawing(&mut circle, vec2(10.0, -2.0));
        assert!(matches!(circle, SchDrawing::Circle { c, .. } if c == [11.0, -1.0]));
    }

    #[test]
    fn a_picture_box_keeps_the_pictures_shape_and_turns_with_it() {
        // A 48 x 24 picture dragged out to 100 wide gets 50 high; turned a quarter it is 200 high.
        let (a, b) = (pos2(0.0, 0.0), pos2(100.0, 10.0));
        let (min, max) = picture_box(a, b, [48, 24], true, 0);
        assert_eq!((min, max), (pos2(0.0, 0.0), pos2(100.0, 50.0)));
        let (min, max) = picture_box(a, b, [48, 24], true, 1);
        assert_eq!((min, max), (pos2(0.0, 0.0), pos2(100.0, 200.0)));
        // Without keeping the aspect the box is the corners as dragged, and the direction of the drag is kept.
        let (min, max) = picture_box(pos2(10.0, 10.0), pos2(0.0, 4.0), [48, 24], false, 0);
        assert_eq!((min, max), (pos2(0.0, 4.0), pos2(10.0, 10.0)));
    }

    #[test]
    fn the_demo_logo_is_a_png_that_decodes() {
        let pic = demo_logo();
        let bytes = base64_decode(&pic.data).unwrap();
        assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G']);
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (pic.px[0], pic.px[1]));
        assert_eq!(demo_drawings(0.0, 0.0).len(), 7, "one of each new kind, the picture among them");
    }
}

#[cfg(test)]
mod picture_resize_tests {
    use super::*;
    use crate::canvas::note_resize::Handle;

    fn sheet_with_picture() -> Sheet {
        let mut s = Sheet::default();
        s.drawings.push(SchDrawing::Image {
            ext: Default::default(),
            min: [0.0, 0.0],
            max: [48.0, 24.0],
            rot: 0,
            keep_aspect: false,
            px: [48, 24],
            name: "logo.png".into(),
            data: String::new(),
            border: false,
        });
        s
    }

    #[test]
    fn a_corner_keeps_the_picture_shape_and_shift_frees_it() {
        let s = sheet_with_picture();
        let mut st = SheetState::new();
        st.sel = Sel::Drawing(0);
        let (i, h) = pic_handle_at(&s, &st, pos2(48.0, 24.0), 1.0).expect("the south-east handle");
        assert_eq!((i, h), (0, Handle::SE));
        let pd = pic_drag_start(&s, 0, h);
        assert_eq!(pd.ratio, Some(0.5), "a 48 x 24 picture keeps 2:1");
        let kept = note_resize::resize_ratio(pd.start, pd.handle, pos2(72.0, 30.0), 2.0, pd.ratio);
        assert_eq!(kept.min, pos2(0.0, 0.0), "the opposite corner stays");
        assert!((kept.height() - kept.width() * 0.5).abs() < 1e-3, "{kept:?}");
        let free = note_resize::resize_ratio(pd.start, pd.handle, pos2(72.0, 30.0), 2.0, None);
        assert_eq!(free, Rect::from_min_max(pos2(0.0, 0.0), pos2(72.0, 30.0)), "Shift frees the shape");
        // An edge keeps the shape only when Keep aspect is on.
        assert_eq!(pic_drag_start(&s, 0, Handle::E).ratio, None);
    }

    #[test]
    fn delete_and_undo_bring_the_picture_back() {
        let mut s = sheet_with_picture();
        let mut st = SheetState::new();
        st.sel = Sel::Drawing(0);
        crate::sheet::edit::push_undo(&s, &mut st);
        assert!(crate::sheet::obj_ops::remove(&mut s, Sel::Drawing(0)));
        assert!(s.drawings.is_empty());
        assert!(crate::sheet::edit::undo(&mut s, &mut st));
        assert!(matches!(s.drawings.first(), Some(SchDrawing::Image { px: [48, 24], .. })));
    }

    #[test]
    fn a_native_size_corner_is_300_dpi() {
        // A schematic unit is 10 mil: 300 pixels are 100 units, 150 pixels are 50.
        assert_eq!(native_corner(pos2(10.0, 10.0), [300, 150], 0), pos2(110.0, 60.0));
        assert_eq!(
            native_corner(pos2(0.0, 0.0), [300, 150], 1),
            pos2(50.0, 100.0),
            "a quarter turn swaps the sides"
        );
    }
}

#[cfg(test)]
/// Test fixture: a small generated PNG logo.
pub fn demo_logo() -> Picture {
    let img = image::RgbaImage::from_fn(48, 24, |x, y| image::Rgba([(x * 5) as u8, 90, (y * 9) as u8, 255]));
    let mut bytes = std::io::Cursor::new(vec![]);
    img.write_to(&mut bytes, image::ImageFormat::Png).ok();
    Picture {
        name: "logo.png".into(),
        data: base64_encode(&bytes.into_inner()),
        px: [48, 24],
    }
}

#[cfg(test)]
/// Test fixture: one of each object of format 25, in a row at `y0` from `x0`.
pub fn demo_drawings(x0: f32, y0: f32) -> Vec<SchDrawing> {
    let pic = demo_logo();
    let blue = Some([0x1f, 0x4e, 0xb4]);
    let red = Some([0xc0, 0x30, 0x30]);
    let x = |i: usize| x0 + 60.0 * i as f32;
    let logo_h = 30.0 * pic.px[1] as f32 / pic.px[0] as f32;
    vec![
        SchDrawing::Circle {
            ext: Default::default(),
            c: [x(0), y0],
            r: 12.0,
            filled: false,
            width: 1.0,
            color: None,
        },
        SchDrawing::Circle {
            ext: Default::default(),
            c: [x(1), y0],
            r: 12.0,
            filled: true,
            width: 2.0,
            color: red,
        },
        SchDrawing::EllArc {
            ext: Default::default(),
            c: [x(2), y0],
            r: [14.0, 8.0],
            start_deg: 30.0,
            end_deg: 270.0,
            width: 1.5,
            color: blue,
        },
        SchDrawing::RoundRect {
            ext: Default::default(),
            min: [x(3) - 14.0, y0 - 9.0],
            max: [x(3) + 14.0, y0 + 9.0],
            rx: 6.0,
            ry: 6.0,
            filled: false,
            width: 1.0,
            color: None,
        },
        SchDrawing::RoundRect {
            ext: Default::default(),
            min: [x(4) - 9.0, y0 - 14.0],
            max: [x(4) + 9.0, y0 + 14.0],
            rx: 4.0,
            ry: 8.0,
            filled: true,
            width: 1.0,
            color: None,
        },
        SchDrawing::Bezier {
            ext: Default::default(),
            points: vec![
                [x(5) - 14.0, y0 + 8.0],
                [x(5) - 6.0, y0 - 18.0],
                [x(5) + 2.0, y0 + 18.0],
                [x(5) + 14.0, y0 - 8.0],
                [x(5) + 20.0, y0 + 4.0],
                [x(5) + 26.0, y0 - 2.0],
                [x(5) + 30.0, y0 + 8.0],
            ],
            width: 1.5,
            color: blue,
        },
        SchDrawing::Image {
            ext: Default::default(),
            min: [x(6) - 15.0, y0 - logo_h / 2.0],
            max: [x(6) + 15.0, y0 + logo_h / 2.0],
            rot: 0,
            keep_aspect: true,
            px: pic.px,
            name: pic.name,
            data: pic.data,
            border: false,
        },
    ]
}
