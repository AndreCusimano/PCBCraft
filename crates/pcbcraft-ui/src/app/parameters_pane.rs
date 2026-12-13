//! The Parameters pane: the parameters of the open schematic or board in three sections.
//! Automatic (read only: the current date and time, the document and sheet numbers...), Project (the
//! standard parameters of the project, `ProjectParameters::standard`) and Custom (the project's own
//! parameters, the same list as Project Options > Parameters). Changes go to the project and mark it
//! modified, as Project Options does.
//!
//! The Custom table is `custom_table`, shared with Project Options > Parameters: Add, Edit and Remove (and
//! Refresh there) above the table, Name and Value typed in the cells.

use super::*;
use crate::model::popts_b::ProjectParameters;
use crate::project::params::{groups_of, ParamGroups};
use crate::project::store_ops::{is_library_items, project_index_of};
use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use crate::ui_kit::{self, pal};

const ERR: Color32 = Color32::from_rgb(0xe0, 0x6c, 0x6c);

/// Height of a custom table: fixed, or the room from its top down to the bottom of the visible area
/// (never under `min`; a scroll area then scrolls).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TableHeight {
    Fixed(f32),
    FillRest { min: f32 },
}

/// Height of a table that starts at `top` and should end at `bottom`, never under `min`.
pub(super) fn fill_height(top: f32, bottom: f32, min: f32) -> f32 {
    (bottom - top - 4.0).max(min)
}

/// The editing state of a custom table (the pane and Project Options share the type).
#[derive(Clone, Default)]
pub(super) struct ParamEdit {
    /// The selected row.
    pub sel: Option<usize>,
    /// A name being typed: the name the row had and the text so far. Applied when the field loses focus
    /// (Enter or a click elsewhere), so a half typed name is not checked on every key.
    pub draft: Option<(String, String)>,
    /// The row whose Name cell takes the keyboard focus (Add, Edit).
    pub focus: Option<usize>,
    /// The error of the last add or rename, in red under the buttons.
    pub msg: String,
}

/// The state of the Parameters pane: open sections and the custom table's editing state.
#[derive(Clone)]
struct ParState {
    open: [bool; 3],
    edit: ParamEdit,
}

impl Default for ParState {
    fn default() -> Self {
        ParState {
            open: [true; 3],
            edit: ParamEdit::default(),
        }
    }
}

fn state_id() -> egui::Id {
    egui::Id::new("parameters_pane_state")
}

/// The first free name "Parameter1", "Parameter2", ...
pub(super) fn next_free_name(params: &ProjectParameters) -> String {
    (1..)
        .map(|k| format!("Parameter{k}"))
        .find(|n| !params.params.iter().any(|p| p.name == *n))
        .unwrap_or_default()
}

/// Add: a new row "ParameterN" with an empty value, selected, its Name cell focused.
pub(super) fn add_row(params: &mut ProjectParameters, st: &mut ParamEdit) -> Result<(), String> {
    let name = next_free_name(params);
    params.set(&name, "")?;
    st.sel = Some(params.params.len() - 1);
    st.focus = st.sel;
    st.draft = None;
    st.msg.clear();
    Ok(())
}

/// Edit: the Name cell of the selected row takes the focus.
pub(super) fn edit_row(params: &ProjectParameters, st: &mut ParamEdit) {
    if let Some(i) = st.sel.filter(|&i| i < params.params.len()) {
        st.focus = Some(i);
        st.draft = None;
        st.msg.clear();
    }
}

/// Remove: the selected row goes. False when no row is selected.
pub(super) fn remove_row(params: &mut ProjectParameters, st: &mut ParamEdit) -> bool {
    st.draft = None;
    st.msg.clear();
    let Some(i) = st.sel.take() else { return false };
    let Some(name) = params.params.get(i).map(|p| p.name.clone()) else {
        return false;
    };
    params.remove(&name)
}

/// Renames the parameter `old` to `new` (its value and its place in the list are kept). Ok(false) when the
/// name is the same. A duplicate or an empty name is an error and nothing changes (see `apply_custom`).
pub(super) fn rename_row(params: &mut ProjectParameters, old: &str, new: &str) -> Result<bool, String> {
    if old == new {
        return Ok(false);
    }
    let value = params.value(old).unwrap_or("").to_string();
    apply_custom(params, Some(old), new, &value)?;
    Ok(true)
}

/// The custom parameter table with Add, Edit, Remove (and Refresh, which only drops the selection and any
/// typing) above it. Name and Value are typed in the cells. Returns true when a parameter changed.
pub(super) fn custom_table(ui: &mut egui::Ui, id: &str, params: &mut ProjectParameters, st: &mut ParamEdit, height: TableHeight, refresh: bool) -> bool {
    let mut changed = false;
    let group = ["Add", "Edit", "Remove", "Refresh"];
    ui.horizontal(|ui| {
        if ui_kit::fit_button(ui, "Add", &group).clicked() {
            match add_row(params, st) {
                Ok(()) => changed = true,
                Err(e) => st.msg = e,
            }
        }
        let has_sel = st.sel.is_some_and(|i| i < params.params.len());
        if ui_kit::fit_button_enabled(ui, has_sel, "Edit", &group).clicked() {
            edit_row(params, st);
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Remove", &group).clicked() {
            changed |= remove_row(params, st);
        }
        if refresh && ui_kit::fit_button(ui, "Refresh", &group).clicked() {
            st.sel = None;
            st.draft = None;
            st.focus = None;
            st.msg.clear();
        }
    });
    if !st.msg.is_empty() {
        ui.label(RichText::new(&st.msg).color(ERR));
    } else if params.params.is_empty() {
        ui.weak("No custom parameters.");
    }
    ui.add_space(4.0);

    let height = match height {
        TableHeight::Fixed(h) => h,
        TableHeight::FillRest { min } => fill_height(ui.cursor().top(), ui.clip_rect().bottom(), min),
    };
    let rows: Vec<(String, String)> = params.params.iter().map(|p| (p.name.clone(), p.value.clone())).collect();
    // The table shows the rows in the sort's order (a header click); `view.data(shown)` is the parameter's real
    // index, which the selection, the focus and the edits use.
    let defs = [ColumnDef::new("name", "Name", true, 170.0), ColumnDef::new("value", "Value", true, 200.0)];
    let mut saved = SavedColumns::load(ui.ctx(), id, &defs);
    let ids = saved.set.visible_ids(&defs);
    let view = ListOrder::new(ui.ctx(), id, &ids, rows.len(), &["name", "value"], |i, c| {
        SortVal::Text(if c == "name" { rows[i].0.clone() } else { rows[i].1.clone() })
    });
    let mut sel = view.display(st.sel.filter(|&i| i < rows.len()));
    let mut draft = st.draft.take();
    let mut focus = st.focus.take();
    let mut result: Option<Result<bool, String>> = None;
    let mut clicked: Option<usize> = None;
    let table = view.apply(Table::new(id, &[]).height(height).columns(&mut saved.set, &defs), &mut clicked);
    table.show(
        ui,
        rows.len(),
        &mut sel,
        &mut |ui, shown, k, rect, on| {
            let i = view.data(shown);
            let color = if on { Color32::WHITE } else { pal::TEXT };
            let mut c = cell_ui(ui, rect);
            if ids[k] == "name" {
                let orig = rows[i].0.clone();
                let mut buf = match &draft {
                    Some((o, d)) if *o == orig => d.clone(),
                    _ => orig.clone(),
                };
                let r = c.add(
                    egui::TextEdit::singleline(&mut buf)
                        .id(egui::Id::new((id, "name", i)))
                        .frame(false)
                        .text_color(color)
                        .desired_width(rect.width() - 12.0),
                );
                if focus == Some(i) {
                    r.request_focus();
                    r.scroll_to_me(None);
                    focus = None;
                }
                if r.changed() {
                    draft = Some((orig.clone(), buf.clone()));
                }
                if r.lost_focus() {
                    draft = None;
                    result = Some(rename_row(params, &orig, buf.trim()));
                }
            } else {
                let mut v = rows[i].1.clone();
                let r = c.add(
                    egui::TextEdit::singleline(&mut v)
                        .id(egui::Id::new((id, "value", i)))
                        .frame(false)
                        .text_color(color)
                        .desired_width(rect.width() - 12.0),
                );
                if r.changed() {
                    if let Some(name) = params.params.get(i).map(|p| p.name.clone()) {
                        changed |= params.set(&name, &v).is_ok();
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    view.finish(ui.ctx(), id, clicked);
    saved.end(ui);
    st.sel = sel.map(|shown| view.data(shown));
    st.draft = draft;
    st.focus = focus;
    match result {
        Some(Ok(c)) => {
            changed |= c;
            st.msg.clear();
        }
        Some(Err(e)) => st.msg = e,
        None => {}
    }
    changed
}

/// The custom parameters after the draft row OK: `edit` is the name of the row being edited (None when
/// adding). A name must be free; a renamed row keeps its place in the list. Shared by the tables and tests.
pub(super) fn apply_custom(params: &mut ProjectParameters, edit: Option<&str>, name: &str, value: &str) -> Result<(), String> {
    ProjectParameters::check_name(name)?;
    let taken = params.params.iter().any(|p| p.name == name);
    match edit {
        Some(old) if old == name => params.set(name, value),
        Some(old) => {
            if taken {
                return Err(format!("A parameter called '{name}' already exists"));
            }
            match params.params.iter_mut().find(|p| p.name == old) {
                Some(p) => {
                    p.name = name.to_string();
                    p.value = value.to_string();
                    Ok(())
                }
                None => params.set(name, value),
            }
        }
        None => {
            if taken {
                return Err(format!("A parameter called '{name}' already exists"));
            }
            params.set(name, value)
        }
    }
}

impl WorkbenchApp {
    /// The project the Parameters pane shows: the active document's, else the one selected in the tree.
    /// None when there is no visible project (the hidden Library Items project never counts).
    pub(super) fn params_project_index(&self) -> Option<usize> {
        let visible = |pi: usize| pi < self.ws.projects.len() && !is_library_items(&self.ws.projects[pi]);
        let active = self.active.and_then(|id| project_index_of(&self.ws, id)).filter(|&pi| visible(pi));
        let tree = self
            .tree_sel
            .as_deref()
            .and_then(|s| s.strip_prefix('p'))
            .and_then(|s| s.split('/').next())
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&pi| visible(pi));
        active.or(tree)
    }

    /// The Parameters pane: the parameters of the project of the active document (or of the project
    /// selected in the tree). The Automatic section needs an active document; SheetNumber and SheetTotal
    /// only appear for a schematic.
    pub(super) fn parameters_panel(&mut self, ui: &mut egui::Ui) {
        let Some(pi) = self.params_project_index() else {
            ui.weak("No project open");
            return;
        };
        // The document the automatic values are read for: the active one when it is in this project.
        let doc = self.active.filter(|&id| project_index_of(&self.ws, id) == Some(pi)).unwrap_or(0);
        let mut ps: ParState = ui.ctx().data(|d| d.get_temp(state_id())).unwrap_or_default();
        let groups: ParamGroups = groups_of(&self.ws.projects[pi], doc);
        let proj = &mut self.ws.projects[pi];
        let mut changed = false;
        egui::ScrollArea::vertical()
            .id_salt("parameters_pane_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Automatic: read only, with the text that writes each one. Needs a document to read them for.
                if doc != 0 {
                    ui_kit::section(ui, "Automatic", &mut ps.open[0]);
                    if ps.open[0] {
                        const AUTO: &str = "params_auto";
                        let defs = [
                            ColumnDef::new("name", "Name", true, 120.0),
                            ColumnDef::new("value", "Value", true, 150.0),
                            ColumnDef::new("intext", "In Text", true, 120.0),
                        ];
                        let mut saved = SavedColumns::load(ui.ctx(), AUTO, &defs);
                        let ids = saved.set.visible_ids(&defs);
                        let view = ListOrder::new(ui.ctx(), AUTO, &ids, groups.automatic.len(), &["name", "value"], |i, c| {
                            SortVal::Text(match c {
                                "name" => groups.automatic[i].0.clone(),
                                _ => groups.automatic[i].1.clone(),
                            })
                        });
                        let mut none = None;
                        let mut clicked: Option<usize> = None;
                        let table = view.apply(Table::new(AUTO, &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
                        table.show(
                            ui,
                            groups.automatic.len(),
                            &mut none,
                            &mut |ui, n, k, rect, _| {
                                let (name, value) = &groups.automatic[view.data(n)];
                                let text = match ids[k].as_str() {
                                    "name" => name.clone(),
                                    "value" => value.clone(),
                                    _ => format!("[{name}]"),
                                };
                                cell_text(ui, rect, &text, if ids[k] == "value" { pal::TEXT } else { pal::WEAK });
                            },
                            &mut |_, _| {},
                        );
                        view.finish(ui.ctx(), AUTO, clicked);
                        saved.end(ui);
                        ui.add_space(8.0);
                    }
                }

                // Project: the standard parameters, editable; they are the same for every document of the project.
                ui_kit::section(ui, "Project", &mut ps.open[1]);
                if ps.open[1] {
                    const STD: &str = "params_project";
                    let defs = [
                        ColumnDef::new("name", "Name", true, 120.0),
                        ColumnDef::new("value", "Value", true, 150.0),
                        ColumnDef::new("intext", "In Text", true, 120.0),
                    ];
                    let mut saved = SavedColumns::load(ui.ctx(), STD, &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let view = ListOrder::new(ui.ctx(), STD, &ids, groups.standard.len(), &["name", "value"], |i, c| {
                        SortVal::Text(match c {
                            "name" => groups.standard[i].0.clone(),
                            _ => groups.standard[i].1.clone(),
                        })
                    });
                    let mut none = None;
                    let mut clicked: Option<usize> = None;
                    let table = view.apply(Table::new(STD, &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
                    table.show(
                        ui,
                        groups.standard.len(),
                        &mut none,
                        &mut |ui, n, k, rect, _| {
                            let (name, value) = &groups.standard[view.data(n)];
                            match ids[k].as_str() {
                                "name" => cell_text(ui, rect, name, pal::TEXT),
                                "value" => {
                                    let mut v = value.clone();
                                    let mut c = cell_ui(ui, rect);
                                    if c.add(egui::TextEdit::singleline(&mut v).desired_width(rect.width() - 12.0).frame(false))
                                        .changed()
                                    {
                                        let _ = proj.options.parameters.set_standard(name, &v);
                                        changed = true;
                                    }
                                }
                                _ => cell_text(ui, rect, &format!("[{name}]"), pal::WEAK),
                            }
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), STD, clicked);
                    saved.end(ui);
                    ui.weak("A sheet's own value for one of these names (older files) overrides it on that sheet.");
                    ui.add_space(8.0);
                }

                // Custom: the project's own parameters (Project Options > Parameters shows the same list). The
                // table takes the rest of the visible height; its buttons are above it.
                ui_kit::section(ui, "Custom", &mut ps.open[2]);
                if ps.open[2] {
                    let height = TableHeight::FillRest { min: 120.0 };
                    changed |= custom_table(ui, "params_custom", &mut proj.options.parameters, &mut ps.edit, height, false);
                }
            });
        ui.ctx().data_mut(|d| d.insert_temp(state_id(), ps));
        if changed {
            self.mark_project_modified(pi);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(params: &ProjectParameters) -> Vec<&str> {
        params.params.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn a_custom_parameter_added_here_is_in_the_options_list() {
        let mut params = ProjectParameters::default();
        apply_custom(&mut params, None, "Customer", "ACME").unwrap();
        // Project Options > Parameters lists `params.params`; the pane writes the same list.
        assert_eq!(
            params.params.iter().map(|p| (p.name.as_str(), p.value.as_str())).collect::<Vec<_>>(),
            vec![("Customer", "ACME")]
        );
        assert!(apply_custom(&mut params, None, "Customer", "X").is_err(), "a name is added once");
        apply_custom(&mut params, Some("Customer"), "Client", "ACME 2").unwrap();
        assert_eq!(params.value("Client"), Some("ACME 2"));
        assert_eq!(params.value("Customer"), None, "a renamed row is replaced");
        assert!(apply_custom(&mut params, None, "Title", "x").is_err(), "an automatic name is refused");
        assert!(
            apply_custom(&mut params, None, "Author", "x").is_err(),
            "a standard name is set in the Project section"
        );
    }

    #[test]
    fn add_makes_parameter1_then_parameter2_selected_and_focused() {
        let mut params = ProjectParameters::default();
        let mut st = ParamEdit::default();
        add_row(&mut params, &mut st).unwrap();
        assert_eq!(names(&params), vec!["Parameter1"]);
        assert_eq!((st.sel, st.focus), (Some(0), Some(0)));
        add_row(&mut params, &mut st).unwrap();
        assert_eq!(names(&params), vec!["Parameter1", "Parameter2"]);
        assert_eq!(params.value("Parameter2"), Some(""), "the value starts empty");
        assert_eq!((st.sel, st.focus), (Some(1), Some(1)));
    }

    #[test]
    fn a_free_name_is_reused_after_a_remove() {
        let mut params = ProjectParameters::default();
        params.set("Parameter1", "a").unwrap();
        params.set("Parameter3", "c").unwrap();
        assert_eq!(next_free_name(&params), "Parameter2");
    }

    #[test]
    fn a_rename_to_a_taken_or_empty_name_is_refused_and_changes_nothing() {
        let mut params = ProjectParameters::default();
        params.set("Parameter1", "a").unwrap();
        params.set("Parameter2", "b").unwrap();
        assert!(rename_row(&mut params, "Parameter2", "Parameter1").is_err());
        assert!(rename_row(&mut params, "Parameter2", "").is_err());
        assert!(rename_row(&mut params, "Parameter2", "bad name").is_err());
        assert_eq!(names(&params), vec!["Parameter1", "Parameter2"]);
        assert_eq!(params.value("Parameter2"), Some("b"));
        assert_eq!(rename_row(&mut params, "Parameter2", "Parameter2"), Ok(false));
        assert_eq!(rename_row(&mut params, "Parameter2", "Customer"), Ok(true));
        assert_eq!(names(&params), vec!["Parameter1", "Customer"], "the row keeps its place");
        assert_eq!(params.value("Customer"), Some("b"), "and its value");
    }

    #[test]
    fn remove_takes_the_selected_row_only() {
        let mut params = ProjectParameters::default();
        let mut st = ParamEdit::default();
        assert!(!remove_row(&mut params, &mut st), "nothing selected");
        add_row(&mut params, &mut st).unwrap();
        add_row(&mut params, &mut st).unwrap();
        st.sel = Some(0);
        assert!(remove_row(&mut params, &mut st));
        assert_eq!(names(&params), vec!["Parameter2"]);
        assert_eq!(st.sel, None);
    }

    #[test]
    fn edit_focuses_the_name_of_the_selected_row_only() {
        let mut params = ProjectParameters::default();
        let mut st = ParamEdit::default();
        add_row(&mut params, &mut st).unwrap();
        st.focus = None;
        st.sel = None;
        edit_row(&params, &mut st);
        assert_eq!(st.focus, None, "no selection, no focus");
        st.sel = Some(0);
        edit_row(&params, &mut st);
        assert_eq!(st.focus, Some(0));
    }

    #[test]
    fn the_same_list_serves_the_pane_and_project_options() {
        // Both read `options.parameters`: a row added in one is listed in the other and in the texts.
        let mut params = ProjectParameters::default();
        let mut st = ParamEdit::default();
        add_row(&mut params, &mut st).unwrap();
        params.set("Customer", "ACME").unwrap();
        assert_eq!(params.as_map().get("Parameter1").map(String::as_str), Some(""));
        assert_eq!(params.as_map().get("Customer").map(String::as_str), Some("ACME"));
    }

    #[test]
    fn the_fill_height_takes_the_visible_room_and_keeps_a_minimum() {
        assert_eq!(fill_height(300.0, 700.0, 120.0), 396.0);
        assert_eq!(fill_height(900.0, 700.0, 120.0), 120.0, "scrolled out of view: the minimum");
    }

    #[test]
    fn the_parameters_pane_is_available_for_every_kind_of_document() {
        use crate::model::DocKind;
        let mut app = WorkbenchApp::new_headless_demo();
        assert!(app.pane_available(Pane::Parameters), "no document active");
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
        ids.extend(app.ws.projects[0].docs.iter().map(|d| d.id));
        for id in ids {
            app.open_doc(id);
            assert!(app.pane_available(Pane::Parameters), "available for document {id}");
            assert_eq!(app.params_project_index(), Some(0), "the document's project");
        }
        // Only a schematic has the sheet numbers among its automatic values.
        let sheet = app.ws.projects[0].docs.iter().find(|d| matches!(d.kind, DocKind::Sheet(_))).unwrap().id;
        let names = |id: u64| -> Vec<String> {
            crate::project::params::groups_of(&app.ws.projects[0], id)
                .automatic
                .into_iter()
                .map(|x| x.0)
                .collect()
        };
        assert!(names(sheet).iter().any(|n| n == "SheetNumber"));
        let stack = app.ws.projects[0].docs.iter().find(|d| matches!(d.kind, DocKind::Stackup(_))).unwrap().id;
        assert!(!names(stack).iter().any(|n| n == "SheetNumber" || n == "SheetTotal"));
    }

    #[test]
    fn with_no_project_the_pane_is_there_and_says_so() {
        let mut app = WorkbenchApp::new_headless_demo();
        app.ws.projects.clear();
        app.active = None;
        app.tree_sel = None;
        assert!(app.pane_available(Pane::Parameters));
        assert_eq!(app.params_project_index(), None);
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(600.0, 400.0))),
            ..Default::default()
        };
        let out = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| app.parameters_panel(ui));
        });
        let mut text = vec![];
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut text));
        assert!(text.iter().any(|t| t == "No project open"), "{text:?}");
    }

    #[test]
    fn the_tree_selection_picks_the_project_when_no_document_is_active() {
        let mut app = WorkbenchApp::new_headless_demo();
        app.active = None;
        app.tree_sel = Some("p0".into());
        assert_eq!(app.params_project_index(), Some(0));
    }
}
