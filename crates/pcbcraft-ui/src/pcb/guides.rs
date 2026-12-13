//! Board grid dots, guide lines and cursor snapping.
//!
//! The grid dots sit on the crossings of `Pcb::grid`, counted from the grid origin: the user origin
//! when it is set, else the bottom-left corner of the board. When the dots would be closer than
//! `GRID_DOT_MIN_PX`, only every 2nd, 5th, 10th... crossing is drawn, so each dot is a real crossing.
//! Guides are infinite lines drawn in the 2D view only. `snap_cursor` applies `Pcb::snap_to`:
//! pads, then guide crossings (and points on one guide), then the grid.

use super::geom::{fx, vec_mm};
use super::PView;
use crate::model::{Guide, Pcb};
use crate::sheet::p2;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use eframe::egui::{self, pos2, vec2, Color32, Painter, Pos2, Rect, Stroke, Ui};

/// Grid dots closer than this (screen pixels) are thinned to a coarser stride.
pub const GRID_DOT_MIN_PX: f32 = 6.0;
/// A cursor this close (screen pixels) to a guide or a guide crossing snaps to it.
pub const GUIDE_SNAP_PX: f32 = 6.0;
/// Most dots drawn in one frame.
const GRID_DOT_MAX: f64 = 60_000.0;

/// Grid origin in board nm: the displayed origin (`origin::display_origin`): `Pcb::origin` when the
/// user set it, else the bottom-left corner of the board outline.
pub fn grid_origin_nm(pcb: &Pcb) -> Pt {
    super::origin::display_origin(pcb)
}

/// The grid origin in board mm.
pub fn grid_origin(pcb: &Pcb) -> Pos2 {
    let o = grid_origin_nm(pcb);
    pos2(o[0].mm(), o[1].mm())
}

/// The value a guide shows, in mm: x to the right and y up from the grid origin (for a horizontal
/// guide the value is `origin.y - at`).
pub fn shown_mm(origin: Pt, g: &Guide) -> f32 {
    if g.horizontal {
        Nm(origin[1].0 - g.at.0).mm()
    } else {
        Nm(g.at.0 - origin[0].0).mm()
    }
}

/// The board position (nm) of a guide that shows `shown` mm (inverse of `shown_mm`).
pub fn at_from_shown(origin: Pt, horizontal: bool, shown: f32) -> Nm {
    let v = Nm::from_mm_f32(shown);
    if horizontal {
        Nm(origin[1].0 - v.0)
    } else {
        Nm(origin[0].0 + v.0)
    }
}

/// The centre of a circular guide shown in mm from the grid origin, x to the right and y up.
pub fn circle_centre_shown(origin: Pt, c: [Nm; 3]) -> [f32; 2] {
    [Nm(c[0].0 - origin[0].0).mm(), Nm(origin[1].0 - c[1].0).mm()]
}

/// The board centre (nm, `[x, y, r]` with the radius kept) of a circle that shows `x`, `y` mm from the grid origin.
pub fn circle_from_shown(origin: Pt, c: [Nm; 3], x: f32, y: f32) -> [Nm; 3] {
    [Nm(origin[0].0 + Nm::from_mm_f32(x).0), Nm(origin[1].0 - Nm::from_mm_f32(y).0), c[2]]
}

/// What a guide table cell shows for an axis, in mm: "x"/"y" (the line's own axis or the circle centre) or "r"
/// (the circle radius). `None` where the guide has no such value (shown as "-").
pub fn shown_axis_mm(origin: Pt, g: &Guide, axis: &str) -> Option<f32> {
    match (g.circle, axis) {
        (Some(c), "x") => Some(circle_centre_shown(origin, c)[0]),
        (Some(c), "y") => Some(circle_centre_shown(origin, c)[1]),
        (Some(c), _) => Some(Nm(c[2].0).mm()),
        (None, "r") => None,
        (None, "x") => {
            if g.horizontal {
                None
            } else {
                Some(shown_mm(origin, g))
            }
        }
        (None, _) => {
            if g.horizontal {
                Some(shown_mm(origin, g))
            } else {
                None
            }
        }
    }
}

/// Sets the value of a table cell (`axis` as in `shown_axis_mm`) from mm; a radius is kept at least 0.
pub fn set_shown_axis_mm(origin: Pt, g: &mut Guide, axis: &str, mm: f32) {
    match (g.circle, axis) {
        (Some(c), "x") => g.circle = Some(circle_from_shown(origin, c, mm, circle_centre_shown(origin, c)[1])),
        (Some(c), "y") => g.circle = Some(circle_from_shown(origin, c, circle_centre_shown(origin, c)[0], mm)),
        (Some(c), _) => g.circle = Some([c[0], c[1], Nm::from_mm_f32(mm.max(0.0))]),
        (None, _) => g.at = at_from_shown(origin, g.horizontal, mm),
    }
}

/// Stride (in grid steps) between the drawn dots: the first of 1, 2, 5, 10, 20, 50... whose dots are
/// at least `GRID_DOT_MIN_PX` apart on screen and that keeps the count under `GRID_DOT_MAX` over the
/// visible `vis_w` x `vis_h` mm.
pub fn dot_stride(grid_mm: f32, zoom: f32, vis_w: f32, vis_h: f32) -> u32 {
    let g = grid_mm.max(1e-4) as f64;
    let mut step: u64 = 1;
    let mut n: u64 = 1;
    for _ in 0..12 {
        for m in [1u64, 2, 5] {
            n = step * m;
            let spacing_px = g * n as f64 * zoom as f64;
            let cnt = (vis_w as f64 / (g * n as f64)) * (vis_h as f64 / (g * n as f64));
            if spacing_px >= GRID_DOT_MIN_PX as f64 && cnt <= GRID_DOT_MAX {
                return n as u32;
            }
        }
        step *= 10;
    }
    n as u32
}

/// The grid crossings counted from `origin` with `stride` steps of `grid_mm`, inside `area` (board mm).
pub fn grid_points(origin: Pos2, grid_mm: f32, stride: u32, area: Rect) -> Vec<Pos2> {
    let step = grid_mm as f64 * stride.max(1) as f64;
    let (ox, oy) = (origin.x as f64, origin.y as f64);
    let i0 = ((area.min.x as f64 - ox) / step).ceil() as i64;
    let i1 = ((area.max.x as f64 - ox) / step).floor() as i64;
    let j0 = ((area.min.y as f64 - oy) / step).ceil() as i64;
    let j1 = ((area.max.y as f64 - oy) / step).floor() as i64;
    let mut out = Vec::new();
    for j in j0..=j1 {
        for i in i0..=i1 {
            out.push(pos2((ox + i as f64 * step) as f32, (oy + j as f64 * step) as f32));
        }
    }
    out
}

/// Draws the grid dots over the visible part of the board (2D view).
pub(super) fn draw_grid(p: &Painter, pv: &PView, pcb: &Pcb, rect: Rect) {
    // With a board shape the grid is drawn only inside it; with no board the whole canvas shows the grid.
    let on_screen = Rect::from_two_pos(pv.w(rect.min), pv.w(rect.max));
    let vis = if pcb.has_board() {
        on_screen.intersect(super::geom::pcb_bbox(pcb))
    } else {
        on_screen
    };
    if !vis.is_positive() {
        return;
    }
    let g = pcb.grid.mm().max(0.01);
    let stride = dot_stride(g, pv.z(), vis.width(), vis.height());
    for w in grid_points(grid_origin(pcb), g, stride, vis) {
        // Inside a grid zone's area the zone's own grid is the grid: the global dots stop there.
        let in_zone = super::grid_zones::zone_at(pcb, w).is_some();
        if (!pcb.has_board() || pcb.board_contains(pt_from_mm_f32([w.x, w.y]))) && !in_zone {
            p.rect_filled(Rect::from_center_size(pv.s(w), vec2(1.0, 1.0)), 0.0, grid_dot_color(pcb));
        }
    }
    // The grid zones of the Grid Manager, each inside its own area (pcb/grid_zones.rs).
    super::grid_zones::draw(p, pv, pcb, rect);
}

/// Draws the visible guides as infinite 1 px lines across the view (2D only).
pub(super) fn draw_guides(p: &Painter, pv: &PView, pcb: &Pcb, rect: Rect) {
    for g in pcb.guides.iter().filter(|g| g.visible) {
        let stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(g.color[0], g.color[1], g.color[2], g.color[3]));
        if let Some(c) = g.circle {
            // A circle: 1 px stroke, the radius scaled with the zoom, the centre as the lines' positions.
            let centre = pv.s(pos2(c[0].mm(), c[1].mm()));
            p.circle_stroke(centre, Nm(c[2].0).mm() * pv.z(), stroke);
            continue;
        }
        let at = g.at.mm();
        if g.horizontal {
            let y = pv.s(pos2(0.0, at)).y;
            p.line_segment([pos2(rect.min.x, y), pos2(rect.max.x, y)], stroke);
        } else {
            let x = pv.s(pos2(at, 0.0)).x;
            p.line_segment([pos2(x, rect.min.y), pos2(x, rect.max.y)], stroke);
        }
    }
}

/// The nearest crossing of the grid in use at `w`: an enabled grid zone whose area holds `w`, else the global grid
/// (`grid_zones::snap_at`).
pub fn grid_snap(pcb: &Pcb, w: Pos2) -> Pos2 {
    super::grid_zones::snap_at(pcb, w)
}

/// The nearest crossing of the board's global grid to `w` (grid counted from the grid origin).
pub fn global_grid_snap(pcb: &Pcb, w: Pos2) -> Pos2 {
    let o = grid_origin(pcb);
    let g = pcb.grid.mm().max(0.01);
    pos2(o.x + ((w.x - o.x) / g).round() * g, o.y + ((w.y - o.y) / g).round() * g)
}

/// Snaps a cursor point (board mm) as `Pcb::snap_to` says: a pad hotspot first, then a guide crossing
/// (or a point on one guide within `GUIDE_SNAP_PX`), then the grid. All targets off = `w` unchanged.
pub fn snap_cursor(pcb: &Pcb, w: Pos2, zoom: f32) -> Pos2 {
    let t = pcb.snap_to;
    let tol = GUIDE_SNAP_PX / zoom.max(1e-3);
    // Pads & Vias: one target, a pad centre before a via centre.
    if t.pads {
        if let Some(h) = pad_snap(pcb, w).or_else(|| via_snap(pcb, w)) {
            return h;
        }
    }
    if t.guides {
        if let Some(p) = guide_snap(pcb, w, tol, t.grid) {
            return p;
        }
    }
    if t.grid {
        return grid_snap(pcb, w);
    }
    w
}

/// Snap of a point an object carries while it is moved (a component's origin, a group, a room, a text): only
/// the targets that are on, guides then grid; nothing when both are off. Pads & Vias stays the cursor's own: the
/// moved component's pads go with it, so they would hold it where it is.
pub fn snap_move(pcb: &Pcb, w: Pos2, zoom: f32) -> Pos2 {
    let t = pcb.snap_to;
    if t.guides {
        if let Some(p) = guide_snap(pcb, w, GUIDE_SNAP_PX / zoom.max(1e-3), t.grid) {
            return p;
        }
    }
    if t.grid {
        return grid_snap(pcb, w);
    }
    w
}

/// Pad centre snap: the nearest pad centre within reach of the cursor (the reach of `hotspot`).
fn pad_snap(pcb: &Pcb, w: Pos2) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    for f in &pcb.footprints {
        let Some(def) = pcb.def_of(f) else { continue };
        for pad in &def.pads {
            let p = fx(f, vec_mm(pad.pos));
            let d = p.distance(w);
            if d <= vec_mm(pad.size).max_elem() * 0.6 && best.is_none_or(|b| d < b.0) {
                best = Some((d, p));
            }
        }
    }
    best.map(|b| b.1)
}

/// Via centre snap: the nearest via centre within its diameter of the cursor.
fn via_snap(pcb: &Pcb, w: Pos2) -> Option<Pos2> {
    let mut best: Option<(f32, Pos2)> = None;
    for v in &pcb.vias {
        let p = p2(pt_mm(v.pos));
        let d = p.distance(w);
        if d <= v.dia.mm() && best.is_none_or(|b| d < b.0) {
            best = Some((d, p));
        }
    }
    best.map(|b| b.1)
}

/// Guide snap: a crossing of two visible lines within `tol` (nearest first); else the nearest guide (line or
/// circle) within `tol`, the cursor projected onto it (a line keeps the other coordinate on the grid when `grid` is on).
fn guide_snap(pcb: &Pcb, w: Pos2, tol: f32, grid: bool) -> Option<Pos2> {
    let hs = visible_at(pcb, true);
    let vs = visible_at(pcb, false);
    let mut best: Option<(f32, Pos2)> = None;
    for &y in &hs {
        for &x in &vs {
            if (w.x - x).abs() <= tol && (w.y - y).abs() <= tol {
                let d = (w - pos2(x, y)).length();
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, pos2(x, y)));
                }
            }
        }
    }
    if let Some((_, p)) = best {
        return Some(p);
    }
    let g = grid_snap(pcb, w);
    let mut line: Option<(f32, Pos2)> = None;
    for &y in &hs {
        let d = (w.y - y).abs();
        if d <= tol && line.is_none_or(|b| d < b.0) {
            line = Some((d, pos2(if grid { g.x } else { w.x }, y)));
        }
    }
    for &x in &vs {
        let d = (w.x - x).abs();
        if d <= tol && line.is_none_or(|b| d < b.0) {
            line = Some((d, pos2(x, if grid { g.y } else { w.y })));
        }
    }
    // The nearest of the lines and the circles wins.
    match (line, circle_snap_best(pcb, w, tol)) {
        (Some(l), Some(c)) => Some(if c.0 < l.0 { c.1 } else { l.1 }),
        (l, c) => l.or(c).map(|b| b.1),
    }
}

fn visible_at(pcb: &Pcb, horizontal: bool) -> Vec<f32> {
    pcb.guides
        .iter()
        .filter(|g| g.visible && g.circle.is_none() && g.horizontal == horizontal)
        .map(|g| g.at.mm())
        .collect()
}

/// The nearest snap point of the visible circular guides within `tol` (board mm): the centre when the cursor is
/// that close to it, else the cursor projected onto the circle. Returns (distance, point).
fn circle_snap_best(pcb: &Pcb, w: Pos2, tol: f32) -> Option<(f32, Pos2)> {
    let mut best: Option<(f32, Pos2)> = None;
    for g in pcb.guides.iter().filter(|g| g.visible) {
        let Some(c) = g.circle else { continue };
        let (centre, r) = (pos2(c[0].mm(), c[1].mm()), Nm(c[2].0).mm());
        if let Some(cand) = circle_snap(centre, r, w, tol) {
            if best.is_none_or(|b| cand.0 < b.0) {
                best = Some(cand);
            }
        }
    }
    best
}

/// Snap of the cursor `w` to one circle (centre `c`, radius `r`, board mm) within `tol`: the centre when it is
/// within `tol`, else the point of the circle nearest to `w` when `| |w - c| - r | <= tol`. Returns (distance, point).
pub fn circle_snap(c: Pos2, r: f32, w: Pos2, tol: f32) -> Option<(f32, Pos2)> {
    let dc = (w - c).length();
    if dc <= tol {
        return Some((dc, c));
    }
    let d = (dc - r).abs();
    if d <= tol {
        // The circle point in the cursor's direction (any direction when the cursor is at the centre).
        let dir = if dc > 1e-6 { (w - c) / dc } else { vec2(1.0, 0.0) };
        return Some((d, c + dir * r));
    }
    None
}

/// Colour of the grid dots (`Pcb::grid_color`).
pub fn grid_dot_color(pcb: &Pcb) -> Color32 {
    let c = pcb.grid_color;
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

/// Rows the Guide Manager table always shows; more guides scroll inside it.
const GUIDE_ROWS: usize = 10;
const GUIDE_ROW_H: f32 = 24.0;

/// Guide Manager (Board Properties): one row per guide with On, Color, Name (Horizontal, Vertical or Circular),
/// X, Y, R and a delete button. A line shows its position on its own axis and "-" on the other; a circle shows its
/// centre in X and Y and its radius in R. Values are relative to the grid origin, y up. Three buttons add one of the
/// three kinds (a new circle has its centre at the grid origin and a 5 mm radius). Returns true when the board changed.
pub fn guide_manager_ui(ui: &mut Ui, pcb: &mut Pcb, mm: bool) -> bool {
    use crate::ui_kit;
    use crate::ui_kit::table::{cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
    let mut changed = false;
    let o = grid_origin_nm(pcb);
    let mut remove = None;
    // Three buttons in one row above the table: each adds a guide of its kind.
    let bw = ui_kit::grid_cell_width(ui_kit::visible_width(ui), 3, 4.0);
    let mut added: Option<Guide> = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if ui_kit::bordered_button_enabled(ui, true, "Horizontal", bw)
            .on_hover_text("Adds a horizontal guide through the grid origin")
            .clicked()
        {
            added = Some(Guide::new(true, o[1]));
        }
        if ui_kit::bordered_button_enabled(ui, true, "Vertical", bw)
            .on_hover_text("Adds a vertical guide through the grid origin")
            .clicked()
        {
            added = Some(Guide::new(false, o[0]));
        }
        if ui_kit::bordered_button_enabled(ui, true, "Circular", bw)
            .on_hover_text("Adds a 5 mm circle centred on the grid origin")
            .clicked()
        {
            added = Some(Guide::circle(o, Nm::from_mm(5.0)));
        }
    });
    if let Some(g) = added {
        pcb.guides.push(g);
        changed = true;
    }
    ui.add_space(4.0);
    // Short titles, so all of the columns fit the panel beside the On and Name columns.
    let defs = [
        ColumnDef::new("on", "On", true, 40.0).locked(),
        ColumnDef::new("color", "Color", true, 40.0),
        ColumnDef::new("name", "Name", true, 72.0),
        ColumnDef::new("x", "X", true, 54.0),
        ColumnDef::new("y", "Y", true, 54.0),
        ColumnDef::new("r", "R", true, 54.0),
        ColumnDef::new("delete", "", true, 28.0),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "pcb_guide_table_v2", &defs);
    let ids = saved.set.visible_ids(&defs);
    let n = pcb.guides.len();
    // The value a cell shows in the unit in use ("-" text where the guide has none).
    let unit = |v: f32| if mm { v } else { v / 0.0254 };
    let view = {
        let guides = &pcb.guides;
        ListOrder::new(ui.ctx(), "pcb_guide_table_v2", &ids, n, &["name", "x", "y", "r"], |i, c| {
            let g = &guides[i];
            match c {
                "name" => SortVal::Text(guide_name(g).to_string()),
                "x" | "y" | "r" => match shown_axis_mm(o, g, c) {
                    Some(v) => SortVal::Num(unit(v) as f64),
                    None => SortVal::Text("-".to_string()),
                },
                _ => SortVal::Text(String::new()),
            }
        })
    };
    let mut clicked: Option<usize> = None;
    let mut none = None;
    let guides = &mut pcb.guides;
    let table = view.apply(
        Table::new("pcb_guide_table_v2", &[])
            .columns(&mut saved.set, &defs)
            .row_h(GUIDE_ROW_H)
            .height(GUIDE_ROW_H + 6.0 + GUIDE_ROWS as f32 * GUIDE_ROW_H)
            .not_selectable(),
        &mut clicked,
    );
    table.show(
        ui,
        n,
        &mut none,
        &mut |ui, row, col, rect, _| {
            let i = view.data(row);
            let g = &mut guides[i];
            match ids[col].as_str() {
                "on" => {
                    let mut on = g.visible;
                    if cell_ui(ui, rect).checkbox(&mut on, "").changed() {
                        g.visible = on;
                        changed = true;
                    }
                }
                "color" => {
                    let mut c = Color32::from_rgba_unmultiplied(g.color[0], g.color[1], g.color[2], g.color[3]);
                    if crate::ui_kit::colour_pick(&mut cell_ui(ui, rect), &mut c, egui::color_picker::Alpha::BlendOrAdditive) {
                        g.color = c.to_srgba_unmultiplied();
                        changed = true;
                    }
                }
                "name" => {
                    cell_ui(ui, rect).label(guide_name(g));
                }
                "x" | "y" | "r" => {
                    let col_id = ids[col].as_str();
                    match shown_axis_mm(o, g, col_id) {
                        // no value on this axis: the line's other axis, or the radius of a line
                        None => {
                            cell_ui(ui, rect).label("-");
                        }
                        Some(v) => {
                            let speed = if mm { 0.05 } else { 2.0 };
                            // No unit in the cell (it would not fit): the board's unit, named on hover.
                            let unit_name = if mm { "mm" } else { "mil" };
                            let mut shown = unit(v);
                            if cell_ui(ui, rect)
                                .add(egui::DragValue::new(&mut shown).speed(speed).max_decimals(2))
                                .on_hover_text(unit_name)
                                .changed()
                            {
                                set_shown_axis_mm(o, g, col_id, if mm { shown } else { shown * 0.0254 });
                                changed = true;
                            }
                        }
                    }
                }
                _ => {
                    if ui_kit::icon_button(&mut cell_ui(ui, rect), ui_kit::Icon::Close, "Delete guide").clicked() {
                        remove = Some(i);
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), "pcb_guide_table_v2", clicked);
    saved.end(ui);
    ui.add_space(4.0);
    if let Some(i) = remove {
        pcb.guides.remove(i);
        changed = true;
    }
    changed
}

/// The Name of a guide in the Guide Manager: "Horizontal", "Vertical" or "Circular".
pub fn guide_name(g: &Guide) -> &'static str {
    if g.circle.is_some() {
        "Circular"
    } else if g.horizontal {
        "Horizontal"
    } else {
        "Vertical"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::model::{Guide, SnapTargets};
    use crate::units::Nm;

    #[test]
    fn pads_grid_and_guides_snap_are_on_by_default() {
        let t = SnapTargets::default();
        assert!(t.pads && t.grid && t.guides);
        // A file of format 39 with the old separate flags still reads.
        let old: SnapTargets = serde_json::from_str(r#"{"pads":false,"tracks":true,"vias":true,"grid":true,"guides":false}"#).unwrap();
        assert_eq!(
            old,
            SnapTargets {
                pads: false,
                grid: true,
                guides: false
            }
        );
    }

    fn board(grid_mm: f64) -> Pcb {
        let mut pcb = Pcb::default();
        pcb.grid = Nm::from_mm(grid_mm);
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: false,
            guides: false,
        };
        pcb
    }

    fn near(a: Pos2, b: Pos2) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    #[test]
    fn visible_dot_stride_follows_zoom() {
        // 0.25 mm grid over a 40 x 30 mm view: at 1 px/mm the dots would be 0.25 px apart.
        assert_eq!(dot_stride(0.25, 1.0, 40.0, 30.0), 50, "12.5 px apart at every 50th crossing");
        // At 40 px/mm the crossings are 10 px apart: every one is drawn.
        assert_eq!(dot_stride(0.25, 40.0, 4.0, 3.0), 1);
        // At 20 px/mm one step is 5 px (< 6): every 2nd crossing, 10 px apart.
        assert_eq!(dot_stride(0.25, 20.0, 4.0, 3.0), 2);
        // Every drawn dot is a crossing of the grid counted from the origin.
        let pts = grid_points(pos2(1.0, 10.0), 0.25, 2, Rect::from_min_max(pos2(0.0, 9.0), pos2(2.0, 11.0)));
        assert!(!pts.is_empty());
        for p in pts {
            let kx = (p.x - 1.0) / 0.5;
            let ky = (p.y - 10.0) / 0.5;
            assert!((kx - kx.round()).abs() < 1e-3 && (ky - ky.round()).abs() < 1e-3, "{p:?} is not a crossing");
        }
    }

    #[test]
    fn grid_only_snaps_from_the_bottom_left_corner_until_origin_is_set() {
        let mut pcb = board(0.25); // default board 80 x 60 mm, origin not set
        let w = Pos2::new(1.13, 60.0 - 0.9);
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: true,
            guides: false,
        };
        let p = snap_cursor(&pcb, w, 10.0);
        assert!(near(p, pos2(1.25, 59.0)), "bottom-left origin: {p:?}");
        // With the origin set, the crossings count from it.
        pcb.origin_set = true;
        pcb.origin = [Nm::from_mm(2.0), Nm::from_mm(3.0)];
        let p = snap_cursor(&pcb, Pos2::new(2.6, 3.1), 10.0);
        assert!(near(p, pos2(2.5, 3.0)), "origin set: {p:?}");
    }

    #[test]
    fn all_targets_off_leaves_the_cursor_free() {
        let mut pcb = board(0.25);
        pcb.guides.push(Guide::new(true, Nm::from_mm(5.0)));
        let w = Pos2::new(3.13, 5.02);
        assert_eq!(snap_cursor(&pcb, w, 10.0), w);
    }

    #[test]
    fn guide_crossing_wins_over_grid_and_single_guide() {
        let mut pcb = board(0.25);
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: true,
            guides: true,
        };
        pcb.guides.push(Guide::new(true, Nm::from_mm(5.0)));
        pcb.guides.push(Guide::new(false, Nm::from_mm(3.0)));
        // Zoom 10: 6 px = 0.6 mm reach.
        let p = snap_cursor(&pcb, Pos2::new(3.1, 5.05), 10.0);
        assert!(near(p, pos2(3.0, 5.0)), "crossing: {p:?}");
        // Near the horizontal guide only: on the guide, x on the grid.
        let p = snap_cursor(&pcb, Pos2::new(7.1, 5.3), 10.0);
        assert!(near(p, pos2(7.0, 5.0)), "single guide: {p:?}");
        // Out of reach of both guides: the grid.
        let p = snap_cursor(&pcb, Pos2::new(7.1, 7.3), 10.0);
        assert!(near(p, pos2(7.0, 7.25)), "grid: {p:?}");
    }

    #[test]
    fn circle_snap_centre_and_projection() {
        let c = pos2(10.0, 10.0);
        // Near the centre: the centre itself.
        let (d, p) = circle_snap(c, 5.0, pos2(10.2, 9.9), 0.5).unwrap();
        assert!(near(p, c) && d < 0.5, "centre: {p:?}");
        // Just outside the rim, straight above: projected onto the circle.
        let (d, p) = circle_snap(c, 5.0, pos2(10.0, 15.2), 0.5).unwrap();
        assert!(near(p, pos2(10.0, 15.0)) && (d - 0.2).abs() < 1e-4, "rim: {p:?} {d}");
        // Diagonal: the point on the circle in the cursor's direction.
        let (_, p) = circle_snap(c, 5.0, pos2(13.6, 13.6), 0.5).unwrap();
        let k = 5.0 / 2f32.sqrt();
        assert!(near(p, pos2(10.0 + k, 10.0 + k)), "diagonal: {p:?}");
        // Out of reach (0.6 mm from the rim and 0.6 mm from the centre).
        assert!(circle_snap(c, 5.0, pos2(10.0, 15.6), 0.5).is_none());
        assert!(circle_snap(c, 5.0, pos2(10.0, 10.0 + 0.6), 0.5).is_none());
    }

    #[test]
    fn guide_snap_takes_the_nearest_line_or_circle() {
        let mut pcb = board(0.25);
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: false,
            guides: true,
        };
        pcb.guides.push(Guide::circle([Nm::from_mm(10.0), Nm::from_mm(10.0)], Nm::from_mm(5.0)));
        pcb.guides.push(Guide::new(true, Nm::from_mm(14.8)));
        // The line (0.2 mm away) is nearer than the rim (0.3 mm away): the line wins.
        let p = snap_cursor(&pcb, Pos2::new(3.0, 14.9), 10.0);
        assert!(near(p, pos2(3.0, 14.8)), "line: {p:?}");
        // Only the rim within reach.
        let p = snap_cursor(&pcb, Pos2::new(10.0, 15.3), 10.0);
        assert!(near(p, pos2(10.0, 15.0)), "rim: {p:?}");
        // A hidden circle does not snap.
        pcb.guides[0].visible = false;
        assert_eq!(snap_cursor(&pcb, Pos2::new(10.0, 15.45), 10.0), Pos2::new(10.0, 15.45));
    }

    #[test]
    fn a_moved_object_snaps_only_to_the_targets_that_are_on() {
        let mut pcb = board(1.0);
        pcb.guides.push(Guide::new(true, Nm::from_mm(14.8)));
        let w = Pos2::new(3.3, 14.9);
        // Everything off: the object goes where the pointer is.
        assert_eq!(snap_move(&pcb, w, 10.0), w);
        // Guides only: onto the guide, x stays free (no grid).
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: false,
            guides: true,
        };
        assert!(near(snap_move(&pcb, w, 10.0), pos2(3.3, 14.8)));
        // Away from any guide with the grid off: free.
        assert_eq!(snap_move(&pcb, Pos2::new(3.3, 20.4), 10.0), Pos2::new(3.3, 20.4));
        // Grid only: the grid crossing, the guide is ignored.
        pcb.snap_to = SnapTargets {
            pads: false,
            grid: true,
            guides: false,
        };
        assert!(near(snap_move(&pcb, w, 10.0), pos2(3.0, 15.0)));
    }

    #[test]
    fn circle_values_are_the_centre_and_radius_relative_to_the_origin() {
        let origin = [Nm::from_mm(2.0), Nm::from_mm(50.0)];
        let g = Guide::circle([Nm::from_mm(7.0), Nm::from_mm(45.0)], Nm::from_mm(3.0));
        assert_eq!(guide_name(&g), "Circular");
        assert_eq!(shown_axis_mm(origin, &g, "x"), Some(5.0));
        assert_eq!(shown_axis_mm(origin, &g, "y"), Some(5.0));
        assert_eq!(shown_axis_mm(origin, &g, "r"), Some(3.0));
        let mut g = g;
        set_shown_axis_mm(origin, &mut g, "x", 1.0);
        set_shown_axis_mm(origin, &mut g, "r", 4.0);
        assert_eq!(g.circle, Some([Nm::from_mm(3.0), Nm::from_mm(45.0), Nm::from_mm(4.0)]));
        // A line has no radius and shows "-" on its other axis.
        let h = Guide::new(true, Nm::from_mm(45.0));
        assert_eq!(shown_axis_mm(origin, &h, "r"), None);
        assert_eq!(shown_axis_mm(origin, &h, "x"), None);
        assert_eq!(guide_name(&h), "Horizontal");
    }

    #[test]
    fn guide_values_are_relative_to_the_origin_with_y_up() {
        let origin = [Nm::from_mm(2.0), Nm::from_mm(50.0)];
        let h = Guide::new(true, Nm::from_mm(45.0));
        let v = Guide::new(false, Nm::from_mm(7.0));
        assert!((shown_mm(origin, &h) - 5.0).abs() < 1e-4);
        assert!((shown_mm(origin, &v) - 5.0).abs() < 1e-4);
        assert_eq!(at_from_shown(origin, true, 5.0), Nm::from_mm(45.0));
        assert_eq!(at_from_shown(origin, false, 5.0), Nm::from_mm(7.0));
    }
}
