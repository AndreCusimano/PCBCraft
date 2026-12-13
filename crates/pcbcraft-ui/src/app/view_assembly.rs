//! The assembly: its central view and the assembly scene of board view 1, plus undo/redo of
//! the assembly document.
//!
//! The view is a full-height table of the items on the left (icon, name, path) and the 3D canvas.
//! The canvas has the shared 3D tool bar (`bar3d.rs`, tools in `view3d::tools3d`): Select, Move and
//! Rotate (the on-canvas gizmo of `view3d::gizmo`: arrows and plane handles, or rings; Move also drags
//! the item in the view plane; or type the values), the view cube (`view3d::view_cube`), measurements
//! with labels on the canvas, and mates that are solved and kept in the document. The selected item is outlined by
//! the box around it; its properties are in the Properties dock (`assembly_properties`).

use super::bar3d::{self, BarCmd};
use super::*;
use crate::model::{Feature3, Mate, MateRef};
use crate::pcb::PcbState;
use crate::project::assembly_ops::{self as asm, AssemblyScene};
use crate::ui_kit::table::{cell_table, ColumnDef, TextOpts};
use crate::view3d::gizmo::{self, Gizmo};
use crate::view3d::tools3d::{self as t3, Pick, Place, Tool3, BOX_EDGES};
use crate::view3d::{gl, view_cube, Camera, ORBIT_DEG_PER_PX};
use eframe::egui::Pos2;

type V3 = [f32; 3];

/// Additions and removals of one frame, applied after the drawing.
#[derive(Default)]
struct AsmReq {
    add: Vec<AssemblySource>,
    remove: Option<usize>,
    /// The Embed checkbox of a row: (item, checked).
    embed: Option<(usize, bool)>,
}

/// What the item table and the Properties show of an item's file.
#[derive(Clone, Debug, Default)]
pub(super) struct AsmRow {
    /// Path column: the board's name, the full file path, or "Embedded 3D snapshot".
    pub shown: String,
    /// The path as stored in the document (the tooltip).
    pub stored: String,
    /// The full path the file was searched at (models and projects).
    pub full: String,
    /// The file is not found (and the item is not embedded).
    pub missing: bool,
    pub embedded: bool,
    /// The origin file of an embedded item is there (Update snapshot, uncheck without asking).
    pub origin_ok: bool,
}

/// Text of the Path column of an embedded item.
pub(super) const EMBEDDED_TEXT: &str = "Embedded 3D snapshot";
/// Name and path of an item whose file is missing.
const MISSING_COL: Color32 = Color32::from_rgb(0xe0, 0x55, 0x50);

/// Width of the item column at start (px).
const LIST_W: f32 = 300.0;
/// Pixels within which a vertex or an edge is picked instead of the face under the pointer.
const SNAP_PX: f32 = 7.0;
const BOX_COL: Color32 = Color32::from_rgb(0xff, 0xc8, 0x40);
const MEASURE_COL: Color32 = Color32::from_rgb(0x40, 0xe0, 0xff);

impl WorkbenchApp {
    /// Edit counters of the open boards, for the caches of the assembly scenes.
    fn edit_gens(&self) -> HashMap<u64, u64> {
        self.states.iter().map(|(k, v)| (*k, v.pcb.edit_gen)).collect()
    }

    /// Brings the 3D scene of assembly document `id` up to date (its items, boards and files).
    pub(super) fn asm_refresh(&mut self, id: u64) {
        self.state(id);
        let gens = self.edit_gens();
        let base = asm::base_dir(self.ws_path.as_deref());
        let ws = &self.ws;
        let Some(a) = asm::assembly(ws, id) else { return };
        // Each board item with its own model context, the one of its view 3 (the meshes are shared).
        let ctxs: HashMap<u64, crate::mesh3d::model_paths::ModelContext> = a
            .items
            .iter()
            .filter_map(|i| match i.source {
                AssemblySource::Board { doc } => Some((doc, self.board_model_ctx(doc))),
                _ => None,
            })
            .collect();
        let Some(ds) = self.states.get_mut(&id) else { return };
        ds.pcb.asm.refresh(ws, a, &base, &|b| gens.get(&b).copied().unwrap_or(0), &|b| {
            ctxs.get(&b).cloned().unwrap_or_default()
        });
    }

    /// `asm_refresh` that waits for the model files (MCP tools report the whole scene, not the part of
    /// it read so far).
    pub(super) fn asm_refresh_wait(&mut self, id: u64) {
        self.state(id);
        if let Some(ds) = self.states.get_mut(&id) {
            ds.pcb.asm.wait_models = true;
        }
        self.asm_refresh(id);
        if let Some(ds) = self.states.get_mut(&id) {
            ds.pcb.asm.wait_models = false;
        }
    }

    /// Before a document is drawn: for a board, whether view 1 can be selected (an assembly of its
    /// project contains it). View 1 itself is that assembly's own tab (`switch_view`).
    pub(super) fn asm_prepare(&mut self, id: u64) {
        if !matches!(find_doc(&self.ws, id).map(|d| &d.kind), Some(DocKind::Pcb(_))) {
            return;
        }
        let found = asm::assembly_of_board(&self.ws, id).is_some();
        if let Some(ds) = self.states.get_mut(&id) {
            ds.pcb.asm_available = found;
        }
    }

    /// The board an assembly's keys 2 and 3 go back to: the one view 1 was entered from (while the
    /// assembly still holds it), else its first board item.
    pub(super) fn asm_return_board(&self, asm_id: u64) -> Option<u64> {
        let a = asm::assembly(&self.ws, asm_id)?;
        let boards: Vec<u64> = a
            .items
            .iter()
            .filter_map(|i| match i.source {
                AssemblySource::Board { doc } => Some(doc),
                _ => None,
            })
            .filter(|d| matches!(find_doc(&self.ws, *d).map(|x| &x.kind), Some(DocKind::Pcb(_))))
            .collect();
        let from = self.states.get(&asm_id).and_then(|s| s.pcb.asm_from);
        from.filter(|f| boards.contains(f)).or_else(|| boards.first().copied())
    }

    /// The view switcher (keys 1, 2, 3 and the tiles) of document `doc`, a board or an assembly: on a
    /// board, 2 and 3 switch in place and 1 activates the tab of the assembly that holds it; on an
    /// assembly, 2 and 3 activate the board it was entered from in that view. So the three views feel
    /// like one document; each tab keeps its own 3D scene, so nothing is built again.
    pub(super) fn switch_view(&mut self, doc: u64, view: crate::pcb::view_switch::BoardView) {
        use crate::pcb::view_switch::{self as vs, BoardView};
        match find_doc(&self.ws, doc).map(|d| &d.kind) {
            Some(DocKind::Pcb(_)) => match view {
                BoardView::Assembly => {
                    let Some(aid) = asm::assembly_of_board(&self.ws, doc) else { return };
                    self.open_doc(aid);
                    self.state(aid).pcb.asm_from = Some(doc);
                }
                v => {
                    let avail = asm::assembly_of_board(&self.ws, doc).is_some();
                    let st = &mut self.state(doc).pcb;
                    st.asm_available = avail;
                    vs::select(st, v);
                }
            },
            Some(DocKind::Assembly(_)) => {
                if view == BoardView::Assembly {
                    return;
                }
                let Some(board) = self.asm_return_board(doc) else { return };
                self.open_doc(board);
                vs::select(&mut self.state(board).pcb, view);
            }
            _ => {}
        }
    }

    /// Undo (or redo) of the assembly document that is active. False when there is nothing to undo.
    pub(super) fn asm_undo(&mut self, redo: bool) -> bool {
        let Some(id) = self.active else { return false };
        let Some(Document {
            kind: DocKind::Assembly(a), ..
        }) = find_doc_mut(&mut self.ws, id)
        else {
            return false;
        };
        let Some(ds) = self.states.get_mut(&id) else { return false };
        let ok = if redo { ds.pcb.asm.redo_step(a) } else { ds.pcb.asm.undo_step(a) };
        if ok {
            ds.modified = true;
        }
        ok
    }

    /// The Path column (and the Properties) of the items of assembly `id`.
    pub(super) fn asm_paths(&self, id: u64) -> Vec<AsmRow> {
        let base = asm::base_dir(self.ws_path.as_deref());
        asm::assembly(&self.ws, id).map_or_else(Vec::new, |a| a.items.iter().map(|i| asm_row(&self.ws, &base, i)).collect())
    }

    /// Draws assembly document `id` in the central area; returns true when the document changed.
    pub(super) fn view_assembly(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        self.asm_refresh(id);
        let Some(orig) = asm::assembly(&self.ws, id).cloned() else { return false };
        let paths = self.asm_paths(id);
        let boards = asm::boards(&self.ws);
        let mut draft = orig.clone();
        let mut req = AsmReq::default();
        let Some(ds) = self.states.get_mut(&id) else { return false };
        let full = ui.available_rect_before_wrap();
        // The divider between the item table and the canvas can be dragged; its width is kept per tab.
        let wid = egui::Id::new(("asm_list_w", id));
        let stored = ui.ctx().data(|d| d.get_temp::<f32>(wid)).unwrap_or(LIST_W);
        let list_w = stored.clamp(160.0, (full.width() - 240.0).max(160.0));
        let list = Rect::from_min_size(full.min, vec2(list_w, full.height()));
        let canvas = Rect::from_min_max(pos2(list.max.x + 4.0, full.min.y), full.max);
        ui.allocate_rect(full, Sense::hover());
        let split = Rect::from_min_max(pos2(list.max.x - 1.0, full.min.y), pos2(list.max.x + 5.0, full.max.y));
        let sresp = ui
            .interact(split, egui::Id::new(("asm_split", id)), Sense::drag())
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if sresp.dragged() {
            let w = (list_w + sresp.drag_delta().x).clamp(160.0, (full.width() - 240.0).max(160.0));
            ui.ctx().data_mut(|d| d.insert_temp(wid, w));
        }
        let mut lui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("asm_list", id))
                .max_rect(list)
                .layout(Layout::top_down(Align::Min)),
        );
        lui.set_clip_rect(list.intersect(ui.clip_rect()));
        item_column(&mut lui, &draft, &paths, &boards, &mut ds.pcb.asm, &mut req);
        ui.painter().line_segment(
            [pos2(list.max.x + 2.0, full.min.y), pos2(list.max.x + 2.0, full.max.y)],
            Stroke::new(1.0_f32, ui_kit::pal::BORDER),
        );
        assembly_canvas(ui, &mut ds.pcb, &mut draft, canvas, id);
        // View 1 of the board view switcher: this tab is the assembly view of its boards. 2 and 3 (keys or
        // tiles) go back to the board it was entered from (`switch_view`); the bottom strip stays clear.
        let has_board = draft.items.iter().any(|i| matches!(i.source, AssemblySource::Board { .. }));
        let origin = pos2(canvas.min.x + 8.0, canvas.max.y - 8.0);
        let mut want = crate::app::fp_canvas_3d::board_view_tiles(ui, origin, crate::pcb::view_switch::BoardView::Assembly, [true, has_board, has_board]);
        if !ui.ctx().wants_keyboard_input() {
            use crate::pcb::view_switch::BoardView;
            let (k2, k3) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Num2) && !i.modifiers.any(),
                    i.key_pressed(egui::Key::Num3) && !i.modifiers.any(),
                )
            });
            if k2 {
                want = Some(BoardView::TwoD);
            } else if k3 {
                want = Some(BoardView::ThreeD);
            }
        }
        if let Some(v) = want.filter(|_| has_board) {
            acts.push(Action::SwitchView(Some(id), v));
        }

        // Commit the edited draft (one undo step per run of edited frames, Properties edits included).
        let Some(ds) = self.states.get_mut(&id) else { return false };
        let edited = draft != orig;
        let mut changed = false;
        if edited {
            if let Some(Document {
                kind: DocKind::Assembly(a), ..
            }) = find_doc_mut(&mut self.ws, id)
            {
                ds.pcb.asm.note_edit(&orig);
                **a = draft;
                changed = true;
            }
        }
        let prop = std::mem::take(&mut ds.pcb.asm.prop_edit);
        if let Some(Document {
            kind: DocKind::Assembly(a), ..
        }) = find_doc(&self.ws, id)
        {
            ds.pcb.asm.end_frame_of(edited || prop, a);
        }
        if changed {
            ds.modified = true;
            ui.ctx().request_repaint();
        }
        // The Embed checkbox: one undo step; unchecking without the origin file asks first.
        if let Some((i, on)) = req.embed.take() {
            changed |= self.asm_set_embed(ui.ctx(), id, i, on, false);
        }
        if let Some(i) = drop_confirm(ui.ctx(), id) {
            changed |= self.asm_set_embed(ui.ctx(), id, i, false, true);
        }
        // Additions and removals: one undo step each, after the drawing.
        if !req.add.is_empty() || req.remove.is_some() {
            let base = asm::base_dir(self.ws_path.as_deref());
            let stored = |src: AssemblySource| match src {
                AssemblySource::Model { path } => AssemblySource::Model {
                    path: crate::project::asm_embed::store_typed(&base, &path),
                },
                AssemblySource::Project { path } => AssemblySource::Project {
                    path: crate::project::asm_embed::store_typed(&base, &path),
                },
                b => b,
            };
            let add: Vec<_> = req.add.drain(..).map(stored).map(|src| (asm::default_name(&self.ws, &src), src)).collect();
            let remove = req.remove.take();
            let Some(ds) = self.states.get_mut(&id) else { return changed };
            if let Some(Document {
                kind: DocKind::Assembly(a), ..
            }) = find_doc_mut(&mut self.ws, id)
            {
                let before = (**a).clone();
                let mut done = false;
                if let Some(i) = remove {
                    if asm::remove_item(a, i).is_ok() {
                        a.mates = t3::mates_after_remove(&a.mates, i);
                        ds.pcb.asm.tools.item_removed(i);
                        done = true;
                    }
                }
                for (name, src) in add {
                    let i = asm::add_item(a, asm::new_item(name, src));
                    ds.pcb.asm.tools.sel = Some(i);
                    done = true;
                }
                if done {
                    ds.pcb.asm.push_step(before);
                    ds.modified = true;
                    ui.ctx().request_repaint();
                    return true;
                }
            }
        }
        changed
    }
}

/// The question asked before an embedded item whose origin file is gone loses its snapshot. Returns
/// the item when the user answered Drop.
fn drop_confirm(ctx: &egui::Context, id: u64) -> Option<usize> {
    let key = egui::Id::new(("asm_drop_snapshot", id));
    let item: usize = ctx.data(|d| d.get_temp(key))?;
    let mut out = None;
    let mut close = false;
    egui::Modal::new(key.with("modal")).show(ctx, |ui| {
        ui.set_width(320.0);
        ui.label(ui_kit::bold_text("Drop the embedded snapshot?"));
        ui.add_space(4.0);
        ui.label("The original file is not found: without the snapshot the item has no 3D shape until you locate its file.");
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let w = ui_kit::fit_btn_width(ui, &["Drop", "Cancel"]);
            if ui_kit::bordered_button_enabled(ui, true, "Cancel", w).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                close = true;
            }
            if ui_kit::bordered_button_enabled(ui, true, "Drop", w).clicked() {
                out = Some(item);
                close = true;
            }
        });
    });
    if close {
        ctx.data_mut(|d| d.remove::<usize>(key));
    }
    out
}

impl WorkbenchApp {
    /// Embed on or off for item `i` of assembly `id` (one undo step). Unchecking an item whose origin is
    /// gone asks first (`drop_confirm`) unless `confirmed`. Returns true when the document changed.
    fn asm_set_embed(&mut self, ctx: &egui::Context, id: u64, i: usize, on: bool, confirmed: bool) -> bool {
        let base = asm::base_dir(self.ws_path.as_deref());
        let Some(Document {
            kind: DocKind::Assembly(a), ..
        }) = find_doc_mut(&mut self.ws, id)
        else {
            return false;
        };
        let before = (**a).clone();
        match crate::project::asm_embed::set_embedded(a, i, &base, on, confirmed) {
            Ok(()) if **a != before => {
                let ds = self.state(id);
                ds.pcb.asm.push_step(before);
                ds.pcb.asm.tools.message.clear();
                ds.modified = true;
                ctx.request_repaint();
                true
            }
            Ok(()) => false,
            Err(_) if !on && !confirmed => {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new(("asm_drop_snapshot", id)), i));
                false
            }
            Err(e) => {
                self.state(id).pcb.asm.tools.message = e;
                false
            }
        }
    }
}

/// The table row of `item`: resolved path, stored path, missing, embedded.
pub(super) fn asm_row(ws: &Workspace, base: &std::path::Path, item: &AssemblyItem) -> AsmRow {
    use crate::project::asm_embed as em;
    let Some(stored) = em::source_path(&item.source) else {
        return AsmRow {
            shown: source_text(ws, &item.source),
            ..Default::default()
        };
    };
    let full = em::full_path(base, stored);
    let exists = full.exists();
    let full = full.display().to_string();
    let embedded = item.embedded.is_some();
    AsmRow {
        shown: if embedded { EMBEDDED_TEXT.to_string() } else { full.clone() },
        stored: stored.to_string(),
        full,
        missing: !embedded && !exists,
        embedded,
        origin_ok: exists,
    }
}

/// Text of an item's source for the Path column: the board's name, or the file path.
fn source_text(ws: &Workspace, src: &AssemblySource) -> String {
    match src {
        AssemblySource::Board { doc } => ws
            .projects
            .iter()
            .flat_map(|p| p.docs.iter())
            .find(|d| d.id == *doc)
            .map_or("missing board".to_string(), |d| d.name.clone()),
        AssemblySource::Model { path } | AssemblySource::Project { path } => path.clone(),
    }
}

/// Icon of an item's row. ICON: Part stands in for a 3D body, Project for a board imported from
/// another project, Pcb for a board of this workspace (the reviewer draws the final ones).
fn source_icon(src: &AssemblySource) -> Icon {
    match src {
        AssemblySource::Board { .. } => Icon::Pcb,
        AssemblySource::Model { .. } => Icon::Body,
        AssemblySource::Project { .. } => Icon::Project,
    }
}

/// The left column: the Add buttons, the item table (full height) and the messages of the last build.
fn item_column(ui: &mut egui::Ui, draft: &Assembly, paths: &[AsmRow], boards: &[(u64, String)], sc: &mut AssemblyScene, req: &mut AsmReq) {
    ui.horizontal(|ui| {
        if ui_kit::small_bordered_button(ui, "Add File...")
            .on_hover_text("Add 3D models (STEP, STL, OBJ, WRL) or PCBCraft projects (.PrjPcb, .DsnWrk)")
            .clicked()
        {
            let mut exts: Vec<&str> = asm::MODEL_EXTS.to_vec();
            exts.extend(asm::PROJECT_EXTS);
            if let Some(files) = rfd::FileDialog::new()
                .set_title("Add to Assembly")
                .add_filter("3D models and projects", &exts)
                .add_filter("3D models", &asm::MODEL_EXTS)
                .add_filter("PCBCraft projects", &asm::PROJECT_EXTS)
                .pick_files()
            {
                req.add.extend(files.iter().map(|f| asm::source_for_path(&f.display().to_string())));
            }
        }
        ui.menu_button("Add Board", |ui| {
            if boards.is_empty() {
                ui.label("No boards in the workspace");
            }
            for (bid, bname) in boards {
                if ui_kit::menu_row(ui, Some(Icon::Pcb), None, bname, "", true) {
                    req.add.push(AssemblySource::Board { doc: *bid });
                    ui.close_menu();
                }
            }
        });
        if ui_kit::small_bordered_button_enabled(ui, sc.tools.sel.is_some(), "Remove").clicked() {
            req.remove = sc.tools.sel;
        }
    });
    // A path typed or pasted (Enter adds it).
    let key = ui.id().with("asm_path");
    let mut path: String = ui.data(|d| d.get_temp::<String>(key)).unwrap_or_default();
    let r = ui.add(
        egui::TextEdit::singleline(&mut path)
            .hint_text("Paste a model or project path, Enter adds it")
            .desired_width(ui.available_width()),
    );
    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !asm::clean_path(&path).is_empty() {
        req.add.push(asm::source_for_path(&path));
        path.clear();
    }
    ui.data_mut(|d| d.insert_temp(key, path));
    ui.add_space(4.0);
    let notes_h = (sc.notes.len().min(4) as f32) * 16.0;
    let h = (ui.available_height() - notes_h - 4.0).max(60.0);
    let defs = [
        ColumnDef::new("embed", "Embed", true, 48.0),
        ColumnDef::new("icon", "", true, 24.0),
        ColumnDef::new("name", "Name", true, 110.0),
        ColumnDef::new("path", "Path", true, 220.0),
    ];
    let mut sel = sc.tools.sel.filter(|s| *s < draft.items.len());
    cell_table(
        ui,
        "asm_items",
        &defs,
        draft.items.len(),
        &mut sel,
        TextOpts::filling(h),
        &mut |ui, row, col, rect, on| {
            let item = &draft.items[row];
            let info = paths.get(row).cloned().unwrap_or_default();
            let col_txt = if info.missing {
                MISSING_COL
            } else if on {
                Color32::WHITE
            } else if item.visible {
                ui_kit::pal::TEXT
            } else {
                Color32::from_gray(0x80)
            };
            match col {
                "embed" => {
                    let refusal = crate::project::asm_embed::embed_refusal(item);
                    let mut v = item.embedded.is_some();
                    let r = ui.put(Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), |ui: &mut egui::Ui| {
                        ui.add_enabled(refusal.is_none(), egui::Checkbox::without_text(&mut v))
                    });
                    let r = match refusal {
                        Some(why) => r.on_disabled_hover_text(why),
                        None => r.on_hover_text("Keep a 3D snapshot of this item inside the assembly document"),
                    };
                    if r.changed() {
                        req.embed = Some((row, v));
                    }
                    #[cfg(test)]
                    ui.data_mut(|d| d.insert_temp(egui::Id::new(("asm_embed_cell", row)), r.rect));
                }
                "icon" => {
                    let r = Rect::from_center_size(rect.center(), vec2(16.0, 16.0));
                    if info.missing {
                        ui_kit::paint_warning(ui.painter(), r);
                    } else {
                        ui_kit::paint_icon(ui.painter(), r, source_icon(&item.source));
                    }
                }
                "name" => crate::ui_kit::table::clipped_cell(ui, rect, &item.name, col_txt),
                _ => {
                    let c = if info.embedded && !on { ui_kit::pal::WEAK } else { col_txt };
                    crate::ui_kit::table::clipped_cell(ui, rect, &info.shown, c);
                    if !info.stored.is_empty() {
                        let tip = if info.missing {
                            format!("File not found: {}", info.stored)
                        } else if info.embedded {
                            format!("Origin: {}", info.stored)
                        } else {
                            info.stored.clone()
                        };
                        ui.interact(rect, ui.id().with(("asm_path_tip", row)), Sense::hover()).on_hover_text(tip);
                    }
                }
            }
        },
        &mut |_, _| {},
    );
    sc.tools.sel = sel;
    for n in sc.notes.iter().take(4) {
        ui.add(egui::Label::new(egui::RichText::new(n).small().color(Color32::from_rgb(0xd0, 0x90, 0x30))).truncate())
            .on_hover_text(n);
    }
}

// ---------------------------------------------------------------- the canvas

fn unit(a: usize) -> V3 {
    let mut v = [0.0; 3];
    v[a] = 1.0;
    v
}

/// What a press on the canvas drags.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Orbit,
    /// Move the selected item in the view plane (Move, a press on the item away from the gizmo).
    Free,
    /// A gizmo handle; `start` is the item's placement when the drag began (the gesture's value is
    /// applied to it, so rounding never adds up).
    Gizmo {
        gesture: gizmo::Gesture,
        start: Place,
    },
    /// Escape ended the drag: the rest of it is ignored until the button is released.
    Cancelled,
}

/// The 3D canvas: the scene, the tool bar, the view cube, the selection box, the move / rotate gizmo,
/// the measurements, the typed-value strip and the pointer handling of the tools. Edits go to `draft`.
///
/// The meshes stay in their items' coordinates: hit tests carry the ray into each item, and the GL view
/// gets this frame's placements as model matrices (`sync_gpu`), so a drag draws at full
/// frame rate without rebuilding anything.
fn assembly_canvas(ui: &mut egui::Ui, st: &mut PcbState, draft: &mut Assembly, rect: Rect, key: u64) {
    let resp = ui.interact(rect, egui::Id::new(("asm_canvas", key)), Sense::click_and_drag());
    let gl_on = crate::view3d::gl_available();
    let PcbState {
        asm: sc,
        cam3d: cam,
        scene3d,
        cam_inited,
        ..
    } = st;
    // The view cube is on top of the canvas: a pointer on it is not the canvas's.
    let cube = view_cube::handle(ui, rect, cam);
    if cube.clicked == Some(view_cube::Command::Home) {
        *cam_inited = false;
    }
    let painter = ui.painter_at(rect);
    if gl_on {
        painter.add(gl::shape(scene3d, rect, cam.clone()));
    } else {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "The 3D view needs the OpenGL backend",
            FontId::proportional(13.0),
            Color32::GRAY,
        );
    }
    // The scene stays centred and keeps its horizontal extent when the canvas gets narrower or wider (the
    // table divider is dragged, a dock opens): the camera distance follows the change of aspect ratio.
    let aspect = (rect.width() / rect.height().max(1.0)).max(0.05);
    let aid = egui::Id::new(("asm_aspect", key));
    if let Some(old) = ui.ctx().data(|d| d.get_temp::<f32>(aid)) {
        if *cam_inited && (old - aspect).abs() > 1e-3 {
            cam.zoom(old.min(1.0) / aspect.min(1.0));
        }
    }
    ui.ctx().data_mut(|d| d.insert_temp(aid, aspect));
    if !*cam_inited {
        if let Some((lo, hi)) = sc.bounds() {
            cam.fit_bounds(lo, hi);
            if aspect < 1.0 {
                cam.zoom(1.0 / aspect);
            }
        }
        *cam_inited = true;
    }
    let AssemblyScene {
        parts,
        part_item,
        part_bounds,
        tools,
        loading,
        gesture: in_gesture,
        edit_run,
        ..
    } = &mut *sc;
    let meshes: Vec<&crate::mesh3d::Mesh> = parts.iter().map(|p| &p.mesh).collect();
    if tools.sel.is_some_and(|s| s >= draft.items.len()) {
        tools.sel = None;
    }
    let identity = Place {
        r: t3::rotation([0.0; 3]),
        t: [0.0; 3],
    };
    // The placement of each part this frame, before the pointer moves anything: hit tests use it.
    let places: Vec<Place> = part_item.iter().map(|i| draft.items.get(*i).map_or(identity, Place::of)).collect();
    let item_of_hit = |h: &t3::Hit| part_item.get(h.mesh).copied();
    let sel_box_of = |draft: &Assembly, s: usize| {
        t3::item_box_local(
            part_bounds.iter().zip(part_item.iter()).filter(|(_, i)| **i == s).map(|(b, _)| *b),
            &Place::of(&draft.items[s]),
        )
    };
    let sel_box = tools.sel.and_then(|s| sel_box_of(draft, s));
    let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p) && !cube.hot);
    // The camera of this frame before the pointer moves it: hit tests use it.
    let view = cam.clone();
    let mode = match tools.tool {
        Tool3::Move => Some(gizmo::Mode::Move),
        Tool3::Rotate => Some(gizmo::Mode::Rotate),
        _ => None,
    };
    let center = sel_box.as_ref().map(t3::box_center);
    let giz = mode.zip(center).filter(|_| tools.sel.is_some()).map(|(m, c)| Gizmo::new(c, m));
    let hit_at = |pos: Pos2| {
        let (o, dir) = gizmo::ray_at(&view, rect, pos);
        t3::ray_hit_placed(&meshes, &places, part_bounds, o, dir, &|_| false)
    };
    let (shift, ctrl) = ui.input(|i| (i.modifiers.shift, i.modifiers.command || i.modifiers.ctrl));

    // ---- pointer
    let drag_key = egui::Id::new(("asm_drag", key));
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(rect.center());
        let mut d = Drag::Orbit;
        if let (Some(g), Some(s)) = (giz, tools.sel) {
            if let Some(gesture) = g.hit(&view, rect, press).and_then(|grip| g.begin(&view, rect, grip, press)) {
                d = Drag::Gizmo {
                    gesture,
                    start: Place::of(&draft.items[s]),
                };
            } else if tools.tool == Tool3::Move && hit_at(press).and_then(|h| item_of_hit(&h)) == Some(s) {
                d = Drag::Free;
            }
            if d != Drag::Orbit && draft.items[s].locked {
                tools.message = format!("{} is locked", draft.items[s].name);
                d = Drag::Orbit;
            }
        }
        ui.data_mut(|m| m.insert_temp(drag_key, d));
    }
    let mut drag: Drag = ui.data(|m| m.get_temp(drag_key)).unwrap_or(Drag::Orbit);
    let dragging = resp.dragged_by(egui::PointerButton::Primary);
    // A move / rotate drag (or one cancelled, until the release) is one undo step.
    *in_gesture = (dragging || ui.input(|i| i.pointer.primary_down())) && matches!(drag, Drag::Gizmo { .. } | Drag::Free | Drag::Cancelled);
    // Escape ends a gizmo drag first: the item goes back to where it was.
    // (egui may end the widget's drag on Escape itself, so the held button is what counts.)
    let held = ui.input(|i| i.pointer.primary_down());
    if held && matches!(drag, Drag::Gizmo { .. }) && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        if let (Drag::Gizmo { start, .. }, Some(s)) = (drag, tools.sel) {
            start.store(&mut draft.items[s]);
            drag = Drag::Cancelled;
            ui.data_mut(|m| m.insert_temp(drag_key, drag));
        }
    }
    if dragging {
        let dpx = resp.drag_delta();
        match (&mut drag, tools.sel) {
            (Drag::Gizmo { gesture, start }, Some(s)) => {
                let pos = resp.interact_pointer_pos().unwrap_or(rect.center());
                gesture.update(&view, rect, pos, shift, ctrl);
                let mut place = *start;
                match gesture.rotation() {
                    Some((k, deg)) => place.rotate_about(&t3::axis_angle(unit(k), deg.to_radians()), gesture.center),
                    None => place.translate(gesture.translation()),
                }
                place.store(&mut draft.items[s]);
                ui.data_mut(|m| m.insert_temp(drag_key, drag));
            }
            (Drag::Free, Some(s)) => {
                if let Some(c) = center {
                    let (r, u, _) = cam.axes();
                    let k = 1.0 / gizmo::px_per_mm(cam, rect, c);
                    let mut place = Place::of(&draft.items[s]);
                    place.translate([0, 1, 2].map(|i| (r[i] * dpx.x - u[i] * dpx.y) * k));
                    place.store(&mut draft.items[s]);
                }
            }
            (Drag::Cancelled, _) => {}
            _ => cam.orbit(-dpx.x * ORBIT_DEG_PER_PX, dpx.y * ORBIT_DEG_PER_PX),
        }
    }
    if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
        let d = resp.drag_delta() / rect.height();
        cam.pan(d.x, d.y);
    }
    if resp.hovered() && !cube.hot {
        let (scroll, zd) = ui.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
        if scroll != 0.0 {
            cam.zoom((-scroll * 0.002).exp());
        }
        if zd != 1.0 {
            cam.zoom(1.0 / zd);
        }
        if !dragging && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            tools.escape();
        }
    }
    let gesture = match drag {
        Drag::Gizmo { gesture, .. } if dragging => Some(gesture),
        _ => None,
    };
    let hover_grip = if gesture.is_none() && !dragging {
        giz.zip(pointer).and_then(|(g, p)| g.hit(&view, rect, p))
    } else {
        None
    };
    match (gesture.map(|g| g.grip).or(hover_grip), gesture.is_some()) {
        (Some(gizmo::Grip::Ring(_)), true) => ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing),
        (Some(gizmo::Grip::Ring(_)), false) => ui.ctx().set_cursor_icon(egui::CursorIcon::Grab),
        (Some(_), _) => ui.ctx().set_cursor_icon(egui::CursorIcon::Move),
        (None, _) => {}
    }
    // The feature under the pointer (vertices and edges only: faces are grown on a click).
    let picking = matches!(tools.tool, Tool3::Measure(_) | Tool3::Mate(_));
    let feature_at = |pos: Pos2, full: bool| -> Option<Pick> {
        let h = hit_at(pos)?;
        let tol = SNAP_PX / gizmo::px_per_mm(&view, rect, h.point);
        let (m, place) = (meshes[h.mesh], places[h.mesh]);
        let local = place.to_local(h.point);
        let f = if full {
            t3::feature_at(m, h.tri, local, tol)
        } else {
            t3::feature_at_cheap(m, h.tri, local, tol)?
        };
        Some(Pick {
            item: item_of_hit(&h)?,
            world: place.feature_to_world(&f),
        })
    };
    tools.hover = if picking {
        pointer.and_then(|p| feature_at(p, false)).map(|p| p.world)
    } else {
        None
    };
    if resp.clicked_by(egui::PointerButton::Primary) && !cube.hot {
        let pos = resp.interact_pointer_pos().unwrap_or(rect.center());
        let on_handle = giz.is_some_and(|g| g.hit(&view, rect, pos).is_some());
        match tools.tool {
            // A click on a gizmo handle keeps the selection.
            Tool3::Move | Tool3::Rotate if on_handle => {}
            Tool3::Select | Tool3::Move | Tool3::Rotate => tools.sel = hit_at(pos).and_then(|h| item_of_hit(&h)),
            Tool3::Measure(k) => {
                if let Some(p) = feature_at(pos, true) {
                    tools.sel = Some(p.item);
                    tools.add_measure_pick(k, p);
                }
            }
            Tool3::Mate(kind) => {
                if let Some(p) = feature_at(pos, true) {
                    tools.sel = Some(p.item);
                    tools.picks.push(p);
                    if tools.picks.len() == 2 {
                        let (a, b) = (tools.picks[0], tools.picks[1]);
                        tools.picks.clear();
                        add_mate(draft, tools, kind, a, b);
                    }
                }
            }
        }
    }
    if resp.secondary_clicked() && !tools.picks.is_empty() {
        tools.picks.clear();
    }

    // ---- overlay (the box and the gizmo follow this frame's edit)
    let sel_box = tools.sel.and_then(|s| sel_box_of(draft, s));
    if let Some(b) = &sel_box {
        let pts: Vec<Option<Pos2>> = b.iter().map(|p| gizmo::to_screen(cam, rect, *p)).collect();
        for (i, j) in BOX_EDGES {
            if let (Some(a), Some(c)) = (pts[i], pts[j]) {
                painter.line_segment([a, c], Stroke::new(1.5_f32, BOX_COL));
            }
        }
    }
    if let Some(mode) = mode {
        // While a handle is dragged the gizmo stays where the gesture began, so the measure is stable.
        let at = gesture.map(|g| g.center).or(sel_box.as_ref().map(t3::box_center));
        if let (Some(c), Some(_)) = (at, tools.sel) {
            let shown = match (gesture, mode) {
                // A move gizmo goes with the item.
                (Some(g), gizmo::Mode::Move) => Gizmo::new(add3(g.center, g.translation()), mode),
                _ => Gizmo::new(c, mode),
            };
            gizmo::paint(&painter, cam, rect, &shown, hover_grip, gesture.as_ref());
        }
    }
    for f in tools.picks.iter().map(|p| p.world).chain(tools.hover) {
        draw_feature(&painter, cam, rect, &f);
    }
    for m in &tools.results {
        let (a, b) = (gizmo::to_screen(cam, rect, m.a), gizmo::to_screen(cam, rect, m.b));
        if let (Some(a), Some(b)) = (a, b) {
            if (a - b).length() > 1.0 {
                painter.line_segment([a, b], Stroke::new(1.5_f32, MEASURE_COL));
                painter.circle_filled(a, 3.0, MEASURE_COL);
                painter.circle_filled(b, 3.0, MEASURE_COL);
            }
            let mid = a + (b - a) * 0.5;
            let g = painter.layout_no_wrap(m.label.clone(), FontId::proportional(12.0), Color32::WHITE);
            let r = Rect::from_center_size(mid + vec2(0.0, -12.0), g.size() + vec2(10.0, 4.0));
            painter.rect_filled(r, 3.0, Color32::from_black_alpha(190));
            painter.rect_stroke(r, 3.0, Stroke::new(1.0_f32, MEASURE_COL), egui::StrokeKind::Inside);
            painter.galley(r.min + vec2(5.0, 2.0), g, Color32::WHITE);
        }
    }
    // Model files read on a worker thread: a spinner and their names until they arrive.
    if !loading.is_empty() {
        let text = format!("Loading {}...", loading.join(", "));
        let g = painter.layout_no_wrap(text, FontId::proportional(12.0), ui_kit::pal::TEXT);
        let r = Rect::from_min_size(pos2(rect.min.x + 10.0, rect.min.y + 50.0), g.size() + vec2(34.0, 8.0));
        painter.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(0x2e, 0x2e, 0x2e, 230));
        egui::Spinner::new()
            .size(14.0)
            .paint_at(ui, Rect::from_center_size(pos2(r.min.x + 13.0, r.center().y), vec2(14.0, 14.0)));
        painter.galley(pos2(r.min.x + 26.0, r.min.y + 4.0), g, ui_kit::pal::TEXT);
    }

    // ---- tool bar and the strip of typed values
    match bar3d::bar3d(ui, rect, key, tools) {
        Some(BarCmd::ClearMeasurements) => tools.results.clear(),
        Some(BarCmd::SolveMates) => {
            let errs = t3::solve_all(&mut draft.items, &draft.mates);
            tools.message = if errs.is_empty() {
                format!("{} mates solved", draft.mates.len())
            } else {
                errs.join("; ")
            };
        }
        None => {}
    }
    let center = sel_box.as_ref().map(t3::box_center);
    if value_strip(ui, rect, key, draft, tools, center) {
        // A typed Apply is a step of its own, even right after a drag.
        *edit_run = false;
    }
    if gl_on {
        view_cube::paint(&painter, rect, cam, cube);
    }

    // The GL view draws this frame's placements (the meshes are uploaded only when they were rebuilt).
    sc.set_places(draft);
    if gl_on {
        if let Ok(mut s) = scene3d.lock() {
            sync_gpu(sc, &mut s.board);
        }
    }
}

fn add3(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// A picked or hovered feature: a dot for a vertex, the edge, a cross for a face, the axis of a cylinder.
fn draw_feature(painter: &egui::Painter, cam: &Camera, rect: Rect, f: &Feature3) {
    let col = Color32::from_rgb(0xff, 0x60, 0xff);
    let s = |p: V3| gizmo::to_screen(cam, rect, p);
    match *f {
        Feature3::Point { p } => {
            if let Some(a) = s(p) {
                painter.circle_stroke(a, 5.0, Stroke::new(2.0_f32, col));
            }
        }
        Feature3::Line { p, q } => {
            if let (Some(a), Some(b)) = (s(p), s(q)) {
                painter.line_segment([a, b], Stroke::new(3.0_f32, col));
            }
        }
        Feature3::Plane { p, .. } => {
            if let Some(a) = s(p) {
                painter.circle_filled(a, 4.0, col);
            }
        }
        Feature3::Cylinder { p, d, r } => {
            let k = r.max(1.0) * 2.0;
            if let (Some(a), Some(b)) = (
                s([p[0] - d[0] * k, p[1] - d[1] * k, p[2] - d[2] * k]),
                s([p[0] + d[0] * k, p[1] + d[1] * k, p[2] + d[2] * k]),
            ) {
                painter.line_segment([a, b], Stroke::new(2.0_f32, col));
            }
        }
    }
}

/// Makes the mate of `kind` between picks `a` (stays) and `b` (moves) and solves it; the mate is
/// kept only when it could be solved.
fn add_mate(draft: &mut Assembly, tools: &mut t3::ToolState, kind: crate::model::MateKind, a: Pick, b: Pick) {
    if a.item == b.item {
        tools.message = "Pick the features on two different items".into();
        return;
    }
    let local = |p: &Pick| MateRef {
        item: p.item,
        feature: Place::of(&draft.items[p.item]).feature_to_local(&p.world),
    };
    let mate = Mate {
        kind,
        a: local(&a),
        b: local(&b),
        value: tools.mate_value,
    };
    let mut items = draft.items.clone();
    match t3::solve_mate(&mut items, &mate) {
        Ok(()) => {
            draft.items = items;
            draft.mates.push(mate);
            tools.message = format!("{} mate added", t3::mate_name(kind));
        }
        Err(e) => tools.message = e,
    }
}

/// The strip at the bottom right of the canvas (the view switcher tiles are at the bottom left): the tool's
/// prompt and message, and the typed values of Move (mm), Rotate (degrees) or of a Distance / Angle mate.
/// It is laid out right to left, so it hugs the right edge: the widgets are added last one first.
/// Returns true when Apply was clicked.
fn value_strip(ui: &mut egui::Ui, rect: Rect, key: u64, draft: &mut Assembly, tools: &mut t3::ToolState, center: Option<V3>) -> bool {
    // Never over the view tiles (about 150 px from the left edge).
    let strip = Rect::from_min_max(
        pos2((rect.min.x + 160.0).min(rect.max.x - 8.0), rect.max.y - 34.0),
        pos2(rect.max.x - 8.0, rect.max.y - 6.0),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("asm_strip", key))
            .max_rect(strip)
            .layout(Layout::right_to_left(Align::Center)),
    );
    let mut applied = false;
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0x2e, 0x2e, 0x2e, 230))
        .corner_radius(3.0)
        .inner_margin(egui::Margin::symmetric(6, 3))
        .show(&mut child, |ui| {
            let text = if tools.message.is_empty() {
                tools.tool.prompt(tools.picks.len()).to_string()
            } else {
                tools.message.clone()
            };
            let sel = tools.sel.filter(|s| *s < draft.items.len());
            let typed = matches!(tools.tool, Tool3::Move | Tool3::Rotate) && sel.is_some();
            // The prompt in one line: its own width, cut when the values leave less room (never over the tiles).
            let values_w = if typed {
                280.0
            } else if matches!(tools.tool, Tool3::Mate(_)) {
                110.0
            } else {
                0.0
            };
            let font = egui::TextStyle::Body.resolve(ui.style());
            let need = ui.fonts(|f| f.layout_no_wrap(text.clone(), font, ui_kit::pal::TEXT).size().x) + 2.0;
            // (The frame's own room is not known before it is laid out: the strip's width is.)
            let w = need.min((strip.width() - 12.0 - values_w).max(40.0));
            ui.allocate_ui_with_layout(vec2(w, 20.0), Layout::right_to_left(Align::Center), |ui| {
                ui.set_min_width(w);
                ui.add(egui::Label::new(egui::RichText::new(&text).color(ui_kit::pal::TEXT)).truncate())
                    .on_hover_text(&text);
            });
            match tools.tool {
                Tool3::Move | Tool3::Rotate if typed => {
                    let rot = tools.tool == Tool3::Rotate;
                    let s = sel.unwrap_or(0);
                    if ui_kit::small_bordered_button_enabled(ui, !draft.items[s].locked, "Apply").clicked() {
                        let mut place = Place::of(&draft.items[s]);
                        let v = tools.typed.map(|x| x as f32);
                        if rot {
                            place.rotate_about(&t3::rotation(v), center.unwrap_or(place.t));
                        } else {
                            place.translate(v);
                        }
                        place.store(&mut draft.items[s]);
                        applied = true;
                    }
                    for (k, axis) in ["X", "Y", "Z"].iter().enumerate().rev() {
                        let v = &mut tools.typed[k];
                        ui.add(
                            egui::DragValue::new(v)
                                .speed(if rot { 1.0 } else { 0.1 })
                                .prefix(format!("{axis} "))
                                .suffix(if rot { "°" } else { " mm" }),
                        );
                    }
                    ui.label(if rot { "Rotate by" } else { "Move by" });
                }
                Tool3::Mate(k) => {
                    if let Some(unit) = bar3d::mate_value_unit(k) {
                        ui.add(
                            egui::DragValue::new(&mut tools.mate_value)
                                .speed(0.1)
                                .prefix("Value ")
                                .suffix(format!(" {unit}")),
                        );
                    }
                }
                _ => {}
            }
        });
    applied
}

// ---------------------------------------------------------------- Properties

/// The Properties dock of an assembly document: the selected item (name, path, position, rotation,
/// visibility, lock), else the document summary, and the mates. Returns true when it changed `a`.
pub(super) fn assembly_properties(ui: &mut egui::Ui, a: &mut Assembly, sc: &mut AssemblyScene, paths: &[AsmRow], base: &std::path::Path) -> bool {
    let before = a.clone();
    let sel = sc.tools.sel.filter(|s| *s < a.items.len());
    match sel {
        Some(s) => {
            ui.label(ui_kit::bold_text("Assembly Item"));
            ui.separator();
            let kind = match a.items[s].source {
                AssemblySource::Board { .. } => "Board",
                AssemblySource::Model { .. } => "3D body",
                AssemblySource::Project { .. } => "Project board",
            };
            let info = paths.get(s).cloned().unwrap_or_default();
            let mut locate = false;
            let mut update = false;
            let item = &mut a.items[s];
            if ui_kit::section_mem(ui, "asm_item_general", "General") {
                ui_kit::prop_row(ui, "Name", |ui| {
                    ui.add(egui::TextEdit::singleline(&mut item.name).desired_width(ui.available_width()))
                });
                ui_kit::prop_row(ui, "Kind", |ui| ui.label(kind));
                if info.missing {
                    ui_kit::prop_row(ui, "File", |ui| ui.label(egui::RichText::new("File not found").color(MISSING_COL)));
                    ui_kit::prop_row(ui, "Searched", |ui| {
                        ui.add(egui::Label::new(&info.full).truncate())
                            .on_hover_text(format!("{}\nStored as: {}", info.full, info.stored))
                    });
                    ui_kit::prop_row(ui, "", |ui| {
                        locate = ui_kit::small_bordered_button(ui, "Locate...")
                            .on_hover_text("Pick the file at its new place; the placement, mates and lock are kept")
                            .clicked();
                    });
                } else if let Some(snap) = &item.embedded {
                    ui_kit::prop_row(ui, "Path", |ui| ui.label(egui::RichText::new(EMBEDDED_TEXT).color(ui_kit::pal::WEAK)));
                    ui_kit::prop_row(ui, "Origin", |ui| {
                        ui.add(egui::Label::new(&info.full).truncate())
                            .on_hover_text(format!("{}\nStored as: {}", info.full, info.stored))
                    });
                    ui_kit::prop_row(ui, "Snapshot", |ui| {
                        ui.label(format!(
                            "{}, {} triangles",
                            crate::project::asm_embed::size_text(snap.data.0.len()),
                            snap.triangles
                        ))
                    });
                    ui_kit::prop_row(ui, "", |ui| {
                        let hover = if info.origin_ok {
                            "Take the snapshot again from the origin file"
                        } else {
                            "The origin file is not found"
                        };
                        update = ui_kit::small_bordered_button_enabled(ui, info.origin_ok, "Update snapshot")
                            .on_hover_text(hover)
                            .on_disabled_hover_text(hover)
                            .clicked();
                    });
                } else {
                    let path = info.shown.clone();
                    let tip = if info.stored.is_empty() {
                        path.clone()
                    } else {
                        format!("{path}\nStored as: {}", info.stored)
                    };
                    ui_kit::prop_row(ui, "Path", |ui| ui.add(egui::Label::new(&path).truncate()).on_hover_text(tip));
                }
                ui_kit::prop_row(ui, "Visible", |ui| ui.checkbox(&mut item.visible, ""));
                ui_kit::prop_row(ui, "Locked", |ui| ui.checkbox(&mut item.locked, ""));
            }
            if ui_kit::section_mem(ui, "asm_item_place", "Placement") {
                ui.add_enabled_ui(!item.locked, |ui| {
                    for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                        let mut v = item.offset[k].mm64();
                        ui_kit::prop_row(ui, &format!("Position {axis}"), |ui| {
                            if ui.add(egui::DragValue::new(&mut v).speed(0.1).suffix(" mm")).changed() {
                                item.offset[k] = Nm::from_mm(v);
                            }
                        });
                    }
                    for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
                        ui_kit::prop_row(ui, &format!("Rotation {axis}"), |ui| {
                            ui.add(egui::DragValue::new(&mut item.rot_deg[k]).speed(1.0).suffix("°"))
                        });
                    }
                });
            }
            if locate {
                let mut dlg = rfd::FileDialog::new().set_title("Locate File");
                if let Some(dir) = std::path::Path::new(&info.full).parent().filter(|d| d.is_dir()).or(Some(base)) {
                    dlg = dlg.set_directory(dir);
                }
                if let Some(f) = dlg.pick_file() {
                    if let Err(e) = crate::project::asm_embed::relocate(a, s, base, &f) {
                        sc.tools.message = e;
                    }
                }
            }
            if update {
                if let Err(e) = crate::project::asm_embed::update_snapshot(a, s, base) {
                    sc.tools.message = e;
                }
            }
        }
        None => {
            ui.label(ui_kit::bold_text("Assembly"));
            ui.separator();
            ui_kit::prop_row(ui, "Items", |ui| ui.label(a.items.len().to_string()));
            ui_kit::prop_row(ui, "Mates", |ui| ui.label(a.mates.len().to_string()));
            ui.weak("Select an item in the list or on the canvas to see its properties.");
        }
    }
    // The mates (of the selected item, or all of them).
    let shown: Vec<usize> = (0..a.mates.len())
        .filter(|i| sel.is_none_or(|s| a.mates[*i].a.item == s || a.mates[*i].b.item == s))
        .collect();
    let mut remove = None;
    let mut resolve = false;
    if !shown.is_empty() && ui_kit::section_mem(ui, "asm_mates", "Mates") {
        for i in shown {
            let names = |r: &MateRef| a.items.get(r.item).map_or("?".to_string(), |it| it.name.clone());
            let label = format!(
                "{} {}: {} - {}",
                i + 1,
                t3::mate_name(a.mates[i].kind),
                names(&a.mates[i].a),
                names(&a.mates[i].b)
            );
            ui.horizontal(|ui| {
                ui.label(label);
                if let Some(unit) = bar3d::mate_value_unit(a.mates[i].kind) {
                    resolve |= ui
                        .add(egui::DragValue::new(&mut a.mates[i].value).speed(0.1).suffix(format!(" {unit}")))
                        .changed();
                }
                if ui_kit::small_bordered_button(ui, "Delete").clicked() {
                    remove = Some(i);
                }
            });
        }
        if ui_kit::small_bordered_button(ui, "Solve Mates").clicked() {
            resolve = true;
        }
    }
    if let Some(i) = remove {
        a.mates.remove(i);
    }
    if resolve {
        let errs = t3::solve_all(&mut a.items, &a.mates);
        sc.tools.message = errs.join("; ");
    }
    let changed = *a != before;
    if changed {
        sc.note_edit(&before);
        sc.prop_edit = true;
    }
    changed
}

/// Hands the parts of `sc` to the GL view (uploaded only when they were rebuilt) with this frame's placements as
/// their model matrices.
fn sync_gpu(sc: &AssemblyScene, board: &mut crate::view3d::BoardMeshes) {
    board.sync(sc.sync_key(), || sc.parts.clone());
    board.transforms = (0..sc.parts.len()).map(|i| sc.part_matrix(i)).collect();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_show_an_icon_for_each_kind_of_item() {
        assert_eq!(source_icon(&AssemblySource::Model { path: "a.step".into() }), Icon::Body);
        assert_eq!(source_icon(&AssemblySource::Project { path: "b.PrjPcb".into() }), Icon::Project);
        assert_eq!(source_icon(&AssemblySource::Board { doc: 1 }), Icon::Pcb);
        let ws = demo_workspace();
        assert_eq!(source_text(&ws, &AssemblySource::Model { path: "/x/case.stl".into() }), "/x/case.stl");
        assert_eq!(source_text(&ws, &AssemblySource::Board { doc: 11 }), "Sensor_V2.PcbDoc");
    }

    #[test]
    fn a_mate_on_one_item_is_refused_and_a_good_one_is_kept() {
        let mut draft = Assembly::default();
        for n in ["A", "B"] {
            asm::add_item(&mut draft, asm::new_item(n, AssemblySource::Model { path: format!("{n}.stl") }));
        }
        draft.items[1].offset[2] = Nm::from_mm(9.0);
        let mut tools = t3::ToolState::default();
        let p = |item, z| Pick {
            item,
            world: Feature3::Point { p: [0.0, 0.0, z] },
        };
        add_mate(&mut draft, &mut tools, crate::model::MateKind::Coincident, p(0, 0.0), p(0, 1.0));
        assert!(draft.mates.is_empty());
        add_mate(&mut draft, &mut tools, crate::model::MateKind::Coincident, p(0, 2.0), p(1, 9.0));
        assert_eq!(draft.mates.len(), 1);
        assert_eq!(draft.items[1].offset[2], Nm::from_mm(2.0));
        // The feature is kept in the item's own coordinates (its z was 9 in the world, 0 locally).
        assert_eq!(draft.mates[0].b.feature, Feature3::Point { p: [0.0, 0.0, 0.0] });
    }

    /// Drives the canvas with egui events: a click on the body selects it; Move drags it along x.
    #[test]
    fn clicking_selects_and_move_drags_the_item() {
        let ctx = egui::Context::default();
        let mut st = PcbState::new();
        let mut draft = Assembly::default();
        asm::add_item(&mut draft, asm::new_item("Box", AssemblySource::Model { path: "box.stl".into() }));
        st.asm.set_parts(
            vec![crate::mesh3d::build::NamedMesh {
                name: "Box".into(),
                kind: "model",
                mesh: t3::tests_cube([-5.0; 3], [5.0; 3]),
            }],
            vec![0],
        );
        st.cam3d.set(0.0, 89.0, 100.0);
        st.cam_inited = true;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0));
        let frame = |events: Vec<egui::Event>, st: &mut PcbState, draft: &mut Assembly| {
            let input = egui::RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| assembly_canvas(ui, st, draft, rect, 7));
            });
        };
        let c = rect.center();
        let press = |p: Pos2, down: bool| egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: down,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(c)], &mut st, &mut draft);
        frame(vec![press(c, true)], &mut st, &mut draft);
        frame(vec![press(c, false)], &mut st, &mut draft);
        assert_eq!(st.asm.tools.sel, Some(0), "a click on the body selects it");
        // An empty spot clears the selection.
        let far = pos2(10.0, 390.0);
        frame(vec![egui::Event::PointerMoved(far)], &mut st, &mut draft);
        frame(vec![press(far, true)], &mut st, &mut draft);
        frame(vec![press(far, false)], &mut st, &mut draft);
        assert_eq!(st.asm.tools.sel, None);
        // Move: drag the body to the right; it moves along +x in this top view.
        st.asm.tools.sel = Some(0);
        st.asm.tools.set_tool(Tool3::Move);
        let start = c + vec2(-20.0, 20.0);
        frame(vec![egui::Event::PointerMoved(start)], &mut st, &mut draft);
        frame(vec![press(start, true)], &mut st, &mut draft);
        for k in 1..=6 {
            frame(vec![egui::Event::PointerMoved(start + vec2(10.0 * k as f32, 0.0))], &mut st, &mut draft);
        }
        frame(vec![press(start + vec2(60.0, 0.0), false)], &mut st, &mut draft);
        let x = draft.items[0].offset[0].mm();
        assert!(x > 1.0, "moved along x: {x}");
        assert!(draft.items[0].offset[2].mm().abs() < 0.5, "not along z");
    }

    /// A canvas with one 10 mm box at the origin, selected, seen from above (x right, y up).
    struct Canvas {
        ctx: egui::Context,
        st: PcbState,
        draft: Assembly,
        rect: Rect,
    }

    impl Canvas {
        fn new(tool: Tool3) -> Canvas {
            let mut st = PcbState::new();
            let mut draft = Assembly::default();
            asm::add_item(&mut draft, asm::new_item("Box", AssemblySource::Model { path: "box.stl".into() }));
            st.asm.set_parts(
                vec![crate::mesh3d::build::NamedMesh {
                    name: "Box".into(),
                    kind: "model",
                    mesh: t3::tests_cube([-5.0; 3], [5.0; 3]),
                }],
                vec![0],
            );
            st.cam3d.set(0.0, 89.0, 100.0);
            st.cam_inited = true;
            st.asm.tools.set_tool(tool);
            st.asm.tools.sel = Some(0);
            Canvas {
                ctx: egui::Context::default(),
                st,
                draft,
                rect: Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0)),
            }
        }
        fn frame(&mut self, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
            let input = egui::RawInput {
                screen_rect: Some(self.rect),
                events,
                modifiers,
                ..Default::default()
            };
            let (st, draft, rect) = (&mut self.st, &mut self.draft, self.rect);
            let _ = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| assembly_canvas(ui, st, draft, rect, 7));
            });
        }
        fn button(p: Pos2, down: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: Default::default(),
            }
        }
        /// Presses at `path[0]`, moves through the rest of `path`, releases at the last point.
        fn drag(&mut self, path: &[Pos2], modifiers: egui::Modifiers) {
            self.frame(vec![egui::Event::PointerMoved(path[0])], modifiers);
            self.frame(vec![Self::button(path[0], true)], modifiers);
            for p in &path[1..] {
                self.frame(vec![egui::Event::PointerMoved(*p)], modifiers);
            }
            self.frame(vec![Self::button(*path.last().unwrap(), false)], modifiers);
        }
        fn gizmo(&self, mode: gizmo::Mode) -> Gizmo {
            Gizmo::new([0.0; 3], mode)
        }
    }

    /// One frame of the whole app on assembly `id`: the shortcuts, the assembly view, then the actions.
    fn app_frame(app: &mut WorkbenchApp, ctx: &egui::Context, id: u64, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        let mut acts: Vec<Action> = vec![];
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            app.shortcuts(ctx, &mut acts);
            egui::CentralPanel::default().show(ctx, |ui| {
                app.view_assembly(ui, id, &mut acts);
            });
        });
        for a in acts {
            app.run(a, ctx);
        }
    }

    fn key(k: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn cmd_z_and_cmd_shift_z_undo_and_redo_a_move_in_the_assembly_tab() {
        let mut app = WorkbenchApp::new_headless_demo();
        let id = asm::demo_assembly(&mut app.ws).unwrap();
        app.open_doc(id);
        let ctx = egui::Context::default();
        app_frame(&mut app, &ctx, id, vec![], egui::Modifiers::NONE);
        let x0 = asm::assembly(&app.ws, id).unwrap().items[1].offset[0];
        // A move typed in the Properties (the same commit as a drag: draft -> document, one undo step).
        {
            let Some(Document {
                kind: DocKind::Assembly(a), ..
            }) = find_doc_mut(&mut app.ws, id)
            else {
                panic!()
            };
            let before = (**a).clone();
            a.items[1].offset[0] = Nm::from_mm(42.0);
            let sc = &mut app.states.get_mut(&id).unwrap().pcb.asm;
            sc.note_edit(&before);
            sc.prop_edit = true;
        }
        for _ in 0..2 {
            app_frame(&mut app, &ctx, id, vec![], egui::Modifiers::NONE);
        }
        assert_eq!(asm::assembly(&app.ws, id).unwrap().items[1].offset[0], Nm::from_mm(42.0));
        let cmd = egui::Modifiers::COMMAND;
        app_frame(&mut app, &ctx, id, vec![key(egui::Key::Z, cmd)], cmd);
        assert_eq!(asm::assembly(&app.ws, id).unwrap().items[1].offset[0], x0, "Cmd+Z takes the move back");
        let cmd_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        app_frame(&mut app, &ctx, id, vec![key(egui::Key::Z, cmd_shift)], cmd_shift);
        assert_eq!(
            asm::assembly(&app.ws, id).unwrap().items[1].offset[0],
            Nm::from_mm(42.0),
            "Cmd+Shift+Z brings it back"
        );
    }

    /// Draws the item column once with `events`; returns the requests of the frame.
    fn column_frame(ctx: &egui::Context, draft: &Assembly, rows: &[AsmRow], sc: &mut AssemblyScene, events: Vec<egui::Event>) -> AsmReq {
        let mut req = AsmReq::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 500.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| item_column(ui, draft, rows, &[], sc, &mut req));
        });
        req
    }

    #[test]
    fn clicking_the_embed_checkbox_asks_to_embed_and_a_board_row_cannot() {
        let ctx = egui::Context::default();
        let mut draft = Assembly::default();
        asm::add_item(&mut draft, asm::new_item("Board", AssemblySource::Board { doc: 2 }));
        asm::add_item(&mut draft, asm::new_item("Case", AssemblySource::Model { path: "case.step".into() }));
        let rows = vec![
            AsmRow {
                shown: "Board.PcbDoc".into(),
                ..Default::default()
            },
            AsmRow {
                shown: "/p/case.step".into(),
                stored: "case.step".into(),
                full: "/p/case.step".into(),
                origin_ok: true,
                ..Default::default()
            },
        ];
        let mut sc = AssemblyScene::default();
        for _ in 0..3 {
            column_frame(&ctx, &draft, &rows, &mut sc, vec![]);
        }
        let cell = |row: usize| {
            ctx.data(|d| d.get_temp::<Rect>(egui::Id::new(("asm_embed_cell", row))))
                .expect("embed cell drawn")
        };
        let click = |p: Pos2| {
            vec![
                // Away first, then onto the box and down in one frame: no tooltip of the cell is up yet.
                vec![egui::Event::PointerMoved(pos2(390.0, 490.0))],
                vec![
                    egui::Event::PointerMoved(p),
                    egui::Event::PointerButton {
                        pos: p,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: Default::default(),
                    },
                ],
                vec![egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }],
            ]
        };
        let mut got = None;
        for ev in click(cell(1).center()) {
            got = got.or(column_frame(&ctx, &draft, &rows, &mut sc, ev).embed);
        }
        assert_eq!(got, Some((1, true)), "the model row asks to be embedded");
        // Embedded: the click asks to go back to the link.
        draft.items[1].embedded = Some(crate::project::asm_embed::snapshot_of(&[crate::mesh3d::build::NamedMesh {
            name: "Case".into(),
            kind: "model",
            mesh: t3::tests_cube([0.0; 3], [1.0; 3]),
        }]));
        let mut got = None;
        for ev in click(cell(1).center()) {
            got = got.or(column_frame(&ctx, &draft, &rows, &mut sc, ev).embed);
        }
        assert_eq!(got, Some((1, false)));
        let mut got = None;
        for ev in click(cell(0).center()) {
            got = got.or(column_frame(&ctx, &draft, &rows, &mut sc, ev).embed);
        }
        assert_eq!(got, None, "a board of the workspace cannot be embedded");
    }

    #[test]
    fn rows_show_resolved_paths_missing_files_and_snapshots() {
        let ws = demo_workspace();
        let dir = std::env::temp_dir().join(format!("pcbcraft_asm_rows_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("m")).unwrap();
        std::fs::write(dir.join("m").join("a.stl"), b"x").unwrap();
        let ok = asm_row(&ws, &dir, &asm::new_item("A", AssemblySource::Model { path: "m/a.stl".into() }));
        assert_eq!(ok.shown, dir.join("m").join("a.stl").display().to_string(), "the full path is shown");
        assert_eq!(ok.stored, "m/a.stl");
        assert!(!ok.missing);
        let gone = asm_row(&ws, &dir, &asm::new_item("B", AssemblySource::Model { path: "m/b.stl".into() }));
        assert!(gone.missing);
        let mut e = asm::new_item("B", AssemblySource::Model { path: "m/b.stl".into() });
        e.embedded = Some(crate::project::asm_embed::snapshot_of(&[]));
        let emb = asm_row(&ws, &dir, &e);
        assert!(!emb.missing && emb.embedded && !emb.origin_ok);
        assert_eq!(emb.shown, EMBEDDED_TEXT);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_gesture_flag_is_on_while_a_gizmo_drag_is_held_only() {
        let mut c = Canvas::new(Tool3::Move);
        c.frame(vec![], Default::default());
        let (_, tip) = c.gizmo(gizmo::Mode::Move).arrow_screen(&c.st.cam3d, c.rect, 0).unwrap();
        assert!(!c.st.asm.gesture);
        c.frame(vec![egui::Event::PointerMoved(tip)], Default::default());
        c.frame(vec![Canvas::button(tip, true)], Default::default());
        for k in 1..=4 {
            c.frame(vec![egui::Event::PointerMoved(tip + vec2(8.0 * k as f32, 0.0))], Default::default());
            assert!(c.st.asm.gesture, "frame {k} of the drag");
        }
        // Held without moving: still the same gesture.
        c.frame(vec![], Default::default());
        assert!(c.st.asm.gesture);
        c.frame(vec![Canvas::button(tip + vec2(32.0, 0.0), false)], Default::default());
        c.frame(vec![], Default::default());
        assert!(!c.st.asm.gesture, "the release ends it");
    }

    /// A drag over many frames (some of them still) is one undo step that restores the start; a drag
    /// cancelled with Escape leaves none; a typed Apply right after is a step of its own.
    #[test]
    fn a_drag_over_many_frames_is_one_undo_step() {
        let mut sc = AssemblyScene::default();
        let mut doc = Assembly::default();
        asm::add_item(&mut doc, asm::new_item("A", AssemblySource::Model { path: "a.stl".into() }));
        let start = doc.clone();
        // What `view_assembly` does each frame: commit the draft, then end the frame.
        let frame = |sc: &mut AssemblyScene, doc: &mut Assembly, gesture: bool, x: Option<f64>| {
            sc.gesture = gesture;
            let orig = doc.clone();
            if let Some(x) = x {
                doc.items[0].offset[0] = Nm::from_mm(x);
            }
            let edited = *doc != orig;
            if edited {
                sc.note_edit(&orig);
            }
            sc.end_frame_of(edited, doc);
        };
        for k in 0..30 {
            // Every third frame the pointer does not move.
            frame(&mut sc, &mut doc, true, (k % 3 != 0).then_some(k as f64 * 0.5));
        }
        frame(&mut sc, &mut doc, false, None);
        assert_eq!(sc.undo.len(), 1, "one step for the whole drag");
        assert!(sc.undo_step(&mut doc));
        assert_eq!(doc, start, "undo restores the start placement");
        // A drag put back with Escape: no empty step.
        frame(&mut sc, &mut doc, true, Some(3.0));
        frame(&mut sc, &mut doc, true, Some(0.0));
        frame(&mut sc, &mut doc, false, None);
        assert_eq!(sc.undo.len(), 0, "{:?}", sc.undo.len());
        // A drag, then an Apply in the next frame (the strip ends the run): two steps.
        frame(&mut sc, &mut doc, true, Some(5.0));
        frame(&mut sc, &mut doc, false, None);
        sc.edit_run = false;
        frame(&mut sc, &mut doc, false, Some(9.0));
        frame(&mut sc, &mut doc, false, None);
        assert_eq!(sc.undo.len(), 2);
    }

    #[test]
    fn dragging_the_x_arrow_moves_along_x_only_and_shift_snaps_to_whole_mm() {
        let mut c = Canvas::new(Tool3::Move);
        c.frame(vec![], Default::default());
        let (_, tip) = c.gizmo(gizmo::Mode::Move).arrow_screen(&c.st.cam3d, c.rect, 0).unwrap();
        assert_eq!(c.gizmo(gizmo::Mode::Move).hit(&c.st.cam3d, c.rect, tip), Some(gizmo::Grip::Arrow(0)));
        let path: Vec<Pos2> = (0..=5).map(|k| tip + vec2(9.0 * k as f32, 6.0 * k as f32)).collect();
        c.drag(&path, egui::Modifiers::SHIFT);
        let o = c.draft.items[0].offset.map(|v| v.mm());
        assert!(o[0] > 1.0, "moved along x: {o:?}");
        assert_eq!(o[0], o[0].round(), "Shift snaps to whole mm: {o:?}");
        assert_eq!((o[1], o[2]), (0.0, 0.0), "the arrow keeps y and z: {o:?}");
    }

    #[test]
    fn dragging_the_z_ring_a_quarter_turn_counter_clockwise_turns_90_degrees_about_the_centre() {
        let mut c = Canvas::new(Tool3::Rotate);
        c.frame(vec![], Default::default());
        let centre = gizmo::to_screen(&c.st.cam3d, c.rect, [0.0; 3]).unwrap();
        let r = gizmo::RING_PX;
        // Screen angles measured counter-clockwise (y up on the screen); 45° is on the z ring only.
        let at = |deg: f32| centre + vec2(r * deg.to_radians().cos(), -r * deg.to_radians().sin());
        assert_eq!(c.gizmo(gizmo::Mode::Rotate).hit(&c.st.cam3d, c.rect, at(45.0)), Some(gizmo::Grip::Ring(2)));
        let path: Vec<Pos2> = (0..=6).map(|k| at(45.0 + 15.0 * k as f32)).collect();
        c.drag(&path, egui::Modifiers::NONE);
        let it = &c.draft.items[0];
        assert!((it.rot_deg[2] - 90.0).abs() < 1.5, "{:?}", it.rot_deg);
        assert!(it.rot_deg[0].abs() < 0.01 && it.rot_deg[1].abs() < 0.01, "{:?}", it.rot_deg);
        assert!(it.offset.iter().all(|v| v.mm().abs() < 1e-3), "turned about its centre: {:?}", it.offset);
    }

    #[test]
    fn a_click_on_the_view_cube_turns_the_view_and_keeps_the_selection() {
        let mut c = Canvas::new(Tool3::Select);
        c.st.cam3d.set(-30.0, 45.0, 100.0);
        let at = view_cube::cube_rect(c.rect).center();
        c.frame(vec![egui::Event::PointerMoved(at)], Default::default());
        c.frame(vec![Canvas::button(at, true)], Default::default());
        c.frame(vec![Canvas::button(at, false)], Default::default());
        for _ in 0..3 {
            c.frame(vec![], Default::default());
        }
        assert_eq!(c.st.asm.tools.sel, Some(0), "the click was the cube's, not the canvas's");
        assert_ne!((c.st.cam3d.yaw, c.st.cam3d.pitch), (330.0, 45.0), "the view turns");
    }

    #[test]
    fn escape_during_a_gizmo_drag_puts_the_item_back() {
        let mut c = Canvas::new(Tool3::Move);
        c.frame(vec![], Default::default());
        let (_, tip) = c.gizmo(gizmo::Mode::Move).arrow_screen(&c.st.cam3d, c.rect, 0).unwrap();
        c.frame(vec![egui::Event::PointerMoved(tip)], Default::default());
        c.frame(vec![Canvas::button(tip, true)], Default::default());
        for k in 1..=4 {
            c.frame(vec![egui::Event::PointerMoved(tip + vec2(10.0 * k as f32, 0.0))], Default::default());
        }
        assert!(c.draft.items[0].offset[0].mm() > 1.0, "moving");
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        c.frame(vec![esc, egui::Event::PointerMoved(tip + vec2(50.0, 0.0))], Default::default());
        c.frame(vec![egui::Event::PointerMoved(tip + vec2(70.0, 0.0))], Default::default());
        c.frame(vec![Canvas::button(tip + vec2(70.0, 0.0), false)], Default::default());
        assert_eq!(c.draft.items[0].offset[0], Nm(0), "back where it was");
        assert_eq!(c.st.asm.tools.sel, Some(0), "still selected");
    }
}
