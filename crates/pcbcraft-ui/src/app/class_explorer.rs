//! Object Class Explorer (Design > Classes): a window with the object class tree on the left (the
//! kinds of class, each with its classes and built-in classes) and, for the selected class, the
//! Non-Members and Members lists with filters and the move buttons. The window edits a copy of the
//! board's class setup (`ClassDraft`); OK writes it to the board as one undo step, Cancel drops it.
//! The model stores net and component classes; the other kinds are shown and marked "not supported yet".

use super::dialogs::DlgWin;
use super::*;
use crate::model::classes::{ClassDraft, ObjectClassKind};
use eframe::egui::{Color32, RichText};

/// The window's state. `doc` is the PCB it edits; `draft` is the working copy.
pub struct ClassExplorer {
    pub(super) doc: u64,
    pub(super) draft: ClassDraft,
    /// The selected class: its kind and name (a built-in class has an angle-bracket name).
    pub(super) sel: Option<(ObjectClassKind, String)>,
    pub(super) non_filter: String,
    pub(super) mem_filter: String,
    /// Selected rows of the two lists.
    pub(super) non_sel: Vec<String>,
    pub(super) mem_sel: Vec<String>,
    /// A class being renamed in the tree: kind, its name, and the text typed so far.
    pub(super) renaming: Option<(ObjectClassKind, String, String)>,
    pub(super) rename_focus: bool,
    pub(super) note: String,
}

/// How the window was closed with its footer buttons.
enum Footer {
    Ok,
    Cancel,
}

const NOTE_RED: Color32 = Color32::from_rgb(0xff, 0x9a, 0x7a);

/// Wildcard match of `text` against `pattern` (`*` any run, `?` one character), ignoring case.
/// An empty pattern matches everything.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.trim().to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    if p.is_empty() {
        return true;
    }
    let (mut pi, mut ti) = (0, 0);
    let (mut star, mut mark) = (None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

impl ClassExplorer {
    pub(super) fn new(doc: u64, p: &crate::model::Pcb) -> Self {
        ClassExplorer {
            doc,
            draft: ClassDraft::from_pcb(p),
            sel: None,
            non_filter: "*".into(),
            mem_filter: "*".into(),
            non_sel: vec![],
            mem_sel: vec![],
            renaming: None,
            rename_focus: false,
            note: String::new(),
        }
    }

    /// The window: tree on the left, the selected class's lists on the right, OK and Cancel below.
    fn body(&mut self, ui: &mut egui::Ui) -> Option<Footer> {
        let mut footer = None;
        let h = (ui.available_height() - 44.0).max(120.0);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(egui::vec2(280.0, h), egui::Layout::top_down(egui::Align::Min), |ui| self.tree(ui, h));
            ui.separator();
            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::top_down(egui::Align::Min), |ui| {
                self.editor(ui, h)
            });
        });
        ui.add_space(4.0);
        if !self.note.is_empty() {
            ui.colored_label(NOTE_RED, self.note.as_str());
        }
        ui.horizontal(|ui| {
            crate::ui_kit::fit_button_enabled(ui, false, "Component Class Generator...", &["Component Class Generator..."])
                .on_disabled_hover_text("Not supported yet");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                match ui_kit::dialog_labels(ui, &["OK", "Cancel"]) {
                    Some(0) => footer = Some(Footer::Ok),
                    Some(1) => footer = Some(Footer::Cancel),
                    _ => {}
                }
            });
        });
        footer
    }

    /// The object class tree: one heading per kind, its classes, then its built-in classes.
    fn tree(&mut self, ui: &mut egui::Ui, h: f32) {
        ui.label(ui_kit::bold_text("Object Classes"));
        egui::ScrollArea::vertical()
            .id_salt("ce_tree")
            .max_height(h - 22.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for kind in ObjectClassKind::ALL {
                    let mut names: Vec<String> = self.draft.class_names(kind).iter().map(|s| s.to_string()).collect();
                    names.sort_by_key(|n| n.to_lowercase());
                    let head =
                        egui::CollapsingHeader::new(RichText::new(kind.label()).color(if kind.supported() { ui_kit::pal::TEXT } else { ui_kit::pal::WEAK }))
                            .id_salt(("ce_kind", kind.key()))
                            .default_open(true)
                            .show(ui, |ui| {
                                for name in &names {
                                    self.class_row(ui, kind, name, false);
                                }
                                for name in kind.built_ins() {
                                    self.class_row(ui, kind, name, true);
                                }
                            });
                    head.header_response.context_menu(|ui| {
                        if kind.supported() {
                            if crate::ui_kit::fit_button(ui, "Add Class", &["Add Class", "Delete Class", "Rename Class"]).clicked() {
                                self.add_class(kind);
                                ui.close_menu();
                            }
                        } else {
                            crate::ui_kit::fit_button_enabled(ui, false, "Add Class", &["Add Class", "Delete Class", "Rename Class"]);
                        }
                    });
                    if !kind.supported() {
                        head.header_response.on_hover_text("Not supported yet");
                    }
                }
            });
    }

    /// One class row of the tree: a selectable label, renamed in place when `renaming` is it.
    pub(super) fn class_row(&mut self, ui: &mut egui::Ui, kind: ObjectClassKind, name: &str, built_in: bool) {
        if let Some((k, old, text)) = self.renaming.clone() {
            if k == kind && old == name {
                // Renamed in place: Enter or a click elsewhere commits, Escape drops the change.
                let mut typed = text;
                let r = ui.add(egui::TextEdit::singleline(&mut typed).desired_width(220.0));
                if std::mem::take(&mut self.rename_focus) {
                    r.request_focus();
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.renaming = None;
                } else if r.lost_focus() {
                    self.renaming = None;
                    self.commit_rename(kind, &old, &typed);
                } else {
                    self.renaming = Some((kind, old, typed));
                }
                return;
            }
        }
        let selected = self.sel.as_ref().is_some_and(|(k, n)| *k == kind && n == name);
        let r = ui.selectable_label(selected, name);
        if r.clicked() {
            self.sel = Some((kind, name.to_string()));
            self.non_sel.clear();
            self.mem_sel.clear();
        }
        if built_in || !kind.supported() {
            return;
        }
        r.context_menu(|ui| {
            if crate::ui_kit::fit_button(ui, "Add Class", &["Add Class", "Delete Class", "Rename Class"]).clicked() {
                self.add_class(kind);
                ui.close_menu();
            }
            let is_default = kind == ObjectClassKind::Net && name == crate::model::NetClass::DEFAULT;
            if ui.add_enabled(!is_default, egui::Button::new("Delete Class")).clicked() {
                self.delete_class(kind, name);
                ui.close_menu();
            }
            if ui.add_enabled(!is_default, egui::Button::new("Rename Class")).clicked() {
                self.renaming = Some((kind, name.to_string(), name.to_string()));
                self.rename_focus = true;
                ui.close_menu();
            }
        });
    }

    /// Adds an empty class of `kind` and starts renaming it in the tree.
    pub(super) fn add_class(&mut self, kind: ObjectClassKind) {
        let base = match kind {
            ObjectClassKind::Net => "New Net Class",
            _ => "New Component Class",
        };
        let name = self.draft.unused_name(kind, base);
        match self.draft.add_class(kind, &name) {
            Ok(name) => {
                self.note.clear();
                self.sel = Some((kind, name.clone()));
                self.renaming = Some((kind, name.clone(), name));
                self.rename_focus = true;
            }
            Err(e) => self.note = e,
        }
    }

    pub(super) fn commit_rename(&mut self, kind: ObjectClassKind, old: &str, new: &str) {
        match self.draft.rename_class(kind, old, new) {
            Ok(()) => {
                self.note.clear();
                if self.sel.as_ref().is_some_and(|(k, n)| *k == kind && n == old) {
                    self.sel = Some((kind, new.trim().to_string()));
                }
            }
            Err(e) => self.note = e,
        }
    }

    pub(super) fn delete_class(&mut self, kind: ObjectClassKind, name: &str) {
        match self.draft.remove_class(kind, name) {
            Ok(()) => {
                self.note.clear();
                if self.sel.as_ref().is_some_and(|(k, n)| *k == kind && n == name) {
                    self.sel = None;
                }
            }
            Err(e) => self.note = e,
        }
    }

    /// The selected class: its Non-Members and Members lists with filters and the move buttons.
    pub(super) fn editor(&mut self, ui: &mut egui::Ui, h: f32) {
        let Some((kind, name)) = self.sel.clone() else {
            ui.label("Select a class in the tree.");
            return;
        };
        ui.label(ui_kit::bold_text(format!("{}: {name}", kind.label())));
        if !kind.supported() {
            ui.colored_label(ui_kit::pal::WEAK, "Not supported yet.");
            return;
        }
        let built_in = ClassDraft::is_built_in(kind, &name);
        let members = self.draft.members(kind, &name);
        if built_in {
            ui.colored_label(ui_kit::pal::WEAK, "A built-in class: its members follow the board and cannot be edited.");
        }
        let Some(members) = members else {
            ui.colored_label(ui_kit::pal::WEAK, "The board does not list the members of this class.");
            return;
        };
        let editable = !built_in;
        let (non_shown, mem_shown) = self.shown_lists(kind, &name, &members);
        let default_net = kind == ObjectClassKind::Net && name == crate::model::NetClass::DEFAULT;

        let list_h = (h - 80.0).max(80.0);
        let col_w = ((ui.available_width() - 56.0) / 2.0).max(120.0);
        let mut command: Option<Move> = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.add(egui::TextEdit::singleline(&mut self.non_filter).desired_width(col_w).hint_text("Filter"));
                if let Some(n) = pick_list(ui, "ce_non", "Non-Members", &non_shown, &mut self.non_sel, list_h, None) {
                    command = editable.then_some(Move::AddOne(n));
                }
            });
            ui.vertical(|ui| {
                ui.add_space(list_h / 2.0 - 40.0);
                if let Some(m) = move_buttons(ui, editable, editable && !default_net, default_net, None) {
                    command = Some(m);
                }
            });
            ui.vertical(|ui| {
                ui.set_width(col_w);
                ui.add(egui::TextEdit::singleline(&mut self.mem_filter).desired_width(col_w).hint_text("Filter"));
                if let Some(n) = pick_list(ui, "ce_mem", "Members", &mem_shown, &mut self.mem_sel, list_h, None) {
                    command = (editable && !default_net).then_some(Move::RemoveOne(n));
                }
            });
        });
        if let Some(cmd) = command {
            self.run_move(kind, &name, cmd, &non_shown, &mem_shown);
        }
    }

    /// The Non-Members and Members of class `name` (its `members`) that the two filters let through. A built-in
    /// class lists no non-members: it cannot be edited.
    pub(super) fn shown_lists(&self, kind: ObjectClassKind, name: &str, members: &[String]) -> (Vec<String>, Vec<String>) {
        let non: Vec<String> = if ClassDraft::is_built_in(kind, name) {
            vec![]
        } else {
            self.draft.items(kind).into_iter().filter(|i| !members.contains(i)).collect()
        };
        let non_shown = non.into_iter().filter(|i| glob_match(&self.non_filter, i)).collect();
        let mem_shown = members.iter().filter(|i| glob_match(&self.mem_filter, i)).cloned().collect();
        (non_shown, mem_shown)
    }

    /// Moves names between the lists of class `name`: the picked ones, every shown one, or one (a double click).
    /// `non_shown` and `mem_shown` are the rows the filters show. The picks are cleared; a refusal is the note.
    pub(super) fn run_move(&mut self, kind: ObjectClassKind, name: &str, cmd: Move, non_shown: &[String], mem_shown: &[String]) {
        let result = match cmd {
            Move::AddAll => self.draft.add_members(kind, name, non_shown),
            Move::AddSel => self.draft.add_members(kind, name, &self.non_sel),
            Move::AddOne(n) => self.draft.add_members(kind, name, &[n]),
            Move::RemoveSel => self.draft.remove_members(kind, name, &self.mem_sel),
            Move::RemoveAll => self.draft.remove_members(kind, name, mem_shown),
            Move::RemoveOne(n) => self.draft.remove_members(kind, name, &[n]),
        };
        match result {
            Ok(()) => self.note.clear(),
            Err(e) => self.note = e,
        }
        self.non_sel.clear();
        self.mem_sel.clear();
    }
}

/// A move between the Non-Members and Members lists.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Move {
    /// The non-members the filter shows join the class.
    AddAll,
    /// The picked non-members join the class.
    AddSel,
    /// One non-member joins the class (a double click).
    AddOne(String),
    /// The picked members leave the class.
    RemoveSel,
    /// The members the filter shows leave the class.
    RemoveAll,
    /// One member leaves the class (a double click).
    RemoveOne(String),
}

/// The move buttons between the two lists: » and « move the picked rows, All » and « All every shown row.
/// `rects` (tests) gets the rect of each button under ("ce_move", label). Returns the move clicked.
pub(super) fn move_buttons(ui: &mut egui::Ui, can_add: bool, can_remove: bool, default_net: bool, rects: Option<&str>) -> Option<Move> {
    let mut out = None;
    let buttons = [
        ("»", Move::AddSel, can_add, "Move the picked non-members into the class"),
        (
            "«",
            Move::RemoveSel,
            can_remove,
            "Move the picked members out of the class (nets fall back to Default)",
        ),
        ("All »", Move::AddAll, can_add, "Move every non-member the filter shows into the class"),
        ("« All", Move::RemoveAll, can_remove, "Move every member the filter shows out of the class"),
    ];
    for (label, cmd, enabled, tip) in buttons {
        let b = ui.add_enabled(enabled, egui::Button::new(label).min_size(egui::vec2(48.0, 24.0)));
        if let Some(key) = rects {
            let r = b.rect;
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new((key, label)), r));
        }
        let b = if enabled {
            b.on_hover_text(tip)
        } else if default_net && can_add && matches!(cmd, Move::RemoveSel | Move::RemoveAll) {
            b.on_disabled_hover_text("Nets leave Default only by joining another net class")
        } else {
            b
        };
        if b.clicked() {
            out = Some(cmd);
        }
    }
    out
}

/// A list of names as a one-column table `h` px high, several rows picked: a click picks one, Ctrl/Cmd adds or
/// drops one, Shift picks the rows from the last picked one (`table::pick_rows`). `sel` holds the picked
/// names. `rects` (tests) gets the rect of each row under (key, row). Returns the name double-clicked, if any.
pub(super) fn pick_list(
    ui: &mut egui::Ui,
    id: &str,
    title: &'static str,
    items: &[String],
    sel: &mut Vec<String>,
    h: f32,
    rects: Option<&str>,
) -> Option<String> {
    use crate::ui_kit::table::{cell_text, Col, Table};
    let mut picks: Vec<usize> = sel.iter().filter_map(|s| items.iter().position(|i| i == s)).collect();
    let cols = [Col::new(title, 100.0)];
    let mut none = None;
    let mut double: Option<usize> = None;
    Table::new(id, &cols).height(h).multi_select(&mut picks).show(
        ui,
        items.len(),
        &mut none,
        &mut |ui, n, _, rect, on| {
            if let Some(key) = rects {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new((key, n)), rect));
            }
            cell_text(ui, rect, &items[n], if on { Color32::WHITE } else { ui_kit::pal::TEXT });
        },
        &mut |n, r| {
            if r.double_clicked() {
                double = Some(n);
            }
        },
    );
    *sel = picks.iter().filter_map(|&p| items.get(p).cloned()).collect();
    double.and_then(|n| items.get(n).cloned())
}

impl WorkbenchApp {
    /// Opens the Object Class Explorer for the active PCB (Design > Classes).
    pub(super) fn open_class_explorer(&mut self) {
        let Some(id) = self.active else { return };
        if let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc(&self.ws, id) {
            let ex = ClassExplorer::new(id, p);
            self.dialog = Some(Dialog::ClassExplorer(Box::new(ex)));
        }
    }

    /// Draws the window; returns whether it stays open.
    pub(super) fn class_explorer_ui(&mut self, ctx: &egui::Context, ex: &mut ClassExplorer) -> bool {
        let shot = self.shot_path.is_some();
        let mut footer = None;
        DlgWin::new("Object Class Explorer", shot)
            .size([940.0, 640.0])
            .embedded_size([940.0, 640.0])
            .min_size([700.0, 440.0])
            .show(ctx, |ui| {
                footer = ex.body(ui);
            });
        match footer {
            Some(Footer::Cancel) => false,
            Some(Footer::Ok) => self.apply_class_explorer(ex),
            None => true,
        }
    }

    /// Writes the draft to the board as one undo step. Returns true to keep the window open (the
    /// draft could not be applied; the message is shown in it).
    pub(super) fn apply_class_explorer(&mut self, ex: &mut ClassExplorer) -> bool {
        let id = ex.doc;
        self.state(id);
        let Some(Document { kind: DocKind::Pcb(p), .. }) = find_doc_mut(&mut self.ws, id) else {
            return false;
        };
        if ClassDraft::from_pcb(p) == ex.draft {
            return false;
        }
        let mut next = p.clone();
        match next.apply_class_draft(&ex.draft) {
            Ok(()) => {
                let st = self.states.get_mut(&id).unwrap();
                pcb::push_undo(p, &mut st.pcb);
                *p = next;
                st.modified = true;
                st.pcb.edit_gen += 1;
                false
            }
            Err(e) => {
                ex.note = e;
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::glob_match;

    #[test]
    fn wildcards_match_names() {
        assert!(glob_match("*", "anything"));
        assert!(glob_match("", "anything"));
        assert!(glob_match("LCD_*", "lcd_d0"), "case is ignored");
        assert!(glob_match("LCD_D?", "LCD_D1"));
        assert!(!glob_match("LCD_D?", "LCD_D12"));
        assert!(glob_match("*_D*1", "LCD_D11"));
        assert!(!glob_match("x*", "LCD_D0"));
    }
}
