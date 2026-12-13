//! Component editor. One window edits a library component, whether it sits in the local
//! library or in the project library (Edit... in the Components panel or in the project library view).
//! The sections follow the reference component document (screenshot 100423): Component (name, description,
//! type, advanced settings), Parameters (a name/value table), Models (the symbol and the footprints, with
//! previews) and Pin mapping (symbol pins to pads). Undo and redo cover the edits made in this window;
//! Save writes the component back to its library, Cancel drops them.

use super::dialogs::DlgWin;
use super::*;
use crate::lib_edit;
use crate::library::{LibComponent, LIB_SYMBOLS};
use crate::model::{FootprintDef, ProjectLibrary, SymbolDef, FOOTPRINT_NAMES};
use crate::project::{lookup, projlib_ops};
use crate::ui_kit;
use egui::Painter;

/// Component types offered by the Type drop-down (the value of the "Component Type" parameter).
pub(super) const TYPES: [&str; 9] = ["Resistor", "Capacitor", "Inductor", "Diode", "LED", "IC", "Connector", "Switch", "Mechanical"];
/// Undo steps kept in one editor window.
const UNDO_LIMIT: usize = 200;

/// Which library the edited component belongs to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum CompTarget {
    /// The local library: the index of the component (None = a new component).
    Local(Option<usize>),
    /// The project library of project `pi`, held by document `doc`: the component called `name`.
    Project { pi: usize, doc: u64, name: String },
}

/// State of one component editor window.
pub(super) struct CompEdit {
    pub target: CompTarget,
    pub draft: LibComponent,
    undo: Vec<LibComponent>,
    redo: Vec<LibComponent>,
    param_sel: Option<usize>,
    new_key: String,
    new_val: String,
    pub error: Option<String>,
}

impl CompEdit {
    fn new(target: CompTarget, draft: LibComponent) -> Self {
        CompEdit {
            target,
            draft,
            undo: vec![],
            redo: vec![],
            param_sel: None,
            new_key: String::new(),
            new_val: String::new(),
            error: None,
        }
    }
}

/// A change to the footprint list requested by a button, applied after the drawing.
enum FpAction {
    Default(usize),
    Remove(usize),
    Add(String),
}

/// Draws a dark box with `text` in the middle (missing definitions, empty footprints).
pub(super) fn paint_none(p: &Painter, r: Rect, text: &str) {
    p.rect_filled(r, 2.0, Color32::from_gray(0x3a));
    p.text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(12.0), pal::WEAK);
}

/// The previews of library parts are the canvases' own drawings (`sheet::preview`, `pcb::fp_preview`).
pub(super) use crate::pcb::fp_preview::paint_footprint;
pub(super) use crate::sheet::preview::{paint_symbol, paint_symbol_part};

/// Draws a labelled preview box of `w` x `h` and runs `paint` in it.
fn preview(ui: &mut egui::Ui, w: f32, h: f32, paint: impl FnOnce(&Painter, Rect)) {
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    paint(&ui.painter_at(r), r);
}

impl WorkbenchApp {
    /// Opens the editor on a component of the local library (`at` None = a new component).
    pub(super) fn open_local_editor(&mut self, at: Option<usize>, draft: LibComponent) {
        self.dialog = Some(Dialog::CompEdit(Box::new(CompEdit::new(CompTarget::Local(at), draft))));
    }

    /// Opens the editor on the project library component `name` of the project of document `doc`.
    pub(super) fn open_project_editor(&mut self, doc: u64, name: &str) {
        let Some(pi) = project_of(&self.ws, doc) else { return };
        let found = lookup::plib_of_doc(&self.ws, doc).and_then(|p| p.components.iter().find(|c| c.name == name).cloned());
        match found {
            Some(c) => {
                self.dialog = Some(Dialog::CompEdit(Box::new(CompEdit::new(
                    CompTarget::Project {
                        pi,
                        doc,
                        name: name.to_string(),
                    },
                    c,
                ))))
            }
            None => self.status = format!("The project library has no component called {name}"),
        }
    }

    /// The project library the target belongs to (None for the local library).
    fn plib_of(&self, target: &CompTarget) -> Option<&ProjectLibrary> {
        match target {
            CompTarget::Project { doc, .. } => lookup::plib_of_doc(&self.ws, *doc),
            CompTarget::Local(_) => None,
        }
    }

    /// The symbol called `name` as the target sees it: project definitions first, then the general library.
    fn symbol_of(&self, target: &CompTarget, name: &str) -> Option<SymbolDef> {
        self.plib_of(target)
            .and_then(|p| p.symbols.iter().find(|s| s.name == name).cloned())
            .or_else(|| self.lib.symbol(name))
    }

    /// The footprint called `name` as the target sees it: project definitions first, then the general library.
    fn footprint_of(&self, target: &CompTarget, name: &str) -> Option<FootprintDef> {
        self.plib_of(target)
            .and_then(|p| p.footprints.iter().find(|f| f.name == name).cloned())
            .or_else(|| self.lib.footprint(name))
    }

    /// Symbol names the Symbol drop-down offers: the library symbols, then the saved definitions.
    fn symbol_choices(&self, target: &CompTarget) -> Vec<String> {
        let mut out: Vec<String> = LIB_SYMBOLS.iter().map(|s| s.to_string()).collect();
        let saved = self
            .plib_of(target)
            .map(|p| p.symbols.iter().map(|s| s.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        for n in saved.into_iter().chain(self.lib.symbols.iter().map(|s| s.name.clone())) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    /// Footprint names the Add Footprint menu offers: the built-in ones, then the saved definitions.
    fn footprint_choices(&self, target: &CompTarget) -> Vec<String> {
        let mut out: Vec<String> = FOOTPRINT_NAMES.iter().map(|s| s.to_string()).collect();
        let saved = self
            .plib_of(target)
            .map(|p| p.footprints.iter().map(|f| f.name.clone()).collect::<Vec<_>>())
            .unwrap_or_default();
        for n in saved.into_iter().chain(self.lib.footprints.iter().map(|f| f.name.clone())) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    fn target_label(&self, target: &CompTarget) -> String {
        match target {
            CompTarget::Local(_) => format!("Local library: {}", self.lib.file().display()),
            CompTarget::Project { pi, .. } => format!("Project library of {}", self.ws.projects.get(*pi).map_or("?", |p| p.name.as_str())),
        }
    }

    /// Draws the component editor window; returns false when it closes.
    pub(super) fn comp_edit_dialog(&mut self, ctx: &egui::Context, st: &mut CompEdit) -> bool {
        let mut keep = true;
        let mut save = false;
        let (mut undo_req, mut redo_req) = (false, false);
        let before = st.draft.clone();
        let shot = self.shot_path.is_some();
        let title = if st.target == CompTarget::Local(None) {
            "Create Component"
        } else {
            "Component Editor"
        };
        DlgWin::new(title, shot).size([1080.0, 760.0]).min_size([760.0, 520.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if crate::ui_kit::fit_button_enabled(ui, !st.undo.is_empty(), "Undo", &["Undo"]).clicked() {
                    undo_req = true;
                }
                if crate::ui_kit::fit_button_enabled(ui, !st.redo.is_empty(), "Redo", &["Redo"]).clicked() {
                    redo_req = true;
                }
                ui.separator();
                ui.weak(self.target_label(&st.target));
            });
            ui.separator();
            // The two columns scroll as a whole, so the buttons below always stay on screen.
            let body_h = (ui.available_height() - 60.0).max(200.0);
            egui::ScrollArea::vertical()
                .id_salt("comp_body")
                .max_height(body_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(390.0);
                            self.comp_properties(ui, st);
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width());
                            self.comp_models(ui, st);
                        });
                    });
                });
            ui.separator();
            if let Some(e) = st.error.as_ref() {
                ui.colored_label(Color32::from_rgb(0xf0, 0x70, 0x60), e);
            }
            match ui_kit::dialog_labels(ui, &["Save to Library", "Cancel"]) {
                Some(0) => save = true,
                Some(1) => keep = false,
                _ => {}
            }
        });
        // Undo and redo swap whole drafts; any other change in this frame is one undo step.
        if undo_req {
            if let Some(prev) = st.undo.pop() {
                st.redo.push(std::mem::replace(&mut st.draft, prev));
            }
        } else if redo_req {
            if let Some(next) = st.redo.pop() {
                st.undo.push(std::mem::replace(&mut st.draft, next));
            }
        } else if st.draft != before {
            st.undo.push(before);
            if st.undo.len() > UNDO_LIMIT {
                st.undo.remove(0);
            }
            st.redo.clear();
        }
        if save {
            match self.comp_save(st) {
                Ok(msg) => {
                    self.status = msg;
                    keep = false;
                }
                Err(e) => st.error = Some(e),
            }
        }
        keep
    }

    /// Writes the draft back to its library. Local: the general library file. Project: one undo step of the
    /// project library document.
    fn comp_save(&mut self, st: &mut CompEdit) -> Result<String, String> {
        let draft = st.draft.clone();
        let shown = draft.name.trim().to_string();
        match st.target.clone() {
            CompTarget::Local(at) => {
                let i = self.lib.upsert(draft, at)?;
                self.lib_sel = i;
                self.lib_type.clear();
                Ok(format!("Saved {shown} to the local library"))
            }
            CompTarget::Project { pi, doc, name } => {
                let hist = self.projlib_hist.entry(doc).or_default();
                projlib_ops::edit(&mut self.ws, pi, hist, |pl| lib_edit::replace_component(&mut pl.components, Some(&name), draft))?;
                self.state(doc).modified = true;
                self.mark_project_modified(pi);
                Ok(format!("Saved {shown} to the project library"))
            }
        }
    }

    /// Left column: Component (name, description, type, advanced settings) and Parameters.
    fn comp_properties(&self, ui: &mut egui::Ui, st: &mut CompEdit) {
        ui.label(ui_kit::bold_text("Component"));
        egui::Grid::new("comp_props")
            .num_columns(2)
            .min_col_width(110.0)
            .spacing(vec2(12.0, 6.0))
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut st.draft.name).desired_width(250.0));
                ui.end_row();
                ui.label("Description");
                ui.add(egui::TextEdit::multiline(&mut st.draft.description).desired_rows(2).desired_width(250.0));
                ui.end_row();
                ui.label("Type");
                let current = lib_edit::component_type(&st.draft);
                crate::ui_kit::combo(
                    ui,
                    "comp_type",
                    if current.is_empty() { "None" } else { current.as_str() },
                    crate::ui_kit::ComboW::Medium,
                    |ui| {
                        for ty in TYPES {
                            if ui.selectable_label(current == ty, ty).clicked() {
                                lib_edit::set_component_type(&mut st.draft, ty);
                            }
                        }
                    },
                );
                ui.end_row();
            });
        // Reconstructed: the reference's Advanced Settings is collapsed; the fields are the component's own flags.
        egui::CollapsingHeader::new("Advanced Settings").default_open(false).show(ui, |ui| {
            egui::Grid::new("comp_adv")
                .num_columns(2)
                .min_col_width(110.0)
                .spacing(vec2(12.0, 6.0))
                .show(ui, |ui| {
                    ui.label("Value / Comment");
                    ui.add(egui::TextEdit::singleline(&mut st.draft.value).desired_width(230.0));
                    ui.end_row();
                });
            ui.checkbox(&mut st.draft.net_tie, "Net-tie: its pins may sit on different nets");
            ui.checkbox(&mut st.draft.gate_swap, "Identical gates may exchange their pins");
        });
        ui.add_space(8.0);
        ui.label(ui_kit::bold_text("Parameters"));
        {
            use crate::ui_kit::table::{cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            const PARAM_TABLE: &str = "comp_param_table";
            let defs = [ColumnDef::new("name", "Name", true, 120.0), ColumnDef::new("value", "Value", true, 150.0)];
            let mut saved = SavedColumns::load(ui.ctx(), PARAM_TABLE, &defs);
            let ids = saved.set.visible_ids(&defs);
            let n = st.draft.params.len();
            let view = ListOrder::new(ui.ctx(), PARAM_TABLE, &ids, n, &["name", "value"], |i, c| {
                let (key, val) = &st.draft.params[i];
                SortVal::Text(if c == "name" { key.clone() } else { val.clone() })
            });
            let mut sel = view.display(st.param_sel.filter(|i| *i < n));
            let mut clicked: Option<usize> = None;
            let params = &mut st.draft.params;
            let table = view.apply(Table::new(PARAM_TABLE, &[]).max_body(210.0).columns(&mut saved.set, &defs), &mut clicked);
            table.show(
                ui,
                n,
                &mut sel,
                &mut |ui, i, k, rect, on| {
                    let (key, val) = &mut params[view.data(i)];
                    if ids[k] == "name" {
                        cell_text(ui, rect, key, if on { Color32::WHITE } else { pal::TEXT });
                    } else {
                        let mut cu = cell_ui(ui, rect);
                        let w = cu.available_width() - 4.0;
                        cu.add(egui::TextEdit::singleline(val).desired_width(w));
                    }
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), PARAM_TABLE, clicked);
            saved.end(ui);
            st.param_sel = sel.map(|s| view.data(s));
        }
        let mut remove = false;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.new_key).hint_text("Name").desired_width(120.0));
            ui.add(egui::TextEdit::singleline(&mut st.new_val).hint_text("Value").desired_width(110.0));
            if crate::ui_kit::fit_button(ui, "Add", &["Add"]).clicked() && !st.new_key.trim().is_empty() {
                let (k, v) = (st.new_key.trim().to_string(), st.new_val.trim().to_string());
                lib_edit::set_param(&mut st.draft, &k, &v);
                st.new_key.clear();
                st.new_val.clear();
            }
            if crate::ui_kit::fit_button_enabled(ui, st.param_sel.is_some(), "Remove", &["Remove"]).clicked() {
                remove = true;
            }
        });
        if remove {
            if let Some(i) = st.param_sel.take() {
                if i < st.draft.params.len() {
                    st.draft.params.remove(i);
                }
            }
        }
    }

    /// Right column: Models (symbol and footprints with previews) and Pin mapping.
    fn comp_models(&self, ui: &mut egui::Ui, st: &mut CompEdit) {
        ui.label(ui_kit::bold_text("Models"));
        let target = st.target.clone();
        // Symbol tile: the drop-down chooses it, the preview shows it.
        ui.horizontal(|ui| {
            ui.label(ui_kit::bold_text("Symbol"));
            let label = st.draft.symbol.clone().unwrap_or_else(|| "None (board only)".into());
            crate::ui_kit::combo(ui, "comp_sym", label, crate::ui_kit::ComboW::Medium, |ui| {
                if ui.selectable_label(st.draft.symbol.is_none(), "None (board only)").clicked() {
                    st.draft.symbol = None;
                }
                for name in self.symbol_choices(&target) {
                    let on = st.draft.symbol.as_deref() == Some(name.as_str());
                    if ui.selectable_label(on, &name).clicked() {
                        st.draft.symbol = Some(name);
                    }
                }
            });
        });
        let sym = st.draft.symbol.clone().and_then(|s| self.symbol_of(&target, &s));
        preview(ui, 300.0, 150.0, |p, r| match &sym {
            Some(def) => paint_symbol(p, r, def),
            None => paint_none(
                p,
                r,
                if st.draft.symbol.is_none() {
                    "Board part: no symbol"
                } else {
                    "Symbol not found"
                },
            ),
        });
        ui.add_space(8.0);
        // Footprint tiles, the default first.
        let mut act: Option<FpAction> = None;
        ui.label(ui_kit::bold_text("Footprints"));
        let fps = st.draft.footprints.clone();
        ui.horizontal_wrapped(|ui| {
            for (i, name) in fps.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(name.as_str());
                        if i == 0 {
                            ui.weak("default");
                        }
                        ui.menu_button("≡", |ui| {
                            if i > 0 && crate::ui_kit::fit_button(ui, "Make default", &["Make default"]).clicked() {
                                act = Some(FpAction::Default(i));
                                ui.close_menu();
                            }
                            if crate::ui_kit::fit_button(ui, "Remove from component", &["Remove from component"]).clicked() {
                                act = Some(FpAction::Remove(i));
                                ui.close_menu();
                            }
                        });
                    });
                    let def = self.footprint_of(&target, name);
                    preview(ui, 240.0, 150.0, |p, r| match &def {
                        Some(d) => paint_footprint(p, r, d),
                        None => paint_none(p, r, "Footprint not found"),
                    });
                });
            }
        });
        let missing: Vec<String> = self.footprint_choices(&target).into_iter().filter(|n| !fps.contains(n)).collect();
        ui.menu_button("Add Footprint ▾", |ui| {
            for name in &missing {
                if ui.button(name).clicked() {
                    act = Some(FpAction::Add(name.clone()));
                    ui.close_menu();
                }
            }
        });
        match act {
            Some(FpAction::Default(i)) => {
                let _ = lib_edit::make_default_footprint(&mut st.draft, i);
            }
            Some(FpAction::Remove(i)) => {
                let _ = lib_edit::remove_footprint(&mut st.draft, i);
            }
            Some(FpAction::Add(name)) => {
                lib_edit::add_footprint(&mut st.draft, &name);
            }
            None => {}
        }
        ui.add_space(8.0);
        self.comp_pin_map(ui, st, sym.as_ref());
    }

    /// Pin mapping: each symbol pin and the pad it goes to (the first footprint's pads).
    fn comp_pin_map(&self, ui: &mut egui::Ui, st: &mut CompEdit, sym: Option<&SymbolDef>) {
        ui.label(ui_kit::bold_text("Pin mapping"));
        let fp = st.draft.footprints.first().and_then(|f| self.footprint_of(&st.target, f));
        let (Some(sym), Some(fp)) = (sym, fp) else {
            ui.weak("Choose a symbol and a footprint to map its pins to pads.");
            return;
        };
        if crate::ui_kit::fit_button(ui, "Auto map by number", &["Auto map by number"]).clicked() {
            st.draft.pin_map = lib_edit::auto_pin_map(sym, &fp);
        }
        {
            use crate::ui_kit::table::{cell_combo, cell_text, cell_ui, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            const PIN_TABLE: &str = "comp_pin_table";
            let defs = [
                ColumnDef::new("pin", "Pin", true, 50.0),
                ColumnDef::new("name", "Name", true, 100.0),
                ColumnDef::new("pad", "Pad", true, 100.0),
            ];
            let mut saved = SavedColumns::load(ui.ctx(), PIN_TABLE, &defs);
            let ids = saved.set.visible_ids(&defs);
            // The pins in the sort's order (a header click sorts by Pin, Name or Pad).
            let view = ListOrder::new(ui.ctx(), PIN_TABLE, &ids, sym.pins.len(), &["pin", "name", "pad"], |i, c| {
                let pin = &sym.pins[i];
                SortVal::Text(match c {
                    "pin" => pin.number.clone(),
                    "name" => pin.name.clone(),
                    _ => lib_edit::mapped_pad(&st.draft, &pin.number).unwrap_or("").to_string(),
                })
            });
            let mut none = None;
            let mut clicked: Option<usize> = None;
            let table = view.apply(
                Table::new(PIN_TABLE, &[]).not_selectable().max_body(150.0).columns(&mut saved.set, &defs),
                &mut clicked,
            );
            table.show(
                ui,
                sym.pins.len(),
                &mut none,
                &mut |ui, n, k, rect, _| {
                    let pin = &sym.pins[view.data(n)];
                    match ids[k].as_str() {
                        "pin" => cell_text(ui, rect, &pin.number, pal::TEXT),
                        "name" => cell_text(ui, rect, &pin.name, pal::TEXT),
                        _ => {
                            let cur = lib_edit::mapped_pad(&st.draft, &pin.number).unwrap_or("").to_string();
                            let mut pick = cur.clone();
                            let mut cu = cell_ui(ui, rect);
                            cell_combo(
                                &mut cu,
                                ("comp_pin_pad", pin.number.clone()),
                                if cur.is_empty() { "-" } else { cur.as_str() },
                                |ui| {
                                    ui.selectable_value(&mut pick, String::new(), "-");
                                    for pad in &fp.pads {
                                        ui.selectable_value(&mut pick, pad.number.clone(), pad.number.as_str());
                                    }
                                },
                            );
                            if pick != cur {
                                lib_edit::set_mapped_pad(&mut st.draft, &pin.number, &pick);
                            }
                        }
                    }
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), PIN_TABLE, clicked);
            saved.end(ui);
        }
    }
}
