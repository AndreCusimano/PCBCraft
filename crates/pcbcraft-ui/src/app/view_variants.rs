//! Central view of the variants document: the components of the project against its variants
//! (Fitted, Not Fitted, or Alternate with a value), the parameter overrides of the selected component,
//! and the variant toolbar. Every edit is one step of the document's own undo history (`VariantsDoc`).
//! The cell helpers below are pure functions on `Project`; the variant model is in `model/variant.rs`.

use super::library_bar::{self, LibAction};
use super::*;
use crate::library::{builtin_default_footprint, Library};
use crate::model::{PartType, Project, Variant, VariantItem, NO_VARIATION};
use crate::output::bom::natural_cmp;
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::project::store_ops;
use std::collections::HashSet;
use std::path::Path;

const ALTERNATE_COLOUR: Color32 = Color32::from_rgb(0xd8, 0xa8, 0x4a);

/// One row of the table: a component. The parts of a multi-part symbol share one row.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct VariantRow {
    pub designator: String,
    /// The schematic value (the Comment column).
    pub comment: String,
    pub footprint: String,
}

/// What a variant does to one component: its Type in the variant, or Fitted with a value.
#[derive(Clone, Debug, PartialEq)]
pub enum CellState {
    Fitted,
    NotInBom,
    DoNotPlace,
    /// Fitted with a `Value` override; empty when the component has other overrides only.
    Alternate(String),
}

/// The variant part of a project, as the undo history keeps it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct VariantsSnap {
    variants: Vec<String>,
    current_variant: usize,
    variant_defs: Vec<Variant>,
}

/// Per-document state of the variants view: undo history and the view's selection and text fields.
#[derive(Default)]
pub struct VariantsDoc {
    undo: Vec<VariantsSnap>,
    redo: Vec<VariantsSnap>,
    /// The state at the last idle point. An undo step is pushed when a frame ends with the state changed
    /// and no text field of the view has focus, so typing in a field is one step.
    base: Option<VariantsSnap>,
    /// A text field of the view had focus in the last frame.
    editing: bool,
    sel_variant: Option<String>,
    sel_row: Option<String>,
    filter: String,
    only_varied: bool,
    new_name: String,
    rename_to: String,
    param_name: String,
    param_value: String,
    /// The "Save to Library" / "Load from Library" dialog, when open.
    lib: Option<LibDialog>,
}

/// The configuration dialog of the Variants document (the same shape as the stack-up's).
#[derive(Clone, Debug, Default)]
pub struct LibDialog {
    load: bool,
    name: String,
    description: String,
    sel: Option<String>,
}

fn snap(p: &Project) -> VariantsSnap {
    VariantsSnap {
        variants: p.variants.clone(),
        current_variant: p.current_variant,
        variant_defs: p.variant_defs.clone(),
    }
}

fn restore(p: &mut Project, s: VariantsSnap) {
    p.variants = s.variants;
    p.current_variant = s.current_variant;
    p.variant_defs = s.variant_defs;
}

/// The components of a project: one row per designator, from the schematics' parts (power symbols
/// left out), sorted naturally. The footprint follows the BOM: the library component's first footprint,
/// else the board's footprint with that designator, else the built-in default for the symbol.
pub fn component_rows(project: &Project, lib: Option<&Library>) -> Vec<VariantRow> {
    let board: Vec<(&str, &str)> = project
        .docs
        .iter()
        .filter_map(|d| if let DocKind::Pcb(p) = &d.kind { Some(p) } else { None })
        .flat_map(|p| p.footprints.iter().map(|f| (f.designator.as_str(), f.footprint.as_str())))
        .collect();
    let mut rows: Vec<VariantRow> = vec![];
    let mut seen: HashSet<&str> = HashSet::new();
    for doc in &project.docs {
        let DocKind::Sheet(sheet) = &doc.kind else { continue };
        for part in sheet.parts.iter().filter(|p| !sheet.is_power(p)) {
            if part.designator.is_empty() || !seen.insert(part.designator.as_str()) {
                continue;
            }
            let comp = lib.filter(|_| !part.component.is_empty()).and_then(|l| l.component(&part.component));
            let footprint = comp
                .and_then(|c| c.footprints.first().cloned())
                .or_else(|| board.iter().find(|(d, _)| *d == part.designator).map(|(_, f)| f.to_string()))
                .or_else(|| builtin_default_footprint(&part.symbol).map(str::to_string))
                .unwrap_or_else(|| "-".into());
            rows.push(VariantRow {
                designator: part.designator.clone(),
                comment: part.value.clone(),
                footprint,
            });
        }
    }
    rows.sort_by(|a, b| natural_cmp(&a.designator, &b.designator));
    rows
}

/// The base Type of a component (Properties > Type on its schematic); Standard when it is not found.
pub fn base_type(project: &Project, designator: &str) -> PartType {
    project
        .docs
        .iter()
        .find_map(|d| match &d.kind {
            DocKind::Sheet(s) => s.parts.iter().find(|p| p.designator == designator).map(|p| p.bom_type),
            _ => None,
        })
        .unwrap_or_default()
}

/// The configuration of the project's variants as a library item: every variant (not "[No Variations]")
/// with its items, in order.
pub fn variant_set(project: &Project) -> Vec<Variant> {
    project
        .variants
        .iter()
        .skip(1)
        .map(|n| project.variant(n).cloned().unwrap_or_default())
        .collect()
}

/// Loads a configuration (see `variant_set`) into `project`: a variant with the same name (any case) is
/// replaced by the stored one, a new name is added. Items of designators that are not in the project are
/// skipped; their designators are returned. Nothing is changed for "[No Variations]".
pub fn apply_variant_set(project: &mut Project, set: &[Variant]) -> Result<Vec<String>, String> {
    let existing: HashSet<String> = project.designators().into_iter().collect();
    let mut skipped: Vec<String> = vec![];
    for v in set {
        let wanted = v.name.trim();
        if wanted.is_empty() || wanted == NO_VARIATION {
            continue;
        }
        let name = match project.variants.iter().find(|n| n.eq_ignore_ascii_case(wanted)).cloned() {
            Some(n) => n,
            None => {
                project.add_variant(wanted)?;
                wanted.to_string()
            }
        };
        let mut items: Vec<VariantItem> = vec![];
        for item in &v.items {
            if existing.contains(&item.designator) {
                items.push(item.clone());
            } else if !skipped.contains(&item.designator) {
                skipped.push(item.designator.clone());
            }
        }
        project.set_variant_items(&name, items)?;
    }
    Ok(skipped)
}

/// What `variant` does to `designator`. An unknown variant reads as Fitted.
pub fn cell_state(project: &Project, variant: &str, designator: &str) -> CellState {
    let Some(def) = project.variant(variant) else { return CellState::Fitted };
    match def.part_type(designator, base_type(project, designator)) {
        PartType::DoNotPlace => return CellState::DoNotPlace,
        PartType::NotInBom => return CellState::NotInBom,
        PartType::Standard => {}
    }
    if let Some(value) = def.param(designator, "Value") {
        return CellState::Alternate(value.to_string());
    }
    if def.items.iter().any(|i| i.designator == designator && !i.params.is_empty()) {
        return CellState::Alternate(String::new());
    }
    CellState::Fitted
}

/// Sets what `variant` does to `designator`. Fitted drops every override of the component; Not Fitted
/// keeps them (so a later Alternate gets its value back); Alternate fits the part and sets its `Value`
/// override (an empty value clears it, which leaves the part Fitted unless other overrides remain).
pub fn set_cell_state(project: &mut Project, variant: &str, designator: &str, state: CellState) -> Result<(), String> {
    // The Type override is dropped when it is the base Type again.
    let base = base_type(project, designator);
    let kind_for = |t: PartType| (t != base).then_some(t);
    match state {
        CellState::Fitted => {
            let keys: Vec<String> = project
                .variant(variant)
                .ok_or_else(|| format!("No variant called '{variant}'"))?
                .items
                .iter()
                .filter(|i| i.designator == designator)
                .flat_map(|i| i.params.iter().map(|(k, _)| k.clone()))
                .collect();
            for k in keys {
                project.set_variant_param(variant, designator, &k, "")?;
            }
            project.set_variant_kind(variant, designator, kind_for(PartType::Standard))
        }
        CellState::NotInBom => project.set_variant_kind(variant, designator, kind_for(PartType::NotInBom)),
        CellState::DoNotPlace => project.set_variant_kind(variant, designator, kind_for(PartType::DoNotPlace)),
        CellState::Alternate(value) => {
            project.set_variant_kind(variant, designator, kind_for(PartType::Standard))?;
            project.set_variant_param(variant, designator, "Value", value.trim())
        }
    }
}

/// Renames a variant and its definition. [No Variations] cannot be renamed or used as a name; names
/// stay unique without regard to case.
pub fn rename_variant(project: &mut Project, old: &str, new: &str) -> Result<(), String> {
    let new = new.trim();
    let i = project
        .variants
        .iter()
        .position(|v| v == old)
        .ok_or_else(|| format!("No variant called '{old}'"))?;
    if i == 0 {
        return Err(format!("The {NO_VARIATION} entry cannot be renamed"));
    }
    if new.is_empty() {
        return Err("The variant needs a name".into());
    }
    if project.variants.iter().enumerate().any(|(j, v)| j != i && v.eq_ignore_ascii_case(new)) {
        return Err(format!("A variant called '{new}' already exists"));
    }
    project.variants[i] = new.to_string();
    if let Some(d) = project.variant_defs.iter_mut().find(|d| d.name == old) {
        d.name = new.to_string();
    }
    Ok(())
}

/// Whether any real variant changes `designator` (the "Varied only" filter).
pub fn is_varied(project: &Project, designator: &str) -> bool {
    project.variants.iter().skip(1).any(|v| cell_state(project, v, designator) != CellState::Fitted)
}

/// The text filter: designator or comment contains the text, ignoring case. Empty matches all.
pub fn row_matches(row: &VariantRow, filter: &str) -> bool {
    let f = filter.trim().to_lowercase();
    f.is_empty() || row.designator.to_lowercase().contains(&f) || row.comment.to_lowercase().contains(&f)
}

impl VariantsDoc {
    /// (can undo, can redo) of the document's history.
    pub(super) fn history_flags(&self) -> (bool, bool) {
        (!self.undo.is_empty(), !self.redo.is_empty())
    }
}

impl WorkbenchApp {
    /// Draws document `id` in the central area; returns true when the document changed.
    pub(super) fn view_variants(&mut self, ui: &mut egui::Ui, id: u64, _acts: &mut Vec<Action>) -> bool {
        let Some(pi) = project_of(&self.ws, id) else {
            ui.label("This document is not part of a project.");
            return false;
        };
        let rows = component_rows(&self.ws.projects[pi], Some(&self.lib));
        let lib_item = store_ops::library_edit_of(&self.ws, &self.lib.dir, id).is_some();
        let mut h = std::mem::take(&mut self.state(id).variants);
        let project = &mut self.ws.projects[pi];
        let start = snap(project);
        if h.base.is_none() || (!h.editing && h.base.as_ref() != Some(&start)) {
            // First frame, or a change made elsewhere (MCP, another view): it is not an undo step of this view.
            h.base = Some(start.clone());
        }
        let mut status = None;
        let focus = draw(ui, id, project, &rows, &mut h, &mut status, lib_item);
        let dir = self.lib.dir.clone();
        library_dialog(ui.ctx(), &mut h, project, &dir, &mut status);
        let now = snap(project);
        if focus {
            h.editing = true;
        } else {
            h.editing = false;
            if h.base.as_ref() != Some(&now) {
                if let Some(b) = h.base.take() {
                    h.undo.push(b);
                }
                h.redo.clear();
                h.base = Some(now.clone());
            }
        }
        let changed = now != start;
        self.state(id).variants = h;
        if let Some(s) = status {
            self.status = s;
        }
        changed
    }

    /// The active document when it is a Variants document (Edit > Undo and Redo go to its history then).
    pub(super) fn active_variants(&self) -> Option<u64> {
        self.active
            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::Variants)))
    }

    /// One undo (`redo` false) or redo step of variants document `id`. Does nothing when there is none.
    pub(super) fn variants_step(&mut self, id: u64, redo: bool) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let mut h = std::mem::take(&mut self.state(id).variants);
        let popped = if redo { h.redo.pop() } else { h.undo.pop() };
        let done = match popped {
            Some(s) => {
                let current = snap(&self.ws.projects[pi]);
                if redo {
                    h.undo.push(current);
                } else {
                    h.redo.push(current);
                }
                restore(&mut self.ws.projects[pi], s.clone());
                h.base = Some(s);
                h.editing = false;
                true
            }
            None => false,
        };
        self.state(id).variants = h;
        if done {
            self.status = if redo { "Redo: variants".into() } else { "Undo: variants".into() };
        }
    }
}

/// Toolbar, component table and parameter section. Returns whether a text field of the view has focus.
fn draw(ui: &mut egui::Ui, id: u64, project: &mut Project, rows: &[VariantRow], h: &mut VariantsDoc, status: &mut Option<String>, lib_item: bool) -> bool {
    let mut focus = false;
    if h.sel_variant.as_ref().is_some_and(|s| !project.variants.contains(s)) {
        h.sel_variant = None;
    }
    let sel = h.sel_variant.clone();
    match library_bar::header(
        ui,
        "Variant configuration: names, Type and parameters of each component per variant",
        lib_item,
        None,
    ) {
        Some(LibAction::Load) => {
            h.lib = Some(LibDialog {
                load: true,
                ..LibDialog::default()
            })
        }
        Some(LibAction::Save) => h.lib = Some(LibDialog::default()),
        None => {}
    }

    ui.horizontal_wrapped(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut h.new_name).hint_text("New variant name").desired_width(130.0));
        focus |= r.has_focus();
        if crate::ui_kit::fit_button(ui, "Add variant", &["Add variant"]).clicked() {
            match project.add_variant(&h.new_name) {
                Ok(()) => {
                    h.sel_variant = Some(h.new_name.trim().to_string());
                    h.new_name.clear();
                }
                Err(e) => *status = Some(e),
            }
        }
        ui.separator();
        let r = ui.add(egui::TextEdit::singleline(&mut h.rename_to).hint_text("Name for selected").desired_width(130.0));
        focus |= r.has_focus();
        let can_rename = sel.is_some() && !h.rename_to.trim().is_empty();
        if ui.add_enabled(can_rename, egui::Button::new("Rename")).clicked() {
            if let Some(old) = &sel {
                match rename_variant(project, old, &h.rename_to) {
                    Ok(()) => {
                        h.sel_variant = Some(h.rename_to.trim().to_string());
                        h.rename_to.clear();
                    }
                    Err(e) => *status = Some(e),
                }
            }
        }
        let can_remove = sel.as_deref().is_some_and(|s| s != NO_VARIATION);
        if ui.add_enabled(can_remove, egui::Button::new("Remove")).clicked() {
            if let Some(old) = &sel {
                match project.remove_variant(old) {
                    Ok(()) => {
                        h.sel_variant = None;
                        *status = Some(format!("Removed variant {old}"));
                    }
                    Err(e) => *status = Some(e),
                }
            }
        }
    });

    let variants: Vec<String> = project.variants.iter().skip(1).cloned().collect();
    let shown: Vec<&VariantRow> = rows
        .iter()
        .filter(|r| row_matches(r, &h.filter) && (!h.only_varied || is_varied(project, &r.designator)))
        .collect();
    ui.horizontal(|ui| {
        ui.label("Current variant");
        let current = project.variants.get(project.current_variant).cloned().unwrap_or_default();
        crate::ui_kit::combo(ui, ("var_current", id), current, crate::ui_kit::ComboW::Small, |ui| {
            for (i, v) in project.variants.iter().enumerate() {
                ui.selectable_value(&mut project.current_variant, i, v.as_str());
            }
        });
        if ui_kit::chip(ui, "Varied only", h.only_varied).clicked() {
            h.only_varied = !h.only_varied;
        }
        ui.label(RichText::new(format!("{} of {}", shown.len(), rows.len())).color(pal::WEAK));
        let r = ui_kit::search_field(ui, &mut h.filter, "Filter by designator or value");
        focus |= r.has_focus();
    });
    if variants.is_empty() {
        ui.label(RichText::new("No variants yet. Add one above; each variant can leave out or change any component.").color(pal::WEAK));
    }

    let table_h = (ui.available_height() * 0.55).max(120.0);
    {
        use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
        // The part columns sort (a header click); a variant column selects that variant. Each variant has a
        // column "var:<name>" after the three part columns.
        let tid = format!("var_table_{id}");
        let mut defs = vec![
            ColumnDef::new("designator", "Designator", true, 100.0),
            ColumnDef::new("comment", "Comment", true, 120.0),
            ColumnDef::new("footprint", "Footprint", true, 120.0),
        ];
        for v in &variants {
            defs.push(ColumnDef::new(format!("var:{v}"), v.as_str(), true, 150.0));
        }
        // The arrangement is shared by every one of these tables (one saved entry).
        let mut saved = SavedColumns::load(ui.ctx(), "var_table", &defs);
        let ids = saved.set.visible_ids(&defs);
        // `view` maps the shown rows to `shown` in the sort's order.
        let view = ListOrder::new(ui.ctx(), &tid, &ids, shown.len(), &["designator", "comment", "footprint"], |i, col| {
            SortVal::Text(match col {
                "designator" => shown[i].designator.clone(),
                "comment" => shown[i].comment.clone(),
                _ => shown[i].footprint.clone(),
            })
        });
        let mut head = None;
        let mut sel_idx = h
            .sel_row
            .as_deref()
            .and_then(|d| shown.iter().position(|r| r.designator == d))
            .and_then(|o| view.display(Some(o)));
        let table = view.apply(Table::new(&tid, &[]).columns(&mut saved.set, &defs).height(table_h), &mut head);
        let picked = table.show(
            ui,
            shown.len(),
            &mut sel_idx,
            &mut |ui, n, col, rect, on| {
                let row = shown[view.data(n)];
                match ids[col].as_str() {
                    "designator" => cell_text(ui, rect, &row.designator, if on { Color32::WHITE } else { pal::TEXT }),
                    "comment" => cell_text(ui, rect, &row.comment, pal::TEXT),
                    "footprint" => cell_text(ui, rect, &row.footprint, pal::WEAK),
                    vid => {
                        if let Some(v) = variants.iter().find(|v| format!("var:{v}") == vid) {
                            let mut cu = cell_ui(ui, rect);
                            focus |= variant_cell(&mut cu, project, v, row, status);
                        }
                    }
                }
            },
            &mut |_, _| {},
        );
        if picked {
            if let Some(i) = sel_idx {
                h.sel_row = Some(shown[view.data(i)].designator.clone());
            }
        }
        if let Some(c) = head.and_then(|i| ids.get(i)) {
            if let Some(v) = c.strip_prefix("var:") {
                h.sel_variant = Some(v.to_string());
            }
        }
        view.finish(ui.ctx(), &tid, head);
        saved.end(ui);
    }

    ui.separator();
    let des = h
        .sel_row
        .clone()
        .filter(|d| rows.iter().any(|r| r.designator == *d))
        .or_else(|| rows.first().map(|r| r.designator.clone()));
    let Some(des) = des else {
        ui.label(RichText::new("No components in the schematics yet.").color(pal::WEAK));
        return focus;
    };
    let Some(row) = rows.iter().find(|r| r.designator == des) else { return focus };
    ui.label(ui_kit::bold_text(format!("Parameter variation: {des}")));
    ui.label(RichText::new(format!("{}  |  {}", row.comment, row.footprint)).color(pal::WEAK));
    let rest = ui.available_height();
    egui::ScrollArea::vertical()
        .id_salt(("var_params", id))
        .max_height((rest - 40.0).max(60.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for v in &variants {
                let params: Vec<(String, String)> = project
                    .variant(v)
                    .and_then(|d| d.items.iter().find(|i| i.designator == des))
                    .map(|i| i.params.clone())
                    .unwrap_or_default();
                ui.label(ui_kit::bold_text(v.as_str()));
                if params.is_empty() {
                    ui.label(RichText::new("No parameter overrides").color(pal::WEAK));
                }
                for (k, val) in params {
                    ui.horizontal(|ui| {
                        ui.add_sized([110.0, 20.0], egui::Label::new(k.as_str()));
                        let mut text = val;
                        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0));
                        focus |= r.has_focus();
                        if r.changed() && !text.trim().is_empty() {
                            if let Err(e) = project.set_variant_param(v, &des, &k, text.trim()) {
                                *status = Some(e);
                            }
                        }
                        if ui_kit::small_bordered_button(ui, "Remove").clicked() {
                            if let Err(e) = project.set_variant_param(v, &des, &k, "") {
                                *status = Some(e);
                            }
                        }
                    });
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut h.param_name).hint_text("Parameter").desired_width(110.0));
                focus |= r.has_focus();
                let r = ui.add(egui::TextEdit::singleline(&mut h.param_value).hint_text("Value").desired_width(160.0));
                focus |= r.has_focus();
                if crate::ui_kit::fit_button(ui, "Add override", &["Add override"]).clicked() {
                    match &sel {
                        None => *status = Some("Select a variant column first".into()),
                        Some(_) if h.param_name.trim().is_empty() || h.param_value.trim().is_empty() => {
                            *status = Some("An override needs a parameter name and a value".into());
                        }
                        Some(v) => match project.set_variant_param(v, &des, h.param_name.trim(), h.param_value.trim()) {
                            Ok(()) => {
                                h.param_name.clear();
                                h.param_value.clear();
                            }
                            Err(e) => *status = Some(e),
                        },
                    }
                }
            });
        });
    focus
}

/// The Save/Load dialog of the configuration bar. Loading is one change of the project (one undo step).
fn library_dialog(ctx: &egui::Context, h: &mut VariantsDoc, project: &mut Project, dir: &Path, status: &mut Option<String>) {
    let Some(mut d) = h.lib.take() else { return };
    let items = store::items(dir, StoreKind::Variants);
    let title = if d.load {
        "Load variant configuration"
    } else {
        "Save variant configuration to Library"
    };
    let mut done = false;
    let closed = library_bar::lib_window(ctx, title, [380.0, 360.0], |ui| {
        ui.set_min_width(300.0);
        if d.load {
            if items.is_empty() {
                ui.label("The library has no saved variant configurations yet.");
            }
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for it in &items {
                    let label = if it.description.is_empty() {
                        it.name.clone()
                    } else {
                        format!("{}  -  {}", it.name, it.description)
                    };
                    if ui.selectable_label(d.sel.as_deref() == Some(it.name.as_str()), label).clicked() {
                        d.sel = Some(it.name.clone());
                    }
                }
            });
            ui.add_space(6.0);
            match ui_kit::dialog_labels_enabled(ui, &[("Load", d.sel.is_some()), ("Cancel", true)]) {
                Some(0) => {
                    let name = d.sel.clone().unwrap_or_default();
                    let set = items
                        .iter()
                        .find(|i| i.name == name)
                        .map(|i| serde_json::from_value::<Vec<Variant>>(i.data.clone()));
                    *status = Some(match set {
                        Some(Ok(set)) => match apply_variant_set(project, &set) {
                            Ok(skipped) if skipped.is_empty() => format!("Loaded '{name}' from the library"),
                            Ok(skipped) => format!("Loaded '{name}'; skipped designators not in the project: {}", skipped.join(", ")),
                            Err(e) => e,
                        },
                        Some(Err(e)) => format!("'{name}' is not a variant configuration: {e}"),
                        None => format!("No variant configuration called '{name}' in the library"),
                    });
                    done = true;
                }
                Some(_) => {
                    done = true;
                }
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
            if !items.is_empty() {
                ui.label("Saved configurations (click to replace one):");
                egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                    for it in &items {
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
                    let data = serde_json::to_value(variant_set(project)).unwrap_or_default();
                    let item = StoreItem {
                        name: d.name.trim().into(),
                        description: d.description.clone(),
                        folder: String::new(),
                        data,
                    };
                    *status = Some(match store::save_item(dir, StoreKind::Variants, item) {
                        Ok(()) => format!("Saved '{}' to the library", d.name.trim()),
                        Err(e) => e,
                    });
                    done = true;
                }
                Some(_) => {
                    done = true;
                }
                None => {}
            }
        }
    });
    if !closed && !done {
        h.lib = Some(d);
    }
}

/// One table cell: a menu with Fitted, Not in BOM, Do Not Place and Alternate (with its value field). Returns whether
/// the value field has focus.
fn variant_cell(ui: &mut egui::Ui, project: &mut Project, v: &str, row: &VariantRow, status: &mut Option<String>) -> bool {
    let state = cell_state(project, v, &row.designator);
    let (text, colour) = match &state {
        CellState::Fitted => ("Fitted".to_string(), pal::TEXT),
        CellState::NotInBom => ("Not in BOM".to_string(), pal::WEAK),
        CellState::DoNotPlace => ("Do Not Place".to_string(), pal::WEAK),
        CellState::Alternate(s) if s.is_empty() => ("Alternate".to_string(), ALTERNATE_COLOUR),
        CellState::Alternate(s) => (format!("Alternate: {s}"), ALTERNATE_COLOUR),
    };
    let mut buf = project.variant(v).and_then(|d| d.param(&row.designator, "Value")).unwrap_or("").to_string();
    let mut want: Option<CellState> = None;
    let mut focus = false;
    ui.menu_button(RichText::new(text).color(colour), |ui| {
        ui.set_min_width(230.0);
        let mut close = false;
        if ui.radio(state == CellState::Fitted, "Fitted").clicked() {
            want = Some(CellState::Fitted);
            close = true;
        }
        if ui.radio(state == CellState::NotInBom, "Not in BOM").clicked() {
            want = Some(CellState::NotInBom);
            close = true;
        }
        if ui.radio(state == CellState::DoNotPlace, "Do Not Place").clicked() {
            want = Some(CellState::DoNotPlace);
            close = true;
        }
        if ui.radio(matches!(state, CellState::Alternate(_)), "Alternate").clicked() {
            let value = if buf.trim().is_empty() { row.comment.clone() } else { buf.clone() };
            want = Some(CellState::Alternate(value));
            close = true;
        }
        ui.horizontal(|ui| {
            ui.label("Value");
            let r = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(row.comment.as_str()).desired_width(150.0));
            focus = r.has_focus();
            if r.changed() {
                want = Some(CellState::Alternate(buf.clone()));
            }
        });
        if close {
            ui.close_menu();
        }
    });
    if let Some(w) = want {
        if let Err(e) = set_cell_state(project, v, &row.designator, w) {
            *status = Some(e);
        }
    }
    focus
}

#[cfg(test)]
/// Test fixture: a few variant edits in the demo project and a Variants document for it. Returns the new
/// document's id.
pub(super) fn add_demo_doc(ws: &mut Workspace) -> Option<u64> {
    let id = ws.next_id;
    ws.next_id += 1;
    let p = ws.projects.iter_mut().find(|p| p.name == "DemoBoard.PrjPcb")?;
    let _ = p.add_variant("Lite");
    let _ = p.set_fitted("Prod", "R2", false);
    let _ = p.set_variant_param("Prod", "R1", "Value", "4k7");
    let _ = p.set_fitted("Lite", "C2", false);
    let _ = p.set_variant_param("Lite", "D1", "Value", "Red LED");
    let _ = p.set_variant_param("Lite", "U1", "Value", "TIMER-LP");
    p.docs.push(Document {
        id,
        name: "DemoBoard.VarDoc".into(),
        kind: DocKind::Variants,
    });
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Project {
        let mut p = Project::new("Test.PrjPcb".into());
        p.add_variant("Prod").unwrap();
        p.add_variant("Dev").unwrap();
        p
    }

    fn demo() -> Project {
        demo_workspace().projects.into_iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap()
    }

    #[test]
    fn fitted_is_the_default_and_unknown_variants_read_fitted() {
        let p = project();
        assert_eq!(cell_state(&p, "Prod", "R1"), CellState::Fitted);
        assert_eq!(cell_state(&p, "Nope", "R1"), CellState::Fitted);
    }

    #[test]
    fn not_fitted_and_back_to_fitted() {
        let mut p = project();
        set_cell_state(&mut p, "Prod", "R1", CellState::DoNotPlace).unwrap();
        assert_eq!(cell_state(&p, "Prod", "R1"), CellState::DoNotPlace);
        assert_eq!(cell_state(&p, "Dev", "R1"), CellState::Fitted);
        set_cell_state(&mut p, "Prod", "R1", CellState::Fitted).unwrap();
        assert_eq!(cell_state(&p, "Prod", "R1"), CellState::Fitted);
        assert!(p.variant("Prod").unwrap().items.is_empty());
    }

    #[test]
    fn alternate_sets_the_value_and_reads_it_back() {
        let mut p = project();
        set_cell_state(&mut p, "Dev", "R1", CellState::Alternate("4k7".into())).unwrap();
        assert_eq!(cell_state(&p, "Dev", "R1"), CellState::Alternate("4k7".into()));
        assert_eq!(p.variant("Dev").unwrap().param("R1", "Value"), Some("4k7"));
        assert_eq!(cell_state(&p, "Prod", "R1"), CellState::Fitted);
    }

    #[test]
    fn alternate_trims_and_empty_value_leaves_the_part_fitted() {
        let mut p = project();
        set_cell_state(&mut p, "Dev", "R1", CellState::Alternate("  1k ".into())).unwrap();
        assert_eq!(cell_state(&p, "Dev", "R1"), CellState::Alternate("1k".into()));
        set_cell_state(&mut p, "Dev", "R1", CellState::Alternate("   ".into())).unwrap();
        assert_eq!(cell_state(&p, "Dev", "R1"), CellState::Fitted);
    }

    #[test]
    fn not_fitted_keeps_the_alternate_value_for_later() {
        let mut p = project();
        set_cell_state(&mut p, "Dev", "C1", CellState::Alternate("10u".into())).unwrap();
        set_cell_state(&mut p, "Dev", "C1", CellState::DoNotPlace).unwrap();
        assert_eq!(cell_state(&p, "Dev", "C1"), CellState::DoNotPlace);
        set_cell_state(&mut p, "Dev", "C1", CellState::Alternate("10u".into())).unwrap();
        assert_eq!(cell_state(&p, "Dev", "C1"), CellState::Alternate("10u".into()));
    }

    #[test]
    fn fitted_drops_every_override_of_the_component_only() {
        let mut p = project();
        p.set_variant_param("Dev", "R1", "Value", "1k").unwrap();
        p.set_variant_param("Dev", "R1", "Tolerance", "1%").unwrap();
        p.set_variant_param("Dev", "R2", "Value", "2k").unwrap();
        set_cell_state(&mut p, "Dev", "R1", CellState::Fitted).unwrap();
        assert_eq!(p.variant("Dev").unwrap().param("R1", "Tolerance"), None);
        assert_eq!(p.variant("Dev").unwrap().param("R2", "Value"), Some("2k"));
    }

    #[test]
    fn other_overrides_alone_make_an_alternate_without_value() {
        let mut p = project();
        p.set_variant_param("Dev", "R1", "Tolerance", "1%").unwrap();
        assert_eq!(cell_state(&p, "Dev", "R1"), CellState::Alternate(String::new()));
    }

    #[test]
    fn cell_edits_reject_no_variation_and_unknown_names() {
        let mut p = project();
        assert!(set_cell_state(&mut p, NO_VARIATION, "R1", CellState::DoNotPlace).is_err());
        assert!(set_cell_state(&mut p, "Nope", "R1", CellState::Fitted).is_err());
        assert!(set_cell_state(&mut p, "Nope", "R1", CellState::Alternate("1k".into())).is_err());
        assert!(p.variant_defs.iter().all(|d| d.items.is_empty()));
    }

    #[test]
    fn rename_moves_the_definition_and_keeps_the_current_index() {
        let mut p = project();
        set_cell_state(&mut p, "Dev", "R1", CellState::DoNotPlace).unwrap();
        p.current_variant = 2;
        rename_variant(&mut p, "Dev", " Test ").unwrap();
        assert_eq!(p.variants, vec![NO_VARIATION, "Prod", "Test"]);
        assert_eq!(p.current_variant, 2);
        assert_eq!(cell_state(&p, "Test", "R1"), CellState::DoNotPlace);
        assert_eq!(p.current_variant_def().unwrap().name, "Test");
    }

    #[test]
    fn rename_rejects_duplicates_empty_and_no_variation() {
        let mut p = project();
        assert!(rename_variant(&mut p, "Dev", "prod").is_err());
        assert!(rename_variant(&mut p, "Dev", "  ").is_err());
        assert!(rename_variant(&mut p, "Dev", NO_VARIATION).is_err());
        assert!(rename_variant(&mut p, NO_VARIATION, "X").is_err());
        assert!(rename_variant(&mut p, "Dev", "Dev").is_ok());
        assert_eq!(p.variants, vec![NO_VARIATION, "Prod", "Dev"]);
    }

    #[test]
    fn varied_only_sees_non_fitted_and_overrides() {
        let mut p = project();
        assert!(!is_varied(&p, "R1"));
        set_cell_state(&mut p, "Dev", "R1", CellState::Alternate("4k7".into())).unwrap();
        assert!(is_varied(&p, "R1"));
        assert!(!is_varied(&p, "R2"));
    }

    #[test]
    fn snapshot_restores_the_variant_part() {
        let mut p = project();
        let before = snap(&p);
        set_cell_state(&mut p, "Prod", "R1", CellState::DoNotPlace).unwrap();
        p.remove_variant("Dev").unwrap();
        restore(&mut p, before.clone());
        assert_eq!(snap(&p), before);
        assert_eq!(p.variants.len(), 3);
    }

    #[test]
    fn rows_are_one_per_designator_in_natural_order_without_power_symbols() {
        let p = demo();
        let rows = component_rows(&p, None);
        let des: Vec<&str> = rows.iter().map(|r| r.designator.as_str()).collect();
        assert_eq!(des, ["C1", "C2", "D1", "R1", "R2", "U1"]);
        let r1 = rows.iter().find(|r| r.designator == "R1").unwrap();
        assert_eq!(r1.comment, "10k");
        assert!(!r1.footprint.is_empty());
    }

    #[test]
    fn multi_part_symbols_share_one_row() {
        let mut p = demo();
        if let DocKind::Sheet(s) = &mut p.docs[0].kind {
            let mut extra = s.parts.iter().find(|x| x.designator == "R1").unwrap().clone();
            extra.part = 2;
            s.parts.push(extra);
        }
        let rows = component_rows(&p, None);
        assert_eq!(rows.iter().filter(|r| r.designator == "R1").count(), 1);
        assert_eq!(rows.len(), 6);
    }

    #[test]
    fn filter_matches_designator_or_comment_ignoring_case() {
        let rows = component_rows(&demo(), None);
        let by = |f: &str| rows.iter().filter(|r| row_matches(r, f)).map(|r| r.designator.clone()).collect::<Vec<_>>();
        assert_eq!(by(""), ["C1", "C2", "D1", "R1", "R2", "U1"]);
        assert_eq!(by("r"), ["R1", "R2", "U1"]); // U1 matches through its value TIMER
        assert_eq!(by("r2"), ["R2"]);
        assert_eq!(by("  TIMER "), ["U1"]);
        assert!(by("zzz").is_empty());
    }

    #[test]
    fn demo_doc_adds_a_variants_document_with_overrides() {
        let mut ws = demo_workspace();
        let id = add_demo_doc(&mut ws).unwrap();
        let p = ws.projects.iter().find(|p| p.name == "DemoBoard.PrjPcb").unwrap();
        assert!(p.docs.iter().any(|d| d.id == id && matches!(d.kind, DocKind::Variants)));
        assert_eq!(cell_state(p, "Prod", "R2"), CellState::DoNotPlace);
        assert_eq!(cell_state(p, "Lite", "D1"), CellState::Alternate("Red LED".into()));
    }

    fn sheet_project(designators: &[&str]) -> Project {
        let parts = designators
            .iter()
            .map(|d| Part {
                designator: d.to_string(),
                ..Default::default()
            })
            .collect();
        let mut p = Project::new("T.PrjPcb".into());
        p.docs.push(Document {
            id: 1,
            name: "S.SchDoc".into(),
            kind: DocKind::Sheet(Box::new(Sheet { parts, ..Sheet::default() })),
        });
        p
    }

    #[test]
    fn configuration_round_trips_through_the_library_and_skips_unknown_designators() {
        let dir = std::env::temp_dir().join(format!("pcbcraft_varset_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = sheet_project(&["R1", "R2", "C2"]);
        p.add_variant("Prod").unwrap();
        set_cell_state(&mut p, "Prod", "R2", CellState::DoNotPlace).unwrap();
        set_cell_state(&mut p, "Prod", "C2", CellState::NotInBom).unwrap();
        set_cell_state(&mut p, "Prod", "R1", CellState::Alternate("4k7".into())).unwrap();
        let set = variant_set(&p);
        let data = serde_json::to_value(&set).unwrap();
        store::save_item(
            &dir,
            StoreKind::Variants,
            StoreItem {
                name: "Prod set".into(),
                description: String::new(),
                folder: String::new(),
                data,
            },
        )
        .unwrap();

        // The project without C2: the item for C2 is skipped and reported.
        let stored: Vec<Variant> = serde_json::from_value(store::items(&dir, StoreKind::Variants)[0].data.clone()).unwrap();
        let mut q = sheet_project(&["R1", "R2"]);
        let skipped = apply_variant_set(&mut q, &stored).unwrap();
        assert_eq!(skipped, vec!["C2".to_string()]);
        assert_eq!(cell_state(&q, "Prod", "R2"), CellState::DoNotPlace);
        assert_eq!(cell_state(&q, "Prod", "R1"), CellState::Alternate("4k7".into()));

        // The full project gets the same configuration back.
        let mut r = sheet_project(&["R1", "R2", "C2"]);
        assert!(apply_variant_set(&mut r, &stored).unwrap().is_empty());
        assert_eq!(variant_set(&r), set);
        assert_eq!(cell_state(&r, "Prod", "C2"), CellState::NotInBom);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
