//! Sheet template document: the paper, the frame and the title block
//! that the project's schematic sheets draw. Top: the Configuration bar (Save to Library and Load from
//! Library, as the stack-up has them). Then the tool bar, the canvas (the block on a grid, with the tools of
//! `view_template_canvas`) and the Properties panel (`view_template_props`). Each change is one undo step;
//! the history is kept per thread, so the MCP tools of `mcp_usheettpl` share it with this editor.

use super::library_bar::{self, LibAction};
use super::*;
use crate::model::{DocKind, Document, FrameStyle, SheetTemplate};
use crate::project::library_store::{self as store, StoreKind};
use crate::project::store_ops;
use crate::sheet::title_block::{self as tb, TbSource};
use eframe::egui::{self, vec2, Color32};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};

#[path = "view_template_canvas.rs"]
mod canvas;
#[path = "view_template_multi.rs"]
mod multi;
#[path = "view_template_props.rs"]
mod props;

/// Undo steps kept per template.
const MAX_UNDO: usize = 100;
/// Width of the Properties panel, beside the canvas.
const PROPS_W: f32 = 340.0;
/// Least and most width of the Properties panel (dragged by its edge).
const PROPS_MIN_W: f32 = 260.0;
const PROPS_MAX_W: f32 = 620.0;
const DESK: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
const PAPER: Color32 = Color32::from_rgb(0xff, 0xfc, 0xf0);
const INK: Color32 = Color32::from_rgb(0x30, 0x30, 0x30);
const SELECT: Color32 = Color32::from_rgb(0x00, 0xa0, 0x40);

/// Undo and redo snapshots of one template document.
#[derive(Clone, Default)]
pub(crate) struct TplHistory {
    pub undo: Vec<SheetTemplate>,
    pub redo: Vec<SheetTemplate>,
}

thread_local! {
    static HIST: RefCell<HashMap<u64, TplHistory>> = RefCell::new(HashMap::new());
    /// The elements on the clipboard (Edit > Copy / Cut, Ctrl/Cmd+C / X); shared by every template.
    static CLIP: RefCell<Option<multi::TplClip>> = const { RefCell::new(None) };
    /// Edit-menu clipboard commands waiting for the template's canvas (run in its next draw).
    static CLIP_REQ: RefCell<Vec<(u64, ClipCmd)>> = const { RefCell::new(Vec::new()) };
    /// Number of selected elements per template, as the view left it (the Edit menu reads it).
    static SEL_COUNT: RefCell<HashMap<u64, usize>> = RefCell::new(HashMap::new());
}

/// Egui memory key: the pass in which the canvas took a clipboard key, so the app does not take the same event again.
const KEY_PASS: &str = "sheet_template_clip_key_pass";

/// A clipboard command on the template's selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClipCmd {
    Copy,
    Cut,
    Paste,
}

/// An Edit-menu clipboard command for template `id` (the app's Copy, Cut or Paste while a template is open). The
/// canvas runs it in its next draw; nothing when the canvas already took the same key in this pass.
pub(crate) fn menu_clip(ctx: &egui::Context, id: u64, cmd: ClipCmd) {
    let pass = ctx.cumulative_pass_nr();
    if ctx.data(|d| d.get_temp::<u64>(egui::Id::new(KEY_PASS))) == Some(pass) {
        return;
    }
    CLIP_REQ.with(|r| r.borrow_mut().push((id, cmd)));
    ctx.request_repaint();
}

/// (has a selection, has something on the clipboard) of template `id`, for the Edit menu.
pub(crate) fn clip_state(id: u64) -> (bool, bool) {
    let sel = SEL_COUNT.with(|s| s.borrow().get(&id).copied().unwrap_or(0) > 0);
    (sel, CLIP.with(|c| c.borrow().is_some()))
}

/// The next Edit-menu command for template `id`, if one is waiting.
fn take_request(id: u64) -> Option<ClipCmd> {
    CLIP_REQ.with(|r| {
        let mut r = r.borrow_mut();
        let at = r.iter().position(|(i, _)| *i == id)?;
        Some(r.remove(at).1)
    })
}

/// Records `before` (the template before a change) as one undo step of document `id`; clears redo.
pub(crate) fn record(id: u64, before: SheetTemplate) {
    HIST.with(|h| {
        let mut h = h.borrow_mut();
        let e = h.entry(id).or_default();
        e.undo.push(before);
        if e.undo.len() > MAX_UNDO {
            e.undo.remove(0);
        }
        e.redo.clear();
    });
}

/// One undo (`back`) or redo step on `tpl` (the current template). False when there is none.
pub(crate) fn step(id: u64, tpl: &mut SheetTemplate, back: bool) -> bool {
    HIST.with(|h| {
        let mut h = h.borrow_mut();
        let e = h.entry(id).or_default();
        let (from, to) = if back { (&mut e.undo, &mut e.redo) } else { (&mut e.redo, &mut e.undo) };
        match from.pop() {
            Some(prev) => {
                to.push(std::mem::replace(tpl, prev));
                true
            }
            None => false,
        }
    })
}

/// (can undo, can redo) of document `id`.
pub(super) fn history_flags(id: u64) -> (bool, bool) {
    HIST.with(|h| h.borrow().get(&id).map_or((false, false), |e| (!e.undo.is_empty(), !e.redo.is_empty())))
}

/// Moves the pending run of edits (the template before it) into the undo history.
fn commit(id: u64, view: &mut TplView) {
    if let Some(before) = view.pending.take() {
        record(id, before);
    }
}

/// The Save / Load dialog of the Configuration bar.
#[derive(Clone, Default)]
struct LibDialog {
    load: bool,
    name: String,
    description: String,
    sel: Option<String>,
}

/// Per-document UI state, kept in the egui memory (not saved).
#[derive(Clone)]
struct TplView {
    tool: canvas::Tool,
    /// The selected elements, in the order they were picked; the last one is the primary (its handles show, and
    /// the Properties of one element). Empty = nothing selected.
    sels: Vec<canvas::Sel>,
    /// The rubber band in progress: its start and current corner (template coordinates).
    band: Option<([f32; 2], [f32; 2])>,
    /// Points placed so far by the tool in progress (template coordinates).
    drawing: Vec<[f32; 2]>,
    /// Last grid point of a drag of the selected element.
    drag: Option<[f32; 2]>,
    /// The handle of the selected element being dragged (see `canvas::handles`).
    handle: Option<usize>,
    /// True when the last pointer press was in the canvas: its letter keys select tools.
    keys: bool,
    /// Zoom (pixels per sheet unit); 0 = fit the block.
    zoom: f32,
    /// Offset of the view centre from the block centre, sheet units.
    pan: [f32; 2],
    /// Grid step, sheet units.
    grid: f32,
    /// The parameter the Parameter tool places (`=Name`).
    pick_param: String,
    new_param: String,
    /// The picture the Image tool places on the next click.
    pending_image: Option<crate::model::TbImage>,
    /// Template before the run of edits not yet committed to the undo history.
    pending: Option<SheetTemplate>,
    /// The pointer's place in template coordinates while it is over the canvas (a paste goes there); set by the canvas.
    hover: Option<[f32; 2]>,
    dialog: Option<LibDialog>,
    lib_name: String,
    msg: Option<String>,
    /// Open state of the Properties sections: Sheet, Title Block, Selected, Parameters.
    sections: [bool; 4],
    /// The selected row of the template's default parameters table.
    param_sel: Option<usize>,
}

impl Default for TplView {
    fn default() -> Self {
        TplView {
            tool: canvas::Tool::Select,
            sels: vec![],
            band: None,
            drawing: vec![],
            drag: None,
            handle: None,
            keys: false,
            zoom: 0.0,
            pan: [0.0, 0.0],
            grid: 5.0,
            pick_param: "Title".into(),
            new_param: String::new(),
            pending_image: None,
            pending: None,
            hover: None,
            dialog: None,
            lib_name: String::new(),
            msg: None,
            sections: [true; 4],
            param_sel: None,
        }
    }
}

impl TplView {
    /// The grid step in use (a value of 0 would make no grid).
    fn grid(&self) -> f32 {
        if self.grid > 0.0 {
            self.grid
        } else {
            5.0
        }
    }
}

/// Copies the paper, frame and missing default parameters of `t` to a sheet.
fn apply_fields(s: &mut crate::model::Sheet, t: &SheetTemplate) {
    s.paper = t.paper.clone();
    s.show_zones = t.frame_style() == FrameStyle::Zones;
    s.zones_h = t.zones_h;
    s.zones_v = t.zones_v;
    for (k, v) in &t.params {
        if v.is_empty() {
            continue;
        }
        let cur = s.params.get(k).map(String::as_str).unwrap_or("*");
        if cur == "*" || cur.is_empty() {
            s.params.insert(k.clone(), v.clone());
        }
    }
}

impl WorkbenchApp {
    /// The active document when it is a sheet template (Edit > Undo and Redo go to its history then).
    pub(super) fn active_template(&self) -> Option<u64> {
        self.active
            .filter(|id| matches!(find_doc(&self.ws, *id).map(|d| &d.kind), Some(DocKind::SheetTemplate(_))))
    }

    /// One undo (`back`) or redo step of sheet template `id`, as Edit > Undo and Redo ask for it. The
    /// pending run of edits of the open view is committed first. False when there is nothing to undo.
    pub(super) fn template_history_step(&mut self, ctx: &egui::Context, id: u64, back: bool) -> bool {
        let key = egui::Id::new(("sheet_template_view", id));
        let mut view: TplView = ctx.data_mut(|d| d.get_temp(key)).unwrap_or_default();
        commit(id, &mut view);
        ctx.data_mut(|d| d.insert_temp(key, view));
        let done = match find_doc_mut(&mut self.ws, id).map(|d| &mut d.kind) {
            Some(DocKind::SheetTemplate(t)) => step(id, t, back),
            _ => false,
        };
        if done {
            self.state(id).modified = true;
        }
        done
    }

    /// Draws the template document `id` in the central area; returns true when it changed.
    pub(super) fn view_sheet_template(&mut self, ui: &mut egui::Ui, id: u64, _acts: &mut Vec<Action>) -> bool {
        let ctx = ui.ctx().clone();
        let key = egui::Id::new(("sheet_template_view", id));
        let mut view: TplView = ctx.data_mut(|d| d.get_temp(key)).unwrap_or_default();
        let Some(pi) = store_ops::project_index_of(&self.ws, id) else {
            ui.label("The template is not in a project");
            return false;
        };
        let (name, before, values, uses) = {
            let project = &self.ws.projects[pi];
            let Some(doc) = project.docs.iter().find(|d| d.id == id) else { return false };
            let DocKind::SheetTemplate(t) = &doc.kind else {
                ui.label("Not a sheet template");
                return false;
            };
            let sheets = project.docs.iter().filter(|d| matches!(d.kind, DocKind::Sheet(_))).count();
            (
                doc.name.clone(),
                (**t).clone(),
                tb::values_of(project, &doc.name, 1, sheets.max(1)),
                project.sheet_template == Some(id),
            )
        };
        if view.lib_name.is_empty() {
            view.lib_name = name.clone();
        }
        let mut tpl = before.clone();
        let mut jumped = false;
        let mut do_apply = false;

        // The Configuration header: Save to Library and Load from Library on the right, a line under it.
        let lib_item = store_ops::library_edit_of(&self.ws, &self.lib.dir, id).is_some();
        match library_bar::header(
            ui,
            "Sheet template: frame, title block, pictures and parameters",
            lib_item,
            library_bar::origin_text(&self.ws, id),
        ) {
            Some(LibAction::Load) => {
                view.dialog = Some(LibDialog {
                    load: true,
                    ..LibDialog::default()
                })
            }
            Some(LibAction::Save) => {
                view.dialog = Some(LibDialog {
                    load: false,
                    name: view.lib_name.clone(),
                    ..LibDialog::default()
                })
            }
            None => {}
        }

        // The tool bar with Undo and Redo, and what the project does with the template.
        let (can_undo, can_redo) = history_flags(id);
        // The tool bar sits over the canvas: centred on the canvas width of the last frame (the Properties panel's width is known only after it is drawn).
        let canvas_w = ui
            .ctx()
            .data(|d| d.get_temp::<f32>(egui::Id::new(("tpl_canvas_w", id))))
            .unwrap_or(ui.available_width());
        let bar = canvas::toolbar(ui, &mut view, can_undo, can_redo, canvas_w);
        if uses {
            ui.weak("The project's sheets use this template.");
        } else {
            ui.weak("The project's sheets do not use this template yet: Apply to sheets makes it so.");
        }
        ui.separator();
        if bar.undo {
            commit(id, &mut view);
            jumped = step(id, &mut tpl, true);
        }
        if bar.redo {
            commit(id, &mut view);
            jumped |= step(id, &mut tpl, false);
        }
        // Keys, when no text field has focus: Delete removes the selection (Ctrl/Cmd+Z is Edit > Undo, see `undo.rs`).
        let typing = ctx.memory(|m| m.focused().is_some());
        if !typing {
            canvas::delete_key(ui, &mut tpl, &mut view);
        }

        // Edit > Cut, Copy, Paste of the selected elements: a key (Ctrl/Cmd+C, X, V, while no field has focus) or a
        // request from the Edit menu. A paste goes to the pointer's place on the canvas, or next to the copied ones.
        let key_cmd = if typing {
            None
        } else {
            ctx.input(|i| {
                if !i.modifiers.command || i.modifiers.shift || i.modifiers.alt {
                    return None;
                }
                if i.key_pressed(Key::C) {
                    Some(ClipCmd::Copy)
                } else if i.key_pressed(Key::X) {
                    Some(ClipCmd::Cut)
                } else if i.key_pressed(Key::V) {
                    Some(ClipCmd::Paste)
                } else {
                    None
                }
            })
        };
        if key_cmd.is_some() {
            let pass = ctx.cumulative_pass_nr();
            ctx.data_mut(|d| d.insert_temp(egui::Id::new(KEY_PASS), pass));
        }
        if let Some(cmd) = key_cmd.or_else(|| take_request(id)) {
            let pre = TbSource::new(tpl.clone(), BTreeMap::new(), values.clone());
            let sels = view.sels.clone();
            match cmd {
                ClipCmd::Copy | ClipCmd::Cut => {
                    let at = multi::bbox_of(&pre, multi::inner_of(&tpl), &sels).map_or([0.0, 0.0], |(mn, _)| mn);
                    let clip = multi::copy_of(&tpl, &sels, at);
                    if !clip.is_empty() {
                        CLIP.with(|c| *c.borrow_mut() = Some(clip));
                        if cmd == ClipCmd::Cut {
                            multi::remove_all(&mut tpl, &sels);
                            view.sels.clear();
                        }
                    }
                }
                ClipCmd::Paste => {
                    let clip = CLIP.with(|c| c.borrow().clone());
                    if let Some(clip) = clip.filter(|c| !c.is_empty()) {
                        let g = view.grid().max(0.01);
                        let to = match view.hover {
                            Some(p) => canvas::snap(p, g),
                            None => [clip.at[0] + 2.0 * g, clip.at[1] + 2.0 * g],
                        };
                        view.sels = multi::paste_clip(&mut tpl, &clip, to);
                    }
                }
            }
        }
        SEL_COUNT.with(|s| s.borrow_mut().insert(id, view.sels.len()));

        // Canvas on the left, Properties on the right (its own scroll area).
        let h = ui.available_height().max(320.0);
        let src = TbSource::new(tpl.clone(), BTreeMap::new(), values.clone());
        let mm = !self.sheet_inch;
        ui.allocate_ui(vec2(ui.available_width(), h), |ui| {
            // Dragging the edge resizes it; egui keeps the width for the rest of the session.
            egui::SidePanel::right(egui::Id::new(("tpl_side", id)))
                .default_width(PROPS_W)
                .width_range(PROPS_MIN_W..=PROPS_MAX_W)
                .resizable(true)
                .show_separator_line(true)
                .show_inside(ui, |ui| {
                    props::properties(ui, id, &src, &mut tpl, &mut view, &mut do_apply, mm);
                });
            egui::CentralPanel::default().frame(egui::Frame::NONE).show_inside(ui, |ui| {
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(("tpl_canvas_w", id)), ui.available_width()));
                canvas::canvas(ui, &src, &mut tpl, &mut view)
            });
        });

        // A change goes to the document at once; the undo step is recorded when the pointer is up.
        let mut changed = false;
        if tpl != before {
            if let Some(doc) = find_doc_mut(&mut self.ws, id) {
                doc.kind = DocKind::SheetTemplate(Box::new(tpl.clone()));
            }
            self.state(id).modified = true;
            changed = true;
        }

        // The Save / Load dialog (Save writes the document as it is now; Load replaces the template).
        if let Some(mut d) = view.dialog.take() {
            let dir = self.lib.dir.clone();
            let items = store::items(&dir, StoreKind::Templates);
            let mut act = 0u8; // 0 open, 1 save, 2 load, 3 close
            let title = if d.load { "Load from Library" } else { "Save to Library" };
            let closed = library_bar::lib_window(&ctx, title, [380.0, 360.0], |ui| {
                ui.set_min_width(300.0);
                if d.load {
                    if items.is_empty() {
                        ui.label("The library has no templates yet.");
                    }
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for it in &items {
                            let label = if it.description.is_empty() {
                                it.name.clone()
                            } else {
                                format!("{}  -  {}", it.name, it.description)
                            };
                            if ui.selectable_label(d.sel.as_deref() == Some(it.name.as_str()), label).clicked() {
                                d.sel = Some(it.name.clone());
                            }
                        }
                    });
                    match ui_kit::dialog_labels_enabled(ui, &[("Load", d.sel.is_some()), ("Cancel", true)]) {
                        Some(0) => {
                            act = 2;
                        }
                        Some(_) => {
                            act = 3;
                        }
                        None => {}
                    }
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(220.0));
                    });
                    ui.horizontal(|ui| {
                        ui.label("Description");
                        ui.add(egui::TextEdit::singleline(&mut d.description).desired_width(190.0));
                    });
                    match ui_kit::dialog_labels_enabled(ui, &[("Save", !d.name.trim().is_empty()), ("Cancel", true)]) {
                        Some(0) => {
                            act = 1;
                        }
                        Some(_) => {
                            act = 3;
                        }
                        None => {}
                    }
                }
            });
            match act {
                1 => {
                    let name = d.name.trim().to_string();
                    view.msg = Some(match store_ops::save_doc_to_library(&mut self.ws, id, &dir, &name, &d.description) {
                        Ok(()) => {
                            view.lib_name = name.clone();
                            format!("Saved to the library as '{name}'.")
                        }
                        Err(e) => e,
                    });
                }
                2 => {
                    let found = d.sel.as_ref().and_then(|s| items.iter().find(|i| &i.name == s));
                    match found.map(|i| store_ops::doc_from_data(StoreKind::Templates, &i.data)) {
                        Some(Ok(DocKind::SheetTemplate(t))) => {
                            tpl = *t;
                            if let Some(doc) = find_doc_mut(&mut self.ws, id) {
                                doc.kind = DocKind::SheetTemplate(Box::new(tpl.clone()));
                            }
                            view.msg = Some(format!("Loaded '{}'.", d.sel.clone().unwrap_or_default()));
                        }
                        Some(Err(e)) => view.msg = Some(e),
                        _ => view.msg = Some("No such library item".into()),
                    }
                }
                3 => {}
                _ => {
                    if !closed {
                        view.dialog = Some(d);
                    }
                }
            }
        }

        // The run of edits since the last pointer release is one undo step.
        if tpl != before && !jumped && view.pending.is_none() {
            view.pending = Some(before.clone());
        }
        if tpl != before {
            changed = true;
            self.state(id).modified = true;
        }
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        if view.pending.is_some() && !typing && !pointer_down {
            commit(id, &mut view);
        }

        if do_apply {
            view.msg = Some(match self.apply_sheet_template(pi, id) {
                Ok(n) => {
                    changed = true;
                    format!("Applied to {n} sheet(s); this template is now the project's.")
                }
                Err(e) => e,
            });
        }
        ctx.data_mut(|d| d.insert_temp(key, view));
        changed
    }

    /// Makes the library template `name` a document of the project of sheet `sheet` (unless the project has a
    /// template of that name already) and the sheet's own template, with the template's paper. One undo step.
    pub(crate) fn import_sheet_template(&mut self, sheet: u64, name: &str) -> Result<(), String> {
        let dir = self.lib.dir.clone();
        let pi = store_ops::project_index_of(&self.ws, sheet).ok_or("The sheet is not in a project")?;
        let existing = self.ws.projects[pi]
            .docs
            .iter()
            .find(|d| d.name == name && matches!(d.kind, DocKind::SheetTemplate(_)))
            .map(|d| d.id);
        let tid = match existing {
            Some(tid) => tid,
            None => {
                let item = store::items(&dir, StoreKind::Templates)
                    .into_iter()
                    .find(|i| i.name == name)
                    .ok_or("No such library item")?;
                let kind = store_ops::doc_from_data(StoreKind::Templates, &item.data)?;
                let id = self.ws.next_id;
                self.ws.next_id += 1;
                self.ws.projects[pi].docs.push(Document {
                    id,
                    name: name.to_string(),
                    kind,
                });
                self.state(id).modified = true;
                id
            }
        };
        let paper = match self.ws.projects[pi].docs.iter().find(|d| d.id == tid).map(|d| &d.kind) {
            Some(DocKind::SheetTemplate(t)) => t.paper.clone(),
            _ => return Err("Not a sheet template document of this project".into()),
        };
        let before = match self.ws.projects[pi].docs.iter().find(|d| d.id == sheet).map(|d| &d.kind) {
            Some(DocKind::Sheet(s)) => (**s).clone(),
            _ => return Err("Not a schematic sheet".into()),
        };
        if let Some(DocKind::Sheet(s)) = self.ws.projects[pi].docs.iter_mut().find(|d| d.id == sheet).map(|d| &mut d.kind) {
            s.template = Some(tid);
            s.paper = paper;
        }
        let ds = self.state(sheet);
        crate::sheet::push_undo(&before, &mut ds.sheet);
        ds.modified = true;
        Ok(())
    }

    /// Makes template `tid` the project's (`pi`) and copies its paper, frame and default parameters to
    /// every schematic sheet of the project. Each sheet gets one undo step. Returns the number of sheets.
    pub(crate) fn apply_sheet_template(&mut self, pi: usize, tid: u64) -> Result<usize, String> {
        let project = self.ws.projects.get_mut(pi).ok_or("No such project")?;
        let tpl = match project.docs.iter().find(|d| d.id == tid).map(|d| &d.kind) {
            Some(DocKind::SheetTemplate(t)) => (**t).clone(),
            _ => return Err("Not a sheet template document of this project".into()),
        };
        project.sheet_template = Some(tid);
        let mut undo: Vec<(u64, crate::model::Sheet)> = vec![];
        for d in project.docs.iter_mut() {
            if let DocKind::Sheet(s) = &mut d.kind {
                undo.push((d.id, (**s).clone()));
                apply_fields(s, &tpl);
            }
        }
        let n = undo.len();
        for (sid, before) in undo {
            let ds = self.state(sid);
            crate::sheet::push_undo(&before, &mut ds.sheet);
            ds.modified = true;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    /// A template edit is one step: undo puts the template back, redo applies it again.
    #[test]
    fn a_template_element_edit_is_undone_and_redone() {
        let id = 4242;
        let mut tpl = SheetTemplate::default();
        let before = tpl.clone();
        record(id, before.clone());
        tpl.paper = "A3".into();
        let edited = tpl.clone();
        assert_eq!(history_flags(id), (true, false));
        assert!(step(id, &mut tpl, true));
        assert_eq!(tpl, before);
        assert_eq!(history_flags(id), (false, true));
        assert!(step(id, &mut tpl, false));
        assert_eq!(tpl, edited);
        assert!(!step(id, &mut tpl, false), "nothing more to redo");
    }
}
