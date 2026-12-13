//! Schematic sheet editor: state, the editor view with its tool bar, and the sheet tool types.
pub use crate::sheet_geom::paper_rect;
#[cfg(test)]
pub use crate::sheet_geom::UNIT_MM;

pub mod annotate;
pub use crate::sheet_geom::multipart;
pub use crate::sheet_geom::port_io;
pub mod inline_name;
pub mod part_text;
pub mod preview;
pub mod replace;
pub mod selection;
pub use crate::sheet_geom::sheet_links;
pub mod obj_kind;
pub mod props_multi;
pub mod sym_icon;
pub mod title_block;
pub mod wire_edit;
pub(crate) use crate::sheet_geom::connect;
pub(crate) mod draw;
mod edit;
pub mod highlight;
pub mod select_connected;
pub(crate) use crate::sheet_geom::geom;
pub use crate::sheet_geom::Sel;
pub mod flag;
mod hud;
pub use hud::GRIDS;
mod obj_bus;
pub(crate) mod obj_directive;
mod obj_graphic;
pub(crate) use obj_graphic::{draw_picture, pick_picture, picture_box, Picture};
mod obj_ops;
pub(crate) use obj_ops::ell_angle;
#[cfg(test)]
mod anchor_tests;
#[cfg(test)]
mod directive_tests;
#[cfg(test)]
mod draw_line_tests;
#[cfg(test)]
mod mirror_tests;
#[cfg(test)]
mod netlist_directive_tests;
mod obj_point;
mod obj_props;
mod obj_sheet;
mod panels;
pub mod props_conn;
mod props_doc;
pub mod props_graphic;
pub mod props_hier;
pub mod props_net_dir;
pub mod props_part;
pub mod props_part_pins;
pub mod props_part_variant;
pub mod props_wire;
#[cfg(test)]
mod rotate_tests;
mod rules;
#[cfg(test)]
mod test_point_tests;
#[cfg(test)]
mod text_handle_tests;
pub mod text_style;

use self::geom::label_rect;
pub use edit::{
    annotate, delete_selected, duplicate_selected, increment_part_number, next_designator, other_designators, push_undo, redo, reset_designators,
    rotate_selected, sync_other_designators, undo, zoom_by, zoom_selected,
};
pub use geom::{fit_rect, fit_rect_inset, p2, pins_world, quarter_turns, rot_deg_v, seg_dist, snap_to};
pub use panels::properties_ui;
pub use rules::check;

use self::connect::{hotspot, is_connection_point, junctions, refresh_auto_junctions};
use self::draw::{draw_frame, draw_part_pass, draw_symbol, draw_symbol_flipped, on_screen, pts_seen, wtext, Ink, Pass, SchColors};
use self::edit::next_part_designator;
use self::obj_bounds::content_bbox;
#[cfg(test)]
mod geom_tests;
#[cfg(test)]
mod multipart_link_tests;
mod obj_bounds;
use self::geom_hit::hits;
pub(crate) mod geom_hit;
use crate::canvas::note_resize;
use crate::model::*;
use crate::ui_kit;
use crate::util::pick::PickCycle;
use eframe::egui::{pos2, vec2, Align2, Color32, FontId, Key, Painter, PointerButton, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2};

/// Fingerprint of the wires' points: changes when any wire changes (cache key of `cached_junctions`).
pub(super) fn wires_key(sheet: &Sheet) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for w in &sheet.wires {
        w.points.len().hash(&mut h);
        for q in &w.points {
            q[0].to_bits().hash(&mut h);
            q[1].to_bits().hash(&mut h);
        }
    }
    h.finish()
}

/// Junction points of the wires. Finding them is quadratic in the wires, so they are kept until the
/// wires change (`wires_key`), not searched again on every frame.
/// Edit > Move > Mirror X / Y: mirrors the selection about its centre. True when the sheet changed.
pub fn mirror_selected(sheet: &mut Sheet, st: &mut SheetState, axis: MirrorAxis) -> bool {
    selection::mirror_selection(sheet, st, axis)
}

/// X or Y pressed on the sheet: mirrors the selection (Select tool, no drag in progress), or the piece in hand while a
/// part or a directive is placed (its mirror flags and turn). True when the sheet changed.
fn mirror_key(sheet: &mut Sheet, st: &mut SheetState, axis: MirrorAxis) -> bool {
    match st.tool {
        Tool::Place(_) => {
            st.rot = selection::turned_rot(st.rot, 0, Some(axis), false, true);
            match axis {
                MirrorAxis::X => st.mirror_x = !st.mirror_x,
                MirrorAxis::Y => st.mirror_y = !st.mirror_y,
            }
            false
        }
        Tool::Obj(ObjTool::Port | ObjTool::OffSheet | ObjTool::ParamSet | ObjTool::DiffPairMark) => {
            st.rot = selection::turned_rot(st.rot, 0, Some(axis), true, false);
            false
        }
        Tool::Select if st.drag.is_none() => selection::mirror_selection(sheet, st, axis),
        // During a drag of objects the mirror goes into the drag's start, about the grab point (a segment does not mirror).
        Tool::Select if selection::single_segment(sheet, st).is_none() => match st.drag.as_mut() {
            Some(d) => wire_edit::drag_mirror(sheet, d, &mut st.undo, &mut st.redo, axis),
            None => false,
        },
        _ => false,
    }
}

fn cached_junctions(st: &mut SheetState, sheet: &Sheet) -> Vec<Pos2> {
    let key = wires_key(sheet);
    if st.junction_cache.as_ref().is_none_or(|c| c.0 != key) {
        st.junction_cache = Some((key, junctions(sheet)));
    }
    st.junction_cache.as_ref().map(|c| c.1.clone()).unwrap_or_default()
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn wire(points: &[[f32; 2]]) -> Wire {
        Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: points.to_vec(),
        }
    }

    #[test]
    fn wires_key_changes_with_any_wire_point_only() {
        let mut s = Sheet {
            wires: vec![wire(&[[0.0, 0.0], [10.0, 0.0]])],
            ..Sheet::default()
        };
        let k = wires_key(&s);
        assert_eq!(k, wires_key(&s.clone()));
        s.wires[0].points[1][0] = 11.0;
        assert_ne!(k, wires_key(&s));
        let k2 = wires_key(&s);
        s.wires.push(wire(&[[0.0, 0.0], [0.0, 5.0]]));
        assert_ne!(k2, wires_key(&s));
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;

    #[test]
    fn the_default_snap_distance_is_the_old_hotspot_reach_in_mm_and_inches() {
        // 4 sheet units: 1.016 mm, 0.04 in (0.4 U at the standard U, which is no longer shown).
        let d = SheetTemplate::default().snap_distance;
        assert_eq!(d, 4.0);
        let u = DEFAULT_UNIT_MM;
        assert!((LenUnit::Mm.to_shown(d, u) - 1.016).abs() < 1e-4);
        assert!((LenUnit::Inch.to_shown(d, u) - 0.04).abs() < 1e-5);
    }

    #[test]
    fn a_length_round_trips_through_every_unit() {
        for unit in [LenUnit::Mm, LenUnit::Inch] {
            for u_mm in [2.54_f32, 1.27, 5.08] {
                let v = unit.to_sub(unit.to_shown(37.0, u_mm), u_mm);
                assert!((v - 37.0).abs() < 1e-3, "{unit:?} at {u_mm} mm: {v}");
            }
        }
    }

    #[test]
    fn the_length_unit_is_millimetres_or_inches_and_never_u() {
        assert_eq!(LenUnit::of(true), LenUnit::Mm);
        assert_eq!(LenUnit::of(false), LenUnit::Inch, "the inch setting is the other choice, not U");
        assert_eq!(LenUnit::Mm.fmt(10.0, DEFAULT_UNIT_MM), "2.54 mm");
        assert_eq!(LenUnit::Inch.fmt(10.0, DEFAULT_UNIT_MM), "0.1 in");
        assert_eq!(fmt_units(10.0, false, DEFAULT_UNIT_MM), "0.1 in");
        assert_eq!(fmt_units(25.0, true, DEFAULT_UNIT_MM), "6.35 mm");
        assert_eq!(shown_suffix(true), " mm");
        assert_eq!(shown_suffix(false), " in");
    }

    #[test]
    fn a_length_in_inches_is_the_length_in_mm_over_25_4() {
        // 100 sheet units at the standard U (2.54 mm per U, 10 sheet units per U) is 25.4 mm, one inch.
        let shown = shown_of(100.0, false, DEFAULT_UNIT_MM);
        assert!((shown - 1.0).abs() < 1e-5, "{shown}");
        assert!((shown_of(100.0, true, DEFAULT_UNIT_MM) - 25.4).abs() < 1e-4);
        assert!((sub_of_shown(1.0, false, DEFAULT_UNIT_MM) - 100.0).abs() < 1e-4);
        assert!((LenUnit::Inch.mm_to_shown(25.4) - 1.0).abs() < 1e-6);
        assert!((LenUnit::Inch.shown_to_mm(1.0) - 25.4).abs() < 1e-6);
    }

    #[test]
    fn a_custom_paper_size_is_the_sheets_paper_in_mm() {
        let mut s = Sheet::default();
        assert_eq!(s.paper_size_mm(), (297.0, 210.0), "the standard paper");
        s.custom_size = Some([250.0, 120.0]);
        assert_eq!(s.paper_size_mm(), (297.0, 210.0), "a size kept but not in Custom mode is not used");
        s.page_mode = PageMode::Custom;
        assert_eq!(s.paper_size_mm(), (250.0, 120.0));
        assert_eq!(paper_rect(&s, 1.0).width(), 250.0 / UNIT_MM, "the sheet's paper is the custom size");
    }

    #[test]
    fn the_sheet_state_reads_the_page_values_and_the_block_wins_when_there_is_one() {
        let mut st = SheetState::new();
        st.page_tpl = SheetTemplate {
            unit_mm: 1.27,
            snap_distance: 6.0,
            font: "Mono".into(),
            ..SheetTemplate::default()
        };
        assert_eq!(st.unit_mm(), 1.27, "no block: the page's U");
        assert_eq!(st.snap_distance(), 6.0);
        assert_eq!(st.font(), "Mono");
        assert!(
            (st.k() - 2.0).abs() < 1e-6,
            "a U of half the standard one doubles the sheet units across the paper"
        );
        st.title_block = Some(title_block::TbSource::of_template(
            SheetTemplate {
                unit_mm: 2.54,
                snap_distance: 2.0,
                ..SheetTemplate::default()
            },
            Default::default(),
            Default::default(),
        ));
        assert_eq!(st.unit_mm(), 2.54, "the block's own template is in use");
        assert_eq!(st.snap_distance(), 2.0);
        assert_eq!(st.k(), 1.0);
    }
}

/// A length in sheet units as the schematic shows it: millimetres or inches (`mm` is the display unit, the
/// app's `sheet_inch` setting inverted). `unit_mm` is the sheet's U, which is never shown.
pub fn shown_of(v: f32, mm: bool, unit_mm: f32) -> f32 {
    LenUnit::of(mm).to_shown(v, unit_mm)
}

/// The inverse of `shown_of`: a shown value back in sheet units.
pub fn sub_of_shown(s: f32, mm: bool, unit_mm: f32) -> f32 {
    LenUnit::of(mm).to_sub(s, unit_mm)
}

/// The unit name after a shown value.
pub fn shown_suffix(mm: bool) -> &'static str {
    LenUnit::of(mm).suffix()
}

/// Step of a drag on a shown value: a tenth of a sheet unit in the display unit.
pub fn shown_speed(mm: bool, unit_mm: f32) -> f64 {
    LenUnit::of(mm).speed(unit_mm) * 10.0
}

/// A length in sheet units as text: "2.54mm" or "0.1000in".
/// A length in sheet units shown in the schematic's unit (mm or inch); the measure overlay formats with it.
pub fn sheet_units_label(u: f32, mm: bool, unit_mm: f32) -> String {
    fmt_units(u, mm, unit_mm)
}

pub fn fmt_units(u: f32, mm: bool, unit_mm: f32) -> String {
    LenUnit::of(mm).fmt(u, unit_mm)
}

/// The display unit of the schematic lengths: millimetres or inches. Sheet units (10 mil) and the U
/// of the sheet are internal; nothing is shown in U.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LenUnit {
    Mm,
    Inch,
}

impl LenUnit {
    /// The unit for the app's flag: millimetres when `mm`, else inches.
    pub fn of(mm: bool) -> LenUnit {
        if mm {
            LenUnit::Mm
        } else {
            LenUnit::Inch
        }
    }

    /// The unit name after a value with a space (" mm", " in").
    pub fn suffix(self) -> &'static str {
        match self {
            LenUnit::Mm => " mm",
            LenUnit::Inch => " in",
        }
    }

    /// A length in sheet units shown in this unit (`unit_mm` is the sheet's U).
    pub fn to_shown(self, sub: f32, unit_mm: f32) -> f32 {
        self.mm_to_shown(sub * sub_mm(unit_mm))
    }

    /// The inverse of `to_shown`.
    pub fn to_sub(self, v: f32, unit_mm: f32) -> f32 {
        self.shown_to_mm(v) / sub_mm(unit_mm)
    }

    /// A template's geometry (margin, block size: drawn on paper at `TPL_SUB_MM` per unit) shown in this unit.
    pub fn tpl_to_shown(self, v: f32) -> f32 {
        self.mm_to_shown(v * crate::model::TPL_SUB_MM)
    }

    /// The inverse of `tpl_to_shown`.
    pub fn tpl_from_shown(self, v: f32) -> f32 {
        self.shown_to_mm(v) / crate::model::TPL_SUB_MM
    }

    /// Step of a drag on a template length shown in this unit (0.1 mm or 0.005 in).
    pub fn tpl_speed(self) -> f64 {
        match self {
            LenUnit::Mm => 0.1,
            LenUnit::Inch => 0.005,
        }
    }

    /// A length in millimetres shown in this unit.
    pub fn mm_to_shown(self, mm: f32) -> f32 {
        match self {
            LenUnit::Mm => mm,
            LenUnit::Inch => mm / 25.4,
        }
    }

    /// The inverse of `from_mm`: a shown length in millimetres.
    pub fn shown_to_mm(self, v: f32) -> f32 {
        match self {
            LenUnit::Mm => v,
            LenUnit::Inch => v * 25.4,
        }
    }

    /// Step of a drag on a value shown in this unit (one hundredth of a sheet unit's worth of the unit).
    pub fn speed(self, unit_mm: f32) -> f64 {
        match self {
            LenUnit::Mm => (sub_mm(unit_mm) * 0.01) as f64,
            LenUnit::Inch => (sub_mm(unit_mm) * 0.01 / 25.4) as f64,
        }
    }

    /// A length in sheet units as text in the shared length format: "2.54 mm" or "0.1 in".
    pub fn fmt(self, sub: f32, unit_mm: f32) -> String {
        let mm = sub_mm(unit_mm) as f64 * sub as f64;
        match self {
            LenUnit::Mm => crate::units::len_label(mm, true),
            LenUnit::Inch => crate::units::len_label_inch(mm),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Wire,
    Label,
    Measure,
    /// Places a part of the symbol with this name (one of `SYMBOL_NAMES`).
    Place(&'static str),
    /// Places a schematic object (junction, port, bus, drawing, ...). Not in the tool bar; reached
    /// from the Place menu.
    Obj(ObjTool),
}

/// The object tools of the Place menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)] // off-bar tools (MCP and old habits); their placement code stays
pub enum ObjTool {
    NoErc,
    /// Parameter Set directive (net class flag); its tool icon is `CI::Directive`.
    ParamSet,
    /// Differential Pair directive (one mark per side of a pair); its tool icon is `CI::Directive`.
    DiffPairMark,
    Port,
    OffSheet,
    Bus,
    BusEntry,
    SheetSymbol,
    SheetEntry,
    Text,
    Note,
    Line,
    Rect,
    Polygon,
    Ellipse,
    Arc,
    FullCircle,
    EllArc,
    // Off the bar: the rectangle's corner radius makes it round (Properties). Kept for old habits and the MCP.
    RoundRect,
    Bezier,
    Picture,
}

impl Tool {
    pub fn name(self) -> String {
        match self {
            Tool::Select => "Select / Move".into(),
            Tool::Wire => "Place Wire".into(),
            Tool::Label => "Place Net Label".into(),
            Tool::Measure => "Measure Distance".into(),
            Tool::Place(k) => format!("Place {k}"),
            Tool::Obj(k) => k.name().into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit {
    None,
    Content,
    Paper,
}

pub struct Drag {
    grab: Vec2,
    before: Option<Sheet>,
    /// The sheet as it was when the drag began: every step is rebuilt from it (`wire_edit::drag_result`).
    start: Sheet,
    set: Vec<Sel>,
    origin: Pos2,
    /// Last applied (total delta, detached).
    last: Option<(Vec2, bool)>,
}

/// A note box being resized by one of its handles (`note_resize`): the note, the handle, the box at the start of the
/// drag and the sheet before it (the undo step, taken by the first move).
pub struct NoteDrag {
    pub idx: usize,
    pub handle: note_resize::Handle,
    pub start: eframe::egui::Rect,
    pub before: Option<Sheet>,
}

/// A sheet symbol resized by one of its handles (`obj_sheet::resize_symbol`): its index, the handle, and the sheet as
/// it was at the press. Every step is rebuilt from `start` (`wire_edit::resize_symbol_result`); `pushed` says the undo
/// step (`start`) was taken by the first real move.
pub struct SymbolResize {
    pub idx: usize,
    pub handle: note_resize::Handle,
    pub start: Sheet,
    pub pushed: bool,
}

/// A vertex of a selected wire dragged by its handle: the wire, the point index, and the sheet as it was at the press.
/// `partners` are the other selected wires' vertices that stretch with it (`wire_edit::stretch_partners`, empty for one
/// wire). Every step is rebuilt from `start` (`wire_edit::stretch_result`); `pushed` says the undo step was taken by
/// the first real move.
pub struct VertexDrag {
    pub wi: usize,
    pub k: usize,
    pub partners: Vec<(usize, usize)>,
    pub start: Sheet,
    pub pushed: bool,
    /// `wi` is a drawn line or polygon (`Sheet::drawings`), not a wire: only the vertex moves.
    pub drawing: bool,
}

/// A flag (port or sheet entry) whose length is dragged by its handle (`flag::drag_length`): the target, and the sheet
/// as it was at the press. `pushed` says the undo step (`start`) was taken by the first real change.
pub struct LenDrag {
    pub target: flag::LenTarget,
    pub start: Sheet,
    pub pushed: bool,
}

/// A sheet entry dragged along the border of its sheet symbol (`wire_edit::move_entry_result`): the symbol, the entry
/// and the sheet as it was at the press. `pushed` says the undo step (`start`) was taken by the first real move.
pub struct EntryDrag {
    pub si: usize,
    pub ei: usize,
    pub start: Sheet,
    pub pushed: bool,
}

/// The length handle of the lone selected port (its far end) or sheet entry (its inner end), if any.
fn len_handles(sheet: &Sheet, st: &SheetState) -> Vec<(flag::LenTarget, Pos2)> {
    if !st.multi.is_empty() {
        return vec![];
    }
    match st.sel {
        // A port has a handle at each end: the far one sets the width, the connection end moves the point.
        Sel::Port(i) => match sheet.ports.get(i) {
            Some(p) => {
                let [near, _] = obj_point::port_ends(p);
                vec![(flag::LenTarget::Port(i), obj_point::port_far_end(p)), (flag::LenTarget::PortNear(i), p2(near))]
            }
            None => vec![],
        },
        Sel::SheetEntry(si, ei) => {
            let Some(s) = sheet.sheet_symbols.get(si) else { return vec![] };
            let Some(e) = s.entries.get(ei) else { return vec![] };
            vec![(flag::LenTarget::Entry(si, ei), obj_sheet::entry_inner_end(s, e))]
        }
        _ => vec![],
    }
}

/// The length of the flag a handle drags, as the sheet has it now.
fn len_of(sheet: &Sheet, t: flag::LenTarget) -> Option<f32> {
    match t {
        flag::LenTarget::Port(i) | flag::LenTarget::PortNear(i) => sheet.ports.get(i).map(|p| p.width),
        flag::LenTarget::Entry(si, ei) => sheet.sheet_symbols.get(si)?.entries.get(ei)?.len,
    }
}

/// The handle of the lone selected sheet symbol under the sheet point `w` (within `tol`).
fn sym_selected_handle(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> Option<note_resize::Handle> {
    let Sel::SheetSymbol(i) = st.sel else { return None };
    if !st.multi.is_empty() {
        return None;
    }
    obj_sheet::sym_handle_at(sheet.sheet_symbols.get(i)?, w, tol)
}

pub struct SheetState {
    pub offset: Vec2,
    /// Footprints of the selected part, in its list order (None: not in any library). Set by the app before the
    /// Properties are drawn; the Footprint section previews the one picked.
    pub fp_defs: Vec<Option<crate::model::FootprintDef>>,
    /// Footprint names of the selected part (the first one of a multi-selection), default first. Set by the app
    /// before the Properties are drawn (see `props_part::footprint_names`).
    pub fp_names: Vec<String>,
    /// The library folder the 3D models of the previews are read from. Set by the app.
    pub lib_dir: Option<std::path::PathBuf>,
    /// Purchase links of the selected part's component (its project library copy). Set by the app.
    pub comp_links: Vec<crate::library::Link>,
    /// Where the selected part's component comes from (its library): set by the app before the Properties are drawn.
    pub part_source: replace::LibSource,
    /// Links edited in the Properties this frame; the app writes them to the project copy and clears it.
    pub links_edit: Option<Vec<crate::library::Link>>,
    /// Library status row of the selected part (set by the app before the Properties are drawn).
    pub lib_row: Option<crate::project::libsync::LibRow>,
    /// Set by the Properties when the status row's Update button is clicked (the app takes it).
    pub lib_update: bool,
    pub zoom: f32,
    pub fit: Fit,
    pub tool: Tool,
    pub sel: Sel,
    pub rot: u8,
    /// The mirror of a part being placed (X and Y keys), on its own frame, as `Part::mirror_x` / `mirror_y`.
    pub mirror_x: bool,
    pub mirror_y: bool,
    /// The Space toggle of the orthogonal corner: false runs x first, true y first (wires and buses).
    pub corner_flip: bool,
    /// The corner mode of the Line tool (`draw_cmds::next_line_corners`, Shift+Space): any angle, 90 or 45 degrees.
    pub line_corners: crate::route::CornerStyle,
    pub wire: Vec<Pos2>,
    pub drag: Option<Drag>,
    /// A note resized by its handle (`note_resize`); `drag` is None meanwhile.
    pub note_drag: Option<NoteDrag>,
    /// A text, net label or part text sized by its corner handle (`text_handle`).
    pub text_drag: Option<crate::canvas::text_handle::TextResize<Sheet>>,
    /// A picture resized by its handle (`obj_graphic::PicDrag`); `drag` is None meanwhile.
    pub pic_drag: Option<obj_graphic::PicDrag>,
    /// A sheet symbol resized by its handle; `drag` is None meanwhile.
    pub sym_resize: Option<SymbolResize>,
    /// A wire vertex moved by its handle (`VertexDrag`); None meanwhile.
    pub vert_drag: Option<VertexDrag>,
    /// A port's or sheet entry's flag lengthened or shortened by its handle.
    pub len_drag: Option<LenDrag>,
    /// A sheet entry dragged along the border of its sheet symbol; `drag` is None meanwhile.
    pub entry_drag: Option<EntryDrag>,
    /// Zoom/pan motion: coarse text while it moves (`crate::lod`).
    pub motion: crate::lod::Motion,
    pub undo: Vec<Sheet>,
    pub redo: Vec<Sheet>,
    pub cursor: Option<Pos2>,
    /// Lengths are shown in millimetres (false: inches). Set by the app before drawing from its `sheet_inch`
    /// setting, and handed back after the HUD box's unit tile is clicked.
    pub units_mm: bool,
    pub last_rect: Rect,
    /// The template scale `k()` the view was last drawn with (0 = not drawn yet). When the sheet's U changes,
    /// the zoom is scaled by the ratio so the paper keeps its size on screen and the parts and the grid
    /// grow or shrink with the U.
    pub last_k: f32,
    pub prop_editing: bool,
    pub filter: [bool; 12],
    /// View Configuration > Object Visibility, one per `obj_kind::SheetKind` (the selection filter's kinds).
    pub vis: [bool; obj_kind::KINDS],
    /// The stack under the last click (see `pick_sel`): each further click at the same spot picks the next object below.
    pub pick_cycle: Option<PickCycle<Sel>>,
    /// Status line set by the editor (the "k of n" of a pick); the app shows it.
    pub notice: Option<String>,
    pub sections: [bool; 4],
    /// The points of the Measure tool (sheet units), shown on the canvas until the next click or Esc.
    pub measure: crate::pcb::measure::MeasureState,
    /// Value given to parts placed from the Components panel.
    pub place_value: Option<String>,
    /// The power port being placed takes no drawn net name (a preset with Show Net Name off).
    pub place_hide_net_name: bool,
    /// Library component chosen in the Components panel; its symbol and parameters go on the next part.
    pub place_comp: Option<PlaceComp>,
    /// The picture the Graphic tool places (chosen by the first click with the tool; kept until the tool stops).
    pub picture: Option<obj_graphic::Picture>,
    /// Net shown highlighted (name); its wires, labels and pins are drawn in `highlight::HL`.
    pub highlight_net: Option<String>,
    /// Pins of the highlighted net on this sheet (from the netlist; set by the app).
    pub highlight_pins: Vec<[f32; 2]>,
    /// Tab presses made on the current selection (see `select_connected`), and the selection they made.
    pub tab_stage: u8,
    pub tab_list: Vec<Sel>,
    /// Ctrl+click target to resolve to a net name by the app (see `highlight::click`).
    pub pick: Option<Pos2>,
    /// The whole selection when it has two or more objects (`sel` is the primary one of them).
    pub multi: Vec<Sel>,
    /// Rectangle selection in progress.
    pub rubber: Option<selection::Rubber>,
    /// Junction points of the wires, with the `wires_key` they were found for (see `cached_junctions`).
    pub junction_cache: Option<(u64, Vec<Pos2>)>,
    /// Segment of the selected wire (`sel` is `Sel::Wire`): point `k` to point `k + 1`. None selects
    /// the whole wire. Kept valid by `selection::sync`.
    pub wire_seg: Option<usize>,
    /// The project's sheet template with this sheet's values; None = the built-in block.
    pub title_block: Option<title_block::TbSource>,
    /// The page settings of the sheet (its template with its overrides, `title_block::page_template`), set by the
    /// app. Used when `title_block` is None (a project without a template, or a template-less sheet).
    pub page_tpl: SheetTemplate,
    /// The project's template itself (`title_block::template_of`): what a sheet's overrides are compared with
    /// in the Document Options. The built-in default when the project has none.
    pub tpl_base: SheetTemplate,
    /// The sheet templates the Page Options can pick, set by the app before drawing (project documents and
    /// the library's items; see `TemplateChoice`).
    pub template_choices: Vec<TemplateChoice>,
    /// Name of the template the sheet draws its block from (its own or the project's), for the Page Options.
    pub template_current: Option<String>,
    /// A library template picked in the Page Options that the project does not have yet: the app copies it
    /// into the project and makes it the sheet's template.
    pub template_import: Option<String>,
    /// Project nets and this sheet's ERC violations at the last validation (None = not validated yet). Set by the app.
    pub checks: Option<(usize, usize)>,
    /// The Browse button of the Sheet Information: the app validates the project and opens the Messages pane.
    pub browse_messages: bool,
    /// Name of the project's active variant (None = "[No Variations]"); set by the app before drawing.
    pub variant_name: Option<String>,
    /// The schematic documents of the project (ports and sheet symbols), set by the app before drawing. Feeds
    /// the child choice of a sheet symbol and the entries taken from a child's ports (`sheet_links`).
    pub project_sheets: Vec<sheet_links::SheetDoc>,
    /// Name of the document this sheet is (set by the app before drawing).
    pub doc_name: String,
    /// Designators of the non-power parts on the other schematics of the project (set by the app before drawing,
    /// see `edit::sync_other_designators`). New parts are numbered after them too.
    pub other_designators: Vec<String>,
    /// A component sheet just drawn (its index): the app opens the Component Sheet window to choose its document.
    pub pick_child: Option<usize>,
    /// Document a double-click on a sheet symbol asks to open (the app opens it after the frame).
    pub open_child: Option<String>,
    /// Index of a sheet symbol whose entries Properties asked to synchronize (the app does it after the frame).
    pub sync_request: Option<usize>,
    /// Per sheet symbol (by designator): the child it was last synchronized with and that child's port
    /// signature (`sheet_links::ports_signature`). The entries follow the child again when this changes.
    /// A Type chosen in Properties while a variant is active: (variant, designator, override or None for
    /// the base Type). The app writes it into the project (see `dock.rs`).
    pub variant_req: Option<(String, String, Option<crate::model::PartType>)>,
    /// The active variant's name and the designators not fitted in it (set by the app each frame; Properties > Variant).
    pub variant_not_fitted: Option<(String, Vec<String>)>,
    /// A Fitted / Not Fitted choice made in Properties: (variant, designators, fitted). The app writes it into the project.
    pub variant_fit_req: Option<(String, Vec<String>, bool)>,
    /// A Components pane filter asked for by Properties (Design Item ID > Choose...): the symbol name. The app reads it.
    pub components_req: Option<String>,
    /// A library component asked for by Properties (Edit in Library): its name. The app opens its editor.
    pub library_req: Option<String>,
    /// Counts the edits of this sheet (every undo step and undo / redo): the caches below are filled again when it moves.
    pub edit_gen: u64,
    /// The net of each pin of the parts (part uid, pin number) -> net name, from the project's netlist (unconnected
    /// pins are not listed). Filled by the app for the key `pin_nets_key` (sheet edit count, project sheet count, workspace sheet edit count).
    pub pin_nets: Vec<((u64, String), String)>,
    pub pin_nets_key: Option<(u64, u64, u64)>,
    /// The name field open over a net label or port (double click); see `inline_name`.
    pub inline_name: Option<inline_name::InlineName>,
    /// The net of the selected wire, label, port, off-sheet or bus entry, kept for the key (sheet edit count, project
    /// sheet count, selection) so the netlist is not extracted every frame.
    pub object_net_cache: Option<((u64, u64, Sel), Option<crate::netlist::ObjectNet>)>,
    /// The Alternate Part of each designator in the active variant: (designator, component name).
    pub variant_alternates: Vec<(String, String)>,
    /// An Alternate Part chosen in Properties: (variant, designators, the component name or None to clear).
    pub variant_alt_req: Option<(String, Vec<String>, Option<String>)>,
    /// The component classes and rooms of the project's board, by designator: (designator, kind, name).
    pub board_memberships: Vec<(String, &'static str, String)>,
    /// The board rules that apply to the selected part: (rule name, kind, value). Filled by the app with `board_memberships`.
    pub board_rules: Vec<(String, String, String)>,
    /// A paste in progress: the copied objects follow the pointer (snapped to the grid) until a click places them.
    /// Esc cancels. Set by the app's Paste.
    pub paste: Option<PasteJob>,
}

/// A paste waiting for its place: the clipboard's objects and whether they are a cut (a cut keeps its designators).
pub struct PasteJob {
    pub clip: Sheet,
    pub moved: bool,
    /// Designators of the other sheets of the project when the paste started (see `SheetState::other_designators`).
    pub others: Vec<String>,
}

/// A sheet template the Page Options of a sheet can pick: a template document of the project (`doc`), or a
/// library item the project does not have yet (`doc` None).
#[derive(Clone, Debug, PartialEq)]
pub struct TemplateChoice {
    pub name: String,
    /// The paper the template has: the sheet takes it when the template is picked.
    pub paper: String,
    pub doc: Option<u64>,
}

/// A library component armed for placement: the parts it creates carry its name and parameters, and
/// the symbol definition is copied into the sheet.
#[derive(Clone, Debug)]
pub struct PlaceComp {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub symbol: SymbolDef,
}

impl SheetState {
    /// The page settings in use: the block's template when the sheet draws one, else `page_tpl`.
    pub fn page(&self) -> &SheetTemplate {
        self.title_block.as_ref().map_or(&self.page_tpl, |t| &t.tpl)
    }

    /// The sheet's U in millimetres (its page setting, 2.54 mm = 100 mil by default).
    pub fn unit_mm(&self) -> f32 {
        self.page().unit_mm
    }

    /// The scale of the sheet's template to sheet units: the block's, else the one of the page's U (1 at 2.54 mm).
    pub fn k(&self) -> f32 {
        self.title_block.as_ref().map_or_else(|| tpl_scale(self.page_tpl.unit_mm), |t| t.k)
    }

    /// Where the sheet's grid starts (the page's `grid_origin` on this paper). The grid lines and the snap pass
    /// through it; shown X/Y count from it.
    pub fn grid_origin(&self, sheet: &Sheet) -> Pos2 {
        let paper = paper_rect(sheet, self.k());
        let p = self.page().grid_origin.point([paper.width(), paper.height()]);
        pos2(p[0], p[1])
    }

    /// Reach of the electrical hotspots while the cursor cross snaps to them, in sheet units.
    pub fn snap_distance(&self) -> f32 {
        self.page().snap_distance
    }

    /// The default font of the sheet's texts ("" = default, "Mono").
    pub fn font(&self) -> &str {
        &self.page().font
    }

    pub fn new() -> Self {
        SheetState {
            offset: Vec2::ZERO,
            lib_row: None,
            lib_update: false,
            fp_defs: vec![],
            fp_names: vec![],
            lib_dir: None,
            comp_links: vec![],
            part_source: replace::LibSource::None,
            links_edit: None,
            zoom: 1.0,
            fit: Fit::Paper,
            tool: Tool::Select,
            sel: Sel::None,
            rot: 0,
            mirror_x: false,
            mirror_y: false,
            corner_flip: false,
            line_corners: crate::route::CornerStyle::Any,
            wire: vec![],
            drag: None,
            note_drag: None,
            text_drag: None,
            pic_drag: None,
            sym_resize: None,
            vert_drag: None,
            len_drag: None,
            entry_drag: None,
            motion: Default::default(),
            undo: vec![],
            redo: vec![],
            cursor: None,
            paste: None,
            units_mm: true,
            last_rect: Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)),
            last_k: 0.0,
            prop_editing: false,
            filter: [true; 12],
            vis: [true; obj_kind::KINDS],
            pick_cycle: None,
            notice: None,
            sections: [true; 4],
            measure: Default::default(),
            place_value: None,
            place_hide_net_name: false,
            place_comp: None,
            picture: None,
            highlight_net: None,
            highlight_pins: vec![],
            tab_stage: 0,
            tab_list: vec![],
            pick: None,
            multi: vec![],
            rubber: None,
            junction_cache: None,
            wire_seg: None,
            title_block: None,
            page_tpl: SheetTemplate::default(),
            tpl_base: SheetTemplate::default(),
            template_choices: vec![],
            template_current: None,
            template_import: None,
            checks: None,
            browse_messages: false,
            variant_name: None,
            variant_req: None,
            variant_not_fitted: None,
            variant_fit_req: None,
            components_req: None,
            library_req: None,
            edit_gen: 0,
            pin_nets: Vec::new(),
            pin_nets_key: None,
            inline_name: None,
            object_net_cache: None,
            variant_alternates: Vec::new(),
            variant_alt_req: None,
            board_memberships: Vec::new(),
            board_rules: Vec::new(),
            project_sheets: vec![],
            other_designators: vec![],
            doc_name: String::new(),
            pick_child: None,
            open_child: None,
            sync_request: None,
        }
    }

    pub fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        self.wire.clear();
        self.wire_seg = None;
        self.rot = 0;
        self.mirror_x = false;
        self.mirror_y = false;
        self.measure.clear();
        self.place_value = None;
        self.place_hide_net_name = false;
        self.place_comp = None;
        self.picture = None;
    }

    /// Scrolls the view so world point `w` is in the middle.
    pub fn center_on(&mut self, w: Pos2) {
        self.offset = (self.last_rect.center() - self.last_rect.min) - w.to_vec2() * self.zoom;
    }
}

pub struct View {
    pub origin: Pos2,
    pub zoom: f32,
}

impl View {
    pub fn to_screen(&self, w: Pos2) -> Pos2 {
        self.origin + w.to_vec2() * self.zoom
    }
    pub fn to_world(&self, s: Pos2) -> Pos2 {
        ((s - self.origin) / self.zoom).to_pos2()
    }
}

/// A change of the sheet's U (page setting or template) changes how many sheet units the paper spans
/// (`paper_rect`). The zoom follows it so the paper stays the same on screen: the parts and the grid, which
/// keep their sheet units, grow with a larger U and shrink with a smaller one. The paper's corner is sheet
/// (0, 0), so the offset stays as it is.
fn keep_paper_on_screen(st: &mut SheetState) {
    let k = st.k();
    if st.last_k > 0.0 && k > 0.0 && (k - st.last_k).abs() > 1e-6 * k {
        st.zoom *= st.last_k / k;
    }
    st.last_k = k;
}

/// Keeps the layout in U when the sheet's U changes: the zoom keeps the paper's size on screen
/// (`keep_paper_on_screen`), and when the grid origin is not the paper's corner (centre, other corners) it
/// moves with the paper's span in sheet units, so everything moves with it. A part 14 U right and 5 U up from
/// the origin stays there. Returns true when objects were moved.
pub(crate) fn keep_u_layout(sheet: &mut Sheet, st: &mut SheetState) -> bool {
    keep_paper_on_screen(st);
    let k = st.k();
    let old = std::mem::replace(&mut sheet.laid_k, k);
    if old <= 0.0 || (k - old).abs() <= 1e-6 * k {
        return false;
    }
    let go = st.page().grid_origin;
    let origin_at = |k: f32| {
        let paper = paper_rect(sheet, k);
        let p = go.point([paper.width(), paper.height()]);
        vec2(p[0], p[1])
    };
    let d = origin_at(k) - origin_at(old);
    if d.length() < 1e-4 {
        return false;
    }
    let all = selection::all_objects(sheet);
    selection::move_group_plain(sheet, &all, d);
    true
}

/// Follows the selection through a wire merge or drop (`wire_edit::merge_collinear`). A segment selection is cleared
/// when the selected wire changed.
fn follow_wire_merge(st: &mut SheetState, map: &[Option<usize>]) {
    if wire_edit::remap_selection(&mut st.sel, &mut st.multi, map) {
        st.wire_seg = None;
    }
}

fn finish_wire(sheet: &mut Sheet, st: &mut SheetState, changed: &mut bool) {
    if st.wire.len() >= 2 {
        push_undo(sheet, st);
        sheet.wires.push(Wire {
            color: None,
            locked: false,
            width: Default::default(),
            net_no: 0,
            points: st.wire.iter().map(|q| [q.x, q.y]).collect(),
        });
        let last = *st.wire.last().unwrap_or(&Pos2::ZERO);
        // Straight pieces that meet end to end become one wire (`wire_edit::merge_collinear`).
        let map = wire_edit::merge_collinear(sheet);
        follow_wire_merge(st, &map);
        // A wire ending on another wire's middle makes a T, and three ends meeting make a joint: those
        // points get a junction dot.
        refresh_auto_junctions(sheet);
        let wi = wire_edit::wire_ending_at(sheet, last).unwrap_or(sheet.wires.len() - 1);
        st.sel = Sel::Wire(wi);
        st.wire_seg = None;
        *changed = true;
    }
    st.wire.clear();
}

/// Paints the icon of a tool inside `rect` (used by the document toolbar).
pub(crate) fn paint_tool_icon(p: &Painter, rect: Rect, t: Tool) {
    let fg = Color32::from_rgb(0xd8, 0xd8, 0xd8);
    let blue = Color32::from_rgb(0x6a, 0x9c, 0xf0);
    let red = Color32::from_rgb(0xe0, 0x50, 0x40);
    let ctr = rect.center();
    match t {
        Tool::Select => crate::ui_kit::paint_select_move(p, ctr, Color32::from_rgb(0xe8, 0xee, 0xf8)),
        Tool::Wire => {
            let pts = vec![ctr + vec2(-9.0, 6.0), ctr + vec2(-2.0, 6.0), ctr + vec2(-2.0, -6.0), ctr + vec2(9.0, -6.0)];
            p.add(Shape::line(pts, Stroke::new(2.0_f32, blue)));
        }
        Tool::Label => {
            p.text(ctr + vec2(0.0, -2.0), Align2::CENTER_CENTER, "Net", FontId::proportional(10.0), fg);
            p.line_segment([ctr + vec2(-9.0, 6.0), ctr + vec2(9.0, 6.0)], Stroke::new(1.5_f32, blue));
        }
        Tool::Measure => {
            ui_kit::paint_icon(p, Rect::from_center_size(ctr, vec2(16.0, 16.0)), ui_kit::Icon::Measure);
        }
        Tool::Place(name) => {
            if let Some(def) = builtin_symbol(name) {
                let z = if def.pins.len() > 2 { 0.2 } else { 0.45 };
                let off = match def.power {
                    Some(PowerStyle::Ground) => vec2(0.0, -8.5 * z),
                    Some(PowerStyle::Power) => vec2(0.0, 10.0 * z),
                    Some(PowerStyle::Port) => vec2(-20.0 * z, 0.0),
                    None => Vec2::ZERO,
                };
                let view = View { origin: ctr + off, zoom: z };
                let rail = matches!(def.power, Some(PowerStyle::Ground | PowerStyle::Power));
                let col = if rail { red } else { fg };
                let ink = Ink {
                    line: col,
                    fill: Color32::from_rgb(0x8a, 0x80, 0x40),
                    pin: col,
                    text: col,
                };
                draw_symbol(p, &view, &def, Pos2::ZERO, 0, &ink, "");
            }
        }
        // Object tools are not in the tool bar, so they have no icon here.
        Tool::Obj(_) => {}
    }
}

/// Draws a paste in progress: the copied objects with their reference point (`paste_reference`) at `at` (the snapped
/// pointer), and their box dashed. Nothing is added to the sheet until the click.
fn draw_paste_ghost(p: &Painter, v: &View, job: &PasteJob, at: Pos2, c: &SchColors) {
    let Some(ghost) = paste_ghost(job, at) else {
        return;
    };
    for pass in [Pass::Fill, Pass::Line, Pass::Text] {
        for part in &ghost.parts {
            draw_part_pass(p, v, &ghost, part, c, pass);
        }
        obj_ops::draw_pass(p, v, &ghost, c, pass, None);
    }
    let stroke = Stroke::new(v.zoom.clamp(1.0, 4.0), c.wire);
    for w in &ghost.wires {
        p.add(Shape::line(w.points.iter().map(|q| v.to_screen(p2(*q))).collect(), stroke));
    }
    if let Some(r) = selection::selection_bbox(&ghost, &selection::all_objects(&ghost)) {
        draw::dashed_rect(p, v, r, Stroke::new(1.0_f32, c.ghost));
    }
}

/// The objects a paste in progress would add with the pointer at `at`: the clip moved so its reference point
/// (`paste_reference`) is at `at`. Its bounds are the dashed box, so the box wraps exactly what the click places.
fn paste_ghost(job: &PasteJob, at: Pos2) -> Option<Sheet> {
    let reference = selection::paste_reference(&job.clip)?;
    let mut ghost = Sheet {
        symbols: job.clip.symbols.clone(),
        ..Sheet::default()
    };
    selection::append_as(&mut ghost, &job.clip, at - reference, job.moved, &job.others);
    Some(ghost)
}

/// The point a drag of `movable` is measured from, for a press on `h` (one of them): the anchor of `h`, so that anchor
/// lands on the grid; the top-left corner of the bounds of `movable` when `h` is not movable or has no anchor.
fn drag_reference(sheet: &Sheet, h: Sel, movable: &[Sel]) -> Option<Pos2> {
    let under = movable.contains(&h).then(|| obj_ops::anchor(sheet, h)).flatten();
    under.or_else(|| selection::selection_bbox(sheet, movable).map(|r| r.min))
}

/// The object a pick at `w` gives among `hits` (pick order, `geom::hits`): the click cycle of `util::pick`.
/// A click that advances the cycle names the choice in the status line ("k of n: kind").
fn pick_sel(st: &mut SheetState, w: Pos2, tol: f32, hits: &[Sel], advance: bool) -> Sel {
    let Some((picked, k)) = crate::util::pick::pick(&mut st.pick_cycle, w, tol, hits, advance) else {
        return Sel::None;
    };
    if advance {
        if let Some(n) = crate::util::pick::status(k, hits.len(), selection::kind_name(picked)) {
            st.notice = Some(n);
        }
    }
    picked
}

/// The sheet editor. Returns true when the sheet changed.
pub fn sheet_ui(ui: &mut Ui, sheet: &mut Sheet, st: &mut SheetState, name: &str) -> bool {
    let mut changed = false;
    let c = SchColors::new(sheet);

    // Space is read before the canvas is allocated, so the focused widgets of the bars do not take it.
    let turn = crate::ui_kit::canvas_turn_key(ui, Rect::from_min_size(ui.cursor().min, ui.available_size()));
    let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
    let rect = resp.rect;
    let painter = painter.with_clip_rect(rect);
    crate::canvas::hud::recentre(&mut st.offset, st.last_rect, rect);
    st.last_rect = rect;
    changed |= keep_u_layout(sheet, st);
    let paper = paper_rect(sheet, st.k());
    // Centred between the floating tool bar and the coordinates box.
    let (top, bottom) = (crate::canvas::hud::TOP_ROOM, crate::canvas::hud::BOTTOM_ROOM);
    match st.fit {
        Fit::Content => {
            let bb = content_bbox(sheet).unwrap_or(paper);
            fit_rect_inset(&mut st.offset, &mut st.zoom, rect, top, bottom, bb, 40.0);
        }
        Fit::Paper => fit_rect_inset(&mut st.offset, &mut st.zoom, rect, top, bottom, paper, 30.0),
        Fit::None => {}
    }
    st.fit = Fit::None;
    if let Some(hp) = resp.hover_pos() {
        let (scroll, zd) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
        if scroll != 0.0 {
            zoom_by(st, (scroll * 0.002).exp(), Some(hp));
        }
        if zd != 1.0 {
            zoom_by(st, zd, Some(hp));
        }
    }
    if resp.dragged_by(PointerButton::Secondary) || resp.dragged_by(PointerButton::Middle) {
        st.offset += resp.drag_delta();
    }

    st.motion.update(ui.ctx(), st.zoom, st.offset);
    let view = View {
        origin: rect.min + st.offset,
        zoom: st.zoom,
    };
    let g = if sheet.snap { sheet.grid.max(1.0) } else { 1.0 };
    // The grid passes through the template's grid origin (the paper's corner without a template).
    let o = st.grid_origin(sheet);
    let tol = (5.0 / st.zoom).max(1.5);
    let hover_w = resp.hover_pos().map(|p| view.to_world(p));
    let latest_w = ui.input(|i| i.pointer.latest_pos()).map(|p| view.to_world(p));
    let hover_snap = hover_w.map(|w| {
        let near = if sheet.hotspot_snap && st.tool != Tool::Select {
            hotspot(sheet, w, st.snap_distance())
        } else {
            None
        };
        near.unwrap_or_else(|| snap_to(w, g, o))
    });
    st.cursor = hover_snap;
    if st.tool == Tool::Select && st.paste.is_none() {
        // A note's handle shows its resize cursor, also while it is dragged.
        let handle = match (&st.note_drag, &st.sym_resize, &st.pic_drag) {
            (Some(nd), _, _) => Some(nd.handle),
            (_, Some(sr), _) => Some(sr.handle),
            (_, _, Some(pd)) => Some(pd.handle),
            _ => hover_w
                .and_then(|w| obj_graphic::note_handle_at(sheet, st, w, (6.0 / st.zoom).max(2.0)))
                .map(|(_, h)| h)
                .or_else(|| hover_w.and_then(|w| sym_selected_handle(sheet, st, w, (6.0 / st.zoom).max(2.0))))
                .or_else(|| {
                    hover_w
                        .and_then(|w| obj_graphic::pic_handle_at(sheet, st, w, (6.0 / st.zoom).max(2.0)))
                        .map(|(_, h)| h)
                }),
        };
        let on_text_handle = st.text_drag.is_some() || hover_w.is_some_and(|w| text_handle_at(sheet, st, w, (6.0 / st.zoom).max(2.0)));
        if on_text_handle {
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::ResizeNwSe);
        } else if let Some(h) = handle {
            ui.ctx().set_cursor_icon(h.cursor());
        } else if let Some(c) = st.vert_drag.as_ref().and_then(|vd| {
            if vd.drawing {
                drawing_vertex_cursor(&vd.start, vd.wi, vd.k)
            } else {
                wire_edit::vertex_cursor(&vd.start, vd.wi, vd.k)
            }
        }) {
            // A vertex drag keeps the cursor of its handle (from the wire as it was at the press).
            ui.ctx().set_cursor_icon(c);
        } else if let Some(c) = st.len_drag.as_ref().and_then(|ld| len_cursor(sheet, &ld.target)) {
            ui.ctx().set_cursor_icon(c);
        } else if st.drag.is_some() {
            // A drag of the selection keeps the move cursor.
            ui.ctx().set_cursor_icon(eframe::egui::CursorIcon::Move);
        } else if let (Some(w), None) = (hover_w, &st.rubber) {
            let tol_handle = (6.0 / st.zoom).max(2.0);
            let handle = wire_vertex_cursor(sheet, st, w)
                .or_else(|| {
                    drawing_vertex_at(sheet, st, w)
                        .filter(|_| !selection::is_locked(sheet, st.sel))
                        .and_then(|(di, k)| drawing_vertex_cursor(sheet, di, k))
                })
                .or_else(|| len_cursor_at(sheet, st, w, tol_handle));
            // The body of a selected object (not behind a handle) shows the move cursor, as a press there drags it.
            let body = handle.is_none() && over_selected_body(sheet, st, w, tol);
            if let Some(c) = crate::canvas::hover_cursor::hover_cursor(handle, body) {
                ui.ctx().set_cursor_icon(c);
            }
        }
    }

    selection::sync(sheet, st);
    if !ui.ctx().wants_keyboard_input() {
        let esc = ui.input(|i| i.key_pressed(Key::Escape));
        let space = turn;
        if esc && st.paste.is_some() {
            st.paste = None;
        } else if esc {
            if matches!(st.tool, Tool::Wire | Tool::Obj(_)) && !st.wire.is_empty() {
                obj_ops::finish_path(sheet, st, &mut changed);
            } else {
                st.set_tool(Tool::Select);
                st.sel = Sel::None;
                st.multi.clear();
                st.wire_seg = None;
                highlight::clear(st);
            }
        }
        // X and Y (no modifier) mirror the selection left-right and top-bottom; while a part or a directive is placed
        // they mirror the piece in hand (see `mirror_placing`).
        let (mirror_x, mirror_y) = ui.input(|i| (i.key_pressed(Key::X) && !i.modifiers.any(), i.key_pressed(Key::Y) && !i.modifiers.any()));
        for (key_on, axis) in [(mirror_x, MirrorAxis::X), (mirror_y, MirrorAxis::Y)] {
            if key_on {
                changed |= mirror_key(sheet, st, axis);
            }
        }
        if space {
            match st.tool {
                Tool::Place(_)
                | Tool::Label
                | Tool::Obj(
                    ObjTool::Port | ObjTool::OffSheet | ObjTool::Text | ObjTool::RoundRect | ObjTool::Picture | ObjTool::ParamSet | ObjTool::DiffPairMark,
                ) => st.rot = turn_ccw_rot(st.rot),
                // Shift+Space steps the Line tool's corner mode (any angle, 90, 45 degrees).
                Tool::Obj(ObjTool::Line) if ui.input(|i| i.modifiers.shift) => st.line_corners = crate::app::draw_cmds::next_line_corners(st.line_corners),
                // While a wire, bus or line runs, Space flips which way its corner goes (the drawn way, not a turn).
                Tool::Wire | Tool::Obj(ObjTool::Bus | ObjTool::Line) => st.corner_flip = !st.corner_flip,
                Tool::Select => {
                    // During a drag of objects the turn goes into the drag's start, so the drag keeps it, about the grab
                    // point (a wire segment drag does not turn).
                    let segment = selection::single_segment(sheet, st).is_some();
                    if st.drag.is_none() {
                        changed |= rotate_selected(sheet, st);
                    } else if !segment {
                        if let Some(d) = st.drag.as_mut() {
                            changed |= wire_edit::drag_turn(sheet, d, &mut st.undo, &mut st.redo);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let press_w = ui.input(|i| i.pointer.press_origin()).map(|p| view.to_world(p));
    if let (true, Some(p)) = (st.paste.is_some(), hover_snap) {
        // A paste in progress: a click places the copied objects at the pointer (one undo step).
        if resp.clicked() {
            if let Some(job) = st.paste.take() {
                selection::paste_selection_as(sheet, st, &job.clip, Some(p), job.moved);
                changed = true;
            }
        }
    } else if st.paste.is_none() {
        match st.tool {
            Tool::Select => {
                if resp.drag_started_by(PointerButton::Primary) {
                    st.drag = None;
                    st.rubber = None;
                    st.note_drag = None;
                    st.text_drag = None;
                    st.pic_drag = None;
                    st.sym_resize = None;
                    st.vert_drag = None;
                    st.len_drag = None;
                    st.entry_drag = None;
                    // The resize handles of the selected object work only while it is not locked.
                    let free = !selection::is_locked(sheet, st.sel);
                    let text_drag = press_w
                        .filter(|_| free)
                        .filter(|pw| text_handle_at(sheet, st, *pw, (6.0 / st.zoom).max(2.0)))
                        .and_then(|_| {
                            let (corners, anchor) = selection::text_outline(sheet, st.sel)?;
                            crate::canvas::text_handle::TextResize::begin(
                                corners,
                                anchor,
                                text_style::text_height(sheet, st.sel)?,
                                crate::canvas::text_style_ui::HeightUnit::Sheet.snap_step(),
                                sheet.clone(),
                            )
                        });
                    if let Some(td) = text_drag {
                        // A press on the corner handle of the selected text sizes it (one undo step).
                        st.text_drag = Some(td);
                    } else if let Some(nd) = press_w
                        .filter(|_| free)
                        .and_then(|pw| obj_graphic::note_handle_at(sheet, st, pw, (6.0 / st.zoom).max(2.0)))
                        .map(|(i, h)| obj_graphic::note_drag_start(sheet, i, h))
                    {
                        // A press on a handle of the selected note resizes it (one undo step).
                        st.note_drag = Some(nd);
                    } else if let Some(h) = press_w
                        .filter(|_| free)
                        .and_then(|pw| sym_selected_handle(sheet, st, pw, (6.0 / st.zoom).max(2.0)))
                    {
                        // A press on a handle of the selected sheet symbol resizes it (one undo step).
                        if let Sel::SheetSymbol(idx) = st.sel {
                            st.sym_resize = Some(SymbolResize {
                                idx,
                                handle: h,
                                start: sheet.clone(),
                                pushed: false,
                            });
                        }
                    } else if let Some(pd) = press_w
                        .filter(|_| free)
                        .and_then(|pw| obj_graphic::pic_handle_at(sheet, st, pw, (6.0 / st.zoom).max(2.0)))
                        .map(|(i, h)| obj_graphic::pic_drag_start(sheet, i, h))
                    {
                        // A press on a handle of the selected picture resizes it (one undo step; a corner keeps its shape).
                        st.pic_drag = Some(pd);
                    } else if let Some((wi, k)) = press_w.filter(|_| free).and_then(|pw| wire_vertex_at(sheet, st, pw)) {
                        // A press on a vertex handle of a selected wire moves that vertex (one undo step). It wins over the
                        // wire body. With several wires selected, the corresponding vertices of the others stretch with it.
                        let partners = if st.multi.len() >= 2 {
                            wire_edit::stretch_partners(sheet, wi, k, &handle_wires(sheet, st))
                        } else {
                            vec![]
                        };
                        st.vert_drag = Some(VertexDrag {
                            wi,
                            k,
                            partners,
                            start: sheet.clone(),
                            pushed: false,
                            drawing: false,
                        });
                    } else if let Some((di, k)) = press_w.filter(|_| free).and_then(|pw| drawing_vertex_at(sheet, st, pw)) {
                        // A press on a vertex handle of the selected drawn line or polygon moves that vertex (one undo step).
                        st.vert_drag = Some(VertexDrag {
                            wi: di,
                            k,
                            partners: vec![],
                            start: sheet.clone(),
                            pushed: false,
                            drawing: true,
                        });
                    } else if let Some((t, _)) = len_handles(sheet, st)
                        .into_iter()
                        .find(|(_, at)| free && press_w.is_some_and(|pw| at.distance(pw) <= (6.0 / st.zoom).max(2.0)))
                    {
                        // A press on the handle of a selected port or sheet entry changes its length (one undo step).
                        st.len_drag = Some(LenDrag {
                            target: t,
                            start: sheet.clone(),
                            pushed: false,
                        });
                    } else if let Some(pw) = press_w {
                        let cands = hits(sheet, pw, tol, &st.pick_filter());
                        let h = pick_sel(st, pw, tol, &cands, false);
                        // An entry that is the only selected object (a click puts it in `multi` too) still slides on its own.
                        if let (Sel::SheetEntry(si, ei), false) = (h, (st.multi.contains(&h) && st.multi.len() > 1) || selection::is_locked(sheet, h)) {
                            // A press on a sheet entry drags it along the border of its block (one undo step).
                            st.sel = h;
                            st.multi.clear();
                            st.entry_drag = Some(EntryDrag {
                                si,
                                ei,
                                start: sheet.clone(),
                                pushed: false,
                            });
                        } else if h != Sel::None && st.multi.contains(&h) {
                            // A press on a selected object drags the whole selection, except its locked objects.
                            let movable = selection::unlocked(sheet, &st.multi);
                            st.notice = selection::locked_notice(st.multi.len() - movable.len(), "moved").or(st.notice.take());
                            // The reference is the anchor of the object under the press (its snap point), so that
                            // point lands on the grid; a press on a locked object or one without an anchor uses the
                            // top-left corner of the bounds.
                            if let Some(a) = drag_reference(sheet, h, &movable) {
                                st.drag = Some(Drag {
                                    grab: pw - a,
                                    before: Some(sheet.clone()),
                                    start: sheet.clone(),
                                    set: movable,
                                    origin: a,
                                    last: None,
                                });
                            }
                        } else if h != Sel::None {
                            st.sel = h;
                            st.multi.clear();
                            // A wire grabs the segment under the press (it moves across its direction); a drawn line
                            // picks its segment and moves as a whole.
                            st.wire_seg = selection::path_segment_at(sheet, h, pw, tol);
                            let anchor = match (h, st.wire_seg) {
                                (Sel::Wire(w), Some(k)) => selection::segment_mid(sheet, w, k),
                                _ => obj_ops::anchor(sheet, h),
                            };
                            if selection::is_locked(sheet, h) {
                                // A locked object is selected but not dragged.
                                st.notice = selection::locked_notice(1, "moved");
                            } else if let Some(a) = anchor {
                                st.drag = Some(Drag {
                                    grab: pw - a,
                                    before: Some(sheet.clone()),
                                    start: sheet.clone(),
                                    set: vec![h],
                                    origin: a,
                                    last: None,
                                });
                            }
                        } else {
                            // Empty space: a rectangle. Shift adds to the current selection.
                            let add = ui.input(|i| i.modifiers.shift);
                            let base = if add { selection::current(st) } else { vec![] };
                            st.rubber = Some(selection::Rubber { a: pw, b: pw, base });
                        }
                    }
                }
                if resp.dragged_by(PointerButton::Primary) {
                    let seg = selection::single_segment(sheet, st);
                    if let (Some(td), Some(mw)) = (st.text_drag.as_mut(), latest_w) {
                        if text_style::set_text_height(sheet, st.sel, td.height_at(mw)) {
                            if let Some(b) = td.take_before() {
                                st.undo.push(b);
                                st.redo.clear();
                            }
                            changed = true;
                        }
                    } else if let (Some(ld), Some(mw)) = (st.len_drag.as_mut(), latest_w) {
                        let to = snap_to(mw, g, o);
                        let next = flag::drag_length(&ld.start, ld.target, [to.x, to.y]);
                        if len_of(&next, ld.target) != len_of(sheet, ld.target) {
                            if !ld.pushed {
                                st.undo.push(ld.start.clone());
                                st.redo.clear();
                                ld.pushed = true;
                            }
                            *sheet = next;
                            changed = true;
                        }
                    } else if let (Some(vd), Some(mw)) = (st.vert_drag.as_mut(), latest_w) {
                        let to = snap_to(mw, g, o);
                        changed |= wire_edit::vertex_drag_step(sheet, vd, &mut st.undo, &mut st.redo, [to.x, to.y]);
                    } else if let (Some(sr), Some(mw)) = (st.sym_resize.as_mut(), latest_w) {
                        let next = wire_edit::resize_symbol_result(&sr.start, sr.idx, sr.handle, snap_to(mw, g, o), g);
                        if next.sheet_symbols.get(sr.idx) != sheet.sheet_symbols.get(sr.idx) {
                            if !sr.pushed {
                                st.undo.push(sr.start.clone());
                                st.redo.clear();
                                sr.pushed = true;
                            }
                            *sheet = next;
                            changed = true;
                        }
                    } else if let (Some(ed), Some(mw)) = (st.entry_drag.as_mut(), latest_w) {
                        let next = wire_edit::move_entry_result(&ed.start, ed.si, ed.ei, snap_to(mw, g, o), g);
                        let same_wires = next.wires.iter().map(|w| &w.points).eq(sheet.wires.iter().map(|w| &w.points));
                        if next.sheet_symbols.get(ed.si) != sheet.sheet_symbols.get(ed.si) || !same_wires {
                            if !ed.pushed {
                                st.undo.push(ed.start.clone());
                                st.redo.clear();
                                ed.pushed = true;
                            }
                            *sheet = next;
                            changed = true;
                        }
                    } else if let (Some(pd), Some(mw)) = (st.pic_drag.as_mut(), latest_w) {
                        // Shift frees the shape; the pointer snaps like a note's corner.
                        let free = ui.input(|i| i.modifiers.shift);
                        let r = note_resize::resize_ratio(pd.start, pd.handle, snap_to(mw, g, o), 2.0 * g, if free { None } else { pd.ratio });
                        let (min, max) = ([r.min.x, r.min.y], [r.max.x, r.max.y]);
                        if let Some(
                            SchDrawing::Image { min: m, max: x, .. } | SchDrawing::Rect { min: m, max: x, .. } | SchDrawing::RoundRect { min: m, max: x, .. },
                        ) = sheet.drawings.get_mut(pd.idx)
                        {
                            if *m != min || *x != max {
                                if let Some(b) = pd.before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                *m = min;
                                *x = max;
                                changed = true;
                            }
                        }
                    } else if let (Some(nd), Some(mw)) = (st.note_drag.as_mut(), latest_w) {
                        let r = note_resize::resize(nd.start, nd.handle, snap_to(mw, g, o), 2.0 * g);
                        if let Some(n) = sheet.notes.get_mut(nd.idx) {
                            let (min, max) = ([r.min.x, r.min.y], [r.max.x, r.max.y]);
                            if n.min != min || n.max != max {
                                if let Some(b) = nd.before.take() {
                                    st.undo.push(b);
                                    st.redo.clear();
                                }
                                n.min = min;
                                n.max = max;
                                changed = true;
                            }
                        }
                    } else if let (Some(rb), Some(mw)) = (st.rubber.as_mut(), latest_w) {
                        rb.b = mw;
                    } else if let (Some((w, k)), Some(d), Some(mw)) = (seg, st.drag.as_mut(), latest_w) {
                        // A selected wire segment moves across its direction; its neighbours follow.
                        let by = selection::segment_offset(sheet, w, k, snap_to(mw - d.grab, g, o));
                        if by != Vec2::ZERO {
                            if let Some(b) = d.before.take() {
                                st.undo.push(b);
                                st.redo.clear();
                            }
                            st.wire_seg = wire_edit::drag_segment(sheet, w, k, by.x, by.y);
                            changed = true;
                        }
                    } else if let (Some(d), Some(mw)) = (st.drag.as_mut(), latest_w) {
                        let np = snap_to(mw - d.grab, g, o);
                        let detach = ui.input(|i| i.modifiers.ctrl || i.modifiers.command);
                        changed |= wire_edit::drag_step(sheet, d, np - d.origin, detach, &mut st.undo, &mut st.redo);
                    }
                }
                if resp.drag_stopped() {
                    st.note_drag = None;
                    st.text_drag = None;
                    st.pic_drag = None;
                    if st.len_drag.take().is_some_and(|ld| ld.pushed) {
                        changed = true;
                    }
                    if st.entry_drag.take().is_some_and(|ed| ed.pushed) {
                        let map = wire_edit::finish_drag(sheet);
                        follow_wire_merge(st, &map);
                        changed = true;
                    }
                    if st.vert_drag.take().is_some_and(|vd| vd.pushed) {
                        let map = wire_edit::finish_drag(sheet);
                        follow_wire_merge(st, &map);
                        st.wire_seg = None;
                        changed = true;
                    }
                    if st.sym_resize.take().is_some_and(|sr| sr.pushed) {
                        let map = wire_edit::finish_drag(sheet);
                        follow_wire_merge(st, &map);
                        changed = true;
                    }
                    // `before` is taken by the first real move of either kind of drag (whole set or one segment).
                    if st.drag.take().is_some_and(|d| d.before.is_none()) {
                        let map = wire_edit::finish_drag(sheet);
                        follow_wire_merge(st, &map);
                        changed = true;
                    }
                    if let Some(rb) = st.rubber.take() {
                        selection::finish_rubber(sheet, st, rb);
                    }
                }
                // Ctrl or Command with a click highlights the net under the pointer (macOS reports Ctrl+click as secondary).
                let net_mod = ui.input(|i| crate::ui_kit::net_modifier(i.modifiers.command, i.modifiers.ctrl));
                if crate::ui_kit::is_click(resp.clicked(), resp.secondary_clicked(), net_mod) {
                    if let Some(w) = hover_w {
                        // A click at the spot of the last one picks the next object below (see `pick_sel`).
                        let cands = hits(sheet, w, tol, &st.pick_filter());
                        let h = pick_sel(st, w, tol, &cands, true);
                        if ui.input(|i| i.modifiers.shift) {
                            selection::toggle(st, h);
                            st.wire_seg = None;
                        } else {
                            st.sel = h;
                            st.multi.clear();
                            // A click on a wire or a drawn line picks the segment under the cursor.
                            st.wire_seg = selection::path_segment_at(sheet, h, w, tol);
                        }
                        highlight::click(sheet, st, w, net_mod);
                    }
                }
                // Double-click on a wire selects its whole net (after the single click above).
                if resp.double_clicked() {
                    if let Some(w) = hover_w {
                        let cands = hits(sheet, w, tol, &st.pick_filter());
                        match pick_sel(st, w, tol, &cands, false) {
                            Sel::Wire(i) => selection::select_net(sheet, st, i),
                            // Double-click on a drawn line: the whole polyline, and the lines chained to it.
                            s @ Sel::Drawing(i) if selection::path_of(sheet, s).is_some() => selection::select_polyline(sheet, st, i),
                            // Double-click on a sheet symbol opens the document it stands for (the app does it).
                            Sel::SheetSymbol(i) => st.open_child = sheet.sheet_symbols.get(i).map(|x| x.child.clone()),
                            // Double-click on a power port: Properties opens with the cursor in its net name.
                            Sel::Part(i) if sheet.parts.get(i).is_some_and(|p| sheet.is_power(p)) => {
                                ui.data_mut(|d| d.insert_temp(eframe::egui::Id::new(props_part::NAME_FOCUS), true));
                            }
                            // Double-click on a net label or port: its name opens for typing over the schematic.
                            s @ (Sel::Label(_) | Sel::Port(_)) => inline_name::start(sheet, st, s),
                            _ => {}
                        }
                    }
                }
            }
            Tool::Place(name) => {
                if resp.clicked() {
                    if let Some(p) = hover_snap {
                        push_undo(sheet, st);
                        let comp = st.place_comp.clone().filter(|c| c.symbol.name == name);
                        match &comp {
                            Some(c) => {
                                sheet.symbols.entry(name.to_string()).or_insert_with(|| c.symbol.clone());
                            }
                            None => sheet.use_symbol(name),
                        }
                        if let Some(def) = sheet.symbols.get(name).cloned() {
                            // A part, test points included, takes the next free number of its prefix (TP1, TP2, ...).
                            let designator = if def.power.is_some() {
                                String::new()
                            } else {
                                next_part_designator(sheet, &st.other_designators, &def.prefix)
                            };
                            let value = st.place_value.clone().unwrap_or_else(|| def.default_value.clone());
                            let (component, params) = comp.map(|c| (c.name, c.params)).unwrap_or_default();
                            // A multi-part symbol (two or more parts) places all of its parts together, as one group.
                            if def.power.is_none() && def.parts_count() > 1 {
                                let idx = multipart::place_group(sheet, name, &def, [p.x, p.y], st.rot, &designator, &value, &component, &params);
                                for &i in &idx {
                                    sheet.parts[i].mirror_x = st.mirror_x;
                                    sheet.parts[i].mirror_y = st.mirror_y;
                                }
                                let sels: Vec<Sel> = idx.iter().map(|&i| Sel::Part(i)).collect();
                                let primary = sels.last().copied().unwrap_or(Sel::None);
                                selection::store(st, sels, primary);
                            } else {
                                sheet.parts.push(Part {
                                    uid: 0,
                                    symbol: name.into(),
                                    pos: [p.x, p.y],
                                    rot: st.rot,
                                    designator,
                                    value,
                                    description: String::new(),
                                    component,
                                    mirror_x: st.mirror_x,
                                    mirror_y: st.mirror_y,
                                    part: 0,
                                    params,
                                    hide_net_name: st.place_hide_net_name,
                                    hide_comment: crate::model::test_point::new_part_hides_comment(name),
                                    ..Default::default()
                                });
                                st.sel = Sel::Part(sheet.parts.len() - 1);
                            }
                            changed = true;
                        }
                    }
                }
            }
            Tool::Measure => {
                if resp.clicked() {
                    if let Some(p) = hover_snap {
                        st.measure.click(crate::pcb::measure::DIST_POINTS, p);
                    }
                }
                if resp.secondary_clicked() {
                    st.set_tool(Tool::Select);
                }
            }
            Tool::Label => {
                if resp.clicked() {
                    if let Some(p) = hover_snap {
                        push_undo(sheet, st);
                        let n = sheet.labels.len() + 1;
                        sheet.labels.push(NetLabel {
                            locked: false,
                            rot: st.rot,
                            pos: [p.x, p.y],
                            text: format!("NET{n}"),
                            style: None,
                        });
                        st.sel = Sel::Label(sheet.labels.len() - 1);
                        changed = true;
                    }
                }
            }
            Tool::Wire => {
                if resp.clicked() {
                    if let Some(p) = hover_snap {
                        match st.wire.last().copied() {
                            None => st.wire.push(p),
                            Some(last) if last == p => finish_wire(sheet, st, &mut changed),
                            Some(last) => {
                                if let Some(c) = obj_ops::orth_corner(last, p, st.corner_flip) {
                                    st.wire.push(c);
                                }
                                st.wire.push(p);
                                if is_connection_point(sheet, p) {
                                    finish_wire(sheet, st, &mut changed);
                                }
                            }
                        }
                    }
                }
                if resp.secondary_clicked() {
                    finish_wire(sheet, st, &mut changed);
                }
            }
            Tool::Obj(k) => {
                if resp.clicked() {
                    if let (Some(p), Some(raw)) = (hover_snap, hover_w) {
                        changed |= obj_ops::click(
                            sheet,
                            st,
                            k,
                            obj_ops::Click {
                                p,
                                raw,
                                grid: g,
                                reach: tol.max(g),
                                rot: st.rot,
                            },
                        );
                    }
                }
                if resp.secondary_clicked() {
                    obj_ops::finish_path(sheet, st, &mut changed);
                }
            }
        }
    }

    // ---- drawing ----
    painter.rect_filled(rect, 0.0, c.outside);
    let paper_s = Rect::from_min_max(view.to_screen(paper.min), view.to_screen(paper.max));
    painter.rect_filled(paper_s.translate(vec2(3.0, 3.0)), 0.0, Color32::from_black_alpha(50));
    painter.rect_filled(paper_s, 0.0, c.paper);
    let visible = Rect::from_min_max(view.to_world(rect.min), view.to_world(rect.max));
    draw_frame(&painter, &view, sheet, &c, visible, name, st.title_block.as_ref());

    // The kinds hidden in View Configuration > Object Visibility are left out of a copy that is drawn instead.
    let hidden_copy;
    let shown: &Sheet = if st.all_shown() {
        sheet
    } else {
        hidden_copy = obj_kind::visible_copy(sheet, &st.vis);
        &hidden_copy
    };
    // Three passes over the whole sheet (`draw::Pass`): every body fill, then every line, then every text.
    // So no fill covers a line or a name, and no part's body covers another part's name.
    // Fills.
    for part in &shown.parts {
        draw_part_pass(&painter, &view, shown, part, &c, Pass::Fill);
    }
    obj_ops::draw_pass(&painter, &view, shown, &c, Pass::Fill, None);
    // Lines: wires, junctions, the highlighted net, the outlines and pins of the parts, and the objects.
    let wire_stroke = Stroke::new(st.zoom.clamp(1.0, 4.0), c.wire);
    for w in &shown.wires {
        let pts: Vec<Pos2> = w.points.iter().map(|q| view.to_screen(p2(*q))).collect();
        if pts_seen(&painter, &pts) {
            // Width and own colour of the wire (Properties); the default is the sheet's stroke.
            let width = st.zoom.clamp(1.0, 4.0) * w.width.factor();
            let colour = w.color.map_or(wire_stroke.color, |[r, g, b]| Color32::from_rgb(r, g, b));
            painter.add(Shape::line(pts, Stroke::new(width, colour)));
        }
    }
    for j in cached_junctions(st, sheet).into_iter().filter(|_| st.kind_shown(obj_kind::SheetKind::Wires)) {
        if on_screen(&painter, &view, Rect::from_min_max(j, j)) {
            let (factor, colour) = props_conn::junction_look(sheet, j);
            painter.circle_filled(view.to_screen(j), (2.5 * st.zoom).max(2.0) * factor, colour.unwrap_or(c.wire));
        }
    }
    for part in &shown.parts {
        draw_part_pass(&painter, &view, shown, part, &c, Pass::Line);
    }
    obj_ops::draw_pass(&painter, &view, shown, &c, Pass::Line, None);
    // Texts: the parts' names and values, the net labels, and the objects' texts.
    for part in &shown.parts {
        draw_part_pass(&painter, &view, shown, part, &c, Pass::Text);
    }
    for (i, l) in shown.labels.iter().enumerate() {
        // The name under the inline field is left out: the field shows it.
        if inline_name::hides_name(st.inline_name.as_ref(), Sel::Label(i)) {
            continue;
        }
        if on_screen(&painter, &view, label_rect(l)) {
            if text_style::label_is_plain(l) {
                wtext(&painter, &view, text_style::label_point(l.pos), Align2::LEFT_BOTTOM, &l.text, 8.0, c.label)
            } else {
                // The label's point stays on its wire; the anchor and the turn set the text around it.
                let (at, s, rot) = text_style::label_frame(l);
                let s = text_style::in_font(&s, &shown.doc_font);
                text_style::paint(&painter, &view, at, &l.text, text_style::size_or(Some(&*s), 8.0), c.label, &s, rot)
            }
        }
    }
    obj_ops::draw_pass(&painter, &view, shown, &c, Pass::Text, st.inline_name.as_ref());
    // The highlighted net: everything else is dimmed, the net drawn over the dimming.
    highlight::dim(&painter, st);
    highlight::draw(&painter, &view, sheet, st);

    let sel_stroke = Stroke::new(1.5_f32, c.select);
    for s in selection::current(st) {
        match (s, st.wire_seg) {
            (Sel::Wire(w), Some(k)) if st.multi.is_empty() => selection::draw_selected_segment(&painter, &view, sheet, w, k, wire_stroke.width, c.select),
            (Sel::Drawing(d), Some(k)) if st.multi.is_empty() => {
                selection::draw_selected_drawing_segment(&painter, &view, sheet, d, k, wire_stroke.width, c.select)
            }
            _ => selection::draw_selected(&painter, &view, sheet, s, sel_stroke, wire_stroke.width, c.select),
        }
    }
    // A selected note shows its eight resize handles.
    if let (Tool::Select, Sel::Note(i), true) = (st.tool, st.sel, st.multi.is_empty()) {
        if let Some(n) = sheet.notes.get(i) {
            let pts = note_resize::handles(obj_graphic::note_rect(n)).map(|(h, q)| (h, view.to_screen(q)));
            note_resize::paint(&painter, &pts, c.select);
        }
    }
    // A selected picture, rectangle or round rectangle shows its eight resize handles.
    if let (Tool::Select, Sel::Drawing(i), true) = (st.tool, st.sel, st.multi.is_empty()) {
        if let Some(SchDrawing::Image { min, max, .. } | SchDrawing::Rect { min, max, .. } | SchDrawing::RoundRect { min, max, .. }) = sheet.drawings.get(i) {
            let r = eframe::egui::Rect::from_min_max(p2(*min), p2(*max));
            let pts = note_resize::handles(r).map(|(h, q)| (h, view.to_screen(q)));
            note_resize::paint(&painter, &pts, c.select);
        }
    }
    // A selected port or sheet entry shows the handle that sets its length.
    if st.tool == Tool::Select {
        for (t, at) in len_handles(sheet, st) {
            let h = if matches!(t, flag::LenTarget::PortNear(_)) {
                note_resize::Handle::W
            } else {
                note_resize::Handle::E
            };
            note_resize::paint(&painter, &[(h, view.to_screen(at))], c.select);
        }
    }
    // A selected sheet symbol shows its eight resize handles too.
    if let (Tool::Select, Sel::SheetSymbol(i), true) = (st.tool, st.sel, st.multi.is_empty()) {
        if let Some(s) = sheet.sheet_symbols.get(i) {
            let pts = note_resize::handles(obj_sheet::sym_rect(s)).map(|(h, q)| (h, view.to_screen(q)));
            note_resize::paint(&painter, &pts, c.select);
        }
    }
    // A selected sheet entry marks its connection point on the block's border with a green X.
    if st.tool == Tool::Select {
        let mut marked: Vec<Sel> = st.multi.clone();
        if !marked.contains(&st.sel) {
            marked.push(st.sel);
        }
        for m in marked {
            if let Sel::SheetEntry(si, ei) = m {
                if let Some(s) = sheet.sheet_symbols.get(si) {
                    if let Some(e) = s.entries.get(ei) {
                        obj_sheet::paint_entry_mark(&painter, &view, s, e, c.select);
                    }
                }
            }
        }
    }
    // A selected wire shows a square handle at each vertex (or at the two ends of its selected segment). With several
    // wires selected, every selected wire shows all its vertices.
    if st.tool == Tool::Select {
        if st.multi.len() >= 2 {
            for wi in handle_wires(sheet, st) {
                draw::paint_vertex_handles(&painter, &view, sheet, wi, None, c.select);
            }
        } else if let Sel::Wire(wi) = st.sel {
            draw::paint_vertex_handles(&painter, &view, sheet, wi, st.wire_seg, c.select);
        } else if let Some((pts, _)) = selection::path_of(sheet, st.sel).filter(|_| !selection::is_locked(sheet, st.sel)) {
            // A selected drawn line or polygon shows a handle on every vertex (also with one segment picked).
            draw::paint_handles(&painter, &view, pts.iter().map(|q| p2(*q)), c.select);
        }
    }
    if let Some(rb) = &st.rubber {
        selection::draw_rubber(&painter, &view, rb, c.select);
    }
    if inline_name::show(ui, sheet, st, &view) {
        changed = true;
    }

    obj_ops::draw_ghost(&painter, &view, st, hover_snap, c.ghost, g);
    if let (Some(job), Some(p)) = (&st.paste, hover_snap) {
        draw_paste_ghost(&painter, &view, job, p, &c);
    }
    if st.tool == Tool::Wire && !st.wire.is_empty() {
        let mut pts = st.wire.clone();
        if let Some(cur) = hover_snap {
            let last = *pts.last().unwrap();
            if let Some(c) = obj_ops::orth_corner(last, cur, st.corner_flip) {
                pts.push(c);
            }
            pts.push(cur);
        }
        let pts: Vec<Pos2> = pts.iter().map(|q| view.to_screen(*q)).collect();
        painter.add(Shape::line(pts, Stroke::new(wire_stroke.width, c.ghost)));
    }
    // The measurement (distance, legs and HUD), in the schematic's unit; the same overlay as the board's.
    if st.tool == Tool::Measure || !st.measure.pts.is_empty() {
        let (mm, unit) = (st.units_mm, st.unit_mm());
        let fmt = |v: f32| sheet_units_label(v, mm, unit);
        crate::pcb::measure::draw(
            &painter,
            &|q| view.to_screen(q),
            crate::pcb::PcbTool::Measure,
            &st.measure,
            hover_snap,
            &fmt,
            c.ghost,
        );
        crate::pcb::measure::hud(&painter, rect, crate::pcb::PcbTool::Measure, &st.measure, hover_snap, &fmt);
    }
    if let (Tool::Place(name), Some(p)) = (st.tool, hover_snap) {
        // The sheet's copy first: a power port placed from the Power group carries its own drawing (`arm_placement`).
        let def = st
            .place_comp
            .as_ref()
            .filter(|c| c.symbol.name == name)
            .map(|c| c.symbol.clone())
            .or_else(|| sheet.symbols.get(name).cloned())
            .or_else(|| builtin_symbol(name));
        if let Some(def) = def {
            let gi = Ink {
                line: c.ghost,
                fill: c.ghost.gamma_multiply(0.2),
                pin: c.ghost,
                text: c.ghost,
            };
            let flip = [if st.mirror_x { -1.0 } else { 1.0 }, if st.mirror_y { -1.0 } else { 1.0 }];
            if def.power.is_some() {
                // The power port as it will be placed: the same drawing as the sheet (`draw::draw_power_port`), with the
                // net name it will take.
                let value = st.place_value.clone().unwrap_or_else(|| def.default_value.clone());
                for pass in draw::PASSES {
                    draw::draw_power_port(&painter, &view, &def, p, st.rot, flip, &gi, &value, pass, None, !st.place_hide_net_name);
                }
            } else if def.parts_count() > 1 {
                // every part of the group, as it will be placed
                for (k, at) in multipart::part_places(&def, [p.x, p.y], st.rot).into_iter().enumerate() {
                    draw_symbol_flipped(&painter, &view, &def.view(0, k as u8 + 1), p2(at), st.rot, flip, &gi, &def.default_value);
                }
            } else {
                draw_symbol_flipped(&painter, &view, &def, p, st.rot, flip, &gi, &def.default_value);
            }
        }
    }
    if st.tool != Tool::Select {
        if let Some(p) = hover_snap {
            let s = view.to_screen(p);
            let cs = Stroke::new(1.0_f32, c.ghost);
            painter.line_segment([s - vec2(10.0, 0.0), s + vec2(10.0, 0.0)], cs);
            painter.line_segment([s - vec2(0.0, 10.0), s + vec2(0.0, 10.0)], cs);
        }
    }

    // ---- info box (coordinates + grid), bottom-left of the canvas ----
    if hud::ui(ui, rect, sheet, st) {
        changed = true;
    }

    changed
}

#[cfg(test)]
mod unit_change_tests {
    use super::*;

    #[test]
    fn a_larger_u_keeps_the_paper_size_on_screen_and_enlarges_the_parts() {
        let mut st = SheetState::new();
        st.page_tpl.unit_mm = 2.54;
        st.zoom = 2.0;
        keep_paper_on_screen(&mut st);
        assert_eq!(st.zoom, 2.0, "the first frame only records the scale");
        let sheet = Sheet::default();
        let paper_px = |st: &SheetState| paper_rect(&sheet, st.k()).width() * st.zoom;
        let before = paper_px(&st);
        st.page_tpl.unit_mm = 5.08;
        keep_paper_on_screen(&mut st);
        assert!((paper_px(&st) - before).abs() < 1e-3, "the paper keeps its size on screen");
        assert!((st.zoom - 4.0).abs() < 1e-5, "a part (fixed sheet units) is drawn twice as large");
    }

    #[test]
    fn a_part_keeps_its_u_position_from_a_centred_grid_origin_when_the_u_changes() {
        let mut st = SheetState::new();
        st.page_tpl.unit_mm = 2.54;
        st.page_tpl.grid_origin = GridOrigin::Center;
        let mut sheet = Sheet::default();
        let o0 = st.grid_origin(&sheet);
        // 14 U right and 5 U up (10 sheet units per U, y down).
        sheet.texts.push(SchText {
            locked: false,
            pos: [o0.x + 140.0, o0.y - 50.0],
            text: "U1".into(),
            size: 10.0,
            rot: 0,
            style: None,
        });
        keep_u_layout(&mut sheet, &mut st);
        st.page_tpl.unit_mm = 1.27;
        assert!(keep_u_layout(&mut sheet, &mut st), "the objects move with the origin");
        let o1 = st.grid_origin(&sheet);
        assert_ne!(o0, o1);
        let p = sheet.texts[0].pos;
        assert!(
            (p[0] - o1.x - 140.0).abs() < 1e-3 && (p[1] - o1.y + 50.0).abs() < 1e-3,
            "still at 14 U, -5 U: {p:?} from {o1:?}"
        );
        assert!(!keep_u_layout(&mut sheet, &mut st), "no second move without a change");
    }
}

/// The vertex handle of the selected wire under `w` (wire index, point index), when a single wire is selected.
fn wire_vertex_at(sheet: &Sheet, st: &SheetState, w: Pos2) -> Option<(usize, usize)> {
    let tol = (6.0 / st.zoom).max(2.0);
    if st.multi.len() >= 2 {
        return wire_edit::multi_vertex_hit(sheet, &handle_wires(sheet, st), w, tol);
    }
    let Sel::Wire(wi) = st.sel else { return None };
    wire_edit::vertex_hit(sheet, wi, st.wire_seg, w, tol).map(|k| (wi, k))
}

/// The vertex handle of the lone selected drawn line or polygon under `w` (drawing index, point index).
fn drawing_vertex_at(sheet: &Sheet, st: &SheetState, w: Pos2) -> Option<(usize, usize)> {
    let tol = (6.0 / st.zoom).max(2.0);
    let Sel::Drawing(di) = st.sel else { return None };
    if st.multi.len() >= 2 {
        return None;
    }
    let (pts, _) = selection::path_of(sheet, st.sel)?;
    pts.iter()
        .enumerate()
        .map(|(k, q)| (k, p2(*q).distance(w)))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(k, _)| (di, k))
}

/// The cursor over vertex `k` of drawn line or polygon `di` (as a wire vertex's: `wire_edit::path_vertex_cursor`).
fn drawing_vertex_cursor(sheet: &Sheet, di: usize, k: usize) -> Option<eframe::egui::CursorIcon> {
    let (pts, closed) = selection::path_of(sheet, Sel::Drawing(di))?;
    wire_edit::path_vertex_cursor(pts, k, closed)
}

/// The cursor over the vertex handle of the selected wire under `w`.
fn wire_vertex_cursor(sheet: &Sheet, st: &SheetState, w: Pos2) -> Option<eframe::egui::CursorIcon> {
    let (wi, k) = wire_vertex_at(sheet, st, w)?;
    wire_edit::vertex_cursor(sheet, wi, k)
}

/// The resize cursor of a length handle: along the flag (a port's axis, an entry's inward direction).
fn len_cursor(sheet: &Sheet, t: &flag::LenTarget) -> Option<eframe::egui::CursorIcon> {
    let dir = match t {
        flag::LenTarget::Port(i) | flag::LenTarget::PortNear(i) => {
            let p = sheet.ports.get(*i)?;
            let f = obj_point::port_far_end(p);
            [f.x - p.pos[0], f.y - p.pos[1]]
        }
        flag::LenTarget::Entry(si, ei) => {
            let s = sheet.sheet_symbols.get(*si)?;
            let e = s.entries.get(*ei)?;
            let (q, inner) = (obj_sheet::entry_pos(s, e), obj_sheet::entry_inner_end(s, e));
            [inner.x - q.x, inner.y - q.y]
        }
    };
    Some(crate::canvas::hover_cursor::handle_cursor(dir))
}

/// The cursor of the length handle of the lone selected port or sheet entry under `w` (not on a locked object).
fn len_cursor_at(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> Option<eframe::egui::CursorIcon> {
    if selection::is_locked(sheet, st.sel) {
        return None;
    }
    len_handles(sheet, st)
        .into_iter()
        .find(|(_, at)| at.distance(w) <= tol)
        .and_then(|(t, _)| len_cursor(sheet, &t))
}

/// Whether `w` is on the body of an object of the selection (not locked), where a press drags the selection.
fn over_selected_body(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> bool {
    let sel = selection::current(st);
    !sel.is_empty()
        && hits(sheet, w, tol, &st.pick_filter())
            .into_iter()
            .any(|h| sel.contains(&h) && !selection::is_locked(sheet, h))
}

/// The unlocked wires of the selection that show vertex handles: every selected wire when several objects are selected,
/// else the primary wire.
fn handle_wires(sheet: &Sheet, st: &SheetState) -> Vec<usize> {
    let set = if st.multi.len() >= 2 { st.multi.clone() } else { vec![st.sel] };
    set.into_iter()
        .filter_map(|s| match s {
            Sel::Wire(i) if !selection::is_locked(sheet, s) => Some(i),
            _ => None,
        })
        .collect()
}

/// Whether `w` (sheet units, within `tol`) is on the size handle of the one selected text-like object.
fn text_handle_at(sheet: &Sheet, st: &SheetState, w: Pos2, tol: f32) -> bool {
    // Net labels have no size handle.
    if st.multi.len() > 1 || matches!(st.sel, Sel::Label(_)) || text_style::text_height(sheet, st.sel).is_none() {
        return false;
    }
    selection::text_outline(sheet, st.sel).is_some_and(|(c, a)| crate::canvas::text_handle::hit(c, a, w, tol))
}
