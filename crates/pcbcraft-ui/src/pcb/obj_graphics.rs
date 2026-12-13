//! Graphic board objects: lines, keep-outs, dimensions and rooms. Holds their drawing, hit tests,
//! placement tools, Properties rows, DRC rules and MCP calls. The shared board code only calls in.

use super::draw2d::pts_box;
use super::edit::push_undo;
use super::geom::pads_world;
use super::poly::{point_in_polygon as inside, polygon_area as area, triangulate};
use super::{fmt_mm, PView, PcbSel, PcbState, PcbTool};
use crate::lod;
use crate::model::*;
use crate::sheet::{p2, seg_dist};
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Mesh, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Vec2};
use serde_json::{json, Value};

/// Default width of a new graphic line, mm.
const LINE_W_MM: f32 = 0.2;
/// Default text height and line width of a new dimension, mm.
const DIM_TEXT_MM: f32 = 1.5;
const DIM_LINE_MM: f32 = 0.15;
/// Height of a room's name, mm.
const ROOM_NAME_MM: f32 = 1.5;
/// Spacing of the keep-out hatch, screen pixels.
const HATCH_PX: f32 = 7.0;

// ---------------------------------------------------------------- geometry (board millimetres)

fn mm(p: Pt) -> Pos2 {
    p2(pt_mm(p))
}

fn to_pt(p: Pos2) -> Pt {
    pt_from_mm_f32([p.x, p.y])
}

fn mm_all(v: &[Pt]) -> Vec<Pos2> {
    v.iter().map(|p| mm(*p)).collect()
}

fn shift(p: &mut Pt, d: Pt) {
    p[0] += d[0];
    p[1] += d[1];
}

/// Unit normal on the left of a→b, in board coordinates (y down). Dimension offsets count from it.
fn left_normal(a: Pos2, b: Pos2) -> Vec2 {
    let d = b - a;
    let len = d.length();
    if len < 1e-6 {
        Vec2::ZERO
    } else {
        vec2(d.y, -d.x) / len
    }
}

/// Where the parts of a dimension are, in board millimetres.
pub(super) struct DimGeom {
    pub a: Pos2,
    pub b: Pos2,
    /// Ends of the extension lines (on the dimension line).
    pub ext_a: Pos2,
    pub ext_b: Pos2,
    /// Centre of the text.
    pub text_at: Pos2,
    pub text: String,
}

/// The text of a measured length of `mm` in the dimension's `units` with `precision` decimals, trailing zeros dropped:
/// "12.34 mm", "5 mm", "472.44 mil", "0.5 in".
pub fn measure_text(mm: f64, units: DimUnits, precision: u8) -> String {
    let (v, suffix) = match units {
        DimUnits::Mm => (mm, "mm"),
        DimUnits::Mil => (mm / 0.0254, "mil"),
        DimUnits::Inch => (mm / 25.4, "in"),
    };
    let s = format!("{:.*}", precision as usize, v);
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    format!("{s} {suffix}")
}

pub(super) fn dimension_geom(d: &Dimension) -> DimGeom {
    let a = mm(d.a);
    let b = mm(d.b);
    let n = left_normal(a, b);
    let o: Vec2 = n * d.offset.mm();
    let dx = (d.b[0] - d.a[0]).mm64();
    let dy = (d.b[1] - d.a[1]).mm64();
    let text = match d.text.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => measure_text((dx * dx + dy * dy).sqrt(), d.units, d.precision),
    };
    // The text sits on the offset side of the dimension line, centred above it.
    let text_at = a + (b - a) * 0.5 + o + n * (d.text_height.mm() * 0.8);
    DimGeom {
        a,
        b,
        ext_a: a + o,
        ext_b: b + o,
        text_at,
        text,
    }
}

/// Within `tol` of any edge of the closed polygon.
fn near_outline(poly: &[Pos2], p: Pos2, tol: f32) -> bool {
    let n = poly.len();
    (0..n).any(|i| seg_dist(p, poly[i], poly[(i + 1) % n]) <= tol)
}

/// Bounding box of the text of a name or dimension, in board millimetres (approximate).
fn text_box(at: Pos2, text: &str, h: f32) -> Rect {
    Rect::from_center_size(at, vec2(text.chars().count() as f32 * h * 0.62, h * 1.2))
}

/// Name size of a sheet room (mm): smaller than a hand-drawn room's, written above the room's top-left corner.
const SHEET_ROOM_NAME_MM: f32 = 1.0;

fn room_name_box(r: &Room) -> Rect {
    let min = bbox_min(&r.outline);
    if r.sheet.is_empty() {
        return Rect::from_min_size(min, vec2(r.name.chars().count() as f32 * ROOM_NAME_MM * 0.62, ROOM_NAME_MM * 1.2));
    }
    let h = SHEET_ROOM_NAME_MM * 1.2;
    Rect::from_min_size(min - vec2(0.0, h + 0.4), vec2(r.name.chars().count() as f32 * SHEET_ROOM_NAME_MM * 0.62, h))
}

fn bbox_min(v: &[Pt]) -> Pos2 {
    let pts = mm_all(v);
    Rect::from_points(&pts).min
}

/// Footprints whose centre lies inside the polygon (their uids; unnumbered footprints are skipped).
fn footprints_inside(pcb: &Pcb, poly: &[Pos2]) -> Vec<u64> {
    pcb.footprints.iter().filter(|f| f.uid != 0 && inside(poly, mm(f.pos))).map(|f| f.uid).collect()
}

// ---------------------------------------------------------------- layers and tools

fn shown(st: &PcbState, l: Layer) -> bool {
    st.is_visible(l) && (!st.single_layer || l == st.layer || l == Layer::MultiLayer || l == Layer::Rooms || l == Layer::Mechanical(1))
}

/// Lines and dimensions go on the current layer when it is not copper, else on Mechanical 1.
fn graphic_layer(st: &PcbState) -> Layer {
    if st.layer.is_copper() {
        Layer::Mechanical(1)
    } else {
        st.layer
    }
}

/// Keep-outs are for the current copper layer, or for every layer when the current one is not copper.
fn keepout_layer(st: &PcbState) -> Option<Layer> {
    if st.layer.is_copper() {
        Some(st.layer)
    } else {
        None
    }
}

/// The side a room drawn now is placed on: the bottom when the current layer is a bottom one.
fn room_bottom(st: &PcbState) -> bool {
    matches!(st.layer, Layer::Bottom | Layer::BottomOverlay)
}

// ---------------------------------------------------------------- drawing

/// Dashed closed outline.
fn outline_dashed(p: &Painter, pts: &[Pos2], stroke: Stroke) {
    let mut c = pts.to_vec();
    c.push(pts[0]);
    p.extend(Shape::dashed_line(&c, stroke, 5.0, 3.0));
}

fn outline_solid(p: &Painter, pts: &[Pos2], stroke: Stroke) {
    let mut c = pts.to_vec();
    c.push(pts[0]);
    p.add(Shape::line(c, stroke));
}

/// Solid fill of any simple polygon (concave ones too).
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

/// Diagonal hatch lines inside a polygon (even-odd pairs of edge crossings).
fn hatch(p: &Painter, pts: &[Pos2], col: Color32) {
    let n = pts.len();
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for q in pts {
        lo = lo.min(q.x + q.y);
        hi = hi.max(q.x + q.y);
    }
    let stroke = Stroke::new(1.0_f32, col);
    let mut c = (lo / HATCH_PX).floor() * HATCH_PX;
    while c <= hi {
        let mut xs: Vec<Pos2> = vec![];
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (sa, sb) = (a.x + a.y - c, b.x + b.y - c);
            if (sa < 0.0) != (sb < 0.0) {
                xs.push(a + (b - a) * (sa / (sa - sb)));
            }
        }
        xs.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut k = 0;
        while k + 1 < xs.len() {
            p.line_segment([xs[k], xs[k + 1]], stroke);
            k += 2;
        }
        c += HATCH_PX;
    }
}

/// A linear dimension: extension lines, dimension line, arrowheads and the text.
fn draw_dimension(p: &Painter, pv: &PView, d: &Dimension, col: Color32) {
    let g = dimension_geom(d);
    let stroke = Stroke::new((d.line_width.mm() * pv.z()).max(1.0), col);
    let (a, b, ea, eb) = (pv.s(g.a), pv.s(g.b), pv.s(g.ext_a), pv.s(g.ext_b));
    p.line_segment([a, ea], stroke);
    p.line_segment([b, eb], stroke);
    p.line_segment([ea, eb], stroke);
    // Arrowheads: tips on the extension lines, bodies pointing back along the dimension line.
    let dir = (eb - ea).normalized();
    let perp = vec2(-dir.y, dir.x);
    let len = (d.text_height.mm() * pv.z()).max(3.0);
    let half = len * 0.3;
    for (tip, inward) in [(ea, dir), (eb, -dir)] {
        let base = tip + inward * len;
        p.add(Shape::convex_polygon(vec![tip, base + perp * half, base - perp * half], col, Stroke::NONE));
    }
    let px = d.text_height.mm() * pv.z();
    if px >= 4.0 && !g.text.is_empty() {
        // Text reads left to right: flip the direction when it points left.
        let u = if dir.x < 0.0 { -dir } else { dir };
        let angle = u.y.atan2(u.x);
        let (galley, scale) = lod::layout_ob(p, &g.text, &FontId::proportional(px), col, f32::INFINITY);
        paint_text_turned(p, pv.s(g.text_at), &galley, scale, angle);
    }
}

/// Paints a galley from `lod::layout` (laid out at `scale` times its size) centred on `centre`,
/// turned by `angle` radians. Used for the dimension texts, which are turned along their line.
fn paint_text_turned(p: &Painter, centre: Pos2, galley: &egui::Galley, scale: f32, angle: f32) {
    let size = galley.size() * scale;
    let (sin, cos) = angle.sin_cos();
    let [tw, th] = p.ctx().fonts(|f| f.font_image_size());
    let norm = Vec2::new(1.0 / tw as f32, 1.0 / th as f32);
    let mut mesh = Mesh::default();
    for row in &galley.rows {
        let m = &row.visuals.mesh;
        if m.is_empty() {
            continue;
        }
        let base = mesh.vertices.len() as u32;
        mesh.vertices.extend(m.vertices.iter().map(|v| {
            let l = v.pos.to_vec2() * scale - size / 2.0;
            let mut w = *v;
            w.pos = centre + vec2(l.x * cos - l.y * sin, l.x * sin + l.y * cos);
            w.uv = Pos2::new(v.uv.x * norm.x, v.uv.y * norm.y);
            w
        }));
        mesh.indices.extend(m.indices.iter().map(|i| base + i));
    }
    if !mesh.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

/// Box of a dimension in board millimetres: its points and its text height around them.
fn dim_box(d: &Dimension) -> Rect {
    let g = dimension_geom(d);
    pts_box([g.a, g.b, g.ext_a, g.ext_b, g.text_at], d.text_height.mm())
}

pub(super) fn draw_2d(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    let view = super::draw2d::view_box(pv, p.clip_rect());
    use super::obj_kind::BoardKind;
    for l in pcb.lines.iter().filter(|_| st.kind_shown(BoardKind::Other)) {
        if shown(st, l.layer) && pts_box([mm(l.a), mm(l.b)], l.width.mm() / 2.0).intersects(view) {
            let w = (l.width.mm() * pv.z()).max(1.0);
            crate::ui_kit::thick_polyline(p, &[pv.s(mm(l.a)), pv.s(mm(l.b))], w, st.color(l.layer));
        }
    }
    for k in pcb.keepouts.iter().filter(|_| st.kind_shown(BoardKind::Keepouts)) {
        let layer = k.layer.unwrap_or(Layer::KeepOut);
        if !shown(st, layer) || !pts_box(mm_all(&k.outline), 0.0).intersects(view) {
            continue;
        }
        let pts: Vec<Pos2> = mm_all(&k.outline).into_iter().map(|q| pv.s(q)).collect();
        if pts.len() < 3 {
            continue;
        }
        let col = st.color(layer);
        fill_poly(p, &pts, col.gamma_multiply(0.10));
        // The hatch is many lines: left out while the view moves.
        if !lod::moving() {
            hatch(p, &pts, col.gamma_multiply(0.7));
        }
        outline_dashed(p, &pts, Stroke::new(1.2_f32, col));
    }
    for r in pcb.rooms.iter().filter(|_| st.kind_shown(BoardKind::Rooms)) {
        if !shown(st, Layer::Rooms) || !pts_box(mm_all(&r.outline), 0.0).intersects(view) {
            continue;
        }
        let pts: Vec<Pos2> = mm_all(&r.outline).into_iter().map(|q| pv.s(q)).collect();
        if pts.len() < 3 {
            continue;
        }
        // Rooms from a sheet (Class Generation) are bordeaux with a 20 % fill; a room drawn by hand keeps its layer colour.
        let (col, fill) = if r.sheet.is_empty() {
            let c = st.color(Layer::Rooms);
            (c, c.gamma_multiply(0.18))
        } else {
            (SHEET_ROOM_COLOR, Color32::from_rgba_unmultiplied(0x8B, 0x1A, 0x2B, 51))
        };
        fill_poly(p, &pts, fill);
        outline_solid(p, &pts, Stroke::new(1.2_f32, col));
        // A sheet room's name is larger, light bordeaux on a dark backing, so it reads on the fill.
        // A sheet room's name is light bordeaux on a dark backing, written above the room so it does not cover the parts.
        let sheet = !r.sheet.is_empty();
        let px = if sheet { SHEET_ROOM_NAME_MM } else { ROOM_NAME_MM } * pv.z();
        if px >= 4.0 {
            let tl = pv.s(bbox_min(&r.outline));
            let text_col = if sheet { ROOM_LABEL_COLOR } else { col };
            if sheet {
                let w = r.name.chars().count() as f32 * px * 0.62;
                let top = tl - vec2(0.0, px * 1.2 + 2.0);
                let back = Rect::from_min_size(top, vec2(w + 4.0, px * 1.2 + 2.0));
                p.rect_filled(back, 2.0, Color32::from_rgba_unmultiplied(0x10, 0x04, 0x06, 200));
                lod::text(p, top + vec2(2.0, 1.0), Align2::LEFT_TOP, &r.name, FontId::proportional(px), text_col);
            } else {
                lod::text(p, tl + vec2(4.0, 3.0), Align2::LEFT_TOP, &r.name, FontId::proportional(px), text_col);
            }
        }
    }
    for d in pcb.dimensions.iter().filter(|_| st.kind_shown(BoardKind::Other)) {
        if shown(st, d.layer) && dim_box(d).intersects(view) {
            draw_dimension(p, pv, d, st.color(d.layer));
        }
    }
}

/// Colour of the rooms that come from a schematic sheet (bordeaux).
pub(super) const SHEET_ROOM_COLOR: Color32 = Color32::from_rgb(0x8B, 0x1A, 0x2B);

/// Name label of a sheet room: light bordeaux, readable on the bordeaux fill.
pub(super) const ROOM_LABEL_COLOR: Color32 = Color32::from_rgb(0xE8, 0x7A, 0x8C);

/// Dashed box around the selected object (like a selected footprint).
pub(super) fn draw_selection(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, view3d: bool) {
    if view3d {
        return;
    }
    let Some(bb) = bbox(pcb, sel) else { return };
    let bb = bb.expand(0.3);
    let r = Rect::from_two_pos(pv.s(bb.min), pv.s(bb.max));
    if matches!(sel, PcbSel::Room(_)) {
        super::room_move::draw_handles(p, |q| pv.s(q), pcb, sel);
    }
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(Shape::dashed_line(&pts, Stroke::new(1.5_f32, Color32::WHITE), 5.0, 3.0));
}

/// Live preview of the shape or dimension being placed.
pub(super) fn preview(p: &Painter, pv: &PView, _pcb: &Pcb, st: &PcbState, cursor: Option<Pos2>) {
    let Some(c) = cursor else { return };
    match st.tool {
        PcbTool::Line => {
            // The corners so far, the mode's corner and the pointer (a rubber band); a ring on the first corner when a
            // click there closes the line.
            let Some(&last) = st.route.last() else { return };
            let mut pts: Vec<Pos2> = st.route.iter().map(|q| pv.s(*q)).collect();
            pts.extend(line_corner(st, last, c).map(|q| pv.s(q)));
            pts.push(pv.s(c));
            let w = (LINE_W_MM * pv.z()).max(1.0);
            let col = st.color(graphic_layer(st));
            crate::ui_kit::thick_polyline(p, &pts, w, col);
            if closes(st, c) {
                p.circle_stroke(pv.s(c), 6.0, Stroke::new(1.5_f32, col));
            }
        }
        PcbTool::KeepOut | PcbTool::Room => {
            let Some(&first) = st.route.first() else { return };
            let col = match st.tool {
                PcbTool::KeepOut => st.color(keepout_layer(st).unwrap_or(Layer::KeepOut)),
                _ => st.color(Layer::Rooms),
            };
            let mut pts: Vec<Pos2> = st.route.iter().map(|q| pv.s(*q)).collect();
            pts.push(pv.s(c));
            p.add(Shape::line(pts, Stroke::new(1.5_f32, col)));
            p.line_segment([pv.s(c), pv.s(first)], Stroke::new(1.0_f32, col.gamma_multiply(0.6)));
        }
        PcbTool::Dimension => match st.route.len() {
            1 => {
                p.line_segment([pv.s(st.route[0]), pv.s(c)], Stroke::new(1.0_f32, st.color(graphic_layer(st))));
            }
            2 => {
                let (a, b) = (st.route[0], st.route[1]);
                let off = (c - a).dot(left_normal(a, b));
                let d = dimension_at(st, a, b, off);
                draw_dimension(p, pv, &d, st.color(graphic_layer(st)));
            }
            _ => {}
        },
        _ => {}
    }
}

/// Icons of the four tools in the tool bar.
pub(super) fn paint_tool_icon(p: &Painter, c: Pos2, t: PcbTool) {
    let fg = Color32::from_rgb(0xd8, 0xd8, 0xd8);
    match t {
        PcbTool::Line => {
            p.add(Shape::line(
                vec![c + vec2(-8.0, 6.0), c + vec2(-2.0, -5.0), c + vec2(3.0, 2.0), c + vec2(8.0, -6.0)],
                Stroke::new(1.8_f32, fg),
            ));
        }
        PcbTool::KeepOut => {
            let col = Color32::from_rgb(0xe0, 0x40, 0xfb);
            let pts = [
                c + vec2(-8.0, -7.0),
                c + vec2(8.0, -7.0),
                c + vec2(8.0, 7.0),
                c + vec2(-8.0, 7.0),
                c + vec2(-8.0, -7.0),
            ];
            p.extend(Shape::dashed_line(&pts, Stroke::new(1.2_f32, col), 3.0, 2.0));
            p.line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], Stroke::new(1.0_f32, col));
        }
        PcbTool::Dimension => {
            let s = Stroke::new(1.2_f32, fg);
            p.line_segment([c + vec2(-8.0, -5.0), c + vec2(-8.0, 6.0)], s);
            p.line_segment([c + vec2(8.0, -5.0), c + vec2(8.0, 6.0)], s);
            p.line_segment([c + vec2(-8.0, -3.0), c + vec2(8.0, -3.0)], s);
            p.add(Shape::convex_polygon(
                vec![c + vec2(-8.0, -3.0), c + vec2(-4.0, -5.0), c + vec2(-4.0, -1.0)],
                fg,
                Stroke::NONE,
            ));
            p.add(Shape::convex_polygon(
                vec![c + vec2(8.0, -3.0), c + vec2(4.0, -5.0), c + vec2(4.0, -1.0)],
                fg,
                Stroke::NONE,
            ));
        }
        PcbTool::Room => {
            let col = Color32::from_rgb(0x4c, 0xaf, 0x50);
            let pts = vec![c + vec2(-8.0, -6.0), c + vec2(8.0, -6.0), c + vec2(8.0, 6.0), c + vec2(-8.0, 6.0)];
            p.add(Shape::convex_polygon(pts.clone(), col.gamma_multiply(0.35), Stroke::new(1.2_f32, col)));
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- hit tests and selection

fn dimension_hit(d: &Dimension, w: Pos2, tol: f32) -> bool {
    let g = dimension_geom(d);
    let t = d.line_width.mm() / 2.0 + tol;
    seg_dist(w, g.ext_a, g.ext_b) <= t
        || seg_dist(w, g.a, g.ext_a) <= t
        || seg_dist(w, g.b, g.ext_b) <= t
        || text_box(g.text_at, &g.text, d.text_height.mm()).contains(w)
}

/// Hit test for the graphic objects; footprints and tracks are tried first by the caller.
/// The components of room `r`: (designator, comment) of each footprint whose centre is inside its outline, in the
/// order of `footprints`. The same containment the room rules use.
pub fn room_components(r: &Room, footprints: &[Footprint]) -> Vec<(String, String)> {
    let poly = mm_all(&r.outline);
    footprints
        .iter()
        .filter(|f| inside(&poly, mm(f.pos)))
        .map(|f| (f.designator.clone(), f.comment.clone()))
        .collect()
}

/// Keep-outs answer for their inside and outline; rooms only near the outline or the name.
pub(super) fn hits(pcb: &Pcb, w: Pos2, tol: f32, view3d: bool) -> Vec<PcbSel> {
    if view3d {
        return vec![];
    }
    let mut out = thin_hits(pcb, w, tol);
    for (i, k) in pcb.keepouts.iter().enumerate().rev() {
        let poly = mm_all(&k.outline);
        if inside(&poly, w) || near_outline(&poly, w, tol) {
            out.push(PcbSel::KeepOut(i));
        }
    }
    for (i, r) in pcb.rooms.iter().enumerate().rev() {
        let poly = mm_all(&r.outline);
        if near_outline(&poly, w, tol) || room_name_box(r).expand(tol).contains(w) {
            out.push(PcbSel::Room(i));
        }
    }
    out.extend(super::obj_shapes::note_hits(pcb, w, tol));
    out.extend(room_interiors(pcb, w));
    dedup_keep_first(out)
}

/// The rooms whose inside holds `w`: the smallest first when rooms nest. Last in the order of `hits`, so every
/// other object under the pointer (component, pad, track, line, via, text, note) keeps the priority.
pub(super) fn room_interiors(pcb: &Pcb, w: Pos2) -> Vec<PcbSel> {
    let mut rooms: Vec<(usize, f32)> = pcb
        .rooms
        .iter()
        .enumerate()
        .filter(|(_, r)| inside(&mm_all(&r.outline), w))
        .map(|(i, r)| (i, area(&mm_all(&r.outline))))
        .collect();
    rooms.sort_by(|a, b| a.1.total_cmp(&b.1));
    rooms.into_iter().map(|(i, _)| PcbSel::Room(i)).collect()
}

/// The thin graphics under `w`: dimensions, then graphic shapes and lines (last first). Checked before the
/// copper areas and pours, so a line that lies inside a pour is still the object picked.
pub(super) fn thin_hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = pcb
        .dimensions
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, d)| dimension_hit(d, w, tol))
        .map(|(i, _)| PcbSel::Dimension(i))
        .collect();
    out.extend(super::obj_shapes::graphic_hits(pcb, w, tol));
    out.extend(
        pcb.lines
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, l)| seg_dist(w, mm(l.a), mm(l.b)) <= l.width.mm() / 2.0 + tol)
            .map(|(i, _)| PcbSel::Line(i)),
    );
    out
}

/// `v` without the repeats of an object (the first of each kept).
pub(super) fn dedup_keep_first(v: Vec<PcbSel>) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = Vec::with_capacity(v.len());
    for s in v {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Board millimetres of the selected object's bounding box.
pub(super) fn bbox(pcb: &Pcb, sel: PcbSel) -> Option<Rect> {
    match sel {
        PcbSel::Line(i) => pcb.lines.get(i).map(|l| Rect::from_two_pos(mm(l.a), mm(l.b))),
        PcbSel::KeepOut(i) => pcb.keepouts.get(i).map(|k| Rect::from_points(&mm_all(&k.outline))),
        PcbSel::Room(i) => pcb.rooms.get(i).map(|r| Rect::from_points(&mm_all(&r.outline))),
        PcbSel::Dimension(i) => pcb.dimensions.get(i).map(|d| {
            let g = dimension_geom(d);
            Rect::from_points(&[g.a, g.b, g.ext_a, g.ext_b])
        }),
        _ => super::obj_shapes::bbox(pcb, sel),
    }
}

/// Report line for Reports > Measure Selected Objects.
pub(super) fn measure(pcb: &Pcb, sel: PcbSel) -> Option<String> {
    match sel {
        PcbSel::Line(i) => pcb.lines.get(i).map(|l| {
            format!(
                "Line on {}: length {}, width {}",
                l.layer.name(),
                crate::units::len_label(mm(l.a).distance(mm(l.b)) as f64, true),
                crate::units::len_label(l.width.mm64(), true)
            )
        }),
        PcbSel::KeepOut(i) => pcb.keepouts.get(i).map(|k| {
            let layer = k.layer.map_or("all layers".to_string(), |l| l.name());
            format!("Keepout on {layer}: area {:.2} sq mm", area(&mm_all(&k.outline)))
        }),
        PcbSel::Room(i) => pcb.rooms.get(i).map(|r| {
            format!(
                "Room {}: area {:.2} sq mm, {} components",
                r.name,
                area(&mm_all(&r.outline)),
                r.components.len()
            )
        }),
        PcbSel::Dimension(i) => pcb.dimensions.get(i).map(|d| format!("Dimension: {}", dimension_geom(d).text)),
        _ => super::obj_shapes::measure(pcb, sel),
    }
}

// ---------------------------------------------------------------- moving

/// The point a drag grabs: the first point of a line or dimension, the first corner of an area.
fn anchor_nm(pcb: &Pcb, sel: PcbSel) -> Option<Pt> {
    match sel {
        PcbSel::Line(i) => pcb.lines.get(i).map(|l| l.a),
        // A segment is grabbed at its first point; the drag moves both of its points.
        PcbSel::TrackSeg(t, k) => pcb.tracks.get(t).and_then(|tr| tr.points.get(k).copied()),
        PcbSel::Dimension(i) => pcb.dimensions.get(i).map(|d| d.a),
        PcbSel::KeepOut(i) => pcb.keepouts.get(i).and_then(|k| k.outline.first().copied()),
        PcbSel::Room(i) => pcb.rooms.get(i).and_then(|r| r.outline.first().copied()),
        PcbSel::Graphic(_) | PcbSel::Note(_) => super::obj_shapes::anchor(pcb, sel),
        _ => None,
    }
}

pub(super) fn drag_anchor(pcb: &Pcb, sel: PcbSel) -> Option<Pos2> {
    anchor_nm(pcb, sel).map(mm)
}

/// Drags a graphic object so its anchor lands on `to`. A room takes its components along.
/// Returns false for other objects and when nothing moves.
pub(super) fn drag_to(pcb: &mut Pcb, sel: PcbSel, to: Pt) -> bool {
    // A locked object (a fill) stays where it is.
    if super::selection::is_locked(pcb, sel) {
        return false;
    }
    if matches!(sel, PcbSel::Graphic(_) | PcbSel::Note(_)) {
        return super::obj_shapes::drag_to(pcb, sel, to);
    }
    let Some(from) = anchor_nm(pcb, sel) else { return false };
    let d = [to[0] - from[0], to[1] - from[1]];
    if d == [Nm::ZERO; 2] {
        return false;
    }
    match sel {
        PcbSel::TrackSeg(t, k) => {
            shift(&mut pcb.tracks[t].points[k], d);
            shift(&mut pcb.tracks[t].points[k + 1], d);
        }
        PcbSel::Line(i) => {
            let l = &mut pcb.lines[i];
            shift(&mut l.a, d);
            shift(&mut l.b, d);
        }
        PcbSel::Dimension(i) => {
            let dim = &mut pcb.dimensions[i];
            shift(&mut dim.a, d);
            shift(&mut dim.b, d);
        }
        PcbSel::KeepOut(i) => {
            for p in pcb.keepouts[i].outline.iter_mut() {
                shift(p, d);
            }
        }
        // The room, its unlocked members and their local copper (see `room_move`).
        PcbSel::Room(i) => return super::room_move::move_room(pcb, i, d),
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- placing tools

/// Click handling for the four tools. A click adds a point; double-click, right-click or Enter
/// closes the shape (Line ends at right-click or a double-click; Dimension takes three clicks).
pub(super) fn tool_click(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, at: Option<Pos2>, changed: &mut bool) {
    let tool = st.tool;
    if resp.secondary_clicked() {
        match tool {
            PcbTool::KeepOut | PcbTool::Room => finish_area(pcb, st, changed),
            PcbTool::Line => finish_line(pcb, st, changed),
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
        PcbTool::Line => match st.route.last().copied() {
            None => st.route.push(p),
            // The second click of a double-click lands on the last point: it only ends the line.
            Some(last) if last.distance(p) < 1e-4 => finish_line(pcb, st, changed),
            // A click on the first corner closes the line into a polygon.
            Some(_) if closes(st, p) => close_line(pcb, st, p, changed),
            Some(last) => {
                if st.route.first().is_some_and(|f| f.distance(p) < 1e-4) {
                    // Back on the first of two corners: nothing to close yet.
                    return;
                }
                let corner = line_corner(st, last, p);
                st.route.extend(corner);
                st.route.push(p);
                if dbl {
                    finish_line(pcb, st, changed);
                }
            }
        },
        PcbTool::KeepOut | PcbTool::Room => {
            if st.route.last().is_none_or(|l| l.distance(p) >= 1e-4) {
                st.route.push(p);
            }
            if dbl {
                finish_area(pcb, st, changed);
            }
        }
        PcbTool::Dimension => match st.route.len() {
            0 => st.route.push(p),
            1 => {
                if st.route[0].distance(p) >= 1e-4 {
                    st.route.push(p);
                }
            }
            _ => {
                let (a, b) = (st.route[0], st.route[1]);
                let off = (p - a).dot(left_normal(a, b));
                push_undo(pcb, st);
                pcb.dimensions.push(dimension_at(st, a, b, off));
                st.sel = PcbSel::Dimension(pcb.dimensions.len() - 1);
                st.route.clear();
                *changed = true;
            }
        },
        _ => {}
    }
}

/// Enter closes a keep-out or room being drawn, and ends a line.
pub(super) fn enter(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    if matches!(st.tool, PcbTool::KeepOut | PcbTool::Room) {
        finish_area(pcb, st, changed);
    }
    if st.tool == PcbTool::Line {
        finish_line(pcb, st, changed);
    }
}

/// The corner the Line tool puts between `last` and `p` in its corner mode (`PcbState::line_corners`).
fn line_corner(st: &PcbState, last: Pos2, p: Pos2) -> Option<Pos2> {
    crate::app::draw_cmds::line_corner(last, p, st.line_corners, st.line_flip)
}

/// True when a click at `p` closes the line being drawn: on its first corner, with three corners in all (the mode's
/// corner on the way there counts).
fn closes(st: &PcbState, p: Pos2) -> bool {
    let (Some(&first), Some(&last)) = (st.route.first(), st.route.last()) else {
        return false;
    };
    first.distance(p) < 1e-4 && st.route.len() + usize::from(line_corner(st, last, p).is_some()) >= 3
}

/// Ends the line being drawn (Esc, right-click, double-click, Enter): its corners become graphic line segments
/// chained end to end, as one undo step, the last segment selected. A single point is dropped.
pub(super) fn finish_line(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    let route = std::mem::take(&mut st.route);
    if route.len() < 2 {
        return;
    }
    push_undo(pcb, st);
    let (layer, width) = (graphic_layer(st), Nm::from_mm(LINE_W_MM as f64));
    for s in route.windows(2) {
        pcb.lines.push(BoardLine {
            locked: false,
            layer,
            a: to_pt(s[0]),
            b: to_pt(s[1]),
            width,
        });
    }
    st.sel = PcbSel::Line(pcb.lines.len() - 1);
    *changed = true;
}

/// Closes the line being drawn at its first corner `p`: an unfilled polygon on the current layer (one undo step,
/// selected). Filled in Properties, on a copper layer it becomes a solid region (`obj_shapes::copper_of_filled`).
fn close_line(pcb: &mut Pcb, st: &mut PcbState, p: Pos2, changed: &mut bool) {
    let mut route = std::mem::take(&mut st.route);
    if let Some(&last) = route.last() {
        route.extend(line_corner(st, last, p));
    }
    let points: Vec<Pt> = route.iter().map(|q| to_pt(*q)).collect();
    push_undo(pcb, st);
    pcb.graphics.push(BoardGraphic {
        locked: false,
        layer: st.layer,
        width: Nm::from_mm(LINE_W_MM as f64),
        shape: BoardShapeKind::Polygon { points, filled: false },
    });
    st.sel = PcbSel::Graphic(pcb.graphics.len() - 1);
    *changed = true;
}

fn dimension_at(st: &PcbState, a: Pos2, b: Pos2, offset_mm: f32) -> Dimension {
    Dimension {
        locked: false,
        units: crate::model::DimUnits::Mm,
        precision: 2,
        layer: graphic_layer(st),
        a: to_pt(a),
        b: to_pt(b),
        offset: Nm::from_mm_f32(offset_mm),
        text_height: Nm::from_mm(DIM_TEXT_MM as f64),
        line_width: Nm::from_mm(DIM_LINE_MM as f64),
        text: None,
    }
}

/// Closes the keep-out or room being drawn, if it has at least three corners.
fn finish_area(pcb: &mut Pcb, st: &mut PcbState, changed: &mut bool) {
    let mut pts = std::mem::take(&mut st.route);
    // A click on the first corner closes the shape without repeating that corner.
    if pts.len() > 1 && pts[pts.len() - 1].distance(pts[0]) < 1e-4 {
        pts.pop();
    }
    if pts.len() < 3 {
        return;
    }
    push_undo(pcb, st);
    let outline: Vec<Pt> = pts.iter().map(|p| to_pt(*p)).collect();
    match st.tool {
        PcbTool::KeepOut => {
            pcb.keepouts.push(KeepOut {
                locked: false,
                layer: keepout_layer(st),
                outline,
                rules: KeepOutRules::default(),
            });
            st.sel = PcbSel::KeepOut(pcb.keepouts.len() - 1);
        }
        PcbTool::Room => {
            let components = footprints_inside(pcb, &pts);
            let name = format!("Room{}", pcb.rooms.len() + 1);
            pcb.rooms.push(Room {
                locked: false,
                name,
                bottom: room_bottom(st),
                outline,
                components,
                sheet: String::new(),
            });
            st.sel = PcbSel::Room(pcb.rooms.len() - 1);
        }
        _ => {}
    }
    *changed = true;
}

// ---------------------------------------------------------------- Properties

fn nm_input(ui: &mut Ui, v: &mut Nm, mm_units: bool) -> bool {
    let mut shown = if mm_units { v.mm() } else { v.mm() / 0.0254 };
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(if mm_units { 0.05 } else { 2.0 })
            .suffix(if mm_units { " mm" } else { " mil" }),
    );
    if r.changed() {
        *v = Nm::from_mm_f32(if mm_units { shown } else { shown * 0.0254 });
    }
    r.changed()
}

/// Properties rows of a line, keep-out, dimension or room. Edits are undone like the other objects'.
pub(super) fn properties_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, mm_units: bool) -> bool {
    let mut changed = false;
    let disp = super::origin::display_origin(pcb);
    let bar = pcb.bar_layers();
    let non_copper: Vec<Layer> = bar.iter().copied().filter(|l| !l.is_copper()).collect();
    // A line may sit on any board layer, copper included (format 28).
    let all_layers = super::obj_shapes::board_layers(pcb);
    match st.sel {
        PcbSel::Line(i) if i < pcb.lines.len() => {
            let l = &mut pcb.lines[i];
            let locked = l.locked;
            ui.label(ui_kit::bold_text("Line"));
            ui.separator();
            // A locked line keeps its geometry and layer: only its Lock flag can change (like a locked fill).
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Layer", |ui| super::props_track::layer_field(ui, "ln_layer", &mut l.layer, &all_layers, st));
                changed |= super::props_board::point_row(ui, "ln_a", "Start (X/Y)", disp, &mut l.a, mm_units);
                changed |= super::props_board::point_row(ui, "ln_b", "End (X/Y)", disp, &mut l.b, mm_units);
            });
            changed |= ui_kit::lock_row(ui, &mut l.locked);
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Width", |ui| nm_input(ui, &mut l.width, mm_units))
            });
            let len = mm(l.a).distance(mm(l.b));
            ui_kit::prop_row(ui, "Length", |ui| {
                ui.label(fmt_mm(len, mm_units));
            });
        }
        PcbSel::KeepOut(i) if i < pcb.keepouts.len() => {
            let k = &mut pcb.keepouts[i];
            let mut options = bar.clone();
            if !options.contains(&Layer::KeepOut) {
                options.push(Layer::KeepOut);
            }
            let locked = k.locked;
            ui.label(ui_kit::bold_text("Keepout"));
            ui.separator();
            changed |= ui_kit::lock_row(ui, &mut k.locked);
            // A locked keep-out keeps its layer, outline and rules: only its Lock flag can change.
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Layer", |ui| {
                    let mut c = false;
                    let shown = k.layer.map_or("All Layers".to_string(), |l| l.name());
                    crate::ui_kit::combo(ui, "ko_layer", shown, crate::ui_kit::ComboW::Medium, |ui| {
                        c |= ui.selectable_value(&mut k.layer, None, "All Layers").changed();
                        for l in &options {
                            ui.horizontal(|ui| {
                                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                                crate::ui_kit::paint_swatch(ui.painter(), r, st.color(*l), false);
                                c |= ui.selectable_value(&mut k.layer, Some(*l), l.name()).changed();
                            });
                        }
                    });
                    c
                });
                ui_kit::prop_row(ui, "Vertices", |ui| {
                    ui.label(k.outline.len().to_string());
                });
                changed |= ui_kit::prop_row(ui, "Tracks", |ui| ui.checkbox(&mut k.rules.tracks, "").changed());
                changed |= ui_kit::prop_row(ui, "Vias", |ui| ui.checkbox(&mut k.rules.vias, "").changed());
                changed |= ui_kit::prop_row(ui, "Pads", |ui| ui.checkbox(&mut k.rules.pads, "").changed());
                changed |= ui_kit::prop_row(ui, "Copper Pours", |ui| ui.checkbox(&mut k.rules.copper_pours, "").changed());
                changed |= ui_kit::prop_row(ui, "Components", |ui| ui.checkbox(&mut k.rules.components, "").changed());
            });
        }
        PcbSel::Dimension(i) if i < pcb.dimensions.len() => {
            let measured = dimension_geom(&pcb.dimensions[i]).text;
            let d = &mut pcb.dimensions[i];
            let locked = d.locked;
            ui.label(ui_kit::bold_text("Linear Dimension"));
            ui.separator();
            // A locked dimension keeps its geometry and text: only its Lock flag can change.
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Layer", |ui| super::props_track::layer_field(ui, "dm_layer", &mut d.layer, &non_copper, st));
                changed |= super::props_board::point_row(ui, "dm_a", "Start (X/Y)", disp, &mut d.a, mm_units);
                changed |= super::props_board::point_row(ui, "dm_b", "End (X/Y)", disp, &mut d.b, mm_units);
            });
            changed |= ui_kit::lock_row(ui, &mut d.locked);
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Offset", |ui| nm_input(ui, &mut d.offset, mm_units));
                changed |= ui_kit::prop_row(ui, "Text Height", |ui| nm_input(ui, &mut d.text_height, mm_units));
                changed |= ui_kit::prop_row(ui, "Line Width", |ui| nm_input(ui, &mut d.line_width, mm_units));
                // Units of the measured length (the label of the dimension follows them) and its decimals.
                ui_kit::prop_row(ui, "Units", |ui| {
                    let shown = match d.units {
                        DimUnits::Mm => "mm",
                        DimUnits::Mil => "mil",
                        DimUnits::Inch => "in",
                    };
                    let picked = crate::ui_kit::combo(ui, "dm_units", shown, crate::ui_kit::ComboW::Medium, |ui| {
                        let mut c = false;
                        c |= ui.selectable_value(&mut d.units, DimUnits::Mm, "mm").changed();
                        c |= ui.selectable_value(&mut d.units, DimUnits::Mil, "mil").changed();
                        c |= ui.selectable_value(&mut d.units, DimUnits::Inch, "in").changed();
                        c
                    });
                    changed |= picked.inner == Some(true);
                });
                changed |= ui_kit::prop_row(ui, "Precision", |ui| {
                    let mut p = d.precision as u32;
                    let r = ui.add(egui::DragValue::new(&mut p).range(0..=6).speed(0.1));
                    if r.changed() {
                        d.precision = p as u8;
                    }
                    r.changed()
                });
                let mut text = d.text.clone().unwrap_or_default();
                if ui_kit::prop_row(ui, "Override Text", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut text).desired_width(ui_kit::FORM_VALUE_W)).changed()
                }) {
                    d.text = if text.trim().is_empty() { None } else { Some(text) };
                    changed = true;
                }
            });
            ui_kit::prop_row(ui, "Measured", |ui| {
                ui.label(measured);
            });
        }
        PcbSel::Room(i) if i < pcb.rooms.len() => {
            let r = &mut pcb.rooms[i];
            let locked = r.locked;
            ui.label(ui_kit::bold_text("Room"));
            ui.separator();
            // A locked room keeps its name, side and outline: only its Lock flag can change.
            ui.add_enabled_ui(!locked, |ui| {
                changed |= ui_kit::prop_row(ui, "Name", |ui| ui.text_edit_singleline(&mut r.name).changed());
                ui_kit::prop_row(ui, "Layer", |ui| {
                    ui.label("Rooms");
                });
                changed |= ui_kit::prop_row(ui, "Side", |ui| {
                    let mut c = false;
                    let mut bottom = r.bottom;
                    crate::ui_kit::combo(ui, "rm_side", if bottom { "Bottom" } else { "Top" }, crate::ui_kit::ComboW::Medium, |ui| {
                        c |= ui.selectable_value(&mut bottom, false, "Top").changed();
                        c |= ui.selectable_value(&mut bottom, true, "Bottom").changed();
                    });
                    r.bottom = bottom;
                    c
                });
            });
            changed |= ui_kit::lock_row(ui, &mut r.locked);
            let from = if r.sheet.is_empty() { "-".to_string() } else { r.sheet.clone() };
            ui_kit::prop_row(ui, "Generated from", |ui| ui.add_enabled(false, egui::Label::new(from)));
            ui_kit::prop_row(ui, "Vertices", |ui| {
                ui.label(r.outline.len().to_string());
            });
            // The components inside the room (their centre is inside the outline), as Designator | Comment.
            let rows: Vec<Vec<String>> = room_components(r, &pcb.footprints).into_iter().map(|(d, c)| vec![d, c]).collect();
            ui_kit::prop_row(ui, "Components", |ui| {
                ui.label(rows.len().to_string());
            });
            let width = ui_kit::form_width();
            let defs = [
                crate::ui_kit::table::ColumnDef::new("des", "Designator", true, width * 0.5),
                crate::ui_kit::table::ColumnDef::new("comment", "Comment", true, width * 0.5),
            ];
            let mut sel = None;
            ui_kit::in_form(ui, |ui| {
                crate::ui_kit::table::text_table(
                    ui,
                    "pcb_props_room_components",
                    &defs,
                    &rows,
                    &mut sel,
                    crate::ui_kit::table::TextOpts::plain(),
                    &mut |_, _| {},
                );
            });
        }
        _ => {}
    }
    changed
}

// ---------------------------------------------------------------- DRC

/// Keep-out violations (errors) and room membership problems (warnings). Level 0 = error, 1 = warning.
pub(super) fn violations(pcb: &Pcb) -> Vec<(u8, String)> {
    let mut out = vec![];
    for k in &pcb.keepouts {
        let poly = mm_all(&k.outline);
        if poly.len() < 3 {
            continue;
        }
        let scope = k.layer;
        let on_copper = scope.is_none_or(|l| l.is_copper());
        if k.rules.tracks {
            for t in pcb.tracks.iter().filter(|t| scope.is_none_or(|l| l == t.layer)) {
                let pts: Vec<Pos2> = t.points.iter().map(|q| mm(*q)).collect();
                let bad =
                    pts.iter().any(|q| inside(&poly, *q)) || pts.windows(2).any(|s| inside(&poly, pos2((s[0].x + s[1].x) / 2.0, (s[0].y + s[1].y) / 2.0)));
                if bad {
                    out.push((0, format!("Keepout violation: track on {} inside a keep-out", t.layer.name())));
                }
            }
        }
        if k.rules.vias && on_copper {
            for v in pcb.vias.iter().filter(|v| inside(&poly, mm(v.pos))) {
                let (ux, uy) = super::origin::to_user(pcb, v.pos);
                out.push((0, format!("Keepout violation: via at {ux:.2}, {uy:.2}mm inside a keep-out")));
            }
        }
        for f in &pcb.footprints {
            let side = if f.bottom { Layer::Bottom } else { Layer::Top };
            if k.rules.pads {
                if let Some(def) = pcb.def_of(f) {
                    for (pad, c) in def.pads.iter().zip(pads_world(pcb, f)) {
                        let through = matches!(pad.layers, PadLayers::Through);
                        let applies = if through { on_copper } else { scope.is_none_or(|l| l == side) };
                        if applies && inside(&poly, c) {
                            out.push((0, format!("Keepout violation: pad {} of {} inside a keep-out", pad.number, f.designator)));
                        }
                    }
                }
            }
            if k.rules.components && scope.is_none_or(|l| l == side) && inside(&poly, mm(f.pos)) {
                out.push((0, format!("Keepout violation: component {} inside a keep-out", f.designator)));
            }
        }
    }
    for r in &pcb.rooms {
        let poly = mm_all(&r.outline);
        if poly.len() < 3 {
            continue;
        }
        for f in &pcb.footprints {
            let member = f.uid != 0 && r.components.contains(&f.uid);
            let inside_room = inside(&poly, mm(f.pos));
            if member && !inside_room {
                out.push((1, format!("Component {} outside its room", f.designator)));
            } else if !member && inside_room {
                out.push((1, format!("Component {} is inside {} but not a member", f.designator, r.name)));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- MCP

fn tool_schema(name: &str, desc: &str, props: Value, req: &[&str]) -> Value {
    json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}})
}

/// Tool schemas for the graphic objects (appended to the list in `mcp::tools`).
pub fn mcp_tools() -> Vec<Value> {
    let num = |d: &str| json!({"type": "number", "description": d});
    let layer = json!({"type": "string", "description": "Layer name, e.g. 'Mechanical 1' or 'Top Overlay' (non-copper for lines and dimensions)"});
    let points = json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2}, "minItems": 3, "description": "Corners as [x, y] in mm"});
    vec![
        tool_schema(
            "place_line",
            "Place a graphic line on a non-copper layer of a PCB (mm from the board's top-left corner).",
            json!({"document": {"type": "string"}, "layer": layer.clone(), "x1": num("mm"), "y1": num("mm"), "x2": num("mm"), "y2": num("mm"), "width": num("Line width, mm (default 0.2)")}),
            &["x1", "y1", "x2", "y2"],
        ),
        tool_schema(
            "place_keepout",
            "Place a keep-out polygon on a PCB. Without a layer it forbids tracks, vias and pads on all layers.",
            json!({"document": {"type": "string"}, "layer": {"type": "string", "description": "A copper layer, e.g. 'Top Layer'; omit for all layers"}, "points": points.clone()}),
            &["points"],
        ),
        tool_schema(
            "place_dimension",
            "Place a linear dimension between two points on a PCB. The text is the measured length.",
            json!({"document": {"type": "string"}, "x1": num("mm"), "y1": num("mm"), "x2": num("mm"), "y2": num("mm"),
                   "offset": num("mm from the measured line; positive is to the left of x1,y1 -> x2,y2 (default 2)"), "layer": layer}),
            &["x1", "y1", "x2", "y2"],
        ),
        tool_schema(
            "place_room",
            "Place a room (named polygon) on a PCB. Footprints whose centre is inside become its components.",
            json!({"document": {"type": "string"}, "name": {"type": "string", "description": "Default Room1, Room2, ..."}, "points": points}),
            &["points"],
        ),
    ]
}

fn need(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number) is required"))
}

fn layer_arg(a: &Value, k: &str) -> Result<Option<Layer>, String> {
    match a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => Layer::from_name(s).map(Some).ok_or_else(|| format!("Unknown layer '{s}'")),
    }
}

fn points_arg(a: &Value) -> Result<Vec<Pt>, String> {
    let arr = a.get("points").and_then(Value::as_array).ok_or("'points' must be a list of [x, y]")?;
    let mut out = vec![];
    for p in arr {
        let q = p.as_array().ok_or("'points' must be a list of [x, y]")?;
        let x = q.first().and_then(Value::as_f64).ok_or("'points' must be a list of [x, y]")?;
        let y = q.get(1).and_then(Value::as_f64).ok_or("'points' must be a list of [x, y]")?;
        out.push([Nm::from_mm(x), Nm::from_mm(y)]);
    }
    if out.len() < 3 {
        return Err("At least three [x, y] points are needed".into());
    }
    Ok(out)
}

/// The four graphic-object tools of the MCP server. Runs inside one undoable edit of the board.
pub fn mcp_place(tool: &str, a: &Value, pcb: &mut Pcb) -> Result<Value, String> {
    match tool {
        "place_line" => {
            let layer = layer_arg(a, "layer")?.unwrap_or(Layer::Mechanical(1));
            if layer.is_copper() {
                return Err(format!("Lines go on a non-copper layer, not {}", layer.name()));
            }
            let width = a.get("width").and_then(Value::as_f64).unwrap_or(LINE_W_MM as f64).max(0.01);
            let (a1, b1) = (
                [Nm::from_mm(need(a, "x1")?), Nm::from_mm(need(a, "y1")?)],
                [Nm::from_mm(need(a, "x2")?), Nm::from_mm(need(a, "y2")?)],
            );
            pcb.lines.push(BoardLine {
                locked: false,
                layer,
                a: a1,
                b: b1,
                width: Nm::from_mm(width),
            });
            Ok(json!({"index": pcb.lines.len() - 1, "layer": layer.name(), "width": width}))
        }
        "place_keepout" => {
            let layer = layer_arg(a, "layer")?;
            if layer.is_some_and(|l| !l.is_copper()) {
                return Err("Keepouts apply to a copper layer or to all layers".into());
            }
            let outline = points_arg(a)?;
            let n = outline.len();
            pcb.keepouts.push(KeepOut {
                locked: false,
                layer,
                outline,
                rules: KeepOutRules::default(),
            });
            Ok(json!({"index": pcb.keepouts.len() - 1, "layer": layer.map_or("All Layers".to_string(), |l| l.name()), "vertices": n}))
        }
        "place_dimension" => {
            let layer = layer_arg(a, "layer")?.unwrap_or(Layer::Mechanical(1));
            if layer.is_copper() {
                return Err(format!("Dimensions go on a non-copper layer, not {}", layer.name()));
            }
            let offset = a.get("offset").and_then(Value::as_f64).unwrap_or(2.0);
            let d = Dimension {
                locked: false,
                units: crate::model::DimUnits::Mm,
                precision: 2,
                layer,
                a: [Nm::from_mm(need(a, "x1")?), Nm::from_mm(need(a, "y1")?)],
                b: [Nm::from_mm(need(a, "x2")?), Nm::from_mm(need(a, "y2")?)],
                offset: Nm::from_mm(offset),
                text_height: Nm::from_mm(DIM_TEXT_MM as f64),
                line_width: Nm::from_mm(DIM_LINE_MM as f64),
                text: None,
            };
            let text = dimension_geom(&d).text;
            pcb.dimensions.push(d);
            Ok(json!({"index": pcb.dimensions.len() - 1, "layer": layer.name(), "text": text}))
        }
        "place_room" => {
            let outline = points_arg(a)?;
            let poly = mm_all(&outline);
            let name = a
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map_or(format!("Room{}", pcb.rooms.len() + 1), str::to_string);
            let components = footprints_inside(pcb, &poly);
            let n = components.len();
            pcb.rooms.push(Room {
                locked: false,
                name: name.clone(),
                bottom: false,
                outline,
                components,
                sheet: String::new(),
            });
            Ok(json!({"index": pcb.rooms.len() - 1, "name": name, "components": n}))
        }
        _ => super::obj_shapes::mcp_place(tool, a, pcb),
    }
}

/// Board JSON: the graphic lines of a PCB.
pub fn lines_json(pcb: &Pcb) -> Value {
    Value::Array(
        pcb.lines
            .iter()
            .map(|l| json!({"layer": l.layer.name(), "x1": l.a[0].mm64(), "y1": l.a[1].mm64(), "x2": l.b[0].mm64(), "y2": l.b[1].mm64(), "width": l.width.mm64()}))
            .collect(),
    )
}

pub fn keepouts_json(pcb: &Pcb) -> Value {
    Value::Array(
        pcb.keepouts
            .iter()
            .map(|k| {
                let r = k.rules;
                json!({
                    "layer": k.layer.map_or("All Layers".to_string(), |l| l.name()),
                    "points": k.outline.iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect::<Vec<_>>(),
                    "rules": {"tracks": r.tracks, "vias": r.vias, "pads": r.pads, "copper_pours": r.copper_pours, "components": r.components},
                })
            })
            .collect(),
    )
}

pub fn dimensions_json(pcb: &Pcb) -> Value {
    Value::Array(
        pcb.dimensions
            .iter()
            .map(|d| {
                json!({
                    "layer": d.layer.name(), "x1": d.a[0].mm64(), "y1": d.a[1].mm64(), "x2": d.b[0].mm64(), "y2": d.b[1].mm64(),
                    "offset": d.offset.mm64(), "text_height": d.text_height.mm64(), "text": dimension_geom(d).text,
                })
            })
            .collect(),
    )
}

pub fn rooms_json(pcb: &Pcb) -> Value {
    Value::Array(
        pcb.rooms
            .iter()
            .map(|r| {
                json!({
                    "name": r.name, "layer": Layer::Rooms.name(), "side": if r.bottom { "Bottom" } else { "Top" },
                    "points": r.outline.iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect::<Vec<_>>(),
                    "components": r.components,
                })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn room_components_are_the_footprints_whose_centre_is_inside() {
        let ws = crate::model::demo_workspace();
        let pcb = ws.projects.iter().flat_map(|p| p.docs.iter()).find_map(|d| match &d.kind {
            DocKind::Pcb(p) if d.name == "DemoBoard.PcbDoc" => Some(p.clone()),
            _ => None,
        });
        let pcb = pcb.expect("demo workspace has DemoBoard.PcbDoc");
        let f = &pcb.footprints[0];
        let (x, y) = (f.pos[0].mm(), f.pos[1].mm());
        let outline = vec![
            crate::units::pt_from_mm_f32([x - 1.0, y - 1.0]),
            crate::units::pt_from_mm_f32([x + 1.0, y - 1.0]),
            crate::units::pt_from_mm_f32([x + 1.0, y + 1.0]),
            crate::units::pt_from_mm_f32([x - 1.0, y + 1.0]),
        ];
        let room = Room {
            locked: false,
            name: "R".into(),
            bottom: false,
            outline,
            components: vec![],
            sheet: String::new(),
        };
        let rows = super::room_components(&room, &pcb.footprints);
        assert!(rows.iter().any(|(d, _)| *d == f.designator), "the footprint under the room is listed");
        assert!(rows.len() < pcb.footprints.len(), "footprints far away are not");
    }

    /// The object under the point: the first of `hits`.
    fn hit(pcb: &Pcb, w: Pos2, tol: f32, view3d: bool) -> Option<PcbSel> {
        hits(pcb, w, tol, view3d).first().copied()
    }

    use super::*;
    use crate::units::Nm;

    fn nm(v: f64) -> Nm {
        Nm::from_mm(v)
    }

    fn pt(x: f64, y: f64) -> Pt {
        [nm(x), nm(y)]
    }

    fn square(x0: f64, y0: f64, s: f64) -> Vec<Pt> {
        vec![pt(x0, y0), pt(x0 + s, y0), pt(x0 + s, y0 + s), pt(x0, y0 + s)]
    }

    fn dim(a: (f64, f64), b: (f64, f64), offset: f64, text: Option<&str>) -> Dimension {
        Dimension {
            locked: false,
            units: crate::model::DimUnits::Mm,
            precision: 2,
            layer: Layer::Mechanical(1),
            a: pt(a.0, a.1),
            b: pt(b.0, b.1),
            offset: nm(offset),
            text_height: nm(1.5),
            line_width: nm(0.15),
            text: text.map(str::to_string),
        }
    }

    fn fp(uid: u64, x: f64, y: f64) -> Footprint {
        Footprint {
            pad_connect: vec![],
            pad_classes: vec![],
            uid,
            footprint: "RES-0603".into(),
            designator: format!("R{uid}"),
            comment: String::new(),
            pos: pt(x, y),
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

    fn assert_near(p: Pos2, x: f32, y: f32) {
        assert!((p.x - x).abs() < 1e-4 && (p.y - y).abs() < 1e-4, "got ({}, {}), want ({x}, {y})", p.x, p.y);
    }

    #[test]
    fn dimension_extension_lines_end_on_the_dimension_line() {
        // a→b runs along +x; a positive offset is to the left, which on screen (y down) is -y.
        let g = dimension_geom(&dim((0.0, 0.0), (10.0, 0.0), 2.0, None));
        assert_near(g.ext_a, 0.0, -2.0);
        assert_near(g.ext_b, 10.0, -2.0);
        // The text sits on the offset side, centred above the dimension line.
        assert!(g.text_at.y < -2.0 && (g.text_at.x - 5.0).abs() < 1e-4);
        let g = dimension_geom(&dim((0.0, 0.0), (10.0, 0.0), -3.0, None));
        assert_near(g.ext_a, 0.0, 3.0);
        assert_near(g.ext_b, 10.0, 3.0);
    }

    #[test]
    fn dimension_label_follows_its_units_and_precision() {
        assert_eq!(measure_text(25.4, DimUnits::Mm, 2), "25.4 mm");
        assert_eq!(measure_text(25.4, DimUnits::Inch, 3), "1 in");
        assert_eq!(measure_text(25.4, DimUnits::Inch, 2), "1 in");
        assert_eq!(measure_text(12.7, DimUnits::Inch, 3), "0.5 in");
        assert_eq!(measure_text(1.0, DimUnits::Mil, 1), "39.4 mil");
        assert_eq!(measure_text(5.0, DimUnits::Mm, 0), "5 mm");
        let mut d = dim((0.0, 0.0), (25.4, 0.0), 2.0, None);
        d.units = DimUnits::Inch;
        d.precision = 3;
        assert_eq!(dimension_geom(&d).text, "1 in", "the drawn label uses the dimension's units");
        d.precision = 1;
        d.units = DimUnits::Mil;
        assert_eq!(dimension_geom(&d).text, "1000 mil");
    }

    #[test]
    fn dimension_text_is_the_measured_length_unless_overridden() {
        assert_eq!(dimension_geom(&dim((0.0, 0.0), (12.34, 0.0), 2.0, None)).text, "12.34 mm");
        assert_eq!(dimension_geom(&dim((0.0, 0.0), (3.0, 4.0), 2.0, None)).text, "5 mm");
        assert_eq!(dimension_geom(&dim((0.0, 0.0), (3.0, 4.0), 2.0, Some("Span"))).text, "Span");
        assert_eq!(dimension_geom(&dim((0.0, 0.0), (3.0, 4.0), 2.0, Some("  "))).text, "5 mm");
    }

    #[test]
    fn keepout_containment_on_a_square_and_an_l_shape() {
        let sq = mm_all(&square(0.0, 0.0, 10.0));
        assert!(inside(&sq, pos2(5.0, 5.0)));
        assert!(!inside(&sq, pos2(15.0, 5.0)));
        // L-shape: the notch at the top right (x > 4, y > 4) is outside.
        let l = mm_all(&[pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 4.0), pt(4.0, 4.0), pt(4.0, 10.0), pt(0.0, 10.0)]);
        assert!(inside(&l, pos2(2.0, 7.0)));
        assert!(!inside(&l, pos2(7.0, 7.0)));
    }

    #[test]
    fn triangulation_covers_a_concave_polygon() {
        let l = mm_all(&[pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 4.0), pt(4.0, 4.0), pt(4.0, 10.0), pt(0.0, 10.0)]);
        let tris = triangulate(&l);
        assert_eq!(tris.len(), 4);
        let total: f32 = tris.iter().map(|t| crate::pcb::poly::orient(l[t[0]], l[t[1]], l[t[2]]).abs() / 2.0).sum();
        assert!((total - 64.0).abs() < 1e-3, "area {total}");
    }

    #[test]
    fn room_takes_the_footprints_inside_it_on_creation() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp(1, 5.0, 5.0));
        pcb.footprints.push(fp(2, 30.0, 5.0));
        let args = json!({"points": [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]});
        mcp_place("place_room", &args, &mut pcb).unwrap();
        assert_eq!(pcb.rooms.len(), 1);
        assert_eq!(pcb.rooms[0].name, "Room1");
        assert_eq!(pcb.rooms[0].components, vec![1]);
    }

    #[test]
    fn keepout_violations_on_a_small_board() {
        let mut pcb = Pcb::default();
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: Some(Layer::Top),
            outline: square(5.0, 5.0, 5.0),
            rules: KeepOutRules::default(),
        });
        // A top track with a point inside: a violation. A bottom track inside: no (other layer).
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: nm(0.3),
            points: vec![pt(7.0, 7.0), pt(12.0, 7.0)],
            net: NetId::NONE,
        });
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Bottom,
            width: nm(0.3),
            points: vec![pt(6.0, 6.0), pt(8.0, 6.0)],
            net: NetId::NONE,
        });
        pcb.vias.push(Via {
            pos: pt(7.0, 8.0),
            dia: nm(0.8),
            hole: nm(0.4),
            net: NetId::NONE,
            ..Default::default()
        });
        let v = violations(&pcb);
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().all(|(level, m)| *level == 0 && m.starts_with("Keepout violation")));
        let errors: Vec<_> = crate::pcb::drc(&pcb).into_iter().filter(|(_, m)| m.starts_with("Keepout")).collect();
        assert_eq!(errors.len(), 2);
    }

    #[test]
    fn moving_a_room_moves_its_components() {
        let mut pcb = Pcb::default();
        pcb.footprints.push(fp(1, 10.0, 10.0));
        pcb.footprints.push(fp(2, 40.0, 40.0));
        pcb.rooms.push(Room {
            locked: false,
            name: "Room1".into(),
            bottom: false,
            outline: square(0.0, 0.0, 20.0),
            components: vec![1],
            sheet: String::new(),
        });
        // The first corner is the grab point: (0,0) -> (5,7) moves the room by (5,7).
        assert!(drag_to(&mut pcb, PcbSel::Room(0), pt(5.0, 7.0)));
        assert_eq!(pcb.rooms[0].outline[0], pt(5.0, 7.0));
        assert_eq!(pcb.rooms[0].outline[2], pt(25.0, 27.0));
        assert_eq!(pcb.footprints[0].pos, pt(15.0, 17.0));
        assert_eq!(pcb.footprints[1].pos, pt(40.0, 40.0), "a footprint outside the room stays");
        assert!(!drag_to(&mut pcb, PcbSel::Room(0), pt(5.0, 7.0)), "no move, no change");
    }

    #[test]
    fn line_is_hit_near_its_width() {
        let mut pcb = Pcb::default();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(1),
            a: pt(0.0, 0.0),
            b: pt(10.0, 0.0),
            width: nm(0.2),
        });
        assert!(matches!(hit(&pcb, pos2(5.0, 0.1), 0.1, false), Some(PcbSel::Line(0))));
        assert!(hit(&pcb, pos2(5.0, 1.0), 0.1, false).is_none());
        assert!(hit(&pcb, pos2(5.0, 0.0), 0.1, true).is_none(), "no hits in the 3D view");
    }

    #[test]
    fn graphic_objects_round_trip_through_json() {
        let mut pcb = Pcb::default();
        pcb.lines.push(BoardLine {
            locked: false,
            layer: Layer::Mechanical(2),
            a: pt(1.0, 2.0),
            b: pt(3.0, 4.0),
            width: nm(0.15),
        });
        pcb.keepouts.push(KeepOut {
            locked: false,
            layer: None,
            outline: square(0.0, 0.0, 5.0),
            rules: KeepOutRules {
                components: true,
                ..KeepOutRules::default()
            },
        });
        pcb.dimensions.push(dim((0.0, 0.0), (10.0, 0.0), 2.0, Some("Span")));
        pcb.rooms.push(Room {
            locked: false,
            name: "Room1".into(),
            bottom: true,
            outline: square(0.0, 0.0, 9.0),
            components: vec![7],
            sheet: String::new(),
        });
        let before = serde_json::to_value(&pcb).unwrap();
        let back: Pcb = serde_json::from_value(before.clone()).unwrap();
        assert_eq!(serde_json::to_value(&back).unwrap(), before);
        assert_eq!(back.rooms[0].components, vec![7]);
        assert_eq!(
            back.keepouts[0].rules,
            KeepOutRules {
                components: true,
                ..KeepOutRules::default()
            }
        );
    }
}
