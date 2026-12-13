//! The "Configuration" bar at the top of a document view: a title and two buttons on the right, "Save to
//! Library..." and "Load from Library...", which keep the whole configuration of the document as one item of
//! a general library kind (`StoreKind`). Also the dialog that names the item to save or picks the item to load.
//! The caller does the data part (what is saved, what a loaded item changes), so any document can use the bar.

use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::ui_kit;
use eframe::egui;
use std::path::Path;

/// The button pressed on the bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LibAction {
    Save,
    Load,
}

/// The open dialog: saving under a name, or picking an item to load (`sel`, searched by `filter`).
#[derive(Clone, Debug, Default)]
pub(super) struct LibDialog {
    pub load: bool,
    pub name: String,
    pub description: String,
    pub sel: Option<String>,
    pub filter: String,
}

/// What the person confirmed in the dialog.
#[derive(Debug)]
pub(super) enum LibResult {
    Save { name: String, description: String },
    Load(StoreItem),
}

/// The title every configuration document shows in its header.
pub(super) const TITLE: &str = "Configuration";

/// Which button a click chose: Load and Save are never pressed in the same frame, Load wins if both were.
pub(super) fn pressed(load: bool, save: bool) -> Option<LibAction> {
    if load {
        Some(LibAction::Load)
    } else if save {
        Some(LibAction::Save)
    } else {
        None
    }
}

/// The buttons show unless the document is a library item: the Library bar above it already saves and
/// closes that item, so a second Save to Library would be a duplicate.
pub(super) fn shows_buttons(library_item: bool) -> bool {
    !library_item
}

/// The Configuration header of every configuration document (Stack-up, Template, Rules, Variants, Output
/// Job): the title "Configuration" on the left, Load from Library... and Save to Library... on the right,
/// a line under it. `hover` explains the document in the title's tooltip. `library_item`: the document is
/// open as a library item, so only the title shows. Returns the button pressed this frame.
pub(super) fn header(ui: &mut egui::Ui, hover: &str, library_item: bool, origin: Option<String>) -> Option<LibAction> {
    let mut out = None;
    let group = ["Save to Library...", "Load from Library..."];
    ui.horizontal(|ui| {
        ui.label(ui_kit::title_text(TITLE)).on_hover_text(hover);
        if shows_buttons(library_item) {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // Load is drawn first so that Save sits on its left
                let load = ui_kit::fit_button(ui, "Load from Library...", &group)
                    .on_hover_text("Load a saved configuration")
                    .clicked();
                let save = ui_kit::fit_button(ui, "Save to Library...", &group)
                    .on_hover_text("Save this configuration to the library")
                    .clicked();
                out = pressed(load, save);
            });
        }
    });
    if let Some(line) = origin {
        ui.weak(line)
            .on_hover_text("This document was taken from the general library; its changes stay in this project.");
    }
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter()
        .line_segment([r.left_center(), r.right_center()], egui::Stroke::new(1.0_f32, ui_kit::pal::PANEL_LINE));
    ui.add_space(6.0);
    out
}

/// The line under the Configuration header of a project document that was copied from a general library:
/// "Copy of <item> (project only)". Changing the copy never changes the library item. None for other documents.
pub(super) fn origin_text(ws: &crate::model::Workspace, doc: u64) -> Option<String> {
    let pi = crate::project::store_ops::project_index_of(ws, doc)?;
    let origin = crate::project::store_ops::origin_of(&ws.projects[pi], doc)?;
    Some(format!("Copy of {} (project only)", origin.item))
}

/// The window of a library Save / Load dialog: a DlgWin (title, close X, padding), centred over the main window.
/// Returns true when its close X was clicked (the caller treats that as Cancel).
pub(super) fn lib_window(ctx: &egui::Context, title: &str, size: [f32; 2], body: impl FnOnce(&mut egui::Ui)) -> bool {
    super::dialogs::DlgWin::take_cancel(ctx);
    super::dialogs::DlgWin::new(title, super::dialogs::DlgWin::shot_mode(ctx))
        .size(size)
        .min_size([size[0] * 0.6, size[1] * 0.6])
        .show(ctx, body);
    super::dialogs::DlgWin::take_cancel(ctx)
}

/// One selectable row of a load list: the name and the description.
fn item_row(ui: &mut egui::Ui, it: &StoreItem, selected: &mut Option<String>) {
    let label = if it.description.is_empty() {
        it.name.clone()
    } else {
        format!("{}  -  {}", it.name, it.description)
    };
    if ui.selectable_label(selected.as_deref() == Some(it.name.as_str()), label).clicked() {
        *selected = Some(it.name.clone());
    }
}

/// The folder tree of load items: the items of one folder level, and the sub-folders as headers (sorted
/// case-insensitively, the id salted with the full path so equal names in different branches don't clash).
#[derive(Default)]
struct FolderNode<'a> {
    children: std::collections::BTreeMap<(String, String), FolderNode<'a>>,
    items: Vec<&'a StoreItem>,
}

/// Lists the items of a load dialog: the items with no folder first, then the folder items as a tree.
/// `filter` keeps the items whose name, description or folder contains it (case-insensitive); a
/// non-empty filter opens every folder. Clicking a row sets `selected` to the item's name.
pub(super) fn item_tree(ui: &mut egui::Ui, items: &[StoreItem], filter: &str, selected: &mut Option<String>) {
    let needle = filter.trim().to_lowercase();
    let filtering = !needle.is_empty();
    let shown = |i: &StoreItem| !filtering || [&i.name, &i.description, &i.folder].iter().any(|s| s.to_lowercase().contains(&needle));
    for it in items.iter().filter(|i| i.folder.is_empty() && shown(i)) {
        item_row(ui, it, selected);
    }
    let mut root = FolderNode::default();
    for it in items.iter().filter(|i| !i.folder.is_empty() && shown(i)) {
        let mut node = &mut root;
        for seg in it.folder.split('/') {
            node = node.children.entry((seg.to_lowercase(), seg.to_string())).or_default();
        }
        node.items.push(it);
    }
    show_folder_node(ui, &root, "", filtering, selected);
}

fn show_folder_node(ui: &mut egui::Ui, node: &FolderNode, path: &str, open_all: bool, selected: &mut Option<String>) {
    for ((_, seg), child) in &node.children {
        let full = if path.is_empty() { seg.clone() } else { format!("{path}/{seg}") };
        egui::CollapsingHeader::new(seg.as_str())
            .id_salt(&full)
            .open(open_all.then_some(true))
            .show(ui, |ui| {
                show_folder_node(ui, child, &full, open_all, selected);
            });
    }
    for it in &node.items {
        item_row(ui, it, selected);
    }
}

/// Draws the dialog when one is open. Returns what the person confirmed (the dialog then closes); the
/// caller saves or applies it. `noun` names the kind of configuration in the title, e.g. "rules".
pub(super) fn dialog(ctx: &egui::Context, dlg: &mut Option<LibDialog>, kind: StoreKind, dir: &Path, noun: &str) -> Option<LibResult> {
    let mut d = dlg.take()?;
    let items = store::items(dir, kind);
    let title = if d.load {
        format!("Load {noun} from Library")
    } else {
        format!("Save {noun} to Library")
    };
    let mut done = false;
    let mut result = None;
    let size = if d.load { [420.0, 460.0] } else { [380.0, 380.0] };
    let closed = lib_window(ctx, &title, size, |ui| {
        ui.set_min_width(300.0);
        if d.load {
            if items.is_empty() {
                ui.label("The library has no saved items of this kind yet.");
            }
            ui_kit::search_field(ui, &mut d.filter, "Search");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                item_tree(ui, &items, &d.filter, &mut d.sel);
            });
            ui.add_space(6.0);
            let picked = d.sel.as_ref().and_then(|n| items.iter().find(|i| &i.name == n)).cloned();
            match ui_kit::dialog_labels_enabled(ui, &[("Load", picked.is_some()), ("Cancel", true)]) {
                Some(0) => {
                    result = picked.map(LibResult::Load);
                    done = true;
                }
                Some(_) => done = true,
                None => {}
            }
        } else {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0));
            });
            ui.horizontal(|ui| {
                ui.label("Description");
                ui.add(egui::TextEdit::singleline(&mut d.description).desired_width(190.0));
            });
            let user: Vec<&StoreItem> = items.iter().filter(|i| !store::is_builtin(kind, &i.name)).collect();
            if !user.is_empty() {
                ui.label("Saved items (click to replace one):");
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for it in user {
                        if ui.selectable_label(d.name == it.name, it.name.as_str()).clicked() {
                            d.name = it.name.clone();
                            d.description = it.description.clone();
                        }
                    }
                });
            }
            ui.add_space(6.0);
            match ui_kit::dialog_labels_enabled(ui, &[("Save", !d.name.trim().is_empty()), ("Cancel", true)]) {
                Some(0) => {
                    result = Some(LibResult::Save {
                        name: d.name.trim().to_string(),
                        description: d.description.clone(),
                    });
                    done = true;
                }
                Some(_) => done = true,
                None => {}
            }
        }
    });
    if !closed && !done {
        *dlg = Some(d);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{RuleKind, RuleSet};
    use crate::project::library_store::{self as store};
    use crate::units::Nm;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pcbcraft-libbar-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A rule set goes to the library as a Rules item and comes back equal; a built-in item loads too.
    #[test]
    fn header_buttons_report_the_press_and_hide_for_library_items() {
        assert_eq!(pressed(true, false), Some(LibAction::Load));
        assert_eq!(pressed(false, true), Some(LibAction::Save));
        assert_eq!(pressed(true, true), Some(LibAction::Load));
        assert_eq!(pressed(false, false), None);
        assert!(shows_buttons(false));
        assert!(!shows_buttons(true));
    }

    #[test]
    fn rules_round_trip_through_the_library() {
        let dir = temp_dir("rules");
        let mut rs = RuleSet::default_set();
        rs.name = "Doc".into();
        if let Some(r) = rs.rules.iter_mut().find(|r| r.name == "Clearance") {
            r.kind = RuleKind::Clearance { min: Nm::from_mm(0.125) };
        }
        let data = serde_json::to_value(&rs).unwrap();
        store::save_item(
            &dir,
            StoreKind::Rules,
            StoreItem {
                name: "My set".into(),
                description: "tight".into(),
                folder: String::new(),
                data,
            },
        )
        .unwrap();
        let items = store::items(&dir, StoreKind::Rules);
        let mine = items.iter().find(|i| i.name == "My set").expect("saved item listed");
        assert_eq!(mine.description, "tight");
        let back: RuleSet = serde_json::from_value(mine.data.clone()).unwrap();
        assert_eq!(back, rs);
        // a built-in item of the kind parses as a rule set
        let hdi = items.iter().find(|i| i.name == "HDI").expect("built-in HDI listed");
        assert!(serde_json::from_value::<RuleSet>(hdi.data.clone()).is_ok());
        assert!(store::path(&dir, StoreKind::Rules).exists());
        // data that is not a rule set is refused
        let bad = StoreItem {
            name: "bad".into(),
            description: String::new(),
            folder: String::new(),
            data: serde_json::json!({"x": 1}),
        };
        assert!(store::save_item(&dir, StoreKind::Rules, bad).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
