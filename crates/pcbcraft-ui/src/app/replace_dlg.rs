//! Replace Component: a window that lists the library components (the project library first, then the system
//! library "PCBCraft") with the symbol and footprint of the one highlighted; OK replaces the component of the
//! chosen schematic parts (`sheet::replace::replace_part`) and updates the linked board footprints through the
//! library update (`project::libsync::update`). One undo step per document.
//!
//! `Action::ReplaceComponent { doc, designators }` opens it. `doc` is a schematic (the designators are its parts)
//! or a board (the designators are its footprints; the parts they are linked to are replaced).

use super::dialogs::DlgWin;
use super::view_component::paint_none;
use super::view_lib_docs::{count_text, hit, list_footer, FOOT_GAP, FOOT_H};
use super::*;
use crate::library::LibComponent;
use crate::model::{FootprintDef, SymbolDef};
use crate::project::libsync::{self, Placed};
use crate::sheet::replace::{self, LibSource};
use crate::ui_kit::table::{text_table, ColumnDef, TextOpts};
use crate::ui_kit::{self};
use eframe::egui::{self, vec2, Sense};

/// Height of the list's share of the dialog and the room for its button row.
const BUTTON_ROW_H: f32 = 40.0;
const GAP: f32 = 14.0;
const LIST_SHARE: f32 = 0.55;
const SYM_PREVIEW_H: f32 = 200.0;
const FP_PREVIEW_H: f32 = 160.0;

/// One component the dialog lists, with what its preview and its OK need.
#[derive(Clone, Debug)]
pub(super) struct ReplaceRow {
    pub comp: LibComponent,
    pub sym: SymbolDef,
    pub fp: Option<FootprintDef>,
    pub source: LibSource,
}

/// The dialog's state while it is open: the search and the highlighted row (by name and source).
#[derive(Clone, Debug, Default)]
pub(super) struct ReplacePick {
    pub search: String,
    pub sel: Option<(String, LibSource)>,
}

/// The rows of the list for the search `q`: the project's components, then the system library's ones the project
/// does not have. A component without a symbol cannot replace a schematic part and is not listed.
pub(super) fn replace_rows(rows: &[ReplaceRow], q: &str) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| hit(q, &r.comp.name, &r.comp.description))
        .map(|(i, _)| i)
        .collect()
}

/// The rows for the library components: `project` (name, component, symbol, footprint) first, then `system`.
pub(super) fn build_rows(project: Vec<ReplaceRow>, system: Vec<ReplaceRow>) -> Vec<ReplaceRow> {
    let mut out = project;
    for r in system {
        if !out.iter().any(|p| p.comp.name.eq_ignore_ascii_case(&r.comp.name)) {
            out.push(r);
        }
    }
    out
}

/// The part of the dialog that draws and returns the pick: Some(Some(row)) on OK, Some(None) on Cancel, None while open.
pub(super) fn replace_dialog(ctx: &egui::Context, shot: bool, pick: &mut ReplacePick, rows: &[ReplaceRow]) -> Option<Option<usize>> {
    let mut out: Option<Option<usize>> = None;
    DlgWin::new("Replace Component", shot)
        .size([760.0, 520.0])
        .min_size([620.0, 420.0])
        .show(ctx, |ui| {
            let mut confirm = false;
            let content_h = (ui.available_height() - BUTTON_ROW_H).max(200.0);
            ui.allocate_ui(vec2(ui.available_width(), content_h), |ui| {
                ui.horizontal_top(|ui| {
                    let total = ui.available_width();
                    let left_w = ((total - GAP) * LIST_SHARE).floor();
                    ui.vertical(|ui| {
                        ui.set_width(left_w);
                        ui_kit::search_field(ui, &mut pick.search, "Search");
                        ui.add_space(8.0);
                        let shown = replace_rows(rows, &pick.search);
                        let mut sel = shown
                            .iter()
                            .position(|&i| pick.sel.as_ref().is_some_and(|(n, s)| rows[i].comp.name == *n && rows[i].source == *s));
                        // The cells of the shown rows, in the columns of `defs` (Symbol and Footprint start hidden).
                        let cells: Vec<Vec<String>> = shown
                            .iter()
                            .map(|&i| {
                                let r = &rows[i];
                                vec![
                                    r.comp.name.clone(),
                                    r.source.label().to_string(),
                                    r.comp.description.clone(),
                                    r.comp.symbol.clone().unwrap_or_default(),
                                    r.comp.footprints.join(", "),
                                ]
                            })
                            .collect();
                        let defs = [
                            ColumnDef::new("name", "Name", true, 180.0),
                            ColumnDef::new("source", "Source", true, 130.0),
                            ColumnDef::new("description", "Description", true, 220.0),
                            ColumnDef::new("symbol", "Symbol", false, 140.0),
                            ColumnDef::new("footprint", "Footprint", false, 160.0),
                        ];
                        let h = (ui.available_height() - FOOT_H - FOOT_GAP).max(120.0);
                        let mut dbl: Option<usize> = None;
                        let changed = text_table(ui, "replace_rows", &defs, &cells, &mut sel, TextOpts::filling(h), &mut |i, resp| {
                            if resp.double_clicked() {
                                dbl = Some(i);
                            }
                        });
                        if changed {
                            if let Some(i) = sel {
                                let r = &rows[shown[i]];
                                pick.sel = Some((r.comp.name.clone(), r.source));
                            }
                        }
                        if let Some(i) = dbl {
                            let r = &rows[shown[i]];
                            pick.sel = Some((r.comp.name.clone(), r.source));
                            confirm = true;
                        }
                        let total_n = rows.len();
                        list_footer(ui, None, &count_text("component", shown.len(), total_n, !pick.search.trim().is_empty()));
                    });
                    ui.add_space(GAP);
                    ui.vertical(|ui| {
                        ui.set_width(total - left_w - GAP);
                        let w = ui.available_width();
                        let row = pick.sel.as_ref().and_then(|(n, s)| rows.iter().find(|r| r.comp.name == *n && r.source == *s));
                        let Some(r) = row else {
                            ui.weak("Pick a component to see its symbol and footprint.");
                            return;
                        };
                        ui.label(ui_kit::bold_text(r.comp.name.clone()));
                        ui.weak(format!("Source: {}", r.source.label()));
                        ui.add_space(6.0);
                        let (sr, _) = ui.allocate_exact_size(vec2(w, SYM_PREVIEW_H), Sense::hover());
                        let painter = ui.painter_at(sr);
                        crate::sheet::preview::paint_symbol_part(&painter, sr, &r.sym, r.comp.symbol_alt, 0);
                        ui.add_space(8.0);
                        ui.label(ui_kit::bold_text("Footprint"));
                        let (fr, _) = ui.allocate_exact_size(vec2(w, FP_PREVIEW_H), Sense::hover());
                        let fp_painter = ui.painter_at(fr);
                        match &r.fp {
                            Some(d) => crate::pcb::fp_preview::paint_footprint(&fp_painter, fr, d),
                            None => paint_none(&fp_painter, fr, "No footprint"),
                        }
                    });
                });
            });
            match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                Some(0) => confirm = true,
                Some(_) => out = Some(None),
                None => {}
            }
            if confirm && out.is_none() {
                out = Some(
                    pick.sel
                        .as_ref()
                        .and_then(|(n, s)| rows.iter().position(|r| r.comp.name == *n && r.source == *s)),
                );
            }
        });
    if DlgWin::take_cancel(ctx) {
        out = Some(None);
    }
    out
}

impl WorkbenchApp {
    /// Edit / Properties: opens Replace Component for the designators of `doc` (see the module comment).
    pub(super) fn open_replace_component(&mut self, doc: u64, designators: Vec<String>) {
        if designators.is_empty() {
            self.status = "Select a component first".into();
            return;
        }
        let Some(pi) = project_of(&self.ws, doc) else {
            self.status = "The component is not in a project".into();
            return;
        };
        let rows = self.replace_rows_of(pi);
        if rows.is_empty() {
            self.status = "No library component with a symbol to replace it with".into();
            return;
        }
        self.dialog = Some(Dialog::ReplaceComponent {
            doc,
            designators,
            pick: ReplacePick::default(),
            rows,
        });
    }

    /// The rows of Replace Component for project `pi`: its library copy first, then the system library.
    fn replace_rows_of(&self, pi: usize) -> Vec<ReplaceRow> {
        let project = &self.ws.projects[pi];
        let plib = crate::project::lookup::project_library(project);
        let project_rows: Vec<ReplaceRow> = plib
            .map(|l| {
                l.components
                    .iter()
                    .filter_map(|c| {
                        let sym = c
                            .symbol
                            .as_ref()
                            .and_then(|s| l.symbols.iter().find(|d| &d.name == s).cloned().or_else(|| self.lib.symbol(s)))?;
                        let fp = c
                            .footprints
                            .first()
                            .and_then(|f| l.footprints.iter().find(|d| &d.name == f).cloned().or_else(|| self.lib.footprint(f)));
                        Some(ReplaceRow {
                            comp: c.clone(),
                            sym,
                            fp,
                            source: LibSource::Project,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let system_rows: Vec<ReplaceRow> = self
            .lib
            .items
            .iter()
            .filter_map(|c| {
                let sym = self.lib.symbol(c.symbol.as_ref()?)?;
                let fp = c.footprints.first().and_then(|f| self.lib.footprint(f));
                Some(ReplaceRow {
                    comp: c.clone(),
                    sym,
                    fp,
                    source: LibSource::System,
                })
            })
            .collect();
        build_rows(project_rows, system_rows)
    }

    /// The schematic parts a Replace Component request names: the designators of a schematic, or the parts the
    /// footprints of a board are linked to (`sch_uid`, else the same designator). Power objects are not components.
    /// Returns (sheet document id, part uid) pairs.
    pub(super) fn replace_targets(&self, pi: usize, doc: u64, designators: &[String]) -> Vec<(u64, u64)> {
        let project = &self.ws.projects[pi];
        let Some(d) = project.docs.iter().find(|d| d.id == doc) else { return vec![] };
        match &d.kind {
            DocKind::Sheet(s) => s
                .parts
                .iter()
                .filter(|p| !s.is_power(p) && designators.contains(&p.designator))
                .map(|p| (doc, p.uid))
                .collect(),
            DocKind::Pcb(b) => {
                let mut out = vec![];
                for f in b.footprints.iter().filter(|f| designators.contains(&f.designator)) {
                    let found = project.docs.iter().find_map(|sd| match &sd.kind {
                        DocKind::Sheet(s) => s
                            .parts
                            .iter()
                            .find(|p| !s.is_power(p) && if f.sch_uid != 0 { p.uid == f.sch_uid } else { p.designator == f.designator })
                            .map(|p| (sd.id, p.uid)),
                        _ => None,
                    });
                    out.extend(found);
                }
                out
            }
            _ => vec![],
        }
    }

    /// Replace Component OK: the parts in `targets` take `row`'s component. The sheets and the linked board footprints
    /// change in one step each (their undo entries are pushed here). Returns true when something changed.
    pub(super) fn replace_components(&mut self, pi: usize, doc: u64, designators: &[String], row: &ReplaceRow) -> bool {
        let targets = self.replace_targets(pi, doc, designators);
        if targets.is_empty() {
            self.status = "No schematic component to replace".into();
            return false;
        }
        // Snapshots of the sheets before the change (the undo entries).
        let mut before: Vec<(u64, crate::model::Sheet)> = vec![];
        for (sid, _) in &targets {
            if before.iter().any(|(i, _)| i == sid) {
                continue;
            }
            if let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc(&self.ws, *sid) {
                before.push((*sid, (**s).clone()));
            }
        }
        let mut lost: Vec<String> = vec![];
        let mut moved = 0;
        for (sid, uid) in &targets {
            let Some(Document { kind: DocKind::Sheet(s), .. }) = find_doc_mut(&mut self.ws, *sid) else {
                continue;
            };
            let Some(i) = s.parts.iter().position(|p| p.uid == *uid) else { continue };
            let rep = replace::replace_part(s, i, &row.comp, &row.sym);
            moved += rep.moved_ends;
            for n in rep.lost_pins {
                let des = s.parts[i].designator.clone();
                lost.push(format!("{des} pin {n}"));
            }
        }
        let placed: Vec<Placed> = targets.iter().map(|(d, u)| Placed::Part { doc: *d, uid: *u }).collect();
        match libsync::update(&mut self.ws, pi, &self.lib, &placed) {
            Ok(rep) => {
                for (id, kind) in rep.before {
                    if before.iter().any(|(b, _)| *b == id) {
                        continue;
                    }
                    if let DocKind::Pcb(p) = &kind {
                        let st = self.state(id);
                        crate::pcb::push_undo(p, &mut st.pcb);
                        st.modified = true;
                        st.pcb.edit_gen += 1;
                    }
                }
                for (id, s) in &before {
                    let st = self.state(*id);
                    crate::sheet::push_undo(s, &mut st.sheet);
                    st.modified = true;
                }
                self.uids_dirty = true;
            }
            Err(e) => {
                for (id, s) in before {
                    if let Some(Document { kind: DocKind::Sheet(cur), .. }) = find_doc_mut(&mut self.ws, id) {
                        **cur = s;
                    }
                }
                self.status = e;
                return false;
            }
        }
        let des: Vec<String> = targets
            .iter()
            .filter_map(|(sid, uid)| {
                find_doc(&self.ws, *sid).and_then(|d| match &d.kind {
                    DocKind::Sheet(s) => s.parts.iter().find(|p| p.uid == *uid).map(|p| p.designator.clone()),
                    _ => None,
                })
            })
            .collect();
        let text = format!("Replaced {} with {} ({} wire end(s) followed their pins)", des.join(", "), row.comp.name, moved);
        self.status = text.clone();
        if !lost.is_empty() {
            let warn = format!(
                "Pins with no counterpart in {}: {}; their wires stay where they were",
                row.comp.name,
                lost.join(", ")
            );
            let doc_name = self.active.and_then(|id| find_doc(&self.ws, id)).map(|d| d.name.clone()).unwrap_or_default();
            let id = self.active;
            self.add_message(MsgClass::Warning, &doc_name, "Replace Component", warn, id);
        }
        true
    }

    /// The dialog's OK path: replaces, then closes. Used by `replace_dialog_ui`.
    pub(super) fn replace_dialog_ui(&mut self, ctx: &egui::Context, dialog: &mut Dialog) -> bool {
        let Dialog::ReplaceComponent { doc, designators, pick, rows } = dialog else {
            return true;
        };
        let shot = self.shot_path.is_some();
        let doc = *doc;
        let designators = designators.clone();
        match replace_dialog(ctx, shot, pick, rows.as_slice()) {
            None => true,
            Some(None) => false,
            Some(Some(i)) => {
                let row = rows[i].clone();
                if let Some(pi) = project_of(&self.ws, doc) {
                    self.replace_components(pi, doc, &designators, &row);
                }
                false
            }
        }
    }
}
