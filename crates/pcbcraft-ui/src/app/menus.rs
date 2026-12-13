//! The menu bar and the project right-click menu.
//!
//! Same entries, names, order and shortcuts as the original. Entries this version doesn't
//! do yet are greyed out and marked with a warning sign (`off!`, `sub_menu_off`, `ui_kit::menu_row_todo`);
//! they never run an action. The original's online-only entries are left out.
//! The full list is in MENUS.md and app/docs/UNIMPLEMENTED.md.

use super::grids::grids_menu;
use super::*;
use crate::edit_ops::align::AlignOp;
use crate::ui_kit::{sub_menu, sub_menu_off};

/// Space (px) between a title and each side of its button.
const TOP_MENU_PAD: f32 = 8.0;

/// Width of the button of `title`: its own text plus `TOP_MENU_PAD` on each side, so the gaps between the
/// titles are all the same.
fn top_menu_width(ui: &egui::Ui, title: &str) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text_w = ui.fonts(|f| f.layout_no_wrap(title.to_string(), font, egui::Color32::WHITE).size().x);
    top_menu_width_of(text_w)
}

/// The button width for a title of this text width (px).
fn top_menu_width_of(text_w: f32) -> f32 {
    text_w + 2.0 * TOP_MENU_PAD
}

/// Where the text of a title starts: `TOP_MENU_PAD` px in from the left edge of its button, centred
/// vertically. The text is left-aligned in the box, not centred.
fn title_text_pos(button: egui::Rect) -> egui::Pos2 {
    egui::pos2(button.left() + TOP_MENU_PAD, button.center().y)
}

/// Top-level menu: its title button and the menu it opens.
macro_rules! top_menu {
    ($ui:expr, $title:expr, $body:expr) => {{
        #[allow(unused_mut)]
        let mut body = $body;
        // Long menus scroll instead of running off the bottom of a small window.
        let max_h = ($ui.ctx().screen_rect().height() - 70.0).max(200.0);
        // Each title's button is as wide as its text plus a margin; the text is left-aligned
        // TOP_MENU_PAD px from the left edge of the button.
        let w = top_menu_width($ui, $title);
        $ui.scope(|ui| {
            ui.spacing_mut().button_padding.x = TOP_MENU_PAD;
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                // The button has no text of its own (a Button centres it); the title is painted left-aligned.
                let resp = egui::menu::menu_custom_button(ui, egui::Button::new("").min_size(egui::vec2(w, 0.0)), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(max_h)
                        .min_scrolled_height(max_h)
                        .show(ui, |ui| body(ui));
                })
                .response;
                let color = ui.style().interact(&resp).fg_stroke.color;
                let font = egui::TextStyle::Button.resolve(ui.style());
                ui.painter().text(title_text_pos(resp.rect), egui::Align2::LEFT_CENTER, $title, font, color);
                resp
            })
            .inner
        })
        .inner;
    }};
}

/// One menu row; pushes the action when clicked. The optional last argument says
/// whether the row is available right now (greyed out when it is not).
macro_rules! mi {
    ($ui:expr, $acts:expr, $icon:expr, $text:expr, $keys:expr, $act:expr) => {
        if ui_kit::menu_row($ui, $icon, None, $text, $keys, true) {
            $acts.push($act);
        }
    };
    ($ui:expr, $acts:expr, $icon:expr, $text:expr, $keys:expr, $act:expr, $enabled:expr) => {
        if ui_kit::menu_row($ui, $icon, None, $text, $keys, $enabled) {
            $acts.push($act);
        }
    };
}

/// A menu entry of the original that this version doesn't do yet (greyed, with a hint).
macro_rules! off {
    ($ui:expr, $icon:expr, $text:expr, $keys:expr) => {
        ui_kit::menu_row_off($ui, $icon, $text, $keys)
    };
}

const N: Option<Icon> = None;

/// Edit > Align: the operations, in menu order.
const ALIGN_ITEMS: [(&str, AlignOp); 8] = [
    ("Left", AlignOp::Left),
    ("Right", AlignOp::Right),
    ("Top", AlignOp::Top),
    ("Bottom", AlignOp::Bottom),
    ("Horizontal Centres", AlignOp::HCenter),
    ("Vertical Centres", AlignOp::VCenter),
    ("Distribute Horizontally", AlignOp::DistributeH),
    ("Distribute Vertically", AlignOp::DistributeV),
];

fn i(icon: Icon) -> Option<Icon> {
    Some(icon)
}

fn add_new_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, pi: Option<usize>) {
    let groups: [&[(&str, Icon, NewKind)]; 3] = [
        &[
            ("Schematic", Icon::Sch, NewKind::Sheet),
            ("PCB", Icon::Pcb, NewKind::Pcb),
            ("Bill of Materials", Icon::Bom, NewKind::Bom),
            ("Script", Icon::Script, NewKind::Script),
        ],
        &[
            ("Stack-up", Icon::Stackup, NewKind::Stackup),
            ("Design Rules", Icon::Rules, NewKind::Rules),
            ("Project Library", Icon::ProjectLibrary, NewKind::Library),
            ("Variants", Icon::VariantsDoc, NewKind::Variants),
        ],
        &[
            ("Output Job", Icon::OutJob, NewKind::OutJob),
            ("Drawing", Icon::Drawing, NewKind::Drawing),
            ("Assembly", Icon::Assembly, NewKind::Assembly),
        ],
    ];
    for (g, items) in groups.iter().enumerate() {
        if g > 0 {
            ui.separator();
        }
        for (n, icon, k) in items.iter().copied() {
            let a = match pi {
                Some(pi) => Action::AddTo(pi, k),
                None => Action::New(k),
            };
            mi!(ui, acts, i(icon), n, "", a);
        }
    }
}

/// File > Import: KiCad entries open a path dialog; the board entries (DXF, SES, IDF) need a board open
/// (`board`); the Altium import entries are greyed out.
fn import_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, board: bool) {
    use super::import_menu::BoardImport;
    use super::kicad_files::KicadOp;
    mi!(ui, acts, i(Icon::Open), "KiCad Project...", "", Action::KicadDialog(KicadOp::ImportProject));
    mi!(ui, acts, N, "KiCad Symbol Library...", "", Action::KicadDialog(KicadOp::ImportSymLib));
    mi!(ui, acts, N, "KiCad Footprint Library...", "", Action::KicadDialog(KicadOp::ImportFpLib));
    ui.separator();
    mi!(ui, acts, N, "DXF Graphics...", "", Action::BoardImport(BoardImport::DxfGraphics), board);
    mi!(ui, acts, N, "DXF Board Outline...", "", Action::BoardImport(BoardImport::DxfOutline), board);
    mi!(ui, acts, N, "Specctra Session (SES)...", "", Action::BoardImport(BoardImport::Ses), board);
    mi!(ui, acts, N, "IDF Board...", "", Action::BoardImport(BoardImport::Idf), board);
    ui.separator();
    off!(ui, N, "Altium Project...", "");
    off!(ui, N, "Altium Library...", "");
}

/// File > Export: one flat list in fabrication order. Board entries need a board in the
/// project, schematic entries a sheet; the Altium import entries are greyed out.
fn export_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, project: bool, board: bool, sheet: bool) {
    use super::export_menu::ExportItem;
    use super::kicad_files::KicadOp;
    let job = |k: OutputKind| Action::FileExport(ExportItem::Job(k));
    mi!(ui, acts, N, "Gerber X2", "", job(OutputKind::Gerber), board);
    mi!(ui, acts, N, "Excellon Drill", "", job(OutputKind::Drill), board);
    mi!(ui, acts, N, "ODB++", "", job(OutputKind::Odb), board);
    mi!(ui, acts, N, "IPC-2581", "", job(OutputKind::Ipc2581), board);
    mi!(ui, acts, N, "IPC-D-356 Netlist", "", job(OutputKind::Ipc356), board);
    mi!(ui, acts, i(Icon::Pcb), "Pick and Place", "", job(OutputKind::PickAndPlace), board);
    mi!(ui, acts, i(Icon::Bom), "Bill of Materials", "", job(OutputKind::Bom), project);
    mi!(ui, acts, N, "Test Point Report", "", job(OutputKind::TestPoints), board);
    mi!(ui, acts, N, "Netlist (JSON)", "", job(OutputKind::Netlist { format: "pcbcraft".into() }), sheet);
    mi!(ui, acts, N, "Netlist (CSV)", "", job(OutputKind::Netlist { format: "csv".into() }), sheet);
    mi!(ui, acts, N, "Netlist (SPICE)", "", job(OutputKind::Netlist { format: "spice".into() }), sheet);
    ui.separator();
    mi!(ui, acts, N, "Schematic PDF", "", job(OutputKind::SchematicPdf), sheet);
    mi!(ui, acts, N, "Board PDF", "", job(OutputKind::BoardPdf { layers: vec![] }), board);
    mi!(ui, acts, N, "STEP 3D Model", "", job(OutputKind::Step), board);
    mi!(ui, acts, N, "DXF", "", job(OutputKind::Dxf { layers: vec![] }), board);
    mi!(ui, acts, N, "IDF", "", job(OutputKind::Idf), board);
    mi!(ui, acts, N, "Specctra Design (DSN)", "", Action::FileExport(ExportItem::Dsn), board);
    ui.separator();
    mi!(ui, acts, N, "Component Library", "", Action::LibExport);
    ui.separator();
    mi!(ui, acts, i(Icon::Project), "KiCad Project...", "", Action::KicadDialog(KicadOp::ExportProject));
    mi!(ui, acts, N, "KiCad Library...", "", Action::KicadDialog(KicadOp::ExportLib));
    ui.separator();
    off!(ui, N, "Altium Project...", "");
    off!(ui, N, "Altium Library...", "");
}

impl WorkbenchApp {
    pub(super) fn menu_bar(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let kind = self.kind_tag();
        let (has_sel, can_undo, can_redo, clip_ok) = self.edit_state();
        // A library document (footprint or symbol canvas): its Edit commands go to the canvas (see `edit_ui.rs`),
        // which keeps its own selection and clipboard, so they are always there to run.
        let lib_doc = matches!(self.active_kind(), Some(DocKind::LibDoc(_)));
        let lib_footprint = matches!(self.active_kind(), Some(DocKind::LibDoc(r)) if r.view == LibView::Footprints);
        let (has_sel, clip_ok) = (has_sel || lib_doc, clip_ok || lib_doc);
        let (_, jump_fp, jump_net) = self.pcb_origin_menu_state();
        let pname = self.active_project_name();
        let view3d = self.active.and_then(|id| self.states.get(&id)).map(|s| s.pcb.view3d).unwrap_or(false);
        let recent: Vec<(u64, String)> = self
            .recent_docs
            .iter()
            .filter_map(|id| find_doc(&self.ws, *id).map(|d| (*id, d.name.clone())))
            .collect();
        let groups = self.prefs.recent_groups.clone();
        let tabs: Vec<(u64, String)> = self
            .tabs
            .iter()
            .filter_map(|id| {
                let pi = project_of(&self.ws, *id)?;
                Some((*id, doc_label(&self.ws.projects[pi], find_doc(&self.ws, *id)?)))
            })
            .collect();
        let active = self.active;
        let active_pi = self.active.and_then(|id| project_of(&self.ws, id));
        // What File > Export can write: the project's board and schematic sheet decide which entries are greyed.
        let (project_ok, board_ok, sheet_ok) = match active_pi.map(|pi| &self.ws.projects[pi]) {
            Some(p) => (
                true,
                p.docs.iter().any(|d| matches!(d.kind, DocKind::Pcb(_))),
                p.docs.iter().any(|d| matches!(d.kind, DocKind::Sheet(_))),
            ),
            None => (false, false, false),
        };
        let mem_filled = self.selection_slots_filled();
        let projects: Vec<(usize, String)> = self
            .ws
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| !is_library_items(p))
            .map(|(i, p)| (i, p.name.clone()))
            .collect();

        ui.horizontal_centered(|ui| {
            egui::menu::bar(ui, |ui| {
                // ---------------------------------------------------------- File
                top_menu!(ui, "File", |ui: &mut egui::Ui| {
                    ui.set_min_width(300.0);
                    sub_menu(ui, "New", |ui| {
                        add_new_items(ui, acts, None);
                        ui.separator();
                        mi!(ui, acts, i(Icon::Project), "Project", "", Action::NewProject);
                        mi!(ui, acts, i(Icon::Part), "Component...", "", Action::LibCreate);
                    });
                    mi!(ui, acts, i(Icon::Open), "Open...", "Ctrl+O", Action::OpenDialog);
                    mi!(ui, acts, N, "Close", "Ctrl+F4", Action::CloseActive, active.is_some());
                    ui.separator();
                    mi!(ui, acts, i(Icon::Save), "Save", "Ctrl+S", Action::Save);
                    mi!(ui, acts, N, "Save As...", "", Action::SaveAsDialog);
                    mi!(ui, acts, N, "Save Copy As...", "", Action::SaveCopyDialog);
                    ui.separator();
                    sub_menu(ui, "Import", |ui| import_items(ui, acts, kind == 2));
                    sub_menu(ui, "Export", |ui| export_items(ui, acts, project_ok, board_ok, sheet_ok));
                    mi!(ui, acts, N, "Run Script...", "", Action::RunScript);
                    ui.separator();
                    off!(ui, i(Icon::Print), "Print...", "Ctrl+P");
                    ui.separator();
                    if recent.is_empty() {
                        sub_menu_off(ui, "Recent Documents");
                    } else {
                        sub_menu(ui, "Recent Documents", |ui| {
                            for (id, name) in &recent {
                                mi!(ui, acts, N, name, "", Action::OpenDoc(*id));
                            }
                        });
                    }
                    sub_menu(ui, "Recent Projects", |ui| {
                        for (pi, name) in &projects {
                            mi!(ui, acts, i(Icon::Project), name, "", Action::FocusProject(*pi));
                        }
                    });
                    if groups.is_empty() {
                        sub_menu_off(ui, "Recent Project Groups");
                    } else {
                        sub_menu(ui, "Recent Project Groups", |ui| {
                            for g in &groups {
                                mi!(ui, acts, i(Icon::Workspace), g, "", Action::OpenGroup(PathBuf::from(g)));
                            }
                        });
                    }
                    ui.separator();
                    mi!(ui, acts, N, "Exit", "Alt+F4", Action::Exit);
                });

                // ---------------------------------------------------------- Edit
                // Always there: the entries that need a schematic or a board are greyed out for other documents.
                top_menu!(ui, "Edit", |ui: &mut egui::Ui| {
                    ui.set_min_width(280.0);
                    mi!(
                        ui,
                        acts,
                        i(Icon::Undo),
                        if can_undo { "Undo" } else { "Nothing to Undo" },
                        "Ctrl+Z",
                        Action::Undo,
                        can_undo
                    );
                    mi!(
                        ui,
                        acts,
                        i(Icon::Redo),
                        if can_redo { "Redo" } else { "Nothing to Redo" },
                        "Ctrl+Y",
                        Action::Redo,
                        can_redo
                    );
                    ui.separator();
                    mi!(ui, acts, i(Icon::Cut), "Cut", "Ctrl+X", Action::Cut, has_sel);
                    mi!(ui, acts, i(Icon::Copy), "Copy", "Ctrl+C", Action::Copy, has_sel);
                    mi!(ui, acts, N, "Copy As Text", "", Action::CopyAsText, has_sel);
                    mi!(ui, acts, i(Icon::Paste), "Paste", "Ctrl+V", Action::Paste, clip_ok);
                    mi!(
                        ui,
                        acts,
                        N,
                        "Paste Array...",
                        "Shift+Ctrl+V",
                        Action::PasteArrayDialog,
                        has_sel && (kind == 1 || kind == 2)
                    );
                    ui.separator();
                    // Find and replace work on a schematic and on a board.
                    if kind == 1 || kind == 2 {
                        mi!(ui, acts, i(Icon::Find), "Find Text...", "Ctrl+F", Action::Find(false));
                        mi!(ui, acts, i(Icon::Replace), "Replace Text...", "Ctrl+H", Action::Find(true));
                        mi!(ui, acts, i(Icon::FindNext), "Find Next", "F3", Action::FindNext);
                    } else {
                        off!(ui, i(Icon::Find), "Find Text...", "Ctrl+F");
                        off!(ui, i(Icon::Replace), "Replace Text...", "Ctrl+H");
                        off!(ui, i(Icon::FindNext), "Find Next", "F3");
                    }
                    ui.separator();
                    mi!(ui, acts, N, "Select All", "Ctrl+A", Action::SelectAll, kind == 1 || kind == 2 || lib_doc);
                    mi!(ui, acts, N, "Deselect All", "", Action::Deselect, has_sel);
                    ui.separator();
                    mi!(ui, acts, N, "Delete", "Del", Action::Delete, has_sel);
                    mi!(ui, acts, i(Icon::Copy), "Duplicate", "Ctrl+R", Action::Duplicate, has_sel);
                    mi!(ui, acts, N, "Rotate Selection", "Space", Action::Rotate, has_sel);
                    mi!(ui, acts, N, "Mirror X", "X", Action::MirrorX, has_sel);
                    mi!(ui, acts, N, "Mirror Y", "Y", Action::MirrorY, has_sel);
                    if kind == 1 || kind == 2 {
                        sub_menu(ui, "Align", |ui| {
                            for (name, op) in ALIGN_ITEMS {
                                mi!(ui, acts, N, name, "", Action::Align(op), has_sel);
                            }
                        });
                    } else {
                        sub_menu_off(ui, "Align");
                    }
                    if kind == 2 {
                        sub_menu(ui, "Jump", |ui| {
                            mi!(ui, acts, N, "Location", "", Action::JumpDialog);
                            mi!(ui, acts, N, "Component", "", Action::JumpComponent, jump_fp);
                            mi!(ui, acts, N, "Net", "", Action::JumpNet, jump_net);
                            mi!(ui, acts, N, "Pad", "", Action::JumpDialog);
                        });
                    } else {
                        sub_menu_off(ui, "Jump");
                    }
                    if kind == 1 || kind == 2 {
                        sub_menu(ui, "Selection Memory", |ui| {
                            sub_menu(ui, "Store", |ui| {
                                for slot in 1..=8 {
                                    mi!(ui, acts, N, &format!("Slot {slot}"), "", Action::SelMemStore(slot), has_sel);
                                }
                            });
                            sub_menu(ui, "Recall", |ui| {
                                for slot in 1..=8 {
                                    mi!(ui, acts, N, &format!("Slot {slot}"), "", Action::SelMemRecall(slot), mem_filled.contains(&slot));
                                }
                            });
                            mi!(ui, acts, N, "Clear All", "", Action::SelMemClear(None), !mem_filled.is_empty());
                        });
                    } else {
                        sub_menu_off(ui, "Selection Memory");
                    }
                    ui.separator();
                    mi!(
                        ui,
                        acts,
                        i(Icon::Search),
                        "Find Similar Objects",
                        "Shift+F",
                        Action::FindSimilarDialog,
                        (kind == 1 || kind == 2) && has_sel
                    );
                });

                // ---------------------------------------------------------- View
                top_menu!(ui, "View", |ui: &mut egui::Ui| {
                    ui.set_min_width(270.0);
                    if lib_doc {
                        // Home is Fit All Objects on the schematic and the board too (`shortcuts`).
                        mi!(ui, acts, i(Icon::ZoomArea), "Fit All Objects", "Home", Action::Fit(Fit::Content));
                        mi!(ui, acts, i(Icon::ZoomIn), "Zoom In", "PgUp", Action::Zoom(1.25));
                        mi!(ui, acts, i(Icon::ZoomOut), "Zoom Out", "PgDn", Action::Zoom(0.8));
                        // A footprint has a 3D view (the others are 2D only).
                        if lib_footprint {
                            ui.separator();
                            mi!(ui, acts, N, "2D Layout Mode", "2", Action::View3d(false));
                            mi!(ui, acts, N, "3D Layout Mode", "3", Action::View3d(true));
                        }
                        ui.separator();
                    }
                    if kind == 2 {
                        // View 1: the tab of the assembly that holds the board (greyed when none does).
                        let asm_on = self.active.and_then(|id| self.states.get(&id)).is_some_and(|s| s.pcb.asm_available);
                        if ui_kit::menu_row(ui, None, Some(false), "Assembly View", "1", asm_on) {
                            acts.push(Action::SwitchView(None, crate::pcb::view_switch::BoardView::Assembly));
                        }
                        if ui_kit::menu_row(ui, None, Some(!view3d), "2D Layout Mode", "2", true) {
                            acts.push(Action::View3d(false));
                        }
                        if ui_kit::menu_row(ui, None, Some(view3d), "3D Layout Mode", "3", true) {
                            acts.push(Action::View3d(true));
                        }
                        ui.separator();
                        mi!(ui, acts, i(Icon::ZoomArea), "Fit Document", "Ctrl+0", Action::Fit(Fit::Paper));
                        mi!(ui, acts, N, "Fit All Objects", "Ctrl+PgDn", Action::Fit(Fit::Content));
                    } else if kind == 1 {
                        mi!(ui, acts, N, "Fit Document", "Ctrl+0", Action::Fit(Fit::Paper));
                        mi!(ui, acts, i(Icon::ZoomArea), "Fit All Objects", "Ctrl+PgDn", Action::Fit(Fit::Content));
                    }
                    if kind == 1 || kind == 2 {
                        mi!(ui, acts, i(Icon::Search), "Selected Objects", "", Action::ZoomSelected, has_sel);
                        ui.separator();
                        mi!(ui, acts, i(Icon::ZoomIn), "Zoom In", "PgUp", Action::Zoom(1.25));
                        mi!(ui, acts, i(Icon::ZoomOut), "Zoom Out", "PgDn", Action::Zoom(0.8));
                    }
                    if kind == 2 {
                        mi!(ui, acts, i(Icon::Flip), "Flip Board", "Shift+B", Action::FlipBoard);
                    }
                    if kind == 1 || kind == 2 {
                        ui.separator();
                    }
                    mi!(ui, acts, i(Icon::Screen), "Full Screen", "Alt+F5", Action::FullScreen);
                    ui.separator();
                    sub_menu(ui, "Panels", |ui| {
                        mi!(ui, acts, N, "Projects", "", Action::ShowRight(Pane::Projects));
                        if kind == 2 {
                            mi!(ui, acts, N, "PCB", "", Action::ShowRight(Pane::Pcb));
                        }
                        if active.is_some() {
                            mi!(ui, acts, N, "Properties", "", Action::ShowRight(RightTab::Properties));
                            mi!(ui, acts, N, "Messages", "", Action::ShowRight(RightTab::Messages));
                            mi!(ui, acts, N, "Components", "", Action::ShowRight(RightTab::Components));
                        }
                        if kind == 2 {
                            mi!(ui, acts, N, "View Configuration", "", Action::ShowRight(RightTab::ViewConfig));
                        }
                    });
                    ui.separator();
                    // The same submenu for every document with a grid (schematic, board, symbol and footprint editors).
                    if kind == 1 || kind == 2 || lib_doc {
                        let grid = self.grid_menu(ui.ctx());
                        grids_menu(ui, acts, grid.as_ref());
                    }
                    mi!(ui, acts, N, "Toggle Units", "Q", Action::ToggleUnits);
                });

                // ---------------------------------------------------------- Project
                top_menu!(ui, "Project", |ui: &mut egui::Ui| {
                    ui.set_min_width(320.0);
                    mi!(ui, acts, i(Icon::Validate), &format!("Validate PCB Project {pname}"), "", Action::Compile(None));
                    mi!(ui, acts, N, "Cross Probe Next Message", "Shift+Ctrl+F3", Action::CrossProbeMsg(1));
                    mi!(ui, acts, N, "Cross Probe Previous Message", "Shift+Ctrl+F4", Action::CrossProbeMsg(-1));
                    ui.separator();
                    // The schematic and the board brought in step (they left the board's tool bar).
                    mi!(ui, acts, N, "Update PCB Document", "", Action::UpdatePcb, active_pi.is_some());
                    mi!(ui, acts, N, "Update Schematics", "", Action::UpdateSchematics, active_pi.is_some());
                    ui.separator();
                    sub_menu(ui, "Add New to Project", |ui| add_new_items(ui, acts, None));
                    mi!(
                        ui,
                        acts,
                        i(Icon::AddExisting),
                        "Add Existing to Project...",
                        "",
                        Action::AddExisting(None),
                        active_pi.is_some()
                    );
                    mi!(ui, acts, i(Icon::Open), "Remove from Project...", "", Action::RemoveActive, active.is_some());
                    ui.separator();
                    mi!(ui, acts, N, "Project Documents...", "Ctrl+Alt+O", Action::ProjectDocs);
                    ui.separator();
                    sub_menu(ui, "Library", |ui| project_library_items(ui, acts, active_pi.is_some()));
                    ui.separator();
                    mi!(ui, acts, N, "Close Project Documents", "", Action::CloseProjectDocs(None));
                    mi!(
                        ui,
                        acts,
                        N,
                        "Close Project",
                        "",
                        Action::CloseProject(active_pi.unwrap_or(0)),
                        active_pi.is_some()
                    );
                    ui.separator();
                    mi!(ui, acts, i(Icon::Variant), "Variants...", "", Action::Variants(None));
                    ui.separator();
                    off!(ui, N, "Local History...", "");
                    ui.separator();
                    mi!(ui, acts, N, "Project Packager...", "", Action::ExportProjectZip);
                    ui.separator();
                    mi!(ui, acts, i(Icon::FolderGear), "Project Options...", "", Action::ProjectOptions(None));
                });

                // ---------------------------------------------------------- Window / Help
                top_menu!(ui, "Window", |ui: &mut egui::Ui| {
                    ui.set_min_width(300.0);
                    // Splits are made by dragging the tabs: the Tile and Arrange rows are gone.
                    mi!(ui, acts, i(Icon::CloseAll), "Close All", "", Action::CloseAll, active.is_some());
                    if !tabs.is_empty() {
                        ui.separator();
                        for (id, label) in &tabs {
                            if ui_kit::menu_row(ui, None, Some(active == Some(*id)), label, "", true) {
                                acts.push(Action::OpenDoc(*id));
                            }
                        }
                    }
                });
                top_menu!(ui, "Help", |ui: &mut egui::Ui| {
                    ui.set_min_width(280.0);
                    mi!(ui, acts, N, &format!("New in {APP_NAME}"), "", Action::Help(0));
                    mi!(ui, acts, N, &format!("Exploring {APP_NAME}"), "", Action::Help(1));
                    mi!(ui, acts, N, "Shortcut Keys", "", Action::Help(2));
                    mi!(ui, acts, i(Icon::Mcp), "Connecting an AI Assistant (MCP)", "", Action::McpDialog);
                    ui.separator();
                    mi!(ui, acts, N, "About...", "", Action::About);
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                // MCP status chip: where the original had its online account and Share buttons.
                let (running, clients) = self.mcp_status();
                let chip = ui_kit::mcp_chip(ui, running, clients);
                if chip.clicked() {
                    acts.push(Action::McpDialog);
                }
                ui.add_space(6.0);
                if ui_kit::icon_button(ui, Icon::Gear, "Preferences").clicked() {
                    acts.push(Action::Preferences);
                }
                if ui_kit::icon_button_enabled(ui, Icon::FolderGear, "Project Options", self.has_project()).clicked() {
                    acts.push(Action::ProjectOptions(None));
                }
                if ui_kit::icon_button(ui, Icon::Home, "Close all documents").clicked() {
                    acts.push(Action::CloseAll);
                }
            });
        });
    }

    /// Right-click menu of a project in the Projects panel.
    pub(super) fn project_context_menu(&self, ui: &mut egui::Ui, pi: usize, acts: &mut Vec<Action>) {
        ui.set_min_width(300.0);
        let name = self.ws.projects[pi].name.clone();
        mi!(
            ui,
            acts,
            i(Icon::Validate),
            &format!("Validate PCB Project {name}"),
            "",
            Action::Compile(Some(pi))
        );
        ui.separator();
        sub_menu(ui, "Add New to Project", |ui| add_new_items(ui, acts, Some(pi)));
        mi!(ui, acts, i(Icon::AddExisting), "Add Existing to Project...", "", Action::AddExisting(Some(pi)));
        mi!(ui, acts, N, "Save", "", Action::Save);
        mi!(ui, acts, N, "Rename...", "", Action::Rename(RenameTarget::Project(pi)));
        ui.separator();
        mi!(ui, acts, N, "Close Project Documents", "", Action::CloseProjectDocs(Some(pi)));
        mi!(ui, acts, N, "Close Project", "", Action::CloseProject(pi));
        if let Some(p) = explore_row(ui, self.project_disk_file(pi), "Save the project first") {
            acts.push(Action::Reveal(p));
        }
        ui.separator();
        mi!(ui, acts, i(Icon::Variant), "Variants...", "", Action::Variants(Some(pi)));
        ui.separator();
        off!(ui, N, "Local History...", "");
        ui.separator();
        mi!(ui, acts, N, "Project Packager...", "", Action::ExportProjectZip);
        ui.separator();
        mi!(ui, acts, i(Icon::FolderGear), "Project Options...", "", Action::ProjectOptions(Some(pi)));
    }
}

/// Project > Library: the symbols or footprints the project uses copied into its project library (they left the tool
/// bars), and the update from the libraries. `has_project`: a project is active.
pub(super) fn project_library_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, has_project: bool) {
    ui.set_min_width(280.0);
    mi!(ui, acts, N, "Make Schematic Library", "", Action::MakeLibrary(true), has_project);
    mi!(ui, acts, N, "Make PCB Library", "", Action::MakeLibrary(false), has_project);
    ui.separator();
    mi!(ui, acts, N, "Update From Libraries...", "", Action::UpdateFromLibs(false), has_project);
}

/// The "Explore" row of a file or folder on disk: clicked, it gives back the path to show in the file manager.
/// `None` for the path (nothing on disk yet) disables the row, and hovering it shows `hint`.
pub(super) fn explore_row(ui: &mut egui::Ui, path: Option<PathBuf>, hint: &str) -> Option<PathBuf> {
    let clicked = ui_kit::menu_row_hint(ui, None, "Explore", "", path.is_some(), hint);
    if clicked {
        path
    } else {
        None
    }
}

impl WorkbenchApp {
    /// The project file of project `pi` on disk, as the last save wrote it. None while the project has not been
    /// saved to the workspace path (or its file is gone).
    pub(super) fn project_disk_file(&self, pi: usize) -> Option<PathBuf> {
        let layout = self.disk_layout()?;
        let file = layout.projects.iter().find(|p| p.index == pi)?.file.clone();
        file.exists().then_some(file)
    }

    /// The folder of project `pi` on disk (its files are in it); None while it is not saved.
    pub(super) fn project_disk_dir(&self, pi: usize) -> Option<PathBuf> {
        let layout = self.disk_layout()?;
        let dir = layout.projects.iter().find(|p| p.index == pi)?.dir.clone();
        dir.exists().then_some(dir)
    }

    /// The file of document `doc_id` of project `pi` on disk; None while it is not saved.
    pub(super) fn doc_disk_file(&self, pi: usize, doc_id: u64) -> Option<PathBuf> {
        let layout = self.disk_layout()?;
        let project = layout.projects.iter().find(|p| p.index == pi)?;
        let path = project.docs.iter().find(|d| d.id == doc_id)?.path.clone();
        path.exists().then_some(path)
    }

    /// Where the workspace's files go (the same plan a save uses); None when the workspace has no path yet.
    fn disk_layout(&self) -> Option<crate::project::files::Layout> {
        self.ws_path.as_ref().map(|p| crate::project::files::plan_layout(&self.ws, p))
    }
}

/// The menu of the variant drop-down in the Projects tree: add a variant, rename or remove the current
/// one ([No Variations] cannot be renamed or removed). The changes are applied by the tree.
pub(super) fn variant_menu(ui: &mut egui::Ui, pi: usize, vi: usize, name: &str, ops: &mut Vec<super::panels::TreeOp>) {
    use super::panels::TreeOp;
    ui.set_min_width(200.0);
    ui.weak(name);
    ui.separator();
    if ui_kit::menu_row(ui, None, None, "Add Variant...", "", true) {
        ops.push(TreeOp::Edit(pi, None));
    }
    if ui_kit::menu_row(ui, None, None, "Rename Variant...", "", vi > 0) {
        ops.push(TreeOp::Edit(pi, Some(vi)));
    }
    ui.separator();
    if ui_kit::menu_row(ui, None, None, "Remove Variant", "", vi > 0) {
        ops.push(TreeOp::Remove(pi, vi));
    }
}

// ---------------------------------------------------------------------------------------------
// Menu bodies shared with the document toolbar (`toolbar.rs`). The commands of the old Place,
// Design, Tools, Simulate, Route and Reports menus now live in the toolbar's drop-downs; each
// old menu body is one of these functions.

/// The schematic's Simulate group of the toolbar: both entries are not built yet (greyed).
pub(super) fn sch_simulate_items(ui: &mut egui::Ui) {
    ui.set_min_width(300.0);
    off!(ui, i(Icon::Simulate), "Run Simulation...", "");
    off!(ui, N, "Place Probe", "");
}

// ---- Command groups of the document toolbar (the commands of the old Design, Tools, Simulate,
// Route and Reports menus, split by kind) ----

pub(super) fn sch_annotate_items(ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    ui.set_min_width(300.0);
    mi!(ui, acts, N, "Annotate Schematics Quietly", "", Action::Annotate);
    mi!(ui, acts, N, "Reset Schematic Designators", "", Action::ResetDesignators);
}

/// Library group of the schematic bar: the project's components brought up to date from the libraries. Make
/// Schematic Library is in Project > Library.
pub(super) fn sch_library_items(ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    ui.set_min_width(300.0);
    lib_update_items(ui, acts);
}

/// Update From Libraries... and Update Selected From Libraries... (a schematic part or a board footprint).
fn lib_update_items(ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    mi!(ui, acts, N, "Update From Libraries...", "", Action::UpdateFromLibs(false));
    mi!(ui, acts, N, "Update Selected From Libraries...", "", Action::UpdateFromLibs(true));
}

/// Libraries group of the board bar: the footprints brought up to date from the libraries. Make PCB Library is in
/// Project > Library; Update Schematics and Update PCB are in the Project menu.
pub(super) fn pcb_library_items(ui: &mut egui::Ui, acts: &mut Vec<Action>) {
    ui.set_min_width(300.0);
    lib_update_items(ui, acts);
}

/// Rules group of the board's Active Bar: the rule check first, the rules, and the Live DRC switch (`live`: it is on).
pub(super) fn pcb_rules_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, live: bool) {
    ui.set_min_width(300.0);
    mi!(ui, acts, i(Icon::Drc), "Design Rule Check...", "", Action::Drc);
    ui.separator();
    mi!(ui, acts, N, "Rules...", "", Action::Rules);
    mi!(ui, acts, N, "Rule Wizard...", "", Action::RuleWizard);
    ui.separator();
    if ui_kit::menu_row(ui, None, Some(live), "Live DRC", "", true) {
        acts.push(Action::ToggleOnlineDrc);
    }
}

/// Board Setup group of the board's Active Bar: the Layer Stack Manager, the Classes page, then the rooms.
/// `room_copy`: the selected room can take the format of the other rooms of its sheet.
pub(super) fn pcb_board_setup_items(ui: &mut egui::Ui, acts: &mut Vec<Action>, room_copy: bool) {
    ui.set_min_width(300.0);
    mi!(ui, acts, N, "Layer Stack Manager...", "", Action::LayerStack);
    mi!(ui, acts, N, "Classes...", "", Action::ClassExplorer);
    ui.separator();
    mi!(ui, acts, N, "Copy Room Format...", "", Action::CopyRoomFormat(None), room_copy);
    mi!(ui, acts, i(Icon::FolderGear), "Room Options...", "", Action::ProjectOptionsPage(None, "Rooms"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_title_button_is_its_text_plus_a_margin_on_each_side() {
        assert_eq!(top_menu_width_of(52.5), 52.5 + 2.0 * TOP_MENU_PAD);
        assert_eq!(top_menu_width_of(0.0), 2.0 * TOP_MENU_PAD);
    }

    #[test]
    fn a_title_starts_at_the_same_inset_from_the_left_edge_of_its_box() {
        let button = egui::Rect::from_min_size(egui::pos2(100.0, 10.0), egui::vec2(60.0, 22.0));
        let p = title_text_pos(button);
        assert_eq!(p.x, 100.0 + TOP_MENU_PAD, "left-aligned, not centred");
        assert_eq!(p.y, 21.0, "centred vertically");
        // Every title fits in the box with the same padding on the right as on the left.
        for text_w in [30.0_f32, 52.5, 40.0] {
            let w = top_menu_width_of(text_w);
            let start = title_text_pos(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(w, 22.0))).x;
            assert_eq!(start + text_w + TOP_MENU_PAD, w);
        }
    }

    /// The text the menu bar draws (its title buttons and the rest of the bar), in order.
    fn bar_text(app: &mut WorkbenchApp) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut acts = vec![];
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1200.0, 800.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.menu_bar(ui, &mut acts));
        });
        let mut text = vec![];
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut text));
        text
    }

    #[test]
    fn the_bar_has_edit_for_every_kind_of_document() {
        let mut app = WorkbenchApp::new_headless_demo();
        let kinds = [
            NewKind::Sheet,
            NewKind::Pcb,
            NewKind::Bom,
            NewKind::Script,
            NewKind::Stackup,
            NewKind::Rules,
            NewKind::Library,
            NewKind::Variants,
            NewKind::OutJob,
            NewKind::Drawing,
            NewKind::Assembly,
        ];
        let mut ids: Vec<u64> = kinds.into_iter().map(|k| app.add_doc(0, k)).collect();
        let tpl_id = app.ws.next_id;
        app.ws.next_id += 1;
        app.ws.projects[0].docs.push(crate::model::Document {
            id: tpl_id,
            name: "TitleBlock".into(),
            kind: crate::model::DocKind::SheetTemplate(Box::default()),
        });
        ids.push(tpl_id);
        app.active = None;
        for id in ids.iter().copied().map(Some).chain([None]) {
            app.active = id;
            if let Some(id) = id {
                app.open_doc(id);
            }
            let text = bar_text(&mut app);
            for title in ["File", "Edit", "View", "Project", "Window", "Help"] {
                assert!(text.iter().any(|t| t == title), "{title} missing for document {id:?}");
            }
        }
    }

    #[test]
    fn undo_and_redo_follow_the_active_documents_own_history() {
        let mut app = WorkbenchApp::new_headless_demo();
        // Nothing to undo in a fresh rules document; one entry in its history enables Undo.
        let rules = app.add_doc(0, NewKind::Rules);
        assert_eq!(app.edit_state(), (false, false, false, false));
        app.state(rules).rules_undo.push(Default::default());
        let (_, undo, redo, _) = app.edit_state();
        assert!(undo && !redo, "rules: Undo enabled");
        // A stack-up keeps its flags in the document state.
        let stack = app.add_doc(0, NewKind::Stackup);
        app.state(stack).stack_hist = (false, true);
        let (_, undo, redo, _) = app.edit_state();
        assert!(!undo && redo, "stack-up: Redo enabled");
        // A sheet template keeps its history in the template view.
        let tpl = app.ws.next_id;
        app.ws.next_id += 1;
        app.ws.projects[0].docs.push(crate::model::Document {
            id: tpl,
            name: "TitleBlock".into(),
            kind: crate::model::DocKind::SheetTemplate(Box::default()),
        });
        app.open_doc(tpl);
        crate::app::view_template::record(tpl, Default::default());
        let (_, undo, redo, _) = app.edit_state();
        assert!(undo && !redo, "template: Undo enabled");
        let ctx = egui::Context::default();
        assert!(app.template_history_step(&ctx, tpl, true));
        let (_, undo, redo, _) = app.edit_state();
        assert!(!undo && redo, "template: Undo then Redo enabled");
    }
}
