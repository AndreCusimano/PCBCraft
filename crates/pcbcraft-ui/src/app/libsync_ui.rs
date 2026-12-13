//! The app side of the project library sync: the automatic sync after edits, the Library row of the
//! Properties and its Update, and the Update From Libraries dialogs. The logic is in
//! `project::libsync`; this file holds the state handling (undo steps, messages) and the dialog arms.

use super::dialogs::DlgWin;
use super::*;
use crate::project::libsync::{self, LibListRow, LibRow, Placed, SyncState};
use crate::ui_kit::table::{ColumnDef, ListOrder, SavedColumns, SortVal, Table};

impl WorkbenchApp {
    /// Task 1: every project's library follows its design (see `libsync::sync_project`). Runs after edits, not every
    /// frame: the caller checks `uids_dirty`. The library's document is marked modified when it changed.
    pub(super) fn sync_project_libraries(&mut self) {
        for pi in 0..self.ws.projects.len() {
            if let Some(id) = libsync::sync_project(&mut self.ws, pi, &self.lib) {
                self.state(id).modified = true;
            }
        }
    }

    /// The Library row of the selected schematic part or board footprint of document `id` (None when nothing
    /// with a library component is selected).
    pub(super) fn lib_row_of(&self, id: u64) -> Option<LibRow> {
        let pi = project_of(&self.ws, id)?;
        let doc = find_doc(&self.ws, id)?;
        let st = self.states.get(&id)?;
        // The selection: the primary object, or every object of a multi-selection (`multi` holds them all).
        let selected: Vec<Placed> = match &doc.kind {
            DocKind::Sheet(s) => {
                let sels: Vec<crate::sheet::Sel> = if st.sheet.multi.len() > 1 {
                    st.sheet.multi.clone()
                } else {
                    vec![st.sheet.sel]
                };
                sels.into_iter()
                    .filter_map(|x| match x {
                        crate::sheet::Sel::Part(i) => s.parts.get(i).map(|p| Placed::Part { doc: id, uid: p.uid }),
                        _ => None,
                    })
                    .collect()
            }
            DocKind::Pcb(b) => {
                let sels: Vec<crate::pcb::PcbSel> = if st.pcb.multi.len() > 1 { st.pcb.multi.clone() } else { vec![st.pcb.sel] };
                sels.into_iter()
                    .filter_map(|x| match x {
                        crate::pcb::PcbSel::Fp(i) => b.footprints.get(i).map(|f| Placed::Footprint { doc: id, uid: f.uid }),
                        _ => None,
                    })
                    .collect()
            }
            _ => return None,
        };
        libsync::row_for(&self.ws, &self.lib, pi, &selected)
    }

    /// The footprints the selected board component's library component offers (empty when the selection is
    /// not one footprint, or it was not placed from a library component).
    pub(super) fn board_footprint_choices(&self, id: u64) -> Vec<String> {
        let Some(pi) = project_of(&self.ws, id) else { return vec![] };
        let Some(d) = find_doc(&self.ws, id) else { return vec![] };
        let (DocKind::Pcb(b), Some(st)) = (&d.kind, self.states.get(&id)) else {
            return vec![];
        };
        if st.pcb.multi.len() > 1 {
            return vec![];
        }
        let crate::pcb::PcbSel::Fp(i) = st.pcb.sel else { return vec![] };
        let Some(f) = b.footprints.get(i) else { return vec![] };
        // The component: the footprint's own, else the one of the schematic part it is linked to (by uid, then designator).
        let mut name = f.component.clone();
        if name.is_empty() {
            let parts = self.ws.projects.get(pi).into_iter().flat_map(|p| p.docs.iter()).filter_map(|d| match &d.kind {
                DocKind::Sheet(s) => Some(s.parts.iter()),
                _ => None,
            });
            let all: Vec<&crate::model::Part> = parts.flatten().collect();
            let hit = all
                .iter()
                .find(|p| f.sch_uid != 0 && p.uid == f.sch_uid)
                .or_else(|| all.iter().find(|p| p.designator == f.designator));
            name = hit.map(|p| p.component.clone()).unwrap_or_default();
        }
        if name.is_empty() {
            return vec![];
        }
        crate::project::lookup::component(self.ws.projects.get(pi), &self.lib, &name)
            .map(|c| c.footprints)
            .unwrap_or_default()
    }

    /// The Footprint combo: the footprint `uid` of board `id` takes the library footprint `name` (one undo
    /// step for the board and one for the schematic part that changed).
    pub(super) fn swap_footprint(&mut self, id: u64, uid: u64, name: &str) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let Some(def) = crate::project::lookup::footprint(self.ws.projects.get(pi), &self.lib, name) else {
            self.status = format!("{name} is not in the library");
            return;
        };
        let before: Vec<(u64, DocKind)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Pcb(_) | DocKind::Sheet(_)))
            .map(|d| (d.id, d.kind.clone()))
            .collect();
        match crate::library_ops::switch_footprint(&mut self.ws.projects[pi], id, uid, def) {
            Ok(sheet) => {
                let touched: Vec<u64> = std::iter::once(id).chain(sheet).collect();
                for (doc, kind) in before.into_iter().filter(|(d, _)| touched.contains(d)) {
                    let st = self.state(doc);
                    match &kind {
                        DocKind::Sheet(s) => crate::sheet::push_undo(s, &mut st.sheet),
                        DocKind::Pcb(p) => crate::pcb::push_undo(p, &mut st.pcb),
                        _ => {}
                    }
                    st.modified = true;
                    st.pcb.edit_gen += 1;
                }
                self.uids_dirty = true;
                self.status = format!("Footprint set to {name}");
            }
            Err(e) => self.status = e,
        }
    }

    /// The BOM type shown in the Type row of the selected board component (its linked schematic part's), if any.
    pub(super) fn board_fp_bom_type(&self, id: u64) -> Option<crate::model::PartType> {
        let pi = project_of(&self.ws, id)?;
        let st = self.states.get(&id)?;
        let crate::pcb::PcbSel::Fp(i) = st.pcb.sel else { return None };
        let Some(Document { kind: DocKind::Pcb(b), .. }) = find_doc(&self.ws, id) else {
            return None;
        };
        let uid = b.footprints.get(i)?.uid;
        crate::library_ops::footprint_bom_type(&self.ws.projects[pi], id, uid)
    }

    /// The Type row of a board component: the linked schematic part takes `ty` (one undo step on that sheet).
    pub(super) fn set_footprint_bom_type(&mut self, id: u64, uid: u64, ty: crate::model::PartType) {
        let Some(pi) = project_of(&self.ws, id) else { return };
        let before: Vec<(u64, DocKind)> = self.ws.projects[pi]
            .docs
            .iter()
            .filter(|d| matches!(d.kind, DocKind::Sheet(_)))
            .map(|d| (d.id, d.kind.clone()))
            .collect();
        match crate::library_ops::set_footprint_bom_type(&mut self.ws.projects[pi], id, uid, ty) {
            Ok(Some(sheet)) => {
                if let Some((_, DocKind::Sheet(s))) = before.iter().find(|(d, _)| *d == sheet) {
                    let st = self.state(sheet);
                    crate::sheet::push_undo(s, &mut st.sheet);
                    st.modified = true;
                }
                if let Some(st) = self.states.get_mut(&id) {
                    st.pcb.edit_gen += 1;
                }
                self.status = format!("Type set to {}", ty.label());
            }
            Ok(None) => {}
            Err(e) => self.status = e,
        }
    }

    /// Update of one component's placed objects (the Library row's button, the confirmation, or a dialog row):
    /// the library's version goes into the project library and the objects, each touched document gets an undo
    /// step with its state before the change.
    pub(super) fn libsync_run(&mut self, pi: usize, placed: &[Placed]) {
        match libsync::update(&mut self.ws, pi, &self.lib, placed) {
            Ok(rep) => {
                for (id, kind) in rep.before {
                    let st = self.state(id);
                    match &kind {
                        DocKind::Sheet(s) => crate::sheet::push_undo(s, &mut st.sheet),
                        DocKind::Pcb(p) => crate::pcb::push_undo(p, &mut st.pcb),
                        _ => {}
                    }
                    st.modified = true;
                    st.pcb.edit_gen += 1;
                }
                self.uids_dirty = true;
                let done = format!(
                    "Updated {} component(s) from {}: {} part(s), {} footprint(s)",
                    rep.components,
                    self.lib.name(),
                    rep.parts,
                    rep.footprints
                );
                // The parts that kept their symbol: the first three in the status line, each one in the Messages panel.
                let mut status = done.clone();
                if !rep.kept_symbol.is_empty() {
                    let first: Vec<&str> = rep.kept_symbol.iter().take(3).map(|(_, t)| t.as_str()).collect();
                    status.push_str(&format!("; {} part(s) kept their symbol: {}", rep.kept_symbol.len(), first.join(", ")));
                    if rep.kept_symbol.len() > 3 {
                        status.push_str(" ...");
                    }
                }
                self.status = status;
                self.lib_message(MsgClass::Info, self.active, done);
                for (id, text) in rep.kept_symbol {
                    self.lib_message(MsgClass::Warning, Some(id), text);
                }
            }
            Err(e) => {
                self.lib_message(MsgClass::Error, self.active, e.clone());
                self.status = e;
            }
        }
    }

    /// Adds a message of a library update to the Messages panel, on the document `doc_id` (the active document when
    /// None): its name is the document's, or the project's when the document is not found.
    fn lib_message(&mut self, class: MsgClass, doc_id: Option<u64>, text: String) {
        let id = doc_id.or(self.active);
        let doc = id
            .and_then(|id| find_doc(&self.ws, id))
            .map(|d| d.name.clone())
            .unwrap_or_else(|| self.ws.name.clone());
        self.add_message(class, &doc, "Library", text, id);
    }

    /// Edit > Update From Libraries (all out-of-sync components of the active project) or Update Selected From
    /// Libraries (only the components of the selected objects): opens the list with every row ticked.
    pub(super) fn open_update_libs(&mut self, selected_only: bool) {
        let Some(id) = self.active else {
            self.status = "Open a document of the project first".into();
            return;
        };
        let Some(pi) = project_of(&self.ws, id) else { return };
        let only: Option<Vec<String>> = if selected_only {
            match self.lib_row_of(id) {
                Some(row) => Some(vec![row.name]),
                None => {
                    self.status = "Select a schematic part or a board footprint first".into();
                    return;
                }
            }
        } else {
            None
        };
        let rows: Vec<LibListRow> = libsync::all_statuses(&self.ws, &self.lib, pi)
            .into_iter()
            .filter(|s| matches!(s.state, SyncState::LibraryNewer | SyncState::LocalEdits))
            .filter(|s| only.as_ref().is_none_or(|n| n.iter().any(|x| x.eq_ignore_ascii_case(&s.name))))
            .map(|status| LibListRow { status, on: true })
            .collect();
        self.dialog = Some(Dialog::LibUpdate { pi, rows, selected_only });
    }

    /// The Update From Libraries dialog, and the confirmation of an update over local edits. Both push actions.
    pub(super) fn lib_dialog_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog, acts: &mut Vec<Action>) -> bool {
        let mut keep = true;
        let shot = self.shot_path.is_some();
        let window = |title: &str, size: [f32; 2]| DlgWin::new(title, shot).size(size).min_size([size[0] * 0.6, size[1] * 0.6]);
        match dialog {
            Dialog::LibConfirm { pi, name, placed } => {
                let mut go = false;
                window("Update Library Component", [500.0, 150.0]).show(ctx, |ui| {
                    ui.label(format!(
                        "The project copy of {name} has local edits. Updating replaces them with the system library's version."
                    ));
                    ui.weak("The placed objects keep their designators, positions, rotations and nets.");
                    match ui_kit::dialog_labels(ui, &["Update", "Cancel"]) {
                        Some(0) => go = true,
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if go {
                    keep = false;
                    acts.push(Action::LibApply {
                        pi: *pi,
                        placed: placed.clone(),
                    });
                }
            }
            Dialog::LibUpdate { pi, rows, selected_only } => {
                let (pi, selected_only) = (*pi, *selected_only);
                let title = if selected_only {
                    "Update Selected From Libraries"
                } else {
                    "Update From Libraries"
                };
                let lib_name = self.lib.name();
                let mut go = false;
                window(title, [760.0, 440.0]).show(ctx, |ui| {
                    if rows.is_empty() {
                        ui.label("Every component of the project matches its library.");
                    } else {
                        ui.label(format!(
                            "{} component(s) differ from the library '{}'. Ticked rows are updated.",
                            rows.len(),
                            lib_name
                        ));
                    }
                    ui.add_space(4.0);
                    let defs = [
                        ColumnDef::new("on", "", true, 30.0),
                        ColumnDef::new("designator", "Designator", true, 150.0),
                        ColumnDef::new("component", "Component", true, 180.0),
                        ColumnDef::new("status", "Status", true, 120.0),
                        ColumnDef::new("changes", "What changed", true, 260.0),
                    ];
                    let h = (ui.available_height() - 40.0).max(120.0);
                    let mut none = None;
                    let mut saved = SavedColumns::load(ui.ctx(), "lib_update_rows", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    // The rows in the sort's order (a header click); `view.data` maps the shown rows to `rows`.
                    let view = ListOrder::new(
                        ui.ctx(),
                        "lib_update_rows",
                        &ids,
                        rows.len(),
                        &["designator", "component", "status", "changes"],
                        |i, c| {
                            let r = &rows[i];
                            match c {
                                "designator" => SortVal::Text(r.status.designators.join(", ")),
                                "component" => SortVal::Text(r.status.name.clone()),
                                "status" => SortVal::Text(r.status.state.label().to_string()),
                                _ => SortVal::Text(r.status.changes.join(", ")),
                            }
                        },
                    );
                    let mut clicked: Option<usize> = None;
                    let table = view.apply(
                        Table::new("lib_update_rows", &[]).height(h).not_selectable().columns(&mut saved.set, &defs),
                        &mut clicked,
                    );
                    table.show(
                        ui,
                        rows.len(),
                        &mut none,
                        &mut |ui, n, col, rect, _| {
                            let row = &mut rows[view.data(n)];
                            match ids[col].as_str() {
                                "on" => {
                                    ui.put(rect, egui::Checkbox::without_text(&mut row.on));
                                }
                                "designator" => {
                                    let text = row.status.designators.join(", ");
                                    ui.put(rect, egui::Label::new(text).truncate());
                                }
                                "component" => {
                                    ui.put(rect, egui::Label::new(row.status.name.clone()).truncate());
                                }
                                "status" => {
                                    ui.put(rect, egui::Label::new(row.status.state.label()).truncate());
                                }
                                _ => {
                                    ui.put(rect, egui::Label::new(row.status.changes.join(", ")).truncate());
                                }
                            }
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), "lib_update_rows", clicked);
                    saved.end(ui);
                    ui.add_space(6.0);
                    match ui_kit::dialog_labels(ui, &["Update Selected", "Cancel"]) {
                        Some(0) => go = true,
                        Some(1) => keep = false,
                        _ => {}
                    }
                });
                if go {
                    keep = false;
                    let placed: Vec<Placed> = rows.iter().filter(|r| r.on).flat_map(|r| r.status.placed.iter().copied()).collect();
                    if placed.is_empty() {
                        self.status = "No component is ticked".into();
                        self.lib_message(MsgClass::Warning, self.active, "No component is ticked".into());
                    } else {
                        acts.push(Action::LibApply { pi, placed });
                    }
                }
            }
            _ => {}
        }
        keep
    }
}

/// The Properties row "Library" (see the `row_ui` of `project::libsync`): the status, and Update.
/// nothing to update. Returns true when Update was clicked.
pub(crate) fn row_ui(ui: &mut egui::Ui, row: &LibRow) -> bool {
    let mut clicked = false;
    let color = match row.state {
        SyncState::UpToDate => egui::Color32::from_rgb(0x7f, 0xb0, 0x69),
        SyncState::LibraryNewer => egui::Color32::from_rgb(0xd9, 0xa4, 0x41),
        SyncState::LocalEdits => egui::Color32::from_rgb(0xd9, 0x77, 0x5a),
        SyncState::NotInLibrary => crate::ui_kit::pal::WEAK,
    };
    let hover = match (row.state, row.hover.is_empty()) {
        (SyncState::NotInLibrary, _) => "The system library has no component of this name".to_string(),
        (_, true) => row.state.label().to_string(),
        (_, false) => row.hover.clone(),
    };
    let parts = row.placed.iter().filter(|p| matches!(p, Placed::Part { .. })).count();
    let footprints = row.placed.len() - parts;
    let update_hover = format!("Updates {parts} parts and {footprints} footprints");
    let label = if row.components > 1 {
        format!("Update ({} components)", row.components)
    } else {
        "Update".to_string()
    };
    // Two lines in the value column: the status, then Update right-aligned under it (nothing is clipped).
    crate::ui_kit::prop_row(ui, "Library", |ui| {
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(row.state.label()).color(color)).on_hover_text(hover);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let can = matches!(row.state, SyncState::LibraryNewer | SyncState::LocalEdits);
                let resp = crate::ui_kit::fit_button_enabled(ui, can, &label, &[&label, "Update"]);
                if can {
                    resp.clone().on_hover_text(update_hover);
                }
                if resp.clicked() {
                    clicked = true;
                }
            });
        });
    });
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_library_update_is_an_error_in_the_messages() {
        let mut app = WorkbenchApp::new_headless();
        // No project 0: the update fails, and the failure is in the status line and in the Messages panel.
        app.libsync_run(0, &[]);
        assert_eq!(app.status, "No such project");
        let m = app.messages.last().expect("a message");
        assert!(matches!(m.class, MsgClass::Error));
        assert_eq!(m.source, "Library");
        assert_eq!(m.text, "No such project");
    }
}
