//! The canvas of the Symbols document: the symbol drawn on the schematic's paper colours, in U (1 U = one grid square,
//! the grid is dimensionless), with nothing around it (no sheet, no title block). Tools place pins, lines, polylines,
//! rectangles, circles, arcs, polygons and texts; the selection is moved (pins on whole U, shapes on the shape grid
//! chosen in the status box), turned, deleted, copied and pasted. The properties of the selection are in the
//! Properties panel (`props`), not on the canvas. The edits are in `sym_canvas_tools.rs`; the view, selection, drag
//! and selection are kept in the UI memory, one set per symbol; the undo steps are the library document's (`view_lib_docs`).

use super::canvas_bar::{self, BarTool, DrawGroup};
use super::draw_cmds::DrawCmd;
use super::sym_canvas_tools::{self as ops, Clip, Item, Measure, UNIT};
use super::toolbar;
use crate::canvas::hud::{self, GAP, MARGIN, PAD, T};
use crate::lib_edit;
use crate::lod;
use crate::model::{
    legacy_align as legacy_text_align, part_letter, text_anchor, FillMode, PinType, PowerStyle, Sheet, SymGraphic, SymStroke, SymStyle, SymbolDef, TextAlign,
    TextStyle,
};
use crate::sheet::draw::{draw_symbol, Ink, SchColors};
use crate::sheet::props_multi::shared_look;
use crate::sheet::text_style;
use crate::sheet::View;
use crate::ui_kit::mixed::{common, xy_row, MixedCheck, MixedChoice, MixedF32, MIXED};
use crate::ui_kit::{self, pal};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Key, Modifiers, Painter, PointerButton, Pos2, Rect, Sense, Stroke};

/// Smallest height of the canvas, in points (it takes the rest of the column).
const MIN_CANVAS_H: f32 = 260.0;
/// Pointer distance (points) within which a click or drag hits an object.
const HIT_PX: f32 = 6.0;
/// Space (points) between an object's outline and its selection outline, beyond half the line width.
const SEL_MARGIN_PX: f32 = 3.0;
/// Zoom limits, in points per U.
const ZOOM_MIN: f32 = 6.0;
const ZOOM_MAX: f32 = 2000.0;
/// The grid steps of shapes (U), smallest first (the coordinates box cycles them); pins always snap to whole U.
pub const SHAPE_GRIDS: [f32; 3] = [0.1, 0.5, 1.0];
/// Electrical types offered in the Properties panel, in the order of the drop-down.
pub const PIN_TYPES: [PinType; 8] = [
    PinType::Input,
    PinType::Output,
    PinType::Bidirectional,
    PinType::Passive,
    PinType::Power,
    PinType::OpenCollector,
    PinType::OpenEmitter,
    PinType::HiZ,
];
/// Pin directions, as the drop-down names them (0 = +x, 1 = +y, 2 = -x, 3 = -y).
pub const PIN_DIRS: [&str; 4] = ["Right (0°)", "Down (90°)", "Left (180°)", "Up (270°)"];

/// The tools of the canvas. The drawing tools are the commands of `draw_cmds` (`draw_tool`): Line is a polyline,
/// closed into a polygon by a click on its first point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Pin,
    Line,
    Rect,
    Circle,
    Arc,
    EllArc,
    Ellipse,
    Bezier,
    Text,
}

/// The tools of the tool bar besides the drawing group, in order: the schematic's icons and tile style, and the
/// letter keys below.
const BAR: [BarTool<Tool>; 3] = [
    BarTool {
        tool: Some(Tool::Select),
        name: "Select",
        hotkey: Some((Key::S, false)),
        paint: canvas_bar::icon_select,
    },
    BarTool {
        tool: Some(Tool::Pin),
        name: "Pin",
        hotkey: Some((Key::P, false)),
        paint: canvas_bar::icon_pin,
    },
    BarTool {
        tool: Some(Tool::Text),
        name: "Text",
        hotkey: Some((Key::T, false)),
        paint: canvas_bar::icon_text,
    },
];

/// The tool of each drawing command (`draw_cmds::ALL`); a picture is not built in symbols.
fn draw_tool(c: DrawCmd) -> Option<Tool> {
    Some(match c {
        DrawCmd::Line => Tool::Line,
        DrawCmd::Rect => Tool::Rect,
        DrawCmd::Arc => Tool::Arc,
        DrawCmd::EllArc => Tool::EllArc,
        DrawCmd::Circle => Tool::Circle,
        DrawCmd::Ellipse => Tool::Ellipse,
        DrawCmd::Bezier => Tool::Bezier,
        DrawCmd::Image => return None,
    })
}

/// The drawing group of the bar, after Select and Pin, with its letter keys.
const DRAW: DrawGroup<Tool> = DrawGroup {
    at: 2,
    tool: draw_tool,
    keys: &[
        (DrawCmd::Line, Key::L, false),
        (DrawCmd::Rect, Key::R, false),
        (DrawCmd::Arc, Key::A, false),
        (DrawCmd::Circle, Key::C, false),
        (DrawCmd::Circle, Key::O, false),
        (DrawCmd::Ellipse, Key::E, false),
        (DrawCmd::Bezier, Key::B, false),
    ],
};

/// A pointer action in progress on the Select tool.
#[derive(Clone)]
enum Drag {
    /// Moving the selected objects; `base` is the definition before the drag (the undo step), `turned` the one the
    /// move is applied to (`base` turned by the Spaces pressed during the drag), `from` the press point (sub-units).
    Move { turned: Box<SymbolDef>, from: [f32; 2], items: Vec<Item> },
    /// A rectangle selection from the press point (screen).
    Box { from: Pos2 },
    /// Dragging handle `h` of the graphic `gi`; `base` is the definition before the drag.
    Handle { base: Box<SymbolDef>, gi: usize, h: ops::Handle },
    /// Moving part `part` on the All canvas (its offset); `from` is the press point (sub-units).
    Part { base: Box<SymbolDef>, part: u8, from: [f32; 2] },
    /// The size handle of the text graphic `gi` (`text_handle`; sizes in sheet units).
    Size {
        gi: usize,
        drag: crate::canvas::text_handle::TextResize<()>,
    },
}

/// The size drag of the one selected text when `at` (sub-units) is on its handle.
fn text_handle_drag(st: &CanvasState, def: &SymbolDef, at: [f32; 2], tol: f32, m: &dyn Measure) -> Option<Drag> {
    let [it @ Item::Graphic(gi)] = st.sel.as_slice() else { return None };
    let (corners, anchor) = ops::text_outline(def, *it, m)?;
    let (corners, anchor) = (corners.map(|q| pos2(q[0], q[1])), pos2(anchor[0], anchor[1]));
    let Some(SymGraphic::Text { size, .. }) = def.graphics.get(*gi) else {
        return None;
    };
    if !crate::canvas::text_handle::hit(corners, anchor, pos2(at[0], at[1]), tol) {
        return None;
    }
    let drag = crate::canvas::text_handle::TextResize::begin(corners, anchor, *size, crate::canvas::text_style_ui::HeightUnit::Sheet.snap_step(), ())?;
    Some(Drag::Size { gi: *gi, drag })
}

/// Padding of a part's frame on the All canvas, sub-units (1 U): the frame is the part's objects grown by it.
const FRAME_PAD: f32 = UNIT;
/// The frame of a part with no objects: a square of this size (sub-units) around its offset.
const EMPTY_FRAME: f32 = 5.0 * UNIT;

/// The measure of the canvas: a text is laid out as it is drawn (its box at the font and style it has).
struct Painted<'a>(&'a Painter);

/// The font size texts are measured at; a size in sub-units scales the measured box from it.
const MEASURE_PX: f32 = 60.0;

impl Measure for Painted<'_> {
    fn text(&self, text: &str, size: f32, style: Option<&TextStyle>) -> [f32; 2] {
        let base = TextStyle::default();
        let font = text_style::font_id(style.unwrap_or(&base), MEASURE_PX);
        let (g, scale) = lod::layout_ob(self.0, text, &font, Color32::WHITE, f32::INFINITY);
        let s = g.size() * scale * (size / MEASURE_PX);
        [s.x, s.y]
    }
}

/// What the canvas keeps between frames for one symbol.
#[derive(Clone)]
pub struct CanvasState {
    origin: Pos2,
    /// Points per U; zero until the symbol is fitted.
    zoom: f32,
    /// The grid step of shapes, in U (`SHAPE_GRIDS`).
    shape_grid: f32,
    /// View > Grids: the grid dots are drawn, and shapes snap to the shape grid.
    show_grid: bool,
    snap_grid: bool,
    tool: Tool,
    sel: Vec<Item>,
    /// The points of a tool in progress, sub-units (a line's start, an arc's centre and start, a polyline's points).
    anchor: Vec<[f32; 2]>,
    drag: Option<Drag>,
    clip: Option<Clip>,
    /// The canvas rectangle of the last frame: the view keeps its centre when this changes size.
    last_rect: Rect,
    /// The direction (0..3, as `dir`) of the next pin placed; Space turns it while the Pin tool is set.
    pin_dir: u8,
    /// The quarter turn of the next text placed; Space turns it while the Text tool is set.
    text_rot: u8,
    /// The handle selected by a click (its graphic and handle): Delete takes out a selected vertex.
    handle: Option<(usize, ops::Handle)>,
    /// The part tab shown (1 = A, ...; 0 = "All parts", the common objects). See `view_of`.
    view: u8,
    /// The part whose deletion waits for the confirmation.
    confirm_delete: Option<u8>,
    /// The alternative shown (see `SymbolDef::alt_def`); the canvas edits its parts. See `with_target`.
    alt: u8,
    /// The alternative whose name is typed in place, and the name so far.
    renaming: Option<(u8, String)>,
    /// The alternative whose deletion waits for the confirmation.
    confirm_alt_delete: Option<u8>,
    /// What the canvas shows besides the drawing (see `CanvasOpts`), for this frame.
    opts: CanvasOpts,
}

/// Parts of the canvas that a caller can leave out. The library editor shows all of them (the default); the power
/// symbols window has one alternative and one part, so it shows neither tab bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CanvasOpts {
    /// The "Alternative 1 +" tabs above the canvas.
    pub alternates: bool,
    /// The "A +" part tabs of the canvas (the part bar).
    pub parts: bool,
}

impl Default for CanvasOpts {
    fn default() -> Self {
        Self { alternates: true, parts: true }
    }
}

impl CanvasOpts {
    /// One alternative and one part: no tab bars.
    pub(super) const SINGLE: CanvasOpts = CanvasOpts {
        alternates: false,
        parts: false,
    };
}

impl Default for CanvasState {
    fn default() -> Self {
        CanvasState {
            origin: Pos2::ZERO,
            zoom: 0.0,
            shape_grid: 0.5,
            show_grid: true,
            snap_grid: true,
            tool: Tool::Select,
            sel: vec![],
            anchor: vec![],
            drag: None,
            clip: None,
            last_rect: Rect::ZERO,
            pin_dir: 0,
            text_rot: 0,
            handle: None,
            view: 1,
            confirm_delete: None,
            alt: 0,
            renaming: None,
            confirm_alt_delete: None,
            opts: CanvasOpts::default(),
        }
    }
}

/// The view: where the symbol origin is on the screen and the scale (points per U).
#[derive(Clone, Copy)]
struct Cam {
    origin: Pos2,
    zoom: f32,
}

impl Cam {
    fn screen(self, sub: [f32; 2]) -> Pos2 {
        self.origin + vec2(sub[0], sub[1]) * (self.zoom / UNIT)
    }

    fn sub(self, p: Pos2) -> [f32; 2] {
        let v = (p - self.origin) * (UNIT / self.zoom);
        [v.x, v.y]
    }

    /// The draw view of the schematic code: its zoom is points per sub-unit.
    fn view(self) -> View {
        View {
            origin: self.origin,
            zoom: self.zoom / UNIT,
        }
    }
}

fn cam(st: &CanvasState) -> Cam {
    Cam {
        origin: st.origin,
        zoom: st.zoom,
    }
}

/// The key of the UI memory that holds the canvas state of symbol `key`.
fn state_id(key: &str) -> egui::Id {
    egui::Id::new(("libdoc_sym_canvas", key))
}

/// Runs `f` on the canvas state of symbol `key` (kept in the UI memory; made when it is not there yet).
fn with_state<R>(ctx: &egui::Context, key: &str, f: impl FnOnce(&mut CanvasState) -> R) -> R {
    let id = state_id(key);
    let mut st = ctx.data_mut(|d| d.remove_temp::<CanvasState>(id)).unwrap_or_default();
    let r = f(&mut st);
    ctx.data_mut(|d| d.insert_temp(id, st));
    r
}

/// Tests: the screen point of a symbol point `sub` (sub-units) on the canvas of symbol `key`, as last drawn.
#[cfg(test)]
pub(crate) fn test_screen(ctx: &egui::Context, key: &str, sub: [f32; 2]) -> Pos2 {
    with_state(ctx, key, |st| cam(st).screen(sub))
}

/// Tests: the selection of the canvas of symbol `key`.
#[cfg(test)]
pub(crate) fn test_sel(ctx: &egui::Context, key: &str) -> Vec<Item> {
    with_state(ctx, key, |st| st.sel.clone())
}

/// Draws the canvas for symbol `def`, whose library entry is `key`, in the rest of the column. Returns a message
/// when an edit was refused.
pub(super) fn show(ui: &mut egui::Ui, key: &str, def: &mut SymbolDef) -> Option<String> {
    show_with(ui, key, def, CanvasOpts::default())
}

/// `show` with the tab bars of `opts` (see `CanvasOpts`).
pub(super) fn show_with(ui: &mut egui::Ui, key: &str, def: &mut SymbolDef, opts: CanvasOpts) -> Option<String> {
    let ctx = ui.ctx().clone();
    with_state(&ctx, key, |st| {
        st.opts = opts;
        let msg = run(ui, st, def);
        super::grids::publish_view(&ctx, grid_view(st));
        msg
    })
}

impl CanvasState {
    /// The step shapes snap to: the shape grid when snapping is on, else a step too fine to round anything.
    fn snap_step(&self) -> f32 {
        if self.snap_grid {
            self.shape_grid
        } else {
            1e-4
        }
    }
}

/// A View > Grids command: the presets are the shape grids (U).
fn apply_grid_cmd(st: &mut CanvasState, c: super::grids::GridCmd) {
    use super::grids::GridCmd;
    match c {
        GridCmd::Cycle(fwd) => st.shape_grid = super::grids::cycle(&SHAPE_GRIDS, st.shape_grid, fwd),
        GridCmd::SetStep(g) => st.shape_grid = g,
        GridCmd::ToggleShow => st.show_grid = !st.show_grid,
        GridCmd::ToggleSnap => st.snap_grid = !st.snap_grid,
    }
}

/// The grid state the View > Grids submenu shows for this canvas.
fn grid_view(st: &CanvasState) -> super::grids::LibGridView {
    super::grids::LibGridView {
        presets: SHAPE_GRIDS.to_vec(),
        labels: SHAPE_GRIDS.iter().map(|g| u_text(*g)).collect(),
        step: st.shape_grid,
        show: st.show_grid,
        snap: st.snap_grid,
    }
}

/// Runs the alternatives row, then the canvas of the alternative shown. The row works on the symbol; the canvas works
/// on the definition of the alternative (`with_target`).
fn run(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef) -> Option<String> {
    // Menu commands of the document (Edit, View) arrive as key presses read below.
    super::edit_ui::inject_menu_keys(ui.ctx());
    if let Some(c) = super::grids::take_cmd(ui.ctx()) {
        apply_grid_cmd(st, c);
    }
    let painter = ui.painter().clone();
    let m = Painted(&painter);
    let row_msg = if st.opts.alternates { alt_strip(ui, st, def) } else { None };
    let canvas_msg = with_target(st, def, |st, d| canvas(ui, st, d, &m));
    canvas_msg.or(row_msg)
}

/// Runs `f` on the definition of the alternative shown: a plain definition with no alternatives (`SymbolDef::alt_def`),
/// whose edits are written back to the symbol after the call, so the editing code is the same for every alternative.
/// The undo steps of a symbol are kept by its library document (`view_lib_docs`), whole.
fn with_target<R>(st: &mut CanvasState, def: &mut SymbolDef, f: impl FnOnce(&mut CanvasState, &mut SymbolDef) -> R) -> R {
    let alt = shown_alt(st, def);
    let r = if def.alternates.is_empty() {
        f(st, def)
    } else {
        let mut work = def.alt_def(alt).into_owned();
        let r = f(st, &mut work);
        def.set_alt(alt, &work);
        r
    };
    r
}

/// The canvas of the tab shown: the objects, the selection and the tool, and the keys and pointer working on them.
/// `def` is the definition of the tab (see `with_target`). Returns a message when an edit was refused.
fn canvas(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, m: &Painted) -> Option<String> {
    st.sel.retain(|it| ops::valid(def, *it));
    let mut msg: Option<String> = None;

    let h = ui.available_height().max(MIN_CANVAS_H);
    // Space is read before the canvas is laid out, so a focused bar tile does not take it as a click.
    let turn = crate::ui_kit::canvas_turn_key(ui, Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h)));
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
    if st.zoom <= 0.0 {
        fit(st, def, rect, m);
    } else {
        // a panel beside the canvas opened or closed, or the column was resized: keep the centre
        st.origin = canvas_bar::recentre_origin(st.origin, st.last_rect, rect);
    }
    st.last_rect = rect;
    // View commands of the View menu (Zoom In/Out) for this document.
    for cmd in super::edit_ui::take_canvas_cmds(ui.ctx()) {
        if let super::edit_ui::CanvasCmd::Zoom(factor) = cmd {
            zoom_at(st, rect.center(), factor);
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

    let hover = resp.hover_pos().or(resp.interact_pointer_pos());
    let shift = ui.input(|i| i.modifiers.shift);
    if resp.hovered() {
        tab_chain(ui, st, def);
    }
    if (resp.hovered() || super::edit_ui::menu_keys_injected(ui.ctx())) && !ui.ctx().wants_keyboard_input() {
        keys(ui, st, def, rect, hover, turn, m);
    }

    // The pointer.
    let c = cam(st);
    let tol = HIT_PX / (st.zoom / UNIT);
    if st.tool == Tool::Select {
        select_pointer(st, def, &resp, c, tol, shift, hover, m);
    } else if resp.clicked_by(PointerButton::Secondary) {
        // A right click (not a pan) ends what the tool is drawing, as Esc does; with nothing drawn it ends the tool.
        escape(st, def, m);
    } else if is_chain(st.tool) && resp.double_clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            chain_double_click(st, def, c.sub(p), m);
        }
    } else if resp.clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            msg = place_click(st, def, c.sub(p), m);
        }
    }

    // Drawing: the paper, the grid, the symbol, the selection, the tool's preview.
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 0.0, SchColors::new(&Sheet::default()).paper);
    if st.show_grid {
        draw_grid(&p, c, rect, st.shape_grid);
    }
    let v = c.view();
    let view = view_of(st, def);
    let d: &SymbolDef = def;
    if is_apart(d, view) {
        // All parts: each part drawn at its offset, in its frame; the common objects where they are.
        let apart = d.apart();
        draw_symbol(&p, &v, &apart, pos2(0.0, 0.0), 0, &ink_of(d), &d.default_value);
        draw_part_frames(&p, c, d, &apart, m);
    } else {
        // The common objects of a part's canvas go first, grey; the objects of the part shown are drawn over them.
        let greys = ops::keep_items(d, |it| ops::greyed(d, it, view));
        draw_symbol(&p, &v, &greys, pos2(0.0, 0.0), 0, &grey_ink(), &d.default_value);
        let own = ops::keep_items(d, |it| ops::editable(d, it, view));
        draw_symbol(&p, &v, &own, pos2(0.0, 0.0), 0, &ink_of(d), &d.default_value);
    }
    origin_mark(&p, c);
    if !st.opts.parts {
        // One-part symbols of their own (power ports): each pin's connection point is a green X, the point a wire
        // takes and the sheet places the port by.
        for pin in &d.pins {
            pin_mark(&p, c.screen(pin.pos));
        }
    }
    for it in &st.sel {
        if let Some((corners, anchor)) = ops::text_outline(def, *it, m) {
            // A text: the dashed box around its text, its anchor point and its size handle.
            let (corners, anchor) = (corners.map(|q| c.screen(q)), c.screen(anchor));
            ui_kit::paint_text_selection(&p, corners, anchor, pal::ACCENT);
            crate::canvas::text_handle::paint(&p, corners, anchor, pal::ACCENT);
        } else if let Some((path, closed)) = ops::outline_path(def, *it) {
            // A line, shape or pin: outlined along itself, as a selected track is, not by a box over it.
            let pts: Vec<Pos2> = path.iter().map(|q| c.screen(*q)).collect();
            let w = 2.0 * sel_pad(def, *it, c.zoom);
            let glow = Stroke::new(w, Color32::from_rgba_unmultiplied(0x00, 0xa0, 0x40, 70));
            if closed {
                p.add(egui::Shape::closed_line(pts.clone(), glow));
            } else {
                p.add(egui::Shape::line(pts.clone(), glow));
            }
            let dash = Stroke::new(1.0_f32, SCH_SELECT);
            let mut ring = pts;
            if closed && ring.len() > 2 {
                ring.push(ring[0]);
            }
            p.extend(egui::Shape::dashed_line(&ring, dash, 4.0, 3.0));
        } else if let Some((mn, mx)) = ops::item_bounds(def, *it, m) {
            // The schematic's selection look: a green dashed box.
            let r = selection_rect(c, mn, mx, sel_pad(def, *it, c.zoom));
            dashed_rect(&p, r, Stroke::new(1.5_f32, SCH_SELECT));
        }
    }
    draw_handles(&p, c, st, def);
    preview(&p, c, st, def, hover);
    if let Some(Drag::Box { from }) = &st.drag {
        if let Some(to) = hover {
            let r = Rect::from_two_pos(*from, to);
            p.rect_filled(r, 0.0, Color32::from_rgba_unmultiplied(0x3a, 0x9a, 0xff, 36));
            p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, pal::ACCENT), egui::StrokeKind::Inside);
        }
    }
    if st.tool != Tool::Select {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    } else if let Some(icon) = select_cursor(st, def, &resp, c, tol, hover, m) {
        ui.ctx().set_cursor_icon(icon);
    }

    let bar_msg = overlays(ui, st, def, rect, hover, m);
    msg.or(bar_msg)
}

/// The pointer of the Select tool, as on the sheet and the board: during a drag the cursor it started with (the move
/// cross, a handle's resize arrow); else over a handle of the selection its arrow, over a selected object the move
/// cross. None elsewhere (the default arrow).
fn select_cursor(st: &CanvasState, def: &SymbolDef, resp: &egui::Response, c: Cam, tol: f32, hover: Option<Pos2>, m: &dyn Measure) -> Option<egui::CursorIcon> {
    match &st.drag {
        Some(Drag::Move { .. }) | Some(Drag::Part { .. }) => return Some(egui::CursorIcon::Move),
        Some(Drag::Handle { base, gi, h }) => return Some(ops::handle_cursor(base, *gi, *h)),
        Some(Drag::Size { .. }) => return Some(egui::CursorIcon::ResizeNwSe),
        Some(_) => return None,
        None => {}
    }
    if !resp.hovered() {
        return None;
    }
    let q = c.sub(hover?);
    let handle = ops::handle_at(def, &st.sel, q, tol).map(|(gi, h)| ops::handle_cursor(def, gi, h));
    let view = view_of(st, def);
    let body = ops::hit_where(def, q, tol, m, |it| ops::editable(def, it, view)).is_some_and(|it| is_selected(st, it));
    crate::canvas::hover_cursor::hover_cursor(handle, body)
}

/// The part the canvas shows: the chosen tab (0 = "All parts", the common objects), or every object when the symbol
/// has one part (then there are no tabs).
fn view_of(st: &CanvasState, def: &SymbolDef) -> u8 {
    let n = def.parts_count();
    if n <= 1 {
        0
    } else {
        st.view.min(n)
    }
}

/// The alternative and part the canvas of symbol `key` shows (part 0 = all of it), for the symbol's thumbnail.
pub(super) fn shown_part(ctx: &egui::Context, key: &str, def: &SymbolDef) -> (u8, u8) {
    with_state(ctx, key, |st| {
        let alt = shown_alt(st, def);
        (alt, view_of(st, &def.alt_def(alt)))
    })
}

/// Whether the canvas shows the parts apart: the All view of a symbol with parts.
fn is_apart(def: &SymbolDef, view: u8) -> bool {
    view == 0 && def.parts_count() > 1
}

/// The frame of part `k` on the All canvas (sub-units), `apart` being the symbol with its parts apart: the part's
/// objects grown by `FRAME_PAD`. A part with no objects gets a square around its offset `off`.
fn part_frame(apart: &SymbolDef, k: u8, off: [f32; 2], m: &dyn Measure) -> ([f32; 2], [f32; 2]) {
    let (mn, mx) = ops::bounds_where(apart, m, |it| ops::item_part(apart, it) == k).unwrap_or((
        [off[0] - EMPTY_FRAME / 2.0, off[1] - EMPTY_FRAME / 2.0],
        [off[0] + EMPTY_FRAME / 2.0, off[1] + EMPTY_FRAME / 2.0],
    ));
    ([mn[0] - FRAME_PAD, mn[1] - FRAME_PAD], [mx[0] + FRAME_PAD, mx[1] + FRAME_PAD])
}

/// The part a press lands on in the All view: an object of a part, or the inside of a part's frame. The common
/// objects are checked by the caller first. None outside the All view and on empty ground.
fn part_under(def: &SymbolDef, view: u8, q: [f32; 2], tol: f32, m: &dyn Measure) -> Option<u8> {
    if !is_apart(def, view) {
        return None;
    }
    let apart = def.apart();
    if let Some(it) = ops::hit_where(&apart, q, tol, m, |it| ops::item_part(&apart, it) != 0) {
        return Some(ops::item_part(&apart, it));
    }
    (1..=def.parts_count()).find(|&k| {
        let (mn, mx) = part_frame(&apart, k, def.part_offset(k), m);
        (mn[0]..=mx[0]).contains(&q[0]) && (mn[1]..=mx[1]).contains(&q[1])
    })
}

/// Draws the frame of each part on the All canvas: a dashed outline, with the part's letter in its corner.
fn draw_part_frames(p: &Painter, c: Cam, def: &SymbolDef, apart: &SymbolDef, m: &dyn Measure) {
    let stroke = Stroke::new(1.0_f32, Color32::from_gray(140));
    for k in 1..=def.parts_count() {
        let (mn, mx) = part_frame(apart, k, def.part_offset(k), m);
        let r = Rect::from_two_pos(c.screen(mn), c.screen(mx));
        dashed_rect(p, r, stroke);
        p.text(
            r.left_top() + vec2(3.0, 2.0),
            egui::Align2::LEFT_TOP,
            part_letter(k),
            egui::FontId::proportional(11.0),
            pal::ACCENT,
        );
    }
}

/// A dashed outline of `r`.
fn dashed_rect(p: &Painter, r: Rect, stroke: Stroke) {
    const DASH: f32 = 5.0;
    const GAP: f32 = 4.0;
    let sides = [
        (r.left_top(), r.right_top()),
        (r.right_top(), r.right_bottom()),
        (r.right_bottom(), r.left_bottom()),
        (r.left_bottom(), r.left_top()),
    ];
    for (a, b) in sides {
        let len = (b - a).length();
        if len <= 0.0 {
            continue;
        }
        let u = (b - a) / len;
        let mut t = 0.0;
        while t < len {
            let e = (t + DASH).min(len);
            p.line_segment([a + u * t, a + u * e], stroke);
            t += DASH + GAP;
        }
    }
}

/// The grey of the objects common to all parts, drawn on a part's canvas and not editable there.
fn grey_ink() -> Ink {
    let g = Color32::from_gray(185);
    Ink {
        line: g,
        fill: Color32::TRANSPARENT,
        pin: g,
        text: g,
    }
}

/// Shows part `part` on the canvas: the selection and the tool in progress are dropped, and the view is fitted to it.
fn switch_view(st: &mut CanvasState, part: u8) {
    st.view = part;
    reset_canvas(st);
}

/// Drops the selection, the tool in progress, the drag and an uncommitted property edit, and refits the view.
fn reset_canvas(st: &mut CanvasState) {
    st.sel.clear();
    st.anchor.clear();
    st.drag = None;
    st.handle = None;
    st.zoom = 0.0;
}

/// Runs a change of parts on the definition as one undo step. `f` returns the part the canvas then shows.
fn part_edit(st: &mut CanvasState, def: &mut SymbolDef, m: &dyn Measure, f: impl FnOnce(&mut SymbolDef) -> Result<u8, String>) -> Option<String> {
    match f(def) {
        Ok(part) => {
            switch_view(st, part);
            finish(def, m);
            None
        }
        Err(e) => Some(e),
    }
}

/// The alternative shown: the one chosen, clamped to the symbol's alternatives.
fn shown_alt(st: &CanvasState, def: &SymbolDef) -> u8 {
    st.alt.min(def.alt_count() - 1)
}

/// A change of parts made from the parts bar.
enum PartAct {
    View(u8),
    Add,
    Duplicate(u8),
    Delete(u8),
}

/// A change of alternatives made from the alternatives row.
enum AltAct {
    Show(u8),
    Empty,
    Copy(u8),
    Rename(u8),
    RenameTo(u8, String),
    Delete(u8),
}

/// A tile of the parts bar: All (the parts together, with two parts or more), a part, or "+".
#[derive(Clone, Copy, PartialEq, Debug)]
enum PartTile {
    All,
    Part(u8),
    Add,
}

/// The tiles of the parts bar of `def`: All (when there are two parts or more), the parts, then "+".
fn part_tiles(def: &SymbolDef) -> Vec<PartTile> {
    let n = def.parts_count();
    let mut v = Vec::with_capacity(n as usize + 2);
    if n > 1 {
        v.push(PartTile::All);
    }
    v.extend((1..=n).map(PartTile::Part));
    v.push(PartTile::Add);
    v
}

/// The rows and columns of the parts bar of `n` tiles in the canvas `rect`: as many rows as fit between the top margin
/// and the bottom room, then as many columns as the tiles need (the bar wraps into a second column rather than run past
/// the canvas).
fn parts_grid(rect: Rect, n: usize) -> (usize, usize) {
    let step = T + GAP;
    let top = rect.min.y + MARGIN;
    let bottom = rect.max.y - canvas_bar::ROOM_BOTTOM;
    let fit = ((bottom - top - 2.0 * PAD + GAP) / step).floor().max(1.0) as usize;
    let rows = fit.min(n.max(1));
    let cols = n.max(1).div_ceil(rows);
    (rows, cols)
}

/// The width of the parts bar's box with `cols` columns of tiles.
fn parts_box_w(cols: usize) -> f32 {
    2.0 * PAD + cols as f32 * T + (cols as f32 - 1.0) * GAP
}

/// The height of the parts bar's box with `rows` rows of tiles.
fn parts_box_h(rows: usize) -> f32 {
    2.0 * PAD + rows as f32 * T + (rows as f32 - 1.0) * GAP
}

/// The part of the canvas `rect` the symbol is framed in: the canvas less the parts bar's columns at its left (and the
/// same width at its right, so the view stays centred), so the symbol never sits under the bar.
fn inner_rect(rect: Rect, def: &SymbolDef) -> Rect {
    let inset = (parts_side(rect, def) - canvas_bar::ROOM_SIDE).max(0.0);
    Rect::from_min_max(pos2(rect.min.x + inset, rect.min.y), pos2(rect.max.x - inset, rect.max.y))
}

/// The width the parts bar takes at each side of the canvas `rect`: its box and the margin after it.
fn parts_side(rect: Rect, def: &SymbolDef) -> f32 {
    let (_, cols) = parts_grid(rect, part_tiles(def).len());
    parts_box_w(cols) + MARGIN
}

/// The canvas the tool bar is centred in: the canvas less the parts bar at each side, so the two never overlap.
fn tool_canvas(rect: Rect, def: &SymbolDef) -> Rect {
    let side = parts_side(rect, def);
    Rect::from_min_max(pos2(rect.min.x + side, rect.min.y), pos2(rect.max.x - side, rect.max.y))
}

/// Whether alternative `i` has parts or objects (deleting it asks first).
fn alt_has_objects(def: &SymbolDef, i: u8) -> bool {
    let d = def.alt_def(i);
    !d.pins.is_empty() || !d.graphics.is_empty()
}

/// Shows alternative `alt`: its first part, with the selection and the tool dropped and the view fitted.
fn switch_alt(st: &mut CanvasState, alt: u8) {
    st.alt = alt;
    st.view = 1;
    st.renaming = None;
    reset_canvas(st);
}

/// Deletes alternative `i` and shows the one that takes its place. Returns a message when it is refused.
fn delete_alt(st: &mut CanvasState, def: &mut SymbolDef, i: u8) -> Option<String> {
    match def.delete_alt(i) {
        Err(e) => Some(e),
        Ok(()) => {
            let shown = i.min(def.alt_count() - 1);
            switch_alt(st, shown);
            None
        }
    }
}

/// The alternatives above the canvas: a tab per alternative, named, and "+" for a new one (empty, or a copy of the one
/// shown). Double-click a tab, or Rename in its menu, to type its name in place. The menu also has Duplicate and
/// Delete (not for the last alternative). Returns a message when a change was refused.
fn alt_strip(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef) -> Option<String> {
    let n = def.alt_count();
    let shown = shown_alt(st, def);
    let mut act: Option<AltAct> = None;
    ui.horizontal(|ui| {
        for i in 0..n {
            if st.renaming.as_ref().is_some_and(|(r, _)| *r == i) {
                let Some((_, buf)) = st.renaming.as_mut() else { continue };
                let edit = ui.add(egui::TextEdit::singleline(buf).desired_width(120.0).id_salt(("libdoc_alt_name", i)));
                if edit.lost_focus() {
                    act = Some(AltAct::RenameTo(i, buf.clone()));
                } else {
                    edit.request_focus();
                }
                continue;
            }
            let tab = ui
                .selectable_label(shown == i, def.alt_name(i))
                .on_hover_text("Double-click to rename. Right-click for more.");
            if tab.double_clicked() {
                act = Some(AltAct::Rename(i));
            } else if tab.clicked() {
                act = Some(AltAct::Show(i));
            }
            tab.context_menu(|ui| {
                if ui.button("Duplicate").clicked() {
                    act = Some(AltAct::Copy(i));
                    ui.close_menu();
                }
                if ui.button("Rename").clicked() {
                    act = Some(AltAct::Rename(i));
                    ui.close_menu();
                }
                if ui.add_enabled(n > 1, egui::Button::new("Delete")).clicked() {
                    act = Some(AltAct::Delete(i));
                    ui.close_menu();
                }
            });
        }
        ui.menu_button("+", |ui| {
            if ui.button("Empty alternative").clicked() {
                act = Some(AltAct::Empty);
                ui.close_menu();
            }
            if ui.button(format!("Copy of '{}'", def.alt_name(shown))).clicked() {
                act = Some(AltAct::Copy(shown));
                ui.close_menu();
            }
        });
    });
    let mut msg = None;
    match act {
        Some(AltAct::Show(i)) => {
            if i != shown {
                switch_alt(st, i);
            }
        }
        Some(AltAct::Empty) => {
            let i = def.add_alt(None);
            switch_alt(st, i);
        }
        Some(AltAct::Copy(i)) => {
            let k = def.add_alt(Some(i));
            switch_alt(st, k);
        }
        Some(AltAct::Rename(i)) => st.renaming = Some((i, def.alt_name(i))),
        Some(AltAct::RenameTo(i, name)) => {
            st.renaming = None;
            def.rename_alt(i, name.trim());
        }
        Some(AltAct::Delete(i)) => {
            if alt_has_objects(def, i) {
                st.confirm_alt_delete = Some(i);
            } else {
                msg = delete_alt(st, def, i);
            }
        }
        None => {}
    }
    if let Some(i) = st.confirm_alt_delete {
        let mut answer: Option<bool> = None;
        let mut open = true;
        crate::app::DlgWin::new("Delete alternative", crate::app::DlgWin::shot_mode(ui.ctx()))
            .size([400.0, 150.0])
            .show(ui.ctx(), |ui| {
                ui.label(format!("Alternative '{}' has parts and objects. Deleting it removes them.", def.alt_name(i)));
                ui.add_space(6.0);
                match ui_kit::dialog_labels(ui, &["Delete alternative", "Cancel"]) {
                    Some(0) => answer = Some(true),
                    Some(_) => answer = Some(false),
                    None => {}
                }
            });
        if crate::app::DlgWin::take_cancel(ui.ctx()) {
            open = false;
        }
        if !open {
            answer = answer.or(Some(false));
        }
        match answer {
            Some(true) => {
                st.confirm_alt_delete = None;
                msg = delete_alt(st, def, i);
            }
            Some(false) => st.confirm_alt_delete = None,
            None => {}
        }
    }
    msg
}

/// Runs a change of parts made from the parts bar. Returns a message when it was refused.
fn part_act(st: &mut CanvasState, def: &mut SymbolDef, m: &dyn Measure, act: PartAct) -> Option<String> {
    match act {
        PartAct::View(v) => {
            if v != view_of(st, def) {
                switch_view(st, v);
            }
            None
        }
        PartAct::Add => part_edit(st, def, m, |d| {
            ops::adopt_as_part_a(d);
            ops::add_part(d)
        }),
        PartAct::Duplicate(k) => part_edit(st, def, m, |d| ops::duplicate_part(d, k)),
        PartAct::Delete(k) => {
            if ops::part_items(def, k) > 0 {
                st.confirm_delete = Some(k);
                None
            } else {
                part_edit(st, def, m, |d| delete_then_show(d, k))
            }
        }
    }
}

/// The parts bar at the top left of the canvas: a column of tiles, All (with two parts or more) and the parts, then
/// "+" at the bottom. The column wraps into a second column when the canvas is too short for it. Right-click a part's
/// tile to duplicate or delete it. Returns a message when an edit was refused.
fn parts_bar(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, rect: Rect, m: &dyn Measure) -> Option<String> {
    let tiles = part_tiles(def);
    let count = def.parts_count();
    let view = view_of(st, def);
    let (rows, cols) = parts_grid(rect, tiles.len());
    let step = T + GAP;
    let bx = Rect::from_min_size(pos2(rect.min.x + MARGIN, rect.min.y + MARGIN), vec2(parts_box_w(cols), parts_box_h(rows)));
    hud::frame(ui, egui::Id::new(("canvas_bar", "sym_parts")), bx);
    let mut act: Option<PartAct> = None;
    for (j, tile) in tiles.iter().enumerate() {
        let (col, row) = (j / rows, j % rows);
        let r = Rect::from_min_size(pos2(bx.min.x + PAD + col as f32 * step, bx.min.y + PAD + row as f32 * step), vec2(T, T));
        let resp = ui.interact(r, egui::Id::new(("sym_parts_tile", j)), Sense::click());
        let (label, size, selected, tip) = match *tile {
            PartTile::All => (
                "All".to_string(),
                10.5,
                view == 0 && count > 1,
                "All parts together: drag a part to place it".to_string(),
            ),
            PartTile::Part(k) => (
                part_letter(k),
                13.0,
                count == 1 || view == k,
                format!("Part {} (right-click for more)", part_letter(k)),
            ),
            PartTile::Add => ("+".to_string(), 16.0, false, "Add a part".to_string()),
        };
        let hovered = resp.hovered();
        toolbar::tile(ui, r, selected, true, hovered, false, |p, c| {
            p.text(
                c,
                Align2::CENTER_CENTER,
                &label,
                FontId::proportional(size),
                Color32::from_rgb(0xd8, 0xd8, 0xd8),
            );
        });
        if resp.clicked() {
            act = Some(match *tile {
                PartTile::All => PartAct::View(0),
                PartTile::Part(k) => PartAct::View(k),
                PartTile::Add => PartAct::Add,
            });
        }
        if let PartTile::Part(k) = *tile {
            resp.clone().on_hover_text(tip).context_menu(|ui| {
                if ui.button("Duplicate part").clicked() {
                    act = Some(PartAct::Duplicate(k));
                    ui.close_menu();
                }
                if ui.button("Delete part").clicked() {
                    act = Some(PartAct::Delete(k));
                    ui.close_menu();
                }
            });
        } else {
            resp.on_hover_text(tip);
        }
    }
    let mut msg = match act {
        Some(a) => part_act(st, def, m, a),
        None => None,
    };
    if let Some(k) = st.confirm_delete {
        let n = ops::part_items(def, k);
        let mut answer: Option<bool> = None;
        let mut open = true;
        crate::app::DlgWin::new("Delete part", crate::app::DlgWin::shot_mode(ui.ctx()))
            .size([420.0, 170.0])
            .show(ui.ctx(), |ui| {
                ui.label(format!(
                    "Part {} has {n} objects. Deleting the part removes them; the later parts move down one letter.",
                    ops::part_name(k)
                ));
                ui.add_space(6.0);
                match ui_kit::dialog_labels(ui, &["Delete part", "Cancel"]) {
                    Some(0) => answer = Some(true),
                    Some(_) => answer = Some(false),
                    None => {}
                }
            });
        if crate::app::DlgWin::take_cancel(ui.ctx()) {
            open = false;
        }
        if !open {
            answer = answer.or(Some(false));
        }
        match answer {
            Some(true) => {
                st.confirm_delete = None;
                msg = msg.or(part_edit(st, def, m, |d| delete_then_show(d, k)));
            }
            Some(false) => st.confirm_delete = None,
            None => {}
        }
    }
    msg
}

/// Deletes part `k` and returns the part to show next: the same letter, or the last part when it was the last one.
fn delete_then_show(d: &mut SymbolDef, k: u8) -> Result<u8, String> {
    ops::delete_part(d, k)?;
    Ok(k.min(d.parts_count()))
}

/// The Part field of the selected object: moves it to another part, or to "All" (common to all parts). Only shown
/// when the symbol has parts. An object moved out of the shown part leaves the selection.
fn part_row(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, it: Item) {
    let count = def.parts_count();
    if count <= 1 {
        return;
    }
    let cur = ops::item_part(def, it);
    let mut chosen = cur;
    ui_kit::prop_row(ui, "Part", |ui| {
        crate::ui_kit::combo(ui, "libdoc_sym_item_part", ops::part_name(cur), crate::ui_kit::ComboW::Medium, |ui| {
            for k in 0..=count {
                ui.selectable_value(&mut chosen, k, ops::part_name(k));
            }
        });
    });
    if chosen != cur {
        ops::set_item_part(def, it, chosen);
        let view = view_of(st, def);
        st.sel.retain(|s| ops::editable(def, *s, view));
    }
}

/// The selection outline of an object whose box is `mn`..`mx` (sub-units): the box on the screen, grown by `pad`
/// points on every side, so the outline lies outside the object's outline.
fn selection_rect(c: Cam, mn: [f32; 2], mx: [f32; 2], pad: f32) -> Rect {
    Rect::from_two_pos(c.screen(mn), c.screen(mx)).expand(pad)
}

/// The padding of an object's selection outline in points: the margin plus half the object's line width (its
/// style width in U, else the width the canvas strokes it with). A pin has no width of its own.
fn sel_pad(def: &SymbolDef, it: Item, zoom: f32) -> f32 {
    let default_pt = (zoom / UNIT).clamp(1.0, 3.0);
    let width = match it {
        Item::Pin(_) => default_pt,
        Item::Graphic(i) | Item::Seg(i, _) => match def.graphics.get(i).and_then(ops::style_of) {
            Some(st) => st.width.map_or(default_pt, |w| (w * zoom).max(1.0)),
            None => default_pt,
        },
    };
    SEL_MARGIN_PX + width / 2.0
}

/// The ink of the symbol on the paper: power symbols in the power colours, as on the sheet.
fn ink_of(def: &SymbolDef) -> Ink {
    let c = SchColors::new(&Sheet::default());
    if matches!(def.power, Some(PowerStyle::Ground | PowerStyle::Power)) {
        Ink {
            line: c.power,
            fill: c.body_fill,
            pin: c.power,
            text: c.power,
        }
    } else {
        Ink {
            line: c.body_line,
            fill: c.body_fill,
            pin: c.pin,
            text: c.val,
        }
    }
}

/// The net name texts of a power symbol at the origin, turned as its symbol is at rotation 0: the places and sizes
/// The connection point of a pin: a small green X.
fn pin_mark(p: &Painter, at: Pos2) {
    let (r, s) = (5.0, Stroke::new(2.0_f32, SCH_SELECT));
    p.line_segment([at + vec2(-r, -r), at + vec2(r, r)], s);
    p.line_segment([at + vec2(-r, r), at + vec2(r, -r)], s);
}

/// The origin of the symbol: a small cross.
fn origin_mark(p: &Painter, c: Cam) {
    let o = c.screen([0.0, 0.0]);
    let accent = pal::ACCENT;
    p.line_segment([o - vec2(9.0, 0.0), o + vec2(9.0, 0.0)], Stroke::new(1.0_f32, accent));
    p.line_segment([o - vec2(0.0, 9.0), o + vec2(0.0, 9.0)], Stroke::new(1.0_f32, accent));
}

/// The boxes drawn over the canvas: the tool bar at the top centre, and the coordinates, shape grid and fit at the
/// bottom right.
fn overlays(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, rect: Rect, hover: Option<Pos2>, m: &dyn Measure) -> Option<String> {
    let msg = if st.opts.parts { parts_bar(ui, st, def, rect, m) } else { None };
    if let Some(t) = canvas_bar::tool_bar(ui, "sym_canvas", tool_canvas(rect, def), &BAR, &DRAW, st.tool) {
        set_tool(st, t);
    }
    // The coordinates of the pointer and the shape grid (click to cycle it), as on the schematic: in the schematic's unit.
    let (x, y, fx, fy) = match hover {
        Some(h) => {
            let s = cam(st).sub(h);
            (Some(s[0] / UNIT), Some(s[1] / UNIT), u_text(s[0] / UNIT), u_text(s[1] / UNIT))
        }
        None => (None, None, "-".into(), "-".into()),
    };
    let base = ui.id().with("sym_canvas_hud");
    if hud::coords_box_fixed(ui, base, rect, x, y, "U", st.shape_grid, &fx, &fy, &u_text(st.shape_grid)) {
        st.shape_grid = hud::next_grid(&SHAPE_GRIDS, st.shape_grid);
    }
    msg
}

/// Makes `t` the tool, dropping a tool in progress.
fn set_tool(st: &mut CanvasState, t: Tool) {
    if st.tool != t {
        st.tool = t;
        st.anchor.clear();
        st.drag = None;
    }
}

/// Frames the symbol in the canvas (an empty symbol gets a 10 x 10 U square around the origin), leaving room for the
/// tool bar above and the coordinates box below.
fn fit(st: &mut CanvasState, def: &SymbolDef, rect: Rect, m: &dyn Measure) {
    let view = view_of(st, def);
    let bounds = if is_apart(def, view) {
        ops::bounds(&def.apart(), m)
    } else {
        ops::bounds_where(def, m, |it| ops::shown(def, it, view))
    };
    let (mn, mx) = bounds.unwrap_or(([-5.0 * UNIT, -5.0 * UNIT], [5.0 * UNIT, 5.0 * UNIT]));
    let to_u = |p: [f32; 2]| [p[0] / UNIT, p[1] / UNIT];
    let (z, origin) = canvas_bar::fit_view(inner_rect(rect, def), to_u(mn), to_u(mx), 2.0, (ZOOM_MIN, ZOOM_MAX));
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
fn keys(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, rect: Rect, hover: Option<Pos2>, turn: bool, m: &dyn Measure) {
    let view = view_of(st, def);
    let (copy, cut, paste) = super::edit_ui::take_clip_keys(ui);
    let all = ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A));
    let esc = ui.input(|i| i.key_pressed(Key::Escape));
    let enter = ui.input(|i| i.key_pressed(Key::Enter));
    let del = !ui.ctx().wants_keyboard_input() && ui.input(crate::keys::delete_pressed);
    let home = ui.input(|i| i.key_pressed(Key::Home));
    if let Some(t) = canvas_bar::hotkey(ui, "sym_canvas", &BAR, &DRAW) {
        set_tool(st, t);
    }
    if (copy || cut) && !st.sel.is_empty() {
        super::edit_ui::mark_system_clipboard(ui.ctx(), None);
    }
    if copy && !st.sel.is_empty() {
        st.clip = Some(ops::copy_items(def, &st.sel, m));
    }
    // Cut: the copy, then the selection goes (one undo step, as Delete).
    if cut && !st.sel.is_empty() {
        st.clip = Some(ops::copy_items(def, &st.sel, m));
        ops::delete_items(def, &st.sel);
        st.sel.clear();
        st.handle = None;
        finish(def, m);
    }
    if paste {
        if let Some(clip) = st.clip.clone() {
            let grid = if clip.pins.is_empty() { st.snap_step() } else { 1.0 };
            let at = ops::snap_pt(cam(st).sub(hover.unwrap_or(rect.center())), grid);
            let pasted = ops::paste(def, &clip, [at[0] - clip.at[0], at[1] - clip.at[1]]);
            for it in &pasted {
                ops::set_item_part(def, *it, view);
            }
            st.sel = pasted;
            finish(def, m);
        }
    }
    if all {
        st.sel = all_items(def).into_iter().filter(|it| ops::editable(def, *it, view)).collect();
    }
    // Escape ends what is going on (a drag, a shape being drawn, a tool, a selection) and is then taken, so the
    // window around the canvas does not act on it too; with nothing going on it is left to the window.
    if esc && (st.drag.is_some() || !st.anchor.is_empty() || st.tool != Tool::Select || !st.sel.is_empty()) {
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(d) = st.drag.take() {
            // A drag in progress goes back to where it started.
            match d {
                Drag::Move { turned, .. } => *def = *turned,
                Drag::Handle { base, .. } | Drag::Part { base, .. } => *def = *base,
                _ => {}
            }
            st.handle = None;
        } else {
            escape(st, def, m);
        }
    }
    if enter && is_chain(st.tool) {
        finish_chain(st, def, m);
    }
    // Delete takes out a selected vertex of a polyline or polygon (never its last two or three); otherwise the selection.
    let vertex = st.handle.filter(|(gi, _)| st.sel.contains(&Item::Graphic(*gi)));
    let on_chain = |def: &SymbolDef, gi: usize| matches!(def.graphics.get(gi), Some(SymGraphic::Polyline { .. } | SymGraphic::Polygon { .. }));
    // (A Bezier keeps its points: they are its segments' ends and controls.)
    if del && !st.sel.is_empty() {
        match vertex {
            Some((gi, ops::Handle::Vertex(k))) if on_chain(def, gi) => {
                if ops::remove_vertex(def, gi, k) {
                    st.handle = None;
                    finish(def, m);
                }
            }
            _ => {
                ops::delete_items(def, &st.sel);
                st.sel.clear();
                st.handle = None;
                finish(def, m);
            }
        }
    }
    // Space turns the pin or the text about to be placed, or the selection (a pin about its tip, a shape about the
    // selection's centre, a lone text about its anchor). During a move the turn goes into the move's own copy of
    // the symbol, so the drag keeps it; the whole drag is one undo step.
    if turn && st.tool == Tool::Pin {
        st.pin_dir = ops::turn_pin_dir(st.pin_dir);
    }
    if turn && st.tool == Tool::Text {
        st.text_rot = crate::model::turn_ccw_rot(st.text_rot);
    }
    if turn && !st.sel.is_empty() && st.tool == Tool::Select {
        match st.drag.as_mut() {
            None => {
                if let Some(c) = ops::turn_centre(def, &st.sel, m) {
                    ops::rotate_items(def, &st.sel, c);
                    finish(def, m);
                }
            }
            Some(Drag::Move { turned, items, .. }) => {
                if let Some(c) = ops::turn_centre(turned, items, m) {
                    ops::rotate_items(turned, items, c);
                }
            }
            Some(_) => {}
        }
    }
    if home {
        fit(st, def, rect, m);
    }
}

/// Tab with one segment selected selects its whole chain, as a double-click on it does. Tab moves the keyboard focus
/// in egui before the canvas runs (onto a widget of the tool bar, which then takes the keys), so the focus is given
/// back here; the canvas reads the key whatever widget had the focus.
fn tab_chain(ui: &mut egui::Ui, st: &mut CanvasState, def: &SymbolDef) {
    let seg = match st.sel.as_slice() {
        [Item::Seg(gi, _)] => Some(*gi),
        _ => None,
    };
    let Some(gi) = seg else { return };
    if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) {
        st.sel = ops::chain_of(def, gi).into_iter().map(Item::Graphic).collect();
        st.handle = None;
        if let Some(focus) = ui.ctx().memory(|m| m.focused()) {
            ui.ctx().memory_mut(|m| m.surrender_focus(focus));
        }
    }
}

/// Escape: a chain in progress ends (kept when it has its points, dropped when it has fewer); another point in
/// progress is dropped; with nothing in progress the Select tool comes back.
fn escape(st: &mut CanvasState, def: &mut SymbolDef, m: &dyn Measure) {
    if !st.anchor.is_empty() {
        if is_chain(st.tool) {
            finish_chain(st, def, m);
        } else {
            st.anchor.clear();
        }
    } else {
        st.tool = Tool::Select;
        st.sel.clear();
    }
}

/// Whether a tool draws a chain of points that Esc, Enter, a right click or a double click ends (a line or a Bezier).
fn is_chain(t: Tool) -> bool {
    matches!(t, Tool::Line | Tool::Bezier)
}

/// After an edit: the symbol's box (its bbox, the part's outline on the sheet) follows its drawing. A symbol with
/// parts is measured in its single-part view, which is the drawing a placed part of it shows.
fn finish(def: &mut SymbolDef, m: &dyn Measure) {
    let b = ops::bounds(&def.for_part(0), m);
    if let Some((mn, mx)) = b {
        def.bbox = [mn, mx];
    }
}

fn all_items(def: &SymbolDef) -> Vec<Item> {
    (0..def.pins.len()).map(Item::Pin).chain((0..def.graphics.len()).map(Item::Graphic)).collect()
}

/// Ends a chain in progress, open: a line of two points is a plain line, of more a polyline (a single point is
/// dropped); a Bezier keeps its complete segments.
fn finish_chain(st: &mut CanvasState, def: &mut SymbolDef, m: &dyn Measure) {
    let pts = std::mem::take(&mut st.anchor);
    let placed = if st.tool == Tool::Bezier {
        ops::add_bezier(def, &pts)
    } else {
        ops::add_open_line(def, pts)
    };
    if let Some(it) = placed {
        let view = view_of(st, def);
        ops::set_item_part(def, it, view);
        st.sel = vec![it];
        finish(def, m);
    }
}

/// The Select tool: press on a handle of a selected shape to drag it, on an object to select it and move the
/// selection, on empty ground for a rectangle selection; click to select; double-click a segment of a polyline or
/// polygon to add a vertex there. Pins move on whole U, shapes on the shape grid.
#[allow(clippy::too_many_arguments)]
fn select_pointer(st: &mut CanvasState, def: &mut SymbolDef, resp: &egui::Response, c: Cam, tol: f32, shift: bool, hover: Option<Pos2>, m: &dyn Measure) {
    let view = view_of(st, def);
    if resp.drag_started_by(PointerButton::Primary) {
        // Where the button went down, not where the pointer is once the drag is recognised (a few points further):
        // a press on a thin line or on a handle must take that line or handle.
        let press = resp.ctx.input(|i| i.pointer.press_origin());
        if let Some(p) = press.or(resp.interact_pointer_pos()) {
            if let Some(d) = text_handle_drag(st, def, c.sub(p), tol, m) {
                // A press on the corner handle of the selected text sizes it.
                st.drag = Some(d);
            } else if let Some((gi, h)) = ops::handle_at(def, &st.sel, c.sub(p), tol) {
                st.handle = Some((gi, h));
                st.drag = Some(Drag::Handle {
                    base: Box::new(def.clone()),
                    gi,
                    h,
                });
            } else {
                st.handle = None;
                match ops::hit_where(def, c.sub(p), tol, m, |it| ops::editable(def, it, view)) {
                    Some(it) => {
                        if !is_selected(st, it) {
                            if shift {
                                st.sel.push(it);
                            } else {
                                st.sel = vec![it];
                            }
                        }
                        st.drag = Some(Drag::Move {
                            turned: Box::new(def.clone()),
                            from: c.sub(p),
                            items: st.sel.clone(),
                        });
                    }
                    None => {
                        if let Some(k) = part_under(def, view, c.sub(p), tol, m) {
                            // A part on the All canvas: its frame or its objects; the drag moves its offset.
                            st.sel.clear();
                            st.drag = Some(Drag::Part {
                                base: Box::new(def.clone()),
                                part: k,
                                from: c.sub(p),
                            });
                        } else {
                            if !shift {
                                st.sel.clear();
                            }
                            st.drag = Some(Drag::Box { from: p });
                        }
                    }
                }
            }
        }
    }
    if let Some(Drag::Part { base, part, from }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = hover {
                let (now, was) = (ops::snap_pt(c.sub(p), 1.0), ops::snap_pt(*from, 1.0));
                def.clone_from(base);
                ops::shift_part(def, *part, [now[0] - was[0], now[1] - was[1]]);
            }
        }
    }
    if let Some(Drag::Move { turned, from, items, .. }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = hover {
                let grid = move_grid(def, items, st.snap_step());
                let (now, was) = (ops::snap_pt(c.sub(p), grid), ops::snap_pt(*from, grid));
                let d = [now[0] - was[0], now[1] - was[1]];
                def.clone_from(turned);
                ops::move_items(def, items, d);
            }
        }
    }
    if let Some(Drag::Handle { base, gi, h }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let Some(p) = hover {
                let to = ops::snap_pt(c.sub(p), st.snap_step());
                def.clone_from(base);
                ops::move_handle(def, *gi, *h, to);
            }
        }
    }
    if let Some(Drag::Size { gi, drag }) = &st.drag {
        if resp.dragged_by(PointerButton::Primary) {
            if let (Some(p), Some(SymGraphic::Text { size, .. })) = (hover, def.graphics.get_mut(*gi)) {
                let at = c.sub(p);
                *size = drag.height_at(pos2(at[0], at[1]));
            }
        }
    }
    if resp.drag_stopped_by(PointerButton::Primary) {
        match st.drag.take() {
            Some(Drag::Move { .. }) | Some(Drag::Handle { .. }) | Some(Drag::Part { .. }) | Some(Drag::Size { .. }) => {
                finish(def, m);
            }
            Some(Drag::Box { from }) => {
                if let Some(to) = hover {
                    let (a, b) = (c.sub(from), c.sub(to));
                    let mn = [a[0].min(b[0]), a[1].min(b[1])];
                    let mx = [a[0].max(b[0]), a[1].max(b[1])];
                    let got = ops::in_rect_where(def, mn, mx, m, |it| ops::editable(def, it, view));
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
            if let Some(hd) = ops::handle_at(def, &st.sel, c.sub(p), tol) {
                st.handle = Some(hd);
            } else {
                st.handle = None;
                match ops::hit_where(def, c.sub(p), tol, m, |it| ops::editable(def, it, view)) {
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
    // A double-click on a segment (or a line) selects its whole chain of lines and polylines.
    if resp.double_clicked_by(PointerButton::Primary) {
        if let Some(p) = resp.interact_pointer_pos() {
            if let Some(Item::Seg(gi, _) | Item::Graphic(gi)) = ops::hit_where(def, c.sub(p), tol, m, |it| ops::editable(def, it, view)) {
                st.sel = ops::chain_of(def, gi).into_iter().map(Item::Graphic).collect();
                st.handle = None;
            }
        }
    }
}

/// Whether `it` is part of the selection: itself, or a segment of a polyline selected whole (a press on it moves the
/// whole selection).
fn is_selected(st: &CanvasState, it: Item) -> bool {
    st.sel.contains(&it) || matches!(it, Item::Seg(gi, _) if st.sel.contains(&Item::Graphic(gi)))
}

/// The grid a move snaps to: whole U when the selection has a pin, else the shape grid.
fn move_grid(def: &SymbolDef, items: &[Item], shape_grid: f32) -> f32 {
    if items.iter().any(|it| matches!(it, Item::Pin(i) if *i < def.pins.len())) {
        1.0
    } else {
        shape_grid
    }
}

/// A click with a placing tool at the point `at` (sub-units, unsnapped).
fn place_click(st: &mut CanvasState, def: &mut SymbolDef, at: [f32; 2], m: &dyn Measure) -> Option<String> {
    let before = def.clone();
    let view = view_of(st, def);
    let grid = if st.tool == Tool::Pin { 1.0 } else { st.snap_step() };
    let at = ops::snap_pt(at, grid);
    let mut placed: Option<Item> = None;
    match st.tool {
        Tool::Select => {}
        Tool::Pin => placed = Some(ops::add_pin_dir(def, at, st.pin_dir)),
        Tool::Text => placed = Some(ops::add_text(def, at, "Text", st.text_rot)),
        Tool::Line => {
            // Each click adds a corner; a click on the first point closes the line into a polygon (not filled: the
            // fill is in its Properties), three points at least. A repeated point is not added. Esc, Enter, a right
            // click or a double click ends it open (`finish_chain`).
            if st.anchor.len() >= 3 && st.anchor[0] == at {
                let pts = std::mem::take(&mut st.anchor);
                placed = Some(ops::add_closed_line(def, pts));
            } else if st.anchor.last() != Some(&at) && !(st.anchor.len() == 2 && st.anchor[0] == at) {
                st.anchor.push(at);
            }
        }
        Tool::Bezier => {
            // A click on the last point (a double click, or the same spot twice) ends the chain, as on the sheet.
            if st.anchor.last() == Some(&at) {
                finish_chain(st, def, m);
            } else {
                st.anchor.push(at);
            }
        }
        Tool::Ellipse => match st.anchor.first().copied() {
            None => st.anchor = vec![at],
            Some(c) => {
                let r = [(at[0] - c[0]).abs(), (at[1] - c[1]).abs()];
                if r[0] > 0.0 && r[1] > 0.0 {
                    placed = Some(ops::add_ellipse(def, c, r));
                }
                st.anchor.clear();
            }
        },
        Tool::EllArc => {
            // The centre, a point that sets the x radius, one that sets the y radius, the start point, then the end
            // point (as the schematic's tool).
            let n = st.anchor.len();
            if n < 4 {
                let ok = match n {
                    1 => at[0] != st.anchor[0][0],
                    2 => at[1] != st.anchor[0][1],
                    _ => true,
                };
                if ok {
                    st.anchor.push(at);
                }
            } else {
                let (c, r) = ell_radii(&st.anchor);
                if let Some(g) = ops::ell_arc_through(c, r, st.anchor[3], at) {
                    def.graphics.push(g);
                    placed = Some(Item::Graphic(def.graphics.len() - 1));
                }
                st.anchor.clear();
            }
        }
        Tool::Rect => match st.anchor.first().copied() {
            None => st.anchor = vec![at],
            Some(a) => {
                if a != at {
                    placed = Some(ops::add_rect(def, a, at));
                }
                st.anchor.clear();
            }
        },
        Tool::Circle => match st.anchor.first().copied() {
            None => st.anchor = vec![at],
            Some(c) => {
                let r = ((at[0] - c[0]).powi(2) + (at[1] - c[1]).powi(2)).sqrt();
                if r > 0.0 {
                    placed = Some(ops::add_circle(def, c, r));
                }
                st.anchor.clear();
            }
        },
        Tool::Arc => match st.anchor.len() {
            0 => st.anchor = vec![at],
            1 => st.anchor.push(at),
            _ => {
                let (c, s) = (st.anchor[0], st.anchor[1]);
                placed = ops::add_arc(def, c, s, at);
                st.anchor.clear();
            }
        },
    }
    if let Some(it) = placed {
        ops::set_item_part(def, it, view);
        st.sel = vec![it];
    }
    if def != &before {
        finish(def, m);
    }
    None
}

/// A double-click with a chain tool: its point is added (unless it repeats the last one) and the chain ends open.
fn chain_double_click(st: &mut CanvasState, def: &mut SymbolDef, at: [f32; 2], m: &dyn Measure) {
    place_click(st, def, at, m);
    finish_chain(st, def, m);
}

/// The centre and radii of an elliptical arc in progress: its centre, and the radii from its second (x) and third
/// (y) points.
fn ell_radii(anchor: &[[f32; 2]]) -> ([f32; 2], [f32; 2]) {
    let c = anchor[0];
    let rx = anchor.get(1).map_or(0.0, |p| (p[0] - c[0]).abs());
    let ry = anchor.get(2).map_or(0.0, |p| (p[1] - c[1]).abs());
    (c, [rx, ry])
}

/// Shows what a tool will place at the pointer: a pin or text under it, and the shape in progress.
fn preview(p: &Painter, c: Cam, st: &CanvasState, def: &SymbolDef, hover: Option<Pos2>) {
    let Some(h) = hover else { return };
    if st.tool == Tool::Select || st.drag.is_some() {
        return;
    }
    let grid = if st.tool == Tool::Pin { 1.0 } else { st.snap_step() };
    let at = ops::snap_pt(c.sub(h), grid);
    let ghost = Stroke::new(1.0_f32, Color32::from_white_alpha(140));
    p.circle_stroke(c.screen(at), 4.0, ghost);
    let v = c.view();
    let view = view_of(st, def);
    // A temporary symbol with the shape in progress, drawn as the symbol draws it.
    let mut tmp = SymbolDef {
        pins: vec![],
        graphics: vec![],
        ..def.clone()
    };
    let rubber = |a: [f32; 2]| SymGraphic::Line {
        a,
        b: at,
        stroke: SymStroke::Line,
        style: SymStyle::default(),
    };
    let mut shapes: Vec<SymGraphic> = vec![];
    match st.tool {
        Tool::Pin => {
            let mut pin = ops::new_pin_dir(def, at, st.pin_dir);
            pin.part = view;
            tmp.pins.push(pin);
        }
        Tool::Line => {
            if !st.anchor.is_empty() {
                let mut pts = st.anchor.clone();
                pts.push(at);
                shapes.push(SymGraphic::Polyline {
                    pts,
                    stroke: SymStroke::Line,
                    style: SymStyle::default(),
                });
            }
        }
        Tool::Bezier => {
            // The curve so far and its control polygon to the pointer.
            if !st.anchor.is_empty() {
                let mut pts = st.anchor.clone();
                pts.push(at);
                if crate::model::bezier_len(pts.len()) >= 4 {
                    shapes.push(SymGraphic::Bezier {
                        pts: pts.clone(),
                        style: SymStyle::default(),
                    });
                }
                shapes.push(SymGraphic::Polyline {
                    pts,
                    stroke: SymStroke::Line,
                    style: SymStyle {
                        line_color: Some([0x80, 0x80, 0x80, 0xa0]),
                        ..SymStyle::default()
                    },
                });
            }
        }
        Tool::Rect => {
            if let Some(a) = st.anchor.first() {
                shapes.push(SymGraphic::Rect {
                    min: [a[0].min(at[0]), a[1].min(at[1])],
                    max: [a[0].max(at[0]), a[1].max(at[1])],
                    filled: false,
                    r: 0.0,
                    style: SymStyle::default(),
                });
            }
        }
        Tool::Ellipse => {
            if let Some(c0) = st.anchor.first() {
                shapes.push(SymGraphic::Ellipse {
                    c: *c0,
                    r: [(at[0] - c0[0]).abs(), (at[1] - c0[1]).abs()],
                    filled: false,
                    style: SymStyle::default(),
                });
            }
        }
        Tool::EllArc => match st.anchor.len() {
            0 => {}
            1 => shapes.push(rubber(st.anchor[0])),
            2 | 3 => {
                // The ellipse with the radii so far, the pointer setting the next one.
                let mut pts = st.anchor.clone();
                if pts.len() == 2 {
                    pts.push(at);
                }
                let (c0, r) = ell_radii(&pts);
                shapes.push(SymGraphic::Ellipse {
                    c: c0,
                    r,
                    filled: false,
                    style: SymStyle {
                        line_color: Some([0x80, 0x80, 0x80, 0xa0]),
                        ..SymStyle::default()
                    },
                });
            }
            _ => {
                let (c0, r) = ell_radii(&st.anchor);
                if let Some(g) = ops::ell_arc_through(c0, r, st.anchor[3], at) {
                    shapes.push(g);
                }
            }
        },
        Tool::Circle => {
            if let Some(c0) = st.anchor.first() {
                let r = ((at[0] - c0[0]).powi(2) + (at[1] - c0[1]).powi(2)).sqrt();
                shapes.push(SymGraphic::Circle {
                    c: *c0,
                    r,
                    filled: false,
                    style: SymStyle::default(),
                });
            }
        }
        Tool::Arc => match st.anchor.len() {
            1 => shapes.push(rubber(st.anchor[0])),
            2 => {
                if let Some(g) = ops::arc_through(st.anchor[0], st.anchor[1], at) {
                    shapes.push(g);
                }
            }
            _ => {}
        },
        Tool::Text => tmp.graphics.push(SymGraphic::Text {
            pos: at,
            text: "Text".into(),
            size: ops::TEXT_SIZE,
            align: TextAlign::LeftCenter,
            style: None,
            part: view,
            rot: st.text_rot,
            upright: false,
        }),
        Tool::Select => {}
    }
    tmp.graphics.extend(shapes);
    draw_symbol(p, &v, &tmp, pos2(0.0, 0.0), 0, &ink_of(def), &def.default_value);
}

/// The selection colour of the schematic (its selected objects and their handles).
const SCH_SELECT: Color32 = Color32::from_rgb(0x00, 0xa0, 0x40);

/// A length in U as text ("2.54 U" style: up to three decimals, no trailing zeros). The symbol editors show U, not a
/// length: a symbol fits any schematic, whatever size its unit has (the sheet's "1 U =").
fn u_text(u: f32) -> String {
    let t = format!("{u:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    format!("{t} U")
}

/// A drag field for a length in U. True when the value changed.
fn u_drag(ui: &mut egui::Ui, u: &mut f32, speed_u: f64, lo: f32, hi: f32) -> bool {
    ui.add(egui::DragValue::new(u).speed(speed_u).range(lo..=hi).max_decimals(3).suffix(" U"))
        .changed()
}

/// The handles of the selected graphics: a small square at each point, filled when it is the selected handle.
fn draw_handles(p: &Painter, c: Cam, st: &CanvasState, def: &SymbolDef) {
    for it in &st.sel {
        for (gi, h, at) in ops::item_handles(def, *it) {
            let r = Rect::from_center_size(c.screen(at), vec2(6.0, 6.0));
            let fill = if st.handle == Some((gi, h)) { SCH_SELECT } else { Color32::WHITE };
            p.rect_filled(r, 0.0, fill);
            p.rect_stroke(r, 0.0, Stroke::new(1.0_f32, SCH_SELECT), egui::StrokeKind::Outside);
        }
    }
}

/// Grid dots at each U (and at the shape grid when it is not too fine), thinned when they would be too close.
fn draw_grid(p: &Painter, c: Cam, rect: Rect, shape_grid: f32) {
    let dot = Color32::from_rgba_unmultiplied(0x30, 0x2e, 0x20, 0x9a);
    let fine = Color32::from_rgba_unmultiplied(0x30, 0x2e, 0x20, 0x4a);
    let to_u = |s: Pos2| {
        let v = (s - c.origin) / c.zoom;
        (v.x, v.y)
    };
    let (a, b) = (to_u(rect.min), to_u(rect.max));
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    let draw = |step: f32, col: Color32, min_px: f32| {
        let px = step * c.zoom;
        if px < min_px {
            return;
        }
        let (ix0, iy0) = ((x0 / step).floor() as i64, (y0 / step).floor() as i64);
        let nx = ((x1 - x0) / step).ceil() as i64 + 2;
        let ny = ((y1 - y0) / step).ceil() as i64 + 2;
        if nx * ny > 80_000 {
            return;
        }
        for ix in ix0..ix0 + nx {
            for iy in iy0..iy0 + ny {
                let s = c.origin + vec2(ix as f32 * step * c.zoom, iy as f32 * step * c.zoom);
                if rect.contains(s) {
                    p.rect_filled(Rect::from_center_size(s, vec2(1.5, 1.5)), 0.0, col);
                }
            }
        }
    };
    if shape_grid < 1.0 {
        draw(shape_grid, fine, 9.0);
    }
    draw(1.0, dot, 6.0);
}

/// The properties of the selection in the Properties panel: the symbol's own when nothing is selected. The fields are
/// applied at once; an edit becomes one undo step when the pointer and the keyboard let go.
pub(super) fn props(ui: &mut egui::Ui, key: &str, def: &mut SymbolDef) -> Option<String> {
    let ctx = ui.ctx().clone();
    let painter = ui.painter().clone();
    let m = Painted(&painter);
    with_state(&ctx, key, |st| with_target(st, def, |st, d| props_in(ui, st, d, &m)))
}

fn props_in(ui: &mut egui::Ui, st: &mut CanvasState, def: &mut SymbolDef, m: &dyn Measure) -> Option<String> {
    let mut msg = None;
    st.sel.retain(|it| ops::valid(def, *it));
    let snapshot = def.clone();
    match st.sel.len() {
        0 => {
            ui.label(ui_kit::bold_text("Symbol"));
            ui.weak(format!(
                "{} pins, {} graphics. Select an object on the canvas to edit it.",
                def.pins.len(),
                def.graphics.len()
            ));
            ui.add_space(6.0);
            ui_kit::prop_row(ui, "Shape grid", |ui| {
                crate::ui_kit::combo(ui, "libdoc_sym_props_grid", u_text(st.shape_grid), crate::ui_kit::ComboW::Medium, |ui| {
                    for g in SHAPE_GRIDS {
                        ui.selectable_value(&mut st.shape_grid, g, u_text(g));
                    }
                });
            });
            ui.weak("Pins snap to whole U; shapes to the shape grid. Space turns, Delete removes.");
        }
        1 => match st.sel[0] {
            Item::Pin(i) => msg = pin_props(ui, def, i),
            Item::Graphic(i) | Item::Seg(i, _) => graphic_props(ui, def, i, m),
        },
        _ => {
            let sel = st.sel.clone();
            msg = multi_props(ui, &sel, def, m);
        }
    }
    if st.sel.len() == 1 {
        let it = st.sel[0];
        part_row(ui, st, def, it);
    }
    if *def != snapshot && !ui.ctx().is_using_pointer() && !ui.ctx().wants_keyboard_input() {
        finish(def, m);
    }
    msg
}

/// The fields of one pin.
fn pin_props(ui: &mut egui::Ui, def: &mut SymbolDef, i: usize) -> Option<String> {
    let mut msg = None;
    let mut number = def.pins[i].number.clone();
    ui.label(ui_kit::bold_text(format!("Pin {number}")));
    ui_kit::prop_row(ui, "Number", |ui| ui.add(egui::TextEdit::singleline(&mut number).desired_width(120.0)));
    if number != def.pins[i].number {
        if let Err(e) = ops::set_pin_number(def, i, &number) {
            msg = Some(e);
        }
    }
    let p = &mut def.pins[i];
    ui_kit::prop_row(ui, "Name", |ui| ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(160.0)));
    ui_kit::prop_row(ui, "Electrical type", |ui| {
        crate::ui_kit::combo(
            ui,
            ("libdoc_sym_pin_type", i),
            lib_edit::pin_type_name(p.ptype),
            crate::ui_kit::ComboW::Medium,
            |ui| {
                for t in PIN_TYPES {
                    ui.selectable_value(&mut p.ptype, t, lib_edit::pin_type_name(t));
                }
            },
        );
    });
    ui_kit::prop_row(ui, "Length", |ui| {
        let mut u = p.len / UNIT;
        if u_drag(ui, &mut u, 0.1, 0.0, 20.0) {
            p.len = u * UNIT;
        }
    });
    ui_kit::prop_row(ui, "Direction", |ui| {
        crate::ui_kit::combo(
            ui,
            ("libdoc_sym_pin_dir", i),
            PIN_DIRS[(p.dir % 4) as usize],
            crate::ui_kit::ComboW::Medium,
            |ui| {
                for (d, name) in PIN_DIRS.iter().enumerate() {
                    ui.selectable_value(&mut p.dir, d as u8, *name);
                }
            },
        );
    });
    ui_kit::prop_row(ui, "Show number", |ui| ui.checkbox(&mut p.show_number, "On the sheet"));
    ui_kit::prop_row(ui, "Show name", |ui| ui.checkbox(&mut p.show_name, "On the sheet"));
    ui_kit::prop_row(ui, "Part", |ui| ui.add(egui::DragValue::new(&mut p.part).range(0..=8)));
    ui_kit::prop_row(ui, "X", |ui| {
        let mut u = p.pos[0] / UNIT;
        if u_drag(ui, &mut u, 0.1, -1000.0, 1000.0) {
            p.pos[0] = u * UNIT;
        }
    });
    ui_kit::prop_row(ui, "Y", |ui| {
        let mut u = p.pos[1] / UNIT;
        if u_drag(ui, &mut u, 0.1, -1000.0, 1000.0) {
            p.pos[1] = u * UNIT;
        }
    });
    msg
}

/// The kind a selected object counts as in a multi-selection: the fields of one kind are shared by all of its objects.
fn kind_of(def: &SymbolDef, it: Item) -> &'static str {
    match it {
        Item::Pin(_) => "pin",
        Item::Seg(..) => "line",
        Item::Graphic(i) => match def.graphics.get(i) {
            Some(SymGraphic::Line { .. } | SymGraphic::Polyline { .. }) => "line",
            Some(SymGraphic::Circle { .. }) => "circle",
            Some(SymGraphic::Rect { .. }) => "rect",
            Some(SymGraphic::Text { .. }) => "text",
            _ => "shape",
        },
    }
}

/// A colour over several objects: the picker (from the default while they differ) and "—" when they differ, with a
/// button back to the schematic's colour. `cur` is the shared colour: None = mixed, Some(None) = the default. Returns
/// the colour picked when it changed (None inside = the default).
fn colour_multi(ui: &mut egui::Ui, id: &str, cur: Option<Option<[u8; 4]>>, default: Color32) -> Option<Option<[u8; 4]>> {
    let mut out = None;
    ui.push_id(id, |ui| {
        let mut col = cur.flatten().unwrap_or(default.to_array());
        if ui_kit::colour_pick_rgba(ui, &mut col, eframe::egui::color_picker::Alpha::OnlyBlend) {
            out = Some(Some(col));
        }
        match cur {
            None => {
                ui.weak(MIXED);
            }
            Some(None) => {
                ui.weak("Default");
            }
            Some(Some(_)) => {
                if ui.small_button("Default").clicked() {
                    out = Some(None);
                }
            }
        }
    });
    out
}

/// The Properties of several selected objects: the location of the selection (its box's corner; typing a value moves
/// the whole selection), then the fields the objects share: the width, line and fill colours and the fill of the
/// graphics; the kind's own fields when they are all of one kind (lines: stroke; circles: radius; texts: height, look;
/// pins: type, length, direction). A field shows "—" where the objects differ, and an edit applies to every object it
/// fits. Returns None (a message is for refusals only); the owner records the change as an undo step.
fn multi_props(ui: &mut egui::Ui, sel: &[Item], def: &mut SymbolDef, m: &dyn Measure) -> Option<String> {
    ui.label(ui_kit::bold_text(format!("{} objects selected", sel.len())));
    ui.weak(format!("A \"{MIXED}\" field holds different values; a change applies to all selected objects."));
    ui.add_space(4.0);
    let mut changed = false;
    if let Some((mn, _)) = ops::items_box(def, sel, m) {
        let (x, y) = xy_row(ui, "sym_multi_loc", "Location", Some(mn[0] / UNIT), Some(mn[1] / UNIT), " U", 3);
        let d = [x.map_or(0.0, |v| v * UNIT - mn[0]), y.map_or(0.0, |v| v * UNIT - mn[1])];
        if d != [0.0, 0.0] {
            ops::move_items(def, sel, d);
            changed = true;
        }
    }
    // The graphics with a style (texts have none) and the fillable ones among them.
    let gis = ops::graphics_of(sel);
    let styled: Vec<usize> = gis
        .iter()
        .copied()
        .filter(|gi| def.graphics.get(*gi).and_then(ops::style_of).is_some())
        .collect();
    let fillable: Vec<usize> = styled.iter().copied().filter(|gi| def.graphics.get(*gi).is_some_and(ops::fillable)).collect();
    if !styled.is_empty() {
        // The shared values first (owned), so the edits below may borrow the definition.
        let (width, line_c, fill, fill_c) = {
            let style = |gi: &usize| def.graphics.get(*gi).and_then(ops::style_of);
            (
                common(styled.iter().map(|gi| style(gi).and_then(|s| s.width))),
                common(styled.iter().map(|gi| style(gi).and_then(|s| s.line_color))),
                common(fillable.iter().filter_map(|gi| def.graphics.get(*gi).map(ops::fill_mode_of))),
                common(fillable.iter().map(|gi| style(gi).and_then(|s| s.fill_color))),
            )
        };
        let mut width_pick: Option<Option<f32>> = None;
        ui_kit::prop_row(ui, "Width", |ui| {
            if width == Some(None) {
                ui.weak("Default");
                if ui.small_button("Set").clicked() {
                    width_pick = Some(Some(0.1));
                }
            } else {
                if let Some(w) = MixedF32::new("sym_multi_w", width.flatten()).suffix(" U").decimals(3).range(0.0, 5.0).show(ui) {
                    width_pick = Some(Some(w));
                }
                if ui.small_button("Default").clicked() {
                    width_pick = Some(None);
                }
            }
        });
        if let Some(w) = width_pick {
            changed |= ops::set_width(def, &styled, w);
        }
        let mut line_pick = None;
        ui_kit::prop_row(ui, "Line colour", |ui| {
            line_pick = colour_multi(ui, "sym_multi_line", line_c, body_line_default())
        });
        if let Some(c) = line_pick {
            changed |= ops::set_line_colour(def, &styled, c);
        }
        if !fillable.is_empty() {
            let opts = [
                (FillMode::None, "None".to_string()),
                (FillMode::Body, "Body".to_string()),
                (FillMode::Border, "Border".to_string()),
            ];
            let mut fill_pick = None;
            ui_kit::prop_row(ui, "Fill", |ui| fill_pick = MixedChoice::new("sym_multi_fill", fill, &opts).show(ui));
            if let Some(mode) = fill_pick {
                changed |= ops::set_fill_mode(def, &fillable, mode);
            }
            let mut fill_c_pick = None;
            ui_kit::prop_row(ui, "Fill colour", |ui| {
                fill_c_pick = colour_multi(ui, "sym_multi_fillc", fill_c, body_fill_default())
            });
            if let Some(c) = fill_c_pick {
                changed |= ops::set_fill_colour(def, &fillable, c);
            }
        }
    }
    let kind = common(sel.iter().map(|it| kind_of(def, *it)));
    match kind {
        Some("line") => {
            let stroke = common(gis.iter().filter_map(|gi| match def.graphics.get(*gi) {
                Some(SymGraphic::Line { stroke, .. } | SymGraphic::Polyline { stroke, .. }) => Some(*stroke),
                _ => None,
            }));
            let opts = [
                (SymStroke::Line, "Normal".to_string()),
                (SymStroke::Thick14, "Thick 1.4".to_string()),
                (SymStroke::Thick16, "Thick 1.6".to_string()),
            ];
            let mut pick = None;
            ui_kit::prop_row(ui, "Stroke", |ui| pick = MixedChoice::new("sym_multi_stroke", stroke, &opts).show(ui));
            if let Some(s) = pick {
                changed |= ops::set_stroke(def, &gis, s);
            }
        }
        Some("circle") => {
            let radius = common(gis.iter().filter_map(|gi| match def.graphics.get(*gi) {
                Some(SymGraphic::Circle { r, .. }) => Some(*r / UNIT),
                _ => None,
            }));
            let mut v = None;
            ui_kit::prop_row(ui, "Radius", |ui| {
                v = MixedF32::new("sym_multi_r", radius).suffix(" U").decimals(3).range(0.01, 1000.0).show(ui)
            });
            if let Some(v) = v {
                changed |= ops::set_radius(def, &gis, v * UNIT);
            }
        }
        Some("rect") => {
            let radius = common(gis.iter().filter_map(|gi| match def.graphics.get(*gi) {
                Some(SymGraphic::Rect { r, .. }) => Some(*r / UNIT),
                _ => None,
            }));
            let mut v = None;
            ui_kit::prop_row(ui, "Corner radius", |ui| {
                v = MixedF32::new("sym_multi_rr", radius).suffix(" U").decimals(3).range(0.0, 1000.0).show(ui)
            });
            if let Some(v) = v {
                changed |= ops::set_corner_radius(def, &gis, v * UNIT);
            }
        }
        Some("text") => {
            let texts: Vec<usize> = gis.clone();
            let size = common(texts.iter().filter_map(|gi| match def.graphics.get(*gi) {
                Some(SymGraphic::Text { size, .. }) => Some(*size),
                _ => None,
            }));
            let mut v = None;
            ui_kit::prop_row(ui, "Text Height", |ui| {
                v = MixedF32::new("sym_multi_size", size).decimals(2).range(0.1, 1000.0).show(ui)
            });
            if let Some(v) = v {
                changed |= ops::set_text_size(def, &texts, v);
            }
            let looks: Vec<TextStyle> = texts.iter().filter_map(|gi| def.graphics.get(*gi).and_then(ops::text_look)).collect();
            changed |= text_look_rows(ui, def, &texts, &looks);
        }
        Some("pin") => {
            let pins = ops::pins_of(sel);
            changed |= pin_multi_rows(ui, def, &pins);
        }
        _ => {}
    }
    if changed {
        finish(def, m);
    }
    // No message: the edit is a change of the definition, which the owner's undo records by comparing snapshots.
    None
}

/// The look rows of several texts: Font, Style, Colour and Anchor, each "—" where the texts differ, and a change
/// writes its own field to every text. True when a text changed.
fn text_look_rows(ui: &mut egui::Ui, def: &mut SymbolDef, texts: &[usize], looks: &[TextStyle]) -> bool {
    let sh = shared_look(looks);
    let mut changed = false;
    ui.add_space(4.0);
    ui.label(ui_kit::bold_text("Text style"));
    let opts = [(false, "Default".to_string()), (true, "Mono".to_string())];
    let mut mono = None;
    ui_kit::prop_row(ui, "Font", |ui| mono = MixedChoice::new("sym_multi_font", sh.mono, &opts).show(ui));
    if let Some(mono) = mono {
        changed |= ops::edit_looks(def, texts, |s| {
            s.font = if mono {
                crate::canvas::text_style_ui::MONO.to_string()
            } else {
                String::new()
            }
        });
    }
    let (mut bold, mut italic) = (None, None);
    ui_kit::prop_row(ui, "Style", |ui| {
        ui.horizontal(|ui| {
            bold = MixedCheck::new("sym_multi_bold", sh.bold).show(ui);
            ui.label("Bold");
            italic = MixedCheck::new("sym_multi_italic", sh.italic).show(ui);
            ui.label("Italic");
        });
    });
    if let Some(b) = bold {
        changed |= ops::edit_looks(def, texts, |s| s.bold = b);
    }
    if let Some(i) = italic {
        changed |= ops::edit_looks(def, texts, |s| s.italic = i);
    }
    let mut own = None;
    let mut picked: Option<[u8; 4]> = None;
    ui_kit::prop_row(ui, "Colour", |ui| {
        ui.horizontal(|ui| {
            own = MixedCheck::new("sym_multi_own", sh.own).show(ui);
            match (sh.own, sh.colour) {
                (Some(true), Some(c)) => {
                    let mut col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
                    if ui_kit::colour_pick(ui, &mut col, eframe::egui::color_picker::Alpha::Opaque) {
                        picked = Some(col.to_srgba_unmultiplied());
                    }
                }
                (None, _) | (Some(true), None) => {
                    ui.weak(MIXED);
                }
                _ => {}
            }
        });
    });
    if let Some(on) = own {
        changed |= ops::edit_looks(def, texts, |s| s.color = on.then(|| s.color.unwrap_or([0x00, 0x00, 0x00, 0xff])));
    }
    if let Some(c) = picked {
        changed |= ops::edit_looks(def, texts, |s| s.color = Some(c));
    }
    let (mut al, mut va) = (looks[0].align, looks[0].valign);
    let mut moved = false;
    ui_kit::prop_row(ui, "Anchor", |ui| {
        ui.horizontal(|ui| {
            if sh.align.is_none() || sh.valign.is_none() {
                ui.weak(MIXED);
            }
            moved = ui_kit::anchor_grid(ui, &mut al, &mut va);
        });
    });
    if moved {
        changed |= ops::edit_looks(def, texts, |s| {
            s.align = al;
            s.valign = va;
        });
    }
    changed
}

/// The fields the selected pins share: electrical type, length (U) and direction, each "—" where they differ.
fn pin_multi_rows(ui: &mut egui::Ui, def: &mut SymbolDef, pins: &[usize]) -> bool {
    let mut changed = false;
    let ptype = common(pins.iter().filter_map(|i| def.pins.get(*i).map(|p| p.ptype)));
    let opts: Vec<(PinType, String)> = PIN_TYPES.iter().map(|t| (*t, lib_edit::pin_type_name(*t).to_string())).collect();
    let mut t_pick = None;
    ui_kit::prop_row(ui, "Electrical type", |ui| t_pick = MixedChoice::new("sym_multi_ptype", ptype, &opts).show(ui));
    if let Some(t) = t_pick {
        changed |= ops::edit_pins(def, pins, |p| ops::set_if(&mut p.ptype, t));
    }
    let len = common(pins.iter().filter_map(|i| def.pins.get(*i).map(|p| p.len / UNIT)));
    let mut len_pick = None;
    ui_kit::prop_row(ui, "Length", |ui| {
        len_pick = MixedF32::new("sym_multi_plen", len).suffix(" U").decimals(3).range(0.0, 20.0).show(ui)
    });
    if let Some(v) = len_pick {
        changed |= ops::edit_pins(def, pins, |p| ops::set_if(&mut p.len, v * UNIT));
    }
    let dir_opts: Vec<(u8, String)> = PIN_DIRS.iter().enumerate().map(|(d, name)| (d as u8, name.to_string())).collect();
    let dir = common(pins.iter().filter_map(|i| def.pins.get(*i).map(|p| p.dir % 4)));
    let mut d_pick = None;
    ui_kit::prop_row(ui, "Direction", |ui| d_pick = MixedChoice::new("sym_multi_pdir", dir, &dir_opts).show(ui));
    if let Some(d) = d_pick {
        changed |= ops::edit_pins(def, pins, |p| ops::set_if(&mut p.dir, d));
    }
    changed
}

/// The context key of the rect of the "Keep upright at its point" box of the text Properties (for the tests that click it).
pub(super) const UPRIGHT_RECT_KEY: &str = "sym_text_upright_rect";

/// "Keep upright at its point" set to `on` for a text. Turning it on moves the text's point to the centre of its box as
/// drawn (`centre`, when known) and anchors the text there, centred and unturned, so nothing moves on the canvas and the
/// point is the fixed point the sheet turns with the symbol. Turning it off keeps that centred anchor.
fn set_upright(pos: &mut [f32; 2], align: &mut TextAlign, style: &mut Option<TextStyle>, rot: &mut u8, upright: &mut bool, on: bool, centre: Option<[f32; 2]>) {
    *upright = on;
    if !on {
        return;
    }
    if let Some(c) = centre {
        *pos = c;
    }
    let (h, v) = crate::sheet::part_text::UPRIGHT_ANCHOR;
    let st = style.get_or_insert_with(TextStyle::default);
    if (st.align, st.valign) != (h, v) {
        (st.align, st.valign) = (h, v);
    }
    if *align != TextAlign::CenterCenter {
        *align = TextAlign::CenterCenter;
    }
    if *rot != 0 {
        *rot = 0;
    }
}

/// The fields of one graphic: its kind, width, fill and colours; a text's content, size and alignment.
fn graphic_props(ui: &mut egui::Ui, def: &mut SymbolDef, i: usize, m: &dyn Measure) {
    // The text's box centre as the canvas draws it, for "Keep upright at its point" (taken before the text is borrowed).
    let centre = ops::text_outline(def, Item::Graphic(i), m).map(|(c, _)| [(c[0][0] + c[2][0]) / 2.0, (c[0][1] + c[2][1]) / 2.0]);
    let value = def.default_value.clone();
    let Some(g) = def.graphics.get_mut(i) else { return };
    if let SymGraphic::Text {
        text,
        size,
        align,
        style,
        rot,
        pos,
        upright,
        ..
    } = g
    {
        ui.label(ui_kit::bold_text("Text"));
        // The schematic's text rows: the size in sheet units, the turn in quarter turns. The first change makes the
        // style; the legacy alignment follows the anchor so a text without a style keeps its nearest place.
        let legacy = text_anchor(*align, None);
        let mut xy = |ui: &mut egui::Ui| {
            let mut u = [pos[0] / UNIT, pos[1] / UNIT];
            let ch = u_drag(ui, &mut u[0], 0.1, -1000.0, 1000.0) | u_drag(ui, &mut u[1], 0.1, -1000.0, 1000.0);
            if ch {
                *pos = [u[0] * UNIT, u[1] * UNIT];
            }
            ch
        };
        if crate::canvas::text_style_ui::TextEditor::new(("sym_text", i), style, legacy, crate::canvas::text_style_ui::HeightUnit::Sheet)
            .text(crate::canvas::text_style_ui::TextSrc::Line(text))
            .height(crate::canvas::text_style_ui::HeightSrc::Value(size))
            .rotation(crate::canvas::text_style_ui::RotSrc::Quarter(rot))
            .xy(&mut xy)
            .show(ui)
        {
            if let Some(s) = style {
                *align = legacy_text_align(s.align, s.valign);
            }
        }
        let mut keep = *upright;
        ui_kit::prop_row(ui, "Fixed point", |ui| {
            let r = ui.checkbox(&mut keep, "Keep upright at its point").on_hover_text(
                "The centre of the text stays at its point of the symbol when the symbol is rotated or mirrored, \
                 and the text is always drawn upright, facing the reader.",
            );
            ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new(UPRIGHT_RECT_KEY), r.rect));
        });
        if keep != *upright {
            set_upright(pos, align, style, rot, upright, keep, centre);
        } else if *upright {
            // Kept upright: the text stays centred on its point and unturned whatever the rows above were set to. A text
            // that is not centred yet (set so in a file) is centred on the point the sheet draws it at, so it stays put.
            let fixed = crate::sheet::part_text::upright_point(*pos, &text.replace("{value}", &value), *size, *align, style.as_ref(), *rot);
            set_upright(pos, align, style, rot, upright, true, Some(fixed));
        }
        if *upright {
            ui.weak("Centred on its point and upright: it turns with the symbol and always faces the reader.");
        }
        return;
    }
    let (name, closed) = match g {
        SymGraphic::Line { .. } => ("Line", false),
        SymGraphic::Polyline { .. } => ("Polyline", false),
        SymGraphic::Polygon { .. } => ("Polygon", true),
        SymGraphic::Rect { .. } => ("Rectangle", true),
        SymGraphic::Circle { .. } => ("Circle", true),
        SymGraphic::Arc { .. } => ("Arc", false),
        SymGraphic::Ellipse { .. } => ("Ellipse", true),
        SymGraphic::EllArc { .. } => ("Elliptical Arc", false),
        SymGraphic::Bezier { .. } => ("Bezier", false),
        SymGraphic::Text { .. } => return,
    };
    let old_mode = ops::fill_mode_of(g);
    let mut mode = old_mode;
    ui.label(ui_kit::bold_text(name));
    {
        let Some(style) = ops::style_mut(g) else { return };
        ui_kit::prop_row(ui, "Width", |ui| width_row(ui, &mut style.width));
        if closed {
            ui_kit::prop_row(ui, "Fill", |ui| {
                for (m, label) in [(FillMode::None, "None"), (FillMode::Body, "Body"), (FillMode::Border, "Border")] {
                    if ui_kit::chip(ui, label, mode == m).clicked() {
                        mode = m;
                    }
                }
            });
            if mode == FillMode::Body {
                ui_kit::prop_row(ui, "Fill colour", |ui| colour_row(ui, &mut style.fill_color, body_fill_default()));
            }
        }
        ui_kit::prop_row(ui, "Line colour", |ui| colour_row(ui, &mut style.line_color, body_line_default()));
    }
    if closed && mode != old_mode {
        ops::set_fill(g, mode);
    }
    shape_rows(ui, g);
}

/// The size rows of a shape, in U: a rectangle's corner radius, an ellipse's radii, an elliptical arc's radii and
/// angles.
fn shape_rows(ui: &mut egui::Ui, g: &mut SymGraphic) {
    let u_row = |ui: &mut egui::Ui, label: &str, v: &mut f32, lo: f32| {
        ui_kit::prop_row(ui, label, |ui| {
            let mut u = *v / UNIT;
            if u_drag(ui, &mut u, 0.05, lo, 1000.0) {
                *v = u * UNIT;
            }
        });
    };
    match g {
        SymGraphic::Rect { r, .. } => u_row(ui, "Corner radius", r, 0.0),
        SymGraphic::Ellipse { r, .. } => {
            u_row(ui, "X radius", &mut r[0], 0.01);
            u_row(ui, "Y radius", &mut r[1], 0.01);
        }
        SymGraphic::EllArc { r, start_deg, end_deg, .. } => {
            u_row(ui, "X radius", &mut r[0], 0.01);
            u_row(ui, "Y radius", &mut r[1], 0.01);
            ui_kit::prop_row(ui, "Start angle", |ui| ui.add(egui::DragValue::new(start_deg).speed(1.0).suffix("°")));
            ui_kit::prop_row(ui, "End angle", |ui| ui.add(egui::DragValue::new(end_deg).speed(1.0).suffix("°")));
        }
        _ => {}
    }
}

/// The schematic's body fill and outline colours: what a colour shows while it is "Default".
fn body_fill_default() -> Color32 {
    SchColors::new(&Sheet::default()).body_fill
}

fn body_line_default() -> Color32 {
    SchColors::new(&Sheet::default()).body_line
}

/// The outline width in U: a value, or "Default" (the width of the stroke kind) with a button to set one.
pub(super) fn width_row(ui: &mut egui::Ui, width: &mut Option<f32>) {
    match width {
        Some(w) => {
            u_drag(ui, w, 0.01, 0.0, 5.0);
            if ui.small_button("Default").clicked() {
                *width = None;
            }
        }
        None => {
            ui.weak("Default");
            if ui.small_button("Set").clicked() {
                *width = Some(0.1);
            }
        }
    }
}

/// A colour of the style: its own, or the default (the schematic's colour) with a button to clear it.
pub(super) fn colour_row(ui: &mut egui::Ui, value: &mut Option<[u8; 4]>, default: Color32) {
    let mut col = value.unwrap_or(default.to_array());
    if ui_kit::colour_pick_rgba(ui, &mut col, egui::color_picker::Alpha::OnlyBlend) {
        *value = Some(col);
    }
    if value.is_some() {
        if ui.small_button("Default").clicked() {
            *value = None;
        }
    } else {
        ui.weak("Default");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{builtin_symbol, pin_name_place, pin_number_place, PinDef, TbAlign, TbVAlign, PIN_TEXT_SIZE};

    #[test]
    fn camera_maps_both_ways() {
        let c = Cam {
            origin: pos2(100.0, 200.0),
            zoom: 40.0,
        };
        let s = c.screen([25.0, -15.0]);
        let back = c.sub(s);
        assert!((back[0] - 25.0).abs() < 1e-3 && (back[1] + 15.0).abs() < 1e-3);
        // 40 points per U: one U is 40 points, ten sub-units.
        assert!((c.screen([10.0, 0.0]).x - 140.0).abs() < 1e-3);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut st = CanvasState {
            origin: pos2(10.0, 10.0),
            zoom: 50.0,
            ..CanvasState::default()
        };
        let p = pos2(120.0, 90.0);
        let before = cam(&st).sub(p);
        zoom_at(&mut st, p, 2.0);
        let after = cam(&st).sub(p);
        assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3);
    }

    #[test]
    fn the_parts_bar_wraps_into_columns_when_the_canvas_is_short() {
        let tall = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 600.0));
        assert_eq!(parts_grid(tall, 4), (4, 1), "a few tiles: one column");
        let short = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 160.0));
        let (rows, cols) = parts_grid(short, 12);
        assert!((1..12).contains(&rows), "the column is shorter than the tiles");
        assert!(cols >= 2 && rows * cols >= 12, "the rest go into more columns");
        assert!(parts_box_h(rows) <= short.height() - 2.0 * MARGIN, "the box stays in the canvas");
        let def = builtin_symbol("Resistor").unwrap();
        assert!(inner_rect(short, &def).width() < short.width(), "the view leaves room for the bar");
    }

    #[test]
    fn fit_puts_the_symbol_centre_in_the_canvas_centre() {
        let def = builtin_symbol("Integrated Circuit").unwrap();
        let mut st = CanvasState::default();
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        fit(&mut st, &def, rect, &ops::Estimate);
        assert!(st.zoom > ZOOM_MIN);
        let c = cam(&st);
        // The symbol's centre is the origin here, so it lands at the screen's centre.
        assert!(c.origin.distance(rect.center()) < 1e-2, "{:?}", c.origin);
        // The whole chip fits in the canvas.
        let (mn, mx) = ops::bounds(&def, &ops::Estimate).unwrap();
        assert!(rect.contains(c.screen(mn)) && rect.contains(c.screen(mx)));
    }

    #[test]
    fn the_grid_step_is_in_whole_units_for_pins() {
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        let st = CanvasState::default();
        assert_eq!(move_grid(&def, &[Item::Graphic(0)], st.snap_step()), 0.5);
        def.pins.push(ops::new_pin(&def, [0.0, 0.0]));
        assert_eq!(move_grid(&def, &[Item::Pin(0)], st.snap_step()), 1.0);
    }

    #[test]
    fn a_pin_placed_off_grid_lands_on_whole_units() {
        let mut st = CanvasState {
            tool: Tool::Pin,
            ..CanvasState::default()
        };
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        place_click(&mut st, &mut def, [13.0, -26.0], &ops::Estimate);
        assert_eq!(def.pins.len(), 1);
        assert_eq!(def.pins[0].pos, [10.0, -30.0]);
        assert_eq!(def.pins[0].number, "1");
        place_click(&mut st, &mut def, [40.0, 0.0], &ops::Estimate);
        assert_eq!(def.pins[1].number, "2");
    }

    #[test]
    fn a_rectangle_gets_the_body_fill_and_a_border_fill_when_asked() {
        let mut st = CanvasState {
            tool: Tool::Rect,
            shape_grid: 0.5,
            ..CanvasState::default()
        };
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        place_click(&mut st, &mut def, [0.0, 0.0], &ops::Estimate);
        place_click(&mut st, &mut def, [24.0, 12.0], &ops::Estimate);
        let SymGraphic::Rect { min, max, style, filled, .. } = &def.graphics[0] else {
            panic!("a rectangle")
        };
        assert_eq!((*min, *max), ([0.0, 0.0], [25.0, 10.0]), "the corners snap to the 0.5 U grid");
        assert!(*filled && style.fill_mode(*filled) == FillMode::Body);
        ops::set_fill(&mut def.graphics[0], FillMode::Border);
        assert!(matches!(&def.graphics[0], SymGraphic::Rect { style, .. } if style.fill_mode(false) == FillMode::Border));
    }

    #[test]
    fn a_circle_takes_its_radius_from_the_second_click() {
        let mut st = CanvasState {
            tool: Tool::Circle,
            shape_grid: 1.0,
            ..CanvasState::default()
        };
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        place_click(&mut st, &mut def, [0.0, 0.0], &ops::Estimate);
        place_click(&mut st, &mut def, [30.0, 40.0], &ops::Estimate);
        match &def.graphics[0] {
            SymGraphic::Circle { c, r, .. } => {
                assert_eq!(*c, [0.0, 0.0]);
                assert!((r - 50.0).abs() < 1e-3);
            }
            _ => panic!("a circle"),
        }
    }

    #[test]
    fn a_polyline_ends_with_enter_and_keeps_its_points() {
        let mut st = CanvasState {
            tool: Tool::Line,
            shape_grid: 1.0,
            ..CanvasState::default()
        };
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        for p in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]] {
            place_click(&mut st, &mut def, p, &ops::Estimate);
        }
        assert!(def.graphics.is_empty(), "nothing before Enter");
        finish_chain(&mut st, &mut def, &ops::Estimate);
        match &def.graphics[0] {
            SymGraphic::Polyline { pts, .. } => assert_eq!(pts.len(), 3),
            _ => panic!("a polyline"),
        }
    }

    #[test]
    fn props_pane_and_canvas_share_one_state_per_symbol() {
        let ctx = egui::Context::default();
        with_state(&ctx, "Sym", |st| st.tool = Tool::Rect);
        let t = with_state(&ctx, "Sym", |st| st.tool);
        assert_eq!(t, Tool::Rect);
        assert_eq!(with_state(&ctx, "Other", |st| st.tool), Tool::Select);
    }

    #[test]
    fn a_pin_is_placed_in_the_pending_direction() {
        // Space turns the pin about to be placed: the next pin points that way, the tip stays on the clicked point.
        let mut st = CanvasState {
            tool: Tool::Pin,
            pin_dir: 2,
            ..CanvasState::default()
        };
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        place_click(&mut st, &mut def, [20.0, 30.0], &ops::Estimate);
        assert_eq!((def.pins[0].dir, def.pins[0].pos), (2, [20.0, 30.0]));
    }

    #[test]
    fn a_handle_drag_is_one_undo_step_on_the_definition() {
        // The canvas commits a handle drag as one edit: the definition before, the one after.
        let mut def = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        ops::add_rect(&mut def, [0.0, 0.0], [10.0, 10.0]);
        let before = def.clone();
        assert!(ops::move_handle(&mut def, 0, ops::Handle::Corner(2), [20.0, 12.0]));
        let mut h = crate::history::Steps::default();
        h.record(before.clone());
        assert!(h.step_undo(&mut def));
        assert_eq!(def, before);
    }

    /// A pin pointing `dir`, tip at `at`, numbered "1" and named "CLK" (shown).
    fn named_pin(at: [f32; 2], dir: u8) -> PinDef {
        PinDef {
            number: "1".into(),
            name: "CLK".into(),
            ptype: PinType::Passive,
            pos: at,
            len: 10.0,
            dir,
            show_number: true,
            show_name: true,
            part: 0,
        }
    }

    /// The corners of a text as `sheet::text_style::paint` draws it (sub-units): its anchor on `at`, turned by `rot`
    /// quarter turns about the top-left corner, as the paint code does.
    fn drawn_corners(at: [f32; 2], size: [f32; 2], align: TbAlign, valign: TbVAlign, rot: u8) -> [[f32; 2]; 4] {
        use crate::sheet::text_style::{anchor_offset, angle, turn};
        let a = anchor_offset(align, valign, size[0], size[1]);
        let tl = egui::Vec2::new(at[0], at[1]) + turn(-a, rot);
        let (s, c) = angle(rot).sin_cos();
        [(0.0, 0.0), (size[0], 0.0), (size[0], size[1]), (0.0, size[1])].map(|(x, y)| {
            let p = tl + vec2(c * x - s * y, s * x + c * y);
            [p.x, p.y]
        })
    }

    #[test]
    fn a_pin_outline_is_its_line_number_and_name_at_every_direction_and_zoom() {
        let m = &ops::Estimate;
        for dir in 0..4u8 {
            for zoom in [40.0_f32, 160.0] {
                let mut d = SymbolDef {
                    pins: vec![],
                    graphics: vec![],
                    ..builtin_symbol("Resistor").unwrap()
                };
                d.pins.push(named_pin([20.0, -30.0], dir));
                let p = &d.pins[0];
                let c = Cam {
                    origin: pos2(300.0, 200.0),
                    zoom,
                };
                let (mn, mx) = ops::item_bounds(&d, Item::Pin(0), m).unwrap();
                let outline = selection_rect(c, mn, mx, 0.0);
                // What is drawn: the line, then the number and the name where `draw_symbol` places them.
                let dv = ops::dir_vec(dir);
                let mut drawn: Vec<[f32; 2]> = vec![p.pos, [p.pos[0] + dv[0] * p.len, p.pos[1] + dv[1] * p.len]];
                for (pl, text) in [(pin_number_place(p, 0), p.number.as_str()), (pin_name_place(p, 0), p.name.as_str())] {
                    let size = m.text(text, PIN_TEXT_SIZE, None);
                    drawn.extend(drawn_corners(pl.at, size, pl.align, pl.valign, pl.turned as u8));
                }
                let screen: Vec<Pos2> = drawn.iter().map(|q| c.screen(*q)).collect();
                let lo = screen.iter().fold(pos2(f32::MAX, f32::MAX), |a, q| pos2(a.x.min(q.x), a.y.min(q.y)));
                let hi = screen.iter().fold(pos2(f32::MIN, f32::MIN), |a, q| pos2(a.x.max(q.x), a.y.max(q.y)));
                assert!(
                    outline.min.distance(lo) < 1e-2 && outline.max.distance(hi) < 1e-2,
                    "dir {dir} zoom {zoom}: {outline:?} vs {lo:?}..{hi:?}"
                );
                // A click on a drawn point of the pin hits it.
                for q in drawn {
                    assert_eq!(ops::hit(&d, q, 0.5, m), Some(Item::Pin(0)), "dir {dir} zoom {zoom} at {q:?}");
                }
            }
        }
    }

    #[test]
    fn a_click_inside_a_pin_outline_takes_the_pin_and_one_outside_misses() {
        let m = &ops::Estimate;
        let mut d = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        d.pins.push(named_pin([0.0, 0.0], 0));
        let (mn, mx) = ops::item_bounds(&d, Item::Pin(0), m).unwrap();
        // A point just inside each corner and in the middle of the box (the empty space between line and labels).
        for q in [
            [mn[0] + 0.5, mn[1] + 0.5],
            [mx[0] - 0.5, mx[1] - 0.5],
            [(mn[0] + mx[0]) / 2.0, (mn[1] + mx[1]) / 2.0],
        ] {
            assert_eq!(ops::hit(&d, q, 0.5, m), Some(Item::Pin(0)), "{q:?}");
        }
        // Within a few points of the outline it still hits; further away it misses.
        assert_eq!(ops::hit(&d, [mx[0] + 0.8, mid(mn[1], mx[1])], 1.0, m), Some(Item::Pin(0)));
        assert_eq!(ops::hit(&d, [mx[0] + 3.0, mid(mn[1], mx[1])], 1.0, m), None);
        // The number and the name each take a click on their own text.
        let num = pin_number_place(&d.pins[0], 0);
        assert_eq!(ops::hit(&d, num.at, 0.5, m), Some(Item::Pin(0)));
    }

    fn mid(a: f32, b: f32) -> f32 {
        (a + b) / 2.0
    }

    /// A canvas state on a chain tool and an empty symbol.
    fn chain_state(tool: Tool) -> (CanvasState, SymbolDef) {
        let st = CanvasState {
            tool,
            shape_grid: 1.0,
            ..CanvasState::default()
        };
        (
            st,
            SymbolDef {
                pins: vec![],
                graphics: vec![],
                ..builtin_symbol("Resistor").unwrap()
            },
        )
    }

    fn points_of_chain(def: &SymbolDef, i: usize) -> Vec<[f32; 2]> {
        match &def.graphics[i] {
            SymGraphic::Polyline { pts, .. } | SymGraphic::Polygon { pts, .. } => pts.clone(),
            _ => panic!("a chain"),
        }
    }

    #[test]
    fn a_polyline_ends_on_a_double_click_with_no_repeated_point() {
        let m = &ops::Estimate;
        let (mut st, mut def) = chain_state(Tool::Line);
        place_click(&mut st, &mut def, [0.0, 0.0], m);
        place_click(&mut st, &mut def, [10.0, 0.0], m);
        // The double-click's own point repeats the last one: nothing is added twice, and two points are a line.
        chain_double_click(&mut st, &mut def, [10.0, 0.0], m);
        assert!(matches!(&def.graphics[0], SymGraphic::Line { a, b, .. } if *a == [0.0, 0.0] && *b == [10.0, 0.0]));
        assert!(st.anchor.is_empty());
        // A double-click at a new point adds it as the last point.
        let (mut st, mut def) = chain_state(Tool::Line);
        for p in [[0.0, 0.0], [10.0, 0.0]] {
            place_click(&mut st, &mut def, p, m);
        }
        chain_double_click(&mut st, &mut def, [10.0, 10.0], m);
        assert_eq!(points_of_chain(&def, 0), vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]);
    }

    #[test]
    fn escape_keeps_a_chain_with_its_points_and_drops_a_single_point() {
        let m = &ops::Estimate;
        // Two points: Esc ends a plain line; three points a polyline.
        let (mut st, mut def) = chain_state(Tool::Line);
        for p in [[0.0, 0.0], [10.0, 0.0]] {
            place_click(&mut st, &mut def, p, m);
        }
        escape(&mut st, &mut def, m);
        assert!(matches!(&def.graphics[0], SymGraphic::Line { .. }), "{:?}", def.graphics);
        assert!(st.anchor.is_empty() && st.tool == Tool::Line);
        for p in [[0.0, 20.0], [10.0, 20.0], [10.0, 30.0]] {
            place_click(&mut st, &mut def, p, m);
        }
        escape(&mut st, &mut def, m);
        assert_eq!(points_of_chain(&def, 1).len(), 3);
        // One point: Esc drops it; a second Esc with nothing in progress goes back to Select.
        let (mut st, mut def) = chain_state(Tool::Line);
        place_click(&mut st, &mut def, [0.0, 0.0], m);
        escape(&mut st, &mut def, m);
        assert!(def.graphics.is_empty() && st.anchor.is_empty() && st.tool == Tool::Line);
        escape(&mut st, &mut def, m);
        assert_eq!(st.tool, Tool::Select);
    }

    #[test]
    fn a_click_on_the_first_point_closes_the_chain() {
        let m = &ops::Estimate;
        // A line closed on its start: a polygon that is not filled.
        let (mut st, mut def) = chain_state(Tool::Line);
        for p in [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]] {
            place_click(&mut st, &mut def, p, m);
        }
        place_click(&mut st, &mut def, [0.0, 0.0], m);
        assert!(matches!(&def.graphics[0], SymGraphic::Polygon { pts, filled: false, .. } if pts.len() == 3));
        assert!(st.anchor.is_empty());
        assert_eq!(ops::fill_mode_of(&def.graphics[0]), FillMode::None);
        // The closed line is fillable: the Fill of its Properties fills it.
        assert!(ops::fillable(&def.graphics[0]));
        assert!(ops::set_fill_mode(&mut def, &[0], FillMode::Body));
        assert_eq!(ops::fill_mode_of(&def.graphics[0]), FillMode::Body);
        // With two points, a click on the first one is no corner (a line cannot fold back onto itself).
        let (mut st, mut def) = chain_state(Tool::Line);
        for p in [[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]] {
            place_click(&mut st, &mut def, p, m);
        }
        assert_eq!(st.anchor.len(), 2);
        assert!(def.graphics.is_empty());
    }

    #[test]
    fn the_selection_outline_lies_outside_the_shape_at_its_stroke_and_a_margin() {
        let m = &ops::Estimate;
        let mut d = SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..builtin_symbol("Resistor").unwrap()
        };
        ops::add_rect(&mut d, [0.0, 0.0], [10.0, 10.0]);
        ops::set_fill(&mut d.graphics[0], FillMode::None);
        let c = Cam {
            origin: pos2(50.0, 50.0),
            zoom: 100.0,
        };
        let (mn, mx) = ops::item_bounds(&d, Item::Graphic(0), m).unwrap();
        let pad = sel_pad(&d, Item::Graphic(0), c.zoom);
        let outline = selection_rect(c, mn, mx, pad);
        let shape = Rect::from_two_pos(c.screen(mn), c.screen(mx));
        assert!(outline.contains_rect(shape), "{outline:?} around {shape:?}");
        assert!(shape.min.x - outline.min.x >= SEL_MARGIN_PX && outline.max.y - shape.max.y >= SEL_MARGIN_PX);
        // The outline is not inside the shape: its centre is not in the outline's corners.
        assert!(!shape.contains(outline.min) && shape.contains(shape.center()));
        // A wider stroke grows the outline too.
        if let SymGraphic::Rect { style, .. } = &mut d.graphics[0] {
            style.width = Some(0.5);
        }
        assert!(sel_pad(&d, Item::Graphic(0), c.zoom) > pad);
    }

    /// A two-part symbol: part A has pin 1, part B pin 2, and pin 14 is common.
    fn two_parts() -> SymbolDef {
        let pin = |number: &str, pos: [f32; 2], part: u8| PinDef {
            number: number.into(),
            name: String::new(),
            ptype: PinType::Passive,
            pos,
            len: 10.0,
            dir: 2,
            show_number: true,
            show_name: false,
            part,
        };
        SymbolDef {
            parts: 2,
            pins: vec![pin("1", [-20.0, 0.0], 1), pin("2", [-20.0, 10.0], 2), pin("14", [0.0, -20.0], 0)],
            bbox: [[0.0, 0.0], [0.0, 0.0]],
            ..builtin_symbol("Resistor").unwrap()
        }
    }

    #[test]
    fn the_shown_part_is_the_tab_chosen_and_one_part_has_none() {
        let mut st = CanvasState::default();
        let mut def = two_parts();
        assert_eq!(view_of(&st, &def), 1, "the first part is shown first");
        st.view = 9;
        assert_eq!(view_of(&st, &def), 2, "a tab past the last part shows the last one");
        st.view = 0;
        assert_eq!(view_of(&st, &def), 0, "All parts");
        def.parts = 1;
        def.pins.truncate(1);
        def.pins[0].part = 0;
        st.view = 2;
        assert_eq!(view_of(&st, &def), 0, "a symbol with one part has no tabs");
    }

    #[test]
    fn a_pin_placed_on_a_part_belongs_to_the_part_shown() {
        let m = &ops::Estimate;
        let mut def = two_parts();
        let mut st = CanvasState {
            tool: Tool::Pin,
            view: 2,
            ..CanvasState::default()
        };
        place_click(&mut st, &mut def, [40.0, 0.0], m);
        assert_eq!(def.pins.last().unwrap().part, 2);
        assert_eq!(st.sel, vec![Item::Pin(def.pins.len() - 1)]);
        // on All parts the new pin is common to all parts
        st.view = 0;
        place_click(&mut st, &mut def, [60.0, 0.0], m);
        assert_eq!(def.pins.last().unwrap().part, 0);
    }

    #[test]
    fn adding_a_part_to_a_one_part_symbol_is_one_undo_step_and_shows_the_new_part() {
        let m = &ops::Estimate;
        let mut def = SymbolDef { parts: 1, ..two_parts() };
        def.pins.truncate(1);
        def.pins[0].part = 0;
        let mut st = CanvasState::default();
        let msg = part_edit(&mut st, &mut def, m, |d| {
            ops::adopt_as_part_a(d);
            ops::add_part(d)
        });
        assert_eq!(msg, None);
        assert_eq!(st.view, 2, "the new part is shown");
        assert_eq!(def.parts_count(), 2);
        assert_eq!(def.pins[0].part, 1, "the old objects are part A");
        assert_eq!(def.parts_count(), 2);
    }

    #[test]
    fn deleting_the_part_shown_shows_the_part_that_takes_its_letter() {
        let m = &ops::Estimate;
        let mut def = two_parts();
        let mut st = CanvasState {
            view: 1,
            ..CanvasState::default()
        };
        let msg = part_edit(&mut st, &mut def, m, |d| delete_then_show(d, 1));
        assert_eq!(msg, None);
        assert_eq!(def.parts_count(), 1);
        assert_eq!(st.view, 1);
        assert!(def.pins.iter().all(|p| p.part == 0), "one part left: its objects are common");
        assert_eq!(def.pins.len(), 2, "part A's pin is gone");
    }

    #[test]
    fn a_refused_part_change_leaves_the_symbol_alone() {
        let m = &ops::Estimate;
        let mut def = SymbolDef { parts: 1, ..two_parts() };
        def.pins.truncate(1);
        def.pins[0].part = 0;
        let mut st = CanvasState::default();
        let before = def.clone();
        let msg = part_edit(&mut st, &mut def, m, |d| delete_then_show(d, 1));
        assert!(msg.is_some());
        assert_eq!(def, before);
    }
}

#[cfg(test)]
mod structure_undo_tests {
    use super::*;
    use crate::history::Steps;
    use crate::model::builtin_symbol;

    /// The library document's step after a settled change of the symbol draft.
    fn settle(h: &mut Steps<SymbolDef>, def: &SymbolDef) {
        let same = h.base().is_none_or(|b| b == def);
        h.observe(same, true, || def.clone());
    }

    #[test]
    fn alternatives_added_renamed_and_deleted_are_undone_and_redone() {
        let mut def = builtin_symbol("Resistor").unwrap();
        let mut h = Steps::default();
        settle(&mut h, &def);
        let start = def.clone();
        let alt = def.add_alt(None);
        settle(&mut h, &def);
        let added = def.clone();
        def.rename_alt(alt, "Alternate");
        settle(&mut h, &def);
        let renamed = def.clone();
        def.delete_alt(alt).unwrap();
        settle(&mut h, &def);
        assert_eq!(def.alt_count(), 1);
        // Undo the delete, the rename and the add, in turn.
        assert!(h.step_undo(&mut def));
        assert_eq!(def, renamed);
        assert!(h.step_undo(&mut def));
        assert_eq!(def, added);
        assert!(h.step_undo(&mut def));
        assert_eq!(def, start);
        assert!(!h.step_undo(&mut def), "nothing before the add");
        assert!(h.step_redo(&mut def));
        assert_eq!(def, added);
        assert!(h.step_redo(&mut def));
        assert_eq!(def, renamed);
        assert!(h.step_redo(&mut def));
        assert_eq!(def.alt_count(), 1);
    }

    #[test]
    fn parts_added_and_deleted_are_undone_and_redone() {
        let mut def = builtin_symbol("Resistor").unwrap();
        let mut h = Steps::default();
        settle(&mut h, &def);
        let start = def.clone();
        let n = ops::add_part(&mut def).unwrap();
        settle(&mut h, &def);
        let with_part = def.clone();
        assert_eq!(def.parts_count(), n);
        ops::delete_part(&mut def, n).unwrap();
        settle(&mut h, &def);
        assert_eq!(def.parts_count(), 1);
        assert!(h.step_undo(&mut def));
        assert_eq!(def, with_part);
        assert!(h.step_undo(&mut def));
        assert_eq!(def, start);
        assert!(h.step_redo(&mut def));
        assert!(h.step_redo(&mut def));
        assert_eq!(def.parts_count(), 1);
    }
}

#[cfg(test)]
mod cursor_and_unit_tests {
    use super::*;
    use crate::app::sym_canvas_tools::Handle;
    use eframe::egui::CursorIcon;

    fn def_with(g: SymGraphic) -> SymbolDef {
        SymbolDef {
            graphics: vec![g],
            ..crate::model::builtin_symbol("Ground Port").unwrap()
        }
    }

    #[test]
    fn a_handle_shows_the_arrow_it_moves_along() {
        let line = def_with(SymGraphic::Line {
            a: [0.0, 0.0],
            b: [20.0, 0.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        assert_eq!(ops::handle_cursor(&line, 0, Handle::Vertex(1)), CursorIcon::ResizeHorizontal);
        let rect = def_with(SymGraphic::Rect {
            min: [0.0, 0.0],
            max: [20.0, 10.0],
            filled: false,
            r: 0.0,
            style: Default::default(),
        });
        assert_eq!(ops::handle_cursor(&rect, 0, Handle::Side(0)), CursorIcon::ResizeVertical);
        assert_eq!(ops::handle_cursor(&rect, 0, Handle::Side(1)), CursorIcon::ResizeHorizontal);
        let poly = def_with(SymGraphic::Polygon {
            pts: vec![[0.0, 0.0], [10.0, 0.0], [5.0, 8.0]],
            filled: false,
            style: Default::default(),
        });
        assert_eq!(ops::handle_cursor(&poly, 0, Handle::Vertex(1)), CursorIcon::AllScroll);
        let open = def_with(SymGraphic::Polyline {
            pts: vec![[0.0, 0.0], [0.0, 10.0], [10.0, 10.0]],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        assert_eq!(ops::handle_cursor(&open, 0, Handle::Vertex(0)), CursorIcon::ResizeVertical);
        assert_eq!(ops::handle_cursor(&open, 0, Handle::Vertex(1)), CursorIcon::AllScroll);
    }

    #[test]
    fn lengths_are_shown_in_u() {
        assert_eq!(u_text(0.5), "0.5 U");
        assert_eq!(u_text(1.0), "1 U");
        assert_eq!(u_text(1.8), "1.8 U");
        assert_eq!(u_text(0.125), "0.125 U");
    }

    /// The canvas key of the pointer tests.
    const KEY: &str = "sym_canvas_pointer_test";

    /// One frame of the canvas on `def` with `events`, at the time `t` (seconds, advanced by each frame), with the
    /// modifier keys `mods` held.
    fn step_with(ctx: &egui::Context, def: &mut SymbolDef, events: Vec<egui::Event>, t: &mut f64, mods: Modifiers) {
        *t += 0.02;
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let raw = egui::RawInput {
            screen_rect: Some(screen),
            events,
            time: Some(*t),
            modifiers: mods,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show_with(ui, KEY, def, CanvasOpts::SINGLE);
            });
        });
    }

    fn step(ctx: &egui::Context, def: &mut SymbolDef, events: Vec<egui::Event>, t: &mut f64) {
        step_with(ctx, def, events, t, Modifiers::NONE);
    }

    /// A context with a canvas of `def` drawn a few frames (so it is fitted), and the time it has reached.
    fn rig(def: SymbolDef) -> (egui::Context, SymbolDef, f64) {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        let mut def = def;
        let mut t = 0.0;
        for _ in 0..3 {
            step(&ctx, &mut def, vec![], &mut t);
        }
        (ctx, def, t)
    }

    /// The screen point of the symbol point `q` (sub-units) on the test canvas.
    fn at(ctx: &egui::Context, q: [f32; 2]) -> Pos2 {
        test_screen(ctx, KEY, q)
    }

    fn press(p: Pos2, down: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed: down,
            modifiers: Modifiers::NONE,
        }
    }

    /// A left click at `q` (sub-units) on the canvas.
    fn click(ctx: &egui::Context, def: &mut SymbolDef, q: [f32; 2], t: &mut f64) {
        click_mods(ctx, def, q, t, Modifiers::NONE);
    }

    /// A click with a pause before it, so it is not a double-click of the one before (egui counts a second click
    /// within 0.3 s of the first as a double-click, wherever it is).
    fn click_mods(ctx: &egui::Context, def: &mut SymbolDef, q: [f32; 2], t: &mut f64, mods: Modifiers) {
        *t += 1.0;
        click_now(ctx, def, q, t, mods);
    }

    fn click_now(ctx: &egui::Context, def: &mut SymbolDef, q: [f32; 2], t: &mut f64, mods: Modifiers) {
        let p = at(ctx, q);
        step_with(ctx, def, vec![egui::Event::PointerMoved(p)], t, mods);
        step_with(ctx, def, vec![press(p, true)], t, mods);
        step_with(ctx, def, vec![press(p, false)], t, mods);
        step_with(ctx, def, vec![], t, mods);
    }

    /// A drag with the left button from `a` to `b` (sub-units), in a few steps.
    fn drag(ctx: &egui::Context, def: &mut SymbolDef, a: [f32; 2], b: [f32; 2], t: &mut f64) {
        let (pa, pb) = (at(ctx, a), at(ctx, b));
        step(ctx, def, vec![egui::Event::PointerMoved(pa)], t);
        step(ctx, def, vec![press(pa, true)], t);
        for k in 1..=6 {
            step(ctx, def, vec![egui::Event::PointerMoved(pa + (pb - pa) * (k as f32 / 6.0))], t);
        }
        step(ctx, def, vec![press(pb, false)], t);
        step(ctx, def, vec![], t);
    }

    fn key_event(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn selection(ctx: &egui::Context) -> Vec<Item> {
        test_sel(ctx, KEY)
    }

    /// A symbol with no objects, on the Resistor's symbol frame.
    fn empty_symbol() -> SymbolDef {
        SymbolDef {
            pins: vec![],
            graphics: vec![],
            ..crate::model::builtin_symbol("Resistor").unwrap()
        }
    }

    /// The symbol of the segment tests: a polyline of three segments (graphic 0), a line joined to its end (1), a line
    /// joined to that line's end (3), and a line far away (2).
    fn chain_symbol() -> SymbolDef {
        let mut d = empty_symbol();
        d.graphics.push(SymGraphic::Polyline {
            pts: vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [200.0, 100.0]],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Line {
            a: [200.0, 100.0],
            b: [300.0, 100.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Line {
            a: [500.0, 500.0],
            b: [600.0, 500.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Line {
            a: [300.0, 100.0],
            b: [300.0, 200.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d
    }

    #[test]
    fn two_clicks_and_escape_make_a_line_and_the_tool_stays() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::Line);
        click(&ctx, &mut def, [0.0, 0.0], &mut t);
        click(&ctx, &mut def, [50.0, 0.0], &mut t);
        assert!(def.graphics.is_empty(), "the line goes on after its second click");
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        assert!(
            matches!(&def.graphics[..], [SymGraphic::Line { a, b, .. }] if *a == [0.0, 0.0] && *b == [50.0, 0.0]),
            "{:?}",
            def.graphics
        );
        assert!(with_state(&ctx, KEY, |st| st.anchor.is_empty() && st.tool == Tool::Line));
        // A second Esc, with nothing drawn, ends the tool.
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        assert!(with_state(&ctx, KEY, |st| st.tool == Tool::Select));
    }

    #[test]
    fn three_clicks_and_a_click_on_the_start_make_an_unfilled_polygon() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::Line);
        for q in [[0.0, 0.0], [50.0, 0.0], [50.0, 50.0], [0.0, 0.0]] {
            click(&ctx, &mut def, q, &mut t);
        }
        assert!(
            matches!(&def.graphics[..], [SymGraphic::Polygon { pts, filled: false, .. }] if pts.len() == 3),
            "{:?}",
            def.graphics
        );
        assert_eq!(ops::fill_mode_of(&def.graphics[0]), FillMode::None);
        assert_eq!(selection(&ctx), vec![Item::Graphic(0)]);
    }

    #[test]
    fn a_double_click_ends_the_line_and_a_right_click_too() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::Line);
        click(&ctx, &mut def, [0.0, 0.0], &mut t);
        click(&ctx, &mut def, [30.0, 0.0], &mut t);
        click(&ctx, &mut def, [30.0, 30.0], &mut t);
        click_now(&ctx, &mut def, [30.0, 30.0], &mut t, Modifiers::NONE);
        assert!(
            matches!(&def.graphics[..], [SymGraphic::Polyline { pts, .. }] if pts.len() == 3),
            "{:?}",
            def.graphics
        );
        // A right click ends the next one: two points, a plain line.
        click(&ctx, &mut def, [-30.0, -30.0], &mut t);
        click(&ctx, &mut def, [0.0, -30.0], &mut t);
        let p = at(&ctx, [20.0, -30.0]);
        let right = |down| egui::Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed: down,
            modifiers: Modifiers::NONE,
        };
        t += 1.0;
        step(&ctx, &mut def, vec![egui::Event::PointerMoved(p)], &mut t);
        step(&ctx, &mut def, vec![right(true)], &mut t);
        step(&ctx, &mut def, vec![right(false)], &mut t);
        step(&ctx, &mut def, vec![], &mut t);
        assert!(
            matches!(def.graphics.get(1), Some(SymGraphic::Line { a, b, .. }) if *a == [-30.0, -30.0] && *b == [0.0, -30.0]),
            "{:?}",
            def.graphics
        );
        assert!(with_state(&ctx, KEY, |st| st.tool == Tool::Line && st.anchor.is_empty()));
    }

    #[test]
    fn the_drawing_keys_pick_the_tools_of_the_drop_down() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        let p = at(&ctx, [0.0, 0.0]);
        for (key, tool) in [
            (Key::L, Tool::Line),
            (Key::R, Tool::Rect),
            (Key::A, Tool::Arc),
            (Key::C, Tool::Circle),
            (Key::O, Tool::Circle),
            (Key::E, Tool::Ellipse),
            (Key::B, Tool::Bezier),
        ] {
            step(&ctx, &mut def, vec![egui::Event::PointerMoved(p), key_event(key)], &mut t);
            assert_eq!(with_state(&ctx, KEY, |st| st.tool), tool, "{key:?}");
        }
        // Every command of the drop-down but the picture has a tool here, in the drop-down's order.
        let tools: Vec<Option<Tool>> = crate::app::draw_cmds::ALL.iter().map(|c| draw_tool(*c)).collect();
        assert_eq!(
            tools,
            [
                Some(Tool::Line),
                Some(Tool::Rect),
                Some(Tool::Arc),
                Some(Tool::EllArc),
                Some(Tool::Circle),
                Some(Tool::Ellipse),
                Some(Tool::Bezier),
                None
            ]
        );
        // The drawing tile shows the tool in use, then the one used last.
        assert_eq!(canvas_bar::shown_draw(&ctx, "sym_canvas", &DRAW, Tool::Bezier), DrawCmd::Bezier);
        assert_eq!(canvas_bar::shown_draw(&ctx, "sym_canvas", &DRAW, Tool::Select), DrawCmd::Bezier);
    }

    #[test]
    fn a_rectangle_with_a_corner_radius_is_drawn_and_hit_round() {
        let mut d = empty_symbol();
        ops::add_rect(&mut d, [0.0, 0.0], [40.0, 30.0]);
        ops::set_fill(&mut d.graphics[0], FillMode::None);
        assert!(ops::set_corner_radius(&mut d, &[0], 10.0));
        let m = &ops::Estimate;
        // The square corner is outside the round one now; the middle of a side is still on it.
        assert_eq!(ops::hit(&d, [0.0, 0.0], 1.0, m), None);
        assert_eq!(ops::hit(&d, [20.0, 0.0], 1.0, m), Some(Item::Graphic(0)));
        // A point on the corner arc (45 degrees out of the corner's centre) is on the outline.
        let k = 10.0 - 10.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert_eq!(ops::hit(&d, [k, k], 1.0, m), Some(Item::Graphic(0)));
        let (path, closed) = ops::outline_path(&d, Item::Graphic(0)).unwrap();
        assert!(closed && path.len() > 8, "the selection runs round the corners");
        // Moved and turned, the radius stays.
        let (ctx, mut def, mut t) = rig(d);
        click(&ctx, &mut def, [30.0, 0.0], &mut t);
        drag(&ctx, &mut def, [30.0, 0.0], [40.0, 10.0], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Rect { min, r, .. } if *min == [10.0, 10.0] && *r == 10.0),
            "{:?}",
            def.graphics[0]
        );
    }

    #[test]
    fn an_ellipse_is_placed_with_two_clicks_and_moved() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::Ellipse);
        click(&ctx, &mut def, [0.0, 0.0], &mut t);
        click(&ctx, &mut def, [40.0, 20.0], &mut t);
        assert!(
            matches!(&def.graphics[..], [SymGraphic::Ellipse { c, r, .. }] if *c == [0.0, 0.0] && *r == [40.0, 20.0]),
            "{:?}",
            def.graphics
        );
        // Select it on its outline and drag it.
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        assert!(with_state(&ctx, KEY, |st| st.tool == Tool::Select));
        // (on its outline at 45 degrees, not on a handle)
        let q = [40.0 * std::f32::consts::FRAC_1_SQRT_2, 20.0 * std::f32::consts::FRAC_1_SQRT_2];
        click(&ctx, &mut def, q, &mut t);
        assert_eq!(selection(&ctx), vec![Item::Graphic(0)]);
        drag(&ctx, &mut def, q, [q[0] + 10.0, q[1] + 10.0], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Ellipse { c, .. } if *c == [10.0, 10.0]),
            "{:?}",
            def.graphics[0]
        );
        // Its x radius handle sets the x radius only.
        drag(&ctx, &mut def, [50.0, 10.0], [70.0, 10.0], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Ellipse { r, .. } if *r == [60.0, 20.0]),
            "{:?}",
            def.graphics[0]
        );
        // Space turns it a quarter: the radii swap.
        step(
            &ctx,
            &mut def,
            vec![egui::Event::PointerMoved(at(&ctx, [10.0, 10.0])), key_event(Key::Space)],
            &mut t,
        );
        step(&ctx, &mut def, vec![], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Ellipse { r, .. } if *r == [20.0, 60.0]),
            "{:?}",
            def.graphics[0]
        );
    }

    #[test]
    fn an_elliptical_arc_takes_five_clicks_and_a_bezier_ends_on_escape() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::EllArc);
        for q in [[0.0, 0.0], [40.0, 0.0], [0.0, 20.0], [40.0, 0.0], [0.0, 20.0]] {
            click(&ctx, &mut def, q, &mut t);
        }
        match &def.graphics[..] {
            [SymGraphic::EllArc { c, r, start_deg, end_deg, .. }] => {
                assert_eq!((*c, *r), ([0.0, 0.0], [40.0, 20.0]));
                assert!(start_deg.abs() < 1e-3 && (end_deg - 90.0).abs() < 1e-3, "{start_deg} {end_deg}");
            }
            g => panic!("an elliptical arc: {g:?}"),
        }
        with_state(&ctx, KEY, |st| st.tool = Tool::Bezier);
        for q in [[-30.0, -10.0], [-20.0, -30.0], [0.0, -30.0], [10.0, -10.0], [20.0, -20.0]] {
            click(&ctx, &mut def, q, &mut t);
        }
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        // The complete segment stays; the trailing control point is dropped.
        assert!(
            matches!(&def.graphics[1], SymGraphic::Bezier { pts, .. } if pts.len() == 4),
            "{:?}",
            def.graphics
        );
        // Moved by its outline: every point moves.
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        let before = def.graphics[1].clone();
        // (on its curve half-way, not on a control point)
        click(&ctx, &mut def, [-10.0, -25.0], &mut t);
        drag(&ctx, &mut def, [-10.0, -25.0], [0.0, -25.0], &mut t);
        let (SymGraphic::Bezier { pts: a, .. }, SymGraphic::Bezier { pts: b, .. }) = (&before, &def.graphics[1]) else {
            panic!()
        };
        assert!(a.iter().zip(b).all(|(p, q)| q[0] == p[0] + 10.0 && q[1] == p[1]), "{a:?} -> {b:?}");
    }

    #[test]
    fn escape_drops_the_first_point_of_a_line() {
        let (ctx, mut def, mut t) = rig(empty_symbol());
        with_state(&ctx, KEY, |st| st.tool = Tool::Line);
        click(&ctx, &mut def, [0.0, 0.0], &mut t);
        assert!(!with_state(&ctx, KEY, |st| st.anchor.is_empty()));
        step(&ctx, &mut def, vec![key_event(Key::Escape)], &mut t);
        assert!(with_state(&ctx, KEY, |st| st.anchor.is_empty()));
        assert!(def.graphics.is_empty());
        assert!(with_state(&ctx, KEY, |st| st.tool == Tool::Line), "the tool stays");
    }

    #[test]
    fn a_click_selects_one_segment_of_a_polyline_with_handles_at_its_ends() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        assert_eq!(selection(&ctx), vec![Item::Seg(0, 1)]);
        // Its handles are its two ends, not the vertices of the other segments.
        assert_eq!(ops::handle_at(&def, &selection(&ctx), [0.0, 0.0], 1.0), None);
        assert_eq!(ops::handle_at(&def, &selection(&ctx), [200.0, 100.0], 1.0), None);
        assert_eq!(ops::handle_at(&def, &selection(&ctx), [100.0, 100.0], 1.0), Some((0, ops::Handle::Vertex(2))));
        // A click on a line selects that line, which is one segment.
        click(&ctx, &mut def, [250.0, 100.0], &mut t);
        assert_eq!(selection(&ctx), vec![Item::Graphic(1)]);
    }

    #[test]
    fn dragging_the_middle_of_a_segment_moves_its_two_vertices_only() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        drag(&ctx, &mut def, [100.0, 50.0], [120.0, 50.0], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Polyline { pts, .. } if *pts == vec![[0.0, 0.0], [120.0, 0.0], [120.0, 100.0], [200.0, 100.0]]),
            "{:?}",
            def.graphics[0]
        );
    }

    #[test]
    fn dragging_a_handle_of_a_segment_moves_that_vertex() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        drag(&ctx, &mut def, [100.0, 100.0], [100.0, 130.0], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Polyline { pts, .. } if *pts == vec![[0.0, 0.0], [100.0, 0.0], [100.0, 130.0], [200.0, 100.0]]),
            "{:?}",
            def.graphics[0]
        );
    }

    #[test]
    fn a_double_click_on_a_segment_selects_its_whole_chain() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        click_now(&ctx, &mut def, [100.0, 50.0], &mut t, Modifiers::NONE);
        assert_eq!(selection(&ctx), vec![Item::Graphic(0), Item::Graphic(1), Item::Graphic(3)]);
    }

    #[test]
    fn tab_on_a_selected_segment_selects_its_whole_chain() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        assert_eq!(selection(&ctx), vec![Item::Seg(0, 1)]);
        step(&ctx, &mut def, vec![key_event(Key::Tab)], &mut t);
        assert_eq!(selection(&ctx), vec![Item::Graphic(0), Item::Graphic(1), Item::Graphic(3)]);
    }

    #[test]
    fn delete_on_a_middle_segment_splits_the_polyline_in_two() {
        let (ctx, mut def, mut t) = rig(chain_symbol());
        click(&ctx, &mut def, [100.0, 50.0], &mut t);
        step(&ctx, &mut def, vec![key_event(Key::Delete)], &mut t);
        assert!(
            matches!(&def.graphics[0], SymGraphic::Line { a, b, .. } if *a == [0.0, 0.0] && *b == [100.0, 0.0]),
            "{:?}",
            def.graphics[0]
        );
        assert!(matches!(def.graphics.last(), Some(SymGraphic::Line { a, b, .. }) if *a == [100.0, 100.0] && *b == [200.0, 100.0]));
        assert!(selection(&ctx).is_empty());
    }

    #[test]
    fn shift_click_selects_two_lines_and_the_properties_change_their_width() {
        let mut d = empty_symbol();
        d.graphics.push(SymGraphic::Line {
            a: [0.0, 0.0],
            b: [100.0, 0.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Line {
            a: [0.0, 50.0],
            b: [100.0, 50.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        let (ctx, mut def, mut t) = rig(d);
        click(&ctx, &mut def, [50.0, 0.0], &mut t);
        click_mods(&ctx, &mut def, [50.0, 50.0], &mut t, Modifiers::SHIFT);
        let sel = selection(&ctx);
        assert_eq!(sel, vec![Item::Graphic(0), Item::Graphic(1)]);
        // The Properties panel of the two: a frame of it runs and changes nothing.
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assert_eq!(props(ui, KEY, &mut def), None);
                });
            },
        );
        // The width edit applies to both lines (the function the Width field calls).
        let gis = ops::graphics_of(&sel);
        assert!(ops::set_width(&mut def, &gis, Some(0.2)));
        assert!(def
            .graphics
            .iter()
            .all(|g| matches!(g, SymGraphic::Line { style, .. } if style.width == Some(0.2))));
    }

    #[test]
    fn a_multi_selection_of_mixed_kinds_shows_its_panel_without_an_edit() {
        let mut d = empty_symbol();
        d.graphics.push(SymGraphic::Line {
            a: [0.0, 0.0],
            b: [100.0, 0.0],
            stroke: crate::model::SymStroke::Line,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Circle {
            c: [0.0, 50.0],
            r: 30.0,
            filled: false,
            style: Default::default(),
        });
        d.graphics.push(SymGraphic::Text {
            pos: [0.0, -50.0],
            text: "A".into(),
            size: 6.0,
            align: TextAlign::LeftCenter,
            style: None,
            part: 0,
            rot: 0,
            upright: false,
        });
        ops::add_pin(&mut d, [-40.0, 0.0]);
        let (ctx, mut def, _t) = rig(d);
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 700.0));
        for sel in [
            vec![Item::Graphic(0), Item::Graphic(1), Item::Graphic(2), Item::Pin(0)],
            vec![Item::Graphic(0), Item::Seg(0, 0)],
            vec![Item::Graphic(1), Item::Graphic(2)],
        ] {
            with_state(&ctx, KEY, |st| st.sel = sel.clone());
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        assert_eq!(props(ui, KEY, &mut def), None, "{sel:?}");
                    });
                },
            );
        }
    }
}
