//! New project: the New Project page of the Open window (name, folder, board size, and the
//! library items the project takes: title block, stack-up, design rules, output job and variants), the
//! Preferences > Project Defaults page that sets the defaults, and Edit... / New... of a library item,
//! which opens it as a document.
//!
//! The project itself is made by `project::template::create_project`, which the MCP tool shares.

use super::*;

use std::collections::HashSet;
use std::path::Path;

use crate::model::{OutputJob, RuleSet, Variant};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::project::store_ops;
use crate::project::template::{create_project, library_stackup, library_template, ProjectTemplate};
use crate::ui_kit::{self, pal};
use crate::units::Nm;

/// Label of the last entry of a library drop-down: makes a new item (a copy of the default).
fn new_label(kind: StoreKind) -> &'static str {
    match kind {
        StoreKind::Stackups => "New stack-up…",
        _ => "New template…",
    }
}

/// Name for a new library item: "New template", "New template 2", ... (or "New stack-up").
fn new_item_base(kind: StoreKind) -> &'static str {
    match kind {
        StoreKind::Stackups => "New stack-up",
        _ => "New template",
    }
}

/// Makes a library item of `kind` as a copy of item `from` (the default) under a free name, saves it
/// into the library folder `dir` and returns the new name.
pub(super) fn new_library_copy(dir: &Path, kind: StoreKind, from: &str) -> Result<String, String> {
    let items = store::items(dir, kind);
    let data = items
        .iter()
        .find(|i| i.name == from)
        .map(|i| i.data.clone())
        .ok_or_else(|| format!("No {} item called '{from}'", kind.key()))?;
    let base = new_item_base(kind);
    let name = (1u32..)
        .map(|n| if n == 1 { base.to_string() } else { format!("{base} {n}") })
        .find(|n| !items.iter().any(|i| &i.name == n))
        .expect("some number is free");
    store::save_item(
        dir,
        kind,
        StoreItem {
            folder: String::new(),
            name: name.clone(),
            description: format!("Copy of {from}"),
            data,
        },
    )?;
    Ok(name)
}

/// A drop-down of the items of `kind` (names) with "New ..." at the end. Returns true when that
/// last entry was picked; the caller makes the new item.
fn library_combo(ui: &mut egui::Ui, id: &str, kind: StoreKind, names: &[String], value: &mut String) -> bool {
    let mut new_pick = false;
    // only templates and stack-ups have a "New" copy here; an empty name is "(none)"
    let allow_new = has_new(kind);
    let shown = |n: &str| {
        if n.is_empty() {
            "(none)".to_string()
        } else {
            n.to_string()
        }
    };
    crate::ui_kit::combo(ui, id, shown(value), crate::ui_kit::ComboW::Medium, |ui| {
        for n in names {
            ui.selectable_value(value, n.clone(), shown(n));
        }
        if allow_new {
            ui.separator();
            if ui.selectable_label(false, new_label(kind)).clicked() {
                new_pick = true;
            }
        }
    });
    new_pick
}

/// Whether the kind has a "New..." copy in the Project Defaults page.
fn has_new(kind: StoreKind) -> bool {
    matches!(kind, StoreKind::Templates | StoreKind::Stackups)
}

/// The text of a library item in a drop-down: its name, and " (default)" when it is the Preferences default.
pub(super) fn marked(name: &str, is_default: bool) -> String {
    if is_default {
        format!("{name} (default)")
    } else {
        name.to_string()
    }
}

/// What the New Project page takes: the name and folder, the board size (mm) and one library item per
/// row of its Templates section. An empty item is "(none)": rules and output job then take the built-in
/// ones, variants nothing.
#[derive(Clone, Debug, Default)]
pub(super) struct NewProjectForm {
    pub name: String,
    pub folder: String,
    pub board_w: f32,
    pub board_h: f32,
    pub template: String,
    pub stackup: String,
    pub rules: String,
    pub outjob: String,
    pub variants: String,
    /// The last error of Create, shown in red at the top of the page.
    pub error: Option<String>,
}

/// The name a row starts with: the Preferences default when the library has it, else the first item of the
/// kind ("" when the library has none).
fn start_name(lib: &Path, kind: StoreKind, default: &str) -> String {
    let names: Vec<String> = store::items(lib, kind).into_iter().map(|i| i.name).collect();
    if names.iter().any(|n| n == default) {
        default.to_string()
    } else {
        names.into_iter().next().unwrap_or_default()
    }
}

impl NewProjectForm {
    /// The page for a new project: the next free name, the workspace folder, the board size of the
    /// preferences and the Preferences defaults in the Templates section.
    pub(super) fn new(ws: &Workspace, lib: &Path, prefs: &Prefs) -> Self {
        let mut n = 1;
        while ws.projects.iter().any(|p| p.name == format!("Project{n}.PrjPcb")) {
            n += 1;
        }
        let mut form = NewProjectForm {
            name: format!("Project{n}"),
            folder: prefs.workspace_dir.clone(),
            board_w: prefs.board_w,
            board_h: prefs.board_h,
            ..Default::default()
        };
        form.reset_items(lib, prefs);
        form
    }

    /// Puts every row of the Templates section back to its Preferences default (Variants: none).
    pub(super) fn reset_items(&mut self, lib: &Path, prefs: &Prefs) {
        self.template = start_name(lib, StoreKind::Templates, &prefs.default_template);
        self.stackup = start_name(lib, StoreKind::Stackups, &prefs.default_stackup);
        self.rules = start_name(lib, StoreKind::Rules, &prefs.default_rules);
        self.outjob = start_name(lib, StoreKind::Outputs, &prefs.default_outjob);
        self.variants.clear();
    }
}

/// Loads library item `name` of `kind` and reads its data as `T`. Errors name the item.
fn library_item<T: serde::de::DeserializeOwned>(lib: &Path, kind: StoreKind, name: &str) -> Result<T, String> {
    let what = match kind {
        StoreKind::Rules => "design rules",
        StoreKind::Outputs => "output job",
        _ => "variant configuration",
    };
    let item = store::items(lib, kind)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No {what} called '{name}' in the library"))?;
    serde_json::from_value(item.data).map_err(|e| format!("'{name}' is not a valid {what}: {e}"))
}

/// The project template of the page: the chosen library items, loaded, and the board size. An empty rules or
/// output job row takes the built-in item of the project; an empty variants row takes no variants.
pub(super) fn template_for(lib: &Path, f: &NewProjectForm) -> Result<ProjectTemplate, String> {
    let (tname, t) = library_template(lib, &f.template)?;
    let (sname, s) = library_stackup(lib, &f.stackup)?;
    let rules = if f.rules.is_empty() {
        None
    } else {
        Some(library_item::<RuleSet>(lib, StoreKind::Rules, &f.rules)?)
    };
    let output_job = if f.outjob.is_empty() {
        None
    } else {
        Some(library_item::<OutputJob>(lib, StoreKind::Outputs, &f.outjob)?)
    };
    let variants = if f.variants.is_empty() {
        None
    } else {
        Some(library_item::<Vec<Variant>>(lib, StoreKind::Variants, &f.variants)?)
    };
    Ok(ProjectTemplate {
        board_w: Nm::from_mm_f32(f.board_w),
        board_h: Nm::from_mm_f32(f.board_h),
        stackup: Some((sname, s)),
        sheet_template: Some((tname, t)),
        rules,
        rules_item: (!f.rules.is_empty()).then(|| f.rules.clone()),
        output_job,
        output_job_item: (!f.outjob.is_empty()).then(|| f.outjob.clone()),
        variants,
        ..Default::default()
    })
}

fn lib_edit_id() -> egui::Id {
    egui::Id::new("pref_lib_edit")
}

/// Asks the app to open library item (kind, name) as a document after the current frame.
pub(super) fn request_lib_edit(ctx: &egui::Context, kind: StoreKind, name: String) {
    ctx.data_mut(|d| d.insert_temp(lib_edit_id(), (kind, name)));
}

/// The open request made by the Preferences page this frame, if any.
pub(super) fn take_lib_edit(ctx: &egui::Context) -> Option<(StoreKind, String)> {
    ctx.data_mut(|d| {
        let id = lib_edit_id();
        let req = d.get_temp::<(StoreKind, String)>(id);
        d.remove::<(StoreKind, String)>(id);
        req
    })
}

/// A row of the New Project page: the label right-aligned in a 130 px column, then `add`, which may stack
/// widgets (a drop-down and its one-line description).
fn form_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(130.0, 22.0), Sense::hover());
        ui.painter().text(
            r.right_center() - vec2(6.0, 0.0),
            Align2::RIGHT_CENTER,
            label,
            FontId::proportional(13.0),
            pal::TEXT,
        );
        ui.vertical(add);
    });
    ui.add_space(4.0);
}

/// A drop-down of the library items of `kind`: the Preferences default is marked " (default)", Variants has
/// a "(none)" entry. The selected item's description is shown under it, one line.
fn item_combo(ui: &mut egui::Ui, label: &str, kind: StoreKind, value: &mut String, default: &str, lib: &Path) {
    let items = store::items(lib, kind);
    let shown = if value.is_empty() { "(none)".to_string() } else { value.clone() };
    crate::ui_kit::combo(ui, ("np_item", label), shown, crate::ui_kit::ComboW::Medium, |ui| {
        if kind == StoreKind::Variants {
            ui.selectable_value(value, String::new(), marked("(none)", default.is_empty()));
        }
        for it in &items {
            ui.selectable_value(value, it.name.clone(), marked(&it.name, it.name == default));
        }
    });
    let desc = items
        .iter()
        .find(|i| i.name == *value)
        .map(|i| i.description.trim().to_string())
        .filter(|d| !d.is_empty());
    if let Some(d) = desc {
        ui.add(egui::Label::new(egui::RichText::new(d).size(12.0).color(pal::WEAK)).truncate());
    }
}

impl WorkbenchApp {
    /// Folders offered by the "..." button: the workspace folder, the default folder and the
    /// folders of the recent project groups (each once).
    pub(super) fn folder_choices(&self) -> Vec<String> {
        let mut out = vec![self.prefs.workspace_dir.clone(), default_dir().display().to_string()];
        out.extend(
            self.prefs
                .recent_groups
                .iter()
                .filter_map(|g| Path::new(g).parent().map(|p| p.display().to_string())),
        );
        let mut seen = HashSet::new();
        out.into_iter().filter(|s| !s.is_empty() && seen.insert(s.clone())).collect()
    }

    /// Makes the project of the page: the library items it names, the board size. Errors (empty or used
    /// name, missing or invalid item) are returned to the page.
    pub(super) fn create_new_project(&mut self, f: &NewProjectForm) -> Result<(), String> {
        let lib = self.lib.dir.clone();
        let opts = template_for(&lib, f)?;
        let pi = create_project(&mut self.ws, &f.name, &f.folder, &opts)?;
        let ids: Vec<u64> = self.ws.projects[pi].docs.iter().map(|d| d.id).collect();
        for id in ids {
            self.state(id).modified = true;
        }
        self.expanded.insert(format!("p{pi}"));
        self.tree_sel = Some(format!("p{pi}"));
        self.status = format!("Created {}", self.ws.projects[pi].name);
        Ok(())
    }

    /// The New Project page of the Open window. Returns true when "‹ Back" was clicked.
    pub(super) fn new_project_page_ui(&mut self, ui: &mut egui::Ui, f: &mut NewProjectForm) -> bool {
        let lib = self.lib.dir.clone();
        let folders = self.folder_choices();
        let mut back = false;
        let mut reset = false;
        ui.horizontal(|ui| {
            if ui.link("‹ Back").clicked() {
                back = true;
            }
            ui.add_space(12.0);
            ui.label(ui_kit::bold_text("New Project").color(pal::TEXT));
        });
        if let Some(e) = f.error.as_ref() {
            ui.add_space(2.0);
            ui.colored_label(Color32::from_rgb(0xff, 0x8a, 0x8a), e.as_str());
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            dialogs::pref_section(ui, "Project");
            form_row(ui, "Name", |ui| {
                ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(300.0));
            });
            form_row(ui, "Folder", |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut f.folder).desired_width(250.0));
                    ui.menu_button("…", |ui| {
                        for folder in &folders {
                            if ui.button(folder.as_str()).clicked() {
                                f.folder = folder.clone();
                                ui.close_menu();
                            }
                        }
                    });
                    if ui_kit::small_bordered_button(ui, "Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Project folder").set_directory(&f.folder).pick_folder() {
                            f.folder = p.display().to_string();
                        }
                    }
                });
            });
            form_row(ui, "Board size", |ui| {
                ui.horizontal(|ui| {
                    ui.label("W");
                    ui.add(
                        egui::DragValue::new(&mut f.board_w)
                            .range(1.0..=2000.0)
                            .speed(0.5)
                            .max_decimals(2)
                            .suffix(" mm"),
                    );
                    ui.add_space(10.0);
                    ui.label("H");
                    ui.add(
                        egui::DragValue::new(&mut f.board_h)
                            .range(1.0..=2000.0)
                            .speed(0.5)
                            .max_decimals(2)
                            .suffix(" mm"),
                    );
                });
            });
            ui.add_space(10.0);
            dialogs::pref_section(ui, "Templates");
            // A fixed-height row: a right-to-left layout would take all the height left in the scroll area.
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 24.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui_kit::small_bordered_button(ui, "Reset to defaults").clicked() {
                    reset = true;
                }
            });
            ui.add_space(4.0);
            let rows: [(&str, StoreKind, String, &mut String); 5] = [
                ("Title Block", StoreKind::Templates, self.prefs.default_template.clone(), &mut f.template),
                ("Stack-Up", StoreKind::Stackups, self.prefs.default_stackup.clone(), &mut f.stackup),
                ("Design Rules", StoreKind::Rules, self.prefs.default_rules.clone(), &mut f.rules),
                ("Output Job", StoreKind::Outputs, self.prefs.default_outjob.clone(), &mut f.outjob),
                ("Variants", StoreKind::Variants, String::new(), &mut f.variants),
            ];
            for (label, kind, default, value) in rows {
                form_row(ui, label, |ui| item_combo(ui, label, kind, value, &default, &lib));
            }
        });
        if reset {
            f.reset_items(&lib, &self.prefs);
        }
        back
    }

    /// Preferences > System > Project Defaults: the template and stack-up a new project takes, with
    /// Edit... (opens the item) and New... (a copy of the current one, opened for editing).
    pub(super) fn project_defaults_page(&mut self, ui: &mut egui::Ui, draft: &mut Prefs) {
        let lib = self.lib.dir.clone();
        dialogs::pref_section(ui, "New Project");
        ui.weak("A new project takes these library items (the same defaults the General tree sets with its radios). Edit… opens an item as a document; New… copies the item and opens the copy. Variants are per project (its Settings folder), not a default.");
        ui.add_space(6.0);
        let rows: [(StoreKind, &str, &mut String); 4] = [
            (StoreKind::Templates, "Title Block", &mut draft.default_template),
            (StoreKind::Stackups, "Stack-Up", &mut draft.default_stackup),
            (StoreKind::Rules, "Rules", &mut draft.default_rules),
            (StoreKind::Outputs, "Output Job", &mut draft.default_outjob),
        ];
        for (kind, label, value) in rows {
            let names: Vec<String> = store::items(&lib, kind).into_iter().map(|i| i.name).collect();
            // On the grid of the other preference rows: the choice on the label's row, Edit… / New… on the next.
            let mut make_new = false;
            crate::ui_kit::prop_row(ui, label, |ui| make_new = library_combo(ui, label, kind, &names, value));
            crate::ui_kit::prop_row(ui, "", |ui| {
                ui.horizontal(|ui| {
                    if crate::ui_kit::fit_button(ui, "Edit…", &["Edit…", "New…"]).clicked() {
                        request_lib_edit(ui.ctx(), kind, value.clone());
                    }
                    if has_new(kind) && crate::ui_kit::fit_button(ui, "New…", &["Edit…", "New…"]).clicked() {
                        make_new = true;
                    }
                });
            });
            if make_new {
                match new_library_copy(&lib, kind, value.as_str()) {
                    Ok(n) => {
                        *value = n.clone();
                        request_lib_edit(ui.ctx(), kind, n);
                    }
                    Err(e) => self.status = e,
                }
            }
            ui.add_space(4.0);
        }
    }

    /// Opens library item `name` of `kind` for editing: a document of the hidden Library Items project
    /// (`store_ops::open_library_item`), shown with the Library bar above it.
    pub(super) fn edit_library_item(&mut self, kind: StoreKind, name: &str) {
        let dir = self.lib.dir.clone();
        match store_ops::open_library_item(&mut self.ws, &dir, kind, name) {
            Ok(id) => self.open_doc(id),
            Err(e) => self.status = e,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DocKind, Workspace, NO_VARIATION, WORKSPACE_FORMAT};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-newproject-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn empty_ws() -> Workspace {
        Workspace {
            name: "W".into(),
            projects: vec![],
            next_id: 1,
            format: WORKSPACE_FORMAT,
        }
    }

    /// The names of the Rules, OutJob and Variants documents of project `pi`, and its variant list.
    fn chosen_of(ws: &Workspace, pi: usize) -> (Option<String>, Option<String>, Vec<String>, Vec<String>) {
        let p = &ws.projects[pi];
        let rules = p.docs.iter().find_map(|d| match &d.kind {
            DocKind::Rules(r) => Some(r.name.clone()),
            _ => None,
        });
        let job = p.docs.iter().find_map(|d| match &d.kind {
            DocKind::OutJob(j) => Some(j.name.clone()),
            _ => None,
        });
        (rules, job, p.variants.clone(), p.variant_defs.iter().map(|v| v.name.clone()).collect())
    }

    #[test]
    fn the_defaults_are_the_standard_items() {
        let p = Prefs::default();
        assert_eq!(p.default_template, "Standard A4");
        assert_eq!(p.default_stackup, "2 layers 1.6 mm");
        // Built-in items are listed even with no library folder.
        let none = Path::new("/nonexistent-pcbcraft-newproject-defaults");
        assert!(store::items(none, StoreKind::Templates).iter().any(|i| i.name == p.default_template));
        assert!(store::items(none, StoreKind::Stackups).iter().any(|i| i.name == p.default_stackup));
    }

    #[test]
    fn new_library_items_are_copies_of_the_default_with_free_names() {
        let dir = temp_dir("copy");
        let first = new_library_copy(&dir, StoreKind::Templates, "Standard A4").unwrap();
        assert_eq!(first, "New template");
        let second = new_library_copy(&dir, StoreKind::Templates, "Standard A4").unwrap();
        assert_eq!(second, "New template 2");
        let stack = new_library_copy(&dir, StoreKind::Stackups, "2 layers 1.6 mm").unwrap();
        assert_eq!(stack, "New stack-up");
        let items = store::items(&dir, StoreKind::Templates);
        let copy = items.iter().find(|i| i.name == "New template").unwrap();
        let original = store::builtin_items(StoreKind::Templates)
            .into_iter()
            .find(|i| i.name == "Standard A4")
            .unwrap();
        assert_eq!(copy.data, original.data, "the copy has the data of the default");
        assert!(new_library_copy(&dir, StoreKind::Templates, "Nope").is_err());
    }

    /// The page starts with the Preferences defaults, and a default that the library lacks starts with
    /// the first item of its kind instead.
    #[test]
    fn the_page_preselects_the_preferences_defaults() {
        let lib = Path::new("/nonexistent-pcbcraft-newproject-page");
        let mut prefs = Prefs::default();
        let form = NewProjectForm::new(&empty_ws(), lib, &prefs);
        assert_eq!(form.name, "Project1");
        assert_eq!(form.folder, prefs.workspace_dir);
        assert_eq!(form.board_w, prefs.board_w);
        assert_eq!(form.board_h, prefs.board_h);
        assert_eq!(form.template, prefs.default_template);
        assert_eq!(form.stackup, prefs.default_stackup);
        assert_eq!(form.rules, prefs.default_rules);
        assert_eq!(form.outjob, prefs.default_outjob);
        assert_eq!(form.variants, "", "variants start at (none)");
        assert_eq!(marked(&form.template, true), format!("{} (default)", prefs.default_template));
        assert_eq!(marked("Other", false), "Other");
        prefs.default_rules = "Gone".into();
        let form = NewProjectForm::new(&empty_ws(), lib, &prefs);
        let first = store::items(lib, StoreKind::Rules).into_iter().next().map(|i| i.name).unwrap_or_default();
        assert_eq!(form.rules, first, "a missing default starts with the first item");
    }

    /// Create puts the chosen rules, output job and variants into the project, not the Preferences defaults.
    #[test]
    fn a_new_project_takes_the_chosen_rules_output_job_and_variants() {
        let dir = temp_dir("chosen");
        let mut rules = RuleSet::default_set();
        rules.name = "Amp rules".into();
        store::save_item(
            &dir,
            StoreKind::Rules,
            StoreItem {
                folder: String::new(),
                name: "Amp rules".into(),
                description: String::new(),
                data: serde_json::to_value(&rules).unwrap(),
            },
        )
        .unwrap();
        let job = OutputJob {
            name: "Fab only".into(),
            ..Default::default()
        };
        store::save_item(
            &dir,
            StoreKind::Outputs,
            StoreItem {
                folder: String::new(),
                name: "Fab only".into(),
                description: String::new(),
                data: serde_json::to_value(&job).unwrap(),
            },
        )
        .unwrap();
        let set = vec![
            Variant {
                alternates: Vec::new(),
                name: "Alt".into(),
                items: vec![],
            },
            Variant {
                alternates: Vec::new(),
                name: NO_VARIATION.into(),
                items: vec![],
            },
        ];
        store::save_item(
            &dir,
            StoreKind::Variants,
            StoreItem {
                folder: String::new(),
                name: "Prod".into(),
                description: String::new(),
                data: serde_json::to_value(&set).unwrap(),
            },
        )
        .unwrap();

        let prefs = Prefs::default();
        let mut form = NewProjectForm::new(&empty_ws(), &dir, &prefs);
        form.name = "Amp".into();
        form.board_w = 90.0;
        form.board_h = 50.0;
        form.rules = "Amp rules".into();
        form.outjob = "Fab only".into();
        form.variants = "Prod".into();
        let opts = template_for(&dir, &form).unwrap();
        assert_eq!(opts.board_w, Nm::from_mm_f32(90.0));
        let mut ws = empty_ws();
        let pi = create_project(&mut ws, &form.name, "", &opts).unwrap();
        let (rules_name, job_name, variants, defs) = chosen_of(&ws, pi);
        assert_eq!(rules_name.as_deref(), Some("Amp rules"));
        assert_eq!(job_name.as_deref(), Some("Fab only"));
        assert_eq!(variants, vec![NO_VARIATION.to_string(), "Alt".to_string()]);
        assert_eq!(defs, vec!["Alt".to_string()]);
    }

    /// The defaults of the Preferences are what a page with no change creates: rules and output job by name,
    /// and an empty variants row takes no variants even when the library has a set.
    #[test]
    fn the_defaults_create_the_default_rules_and_output_job_and_no_variants() {
        let dir = temp_dir("defaults");
        let set = vec![Variant {
            alternates: Vec::new(),
            name: "Alt".into(),
            items: vec![],
        }];
        store::save_item(
            &dir,
            StoreKind::Variants,
            StoreItem {
                folder: String::new(),
                name: "Prod".into(),
                description: String::new(),
                data: serde_json::to_value(&set).unwrap(),
            },
        )
        .unwrap();
        let mut prefs = Prefs::default();
        prefs.default_rules = "HDI".into();
        prefs.default_outjob = "Assembly".into();
        let form = NewProjectForm::new(&empty_ws(), &dir, &prefs);
        let opts = template_for(&dir, &form).unwrap();
        let mut ws = empty_ws();
        let pi = create_project(&mut ws, &form.name, "", &opts).unwrap();
        let (rules_name, job_name, variants, defs) = chosen_of(&ws, pi);
        assert_eq!(rules_name.as_deref(), Some("HDI"));
        assert_eq!(job_name.as_deref(), Some("Assembly"));
        assert_eq!(variants, vec![NO_VARIATION.to_string()], "{variants:?}");
        assert!(defs.is_empty());
    }

    /// "(none)" rules and output job take the built-in items of the project; a missing item is an error.
    #[test]
    fn an_empty_rules_row_takes_the_built_in_rules_and_a_missing_item_is_an_error() {
        let dir = temp_dir("none");
        let mut form = NewProjectForm::new(&empty_ws(), &dir, &Prefs::default());
        form.rules.clear();
        form.outjob.clear();
        let opts = template_for(&dir, &form).unwrap();
        assert!(opts.rules.is_none() && opts.output_job.is_none() && opts.variants.is_none());
        form.rules = "Nope".into();
        let err = template_for(&dir, &form).unwrap_err();
        assert!(err.contains("Nope"), "{err}");
    }

    /// The defaults say "Title Block" where they name the sheet template, like the General tree does.
    #[test]
    fn the_defaults_name_the_template_title_block() {
        use super::super::view_general::GenCat;
        assert_eq!(GenCat::Templates.label(), "Title Block");
        assert_eq!(GenCat::from_key("variants"), None, "no Variants default");
    }
}
