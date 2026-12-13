//! The General libraries as a tree in the General panel, styled like the Projects tree. Two
//! sections, each with a header: Templates (one node per kind: Title Block, Stack-up, Rules, Output Job,
//! with its items below) and Components (the library components). A click on an item opens it: a
//! document item in its editor (`edit_library_item`, with the Library bar above it), a component in the
//! component editor. On a document item, the radio on the right sets the default that a new project
//! takes (Preferences > Project Defaults). Right-click: New and Import on a kind; Duplicate, Rename,
//! Delete and Export on an item. Built-in items show a lock. Variants belong to each project (its
//! Settings folder), not here.
//!
//! Projects use the same files: a project copies an item when it uses it, so the tree never changes a
//! project.

use super::*;
use crate::library::{LibComponent, Library};
use crate::model::LibView;
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::ui_kit;
use eframe::egui::{pos2, vec2, Rect, Sense, Stroke};
use serde_json::json;
use std::collections::BTreeSet;

/// One kind of the General libraries, in the order of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GenCat {
    Templates,
    Stackups,
    Rules,
    Outputs,
    Components,
}

/// The sections of the tree: a header each, then the kinds it holds. The Components section is the
/// library itself: its items sit directly under the header.
pub(super) const SECTIONS: [(&str, &[GenCat]); 2] = [
    ("Templates", &[GenCat::Templates, GenCat::Stackups, GenCat::Rules, GenCat::Outputs]),
    ("Components", &[GenCat::Components]),
];

impl GenCat {
    pub(super) const ALL: [GenCat; 5] = [GenCat::Templates, GenCat::Stackups, GenCat::Rules, GenCat::Outputs, GenCat::Components];

    /// The name shown in the tree.
    pub(super) fn label(self) -> &'static str {
        match self {
            GenCat::Templates => "Title Block",
            GenCat::Stackups => "Stack-up",
            GenCat::Rules => "Rules",
            GenCat::Outputs => "Output Job",
            GenCat::Components => "Components",
        }
    }

    /// The library kind of a document kind; None for components, which have their own file.
    pub(super) fn store(self) -> Option<StoreKind> {
        match self {
            GenCat::Templates => Some(StoreKind::Templates),
            GenCat::Stackups => Some(StoreKind::Stackups),
            GenCat::Rules => Some(StoreKind::Rules),
            GenCat::Outputs => Some(StoreKind::Outputs),
            GenCat::Components => None,
        }
    }

    /// The key used in MCP arguments and in the tree: the store key, or "components".
    pub(super) fn key(self) -> &'static str {
        self.store().map_or("components", |k| k.key())
    }

    /// The category with this key (`key()`), ignoring case.
    pub(super) fn from_key(key: &str) -> Option<GenCat> {
        GenCat::ALL.into_iter().find(|c| c.key().eq_ignore_ascii_case(key.trim()))
    }

    /// The icon of the kind's nodes: the same icons the Projects tree uses for these documents.
    fn icon(self) -> ui_kit::Icon {
        match self {
            GenCat::Templates => ui_kit::Icon::Sch,
            GenCat::Stackups => ui_kit::Icon::Stackup,
            GenCat::Rules => ui_kit::Icon::Rules,
            GenCat::Outputs => ui_kit::Icon::OutJob,
            GenCat::Components => ui_kit::Icon::Part,
        }
    }
}

/// One item of a kind: a store item or a library component.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GenRow {
    pub(super) name: String,
    pub(super) description: String,
    /// Built into the program (cannot be changed or removed).
    pub(super) embedded: bool,
}

/// The items of `cat` in the library folder `dir`; `components` are the library's components.
pub(super) fn rows(dir: &std::path::Path, components: &[LibComponent], cat: GenCat) -> Vec<GenRow> {
    match cat.store() {
        Some(kind) => store::items(dir, kind)
            .into_iter()
            .map(|i| GenRow {
                embedded: store::is_builtin(kind, &i.name),
                name: i.name,
                description: i.description,
            })
            .collect(),
        None => components
            .iter()
            .map(|c| GenRow {
                name: c.name.clone(),
                description: c.description.clone(),
                embedded: false,
            })
            .collect(),
    }
}

/// The default item of a document kind: the one a new project takes. None for components.
pub(super) fn default_name(prefs: &Prefs, cat: GenCat) -> Option<&str> {
    match cat {
        GenCat::Templates => Some(prefs.default_template.as_str()),
        GenCat::Stackups => Some(prefs.default_stackup.as_str()),
        GenCat::Rules => Some(prefs.default_rules.as_str()),
        GenCat::Outputs => Some(prefs.default_outjob.as_str()),
        GenCat::Components => None,
    }
}

/// Makes item `name` of `cat` the default for new projects. Returns false for components.
pub(super) fn set_default(prefs: &mut Prefs, cat: GenCat, name: &str) -> bool {
    let field = match cat {
        GenCat::Templates => &mut prefs.default_template,
        GenCat::Stackups => &mut prefs.default_stackup,
        GenCat::Rules => &mut prefs.default_rules,
        GenCat::Outputs => &mut prefs.default_outjob,
        GenCat::Components => return false,
    };
    *field = name.to_string();
    true
}

/// `base`, or `base 2`, `base 3`, ... so that no name of `taken` is used.
pub(super) fn free_name(taken: &[String], base: &str) -> String {
    if !taken.iter().any(|t| t == base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !taken.iter().any(|t| t == n))
        .expect("some number is free")
}

/// A new item of `kind`: a copy of its first built-in item (an empty list for kinds without any),
/// named "New <label>" under a free name. Returns the name.
pub(super) fn new_store_item(dir: &std::path::Path, kind: StoreKind, label: &str) -> Result<String, String> {
    let data = store::builtin_items(kind).into_iter().next().map_or_else(|| json!([]), |i| i.data);
    let taken: Vec<String> = store::items(dir, kind).into_iter().map(|i| i.name).collect();
    let name = free_name(&taken, &format!("New {label}"));
    store::save_item(
        dir,
        kind,
        StoreItem {
            name: name.clone(),
            description: String::new(),
            folder: String::new(),
            data,
        },
    )?;
    Ok(name)
}

/// A copy of the item `from` of `kind` under a free name ("<from> copy"). Returns the new name.
pub(super) fn duplicate_store_item(dir: &std::path::Path, kind: StoreKind, from: &str) -> Result<String, String> {
    let items = store::items(dir, kind);
    let data = items
        .iter()
        .find(|i| i.name == from)
        .map(|i| i.data.clone())
        .ok_or_else(|| format!("No {} item called '{from}'", kind.key()))?;
    let taken: Vec<String> = items.iter().map(|i| i.name.clone()).collect();
    let name = free_name(&taken, &format!("{from} copy"));
    store::save_item(
        dir,
        kind,
        StoreItem {
            name: name.clone(),
            description: format!("Copy of {from}"),
            folder: String::new(),
            data,
        },
    )?;
    Ok(name)
}

/// Writes the one item `name` of `kind` to `file`, as a library file that holds only that item.
pub(super) fn export_item(dir: &std::path::Path, kind: StoreKind, name: &str, file: &std::path::Path) -> Result<(), String> {
    let item = store::items(dir, kind)
        .into_iter()
        .find(|i| i.name == name)
        .ok_or_else(|| format!("No {} item called '{name}'", kind.key()))?;
    let text = serde_json::to_string_pretty(&json!({ "format": store::STORE_FORMAT, "items": [item] })).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))
}

/// A copy of component `i` of the library under a free name. Returns the new name.
pub(super) fn duplicate_component(lib: &mut Library, i: usize) -> Result<String, String> {
    let mut c = lib.items.get(i).cloned().ok_or("No such component")?;
    let name = lib.unique_name(&format!("{} copy", c.name));
    c.name = name.clone();
    lib.upsert(c, None)?;
    Ok(name)
}

/// Renames component `i` to `to`; the name must not be used by another component.
pub(super) fn rename_component(lib: &mut Library, i: usize, to: &str) -> Result<(), String> {
    let mut c = lib.items.get(i).cloned().ok_or("No such component")?;
    c.name = to.trim().to_string();
    lib.upsert(c, Some(i)).map(|_| ())
}

/// The tree key of an item: "<kind key>/<name>".
fn item_key(cat: GenCat, name: &str) -> String {
    format!("{}/{name}", cat.key())
}

/// The tree key of a library node: "lib/<name>".
fn lib_key(name: &str) -> String {
    format!("lib/{name}")
}

/// Every key of the tree that can be opened or closed: each kind row under Templates, and each library node
/// (`libs`: the library names) under Components. The two section headers are fixed (always open, no arrow),
/// so they have no key. The panel's "Expand All" opens exactly these keys; "Collapse All" closes them.
pub(super) fn general_tree_keys(libs: &[String]) -> Vec<String> {
    let mut keys = vec![];
    for (_, cats) in SECTIONS {
        if cats != [GenCat::Components] {
            keys.extend(cats.iter().map(|c| c.key().to_string()));
        } else {
            keys.extend(libs.iter().map(|n| lib_key(n)));
        }
    }
    keys
}

/// Opens every key of the General tree (`open` true) or closes them all (false).
pub(super) fn set_all_open(ctx: &egui::Context, open: bool, libs: &[String]) {
    let mut tree = load_tree(ctx);
    tree.open = if open {
        general_tree_keys(libs).into_iter().collect()
    } else {
        BTreeSet::new()
    };
    store_tree(ctx, tree);
}

/// What the tree remembers between frames: the open kinds, the selected row, a rename or delete question,
/// and the last message.
#[derive(Clone, Default)]
struct TreeState {
    open: BTreeSet<String>,
    sel: Option<String>,
    dialog: Option<TreeDialog>,
    msg: Option<String>,
}

#[derive(Clone)]
enum TreeDialog {
    Rename { cat: GenCat, from: String, to: String },
    Delete { cat: GenCat, name: String },
    NewLibrary { to: String },
    RenameLibrary { from: String, to: String },
    DeleteLibrary { name: String },
}

/// A click in the tree, applied after the tree is drawn.
enum TreeAct {
    Toggle(String),
    New(GenCat),
    Import(GenCat),
    Open(GenCat, String),
    Duplicate(GenCat, String),
    Rename(GenCat, String),
    Delete(GenCat, String),
    Export(GenCat, String),
    SetDefault(GenCat, String),
    /// Components section: a new empty library, or one from a zip file.
    NewLibrary,
    ImportLibrary,
    /// A library node: rename, delete, export as zip, make active.
    RenameLibrary(String),
    DeleteLibrary(String),
    ExportLibrary(String),
    /// Copies the 3D models the library's footprints use into its `3D Models` folder (see `library_models`).
    CollectModels(String),
    ActivateLibrary(String),
    /// A library's view (Components, Symbols, Footprints) opens as a document.
    OpenLibrary(String, LibView),
    /// Explore: the system file manager shows this file or folder.
    Reveal(std::path::PathBuf),
}

fn tree_id() -> egui::Id {
    egui::Id::new("general_tree")
}

fn load_tree(ctx: &egui::Context) -> TreeState {
    ctx.data_mut(|d| d.get_temp::<TreeState>(tree_id()).unwrap_or_default())
}

fn store_tree(ctx: &egui::Context, tree: TreeState) {
    ctx.data_mut(|d| d.insert_temp(tree_id(), tree));
}

/// The menu of the Components section: New Library and Import Library.
fn library_section_menu(ui: &mut egui::Ui, root: &std::path::Path, acts: &mut Vec<TreeAct>) {
    if ui.button("New Library...").clicked() {
        acts.push(TreeAct::NewLibrary);
        ui.close_menu();
    }
    if ui.button("Import Library...").clicked() {
        acts.push(TreeAct::ImportLibrary);
        ui.close_menu();
    }
    if let Some(p) = explore_on_disk(ui, root) {
        acts.push(TreeAct::Reveal(p));
    }
}

/// The "Explore" row of a General tree item: clicked, it gives back the path to show. Disabled while the
/// path is not on disk yet.
fn explore_on_disk(ui: &mut egui::Ui, path: &std::path::Path) -> Option<std::path::PathBuf> {
    let on_disk = path.exists().then(|| path.to_path_buf());
    super::menus::explore_row(ui, on_disk, "Not on disk yet")
}

/// The menu of a kind: New, and Import for the document kinds.
fn kind_menu(ui: &mut egui::Ui, cat: GenCat, acts: &mut Vec<TreeAct>) {
    if ui.button("New").clicked() {
        acts.push(TreeAct::New(cat));
        ui.close_menu();
    }
    if cat.store().is_some() && ui.button("Import...").clicked() {
        acts.push(TreeAct::Import(cat));
        ui.close_menu();
    }
}

/// The icon of a library view's node: components, symbols and footprints.
pub(super) fn view_icon(view: LibView) -> ui_kit::Icon {
    match view {
        LibView::Components => ui_kit::Icon::Part,
        LibView::Symbols => ui_kit::Icon::Sch,
        LibView::Footprints => ui_kit::Icon::Pcb,
        LibView::Templates => ui_kit::Icon::Part,
    }
}

/// The radio at the right end of the row `rect` (a default: filled when `on`). Returns (clicked, hovered);
/// a click on the radio doesn't select or open the row, so the caller checks `hovered` first.
fn radio(ui: &mut egui::Ui, rect: Rect, id: egui::Id, on: bool, tip: &str) -> (bool, bool) {
    let c = pos2(rect.right() - 14.0, rect.center().y);
    let hit = ui.interact(Rect::from_center_size(c, vec2(18.0, 18.0)), id, Sense::click());
    let p = ui.painter();
    p.circle_stroke(c, 5.5, Stroke::new(1.2_f32, if on { pal::ACCENT } else { pal::WEAK }));
    if on {
        p.circle_filled(c, 3.0, pal::ACCENT);
    }
    let hovered = hit.hovered();
    (hit.on_hover_text(tip).clicked(), hovered)
}

/// A padlock drawn at the centre `c` (built-in items): the shared closed padlock of `ui_kit::lock_toggle`.
fn paint_lock(p: &egui::Painter, c: egui::Pos2) {
    ui_kit::paint_padlock(p, Rect::from_center_size(c, vec2(14.0, 14.0)), true, pal::WEAK);
}

impl WorkbenchApp {
    /// The General panel: the tree of the sections, the kinds and their items.
    pub(super) fn general_panel(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let mut tree = load_tree(&ctx);
        let mut acts: Vec<TreeAct> = vec![];
        if let Some(line) = self.model_job_line() {
            ui.label(line);
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        egui::ScrollArea::vertical()
            .id_salt("general_tree_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (title, cats) in SECTIONS {
                    // A section header is fixed: no arrow, always open.
                    let (r, _) = ui_kit::tree_row(ui, 0, None, None, title, true, false);
                    if cats == [GenCat::Components] {
                        // the libraries sit directly under the header; New and Import are on the header
                        let root = self.libs.root.clone();
                        r.context_menu(|ui| library_section_menu(ui, &root, &mut acts));
                        for name in self.libs.names.clone() {
                            self.library_node(ui, &name, &mut tree, &mut acts);
                        }
                        continue;
                    }
                    for &cat in cats {
                        let key = cat.key().to_string();
                        let kind_open = tree.open.contains(&key);
                        let (r, toggled) = ui_kit::tree_row(
                            ui,
                            1,
                            Some(kind_open),
                            Some(cat.icon()),
                            cat.label(),
                            true,
                            tree.sel.as_deref() == Some(key.as_str()),
                        );
                        if toggled || r.clicked() {
                            acts.push(TreeAct::Toggle(key.clone()));
                        }
                        r.context_menu(|ui| kind_menu(ui, cat, &mut acts));
                        if kind_open {
                            self.item_rows(ui, cat, 2, &mut tree, &mut acts);
                        }
                    }
                }
            });
        for act in acts {
            self.tree_act(act, &mut tree);
        }
        self.tree_dialog(&ctx, &mut tree);
        if let Some(m) = tree.msg.clone() {
            ui.add_space(4.0);
            ui.weak(m);
        }
        store_tree(&ctx, tree);
    }

    /// A library of the Components section: its node (radio: the default library; menu: Rename, Delete, Export,
    /// Set as active) and, when open, its three views with their counts. A view opens its document in the
    /// central area.
    fn library_node(&self, ui: &mut egui::Ui, name: &str, tree: &mut TreeState, acts: &mut Vec<TreeAct>) {
        let key = lib_key(name);
        let open = tree.open.contains(&key);
        let active = self.libs.active == name;
        let (r, toggled) = ui_kit::tree_row(
            ui,
            1,
            Some(open),
            Some(ui_kit::Icon::ProjectLibrary),
            name,
            true,
            tree.sel.as_deref() == Some(key.as_str()),
        );
        let (picked, on_radio) = radio(ui, r.rect, ui.id().with(("general_lib_default", name)), active, "Default library");
        if picked {
            acts.push(TreeAct::ActivateLibrary(name.to_string()));
        }
        if toggled || (r.clicked() && !on_radio) {
            acts.push(TreeAct::Toggle(key.clone()));
        }
        r.context_menu(|ui| {
            if ui.button("Rename...").clicked() {
                acts.push(TreeAct::RenameLibrary(name.to_string()));
                ui.close_menu();
            }
            if ui.button("Delete").clicked() {
                acts.push(TreeAct::DeleteLibrary(name.to_string()));
                ui.close_menu();
            }
            if ui.button("Export...").clicked() {
                acts.push(TreeAct::ExportLibrary(name.to_string()));
                ui.close_menu();
            }
            if ui.button("Collect 3D Models into Library").clicked() {
                acts.push(TreeAct::CollectModels(name.to_string()));
                ui.close_menu();
            }
            if !active && ui.button("Set as active").clicked() {
                acts.push(TreeAct::ActivateLibrary(name.to_string()));
                ui.close_menu();
            }
            if let Some(p) = explore_on_disk(ui, &self.libs.dir_of(name)) {
                acts.push(TreeAct::Reveal(p));
            }
        });
        if !open {
            return;
        }
        let (components, symbols, footprints, templates) = Library::counts(&self.libs.dir_of(name));
        for (view, n) in LibView::ALL.into_iter().zip([components, symbols, footprints, templates]) {
            let vkey = format!("{key}/{}", view.key());
            let text = format!("{} ({n})", view.label());
            let (r, _) = ui_kit::tree_row(ui, 2, None, Some(view_icon(view)), &text, false, tree.sel.as_deref() == Some(vkey.as_str()));
            if r.clicked() {
                tree.sel = Some(vkey);
                acts.push(TreeAct::OpenLibrary(name.to_string(), view));
            }
        }
    }

    /// The item rows of `cat` at `depth`: the radio of a document kind, the lock of a built-in item, and
    /// the menu of an item.
    fn item_rows(&self, ui: &mut egui::Ui, cat: GenCat, depth: usize, tree: &mut TreeState, acts: &mut Vec<TreeAct>) {
        for row in rows(&self.lib.dir, &self.lib.items, cat) {
            let ikey = item_key(cat, &row.name);
            let (r, _) = ui_kit::tree_row(ui, depth, None, Some(cat.icon()), &row.name, false, tree.sel.as_deref() == Some(ikey.as_str()));
            let rect = r.rect;
            let mut on_radio = false;
            if row.embedded {
                paint_lock(ui.painter(), pos2(rect.right() - 36.0, rect.center().y));
            }
            if let Some(default) = default_name(&self.prefs, cat) {
                let (picked, hovered) = radio(
                    ui,
                    rect,
                    ui.id().with(("general_default", &ikey)),
                    default == row.name,
                    "Default for new projects",
                );
                on_radio = hovered;
                if picked {
                    acts.push(TreeAct::SetDefault(cat, row.name.clone()));
                }
            }
            if r.clicked() && !on_radio {
                tree.sel = Some(ikey.clone());
                acts.push(TreeAct::Open(cat, row.name.clone()));
            }
            r.context_menu(|ui| {
                if ui.button("Duplicate").clicked() {
                    acts.push(TreeAct::Duplicate(cat, row.name.clone()));
                    ui.close_menu();
                }
                if !row.embedded && ui.button("Rename...").clicked() {
                    acts.push(TreeAct::Rename(cat, row.name.clone()));
                    ui.close_menu();
                }
                if !row.embedded && ui.button("Delete").clicked() {
                    acts.push(TreeAct::Delete(cat, row.name.clone()));
                    ui.close_menu();
                }
                if ui.button("Export...").clicked() {
                    acts.push(TreeAct::Export(cat, row.name.clone()));
                    ui.close_menu();
                }
                // the store file of the kind (Templates.json and so on), or the library's components file
                let file = match cat.store() {
                    Some(kind) => store::path(&self.lib.dir, kind),
                    None => self.lib.dir.join(crate::library::LIB_FILE),
                };
                if let Some(p) = explore_on_disk(ui, &file) {
                    acts.push(TreeAct::Reveal(p));
                }
            });
        }
    }

    /// Applies one click of the tree.
    fn tree_act(&mut self, act: TreeAct, tree: &mut TreeState) {
        let dir = self.lib.dir.clone();
        match act {
            TreeAct::Toggle(key) => {
                if !tree.open.remove(&key) {
                    tree.open.insert(key);
                }
            }
            TreeAct::NewLibrary => tree.dialog = Some(TreeDialog::NewLibrary { to: String::new() }),
            TreeAct::ImportLibrary => {
                if let Some(file) = rfd::FileDialog::new()
                    .set_title("Import library")
                    .set_directory(&self.libs.root)
                    .add_filter("Library zip", &["zip"])
                    .pick_file()
                {
                    tree.msg = Some(match self.libs.import(&file, None) {
                        Ok(name) => {
                            tree.open.insert(lib_key(&name));
                            self.libraries_changed();
                            format!("Imported the library {name}")
                        }
                        Err(e) => e,
                    });
                }
            }
            TreeAct::RenameLibrary(name) => tree.dialog = Some(TreeDialog::RenameLibrary { from: name.clone(), to: name }),
            TreeAct::DeleteLibrary(name) => tree.dialog = Some(TreeDialog::DeleteLibrary { name }),
            TreeAct::CollectModels(name) => {
                let dir = self.libs.dir_of(&name);
                tree.msg = Some(match self.collect_library_models(&dir) {
                    Ok(r) => format!("'{name}': {}", r.summary()),
                    Err(e) => format!("'{name}': {e}"),
                });
            }
            TreeAct::ExportLibrary(name) => {
                if let Some(file) = rfd::FileDialog::new()
                    .set_title("Export library")
                    .set_directory(&self.prefs.workspace_dir)
                    .set_file_name(format!("{name}.zip"))
                    .add_filter("Library zip", &["zip"])
                    .save_file()
                {
                    tree.msg = Some(match self.libs.export(&name, &file) {
                        Ok(n) => format!("Exported '{name}' ({n} files) to {}", file.display()),
                        Err(e) => e,
                    });
                }
            }
            TreeAct::ActivateLibrary(name) => {
                self.choose_library(&name);
                tree.msg = Some(format!("'{name}' is the active library"));
            }
            TreeAct::OpenLibrary(name, view) => {
                self.open_lib_view(&name, view);
            }
            TreeAct::Reveal(path) => {
                if let Err(e) = crate::util::reveal_in_file_manager(&path) {
                    tree.msg = Some(e);
                }
            }
            TreeAct::New(cat) => match cat.store() {
                Some(kind) => match new_store_item(&dir, kind, cat.label()) {
                    Ok(name) => {
                        tree.open.insert(cat.key().to_string());
                        tree.sel = Some(item_key(cat, &name));
                        tree.msg = Some(format!("Added '{name}'"));
                    }
                    Err(e) => tree.msg = Some(e),
                },
                None => self.open_local_editor(None, LibComponent::blank()),
            },
            TreeAct::Import(cat) => {
                if let (Some(kind), Some(file)) = (
                    cat.store(),
                    rfd::FileDialog::new()
                        .set_title("Import items")
                        .set_directory(&dir)
                        .add_filter("JSON", &["json"])
                        .pick_file(),
                ) {
                    tree.msg = Some(match store::import_items(&dir, kind, &file) {
                        Ok(r) => format!(
                            "Imported {}, skipped {}{}",
                            r.added.len(),
                            r.skipped.len(),
                            r.skipped.first().map_or(String::new(), |s| format!(": {s}"))
                        ),
                        Err(e) => e,
                    });
                }
            }
            TreeAct::Open(cat, name) => match cat.store() {
                Some(kind) => self.edit_library_item(kind, &name),
                None => {
                    if let Some(i) = self.lib.find(&name) {
                        let c = self.lib.items[i].clone();
                        self.open_local_editor(Some(i), c);
                    }
                }
            },
            TreeAct::Duplicate(cat, name) => {
                let r = match cat.store() {
                    Some(kind) => duplicate_store_item(&dir, kind, &name),
                    None => self
                        .lib
                        .find(&name)
                        .ok_or_else(|| "No such component".to_string())
                        .and_then(|i| duplicate_component(&mut self.lib, i)),
                };
                match r {
                    Ok(copy) => {
                        tree.sel = Some(item_key(cat, &copy));
                        tree.msg = Some(format!("Copied to '{copy}'"));
                    }
                    Err(e) => tree.msg = Some(e),
                }
            }
            TreeAct::Rename(cat, name) => {
                tree.dialog = Some(TreeDialog::Rename {
                    cat,
                    from: name.clone(),
                    to: name,
                })
            }
            TreeAct::Delete(cat, name) => tree.dialog = Some(TreeDialog::Delete { cat, name }),
            TreeAct::Export(cat, name) => {
                let dialog = rfd::FileDialog::new()
                    .set_title("Export item")
                    .set_directory(&self.prefs.workspace_dir)
                    .set_file_name(format!("{name}.json"))
                    .add_filter("JSON", &["json"]);
                if let Some(file) = dialog.save_file() {
                    tree.msg = Some(
                        match cat.store() {
                            Some(kind) => export_item(&dir, kind, &name, &file).map(|_| format!("Exported '{name}' to {}", file.display())),
                            // components are one file: the whole library is written
                            None => self.lib.export_to(&file).map(|_| format!("Exported the components to {}", file.display())),
                        }
                        .unwrap_or_else(|e| e),
                    );
                }
            }
            TreeAct::SetDefault(cat, name) => {
                if set_default(&mut self.prefs, cat, &name) {
                    if self.shot_path.is_none() {
                        self.prefs.save();
                    }
                    tree.msg = Some(format!("'{name}' is the default {}", cat.label()));
                }
            }
        }
    }

    /// The rename and delete questions of the tree (small windows).
    fn tree_dialog(&mut self, ctx: &egui::Context, tree: &mut TreeState) {
        let Some(mut dlg) = tree.dialog.take() else { return };
        let mut done = false;
        let shot = super::dialogs::DlgWin::shot_mode(ctx);
        match &mut dlg {
            TreeDialog::Rename { cat, from, to } => {
                let (cat, from) = (*cat, from.clone());
                let (mut go, mut cancel) = (false, false);
                super::dialogs::DlgWin::new("Rename", shot).size([340.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!("New name for '{from}'"));
                    ui.add(egui::TextEdit::singleline(to).desired_width(240.0));
                    match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                        Some(0) => go = true,
                        Some(_) => cancel = true,
                        None => {}
                    }
                });
                cancel |= super::dialogs::DlgWin::take_cancel(ctx);
                if go {
                    let to = to.trim().to_string();
                    let r = match cat.store() {
                        Some(kind) => store::rename_item(&self.lib.dir, kind, &from, &to),
                        None => self
                            .lib
                            .find(&from)
                            .ok_or_else(|| "No such component".to_string())
                            .and_then(|i| rename_component(&mut self.lib, i, &to)),
                    };
                    match r {
                        Ok(()) => {
                            tree.sel = Some(item_key(cat, &to));
                            tree.msg = Some(format!("Renamed to '{to}'"));
                            done = true;
                        }
                        Err(e) => tree.msg = Some(e),
                    }
                }
                done |= cancel;
            }
            TreeDialog::Delete { cat, name } => {
                let (cat, name) = (*cat, name.clone());
                let (mut yes, mut no) = (false, false);
                super::dialogs::DlgWin::new("Delete", shot).size([340.0, 130.0]).show(ctx, |ui| {
                    ui.label(format!("Delete '{name}' from the library?"));
                    match ui_kit::dialog_labels(ui, &["Yes", "No"]) {
                        Some(0) => yes = true,
                        Some(_) => no = true,
                        None => {}
                    }
                });
                no |= super::dialogs::DlgWin::take_cancel(ctx);
                if yes {
                    let r = match cat.store() {
                        Some(kind) => store::remove_item(&self.lib.dir, kind, &name),
                        None => self
                            .lib
                            .find(&name)
                            .ok_or_else(|| "No such component".to_string())
                            .and_then(|i| self.lib.remove(i).map(|_| ())),
                    };
                    tree.msg = Some(match r {
                        Ok(()) => format!("Deleted '{name}'"),
                        Err(e) => e,
                    });
                    tree.sel = None;
                    done = true;
                }
                done |= no;
            }
            TreeDialog::NewLibrary { to } => {
                let (mut go, mut cancel) = (false, false);
                super::dialogs::DlgWin::new("New Library", shot).size([340.0, 150.0]).show(ctx, |ui| {
                    ui.label("Name of the new library");
                    ui.add(egui::TextEdit::singleline(to).desired_width(240.0));
                    match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                        Some(0) => go = true,
                        Some(_) => cancel = true,
                        None => {}
                    }
                });
                cancel |= super::dialogs::DlgWin::take_cancel(ctx);
                if go {
                    match self.libs.create(to) {
                        Ok(name) => {
                            tree.open.insert(lib_key(&name));
                            tree.msg = Some(format!("Created the library {name}"));
                            self.libraries_changed();
                            done = true;
                        }
                        Err(e) => tree.msg = Some(e),
                    }
                }
                done |= cancel;
            }
            TreeDialog::RenameLibrary { from, to } => {
                let from = from.clone();
                let (mut go, mut cancel) = (false, false);
                super::dialogs::DlgWin::new("Rename Library", shot).size([340.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!("New name for the library '{from}'"));
                    ui.add(egui::TextEdit::singleline(to).desired_width(240.0));
                    match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                        Some(0) => go = true,
                        Some(_) => cancel = true,
                        None => {}
                    }
                });
                cancel |= super::dialogs::DlgWin::take_cancel(ctx);
                if go {
                    match self.libs.rename(&from, to) {
                        Ok(new) => {
                            self.retarget_lib_docs(&from, Some(&new));
                            self.libraries_changed();
                            tree.sel = Some(lib_key(&new));
                            tree.msg = Some(format!("Renamed the library to {new}"));
                            done = true;
                        }
                        Err(e) => tree.msg = Some(e),
                    }
                }
                done |= cancel;
            }
            TreeDialog::DeleteLibrary { name } => {
                let name = name.clone();
                let (mut yes, mut no) = (false, false);
                super::dialogs::DlgWin::new("Delete Library", shot).size([380.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!("Delete the library '{name}' and its files? Its documents close."));
                    match ui_kit::dialog_labels(ui, &["Yes", "No"]) {
                        Some(0) => yes = true,
                        Some(_) => no = true,
                        None => {}
                    }
                });
                no |= super::dialogs::DlgWin::take_cancel(ctx);
                if yes {
                    match self.libs.remove(&name) {
                        Ok(()) => {
                            self.retarget_lib_docs(&name, None);
                            self.libraries_changed();
                            tree.sel = None;
                            tree.msg = Some(format!("Deleted the library {name}"));
                            done = true;
                        }
                        Err(e) => tree.msg = Some(e),
                    }
                }
                done |= no;
            }
        }
        if !done {
            tree.dialog = Some(dlg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_all_opens_every_general_key_and_collapse_all_closes_them() {
        let ctx = egui::Context::default();
        let libs: Vec<String> = vec!["PCBCraft".into(), "Team".into()];
        let keys = general_tree_keys(&libs);
        assert!(keys.contains(&"rules".to_string()) && keys.contains(&"outputs".to_string()));
        assert!(keys.contains(&"lib/Team".to_string()), "each library is a node");
        assert!(!keys.contains(&"components".to_string()), "components has no kind row");
        set_all_open(&ctx, true, &libs);
        let open = load_tree(&ctx).open;
        assert!(keys.iter().all(|k| open.contains(k)), "{keys:?} vs {open:?}");
        set_all_open(&ctx, false, &libs);
        assert!(load_tree(&ctx).open.is_empty());
    }

    /// The two section headers are fixed: they have no tree key, so Collapse All can't close them, and the
    /// collapse leaves them open (the panel always draws their children).
    #[test]
    fn sections_have_no_key_and_collapse_all_leaves_them_open() {
        let ctx = egui::Context::default();
        let libs: Vec<String> = vec!["PCBCraft".into()];
        assert!(general_tree_keys(&libs).iter().all(|k| !k.starts_with("section/")));
        set_all_open(&ctx, false, &libs);
        let open = load_tree(&ctx).open;
        assert!(open.is_empty(), "only the kinds and libraries close: {open:?}");
        let titles: Vec<&str> = SECTIONS.iter().map(|(t, _)| *t).collect();
        assert_eq!(titles, vec!["Templates", "Components"], "the headers stay");
    }

    /// The radio on a library sets the active library and the default saved in the preferences; the
    /// prefs save is off in tests, so the real prefs file is never written.
    #[test]
    fn the_library_radio_sets_the_default_library() {
        let mut app = WorkbenchApp::new_headless();
        app.libs.names = vec!["PCBCraft".into(), "Team".into()];
        app.libs.active = "PCBCraft".into();
        assert_eq!(app.prefs.default_library, "PCBCraft", "the default is PCBCraft");
        let mut tree = TreeState::default();
        app.tree_act(TreeAct::ActivateLibrary("Team".into()), &mut tree);
        assert_eq!(app.libs.active, "Team");
        assert_eq!(app.prefs.default_library, "Team");
        assert_eq!(app.lib.name(), "Team", "the Components panel follows");
    }

    /// The library nodes have one key each, following the library names.
    #[test]
    fn library_nodes_have_one_key_per_library() {
        let keys = general_tree_keys(&["A".into(), "B".into()]);
        let libs: Vec<&String> = keys.iter().filter(|k| k.starts_with("lib/")).collect();
        assert_eq!(libs, vec!["lib/A", "lib/B"]);
        assert_eq!(general_tree_keys(&[]).iter().filter(|k| k.starts_with("lib/")).count(), 0);
        assert_eq!(lib_key("Team"), "lib/Team");
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-general-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn lib_at(dir: &std::path::Path) -> Library {
        Library::open(dir.to_path_buf(), true)
    }

    #[test]
    fn categories_map_to_the_library_kinds() {
        let labels: Vec<&str> = GenCat::ALL.iter().map(|c| c.label()).collect();
        assert_eq!(labels, vec!["Title Block", "Stack-up", "Rules", "Output Job", "Components"]);
        assert_eq!(GenCat::from_key("Stackups"), Some(GenCat::Stackups));
        assert_eq!(GenCat::from_key("components"), Some(GenCat::Components));
        assert_eq!(GenCat::from_key("nope"), None);
        assert_eq!(GenCat::Outputs.store(), Some(StoreKind::Outputs));
        assert_eq!(GenCat::Components.store(), None);
    }

    /// Variants are a project's own document (Settings folder): General has no Variants kind.
    #[test]
    fn variants_are_not_a_general_category() {
        assert_eq!(GenCat::from_key("variants"), None);
        assert!(GenCat::ALL.iter().all(|c| c.store() != Some(StoreKind::Variants)));
    }

    /// The tree has two sections with a header each: Templates (Title Block, Stack-up, Rules, Output Job)
    /// and Components.
    #[test]
    fn the_tree_has_a_templates_and_a_components_section() {
        let titles: Vec<&str> = SECTIONS.iter().map(|(t, _)| *t).collect();
        assert_eq!(titles, vec!["Templates", "Components"]);
        assert_eq!(SECTIONS[0].1, &[GenCat::Templates, GenCat::Stackups, GenCat::Rules, GenCat::Outputs]);
        assert_eq!(SECTIONS[1].1, &[GenCat::Components]);
        // every kind is in exactly one section
        let mut all: Vec<GenCat> = SECTIONS.iter().flat_map(|(_, c)| c.iter().copied()).collect();
        all.sort_by_key(|c| c.key());
        let mut every = GenCat::ALL.to_vec();
        every.sort_by_key(|c| c.key());
        assert_eq!(all, every);
    }

    #[test]
    fn rows_list_builtins_then_user_items_per_category() {
        let dir = temp_dir("rows");
        let lib = lib_at(&dir);
        let rules = rows(&dir, &lib.items, GenCat::Rules);
        assert_eq!(
            rules.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            vec!["Default", "Fine pitch 0.1/0.1", "HDI"]
        );
        assert!(rules.iter().all(|r| r.embedded), "built-in rows show the lock");
        assert_eq!(rows(&dir, &lib.items, GenCat::Components).len(), lib.items.len());
    }

    #[test]
    fn new_duplicate_rename_and_delete_a_store_item() {
        let dir = temp_dir("store");
        let first = new_store_item(&dir, StoreKind::Templates, GenCat::Templates.label()).unwrap();
        assert_eq!(first, "New Title Block");
        let second = new_store_item(&dir, StoreKind::Templates, GenCat::Templates.label()).unwrap();
        assert_eq!(second, "New Title Block 2");
        let copy = duplicate_store_item(&dir, StoreKind::Templates, "Standard A4").unwrap();
        assert_eq!(copy, "Standard A4 copy");
        store::rename_item(&dir, StoreKind::Templates, &first, "Title block").unwrap();
        assert!(store::is_builtin(StoreKind::Templates, "Standard A4"));
        // built-in items are embedded: they can't be deleted, renamed or replaced
        assert!(store::remove_item(&dir, StoreKind::Templates, "Standard A4").is_err());
        assert!(store::rename_item(&dir, StoreKind::Templates, "Standard A4", "X").is_err());
        store::remove_item(&dir, StoreKind::Templates, "Title block").unwrap();
        let names: Vec<String> = rows(&dir, &[], GenCat::Templates).into_iter().map(|r| r.name).collect();
        assert!(!names.contains(&"Title block".to_string()));
        assert!(names.contains(&"New Title Block 2".to_string()));
    }

    #[test]
    fn duplicating_an_embedded_rule_set_gives_an_editable_copy() {
        let dir = temp_dir("embedded");
        let copy = duplicate_store_item(&dir, StoreKind::Rules, "HDI").unwrap();
        let row = rows(&dir, &[], GenCat::Rules).into_iter().find(|r| r.name == copy).unwrap();
        assert!(!row.embedded);
        store::remove_item(&dir, StoreKind::Rules, &copy).unwrap();
    }

    #[test]
    fn components_duplicate_rename_and_delete_in_the_library_file() {
        let dir = temp_dir("comps");
        let mut lib = lib_at(&dir);
        let before = lib.items.len();
        let c = LibComponent {
            name: "R_10k_test".into(),
            ..LibComponent::blank()
        };
        let at = lib.upsert(c, None).unwrap();
        let copy = duplicate_component(&mut lib, at).unwrap();
        assert_eq!(copy, "R_10k_test copy");
        let copy_at = lib.find(&copy).unwrap();
        rename_component(&mut lib, copy_at, "R_22k_test").unwrap();
        assert!(rename_component(&mut lib, copy_at, "R_10k_test").is_err(), "taken");
        assert_eq!(lib.items.len(), before + 2);
        // the file holds what the tree shows
        let reopened = lib_at(&dir);
        assert!(reopened.find("R_22k_test").is_some() && reopened.find("R_10k_test").is_some());
        lib.remove(copy_at).unwrap();
        assert_eq!(lib_at(&dir).items.len(), before + 1);
    }

    #[test]
    fn free_names_count_up() {
        assert_eq!(free_name(&[], "A"), "A");
        assert_eq!(free_name(&["A".into(), "A 2".into()], "A"), "A 3");
    }

    /// The radio of a kind sets the prefs field of that kind; components have no default.
    #[test]
    fn the_radio_sets_the_default_of_its_kind() {
        let mut p = Prefs::default();
        assert!(set_default(&mut p, GenCat::Rules, "HDI"));
        assert!(set_default(&mut p, GenCat::Outputs, "Full"));
        assert!(set_default(&mut p, GenCat::Templates, "Standard A4"));
        assert!(set_default(&mut p, GenCat::Stackups, "4 layers 1.6 mm"));
        assert_eq!((p.default_rules.as_str(), p.default_outjob.as_str()), ("HDI", "Full"));
        assert_eq!(default_name(&p, GenCat::Stackups), Some("4 layers 1.6 mm"));
        assert!(!set_default(&mut p, GenCat::Components, "R1"));
        assert_eq!(default_name(&p, GenCat::Components), None);
    }

    /// One item exported from General is a library file with that item only, and imports back.
    #[test]
    fn one_item_exports_to_a_file_and_imports_back() {
        let src = temp_dir("export-one");
        let dst = temp_dir("export-one-dst");
        // a user copy (a built-in name is not imported)
        let copy = duplicate_store_item(&src, StoreKind::Rules, "HDI").unwrap();
        let file = src.join("one.json");
        export_item(&src, StoreKind::Rules, &copy, &file).unwrap();
        let report = store::import_items(&dst, StoreKind::Rules, &file).unwrap();
        assert_eq!(report.added, vec![copy.clone()]);
        assert!(report.skipped.is_empty());
        assert!(export_item(&src, StoreKind::Rules, "Nope", &file).is_err());
    }

    /// An item saved through the General tree is listed by the project side: the same folder and
    /// kind feed the New Project lists, the Load from Library lists and the copy into a project.
    #[test]
    fn an_item_saved_in_general_is_listed_and_usable_by_a_project() {
        use crate::model::{Document, Project, Workspace};
        let dir = temp_dir("project-side");
        let name = new_store_item(&dir, StoreKind::Stackups, GenCat::Stackups.label()).unwrap();
        let listed: Vec<String> = store::items(&dir, StoreKind::Stackups).into_iter().map(|i| i.name).collect();
        assert!(listed.contains(&name), "{listed:?}");
        let mut ws = Workspace {
            name: "W".into(),
            projects: vec![Project::new("P.PrjPcb".into())],
            next_id: 1,
            format: crate::model::WORKSPACE_FORMAT,
        };
        let id = crate::project::store_ops::create_from_item(&mut ws, 0, &dir, StoreKind::Stackups, &name).unwrap();
        let doc: &Document = ws.projects[0].docs.iter().find(|d| d.id == id).unwrap();
        assert_eq!(doc.name, name);
        store::remove_item(&dir, StoreKind::Stackups, &name).unwrap();
        assert!(ws.projects[0].docs.iter().any(|d| d.id == id), "a copy has no live link");
    }
}
