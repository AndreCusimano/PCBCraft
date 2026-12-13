//! Central view of a rules document (the PCB Rules and Constraints Editor): the
//! rule tree on the left (Design Rules > category > type > rule), on the right the rule table of the
//! selected node (sortable) or the page of the selected rule. Also the app-side edit path for rules
//! (`rules_edit_target`), shared with the rules MCP tools: a rules document or a board that follows
//! one takes one undo step per edit on the document; a board with its own rules uses its board undo
//! history. Logic without drawing is in `view_rules_tree.rs`, the rule page in `view_rules_page.rs`.
#![allow(unused_variables, clippy::ptr_arg)]

use super::library_bar::{self, LibAction, LibDialog, LibResult};
use super::view_rules_tree::*;
use super::*;
use crate::model::{CornerShape, Layer, Rule, RuleKind, RuleSet, Scope};
use crate::project::library_store::{self as store, StoreItem, StoreKind};
use crate::project::rules_doc;
use crate::project::store_ops;
use crate::ui_kit::table::{cell_text, cell_ui, columns_release, table_state, ColumnDef, ListOrder, SavedColumns, SortVal, Table};
use crate::units::Nm;

/// What the view remembers between frames (egui memory, per document).
#[derive(Clone, Default)]
pub(super) struct RulesViewSel {
    pub node: Node,
    pub sort: SortCol,
    pub descending: bool,
    pub search: String,
    /// Focus the name field of the page on the next frame (the tree's Rename).
    pub rename: bool,
    /// Result of the last Test Queries click.
    pub test_msg: Option<String>,
    /// Kind whose priorities the Priorities window lists (None = window closed).
    pub priorities: Option<String>,
    /// The Save/Load to Library dialog of the configuration bar, when open.
    pub library: Option<LibDialog>,
    /// Tree nodes opened by the person (category index or kind name).
    pub open: std::collections::HashSet<String>,
    pub init: bool,
}

/// Reads a scope written as `All`, `net:GND`, `net_class:Power`, `layer:Top Layer`, `component:R1`,
/// `component_class:Power`, `footprint:R_0603`; several conditions are joined with ` & `.
pub(super) fn parse_scope(text: &str) -> Result<Scope, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("all") {
        return Ok(Scope::All);
    }
    let mut parts = t.split(" & ").map(|p| parse_one_scope(p.trim())).collect::<Result<Vec<_>, _>>()?;
    if parts.len() == 1 {
        Ok(parts.remove(0))
    } else {
        Ok(Scope::And(parts))
    }
}

fn parse_one_scope(p: &str) -> Result<Scope, String> {
    if p.eq_ignore_ascii_case("all") {
        return Ok(Scope::All);
    }
    let bad = || format!("'{p}' is not a scope: use All or key:value, e.g. net:GND or layer:Top Layer");
    let (key, value) = p.split_once(':').ok_or_else(bad)?;
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(bad());
    }
    Ok(match key.trim().to_ascii_lowercase().as_str() {
        "net" => Scope::Net(value),
        "net_class" => Scope::NetClass(value),
        "component" => Scope::Component(value),
        "component_class" => Scope::ComponentClass(value),
        "footprint" => Scope::Footprint(value),
        "layer" => Scope::Layer(Layer::from_name(&value).ok_or_else(|| format!("Unknown layer '{value}'"))?),
        _ => return Err(bad()),
    })
}

/// A length field in mm or mil (the value is stored in nanometres).
pub(super) fn len_drag(ui: &mut egui::Ui, v: &mut Nm, mm: bool) -> egui::Response {
    let mut x = if mm { v.mm64() } else { v.mm64() / 0.0254 };
    let r = ui.add(
        egui::DragValue::new(&mut x)
            .speed(if mm { 0.01 } else { 0.1 })
            .range(0.0..=100_000.0)
            .fixed_decimals(if mm { 3 } else { 1 })
            .suffix(if mm { " mm" } else { " mil" }),
    );
    if r.changed() {
        *v = Nm::from_mm(if mm { x } else { x * 0.0254 });
    }
    r
}

/// Edits the values of a rule kind. Changes are kept in egui memory while a drag or typing goes on and
/// returned as one new kind when the edit ends, so a drag is one undo step. `None` = nothing to commit.
pub(super) fn kind_editor(ui: &mut egui::Ui, key: egui::Id, kind: &RuleKind, mm: bool) -> Option<RuleKind> {
    let mut draft: RuleKind = match ui.data(|d| d.get_temp::<(RuleKind, RuleKind)>(key)) {
        Some((orig, d)) if orig == *kind => d,
        _ => kind.clone(),
    };
    let touched = std::cell::Cell::new(false);
    let done = std::cell::Cell::new(false);
    let len = |ui: &mut egui::Ui, label: &str, v: &mut Nm| {
        ui.label(label);
        let r = len_drag(ui, v, mm);
        touched.set(touched.get() | r.changed());
        done.set(done.get() | r.drag_stopped() || (r.changed() && !r.dragged()));
    };
    let flag = |ui: &mut egui::Ui, label: &str, v: &mut bool| {
        let r = ui.checkbox(v, label);
        touched.set(touched.get() | r.changed());
        done.set(done.get() | r.changed());
    };
    ui.horizontal_wrapped(|ui| match &mut draft {
        RuleKind::Clearance { min }
        | RuleKind::AnnularRing { min }
        | RuleKind::HoleToHole { min }
        | RuleKind::BoardOutlineClearance { min }
        | RuleKind::ComponentClearance { min }
        | RuleKind::ComponentClearance3D { min }
        | RuleKind::SilkToPad { min }
        | RuleKind::PourClearance { min }
        | RuleKind::SolderMaskSliver { min } => len(ui, "Min", min),
        RuleKind::Height { max, .. } => len(ui, "Max", max),
        RuleKind::Width { min, preferred, max } => {
            len(ui, "Min", min);
            len(ui, "Preferred", preferred);
            len(ui, "Max", max);
        }
        RuleKind::ViaSize {
            min_dia,
            max_dia,
            min_hole,
            max_hole,
        } => {
            len(ui, "Min dia", min_dia);
            len(ui, "Max dia", max_dia);
            len(ui, "Min hole", min_hole);
            len(ui, "Max hole", max_hole);
        }
        RuleKind::HoleSize { min, max } => {
            len(ui, "Min", min);
            len(ui, "Max", max);
        }
        RuleKind::ShortCircuit { allowed } => flag(ui, "Allowed", allowed),
        RuleKind::UnroutedNet => {
            ui.label("No values.");
        }
        RuleKind::RoutingLayers { layers } => {
            let mut options: Vec<Layer> = vec![Layer::Top];
            options.extend((1..=6).map(Layer::Mid));
            options.push(Layer::Bottom);
            for l in options {
                let mut on = layers.contains(&l);
                if ui.checkbox(&mut on, l.name()).changed() {
                    if on {
                        layers.push(l);
                    } else {
                        layers.retain(|x| *x != l);
                    }
                    touched.set(true);
                    done.set(true);
                }
            }
        }
        RuleKind::PourConnect {
            thermal,
            spoke_width,
            air_gap,
            spokes,
        } => {
            flag(ui, "Thermal relief", thermal);
            len(ui, "Spoke width", spoke_width);
            len(ui, "Air gap", air_gap);
            let r = ui.add(egui::DragValue::new(spokes).range(1..=8).prefix("Spokes "));
            touched.set(touched.get() | r.changed());
            done.set(done.get() | (r.changed() && !r.dragged()));
        }
        RuleKind::DiffPair { width, gap, max_uncoupled } => {
            len(ui, "Width", width);
            len(ui, "Gap", gap);
            len(ui, "Max uncoupled", max_uncoupled);
        }
        RuleKind::MatchedLength { tolerance } => len(ui, "Tolerance", tolerance),
        RuleKind::RoutingCorners { style, radius_min, radius_max } => {
            let before = *style;
            let text = |s: CornerShape| match s {
                CornerShape::Diagonal45 => "45 degrees",
                CornerShape::Orthogonal90 => "90 degrees",
                CornerShape::Arc45 => "Arc, 45 degrees",
                CornerShape::ArcAny => "Arc, any angle",
            };
            ui.label("Corners");
            crate::ui_kit::combo(ui, ("routing_corners_style", key), text(*style), crate::ui_kit::ComboW::Medium, |ui| {
                for s in [CornerShape::Diagonal45, CornerShape::Orthogonal90, CornerShape::Arc45, CornerShape::ArcAny] {
                    ui.selectable_value(style, s, text(s));
                }
            });
            if *style != before {
                touched.set(true);
                done.set(true);
            }
            len(ui, "Min radius", radius_min);
            len(ui, "Max radius", radius_max);
        }
        RuleKind::SolderMaskExpansion { expansion } | RuleKind::PasteMaskExpansion { expansion } => len(ui, "Expansion", expansion),
        RuleKind::ViaTenting { tented } => flag(ui, "Tented", tented),
        RuleKind::Microvia {
            max_aspect,
            laser_min_hole,
            laser_max_hole,
            stacked_allowed,
        } => {
            ui.label("Max aspect");
            let r = ui.add(egui::DragValue::new(max_aspect).speed(0.05).range(0.1..=20.0).fixed_decimals(2));
            touched.set(touched.get() | r.changed());
            done.set(done.get() | r.drag_stopped() || (r.changed() && !r.dragged()));
            len(ui, "Laser min hole", laser_min_hole);
            len(ui, "Laser max hole", laser_max_hole);
            flag(ui, "Stacking allowed", stacked_allowed);
        }
        RuleKind::ImpedanceWidth { tolerance_pct } => {
            ui.label("Tolerance");
            let r = ui.add(egui::DragValue::new(tolerance_pct).speed(0.1).range(0.0..=50.0).suffix(" %"));
            touched.set(touched.get() | r.changed());
            done.set(done.get() | r.drag_stopped() || (r.changed() && !r.dragged()));
        }
        RuleKind::ClassClearance { pairs } => {
            // The matrix as a grid: one row per pair of classes ("*" = any class).
            ui.vertical(|ui| {
                let mut remove = None;
                {
                    let defs = [
                        ColumnDef::new("class_a", "Class A", true, 120.0),
                        ColumnDef::new("class_b", "Class B", true, 120.0),
                        ColumnDef::new("min", "Min", true, 100.0),
                        ColumnDef::new("remove", "", true, 76.0),
                    ];
                    let tid = format!("class_clearance_{key:?}");
                    // The arrangement is shared by every one of these tables (one saved entry).
                    let mut saved = SavedColumns::load(ui.ctx(), "class_clearance", &defs);
                    let ids = saved.set.visible_ids(&defs);
                    let n = pairs.len();
                    let view = ListOrder::new(ui.ctx(), &tid, &ids, n, &["class_a", "class_b", "min"], |i, col| {
                        let (a, b, v) = &pairs[i];
                        match col {
                            "class_a" => SortVal::Text(a.clone()),
                            "class_b" => SortVal::Text(b.clone()),
                            _ => SortVal::Num(v.mm64()),
                        }
                    });
                    let mut none = None;
                    let mut clicked: Option<usize> = None;
                    let table = view.apply(
                        Table::new(&tid, &[]).columns(&mut saved.set, &defs).not_selectable().max_body(220.0),
                        &mut clicked,
                    );
                    table.show(
                        ui,
                        n,
                        &mut none,
                        &mut |ui, pos, col, rect, _| {
                            let i = view.data(pos);
                            let (a, b, v) = &mut pairs[i];
                            let mut cu = cell_ui(ui, rect);
                            let w = cu.available_width() - 4.0;
                            match ids[col].as_str() {
                                "class_a" => {
                                    let ra = cu.add(egui::TextEdit::singleline(a).desired_width(w));
                                    touched.set(touched.get() | ra.changed());
                                    done.set(done.get() | ra.lost_focus());
                                }
                                "class_b" => {
                                    let rb = cu.add(egui::TextEdit::singleline(b).desired_width(w));
                                    touched.set(touched.get() | rb.changed());
                                    done.set(done.get() | rb.lost_focus());
                                }
                                "min" => {
                                    let rv = len_drag(&mut cu, v, mm);
                                    touched.set(touched.get() | rv.changed());
                                    done.set(done.get() | rv.drag_stopped() | (rv.changed() && !rv.dragged()));
                                }
                                _ => {
                                    if ui_kit::small_bordered_button(&mut cu, "Remove").clicked() {
                                        remove = Some(i);
                                    }
                                }
                            }
                        },
                        &mut |_, _| {},
                    );
                    view.finish(ui.ctx(), &tid, clicked);
                    saved.end(ui);
                }
                if let Some(i) = remove {
                    pairs.remove(i);
                    touched.set(true);
                    done.set(true);
                }
                if crate::ui_kit::fit_button(ui, "Add pair", &["Add pair"]).clicked() {
                    pairs.push(("*".into(), "*".into(), Nm::from_mm(0.2)));
                    touched.set(true);
                    done.set(true);
                }
            });
        }
        RuleKind::ReturnPath { classes, max_gap_crossing } => {
            // The class list is typed as text ("HS, DDR"); it is read back when the field loses focus.
            let buf_key = egui::Id::new(("return_path_classes", key));
            let mut text: String = ui.data(|d| d.get_temp::<String>(buf_key)).unwrap_or_else(|| classes.join(", "));
            ui.label("Net classes");
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(200.0));
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(buf_key, text.clone()));
            }
            if r.lost_focus() {
                *classes = text.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
                ui.data_mut(|d| d.remove::<String>(buf_key));
                done.set(true);
            }
            len(ui, "Max gap", max_gap_crossing);
        }
        RuleKind::AcuteAngle { min_deg } => {
            ui.label("Min angle");
            let r = ui.add(egui::DragValue::new(min_deg).speed(0.5).range(0.0..=180.0).suffix("°").fixed_decimals(1));
            touched.set(touched.get() | r.changed());
            done.set(done.get() | r.drag_stopped() || (r.changed() && !r.dragged()));
        }
    });
    if done.get() {
        ui.data_mut(|d| d.remove::<(RuleKind, RuleKind)>(key));
        return (draft != *kind).then_some(draft);
    }
    if touched.get() {
        ui.data_mut(|d| d.insert_temp(key, (kind.clone(), draft)));
    }
    None
}

/// A scope cell: a text field whose typing is kept in egui memory until it loses focus. Returns the
impl WorkbenchApp {
    /// Runs `f` on the rules of `target` (a rules document, or a board): the document (or the board's
    /// linked document) gets one undo step and the boards that follow it take the new rules. A board
    /// with its own rules gets one step in its board history. A failed `f` changes nothing.
    pub(super) fn rules_edit_target<R>(&mut self, target: u64, f: impl FnOnce(&mut RuleSet) -> Result<R, String>) -> Result<R, String> {
        let pi = rules_doc::project_of(&self.ws, target).ok_or("No such document")?;
        let doc = rules_doc::document_of(&self.ws.projects[pi], target)?;
        self.open_doc(target);
        let Some(doc) = doc else {
            let mut out = Err("Not a PCB".to_string());
            self.with_pcb(|p, st| {
                let before = p.clone();
                out = f(&mut p.rules);
                if out.is_ok() {
                    st.undo.push(before);
                    st.redo.clear();
                    true
                } else {
                    *p = before;
                    false
                }
            });
            return out;
        };
        let before = rules_doc::rules_of(&self.ws.projects[pi], doc)
            .cloned()
            .ok_or("The rules document is missing")?;
        let (out, changed) = rules_doc::edit(&mut self.ws, pi, target, f)?;
        let after = rules_doc::rules_of(&self.ws.projects[pi], doc).cloned();
        if after.as_ref() != Some(&before) {
            let st = self.state(doc);
            st.rules_undo.push(before);
            st.rules_redo.clear();
            st.modified = true;
        }
        for b in changed {
            let st = self.state(b);
            st.modified = true;
            st.pcb.edit_gen += 1;
        }
        Ok(out)
    }

    /// Undo (`undo` true) or redo of the active rules document. False when the active document is not
    /// a rules document (the caller then handles the board or sheet).
    pub(super) fn rules_undo_step(&mut self, undo: bool) -> bool {
        let Some(id) = self.active else { return false };
        if !matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Rules(_))) {
            return false;
        }
        let Some(pi) = rules_doc::project_of(&self.ws, id) else { return true };
        let current = rules_doc::rules_of(&self.ws.projects[pi], id).cloned();
        let st = self.state(id);
        let (from, to) = if undo {
            (&mut st.rules_undo, &mut st.rules_redo)
        } else {
            (&mut st.rules_redo, &mut st.rules_undo)
        };
        let Some(prev) = from.pop() else { return true };
        if let Some(cur) = current {
            to.push(cur);
        }
        st.modified = true;
        if let Some(Document { kind: DocKind::Rules(r), .. }) = find_doc_mut(&mut self.ws, id) {
            **r = prev;
        }
        for b in rules_doc::sync_rules(&mut self.ws.projects[pi]) {
            let st = self.state(b);
            st.modified = true;
            st.pcb.edit_gen += 1;
        }
        true
    }

    /// After an undo or redo of the active board: its rules follow its linked document again (the
    /// document wins, so the board's old copy never brings back rules the document no longer has).
    pub(super) fn rules_after_board_history(&mut self) {
        let Some(id) = self.active else { return };
        let Some(pi) = rules_doc::project_of(&self.ws, id) else { return };
        for b in rules_doc::sync_rules(&mut self.ws.projects[pi]) {
            let st = self.state(b);
            st.modified = true;
            st.pcb.edit_gen += 1;
        }
    }

    /// Applies one rule-tree edit to rules document `id`; errors go to the status line.
    pub(super) fn rules_apply(&mut self, id: u64, f: impl FnOnce(&mut RuleSet) -> Result<(), String>) -> bool {
        match self.rules_edit_target(id, f) {
            Ok(()) => true,
            Err(e) => {
                self.status = e;
                false
            }
        }
    }

    /// Design > Rules...: opens the rules document of the active board's project (made from the board's
    /// rules, and linked to the board, when the project has none yet).
    pub(super) fn open_rules_editor(&mut self) {
        let Some(active) = self.active else { return };
        let Some(pi) = rules_doc::project_of(&self.ws, active) else { return };
        let linked = rules_doc::document_of(&self.ws.projects[pi], active).ok().flatten();
        let existing = linked.or_else(|| self.ws.projects[pi].docs.iter().find(|d| matches!(d.kind, DocKind::Rules(_))).map(|d| d.id));
        let is_board = matches!(find_doc(&self.ws, active).map(|d| &d.kind), Some(DocKind::Pcb(_)));
        if let Some(id) = existing {
            self.open_doc(id);
        } else if is_board {
            match rules_doc::create_from_board(&mut self.ws, pi, active) {
                Ok(id) => {
                    if let Err(e) = rules_doc::link(&mut self.ws, pi, active, Some(id)) {
                        self.status = e;
                    }
                    self.open_doc(id);
                }
                Err(e) => self.status = e,
            }
        } else {
            self.status = "Open a PCB to edit its design rules".into();
        }
    }

    /// Draws document `id` in the central area; returns true when the document changed.
    pub(super) fn view_rules(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let Some(pi) = rules_doc::project_of(&self.ws, id) else { return false };
        let Some(rs) = rules_doc::rules_of(&self.ws.projects[pi], id).cloned() else {
            ui.label("This document is not a rules document.");
            return false;
        };
        let key = egui::Id::new(("rules_view", id));
        let mut sel: RulesViewSel = ui.data(|d| d.get_temp(key)).unwrap_or_default();
        if !sel.init {
            sel.init = true;
            sel.open.insert("root".into());
        }
        // A click on a rule's name in the Properties' Rules section opens this page on that rule.
        if let Some(name) = ui.ctx().data_mut(|d| d.remove_temp::<String>(egui::Id::new("pcb_rules_pick"))) {
            if let Some(r) = rs.get(&name) {
                sel.open
                    .extend([format!("c:{}", category_index(r.kind.kind_name())), format!("k:{}", r.kind.kind_name())]);
                sel.node = Node::Rule(name);
            }
        }
        if let Node::Rule(n) = &sel.node {
            if rs.get(n).is_none() {
                sel.node = Node::Root;
            }
        }
        let mut changed = false;

        // The Configuration header across the whole view, above the tree and the table.
        let lib_item = store_ops::library_edit_of(&self.ws, &self.lib.dir, id).is_some();
        if let Some(a) = library_bar::header(
            ui,
            "Design rules configuration: the rule set of this document",
            lib_item,
            library_bar::origin_text(&self.ws, id),
        ) {
            sel.library = Some(LibDialog {
                load: a == LibAction::Load,
                ..Default::default()
            });
        }

        // Bottom row: priorities, wizard, count.
        egui::TopBottomPanel::bottom(egui::Id::new(("rules_bottom", id)))
            .show_separator_line(true)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let kind = match &sel.node {
                        Node::Kind(k) => Some(k.clone()),
                        Node::Rule(n) => rs.get(n).map(|r| r.kind.kind_name().to_string()),
                        _ => None,
                    };
                    let group = ["Priorities...", "Rule Wizard..."];
                    if ui_kit::fit_button_enabled(ui, kind.is_some(), "Priorities...", &group)
                        .on_hover_text("Order of the rules of one type")
                        .clicked()
                    {
                        sel.priorities = kind;
                    }
                    if ui_kit::fit_button_enabled(ui, true, "Rule Wizard...", &group).clicked() {
                        acts.push(Action::RuleWizard);
                    }
                    ui.label(egui::RichText::new(format!("Rule set \"{}\": {} rules", rs.name, rs.rules.len())).weak());
                });
            });

        egui::SidePanel::left(egui::Id::new(("rules_tree", id)))
            .resizable(true)
            .default_width(210.0)
            .width_range(180.0..=520.0)
            .show_inside(ui, |ui| {
                changed |= self.rules_tree(ui, id, &rs, &mut sel);
            });
        egui::CentralPanel::default().show_inside(ui, |ui| {
            egui::ScrollArea::both()
                .id_salt(("rules_right", id))
                .auto_shrink([false, false])
                .show(ui, |ui| match sel.node.clone() {
                    Node::Rule(n) => changed |= self.rules_page(ui, id, &rs, &n, &mut sel),
                    _ => changed |= self.rules_table(ui, id, &rs, &mut sel),
                });
        });
        if sel.priorities.is_some() {
            changed |= self.rules_priorities_window(ui.ctx(), id, &rs, &mut sel);
        }
        let dir = self.lib.dir.clone();
        if let Some(res) = library_bar::dialog(ui.ctx(), &mut sel.library, StoreKind::Rules, &dir, "rules") {
            changed |= self.rules_library(id, &rs, &dir, res);
        }
        ui.data_mut(|d| d.insert_temp(key, sel));
        changed
    }

    /// Carries out a confirmed Save/Load of the configuration. Saving writes the rule set as a library item
    /// (the document keeps its name); loading replaces the rules of the document in one undo step, and the
    /// boards that follow the document (DRC included) take the loaded rules at once.
    fn rules_library(&mut self, id: u64, rs: &RuleSet, dir: &std::path::Path, res: LibResult) -> bool {
        match res {
            LibResult::Save { name, description } => {
                let saved = serde_json::to_value(rs).map_err(|e| e.to_string()).and_then(|data| {
                    store::save_item(
                        dir,
                        StoreKind::Rules,
                        StoreItem {
                            name: name.clone(),
                            description,
                            folder: String::new(),
                            data,
                        },
                    )
                });
                self.status = match saved {
                    Ok(()) => format!("Saved the rules as '{name}' to the library"),
                    Err(e) => e,
                };
                false
            }
            LibResult::Load(item) => {
                let loaded: RuleSet = match serde_json::from_value(item.data) {
                    Ok(r) => r,
                    Err(e) => {
                        self.status = format!("'{}' is not a rule set: {e}", item.name);
                        return false;
                    }
                };
                let name = item.name.clone();
                let ok = self.rules_apply(id, move |cur| {
                    let mut loaded = loaded;
                    loaded.name = cur.name.clone();
                    *cur = loaded;
                    Ok(())
                });
                if ok {
                    self.status = format!("Loaded the rules '{name}' from the library");
                }
                ok
            }
        }
    }

    /// The tree: Design Rules > category > type > rule, with the context menu.
    fn rules_tree(&mut self, ui: &mut egui::Ui, id: u64, rs: &RuleSet, sel: &mut RulesViewSel) -> bool {
        enum Ctx {
            New(String),
            Duplicate(String),
            Delete(String),
            Rename(String),
        }
        let mut changed = false;
        let mut ctx: Option<Ctx> = None;
        ui_kit::search_field(ui, &mut sel.search, "Search");
        ui.add_space(2.0);
        let searching = !sel.search.trim().is_empty();
        let needle = sel.search.trim().to_lowercase();
        egui::ScrollArea::both()
            .id_salt(("rules_tree_scroll", id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let (r, tog) = ui_kit::tree_row(
                    ui,
                    0,
                    Some(sel.open.contains("root") || searching),
                    Some(Icon::Rules),
                    "Design Rules",
                    true,
                    sel.node == Node::Root,
                );
                if r.clicked() {
                    sel.node = Node::Root;
                }
                if tog {
                    toggle(&mut sel.open, "root");
                }
                r.context_menu(|ui| {
                    ui.add_enabled(false, egui::Button::new("New Rule"));
                });
                if !(sel.open.contains("root") || searching) {
                    return;
                }
                for (ci, (cat, kinds)) in CATEGORIES.iter().enumerate() {
                    let kind_rules = |k: &str| -> Vec<&Rule> {
                        let mut v: Vec<&Rule> = kind_order(rs, k).into_iter().map(|i| &rs.rules[i]).collect();
                        if searching {
                            v.retain(|r| r.name.to_lowercase().contains(&needle));
                        }
                        v
                    };
                    if searching && !kinds.iter().any(|k| !kind_rules(k).is_empty()) {
                        continue;
                    }
                    let ckey = format!("c:{ci}");
                    let copen = sel.open.contains(&ckey) || searching;
                    let (r, tog) = ui_kit::tree_row(
                        ui,
                        1,
                        (!kinds.is_empty()).then_some(copen),
                        Some(category_icon(ci)),
                        cat,
                        false,
                        sel.node == Node::Category(ci),
                    );
                    if r.clicked() {
                        sel.node = Node::Category(ci);
                    }
                    if r.secondary_clicked() {
                        sel.node = Node::Category(ci);
                    }
                    if tog {
                        toggle(&mut sel.open, &ckey);
                    }
                    r.context_menu(|ui| {
                        ui.menu_button("New Rule", |ui| {
                            for k in kinds.iter() {
                                if ui.button(kind_title(k)).clicked() {
                                    ctx = Some(Ctx::New(k.to_string()));
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                    if !copen {
                        continue;
                    }
                    for k in kinds.iter() {
                        let list = kind_rules(k);
                        if searching && list.is_empty() {
                            continue;
                        }
                        let kkey = format!("k:{k}");
                        let kopen = sel.open.contains(&kkey) || searching;
                        let (r, tog) = ui_kit::tree_row(
                            ui,
                            2,
                            (!list.is_empty()).then_some(kopen),
                            Some(category_icon(ci)),
                            kind_title(k),
                            false,
                            sel.node == Node::Kind(k.to_string()),
                        );
                        if r.clicked() || r.secondary_clicked() {
                            sel.node = Node::Kind(k.to_string());
                        }
                        if tog {
                            toggle(&mut sel.open, &kkey);
                        }
                        r.context_menu(|ui| {
                            if ui.button("New Rule").clicked() {
                                ctx = Some(Ctx::New(k.to_string()));
                                ui.close_menu();
                            }
                        });
                        if !kopen {
                            continue;
                        }
                        for rule in list {
                            let (r, _) = ui_kit::tree_row(
                                ui,
                                3,
                                None,
                                Some(category_icon(ci)),
                                &rule.name,
                                false,
                                sel.node == Node::Rule(rule.name.clone()),
                            );
                            if r.clicked() || r.secondary_clicked() {
                                sel.node = Node::Rule(rule.name.clone());
                            }
                            r.context_menu(|ui| {
                                let n = rule.name.clone();
                                if ui.button("New Rule").clicked() {
                                    ctx = Some(Ctx::New(k.to_string()));
                                    ui.close_menu();
                                }
                                if ui.button("Duplicate").clicked() {
                                    ctx = Some(Ctx::Duplicate(n.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("Delete").clicked() {
                                    ctx = Some(Ctx::Delete(n.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("Rename").clicked() {
                                    ctx = Some(Ctx::Rename(n));
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                }
            });
        match ctx {
            Some(Ctx::New(k)) => {
                let mut made = None;
                if self.rules_apply(id, |rs| add_rule_of_kind(rs, &k).map(|n| made = Some(n))) {
                    changed = true;
                    if let Some(n) = made {
                        sel.open.extend(["root".to_string(), format!("c:{}", category_index(&k)), format!("k:{k}")]);
                        sel.node = Node::Rule(n);
                    }
                }
            }
            Some(Ctx::Duplicate(n)) => {
                let mut made = None;
                if self.rules_apply(id, |rs| duplicate_rule(rs, &n).map(|x| made = Some(x))) {
                    changed = true;
                    if let Some(m) = made {
                        sel.node = Node::Rule(m);
                    }
                }
            }
            Some(Ctx::Delete(n)) => {
                let kind = rs.get(&n).map(|r| r.kind.kind_name().to_string());
                if self.rules_apply(id, |rs| delete_rule(rs, &n)) {
                    changed = true;
                    sel.node = kind.map_or(Node::Root, Node::Kind);
                }
            }
            Some(Ctx::Rename(n)) => {
                sel.node = Node::Rule(n);
                sel.rename = true;
            }
            None => {}
        }
        changed
    }

    /// The rule table of the selected node: sortable columns, Enabled can be switched in place.
    fn rules_table(&mut self, ui: &mut egui::Ui, id: u64, rs: &RuleSet, sel: &mut RulesViewSel) -> bool {
        let mut changed = false;
        let title = match &sel.node {
            Node::Root => "Design Rules".to_string(),
            Node::Category(c) => CATEGORIES[*c].0.to_string(),
            Node::Kind(k) => kind_title(k).to_string(),
            Node::Rule(n) => n.clone(),
        };
        ui.label(ui_kit::title_text(title));
        {
            if let Node::Kind(k) = sel.node.clone() {
                if crate::ui_kit::fit_button(ui, "New Rule", &["New Rule"]).clicked() {
                    let mut made = None;
                    if self.rules_apply(id, |rs| add_rule_of_kind(rs, &k).map(|n| made = Some(n))) {
                        changed = true;
                        sel.node = Node::Rule(made.unwrap_or_default());
                    }
                }
            }
        }
        ui.add_space(4.0);
        let mut rows = rows(rs, &sel.node, &sel.search);
        sort_rows(&mut rows, sel.sort, !sel.descending);
        // The columns are the sort columns of COLUMNS, by their lower-case titles as ids.
        let defs: Vec<ColumnDef> = COLUMNS
            .iter()
            .map(|(title, _)| {
                let width = match *title {
                    "Name" => 170.0,
                    "Priority" => 80.0,
                    "Enabled" => 70.0,
                    _ => 120.0,
                };
                ColumnDef::new(title.to_lowercase(), *title, true, width)
            })
            .collect();
        let before = table_state(&mut self.prefs.table_columns, "rules_grid").clone();
        let mut state = std::mem::take(table_state(&mut self.prefs.table_columns, "rules_grid"));
        let ids = state.visible_ids(&defs);
        let sort_id = COLUMNS.iter().find(|(_, c)| *c == sel.sort).map(|(t, _)| t.to_lowercase());
        let sort_idx = sort_id.as_ref().and_then(|s| ids.iter().position(|i| i == s));
        let mut head_click = None;
        let mut cur = rows.iter().position(|r| sel.node == Node::Rule(r.name.clone()));
        let mut toggles: Vec<(String, bool)> = vec![];
        let table = Table::new("rules_grid", &[]).columns(&mut state, &defs);
        let table = match sort_idx {
            Some(i) => table.sortable((i, sel.descending), &mut head_click),
            None => table.header_clicks(&mut head_click),
        };
        let picked = table.show(
            ui,
            rows.len(),
            &mut cur,
            &mut |ui, n, k, rect, on| {
                let row = &rows[n];
                let color = if on { Color32::WHITE } else { pal::TEXT };
                match ids[k].as_str() {
                    "name" => {
                        // the icon of the rule's category, then the name
                        let icon_at = egui::Rect::from_min_size(egui::pos2(rect.left() + 4.0, rect.center().y - 8.0), egui::vec2(16.0, 16.0));
                        let kind = rs.get(&row.name).map_or("", |r| r.kind.kind_name());
                        ui_kit::paint_icon(ui.painter(), icon_at, category_icon(category_index(kind)));
                        cell_text(ui, rect.with_min_x(rect.left() + 22.0), &row.name, color);
                    }
                    "priority" => cell_text(ui, rect, &row.priority.to_string(), color),
                    "enabled" => {
                        let mut en = row.enabled;
                        if cell_ui(ui, rect).checkbox(&mut en, "").changed() {
                            toggles.push((row.name.clone(), en));
                        }
                    }
                    "type" => cell_text(ui, rect, row.kind, color),
                    "category" => cell_text(ui, rect, row.category, color),
                    "scope" => cell_text(ui, rect, &row.scope, color),
                    _ => cell_text(ui, rect, &row.attrs, color),
                }
            },
            &mut |_, _| {},
        );
        let changed_cols = state != before;
        self.prefs.table_columns.insert("rules_grid".to_string(), state);
        columns_release(ui, egui::Id::new("rules_grid_cols_dirty"), changed_cols);
        if picked {
            if let Some(i) = cur {
                sel.node = Node::Rule(rows[i].name.clone());
            }
        }
        if let Some(col) = head_click
            .and_then(|i| ids.get(i))
            .and_then(|id| COLUMNS.iter().find(|(t, _)| t.to_lowercase() == *id))
            .map(|(_, c)| *c)
        {
            if sel.sort == col {
                sel.descending = !sel.descending;
            } else {
                sel.sort = col;
                sel.descending = false;
            }
        }
        for (n, on) in toggles {
            changed |= self.rules_apply(id, |rs| rs.set_enabled(&n, on));
        }
        if rows.is_empty() {
            ui.label("No rules here.");
        }
        changed
    }

    /// The Priorities window: the rules of one type in order, with up and down.
    fn rules_priorities_window(&mut self, ctx: &egui::Context, id: u64, rs: &RuleSet, sel: &mut RulesViewSel) -> bool {
        let Some(kind) = sel.priorities.clone() else { return false };
        let mut changed = false;
        let mut open = true;
        let mut mv: Option<(String, bool)> = None;
        let title = format!("Edit Rule Priorities - {}", kind_title(&kind));
        crate::app::DlgWin::new(&title, crate::app::DlgWin::shot_mode(ctx))
            .size([580.0, 440.0])
            .min_size([420.0, 260.0])
            .show(ctx, |ui| {
                let order = kind_order(rs, &kind);
                let defs = [
                    ColumnDef::new("priority", "Priority", true, 64.0),
                    ColumnDef::new("name", "Name", true, 150.0),
                    ColumnDef::new("scope", "Scope", true, 150.0),
                    ColumnDef::new("actions", "", true, 140.0),
                ];
                let tid = format!("rules_prio_{id}");
                // The arrangement is shared by every one of these tables (one saved entry).
                let mut saved = SavedColumns::load(ui.ctx(), "rules_prio", &defs);
                let ids = saved.set.visible_ids(&defs);
                ui.set_min_width(520.0);
                let mut cur = None;
                Table::new(&tid, &[]).columns(&mut saved.set, &defs).not_selectable().max_body(320.0).show(
                    ui,
                    order.len(),
                    &mut cur,
                    &mut |ui, pos, col, rect, _| {
                        let r = &rs.rules[order[pos]];
                        match ids[col].as_str() {
                            "priority" => cell_text(ui, rect, &r.priority.to_string(), pal::TEXT),
                            "name" => cell_text(ui, rect, &r.name, pal::TEXT),
                            "scope" => cell_text(ui, rect, &scope_summary(r), pal::TEXT),
                            _ => {
                                let mut c = cell_ui(ui, rect);
                                if ui_kit::small_bordered_button_enabled(&mut c, pos > 0, "Increase").clicked() {
                                    mv = Some((r.name.clone(), true));
                                }
                                if ui_kit::small_bordered_button_enabled(&mut c, pos + 1 < order.len(), "Decrease").clicked() {
                                    mv = Some((r.name.clone(), false));
                                }
                            }
                        }
                    },
                    &mut |_, _| {},
                );
                saved.end(ui);
                ui.add_space(6.0);
                if ui_kit::dialog_labels(ui, &["Close"]).is_some() {
                    open = false;
                }
            });
        if crate::app::DlgWin::take_cancel(ctx) {
            open = false;
        }
        if let Some((n, up)) = mv {
            changed |= self.rules_apply(id, |rs| move_priority(rs, &n, up));
        }
        if !open {
            sel.priorities = None;
        }
        changed
    }
}

fn toggle(set: &mut std::collections::HashSet<String>, key: &str) {
    if !set.remove(key) {
        set.insert(key.to_string());
    }
}
