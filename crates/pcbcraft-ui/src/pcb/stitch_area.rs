//! Stitching areas in the board editor (Tools > Via Stitching/Shielding > Add Stitching to Net): an area and the
//! vias it made act as one object, like a group.
//!
//! - A click on one of its vias (or on its outline) selects the area: its outline and all its vias are drawn
//!   highlighted and Properties shows the area's parameters; an edit there makes the vias again (one undo step).
//!   While it is selected its keep-away zones are hatched (`draw_keepaway`).
//! - A click on one of its vias while the area is selected (or Tab) selects that via alone, with its own
//!   Properties; while it is selected a press on it drags it.
//! - A double click on one of its vias opens the Add Stitching dialog on the area (`PcbState::stitch_edit`); OK there
//!   makes the vias again in one undo step.
//! - Dragging moves the area with its vias (a locked area stays); Delete removes the area and its vias.
//! - The outline has a handle on each corner (`poly_edit`); the vias are made again when a drag ends.
//! - Edit Area (the dialog or Properties) draws a new outline: each click adds a corner, a click on the first
//!   corner closes it, a double click, a right click, Enter or Esc ends it (`StitchDraw`).

use eframe::egui::{vec2, Color32, Key, Painter, Pos2, Rect, Response, Shape, Stroke, Ui};

use super::edit::push_undo;
use super::props_track::{len_field, net_combo, net_options};
use super::{PView, PcbSel, PcbState};
use crate::board::stitching;
use crate::model::{Pcb, StitchArea};
use crate::sheet::p2;
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};

/// What an Edit Area drawing is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawTarget {
    /// The Add Stitching to Net dialog: the app reopens it with the outline (`PcbState::stitch_drawn`).
    Dialog,
    /// The stitching area with this id: its outline is replaced and its vias are made again.
    Area(u32),
}

/// An Edit Area drawing in progress: the corners clicked so far (board mm).
#[derive(Clone, Debug, PartialEq)]
pub struct StitchDraw {
    pub target: DrawTarget,
    pub pts: Vec<Pos2>,
}

/// The end of an Edit Area drawing for the dialog: the outline (board nm), None when it was dropped.
pub type Drawn = Option<Vec<Pt>>;

/// Colour of the outline of an unselected stitching area: a muted copper, as the vias it holds.
const OUTLINE: Color32 = Color32::from_rgb(0xb8, 0x8c, 0x3c);

/// Board mm of a board point.
fn mm(p: Pt) -> Pos2 {
    p2(pt_mm(p))
}

/// Starts drawing an outline for `target` (Edit Area); the Select tool stays, the pointer belongs to the drawing.
pub fn begin_draw(st: &mut PcbState, target: DrawTarget) {
    st.set_tool(super::PcbTool::Select);
    st.stitch_draw = Some(StitchDraw { target, pts: vec![] });
}

/// Ends the drawing: three corners or more make the outline, fewer drop it. For an area the outline is set and the
/// vias made again (one undo step); for the dialog the outline (or None) waits in `stitch_drawn` for the app. True
/// when the board changed.
pub fn end_draw(pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let Some(d) = st.stitch_draw.take() else { return false };
    let ring: Vec<Pt> = d.pts.iter().map(|q| pt_from_mm_f32([q.x, q.y])).collect();
    let ring = (ring.len() >= 3).then_some(ring);
    match d.target {
        DrawTarget::Dialog => {
            st.stitch_drawn = Some(ring);
            false
        }
        DrawTarget::Area(id) => {
            let (Some(ring), Some(i)) = (ring, pcb.stitch_area_index(id)) else {
                return false;
            };
            let before = pcb.clone();
            pcb.stitch_areas[i].outline = ring;
            pcb.stitch_areas[i].whole_board = false;
            match stitching::regenerate(pcb, i) {
                Ok(_) => {
                    push_undo(&before, st);
                    st.sel = PcbSel::StitchArea(i);
                    st.multi.clear();
                    true
                }
                Err(e) => {
                    *pcb = before;
                    st.notice = Some(e);
                    false
                }
            }
        }
    }
}

/// The pointer while an outline is drawn: a click adds a corner (snapped), a click on the first corner closes the
/// outline, a double click, a right click or Enter ends it. True when the board changed.
pub fn draw_input(pcb: &mut Pcb, st: &mut PcbState, resp: &Response, ui: &Ui, at: Option<Pos2>) -> bool {
    let enter = !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Enter));
    if resp.secondary_clicked() || enter {
        return end_draw(pcb, st);
    }
    let (Some(p), true) = (at, resp.clicked()) else { return false };
    let close_tol = 6.0 / st.zoom.max(1e-3);
    let Some(d) = st.stitch_draw.as_mut() else { return false };
    if d.pts.len() >= 3 && d.pts[0].distance(p) <= close_tol {
        return end_draw(pcb, st);
    }
    if d.pts.last().is_none_or(|l| l.distance(p) >= 1e-4) {
        d.pts.push(p);
    }
    if resp.double_clicked() {
        return end_draw(pcb, st);
    }
    false
}

/// The outline being drawn, up to the cursor, with its corners.
pub fn draw_preview(p: &Painter, pv: &PView, st: &PcbState, cur: Option<Pos2>) {
    let Some(d) = &st.stitch_draw else { return };
    let mut poly = d.pts.clone();
    if let Some(c) = cur {
        poly.push(c);
    }
    let screen: Vec<Pos2> = poly.iter().map(|q| pv.s(*q)).collect();
    if screen.len() >= 3 {
        p.add(Shape::convex_polygon(screen.clone(), OUTLINE.gamma_multiply(0.12), Stroke::NONE));
    }
    p.add(Shape::line(screen.clone(), Stroke::new(1.5_f32, OUTLINE)));
    if screen.len() >= 3 {
        p.extend(Shape::dashed_line(
            &[*screen.last().unwrap(), screen[0]],
            Stroke::new(1.0_f32, OUTLINE),
            4.0,
            3.0,
        ));
    }
    for q in screen.iter().take(d.pts.len()) {
        p.rect_filled(Rect::from_center_size(*q, vec2(6.0, 6.0)), 0.0, Color32::WHITE);
    }
}

// ---------------------------------------------------------------- the area as an object

/// Moves area `i` by `d` with its vias and grid (no lock check: the caller filters locked objects).
pub fn shift(pcb: &mut Pcb, i: usize, d: Pt) {
    let Some(a) = pcb.stitch_areas.get_mut(i) else { return };
    let was = a.locked;
    a.locked = false;
    stitching::translate_area(pcb, i, d);
    pcb.stitch_areas[i].locked = was;
}

/// Turns or mirrors the outline of area `i` with `f`, then makes its vias again (the lattice stays on the board axes,
/// anchored to the new outline's box).
pub fn reshape(pcb: &mut Pcb, i: usize, f: impl Fn(Pt) -> Pt) {
    let Some(a) = pcb.stitch_areas.get_mut(i) else { return };
    a.outline = a.outline.iter().map(|q| f(*q)).collect();
    a.whole_board = false;
    let _ = stitching::regenerate(pcb, i);
}

/// Bounding box of area `i` in board mm: its outline and its vias.
pub fn bbox(pcb: &Pcb, i: usize) -> Option<Rect> {
    let a = pcb.stitch_areas.get(i)?;
    let mut pts: Vec<Pos2> = a.outline.iter().map(|q| mm(*q)).collect();
    for v in pcb.vias.iter().filter(|v| v.stitch_area == Some(a.id)) {
        let r = v.dia.mm() / 2.0;
        let c = mm(v.pos);
        pts.push(c - vec2(r, r));
        pts.push(c + vec2(r, r));
    }
    (!pts.is_empty()).then(|| Rect::from_points(&pts))
}

/// The point a drag of area `i` follows: its first corner (board mm).
pub fn anchor(pcb: &Pcb, i: usize) -> Option<Pos2> {
    pcb.stitch_areas.get(i)?.outline.first().map(|q| mm(*q))
}

/// Drags the selected area so its first corner lands on `to`, with its vias. False for other objects, a locked
/// area, or when nothing moves.
pub fn drag_to(pcb: &mut Pcb, sel: PcbSel, to: Pt) -> bool {
    let PcbSel::StitchArea(i) = sel else { return false };
    let Some(from) = pcb.stitch_areas.get(i).and_then(|a| a.outline.first().copied()) else {
        return false;
    };
    stitching::translate_area(pcb, i, [to[0] - from[0], to[1] - from[1]])
}

/// The via of area `i` under `w` (board mm), the nearest one within its radius and `tol`.
pub fn member_via_near(pcb: &Pcb, i: usize, w: Pos2, tol: f32) -> Option<usize> {
    let id = pcb.stitch_areas.get(i)?.id;
    pcb.vias
        .iter()
        .enumerate()
        .filter(|(_, v)| v.stitch_area == Some(id))
        .map(|(k, v)| (k, mm(v.pos).distance(w), v.dia.mm() / 2.0))
        .filter(|(_, d, r)| *d <= r + tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _, _)| k)
}

/// The stitching area `s` stands for: the area itself, or the area of a member via.
fn area_of_sel(pcb: &Pcb, s: PcbSel) -> Option<usize> {
    match s {
        PcbSel::StitchArea(i) => Some(i),
        PcbSel::Via(v) => stitching::area_of_via(pcb, v),
        _ => None,
    }
}

/// After a single click: when the selection before it was a stitching area (or one of its vias) and the click is on
/// a via of that area, that via is selected alone and its own Properties show. The first click on an area's via
/// selects the area (`group_hit`); this second one goes down to the via.
pub fn click_member(pcb: &Pcb, st: &mut PcbState, before: PcbSel, w: Pos2, tol: f32) {
    let Some(i) = area_of_sel(pcb, before) else { return };
    if let Some(v) = member_via_near(pcb, i, w, tol) {
        super::selection::click(st, PcbSel::Via(v), false);
    }
}

/// A double click on a via of a stitching area (an area among `cands`, or the area of a via among them): the area is
/// selected and its Add Stitching dialog is asked for (`PcbState::stitch_edit`; OK there makes the vias again).
pub fn double_click(pcb: &Pcb, st: &mut PcbState, cands: &[PcbSel], w: Pos2, tol: f32) {
    let Some(i) = cands
        .iter()
        .find_map(|s| area_of_sel(pcb, *s).filter(|&i| member_via_near(pcb, i, w, tol).is_some()))
    else {
        return;
    };
    super::selection::click(st, PcbSel::StitchArea(i), false);
    st.stitch_edit = pcb.stitch_areas.get(i).map(|a| a.id);
}

/// Tab with a stitching area selected: the via of the area at the last click (or its first via) is selected alone.
/// False when no area is selected.
pub fn tab_to_via(pcb: &Pcb, st: &mut PcbState) -> bool {
    let PcbSel::StitchArea(i) = st.sel else { return false };
    let at = st.pick_cycle.as_ref().map(|c| c.at);
    let near = at.and_then(|w| member_via_near(pcb, i, w, 0.5));
    let Some(id) = pcb.stitch_areas.get(i).map(|a| a.id) else { return false };
    let Some(v) = near.or_else(|| pcb.vias.iter().position(|v| v.stitch_area == Some(id))) else {
        return false;
    };
    super::selection::click(st, PcbSel::Via(v), false);
    true
}

/// After a corner of area `sel` was dragged (or added, or deleted): the area keeps its own outline and its vias are
/// made again. True when it was a stitching area.
pub fn after_outline_edit(pcb: &mut Pcb, st: &mut PcbState, sel: PcbSel) -> bool {
    let PcbSel::StitchArea(i) = sel else { return false };
    let Some(a) = pcb.stitch_areas.get_mut(i) else { return false };
    a.whole_board = false;
    if let Err(e) = stitching::regenerate(pcb, i) {
        st.notice = Some(e);
    }
    true
}

/// The selection a pick gives: a via of a stitching area picks the area, unless that via is selected itself (after a
/// double click or Tab), so a press on it drags the via alone.
pub fn group_hit(pcb: &Pcb, st: &PcbState, h: PcbSel) -> PcbSel {
    match h {
        PcbSel::Via(v) if !super::selection::is_selected(st, h) => stitching::area_of_via(pcb, v).map_or(h, PcbSel::StitchArea),
        _ => h,
    }
}

/// `list` with the vias of the stitching areas in it left out (an area moves, turns, copies and deletes its own vias).
pub fn drop_members(pcb: &Pcb, list: &mut Vec<PcbSel>) {
    let ids: Vec<u32> = list
        .iter()
        .filter_map(|s| {
            if let PcbSel::StitchArea(i) = s {
                pcb.stitch_areas.get(*i).map(|a| a.id)
            } else {
                None
            }
        })
        .collect();
    if ids.is_empty() {
        return;
    }
    list.retain(|s| !matches!(s, PcbSel::Via(v) if pcb.vias.get(*v).and_then(|x| x.stitch_area).is_some_and(|id| ids.contains(&id))));
}

/// Distance (mm) from `w` to the segment a-b.
fn seg_dist(a: Pos2, b: Pos2, w: Pos2) -> f32 {
    let e = b - a;
    let l2 = e.length_sq();
    let t = if l2 > 0.0 { ((w - a).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
    w.distance(a + e * t)
}

/// Areas whose outline passes within `tol` of `w` (an area that is the whole board is picked by its vias only).
pub fn outline_hits(pcb: &Pcb, w: Pos2, tol: f32) -> Vec<PcbSel> {
    pcb.stitch_areas
        .iter()
        .enumerate()
        .filter(|(_, a)| !a.whole_board && a.outline.len() >= 3)
        .filter(|(_, a)| {
            let n = a.outline.len();
            (0..n).any(|k| seg_dist(mm(a.outline[k]), mm(a.outline[(k + 1) % n]), w) <= tol)
        })
        .map(|(i, _)| PcbSel::StitchArea(i))
        .collect()
}

/// The outlines of the stitching areas: a thin dashed line in a muted copper (an area that is the whole board has
/// none: the board edge is its outline).
pub fn draw_outlines(p: &Painter, pv: &PView, pcb: &Pcb) {
    for a in pcb.stitch_areas.iter().filter(|a| !a.whole_board && a.outline.len() >= 3) {
        let mut screen: Vec<Pos2> = a.outline.iter().map(|q| pv.s(mm(*q))).collect();
        screen.push(screen[0]);
        p.extend(Shape::dashed_line(&screen, Stroke::new(1.0_f32, OUTLINE.gamma_multiply(0.8)), 6.0, 4.0));
    }
}

/// A selected area: its outline in the highlight colour and a ring round each of its vias.
pub fn draw_selection(p: &Painter, pv: &PView, pcb: &Pcb, i: usize, hl: Color32) {
    let Some(a) = pcb.stitch_areas.get(i) else { return };
    if a.outline.len() >= 3 {
        let screen: Vec<Pos2> = a.outline.iter().map(|q| pv.s(mm(*q))).collect();
        p.add(Shape::closed_line(screen, Stroke::new(1.5_f32, hl)));
    }
    for v in pcb.vias.iter().filter(|v| v.stitch_area == Some(a.id)) {
        p.circle_stroke(pv.s(mm(v.pos)), (v.dia.mm() * 0.5 * pv.z()).max(2.0) + 1.5, Stroke::new(1.5_f32, hl));
    }
}

// ---------------------------------------------------------------- keep-away zones

/// The keep-away zones of a selected area, kept while the board does not change: (edit generation, the area as it
/// was, the band along its outline, the zones round objects).
pub type HatchCache = Option<(u64, StitchArea, Polys, Polys)>;
type Polys = crate::board::geom2d::Shape;

/// Grey of the hatching of the keep-away zones.
const HATCH: Color32 = Color32::from_rgb(0xa8, 0xa8, 0xa8);

/// 45° hatch lines over `shape` (board nm, polygons with holes), `spacing` nm apart along x: the lines x + y = k *
/// spacing (they rise to the right on screen, the board's y pointing down), each clipped to the inside of the shape.
/// Pure: the pieces as (start, end) pairs.
pub fn hatch_lines(shape: &Polys, spacing: f64) -> Vec<([f64; 2], [f64; 2])> {
    let mut out = Vec::new();
    if spacing <= 0.0 {
        return out;
    }
    let mut edges: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for p in shape {
        for ring in std::iter::once(&p.outer).chain(p.holes.iter()) {
            let n = ring.len();
            for k in 0..n {
                let (a, b) = (ring[k], ring[(k + 1) % n]);
                let (a, b) = ([a[0].0 as f64, a[1].0 as f64], [b[0].0 as f64, b[1].0 as f64]);
                lo = lo.min(a[0] + a[1]);
                hi = hi.max(a[0] + a[1]);
                edges.push((a, b));
            }
        }
    }
    if edges.is_empty() || (hi - lo) / spacing > 20_000.0 {
        return out;
    }
    let mut k = (lo / spacing).ceil();
    let mut xs: Vec<f64> = Vec::new();
    while k * spacing <= hi {
        let c = k * spacing;
        xs.clear();
        for (a, b) in &edges {
            let (sa, sb) = (a[0] + a[1] - c, b[0] + b[1] - c);
            // Half-open crossing test, so a corner on the line counts once.
            if (sa > 0.0) != (sb > 0.0) {
                let t = sa / (sa - sb);
                xs.push(a[0] + (b[0] - a[0]) * t);
            }
        }
        xs.sort_by(f64::total_cmp);
        for &[x0, x1] in xs.as_chunks::<2>().0 {
            if x1 - x0 > 1.0 {
                out.push(([x0, c - x0], [x1, c - x1]));
            }
        }
        k += 1.0;
    }
    out
}

/// A selected area's keep-away zones (`stitching::keepaway_of`), worked out again when the board or the area changed.
fn keepaway<'a>(pcb: &Pcb, cache: &'a mut HatchCache, gen: u64, i: usize) -> Option<&'a (u64, StitchArea, Polys, Polys)> {
    let a = pcb.stitch_areas.get(i)?;
    let fresh = cache.as_ref().is_some_and(|(g, b, _, _)| *g == gen && b == a);
    if !fresh {
        let (band, zones) = stitching::keepaway_of(pcb, i).unwrap_or_default();
        *cache = Some((gen, a.clone(), band, zones));
    }
    cache.as_ref()
}

/// The keep-away zones of selected area `i`, hatched grey at 45°: the band along its outline (Min Boundary Clearance)
/// and the clearance round every object inside it, where no via of the area may go. Lines about 4 px apart.
pub fn draw_keepaway(p: &Painter, pv: &PView, pcb: &Pcb, cache: &mut HatchCache, gen: u64, i: usize) {
    let Some((_, _, band, zones)) = keepaway(pcb, cache, gen, i) else { return };
    let spacing = 4.0 / pv.z().max(1e-3) as f64 * 1e6;
    let stroke = Stroke::new(1.0_f32, HATCH);
    let to_s = |q: [f64; 2]| pv.s(Pos2::new((q[0] / 1e6) as f32, (q[1] / 1e6) as f32));
    for shape in [band, zones] {
        for (a, b) in hatch_lines(shape, spacing) {
            p.line_segment([to_s(a), to_s(b)], stroke);
        }
        for poly in shape {
            for ring in std::iter::once(&poly.outer).chain(poly.holes.iter()) {
                let pts: Vec<Pos2> = ring.iter().map(|q| to_s([q[0].0 as f64, q[1].0 as f64])).collect();
                if pts.len() >= 3 {
                    p.add(Shape::closed_line(pts, Stroke::new(1.0_f32, HATCH.gamma_multiply(0.7))));
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Properties

/// Labels of the area's Properties rows, in order (the rows `properties_ui` draws).
#[cfg(test)]
pub const PROP_ROWS: [&str; 16] = [
    "Net",
    "Vias",
    "Area",
    "Grid",
    "Offset X",
    "Offset Y",
    "Stagger",
    "Anchor",
    "Default Via/Pad Clearance",
    "Min Boundary Clearance",
    "Via Style",
    "Diameter",
    "Hole Size",
    "Drill Pair",
    "Tenting",
    "Lock",
];

/// Applies `edit` to area `i` and makes its vias again; a refused value puts the area back and says why. True when
/// the board changed (the Properties panel records the undo step: the edit and the new vias are one step).
pub fn apply(pcb: &mut Pcb, st: &mut PcbState, i: usize, edit: impl FnOnce(&mut StitchArea)) -> bool {
    let Some(a) = pcb.stitch_areas.get(i) else { return false };
    let mut b = a.clone();
    edit(&mut b);
    if &b == a {
        return false;
    }
    let before_area = a.clone();
    let before_vias = pcb.vias.clone();
    pcb.stitch_areas[i] = b;
    match stitching::regenerate(pcb, i) {
        Ok(rep) => {
            st.notice = Some(format!("{} stitching via(s), {} position(s) refused", rep.placed, rep.rejected));
            true
        }
        Err(e) => {
            pcb.stitch_areas[i] = before_area;
            pcb.vias = before_vias;
            st.notice = Some(e);
            false
        }
    }
}

/// One edit of the area's Properties, applied after the form is drawn.
type Edit = Box<dyn FnOnce(&mut StitchArea)>;

/// Properties of a stitching area: its parameters; each edit makes the vias again.
pub fn properties_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, i: usize, mm_units: bool) -> bool {
    let Some(a) = pcb.stitch_areas.get(i).cloned() else { return false };
    let count = pcb.stitch_vias(a.id).len();
    let nets = net_options(pcb);
    let locked = a.locked;
    let w = 160.0;
    let mut edit: Option<Edit> = None;
    let mut redraw = false;
    ui.label(ui_kit::bold_text("Stitching Area"));
    ui.separator();
    if ui_kit::section_mem(ui, "stitch_area_props", "Properties") {
        ui.add_enabled_ui(!locked, |ui| {
            ui_kit::prop_row(ui, "Net", |ui| {
                if let Some(n) = net_combo(ui, "stitch_area_net", Some(a.net), &nets) {
                    edit = Some(Box::new(move |x| x.net = n));
                }
            });
        });
        ui_kit::prop_row(ui, "Vias", |ui| ui.label(count.to_string()));
        ui_kit::prop_row(ui, "Area", |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(if a.whole_board {
                "Whole board".to_string()
            } else {
                format!("{} corners", a.outline.len())
            });
            redraw = ui_kit::small_bordered_button_enabled(ui, !locked, "Edit Area...").clicked();
        });
    }
    if ui_kit::section_mem(ui, "stitch_area_grid", "Stitching Parameters") {
        ui.add_enabled_ui(!locked, |ui| {
            let len_row = |ui: &mut Ui, label: &str, id: &str, v: Nm, edit: &mut Option<Edit>, set: fn(&mut StitchArea, Nm)| {
                ui_kit::prop_row(ui, label, |ui| {
                    if let Some(n) = len_field(ui, id, Some(v), mm_units, true, w) {
                        *edit = Some(Box::new(move |x| set(x, n)));
                    }
                });
            };
            len_row(ui, "Grid", "stitch_area_grid", a.grid, &mut edit, |x, n| x.grid = n);
            len_row(ui, "Offset X", "stitch_area_ox", a.offset[0], &mut edit, |x, n| x.offset[0] = n);
            len_row(ui, "Offset Y", "stitch_area_oy", a.offset[1], &mut edit, |x, n| x.offset[1] = n);
            ui_kit::prop_row(ui, "Stagger", |ui| {
                let mut on = a.stagger;
                if ui.checkbox(&mut on, "Alternate rows").changed() {
                    edit = Some(Box::new(move |x| x.stagger = on));
                }
            });
            ui_kit::prop_row(ui, "Anchor", |ui| {
                // Off = the top-left corner of the area's box; on = the chosen point of the box.
                let mut on = a.anchor.is_some();
                let mut at = a.anchor.unwrap_or(crate::model::Anchor::TopLeft);
                ui.horizontal_top(|ui| {
                    let r = ui.checkbox(&mut on, "");
                    let r = r.on_hover_text("Anchor pattern to a point of the area's bounding box (off: top left)");
                    let moved = ui_kit::anchor9_grid(ui, on, &mut at);
                    if r.changed() || moved {
                        edit = Some(Box::new(move |x| x.anchor = on.then_some(at)));
                    }
                });
            });
            len_row(ui, "Default Via/Pad Clearance", "stitch_area_clear", a.clearance, &mut edit, |x, n| {
                x.clearance = n
            });
            len_row(ui, "Min Boundary Clearance", "stitch_area_edge", a.boundary_clearance, &mut edit, |x, n| {
                x.boundary_clearance = n
            });
        });
    }
    if ui_kit::section_mem(ui, "stitch_area_via", "Via Style") {
        ui.add_enabled_ui(!locked, |ui| {
            ui_kit::prop_row(ui, "Via Style", |ui| {
                ui.label(match &a.stack {
                    crate::model::ViaStack::Simple => "Simple",
                    crate::model::ViaStack::TopMidBottom { .. } => "Top-Middle-Bottom",
                    crate::model::ViaStack::Full(_) => "Full Stack",
                })
            });
            ui_kit::prop_row(ui, "Diameter", |ui| {
                if let Some(n) = len_field(ui, "stitch_area_dia", Some(a.dia), mm_units, true, w) {
                    edit = Some(Box::new(move |x| x.dia = n));
                }
            });
            ui_kit::prop_row(ui, "Hole Size", |ui| {
                if let Some(n) = len_field(ui, "stitch_area_hole", Some(a.hole), mm_units, true, w) {
                    edit = Some(Box::new(move |x| x.hole = n));
                }
            });
            ui_kit::prop_row(ui, "Drill Pair", |ui| ui.label(super::props_via::span_text(a.from, a.to, false)));
            ui_kit::prop_row(ui, "Tenting", |ui| {
                let (mut t, mut b) = (a.tented[0], a.tented[1]);
                let r1 = ui.checkbox(&mut t, "Top");
                let r2 = ui.checkbox(&mut b, "Bottom");
                if r1.changed() || r2.changed() {
                    edit = Some(Box::new(move |x| x.tented = [t, b]));
                }
            });
        });
    }
    let mut lk = locked;
    if ui_kit::lock_row(ui, &mut lk) {
        edit = Some(Box::new(move |x| x.locked = lk));
    }
    if redraw {
        begin_draw(st, DrawTarget::Area(a.id));
    }
    edit.is_some_and(|e| apply(pcb, st, i, e))
}
