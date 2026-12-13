//! Central view of the project library document: three lists (components, symbols,
//! footprints) with a search field, the details of the selected entry, and the buttons Copy to general
//! library, Remove, Remove unused and Make Project Library. Each button is one edit through
//! `project::projlib_ops` (one undo step); the view returns true when the document changed.
//! Also the placement helpers the Place dialogs and PlaceLib use (the project's lookup chain).

use super::*;
use crate::library::LibComponent;
use crate::model::ProjectLibrary;
use crate::project::lookup;
use crate::project::projlib_ops::{self, LibKind};
use crate::ui_kit;

const KINDS: [(&str, LibKind); 3] = [
    ("Components", LibKind::Component),
    ("Symbols", LibKind::Symbol),
    ("Footprints", LibKind::Footprint),
];

/// Per-document view state (kept in egui's temporary memory): the open list, the search text, the selection.
#[derive(Clone, Default)]
struct ViewState {
    kind: usize,
    search: String,
    sel: String,
}

/// Names of one kind of entry matching the search text (name or description, case-insensitive).
fn matching(plib: &ProjectLibrary, kind: LibKind, q: &str) -> Vec<(String, String)> {
    let q = q.trim().to_ascii_lowercase();
    let hit = |name: &str, desc: &str| q.is_empty() || name.to_ascii_lowercase().contains(&q) || desc.to_ascii_lowercase().contains(&q);
    match kind {
        LibKind::Component => plib
            .components
            .iter()
            .filter(|c| hit(&c.name, &c.description))
            .map(|c| (c.name.clone(), c.description.clone()))
            .collect(),
        LibKind::Symbol => plib
            .symbols
            .iter()
            .filter(|s| hit(&s.name, &s.description))
            .map(|s| (s.name.clone(), s.description.clone()))
            .collect(),
        LibKind::Footprint => plib
            .footprints
            .iter()
            .filter(|f| hit(&f.name, &f.description))
            .map(|f| (f.name.clone(), f.description.clone()))
            .collect(),
    }
}

impl WorkbenchApp {
    /// The project library of the project of the active document (`None` when there is none).
    pub(super) fn active_plib(&self) -> Option<&ProjectLibrary> {
        self.active.and_then(|id| lookup::plib_of_doc(&self.ws, id))
    }

    /// The components the Place Part / Place Component dialogs offer and PlaceLib indexes: the active
    /// project's library first, then the general library.
    pub(super) fn placeable_components(&self) -> Vec<LibComponent> {
        projlib_ops::chain_components(self.active_plib(), &self.lib)
    }

    /// Undo (`undo` true) or redo of the active document when it is a project library. Returns false when
    /// the active document is not one, so the caller uses the schematic or board history.
    pub(super) fn projlib_step(&mut self, undo: bool) -> bool {
        let Some(id) = self.active else { return false };
        if !matches!(find_doc(&self.ws, id), Some(Document { kind: DocKind::Library(_), .. })) {
            return false;
        }
        let hist = self.projlib_hist.entry(id).or_default();
        let mut changed = false;
        if let Some(Document {
            kind: DocKind::Library(lib), ..
        }) = find_doc_mut(&mut self.ws, id)
        {
            changed = if undo { projlib_ops::undo(lib, hist) } else { projlib_ops::redo(lib, hist) };
        }
        if changed {
            self.state(id).modified = true;
            self.status = if undo { "Undo".into() } else { "Redo".into() };
        }
        true
    }

    /// Draws the project library document `id` in the central area; returns true when it changed.
    pub(super) fn view_library(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let _ = acts;
        let Some(pi) = project_of(&self.ws, id) else { return false };
        let Some(Document {
            kind: DocKind::Library(plib), ..
        }) = find_doc(&self.ws, id)
        else {
            ui.label("Not a project library");
            return false;
        };
        let plib: ProjectLibrary = (**plib).clone();
        let key = egui::Id::new(("projlib_view", id));
        let mut st: ViewState = ui.data(|d| d.get_temp(key)).unwrap_or_default();
        let mut changed = false;
        // Edit requested by a button this frame: applied after the drawing, so the lists stay consistent.
        let mut request: Option<(&'static str, LibKind)> = None;

        ui.horizontal(|ui| {
            let name = find_doc(&self.ws, id).map(|d| d.name.clone()).unwrap_or_default();
            ui.label(ui_kit::bold_text(name));
            ui.label(format!(
                "{} components, {} symbols, {} footprints",
                plib.components.len(),
                plib.symbols.len(),
                plib.footprints.len()
            ));
        });
        ui_kit::search_field(ui, &mut st.search, "Search the project library");
        ui.add_space(4.0);

        let q = st.search.clone();
        let mut clicked: Option<(usize, String)> = None;
        ui.columns(3, |cols| {
            for (k, col) in cols.iter_mut().enumerate() {
                let (title, kind) = KINDS[k];
                let items = matching(&plib, kind, &q);
                col.label(ui_kit::bold_text(format!("{title} ({})", items.len())));
                egui::ScrollArea::vertical()
                    .id_salt(("projlib_list", id, k))
                    .max_height(170.0)
                    .auto_shrink([false, false])
                    .show(col, |ui| {
                        for (name, desc) in &items {
                            let on = st.kind == k && st.sel == *name;
                            let r = ui.selectable_label(on, name).on_hover_text(desc);
                            if r.clicked() {
                                clicked = Some((k, name.clone()));
                            }
                        }
                    });
            }
        });
        if let Some((k, name)) = clicked {
            st.kind = k;
            st.sel = name;
        }

        ui.separator();
        let kind = KINDS[st.kind.min(2)].1;
        let has_sel = !st.sel.is_empty();
        if has_sel {
            details(ui, &plib, kind, &st.sel);
        } else {
            ui.label("Select an entry to see its details.");
        }
        ui.add_space(6.0);
        let lg = ["Edit...", "Copy to general library", "Remove", "Remove unused", "Make Project Library"];
        ui.horizontal_wrapped(|ui| {
            if crate::ui_kit::fit_button_enabled(ui, has_sel && kind == LibKind::Component, "Edit...", &lg).clicked() {
                request = Some(("edit", kind));
            }
            if crate::ui_kit::fit_button_enabled(ui, has_sel, "Copy to general library", &lg).clicked() {
                request = Some(("copy_general", kind));
            }
            if crate::ui_kit::fit_button_enabled(ui, has_sel, "Remove", &lg).clicked() {
                request = Some(("remove", kind));
            }
            if crate::ui_kit::fit_button(ui, "Remove unused", &lg).clicked() {
                request = Some(("remove_unused", kind));
            }
            if crate::ui_kit::fit_button(ui, "Make Project Library", &lg).clicked() {
                request = Some(("make", kind));
            }
        });

        // Edit opens the component editor window (not a change to this document).
        if let Some(("edit", _)) = request {
            let name = st.sel.clone();
            self.open_project_editor(id, &name);
            request = None;
        }
        if let Some((what, kind)) = request {
            let name = st.sel.clone();
            let result: Result<String, String> = match what {
                "copy_general" => {
                    projlib_ops::copy_to_general(&self.ws, pi, &mut self.lib, kind, &name).map(|_| format!("Copied {name} to the general library"))
                }
                "remove" => {
                    let hist = self.projlib_hist.entry(id).or_default();
                    projlib_ops::remove(&mut self.ws, pi, hist, kind, &name).map(|_| format!("Removed {name} from the project library"))
                }
                "remove_unused" => {
                    let hist = self.projlib_hist.entry(id).or_default();
                    projlib_ops::remove_unused(&mut self.ws, pi, hist).map(|n| format!("Removed {n} unused entries"))
                }
                _ => {
                    let hist = self.projlib_hist.entry(id).or_default();
                    projlib_ops::make(&mut self.ws, pi, &self.lib, hist).map(|(_, c)| {
                        format!(
                            "Project library: added {} components, {} symbols, {} footprints ({} already there)",
                            c.components, c.symbols, c.footprints, c.kept
                        )
                    })
                }
            };
            if what == "make" && result.is_ok() {
                self.localize_projlib_models(pi);
            }
            match result {
                Ok(msg) => {
                    if what == "remove" {
                        st.sel.clear();
                    }
                    self.status = msg;
                    changed = true;
                }
                Err(e) => self.status = e,
            }
        }
        ui.data_mut(|d| d.insert_temp(key, st));
        changed
    }
}

/// Details of one entry: parameters and counts for a component, pins for a symbol, pads for a footprint.
fn details(ui: &mut egui::Ui, plib: &ProjectLibrary, kind: LibKind, name: &str) {
    match kind {
        LibKind::Component => {
            let Some(c) = plib.components.iter().find(|c| c.name == name) else { return };
            ui_kit::prop_row(ui, "Name", |ui| ui.label(&c.name));
            ui_kit::prop_row(ui, "Description", |ui| ui.label(&c.description));
            ui_kit::prop_row(ui, "Symbol", |ui| ui.label(c.symbol.as_deref().unwrap_or("none (board part)")));
            ui_kit::prop_row(ui, "Footprints", |ui| {
                ui.label(if c.footprints.is_empty() {
                    "none".to_string()
                } else {
                    c.footprints.join(", ")
                })
            });
            ui_kit::prop_row(ui, "Value", |ui| ui.label(&c.value));
            ui_kit::prop_row(ui, "Pin map", |ui| ui.label(format!("{} entries", c.pin_map.len())));
            ui.label(ui_kit::bold_text("Parameters"));
            use crate::ui_kit::table::{cell_text, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
            let id = format!("projlib_params_{name}");
            let defs = [ColumnDef::new("name", "Name", true, 110.0), ColumnDef::new("value", "Value", true, 100.0)];
            // The arrangement is shared by every one of these tables (one saved entry).
            let mut saved = SavedColumns::load(ui.ctx(), "projlib_params", &defs);
            let ids = saved.set.visible_ids(&defs);
            let view = ListOrder::new(ui.ctx(), &id, &ids, c.params.len(), &["name", "value"], |n, k| {
                let (key, v) = &c.params[n];
                SortVal::Text(if k == "name" { key.clone() } else { v.clone() })
            });
            let mut none = None;
            let mut clicked: Option<usize> = None;
            let table = view.apply(Table::new(&id, &[]).not_selectable().columns(&mut saved.set, &defs), &mut clicked);
            table.show(
                ui,
                c.params.len(),
                &mut none,
                &mut |ui, n, k, rect, _| {
                    let (key, v) = &c.params[view.data(n)];
                    cell_text(ui, rect, if ids[k] == "name" { key } else { v }, crate::ui_kit::pal::TEXT);
                },
                &mut |_, _| {},
            );
            view.finish(ui.ctx(), &id, clicked);
            saved.end(ui);
        }
        LibKind::Symbol => {
            let Some(s) = plib.symbols.iter().find(|s| s.name == name) else { return };
            ui_kit::prop_row(ui, "Name", |ui| ui.label(&s.name));
            ui_kit::prop_row(ui, "Description", |ui| ui.label(&s.description));
            ui_kit::prop_row(ui, "Pins", |ui| ui.label(format!("{}", s.pins.len())));
            ui_kit::prop_row(ui, "Parts", |ui| ui.label(format!("{}", s.parts)));
            ui_kit::prop_row(ui, "Prefix", |ui| ui.label(&s.prefix));
        }
        LibKind::Footprint => {
            let Some(f) = plib.footprints.iter().find(|f| f.name == name) else { return };
            ui_kit::prop_row(ui, "Name", |ui| ui.label(&f.name));
            ui_kit::prop_row(ui, "Description", |ui| ui.label(&f.description));
            ui_kit::prop_row(ui, "Pads", |ui| ui.label(format!("{}", f.pads.len())));
            ui_kit::prop_row(ui, "Holes (NPTH)", |ui| ui.label(format!("{}", f.npth.len())));
            ui_kit::prop_row(ui, "3D bodies", |ui| ui.label(format!("{}", f.bodies.len())));
            if f.courtyard_estimated {
                ui.label(egui::RichText::new("Courtyard estimated on import (not checked by DRC)").color(ui_kit::pal::WEAK));
            }
        }
    }
}
