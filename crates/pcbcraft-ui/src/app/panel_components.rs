//! Components panel: the library drop-down, the category filter, the search field and the
//! component table (resizable columns, whole-row selection); below it the selected component: symbol,
//! footprint and 3D previews in one row and the parameter table. The row's context menu holds Place,
//! Edit, Duplicate, Create and Delete (the editor is in `view_component.rs`).

use super::panel_comp_preview::{clamp_choice, model_caption, paint_3d};
use super::view_component;
use super::*;
use crate::library::LibComponent;
use crate::model::{FootprintDef, ProjectLibrary, SymbolDef};
use crate::project::lookup;
use crate::ui_kit;
use crate::ui_kit::table::{
    cell_text, columns_release, sort_clicked, sort_get, sort_pos, sort_rows, table_state, ColumnDef, ListOrder, SavedColumns, SortVal, Table,
};

/// Default height of the details block (chooser line, previews, parameters) under the table.
const DETAILS_H: f32 = 250.0;
/// Smallest table and details heights, and the splitter handle height.
const MIN_TABLE_H: f32 = 90.0;
const MIN_DETAILS_H: f32 = 150.0;
const HANDLE_H: f32 = 8.0;

/// Table height for a wanted height in a pane `avail` tall: both parts keep their minimum when the
/// pane allows (the table wins when it does not).
pub(super) fn split_height(want: f32, avail: f32) -> f32 {
    want.min(avail - MIN_DETAILS_H - HANDLE_H).max(MIN_TABLE_H)
}
const PREVIEW_H: f32 = 100.0;

/// Built-in columns of the Components table, in their default order; `LIB_SHOWN` are the ones shown at first.
/// Other columns are the parameters of the components ("param:<name>").
pub(super) const LIB_COLUMNS: [&str; 7] = ["name", "description", "footprint", "symbol", "type", "library", "value"];
pub(super) const LIB_SHOWN: [&str; 3] = ["name", "description", "footprint"];

/// Title of a column of the Components table.
pub(super) fn lib_col_title(id: &str) -> String {
    match id {
        "name" => "Name".into(),
        "description" => "Description".into(),
        "footprint" => "Footprint".into(),
        "symbol" => "Symbol".into(),
        "type" => "Type".into(),
        "library" => "Library".into(),
        "value" => "Value".into(),
        other => other.strip_prefix("param:").unwrap_or(other).to_string(),
    }
}

/// Columns the table can show: the built-in ones, then the parameters (the ones of `items` and the ones
/// `known` already holds), the parameters sorted by name. Parameters start hidden.
pub(super) fn lib_defs(items: &[LibComponent], known: &[String]) -> Vec<ColumnDef> {
    let mut params: Vec<String> = items.iter().flat_map(|c| c.params.iter().map(|(k, _)| k.clone())).collect();
    params.extend(known.iter().filter_map(|k| k.strip_prefix("param:").map(str::to_string)));
    params.sort_by_key(|p| p.to_lowercase());
    params.dedup();
    let mut out: Vec<ColumnDef> = LIB_COLUMNS
        .iter()
        .map(|id| ColumnDef::new(*id, lib_col_title(id), LIB_SHOWN.contains(id), if *id == "description" { 200.0 } else { 130.0 }))
        .collect();
    out.extend(params.into_iter().map(|p| ColumnDef::new(format!("param:{p}"), p, false, 130.0)));
    out
}

/// Text of one cell of the Components table: the field or parameter `id` of component `c`, "" when missing.
pub(super) fn lib_cell_text(c: &LibComponent, id: &str, lib_name: &str) -> String {
    match id {
        "name" => c.name.clone(),
        "description" => c.description.clone(),
        "footprint" => c.footprints.first().cloned().unwrap_or_else(|| "-".into()),
        "symbol" => c.symbol.clone().unwrap_or_default(),
        "type" => c.component_type.clone(),
        "library" => lib_name.to_string(),
        "value" => c.value.clone(),
        other => other
            .strip_prefix("param:")
            .and_then(|p| c.params.iter().find(|(k, _)| k == p))
            .map(|(_, v)| v.clone())
            .unwrap_or_default(),
    }
}

/// Key of the "Untyped" entry of the template drop-down: components with no template. A name no template can have.
pub(super) const UNTYPED_KEY: &str = "\u{1}untyped";

/// The template names of the components, sorted and without repeats, then `UNTYPED_KEY` when some component
/// has no template. The drop-down lists them after "All" (key "").
pub(super) fn type_keys(items: &[LibComponent]) -> Vec<String> {
    let mut keys: Vec<String> = items
        .iter()
        .map(|c| c.component_type.as_str())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect();
    keys.sort();
    keys.dedup();
    if items.iter().any(|c| c.component_type.is_empty()) {
        keys.push(UNTYPED_KEY.to_string());
    }
    keys
}

/// The template choice as the panel uses it: `choice` when its template is in `items`, else "" (All).
pub(super) fn type_choice(items: &[LibComponent], choice: &str) -> String {
    if choice.is_empty() || type_keys(items).iter().any(|k| k == choice) {
        choice.to_string()
    } else {
        String::new()
    }
}

/// True when component `c` is shown for the template choice `key` ("" = All, `UNTYPED_KEY`, or a template name).
pub(super) fn type_match(c: &LibComponent, key: &str) -> bool {
    match key {
        "" => true,
        UNTYPED_KEY => c.component_type.is_empty(),
        name => c.component_type == name,
    }
}

/// The number of components `type_match` keeps for `key`.
pub(super) fn type_count(items: &[LibComponent], key: &str) -> usize {
    items.iter().filter(|c| type_match(c, key)).count()
}

/// Indexes of the components the panel lists: the template filter, then the search text (see
/// `type_match` and `LibComponent::matches`). Keeps the library's order.
pub(super) fn panel_rows(items: &[LibComponent], key: &str, query: &str) -> Vec<usize> {
    (0..items.len()).filter(|i| type_match(&items[*i], key) && items[*i].matches(query)).collect()
}

/// The rows of `rows` whose component uses the symbol `symbol` (its `LibComponent.symbol`); all rows when None.
pub(super) fn symbol_rows(items: &[LibComponent], rows: &[usize], symbol: Option<&str>) -> Vec<usize> {
    rows.iter()
        .copied()
        .filter(|&i| symbol.is_none_or(|s| items[i].symbol.as_deref() == Some(s)))
        .collect()
}

/// Caption of the template drop-down with the number of components it holds: "All", the template name or "Untyped".
pub(super) fn category_label(items: &[LibComponent], key: &str) -> String {
    let name = match key {
        "" => "All",
        UNTYPED_KEY => "Untyped",
        name => name,
    };
    format!("{name}  ({})", type_count(items, key))
}

/// The line over a preview box: a drop-down when there is more than one choice (variants of a footprint's
/// 3D model, say); with one choice nothing is written over the preview, so no title sits above the icon.
fn chooser(ui: &mut egui::Ui, id: &str, w: f32, items: &[String], sel: &mut usize) {
    ui.allocate_ui(vec2(w, 20.0), |ui| {
        ui.set_width(w);
        *sel = clamp_choice(items.len(), *sel);
        if items.len() > 1 {
            crate::ui_kit::combo(ui, id, items[*sel].as_str(), crate::ui_kit::ComboW::Medium, |ui| {
                for (i, n) in items.iter().enumerate() {
                    ui.selectable_value(sel, i, n.as_str());
                }
            });
        }
    });
}

impl WorkbenchApp {
    /// Position in the lookup chain (project library first) of the local component called `name`: the
    /// index `Action::PlaceLib` takes.
    fn place_index(&self, name: &str) -> Option<usize> {
        self.placeable_components().iter().position(|c| c.name == name)
    }

    /// The project library the panel shows when its source is the project (`None` otherwise, or when the
    /// active document has no project).
    fn panel_plib(&self) -> Option<&ProjectLibrary> {
        if self.lib_project {
            self.active_plib()
        } else {
            None
        }
    }

    /// The components the panel lists: the project's library in the project source, else the library shown.
    fn panel_items(&self) -> Vec<LibComponent> {
        if !self.lib_project {
            return self.lib.items.clone();
        }
        self.panel_plib().map(|p| p.components.clone()).unwrap_or_default()
    }

    /// A symbol for the details: the project's copy first (project source), then the library shown.
    fn panel_symbol(&self, name: &str) -> Option<SymbolDef> {
        lookup::symbol_in(self.panel_plib(), Some(&self.lib), name)
    }

    /// A footprint for the details, as `panel_symbol`.
    fn panel_footprint(&self, name: &str) -> Option<FootprintDef> {
        lookup::footprint_in(self.panel_plib(), Some(&self.lib), name)
    }

    /// Components panel: the library choice (the libraries of the folder, the project's, KiCad), the category
    /// and search filters, the component table, and the details of the selected component.
    pub(super) fn components_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let project = self.active.and_then(|id| lookup::project_of_doc(&self.ws, id)).map(|p| p.name.clone());
        let project_view = self.lib_project && project.is_some();
        ui.horizontal(|ui| {
            ui.label("Library");
            let label = if self.kicad.active {
                "KiCad".to_string()
            } else if project_view {
                format!("Project: {}", project.as_deref().unwrap_or_default())
            } else {
                self.lib.name()
            };
            crate::ui_kit::combo(ui, "lib_source", label, crate::ui_kit::ComboW::Small, |ui| {
                for n in self.libs.names.clone() {
                    let on = !self.kicad.active && !project_view && n == self.lib.name();
                    if ui.selectable_label(on, n.as_str()).clicked() {
                        acts.push(Action::LibChoose(LibChoice::Library(n)));
                    }
                }
                if let Some(p) = &project {
                    if ui.selectable_label(project_view, format!("Project: {p}")).clicked() {
                        acts.push(Action::LibChoose(LibChoice::Project));
                    }
                }
                if ui.selectable_label(self.kicad.active, "KiCad").clicked() {
                    acts.push(Action::LibChoose(LibChoice::KiCad));
                }
            });
        });
        if self.kicad.active {
            egui::ScrollArea::vertical()
                .id_salt("kicad_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| self.kicad_panel(ui, acts));
            return;
        }
        // The project source edits nothing here: its components are changed in the project library document.
        let editable = !project_view;
        let items = if project_view { self.panel_items() } else { self.lib.items.clone() };
        if self.lib_sel >= items.len() {
            self.lib_sel = 0;
        }
        let lib_name = if project_view { project.clone().unwrap_or_default() } else { self.lib.name() };
        let sel = self.lib_sel;
        let has = sel < items.len();
        let can_save_sel = self.edit_state().0 && matches!(self.kind_tag(), 1 | 2);
        ui.horizontal(|ui| {
            // The component templates of the listed components: All, then each template, then Untyped.
            self.lib_type = type_choice(&items, &self.lib_type);
            let keys: Vec<String> = std::iter::once(String::new()).chain(type_keys(&items)).collect();
            crate::ui_kit::combo(ui, "lib_cat", category_label(&items, &self.lib_type), crate::ui_kit::ComboW::Medium, |ui| {
                for key in &keys {
                    ui.selectable_value(&mut self.lib_type, key.clone(), category_label(&items, key));
                }
            })
            .response
            .on_hover_text(if project_view {
                "Project library".to_string()
            } else {
                format!("Library: {}", self.lib.file().display())
            });
            ui.menu_button("☰", |ui| {
                ui.set_min_width(250.0);
                if ui_kit::menu_row(ui, Some(Icon::Part), None, "Create Component...", "", true) {
                    acts.push(Action::LibCreate);
                }
                if ui_kit::menu_row(ui, None, None, "Edit Component...", "", has && editable) {
                    acts.push(Action::LibEdit(sel));
                }
                if ui_kit::menu_row(ui, Some(Icon::Copy), None, "Duplicate Component...", "", has && editable) {
                    acts.push(Action::LibDuplicate(sel));
                }
                if ui_kit::menu_row(ui, None, None, "Delete Component...", "", has && editable) {
                    acts.push(Action::LibDelete(sel));
                }
                ui.separator();
                if ui_kit::menu_row(ui, Some(Icon::Save), None, "Save Selected Part to Library", "", can_save_sel) {
                    acts.push(Action::LibFromSelection);
                }
                if ui_kit::menu_row(ui, None, None, "Export Library...", "", true) {
                    acts.push(Action::LibExport);
                }
            });
        });
        ui.add_space(4.0);
        // Choose... in Properties lists the components of one symbol until "Show all" clears it.
        if let Some(sym) = self.lib_symbol.clone() {
            ui.horizontal(|ui| {
                ui.label(format!("Symbol: {sym}"));
                if ui_kit::bordered_button(ui, "Show all", 80.0).clicked() {
                    self.lib_symbol = None;
                }
            });
            ui.add_space(4.0);
        }
        ui_kit::search_field(ui, &mut self.lib_find, "Search");
        ui.add_space(4.0);
        let avail = ui.available_height();
        if has {
            let hid = egui::Id::new("lib_table_h");
            let want: f32 = ui.data(|d| d.get_temp(hid)).unwrap_or(avail - DETAILS_H);
            let table_h = split_height(want, avail);
            self.component_table(ui, acts, &items, editable, table_h, &lib_name);
            // Drag handle on the bottom edge of the table.
            let (hr, resp) = ui.allocate_exact_size(vec2(ui.available_width(), HANDLE_H), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if resp.dragged() {
                let h = split_height(table_h + resp.drag_delta().y, avail);
                ui.data_mut(|d| d.insert_temp(hid, h));
            }
            let col = if resp.hovered() || resp.dragged() { pal::ACCENT } else { pal::PANEL_LINE };
            ui.painter().rect_filled(Rect::from_center_size(hr.center(), vec2(40.0, 2.0)), 1.0, col);
            if let Some(c) = items.get(sel).cloned() {
                let h = ui.available_height().max(60.0);
                ui.allocate_ui(vec2(ui.available_width(), h), |ui| self.component_details(ui, &c));
            }
        } else {
            self.component_table(ui, acts, &items, editable, avail.max(MIN_TABLE_H), &lib_name);
        }
    }

    /// The table of components: header with draggable column separators and titles that move the columns
    /// (drag) and open the column menu (right click); rows that highlight whole. The column arrangement lives
    /// in the preferences and is saved when the mouse is let go.
    fn component_table(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>, items: &[LibComponent], editable: bool, height: f32, lib_name: &str) {
        let rows = panel_rows(items, &type_choice(items, &self.lib_type), &self.lib_find);
        let rows = symbol_rows(items, &rows, self.lib_symbol.as_deref());
        if rows.is_empty() {
            ui.weak("No components match.");
            return;
        }
        const TABLE: &str = "lib_components";
        let before = table_state(&mut self.prefs.table_columns, TABLE).clone();
        let defs = lib_defs(items, &before.order);
        let mut cs = std::mem::take(table_state(&mut self.prefs.table_columns, TABLE));
        let ids = cs.visible_ids(&defs);
        // The rows in the sort's order (a header click, see `sort_clicked`).
        let mut rows = rows;
        let sort = sort_get(ui.ctx(), TABLE);
        if let Some((col, desc)) = &sort {
            sort_rows(&mut rows, *desc, |i| SortVal::Text(lib_cell_text(&items[i], col, lib_name)));
        }
        let mut clicked: Option<usize> = None;
        let mut sel = rows.iter().position(|i| *i == self.lib_sel);
        let place_index = |name: &str| self.place_index(name);
        let mut picked = None;
        let fit = |row: usize, col: &str| lib_cell_text(&items[rows[row]], col, lib_name);
        let table = Table::new(TABLE, &[]).height(height).columns(&mut cs, &defs).fit_text(&fit);
        let table = match sort_pos(&sort, &ids) {
            Some(p) => table.sortable(p, &mut clicked),
            None => table.header_clicks(&mut clicked),
        };
        table.show(
            ui,
            rows.len(),
            &mut sel,
            &mut |ui, n, k, rect, selected| {
                let c = &items[rows[n]];
                let text = lib_cell_text(c, &ids[k], lib_name);
                cell_text(ui, rect, &text, if selected { Color32::WHITE } else { pal::TEXT });
            },
            &mut |n, resp| {
                let i = rows[n];
                if resp.clicked() || resp.secondary_clicked() {
                    picked = Some(i);
                }
                let name = items[i].name.clone();
                if resp.double_clicked() {
                    if let Some(p) = place_index(&name) {
                        acts.push(Action::PlaceLib(p));
                    }
                }
                resp.context_menu(|ui| {
                    ui.set_min_width(190.0);
                    if ui_kit::menu_row(ui, None, None, &format!("Place {name}"), "", place_index(&name).is_some()) {
                        if let Some(p) = place_index(&name) {
                            acts.push(Action::PlaceLib(p));
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_row(ui, None, None, "Edit...", "", editable) {
                        acts.push(Action::LibEdit(i));
                        ui.close_menu();
                    }
                    if ui_kit::menu_row(ui, Some(Icon::Copy), None, "Duplicate", "", editable) {
                        acts.push(Action::LibDuplicate(i));
                        ui.close_menu();
                    }
                    if ui_kit::menu_row(ui, Some(Icon::Part), None, "Create...", "", true) {
                        acts.push(Action::LibCreate);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_row(ui, None, None, "Delete...", "", editable) {
                        acts.push(Action::LibDelete(i));
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui_kit::menu_row(ui, None, None, "Refresh", "F5", true) {
                        acts.push(Action::LibRefresh);
                        ui.close_menu();
                    }
                });
            },
        );
        if let Some(i) = picked {
            self.lib_sel = i;
        }
        sort_clicked(ui.ctx(), TABLE, &ids, clicked);
        // Saved when the mouse is let go (a drag changes the widths on every frame).
        let changed = cs != before;
        self.prefs.table_columns.insert(TABLE.to_string(), cs);
        columns_release(ui, egui::Id::new("lib_columns_dirty"), changed);
    }

    /// Details of one component: symbol, footprint and 3D previews side by side, then the parameters.
    fn component_details(&mut self, ui: &mut egui::Ui, c: &LibComponent) {
        let total = ui.available_width();
        let gap = 6.0;
        let w = ((total - gap * 2.0) / 3.0).floor().max(40.0);
        let fp_id = egui::Id::new(("comp_fp_choice", &c.name));
        let mut fp_sel: usize = ui.data(|d| d.get_temp(fp_id)).unwrap_or(0);
        fp_sel = clamp_choice(c.footprints.len(), fp_sel);
        let fp_def = c.footprints.get(fp_sel).and_then(|f| self.panel_footprint(f));
        let model_names: Vec<String> = match &fp_def {
            Some(d) if d.models.len() > 1 => d.models.iter().map(|m| model_caption(&m.path)).collect(),
            Some(d) if d.models.len() == 1 => vec![model_caption(&d.models[0].path)],
            Some(d) if !d.bodies.is_empty() => vec!["Bodies".to_string()],
            _ => vec![],
        };
        let m_id = egui::Id::new(("comp_3d_choice", &c.name, fp_sel));
        let mut m_sel: usize = ui.data(|d| d.get_temp(m_id)).unwrap_or(0);
        let sym = c.symbol.as_deref().and_then(|s| self.panel_symbol(s));
        let sym_names = vec![c.symbol.clone().unwrap_or_else(|| "Board part".to_string())];
        let fp_names = c.footprints.clone();
        let mut s_sel = 0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                chooser(ui, "cp_sym", w, &sym_names, &mut s_sel);
                let (r, _) = ui.allocate_exact_size(vec2(w, PREVIEW_H), Sense::hover());
                match &sym {
                    Some(def) => view_component::paint_symbol(&ui.painter_at(r), r, def),
                    None => view_component::paint_none(&ui.painter_at(r), r, "No symbol"),
                }
            });
            ui.vertical(|ui| {
                chooser(ui, "cp_fp", w, &fp_names, &mut fp_sel);
                let (r, _) = ui.allocate_exact_size(vec2(w, PREVIEW_H), Sense::hover());
                match &fp_def {
                    Some(def) => view_component::paint_footprint(&ui.painter_at(r), r, def),
                    None => view_component::paint_none(&ui.painter_at(r), r, "No footprint"),
                }
            });
            ui.vertical(|ui| {
                chooser(ui, "cp_3d", w, &model_names, &mut m_sel);
                let (r, _) = ui.allocate_exact_size(vec2(w, PREVIEW_H), Sense::hover());
                match &fp_def {
                    Some(def) if !model_names.is_empty() => {
                        let meshes = self.preview_meshes_cached(ui, def, m_sel);
                        if meshes.is_empty() {
                            view_component::paint_none(&ui.painter_at(r), r, "No 3D model");
                        } else {
                            paint_3d(&ui.painter_at(r), r, def, &meshes);
                        }
                    }
                    _ => view_component::paint_none(&ui.painter_at(r), r, "No 3D model"),
                }
            });
        });
        ui.data_mut(|d| {
            d.insert_temp(fp_id, fp_sel);
            d.insert_temp(m_id, m_sel);
        });
        ui.add_space(4.0);
        // Parameters, full width: Name | Value (the value column takes the rest).
        let mut rows: Vec<(&str, &str)> = vec![("Description", &c.description), ("Value", &c.value)];
        rows.extend(c.params.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        const PARAMS: &str = "lib_params";
        let defs = [ColumnDef::new("name", "Name", true, 112.0), ColumnDef::new("value", "Value", true, 100.0)];
        let mut saved = SavedColumns::load(ui.ctx(), PARAMS, &defs);
        let ids = saved.set.visible_ids(&defs);
        let view = ListOrder::new(ui.ctx(), PARAMS, &ids, rows.len(), &["name", "value"], |n, c| {
            SortVal::Text(if c == "name" { rows[n].0.to_string() } else { rows[n].1.to_string() })
        });
        let mut none = None;
        let mut clicked: Option<usize> = None;
        let h = ui.available_height().max(60.0);
        let table = view.apply(Table::new(PARAMS, &[]).height(h).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
        table.show(
            ui,
            rows.len(),
            &mut none,
            &mut |ui, n, k, rect, _| {
                let (name, value) = rows[view.data(n)];
                if ids[k] == "name" {
                    cell_text(ui, rect, name, pal::WEAK);
                } else {
                    cell_text(ui, rect, value, pal::TEXT);
                }
            },
            &mut |_, _| {},
        );
        view.finish(ui.ctx(), PARAMS, clicked);
        saved.end(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::builtin_components;
    use crate::ui_kit::table::ColumnSet;

    #[test]
    fn choose_lists_the_components_of_one_symbol() {
        let items = builtin_components();
        let rows = panel_rows(&items, "", "");
        assert_eq!(symbol_rows(&items, &rows, None), rows);
        let sym = items.iter().find_map(|c| c.symbol.clone()).expect("a built-in component with a symbol");
        let of_sym = symbol_rows(&items, &rows, Some(&sym));
        assert!(!of_sym.is_empty());
        assert!(of_sym.iter().all(|i| items[*i].symbol.as_deref() == Some(sym.as_str())));
        assert_eq!(of_sym.len(), items.iter().filter(|c| c.symbol.as_deref() == Some(sym.as_str())).count());
        assert!(symbol_rows(&items, &rows, Some("no such symbol")).is_empty());
    }

    #[test]
    fn category_filter_then_search() {
        let items = builtin_components();
        let all = panel_rows(&items, "", "");
        assert_eq!(all.len(), items.len());
        let resistors = panel_rows(&items, "Resistor", "");
        assert!(resistors.iter().all(|i| items[*i].component_type == "Resistor"));
        assert_eq!(resistors.len(), items.iter().filter(|c| c.component_type == "Resistor").count());
        // Search is case-insensitive and looks at name, description, value and parameters.
        let led = panel_rows(&items, "", "LED");
        assert!(led.iter().all(|i| items[*i].name.starts_with("LED") || items[*i].description.contains("LED")));
        assert_eq!(panel_rows(&items, "", "  ").len(), items.len());
        assert!(panel_rows(&items, "", "no such part xyz").is_empty());
        // Rows keep the library order.
        assert!(panel_rows(&items, "", "0603").windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn template_filter_lists_types_sorted_with_untyped_last() {
        let mut items = builtin_components();
        items[0].component_type = "Zener".into();
        items[1].component_type = String::new();
        items[2].component_type = "Capacitor".into();
        let keys = type_keys(&items);
        assert_eq!(keys.last().map(String::as_str), Some(UNTYPED_KEY));
        let names = &keys[..keys.len() - 1];
        assert!(names.windows(2).all(|w| w[0] < w[1]), "sorted and distinct: {names:?}");
        assert!(names.contains(&"Zener".to_string()) && names.contains(&"Capacitor".to_string()));
        // Each choice keeps only its own components.
        let untyped = panel_rows(&items, UNTYPED_KEY, "");
        assert_eq!(untyped, vec![1]);
        assert!(panel_rows(&items, "Zener", "").iter().all(|i| items[*i].component_type == "Zener"));
        assert_eq!(category_label(&items, UNTYPED_KEY), format!("Untyped  ({})", type_count(&items, UNTYPED_KEY)));
    }

    #[test]
    fn template_choice_falls_back_to_all_when_its_template_is_gone() {
        let mut items = builtin_components();
        items[0].component_type = "Zener".into();
        assert_eq!(type_choice(&items, "Zener"), "Zener");
        assert_eq!(type_choice(&items, "Gone"), "");
        assert_eq!(type_choice(&items, ""), "");
        assert_eq!(type_choice(&items, UNTYPED_KEY), "", "no untyped component: All");
        assert_eq!(panel_rows(&items, &type_choice(&items, "Gone"), "").len(), items.len());
    }

    #[test]
    fn split_keeps_minimums() {
        assert_eq!(split_height(300.0, 800.0), 300.0);
        assert_eq!(split_height(900.0, 800.0), 800.0 - MIN_DETAILS_H - HANDLE_H);
        assert_eq!(split_height(10.0, 800.0), MIN_TABLE_H);
        assert_eq!(split_height(300.0, 100.0), MIN_TABLE_H);
    }

    #[test]
    fn category_label_counts_its_members() {
        let items = builtin_components();
        assert_eq!(category_label(&items, ""), format!("All  ({})", items.len()));
        assert_eq!(category_label(&items, "Resistor"), format!("Resistor  ({})", type_count(&items, "Resistor")));
    }

    #[test]
    fn column_menu_lists_the_fields_then_the_sorted_parameters() {
        let mut a = LibComponent {
            name: "R1".into(),
            ..LibComponent::blank()
        };
        a.params = vec![("Tolerance".into(), "1%".into()), ("Part Number".into(), "RC0603".into())];
        let mut b = LibComponent {
            name: "R2".into(),
            ..LibComponent::blank()
        };
        b.params = vec![("manufacturer".into(), "Acme".into()), ("Part Number".into(), "X".into())];
        let got = lib_defs(&[a, b], &[]);
        let ids: Vec<&str> = got.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(&ids[..7], &LIB_COLUMNS[..]);
        assert_eq!(&ids[7..], &["param:manufacturer", "param:Part Number", "param:Tolerance"]);
        assert_eq!(got[7].title, "manufacturer", "the title is the parameter name");
        assert!(!got[7].shown, "a parameter column starts hidden");
        // a parameter the column set already holds stays in the list, even when this library lacks it
        let kept = lib_defs(&[], &["param:Old".to_string()]);
        assert_eq!(kept.last().map(|d| d.id.as_str()), Some("param:Old"));
    }

    #[test]
    fn a_parameter_of_the_components_becomes_a_choosable_column() {
        // the parameter names of every component shown, sorted, after the built-in columns
        let mut a = LibComponent {
            name: "C1".into(),
            ..LibComponent::blank()
        };
        a.params = vec![("Voltage".into(), "50V".into())];
        let mut cs = ColumnSet::default();
        let defs = lib_defs(&[a], &[]);
        assert_eq!(cs.visible_ids(&defs), vec!["name", "description", "footprint"]);
        assert!(defs.iter().any(|d| d.id == "param:Voltage"), "the parameter is offered");
        cs.set_shown("param:Voltage", true);
        assert_eq!(cs.visible_ids(&defs).last().map(String::as_str), Some("param:Voltage"));
    }

    #[test]
    fn cells_show_the_field_or_parameter_or_nothing() {
        let mut c = LibComponent {
            name: "C1".into(),
            description: "Cap".into(),
            value: "100n".into(),
            component_type: "Capacitor".into(),
            ..LibComponent::blank()
        };
        c.params = vec![("Part Number".into(), "CL10".into())];
        c.footprints.clear();
        assert_eq!(lib_cell_text(&c, "name", "Lib"), "C1");
        assert_eq!(lib_cell_text(&c, "footprint", "Lib"), "-");
        assert_eq!(lib_cell_text(&c, "type", "Lib"), "Capacitor");
        assert_eq!(lib_cell_text(&c, "library", "Lib"), "Lib");
        assert_eq!(lib_cell_text(&c, "param:Part Number", "Lib"), "CL10");
        assert_eq!(lib_cell_text(&c, "param:Manufacturer", "Lib"), "", "a missing parameter is empty");
    }

    #[test]
    fn the_default_columns_are_name_description_footprint() {
        let s = default_lib_columns_for_test();
        assert_eq!(s.visible(), vec!["name", "description", "footprint"]);
    }

    fn default_lib_columns_for_test() -> ColumnSet {
        ColumnSet::with_defaults(&LIB_COLUMNS, &LIB_SHOWN)
    }
}
