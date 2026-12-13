//! Circuit board editor: 2D layer view, 3D-style board view, routing and

//! placement tools, design rule check and the board's panel contents.

#[cfg(test)]
pub(crate) use crate::pcb_geom::BOARD_SHAPE_COLOR;
pub(crate) use crate::pcb_geom::{default_color, PcbSel};

pub mod body_proj;
pub mod components_panel;
pub mod copper_names;
mod draw2d;
mod draw3d;
pub mod drc_view;
mod edit;
pub mod fp_paint;
pub mod fp_preview;
pub mod fp_texts;
mod geom;
mod grid_manager;
pub mod grid_zones;
pub mod guides;
pub mod highlight;
pub mod measure;
pub mod nets_panel;
pub mod obj_copper;
mod obj_graphics;
pub(crate) mod obj_hole;
pub mod obj_kind;
mod obj_pour;
pub mod obj_shapes;
pub mod origin;
mod outline;
pub(crate) mod output;
mod panels;
mod props_3d;
pub mod props_board;
pub mod props_component;
pub mod props_multi;
mod props_pour;
pub mod ref_pick;
pub mod reposition;
pub mod room_move;
#[cfg(test)]
mod room_move_tests;
pub(crate) use panels::{head_row, layer_row, name_label, side_heads, Side};
pub(crate) mod diff_tool;
#[cfg(test)]
mod draw_line_tests;
#[cfg(test)]
mod hit_index_tests;
pub mod hud;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod pad_select_tests;
pub mod poly;
pub mod poly_edit;
#[cfg(test)]
mod poly_edit_tests;
pub mod props_classes;
mod props_hole;
mod props_nets;
mod props_pad;
mod props_test_point;
mod props_track;
pub mod props_via;
mod props_via_stack;
pub(crate) mod route;
pub(crate) mod route_tool;
mod rules;
pub mod seg_drag;
pub mod select_connected;
pub mod selection;
pub mod stitch_area;
#[cfg(test)]
mod stitch_area_tests;
#[cfg(test)]
mod text_handle_tests;
pub mod text_style;
mod thumb3d;
pub(crate) mod tune_tool;
pub mod vertex_drag;
pub mod view_layers;
pub mod view_switch;

pub use edit::{center_on, delete_selected, duplicate_selected, measure_selected, push_undo, redo, undo, zoom_by, zoom_selected};
pub(crate) use geom::{fp_bbox, pads_world};
pub use obj_graphics::{dimensions_json, keepouts_json, lines_json, mcp_place, rooms_json};

/// Tool schemas of the graphic objects: lines, keep-outs, dimensions, rooms, notes and shapes.
pub fn mcp_tools() -> Vec<serde_json::Value> {
    let mut v = obj_graphics::mcp_tools();
    v.extend(obj_shapes::mcp_tools());
    v
}
pub use obj_pour::repour_all;
pub use outline::reconcile_shape;
pub use output::board_info;
pub use panels::{pcb_panel_ui, properties_ui, view_config_ui};
pub use route::{unroute_all, unroute_selection, Unroute};
pub use rules::drc;

use self::draw2d::{draw_2d, draw_overlay, draw_pad, VIA_HOLE};
use self::draw3d::draw_3d;
use self::geom::{fx, pcb_bbox, vec_mm};
use self::route::{finish_route, hits_at, hotspot};
use self::route_tool as rt;
use self::selection::pick_in_cycle;
use crate::canvas::note_resize;
use crate::model::*;
use crate::sheet::{fit_rect_inset, next_designator, p2, Fit, View};
use crate::ui_kit;
use crate::units::{pt_from_mm_f32, pt_mm, Nm, Pt};
use crate::util::pick::PickCycle;
use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, Event, Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};
use std::collections::HashMap;

/// Degrees a footprint turns on each Space press (while placing) or Rotate command.
pub const ROTATION_STEP_DEG: f32 = 90.0;

/// The change of `rot_deg` for one counter-clockwise quarter turn as seen on the screen. Stored angles run
/// clockwise on the unflipped board (y down), so the step is negative; the flipped view mirrors x, which
/// reverses the sense, so there it is positive.
pub fn space_turn_deg(flip: bool) -> f32 {
    if flip {
        ROTATION_STEP_DEG
    } else {
        -ROTATION_STEP_DEG
    }
}

/// Default colour of the 3D Body rows (projections of the components' bodies): pinkish fuchsia for the Top
/// side, a darker pink for the Bottom side.
pub const BODY_TOP_COLOR: Color32 = Color32::from_rgb(0xff, 0x5f, 0xb0);
pub const BODY_BOTTOM_COLOR: Color32 = Color32::from_rgb(0xd9, 0x4a, 0x94);

/// A length in millimetres shown in the display unit (the shared length format: "2.54 mm", "10 mil").
pub fn fmt_mm(v: f32, mm: bool) -> String {
    crate::units::len_label(v as f64, mm)
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(dead_code)] // Fill and Region are off the bar, kept for the MCP and old habits
pub enum PcbTool {
    Select,
    Route,
    Via,
    Text,
    Measure,
    /// Measure Angle: the centre, then the start and the end point (`measure`).
    MeasureAngle,
    /// Place a footprint definition, by name (`FootprintDef::name`; a built-in name from `FOOTPRINT_NAMES`).
    Place(&'static str),
    // Board tools (copper: Arc/Fill/Region; graphics: Line/KeepOut/Dimension/Room; outline: BoardShape).
    Arc,
    // Off the bar: a filled rectangle or closed line on a copper layer is the fill or solid region now
    // (`obj_shapes::copper_of_filled`). The placement code stays for the MCP and old habits.
    Fill,
    Region,
    Line,
    KeepOut,
    // Measure > Dimension: three clicks (two points, then the offset).
    Dimension,
    Room,
    /// Redefine the board shape by clicking its corners.
    BoardShape,
    /// Polygon pour: click the corners of the outline, which is filled with copper.
    Pour,
    /// Mechanical non-plated hole: a click places one of the diameter `PcbState::hole_dia`.
    Hole,
    /// Polygon Pour Cutout: click the corners of an area that pours on the current layer leave empty.
    PourCutout,
    /// Board note: click two opposite corners of the box (Place > Note; format 28).
    Note,
    /// Graphic shape on the current layer (Place > Line/Graphics; format 28), placed as its schematic tool.
    Shape(obj_shapes::ShapeTool),
    /// Interactive differential pair routing (`diff_tool`): two coupled tracks per click.
    DiffRoute,
    /// Interactive length tuning of a net (`tune_tool`): accordion bumps under the cursor.
    Tune,
    /// Interactive differential pair length tuning (`tune_tool`): the shorter leg is lengthened.
    DiffTune,
}

impl PcbTool {
    pub fn name(self) -> String {
        match self {
            PcbTool::Select => "Select / Move".into(),
            PcbTool::Route => "Interactive Routing".into(),
            PcbTool::Via => "Place Via".into(),
            PcbTool::Text => "Place String".into(),
            PcbTool::Measure => "Measure Distance".into(),
            PcbTool::MeasureAngle => "Measure Angle".into(),
            PcbTool::Place(name) => format!("Place {name}"),
            PcbTool::Arc => "Place Arc".into(),
            PcbTool::Fill => "Place Fill".into(),
            PcbTool::Region => "Place Solid Region".into(),
            PcbTool::Line => "Place Line".into(),
            PcbTool::KeepOut => "Place Keepout".into(),
            PcbTool::Dimension => "Place Linear Dimension".into(),
            PcbTool::Room => "Place Room".into(),
            PcbTool::BoardShape => "Redefine Board Shape".into(),
            PcbTool::Pour => "Polygon Pour".into(),
            PcbTool::Hole => "Place Hole".into(),
            PcbTool::PourCutout => "Place Polygon Cutout".into(),
            PcbTool::Note => "Place Note".into(),
            PcbTool::Shape(k) => k.name().into(),
            PcbTool::DiffRoute => "Interactive Differential Pair Routing".into(),
            PcbTool::Tune => "Interactive Length Tuning".into(),
            PcbTool::DiffTune => "Interactive Diff Pair Length Tuning".into(),
        }
    }
}

/// A command of the board canvas's right-click menu. The app turns it into the matching `Action`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasCmd {
    Cut,
    Copy,
    Paste,
    Delete,
    Properties,
    CopyRoomFormat,
}

pub struct PcbState {
    /// Command picked in the canvas's right-click menu this frame (taken by the app).
    pub menu_cmd: Option<CanvasCmd>,
    /// Footprints the selected component's library component offers (its Footprint combo; empty = no choice).
    pub fp_choices: Vec<String>,
    /// A footprint picked in the Footprint combo: (footprint uid, footprint name). The app switches it.
    pub fp_pick: Option<(u64, String)>,
    /// BOM type of the selected component's linked schematic part (the Type row); None = not linked.
    pub fp_bom_type: Option<crate::model::PartType>,
    /// A BOM type picked in the Type row: (footprint uid, type). The app sets the linked part's type.
    pub fp_type_pick: Option<(u64, crate::model::PartType)>,
    /// Footprint choices and BOM types of the selected footprints, fed by the app for the multi form.
    pub fp_multi: props_multi::FpFeed,
    /// The board's name, its project's stack-up and rules documents, and the document-link change the Board section asks for.
    pub board_docs: props_board::BoardDocs,
    /// A change of several footprints the multi form asks the app for (footprint or BOM type).
    pub fp_multi_req: Option<props_multi::FpRequest>,
    /// The schematic part linked to the selected footprint, its pad pins and variant state, fed by the app each frame.
    pub part_feed: props_component::PartFeed,
    /// The schematic pin names of the footprints' pads, fed by the app per board edit (`copper_names::refresh_pins`).
    pub copper_pins: copper_names::PinCache,
    /// Edit in Footprint and Variant changes the board Properties ask the app for.
    pub part_req: props_component::PartReq,
    /// Status line set by the editor (a refused move of a locked component); the app shows it.
    pub notice: Option<String>,
    /// The stack of objects under the last click (see `selection::pick_in_cycle`): each further click at the same spot picks the next.
    pub pick_cycle: Option<PickCycle<PcbSel>>,
    /// Warning of the board shape (several closed contours on Board Shape); the app puts it in Messages.
    pub shape_warning: Option<String>,
    /// The `edit_gen` the board shape was last reconciled at (`outline::reconcile_shape`); None = never.
    pub shape_gen: Option<u64>,
    pub offset: Vec2,
    /// Library status row of the selected footprint (set by the app before the Properties are drawn).
    pub lib_row: Option<crate::project::libsync::LibRow>,
    /// Set by the Properties when the status row's Update button is clicked (the app takes it).
    pub lib_update: bool,
    pub zoom: f32,
    pub fit: Fit,
    pub tool: PcbTool,
    pub sel: PcbSel,
    pub layer: Layer,
    /// Visibility and colour per layer; a layer missing from the maps uses `is_visible` / `default_color`.
    pub visible: HashMap<Layer, bool>,
    pub colors: HashMap<Layer, Color32>,
    pub view3d: bool,
    /// Display units for the HUD boxes (mm or mils); set by the app before drawing.
    pub units_mm: bool,
    pub flip: bool,
    pub show_grid: bool,
    /// Selection filter of the Board Properties, in the order of `props_board::FILTERS`:
    /// the Select tool picks only the kinds that are on.
    pub sel_filter: [bool; 13],
    /// Points of the current layer of the route in progress (the Route tool); see `route_ctx`.
    pub route: Vec<Pos2>,
    /// The corner mode of the Line tool (`draw_cmds::next_line_corners`, Shift+Space) and the Space flip of its corner.
    pub line_corners: crate::route::CornerStyle,
    pub line_flip: bool,
    /// The picture the Image tool places (chosen by its first click; kept until it is placed or the tool stops).
    pub picture: Option<crate::sheet::Picture>,
    /// The rest of the route in progress: its net, sizes, targets and finished pieces.
    pub route_ctx: route_tool::RouteCtx,
    /// Options of the Route tool (remove loops, corners, width, via size); see `route_tool::RouteOptions`.
    pub route_opts: route_tool::RouteOptions,
    /// The differential pair route in progress (the DiffRoute tool); see `diff_tool::DiffCtx`.
    pub diff: diff_tool::DiffCtx,
    /// The length tuning in progress (the Tune and DiffTune tools); see `tune_tool::TuneCtx`.
    pub tune: tune_tool::TuneCtx,
    drag: Option<(Vec2, Option<Pcb>)>,
    pub undo: Vec<Pcb>,
    pub redo: Vec<Pcb>,
    pub cursor: Option<Pos2>,
    pub hotspot: bool,
    pub last_rect: Rect,
    pub prop_editing: bool,
    pub rot_deg: f32,
    pub width: f32,
    pub sections: [bool; 5],
    pub vc_tab: usize,
    /// Active tab of the PCB panel: 0 Nets, 1 Components (kept for the app session).
    pub panel_tab: usize,
    pub find: String,
    pub single_layer: bool,
    /// View Configuration > Object Visibility, one per `obj_kind::BoardKind` (the selection filter's kinds).
    pub obj_vis: [bool; obj_kind::KINDS],
    /// Transparency per object kind, 0 = solid, 1 = invisible.
    pub obj_alpha: [f32; obj_kind::KINDS],
    /// The 3D Body rows of View Configuration, Top (index 0) and Bottom (1): whether the projections of the
    /// components' bodies on that side are drawn (2D and the pseudo-3D view).
    pub body_vis: [bool; 2],
    /// Colour of the 3D Body rows, Top and Bottom: the projections of the components' bodies in 2D.
    pub body_colors: [Color32; 2],
    /// View Configuration > Layers: list every Mechanical layer, not only the ones in use.
    pub show_all_layers: bool,
    pub pad_numbers: bool,
    /// View Configuration > Additional Options: the origin marker (cross and circle) at the display origin.
    pub show_origin: bool,
    /// The points of the Measure Distance / Measure Angle tool (board mm); not part of the document.
    pub measure: measure::MeasureState,
    /// Grid zone selected in the Grid Manager table (index into `Pcb::grid_zones`).
    pub grid_sel: Option<usize>,
    /// Grid zone whose area is being picked on the board (Area > Pick), and the press point of its drag.
    pub grid_pick: Option<usize>,
    pub grid_pick_from: Option<Pos2>,
    /// Diameter (mm) of the next hole the Hole tool places; set by the last hole placed or edited.
    pub hole_dia: f32,
    pub place_value: Option<String>,
    /// Library component chosen in the Components panel; its footprint goes on the next placement.
    pub place_comp: Option<PlaceComp>,
    /// A Place Selected Components run in progress (`reposition`); None when no run is active.
    pub reposition: Option<reposition::Reposition>,
    /// A reference-point pick of the selection (Move, Mirror, Rotate; `ref_pick`), None when none runs.
    pub ref_pick: Option<ref_pick::RefPick>,
    /// Corners of a board shape being drawn (Redefine Board Shape tool).
    pub outline: outline::OutlineEdit,
    /// Draw the ratsnest (missing connections) over the copper in 2D.
    pub show_ratsnest: bool,
    /// The ratsnest of the board, recomputed only when the board changes.
    pub rats: crate::board::connectivity::RatsnestCache,
    /// The editor's hit-test index, rebuilt when `edit_gen` moves (`board::spatial`).
    pub hits: crate::board::spatial::HitIndex,
    /// Plane copper of the negative plane layers, triangulated per edit.
    pub planes: draw2d::PlaneCache,
    /// Change counter of the board: bumped by every edit (the editor frame, undo and redo, MCP,
    /// ECO, the dialogs). The ratsnest and the 3D meshes are rebuilt when it changes, so a board
    /// edited without a bump would show stale caches. Starts at 0 for a new state.
    pub edit_gen: u64,
    /// Design rule violations of the board, from the last check; drawn as markers in 2D.
    pub violations: Vec<crate::drc::Violation>,
    /// Draw the violation markers and item highlights (default on).
    pub show_violations: bool,
    /// Re-run the rule check after edits, at most every `drc_view::DRC_DEBOUNCE` (default on).
    pub online_drc: bool,
    /// The board changed and the online check has not run for that change yet.
    pub drc_pending: bool,
    /// When the rule check last ran; the debounce of the online check.
    pub drc_last_run: Option<std::time::Instant>,
    /// The `edit_gen` the online check last ran for. A board whose `edit_gen` differs has changed since.
    pub drc_gen: u64,
    /// The rule check running in the background for this board (online or full), see `drc_view::start_job`.
    pub drc_job: Option<drc_view::DrcJob>,
    /// An `edit_gen` the user cancelled a check at: no online run starts until the board changes.
    pub drc_skip_gen: Option<u64>,
    /// Violation reached with Browse Violations (index into `violations`).
    pub violation_index: Option<usize>,
    /// Results of the legacy checks of the last full Design Rule Check (level 0 = error, else warning; no
    /// position): rows of the DRC tab of the Messages panel without a marker.
    pub drc_legacy: Vec<(u8, String)>,
    /// Violations the person removed from the DRC tab (or cleared): a Live DRC run leaves them out while they
    /// are unchanged; the next full Design Rule Check forgets them (see `drc_view::settle`).
    pub drc_dismissed: Vec<crate::drc::Violation>,
    /// Box (board mm) the view zooms onto before the next frame is drawn: a violation reached from the DRC
    /// tab or by Browse Violations (see `drc_view::apply_focus`).
    pub drc_focus: Option<Rect>,
    /// Camera of the GL 3D view (view3d), kept while the 3D mode is on.
    pub cam3d: crate::view3d::Camera,
    /// Meshes and GPU state of the GL 3D view of this board.
    pub scene3d: crate::view3d::SharedScene,
    /// How footprint model files are found for the 3D view (set by the app before each draw).
    pub model_ctx: crate::mesh3d::model_paths::ModelContext,
    /// Panel copies drawn greyed: outlines and track polylines, set by the app for a panel.
    pub panel_copies: (Vec<Vec<crate::units::Pt>>, Vec<Vec<crate::units::Pt>>),
    /// The 3D camera has been fitted to the board since the 3D mode was entered.
    pub cam_inited: bool,
    /// A view of the switcher asked for this frame (a key or a tile): the app carries it out, since view 1 is
    /// the tab of the assembly document that holds the board, and 2 and 3 of an assembly go back to a board.
    pub view_req: Option<view_switch::BoardView>,
    /// For an assembly document's state: the board view 1 was entered from (keys 2 and 3 go back to it).
    pub asm_from: Option<u64>,
    /// The board is in an assembly of its project, so view 1 can be selected (set by the app).
    pub asm_available: bool,
    /// Combined 3D scene of that assembly, its caches and undo history.
    pub asm: crate::project::assembly_ops::AssemblyScene,
    /// Net drawn highlighted: the rest of the board is dimmed (see `highlight.rs`).
    pub highlight_net: Option<NetId>,
    /// The Nets mode of the PCB panel and its cached net rows.
    pub nets: nets_panel::NetsView,
    /// The Components section of the PCB panel: its search, sort, zoom toggle and cached rows.
    pub comps: components_panel::CompsView,
    /// Board area to zoom to on the next frame (set by the Nets list), in board millimetres.
    pub focus_rect: Option<Rect>,
    /// Edit > Origin > Set: the next click on the board sets `Pcb::origin` (see `origin.rs`).
    pub pending_origin: bool,
    /// Every selected object, `sel` included; read through `selection::selected`.
    pub multi: Vec<PcbSel>,
    /// Rubber band and group move in progress.
    pub multi_drag: selection::MultiDrag,
    /// A track segment or board line dragged across itself (see `seg_drag`).
    pub seg_drag: Option<seg_drag::SegDrag>,
    /// A vertex of a selected track or line dragged (or a new one split off by Ctrl+press, see `vertex_drag`).
    pub vert_drag: Option<vertex_drag::VertDrag>,
    /// A vertex of a selected pour, cutout, region, keep-out or graphic polygon dragged (see `poly_edit`).
    pub poly_drag: Option<poly_edit::PolyDrag>,
    /// The vertex of the selected polygon picked by a click on its handle; Delete removes it.
    pub poly_vert: Option<(PcbSel, usize)>,
    /// Edit Area of a stitching area: the outline being drawn (see `stitch_area`).
    pub stitch_draw: Option<stitch_area::StitchDraw>,
    /// An Edit Area drawing for the stitching dialog that ended: the outline (None = dropped), taken by the app.
    pub stitch_drawn: Option<stitch_area::Drawn>,
    /// A double click on a via of a stitching area: the id of the area whose Add Stitching dialog the app opens.
    pub stitch_edit: Option<u32>,
    /// The keep-away zones of the selected stitching area, hatched while it is selected (`stitch_area::draw_keepaway`).
    pub stitch_hatch: stitch_area::HatchCache,
    /// A note box resized by one of its handles (see `obj_shapes::NoteResize`).
    pub note_drag: Option<obj_shapes::NoteResize>,
    /// A string or designator sized by its corner handle (`text_handle`).
    pub text_drag: Option<crate::canvas::text_handle::TextResize<Pcb>>,
    /// The handle of the selected room being dragged (resize, see `room_move::resize_to`).
    pub room_handle: Option<u8>,
    /// Tab presses since the last selection by click, band or list (see `select_connected`).
    pub tab_stage: u8,
    /// Zoom and pan motion of the 2D view: coarse text and simple drawing while it moves (U4, `lod`).
    pub motion: crate::lod::Motion,
}

impl PcbState {
    pub(super) fn obj_col(&self, o: usize, c: Color32) -> Option<Color32> {
        if !self.obj_vis[o] {
            return None;
        }
        Some(c.gamma_multiply(1.0 - self.obj_alpha[o].clamp(0.0, 0.95)))
    }
}

impl PcbState {
    pub fn new() -> Self {
        PcbState {
            offset: Vec2::ZERO,
            lib_row: None,
            lib_update: false,
            zoom: 8.0,
            fit: Fit::Paper,
            tool: PcbTool::Select,
            sel: PcbSel::None,
            layer: Layer::Top,
            visible: HashMap::new(),
            colors: HashMap::new(),
            view3d: false,
            units_mm: true,
            flip: false,
            show_grid: true,
            sel_filter: [true; 13],
            route: vec![],
            line_corners: crate::route::CornerStyle::Any,
            line_flip: false,
            picture: None,
            route_ctx: Default::default(),
            route_opts: Default::default(),
            diff: Default::default(),
            tune: Default::default(),
            drag: None,
            undo: vec![],
            redo: vec![],
            cursor: None,
            hotspot: false,
            last_rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            prop_editing: false,
            rot_deg: 0.0,
            width: 0.3,
            sections: [true; 5],
            vc_tab: 0,
            panel_tab: 0,
            find: String::new(),
            single_layer: false,
            obj_vis: [true; obj_kind::KINDS],
            obj_alpha: [0.0; obj_kind::KINDS],
            body_vis: [true; 2],
            body_colors: [BODY_TOP_COLOR, BODY_BOTTOM_COLOR],
            show_all_layers: false,
            pad_numbers: false,
            show_origin: true,
            measure: measure::MeasureState::default(),
            grid_sel: None,
            grid_pick: None,
            grid_pick_from: None,
            hole_dia: 3.2,
            place_value: None,
            place_comp: None,
            reposition: None,
            ref_pick: None,
            outline: Default::default(),
            show_ratsnest: true,
            rats: Default::default(),
            hits: Default::default(),
            planes: Default::default(),
            edit_gen: 0,
            model_ctx: Default::default(),
            panel_copies: Default::default(),
            violations: vec![],
            show_violations: true,
            online_drc: true,
            drc_pending: false,
            drc_last_run: None,
            drc_gen: 0,
            drc_job: None,
            drc_skip_gen: None,
            violation_index: None,
            drc_legacy: vec![],
            drc_dismissed: vec![],
            drc_focus: None,
            cam3d: Default::default(),
            scene3d: Default::default(),
            cam_inited: false,
            view_req: None,
            asm_from: None,
            asm_available: false,
            asm: Default::default(),
            highlight_net: None,
            nets: Default::default(),
            comps: Default::default(),
            focus_rect: None,
            pending_origin: false,
            multi: vec![],
            menu_cmd: None,
            shape_warning: None,
            shape_gen: None,
            notice: None,
            pick_cycle: None,
            fp_choices: vec![],
            fp_pick: None,
            fp_bom_type: None,
            fp_type_pick: None,
            fp_multi: Default::default(),
            board_docs: Default::default(),
            fp_multi_req: None,
            part_feed: Default::default(),
            copper_pins: Default::default(),
            part_req: Default::default(),
            multi_drag: Default::default(),
            seg_drag: None,
            vert_drag: None,
            poly_drag: None,
            poly_vert: None,
            stitch_draw: None,
            stitch_drawn: None,
            stitch_edit: None,
            stitch_hatch: None,
            note_drag: None,
            text_drag: None,
            room_handle: None,
            tab_stage: 0,
            motion: Default::default(),
        }
    }

    pub fn is_visible(&self, l: Layer) -> bool {
        self.visible.get(&l).copied().unwrap_or(true)
    }

    pub fn color(&self, l: Layer) -> Color32 {
        self.colors.get(&l).copied().unwrap_or_else(|| default_color(l))
    }

    pub fn set_tool(&mut self, t: PcbTool) {
        self.tool = t;
        self.route.clear();
        self.route_ctx = Default::default();
        self.diff = Default::default();
        self.tune = Default::default();
        self.rot_deg = 0.0;
        self.measure.clear();
        self.grid_pick = None;
        self.grid_pick_from = None;
        self.place_value = None;
        self.place_comp = None;
        self.outline.clear();
    }
}

/// Space while placing: the object being placed turns a quarter turn counter-clockwise (`PcbState::rot_deg`).
pub fn turn_placement(st: &mut PcbState) {
    st.rot_deg = (st.rot_deg + space_turn_deg(st.flip)).rem_euclid(360.0);
}

/// The string the Text tool places at `pos`: "String" in the layer, turned by the placement turn (Space).
pub fn placed_text(st: &PcbState, layer: Layer, pos: Pt) -> PcbText {
    PcbText {
        locked: false,
        rot_deg: st.rot_deg,
        layer,
        pos,
        text: "String".into(),
        height: Nm::from_mm(1.5),
        style: None,
    }
}

/// A library component armed for placement: the footprints it creates carry its name, and the
/// footprint definition is copied into the board.
#[derive(Clone, Debug)]
pub struct PlaceComp {
    pub name: String,
    pub footprint: FootprintDef,
}

pub(super) struct PView {
    v: View,
    flip: bool,
    bw: f32,
}

impl PView {
    pub(super) fn s(&self, w: Pos2) -> Pos2 {
        self.v.to_screen(if self.flip { pos2(self.bw - w.x, w.y) } else { w })
    }
    pub(super) fn w(&self, s: Pos2) -> Pos2 {
        let w = self.v.to_world(s);
        if self.flip {
            pos2(self.bw - w.x, w.y)
        } else {
            w
        }
    }
    pub(super) fn z(&self) -> f32 {
        self.v.zoom
    }
}

// ---------------------------------------------------------------- editor

/// Paints the icon of a tool inside `rect` (used by the document toolbar).
pub(crate) fn paint_tool_icon(p: &Painter, rect: Rect, t: PcbTool, layer_col: Color32) {
    let c = rect.center();
    let fg = Color32::from_rgb(0xd8, 0xd8, 0xd8);
    let blue = Color32::from_rgb(0x6a, 0x9c, 0xf0);
    match t {
        PcbTool::Select => crate::ui_kit::paint_select_move(p, c, Color32::from_rgb(0xe8, 0xee, 0xf8)),
        PcbTool::Route => {
            p.add(Shape::line(
                vec![c + vec2(-9.0, 6.0), c + vec2(-3.0, 6.0), c + vec2(3.0, -2.0), c + vec2(9.0, -2.0)],
                Stroke::new(2.5_f32, layer_col),
            ));
        }
        PcbTool::Via => {
            p.circle_filled(c, 6.0, Color32::from_rgb(0xc0, 0xc0, 0xc0));
            p.circle_filled(c, 2.5, VIA_HOLE);
        }
        // Mechanical hole: a bare drill (no copper ring) with its centre cross reaching past the edge.
        PcbTool::Hole => {
            let rim = Color32::from_rgb(0xb8, 0xb8, 0xb8);
            p.circle_filled(c, 6.5, Color32::from_rgb(0x14, 0x14, 0x14));
            p.circle_stroke(c, 6.5, Stroke::new(1.4_f32, rim));
            let s = Stroke::new(1.0_f32, rim);
            for (a, b) in [
                (vec2(-9.5, 0.0), vec2(-3.0, 0.0)),
                (vec2(3.0, 0.0), vec2(9.5, 0.0)),
                (vec2(0.0, -9.5), vec2(0.0, -3.0)),
                (vec2(0.0, 3.0), vec2(0.0, 9.5)),
            ] {
                p.line_segment([c + a, c + b], s);
            }
        }
        PcbTool::Text => {
            p.text(c, Align2::CENTER_CENTER, "A", ui_kit::bold(16.0), Color32::from_rgb(0xe8, 0xe0, 0x60));
        }
        PcbTool::Measure | PcbTool::MeasureAngle => {
            ui_kit::paint_icon(p, Rect::from_center_size(c, vec2(16.0, 16.0)), ui_kit::Icon::Measure);
        }
        PcbTool::Place(name) => {
            if let Some(def) = builtin_footprint(name) {
                let bb = geom::courtyard(&def);
                let s = 16.0 / bb.width().max(bb.height());
                let f = Footprint {
                    pad_connect: vec![],
                    pad_classes: vec![],
                    uid: 0,
                    footprint: name.into(),
                    designator: String::new(),
                    comment: String::new(),
                    pos: [Nm::ZERO, Nm::ZERO],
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
                };
                let pv = PView {
                    v: View {
                        origin: c - bb.center().to_vec2() * s,
                        zoom: s,
                    },
                    flip: false,
                    bw: 0.0,
                };
                for pad in &def.pads {
                    draw_pad(p, &pv, &f, pad, Color32::from_rgb(0xc8, 0xa0, 0x40), Color32::from_rgb(0x30, 0x30, 0x30));
                }
                for g in &def.graphics {
                    if let FpGraphic::Line { a, b, .. } = g {
                        p.line_segment([pv.s(fx(&f, vec_mm(*a))), pv.s(fx(&f, vec_mm(*b)))], Stroke::new(1.0_f32, fg));
                    }
                }
            }
        }
        // Line/Graphics: one blue for every entry, as the schematic's drawing tools (`toolbar::obj_icon`).
        PcbTool::Arc | PcbTool::Fill | PcbTool::Region => obj_copper::tool_icon(p, c, t, blue),
        PcbTool::Line => {
            p.add(Shape::line(
                vec![c + vec2(-8.0, 6.0), c + vec2(-2.0, -5.0), c + vec2(3.0, 2.0), c + vec2(8.0, -6.0)],
                Stroke::new(1.8_f32, blue),
            ));
        }
        PcbTool::Pour => obj_pour::tool_icon(p, c, layer_col),
        // Cutout: the pour's shape with a square window cut out of it, edged by a dashed line.
        PcbTool::PourCutout => {
            obj_pour::tool_icon(p, c, layer_col);
            let w = Rect::from_center_size(c + vec2(-0.5, 0.0), vec2(8.0, 7.0));
            p.rect_filled(w, 0.0, Color32::from_rgb(0x1e, 0x1e, 0x1e));
            let pts = [w.left_top(), w.right_top(), w.right_bottom(), w.left_bottom(), w.left_top()];
            p.extend(Shape::dashed_line(&pts, Stroke::new(1.0_f32, Color32::WHITE), 2.0, 1.5));
        }
        PcbTool::DiffRoute => {
            for pts in [
                [(-9.0, -1.0), (-3.0, -1.0), (3.0, -7.0), (9.0, -7.0)],
                [(-9.0, 6.0), (-3.0, 6.0), (3.0, 0.0), (9.0, 0.0)],
            ] {
                p.add(Shape::line(pts.iter().map(|q| c + vec2(q.0, q.1)).collect(), Stroke::new(1.8_f32, layer_col)));
            }
        }
        PcbTool::Tune | PcbTool::DiffTune => {
            let dys: &[f32] = if t == PcbTool::DiffTune { &[-2.5, 2.5] } else { &[0.0] };
            for dy in dys {
                let pts: Vec<Pos2> = [
                    (-9.0, 5.0),
                    (-9.0, -5.0),
                    (-5.0, -5.0),
                    (-5.0, 5.0),
                    (-1.0, 5.0),
                    (-1.0, -5.0),
                    (3.0, -5.0),
                    (3.0, 5.0),
                    (7.0, 5.0),
                    (7.0, -5.0),
                    (9.0, -5.0),
                ]
                .iter()
                .map(|q| c + vec2(q.0, q.1 + dy))
                .collect();
                p.add(Shape::line(pts, Stroke::new(1.6_f32, layer_col)));
            }
        }
        PcbTool::BoardShape => outline::paint_icon(p, c, fg),
        PcbTool::KeepOut | PcbTool::Dimension | PcbTool::Room => obj_graphics::paint_tool_icon(p, c, t),
        // The note and shape tools are drawn by the toolbar entries (their schematic icons).
        PcbTool::Note | PcbTool::Shape(_) => {}
    }
}

/// The rows of the board canvas's right-click menu; returns the command picked this frame.
fn canvas_menu(ui: &mut Ui, has_sel: bool, room_copy: bool) -> Option<CanvasCmd> {
    let mut out = None;
    let rows = [
        (CanvasCmd::Cut, "Cut", "Ctrl+X", has_sel),
        (CanvasCmd::Copy, "Copy", "Ctrl+C", has_sel),
        (CanvasCmd::Paste, "Paste", "Ctrl+V", true),
        (CanvasCmd::Delete, "Delete", "Del", has_sel),
    ];
    for (cmd, text, keys, enabled) in rows {
        if crate::ui_kit::menu_row(ui, None, None, text, keys, enabled) {
            out = Some(cmd);
        }
    }
    ui.separator();
    if crate::ui_kit::menu_row(ui, None, None, "Copy Room Format...", "", room_copy) {
        out = Some(CanvasCmd::CopyRoomFormat);
    }
    if crate::ui_kit::menu_row(ui, None, None, "Properties", "", true) {
        out = Some(CanvasCmd::Properties);
    }
    if out.is_some() {
        ui.close_menu();
    }
    out
}

/// The hit the selection takes: none when the object's kind is filtered out, or when it is a room and the Rooms
/// layer is hidden (a hidden layer's objects are not picked).
fn filter_hit(st: &PcbState, h: PcbSel) -> PcbSel {
    if matches!(h, PcbSel::Room(_)) && !st.is_visible(Layer::Rooms) {
        PcbSel::None
    } else {
        h
    }
}

/// The objects under `w` a pick can give, in pick order (`route::hits_at`, hidden rooms left out).
/// A via of a stitching area picks the area (`stitch_area::group_hit`); the outline of an area picks it too.
fn candidates(pcb: &Pcb, st: &mut PcbState, w: Pos2, tol: f32) -> Vec<PcbSel> {
    let mask = obj_kind::pick_mask(&st.sel_filter, &st.obj_vis);
    let mut all = hits_at(pcb, st.hits.get(pcb, st.edit_gen), w, tol, st.view3d, st.flip, &mask);
    if props_board::filter_allows(&mask, PcbSel::Via(0)) && !st.view3d {
        all.extend(stitch_area::outline_hits(pcb, w, tol));
    }
    let mut out: Vec<PcbSel> = Vec::with_capacity(all.len());
    for s in all {
        let s = stitch_area::group_hit(pcb, st, filter_hit(st, s));
        if s != PcbSel::None && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

/// Whether `w` is on the body of an unlocked object of the selection, where a press drags the selection. A pad
/// counts when it is selected or its component is (a press there drags the component).
fn over_selected_body(pcb: &Pcb, st: &mut PcbState, w: Pos2, tol: f32) -> bool {
    let sel = selection::selected(st);
    !sel.is_empty()
        && candidates(pcb, st, w, tol)
            .into_iter()
            .any(|h| (sel.contains(&h) || sel.contains(&selection::component_of(h))) && !selection::is_locked(pcb, h))
}

/// The object a press or a right click at a pick takes: the pick itself, except a pad of a selected component,
/// which keeps the component (a press there drags it, the context menu acts on it).
fn keep_selected_component(st: &PcbState, h: PcbSel) -> PcbSel {
    let fp = selection::component_of(h);
    if fp != h && !selection::is_selected(st, h) && selection::is_selected(st, fp) {
        fp
    } else {
        h
    }
}

#[cfg(test)]
mod rooms_layer_tests {
    use super::*;

    #[test]
    fn hiding_the_rooms_layer_stops_rooms_being_picked() {
        let mut st = PcbState::new();
        assert_eq!(filter_hit(&st, PcbSel::Room(0)), PcbSel::Room(0), "rooms are picked by default");
        st.visible.insert(Layer::Rooms, false);
        assert_eq!(filter_hit(&st, PcbSel::Room(0)), PcbSel::None, "a hidden Rooms layer picks nothing");
        assert_eq!(filter_hit(&st, PcbSel::Fp(0)), PcbSel::Fp(0), "other objects are not affected");
        assert!(!Layer::Rooms.is_copper() && Layer::Rooms.name() == "Rooms");
    }
}

/// The board editor. Returns true when the board changed.
pub fn pcb_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState) -> bool {
    let mut changed = false;
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = resp.rect;
    let painter = painter.with_clip_rect(rect);
    crate::canvas::hud::recentre(&mut st.offset, st.last_rect, rect);
    st.last_rect = rect;
    // The GL 3D view (view3d) when the mode is on and the backend can draw it; else the painted view.
    let gl3d = st.view3d && crate::view3d::gl_available();
    let scene = st.scene3d.clone();
    // The view cube (3D only) is on top of the canvas: a pointer on it does not reach the canvas.
    let cube = if gl3d {
        crate::view3d::view_cube::handle(ui, rect, &mut st.cam3d)
    } else {
        Default::default()
    };
    // Home on the view cube fits the board, as Ctrl+0 does (the camera keeps the iso angles it was given).
    if cube.clicked == Some(crate::view3d::view_cube::Command::Home) {
        st.cam_inited = false;
    }
    if gl3d {
        // The board's own scene: the assembly (view 1) is drawn by its document's tab, with its own GPU
        // meshes, so switching views never rebuilds or uploads this one again.
        if let Ok(mut s) = scene.lock() {
            s.sync(pcb, st.edit_gen, &st.model_ctx, st.body_vis);
        }
        if st.fit != Fit::None || !st.cam_inited {
            draw3d::fit_camera(st, &scene);
        }
    }
    if !gl3d {
        match st.fit {
            Fit::Paper | Fit::Content => {
                let mut bb = pcb_bbox(pcb);
                if st.fit == Fit::Content {
                    for f in &pcb.footprints {
                        bb = bb.union(fp_bbox(pcb, f));
                    }
                }
                if st.flip {
                    bb = geom::flip_rect(pcb, bb);
                }
                // Centred between the floating tool bar and the boxes at the bottom (view, layers, coordinates).
                let bottom = hud::bottom_room(rect, pcb.bar_layers().len(), st.view3d);
                fit_rect_inset(&mut st.offset, &mut st.zoom, rect, crate::canvas::hud::TOP_ROOM, bottom, bb, 2.0);
            }
            Fit::None => {}
        }
    }
    st.fit = Fit::None;
    highlight::apply_focus(pcb, st);
    drc_view::apply_focus(pcb, st);

    if let Some(hp) = resp.hover_pos() {
        let (scroll, zd) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
        if gl3d {
            if scroll != 0.0 && !cube.hot {
                st.cam3d.zoom((-scroll * 0.002).exp());
            }
            if zd != 1.0 && !cube.hot {
                st.cam3d.zoom(1.0 / zd);
            }
        } else {
            if scroll != 0.0 {
                zoom_by(st, (scroll * 0.002).exp(), Some(hp));
            }
            if zd != 1.0 {
                zoom_by(st, zd, Some(hp));
            }
        }
    }
    // A Ctrl+press on a segment is reported as a secondary press on macOS; while a vertex drag runs, that button
    // edits the board and must not pan the view.
    if (resp.dragged_by(PointerButton::Secondary) && st.vert_drag.is_none() && st.poly_drag.is_none()) || resp.dragged_by(PointerButton::Middle) {
        if gl3d {
            let d = resp.drag_delta() / rect.height();
            if !cube.hot {
                st.cam3d.pan(d.x, d.y);
            }
        } else {
            st.offset += resp.drag_delta();
        }
    }

    let pv = PView {
        v: View {
            origin: rect.min + st.offset,
            zoom: st.zoom,
        },
        flip: st.flip,
        bw: pcb.flip_axis().mm(),
    };
    let tol = 4.0 / st.zoom;
    let hover_w = resp.hover_pos().map(|p| pv.w(p));
    let latest_w = ui.input(|i| i.pointer.latest_pos()).map(|p| pv.w(p));
    let grid = pcb.grid.mm().max(0.01);
    // The cursor snap follows `Pcb::snap_to` (pads, guide crossings, grid); see `guides::snap_cursor`.
    let zoom = st.zoom;
    let snapped = |w: Pos2| guides::snap_cursor(pcb, w, zoom);
    let hover_snap = hover_w.map(snapped);
    st.hotspot = hover_w.is_some_and(|w| hotspot(pcb, w).is_some());
    st.cursor = hover_snap;

    selection::sync(pcb, st);
    if !ui.ctx().wants_keyboard_input() {
        let (esc, space, k1, k2, k3) = ui.input(|i| {
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Space),
                i.key_pressed(Key::Num1),
                i.key_pressed(Key::Num2),
                i.key_pressed(Key::Num3),
            )
        });
        if esc && st.stitch_draw.is_some() {
            // Esc ends an Edit Area drawing first (three corners or more make the outline).
            changed |= stitch_area::end_draw(pcb, st);
        } else if esc && st.ref_pick.is_some() {
            // Esc ends a reference-point pick first; a Move that moved is put back.
            changed |= ref_pick::cancel(pcb, st);
        } else if esc && st.reposition.is_some() {
            // Esc stops a Place Selected Components run first; the placed footprints stay.
            changed |= reposition::stop(pcb, st);
        } else if esc {
            // Esc cancels an Area > Pick first.
            st.grid_pick = None;
            st.grid_pick_from = None;
            if st.tool == PcbTool::Route && !st.route.is_empty() {
                finish_route(pcb, st, &mut changed);
            } else if st.tool == PcbTool::Line && !st.route.is_empty() {
                // Esc ends the line being drawn; the next Esc ends the tool.
                obj_graphics::finish_line(pcb, st, &mut changed);
            } else if st.tool == PcbTool::DiffRoute && st.diff.pair.is_some() {
                diff_tool::end(st);
            } else if matches!(st.tool, PcbTool::Tune | PcbTool::DiffTune) && !st.tune.net.is_none() {
                tune_tool::clear(st);
            } else if !obj_copper::cancel_pending(st) && !obj_pour::cancel_pending(st) {
                st.set_tool(PcbTool::Select);
                selection::clear(st);
                highlight::clear(st);
            }
        }
        if space && st.reposition.is_none() {
            match st.tool {
                // Space turns the object being placed a quarter turn: a footprint, a string (the text's rotation) and a
                // fill box (its rotation about its centre). Vias, holes, dimensions and polygon outlines have none.
                PcbTool::Place(_) | PcbTool::Text | PcbTool::Fill => turn_placement(st),
                PcbTool::Select => changed |= ref_pick::space(pcb, st),
                // While a route runs, Space flips which way its straight 45/90 corner goes.
                PcbTool::Route => st.route_ctx.corner_flip = !st.route_ctx.corner_flip,
                // Shift+Space steps the Line tool's corner mode; Space flips its corner.
                PcbTool::Line if ui.input(|i| i.modifiers.shift) => st.line_corners = crate::app::draw_cmds::next_line_corners(st.line_corners),
                PcbTool::Line => st.line_flip = !st.line_flip,
                PcbTool::DiffRoute => diff_tool::toggle_flip(st),
                _ => {}
            }
        }
        // X and Y (no modifier) mirror the selection left-right and top-bottom, with the Select tool: a reference
        // point is picked first, or the drag of a selection mirrors about its grab point (`ref_pick`).
        if st.tool == PcbTool::Select && st.reposition.is_none() {
            let (mx, my, m) = ui.input(|i| {
                (
                    i.key_pressed(Key::X) && !i.modifiers.any(),
                    i.key_pressed(Key::Y) && !i.modifiers.any(),
                    i.key_pressed(Key::M) && !i.modifiers.any(),
                )
            });
            if mx {
                changed |= ref_pick::key_mirror(pcb, st, MirrorAxis::X);
            }
            if my {
                changed |= ref_pick::key_mirror(pcb, st, MirrorAxis::Y);
            }
            // M moves the selection: a reference point is picked first (`ref_pick`).
            if m && st.ref_pick.is_none() && st.drag.is_none() && st.multi_drag.group.is_none() {
                changed |= ref_pick::begin(pcb, st, ref_pick::RefOp::Move);
            }
        }
        if ui.input_mut(|i| i.consume_shortcut(&eframe::egui::KeyboardShortcut::new(eframe::egui::Modifiers::COMMAND, Key::A))) {
            selection::select_all(pcb, st);
        }
        if k1 {
            view_switch::select(st, view_switch::BoardView::Assembly);
        }
        // While a route runs, `2` puts a via there instead of switching to the 2D view.
        let routing = st.tool == PcbTool::Route && !st.route.is_empty();
        if k2 && !routing {
            view_switch::select(st, view_switch::BoardView::TwoD);
        }
        if k3 {
            view_switch::select(st, view_switch::BoardView::ThreeD);
        }
        if gl3d {
            // F views the board from the other side; 0 fits the camera to the board (Ctrl+0 is the menu command
            // Fit Document; Shift+B is Flip Board).
            let (kf, k0) = ui.input(|i| (i.key_pressed(Key::F) && !i.modifiers.command, i.key_pressed(Key::Num0) && !i.modifiers.command));
            if kf {
                st.cam3d.flip_side();
            }
            if k0 {
                st.cam_inited = false;
                ui.ctx().request_repaint();
            }
        }
        if ui.input(|i| i.key_pressed(Key::Enter)) {
            obj_graphics::enter(pcb, st, &mut changed);
            obj_shapes::enter(pcb, st, &mut changed);
        }
        if st.tool == PcbTool::Route {
            // `*` and `+` go up the layer stack, `-` down it (text events, so the numpad `*` works too).
            let steps: Vec<i32> = ui.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        Event::Text(t) if t.as_str() == "*" || t.as_str() == "+" => Some(1),
                        Event::Text(t) if t.as_str() == "-" => Some(-1),
                        _ => None,
                    })
                    .collect()
            });
            for s in steps {
                rt::switch_layer(pcb, st, hover_snap, s, &mut changed);
            }
            // Shift+R cycles the routing mode (Ignore, Walkaround, Push, Hug).
            if ui.input(|i| i.key_pressed(Key::R) && i.modifiers.shift) {
                rt::cycle_mode(st);
            }
            if routing && k2 {
                rt::via_here(pcb, st, hover_snap, &mut changed);
            }
            // Backspace takes back the last committed step of the route in progress.
            if !st.route.is_empty() && ui.input(|i| i.key_pressed(Key::Backspace)) {
                let _ = rt::backspace(pcb, st, &mut changed);
            }
        }
    }

    // A pick that runs now (started by a key above, or still running) owns the pointer: no selection click, no menu.
    let picking = st.ref_pick.is_some();
    let press_w = ui.input(|i| i.pointer.press_origin()).map(|p| pv.w(p));
    if gl3d {
        if !cube.hot {
            draw3d::gl_input(st, pcb, &resp, &scene);
        }
    } else {
        if st.pending_origin {
            changed |= origin::place_input(pcb, st, ui, &resp, hover_snap);
        } else if st.reposition.is_some() {
            // A Place Selected Components run takes the pointer and the Space and L keys (`reposition::input`).
            let (space, l) = ui.input(|i| (i.key_pressed(Key::Space), i.key_pressed(Key::L)));
            let keys = (space && !ui.ctx().wants_keyboard_input(), l && !ui.ctx().wants_keyboard_input());
            changed |= reposition::input(pcb, st, &resp, hover_snap, keys);
        } else if st.stitch_draw.is_some() {
            // Edit Area of a stitching area takes the pointer: clicks add corners (`stitch_area::draw_input`).
            changed |= stitch_area::draw_input(pcb, st, &resp, ui, hover_snap);
        } else if st.ref_pick.is_some() {
            // A reference-point pick takes the pointer: a click picks or drops, a right-click or a tool change cancels.
            changed |= ref_pick::input(pcb, st, &resp, hover_w, zoom);
        } else if st.grid_pick.is_none() {
            // While a grid zone's area is picked, the drag belongs to the pick (grid_zones::pick_input): no tool input.
            match st.tool {
                PcbTool::Select => {
                    let shift = ui.input(|i| i.modifiers.shift);
                    let net_mod = ui.input(|i| crate::ui_kit::net_modifier(i.modifiers.command, i.modifiers.ctrl));
                    let handle_tol = 6.0 / pv.z();
                    // Ctrl/Cmd press on the middle of the selected segment or line: a new vertex there, dragged from the
                    // press on (one undo step with the drag). Ctrl+click on macOS arrives as a secondary press.
                    // `consumed`: the press was a vertex handle or a split, so it selects nothing.
                    let mut consumed = false;
                    let pressed = ui.input(|i| i.pointer.button_pressed(PointerButton::Primary) || i.pointer.button_pressed(PointerButton::Secondary));
                    let primary_pressed = ui.input(|i| i.pointer.button_pressed(PointerButton::Primary));
                    if net_mod
                        && pressed
                        && resp.hovered()
                        && st.vert_drag.is_none()
                        && st.poly_drag.is_none()
                        && selection::selected(st).len() == 1
                        && !selection::is_locked(pcb, st.sel)
                    {
                        let on_handle = press_w.is_some_and(|pw| {
                            vertex_drag::handle_at(pcb, st.sel, pw, handle_tol).is_some() || poly_edit::handle_at(pcb, st.sel, pw, handle_tol).is_some()
                        });
                        if let Some(pw) = press_w.filter(|_| !on_handle) {
                            if let Some(vd) = vertex_drag::split_at_press(pcb, st, pw, tol) {
                                st.vert_drag = Some(vd);
                                consumed = true;
                                changed = true;
                            } else if let Some(pd) = poly_edit::insert_at_press(pcb, st, pw, tol) {
                                st.poly_drag = Some(pd);
                                consumed = true;
                                changed = true;
                            }
                        }
                    }
                    // A click on a polygon handle picks that vertex (Delete removes it); a click elsewhere picks none.
                    if primary_pressed && resp.hovered() && st.vert_drag.is_none() && st.poly_drag.is_none() {
                        st.poly_vert = press_w
                            .and_then(|pw| poly_edit::handle_at(pcb, st.sel, pw, handle_tol))
                            .filter(|_| selection::selected(st).len() == 1)
                            .map(|k| (st.sel, k));
                        consumed |= st.poly_vert.is_some();
                    }
                    // A vertex drag that is running (or was started by the split above) owns the press: nothing else starts.
                    if resp.drag_started_by(PointerButton::Primary) && st.vert_drag.is_none() && st.poly_drag.is_none() {
                        st.drag = None;
                        st.seg_drag = None;
                        st.note_drag = None;
                        st.text_drag = None;
                        st.room_handle = None;
                        st.multi_drag = Default::default();
                        let text_drag = press_w
                            .filter(|_| selection::selected(st).len() == 1)
                            .and_then(|pw| text_style::handle_start(pcb, st.sel, pw, handle_tol));
                        if let Some(td) = text_drag {
                            // A press on the corner handle of the selected text sizes it (one undo step).
                            st.text_drag = Some(td);
                        } else if let Some(nd) = press_w
                            .and_then(|pw| obj_shapes::note_handle_at(pcb, st, pw, handle_tol))
                            .map(|(i, h)| obj_shapes::note_resize_start(pcb, i, h))
                            .or_else(|| {
                                press_w
                                    .and_then(|pw| obj_shapes::shape_handle_at(pcb, st, pw, handle_tol))
                                    .map(|(i, h)| obj_shapes::shape_resize_start(pcb, i, h))
                            })
                        {
                            // A press on a handle of the selected note or rectangle resizes it (one undo step).
                            st.note_drag = Some(nd);
                        } else if let Some(h) = press_w
                            .and_then(|pw| room_move::handle_at(pcb, st.sel, pw, handle_tol))
                            .filter(|_| selection::selected(st).len() == 1 && st.is_visible(Layer::Rooms))
                        {
                            // A press on a handle of the selected room resizes its outline (the members stay).
                            st.room_handle = Some(h);
                            st.drag = Some((Vec2::ZERO, Some(pcb.clone())));
                        } else if let Some(v) = press_w.and_then(|pw| vertex_drag::handle_in_selection(pcb, st, pw, handle_tol)) {
                            // A press on a vertex handle of a selected track (or of the selected line) drags that vertex; the
                            // other selected tracks stretch with it (before the middle drag).
                            st.vert_drag = Some(vertex_drag::begin_with(pcb, v, &selection::selected(st)));
                        } else if let Some(k) = press_w
                            .and_then(|pw| poly_edit::handle_at(pcb, st.sel, pw, handle_tol))
                            .filter(|_| selection::selected(st).len() == 1)
                        {
                            // A press on a vertex handle of the selected pour, cutout, region, keep-out or polygon drags it.
                            st.poly_drag = Some(poly_edit::begin(pcb, st.sel, k));
                        } else if let Some(pw) = press_w {
                            let cands = candidates(pcb, st, pw, tol);
                            let picked = pick_in_cycle(st, pw, tol, &cands, false);
                            let h = keep_selected_component(st, picked);
                            if h == PcbSel::None {
                                // Empty space: a rubber band, applied when the button is released.
                                st.multi_drag.band = Some(pw);
                            } else {
                                if !selection::is_selected(st, h) {
                                    selection::click(st, h, shift);
                                }
                                // A locked component is selected but not moved: its move is refused with a status line.
                                let locked = selection::locked_labels(pcb, &selection::selected(st));
                                if let Some(n) = selection::locked_notice(&locked) {
                                    st.notice = Some(n);
                                }
                                // A room with a locked member is not moved either (its message says which part).
                                let room_block = match h {
                                    PcbSel::Room(ri) => room_move::blocked(pcb, ri),
                                    _ => None,
                                };
                                if let Some(n) = &room_block {
                                    st.notice = Some(n.clone());
                                }
                                if selection::selected(st).len() > 1 {
                                    // Several objects: the whole group moves (the locked ones stay), one undo step.
                                    st.drag = Some((Vec2::ZERO, Some(pcb.clone())));
                                    st.multi_drag.group = Some((guides::snap_move(pcb, pw, zoom), [Nm::ZERO; 2]));
                                } else if let Some(sd) = seg_drag::begin(pcb, h, pw).filter(|_| locked.is_empty()) {
                                    // A track segment or board line moves across itself, its neighbours follow.
                                    st.seg_drag = Some(sd);
                                } else if !locked.is_empty() || room_block.is_some() {
                                    // Nothing else starts: a locked component (or a room with one) does not move.
                                } else {
                                    let anchor = match h {
                                        // A pad drags its component: pads stay where their footprint puts them.
                                        PcbSel::Fp(i) | PcbSel::Pad(i, _) => Some(p2(pt_mm(pcb.footprints[i].pos))),
                                        PcbSel::Via(i) => Some(p2(pt_mm(pcb.vias[i].pos))),
                                        PcbSel::Text(i) => Some(p2(pt_mm(pcb.texts[i].pos))),
                                        PcbSel::FpDesignator(i) => text_style::designator_anchor(pcb, i),
                                        PcbSel::Hole(i) => Some(p2(pt_mm(pcb.holes[i].pos))),
                                        PcbSel::PourCutout(_) => obj_pour::cutout_anchor(pcb, h),
                                        PcbSel::Arc(_) | PcbSel::Fill(_) | PcbSel::Region(_) => obj_copper::anchor(pcb, h),
                                        PcbSel::StitchArea(i) => stitch_area::anchor(pcb, i),
                                        _ => obj_graphics::drag_anchor(pcb, h),
                                    };
                                    if let Some(a) = anchor {
                                        st.drag = Some((pw - a, Some(pcb.clone())));
                                    }
                                }
                            }
                        }
                    }
                    if resp.dragged_by(PointerButton::Primary) {
                        if let (Some(td), Some(mw)) = (st.text_drag.as_mut(), latest_w) {
                            if text_style::set_text_height(pcb, st.sel, td.height_at(mw)) {
                                if let Some(b) = td.take_before() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                        } else if let (Some(nd), Some(mw)) = (st.note_drag.as_mut(), latest_w) {
                            // Shift frees a picture's shape while it is resized.
                            let free = ui.input(|i| i.modifiers.shift);
                            let r = note_resize::resize_ratio(
                                nd.start,
                                nd.handle,
                                guides::snap_move(pcb, mw, zoom),
                                2.0 * grid,
                                if free { None } else { nd.ratio },
                            );
                            if obj_shapes::set_resize_rect(pcb, nd, r) {
                                if let Some(b) = nd.before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                        } else if let (Some(_), Some(mw)) = (st.seg_drag.as_ref(), latest_w) {
                            changed |= seg_drag::step(pcb, st, mw, if pcb.snap_to.grid { grid } else { 0.0 });
                        } else if let (Some(h), Some(mw)) = (st.room_handle, latest_w) {
                            // Resize: the handle follows the pointer; the members stay (see `room_move::resize_to`).
                            let m = guides::snap_move(pcb, mw, zoom);
                            let npt = pt_from_mm_f32([m.x, m.y]);
                            if let PcbSel::Room(ri) = st.sel {
                                if room_move::resize_to(pcb, ri, h, npt) {
                                    if let Some(b) = st.drag.as_mut().and_then(|d| d.1.take()) {
                                        st.undo.push(b);
                                        st.redo.clear();
                                    }
                                    changed = true;
                                }
                            }
                        } else if let (Some((sg, applied)), Some(mw)) = (st.multi_drag.group, latest_w) {
                            let m = guides::snap_move(pcb, mw, zoom);
                            let (a, b) = (pt_from_mm_f32([m.x, m.y]), pt_from_mm_f32([sg.x, sg.y]));
                            let want = [a[0] - b[0], a[1] - b[1]];
                            let inc = [want[0] - applied[0], want[1] - applied[1]];
                            if inc != [Nm::ZERO; 2] {
                                let sels = selection::selected(st);
                                selection::translate_all(pcb, &sels, inc);
                                st.multi_drag.group = Some((sg, want));
                                if let Some(bp) = st.drag.as_mut().and_then(|d| d.1.take()) {
                                    st.undo.push(bp);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                        } else if let (PcbSel::Room(ri), Some((grab, before)), Some(mw)) = (st.sel, st.drag.as_mut(), latest_w) {
                            // A room dragged by its interior moves with its members and local copper, one undo step.
                            let np = guides::snap_move(pcb, mw - *grab, zoom);
                            let npt = pt_from_mm_f32([np.x, np.y]);
                            if room_move::drag_to(pcb, ri, npt) {
                                if let Some(b) = before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                        } else if let (Some((grab, before)), Some(mw)) = (st.drag.as_mut(), latest_w) {
                            let np = guides::snap_move(pcb, mw - *grab, zoom);
                            let npt = pt_from_mm_f32([np.x, np.y]);
                            if obj_graphics::drag_to(pcb, st.sel, npt)
                                || text_style::drag_sel(pcb, st.sel, npt)
                                || obj_pour::cutout_drag_to(pcb, st.sel, npt)
                                || stitch_area::drag_to(pcb, st.sel, npt)
                            {
                                if let Some(b) = before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                            let slot = match st.sel {
                                PcbSel::Fp(i) | PcbSel::Pad(i, _) if i < pcb.footprints.len() => Some(&mut pcb.footprints[i].pos),
                                PcbSel::Via(i) if i < pcb.vias.len() => Some(&mut pcb.vias[i].pos),
                                PcbSel::Text(i) if i < pcb.texts.len() => Some(&mut pcb.texts[i].pos),
                                PcbSel::Hole(i) if i < pcb.holes.len() => Some(&mut pcb.holes[i].pos),
                                _ => None,
                            };
                            if let Some(pos) = slot {
                                if *pos != npt {
                                    if let Some(b) = before.take() {
                                        st.undo.push(b);
                                        st.redo.clear();
                                    }
                                    *pos = npt;
                                    changed = true;
                                }
                            } else if obj_copper::move_to(pcb, st.sel, npt) {
                                if let Some(b) = before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                changed = true;
                            }
                        }
                    }
                    // A vertex drag also takes the secondary button (a Ctrl+press on macOS); it ends with the last button up.
                    if st.vert_drag.is_some() && (resp.dragged_by(PointerButton::Primary) || resp.dragged_by(PointerButton::Secondary)) {
                        if let Some(mw) = latest_w {
                            changed |= vertex_drag::step(pcb, st, guides::snap_cursor(pcb, mw, zoom));
                        }
                    }
                    if st.poly_drag.is_some() && (resp.dragged_by(PointerButton::Primary) || resp.dragged_by(PointerButton::Secondary)) {
                        if let Some(mw) = latest_w {
                            changed |= poly_edit::step(pcb, st, guides::snap_cursor(pcb, mw, zoom));
                        }
                    }
                    // The release of a vertex drag, a segment move or a group move: collinear tracks that now meet end to
                    // end are merged (`vertex_drag::merge_after_edit`).
                    let button_up = !ui.input(|i| i.pointer.any_down());
                    if button_up && st.vert_drag.as_ref().is_some_and(|vd| vd.pushed) {
                        changed |= vertex_drag::merge_after_edit(pcb, st);
                    }
                    if button_up {
                        // A corner of a stitching area moved: its vias are made again (the outline step is already undoable).
                        if let Some(pd) = st.poly_drag.as_ref().filter(|pd| pd.pushed) {
                            changed |= stitch_area::after_outline_edit(pcb, st, pd.sel);
                        }
                        st.vert_drag = None;
                        st.poly_drag = None;
                    }
                    if resp.drag_stopped() {
                        if st.seg_drag.as_ref().is_some_and(|sd| sd.pushed) || st.multi_drag.group.is_some_and(|(_, off)| off != [Nm::ZERO; 2]) {
                            changed |= vertex_drag::merge_after_edit(pcb, st);
                        }
                        st.drag = None;
                        st.room_handle = None;
                        st.seg_drag = None;
                        st.note_drag = None;
                        st.text_drag = None;
                        st.multi_drag.group = None;
                        if let Some(start) = st.multi_drag.band.take() {
                            if let Some(end) = latest_w {
                                // Left to right: the objects inside the window; right to left: those touching it.
                                let found = props_board::keep_on(
                                    &obj_kind::pick_mask(&st.sel_filter, &st.obj_vis),
                                    selection::objects_in_rect(pcb, start, end, end.x < start.x),
                                );
                                selection::select_band(st, found, shift);
                            }
                        }
                    }
                    // The release of a click on a polygon handle picks the vertex and selects nothing (`poly_vert`, set on press).
                    let picked_here = hover_w.is_some_and(|w| {
                        st.poly_vert
                            .is_some_and(|(s, k)| s == st.sel && poly_edit::handle_at(pcb, st.sel, w, handle_tol) == Some(k))
                    });
                    if !consumed && !picked_here && !picking && crate::ui_kit::is_click(resp.clicked(), resp.secondary_clicked(), net_mod) {
                        if let Some(w) = hover_w {
                            // A click at the spot of the last one picks the next object below (see `pick_in_cycle`).
                            let cands = candidates(pcb, st, w, tol);
                            let h = pick_in_cycle(st, w, tol, &cands, true);
                            let before = st.sel;
                            selection::click(st, h, shift);
                            // A click on a via of the stitching area that is already selected (or of one of its vias) selects
                            // that via alone; a double click on a via of an area opens the area's stitching dialog.
                            if !shift {
                                stitch_area::click_member(pcb, st, before, w, tol);
                            }
                            if resp.double_clicked() && !shift {
                                stitch_area::double_click(pcb, st, &cands, w, tol);
                            }
                            // A double click on a pad selects its component (the pad is the top pick at its spot).
                            if resp.double_clicked() && !shift {
                                if let Some(&PcbSel::Pad(i, _)) = cands.first() {
                                    selection::click(st, PcbSel::Fp(i), false);
                                    // The cycle stands on the component, so a press here now drags it.
                                    if let (Some(c), Some(k)) = (st.pick_cycle.as_mut(), cands.iter().position(|c| *c == PcbSel::Fp(i))) {
                                        c.k = k;
                                    }
                                }
                            }
                            highlight::click(pcb, st, w, tol, net_mod);
                        }
                        // A double-click on a graphic line takes the lines chained to it end to end (what Tab selects).
                        if resp.double_clicked() && !shift && matches!(st.sel, PcbSel::Line(_)) {
                            let list = select_connected::grow(pcb, &[st.sel], 1);
                            selection::set_tab_list(st, list, 1);
                        }
                    } else if !consumed && !picked_here && !picking && resp.secondary_clicked() {
                        // A right-click on an object that is not selected selects it first (the context menu acts on the selection).
                        if let Some(w) = hover_w {
                            let cands = candidates(pcb, st, w, tol);
                            let picked = pick_in_cycle(st, w, tol, &cands, false);
                            let h = keep_selected_component(st, picked);
                            if h != PcbSel::None && !selection::is_selected(st, h) {
                                selection::click(st, h, false);
                            }
                        }
                    }
                }
                PcbTool::Place(name) => {
                    if resp.clicked() {
                        if let Some(p) = hover_snap {
                            push_undo(pcb, st);
                            let comp = st.place_comp.clone().filter(|c| c.footprint.name == name);
                            match &comp {
                                Some(c) => {
                                    pcb.fp_defs.entry(name.to_string()).or_insert_with(|| c.footprint.clone());
                                }
                                None => pcb.ensure_def(name),
                            }
                            let prefix = pcb.fp_defs.get(name).map_or(String::new(), |d| d.prefix.clone());
                            let designator = next_designator(pcb.footprints.iter().map(|f| f.designator.as_str()), &prefix);
                            pcb.footprints.push(Footprint {
                                pad_connect: vec![],
                                pad_classes: vec![],
                                uid: 0,
                                footprint: name.into(),
                                designator,
                                comment: st.place_value.clone().unwrap_or_else(|| name.into()),
                                pos: pt_from_mm_f32([p.x, p.y]),
                                rot_deg: st.rot_deg,
                                bottom: st.layer == Layer::Bottom || st.layer == Layer::BottomOverlay,
                                component: comp.map(|c| c.name).unwrap_or_default(),
                                locked: false,
                                pad_nets: vec![],
                                sch_uid: 0,
                                designator_style: None,
                                designator_offset: None,
                                designator_rot: 0.0,
                                show_designator: None,
                                hide_comment: false,
                            });
                            st.sel = PcbSel::Fp(pcb.footprints.len() - 1);
                            changed = true;
                        }
                    }
                }
                PcbTool::Measure | PcbTool::MeasureAngle => {
                    if resp.clicked() {
                        if let Some(p) = hover_snap {
                            st.measure.click(measure::points_needed(st.tool), p);
                        }
                    }
                    if resp.secondary_clicked() {
                        st.set_tool(PcbTool::Select);
                    }
                }
                PcbTool::Via => {
                    if resp.clicked() {
                        if let Some(p) = hover_snap {
                            push_undo(pcb, st);
                            let mut new = props_via::place_default(pcb, pt_from_mm_f32([p.x, p.y]));
                            // A via dropped on copper with a net (track, pad, via, polygon) joins that net.
                            new.net = highlight::copper_net_at(pcb, p);
                            pcb.vias.push(new);
                            st.sel = PcbSel::Via(pcb.vias.len() - 1);
                            changed = true;
                        }
                    }
                }
                PcbTool::Text => {
                    if resp.clicked() {
                        if let Some(p) = hover_snap {
                            push_undo(pcb, st);
                            let layer = if st.layer == Layer::Bottom || st.layer == Layer::BottomOverlay {
                                Layer::BottomOverlay
                            } else {
                                Layer::TopOverlay
                            };
                            pcb.texts.push(placed_text(st, layer, pt_from_mm_f32([p.x, p.y])));
                            st.sel = PcbSel::Text(pcb.texts.len() - 1);
                            changed = true;
                        }
                    }
                }
                PcbTool::Route => {
                    if resp.clicked() {
                        if let (Some(p), Some(w)) = (hover_snap, hover_w) {
                            rt::click(pcb, st, p, w, tol, &mut changed);
                        }
                    }
                    if resp.secondary_clicked() {
                        finish_route(pcb, st, &mut changed);
                    }
                }
                PcbTool::DiffRoute => {
                    if resp.clicked() {
                        if let (Some(p), Some(w)) = (hover_snap, hover_w) {
                            diff_tool::click(pcb, st, p, w, tol, &mut changed);
                        }
                    }
                    if resp.secondary_clicked() {
                        diff_tool::end(st);
                    }
                }
                PcbTool::Tune | PcbTool::DiffTune => {
                    let pair = st.tool == PcbTool::DiffTune;
                    if resp.clicked() {
                        if let Some(w) = hover_w {
                            tune_tool::click(pcb, st, w, tol, pair, &mut changed);
                        }
                    }
                    if resp.secondary_clicked() {
                        tune_tool::clear(st);
                    }
                }
                PcbTool::Arc | PcbTool::Fill | PcbTool::Region => {
                    changed |= obj_copper::place_input(pcb, st, &resp, ui, hover_snap);
                }
                PcbTool::BoardShape => outline::board_shape_input(ui, pcb, st, &resp, hover_snap, &mut changed),
                PcbTool::Pour | PcbTool::PourCutout => changed |= obj_pour::place_input(pcb, st, &resp, ui, hover_snap),
                PcbTool::Hole => obj_hole::place_input(pcb, st, &resp, hover_snap, &mut changed),
                PcbTool::Line | PcbTool::KeepOut | PcbTool::Dimension | PcbTool::Room => obj_graphics::tool_click(pcb, st, &resp, hover_snap, &mut changed),
                PcbTool::Note | PcbTool::Shape(_) => obj_shapes::tool_click(pcb, st, &resp, hover_snap, &mut changed),
            }
        }
    }

    // Area > Pick of a grid zone takes the drag until it is released.
    if st.grid_pick.is_some() && !gl3d {
        changed |= grid_zones::pick_input(pcb, st, &resp, hover_snap);
    }

    // ---- online rule check (debounced, see drc_view) ----
    // The counter moves with this frame's edits before the caches and the online check read it.
    // Right-click menu of the Select tool (not while a tool or a pending origin takes the pointer).
    if st.tool == PcbTool::Select && !st.pending_origin && !gl3d && st.reposition.is_none() {
        let has_sel = !selection::selected(st).is_empty();
        // Copy Room Format needs a room of a sheet with other rooms from that sheet.
        let room_copy = match st.sel {
            PcbSel::Room(ri) if selection::selected(st).len() == 1 => pcb
                .rooms
                .get(ri)
                .is_some_and(|r| !r.sheet.is_empty() && pcb.rooms.iter().any(|o| o.sheet == r.sheet && o.name != r.name)),
            _ => false,
        };
        if !picking {
            resp.context_menu(|ui| {
                if let Some(c) = canvas_menu(ui, has_sel, room_copy) {
                    st.menu_cmd = Some(c);
                }
            });
        }
    }
    if changed {
        // The board follows the Board Shape layer (Mechanical 1) after every edit (see `outline::reconcile_shape`).
        st.edit_gen += 1;
        outline::reconcile_shape(pcb, st);
        ui.ctx().request_repaint();
    }
    // Held mouse buttons (a drag or a move in progress) hold the online check back: it runs once, after the release.
    let pointer_held = ui.input(|i| i.pointer.any_down());
    drc_view::online_tick(pcb, st, std::time::Instant::now(), pointer_held);
    if st.drc_pending {
        ui.ctx().request_repaint_after(drc_view::DRC_DEBOUNCE);
    }

    // ---- drawing ----
    if gl3d {
        draw3d::gl_paint(&painter, rect, pcb, st, &scene);
        crate::view3d::view_cube::paint(&painter, rect, &st.cam3d, cube);
    } else {
        if st.show_ratsnest && !st.view3d {
            st.rats.lines(pcb, st.edit_gen);
        }
        if st.view3d {
            draw_3d(&painter, &pv, pcb, st, rect);
        } else {
            st.motion.update(ui.ctx(), st.zoom, st.offset);
            st.planes.update(pcb, st.edit_gen);
            draw_2d(&painter, &pv, pcb, st, rect);
            if st.kind_shown(obj_kind::BoardKind::of(PcbSel::Via(0))) {
                stitch_area::draw_outlines(&painter, &pv, pcb);
                // A selected stitching area shows where its vias may not go, hatched.
                if let PcbSel::StitchArea(i) = st.sel {
                    stitch_area::draw_keepaway(&painter, &pv, pcb, &mut st.stitch_hatch, st.edit_gen, i);
                }
            }
        }
        let hl = if st.view3d { Color32::from_rgb(0x20, 0x60, 0xff) } else { Color32::WHITE };
        // Every selected object gets the highlight its kind always had.
        let view3d = st.view3d;
        // A selected object whose kind is hidden (View Configuration > Object Visibility) gets no highlight either.
        for s in selection::selected(st).into_iter().filter(|s| st.kind_shown(obj_kind::BoardKind::of(*s))) {
            selection::draw_highlight(&painter, &pv, pcb, s, hl, view3d);
        }
        if st.tool == PcbTool::Select && !view3d {
            poly_edit::draw_handles(&painter, &pv, pcb, st);
            vertex_drag::draw_handles(&painter, &pv, pcb, st);
        }
        // A lone selected note shows its eight resize handles; the pointer over one shows its resize cursor.
        if st.tool == PcbTool::Select && !view3d {
            let handle = match (&st.note_drag, hover_w) {
                (Some(nd), _) => Some(nd.handle),
                (None, Some(w)) => obj_shapes::note_handle_at(pcb, st, w, 6.0 / pv.z())
                    .or_else(|| obj_shapes::shape_handle_at(pcb, st, w, 6.0 / pv.z()))
                    .map(|(_, h)| h),
                _ => None,
            };
            let on_text_handle = st.text_drag.is_some()
                || hover_w.is_some_and(|w| {
                    selection::selected(st).len() == 1
                        && selection::lock_flag(pcb, st.sel) != Some(true)
                        && text_style::text_frame(pcb, st.sel).is_some_and(|(c, a, _)| crate::canvas::text_handle::hit(c, a, w, 6.0 / pv.z()))
                });
            if on_text_handle {
                ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::ResizeNwSe);
            } else if let Some(h) = handle {
                ui.ctx().set_cursor_icon(h.cursor());
            } else if let Some(h) = st.room_handle {
                // A room outline being resized keeps the resize cursor of its handle.
                ui.ctx().set_cursor_icon(room_move::handle_cursor(h));
            } else if let Some(vd) = st.vert_drag.as_ref() {
                // A vertex drag keeps the cursor of its handle (from the board as it was at the press).
                if let Some(c) = vertex_drag::handle_cursor(&vd.start, vd.grabbed) {
                    ui.ctx().set_cursor_icon(c);
                }
            } else if st.poly_drag.is_some() {
                ui.ctx().set_cursor_icon(CursorIcon::AllScroll);
            } else if st.drag.is_some() || st.seg_drag.is_some() || st.multi_drag.group.is_some() {
                // A drag of the selection keeps the move cursor.
                ui.ctx().set_cursor_icon(CursorIcon::Move);
            } else if let Some(w) = hover_w {
                let htol = 6.0 / pv.z();
                let single = selection::selected(st).len() == 1;
                // Handles: track and line ends, then the room and polygon handles of a lone selection, then the insert
                // cursor over a polygon edge (Ctrl or Cmd).
                let handle = vertex_drag::handle_in_selection(pcb, st, w, htol)
                    .and_then(|v| vertex_drag::handle_cursor(pcb, v))
                    .or_else(|| {
                        if single {
                            room_move::handle_at(pcb, st.sel, w, htol).map(room_move::handle_cursor)
                        } else {
                            None
                        }
                    })
                    .or_else(|| (single && poly_edit::handle_at(pcb, st.sel, w, htol).is_some()).then_some(CursorIcon::AllScroll))
                    .or_else(|| {
                        let insert = ui.input(|i| crate::ui_kit::net_modifier(i.modifiers.command, i.modifiers.ctrl));
                        (single && insert && poly_edit::edge_at(pcb, st.sel, w, 4.0 / pv.z()).is_some()).then_some(CursorIcon::Crosshair)
                    });
                // The body of a selected object (not behind a handle) shows the move cursor, as a press there drags it.
                let body = handle.is_none() && over_selected_body(pcb, st, w, tol);
                if let Some(c) = crate::canvas::hover_cursor::hover_cursor(handle, body) {
                    ui.ctx().set_cursor_icon(c);
                }
            }
            if let PcbSel::Note(i) = st.sel {
                if let (true, Some(n)) = (selection::selected(st).len() == 1 && !selection::is_locked(pcb, st.sel), pcb.notes.get(i)) {
                    let pts = note_resize::handles(obj_shapes::note_rect(n)).map(|(h, q)| (h, pv.s(q)));
                    note_resize::paint(&painter, &pts, hl);
                }
            }
            // A lone selected rectangle shows the same eight handles.
            if let Some(pts) = obj_shapes::shape_handles(pcb, st) {
                let pts: Vec<_> = pts.into_iter().map(|(h, q)| (h, pv.s(q))).collect();
                note_resize::paint(&painter, &pts, hl);
            }
        }
        selection::draw_band(&painter, &pv, st, latest_w);
        if st.tool == PcbTool::Route && !st.route.is_empty() {
            let pre = rt::preview(pcb, st, hover_w, hover_snap, tol);
            draw2d::draw_route(&painter, &pv, st, &pre);
        }
        if st.tool == PcbTool::DiffRoute {
            diff_tool::draw_preview(&painter, &pv, pcb, st, hover_snap);
        }
        if matches!(st.tool, PcbTool::Tune | PcbTool::DiffTune) {
            tune_tool::draw_preview(&painter, &pv, pcb, st, hover_w, st.tool == PcbTool::DiffTune);
        }
        ref_pick::draw(&painter, &pv, rect, pcb, st, hover_w, st.zoom);
        obj_copper::draw_preview(&painter, &pv, st, hover_snap);
        obj_pour::draw_preview(&painter, &pv, st, hover_snap);
        stitch_area::draw_preview(&painter, &pv, st, hover_snap);
        obj_graphics::preview(&painter, &pv, pcb, st, hover_snap);
        obj_shapes::preview(&painter, &pv, st, hover_snap);
        if st.grid_pick.is_some() {
            grid_zones::draw_pick(&painter, &pv, st, hover_snap);
        }
        reposition::draw_status(&painter, rect, st);
        let measuring = matches!(st.tool, PcbTool::Measure | PcbTool::MeasureAngle) || !st.measure.pts.is_empty();
        if measuring && !st.view3d {
            let mc = Color32::WHITE;
            measure::draw(&painter, &|q| pv.s(q), st.tool, &st.measure, hover_snap, &|v| fmt_mm(v, st.units_mm), mc);
            measure::hud(&painter, rect, st.tool, &st.measure, hover_snap, &|v| fmt_mm(v, st.units_mm));
        }
        if st.tool == PcbTool::BoardShape {
            let col = if st.view3d { Color32::from_rgb(0x20, 0x60, 0xff) } else { Color32::WHITE };
            outline::draw_preview(&painter, &pv, st, hover_snap, rect, col);
        }
        if let (PcbTool::Place(name), Some(p)) = (st.tool, hover_snap) {
            let def = pcb.fp_defs.get(name).cloned().or_else(|| builtin_footprint(name));
            if let Some(def) = def {
                let f = Footprint {
                    pad_connect: vec![],
                    pad_classes: vec![],
                    uid: 0,
                    footprint: name.into(),
                    designator: String::new(),
                    comment: String::new(),
                    pos: pt_from_mm_f32([p.x, p.y]),
                    rot_deg: st.rot_deg,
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
                };
                let ghost = Color32::from_rgb(0x60, 0xb0, 0xff);
                for pad in &def.pads {
                    draw_pad(&painter, &pv, &f, pad, ghost.gamma_multiply(0.5), ghost);
                }
                draw_overlay(&painter, &pv, &f, &def, ghost, false);
            }
        }
        if st.tool != PcbTool::Select || st.stitch_draw.is_some() {
            if let Some(p) = hover_snap {
                let s = pv.s(p);
                let cs = Stroke::new(1.0_f32, if st.view3d { Color32::DARK_GRAY } else { Color32::WHITE });
                painter.line_segment([pos2(rect.min.x, s.y), pos2(rect.max.x, s.y)], cs);
                painter.line_segment([pos2(s.x, rect.min.y), pos2(s.x, rect.max.y)], cs);
            }
        }
    }

    // ---- info boxes (coordinates + grid, view, layers), bottom-left of the canvas ----
    if hud::ui(ui, rect, pcb, st) {
        // A change made in the info boxes: counted here, and drawn again so the caches and the check follow.
        changed = true;
        st.edit_gen += 1;
        ui.ctx().request_repaint();
    }
    changed
}

#[cfg(test)]
mod placement_turn_tests {
    use super::*;

    #[test]
    fn space_turns_the_string_being_placed_counter_clockwise() {
        let mut st = PcbState::new();
        st.set_tool(PcbTool::Text);
        turn_placement(&mut st);
        let t = placed_text(&st, Layer::TopOverlay, [Nm::ZERO; 2]);
        assert_eq!(t.rot_deg, 270.0, "a quarter turn counter-clockwise on the unflipped screen");
        turn_placement(&mut st);
        assert_eq!(placed_text(&st, Layer::TopOverlay, [Nm::ZERO; 2]).rot_deg, 180.0);
    }

    #[test]
    fn switching_the_tool_starts_the_next_object_unturned() {
        let mut st = PcbState::new();
        st.set_tool(PcbTool::Fill);
        turn_placement(&mut st);
        st.set_tool(PcbTool::Text);
        assert_eq!(placed_text(&st, Layer::TopOverlay, [Nm::ZERO; 2]).rot_deg, 0.0);
    }
}
