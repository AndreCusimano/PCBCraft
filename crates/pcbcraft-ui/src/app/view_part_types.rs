//! The Templates document of a library (the General tree opens it as "Templates (n)" under each
//! library): the component templates of the library, kept in its `Templates.json`. On the left, the list of
//! templates with their designator prefix and how many components use each; on the right, the selected one:
//! name, prefix, description and its parameter table (name, unit, default, required) with Add, Remove, Up and
//! Down. Save writes the template and follows the change into the library's components
//! (`part_types::change_template`): a renamed parameter keeps its values, a new one appears empty, a removed one
//! stays on the components as a custom parameter. Delete asks first; the components then lose their type.

use super::view_general::free_name;
use super::view_lib_docs::{count_text, list_footer, FOOT_GAP, FOOT_H, SECTION_GAP};
use super::*;

/// Width of the template list on the left of the document.
const LIST_W: f32 = 260.0;
use crate::library::Library;
use crate::part_types::{self, ParamDef, PartType};
use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use crate::ui_kit::{self, pal};
use eframe::egui::{vec2, Align, Layout, TextEdit};

/// Buttons of the document's toolbar (one width for all, see `ui_kit::fit_button`).
const BUTTONS: &[&str] = &["New", "Duplicate", "Delete", "Save"];

/// The template being edited: the stored one (`stored`, with its description) and the draft.
#[derive(Clone)]
struct Draft {
    /// The name the template has in the library file.
    orig: String,
    t: PartType,
    description: String,
    stored: (PartType, String),
    /// The stored name each parameter of `t` came from (None: added in this draft), parallel to `t.params`.
    origins: Vec<Option<String>>,
    /// The selected parameter row.
    sel: Option<usize>,
}

/// What the Templates document keeps between frames.
#[derive(Default)]
pub(super) struct TplState {
    search: String,
    /// The selected template's name.
    sel: Option<String>,
    draft: Option<Draft>,
    msg: Option<String>,
    /// The template waiting for the answer to Delete.
    ask_delete: Option<String>,
}

impl TplState {}

/// What is wrong with a draft that can't be saved (blank or repeated parameter names), if anything.
fn check_draft(t: &PartType) -> Option<String> {
    if t.name.trim().is_empty() {
        return Some("A template needs a name".into());
    }
    let mut seen: Vec<String> = vec![];
    for p in &t.params {
        let n = p.name.trim().to_ascii_lowercase();
        if n.is_empty() {
            return Some("A parameter needs a name".into());
        }
        if seen.contains(&n) {
            return Some(format!("The parameter '{}' is listed twice", p.name.trim()));
        }
        seen.push(n);
    }
    None
}

/// The name a new parameter gets: "Parameter", "Parameter 2", ... not used in `params`.
fn free_param_name(params: &[ParamDef]) -> String {
    let taken = |n: &str| params.iter().any(|p| p.name.eq_ignore_ascii_case(n));
    if !taken("Parameter") {
        return "Parameter".into();
    }
    (2..).map(|i| format!("Parameter {i}")).find(|n| !taken(n)).unwrap_or_default()
}

/// The parameter renames of a draft: (stored name, new name) for each parameter whose name changed.
fn renames_of(d: &Draft) -> Vec<(String, String)> {
    d.t.params
        .iter()
        .zip(&d.origins)
        .filter_map(|(p, o)| match o {
            Some(o) if *o != p.name => Some((o.clone(), p.name.clone())),
            _ => None,
        })
        .collect()
}

/// Whether the draft differs from the stored template.
fn dirty(d: &Draft) -> bool {
    d.stored.0 != d.t || d.stored.1 != d.description
}

/// The draft of the template `name` of `lib` (its stored values).
fn load_draft(lib: &Library, name: &str) -> Option<Draft> {
    let mut t = part_types::find(&part_types::lib_types(lib), name)?.clone();
    let description = part_types::lib_description(lib, &t.name);
    // The description is kept apart from the template (the draft edits it on its own).
    t.description.clear();
    let origins = t.params.iter().map(|p| Some(p.name.clone())).collect();
    Some(Draft {
        orig: t.name.clone(),
        stored: (t.clone(), description.clone()),
        t,
        description,
        origins,
        sel: None,
    })
}

/// Saves the draft into `lib`: the template is written and its components follow it. Returns the number of
/// components that changed. The draft then holds the saved values.
fn save_draft(lib: &mut Library, d: &mut Draft) -> Result<usize, String> {
    d.t.name = d.t.name.trim().to_string();
    for p in d.t.params.iter_mut() {
        p.name = p.name.trim().to_string();
    }
    if let Some(e) = check_draft(&d.t) {
        return Err(e);
    }
    let renames = renames_of(d);
    let n = part_types::change_template(lib, Some(&d.orig), &d.t, &d.description, &renames)?;
    d.orig = d.t.name.clone();
    d.stored = (d.t.clone(), d.description.clone());
    d.origins = d.t.params.iter().map(|p| Some(p.name.clone())).collect();
    Ok(n)
}

/// Draws the Templates document of `lib` in the central area. Returns true when the library was written (the
/// other documents and the Components panel then read it again).
pub(super) fn templates_view(ui: &mut egui::Ui, st: &mut TplState, lib: &mut Library) -> bool {
    let mut wrote = false;
    // The draft follows the selection: a different template is read from the library.
    let wanted = st.sel.clone();
    if wanted.as_deref() != st.draft.as_ref().map(|d| d.orig.as_str()) {
        st.draft = wanted.as_deref().and_then(|n| load_draft(lib, n));
    }
    let names: Vec<String> = part_types::lib_types(lib).into_iter().map(|t| t.name).collect();
    let has_sel = st.draft.is_some();
    let is_dirty = st.draft.as_ref().is_some_and(dirty);

    // Toolbar.
    let mut act: Option<&str> = None;
    ui.horizontal(|ui| {
        if ui_kit::fit_button(ui, "New", BUTTONS).clicked() {
            act = Some("new");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Duplicate", BUTTONS).clicked() {
            act = Some("dup");
        }
        if ui_kit::fit_button_enabled(ui, has_sel, "Delete", BUTTONS).clicked() {
            act = Some("del");
        }
        if ui_kit::fit_button_enabled(ui, is_dirty, "Save", BUTTONS).clicked() {
            act = Some("save");
        }
        if is_dirty {
            ui.weak("changed, not saved");
        }
    });
    match act {
        Some("new") => {
            let name = free_name(&names, "New template");
            let t = PartType {
                name: name.clone(),
                prefix: String::new(),
                params: vec![],
                description: String::new(),
            };
            match part_types::change_template(lib, None, &t, "", &[]) {
                Ok(_) => {
                    st.sel = Some(name.clone());
                    st.msg = Some(format!("Added '{name}'"));
                    wrote = true;
                }
                Err(e) => st.msg = Some(e),
            }
        }
        Some("dup") => {
            if let Some(d) = st.draft.clone() {
                let name = free_name(&names, &format!("{} copy", d.orig));
                let t = PartType {
                    name: name.clone(),
                    ..d.stored.0.clone()
                };
                match part_types::change_template(lib, None, &t, &format!("Copy of {}", d.orig), &[]) {
                    Ok(_) => {
                        st.sel = Some(name.clone());
                        st.msg = Some(format!("Copied to '{name}'"));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        Some("del") => {
            if let Some(d) = &st.draft {
                st.ask_delete = Some(d.orig.clone());
            }
        }
        Some("save") => {
            if let Some(d) = st.draft.as_mut() {
                match save_draft(lib, d) {
                    Ok(n) => {
                        st.sel = Some(d.orig.clone());
                        st.msg = Some(if n == 0 {
                            "Saved".into()
                        } else {
                            format!("Saved; {n} component(s) followed the change")
                        });
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
        }
        _ => {}
    }

    // The delete question: the components keep their parameters and lose their type.
    if let Some(name) = st.ask_delete.clone() {
        let users = part_types::users(lib, &name);
        let mut answer: Option<bool> = None;
        ui.horizontal(|ui| {
            ui.label(format!(
                "Delete the template '{name}'? {users} component(s) lose their type; their parameters stay."
            ));
            if ui_kit::bordered_button(ui, "Delete", 70.0).clicked() {
                answer = Some(true);
            }
            if ui_kit::bordered_button(ui, "Cancel", 70.0).clicked() {
                answer = Some(false);
            }
        });
        match answer {
            Some(true) => {
                st.ask_delete = None;
                match part_types::delete_template(lib, &name) {
                    Ok(n) => {
                        st.sel = None;
                        st.draft = None;
                        st.msg = Some(format!("Deleted '{name}' ({n} component(s) untyped)"));
                        wrote = true;
                    }
                    Err(e) => st.msg = Some(e),
                }
            }
            Some(false) => st.ask_delete = None,
            None => {}
        }
    }
    ui.add_space(SECTION_GAP);

    // Left: the list. Right: the editor of the selected template.
    let all = part_types::lib_types(lib);
    let searching = !st.search.trim().is_empty();
    let rows: Vec<(String, Vec<String>)> = all
        .iter()
        .filter(|t| {
            let q = st.search.trim().to_ascii_lowercase();
            q.is_empty() || t.name.to_ascii_lowercase().contains(&q) || t.prefix.to_ascii_lowercase().contains(&q)
        })
        .map(|t| {
            (
                t.name.clone(),
                vec![t.name.clone(), t.prefix.clone(), part_types::users(lib, &t.name).to_string()],
            )
        })
        .collect();
    let count = count_text("template", rows.len(), all.len(), searching);
    let msg = st.msg.clone();
    ui.horizontal_top(|ui| {
        let h = ui.available_height().max(240.0);
        ui.allocate_ui_with_layout(vec2(LIST_W, h), Layout::top_down(Align::Min), |ui| {
            ui_kit::search_field(ui, &mut st.search, "Search");
            ui.add_space(8.0);
            const LIST_ID: &str = "templates_list";
            let defs = [
                ColumnDef::new("name", "Name", true, 110.0),
                ColumnDef::new("prefix", "Prefix", true, 52.0),
                ColumnDef::new("used", "Used", true, 44.0),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), LIST_ID, &defs);
            let ids = saved.set.visible_ids(&defs);
            let col_of = |id: &str| ["name", "prefix", "used"].iter().position(|c| *c == id).unwrap_or(0);
            let view = ListOrder::new(ui.ctx(), LIST_ID, &ids, rows.len(), &["name", "prefix", "used"], |i, k| {
                let text = &rows[i].1[col_of(k)];
                match k {
                    "used" => SortVal::Num(text.parse::<f64>().unwrap_or(0.0)),
                    _ => SortVal::Text(text.clone()),
                }
            });
            let mut idx = view.display(st.sel.as_ref().and_then(|s| rows.iter().position(|(n, _)| n == s)));
            let before = idx;
            let mut clicked: Option<usize> = None;
            // The list fills the page down to the count line under it.
            let list_h = (ui.available_height() - FOOT_H - FOOT_GAP).max(120.0);
            let table = view.apply(Table::new(LIST_ID, &[]).height(list_h).columns(&mut saved.set, &defs), &mut clicked);
            table.show(
                ui,
                rows.len(),
                &mut idx,
                &mut |ui, i, k, rect, on| {
                    let row = view.data(i);
                    let color = if on { egui::Color32::WHITE } else { pal::TEXT };
                    cell_text(ui, rect, rows[row].1.get(col_of(&ids[k])).map_or("", String::as_str), color);
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), LIST_ID, clicked);
            saved.end(ui);
            list_footer(ui, msg.as_deref(), &count);
            if idx != before {
                if let Some(i) = idx.map(|i| view.data(i)) {
                    st.sel = Some(rows[i].0.clone());
                    st.msg = None;
                }
            }
        });
        ui.add_space(16.0);
        ui.vertical(|ui| {
            ui.set_max_width((ui.available_width() - 10.0).max(0.0));
            match st.draft.as_mut() {
                Some(d) => editor(ui, d),
                None => {
                    ui.weak("Select a template to edit it, or make a new one. Each library has its own templates; its components choose one in their Type.");
                }
            }
        });
    });
    // The editor's own edits are written by Save; `wrote` covers New, Duplicate, Save and Delete.
    wrote
}

/// Width of the "Required" column of the parameter table: its title and a check box fit in it.
const REQUIRED_W: f32 = 84.0;

/// The editor of one template: name, prefix and description; the parameter buttons; and the parameter table, which
/// takes the rest of the page.
fn editor(ui: &mut egui::Ui, d: &mut Draft) {
    ui_kit::prop_row(ui, "Name", |ui| ui.add(TextEdit::singleline(&mut d.t.name).desired_width(240.0)));
    ui_kit::prop_row(ui, "Prefix", |ui| ui.add(TextEdit::singleline(&mut d.t.prefix).desired_width(80.0)));
    ui_kit::prop_row(ui, "Description", |ui| ui.add(TextEdit::singleline(&mut d.description).desired_width(340.0)));
    ui.add_space(SECTION_GAP);
    param_buttons(ui, d);
    ui.add_space(8.0);
    // The name takes what is left; the others keep the width of their titles (`Col::min_width`) at least.
    // An order table: the Up and Down buttons move the rows, so the rows keep their order (no header sort).
    let defs = [
        ColumnDef::new("name", "Name", true, 200.0),
        ColumnDef::new("unit", "Unit", true, 44.0),
        ColumnDef::new("default", "Default", true, 72.0),
        ColumnDef::new("required", "Required", true, REQUIRED_W).locked(),
    ];
    let mut saved = SavedColumns::load(ui.ctx(), "templates_params", &defs);
    let ids = saved.set.visible_ids(&defs);
    let n = d.t.params.len();
    let mut sel = d.sel.filter(|s| *s < n);
    let params = &mut d.t.params;
    Table::new("templates_params", &[])
        .height(ui.available_height().max(120.0))
        .columns(&mut saved.set, &defs)
        .show(
            ui,
            n,
            &mut sel,
            &mut |ui, row, col, rect, _| {
                let p = &mut params[row];
                match ids[col].as_str() {
                    "name" => {
                        let mut c = cell_ui(ui, rect);
                        c.add(TextEdit::singleline(&mut p.name).frame(false).desired_width(rect.width() - 12.0));
                    }
                    "unit" => {
                        let mut s = p.unit.clone().unwrap_or_default();
                        let mut c = cell_ui(ui, rect);
                        if c.add(TextEdit::singleline(&mut s).frame(false).desired_width(rect.width() - 12.0)).changed() {
                            p.unit = (!s.is_empty()).then_some(s);
                        }
                    }
                    "default" => {
                        let mut s = p.default.clone().unwrap_or_default();
                        let mut c = cell_ui(ui, rect);
                        if c.add(TextEdit::singleline(&mut s).frame(false).desired_width(rect.width() - 12.0)).changed() {
                            p.default = (!s.is_empty()).then_some(s);
                        }
                    }
                    _ => {
                        let mut c = cell_ui(ui, rect);
                        c.checkbox(&mut p.required, "");
                    }
                }
            },
            &mut |_, _| {},
        );
    saved.end(ui);
    d.sel = sel;
}

/// The buttons over the parameter table: Add, Remove, Up and Down (the last three act on the selected row).
fn param_buttons(ui: &mut egui::Ui, d: &mut Draft) {
    let n = d.t.params.len();
    let picked = d.sel.filter(|s| *s < n);
    ui.horizontal(|ui| {
        if ui_kit::bordered_button(ui, "Add", 70.0).clicked() {
            let name = free_param_name(&d.t.params);
            d.t.params.push(ParamDef {
                name,
                unit: None,
                default: None,
                required: false,
            });
            d.origins.push(None);
            d.sel = Some(d.t.params.len() - 1);
        }
        if ui_kit::bordered_button_enabled(ui, picked.is_some(), "Remove", 70.0).clicked() {
            if let Some(s) = picked {
                d.t.params.remove(s);
                d.origins.remove(s);
                d.sel = None;
            }
        }
        if ui_kit::bordered_button_enabled(ui, picked.is_some_and(|s| s > 0), "Up", 60.0).clicked() {
            if let Some(s) = picked {
                d.t.params.swap(s, s - 1);
                d.origins.swap(s, s - 1);
                d.sel = Some(s - 1);
            }
        }
        if ui_kit::bordered_button_enabled(ui, picked.is_some_and(|s| s + 1 < n), "Down", 60.0).clicked() {
            if let Some(s) = picked {
                d.t.params.swap(s, s + 1);
                d.origins.swap(s, s + 1);
                d.sel = Some(s + 1);
            }
        }
    });
}

#[cfg(test)]
mod layout_tests {
    use crate::ui_kit::table::{column_widths, Col};

    /// Columns of the parameter table as the editor builds them (same widths, `REQUIRED_W` kept in step).
    fn param_cols() -> [Col; 4] {
        [
            Col::new("Name", 0.0).min(90.0),
            Col::sized("Unit", 44.0),
            Col::sized("Default", 72.0),
            Col::fixed("Required", super::REQUIRED_W),
        ]
    }

    #[test]
    fn the_required_column_keeps_its_title_in_a_narrow_pane() {
        // A pane of about 310 px (the editor beside the list): every title fits its column.
        let w = column_widths(&param_cols(), &[], 310.0);
        assert_eq!(w[3], super::REQUIRED_W);
        // Title width estimate of `Col::min_width` (7.2 px a character plus the margins).
        for (i, title) in ["Name", "Unit", "Default"].iter().enumerate() {
            let need = title.len() as f32 * 7.2 + 24.0;
            assert!(w[i] + 0.01 >= need, "{title}: {} < {need}", w[i]);
        }
        assert!(w.iter().sum::<f32>() <= 310.0 + 0.5, "{w:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(n: &str) -> ParamDef {
        ParamDef {
            name: n.into(),
            unit: None,
            default: None,
            required: false,
        }
    }

    #[test]
    fn a_new_parameter_gets_a_free_name() {
        assert_eq!(free_param_name(&[]), "Parameter");
        assert_eq!(free_param_name(&[p("Parameter")]), "Parameter 2");
    }

    #[test]
    fn a_draft_with_blank_or_repeated_names_is_refused() {
        let mut t = PartType {
            name: "X".into(),
            prefix: "X".into(),
            params: vec![p("A"), p("b")],
            description: String::new(),
        };
        assert_eq!(check_draft(&t), None);
        t.params.push(p(" B "));
        assert!(check_draft(&t).unwrap().contains("twice"));
        t.params.pop();
        t.params.push(p("  "));
        assert!(check_draft(&t).unwrap().contains("needs a name"));
        t.params.pop();
        t.name = " ".into();
        assert!(check_draft(&t).unwrap().contains("needs a name"));
    }

    #[test]
    fn renames_pair_each_stored_name_with_its_new_one() {
        let t = PartType {
            name: "X".into(),
            prefix: "X".into(),
            params: vec![p("Ohms"), p("New one"), p("Kept")],
            description: String::new(),
        };
        let d = Draft {
            orig: "X".into(),
            stored: (t.clone(), String::new()),
            t,
            description: String::new(),
            origins: vec![Some("Resistance".into()), None, Some("Kept".into())],
            sel: None,
        };
        assert_eq!(
            renames_of(&d),
            vec![("Resistance".to_string(), "Ohms".to_string())],
            "an added parameter has no origin, so it is no rename"
        );
        assert!(!dirty(&d));
    }

    #[test]
    fn a_template_is_dirty_when_its_text_or_parameters_differ() {
        let t = PartType {
            name: "X".into(),
            prefix: "X".into(),
            params: vec![p("A")],
            description: String::new(),
        };
        let mut d = Draft {
            orig: "X".into(),
            stored: (t.clone(), "d".into()),
            t,
            description: "d".into(),
            origins: vec![Some("A".into())],
            sel: None,
        };
        assert!(!dirty(&d));
        d.description = "e".into();
        assert!(dirty(&d));
    }
}
