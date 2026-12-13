//! Layer Stack Manager document.
//! One central view in three bands, one under the other: Stackup (`view_stackup_table.rs`: the layer table),
//! Impedance (`view_stackup_imp.rs`: profiles, their table and the calculator, with fx) and Via Types
//! (`view_stackup_via.rs`). Draggable splitters between the bands set their heights (kept for the session);
//! each band scrolls on its own. The tables share their column style and "#"/"Name" widths
//! (`ui_kit/table.rs`). Each band saves its part to the general library and loads it back
//! (`view_stackup_parts.rs`). Each band has its own Properties box at its right edge (`view_stackup_props.rs`).
//! Undo/redo keeps whole-stack snapshots in the egui memory per document; a run of edits (a drag, typing,
//! several clicks before the pointer is released) is one step. The application's Undo and Redo (menu,
//! Ctrl/Cmd+Z, Shift+Ctrl/Cmd+Z) reach them through `stackup_history`.
#![allow(unused_variables, clippy::ptr_arg)]

use super::library_bar::{self, LibAction};
use super::*;
use crate::board::stackup_ops::{self, PresetKind};
use crate::model::materials::MaterialLibrary;
use crate::model::{NetId, StackKind, Workspace};
use crate::project::store_ops;
use crate::units::Nm;
use eframe::egui::{self, vec2, Color32, Sense};
use std::path::Path;

/// The bands of the view, top to bottom. `StackView::tab` is the band last clicked (what Properties shows).
pub(super) const TAB_STACKUP: usize = 0;
pub(super) const TAB_IMPEDANCE: usize = 1;
pub(super) const TAB_VIA: usize = 2;
/// Least height of a band (px) and thickness of a splitter.
const MIN_BAND: f32 = 110.0;
const SPLIT_H: f32 = 7.0;
/// Width (px) of the Properties box at the right edge of each band (the same for the three bands).
const PROPS_W: f32 = 240.0;

pub(super) use crate::ui_kit::fit_btn_width;
/// Undo steps kept per document.
const MAX_UNDO: usize = 100;
pub(super) const AMBER: Color32 = Color32::from_rgb(0xe0, 0xb0, 0x40);
pub(super) const RED: Color32 = Color32::from_rgb(0xe0, 0x5a, 0x5a);
pub(super) const GREEN: Color32 = Color32::from_rgb(0x6a, 0xc4, 0x6a);

/// View state of one stack-up document, kept in the egui memory (survives tab switches).
#[derive(Clone, Default)]
pub(super) struct StackView {
    /// Heights of the Stackup and Impedance bands as fractions of the view (0 = the default); Via Types
    /// gets the rest.
    pub frac: [f32; 2],
    /// The Save/Load library dialog, when open.
    pub dialog: Option<super::view_stackup_parts::PartDialog>,
    /// Selected stack row (Stackup tab, Properties "Layer").
    pub sel_row: usize,
    /// Selected impedance profile and the index of its selected layer.
    pub profile: usize,
    pub sel_layer: usize,
    /// Selected via type (Via Types tab, Properties "Via Type").
    pub sel_via: usize,
    /// Plane layers flag of the Preset menu.
    pub preset_planes: bool,
    pub undo: Vec<Stackup>,
    pub redo: Vec<Stackup>,
    /// Stack before the run of edits not yet committed to `undo`.
    pub pending: Option<Stackup>,
    /// Set when undo/redo replaced the stack this frame.
    pub jumped: bool,
    /// Message of each band (`TAB_STACKUP`, `TAB_IMPEDANCE`, `TAB_VIA`): the result of its last operation,
    /// shown in a line at the bottom left of the band.
    pub msg: [Option<(Level, String)>; 3],
}

/// Kind of a band message: an error (red), a warning (amber) or information (grey).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    Error,
    Warn,
    Info,
}

impl StackView {
    /// Sets the message of `band` from an operation's result: an error in red; a note in `ok` colour, or
    /// nothing (the old message is cleared) when the note is empty.
    pub(super) fn set_result(&mut self, band: usize, r: Result<String, String>, ok: Level) {
        self.msg[band] = match r {
            Err(e) => Some((Level::Error, e)),
            Ok(note) if note.is_empty() => None,
            Ok(note) => Some((ok, note)),
        };
    }
}

pub(super) fn view_key(id: u64) -> egui::Id {
    egui::Id::new(("stackup_view", id))
}

impl WorkbenchApp {
    /// Draws document `id` in the central area; returns true when the document changed.
    pub(super) fn view_stackup(&mut self, ui: &mut egui::Ui, id: u64, acts: &mut Vec<Action>) -> bool {
        let ctx = ui.ctx().clone();
        let mut st: StackView = ctx.data_mut(|d| d.get_temp(view_key(id))).unwrap_or_default();
        let mm = self.units_mm;
        let nets = net_choices(&self.ws, id);
        let tags = net_tags_of(&self.ws, id);
        let lib = MaterialLibrary::builtin();
        let dir = self.lib.dir.clone();
        let lib_item = store_ops::library_edit_of(&self.ws, &dir, id).is_some();
        // Changes made from outside the view (MCP tools) become undo steps.
        for pre in std::mem::take(&mut self.state(id).stack_pre) {
            commit(&mut st);
            st.undo.push(pre);
            st.redo.clear();
        }
        // The Configuration header: Save/Load act on the whole stack-up (its own dialog, `PartDialog`).
        if let Some(a) = library_bar::header(
            ui,
            "Stack-up configuration: layers, impedance and via types",
            lib_item,
            library_bar::origin_text(&self.ws, id),
        ) {
            super::view_stackup_parts::open_stackup_dialog(&mut st, a == LibAction::Load);
        }
        let Some(doc) = find_doc_mut(&mut self.ws, id) else {
            ui.label("Document not found");
            return false;
        };
        let DocKind::Stackup(stack) = &mut doc.kind else {
            ui.label("Not a stack-up document");
            return false;
        };
        let changed = stack_body(ui, stack, &mut st, mm, &nets, &tags, &lib, &dir);
        let hist = history_flags(&st);
        ctx.data_mut(|d| d.insert_temp(view_key(id), st));
        self.state(id).stack_hist = hist;
        changed
    }
}

/// Plane nets of the project's first board, for the plane net column (`(0, "(none)")` is not listed).
fn net_choices(ws: &Workspace, id: u64) -> Vec<(NetId, String)> {
    let Some(p) = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == id)) else {
        return vec![];
    };
    p.docs
        .iter()
        .find_map(|d| match &d.kind {
            DocKind::Pcb(pcb) => Some(pcb.nets.iter().map(|n| (n.id, n.name.clone())).collect()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Class and pair tags of the nets of the project's first board (for the impedance profiles' "Applies to").
fn net_tags_of(ws: &Workspace, id: u64) -> Vec<crate::board::impwidth::NetTag> {
    let Some(p) = ws.projects.iter().find(|p| p.docs.iter().any(|d| d.id == id)) else {
        return vec![];
    };
    p.docs
        .iter()
        .find_map(|d| match &d.kind {
            DocKind::Pcb(pcb) => Some(crate::board::impwidth::net_tags(pcb)),
            _ => None,
        })
        .unwrap_or_default()
}

/// Length in the unit of the view ("1.600 mm" or "63.00 mil").
pub(super) fn fmt_len(n: Nm, mm: bool) -> String {
    if mm {
        format!("{:.3} mm", n.mm64())
    } else {
        format!("{:.2} mil", n.mm64() / 0.0254)
    }
}

/// Decimals of a length in the view's unit: three in mm, two in mil.
pub(super) fn decimals(mm: bool) -> usize {
    if mm {
        3
    } else {
        2
    }
}

/// A length drag value in the view's unit. `mm_val` is in mm; returns the new value in mm when the
/// user changed it. `lo`/`hi`/`speed` are in mm (the speed is converted for mil).
pub(super) fn len_drag(ui: &mut egui::Ui, mm_val: f64, mm: bool, lo: f64, hi: f64, speed: f64) -> Option<f64> {
    let k = if mm { 1.0 } else { 1.0 / 0.0254 };
    let mut v = mm_val * k;
    let r = ui.add(
        egui::DragValue::new(&mut v)
            .range(lo * k..=hi * k)
            .speed(speed * k)
            .min_decimals(decimals(mm))
            .max_decimals(decimals(mm))
            .suffix(if mm { " mm" } else { " mil" }),
    );
    (r.changed()).then_some(v / k)
}

/// (can undo, can redo) of a view, for the Edit menu.
fn history_flags(st: &StackView) -> (bool, bool) {
    (!st.undo.is_empty() || st.pending.is_some(), !st.redo.is_empty())
}

/// Moves splitter `k` (0 = between Stackup and Impedance, 1 = between Impedance and Via Types) by `d` px: the
/// band above grows, the one below shrinks, neither goes under `min`.
pub(super) fn split_drag(h: &mut [f32; 3], k: usize, d: f32, min: f32) {
    let d = d.max(min - h[k]).min(h[k + 1] - min);
    h[k] += d;
    h[k + 1] -= d;
}

/// Heights of the three bands for `total` px: the stored fractions (default a third each), each at least `min`.
pub(super) fn band_heights(frac: [f32; 2], total: f32, min: f32) -> [f32; 3] {
    let [f0, f1] = if frac[0] > 0.0 && frac[1] > 0.0 { frac } else { [1.0 / 3.0, 1.0 / 3.0] };
    let h0 = (f0 * total).clamp(min, (total - 2.0 * min).max(min));
    let h1 = (f1 * total).clamp(min, (total - h0 - min).max(min));
    [h0, h1, (total - h0 - h1).max(min)]
}

/// Height (px) of one line of a band's messages.
const MSG_LINE_H: f32 = 18.0;

/// One band: a box of the given height whose contents `f` draws (clipped to it), and under them the band's
/// messages in lines at the bottom left. A line stays reserved even without a message.
fn band(ui: &mut egui::Ui, height: f32, msgs: &[(Level, String)], f: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let strip = MSG_LINE_H * msgs.len().max(1) as f32;
    ui.allocate_ui(vec2(width, height), |ui| {
        ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
        ui.allocate_ui(vec2(width, (height - strip).max(0.0)), |ui| {
            ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
            f(ui);
        });
        band_messages(ui, msgs);
    });
}

/// The message lines of a band: red errors, amber warnings, grey information.
fn band_messages(ui: &mut egui::Ui, msgs: &[(Level, String)]) {
    let width = ui.available_width();
    if msgs.is_empty() {
        ui.allocate_exact_size(vec2(width, MSG_LINE_H), Sense::hover());
    }
    for (level, text) in msgs {
        let col = match level {
            Level::Error => RED,
            Level::Warn => AMBER,
            Level::Info => crate::ui_kit::pal::WEAK,
        };
        let (r, _) = ui.allocate_exact_size(vec2(width, MSG_LINE_H), Sense::hover());
        ui.painter()
            .with_clip_rect(r)
            .text(r.left_center(), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(13.0), col);
    }
}

/// The messages of each band: its operation message, then the problems `stackup_ops::check` finds in its
/// rows (warnings).
fn messages_by_band(st: &StackView, checks: &[String]) -> [Vec<(Level, String)>; 3] {
    let mut out: [Vec<(Level, String)>; 3] = Default::default();
    for (b, m) in st.msg.iter().enumerate() {
        out[b].extend(m.clone());
    }
    for c in checks {
        out[band_of_check(c)].push((Level::Warn, c.clone()));
    }
    out
}

/// The band a `stackup_ops::check` problem belongs to: drill pairs are Via Types, the rest the Stackup.
pub(super) fn band_of_check(msg: &str) -> usize {
    if msg.to_ascii_lowercase().contains("drill pair") {
        TAB_VIA
    } else {
        TAB_STACKUP
    }
}

/// The title of a band: its name, large, on a line of its own. `right` adds widgets at the right edge.
fn band_title(ui: &mut egui::Ui, title: &str, right: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(crate::ui_kit::title_text(title));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    });
    ui.add_space(4.0);
}

/// The Properties box at the right edge of a band: `PROPS_W` wide, its own scroll area. `salt` tells the
/// bands apart.
fn props_panel(ui: &mut egui::Ui, salt: &str, body: impl FnOnce(&mut egui::Ui)) {
    let panel = egui::SidePanel::right(egui::Id::new(("stack_props_panel", salt)))
        .resizable(false)
        .exact_width(PROPS_W)
        .show_separator_line(false)
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: 8,
            right: 0,
            top: 0,
            bottom: 0,
        }));
    panel.show_inside(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("stack_props", salt))
            .auto_shrink([false, false])
            .show(ui, body);
    });
}

/// The row of buttons under a band's title.
fn button_row(ui: &mut egui::Ui, row: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        ui.spacing_mut().item_spacing.x = 8.0;
        row(ui);
    });
    ui.add_space(6.0);
}

/// The band's content, in a scroll area of its own.
fn band_scroll(ui: &mut egui::Ui, salt: &str, body: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::both()
        .id_salt(("stack_band", salt))
        .auto_shrink([false, false])
        .show(ui, body);
}

/// Draws the whole view for `stack`; returns true when the stack changed in this frame.
#[allow(clippy::too_many_arguments)]
fn stack_body(
    ui: &mut egui::Ui,
    stack: &mut Stackup,
    st: &mut StackView,
    mm: bool,
    nets: &[(NetId, String)],
    tags: &[crate::board::impwidth::NetTag],
    lib: &MaterialLibrary,
    dir: &Path,
) -> bool {
    use super::view_stackup_parts::dialog_ui;
    // the standard through-all via is always there (not an edit)
    super::view_stackup_via::ensure_standard_via(stack);
    let before = stack.clone();
    // Each band has its messages in a line at its bottom left: its last operation, and the problems of its rows.
    let checks = stackup_ops::check(stack);
    let msgs = messages_by_band(st, &checks);
    let total = (ui.available_height() - 2.0 * SPLIT_H - 6.0).max(3.0 * MIN_BAND);
    let mut h = band_heights(st.frac, total, MIN_BAND);
    let w = ui.available_width();
    let saved = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let msg_before = st.msg.clone();

    let mut op: Option<Result<String, String>> = None;
    band(ui, h[0], &msgs[TAB_STACKUP], |ui| {
        props_panel(ui, "stackup", |ui| super::view_stackup_props::stackup_props_ui(ui, stack, st, mm));
        band_title(ui, "Stackup", |_| {});
        button_row(ui, |ui| op = stack_toolbar(ui, stack, st));
        band_scroll(ui, "stackup", |ui| {
            if let Some(r) = super::view_stackup_table::stackup_tab(ui, stack, st, mm, nets, lib) {
                op = Some(r.map(|()| String::new()));
            }
            ui.add_space(6.0);
            ui.label(format!("Total thickness {}", fmt_len(stack.total_thickness(), mm)));
        });
    });
    splitter(ui, w, &mut h, 0);
    band(ui, h[1], &msgs[TAB_IMPEDANCE], |ui| {
        props_panel(ui, "impedance", |ui| super::view_stackup_props::impedance_props_ui(ui, stack, st, tags));
        band_title(ui, "Impedance", |_| {});
        super::view_stackup_imp::impedance_head(ui, stack, st, tags);
        band_scroll(ui, "impedance", |ui| super::view_stackup_imp::impedance_table(ui, stack, st, mm));
    });
    splitter(ui, w, &mut h, 1);
    band(ui, h[2], &msgs[TAB_VIA], |ui| {
        props_panel(ui, "vias", |ui| super::view_stackup_props::via_props_ui(ui, stack, st, mm));
        band_title(ui, "Via Types", |_| {});
        super::view_stackup_via::via_head(ui, stack, st);
        band_scroll(ui, "vias", |ui| {
            super::view_stackup_via::templates_tab(ui, stack, mm);
            ui.add_space(8.0);
            super::view_stackup_via::via_tab(ui, stack, st, mm);
        });
    });
    ui.spacing_mut().item_spacing.y = saved;
    st.frac = [h[0] / total, h[1] / total];

    if let Some(r) = op.take() {
        st.set_result(TAB_STACKUP, r, Level::Info);
    }
    dialog_ui(ui.ctx(), st, stack, dir);
    // A message set this frame is laid out on the next one: ask for that frame.
    if st.msg != msg_before {
        ui.ctx().request_repaint();
    }

    let jumped = std::mem::take(&mut st.jumped);
    if jumped {
        return true;
    }
    let dirty = *stack != before;
    if dirty && st.pending.is_none() {
        st.pending = Some(before);
    }
    // One undo step per run of edits: commit once the pointer is up and no text field has focus.
    let busy = ui.input(|i| i.pointer.any_down()) || ui.ctx().wants_keyboard_input();
    if !busy {
        commit(st);
    }
    dirty
}

/// The draggable bar between two bands; `h` follows the drag.
fn splitter(ui: &mut egui::Ui, width: f32, h: &mut [f32; 3], k: usize) {
    let (r, resp) = ui.allocate_exact_size(vec2(width, SPLIT_H), Sense::drag());
    if resp.hovered() || resp.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
    }
    if resp.dragged() {
        split_drag(h, k, resp.drag_delta().y, MIN_BAND);
    }
    let col = if resp.hovered() || resp.dragged() {
        crate::ui_kit::pal::ACCENT
    } else {
        crate::ui_kit::pal::PANEL_LINE
    };
    ui.painter().line_segment([r.left_center(), r.right_center()], egui::Stroke::new(1.0_f32, col));
    ui.painter().rect_filled(egui::Rect::from_center_size(r.center(), vec2(40.0, 3.0)), 1.5, col);
}

impl WorkbenchApp {
    /// Undo (`back`) or redo on the stack-up document `id`, for the application's Undo and Redo (menu bar
    /// and Ctrl/Cmd+Z, Shift+Ctrl/Cmd+Z). Returns true when a step was taken.
    pub(super) fn stackup_history(&mut self, ctx: &egui::Context, id: u64, back: bool) -> bool {
        let mut st: StackView = ctx.data_mut(|d| d.get_temp(view_key(id))).unwrap_or_default();
        let Some(DocKind::Stackup(stack)) = find_doc_mut(&mut self.ws, id).map(|d| &mut d.kind) else {
            return false;
        };
        let done = undo_step(&mut st, stack, back);
        st.jumped = false;
        let hist = history_flags(&st);
        ctx.data_mut(|d| d.insert_temp(view_key(id), st));
        self.state(id).stack_hist = hist;
        if done {
            self.state(id).modified = true;
        }
        done
    }
}

/// Moves the pending edits into the undo history.
pub(super) fn commit(st: &mut StackView) {
    if let Some(p) = st.pending.take() {
        st.undo.push(p);
        if st.undo.len() > MAX_UNDO {
            st.undo.remove(0);
        }
        st.redo.clear();
    }
}

/// One undo (`back`) or redo step on `stack`.
pub(super) fn undo_step(st: &mut StackView, stack: &mut Stackup, back: bool) -> bool {
    commit(st);
    let done = if back {
        st.undo.pop().map(|prev| st.redo.push(std::mem::replace(stack, prev))).is_some()
    } else {
        st.redo.pop().map(|next| st.undo.push(std::mem::replace(stack, next))).is_some()
    };
    st.jumped |= done;
    done
}

/// Inserts a copper layer (with its dielectric) above or below row `sel`. Returns the new index of
/// the selected row.
pub(super) fn add_layer(stack: &mut Stackup, sel: usize, above: bool) -> Result<usize, String> {
    let after = if above {
        sel.checked_sub(1).ok_or("The first row has nothing above it")?
    } else {
        sel
    };
    let name = stack.layers.get(after).map(|l| l.name.clone()).ok_or("No layer is selected")?;
    if !stack.add_mid_layer(after) {
        return Err(format!("No copper layer can go below {name}"));
    }
    // Rows are inserted after `after`: a row above the selection pushes it down by two.
    Ok(if above { sel + 2 } else { sel })
}

/// Swaps row `i` with its neighbour. Masks, paste and overlays stay in place, and the copper layers
/// keep their order (so Mid-Layer numbers do not change). Returns the row's new index.
pub(super) fn move_row(stack: &mut Stackup, i: usize, up: bool) -> Result<usize, String> {
    let j = if up { i.checked_sub(1) } else { Some(i + 1) }
        .filter(|j| *j < stack.layers.len())
        .ok_or("Nothing to move past")?;
    for k in [i, j] {
        if matches!(stack.layers[k].kind, StackKind::SolderMask | StackKind::Overlay | StackKind::Paste) {
            return Err(format!("{} stays in place", stack.layers[k].name));
        }
    }
    let copper = stack.copper_layers();
    stack.layers.swap(i, j);
    if stack.copper_layers() != copper {
        stack.layers.swap(i, j);
        return Err("Moving that row would renumber the copper layers".into());
    }
    Ok(j)
}

/// The Preset menu's stack: `copper` layers of kind `kind`, the thickness of the current stack
/// (1.6 mm when it is out of range). Impedance profiles are kept, minus the layers that go.
fn apply_preset(stack: &mut Stackup, copper: usize, kind: PresetKind, planes: bool) -> Result<String, String> {
    let total = stack.total_thickness().mm64();
    let thickness = if (0.2..=6.0).contains(&total) { total } else { 1.6 };
    let mut new = stackup_ops::preset_with(copper, thickness, kind, planes)?;
    let gone = stackup_ops::removed_copper(stack, &new);
    new.impedance = stack.impedance.clone();
    for profile in &mut new.impedance {
        profile.layers.retain(|l| !gone.contains(&l.layer));
        for l in &mut profile.layers {
            for r in [&mut l.ref_above, &mut l.ref_below] {
                if matches!(*r, Some(x) if gone.contains(&x)) {
                    *r = None;
                }
            }
        }
    }
    *stack = new;
    Ok(match gone.len() {
        0 => String::new(),
        _ => format!(
            "Copper layers removed by the preset: {}",
            gone.iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
        ),
    })
}

/// Toolbar of the Stackup band: the row operations and the Preset menu. Returns the result of the last operation.
fn stack_toolbar(ui: &mut egui::Ui, stack: &mut Stackup, st: &mut StackView) -> Option<Result<String, String>> {
    // Layer operations return no note; a preset returns the layers it removed.
    fn done(r: Result<(), String>) -> Result<String, String> {
        r.map(|()| String::new())
    }
    let mut op: Option<Result<String, String>> = None;
    let mut preset: Option<(usize, PresetKind)> = None;
    use crate::ui_kit::{bordered, bordered_button};
    let bw = fit_btn_width(ui, &["Add above", "Add below", "Delete", "Move up", "Move down", "Preset"]);
    if bordered_button(ui, "Add above", bw)
        .on_hover_text("Add a layer above the selected row")
        .clicked()
    {
        op = Some(done(add_layer(stack, st.sel_row, true).map(|i| st.sel_row = i)));
    }
    if bordered_button(ui, "Add below", bw)
        .on_hover_text("Add a layer below the selected row")
        .clicked()
    {
        op = Some(done(add_layer(stack, st.sel_row, false).map(|i| st.sel_row = i)));
    }
    if bordered_button(ui, "Delete", bw).clicked() {
        op = Some(if stack.remove(st.sel_row) {
            st.sel_row = st.sel_row.min(stack.layers.len().saturating_sub(1));
            Ok(String::new())
        } else {
            Err("This row cannot be deleted: a dielectric goes with its copper layer, Top and Bottom stay".into())
        });
    }
    if bordered_button(ui, "Move up", bw).clicked() {
        op = Some(done(move_row(stack, st.sel_row, true).map(|i| st.sel_row = i)));
    }
    if bordered_button(ui, "Move down", bw).clicked() {
        op = Some(done(move_row(stack, st.sel_row, false).map(|i| st.sel_row = i)));
    }
    egui::menu::menu_custom_button(ui, bordered("Preset", bw), |ui| {
        ui.checkbox(&mut st.preset_planes, "With plane layers");
        ui.separator();
        for kind in [PresetKind::Standard, PresetKind::Hdi1N1, PresetKind::Hdi2N2] {
            for n in [2usize, 4, 6, 8, 10] {
                if n >= kind.min_copper() && ui.button(format!("{n} copper, {}", kind.label())).clicked() {
                    preset = Some((n, kind));
                    ui.close_menu();
                }
            }
            ui.separator();
        }
    });
    if let Some((n, kind)) = preset {
        match apply_preset(stack, n, kind, st.preset_planes) {
            Ok(note) => {
                st.sel_row = 0;
                op = Some(Ok(note));
            }
            Err(e) => op = Some(Err(e)),
        }
    }
    op
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Layer;

    #[test]
    fn band_heights_fill_the_view_and_respect_the_minimum() {
        let h = band_heights([0.0, 0.0], 600.0, 90.0);
        assert!((h.iter().sum::<f32>() - 600.0).abs() < 0.01);
        assert!(h.iter().all(|x| *x >= 90.0));
        // a stored split is kept, and a tiny view still gives every band the minimum
        let h = band_heights([0.5, 0.25], 800.0, 90.0);
        assert_eq!(h, [400.0, 200.0, 200.0]);
        assert!(band_heights([0.9, 0.9], 400.0, 90.0).iter().all(|x| *x >= 90.0));
    }

    #[test]
    fn default_bands_are_a_third_each() {
        let h = band_heights([0.0, 0.0], 600.0, 110.0);
        assert!(h.iter().all(|x| (x - 200.0).abs() < 0.01), "{h:?}");
        // with little room every band keeps the (lower) minimum
        let h = band_heights([0.0, 0.0], 330.0, MIN_BAND);
        assert!(h.iter().all(|x| *x >= MIN_BAND - 0.01));
    }

    #[test]
    fn buttons_share_the_width_of_the_longest_text() {
        assert_eq!(crate::ui_kit::common_btn_width(&[40.0, 70.0, 55.0]), 92.0);
        assert_eq!(crate::ui_kit::common_btn_width(&[10.0]), 56.0, "never narrower than the floor");
        assert_eq!(crate::ui_kit::common_btn_width(&[]), 56.0);
    }

    #[test]
    fn dragging_a_splitter_moves_height_between_the_two_bands() {
        let mut h = [200.0, 200.0, 200.0];
        split_drag(&mut h, 0, 50.0, 90.0);
        assert_eq!(h, [250.0, 150.0, 200.0]);
        split_drag(&mut h, 1, -500.0, 90.0);
        assert_eq!(h, [250.0, 90.0, 260.0], "stops at the minimum");
        split_drag(&mut h, 0, 500.0, 90.0);
        assert_eq!(h, [250.0, 90.0, 260.0], "the band below is at its minimum already");
    }

    #[test]
    fn undo_and_redo_step_through_the_stack_history() {
        let mut st = StackView::default();
        let mut s = Stackup::default();
        let original = s.clone();
        st.pending = Some(s.clone());
        s.layers[0].thickness = Nm::from_mm(0.5);
        let edited = s.clone();
        assert!(undo_step(&mut st, &mut s, true));
        assert_eq!(s, original);
        assert!(undo_step(&mut st, &mut s, false));
        assert_eq!(s, edited);
        assert!(!undo_step(&mut st, &mut s, false), "nothing more to redo");
        let _ = commit;
    }

    #[test]
    fn app_undo_reaches_the_stackup_document() {
        let mut app = WorkbenchApp::new_headless_demo();
        let id = app.ws.next_id;
        app.ws.next_id += 1;
        let mut s = Stackup::default();
        app.ws.projects[0].docs.push(Document {
            id,
            name: "U.Stackup".into(),
            kind: DocKind::Stackup(Box::new(s.clone())),
        });
        let ctx = egui::Context::default();
        let original = s.clone();
        s.layers[0].thickness = Nm::from_mm(0.5);
        ctx.data_mut(|d| {
            d.insert_temp(
                view_key(id),
                StackView {
                    pending: Some(original.clone()),
                    ..Default::default()
                },
            )
        });
        if let Some(DocKind::Stackup(x)) = find_doc_mut(&mut app.ws, id).map(|d| &mut d.kind) {
            **x = s.clone();
        }
        assert!(app.stackup_history(&ctx, id, true));
        let Some(DocKind::Stackup(x)) = find_doc(&app.ws, id).map(|d| &d.kind) else {
            panic!()
        };
        assert_eq!(**x, original);
        assert_eq!(app.states[&id].stack_hist, (false, true));
        assert!(app.stackup_history(&ctx, id, false));
    }

    #[test]
    fn add_layer_refuses_the_first_row_above() {
        let mut s = Stackup::default();
        let before = s.clone();
        assert!(add_layer(&mut s, 0, true).is_err());
        assert_eq!(s, before);
    }

    #[test]
    fn add_layer_below_top_copper_adds_a_mid_layer_and_its_dielectric() {
        let mut s = Stackup::default();
        assert_eq!(add_layer(&mut s, 2, false), Ok(2));
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Bottom]);
        // a 0.2 mm inner dielectric and a 35 um copper foil are added to the 1.6 mm board
        assert_eq!(s.total_thickness(), Nm::from_mm(1.6) + Nm::from_mm(0.2) + Nm::from_mm(0.035));
    }

    #[test]
    fn add_layer_above_bottom_copper_keeps_the_selection_on_the_bottom_row() {
        let mut s = Stackup::default();
        let bottom = s.layers.iter().position(|l| l.layer == Some(Layer::Bottom)).unwrap();
        let new_sel = add_layer(&mut s, bottom, true).unwrap();
        assert_eq!(s.layers[new_sel].layer, Some(Layer::Bottom));
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Mid(1), Layer::Bottom]);
    }

    #[test]
    fn move_row_swaps_a_dielectric_and_refuses_masks() {
        let mut s = Stackup::default();
        assert_eq!(move_row(&mut s, 2, false), Ok(3));
        assert_eq!(s.layers[2].kind, StackKind::Dielectric);
        assert_eq!(s.copper_layers(), vec![Layer::Top, Layer::Bottom]);
        let mut s = Stackup::default();
        assert!(move_row(&mut s, 1, false).is_err()); // the Top Solder mask stays in place
        assert!(move_row(&mut s, 2, true).is_err()); // nothing moves above the mask
        assert_eq!(s, Stackup::default());
    }

    #[test]
    fn an_fx_error_is_the_message_of_the_impedance_band() {
        let mut s = Stackup::with_copper_layers(2);
        let mut p = super::super::view_stackup_imp::new_profile(&s, "50R".into(), crate::model::ImpedanceKind::Single, 50.0);
        p.target_ohm = 5000.0; // no width of a microstrip gives 5 kohm
        s.impedance.push(p);
        let r = super::super::view_stackup_imp::fx_result(&mut s, 0, 0, super::super::view_stackup_parts::Dim::Width, true);
        assert!(r.is_err());
        let mut st = StackView::default();
        st.set_result(TAB_IMPEDANCE, r, Level::Info);
        assert_eq!(st.msg[TAB_IMPEDANCE].as_ref().map(|m| m.0), Some(Level::Error));
        assert!(st.msg[TAB_STACKUP].is_none() && st.msg[TAB_VIA].is_none());
        // the band's line shows it, the other bands' lines do not
        let msgs = messages_by_band(&st, &[]);
        assert_eq!(msgs[TAB_IMPEDANCE].len(), 1);
        assert!(msgs[TAB_STACKUP].is_empty() && msgs[TAB_VIA].is_empty());
    }

    #[test]
    fn a_result_without_a_note_clears_the_band_message_and_warnings_go_to_their_band() {
        let mut st = StackView::default();
        st.set_result(TAB_STACKUP, Err("bad row".into()), Level::Info);
        st.set_result(TAB_STACKUP, Ok(String::new()), Level::Info);
        assert!(st.msg[TAB_STACKUP].is_none());
        st.set_result(TAB_VIA, Ok("Copper layers removed".into()), Level::Info);
        assert_eq!(st.msg[TAB_VIA], Some((Level::Info, "Copper layers removed".to_string())));
        assert_eq!(band_of_check("Laser drill pair Top-Mid 1 spans 2 dielectric layers"), TAB_VIA);
        assert_eq!(band_of_check("Stack is asymmetric (warp risk)"), TAB_STACKUP);
        let checks = vec![
            "Stack is asymmetric (warp risk)".to_string(),
            "Drill pair Top-Bottom starts and ends on the same layer".to_string(),
        ];
        let msgs = messages_by_band(&st, &checks);
        assert_eq!(msgs[TAB_STACKUP], vec![(Level::Warn, checks[0].clone())]);
        assert_eq!(msgs[TAB_VIA].len(), 2, "the preset note, then the drill pair warning");
        assert!(msgs[TAB_IMPEDANCE].is_empty());
    }
}
