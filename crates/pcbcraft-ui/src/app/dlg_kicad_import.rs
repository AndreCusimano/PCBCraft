//! File > Import > KiCad Project...: the KiCad Import Wizard. The path dialog runs `import_plan::analyze`, and
//! this dialog shows the plan in five pages (Components, Power Ports, Page Layout, Stack-up, Summary); the
//! choices made here go back into the plan, and Import runs `import_plan::apply` and adds the project the way
//! the plain import does (`add_imported_project`). "Import without review" keeps the one-shot import.

use super::dlg_teardrops::hint;
use super::*;
use crate::interop::kicad::import_plan::{
    self as ip, refresh_symbol_states, ApplyReport, Candidate, CompChoice, CompRow, ImportPlan, LibContext, PageChoice, PinFit, PowerChoice, PowerRow,
    StackChoice, SymbolMode, SUGGEST_MIN,
};
#[cfg(test)]
use crate::interop::kicad::import_plan::{PageRow, StackRow};
use crate::library::Library;
use crate::project::template::{check_project_name, project_names};
use crate::ui_kit::table::{cell_combo, cell_ui, clipped_cell, ColumnDef, SavedColumns, Table};

/// The page names of the step bar, in order (page 4, the stack-up, is skipped when the project has no board).
const PAGES: [&str; 6] = ["Components", "Schematic", "Power Ports", "Page Layout", "Stack-up", "Summary"];
const STACK_PAGE: usize = 4;
const SUMMARY_PAGE: usize = 5;
/// Most library names listed under a "Search library..." field at once.
const SEARCH_LIMIT: usize = 40;

/// The status of a component row: Found (a library component with the same pins and pads), Suggested (another
/// library component), New (a component created from the KiCad one), Project only (kept in the project).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Found,
    Suggested,
    New,
    ProjectOnly,
}

impl Status {
    pub(super) fn label(self) -> &'static str {
        match self {
            Status::Found => "Found",
            Status::Suggested => "Suggested",
            Status::New => "New",
            Status::ProjectOnly => "Project only",
        }
    }
}

/// The status filter of the components table: None shows every row.
pub(super) type Filter = Option<Status>;

/// The statuses the filter chips offer, in order (after "All").
const FILTERS: [Filter; 5] = [None, Some(Status::Found), Some(Status::Suggested), Some(Status::New), Some(Status::ProjectOnly)];

fn filter_label(f: Filter) -> &'static str {
    match f {
        None => "All",
        Some(s) => s.label(),
    }
}

/// The status of a component row, from its choice (a library component scoring 100 is Found).
pub(super) fn comp_status(row: &CompRow) -> Status {
    match &row.choice {
        CompChoice::UseLibrary { library, component } => {
            let score = row
                .candidates
                .iter()
                .find(|c| c.name == *component && c.library == *library)
                .map_or(0, |c| c.score);
            if score == 100 {
                Status::Found
            } else {
                Status::Suggested
            }
        }
        CompChoice::CreateNew { .. } => Status::New,
        CompChoice::KeepInProject => Status::ProjectOnly,
    }
}

/// How many rows have the status `filter` (every row for None).
pub(super) fn count_status(rows: &[CompRow], filter: Filter) -> usize {
    rows.iter().filter(|r| filter.is_none_or(|f| comp_status(r) == f)).count()
}

/// Whether a component row matches the search text: its KiCad symbol, footprint, value or a designator contains it
/// (case ignored). An empty search matches every row.
pub(super) fn comp_matches(row: &CompRow, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    [row.lib_id.as_str(), row.footprint.as_str(), row.value.as_str()]
        .iter()
        .any(|s| s.to_lowercase().contains(&q))
        || row.designators.iter().any(|d| d.to_lowercase().contains(&q))
}

/// The library components whose name contains `query` (case ignored), as (library, name), at most `limit`.
pub(super) fn lib_matches<'a>(catalog: &'a [(String, String)], query: &str, limit: usize) -> Vec<&'a (String, String)> {
    let q = query.trim().to_lowercase();
    catalog.iter().filter(|(_, n)| n.to_lowercase().contains(&q)).take(limit).collect()
}

/// How many choices of the plan still need a name or a library before the plan can be applied (Import is off
/// while this is not zero).
pub(super) fn unresolved(plan: &ImportPlan) -> usize {
    let mut n = 0;
    for r in &plan.components {
        n += match &r.choice {
            CompChoice::UseLibrary { component, .. } => usize::from(component.is_empty()),
            CompChoice::CreateNew { library, name, .. } => usize::from(library.is_empty() || name.trim().is_empty()),
            CompChoice::KeepInProject => 0,
        };
    }
    for p in &plan.powers {
        n += match &p.choice {
            PowerChoice::UsePort { name } => usize::from(name.is_empty()),
            PowerChoice::CreateNew { library, name } => usize::from(library.is_empty() || name.trim().is_empty()),
            PowerChoice::KeepInProject => 0,
        };
    }
    n += match &plan.page.choice {
        PageChoice::UseLibrary { name, .. } => usize::from(name.is_empty()),
        PageChoice::ImportWks { path, library, name } => usize::from(path.as_os_str().is_empty() || library.is_empty() || name.trim().is_empty()),
        PageChoice::Builtin => 0,
    };
    if let Some(s) = &plan.stackup {
        n += match &s.choice {
            StackChoice::UseLibrary { name, .. } => usize::from(name.is_empty()),
            StackChoice::SaveNew { library, name, .. } => usize::from(library.is_empty() || name.trim().is_empty()),
            StackChoice::KeepImported => 0,
        };
    }
    n
}

/// The part of a KiCad `lib_id` after the colon ("myResistor:R_10k" gives "R_10k").
fn symbol_name(lib_id: &str) -> String {
    lib_id.split_once(':').map_or(lib_id, |(_, n)| n).to_string()
}

/// The library components of every library under `root` as (library, name), sorted by name.
fn load_catalog(root: &std::path::Path) -> Vec<(String, String)> {
    let mut out = vec![];
    for lib in crate::library_set::scan(root) {
        let items = Library::load_readonly(root.join(&lib)).items;
        out.extend(items.into_iter().map(|c| (lib.clone(), c.name)));
    }
    out.sort_by_key(|(l, n)| (n.to_lowercase(), l.clone()));
    out
}

/// The catalog of one open library (the search of a wizard that does not read the folders).
fn lib_catalog(lib: &Library) -> Vec<(String, String)> {
    let name = lib.name();
    lib.items.iter().map(|c| (name.clone(), c.name.clone())).collect()
}

/// Label of a candidate or a choice: "name — library" (the library is left out for built-in items).
fn item_label(name: &str, library: &str) -> String {
    if library.is_empty() {
        name.to_string()
    } else {
        format!("{name} — {library}")
    }
}

fn candidate_label(c: &Candidate) -> String {
    format!("{} — {}% — {}", item_label(&c.name, &c.library), c.score, c.reason)
}

/// Accepts the best candidate of every row that has one scoring at least `SUGGEST_MIN`.
fn accept_suggestions(rows: &mut [CompRow]) {
    for r in rows.iter_mut() {
        if let Some(best) = r.candidates.first().filter(|c| c.score >= SUGGEST_MIN) {
            r.choice = CompChoice::UseLibrary {
                library: best.library.clone(),
                component: best.name.clone(),
            };
        }
    }
}

/// Puts every row that is not in a library (New or Project only) into `library` as a new component.
fn create_missing(rows: &mut [CompRow], library: &str) {
    for r in rows.iter_mut() {
        if matches!(comp_status(r), Status::New | Status::ProjectOnly) {
            let (name, category) = match &r.choice {
                CompChoice::CreateNew { name, category, .. } => (name.clone(), category.clone()),
                _ => (symbol_name(&r.lib_id), String::new()),
            };
            r.choice = CompChoice::CreateNew {
                library: library.to_string(),
                name,
                category,
            };
        }
    }
}

/// Keeps every row that is not in a library (New or Project only) in the project.
fn keep_missing(rows: &mut [CompRow]) {
    for r in rows.iter_mut() {
        if matches!(comp_status(r), Status::New | Status::ProjectOnly) {
            r.choice = CompChoice::KeepInProject;
        }
    }
}

/// What a button of the wizard asks for, applied after the dialog is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    None,
    Back,
    Next,
    Goto(usize),
    Import,
    ImportPlain,
    Cancel,
}

/// The wizard's state: the plan being reviewed, the libraries it can write to, the page shown.
pub(super) struct Wizard {
    pub(super) plan: ImportPlan,
    pub(super) ctx: LibContext,
    /// (library, component name) of every library component, for the "Search library..." fields.
    catalog: Vec<(String, String)>,
    page: usize,
    comp_filter: Filter,
    comp_query: String,
    comp_sel: Option<usize>,
    bulk_lib: usize,
    /// The sheet shown in the Schematic page's thumbnail (an index of `plan.sheets`).
    sheet_sel: usize,
    /// Name of the project to make (`.PrjPcb` optional), and its folder ("" = the workspace folder).
    pub(super) dest_name: String,
    pub(super) dest_folder: String,
}

impl Wizard {
    pub(super) fn new(plan: ImportPlan, ctx: LibContext, catalog: Vec<(String, String)>, dest_name: String, dest_folder: String) -> Self {
        Self {
            plan,
            ctx,
            catalog,
            page: 0,
            comp_filter: None,
            comp_query: String::new(),
            comp_sel: None,
            bulk_lib: 0,
            sheet_sel: 0,
            dest_name,
            dest_folder,
        }
    }

    fn has_stack(&self) -> bool {
        self.plan.stackup.is_some()
    }

    /// The page after `from`, skipping the stack-up page when there is no board.
    fn next_page(&self, from: usize) -> Option<usize> {
        let mut p = from + 1;
        if p == STACK_PAGE && !self.has_stack() {
            p += 1;
        }
        (p < PAGES.len()).then_some(p)
    }

    /// The page before `from`, skipping the stack-up page when there is no board.
    fn prev_page(&self, from: usize) -> Option<usize> {
        let mut p = from.checked_sub(1)?;
        if p == STACK_PAGE && !self.has_stack() {
            p = p.checked_sub(1)?;
        }
        Some(p)
    }
}

#[cfg(test)]
/// Owned strings of string literals.
fn strs(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
/// A hand-made plan for the tests of the layout (not read from any KiCad file).
pub(super) fn demo_plan() -> ImportPlan {
    let cand = |name: &str, library: &str, score: u8, reason: &str| Candidate {
        name: name.into(),
        library: library.into(),
        score,
        reason: reason.into(),
    };
    ImportPlan {
        pro: PathBuf::from("/Projects/Demo/Demo.kicad_pro"),
        name: "Demo".into(),
        libraries: vec!["PCBCraft".into(), "Project Parts".into()],
        components: vec![
            CompRow {
                lib_id: "Device:R".into(),
                footprint: "Resistor_SMD:R_0603_1608Metric".into(),
                designators: strs(&["R1", "R2", "R3", "R10"]),
                value: "10k".into(),
                pins: 2,
                pads: 2,
                candidates: vec![cand("Resistor", "PCBCraft", 100, "same name, same 2 pins and pads")],
                choice: CompChoice::UseLibrary {
                    library: "PCBCraft".into(),
                    component: "Resistor".into(),
                },
                symbol: SymbolMode::Library,
                pins_differ: false,
                kicad_pins: vec![],
                fit: ip::PinFit::Identical,
            },
            CompRow {
                lib_id: "Device:C_Small".into(),
                footprint: "Capacitor_SMD:C_0603_1608Metric".into(),
                designators: strs(&["C1", "C2"]),
                value: "100n".into(),
                pins: 2,
                pads: 2,
                candidates: vec![cand("Capacitor", "PCBCraft", 70, "other name, same 2 pins and pads")],
                choice: CompChoice::UseLibrary {
                    library: "PCBCraft".into(),
                    component: "Capacitor".into(),
                },
                symbol: SymbolMode::Kicad,
                pins_differ: true,
                kicad_pins: vec![],
                fit: PinFit::Transform {
                    scale: 2.0,
                    rot: 0,
                    mirror_x: false,
                    mirror_y: false,
                    offset: [0.0, 0.0],
                },
            },
            CompRow {
                lib_id: "Device:R_Generic".into(),
                footprint: "Resistor_SMD:R_0805_2012Metric".into(),
                designators: strs(&["R5"]),
                value: "22R".into(),
                pins: 2,
                pads: 2,
                candidates: vec![cand("Resistor", "PCBCraft", 65, "other name, pins differ: 2 vs 2")],
                choice: CompChoice::UseLibrary {
                    library: "PCBCraft".into(),
                    component: "Resistor".into(),
                },
                symbol: SymbolMode::Kicad,
                pins_differ: true,
                kicad_pins: vec![],
                fit: PinFit::Different,
            },
            CompRow {
                lib_id: "MyParts:ESP32-WROOM-32".into(),
                footprint: "RF_Module:ESP32-WROOM-32".into(),
                designators: strs(&["U1"]),
                value: "ESP32-WROOM-32".into(),
                pins: 41,
                pads: 41,
                candidates: vec![],
                choice: CompChoice::CreateNew {
                    library: "PCBCraft".into(),
                    name: "ESP32-WROOM-32".into(),
                    category: "Microcontroller".into(),
                },
                symbol: SymbolMode::Library,
                pins_differ: false,
                kicad_pins: vec![],
                fit: ip::PinFit::Identical,
            },
            CompRow {
                lib_id: "Connector:USB_C_Receptacle".into(),
                footprint: "Connector_USB:USB_C_Receptacle_GCT_USB4085".into(),
                designators: strs(&["J1"]),
                value: "USB_C".into(),
                pins: 16,
                pads: 16,
                candidates: vec![cand("USB-C 16P", "Project Parts", 45, "pins differ: 24 vs 16")],
                choice: CompChoice::KeepInProject,
                symbol: SymbolMode::Library,
                pins_differ: false,
                kicad_pins: vec![],
                fit: ip::PinFit::Identical,
            },
        ],
        powers: vec![
            PowerRow {
                lib_id: "power:GND".into(),
                net: "GND".into(),
                count: 12,
                candidates: vec![cand("GND", "", 100, "same name, same pin")],
                choice: PowerChoice::UsePort { name: "GND".into() },
                detected: false,
            },
            PowerRow {
                lib_id: "power:+3V3".into(),
                net: "+3V3".into(),
                count: 4,
                candidates: vec![],
                choice: PowerChoice::CreateNew {
                    library: "PCBCraft".into(),
                    name: "+3V3".into(),
                },
                detected: true,
            },
        ],
        page: PageRow {
            paper: "A4".into(),
            drawing_sheet: "kicad-embed://Drawing.kicad_wks".into(),
            title_block: vec![
                ("title".into(), "Demo board".into()),
                ("date".into(), "2026-11-29".into()),
                ("rev".into(), "B".into()),
                ("company".into(), "Example Ltd".into()),
                ("comment1".into(), "Prototype".into()),
            ],
            candidates: vec![
                cand("A4 Assembly+Fab", "PCBCraft", 80, "same paper, 4 title fields"),
                cand("A4 Basic", "PCBCraft", 55, "same paper"),
            ],
            choice: PageChoice::UseLibrary {
                library: "PCBCraft".into(),
                name: "A4 Assembly+Fab".into(),
            },
        },
        stackup: Some(StackRow {
            copper: 4,
            thickness_mm: 1.6,
            summary: vec![
                "Top solder mask 0.02 mm".into(),
                "Top copper 0.035 mm".into(),
                "Prepreg 7628 0.2104 mm Dk 4.4".into(),
                "Core 0.36 mm Dk 4.6".into(),
                "Bottom copper 0.035 mm".into(),
            ],
            candidates: vec![
                cand("FR4 4L 1.6mm", "PCBCraft", 90, "same copper count, thickness 1.6 mm"),
                cand("FR4 2L 1.6mm", "PCBCraft", 40, "copper count differs: 2 vs 4"),
            ],
            choice: StackChoice::UseLibrary {
                library: "PCBCraft".into(),
                name: "FR4 4L 1.6mm".into(),
            },
        }),
        warnings: vec![
            "Symbol MyParts:ESP32-WROOM-32 has a unit 2 that is not used".into(),
            "Footprint RF_Module:ESP32-WROOM-32 has a keep-out zone (ignored)".into(),
        ],
        sheet_scale: 1.0,
        scale_suggestion: Some(2.0),
        sheets: vec![
            ip::SheetPreview {
                name: "Main.SchDoc".into(),
                paper: "A4".into(),
                parts: vec![
                    ip::PreviewPart {
                        designator: "R1".into(),
                        lib_id: "Device:R".into(),
                        footprint: "Resistor_SMD:R_0603_1608Metric".into(),
                        rect: [[60.0, 60.0], [70.0, 80.0]],
                    },
                    ip::PreviewPart {
                        designator: "C1".into(),
                        lib_id: "Device:C_Small".into(),
                        footprint: "Capacitor_SMD:C_0603_1608Metric".into(),
                        rect: [[120.0, 60.0], [135.0, 85.0]],
                    },
                    ip::PreviewPart {
                        designator: "R5".into(),
                        lib_id: "Device:R_Generic".into(),
                        footprint: "Resistor_SMD:R_0805_2012Metric".into(),
                        rect: [[200.0, 60.0], [212.0, 80.0]],
                    },
                ],
                wires: vec![
                    vec![[70.0, 70.0], [120.0, 70.0]],
                    vec![[135.0, 70.0], [200.0, 70.0]],
                    vec![[65.0, 80.0], [65.0, 140.0], [300.0, 140.0]],
                ],
                extent: Some(([55.0, 55.0], [305.0, 145.0])),
            },
            ip::SheetPreview {
                name: "MCU.SchDoc".into(),
                paper: "A4".into(),
                parts: vec![
                    ip::PreviewPart {
                        designator: "U1".into(),
                        lib_id: "MyParts:ESP32-WROOM-32".into(),
                        footprint: "RF_Module:ESP32-WROOM-32".into(),
                        rect: [[300.0, 100.0], [420.0, 260.0]],
                    },
                    ip::PreviewPart {
                        designator: "J1".into(),
                        lib_id: "Connector:USB_C_Receptacle".into(),
                        footprint: "Connector_USB:USB_C_Receptacle_GCT_USB4085".into(),
                        rect: [[120.0, 150.0], [200.0, 230.0]],
                    },
                ],
                wires: vec![vec![[200.0, 190.0], [300.0, 190.0]]],
                extent: Some(([115.0, 95.0], [640.0, 265.0])),
            },
        ],
    }
}

impl WorkbenchApp {
    /// Opens the wizard on the plan of the KiCad project `pro` (the path dialog's "KiCad Project..." import).
    pub(super) fn kicad_open_import_wizard(&mut self, pro: &std::path::Path) {
        let ctx = LibContext {
            root: self.lib.dir.parent().map(std::path::Path::to_path_buf).unwrap_or_default(),
            active: self.lib.name(),
            persist: self.lib.persist,
        };
        match ip::analyze(pro, &ctx) {
            Ok(plan) => {
                let catalog = if ctx.persist { load_catalog(&ctx.root) } else { lib_catalog(&self.lib) };
                let (name, folder) = (plan.name.clone(), self.prefs.workspace_dir.clone());
                self.dialog = Some(Dialog::KicadImport(Box::new(Wizard::new(plan, ctx, catalog, name, folder))));
            }
            Err(e) => self.kicad_error(format!("Could not read {}: {e}", pro.display())),
        }
    }

    /// Draws the wizard (the dialog's `Dialog::KicadImport`); returns false when it closes.
    pub(super) fn kicad_import_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::KicadImport(w) = dialog else { return true };
        let shot = self.shot_path.is_some();
        let mut hit = Hit::None;
        let mut keep = true;
        let folders = self.folder_choices();
        let existing = project_names(&self.ws);
        dialogs::DlgWin::new("KiCad Import Wizard", shot).fixed([1000.0, 640.0]).show(ctx, |ui| {
            wizard_body(ui, w, &folders, &existing, &mut hit);
        });
        if dialogs::DlgWin::take_cancel(ctx) {
            hit = Hit::Cancel;
        }
        match hit {
            Hit::None => {}
            Hit::Back => w.page = w.prev_page(w.page).unwrap_or(w.page),
            Hit::Next => w.page = w.next_page(w.page).unwrap_or(w.page),
            Hit::Goto(p) => w.page = p,
            Hit::Cancel => keep = false,
            Hit::ImportPlain => {
                let pro = w.plan.pro.clone();
                let (name, folder) = (w.dest_name.clone(), w.dest_folder.clone());
                keep = !self.kicad_import_project_to(&pro, Some((&name, &folder)));
            }
            Hit::Import => {
                if self.kicad_apply_wizard(w) {
                    keep = false;
                }
            }
        }
        if !keep {
            dialogs::DlgWin::forget_pos(ctx);
        }
        keep
    }

    /// Carries out the plan: the project is added as the plain import adds it, the libraries are reloaded and the
    /// report is shown. Returns false (the wizard stays open) when the plan could not be applied.
    fn kicad_apply_wizard(&mut self, w: &Wizard) -> bool {
        let shown = w.plan.pro.display().to_string();
        let full = match check_project_name(&project_names(&self.ws), &w.dest_name) {
            Ok(full) => full,
            Err(e) => {
                self.kicad_error(format!("Could not import {shown}: {e}"));
                return false;
            }
        };
        match ip::apply(&w.plan, &w.ctx, &mut self.ws.next_id) {
            Ok(imp) => {
                let (mut project, report) = imp.value;
                project.name = full;
                project.folder = w.dest_folder.trim().to_string();
                self.add_imported_project(project, &imp.warnings, &shown);
                self.libs.refresh();
                self.lib = self.libs.open_lib(&self.libs.active.clone());
                self.kicad_applied(&report);
                true
            }
            Err(e) => {
                self.kicad_error(format!("Could not import {shown}: {e}"));
                false
            }
        }
    }

    /// The lines of an applied plan in the messages panel: one summary line, then each created, replaced and moved item.
    fn kicad_applied(&mut self, r: &ApplyReport) {
        let doc = self.ws.name.clone();
        let text = format!(
            "KiCad import: {} components created, {} replaced, {} with moved pins",
            r.created.len(),
            r.replaced.len(),
            r.moved_pins.len()
        );
        self.add_message(MsgClass::Info, &doc, "KiCad", text, None);
        for c in &r.created {
            self.add_message(MsgClass::Info, &doc, "KiCad", format!("Created {c}"), None);
        }
        for x in &r.replaced {
            self.add_message(MsgClass::Info, &doc, "KiCad", format!("Replaced {x}"), None);
        }
        for m in &r.moved_pins {
            self.add_message(MsgClass::Warning, &doc, "KiCad", format!("Pins moved, wires may not reach them: {m}"), None);
        }
    }
}

/// The whole body: the step bar, the page (scrolling), and the buttons at the bottom.
fn wizard_body(ui: &mut egui::Ui, w: &mut Wizard, folders: &[String], existing: &[String], hit: &mut Hit) {
    step_bar(ui, w, hit);
    ui.add_space(6.0);
    let body_h = ui.available_height() - 50.0;
    egui::ScrollArea::vertical()
        .max_height(body_h)
        .auto_shrink([false, false])
        .show(ui, |ui| match w.page {
            0 => components_page(ui, w),
            1 => schematic_page(ui, w),
            2 => powers_page(ui, &mut w.plan),
            3 => page_layout_page(ui, &mut w.plan),
            STACK_PAGE => stack_page(ui, &mut w.plan),
            SUMMARY_PAGE => summary_page(ui, w, folders, existing),
            _ => {}
        });
    buttons(ui, w, existing, hit);
}

/// The step bar: the five pages as chips; the stack-up page is greyed when the project has no board.
fn step_bar(ui: &mut egui::Ui, w: &Wizard, hit: &mut Hit) {
    ui.horizontal(|ui| {
        for (i, name) in PAGES.iter().enumerate() {
            let label = format!("{} {}", i + 1, name);
            if i == STACK_PAGE && !w.has_stack() {
                ui.weak(format!("{label} (no board)"));
            } else if ui_kit::chip(ui, &label, i == w.page).clicked() {
                *hit = Hit::Goto(i);
            }
            ui.add_space(4.0);
        }
    });
}

/// Back, Next, Import and Cancel at the bottom right; Import is off while a choice is missing (its count is said
/// beside it). "Import without review" is on the first page, at the left.
fn buttons(ui: &mut egui::Ui, w: &Wizard, existing: &[String], hit: &mut Hit) {
    let missing = unresolved(&w.plan);
    let dest = check_project_name(existing, &w.dest_name);
    let group = ["Back", "Next", "Import", "Cancel"];
    ui_kit::dialog_buttons(ui, |ui| {
        if w.page == 0 && ui_kit::fit_button_enabled(ui, dest.is_ok(), "Import without review", &["Import without review"]).clicked() {
            *hit = Hit::ImportPlain;
        }
        if missing > 0 {
            hint(ui, &format!("{missing} choice(s) still need a library item or a name"));
        }
        if let (Err(e), true) = (&dest, w.page != SUMMARY_PAGE) {
            ui.colored_label(Color32::from_rgb(0xff, 0x8a, 0x8a), e.as_str());
        }
        ui_kit::dialog_right(ui, |ui| {
            if ui_kit::fit_button(ui, "Cancel", &group).clicked() {
                *hit = Hit::Cancel;
            }
            if ui_kit::fit_button_enabled(ui, missing == 0 && dest.is_ok(), "Import", &group).clicked() {
                *hit = Hit::Import;
            }
            if ui_kit::fit_button_enabled(ui, w.next_page(w.page).is_some(), "Next", &group).clicked() {
                *hit = Hit::Next;
            }
            if ui_kit::fit_button_enabled(ui, w.prev_page(w.page).is_some(), "Back", &group).clicked() {
                *hit = Hit::Back;
            }
        });
    });
}

/// A section of a page: a framed box with its title on the top edge.
fn section<R>(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui_kit::group_box(ui, title, add)
}

/// A status chip for a table cell: 18 px high (the cell centres it), so it stays inside the row.
fn row_chip(ui: &mut egui::Ui, text: &str, on: bool) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(12.0), pal::TEXT);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(galley.size().x + 14.0, 18.0), egui::Sense::hover());
    let fill = if on { pal::ACCENT } else { pal::BUTTON };
    ui.painter().rect_filled(rect, 2.0, fill);
    let col = if on { egui::Color32::WHITE } else { pal::WEAK };
    ui.painter()
        .text(rect.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(12.0), col);
}

/// One line of a two-column page: the label at the left edge of the column, then the value, which gets the rest of
/// the width (`add` is given it). Labels and values line up with the lines below them.
fn field_row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui, f32) -> R) -> R {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.allocate_ui_with_layout(egui::vec2(110.0, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.label(label);
        });
        let w = (ui.available_width() - 8.0).max(40.0);
        ui.add_space(8.0);
        add(ui, w)
    })
    .inner
}

// ---------------------------------------------------------------- page 2: schematic

/// How a part of the KiCad sheets is drawn after the import: green for a library drawing, blue for a library drawing
/// scaled with the sheets, orange for the KiCad drawing kept, grey when its row is not in the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PartLook {
    Library,
    Scaled,
    Kicad,
    Unknown,
}

const LOOK_LIBRARY: egui::Color32 = egui::Color32::from_rgb(0x5c, 0xb8, 0x6a);
const LOOK_SCALED: egui::Color32 = egui::Color32::from_rgb(0x4a, 0x9a, 0xf0);
const LOOK_KICAD: egui::Color32 = egui::Color32::from_rgb(0xe0, 0x8a, 0x3a);

impl PartLook {
    fn color(self) -> egui::Color32 {
        match self {
            PartLook::Library => LOOK_LIBRARY,
            PartLook::Scaled => LOOK_SCALED,
            PartLook::Kicad => LOOK_KICAD,
            PartLook::Unknown => pal::WEAK,
        }
    }
}

/// The look of one part of a sheet, from the row it belongs to and the choices made for it.
fn part_look(plan: &ImportPlan, part: &ip::PreviewPart) -> PartLook {
    let Some(row) = plan.components.iter().find(|r| r.lib_id == part.lib_id && r.footprint == part.footprint) else {
        return PartLook::Unknown;
    };
    let scaled = plan.sheet_scale != 1.0;
    match &row.choice {
        CompChoice::UseLibrary { .. } if row.symbol == SymbolMode::Kicad => PartLook::Kicad,
        CompChoice::UseLibrary { .. } => match row.fit {
            PinFit::Transform { scale, .. } if scaled && scale == plan.sheet_scale => PartLook::Scaled,
            _ => PartLook::Library,
        },
        CompChoice::CreateNew { .. } if scaled => PartLook::Scaled,
        CompChoice::CreateNew { .. } => PartLook::Library,
        CompChoice::KeepInProject => PartLook::Kicad,
    }
}

/// The page of the KiCad sheets: the sheet list and the thumbnail of the selected one (left), the issues of the plan
/// with their fixes (right).
fn schematic_page(ui: &mut egui::Ui, w: &mut Wizard) {
    let Wizard { plan, sheet_sel, .. } = w;
    hint(
        ui,
        "The schematic sheets as the project draws them. Parts are coloured by how they come out of the import.",
    );
    ui.add_space(4.0);
    ui.columns(2, |cols| {
        section(&mut cols[0], "KiCad sheets", |ui| {
            if plan.sheets.is_empty() {
                hint(ui, "The project has no schematic sheets.");
                return;
            }
            *sheet_sel = (*sheet_sel).min(plan.sheets.len() - 1);
            egui::ScrollArea::vertical()
                .id_salt("kicad_sheets")
                .max_height(96.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (i, sh) in plan.sheets.iter().enumerate() {
                        if ui
                            .selectable_label(i == *sheet_sel, format!("{}  ({} parts)", sh.name, sh.parts.len()))
                            .clicked()
                        {
                            *sheet_sel = i;
                        }
                    }
                });
            ui.add_space(6.0);
            sheet_thumbnail(ui, plan, &plan.sheets[*sheet_sel]);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (look, text) in [
                    (PartLook::Library, "Library drawing"),
                    (PartLook::Scaled, "Scaled with the sheets"),
                    (PartLook::Kicad, "KiCad drawing kept"),
                ] {
                    ui.colored_label(look.color(), "■");
                    ui.label(text);
                    ui.add_space(8.0);
                }
            });
        });
        section(&mut cols[1], "Issues", |ui| {
            issues_list(ui, plan);
            ui.add_space(8.0);
            let paper = plan.page.paper.clone();
            let sheets = if plan.sheet_scale == 1.0 {
                "as drawn (×1)".to_string()
            } else {
                format!("×{}", plan.sheet_scale)
            };
            field_row(ui, "Sheets", |ui, _| ui.label(format!("{sheets}, paper kept {paper}")));
        });
    });
}

/// The issues of the plan, one row each: a severity chip, the text and the fix button when there is one.
fn issues_list(ui: &mut egui::Ui, plan: &mut ImportPlan) {
    let issues = ip::plan_issues(plan);
    if issues.is_empty() {
        hint(ui, "Nothing to fix: the plan is ready.");
    }
    let mut pick: Option<ip::FixAction> = None;
    for issue in &issues {
        let warning = issue.severity == ip::Severity::Warning;
        ui.horizontal(|ui| {
            row_chip(ui, if warning { "Warning" } else { "Info" }, warning);
            ui.add_space(4.0);
            ui.add(egui::Label::new(issue.text.as_str()).wrap());
        });
        if let Some(fix) = &issue.fix {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if ui_kit::small_bordered_button(ui, "Apply fix").clicked() {
                    pick = Some(fix.clone());
                }
                if let Some(note) = ip::fix_note(fix) {
                    hint(ui, note);
                }
            });
        }
        ui.add_space(6.0);
    }
    if let Some(fix) = pick {
        ip::apply_fix(plan, &fix);
    }
}

/// The thumbnail of one sheet as imported: the paper frame fitted into 440 x 310, the wires as lines and each part's
/// box in its look. Simplified: the parts are boxes, not their drawings.
fn sheet_thumbnail(ui: &mut egui::Ui, plan: &ImportPlan, sheet: &ip::SheetPreview) {
    let size = egui::vec2(440.0, 310.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, egui::Color32::from_rgb(0x26, 0x26, 0x26));
    let [pw, ph] = crate::sheet::title_block::paper_units(&sheet.paper);
    let k = ((size.x - 16.0) / pw).min((size.y - 16.0) / ph);
    let to = |p: [f32; 2]| rect.min + egui::vec2(8.0 + p[0] * k, 8.0 + p[1] * k);
    let frame = egui::Rect::from_min_size(rect.min + egui::vec2(8.0, 8.0), egui::vec2(pw * k, ph * k));
    painter.rect_filled(frame, 0.0, egui::Color32::from_rgb(0xf4, 0xf1, 0xe8));
    painter.rect_stroke(
        frame,
        0.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x80, 0x80, 0x80)),
        egui::StrokeKind::Inside,
    );
    let wire = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x33, 0x33, 0x33));
    for w in &sheet.wires {
        for pair in w.windows(2) {
            painter.line_segment([to(pair[0]), to(pair[1])], wire);
        }
    }
    for part in &sheet.parts {
        let mut r = egui::Rect::from_min_max(to(part.rect[0]), to(part.rect[1]));
        if r.width() < 3.0 {
            r = r.expand2(egui::vec2((3.0 - r.width()) / 2.0, 0.0));
        }
        if r.height() < 3.0 {
            r = r.expand2(egui::vec2(0.0, (3.0 - r.height()) / 2.0));
        }
        let c = part_look(plan, part).color();
        painter.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 90));
        painter.rect_stroke(r, 0.0, egui::Stroke::new(1.5_f32, c), egui::StrokeKind::Inside);
    }
    if sheet.parts.is_empty() && sheet.wires.is_empty() {
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "No parts or wires",
            egui::FontId::proportional(12.0),
            pal::WEAK,
        );
    }
}

// ---------------------------------------------------------------- page 1: components

const COMP_COLS: [(&str, &str, f32); 9] = [
    ("sym", "KiCad Symbol", 100.0),
    ("fp", "Footprint", 84.0),
    ("qty", "Qty", 34.0),
    ("des", "Designators", 70.0),
    ("status", "Status", 80.0),
    ("action", "Action", 118.0),
    ("lib", "Library Component", 110.0),
    ("symbol", "Symbol", 140.0),
    ("target", "Target Library", 150.0),
];

fn components_page(ui: &mut egui::Ui, w: &mut Wizard) {
    let Wizard {
        plan,
        ctx,
        catalog,
        comp_filter,
        comp_query,
        comp_sel,
        bulk_lib,
        ..
    } = w;
    let ctx: &LibContext = ctx;
    let all = plan.components.len();
    // Filter row: search text and the status chips with their counts.
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(comp_query).hint_text("Search components").desired_width(200.0));
        ui.add_space(8.0);
        for f in FILTERS {
            let n = if f.is_none() { all } else { count_status(&plan.components, f) };
            if ui_kit::chip(ui, &format!("{} ({n})", filter_label(f)), *comp_filter == f).clicked() {
                *comp_filter = f;
            }
        }
    });
    ui.add_space(4.0);
    // Batch buttons on their own row.
    let group = ["Accept all suggestions", "Create all missing in", "Keep all missing in project"];
    ui.horizontal(|ui| {
        if ui_kit::fit_button(ui, group[0], &group).clicked() {
            accept_suggestions(&mut plan.components);
            refresh_symbol_states(&mut plan.components, ctx);
        }
        if ui_kit::fit_button(ui, group[1], &group).clicked() {
            if let Some(lib) = plan.libraries.get(*bulk_lib).cloned() {
                create_missing(&mut plan.components, &lib);
                refresh_symbol_states(&mut plan.components, ctx);
            }
        }
        let text = plan.libraries.get(*bulk_lib).cloned().unwrap_or_default();
        let libs = plan.libraries.clone();
        ui_kit::combo_px(ui, "kicad_bulk_lib", text, 160.0, |ui| {
            for (i, l) in libs.iter().enumerate() {
                if ui.selectable_label(i == *bulk_lib, l).clicked() {
                    *bulk_lib = i;
                }
            }
        });
        if ui_kit::fit_button(ui, group[2], &group).clicked() {
            keep_missing(&mut plan.components);
            refresh_symbol_states(&mut plan.components, ctx);
        }
    });
    ui.add_space(6.0);

    let defs: Vec<ColumnDef> = COMP_COLS.iter().map(|(id, title, w)| ColumnDef::new(*id, *title, true, *w)).collect();
    let mut saved = SavedColumns::load(ui.ctx(), "kicad_comps", &defs);
    let ids = saved.set.visible_ids(&defs);
    let shown: Vec<usize> = (0..plan.components.len())
        .filter(|&i| comp_matches(&plan.components[i], comp_query) && comp_filter.is_none_or(|f| comp_status(&plan.components[i]) == f))
        .collect();
    let libs = plan.libraries.clone();
    let cat = catalog.as_slice();
    let rows = &mut plan.components;
    Table::new("kicad_comps", &[])
        .not_selectable()
        .max_body(330.0)
        .columns(&mut saved.set, &defs)
        .show(
            ui,
            shown.len(),
            comp_sel,
            &mut |ui: &mut egui::Ui, row: usize, col: usize, rect: egui::Rect, _: bool| {
                let idx = shown[row];
                let r = &mut rows[idx];
                let mut c = cell_ui(ui, rect);
                match ids[col].as_str() {
                    "sym" => clipped_cell(ui, rect, &r.lib_id, pal::TEXT),
                    "fp" => clipped_cell(ui, rect, &r.footprint, pal::TEXT),
                    "qty" => clipped_cell(ui, rect, &r.designators.len().to_string(), pal::TEXT),
                    "des" => clipped_cell(ui, rect, &r.designators.join(", "), pal::TEXT),
                    "status" => {
                        let s = comp_status(r);
                        row_chip(&mut c, s.label(), s == Status::Found);
                    }
                    "action" => comp_action_cell(&mut c, idx, r, &libs, ctx),
                    "lib" => comp_library_cell(&mut c, idx, r, cat, ctx),
                    "symbol" => comp_symbol_cell(&mut c, idx, r, ctx),
                    _ => comp_target_cell(&mut c, idx, r, &libs),
                }
            },
            &mut |_, _| {},
        );
    saved.end(ui);
    if shown.is_empty() {
        hint(ui, "No component matches the filter.");
    }
}

/// The Action combo of a component row: Use library component, Create new component, Keep in project.
fn comp_action_cell(c: &mut egui::Ui, salt: usize, r: &mut CompRow, libs: &[String], ctx: &LibContext) {
    let current = match r.choice {
        CompChoice::UseLibrary { .. } => "Use library component",
        CompChoice::CreateNew { .. } => "Create new component",
        CompChoice::KeepInProject => "Keep in project",
    };
    cell_combo(c, ("kicad_act", salt), current, |ui| {
        if ui
            .selectable_label(matches!(r.choice, CompChoice::UseLibrary { .. }), "Use library component")
            .clicked()
            && !matches!(r.choice, CompChoice::UseLibrary { .. })
        {
            r.choice = match r.candidates.first() {
                Some(best) => CompChoice::UseLibrary {
                    library: best.library.clone(),
                    component: best.name.clone(),
                },
                None => CompChoice::UseLibrary {
                    library: String::new(),
                    component: String::new(),
                },
            };
            refresh_symbol_states(std::slice::from_mut(r), ctx);
        }
        if ui
            .selectable_label(matches!(r.choice, CompChoice::CreateNew { .. }), "Create new component")
            .clicked()
            && !matches!(r.choice, CompChoice::CreateNew { .. })
        {
            r.choice = CompChoice::CreateNew {
                library: libs.first().cloned().unwrap_or_default(),
                name: symbol_name(&r.lib_id),
                category: String::new(),
            };
            refresh_symbol_states(std::slice::from_mut(r), ctx);
        }
        if ui.selectable_label(matches!(r.choice, CompChoice::KeepInProject), "Keep in project").clicked() {
            r.choice = CompChoice::KeepInProject;
            refresh_symbol_states(std::slice::from_mut(r), ctx);
        }
    });
}

/// The Library Component combo (enabled for Use): the row's candidates, then the search over every library.
fn comp_library_cell(c: &mut egui::Ui, salt: usize, r: &mut CompRow, catalog: &[(String, String)], ctx: &LibContext) {
    let enabled = matches!(r.choice, CompChoice::UseLibrary { .. });
    let current = match &r.choice {
        CompChoice::UseLibrary { library, component } if !component.is_empty() => item_label(component, library),
        CompChoice::UseLibrary { .. } => "Choose a library component".to_string(),
        _ => String::new(),
    };
    let chosen = std::cell::Cell::new(None::<(String, String)>);
    c.add_enabled_ui(enabled, |ui| {
        cell_combo(ui, ("kicad_lib", salt), current.clone(), |ui| {
            for cand in &r.candidates {
                let on = matches!(&r.choice, CompChoice::UseLibrary { library, component } if *component == cand.name && *library == cand.library);
                if ui.selectable_label(on, candidate_label(cand)).clicked() {
                    chosen.set(Some((cand.library.clone(), cand.name.clone())));
                }
            }
            if r.candidates.is_empty() {
                ui.weak("No compatible library component");
            }
            ui.separator();
            let id = egui::Id::new(("kicad_lib_q", salt));
            let mut q: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            ui.add(egui::TextEdit::singleline(&mut q).hint_text("Search library...").desired_width(260.0));
            ui.data_mut(|d| d.insert_temp(id, q.clone()));
            for (lib, name) in lib_matches(catalog, &q, SEARCH_LIMIT) {
                if ui.selectable_label(false, item_label(name, lib)).clicked() {
                    chosen.set(Some((lib.clone(), name.clone())));
                }
            }
        });
    });
    if let Some((library, component)) = chosen.take() {
        r.choice = CompChoice::UseLibrary { library, component };
        refresh_symbol_states(std::slice::from_mut(r), ctx);
    }
}

/// The Symbol combo of a component row (enabled for Use library component): the KiCad drawing, or the library
/// symbol, which the wires are moved to when its pins are elsewhere ("pins differ: rewired" beside it).
fn comp_symbol_cell(c: &mut egui::Ui, salt: usize, r: &mut CompRow, _ctx: &LibContext) {
    let enabled = matches!(r.choice, CompChoice::UseLibrary { .. });
    let warn = enabled && r.pins_differ && r.symbol == SymbolMode::Library;
    c.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // A fixed combo; the chip beside it takes the rest of the cell.
            let combo_w = 100.0;
            let current = match r.symbol {
                SymbolMode::Kicad => "KiCad drawing",
                SymbolMode::Library => "Library symbol",
            };
            let chosen = std::cell::Cell::new(None::<SymbolMode>);
            let now = r.symbol;
            ui_kit::combo_px(ui, ("kicad_sym", salt), current, combo_w, |ui| {
                for (mode, label) in [(SymbolMode::Kicad, "KiCad drawing"), (SymbolMode::Library, "Library symbol")] {
                    if ui.selectable_label(now == mode, label).clicked() {
                        chosen.set(Some(mode));
                    }
                }
            });
            if warn {
                row_chip(ui, "pins differ: rewired", true);
            }
            if let Some(mode) = chosen.take() {
                r.symbol = mode;
            }
        });
    });
}

/// The Target Library cell (enabled for Create new): the library combo and the category field.
fn comp_target_cell(c: &mut egui::Ui, salt: usize, r: &mut CompRow, libs: &[String]) {
    let enabled = matches!(r.choice, CompChoice::CreateNew { .. });
    c.add_enabled_ui(enabled, |ui| {
        let CompChoice::CreateNew { library, category, .. } = &mut r.choice else {
            return;
        };
        // The library combo and the category field share the cell: the combo 45 %, the field the rest.
        let avail = ui.available_width();
        let combo_w = ((avail - 4.0) * 0.45).floor().max(40.0);
        let field_w = (avail - 4.0 - combo_w).max(30.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui_kit::combo_px(ui, ("kicad_target", salt), library.clone(), combo_w, |ui| {
                for l in libs {
                    if ui.selectable_label(l.as_str() == library.as_str(), l.as_str()).clicked() {
                        *library = l.clone();
                    }
                }
            });
            ui.add(egui::TextEdit::singleline(category).hint_text("Category").desired_width(field_w));
        });
    });
}

// ---------------------------------------------------------------- page 2: power ports

const POWER_COLS: [(&str, &str, f32); 6] = [
    ("sym", "KiCad Symbol", 170.0),
    ("net", "Net", 140.0),
    ("qty", "Qty", 50.0),
    ("status", "Status", 190.0),
    ("action", "Action", 180.0),
    ("target", "Power Port / Target Library", 250.0),
];

fn powers_page(ui: &mut egui::Ui, plan: &mut ImportPlan) {
    section(ui, "Power symbols of the project", |ui| {
        hint(
            ui,
            "Symbols that act as power ports are converted to PCBCraft power ports. Choose Keep in project to leave one as a normal symbol.",
        );
        ui.add_space(4.0);
        let defs: Vec<ColumnDef> = POWER_COLS.iter().map(|(id, title, w)| ColumnDef::new(*id, *title, true, *w)).collect();
        let mut saved = SavedColumns::load(ui.ctx(), "kicad_powers", &defs);
        let ids = saved.set.visible_ids(&defs);
        let libs = plan.libraries.clone();
        let rows = &mut plan.powers;
        let mut none = None;
        Table::new("kicad_powers", &[]).not_selectable().columns(&mut saved.set, &defs).show(
            ui,
            rows.len(),
            &mut none,
            &mut |ui: &mut egui::Ui, row: usize, col: usize, rect: egui::Rect, _: bool| {
                let r = &mut rows[row];
                let mut c = cell_ui(ui, rect);
                match ids[col].as_str() {
                    "sym" => clipped_cell(ui, rect, &r.lib_id, pal::TEXT),
                    "net" => clipped_cell(ui, rect, &r.net, pal::TEXT),
                    "qty" => clipped_cell(ui, rect, &r.count.to_string(), pal::TEXT),
                    "status" => {
                        let text = if r.detected { "Converted (recommended)" } else { "Power symbol" };
                        row_chip(&mut c, text, r.detected);
                    }
                    "action" => power_action_cell(&mut c, row, r, &libs),
                    _ => power_target_cell(&mut c, row, r, &libs),
                }
            },
            &mut |_, _| {},
        );
        saved.end(ui);
    });
}

fn power_action_cell(c: &mut egui::Ui, salt: usize, r: &mut PowerRow, libs: &[String]) {
    let current = match r.choice {
        PowerChoice::UsePort { .. } => "Use power port",
        PowerChoice::CreateNew { .. } => "Create new power port",
        PowerChoice::KeepInProject => "Keep in project",
    };
    cell_combo(c, ("kicad_pwr_act", salt), current, |ui| {
        if ui.selectable_label(matches!(r.choice, PowerChoice::UsePort { .. }), "Use power port").clicked() && !matches!(r.choice, PowerChoice::UsePort { .. })
        {
            r.choice = PowerChoice::UsePort {
                name: r.candidates.first().map(|c| c.name.clone()).unwrap_or_default(),
            };
        }
        if ui
            .selectable_label(matches!(r.choice, PowerChoice::CreateNew { .. }), "Create new power port")
            .clicked()
            && !matches!(r.choice, PowerChoice::CreateNew { .. })
        {
            r.choice = PowerChoice::CreateNew {
                library: libs.first().cloned().unwrap_or_default(),
                name: r.net.clone(),
            };
        }
        if ui.selectable_label(matches!(r.choice, PowerChoice::KeepInProject), "Keep in project").clicked() {
            r.choice = PowerChoice::KeepInProject;
        }
    });
}

/// Power Port cell: the candidates (Use), the library combo (Create new), or nothing (Keep).
fn power_target_cell(c: &mut egui::Ui, salt: usize, r: &mut PowerRow, libs: &[String]) {
    match &mut r.choice {
        PowerChoice::UsePort { name } => {
            let current = if name.is_empty() {
                "No candidate: choose Create new or Keep".to_string()
            } else {
                name.clone()
            };
            c.add_enabled_ui(!r.candidates.is_empty(), |ui| {
                cell_combo(ui, ("kicad_pwr_port", salt), current, |ui| {
                    for cand in &r.candidates {
                        if ui.selectable_label(*name == cand.name, candidate_label(cand)).clicked() {
                            *name = cand.name.clone();
                        }
                    }
                });
            });
        }
        PowerChoice::CreateNew { library, name } => {
            ui_kit::combo_px(c, ("kicad_pwr_lib", salt), format!("{} in {}", name, library), 230.0, |ui| {
                for l in libs {
                    if ui.selectable_label(l.as_str() == library.as_str(), l.as_str()).clicked() {
                        *library = l.clone();
                    }
                }
            });
        }
        PowerChoice::KeepInProject => {
            let rect = c.max_rect();
            clipped_cell(c, rect, "Stays in the project only", pal::WEAK);
        }
    }
}

// ---------------------------------------------------------------- page 3: page layout

fn page_layout_page(ui: &mut egui::Ui, plan: &mut ImportPlan) {
    let libs = plan.libraries.clone();
    let cands = plan.page.candidates.clone();
    let page = &mut plan.page;
    ui_kit::two_columns(ui, 12.0, |ui, col| {
        if col == 0 {
            section(ui, "KiCad sheet", |ui| {
                ui_kit::prop_row(ui, "Paper", |ui| ui.label(page.paper.as_str()));
                ui_kit::prop_row(ui, "Drawing sheet", |ui| {
                    ui.label(if page.drawing_sheet.is_empty() {
                        "KiCad default"
                    } else {
                        page.drawing_sheet.as_str()
                    })
                });
                if page.drawing_sheet.starts_with("kicad-embed://") {
                    hint(
                        ui,
                        "This drawing sheet is embedded in the KiCad project and can't be read. Choose a library template or a .kicad_wks file.",
                    );
                }
            });
            ui.add_space(6.0);
            section(ui, "Title block fields (read only)", |ui| {
                for (key, text) in &page.title_block {
                    ui_kit::prop_row(ui, key, |ui| ui.label(text.as_str()));
                }
                if page.title_block.is_empty() {
                    hint(ui, "The root sheet has no title block fields.");
                }
            });
            return;
        }
        section(ui, "Page layout to use", |ui| {
            let kind = match page.choice {
                PageChoice::UseLibrary { .. } => 0,
                PageChoice::ImportWks { .. } => 1,
                PageChoice::Builtin => 2,
            };
            let mut pick = None;
            for (i, label) in ["Use library template", "Import a .kicad_wks file", "Built-in title block"]
                .into_iter()
                .enumerate()
            {
                if ui.radio(kind == i, label).clicked() && kind != i {
                    pick = Some(i);
                }
            }
            if let Some(i) = pick {
                page.choice = match i {
                    0 => match cands.first() {
                        Some(best) => PageChoice::UseLibrary {
                            library: best.library.clone(),
                            name: best.name.clone(),
                        },
                        None => PageChoice::UseLibrary {
                            library: String::new(),
                            name: String::new(),
                        },
                    },
                    1 => PageChoice::ImportWks {
                        path: PathBuf::new(),
                        library: libs.first().cloned().unwrap_or_default(),
                        name: String::new(),
                    },
                    _ => PageChoice::Builtin,
                };
            }
            ui.add_space(4.0);
            match &mut page.choice {
                PageChoice::UseLibrary { library, name } => {
                    let current = if name.is_empty() {
                        "Choose a template".to_string()
                    } else {
                        item_label(name, library)
                    };
                    field_row(ui, "Template", |ui, w| {
                        ui_kit::combo_px(ui, "kicad_page_tpl", current, w, |ui| {
                            for cand in &cands {
                                if ui.selectable_label(*name == cand.name, candidate_label(cand)).clicked() {
                                    *name = cand.name.clone();
                                    *library = cand.library.clone();
                                }
                            }
                        });
                    });
                }
                PageChoice::ImportWks { path, library, name } => {
                    field_row(ui, "File", |ui, w| {
                        let mut s = path.to_string_lossy().into_owned();
                        if ui.add(egui::TextEdit::singleline(&mut s).desired_width(w - 90.0)).changed() {
                            *path = PathBuf::from(s);
                        }
                        if ui_kit::fit_button(ui, "Browse...", &["Browse..."]).clicked() {
                            if let Some(p) = rfd::FileDialog::new()
                                .set_title("Choose a .kicad_wks file")
                                .add_filter("Drawing sheet", &["kicad_wks"])
                                .pick_file()
                            {
                                if name.is_empty() {
                                    *name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                                }
                                *path = p;
                            }
                        }
                    });
                    field_row(ui, "Library", |ui, w| {
                        ui_kit::combo_px(ui, "kicad_page_lib", library.clone(), w, |ui| {
                            for l in &libs {
                                if ui.selectable_label(l.as_str() == library.as_str(), l.as_str()).clicked() {
                                    *library = l.clone();
                                }
                            }
                        });
                    });
                    field_row(ui, "Template name", |ui, w| ui.add(egui::TextEdit::singleline(name).desired_width(w)));
                }
                PageChoice::Builtin => {
                    hint(
                        ui,
                        "The built-in title block with the KiCad paper size. The title block fields above are not copied.",
                    );
                }
            }
        });
    });
}

// ---------------------------------------------------------------- page 4: stack-up

fn stack_page(ui: &mut egui::Ui, plan: &mut ImportPlan) {
    let libs = plan.libraries.clone();
    let Some(stack) = plan.stackup.as_mut() else { return };
    let cands = stack.candidates.clone();
    ui_kit::two_columns(ui, 12.0, |ui, col| {
        if col == 0 {
            section(ui, "KiCad stack-up", |ui| {
                field_row(ui, "Copper layers", |ui, _| ui.label(stack.copper.to_string()));
                field_row(ui, "Thickness", |ui, _| ui.label(format!("{:.2} mm", stack.thickness_mm)));
                egui::ScrollArea::vertical()
                    .min_scrolled_height(260.0)
                    .max_height(330.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for line in &stack.summary {
                            ui.label(line.as_str());
                        }
                    });
            });
            return;
        }
        section(ui, "Stack-up to use", |ui| {
            let kind = match stack.choice {
                StackChoice::UseLibrary { .. } => 0,
                StackChoice::SaveNew { .. } => 1,
                StackChoice::KeepImported => 2,
            };
            let mut pick = None;
            for (i, label) in [
                "Use library stack-up",
                "Keep KiCad stack-up and save it to the library",
                "Keep KiCad stack-up in the project only",
            ]
            .into_iter()
            .enumerate()
            {
                if ui.radio(kind == i, label).clicked() && kind != i {
                    pick = Some(i);
                }
            }
            if let Some(i) = pick {
                stack.choice = match i {
                    0 => match cands.first() {
                        Some(best) => StackChoice::UseLibrary {
                            library: best.library.clone(),
                            name: best.name.clone(),
                        },
                        None => StackChoice::UseLibrary {
                            library: String::new(),
                            name: String::new(),
                        },
                    },
                    1 => StackChoice::SaveNew {
                        library: libs.first().cloned().unwrap_or_default(),
                        name: String::new(),
                        folder: String::new(),
                    },
                    _ => StackChoice::KeepImported,
                };
            }
            ui.add_space(4.0);
            match &mut stack.choice {
                StackChoice::UseLibrary { library, name } => {
                    let current = if name.is_empty() {
                        "Choose a stack-up".to_string()
                    } else {
                        item_label(name, library)
                    };
                    field_row(ui, "Stack-up", |ui, w| {
                        ui_kit::combo_px(ui, "kicad_stack_pick", current, w, |ui| {
                            for cand in &cands {
                                if ui.selectable_label(*name == cand.name, candidate_label(cand)).clicked() {
                                    *name = cand.name.clone();
                                    *library = cand.library.clone();
                                }
                            }
                        });
                    });
                    if cands.is_empty() {
                        hint(ui, "No library stack-up has the same copper layers. Save the KiCad one instead.");
                    }
                }
                StackChoice::SaveNew { library, name, folder } => {
                    field_row(ui, "Library", |ui, w| {
                        ui_kit::combo_px(ui, "kicad_stack_lib", library.clone(), w, |ui| {
                            for l in &libs {
                                if ui.selectable_label(l.as_str() == library.as_str(), l.as_str()).clicked() {
                                    *library = l.clone();
                                }
                            }
                        });
                    });
                    field_row(ui, "Name", |ui, w| ui.add(egui::TextEdit::singleline(name).desired_width(w)));
                    field_row(ui, "Folder", |ui, w| {
                        ui.add(egui::TextEdit::singleline(folder).hint_text("FR4/4L/1.6mm").desired_width(w))
                    });
                }
                StackChoice::KeepImported => {
                    hint(ui, "The board keeps the KiCad layers and thicknesses; nothing is added to the library.");
                }
            }
        });
    });
}

// ---------------------------------------------------------------- page 5: summary

fn summary_page(ui: &mut egui::Ui, w: &mut Wizard, folders: &[String], existing: &[String]) {
    section(ui, "Destination", |ui| {
        field_row(ui, "Name", |ui, width| {
            ui.add(egui::TextEdit::singleline(&mut w.dest_name).desired_width(width))
        });
        field_row(ui, "Folder", |ui, width| {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut w.dest_folder).desired_width((width - 170.0).max(80.0)));
                ui.menu_button("…", |ui| {
                    for folder in folders {
                        if ui.button(folder.as_str()).clicked() {
                            w.dest_folder = folder.clone();
                            ui.close_menu();
                        }
                    }
                });
                if ui_kit::small_bordered_button(ui, "Browse…").clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("Project folder").set_directory(&w.dest_folder).pick_folder() {
                        w.dest_folder = p.display().to_string();
                    }
                }
            });
        });
        match check_project_name(existing, &w.dest_name) {
            Ok(file) => {
                let folder = w.dest_folder.trim();
                let text = if folder.is_empty() {
                    format!("The project is saved as {file} in the workspace folder when you save the workspace.")
                } else {
                    format!(
                        "The project is saved in {} when you save the workspace.",
                        std::path::Path::new(folder).join(file).display()
                    )
                };
                hint(ui, &text);
            }
            Err(e) => {
                ui.colored_label(Color32::from_rgb(0xff, 0x8a, 0x8a), e.as_str());
            }
        }
    });
    ui.add_space(6.0);
    let plan = &w.plan;
    let (mut use_n, mut create_n, mut keep_n) = (0, 0, 0);
    for r in &plan.components {
        match comp_status(r) {
            Status::Found | Status::Suggested => use_n += 1,
            Status::New => create_n += 1,
            Status::ProjectOnly => keep_n += 1,
        }
    }
    let converted = plan
        .powers
        .iter()
        .filter(|p| p.detected && !matches!(p.choice, PowerChoice::KeepInProject))
        .count();
    let (mut pw_use, mut pw_create, mut pw_keep) = (0, 0, 0);
    for p in &plan.powers {
        match p.choice {
            PowerChoice::UsePort { .. } => pw_use += 1,
            PowerChoice::CreateNew { .. } => pw_create += 1,
            PowerChoice::KeepInProject => pw_keep += 1,
        }
    }
    section(ui, "What the import does", |ui| {
        ui_kit::prop_row(ui, "Components", |ui| {
            ui.label(format!(
                "{use_n} replaced by library components, {create_n} created, {keep_n} kept in the project"
            ))
        });
        let kicad_drawing = plan
            .components
            .iter()
            .filter(|r| matches!(r.choice, CompChoice::UseLibrary { .. }) && r.symbol == SymbolMode::Kicad)
            .count();
        let library_symbol = plan
            .components
            .iter()
            .filter(|r| matches!(r.choice, CompChoice::UseLibrary { .. }) && r.symbol == SymbolMode::Library)
            .count();
        ui_kit::prop_row(ui, "Symbols", |ui| {
            ui.label(format!("{kicad_drawing} keep the KiCad drawing, {library_symbol} use the library symbol"))
        });
        ui_kit::prop_row(ui, "Power ports", |ui| {
            ui.label(format!("{pw_use} use a power port, {pw_create} created, {pw_keep} kept in the project"))
        });
        ui_kit::prop_row(ui, "Converted", |ui| ui.label(format!("{converted} symbol(s) converted to power ports")));
        let page = match &plan.page.choice {
            PageChoice::UseLibrary { name, .. } => format!("Library template {name}"),
            PageChoice::ImportWks { name, .. } => format!("New template {name} from a .kicad_wks file"),
            PageChoice::Builtin => "Built-in title block".to_string(),
        };
        ui_kit::prop_row(ui, "Page layout", |ui| ui.label(page));
        let stack = match plan.stackup.as_ref().map(|s| &s.choice) {
            None => "No board in the project".to_string(),
            Some(StackChoice::UseLibrary { name, .. }) => format!("Library stack-up {name}"),
            Some(StackChoice::SaveNew { name, .. }) => format!("KiCad stack-up saved as {name}"),
            Some(StackChoice::KeepImported) => "KiCad stack-up kept in the project".to_string(),
        };
        ui_kit::prop_row(ui, "Stack-up", |ui| ui.label(stack));
    });
    ui.add_space(6.0);
    section(ui, "Warnings", |ui| {
        if plan.warnings.is_empty() {
            hint(ui, "No warnings.");
        }
        egui::ScrollArea::vertical().max_height(150.0).auto_shrink([false, true]).show(ui, |ui| {
            for w in &plan.warnings {
                ui.label(format!("• {w}"));
            }
        });
    });
    ui.add_space(6.0);
    hint(ui, "The schematic sheets are created first, then the board.");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> ImportPlan {
        demo_plan()
    }

    #[test]
    fn statuses_follow_the_choices() {
        let p = plan();
        let s: Vec<Status> = p.components.iter().map(comp_status).collect();
        assert_eq!(s, vec![Status::Found, Status::Suggested, Status::Suggested, Status::New, Status::ProjectOnly]);
    }

    #[test]
    fn counts_by_status_and_all() {
        let p = plan();
        assert_eq!(count_status(&p.components, None), 5);
        assert_eq!(count_status(&p.components, Some(Status::Found)), 1);
        assert_eq!(count_status(&p.components, Some(Status::Suggested)), 2);
        assert_eq!(count_status(&p.components, Some(Status::New)), 1);
        assert_eq!(count_status(&p.components, Some(Status::ProjectOnly)), 1);
    }

    #[test]
    fn search_matches_symbol_footprint_value_and_designators_ignoring_case() {
        let p = plan();
        assert!(comp_matches(&p.components[0], ""));
        assert!(comp_matches(&p.components[0], "  r_0603 "));
        assert!(comp_matches(&p.components[3], "esp32"));
        assert!(comp_matches(&p.components[0], "r10"));
        assert!(!comp_matches(&p.components[0], "usb"));
    }

    #[test]
    fn library_search_filters_names_and_limits_the_list() {
        let catalog = vec![
            ("PCBCraft".to_string(), "Resistor".to_string()),
            ("Project Parts".to_string(), "USB-C 16P".to_string()),
            ("PCBCraft".to_string(), "Res Array".to_string()),
        ];
        let hits = lib_matches(&catalog, "RES", 10);
        assert_eq!(hits.len(), 2);
        assert_eq!(lib_matches(&catalog, "", 1).len(), 1);
        assert!(lib_matches(&catalog, "zzz", 10).is_empty());
    }

    #[test]
    fn the_demo_plan_has_nothing_unresolved() {
        assert_eq!(unresolved(&plan()), 0);
    }

    #[test]
    fn an_empty_library_choice_counts_as_unresolved() {
        let mut p = plan();
        p.components[0].choice = CompChoice::UseLibrary {
            library: String::new(),
            component: String::new(),
        };
        p.powers[0].choice = PowerChoice::UsePort { name: String::new() };
        p.stackup.as_mut().unwrap().choice = StackChoice::SaveNew {
            library: "PCBCraft".into(),
            name: " ".into(),
            folder: String::new(),
        };
        assert_eq!(unresolved(&p), 3);
    }

    #[test]
    fn accept_suggestions_takes_only_candidates_at_the_suggest_level() {
        let mut p = plan();
        p.components[1].candidates[0].score = 40;
        p.components[1].choice = CompChoice::KeepInProject;
        accept_suggestions(&mut p.components);
        assert_eq!(comp_status(&p.components[1]), Status::ProjectOnly);
        assert_eq!(comp_status(&p.components[0]), Status::Found);
    }

    #[test]
    fn create_and_keep_missing_touch_only_rows_outside_a_library() {
        let mut p = plan();
        create_missing(&mut p.components, "Project Parts");
        assert_eq!(
            p.components[4].choice,
            CompChoice::CreateNew {
                library: "Project Parts".into(),
                name: "USB_C_Receptacle".into(),
                category: String::new()
            }
        );
        assert_eq!(comp_status(&p.components[0]), Status::Found);
        keep_missing(&mut p.components);
        assert_eq!(count_status(&p.components, Some(Status::ProjectOnly)), 2);
        assert_eq!(count_status(&p.components, Some(Status::New)), 0);
    }

    #[test]
    fn steps_skip_the_stack_page_without_a_board() {
        let mut p = plan();
        let w = Wizard::new(
            p.clone(),
            LibContext {
                root: PathBuf::new(),
                active: "PCBCraft".into(),
                persist: false,
            },
            vec![],
            "Demo".into(),
            String::new(),
        );
        assert_eq!(w.next_page(3), Some(STACK_PAGE));
        assert_eq!(w.prev_page(STACK_PAGE + 1), Some(STACK_PAGE));
        p.stackup = None;
        let w = Wizard::new(
            p,
            LibContext {
                root: PathBuf::new(),
                active: "PCBCraft".into(),
                persist: false,
            },
            vec![],
            "Demo".into(),
            String::new(),
        );
        assert_eq!(w.next_page(3), Some(SUMMARY_PAGE));
        assert_eq!(w.prev_page(SUMMARY_PAGE), Some(3));
        assert_eq!(w.next_page(SUMMARY_PAGE), None);
    }
}
