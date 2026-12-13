//! Central view of the drawing document: the sheet on a paper-coloured canvas with pan and
//! zoom. Views and annotations are selected by clicking and moved by dragging (1 mm grid snap can be
//! switched off); the ends of a section line are dragged on its source view. A side box edits the
//! selected view or annotation. Menus add sheets, views, annotations and apply templates; Del or the
//! Delete button removes the selection. Every gesture (a drag, a typed value) is one undo step; the
//! history lives in `DocState::drawing`. The page is drawn from the same primitives as the PDF
//! (`output::drawing`); its layout is kept until the sheet or a document it reads changes.
#![allow(unused_variables, clippy::ptr_arg)]

use super::*;
use crate::model::{DrawAnnotation, DrawView, DrawViewKind, Drawing, DrawingSheet, Pcb, Project, Workspace};
use crate::output::drawing as dr;
use crate::output::plot::{Prim, Rgb};
use crate::project::library_store::{self as store, StoreKind};
use crate::units::{Nm, Pt};
use eframe::egui::epaint::TextShape;
use eframe::egui::{DragValue, FontId, Pos2, Shape, Vec2};
use std::collections::HashMap;

const PAPER: Color32 = Color32::from_rgb(0xfd, 0xfb, 0xf4);
const DESK: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
/// Undo steps kept per drawing.
const HISTORY_MAX: usize = 200;
/// Grid of the sheet when snapping (mm).
const SNAP_MM: f64 = 1.0;
/// Distance within which a pointer picks a handle or an annotation (screen px).
const PICK_PX: f32 = 6.0;

/// Undo and redo snapshots of a drawing document.
#[derive(Clone, Default)]
pub(super) struct DrawingHistory {
    pub undo: Vec<Drawing>,
    pub redo: Vec<Drawing>,
}

/// Per-document view state kept in the egui memory of the context (not saved).
#[derive(Clone, Default)]
struct ViewState {
    sheet: usize,
    /// Selected view of the sheet, and selected annotation.
    sel: Option<usize>,
    sel_ann: Option<usize>,
    /// View, annotation, or section end (0 = start, 1 = end) under a drag.
    moving: Option<usize>,
    moving_ann: Option<usize>,
    handle: Option<usize>,
    /// The drawing before the gesture began: the base of the drag and its undo step.
    origin: Option<Drawing>,
    /// Grid snapping off (the default is on).
    no_snap: bool,
    zoom: f32,
    pan: Vec2,
    status: String,
}

impl ViewState {
    fn zoom(&self) -> f32 {
        if self.zoom <= 0.0 {
            1.0
        } else {
            self.zoom
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum AnnKind {
    Text,
    Line,
    Dimension,
    Callout,
}

/// The kinds offered by "Add view", with their menu labels. Balloons and details get their source
/// view when they are added.
fn view_menu() -> Vec<(&'static str, DrawViewKind)> {
    vec![
        ("Assembly - Top", DrawViewKind::Assembly { bottom: false }),
        ("Assembly - Bottom", DrawViewKind::Assembly { bottom: true }),
        ("Fabrication", DrawViewKind::Fabrication),
        ("Drill Table", DrawViewKind::DrillTable),
        ("Layer Stack", DrawViewKind::LayerStack),
        ("Bill of Materials", DrawViewKind::BomTable { variant: String::new() }),
        (
            "BOM Balloons (selected board view)",
            DrawViewKind::BomBalloons {
                view: 0,
                variant: String::new(),
            },
        ),
        (
            "Detail (selected board view)",
            DrawViewKind::Detail {
                view: 0,
                center: [Nm::ZERO; 2],
                radius: Nm::from_mm(20.0),
                scale: 3.0,
            },
        ),
        ("Isometric", DrawViewKind::Isometric),
        (
            "Section",
            DrawViewKind::Section {
                a: [Nm::ZERO; 2],
                b: [Nm::from_mm(10.0), Nm::ZERO],
            },
        ),
        ("Notes", DrawViewKind::Notes { text: String::new() }),
    ]
}

fn is_board_view(k: &DrawViewKind) -> bool {
    matches!(
        k,
        DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication | DrawViewKind::Isometric | DrawViewKind::Section { .. }
    )
}

fn is_assembly_like(k: &DrawViewKind) -> bool {
    matches!(k, DrawViewKind::Assembly { .. } | DrawViewKind::Fabrication)
}

/// Board outline bounds in millimetres.
fn board_bounds(pcb: &Pcb) -> ([f64; 2], [f64; 2]) {
    let pts: Vec<[f64; 2]> = pcb.board_polygon().iter().map(|p| [p[0].mm64(), p[1].mm64()]).collect();
    let mut lo = [f64::MAX; 2];
    let mut hi = [f64::MIN; 2];
    for p in &pts {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    if pts.is_empty() {
        return ([0.0; 2], [0.0; 2]);
    }
    (lo, hi)
}

/// Triangles (points, not indices) that cover an area with holes: ear clipping, for the preview of
/// concave outlines (`mesh3d::build::triangulate_with_holes`).
fn area_triangles(outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>]) -> Vec<[[f64; 2]; 3]> {
    crate::mesh3d::build::triangulate_with_holes(outer, holes)
}

/// Fills an area (outer ring and holes, sheet mm) on the screen by its triangles.
fn fill_area(p: &egui::Painter, outer: &[[f64; 2]], holes: &[Vec<[f64; 2]>], color: Color32, to: &dyn Fn([f64; 2]) -> Pos2) {
    if outer.len() < 3 {
        return;
    }
    let mut mesh = egui::Mesh::default();
    for t in area_triangles(outer, holes) {
        let base = mesh.vertices.len() as u32;
        for q in t {
            mesh.colored_vertex(to(q), color);
        }
        mesh.add_triangle(base, base + 1, base + 2);
    }
    if !mesh.indices.is_empty() {
        p.add(Shape::mesh(mesh));
    }
}

/// Draws the primitives of a page through `to` (sheet mm → screen), `k` screen px per mm.
fn paint_prims(p: &egui::Painter, prims: &[Prim], to: &dyn Fn([f64; 2]) -> Pos2, k: f32) {
    let c32 = |c: Rgb| Color32::from_rgb(c[0], c[1], c[2]);
    let px = |w: f64| ((w as f32) * k).max(0.8);
    let poly = |pts: &[[f64; 2]]| -> Vec<Pos2> { pts.iter().map(|q| to(*q)).collect() };
    for pr in prims {
        match pr {
            // A picture shows as its box in this preview.
            Prim::Image { at, size, .. } => {
                let r = eframe::egui::Rect::from_two_pos(to(*at), to([at[0] + size[0], at[1] + size[1]]));
                p.rect_stroke(r, 0.0, Stroke::new(px(0.1), Color32::GRAY), eframe::egui::StrokeKind::Inside);
            }
            Prim::Line { a, b, width, color } => {
                p.line_segment([to(*a), to(*b)], Stroke::new(px(*width), c32(*color)));
            }
            Prim::Polyline { pts, width, color, closed } => {
                let mut v = poly(pts);
                if *closed && v.len() > 2 {
                    v.push(v[0]);
                }
                if v.len() >= 2 {
                    p.add(Shape::line(v, Stroke::new(px(*width), c32(*color))));
                }
            }
            Prim::Polygon { pts, color } => fill_area(p, pts, &[], c32(*color), to),
            Prim::Compound { rings, color } => {
                if let Some((outer, holes)) = rings.split_first() {
                    fill_area(p, outer, holes, c32(*color), to);
                }
            }
            Prim::Circle { c, r, width, color, filled } => {
                let (cc, rr) = (to(*c), (*r as f32) * k);
                if *filled {
                    p.circle_filled(cc, rr.max(0.5), c32(*color));
                } else {
                    p.circle_stroke(cc, rr, Stroke::new(px(*width), c32(*color)));
                }
            }
            Prim::Text {
                pos,
                text,
                size,
                color,
                anchor,
                rot,
            } => {
                let fpx = ((*size as f32) * k).max(3.0);
                let galley = p.layout_no_wrap(text.clone(), FontId::proportional(fpx), c32(*color));
                let w = galley.size().x;
                let dx = match *anchor {
                    1 => -w / 2.0,
                    2 => -w,
                    _ => 0.0,
                };
                // Baseline point to the top-left corner of the text, turned with the text.
                let up = -0.8 * fpx;
                let a = (*rot as f32).to_radians();
                let (s, c) = (a.sin(), a.cos());
                let off = Vec2::new(dx * c - up * s, dx * s + up * c);
                let mut shape = TextShape::new(to(*pos) + off, galley, c32(*color));
                shape.angle = a;
                p.add(shape);
            }
        }
    }
}

fn sheet_index_ok(cur: &Drawing, sheet: usize) -> bool {
    sheet < cur.sheets.len()
}

/// Index of the topmost annotation of a sheet within `tol` mm of sheet point `q`.
fn ann_at(ws: &Workspace, project: &Project, views: &[DrawView], anns: &[DrawAnnotation], q: [f64; 2], tol: f64) -> Option<usize> {
    anns.iter()
        .enumerate()
        .rev()
        .find(|(_, a)| dr::annotation_hit(ws, project, views, a, q, tol))
        .map(|(i, _)| i)
}

/// Index of the section view whose line is within `tol` mm of `q`.
fn section_at(ws: &Workspace, project: &Project, views: &[DrawView], q: [f64; 2], tol: f64) -> Option<usize> {
    (0..views.len()).rev().find(|&i| {
        matches!(views[i].kind, DrawViewKind::Section { .. }) && dr::section_line(ws, project, views, i).is_some_and(|(a, b)| seg_near(q, a, b) <= tol)
    })
}

/// Distance from `q` to the segment a-b (sheet mm).
fn seg_near(q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    let t = if l2 < 1e-18 {
        0.0
    } else {
        (((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / l2).clamp(0.0, 1.0)
    };
    ((q[0] - a[0] - d[0] * t).powi(2) + (q[1] - a[1] - d[1] * t).powi(2)).sqrt()
}

/// The end (0 or 1) of the selected section line that `q` is on, within `tol` mm.
fn handle_at(ws: &Workspace, project: &Project, views: &[DrawView], sel: Option<usize>, q: [f64; 2], tol: f64) -> Option<usize> {
    let i = sel.filter(|i| matches!(views.get(*i).map(|v| &v.kind), Some(DrawViewKind::Section { .. })))?;
    let (a, b) = dr::section_line(ws, project, views, i)?;
    if dist2(q, a) <= tol {
        Some(0)
    } else if dist2(q, b) <= tol {
        Some(1)
    } else {
        None
    }
}

fn dist2(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Whether a press-and-release is a drag of an edit control (keeps the gesture as one undo step).
fn editing(r: &egui::Response) -> bool {
    r.dragged() || r.has_focus() || r.is_pointer_button_down_on()
}

/// Two DragValues for a point in millimetres. Returns true while one of them is being edited.
fn point_edit(ui: &mut egui::Ui, p: &mut Pt) -> bool {
    let mut live = false;
    ui.horizontal(|ui| {
        let mut x = p[0].mm64();
        let mut y = p[1].mm64();
        let rx = ui.add(DragValue::new(&mut x).speed(0.5).prefix("x "));
        let ry = ui.add(DragValue::new(&mut y).speed(0.5).prefix("y "));
        if rx.changed() {
            p[0] = Nm::from_mm(x);
        }
        if ry.changed() {
            p[1] = Nm::from_mm(y);
        }
        live = editing(&rx) || editing(&ry);
    });
    live
}

/// The side box: the selected annotation, else the selected view. Returns (edit in progress, delete
/// requested).
fn side_box(ui: &mut egui::Ui, cur: &mut Drawing, sh: usize, sel: Option<usize>, sel_ann: Option<usize>, status: &str) -> (bool, bool) {
    let side_w = 260.0;
    let mut live = false;
    let mut delete = false;
    let ann_ok = sel_ann.filter(|i| cur.sheets.get(sh).is_some_and(|s| *i < s.2.len()));
    let view_ok = sel.filter(|i| cur.sheets.get(sh).is_some_and(|s| *i < s.1.len()));
    if let Some(ai) = ann_ok {
        ui.label(crate::ui_kit::bold_text("Annotation"));
        let ann = &mut cur.sheets[sh].2[ai];
        match ann {
            DrawAnnotation::Text { at, text, height } => {
                let r = ui.add(egui::TextEdit::multiline(text).desired_width(side_w).desired_rows(3));
                live |= r.has_focus();
                ui.label("Height (mm)");
                let mut hv = height.mm64();
                let r = ui.add(DragValue::new(&mut hv).speed(0.1).range(0.5..=50.0));
                if r.changed() {
                    *height = Nm::from_mm(hv);
                }
                live |= editing(&r);
                ui.label("Position (mm)");
                live |= point_edit(ui, at);
            }
            DrawAnnotation::Line { a, b, width } => {
                ui.label("Start (mm)");
                live |= point_edit(ui, a);
                ui.label("End (mm)");
                live |= point_edit(ui, b);
                ui.label("Width (mm)");
                let mut wv = width.mm64();
                let r = ui.add(DragValue::new(&mut wv).speed(0.05).range(0.05..=10.0));
                if r.changed() {
                    *width = Nm::from_mm(wv);
                }
                live |= editing(&r);
            }
            DrawAnnotation::Dimension { offset, .. } => {
                ui.label(RichText::new("Measured on the board: the length is not edited here.").weak());
                ui.label("Offset from the measured line (mm)");
                let mut ov = offset.mm64();
                let r = ui.add(DragValue::new(&mut ov).speed(0.5));
                if r.changed() {
                    *offset = Nm::from_mm(ov);
                }
                live |= editing(&r);
            }
            DrawAnnotation::Callout { text, at, .. } => {
                ui.label("Note");
                let r = ui.add(egui::TextEdit::singleline(text).desired_width(side_w));
                live |= r.has_focus();
                ui.label("Board point (mm)");
                live |= point_edit(ui, at);
            }
        }
        if crate::ui_kit::fit_button(ui, "Delete annotation", &["Delete annotation"]).clicked() {
            delete = true;
        }
    } else if let Some(i) = view_ok {
        let v = &mut cur.sheets[sh].1[i];
        ui.label(crate::ui_kit::bold_text("View"));
        ui.label(RichText::new(dr::view_title(v)).weak());
        ui.label("Title");
        let r = ui.add(egui::TextEdit::singleline(&mut v.title).desired_width(side_w).hint_text("default"));
        live |= r.has_focus();
        match &mut v.kind {
            DrawViewKind::Detail { center, radius, scale, .. } => {
                ui.label("Centre on the board (mm)");
                live |= point_edit(ui, center);
                ui.label("Radius on the sheet (mm)");
                let mut rv = radius.mm64();
                let r = ui.add(DragValue::new(&mut rv).speed(0.5).range(1.0..=200.0));
                if r.changed() {
                    *radius = Nm::from_mm(rv);
                }
                live |= editing(&r);
                ui.label("Scale (sheet mm per board mm)");
                let r = ui.add(DragValue::new(scale).speed(0.01).range(0.05..=20.0));
                live |= editing(&r);
            }
            DrawViewKind::Section { .. } => {
                ui.label(RichText::new("Drag the two ends of the section line on its source view.").weak());
                if is_board_view(&v.kind) {
                    ui.label("Scale");
                    let r = ui.add(DragValue::new(&mut v.scale).speed(0.01).range(0.05..=20.0));
                    live |= editing(&r);
                }
            }
            _ => {
                if is_board_view(&v.kind) {
                    ui.label("Scale");
                    let r = ui.add(DragValue::new(&mut v.scale).speed(0.01).range(0.05..=20.0));
                    live |= editing(&r);
                }
            }
        }
        ui.label("Position (mm)");
        live |= point_edit(ui, &mut v.at);
        match &mut v.kind {
            DrawViewKind::Notes { text } => {
                ui.label("Notes");
                let r = ui.add(egui::TextEdit::multiline(text).desired_width(side_w).desired_rows(6));
                live |= r.has_focus();
            }
            DrawViewKind::BomTable { variant } => {
                ui.label("Variant (empty = none)");
                let r = ui.add(egui::TextEdit::singleline(variant).desired_width(side_w));
                live |= r.has_focus();
            }
            DrawViewKind::BomBalloons { view, variant } => {
                ui.label(RichText::new(format!("Balloons of view {}; numbers are the BOM rows.", *view + 1)).weak());
                ui.label("Variant (empty = none)");
                let r = ui.add(egui::TextEdit::singleline(variant).desired_width(side_w));
                live |= r.has_focus();
            }
            _ => {}
        }
        if crate::ui_kit::fit_button(ui, "Delete view", &["Delete view"]).clicked() {
            delete = true;
        }
    } else {
        ui.label(
            RichText::new("Click a view or an annotation to select it. Drag it to move it; drag the empty sheet to pan. Del deletes the selection.").weak(),
        );
    }
    if !status.is_empty() {
        ui.separator();
        ui.label(RichText::new(status).weak());
    }
    (live, delete)
}

impl WorkbenchApp {
    /// Index of the project that holds document `id`.
    fn drawing_project_index(&self, id: u64) -> Option<usize> {
        self.ws.projects.iter().position(|p| p.docs.iter().any(|d| d.id == id))
    }

    /// Records `before` as one undo step of drawing `id` (clears the redo steps).
    pub(super) fn drawing_record(&mut self, id: u64, before: Drawing) {
        let h = &mut self.state(id).drawing;
        h.undo.push(before);
        if h.undo.len() > HISTORY_MAX {
            h.undo.remove(0);
        }
        h.redo.clear();
    }

    /// Draws drawing document `id` in the central area; returns true when the document changed.
    pub(super) fn view_drawing(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let Some(pi) = self.drawing_project_index(id) else {
            ui.label("The drawing is not in the workspace");
            return false;
        };
        let stored: Drawing = match find_doc(&self.ws, id).map(|d| &d.kind) {
            Some(DocKind::Drawing(d)) => (**d).clone(),
            _ => return false,
        };
        let ctx = ui.ctx().clone();
        let key = egui::Id::new(("drawing_view", id));
        let cache_key = egui::Id::new(("drawing_layout", id));
        let mut st: ViewState = ctx.data(|d| d.get_temp::<ViewState>(key)).unwrap_or_default();
        let mut lc: dr::LayoutCache = ctx.data(|d| d.get_temp::<dr::LayoutCache>(cache_key)).unwrap_or_default();
        let mut hist = std::mem::take(&mut self.state(id).drawing);
        let mut cur = stored.clone();
        // The baseline of undo steps: the drawing before the current change.
        let original = stored.clone();
        if !cur.sheets.is_empty() {
            st.sheet = st.sheet.min(cur.sheets.len() - 1);
        }

        let delete_key = !ctx.wants_keyboard_input() && ctx.input(crate::keys::delete_pressed);
        let mut export = false;
        let mut add_sheet = false;
        let mut add_view: Option<DrawViewKind> = None;
        let mut add_ann: Option<AnnKind> = None;
        let mut delete_sel = delete_key;
        let mut side_live = false;
        let mut apply: Option<Drawing> = None;

        // Toolbar.
        let sheet_count = cur.sheets.len();
        let (can_undo, can_redo) = (!hist.undo.is_empty(), !hist.redo.is_empty());
        let mut sheet_pick = st.sheet;
        let mut snap_on = !st.no_snap;
        ui.horizontal_wrapped(|ui| {
            if ui.add_enabled(can_undo, egui::Button::new("Undo")).clicked() {
                acts.push(Action::Undo);
            }
            if ui.add_enabled(can_redo, egui::Button::new("Redo")).clicked() {
                acts.push(Action::Redo);
            }
            ui.separator();
            ui.label("Sheet");
            if sheet_count > 0 {
                crate::ui_kit::combo(ui, ("drawing_sheet", id), format!("{}", sheet_pick + 1), crate::ui_kit::ComboW::Small, |ui| {
                    for i in 0..sheet_count {
                        ui.selectable_value(&mut sheet_pick, i, format!("{}", i + 1));
                    }
                });
            }
            if crate::ui_kit::fit_button(ui, "Add sheet", &["Add sheet", "Delete", "Fit", "Export PDF"]).clicked() {
                add_sheet = true;
            }
            ui.separator();
            ui.menu_button("Add view", |ui| {
                for (label, kind) in view_menu() {
                    if ui.button(label).clicked() {
                        add_view = Some(kind);
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button("Add annotation", |ui| {
                for (label, k) in [
                    ("Text", AnnKind::Text),
                    ("Line", AnnKind::Line),
                    ("Dimension (selected board view)", AnnKind::Dimension),
                    ("Callout (selected board view)", AnnKind::Callout),
                ] {
                    if ui.button(label).clicked() {
                        add_ann = Some(k);
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button("Apply template", |ui| {
                for item in store::items(&self.lib.dir, StoreKind::Drawings) {
                    if ui.button(&item.name).on_hover_text(&item.description).clicked() {
                        apply = serde_json::from_value::<Drawing>(item.data.clone()).ok();
                        ui.close_menu();
                    }
                }
            });
            if crate::ui_kit::fit_button_enabled(
                ui,
                st.sel.is_some() || st.sel_ann.is_some(),
                "Delete",
                &["Add sheet", "Delete", "Fit", "Export PDF"],
            )
            .clicked()
            {
                delete_sel = true;
            }
            ui.separator();
            ui.checkbox(&mut snap_on, "Snap 1 mm");
            if crate::ui_kit::fit_button(ui, "Fit", &["Add sheet", "Delete", "Fit", "Export PDF"]).clicked() {
                st.zoom = 1.0;
                st.pan = Vec2::ZERO;
            }
            if crate::ui_kit::fit_button(ui, "Export PDF", &["Add sheet", "Delete", "Fit", "Export PDF"]).clicked() {
                export = true;
            }
        });
        st.sheet = sheet_pick;
        st.no_snap = !snap_on;
        if cur.sheets.is_empty() {
            ui.label("This drawing has no sheets: use Add sheet.");
        }

        // The sheet as laid out (cached while nothing it reads has changed).
        let gens: HashMap<u64, u64> = self.states.iter().map(|(k, v)| (*k, v.pcb.edit_gen)).collect();
        let layout: Option<&dr::Layout> = if sheet_index_ok(&cur, st.sheet) {
            let project = &self.ws.projects[pi];
            let dkey = dr::sheet_key(&self.ws, project, &cur, st.sheet, &|b| gens.get(&b).copied().unwrap_or(0));
            lc.get(st.sheet, dkey, || dr::sheet_layout(&self.ws, project, &cur, st.sheet))
        } else {
            None
        };

        let side_w = 260.0;
        let avail = ui.available_size();
        let sh = st.sheet;
        ui.horizontal(|ui| {
            let (canvas, resp) = ui.allocate_exact_size(vec2((avail.x - side_w - 8.0).max(120.0), avail.y.max(160.0)), Sense::click_and_drag());
            let painter = ui.painter_at(canvas);
            painter.rect_filled(canvas, 0.0, DESK);
            let project = &self.ws.projects[pi];
            if let Some(layout) = layout {
                let (w, h) = (layout.page.size[0] as f32, layout.page.size[1] as f32);
                let k = ((canvas.width() - 20.0) / w).min((canvas.height() - 20.0) / h) * st.zoom();
                let centre = canvas.center() + st.pan;
                let (cx, cy) = ((w / 2.0) as f64, (h / 2.0) as f64);
                let to = move |p: [f64; 2]| Pos2::new(centre.x + (p[0] - cx) as f32 * k, centre.y + (p[1] - cy) as f32 * k);
                let from = move |s: Pos2| -> [f64; 2] { [((s.x - centre.x) / k) as f64 + cx, ((s.y - centre.y) / k) as f64 + cy] };
                painter.rect_filled(egui::Rect::from_min_max(to([0.0, 0.0]), to([w as f64, h as f64])), 0.0, PAPER);
                paint_prims(&painter, &layout.page.prims, &to, k);
                let tol = (PICK_PX / k) as f64;
                let views: &[DrawView] = cur.sheets.get(sh).map(|s| s.1.as_slice()).unwrap_or(&[]);
                let anns: &[DrawAnnotation] = cur.sheets.get(sh).map(|s| s.2.as_slice()).unwrap_or(&[]);
                if let Some(b) = st.sel.and_then(|i| layout.bounds.get(i)) {
                    let r = egui::Rect::from_min_max(to(b[0]), to(b[1]));
                    painter.rect_stroke(r, 0.0, Stroke::new(1.5_f32, pal::ACCENT), StrokeKind::Outside);
                }
                if let Some(ann) = st.sel_ann.and_then(|i| anns.get(i)) {
                    if let Some(b) = dr::annotation_box(&self.ws, project, views, ann) {
                        let r = egui::Rect::from_min_max(to(b[0]), to(b[1]));
                        painter.rect_stroke(r, 0.0, Stroke::new(1.5_f32, pal::ACCENT), StrokeKind::Outside);
                    }
                }
                if let Some(i) = st.sel.filter(|i| matches!(views.get(*i).map(|v| &v.kind), Some(DrawViewKind::Section { .. }))) {
                    if let Some((a, b)) = dr::section_line(&self.ws, project, views, i) {
                        for p in [a, b] {
                            painter.circle_filled(to(p), 4.0, pal::ACCENT);
                        }
                    }
                }
                // Hit-testing: the topmost view under the pointer.
                let hit_view = |s: Pos2| -> Option<usize> {
                    let q = from(s);
                    layout
                        .bounds
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, b)| q[0] >= b[0][0] && q[0] <= b[1][0] && q[1] >= b[0][1] && q[1] <= b[1][1])
                        .map(|(i, _)| i)
                };
                if resp.drag_started() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let q = from(pos);
                        st.handle = None;
                        st.moving = None;
                        st.moving_ann = None;
                        if let Some(h) = handle_at(&self.ws, project, views, st.sel, q, tol) {
                            st.handle = Some(h);
                        } else if let Some(ai) = ann_at(&self.ws, project, views, anns, q, tol) {
                            st.sel_ann = Some(ai);
                            st.sel = None;
                            st.moving_ann = Some(ai);
                        } else if let Some(vi) = section_at(&self.ws, project, views, q, tol).or_else(|| hit_view(pos)) {
                            st.sel = Some(vi);
                            st.sel_ann = None;
                            st.moving = Some(vi);
                        }
                        if st.handle.is_some() || st.moving.is_some() || st.moving_ann.is_some() {
                            st.origin = Some(stored.clone());
                        }
                    }
                }
                if resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let q = from(pos);
                        if let Some(ai) = ann_at(&self.ws, project, views, anns, q, tol) {
                            st.sel_ann = Some(ai);
                            st.sel = None;
                        } else if let Some(vi) = section_at(&self.ws, project, views, q, tol).or_else(|| hit_view(pos)) {
                            st.sel = Some(vi);
                            st.sel_ann = None;
                        } else {
                            st.sel = None;
                            st.sel_ann = None;
                        }
                    }
                }
                if resp.dragged() {
                    // Total movement since the press (egui 0.31 has no total drag delta).
                    let total = match (ui.input(|i| i.pointer.press_origin()), resp.interact_pointer_pos()) {
                        (Some(o), Some(p)) => p - o,
                        _ => Vec2::ZERO,
                    };
                    let drag = [total.x as f64 / k as f64, total.y as f64 / k as f64];
                    let snap_grid = !st.no_snap;
                    let snap = |v: f64| if snap_grid { (v / SNAP_MM).round() * SNAP_MM } else { v };
                    let base: &Drawing = st.origin.as_ref().unwrap_or(&stored);
                    let bviews: &[DrawView] = base.sheets.get(sh).map(|s| s.1.as_slice()).unwrap_or(&[]);
                    if let Some(h) = st.handle {
                        if let Some(i) = st.sel {
                            if let Some((a, b)) = dr::section_line(&self.ws, project, bviews, i) {
                                let p0 = if h == 0 { a } else { b };
                                let p = [snap(p0[0] + drag[0]), snap(p0[1] + drag[1])];
                                if let Some(pt) = dr::section_point(&self.ws, project, bviews, i, p) {
                                    if let Some(DrawViewKind::Section { a: sa, b: sb }) =
                                        cur.sheets.get_mut(sh).and_then(|s| s.1.get_mut(i)).map(|v| &mut v.kind)
                                    {
                                        if h == 0 {
                                            *sa = pt;
                                        } else {
                                            *sb = pt;
                                        }
                                    }
                                }
                            }
                        }
                    } else if let Some(i) = st.moving {
                        if let Some(bv) = bviews.get(i) {
                            let at = [snap(bv.at[0].mm64() + drag[0]), snap(bv.at[1].mm64() + drag[1])];
                            if let Some(v) = cur.sheets.get_mut(sh).and_then(|s| s.1.get_mut(i)) {
                                v.at = [Nm::from_mm(at[0]), Nm::from_mm(at[1])];
                            }
                        }
                    } else if let Some(i) = st.moving_ann {
                        let banns: &[DrawAnnotation] = base.sheets.get(sh).map(|s| s.2.as_slice()).unwrap_or(&[]);
                        if let Some(ba) = banns.get(i) {
                            let mut d = drag;
                            if snap_grid {
                                if let Some(an) = dr::annotation_anchor(ba) {
                                    d = [snap(an[0] + d[0]) - an[0], snap(an[1] + d[1]) - an[1]];
                                }
                            }
                            let mut moved = ba.clone();
                            dr::move_annotation(&self.ws, project, bviews, &mut moved, d);
                            if let Some(a) = cur.sheets.get_mut(sh).and_then(|s| s.2.get_mut(i)) {
                                *a = moved;
                            }
                        }
                    } else {
                        st.pan += resp.drag_delta();
                    }
                }
                if resp.drag_stopped() {
                    st.moving = None;
                    st.moving_ann = None;
                    st.handle = None;
                }
                if resp.hovered() {
                    let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll != 0.0 {
                        st.zoom = (st.zoom * (1.0 + scroll * 0.002)).clamp(0.2, 20.0);
                    }
                }
            } else {
                painter.text(canvas.center(), egui::Align2::CENTER_CENTER, "No sheet", FontId::proportional(14.0), pal::TEXT);
            }

            // Side box: the selected annotation or view.
            ui.vertical(|ui| {
                ui.set_width(side_w);
                let (live, del) = side_box(ui, &mut cur, sh, st.sel, st.sel_ann, &st.status);
                side_live |= live;
                delete_sel |= del;
            });
        });

        // Edits from the menus and buttons.
        if add_sheet {
            cur.sheets.push((DrawingSheet::default(), vec![], vec![]));
            st.sheet = cur.sheets.len() - 1;
        }
        if let Some(mut kind) = add_view.take() {
            if sheet_index_ok(&cur, st.sheet) {
                let views = &cur.sheets[st.sheet].1;
                // Balloons and details need an assembly or fabrication view on the sheet: the selected
                // one, else the first.
                let source = st
                    .sel
                    .filter(|i| views.get(*i).is_some_and(|v| is_assembly_like(&v.kind)))
                    .or_else(|| views.iter().position(|v| is_assembly_like(&v.kind)));
                let mut ok = true;
                let board = 0u64;
                match &mut kind {
                    DrawViewKind::BomBalloons { view, .. } => match source {
                        Some(s) => *view = s,
                        None => ok = false,
                    },
                    DrawViewKind::Detail { view, center, radius, scale } => match source {
                        Some(s) => {
                            *view = s;
                            let src_board = views[s].board;
                            *scale = views[s].scale * 3.0;
                            *radius = Nm::from_mm(20.0);
                            if let Some(pcb) = self.ws.projects[pi].docs.iter().find_map(|d| match &d.kind {
                                DocKind::Pcb(p) if src_board == 0 || d.id == src_board => Some(&**p),
                                _ => None,
                            }) {
                                let (lo, hi) = board_bounds(pcb);
                                *center = [Nm::from_mm((lo[0] + hi[0]) / 2.0), Nm::from_mm((lo[1] + hi[1]) / 2.0)];
                            }
                        }
                        None => ok = false,
                    },
                    _ => {}
                }
                if !ok {
                    st.status = "Add an assembly or fabrication view to the sheet first.".into();
                } else {
                    let sheet_c = {
                        let s = &cur.sheets[st.sheet].0;
                        [s.width.mm64() / 2.0, s.height.mm64() / 2.0]
                    };
                    let scale = if is_board_view(&kind) {
                        self.ws.projects[pi]
                            .docs
                            .iter()
                            .find_map(|d| match &d.kind {
                                DocKind::Pcb(p) => Some(dr::fit_scale(p, 150.0, 75.0) as f32),
                                _ => None,
                            })
                            .unwrap_or(1.0)
                    } else {
                        1.0
                    };
                    cur.sheets[st.sheet].1.push(DrawView {
                        kind,
                        board,
                        at: [Nm::from_mm(sheet_c[0]), Nm::from_mm(sheet_c[1])],
                        scale,
                        title: String::new(),
                    });
                    st.sel = Some(cur.sheets[st.sheet].1.len() - 1);
                    st.sel_ann = None;
                }
            }
        }
        if let Some(kind) = add_ann.take() {
            if sheet_index_ok(&cur, st.sheet) {
                let sheet_c = {
                    let s = &cur.sheets[st.sheet].0;
                    [s.width.mm64() / 2.0, s.height.mm64() / 2.0]
                };
                let anns = &mut cur.sheets[st.sheet].2;
                match kind {
                    AnnKind::Text => anns.push(DrawAnnotation::Text {
                        at: [Nm::from_mm(sheet_c[0] - 30.0), Nm::from_mm(sheet_c[1])],
                        text: "Note".into(),
                        height: Nm::from_mm(3.0),
                    }),
                    AnnKind::Line => anns.push(DrawAnnotation::Line {
                        a: [Nm::from_mm(sheet_c[0] - 20.0), Nm::from_mm(sheet_c[1])],
                        b: [Nm::from_mm(sheet_c[0] + 20.0), Nm::from_mm(sheet_c[1])],
                        width: Nm::from_mm(0.3),
                    }),
                    AnnKind::Dimension | AnnKind::Callout => {
                        let view_ok = st.sel.filter(|i| cur.sheets[st.sheet].1.get(*i).is_some_and(|v| is_assembly_like(&v.kind)));
                        let board = st.sel.and_then(|i| cur.sheets[st.sheet].1.get(i)).map(|v| v.board).unwrap_or(0);
                        let pcb = self.ws.projects[pi].docs.iter().find_map(|d| match &d.kind {
                            DocKind::Pcb(p) if board == 0 || d.id == board => Some(&**p),
                            _ => None,
                        });
                        match (view_ok, pcb) {
                            (Some(i), Some(pcb)) => {
                                let (lo, hi) = board_bounds(pcb);
                                if kind == AnnKind::Dimension {
                                    cur.sheets[st.sheet].2.push(DrawAnnotation::Dimension {
                                        view: i,
                                        a: [Nm::from_mm(lo[0]), Nm::from_mm(hi[1])],
                                        b: [Nm::from_mm(hi[0]), Nm::from_mm(hi[1])],
                                        offset: Nm::from_mm(8.0),
                                    });
                                } else {
                                    cur.sheets[st.sheet].2.push(DrawAnnotation::Callout {
                                        view: i,
                                        at: [Nm::from_mm((lo[0] + hi[0]) / 2.0), Nm::from_mm((lo[1] + hi[1]) / 2.0)],
                                        text: "Note".into(),
                                    });
                                }
                                st.status.clear();
                            }
                            _ => st.status = "Select an assembly or fabrication view on the sheet first.".into(),
                        }
                    }
                }
            }
        }
        if let Some(t) = apply.take() {
            dr::apply_template(&self.ws.projects[pi], &mut cur, &t, 0);
            st.sheet = 0;
            st.sel = None;
            st.sel_ann = None;
        }
        if delete_sel {
            if let Some(ai) = st.sel_ann.take() {
                if let Some(s) = cur.sheets.get_mut(st.sheet) {
                    if ai < s.2.len() {
                        s.2.remove(ai);
                    }
                }
            } else if let Some(i) = st.sel.take() {
                if let Some(s) = cur.sheets.get_mut(st.sheet) {
                    dr::remove_view(s, i);
                }
            }
        }

        // Gestures: while a drag or a typed edit is going on, the changes are written without
        // undo steps; the step is recorded once it ends. Other changes are one step each.
        let live = st.moving.is_some() || st.moving_ann.is_some() || st.handle.is_some() || side_live;
        if live {
            if st.origin.is_none() {
                st.origin = Some(original.clone());
            }
        } else if let Some(o) = st.origin.take() {
            if o != cur {
                push_history(&mut hist, o);
            }
        } else if cur != original {
            push_history(&mut hist, original.clone());
        }

        let changed = cur != stored;
        if changed {
            if let Some(Document { kind: DocKind::Drawing(d), .. }) = find_doc_mut(&mut self.ws, id) {
                **d = cur.clone();
            }
        }
        self.state(id).drawing = hist;
        if export {
            self.export_drawing_pdf(pi, id, &cur);
        }
        ctx.data_mut(|d| {
            d.insert_temp(key, st);
            d.insert_temp(cache_key, lc);
        });
        changed
    }

    /// Writes the drawing as PDF into the project's outputs folder.
    fn export_drawing_pdf(&mut self, pi: usize, id: u64, cur: &Drawing) {
        let project = &self.ws.projects[pi];
        let doc_name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
        let base = self.outjob_folder(pi);
        let stem = doc_name.rsplit_once('.').map(|(a, _)| a).unwrap_or(&doc_name).to_string();
        let path = base.join(format!("{stem}.pdf"));
        let bytes = dr::print_pdf(&self.ws, project, cur);
        let pname = project.name.clone();
        let result = std::fs::create_dir_all(&base).and_then(|_| std::fs::write(&path, bytes));
        match result {
            Ok(()) => self.add_message(MsgClass::Info, &pname, "Drawing", format!("Exported {}", path.display()), None),
            Err(e) => self.add_message(MsgClass::Error, &pname, "Drawing", format!("Could not export: {e}"), None),
        }
    }
}

fn push_history(hist: &mut DrawingHistory, before: Drawing) {
    hist.undo.push(before);
    if hist.undo.len() > HISTORY_MAX {
        hist.undo.remove(0);
    }
    hist.redo.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Area of a polygon (shoelace), absolute.
    fn area(p: &[[f64; 2]]) -> f64 {
        let n = p.len();
        (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum::<f64>().abs() / 2.0
    }

    #[test]
    fn preview_triangles_of_a_concave_outline_cover_its_area() {
        // An L shape: concave at the inner corner, so a convex fill would be wrong.
        let l = [[0.0, 0.0], [4.0, 0.0], [4.0, 1.0], [1.0, 1.0], [1.0, 4.0], [0.0, 4.0]];
        let tris = area_triangles(&l, &[]);
        assert_eq!(tris.len(), 4, "n - 2 triangles");
        let covered: f64 = tris.iter().map(|t| area(t)).sum();
        assert!((covered - area(&l)).abs() < 1e-9, "covered {covered} vs {}", area(&l));
    }

    #[test]
    fn preview_triangles_leave_holes_empty() {
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let hole = vec![[3.0, 3.0], [7.0, 3.0], [7.0, 7.0], [3.0, 7.0]];
        let tris = area_triangles(&square, &[hole]);
        let covered: f64 = tris.iter().map(|t| area(t)).sum();
        assert!((covered - (100.0 - 16.0)).abs() < 1e-6, "square minus hole, got {covered}");
    }
}
