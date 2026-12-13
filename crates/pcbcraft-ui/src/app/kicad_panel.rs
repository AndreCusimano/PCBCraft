//! The Components panel's KiCad source: the libraries of the person's KiCad tables (or the
//! installed KiCad) with item lists and a search. Placing an item imports it into the PCBCraft library
//! (`interop::kicad::libsource::import_*`) and then runs the normal Place action, so it goes through the
//! same lookup chain, undo and MCP as any library component. The MCP tools share the catalogue here.

use super::*;
use crate::interop::kicad::libsource::{self, KicadHit, KicadLibs, LibKind};
use crate::interop::kicad::libtable::LibEntry;
use crate::ui_kit;
use std::path::Path;

/// Kinds in the panel's drop-down, in order.
const KINDS: [(&str, LibKind); 2] = [("Symbols", LibKind::Symbols), ("Footprints", LibKind::Footprints)];
/// Most search results the panel keeps.
const SEARCH_LIMIT: usize = 300;

/// State of the KiCad source: whether the panel shows it, the catalogue (built on first use) and the selection.
#[derive(Default)]
pub(super) struct KicadPanel {
    /// The Components panel shows KiCad instead of the PCBCraft library.
    pub(super) active: bool,
    pub(super) catalogue: Option<KicadLibs>,
    /// The `Prefs::kicad_dir` the catalogue was made with; a change rebuilds it.
    key: String,
    pub(super) kind: usize,
    pub(super) lib: usize,
    pub(super) item: String,
    pub(super) find: String,
    /// Search results for (kind, text) in `hits_for`.
    hits: Vec<KicadHit>,
    hits_for: (usize, String),
    /// Last message of the panel (what was imported, or why it failed).
    pub(super) msg: String,
}

/// The catalogue, made on first use and again when the KiCad folder preference changes. Separate from
/// `WorkbenchApp` so callers can borrow it next to the PCBCraft library.
pub(super) fn kicad_catalogue<'a>(panel: &'a mut KicadPanel, kicad_dir: &str, project: Option<&Path>) -> &'a mut KicadLibs {
    let key = kicad_dir.trim().to_string();
    if panel.catalogue.is_none() || panel.key != key {
        let over = (!key.is_empty()).then(|| Path::new(&key));
        panel.catalogue = Some(KicadLibs::open(over, project));
        panel.key = key;
        panel.hits.clear();
        panel.hits_for = (usize::MAX, String::new());
    }
    panel.catalogue.as_mut().expect("the catalogue was made just above")
}

/// Index of the library called `name` (exact, else without regard to case).
pub(super) fn library_index(libs: &[LibEntry], name: &str) -> Option<usize> {
    libs.iter()
        .position(|l| l.name == name)
        .or_else(|| libs.iter().position(|l| l.name.eq_ignore_ascii_case(name)))
}

pub(super) fn kind_name(kind: LibKind) -> &'static str {
    KINDS.iter().find(|(_, k)| *k == kind).map_or("symbols", |(n, _)| *n)
}

impl WorkbenchApp {
    /// The KiCad catalogue together with the PCBCraft library (for importing), both borrowed at once.
    pub(super) fn kicad_with_lib(&mut self) -> (&mut KicadLibs, &mut crate::library::Library) {
        let project = self.ws_path.as_deref().and_then(Path::parent);
        let cat = kicad_catalogue(&mut self.kicad, &self.prefs.kicad_dir, project);
        (cat, &mut self.lib)
    }

    /// The KiCad source of the Components panel: library list, item list, search, Place.
    pub(super) fn kicad_panel(&mut self, ui: &mut egui::Ui, acts: &mut Vec<Action>) {
        let kind_i = self.kicad.kind.min(KINDS.len() - 1);
        let kind = KINDS[kind_i].1;
        let find = self.kicad.find.trim().to_string();
        let need_hits = !find.is_empty() && self.kicad.hits_for != (kind_i, find.clone());
        let selected_lib = self.kicad.lib;
        // Everything the drawing needs from the catalogue, read in one borrow.
        let (libs, folder, warnings, items, new_hits) = {
            let project = self.ws_path.as_deref().and_then(Path::parent);
            let lib = selected_lib;
            let cat = kicad_catalogue(&mut self.kicad, &self.prefs.kicad_dir, project);
            let libs: Vec<String> = cat.libraries(kind).iter().map(|l| l.name.clone()).collect();
            let folder = cat
                .shared
                .as_ref()
                .map_or_else(|| "no KiCad folder found".to_string(), |p| p.display().to_string());
            let warnings = cat.warnings.len();
            let items = cat.items(kind, lib).unwrap_or_default();
            let new_hits = need_hits.then(|| cat.search(kind, &find, SEARCH_LIMIT));
            (libs, folder, warnings, items, new_hits)
        };
        if let Some(h) = new_hits {
            self.kicad.hits = h;
            self.kicad.hits_for = (kind_i, find.clone());
        }
        let mut place: Option<(usize, String)> = None;

        ui.horizontal(|ui| {
            ui.label("Type");
            let before = self.kicad.kind;
            crate::ui_kit::combo(ui, "kicad_kind", KINDS[kind_i].0, crate::ui_kit::ComboW::Medium, |ui| {
                for (i, (n, _)) in KINDS.iter().enumerate() {
                    ui.selectable_value(&mut self.kicad.kind, i, *n);
                }
            });
            if self.kicad.kind != before {
                self.kicad.lib = 0;
                self.kicad.item.clear();
            }
            ui.weak(format!("{} libraries", libs.len())).on_hover_text(folder.clone());
            if warnings > 0 {
                ui.weak(format!("{warnings} notes"))
                    .on_hover_text(format!("Open Preferences > Data Management > File-based Libraries (KiCad folder: {folder})"));
            }
        });
        ui_kit::search_field(ui, &mut self.kicad.find, "Search KiCad libraries");
        ui.add_space(4.0);

        egui::Frame::default()
            .fill(pal::FIELD)
            .stroke(Stroke::new(1.0_f32, pal::BORDER))
            .inner_margin(egui::Margin::same(4))
            .show(ui, |ui| {
                if !find.is_empty() {
                    ui.weak(format!(
                        "Matches: {}{}",
                        self.kicad.hits.len(),
                        if self.kicad.hits.len() >= SEARCH_LIMIT { " (first ones)" } else { "" }
                    ));
                    egui::ScrollArea::vertical()
                        .id_salt("kicad_hits")
                        .max_height(180.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for h in &self.kicad.hits {
                                let on = self.kicad.lib == h.lib && self.kicad.item == h.item;
                                let r = ui.selectable_label(on, format!("{}  ({})", h.item, h.library));
                                if r.clicked() {
                                    self.kicad.lib = h.lib;
                                    self.kicad.item = h.item.clone();
                                }
                                if r.double_clicked() {
                                    place = Some((h.lib, h.item.clone()));
                                }
                            }
                        });
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("kicad_libs")
                        .max_height(120.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for (i, name) in libs.iter().enumerate() {
                                if ui.selectable_label(self.kicad.lib == i, name).clicked() && self.kicad.lib != i {
                                    self.kicad.lib = i;
                                    self.kicad.item.clear();
                                }
                            }
                        });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("kicad_items")
                        .max_height(170.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for name in items.iter() {
                                let on = self.kicad.item == *name;
                                let r = ui.selectable_label(on, name);
                                if r.clicked() {
                                    self.kicad.item = name.clone();
                                }
                                if r.double_clicked() {
                                    place = Some((self.kicad.lib, name.clone()));
                                }
                            }
                            if items.is_empty() {
                                ui.weak(if libs.is_empty() {
                                    "No KiCad libraries found. Set the KiCad folder in Preferences."
                                } else {
                                    "No items."
                                });
                            }
                        });
                }
            });
        ui.label(RichText::new(format!("Results: {}", if find.is_empty() { items.len() } else { self.kicad.hits.len() })).color(pal::WEAK));
        if !self.kicad.item.is_empty() {
            let (lib_name, item) = (libs.get(self.kicad.lib).cloned().unwrap_or_default(), self.kicad.item.clone());
            ui.label(format!("{lib_name}:{item}"));
        }
        ui.horizontal(|ui| {
            let has = !self.kicad.item.is_empty();
            if ui
                .add_enabled(has, egui::Button::new("Place"))
                .on_hover_text("Imports it into the PCBCraft library and places it")
                .clicked()
            {
                place = Some((self.kicad.lib, self.kicad.item.clone()));
            }
        });
        if !self.kicad.msg.is_empty() {
            ui.label(RichText::new(&self.kicad.msg).color(pal::WEAK).size(11.0));
        }
        if let Some((lib, item)) = place {
            self.kicad_place_item(kind, lib, &item, acts);
        }
    }

    /// Imports a KiCad item into the PCBCraft library and queues the normal Place action for it.
    fn kicad_place_item(&mut self, kind: LibKind, lib: usize, item: &str, acts: &mut Vec<Action>) {
        let report = {
            let (cat, library) = self.kicad_with_lib();
            match kind {
                LibKind::Symbols => libsource::import_symbol(cat, library, lib, item),
                LibKind::Footprints => libsource::import_footprint(cat, library, lib, item),
            }
        };
        match report {
            Ok(r) => {
                self.kicad.msg = if r.warnings.is_empty() {
                    format!("Imported {}", r.component)
                } else {
                    format!("Imported {} ({})", r.component, r.warnings.join("; "))
                };
                if matches!(self.kind_tag(), 1 | 2) {
                    match self.placeable_components().iter().position(|c| c.name == r.component) {
                        Some(i) => acts.push(Action::PlaceLib(i)),
                        None => self.kicad.msg = format!("{} imported, but not found in the library", r.component),
                    }
                } else {
                    self.status = format!("{} is in the library; open a schematic or PCB to place it", r.component);
                }
            }
            Err(e) => self.kicad.msg = format!("Couldn't import {item}: {e}"),
        }
    }
}
