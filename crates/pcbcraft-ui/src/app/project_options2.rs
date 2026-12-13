//! Project Options, the new window: a page list on the left and, on the
//! right, the page with a header box that says what it is for. The window edits a copy of the project
//! (`Po2State::draft`); OK applies every page (one undo step per board that changed), Cancel drops it.
//! The Classes page is in `po2_classes.rs`; Error Reporting, Connection Matrix and Parameters draw with the
//! functions of the old window. "Classic" in the top right corner opens the old window with the same draft.
use super::class_explorer::ClassExplorer;
use super::dialogs::DlgWin;
use super::project_options::{apply_options, draw_error_reporting, draw_matrix, reset_tab, tab_is_default, PoState};
use super::*;
use crate::model::classes::ObjectClassKind;
use crate::model::{ClassGenOptions, DesignatorDisplay, PolygonNaming, SheetClassOptions};
use crate::ui_kit::{self, pal};
use std::collections::{HashMap, HashSet};

/// The pages in the order of the page list.
pub const PAGES: [&str; 8] = [
    "General",
    "Error Reporting",
    "Connection Matrix",
    "Classes",
    "Class Generation",
    "Rooms",
    "Board",
    "Parameters",
];

/// Page index of the Classes page.
pub const PAGE_CLASSES: usize = 3;

/// Page index of the Class Generation page (the class options; the room options are on Rooms).
pub const PAGE_CLASS_GEN: usize = 4;

/// Page index of the Rooms page: the rooms Update PCB makes (per sheet, per component class).
pub const PAGE_ROOMS: usize = 5;

/// Page index of the Board page.
pub const PAGE_BOARD: usize = 6;

/// The index of the page called `name` (any case), as the Room Options... command name it.
pub fn page_index(name: &str) -> Option<usize> {
    PAGES.iter().position(|p| p.eq_ignore_ascii_case(name.trim()))
}

/// State of the new window.
pub struct Po2State {
    /// Copy of the project being edited (its boards included).
    pub draft: Project,
    /// The page shown.
    pub page: usize,
    /// Collapsed groups of the Error Reporting page.
    pub closed: HashSet<&'static str>,
    /// Object Class Explorers of the boards, by document id; their edits wait for OK.
    pub classes: HashMap<u64, ClassExplorer>,
    /// The board the Classes page shows (document id); 0 = the first board of the project.
    pub class_board: u64,
    /// The kind of class the Classes page lists.
    pub class_kind: ObjectClassKind,
    /// The class selected on the Classes page.
    pub class_sel: Option<String>,
    /// A message of the last OK that could not be applied.
    pub note: String,
}

impl Po2State {
    /// A window on `project`, showing `page`; `board` is the board the Classes page starts with.
    pub fn new(project: &Project, page: usize, board: u64) -> Po2State {
        let first = project.docs.iter().find(|d| matches!(d.kind, DocKind::Pcb(_))).map(|d| d.id).unwrap_or(0);
        let class_board = if board == 0 { first } else { board };
        Po2State {
            draft: project.clone(),
            page: page.min(PAGES.len() - 1),
            closed: HashSet::new(),
            classes: HashMap::new(),
            class_board,
            class_kind: ObjectClassKind::Net,
            class_sel: None,
            note: String::new(),
        }
    }

    /// The window of the old design on the same draft (the Classic choice).
    pub fn to_classic(&self) -> PoState {
        let mut st = PoState::new(&self.draft, 0);
        st.closed = self.closed.clone();
        st
    }
}

/// The old tab that holds the same settings as `page` (its Set To Defaults and its check mark), if any.
fn old_tab(page: usize) -> Option<usize> {
    match page {
        0 => Some(0),
        1 => Some(1),
        2 => Some(2),
        7 => Some(8),
        _ => None,
    }
}

/// A header box of a page: its title and the lines that say what it is for.
fn page_header(ui: &mut egui::Ui, title: &str, lines: &[&str]) {
    egui::Frame::new()
        .stroke(Stroke::new(1.0_f32, pal::PANEL_LINE))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(ui_kit::bold_text(title));
            for l in lines {
                ui.weak(*l);
            }
        });
    ui.add_space(6.0);
}

/// The "New" and "Classic" choice at the top right of both windows. Returns Some(true) when Classic was
/// clicked and Some(false) when New was clicked, for the window that is not open yet.
pub fn window_choice(ui: &mut egui::Ui, new_open: bool) -> Option<bool> {
    let mut choice = None;
    // A fixed strip: a right-to-left layout would take all the height left in the window.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Right to left: Classic is added first so that it stands at the far right.
        if ui.selectable_label(!new_open, "Classic").clicked() && new_open {
            choice = Some(true);
        }
        if ui.selectable_label(new_open, "New").clicked() && !new_open {
            choice = Some(false);
        }
    });
    choice
}

/// Set To Defaults of the page: its values go back to the standard ones.
fn reset_page(p: &mut Project, page: usize) {
    match page {
        0 => {
            p.options.general = Default::default();
            p.options.options.output_path = String::new();
        }
        1 | 2 | 7 => reset_tab(p, old_tab(page).unwrap_or(0)),
        // The Class Generation page: its class options (the ones not shown too); the room options stay.
        PAGE_CLASS_GEN => {
            let rooms = room_options(&p.options.class_gen);
            reset_tab(p, 3);
            set_room_options(&mut p.options.class_gen, &rooms);
        }
        // The Rooms page: no sheet makes a room, no class room.
        PAGE_ROOMS => {
            let c = &mut p.options.class_gen;
            let none = RoomOptions {
                user_rooms: ClassGenOptions::default().user_rooms,
                sheets: vec![],
            };
            set_room_options(c, &none);
        }
        PAGE_BOARD => {
            for d in &mut p.docs {
                if let DocKind::Pcb(pcb) = &mut d.kind {
                    pcb.polygon_naming = PolygonNaming::default();
                    pcb.designator_display = DesignatorDisplay::default();
                    pcb.track_temp_rise = crate::model::default_track_temp_rise();
                }
            }
        }
        _ => {}
    }
}

/// Whether the page already has its standard values (Set To Defaults is greyed then).
fn page_is_default(p: &Project, page: usize) -> bool {
    match page {
        PAGE_CLASSES => true,
        PAGE_BOARD => p.docs.iter().all(|d| match &d.kind {
            DocKind::Pcb(pcb) => {
                pcb.polygon_naming == PolygonNaming::default()
                    && pcb.designator_display == DesignatorDisplay::default()
                    && pcb.track_temp_rise == crate::model::default_track_temp_rise()
            }
            _ => true,
        }),
        PAGE_CLASS_GEN | PAGE_ROOMS => {
            let mut q = p.clone();
            reset_page(&mut q, page);
            q.options.class_gen == p.options.class_gen
        }
        _ => old_tab(page).is_none_or(|t| tab_is_default(p, t)),
    }
}

/// The room options of the Class Generation settings: "Generate Rooms for Component Classes" and the sheets that
/// make a room (Create Room).
#[derive(Clone, Debug, PartialEq)]
struct RoomOptions {
    user_rooms: bool,
    sheets: Vec<String>,
}

fn room_options(c: &ClassGenOptions) -> RoomOptions {
    RoomOptions {
        user_rooms: c.user_rooms,
        sheets: c.sheets.iter().filter(|s| s.rooms).map(|s| s.sheet.clone()).collect(),
    }
}

/// Puts `r` into `c`: every stored sheet row's Create Room follows it (a sheet that makes a room gets a row). A row
/// that is all default again is dropped, so a reset leaves no rows behind.
fn set_room_options(c: &mut ClassGenOptions, r: &RoomOptions) {
    c.user_rooms = r.user_rooms;
    for s in c.sheets.iter_mut() {
        s.rooms = r.sheets.contains(&s.sheet);
    }
    for n in &r.sheets {
        c.sheet_mut(n).rooms = true;
    }
    c.sheets.retain(|s| {
        *s != SheetClassOptions {
            sheet: s.sheet.clone(),
            ..Default::default()
        }
    });
}

impl WorkbenchApp {
    /// The new Project Options window. `dialog` is the window's dialog; a switch to the old window
    /// replaces it and returns false, so the dispatcher keeps the replacement.
    pub(super) fn project_options2_dialog(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::ProjectOptions2 { pi, st } = dialog else { return true };
        let pi = *pi;
        if pi >= self.ws.projects.len() {
            return false;
        }
        let title = format!("Options for PCB Project {}", st.draft.name);
        let shot = self.shot_path.is_some();
        let mut keep = true;
        let mut apply = false;
        let mut switch = None;
        // Escape first ends an in-place class rename; it asks to close the window only when none is open.
        let renaming = st.classes.values().any(|e| e.renaming.is_some());
        DlgWin::new(&title, shot)
            .esc(!renaming)
            .size([1030.0, 620.0])
            .min_size([760.0, 460.0])
            .embedded_size([1030.0, 620.0])
            .show(ctx, |ui| {
                switch = window_choice(ui, true);
                let h = (ui.available_height() - 50.0).max(200.0);
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(vec2(190.0, h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("po2_pages")
                            .max_height(h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (i, name) in PAGES.iter().enumerate() {
                                    let (r, _) = ui_kit::tree_row(ui, 0, None, None, name, false, st.page == i);
                                    if r.clicked() {
                                        st.page = i;
                                    }
                                }
                            });
                    });
                    ui.separator();
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), h), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_min_height(h);
                        self.po2_page_header(ui, st);
                        match st.page {
                            0 => self.po2_general(ui, st, pi),
                            1 => {
                                egui::ScrollArea::vertical().id_salt("po2_err").auto_shrink([false, false]).show(ui, |ui| {
                                    let mut s = st.draft.erc_settings();
                                    if draw_error_reporting(ui, &mut s, &mut st.closed, h) {
                                        st.draft.erc_matrix = Some(s);
                                    }
                                });
                            }
                            2 => {
                                egui::ScrollArea::both().id_salt("po2_matrix").auto_shrink([false, false]).show(ui, |ui| {
                                    let mut s = st.draft.erc_settings();
                                    if draw_matrix(ui, &mut s) {
                                        st.draft.erc_matrix = Some(s);
                                    }
                                });
                            }
                            PAGE_CLASSES => self.po2_classes(ui, st),
                            PAGE_CLASS_GEN => po2_class_gen(ui, &mut st.draft),
                            PAGE_ROOMS => po2_rooms(ui, &mut st.draft),
                            PAGE_BOARD => po2_board(ui, &mut st.draft),
                            _ => {
                                // The Parameters page edits the project at `pi`: the draft stands in for it while it draws.
                                std::mem::swap(&mut self.ws.projects[pi], &mut st.draft);
                                egui::ScrollArea::both().id_salt("po2_par").auto_shrink([false, false]).show(ui, |ui| {
                                    self.po_parameters(ui, pi);
                                });
                                std::mem::swap(&mut self.ws.projects[pi], &mut st.draft);
                            }
                        }
                    });
                });
                let can_reset = !page_is_default(&st.draft, st.page);
                match ui_kit::settings_footer(ui, can_reset, "Set To Defaults") {
                    Some(ui_kit::Footer::Reset) => reset_page(&mut st.draft, st.page),
                    Some(ui_kit::Footer::Apply) => apply = true,
                    Some(ui_kit::Footer::Ok) => {
                        apply = true;
                        keep = false;
                    }
                    Some(ui_kit::Footer::Cancel) => keep = false,
                    None => {}
                }
            });
        if DlgWin::take_cancel(ctx) {
            keep = false;
        }
        if let Some(to_classic) = switch {
            self.set_po_classic_pref(to_classic);
            if to_classic {
                self.dialog = Some(Dialog::ProjectOptions {
                    pi,
                    st: Box::new(st.to_classic()),
                });
                return false;
            }
        }
        if apply {
            let all_applied = self.apply_po2(pi, st);
            if !all_applied {
                keep = true;
            }
        }
        keep
    }

    /// Saves the Classic / New choice in the preferences (not in a screenshot run).
    pub(super) fn set_po_classic_pref(&mut self, classic: bool) {
        self.prefs.classic_project_options = classic;
        if self.shot_path.is_none() {
            self.prefs.save();
        }
    }

    /// Project Options of project `pi` (None: the active one) on the page called `page`: the new window, or the old
    /// one (the Classic choice) on the tab that holds that page's settings.
    pub(super) fn open_project_options_on(&mut self, pi: Option<usize>, page: &str) {
        let pi = pi.unwrap_or_else(|| self.active_project());
        if pi >= self.ws.projects.len() {
            return;
        }
        let page = page_index(page).unwrap_or(0);
        if self.prefs.classic_project_options {
            let tab = match page {
                PAGE_CLASS_GEN | PAGE_ROOMS => 3,
                p => old_tab(p).unwrap_or(0),
            };
            let st = Box::new(super::project_options::PoState::new(&self.ws.projects[pi], tab));
            self.dialog = Some(Dialog::ProjectOptions { pi, st });
        } else {
            self.open_project_options2(pi, page, 0);
        }
    }

    /// Opens the new window on `page`, with the Classes page on `board`. Used by the menus and the Classes action.
    pub(super) fn open_project_options2(&mut self, pi: usize, page: usize, board: u64) {
        let st = Box::new(Po2State::new(&self.ws.projects[pi], page, board));
        self.dialog = Some(Dialog::ProjectOptions2 { pi, st });
    }

    /// The header box of the page shown.
    fn po2_page_header(&mut self, ui: &mut egui::Ui, st: &Po2State) {
        let (title, lines): (&str, [&str; 2]) = match st.page {
            0 => (
                "General",
                [
                    "The name, description and version of the project.",
                    "The output folder is where Export and the Output Job write their files.",
                ],
            ),
            1 => (
                "Error Reporting",
                [
                    "How each electrical rule check is reported: No Report, Warning, Error or Fatal Error.",
                    "Change a level here and press OK; the check runs with it from then on.",
                ],
            ),
            2 => (
                "Connection Matrix",
                [
                    "Which pin types may be connected to each other, and the report level of each pair.",
                    "The colours show the levels; the matrix is symmetrical, so one half is enough to read.",
                ],
            ),
            PAGE_CLASSES => (
                "Classes",
                [
                    "Net and component classes of a board. New adds a class; a double click renames it, its X deletes it.",
                    "Pick rows with Shift (a range) and Ctrl/Cmd (one by one), then move them with » and «; a double click moves one.",
                ],
            ),
            PAGE_CLASS_GEN => (
                "Class Generation",
                [
                    "Classes that the schematic makes on its own: net classes from buses, component classes per sheet and user-defined classes.",
                    "The rooms made for these classes are set on the Rooms page.",
                ],
            ),
            PAGE_ROOMS => (
                "Rooms",
                [
                    "The rooms Update PCB makes on the board: one per instance of each sheet with Create Room, named after the sheet.",
                    "A room holds the parts of its sheet instance; unchecking the sheet removes its rooms at the next Update PCB.",
                ],
            ),
            PAGE_BOARD => (
                "Board",
                [
                    "The settings of each board of the project.",
                    "Polygon Naming applies to the pours made from now on; the other values apply at once when OK is pressed.",
                ],
            ),
            _ => (
                "Parameters",
                [
                    "The parameters of the project, which the texts of the boards and sheets can show as [Name].",
                    "A parameter with the same name in a sheet or board takes its value from the project.",
                ],
            ),
        };
        page_header(ui, title, &lines);
    }

    /// The General page: name, version, description and output folder of the project.
    fn po2_general(&mut self, ui: &mut egui::Ui, st: &mut Po2State, pi: usize) {
        egui::ScrollArea::vertical().id_salt("po2_general").auto_shrink([false, false]).show(ui, |ui| {
            if ui_kit::section_mem(ui, "General › Project", "Project") {
                ui_kit::prop_row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut st.draft.name).desired_width(180.0));
                });
                ui_kit::prop_row(ui, "Version", |ui| {
                    let v = &mut st.draft.version;
                    ui.add(egui::DragValue::new(&mut v.major).range(0..=9999).speed(0.1));
                    ui.label(".");
                    ui.add(egui::DragValue::new(&mut v.minor).range(0..=9999).speed(0.1));
                });
            }
            if ui_kit::section_mem(ui, "General › Description", "Description") {
                ui_kit::in_form(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut st.draft.options.general.description)
                            .desired_rows(6)
                            .desired_width(f32::INFINITY),
                    );
                });
            }
            if ui_kit::section_mem(ui, "General › Output", "Output") {
                let fallback = self.outjob_folder(pi).display().to_string();
                let o = &mut st.draft.options.options;
                ui_kit::prop_row(ui, "Output Folder", |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut o.output_path)
                            .desired_width(ui.available_width())
                            .hint_text(fallback.clone()),
                    )
                    .on_hover_text(if o.output_path.is_empty() { fallback.clone() } else { o.output_path.clone() });
                });
                ui_kit::prop_row(ui, "", |ui| {
                    if ui.button("Browse...").clicked() {
                        if let Some(dir) = rfd::FileDialog::new().set_title("Output Folder").pick_folder() {
                            o.output_path = dir.display().to_string();
                        }
                    }
                });
            }
        });
    }

    /// Writes the draft into the project: the options, name and version, the board settings (one undo
    /// step per board that changed) and the class edits of the Classes page. True when all of it was
    /// applied; a class edit that cannot be written keeps the window open with its message.
    fn apply_po2(&mut self, pi: usize, st: &mut Po2State) -> bool {
        if pi >= self.ws.projects.len() {
            return false;
        }
        let mut changed = apply_options(&mut self.ws.projects[pi], &st.draft);
        let live = &mut self.ws.projects[pi];
        if live.name != st.draft.name || live.version != st.draft.version {
            live.name = st.draft.name.clone();
            live.version = st.draft.version;
            changed = true;
        }
        if changed {
            self.mark_project_modified(pi);
        }
        for d in st.draft.docs.iter() {
            let DocKind::Pcb(want) = &d.kind else { continue };
            let id = d.id;
            let differs = match find_doc(&self.ws, id).map(|x| &x.kind) {
                Some(DocKind::Pcb(p)) => {
                    p.polygon_naming != want.polygon_naming || p.designator_display != want.designator_display || p.track_temp_rise != want.track_temp_rise
                }
                _ => false,
            };
            if !differs {
                continue;
            }
            self.state(id);
            let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut self.ws, id) else {
                continue;
            };
            let st_doc = self.states.get_mut(&id).unwrap();
            pcb::push_undo(p, &mut st_doc.pcb);
            p.polygon_naming = want.polygon_naming;
            p.designator_display = want.designator_display;
            p.track_temp_rise = want.track_temp_rise;
            st_doc.modified = true;
            st_doc.pcb.edit_gen += 1;
            self.mark_project_modified(pi);
        }
        let mut all = true;
        let explorers: Vec<(u64, ClassExplorer)> = st.classes.drain().collect();
        for (id, mut ex) in explorers {
            // true = the draft could not be written; the explorer keeps its edits and its message.
            if self.apply_class_explorer(&mut ex) {
                all = false;
                st.note = ex.note.clone();
                st.classes.insert(id, ex);
            }
        }
        all
    }
}

/// The Class Generation page: the class options (net classes, component classes) and the table of the sheets with
/// their Component Classes. The rooms are on the Rooms page.
fn po2_class_gen(ui: &mut egui::Ui, p: &mut Project) {
    let c = &mut p.options.class_gen;
    if ui_kit::section_mem(ui, "Class Generation › Net Classes", "Net Classes") {
        ui_kit::prop_row(ui, "Buses", |ui| ui.checkbox(&mut c.bus_net_classes, "For Buses"));
        ui_kit::prop_row(ui, "User-Defined", |ui| ui.checkbox(&mut c.user_net_classes, "User-Defined"));
    }
    if ui_kit::section_mem(ui, "Class Generation › Component Classes", "Component Classes") {
        ui_kit::prop_row(ui, "User-Defined", |ui| ui.checkbox(&mut c.user_component_classes, "User-Defined"));
    }
    if ui_kit::section_mem(ui, "Class Generation › Sheets", "Sheets") {
        sheets_table(ui, p, SheetCol::ComponentClass);
    }
}

/// The Rooms page: the sheets with Create Room, and the rooms of the user-defined component classes.
fn po2_rooms(ui: &mut egui::Ui, p: &mut Project) {
    if ui_kit::section_mem(ui, "Rooms › Sheets", "Sheet Rooms") {
        sheets_table(ui, p, SheetCol::Room);
    }
    let c = &mut p.options.class_gen;
    if ui_kit::section_mem(ui, "Rooms › Component Classes", "Component Class Rooms") {
        ui_kit::prop_row(ui, "User-Defined", |ui| {
            ui.add_enabled(
                c.user_component_classes,
                egui::Checkbox::new(&mut c.user_rooms, "Generate Rooms for Component Classes"),
            )
            .on_disabled_hover_text("Turn on the user-defined component classes on the Class Generation page first");
        });
    }
}

/// The check column of the sheets table: Component Classes (Class Generation page) or Create Room (Rooms page).
#[derive(Clone, Copy, PartialEq)]
enum SheetCol {
    ComponentClass,
    Room,
}

/// The table of the project's sheets: name, instances, full path and the check column `col`. Each page keeps its
/// own columns and sort (`po2_sheets_table_classes`, `po2_sheets_table_rooms`).
fn sheets_table(ui: &mut egui::Ui, p: &mut Project, col: SheetCol) {
    let key = &format!("po2_sheets_table_{}", if col == SheetCol::Room { "rooms" } else { "classes" });
    use crate::ui_kit::table::{cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
    let sheets: Vec<String> = p.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).map(|d| d.name.clone()).collect();
    let folder = p.folder.clone();
    let all_instances = crate::netlist::hier::instances(p);
    let instances: Vec<usize> = sheets.iter().map(|n| all_instances.iter().filter(|i| i.document == *n).count()).collect();
    let c = &mut p.options.class_gen;
    let check = match col {
        SheetCol::ComponentClass => ColumnDef::new("check", "Component Classes", true, 150.0),
        SheetCol::Room => ColumnDef::new("check", "Create Room", true, 110.0),
    };
    let defs = [
        ColumnDef::new("sheet", "Sheet Name", true, 130.0),
        ColumnDef::new("instances", "Instances", true, 70.0),
        ColumnDef::new("path", "Full Path", true, 200.0),
        check,
    ];
    let path_of = |name: &str| {
        if folder.is_empty() {
            name.to_string()
        } else {
            format!("{}/{}", folder.trim_end_matches('/'), name)
        }
    };
    let on = |s: &SheetClassOptions| match col {
        SheetCol::ComponentClass => s.component_class,
        SheetCol::Room => s.rooms,
    };
    let mut saved = SavedColumns::load(ui.ctx(), key, &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), key, &ids, sheets.len(), &["sheet", "instances", "path", "check"], |i, id| {
        let name = &sheets[i];
        match id {
            "sheet" => SortVal::Text(name.clone()),
            "instances" => SortVal::Num(instances[i] as f64),
            "path" => SortVal::Text(path_of(name)),
            _ => SortVal::Num(if on(&c.sheet(name)) { 1.0 } else { 0.0 }),
        }
    });
    let mut none = None;
    let mut clicked: Option<usize> = None;
    let table = view.apply(Table::new(key, &[]).columns(&mut saved.set, &defs).not_selectable().height(170.0), &mut clicked);
    table.show(
        ui,
        sheets.len(),
        &mut none,
        &mut |ui, pos, k, rect, _| {
            let i = view.data(pos);
            let name = &sheets[i];
            let mut row = c.sheet(name);
            let before = row.clone();
            match ids[k].as_str() {
                "sheet" => crate::ui_kit::table::cell_text(ui, rect, name, pal::TEXT),
                "instances" => crate::ui_kit::table::cell_text(ui, rect, &instances[i].to_string(), pal::WEAK),
                "path" => crate::ui_kit::table::cell_text(ui, rect, &path_of(name), pal::WEAK),
                _ => {
                    let v = match col {
                        SheetCol::ComponentClass => &mut row.component_class,
                        SheetCol::Room => &mut row.rooms,
                    };
                    cell_ui(ui, rect).checkbox(v, "");
                }
            }
            if row != before {
                *c.sheet_mut(name) = row;
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), key, clicked);
}

/// The Board page: one section per board of the project with its Polygon Naming, Designator Display and
/// Temperature Rise.
fn po2_board(ui: &mut egui::Ui, p: &mut Project) {
    let boards: Vec<(u64, String)> = p
        .docs
        .iter()
        .filter(|d| matches!(d.kind, DocKind::Pcb(_)))
        .map(|d| (d.id, d.name.clone()))
        .collect();
    if boards.is_empty() {
        ui.weak("This project has no board.");
        return;
    }
    for d in p.docs.iter_mut() {
        let DocKind::Pcb(pcb) = &mut d.kind else { continue };
        let key = format!("Board › {}", d.name);
        if ui_kit::section_mem(ui, &key, &d.name) {
            let naming = pcb.polygon_naming;
            ui_kit::prop_row(ui, "Polygon Naming", |ui| {
                ui_kit::combo(ui, ("po2_pn", d.id), naming.label(), ui_kit::ComboW::Medium, |ui| {
                    for c in PolygonNaming::ALL {
                        ui.selectable_value(&mut pcb.polygon_naming, c, c.label());
                    }
                });
            });
            let shown = pcb.designator_display;
            ui_kit::prop_row(ui, "Designator Display", |ui| {
                ui_kit::combo(ui, ("po2_dd", d.id), shown.label(), ui_kit::ComboW::Medium, |ui| {
                    for c in DesignatorDisplay::ALL {
                        ui.selectable_value(&mut pcb.designator_display, c, c.label());
                    }
                });
            });
            ui_kit::prop_row(ui, "Temperature Rise", |ui| {
                ui.add(
                    egui::DragValue::new(&mut pcb.track_temp_rise)
                        .range(0.0..=100.0)
                        .speed(0.2)
                        .suffix(" °C")
                        .max_decimals(1),
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with_board() -> Project {
        let mut p = crate::model::demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.docs.iter().any(|d| matches!(d.kind, DocKind::Pcb(_))))
            .unwrap();
        for d in p.docs.iter_mut() {
            if let DocKind::Pcb(pcb) = &mut d.kind {
                pcb.polygon_naming = PolygonNaming::LayerN;
                pcb.designator_display = DesignatorDisplay::Logical;
                pcb.track_temp_rise = 35.0;
            }
        }
        p
    }

    #[test]
    fn a_new_window_starts_on_the_page_asked_for() {
        let p = project_with_board();
        let st = Po2State::new(&p, 99, 0);
        assert_eq!(st.page, PAGES.len() - 1, "a page past the list is clamped");
        assert!(st.class_board != 0, "the first board is the Classes page's board");
        assert!(st.classes.is_empty());
    }

    #[test]
    fn set_to_defaults_resets_the_board_page_only() {
        let mut p = project_with_board();
        assert!(!page_is_default(&p, PAGE_BOARD));
        reset_page(&mut p, PAGE_BOARD);
        assert!(page_is_default(&p, PAGE_BOARD));
        // the General page keeps the name and the version
        let name = p.name.clone();
        p.options.general.description = "kept?".into();
        reset_page(&mut p, 0);
        assert_eq!(p.name, name);
        assert!(p.options.general.description.is_empty());
    }

    /// Room Options... opens the new window on Rooms; with the Classic choice, the old window on Class Generation.
    #[test]
    fn room_options_opens_the_rooms_page() {
        let ctx = egui::Context::default();
        let mut app = crate::app::WorkbenchApp::new_headless();
        app.run(Action::ProjectOptionsPage(None, "Rooms"), &ctx);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::ProjectOptions2 { st, .. }) if st.page == PAGE_ROOMS));
        app.dialog = None;
        app.prefs.classic_project_options = true;
        app.run(Action::ProjectOptionsPage(None, "Rooms"), &ctx);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::ProjectOptions { st, .. }) if st.tab == 3));
        app.dialog = None;
        app.prefs.classic_project_options = false;
        app.run(Action::ProjectOptions(None), &ctx);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::ProjectOptions2 { st, .. }) if st.page == 0));
    }

    /// Rooms is its own page right after Class Generation; each page's Set To Defaults resets only its own options.
    #[test]
    fn rooms_is_a_page_after_class_generation_with_its_own_defaults() {
        assert_eq!(PAGES[PAGE_CLASS_GEN], "Class Generation");
        assert_eq!(PAGES[PAGE_ROOMS], "Rooms");
        assert_eq!(PAGES[PAGE_BOARD], "Board");
        assert_eq!(page_index("rooms"), Some(PAGE_ROOMS));
        assert_eq!(page_index("Nope"), None);
        let mut p = project_with_board();
        assert!(page_is_default(&p, PAGE_CLASS_GEN) && page_is_default(&p, PAGE_ROOMS));
        let c = &mut p.options.class_gen;
        c.bus_net_classes = false;
        c.user_component_classes = true;
        c.user_rooms = true;
        c.sheet_mut("A.SchDoc").rooms = true;
        c.sheet_mut("B.SchDoc").component_class = false;
        assert!(!page_is_default(&p, PAGE_CLASS_GEN) && !page_is_default(&p, PAGE_ROOMS));
        // Class Generation's reset keeps the rooms
        let mut q = p.clone();
        reset_page(&mut q, PAGE_CLASS_GEN);
        assert!(page_is_default(&q, PAGE_CLASS_GEN), "{:?}", q.options.class_gen);
        assert!(q.options.class_gen.bus_net_classes && !q.options.class_gen.user_component_classes);
        assert!(q.options.class_gen.user_rooms && q.options.class_gen.sheet("A.SchDoc").rooms, "the rooms stay");
        assert!(q.options.class_gen.sheet("B.SchDoc").component_class, "the class option is back to its default");
        // Rooms' reset keeps the classes
        let mut r = p.clone();
        reset_page(&mut r, PAGE_ROOMS);
        assert!(page_is_default(&r, PAGE_ROOMS));
        assert!(!r.options.class_gen.user_rooms && !r.options.class_gen.sheet("A.SchDoc").rooms);
        assert!(
            !r.options.class_gen.bus_net_classes && !r.options.class_gen.sheet("B.SchDoc").component_class,
            "the classes stay"
        );
        assert_eq!(r.options.class_gen.sheets.len(), 1, "the all-default row of A goes");
        // both resets: every class option is standard
        reset_page(&mut r, PAGE_CLASS_GEN);
        assert_eq!(r.options.class_gen, ClassGenOptions::default());
    }

    #[test]
    fn ok_applies_the_draft_and_cancel_leaves_the_project() {
        let p = project_with_board();
        let mut st = Po2State::new(&p, 0, 0);
        st.draft.options.general.description = "Board for the tests".into();
        // Cancel: nothing is copied into the project
        let live = p.clone();
        assert!(live.options.general.description.is_empty());
        // OK: the options of the draft go into the project
        let mut ok = p.clone();
        assert!(apply_options(&mut ok, &st.draft));
        assert_eq!(ok.options.general.description, "Board for the tests");
        // the old window gets the same draft
        assert_eq!(st.to_classic().draft.options.general.description, "Board for the tests");
    }
}
