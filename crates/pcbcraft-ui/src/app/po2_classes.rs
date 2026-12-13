//! The Classes page of the new Project Options window, laid out like the
//! Power Ports & Directives window: the kind and board choice on top; on the left the table of the classes down
//! to the bottom, with New above it, a double click on a name to rename it in place and the X of each row to
//! delete it (none on the built-in classes); on the right the Non-Members and Members of the selected class
//! side by side (filters above, several rows picked with Shift and Ctrl/Cmd), the move buttons between them, and
//! "Add Selection", which puts the nets or components selected in the open board into the class. It uses the
//! Object Class Explorer's draft and moves (`class_explorer.rs`). The edits wait in the window's draft until OK
//! writes them, one undo step per board.
use super::class_explorer::{move_buttons, pick_list, ClassExplorer, Move};
use super::project_options2::Po2State;
use super::*;
use crate::model::classes::{ClassDraft, ObjectClassKind};
use crate::pcb::PcbSel;
use crate::power_ports::{rename_end, RenameEnd};
use crate::ui_kit::table::{cell_table, clipped_cell, ColumnDef, TextOpts};
use crate::ui_kit::{self, pal, Icon};

/// Colour of the messages of the page (the same red as the Object Class Explorer).
const NOTE_RED: egui::Color32 = egui::Color32::from_rgb(0xff, 0x9a, 0x7a);

/// Names of the nets or components of a board that the selection `sel` holds, for `kind`: the nets of the
/// selected tracks, vias and footprints, or the designators of the selected footprints.
pub fn selection_names(kind: ObjectClassKind, pcb: &crate::model::Pcb, sel: &[PcbSel]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut push = |name: String| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    for s in sel {
        match (kind, *s) {
            (ObjectClassKind::Net, PcbSel::Track(i)) | (ObjectClassKind::Net, PcbSel::TrackSeg(i, _)) => {
                if let Some(n) = pcb.tracks.get(i).and_then(|t| pcb.net(t.net)) {
                    push(n.name.clone());
                }
            }
            (ObjectClassKind::Net, PcbSel::Via(i)) => {
                if let Some(n) = pcb.vias.get(i).and_then(|v| pcb.net(v.net)) {
                    push(n.name.clone());
                }
            }
            (ObjectClassKind::Net, PcbSel::Fp(i)) => {
                if let Some(f) = pcb.footprints.get(i) {
                    for (_, id) in &f.pad_nets {
                        if let Some(n) = pcb.net(*id).filter(|_| *id != crate::model::NetId::NONE) {
                            push(n.name.clone());
                        }
                    }
                }
            }
            (ObjectClassKind::Component, PcbSel::Fp(i)) | (ObjectClassKind::Component, PcbSel::Pad(i, _)) => {
                if let Some(f) = pcb.footprints.get(i) {
                    push(f.designator.clone());
                }
            }
            _ => {}
        }
    }
    out
}

impl WorkbenchApp {
    /// The Classes page (see the module comment).
    pub(super) fn po2_classes(&mut self, ui: &mut egui::Ui, st: &mut Po2State) {
        let selection = |doc: u64| self.selection_of_board(doc);
        classes_page(ui, st, &selection);
    }

    /// The selection of board `doc` when it is the open document: the selected objects, the primary one first.
    fn selection_of_board(&self, doc: u64) -> Option<Vec<PcbSel>> {
        if self.active != Some(doc) {
            return None;
        }
        let pcb = &self.states.get(&doc)?.pcb;
        if pcb.multi.is_empty() {
            Some(vec![pcb.sel])
        } else {
            Some(pcb.multi.clone())
        }
    }
}

/// Width of the class table on the left.
const CLASS_W: f32 = 270.0;
/// Width of the column of move buttons between the two net lists.
const MOVE_W: f32 = 56.0;
/// Room kept under the columns for the page's message line.
const NOTE_H: f32 = 22.0;

/// The id of the in-place name field of a class row (double click to rename).
fn rename_id() -> egui::Id {
    egui::Id::new("po2_class_rename")
}

/// The context key under which the page keeps the rect of a part (tests click them): ("po2_cls", part, row).
fn keep_rect(ui: &egui::Ui, part: &str, row: usize, r: egui::Rect) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("po2_cls", part, row)), r));
}

/// Whether a class can be renamed and deleted: not a built-in class, not the Default net class.
fn editable_class(kind: ObjectClassKind, name: &str) -> bool {
    !ClassDraft::is_built_in(kind, name) && !(kind == ObjectClassKind::Net && name == crate::model::NetClass::DEFAULT)
}

/// The page. `selection(board)` gives the objects selected in a board when it is open (for Add Selection).
pub(super) fn classes_page(ui: &mut egui::Ui, st: &mut Po2State, selection: &dyn Fn(u64) -> Option<Vec<PcbSel>>) {
    let boards: Vec<(u64, String)> = st
        .draft
        .docs
        .iter()
        .filter(|d| matches!(d.kind, DocKind::Pcb(_)))
        .map(|d| (d.id, d.name.clone()))
        .collect();
    if boards.is_empty() {
        ui.weak("This project has no board, so it has no classes yet.");
        return;
    }
    if !boards.iter().any(|b| b.0 == st.class_board) {
        st.class_board = boards[0].0;
    }
    let kinds: Vec<ObjectClassKind> = ObjectClassKind::ALL.iter().copied().filter(|k| k.supported()).collect();
    if !kinds.contains(&st.class_kind) {
        st.class_kind = kinds[0];
    }
    // The kind and board choice, one row above both columns.
    ui.horizontal(|ui| {
        let kind = st.class_kind;
        ui.label("Kind");
        ui_kit::combo(ui, "po2_ckind", kind.label(), ui_kit::ComboW::Medium, |ui| {
            for k in &kinds {
                if ui.selectable_label(*k == kind, k.label()).clicked() {
                    st.class_kind = *k;
                    st.class_sel = None;
                }
            }
        });
        if boards.len() > 1 {
            let board = st.class_board;
            let name = boards.iter().find(|b| b.0 == board).map(|b| b.1.clone()).unwrap_or_default();
            ui.add_space(12.0);
            ui.label("Board");
            ui_kit::combo(ui, "po2_cboard", name, ui_kit::ComboW::Medium, |ui| {
                for (id, n) in &boards {
                    if ui.selectable_label(*id == board, n).clicked() {
                        st.class_board = *id;
                        st.class_sel = None;
                    }
                }
            });
        }
    });
    ui.add_space(4.0);
    let board = st.class_board;
    let kind = st.class_kind;
    let Some(pcb) = st.draft.docs.iter().find(|d| d.id == board).and_then(|d| match &d.kind {
        DocKind::Pcb(p) => Some(p),
        _ => None,
    }) else {
        return;
    };
    // The explorer of the board: made from the draft's board the first time the page shows it.
    let ex = st.classes.entry(board).or_insert_with(|| ClassExplorer::new(board, pcb));
    // The board's classes of the kind first, then the built-in ones.
    let mut names: Vec<String> = ex.draft.class_names(kind).iter().map(|s| s.to_string()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.extend(kind.built_ins().iter().map(|s| s.to_string()));
    // A class is always selected while there is one, so the lists on the right are never empty for nothing.
    if !st.class_sel.as_ref().is_some_and(|n| names.contains(n)) {
        st.class_sel = names.first().cloned();
    }
    ex.sel = st.class_sel.clone().map(|n| (kind, n));

    let h = (ui.available_height() - NOTE_H).max(120.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(CLASS_W, h), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(CLASS_W);
            class_column(ui, ex, kind, &names, &mut st.class_sel, h);
        });
        ui.separator();
        ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), h), egui::Layout::top_down(egui::Align::Min), |ui| {
            member_columns(ui, ex, kind, pcb, || selection(board), h);
        });
    });
    if !ex.note.is_empty() {
        ui.colored_label(NOTE_RED, ex.note.as_str());
    } else if !st.note.is_empty() {
        ui.colored_label(NOTE_RED, st.note.as_str());
    } else {
        ui.colored_label(pal::WEAK, "Object classes of the other kinds are not supported yet.");
    }
}

/// The left column: New, then the table of the classes (Name, Members, X) down to the bottom. A double click on a
/// class renames it in place (Enter or a click elsewhere keeps the name, Escape drops it); the X deletes it. The
/// built-in classes and the Default net class have neither.
fn class_column(ui: &mut egui::Ui, ex: &mut ClassExplorer, kind: ObjectClassKind, names: &[String], class_sel: &mut Option<String>, h: f32) {
    let top = ui.cursor().top();
    ui.horizontal(|ui| {
        let b = ui_kit::fit_button_enabled(ui, kind.supported(), "New", &["New"]).on_hover_text("Add a class and name it");
        keep_rect(ui, "new", 0, b.rect);
        if b.clicked() {
            ex.add_class(kind);
            if let Some((_, n)) = &ex.sel {
                *class_sel = Some(n.clone());
            }
        }
    });
    ui.add_space(4.0);
    let th = (h - (ui.cursor().top() - top)).max(60.0);
    let members: Vec<String> = names
        .iter()
        .map(|n| ex.draft.members(kind, n).map(|m| m.len().to_string()).unwrap_or_else(|| "-".into()))
        .collect();
    let defs = [
        ColumnDef::new("name", "Name", true, 170.0),
        ColumnDef::new("members", "Members", true, 64.0),
        ColumnDef::new("x", "", true, 28.0).locked(),
    ];
    let mut sel = class_sel.as_ref().and_then(|n| names.iter().position(|x| x == n));
    let mut renaming = ex.renaming.take().filter(|(k, _, _)| *k == kind);
    let focus = std::mem::take(&mut ex.rename_focus);
    let mut start_rename: Option<usize> = None;
    let mut commit: Option<(String, String)> = None;
    let mut cancel = false;
    let mut delete: Option<usize> = None;
    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let weak = ui.visuals().weak_text_color();
    let changed = {
        let mut cell = |ui: &mut egui::Ui, n: usize, cid: &str, rect: egui::Rect, on: bool| {
            let name = &names[n];
            let editable = editable_class(kind, name);
            match cid {
                "name" => {
                    keep_rect(ui, "row", n, rect);
                    if renaming.as_ref().is_some_and(|(_, old, _)| old == name) {
                        let Some((_, _, buf)) = renaming.as_mut() else { return };
                        let edit = ui.put(rect.shrink2(egui::vec2(2.0, 1.0)), egui::TextEdit::singleline(buf).id(rename_id()));
                        if focus {
                            edit.request_focus();
                        }
                        match rename_end(enter, escape, edit.lost_focus()) {
                            RenameEnd::Commit => commit = Some((name.clone(), buf.clone())),
                            RenameEnd::Cancel => cancel = true,
                            RenameEnd::Keep => {}
                        }
                    } else {
                        let col = if on {
                            egui::Color32::WHITE
                        } else if !ClassDraft::is_built_in(kind, name) {
                            pal::TEXT
                        } else {
                            weak
                        };
                        clipped_cell(ui, rect, name, col);
                    }
                }
                "members" => clipped_cell(ui, rect, &members[n], if on { egui::Color32::WHITE } else { weak }),
                _ => {
                    if !editable {
                        return;
                    }
                    // ICON: a dedicated delete glyph; the close cross stands in for it (as in the Power Ports window).
                    let r = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 16.0));
                    keep_rect(ui, "x", n, r);
                    // No hover text: egui's tooltip opens under the pointer and takes the press meant for the cross.
                    let resp = ui.interact(r, egui::Id::new(("po2_class_x", n)), egui::Sense::click());
                    ui_kit::paint_icon(ui.painter(), r, Icon::Close);
                    if resp.clicked() {
                        delete = Some(n);
                    }
                }
            }
        };
        let mut on_row = |n: usize, resp: &egui::Response| {
            if resp.double_clicked() && editable_class(kind, &names[n]) {
                start_rename = Some(n);
            }
        };
        cell_table(ui, "po2_classes", &defs, names.len(), &mut sel, TextOpts::filling(th), &mut cell, &mut on_row)
    };
    ex.renaming = renaming;
    if cancel {
        ex.renaming = None;
    }
    if let Some((old, typed)) = commit {
        ex.renaming = None;
        ex.commit_rename(kind, &old, &typed);
        if let Some((_, n)) = &ex.sel {
            *class_sel = Some(n.clone());
        }
    }
    if let Some(n) = start_rename {
        *class_sel = Some(names[n].clone());
        ex.renaming = Some((kind, names[n].clone(), names[n].clone()));
        ex.rename_focus = true;
    } else if changed {
        if let Some(n) = sel {
            if class_sel.as_deref() != Some(names[n].as_str()) {
                *class_sel = Some(names[n].clone());
                ex.non_sel.clear();
                ex.mem_sel.clear();
            }
        }
    }
    if let Some(n) = delete {
        ex.renaming = None;
        ex.delete_class(kind, &names[n]);
        if class_sel.as_deref() == Some(names[n].as_str()) {
            *class_sel = None;
        }
    }
    ex.sel = class_sel.clone().map(|n| (kind, n));
}

/// The right side: the class's name and Add Selection, then the Non-Members and Members side by side (a filter
/// above each), with the move buttons between them. A double click on a row moves it to the other list.
fn member_columns(
    ui: &mut egui::Ui,
    ex: &mut ClassExplorer,
    kind: ObjectClassKind,
    pcb: &crate::model::Pcb,
    selection: impl Fn() -> Option<Vec<PcbSel>>,
    h: f32,
) {
    let top = ui.cursor().top();
    let Some((_, name)) = ex.sel.clone() else {
        ui.weak("Select a class on the left.");
        return;
    };
    let built_in = ClassDraft::is_built_in(kind, &name);
    let editable = !built_in;
    ui.horizontal(|ui| {
        ui.label(ui_kit::bold_text(format!("{}: {name}", kind.label())));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let b = ui_kit::fit_button_enabled(ui, editable, "Add Selection", &["Add Selection"])
                .on_hover_text("Put the objects selected in the open board into the class");
            if b.clicked() {
                match selection() {
                    Some(list) => {
                        let names = selection_names(kind, pcb, &list);
                        if names.is_empty() {
                            ex.note = "Nothing of this kind is selected in the board.".into();
                        } else if let Err(e) = ex.draft.add_members(kind, &name, &names) {
                            ex.note = e;
                        } else {
                            ex.note.clear();
                        }
                    }
                    None => ex.note = "Open this board to add its selection.".into(),
                }
            }
        });
    });
    if built_in {
        ui.colored_label(pal::WEAK, "A built-in class: its members follow the board and cannot be edited.");
    }
    let Some(members) = ex.draft.members(kind, &name) else {
        ui.colored_label(pal::WEAK, "The board does not list the members of this class.");
        return;
    };
    let (non_shown, mem_shown) = ex.shown_lists(kind, &name, &members);
    let default_net = kind == ObjectClassKind::Net && name == crate::model::NetClass::DEFAULT;
    let can_remove = editable && !default_net;
    let col_w = ((ui.available_width() - MOVE_W - 2.0 * ui.spacing().item_spacing.x) / 2.0).max(120.0);
    let filter_h = ui.spacing().interact_size.y + ui.spacing().item_spacing.y;
    let list_h = (h - (ui.cursor().top() - top) - filter_h).max(80.0);
    let mut command: Option<Move> = None;
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(col_w);
            ui.add(
                egui::TextEdit::singleline(&mut ex.non_filter)
                    .desired_width(col_w)
                    .hint_text("Filter (* and ?)"),
            );
            if let Some(n) = pick_list(ui, "po2_cl_non", "Non-Members", &non_shown, &mut ex.non_sel, list_h, Some("po2_cls_non")) {
                command = editable.then_some(Move::AddOne(n));
            }
        });
        ui.vertical(|ui| {
            ui.set_width(MOVE_W);
            ui.add_space((list_h / 2.0 - 40.0).max(0.0));
            if let Some(m) = move_buttons(ui, editable, can_remove, default_net, Some("po2_cls_move")) {
                command = Some(m);
            }
        });
        ui.vertical(|ui| {
            ui.set_width(col_w);
            ui.add(
                egui::TextEdit::singleline(&mut ex.mem_filter)
                    .desired_width(col_w)
                    .hint_text("Filter (* and ?)"),
            );
            if let Some(n) = pick_list(ui, "po2_cl_mem", "Members", &mem_shown, &mut ex.mem_sel, list_h, Some("po2_cls_mem")) {
                command = can_remove.then_some(Move::RemoveOne(n));
            }
        });
    });
    if let Some(cmd) = command {
        ex.run_move(kind, &name, cmd, &non_shown, &mem_shown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::project_options2::PAGE_CLASSES;

    const SCREEN: [f32; 2] = [820.0, 520.0];

    /// The demo project's window on the Classes page, with the net class Fast (no members) in the board's draft.
    fn state() -> Po2State {
        let p = crate::model::demo_workspace()
            .projects
            .into_iter()
            .find(|p| p.docs.iter().any(|d| matches!(d.kind, DocKind::Pcb(_))))
            .unwrap();
        let mut st = Po2State::new(&p, PAGE_CLASSES, 0);
        let board = st.class_board;
        let Some(DocKind::Pcb(pcb)) = st.draft.docs.iter().find(|d| d.id == board).map(|d| &d.kind) else {
            panic!("a board")
        };
        let mut pcb = pcb.clone();
        for n in ["N1", "N2", "N3", "N4"] {
            pcb.add_net(n, crate::model::NetClass::DEFAULT);
        }
        let mut ex = ClassExplorer::new(board, &pcb);
        ex.draft.add_class(ObjectClassKind::Net, "Fast").unwrap();
        st.classes.insert(board, ex);
        st
    }

    fn ex(st: &Po2State) -> &ClassExplorer {
        &st.classes[&st.class_board]
    }

    fn names(st: &Po2State) -> Vec<String> {
        ex(st).draft.class_names(ObjectClassKind::Net).iter().map(|s| s.to_string()).collect()
    }

    fn members(st: &Po2State, class: &str) -> Vec<String> {
        ex(st).draft.members(ObjectClassKind::Net, class).unwrap()
    }

    /// One frame, `dt` seconds after the last one (a pause longer than the double-click time keeps two clicks apart).
    fn frame_dt(ctx: &egui::Context, st: &mut Po2State, events: Vec<egui::Event>, modifiers: egui::Modifiers, dt: f64) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(SCREEN[0], SCREEN[1]));
        let time = Some(ctx.input(|i| i.time) + dt);
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                modifiers,
                time,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| classes_page(ui, st, &|_| None));
            },
        );
    }

    fn frame_mods(ctx: &egui::Context, st: &mut Po2State, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        frame_dt(ctx, st, events, modifiers, 1.0 / 60.0);
    }

    fn frame(ctx: &egui::Context, st: &mut Po2State, events: Vec<egui::Event>) {
        frame_mods(ctx, st, events, egui::Modifiers::NONE);
    }

    fn press(at: egui::Pos2, down: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers,
        }
    }

    fn click_mods(ctx: &egui::Context, st: &mut Po2State, p: egui::Pos2, m: egui::Modifiers) {
        frame_dt(ctx, st, vec![egui::Event::PointerMoved(p)], m, 1.0);
        frame_mods(ctx, st, vec![press(p, true, m)], m);
        frame_mods(ctx, st, vec![press(p, false, m)], m);
        frame(ctx, st, vec![]);
    }

    fn click(ctx: &egui::Context, st: &mut Po2State, p: egui::Pos2) {
        click_mods(ctx, st, p, egui::Modifiers::NONE);
    }

    fn double_click(ctx: &egui::Context, st: &mut Po2State, p: egui::Pos2) {
        let m = egui::Modifiers::NONE;
        frame_dt(ctx, st, vec![egui::Event::PointerMoved(p)], m, 1.0);
        frame(ctx, st, vec![press(p, true, m), press(p, false, m), press(p, true, m), press(p, false, m)]);
        frame(ctx, st, vec![]);
        frame(ctx, st, vec![]);
    }

    /// The rect a part was drawn in last frame (see `keep_rect`; the net lists keep theirs under their own key).
    fn rect(ctx: &egui::Context, part: &str, row: usize) -> Option<egui::Rect> {
        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("po2_cls", part, row))))
    }

    fn list_row(ctx: &egui::Context, key: &str, row: usize) -> egui::Pos2 {
        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new((key, row))))
            .unwrap_or_else(|| panic!("{key} row {row}"))
            .center()
    }

    fn move_button(ctx: &egui::Context, label: &str) -> egui::Pos2 {
        ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::new(("po2_cls_move", label)))).unwrap().center()
    }

    /// Row of class `name` in the table (user classes sorted, then the built-ins).
    fn row_of(st: &Po2State, name: &str) -> usize {
        let mut n = names(st);
        n.sort_by_key(|x| x.to_lowercase());
        n.extend(ObjectClassKind::Net.built_ins().iter().map(|s| s.to_string()));
        n.iter().position(|x| x == name).unwrap()
    }

    fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        ui_kit::setup_fonts(&ctx);
        ctx
    }

    #[test]
    fn new_adds_a_class_and_starts_its_rename() {
        let ctx = ctx();
        let mut st = state();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![]);
        let before = names(&st).len();
        click(&ctx, &mut st, rect(&ctx, "new", 0).unwrap().center());
        assert_eq!(names(&st).len(), before + 1);
        assert!(names(&st).contains(&"New Net Class".to_string()));
        assert_eq!(st.class_sel.as_deref(), Some("New Net Class"), "the new class is selected");
        assert!(ex(&st).renaming.is_some(), "and its name is open for typing");
    }

    #[test]
    fn a_double_click_renames_in_place_and_escape_drops_it() {
        let ctx = ctx();
        let mut st = state();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![]);
        let at = rect(&ctx, "row", row_of(&st, "Fast")).unwrap().center();
        double_click(&ctx, &mut st, at);
        assert_eq!(ex(&st).renaming.as_ref().map(|r| r.1.as_str()), Some("Fast"), "the row is renamed in place");
        assert!(ctx.memory(|m| m.has_focus(rename_id())), "the name field has the keyboard");
        frame(&ctx, &mut st, vec![egui::Event::Text("er".into())]);
        frame(
            &ctx,
            &mut st,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        frame(&ctx, &mut st, vec![]);
        assert!(ex(&st).renaming.is_none());
        assert!(names(&st).contains(&"Faster".to_string()), "renamed: {:?}", names(&st));
        assert_eq!(st.class_sel.as_deref(), Some("Faster"));
        // Escape drops a rename
        let at = rect(&ctx, "row", row_of(&st, "Faster")).unwrap().center();
        double_click(&ctx, &mut st, at);
        frame(&ctx, &mut st, vec![egui::Event::Text("X".into())]);
        frame(
            &ctx,
            &mut st,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        frame(&ctx, &mut st, vec![]);
        assert!(ex(&st).renaming.is_none());
        assert!(names(&st).contains(&"Faster".to_string()), "Escape kept the name: {:?}", names(&st));
    }

    #[test]
    fn built_in_classes_and_default_cannot_be_renamed_or_deleted() {
        let ctx = ctx();
        let mut st = state();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![]);
        let all = row_of(&st, "<All Nets>");
        let default = row_of(&st, "Default");
        assert!(rect(&ctx, "x", all).is_none(), "no X on a built-in class");
        assert!(rect(&ctx, "x", default).is_none(), "no X on Default");
        assert!(rect(&ctx, "x", row_of(&st, "Fast")).is_some(), "a user class has its X");
        double_click(&ctx, &mut st, rect(&ctx, "row", all).unwrap().center());
        assert!(ex(&st).renaming.is_none(), "a built-in class is not renamed");
        double_click(&ctx, &mut st, rect(&ctx, "row", default).unwrap().center());
        assert!(ex(&st).renaming.is_none(), "Default is not renamed");
    }

    #[test]
    fn the_x_deletes_a_class() {
        let ctx = ctx();
        let mut st = state();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![]);
        let x = rect(&ctx, "x", row_of(&st, "Fast")).unwrap().center();
        click(&ctx, &mut st, x);
        assert!(!names(&st).contains(&"Fast".to_string()), "deleted: {:?}", names(&st));
        assert!(st.class_sel.is_some(), "another class is selected");
    }

    /// Selects Fast (no members): every net of the board is a non-member.
    fn on_fast(ctx: &egui::Context) -> (Po2State, Vec<String>) {
        let mut st = state();
        st.class_sel = Some("Fast".into());
        frame(ctx, &mut st, vec![]);
        frame(ctx, &mut st, vec![]);
        let nets = ex(&st).draft.items(ObjectClassKind::Net);
        assert!(nets.len() >= 3, "the demo board has three nets or more");
        (st, nets)
    }

    #[test]
    fn shift_picks_a_range_and_ctrl_toggles_one_row() {
        let ctx = ctx();
        let (mut st, nets) = on_fast(&ctx);
        click(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 0));
        assert_eq!(ex(&st).non_sel, vec![nets[0].clone()]);
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        click_mods(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 2), shift);
        let mut picked = ex(&st).non_sel.clone();
        picked.sort();
        let mut want = nets[..3].to_vec();
        want.sort();
        assert_eq!(picked, want, "Shift picks the rows between");
        let cmd = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        click_mods(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 1), cmd);
        assert!(!ex(&st).non_sel.contains(&nets[1]), "Ctrl/Cmd drops a picked row");
        assert_eq!(ex(&st).non_sel.len(), 2);
        click_mods(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 1), cmd);
        assert!(ex(&st).non_sel.contains(&nets[1]), "and adds it back");
    }

    #[test]
    fn move_right_and_left_change_the_draft_members() {
        let ctx = ctx();
        let (mut st, nets) = on_fast(&ctx);
        click(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 0));
        let cmd = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        click_mods(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 2), cmd);
        click(&ctx, &mut st, move_button(&ctx, "»"));
        let mut m = members(&st, "Fast");
        m.sort();
        let mut want = vec![nets[0].clone(), nets[2].clone()];
        want.sort();
        assert_eq!(m, want, "» moves the picked nets into the class");
        assert!(ex(&st).non_sel.is_empty());
        // « moves the picked member back out (to Default)
        click(&ctx, &mut st, list_row(&ctx, "po2_cls_mem", 0));
        let out = ex(&st).mem_sel[0].clone();
        click(&ctx, &mut st, move_button(&ctx, "«"));
        assert_eq!(members(&st, "Fast").len(), 1);
        assert!(!members(&st, "Fast").contains(&out));
        assert!(members(&st, "Default").contains(&out), "a net that leaves falls back to Default");
        // a double click moves one net
        double_click(&ctx, &mut st, list_row(&ctx, "po2_cls_non", 0));
        assert_eq!(members(&st, "Fast").len(), 2, "a double click on a non-member moves it in");
        double_click(&ctx, &mut st, list_row(&ctx, "po2_cls_mem", 0));
        assert_eq!(members(&st, "Fast").len(), 1, "a double click on a member moves it out");
        // the project is not touched: the edits stay in the window's draft
        assert!(st.draft.docs.iter().all(|d| match &d.kind {
            DocKind::Pcb(p) => !p.net_classes.iter().any(|c| c.name == "Fast"),
            _ => true,
        }));
    }
}
