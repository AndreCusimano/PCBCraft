//! Copper pours: 2D and 3D drawing of the filled copper, selection, the Polygon Pour placement tool,
//! the Properties panel and Repour. The fill itself is `board::pour`; every edit here refills.
//! Shared PCB code only calls into this file (one line per place, see `pcb/mod.rs`).
//!
//! While editing, geometry is in board millimetres (`Pos2`); stored objects keep `Nm`.

use super::edit::push_undo;
use super::poly::{point_in_polygon, triangulate};
use super::{PView, PcbSel, PcbState, PcbTool};
use crate::board::{geom2d, pour};
use crate::model::*;
use crate::sheet::p2;
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{vec2, Color32, Key, Mesh, Painter, Pos2, Rect, Response, Shape, Stroke, Ui};

/// Object-visibility slot of pours and their cutouts (`PcbState::obj_vis`): Polygons.
const O_TRACK: usize = super::obj_kind::BoardKind::Polygons.idx();
/// Colours of the 3D view (as `obj_copper` uses for copper and the board).
const COPPER_3D: Color32 = Color32::from_rgb(0x2c, 0x78, 0x38);
const BOARD_3D: Color32 = Color32::from_rgb(0x1c, 0x5a, 0x2a);
/// Background of the 2D view; holes of a pour are painted in it (as region cut-outs are).
const BG_2D: Color32 = Color32::BLACK;

fn pts(v: &[Pt]) -> Vec<Pos2> {
    v.iter().map(|q| p2(pt_mm(*q))).collect()
}

fn fill_poly(p: &Painter, poly: &[Pos2], col: Color32) {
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

/// The filled copper of one pour, triangulated on the spot (3D view): each island in `col`, its
/// holes in `cut`.
fn draw_filled_live(p: &Painter, pv: &PView, q: &Pour, col: Color32, cut: Color32) {
    for poly in &q.filled {
        let outer: Vec<Pos2> = pts(&poly.outer).into_iter().map(|c| pv.s(c)).collect();
        fill_poly(p, &outer, col);
        for h in &poly.holes {
            let hole: Vec<Pos2> = pts(h).into_iter().map(|c| pv.s(c)).collect();
            fill_poly(p, &hole, cut);
        }
    }
}

/// Paints triangles (board mm, from the plane cache) in `col` on the screen.
fn fill_tris(p: &Painter, pv: &PView, tris: &[[Pos2; 3]], col: Color32) {
    if tris.is_empty() {
        return;
    }
    let mut mesh = Mesh::default();
    for t in tris {
        let base = mesh.vertices.len() as u32;
        for q in t {
            mesh.colored_vertex(pv.s(*q), col);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    p.add(Shape::mesh(mesh));
}

/// Pours on one layer of the 2D view. An unfilled pour shows its outline only. A pour whose box
/// misses the view is not drawn; the filled copper comes from the plane cache.
pub(super) fn draw_layer(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, l: Layer) {
    let Some(col) = st.obj_col(O_TRACK, st.color(l)) else { return };
    let view = super::draw2d::view_box(pv, p.clip_rect());
    for (i, q) in pcb.pours.iter().enumerate().filter(|(_, q)| q.layer == l) {
        if !super::draw2d::pts_box(pts(&q.outline), 0.0).intersects(view) {
            continue;
        }
        if q.filled.is_empty() {
            let screen: Vec<Pos2> = pts(&q.outline).into_iter().map(|c| pv.s(c)).collect();
            p.add(Shape::closed_line(screen, Stroke::new(1.0_f32, col.gamma_multiply(0.5))));
        } else if let Some(t) = st.planes.pours.get(i) {
            fill_tris(p, pv, &t.solid, col);
            fill_tris(p, pv, &t.cut, BG_2D);
        }
    }
}

/// Pours of the side shown in the 3D view, drawn like copper.
pub(super) fn draw_3d(p: &Painter, pv: &PView, pcb: &Pcb, side: Layer) {
    for q in pcb.pours.iter().filter(|q| q.layer == side) {
        draw_filled_live(p, pv, q, COPPER_3D, BOARD_3D);
    }
}

/// Highlight of the selected pour: its outline and a handle at each corner.
pub(super) fn draw_selection(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, hl: Color32) {
    let PcbSel::Pour(i) = sel else { return };
    let Some(q) = pcb.pours.get(i) else { return };
    let screen: Vec<Pos2> = pts(&q.outline).into_iter().map(|c| pv.s(c)).collect();
    for c in &screen {
        p.rect_filled(Rect::from_center_size(*c, vec2(6.0, 6.0)), 0.0, hl);
    }
    p.add(Shape::closed_line(screen, Stroke::new(1.5_f32, hl)));
}

/// A pour under the cursor: the last one drawn whose outline holds the point.
pub(super) fn hits(pcb: &Pcb, w: Pos2) -> Vec<PcbSel> {
    pcb.pours
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, q)| q.outline.len() >= 3 && point_in_polygon(&pts(&q.outline), w))
        .map(|(i, _)| PcbSel::Pour(i))
        .collect()
}

/// Bounding box of a pour's outline in board millimetres (Zoom Selected).
pub(super) fn bbox(pcb: &Pcb, sel: PcbSel) -> Option<Rect> {
    let PcbSel::Pour(i) = sel else { return None };
    let q = pcb.pours.get(i)?;
    Some(Rect::from_points(&pts(&q.outline)))
}

// ---------------------------------------------------------------- placement tool

/// Esc while a pour (or a cutout) is half drawn: drops its corners and keeps the tool. False when there is nothing to drop.
pub(super) fn cancel_pending(st: &mut PcbState) -> bool {
    if matches!(st.tool, PcbTool::Pour | PcbTool::PourCutout) && !st.route.is_empty() {
        st.route.clear();
        true
    } else {
        false
    }
}

/// Clicks of the Polygon Pour tool: each click adds a corner (kept in `st.route`); a double-click on
/// the last corner, a right-click or Enter closes the outline and fills it. True when a pour was placed.
pub(super) fn place_input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, ui: &Ui, at: Option<Pos2>) -> bool {
    let enter = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Enter));
    if resp.secondary_clicked() || enter {
        return close(pcb, st);
    }
    match at {
        Some(p) if resp.clicked() => {
            if st.route.last().is_some_and(|last| last.distance(p) < 1e-3) {
                return close(pcb, st);
            }
            st.route.push(p);
            false
        }
        _ => false,
    }
}

/// Places the pour from the corners in `st.route`. Its net is the net of the pad under the first
/// corner, if there is one; otherwise it has no net until the Properties panel sets one. The
/// Polygon Cutout tool places a cutout instead (on the current copper layer).
fn close(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if st.route.len() < 3 {
        st.route.clear();
        return false;
    }
    let layer = if st.layer.is_copper() { st.layer } else { Layer::Top };
    let outline: Vec<Pt> = st.route.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
    if st.tool == PcbTool::PourCutout {
        // Multi-Layer is the one non-copper layer a cutout takes: it cuts every copper layer.
        let layer = if st.layer == Layer::MultiLayer { Layer::MultiLayer } else { layer };
        push_undo(pcb, st);
        pcb.pour_cutouts.push(PourCutout {
            locked: false,
            layer,
            points: outline,
        });
        pour::fill_all(pcb);
        st.sel = PcbSel::PourCutout(pcb.pour_cutouts.len() - 1);
        st.route.clear();
        return true;
    }
    let net = pad_net_at(pcb, st.route[0]);
    push_undo(pcb, st);
    let name = crate::model::new_pour_name(pcb, net, layer);
    pcb.pours.push(Pour {
        locked: false,
        fill_mode: crate::model::PourFill::Solid,
        pad_connect: crate::model::PadConnect::Rule,
        name,
        layer,
        net,
        outline,
        priority: 0,
        remove_dead: false,
        remove_islands: true,
        min_area_mm2: 0.0,
        filled: vec![],
    });
    pour::fill_all(pcb);
    st.sel = PcbSel::Pour(pcb.pours.len() - 1);
    st.route.clear();
    true
}

/// The net of the pad under a board point (either side), or no net.
fn pad_net_at(pcb: &Pcb, at: Pos2) -> NetId {
    let c = pt_from_mm_f32([at.x, at.y]);
    let d = Nm::from_mm(0.01);
    let probe: geom2d::Shape = vec![geom2d::Polygon {
        outer: vec![[c[0] - d, c[1] - d], [c[0] + d, c[1] - d], [c[0] + d, c[1] + d], [c[0] - d, c[1] + d]],
        holes: vec![],
    }];
    for item in geom2d::all_items(pcb) {
        if !matches!(item, BoardItem::Pad { .. }) {
            continue;
        }
        let net = pour::item_net(pcb, item);
        if net.is_none() {
            continue;
        }
        let hit = [Layer::Top, Layer::Bottom]
            .iter()
            .any(|l| geom2d::distance(&probe, &geom2d::item_shape(pcb, item, *l)).0 == Nm::ZERO);
        if hit {
            return net;
        }
    }
    NetId::NONE
}

/// The outline being drawn, under the cursor, in the layer's colour.
pub(super) fn draw_preview(p: &Painter, pv: &PView, st: &PcbState, cur: Option<Pos2>) {
    if !matches!(st.tool, PcbTool::Pour | PcbTool::PourCutout) {
        return;
    }
    let Some(cur) = cur else { return };
    let col = st.color(if st.layer.is_copper() { st.layer } else { Layer::Top }).gamma_multiply(0.7);
    let mut poly = st.route.clone();
    poly.push(cur);
    let screen: Vec<Pos2> = poly.iter().map(|q| pv.s(*q)).collect();
    if st.tool == PcbTool::PourCutout {
        let col = if st.layer == Layer::MultiLayer { MULTI_GREY } else { col };
        hatch(p, &screen, col, HATCH_STEP);
    } else if screen.len() >= 3 {
        fill_poly(p, &screen, col.gamma_multiply(0.35));
    }
    p.add(Shape::line(screen, Stroke::new(1.0_f32, col)));
}

// ---------------------------------------------------------------- polygon cutouts

/// Spacing (screen pixels) of the hatch lines of a cutout.
const HATCH_STEP: f32 = 6.0;

/// Hatch lines at 45 degrees across a screen polygon: each line runs between the points where it
/// crosses the outline, so nothing is drawn outside the polygon.
fn hatch(p: &Painter, poly: &[Pos2], col: Color32, step: f32) {
    if poly.len() < 3 {
        return;
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    for q in poly {
        lo = lo.min(q.x + q.y);
        hi = hi.max(q.x + q.y);
    }
    let mut c = lo;
    while c <= hi {
        let mut xs: Vec<f32> = Vec::new();
        for k in 0..poly.len() {
            let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
            let (fa, fb) = (a.x + a.y - c, b.x + b.y - c);
            if (fa < 0.0) != (fb < 0.0) {
                let t = fa / (fa - fb);
                xs.push(a.x + t * (b.x - a.x));
            }
        }
        xs.sort_by(|a, b| a.total_cmp(b));
        for pair in xs.chunks(2).filter(|p| p.len() == 2) {
            // On the line x + y = c: the point at x is (x, c - x).
            p.line_segment([Pos2::new(pair[0], c - pair[0]), Pos2::new(pair[1], c - pair[1])], Stroke::new(1.0_f32, col));
        }
        c += step;
    }
}

/// Grey of the Multi-Layer cutouts (hatch and outline), so they read apart from the copper colours.
const MULTI_GREY: Color32 = Color32::from_gray(0x9a);

/// Cutouts of one copper layer in the 2D view: hatched and outlined in the layer's colour. Pours on the
/// layer leave these areas empty (see `board::pour`), so the copper shows through the hatch.
/// Multi-Layer cutouts are drawn once by `draw_multi_cutouts`, not here.
pub(super) fn draw_cutouts(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState, l: Layer) {
    if !l.is_copper() {
        return;
    }
    let Some(col) = st.obj_col(O_TRACK, st.color(l)) else { return };
    let view = super::draw2d::view_box(pv, p.clip_rect());
    for c in pcb.pour_cutouts.iter().filter(|c| c.layer == l && c.points.len() >= 3) {
        if !super::draw2d::pts_box(pts(&c.points), 0.0).intersects(view) {
            continue;
        }
        let screen: Vec<Pos2> = pts(&c.points).into_iter().map(|q| pv.s(q)).collect();
        hatch(p, &screen, col.gamma_multiply(0.6), HATCH_STEP);
        p.add(Shape::closed_line(screen, Stroke::new(1.0_f32, col)));
    }
}

/// Multi-Layer cutouts in the 2D view: one grey hatch and outline each, drawn over the copper layers
/// (the hatch is translucent, so the copper shows through). The caller checks that a copper layer is visible.
pub(super) fn draw_multi_cutouts(p: &Painter, pv: &PView, pcb: &Pcb, st: &PcbState) {
    let Some(col) = st.obj_col(O_TRACK, MULTI_GREY) else { return };
    let view = super::draw2d::view_box(pv, p.clip_rect());
    let hatch_col = Color32::from_rgba_unmultiplied(0x9a, 0x9a, 0x9a, 150);
    for c in pcb.pour_cutouts.iter().filter(|c| c.layer == Layer::MultiLayer && c.points.len() >= 3) {
        if !super::draw2d::pts_box(pts(&c.points), 0.0).intersects(view) {
            continue;
        }
        let screen: Vec<Pos2> = pts(&c.points).into_iter().map(|q| pv.s(q)).collect();
        hatch(p, &screen, hatch_col, HATCH_STEP);
        p.add(Shape::closed_line(screen, Stroke::new(1.0_f32, col)));
    }
}

/// Highlight of the selected cutout: its outline and a handle at each corner.
pub(super) fn draw_cutout_selection(p: &Painter, pv: &PView, pcb: &Pcb, sel: PcbSel, hl: Color32) {
    let PcbSel::PourCutout(i) = sel else { return };
    let Some(c) = pcb.pour_cutouts.get(i) else { return };
    let screen: Vec<Pos2> = pts(&c.points).into_iter().map(|q| pv.s(q)).collect();
    for q in &screen {
        p.rect_filled(Rect::from_center_size(*q, vec2(6.0, 6.0)), 0.0, hl);
    }
    p.add(Shape::closed_line(screen, Stroke::new(1.5_f32, hl)));
}

/// A cutout under the cursor: the last one whose outline holds the point.
pub(super) fn cutout_hits(pcb: &Pcb, w: Pos2) -> Vec<PcbSel> {
    pcb.pour_cutouts
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, c)| c.points.len() >= 3 && point_in_polygon(&pts(&c.points), w))
        .map(|(i, _)| PcbSel::PourCutout(i))
        .collect()
}

/// Bounding box of a cutout's outline in board millimetres.
pub(super) fn cutout_bbox(pcb: &Pcb, sel: PcbSel) -> Option<Rect> {
    let PcbSel::PourCutout(i) = sel else { return None };
    let c = pcb.pour_cutouts.get(i)?;
    Some(Rect::from_points(&pts(&c.points)))
}

/// The point a cutout is dragged by (its first corner), in board millimetres.
pub(super) fn cutout_anchor(pcb: &Pcb, sel: PcbSel) -> Option<Pos2> {
    let PcbSel::PourCutout(i) = sel else { return None };
    pcb.pour_cutouts.get(i)?.points.first().map(|q| p2(pt_mm(*q)))
}

/// Drags a cutout so its first corner lands on `to`, then refills the pours. False when nothing moves.
pub(super) fn cutout_drag_to(pcb: &mut Pcb, sel: PcbSel, to: Pt) -> bool {
    let PcbSel::PourCutout(i) = sel else { return false };
    let Some(first) = pcb.pour_cutouts.get(i).and_then(|c| c.points.first().copied()) else {
        return false;
    };
    let d = [to[0] - first[0], to[1] - first[1]];
    if d == [Nm::ZERO; 2] {
        return false;
    }
    super::props_pour::move_outline(&mut pcb.pour_cutouts[i].points, d);
    pour::fill_all(pcb);
    true
}

/// Properties of cutout `i`: its layer (a copper layer of the board), corner count and area. A
/// change refills the pours. Returns true when something changed.
pub(super) fn cutout_properties_ui(ui: &mut eframe::egui::Ui, pcb: &mut Pcb, i: usize, st: &super::PcbState) -> bool {
    // The copper layers, then Multi-Layer (every copper layer) at the end.
    let mut layers: Vec<Layer> = pcb.bar_layers().into_iter().filter(|l| l.is_copper()).collect();
    layers.push(Layer::MultiLayer);
    let Some(c) = pcb.pour_cutouts.get_mut(i) else { return false };
    let mut changed = false;
    ui.label(ui_kit::bold_text("Polygon Cutout"));
    ui.separator();
    // A locked cutout keeps its outline and layer: only its Lock flag can change.
    let locked = c.locked;
    changed |= ui_kit::lock_row(ui, &mut c.locked);
    ui.add_enabled_ui(!locked, |ui| {
        ui_kit::prop_row(ui, "Layer", |ui| {
            changed |= super::props_track::layer_field(ui, "cutout_layer", &mut c.layer, &layers, st)
        })
    });
    ui_kit::prop_row(ui, "Vertices", |ui| ui.label(c.points.len().to_string()));
    let area = geom2d::area_mm2(&vec![geom2d::Polygon {
        outer: c.points.clone(),
        holes: vec![],
    }]);
    ui_kit::prop_row(ui, "Area", |ui| ui.label(format!("{area:.3} sq.mm")));
    if changed {
        pour::fill_all(pcb);
    }
    changed
}

/// Icon of the Polygon Pour tool: a corner-cut solid polygon.
pub(super) fn tool_icon(p: &Painter, c: Pos2, col: Color32) {
    let pts = [vec2(-7.0, -6.0), vec2(7.0, -6.0), vec2(7.0, 2.0), vec2(2.0, 6.0), vec2(-7.0, 6.0)]
        .map(|v| c + v)
        .to_vec();
    fill_poly(p, &pts, col);
}

// ---------------------------------------------------------------- Repour (Properties: props_pour.rs)

/// Repours the whole board (Tools > Polygon Pours > Repour All). Returns true when there are pours.
pub fn repour_all(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    if pcb.pours.is_empty() {
        return false;
    }
    push_undo(pcb, st);
    pour::fill_all(pcb);
    true
}
