//! The canvas of the Footprints document: the footprint drawn as the board's 2D canvas draws it (black ground, no
//! board outline), below its fields and preview. Tools place pads, holes, lines, arcs, courtyard and assembly
//! outlines; the selection is moved, turned, deleted, copied and pasted on the grid; the properties of the selection
//! are edited under the canvas. The edits themselves are in `fp_canvas_tools.rs`. The view, selection, drag and undo
//! history are kept in the UI memory, one set per footprint.

use super::canvas_bar::{self, BarTool, DrawGroup};
use super::draw_cmds::DrawCmd;
use super::fp_canvas_3d::{self as fp3d, View3d};
use super::fp_canvas_tools::{self as ops, Clip, Item, ASSEMBLY, ASSEMBLY_WIDTH, COURTYARD, COURTYARD_WIDTH, HOLE_DIAMETER, SILK, SILK_WIDTH};
use crate::canvas::hud;
use crate::model::{Anchor, FootprintDef, FpGraphic, FpText, FpTextKind, Layer, PadDef, PadLayers, PadMask, PadShape, TbAlign, TbVAlign, TextStyle};
use crate::pcb::fp_paint::{paint_footprint_view, paint_graphic, paint_pad, FpView as Cam, Part};
use crate::pcb::hud::{layer_grid, LayerTile};
use crate::pcb::view_layers::{LayerSections, PairRow, BODY_ROW, OTHER, PAIRS};
use crate::pcb::{default_color, head_row, layer_row, name_label, side_heads, Side};
use crate::ui_kit::{self, pal};
use crate::units::{Nm, Pt};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Key, Modifiers, Painter, PointerButton, Pos2, Rect, Response, Sense, Shape, Stroke};

/// Smallest height of the canvas, in points (it takes the rest of the column).
const MIN_CANVAS_H: f32 = 260.0;
/// Pointer distance (points) within which a click or drag hits an object.
const HIT_PX: f32 = 6.0;
/// Zoom limits, in points per millimetre.
const ZOOM_MIN: f32 = 4.0;
const ZOOM_MAX: f32 = 4000.0;
/// Grid steps in millimetres (the coordinates box cycles them, shown in mm or mil).
const GRID_MM: [f32; 7] = [0.05, 0.1, 0.25, 0.5, 1.0, 1.27, 2.54];
/// Copper and hole sizes of the pads placed with the tools.
const SMD_SIZE_MM: [f64; 2] = [1.0, 1.0];
const THT_PAD_MM: f64 = 1.7;
const THT_HOLE_MM: f64 = 1.0;
/// Pad shapes offered in the properties.
/// The tools of the canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tool {
    #[default]
    Select,
    PadSmd,
    PadTht,
    Hole,
    Line,
    Arc,
    Rect,
    Circle,
    Text,
}

/// The tools of the tool bar besides the drawing group, in order: the board's icons and tile style, and the letter
/// keys below. Courtyard and assembly outlines are drawn with the Line and Rectangle tools on their layers.
const BAR: [BarTool<Tool>; 5] = [
    BarTool {
        tool: Some(Tool::Select),
        name: "Select",
        hotkey: Some((Key::S, false)),
        paint: canvas_bar::icon_select,
    },
    BarTool {
        tool: Some(Tool::PadSmd),
        name: "Pad SMD",
        hotkey: Some((Key::P, false)),
        paint: canvas_bar::icon_smd,
    },
    BarTool {
        tool: Some(Tool::PadTht),
        name: "Pad THT",
        hotkey: Some((Key::P, true)),
        paint: canvas_bar::icon_tht,
    },
    BarTool {
        tool: Some(Tool::Hole),
        name: "Hole",
        hotkey: Some((Key::H, false)),
        paint: canvas_bar::icon_hole,
    },
    BarTool {
        tool: Some(Tool::Text),
        name: "Text",
        hotkey: Some((Key::T, false)),
        paint: canvas_bar::icon_text,
    },
];

/// The tool of each drawing command (`draw_cmds::ALL`). Ellipses, elliptical arcs, Bezier curves and pictures are
/// not built in footprints yet (the outputs take lines, arcs and circles only).
fn draw_tool(c: DrawCmd) -> Option<Tool> {
    match c {
        DrawCmd::Line => Some(Tool::Line),
        DrawCmd::Rect => Some(Tool::Rect),
        DrawCmd::Arc => Some(Tool::Arc),
        DrawCmd::Circle => Some(Tool::Circle),
        DrawCmd::EllArc | DrawCmd::Ellipse | DrawCmd::Bezier | DrawCmd::Image => None,
    }
}

/// The drawing group of the bar, after the pads and the hole, with its letter keys.
const DRAW: DrawGroup<Tool> = DrawGroup {
    at: 4,
    tool: draw_tool,
    keys: &[
        (DrawCmd::Line, Key::L, false),
        (DrawCmd::Rect, Key::R, false),
        (DrawCmd::Arc, Key::A, false),
        (DrawCmd::Circle, Key::O, false),
        (DrawCmd::Circle, Key::C, false),
    ],
};

/// A pointer action in progress on the Select tool.
#[derive(Clone)]
enum Drag {
    /// Moving the selected objects; `base` is the definition before the drag, `from` the snapped press point.
    Move { base: Box<FootprintDef>, from: Pt, items: Vec<Item> },
    /// A rectangle selection from the press point (screen).
    Box { from: Pos2 },
    /// The size handle of text `idx` (`text_handle`; heights in mm). The document's history makes it one undo step.
    Size {
        idx: usize,
        drag: crate::canvas::text_handle::TextResize<()>,
    },
}

/// The box corners and anchor (mm) of footprint text `t`, as points.
fn text_frame(t: &FpText) -> ([Pos2; 4], Pos2) {
    let (corners, at) = crate::pcb::fp_paint::text_corners(t);
    (corners.map(|q| pos2(q[0] as f32, q[1] as f32)), pos2(at[0] as f32, at[1] as f32))
}

/// The size drag of the one selected text when `p` (screen) is on its handle.
fn text_handle_drag(st: &CanvasState, f: &FootprintDef, c: Cam, p: Pos2) -> Option<Drag> {
    let [Item::Text(i)] = st.sel.as_slice() else { return None };
    let t = f.texts.get(*i)?;
    let (corners, anchor) = text_frame(t);
    let m = c.mm(p);
    if !crate::canvas::text_handle::hit(corners, anchor, pos2(m[0] as f32, m[1] as f32), HIT_PX / st.zoom) {
        return None;
    }
    let drag = crate::canvas::text_handle::TextResize::begin(corners, anchor, t.height.mm(), crate::canvas::text_style_ui::HeightUnit::Mm.snap_step(), ())?;
    Some(Drag::Size { idx: *i, drag })
}

/// A custom pad outline being drawn: the pad it is for, its corners so far (footprint coordinates) and the
/// definition before the drawing started (the undo step of the outline).
#[derive(Clone)]
struct OutlineEdit {
    pad: usize,
    pts: Vec<Pt>,
}

/// What the canvas keeps between frames for one footprint.
#[derive(Clone)]
struct CanvasState {
    origin: Pos2,
    /// Points per millimetre; zero until the footprint is fitted.
    zoom: f32,
    mil: bool,
    grid: Nm,
    /// View > Grids: the grid dots are drawn, and the pointer snaps to them.
    show_grid: bool,
    snap_grid: bool,
    tool: Tool,
    /// The current layer of the layer bar: where lines, arcs and pads are placed.
    layer: Layer,
    /// Layers hidden in the layer bar; their objects are not drawn and cannot be picked.
    hidden: Vec<Layer>,
    sel: Vec<Item>,
    /// The points of a tool in progress (a line's start, an arc's centre and start, a rectangle's corner).
    anchor: Vec<Pt>,
    drag: Option<Drag>,
    clip: Option<Clip>,
    /// The canvas rectangle of the last frame: the view keeps its centre when this changes size.
    last_rect: Rect,
    /// The custom outline of a pad being drawn (None when the pointer works as usual).
    outline: Option<OutlineEdit>,
    /// The 3D view is shown instead of the 2D canvas (keys 2 and 3, or the view tiles).
    view3d: bool,
    /// The camera and the model selected for the 3D view.
    v3: View3d,
    /// The 3D Body rows of the Layers pane: the eye and colour of the Top and Bottom projections (the hatch).
    body_vis: [bool; 2],
    body_colors: [Color32; 2],
}

impl Default for CanvasState {
    fn default() -> Self {
        CanvasState {
            origin: Pos2::ZERO,
            zoom: 0.0,
            mil: false,
            grid: Nm::from_mm(0.1),
            show_grid: true,
            snap_grid: true,
            tool: Tool::Select,
            layer: SILK,
            hidden: vec![],
            sel: vec![],
            anchor: vec![],
            drag: None,
            clip: None,
            last_rect: Rect::ZERO,
            outline: None,
            view3d: false,
            v3: View3d::default(),
            body_vis: [true; 2],
            body_colors: [crate::pcb::BODY_TOP_COLOR, crate::pcb::BODY_BOTTOM_COLOR],
        }
    }
}

fn cam(st: &CanvasState) -> Cam {
    Cam {
        origin: st.origin,
        zoom: st.zoom,
    }
}

/// The selection item of a part of the footprint, as the shared painting names it.
fn item_of(part: Part) -> Item {
    match part {
        Part::Pad(i) => Item::Pad(i),
        Part::Npth(i) => Item::Npth(i),
        Part::Graphic(i) => Item::Graphic(i),
        Part::Text(i) => Item::Text(i),
    }
}

/// Draws the canvas and its properties for footprint `f`, whose library entry is `key`. Returns a message when an edit
/// was refused.
pub(super) fn show(ui: &mut egui::Ui, key: &str, f: &mut FootprintDef) -> Option<String> {
    let id = egui::Id::new(("libdoc_fp_canvas", key));
    let mut st = ui.data_mut(|d| d.remove_temp::<CanvasState>(id)).unwrap_or_default();
    let msg = run(ui, &mut st, f);
    super::grids::publish_view(ui.ctx(), grid_view(&st));
    ui.data_mut(|d| d.insert_temp(id, st));
    msg
}

/// The grid step the canvas snaps to: its grid step when snapping is on, else 1 nm (no snapping).
fn snap_step(st: &CanvasState) -> Nm {
    if st.snap_grid {
        st.grid
    } else {
        Nm(1)
    }
}

/// A View > Grids command: the step presets are the board's (mm, shown in mm or mil).
fn apply_grid_cmd(st: &mut CanvasState, c: super::grids::GridCmd) {
    use super::grids::GridCmd;
    match c {
        GridCmd::Cycle(fwd) => st.grid = Nm::from_mm_f32(super::grids::cycle(&GRID_MM, st.grid.mm(), fwd)),
        GridCmd::SetStep(g) => st.grid = Nm::from_mm_f32(g),
        GridCmd::ToggleShow => st.show_grid = !st.show_grid,
        GridCmd::ToggleSnap => st.snap_grid = !st.snap_grid,
    }
}

/// The grid state the View > Grids submenu shows for this canvas.
fn grid_view(st: &CanvasState) -> super::grids::LibGridView {
    super::grids::LibGridView {
        presets: GRID_MM.to_vec(),
        labels: GRID_MM.iter().map(|g| fmt_len(Nm::from_mm_f32(*g), st.mil)).collect(),
        step: st.grid.mm(),
        show: st.show_grid,
        snap: st.snap_grid,
    }
}

fn run(ui: &mut egui::Ui, st: &mut CanvasState, f: &mut FootprintDef) -> Option<String> {
    // Menu commands of the document (Edit, View) arrive as key presses read below.
    super::edit_ui::inject_menu_keys(ui.ctx());
    let mut msg: Option<String> = None;
    if let Some(c) = super::grids::take_cmd(ui.ctx()) {
        apply_grid_cmd(st, c);
    }
    st.sel.retain(|it| ops::valid(f, *it));

    let h = ui.available_height().max(MIN_CANVAS_H);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
    if st.zoom <= 0.0 {
        fit(st, f, rect);
    } else {
        // a panel beside the canvas opened or closed, or the column was resized: keep the centre
        st.origin = canvas_bar::recentre_origin(st.origin, st.last_rect, rect);
    }
    st.last_rect = rect;
    // View commands of the View menu (Zoom In/Out, 2D/3D) for this document.
    for cmd in super::edit_ui::take_canvas_cmds(ui.ctx()) {
        match cmd {
            super::edit_ui::CanvasCmd::Zoom(factor) => zoom_at(st, rect.center(), factor),
            super::edit_ui::CanvasCmd::View3d(on) => st.view3d = on,
        }
    }

    // View: wheel zooms about the pointer, the right or middle button pans.
    if resp.hovered() {
        let sc = ui.input(|i| i.raw_scroll_delta.y);
        if sc != 0.0 {
            if let Some(p) = resp.hover_pos() {
                zoom_at(st, p, (sc * 0.002).exp());
            }
        }
    }
    if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) {
        st.origin += resp.drag_delta();
    }

    // The view keys: 2 is the 2D canvas, 3 the 3D view of the footprint (when the pointer is over the canvas).
    if resp.hovered() && !ui.ctx().wants_keyboard_input() {
        if ui.input(|i| i.key_pressed(Key::Num2)) {
            st.view3d = false;
        }
        if ui.input(|i| i.key_pressed(Key::Num3)) && !st.view3d {
            st.view3d = true;
            st.v3.fitted = false;
        }
    }
    if st.view3d {
        return run_3d(ui, st, f, rect, &resp);
    }

    let hover = resp.hover_pos().or(resp.interact_pointer_pos());
    let shift = ui.input(|i| i.modifiers.shift);
    if (resp.hovered() || super::edit_ui::menu_keys_injected(ui.ctx())) && !ui.ctx().wants_keyboard_input() && st.outline.is_none() {
        keys(ui, st, f, rect, hover);
    }

    // The 3D bodies are picked where their projection is shown: the Top row's eye and the assembly layer.
    let built = fp3d::scene(ui, f);
    let bodies: &[Vec<[f64; 2]>] = if st.body_vis[0] && !st.hidden.contains(&ASSEMBLY) {
        &built.model_outlines
    } else {
        &[]
    };
    // The pointer.
    let c = cam(st);
    let tol = (HIT_PX / st.zoom) as f64;
    let grid = snap_step(st);
    if st.outline.is_some() {
        msg = outline_pointer(ui, st, f, &resp, c, grid).or(msg);
    } else if st.tool == Tool::Select {
        select_pointer(st, f, &resp, c, tol, grid, shift, hover, bodies);
    } else if resp.clicked_by(PointerButton::Secondary) {
        // A right click (not a pan) ends what the tool is drawing, as Esc does; with nothing drawn it ends the tool.
        escape(st, f);
    } else if st.tool == Tool::Line && resp.double_clicked_by(PointerButton::Primary) {
        // A double click adds its point (unless it repeats the last one) and ends the line open.
        if let Some(p) = resp.interact_pointer_pos() {
            msg = place_click(st, f, ops::snap_pt(c.pt(p), grid)).or(msg);
        }
        finish_line(st, f);
    } else if resp.clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            msg = place_click(st, f, ops::snap_pt(c.pt(p), grid)).or(msg);
        }
    }

    // Drawing.
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, Color32::BLACK);
    if st.show_grid {
        draw_grid(&p, c, st.grid, rect);
    }
    // The footprint itself is drawn by the routine the previews share (`pcb::fp_paint`).
    let selected = |part: Part| st.sel.contains(&item_of(part));
    paint_footprint_view(&p, c, f, &st.hidden, &selected);
    // A selected text: the dashed box around it, turned as it is, and its anchor point.
    for it in &st.sel {
        if let Item::Text(i) = it {
            if let Some(t) = f.texts.get(*i) {
                let (corners, at) = crate::pcb::fp_paint::text_corners(t);
                let (corners, at) = (corners.map(|q| c.screen(q)), c.screen(at));
                ui_kit::paint_text_selection(&p, corners, at, Color32::WHITE);
                crate::canvas::text_handle::paint(&p, corners, at, Color32::WHITE);
            }
        }
    }
    draw_fp_handles(&p, c, st, f);
    // The 3D Body projections (45-degree hatch) of the bodies and models, in the Top row's colour and eye. A footprint
    // has no side of its own, so the Top row is the one that applies.
    if !st.hidden.contains(&ASSEMBLY) && st.body_vis[0] {
        fp3d::model_outlines(&p, &|m| c.screen(m), &built, st.body_colors[0]);
    }
    // A selected 3D model is outlined in the accent colour.
    for it in &st.sel {
        if let Item::Model(i) = it {
            if let Some(poly) = built.model_outlines.get(*i) {
                fp3d::outline_polygon(&p, &|m| c.screen(m), poly, pal::ACCENT);
            }
        }
    }
    let o = c.screen([0.0, 0.0]);
    let accent = pal::ACCENT;
    p.line_segment([o - vec2(9.0, 0.0), o + vec2(9.0, 0.0)], Stroke::new(1.0_f32, accent));
    p.line_segment([o - vec2(0.0, 9.0), o + vec2(0.0, 9.0)], Stroke::new(1.0_f32, accent));
    preview(&p, c, st, hover, grid);
    if let Some(o) = &st.outline {
        draw_outline_edit(&p, c, o, hover);
    }
    if let Some(Drag::Box { from }) = &st.drag {
        if let Some(to) = hover {
            let r = Rect::from_two_pos(*from, to);
            p.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0x3a, 0x9a, 0xff, 36));
            p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, accent), egui::StrokeKind::Inside);
        }
    }
    if st.tool != Tool::Select {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }

    overlays(ui, st, f, rect, hover);
    msg
}

/// The 3D view of the footprint: the scene on its board piece, orbited, panned and zoomed with the pointer, and the
/// view tiles at the bottom-left (the 2D canvas is back with key 2 or its tile).
fn run_3d(ui: &mut egui::Ui, st: &mut CanvasState, f: &mut FootprintDef, rect: Rect, resp: &Response) -> Option<String> {
    let msg: Option<String> = None;
    // The view cube is on top of the canvas: a pointer on it does not reach the canvas (orbit, zoom, picks).
    let cube = crate::view3d::view_cube::handle(ui, rect, &mut st.v3.cam);
    let built = fp3d::scene(ui, f);
    // Home on the view cube fits the footprint, as the Home key does.
    if cube.clicked == Some(crate::view3d::view_cube::Command::Home) {
        if let Some((lo, hi)) = built.bounds {
            st.v3.cam.fit_bounds(lo, hi);
        }
        st.v3.fitted = true;
    }
    // A press on a 3D model picks it and starts moving it on the board plane; a press on empty space orbits (as
    // before). Moving is one undo step.
    if resp.drag_started_by(PointerButton::Primary) {
        if let Some(p) = resp.ctx.input(|i| i.pointer.press_origin()) {
            match fp3d::pick_model(&built, &st.v3.cam, rect, p) {
                Some(i) => {
                    let (o, d) = fp3d::ray_at(&st.v3.cam, rect, p);
                    let z = f.models[i].offset[2].mm();
                    if let Some(start) = fp3d::plane_point(o, d, z) {
                        st.v3.body_drag = Some(fp3d::BodyDrag {
                            model: i,
                            start,
                            offset0: f.models[i].offset,
                        });
                    }
                    st.v3.body_sel = Some(i);
                    st.v3.model_sel = i;
                }
                None => st.v3.body_sel = None,
            }
        }
    }
    if let Some(drag) = st.v3.body_drag.clone() {
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = resp.interact_pointer_pos() {
                let (o, d) = fp3d::ray_at(&st.v3.cam, rect, p);
                if let Some(now) = fp3d::plane_point(o, d, drag.offset0[2].mm()) {
                    // The offset is the model's position in the 3D frame: it moves with the point under the pointer.
                    let [x, y] = fp3d::moved_offset(drag.offset0, drag.start, now, st.grid);
                    let m = &mut f.models[drag.model];
                    m.offset[0] = x;
                    m.offset[1] = y;
                }
            }
        }
        if resp.drag_stopped_by(PointerButton::Primary) {
            st.v3.body_drag = None;
        }
    }
    // Space or R turns the picked body a quarter turn about Z (one undo step).
    if let Some(i) = st.v3.body_sel.filter(|i| *i < f.models.len()) {
        let turn =
            resp.hovered() && !ui.ctx().wants_keyboard_input() && st.v3.body_drag.is_none() && ui.input(|k| k.key_pressed(Key::Space) || k.key_pressed(Key::R));
        if turn {
            // +90 about Z is counter-clockwise seen from above (the top view of the footprint canvas).
            let r = &mut f.models[i].rot_deg[2];
            *r = (*r + 90.0).rem_euclid(360.0);
        }
    }
    if !cube.hot {
        fp3d::input(ui, resp, &mut st.v3, rect, built.bounds);
    }
    let p = ui.painter_at(rect);
    if crate::view3d::gl_available() {
        let shared = st.v3.gl.get_or_insert_with(Default::default).clone();
        fp3d::sync_gl(&shared, f, &built);
        p.add(crate::view3d::gl::shape(&shared, rect, st.v3.cam.clone()));
    } else {
        fp3d::paint(&p, rect, &built.all, &st.v3.cam);
    }
    crate::view3d::view_cube::paint(&p, rect, &st.v3.cam, cube);
    if let Some(i) = st.v3.body_sel {
        fp3d::highlight_model(&p, rect, &st.v3.cam, &built, i);
    }
    let origin = pos2(rect.min.x + hud::MARGIN, rect.max.y - hud::MARGIN);
    let (_, want) = fp3d::view_tiles(ui, origin, true);
    if want == Some(false) {
        st.view3d = false;
    }
    msg
}

/// The Layers pane of the footprint canvas (the canvas of footprint `key`): every layer of the footprint with its
/// colour, a dot that shows or hides it, and the current layer in bold. A click makes a layer current, a double click
/// renames it (Enter or leaving the field keeps the name), and Add layer adds a Mechanical layer and makes it current.
/// The same layers are the ones of the layer bar and of the Layer menus. Returns a message when an edit was refused.
pub(super) fn layers_pane(ui: &mut egui::Ui, key: &str, f: &mut FootprintDef) -> Option<String> {
    let id = egui::Id::new(("libdoc_fp_canvas", key));
    let mut st = ui.data_mut(|d| d.remove_temp::<CanvasState>(id)).unwrap_or_default();
    let mut msg = None;
    ui.weak("Click a layer to make it current. The eye shows or hides it; double click renames it.");
    ui.add_space(4.0);
    let rename_id = egui::Id::new(("fp_layer_rename", key));
    let mut editing: Option<(Layer, String)> = ui.data(|d| d.get_temp(rename_id));
    // The same sections as the board's View Configuration: copper, the Top/Bottom pairs with the 3D Body row, the
    // other single layers, and the Mechanical layers. Only the layers the pane lists are in them.
    let current = st.layer;
    let mut listed: Vec<Layer> = f.layer_list().into_iter().filter(|l| pane_shows(&*f, *l, current)).collect();
    // The drill layers are listed when the footprint has holes, as the board's View Configuration lists them.
    if !f.npth.is_empty() || f.pads.iter().any(|p| p.hole > crate::units::Nm::ZERO) {
        listed.extend([Layer::DrillGuide, Layer::DrillDrawing]);
    }
    let secs = LayerSections {
        copper: listed.iter().copied().filter(|l| l.is_copper()).collect(),
        pairs: PAIRS
            .iter()
            .filter(|(_, t, b)| listed.contains(t) || listed.contains(b))
            .map(|(name, top, bottom)| PairRow {
                name,
                top: *top,
                bottom: *bottom,
            })
            .collect(),
        other: OTHER.iter().copied().filter(|l| listed.contains(l)).collect(),
        mechanical: listed.iter().copied().filter(|l| matches!(l, Layer::Mechanical(_))).collect(),
    };
    // All Layers: the eye shows or hides every layer the pane lists (as the board's View Configuration does).
    let mut all_on = listed.iter().all(|l| !st.hidden.contains(l));
    if head_row(ui, 0.0, &mut all_on, "All Layers") {
        for l in &listed {
            set_shown(&mut st, *l, all_on);
        }
    }
    if !secs.copper.is_empty() {
        let mut on = secs.copper.iter().all(|l| !st.hidden.contains(l));
        if head_row(ui, 10.0, &mut on, &format!("Copper ({})", secs.copper.len())) {
            for l in &secs.copper {
                set_shown(&mut st, *l, on);
            }
        }
        for l in &secs.copper {
            fp_layer_row(ui, key, &mut st, &mut editing, f, *l);
        }
    }
    // Top / Bottom: the pairs and the 3D Body row. A footprint has no side of its own, so its projection is the Top
    // one; the Bottom row is kept for a board that places the footprint on its bottom side.
    let pair_layers: Vec<Layer> = secs.pairs.iter().flat_map(|r| [r.top, r.bottom]).collect();
    let mut pairs_on = pair_layers.iter().all(|l| !st.hidden.contains(l)) && st.body_vis.iter().all(|v| *v);
    if head_row(ui, 10.0, &mut pairs_on, "Top / Bottom") {
        for l in &pair_layers {
            set_shown(&mut st, *l, pairs_on);
        }
        st.body_vis = [pairs_on; 2];
    }
    side_heads(ui, false);
    for r in &secs.pairs {
        let (mut tv, mut tc) = (!st.hidden.contains(&r.top), default_color(r.top));
        let (mut bv, mut bc) = (!st.hidden.contains(&r.bottom), default_color(r.bottom));
        let current = st.layer == r.top || st.layer == r.bottom;
        let pair_name = format!("{}{}", bar_prefix(f, st.layer, r.top), r.name);
        let (eyes, named, _) = layer_row(
            ui,
            &mut [
                Side {
                    vis: &mut tv,
                    col: &mut tc,
                    editable: false,
                },
                Side {
                    vis: &mut bv,
                    col: &mut bc,
                    editable: false,
                },
            ],
            |ui| name_label(ui, &pair_name, current).clicked(),
            |_| (),
        );
        if eyes.eye[0] {
            set_shown(&mut st, r.top, tv);
        }
        if eyes.eye[1] {
            set_shown(&mut st, r.bottom, bv);
        }
        if named {
            st.layer = r.top;
            st.hidden.retain(|h| *h != r.top);
        }
    }
    {
        let (mut v0, mut v1) = (st.body_vis[0], st.body_vis[1]);
        let (mut c0, mut c1) = (st.body_colors[0], st.body_colors[1]);
        let (eyes, _, _) = layer_row(
            ui,
            &mut [
                Side {
                    vis: &mut v0,
                    col: &mut c0,
                    editable: true,
                },
                Side {
                    vis: &mut v1,
                    col: &mut c1,
                    editable: true,
                },
            ],
            |ui| ui.label(BODY_ROW),
            |_| (),
        );
        if eyes.eye[0] {
            st.body_vis[0] = v0;
        }
        if eyes.eye[1] {
            st.body_vis[1] = v1;
        }
        if eyes.colour[0] {
            st.body_colors[0] = c0;
        }
        if eyes.colour[1] {
            st.body_colors[1] = c1;
        }
    }
    if !secs.other.is_empty() {
        let mut on = secs.other.iter().all(|l| !st.hidden.contains(l));
        if head_row(ui, 10.0, &mut on, &format!("Other ({})", secs.other.len())) {
            for l in &secs.other {
                set_shown(&mut st, *l, on);
            }
        }
        for l in &secs.other {
            fp_layer_row(ui, key, &mut st, &mut editing, f, *l);
        }
    }
    if !secs.mechanical.is_empty() {
        let mut on = secs.mechanical.iter().all(|l| !st.hidden.contains(l));
        if head_row(ui, 10.0, &mut on, &format!("Mechanical ({})", secs.mechanical.len())) {
            for l in &secs.mechanical {
                set_shown(&mut st, *l, on);
            }
        }
        for l in &secs.mechanical {
            fp_layer_row(ui, key, &mut st, &mut editing, f, *l);
        }
    }
    ui.data_mut(|d| match editing {
        Some(e) => d.insert_temp(rename_id, e),
        None => d.remove::<(Layer, String)>(rename_id),
    });
    ui.add_space(6.0);
    if ui_kit::fit_button(ui, "Add layer", &["Add layer"]).clicked() {
        match f.add_layer() {
            Some(l) => {
                st.layer = l;
                st.hidden.retain(|h| *h != l);
            }
            None => msg = Some("All Mechanical layers are in use".into()),
        }
    }
    ui.data_mut(|d| d.insert_temp(id, st));
    msg
}

/// Shows or hides layer `l` in the Layers pane and on the canvas.
fn set_shown(st: &mut CanvasState, l: Layer, shown: bool) {
    st.hidden.retain(|h| *h != l);
    if !shown {
        st.hidden.push(l);
    }
}

/// One single-layer row of the Layers pane: the eye, the colour (fixed for a footprint), and the name, which a click makes
/// current and a double click renames (Enter or leaving the field keeps the name). `editing` holds the layer being renamed.
/// "[n] " for a layer in the footprint's layer bar (its number there, as the bar and the board's rows show it), else "".
fn bar_prefix(f: &FootprintDef, current: Layer, l: Layer) -> String {
    used_layers(f, current)
        .iter()
        .position(|b| *b == l)
        .map(|i| format!("[{}] ", i + 1))
        .unwrap_or_default()
}

fn fp_layer_row(ui: &mut egui::Ui, key: &str, st: &mut CanvasState, editing: &mut Option<(Layer, String)>, f: &mut FootprintDef, l: Layer) {
    let (mut vis, mut col) = (!st.hidden.contains(&l), default_color(l));
    let current = st.layer == l;
    let (eyes, (clicked, double, done), _) = layer_row(
        ui,
        &mut [Side {
            vis: &mut vis,
            col: &mut col,
            editable: false,
        }],
        |ui| match editing.as_mut().filter(|(el, _)| *el == l) {
            Some((_, text)) => {
                let field = ui.add(
                    egui::TextEdit::singleline(text)
                        .desired_width(180.0)
                        .id(egui::Id::new(("fp_layer_name", key, format!("{l:?}")))),
                );
                if field.lost_focus() {
                    f.rename_layer(l, text);
                    (false, false, true)
                } else {
                    field.request_focus();
                    (false, false, false)
                }
            }
            None => {
                let shown = format!("{}{}", bar_prefix(f, st.layer, l), f.layer_name(l));
                let r = name_label(ui, &shown, current);
                (r.clicked(), r.double_clicked(), false)
            }
        },
        |_| (),
    );
    if eyes.eye[0] {
        set_shown(st, l, vis);
    }
    if clicked {
        st.layer = l;
        st.hidden.retain(|h| *h != l);
    }
    if double {
        *editing = Some((l, f.layer_name(l)));
    }
    if done {
        *editing = None;
    }
}

/// The properties of the footprint canvas's selection, in the Properties panel (the canvas state of footprint `key`
/// is shared through the UI memory). Returns a message when an edit was refused.
pub(super) fn props_pane(ui: &mut egui::Ui, key: &str, f: &mut FootprintDef) -> Option<String> {
    let id = egui::Id::new(("libdoc_fp_canvas", key));
    let mut st = ui.data_mut(|d| d.remove_temp::<CanvasState>(id)).unwrap_or_default();
    let mut msg = None;
    if st.view3d {
        // The 3D view: only the 3D information (the models, and the placement of the picked one).
        let mil = st.mil;
        fp3d::model_props(ui, &mut st.v3.model_sel, &mut st.v3.body_sel, f, mil, &mut msg);
        ui.data_mut(|d| d.insert_temp(id, st));
        return msg;
    }
    st.sel.retain(|it| ops::valid(f, *it));
    props(ui, &mut st, f, &mut msg);
    ui.data_mut(|d| d.insert_temp(id, st));
    // The layers of the footprint: listed under the 2D properties, in a section that can be closed.
    ui.add_space(6.0);
    let layers = egui::CollapsingHeader::new(ui_kit::bold_text("Layers"))
        .id_salt(("fp_props_layers", key))
        .default_open(true);
    layers.show(ui, |ui| {
        if let Some(e) = layers_pane(ui, key, f) {
            msg = Some(e);
        }
    });
    msg
}

/// Colour of the drilled holes that are not plated.
/// The boxes drawn over the canvas: the tool bar at the top centre, the 2D / 3D view tiles and the layer bar at the
/// bottom left (as on the board), and the coordinates, grid and unit at the bottom right. The properties are in the
/// Properties panel (`props_pane`).
/// Square handles of the selected pads (centre), lines (ends), arcs (ends of the arc) and circles (centre), in the
/// board's selection colour: the same look as the board's selection handles.
fn draw_fp_handles(p: &Painter, c: Cam, st: &CanvasState, f: &FootprintDef) {
    let handle = |at: crate::units::Pt| {
        let r = Rect::from_center_size(c.screen_pt(at), vec2(6.0, 6.0));
        p.rect_filled(r, 0.0, crate::pcb::selection::SEL_LIGHT);
        p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, Color32::BLACK), egui::StrokeKind::Outside);
    };
    for it in &st.sel {
        match *it {
            Item::Pad(i) => {
                if let Some(pad) = f.pads.get(i) {
                    handle(pad.pos);
                }
            }
            Item::Graphic(i) => match f.graphics.get(i) {
                Some(FpGraphic::Line { a, b, .. }) => {
                    handle(*a);
                    handle(*b);
                }
                Some(FpGraphic::Arc {
                    c: centre,
                    r,
                    start_deg,
                    end_deg,
                    ..
                }) => {
                    for deg in [*start_deg, *end_deg] {
                        let t = deg.to_radians() as f64;
                        let at = [centre[0].mm64() + r.mm64() * t.cos(), centre[1].mm64() + r.mm64() * t.sin()];
                        handle(crate::units::pt_from_mm_f32([at[0] as f32, at[1] as f32]));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn overlays(ui: &mut egui::Ui, st: &mut CanvasState, f: &FootprintDef, rect: Rect, hover: Option<Pos2>) {
    if let Some(t) = canvas_bar::tool_bar(ui, "fp_canvas", rect, &BAR, &DRAW, st.tool) {
        set_tool(st, t);
    }
    // The view tiles, then the layer bar beside them: a click makes a layer current, a right click shows or hides it.
    let origin = pos2(rect.min.x + hud::MARGIN, rect.max.y - hud::MARGIN);
    let (right, want) = fp3d::view_tiles(ui, origin, false);
    if want == Some(true) {
        st.view3d = true;
        st.v3.fitted = false;
    }
    // Only the layers the footprint uses (and the current one), beside the view tiles and left of the coordinates box.
    let tiles: Vec<LayerTile> = used_layers(f, st.layer)
        .into_iter()
        .map(|l| LayerTile {
            layer: l,
            shown: !st.hidden.contains(&l),
            color: default_color(l),
        })
        .collect();
    let origin = pos2(right + hud::MARGIN, rect.max.y - hud::MARGIN);
    let room = rect.max.x - hud::MARGIN - hud::coords_width() - hud::MARGIN - origin.x;
    let pick = layer_grid(ui, ui.id().with("fp_canvas_layers"), origin, bar_cols(tiles.len(), room), &tiles, st.layer);
    if let Some(l) = pick.clicked {
        st.layer = l;
        st.hidden.retain(|h| *h != l);
    }
    if let Some(l) = pick.toggled {
        if let Some(k) = st.hidden.iter().position(|h| *h == l) {
            st.hidden.remove(k);
        } else {
            st.hidden.push(l);
        }
    }
    // The coordinates of the pointer, in mm or mil (click to switch), and the grid (click to cycle it), as on the board.
    let mil = st.mil;
    let conv = |mm: f64| if mil { mm / 0.0254 } else { mm };
    let (x, y, fx, fy) = match hover {
        Some(h) => {
            let m = cam(st).mm(h);
            (
                Some(conv(m[0]) as f32),
                Some(conv(m[1]) as f32),
                fmt_len(Nm::from_mm(m[0]), mil),
                fmt_len(Nm::from_mm(m[1]), mil),
            )
        }
        None => (None, None, "-".into(), "-".into()),
    };
    let base = ui.id().with("fp_canvas_hud");
    let click = hud::coords_box(ui, base, rect, x, y, !mil, conv(st.grid.mm64()) as f32, &fx, &fy, &fmt_len(st.grid, mil), "mil");
    if click.unit {
        st.mil = !st.mil;
    }
    if click.grid {
        st.grid = Nm::from_mm(hud::next_grid(&GRID_MM, st.grid.mm()) as f64);
    }
}

/// Whether the Layers pane lists layer `l` of footprint `f`. Board Shape (Mechanical 1) is always listed; the other
/// Mechanical layers only when the footprint uses them (a graphic or a text), when they are the current layer, or
/// when the user added them. The other standard layers are always listed.
pub(super) fn pane_shows(f: &FootprintDef, l: Layer, current: Layer) -> bool {
    let Layer::Mechanical(n) = l else { return true };
    n == 1 || l == current || f.layers.added.contains(&l) || f.graphics.iter().any(|g| ops::graphic_layer(g) == l) || f.texts.iter().any(|t| t.layer == l)
}

/// The layers of footprint `f` that its layer bar shows: the layers that hold a pad, a hole, a graphic or a text,
/// the paste layers of its pads, and `current` even when it is empty. Through pads and holes are on Multi-Layer.
/// The order is the order of `layer_list`; a used layer that is not in the list comes after them.
fn used_layers(f: &FootprintDef, current: Layer) -> Vec<Layer> {
    let mut used: Vec<Layer> = Vec::new();
    for p in &f.pads {
        match p.layers {
            PadLayers::Top => used.push(Layer::Top),
            PadLayers::Bottom => used.push(Layer::Bottom),
            PadLayers::Through => used.push(Layer::MultiLayer),
        }
        if p.hole.0 > 0 {
            used.push(Layer::MultiLayer);
        }
        if p.paste {
            match p.layers {
                PadLayers::Top => used.push(Layer::TopPaste),
                PadLayers::Bottom => used.push(Layer::BottomPaste),
                // through-hole pads take no paste
                PadLayers::Through => {}
            }
        }
    }
    if !f.npth.is_empty() {
        used.push(Layer::MultiLayer);
    }
    used.extend(f.graphics.iter().map(|g| g.layer()));
    used.extend(f.texts.iter().map(|t| t.layer));
    // the courtyard box is kept apart from the graphics but drawn on the top courtyard layer
    if f.courtyard[0] != f.courtyard[1] {
        used.push(Layer::CourtyardTop);
    }
    let mut out: Vec<Layer> = f.layer_list().into_iter().filter(|l| *l == current || used.contains(l)).collect();
    for l in used.into_iter().chain(std::iter::once(current)) {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

/// Tiles per row of the layer bar with `n` tiles in `room` points: one row when they fit, else two rows at most.
fn bar_cols(n: usize, room: f32) -> usize {
    let fit = ((room - 2.0 * hud::PAD + hud::GAP) / (hud::T + hud::GAP)).floor().max(1.0) as usize;
    if n <= fit {
        n.max(1)
    } else {
        n.div_ceil(2).min(fit)
    }
}

/// Escape (and a right click): a line in progress ends open (`finish_line`), another shape in progress is dropped;
/// with nothing in progress the Select tool comes back.
fn escape(st: &mut CanvasState, f: &mut FootprintDef) {
    if st.anchor.is_empty() {
        st.tool = Tool::Select;
        st.sel.clear();
    } else if st.tool == Tool::Line {
        finish_line(st, f);
    } else {
        st.anchor.clear();
    }
}

/// Ends the line in progress, open: a line per segment (two points make one line, a single point is dropped), the
/// lines selected.
fn finish_line(st: &mut CanvasState, f: &mut FootprintDef) {
    let pts = std::mem::take(&mut st.anchor);
    let placed = ops::add_line_chain(f, st.layer, &pts, false, SILK_WIDTH);
    if !placed.is_empty() {
        st.sel = placed;
    }
}

/// Makes `t` the tool, dropping a tool in progress.
fn set_tool(st: &mut CanvasState, t: Tool) {
    if st.tool != t {
        st.tool = t;
        st.anchor.clear();
        st.drag = None;
    }
}

/// Frames the footprint in the canvas, leaving room for the tool bar above and the coordinates box below.
fn fit(st: &mut CanvasState, f: &FootprintDef, rect: Rect) {
    let (mn, mx) = ops::bounds(f).unwrap_or(([-5.0, -5.0], [5.0, 5.0]));
    let to_f = |p: [f64; 2]| [p[0] as f32, p[1] as f32];
    let (z, origin) = canvas_bar::fit_view(rect, to_f(mn), to_f(mx), 1.0, (ZOOM_MIN, ZOOM_MAX));
    st.zoom = z;
    st.origin = origin;
}

/// Scales the view by `factor` keeping the point `p` where it is.
fn zoom_at(st: &mut CanvasState, p: Pos2, factor: f32) {
    let new = (st.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    let k = new / st.zoom;
    st.origin = p + (st.origin - p) * k;
    st.zoom = new;
}

/// Keyboard shortcuts of the canvas (when the pointer is over it and no field has the keyboard).
fn keys(ui: &mut egui::Ui, st: &mut CanvasState, f: &mut FootprintDef, rect: Rect, hover: Option<Pos2>) {
    // Cut is a copy and then a delete (the delete below, one undo step as Delete).
    let (copy, cut, paste) = super::edit_ui::take_clip_keys(ui);
    let copy = copy || cut;
    let all = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A));
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    let del = cut || (!ui.ctx().wants_keyboard_input() && ui.input(crate::keys::delete_pressed));
    let turn = ui.input(|i| i.key_pressed(Key::Space));
    let home = ui.input(|i| i.key_pressed(Key::Home));
    if let Some(t) = canvas_bar::hotkey(ui, "fp_canvas", &BAR, &DRAW) {
        set_tool(st, t);
    }
    if copy && !st.sel.is_empty() {
        super::edit_ui::mark_system_clipboard(ui.ctx(), None);
        st.clip = Some(ops::copy_items(f, &st.sel));
    }
    if paste {
        if let Some(clip) = st.clip.clone() {
            let at = ops::snap_pt(cam(st).pt(hover.unwrap_or(rect.center())), snap_step(st));
            st.sel = ops::paste(f, &clip, ops::sub(at, clip.at));
        }
    }
    if all {
        st.sel = all_items(f, &st.hidden);
    }
    // Escape ends what is going on and is then taken (the window around the canvas does not act on it too); with
    // nothing going on it is left to the window.
    let esc = esc && (!st.anchor.is_empty() || st.tool != Tool::Select || !st.sel.is_empty());
    if esc {
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        escape(st, f);
    }
    if st.tool == Tool::Line && ui.input(|i| i.key_pressed(Key::Enter)) {
        finish_line(st, f);
    }
    if del && !st.sel.is_empty() {
        ops::delete_items(f, &st.sel);
        st.sel.clear();
    }
    if turn && !st.sel.is_empty() && st.tool == Tool::Select && st.drag.is_none() {
        if let Some(c) = ops::centre(f, &st.sel) {
            ops::rotate_items(f, &st.sel, c);
        }
    }
    if home {
        fit(st, f, rect);
    }
}

/// Every object of the footprint whose layer is shown.
fn all_items(f: &FootprintDef, hidden: &[Layer]) -> Vec<Item> {
    let pads = (0..f.pads.len()).filter(|i| !ops::pad_hidden(&f.pads[*i], hidden)).map(Item::Pad);
    let graphics = (0..f.graphics.len())
        .filter(|i| !hidden.contains(&ops::graphic_layer(&f.graphics[*i])))
        .map(Item::Graphic);
    let texts = (0..f.texts.len()).filter(|i| !hidden.contains(&f.texts[*i].layer)).map(Item::Text);
    pads.chain((0..f.npth.len()).map(Item::Npth)).chain(graphics).chain(texts).collect()
}

/// The Select tool: press on an object to select it and move the selection, press on empty ground for a rectangle
/// selection, click to select.
#[allow(clippy::too_many_arguments)]
/// Corners closer than this (mm) to the first corner close the outline.
const OUTLINE_CLOSE_MM: f64 = 0.2;

/// The pointer while a custom pad outline is drawn: a click adds a corner (snapped to the grid), a double click, Enter
/// or a click on the first corner closes the outline (three corners at least), Esc gives it up. The outline is stored
/// in the pad's own frame (unturned, about the pad's centre) as one undo step. Returns a message when it refuses.
fn outline_pointer(ui: &egui::Ui, st: &mut CanvasState, f: &mut FootprintDef, resp: &Response, c: Cam, grid: Nm) -> Option<String> {
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        st.outline = None;
        return None;
    }
    let mut close = ui.input(|i| i.key_pressed(Key::Enter)) || resp.double_clicked_by(PointerButton::Primary);
    let o = st.outline.as_mut()?;
    if resp.clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            let q = ops::snap_pt(c.pt(p), grid);
            let on_first = o.pts.len() >= 3 && ops::mm_dist(q, o.pts[0]) <= OUTLINE_CLOSE_MM;
            if on_first {
                close = true;
            } else if o.pts.last() != Some(&q) {
                o.pts.push(q);
            }
        }
    }
    if !close {
        return None;
    }
    if o.pts.len() < 3 {
        return Some("A custom outline needs at least three corners (Esc gives it up)".into());
    }
    let o = st.outline.take()?;
    if let Some(pad) = f.pads.get_mut(o.pad) {
        let (at, turn) = (pad.pos, pad.rot_deg);
        pad.custom = o.pts.iter().map(|q| ops::to_pad_frame(at, turn, *q)).collect();
        pad.shape = PadShape::Custom;
    }
    None
}

/// The drawn outline in progress: its corners, the edges between them and the edge to the pointer.
fn draw_outline_edit(p: &Painter, c: Cam, o: &OutlineEdit, hover: Option<Pos2>) {
    let col = Color32::from_rgb(0xf2, 0xc1, 0x2e);
    let mut pts: Vec<Pos2> = o.pts.iter().map(|q| c.screen_pt(*q)).collect();
    if let Some(h) = hover {
        pts.push(h);
    }
    if pts.len() >= 2 {
        p.add(Shape::line(pts.clone(), Stroke::new(1.5_f32, col)));
    }
    for q in &o.pts {
        p.circle_filled(c.screen_pt(*q), 3.0, col);
    }
}

#[allow(clippy::too_many_arguments)]
fn select_pointer(
    st: &mut CanvasState,
    f: &mut FootprintDef,
    resp: &egui::Response,
    c: Cam,
    tol: f64,
    grid: Nm,
    shift: bool,
    hover: Option<Pos2>,
    bodies: &[Vec<[f64; 2]>],
) {
    if resp.drag_started_by(PointerButton::Primary) {
        // The object is the one under the press, not under the pointer where the drag was recognised (egui waits
        // a few points of movement first, which moved a thin object out of reach).
        if let Some(p) = resp.ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos()) {
            if let Some(d) = text_handle_drag(st, f, c, p) {
                // A press on the corner handle of the selected text sizes it.
                st.drag = Some(d);
                return;
            }
            match ops::pick(f, c.mm(p), tol, &st.hidden, bodies) {
                Some(it) => {
                    if !st.sel.contains(&it) {
                        if shift {
                            st.sel.push(it);
                        } else {
                            st.sel = vec![it];
                        }
                    }
                    st.drag = Some(Drag::Move {
                        base: Box::new(f.clone()),
                        from: ops::snap_pt(c.pt(p), grid),
                        items: st.sel.clone(),
                    });
                }
                None => {
                    if !shift {
                        st.sel.clear();
                    }
                    st.drag = Some(Drag::Box { from: p });
                }
            }
        }
    }
    if let Some(Drag::Move { base, from, items }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = hover {
                let d = ops::sub(ops::snap_pt(c.pt(p), grid), *from);
                f.clone_from(base);
                ops::move_items(f, items, d);
            }
        }
    }
    if let Some(Drag::Size { idx, drag }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let (Some(p), Some(t)) = (hover, f.texts.get_mut(*idx)) {
                let m = c.mm(p);
                t.height = Nm::from_mm_f32(drag.height_at(pos2(m[0] as f32, m[1] as f32)));
            }
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        match st.drag.take() {
            Some(Drag::Move { .. }) | Some(Drag::Size { .. }) => {}
            Some(Drag::Box { from }) => {
                if let Some(to) = hover {
                    let (a, b) = (c.mm(from), c.mm(to));
                    let mn = [a[0].min(b[0]), a[1].min(b[1])];
                    let mx = [a[0].max(b[0]), a[1].max(b[1])];
                    let got = ops::in_rect(f, mn, mx, &st.hidden);
                    if shift {
                        let add: Vec<Item> = got.into_iter().filter(|g| !st.sel.contains(g)).collect();
                        st.sel.extend(add);
                    } else {
                        st.sel = got;
                    }
                }
            }
            None => {}
        }
    }
    if resp.clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            match ops::pick(f, c.mm(p), tol, &st.hidden, bodies) {
                Some(it) => {
                    if shift {
                        if let Some(k) = st.sel.iter().position(|s| *s == it) {
                            st.sel.remove(k);
                        } else {
                            st.sel.push(it);
                        }
                    } else {
                        st.sel = vec![it];
                    }
                }
                None => {
                    if !shift {
                        st.sel.clear();
                    }
                }
            }
        }
    }
}

/// The pad a pad tool places at `at`, numbered `n`: a through-hole pad for the Pad THT tool or when the current layer
/// is Multi-Layer; otherwise an SMD pad on the bottom copper when the current layer is Bottom, else on the top copper.
fn new_pad(st: &CanvasState, n: &str, at: Pt) -> PadDef {
    if st.tool == Tool::PadTht || st.layer == Layer::MultiLayer {
        ops::tht_pad(n, at, [Nm::from_mm(THT_PAD_MM); 2], Nm::from_mm(THT_HOLE_MM))
    } else {
        let side = if st.layer == Layer::Bottom { PadLayers::Bottom } else { PadLayers::Top };
        ops::smd_pad(n, at, [Nm::from_mm(SMD_SIZE_MM[0]), Nm::from_mm(SMD_SIZE_MM[1])], side)
    }
}

/// The layer lines and arcs are drawn on: the current layer. Multi-Layer holds pads only.
fn drawing_layer(st: &CanvasState) -> Result<Layer, String> {
    if st.layer == Layer::MultiLayer {
        Err("Multi-Layer is for pads: choose a layer in the layer bar to draw lines and arcs".into())
    } else {
        Ok(st.layer)
    }
}

/// Stroke width of a new line, arc, rectangle or circle on `layer`: the width of its outline kind.
fn default_width(layer: Layer) -> Nm {
    if layer == COURTYARD || layer == Layer::CourtyardBottom {
        COURTYARD_WIDTH
    } else if layer == ASSEMBLY {
        ASSEMBLY_WIDTH
    } else {
        SILK_WIDTH
    }
}

/// A click with a placing tool at the snapped point `at`.
fn place_click(st: &mut CanvasState, f: &mut FootprintDef, at: Pt) -> Option<String> {
    if matches!(st.tool, Tool::Line | Tool::Arc | Tool::Rect | Tool::Circle) {
        if let Err(e) = drawing_layer(st) {
            return Some(e);
        }
    }
    let res: Result<Option<Item>, String> = match st.tool {
        Tool::Select => Ok(None),
        Tool::PadSmd | Tool::PadTht => {
            let n = ops::next_pad_number(f);
            let pad = new_pad(st, &n, at);
            ops::place_pad(f, pad).map(Some)
        }
        Tool::Hole => Ok(Some(ops::place_npth(f, at, HOLE_DIAMETER))),
        Tool::Line => {
            // Each click adds a corner; a click on the first point closes the line (three points at least) into a
            // closed chain of lines. Esc, Enter, a right click or a double click ends it open (`finish_line`).
            if st.anchor.len() >= 3 && st.anchor[0] == at {
                let pts = std::mem::take(&mut st.anchor);
                st.sel = ops::add_line_chain(f, st.layer, &pts, true, SILK_WIDTH);
            } else if st.anchor.last() != Some(&at) && !(st.anchor.len() == 2 && st.anchor[0] == at) {
                st.anchor.push(at);
            }
            Ok(None)
        }
        Tool::Arc => {
            match st.anchor.len() {
                0 => st.anchor = vec![at],
                1 => st.anchor.push(at),
                _ => {
                    let (c, s) = (st.anchor[0], st.anchor[1]);
                    if s != at && c != s {
                        f.graphics.push(ops::arc_through(st.layer, c, s, at, SILK_WIDTH));
                    }
                    st.anchor.clear();
                }
            }
            Ok(None)
        }
        Tool::Rect => match st.anchor.first().copied() {
            None => {
                st.anchor = vec![at];
                Ok(None)
            }
            Some(a) => {
                st.anchor.clear();
                Ok((a != at).then(|| ops::add_rectangle(f, st.layer, a, at, default_width(st.layer))))
            }
        },
        Tool::Circle => match st.anchor.first().copied() {
            None => {
                st.anchor = vec![at];
                Ok(None)
            }
            Some(c) => {
                st.anchor.clear();
                let r = Nm::from_mm(ops::mm_dist(c, at));
                Ok((r.0 > 0).then(|| ops::add_circle(f, st.layer, c, r, default_width(st.layer))))
            }
        },
        Tool::Text => {
            if st.layer == Layer::MultiLayer {
                Err("Multi-Layer is for pads: choose a layer in the layer bar to place text".into())
            } else {
                f.texts.push(FpText {
                    layer: st.layer,
                    pos: at,
                    text: "Text".into(),
                    height: Nm::from_mm(TEXT_HEIGHT_MM),
                    rot_deg: 0.0,
                    style: Some(centred_style()),
                });
                Ok(Some(Item::Text(f.texts.len() - 1)))
            }
        }
    };
    match res {
        Ok(Some(it)) => {
            st.sel = vec![it];
            None
        }
        Ok(None) => None,
        Err(e) => Some(e),
    }
}

/// Shows what a placing tool will place at the pointer: the pad or hole under it, and the line or arc in progress.
fn preview(p: &Painter, c: Cam, st: &CanvasState, hover: Option<Pos2>, grid: Nm) {
    let Some(h) = hover else { return };
    if st.tool == Tool::Select || st.drag.is_some() {
        return;
    }
    let at = ops::snap_pt(c.pt(h), grid);
    let ghost = Stroke::new(1.0_f32, Color32::from_white_alpha(140));
    p.circle_stroke(c.screen_pt(at), 4.0, ghost);
    let rubber = |a: Pt| {
        p.line_segment([c.screen_pt(a), c.screen_pt(at)], Stroke::new(1.0_f32, Color32::from_white_alpha(170)));
    };
    match st.tool {
        Tool::PadSmd | Tool::PadTht => {
            paint_pad(p, c, &new_pad(st, "", at), false, true);
        }
        Tool::Hole => {
            p.circle_stroke(c.screen_pt(at), ops::mm(HOLE_DIAMETER) as f32 / 2.0 * c.zoom, ghost);
        }
        Tool::Line => {
            // The corners so far, and the next segment to the pointer.
            for w in st.anchor.windows(2) {
                p.line_segment([c.screen_pt(w[0]), c.screen_pt(w[1])], Stroke::new(1.0_f32, Color32::from_white_alpha(170)));
            }
            if let Some(a) = st.anchor.last() {
                rubber(*a);
            }
        }
        Tool::Arc => match st.anchor.len() {
            1 => rubber(st.anchor[0]),
            2 => {
                let g = ops::arc_through(st.layer, st.anchor[0], st.anchor[1], at, SILK_WIDTH);
                paint_graphic(p, c, &g, false);
            }
            _ => {}
        },
        Tool::Rect => {
            if let Some(a) = st.anchor.first() {
                paint_graphic(
                    p,
                    c,
                    &FpGraphic::Rect {
                        layer: st.layer,
                        a: *a,
                        b: at,
                        width: default_width(st.layer),
                        r: Nm::ZERO,
                    },
                    false,
                );
            }
        }
        Tool::Circle => {
            if let Some(cc) = st.anchor.first() {
                let r = Nm::from_mm(ops::mm_dist(*cc, at));
                paint_graphic(
                    p,
                    c,
                    &FpGraphic::Circle {
                        layer: st.layer,
                        c: *cc,
                        r,
                        width: default_width(st.layer),
                    },
                    false,
                );
            }
        }
        Tool::Select | Tool::Text => {}
    }
}

/// Height of a text placed with the Text tool (mm).
const TEXT_HEIGHT_MM: f64 = 1.0;

/// The look of a text of the footprint when it has none of its own: centred on its point.
fn centred_style() -> TextStyle {
    TextStyle {
        align: TbAlign::Center,
        valign: TbVAlign::Middle,
        ..TextStyle::default()
    }
}

/// Grid dots at the grid step (thinned when they would be too close together) and nothing when the step is too small.
fn draw_grid(p: &Painter, c: Cam, grid: Nm, rect: Rect) {
    let step_px = ops::mm(grid) as f32 * c.zoom;
    if step_px <= 0.0 {
        return;
    }
    let stride = (6.0 / step_px).ceil().max(1.0);
    let step = ops::mm(grid) * stride as f64;
    let a = c.mm(rect.min);
    let b = c.mm(rect.max);
    let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
    let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
    let nx = ((x1 - x0) / step).ceil() as i64 + 2;
    let ny = ((y1 - y0) / step).ceil() as i64 + 2;
    if nx <= 0 || ny <= 0 || nx * ny > 80_000 {
        return;
    }
    let dot = Color32::from_gray(0x5a);
    let (ix0, iy0) = ((x0 / step).floor() as i64, (y0 / step).floor() as i64);
    for ix in ix0..ix0 + nx {
        for iy in iy0..iy0 + ny {
            let s = c.screen([ix as f64 * step, iy as f64 * step]);
            if rect.contains(s) {
                p.rect_filled(Rect::from_center_size(s, vec2(1.5, 1.5)), 0.0, dot);
            }
        }
    }
}

/// A length in the chosen unit, for labels.
fn fmt_len(v: Nm, mil: bool) -> String {
    if mil {
        format!("{:.1} mil", v.mm64() / 0.0254)
    } else {
        format!("{:.3} mm", v.mm64())
    }
}

/// A length edit in the chosen unit (`lo` is the smallest value, in that unit). True when it changed.
pub(super) fn len_edit(ui: &mut egui::Ui, v: &mut Nm, mil: bool, lo: f64) -> bool {
    let mut x = if mil { v.mm64() / 0.0254 } else { v.mm64() };
    let changed = ui
        .add(
            egui::DragValue::new(&mut x)
                .speed(if mil { 0.5 } else { 0.01 })
                .max_decimals(if mil { 1 } else { 3 })
                .suffix(if mil { " mil" } else { " mm" })
                .range(lo..=10_000.0),
        )
        .changed();
    if changed {
        *v = if mil { Nm::from_mm(x * 0.0254) } else { Nm::from_mm(x) };
    }
    changed
}

/// A length field of `width` points (as `len_edit`, but not squeezed to the width of its digits). True when it changed.
pub(super) fn len_field(ui: &mut egui::Ui, v: &mut Nm, mil: bool, lo: f64, width: f32) -> bool {
    let mut x = if mil { v.mm64() / 0.0254 } else { v.mm64() };
    let changed = ui
        .add_sized(
            [width, 22.0],
            egui::DragValue::new(&mut x)
                .speed(if mil { 0.5 } else { 0.01 })
                .max_decimals(if mil { 1 } else { 3 })
                .suffix(if mil { " mil" } else { " mm" })
                .range(lo..=10_000.0),
        )
        .changed();
    if changed {
        *v = if mil { Nm::from_mm(x * 0.0254) } else { Nm::from_mm(x) };
    }
    changed
}

/// The pad shapes the footprint editor offers, with their names in the list.
const SHAPES: [(&str, PadShape); 4] = [
    ("Rect", PadShape::Rect),
    ("Round", PadShape::Round),
    ("Slot", PadShape::Slot),
    ("Custom (draw outline)", PadShape::Custom),
];

/// The name of a pad's shape in the Shape box: a pad with an outline is Custom whatever its shape field says.
fn shape_label(s: PadShape, custom: bool) -> &'static str {
    if custom {
        return "Custom (draw outline)";
    }
    SHAPES.iter().find(|(_, k)| *k == s).map_or("Rect", |(n, _)| n)
}

/// The properties under the canvas: the selection's fields, applied at once; an edit becomes one undo step when the
/// pointer and the keyboard let go.
fn props(ui: &mut egui::Ui, st: &mut CanvasState, f: &mut FootprintDef, msg: &mut Option<String>) {
    let mil = st.mil;
    let first = st.sel.first().copied();
    match st.sel.len() {
        0 => {
            // Drilled pads (plated through) are counted apart from the mechanical holes (not plated).
            let drilled = f.pads.iter().filter(|p| p.hole > crate::units::Nm::ZERO).count();
            ui.weak(format!(
                "{} pads ({} drilled), {} mechanical holes, {} lines, arcs and circles. Select an object to edit its properties.",
                f.pads.len(),
                drilled,
                f.npth.len(),
                f.graphics.len()
            ));
        }
        1 => match first {
            Some(Item::Pad(i)) => pad_props(ui, f, &[i], mil, msg, &mut st.outline),
            Some(Item::Npth(i)) => {
                ui.label(ui_kit::bold_text("Hole (not plated)"));
                let (mut at, mut d) = f.npth[i];
                let before = (at, d);
                ui_kit::prop_row(ui, "Diameter", |ui| len_edit(ui, &mut d, mil, 0.0));
                ui_kit::prop_row(ui, "X", |ui| len_edit(ui, &mut at[0], mil, -10_000.0));
                ui_kit::prop_row(ui, "Y", |ui| len_edit(ui, &mut at[1], mil, -10_000.0));
                if (at, d) != before {
                    f.npth[i] = (at, d);
                }
                // Plated: the hole gets copper, so it becomes a numberless pad at the same place (a plated hole).
                let mut plated = false;
                ui_kit::prop_row(ui, "Plated", |ui| ui.checkbox(&mut plated, "Copper in the hole"));
                if plated {
                    f.npth.remove(i);
                    f.pads.push(ops::plated_hole(at, d));
                    st.sel = vec![Item::Pad(f.pads.len() - 1)];
                }
            }
            Some(Item::Model(i)) => model_item_props(ui, st, f, i, mil, msg),
            Some(Item::Graphic(i)) => graphic_props(ui, f, i, mil),
            Some(Item::Text(i)) => text_props(ui, f, i, mil),
            None => {}
        },
        n => {
            let pads: Vec<usize> = st.sel.iter().filter_map(|it| if let Item::Pad(i) = it { Some(*i) } else { None }).collect();
            let graphics = st.sel.iter().filter(|it| matches!(it, Item::Graphic(_))).count();
            if pads.len() == n {
                pad_props(ui, f, &pads, mil, msg, &mut st.outline);
            } else if graphics == n {
                graphics_layer_props(ui, f, &st.sel, n);
            } else {
                ui.weak(format!(
                    "{n} objects selected: move them with the mouse, turn them with Space, delete them with Delete."
                ));
            }
        }
    }
}

/// A 3D model picked on the 2D canvas: its rows are the model rows of the 3D view (the list, the position, the turns
/// and the scale). It stays selected while its entry in the list is.
fn model_item_props(ui: &mut egui::Ui, st: &mut CanvasState, f: &mut FootprintDef, i: usize, mil: bool, msg: &mut Option<String>) {
    let (mut sel, mut body) = (i, Some(i));
    fp3d::model_props(ui, &mut sel, &mut body, f, mil, msg);
    st.sel = if sel < f.models.len() { vec![Item::Model(sel)] } else { vec![] };
}

/// The fields of one pad (or of several: then the shared fields only, applied to all of them).
fn pad_props(ui: &mut egui::Ui, f: &mut FootprintDef, sel: &[usize], mil: bool, msg: &mut Option<String>, outline: &mut Option<OutlineEdit>) {
    let multi = sel.len() > 1;
    let first = sel[0];
    let base = f.pads[first].clone();
    let mut t = base.clone();
    ui.label(ui_kit::bold_text(if multi {
        format!("{} pads", sel.len())
    } else {
        format!("Pad {}", base.number)
    }));
    if !multi {
        ui_kit::prop_row(ui, "Number", |ui| ui.add(egui::TextEdit::singleline(&mut t.number).desired_width(120.0)));
    }
    let tht = ops::is_tht(&t);
    match ui_kit::prop_row(ui, "Type", |ui| chip_row(ui, &[("SMD", !tht), ("Through-hole", tht)])) {
        Some(0) => ops::set_tht(&mut t, false),
        Some(_) => ops::set_tht(&mut t, true),
        None => {}
    }
    if !ops::is_tht(&t) {
        let top = t.layers == PadLayers::Top;
        match ui_kit::prop_row(ui, "Layer", |ui| chip_row(ui, &[("Top", top), ("Bottom", !top)])) {
            Some(0) => t.layers = PadLayers::Top,
            Some(_) => t.layers = PadLayers::Bottom,
            None => {}
        }
    }
    let custom = !t.custom.is_empty();
    ui_kit::prop_row(ui, "Shape", |ui| {
        let cur = shape_label(t.shape, custom);
        crate::ui_kit::combo(ui, ("libdoc_fp_shape", multi), cur, crate::ui_kit::ComboW::Medium, |ui| {
            for (name, s) in SHAPES {
                let on = if s == PadShape::Custom { custom } else { !custom && t.shape == s };
                if ui.selectable_label(on, name).clicked() {
                    t.shape = s;
                    if s != PadShape::Custom {
                        t.custom.clear();
                    }
                }
            }
        });
    });
    if matches!(t.shape, PadShape::Rect | PadShape::Custom) {
        ui_kit::prop_row(ui, "Corner radius", |ui| len_edit(ui, &mut t.corner_radius, mil, 0.0));
    }
    if !multi {
        ui_kit::prop_row(ui, "Outline", |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button("Draw outline")
                    .on_hover_text("Click the corners on the canvas; double-click, Enter or the first corner closes it; Esc cancels.")
                    .clicked()
                {
                    *outline = Some(OutlineEdit { pad: first, pts: vec![] });
                }
                if custom && ui.button("Clear").clicked() {
                    t.custom.clear();
                    t.shape = PadShape::Rect;
                }
            });
        });
        if outline.as_ref().is_some_and(|o| o.pad == first) {
            ui.weak("Drawing the outline on the canvas: click the corners.");
        }
    }
    ui_kit::prop_row(ui, "Width", |ui| len_edit(ui, &mut t.size[0], mil, 0.01));
    ui_kit::prop_row(ui, "Height", |ui| len_edit(ui, &mut t.size[1], mil, 0.01));
    if !multi {
        // The anchor is the point of the pad's box that the X and Y fields name; the pad's shape does not move.
        let (mut h, mut v) = anchor_to_tb(t.anchor);
        let changed = ui_kit::prop_row(ui, "Anchor", |ui| ui_kit::anchor_grid(ui, &mut h, &mut v));
        if changed {
            t.anchor = anchor_from_tb(h, v);
        }
        let before = t.anchor_point();
        let mut ap = before;
        ui_kit::prop_row(ui, "X", |ui| len_edit(ui, &mut ap[0], mil, -10_000.0));
        ui_kit::prop_row(ui, "Y", |ui| len_edit(ui, &mut ap[1], mil, -10_000.0));
        if ap != before {
            t.set_anchor_point(ap);
        }
        ui_kit::prop_row(ui, "Rotation", |ui| {
            ui.add(egui::DragValue::new(&mut t.rot_deg).speed(1.0).range(-360.0..=360.0).suffix("°"))
        });
    }
    if ops::is_tht(&t) {
        group_title(ui, "Hole");
        ui_kit::prop_row(ui, "Hole", |ui| len_edit(ui, &mut t.hole, mil, 0.01));
        let slot = t.slot.0 > t.hole.0;
        match ui_kit::prop_row(ui, "Hole form", |ui| chip_row(ui, &[("Round", !slot), ("Slot", slot)])) {
            Some(0) => t.slot = Nm::ZERO,
            Some(_) if !slot => t.slot = Nm(t.hole.0 * 2),
            _ => {}
        }
        if slot {
            ui_kit::prop_row(ui, "Slot length", |ui| len_edit(ui, &mut t.slot, mil, 0.0));
            ui_kit::prop_row(ui, "Slot turn", |ui| {
                ui.add(egui::DragValue::new(&mut t.hole_rot_deg).speed(1.0).range(-360.0..=360.0).suffix("°"))
            });
        }
    }
    group_title(ui, "Mask and paste");
    let exposed = t.mask == PadMask::Exposed;
    match ui_kit::prop_row(ui, "Mask", |ui| chip_row(ui, &[("Exposed", exposed), ("Tented", !exposed)])) {
        Some(0) => t.mask = PadMask::Exposed,
        Some(_) => t.mask = PadMask::Tented,
        None => {}
    }
    ui_kit::prop_row(ui, "Mask expansion", |ui| len_edit(ui, &mut t.mask_expansion, mil, -10_000.0));
    ui_kit::prop_row(ui, "Paste", |ui| ui.checkbox(&mut t.paste, "Paste mask opening"));
    ui_kit::prop_row(ui, "Paste expansion", |ui| {
        let mut from_rules = t.paste_expansion.is_none();
        if ui.checkbox(&mut from_rules, "From rules").changed() {
            t.paste_expansion = if from_rules { None } else { Some(Nm::ZERO) };
        }
        if let Some(v) = t.paste_expansion.as_mut() {
            len_edit(ui, v, mil, -10_000.0);
        }
    });

    if t != base {
        if !multi {
            // The number goes through the rename rule (no empty or repeated numbers); the other fields apply now.
            let number = t.number.clone();
            t.number = base.number.clone();
            f.pads[first] = t;
            if number != base.number {
                if let Err(e) = ops::rename_pad(f, first, &number) {
                    *msg = Some(e);
                }
            }
        } else {
            for &k in sel {
                let p = &mut f.pads[k];
                p.shape = t.shape;
                p.corner_radius = t.corner_radius;
                p.size = t.size;
                p.layers = t.layers;
                p.hole = t.hole;
                p.slot = t.slot;
                p.mask_expansion = t.mask_expansion;
                p.paste = t.paste;
                p.paste_expansion = t.paste_expansion;
                // These change only when the user changed them: the first pad's values are not spread over the others.
                if t.custom != base.custom {
                    p.custom = t.custom.clone();
                }
                if t.mask != base.mask {
                    p.mask = t.mask;
                }
                if t.hole_rot_deg != base.hole_rot_deg {
                    p.hole_rot_deg = t.hole_rot_deg;
                }
            }
        }
    }
}

/// The pad anchor as the 3 x 3 grid's column and row (`ui_kit::anchor_grid`, the same widget as the text origin).
fn anchor_to_tb(a: Anchor) -> (TbAlign, TbVAlign) {
    let u = a.unit();
    let h = if u[0] < 0.0 {
        TbAlign::Left
    } else if u[0] > 0.0 {
        TbAlign::Right
    } else {
        TbAlign::Center
    };
    let v = if u[1] < 0.0 {
        TbVAlign::Top
    } else if u[1] > 0.0 {
        TbVAlign::Bottom
    } else {
        TbVAlign::Middle
    };
    (h, v)
}

/// The anchor of a grid cell (inverse of `anchor_to_tb`).
fn anchor_from_tb(h: TbAlign, v: TbVAlign) -> Anchor {
    let col = match h {
        TbAlign::Left => 0,
        TbAlign::Center => 1,
        TbAlign::Right => 2,
    };
    let row = match v {
        TbVAlign::Top => 0,
        TbVAlign::Middle => 1,
        TbVAlign::Bottom => 2,
    };
    Anchor::from_cell(col, row)
}

/// A row of chips that wraps onto the next line when the panel is narrow. Returns the index of the chip clicked.
fn chip_row(ui: &mut egui::Ui, items: &[(&str, bool)]) -> Option<usize> {
    let mut hit = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, (label, on)) in items.iter().enumerate() {
            if ui_kit::chip(ui, label, *on).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

/// The title of a group of rows in the Properties panel ("Hole", "Mask and paste").
fn group_title(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.separator();
    ui.label(ui_kit::bold_text(title));
    ui.add_space(2.0);
}

/// The layers a line, arc or circle can be on: the layer bar without Multi-Layer (pads only). A layer that is not in
/// the bar (imported with another name) stays in the menu as it is.
fn graphic_layer_choices(f: &FootprintDef, current: Layer) -> Vec<Layer> {
    let mut out: Vec<Layer> = f.layer_list().into_iter().filter(|l| *l != Layer::MultiLayer).collect();
    if !out.contains(&current) {
        out.insert(0, current);
    }
    out
}

/// The Layer menu of a line, arc, circle, rectangle or text; `salt` keeps the menus of different objects apart. The
/// menu lists the layers of footprint `f`, under the names given to them.
fn layer_menu(ui: &mut egui::Ui, salt: impl std::hash::Hash, f: &FootprintDef, layer: &mut Layer) {
    ui_kit::prop_row(ui, "Layer", |ui| layer_field(ui, salt, f, layer));
}

/// The Layer box of `layer_menu` without its row (the text editor's Layer row holds it).
fn layer_field(ui: &mut egui::Ui, salt: impl std::hash::Hash, f: &FootprintDef, layer: &mut Layer) {
    {
        let out = crate::ui_kit::combo(ui, ("libdoc_fp_layer", salt), "", crate::ui_kit::ComboW::Medium, |ui| {
            for l in graphic_layer_choices(f, *layer) {
                if layer_swatch_label(ui, default_color(l), &f.layer_name(l), *layer == l).clicked() {
                    *layer = l;
                }
            }
        });
        // The closed box shows the current layer the same way: its swatch, then its name, over the box's empty text.
        let rect = out.response.rect;
        let font = egui::TextStyle::Button.resolve(ui.style());
        let ink = ui.style().interact(&out.response).text_color();
        let cy = rect.center().y;
        let x = rect.left() + ui.spacing().button_padding.x;
        let p = ui.painter_at(rect);
        ui_kit::paint_swatch(
            &p,
            Rect::from_center_size(pos2(x + LAYER_SWATCH / 2.0, cy), vec2(LAYER_SWATCH, LAYER_SWATCH)),
            default_color(*layer),
            false,
        );
        p.text(
            pos2(x + LAYER_SWATCH + LAYER_SWATCH_GAP, cy),
            Align2::LEFT_CENTER,
            f.layer_name(*layer),
            font,
            ink,
        );
    }
}

/// Side of the colour square in front of a layer's name in the Layer menus, in points.
const LAYER_SWATCH: f32 = 10.0;
/// Gap between the colour square and the name of a layer, in points.
const LAYER_SWATCH_GAP: f32 = 6.0;

/// One entry of a Layer menu: a small rounded square in the layer's colour, then the layer's name, selectable
/// as a plain label. The closed Layer box paints the same square and name, so every Layer menu looks the same.
fn layer_swatch_label(ui: &mut egui::Ui, colour: Color32, name: &str, selected: bool) -> egui::Response {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let pad = ui.spacing().button_padding;
    let h = ui.fonts(|f| f.row_height(&font)).max(LAYER_SWATCH) + 2.0 * pad.y;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact_selectable(&resp, selected);
        if selected || resp.hovered() {
            ui.painter()
                .rect_filled(rect.expand(visuals.expansion), visuals.corner_radius, visuals.weak_bg_fill);
        }
        let cy = rect.center().y;
        let x = rect.left() + pad.x;
        ui_kit::paint_swatch(
            ui.painter(),
            Rect::from_center_size(pos2(x + LAYER_SWATCH / 2.0, cy), vec2(LAYER_SWATCH, LAYER_SWATCH)),
            colour,
            false,
        );
        ui.painter().text(
            pos2(x + LAYER_SWATCH + LAYER_SWATCH_GAP, cy),
            Align2::LEFT_CENTER,
            name,
            font,
            visuals.text_color(),
        );
    }
    resp
}

/// The Layer menu for several lines, arcs and circles at once: the chosen layer goes to all of them.
fn graphics_layer_props(ui: &mut egui::Ui, f: &mut FootprintDef, sel: &[Item], n: usize) {
    ui.label(ui_kit::bold_text(format!("{n} lines, arcs and circles")));
    let first = sel.iter().find_map(|it| {
        if let Item::Graphic(i) = it {
            f.graphics.get(*i).map(ops::graphic_layer)
        } else {
            None
        }
    });
    let Some(mut current) = first else { return };
    let before = current;
    layer_menu(ui, "many", f, &mut current);
    if current != before {
        ops::set_layer(f, sel, current);
    }
}

/// The fields of one text, the board's text rows: its text (`.Designator` and `.Value` stand for the part's),
/// layer, font, style, height, colour, 3 x 3 anchor, turn and place.
fn text_props(ui: &mut egui::Ui, f: &mut FootprintDef, i: usize, mil: bool) {
    let base = f.texts[i].clone();
    let mut t = base.clone();
    ui.label(ui_kit::bold_text("Text"));
    let mut h = t.height.mm();
    let mut layer = t.layer;
    let mut layer_row = |ui: &mut egui::Ui| {
        let before = layer;
        layer_field(ui, ("text", i), f, &mut layer);
        layer != before
    };
    let pos = &mut t.pos;
    let mut xy = |ui: &mut egui::Ui| len_edit(ui, &mut pos[0], mil, -10_000.0) | len_edit(ui, &mut pos[1], mil, -10_000.0);
    // A footprint text without a style is centred on its point.
    crate::canvas::text_style_ui::TextEditor::new(
        ("fp_text", i),
        &mut t.style,
        (TbAlign::Center, TbVAlign::Middle),
        crate::canvas::text_style_ui::HeightUnit::board(!mil),
    )
    .text(crate::canvas::text_style_ui::TextSrc::Line(&mut t.text))
    .layer(&mut layer_row)
    .height(crate::canvas::text_style_ui::HeightSrc::Value(&mut h))
    .rotation(crate::canvas::text_style_ui::RotSrc::Free(&mut t.rot_deg))
    .xy(&mut xy)
    .show(ui);
    match t.kind() {
        FpTextKind::Designator => ui.weak("The designator of the part. Its position and look are the default of the board's designator."),
        FpTextKind::Value => ui.weak("The value of the part (its comment) on the board."),
        FpTextKind::Free => ui.weak("Type .Designator or .Value to show the part's designator or value."),
    };
    t.layer = layer;
    if (h - base.height.mm()).abs() > 1e-6 {
        t.height = Nm::from_mm_f32(h);
    }
    if t != base {
        f.texts[i] = t;
    }
}

/// The fields of one line, arc or circle.
fn graphic_props(ui: &mut egui::Ui, f: &mut FootprintDef, i: usize, mil: bool) {
    let base = f.graphics[i].clone();
    let mut g = base.clone();
    let layer_row = |ui: &mut egui::Ui, layer: &mut Layer| layer_menu(ui, i, f, layer);
    match &mut g {
        FpGraphic::Line { layer, a, b, width } => {
            ui.label(ui_kit::bold_text("Line"));
            layer_row(ui, layer);
            ui_kit::prop_row(ui, "Width", |ui| len_edit(ui, width, mil, 0.0));
            ui_kit::prop_row(ui, "Start X", |ui| len_edit(ui, &mut a[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "Start Y", |ui| len_edit(ui, &mut a[1], mil, -10_000.0));
            ui_kit::prop_row(ui, "End X", |ui| len_edit(ui, &mut b[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "End Y", |ui| len_edit(ui, &mut b[1], mil, -10_000.0));
        }
        FpGraphic::Circle { layer, c, r, width } => {
            ui.label(ui_kit::bold_text("Circle"));
            layer_row(ui, layer);
            ui_kit::prop_row(ui, "Width", |ui| len_edit(ui, width, mil, 0.0));
            ui_kit::prop_row(ui, "Centre X", |ui| len_edit(ui, &mut c[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "Centre Y", |ui| len_edit(ui, &mut c[1], mil, -10_000.0));
            ui_kit::prop_row(ui, "Radius", |ui| len_edit(ui, r, mil, 0.0));
        }
        FpGraphic::Rect { layer, a, b, width, r } => {
            ui.label(ui_kit::bold_text("Rectangle"));
            layer_row(ui, layer);
            ui_kit::prop_row(ui, "Width", |ui| len_edit(ui, width, mil, 0.0));
            ui_kit::prop_row(ui, "Corner radius", |ui| len_edit(ui, r, mil, 0.0));
            ui_kit::prop_row(ui, "Corner 1 X", |ui| len_edit(ui, &mut a[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "Corner 1 Y", |ui| len_edit(ui, &mut a[1], mil, -10_000.0));
            ui_kit::prop_row(ui, "Corner 2 X", |ui| len_edit(ui, &mut b[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "Corner 2 Y", |ui| len_edit(ui, &mut b[1], mil, -10_000.0));
            let (w, h) = ((b[0].0 - a[0].0).abs(), (b[1].0 - a[1].0).abs());
            ui.weak(format!("Size {} x {}", fmt_len(Nm(w), mil), fmt_len(Nm(h), mil)));
        }
        FpGraphic::Arc {
            layer,
            c,
            r,
            start_deg,
            end_deg,
            width,
        } => {
            ui.label(ui_kit::bold_text("Arc"));
            layer_row(ui, layer);
            ui_kit::prop_row(ui, "Width", |ui| len_edit(ui, width, mil, 0.0));
            ui_kit::prop_row(ui, "Centre X", |ui| len_edit(ui, &mut c[0], mil, -10_000.0));
            ui_kit::prop_row(ui, "Centre Y", |ui| len_edit(ui, &mut c[1], mil, -10_000.0));
            ui_kit::prop_row(ui, "Radius", |ui| len_edit(ui, r, mil, 0.0));
            ui_kit::prop_row(ui, "Start angle", |ui| ui.add(egui::DragValue::new(start_deg).speed(1.0).suffix("°")));
            ui_kit::prop_row(ui, "End angle", |ui| ui.add(egui::DragValue::new(end_deg).speed(1.0).suffix("°")));
        }
    }
    if g != base {
        f.graphics[i] = g;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pad_shape_list_is_rect_round_slot_and_custom_only() {
        let names: Vec<&str> = SHAPES.iter().map(|(n, _)| *n).collect();
        assert_eq!(names.len(), 4);
        assert!(names
            .iter()
            .all(|n| !n.contains("Triangle") && !n.contains("Star") && !n.contains("Oval") && !n.contains("Round Rect")));
        let kinds: Vec<PadShape> = SHAPES.iter().map(|(_, k)| *k).collect();
        assert_eq!(kinds, vec![PadShape::Rect, PadShape::Round, PadShape::Slot, PadShape::Custom]);
        assert_eq!(shape_label(PadShape::Rect, false), "Rect");
        assert_eq!(shape_label(PadShape::Rect, true), "Custom (draw outline)", "an outline makes the pad custom");
    }

    #[test]
    fn the_anchor_grid_cells_and_the_text_grid_agree() {
        for a in Anchor::ALL {
            let (h, v) = anchor_to_tb(a);
            assert_eq!(anchor_from_tb(h, v), a, "{a:?}");
        }
        assert_eq!(anchor_to_tb(Anchor::TopRight), (TbAlign::Right, TbVAlign::Top));
        assert_eq!(anchor_to_tb(Anchor::Centre), (TbAlign::Center, TbVAlign::Middle));
    }
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn camera_maps_both_ways() {
        let c = Cam {
            origin: pos2(100.0, 50.0),
            zoom: 20.0,
        };
        let s = c.screen([1.0, -2.0]);
        assert!((s.x - 120.0).abs() < 1e-4 && (s.y - 10.0).abs() < 1e-4);
        let m = c.mm(s);
        assert!((m[0] - 1.0).abs() < 1e-6 && (m[1] + 2.0).abs() < 1e-6);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut st = CanvasState {
            origin: pos2(0.0, 0.0),
            zoom: 10.0,
            ..CanvasState::default()
        };
        let p = pos2(50.0, 30.0);
        let before = cam(&st).mm(p);
        zoom_at(&mut st, p, 2.0);
        let after = cam(&st).mm(p);
        assert!((before[0] - after[0]).abs() < 1e-6 && (before[1] - after[1]).abs() < 1e-6);
        assert!((st.zoom - 20.0).abs() < 1e-4);
    }

    #[test]
    fn grid_names_follow_the_unit() {
        assert_eq!(fmt_len(Nm::from_mm(0.254), true), "10.0 mil");
        assert_eq!(fmt_len(Nm::from_mm(1.27), false), "1.270 mm");
    }

    #[test]
    fn fit_puts_the_footprint_centre_in_the_canvas_centre() {
        let mut d = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        ops::place_pad(&mut d, ops::smd_pad("1", ops::pt_at(-2.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top)).unwrap();
        ops::place_pad(&mut d, ops::smd_pad("2", ops::pt_at(2.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top)).unwrap();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
        let mut st = CanvasState::default();
        fit(&mut st, &d, rect);
        assert!(st.zoom > ZOOM_MIN);
        let c = cam(&st);
        assert!(c.screen([0.0, 0.0]).distance(rect.center()) < 1e-3);
        assert!(rect.contains(c.screen([-2.0, 0.0])) && rect.contains(c.screen([2.0, 0.0])));
    }

    /// Clicks two points with the line tool and ends the line (Esc), the way the pointer does.
    fn draw_line(st: &mut CanvasState, f: &mut FootprintDef) -> Option<String> {
        assert!(place_click(st, f, ops::pt_at(0.0, 0.0)).is_none());
        let msg = place_click(st, f, ops::pt_at(1.0, 0.0));
        escape(st, f);
        msg
    }

    #[test]
    fn a_line_is_created_on_the_current_layer() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut st = CanvasState {
            tool: Tool::Line,
            layer: Layer::Top,
            ..CanvasState::default()
        };
        assert!(draw_line(&mut st, &mut f).is_none());
        assert_eq!(f.graphics.len(), 1);
        assert_eq!(ops::graphic_layer(&f.graphics[0]), Layer::Top, "a copper line on the top copper");
        // An arc takes the current layer too.
        st.layer = Layer::BoardCutout;
        st.tool = Tool::Arc;
        for at in [ops::pt_at(0.0, 0.0), ops::pt_at(1.0, 0.0), ops::pt_at(0.0, 1.0)] {
            place_click(&mut st, &mut f, at);
        }
        assert_eq!(f.graphics.len(), 2);
        assert_eq!(ops::graphic_layer(&f.graphics[1]), Layer::BoardCutout);
    }

    #[test]
    fn lines_are_refused_on_the_multi_layer() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut st = CanvasState {
            tool: Tool::Line,
            layer: Layer::MultiLayer,
            ..CanvasState::default()
        };
        let msg = place_click(&mut st, &mut f, ops::pt_at(0.0, 0.0));
        assert!(msg.is_some_and(|m| m.contains("Multi-Layer")));
        assert!(f.graphics.is_empty());
    }

    #[test]
    fn pads_follow_the_current_layer() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut st = CanvasState {
            tool: Tool::PadSmd,
            layer: Layer::Bottom,
            ..CanvasState::default()
        };
        place_click(&mut st, &mut f, ops::pt_at(0.0, 0.0));
        st.layer = Layer::MultiLayer;
        place_click(&mut st, &mut f, ops::pt_at(2.0, 0.0));
        st.layer = Layer::TopOverlay;
        place_click(&mut st, &mut f, ops::pt_at(4.0, 0.0));
        assert_eq!(
            f.pads.iter().map(|p| p.layers).collect::<Vec<_>>(),
            [PadLayers::Bottom, PadLayers::Through, PadLayers::Top]
        );
    }

    #[test]
    fn select_all_skips_hidden_layers() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        ops::add_line(&mut f, Layer::TopOverlay, ops::pt_at(0.0, 0.0), ops::pt_at(1.0, 0.0), SILK_WIDTH);
        ops::add_line(&mut f, Layer::BoardCutout, ops::pt_at(0.0, 1.0), ops::pt_at(1.0, 1.0), SILK_WIDTH);
        assert_eq!(all_items(&f, &[]).len(), 2);
        assert_eq!(all_items(&f, &[Layer::BoardCutout]), vec![Item::Graphic(0)]);
    }

    #[test]
    fn the_text_tool_places_text_on_the_current_layer() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut st = CanvasState {
            tool: Tool::Text,
            layer: Layer::BottomOverlay,
            ..CanvasState::default()
        };
        assert!(place_click(&mut st, &mut f, ops::pt_at(1.0, 2.0)).is_none());
        assert_eq!(f.texts.len(), 1);
        assert_eq!(f.texts[0].layer, Layer::BottomOverlay);
        assert_eq!(f.texts[0].pos, ops::pt_at(1.0, 2.0));
        assert_eq!(st.sel, vec![Item::Text(0)], "the new text is selected, ready to be edited");
        assert_eq!(f.texts.len(), 1);
    }

    #[test]
    fn multi_layer_takes_no_text() {
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut st = CanvasState {
            tool: Tool::Text,
            layer: Layer::MultiLayer,
            ..CanvasState::default()
        };
        assert!(place_click(&mut st, &mut f, ops::pt_at(0.0, 0.0)).is_some());
        assert!(f.texts.is_empty());
    }

    #[test]
    fn the_3d_view_is_the_same_camera_as_the_board() {
        let v = View3d::default();
        assert_eq!(v.cam, crate::view3d::Camera::default());
        assert!(!v.fitted);
    }

    fn bare() -> FootprintDef {
        FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        }
    }

    #[test]
    fn an_smd_top_footprint_shows_top_and_its_paste_and_used_overlay_only() {
        let mut f = bare();
        f.pads.push(ops::smd_pad("1", ops::pt_at(0.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Top));
        assert_eq!(used_layers(&f, Layer::Top), vec![Layer::Top, Layer::TopPaste]);
        f.texts.push(FpText {
            layer: Layer::TopOverlay,
            pos: ops::pt_at(0.0, 0.0),
            text: "X".into(),
            height: Nm::from_mm(1.0),
            rot_deg: 0.0,
            style: None,
        });
        assert_eq!(used_layers(&f, Layer::Top), vec![Layer::Top, Layer::TopPaste, Layer::TopOverlay]);
    }

    #[test]
    fn a_tht_footprint_is_on_multi_layer_and_its_holes_too() {
        let mut f = bare();
        f.pads.push(ops::tht_pad("1", ops::pt_at(0.0, 0.0), [Nm::from_mm(1.7); 2], Nm::from_mm(1.0)));
        assert_eq!(used_layers(&f, Layer::Top), vec![Layer::Top, Layer::MultiLayer]);
        let mut h = bare();
        h.npth.push((ops::pt_at(0.0, 0.0), Nm::from_mm(2.0)));
        assert_eq!(used_layers(&h, Layer::Top), vec![Layer::Top, Layer::MultiLayer]);
    }

    #[test]
    fn the_current_layer_is_shown_even_when_empty_and_the_order_is_the_standard_one() {
        let mut f = bare();
        f.graphics.push(FpGraphic::Line {
            layer: Layer::Mechanical(13),
            a: ops::pt_at(0.0, 0.0),
            b: ops::pt_at(1.0, 0.0),
            width: Nm::from_mm(0.1),
        });
        f.pads.push(ops::smd_pad("1", ops::pt_at(0.0, 0.0), [Nm::from_mm(1.0); 2], PadLayers::Bottom));
        // Empty current layer (keep-out) comes in its standard place, between the used ones.
        assert_eq!(
            used_layers(&f, Layer::KeepOut),
            vec![Layer::Bottom, Layer::BottomPaste, Layer::KeepOut, Layer::Mechanical(13)]
        );
        // Mechanical 13 used, current Top: Top first, the standard order kept.
        assert_eq!(
            used_layers(&f, Layer::Top),
            vec![Layer::Top, Layer::Bottom, Layer::BottomPaste, Layer::Mechanical(13)]
        );
        // the Layers pane: Board Shape always, unused extra Mechanical layers not, the current one and added ones yes
        assert!(pane_shows(&f, Layer::Mechanical(1), Layer::Top));
        assert!(pane_shows(&f, Layer::Mechanical(13), Layer::Top));
        assert!(!pane_shows(&f, Layer::Mechanical(7), Layer::Top));
        assert!(pane_shows(&f, Layer::Mechanical(7), Layer::Mechanical(7)));
        f.layers.added.push(Layer::Mechanical(9));
        assert!(pane_shows(&f, Layer::Mechanical(9), Layer::Top));
        assert!(pane_shows(&f, Layer::Top, Layer::Top));
    }

    #[test]
    fn an_empty_footprint_shows_only_the_current_layer() {
        assert_eq!(used_layers(&bare(), Layer::TopOverlay), vec![Layer::TopOverlay]);
    }

    #[test]
    fn the_bar_is_one_row_when_it_fits_and_two_rows_at_most_otherwise() {
        let one_tile = hud::T + hud::GAP;
        // Room for exactly 5 tiles in one row.
        let room = 5.0 * one_tile - hud::GAP + 2.0 * hud::PAD;
        assert_eq!(bar_cols(5, room), 5);
        assert_eq!(bar_cols(1, room), 1);
        // 9 tiles do not fit: two rows of 5.
        assert_eq!(bar_cols(9, room), 5);
        // A very narrow bar still takes at least one tile per row.
        assert_eq!(bar_cols(4, 0.0), 1);
    }

    // ---- the pointer and the keys, driven through egui ----

    const KEY: &str = "fp_canvas_pointer_test";

    fn state_id() -> egui::Id {
        egui::Id::new(("libdoc_fp_canvas", KEY))
    }

    fn with_st<R>(ctx: &egui::Context, f: impl FnOnce(&mut CanvasState) -> R) -> R {
        let mut st = ctx.data_mut(|d| d.remove_temp::<CanvasState>(state_id())).unwrap_or_default();
        let r = f(&mut st);
        ctx.data_mut(|d| d.insert_temp(state_id(), st));
        r
    }

    fn step(ctx: &egui::Context, f: &mut FootprintDef, events: Vec<egui::Event>, t: &mut f64) {
        *t += 0.02;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            time: Some(*t),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, KEY, f);
            });
        });
    }

    /// A canvas of an empty footprint drawn a few frames (so it is fitted), on the top overlay.
    fn rig() -> (egui::Context, FootprintDef, f64) {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut f = FootprintDef {
            layers: Default::default(),
            name: "T".into(),
            ..FootprintDef::default()
        };
        let mut t = 0.0;
        for _ in 0..3 {
            step(&ctx, &mut f, vec![], &mut t);
        }
        (ctx, f, t)
    }

    fn at(ctx: &egui::Context, x: f64, y: f64) -> Pos2 {
        with_st(ctx, |st| cam(st).screen_pt(ops::pt_at(x, y)))
    }

    fn button(p: Pos2, b: PointerButton, down: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: b,
            pressed: down,
            modifiers: Modifiers::NONE,
        }
    }

    /// A click of `b` at (x, y) mm; `pause` waits first, so it is not the second click of a double click.
    fn click_b(ctx: &egui::Context, f: &mut FootprintDef, x: f64, y: f64, b: PointerButton, pause: bool, t: &mut f64) {
        if pause {
            *t += 1.0;
        }
        let p = at(ctx, x, y);
        step(ctx, f, vec![egui::Event::PointerMoved(p)], t);
        step(ctx, f, vec![button(p, b, true)], t);
        step(ctx, f, vec![button(p, b, false)], t);
        step(ctx, f, vec![], t);
    }

    fn click(ctx: &egui::Context, f: &mut FootprintDef, x: f64, y: f64, t: &mut f64) {
        click_b(ctx, f, x, y, PointerButton::Primary, true, t);
    }

    fn key(k: Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn lines(f: &FootprintDef) -> Vec<(Pt, Pt)> {
        f.graphics
            .iter()
            .filter_map(|g| if let FpGraphic::Line { a, b, .. } = g { Some((*a, *b)) } else { None })
            .collect()
    }

    #[test]
    fn two_clicks_and_escape_make_one_line_and_a_second_escape_ends_the_tool() {
        let (ctx, mut f, mut t) = rig();
        with_st(&ctx, |st| st.tool = Tool::Line);
        click(&ctx, &mut f, 0.0, 0.0, &mut t);
        click(&ctx, &mut f, 2.0, 0.0, &mut t);
        assert!(f.graphics.is_empty(), "the line goes on after its second click");
        step(&ctx, &mut f, vec![egui::Event::PointerMoved(at(&ctx, 1.0, 1.0)), key(Key::Escape)], &mut t);
        assert_eq!(lines(&f), vec![(ops::pt_at(0.0, 0.0), ops::pt_at(2.0, 0.0))]);
        assert!(with_st(&ctx, |st| st.tool == Tool::Line && st.anchor.is_empty()));
        step(&ctx, &mut f, vec![key(Key::Escape)], &mut t);
        assert!(with_st(&ctx, |st| st.tool == Tool::Select));
    }

    #[test]
    fn a_click_on_the_first_point_closes_the_line_into_a_chain_of_lines() {
        let (ctx, mut f, mut t) = rig();
        with_st(&ctx, |st| st.tool = Tool::Line);
        for (x, y) in [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 0.0)] {
            click(&ctx, &mut f, x, y, &mut t);
        }
        let p = |x, y| ops::pt_at(x, y);
        assert_eq!(
            lines(&f),
            vec![(p(0.0, 0.0), p(2.0, 0.0)), (p(2.0, 0.0), p(2.0, 2.0)), (p(2.0, 2.0), p(0.0, 0.0))]
        );
        assert_eq!(with_st(&ctx, |st| st.sel.len()), 3, "the closed line is selected");
    }

    #[test]
    fn a_double_click_or_a_right_click_ends_the_line_open() {
        let (ctx, mut f, mut t) = rig();
        with_st(&ctx, |st| st.tool = Tool::Line);
        click(&ctx, &mut f, 0.0, 0.0, &mut t);
        click(&ctx, &mut f, 2.0, 0.0, &mut t);
        click(&ctx, &mut f, 2.0, 2.0, &mut t);
        click_b(&ctx, &mut f, 2.0, 2.0, PointerButton::Primary, false, &mut t);
        assert_eq!(lines(&f).len(), 2, "two segments, no repeated point");
        assert!(with_st(&ctx, |st| st.anchor.is_empty()));
        click(&ctx, &mut f, -2.0, -2.0, &mut t);
        click(&ctx, &mut f, 0.0, -2.0, &mut t);
        click_b(&ctx, &mut f, 1.0, -2.0, PointerButton::Secondary, true, &mut t);
        assert_eq!(lines(&f).len(), 3);
        assert_eq!(lines(&f)[2], (ops::pt_at(-2.0, -2.0), ops::pt_at(0.0, -2.0)));
    }

    #[test]
    fn the_drawing_keys_pick_the_tools_and_the_curves_are_greyed() {
        let (ctx, mut f, mut t) = rig();
        let p = at(&ctx, 0.0, 0.0);
        for (k, tool) in [
            (Key::L, Tool::Line),
            (Key::R, Tool::Rect),
            (Key::A, Tool::Arc),
            (Key::O, Tool::Circle),
            (Key::C, Tool::Circle),
        ] {
            step(&ctx, &mut f, vec![egui::Event::PointerMoved(p), key(k)], &mut t);
            assert_eq!(with_st(&ctx, |st| st.tool), tool, "{k:?}");
        }
        let tools: Vec<Option<Tool>> = crate::app::draw_cmds::ALL.iter().map(|c| draw_tool(*c)).collect();
        assert_eq!(
            tools,
            [Some(Tool::Line), Some(Tool::Rect), Some(Tool::Arc), None, Some(Tool::Circle), None, None, None]
        );
    }

    #[test]
    fn a_rectangle_with_a_corner_radius_is_moved_and_its_outputs_have_round_corners() {
        let (ctx, mut f, mut t) = rig();
        with_st(&ctx, |st| st.tool = Tool::Rect);
        click(&ctx, &mut f, -2.0, -1.0, &mut t);
        click(&ctx, &mut f, 2.0, 1.0, &mut t);
        assert_eq!(f.graphics.len(), 1);
        if let FpGraphic::Rect { r, .. } = &mut f.graphics[0] {
            *r = Nm::from_mm(0.5);
        }
        // Each corner is a quarter arc of the radius, joined by the straight parts of the sides.
        let prims = f.graphics[0].primitives();
        let arcs = prims
            .iter()
            .filter(|g| matches!(g, FpGraphic::Arc { r, start_deg, end_deg, .. } if *r == Nm::from_mm(0.5) && end_deg - start_deg == 90.0))
            .count();
        assert_eq!((arcs, prims.len()), (4, 8));
        // Selected on a side and dragged: the rectangle moves with its radius.
        with_st(&ctx, |st| st.tool = Tool::Select);
        click(&ctx, &mut f, 0.0, 1.0, &mut t);
        assert_eq!(with_st(&ctx, |st| st.sel.clone()), vec![Item::Graphic(0)]);
        let (pa, pb) = (at(&ctx, 0.0, 1.0), at(&ctx, 1.0, 1.0));
        step(&ctx, &mut f, vec![egui::Event::PointerMoved(pa)], &mut t);
        step(&ctx, &mut f, vec![button(pa, PointerButton::Primary, true)], &mut t);
        for k in 1..=6 {
            step(&ctx, &mut f, vec![egui::Event::PointerMoved(pa + (pb - pa) * (k as f32 / 6.0))], &mut t);
        }
        step(&ctx, &mut f, vec![button(pb, PointerButton::Primary, false)], &mut t);
        assert!(
            matches!(&f.graphics[0], FpGraphic::Rect { a, r, .. } if *a == ops::pt_at(-1.0, -1.0) && *r == Nm::from_mm(0.5)),
            "{:?}",
            f.graphics[0]
        );
    }
}
