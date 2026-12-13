//! Properties of the board with nothing selected, in the order of the reference panel:
//! Selection Filter, Snap Options, Grid Manager (with the units and origin), Guide Manager and
//! Board Information.
//! The selection filter is view state (`PcbState::sel_filter`, read by the Select tool); the grid
//! and guides and the origin are board data and go through the undo history like other edits.

use crate::board::net_info::NetStatus;
use crate::model::*;
use crate::ui_kit;
use crate::ui_kit::mixed;
use crate::units::{Nm, Pt};
use eframe::egui::{self, Ui};

use super::{fmt_mm, PcbSel, PcbState};
use crate::ui_kit::section_mem;

/// Kinds of the selection filter, in the order of `PcbState::sel_filter`.
pub const FILTERS: [&str; 13] = [
    "Components",
    "3D Bodies",
    "Keepouts",
    "Tracks",
    "Arcs",
    "Pads",
    "Vias",
    "Regions",
    "Polygons",
    "Fills",
    "Texts",
    "Rooms",
    "Other",
];

/// Grid steps offered by the Grid Manager (mm).
const GRID_STEPS: [f32; 7] = [0.05, 0.1, 0.25, 0.5, 1.0, 1.27, 2.54];

/// Index of the chip that governs `sel` in `PcbState::sel_filter` (the order of `FILTERS`).
/// Footprints are Components; a pad is picked on its own under the Pads chip (see `route::hits_at`),
/// and 3D bodies have no pick target in the 2D board, so they never gate a pick.
pub fn filter_slot(sel: PcbSel) -> usize {
    match sel {
        PcbSel::None | PcbSel::Fp(_) => 0,
        PcbSel::Pad(..) => 5,
        PcbSel::KeepOut(_) => 2,
        PcbSel::Track(_) | PcbSel::TrackSeg(..) => 3,
        PcbSel::Arc(_) => 4,
        PcbSel::Via(_) | PcbSel::StitchArea(_) => 6,
        PcbSel::Region(_) => 7,
        PcbSel::Pour(_) | PcbSel::PourCutout(_) => 8,
        PcbSel::Fill(_) => 9,
        PcbSel::Text(_) | PcbSel::FpDesignator(_) | PcbSel::Note(_) => 10,
        PcbSel::Room(_) => 11,
        PcbSel::Line(_) | PcbSel::Dimension(_) | PcbSel::Hole(_) | PcbSel::Graphic(_) => 12,
    }
}

/// Whether the Select tool may pick `sel` with this filter (the chip of `filter_slot` is on).
pub fn filter_allows(filter: &[bool; 13], sel: PcbSel) -> bool {
    sel == PcbSel::None || filter[filter_slot(sel)]
}

/// The objects of `list` whose kind is on in `filter` (band selection, Select All, Find Similar).
pub fn keep_on(filter: &[bool; 13], list: Vec<PcbSel>) -> Vec<PcbSel> {
    list.into_iter().filter(|s| filter_allows(filter, *s)).collect()
}

/// The project documents a board links to, and the board's own name: fed by the app before the Properties panel
/// is drawn (`doc_links`). A change the form asks for is left in `req` for the app to apply (`apply_doc_request`).
#[derive(Clone, Debug, Default)]
pub struct BoardDocs {
    /// Name of the board document.
    pub name: String,
    /// Stack-up documents of the project: (document id, name).
    pub stackups: Vec<(u64, String)>,
    /// Rules documents of the project: (document id, name).
    pub rules: Vec<(u64, String)>,
    /// What the form asked for this frame.
    pub req: Option<BoardDocReq>,
}

/// A change of the board's document links that the app applies to the workspace.
#[derive(Clone, Debug, PartialEq)]
pub enum BoardDocReq {
    /// Renames the board document.
    Name(String),
    /// Links the board to a stack-up document (None = its own stack).
    Stackup(Option<u64>),
    /// Links the board to a rules document (None = its own rules).
    Rules(Option<u64>),
    /// The Browse button of the DRC row: the Messages pane.
    BrowseDrc,
}

/// The document links of board `board` in its project (empty when it is not in one).
pub fn doc_links(ws: &Workspace, board: u64) -> BoardDocs {
    let Some(pi) = crate::project::rules_doc::project_of(ws, board) else {
        return BoardDocs::default();
    };
    let p = &ws.projects[pi];
    let name = p.docs.iter().find(|d| d.id == board).map(|d| d.name.clone()).unwrap_or_default();
    let of = |want: fn(&DocKind) -> bool| -> Vec<(u64, String)> { p.docs.iter().filter(|d| want(&d.kind)).map(|d| (d.id, d.name.clone())).collect() };
    BoardDocs {
        name,
        stackups: of(|k| matches!(k, DocKind::Stackup(_))),
        rules: of(|k| matches!(k, DocKind::Rules(_))),
        req: None,
    }
}

/// Applies a document-link change of board `board` to the workspace. Ok(true) when a document changed (a link
/// changes the board too: the caller makes its undo step and refreshes the board).
pub fn apply_doc_request(ws: &mut Workspace, board: u64, req: BoardDocReq) -> Result<bool, String> {
    let pi = crate::project::rules_doc::project_of(ws, board).ok_or("The board is not in a project")?;
    match req {
        BoardDocReq::Name(name) => {
            let name = name.trim().to_string();
            if name.is_empty() {
                return Ok(false);
            }
            let doc = ws.projects[pi].docs.iter_mut().find(|d| d.id == board).ok_or("No such board")?;
            if doc.name == name {
                return Ok(false);
            }
            doc.name = name;
            Ok(true)
        }
        BoardDocReq::Stackup(s) => {
            crate::project::stackup_doc::link(ws, pi, board, s)?;
            Ok(true)
        }
        BoardDocReq::Rules(r) => {
            crate::project::rules_doc::link(ws, pi, board, r)?;
            Ok(true)
        }
        BoardDocReq::BrowseDrc => Ok(false),
    }
}

/// Board Information rows: the component sides, the nets routed (of those with connections), the open
/// connections (ratsnest lines), the pads, vias and holes, and the DRC violations. `nets` = (routed, nets with
/// connections).
pub fn board_info(pcb: &Pcb, nets: (usize, usize), open: usize, drc: usize) -> Vec<(&'static str, String)> {
    let top = pcb.footprints.iter().filter(|f| !f.bottom).count();
    let bottom = pcb.footprints.len() - top;
    let pads: usize = pcb.footprints.iter().map(|f| pcb.def_of(f).map_or(0, |d| d.pads.len())).sum();
    let routed = if nets.1 == 0 {
        "no connections".to_string()
    } else {
        format!("{:.0}% ({} of {})", nets.0 as f64 / nets.1 as f64 * 100.0, nets.0, nets.1)
    };
    vec![
        ("Components", format!("{top} top / {bottom} bottom")),
        ("Nets routed", routed),
        ("Open connections", open.to_string()),
        ("Pads", pads.to_string()),
        ("Vias", pcb.vias.len().to_string()),
        ("Holes", pcb.holes.len().to_string()),
        ("DRC violations", drc.to_string()),
    ]
}

/// An absolute location row for one point: X and Y from the origin `o` (Y up), shown in mm or mil, as the
/// multi forms show them. `p` changes in place; true when it did.
pub fn point_row(ui: &mut Ui, id: &str, label: &str, o: Pt, p: &mut Pt, mm: bool) -> bool {
    let per = if mm { 1.0 } else { 1.0 / 0.0254 };
    let x = (p[0] - o[0]).mm() * per;
    let y = (o[1] - p[1]).mm() * per;
    let suffix = if mm { " mm" } else { " mil" };
    let (nx, ny) = mixed::xy_row(ui, id, label, Some(x), Some(y), suffix, if mm { 3 } else { 2 });
    let to_nm = |v: f32| Nm::from_mm_f32(if mm { v } else { v * 0.0254 });
    let mut changed = false;
    if let Some(v) = nx {
        p[0] = o[0] + to_nm(v);
        changed = true;
    }
    if let Some(v) = ny {
        p[1] = o[1] - to_nm(v);
        changed = true;
    }
    changed
}

/// A thickness in mm without the trailing zeros ("1.6 mm", "0.8 mm").
fn thickness_text(t: Nm) -> String {
    let s = format!("{:.3}", t.mm());
    format!("{} mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// The board panel. `units_mm` is the display unit (the Units row switches it). Returns true when the board
/// changed (an undo step is made by the caller).
pub fn board_ui(ui: &mut Ui, pcb: &mut Pcb, st: &mut PcbState, units_mm: &mut bool) -> bool {
    let mut changed = false;
    let mm = *units_mm;

    ui.label("Board Options");
    ui.add_space(2.0);

    if section_mem(ui, "Board › Selection Filter", "Selection Filter") {
        let all = st.sel_filter.iter().all(|f| *f);
        let mut items: Vec<(&str, bool)> = vec![(if all { "All - On" } else { "All - Off" }, all)];
        items.extend(FILTERS.iter().enumerate().map(|(i, n)| (*n, st.sel_filter[i])));
        match ui_kit::chip_grid(ui, &items) {
            Some(0) => st.sel_filter = [!all; 13],
            Some(i) => st.sel_filter[i - 1] = !st.sel_filter[i - 1],
            None => {}
        }
        ui.add_space(4.0);
    }

    if section_mem(ui, "Board › Board", "Board") {
        let docs = st.board_docs.clone();
        // Name of the document: renamed through the app (the document lives in the project, not the board).
        let mut name = docs.name.clone();
        ui_kit::prop_row(ui, "Name", |ui| {
            if ui.add(egui::TextEdit::singleline(&mut name).desired_width(ui_kit::FORM_VALUE_W)).changed() {
                st.board_docs.req = Some(BoardDocReq::Name(name.clone()));
            }
        });
        // Size: read-only, from the outline; the shape itself is drawn with the Redefine Board Shape tool.
        // The bounds' size (an outline need not start at the origin); with no shape yet the size it was made with.
        let (bw, bh) = if pcb.has_board() { pcb.board_size() } else { (pcb.board_w, pcb.board_h) };
        ui_kit::prop_row(ui, "Size (W × H)", |ui| {
            ui.add_enabled(false, egui::Label::new(format!("{} × {}", fmt_mm(bw.mm(), mm), fmt_mm(bh.mm(), mm))));
        });
        // Shape: a rectangle, or the polygon drawn with Redefine Board Shape (which can go back to a rectangle).
        let polygon = pcb.outline.as_ref().map(|o| o.len());
        ui_kit::prop_row(ui, "Shape", |ui| match polygon {
            Some(n) => ui.add_enabled(false, egui::Label::new(format!("Polygon ({n} vertices)"))),
            None => ui.add_enabled(false, egui::Label::new("Rectangle")),
        });
        ui_kit::prop_row(ui, "", |ui| {
            if ui_kit::bordered_button(ui, "Edit Shape", 90.0)
                .on_hover_text("Redefine the board shape (Redefine Board Shape)")
                .clicked()
            {
                st.tool = super::PcbTool::BoardShape;
            }
            if polygon.is_some() && ui_kit::small_bordered_button(ui, "Reset to Rectangle").clicked() {
                pcb.reset_outline_rect();
                changed = true;
            }
        });
        ui_kit::prop_row(ui, "Thickness", |ui| {
            ui.add_enabled(false, egui::Label::new(thickness_text(pcb.stackup.total_thickness())));
        });
        let copper = pcb.stackup.copper_layers().len();
        ui_kit::prop_row(ui, "Layers", |ui| {
            ui.add_enabled(
                false,
                egui::Label::new(format!("{copper} copper, {}", thickness_text(pcb.stackup.total_thickness()))),
            );
        });
        ui_kit::prop_row(ui, "Stack-up", |ui| {
            let cur = docs
                .stackups
                .iter()
                .find(|(id, _)| Some(*id) == pcb.stackup_doc)
                .map_or("None".to_string(), |(_, n)| n.clone());
            let mut pick = pcb.stackup_doc;
            let picked = ui_kit::combo(ui, "pb_stackup", cur, ui_kit::ComboW::Medium, |ui| {
                let mut c = ui.selectable_value(&mut pick, None, "None").changed();
                for (id, n) in &docs.stackups {
                    c |= ui.selectable_value(&mut pick, Some(*id), n).changed();
                }
                c
            });
            if picked.inner == Some(true) {
                st.board_docs.req = Some(BoardDocReq::Stackup(pick));
                changed = true;
            }
        });
        ui_kit::prop_row(ui, "Rules", |ui| {
            let cur = docs
                .rules
                .iter()
                .find(|(id, _)| Some(*id) == pcb.rules_doc)
                .map_or("None".to_string(), |(_, n)| n.clone());
            let mut pick = pcb.rules_doc;
            let picked = ui_kit::combo(ui, "pb_rules", cur, ui_kit::ComboW::Medium, |ui| {
                let mut c = ui.selectable_value(&mut pick, None, "None").changed();
                for (id, n) in &docs.rules {
                    c |= ui.selectable_value(&mut pick, Some(*id), n).changed();
                }
                c
            });
            if picked.inner == Some(true) {
                st.board_docs.req = Some(BoardDocReq::Rules(pick));
                changed = true;
            }
        });
        ui.add_space(4.0);
    }

    if section_mem(ui, "Board › Origin", "Origin") {
        // Shown from the bottom-left corner, y up; editing it sets the origin.
        let bl = super::origin::bottom_left_corner(pcb);
        let mut p = super::origin::display_origin(pcb);
        if point_row(ui, "pb_origin", "Location (X/Y)", bl, &mut p, mm) {
            pcb.origin = p;
            pcb.origin_set = true;
            changed = true;
        }
        ui_kit::prop_row(ui, "", |ui| {
            if ui_kit::bordered_button(ui, "Set Origin…", 90.0).clicked() {
                super::origin::begin_set(st);
            }
            if ui.add_enabled(pcb.origin_set, egui::Button::new("Reset Origin")).clicked() {
                changed |= super::origin::reset_origin(pcb);
            }
        });
        ui.add_space(4.0);
    }

    if section_mem(ui, "Board › Units & Grid", "Units & Grid") {
        ui_kit::prop_row(ui, "Units", |ui| {
            let mut idx = if mm { 0 } else { 1 };
            let shown = if mm { "mm" } else { "mil" };
            let picked = ui_kit::combo(ui, "pb_units", shown, ui_kit::ComboW::Medium, |ui| {
                let a = ui.selectable_value(&mut idx, 0, "mm").changed();
                let b = ui.selectable_value(&mut idx, 1, "mil").changed();
                a || b
            });
            if picked.inner == Some(true) {
                *units_mm = idx == 0;
            }
        });
        ui_kit::prop_row(ui, "Grid Step", |ui| {
            crate::ui_kit::combo(ui, "pb_grid", fmt_mm(pcb.grid.mm(), mm), crate::ui_kit::ComboW::Medium, |ui| {
                for g in GRID_STEPS {
                    let mut cur = pcb.grid.mm();
                    if ui.selectable_value(&mut cur, g, fmt_mm(g, mm)).changed() {
                        pcb.grid = Nm::from_mm_f32(g);
                        changed = true;
                    }
                }
            });
        });
        ui_kit::prop_row(ui, "Show Grid", |ui| {
            ui.checkbox(&mut st.show_grid, "");
        });
        // The global grid: used outside every zone's area (its step above, its colour here).
        ui_kit::prop_row(ui, "Grid Colour", |ui| {
            let mut c = super::guides::grid_dot_color(pcb);
            if ui_kit::colour_pick(ui, &mut c, egui::color_picker::Alpha::BlendOrAdditive) {
                pcb.grid_color = c.to_srgba_unmultiplied();
                changed = true;
            }
        });
        // Snap To: the label on its own row, the three targets side by side on the next one (Pads & Vias is one).
        ui_kit::prop_row(ui, "Snap To", |_| {});
        ui_kit::in_form(ui, |ui| {
            let items = [("Pads & Vias", pcb.snap_to.pads), ("Grid", pcb.snap_to.grid), ("Guides", pcb.snap_to.guides)];
            let t = &mut pcb.snap_to;
            match ui_kit::chip_row_centred(ui, &items) {
                Some(0) => t.pads = !t.pads,
                Some(1) => t.grid = !t.grid,
                Some(2) => t.guides = !t.guides,
                _ => return,
            }
            changed = true;
        });
        ui_kit::sub_title(ui, "Grids");
        changed |= super::grid_manager::ui(ui, pcb, st, mm);
        ui_kit::sub_title(ui, "Guides");
        changed |= super::guides::guide_manager_ui(ui, pcb, mm);
        ui.add_space(4.0);
    }

    if section_mem(ui, "Board › Board Information", "Board Information") {
        // Nets routed of those with connections, and the open connections (ratsnest lines).
        st.nets.refresh(pcb, st.edit_gen);
        let (mut routed, mut total) = (0, 0);
        for n in &pcb.nets {
            match st.nets.row(n.id).map(|r| r.status) {
                Some(NetStatus::Routed) => {
                    routed += 1;
                    total += 1;
                }
                Some(NetStatus::Partial { .. } | NetStatus::Unrouted) => total += 1,
                _ => {}
            }
        }
        let open = st.rats.lines(pcb, st.edit_gen).len();
        let drc = st.violations.len();
        for (label, value) in board_info(pcb, (routed, total), open, drc) {
            ui_kit::prop_row(ui, label, |ui| {
                if label == "DRC violations" {
                    ui.label(value.clone());
                    if ui_kit::small_bordered_button(ui, "Browse").on_hover_text("Open the Messages pane").clicked() {
                        st.board_docs.req = Some(BoardDocReq::BrowseDrc);
                    }
                } else {
                    ui.add_enabled(false, egui::Label::new(value));
                }
            });
        }
        ui.add_space(4.0);
    }

    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Track, Via};

    #[test]
    fn filter_admits_only_the_kinds_that_are_on() {
        let mut f = [true; 13];
        f[3] = false; // Tracks
        assert!(!filter_allows(&f, PcbSel::Track(0)));
        assert!(filter_allows(&f, PcbSel::Fp(0)));
        assert!(filter_allows(&f, PcbSel::None));
        f[0] = false;
        assert!(!filter_allows(&f, PcbSel::Fp(0)));
        assert!(!filter_allows(&[false; 13], PcbSel::Via(0)));
    }

    #[test]
    fn board_info_counts_the_primitives() {
        let mut pcb = Pcb::default();
        pcb.tracks.push(Track {
            locked: false,
            layer: Layer::Top,
            width: Nm::from_mm(0.2),
            points: vec![],
            net: NetId::NONE,
        });
        pcb.vias.push(Via {
            stitch_area: None,
            locked: false,
            template: None,
            stack: crate::model::ViaStack::Simple,
            hole_tol: [crate::units::Nm::ZERO; 2],
            remove_unused_pads: false,
            connect: crate::model::PadConnect::Rule,
            classes: vec![],
            pos: [Nm::ZERO; 2],
            dia: Nm::from_mm(0.6),
            hole: Nm::from_mm(0.3),
            net: NetId::NONE,
            from: Layer::Top,
            to: Layer::Bottom,
            fill: Default::default(),
            tented: [false; 2],
            backdrill: None,
        });
        let rows = board_info(&pcb, (3, 4), 2, 5);
        let get = |k: &str| rows.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap();
        assert_eq!(get("Components"), "0 top / 0 bottom");
        assert_eq!(get("Nets routed"), "75% (3 of 4)");
        assert_eq!(get("Open connections"), "2");
        assert_eq!(get("Vias"), "1");
        assert_eq!(get("Holes"), "0");
        assert_eq!(get("DRC violations"), "5");
        assert_eq!(
            board_info(&pcb, (0, 0), 0, 0).iter().find(|(n, _)| *n == "Nets routed").unwrap().1,
            "no connections"
        );
    }

    #[test]
    fn a_rename_is_applied_and_an_empty_name_is_refused() {
        let mut p = Project::new("P".into());
        p.docs.push(Document {
            id: 7,
            name: "Old".into(),
            kind: DocKind::Pcb(Box::default()),
        });
        let mut ws = Workspace {
            name: "W".into(),
            projects: vec![p],
            next_id: 20,
            format: WORKSPACE_FORMAT,
        };
        assert_eq!(apply_doc_request(&mut ws, 7, BoardDocReq::Name("  New  ".into())), Ok(true));
        assert_eq!(ws.projects[0].docs[0].name, "New");
        assert_eq!(apply_doc_request(&mut ws, 7, BoardDocReq::Name("   ".into())), Ok(false));
        assert_eq!(ws.projects[0].docs[0].name, "New");
        assert!(
            apply_doc_request(&mut ws, 99, BoardDocReq::Name("X".into())).is_err(),
            "a board outside the project"
        );
    }

    #[test]
    fn thickness_drops_trailing_zeros() {
        assert_eq!(thickness_text(Nm::from_mm(1.6)), "1.6 mm");
        assert_eq!(thickness_text(Nm::from_mm(0.8)), "0.8 mm");
        assert_eq!(thickness_text(Nm::from_mm(2.0)), "2 mm");
    }
}
