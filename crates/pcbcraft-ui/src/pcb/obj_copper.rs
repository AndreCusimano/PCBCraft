//! Copper arcs, solid fills and solid regions on the board: 2D and 3D drawing, hit-testing, the
//! placement tools, moving, Properties, the off-board DRC rule and the MCP tools.
//! Shared PCB code only calls into this file (one line per place, see `pcb/mod.rs`).
//!
//! While editing, geometry is in board millimetres (`Pos2`); stored objects keep `Nm`.
//! Angles are degrees, counter-clockwise from +x in board coordinates (y down), as in `BoardArc`.

use super::edit::push_undo;
use super::poly::*;
use super::{PView, PcbSel, PcbState, PcbTool};
use crate::model::*;
use crate::sheet::p2;
use crate::ui_kit;
use crate::ui_kit::section_mem;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{self, pos2, vec2, Color32, Key, Mesh, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Vec2};
use serde_json::{json, Value};

use super::obj_kind::BoardKind;
/// Copper and board colours of the 3D view (as `draw3d` uses for tracks and the board).
const COPPER_3D: Color32 = Color32::from_rgb(0x2c, 0x78, 0x38);
const BOARD_3D: Color32 = Color32::from_rgb(0x1c, 0x5a, 0x2a);
/// Background of the 2D view. Region cutouts are painted in it (a simplification: they are not holes).
const BG_2D: Color32 = Color32::BLACK;

// ---------------------------------------------------------------- geometry

fn pt2(a: Pt) -> Pos2 {
    p2(pt_mm(a))
}

fn pts(v: &[Pt]) -> Vec<Pos2> {
    v.iter().map(|q| pt2(*q)).collect()
}

fn ang(v: Vec2) -> f32 {
    v.y.atan2(v.x).to_degrees()
}

fn turn(v: Vec2, deg: f32) -> Vec2 {
    let (s, c) = deg.to_radians().sin_cos();
    vec2(v.x * c - v.y * s, v.x * s + v.y * c)
}

fn endpoint(c: Pos2, r: f32, deg: f32) -> Pos2 {
    let a = deg.to_radians();
    c + vec2(r * a.cos(), r * a.sin())
}

/// Start angle in [0, 360) and end angle after it (end > start). A zero sweep is a full circle.
pub fn norm_angles(start: f32, end: f32) -> (f32, f32) {
    let s = start.rem_euclid(360.0);
    let mut d = (end - start).rem_euclid(360.0);
    if d < 1e-3 {
        d = 360.0;
    }
    (s, s + d)
}

/// Points along an arc (about 3 degrees apart), from `a0` to `a1`.
pub fn arc_points(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let steps = (((a1 - a0) / 3.0).ceil() as usize).clamp(2, 360);
    (0..=steps).map(|k| endpoint(c, r, a0 + (a1 - a0) * k as f32 / steps as f32)).collect()
}

/// Distance from `p` to an arc with centre `c`, radius `r` and normalised angles `a0..a1`.
pub fn arc_distance(c: Pos2, r: f32, a0: f32, a1: f32, p: Pos2) -> f32 {
    let v = p - c;
    let rel = (ang(v) - a0).rem_euclid(360.0);
    if rel <= a1 - a0 {
        return (v.length() - r).abs();
    }
    endpoint(c, r, a0).distance(p).min(endpoint(c, r, a1).distance(p))
}

/// Centre and half sizes of a fill (before its rotation).
fn fill_box(f: &Fill) -> (Pos2, Vec2) {
    let (a, b) = (pt2(f.min), pt2(f.max));
    (
        pos2((a.x + b.x) / 2.0, (a.y + b.y) / 2.0),
        vec2((b.x - a.x).abs() / 2.0, (b.y - a.y).abs() / 2.0),
    )
}

/// Corners of a fill in board millimetres, turned about its centre.
pub fn fill_corners(f: &Fill) -> [Pos2; 4] {
    let (c, h) = fill_box(f);
    [vec2(-h.x, -h.y), vec2(h.x, -h.y), vec2(h.x, h.y), vec2(-h.x, h.y)].map(|v| c + turn(v, f.rot_deg))
}

fn fill_contains(f: &Fill, p: Pos2, tol: f32) -> bool {
    let (c, h) = fill_box(f);
    let v = turn(p - c, -f.rot_deg);
    v.x.abs() <= h.x + tol && v.y.abs() <= h.y + tol
}

fn region_contains(r: &Region, p: Pos2) -> bool {
    point_in_polygon(&pts(&r.outline), p) && !r.cutouts.iter().any(|c| point_in_polygon(&pts(c), p))
}

/// Centre, radius and normalised angles of an arc.
fn arc_geom(a: &BoardArc) -> (Pos2, f32, f32, f32) {
    let (s, e) = norm_angles(a.start_deg, a.end_deg);
    (pt2(a.center), a.radius.mm(), s, e)
}

/// Net area of a region: outline minus cutouts.
fn region_area(r: &Region) -> f32 {
    polygon_area(&pts(&r.outline)) - r.cutouts.iter().map(|c| polygon_area(&pts(c))).sum::<f32>()
}

// ---------------------------------------------------------------- drawing

fn fill_polygon(p: &Painter, poly: &[Pos2], col: Color32) {
    let tris = triangulate(poly);
    if tris.is_empty() {
        return;
    }
    let mut mesh = Mesh::default();
    for q in poly {
        mesh.colored_vertex(*q, col);
    }
    for t in tris {
        mesh.add_triangle(t[0] as u32, t[1] as u32, t[2] as u32);
    }
    p.add(Shape::mesh(mesh));
}

/// An arc drawn with segments `step_deg` apart (3 for the sharp drawing, coarser while the view moves).
fn draw_arc(p: &Painter, pv: &PView, a: &BoardArc, col: Color32, step_deg: f32) {
    let (c, r, a0, a1) = arc_geom(a);
    let steps = (((a1 - a0) / step_deg).ceil() as usize).clamp(2, 360);
    let pts: Vec<Pos2> = (0..=steps)
        .map(|k| endpoint(c, r, a0 + (a1 - a0) * k as f32 / steps as f32))
        .map(|q| pv.s(q))
        .collect();
    let w = (a.width.mm() * pv.z()).max(1.0);
    // Round ends and joins, like tracks.
    crate::ui_kit::thick_polyline(p, &pts, w, col);
}

fn draw_fill(p: &Painter, pv: &PView, f: &Fill, col: Color32) {
    let corners = fill_corners(f).map(|q| pv.s(q)).to_vec();
    p.add(Shape::convex_polygon(corners, col, Stroke::NONE));
}

fn draw_region(p: &Painter, pv: &PView, r: &Region, col: Color32, cut_col: Color32) {
    let outline: Vec<Pos2> = pts(&r.outline).into_iter().map(|q| pv.s(q)).collect();
    fill_polygon(p, &outline, col);
    for c in &r.cutouts {
        let cut: Vec<Pos2> = pts(c).into_iter().map(|q| pv.s(q)).collect();
        fill_polygon(p, &cut, cut_col);
    }
}

/// A region from the plane cache's triangles (2D, U4): solid in `col`, cut-outs in `cut_col`.
fn draw_region_cached(p: &Painter, pv: &PView, tris: &super::draw2d::FillTris, col: Color32, cut_col: Color32) {
    for (list, c) in [(&tris.solid, col), (&tris.cut, cut_col)] {
        if list.is_empty() {
            continue;
        }
        let mut mesh = Mesh::default();
        for t in list {
            let base = mesh.vertices.len() as u32;
            for q in t {
                mesh.colored_vertex(pv.s(*q), c);
            }
            mesh.add_triangle(base, base + 1, base + 2);
        }
        p.add(Shape::mesh(mesh));
    }
}

/// Box of an arc in board millimetres, its width included.
fn arc_box(a: &BoardArc) -> Rect {
    let (c, r, _, _) = arc_geom(a);
    let g = r + a.width.mm() / 2.0;
    Rect::from_center_size(c, vec2(2.0 * g, 2.0 * g))
}

/// Copper arcs, fills and regions on one layer of the 2D view. Drawn in the layer order of tracks.
/// Objects whose box misses the view are not drawn; while the view moves, arcs get fewer segments.
pub(super) fn draw_layer(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, l: Layer) {
    let view = super::draw2d::view_box(pv, p.clip_rect());
    let step = if crate::lod::moving() { 15.0 } else { 3.0 };
    // Each kind has its own row in View Configuration > Object Visibility.
    if let Some(col) = st.obj_col(BoardKind::Arcs.idx(), st.color(l)) {
        for a in pcb.arcs.iter().filter(|a| a.layer == l && arc_box(a).intersects(view)) {
            draw_arc(p, pv, a, col, step);
        }
    }
    if let Some(col) = st.obj_col(BoardKind::Fills.idx(), st.color(l)) {
        for f in pcb
            .fills
            .iter()
            .filter(|f| f.layer == l && super::draw2d::pts_box(fill_corners(f), 0.0).intersects(view))
        {
            draw_fill(p, pv, f, col);
        }
    }
    let Some(col) = st.obj_col(BoardKind::Regions.idx(), st.color(l)) else {
        return;
    };
    for (i, r) in pcb.regions.iter().enumerate().filter(|(_, r)| r.layer == l) {
        if !super::draw2d::pts_box(pts(&r.outline), 0.0).intersects(view) {
            continue;
        }
        match st.planes.regions.get(i) {
            Some(t) => draw_region_cached(p, pv, t, col, BG_2D),
            None => draw_region(p, pv, r, col, BG_2D),
        }
    }
}

/// Copper arcs, fills and regions of the side shown in the 3D view, drawn like tracks.
pub(super) fn draw_3d(p: &Painter, pv: &PView, pcb: &Pcb, side: Layer) {
    for a in pcb.arcs.iter().filter(|a| a.layer == side) {
        draw_arc(p, pv, a, COPPER_3D, 3.0);
    }
    for f in pcb.fills.iter().filter(|f| f.layer == side) {
        draw_fill(p, pv, f, COPPER_3D);
    }
    for r in pcb.regions.iter().filter(|r| r.layer == side) {
        draw_region(p, pv, r, COPPER_3D, BOARD_3D);
    }
}

/// Highlight of the selected object, like a selected track: a faint body and handles at its points.
pub(super) fn draw_selection(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, hl: Color32) {
    let dim = hl.gamma_multiply(0.5);
    let handle = |q: Pos2| p.rect_filled(Rect::from_center_size(pv.s(q), vec2(6.0, 6.0)), 0.0, hl);
    match sel {
        PcbSel::Arc(i) if i < pcb.arcs.len() => {
            let a = &pcb.arcs[i];
            draw_arc(p, pv, a, super::selection::SEL_LIGHT, 3.0);
            let (c, r, a0, a1) = arc_geom(a);
            for q in [endpoint(c, r, a0), endpoint(c, r, a1), c] {
                handle(q);
            }
        }
        PcbSel::Fill(i) if i < pcb.fills.len() => {
            let f = &pcb.fills[i];
            draw_fill(p, pv, f, dim);
            for q in fill_corners(f) {
                handle(q);
            }
        }
        PcbSel::Region(i) if i < pcb.regions.len() => {
            let r = &pcb.regions[i];
            for poly in std::iter::once(&r.outline).chain(r.cutouts.iter()) {
                let screen: Vec<Pos2> = pts(poly).into_iter().map(|q| pv.s(q)).collect();
                p.add(Shape::closed_line(screen, Stroke::new(1.5_f32, hl)));
                for q in pts(poly) {
                    handle(q);
                }
            }
        }
        _ => {}
    }
}

/// Live preview of the shape being placed, under the cursor.
pub(super) fn draw_preview(p: &Painter, pv: &PView, st: &PcbState, cur: Option<Pos2>) {
    let Some(cur) = cur else { return };
    let col = st.color(st.layer).gamma_multiply(0.7);
    match st.tool {
        PcbTool::Arc => {
            let Some(&c) = st.route.first() else { return };
            if st.route.len() == 1 {
                p.line_segment([pv.s(c), pv.s(cur)], Stroke::new(1.0_f32, col));
            } else {
                let s = st.route[1];
                let (a0, a1) = norm_angles(ang(s - c), ang(cur - c));
                let pts: Vec<Pos2> = arc_points(c, c.distance(s), a0, a1).into_iter().map(|q| pv.s(q)).collect();
                crate::ui_kit::thick_polyline(p, &pts, (st.width * pv.z()).max(1.0), col);
            }
        }
        PcbTool::Fill => {
            let Some(&a) = st.route.first() else { return };
            let f = Fill {
                locked: false,
                layer: st.layer,
                net: NetId(0),
                min: pt_from_mm_f32([a.x.min(cur.x), a.y.min(cur.y)]),
                max: pt_from_mm_f32([a.x.max(cur.x), a.y.max(cur.y)]),
                rot_deg: st.rot_deg,
            };
            let corners = fill_corners(&f).map(|q| pv.s(q)).to_vec();
            p.add(Shape::convex_polygon(corners, col.gamma_multiply(0.35), Stroke::new(1.0_f32, col)));
        }
        PcbTool::Region => {
            let mut poly = st.route.clone();
            poly.push(cur);
            let screen: Vec<Pos2> = poly.iter().map(|q| pv.s(*q)).collect();
            if screen.len() >= 3 {
                fill_polygon(p, &screen, col.gamma_multiply(0.35));
            }
            p.add(Shape::line(screen, Stroke::new(1.0_f32, col)));
        }
        _ => {}
    }
}

/// Icons of the three tools for the tool bar's painter (the bar itself does not show them yet).
pub(super) fn tool_icon(p: &Painter, c: Pos2, t: PcbTool, col: Color32) {
    match t {
        PcbTool::Arc => {
            let pts = arc_points(c + vec2(-5.0, 5.0), 9.0, -90.0, 0.0);
            p.add(Shape::line(pts, Stroke::new(2.0_f32, col)));
        }
        PcbTool::Fill => {
            p.rect_filled(Rect::from_center_size(c, vec2(14.0, 9.0)), 0.0, col);
        }
        PcbTool::Region => {
            let pts = [vec2(-7.0, -2.0), vec2(-2.0, -7.0), vec2(7.0, -4.0), vec2(4.0, 6.0), vec2(-6.0, 5.0)]
                .map(|v| c + v)
                .to_vec();
            fill_polygon(p, &pts, col);
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- hit-testing and selection

/// Copper arcs, fills and regions under the cursor (topmost first). Tracks and footprints are tested first.
pub(super) fn hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<PcbSel> {
    let mut out: Vec<PcbSel> = vec![];
    for (i, a) in pcb.arcs.iter().enumerate().rev() {
        let (c, r, a0, a1) = arc_geom(a);
        if arc_distance(c, r, a0, a1, w) <= a.width.mm() / 2.0 + tol {
            out.push(PcbSel::Arc(i));
        }
    }
    for (i, f) in pcb.fills.iter().enumerate().rev() {
        if fill_contains(f, w, tol) {
            out.push(PcbSel::Fill(i));
        }
    }
    for (i, r) in pcb.regions.iter().enumerate().rev() {
        if region_contains(r, w) {
            out.push(PcbSel::Region(i));
        }
    }
    out
}

/// Bounding box of an object in board millimetres (for Zoom Selected and selection extents).
pub fn bbox(pcb: &Pcb, sel: PcbSel) -> Option<Rect> {
    let points: Vec<Pos2> = match sel {
        PcbSel::Arc(i) if i < pcb.arcs.len() => {
            let (c, r, a0, a1) = arc_geom(&pcb.arcs[i]);
            arc_points(c, r, a0, a1)
        }
        PcbSel::Fill(i) if i < pcb.fills.len() => fill_corners(&pcb.fills[i]).to_vec(),
        PcbSel::Region(i) if i < pcb.regions.len() => pts(&pcb.regions[i].outline),
        _ => return None,
    };
    Some(Rect::from_points(&points))
}

/// Report line for Reports > Measure Selected Objects.
pub fn measure(pcb: &Pcb, sel: PcbSel) -> Option<String> {
    match sel {
        PcbSel::Arc(i) if i < pcb.arcs.len() => {
            let a = &pcb.arcs[i];
            let (_, r, a0, a1) = arc_geom(a);
            Some(format!(
                "Arc on {}: radius {}, sweep {}, width {}",
                a.layer.name(),
                crate::units::len_label(r as f64, true),
                crate::units::angle_label((a1 - a0) as f64),
                crate::units::len_label(a.width.mm64(), true)
            ))
        }
        PcbSel::Fill(i) if i < pcb.fills.len() => {
            let f = &pcb.fills[i];
            let (_, h) = fill_box(f);
            Some(format!(
                "Fill on {}: {} x {}, rotation {}",
                f.layer.name(),
                crate::units::len_label((h.x * 2.0) as f64, true),
                crate::units::len_label((h.y * 2.0) as f64, true),
                crate::units::angle_label(f.rot_deg as f64)
            ))
        }
        PcbSel::Region(i) if i < pcb.regions.len() => {
            let r = &pcb.regions[i];
            Some(format!(
                "Region on {}: area {:.3} sq mm, {} vertices",
                r.layer.name(),
                region_area(r),
                r.outline.len()
            ))
        }
        _ => None,
    }
}

/// The point that a drag moves: arc centre, fill centre, first region vertex.
fn anchor_pt(pcb: &Pcb, sel: PcbSel) -> Option<Pt> {
    match sel {
        PcbSel::Arc(i) if i < pcb.arcs.len() => Some(pcb.arcs[i].center),
        PcbSel::Fill(i) if i < pcb.fills.len() => {
            let f = &pcb.fills[i];
            Some([(f.min[0] + f.max[0]) / 2, (f.min[1] + f.max[1]) / 2])
        }
        PcbSel::Region(i) if i < pcb.regions.len() => pcb.regions[i].outline.first().copied(),
        _ => None,
    }
}

/// Where a drag of this object starts, in board millimetres.
pub(super) fn anchor(pcb: &Pcb, sel: PcbSel) -> Option<Pos2> {
    anchor_pt(pcb, sel).map(pt2)
}

fn shift(p: Pt, d: [Nm; 2]) -> Pt {
    [p[0] + d[0], p[1] + d[1]]
}

/// Moves the object so that its anchor lands on `np`. Returns false when nothing moved (not one of
/// these objects, or already there). The caller records the undo step.
pub(super) fn move_to(pcb: &mut Pcb, sel: PcbSel, np: Pt) -> bool {
    // A locked fill stays where it is.
    if super::selection::is_locked(pcb, sel) {
        return false;
    }
    let Some(a) = anchor_pt(pcb, sel) else { return false };
    let d = [np[0] - a[0], np[1] - a[1]];
    if d == [Nm::ZERO, Nm::ZERO] {
        return false;
    }
    match sel {
        PcbSel::Arc(i) => pcb.arcs[i].center = shift(pcb.arcs[i].center, d),
        PcbSel::Fill(i) => {
            let f = &mut pcb.fills[i];
            f.min = shift(f.min, d);
            f.max = shift(f.max, d);
        }
        PcbSel::Region(i) => {
            let r = &mut pcb.regions[i];
            for q in r.outline.iter_mut().chain(r.cutouts.iter_mut().flatten()) {
                *q = shift(*q, d);
            }
        }
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------- placement tools

/// Esc while a shape is half drawn: drops its points and keeps the tool. False when there is nothing to drop.
pub(super) fn cancel_pending(st: &mut PcbState) -> bool {
    if matches!(st.tool, PcbTool::Arc | PcbTool::Fill | PcbTool::Region) && !st.route.is_empty() {
        st.route.clear();
        true
    } else {
        false
    }
}

/// Clicks of the Arc, Fill and Region tools. Points are kept in `st.route` while a shape is
/// drawn. Returns true when an object was placed (one undo step).
pub(super) fn place_input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, ui: &Ui, at: Option<Pos2>) -> bool {
    let enter = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Enter));
    match st.tool {
        PcbTool::Arc => match at {
            Some(p) if resp.clicked() => arc_click(pcb, st, p),
            _ => false,
        },
        PcbTool::Fill => match at {
            Some(p) if resp.clicked() => fill_click(pcb, st, p),
            _ => false,
        },
        PcbTool::Region => {
            if resp.secondary_clicked() || enter {
                close_region(pcb, st)
            } else {
                match at {
                    Some(p) if resp.clicked() => region_click(pcb, st, p),
                    _ => false,
                }
            }
        }
        _ => false,
    }
}

/// Arc: the first click is the centre, the second sets the radius and start angle, the third the end angle.
fn arc_click(pcb: &mut Pcb, st: &mut PcbState, p: Pos2) -> bool {
    match st.route.len() {
        0 => {
            st.route.push(p);
            false
        }
        1 => {
            if st.route[0].distance(p) > 1e-3 {
                st.route.push(p);
            }
            false
        }
        _ => {
            let (c, s) = (st.route[0], st.route[1]);
            let (a0, a1) = norm_angles(ang(s - c), ang(p - c));
            push_undo(pcb, st);
            pcb.arcs.push(BoardArc {
                locked: false,
                layer: st.layer,
                net: NetId(0),
                center: pt_from_mm_f32([c.x, c.y]),
                radius: Nm::from_mm_f32(c.distance(s)),
                start_deg: a0,
                end_deg: a1,
                width: Nm::from_mm_f32(st.width),
            });
            st.sel = PcbSel::Arc(pcb.arcs.len() - 1);
            st.route.clear();
            true
        }
    }
}

/// Fill: two opposite corners.
fn fill_click(pcb: &mut Pcb, st: &mut PcbState, p: Pos2) -> bool {
    let Some(&a) = st.route.first() else {
        st.route.push(p);
        return false;
    };
    if (a.x - p.x).abs() < 1e-3 || (a.y - p.y).abs() < 1e-3 {
        return false;
    }
    push_undo(pcb, st);
    pcb.fills.push(Fill {
        locked: false,
        layer: st.layer,
        net: NetId(0),
        min: pt_from_mm_f32([a.x.min(p.x), a.y.min(p.y)]),
        max: pt_from_mm_f32([a.x.max(p.x), a.y.max(p.y)]),
        // Space turned the box while it was drawn (the placement turn, `PcbState::rot_deg`).
        rot_deg: st.rot_deg,
    });
    st.sel = PcbSel::Fill(pcb.fills.len() - 1);
    st.route.clear();
    true
}

/// Region: each click adds a corner. A click on the last corner (double-click), a right-click or Enter closes it.
fn region_click(pcb: &mut Pcb, st: &mut PcbState, p: Pos2) -> bool {
    if st.route.last().is_some_and(|last| last.distance(p) < 1e-3) {
        return close_region(pcb, st);
    }
    st.route.push(p);
    false
}

fn close_region(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if st.route.len() < 3 {
        st.route.clear();
        return false;
    }
    push_undo(pcb, st);
    let outline = st.route.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
    pcb.regions.push(Region {
        locked: false,
        layer: st.layer,
        net: NetId(0),
        outline,
        cutouts: vec![],
        generated: None,
    });
    st.sel = PcbSel::Region(pcb.regions.len() - 1);
    st.route.clear();
    true
}

// ---------------------------------------------------------------- Properties

fn num(ui: &mut Ui, v: &mut Nm, mm: bool) -> bool {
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

fn angle(ui: &mut Ui, v: &mut f32) -> bool {
    ui.add(egui::DragValue::new(v).speed(0.5).suffix("°")).changed()
}

/// The Classes table of a net (rows from `props_classes::rows`), or a line saying it is in no class.
fn classes_table(ui: &mut Ui, rows: &[super::props_classes::ClassRow]) {
    if rows.is_empty() {
        ui.weak("This net is in no class.");
    } else {
        super::props_classes::show(ui, rows);
    }
}

/// Properties of a selected arc, fill or region. Returns true when a value changed.
pub fn properties_ui(ui: &mut Ui, pcb: &mut Pcb, sel: PcbSel, mm: bool, st: &PcbState) -> bool {
    let disp = super::origin::display_origin(pcb);
    let layers = pcb.bar_layers();
    // An arc may sit on any board layer (format 28): its combo lists them all.
    let all_layers = super::obj_shapes::board_layers(pcb);
    let mut changed = false;
    let mut net_opts: Vec<(NetId, String)> = pcb.nets.iter().map(|n| (n.id, n.name.clone())).collect();
    net_opts.sort_by(|a, b| a.1.cmp(&b.1));
    // Net row, shown only for objects on a copper layer.
    let net_row = |ui: &mut Ui, id: &str, layer: Layer, net: &mut NetId| -> bool {
        if !layer.is_copper() {
            return false;
        }
        let mut c = false;
        ui_kit::prop_row(ui, "Net", |ui| {
            let cur = net_opts.iter().find(|(i, _)| i == net).map_or("No Net", |(_, n)| n.as_str());
            crate::ui_kit::combo(ui, id, cur, crate::ui_kit::ComboW::Medium, |ui| {
                c |= ui.selectable_value(net, NetId::NONE, "No Net").changed();
                for (i, n) in &net_opts {
                    c |= ui.selectable_value(net, *i, n.as_str()).changed();
                }
            });
        });
        c
    };
    // Arc: Location, Properties, Net Information (on copper only), with the Classes table of its net.
    let mut arc_add: Option<(NetId, String)> = None;
    // The Classes table of the net of a copper object (its Net Information), read before the object is borrowed.
    let net_now = match sel {
        PcbSel::Arc(i) => pcb.arcs.get(i).filter(|a| a.layer.is_copper()).map(|a| a.net),
        PcbSel::Fill(i) => pcb.fills.get(i).filter(|f| f.layer.is_copper()).map(|f| f.net),
        PcbSel::Region(i) => pcb.regions.get(i).filter(|r| r.layer.is_copper()).map(|r| r.net),
        _ => None,
    };
    let class_rows = net_now
        .map(|n| super::props_classes::rows(pcb, super::props_classes::ClassOf::Net(n)))
        .unwrap_or_default();
    match sel {
        PcbSel::Arc(i) if i < pcb.arcs.len() => {
            let arc_net = pcb.arcs[i].net;
            let arc_rows = super::props_classes::rows(pcb, super::props_classes::ClassOf::Net(arc_net));
            let net_names: Vec<String> = pcb.net_classes.iter().map(|c| c.name.clone()).collect();
            let copper = pcb.arcs[i].layer.is_copper();
            let a = &mut pcb.arcs[i];
            let locked = a.locked;
            ui.label(ui_kit::bold_text("Arc"));
            ui.separator();
            // A locked arc keeps its geometry, layer and net: only its Lock flag (after the Location) can change.
            if section_mem(ui, "Arc › Location", "Location") {
                ui.add_enabled_ui(!locked, |ui| {
                    let (per, suffix, decimals) = if mm { (1.0, " mm", 3) } else { (1.0 / 0.0254, " mil", 2) };
                    let (x, y) = crate::ui_kit::mixed::xy_row(
                        ui,
                        "arc_center",
                        "Center (X/Y)",
                        Some((a.center[0] - disp[0]).mm() * per),
                        Some((disp[1] - a.center[1]).mm() * per),
                        suffix,
                        decimals,
                    );
                    if x.is_some() || y.is_some() {
                        let to_nm = |v: f32| Nm::from_mm_f32(if mm { v } else { v * 0.0254 });
                        a.center = [x.map_or(a.center[0], |v| disp[0] + to_nm(v)), y.map_or(a.center[1], |v| disp[1] - to_nm(v))];
                        changed = true;
                    }
                });
                changed |= ui_kit::lock_row(ui, &mut a.locked);
            }
            ui.add_enabled_ui(!locked, |ui| {
                if section_mem(ui, "Arc › Properties", "Properties") {
                    ui_kit::prop_row(ui, "Layer", |ui| {
                        changed |= super::props_track::layer_field(ui, "arc_layer", &mut a.layer, &all_layers, st)
                    });
                    ui_kit::prop_row(ui, "Radius", |ui| changed |= num(ui, &mut a.radius, mm));
                    ui_kit::prop_row(ui, "Start Angle", |ui| changed |= angle(ui, &mut a.start_deg));
                    ui_kit::prop_row(ui, "End Angle", |ui| changed |= angle(ui, &mut a.end_deg));
                    ui_kit::prop_row(ui, "Width", |ui| changed |= num(ui, &mut a.width, mm));
                    let sweep = (a.end_deg - a.start_deg).rem_euclid(360.0);
                    let len = Nm::from_mm_f32(a.radius.mm() * sweep.to_radians());
                    ui_kit::prop_row(ui, "Arc Length", |ui| {
                        ui.add_enabled(false, egui::Label::new(super::props_track::len_text(len, mm)))
                    });
                }
                if changed {
                    (a.start_deg, a.end_deg) = norm_angles(a.start_deg, a.end_deg);
                }
                if copper && section_mem(ui, "Arc › Net Information", "Net Information") {
                    ui_kit::prop_row(ui, "Net", |ui| changed |= net_row(ui, "arc_net", a.layer, &mut a.net));
                    ui.add_space(4.0);
                    super::props_classes::show(ui, &arc_rows);
                    ui.horizontal(|ui| {
                        if let Some(c) = super::props_classes::add_to_class(ui, "arc_add_class", &net_names) {
                            arc_add = Some((arc_net, c));
                        }
                    });
                }
            });
        }
        PcbSel::Fill(i) if i < pcb.fills.len() => {
            let f = &mut pcb.fills[i];
            let locked = f.locked;
            ui.label(ui_kit::bold_text("Fill"));
            ui.separator();
            // A locked fill keeps its geometry, layer and net: only its Locked flag (below) can change.
            ui.add_enabled_ui(!locked, |ui| {
                changed |= super::props_board::point_row(ui, "fill_c1", "Corner 1 (X/Y)", disp, &mut f.min, mm);
                changed |= super::props_board::point_row(ui, "fill_c2", "Corner 2 (X/Y)", disp, &mut f.max, mm);
                ui_kit::prop_row(ui, "Rotation", |ui| {
                    if let Some(r) = crate::ui_kit::mixed::MixedF32::new("fill_rot", Some(f.rot_deg))
                        .suffix("°")
                        .decimals(2)
                        .show(ui)
                    {
                        f.rot_deg = r;
                        changed = true;
                    }
                });
                ui_kit::prop_row(ui, "Layer", |ui| {
                    changed |= super::props_track::layer_field(ui, "fill_layer", &mut f.layer, &layers, st)
                });
                if section_mem(ui, "Fill › Net Information", "Net Information") {
                    changed |= net_row(ui, "fill_net", f.layer, &mut f.net);
                    if f.layer.is_copper() {
                        classes_table(ui, &class_rows);
                    }
                }
            });
            changed |= ui_kit::lock_row(ui, &mut f.locked);
        }
        PcbSel::Region(i) if i < pcb.regions.len() => {
            let r = &mut pcb.regions[i];
            let locked = r.locked;
            ui.label(ui_kit::bold_text("Solid Region"));
            ui.separator();
            // A locked region keeps its outline, layer and net: only its Lock flag can change (like a locked fill).
            changed |= ui_kit::lock_row(ui, &mut r.locked);
            ui.add_enabled_ui(!locked, |ui| {
                ui_kit::prop_row(ui, "Layer", |ui| {
                    changed |= super::props_track::layer_field(ui, "region_layer", &mut r.layer, &layers, st)
                });
                if section_mem(ui, "Region › Net Information", "Net Information") {
                    changed |= net_row(ui, "region_net", r.layer, &mut r.net);
                    if r.layer.is_copper() {
                        classes_table(ui, &class_rows);
                    }
                }
            });
            if section_mem(ui, "Region › Shape", "Shape") {
                ui_kit::prop_row(ui, "Vertices", |ui| ui.label(r.outline.len().to_string()));
                ui_kit::prop_row(ui, "Cutouts", |ui| ui.label(r.cutouts.len().to_string()));
                let area = region_area(r);
                ui_kit::prop_row(ui, "Area", |ui| ui.label(format!("{area:.2} sq mm")));
                let by = r.generated.clone().unwrap_or_else(|| "-".to_string());
                ui_kit::prop_row(ui, "Generated by", |ui| ui.add_enabled(false, egui::Label::new(by)));
            }
        }
        _ => {}
    }
    if let Some((n, c)) = arc_add {
        changed |= super::props_track::add_nets_to_class(pcb, &[n], &c);
    }
    changed
}

// ---------------------------------------------------------------- DRC

/// Copper arcs, fills and regions that leave the board rectangle (same test as tracks).
pub fn drc(pcb: &Pcb, board: Rect) -> Vec<(u8, String)> {
    // Same board test as tracks: the rectangle, or the polygon outline (points inside, no edge crossed).
    let on_board = |path: &[Pos2]| {
        let v: Vec<Pt> = path.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
        super::outline::track_on_board(pcb, &board, &v)
    };
    let closed = |mut v: Vec<Pos2>| {
        if let Some(&first) = v.first() {
            v.push(first);
        }
        v
    };
    let mut out = vec![];
    for a in &pcb.arcs {
        let (c, r, a0, a1) = arc_geom(a);
        if !on_board(&arc_points(c, r, a0, a1)) {
            out.push((0, format!("Arc on {} leaves the board outline", a.layer.name())));
        }
    }
    for f in &pcb.fills {
        if !on_board(&closed(fill_corners(f).to_vec())) {
            out.push((0, format!("Fill on {} leaves the board outline", f.layer.name())));
        }
    }
    for r in &pcb.regions {
        if !on_board(&closed(pts(&r.outline))) {
            out.push((0, format!("Region on {} leaves the board outline", r.layer.name())));
        }
    }
    out
}

// ---------------------------------------------------------------- MCP

fn mm_arg(a: &Value, k: &str) -> Result<f64, String> {
    a.get(k).and_then(Value::as_f64).ok_or_else(|| format!("'{k}' (a number, mm) is required"))
}

fn deg_arg(a: &Value, k: &str) -> Result<f32, String> {
    a.get(k)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .ok_or_else(|| format!("'{k}' (a number, degrees) is required"))
}

fn xy_list(a: &Value) -> Result<Vec<Pt>, String> {
    let pts: Vec<Pt> = a
        .get("points")
        .and_then(Value::as_array)
        .ok_or("'points' must be a list of [x, y]")?
        .iter()
        .filter_map(|q| {
            let q = q.as_array()?;
            Some([Nm::from_mm(q.first()?.as_f64()?), Nm::from_mm(q.get(1)?.as_f64()?)])
        })
        .collect();
    if pts.len() < 3 {
        return Err("At least three [x, y] points are needed".into());
    }
    Ok(pts)
}

/// MCP tools `place_arc`, `place_fill` and `place_region` (millimetres and degrees). `width` is the
/// default arc width. Validates everything before the board is touched.
pub fn mcp_place(tool: &str, p: &mut Pcb, a: &Value, width: Nm) -> Result<Value, String> {
    let name = a.get("layer").and_then(Value::as_str).unwrap_or("Top Layer");
    let layer = Layer::from_name(name).ok_or_else(|| format!("Unknown layer '{name}'"))?;
    if layer.is_copper() && !p.stackup.copper_layers().contains(&layer) {
        return Err(format!("This board has no {} (its copper layers are {})", layer.name(), copper_names(p)));
    }
    match tool {
        "place_arc" => {
            let c = [Nm::from_mm(mm_arg(a, "x")?), Nm::from_mm(mm_arg(a, "y")?)];
            let radius = Nm::from_mm(mm_arg(a, "radius")?);
            if radius <= Nm::ZERO {
                return Err("'radius' must be more than 0".into());
            }
            let (start, end) = norm_angles(deg_arg(a, "start_angle")?, deg_arg(a, "end_angle")?);
            let width = a.get("width").and_then(Value::as_f64).map_or(width, Nm::from_mm).max(Nm::from_mm(0.05));
            p.arcs.push(BoardArc {
                locked: false,
                layer,
                net: NetId(0),
                center: c,
                radius,
                start_deg: start,
                end_deg: end,
                width,
            });
            Ok(
                json!({"layer": layer.name(), "x": c[0].mm(), "y": c[1].mm(), "radius": radius.mm(), "start_angle": start, "end_angle": end, "width": width.mm()}),
            )
        }
        "place_fill" => {
            let (x1, y1) = (Nm::from_mm(mm_arg(a, "x1")?), Nm::from_mm(mm_arg(a, "y1")?));
            let (x2, y2) = (Nm::from_mm(mm_arg(a, "x2")?), Nm::from_mm(mm_arg(a, "y2")?));
            if x1 == x2 || y1 == y2 {
                return Err("A fill needs two different corners (x1 != x2 and y1 != y2)".into());
            }
            let rot_deg = a.get("rotation").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let f = Fill {
                locked: false,
                layer,
                net: NetId(0),
                min: [x1.min(x2), y1.min(y2)],
                max: [x1.max(x2), y1.max(y2)],
                rot_deg,
            };
            let out = json!({"layer": layer.name(), "x1": f.min[0].mm(), "y1": f.min[1].mm(), "x2": f.max[0].mm(), "y2": f.max[1].mm(), "rotation": rot_deg});
            p.fills.push(f);
            Ok(out)
        }
        "place_region" => {
            let outline = xy_list(a)?;
            let n = outline.len();
            p.regions.push(Region {
                locked: false,
                layer,
                net: NetId(0),
                outline,
                cutouts: vec![],
                generated: None,
            });
            Ok(json!({"layer": layer.name(), "vertices": n}))
        }
        _ => Err(format!("Unknown tool {tool}")),
    }
}

fn copper_names(p: &Pcb) -> String {
    p.stackup.copper_layers().iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
}

fn r3(v: f32) -> f64 {
    (v as f64 * 1000.0).round() / 1000.0
}

/// The `arcs` list of `get_pcb`.
pub fn arcs_json(p: &Pcb) -> Value {
    Value::Array(
        p.arcs
            .iter()
            .map(|a| {
                let (c, r, a0, a1) = arc_geom(a);
                json!({"layer": a.layer.name(), "x": r3(c.x), "y": r3(c.y), "radius": r3(r), "start_angle": a0, "end_angle": a1, "width": r3(a.width.mm())})
            })
            .collect(),
    )
}

/// The `fills` list of `get_pcb`.
pub fn fills_json(p: &Pcb) -> Value {
    Value::Array(
        p.fills
            .iter()
            .map(|f| json!({"layer": f.layer.name(), "x1": r3(f.min[0].mm()), "y1": r3(f.min[1].mm()), "x2": r3(f.max[0].mm()), "y2": r3(f.max[1].mm()), "rotation": f.rot_deg}))
            .collect(),
    )
}

/// The `regions` list of `get_pcb`.
pub fn regions_json(p: &Pcb) -> Value {
    Value::Array(
        p.regions
            .iter()
            .map(|r| {
                let points: Vec<[f64; 2]> = r.outline.iter().map(|q| [r3(q[0].mm()), r3(q[1].mm())]).collect();
                json!({"layer": r.layer.name(), "points": points, "cutouts": r.cutouts.len(), "area": r3(region_area(r))})
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    /// The object under the point: the first of `hits`.
    fn hit(pcb: &Pcb, w: Pos2, tol: f32) -> Option<PcbSel> {
        hits(pcb, w, tol).first().copied()
    }

    use super::*;
    use crate::units::Nm;
    use eframe::egui::{pos2, Rect};

    fn sq(x: f32, y: f32) -> Pos2 {
        pos2(x, y)
    }

    /// L-shaped (concave) outline, counter-clockwise: a 4 x 1 foot and a 1 x 2 upright, area 6.
    fn l_shape() -> Vec<Pos2> {
        vec![sq(0.0, 0.0), sq(4.0, 0.0), sq(4.0, 1.0), sq(1.0, 1.0), sq(1.0, 3.0), sq(0.0, 3.0)]
    }

    #[test]
    fn point_in_concave_polygon() {
        let poly = l_shape();
        assert!(point_in_polygon(&poly, sq(3.0, 0.5)), "in the foot of the L");
        assert!(point_in_polygon(&poly, sq(0.5, 2.0)), "in the upright of the L");
        assert!(!point_in_polygon(&poly, sq(2.0, 2.0)), "in the notch of the L");
        assert!(!point_in_polygon(&poly, sq(-1.0, 0.5)), "outside");
        // Same answer with the outline clockwise.
        let mut rev = poly.clone();
        rev.reverse();
        assert!(point_in_polygon(&rev, sq(3.0, 0.5)));
        assert!(!point_in_polygon(&rev, sq(2.0, 2.0)));
    }

    #[test]
    fn ear_clipping_gives_n_minus_2_triangles_with_the_polygon_area() {
        for poly in [l_shape(), vec![sq(0.0, 0.0), sq(3.0, 0.0), sq(3.0, 3.0), sq(0.0, 3.0)]] {
            let tris = triangulate(&poly);
            assert_eq!(tris.len(), poly.len() - 2);
            let total: f32 = tris.iter().map(|t| polygon_area(&[poly[t[0]], poly[t[1]], poly[t[2]]])).sum();
            assert!(
                (total - polygon_area(&poly)).abs() < 1e-4,
                "triangles cover {total}, polygon {}",
                polygon_area(&poly)
            );
        }
        // A star with 10 vertices (concave) and a clockwise winding.
        let star: Vec<Pos2> = (0..10)
            .map(|k| {
                let r = if k % 2 == 0 { 5.0 } else { 2.0 };
                let a = (k as f32 * 36.0).to_radians();
                pos2(10.0 + r * a.cos(), 10.0 - r * a.sin())
            })
            .collect();
        let tris = triangulate(&star);
        assert_eq!(tris.len(), 8);
        let total: f32 = tris.iter().map(|t| polygon_area(&[star[t[0]], star[t[1]], star[t[2]]])).sum();
        assert!((total - polygon_area(&star)).abs() < 1e-3);
        assert!(triangulate(&star[..2]).is_empty());
    }

    #[test]
    fn arc_hit_distance() {
        // Quarter arc, radius 10, from 0 to 90 degrees.
        let c = pos2(0.0, 0.0);
        let d_on = arc_distance(
            c,
            10.0,
            0.0,
            90.0,
            pos2(12.0 * std::f32::consts::FRAC_1_SQRT_2, 12.0 * std::f32::consts::FRAC_1_SQRT_2),
        );
        assert!((d_on - 2.0).abs() < 1e-3, "2 mm outside the arc, got {d_on}");
        assert!(arc_distance(c, 10.0, 0.0, 90.0, pos2(7.071_068, 7.071_068)) < 1e-3);
        // Behind the arc: nearest end is (0, 10).
        let d_out = arc_distance(c, 10.0, 0.0, 90.0, pos2(-10.0, 0.0));
        assert!((d_out - 200f32.sqrt()).abs() < 1e-3, "got {d_out}");
    }

    #[test]
    fn arc_hit_respects_width_through_pcb_hit() {
        let mut pcb = Pcb::default();
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            center: [Nm::from_mm(20.0), Nm::from_mm(20.0)],
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 180.0,
            width: Nm::from_mm(0.5),
        });
        assert_eq!(
            hit(&pcb, pos2(20.0, 25.2), 0.1),
            Some(PcbSel::Arc(0)),
            "0.2 mm off the centre line, half width 0.25"
        );
        assert_eq!(hit(&pcb, pos2(20.0, 25.6), 0.1), None);
    }

    #[test]
    fn rotated_fill_hit() {
        // 4 x 2 mm box centred on (2, 1), turned 90 degrees: it now spans x 1..3 and y -1..3.
        let f = Fill {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            min: [Nm::ZERO, Nm::ZERO],
            max: [Nm::from_mm(4.0), Nm::from_mm(2.0)],
            rot_deg: 90.0,
        };
        assert!(fill_contains(&f, pos2(2.5, -0.5), 0.0));
        assert!(!fill_contains(&f, pos2(3.5, 1.0), 0.0), "inside the unturned box only");
        let flat = Fill { rot_deg: 0.0, ..f.clone() };
        assert!(fill_contains(&flat, pos2(3.5, 1.0), 0.0));
        // The corner (-2, -1) of the box turns to (1, -2) about the centre, i.e. (3, -1) on the board.
        let corners = fill_corners(&f);
        assert!((corners[0].x - 3.0).abs() < 1e-3 && (corners[0].y + 1.0).abs() < 1e-3, "got {:?}", corners[0]);
        assert!((polygon_area(&corners) - 8.0).abs() < 1e-3);
    }

    #[test]
    fn region_area_and_cutout_hit() {
        let square = vec![pos2(0.0, 0.0), pos2(4.0, 0.0), pos2(4.0, 4.0), pos2(0.0, 4.0)]
            .into_iter()
            .map(|q| pt_from_mm_f32([q.x, q.y]))
            .collect();
        let hole = vec![pos2(1.0, 1.0), pos2(3.0, 1.0), pos2(3.0, 3.0), pos2(1.0, 3.0)]
            .into_iter()
            .map(|q| pt_from_mm_f32([q.x, q.y]))
            .collect();
        let r = Region {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            outline: square,
            cutouts: vec![hole],
            generated: None,
        };
        assert!((region_area(&r) - 12.0).abs() < 1e-3);
        assert!(region_contains(&r, pos2(0.5, 0.5)));
        assert!(!region_contains(&r, pos2(2.0, 2.0)), "inside the cutout");
        assert!(!region_contains(&r, pos2(5.0, 2.0)));
    }

    #[test]
    fn concave_region_hit_uses_the_real_outline() {
        let outline = l_shape().into_iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
        let r = Region {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            outline,
            cutouts: vec![],
            generated: None,
        };
        assert!((region_area(&r) - 6.0).abs() < 1e-3, "L of 4x1 + 1x2 = 6 sq mm, got {}", region_area(&r));
        assert!(!region_contains(&r, pos2(2.5, 2.5)));
    }

    #[test]
    fn angles_are_normalised() {
        assert_eq!(norm_angles(0.0, 90.0), (0.0, 90.0));
        assert_eq!(norm_angles(90.0, 0.0), (90.0, 360.0));
        assert_eq!(norm_angles(-90.0, 0.0), (270.0, 360.0));
        assert_eq!(norm_angles(30.0, 30.0), (30.0, 390.0), "zero sweep is a full circle");
    }

    #[test]
    fn drc_reports_objects_off_the_board() {
        let mut pcb = Pcb::default();
        let board = Rect::from_min_size(Pos2::ZERO, vec2(80.0, 60.0));
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            min: [Nm::from_mm(70.0), Nm::from_mm(5.0)],
            max: [Nm::from_mm(90.0), Nm::from_mm(10.0)],
            rot_deg: 0.0,
        });
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Bottom,
            net: NetId(0),
            center: [Nm::from_mm(40.0), Nm::from_mm(30.0)],
            radius: Nm::from_mm(5.0),
            start_deg: 0.0,
            end_deg: 360.0,
            width: Nm::from_mm(0.2),
        });
        let msgs = drc(&pcb, board);
        assert_eq!(msgs, vec![(0, "Fill on Top Layer leaves the board outline".to_string())]);
        pcb.arcs[0].center = [Nm::from_mm(76.0), Nm::from_mm(30.0)];
        assert_eq!(drc(&pcb, board).len(), 2);
    }

    #[test]
    fn move_keeps_the_shape_and_reports_no_change_at_the_anchor() {
        let mut pcb = Pcb::default();
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            min: [Nm::from_mm(0.0), Nm::from_mm(0.0)],
            max: [Nm::from_mm(2.0), Nm::from_mm(2.0)],
            rot_deg: 0.0,
        });
        let at = anchor(&pcb, PcbSel::Fill(0)).unwrap();
        assert!(!move_to(&mut pcb, PcbSel::Fill(0), pt_from_mm_f32([at.x, at.y])));
        assert!(move_to(&mut pcb, PcbSel::Fill(0), pt_from_mm_f32([5.0, 5.0])));
        assert_eq!(pcb.fills[0].min, [Nm::from_mm(4.0), Nm::from_mm(4.0)]);
        assert_eq!(pcb.fills[0].max, [Nm::from_mm(6.0), Nm::from_mm(6.0)]);
    }

    #[test]
    fn mcp_place_validates_and_stores_mm() {
        let mut pcb = Pcb::default();
        let a = json!({"layer": "Top Layer", "x": 10.0, "y": 10.0, "radius": 2.0, "start_angle": 0.0, "end_angle": 90.0});
        assert!(mcp_place("place_arc", &mut pcb, &a, Nm::from_mm(0.3)).is_ok());
        assert_eq!(pcb.arcs[0].radius, Nm::from_mm(2.0));
        assert_eq!(pcb.arcs[0].width, Nm::from_mm(0.3));
        let bad = json!({"layer": "Top Layer", "x": 10.0, "y": 10.0, "radius": 0.0, "start_angle": 0.0, "end_angle": 90.0});
        assert!(mcp_place("place_arc", &mut pcb, &bad, Nm::from_mm(0.3)).is_err());
        let few = json!({"layer": "Top Layer", "points": [[0, 0], [1, 1]]});
        assert!(mcp_place("place_region", &mut pcb, &few, Nm::from_mm(0.3)).is_err());
        assert_eq!(pcb.regions.len(), 0);
    }

    #[test]
    fn pcb_with_one_of_each_round_trips_through_json() {
        let mut pcb = Pcb::default();
        pcb.arcs.push(BoardArc {
            locked: false,
            layer: Layer::Bottom,
            net: NetId(3),
            center: [Nm::from_mm(10.0), Nm::from_mm(12.5)],
            radius: Nm::from_mm(1.25),
            start_deg: 15.0,
            end_deg: 200.0,
            width: Nm::from_mm(0.25),
        });
        pcb.fills.push(Fill {
            locked: false,
            layer: Layer::Top,
            net: NetId(0),
            min: [Nm::from_mm(1.0), Nm::from_mm(2.0)],
            max: [Nm::from_mm(4.0), Nm::from_mm(3.0)],
            rot_deg: 30.0,
        });
        pcb.regions.push(Region {
            locked: false,
            layer: Layer::Mid(1),
            net: NetId(0),
            outline: vec![
                [Nm::from_mm(0.0), Nm::from_mm(0.0)],
                [Nm::from_mm(5.0), Nm::from_mm(0.0)],
                [Nm::from_mm(5.0), Nm::from_mm(5.0)],
            ],
            cutouts: vec![vec![
                [Nm::from_mm(1.0), Nm::from_mm(1.0)],
                [Nm::from_mm(2.0), Nm::from_mm(1.0)],
                [Nm::from_mm(2.0), Nm::from_mm(2.0)],
            ]],
            generated: None,
        });
        let text = serde_json::to_string(&pcb).unwrap();
        let back: Pcb = serde_json::from_str(&text).unwrap();
        assert_eq!(back.arcs, pcb.arcs);
        assert_eq!(back.fills, pcb.fills);
        assert_eq!(back.regions, pcb.regions);
    }
}

#[cfg(test)]
mod placement_turn_tests {
    use super::*;
    use crate::units::Nm;

    #[test]
    fn a_fill_drawn_after_space_is_turned_about_its_centre() {
        let mut pcb = Pcb::default();
        let mut st = PcbState::new();
        st.set_tool(PcbTool::Fill);
        st.rot_deg = 270.0;
        assert!(!fill_click(&mut pcb, &mut st, eframe::egui::pos2(0.0, 0.0)), "the first corner only");
        assert!(fill_click(&mut pcb, &mut st, eframe::egui::pos2(4.0, 2.0)));
        assert_eq!(pcb.fills.len(), 1);
        assert_eq!(pcb.fills[0].rot_deg, 270.0);
        assert_eq!(pcb.fills[0].max, [Nm::from_mm(4.0), Nm::from_mm(2.0)]);
    }
}
